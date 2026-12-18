//! Compacts Queen's context at the end of a run once it passes 300k tokens
//! (ADR 0208).
//!
//! Claude compacts by itself only near the end of its window, and then in the
//! middle of whatever turn reaches it. Queen works in runs, and the end of one
//! is the moment nothing of hers is in flight. Swarm reads her context size
//! from her own conversation file, types `/compact` once after a run that left
//! it above the threshold, and keeps Claude's own account of the result with
//! the run in her history.
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use serde::Deserialize;
use swarm_domain::{ProviderKind, WorkerSessionId, claude_project_directory};
use swarm_persistence::LatestQueenRun;
use swarm_terminal::ProviderActivity;

use crate::{
    AppState,
    coordination_delivery::{
        BusyPolicy, Cadence, CoordinationMessage, TerminalSubmission, submit_coordination_message,
    },
    provider_activity::ProviderSignals,
    task_store,
};

/// Above this, a run's end compacts her context.
pub(super) const COMPACT_ABOVE_TOKENS: u64 = 300_000;

/// A run's end is the moment. One that finished longer ago than this has had
/// its chance: compacting later could land in the middle of a conversation
/// the operator is having with her.
const RUN_END_WINDOW_SECONDS: i64 = 3_600;

/// How long after sending Swarm looks for Claude's account of the compaction.
const RESULT_WINDOW_SECONDS: i64 = 3_600;

/// How much of the end of her conversation file is read. Her last reply and a
/// recent compaction are near the end; the file itself can be gigabytes.
const TAIL_BYTES: u64 = 8 * 1024 * 1024;

/// Where the search for a compaction's result starts when Swarm does not know
/// the file's length at the send, as after an API restart (ADR 0313). It holds
/// the record Claude writes after the marker (12.8 MiB on 2026-12-17, growing
/// by about 0.8 MiB a day) and what she wrote since.
const RESULT_SEARCH_BYTES: u64 = 64 * 1024 * 1024;

/// A line longer than this is no event Swarm reads: it is passed over without
/// being held.
const EVENT_LINE_BYTES: usize = 1024 * 1024;

/// A compaction as Claude recorded it in the conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Boundary {
    pub(super) at: i64,
    pub(super) after_tokens: u64,
    pub(super) duration_ms: u64,
}

/// What the end of her conversation file says.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ContextReading {
    /// Her context after the newest event: the last reply's prompt and output,
    /// or the size Claude reported when a compaction is newest.
    pub(super) tokens: Option<u64>,
    /// The newest compaction in the part read.
    pub(super) boundary: Option<Boundary>,
}

#[derive(Debug, Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    timestamp: Option<String>,
    message: Option<Message>,
    #[serde(rename = "compactMetadata")]
    compact: Option<CompactMetadata>,
}

#[derive(Debug, Deserialize)]
struct Message {
    usage: Option<Usage>,
}

/// Claude's field names, carried by serde; each ends in `_tokens`.
#[derive(Debug, Default, Deserialize)]
struct Usage {
    #[serde(default, rename = "input_tokens")]
    input: u64,
    #[serde(default, rename = "cache_creation_input_tokens")]
    cache_write: u64,
    #[serde(default, rename = "cache_read_input_tokens")]
    cache_read: u64,
    #[serde(default, rename = "output_tokens")]
    output: u64,
}

#[derive(Debug, Deserialize)]
struct CompactMetadata {
    #[serde(rename = "postTokens")]
    post_tokens: Option<u64>,
    #[serde(rename = "durationMs")]
    duration_ms: Option<u64>,
}

enum Event {
    Reply(u64),
    Compacted(Boundary),
}

fn event(line: &str) -> Option<Event> {
    // Most lines are neither; skip them before parsing.
    if !line.contains("\"usage\"") && !line.contains("\"compact_boundary\"") {
        return None;
    }
    let parsed: Line = serde_json::from_str(line).ok()?;
    // A subagent's turns are not her context.
    if parsed.sidechain {
        return None;
    }
    match (parsed.kind.as_deref(), parsed.subtype.as_deref()) {
        (Some("assistant"), _) => {
            let usage = parsed.message?.usage?;
            let tokens = usage
                .input
                .saturating_add(usage.cache_write)
                .saturating_add(usage.cache_read)
                .saturating_add(usage.output);
            // Claude's own notices carry an empty usage; they say nothing
            // about her context.
            (tokens > 0).then_some(Event::Reply(tokens))
        }
        (Some("system"), Some("compact_boundary")) => {
            let compact = parsed.compact?;
            let at = chrono::DateTime::parse_from_rfc3339(parsed.timestamp.as_deref()?)
                .ok()?
                .timestamp();
            Some(Event::Compacted(Boundary {
                at,
                after_tokens: compact.post_tokens?,
                duration_ms: compact.duration_ms.unwrap_or(0),
            }))
        }
        _ => None,
    }
}

/// The whole lines of a file's end, without the partial one at either side.
/// `starts_mid_line` says the first is the rest of a line cut off.
pub(super) fn whole_lines(bytes: &[u8], starts_mid_line: bool) -> &[u8] {
    let mut whole = bytes;
    if starts_mid_line {
        whole = whole
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(&[][..], |end| &whole[end + 1..]);
    }
    // A line still being written is half of one, not a short one.
    whole
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(&[][..], |end| &whole[..end])
}

/// Reads the newest events out of the last `TAIL_BYTES` of `bytes`' file.
/// `starts_mid_line` drops the first, partial line of a tail.
pub(super) fn reading(bytes: &[u8], starts_mid_line: bool) -> ContextReading {
    let mut found = ContextReading::default();
    for line in whole_lines(bytes, starts_mid_line).rsplit(|byte| *byte == b'\n') {
        let Some(event) = std::str::from_utf8(line).ok().and_then(event) else {
            continue;
        };
        match event {
            Event::Reply(tokens) => {
                found.tokens.get_or_insert(tokens);
            }
            Event::Compacted(boundary) => {
                found.tokens.get_or_insert(boundary.after_tokens);
                found.boundary = Some(boundary);
                // Everything older was before the newest compaction.
                break;
            }
        }
    }
    found
}

/// The end of a conversation file, at most `TAIL_BYTES` of it.
pub(super) struct Tail {
    pub(super) bytes: Vec<u8>,
    /// The file is longer, so the first line is the rest of one cut off.
    pub(super) starts_mid_line: bool,
    length: u64,
    modified: Option<SystemTime>,
}

pub(super) fn tail(path: &Path) -> std::io::Result<Tail> {
    let mut file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    let length = metadata.len();
    let start = length.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    Ok(Tail {
        bytes,
        starts_mid_line: start > 0,
        length,
        modified: metadata.modified().ok(),
    })
}

/// The first compaction Claude wrote at or after `since`, in the whole lines
/// of `path` from byte `from` on, and where the next search goes on from: the
/// line still being written, or the line after the compaction (ADR 0313).
///
/// Claude follows each compaction marker with one record of the session's
/// data flow, 12.8 MiB on 2026-12-17. The end of the file `tail` reads began
/// inside it, so no result was recorded from 2026-12-11 on. The marker comes
/// before that record, so this reads forward from where the file ended at the
/// send, and passes over any line too long to be an event.
fn compaction_from(path: &Path, from: u64, since: i64) -> std::io::Result<(Option<Boundary>, u64)> {
    use std::io::BufRead as _;

    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let mut position = from.min(length);
    // One byte back says whether `from` begins a line.
    let start = position.saturating_sub(1);
    file.seek(SeekFrom::Start(start))?;
    let mut reader = std::io::BufReader::new(file.take(length - start));
    let mut whole = position == 0;
    if position > 0 {
        let mut before = [0];
        reader.read_exact(&mut before)?;
        whole = before[0] == b'\n';
    }
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut taken = 0_u64;
        let mut too_long = false;
        let ended = loop {
            let available = reader.fill_buf()?;
            if available.is_empty() {
                break false;
            }
            let (part, consumed, ended) = match available.iter().position(|byte| *byte == b'\n') {
                Some(end) => (&available[..end], end + 1, true),
                None => (available, available.len(), false),
            };
            if !too_long && line.len() + part.len() <= EVENT_LINE_BYTES {
                line.extend_from_slice(part);
            } else {
                too_long = true;
                line.clear();
            }
            reader.consume(consumed);
            taken += consumed as u64;
            if ended {
                break true;
            }
        };
        if !ended {
            // Half a line: it is read again once it is whole.
            return Ok((None, position));
        }
        position += taken;
        if whole
            && !too_long
            && let Some(Event::Compacted(boundary)) =
                std::str::from_utf8(&line).ok().and_then(event)
            && boundary.at >= since
        {
            return Ok((Some(boundary), position));
        }
        whole = true;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CompactionStep {
    Wait,
    /// The step can be decided only from her conversation file.
    NeedsReading,
    Compact {
        before_tokens: u64,
    },
    /// Claude's account of the compaction Swarm sent.
    Record(Boundary),
}

/// Decides the step from what is known now. `held` is a run in flight or
/// queued for her, a steward takeover, or the operator engaged with her
/// terminal.
#[must_use]
pub(super) fn compaction_step(
    resting: bool,
    held: bool,
    latest: Option<&LatestQueenRun>,
    reading: Option<ContextReading>,
    now: i64,
) -> CompactionStep {
    let Some(latest) = latest else {
        return CompactionStep::Wait;
    };
    match latest.compaction {
        Some(sent) if sent.compacted_at.is_none() => {
            if now.saturating_sub(sent.sent_at) > RESULT_WINDOW_SECONDS {
                return CompactionStep::Wait;
            }
            let Some(reading) = reading else {
                return CompactionStep::NeedsReading;
            };
            // The first compaction after the send, whichever started it
            // (ADR 0320). Claude compacts by itself near its limit: on
            // 2026-12-17 its own came 32 ms long and 32 seconds after
            // Swarm's `/compact`, which then left no marker of its own.
            match reading.boundary {
                Some(boundary) if boundary.at >= sent.sent_at => CompactionStep::Record(boundary),
                _ => CompactionStep::Wait,
            }
        }
        // Once per run.
        Some(_) => CompactionStep::Wait,
        None => {
            // Only into an empty prompt at rest: never in the middle of a
            // turn, a run, or the operator's own conversation with her.
            if !resting || held || now.saturating_sub(latest.finished_at) > RUN_END_WINDOW_SECONDS {
                return CompactionStep::Wait;
            }
            let Some(reading) = reading else {
                return CompactionStep::NeedsReading;
            };
            match reading.tokens {
                Some(tokens) if tokens > COMPACT_ABOVE_TOKENS => CompactionStep::Compact {
                    before_tokens: tokens,
                },
                _ => CompactionStep::Wait,
            }
        }
    }
}

#[derive(Debug)]
struct Cached {
    path: PathBuf,
    length: u64,
    modified: Option<SystemTime>,
    reading: ContextReading,
}

/// Where the search for one compaction's result goes on from (ADR 0313).
#[derive(Debug)]
struct ResultSearch {
    run_id: String,
    path: PathBuf,
    from: u64,
}

/// In memory: an API restart reads the file once more.
#[derive(Debug, Default)]
pub(super) struct QueenCompactions {
    cached: Mutex<Option<Cached>>,
    result_search: Mutex<Option<ResultSearch>>,
    /// The last reason her file could not be read, so it is said once.
    problem: Mutex<Option<String>>,
    /// One pass at a time, so two passes never type it twice.
    pass: tokio::sync::Mutex<()>,
}

impl QueenCompactions {
    fn cached_reading(
        &self,
        path: &Path,
        length: u64,
        modified: Option<SystemTime>,
    ) -> Option<ContextReading> {
        let cached = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cached
            .as_ref()
            .filter(|cached| {
                cached.path == path && cached.length == length && cached.modified == modified
            })
            .map(|cached| cached.reading)
    }

    fn keep(&self, cached: Cached) {
        *self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cached);
    }

    /// Where the search for `run_id`'s compaction result goes on from in `path`.
    fn result_from(&self, run_id: &str, path: &Path) -> Option<u64> {
        self.result_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|search| search.run_id == run_id && search.path == path)
            .map(|search| search.from)
    }

    /// Before `/compact` is sent after `run_id`: its result is written after
    /// where `path` ends now.
    fn result_after_now(&self, run_id: &str, path: PathBuf) {
        if let Ok(metadata) = std::fs::metadata(&path) {
            self.keep_result_from(run_id, path, metadata.len());
        }
    }

    fn keep_result_from(&self, run_id: &str, path: PathBuf, from: u64) {
        *self
            .result_search
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ResultSearch {
            run_id: run_id.to_owned(),
            path,
            from,
        });
    }

    /// Says a problem once, until it changes or clears.
    fn report(&self, problem: Option<String>) {
        let mut last = self
            .problem
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *last == problem {
            return;
        }
        if let Some(problem) = &problem {
            tracing::warn!(problem = %problem, "Queen's context size could not be read, so her context is not compacted after runs");
        } else if last.is_some() {
            tracing::info!("Queen's context size can be read again");
        }
        *last = problem;
    }
}

/// Her conversation file, from the conversation Swarm pinned for her.
pub(super) fn conversation_file(
    projects: Option<&Path>,
    workspace: &str,
    conversation: Option<&swarm_domain::ProviderConversationId>,
) -> Result<PathBuf, String> {
    let projects = projects.ok_or("HOME is not set, so Claude's projects folder is unknown")?;
    let conversation = conversation.ok_or("no conversation is pinned for Queen")?;
    let directory = claude_project_directory(projects, workspace).ok_or_else(|| {
        format!(
            "Claude has no folder for her workspace under {}",
            projects.display()
        )
    })?;
    Ok(directory.join(format!("{conversation}.jsonl")))
}

async fn read(state: &AppState, path: PathBuf) -> Result<ContextReading, String> {
    let compactions = std::sync::Arc::clone(&state.queen_compactions);
    tokio::task::spawn_blocking(move || {
        let metadata =
            std::fs::metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let modified = metadata.modified().ok();
        if let Some(reading) = compactions.cached_reading(&path, metadata.len(), modified) {
            return Ok(reading);
        }
        let tail = tail(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let reading = reading(&tail.bytes, tail.starts_mid_line);
        compactions.keep(Cached {
            path,
            length: tail.length,
            modified: tail.modified,
            reading,
        });
        Ok(reading)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// What the step needs from her file: the result of the compaction Swarm sent
/// after the latest run, while it has none, or else her context now.
async fn reading_for(
    state: &AppState,
    latest: Option<&LatestQueenRun>,
    path: PathBuf,
) -> Result<ContextReading, String> {
    let sent = latest.and_then(|latest| {
        latest
            .compaction
            .filter(|sent| sent.compacted_at.is_none())
            .map(|sent| (latest, sent))
    });
    match sent {
        Some((latest, sent)) => search(state, &latest.run_id, path, sent.sent_at).await,
        None => read(state, path).await,
    }
}

/// Claude's account of the compaction Swarm sent after `run_id`, read on from
/// where the last search stopped (ADR 0313).
async fn search(
    state: &AppState,
    run_id: &str,
    path: PathBuf,
    since: i64,
) -> Result<ContextReading, String> {
    let compactions = std::sync::Arc::clone(&state.queen_compactions);
    let run_id = run_id.to_owned();
    tokio::task::spawn_blocking(move || {
        let failed = |error: std::io::Error| format!("{}: {error}", path.display());
        let from = match compactions.result_from(&run_id, &path) {
            Some(from) => from,
            // Not known, as after a restart: far enough back to hold the
            // record Claude writes after a marker.
            None => std::fs::metadata(&path)
                .map_err(failed)?
                .len()
                .saturating_sub(RESULT_SEARCH_BYTES),
        };
        let (boundary, next) = compaction_from(&path, from, since).map_err(failed)?;
        compactions.keep_result_from(&run_id, path, next);
        Ok(ContextReading {
            tokens: None,
            boundary,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn compact_message() -> CoordinationMessage {
    CoordinationMessage {
        // The least urgent thing Swarm types: it waits out a recent delivery.
        cadence: Cadence::Cooled,
        busy: BusyPolicy::Wait,
        bytes: b"/compact\r".to_vec(),
        marker: b"/compact".to_vec(),
    }
}

/// One pass over Queen, if she is a live Claude. Returns the step taken.
pub(super) async fn advance(
    state: &AppState,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
) -> CompactionStep {
    advance_in(
        state,
        observed,
        crate::provider_usage::claude_projects_root().as_deref(),
    )
    .await
}

/// `advance`, with Claude's projects folder given.
async fn advance_in(
    state: &AppState,
    observed: &HashMap<WorkerSessionId, ProviderSignals>,
    projects: Option<&Path>,
) -> CompactionStep {
    let _pass = state.queen_compactions.pass.lock().await;
    let (Some(client), Ok(store)) = (state.terminal_host.as_ref(), task_store(state)) else {
        return CompactionStep::Wait;
    };
    let (Ok(Some(queen)), Ok(Some(session))) =
        (store.queen_worker_id(), store.active_queen_session_id())
    else {
        return CompactionStep::Wait;
    };
    let (Ok(profile), Ok(latest)) = (store.get_worker_profile(queen), store.latest_queen_run())
    else {
        return CompactionStep::Wait;
    };
    if profile.provider != ProviderKind::ClaudeCode {
        return CompactionStep::Wait;
    }
    let now = crate::unix_timestamp();
    // A review queued for her goes first (ADR 0234): after a compaction her
    // Claude reads no input for one to four minutes, and a review sent behind
    // `/compact` waited all of it.
    let held = !matches!(store.queen_rotation_hold(now), Ok(None))
        || !matches!(store.queen_review_queued(), Ok(false))
        || profile.engagement_expires_at.is_some_and(|at| at > now);
    let pass = Pass {
        state,
        store,
        client,
        session,
        file: conversation_file(
            projects,
            &profile.workspace,
            profile.provider_conversation_id.as_ref(),
        ),
        resting: observed
            .get(&session)
            .is_some_and(|signals| signals.activity == ProviderActivity::Resting),
        held,
        now,
    };
    // ⚠️ A RESULT OUTLIVES ITS RUN (ADR 0320). A review that finishes before
    // Claude writes the result becomes the latest run, and only the latest
    // run's compaction was looked for: two of 61 results in a day were lost
    // that way. So the newest compaction still without one is looked for
    // first, whichever run it followed.
    if let Ok(Some(earlier)) = store.queen_compaction_awaiting_result()
        && latest
            .as_ref()
            .is_none_or(|latest| latest.run_id != earlier.run_id)
        && let step @ CompactionStep::Record(_) = step_for(&pass, &earlier).await
    {
        return step;
    }
    let Some(latest) = latest else {
        return CompactionStep::Wait;
    };
    step_for(&pass, &latest).await
}

/// What one pass knows about Queen.
struct Pass<'a> {
    state: &'a AppState,
    store: &'a swarm_persistence::TaskStore,
    client: &'a crate::HostClient,
    session: WorkerSessionId,
    file: Result<PathBuf, String>,
    resting: bool,
    held: bool,
    now: i64,
}

/// Decides and takes the step for `run`: its compaction's result while one
/// is looked for, or else whether to compact after it.
async fn step_for(pass: &Pass<'_>, run: &LatestQueenRun) -> CompactionStep {
    let mut step = compaction_step(pass.resting, pass.held, Some(run), None, pass.now);
    if step == CompactionStep::NeedsReading {
        let found = match &pass.file {
            Ok(path) => reading_for(pass.state, Some(run), path.clone()).await,
            Err(problem) => Err(problem.clone()),
        };
        let reading = match found {
            Ok(reading) => {
                pass.state.queen_compactions.report(None);
                reading
            }
            Err(problem) => {
                pass.state.queen_compactions.report(Some(problem));
                return CompactionStep::Wait;
            }
        };
        step = compaction_step(pass.resting, pass.held, Some(run), Some(reading), pass.now);
    }
    match step {
        CompactionStep::Wait | CompactionStep::NeedsReading => {}
        CompactionStep::Compact { before_tokens } => {
            // Claude writes its result after where her file ends now.
            if let Ok(path) = &pass.file {
                pass.state
                    .queen_compactions
                    .result_after_now(&run.run_id, path.clone());
            }
            let outcome = submit_coordination_message(
                pass.store,
                pass.client,
                pass.session,
                compact_message(),
            )
            .await;
            if matches!(outcome, Ok(TerminalSubmission::Deferred(_))) {
                // Not written. Tried again on the next pass while the run's
                // end lasts.
                return CompactionStep::Wait;
            }
            // Written, or possibly written: this run has had its compaction.
            if let Err(error) =
                pass.store
                    .record_queen_compaction_sent(&run.run_id, before_tokens, pass.now)
            {
                tracing::warn!(message = %error, "a compaction sent to Queen could not be recorded");
            }
            if matches!(outcome, Ok(TerminalSubmission::Acknowledged)) {
                tracing::info!(
                    before_tokens,
                    "asked Queen's Claude to compact her context after a run"
                );
            } else {
                tracing::warn!(outcome = ?outcome, "a compaction sent to Queen could not be confirmed as sent");
            }
        }
        CompactionStep::Record(boundary) => {
            if let Err(error) = pass.store.record_queen_compaction_result(
                &run.run_id,
                boundary.at,
                boundary.after_tokens,
                boundary.duration_ms,
            ) {
                tracing::warn!(message = %error, "Claude's account of Queen's compaction could not be recorded");
            } else {
                tracing::info!(
                    after_tokens = boundary.after_tokens,
                    duration_ms = boundary.duration_ms,
                    "Queen's context was compacted after a run"
                );
            }
        }
    }
    step
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use swarm_domain::QueenCompaction;

    use super::*;

    fn reply(tokens: u64, sidechain: bool) -> String {
        format!(
            r#"{{"type":"assistant","isSidechain":{sidechain},"timestamp":"2026-12-06T10:00:00.000Z","message":{{"model":"m","usage":{{"input_tokens":2,"cache_creation_input_tokens":1000,"cache_read_input_tokens":{},"output_tokens":500}}}}}}"#,
            tokens - 1_502
        )
    }

    fn compacted(at: &str, trigger: &str, after: u64) -> String {
        format!(
            r#"{{"type":"system","subtype":"compact_boundary","isSidechain":false,"timestamp":"{at}","content":"Conversation compacted","compactMetadata":{{"trigger":"{trigger}","preTokens":321502,"postTokens":{after},"durationMs":70000}}}}"#
        )
    }

    fn lines(lines: &[String]) -> Vec<u8> {
        let mut bytes = lines.join("\n").into_bytes();
        bytes.push(b'\n');
        bytes
    }

    const NOTICE: &str = r#"{"type":"assistant","isSidechain":false,"message":{"model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}}}"#;

    /// Claude's record of the session's data flow, written straight after each
    /// compaction marker: longer than the end of the file read for her context.
    fn data_flow_record() -> String {
        format!(
            r#"{{"type":"data-flow-records","records":"{}"}}"#,
            "x".repeat(usize::try_from(TAIL_BYTES).unwrap())
        )
    }

    fn seconds(at: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(at)
            .unwrap()
            .timestamp()
    }

    /// No compaction Swarm sent had its result recorded, 0 of 354 from
    /// 2026-12-11 to 2026-12-17: the record after each marker passed 8 MiB on
    /// 2026-12-12, and the end of the file read began inside it (ADR 0313).
    #[test]
    fn a_compaction_result_is_found_behind_the_record_claude_writes_after_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("queen.jsonl");
        // An older compaction, then her last reply before Swarm sends.
        std::fs::write(
            &path,
            lines(&[
                compacted("2026-12-17T17:59:02.542Z", "manual", 30_000),
                reply(320_000, false),
            ]),
        )
        .unwrap();
        let sent_at = seconds("2026-12-17T18:11:29Z");
        let ended_at = std::fs::metadata(&path).unwrap().len();
        let compact = r#"{"type":"user","timestamp":"2026-12-17T18:11:30.000Z","message":{"content":"/compact"}}"#;
        let mut appended = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        appended.write_all(&lines(&[compact.into()])).unwrap();
        let half = b"{\"type\":\"user\",\"timest";
        appended.write_all(half).unwrap();
        drop(appended);
        let written = std::fs::metadata(&path).unwrap().len() - half.len() as u64;

        assert_eq!(
            compaction_from(&path, ended_at, sent_at).unwrap(),
            (None, written),
            "not yet written, and the half line is read again once whole"
        );

        let marker = compacted("2026-12-17T18:11:34.373Z", "manual", 28_031);
        let rewritten = std::fs::read(&path).unwrap();
        let mut whole = rewritten[..usize::try_from(written).unwrap()].to_vec();
        whole.extend(lines(&[
            marker.clone(),
            data_flow_record(),
            compact.into(),
            reply(28_500, false),
        ]));
        std::fs::write(&path, &whole).unwrap();
        let tail = tail(&path).unwrap();
        assert_eq!(
            reading(&tail.bytes, tail.starts_mid_line).boundary,
            None,
            "the premise: the end of the file does not reach the marker"
        );

        let found = Boundary {
            at: seconds("2026-12-17T18:11:34.373Z"),
            after_tokens: 28_031,
            duration_ms: 70_000,
        };
        let after_marker = written + marker.len() as u64 + 1;
        assert_eq!(
            compaction_from(&path, written, sent_at).unwrap(),
            (Some(found), after_marker),
            "on from where the last search stopped"
        );
        assert_eq!(
            compaction_from(&path, ended_at - 5, sent_at).unwrap(),
            (Some(found), after_marker),
            "from inside a line, as after a restart, the partial line is passed over"
        );
        assert_eq!(
            compaction_from(&path, 0, sent_at).unwrap(),
            (Some(found), after_marker),
            "a compaction from before the send is not its result"
        );
        assert_eq!(
            compaction_from(&path, after_marker, sent_at).unwrap(),
            (None, std::fs::metadata(&path).unwrap().len()),
            "the record is passed over unread"
        );
    }

    #[test]
    fn her_context_is_her_newest_own_reply() {
        let bytes = lines(&[
            reply(250_000, false),
            reply(320_000, false),
            r#"{"type":"user","message":{"content":"the usage of this word is not a reply"}}"#
                .into(),
            reply(900_000, true),
            NOTICE.into(),
        ]);
        assert_eq!(
            reading(&bytes, false),
            ContextReading {
                tokens: Some(320_000),
                boundary: None
            },
            "a subagent's turns and Claude's notices are not her context"
        );
        let mut half_written = bytes.clone();
        half_written.extend_from_slice(reply(400_000, false).as_bytes());
        assert_eq!(
            reading(&half_written, false).tokens,
            Some(320_000),
            "a line still being written is not read"
        );
        let mut tail = reply(999_000, false).into_bytes();
        tail.push(b'\n');
        tail.extend_from_slice(&lines(&[reply(310_000, false)]));
        assert_eq!(
            reading(&tail, true).tokens,
            Some(310_000),
            "a tail's first line is the end of an earlier one"
        );
        assert_eq!(reading(b"", false), ContextReading::default());
    }

    #[test]
    fn a_compaction_sets_her_context_until_her_next_reply() {
        let boundary = Boundary {
            at: 1_796_551_200,
            after_tokens: 41_000,
            duration_ms: 70_000,
        };
        let newest = lines(&[
            reply(330_000, false),
            compacted("2026-12-06T10:00:00.000Z", "manual", 41_000),
        ]);
        assert_eq!(
            reading(&newest, false),
            ContextReading {
                tokens: Some(41_000),
                boundary: Some(boundary)
            }
        );
        let then_replied = lines(&[
            compacted("2026-12-06T09:00:00.000Z", "auto", 20_000),
            reply(330_000, false),
            compacted("2026-12-06T10:00:00.000Z", "manual", 41_000),
            reply(45_000, false),
        ]);
        assert_eq!(
            reading(&then_replied, false),
            ContextReading {
                tokens: Some(45_000),
                boundary: Some(boundary)
            },
            "the newest compaction, and the reply after it"
        );
        // Claude's own compaction is one too (ADR 0320).
        let own = lines(&[compacted("2026-12-06T10:00:00.000Z", "auto", 41_000)]);
        assert_eq!(reading(&own, false).boundary, Some(boundary));
    }

    #[test]
    fn only_the_end_of_a_large_file_is_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("conversation.jsonl");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(reply(999_000, false).as_bytes()).unwrap();
        file.write_all(b"\n").unwrap();
        let filler = format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n",
            "x".repeat(usize::try_from(TAIL_BYTES).unwrap())
        );
        file.write_all(filler.as_bytes()).unwrap();
        file.write_all(&lines(&[reply(305_000, false), NOTICE.into()]))
            .unwrap();
        drop(file);
        let tail = tail(&path).unwrap();
        assert!(tail.length > TAIL_BYTES);
        assert!(tail.starts_mid_line);
        let found = reading(&tail.bytes, tail.starts_mid_line);
        assert_eq!(found.tokens, Some(305_000));
    }

    fn run(finished_at: i64, compaction: Option<QueenCompaction>) -> LatestQueenRun {
        LatestQueenRun {
            run_id: "run".into(),
            finished_at,
            compaction,
        }
    }

    fn context(tokens: u64) -> ContextReading {
        ContextReading {
            tokens: Some(tokens),
            boundary: None,
        }
    }

    /// `/compact` goes only into Queen at rest, after a run, with no run,
    /// takeover or operator engagement in flight: never mid-turn.
    #[test]
    fn compaction_is_sent_only_at_a_runs_end_at_rest_above_the_threshold() {
        let now = 10_000;
        let ended = run(now - 60, None);
        assert_eq!(
            compaction_step(true, false, None, Some(context(900_000)), now),
            CompactionStep::Wait,
            "no run has finished"
        );
        assert_eq!(
            compaction_step(true, false, Some(&ended), None, now),
            CompactionStep::NeedsReading
        );
        assert_eq!(
            compaction_step(true, false, Some(&ended), Some(context(300_001)), now),
            CompactionStep::Compact {
                before_tokens: 300_001
            }
        );
        for (resting, held, tokens) in [
            (false, false, 900_000),
            (true, true, 900_000),
            (true, false, COMPACT_ABOVE_TOKENS),
        ] {
            assert_eq!(
                compaction_step(resting, held, Some(&ended), Some(context(tokens)), now),
                CompactionStep::Wait,
                "resting {resting}, held {held}, {tokens} tokens"
            );
        }
        assert_eq!(
            compaction_step(
                true,
                false,
                Some(&ended),
                Some(ContextReading::default()),
                now
            ),
            CompactionStep::Wait,
            "an unknown size is not a large one"
        );
        let long_ago = run(now - RUN_END_WINDOW_SECONDS - 1, None);
        assert_eq!(
            compaction_step(true, false, Some(&long_ago), Some(context(900_000)), now),
            CompactionStep::Wait,
            "a run's end does not last"
        );
    }

    #[test]
    fn a_run_is_compacted_once_and_claudes_result_is_kept() {
        let now = 10_000;
        let sent = QueenCompaction {
            sent_at: now - 120,
            before_tokens: 330_000,
            compacted_at: None,
            after_tokens: None,
            duration_ms: None,
        };
        let pending = run(now - 180, Some(sent));
        let boundary = |at: i64| {
            Some(ContextReading {
                tokens: Some(41_000),
                boundary: Some(Boundary {
                    at,
                    after_tokens: 41_000,
                    duration_ms: 70_000,
                }),
            })
        };
        // Compacting is a turn: her screen is busy while it runs.
        assert_eq!(
            compaction_step(false, false, Some(&pending), None, now),
            CompactionStep::NeedsReading
        );
        assert_eq!(
            compaction_step(false, false, Some(&pending), boundary(now - 50), now),
            CompactionStep::Record(boundary(now - 50).unwrap().boundary.unwrap()),
            "the first compaction after the send, Swarm's or Claude's own (ADR 0320)"
        );
        for (reading, why) in [
            (boundary(now - 200), "a compaction before the send"),
            (Some(context(900_000)), "no compaction yet"),
        ] {
            assert_eq!(
                compaction_step(true, false, Some(&pending), reading, now),
                CompactionStep::Wait,
                "{why}"
            );
        }
        assert_eq!(
            compaction_step(
                false,
                false,
                Some(&pending),
                None,
                sent.sent_at + RESULT_WINDOW_SECONDS + 1
            ),
            CompactionStep::Wait,
            "looked for within the hour"
        );
        let done = run(
            now - 180,
            Some(QueenCompaction {
                compacted_at: Some(now - 50),
                after_tokens: Some(41_000),
                duration_ms: Some(70_000),
                ..sent
            }),
        );
        assert_eq!(
            compaction_step(true, false, Some(&done), Some(context(900_000)), now),
            CompactionStep::Wait,
            "once per run"
        );
    }

    /// A fake terminal host holding Queen's resting Claude session, which
    /// records each line submitted to it.
    #[cfg(unix)]
    fn fake_host(
        session: WorkerSessionId,
    ) -> (
        tempfile::TempDir,
        crate::HostClient,
        std::sync::Arc<Mutex<Vec<String>>>,
    ) {
        use std::fmt::Write as _;

        use swarm_terminal::{
            CanonicalTerminalState, HostRequest, HostResponse, JournalLimits, TerminalSize,
        };
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("host.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let submitted = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let recorder = submitted.clone();
        tokio::spawn(async move {
            let mut terminal = CanonicalTerminalState::new(
                JournalLimits::new(64 * 1024, 64),
                TerminalSize::new(30, 240),
            );
            let mut transcript = String::from("● Run finished.\r\n");
            let mut typed = String::new();
            let redraw = |terminal: &mut CanonicalTerminalState, transcript: &str, typed: &str| {
                terminal.push(
                    format!("\u{1b}[2J\u{1b}[H{transcript}\r\n❯ {typed}\r\n  ? for shortcuts")
                        .into_bytes(),
                );
            };
            redraw(&mut terminal, &transcript, &typed);
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                    continue;
                }
                let request: HostRequest = serde_json::from_str(&line).unwrap();
                let response = match request {
                    HostRequest::Read { .. } => HostResponse::Output {
                        session_id: session,
                        running: true,
                        resume: swarm_terminal::Resume::Snapshot {
                            snapshot: terminal.snapshot(),
                        },
                        provider_turn: None,
                        last_output_at: None,
                    },
                    HostRequest::Write { bytes, .. } => {
                        if bytes == b"\r" {
                            let _ = write!(transcript, "\r\n❯ {typed}\r\n  ⎿  Compacted\r\n");
                            recorder.lock().unwrap().push(std::mem::take(&mut typed));
                        } else {
                            typed.push_str(&String::from_utf8(bytes).unwrap());
                        }
                        redraw(&mut terminal, &transcript, &typed);
                        HostResponse::Acknowledged
                    }
                    other => panic!("the compaction pass sent an unexpected request: {other:?}"),
                };
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                let _ = reader.get_mut().write_all(&bytes).await;
            }
        });
        (directory, crate::HostClient::new(socket), submitted)
    }

    fn signals(activity: ProviderActivity) -> ProviderSignals {
        ProviderSignals::from_screen(activity, swarm_terminal::BackgroundWork::default())
    }

    /// The whole slice: a run ends with her context above the threshold, she
    /// is sent `/compact` once at rest and not while busy, the send is on her
    /// run's record, and Claude's account of it joins the record when it
    /// appears in her conversation.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_large_context_is_compacted_once_at_a_runs_end() {
        let session = WorkerSessionId::new();
        let (_host, client, submitted) = fake_host(session);
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let workspace = home.path().join("queen");
        std::fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.to_str().unwrap().to_owned();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen(&workspace).unwrap();
        let conversation = swarm_domain::ProviderConversationId::new();
        store
            .repoint_provider_conversation(queen.id, &conversation)
            .unwrap();
        store.bind_worker_session(queen.id, session).unwrap();
        let folder = projects.join(swarm_domain::claude_project_slugs(&workspace)[0].clone());
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{conversation}.jsonl"));
        std::fs::write(&file, lines(&[reply(330_000, false)])).unwrap();
        let now = crate::unix_timestamp();
        store.set_queen_automation_enabled(true, now - 10).unwrap();
        store.request_queen_automation_run(now - 9).unwrap();
        let run = store.claim_queen_automation(now - 8).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, now - 7)
            .unwrap();
        let state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        let busy = HashMap::from([(session, signals(ProviderActivity::Active))]);
        let resting = HashMap::from([(session, signals(ProviderActivity::Resting))]);

        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Wait,
            "not while her run is in flight"
        );
        task_store(&state)
            .unwrap()
            .finish_queen_automation_run(
                &run.run_id,
                swarm_domain::QueenAutomationOutcome::Completed,
                now - 5,
            )
            .unwrap();
        assert_eq!(
            advance_in(&state, &busy, Some(&projects)).await,
            CompactionStep::Wait,
            "not mid-turn"
        );
        assert!(submitted.lock().unwrap().is_empty());
        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Compact {
                before_tokens: 330_000
            }
        );
        assert_eq!(*submitted.lock().unwrap(), vec!["/compact".to_owned()]);
        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Wait,
            "once per run"
        );

        let at = chrono::DateTime::from_timestamp(now + 60, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut appended = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        appended
            .write_all(&lines(&[
                compacted(&at, "manual", 41_000),
                data_flow_record(),
            ]))
            .unwrap();
        drop(appended);
        let recorded = advance_in(&state, &busy, Some(&projects)).await;
        assert!(
            matches!(recorded, CompactionStep::Record(_)),
            "{recorded:?}"
        );
        let history = task_store(&state)
            .unwrap()
            .queen_run_history(now, 10)
            .unwrap();
        assert_eq!(
            history.records[0].compaction,
            Some(QueenCompaction {
                sent_at: history.records[0].compaction.unwrap().sent_at,
                before_tokens: 330_000,
                compacted_at: Some(now + 60),
                after_tokens: Some(41_000),
                duration_ms: Some(70_000),
            })
        );
        assert_eq!(submitted.lock().unwrap().len(), 1);
    }

    /// A review can finish before Claude writes the result of the compaction
    /// sent after the review before it, and the result is kept anyway (ADR
    /// 0320). On 2026-12-17 two of 61 were lost that way, one of them to
    /// Claude's own compaction, which came first and is the result too.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_result_written_after_the_next_run_ends_is_kept() {
        let session = WorkerSessionId::new();
        let (_host, client, submitted) = fake_host(session);
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let workspace = home.path().join("queen");
        std::fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.to_str().unwrap().to_owned();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen(&workspace).unwrap();
        let conversation = swarm_domain::ProviderConversationId::new();
        store
            .repoint_provider_conversation(queen.id, &conversation)
            .unwrap();
        store.bind_worker_session(queen.id, session).unwrap();
        let folder = projects.join(swarm_domain::claude_project_slugs(&workspace)[0].clone());
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{conversation}.jsonl"));
        std::fs::write(&file, lines(&[reply(360_000, false)])).unwrap();
        let now = crate::unix_timestamp();
        store.set_queen_automation_enabled(true, now - 20).unwrap();
        let review = |store: &swarm_persistence::TaskStore, at: i64| {
            store.request_queen_automation_run(at).unwrap();
            let run = store.claim_queen_automation(at + 1).unwrap().unwrap();
            store
                .complete_queen_automation_delivery(&run.run_id, at + 2)
                .unwrap();
            store
                .finish_queen_automation_run(
                    &run.run_id,
                    swarm_domain::QueenAutomationOutcome::Completed,
                    at + 3,
                )
                .unwrap();
            run.run_id
        };
        let first = review(&store, now - 15);
        let state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        let resting = HashMap::from([(session, signals(ProviderActivity::Resting))]);
        let busy = HashMap::from([(session, signals(ProviderActivity::Active))]);
        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Compact {
                before_tokens: 360_000
            }
        );

        // The next review finishes before Claude writes the result.
        let next = review(task_store(&state).unwrap(), now + 1);
        let at = chrono::DateTime::from_timestamp(now + 30, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut appended = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        appended
            .write_all(&lines(&[
                compacted(&at, "auto", 57_000),
                data_flow_record(),
            ]))
            .unwrap();
        drop(appended);

        let recorded = advance_in(&state, &busy, Some(&projects)).await;
        assert!(
            matches!(recorded, CompactionStep::Record(_)),
            "{recorded:?}"
        );
        let history = task_store(&state)
            .unwrap()
            .queen_run_history(now + 60, 10)
            .unwrap();
        let compaction_of = |run: &str| {
            history
                .records
                .iter()
                .find(|record| record.run_id == run)
                .unwrap()
                .compaction
        };
        assert_eq!(
            compaction_of(&first).and_then(|sent| sent.after_tokens),
            Some(57_000)
        );
        assert_eq!(compaction_of(&next), None);
        assert_eq!(submitted.lock().unwrap().len(), 1);
    }

    /// A review queued for her when her prompt comes to rest is delivered
    /// before `/compact`, which waits for the end of that review instead.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_review_queued_for_her_goes_before_her_compaction() {
        let session = WorkerSessionId::new();
        let (_host, client, submitted) = fake_host(session);
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let workspace = home.path().join("queen");
        std::fs::create_dir_all(&workspace).unwrap();
        let workspace = workspace.to_str().unwrap().to_owned();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen(&workspace).unwrap();
        let conversation = swarm_domain::ProviderConversationId::new();
        store
            .repoint_provider_conversation(queen.id, &conversation)
            .unwrap();
        store.bind_worker_session(queen.id, session).unwrap();
        let folder = projects.join(swarm_domain::claude_project_slugs(&workspace)[0].clone());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(format!("{conversation}.jsonl")),
            lines(&[reply(330_000, false)]),
        )
        .unwrap();
        let now = crate::unix_timestamp();
        store.set_queen_automation_enabled(true, now - 20).unwrap();
        let review = |store: &swarm_persistence::TaskStore, at: i64| {
            store.request_queen_automation_run(at).unwrap();
            let run = store.claim_queen_automation(at + 1).unwrap().unwrap();
            store
                .complete_queen_automation_delivery(&run.run_id, at + 2)
                .unwrap();
            store
                .finish_queen_automation_run(
                    &run.run_id,
                    swarm_domain::QueenAutomationOutcome::Completed,
                    at + 3,
                )
                .unwrap();
        };
        review(&store, now - 19);
        // The next review is queued while she finishes the last one.
        store.request_queen_automation_run(now - 10).unwrap();
        let state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        let resting = HashMap::from([(session, signals(ProviderActivity::Resting))]);

        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Wait,
            "a queued review goes first"
        );
        assert!(submitted.lock().unwrap().is_empty());

        let store = task_store(&state).unwrap();
        let run = store.claim_queen_automation(now - 9).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, now - 8)
            .unwrap();
        store
            .finish_queen_automation_run(
                &run.run_id,
                swarm_domain::QueenAutomationOutcome::Completed,
                now - 7,
            )
            .unwrap();
        assert_eq!(
            advance_in(&state, &resting, Some(&projects)).await,
            CompactionStep::Compact {
                before_tokens: 330_000
            },
            "at the end of that review, with nothing queued"
        );
        assert_eq!(*submitted.lock().unwrap(), vec!["/compact".to_owned()]);
        let history = store.queen_run_history(now, 10).unwrap();
        assert_eq!(history.records[0].run_id, run.run_id);
        assert!(history.records[0].compaction.is_some());
        assert!(history.records[1].compaction.is_none());
    }

    /// A conversation file Swarm cannot find leaves her uncompacted, and says
    /// so rather than reading as a small context.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_missing_conversation_file_sends_nothing() {
        let session = WorkerSessionId::new();
        let (_host, client, submitted) = fake_host(session);
        let home = tempfile::tempdir().unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/fixture/queen").unwrap();
        store
            .repoint_provider_conversation(queen.id, &swarm_domain::ProviderConversationId::new())
            .unwrap();
        store.bind_worker_session(queen.id, session).unwrap();
        let now = crate::unix_timestamp();
        store.set_queen_automation_enabled(true, now - 10).unwrap();
        store.request_queen_automation_run(now - 9).unwrap();
        let run = store.claim_queen_automation(now - 8).unwrap().unwrap();
        store
            .complete_queen_automation_delivery(&run.run_id, now - 7)
            .unwrap();
        store
            .finish_queen_automation_run(
                &run.run_id,
                swarm_domain::QueenAutomationOutcome::Completed,
                now - 5,
            )
            .unwrap();
        let state = AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store);
        let resting = HashMap::from([(session, signals(ProviderActivity::Resting))]);
        assert_eq!(
            advance_in(&state, &resting, Some(home.path())).await,
            CompactionStep::Wait
        );
        assert!(
            state
                .queen_compactions
                .problem
                .lock()
                .unwrap()
                .as_deref()
                .is_some_and(|problem| problem.contains("no folder")),
        );
        assert!(submitted.lock().unwrap().is_empty());
    }
}
