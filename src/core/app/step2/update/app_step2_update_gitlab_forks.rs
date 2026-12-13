// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use serde::Deserialize;

use super::app_step2_update_gitlab_http::{
    GitLabClient, GitLabClock, GitLabTransport, project_path,
};
use super::mod_downloads::{RepositoryProvider, normalize_gitlab_repository};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryForkChoice {
    pub(crate) provider: RepositoryProvider,
    pub(crate) full_name: String,
    pub(crate) web_url: String,
    pub(crate) namespace: String,
    pub(crate) default_branch: Option<String>,
    pub(crate) updated_at: Option<String>,
}

#[derive(Deserialize)]
struct GitLabFork {
    path_with_namespace: String,
    web_url: String,
    #[serde(default)]
    default_branch: Option<String>,
    #[serde(default)]
    last_activity_at: Option<String>,
}

pub(crate) fn fetch_gitlab_forks<T: GitLabTransport, C: GitLabClock>(
    client: &GitLabClient<'_, T, C>,
    repo: &str,
) -> Result<Vec<RepositoryForkChoice>, String> {
    let path = project_path(repo)?;
    let _: super::app_step2_update_gitlab::GitLabProject = client.get_json(&path)?;
    let forks: Vec<GitLabFork> = client.collect(&format!("{path}/forks"), 10)?;
    forks.into_iter().map(fork_choice).collect()
}

fn fork_choice(fork: GitLabFork) -> Result<RepositoryForkChoice, String> {
    let full_name =
        normalize_gitlab_repository(&fork.path_with_namespace).map_err(str::to_string)?;
    let web_repo = normalize_gitlab_repository(&fork.web_url).map_err(str::to_string)?;
    if full_name != web_repo {
        return Err("GitLab fork returned inconsistent repository identity".to_string());
    }
    let namespace = full_name
        .rsplit_once('/')
        .map_or("", |(namespace, _)| namespace)
        .to_string();
    Ok(RepositoryForkChoice {
        provider: RepositoryProvider::GitLab,
        web_url: format!("https://gitlab.com/{full_name}"),
        full_name,
        namespace,
        default_branch: fork.default_branch,
        updated_at: fork.last_activity_at,
    })
}

#[cfg(test)]
mod gitlab_backend {
    use serde_json::json;

    use super::fetch_gitlab_forks;
    use crate::app::app_step2_update_gitlab_http::GitLabClient;
    use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
    use crate::app::mod_downloads::RepositoryProvider;

    #[test]
    fn paginated_forks_keep_provider_subgroup_and_web_identity() {
        let fixture = Fixture::default();
        let clock = Clock::default();
        fixture.json(
            "/projects/Group%2FSub%2FMod",
            &json!({"path_with_namespace":"Group/Sub/Mod"}),
        );
        fixture.reply("/projects/Group%2FSub%2FMod/forks?per_page=100&page=1", 200,
            br#"[{"path_with_namespace":"Other/Nested/Mod","web_url":"https://gitlab.com/Other/Nested/Mod","default_branch":"Feature/Case","last_activity_at":"2026-01-01T00:00:00Z"}]"#,
            &[("X-Next-Page", "2")]);
        fixture.json("/projects/Group%2FSub%2FMod/forks?per_page=100&page=2", &json!([{"path_with_namespace":"Second/Mod", "web_url":"https://gitlab.com/Second/Mod"}]));
        let client = GitLabClient::new(&fixture, &clock, None).unwrap();
        let forks = fetch_gitlab_forks(&client, "Group/Sub/Mod").unwrap();
        assert_eq!(forks.len(), 2);
        assert_eq!(forks[0].provider, RepositoryProvider::GitLab);
        assert_eq!(forks[0].full_name, "Other/Nested/Mod");
        assert_eq!(forks[0].namespace, "Other/Nested");
        assert_eq!(forks[0].web_url, "https://gitlab.com/Other/Nested/Mod");
        assert_eq!(forks[0].default_branch.as_deref(), Some("Feature/Case"));
        assert_eq!(forks[0].updated_at.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(forks[1].namespace, "Second");
        assert!(forks[1].default_branch.is_none());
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
    fn foreign_mismatched_and_malformed_fork_records_fail_visibly() {
        for value in [
            json!([{"path_with_namespace":"Other/Mod", "web_url":"https://evil.invalid/Other/Mod"}]),
            json!([{"path_with_namespace":"Other/Mod", "web_url":"https://gitlab.com/Different/Mod"}]),
            json!([{"path_with_namespace":"Other/Mod"}]),
        ] {
            let fixture = Fixture::default();
            let clock = Clock::default();
            fixture.json("/projects/g%2Fp", &json!({"path_with_namespace":"g/p"}));
            fixture.json("/projects/g%2Fp/forks?per_page=100&page=1", &value);
            let client =
                GitLabClient::new(&fixture, &clock, Some("gitlab-only-fixture-token")).unwrap();
            assert!(fetch_gitlab_forks(&client, "g/p").is_err());
            fixture.finish();
        }
    }
}
