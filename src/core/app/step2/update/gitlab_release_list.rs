// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use serde::Deserialize;

use super::app_step2_update_gitlab_http::{
    GitLabClient, GitLabClock, GitLabTransport, project_path, safe_download_url,
};
use super::mod_downloads::RepositoryProvider;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitLabRelease {
    pub(crate) tag_name: String,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) released_at: Option<String>,
    #[serde(default)]
    pub(crate) upcoming_release: bool,
    #[serde(default)]
    pub(crate) assets: GitLabReleaseAssets,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct GitLabReleaseAssets {
    #[serde(default)]
    pub(crate) links: Vec<GitLabReleaseLink>,
    #[serde(default)]
    pub(crate) sources: Vec<GitLabReleaseSource>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitLabReleaseLink {
    pub(crate) name: String,
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) direct_asset_url: Option<String>,
    #[serde(default)]
    pub(crate) link_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitLabReleaseSource {
    pub(crate) format: String,
    pub(crate) url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryAssetChoice {
    pub(crate) name: String,
    pub(crate) download_url: String,
    pub(crate) size: Option<u64>,
    pub(crate) content_type: Option<String>,
    pub(crate) source_archive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryReleaseChoice {
    pub(crate) provider: RepositoryProvider,
    pub(crate) tag: String,
    pub(crate) title: String,
    pub(crate) published_at: Option<String>,
    pub(crate) prerelease: Option<bool>,
    pub(crate) assets: Vec<RepositoryAssetChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RepositoryResultKey {
    pub(crate) provider: RepositoryProvider,
    pub(crate) repo: String,
    pub(crate) account_generation: u64,
}

impl GitLabReleaseLink {
    pub(crate) fn download_url(&self) -> &str {
        self.direct_asset_url
            .as_deref()
            .filter(|url| !url.is_empty())
            .unwrap_or(&self.url)
    }

    pub(crate) fn installable(&self) -> bool {
        self.package_name().is_some()
    }

    pub(crate) fn package_name(&self) -> Option<String> {
        if self
            .link_type
            .as_deref()
            .is_some_and(|kind| matches!(kind, "image" | "runbook"))
        {
            return None;
        }
        if supported_package_name(&self.name) {
            return Some(self.name.clone());
        }
        let parsed = ureq::get(self.download_url()).request_url().ok()?;
        let filename = parsed.as_url().path_segments()?.next_back()?;
        supported_package_name(filename).then(|| filename.to_string())
    }
}

fn supported_package_name(name: &str) -> bool {
    if name.len() > 255
        || name.trim() != name
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
    {
        return false;
    }
    let assets = [(name, "")];
    super::app_step2_update_asset_pick::pick_release_asset_for_current_os(&assets).is_some()
        || super::app_step2_update_asset_pick::pick_release_asset_for_pkg_list(&assets, "win,iemod")
            .is_some()
}

pub(crate) fn release_is_published(release: &GitLabRelease, now: i64) -> bool {
    !release.upcoming_release
        && release
            .released_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .is_some_and(|date| date.timestamp() <= now)
}

pub(crate) fn fetch_gitlab_releases<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    repo: &str,
) -> Result<Vec<GitLabRelease>, String> {
    let path = project_path(repo)?;
    let mut releases: Vec<GitLabRelease> = client.collect(
        &format!("{path}/releases?order_by=released_at&sort=desc"),
        10,
    )?;
    releases.sort_by_key(|release| {
        std::cmp::Reverse(
            release
                .released_at
                .as_deref()
                .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
                .map(|date| date.timestamp()),
        )
    });
    Ok(releases)
}

pub(crate) fn fetch_gitlab_release_choices<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    repo: &str,
) -> Result<Vec<RepositoryReleaseChoice>, String> {
    let _: super::app_step2_update_gitlab::GitLabProject = client.get_json(&project_path(repo)?)?;
    fetch_gitlab_releases(client, repo)?
        .into_iter()
        .filter(|release| release_is_published(release, client.now_unix()))
        .map(release_choice)
        .collect()
}

pub(crate) fn release_choice(release: GitLabRelease) -> Result<RepositoryReleaseChoice, String> {
    let mut assets = Vec::new();
    for link in release
        .assets
        .links
        .iter()
        .filter(|link| link.installable())
    {
        let url = link.download_url();
        if !safe_download_url(url) {
            return Err("GitLab release contains an unsafe download link".to_string());
        }
        assets.push(RepositoryAssetChoice {
            name: link.name.clone(),
            download_url: url.to_string(),
            size: None,
            content_type: None,
            source_archive: false,
        });
    }
    for source in &release.assets.sources {
        if source.format != "zip" {
            continue;
        }
        if !safe_download_url(&source.url) {
            return Err("GitLab release contains an unsafe source link".to_string());
        }
        assets.push(RepositoryAssetChoice {
            name: "Source code (zip)".to_string(),
            download_url: source.url.clone(),
            size: None,
            content_type: None,
            source_archive: true,
        });
    }
    Ok(RepositoryReleaseChoice {
        provider: RepositoryProvider::GitLab,
        title: release.name.unwrap_or_else(|| release.tag_name.clone()),
        tag: release.tag_name,
        published_at: release.released_at,
        prerelease: None,
        assets,
    })
}

#[cfg(test)]
mod gitlab_backend {
    use std::collections::HashSet;

    use serde_json::json;

    use super::{RepositoryResultKey, fetch_gitlab_release_choices};
    use crate::app::app_step2_update_gitlab_http::GitLabClient;
    use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
    use crate::app::mod_downloads::RepositoryProvider;

    #[test]
    fn public_choices_keep_metadata_source_zip_and_real_download_preference() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        fixture.json(
            "/projects/Group%2FSub%2FMod",
            &json!({"path_with_namespace":"Group/Sub/Mod"}),
        );
        fixture.json("/projects/Group%2FSub%2FMod/releases?order_by=released_at&sort=desc&per_page=100&page=1", &json!([
            {"tag_name":"v1", "name":"Release title", "released_at":"1970-01-01T00:01:00Z", "assets":{
                "links":[
                    {"name":"mod.zip","url":"https://external.invalid/fallback.zip","direct_asset_url":"https://gitlab.com/api/v4/projects/1/releases/v1/downloads/mod.zip"},
                    {"name":"preview.zip","url":"https://external.invalid/preview.zip","link_type":"image"},
                    {"name":"runbook.zip","url":"https://external.invalid/runbook.zip","link_type":"runbook"},
                    {"name":"readme.txt","url":"https://external.invalid/readme.txt"}
                ],
                "sources":[{"format":"tar.gz","url":"https://gitlab.com/archive.tar.gz"},{"format":"zip","url":"https://gitlab.com/archive.zip"}]
            }}
        ]));
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        let choices = fetch_gitlab_release_choices(&client, "Group/Sub/Mod").unwrap();
        assert_eq!(choices.len(), 1);
        let choice = &choices[0];
        assert_eq!(choice.provider, RepositoryProvider::GitLab);
        assert_eq!(choice.tag, "v1");
        assert_eq!(choice.title, "Release title");
        assert_eq!(choice.published_at.as_deref(), Some("1970-01-01T00:01:00Z"));
        assert_eq!(choice.prerelease, None);
        assert_eq!(choice.assets.len(), 2);
        assert_eq!(
            choice.assets[0].download_url,
            "https://gitlab.com/api/v4/projects/1/releases/v1/downloads/mod.zip"
        );
        assert!(!choice.assets[0].source_archive);
        assert_eq!(choice.assets[1].name, "Source code (zip)");
        assert!(choice.assets[1].source_archive);
        assert!(
            choice
                .assets
                .iter()
                .all(|asset| asset.size.is_none() && asset.content_type.is_none())
        );
        assert!(
            fixture
                .calls
                .borrow()
                .iter()
                .all(|(_, token)| token.is_none())
        );
        fixture.finish();
    }

    #[test]
    fn paginated_choices_sort_published_and_exclude_future_upcoming_or_undated() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        fixture.json("/projects/g%2Fp", &json!({"path_with_namespace":"g/p"}));
        fixture.reply("/projects/g%2Fp/releases?order_by=released_at&sort=desc&per_page=100&page=1", 200,
            br#"[{"tag_name":"old","released_at":"1970-01-01T00:01:00Z"},{"tag_name":"future","released_at":"2099-01-01T00:00:00Z"}]"#, &[("X-Next-Page", "2")]);
        fixture.json("/projects/g%2Fp/releases?order_by=released_at&sort=desc&per_page=100&page=2", &json!([
            {"tag_name":"new","released_at":"1970-01-01T00:15:00Z"},
            {"tag_name":"upcoming","released_at":"1970-01-01T00:16:00Z","upcoming_release":true},
            {"tag_name":"undated"}, {"tag_name":"bad-date","released_at":"bad"}
        ]));
        let client = GitLabClient::new(&fixture, &clock, Some("gitlab-private-fixture")).unwrap();
        let choices = fetch_gitlab_release_choices(&client, "g/p").unwrap();
        assert_eq!(
            choices
                .iter()
                .map(|choice| choice.tag.as_str())
                .collect::<Vec<_>>(),
            vec!["new", "old"]
        );
        assert_eq!(choices[0].title, "new");
        assert!(
            choices
                .iter()
                .all(|choice| choice.assets.is_empty() && choice.prerelease.is_none())
        );
        assert!(
            fixture
                .calls
                .borrow()
                .iter()
                .all(|(_, token)| token.as_deref() == Some("gitlab-private-fixture"))
        );
        fixture.finish();
    }

    #[test]
    fn malformed_assets_unsafe_links_and_missing_repositories_are_errors() {
        for value in [
            json!([{"tag_name":"v1","released_at":"1970-01-01T00:01:00Z","assets":{"links":[{"name":"bad.zip"}]}}]),
            json!([{"tag_name":"v1","released_at":"1970-01-01T00:01:00Z","assets":{"links":[{"name":"bad.zip","url":"http://external.invalid/bad.zip"}]}}]),
            json!([{"tag_name":"v1","released_at":"1970-01-01T00:01:00Z","assets":{"sources":[{"format":"zip","url":"https://user:pass@external.invalid/archive.zip"}]}}]),
        ] {
            let fixture = Fixture::default();
            let clock = Clock::default();
            fixture.json("/projects/g%2Fp", &json!({"path_with_namespace":"g/p"}));
            fixture.json(
                "/projects/g%2Fp/releases?order_by=released_at&sort=desc&per_page=100&page=1",
                &value,
            );
            let client = GitLabClient::new(&fixture, &clock, None).unwrap();
            assert!(fetch_gitlab_release_choices(&client, "g/p").is_err());
            fixture.finish();
        }
        let fixture = Fixture::default();
        let clock = Clock::default();
        fixture.reply("/projects/g%2Fp", 404, b"", &[]);
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        assert!(
            fetch_gitlab_release_choices(&client, "g/p")
                .unwrap_err()
                .contains("not found or inaccessible")
        );
        assert_eq!(fixture.calls.borrow().len(), 1);
        fixture.finish();
    }

    #[test]
    fn result_keys_separate_same_repository_across_provider_and_account_generation() {
        let key = |provider, account_generation| RepositoryResultKey {
            provider,
            repo: "same/project".to_string(),
            account_generation,
        };
        let mut results = HashSet::new();
        results.insert(key(RepositoryProvider::GitHub, 1));
        results.insert(key(RepositoryProvider::GitLab, 1));
        results.insert(key(RepositoryProvider::GitLab, 2));
        assert_eq!(results.len(), 3);
        assert!(results.contains(&key(RepositoryProvider::GitLab, 1)));
    }
}
