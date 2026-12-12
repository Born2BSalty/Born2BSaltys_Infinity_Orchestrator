// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use super::app_step2_update_check::{
    Step2PackageKind, Step2UpdateCheckOutcome, Step2UpdateCheckRequest, failed_outcome,
};
use super::app_step2_update_source_refs::RemoteFileFacts;
use super::mod_downloads::parse_dropbox_url;

const ARCHIVE_SUFFIXES_LONGEST_FIRST: [&str; 9] = [
    ".tar.bz2", ".tar.gz", ".tar.xz", ".tbz2", ".zip", ".rar", ".tgz", ".txz", ".7z",
];

pub(crate) fn direct_archive_names(url: &str) -> Option<(String, String)> {
    let trimmed = url.trim();
    let without_suffix = trimmed
        .find(['?', '#'])
        .map_or(trimmed, |cut| &trimmed[..cut]);
    let path = without_suffix.trim_end_matches('/');
    let file_name = path.rsplit('/').next().unwrap_or(path);
    if file_name.is_empty() {
        return None;
    }
    let lower = file_name.to_ascii_lowercase();
    let suffix = ARCHIVE_SUFFIXES_LONGEST_FIRST
        .iter()
        .find(|suffix| lower.ends_with(*suffix))?;
    let stem = &file_name[..file_name.len() - suffix.len()];
    if stem.is_empty() {
        return None;
    }
    Some((file_name.to_string(), stem.to_string()))
}

pub(crate) type RemoteFileProbe<'a> = &'a dyn Fn(&str) -> Result<RemoteFileFacts, String>;

const PROBE_USER_AGENT: &str = "BIO-update-check";

fn header_value(response: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    crate::app::http_header(response.headers(), name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn content_length(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    header_value(response, "Content-Length").and_then(|value| value.parse().ok())
}

fn content_range_total(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    header_value(response, "Content-Range")
        .and_then(|value| value.rsplit('/').next().map(str::trim).map(str::to_string))
        .and_then(|total| total.parse().ok())
}

fn facts_from(
    response: &ureq::http::Response<ureq::Body>,
    size: Option<u64>,
) -> Result<RemoteFileFacts, String> {
    let facts = RemoteFileFacts {
        size,
        last_modified: header_value(response, "Last-Modified"),
        etag: header_value(response, "ETag"),
    };
    if facts == RemoteFileFacts::default() {
        return Err("server gives no file details".into());
    }
    Ok(facts)
}

pub(super) fn probe_remote_file(agent: &ureq::Agent, url: &str) -> Result<RemoteFileFacts, String> {
    let head = crate::app::http_archive_request(url, |uri| agent.head(uri))
        .map_err(|err| err.to_string())?;
    if let Ok(response) = head.header("User-Agent", PROBE_USER_AGENT).call()
        && response.status().is_success()
    {
        let facts = facts_from(&response, content_length(&response));
        if facts.is_ok() || parse_dropbox_url(url).is_none() {
            return facts;
        }
    }
    let get = crate::app::http_archive_request(url, |uri| agent.get(uri))
        .map_err(|err| err.to_string())?;
    match get
        .header("User-Agent", PROBE_USER_AGENT)
        .header("Range", "bytes=0-0")
        .config()
        .accept_encoding("")
        .build()
        .call()
    {
        Ok(response) => match response.status().as_u16() {
            206 => facts_from(&response, content_range_total(&response)),
            200 => facts_from(&response, content_length(&response)),
            status => Err(format!("HTTP {status}")),
        },
        Err(ureq::Error::StatusCode(status)) => Err(format!("HTTP {status}")),
        Err(err) => Err(err.to_string()),
    }
}

fn dropbox_download_url(url: &str) -> Option<String> {
    let parsed = parse_dropbox_url(url)?;
    let mut download = parsed.clone();
    let mut pairs = parsed.query_pairs();
    let raw = download.query().filter(|query| !query.is_empty());
    let segments = raw.into_iter().flat_map(|query| query.split('&'));
    let kept = segments
        .filter(|segment| segment.is_empty() || pairs.next().is_some_and(|(key, _)| key != "dl"));
    let query = kept.chain(["dl=1"]).collect::<Vec<_>>().join("&");
    download.set_query(Some(&query));
    Some(download.into())
}

pub(super) fn check_direct_archive(
    request: &Step2UpdateCheckRequest,
    probe: RemoteFileProbe<'_>,
) -> Step2UpdateCheckOutcome {
    let normalized = dropbox_download_url(&request.source_url);
    let download_url = normalized.as_deref().unwrap_or(&request.source_url);
    let Some((file_name, stem)) = direct_archive_names(download_url) else {
        return failed_outcome(request.clone(), "direct link has no file name");
    };
    let facts = match probe(download_url) {
        Ok(facts) => facts,
        Err(message) => return failed_outcome(request.clone(), &message),
    };
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(stem),
        source_ref: None,
        asset_name: Some(file_name),
        asset_url: Some(download_url.trim().to_string()),
        error: None,
        package_kind: Step2PackageKind::ReleaseAsset,
        version_pin_overridden: None,
        remote_file: Some(facts),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        check_direct_archive, direct_archive_names, dropbox_download_url, probe_remote_file,
    };
    use crate::app::app_step2_update_check::{
        Step2UpdateCheckRequest, check_latest_release_for_worker,
    };
    use crate::app::app_step2_update_source_refs::RemoteFileFacts;
    use crate::app::mod_downloads::is_direct_archive_url;
    use ureq::http::{Request, Response};
    use ureq::middleware::{Middleware, MiddlewareNext};
    use ureq::{Body, SendBody};

    const QUESTPACK_URL: &str = "https://pocketplane.net/mods/questpack-v35-win.zip";

    struct FixtureTransport {
        url: &'static str,
        methods: std::sync::Mutex<std::slice::Iter<'static, &'static str>>,
    }

    impl Middleware for FixtureTransport {
        fn handle(
            &self,
            request: Request<SendBody<'_>>,
            _: MiddlewareNext<'_>,
        ) -> Result<Response<Body>, ureq::Error> {
            let method = request.method().as_str();
            assert_eq!(request.uri().to_string(), self.url);
            assert_eq!(Some(method), self.methods.lock().unwrap().next().copied());
            if method == "HEAD" {
                return Ok(Response::new(Body::builder().data(Vec::new())));
            }
            assert_eq!(
                crate::app::http_header(request.headers(), "Range"),
                Some("bytes=0-0")
            );
            Response::builder()
                .status(206)
                .header("Content-Range", "bytes 0-0/123")
                .body(Body::builder().data(vec![b'P']))
                .map_err(ureq::Error::from)
        }
    }

    fn fixture_agent(url: &'static str, methods: &'static [&'static str]) -> ureq::Agent {
        let methods = std::sync::Mutex::new(methods.iter());
        crate::app::http_agent_config()
            .middleware(FixtureTransport { url, methods })
            .build()
            .new_agent()
    }

    fn questpack_request() -> Step2UpdateCheckRequest {
        Step2UpdateCheckRequest {
            provider: None,
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            game_tab: "BGEE".to_string(),
            tp_file: "d0questpack/setup-d0questpack.tp2".to_string(),
            label: "d0questpack".to_string(),
            source_id: "pocket-plane-group".to_string(),
            repo: String::new(),
            exact_github: vec![],
            source_url: QUESTPACK_URL.to_string(),
            channel: None,
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: None,
        }
    }

    fn pocketplane_facts() -> RemoteFileFacts {
        RemoteFileFacts {
            size: Some(21_707_615),
            last_modified: Some("Thu, 10 Sep 2020 17:25:37 GMT".to_string()),
            etag: None,
        }
    }

    #[test]
    fn probe_facts_ride_on_the_outcome() {
        let probed = std::cell::RefCell::new(Vec::new());
        let probe = |url: &str| {
            probed.borrow_mut().push(url.to_string());
            Ok(pocketplane_facts())
        };

        let outcome = check_direct_archive(&questpack_request(), &probe);

        assert_eq!(probed.into_inner(), vec![QUESTPACK_URL.to_string()]);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.remote_file, Some(pocketplane_facts()));
        assert_eq!(outcome.tag.as_deref(), Some("questpack-v35-win"));
        assert_eq!(outcome.asset_name.as_deref(), Some("questpack-v35-win.zip"));
        assert_eq!(outcome.asset_url.as_deref(), Some(QUESTPACK_URL));
    }

    #[test]
    fn probe_failure_is_a_failed_outcome() {
        let probe = |_: &str| Err("HTTP 404".to_string());

        let outcome = check_direct_archive(&questpack_request(), &probe);

        assert_eq!(outcome.error.as_deref(), Some("HTTP 404"));
        assert_eq!(outcome.tag, None);
        assert_eq!(outcome.remote_file, None);
    }

    #[test]
    fn dropbox_share_zip_uses_download_url_and_retries_empty_head() {
        let mut request = questpack_request();
        request.source_url =
            "https://www.dropbox.com/scl/fi/key/mod.zip?rlkey=fake&dl=0".to_string();
        let download_url = "https://www.dropbox.com/scl/fi/key/mod.zip?rlkey=fake&dl=1";
        let agent = fixture_agent(download_url, &["HEAD", "GET"]);

        let outcome = check_latest_release_for_worker(&agent, request);

        assert_eq!(outcome.error, None);
        assert_eq!(outcome.asset_name.as_deref(), Some("mod.zip"));
        assert_eq!(outcome.asset_url.as_deref(), Some(download_url));
        assert_eq!(outcome.remote_file.unwrap().size, Some(123));
    }

    #[test]
    fn dropbox_share_links_use_supported_hosts_and_preserve_query_values() {
        for host in [
            "dropbox.com",
            "www.dropbox.com",
            "dl.dropboxusercontent.com",
        ] {
            let base = format!("https://{host}");
            assert!(is_direct_archive_url(&format!("{base}/mod.ZIP?dl=0")));
            assert!(!is_direct_archive_url(&format!("{base}/page?name=mod.zip")));
        }
        for host in [
            "other.dropbox.com",
            "dropbox.com.example.test",
            "dropbox.com@example.test",
        ] {
            let url = format!("https://{host}/mod.zip?dl=0");
            assert!(!is_direct_archive_url(&url));
            assert_eq!(dropbox_download_url(&url), None);
        }
        assert!(is_direct_archive_url(QUESTPACK_URL));

        let url = "https://dropbox.com/s/mod.zip?rlkey=a%2bb&&dl=0&opt=1&%64l=1&opt=2&token=%FF&";
        assert_eq!(
            dropbox_download_url(url).as_deref(),
            Some("https://dropbox.com/s/mod.zip?rlkey=a%2bb&&opt=1&opt=2&token=%FF&&dl=1")
        );
        assert_eq!(
            dropbox_download_url("https://dl.dropboxusercontent.com/s/mod.zip").as_deref(),
            Some("https://dl.dropboxusercontent.com/s/mod.zip?dl=1")
        );
    }

    #[test]
    fn dropbox_empty_head_fallback_leaves_other_hosts_unchanged() {
        let agent = fixture_agent(QUESTPACK_URL, &["HEAD"]);

        assert_eq!(
            probe_remote_file(&agent, QUESTPACK_URL),
            Err("server gives no file details".to_string())
        );
    }

    fn names(file_name: &str, stem: &str) -> (String, String) {
        (file_name.to_string(), stem.to_string())
    }

    #[test]
    fn direct_archive_names_splits_a_plain_zip() {
        assert_eq!(
            direct_archive_names("https://pocketplane.net/mods/questpack-v35-win.zip"),
            Some(names("questpack-v35-win.zip", "questpack-v35-win"))
        );
    }

    #[test]
    fn direct_archive_names_drops_query_and_fragment() {
        assert_eq!(
            direct_archive_names("https://h/x/mod.tar.gz?dl=1#top"),
            Some(names("mod.tar.gz", "mod"))
        );
    }

    #[test]
    fn direct_archive_names_is_case_insensitive() {
        assert_eq!(
            direct_archive_names("https://h/BGEETenya15c.RAR"),
            Some(names("BGEETenya15c.RAR", "BGEETenya15c"))
        );
    }

    #[test]
    fn direct_archive_names_refuses_a_bare_extension() {
        assert_eq!(direct_archive_names("https://h/.zip"), None);
    }

    #[test]
    fn direct_archive_names_refuses_a_folder_url() {
        assert_eq!(direct_archive_names("https://h/mods/"), None);
    }
}
