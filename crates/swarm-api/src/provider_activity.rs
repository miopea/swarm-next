use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use serde::Serialize;
use swarm_domain::ProviderKind;
use swarm_domain::{ControlRoomEventKind, WorkerProfile, WorkerSessionId};
use swarm_terminal::{
    HostRequest, HostResponse, ProviderActivity, ProviderTurn, ProviderTurnPhase, ProviderTurnWait,
    TerminalSnapshot, classify_provider_activity,
};

use crate::{ApiError, AppState, authorize, terminal_host::request_host};

#[derive(Clone, Debug, Serialize)]
pub(super) struct ProviderCapabilitiesView {
    claude_code: bool,
    codex: bool,
    experimental: Option<swarm_domain::ExperimentalProviderAvailability>,
    /// The release each provider resolves to now, and the workers still running
    /// something older.
    ///
    /// Claude and Codex update themselves and the running process keeps
    /// executing what it started with, so an update installed while workers are
    /// up is not running anywhere until each one restarts.
    #[serde(default)]
    superseded: Vec<SupersededProviderView>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct SupersededProviderView {
    provider: &'static str,
    version: Option<String>,
    installed_at: Option<i64>,
    worker_ids: Vec<String>,
    /// The roster name of each of those workers, by id, so that the notice can
    /// say which workers it means and not only how many.
    worker_names: BTreeMap<String, String>,
    /// Of those, the workers Swarm moves onto the release itself: with
    /// `/restart` (ADR 0122), or by stopping and starting each when it rests
    /// where Claude has no `/restart` (ADR 0197). The rest need the operator's
    /// Restart. The name is older than the second way.
    in_place_worker_ids: Vec<String>,
    /// Of those, the ones already asked and still on the older release.
    asked_worker_ids: Vec<String>,
}

/// The workers still running a provider release that disk has moved past.
///
/// A failed roster read is unavailable evidence, not an empty update list.
/// So is a worker behind the release that the roster cannot name.
fn superseded_providers(
    state: &AppState,
    claude_release: Option<&swarm_terminal::ProviderRelease>,
    claude_restart: Option<bool>,
    codex_release: Option<&swarm_terminal::ProviderRelease>,
    executables: &HashMap<WorkerSessionId, Option<String>>,
) -> Result<Vec<SupersededProviderView>, ApiError> {
    let store = crate::task_store(state)?;
    let (sessions, queen) = store
        .active_worker_sessions()
        .and_then(|sessions| Ok((sessions, store.queen_worker_id()?)))
        .map_err(|error| crate::task_store_error(&error))?;
    let running = |session: &swarm_persistence::ActiveWorkerSession| {
        executables
            .get(&session.session_id)
            .and_then(Option::as_deref)
    };
    let mut superseded = [
        (
            "claude_code",
            swarm_domain::ProviderKind::ClaudeCode,
            claude_release,
        ),
        ("codex", swarm_domain::ProviderKind::Codex, codex_release),
    ]
    .into_iter()
    .filter_map(|(name, kind, release)| {
        let behind = sessions
            .iter()
            .filter(|session| {
                session.provider == kind
                    && swarm_terminal::provider_release_superseded(
                        release,
                        session.started_at,
                        running(session),
                    )
            })
            .collect::<Vec<_>>();
        let moves_itself = behind
            .iter()
            .filter(|session| {
                state.provider_updates.moves_itself(
                    session,
                    release,
                    running(session),
                    claude_restart,
                    queen,
                )
            })
            .collect::<Vec<_>>();
        // Asked in place, still behind, and not known to lack `/restart`: the
        // workers Claude refused, which only the operator's Restart asks again.
        let asked = release
            .filter(|release| {
                state
                    .provider_updates
                    .moves_in_place(release, claude_restart)
            })
            .map(|release| state.provider_updates.asked_onto(release))
            .unwrap_or_default();
        (!behind.is_empty()).then(|| SupersededProviderView {
            provider: name,
            version: release.and_then(|release| release.version.clone()),
            installed_at: release.and_then(|release| release.installed_at),
            worker_ids: behind
                .iter()
                .map(|session| session.worker_id.to_string())
                .collect(),
            worker_names: BTreeMap::new(),
            in_place_worker_ids: moves_itself
                .iter()
                .map(|session| session.worker_id.to_string())
                .collect(),
            asked_worker_ids: moves_itself
                .iter()
                .filter(|session| asked.contains(&session.session_id))
                .map(|session| session.worker_id.to_string())
                .collect(),
        })
    })
    .collect::<Vec<_>>();
    if superseded.is_empty() {
        return Ok(superseded);
    }
    let roster = store
        .list_worker_profiles()
        .map_err(|error| crate::task_store_error(&error))?
        .into_iter()
        .map(|profile| (profile.id.to_string(), profile.name))
        .collect::<HashMap<_, _>>();
    for provider in &mut superseded {
        provider.worker_names = provider
            .worker_ids
            .iter()
            .map(|id| {
                roster
                    .get(id)
                    .map(|name| (id.clone(), name.clone()))
                    .ok_or_else(|| {
                        ApiError::new(
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            "provider_status_unavailable",
                            "A worker on an older provider release is not on the roster. Existing workers are unchanged.",
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
    }
    Ok(superseded)
}

async fn observe(
    state: &AppState,
    profiles: &[WorkerProfile],
    live: &HashSet<WorkerSessionId>,
) -> (
    HashMap<WorkerSessionId, ProviderSignals>,
    Option<swarm_terminal::PlanUsage>,
) {
    let observations = profiles
        .iter()
        .filter_map(|profile| {
            let session_id = profile.active_session_id?;
            live.contains(&session_id)
                .then_some((session_id, profile.provider))
        })
        .collect::<Vec<_>>();
    // Held across the reads so that two looks at once, one from each open
    // page, do not both pay for a whole snapshot: the second waits for the
    // first and then finds nothing new (ADR 0139).
    let mut screens = state.provider_screens.lock().await;
    // Bounded by the sessions live now. A session that is not live is never
    // read again, so its reading goes.
    let mut previous = std::mem::take(&mut *screens);
    let looks = observations
        .into_iter()
        .map(|(session_id, provider)| {
            let last = previous
                .remove(&session_id)
                .filter(|reading| reading.provider == provider);
            (session_id, provider, last)
        })
        .collect::<Vec<_>>();
    stream::iter(looks)
        .map(|(session_id, provider, last)| async move {
            observe_screen(state, session_id, provider, last)
                .await
                .map(|(signals, reading, plan)| (session_id, signals, reading, plan))
        })
        .buffer_unordered(8)
        .filter_map(async move |observation| observation)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .fold(
            (HashMap::new(), None),
            |(mut observed, newest), (session_id, signals, reading, plan)| {
                screens.insert(session_id, reading);
                observed.insert(session_id, signals);
                (observed, crate::plan_usage::newer(newest, plan))
            },
        )
}

/// What one whole read of a session's screen said, kept so that a later look
/// finding nothing drawn since can reuse it (ADR 0139).
///
/// Reusing it is exact, not an approximation. The host advances a session's
/// sequence for every frame of output and for every resize, and it answers a
/// read after a sequence with no frames only when it holds nothing newer. So
/// an empty answer means the screen these were derived from is still the
/// screen. Everything else in a look — the hooks' turn report and how long
/// the terminal has been quiet — comes fresh with every answer.
#[derive(Debug)]
pub(super) struct ScreenReading {
    provider: ProviderKind,
    sequence: u64,
    activity: ProviderActivity,
    background_work: swarm_terminal::BackgroundWork,
    turn_ended: bool,
    menu: Option<swarm_terminal::ClaudeMenu>,
}

impl ScreenReading {
    fn read(provider: ProviderKind, snapshot: &TerminalSnapshot) -> Self {
        let activity = classify_observed_activity(provider, snapshot);
        Self {
            provider,
            sequence: snapshot.sequence,
            activity,
            background_work: swarm_terminal::background_work(provider, snapshot),
            // Only a Claude turn report ever asks.
            turn_ended: provider == ProviderKind::ClaudeCode && turn_ended_on_screen(snapshot),
            menu: open_menu(provider, activity, snapshot),
        }
    }

    fn signals(
        &self,
        turn: Option<&ProviderTurn>,
        last_output_at: Option<i64>,
        now: i64,
    ) -> ProviderSignals {
        with_menu(
            combined_signals(
                self.provider,
                self.activity,
                self.background_work,
                || self.turn_ended,
                turn,
                last_output_at,
                now,
            ),
            self.menu.clone(),
        )
    }
}

/// One look at a session for the roster, reading the whole snapshot only when
/// something has been drawn since the last one (ADR 0139).
///
/// A snapshot carries up to a thousand rows of scrollback, so a whole read is
/// hundreds of kilobytes for the host to format and send and for this side to
/// decode and parse. Most sessions draw nothing between looks.
///
/// Not for deciding whether to type into a session: delivery reads the exact
/// current snapshot itself with `observe_session_snapshot`.
async fn observe_screen(
    state: &AppState,
    session_id: WorkerSessionId,
    provider: ProviderKind,
    last: Option<ScreenReading>,
) -> Option<(
    ProviderSignals,
    ScreenReading,
    Option<swarm_terminal::PlanUsage>,
)> {
    let after_sequence = last.as_ref().map(|reading| reading.sequence);
    let (resume, turn, last_output_at) = read_session(state, session_id, after_sequence).await?;
    let (reading, turn, last_output_at) = match resume {
        swarm_terminal::Resume::Snapshot { snapshot } => (
            ScreenReading::read(provider, &snapshot),
            turn,
            last_output_at,
        ),
        swarm_terminal::Resume::Deltas { frames } if frames.is_empty() => {
            (last?, turn, last_output_at)
        }
        swarm_terminal::Resume::Deltas { .. } => match read_session(state, session_id, None).await?
        {
            (swarm_terminal::Resume::Snapshot { snapshot }, turn, last_output_at) => (
                ScreenReading::read(provider, &snapshot),
                turn,
                last_output_at,
            ),
            (swarm_terminal::Resume::Deltas { .. }, ..) => return None,
        },
    };
    let signals = reading.signals(turn.as_ref(), last_output_at, crate::unix_timestamp());
    let plan = turn.and_then(|turn| turn.plan_usage);
    Some((signals, reading, plan))
}

/// One read of a running session: what the host returned, its turn report and
/// when it last drew. Nothing for a session that is not running.
async fn read_session(
    state: &AppState,
    session_id: WorkerSessionId,
    after_sequence: Option<u64>,
) -> Option<(swarm_terminal::Resume, Option<ProviderTurn>, Option<i64>)> {
    match request_host(
        state,
        HostRequest::Read {
            session_id,
            after_sequence,
        },
    )
    .await
    {
        Ok(HostResponse::Output {
            session_id: observed_session,
            resume,
            running: true,
            provider_turn,
            last_output_at,
        }) if observed_session == session_id => Some((resume, provider_turn, last_output_at)),
        _ => None,
    }
}

/// Reads the exact current host-owned snapshot for one provider session.
///
/// Coordination delivery uses this immediately before writing so an open
/// provider question is an input-authority boundary rather than a visual hint.
/// What one observation of a session saw.
///
/// Activity decides routing; background work is reported beside it so an
/// operator can tell a worker with nothing to do from one that finished while
/// something it started is still running. Both classify as Resting, and that is
/// deliberate — the turn HAS ended — but they are not the same situation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ProviderSignals {
    pub(super) activity: ProviderActivity,
    pub(super) background_work: swarm_terminal::BackgroundWork,
    /// Why the latest turn ended on an API error, while it is the latest
    /// (ADR 0123). Routing still reads the turn as over; this is what the
    /// operator is told about it.
    pub(super) turn_failure: Option<swarm_terminal::ProviderTurnFailure>,
    /// The latest tool call auto mode refused, until Claude runs another tool
    /// or the next turn starts.
    pub(super) denial: Option<swarm_terminal::ProviderDenial>,
    /// Waiting at a permission dialog, with the tool it asks about when the
    /// engine named one (ADR 0206).
    pub(super) permission_prompt: Option<PermissionPromptSeen>,
}

/// A permission dialog this look found a worker waiting at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PermissionPromptSeen {
    pub(super) tool: Option<String>,
    /// When Swarm answers it no, if nobody has by then (ADR 0275).
    pub(super) no_at: Option<i64>,
    /// Claude's question menu on screen, when the dialog is one: compared with
    /// the worker's pending cards, so a card's own question is not shown in
    /// Needs you twice (ADR 0307).
    pub(super) menu: Option<swarm_terminal::ClaudeMenu>,
}

impl ProviderSignals {
    /// What the screen alone says, for a provider with no turn report.
    pub(super) const fn from_screen(
        activity: ProviderActivity,
        background_work: swarm_terminal::BackgroundWork,
    ) -> Self {
        Self {
            activity,
            background_work,
            turn_failure: None,
            denial: None,
            permission_prompt: None,
        }
    }
}

pub(super) async fn observe_session(
    state: &AppState,
    session_id: WorkerSessionId,
    provider: ProviderKind,
) -> Option<ProviderSignals> {
    observe_session_snapshot(state, session_id, provider)
        .await
        .map(|(signals, _)| signals)
}

/// Same fenced observation, retained only for explicitly authorized recovery reads.
pub(super) async fn observe_session_snapshot(
    state: &AppState,
    session_id: WorkerSessionId,
    provider: ProviderKind,
) -> Option<(ProviderSignals, TerminalSnapshot)> {
    match request_host(
        state,
        HostRequest::Read {
            session_id,
            after_sequence: None,
        },
    )
    .await
    {
        Ok(HostResponse::Output {
            session_id: observed_session,
            resume: swarm_terminal::Resume::Snapshot { snapshot },
            running: true,
            provider_turn,
            last_output_at,
        }) if observed_session == session_id => Some((
            observed_signals(
                provider,
                &snapshot,
                provider_turn.as_ref(),
                last_output_at,
                crate::unix_timestamp(),
            ),
            snapshot,
        )),
        _ => None,
    }
}

/// A turn the hooks call open, on a resting prompt whose terminal has drawn
/// nothing for this long, is over.
///
/// A working Claude redraws its spinner and elapsed time every second, so a
/// quiet minute is not a long tool call. This is the bound for a turn that
/// ended without a Stop AND without Claude's end-of-turn line, which has two
/// documented causes (an interrupt and a lost hook) and one undocumented one
/// (a Claude release that draws the line differently). It is never the first
/// answer: the hooks and the end-of-turn line are.
pub(super) const QUIET_TURN_SECONDS: i64 = 60;

/// Everything one read of a session says: the screen, and Claude's own report
/// of its turn when the session has one (ADR 0123).
pub(super) fn observed_signals(
    provider: ProviderKind,
    snapshot: &TerminalSnapshot,
    turn: Option<&ProviderTurn>,
    last_output_at: Option<i64>,
    now: i64,
) -> ProviderSignals {
    let activity = classify_observed_activity(provider, snapshot);
    with_menu(
        combined_signals(
            provider,
            activity,
            swarm_terminal::background_work(provider, snapshot),
            || turn_ended_on_screen(snapshot),
            turn,
            last_output_at,
            now,
        ),
        open_menu(provider, activity, snapshot),
    )
}

/// The menu on screen, beside the permission dialog it may be (ADR 0307).
fn with_menu(
    mut signals: ProviderSignals,
    menu: Option<swarm_terminal::ClaudeMenu>,
) -> ProviderSignals {
    if let Some(prompt) = signals.permission_prompt.as_mut() {
        prompt.menu = menu;
    }
    signals
}

/// Claude's question menu, read only from a screen that shows one.
fn open_menu(
    provider: ProviderKind,
    activity: ProviderActivity,
    snapshot: &TerminalSnapshot,
) -> Option<swarm_terminal::ClaudeMenu> {
    (provider == ProviderKind::ClaudeCode && activity == ProviderActivity::AwaitingOperator)
        .then(|| swarm_terminal::ClaudeMenu::read(snapshot))
        .flatten()
}

/// The screen's answers and the turn report, combined. Whether the screen was
/// read just now or reused from a look that found nothing new since, this is
/// the one place they meet (ADR 0139).
fn combined_signals(
    provider: ProviderKind,
    screen: ProviderActivity,
    screen_background: swarm_terminal::BackgroundWork,
    ended_on_screen: impl FnOnce() -> bool,
    turn: Option<&ProviderTurn>,
    last_output_at: Option<i64>,
    now: i64,
) -> ProviderSignals {
    let Some(turn) = turn.filter(|_| provider == ProviderKind::ClaudeCode) else {
        return ProviderSignals::from_screen(screen, screen_background);
    };
    let quiet = last_output_at.is_some_and(|at| now.saturating_sub(at) >= QUIET_TURN_SECONDS);
    let activity = turn_activity(screen, turn, ended_on_screen, quiet);
    ProviderSignals {
        activity,
        // Claude's list is exact and typed, and every task that finishes
        // starts a short turn of its own whose Stop lists the rest. It is
        // read only from a turn that ENDED: a failed one never refreshed it,
        // and a running one may already have started more.
        background_work: match (turn.phase, turn.background) {
            (ProviderTurnPhase::Ended, Some(reported)) => reported.into(),
            _ => screen_background,
        },
        turn_failure: turn
            .failure
            .filter(|_| turn.phase == ProviderTurnPhase::Failed),
        denial: turn.denial.clone(),
        // Only Claude's own report of a permission wait, never the screen's
        // guess at one, and only while the worker reads as waiting on it.
        permission_prompt: (activity == ProviderActivity::AwaitingOperator
            && turn.waiting == Some(ProviderTurnWait::Permission))
        .then(|| PermissionPromptSeen {
            tool: turn.permission_tool.clone(),
            no_at: turn.permission_no_at,
            menu: None,
        }),
    }
}

/// The screen and the hooks, combined (ADR 0123).
///
/// The hooks are exact about what they report and silent about the rest: Esc
/// and Ctrl+C fire nothing, a queued message starts a turn with no
/// `UserPromptSubmit` of its own, and a local command such as `/compact` is not
/// a turn at all. So:
///
/// - A menu on screen is a question, whatever the hooks last said.
/// - An open turn is working, even on a screen that looks idle. That screen
///   misread is what the hooks are for. Unless Claude's end-of-turn line sits
///   on the resting prompt, or the terminal has gone quiet: then the turn
///   ended without telling anyone.
/// - An ended turn adds nothing to the screen, which is right about the work
///   the hooks never report, except a usage limit Claude will not resume.
fn turn_activity(
    screen: ProviderActivity,
    turn: &ProviderTurn,
    ended_on_screen: impl FnOnce() -> bool,
    quiet: bool,
) -> ProviderActivity {
    if screen == ProviderActivity::AwaitingOperator {
        return ProviderActivity::AwaitingOperator;
    }
    match turn.phase {
        ProviderTurnPhase::Working => {
            if screen == ProviderActivity::Resting && (quiet || ended_on_screen()) {
                ProviderActivity::Resting
            } else if screen != ProviderActivity::Active && turn.waiting.is_some() {
                ProviderActivity::AwaitingOperator
            } else {
                ProviderActivity::Active
            }
        }
        ProviderTurnPhase::Ended | ProviderTurnPhase::Failed => {
            if screen != ProviderActivity::Active
                && turn.waiting == Some(ProviderTurnWait::UsageLimit)
            {
                ProviderActivity::AwaitingOperator
            } else {
                screen
            }
        }
    }
}

/// Whether Claude's own end-of-turn line is the last thing above its prompt.
///
/// Two forms, both measured on 2.1.310 and in this Hive's terminal history:
/// `⎿  Interrupted · What should Claude do instead?` after Esc or Ctrl+C, and
/// `✻ Baked for 3s · done 10:14 PM` after a turn that finished (the verb
/// varies; the shape does not). Directly above the input box only: once a new
/// prompt is echoed below it, the line belongs to a turn that is over.
fn turn_ended_on_screen(snapshot: &TerminalSnapshot) -> bool {
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    let screen = parser.screen();
    let Some(composer) = provider_composer_row(ProviderKind::ClaudeCode, screen) else {
        return false;
    };
    let columns = screen.size().1;
    let Some(line) = (0..composer)
        .rev()
        .map(|row| screen.contents_between(row, 0, row, columns))
        .map(|line| line.trim().to_owned())
        .find(|line| {
            !line.is_empty() && !line.chars().all(|glyph| matches!(glyph, '─' | '━' | '═'))
        })
    else {
        return false;
    };
    let interrupted = line.starts_with('⎿') && line.contains("Interrupted");
    // A past tense and a number. The working spinner carries the same glyph
    // and a present participle, and can say "thought for 1s" in parentheses.
    let finished = line.starts_with('✻')
        && line.split_once(" for ").is_some_and(|(verb, rest)| {
            verb.ends_with("ed") && rest.starts_with(|glyph: char| glyph.is_ascii_digit())
        });
    interrupted || finished
}

/// Adds application-level provider UI recognition without changing the
/// independently deployed terminal engine. Claude can leave a slash-command
/// palette open below its input row; enough suggestions can push the prompt
/// outside the terminal crate's deliberately small recent-line window even
/// though the provider is visibly waiting for input.
pub(super) fn classify_observed_activity(
    provider: ProviderKind,
    snapshot: &TerminalSnapshot,
) -> ProviderActivity {
    let activity = classify_provider_activity(provider, snapshot);
    if matches!(
        activity,
        ProviderActivity::Active | ProviderActivity::AwaitingOperator
    ) {
        return activity;
    }
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    let visible = parser.screen().contents();
    if provider == ProviderKind::ClaudeCode && claude_phrase_spinner_on_screen(&visible) {
        return ProviderActivity::Active;
    }
    if activity == ProviderActivity::Unknown && input_palette_is_resting(provider, &visible) {
        ProviderActivity::Resting
    } else {
        activity
    }
}

/// Whether Claude's working line names what it is doing in several words, as
/// a compaction does: "✶ Compacting conversation… (3s · ↓ 293 tokens)".
///
/// The engine reads a one-word verb only ("✽ Baking… (8m 38s)"), so during a
/// compaction its one busy signal is the footer's "esc to interrupt". A
/// delivery typed into the box replaces that footer, and the screen then read
/// at rest for the rest of the compaction (measured on Claude Code 2.1.337).
/// Swarm's own `/compact` runs for 40–60 s after a run (ADR 0208), so deliveries
/// were written into it, sat unsent in Queen's prompt, and were sent again once
/// the operator pressed Enter.
///
/// Required, to tell the live line from text that only resembles it: a
/// spinner frame at the very start of the row (a reply is indented), a phrase
/// of plain words, the ellipsis, and the elapsed time. A finished compaction
/// clears the screen, so the line is gone once it ends.
fn claude_phrase_spinner_on_screen(visible: &str) -> bool {
    visible
        .lines()
        .rev()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .take(24)
        .any(claude_phrase_spinner_is_running)
}

fn claude_phrase_spinner_is_running(line: &str) -> bool {
    // The engine's spinner frames, in its own order.
    const SPINNER_FRAMES: [char; 7] = ['·', '✢', '✳', '✶', '✻', '✽', '*'];
    let mut characters = line.chars();
    if !characters
        .next()
        .is_some_and(|first| SPINNER_FRAMES.contains(&first))
    {
        return false;
    }
    let Some((phrase, after)) = characters.as_str().trim_start().split_once('…') else {
        return false;
    };
    phrase
        .split(' ')
        .all(|word| !word.is_empty() && word.chars().all(char::is_alphabetic))
        && after
            .trim_start()
            .strip_prefix('(')
            .is_some_and(|elapsed| elapsed.starts_with(|glyph: char| glyph.is_ascii_digit()))
}

/// Returns true when the provider is idle but its current prompt already owns
/// unsubmitted text. A resting footer is not permission to append another
/// coordination message: doing so merges independent tasks and decisions into
/// one prompt and makes a later Enter ambiguous.
pub(super) fn has_open_provider_input(provider: ProviderKind, snapshot: &TerminalSnapshot) -> bool {
    let mut parser = vt100::Parser::new(snapshot.rows, snapshot.columns, 0);
    parser.process(&snapshot.bytes);
    let screen = parser.screen();
    let marker = prompt_marker(provider);
    // Only the lowest prompt marker is the composer. The ones above it are the
    // transcript — commands already submitted, echoed back with their answers.
    // Every row, bottom upwards. Windowing to the last twelve screen rows
    // looked equivalent to the old line-based window and is not: a short
    // transcript sits at the top of the screen, so the composer was never
    // examined at all and every answer was "nothing typed".
    let Some(row) = provider_composer_row(provider, screen) else {
        return false;
    };
    let Some(column) = marker_column(screen, row, marker) else {
        return false;
    };
    let end = composer_end_row(screen, row);
    for input_row in row..end {
        let start = if input_row == row { column + 1 } else { 0 };
        for cell_column in start..snapshot.columns {
            let Some(cell) = screen.cell(input_row, cell_column) else {
                continue;
            };
            let contents = cell.contents();
            if contents.trim().is_empty() {
                continue;
            }
            // Claude draws a suggested command into the empty composer in grey.
            // It is a proposal, not something anybody typed, and it disappears the
            // moment a key is pressed — so treating it as unsent input froze every
            // delivery to that worker for as long as the suggestion was on screen.
            // Measured 2026-08-23: Queen's composer showed "push the architecture
            // doc fix" that nobody had written, and her review was refused for
            // hours.
            if !is_suggestion_styling(cell) {
                return true;
            }
        }
    }
    false
}

/// A styled input-box rule terminates the composer, not its first physical row.
/// With no known box boundary, retain the existing single-row interpretation
/// plus physical wrap continuations; unrelated footer text is not operator input.
fn composer_end_row(screen: &vt100::Screen, row: u16) -> u16 {
    let rows = screen.size().0;
    if let Some(border) = (row + 1..rows).find(|candidate| input_box_rule(screen, *candidate)) {
        return border;
    }
    let mut end = row + 1;
    while end < rows && screen.row_wrapped(end - 1) {
        end += 1;
    }
    end
}

fn input_box_rule(screen: &vt100::Screen, row: u16) -> bool {
    let mut glyphs = 0;
    for column in 0..screen.size().1 {
        let Some(cell) = screen.cell(row, column) else {
            continue;
        };
        let contents = cell.contents();
        if contents.trim().is_empty() {
            continue;
        }
        if !is_suggestion_styling(cell)
            || !contents
                .chars()
                .all(|glyph| matches!(glyph, '─' | '━' | '═'))
        {
            return false;
        }
        glyphs += contents.chars().count();
    }
    glyphs >= 3
}

/// The lowest provider prompt is the current composer, not submitted history.
/// Excerpt readers use the same boundary as the existing input guard so that
/// suggestions and unsent text cannot become apparent conversation history.
pub(super) fn provider_composer_row(provider: ProviderKind, screen: &vt100::Screen) -> Option<u16> {
    let marker = prompt_marker(provider);
    (0..screen.size().0)
        .rev()
        .find(|row| marker_column(screen, *row, marker).is_some())
}

fn prompt_marker(provider: ProviderKind) -> char {
    match provider {
        ProviderKind::ClaudeCode => '\u{276f}',
        ProviderKind::Codex => '\u{203a}',
        // NUL, because this build knows no marker for an unrecognised provider
        // and a terminal never emits one — so nothing matches, which is the
        // honest result. Borrowing another provider's glyph would invent a
        // reading of a screen we cannot interpret.
        //
        // The alpha three take the same answer for the same reason: their
        // prompt markers are unknown here, and none of their CLIs is installed
        // to find out from.
        ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => '\0',
    }
}

fn marker_column(screen: &vt100::Screen, row: u16, marker: char) -> Option<u16> {
    let mut buffer = [0u8; 4];
    let marker = marker.encode_utf8(&mut buffer);
    (0..screen.size().1).find(|column| {
        screen
            .cell(row, *column)
            .is_some_and(|cell| cell.contents() == marker)
    })
}

/// Whether this cell is drawn the way a provider draws a suggestion.
///
/// Deliberately narrow. A false positive here is Swarm typing over something
/// the operator wrote, which is the exact harm the open-input rule exists to
/// prevent, so anything that is not clearly muted counts as typed.
fn is_suggestion_styling(cell: &vt100::Cell) -> bool {
    cell.dim() || is_muted_foreground(cell.fgcolor())
}

fn is_muted_foreground(color: vt100::Color) -> bool {
    match color {
        // Bright black, and the grey end of the 256-colour ramp.
        vt100::Color::Idx(index) => index == 8 || (232..=250).contains(&index),
        // Grey means the channels agree; dark means it is not the body text.
        vt100::Color::Rgb(red, green, blue) => {
            let spread = red.max(green).max(blue) - red.min(green).min(blue);
            spread <= 16 && red.max(green).max(blue) <= 160
        }
        vt100::Color::Default => false,
    }
}

fn input_palette_is_resting(provider: ProviderKind, visible: &str) -> bool {
    let lines = visible.lines().map(str::trim).collect::<Vec<_>>();
    let Some(prompt_index) = lines.iter().rposition(|line| match provider {
        ProviderKind::ClaudeCode => line == &"❯ /" || line.starts_with("❯ /"),
        ProviderKind::Codex => line == &"› /" || line.starts_with("› /"),
        ProviderKind::Gemini
        | ProviderKind::Grok
        | ProviderKind::OpenCode
        | ProviderKind::Unsupported => false,
    }) else {
        return false;
    };
    lines[prompt_index + 1..]
        .iter()
        .filter(|line| line.starts_with('/') && line.len() > 1)
        .take(2)
        .count()
        >= 2
}

pub(super) async fn refresh(
    state: &AppState,
    profiles: &[WorkerProfile],
    live: &HashSet<WorkerSessionId>,
) -> HashMap<WorkerSessionId, ProviderSignals> {
    let (observed, plan) = observe(state, profiles, live).await;
    record_permission_prompts(state, profiles, live, &observed);
    // What the header shows changing is published like a worker change: the
    // reading comes from the workers, and the page already follows that kind
    // (ADR 0238). A look with no reading keeps the one held.
    let plan_changed = {
        let mut held = state.plan_usage.write().await;
        // Kept over time as well (ADR 0365), once for each new reading.
        if let (Some(store), Some(plan)) = (&state.task_store, &plan)
            && held.as_ref().is_none_or(|held| plan.read_at > held.read_at)
        {
            crate::plan_usage::keep(store, plan);
        }
        crate::plan_usage::record(&mut held, plan)
    };
    let (changed, busy) = {
        let mut previous = state.provider_activity.write().await;
        // The time since the last look goes to whoever was busy AT that look.
        let busy = previous
            .iter()
            .filter(|(_, signals)| signals.activity == ProviderActivity::Active)
            .map(|(session, _)| *session)
            .collect::<HashSet<_>>();
        if *previous == observed {
            (false, busy)
        } else {
            previous.clone_from(&observed);
            (true, busy)
        }
    };
    crate::apiary_usage::record_busy_time(state, profiles, &busy, crate::unix_timestamp());
    if changed || plan_changed {
        // A worker's activity is part of its roster row and nothing else the
        // browser reads, so it is a worker change. It used to be a runtime
        // change, which made every open page reload everything, settings and
        // engine capabilities included, each time a worker started or finished
        // a turn: about 940 times a day on the operator's Hive (ADR 0142).
        if let Some(store) = &state.task_store
            && let Err(error) =
                store.record_control_room_event(ControlRoomEventKind::WorkersChanged)
        {
            tracing::warn!(%error, "provider activity change could not publish its worker event");
        }
        state.control_room_notify.notify_waiters();
    }
    observed
}

/// Writes what this look saw at permission dialogs, for Needs you (ADR 0206).
///
/// Every look, not only a changed one, so a write that failed is retried by
/// the next. A worker whose live session this look could not read is in
/// neither list and keeps its row.
fn record_permission_prompts(
    state: &AppState,
    profiles: &[WorkerProfile],
    live: &HashSet<WorkerSessionId>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) {
    let Some(store) = &state.task_store else {
        return;
    };
    let (waiting, cleared) = permission_prompt_rows(profiles, live, observed, |worker, menu| {
        is_own_cards_question(store, worker, menu)
    });
    if let Err(error) = store.sync_permission_prompts(&waiting, &cleared, crate::unix_timestamp()) {
        tracing::warn!(%error, "workers at permission prompts could not be recorded");
    }
}

/// Whether this menu is the question of one of the worker's own pending cards
/// (ADR 0307). A store that cannot be read says no, and the banner shows as it
/// did before.
fn is_own_cards_question(
    store: &swarm_persistence::TaskStore,
    worker: swarm_domain::WorkerId,
    menu: &swarm_terminal::ClaudeMenu,
) -> bool {
    store
        .decision_index_page(Some(worker), 0, 0)
        .is_ok_and(|page| {
            page.pending.iter().any(|card| {
                let questions = card
                    .questions
                    .iter()
                    .map(|question| question.question.as_str())
                    .collect::<Vec<_>>();
                card.requesting_worker_id == worker
                    && crate::answered_question_close::is_cards_question(
                        menu,
                        &questions,
                        &card.allowed_actions,
                    )
            })
        })
}

/// Who this look saw at a permission dialog, and who it saw not waiting or
/// with no live session. A worker whose live session it could not read is in
/// neither.
///
/// A dialog that is one of the worker's own pending cards' question counts as
/// not waiting (ADR 0307): the card is already in Needs you, and answering it
/// there closes the dialog.
fn permission_prompt_rows(
    profiles: &[WorkerProfile],
    live: &HashSet<WorkerSessionId>,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
    own_question: impl Fn(swarm_domain::WorkerId, &swarm_terminal::ClaudeMenu) -> bool,
) -> (
    Vec<swarm_persistence::SeenPrompt>,
    Vec<swarm_domain::WorkerId>,
) {
    let mut waiting = Vec::new();
    let mut cleared = Vec::new();
    for profile in profiles {
        match profile
            .active_session_id
            .filter(|session| live.contains(session))
        {
            None => cleared.push(profile.id),
            Some(session) => match observed.get(&session) {
                None => {}
                Some(signals) => match &signals.permission_prompt {
                    Some(prompt)
                        if prompt
                            .menu
                            .as_ref()
                            .is_some_and(|menu| own_question(profile.id, menu)) =>
                    {
                        cleared.push(profile.id);
                    }
                    Some(prompt) => waiting.push(swarm_persistence::SeenPrompt {
                        worker_id: profile.id,
                        tool: prompt.tool.clone(),
                        no_at: prompt.no_at,
                    }),
                    None => cleared.push(profile.id),
                },
            },
        }
    }
    (waiting, cleared)
}

pub(super) async fn capabilities(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let capabilities = match request_host(&state, HostRequest::ProviderCapabilities).await? {
        HostResponse::ProviderCapabilities {
            claude_code,
            codex,
            experimental,
            claude_release,
            codex_release,
            claude_restart,
        } => ProviderCapabilitiesView {
            claude_code,
            codex,
            experimental,
            superseded: superseded_providers(
                &state,
                claude_release.as_ref(),
                claude_restart,
                codex_release.as_ref(),
                &crate::provider_updates::running_executables(&state)
                    .await
                    .unwrap_or_default(),
            )?,
        },
        _ => {
            return Err(ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "provider_status_unavailable",
                "The worker engine did not return provider availability. Existing workers are unchanged.",
            ));
        }
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(capabilities)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarm_terminal::{CanonicalTerminalState, JournalLimits, TerminalSize};

    fn snapshot(text: &str) -> TerminalSnapshot {
        let mut state = CanonicalTerminalState::new(
            JournalLimits::new(64, 64 * 1024),
            TerminalSize::new(24, 100),
        );
        state.push(text.as_bytes().to_vec());
        state.snapshot()
    }

    /// ADR 0197, amending ADR 0125: while Claude's `/restart` is off, Swarm
    /// stops and starts a Claude worker behind the release itself when it
    /// rests, so the worker counts with the ones Swarm moves, and the notice
    /// asks the operator for nothing. A Codex worker still needs the Restart
    /// button either way.
    #[test]
    fn a_claude_worker_is_moved_by_swarm_while_its_restart_is_off() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let state = AppState::default().with_task_store(store);
        let release = swarm_terminal::ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.311".into(),
            version: Some("2.1.311".into()),
            installed_at: Some(1_000),
        };
        let executables = HashMap::from([(
            session,
            Some("/home/op/.local/share/claude/versions/2.1.310".to_owned()),
        )]);
        let view = |restart| {
            superseded_providers(&state, Some(&release), restart, None, &executables).unwrap()
        };

        let on = view(None);
        assert_eq!(on[0].worker_ids, vec![worker.id.to_string()]);
        assert_eq!(on[0].in_place_worker_ids, on[0].worker_ids);

        let off = view(Some(false));
        assert_eq!(off[0].worker_ids, vec![worker.id.to_string()]);
        assert_eq!(off[0].in_place_worker_ids, off[0].worker_ids);
        assert!(off[0].asked_worker_ids.is_empty());
    }

    /// The notice said "1 worker still runs the older release" and the
    /// operator could not tell which. Each worker behind the release comes
    /// with its roster name, and a worker already on it is not named.
    #[test]
    fn each_worker_behind_the_release_comes_with_its_name() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let mut sessions = Vec::new();
        for (position, name) in [(1, "Petal"), (2, "Moss")] {
            let worker = store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    &format!("/workspace/{name}"),
                    false,
                    position,
                )
                .unwrap();
            let session = WorkerSessionId::new();
            store.bind_worker_session(worker.id, session).unwrap();
            sessions.push((worker.id, session));
        }
        let state = AppState::default().with_task_store(store);
        let release = swarm_terminal::ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.311".into(),
            version: Some("2.1.311".into()),
            installed_at: Some(1_000),
        };
        let [(petal, petal_session), (_, moss_session)] = sessions[..] else {
            unreachable!("two workers were made");
        };
        let executables = HashMap::from([
            (
                petal_session,
                Some("/home/op/.local/share/claude/versions/2.1.310".to_owned()),
            ),
            (
                moss_session,
                Some("/home/op/.local/share/claude/versions/2.1.311".to_owned()),
            ),
        ]);

        let view = superseded_providers(&state, Some(&release), None, None, &executables).unwrap();

        assert_eq!(view[0].worker_ids, vec![petal.to_string()]);
        assert_eq!(
            serde_json::to_value(&view[0]).unwrap()["worker_names"],
            serde_json::json!({ petal.to_string(): "Petal" })
        );
    }

    const RULE: &str = "────────────────────────────────────────";

    /// A Claude screen at rest, with `above` as the last thing over its prompt.
    fn claude_at_rest(above: &str) -> TerminalSnapshot {
        snapshot(&format!(
            "● Earlier output.\r\n{above}\r\n{RULE}\r\n❯ \r\n{RULE}\r\n  ⏵⏵ auto mode on (shift+tab to cycle)"
        ))
    }

    fn turn(phase: ProviderTurnPhase) -> ProviderTurn {
        ProviderTurn {
            phase,
            ..ProviderTurn::default()
        }
    }

    fn read(
        snapshot: &TerminalSnapshot,
        turn: Option<&ProviderTurn>,
        quiet_for: i64,
    ) -> ProviderSignals {
        observed_signals(
            ProviderKind::ClaudeCode,
            snapshot,
            turn,
            Some(1_000),
            1_000 + quiet_for,
        )
    }

    /// The precondition every case below leans on: these screens read as
    /// Resting on their own. Without it a case could pass because the screen
    /// said something else, and prove nothing about the hooks.
    #[test]
    fn the_test_screens_rest_on_their_own() {
        for above in [
            "● Still working through the files.",
            "  ⎿  Interrupted · What should Claude do instead?",
            "✻ Cogitated for 1s · done 10:14 PM",
            "✻ Churned for 1m 4s · done 9:02 AM · 1 shell still running",
        ] {
            assert_eq!(
                classify_observed_activity(ProviderKind::ClaudeCode, &claude_at_rest(above)),
                ProviderActivity::Resting,
                "{above}"
            );
        }
    }

    /// THE MISREAD THE HOOKS EXIST FOR (ADR 0123). A turn Claude has opened
    /// and not closed is working, even on a screen that looks idle: the screen
    /// reader has read working workers as Resting before (2b631fba, cd9abd1c).
    #[test]
    fn an_open_turn_is_working_on_a_screen_that_looks_idle() {
        let screen = claude_at_rest("● Still working through the files.");
        let working = turn(ProviderTurnPhase::Working);
        assert_eq!(
            read(&screen, Some(&working), 5).activity,
            ProviderActivity::Active
        );
        assert_eq!(read(&screen, None, 5).activity, ProviderActivity::Resting);
    }

    /// Esc and Ctrl+C fire no hook, measured on 2.1.310. Claude prints its
    /// interrupt line over the prompt instead, and that ends the turn.
    #[test]
    fn an_interrupted_turn_rests_at_once() {
        let screen = claude_at_rest("  ⎿  Interrupted · What should Claude do instead?");
        let working = turn(ProviderTurnPhase::Working);
        assert_eq!(
            read(&screen, Some(&working), 1).activity,
            ProviderActivity::Resting
        );
    }

    /// A Stop that never arrived must not pin a worker busy forever. Claude's
    /// own end-of-turn line over the prompt says the turn finished.
    #[test]
    fn a_finished_turn_whose_stop_was_lost_rests_at_once() {
        let working = turn(ProviderTurnPhase::Working);
        for above in [
            "✻ Cogitated for 1s · done 10:14 PM",
            "✻ Churned for 1m 4s · done 9:02 AM · 1 shell still running",
        ] {
            assert_eq!(
                read(&claude_at_rest(above), Some(&working), 1).activity,
                ProviderActivity::Resting,
                "{above}"
            );
        }
    }

    /// The working spinner carries the same glyph and can say "thought for".
    #[test]
    fn the_working_spinner_is_not_an_end_of_turn_line() {
        let working = turn(ProviderTurnPhase::Working);
        for above in [
            "✻ Simmering… (4s · ↓ 339 tokens · thought for 1s)",
            "✻ Thought for 3s",
        ] {
            assert!(!turn_ended_on_screen(&claude_at_rest(above)), "{above}");
        }
        // And a finished line above a newly echoed prompt belongs to the turn
        // before: the one now open is working.
        let next = claude_at_rest("✻ Baked for 3s · done 10:14 PM\r\n❯ Next task, please.");
        assert!(!turn_ended_on_screen(&next));
        assert_eq!(
            read(&next, Some(&working), 1).activity,
            ProviderActivity::Active
        );
    }

    /// The last bound, for a turn that ended with neither a hook nor the line:
    /// a working Claude redraws every second, so a quiet minute is not work.
    #[test]
    fn an_open_turn_on_a_quiet_resting_screen_rests_after_a_minute() {
        let screen = claude_at_rest("● Still working through the files.");
        let working = turn(ProviderTurnPhase::Working);
        assert_eq!(
            read(&screen, Some(&working), QUIET_TURN_SECONDS - 1).activity,
            ProviderActivity::Active
        );
        assert_eq!(
            read(&screen, Some(&working), QUIET_TURN_SECONDS).activity,
            ProviderActivity::Resting
        );
        // Quiet on a screen that is not resting proves nothing.
        let busy = snapshot("✻ Brewing… (12s · esc to interrupt)\r\n");
        assert_eq!(
            read(&busy, Some(&working), QUIET_TURN_SECONDS * 10).activity,
            ProviderActivity::Active
        );
    }

    #[test]
    fn a_question_the_hooks_report_waits_on_the_operator_unless_the_screen_shows_work() {
        let mut asking = turn(ProviderTurnPhase::Working);
        asking.waiting = Some(ProviderTurnWait::Question);
        let unknown = snapshot("something this build cannot read\r\n");
        assert_eq!(
            read(&unknown, Some(&asking), 1).activity,
            ProviderActivity::AwaitingOperator
        );
        let busy = snapshot("✻ Brewing… (12s · esc to interrupt)\r\n");
        assert_eq!(
            read(&busy, Some(&asking), 1).activity,
            ProviderActivity::Active
        );
        // Esc on the question is an interrupt like any other.
        let interrupted = claude_at_rest("  ⎿  Interrupted · What should Claude do instead?");
        assert_eq!(
            read(&interrupted, Some(&asking), 1).activity,
            ProviderActivity::Resting
        );
    }

    /// ADR 0206: a permission wait Claude reported carries its tool, and only
    /// while the worker reads as waiting on it.
    #[test]
    fn a_permission_wait_names_its_tool_only_while_the_worker_waits_on_it() {
        let mut asking = turn(ProviderTurnPhase::Working);
        asking.waiting = Some(ProviderTurnWait::Permission);
        asking.permission_tool = Some("Artifact".into());
        asking.permission_no_at = Some(1_797_001_800);
        let unknown = snapshot("something this build cannot read\r\n");
        let seen = read(&unknown, Some(&asking), 1);
        assert_eq!(seen.activity, ProviderActivity::AwaitingOperator);
        assert_eq!(
            seen.permission_prompt,
            Some(PermissionPromptSeen {
                tool: Some("Artifact".into()),
                no_at: Some(1_797_001_800),
                menu: None,
            })
        );
        let busy = snapshot("✻ Brewing… (12s · esc to interrupt)\r\n");
        assert_eq!(read(&busy, Some(&asking), 1).permission_prompt, None);

        asking.waiting = Some(ProviderTurnWait::Question);
        assert_eq!(
            read(&unknown, Some(&asking), 1).permission_prompt,
            None,
            "a question is not a permission dialog"
        );
        asking.waiting = Some(ProviderTurnWait::Permission);
        asking.permission_tool = None;
        asking.permission_no_at = None;
        assert_eq!(
            read(&unknown, Some(&asking), 1).permission_prompt,
            Some(PermissionPromptSeen {
                tool: None,
                no_at: None,
                menu: None,
            }),
            "an engine that predates the hook still reports the wait"
        );
    }

    /// ADR 0206: a worker whose session this look could not read keeps its
    /// row; one seen not waiting, or with no live session, loses it.
    #[test]
    fn a_look_clears_only_the_workers_it_saw() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = |name: &str, position| {
            let mut profile = store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    "/workspace/w",
                    false,
                    position,
                )
                .unwrap();
            profile.active_session_id = Some(WorkerSessionId::new());
            profile
        };
        let (waiting, settled, unread, gone) = (
            worker("A", 1),
            worker("B", 2),
            worker("C", 3),
            worker("D", 4),
        );
        let session = |profile: &WorkerProfile| profile.active_session_id.unwrap();
        let live = [&waiting, &settled, &unread]
            .into_iter()
            .map(session)
            .collect::<HashSet<_>>();
        let quiet = ProviderSignals::from_screen(
            ProviderActivity::Resting,
            swarm_terminal::BackgroundWork::default(),
        );
        let mut asking = quiet.clone();
        asking.activity = ProviderActivity::AwaitingOperator;
        asking.permission_prompt = Some(PermissionPromptSeen {
            tool: Some("Bash".into()),
            no_at: Some(1_797_001_800),
            menu: None,
        });
        let observed = HashMap::from([(session(&waiting), asking), (session(&settled), quiet)]);
        let profiles = [waiting.clone(), settled.clone(), unread, gone.clone()];

        let (rows, cleared) = permission_prompt_rows(&profiles, &live, &observed, |_, _| true);

        assert_eq!(
            rows,
            vec![swarm_persistence::SeenPrompt {
                worker_id: waiting.id,
                tool: Some("Bash".to_owned()),
                no_at: Some(1_797_001_800),
            }]
        );
        assert_eq!(cleared, vec![settled.id, gone.id]);
    }

    /// A live one-question menu in the worker's own words offering `labels`,
    /// as a worker asks an approval card again in its terminal (ADR 0307).
    fn menu_offering(labels: &[&str]) -> swarm_terminal::ClaudeMenu {
        use std::fmt::Write as _;

        let mut rows = String::new();
        for (index, label) in labels.iter().enumerate() {
            let cursor = if index == 0 { "❯ " } else { "  " };
            let _ = write!(
                rows,
                "{cursor}{}. {label}\r\n     Worded in the terminal only.\r\n",
                index + 1
            );
        }
        let screen = format!(
            "● Fictional work.\r\n\r\n──────────\r\n ☐ Send \r\n│ May I send the fictional parcel?\r\n\
             {rows}  {}. Type something.\r\n──────────\r\n  {}. Chat about this\r\n\r\n\
             Enter to select · ↑/↓ to navigate · Esc to cancel",
            labels.len() + 1,
            labels.len() + 2,
        );
        swarm_terminal::ClaudeMenu::read(&snapshot(&screen)).unwrap()
    }

    /// ADR 0307: a dialog that is the question of one of the worker's own
    /// pending cards is not a second item in Needs you. Another worker's card,
    /// other buttons, or a card already answered leave the banner as it was.
    #[test]
    fn a_dialog_that_is_the_workers_own_pending_cards_question_is_not_a_second_banner() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let create = |name: &str, position| {
            store
                .create_worker(
                    name,
                    ProviderKind::ClaudeCode,
                    "/workspace/w",
                    false,
                    position,
                )
                .unwrap()
                .id
        };
        let (asker, other) = (create("A", 1), create("B", 2));
        let buttons = vec![
            "Yes: send the fictional parcel".to_owned(),
            "Not now".to_owned(),
        ];
        let card = |by| {
            store
                .create_decision_request(&swarm_persistence::NewDecisionRequest {
                    requesting_worker_id: by,
                    task_id: None,
                    kind: swarm_domain::DecisionRequestKind::Approval,
                    urgency: swarm_domain::DecisionUrgency::Normal,
                    title: "Step 4 of 5: send the fictional parcel",
                    summary: "One send.",
                    reason: "The step needs it.",
                    risk: "",
                    evidence: "",
                    suggested_action: "",
                    allowed_actions: &buttons,
                    operator_actions: &[],
                    questions: &[],
                    deadline: None,
                    requested_command: None,
                    requested_script: None,
                })
                .unwrap()
                .id
        };
        let parcel = menu_offering(&["Yes: send the fictional parcel", "Not now"]);

        assert!(!is_own_cards_question(&store, asker, &parcel), "no card");
        card(other);
        assert!(
            !is_own_cards_question(&store, asker, &parcel),
            "another worker's card"
        );
        let own = card(asker);
        assert!(is_own_cards_question(&store, asker, &parcel));
        let later = menu_offering(&["Yes: send the fictional parcel", "Not now", "Later"]);
        assert!(!is_own_cards_question(&store, asker, &later));
        store
            .resolve_decision_request(own, "Not now", "", "inbox")
            .unwrap();
        assert!(
            !is_own_cards_question(&store, asker, &parcel),
            "answered, the dialog is the worker's own again"
        );
    }

    /// The look leaves a card's own question out of the banner rows and keeps
    /// every other dialog.
    #[test]
    fn a_look_shows_no_banner_for_a_cards_own_question() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let mut profile = store
            .create_worker("A", ProviderKind::ClaudeCode, "/workspace/w", false, 1)
            .unwrap();
        let session = WorkerSessionId::new();
        profile.active_session_id = Some(session);
        let mut asking = ProviderSignals::from_screen(
            ProviderActivity::AwaitingOperator,
            swarm_terminal::BackgroundWork::default(),
        );
        asking.permission_prompt = Some(PermissionPromptSeen {
            tool: Some("AskUserQuestion".into()),
            no_at: None,
            menu: Some(menu_offering(&["Yes", "Not now"])),
        });
        let live = HashSet::from([session]);
        let observed = HashMap::from([(session, asking)]);
        let profiles = [profile.clone()];

        let (rows, cleared) = permission_prompt_rows(&profiles, &live, &observed, |_, _| true);
        assert!(rows.is_empty());
        assert_eq!(cleared, vec![profile.id]);

        let (rows, cleared) = permission_prompt_rows(&profiles, &live, &observed, |_, _| false);
        assert_eq!(rows.len(), 1);
        assert!(cleared.is_empty());
    }

    /// An ended turn adds nothing to the screen: a queued message starts its
    /// turn with no `UserPromptSubmit`, and `/compact` is not a turn at all.
    #[test]
    fn an_ended_turn_leaves_the_screen_in_charge() {
        let ended = turn(ProviderTurnPhase::Ended);
        let busy = snapshot("✻ Brewing… (12s · esc to interrupt)\r\n");
        assert_eq!(
            read(&busy, Some(&ended), 1).activity,
            ProviderActivity::Active
        );
        let unknown = snapshot("something this build cannot read\r\n");
        assert_eq!(
            read(&unknown, Some(&ended), 1).activity,
            ProviderActivity::Unknown
        );
        let resting = claude_at_rest("● Done.");
        assert_eq!(
            read(&resting, Some(&ended), 1).activity,
            ProviderActivity::Resting
        );
    }

    #[test]
    fn a_failed_turn_is_reported_and_a_usage_limit_claude_will_not_resume_waits_on_someone() {
        let mut failed = turn(ProviderTurnPhase::Failed);
        failed.failure = Some(swarm_terminal::ProviderTurnFailure::RateLimit);
        let resting = claude_at_rest("● API Error: Rate limit reached");
        let seen = read(&resting, Some(&failed), 1);
        assert_eq!(seen.activity, ProviderActivity::Resting);
        assert_eq!(
            seen.turn_failure,
            Some(swarm_terminal::ProviderTurnFailure::RateLimit)
        );
        failed.waiting = Some(ProviderTurnWait::UsageLimit);
        assert_eq!(
            read(&resting, Some(&failed), 1).activity,
            ProviderActivity::AwaitingOperator
        );
        // A failure from an earlier turn is not reported once a turn ends well.
        let mut ended = turn(ProviderTurnPhase::Ended);
        ended.failure = Some(swarm_terminal::ProviderTurnFailure::RateLimit);
        assert_eq!(read(&resting, Some(&ended), 1).turn_failure, None);
    }

    /// The operator's reminder, 2026-10-23: a worker with shells running reads
    /// "Buzzing · N shells". Claude's own list counts them once the turn ends;
    /// any other turn falls back to the footer.
    #[test]
    fn shells_come_from_claude_s_list_after_a_finished_turn_and_from_the_screen_otherwise() {
        let footer = claude_at_rest("● Started the build.\r\n  2 shells still running");
        let mut ended = turn(ProviderTurnPhase::Ended);
        ended.background = Some(swarm_terminal::ProviderTurnBackground {
            shells: 3,
            others: 1,
            ..swarm_terminal::ProviderTurnBackground::default()
        });
        let seen = read(&footer, Some(&ended), 1);
        assert_eq!(seen.background_work.shells, 3);
        assert_eq!(seen.background_work.others, 1);
        // A finished turn that left nothing running says so, footer or not.
        ended.background = Some(swarm_terminal::ProviderTurnBackground::default());
        assert!(!read(&footer, Some(&ended), 1).background_work.is_running());
        for phase in [ProviderTurnPhase::Working, ProviderTurnPhase::Failed] {
            let mut other = turn(phase);
            other.background = Some(swarm_terminal::ProviderTurnBackground::default());
            assert_eq!(
                read(&footer, Some(&other), 1).background_work.shells,
                2,
                "{phase:?}"
            );
        }
        // No list (Claude could not reach its registry): the footer.
        ended.background = None;
        assert_eq!(read(&footer, Some(&ended), 1).background_work.shells, 2);
    }

    #[test]
    fn a_turn_report_is_ignored_for_providers_that_do_not_send_one() {
        let working = turn(ProviderTurnPhase::Working);
        let screen = snapshot("› \r\n  gpt-5.6 medium · ~/projects");
        let alone = classify_observed_activity(ProviderKind::Codex, &screen);
        assert_eq!(
            observed_signals(ProviderKind::Codex, &screen, Some(&working), None, 0).activity,
            alone
        );
    }

    /// The premise behind the stale-work false positives, measured rather than
    /// inferred.
    ///
    /// Queen flagged three workers as stale while each was waiting on a build
    /// or a measurement it had started, and reasoned that they must be
    /// classifying as Resting. They could equally have been Unknown, or absent
    /// from the activity map — which would have made the screen classifier a
    /// red herring and the real defect somewhere else entirely. This pins it:
    /// the screen a waiting worker actually shows classifies as Resting, and
    /// the background signal beside it is true at the same moment.
    #[test]
    fn a_prompt_resting_beside_a_running_build_reports_both_resting_and_background_work() {
        let snapshot = snapshot(
            "● Re-triggered Build Android AAB and I am watching the run.\r\n\r\n❯ \r\n  ? for shortcuts                              2 shells still running",
        );

        assert_eq!(
            classify_observed_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Resting,
            "the turn HAS ended, so Resting is correct -- this is the premise the stale flag then misreads"
        );
        assert!(
            swarm_terminal::background_work(ProviderKind::ClaudeCode, &snapshot).is_running(),
            "and the signal that tells this apart from an idle worker is true at the same instant"
        );
    }

    /// The counter-case, without which the one above proves only that the
    /// marker matches a string.
    #[test]
    fn a_prompt_resting_with_nothing_running_reports_no_background_work() {
        let snapshot = snapshot("● Done.\r\n\r\n❯ \r\n  ? for shortcuts");

        assert_eq!(
            classify_observed_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Resting
        );
        assert!(
            !swarm_terminal::background_work(ProviderKind::ClaudeCode, &snapshot).is_running(),
            "a genuinely idle worker must still read as having nothing running, or the stale flag goes blind"
        );
    }

    #[test]
    fn claude_slash_palette_remains_resting_when_suggestions_hide_the_prompt() {
        let suggestions = (0..18)
            .map(|index| format!("/command-{index}  Description {index}"))
            .collect::<Vec<_>>()
            .join("\r\n");
        let snapshot = snapshot(&format!("✻ Worked for 18s\r\n\r\n❯ /\r\n{suggestions}"));

        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Unknown,
            "the base classifier stays conservative once the prompt leaves its recent window"
        );
        assert_eq!(
            classify_observed_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Resting
        );
    }

    #[test]
    fn typed_provider_input_is_not_an_idle_delivery_target() {
        assert!(has_open_provider_input(
            ProviderKind::ClaudeCode,
            &snapshot("❯ [Swarm decision 01ab23cd resolved]\r\nauto mode on"),
        ));
        assert!(!has_open_provider_input(
            ProviderKind::ClaudeCode,
            &snapshot("✻ Finished\r\n❯ \r\nauto mode on"),
        ));
    }

    #[test]
    fn historical_commands_do_not_turn_unknown_output_into_resting() {
        let output = (0..12)
            .map(|index| format!("provider output changed {index}"))
            .collect::<Vec<_>>()
            .join("\r\n");
        let snapshot = snapshot(&format!("❯ /status\r\n/one historical path\r\n{output}"));

        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Unknown
        );
        assert_eq!(
            classify_observed_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Unknown
        );
    }

    /// The 2026-08-23 wedge, reproduced from Queen's actual screen.
    ///
    /// Her composer was empty. Two lines above it sat `❯ /login`, a command she
    /// had already run, with its answer underneath. Swarm read the transcript
    /// as unsent input and refused every delivery for three and a half hours —
    /// 466 refusals, a review queued 24 hours, and a board with nothing active
    /// on it.
    #[test]
    fn a_submitted_command_in_the_transcript_is_not_unsent_input() {
        let snapshot = snapshot(concat!(
            "● Remote Control disconnected — run /remote-control to start a session\r\n",
            "❯ /login\r\n",
            " ⎿ Login successful\r\n",
            "────────────────────────────\r\n",
            "❯\r\n",
            "────────────────────────────\r\n",
            "⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
        ));

        assert_eq!(
            classify_observed_activity(ProviderKind::ClaudeCode, &snapshot),
            ProviderActivity::Resting
        );
        assert!(
            !has_open_provider_input(ProviderKind::ClaudeCode, &snapshot),
            "the empty composer is the lowest prompt marker; the one above it is history"
        );
    }

    /// The protection this rule exists for still has to hold: text the operator
    /// typed and did not send must block a write, because a later Enter would
    /// submit theirs and Swarm's as one instruction.
    #[test]
    fn text_left_in_the_composer_still_blocks_a_delivery() {
        let snapshot = snapshot(concat!(
            "❯ /login\r\n",
            " ⎿ Login successful\r\n",
            "────────────────────────────\r\n",
            "❯ /rc\r\n",
            "────────────────────────────\r\n",
            "⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
        ));

        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &snapshot));
    }

    /// The screen the operator photographed: Claude had drawn a suggested
    /// command into an empty composer in grey, and Swarm read it as unsent
    /// input. Every delivery to that worker was refused for as long as the
    /// suggestion was on screen, which on Queen meant the whole Hive stopped.
    ///
    /// Nobody typed it. It vanishes on the next keypress.
    #[test]
    fn a_greyed_out_suggestion_is_not_something_the_operator_typed() {
        // SGR 2 is dim; SGR 22 restores it.
        let dim = snapshot("\x1b[2m\u{276f} push the architecture doc fix\x1b[22m");
        assert!(!has_open_provider_input(ProviderKind::ClaudeCode, &dim));

        // The same suggestion drawn in a grey from the 256-colour ramp.
        let grey = snapshot("\u{276f} \x1b[38;5;244mpush the architecture doc fix\x1b[39m");
        assert!(!has_open_provider_input(ProviderKind::ClaudeCode, &grey));
    }

    /// The protection has to survive the fix. Text the operator actually typed
    /// is drawn in the ordinary foreground, and Swarm must still refuse to
    /// append to it — a later Enter would submit theirs and Swarm's as one.
    #[test]
    fn text_the_operator_typed_still_blocks_a_delivery() {
        let typed = snapshot("\u{276f} push the architecture doc fix");
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &typed));

        // Half-typed over a suggestion still counts: any ordinary cell wins.
        let mixed = snapshot("\u{276f} push\x1b[38;5;244m the architecture doc fix\x1b[39m");
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &mixed));
    }

    #[test]
    fn multiline_composer_input_is_not_an_empty_delivery_target() {
        let draft = snapshot(
            "● Done.\r\n\x1b[38;5;244m────────────────────\x1b[39m\r\n❯ \r\n  private second line\r\n\x1b[38;5;244m────────────────────\x1b[39m\r\n⏵⏵ auto mode on",
        );
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &draft));
    }

    #[test]
    fn multiline_suggestions_and_bright_footer_do_not_hold_an_empty_composer() {
        let suggestion = snapshot(
            "● Done.\r\n❯ \x1b[2mstart the work\r\n  suggested second line\x1b[22m\r\n\x1b[38;5;244m────────────────────\x1b[39m\r\n⏵⏵ auto mode on",
        );
        assert!(!has_open_provider_input(
            ProviderKind::ClaudeCode,
            &suggestion
        ));
        let mixed = snapshot(
            "● Done.\r\n❯ \x1b[2msuggested first row\x1b[22m\r\n  actual typed second row\r\n\x1b[38;5;244m────────────────────\x1b[39m\r\n⏵⏵ auto mode on",
        );
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &mixed));
    }

    #[test]
    fn wrapped_input_without_a_box_is_checked_past_the_prompt_row() {
        let draft = snapshot(&format!(
            "❯ {}private wrapped input\r\n? for shortcuts",
            " ".repeat(99)
        ));
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &draft));
    }

    #[test]
    fn a_typed_rule_inside_the_composer_is_not_its_footer() {
        let draft = snapshot(
            "❯ \r\n────────────────────\r\n  private text below typed rule\r\n\x1b[38;5;244m────────────────────\x1b[39m\r\nfooter",
        );
        assert!(has_open_provider_input(ProviderKind::ClaudeCode, &draft));
    }

    #[test]
    fn an_empty_composer_is_still_empty() {
        let empty = snapshot("\u{276f}\r\n\u{23f5}\u{23f5} auto mode on");
        assert!(!has_open_provider_input(ProviderKind::ClaudeCode, &empty));
    }

    /// ADR 0139: a reused screen reading answers exactly as a fresh read of
    /// the same screen would, whatever the turn report says now.
    #[test]
    fn a_reused_screen_reading_answers_as_a_fresh_read_would() {
        let mut failed = turn(ProviderTurnPhase::Failed);
        failed.failure = Some(swarm_terminal::ProviderTurnFailure::RateLimit);
        failed.waiting = Some(ProviderTurnWait::UsageLimit);
        let mut asking = turn(ProviderTurnPhase::Working);
        asking.waiting = Some(ProviderTurnWait::Question);
        let mut ended = turn(ProviderTurnPhase::Ended);
        ended.background = Some(swarm_terminal::ProviderTurnBackground {
            shells: 3,
            ..swarm_terminal::ProviderTurnBackground::default()
        });
        let turns = [
            None,
            Some(turn(ProviderTurnPhase::Working)),
            Some(asking),
            Some(ended),
            Some(failed),
        ];
        let screens = [
            snapshot("✻ Brewing… (12s · esc to interrupt)\r\n"),
            snapshot("something this build cannot read\r\n"),
            claude_at_rest("● Done."),
            claude_at_rest("✻ Baked for 3s · done 10:14 PM"),
            claude_at_rest("  ⎿  Interrupted · What should Claude do instead?"),
            claude_at_rest("● Started the build.\r\n  2 shells still running"),
            snapshot(
                "✻ Worked for 18s\r\n\r\n❯ /\r\n/compact  Clear history\r\n/config  Open config",
            ),
            snapshot("› \r\n  gpt-5.6 medium · ~/projects"),
        ];
        for provider in [ProviderKind::ClaudeCode, ProviderKind::Codex] {
            for screen in &screens {
                let reading = ScreenReading::read(provider, screen);
                for turn in &turns {
                    for quiet_for in [1, QUIET_TURN_SECONDS] {
                        let now = 1_000 + quiet_for;
                        assert_eq!(
                            reading.signals(turn.as_ref(), Some(1_000), now),
                            observed_signals(provider, screen, turn.as_ref(), Some(1_000), now),
                            "{provider:?} {turn:?} {quiet_for}"
                        );
                    }
                }
            }
        }
    }

    /// ADR 0139: the roster reads a session's whole snapshot only when
    /// something has been drawn since its last look, against a real terminal
    /// host. A resize is a change too, and the host answers it with the
    /// snapshot itself.
    #[cfg(unix)]
    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn a_roster_look_reads_the_whole_screen_only_after_something_was_drawn() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use swarm_terminal::{
            HostClient, ProviderCommand, SessionRegistry, TerminalWriteProvenance,
        };
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(64 * 1024, 256), 1, [workspace.clone()])
                .unwrap(),
        );
        // A resting Claude prompt. Each line typed draws a working spinner.
        let session_id = registry
            .spawn(
                &ProviderCommand {
                    executable: "/bin/sh".into(),
                    arguments: vec![
                        "-c".into(),
                        "printf '❯ \\nauto mode on\\n'; while IFS= read -r line; do printf '✻ Brewing… (12s · esc to interrupt)\\n'; done".into(),
                    ],
                    working_directory: workspace.clone(),
                },
                TerminalSize::new(24, 100),
            )
            .unwrap()
            .id();
        let host_socket = workspace.join("host.sock");
        let server = tokio::spawn(
            swarm_terminal_host::HostServer::bind(&host_socket, registry)
                .unwrap()
                .run(),
        );
        let host = HostClient::new(host_socket);
        let screen_shows = |text: &'static str| {
            let host = host.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    loop {
                        if let Ok(HostResponse::Output {
                            resume: swarm_terminal::Resume::Snapshot { snapshot },
                            ..
                        }) = host
                            .request(&HostRequest::Read {
                                session_id,
                                after_sequence: None,
                            })
                            .await
                            && swarm_terminal::snapshot_plain_text(
                                &snapshot.bytes,
                                snapshot.rows,
                                snapshot.columns,
                            )
                            .contains(text)
                        {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
            }
        };
        screen_shows("auto mode on").await;

        // Counts the roster's reads on their way to the host.
        let proxy_socket = workspace.join("roster.sock");
        let listener = tokio::net::UnixListener::bind(&proxy_socket).unwrap();
        let looks = Arc::new(AtomicUsize::new(0));
        let whole_reads = Arc::new(AtomicUsize::new(0));
        let proxy = {
            let host = host.clone();
            let looks = looks.clone();
            let whole_reads = whole_reads.clone();
            tokio::spawn(async move {
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut line = Vec::new();
                    reader.read_until(b'\n', &mut line).await.unwrap();
                    let request: HostRequest = serde_json::from_slice(&line).unwrap();
                    if let HostRequest::Read { after_sequence, .. } = &request {
                        looks.fetch_add(1, Ordering::SeqCst);
                        if after_sequence.is_none() {
                            whole_reads.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    let mut response =
                        serde_json::to_vec(&host.request(&request).await.unwrap()).unwrap();
                    response.push(b'\n');
                    reader.get_mut().write_all(&response).await.unwrap();
                }
            })
        };
        let counts = || {
            (
                looks.load(Ordering::SeqCst),
                whole_reads.load(Ordering::SeqCst),
            )
        };

        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                &workspace.to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        store.bind_worker_session(worker.id, session_id).unwrap();
        let profiles = store.list_worker_profiles().unwrap();
        let state = AppState::new(JournalLimits::new(64 * 1024, 64))
            .with_task_store(store)
            .with_terminal_host(
                HostClient::new(proxy_socket),
                "fictional-roster-look-token-0001",
            );
        let live = HashSet::from([session_id]);

        let first = refresh(&state, &profiles, &live).await;
        assert_eq!(first[&session_id].activity, ProviderActivity::Resting);
        assert_eq!(counts(), (1, 1), "a first look reads the whole screen");

        let again = refresh(&state, &profiles, &live).await;
        assert_eq!(again, first);
        assert_eq!(counts(), (2, 1), "nothing drawn since: no snapshot");

        host.request(&HostRequest::Write {
            session_id,
            bytes: b"go\r".to_vec(),
            provenance: TerminalWriteProvenance::coordination(),
        })
        .await
        .unwrap();
        screen_shows("Brewing").await;
        let busy = refresh(&state, &profiles, &live).await;
        assert_eq!(busy[&session_id].activity, ProviderActivity::Active);
        assert_eq!(
            counts(),
            (4, 2),
            "something drawn: one look finds it, then one whole read"
        );

        assert!(matches!(
            host.request(&HostRequest::Resize {
                session_id,
                size: TerminalSize::new(30, 120),
            })
            .await
            .unwrap(),
            HostResponse::Acknowledged
        ));
        let resized = refresh(&state, &profiles, &live).await;
        assert_eq!(resized[&session_id].activity, ProviderActivity::Active);
        assert_eq!(counts(), (5, 2), "a resize is answered with the snapshot");

        assert!(refresh(&state, &profiles, &HashSet::new()).await.is_empty());
        assert!(
            state.provider_screens.lock().await.is_empty(),
            "a session that is not live keeps no reading"
        );
        refresh(&state, &profiles, &live).await;
        assert_eq!(counts(), (6, 3), "and its next look reads it whole");

        proxy.abort();
        server.abort();
    }

    /// ADR 0142: a worker starting or finishing a turn is a worker change.
    /// Recorded as a runtime change, it made every open page reload settings,
    /// engine capabilities and the whole snapshot on each turn.
    #[tokio::test]
    async fn an_activity_change_is_a_worker_change_not_a_runtime_change() {
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let state = AppState::default().with_task_store(store.clone());
        let session = WorkerSessionId::new();
        state.provider_activity.write().await.insert(
            session,
            ProviderSignals::from_screen(
                ProviderActivity::Active,
                swarm_terminal::BackgroundWork::default(),
            ),
        );
        let cursor = store.list_control_room_events(0).unwrap().next_cursor;

        // The session is no longer live: its activity leaves the roster.
        assert!(refresh(&state, &[], &HashSet::new()).await.is_empty());

        let kinds = store
            .list_control_room_events(cursor)
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, [ControlRoomEventKind::WorkersChanged]);

        let cursor = store.list_control_room_events(0).unwrap().next_cursor;
        refresh(&state, &[], &HashSet::new()).await;
        assert!(
            store
                .list_control_room_events(cursor)
                .unwrap()
                .events
                .is_empty(),
            "nothing changed, nothing recorded"
        );
    }

    /// A Claude screen in the middle of a compaction, as Claude Code 2.1.337
    /// drew it: the working line, a tip, then the input box and its footer.
    fn compacting(composer: &str, footer: &str) -> TerminalSnapshot {
        snapshot(&format!(
            "❯ /compact\r\n✶ Compacting conversation… (3s · ↓ 293 tokens)\r\n  ⎿  Tip: Use /permissions to pre-approve tools\r\n{RULE}\r\n❯ {composer}\r\n{RULE}\r\n  {footer}"
        ))
    }

    /// Measured on a throwaway Claude: once a delivery sits in the box the
    /// footer reads "paste again to expand", the interrupt hint is gone, and
    /// the compaction read as a resting prompt. `/compact` opens no turn, so
    /// the turn report says the last turn ended and adds nothing.
    #[test]
    fn a_compaction_is_work_whatever_its_footer_says() {
        let with_a_delivery = compacting(
            "[Swarm delivery run-7] [Pasted text #2 +7 lines]",
            "paste again to expand",
        );
        // What the engine alone reads. If it learns the line, the check here
        // has nothing left to add and goes.
        assert_eq!(
            classify_provider_activity(ProviderKind::ClaudeCode, &with_a_delivery),
            ProviderActivity::Resting
        );
        for screen in [
            with_a_delivery,
            compacting("", "? for shortcuts"),
            compacting(
                "",
                "⏵⏵ auto mode on (shift+tab to cycle) · esc to interrupt",
            ),
        ] {
            assert_eq!(
                classify_observed_activity(ProviderKind::ClaudeCode, &screen),
                ProviderActivity::Active
            );
            assert_eq!(
                read(&screen, Some(&turn(ProviderTurnPhase::Ended)), 0).activity,
                ProviderActivity::Active
            );
        }
    }

    /// Only the live working line is work. A finished compaction clears it, a
    /// finished turn leaves a past tense, and a line merely shaped like it, in
    /// a reply or without an elapsed time, is not Claude's own.
    #[test]
    fn what_only_resembles_the_working_line_is_not_work() {
        for above in [
            "❯ /compact\r\n  ⎿  Compacted (ctrl+o to see full summary)",
            "✻ Crunched for 4s · done 1:27 PM",
            "  ✶ Compacting conversation… (3s · ↓ 293 tokens)",
            "* Reading the notes… (see above)",
            "✶ Compacting conversation, again… (3s)",
        ] {
            assert_eq!(
                classify_observed_activity(ProviderKind::ClaudeCode, &claude_at_rest(above)),
                ProviderActivity::Resting,
                "{above}"
            );
        }
        assert_ne!(
            classify_observed_activity(ProviderKind::Codex, &compacting("", "? for shortcuts")),
            ProviderActivity::Active,
            "Claude's line, read only for Claude"
        );
    }
}
