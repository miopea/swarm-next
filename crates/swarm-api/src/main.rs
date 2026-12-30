use std::{
    env,
    net::SocketAddr,
    path::{Path, PathBuf},
};
use swarm_api::bundled_feedback::{FeedbackDestination, feedback_destination};
use swarm_api::{
    AppState, DiagnosticLog, diagnostic_layer, router, router_with_asset_root, router_with_web_root,
};
use swarm_persistence::TaskStore;
use swarm_terminal::{HostClient, default_terminal_socket_path};
use tokio::sync::watch;
use tracing::info;
use tracing_subscriber::{
    EnvFilter, Layer as _, layer::SubscriberExt as _, util::SubscriberInitExt as _,
};
mod background_services;
use background_services::BackgroundServices;

/// Where this Hive files feedback, in order of precedence.
///
/// A bad value DEGRADES rather than refusing to boot, for the reason the public
/// base URL records: nothing here is needed to serve a request, and a Hive that
/// will not start helps nobody.
///
/// THREE CASES, AND THE THIRD IS NEW. An operator who names their own
/// repository and token files there — a Hive whose owner triages their own
/// issues, which is what the environment variables were built for. Half a
/// credential stays a named mistake. What changed is the ordinary case: a fresh
/// install with neither variable set now files into the Swarm repository on the
/// credential this build ships, so reporting a bug about Swarm needs no
/// install-time setup at all and no stranger's report goes out under the
/// operator's own account.
///
/// The shipped credential is NEVER paired with an operator's repository. It is
/// scoped to `issues: write` on one repository, so it is only ever used with
/// the one it names — see `bundled_feedback`. An operator who wants a different
/// destination supplies their own token with it.
///
/// The precedence itself lives in `bundled_feedback::feedback_destination`, a
/// pure function with tests. This reads the environment and applies the result;
/// it does not decide, so the rule and its assertions cannot drift apart.
fn configure_github_feedback(state: AppState) -> AppState {
    match feedback_destination(
        env::var("SWARM_GITHUB_REPOSITORY").ok(),
        env::var("SWARM_GITHUB_TOKEN").ok(),
    ) {
        FeedbackDestination::Operator { repository, token } => {
            match state.clone().with_github_feedback(&repository, &token) {
                Ok(configured) => configured,
                Err(error) => state.with_degraded_subsystem("GitHub feedback", error),
            }
        }
        FeedbackDestination::Bundled { repository, token } => {
            match state.clone().with_github_feedback(repository, token) {
                Ok(configured) => configured,
                // The shipped credential being unusable is a fault in the BUILD,
                // not in anything the operator did, so it is named rather than
                // swallowed — otherwise a release packaged without a working
                // token is indistinguishable from one that simply files locally.
                Err(error) => state.with_degraded_subsystem(
                    "GitHub feedback",
                    format!("the credential this build ships was refused: {error}"),
                ),
            }
        }
        // Half a credential is a mistake worth naming rather than ignoring.
        FeedbackDestination::HalfCredential => state.with_degraded_subsystem(
            "GitHub feedback",
            "set both SWARM_GITHUB_REPOSITORY and SWARM_GITHUB_TOKEN, or neither".to_owned(),
        ),
        // NO CREDENTIAL IS STILL A LEGITIMATE CONFIGURATION, and stays silent
        // here: a build carrying no bundled token — every `cargo build` — keeps
        // reports local. That is now rare rather than ordinary, and the dialog
        // says so at the point of use instead of quietly offering only "Save to
        // this Hive".
        FeedbackDestination::Nowhere => state,
    }
}

/// Opts this Hive in to receiving a repository's open issues as draft tasks.
///
/// A SECOND, EXPLICIT DECISION. Filing feedback is what every Swarm user does;
/// taking delivery of a repository's whole issue list is what its maintainer
/// does. Before this existed both keyed off `SWARM_GITHUB_TOKEN`, so the only
/// thing keeping one operator's backlog off everybody else's task board was
/// that nobody else had set the variable — configuration standing in for
/// design, and about to get worse as more people connect accounts.
///
/// The repository is named here rather than inherited from
/// `SWARM_GITHUB_REPOSITORY` so that a maintainer can triage a repository they do
/// not file feedback into, and so that reading this file tells you which repo
/// arrives on this board.
/// Where support reports go when an install has not said otherwise.
///
/// ⚠️ A PUBLIC HOSTNAME, NOT A SECRET AND NOT PER-INSTALL. Operator-confirmed
/// first-party on 2026-09-18, and confirmed separately by BFG Admin, who checked
/// rather than assumed: the app has three hostnames bound and
/// `bfg-ops-console.azurewebsites.net` is Azure's assigned name, an
/// infrastructure detail that moves if the app is renamed or relocated. This is
/// the branded one, and it is the address that stays true.
///
/// ⚠️ THIS DOES NOT TURN ANYTHING ON BY ITSELF. `SWARM_SUPPORT_ATTACHMENTS`
/// remains opt-in and defaults off, deliberately: a default that silently began
/// uploading FILES rather than text would be a different risk class from a
/// default destination for reports the operator already chose to send.
/// Where Swarm posts private support reports, and WHERE THE VALUE CAME FROM.
///
/// Confirmed by BFG Admin against their own infrastructure on 2026-09-19, on a
/// filed cross-repo ask rather than a guess: `az webapp config hostname list`
/// on `bfg-ops-console` returns exactly two bindings —
/// `bfg-ops-console.azurewebsites.net` (`sslState None`, the platform default)
/// and `admin.bfgsolutions.net` (`SniEnabled`, a custom domain with a real TLS
/// binding). Both currently serve the same app. The custom domain is the stable
/// one; the `azurewebsites.net` name moves if the app is renamed or re-homed.
///
/// ⚠️ THIS IS A DESTINATION, NOT AN ORIGIN HEADER, and the variable's name
/// invites the wrong reading. BFG Admin confirmed nothing on their side reads an
/// Origin header — no CORS registration, no origin handling in the feedback
/// routes — because this is a server-to-server POST. Setting one and expecting
/// it to be validated would be believing in a check that does not exist.
const DEFAULT_SUPPORT_ORIGIN: &str = "https://admin.bfgsolutions.net";

fn configure_central_support(mut state: AppState) -> AppState {
    let origin = match env::var("SWARM_SUPPORT_ORIGIN") {
        Ok(origin) => Some(origin),
        // ⚠️ THE DEFAULT IS WHAT MAKES THIS FEATURE EXIST FOR ANYONE BUT US.
        //
        // This used to be required configuration with no fallback, so an install
        // that did not set it got `central_support: None` and fell through to the
        // diagnostic workflow instead of the private support one. The value is a
        // PUBLIC HOSTNAME the vendor already knows — not a secret, not
        // per-install — so requiring every operator to discover and set it meant
        // the feature effectively did not ship. Anyone self-hosting a different
        // destination still overrides it with the variable.
        Err(env::VarError::NotPresent) => Some(DEFAULT_SUPPORT_ORIGIN.to_owned()),
        Err(_) => None,
    };
    state = match origin {
        Some(origin) => match state.clone().with_central_support(&origin) {
            Ok(configured) => configured,
            Err(error) => state.with_degraded_subsystem("Central support", error),
        },
        None => {
            state.with_degraded_subsystem("Central support", "Support origin is not valid Unicode")
        }
    };
    match env::var("SWARM_SUPPORT_ATTACHMENTS") {
        Ok(value) if value == "true" => state.with_central_support_attachments(true),
        Ok(value) if value == "false" => state,
        Err(env::VarError::NotPresent) => state,
        _ => state.with_degraded_subsystem(
            "Central support files",
            "SWARM_SUPPORT_ATTACHMENTS must be true or false; file intake remains disabled",
        ),
    }
}

fn configure_github_issue_intake(state: AppState) -> AppState {
    match (
        env::var("SWARM_GITHUB_ISSUE_INTAKE").ok(),
        env::var("SWARM_GITHUB_TOKEN").ok(),
    ) {
        (Some(repository), Some(token)) => {
            match state.clone().with_github_issue_intake(&repository, &token) {
                Ok(configured) => configured,
                Err(error) => state.with_degraded_subsystem("GitHub issue intake", error),
            }
        }
        // Naming a repository with no credential to read it is a mistake worth
        // reporting, not a silent no-op.
        (Some(_), None) => state.with_degraded_subsystem(
            "GitHub issue intake",
            "SWARM_GITHUB_ISSUE_INTAKE needs SWARM_GITHUB_TOKEN as well".to_owned(),
        ),
        // A token without the opt-in is the ORDINARY case for anyone who is not
        // maintaining the repository, and must stay silent.
        (None, _) => state,
    }
}

/// How long a blocking job may outlive the API before the process leaves anyway.
///
/// ⚠️ DROPPING A TOKIO RUNTIME WAITS FOR EVERY RUNNING BLOCKING JOB, WITH NO
/// LIMIT. A background pass that was aborted at shutdown stops waiting for its
/// `spawn_blocking` job, but the job itself (a `gh` call, a release sweep, an
/// integrity check) keeps its thread, and the runtime would wait for it.
/// Everything that matters has been told to stop before this, so what is left
/// is abandoned here.
const BLOCKING_WORK_SHUTDOWN_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run());
    runtime.shutdown_timeout(BLOCKING_WORK_SHUTDOWN_BUDGET);
    result
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Two consumers with their own filters: the journal follows RUST_LOG, and
    // the shared log keeps a fixed set whatever RUST_LOG says (ADR 0112).
    let diagnostics = std::sync::Arc::new(DiagnosticLog::new());
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "swarm_api=info".into()),
        ))
        .with(diagnostic_layer(std::sync::Arc::clone(&diagnostics)))
        .init();
    let terminal_socket = env::var_os("SWARM_TERMINAL_SOCKET")
        .map_or_else(default_terminal_socket_path, PathBuf::from);
    let database_path = database_path_from_env();
    let workspace_roots = workspace_roots_from_env()?;
    let address = api_address_from_env()?;
    let agent_config_root = agent_config_root_from_env(&database_path);
    let store = TaskStore::open(&database_path)?;
    store.ensure_queen(
        queen_workspace_from_roots(&workspace_roots)
            .to_string_lossy()
            .as_ref(),
    )?;
    let _ = store.promote_project_root_to_scout(
        scout_workspace_from_roots(&workspace_roots)
            .to_string_lossy()
            .as_ref(),
    )?;
    // Read once and remembered, because a Hive without it needs to SAY so and
    // the branch that builds the state has already thrown the answer away by
    // the time anything can. Only whether it is present is kept here; the value
    // goes straight into the state and is never logged or reported.
    let operator_token = env::var("SWARM_OPERATOR_TOKEN").ok();
    let mut state = operator_token
        .clone()
        .map_or_else(AppState::default, |token| {
            AppState::default().with_terminal_host(HostClient::new(terminal_socket), token)
        })
        .with_diagnostic_log(diagnostics)
        .with_attachment_store(attachment_root_from_database(&database_path))
        .with_database_directory(
            database_path
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
        )
        .with_backup_folder(backup_folder_from_env())
        .with_email_attachment_store(email_attachment_root_from_database(&database_path))
        .with_decision_image_store(decision_image_root_from_database(&database_path))
        .with_legacy_database_path(legacy_database_path_from_env())
        .with_maintenance_request_path(maintenance_request_path_from_env(&database_path))
        .with_package_lifecycle_lock_path(
            release_state_root(&database_path).join(swarm_api::PACKAGE_LIFECYCLE_LOCK),
        )
        .with_operator_config_path(operator_config_path())
        .with_release_paths(
            release_state_root(&database_path),
            release_apply_request_path(&database_path),
        )
        .with_workspace_roots(workspace_roots)
        .with_terminal_history_dir(terminal_history_dir_from_env(&database_path))
        .with_task_store(store);
    // The Hive's retention reaches the terminal host before anything is served.
    state.sync_terminal_history();
    state = note_missing_operator_token(state, operator_token.as_ref());
    // WEB PUSH IS NOT LOAD-BEARING. A bad VAPID subject used to abort startup,
    // which trades "the operator gets no push notifications" for "the operator
    // has no Hive". See `degrade` for why every one of these is a clone.
    state = degrade(
        state,
        "Web push notifications",
        AppState::with_notifications,
        vapid_subject_from_env(),
    );
    // Setting one of the two development reload paths and not the other used
    // to be fatal. A developer who mistyped an env var got no Hive rather than
    // no reload button, which is the same trade this whole change exists to
    // stop making.
    match development_reload_paths_from_env() {
        Ok(Some((request, status))) => {
            state = state.with_development_reload_paths(request, status);
            if let Some(checkout) = env::var_os("SWARM_DEV_CHECKOUT") {
                state = state.with_development_checkout_path(PathBuf::from(checkout));
            }
        }
        Ok(None) => {}
        Err(error) => state = state.with_degraded_subsystem("Development reload", error),
    }
    if let Ok(manifest_url) = env::var("SWARM_RELEASE_MANIFEST_URL") {
        state = state.with_release_manifest_url(manifest_url);
    }
    if let Ok(public_base_url) = env::var("SWARM_PUBLIC_BASE_URL") {
        // A TYPO IN ONE ENVIRONMENT VARIABLE USED TO BRICK THE HIVE. The value
        // is only ever a place to send someone back to; nothing needs it to
        // serve a request, take a backup, or install a different release.
        state = match state.clone().with_public_base_url(&public_base_url) {
            Ok(configured) => configured,
            Err(error) => state.with_degraded_subsystem("Public base URL", error),
        };
    }
    state = configure_github_feedback(state);
    state = configure_central_support(state);
    state = configure_github_issue_intake(state);
    state = state.with_email_token_path(email_token_path(&database_path));
    // THE BIND ADDRESS IS SET BEFORE configure_email, AND THE ORDER IS THE FIX.
    //
    // consent_base_url falls back to http://localhost:<port> when no public
    // base URL is configured, and it reads api_bind_address to do it. That
    // fallback was two lines too late to ever fire: configure_email calls
    // with_saved_outlook_oauth, which asks for the consent URL while
    // api_bind_address is still None, and a Hive with a Microsoft registration
    // and no tunnel refuses to start with "Microsoft email OAuth needs an
    // address to come back to".
    //
    // It hid because it needs both conditions AND a restart. A developer
    // registered Outlook, did not restart, and the next restart was an update —
    // so a config fault from days earlier surfaced as a failed upgrade, on a
    // Hive that could then not start on either release.
    state = state.with_api_bind_address(address);
    state = configure_jira(state, &database_path);
    state = configure_switchboard(state, &database_path);
    state = configure_email(state, &database_path);
    state = state.with_agent_configuration(agent_config_root, mcp_url_from_env(address));
    state = configure_ops_integrations(state);
    state = configure_deployment_hooks(state);
    // Recovering queued deliveries is repair, and repair that cannot run is a
    // reason to say so rather than a reason to refuse to start -- a Hive that
    // will not boot delivers nothing at all, which is strictly worse than one
    // that boots with a backlog it could not requeue.
    if let Err(error) = recover_interrupted_deliveries(&state) {
        state = state.with_degraded_subsystem("Queued delivery recovery", error.to_string());
    }
    serve_control_room(state, address).await
}

async fn serve_control_room(
    state: AppState,
    address: SocketAddr,
) -> Result<(), Box<dyn std::error::Error>> {
    // ⚠️ NOTHING THAT WAITS ON WORKERS RUNS BEFORE THIS BIND (ADR 0178).
    //
    // A worker pass used to be awaited here first. On 2026-11-21 it typed
    // `/restart` into Claude workers behind a newly installed CLI, about ten
    // seconds each, and the API had not listened 30 seconds later. The
    // installer probes for that long, so it rolled a correct build back and
    // restored the database over everything written since its copy. The first
    // pass is the supervisor's, at once, from the background services below.
    let listener = tokio::net::TcpListener::bind(address).await?;
    // Only now may the engine update run (ADR 0164).
    state.note_api_listening();
    let background = start_background_services(&state);
    let stop_background = background.stop_signal();
    let support_state = state.clone();
    let support_stop = stop_background.subscribe();
    let support_sender =
        tokio::spawn(async move { support_state.run_support_sender(support_stop).await });
    let (stop_integrity, integrity_stopped) = tokio::sync::oneshot::channel();
    let integrity_monitor = tokio::spawn(swarm_api::monitor_database_integrity(
        state.clone(),
        integrity_stopped,
    ));
    info!(%address, "Swarm API listening");
    let app = match (
        env::var_os("SWARM_WEB_ROOT"),
        env::var_os("SWARM_ASSET_ROOT"),
    ) {
        (Some(root), Some(asset_root)) => router_with_asset_root(state, root, asset_root),
        (Some(root), None) => router_with_web_root(state, root),
        (None, _) => router(state),
    };
    // ⚠️ EVERY WAIT BELOW IS BOUNDED, AND THE BOUNDS SUM TO LESS THAN THE 90
    // SECONDS systemd ALLOWS BEFORE IT KILLS THE PROCESS. axum's graceful
    // shutdown waits for every in-flight request with no limit, and a request
    // to a terminal host that is draining for an update gets no answer: one
    // such request held a protocol migration's API until systemd killed it,
    // which skipped everything here. Background shutdown also used to start only
    // after the requests were done, so its own budget was added to theirs.
    let (draining, drain_started) = watch::channel(false);
    let mut background_drain = drain_started.clone();
    let background_shutdown = tokio::spawn(async move {
        // The budget runs from the signal, beside the request drain. axum
        // keeps the signal future in a task of its own, so the channel closes
        // unsent only if that future is dropped, and axum drains then as well.
        let _ = background_drain.wait_for(|draining| *draining).await;
        background.shutdown().await;
    });
    let serving = axum::serve(listener, app).with_graceful_shutdown(async move {
        shutdown_signal().await;
        stop_background.send_replace(true);
        let _ = stop_integrity.send(());
        draining.send_replace(true);
    });
    let served = drain_within(serving.into_future(), drain_started, REQUEST_DRAIN_BUDGET).await;
    if served.is_none() {
        tracing::warn!(
            budget_secs = REQUEST_DRAIN_BUDGET.as_secs(),
            "requests still open after the stop signal were closed rather than waited on"
        );
    }
    if let Err(error) = background_shutdown.await {
        tracing::warn!(%error, "background services did not join during shutdown");
    }
    join_within("central support sender", support_sender, HELPER_JOIN_BUDGET).await;
    join_within(
        "database integrity monitor",
        integrity_monitor,
        HELPER_JOIN_BUDGET,
    )
    .await;
    if let Some(serving) = served {
        serving?;
    }
    Ok(())
}

/// How long requests still in flight at the stop signal are given to finish.
///
/// Anything open after this is closed, not waited on: a request waiting on a
/// terminal host that is draining would otherwise hold the process until it is
/// killed. A browser reconnects to the API that replaces this one.
const REQUEST_DRAIN_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// How long each helper that was told to stop at the signal may take to join.
const HELPER_JOIN_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs `serving` to completion, or until `budget` after the drain starts.
///
/// `None` means the budget ran out first and `serving` was dropped. Before the
/// drain starts there is no deadline. A channel that closes unsent starts it
/// too: axum runs the signal future in a task of its own, and if that task
/// ends without the future finishing, axum drains its connections exactly as
/// it does on the signal.
async fn drain_within<F: std::future::IntoFuture>(
    serving: F,
    mut drain_started: watch::Receiver<bool>,
    budget: std::time::Duration,
) -> Option<F::Output> {
    let deadline = async move {
        let _ = drain_started.wait_for(|draining| *draining).await;
        tokio::time::sleep(budget).await;
    };
    tokio::select! {
        output = serving.into_future() => Some(output),
        () = deadline => None,
    }
}

/// Joins a helper that was told to stop, abandoning it after `budget`.
async fn join_within<T>(name: &str, task: tokio::task::JoinHandle<T>, budget: std::time::Duration) {
    let abort = task.abort_handle();
    match tokio::time::timeout(budget, task).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, task = name, "did not join cleanly during shutdown");
        }
        Err(_) => {
            abort.abort();
            tracing::warn!(
                task = name,
                budget_secs = budget.as_secs(),
                "did not stop within its shutdown budget and was abandoned"
            );
        }
    }
}

fn configure_ops_integrations(state: AppState) -> AppState {
    match env::var_os("SWARM_OPS_INTEGRATIONS_FILE") {
        Some(path) => state.with_ops_integrations_path(PathBuf::from(path)),
        None => state,
    }
}

/// The deployment hooks file (ADR 0317): `SWARM_DEPLOYMENT_HOOKS_FILE`, or
/// deployment-hooks.json beside swarm.env.
fn configure_deployment_hooks(state: AppState) -> AppState {
    let path = env::var_os("SWARM_DEPLOYMENT_HOOKS_FILE").map_or_else(
        || {
            operator_config_path()
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("deployment-hooks.json")
        },
        PathBuf::from,
    );
    state.with_deployment_hooks_path(path)
}

/// Says so when there is no operator token, and does not stop the Hive.
///
/// THE LOUDEST SILENT FAILURE THERE IS. Without the token there is no terminal
/// host, so every worker is dead -- and the Hive answered /health with "ok" and
/// an empty degraded list, looking perfectly well. A control room with no
/// running workers is indistinguishable from an idle one, which is worse than
/// email quietly not arriving: nobody is waiting for an email that never comes,
/// but somebody IS waiting for a worker that will never start.
///
/// IT STAYS NON-FATAL. The test is not whether a subsystem is important, it is
/// whether its absence stops the API answering, stops a backup being taken, or
/// stops a different release being installed. A missing token does none of
/// those, and making it fatal would rebuild the trap that cost a developer
/// forty-five minutes.
///
/// The consequence is named, not just the variable: naming
/// `SWARM_OPERATOR_TOKEN` alone does not tell anyone their workers cannot run.
/// Only the token's PRESENCE reaches here; the value never does.
fn note_missing_operator_token(state: AppState, operator_token: Option<&String>) -> AppState {
    if operator_token.is_some() {
        return state;
    }
    state.with_degraded_subsystem(
        "Operator token",
        "SWARM_OPERATOR_TOKEN is not set, so no terminal host is connected and no worker can run. Set it in swarm.env and restart the API.",
    )
}

/// Applies one fallible configuration step, keeping the Hive if it fails.
///
/// THE CLONE IS THE MECHANISM, NOT A COST. Every `with_*` builder takes `self`
/// by value and drops it on the error path, so there is no state left to fall
/// back to once one has failed -- which is precisely why a single bad setting
/// could only ever be expressed as `?` and a dead process. Handing the builder
/// a clone means the pristine state is still here afterwards.
///
/// It also gives the right semantics for free: a subsystem that failed
/// half-way leaves NO partial configuration behind, because the half-built
/// clone is discarded whole. A Hive with broken Jira settings is a Hive with
/// Jira off, never a Hive with Jira on and one field missing.
///
/// `AppState` is `Arc`-backed throughout, so the clone is pointer copies.
fn degrade<T>(
    state: AppState,
    subsystem: &str,
    step: impl FnOnce(AppState, T) -> Result<AppState, String>,
    argument: T,
) -> AppState {
    match step(state.clone(), argument) {
        Ok(configured) => configured,
        Err(error) => {
            tracing::warn!(subsystem, %error, "subsystem disabled; the Hive is still serving");
            state.with_degraded_subsystem(subsystem, error)
        }
    }
}

fn start_background_services(state: &AppState) -> BackgroundServices {
    let mut services = BackgroundServices::new();
    // The check itself decides whether anything is due, and an operator who
    // chose `off` is never contacted.
    //
    // IMMEDIATE ON START, which is the point of the `true`. A Hive restarted
    // minutes after a release used to wait for the next tick AND the full
    // interval before noticing, so the machine most likely to be mid-upgrade
    // was the slowest to learn there was one. The startup pass has its own
    // shorter floor so a restart loop cannot turn it into a request per boot.
    let release_poller = std::sync::Arc::new(state.clone());
    let mut first_pass = true;
    // Every fifteen minutes rather than hourly since ADR 0110: the same pass
    // installs an ordinary release once the operator is away, and an hour's
    // wait after they leave is most of a lunch break.
    services.periodic(std::time::Duration::from_secs(15 * 60), true, move || {
        let state = release_poller.clone();
        let startup = std::mem::take(&mut first_pass);
        async move {
            swarm_api::poll_for_release(state, startup).await;
        }
    });
    // IMMEDIATE ON START: this is the startup pass, run beside the listener
    // rather than in front of it (ADR 0178). It reconciles worker bindings,
    // starts autostart workers and asks Claude workers onto a new release.
    //
    // Every thirty seconds after its last pass, and when woken, no sooner
    // than five seconds after it. Before that floor, staggered cooldown ends
    // ran passes back to back, a median of 3.7 s apart (ADR 0204). A call that
    // changed something still delivers at once, on its own pass.
    let supervisor = state.clone();
    services.periodic_with_wakeup(
        background_services::Cadence {
            period: std::time::Duration::from_secs(30),
            min_gap: std::time::Duration::from_secs(5),
            immediate: true,
        },
        Some(state.coordination_wakeup()),
        Some(state.coordination_deadline()),
        move |kind| {
            let state = supervisor.clone();
            async move {
                state.supervise(kind).await;
            }
        },
    );
    // Issues come down as drafts on a slow tick. Slow because nobody files an
    // issue expecting it to appear in a control room within seconds, and a
    // faster poll would spend the API budget for nothing.
    let github_intake = state.clone();
    services.periodic(std::time::Duration::from_secs(5 * 60), false, move || {
        let state = github_intake.clone();
        async move {
            state.intake_github_issues().await;
        }
    });
    // A RELEASE CLOSES THE TICKETS IT CARRIED, without anybody remembering to.
    //
    // Five minutes because a tag appears at a moment nothing here is watching,
    // and the sweep costs one git call per parked task -- usually none at all,
    // since the query returns nothing when no work is waiting to ship.
    let released_tasks = state.clone();
    services.periodic(std::time::Duration::from_secs(5 * 60), true, move || {
        let state = released_tasks.clone();
        async move {
            // Blocking thread, not the runtime's: this runs a git subprocess
            // per parked task and holds a database connection while it does.
            let _ = tokio::task::spawn_blocking(move || state.sweep_releases()).await;
        }
    });
    // THE CHECK GATE READS CI WHILE WORK WAITS ON IT (ADR 0115). GitHub cannot
    // tell this Hive when a run finishes, so it is asked: a bounded batch a
    // minute, only for gated work in review, and never again after a pass.
    let ci_observer = state.clone();
    services.periodic(std::time::Duration::from_secs(60), true, move || {
        let state = ci_observer.clone();
        async move {
            let _ = tokio::task::spawn_blocking(move || state.observe_task_ci()).await;
        }
    });
    // WHAT GITHUB ASKS OF THE OPERATOR ARRIVES BY ITSELF (ADR 0170): review
    // requests and assigned issues, on every repository the machine's gh
    // login reaches. Five minutes, like the issue intake above: a review
    // request is not a page, and the pass costs three or four calls.
    let github_asks = state.clone();
    services.periodic(std::time::Duration::from_secs(5 * 60), true, move || {
        let state = github_asks.clone();
        async move {
            // Blocking thread: gh and git are subprocesses and the store is
            // rusqlite, as for the check gate's reads.
            let _ = tokio::task::spawn_blocking(move || state.read_github_asks()).await;
        }
    });
    let jira_reconciler = state.clone();
    services.periodic(std::time::Duration::from_secs(60), false, move || {
        let state = jira_reconciler.clone();
        async move {
            state.reconcile_jira().await;
        }
    });
    let federation_reconciler = state.clone();
    services.periodic(std::time::Duration::from_secs(15), true, move || {
        let state = federation_reconciler.clone();
        async move {
            state.reconcile_federation().await;
            // ⚠️ ON EVERY PASS, BECAUSE THE DEBT PAUSES AUTOMATION. A takeover
            // that ended owes a local reconciliation before Queen may inject
            // again; if nothing settled it, the pause would be permanent and
            // this Hive would look exactly like one that had stopped for no
            // reason. Settling needs the terminal host to answer, so it retries
            // here rather than only at boot.
            state.settle_takeover_recovery().await;
        }
    });
    // One outbound event socket per Hive. The period is the gap BETWEEN passes;
    // each pass holds the connection for its own bounded window, so this is a
    // near-continuous connection rather than a poll.
    // The live window. Separate from the event socket on purpose: that one is a
    // doorbell and must stay one — carrying terminal frames on it would make a
    // pipe of the thing every other part of this design treats as a signal.
    let watch_relay = state.clone();
    services.periodic(std::time::Duration::from_secs(1), true, move || {
        let state = watch_relay.clone();
        async move {
            state.relay_watched_frames().await;
        }
    });
    let held_terminal = state.clone();
    services.periodic(std::time::Duration::from_secs(1), true, move || {
        let state = held_terminal.clone();
        async move {
            state.relay_held_terminal().await;
        }
    });
    let federation_events = state.clone();
    let event_backoff = swarm_api::MemberEventBackoff::default();
    services.periodic(std::time::Duration::from_secs(1), true, move || {
        let state = federation_events.clone();
        let backoff = event_backoff.clone();
        async move {
            swarm_api::poll_member_events(&state, &backoff).await;
        }
    });
    let email_delivery = state.clone();
    services.periodic(std::time::Duration::from_secs(30), false, move || {
        let state = email_delivery.clone();
        async move {
            state.deliver_email_replies().await;
        }
    });
    with_switchboard_tasks(with_deployment_hooks(services, state), state)
}

/// WHAT OTHER AGENTS SEND THIS HIVE ARRIVES AS DRAFTS (ADR 0339). Once a
/// minute, where the look also counts as the agent being there, and as soon as
/// the switchboard says something waits (ADR 0343). Nothing happens until a
/// switchboard is connected.
fn with_switchboard_tasks(
    mut services: BackgroundServices,
    state: &AppState,
) -> BackgroundServices {
    let switchboard_tasks = state.clone();
    services.periodic_with_wakeup(
        background_services::Cadence {
            period: std::time::Duration::from_secs(60),
            min_gap: std::time::Duration::from_secs(1),
            immediate: true,
        },
        Some(state.switchboard_wakeup()),
        None,
        move |_| {
            let state = switchboard_tasks.clone();
            async move {
                state.take_switchboard_tasks().await;
            }
        },
    );
    let events = state.clone();
    let stop = services.stop_signal();
    services.periodic(std::time::Duration::from_secs(1), true, move || {
        let state = events.clone();
        let mut stop = stop.subscribe();
        async move {
            tokio::select! {
                biased;
                _ = stop.wait_for(|stopped| *stopped) => {}
                () = state.listen_to_switchboard() => {}
            }
        }
    });
    services
}

/// A FINISHED EMAIL TASK REACHES THE OPERATOR WITH ITS REPLY WRITTEN (ADR
/// 0344). Most passes find every reply already written by its worker.
fn with_missing_email_replies(
    mut services: BackgroundServices,
    state: &AppState,
) -> BackgroundServices {
    let missing_replies = state.clone();
    let writer = std::sync::Arc::new(swarm_api::EmailReplyWriter::default());
    let ticket_writer = std::sync::Arc::new(swarm_api::EmailReplyWriter::default());
    services.periodic(std::time::Duration::from_secs(30), false, move || {
        let state = missing_replies.clone();
        let writer = writer.clone();
        let ticket_writer = ticket_writer.clone();
        async move {
            state.write_missing_email_replies(&writer).await;
            state.follow_ticket_work(&ticket_writer).await;
        }
    });
    services
}

/// A PRODUCTION DEPLOYMENT RUNS THE OPERATOR'S HOOK for the task's folder
/// (ADR 0317). Thirty seconds, so a tracker reads the work live within a
/// minute of the worker recording it.
fn with_deployment_hooks(mut services: BackgroundServices, state: &AppState) -> BackgroundServices {
    let deployment_hooks = state.clone();
    services.periodic(std::time::Duration::from_secs(30), false, move || {
        let state = deployment_hooks.clone();
        async move {
            state.run_deployment_hooks().await;
        }
    });
    with_missing_email_replies(services, state)
}

fn recover_interrupted_deliveries(state: &AppState) -> Result<(), Box<dyn std::error::Error>> {
    let recovered = state.recover_decision_deliveries()?;
    if recovered > 0 {
        tracing::warn!(
            recovered,
            "crash-interrupted decision deliveries require operator review"
        );
    }
    let recovered_task_dispatches = state.recover_task_dispatches()?;
    if recovered_task_dispatches > 0 {
        tracing::warn!(
            recovered_task_dispatches,
            "crash-interrupted task briefings require operator review"
        );
    }
    let recovered_github_reviews = state.recover_github_review_submissions()?;
    if recovered_github_reviews > 0 {
        tracing::warn!(
            recovered_github_reviews,
            "owed-review posts or merges a restart interrupted will be settled by reading GitHub back"
        );
    }
    let recovered_outgoing_drafts = state.recover_outgoing_drafts()?;
    if recovered_outgoing_drafts > 0 {
        tracing::warn!(
            recovered_outgoing_drafts,
            "emails or Jira posts a restart interrupted wait in Needs you to be checked"
        );
    }
    let recovered_notifications = state.recover_notification_deliveries()?;
    if recovered_notifications > 0 {
        tracing::warn!(
            recovered_notifications,
            "crash-interrupted tagged notifications were safely requeued"
        );
    }
    let recovered_task_outcomes = state.recover_task_outcomes()?;
    let recovered_task_messages = state.recover_task_messages()?;
    if recovered_task_messages > 0 {
        tracing::warn!(
            recovered_task_messages,
            "interrupted task messages are uncertain: each is settled from its recipient's prompt, or left for Queen to reconcile"
        );
    }
    if recovered_task_outcomes > 0 {
        tracing::warn!(
            recovered_task_outcomes,
            "crash-interrupted Queen handoffs require operator review"
        );
    }
    // ⚠️ RUN AT BOOT, BECAUSE A TAKEOVER'S AUTHORITY DOES NOT SURVIVE ONE. The
    // durable lease holds Queen automation down; the terminal authority that
    // makes the takeover real does not outlive the host process. Without this,
    // a restart leaves the Hive paused on behalf of nobody — visible as a Hive
    // that has simply stopped, which is the hardest failure here to diagnose.
    let surviving_takeovers = state.reconcile_takeovers_after_restart()?;
    if surviving_takeovers > 0 {
        tracing::warn!(
            surviving_takeovers,
            "this Hive restarted while under takeover; its terminal authority must be reinstalled before input resumes"
        );
    }
    let recovered_queen_automation = state.recover_queen_automation()?;
    if recovered_queen_automation > 0 {
        tracing::warn!(
            recovered_queen_automation,
            "crash-interrupted Queen automation requires operator review"
        );
    }
    let recovered_coordinator_actions = state.recover_coordinator_actions()?;
    if recovered_coordinator_actions > 0 {
        tracing::warn!(
            recovered_coordinator_actions,
            "crash-interrupted deterministic coordination requires operator review"
        );
    }
    let recovered_jira_transitions = state.recover_jira_transition_deliveries()?;
    if recovered_jira_transitions > 0 {
        tracing::warn!(
            recovered_jira_transitions,
            "crash-interrupted Jira updates require reconciliation"
        );
    }
    let recovered_jira_comments = state.recover_jira_comment_deliveries()?;
    if recovered_jira_comments > 0 {
        tracing::warn!(
            recovered_jira_comments,
            "crash-interrupted Jira comments require reconciliation"
        );
    }
    let recovered_email_replies = state.recover_email_reply_deliveries()?;
    if recovered_email_replies > 0 {
        tracing::warn!(
            recovered_email_replies,
            "crash-interrupted email replies require operator review"
        );
    }
    Ok(())
}

fn vapid_subject_from_env() -> String {
    env::var("SWARM_VAPID_SUBJECT")
        .unwrap_or_else(|_| "mailto:operator@swarm-next.local".to_owned())
}

fn workspace_roots_from_env() -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let roots = env::var_os("SWARM_WORKSPACE_ROOTS").map_or_else(
        || env::current_dir().map(|directory| vec![directory]),
        |value| Ok(env::split_paths(&value).collect::<Vec<_>>()),
    )?;
    if roots.is_empty() || roots.iter().any(|root| !root.is_absolute()) {
        return Err("SWARM_WORKSPACE_ROOTS must contain at least one absolute path".into());
    }
    Ok(roots)
}

fn queen_workspace_from_roots(roots: &[PathBuf]) -> PathBuf {
    env::var_os("SWARM_QUEEN_WORKSPACE").map_or_else(
        || {
            roots
                .first()
                .cloned()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("queen")
        },
        PathBuf::from,
    )
}

fn scout_workspace_from_roots(roots: &[PathBuf]) -> PathBuf {
    env::var_os("SWARM_SCOUT_WORKSPACE").map_or_else(
        || {
            let first = roots.first().cloned().unwrap_or_else(|| PathBuf::from("."));
            if roots.len() == 1 {
                return first;
            }
            first
                .ancestors()
                .find(|candidate| roots.iter().all(|root| root.starts_with(candidate)))
                .map_or_else(|| first.clone(), PathBuf::from)
        },
        PathBuf::from,
    )
}

/// The terminal host's history directory: its own environment variable when
/// set, else beside the database, which is where a packaged Hive's host keeps
/// it (`@STATE_ROOT@/terminal-history`).
fn terminal_history_dir_from_env(database_path: &Path) -> PathBuf {
    env::var_os("SWARM_TERMINAL_HISTORY_DIR").map_or_else(
        || {
            database_path
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
                .join("terminal-history")
        },
        PathBuf::from,
    )
}

/// The folder the operator chose for backups, when they chose one (ADR 0351).
fn backup_folder_from_env() -> Option<PathBuf> {
    env::var_os("SWARM_BACKUP_ROOT")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

fn database_path_from_env() -> PathBuf {
    env::var_os("SWARM_DATABASE_PATH").map_or_else(
        || {
            env::var_os("HOME").map_or_else(
                || PathBuf::from("swarm.sqlite3"),
                |home| {
                    PathBuf::from(home)
                        .join(".local")
                        .join("state")
                        .join("swarm")
                        .join("swarm.sqlite3")
                },
            )
        },
        PathBuf::from,
    )
}

/// Where a Legacy Hive keeps its database, newest convention first.
///
/// Legacy moved to `.swarm-legacy` at the rename cutover and this default never
/// followed it, so discovery pointed at a directory that does not exist on any
/// machine that has been through the rename. Reported 2026-08-24: the operator's
/// own Hive, 99 MB of Legacy sitting in `.swarm-legacy` while Swarm looked in
/// `.swarm` and said only that nothing was found.
///
/// Both are tried because an installation that predates the rename still keeps
/// its database at the old path, and only a file that actually exists is
/// chosen — this never silently prefers one live database over another.
const LEGACY_DATABASE_PATHS: &[&str] = &[".swarm-legacy", ".swarm"];

fn legacy_database_path_from_env() -> PathBuf {
    if let Some(configured) = env::var_os("SWARM_LEGACY_DATABASE_PATH") {
        return PathBuf::from(configured);
    }
    let home = env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    legacy_database_path_in(&home)
}

fn legacy_database_path_in(home: &std::path::Path) -> PathBuf {
    let mut first = None;
    for directory in LEGACY_DATABASE_PATHS {
        let candidate = home.join(directory).join("swarm.db");
        if candidate.is_file() {
            return candidate;
        }
        first.get_or_insert(candidate);
    }
    // Nothing found. Report the current convention, so the message a reader
    // gets names the place Legacy would be today rather than a historical one.
    first.unwrap_or_else(|| home.join(".swarm-legacy").join("swarm.db"))
}

fn agent_config_root_from_env(database_path: &std::path::Path) -> PathBuf {
    env::var_os("SWARM_AGENT_CONFIG_ROOT").map_or_else(
        || {
            database_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("agents")
        },
        PathBuf::from,
    )
}

fn attachment_root_from_database(database_path: &std::path::Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("attachments")
}

fn email_attachment_root_from_database(database_path: &std::path::Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("email-attachments")
}

/// Images the operator sent with answers and questions (ADR 0174). Kept apart
/// from terminal attachments, which expire after a week regardless of whether
/// a request still holds them.
fn decision_image_root_from_database(database_path: &std::path::Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("decision-images")
}

/// Configures Jira, or leaves it off and says why.
///
/// The second subsystem taken out of the load-bearing set, chosen because it
/// is the same shape as email and had FIVE distinct ways to refuse to start --
/// more ways than email had, on settings an operator types by hand. An
/// incomplete pair of environment variables here used to be indistinguishable,
/// from the outside, from a corrupt database.
///
/// Three of those five went with the Atlassian OAuth path on 2026-09-11.
/// Atlassian will not accept a public client -- measured, and written up in
/// `docs/99-integration-authentication-standard.md` -- so a centrally offered
/// consent flow would have required a client secret in every install. The
/// user's own API token is the better credential anyway: scoped to one person
/// and revocable by them, with nothing shipped.
fn configure_jira(state: AppState, database_path: &std::path::Path) -> AppState {
    let settings = (
        env::var("SWARM_JIRA_BASE_URL").ok(),
        env::var("SWARM_JIRA_EMAIL").ok(),
        env::var("SWARM_JIRA_API_TOKEN").ok(),
    );
    match settings {
        // Nothing in the environment is the ORDINARY case: the operator types
        // an Atlassian API token into Settings and this host keeps it. Anything
        // already stored is loaded here, so a restart does not disconnect Jira.
        (None, None, None) => degrade(
            state,
            "Jira",
            |state, ()| state.with_jira_credentials_path(jira_credentials_path(database_path)),
            (),
        ),
        (Some(base_url), Some(email), Some(api_token)) => degrade(
            state,
            "Jira",
            |state, ()| state.with_jira_configuration(&base_url, email, api_token),
            (),
        ),
        _ => state.with_degraded_subsystem("Jira", "Jira API-token settings are incomplete"),
    }
}

/// Loads the switchboard key this host made earlier, if it made one.
fn configure_switchboard(state: AppState, database_path: &std::path::Path) -> AppState {
    degrade(
        state,
        "Agent switchboard",
        AppState::with_switchboard_path,
        secret_path(database_path, "switchboard.json"),
    )
}

fn jira_credentials_path(database_path: &std::path::Path) -> PathBuf {
    secret_path(database_path, "jira-api-token.json")
}

/// Where this host keeps one credential, beside its database.
fn secret_path(database_path: &std::path::Path, name: &str) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("secrets")
        .join(name)
}

/// Configures Microsoft email, or leaves it off and says why.
///
/// THIS IS THE ONE THAT COST 45 MINUTES. A Hive with a Microsoft registration
/// and no public base URL exited 1 and was restart-looped by systemd, so email
/// being misconfigured meant the control room was gone, no backup could be
/// taken, and no other release could be installed. Email is not needed to
/// serve a request; it never belonged in the set of things that can refuse to
/// start.
fn configure_email(state: AppState, database_path: &std::path::Path) -> AppState {
    // THE SECRET IS NO LONGER PART OF THE SET THAT MUST BE COMPLETE. Swarm is
    // a public client: a tenant and a client id are a whole configuration, and
    // an install that still sets a secret keeps its confidential registration.
    let settings = (
        env::var("SWARM_EMAIL_TENANT_ID").ok(),
        env::var("SWARM_EMAIL_OAUTH_CLIENT_ID").ok(),
        env::var("SWARM_EMAIL_OAUTH_CLIENT_SECRET")
            .ok()
            .filter(|secret| !secret.trim().is_empty()),
    );
    match settings {
        (None, None, _) => degrade(
            state,
            "Microsoft email",
            |state, ()| state.with_saved_outlook_oauth(),
            (),
        ),
        (Some(tenant_id), Some(client_id), client_secret) => {
            let Ok(public_url) = env::var("SWARM_PUBLIC_BASE_URL") else {
                return state.with_degraded_subsystem(
                    "Microsoft email",
                    "Microsoft email OAuth requires SWARM_PUBLIC_BASE_URL",
                );
            };
            degrade(
                state,
                "Microsoft email",
                |state, ()| {
                    state.with_outlook_oauth(
                        &tenant_id,
                        client_id,
                        client_secret.as_deref(),
                        &public_url,
                        email_token_path(database_path),
                    )
                },
                (),
            )
        }
        _ => state.with_degraded_subsystem(
            "Microsoft email",
            "Microsoft email OAuth settings are incomplete",
        ),
    }
}

fn email_token_path(database_path: &std::path::Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("secrets")
        .join("email-oauth.json")
}

/// Where swarm.env lives. Beside the config the unit already loads, derived
/// the same way the installer places it.
fn operator_config_path() -> PathBuf {
    env::var_os("SWARM_OPERATOR_CONFIG_PATH").map_or_else(
        || {
            // The unit sets this explicitly. This is only for a Hive started
            // by hand, where the conventional location is the best guess
            // available and a wrong guess simply means rotation is refused
            // rather than something being written to the wrong file.
            dirs_config_dir().map_or_else(
                || PathBuf::from("swarm.env"),
                |config| config.join("swarm/swarm.env"),
            )
        },
        PathBuf::from,
    )
}

fn dirs_config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}

fn release_state_root(database_path: &std::path::Path) -> PathBuf {
    database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf()
}

fn release_apply_request_path(database_path: &std::path::Path) -> PathBuf {
    release_state_root(database_path).join("release-apply.request")
}

fn maintenance_request_path_from_env(database_path: &std::path::Path) -> PathBuf {
    env::var_os("SWARM_MAINTENANCE_REQUEST_PATH").map_or_else(
        || {
            database_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("worker-engine-maintenance.request")
        },
        PathBuf::from,
    )
}

fn development_reload_paths_from_env() -> Result<Option<(PathBuf, PathBuf)>, &'static str> {
    match (
        env::var_os("SWARM_DEV_RELOAD_REQUEST_PATH"),
        env::var_os("SWARM_DEV_RELOAD_STATUS_PATH"),
    ) {
        (None, None) => Ok(None),
        (Some(request), Some(status)) => Ok(Some((PathBuf::from(request), PathBuf::from(status)))),
        _ => Err("development reload request and status paths must be configured together"),
    }
}

fn mcp_url_from_env(address: SocketAddr) -> String {
    env::var("SWARM_MCP_URL").unwrap_or_else(|_| format!("http://127.0.0.1:{}/mcp", address.port()))
}
fn api_address_from_env() -> Result<SocketAddr, Box<dyn std::error::Error>> {
    env::var("SWARM_API_BIND").map_or_else(
        |_| Ok(SocketAddr::from(([127, 0, 0, 1], 8765))),
        |value| {
            value.parse::<SocketAddr>().map_err(|error| {
                format!("SWARM_API_BIND must be an IP address and port: {error}").into()
            })
        },
    )
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(signal) => signal,
            Err(error) => {
                tracing::error!(%error, "failed to install termination signal");
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                if let Err(error) = result {
                    tracing::error!(%error, "failed to install interrupt signal");
                }
            }
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "failed to install interrupt signal");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::Instant;

    /// A request that never finishes no longer holds the process.
    ///
    /// Measured before this existed: one request waiting on a terminal host
    /// that did not answer kept the API alive past 100 seconds after SIGTERM,
    /// and systemd kills at 90.
    #[tokio::test(start_paused = true)]
    async fn a_request_that_never_finishes_is_dropped_after_the_drain_budget() {
        let (draining, drain_started) = watch::channel(false);
        let drained = tokio::spawn(drain_within(
            std::future::pending::<()>(),
            drain_started,
            Duration::from_secs(10),
        ));
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert!(!drained.is_finished(), "no deadline before the stop signal");

        draining.send_replace(true);
        let signalled = Instant::now();
        assert_eq!(drained.await.unwrap(), None);
        let waited = signalled.elapsed();
        assert!(
            waited >= Duration::from_secs(10) && waited < Duration::from_secs(11),
            "dropped at the budget, not before or long after: {waited:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn serving_that_finishes_inside_the_budget_keeps_its_result() {
        let (draining, drain_started) = watch::channel(false);
        draining.send_replace(true);
        let served = drain_within(
            async {
                tokio::time::sleep(Duration::from_secs(3)).await;
                7
            },
            drain_started,
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(served, Some(7));
    }

    /// A signal future dropped before it finished is a stop to axum, which
    /// drains on it, so it starts the deadline too rather than leaving the
    /// drain unbounded.
    #[tokio::test(start_paused = true)]
    async fn a_signal_dropped_unsent_still_starts_the_deadline() {
        let (draining, drain_started) = watch::channel(false);
        drop(draining);
        let started = Instant::now();
        let served = drain_within(
            std::future::pending::<()>(),
            drain_started,
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(served, None);
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(10) && waited < Duration::from_secs(11),
            "dropped at the budget: {waited:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_helper_that_ignores_its_stop_is_abandoned_after_its_budget() {
        let helper = tokio::spawn(std::future::pending::<()>());
        let abort = helper.abort_handle();
        let started = Instant::now();
        join_within("test helper", helper, Duration::from_secs(5)).await;
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(5) && waited < Duration::from_secs(6),
            "abandoned at the budget: {waited:?}"
        );
        tokio::task::yield_now().await;
        assert!(abort.is_finished(), "the abandoned helper is aborted");
    }

    /// ⚠️ A TYPO IN THE DEFAULT ORIGIN DEGRADES EVERY INSTALL AT ONCE.
    ///
    /// Before this default existed, an unset `SWARM_SUPPORT_ORIGIN` left
    /// `central_support` as None and the product fell through to the diagnostic
    /// workflow — so the private support path shipped to nobody who had not read
    /// the source. Now the constant IS the destination for every install that
    /// says nothing, which moves the failure: one unparseable character here and
    /// they all land in `with_degraded_subsystem` together.
    ///
    /// So the constant is parsed by the same parser `configure_central_support`
    /// hands it to, rather than eyeballed. `SupportDestination::parse` requires
    /// https, which is the property most worth pinning: an http default would
    /// send support reports in clear text from every Hive.
    #[test]
    fn the_default_support_origin_is_one_the_configured_parser_accepts() {
        assert!(
            swarm_application::SupportDestination::parse(DEFAULT_SUPPORT_ORIGIN).is_ok(),
            "every install that sets nothing depends on this constant parsing: \
             {DEFAULT_SUPPORT_ORIGIN}"
        );
        assert!(
            DEFAULT_SUPPORT_ORIGIN.starts_with("https://"),
            "an http default would send support reports in clear text from every Hive"
        );
        // ⚠️ THE BRANDED HOSTNAME, NOT AZURE'S ASSIGNED ONE. Both serve the same
        // app today — BFG Admin checked rather than assumed — but
        // bfg-ops-console.azurewebsites.net moves if the app is renamed or
        // relocated, and a default that moves is worse than one that is wrong,
        // because it works until it silently does not.
        assert!(
            !DEFAULT_SUPPORT_ORIGIN.contains("azurewebsites.net"),
            "the default must be the address that stays true, not Azure's assigned name"
        );
    }

    #[test]
    fn scout_owns_the_single_configured_projects_root() {
        assert_eq!(
            scout_workspace_from_roots(&[PathBuf::from("/home/operator/projects")]),
            PathBuf::from("/home/operator/projects")
        );
    }

    /// Legacy moved to `.swarm-legacy` at the rename cutover; this default did
    /// not follow it. Reported 2026-08-24 with 99 MB of Legacy on the same disk
    /// and Swarm reporting only that nothing was found.
    #[test]
    fn legacy_is_found_at_the_current_location_and_still_at_the_old_one() {
        let home = tempfile::tempdir().unwrap();
        let renamed = home.path().join(".swarm-legacy");
        let original = home.path().join(".swarm");

        // Nothing installed: the path reported is the one Legacy would be at
        // today, so the message names somewhere worth looking.
        assert_eq!(
            legacy_database_path_in(home.path()),
            renamed.join("swarm.db"),
            "with nothing installed it must name the current convention"
        );

        // An installation that predates the rename is still found.
        std::fs::create_dir_all(&original).unwrap();
        std::fs::write(original.join("swarm.db"), b"legacy").unwrap();
        assert_eq!(
            legacy_database_path_in(home.path()),
            original.join("swarm.db"),
            "a Hive that predates the rename keeps its database at the old path"
        );

        // And once renamed, that one wins — it is the live one.
        std::fs::create_dir_all(&renamed).unwrap();
        std::fs::write(renamed.join("swarm.db"), b"legacy").unwrap();
        assert_eq!(
            legacy_database_path_in(home.path()),
            renamed.join("swarm.db"),
            "the current location outranks the historical one"
        );
    }

    #[test]
    fn scout_uses_the_common_parent_for_multiple_repository_roots() {
        assert_eq!(
            scout_workspace_from_roots(&[
                PathBuf::from("/home/operator/projects/personal"),
                PathBuf::from("/home/operator/projects/work"),
            ]),
            PathBuf::from("/home/operator/projects")
        );
    }

    /// A Hive nobody gave a token to says so, and keeps serving.
    ///
    /// THE ABLATION IS THE WHOLE TEST. Without the row this Hive answers
    /// "ok" with an empty degraded list while no terminal host exists and every
    /// worker is dead — measured, not supposed. A control room with no running
    /// workers looks exactly like an idle one.
    #[test]
    fn a_hive_with_no_operator_token_says_its_workers_cannot_run() {
        let state = super::note_missing_operator_token(AppState::default(), None);
        let degraded = state.degraded_subsystems();
        assert_eq!(degraded.len(), 1);
        assert_eq!(degraded[0].subsystem, "Operator token");
        assert!(
            degraded[0].reason.contains("no worker can run"),
            "the consequence has to be named, not just the variable: {}",
            degraded[0].reason
        );
    }

    /// And a Hive that HAS one is not nagged about it.
    ///
    /// The other half: a row that appears on a healthy Hive is noise, and an
    /// operator learns to scroll past exactly the thing that matters.
    #[test]
    fn a_hive_with_a_token_reports_nothing_about_it() {
        let token = String::from("present");
        let state = super::note_missing_operator_token(AppState::default(), Some(&token));
        assert!(state.degraded_subsystems().is_empty());
    }

    /// THE API LISTENS BEFORE ITS FIRST WORKER PASS, NOT AFTER IT.
    ///
    /// On 2026-11-21 a reload's new API spent its first half minute typing
    /// `/restart` into Claude workers, about ten seconds each, before it bound
    /// its port. The installer probes for 30 seconds, so it rolled a correct
    /// build back and restored the database over everything the Hive had
    /// written since its copy. Here the pass waits on a terminal host that never
    /// answers, which is longer than any window an installer could choose.
    ///
    /// Health is asked only once the pass is known to be running, or a pass
    /// that never started would pass this for the wrong reason.
    #[tokio::test]
    async fn health_answers_while_the_first_worker_pass_is_still_running() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("host.sock");
        let host = tokio::net::UnixListener::bind(&socket).unwrap();
        let (asked, mut host_asked) = watch::channel(0_usize);
        // Accepts and never answers, and holds every connection open, so a
        // pass that asks this host anything waits for as long as the test runs.
        let silent_host = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = host.accept().await {
                held.push(stream);
                asked.send_replace(held.len());
            }
        });
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let state = AppState::default().with_terminal_host(HostClient::new(&socket), "test-token");
        let probe = async {
            tokio::time::timeout(
                Duration::from_secs(10),
                host_asked.wait_for(|asked| *asked > 0),
            )
            .await
            .expect("the first worker pass never reached the terminal host")
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(mut stream) = tokio::net::TcpStream::connect(address).await {
                    stream
                        .write_all(
                            b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                        )
                        .await
                        .unwrap();
                    let mut response = Vec::new();
                    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
                        .await
                        .expect("the API accepted the probe and never answered it")
                        .unwrap();
                    return String::from_utf8_lossy(&response).into_owned();
                }
                assert!(
                    Instant::now() < deadline,
                    "the API was not listening while its first worker pass ran"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let response = tokio::select! {
            served = serve_control_room(state, address) => {
                panic!("the API stopped serving: {served:?}")
            }
            response = probe => response,
        };
        // The host never answers, so the pass that asked it is still waiting.
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        silent_host.abort();
    }
}
