use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use swarm_domain::{
    CommitRepositoryState, CommitVerdict, PresenceDeviceId, ProviderConversationId, ProviderKind,
    SystemAccess, TaskCommit, WorkerId, WorkerProfile,
};
use swarm_terminal::{HostRequest, ProviderActivity, TerminalSize};

use super::{
    ApiError, AppState, WorkerViewFacts,
    auth::authorize_operator_credential,
    authorize, default_provider, default_terminal_columns, default_terminal_rows, parse_worker_id,
    provider_activity, require_valid_size, task_store, task_store_error,
    terminal_host::request_host,
    terminal_socket::VIEWING_ENGAGEMENT_LEASE_SECONDS,
    unix_timestamp,
    worker_runtime::{open_worker_shell, reconcile_worker_bindings, start_worker_process},
    worker_view,
};

#[derive(Debug, Deserialize)]
pub(super) struct CreateWorkerRequest {
    name: String,
    #[serde(default = "default_provider")]
    provider: ProviderKind,
    #[serde(default)]
    acknowledge_experimental_provider: bool,
    workspace: String,
    #[serde(default)]
    autostart: bool,
    #[serde(default)]
    allow_outside_roots: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct UpdateWorkerRequest {
    name: Option<String>,
    description: Option<String>,
    provider: Option<ProviderKind>,
    #[serde(default)]
    acknowledge_experimental_provider: bool,
    autostart: Option<bool>,
    /// Where this worker's repository now is. Validated exactly as it is when a
    /// worker is created, because a path that would not be accepted for a new
    /// worker is not one an existing worker should be moved to.
    workspace: Option<String>,
    #[serde(default)]
    allow_outside_roots: bool,
    /// The bee this worker wears. An empty string clears the choice and returns
    /// it to the mark derived from its id.
    mark: Option<String>,
    /// Whether this worker may READ the whole board.
    ///
    /// Reading only: it grants no authority over anything it can now see, and
    /// what the worker may ACT on is unchanged. Granted here rather than in a
    /// release so the operator can give it and take it back.
    board_read: Option<bool>,
    /// How far into the machine this worker may reach.
    ///
    /// Only this endpoint can set it, and this endpoint is operator-credentialed
    /// — which is why the audit row can honestly record the operator as its
    /// author. If an agent-facing path ever sets this, it must pass its own
    /// author rather than inheriting this one.
    system_access: Option<SystemAccess>,
    /// Whether Queen takes this worker's word as the operator's (ADR 0274).
    ///
    /// ⚠️ TAKES THE OPERATOR'S OWN CREDENTIAL, which nothing else here asks for:
    /// every agent on the machine shares the loopback trust the rest accepts,
    /// and this is the one setting by which one could speak for the operator.
    operator_word: Option<bool>,
    /// Whether Swarm keeps this worker out of shared work (ADR 0330): it hands
    /// it no shared task and no due check of its repository.
    no_shared_work: Option<bool>,
    /// Whether this worker loads the MCP servers the operator added to Claude,
    /// beside Swarm's own (ADR 0355). It takes them when it next starts.
    other_mcp: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StartWorkerRequest {
    #[serde(default = "default_terminal_rows")]
    rows: u16,
    #[serde(default = "default_terminal_columns")]
    columns: u16,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct WorkspaceView {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) kind: &'static str,
    pub(super) configured_worker_id: Option<WorkerId>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ReorderWorkersRequest {
    worker_ids: Vec<WorkerId>,
}

// One store read per roster fact, then the one place a roster row is put
// together. Splitting it would scatter that assembly across helpers.
#[allow(clippy::too_many_lines)]
pub(super) async fn list_workers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let live = reconcile_worker_bindings(&state).await?;
    let profiles = task_store(&state)?
        .list_worker_profiles()
        .map_err(|error| task_store_error(&error))?;
    let live_ids = live.keys().copied().collect::<HashSet<_>>();
    let provider_activity = provider_activity::refresh(&state, &profiles, &live_ids).await;
    let held = task_store(&state)?
        .workers_holding_for_an_answer(crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    let awaiting_operator = task_store(&state)?
        .workers_awaiting_operator()
        .map_err(|error| task_store_error(&error))?;
    let unconfirmed = task_store(&state)?
        .workers_with_unconfirmed_delivery()
        .map_err(|error| task_store_error(&error))?;
    let mut engaged = task_store(&state)?
        .engaged_devices_by_worker(crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    let relays = state.tools_relays.read().await.clone();
    let errors = state.worker_errors.read().await;
    let return_attention = task_store(&state)?
        .worker_return_attention()
        .map_err(|error| task_store_error(&error))?;
    let scout_id = task_store(&state)?
        .scout_worker_id()
        .map_err(|error| task_store_error(&error))?;
    let waking = task_store(&state)?
        .workers_being_woken()
        .map_err(|error| task_store_error(&error))?;
    let mut shared = task_store(&state)?
        .shared_repositories()
        .map_err(|error| task_store_error(&error))?;
    let mut permission_prompts = task_store(&state)?
        .permission_prompts()
        .map_err(|error| task_store_error(&error))?;
    let open_work = task_store(&state)?
        .workers_with_open_work()
        .map_err(|error| task_store_error(&error))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let projects_root = crate::provider_usage::claude_projects_root();
    let workers = profiles
        .into_iter()
        .map(|profile| {
            let running = profile
                .active_session_id
                .is_some_and(|session_id| live.contains_key(&session_id));
            let return_status = return_attention.get(&profile.id).copied();
            let runtime_error = errors.get(&profile.id).cloned().or_else(|| return_status.map(|status| match status {
                swarm_domain::WorkerReturnAttention::Failed => "Worker did not return after maintenance. Retry when ready.".to_owned(),
                swarm_domain::WorkerReturnAttention::Unconfirmed => "Worker return was interrupted before confirmation. Inspect terminal sessions before retrying.".to_owned(),
            }));
            let needs_operator = awaiting_operator.contains(&profile.id);
            let signals = profile
                .active_session_id
                .and_then(|session_id| provider_activity.get(&session_id).cloned());
            let activity = signals
                .as_ref()
                .map_or(ProviderActivity::Unknown, |seen| seen.activity);
            let background_work = signals
                .as_ref()
                .map(|seen| seen.background_work)
                .unwrap_or_default();
            let (turn_failure, auto_mode_denial) = signals
                .map(|seen| (seen.turn_failure, seen.denial))
                .unwrap_or_default();
            let tools_disconnected = running && tools_disconnected(&profile, &relays);
            let is_scout = scout_id == Some(profile.id);
            let profile_id = profile.id;
            let last_output_at = profile
                .active_session_id
                .and_then(|session_id| live.get(&session_id).copied())
                .flatten();
            // Only a running worker: a sleeping one runs no model, and the
            // model its last session ended on is no promise about its next
            // start (ADR 0334).
            let reply_model = match (running, &projects_root, &home) {
                (true, Some(projects_root), Some(home)) => {
                    state.reply_models.latest(&profile, projects_root, home)
                }
                _ => None,
            };
            let mut view = worker_view(
                profile,
                WorkerViewFacts {
                    running,
                    awaiting_operator: needs_operator,
                    runtime_error,
                    // Only for a worker that is not running: why it is resting
                    // is meaningless for one that is.
                    rest_reason: (!running)
                        .then(|| {
                            task_store(&state)
                                .ok()
                                .and_then(|store| store.last_session_end_reason(profile_id).ok())
                                .flatten()
                        })
                        .flatten(),
                    provider_activity: activity,
                    // A wake queued or in flight for this worker. Read once for
                    // the whole roster rather than per worker, because this
                    // list is rendered on every control-room poll.
                    waking_since: waking.get(&profile_id).copied(),
                    background_work,
                    system_role: is_scout.then_some("scout"),
                    last_output_at,
                    held_for_answer: held.get(&profile_id).copied(),
                    unconfirmed_delivery: unconfirmed.contains(&profile_id),
                    engaged_device: engaged.remove(&profile_id),
                    turn_failure,
                    auto_mode_denial,
                    tools_disconnected,
                    owns_open_work: open_work.contains(&profile_id),
                },
            );
            view.return_attention = return_status;
            view.shared_repository = shared.remove(&profile_id);
            view.permission_prompt = permission_prompts.remove(&profile_id);
            view.reply_model = reply_model;
            view
        })
        .collect::<Vec<_>>();
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(workers)).into_response())
}

/// A running Claude worker whose tools relay the host saw gone (ADR 0123).
/// A session the host could not say about is not reported as disconnected.
fn tools_disconnected(
    profile: &swarm_domain::WorkerProfile,
    relays: &std::collections::HashMap<swarm_domain::WorkerSessionId, bool>,
) -> bool {
    profile.provider == swarm_domain::ProviderKind::ClaudeCode
        && profile
            .active_session_id
            .and_then(|session_id| relays.get(&session_id))
            == Some(&false)
}

pub(super) async fn list_workspaces(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let profiles = task_store(&state)?
        .list_worker_profiles()
        .map_err(|error| task_store_error(&error))?;
    let workspaces = workspace_catalog(&state, &profiles).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(workspaces)).into_response())
}

pub(super) async fn workspace_catalog(
    state: &AppState,
    profiles: &[WorkerProfile],
) -> Result<Vec<WorkspaceView>, ApiError> {
    const MAX_WORKSPACES: usize = 256;
    const MAX_FOLDER_DEPTH: usize = 6;
    const MAX_SCANNED_ENTRIES: usize = 4096;
    let mut scanned = 0;
    let mut workspaces = Vec::new();
    'roots: for root in effective_workspace_roots(state)? {
        if workspaces.len() >= MAX_WORKSPACES {
            break;
        }
        if tokio::fs::try_exists(root.join(".git"))
            .await
            .unwrap_or(false)
        {
            let path = root.to_string_lossy().into_owned();
            if !workspaces
                .iter()
                .any(|entry: &WorkspaceView| entry.path == path)
            {
                workspaces.push(WorkspaceView {
                    name: root
                        .file_name()
                        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
                    configured_worker_id: profiles
                        .iter()
                        .find(|profile| profile.workspace == path)
                        .map(|profile| profile.id),
                    path,
                    kind: "repository",
                });
            }
            continue;
        }
        // Folder health is exposed alongside editable search settings. One
        // disconnected mount must not hide repositories in every other root.
        let Ok(entries) = tokio::fs::read_dir(&root).await else {
            continue;
        };
        let mut pending = VecDeque::from([(entries, 0_usize)]);
        while let Some((mut entries, depth)) = pending.pop_front() {
            while let Some(entry) = entries.next_entry().await.map_err(|_| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "workspace_catalog_unavailable",
                    "configured repository catalog could not be read",
                )
            })? {
                scanned += 1;
                if scanned > MAX_SCANNED_ENTRIES {
                    break 'roots;
                }
                if workspaces.len() >= MAX_WORKSPACES {
                    break;
                }
                let Ok(file_type) = entry.file_type().await else {
                    continue;
                };
                if !file_type.is_dir() || file_type.is_symlink() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "queen" {
                    continue;
                }
                let path = entry.path();
                let path_text = path.to_string_lossy().into_owned();
                if workspaces.iter().any(|entry| entry.path == path_text) {
                    continue;
                }
                let configured_worker_id = profiles
                    .iter()
                    .find(|profile| profile.workspace == path_text)
                    .map(|profile| profile.id);
                let repository = tokio::fs::try_exists(path.join(".git"))
                    .await
                    .unwrap_or(false);
                workspaces.push(WorkspaceView {
                    name,
                    path: path_text,
                    kind: if repository { "repository" } else { "folder" },
                    configured_worker_id,
                });
                if !repository
                    && depth < MAX_FOLDER_DEPTH
                    && let Ok(children) = tokio::fs::read_dir(&path).await
                {
                    pending.push_back((children, depth + 1));
                }
            }
            if workspaces.len() >= MAX_WORKSPACES {
                break;
            }
        }
        if workspaces.len() >= MAX_WORKSPACES {
            break;
        }
    }
    workspaces.sort_by_key(|workspace| workspace.path.to_lowercase());
    Ok(workspaces)
}

pub(super) async fn resolve_workspace_path(
    state: &AppState,
    requested: &str,
    allow_outside_roots: bool,
) -> Result<PathBuf, ApiError> {
    let canonical = canonical_workspace_folder(requested).await?;
    for root in effective_workspace_roots(state)? {
        if let Ok(root) = tokio::fs::canonicalize(root).await
            && canonical.starts_with(root)
        {
            return Ok(canonical);
        }
    }
    if allow_outside_roots {
        return Ok(canonical);
    }
    Err(ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unknown_workspace",
        "that folder is outside the configured workspace roots",
    ))
}

async fn canonical_workspace_folder(requested: &str) -> Result<PathBuf, ApiError> {
    // Interpret home shorthand on the machine running this Hive, never in the
    // browser. This is literal path expansion, not shell evaluation; all of the
    // existing filesystem and explicit outside-root checks still follow.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let expanded = expand_workspace_home(requested, home.as_deref());
    let requested = expanded.as_path();
    if !requested.is_absolute() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_workspace",
            "enter an absolute folder path on this Hive, or use ~/ for its home folder",
        ));
    }
    let metadata = tokio::fs::symlink_metadata(requested).await.map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_workspace",
            "that workspace folder does not exist",
        )
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_workspace",
            "choose a real folder rather than a file or symbolic link",
        ));
    }
    let canonical = tokio::fs::canonicalize(requested).await.map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown_workspace",
            "that workspace folder could not be resolved",
        )
    })?;
    if canonical.parent().is_none() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsafe_workspace",
            "a filesystem root cannot be used as a worker repository",
        ));
    }
    Ok(canonical)
}

fn effective_workspace_roots(state: &AppState) -> Result<Vec<PathBuf>, ApiError> {
    let mut roots = state.workspace_roots.as_ref().clone();
    if let Some(store) = &state.task_store {
        let settings = swarm_application::WorkspaceSettingsService(store.clone())
            .settings()
            .map_err(|error| task_store_error(&error))?;
        for folder in settings.folders {
            let path = PathBuf::from(folder);
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    Ok(roots)
}

#[derive(Serialize)]
struct SearchFolderView {
    path: String,
    available: bool,
}

#[derive(Serialize)]
struct WorkspaceSearchView {
    revision: u64,
    folders: Vec<String>,
    installation_folders: Vec<String>,
    health: Vec<SearchFolderView>,
}

pub(super) async fn workspace_search_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let settings = swarm_application::WorkspaceSettingsService(task_store(&state)?.clone())
        .settings()
        .map_err(|error| task_store_error(&error))?;
    let mut health = Vec::new();
    for root in effective_workspace_roots(&state)? {
        let available = tokio::fs::read_dir(&root).await.is_ok();
        health.push(SearchFolderView {
            path: root.to_string_lossy().into_owned(),
            available,
        });
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(WorkspaceSearchView {
            revision: settings.revision,
            folders: settings.folders,
            installation_folders: state
                .workspace_roots
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            health,
        }),
    )
        .into_response())
}

pub(super) async fn save_workspace_search_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<swarm_domain::WorkspaceSearchSettings>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    if !swarm_domain::WorkspaceSearchSettings::valid_folders(&request.folders) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_search_folders",
            "Choose at most 16 distinct repository search folders.",
        ));
    }
    let mut folders = Vec::new();
    for folder in request.folders {
        let canonical = canonical_workspace_folder(&folder).await.map_err(|error| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_search_folder",
                format!("{folder}: {}", error.message),
            )
        })?;
        folders.push(canonical.to_string_lossy().into_owned());
    }
    if !swarm_domain::WorkspaceSearchSettings::valid_folders(&folders) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "duplicate_search_folder",
            "Two entries resolve to the same folder. Keep one.",
        ));
    }
    let service = swarm_application::WorkspaceSettingsService(task_store(&state)?.clone());
    if !service
        .replace(request.revision, &folders)
        .map_err(|error| task_store_error(&error))?
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "search_folders_changed",
            "Search folders changed elsewhere. Reload the saved folders before trying again.",
        ));
    }
    workspace_search_settings(State(state), headers).await
}

fn expand_workspace_home(requested: &str, home: Option<&Path>) -> PathBuf {
    let requested = requested.trim();
    match (
        requested.strip_prefix("~/"),
        home.filter(|path| path.is_absolute()),
    ) {
        (Some(relative), Some(home)) => home.join(relative.trim_start_matches('/')),
        _ => PathBuf::from(requested),
    }
}

#[cfg(test)]
mod workspace_home_tests {
    use super::*;

    #[tokio::test]
    async fn workspace_settings_save_discovers_and_removes_without_changing_workers() {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("demo");
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Demo",
                swarm_domain::ProviderKind::ClaudeCode,
                repository.to_str().unwrap(),
                false,
                1,
            )
            .unwrap();
        let state = Arc::new(AppState::default().with_task_store(store.clone()));
        *state.operator_token.write().unwrap() = Some(Arc::from("test-only"));
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer test-only".parse().unwrap());
        let input = swarm_domain::WorkspaceSearchSettings {
            revision: 0,
            folders: vec![directory.path().to_string_lossy().into_owned()],
        };
        assert!(
            save_workspace_search_settings(
                State(state.clone()),
                HeaderMap::new(),
                Json(input.clone())
            )
            .await
            .is_err()
        );
        save_workspace_search_settings(State(state.clone()), headers.clone(), Json(input.clone()))
            .await
            .unwrap();
        assert_eq!(
            workspace_catalog(&state, &[]).await.unwrap()[0].path,
            repository.to_string_lossy()
        );
        assert!(
            resolve_workspace_path(&state, repository.to_str().unwrap(), false)
                .await
                .is_ok()
        );
        assert_eq!(
            save_workspace_search_settings(State(state.clone()), headers.clone(), Json(input))
                .await
                .unwrap_err()
                .status,
            StatusCode::CONFLICT
        );
        let invalid = swarm_domain::WorkspaceSearchSettings {
            revision: 1,
            folders: vec!["/missing-swarm-test-folder".into()],
        };
        assert!(
            save_workspace_search_settings(State(state.clone()), headers.clone(), Json(invalid))
                .await
                .is_err()
        );
        assert_eq!(store.workspace_search_settings().unwrap().revision, 1);
        save_workspace_search_settings(
            State(state.clone()),
            headers,
            Json(swarm_domain::WorkspaceSearchSettings {
                revision: 1,
                folders: vec![],
            }),
        )
        .await
        .unwrap();
        assert!(workspace_catalog(&state, &[]).await.unwrap().is_empty());
        assert!(repository.is_dir());
        let profiles = store.list_worker_profiles().unwrap();
        assert_eq!(profiles.len(), 1); // No workers were added or removed by search settings.
        assert_eq!(
            profiles
                .iter()
                .find(|profile| profile.id == worker.id)
                .unwrap()
                .workspace,
            repository.to_string_lossy()
        );
    }

    #[tokio::test]
    async fn workspace_catalog_accepts_repository_root_and_skips_unavailable_roots() {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("demo");
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let state = AppState::default()
            .with_workspace_roots(vec![directory.path().join("missing"), repository.clone()]);
        let catalog = workspace_catalog(&state, &[]).await.unwrap();
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].path, repository.to_string_lossy());
    }

    #[test]
    fn expands_only_literal_current_home_prefix() {
        let home = Path::new("/home/operator");
        assert_eq!(
            expand_workspace_home(" ~/projects/repo ", Some(home)),
            home.join("projects/repo")
        );
        assert_eq!(
            expand_workspace_home("~//projects/repo", Some(home)),
            home.join("projects/repo")
        );
        for literal in [
            "~other/projects",
            "$HOME/projects",
            "$(pwd)/repo",
            "relative/repo",
            "/projects/repo",
        ] {
            assert_eq!(
                expand_workspace_home(literal, Some(home)),
                PathBuf::from(literal)
            );
        }
    }

    #[test]
    fn missing_or_relative_home_stays_invalid_instead_of_using_process_directory() {
        assert_eq!(
            expand_workspace_home("~/repo", None),
            PathBuf::from("~/repo")
        );
        assert_eq!(
            expand_workspace_home("~/repo", Some(Path::new("relative"))),
            PathBuf::from("~/repo")
        );
    }

    #[tokio::test]
    async fn expanded_home_paths_still_require_outside_approval_and_existing_directory() {
        let home = tempfile::TempDir::new().unwrap();
        let root = home.path().join("projects");
        let repository = root.join("demo");
        std::fs::create_dir_all(&repository).unwrap();
        let state = AppState::default().with_workspace_roots(vec![root]);
        let expanded = expand_workspace_home("~/projects/demo", Some(home.path()));
        assert_eq!(
            resolve_workspace_path(&state, expanded.to_str().unwrap(), false)
                .await
                .unwrap(),
            repository.canonicalize().unwrap()
        );
        let outside = home.path().join("other");
        std::fs::create_dir(&outside).unwrap();
        let escaped = expand_workspace_home("~/projects/../other", Some(home.path()));
        assert!(
            resolve_workspace_path(&state, escaped.to_str().unwrap(), false)
                .await
                .is_err()
        );
        assert_eq!(
            resolve_workspace_path(&state, escaped.to_str().unwrap(), true)
                .await
                .unwrap(),
            outside.canonicalize().unwrap()
        );
        std::fs::remove_dir(&outside).unwrap();
        assert!(
            resolve_workspace_path(&state, escaped.to_str().unwrap(), true)
                .await
                .is_err()
        );
    }
}

#[derive(Deserialize)]
pub(super) struct BroadcastRequest {
    body: String,
}

/// The operator says one thing to every running worker.
///
/// Asked for on 2026-09-02, when doing it one terminal at a time was the only
/// option. It is a MESSAGE and not a stop: it defers while a worker is mid-turn
/// and arrives when the terminal is resting, so it cannot take a thread with it.
///
/// THE RESPONSE SAYS WHO IT COULD NOT REACH, and that is the part that matters.
/// Measured when this was built, 13 of 45 workers had a live session; the rest
/// are excluded from delivery rather than queued for it. A broadcast that
/// answered "sent" would let the operator believe 45 people were told, which is
/// worse than telling 13 by hand — that way they would at least know.
pub(super) async fn broadcast_to_workers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<BroadcastRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let broadcast = task_store(&state)?
        .broadcast_to_workers(&request.body, crate::unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    // Wakes the delivery loop rather than waiting for its next tick.
    state.control_room_notify.notify_waiters();
    Ok(Json(serde_json::json!({
        "broadcast_id": broadcast.id,
        "reached": broadcast.reached,
        "skipped": broadcast.skipped,
    }))
    .into_response())
}

/// Which workers would resume a conversation that is no longer the newest, and
/// which ones Swarm cannot tell about.
///
/// Both are reported. An unknown that reads as healthy is the failure this Hive
/// keeps rediscovering, and the operator asked for it explicitly: "We need a
/// way to notify if we don't know."
pub(super) async fn conversation_freshness(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let confirmed_selections = confirmed_conversation_selections(&state).await?;
    let profiles = task_store(&state)?
        .list_worker_profiles()
        .map_err(|error| task_store_error(&error))?;
    let reported = task_store(&state)?
        .reported_conversations()
        .map_err(|error| task_store_error(&error))?;
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "home_not_set",
            "HOME is not set, so Claude's transcripts cannot be located",
        ));
    };
    let projects = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map_or_else(|| home.join(".claude"), PathBuf::from)
        .join("projects");
    let workers = run_conversation_scan(Arc::clone(&state.conversation_scan_limit), move || {
        let mut budget = crate::worker_runtime::ConversationScanBudget::new();
        let mut workers = Vec::new();
        for profile in &profiles {
            let freshness = crate::worker_runtime::conversation_freshness(profile, &projects, &home, &mut budget, &confirmed_selections, reported.get(&profile.id).unwrap_or(&std::collections::HashSet::new()));
            if budget.exhausted {
                return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "conversation_scan_incomplete", "Conversation checks reached their work limit. No partial result was used to judge conversation health."));
            }
            workers.push(
            serde_json::json!({
                "worker_id": profile.id.to_string(),
                "name": profile.name,
                "freshness": freshness,
            }));
        }
        Ok(workers)
    }).await?;
    Ok(Json(serde_json::json!({ "workers": workers })).into_response())
}

async fn confirmed_conversation_selections(
    state: &AppState,
) -> Result<
    std::collections::HashMap<
        swarm_domain::WorkerSessionId,
        swarm_domain::ProviderConversationSelection,
    >,
    ApiError,
> {
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        request_host(state, HostRequest::ListSessions),
    )
    .await;
    let Ok(Ok(swarm_terminal::HostResponse::Sessions { sessions })) = response else {
        // An unavailable/older engine supplies no confirmation. Do not promote
        // a stale stored pin merely because the evidence source is offline.
        return Ok(std::collections::HashMap::new());
    };
    let candidates = sessions
        .iter()
        .filter(|session| session.running)
        .filter_map(|session| {
            session
                .provider_selection
                .map(|selection| (session.session_id, selection))
        })
        .collect::<Vec<_>>();
    task_store(state)?
        .confirmed_provider_selections(&candidates)
        .map_err(|error| task_store_error(&error))
}

async fn run_conversation_scan(
    limit: Arc<tokio::sync::Semaphore>,
    scan: impl FnOnce() -> Result<Vec<serde_json::Value>, ApiError> + Send + 'static,
) -> Result<Vec<serde_json::Value>, ApiError> {
    let permit = limit.try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "conversation_scan_busy",
            "Conversation checks are already running; try again after they finish.",
        )
    })?;
    // The blocking job owns the permit, not the HTTP future. Disconnecting a
    // browser cannot free admission while its filesystem work is still running.
    // No queued waiters or duplicate scans accumulate across browser tabs.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        scan()
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "conversation_scan_failed",
            "Conversation checks could not finish; no healthy result was inferred.",
        )
    })?
}

#[cfg(test)]
mod conversation_scan_tests {
    use super::*;

    #[tokio::test]
    async fn canceled_reader_does_not_admit_an_overlapping_scan() {
        let limit = Arc::new(tokio::sync::Semaphore::new(1));
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let first = tokio::spawn(run_conversation_scan(Arc::clone(&limit), move || {
            started_tx.send(()).unwrap();
            finish_rx.recv().unwrap();
            Ok(vec![])
        }));
        started_rx.await.unwrap();
        // This runs on a current-thread runtime while filesystem work waits on
        // a blocking thread. A second request must return, not queue behind it.
        assert!(
            run_conversation_scan(Arc::clone(&limit), || panic!("overlap"))
                .await
                .is_err()
        );
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        assert!(
            run_conversation_scan(Arc::clone(&limit), || panic!("canceled reader overlap"))
                .await
                .is_err()
        );
        finish_tx.send(()).unwrap();
        let permit = tokio::time::timeout(std::time::Duration::from_secs(2), limit.acquire())
            .await
            .unwrap()
            .unwrap();
        drop(permit);
        assert_eq!(
            run_conversation_scan(limit, || Ok(vec![serde_json::json!("ready")]))
                .await
                .unwrap(),
            vec![serde_json::json!("ready")]
        );
    }

    #[tokio::test]
    async fn failed_job_releases_scan_admission() {
        let limit = Arc::new(tokio::sync::Semaphore::new(1));
        assert!(
            run_conversation_scan(Arc::clone(&limit), || panic!("fixture failure"))
                .await
                .is_err()
        );
        assert!(
            run_conversation_scan(limit, || Ok(Vec::new()))
                .await
                .is_ok()
        );
    }
}

#[cfg(all(test, unix))]
mod experimental_binding_tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use swarm_persistence::TaskStore;
    use swarm_terminal::HostClient;
    use tower::ServiceExt;

    async fn send(state: AppState, method: &str, uri: &str, body: serde_json::Value) -> StatusCode {
        crate::router(state)
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("authorization", "Bearer test-operator")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn experimental_commands_refuse_without_acknowledgement_before_mutation() {
        let directory = tempfile::tempdir().unwrap();
        let store = TaskStore::in_memory().unwrap();
        let parent = store
            .create_worker(
                "Existing",
                ProviderKind::ClaudeCode,
                "/workspace/test",
                false,
                1,
            )
            .unwrap();
        let state = || {
            AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(
                    HostClient::new(directory.path().join("absent.sock")),
                    "test-operator",
                )
        };
        for (method, uri, body) in [
            (
                "POST",
                "/api/v1/workers".to_owned(),
                serde_json::json!({"name":"New", "workspace":"/workspace/new", "provider":"gemini"}),
            ),
            (
                "PATCH",
                format!("/api/v1/workers/{}", parent.id),
                serde_json::json!({"name":"Must not change", "provider":"gemini"}),
            ),
            (
                "POST",
                format!("/api/v1/workers/{}/temporary", parent.id),
                serde_json::json!({"provider":"gemini"}),
            ),
        ] {
            assert_eq!(
                send(state(), method, &uri, body).await,
                StatusCode::UNPROCESSABLE_ENTITY
            );
            assert_eq!(store.list_worker_profiles().unwrap().len(), 1);
            let unchanged = store.get_worker_profile(parent.id).unwrap();
            assert_eq!(unchanged.name, "Existing");
            assert_eq!(unchanged.provider, ProviderKind::ClaudeCode);
        }
    }

    #[tokio::test]
    async fn experimental_acknowledgement_does_not_override_unknown_host_availability() {
        let directory = tempfile::tempdir().unwrap();
        let store = TaskStore::in_memory().unwrap();
        let state = AppState::default()
            .with_task_store(store.clone())
            .with_terminal_host(
                HostClient::new(directory.path().join("absent.sock")),
                "test-operator",
            );
        assert_eq!(send(state, "POST", "/api/v1/workers", serde_json::json!({
            "name":"New", "workspace":"/workspace/new", "provider":"gemini", "acknowledge_experimental_provider":true,
        })).await, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(store.list_worker_profiles().unwrap().is_empty());
    }

    #[tokio::test]
    async fn experimental_temporary_binding_requires_positive_current_host_evidence() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for availability in [None, Some(false), Some(true)] {
            let directory = tempfile::tempdir().unwrap();
            let socket = directory.path().join("host.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let host = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let mut line = String::new();
                BufReader::new(reader).read_line(&mut line).await.unwrap();
                assert!(matches!(
                    serde_json::from_str::<swarm_terminal::HostRequest>(&line).unwrap(),
                    swarm_terminal::HostRequest::ProviderCapabilities
                ));
                let mut response = serde_json::json!({"type":"provider_capabilities", "claude_code":true,"codex":true});
                if let Some(available) = availability {
                    response["experimental"] =
                        serde_json::json!({"gemini":available,"grok":false,"opencode":false});
                }
                writer
                    .write_all(format!("{response}\n").as_bytes())
                    .await
                    .unwrap();
            });
            let store = TaskStore::in_memory().unwrap();
            let parent = store
                .create_worker(
                    "Existing",
                    ProviderKind::ClaudeCode,
                    "/workspace/test",
                    false,
                    1,
                )
                .unwrap();
            let state = AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(HostClient::new(socket), "test-operator");
            let result = send(
                state,
                "POST",
                &format!("/api/v1/workers/{}/temporary", parent.id),
                serde_json::json!({
                    "provider":"gemini", "acknowledge_experimental_provider":true,
                }),
            )
            .await;
            tokio::time::timeout(std::time::Duration::from_secs(5), host)
                .await
                .unwrap()
                .unwrap();
            if availability == Some(true) {
                assert_eq!(result, StatusCode::OK);
                let profiles = store.list_worker_profiles().unwrap();
                assert_eq!(profiles.len(), 2);
                assert!(
                    profiles
                        .iter()
                        .any(|profile| profile.provider == ProviderKind::Gemini)
                );
            } else {
                assert_eq!(result, StatusCode::UNPROCESSABLE_ENTITY);
                assert_eq!(store.list_worker_profiles().unwrap().len(), 1);
            }
            assert_eq!(
                store.get_worker_profile(parent.id).unwrap().provider,
                ProviderKind::ClaudeCode
            );
        }
    }

    #[tokio::test]
    async fn experimental_existing_binding_survives_unrelated_edit_without_host() {
        let directory = tempfile::tempdir().unwrap();
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Existing",
                ProviderKind::Gemini,
                "/workspace/test",
                false,
                1,
            )
            .unwrap();
        let state = AppState::default()
            .with_task_store(store.clone())
            .with_terminal_host(
                HostClient::new(directory.path().join("absent.sock")),
                "test-operator",
            );
        assert_eq!(
            send(
                state,
                "PATCH",
                &format!("/api/v1/workers/{}", worker.id),
                serde_json::json!({
                    "name":"Renamed", "provider":"gemini",
                })
            )
            .await,
            StatusCode::OK
        );
        let updated = store.get_worker_profile(worker.id).unwrap();
        assert_eq!(updated.provider, ProviderKind::Gemini);
        assert_eq!(updated.name, "Renamed");
    }

    /// ADR 0274: an agent on this machine reaches the rest of this route on
    /// loopback trust. Naming whose word counts as the operator's takes their
    /// own credential, and is refused before anything in the request is done.
    #[tokio::test]
    async fn only_the_operator_s_credential_says_whose_word_counts_as_theirs() {
        let directory = tempfile::tempdir().unwrap();
        let store = TaskStore::in_memory().unwrap();
        store.ensure_queen("/workspace/queen").unwrap();
        let worker = store
            .create_worker(
                "Lookout",
                ProviderKind::ClaudeCode,
                "/workspace/lookout",
                false,
                1,
            )
            .unwrap()
            .id;
        let state = || {
            AppState::default()
                .with_task_store(store.clone())
                .with_terminal_host(
                    HostClient::new(directory.path().join("absent.sock")),
                    "test-operator",
                )
        };
        let uri = format!("/api/v1/workers/{worker}");
        let local = |body: serde_json::Value| {
            crate::router(state()).oneshot(
                Request::builder()
                    .method("PATCH")
                    .uri(&uri)
                    .header("host", "127.0.0.1:8766")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
        };
        assert_eq!(
            local(serde_json::json!({"description": "Watches the board"}))
                .await
                .unwrap()
                .status(),
            StatusCode::OK,
            "the rest of the route still takes a local caller"
        );
        assert_eq!(
            local(serde_json::json!({"operator_word": true, "name": "Renamed"}))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let untouched = store.get_worker_profile(worker).unwrap();
        assert!(!untouched.operator_word);
        assert_eq!(untouched.name, "Lookout");

        assert_eq!(
            send(
                state(),
                "PATCH",
                &uri,
                serde_json::json!({"operator_word": true})
            )
            .await,
            StatusCode::OK,
            "the one setting on its own is a whole request"
        );
        assert!(store.get_worker_profile(worker).unwrap().operator_word);
        assert_eq!(
            send(
                state(),
                "PATCH",
                &uri,
                serde_json::json!({"operator_word": false, "board_read": true})
            )
            .await,
            StatusCode::OK
        );
        let back = store.get_worker_profile(worker).unwrap();
        assert!(!back.operator_word);
        assert!(back.board_read, "what came with it is not dropped");
    }
}

async fn require_provider_admission(
    state: &AppState,
    provider: ProviderKind,
    current: Option<ProviderKind>,
    acknowledged: bool,
) -> Result<(), ApiError> {
    let refusal = |error: swarm_domain::ExperimentalProviderAdmissionError| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "experimental_provider_not_admitted",
            error.to_string(),
        )
    };
    match provider.validate_experimental_binding(current, acknowledged, None) {
        Ok(()) => return Ok(()),
        Err(swarm_domain::ExperimentalProviderAdmissionError::Unknown) => {}
        Err(error) => return Err(refusal(error)),
    }
    let available =
        match request_host(state, swarm_terminal::HostRequest::ProviderCapabilities).await {
            Ok(swarm_terminal::HostResponse::ProviderCapabilities { experimental, .. }) => {
                experimental.and_then(|record| record.available(provider))
            }
            _ => None,
        };
    provider
        .validate_experimental_binding(current, acknowledged, available)
        .map_err(refusal)
}

pub(super) async fn create_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<CreateWorkerRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    require_provider_admission(
        &state,
        request.provider,
        None,
        request.acknowledge_experimental_provider,
    )
    .await?;
    let profiles = task_store(&state)?
        .list_worker_profiles()
        .map_err(|error| task_store_error(&error))?;
    let workspace =
        resolve_workspace_path(&state, &request.workspace, request.allow_outside_roots).await?;
    let workspace = workspace.to_string_lossy().into_owned();
    if profiles
        .iter()
        .any(|profile| profile.workspace == workspace)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "workspace_already_assigned",
            "that repository already belongs to a worker",
        ));
    }
    let position = profiles
        .iter()
        .map(|profile| profile.position)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let description = repository_description_draft(Path::new(&workspace)).await?;
    let profile = task_store(&state)?
        .create_worker_with_description(
            &request.name,
            &description,
            request.provider,
            &workspace,
            request.autostart,
            position,
        )
        .map_err(|error| task_store_error(&error))?;
    record_worker_repository(task_store(&state)?, &profile).await;
    state.control_room_notify.notify_waiters();
    Ok((
        StatusCode::CREATED,
        Json(worker_view(profile, WorkerViewFacts::default())),
    )
        .into_response())
}

pub(super) async fn reorder_workers(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<ReorderWorkersRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    task_store(&state)?
        .reorder_workers(&request.worker_ids)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// The conversation a worker will resume at its NEXT start.
#[derive(Debug, Deserialize)]
pub(super) struct RepointConversationRequest {
    conversation_id: String,
}

/// Points a worker at a different provider conversation.
///
/// WHY THERE WAS NO ROUTE HERE BEFORE. The pin is assigned once, guarded on the
/// worker never having had a session, and nothing in the API wrote it. So a
/// worker on the wrong conversation could not be corrected through the product
/// at all — the operator fixed the live terminal with `/resume`, and the next
/// start resumed the pin and dragged the old thread back.
///
/// DOES NOT MOVE THE RUNNING TERMINAL, and the response says so rather than
/// leaving the caller to assume. A live session keeps writing wherever it
/// already is; this decides what the next start resumes. Refusing while the
/// worker runs would block the exact repair this exists for, because the
/// operator notices the wrong thread precisely by watching it run.
pub(super) async fn repoint_worker_conversation(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<RepointConversationRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let worker_id = parse_worker_id(&worker_id)?;
    let conversation_id: ProviderConversationId =
        request.conversation_id.trim().parse().map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "conversation_id_invalid",
                "a provider conversation id must be a UUID",
            )
        })?;
    // Serialize with startup's profile read and host launch. Once this change
    // returns, a later start must not launch from an earlier cached selection.
    let _lifecycle = state.worker_lifecycle.lock().await;
    let profile = task_store(&state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let fence = conversation_choice_fence(&state, &profile).await?;
    task_store(&state)?
        .repoint_provider_conversation_fenced(worker_id, &conversation_id, fence)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok((
        StatusCode::OK,
        Json(serde_json::json!({
            "conversation_id": conversation_id.to_string(),
            // NAMED, because the caller cannot see it and the difference
            // matters: the repair they just made does not touch the terminal
            // they are looking at.
            "applies": "next start",
            "live_selection_following": fence.is_some(),
        })),
    )
        .into_response())
}

async fn conversation_choice_fence(
    state: &AppState,
    profile: &WorkerProfile,
) -> Result<Option<(swarm_domain::WorkerSessionId, u64)>, ApiError> {
    if profile.provider != ProviderKind::ClaudeCode {
        return Ok(None);
    }
    let Some(session_id) = profile.active_session_id else {
        return Ok(None);
    };
    if !task_store(state)?
        .provider_selection_fence_ready(profile.id, session_id)
        .map_err(|error| task_store_error(&error))?
    {
        return Ok(None);
    }
    // Any engine this API drives, not only one on its own protocol: the app is
    // installed before the engine (ADR 0157), and an engine one protocol behind
    // still fences a selection.
    if !matches!(
        request_host(state, HostRequest::Ping).await,
        Ok(swarm_terminal::HostResponse::Pong { protocol_version })
            if swarm_terminal::drives_engine(protocol_version)
    ) {
        return Ok(None);
    }
    Ok(
        match request_host(state, HostRequest::FenceProviderSelection { session_id }).await {
            Ok(swarm_terminal::HostResponse::ProviderSelectionFenced {
                session_id: returned,
                revision,
            }) if returned == session_id => Some((session_id, revision)),
            _ => None,
        },
    )
}

#[cfg(all(test, unix))]
mod conversation_choice_fence_tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use swarm_persistence::TaskStore;
    use swarm_terminal::{HostClient, HostResponse, OLDEST_ENGINE_PROTOCOL, PROTOCOL_VERSION};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tower::ServiceExt;

    /// An engine on `protocol` that fences any selection at revision 4.
    fn engine(socket: &Path, protocol: u16) -> tokio::task::JoinHandle<()> {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (reader, mut writer) = stream.into_split();
                let mut line = String::new();
                BufReader::new(reader).read_line(&mut line).await.unwrap();
                let response = match serde_json::from_str::<HostRequest>(&line).unwrap() {
                    HostRequest::Ping => HostResponse::Pong {
                        protocol_version: protocol,
                    },
                    HostRequest::FenceProviderSelection { session_id } => {
                        HostResponse::ProviderSelectionFenced {
                            session_id,
                            revision: 4,
                        }
                    }
                    other => panic!("the fence sent an unexpected request: {other:?}"),
                };
                let mut payload = serde_json::to_vec(&response).unwrap();
                payload.push(b'\n');
                writer.write_all(&payload).await.unwrap();
            }
        })
    }

    /// Chooses a conversation for a running Claude worker and says whether the
    /// live session follows the choice.
    async fn live_selection_follows(protocol: u16) -> bool {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("host.sock");
        let host = engine(&socket, protocol);
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Pantry",
                ProviderKind::ClaudeCode,
                "/workspace/pantry",
                false,
                1,
            )
            .unwrap();
        store
            .bind_worker_session(worker.id, swarm_domain::WorkerSessionId::new())
            .unwrap();
        let state = AppState::default()
            .with_task_store(store)
            .with_terminal_host(HostClient::new(socket), "test-operator");
        let response = crate::router(state)
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/workers/{}/conversation", worker.id))
                    .header("authorization", "Bearer test-operator")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "conversation_id": ProviderConversationId::new().to_string(),
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        host.abort();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        body["live_selection_following"].as_bool().unwrap()
    }

    #[tokio::test]
    async fn the_latest_read_needs_the_operator_and_answers_for_a_silent_worker() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Pantry",
                ProviderKind::ClaudeCode,
                "/workspace/pantry",
                false,
                1,
            )
            .unwrap();
        let app = crate::router(
            AppState::default()
                .with_task_store(store)
                .with_terminal_host(HostClient::new("/nonexistent/host.sock"), "test-operator"),
        );
        let get = |token: &str| {
            Request::builder()
                .uri(format!("/api/v1/workers/{}/latest?since=0", worker.id))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap()
        };
        let refused = app.clone().oneshot(get("someone-else")).await.unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

        let response = app.oneshot(get("test-operator")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "update": null, "active_since": null, "finished": 0 })
        );
    }

    #[tokio::test]
    async fn an_engine_one_protocol_behind_still_fences_a_chosen_conversation() {
        // The app is installed before the engine (ADR 0157), so the engine an
        // operator's choice must reach can be on the oldest protocol this API
        // drives. One older than that is not asked.
        assert!(live_selection_follows(PROTOCOL_VERSION).await);
        assert!(live_selection_follows(OLDEST_ENGINE_PROTOCOL).await);
        assert!(!live_selection_follows(OLDEST_ENGINE_PROTOCOL - 1).await);
    }
}

pub(super) async fn update_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<UpdateWorkerRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    if request.operator_word.is_some() {
        authorize_operator_credential(&state, &headers)?;
    }
    let worker_id = parse_worker_id(&worker_id)?;
    // Serialize the current-provider check and mutation with other updates and
    // lifecycle operations, so a stale unchanged-binding exemption cannot win.
    let _lifecycle = state.worker_lifecycle.lock().await;
    if let Some(provider) = request.provider {
        let current = task_store(&state)?
            .get_worker_profile(worker_id)
            .map_err(|error| task_store_error(&error))?;
        require_provider_admission(
            &state,
            provider,
            Some(current.provider),
            request.acknowledge_experimental_provider,
        )
        .await?;
    }
    let workspace = match request.workspace.as_deref() {
        Some(workspace) => Some(
            resolve_workspace_path(&state, workspace, request.allow_outside_roots)
                .await?
                .to_string_lossy()
                .into_owned(),
        ),
        None => None,
    };
    // Set on its own, and BEFORE the rest, so choosing a bee alone is a valid
    // request. update_worker_profile refuses a change with none of its fields
    // set — correctly, since renaming a worker to nothing is a mistake — and a
    // picker that sends only a mark would otherwise come back as an empty update.
    if let Some(mark) = request.mark.as_deref() {
        task_store(&state)?
            .set_worker_mark(worker_id, Some(mark))
            .map_err(|error| task_store_error(&error))?;
    }
    // ADR 0274, on its own for the same reason.
    if let Some(counts) = request.operator_word {
        task_store(&state)?
            .set_worker_word(worker_id, counts, unix_timestamp())
            .map_err(|error| task_store_error(&error))?;
    }
    let already_set = (request.mark.is_some() || request.operator_word.is_some())
        && request.name.is_none()
        && request.description.is_none()
        && request.provider.is_none()
        && request.autostart.is_none()
        && request.board_read.is_none()
        && request.no_shared_work.is_none()
        && request.other_mcp.is_none()
        && request.system_access.is_none()
        && workspace.is_none();
    let profile = if already_set {
        task_store(&state)?
            .get_worker_profile(worker_id)
            .map_err(|error| task_store_error(&error))?
    } else {
        task_store(&state)?
            .update_worker_profile(
                worker_id,
                &swarm_persistence::WorkerProfileEdit {
                    name: request.name.as_deref(),
                    description: request.description.as_deref(),
                    provider: request.provider,
                    autostart: request.autostart,
                    workspace: workspace.as_deref(),
                    board_read: request.board_read,
                    no_shared_work: request.no_shared_work,
                    other_mcp: request.other_mcp,
                    system_access: request.system_access.map(|level| (level, "operator")),
                },
            )
            .map_err(|error| task_store_error(&error))?
    };
    if request.autostart.is_some() {
        crate::worker_runtime::forget_worker_failure(&state, worker_id).await;
        state
            .worker_recovery_attempts
            .write()
            .await
            .remove(&worker_id);
    }
    if workspace.is_some() {
        record_worker_repository(task_store(&state)?, &profile).await;
    }
    let running = profile.active_session_id.is_some();
    let is_scout = task_store(&state)?
        .scout_worker_id()
        .map_err(|error| task_store_error(&error))?
        == Some(worker_id);
    state.control_room_notify.notify_waiters();
    Ok(Json(worker_view(
        profile,
        WorkerViewFacts {
            running,
            system_role: is_scout.then_some("scout"),
            ..WorkerViewFacts::default()
        },
    ))
    .into_response())
}

#[derive(Deserialize)]
pub(super) struct SpawnTemporaryRequest {
    provider: ProviderKind,
    #[serde(default)]
    acknowledge_experimental_provider: bool,
}

#[derive(Deserialize)]
pub(super) struct AdoptWorkerRequest {
    name: String,
}

/// Spawns a TEMPORARY worker beside this one, on another provider.
///
/// A throwaway sibling in the same workspace rather than a second session on
/// the parent: two providers under one worker would break the
/// one-session-per-worker assumption that sleep/wake, briefing delivery and MCP
/// credential scoping all rely on.
///
/// SHARING THE PARENT'S WORKSPACE IS THE POINT, so this deliberately does not
/// apply `create_worker`'s one-worker-per-repository guard. That guard exists to
/// stop two PERMANENT workers owning the same repository and disagreeing about
/// it; a temporary sibling is the case it was never about.
///
/// # Errors
/// Returns an error when unauthorized, the parent is unknown, or a name cannot
/// be found.
pub(super) async fn spawn_temporary_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<SpawnTemporaryRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    require_provider_admission(
        &state,
        request.provider,
        None,
        request.acknowledge_experimental_provider,
    )
    .await?;
    let parent_id = parse_worker_id(&worker_id)?;
    let store = task_store(&state)?;
    let parent = store
        .get_worker_profile(parent_id)
        .map_err(|error| task_store_error(&error))?;
    let position = parent.position;
    // Names are UNIQUE, and a temporary worker is exactly the thing an operator
    // spawns twice in a row while comparing two answers. Try the readable name
    // first and fall back to a distinguishable one rather than refusing.
    let readable = format!("{} · {}", parent.name, provider_label(request.provider));
    let created = match store.create_temporary_worker(
        &readable,
        request.provider,
        &parent.workspace,
        position,
    ) {
        Ok(created) => created,
        Err(swarm_persistence::TaskStoreError::DuplicateWorkerName) => store
            .create_temporary_worker(
                &format!("{readable} {}", &WorkerId::new().to_string()[..4]),
                request.provider,
                &parent.workspace,
                position,
            )
            .map_err(|error| task_store_error(&error))?,
        Err(error) => return Err(task_store_error(&error)),
    };
    state.control_room_notify.notify_waiters();
    Ok(Json(created).into_response())
}

/// Adopts a temporary worker into the Hive under a permanent name.
///
/// A FLAG CHANGE, not a re-creation: it keeps its id, so its session history and
/// every board write it already made continue to point at the same worker.
///
/// # Errors
/// Returns an error when unauthorized, the worker is unknown or not temporary,
/// or the name is taken.
pub(super) async fn adopt_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<AdoptWorkerRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let worker_id = parse_worker_id(&worker_id)?;
    let adopted = task_store(&state)?
        .adopt_worker(worker_id, &request.name)
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(Json(adopted).into_response())
}

/// How a provider is named to an operator choosing one.
fn provider_label(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::ClaudeCode => "Claude",
        ProviderKind::Codex => "Codex",
        ProviderKind::Gemini => "Gemini",
        ProviderKind::Grok => "Grok",
        ProviderKind::OpenCode => "OpenCode",
        ProviderKind::Unsupported => "unsupported",
    }
}

pub(super) async fn remove_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let _guard = state.worker_lifecycle.lock().await;
    let worker_id = parse_worker_id(&worker_id)?;
    task_store(&state)?
        .archive_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    crate::worker_runtime::forget_worker_failure(&state, worker_id).await;
    state
        .worker_recovery_attempts
        .write()
        .await
        .remove(&worker_id);
    state.control_room_notify.notify_waiters();
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Debug, Serialize)]
pub(super) struct WorkerDescriptionDraft {
    description: String,
    source: &'static str,
}

const SCOUT_ROUTING_DESCRIPTION: &str = "Scout owns deliberate cross-repository discovery and preparation across the projects root. Route work here when Queen needs repository mapping, coordinated changes spanning more than one repository, or worktree setup before repository workers receive their own scoped tasks. Ordinary repository work stays with that repository's worker.";

pub(super) async fn draft_worker_description(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let worker_id = parse_worker_id(&worker_id)?;
    let profile = task_store(&state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let is_scout = task_store(&state)?
        .scout_worker_id()
        .map_err(|error| task_store_error(&error))?
        == Some(profile.id);
    let description = if is_scout {
        SCOUT_ROUTING_DESCRIPTION.to_owned()
    } else {
        repository_description_draft(Path::new(&profile.workspace)).await?
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(WorkerDescriptionDraft {
            description,
            source: "repository_metadata",
        }),
    )
        .into_response())
}

pub(super) async fn improve_worker_description(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let _permit = state
        .worker_description_improvement_limit
        .try_acquire()
        .map_err(|_| {
            ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "description_improvement_busy",
                "Another repository description is already being improved; try again when it finishes",
            )
        })?;
    let worker_id = parse_worker_id(&worker_id)?;
    let profile = task_store(&state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let is_scout = task_store(&state)?
        .scout_worker_id()
        .map_err(|error| task_store_error(&error))?
        == Some(profile.id);
    let context = repository_description_context(Path::new(&profile.workspace), is_scout).await?;
    let description = super::worker_description_ai::improve_description(&context)
        .await
        .map_err(|error| description_ai_error(&error))?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(WorkerDescriptionDraft {
            description,
            source: "claude_review",
        }),
    )
        .into_response())
}

fn description_ai_error(error: &super::worker_description_ai::DescriptionAiError) -> ApiError {
    use super::worker_description_ai::DescriptionAiError;
    let status = match error {
        DescriptionAiError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        DescriptionAiError::TimedOut => StatusCode::GATEWAY_TIMEOUT,
        DescriptionAiError::InvalidResponse | DescriptionAiError::Failed => StatusCode::BAD_GATEWAY,
    };
    ApiError::new(status, "description_improvement_failed", error.to_string())
}

const MAX_DESCRIPTION_SOURCE_BYTES: u64 = 64 * 1024;

async fn repository_description_draft(workspace: &Path) -> Result<String, ApiError> {
    let repository_name = workspace
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("This repository");
    let package_json = read_description_source(workspace, "package.json").await;
    let cargo_toml = read_description_source(workspace, "Cargo.toml").await;
    let pyproject = read_description_source(workspace, "pyproject.toml").await;
    let readme = read_first_available(
        workspace,
        &[
            "README.md",
            "README.MD",
            "readme.md",
            "README.txt",
            "README",
        ],
    )
    .await;

    let package_metadata = package_json
        .as_deref()
        .and_then(|content| serde_json::from_str::<serde_json::Value>(content).ok());
    let display_name = package_metadata
        .as_ref()
        .and_then(|value| value.get("name"))
        .and_then(serde_json::Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(repository_name);
    let summary = package_metadata
        .as_ref()
        .and_then(|value| value.get("description"))
        .and_then(serde_json::Value::as_str)
        .and_then(clean_summary)
        .or_else(|| cargo_toml.as_deref().and_then(manifest_description))
        .or_else(|| pyproject.as_deref().and_then(manifest_description))
        .or_else(|| readme.as_deref().and_then(readme_summary));
    let implementation = if package_json.is_some() {
        "JavaScript or TypeScript application"
    } else if cargo_toml.is_some() {
        "Rust application or service"
    } else if pyproject.is_some() {
        "Python application or service"
    } else {
        "software repository"
    };
    let ownership = summary
        .unwrap_or_else(|| format!("the {display_name} product and its repository-owned behavior"));
    let ownership = ownership.trim().trim_end_matches(['.', '!', '?']);
    let draft = format!(
        "{display_name} owns {ownership}. This worker should receive changes to this {implementation}, including its product behavior, implementation, tests, and release configuration. Cross-repository coordination stays with Queen or Scout."
    );
    clean_summary(&draft).ok_or_else(|| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "description_unavailable",
            "Swarm could not find usable repository metadata; enter a routing description manually",
        )
    })
}

async fn repository_description_context(
    workspace: &Path,
    is_scout: bool,
) -> Result<String, ApiError> {
    let repository_name = workspace
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Repository");
    let local_draft = if is_scout {
        SCOUT_ROUTING_DESCRIPTION.to_owned()
    } else {
        repository_description_draft(workspace).await?
    };
    let package_json = read_description_source(workspace, "package.json").await;
    let cargo_toml = read_description_source(workspace, "Cargo.toml").await;
    let pyproject = read_description_source(workspace, "pyproject.toml").await;
    let readme = read_first_available(
        workspace,
        &[
            "README.md",
            "README.MD",
            "readme.md",
            "README.txt",
            "README",
        ],
    )
    .await;
    let package_description = package_json
        .as_deref()
        .and_then(|content| serde_json::from_str::<serde_json::Value>(content).ok())
        .and_then(|value| {
            value
                .get("description")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .and_then(|value| clean_summary(&value));
    let manifest_description = cargo_toml
        .as_deref()
        .and_then(manifest_description)
        .or_else(|| pyproject.as_deref().and_then(manifest_description));
    let readme_excerpt = readme.as_deref().and_then(readme_summary);
    let mut sections = vec![
        format!("Repository name: {repository_name}"),
        format!("Local deterministic draft: {local_draft}"),
    ];
    if is_scout {
        sections.push("Swarm role: Scout is the protected projects-root worker for deliberate cross-repository discovery, worktree preparation, and coordinated work that Queen later divides among repository workers.".to_owned());
    }
    if let Some(description) = package_description {
        sections.push(format!("Package description: {description}"));
    }
    if let Some(description) = manifest_description {
        sections.push(format!("Manifest description: {description}"));
    }
    if let Some(excerpt) = readme_excerpt {
        sections.push(format!("README excerpt: {excerpt}"));
    }
    Ok(sections.join("\n"))
}

async fn read_first_available(workspace: &Path, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(content) = read_description_source(workspace, name).await {
            return Some(content);
        }
    }
    None
}

async fn read_description_source(workspace: &Path, name: &str) -> Option<String> {
    let path = workspace.join(name);
    let metadata = tokio::fs::symlink_metadata(&path).await.ok()?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_DESCRIPTION_SOURCE_BYTES
    {
        return None;
    }
    tokio::fs::read_to_string(path).await.ok()
}

fn manifest_description(content: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "description")
            .then(|| value.trim().trim_matches(['\'', '"']))
            .and_then(clean_summary)
    })
}

fn readme_summary(content: &str) -> Option<String> {
    let mut paragraph = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        if line.starts_with('#')
            || line.starts_with("![")
            || line.starts_with("[![")
            || line.starts_with('<')
            || line.starts_with("---")
        {
            continue;
        }
        paragraph.push(line);
        if paragraph.join(" ").len() >= 600 {
            break;
        }
    }
    clean_summary(&paragraph.join(" "))
}

pub(super) fn clean_summary(value: &str) -> Option<String> {
    let normalized = value
        .replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() || normalized.chars().any(char::is_control) {
        return None;
    }
    let end = normalized
        .char_indices()
        .map(|(index, character)| index + character.len_utf8())
        .take_while(|end| *end <= 2_000)
        .last()
        .unwrap_or(0);
    (end > 0).then(|| normalized[..end].trim().to_owned())
}

pub(super) async fn start_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<StartWorkerRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    require_valid_size(request.rows, request.columns)?;
    let worker_id = parse_worker_id(&worker_id)?;
    // The operator pressing Start wakes a worker Queen or they put to sleep
    // (ADR 0295).
    task_store(&state)?
        .end_worker_sleep(worker_id)
        .map_err(|error| task_store_error(&error))?;
    crate::worker_runtime::forget_worker_failure(&state, worker_id).await;
    state
        .worker_recovery_attempts
        .write()
        .await
        .remove(&worker_id);
    let worker = start_worker_process(
        &state,
        worker_id,
        TerminalSize::new(request.rows, request.columns),
    )
    .await?;
    Ok(Json(worker).into_response())
}

/// Opens a scratch shell in a worker's workspace.
///
/// Deliberately NOT a worker lifecycle operation. It does not wake the worker,
/// does not touch its state, and does not clear its errors the way `start_worker`
/// does — it borrows the workspace path and nothing else. The session it returns
/// is unbound, so the roster never shows it.
///
/// Ungated on purpose: anyone holding the operator token can already create a
/// worker that runs arbitrary code, so a shell exposes no capability the token
/// did not already carry. It makes it direct rather than new.
///
/// # Errors
/// Returns an error when unauthorized, the size is invalid, the worker is
/// unknown, or the terminal host refuses.
pub(super) async fn open_shell(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
    Json(request): Json<StartWorkerRequest>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    require_valid_size(request.rows, request.columns)?;
    let worker_id = parse_worker_id(&worker_id)?;
    let session_id = open_worker_shell(
        &state,
        worker_id,
        TerminalSize::new(request.rows, request.columns),
    )
    .await?;
    Ok(Json(serde_json::json!({ "session_id": session_id.to_string() })).into_response())
}

pub(super) async fn stop_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let worker_id = parse_worker_id(&worker_id)?;
    // It stays asleep until Queen or the operator wakes it: no message that
    // waits for it and no card's answer starts it again (ADR 0295). Recorded
    // first, so a wake read in the same moment as the stop sees it.
    task_store(&state)?
        .put_worker_to_sleep(
            worker_id,
            swarm_persistence::SleepBy::Operator,
            None,
            unix_timestamp(),
        )
        .map_err(|error| task_store_error(&error))?;
    // The operator pressing Stop records no reason, and that is honest: an
    // absent reason means "not recorded" rather than a guess.
    let view = stand_worker_down(&state, worker_id, None).await?;
    Ok(Json(view).into_response())
}

/// Stands a worker down: stops its session, releases what that session held,
/// and clears its error state.
///
/// Extracted so the operator's stop button and Queen's sleep tool are the SAME
/// operation rather than two that drift. The guard about whether a given caller
/// MAY stop this worker belongs to the caller, not here — the operator may stop
/// anything, and Queen is refused while the worker holds Active work.
///
/// Releasing the session's assignments is what makes the worker wakeable again
/// afterwards: the task keeps its assigned worker, only the session binding
/// ends, so a later assignment queues a fresh guarded wake.
pub(super) async fn stand_worker_down(
    state: &AppState,
    worker_id: WorkerId,
    ended: Option<(&str, &str)>,
) -> Result<crate::WorkerView, ApiError> {
    let _guard = state.worker_lifecycle.lock().await;
    let is_scout = task_store(state)?
        .scout_worker_id()
        .map_err(|error| task_store_error(&error))?
        == Some(worker_id);
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    task_store(state)?
        .clear_worker_revival_intent(worker_id)
        .map_err(|error| task_store_error(&error))?;
    if let Some(session_id) = profile.active_session_id {
        crate::worker_runtime::stop_worker_session_preserving_context(state, session_id).await?;
        task_store(state)?
            .release_worker_session_because(session_id, ended)
            .map_err(|error| task_store_error(&error))?;
        task_store(state)?
            .release_session_assignments(session_id)
            .map_err(|error| task_store_error(&error))?;
    }
    crate::worker_runtime::forget_worker_failure(state, worker_id).await;
    state
        .worker_recovery_attempts
        .write()
        .await
        .remove(&worker_id);
    state.control_room_notify.notify_waiters();
    let profile = task_store(state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    Ok(worker_view(
        profile,
        WorkerViewFacts {
            system_role: is_scout.then_some("scout"),
            ..WorkerViewFacts::default()
        },
    ))
}

#[cfg(test)]
mod description_tests {
    use super::*;

    #[tokio::test]
    async fn repository_draft_prefers_bounded_manifest_metadata() {
        let directory = tempfile::tempdir().unwrap();
        tokio::fs::write(
            directory.path().join("package.json"),
            r#"{"name":"meadow","description":"Manages customer gardens and seasonal plans."}"#,
        )
        .await
        .unwrap();
        tokio::fs::write(
            directory.path().join("README.md"),
            "# Ignore this\n\nA less precise summary.",
        )
        .await
        .unwrap();

        let draft = repository_description_draft(directory.path())
            .await
            .unwrap();
        assert!(draft.starts_with("meadow owns Manages customer gardens and seasonal plans"));
        assert!(draft.contains("JavaScript or TypeScript application"));
        assert!(draft.contains("Queen or Scout"));
    }

    #[tokio::test]
    async fn repository_draft_uses_readme_without_following_markdown_badges() {
        let directory = tempfile::tempdir().unwrap();
        tokio::fs::write(
            directory.path().join("README.md"),
            "# Clover\n\n[![build](badge.svg)](ci)\n\nClover coordinates durable worker sessions for software teams.\n\n## Setup\nDo not include this.",
        )
        .await
        .unwrap();

        let draft = repository_description_draft(directory.path())
            .await
            .unwrap();
        assert!(draft.contains("coordinates durable worker sessions for software teams"));
        assert!(!draft.contains("badge.svg"));
        assert!(!draft.contains("Do not include this"));
    }

    #[tokio::test]
    async fn claude_context_contains_only_bounded_metadata_not_manifest_scripts() {
        let directory = tempfile::tempdir().unwrap();
        tokio::fs::write(
            directory.path().join("package.json"),
            r#"{"name":"clover","description":"Coordinates garden work.","scripts":{"private":"do-not-send"}}"#,
        )
        .await
        .unwrap();
        tokio::fs::write(
            directory.path().join("README.md"),
            "# Clover\n\nA friendly garden coordination tool.\n\nSECRET SECOND PARAGRAPH",
        )
        .await
        .unwrap();

        let context = repository_description_context(directory.path(), false)
            .await
            .unwrap();
        assert!(context.contains("Coordinates garden work"));
        assert!(context.contains("friendly garden coordination tool"));
        assert!(!context.contains("do-not-send"));
        assert!(!context.contains("SECRET SECOND PARAGRAPH"));
        assert!(context.len() < super::super::worker_description_ai::MAX_CONTEXT_BYTES);
    }

    #[tokio::test]
    async fn scout_context_preserves_cross_repository_routing_role() {
        let directory = tempfile::tempdir().unwrap();
        let context = repository_description_context(directory.path(), true)
            .await
            .unwrap();

        assert!(context.contains("Swarm role: Scout"));
        assert!(context.contains("cross-repository"));
        assert!(context.contains(SCOUT_ROUTING_DESCRIPTION));
        assert!(!context.contains("Cross-repository coordination stays with Queen or Scout"));
    }
}

/// Reports the repository state of one worker.
///
/// Scoped to a single worker on purpose. The context bar that shows this is
/// per-selected-worker, so the read is too: a roster of thirty-two workers
/// never turns into thirty-two subprocesses on refresh.
///
/// # Errors
/// Returns an error when the worker is unknown or its repository cannot be read.
pub(super) async fn worker_repository(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<WorkerId>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let profile = task_store(&state)?
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?;
    let status = repository_status(&profile.workspace).await;
    let body = status.as_deref().map(parse_repository_status);
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

#[derive(Deserialize)]
pub(super) struct LatestQuery {
    /// The start of the operator's day, which only their browser knows.
    since: i64,
}

/// What the worker last said and finished, for the header above its terminal.
pub(super) async fn worker_latest(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(worker_id): AxumPath<WorkerId>,
    Query(query): Query<LatestQuery>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let latest = task_store(&state)?
        .worker_latest(worker_id, query.since)
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(latest)).into_response())
}

/// Runs one bounded porcelain status. A repository that is missing, is not a
/// Git checkout, or takes too long reports nothing rather than failing the
/// worker view that asked.
async fn repository_status(workspace: &str) -> Option<String> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["status", "--porcelain", "--branch"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Checks reported SHAs against the repository, ONCE, and says what it found.
///
/// The verdict is a snapshot taken now. It is never recomputed: this repository
/// squash-merges and rebases as a matter of routine, so a SHA that was real when
/// reported routinely stops existing later. Re-checking would turn green
/// evidence red weeks after the fact for work that was perfectly correct, and a
/// check that fails on correct input teaches its reader to ignore it.
///
/// A WORKSPACE THAT IS NOT A CHECKOUT IS NOT AN ERROR. Work in a directory
/// nobody put under version control still has to be able to close, so that
/// reports `NotARepository` with every commit `Unchecked` — which is a
/// different answer from `Missing`, and deliberately so.
/// ⚠️ `elsewhere` IS SEARCHED ONLY FOR A SHA THE TASK'S OWN WORKSPACE DID NOT
/// HAVE, and it exists because `Missing` was being read as an accusation.
///
/// A task may legitimately name a workspace that is not where its code lives:
/// operator ruling 01a07352 put a member-services WORKER on a platform ticket,
/// which moves ownership and not the code. Member Services then reported a
/// real, merged, CI-green SHA and this function said "missing" — the exact
/// shape that means fabricated work. Nobody auditing it later would reach the
/// truth without independently re-deriving the mismatch.
///
/// Bounded on purpose: the fallback runs per missing SHA, over workspaces the
/// Hive already has configured, and stops at the first that holds the commit.
/// A clean report costs nothing extra, because nothing is missing to chase.
pub(super) async fn verify_reported_commits(
    workspace: &str,
    elsewhere: &[String],
    shas: &[String],
) -> (CommitRepositoryState, Vec<TaskCommit>) {
    if git(workspace, &["rev-parse", "--git-dir"]).await.is_none() {
        let unchecked = shas
            .iter()
            .map(|sha| TaskCommit {
                sha: sha.clone(),
                verdict: CommitVerdict::Unchecked,
                subject: String::new(),
                changed_paths: Vec::new(),
                found_in: None,
                on_default_branch: None,
            })
            .collect();
        return (CommitRepositoryState::NotARepository, unchecked);
    }
    let default = default_branch(workspace).await;
    let mut verified = Vec::with_capacity(shas.len());
    for sha in shas {
        let mut found = verify_one(workspace, sha).await;
        if found.verdict == CommitVerdict::Missing {
            found = locate_elsewhere(elsewhere, sha).await.unwrap_or(found);
        }
        // Asked in this workspace only: git cannot say for a commit it does
        // not have, so one found in another workspace stays `None`.
        if let Some(branch) = default.as_deref() {
            found.on_default_branch = holds(workspace, branch, &found.sha).await;
        }
        verified.push(found);
    }
    (CommitRepositoryState::Read, verified)
}

/// The full name of the ref a repository's work lands on (ADR 0189).
///
/// origin/HEAD names it where a clone set it. A checkout whose remote was
/// added after `git init` has none, and 8 of this Hive's checkouts had none on
/// 2026-11-24, so origin's main or master stands in. A repository with no
/// remote has nowhere to merge to, and its own main or master is where its work
/// lands: the dogfood fixtures are such repositories. Anything else is `None`,
/// and then nothing is established about where a commit is.
pub(crate) async fn default_branch(workspace: &str) -> Option<String> {
    let head = git(
        workspace,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .await
    .map(|head| head.trim().to_owned())
    .filter(|head| !head.is_empty());
    let remotes = git(workspace, &["remote"]).await?;
    let fallbacks = if remotes.trim().is_empty() {
        ["refs/heads/main", "refs/heads/master"]
    } else {
        ["refs/remotes/origin/main", "refs/remotes/origin/master"]
    };
    // origin/HEAD first, but only when the branch it names exists: after the
    // remote renames its default and a prune, it names a ref that is gone.
    let candidates: Vec<String> = head
        .into_iter()
        .chain(fallbacks.into_iter().map(str::to_owned))
        .collect();
    let mut arguments = vec!["for-each-ref", "--format=%(refname)"];
    arguments.extend(candidates.iter().map(String::as_str));
    let listed = git(workspace, &arguments).await?;
    candidates
        .into_iter()
        .find(|candidate| listed.lines().any(|line| line.trim() == candidate))
}

/// Whether `branch` reaches `sha`, or `None` when git could not say.
///
/// The full ref name is the pattern, so git lists that ref or nothing.
async fn holds(workspace: &str, branch: &str, sha: &str) -> Option<bool> {
    git(
        workspace,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            sha,
            branch,
        ],
    )
    .await
    .map(|refs| !refs.trim().is_empty())
}

/// Looks for one missing SHA in the other workspaces this Hive knows about.
///
/// Returns `None` when no configured repository holds it — which leaves the
/// original `Missing`, and that verdict then means what a reader takes it to
/// mean: not anywhere Swarm can see.
async fn locate_elsewhere(elsewhere: &[String], sha: &str) -> Option<TaskCommit> {
    for candidate in elsewhere {
        if git(candidate, &["rev-parse", "--git-dir"]).await.is_none() {
            continue;
        }
        let found = verify_one(candidate, sha).await;
        // Only a commit a ref still reaches. A dangling object in some other
        // repository is not evidence that the work is real, and promoting it
        // would trade one misleading verdict for another.
        if found.verdict == CommitVerdict::Present {
            return Some(TaskCommit {
                verdict: CommitVerdict::InAnotherWorkspace,
                found_in: Some(candidate.clone()),
                ..found
            });
        }
    }
    None
}

async fn verify_one(workspace: &str, sha: &str) -> TaskCommit {
    // THE TYPE IS ASKED FOR, not just existence. A tag or a tree whose name a
    // worker pasted is not a commit, and reporting it as present would put a
    // non-commit into a record the next step reads as one.
    let kind = git(workspace, &["cat-file", "-t", sha]).await;
    if kind.as_deref().map(str::trim) != Some("commit") {
        return TaskCommit {
            sha: sha.to_owned(),
            verdict: CommitVerdict::Missing,
            subject: String::new(),
            changed_paths: Vec::new(),
            found_in: None,
            on_default_branch: None,
        };
    }
    // RECORDED BY THE FULL SHA, not by the name given. An abbreviation kept
    // as given makes the same commit recorded again by its full SHA a second
    // row, and a branch name would later name other work.
    let resolved = git(
        workspace,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{sha}^{{commit}}"),
        ],
    )
    .await
    .map(|full| full.trim().to_owned())
    .filter(|full| !full.is_empty())
    .unwrap_or_else(|| sha.to_owned());
    let sha = resolved.as_str();
    let subject = git(workspace, &["show", "--no-patch", "--format=%s", sha])
        .await
        .unwrap_or_default()
        .trim()
        .to_owned();
    // --no-renames: a rename is listed as the path it left and the path it
    // reached. Git's default lists only where it went, so moving a file out of
    // a folder a task must not touch, or out of code into docs, would be
    // recorded as touching only the destination.
    //
    // Paths are recorded as git prints them, quoted and escaped where git
    // quotes them, as they always were, so which work reads as documentation
    // only does not change. The must-not-touch comparison reads the quoting
    // back (ADR 0172); git quotes a name holding a `"`, a `\` or a control
    // character whatever its settings, so it could not be switched off here.
    let changed_paths = git(
        workspace,
        &[
            "show",
            "--pretty=format:",
            "--name-only",
            "--no-renames",
            sha,
        ],
    )
    .await
    .unwrap_or_default()
    .lines()
    .filter(|line| !line.trim().is_empty())
    .map(str::to_owned)
    .collect();
    // REACHABLE, not merely present. `cat-file` still finds a commit that a
    // rebase orphaned, right up until it is collected — so a dangling SHA would
    // otherwise read exactly like a live one.
    let reached = git(
        workspace,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "--contains",
            sha,
        ],
    )
    .await
    .is_some_and(|refs| !refs.trim().is_empty());
    TaskCommit {
        sha: sha.to_owned(),
        verdict: if reached {
            CommitVerdict::Present
        } else {
            CommitVerdict::Unreachable
        },
        subject,
        changed_paths,
        found_in: None,
        on_default_branch: None,
    }
}

/// The repository a workspace belongs to: git's common directory, which is the
/// same for a checkout and every worktree of it (ADR 0198). `None` where git
/// cannot read one, and that worker shares nothing.
async fn git_repository(workspace: &str) -> Option<String> {
    let path = git(
        workspace,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    tokio::fs::canonicalize(path)
        .await
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

/// Reads and records one profile's repository (ADR 0198). A failure is
/// logged: the worker then works exactly as it did before sharing existed.
pub(super) async fn record_worker_repository(
    store: &swarm_persistence::TaskStore,
    profile: &WorkerProfile,
) {
    let repository = git_repository(&profile.workspace).await;
    if let Err(error) = store.set_worker_repository(profile.id, repository.as_deref()) {
        tracing::warn!(worker_id = %profile.id, message = %error, "worker repository could not be recorded");
    }
}

/// Reads every live worker profile's repository, once when the API starts.
pub(super) async fn record_worker_repositories(
    store: &swarm_persistence::TaskStore,
    profiles: &[WorkerProfile],
) {
    for profile in profiles
        .iter()
        .filter(|profile| profile.role == swarm_domain::WorkerRole::Worker)
    {
        record_worker_repository(store, profile).await;
    }
}

/// One bounded git invocation. Anything that fails, is not a checkout, or takes
/// too long answers `None` rather than failing the report that asked.
pub(crate) async fn git(workspace: &str, args: &[&str]) -> Option<String> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(args)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// What `git status --porcelain --branch` says about a worker's repository.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(super) struct RepositoryState {
    /// The checked-out branch, or `None` while `HEAD` is detached.
    branch: Option<String>,
    detached: bool,
    /// Paths differing from `HEAD`, staged or not.
    changed_paths: usize,
}

/// Reads one repository's state from a single porcelain status.
///
/// Parsed rather than shelled out to twice: the branch header and the change
/// list come from the same invocation, so the two can never disagree, and a
/// worker costs one subprocess rather than two.
fn parse_repository_status(status: &str) -> RepositoryState {
    let mut branch = None;
    let mut detached = false;
    let mut changed_paths = 0;
    for line in status.lines() {
        let Some(header) = line.strip_prefix("## ") else {
            if !line.trim().is_empty() {
                changed_paths += 1;
            }
            continue;
        };
        if header.starts_with("HEAD (no branch)") {
            detached = true;
            continue;
        }
        // `main...origin/main [ahead 1]` names the local branch first.
        let name = header
            .split("...")
            .next()
            .unwrap_or(header)
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if !name.is_empty() {
            branch = Some(name.to_owned());
        }
    }
    RepositoryState {
        branch,
        detached,
        changed_paths,
    }
}

#[cfg(test)]
mod repository_tests {
    use super::*;

    #[test]
    fn reads_a_clean_branch() {
        let state = parse_repository_status("## main...origin/main");

        assert_eq!(state.branch.as_deref(), Some("main"));
        assert_eq!(state.changed_paths, 0);
        assert!(!state.detached);
    }

    #[test]
    fn counts_every_differing_path_whether_staged_or_not() {
        let state = parse_repository_status(
            "## work/thing...origin/work/thing [ahead 2]\n M src/lib.rs\nA  src/new.rs\n?? notes.md\n",
        );

        assert_eq!(state.branch.as_deref(), Some("work/thing"));
        assert_eq!(state.changed_paths, 3);
    }

    #[test]
    fn reports_a_branch_with_no_upstream() {
        assert_eq!(
            parse_repository_status("## local-only").branch.as_deref(),
            Some("local-only")
        );
    }

    #[test]
    fn names_no_branch_while_head_is_detached() {
        let state = parse_repository_status("## HEAD (no branch)\n M src/lib.rs");

        assert!(state.detached);
        assert_eq!(state.branch, None);
        assert_eq!(state.changed_paths, 1);
    }

    #[test]
    fn treats_an_empty_status_as_a_repository_with_nothing_to_say() {
        assert_eq!(
            parse_repository_status(""),
            RepositoryState {
                branch: None,
                detached: false,
                changed_paths: 0,
            }
        );
    }
}

/// Claims a worker for this device without sending it anything.
///
/// [ADR 0049]. A phone showing "On another desktop" named a device the operator
/// may have walked away from and offered nothing to do about it; the only
/// remedy was to type into the worker, which sends real input to a real
/// provider. Reclaiming a screen and instructing an agent are not the same act.
///
/// Granted, not negotiated: engagement identifies a device, but every device
/// here belongs to one operator, so a second device asking is that person
/// saying where they now are rather than two parties contending.
///
/// The lease is shorter than typing earns and viewing does not renew it.
/// Engagement holds back a worker's coordination, so a claim that costs nothing
/// to make must not silence a worker for as long as demonstrated presence does.
/// Typing converts it to a full lease through the path that already exists.
/// Terminal geometry is untouched: ADR 0045 gives resize authority to the
/// device actually typing, and this device is not.
pub(super) async fn claim_worker(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath((worker_id, device_id)): AxumPath<(String, String)>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let worker_id = parse_worker_id(&worker_id)?;
    let device_id = PresenceDeviceId::from_str(&device_id).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_presence_device_id",
            "device_id must be a UUID",
        )
    })?;
    let store = task_store(&state)?;
    let session_id = store
        .get_worker_profile(worker_id)
        .map_err(|error| task_store_error(&error))?
        .active_session_id
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "worker_not_running",
                "a sleeping worker has no session to claim",
            )
        })?;
    store
        .renew_worker_engagement(
            session_id,
            Some(device_id),
            unix_timestamp(),
            VIEWING_ENGAGEMENT_LEASE_SECONDS,
        )
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Verification tests that drive a REAL repository.
///
/// A mocked git would let every one of these pass while the command strings are
/// wrong, which is the whole failure this repository keeps writing down. These
/// build a checkout in a temp directory and ask the same binary production asks.
#[cfg(test)]
mod commit_verification_tests {
    use super::*;
    use std::process::Command;

    fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn repository_with_one_commit() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path();
        git_in(path, &["init", "--quiet", "--initial-branch=main"]);
        git_in(path, &["config", "user.email", "worker@example.test"]);
        git_in(path, &["config", "user.name", "Worker"]);
        std::fs::create_dir_all(path.join("docs")).expect("docs dir");
        std::fs::write(path.join("docs/note.md"), "a note\n").expect("write");
        git_in(path, &["add", "docs/note.md"]);
        git_in(path, &["commit", "--quiet", "-m", "docs: write a note"]);
        let sha = git_in(path, &["rev-parse", "HEAD"]);
        (dir, sha)
    }

    /// ⚠️ THE CASE THAT READ AS FABRICATED WORK.
    ///
    /// A task may legitimately name a workspace that is not where its code
    /// lives: operator ruling 01a07352 put a member-services WORKER on a
    /// platform ticket, which moves ownership and not the code. Member Services
    /// then recorded a real, merged, CI-green SHA and this function answered
    /// "missing" — the exact shape that means a worker claimed work it never
    /// did. Anyone auditing the task later reached the opposite of the truth.
    ///
    /// The commit is now reported as real, and the record names the repository
    /// it actually lives in. NOT `Present`: the task's recorded workspace is
    /// still wrong and somebody has to fix it, so `commit_settlement` keeps the
    /// report Unestablished. But "your task points at the wrong repo" and "you
    /// made this up" are different accusations.
    #[tokio::test]
    async fn a_commit_that_lives_in_another_repository_is_not_called_missing() {
        let (elsewhere, sha) = repository_with_one_commit();
        let empty = tempfile::tempdir().unwrap();
        git_in(empty.path(), &["init", "--quiet"]);

        let (state, commits) = verify_reported_commits(
            empty.path().to_str().unwrap(),
            &[elsewhere.path().to_str().unwrap().to_owned()],
            std::slice::from_ref(&sha),
        )
        .await;

        assert_eq!(state, CommitRepositoryState::Read);
        assert_eq!(commits[0].verdict, CommitVerdict::InAnotherWorkspace);
        assert_eq!(
            commits[0].found_in.as_deref(),
            Some(elsewhere.path().to_str().unwrap()),
            "naming the repository is the whole point; the verdict alone still leaves the reader to re-derive it",
        );
        // The facts about the commit are carried across, so the record is as
        // useful as a clean one apart from the workspace being wrong.
        assert_eq!(commits[0].subject, "docs: write a note");
        assert_eq!(commits[0].changed_paths, vec!["docs/note.md".to_owned()]);
    }

    /// ⚠️ AND A SHA NOBODY HAS STAYS MISSING. The fallback must not turn every
    /// invented SHA into a softer verdict — `missing` has to keep meaning
    /// "not anywhere Swarm can see", or the fix would destroy the signal it was
    /// built to protect.
    #[tokio::test]
    async fn an_invented_sha_is_still_missing_after_searching_everywhere() {
        let (elsewhere, _) = repository_with_one_commit();
        let empty = tempfile::tempdir().unwrap();
        git_in(empty.path(), &["init", "--quiet"]);

        let (_, commits) = verify_reported_commits(
            empty.path().to_str().unwrap(),
            &[elsewhere.path().to_str().unwrap().to_owned()],
            &["0123456789abcdef0123456789abcdef01234567".to_owned()],
        )
        .await;

        assert_eq!(commits[0].verdict, CommitVerdict::Missing);
        assert_eq!(commits[0].found_in, None);
    }

    /// Commits a new documentation file and answers its full SHA.
    fn commit_note(dir: &std::path::Path, name: &str) -> String {
        std::fs::write(dir.join("docs").join(name), "another note\n").expect("write");
        git_in(dir, &["add", "docs"]);
        git_in(dir, &["commit", "--quiet", "-m", "docs: another note"]);
        git_in(dir, &["rev-parse", "HEAD"])
    }

    fn on_default_branch(commits: &[TaskCommit]) -> Vec<Option<bool>> {
        commits
            .iter()
            .map(|commit| commit.on_default_branch)
            .collect()
    }

    /// ⚠️ A PULL REQUEST'S BRANCH IS A REF TOO (ADR 0189). `Present` asks
    /// whether ANY ref reaches a commit, so documentation still waiting for its
    /// merge read exactly like documentation on main, and its task closed with
    /// the pull request open. Each commit now also says whether the
    /// repository's default branch held it.
    #[tokio::test]
    async fn a_commit_says_whether_the_default_branch_holds_it() {
        let (seed, landed) = repository_with_one_commit();
        let root = tempfile::tempdir().unwrap();
        let origin = root.path().join("origin.git");
        let checkout = root.path().join("checkout");
        git_in(
            root.path(),
            &[
                "clone",
                "--quiet",
                "--bare",
                seed.path().to_str().unwrap(),
                origin.to_str().unwrap(),
            ],
        );
        // A clone, so origin/HEAD names main the way a clone sets it.
        git_in(
            root.path(),
            &[
                "clone",
                "--quiet",
                origin.to_str().unwrap(),
                checkout.to_str().unwrap(),
            ],
        );
        git_in(&checkout, &["config", "user.email", "worker@example.test"]);
        git_in(&checkout, &["config", "user.name", "Worker"]);
        // A pull request's branch, pushed and waiting for its merge.
        git_in(&checkout, &["switch", "--quiet", "-c", "docs/rename"]);
        let branch = commit_note(&checkout, "branch.md");
        git_in(&checkout, &["push", "--quiet", "origin", "docs/rename"]);
        // Committed on main and not pushed.
        git_in(&checkout, &["switch", "--quiet", "main"]);
        let unpushed = commit_note(&checkout, "unpushed.md");
        let invented = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let workspace = checkout.to_str().unwrap();
        let shas = [landed.clone(), branch.clone(), unpushed, invented];

        let (_, commits) = verify_reported_commits(workspace, &[], &shas).await;
        assert_eq!(
            commits.iter().map(|c| c.verdict).collect::<Vec<_>>(),
            [
                CommitVerdict::Present,
                CommitVerdict::Present,
                CommitVerdict::Present,
                CommitVerdict::Missing
            ],
            "every one but the invented SHA is reachable from some ref"
        );
        assert_eq!(
            on_default_branch(&commits),
            [Some(true), Some(false), Some(false), None]
        );

        // origin/HEAD is read, not assumed to be main: a repository may land
        // its work on a branch of another name.
        git_in(&checkout, &["remote", "set-head", "origin", "docs/rename"]);
        let (_, commits) = verify_reported_commits(workspace, &[], &shas[..2]).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(true)]);

        // An origin/HEAD naming a branch that is gone, as after the remote
        // renamed its default and a prune, is not the default branch.
        git_in(
            &checkout,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/gone",
            ],
        );
        let (_, commits) = verify_reported_commits(workspace, &[], &shas[..2]).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(false)]);

        // Not every checkout has origin/HEAD: one whose remote was added after
        // `git init` never does. origin's main names the default branch there.
        git_in(&checkout, &["remote", "set-head", "origin", "--delete"]);
        let (_, commits) = verify_reported_commits(workspace, &[], &shas[..2]).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(false)]);

        // Without main on origin, origin's master.
        git_in(&checkout, &["update-ref", "-d", "refs/remotes/origin/main"]);
        git_in(
            &checkout,
            &["update-ref", "refs/remotes/origin/master", &branch],
        );
        let (_, commits) = verify_reported_commits(workspace, &[], &shas[..2]).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(true)]);

        // With no origin/HEAD and no main or master on origin, the default
        // branch cannot be found, and nothing is established either way.
        git_in(
            &checkout,
            &["update-ref", "-d", "refs/remotes/origin/master"],
        );
        let (_, commits) = verify_reported_commits(workspace, &[], &shas[..2]).await;
        assert_eq!(on_default_branch(&commits), [None, None]);
    }

    /// A repository with no remote has nowhere to merge to, so its own main or
    /// master is where its work lands. The dogfood fixtures are such
    /// repositories, and their documentation tasks still close themselves.
    #[tokio::test]
    async fn a_repository_with_no_remote_lands_its_work_on_its_own_main() {
        let (dir, landed) = repository_with_one_commit();
        let path = dir.path();
        git_in(path, &["switch", "--quiet", "-c", "topic"]);
        let topic = commit_note(path, "topic.md");
        let workspace = path.to_str().unwrap();
        let shas = [landed, topic];

        let (_, commits) = verify_reported_commits(workspace, &[], &shas).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(false)]);

        git_in(path, &["branch", "--quiet", "-m", "main", "master"]);
        let (_, commits) = verify_reported_commits(workspace, &[], &shas).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(false)]);

        // Holding both, main is the one asked.
        git_in(path, &["branch", "--quiet", "main", "topic"]);
        let (_, commits) = verify_reported_commits(workspace, &[], &shas).await;
        assert_eq!(on_default_branch(&commits), [Some(true), Some(true)]);
    }

    /// A commit named by an abbreviated SHA or a branch is recorded by the full
    /// SHA it resolves to. Otherwise recording the same commit again in another
    /// form adds a second row, and a branch name would later name other work.
    /// A name that resolves to nothing is kept as given, since there is no SHA.
    #[tokio::test]
    async fn a_commit_is_recorded_by_the_full_sha_it_resolves_to() {
        let (dir, sha) = repository_with_one_commit();
        let workspace = dir.path().to_str().unwrap();
        let invented = "0123456789abcdef".to_owned();

        let (_, commits) = verify_reported_commits(
            workspace,
            &[],
            &[sha[..8].to_owned(), "main".to_owned(), invented.clone()],
        )
        .await;
        assert_eq!(commits[0].sha, sha);
        assert_eq!(commits[0].verdict, CommitVerdict::Present);
        assert_eq!(commits[1].sha, sha);
        assert_eq!(commits[2].sha, invented);
        assert_eq!(commits[2].verdict, CommitVerdict::Missing);

        // Found in another workspace, it is still recorded by its full SHA.
        let empty = tempfile::tempdir().unwrap();
        git_in(empty.path(), &["init", "--quiet"]);
        let (_, commits) = verify_reported_commits(
            empty.path().to_str().unwrap(),
            &[workspace.to_owned()],
            &[sha[..8].to_owned()],
        )
        .await;
        assert_eq!(commits[0].verdict, CommitVerdict::InAnotherWorkspace);
        assert_eq!(commits[0].sha, sha);

        // Recorded by its abbreviation and then by its full SHA, one row.
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let task = store.create_task("Built a note", workspace).unwrap();
        for given in [sha[..8].to_owned(), sha.clone()] {
            let (state, commits) =
                verify_reported_commits(workspace, &[], std::slice::from_ref(&given)).await;
            store
                .record_task_commits(task.id, workspace, state, &commits, 1)
                .unwrap();
        }
        let report = store.task_commit_report(task.id).unwrap().unwrap();
        assert_eq!(report.commits.len(), 1, "{:?}", report.commits);
        assert_eq!(report.commits[0].sha, sha);
    }

    /// A rename is recorded as both the path it left and the path it reached,
    /// so a move out of a protected folder is still seen to touch it.
    #[tokio::test]
    async fn a_rename_records_the_path_it_left_and_the_path_it_reached() {
        let (dir, _) = repository_with_one_commit();
        let path = dir.path();
        git_in(path, &["mv", "docs/note.md", "notes.md"]);
        git_in(path, &["commit", "--quiet", "-m", "move the note"]);
        let sha = git_in(path, &["rev-parse", "HEAD"]);

        let (_, commits) =
            verify_reported_commits(path.to_str().unwrap(), &[], std::slice::from_ref(&sha)).await;

        let mut paths = commits[0].changed_paths.clone();
        paths.sort();
        assert_eq!(paths, ["docs/note.md".to_owned(), "notes.md".to_owned()]);
    }

    /// A path git quotes is recorded as git prints it, as it always was, so
    /// which work reads as documentation only is unchanged. The must-not-touch
    /// comparison reads the quoting back, so the path still crosses a pattern
    /// (ADR 0172). Git quotes a non-ASCII name by default, and a name holding
    /// a `"`, a `\` or a tab whatever its settings.
    #[tokio::test]
    async fn a_quoted_path_is_recorded_as_git_prints_it_and_still_crosses() {
        let (dir, _) = repository_with_one_commit();
        let path = dir.path();
        for name in [
            "docs/caf\u{e9}.md",
            "docs/say \"hi\".md",
            "docs/tab\tname.md",
        ] {
            std::fs::write(path.join(name), "a note\n").expect("write");
            git_in(path, &["add", name]);
        }
        git_in(path, &["commit", "--quiet", "-m", "add notes"]);
        let sha = git_in(path, &["rev-parse", "HEAD"]);

        let (state, commits) =
            verify_reported_commits(path.to_str().unwrap(), &[], std::slice::from_ref(&sha)).await;

        let mut recorded = commits[0].changed_paths.clone();
        recorded.sort();
        assert_eq!(
            recorded,
            [
                r#""docs/caf\303\251.md""#.to_owned(),
                r#""docs/say \"hi\".md""#.to_owned(),
                r#""docs/tab\tname.md""#.to_owned(),
            ]
        );
        let report = swarm_domain::TaskCommitReport {
            task_id: swarm_domain::TaskId::new(),
            workspace: path.to_str().unwrap().to_owned(),
            repository_state: state,
            reported_at: 1,
            commits,
        };
        // Quoted, a documentation name reads as code, as it did before.
        assert_eq!(
            swarm_domain::commit_settlement(Some(&report)),
            swarm_domain::CommitSettlement::BuiltCode
        );
        let found = swarm_domain::must_not_touch_report(&["docs/**".to_owned()], Some(&report))
            .expect("the task has patterns");
        let mut crossed: Vec<&str> = found.crossings[0]
            .paths
            .iter()
            .map(|crossed| crossed.path.as_str())
            .collect();
        crossed.sort_unstable();
        assert_eq!(
            crossed,
            [
                "docs/caf\u{e9}.md",
                "docs/say \"hi\".md",
                "docs/tab\tname.md"
            ]
        );
    }

    #[tokio::test]
    async fn a_real_commit_is_present_and_carries_the_paths_it_touched() {
        let (dir, sha) = repository_with_one_commit();
        let (state, commits) = verify_reported_commits(
            dir.path().to_str().unwrap(),
            &[],
            std::slice::from_ref(&sha),
        )
        .await;

        assert_eq!(state, CommitRepositoryState::Read);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].verdict, CommitVerdict::Present);
        assert_eq!(commits[0].sha, sha);
        assert_eq!(commits[0].subject, "docs: write a note");
        // The paths are the point: they are what makes "docs-only" derivable
        // later instead of asserted.
        assert_eq!(commits[0].changed_paths, vec!["docs/note.md".to_owned()]);
    }

    #[tokio::test]
    async fn a_sha_that_does_not_exist_is_missing() {
        let (dir, _) = repository_with_one_commit();
        let invented = "0123456789abcdef0123456789abcdef01234567";
        let (state, commits) =
            verify_reported_commits(dir.path().to_str().unwrap(), &[], &[invented.to_owned()])
                .await;

        assert_eq!(state, CommitRepositoryState::Read);
        assert_eq!(commits[0].verdict, CommitVerdict::Missing);
        assert!(commits[0].changed_paths.is_empty());
    }

    /// A rebase orphans a commit and `cat-file` still finds it.
    ///
    /// This is the case existence alone gets wrong: the object survives until
    /// it is collected, so a dangling SHA reads exactly like a live one unless
    /// something asks whether a ref still reaches it.
    #[tokio::test]
    async fn an_orphaned_commit_is_unreachable_rather_than_present() {
        let (dir, first) = repository_with_one_commit();
        let path = dir.path();
        std::fs::write(path.join("docs/second.md"), "another\n").expect("write");
        git_in(path, &["add", "docs/second.md"]);
        git_in(path, &["commit", "--quiet", "-m", "docs: and another"]);
        let orphaned = git_in(path, &["rev-parse", "HEAD"]);
        git_in(path, &["reset", "--hard", "--quiet", &first]);

        let (_, commits) =
            verify_reported_commits(path.to_str().unwrap(), &[], std::slice::from_ref(&orphaned))
                .await;

        assert_eq!(
            commits[0].verdict,
            CommitVerdict::Unreachable,
            "an orphaned commit still exists as an object; it must not read as present"
        );
    }

    #[tokio::test]
    async fn a_workspace_that_is_not_a_repository_is_unchecked_rather_than_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (state, commits) =
            verify_reported_commits(dir.path().to_str().unwrap(), &[], &["abc1234".to_owned()])
                .await;

        assert_eq!(state, CommitRepositoryState::NotARepository);
        // Unchecked, NOT Missing. Missing is an answer about the repository;
        // this is the absence of a repository to answer. Work in a directory
        // nobody version-controlled still has to be able to close.
        assert_eq!(commits[0].verdict, CommitVerdict::Unchecked);
    }

    #[tokio::test]
    async fn reporting_nothing_reads_the_repository_and_records_no_commits() {
        let (dir, _) = repository_with_one_commit();
        let (state, commits) =
            verify_reported_commits(dir.path().to_str().unwrap(), &[], &[]).await;
        assert_eq!(state, CommitRepositoryState::Read);
        assert!(commits.is_empty());
    }
}
