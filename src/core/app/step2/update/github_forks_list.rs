// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use crate::app::state::{Step2DiscoveredFork, VersionsSheet, WizardState};

type ForksResult = Result<Vec<Step2DiscoveredFork>, String>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum ForksStatus {
    #[default]
    Idle,
    Loading,
    Ready(Vec<Step2DiscoveredFork>),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ForksListState {
    pub(crate) provider: Option<super::mod_downloads::RepositoryProvider>,
    pub(crate) context: Option<super::github_release_list::RepositorySession>,
    pub(crate) request_id: u64,
    pub(crate) repo: String,
    pub(crate) status: ForksStatus,
}

pub(crate) struct ForksFetch {
    pub(crate) key: super::gitlab_release_list::RepositoryResultKey,
    pub(crate) request_id: u64,
    pub(crate) rx: Receiver<ForksResult>,
}

impl ForksListState {
    pub(crate) fn begin(
        repo: String,
        provider: super::mod_downloads::RepositoryProvider,
        context: Option<super::github_release_list::RepositorySession>,
    ) -> Self {
        Self {
            repo,
            provider: Some(provider),
            context,
            request_id: super::github_release_list::next_request_id(),
            status: ForksStatus::Loading,
        }
    }
    pub(crate) fn key(&self) -> super::gitlab_release_list::RepositoryResultKey {
        super::gitlab_release_list::RepositoryResultKey {
            provider: self
                .provider
                .unwrap_or(super::mod_downloads::RepositoryProvider::GitHub),
            repo: self.repo.clone(),
            account_generation: self
                .context
                .as_ref()
                .map_or(0, |context| context.generation),
        }
    }
}

fn fetch_repository_forks<T, A, C>(
    context: &super::github_release_list::RepositorySession,
    repo: &str,
    client_id: Option<&str>,
    oauth: &T,
    api: &A,
    clock: &C,
) -> ForksResult
where
    T: super::app_step1_gitlab_oauth::GitLabOAuthTransport,
    A: super::app_step2_update_gitlab_http::GitLabTransport,
    C: super::app_step2_update_gitlab_http::GitLabClock,
{
    context.with_client(client_id, oauth, api, clock, |client| {
        super::app_step2_update_gitlab_forks::fetch_gitlab_forks(client, repo)
            .map(convert_gitlab_forks)
    })
}

fn convert_gitlab_forks(
    forks: Vec<super::app_step2_update_gitlab_forks::RepositoryForkChoice>,
) -> Vec<Step2DiscoveredFork> {
    forks
        .into_iter()
        .map(|fork| Step2DiscoveredFork {
            provider: fork.provider,
            full_name: fork.full_name,
            html_url: fork.web_url,
            owner_login: fork.namespace,
            default_branch: fork.default_branch.unwrap_or_default(),
            updated_at: fork.updated_at.unwrap_or_default(),
        })
        .collect()
}

pub(crate) fn spawn_forks_fetch(list: &ForksListState) -> ForksFetch {
    let (tx, rx) = mpsc::channel::<ForksResult>();
    let repo = list.repo.clone();
    let provider = list.key().provider;
    let context = list.context.clone();
    thread::spawn(move || {
        let result = match provider {
            super::mod_downloads::RepositoryProvider::GitHub => {
                super::app_step2_update_github_forks::fetch_github_forks(&repo)
            }
            super::mod_downloads::RepositoryProvider::GitLab => context
                .ok_or_else(|| "GitLab session is unavailable".to_string())
                .and_then(|context| {
                    let api = super::app_step2_update_gitlab_http::UreqGitLabTransport::default();
                    let oauth = super::app_step1_gitlab_oauth::UreqGitLabOAuthTransport::default();
                    let cancel = std::sync::atomic::AtomicBool::new(false);
                    let clock =
                        super::app_step2_update_gitlab_http::SystemGitLabClock { cancel: &cancel };
                    fetch_repository_forks(
                        &context,
                        &repo,
                        super::public_client_id(),
                        &oauth,
                        &api,
                        &clock,
                    )
                }),
        };
        let _ = tx.send(result);
    });
    ForksFetch {
        key: list.key(),
        request_id: list.request_id,
        rx,
    }
}

pub(crate) fn poll_forks(state: &mut ForksListState, fetch: &mut Option<ForksFetch>) {
    if state.provider == Some(super::mod_downloads::RepositoryProvider::GitLab)
        && state
            .context
            .as_ref()
            .is_none_or(|context| !context.is_current())
    {
        *state = ForksListState::default();
        *fetch = None;
        return;
    }
    if let Some(active) = fetch.as_ref() {
        let current = active.key == state.key()
            && active.request_id == state.request_id
            && state.status == ForksStatus::Loading;
        match active.rx.try_recv() {
            Ok(result) => {
                if current {
                    state.status = result.map_or_else(ForksStatus::Failed, ForksStatus::Ready);
                }
                *fetch = None;
                return;
            }
            Err(TryRecvError::Disconnected) => {
                if current {
                    state.status = ForksStatus::Failed("The fork lookup stopped".to_string());
                }
                *fetch = None;
                return;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    if state.status == ForksStatus::Loading
        && fetch
            .as_ref()
            .is_none_or(|active| active.key != state.key() || active.request_id != state.request_id)
    {
        *fetch = Some(spawn_forks_fetch(state));
    }
}

pub(crate) fn poll_forks_sheet(state: &mut WizardState, fetch: &mut Option<ForksFetch>) {
    let step2 = &mut state.step2;
    if step2.versions_ui.sheet != Some(VersionsSheet::Forks) {
        *fetch = None;
        if step2.forks_list.status == ForksStatus::Loading {
            step2.forks_list.status = ForksStatus::Idle;
        }
        return;
    }
    poll_forks(&mut step2.forks_list, fetch);
    match std::mem::take(&mut step2.forks_list.status) {
        ForksStatus::Ready(forks) => step2.mod_download_forks = forks,
        ForksStatus::Failed(err) => step2.mod_download_forks_popup_error = Some(err),
        still_waiting => step2.forks_list.status = still_waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_fork(full_name: &str) -> Step2DiscoveredFork {
        Step2DiscoveredFork {
            provider: crate::app::mod_downloads::RepositoryProvider::GitHub,
            full_name: full_name.to_string(),
            html_url: format!("https://github.com/{full_name}"),
            owner_login: full_name.split('/').next().unwrap_or_default().to_string(),
            default_branch: "master".to_string(),
            updated_at: "2026-09-27T00:00:00Z".to_string(),
        }
    }

    fn loading(repo: &str) -> ForksListState {
        ForksListState {
            provider: Some(super::super::mod_downloads::RepositoryProvider::GitHub),
            context: None,
            request_id: 1,
            repo: repo.to_string(),
            status: ForksStatus::Loading,
        }
    }

    fn filled_fetch(repo: &str, result: ForksResult) -> ForksFetch {
        let (tx, rx) = mpsc::channel::<ForksResult>();
        tx.send(result).expect("channel open");
        ForksFetch {
            key: super::super::gitlab_release_list::RepositoryResultKey {
                provider: super::super::mod_downloads::RepositoryProvider::GitHub,
                repo: repo.to_string(),
                account_generation: 0,
            },
            request_id: 1,
            rx,
        }
    }

    #[test]
    fn stale_repo_result_is_discarded() {
        let mut state = loading("owner/a");
        let mut fetch = Some(filled_fetch("owner/b", Ok(vec![sample_fork("someone/b")])));

        poll_forks(&mut state, &mut fetch);

        assert_eq!(state.status, ForksStatus::Loading);
        assert_eq!(state.repo, "owner/a");
        assert!(fetch.is_none());
    }

    #[test]
    fn failed_fetch_sets_failed() {
        let mut state = loading("owner/a");
        let mut fetch = Some(filled_fetch("owner/a", Err("rate limited".to_string())));

        poll_forks(&mut state, &mut fetch);

        assert_eq!(
            state.status,
            ForksStatus::Failed("rate limited".to_string())
        );
        assert!(fetch.is_none());
    }

    #[test]
    fn matching_result_fills_the_sheet_and_goes_idle() {
        let mut state = WizardState::default();
        state.step2.versions_ui.sheet = Some(VersionsSheet::Forks);
        state.step2.forks_list = loading("owner/a");
        let mut fetch = Some(filled_fetch("owner/a", Ok(vec![sample_fork("someone/a")])));

        poll_forks_sheet(&mut state, &mut fetch);

        assert_eq!(state.step2.forks_list.status, ForksStatus::Idle);
        assert_eq!(state.step2.mod_download_forks.len(), 1);
        assert_eq!(state.step2.mod_download_forks[0].full_name, "someone/a");
        assert!(fetch.is_none());
    }

    #[test]
    fn closed_sheet_drops_the_lookup() {
        let mut state = WizardState::default();
        state.step2.forks_list = loading("owner/a");
        let mut fetch = Some(filled_fetch("owner/a", Ok(vec![sample_fork("someone/a")])));

        poll_forks_sheet(&mut state, &mut fetch);

        assert_eq!(state.step2.forks_list.status, ForksStatus::Idle);
        assert_eq!(state.step2.mod_download_forks.len(), 0);
        assert!(fetch.is_none());
    }
}

#[cfg(test)]
mod gitlab_gl4_tests {
    use super::*;
    use crate::app::app_step2_update_gitlab_http::gitlab_backend::{Clock, Fixture};
    use crate::app::github_release_list::gitlab_gl4_tests::{NoOAuth, context, session};
    use crate::app::mod_downloads::RepositoryProvider;
    #[test]
    fn gitlab_actual_fork_worker_preserves_nested_provider_into_unsaved_editor() {
        let session = session();
        let api = Fixture::default();
        api.json(
            "/projects/Group%2FSub%2FMod",
            &serde_json::json!({"path_with_namespace":"Group/Sub/Mod"}),
        );
        api.json("/projects/Group%2FSub%2FMod/forks?per_page=100&page=1", &serde_json::json!([{"path_with_namespace":"Other/Nested/Mod","web_url":"https://gitlab.com/Other/Nested/Mod","default_branch":"Feature/Case"}]));
        let forks = fetch_repository_forks(
            &context(&session),
            "Group/Sub/Mod",
            None,
            &NoOAuth,
            &api,
            &Clock::default(),
        )
        .unwrap();
        assert_eq!(forks[0].provider, RepositoryProvider::GitLab);
        assert_eq!(forks[0].owner_login, "Other/Nested");
        assert_eq!(forks[0].html_url, "https://gitlab.com/Other/Nested/Mod");
        let form = crate::ui::workspace::versions::versions_sheets::seed_source_form_from_fork(
            "mod",
            "Chosen name",
            &forks[0],
        );
        assert_eq!(form.kind, crate::app::source_form::SourceKind::GitLab);
        assert_eq!(form.repo, "Other/Nested/Mod");
        assert_eq!(form.branch, "Feature/Case");
        let source = crate::app::source_form::to_source(&form);
        assert!(source.github.is_none());
        assert_eq!(source.gitlab.as_deref(), Some("Other/Nested/Mod"));
        assert!(api.calls.borrow().iter().all(|(_, token)| token.is_none()));
        api.finish();
    }
    #[test]
    fn gitlab_actual_fork_poll_rejects_late_provider_generation_and_incarnation() {
        for mode in [
            "provider",
            "repo",
            "generation",
            "incarnation",
            "current",
            "disconnect",
        ] {
            let session = session();
            let mut list = ForksListState::begin(
                "Group/Sub/Mod".to_string(),
                RepositoryProvider::GitLab,
                Some(context(&session)),
            );
            let mut key = list.key();
            let mut request_id = list.request_id;
            match mode {
                "provider" => key.provider = RepositoryProvider::GitHub,
                "repo" => key.repo = "Other/Mod".to_string(),
                "generation" => key.account_generation += 1,
                "incarnation" => request_id += 1,
                "disconnect" => {
                    let ticket = session.begin(false).unwrap();
                    session.finish_empty(&ticket).unwrap();
                }
                _ => {}
            }
            let (tx, rx) = mpsc::channel();
            tx.send(Err("late result".to_string())).unwrap();
            let mut fetch = Some(ForksFetch {
                key,
                request_id,
                rx,
            });
            poll_forks(&mut list, &mut fetch);
            match mode {
                "current" => {
                    assert_eq!(list.status, ForksStatus::Failed("late result".to_string()));
                }
                "disconnect" => assert_eq!(list, ForksListState::default()),
                _ => assert_eq!(list.status, ForksStatus::Loading),
            }
            assert!(fetch.is_none());
        }
    }
}
