// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use serde::Deserialize;

use super::app_step2_update_check::{
    Step2PackageKind, Step2UpdateCheckOutcome, Step2UpdateCheckRequest, failed_outcome,
};
use super::app_step2_update_gitlab_http::{
    GitLabClient, GitLabClock, GitLabTransport, encode_component, project_path, safe_download_url,
};
use super::gitlab_release_list::{GitLabRelease, fetch_gitlab_releases, release_is_published};
use super::mod_downloads;
use crate::parser::weidu_version::normalize_version_text;

pub(crate) struct GitLabResolutionRequest<'a> {
    pub(crate) request: &'a Step2UpdateCheckRequest,
    pub(crate) exact_gitlab: &'a [String],
}

#[derive(Debug, Deserialize)]
pub(crate) struct GitLabProject {
    pub(crate) path_with_namespace: String,
    #[serde(default)]
    pub(crate) default_branch: Option<String>,
}

#[derive(Deserialize)]
struct GitLabCommit {
    id: String,
}

#[derive(Deserialize)]
struct GitLabNamedRef {
    name: String,
    commit: GitLabCommit,
}

#[derive(Deserialize)]
struct GitLabTreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

pub(crate) fn check_gitlab_download_page<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    input: &GitLabResolutionRequest<'_>,
) -> Step2UpdateCheckOutcome {
    resolve_gitlab(client, input)
        .unwrap_or_else(|error| failed_outcome(input.request.clone(), &error))
}

fn resolve_gitlab<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    input: &GitLabResolutionRequest<'_>,
) -> Result<Step2UpdateCheckOutcome, String> {
    let request = input.request;
    let repo = mod_downloads::normalize_gitlab_repository(&request.repo).map_err(str::to_string)?;
    validate_channel(request.channel.as_deref())?;
    if let Some(commit) = request.commit.as_deref() {
        return commit_outcome(client, request, &repo, commit);
    }
    if let Some(tag) = request.tag.as_deref() {
        return tag_outcome(client, request, &repo, tag);
    }
    if let Some(branch) = request.branch.as_deref() {
        return branch_outcome(client, request, &repo, Some(branch));
    }
    if let Some(release) = request.release.as_deref() {
        return explicit_release_outcome(client, request, &repo, release);
    }
    if let Some(version) = request.requested_version.as_deref() {
        return exact_outcome(client, input, &repo, version);
    }
    if request
        .channel
        .as_deref()
        .is_some_and(|channel| channel.eq_ignore_ascii_case("master"))
    {
        if request.asset.is_some() || request.pkg.is_some() {
            return Err("GitLab branch channel does not support asset selection".to_string());
        }
        return branch_outcome(client, request, &repo, None);
    }
    automatic_outcome(client, request, &repo)
}

fn validate_channel(channel: Option<&str>) -> Result<(), String> {
    match channel
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("" | "release" | "stable" | "master" | "ifeellucky") => Ok(()),
        Some("pre-release" | "preonly" | "prerelease") => Err(
            "GitLab does not provide prerelease channels; choose a release, tag, branch or commit"
                .to_string(),
        ),
        Some(_) => Err("Unsupported GitLab release channel".to_string()),
    }
}

fn fetch_project<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    repo: &str,
) -> Result<GitLabProject, String> {
    let project: GitLabProject = client.get_json(&project_path(repo)?)?;
    mod_downloads::normalize_gitlab_repository(&project.path_with_namespace)
        .map_err(str::to_string)?;
    Ok(project)
}

fn checked_ref(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 512
        || value.chars().any(char::is_control)
        || matches!(value, "." | "..")
    {
        return Err("Invalid GitLab reference".to_string());
    }
    Ok(value)
}

fn checked_sha(value: &str) -> Result<&str, String> {
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("GitLab returned an invalid immutable commit".to_string());
    }
    Ok(value)
}

fn branch_head<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    repo: &str,
    branch: Option<&str>,
) -> Result<(String, String), String> {
    let project = fetch_project(client, repo)?;
    let branch = branch
        .or(project.default_branch.as_deref())
        .ok_or_else(|| "GitLab repository has no default branch".to_string())?;
    let branch = checked_ref(branch)?;
    let head: GitLabNamedRef = client.get_json(&format!(
        "{}/repository/branches/{}",
        project_path(repo)?,
        encode_component(branch)
    ))?;
    if head.name != branch {
        return Err("GitLab returned a different branch".to_string());
    }
    checked_sha(&head.commit.id)?;
    Ok((branch.to_string(), head.commit.id))
}

fn branch_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    branch: Option<&str>,
) -> Result<Step2UpdateCheckOutcome, String> {
    let (branch, sha) = branch_head(client, repo, branch)?;
    source_outcome(
        request,
        repo,
        &format!("{branch}@{sha}"),
        &format!("{branch}@{sha}"),
        &sha,
    )
}

fn commit_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    commit: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    let commit = checked_ref(commit)?;
    if !(7..=64).contains(&commit.len()) || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("GitLab commit must be a commit SHA".to_string());
    }
    let head: GitLabCommit = client.get_json(&format!(
        "{}/repository/commits/{}",
        project_path(repo)?,
        encode_component(commit)
    ))?;
    let sha = checked_sha(&head.id)?;
    if !sha
        .to_ascii_lowercase()
        .starts_with(&commit.to_ascii_lowercase())
    {
        return Err("GitLab returned a different commit".to_string());
    }
    source_outcome(
        request,
        repo,
        &format!("commit-{}", &sha[..7]),
        &format!("commit@{sha}"),
        sha,
    )
}

fn tag_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    tag: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    let tag = checked_ref(tag)?;
    let found: GitLabNamedRef = client.get_json(&format!(
        "{}/repository/tags/{}",
        project_path(repo)?,
        encode_component(tag)
    ))?;
    if found.name != tag {
        return Err("GitLab returned a different tag".to_string());
    }
    source_outcome(request, repo, tag, tag, checked_sha(&found.commit.id)?)
}

fn source_outcome(
    request: &Step2UpdateCheckRequest,
    repo: &str,
    tag: &str,
    source_ref: &str,
    sha: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    checked_sha(sha)?;
    let name = repo.rsplit('/').next().unwrap_or("source");
    let mut outcome = successful_outcome(request, repo, tag);
    outcome.source_ref = Some(source_ref.to_string());
    outcome.package_kind = Step2PackageKind::SourceSnapshot;
    outcome.asset_name = Some(format!("{name}-{}-source.zip", &sha[..12]));
    outcome.asset_url = Some(format!(
        "https://gitlab.com/api/v4{}/repository/archive.zip?sha={}",
        project_path(repo)?,
        encode_component(sha)
    ));
    Ok(outcome)
}

fn successful_outcome(
    request: &Step2UpdateCheckRequest,
    repo: &str,
    tag: &str,
) -> Step2UpdateCheckOutcome {
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: format!("https://gitlab.com/{repo}"),
        tag: Some(tag.to_string()),
        source_ref: None,
        asset_name: None,
        asset_url: None,
        error: None,
        package_kind: Step2PackageKind::ReleaseAsset,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn explicit_release_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    tag: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    let tag = checked_ref(tag)?;
    let release: GitLabRelease = client
        .get_optional_json(&format!(
            "{}/releases/{}",
            project_path(repo)?,
            encode_component(tag)
        ))?
        .ok_or_else(|| "GitLab release not found or inaccessible to this account".to_string())?;
    if release.tag_name != tag {
        return Err("GitLab returned a different release".to_string());
    }
    release_outcome(client, request, repo, &release)
}

fn automatic_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    fetch_project(client, repo)?;
    let releases = fetch_gitlab_releases(client, repo)?;
    let published: Vec<_> = releases
        .iter()
        .filter(|release| release_is_published(release, client.now_unix()))
        .collect();
    if request.asset.is_some() {
        for release in published {
            if let Some(outcome) = selected_asset(request, repo, release)? {
                return Ok(outcome);
            }
        }
        return Err("GitLab release asset not found".to_string());
    }
    if let Some(release) = published.first() {
        return release_outcome(client, request, repo, release);
    }
    if request.pkg.is_some()
        || request.channel.as_deref().is_some_and(|channel| {
            matches!(
                channel.trim().to_ascii_lowercase().as_str(),
                "release" | "stable"
            )
        })
    {
        return Err("No published GitLab release found".to_string());
    }
    branch_outcome(client, request, repo, None)
}

fn release_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    release: &GitLabRelease,
) -> Result<Step2UpdateCheckOutcome, String> {
    if let Some(outcome) = selected_asset(request, repo, release)? {
        return Ok(outcome);
    }
    if request.asset.is_some() {
        return Err("GitLab release asset not found".to_string());
    }
    tag_outcome(client, request, repo, &release.tag_name)
}

fn selected_asset(
    request: &Step2UpdateCheckRequest,
    repo: &str,
    release: &GitLabRelease,
) -> Result<Option<Step2UpdateCheckOutcome>, String> {
    let links: Vec<_> = release
        .assets
        .links
        .iter()
        .filter_map(|link| link.package_name().map(|name| (link, name)))
        .collect();
    let assets: Vec<_> = links
        .iter()
        .map(|(link, name)| {
            (
                if request.asset.is_some() {
                    link.name.as_str()
                } else {
                    name.as_str()
                },
                link.download_url(),
            )
        })
        .collect();
    let selected = request.asset.as_deref().map_or_else(
        || {
            request.pkg.as_deref().map_or_else(
                || super::app_step2_update_asset_pick::pick_release_asset_for_current_os(&assets),
                |pkg| {
                    super::app_step2_update_asset_pick::pick_release_asset_for_pkg_list(
                        &assets, pkg,
                    )
                },
            )
        },
        |name| super::app_step2_update_asset_pick::pick_release_asset_by_name(&assets, name),
    );
    let Some((_, name, url)) = selected else {
        return Ok(None);
    };
    if !safe_download_url(&url) {
        return Err("GitLab release contains an unsafe download link".to_string());
    }
    let mut outcome = successful_outcome(request, repo, &release.tag_name);
    outcome.asset_name = Some(
        links
            .iter()
            .find_map(|(link, filename)| {
                let candidate = if request.asset.is_some() {
                    link.name.as_str()
                } else {
                    filename.as_str()
                };
                (candidate == name && link.download_url() == url).then(|| filename.clone())
            })
            .unwrap_or(name),
    );
    outcome.asset_url = Some(url);
    Ok(Some(outcome))
}

fn exact_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    input: &GitLabResolutionRequest<'_>,
    repo: &str,
    version: &str,
) -> Result<Step2UpdateCheckOutcome, String> {
    let normalized = normalize_version_text(version);
    if normalized.is_empty() {
        return Err("Requested GitLab version is empty".to_string());
    }
    let mut repos = vec![repo.to_string()];
    if input.exact_gitlab.len() > 10 {
        return Err("Too many GitLab exact-version alternatives".to_string());
    }
    for alternative in input.exact_gitlab {
        let alternative =
            mod_downloads::normalize_gitlab_repository(alternative).map_err(str::to_string)?;
        if !repos.contains(&alternative) {
            repos.push(alternative);
        }
    }
    let mut first_error = None;
    for candidate in repos {
        match exact_in_repo(client, input.request, &candidate, &normalized) {
            Ok(Some(outcome)) => return Ok(outcome),
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| {
        "Exact GitLab version not found; no newest fallback was used".to_string()
    }))
}

fn exact_in_repo<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    version: &str,
) -> Result<Option<Step2UpdateCheckOutcome>, String> {
    fetch_project(client, repo)?;
    let releases = fetch_gitlab_releases(client, repo)?;
    if let Some(release) = releases
        .iter()
        .find(|release| normalize_version_text(&release.tag_name) == version)
    {
        return release_outcome(client, request, repo, release).map(Some);
    }
    let tags: Vec<GitLabNamedRef> =
        client.collect(&format!("{}/repository/tags", project_path(repo)?), 10)?;
    if let Some(tag) = tags
        .iter()
        .find(|tag| normalize_version_text(&tag.name) == version)
    {
        return source_outcome(
            request,
            repo,
            &tag.name,
            &tag.name,
            checked_sha(&tag.commit.id)?,
        )
        .map(Some);
    }
    exact_tp2_outcome(client, request, repo, version)
}

fn exact_tp2_outcome<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    version: &str,
) -> Result<Option<Step2UpdateCheckOutcome>, String> {
    let (branch, sha) = branch_head(client, repo, None)?;
    let path = project_path(repo)?;
    let entries: Vec<GitLabTreeEntry> = client.collect(
        &format!(
            "{path}/repository/tree?recursive=true&ref={}",
            encode_component(&sha)
        ),
        3,
    )?;
    let expected = mod_downloads::normalize_mod_download_tp2(&request.tp_file);
    let paths: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry.kind == "blob"
                && entry.path.to_ascii_lowercase().ends_with(".tp2")
                && mod_downloads::normalize_mod_download_tp2(&entry.path) == expected
        })
        .collect();
    if paths.len() > 8 {
        return Err("GitLab exact-version source scan exceeds the file limit".to_string());
    }
    for entry in paths {
        let text = client.get_text(
            &format!(
                "{path}/repository/files/{}/raw?ref={}",
                encode_component(&entry.path),
                encode_component(&sha)
            ),
            256 * 1024,
        )?;
        if parse_tp2_version(&text).is_some_and(|found| normalize_version_text(&found) == version) {
            return source_outcome(
                request,
                repo,
                &format!("{branch}@{sha}"),
                &format!("{branch}@{sha}"),
                &sha,
            )
            .map(Some);
        }
    }
    Ok(None)
}

fn parse_tp2_version(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let prefix = line.get(..7)?;
        if !prefix.eq_ignore_ascii_case("version") {
            return None;
        }
        let remainder = line.get(7..)?;
        if !remainder.starts_with(|ch: char| ch.is_whitespace() || matches!(ch, '~' | '"' | '\'')) {
            return None;
        }
        let remainder = remainder.trim();
        let first = remainder.chars().next()?;
        let value = if matches!(first, '~' | '"' | '\'') {
            remainder
                .get(first.len_utf8()..)?
                .split(first)
                .next()?
                .trim()
        } else {
            remainder.split_whitespace().next()?
        };
        (!value.is_empty()).then(|| value.to_string())
    })
}

#[cfg(test)]
mod gitlab_backend {
    use serde_json::{Value, json};

    use super::{GitLabResolutionRequest, check_gitlab_download_page};
    use crate::app::app_step2_update_check::{
        Step2PackageKind, Step2UpdateCheckOutcome, Step2UpdateCheckRequest,
    };
    use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
    use crate::app::app_step2_update_gitlab_http::{GitLabClient, project_path};

    const REPO: &str = "Group/Sub/Mod";
    const SHA: &str = "abcdef1234567890abcdef1234567890abcdef12";

    fn request() -> Step2UpdateCheckRequest {
        Step2UpdateCheckRequest {
            provider: Some(crate::app::mod_downloads::RepositoryProvider::GitLab),
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            game_tab: "BGEE".to_string(),
            tp_file: "Mod/setup-Mod.tp2".to_string(),
            label: "Chosen name".to_string(),
            source_id: "kept-source-id".to_string(),
            repo: REPO.to_string(),
            exact_github: vec!["github/wrong".to_string()],
            source_url: format!("https://gitlab.com/{REPO}"),
            channel: Some("release".to_string()),
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: None,
            pkg: None,
            requested_version: None,
        }
    }

    fn project(fixture: &Fixture, repo: &str) {
        fixture.json(
            &project_path(repo).unwrap(),
            &json!({"path_with_namespace": repo, "default_branch": "Main/Case"}),
        );
    }

    fn releases(fixture: &Fixture, repo: &str, values: &Value) {
        fixture.json(
            &format!(
                "{}/releases?order_by=released_at&sort=desc&per_page=100&page=1",
                project_path(repo).unwrap()
            ),
            values,
        );
    }

    fn release(tag: &str, timestamp: &str, assets: &Value) -> Value {
        json!({"tag_name": tag, "released_at": timestamp, "assets": {"links": assets}})
    }

    fn package(name: &str) -> Value {
        json!({"name": name, "url": format!("https://downloads.invalid/{name}")})
    }

    fn resolve(
        fixture: &Fixture,
        request: &Step2UpdateCheckRequest,
        alternatives: &[String],
    ) -> Step2UpdateCheckOutcome {
        let clock = Clock::default();
        let client = GitLabClient::new(fixture, &clock, Some("gitlab-only-fixture-token")).unwrap();
        let result = check_gitlab_download_page(
            &client,
            &GitLabResolutionRequest {
                request,
                exact_gitlab: alternatives,
            },
        );
        fixture.finish();
        assert!(
            fixture
                .calls
                .borrow()
                .iter()
                .all(|(url, token)| url.starts_with("https://gitlab.com/api/v4/")
                    && token.as_deref() == Some("gitlab-only-fixture-token"))
        );
        result
    }

    fn assert_archive(outcome: &Step2UpdateCheckOutcome, repo: &str) {
        assert!(outcome.error.is_none(), "{:?}", outcome.error);
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::SourceSnapshot
        ));
        assert_eq!(
            outcome.asset_url.as_deref(),
            Some(
                format!(
                    "https://gitlab.com/api/v4{}/repository/archive.zip?sha={SHA}",
                    project_path(repo).unwrap()
                )
                .as_str()
            )
        );
        assert_eq!(outcome.game_tab, "BGEE");
        assert_eq!(outcome.tp_file, "Mod/setup-Mod.tp2");
        assert_eq!(outcome.source_id, "kept-source-id");
        assert_eq!(outcome.label, "Chosen name");
    }

    #[test]
    fn commit_precedes_tag_branch_release_and_requested_version() {
        let fixture = Fixture::default();
        let mut request = request();
        request.commit = Some("abcdef1".to_string());
        request.tag = Some("Ignored/Tag".to_string());
        request.branch = Some("Ignored/Branch".to_string());
        request.release = Some("Ignored/Release".to_string());
        request.requested_version = Some("v99".to_string());
        fixture.json(
            "/projects/Group%2FSub%2FMod/repository/commits/abcdef1",
            &json!({"id": SHA}),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_archive(&outcome, REPO);
        assert_eq!(
            outcome.source_ref.as_deref(),
            Some(format!("commit@{SHA}").as_str())
        );
        assert_eq!(fixture.calls.borrow().len(), 1);
    }

    #[test]
    fn explicit_source_zip_tag_precedes_package_and_release() {
        let fixture = Fixture::default();
        let mut request = request();
        request.tag = Some("Release/Case".to_string());
        request.branch = Some("ignored".to_string());
        request.release = Some("ignored".to_string());
        request.asset = Some("win-mod.zip".to_string());
        request.pkg = Some("wzp".to_string());
        fixture.json(
            "/projects/Group%2FSub%2FMod/repository/tags/Release%2FCase",
            &json!({"name": "Release/Case", "commit": {"id": SHA}}),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_archive(&outcome, REPO);
        assert_eq!(outcome.source_ref.as_deref(), Some("Release/Case"));
        assert_eq!(fixture.calls.borrow().len(), 1);
    }

    #[test]
    fn explicit_and_default_branches_resolve_immutable_sha_with_case() {
        for selected in [Some("Feature/Case"), None] {
            let fixture = Fixture::default();
            let mut request = request();
            request.channel = Some("master".to_string());
            request.branch = selected.map(str::to_string);
            request.release = selected.map(|_| "ignored".to_string());
            project(&fixture, REPO);
            let branch = selected.unwrap_or("Main/Case");
            let encoded = crate::app::app_step2_update_gitlab_http::encode_component(branch);
            fixture.json(
                &format!("/projects/Group%2FSub%2FMod/repository/branches/{encoded}"),
                &json!({"name": branch, "commit": {"id": SHA}}),
            );
            let outcome = resolve(&fixture, &request, &[]);
            assert_archive(&outcome, REPO);
            assert_eq!(
                outcome.source_ref.as_deref(),
                Some(format!("{branch}@{SHA}").as_str())
            );
        }
    }

    #[test]
    fn missing_mismatched_and_malformed_refs_never_create_archive() {
        for value in [
            json!({"name":"other", "commit":{"id":SHA}}),
            json!({"name":"Case/Tag", "commit":{"id":"short"}}),
        ] {
            let fixture = Fixture::default();
            let mut request = request();
            request.tag = Some("Case/Tag".to_string());
            fixture.json(
                "/projects/Group%2FSub%2FMod/repository/tags/Case%2FTag",
                &value,
            );
            let outcome = resolve(&fixture, &request, &[]);
            assert!(outcome.error.is_some());
            assert!(outcome.asset_url.is_none());
        }
        let fixture = Fixture::default();
        let mut request = request();
        request.branch = Some("Missing/Branch".to_string());
        project(&fixture, REPO);
        fixture.reply(
            "/projects/Group%2FSub%2FMod/repository/branches/Missing%2FBranch",
            404,
            b"",
            &[],
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.unwrap().contains("not found or inaccessible"));
        assert!(outcome.asset_url.is_none());
    }

    #[test]
    fn explicit_release_and_named_asset_preserve_selection() {
        let fixture = Fixture::default();
        let mut request = request();
        request.release = Some("v2/Case".to_string());
        request.asset = Some("chosen.iemod".to_string());
        request.requested_version = Some("v999".to_string());
        fixture.json(
            "/projects/Group%2FSub%2FMod/releases/v2%2FCase",
            &release(
                "v2/Case",
                "1970-01-01T00:01:00Z",
                &json!([package("other.zip"), package("chosen.iemod")]),
            ),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.asset_name.as_deref(), Some("chosen.iemod"));
        assert_eq!(outcome.tag.as_deref(), Some("v2/Case"));
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::ReleaseAsset
        ));
    }

    #[test]
    fn automatic_newest_orders_published_releases_and_excludes_future() {
        let fixture = Fixture::default();
        let request = request();
        project(&fixture, REPO);
        releases(
            &fixture,
            REPO,
            &json!([
                release("old", "1970-01-01T00:01:00Z", &json!([package("old.zip")])),
                release("future", "2099-01-01T00:00:00Z", &json!([package("future.zip")])),
                {"tag_name":"upcoming", "released_at":"1970-01-01T00:16:00Z", "upcoming_release":true},
                release("new", "1970-01-01T00:15:00Z", &json!([package("new.zip")])),
                {"tag_name":"undated"}, {"tag_name":"bad-date","released_at":"garbage"}
            ]),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.tag.as_deref(), Some("new"));
        assert_eq!(outcome.asset_name.as_deref(), Some("new.zip"));
    }

    #[test]
    fn automatic_named_asset_searches_older_published_release() {
        let fixture = Fixture::default();
        let mut request = request();
        request.asset = Some("Pinned.ZIP".to_string());
        project(&fixture, REPO);
        releases(
            &fixture,
            REPO,
            &json!([
                release("v2", "1970-01-01T00:15:00Z", &json!([package("new.zip")])),
                release(
                    "v1",
                    "1970-01-01T00:01:00Z",
                    &json!([package("pinned.zip")])
                )
            ]),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_eq!(outcome.tag.as_deref(), Some("v1"));
        assert_eq!(outcome.asset_name.as_deref(), Some("pinned.zip"));
        assert!(outcome.error.is_none());
    }

    #[test]
    fn package_preferences_and_current_os_use_existing_rules() {
        for (pkg, expected) in [
            (Some("iemod"), "mod.iemod"),
            (Some("wzp"), "win-mod.zip"),
            (None, "win-mod.zip"),
        ] {
            let fixture = Fixture::default();
            let mut request = request();
            request.release = Some("v1".to_string());
            request.pkg = pkg.map(str::to_string);
            fixture.json(
                "/projects/Group%2FSub%2FMod/releases/v1",
                &release(
                    "v1",
                    "1970-01-01T00:01:00Z",
                    &json!([
                        package("lin-mod.zip"),
                        package("win-mod.zip"),
                        package("mod.iemod")
                    ]),
                ),
            );
            let outcome = resolve(&fixture, &request, &[]);
            assert!(outcome.error.is_none());
            assert_eq!(outcome.asset_name.as_deref(), Some(expected));
        }
    }

    #[test]
    fn missing_package_falls_back_to_immutable_release_source() {
        let fixture = Fixture::default();
        let mut request = request();
        request.release = Some("v1".to_string());
        request.pkg = Some("iemod".to_string());
        fixture.json(
            "/projects/Group%2FSub%2FMod/releases/v1",
            &release("v1", "1970-01-01T00:01:00Z", &json!([package("other.zip")])),
        );
        fixture.json(
            "/projects/Group%2FSub%2FMod/repository/tags/v1",
            &json!({"name":"v1","commit":{"id":SHA}}),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_archive(&outcome, REPO);
    }

    #[test]
    fn prerelease_intent_is_visible_and_sends_no_request() {
        for channel in ["pre-release", "preonly", "prerelease"] {
            let fixture = Fixture::default();
            let mut request = request();
            request.channel = Some(channel.to_string());
            let outcome = resolve(&fixture, &request, &[]);
            assert!(
                outcome
                    .error
                    .unwrap()
                    .contains("does not provide prerelease")
            );
            assert!(fixture.calls.borrow().is_empty());
        }
    }

    #[test]
    fn empty_malformed_and_denied_release_lists_are_distinct_failures() {
        for (status, body, expected) in [
            (200, "[]", "No published"),
            (200, "{}", "Invalid GitLab API response"),
            (404, "[]", "not found or inaccessible"),
            (403, "[]", "access denied"),
        ] {
            let fixture = Fixture::default();
            let request = request();
            project(&fixture, REPO);
            fixture.reply("/projects/Group%2FSub%2FMod/releases?order_by=released_at&sort=desc&per_page=100&page=1", status, body.as_bytes(), &[]);
            let outcome = resolve(&fixture, &request, &[]);
            assert!(outcome.error.unwrap().contains(expected));
            assert!(outcome.asset_url.is_none());
        }
    }

    #[test]
    fn unsafe_or_missing_named_assets_do_not_choose_other_package() {
        for (links, expected) in [
            (
                json!([{"name":"wanted.zip","url":"https://user:pass@evil.invalid/file.zip"}]),
                "unsafe download",
            ),
            (json!([package("other.zip")]), "asset not found"),
        ] {
            let fixture = Fixture::default();
            let mut request = request();
            request.release = Some("v1".to_string());
            request.asset = Some("wanted.zip".to_string());
            fixture.json(
                "/projects/Group%2FSub%2FMod/releases/v1",
                &release("v1", "1970-01-01T00:01:00Z", &links),
            );
            let outcome = resolve(&fixture, &request, &[]);
            assert!(outcome.error.unwrap().contains(expected));
            assert!(outcome.asset_url.is_none());
        }
    }

    fn exact_setup(fixture: &Fixture, repo: &str, values: &Value) {
        project(fixture, repo);
        releases(fixture, repo, values);
    }

    fn exact_source_scan(fixture: &Fixture, repo: &str, files: &Value) {
        let path = project_path(repo).unwrap();
        fixture.json(
            &format!("{path}/repository/tags?per_page=100&page=1"),
            &json!([]),
        );
        project(fixture, repo);
        fixture.json(
            &format!("{path}/repository/branches/Main%2FCase"),
            &json!({"name":"Main/Case","commit":{"id":SHA}}),
        );
        fixture.json(
            &format!("{path}/repository/tree?recursive=true&ref={SHA}&per_page=100&page=1"),
            files,
        );
    }

    #[test]
    fn exact_release_wins_before_tags_tp2_and_alternatives() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        exact_setup(
            &fixture,
            REPO,
            &json!([release(
                "v1.2",
                "1970-01-01T00:01:00Z",
                &json!([package("exact.zip")])
            )]),
        );
        let outcome = resolve(&fixture, &request, &["Other/Alternative".to_string()]);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.asset_name.as_deref(), Some("exact.zip"));
        assert_eq!(outcome.tag.as_deref(), Some("v1.2"));
    }

    #[test]
    fn exact_tag_fallback_uses_normalized_version_and_immutable_sha() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        exact_setup(
            &fixture,
            REPO,
            &json!([release(
                "v99",
                "1970-01-01T00:01:00Z",
                &json!([package("wrong-newest.zip")])
            )]),
        );
        fixture.json(
            "/projects/Group%2FSub%2FMod/repository/tags?per_page=100&page=1",
            &json!([{"name":"v1.2","commit":{"id":SHA}}]),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_archive(&outcome, REPO);
        assert_eq!(outcome.source_ref.as_deref(), Some("v1.2"));
    }

    #[test]
    fn exact_tp2_fallback_reads_encoded_file_at_same_immutable_sha() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        exact_setup(&fixture, REPO, &json!([]));
        exact_source_scan(
            &fixture,
            REPO,
            &json!([{"path":"Mod/setup-Mod.tp2", "type":"blob"}, {"path":"unrelated.tp2", "type":"blob"}]),
        );
        fixture.reply(
            &format!(
                "/projects/Group%2FSub%2FMod/repository/files/Mod%2Fsetup-Mod.tp2/raw?ref={SHA}"
            ),
            200,
            b"BACKUP ~mod/backup~\nVERSION ~v1.2~",
            &[],
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert_archive(&outcome, REPO);
        assert_eq!(
            outcome.source_ref.as_deref(),
            Some(format!("Main/Case@{SHA}").as_str())
        );
    }

    #[test]
    fn exact_alternative_is_deterministic_and_never_uses_github_alternatives() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        exact_setup(&fixture, REPO, &json!([]));
        exact_source_scan(&fixture, REPO, &json!([]));
        exact_setup(
            &fixture,
            "Other/Alternative",
            &json!([release(
                "v1.2",
                "1970-01-01T00:01:00Z",
                &json!([package("alternative.zip")])
            )]),
        );
        let outcome = resolve(
            &fixture,
            &request,
            &[
                REPO.to_string(),
                "Other/Alternative".to_string(),
                "Unused/Repo".to_string(),
            ],
        );
        assert!(outcome.error.is_none());
        assert_eq!(outcome.asset_name.as_deref(), Some("alternative.zip"));
        assert_eq!(outcome.source_url, "https://gitlab.com/Other/Alternative");
    }

    #[test]
    fn exact_missing_version_never_returns_newest_or_branch() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        exact_setup(
            &fixture,
            REPO,
            &json!([release(
                "v99",
                "1970-01-01T00:01:00Z",
                &json!([package("wrong-newest.zip")])
            )]),
        );
        exact_source_scan(
            &fixture,
            REPO,
            &json!([{"path":"Mod/setup-Mod.tp2", "type":"blob"}]),
        );
        fixture.reply(
            &format!(
                "/projects/Group%2FSub%2FMod/repository/files/Mod%2Fsetup-Mod.tp2/raw?ref={SHA}"
            ),
            200,
            b"VERSION ~v99~",
            &[],
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.unwrap().contains("no newest fallback"));
        assert!(outcome.asset_url.is_none());
    }

    #[test]
    fn default_intent_without_releases_uses_default_branch_but_stable_does_not() {
        let fixture = Fixture::default();
        let mut request = request();
        request.channel = None;
        project(&fixture, REPO);
        releases(&fixture, REPO, &json!([]));
        project(&fixture, REPO);
        fixture.json(
            "/projects/Group%2FSub%2FMod/repository/branches/Main%2FCase",
            &json!({"name":"Main/Case","commit":{"id":SHA}}),
        );
        assert_archive(&resolve(&fixture, &request, &[]), REPO);
        let fixture = Fixture::default();
        request.channel = Some("stable".to_string());
        project(&fixture, REPO);
        releases(&fixture, REPO, &json!([]));
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.unwrap().contains("No published"));
        assert!(outcome.asset_url.is_none());
    }

    #[test]
    fn named_link_label_uses_url_filename_and_skips_nonpackage_link_types() {
        let fixture = Fixture::default();
        let mut request = request();
        request.release = Some("v1".to_string());
        request.asset = Some("Windows download".to_string());
        fixture.json("/projects/Group%2FSub%2FMod/releases/v1", &release("v1", "1970-01-01T00:01:00Z", &json!([
            {"name":"preview.zip","url":"https://downloads.invalid/preview.zip","link_type":"image"},
            {"name":"Windows download","url":"https://downloads.invalid/win-mod.zip"}
        ])));
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.is_none());
        assert_eq!(outcome.asset_name.as_deref(), Some("win-mod.zip"));
        assert_eq!(
            outcome.asset_url.as_deref(),
            Some("https://downloads.invalid/win-mod.zip")
        );
    }

    #[test]
    fn exact_alternative_and_tp2_scan_limits_fail_without_newest() {
        let fixture = Fixture::default();
        let mut request = request();
        request.requested_version = Some("1.2".to_string());
        let alternatives = vec!["Other/Alternative".to_string(); 11];
        assert!(
            resolve(&fixture, &request, &alternatives)
                .error
                .unwrap()
                .contains("Too many")
        );
        assert!(fixture.calls.borrow().is_empty());
        let fixture = Fixture::default();
        exact_setup(&fixture, REPO, &json!([]));
        exact_source_scan(
            &fixture,
            REPO,
            &json!(vec![json!({"path":"Mod/setup-Mod.tp2","type":"blob"}); 9]),
        );
        let outcome = resolve(&fixture, &request, &[]);
        assert!(outcome.error.unwrap().contains("file limit"));
        assert!(outcome.asset_url.is_none());
    }
}
