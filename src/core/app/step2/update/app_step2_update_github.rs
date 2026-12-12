// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::io::Read;

use serde::Deserialize;

use super::app_step2_update_check::{
    Step2PackageKind, Step2UpdateCheckOutcome, Step2UpdateCheckRequest, failed_outcome,
};
use crate::app::mod_downloads;
use crate::parser::weidu_version::normalize_version_text;

pub(super) fn check_github_download_page(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    if let Some(commit) = request.commit.as_deref() {
        return commit_source_outcome(request, commit);
    }
    if let Some(tag) = request.tag.as_deref() {
        return tag_source_outcome(agent, request, tag);
    }
    if let Some(branch) = request.branch.as_deref() {
        return branch_source_outcome(agent, request, branch);
    }
    if let Some(release) = request.release.as_deref() {
        return release_source_outcome(agent, request, release);
    }
    if request.requested_version.is_some() {
        return check_github_exact_version_download_page(agent, request);
    }
    if request.channel.is_some() || request.asset.is_some() || request.pkg.is_some() {
        return check_github_modhub_download_page(agent, request);
    }
    check_github_default_api_download_page(agent, request)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitHubChannel {
    Stable,
    Pre,
    PreOnly,
    Master,
    IFeelLucky,
}

fn check_github_modhub_download_page(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    let channel = requested_github_channel(request.channel.as_deref());
    if (request.asset.is_some() || request.pkg.is_some())
        && matches!(channel, GitHubChannel::Master | GitHubChannel::IFeelLucky)
    {
        return failed_outcome(
            request.clone(),
            "GitHub channel does not support asset selection",
        );
    }
    if matches!(channel, GitHubChannel::Master) {
        return repo_source_outcome(agent, request);
    }
    let releases = match fetch_github_releases(agent, &request.repo) {
        Ok(releases) => releases,
        Err(err) => return failed_outcome(request.clone(), &err),
    };
    if let Some(asset_name) = request.asset.as_deref() {
        if let Some(outcome) = first_named_asset_outcome(request, &releases, channel, asset_name) {
            return outcome;
        }
        return failed_outcome(
            request.clone(),
            &format!("GitHub release asset not found: {}", asset_name.trim()),
        );
    }
    if matches!(channel, GitHubChannel::Pre) && request.pkg.is_none() {
        return pre_channel_newest_outcome(request, &releases)
            .unwrap_or_else(|| repo_source_outcome(agent, request));
    }
    for release in &releases {
        if !release_matches_channel(release, channel) {
            continue;
        }
        if let Some(pkg_list) = request.pkg.as_deref() {
            if let Some(outcome) = packaged_release_outcome(request, release, pkg_list) {
                return outcome;
            }
            return tagged_source_outcome(request, release);
        }
        return tagged_source_outcome(request, release);
    }
    if matches!(channel, GitHubChannel::IFeelLucky) {
        return repo_source_outcome(agent, request);
    }
    failed_outcome(request.clone(), "no matching GitHub release found")
}

#[must_use]
fn first_named_asset_outcome(
    request: &Step2UpdateCheckRequest,
    releases: &[GitHubRelease],
    channel: GitHubChannel,
    asset_name: &str,
) -> Option<Step2UpdateCheckOutcome> {
    releases
        .iter()
        .filter(|release| release_matches_channel(release, channel))
        .find_map(|release| named_release_asset_outcome(request, release, asset_name))
}

#[must_use]
fn pre_channel_newest_outcome(
    request: &Step2UpdateCheckRequest,
    releases: &[GitHubRelease],
) -> Option<Step2UpdateCheckOutcome> {
    let release = releases.first()?;
    Some(
        release_asset_outcome(request, release)
            .unwrap_or_else(|| tagged_source_outcome(request, release)),
    )
}

fn check_github_exact_version_download_page(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    let Some(requested_version) = request.requested_version.as_deref() else {
        return failed_outcome(request.clone(), "requested version is missing");
    };
    let requested_normalized = normalize_version_text(requested_version);
    let mut candidate_repos = vec![request.repo.trim().to_string()];
    for repo in &request.exact_github {
        let repo = repo.trim();
        if repo.is_empty()
            || candidate_repos
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(repo))
        {
            continue;
        }
        candidate_repos.push(repo.to_string());
    }
    let mut first_error = None;
    for repo in candidate_repos {
        match exact_version_outcome_for_repo(agent, request, &repo, &requested_normalized) {
            Ok(Some(outcome)) => return outcome,
            Ok(None) => {}
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }
    if let Some(err) = first_error {
        return failed_outcome(request.clone(), &err);
    }
    failed_outcome(
        request.clone(),
        &format!("exact version not found: {requested_version}"),
    )
}

fn exact_version_outcome_for_repo(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
    repo: &str,
    requested_normalized: &str,
) -> Result<Option<Step2UpdateCheckOutcome>, String> {
    let request = request_for_repo(request, repo);
    let releases = fetch_github_releases(agent, &request.repo)?;
    if let Some(release) = releases
        .iter()
        .find(|release| normalize_version_text(&release.tag_name) == requested_normalized)
    {
        if let Some(asset_name) = request.asset.as_deref() {
            if let Some(outcome) = named_release_asset_outcome(&request, release, asset_name) {
                return Ok(Some(outcome));
            }
            return Ok(Some(failed_outcome(
                request.clone(),
                &format!("GitHub release asset not found: {}", asset_name.trim()),
            )));
        }
        if let Some(pkg_list) = request.pkg.as_deref() {
            if let Some(outcome) = packaged_release_outcome(&request, release, pkg_list) {
                return Ok(Some(outcome));
            }
            return Ok(Some(tagged_source_outcome(&request, release)));
        }
        if let Some(outcome) = release_asset_outcome(&request, release) {
            return Ok(Some(outcome));
        }
        return Ok(Some(tagged_source_outcome(&request, release)));
    }
    if let Ok(tags) = fetch_github_tags(agent, &request.repo)
        && let Some(tag) = tags
            .iter()
            .find(|tag| normalize_version_text(&tag.name) == requested_normalized)
    {
        return Ok(Some(tagged_tag_source_outcome(&request, tag)));
    }
    if repo_source_declares_requested_version(agent, &request, requested_normalized) {
        return Ok(Some(repo_source_outcome(agent, &request)));
    }
    Ok(None)
}

fn latest_repo_source_zip(agent: &ureq::Agent, repo: &str) -> Option<(String, String, String)> {
    let repo = fetch_github_repo(agent, repo).ok()?;
    let branch = if repo.default_branch.trim().is_empty() {
        "main".to_string()
    } else {
        repo.default_branch
    };
    let commit = fetch_github_branch_head(agent, repo.full_name.trim(), &branch).ok()?;
    let repo_name = repo.name.trim().to_string();
    Some((
        super::app_step2_update_github_ref::format_branch_head_ref(&branch, &commit.sha),
        format!("{repo_name}-{branch}-source.zip"),
        format!(
            "https://github.com/{}/archive/refs/heads/{}.zip",
            repo.full_name.trim(),
            branch
        ),
    ))
}

fn branch_source_zip(
    agent: &ureq::Agent,
    repo: &str,
    branch: &str,
) -> Option<(String, String, String)> {
    let repo = fetch_github_repo(agent, repo).ok()?;
    let branch = branch.trim();
    if branch.is_empty() {
        return None;
    }
    let commit = fetch_github_branch_head(agent, repo.full_name.trim(), branch).ok()?;
    let repo_name = repo.name.trim().to_string();
    Some((
        super::app_step2_update_github_ref::format_branch_head_ref(branch, &commit.sha),
        format!("{repo_name}-{branch}-source.zip"),
        format!(
            "https://github.com/{}/archive/refs/heads/{}.zip",
            repo.full_name.trim(),
            branch
        ),
    ))
}

fn check_github_default_api_download_page(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    let release = match fetch_latest_proper_release(agent, &request.repo) {
        Ok(Some(release)) => release,
        Ok(None) => return repo_source_outcome(agent, request),
        Err(err) => return failed_outcome(request.clone(), &err),
    };
    if let Some(outcome) = release_asset_outcome(request, &release) {
        return outcome;
    }
    tagged_source_outcome(request, &release)
}

fn requested_github_channel(value: Option<&str>) -> GitHubChannel {
    match value
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("pre-release") => GitHubChannel::Pre,
        Some("preonly") => GitHubChannel::PreOnly,
        Some("master") => GitHubChannel::Master,
        Some("ifeellucky") => GitHubChannel::IFeelLucky,
        _ => GitHubChannel::Stable,
    }
}

const fn release_matches_channel(release: &GitHubRelease, channel: GitHubChannel) -> bool {
    match channel {
        GitHubChannel::Stable => !release.prerelease,
        GitHubChannel::PreOnly => release.prerelease,
        GitHubChannel::Pre | GitHubChannel::Master | GitHubChannel::IFeelLucky => true,
    }
}

fn release_asset_outcome(
    request: &Step2UpdateCheckRequest,
    release: &GitHubRelease,
) -> Option<Step2UpdateCheckOutcome> {
    let assets = release
        .assets
        .iter()
        .map(|asset| (asset.name.as_str(), asset.browser_download_url.as_str()))
        .collect::<Vec<_>>();
    let (_, asset_name, asset_url) =
        super::app_step2_update_asset_pick::pick_release_asset_for_current_os(&assets)?;
    Some(Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(release.tag_name.clone()),
        source_ref: None,
        asset_name: Some(asset_name),
        asset_url: Some(asset_url),
        error: None,
        package_kind: Step2PackageKind::ReleaseAsset,
        version_pin_overridden: None,
        remote_file: None,
    })
}

fn packaged_release_outcome(
    request: &Step2UpdateCheckRequest,
    release: &GitHubRelease,
    pkg_list: &str,
) -> Option<Step2UpdateCheckOutcome> {
    let assets = release
        .assets
        .iter()
        .map(|asset| (asset.name.as_str(), asset.browser_download_url.as_str()))
        .collect::<Vec<_>>();
    let (_, asset_name, asset_url) =
        super::app_step2_update_asset_pick::pick_release_asset_for_pkg_list(&assets, pkg_list)?;
    Some(Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(release.tag_name.clone()),
        source_ref: None,
        asset_name: Some(asset_name),
        asset_url: Some(asset_url),
        error: None,
        package_kind: Step2PackageKind::ReleaseAsset,
        version_pin_overridden: None,
        remote_file: None,
    })
}

fn named_release_asset_outcome(
    request: &Step2UpdateCheckRequest,
    release: &GitHubRelease,
    asset_name: &str,
) -> Option<Step2UpdateCheckOutcome> {
    let assets = release
        .assets
        .iter()
        .map(|asset| (asset.name.as_str(), asset.browser_download_url.as_str()))
        .collect::<Vec<_>>();
    let (_, asset_name, asset_url) =
        super::app_step2_update_asset_pick::pick_release_asset_by_name(&assets, asset_name)?;
    Some(Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(release.tag_name.clone()),
        source_ref: None,
        asset_name: Some(asset_name),
        asset_url: Some(asset_url),
        error: None,
        package_kind: Step2PackageKind::ReleaseAsset,
        version_pin_overridden: None,
        remote_file: None,
    })
}

fn tagged_source_outcome(
    request: &Step2UpdateCheckRequest,
    release: &GitHubRelease,
) -> Step2UpdateCheckOutcome {
    let repo_name = request
        .repo
        .rsplit('/')
        .next()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("source");
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(release.tag_name.clone()),
        source_ref: None,
        asset_name: Some(format!("{repo_name}-{}-source.zip", release.tag_name)),
        asset_url: Some(release.zipball_url.clone()),
        error: None,
        package_kind: Step2PackageKind::SourceSnapshot,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn branch_source_outcome(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
    branch: &str,
) -> Step2UpdateCheckOutcome {
    if let Some((source_ref, asset_name, asset_url)) =
        branch_source_zip(agent, &request.repo, branch)
    {
        return Step2UpdateCheckOutcome {
            game_tab: request.game_tab.clone(),
            tp_file: request.tp_file.clone(),
            label: request.label.clone(),
            source_id: request.source_id.clone(),
            source_url: String::new(),
            tag: Some(source_ref),
            source_ref: None,
            asset_name: Some(asset_name),
            asset_url: Some(asset_url),
            error: None,
            package_kind: Step2PackageKind::SourceSnapshot,
            version_pin_overridden: None,
            remote_file: None,
        };
    }
    failed_outcome(
        request.clone(),
        &format!("GitHub branch not found: {}", branch.trim()),
    )
}

fn commit_source_outcome(
    request: &Step2UpdateCheckRequest,
    commit: &str,
) -> Step2UpdateCheckOutcome {
    let commit = commit.trim().trim_matches('/');
    if commit.is_empty() {
        return failed_outcome(request.clone(), "GitHub commit is empty");
    }
    let repo_name = request
        .repo
        .rsplit('/')
        .next()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("source");
    let short = commit.chars().take(7).collect::<String>();
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(format!("commit-{short}")),
        source_ref: Some(format!("commit@{commit}")),
        asset_name: Some(format!("{repo_name}-commit-{short}-source.zip")),
        asset_url: Some(format!(
            "https://github.com/{}/archive/{}.zip",
            request.repo.trim(),
            commit
        )),
        error: None,
        package_kind: Step2PackageKind::SourceSnapshot,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn release_source_outcome(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
    release: &str,
) -> Step2UpdateCheckOutcome {
    let releases = match fetch_github_releases(agent, &request.repo) {
        Ok(releases) => releases,
        Err(err) => return failed_outcome(request.clone(), &err),
    };
    release_outcome_from_releases(request, &releases, release)
}

fn release_outcome_from_releases(
    request: &Step2UpdateCheckRequest,
    releases: &[GitHubRelease],
    release: &str,
) -> Step2UpdateCheckOutcome {
    let release_name = release.trim();
    let Some(found) = releases
        .iter()
        .find(|candidate| candidate.tag_name.trim() == release_name)
    else {
        return failed_outcome(
            request.clone(),
            &format!("GitHub release not found: {release_name}"),
        );
    };
    if let Some(asset_name) = request.asset.as_deref() {
        if let Some(outcome) = named_release_asset_outcome(request, found, asset_name) {
            return outcome;
        }
        return failed_outcome(
            request.clone(),
            &format!("GitHub release asset not found: {}", asset_name.trim()),
        );
    }
    if let Some(pkg_list) = request.pkg.as_deref() {
        if let Some(outcome) = packaged_release_outcome(request, found, pkg_list) {
            return outcome;
        }
        return tagged_source_outcome(request, found);
    }
    if let Some(outcome) = release_asset_outcome(request, found) {
        return outcome;
    }
    tagged_source_outcome(request, found)
}

fn tag_source_outcome(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
    tag: &str,
) -> Step2UpdateCheckOutcome {
    let tag = tag.trim();
    if tag.is_empty() {
        return failed_outcome(request.clone(), "GitHub tag is empty");
    }
    let Ok(tags) = fetch_github_tags(agent, &request.repo) else {
        return failed_outcome(request.clone(), &format!("GitHub tag not found: {tag}"));
    };
    if let Some(found) = tags.iter().find(|found| found.name == tag) {
        return tagged_tag_source_outcome(request, found);
    }
    failed_outcome(request.clone(), &format!("GitHub tag not found: {tag}"))
}

fn tagged_tag_source_outcome(
    request: &Step2UpdateCheckRequest,
    tag: &GitHubTag,
) -> Step2UpdateCheckOutcome {
    let repo_name = request
        .repo
        .rsplit('/')
        .next()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("source");
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(tag.name.clone()),
        source_ref: None,
        asset_name: Some(format!("{repo_name}-{}-source.zip", tag.name)),
        asset_url: Some(format!(
            "https://github.com/{}/archive/refs/tags/{}.zip",
            request.repo.trim(),
            tag.name.trim()
        )),
        error: None,
        package_kind: Step2PackageKind::SourceSnapshot,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn repo_source_outcome(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    let Some((tag, asset_name, asset_url)) = latest_repo_source_zip(agent, &request.repo) else {
        return failed_outcome(request.clone(), "repo has no default branch source zip");
    };
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(tag),
        source_ref: None,
        asset_name: Some(asset_name),
        asset_url: Some(asset_url),
        error: None,
        package_kind: Step2PackageKind::SourceSnapshot,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn fetch_latest_proper_release(
    agent: &ureq::Agent,
    repo: &str,
) -> Result<Option<GitHubRelease>, String> {
    super::app_step2_update_github_http::github_api_get_json_optional(
        agent,
        &format!(
            "https://api.github.com/repos/{}/releases/latest",
            repo.trim()
        ),
    )
}

fn fetch_github_releases(agent: &ureq::Agent, repo: &str) -> Result<Vec<GitHubRelease>, String> {
    super::app_step2_update_github_http::github_api_get_json(
        agent,
        &format!(
            "https://api.github.com/repos/{}/releases?per_page=100",
            repo.trim()
        ),
    )
}

fn fetch_github_tags(agent: &ureq::Agent, repo: &str) -> Result<Vec<GitHubTag>, String> {
    super::app_step2_update_github_http::github_api_get_json(
        agent,
        &format!("https://api.github.com/repos/{}/tags", repo.trim()),
    )
}

fn fetch_github_repo(agent: &ureq::Agent, repo: &str) -> Result<GitHubRepo, String> {
    super::app_step2_update_github_http::github_api_get_json(
        agent,
        &format!("https://api.github.com/repos/{}", repo.trim()),
    )
}

fn fetch_github_branch_head(
    agent: &ureq::Agent,
    repo: &str,
    branch: &str,
) -> Result<GitHubCommitRef, String> {
    super::app_step2_update_github_http::github_api_get_json(
        agent,
        &format!(
            "https://api.github.com/repos/{}/commits/{}",
            repo.trim(),
            branch.trim()
        ),
    )
}

fn fetch_github_tree(
    agent: &ureq::Agent,
    repo: &str,
    tree_sha: &str,
) -> Result<GitHubTreeResponse, String> {
    super::app_step2_update_github_http::github_api_get_json(
        agent,
        &format!(
            "https://api.github.com/repos/{}/git/trees/{}?recursive=1",
            repo.trim(),
            tree_sha.trim()
        ),
    )
}

fn repo_source_declares_requested_version(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
    requested_normalized: &str,
) -> bool {
    let Ok(repo) = fetch_github_repo(agent, &request.repo) else {
        return false;
    };
    let branch = if repo.default_branch.trim().is_empty() {
        "main".to_string()
    } else {
        repo.default_branch.clone()
    };
    let Ok(head) = fetch_github_branch_head(agent, repo.full_name.trim(), &branch) else {
        return false;
    };
    let Ok(tree) = fetch_github_tree(agent, repo.full_name.trim(), &head.commit.tree.sha) else {
        return false;
    };
    let tp2_paths = find_repo_tp2_paths(&tree.tree, &request.tp_file);
    if tp2_paths.is_empty() {
        return false;
    }
    tp2_paths.into_iter().any(|tp2_path| {
        let Ok(tp2_text) = fetch_github_raw_text(agent, repo.full_name.trim(), &branch, &tp2_path)
        else {
            return false;
        };
        let Some(version) = parse_tp2_declared_version(&tp2_text) else {
            return false;
        };
        normalize_version_text(&version) == requested_normalized
    })
}

fn find_repo_tp2_paths(entries: &[GitHubTreeEntry], tp_file: &str) -> Vec<String> {
    let expected = mod_downloads::normalize_mod_download_tp2(tp_file);
    entries
        .iter()
        .filter(|entry| entry.kind == "blob")
        .filter_map(|entry| {
            entry
                .path
                .to_ascii_lowercase()
                .ends_with(".tp2")
                .then_some(entry.path.as_str())
        })
        .filter(|path| mod_downloads::normalize_mod_download_tp2(path) == expected)
        .map(ToString::to_string)
        .collect()
}

fn fetch_github_raw_text(
    agent: &ureq::Agent,
    repo: &str,
    branch: &str,
    path: &str,
) -> Result<String, String> {
    let uri = crate::app::http_uri(&format!(
        "https://raw.githubusercontent.com/{}/{}/{}",
        repo.trim(),
        branch.trim(),
        path
    ))
    .map_err(|err| err.to_string())?;
    let response = agent
        .get(uri)
        .header("User-Agent", "BIO-update-check")
        .call()
        .map_err(|err| err.to_string())?;
    let mut reader = response.into_body().into_reader();
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|err| err.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_tp2_declared_version(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("version"))
        {
            continue;
        }
        let value = trimmed[7..]
            .trim()
            .trim_matches(|ch: char| ch == '~' || ch == '"' || ch == '\u{27}')
            .trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

fn request_for_repo(request: &Step2UpdateCheckRequest, repo: &str) -> Step2UpdateCheckRequest {
    let mut cloned = request.clone();
    cloned.repo = repo.trim().to_string();
    cloned.exact_github.clear();
    cloned.commit = None;
    cloned
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    prerelease: bool,
    zipball_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GitHubTag {
    name: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRepo {
    full_name: String,
    name: String,
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct GitHubCommitRef {
    sha: String,
    commit: GitHubCommit,
}

#[derive(Debug, Deserialize)]
struct GitHubCommit {
    tree: GitHubTreeRef,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeRef {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeResponse {
    tree: Vec<GitHubTreeEntry>,
}

#[derive(Debug, Deserialize)]
struct GitHubTreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

#[cfg(test)]
mod tests {
    use super::{
        GitHubAsset, GitHubChannel, GitHubRelease, GitHubTag, first_named_asset_outcome,
        pre_channel_newest_outcome, release_matches_channel, release_outcome_from_releases,
        tagged_tag_source_outcome,
    };
    use crate::app::app_step2_update_check::{Step2PackageKind, Step2UpdateCheckRequest};

    fn make_request(asset: Option<&str>) -> Step2UpdateCheckRequest {
        Step2UpdateCheckRequest {
            provider: Some(crate::app::mod_downloads::RepositoryProvider::GitHub),
            exact_gitlab: Vec::new(),
            gitlab_context: None,
            game_tab: String::new(),
            tp_file: String::new(),
            label: String::new(),
            source_id: String::new(),
            repo: "owner/repo".to_string(),
            exact_github: vec![],
            source_url: String::new(),
            channel: Some("release".to_string()),
            tag: None,
            commit: None,
            branch: None,
            release: None,
            asset: asset.map(ToString::to_string),
            pkg: None,
            requested_version: None,
        }
    }

    fn make_release(tag: &str, asset_names: &[&str]) -> GitHubRelease {
        make_release_with_flag(tag, asset_names, false)
    }

    fn make_release_with_flag(tag: &str, asset_names: &[&str], prerelease: bool) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.to_string(),
            prerelease,
            zipball_url: format!("https://example.com/{tag}.zip"),
            assets: asset_names
                .iter()
                .map(|name| GitHubAsset {
                    name: name.to_string(),
                    browser_download_url: format!("https://example.com/{name}"),
                })
                .collect(),
        }
    }

    #[test]
    fn pinned_asset_on_older_release_resolves() {
        let releases = vec![
            make_release("v8.40", &["tweaks-and-tricks-v8.40.zip"]),
            make_release("v8.39", &["tweaks-and-tricks-v8.39.zip"]),
        ];
        let request = make_request(Some("tweaks-and-tricks-v8.39.zip"));
        let outcome = first_named_asset_outcome(
            &request,
            &releases,
            GitHubChannel::Stable,
            "tweaks-and-tricks-v8.39.zip",
        );
        let outcome = outcome.expect("expected Some outcome for v8.39 asset");
        assert_eq!(
            outcome.asset_name.as_deref(),
            Some("tweaks-and-tricks-v8.39.zip")
        );
        assert_eq!(outcome.tag.as_deref(), Some("v8.39"));
    }

    #[test]
    fn pinned_asset_on_no_release_returns_none() {
        let releases = vec![
            make_release("v8.40", &["tweaks-and-tricks-v8.40.zip"]),
            make_release("v8.39", &["tweaks-and-tricks-v8.39.zip"]),
        ];
        let outcome = first_named_asset_outcome(
            &make_request(Some("tweaks-and-tricks-v8.38.zip")),
            &releases,
            GitHubChannel::Stable,
            "tweaks-and-tricks-v8.38.zip",
        );
        assert!(outcome.is_none());
    }

    #[test]
    fn pre_release_channel_takes_newest_of_either_kind() {
        let releases = vec![
            make_release_with_flag("v2.0-beta", &[], true),
            make_release_with_flag("v1.9", &[], false),
        ];
        let request = make_request(None);
        let outcome = pre_channel_newest_outcome(&request, &releases).expect("expected an outcome");
        assert_eq!(outcome.tag.as_deref(), Some("v2.0-beta"));

        let releases = vec![
            make_release_with_flag("v2.1", &[], false),
            make_release_with_flag("v2.0-beta", &[], true),
        ];
        let outcome = pre_channel_newest_outcome(&request, &releases).expect("expected an outcome");
        assert_eq!(outcome.tag.as_deref(), Some("v2.1"));
    }

    #[test]
    fn preonly_channel_skips_stable_releases() {
        let stable = make_release_with_flag("v1.0", &[], false);
        let pre = make_release_with_flag("v1.0-beta", &[], true);
        assert!(!release_matches_channel(&stable, GitHubChannel::PreOnly));
        assert!(release_matches_channel(&pre, GitHubChannel::PreOnly));
        assert!(release_matches_channel(&stable, GitHubChannel::Pre));
        assert!(release_matches_channel(&pre, GitHubChannel::Pre));
    }

    #[test]
    fn pre_release_without_packages_picks_os_asset_before_source_zip() {
        let request = make_request(None);
        let with_asset = vec![make_release_with_flag("v3.0", &["mod-archive.zip"], true)];
        let outcome = pre_channel_newest_outcome(&request, &with_asset).expect("outcome");
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::ReleaseAsset
        ));
        assert_eq!(outcome.asset_name.as_deref(), Some("mod-archive.zip"));

        let without_asset = vec![make_release_with_flag("v3.0", &[], true)];
        let outcome = pre_channel_newest_outcome(&request, &without_asset).expect("outcome");
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::SourceSnapshot
        ));
    }

    #[test]
    fn release_with_asset_picks_that_file() {
        let releases = vec![
            make_release("v35.18", &["win-stratagems-v35.18.exe"]),
            make_release("v35.17", &["win-stratagems-v35.17.exe"]),
        ];
        let mut request = make_request(Some("win-stratagems-v35.17.exe"));
        request.release = Some("v35.17".to_string());
        let outcome = release_outcome_from_releases(&request, &releases, "v35.17");
        assert_eq!(
            outcome.asset_name.as_deref(),
            Some("win-stratagems-v35.17.exe")
        );
        assert_eq!(outcome.tag.as_deref(), Some("v35.17"));
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::ReleaseAsset
        ));
    }

    #[test]
    fn release_without_asset_uses_packages_then_os_pick_then_source_zip() {
        let request = make_request(None);

        let with_pkg_match = vec![make_release("v1.1", &["win-stratagems.exe"])];
        let mut pkg_request = request.clone();
        pkg_request.pkg = Some("win".to_string());
        let outcome = release_outcome_from_releases(&pkg_request, &with_pkg_match, "v1.1");
        assert_eq!(outcome.asset_name.as_deref(), Some("win-stratagems.exe"));
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::ReleaseAsset
        ));

        let with_zip_only = vec![make_release("v1.1", &["stratagems-archive.zip"])];
        let outcome = release_outcome_from_releases(&request, &with_zip_only, "v1.1");
        assert_eq!(
            outcome.asset_name.as_deref(),
            Some("stratagems-archive.zip")
        );
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::ReleaseAsset
        ));

        let with_no_assets = vec![make_release("v1.1", &[])];
        let outcome = release_outcome_from_releases(&request, &with_no_assets, "v1.1");
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::SourceSnapshot
        ));
        assert_eq!(outcome.tag.as_deref(), Some("v1.1"));
    }

    #[test]
    fn release_not_in_list_fails_with_its_name() {
        let releases = vec![make_release("v1.0", &[]), make_release("v1.1", &[])];
        let request = make_request(None);
        let outcome = release_outcome_from_releases(&request, &releases, "v9.9");
        assert_eq!(
            outcome.error.as_deref(),
            Some("GitHub release not found: v9.9")
        );
    }

    #[test]
    fn tag_ignores_release_asset_and_packages() {
        let mut request = make_request(Some("ignored-asset.zip"));
        request.release = Some("ignored-release".to_string());
        request.pkg = Some("win".to_string());
        let tag = GitHubTag {
            name: "v3.0".to_string(),
        };
        let outcome = tagged_tag_source_outcome(&request, &tag);
        assert!(matches!(
            outcome.package_kind,
            Step2PackageKind::SourceSnapshot
        ));
        assert_eq!(outcome.tag.as_deref(), Some("v3.0"));
        assert_eq!(outcome.asset_name.as_deref(), Some("repo-v3.0-source.zip"));
    }
}
