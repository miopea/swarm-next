use crate::undo_cards::UNDO_MAY_RUN;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
};

use rusqlite::{OptionalExtension, params};
use swarm_domain::{
    ControlRoomEventKind, DecisionDeliveryState, DecisionDischarge, DecisionQuestion,
    DecisionRequest, DecisionRequestId, DecisionRequestKind, DecisionRequestState, DecisionUrgency,
    MAX_DECISION_SUMMARY_BYTES, TaskId, WorkerId, WorkerSessionId, valid_decision_questions,
};

use super::{
    DECISION_QUESTIONS_SCHEMA_VERSION, DECISION_RESOLUTION_SURFACE_SCHEMA_VERSION,
    DECISION_SUMMARY_SCHEMA_VERSION, TaskStore, TaskStoreError, insert_control_room_event,
};

/// Preserves existing decision history while adding non-authorizing withdrawal.
pub(super) fn migrate_decision_withdrawal(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    // The enclosing migration disables foreign keys before its transaction and
    // checks every reference afterwards. Preserve the original column order and
    // all explicit indexes/triggers while widening only the state constraints.
    let original: String = transaction.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'decision_requests'",
        [],
        |row| row.get(0),
    )?;
    let present: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('decision_requests')
         WHERE name IN ('withdrawn_at','withdrawn_by_worker_id','withdrawal_reason')",
        [],
        |row| row.get(0),
    )?;
    if present == 3 && original.contains("'withdrawn'") {
        return transaction.pragma_update(
            None,
            "user_version",
            super::DECISION_WITHDRAWAL_SCHEMA_VERSION,
        );
    }
    if !original.contains("'pending','resolved'") || !original.contains("state = 'pending' AND") {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let objects = {
        let mut statement = transaction.prepare(
            "SELECT sql FROM sqlite_master WHERE tbl_name = 'decision_requests'
             AND type IN ('index','trigger') AND sql IS NOT NULL",
        )?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    let replacement = original
        .replacen("decision_requests", "decision_requests_withdrawal", 1)
        .replace("'pending','resolved'", "'pending','resolved','withdrawn'")
        .replace(
            "state = 'pending' AND",
            "state IN ('pending','withdrawn') AND",
        );
    transaction.execute_batch(&replacement)?;
    transaction.execute_batch(
        "INSERT INTO decision_requests_withdrawal SELECT * FROM decision_requests;
         DROP TABLE decision_requests;
         ALTER TABLE decision_requests_withdrawal RENAME TO decision_requests;
         ALTER TABLE decision_requests ADD COLUMN withdrawn_at INTEGER;
         ALTER TABLE decision_requests ADD COLUMN withdrawn_by_worker_id TEXT REFERENCES worker_profiles(id);
         ALTER TABLE decision_requests ADD COLUMN withdrawal_reason TEXT;",
    )?;
    for sql in objects {
        transaction.execute_batch(&sql)?;
    }
    transaction.pragma_update(
        None,
        "user_version",
        super::DECISION_WITHDRAWAL_SCHEMA_VERSION,
    )
}

/// Records that a RESOLVED decision has been replaced, without rewriting it.
///
/// ⚠️ THE OPERATOR'S ANSWER IS NEVER TOUCHED. `state` stays `resolved`, and
/// `resolution_action` and `resolution_answers` keep exactly what they held.
/// A resolved decision read from this store is first-party operator evidence —
/// that is the contract the whole Hive verifies against — so an agent must not
/// be able to make one stop reading as resolved. Withdrawal would have done
/// precisely that, which is why supersession is additive instead.
///
/// The case: a card is answered, and the premise it was answered ON later turns
/// out false. Measured on 01a07349, resolved "Hub is done, re-scope A6/A8",
/// where live verification then showed the premise false. Withdrawal is gated
/// to `pending`, so there was no way to say so, and the stale ruling kept being
/// served as live authority to every later reader.
///
/// # Errors
/// Returns an error when the step cannot be applied.
pub(super) fn migrate_decision_supersession(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    for (column, definition) in [
        ("superseded_by", "TEXT REFERENCES decision_requests(id)"),
        ("superseded_at", "INTEGER"),
        (
            "superseded_by_worker_id",
            "TEXT REFERENCES worker_profiles(id)",
        ),
        ("supersession_reason", "TEXT"),
    ] {
        let present: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('decision_requests') WHERE name = ?1",
            [column],
            |row| row.get(0),
        )?;
        if present == 0 {
            transaction.execute_batch(&format!(
                "ALTER TABLE decision_requests ADD COLUMN {column} {definition}"
            ))?;
        }
    }
    // NO BACKFILL, deliberately. Every existing decision is un-superseded, and
    // NULL already says that. Inventing a value here would assert something
    // about records nobody has looked at.
    transaction.pragma_update(
        None,
        "user_version",
        super::DECISION_SUPERSESSION_SCHEMA_VERSION,
    )
}

/// Carries the questions an interview asks and the answers it collects.
///
/// Both default to empty, which is exactly what a ruling holds, so every record
/// written before interviews existed keeps behaving as it did.
///
/// # Errors
/// Returns an error when the step cannot be applied.
/// Carries the one or two sentences saying what the operator is deciding.
///
/// # Errors
/// Returns an error when the step cannot be applied.
pub(super) fn migrate_decision_summary(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    let decisions_exist: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decision_requests')",
        [],
        |row| row.get(0),
    )?;
    let present: bool = decisions_exist
        && transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('decision_requests') WHERE name = 'summary')",
            [],
            |row| row.get(0),
        )?;
    if decisions_exist && !present {
        transaction.execute_batch(
            "ALTER TABLE decision_requests ADD COLUMN summary TEXT NOT NULL DEFAULT '';",
        )?;
    }
    transaction.pragma_update(None, "user_version", DECISION_SUMMARY_SCHEMA_VERSION)
}

pub(super) fn migrate_decision_questions(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    let decisions_exist: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decision_requests')",
        [],
        |row| row.get(0),
    )?;
    if decisions_exist {
        for (column, default) in [("questions", "'[]'"), ("resolution_answers", "'{}'")] {
            let present: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('decision_requests') WHERE name = ?1)",
                [column],
                |row| row.get(0),
            )?;
            if !present {
                transaction.execute_batch(&format!(
                    "ALTER TABLE decision_requests ADD COLUMN {column} TEXT NOT NULL DEFAULT {default};"
                ))?;
            }
        }
    }
    transaction.pragma_update(None, "user_version", DECISION_QUESTIONS_SCHEMA_VERSION)
}

/// Records which surface submitted a resolution.
///
/// A resolution the operator says they did not choose could not be traced,
/// because nothing recorded where the answer came in. A forward step, guarded
/// on the table, because a database older than decisions passes through here.
///
/// # Errors
/// Returns an error when the step cannot be applied.
pub(super) fn migrate_decision_resolution_surface(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    let decisions_exist: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'decision_requests')",
        [],
        |row| row.get(0),
    )?;
    let column_exists: bool = decisions_exist
        && transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('decision_requests')
             WHERE name = 'resolution_surface')",
            [],
            |row| row.get(0),
        )?;
    if decisions_exist && !column_exists {
        transaction.execute_batch(
            "ALTER TABLE decision_requests ADD COLUMN resolution_surface TEXT NOT NULL DEFAULT '';",
        )?;
    }
    transaction.pragma_update(
        None,
        "user_version",
        DECISION_RESOLUTION_SURFACE_SCHEMA_VERSION,
    )
}

/// One of this Hive's raises, holding only what deciding whether to raise it
/// again needs: which record, who raised it, where it stands, and its evidence.
///
/// ⚠️ NO DERIVED COLUMNS, ON PURPOSE. The fleet checks run on every member
/// report and every Keeper page poll, and read four fields. The inbox
/// projection works out delivery, links, supersession and discharge for every
/// row, which these checks never read; when discharge cost a second per read,
/// other requests waited behind them for the store (ADR 0136).
///
/// ⚠️ AND NOT THE CAPPED INBOX. Filtering the newest 256 decisions for a raise
/// lost any answered raise older than that, so it could be asked again.
#[derive(Clone, Debug)]
pub struct RaiseRecord {
    pub id: DecisionRequestId,
    pub requesting_worker_id: WorkerId,
    pub state: DecisionRequestState,
    pub evidence: String,
}

/// What [`TaskStore::decision_index_page`] returns.
#[derive(Debug)]
pub struct DecisionIndexPage {
    /// Every pending decision in scope.
    pub pending: Vec<DecisionRequest>,
    /// One page of settled decisions, the one last settled first.
    pub settled: Vec<DecisionRequest>,
    /// How many settled decisions the scope holds, on every page.
    pub settled_total: usize,
}

pub const MAX_PENDING_DECISIONS: i64 = 256;
// Pending-first ordering must fit every admitted request. History uses only
// remaining capacity; it must never conceal an unanswered operator request.
pub const MAX_DECISION_RESULTS: i64 = MAX_PENDING_DECISIONS;
const MAX_TITLE_BYTES: usize = 240;
const MAX_DETAIL_BYTES: usize = 10_000;
const MAX_ACTION_BYTES: usize = 80;
/// The tool schema's `maxLength` for `command`, held here in bytes.
const MAX_COMMAND_BYTES: usize = 4_000;
/// Linux's `PATH_MAX`.
const MAX_SCRIPT_PATH_BYTES: usize = 4_096;
const MAX_RESOLUTION_SURFACE_BYTES: usize = 40;
const MAX_ACTIONS: usize = 6;
pub const MAX_RESOLUTION_NOTE_BYTES: usize = 4_000;
const MAX_DELIVERY_CLAIMS: i64 = 16;
const MAX_DELIVERY_ATTEMPTS: i64 = 3;
pub(crate) const OPERATOR_DISMISS_ACTION: &str = "dismissed";
/// The action recorded when an interview is answered.
///
/// The schema requires every resolved record to name an action, and the audit
/// trail should read as clearly for an interview as for a button. "answered"
/// is that action; the substance is in `resolution_answers`.
pub const INTERVIEW_ANSWERED_ACTION: &str = "answered";
/// The key a ruling's free answer is recorded under.
///
/// A ruling declares no questions, so there is no header to key its answer by.
/// Naming it here keeps one answer shape for both, which means one delivery
/// format and one audit trail rather than a second of each.
pub const OPERATOR_ANSWER_HEADER: &str = "Answer";

/// A worker holding its session until the operator answers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldForAnswer {
    /// When the oldest unanswered request from this worker was filed.
    pub since: i64,
    /// Whether any of them has passed the deadline its asker set.
    pub overdue: bool,
}

/// A card delivery whose arrival Swarm could not confirm (ADR 0290).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnconfirmedDecisionWrite {
    pub decision_id: DecisionRequestId,
    pub session_id: WorkerSessionId,
    /// When delivery stopped waiting to see it.
    pub given_up_at: i64,
}

/// How many unconfirmed card deliveries one pass looks at.
const UNCONFIRMED_DECISION_WRITE_ROW_LIMIT: i64 = 32;
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecisionDispatch {
    pub decision_id: DecisionRequestId,
    pub worker_id: WorkerId,
    pub session_id: WorkerSessionId,
    pub action: String,
    pub note: String,
    /// The operator's answers when this was an interview, keyed by question
    /// header. Empty for a ruling.
    pub answers: BTreeMap<String, Vec<String>>,
    /// What this resolution did about a command the request asked to run.
    pub command: CommandGrantOutcome,
    /// Whether the request was filed as an approval.
    pub approval: bool,
    /// Queen granted this command card, not the operator (ADR 0158), so the
    /// note the worker reads is hers.
    pub granted_by_queen: bool,
    /// Images the operator sent with the answer (ADR 0174).
    pub image_count: usize,
}

/// A grant that is unspent, whose task is still on the board, and whose
/// asking session is still running, written against the alias `g` for
/// `decision_command_grants`.
///
/// The session is checked here rather than by spending grants wherever a
/// session ends, because sessions end in several places (a stand-down, a
/// restart, a crash, an engine update) and a grant missed by any one of them
/// would pass to the next session.
const LIVE_GRANT: &str = "g.consumed_at IS NULL AND EXISTS (
    SELECT 1 FROM tasks t WHERE t.id = g.task_id
      AND t.removed_at IS NULL AND t.state NOT IN ('completed','abandoned'))
  AND EXISTS (SELECT 1 FROM worker_sessions s
              WHERE s.session_id = g.session_id AND s.ended_at IS NULL)";

/// A resolved decision as its requester is told it, in the session it has open.
pub(crate) const DECISION_DISPATCH: &str = "SELECT dd.decision_id, dd.worker_id, ws.session_id,
            d.resolution_action, d.resolution_note, d.resolution_answers,
            d.requested_command, g.decision_id IS NOT NULL, g.consumed_at,
            d.kind = 'approval', d.granted_by_queen IS NOT NULL,
            (SELECT COUNT(*) FROM decision_images i
             WHERE i.decision_id = d.id AND i.clarification_id IS NULL)
     FROM decision_deliveries dd
     JOIN decision_requests d ON d.id = dd.decision_id
     JOIN worker_sessions ws ON ws.worker_id = dd.worker_id AND ws.ended_at IS NULL
     LEFT JOIN decision_command_grants g ON g.decision_id = d.id";

/// Reads one [`DECISION_DISPATCH`] row.
pub(crate) fn decision_dispatch_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<DecisionDispatch> {
    let command = match (
        row.get::<_, Option<String>>(6)?,
        row.get::<_, bool>(7)?,
        row.get::<_, Option<i64>>(8)?,
    ) {
        (None, _, _) => CommandGrantOutcome::NotRequested,
        (Some(command), false, _) => CommandGrantOutcome::NotGranted { command },
        (Some(command), true, None) => CommandGrantOutcome::Granted { command },
        (Some(command), true, Some(at)) => CommandGrantOutcome::Used { command, at },
    };
    Ok(DecisionDispatch {
        decision_id: parse_id(&row.get::<_, String>(0)?)?,
        worker_id: parse_id(&row.get::<_, String>(1)?)?,
        session_id: parse_id(&row.get::<_, String>(2)?)?,
        action: row.get(3)?,
        note: row.get(4)?,
        answers: serde_json::from_str(&row.get::<_, String>(5)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        command,
        approval: row.get(9)?,
        granted_by_queen: row.get(10)?,
        image_count: row.get(11)?,
    })
}

/// What let a command run once: a granted card, or Queen's GO.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandGrantSource {
    /// A command card the operator or Queen granted (ADR 0129, ADR 0158).
    Card(DecisionRequestId),
    /// Queen's message carrying her GO named the command (ADR 0203). The
    /// message's id.
    QueenGo(String),
}

impl std::fmt::Display for CommandGrantSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Card(id) => write!(formatter, "card {id}"),
            Self::QueenGo(message) => write!(formatter, "Queen's GO {message}"),
        }
    }
}

/// A grant the worker has not yet used (ADR 0129, ADR 0203).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiveCommandGrant {
    pub source: CommandGrantSource,
    /// The script the command runs and its hash when the request was filed.
    pub script: Option<swarm_domain::RequestedScript>,
}

/// What a resolution did about a command, read from the grant table rather
/// than from the action, so the worker is told exactly what was recorded.
///
/// Each carries the exact command, so the line the worker reads names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandGrantOutcome {
    /// The request named no command.
    NotRequested,
    /// The operator pressed the grant and a grant was recorded.
    Granted { command: String },
    /// A grant was recorded, and the worker's command started under it at
    /// this time, before it was told (ADR 0323).
    Used { command: String, at: i64 },
    /// The request named a command and the resolution recorded no grant.
    NotGranted { command: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecisionDeliveryFailure {
    Retryable,
    Uncertain,
}
#[derive(Clone, Debug)]
pub struct NewDecisionRequest<'a> {
    pub requesting_worker_id: WorkerId,
    pub task_id: Option<TaskId>,
    pub kind: DecisionRequestKind,
    pub urgency: DecisionUrgency,
    pub title: &'a str,
    /// One or two sentences on what the operator is deciding.
    pub summary: &'a str,
    pub reason: &'a str,
    pub risk: &'a str,
    pub evidence: &'a str,
    pub suggested_action: &'a str,
    pub allowed_actions: &'a [String],
    /// The subset of `allowed_actions` that mean THE OPERATOR will carry the
    /// action out themselves, rather than authorising the worker to proceed.
    ///
    /// ⚠️ A HINT, NEVER AN AUTHORITY. Marking an option does nothing on its own:
    /// the park fires only when the operator PICKS that option. A worker can
    /// therefore offer one but cannot park its own task, which is what stops
    /// this becoming a way to silence its own stale-work attention.
    pub operator_actions: &'a [String],
    /// Present makes this an interview rather than a ruling. Empty is a ruling.
    pub questions: &'a [DecisionQuestion],
    pub deadline: Option<i64>,
    /// The exact command this decision would authorise, if approving it should
    /// make that command RUNNABLE.
    ///
    /// Shown to the operator verbatim, and it is the reason this is a field
    /// rather than something inferred from the prose: approving "the one contact
    /// formula-column test" is not approving a regex. A decision that silently
    /// compiled to a permission pattern would trade a visible block for an
    /// invisible grant.
    pub requested_command: Option<&'a str>,
    /// The local script the command runs, hashed when the request is filed.
    /// A grant binds to the hash and is refused once the file changes. Its
    /// text, read with the hash, is kept for whoever answers (ADR 0187).
    pub requested_script: Option<&'a crate::FiledScript>,
}

/// The one action that turns an approval into a runnable grant.
///
/// EXACT MATCH, never a classifier. Whether a resolution approves something is a
/// judgement about prose; whether it equals this string is not.
///
/// SHORT AND CONSTANT rather than carrying the command, because an action label
/// is capped at eighty bytes and a real command does not fit — the first version
/// of this embedded the command and was refused at resolution. That cap turns
/// out to be the better design: a truncated command in a button would be the
/// worst possible place to read what you are authorising. The command lives in
/// the decision's `requested_command`, where there is room for it whole, and the
/// button binds to the record rather than to a copy of the text.
pub const GRANT_COMMAND_ACTION: &str = "Allow the command shown in this request";

/// The most commands one worker may have waiting at once because Claude
/// refused them (ADR 0130). Each is a card in the operator's inbox, so a
/// worker that keeps being refused must not be able to fill it.
pub const MAX_PENDING_REFUSED_COMMANDS: i64 = 3;

/// A command Claude's auto mode refused, as the worker's Claude reported it
/// (ADR 0130).
#[derive(Clone, Debug)]
pub struct RefusedCommand<'a> {
    pub worker_id: WorkerId,
    pub session_id: WorkerSessionId,
    /// The refused text, bound to the folder it was refused in.
    pub command: &'a str,
    /// Claude's own reason, such as `[Production Deploy]`.
    pub reason: &'a str,
}

/// The operator approval a refused command followed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FollowedApproval {
    pub decision_id: DecisionRequestId,
    pub task_id: TaskId,
    /// The action the operator pressed.
    pub action: String,
}

/// Everything the operator reads on a request Swarm files for a refusal.
#[derive(Clone, Debug)]
pub struct RefusalWording {
    pub title: String,
    pub summary: String,
    pub reason: String,
    pub risk: String,
    pub evidence: String,
}

/// What became of a refused command (ADR 0130).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RefusedCommandFiling {
    /// A request for exactly this command is waiting for the operator: filed
    /// now when `new`, or already waiting in this session.
    Asked {
        decision_id: DecisionRequestId,
        approval: FollowedApproval,
        new: bool,
    },
    /// The worker holds no task on the board in this session.
    NoTask,
    /// The operator approved nothing on the worker's task.
    NoApproval,
    /// `MAX_PENDING_REFUSED_COMMANDS` of this worker's are already waiting.
    TooMany,
}

impl TaskStore {
    /// Returns the workers with an unresolved explicit operator decision. A
    /// command card that is Queen's to grant is hers, not theirs (ADR 0158),
    /// and a release card is Swarm's, filed for its releaser so the answer
    /// reaches them, not a question they wait on (ADR 0205).
    ///
    /// # Errors
    /// Returns database or persisted-identity failures.
    pub fn workers_awaiting_operator(&self) -> Result<HashSet<WorkerId>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(concat!(
            "SELECT DISTINCT d.requesting_worker_id
             FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             WHERE d.state = 'pending' AND NOT ",
            crate::queen_grants::queen_card!("d"),
            " AND NOT ",
            crate::release_cards::release_card!("d")
        ))?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|result| -> Result<WorkerId, TaskStoreError> {
                let id = result?;
                Ok(parse_id(&id)?)
            })
            .collect()
    }

    /// Forgets unconfirmed decision deliveries that no longer mean anything.
    ///
    /// An uncertain delivery marks its worker: Swarm wrote an answer and could
    /// not confirm it landed. That mark is worth carrying while the answer
    /// still matters. It stops meaning anything once the decision is resolved
    /// and the session it was written to has ended — there is nothing left to
    /// deliver and no terminal left to check.
    ///
    /// Briefings already had this. Decisions did not, so their marks
    /// accumulated: five of them, every one against a resolved decision on a
    /// dead session, on workers the operator reported had been showing the mark
    /// for days with no open work at all.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn forget_moot_unconfirmed_answers(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let forgotten = transaction.execute(
            "DELETE FROM decision_deliveries
             WHERE state = 'uncertain'
               AND NOT EXISTS (
                   SELECT 1 FROM decision_requests request
                   WHERE request.id = decision_deliveries.decision_id
                     AND request.state = 'pending'
               )
               AND NOT EXISTS (
                   SELECT 1 FROM worker_sessions session
                   WHERE session.session_id = decision_deliveries.session_id
                     AND session.ended_at IS NULL
               )",
            [],
        )?;
        if forgotten > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::WorkersChanged)?;
        }
        transaction.commit()?;
        Ok(forgotten)
    }

    /// How long each worker has been holding for an operator answer, and
    /// whether that wait has passed the deadline the asker set.
    ///
    /// A worker that files a decision stops and holds its session. The roster
    /// showed how long its terminal had been silent, which for a held worker is
    /// a coincidence rather than the fact: it measures when output stopped, not
    /// how long an answer has been owed. A pinned session with no visible
    /// reason is a worse failure than the guess-the-button problem it came
    /// from.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable or holds an invalid ID.
    pub fn workers_holding_for_an_answer(
        &self,
        now: i64,
    ) -> Result<HashMap<WorkerId, HeldForAnswer>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT d.requesting_worker_id, MIN(d.created_at),
                    MAX(CASE WHEN d.deadline IS NOT NULL AND d.deadline <= ?1 THEN 1 ELSE 0 END)
             FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             WHERE d.state = 'pending'
             GROUP BY d.requesting_worker_id",
        )?;
        let rows = statement
            .query_map([now], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, since, overdue)| Ok((parse_id(&id)?, HeldForAnswer { since, overdue })))
            .collect()
    }

    /// Creates one validated, local-Hive request and emits an inbox event atomically.
    ///
    /// # Errors
    /// Returns a validation, capacity, identity, integrity, or database error.
    pub fn create_decision_request(
        &self,
        request: &NewDecisionRequest<'_>,
    ) -> Result<DecisionRequest, TaskStoreError> {
        create_with_reasons_option(self, request, None, None)
    }

    /// Puts Swarm's grant button up for a command Claude's auto mode refused,
    /// when the operator approved something on the worker's task (ADR 0130).
    ///
    /// The request is Swarm's, not the worker's: `wording` writes every word
    /// the operator reads, the command is the one Claude reported, and the
    /// grant button is the only answer offered. It is bound like any command
    /// request: to this worker, this session and this task.
    ///
    /// One transaction decides it all, so two reports of the same refusal
    /// cannot both file: a request already waiting for exactly this command in
    /// this session is reused, and a worker with
    /// `MAX_PENDING_REFUSED_COMMANDS` of these waiting is not given another.
    ///
    /// # Errors
    /// Returns a validation, capacity, identity, integrity, or database error.
    pub fn file_refused_command(
        &self,
        refused: &RefusedCommand<'_>,
        wording: impl FnOnce(&FollowedApproval) -> RefusalWording,
    ) -> Result<RefusedCommandFiling, TaskStoreError> {
        let worker = refused.worker_id.to_string();
        let session = refused.session_id.to_string();
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let approval = match followed_approval(&transaction, &worker, &session)? {
            Ok(approval) => approval,
            Err(silent) => return Ok(silent),
        };
        if let Some(waiting) = transaction
            .query_row(
                "SELECT id FROM decision_requests
                 WHERE state = 'pending' AND requesting_worker_id = ?1
                   AND requested_session_id = ?2 AND requested_command = ?3
                 ORDER BY created_at, id
                 LIMIT 1",
                params![worker, session, refused.command],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(RefusedCommandFiling::Asked {
                decision_id: parse_id(&waiting)?,
                approval,
                new: false,
            });
        }
        let waiting: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM decision_requests
             WHERE state = 'pending' AND requesting_worker_id = ?1
               AND refusal_reason IS NOT NULL",
            [&worker],
            |row| row.get(0),
        )?;
        if waiting >= MAX_PENDING_REFUSED_COMMANDS {
            return Ok(RefusedCommandFiling::TooMany);
        }
        let words = wording(&approval);
        let request = NewDecisionRequest {
            requesting_worker_id: refused.worker_id,
            task_id: Some(approval.task_id),
            kind: DecisionRequestKind::Approval,
            urgency: DecisionUrgency::Normal,
            title: &words.title,
            summary: &words.summary,
            reason: &words.reason,
            risk: &words.risk,
            evidence: &words.evidence,
            suggested_action: "",
            allowed_actions: &[],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: Some(refused.command),
            requested_script: None,
        };
        validate_new_request(&request)?;
        let id = DecisionRequestId::new();
        insert_decision_request(&transaction, &request, id, None)?;
        // The session is the one that was refused, already checked above as
        // this worker's and running, rather than whichever the insert found.
        transaction.execute(
            "UPDATE decision_requests
             SET refusal_reason = ?2, refusal_follows_decision_id = ?3,
                 requested_session_id = ?4
             WHERE id = ?1",
            params![
                id.to_string(),
                refused.reason,
                approval.decision_id.to_string(),
                session
            ],
        )?;
        transaction.commit()?;
        Ok(RefusedCommandFiling::Asked {
            decision_id: id,
            approval,
            new: true,
        })
    }

    /// Returns a decision request by its durable identity.
    ///
    /// # Errors
    /// Returns `DecisionNotFound` or a database/integrity error.
    pub fn get_decision_request(
        &self,
        id: DecisionRequestId,
    ) -> Result<DecisionRequest, TaskStoreError> {
        let connection = self.connection()?;
        read_decisions(
            &connection,
            &format!("{DECISION_COLUMNS} FROM decision_requests d WHERE d.id = ?1"),
            [id.to_string()],
        )?
        .pop()
        .ok_or(TaskStoreError::DecisionNotFound)
    }

    /// Retracts an obsolete question without recording an operator judgment.
    ///
    /// # Errors
    /// Rejects foreign actors, resolved requests and conflicting retries.
    pub fn withdraw_decision_request(
        &self,
        id: DecisionRequestId,
        actor: WorkerId,
        reason: &str,
    ) -> Result<DecisionRequest, TaskStoreError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > MAX_RESOLUTION_NOTE_BYTES {
            return Err(TaskStoreError::InvalidDecisionResolution);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let allowed: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             JOIN worker_profiles w ON w.id = ?2 AND w.hive_id = d.hive_id
             WHERE d.id = ?1 AND (w.id = d.requesting_worker_id OR w.role = 'queen'))",
            params![id.to_string(), actor.to_string()],
            |row| row.get(0),
        )?;
        if !allowed {
            return Err(TaskStoreError::DecisionNotFound);
        }
        // The operator's floor is the card itself (ADR 0205): it goes when its
        // work leaves Awaiting release, and no agent takes it down first.
        if crate::release_cards::is_release_card(&transaction, id)? {
            return Err(TaskStoreError::ReleaseCardIsSwarms);
        }
        // The same for the card about due work that will not fit (ADR 0264).
        if crate::due_fit::is_due_card(&transaction, id)? {
            return Err(TaskStoreError::DueCardIsSwarms);
        }
        let updated = transaction.execute(
            "UPDATE decision_requests SET state = 'withdrawn', withdrawn_at = unixepoch(),
             withdrawn_by_worker_id = ?2, withdrawal_reason = ?3, updated_at = unixepoch()
             WHERE id = ?1 AND state = 'pending'",
            params![id.to_string(), actor.to_string(), reason],
        )?;
        if updated == 0 {
            let duplicate: bool = transaction.query_row(
                "SELECT state = 'withdrawn' AND withdrawn_by_worker_id = ?2 AND withdrawal_reason = ?3
                 FROM decision_requests WHERE id = ?1",
                params![id.to_string(), actor.to_string(), reason], |row| row.get(0),
            )?;
            if !duplicate {
                return Err(TaskStoreError::DecisionAlreadyResolved);
            }
        } else {
            crate::decision_clarification::cancel_queued(&transaction, id)?;
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
            insert_control_room_event(&transaction, ControlRoomEventKind::TasksChanged)?;
        }
        transaction.commit()?;
        drop(connection);
        self.get_decision_request(id)
    }

    /// Records that a resolved decision was replaced, leaving its answer intact.
    ///
    /// ⚠️ NOTHING THE OPERATOR WROTE IS TOUCHED. `state` stays `resolved`;
    /// `resolution_action` and `resolution_answers` are not in the UPDATE at
    /// all. That is the whole difference between this and withdrawal, and it is
    /// the reason withdrawal was not simply un-gated: a resolved decision read
    /// from this store is first-party operator evidence, and an agent must not
    /// be able to make one stop reading as resolved. Someone may already have
    /// acted on it, and their authority has to remain auditable afterwards.
    ///
    /// Authority to record it is the SAME rule as withdrawal — the requesting
    /// worker or Queen — rather than a new surface. The accepted tradeoff is
    /// that Queen can declare the operator's own answer stale without asking;
    /// the alternative costs the operator a round-trip on every mis-framed card.
    ///
    /// # Errors
    /// Rejects foreign actors, unresolved subjects, absent replacements, and
    /// any pointer that would make the chain loop.
    pub fn supersede_decision_request(
        &self,
        id: DecisionRequestId,
        superseding: DecisionRequestId,
        actor: WorkerId,
        reason: &str,
    ) -> Result<DecisionRequest, TaskStoreError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > MAX_RESOLUTION_NOTE_BYTES {
            return Err(TaskStoreError::InvalidDecisionResolution);
        }
        // A POINTER TO NOTHING IS THE PROSE WORKAROUND WITH EXTRA STEPS, which
        // is the complaint this exists to answer. Self-reference is the
        // degenerate cycle and is caught here rather than by the walk below.
        if id == superseding {
            return Err(TaskStoreError::DecisionSupersessionCycle);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let allowed: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             JOIN worker_profiles w ON w.id = ?2 AND w.hive_id = d.hive_id
             WHERE d.id = ?1 AND (w.id = d.requesting_worker_id OR w.role = 'queen'))",
            params![id.to_string(), actor.to_string()],
            |row| row.get(0),
        )?;
        if !allowed {
            return Err(TaskStoreError::DecisionNotFound);
        }
        let replacement_exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             WHERE d.id = ?1)",
            params![superseding.to_string()],
            |row| row.get(0),
        )?;
        if !replacement_exists {
            return Err(TaskStoreError::DecisionNotFound);
        }
        let state: String = transaction.query_row(
            "SELECT state FROM decision_requests WHERE id = ?1",
            params![id.to_string()],
            |row| row.get(0),
        )?;
        if state != "resolved" {
            return Err(TaskStoreError::DecisionNotResolved);
        }
        // WALK FROM THE REPLACEMENT AND SEE WHETHER IT COMES BACK. Checking the
        // direct pointer alone would admit Z->Y->X->Z, which reads as a chain
        // and terminates nowhere.
        let loops: bool = transaction.query_row(
            "WITH RECURSIVE chain(node, depth) AS (
                 SELECT ?2, 1
                 UNION ALL
                 SELECT s.superseded_by, chain.depth + 1
                   FROM decision_requests s JOIN chain ON s.id = chain.node
                  WHERE s.superseded_by IS NOT NULL AND chain.depth < 64)
             SELECT EXISTS(SELECT 1 FROM chain WHERE node = ?1)",
            params![id.to_string(), superseding.to_string()],
            |row| row.get(0),
        )?;
        if loops {
            return Err(TaskStoreError::DecisionSupersessionCycle);
        }
        transaction.execute(
            "UPDATE decision_requests
                SET superseded_by = ?2, superseded_at = unixepoch(),
                    superseded_by_worker_id = ?3, supersession_reason = ?4,
                    updated_at = unixepoch()
              WHERE id = ?1",
            params![
                id.to_string(),
                superseding.to_string(),
                actor.to_string(),
                reason
            ],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        transaction.commit()?;
        drop(connection);
        self.get_decision_request(id)
    }

    /// Undoes a supersession recorded in error, while that is still honest.
    ///
    /// ⚠️ ONLY WHILE THE REPLACEMENT IS UNANSWERED. Until then the superseded
    /// card is still authorising and nothing has changed hands, so removing the
    /// pointer costs nobody anything. Once the operator answers the
    /// replacement, un-marking would restore authority they have already
    /// replaced — so it is refused and the way back is a fresh card.
    ///
    /// # Errors
    /// Rejects foreign actors and any card whose replacement has resolved.
    pub fn clear_decision_supersession(
        &self,
        id: DecisionRequestId,
        actor: WorkerId,
    ) -> Result<DecisionRequest, TaskStoreError> {
        let current = self.get_decision_request(id)?;
        if current.superseded_by.is_none() {
            return Ok(current);
        }
        if current.supersession_effective {
            return Err(TaskStoreError::DecisionSupersessionEffective);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let allowed: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM decision_requests d
             JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
             JOIN worker_profiles w ON w.id = ?2 AND w.hive_id = d.hive_id
             WHERE d.id = ?1 AND (w.id = d.requesting_worker_id OR w.role = 'queen'))",
            params![id.to_string(), actor.to_string()],
            |row| row.get(0),
        )?;
        if !allowed {
            return Err(TaskStoreError::DecisionNotFound);
        }
        transaction.execute(
            "UPDATE decision_requests
                SET superseded_by = NULL, superseded_at = NULL,
                    superseded_by_worker_id = NULL, supersession_reason = NULL,
                    updated_at = unixepoch()
              WHERE id = ?1",
            params![id.to_string()],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        transaction.commit()?;
        drop(connection);
        self.get_decision_request(id)
    }

    /// Lists the bounded local-Hive inbox with pending and time-sensitive work first.
    ///
    /// # Errors
    /// Returns a database or persisted-data integrity error.
    pub fn list_decision_requests(&self) -> Result<Vec<DecisionRequest>, TaskStoreError> {
        self.list_scoped_decisions(None)
    }

    /// Lists a worker's requests and rulings on its assigned work before capping
    /// results, so unrelated Hive history cannot hide its operator instructions.
    ///
    /// # Errors
    /// Returns database or persisted-data integrity failures.
    pub fn list_worker_decision_requests(
        &self,
        worker_id: WorkerId,
    ) -> Result<Vec<DecisionRequest>, TaskStoreError> {
        self.list_scoped_decisions(Some(worker_id))
    }

    /// One page of the decision index an agent reads (ADR 0145): every pending
    /// decision in scope, then `settled_limit` settled ones from
    /// `settled_offset`, the one last settled first, and how many of each the
    /// scope holds. `worker_id` None is Queen's scope, the whole Hive.
    ///
    /// ⚠️ PENDING IS NEVER PAGED. An unanswered request is what the index is
    /// for, so every page carries all of them; admission already bounds them
    /// to [`MAX_PENDING_DECISIONS`]. Only settled history is paged.
    ///
    /// # Errors
    /// Returns a database or persisted-data integrity error.
    pub fn decision_index_page(
        &self,
        worker_id: Option<WorkerId>,
        settled_offset: i64,
        settled_limit: i64,
    ) -> Result<DecisionIndexPage, TaskStoreError> {
        let connection = self.connection()?;
        let worker = worker_id.map(|id| id.to_string());
        let pending = read_decisions(
            &connection,
            &pending_index_sql(),
            params![MAX_PENDING_DECISIONS, worker],
        )?;
        let settled = read_decisions(
            &connection,
            &settled_index_sql(),
            params![settled_limit, worker, settled_offset],
        )?;
        // ⚠️ THE TOTAL IS THE SCOPE, NOT THE PAGE. A listing once reported its
        // returned length as its count, and a caller published ratios off
        // "200 decisions" against a store holding 305.
        // The scope names its worker as `?2`, so `?1` is bound and unused here.
        let settled_total: i64 = connection.query_row(
            &format!("SELECT COUNT(*) {DECISION_SCOPE} AND d.state <> 'pending'"),
            params![Option::<i64>::None, worker],
            |row| row.get(0),
        )?;
        Ok(DecisionIndexPage {
            pending,
            settled,
            settled_total: usize::try_from(settled_total).unwrap_or(usize::MAX),
        })
    }

    /// This Hive's raises carrying exactly `title`, pending first and then
    /// newest, at most [`MAX_DECISION_RESULTS`].
    ///
    /// # Errors
    /// Returns a database or persisted-data integrity error.
    pub fn raises_titled(&self, title: &str) -> Result<Vec<RaiseRecord>, TaskStoreError> {
        self.raise_records("d.title = ?1", title)
    }

    /// This Hive's raises with an evidence line that starts with `prefix`,
    /// pending first and then newest, at most [`MAX_DECISION_RESULTS`].
    ///
    /// # Errors
    /// Returns a database or persisted-data integrity error.
    pub fn raises_with_evidence_line(
        &self,
        prefix: &str,
    ) -> Result<Vec<RaiseRecord>, TaskStoreError> {
        self.raise_records(
            "(substr(d.evidence, 1, length(?1)) = ?1 OR instr(d.evidence, char(10) || ?1) > 0)",
            prefix,
        )
    }

    fn raise_records(
        &self,
        matching: &'static str,
        value: &str,
    ) -> Result<Vec<RaiseRecord>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(&format!(
            "SELECT d.id, d.requesting_worker_id, d.state, d.evidence
               FROM decision_requests d
               JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
              WHERE {matching}
              ORDER BY d.state = 'pending' DESC, d.created_at DESC, d.id DESC
              LIMIT ?2"
        ))?;
        statement
            .query_map(params![value, MAX_DECISION_RESULTS], |row| {
                Ok(RaiseRecord {
                    id: parse_id(&row.get::<_, String>(0)?)?,
                    requesting_worker_id: parse_id(&row.get::<_, String>(1)?)?,
                    state: DecisionRequestState::from_str(&row.get::<_, String>(2)?)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?,
                    evidence: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    fn list_scoped_decisions(
        &self,
        worker_id: Option<WorkerId>,
    ) -> Result<Vec<DecisionRequest>, TaskStoreError> {
        let connection = self.connection()?;
        read_decisions(
            &connection,
            &decision_inbox_sql(),
            params![
                MAX_DECISION_RESULTS,
                worker_id.map(|id| id.to_string()),
                Option::<String>::None
            ],
        )
        .map_err(Into::into)
    }

    /// Answers an interview and delivers the answers to the worker that asked.
    ///
    /// Every declared question must carry an answer. A worker holding its
    /// session on an interview is waiting for the whole set, and resuming it
    /// with half of one would give it an incomplete picture and no way to ask
    /// the rest without opening a second record.
    ///
    /// An answer is not restricted to the offered options. An answer that
    /// matches none of them is the most informative kind — it is the case the
    /// asker failed to guess, which is the reason interviews exist — so it is
    /// stored as given.
    ///
    /// # Errors
    /// Returns `DecisionNotFound`, `DecisionAlreadyResolved`,
    /// `IncompleteDecisionAnswers`, or a database error.
    pub fn answer_decision_request(
        &self,
        id: DecisionRequestId,
        answers: &BTreeMap<String, Vec<String>>,
        note: &str,
        surface: &str,
    ) -> Result<DecisionRequest, TaskStoreError> {
        self.answer_decision_request_from_snapshot(id, answers, note, surface, None)
    }

    /// Checks the rendered questions inside the answer transaction. A stale or
    /// absent rich-question snapshot cannot resolve, queue a reply, or wake work.
    ///
    /// # Errors
    /// Rejects stale snapshots, invalid answers, resolved requests and storage failures.
    pub fn answer_decision_request_from_snapshot(
        &self,
        id: DecisionRequestId,
        answers: &BTreeMap<String, Vec<String>>,
        note: &str,
        surface: &str,
        displayed: Option<&[DecisionQuestion]>,
    ) -> Result<DecisionRequest, TaskStoreError> {
        self.answer_decision_request_with_images(id, answers, note, surface, displayed, &[])
    }

    /// Answers like `answer_decision_request_from_snapshot`, recording the
    /// images the operator sent with it in the same transaction (ADR 0174).
    ///
    /// # Errors
    /// Rejects what that refuses, and too many or unusable images, or a full
    /// image store.
    pub fn answer_decision_request_with_images(
        &self,
        id: DecisionRequestId,
        answers: &BTreeMap<String, Vec<String>>,
        note: &str,
        surface: &str,
        displayed: Option<&[DecisionQuestion]>,
        images: &[crate::NewDecisionImage],
    ) -> Result<DecisionRequest, TaskStoreError> {
        if note.len() > MAX_RESOLUTION_NOTE_BYTES || surface.len() > MAX_RESOLUTION_SURFACE_BYTES {
            return Err(TaskStoreError::InvalidDecisionResolution);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let (state, declared): (String, String) = transaction
            .query_row(
                "SELECT d.state, d.questions FROM decision_requests d
                 JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
                 WHERE d.id = ?1",
                [id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(TaskStoreError::DecisionNotFound)?;
        if state != "pending" {
            return Err(TaskStoreError::DecisionAlreadyResolved);
        }
        let declared: Vec<DecisionQuestion> = serde_json::from_str(&declared)
            .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
        if !valid_decision_questions(&declared) {
            return Err(TaskStoreError::IntegrityFailure(
                "stored decision question shape is invalid".into(),
            ));
        }
        if !swarm_domain::displayed_decision_questions_match(&declared, displayed) {
            return Err(TaskStoreError::DecisionQuestionSnapshotMismatch);
        }
        if declared.is_empty() {
            // A record with no questions is a ruling, and its buttons are the
            // asker's guesses. When none of them is the operator's answer, the
            // answer is still the operator's to give: the alternative is
            // pressing a wrong button or dismissing, and both lose it.
            //
            // Exactly one free answer, under a reserved key, so a ruling
            // answered in words carries the same shape as an interview and
            // reaches the worker through the same delivery.
            let spoken = answers.get(OPERATOR_ANSWER_HEADER);
            if answers.len() != 1
                || !spoken.is_some_and(|given| given.iter().any(|value| !value.trim().is_empty()))
            {
                return Err(TaskStoreError::InvalidDecisionResolution);
            }
            crate::decision_images::attach(
                &transaction,
                id,
                None,
                images,
                crate::decision_images::now(),
            )?;
            record_answers(transaction, id, answers, note, surface)?;
            drop(connection);
            return self.get_decision_request(id);
        }
        let answered_every_question = declared.iter().all(|question| {
            answers
                .get(&question.header)
                .is_some_and(|given| given.iter().any(|value| !value.trim().is_empty()))
        });
        if !answered_every_question || answers.len() != declared.len() {
            return Err(TaskStoreError::IncompleteDecisionAnswers);
        }
        crate::decision_images::attach(
            &transaction,
            id,
            None,
            images,
            crate::decision_images::now(),
        )?;
        record_answers(transaction, id, answers, note, surface)?;
        drop(connection);
        self.get_decision_request(id)
    }

    /// Resolves a pending local-Hive request using one of its declared actions.
    ///
    /// # Errors
    /// Returns an identity, state, validation, integrity, or database error.
    pub fn resolve_decision_request(
        &self,
        id: DecisionRequestId,
        action: &str,
        note: &str,
        surface: &str,
    ) -> Result<DecisionRequest, TaskStoreError> {
        self.resolve_decision_request_with_images(id, action, note, surface, &[])
    }

    /// Resolves like `resolve_decision_request`, recording the images the
    /// operator sent with it in the same transaction (ADR 0174).
    ///
    /// # Errors
    /// Rejects what that refuses, and too many or unusable images, or a full
    /// image store.
    pub fn resolve_decision_request_with_images(
        &self,
        id: DecisionRequestId,
        action: &str,
        note: &str,
        surface: &str,
        images: &[crate::NewDecisionImage],
    ) -> Result<DecisionRequest, TaskStoreError> {
        self.resolve_with_action(id, action, note, surface, images, None)
    }

    /// Resolves a pending approval card with the button the operator chose at
    /// its own question in the requesting worker's terminal (ADR 0307).
    ///
    /// The worker already holds the answer, so the delivery is recorded as
    /// delivered into that session and nothing is typed into it later. Checked
    /// in the same transaction: the card is this worker's, the session is its
    /// live one, and the card is a plain approval card. A card that asks
    /// questions settles through its answers (ADR 0134); a command or order
    /// card is pressed on the card, never in a terminal.
    ///
    /// # Errors
    /// Rejects what `resolve_decision_request` rejects, a card or session that
    /// is not this worker's, and a card that is not a plain approval card.
    pub fn resolve_decision_action_from_terminal(
        &self,
        id: DecisionRequestId,
        worker: WorkerId,
        session: WorkerSessionId,
        action: &str,
        note: &str,
    ) -> Result<DecisionRequest, TaskStoreError> {
        self.resolve_with_action(
            id,
            action,
            note,
            "verified_terminal",
            &[],
            Some((worker, session)),
        )
    }

    fn resolve_with_action(
        &self,
        id: DecisionRequestId,
        action: &str,
        note: &str,
        surface: &str,
        images: &[crate::NewDecisionImage],
        consumed: Option<(WorkerId, WorkerSessionId)>,
    ) -> Result<DecisionRequest, TaskStoreError> {
        if action.is_empty()
            || action.len() > MAX_ACTION_BYTES
            || note.len() > MAX_RESOLUTION_NOTE_BYTES
            || surface.len() > MAX_RESOLUTION_SURFACE_BYTES
        {
            return Err(TaskStoreError::InvalidDecisionResolution);
        }
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let (state, actions, questions): (String, String, String) = transaction
            .query_row(
                "SELECT d.state, d.allowed_actions, d.questions FROM decision_requests d
                 JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
                 WHERE d.id = ?1",
                [id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or(TaskStoreError::DecisionNotFound)?;
        if state != "pending" {
            return Err(TaskStoreError::DecisionAlreadyResolved);
        }
        // An interview offers no actions, so the only resolution this path can
        // carry for one is a dismissal — and a dismissal without a note is the
        // failure this whole shape exists to stop. "Hold, I will deal with it
        // later" and "stop asking me about this" were recorded identically, and
        // the asker had to collapse both into changing nothing.
        if questions != "[]" {
            if action != OPERATOR_DISMISS_ACTION {
                return Err(TaskStoreError::InvalidDecisionResolution);
            }
            if note.trim().is_empty() {
                return Err(TaskStoreError::DismissedInterviewNeedsReason);
            }
        }
        if let Some((worker, session)) = consumed {
            admit_terminal_choice(&transaction, id, worker, session, &questions, action)?;
        }
        let actions: Vec<String> = serde_json::from_str(&actions)
            .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
        // The model controls the proposed actions, but it must never control
        // whether the operator can decline the request altogether. Dismissal
        // records a durable resolution and reports it back to the requester;
        // it does not execute any proposed action.
        if action != OPERATOR_DISMISS_ACTION && !actions.iter().any(|candidate| candidate == action)
        {
            return Err(TaskStoreError::InvalidDecisionResolution);
        }
        let updated = transaction.execute(
            "UPDATE decision_requests SET
                 state = 'resolved', resolution_action = ?2, resolution_note = ?3,
                 resolution_surface = ?4,
                 resolved_by_operator_id = (
                     SELECT h.operator_id FROM local_hive_identity l
                     JOIN hives h ON h.id = l.hive_id WHERE l.singleton = 1
                 ),
                 resolved_at = unixepoch(), updated_at = unixepoch()
             WHERE id = ?1 AND state = 'pending'",
            params![id.to_string(), action, note, surface],
        )?;
        if updated != 1 {
            return Err(TaskStoreError::DecisionAlreadyResolved);
        }
        crate::decision_images::attach(
            &transaction,
            id,
            None,
            images,
            crate::decision_images::now(),
        )?;
        clear_waits_in_its_place(&transaction, id, &what_they_did(action), note)?;
        // The grant, and the whole safety of it is that this is an EQUALITY
        // check rather than a reading of the operator's prose. It fires only
        // when they pressed the button naming the exact command, so what they
        // authorised and what becomes runnable cannot drift apart.
        //
        // A decision with no task grants nothing: a grant dies with its task,
        // and one with nothing to die with would be a standing rule.
        let requested: Option<String> = transaction
            .query_row(
                "SELECT requested_command FROM decision_requests WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        if requested.is_some() && action == GRANT_COMMAND_ACTION {
            // The label is rebuilt from the STORED command and compared to what
            // the operator chose. An earlier version of this compared
            // resolution_action to the action being written, which is the same
            // string by construction and would therefore have granted on ANY
            // resolution -- including a refusal.
            mint_command_grant(&transaction, id)?;
        }
        // ⚠️ THE PARK, AND IT FIRES ONLY ON THE OPERATOR'S OWN CHOICE. Same
        // shape as the grant above and for the same reason: an EQUALITY check
        // against a label the operator pressed. Its wording is read only to
        // tell "I ran it", which is the park and its Done in one press
        // (ADR 0329). The
        // requesting worker marked which options mean "I will do this myself",
        // but marking alone parks nothing -- so a worker cannot park its own
        // task and cannot silence its own stale-work attention.
        //
        // WHY THIS EXISTS: NextMoveOwner::derive reads a task as the operator's
        // only while a decision is PENDING, so answering handed the task back to
        // a worker that could not act. Measured 2026-09-20 on task 01a0bd40:
        // decision 01a0bd43 resolved 12:39:21Z with "File it now in Play
        // Console", every remaining step operator-only and verified
        // API-unreachable, and six hours later it was still Active and firing
        // stale_owned_work_attention -- one of the two live recovery
        // obligations forcing EVERY Queen run to Incomplete.
        let handed_back = park_or_hand_back(&transaction, id, action, note)?;
        // ADR 0247: the same equality check, on the order card's own button.
        crate::operator_orders::record_when_pressed(
            &transaction,
            id,
            action,
            crate::decision_images::now(),
        )?;
        crate::decision_clarification::cancel_queued(&transaction, id)?;
        // A choice made in the requesting worker's own terminal is already
        // there: recorded as delivered, never typed in again (ADR 0307).
        transaction.execute(
            "INSERT INTO decision_deliveries (decision_id, worker_id, state, session_id, delivered_at)
             SELECT id, requesting_worker_id,
                    CASE WHEN ?2 IS NULL THEN 'queued' ELSE 'delivered' END,
                    ?2, CASE WHEN ?2 IS NULL THEN NULL ELSE unixepoch() END
             FROM decision_requests WHERE id = ?1",
            params![id.to_string(), consumed.map(|value| value.1.to_string())],
        )?;
        insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        settle_work_it_stops(&transaction, id, action, note)?;
        transaction.commit()?;
        drop(connection);
        if handed_back {
            // The answer is recorded, so this never fails it. The coordination
            // pass brings back what this cannot, and says why.
            let _ = self.resume_cleared_waits(crate::decision_images::now());
        }
        self.get_decision_request(id)
    }

    /// The live grant that would let this worker run exactly `command`.
    ///
    /// Read, not spent: the caller checks the script against its hash first and
    /// then spends it with `spend_command_grant` (ADR 0129). `None` means no
    /// live grant has this exact text, and the command goes through the
    /// worker's permission checks as before.
    ///
    /// ⚠️ THE TEXT MUST BE IDENTICAL, byte for byte. A settings rule was the
    /// first carrier and it was not exact: Claude reads a `*` in a rule as a
    /// wildcard, so granting `rm build/*` allowed every command starting
    /// `rm build/`. Equality in SQL has no such reading.
    ///
    /// Live means unspent, with its task still on the board, in the session
    /// that asked: a grant that outlives either is the standing rule the
    /// operator refused.
    ///
    /// # Errors
    /// Returns an error when the query fails.
    pub fn live_command_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
    ) -> Result<Option<LiveCommandGrant>, TaskStoreError> {
        self.live_grant(worker_id, command, false)
    }

    /// A live grant for exactly `command` that the operator pressed, never one
    /// Queen granted (ADR 0158) and never one her GO allowed (ADR 0203): a merge of someone else's pull request in the
    /// operator's own public repository runs only on the operator's own
    /// decision, whatever Queen says (ADR 0179).
    ///
    /// # Errors
    /// Returns an error when the query fails.
    pub fn live_operator_command_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
    ) -> Result<Option<LiveCommandGrant>, TaskStoreError> {
        self.live_grant(worker_id, command, true)
    }

    fn live_grant(
        &self,
        worker_id: WorkerId,
        command: &str,
        operator_only: bool,
    ) -> Result<Option<LiveCommandGrant>, TaskStoreError> {
        let connection = self.connection()?;
        let grant = connection
            .query_row(
                &format!(
                    "SELECT g.decision_id, g.script_path, g.script_sha256
                     FROM decision_command_grants g
                     WHERE g.worker_id = ?1 AND g.command = ?2 AND {LIVE_GRANT}
                       AND {UNDO_MAY_RUN}
                       AND (?3 = 0 OR NOT EXISTS (
                           SELECT 1 FROM decision_requests d
                           WHERE d.id = g.decision_id AND d.granted_by_queen IS NOT NULL))
                     ORDER BY g.created_at, g.decision_id
                     LIMIT 1"
                ),
                params![worker_id.to_string(), command, operator_only],
                |row| {
                    let decision_id = parse_id(&row.get::<_, String>(0)?)?;
                    let script = row
                        .get::<_, Option<String>>(1)?
                        .zip(row.get::<_, Option<String>>(2)?)
                        .map(|(path, sha256)| swarm_domain::RequestedScript { path, sha256 });
                    Ok(LiveCommandGrant {
                        source: CommandGrantSource::Card(decision_id),
                        script,
                    })
                },
            )
            .optional()?;
        if grant.is_some() || operator_only {
            return Ok(grant);
        }
        // Queen's GO allowed it (ADR 0203). The same liveness as a card's
        // grant: unspent, its task on the board, in the session it named.
        let message: Option<String> = connection
            .query_row(
                &format!(
                    "SELECT g.message_id FROM queen_go_commands g
                     WHERE g.worker_id = ?1 AND g.command = ?2 AND {LIVE_GRANT}
                     ORDER BY g.created_at, g.message_id
                     LIMIT 1"
                ),
                params![worker_id.to_string(), command],
                |row| row.get(0),
            )
            .optional()?;
        Ok(message.map(|message| LiveCommandGrant {
            source: CommandGrantSource::QueenGo(message),
            script: None,
        }))
    }

    /// Spends one grant, if it is still live. False means another use spent
    /// it first, or its task or session ended meanwhile, so a grant can never
    /// run twice.
    ///
    /// # Errors
    /// Returns an error when the update fails.
    pub fn spend_command_grant(&self, source: &CommandGrantSource) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let spent = match source {
            CommandGrantSource::Card(decision_id) => connection.execute(
                &format!(
                    "UPDATE decision_command_grants AS g SET consumed_at = unixepoch()
                     WHERE g.decision_id = ?1 AND {LIVE_GRANT} AND {UNDO_MAY_RUN}"
                ),
                [decision_id.to_string()],
            )?,
            CommandGrantSource::QueenGo(message) => connection.execute(
                &format!(
                    "UPDATE queen_go_commands AS g SET consumed_at = unixepoch()
                     WHERE g.message_id = ?1 AND {LIVE_GRANT}"
                ),
                [message],
            )?,
        };
        Ok(spent == 1)
    }

    /// Atomically claims a bounded batch whose worker is running and not operator-engaged.
    ///
    /// # Errors
    /// Returns a persistence or integrity error.
    pub fn claim_decision_deliveries(
        &self,
        now: i64,
    ) -> Result<Vec<DecisionDispatch>, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let candidates = {
            let mut statement = transaction.prepare(&format!(
                "{DECISION_DISPATCH}
                 WHERE dd.state = 'queued'
                   AND NOT EXISTS (
                       SELECT 1 FROM worker_engagements e
                       WHERE e.worker_id = dd.worker_id AND e.expires_at > ?1
                   )
                 ORDER BY dd.updated_at, dd.decision_id
                 LIMIT ?2"
            ))?;
            statement
                .query_map(
                    params![now, MAX_DELIVERY_CLAIMS],
                    decision_dispatch_from_row,
                )?
                .collect::<Result<Vec<_>, _>>()?
        };
        for delivery in &candidates {
            let updated = transaction.execute(
                "UPDATE decision_deliveries SET state = 'dispatching', session_id = ?2,
                     attempts = attempts + 1, attempted_at = ?3, updated_at = ?3
                 WHERE decision_id = ?1 AND state = 'queued' AND attempts < ?4",
                params![
                    delivery.decision_id.to_string(),
                    delivery.session_id.to_string(),
                    now,
                    MAX_DELIVERY_ATTEMPTS,
                ],
            )?;
            if updated != 1 {
                return Err(TaskStoreError::IntegrityFailure(
                    "decision delivery claim lost atomic ownership".into(),
                ));
            }
        }
        // Claiming is internal ownership for the length of one write, as it
        // is for a briefing (ADR 0016). Publishing it made every open page
        // reload the board twice a pass for an answer held behind a busy
        // worker (ADR 0204); its delivery, failure or recovery publishes.
        transaction.commit()?;
        Ok(candidates)
    }

    /// Records an acknowledged delivery.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn complete_decision_delivery(
        &self,
        id: DecisionRequestId,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        self.finish_decision_delivery(id, now, None)
    }

    /// Records a definitive rejection for retry or a crash-ambiguous result as uncertain.
    ///
    /// # Errors
    /// Returns a persistence or integrity error.
    pub fn fail_decision_delivery(
        &self,
        id: DecisionRequestId,
        now: i64,
        failure: DecisionDeliveryFailure,
    ) -> Result<bool, TaskStoreError> {
        self.finish_decision_delivery(id, now, Some(failure))
    }

    /// Returns a claimed delivery to its durable queue without consuming an
    /// attempt when the provider is waiting for operator input.
    ///
    /// # Errors
    /// Returns a persistence or integrity error.
    pub fn defer_decision_delivery(
        &self,
        id: DecisionRequestId,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE decision_deliveries
             SET state = 'queued', attempts = MAX(attempts - 1, 0), updated_at = ?2
             WHERE decision_id = ?1 AND state = 'dispatching'",
            params![id.to_string(), now],
        )? == 1;
        // Back where the unpublished claim found it, so nothing a page shows
        // has changed (ADR 0016, ADR 0204).
        transaction.commit()?;
        Ok(changed)
    }

    /// The card deliveries whose arrival Swarm could not confirm, on sessions
    /// still running, newest first.
    ///
    /// Each may be Swarm's own text left unsent in its worker's prompt: on
    /// 2026-12-13, twice, the operator's view took a terminal between a card's
    /// paste and its Enter, the engine refused the Enter, and the text waited
    /// for the operator to press it. Task messages have been recovered from
    /// this since ADR 0173; cards now are too (ADR 0290). A terminal the
    /// operator is engaged in is left out, exactly as a delivery to it waits:
    /// what follows Swarm's text there may be theirs, half typed.
    ///
    /// # Errors
    /// Returns database failures, never an empty healthy result on a failed read.
    pub fn unconfirmed_decision_writes(
        &self,
        now: i64,
    ) -> Result<Vec<UnconfirmedDecisionWrite>, TaskStoreError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT d.decision_id, d.session_id, d.updated_at
             FROM decision_deliveries d
             JOIN worker_sessions s ON s.session_id = d.session_id AND s.ended_at IS NULL
             WHERE d.state = 'uncertain'
               AND NOT EXISTS(SELECT 1 FROM worker_engagements e
                 WHERE e.worker_id = s.worker_id AND e.expires_at > ?1)
             ORDER BY d.updated_at DESC, d.decision_id
             LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![now, UNCONFIRMED_DECISION_WRITE_ROW_LIMIT], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(decision, session, given_up_at)| {
                Ok(UnconfirmedDecisionWrite {
                    decision_id: parse_id(&decision)?,
                    session_id: parse_id(&session)?,
                    given_up_at,
                })
            })
            .collect()
    }

    /// Records a card delivery Swarm found unsent in its worker's prompt and
    /// has just seen submitted. Only an uncertain delivery to that session
    /// changes; returns whether it did.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn settle_unconfirmed_decision_write(
        &self,
        write: &UnconfirmedDecisionWrite,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE decision_deliveries SET state = 'delivered', delivered_at = ?3, updated_at = ?3
             WHERE decision_id = ?1 AND session_id = ?2 AND state = 'uncertain'",
            params![
                write.decision_id.to_string(),
                write.session_id.to_string(),
                now
            ],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    fn finish_decision_delivery(
        &self,
        id: DecisionRequestId,
        now: i64,
        failure: Option<DecisionDeliveryFailure>,
    ) -> Result<bool, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let (state, delivered_at) = match failure {
            None => ("delivered", Some(now)),
            Some(DecisionDeliveryFailure::Uncertain) => ("uncertain", None),
            Some(DecisionDeliveryFailure::Retryable) => {
                let attempts: i64 = transaction.query_row(
                    "SELECT attempts FROM decision_deliveries
                     WHERE decision_id = ?1 AND state = 'dispatching'",
                    [id.to_string()],
                    |row| row.get(0),
                )?;
                (
                    if attempts >= MAX_DELIVERY_ATTEMPTS {
                        "uncertain"
                    } else {
                        "queued"
                    },
                    None,
                )
            }
        };
        let changed = transaction.execute(
            "UPDATE decision_deliveries SET state = ?2, delivered_at = ?3, updated_at = ?4
             WHERE decision_id = ?1 AND state = 'dispatching'",
            params![id.to_string(), state, delivered_at, now],
        )? == 1;
        if changed {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    /// Converts crash-interrupted dispatches to an explicit non-retrying state.
    ///
    /// # Errors
    /// Returns a persistence error.
    pub fn recover_inflight_decision_deliveries(&self) -> Result<usize, TaskStoreError> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE decision_deliveries SET state = 'uncertain', updated_at = unixepoch()
             WHERE state = 'dispatching'",
            [],
        )?;
        if changed > 0 {
            insert_control_room_event(&transaction, ControlRoomEventKind::DecisionsChanged)?;
        }
        transaction.commit()?;
        Ok(changed)
    }
}

/// Writes an answered resolution and queues it back to the asking worker.
fn record_answers(
    transaction: rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    answers: &BTreeMap<String, Vec<String>>,
    note: &str,
    surface: &str,
) -> Result<(), TaskStoreError> {
    write_answer_resolution(&transaction, id, answers, note, surface, None)?;
    transaction.commit()?;
    Ok(())
}

/// ADR 0307: a choice made in a worker's terminal resolves only that worker's
/// own card of buttons, from its live session. A command card's grant and an
/// order card's record are pressed on the card, never in a terminal.
fn admit_terminal_choice(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    worker: WorkerId,
    session: WorkerSessionId,
    questions: &str,
    action: &str,
) -> Result<(), TaskStoreError> {
    let plain_and_its_own: bool = transaction.query_row(
        "SELECT d.requesting_worker_id = ?2
            AND d.requested_command IS NULL AND d.requested_script_path IS NULL
            AND NOT EXISTS(SELECT 1 FROM operator_order_cards o WHERE o.decision_id = d.id)
            AND EXISTS(SELECT 1 FROM worker_sessions s
                WHERE s.session_id = ?3 AND s.worker_id = ?2 AND s.ended_at IS NULL)
         FROM decision_requests d WHERE d.id = ?1",
        params![id.to_string(), worker.to_string(), session.to_string()],
        |row| row.get(0),
    )?;
    if plain_and_its_own && questions == "[]" && action != OPERATOR_DISMISS_ACTION {
        Ok(())
    } else {
        Err(TaskStoreError::InvalidDecisionResolution)
    }
}

/// What the operator did on a card of buttons, to complete "the operator …".
fn what_they_did(action: &str) -> String {
    if action == OPERATOR_DISMISS_ACTION {
        "dismissed it".to_owned()
    } else {
        format!("chose \"{action}\"")
    }
}

/// Clears the operator waits Needs you showed this card in place of, with
/// what the operator did on it (ADR 0255). `how` completes "the operator …".
fn clear_waits_in_its_place(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    how: &str,
    note: &str,
) -> Result<(), TaskStoreError> {
    let title: String = transaction.query_row(
        "SELECT title FROM decision_requests WHERE id = ?1",
        [id.to_string()],
        |row| row.get(0),
    )?;
    let note = note.trim();
    let answer = if note.is_empty() {
        format!("On the card \"{title}\", the operator {how}.")
    } else {
        format!("On the card \"{title}\", the operator {how}. Their note: {note}")
    };
    crate::task_waits::clear_operator_waits_answered_by(transaction, &id.to_string(), &answer)
}

pub(super) fn write_answer_resolution(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    answers: &BTreeMap<String, Vec<String>>,
    note: &str,
    surface: &str,
    consumed: Option<(WorkerId, WorkerSessionId)>,
) -> Result<(), TaskStoreError> {
    let recorded = serde_json::to_string(answers)
        .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
    let updated = transaction.execute(
        "UPDATE decision_requests SET
             state = 'resolved', resolution_action = 'answered',
             resolution_answers = ?2, resolution_note = ?3,
             resolution_surface = ?4,
             resolved_by_operator_id = (
                 SELECT h.operator_id FROM local_hive_identity l
                 JOIN hives h ON h.id = l.hive_id WHERE l.singleton = 1
             ),
             resolved_at = unixepoch(), updated_at = unixepoch()
         WHERE id = ?1 AND state = 'pending'",
        params![id.to_string(), recorded, note, surface],
    )?;
    if updated != 1 {
        return Err(TaskStoreError::DecisionAlreadyResolved);
    }
    clear_waits_in_its_place(
        transaction,
        id,
        "answered its questions, and the answers are on the card",
        note,
    )?;
    crate::decision_clarification::cancel_queued(transaction, id)?;
    transaction.execute(
        "INSERT INTO decision_deliveries (decision_id, worker_id, state, session_id, delivered_at)
         SELECT id, requesting_worker_id,
                CASE WHEN requesting_worker_id = ?2 THEN 'delivered' ELSE 'queued' END,
                CASE WHEN requesting_worker_id = ?2 THEN ?3 ELSE NULL END,
                CASE WHEN requesting_worker_id = ?2 THEN unixepoch() ELSE NULL END
         FROM decision_requests WHERE id = ?1",
        params![
            id.to_string(),
            consumed.map(|value| value.0.to_string()),
            consumed.map(|value| value.1.to_string())
        ],
    )?;
    insert_control_room_event(transaction, ControlRoomEventKind::DecisionsChanged)?;
    Ok(())
}

fn validate_new_request(request: &NewDecisionRequest<'_>) -> Result<(), TaskStoreError> {
    let content = [
        request.title,
        request.reason,
        request.risk,
        request.evidence,
        request.suggested_action,
    ];
    // The summary is what the operator reads first and, often, only. It is
    // required and tightly bounded because reason, risk and evidence are each
    // capped at ten thousand characters and routinely run to thousands — about
    // five thousand characters to read before a decision can be made. A cap
    // that generous invites the argument to stand in for the ask.
    if request.summary.trim().is_empty() || request.summary.len() > MAX_DECISION_SUMMARY_BYTES {
        return Err(TaskStoreError::InvalidDecisionSummary);
    }
    if request.title.is_empty()
        || request.reason.is_empty()
        || (!request.suggested_action.is_empty() && request.suggested_action.trim().is_empty())
        || request.title.len() > MAX_TITLE_BYTES
        || content[1..]
            .iter()
            .any(|value| value.len() > MAX_DETAIL_BYTES)
    {
        return Err(TaskStoreError::InvalidDecisionContent);
    }
    if let Some(command) = request.requested_command {
        return validate_command_request(request, command);
    }
    if request.requested_script.is_some() {
        return Err(TaskStoreError::InvalidCommandDecision);
    }
    // A record is either a ruling or an interview, never both. Permitting both
    // invites a record whose button says one thing and whose answers say
    // another, with no defined precedence between them.
    if !request.questions.is_empty() {
        if !request.allowed_actions.is_empty() {
            return Err(TaskStoreError::InvalidDecisionQuestions);
        }
        return validate_questions(request.questions);
    }
    let mut unique = HashSet::new();
    if request.allowed_actions.is_empty()
        || request.allowed_actions.len() > MAX_ACTIONS
        || request.allowed_actions.iter().any(|action| {
            action.is_empty() || action.len() > MAX_ACTION_BYTES || !unique.insert(action.as_str())
        })
    {
        return Err(TaskStoreError::InvalidDecisionActions);
    }
    // ⚠️ A SUBSET, CHECKED, because a marked label that matches nothing the
    // operator can press is a park that silently never fires. Refusing it at
    // authoring time is the only moment anyone is looking.
    if request.operator_actions.len() > request.allowed_actions.len()
        || request
            .operator_actions
            .iter()
            .any(|marked| !request.allowed_actions.contains(marked))
    {
        return Err(TaskStoreError::InvalidDecisionActions);
    }
    Ok(())
}

/// Whether any answer the card offers says something was lifted.
fn offers_a_lift(request: &NewDecisionRequest<'_>) -> bool {
    swarm_domain::claims_a_lift(request.suggested_action)
        || request
            .allowed_actions
            .iter()
            .any(|action| swarm_domain::claims_a_lift(action))
        || request
            .questions
            .iter()
            .flat_map(|question| &question.options)
            .any(|option| swarm_domain::claims_a_lift(option))
}

/// Files a command card carrying what its worker said of the operator's
/// reasons, as stored by `queen_grants::encode_reasons` (ADR 0158).
pub(crate) fn create_with_reasons(
    store: &TaskStore,
    request: &NewDecisionRequest<'_>,
    reasons: &str,
    undo_of: Option<DecisionRequestId>,
) -> Result<DecisionRequest, TaskStoreError> {
    create_with_reasons_option(store, request, Some(reasons), undo_of)
}

fn create_with_reasons_option(
    store: &TaskStore,
    request: &NewDecisionRequest<'_>,
    reasons: Option<&str>,
    undo_of: Option<DecisionRequestId>,
) -> Result<DecisionRequest, TaskStoreError> {
    validate_new_request(request)?;
    let id = DecisionRequestId::new();
    let mut connection = store.connection()?;
    let transaction = connection.transaction()?;
    // ADR 0288: pressing an answer records the answer and lifts nothing, so
    // while an order is in force no card offers one that says it was lifted.
    if offers_a_lift(request) {
        let now: i64 = transaction.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
        if crate::operator_orders::in_force_count(&transaction, now)? > 0 {
            return Err(TaskStoreError::CardClaimsALift);
        }
    }
    insert_decision_request(&transaction, request, id, reasons)?;
    if let Some(release) = undo_of {
        crate::undo_cards::tie(&transaction, id, release)?;
    }
    transaction.commit()?;
    drop(connection);
    store.get_decision_request(id)
}

/// Mints the grant a resolution with Swarm's grant button carries (ADR 0129),
/// whoever pressed it: the operator, or Queen while the operator lets her
/// (ADR 0158).
///
/// A decision with no task grants nothing: a grant dies with its task, and
/// one with nothing to die with is a standing rule. Nor does one whose task
/// has left the board, or whose asking session has ended: the grant is for
/// that task and the session that asked, and a later session would inherit a
/// permission it never requested. Either way the resolution is delivered as
/// "no grant was made", rather than as a grant that could never run.
pub(crate) fn mint_command_grant(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
) -> Result<(), TaskStoreError> {
    transaction.execute(
        "INSERT INTO decision_command_grants (
             decision_id, task_id, worker_id, command, script_path, script_sha256,
             session_id
         )
         SELECT d.id, d.task_id, d.requesting_worker_id, d.requested_command,
                d.requested_script_path, d.requested_script_sha256,
                d.requested_session_id
         FROM decision_requests d
         WHERE d.id = ?1
           AND EXISTS (SELECT 1 FROM tasks t WHERE t.id = d.task_id
                         AND t.removed_at IS NULL
                         AND t.state NOT IN ('completed','abandoned'))
           AND EXISTS (SELECT 1 FROM worker_sessions s
                       WHERE s.session_id = d.requested_session_id
                         AND s.ended_at IS NULL)",
        [id.to_string()],
    )?;
    Ok(())
}

/// Writes one validated request, its inbox event and its notifications.
///
/// `operator_reasons` is what a command card's worker said of the operator's
/// reasons (ADR 0158); `None` for every other request. A card that is Queen's
/// to grant notifies nobody here: it is not the operator's to answer.
/// Files a card whose every word Swarm wrote, for the worker named as
/// requesting it, inside the caller's transaction (ADR 0205). Validated and
/// stored exactly as a worker's card, so the operator's answer reaches that
/// worker the ordinary way.
pub(crate) fn insert_swarm_card(
    transaction: &rusqlite::Transaction<'_>,
    request: &NewDecisionRequest<'_>,
) -> Result<DecisionRequestId, TaskStoreError> {
    validate_new_request(request)?;
    let id = DecisionRequestId::new();
    insert_decision_request(transaction, request, id, None)?;
    Ok(id)
}

fn insert_decision_request(
    transaction: &rusqlite::Transaction<'_>,
    request: &NewDecisionRequest<'_>,
    id: DecisionRequestId,
    operator_reasons: Option<&str>,
) -> Result<(), TaskStoreError> {
    let questions = serde_json::to_string(request.questions)
        .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
    let operator_actions = serde_json::to_string(request.operator_actions)
        .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
    // SWARM APPENDS THE GRANT BUTTON, never the caller. If a worker could
    // supply the label that mints a grant, the exact-match check below would
    // be checking a string the worker chose — which is not a check.
    let mut offered = request.allowed_actions.to_vec();
    if request.requested_command.is_some() {
        let label = GRANT_COMMAND_ACTION.to_owned();
        if !offered.contains(&label) {
            offered.push(label);
        }
    }
    let actions = serde_json::to_string(&offered)
        .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
    let now: i64 = transaction.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
    if request.deadline.is_some_and(|deadline| deadline <= now) {
        return Err(TaskStoreError::InvalidDecisionDeadline);
    }
    // ⚠️ AN ALLOW THAT ALLOWED NOTHING (ADR 0148). On 2026-11-03 two command
    // cards were filed 23 and 77 minutes after their task completed. The
    // operator pressed Allow on both six hours later, the resolve correctly
    // made no grant for closed work, and the worker asked again for one.
    // Refused here, the worker hears it at once and asks on the open task.
    if request.requested_command.is_some()
        && let Some(task_id) = request.task_id
        && transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE id = ?1
                 AND (removed_at IS NOT NULL OR state IN ('completed','abandoned')))",
            [task_id.to_string()],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(TaskStoreError::CommandRequestTaskClosed);
    }
    let pending: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM decision_requests d
         JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
         WHERE d.state = 'pending'",
        [],
        |row| row.get(0),
    )?;
    if pending >= MAX_PENDING_DECISIONS {
        return Err(TaskStoreError::DecisionInboxFull);
    }
    let script = request.requested_script.map(|filed| &filed.script);
    let snapshot = request.requested_script.map(|filed| &filed.snapshot);
    let inserted = transaction.execute(
        "INSERT INTO decision_requests (
            id, hive_id, requesting_worker_id, task_id, kind, urgency, title, reason,
            risk, evidence, suggested_action, allowed_actions, deadline, questions,
            summary, requested_command, operator_action_labels,
            requested_script_path, requested_script_sha256, requested_session_id,
            operator_reasons, requested_script_text, requested_script_withheld
         )
         SELECT ?1, w.hive_id, w.id, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18,
                CASE WHEN ?15 IS NOT NULL THEN (
                    SELECT s.session_id FROM worker_sessions s
                    WHERE s.worker_id = w.id AND s.ended_at IS NULL
                ) END,
                CASE WHEN ?15 IS NOT NULL THEN ?19 END, ?20, ?21
         FROM worker_profiles w
         JOIN local_hive_identity l ON l.hive_id = w.hive_id AND l.singleton = 1
         WHERE w.id = ?2
           AND (?3 IS NULL OR EXISTS (
               SELECT 1 FROM tasks t WHERE t.id = ?3 AND t.hive_id = w.hive_id
           ))",
        params![
            id.to_string(),
            request.requesting_worker_id.to_string(),
            request.task_id.map(|value| value.to_string()),
            request.kind.to_string(),
            request.urgency.to_string(),
            request.title,
            request.reason,
            request.risk,
            request.evidence,
            request.suggested_action,
            actions,
            request.deadline,
            questions,
            request.summary,
            request.requested_command,
            operator_actions,
            script.map(|script| script.path.as_str()),
            script.map(|script| script.sha256.as_str()),
            operator_reasons,
            snapshot.and_then(|kept| kept.text.as_deref()),
            snapshot.and_then(|kept| kept.withheld.as_deref()),
        ],
    )?;
    if inserted == 0 {
        return Err(TaskStoreError::WorkerNotFound);
    }
    insert_control_room_event(transaction, ControlRoomEventKind::DecisionsChanged)?;
    if !crate::queen_grants::is_queen_card(transaction, id)? {
        super::notifications::enqueue_decision_notifications(
            transaction,
            id,
            request.urgency,
            now,
        )?;
    }
    Ok(())
}

/// What a command card taken down with its task says, to the operator and to
/// the worker that asked.
const CLOSED_TASK_WITHDRAWAL: &str = "Swarm withdrew this because its task closed. \
     A command can be allowed only on an open task, so an Allow here could not have let it run. \
     If it is still needed, ask on the open task it is for.";

/// What a command card taken down with the session that asked says.
const ENDED_SESSION_WITHDRAWAL: &str = "Swarm withdrew this because the session that asked \
     has ended. A command can be allowed only in the session that asked for it, so an Allow here \
     could not have let it run. If it is still needed, the worker asks again.";

/// Takes a closing task's waiting command cards down, in the closing
/// transaction (ADR 0148).
///
/// ⚠️ EVERY WRITE THAT CLOSES A TASK CALLS THIS: the lifecycle transition, the
/// release settle, the Jira sync and removal. A grant dies with its task, so a
/// card left up would wait for an Allow that grants nothing.
///
/// Other cards on the task stay. A question about closed work can still have
/// an answer; only a command card is certain to be pressed for nothing.
pub(super) fn withdraw_command_requests_of_closed_task(
    transaction: &rusqlite::Transaction<'_>,
    task_id: TaskId,
) -> rusqlite::Result<usize> {
    withdraw_ungrantable(
        transaction,
        "task_id",
        &task_id.to_string(),
        CLOSED_TASK_WITHDRAWAL,
    )
}

/// Takes an ending session's waiting command cards down, in the transaction
/// that ends it (ADR 0148).
///
/// ⚠️ EVERY WRITE THAT ENDS A SESSION CALLS THIS: release, a terminal missing
/// from the host, and a continuation handing over to a successor. A grant
/// belongs to the session that asked (ADR 0129), and a later session never
/// inherits it, so a card left up would wait for an Allow that grants nothing.
/// Measured on 2026-10-31: a session ended 70 seconds before the operator
/// pressed Allow on its card.
pub(super) fn withdraw_command_requests_of_ended_session(
    transaction: &rusqlite::Transaction<'_>,
    session_id: WorkerSessionId,
) -> rusqlite::Result<usize> {
    withdraw_ungrantable(
        transaction,
        "requested_session_id",
        &session_id.to_string(),
        ENDED_SESSION_WITHDRAWAL,
    )
}

/// Withdraws the pending command cards whose `column` is `value`, saying why.
///
/// Withdrawn, not resolved: the operator decided nothing, and the card says why
/// it went. `column` is one of the two fixed names above, never caller text.
fn withdraw_ungrantable(
    transaction: &rusqlite::Transaction<'_>,
    column: &'static str,
    value: &str,
    reason: &str,
) -> rusqlite::Result<usize> {
    let ids = transaction
        .prepare(&format!(
            "SELECT id FROM decision_requests
             WHERE {column} = ?1 AND state = 'pending' AND requested_command IS NOT NULL"
        ))?
        .query_map([value], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for id in &ids {
        transaction.execute(
            "UPDATE decision_requests SET state = 'withdrawn', withdrawn_at = unixepoch(),
                 withdrawal_reason = ?2, updated_at = unixepoch()
             WHERE id = ?1 AND state = 'pending'",
            params![id, reason],
        )?;
        crate::decision_clarification::cancel_queued(transaction, parse_id(id)?)?;
    }
    if !ids.is_empty() {
        insert_control_room_event(transaction, ControlRoomEventKind::DecisionsChanged)?;
    }
    Ok(ids.len())
}

/// A request to run a command offers one affirmative answer: Swarm's grant.
///
/// ⚠️ WORKER-WRITTEN BUTTONS ARE WHY APPROVALS GRANTED NOTHING. A ruling had to
/// offer at least one action, so a worker asking for a command wrote its own
/// "Grant permission to run it" beside Swarm's grant. Measured on the operator's
/// Hive on 2026-10-28: of 29 requests carrying a command, 25 were resolved by
/// pressing a button the worker wrote and one was an interview answered in
/// words. Neither records a grant. One grant was ever recorded.
///
/// So such a request carries no buttons, no questions and no worker
/// recommendation other than the grant itself. The operator can grant, decline
/// or answer in their own words; only the grant lets the command run, and the
/// worker is told which happened. It also needs a task, because a grant ends
/// when its task leaves the board and one with no task would never end.
///
/// The command must read exactly as it runs, so control and invisible
/// characters that make the card show different text are refused. A script it
/// runs is named by an absolute path, on one line, beside the lowercase hex
/// sha256 Swarm took of it.
fn validate_command_request(
    request: &NewDecisionRequest<'_>,
    command: &str,
) -> Result<(), TaskStoreError> {
    let readable = !command.trim().is_empty()
        && command.len() <= MAX_COMMAND_BYTES
        && !command.chars().any(hides_command_text)
        && request.requested_script.is_none_or(|filed| {
            let script = &filed.script;
            filed.snapshot.is_valid()
                && script.path.starts_with('/')
                && script.path.len() <= MAX_SCRIPT_PATH_BYTES
                && !script
                    .path
                    .chars()
                    .any(|character| character == '\n' || hides_command_text(character))
                && script.sha256.len() == 64
                && script
                    .sha256
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
    let grant_only = request.allowed_actions.is_empty()
        && request.operator_actions.is_empty()
        && request.questions.is_empty()
        && (request.suggested_action.is_empty()
            || request.suggested_action == GRANT_COMMAND_ACTION);
    if readable && grant_only && request.task_id.is_some() {
        Ok(())
    } else {
        Err(TaskStoreError::InvalidCommandDecision)
    }
}

/// Characters that would make the command the operator reads differ from the
/// one that runs: terminal controls, and the zero-width and bidirectional
/// marks that hide or reorder text. Newlines and tabs are shown as they are.
#[must_use]
pub fn hides_command_text(character: char) -> bool {
    (character.is_control() && !matches!(character, '\n' | '\t'))
        || matches!(
            character,
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
        )
}

/// Settles the blocked work this answer stops (ADR 0281), so far as it can.
///
/// ⚠️ A FAILURE HERE NEVER UNDOES THE OPERATOR'S ANSWER. It is undone on its
/// own, in a savepoint. The work then goes back to the queue as it does after
/// any other answer, and the application says so in the log.
fn settle_work_it_stops(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    action: &str,
    note: &str,
) -> Result<(), TaskStoreError> {
    transaction.execute_batch("SAVEPOINT settle_work_it_stops")?;
    let settled = crate::parked_answers::settle_in_the_answer(
        transaction,
        &crate::parked_answers::Answered { id, action, note },
    );
    transaction.execute_batch(if settled.is_ok() {
        "RELEASE settle_work_it_stops"
    } else {
        "ROLLBACK TO settle_work_it_stops; RELEASE settle_work_it_stops"
    })?;
    Ok(())
}

/// What an option marked as the operator's does to the linked task: it waits
/// for them, or goes back to its worker when they say it is done (ADR 0329).
/// Returns whether it goes back, which happens once the answer is recorded.
fn park_or_hand_back(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    action: &str,
    note: &str,
) -> Result<bool, TaskStoreError> {
    if swarm_domain::answer_says_done(action) {
        return hand_back_what_is_done(transaction, id, action, note);
    }
    park_when_operator_owes_the_action(transaction, id, action)?;
    Ok(false)
}

/// Park the linked task when the operator's chosen action is one they marked as
/// theirs to perform.
///
/// ⚠️ A RECEIPT, NOT A FLAG, and that is what makes it self-clearing. `park` is
/// derived live in the task projection from an `operator_deferral` receipt WHILE
/// THE TASK IS BLOCKED, so the park disappears the moment the task moves and
/// nothing has to remember to clear it. Three things fall out without being
/// written here: `ParkedWork.tsx` already lists `park === "operator_deferral"`;
/// `review_coverage` already covers that receipt kind, so Queen's runs stop
/// being forced Incomplete by it; and updating the task makes `task.updated_at`
/// differ from the attention's `evidence_revision`, which drops the stale
/// attention out of `LIVE_ATTENTION_SOURCE` on its own.
///
/// The assignment is KEPT. The task is resting, not reassigned, and returns to
/// the same worker when the operator lifts it.
///
/// ⚠️ THE ROW THAT PARKS IT NAMES THE STATE IT WAS PARKED FROM, because Done
/// reads it back. Work parked out of Awaiting Release goes back there, not to
/// Ready (ADR 0106, addendum of 2026-12-01). Before that, 10 of the 50 parks on
/// the Keeper took finished work out of the release queue and handed it to its
/// worker as if it were new, where the tag sweep could no longer close it.
fn park_when_operator_owes_the_action(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    action: &str,
) -> Result<(), TaskStoreError> {
    let row: Option<(Option<String>, String, String, String)> = transaction
        .query_row(
            "SELECT d.task_id, d.operator_action_labels, coalesce(t.state,''), d.title
             FROM decision_requests d LEFT JOIN tasks t
               ON t.id = d.task_id AND t.removed_at IS NULL
             WHERE d.id = ?1",
            [id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((task_id, marked, state, title)) = row else {
        return Ok(());
    };
    // A decision with no live task parks nothing, and that is not a failure:
    // there is simply nothing to rest.
    let Some(task_id) = task_id else {
        return Ok(());
    };
    let marked: Vec<String> = serde_json::from_str(&marked)
        .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?;
    if !marked.iter().any(|candidate| candidate == action) {
        return Ok(());
    }
    // Finished work has nothing left to owe, and blocked work is already
    // resting. Re-parking either would write over a settled record for no gain.
    if matches!(state.as_str(), "" | "completed" | "abandoned" | "blocked") {
        return Ok(());
    }
    let parsed: TaskId = crate::parse_domain_id(&task_id)?;
    // The park is an operator action the task waits on (ADR 0119), so it is a
    // Needs you item with Done rather than a separate Parked list.
    let recorded_sequence = block_on_the_operator(
        transaction,
        parsed,
        &state,
        &format!(
            "Parked by the operator's own answer \"{action}\" on decision {id}, which is an \
             action they carry out themselves. Held here, still assigned, until they clear it \
             from Parked. Recorded from that resolution, not asserted by a worker."
        ),
        park_needs(&title, action),
    )?;
    let evidence = crate::queen_review::task_review_evidence(transaction, parsed)?;
    // ⚠️ WRITTEN IN THE TABLE'S OWN TYPE, AND BUILT THROUGH IT. This used to be
    // an ad-hoc `{"action":…,"decision_id":…}` object, which the Queen review
    // reads back as `QueenReviewDispositionInput` with unknown fields refused —
    // so every review touching a parked task failed its integrity check and
    // never reached Queen. The type already had the right shape for exactly this
    // record: kind `OperatorDeferral`, with the decision as its one operator
    // source. Constructing it here, and validating it before it is stored, is
    // what keeps a second writer from drifting the same way.
    //
    // The receipt's run_id names the DECISION rather than a Queen run, because
    // no run reached this: the operator's answer did. The payload's run_id is
    // the decision's own UUID, which is the one identifier here the type accepts.
    let assessment = swarm_domain::QueenReviewDispositionInput {
        task_id: parsed,
        run_id: id.to_string(),
        expected_revision: evidence.evidence_revision.clone(),
        kind: swarm_domain::QueenReviewDispositionKind::OperatorDeferral,
        condition: bounded(
            &format!("The operator took on \"{action}\" themselves."),
            900,
        ),
        evidence: format!(
            "Parked from {state} by the operator's own answer on decision {id}; held, still \
             assigned, until they clear it from Parked."
        ),
        source: "operator_resolution".to_owned(),
        operator_activity_sequence: None,
        operator_decision_id: Some(id),
    };
    assessment
        .validate()
        .map_err(|reason| TaskStoreError::IntegrityFailure(reason.into()))?;
    transaction.execute(
        "INSERT INTO queen_task_review_receipts
            (task_id, run_id, kind, accepted_revision, input_payload,
             recorded_sequence, recorded_at, times_seen, first_seen_at)
         VALUES (?1, ?2, 'operator_deferral', ?3, ?4, ?5, unixepoch(), 1, unixepoch())
         ON CONFLICT(task_id) DO UPDATE SET
            run_id=excluded.run_id, kind=excluded.kind,
            accepted_revision=excluded.accepted_revision,
            input_payload=excluded.input_payload,
            recorded_sequence=excluded.recorded_sequence,
            recorded_at=excluded.recorded_at, times_seen=1,
            first_seen_at=excluded.recorded_at",
        params![
            &task_id,
            format!("operator-decision:{id}"),
            evidence.evidence_revision,
            serde_json::to_string(&assessment)
                .map_err(|error| TaskStoreError::IntegrityFailure(error.to_string()))?,
            recorded_sequence,
        ],
    )?;
    Ok(())
}

/// Blocks `task` on something the operator does, as their own move, and
/// returns the history line it is blocked by.
fn block_on_the_operator(
    transaction: &rusqlite::Transaction<'_>,
    task: TaskId,
    from_state: &str,
    note: &str,
    needs: String,
) -> Result<i64, TaskStoreError> {
    transaction.execute(
        "UPDATE tasks SET state = 'blocked', blocked_until = NULL, updated_at = unixepoch()
         WHERE id = ?1",
        [task.to_string()],
    )?;
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, from_state, to_state, note, actor_kind, actor_id)
         VALUES (?1, 'state_changed', ?2, 'blocked', ?3, 'operator', NULL)",
        params![task.to_string(), from_state, note],
    )?;
    let sequence = transaction.last_insert_rowid();
    crate::task_waits::record_block_wait(
        transaction,
        task,
        sequence,
        Some(&swarm_domain::TaskWait {
            kind: swarm_domain::TaskWaitKind::OperatorAction,
            needs,
            party: None,
            resume_at: None,
        }),
        &swarm_domain::TaskActivityActor::operator(),
    )?;
    Ok(sequence)
}

/// Sends work straight back to its worker when the answer says the operator
/// has done the step: the park and its Done in one press (ADR 0329). Returns
/// whether anything goes back.
///
/// The answer is typed only to whoever filed the card. On a card somebody else
/// filed, the worker heard nothing until Done brought the work back with it, so
/// the same happens here without the second press. On the worker's own card the
/// answer is typed to it and the work stays as it is. So does work that is not
/// the worker's to go on with: in Review, Awaiting release or closed.
fn hand_back_what_is_done(
    transaction: &rusqlite::Transaction<'_>,
    id: DecisionRequestId,
    action: &str,
    note: &str,
) -> Result<bool, TaskStoreError> {
    let row: Option<(String, String, String)> = transaction
        .query_row(
            "SELECT t.id, t.state, d.title
             FROM decision_requests d JOIN tasks t ON t.id = d.task_id
             WHERE d.id = ?1 AND t.removed_at IS NULL AND t.state IN ('ready', 'active')
               AND t.assigned_worker_id <> d.requesting_worker_id
               AND EXISTS(SELECT 1 FROM json_each(d.operator_action_labels) WHERE value = ?2)",
            params![id.to_string(), action],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((task_id, state, title)) = row else {
        return Ok(false);
    };
    let answer = match note.trim() {
        "" => action.to_owned(),
        note => format!("{action}\nTheir note: {note}"),
    };
    // Cut, not marked as cut: the wait refuses one character more.
    let answer: String = answer
        .chars()
        .take(crate::MAX_OPERATOR_WAIT_ANSWER_CHARS)
        .collect();
    let task: TaskId = crate::parse_domain_id(&task_id)?;
    let sequence = block_on_the_operator(
        transaction,
        task,
        &state,
        &format!(
            "The operator has done their part, by their answer on decision {id}, so this goes \
             back to its worker at once. Their answer: {answer}"
        ),
        bounded(&title, 500),
    )?;
    transaction.execute(
        "UPDATE task_waits SET done_at = unixepoch(), answer = ?3
         WHERE task_id = ?1 AND block_sequence = ?2",
        params![task_id, sequence, answer],
    )?;
    Ok(true)
}

/// Rewrites parks recorded in the old ad-hoc shape into the review's own type.
///
/// ⚠️ EXISTING ROWS BREAK EVERY REVIEW UNTIL THEY ARE REWRITTEN. Fixing the
/// writer stops new ones; the ones already written keep failing the Queen
/// review's integrity check for every review that touches their task. They are
/// identified exactly — a receipt this path wrote carries a `run_id` of
/// `operator-decision:` and a payload with an `action` — so nothing a Queen
/// review recorded is touched.
pub(super) fn migrate_typed_operator_park(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "UPDATE queen_task_review_receipts
         SET input_payload = json_object(
             'task_id', task_id,
             'run_id', json_extract(input_payload, '$.decision_id'),
             'expected_revision', accepted_revision,
             'kind', 'operator_deferral',
             'condition', 'The operator took on \"'
                 || substr(json_extract(input_payload, '$.action'), 1, 200)
                 || '\" themselves.',
             'evidence', 'Parked from '
                 || coalesce(nullif(json_extract(input_payload, '$.parked_from_state'), ''), 'an open state')
                 || ' by the operator''s own answer on decision '
                 || json_extract(input_payload, '$.decision_id')
                 || '; held, still assigned, until they clear it from Parked.',
             'source', 'operator_resolution',
             'operator_activity_sequence', NULL,
             'operator_decision_id', json_extract(input_payload, '$.decision_id'))
         WHERE run_id LIKE 'operator-decision:%'
           AND json_valid(input_payload)
           AND json_extract(input_payload, '$.action') IS NOT NULL
           AND json_extract(input_payload, '$.decision_id') IS NOT NULL;",
    )?;
    transaction.pragma_update(
        None,
        "user_version",
        crate::TYPED_OPERATOR_PARK_SCHEMA_MARKER,
    )
}

/// What a park asks of the operator, as Needs you shows it: the decision's own
/// words, then the answer that made it theirs.
///
/// ⚠️ THE ANSWER ALONE SAYS NOTHING. This was `You took on "{action}"
/// yourself.`, so the Phase E card read `You took on "I will arrange it and tell
/// the worker" yourself.` with nothing saying what "it" was (operator,
/// 2026-10-20). The title names the thing.
fn park_needs(title: &str, action: &str) -> String {
    bounded(&format!("{title} (you answered \"{action}\")"), 500)
}

/// Rewrites parks already recorded with the old wording, so a card already in
/// Needs you says what it is for. The decision is read from the park's own
/// activity row, which names it at a fixed place after the quoted answer.
pub(super) fn migrate_park_needs(transaction: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    // 'You took on "' is 13 characters and '" yourself.' is 11, so the answer
    // is the 24 characters fewer. The note opens 'Parked by the operator''s own
    // answer "' (37) and the answer is followed by '" on decision ' (14), so the
    // decision id starts at 52 plus the answer's length.
    transaction.execute_batch(
        "UPDATE task_waits AS w
         SET needs = substr(d.title || ' (you answered \"'
                 || substr(w.needs, 14, length(w.needs) - 24) || '\")', 1, 1000)
         FROM task_activity a, decision_requests d
         WHERE w.kind = 'operator_action'
           AND w.needs LIKE 'You took on \"%\" yourself.'
           AND a.sequence = w.block_sequence AND a.task_id = w.task_id
           AND d.id = substr(a.note, 52 + length(w.needs) - 24, 36);",
    )?;
    transaction.pragma_update(None, "user_version", crate::PARK_NEEDS_SCHEMA_MARKER)
}

/// At most `limit` bytes of `text`, cut on a character boundary.
///
/// An action label is the operator's own words and has no length the type
/// promises; the assessment it is quoted into does, and exceeding it would
/// fail the park rather than record it.
fn bounded(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The subset of offered actions the OPERATOR said they would carry out.
///
/// Defaults to `[]` for every record written before the column existed, which
/// reads as "nothing here parks" — the behaviour those records already had.
pub(super) fn migrate_operator_owed_park(
    transaction: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    let present: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('decision_requests')
         WHERE name = 'operator_action_labels'",
        [],
        |row| row.get(0),
    )?;
    if present == 0 {
        transaction.execute_batch(
            "ALTER TABLE decision_requests
             ADD COLUMN operator_action_labels TEXT NOT NULL DEFAULT '[]'",
        )?;
    }
    transaction.pragma_update(
        None,
        "user_version",
        crate::OPERATOR_OWED_PARK_SCHEMA_VERSION,
    )
}

/// Bounds an interview so it stays an instrument rather than a questionnaire.
///
/// The caps mirror `AskUserQuestion`, which is what the operator was
/// interviewed with when this was specified. Headers must be unique because
/// they key the answers: two questions sharing one would lose an answer
/// silently.
fn validate_questions(questions: &[DecisionQuestion]) -> Result<(), TaskStoreError> {
    if !valid_decision_questions(questions) {
        return Err(TaskStoreError::InvalidDecisionQuestions);
    }
    Ok(())
}

/// The one SELECT list feeding `decision_from_row`.
///
/// THERE WERE TWO, AND ADDING A COLUMN MEANT ADDING IT TWICE. The discharge
/// derivation in 076fb33 went into `list_decision_requests` and was missed in
/// `get_decision_request`; it surfaced as `InvalidColumnIndex(26)`, which is the
/// lucky version — the task projection had the same shape and read `unwrap_or`,
/// so a miss there returned a plausible `false` instead of failing.
///
/// The two were byte-identical once alias, whitespace and comments were
/// normalised, so one list loses nothing. Each caller supplies its own FROM and
/// WHERE; the columns are alias-qualified `d.` and every caller aliases the table
/// `d` so the list is portable between them.
///
/// ⚠️ SETTLED CARDS BY WHEN THEY SETTLED, NOT WHEN THEY WERE FILED. Pending
/// cards come first, time-sensitive and soonest deadline first. Settled ones
/// follow, the one answered or withdrawn last first: the operator, on
/// 2026-12-16, history "should always show most recent first, otherwise you
/// cannot ever find what you are looking for". Filed order put a card answered
/// a minute ago below hundreds filed after it, and past the cap out of the
/// list, on a Hive holding 7,262 settled cards.
const DECISION_INBOX_ORDER: &str = "state = 'pending' DESC,
    CASE WHEN state = 'pending' THEN urgency = 'time_sensitive' END DESC,
    CASE WHEN state = 'pending' THEN deadline IS NULL END,
    CASE WHEN state = 'pending' THEN deadline END,
    CASE WHEN state <> 'pending' THEN COALESCE(resolved_at, withdrawn_at, updated_at) END DESC,
    created_at DESC, id DESC";

/// The decisions a reader may list: every one in this Hive when `?2` is NULL
/// (Queen), otherwise a worker's own raises and rulings on its assigned work.
/// Shared by the inbox and the agent index so the two cannot disagree on scope.
const DECISION_SCOPE: &str = "FROM decision_requests d
         JOIN local_hive_identity l ON l.hive_id = d.hive_id AND l.singleton = 1
         WHERE (?2 IS NULL OR d.requesting_worker_id = ?2 OR EXISTS(
             SELECT 1 FROM tasks t WHERE t.id IN (
                 SELECT task_id FROM task_decision_membership WHERE decision_id=d.id)
             AND t.removed_at IS NULL AND t.assigned_worker_id = ?2))";

/// Settled decisions, the one last settled first.
const SETTLED_ORDER: &str =
    "COALESCE(d.resolved_at, d.withdrawn_at, d.updated_at) DESC, d.created_at DESC, d.id DESC";

/// Which settled cards a history search keeps (`?3`, ADR 0301): those whose
/// own text or answer, requester's name or workspace, or linked task's title
/// or workspace contains it, ignoring ASCII case. NULL keeps every card, and
/// a pending card is always kept: the page holds every one and filters them
/// itself, over the same fields (`decisionMatches` in the web inbox).
///
/// ⚠️ ON THE SERVER, NOT THE PAGE. The page holds only the newest
/// `MAX_DECISION_RESULTS` cards, and this Hive held 7,263 settled ones on
/// 2026-12-16, so a filter on the page alone could never find most of them.
/// Measured there, a search took about 110 ms against 18 ms for no search.
const HISTORY_MATCH: &str = "(?3 IS NULL OR d.state = 'pending' OR instr(lower(
    d.title || char(10) || d.summary || char(10) || d.reason || char(10)
    || d.suggested_action || char(10) || COALESCE(d.resolution_action, '') || char(10)
    || COALESCE(d.resolution_answers, '') || char(10) || d.resolution_note || char(10)
    || COALESCE(d.withdrawal_reason, '') || char(10)
    || COALESCE((SELECT w.name || char(10) || w.workspace FROM worker_profiles w
        WHERE w.id = d.requesting_worker_id), '')
    || char(10) || COALESCE((SELECT group_concat(t.title || char(10) || t.workspace, char(10))
        FROM tasks t WHERE t.id = d.task_id OR t.id IN (
            SELECT m.task_id FROM task_decision_membership m WHERE m.decision_id = d.id)), '')),
    lower(?3)) > 0)";

fn decision_inbox_scope() -> String {
    format!("{DECISION_SCOPE} AND {HISTORY_MATCH} ORDER BY {DECISION_INBOX_ORDER} LIMIT ?1")
}

/// Pending decisions in scope, in inbox order. `?1` caps them and `?2` scopes.
fn pending_index_sql() -> String {
    format!(
        "WITH inbox AS MATERIALIZED (SELECT d.id AS inbox_id {DECISION_SCOPE}
             AND d.state = 'pending' ORDER BY {DECISION_INBOX_ORDER} LIMIT ?1)
         {DECISION_COLUMNS} FROM inbox i JOIN decision_requests d ON d.id=i.inbox_id
         ORDER BY {DECISION_INBOX_ORDER}"
    )
}

/// One page of settled decisions in scope: `?1` rows from offset `?3`.
fn settled_index_sql() -> String {
    format!(
        "WITH inbox AS MATERIALIZED (SELECT d.id AS inbox_id {DECISION_SCOPE}
             AND d.state <> 'pending' ORDER BY {SETTLED_ORDER} LIMIT ?1 OFFSET ?3)
         {DECISION_COLUMNS} FROM inbox i JOIN decision_requests d ON d.id=i.inbox_id
         ORDER BY {SETTLED_ORDER}"
    )
}

pub(super) fn decision_inbox_sql() -> String {
    // LIMIT on the final projection alone does not bound correlated discharge
    // work while SQLite sorts history. Materialize the same scoped inbox first;
    // derive evidence only for those rows, then explicitly retain their order.
    // Materialize identities, not the full customer-content rows: copying every
    // text field into the temporary sort adds work before the bounded projection.
    format!(
        "WITH inbox AS MATERIALIZED (SELECT d.id AS inbox_id {})
         {DECISION_COLUMNS} FROM inbox i JOIN decision_requests d ON d.id=i.inbox_id
         ORDER BY {DECISION_INBOX_ORDER}",
        decision_inbox_scope()
    )
}

pub(crate) const DECISION_COLUMNS: &str = concat!(
    "SELECT d.id, d.hive_id, d.requesting_worker_id, d.task_id, d.kind, d.urgency, d.title,
                    reason, risk, evidence, suggested_action, allowed_actions, deadline,
                    state, resolution_action, resolution_note, resolved_by_operator_id,
                    resolution_surface, questions, resolution_answers, summary,
                    created_at, updated_at, resolved_at,
                    (SELECT state FROM decision_deliveries WHERE decision_id = d.id),
                    d.requested_command,
                     d.withdrawn_at, d.withdrawn_by_worker_id, d.withdrawal_reason,
                     (SELECT json_group_array(json_object(
                         'task_id', task_id, 'decision_id', decision_id,
                         'reason', reason, 'created_at', created_at))
                      FROM (SELECT task_id, decision_id, reason, created_at
                            FROM task_decision_links WHERE decision_id=d.id
                            ORDER BY task_id LIMIT 33)),
                     -- An answer Swarm saw in a terminal and could not use.
                     -- Read here rather than fetched per card, so the notice
                     -- cannot be missing on a surface that forgot to ask.
                     (SELECT reason FROM decision_native_answer_refusals
                       WHERE decision_id = d.id),
                     (SELECT seen_at FROM decision_native_answer_refusals
                       WHERE decision_id = d.id),
                     -- SUPERSESSION, APPENDED AT THE END like everything before
                     -- it, because every field above is read BY POSITION.
                     d.superseded_by, d.superseded_at, d.superseded_by_worker_id,
                     d.supersession_reason,
                     -- THE TERMINUS, not the next hop. Walking to the end here
                     -- means a reader of X is handed Z rather than another dead
                     -- card. Bounded at 32 so a cycle that slipped past the
                     -- write-side check cannot spin the read side.
                     (WITH RECURSIVE chain(node, depth) AS (
                          SELECT d.superseded_by, 1
                          UNION ALL
                          SELECT s.superseded_by, chain.depth + 1
                            FROM decision_requests s JOIN chain ON s.id = chain.node
                           WHERE s.superseded_by IS NOT NULL AND chain.depth < 32)
                      SELECT node FROM chain WHERE node IS NOT NULL
                       ORDER BY depth DESC LIMIT 1),
                     -- EFFECTIVE only once the REPLACEMENT IS ANSWERED. Until
                     -- then this record still authorises, so that work gated on
                     -- it is never left with no authority at all.
                     (WITH RECURSIVE chain(node, depth) AS (
                          SELECT d.superseded_by, 1
                          UNION ALL
                          SELECT s.superseded_by, chain.depth + 1
                            FROM decision_requests s JOIN chain ON s.id = chain.node
                           WHERE s.superseded_by IS NOT NULL AND chain.depth < 32)
                      SELECT EXISTS(SELECT 1 FROM decision_requests t
                          WHERE t.id = (SELECT node FROM chain WHERE node IS NOT NULL
                                         ORDER BY depth DESC LIMIT 1)
                            AND t.state = 'resolved')),
                     d.requested_script_path, d.requested_script_sha256,
                     d.refusal_reason, d.refusal_follows_decision_id,
                     -- QUEEN'S CARDS (ADR 0158), appended for the same reason.
                     d.operator_reasons, d.granted_by_queen, d.queen_handoff_reason,
                     d.state = 'pending' AND ",
    crate::queen_grants::queen_card!("d"),
    ",
                     -- What an order card saves, beside what the operator said.
                     (SELECT words FROM operator_order_cards WHERE decision_id = d.id),
                     (SELECT said FROM operator_order_cards WHERE decision_id = d.id)"
);

/// The approval a refused command follows: the latest action the operator
/// pressed on the worker's task in the refused session, or why there is none
/// (ADR 0130).
fn followed_approval(
    transaction: &rusqlite::Transaction<'_>,
    worker: &str,
    session: &str,
) -> Result<Result<FollowedApproval, RefusedCommandFiling>, TaskStoreError> {
    let Some(task) = transaction
        .query_row(
            "SELECT t.id FROM tasks t
             JOIN task_assignments a ON a.task_id = t.id AND a.released_at IS NULL
             JOIN worker_sessions s ON s.session_id = a.worker_session_id
                                   AND s.worker_id = t.assigned_worker_id
                                   AND s.ended_at IS NULL
             WHERE t.assigned_worker_id = ?1 AND a.worker_session_id = ?2
               AND t.removed_at IS NULL AND t.state NOT IN ('completed', 'abandoned')
             ORDER BY t.state = 'active' DESC, t.updated_at DESC, t.id
             LIMIT 1",
            [worker, session],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(Err(RefusedCommandFiling::NoTask));
    };
    // An approval is a ruling the operator gave by pressing one of the
    // actions offered. A dismissal approves nothing, an answer in words
    // may say no, and a command request's own grant is not a ruling on
    // the work.
    let Some((approval_id, action)) = transaction
        .query_row(
            "SELECT d.id, d.resolution_action FROM decision_requests d
             WHERE d.task_id = ?1 AND d.state = 'resolved' AND d.kind = 'approval'
               AND d.requested_command IS NULL
               AND d.resolution_action IS NOT NULL
               AND d.resolution_action NOT IN (?2, ?3)
             ORDER BY d.resolved_at DESC, d.id DESC
             LIMIT 1",
            params![task, OPERATOR_DISMISS_ACTION, INTERVIEW_ANSWERED_ACTION],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(Err(RefusedCommandFiling::NoApproval));
    };
    Ok(Ok(FollowedApproval {
        decision_id: parse_id(&approval_id)?,
        task_id: parse_id(&task)?,
        action,
    }))
}

/// Why Swarm filed a command request itself, when it did (ADR 0130).
fn command_refusal_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Option<swarm_domain::CommandRefusal>> {
    row.get::<_, Option<String>>(40)?
        .zip(row.get::<_, Option<String>>(41)?)
        .map(|(reason, follows)| {
            Ok(swarm_domain::CommandRefusal {
                reason,
                follows_decision_id: parse_id(&follows)?,
            })
        })
        .transpose()
}

/// The two wordings on a card that records an order (ADR 0354).
fn order_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<swarm_domain::OrderOnCard>> {
    let Some(saved) = row.get::<_, Option<String>>(46)? else {
        return Ok(None);
    };
    Ok(Some(swarm_domain::OrderOnCard {
        saved,
        said: row.get(47)?,
    }))
}

fn decision_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DecisionRequest> {
    let linked_tasks: Vec<swarm_domain::TaskDecisionLink> =
        serde_json::from_str(&row.get::<_, String>(29)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
    if linked_tasks.len() > swarm_domain::MAX_DECISION_TASK_LINKS {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let actions =
        serde_json::from_str::<Vec<String>>(&row.get::<_, String>(11)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                11,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    Ok(DecisionRequest {
        linked_tasks,
        // An unreadable reason is dropped rather than guessed: a notice that
        // names the wrong remedy is worse than no notice.
        refused_native_answer: row
            .get::<_, Option<String>>(30)?
            .as_deref()
            .and_then(swarm_domain::NativeAnswerRefusal::parse)
            .zip(row.get::<_, Option<i64>>(31)?)
            .map(|(reason, seen_at)| swarm_domain::RefusedNativeAnswer { reason, seen_at }),
        id: parse_id(&row.get::<_, String>(0)?)?,
        hive_id: parse_id(&row.get::<_, String>(1)?)?,
        requesting_worker_id: parse_id(&row.get::<_, String>(2)?)?,
        task_id: row
            .get::<_, Option<String>>(3)?
            .map(|value| parse_id(&value))
            .transpose()?,
        kind: DecisionRequestKind::from_str(&row.get::<_, String>(4)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        urgency: DecisionUrgency::from_str(&row.get::<_, String>(5)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        title: row.get(6)?,
        reason: row.get(7)?,
        risk: row.get(8)?,
        evidence: row.get(9)?,
        suggested_action: row.get(10)?,
        allowed_actions: actions,
        deadline: row.get(12)?,
        state: DecisionRequestState::from_str(&row.get::<_, String>(13)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        withdrawn_at: row.get(26)?,
        withdrawn_by_worker_id: row
            .get::<_, Option<String>>(27)?
            .map(|value| parse_id(&value))
            .transpose()?,
        withdrawal_reason: row.get(28)?,
        resolution_action: row.get(14)?,
        resolution_note: row.get(15)?,
        resolved_by_operator_id: row
            .get::<_, Option<String>>(16)?
            .map(|value| parse_id(&value))
            .transpose()?,
        resolution_surface: row.get(17)?,
        questions: serde_json::from_str(&row.get::<_, String>(18)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        resolution_answers: serde_json::from_str(&row.get::<_, String>(19)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        summary: row.get(20)?,
        created_at: row.get(21)?,
        updated_at: row.get(22)?,
        resolved_at: row.get(23)?,
        delivery_state: row
            .get::<_, Option<String>>(24)?
            .map(|value| DecisionDeliveryState::from_str(&value))
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        // APPENDED AT THE END ON PURPOSE. Every field above is read by position,
        // so inserting a column anywhere else would silently re-map all of them
        // — the kind of change that compiles, passes, and returns the wrong
        // field in production.
        requested_command: row.get(25)?,
        superseded_by: row
            .get::<_, Option<String>>(32)?
            .map(|value| parse_id(&value))
            .transpose()?,
        superseded_at: row.get(33)?,
        superseded_by_worker_id: row
            .get::<_, Option<String>>(34)?
            .map(|value| parse_id(&value))
            .transpose()?,
        supersession_reason: row.get(35)?,
        superseded_by_terminal: row
            .get::<_, Option<String>>(36)?
            .map(|value| parse_id(&value))
            .transpose()?,
        supersession_effective: row.get::<_, Option<bool>>(37)?.unwrap_or(false),
        requested_script: row
            .get::<_, Option<String>>(38)?
            .zip(row.get::<_, Option<String>>(39)?)
            .map(|(path, sha256)| swarm_domain::RequestedScript { path, sha256 }),
        command_refusal: command_refusal_from_row(row)?,
        operator_reasons: crate::queen_grants::decode_reasons(row.get(42)?),
        granted_by_queen: row
            .get::<_, Option<String>>(43)?
            .map(|value| parse_id(&value))
            .transpose()?,
        queen_handoff_reason: row.get(44)?,
        awaiting_queen: row.get::<_, Option<bool>>(45)?.unwrap_or(false),
        order: order_from_row(row)?,
        // Worked out after the read, over every row at once: see `read_decisions`.
        discharge: None,
    })
}

/// Reads decisions through [`DECISION_COLUMNS`] and works out whether the act
/// each resolved one authorised has happened.
///
/// ⚠️ EVERY READER OF THE PROJECTION COMES THROUGH HERE, so the answer cannot be
/// missing on one surface because that surface forgot to ask for it.
pub(super) fn read_decisions<P: rusqlite::Params>(
    connection: &rusqlite::Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<Vec<DecisionRequest>> {
    let mut decisions = connection
        .prepare(sql)?
        .query_map(params, decision_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    derive_discharge(connection, &mut decisions)?;
    Ok(decisions)
}

/// How much of a decision's id names it in a task: `xxxxxxxx-xxxx`.
const NAMED_ID_BYTES: usize = 13;
/// Where the hyphen sits in that name.
const NAMED_ID_HYPHEN: usize = 8;

/// The name `bytes` would carry in a task at a hyphen at `hyphen`, folded to
/// lower case as SQL `LIKE` folds it.
fn named_id_at(bytes: &[u8], hyphen: usize) -> Option<[u8; NAMED_ID_BYTES]> {
    let start = hyphen.checked_sub(NAMED_ID_HYPHEN)?;
    let window = bytes.get(start..start + NAMED_ID_BYTES)?;
    let mut name = [0; NAMED_ID_BYTES];
    for (folded, byte) in name.iter_mut().zip(window) {
        *folded = byte.to_ascii_lowercase();
    }
    Some(name)
}

/// Whether the act each resolved decision authorised has happened. Derived,
/// never stored: the link is the executing task naming the decision in its own
/// text, which is already how workers write these up. A field somebody had to
/// remember to fill would be the same failure one level up.
///
/// - DISCHARGED: evidence recorded after the ruling, on a live task that names
///   it or on the task it was raised on.
/// - UNKNOWN: no live task other than the one it was raised on names it. The
///   origin alone is a link to the question, not to the act, so there is
///   nothing to have been outstanding on, and the honest answer is that we
///   cannot see.
/// - OUTSTANDING: otherwise.
///
/// ⚠️ THE ORIGINATING TASK COUNTS for discharge. It was excluded at first, on
/// the reasoning that a decision names the task that RAISED it and not the one
/// that EXECUTES it. That made the read blind to work done where it was raised,
/// which is the ordinary case: a ruling to delete nine files was carried out in
/// 110 seconds and closed on an approved exemption on that same ticket, and
/// still read outstanding.
///
/// ⚠️ EVIDENCE MUST POSTDATE THE RULING, strictly. The CA renewal's originating
/// ticket carried a deployment from eleven hours BEFORE the ruling; without the
/// comparison it read discharged for the twenty-six hours the act sat undone.
///
/// ⚠️ ONE PASS OVER THE TASKS, NOT ONE SEARCH PER DECISION. This was a
/// correlated SQL `LIKE '%' || substr(d.id, 1, 13) || '%'` over every task's
/// description, twice for each resolved decision. At 2,000 tasks and a
/// 256-decision inbox that was about a second of CPU per read while holding the
/// store, and every open page re-read the inbox on nearly every change. A name
/// always has its hyphen at the same place, so each description is scanned once
/// at its hyphens and the windows are looked up. The match is the one `LIKE`
/// made: anywhere in the text, ASCII case folded.
fn derive_discharge(
    connection: &rusqlite::Connection,
    decisions: &mut [DecisionRequest],
) -> rusqlite::Result<()> {
    let mut wanted: HashMap<[u8; NAMED_ID_BYTES], Vec<usize>> = HashMap::new();
    for (index, decision) in decisions.iter().enumerate() {
        if decision.state != DecisionRequestState::Resolved {
            continue;
        }
        if let Some(name) = named_id_at(decision.id.to_string().as_bytes(), NAMED_ID_HYPHEN) {
            wanted.entry(name).or_default().push(index);
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let origins = decisions
        .iter()
        .filter_map(|decision| decision.task_id.map(|task| task.to_string()))
        .collect::<HashSet<_>>();
    let mut naming: Vec<Vec<String>> = vec![Vec::new(); decisions.len()];
    let mut live_origins = HashSet::new();
    let mut statement =
        connection.prepare("SELECT id, description FROM tasks WHERE removed_at IS NULL")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let task = row.get::<_, String>(0)?;
        let description = row.get_ref(1)?.as_bytes_or_null()?.unwrap_or_default();
        for hyphen in hyphens(description) {
            let Some(indices) = named_id_at(description, hyphen).and_then(|name| wanted.get(&name))
            else {
                continue;
            };
            for index in indices {
                if naming[*index].last() != Some(&task) {
                    naming[*index].push(task.clone());
                }
            }
        }
        if origins.contains(&task) {
            live_origins.insert(task);
        }
    }
    drop(rows);
    drop(statement);
    let deployed = latest_by_task(
        connection,
        "SELECT task_id, MAX(recorded_at) FROM task_deployments GROUP BY task_id",
    )?;
    let exempted = latest_by_task(
        connection,
        "SELECT task_id, MAX(approved_at) FROM task_completion_exemptions
          WHERE approved_at IS NOT NULL AND withdrawn_at IS NULL GROUP BY task_id",
    )?;
    for indices in wanted.values() {
        for index in indices {
            let decision = &mut decisions[*index];
            let origin = decision.task_id.map(|task| task.to_string());
            let after_ruling = |task: &str| {
                decision.resolved_at.is_some_and(|ruled| {
                    deployed.get(task).is_some_and(|at| *at > ruled)
                        || exempted.get(task).is_some_and(|at| *at > ruled)
                })
            };
            let named = &naming[*index];
            let discharged = named
                .iter()
                .map(String::as_str)
                .chain(
                    origin
                        .as_deref()
                        .filter(|task| live_origins.contains(*task)),
                )
                .any(after_ruling);
            decision.discharge = Some(if discharged {
                DecisionDischarge::Discharged
            } else if named.iter().all(|task| Some(task) == origin.as_ref()) {
                DecisionDischarge::Unknown
            } else {
                DecisionDischarge::Outstanding
            });
        }
    }
    Ok(())
}

/// Where each hyphen is in `bytes`.
fn hyphens(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    bytes
        .iter()
        .enumerate()
        .filter_map(|(at, byte)| (*byte == b'-').then_some(at))
}

/// The latest evidence time per task from a `task_id, time` query.
fn latest_by_task(
    connection: &rusqlite::Connection,
    sql: &str,
) -> rusqlite::Result<HashMap<String, i64>> {
    connection
        .prepare(sql)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn parse_id<T: FromStr>(value: &str) -> rusqlite::Result<T> {
    T::from_str(value).map_err(|_| rusqlite::Error::InvalidQuery)
}
#[cfg(test)]
mod tests {
    use super::*;
    use swarm_domain::CommitRepositoryState;
    use swarm_domain::{NextMoveOwner, TaskActivityActor, TaskState};
    use swarm_domain::{PresenceDeviceId, ProviderKind, TaskPriority};

    /// Files a card, optionally answered, for the supersession tests below.
    fn card(store: &TaskStore, worker: WorkerId, title: &str, resolve: bool) -> DecisionRequestId {
        let actions = vec!["Do the thing".to_owned(), "Do not".to_owned()];
        let request = store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker,
                task_id: None,
                kind: DecisionRequestKind::Input,
                urgency: DecisionUrgency::Normal,
                title,
                summary: "Fixture.",
                reason: "Fixture.",
                risk: "",
                evidence: "",
                suggested_action: "Do the thing",
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        if resolve {
            store
                .resolve_decision_request(request.id, "Do the thing", "", "test")
                .unwrap();
        }
        request.id
    }

    /// ADR 0145: the agent index carries every pending decision on every page,
    /// and pages settled ones by when they were settled rather than when they
    /// were raised. Its total counts the scope, never the page.
    #[test]
    fn the_decision_index_pages_settled_history_by_when_it_settled() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap().id;
        let waiting = card(&store, queen, "Still waiting", false);
        let early = card(&store, queen, "Raised first, settled last", true);
        let late = card(&store, queen, "Raised last, settled first", true);
        let connection = store.connection().unwrap();
        for (id, resolved_at) in [(early, 2_000_i64), (late, 1_000)] {
            connection
                .execute(
                    "UPDATE decision_requests SET resolved_at = ?2 WHERE id = ?1",
                    params![id.to_string(), resolved_at],
                )
                .unwrap();
        }
        drop(connection);
        let ids = |decisions: &[DecisionRequest]| {
            decisions
                .iter()
                .map(|decision| decision.id)
                .collect::<Vec<_>>()
        };

        let first = store.decision_index_page(None, 0, 1).unwrap();
        assert_eq!(ids(&first.pending), [waiting]);
        assert_eq!(ids(&first.settled), [early], "the one last settled leads");
        assert_eq!(first.settled_total, 2);
        let second = store.decision_index_page(None, 1, 1).unwrap();
        assert_eq!(ids(&second.pending), [waiting], "pending is on every page");
        assert_eq!(ids(&second.settled), [late]);
        assert_eq!(second.settled_total, 2);
        assert!(
            store
                .decision_index_page(None, 2, 1)
                .unwrap()
                .settled
                .is_empty()
        );
    }

    /// The inbox, which Needs you reads, lists pending cards first and then
    /// settled ones by when they were answered or withdrawn, the latest first,
    /// whenever they were filed, and its cap keeps the ones settled last.
    #[test]
    fn the_inbox_lists_history_by_when_each_card_settled() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap().id;
        let waiting = card(&store, queen, "Still waiting", false);
        let early = card(&store, queen, "Filed first, answered last", true);
        let late = card(&store, queen, "Filed last, answered first", true);
        let withdrawn = card(&store, queen, "Withdrawn in between", false);
        store
            .withdraw_decision_request(withdrawn, queen, "Asked twice.")
            .unwrap();
        let settle = |id: DecisionRequestId, created_at: i64, settled_at: i64| {
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE decision_requests SET created_at = ?2,
                         resolved_at = CASE WHEN resolved_at IS NOT NULL THEN ?3 END,
                         withdrawn_at = CASE WHEN withdrawn_at IS NOT NULL THEN ?3 END
                     WHERE id = ?1",
                    params![id.to_string(), created_at, settled_at],
                )
                .unwrap();
        };
        settle(early, 1_000, 9_000);
        settle(withdrawn, 2_000, 5_000);
        settle(late, 3_000, 4_000);
        let ids = || {
            store
                .list_decision_requests()
                .unwrap()
                .into_iter()
                .map(|decision| decision.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(), [waiting, early, withdrawn, late]);

        // A full inbox of cards filed after it, all answered before it.
        for index in 0..MAX_DECISION_RESULTS {
            let newer = card(&store, queen, "Filed later, answered sooner", true);
            settle(newer, 4_000 + index, 6_000 + index);
        }
        let listed = ids();
        assert_eq!(listed.len(), usize::try_from(MAX_DECISION_RESULTS).unwrap());
        assert_eq!(listed[..2], [waiting, early], "answered last, listed first");
        assert!(!listed.contains(&late), "the cap drops the oldest answers");
    }

    /// ADR 0301: a history search reaches settled cards past the inbox cap,
    /// by their own text, their answer or their linked task, ignoring case.
    /// Every pending card stays listed whatever the search, since the page
    /// filters those itself.
    #[test]
    fn a_history_search_finds_settled_cards_past_the_inbox_cap() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap().id;
        let waiting = card(&store, queen, "Still waiting", false);
        let by_title = card(&store, queen, "Rotate the orchard key", true);
        let by_answer = card(&store, queen, "Which window?", true);
        let by_task = card(&store, queen, "Go ahead?", true);
        let task = store
            .create_task("Prune the hedgerow", "/workspace/garden")
            .unwrap()
            .id;
        // One statement per connection: the store hands out its only one.
        let update = |sql: &str, id: DecisionRequestId, value: String| {
            store
                .connection()
                .unwrap()
                .execute(sql, params![id.to_string(), value])
                .unwrap();
        };
        let note = "UPDATE decision_requests SET resolution_note = ?2 WHERE id = ?1";
        update(note, by_answer, "After the Orchard harvest.".to_owned());
        update(
            "UPDATE decision_requests SET task_id = ?2 WHERE id = ?1",
            by_task,
            task.to_string(),
        );
        for (old, settled_at) in [(by_title, 1_000), (by_answer, 1_001), (by_task, 1_002)] {
            let settle =
                "UPDATE decision_requests SET created_at = 1, resolved_at = ?2 WHERE id = ?1";
            update(settle, old, settled_at.to_string());
        }
        for _ in 0..MAX_DECISION_RESULTS {
            card(&store, queen, "Filed later, answered later", true);
        }
        let ids = |matching: Option<&str>| {
            store
                .decision_inbox(matching)
                .unwrap()
                .into_iter()
                .map(|entry| entry.decision.id)
                .collect::<Vec<_>>()
        };
        let unsearched = ids(None);
        assert_eq!(
            unsearched.len(),
            usize::try_from(MAX_DECISION_RESULTS).unwrap()
        );
        assert!(
            !unsearched.contains(&by_title),
            "the cap hides the old answers"
        );
        assert_eq!(ids(Some("ORCHARD")), [waiting, by_answer, by_title]);
        assert_eq!(ids(Some("hedgerow")), [waiting, by_task]);
        assert_eq!(
            ids(Some("garden")),
            [waiting, by_task],
            "the task's repository"
        );
        assert_eq!(ids(Some("no card says this")), [waiting]);
    }

    /// ⚠️ A RAISE IS FOUND HOWEVER MANY DECISIONS CAME AFTER IT. The fleet
    /// checks dedupe on it, and reading it through the capped inbox lost an
    /// answered one once 256 newer decisions existed. Only a line that starts
    /// with the key counts, as before.
    #[test]
    fn raises_are_read_by_exact_title_or_evidence_line_past_the_inbox_cap() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap().id;
        let actions = vec!["Leave it".to_owned()];
        let raise = |title: &str, evidence: &str| {
            store
                .create_decision_request(&NewDecisionRequest {
                    title,
                    evidence,
                    ..request(queen, &actions)
                })
                .unwrap()
                .id
        };
        let first_line = raise(
            "Orchard: disk about to run out",
            "Hive fault: a low_disk since 1",
        );
        let later_line = raise(
            "Orchard: sync failing",
            "Summary.\r\n\r\nHive fault: b failing_sync since 2",
        );
        raise("Orchard: a note", "It mentions Hive fault: c in passing.");
        store
            .resolve_decision_request(first_line, "Leave it", "", "test")
            .unwrap();
        for n in 0..MAX_DECISION_RESULTS {
            card(&store, queen, &format!("Later decision {n}"), true);
        }
        assert!(
            store
                .list_decision_requests()
                .unwrap()
                .iter()
                .all(|decision| decision.id != first_line),
            "the inbox no longer reaches the answered raise"
        );

        let found = store
            .raises_with_evidence_line("Hive fault: ")
            .unwrap()
            .into_iter()
            .map(|raise| (raise.id, raise.state))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (later_line, DecisionRequestState::Pending),
                (first_line, DecisionRequestState::Resolved),
            ],
            "pending first, and a key in the middle of a line is not a key"
        );
        let titled = store.raises_titled("Orchard: sync failing").unwrap();
        assert_eq!(titled.len(), 1);
        assert_eq!(titled[0].id, later_line);
        assert_eq!(titled[0].requesting_worker_id, queen);
        assert!(titled[0].evidence.ends_with("since 2"));
    }

    /// ⚠️ THE OPERATOR'S ANSWER SURVIVES SUPERSESSION COMPLETELY.
    ///
    /// This is the property that made supersession additive rather than a
    /// widened withdrawal. A resolved decision read from this store IS the
    /// operator — the whole Hive verifies authorisation against it — so an
    /// agent must never be able to make one stop reading as resolved. Somebody
    /// may already have acted on it, and their authority has to stay auditable
    /// after the fact.
    ///
    /// Withdrawal would set `state = 'withdrawn'`. That is the thing this test
    /// exists to prevent anyone quietly reintroducing.
    #[test]
    fn superseding_a_decision_never_touches_what_the_operator_answered() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let mis_framed = card(&store, queen.id, "Answered on a false premise", true);
        let corrected = card(&store, queen.id, "The re-scoped question", false);
        let before = store.get_decision_request(mis_framed).unwrap();

        let after = store
            .supersede_decision_request(
                mis_framed,
                corrected,
                queen.id,
                "Live verification showed the premise false.",
            )
            .unwrap();

        assert_eq!(
            after.state,
            DecisionRequestState::Resolved,
            "a superseded card MUST still read as resolved"
        );
        assert_eq!(after.resolution_action, before.resolution_action);
        assert_eq!(after.resolution_answers, before.resolution_answers);
        assert_eq!(after.resolution_note, before.resolution_note);
        assert_eq!(after.resolved_at, before.resolved_at);
        assert_eq!(after.superseded_by, Some(corrected));
        assert_eq!(
            after.supersession_reason.as_deref(),
            Some("Live verification showed the premise false.")
        );
    }

    /// ⚠️ AUTHORITY MOVES WHEN THE OPERATOR ANSWERS, NOT WHEN AN AGENT FILES.
    ///
    /// Marking X superseded by an UNANSWERED Y must leave X authorising. The
    /// alternative opens a window where the old ruling is dead and the new one
    /// unanswered, so work gated on either has no authority at all — which is
    /// worse than the stale ruling this mechanism exists to retire.
    ///
    /// Both halves are asserted on ONE chain, because the interesting claim is
    /// that the same record changes verdict at the moment Y resolves and at no
    /// other time.
    #[test]
    fn a_superseded_card_keeps_its_authority_until_the_replacement_is_answered() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let old = card(&store, queen.id, "The old ruling", true);
        let replacement = card(&store, queen.id, "The replacement", false);
        store
            .supersede_decision_request(old, replacement, queen.id, "Re-scoped.")
            .unwrap();

        assert!(
            !store
                .get_decision_request(old)
                .unwrap()
                .supersession_effective,
            "while the replacement is UNANSWERED the old card must still authorise"
        );

        store
            .resolve_decision_request(replacement, "Do not", "", "test")
            .unwrap();

        assert!(
            store
                .get_decision_request(old)
                .unwrap()
                .supersession_effective,
            "once the operator answers the replacement the old card stops authorising"
        );
    }

    /// ⚠️ AN EDGE IS NOT A TERMINUS.
    ///
    /// Z supersedes Y supersedes X. A reader of X handed the direct pointer Y
    /// receives another dead card and is trusted to keep walking — which is the
    /// same failure one level down, and the exact mistake a prerequisite
    /// traversal made on this board the day this was built.
    #[test]
    fn a_chain_points_the_reader_at_the_end_rather_than_the_next_hop() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let first = card(&store, queen.id, "First", true);
        let second = card(&store, queen.id, "Second", true);
        let third = card(&store, queen.id, "Third", false);
        store
            .supersede_decision_request(first, second, queen.id, "Replaced once.")
            .unwrap();
        store
            .supersede_decision_request(second, third, queen.id, "Replaced again.")
            .unwrap();

        let read = store.get_decision_request(first).unwrap();
        assert_eq!(
            read.superseded_by,
            Some(second),
            "the direct pointer is still the next hop, unchanged"
        );
        assert_eq!(
            read.superseded_by_terminal,
            Some(third),
            "but the reader is pointed at the END of the chain"
        );
    }

    /// ⚠️ A CHAIN THAT LOOPS TERMINATES NOWHERE, so a reader walking it never
    /// reaches a live card. Refused at the write, checked by walking from the
    /// REPLACEMENT rather than by comparing the direct pointer — a direct-only
    /// check would happily admit the three-card loop this asserts.
    #[test]
    fn a_supersession_that_would_loop_is_refused() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let first = card(&store, queen.id, "First", true);
        let second = card(&store, queen.id, "Second", true);
        store
            .supersede_decision_request(first, second, queen.id, "Replaced.")
            .unwrap();

        assert!(
            matches!(
                store.supersede_decision_request(second, first, queen.id, "Back again."),
                Err(TaskStoreError::DecisionSupersessionCycle)
            ),
            "a two-card loop must be refused"
        );
        assert!(
            matches!(
                store.supersede_decision_request(first, first, queen.id, "Itself."),
                Err(TaskStoreError::DecisionSupersessionCycle)
            ),
            "and so must the degenerate self-reference"
        );
    }

    /// ⚠️ UNDOING IS HONEST ONLY WHILE NOTHING HAS CHANGED HANDS.
    ///
    /// Before the replacement is answered the old card is still authorising, so
    /// removing the pointer costs nobody anything. Afterwards, un-marking would
    /// restore authority the operator has already replaced — the erasure risk
    /// this whole mechanism avoids, arriving from the other side.
    #[test]
    fn a_supersession_can_be_undone_only_until_the_replacement_is_answered() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let old = card(&store, queen.id, "Filed by mistake", true);
        let replacement = card(&store, queen.id, "The replacement", false);
        store
            .supersede_decision_request(old, replacement, queen.id, "Wrong pointer.")
            .unwrap();

        let cleared = store.clear_decision_supersession(old, queen.id).unwrap();
        assert_eq!(
            cleared.superseded_by, None,
            "while the replacement is unanswered the mark comes straight off"
        );

        store
            .supersede_decision_request(old, replacement, queen.id, "Right this time.")
            .unwrap();
        store
            .resolve_decision_request(replacement, "Do not", "", "test")
            .unwrap();

        assert!(
            matches!(
                store.clear_decision_supersession(old, queen.id),
                Err(TaskStoreError::DecisionSupersessionEffective)
            ),
            "once the operator has answered the replacement, un-marking is refused"
        );
    }

    /// ⚠️ AN UNANSWERED CARD IS WITHDRAWN, NOT SUPERSEDED. Withdrawal already
    /// exists for that and already says the right thing; routing a pending card
    /// down this path would record a replacement for a question nobody answered.
    #[test]
    fn only_an_answered_decision_can_be_superseded() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let pending = card(&store, queen.id, "Nobody has answered this", false);
        let replacement = card(&store, queen.id, "The replacement", false);

        assert!(
            matches!(
                store.supersede_decision_request(pending, replacement, queen.id, "Replaced."),
                Err(TaskStoreError::DecisionNotResolved)
            ),
            "a pending card belongs on the withdrawal path"
        );
    }

    /// A request for a command, shaped as the store now requires (ADR 0129).
    fn command_request(
        worker_id: WorkerId,
        task_id: TaskId,
        command: &str,
    ) -> NewDecisionRequest<'_> {
        NewDecisionRequest {
            requesting_worker_id: worker_id,
            task_id: Some(task_id),
            kind: DecisionRequestKind::Approval,
            urgency: DecisionUrgency::Normal,
            title: "Create one formula column?",
            summary: "One metadata POST against contact.",
            reason: "The permission check denied it.",
            risk: "",
            evidence: "",
            suggested_action: "",
            allowed_actions: &[],
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: Some(command),
            requested_script: None,
        }
    }

    /// Looks up and spends a grant, as the permission hook's endpoint does for
    /// a command that runs no named script.
    fn use_grant(
        store: &TaskStore,
        worker_id: WorkerId,
        command: &str,
    ) -> Option<DecisionRequestId> {
        let grant = store.live_command_grant(worker_id, command).unwrap()?;
        let CommandGrantSource::Card(id) = grant.source.clone() else {
            panic!("these tests grant through cards");
        };
        store
            .spend_command_grant(&grant.source)
            .unwrap()
            .then_some(id)
    }

    const FORMULA_COLUMN: &str =
        "curl -sS -X POST https://example.crm.dynamics.com/api/data/v9.2/AttributeMetadata";

    /// A grant exists only when the operator pressed the button naming the command.
    ///
    /// The whole safety of this rests on an EQUALITY check rather than a reading
    /// of the operator's prose. Approving "the one contact formula-column test"
    /// is not approving a regex, and a decision that silently compiled to a
    /// permission pattern would trade a visible block for an invisible grant.
    ///
    /// The refusal case is the one that matters. An earlier version of this
    /// compared `resolution_action` against the action being written — the same
    /// string by construction — so it would have granted on ANY resolution,
    /// including a refusal. That is the shape of bug this test exists to catch.
    #[test]
    fn a_command_grant_needs_the_operator_to_press_the_button_that_names_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Create the formula column", "/workspace/d365")
            .unwrap();
        let command = FORMULA_COLUMN;

        // Declined: the operator dismissed it.
        let refused = store
            .create_decision_request(&command_request(queen.id, task.id, command))
            .unwrap();
        assert_eq!(
            refused.allowed_actions,
            vec![GRANT_COMMAND_ACTION.to_owned()],
            "swarm's grant is the only button a command request offers"
        );
        // THE BUTTON IS ONLY SAFE IF THE COMMAND COMES BACK WITH IT. It was
        // stored and never read, so the operator would have seen "Allow the
        // command shown in this request" with nothing shown. Asserted on the
        // record as returned, and again after a re-read, because those are two
        // different query paths and only one of them was ever exercised.
        assert_eq!(
            refused.requested_command.as_deref(),
            Some(command),
            "the operator must be able to read what the button would allow"
        );
        assert_eq!(
            store
                .get_decision_request(refused.id)
                .unwrap()
                .requested_command
                .as_deref(),
            Some(command),
            "and on a re-read, which is the path the control room uses"
        );
        assert!(
            store
                .list_decision_requests()
                .unwrap()
                .iter()
                .any(|entry| entry.id == refused.id
                    && entry.requested_command.as_deref() == Some(command)),
            "and in the inbox listing, which is where it is actually rendered"
        );
        store
            .resolve_decision_request(refused.id, OPERATOR_DISMISS_ACTION, "Not now", "inbox")
            .unwrap();
        assert_eq!(
            use_grant(&store, queen.id, command),
            None,
            "a refusal grants nothing"
        );

        // Approved by pressing the button that names the command.
        let approved = store
            .create_decision_request(&command_request(queen.id, task.id, command))
            .unwrap();
        store
            .resolve_decision_request(approved.id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        assert_eq!(
            use_grant(&store, queen.id, &format!("{command} --verbose")),
            None,
            "a different command is not covered, even one that starts the same"
        );
        assert_eq!(
            use_grant(&store, queen.id, command),
            Some(approved.id),
            "the approved command, exactly"
        );
        assert_eq!(use_grant(&store, queen.id, command), None, "and only once");
    }

    /// ⚠️ THE BUTTONS A WORKER WROTE ARE WHY 25 OF 29 APPROVALS GRANTED NOTHING.
    /// A request for a command is refused unless Swarm's grant is the only
    /// affirmative answer it offers, and unless it has a task to end with.
    #[test]
    fn a_command_request_cannot_offer_an_approval_that_grants_nothing() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let task = store
            .create_task("Run one command", "/workspace/d365")
            .unwrap();
        let look_alike = vec!["Grant permission to run it".to_owned()];
        let questions = vec![DecisionQuestion {
            header: "Run it?".into(),
            question: "May I run the command?".into(),
            options: vec!["Yes".into(), "No".into()],
            option_descriptions: BTreeMap::new(),
            multi_select: false,
        }];
        let base = command_request(queen.id, task.id, FORMULA_COLUMN);
        let refused = [
            NewDecisionRequest {
                allowed_actions: &look_alike,
                ..base.clone()
            },
            NewDecisionRequest {
                allowed_actions: &look_alike,
                operator_actions: &look_alike,
                ..base.clone()
            },
            NewDecisionRequest {
                questions: &questions,
                ..base.clone()
            },
            NewDecisionRequest {
                suggested_action: "Grant permission to run it",
                ..base.clone()
            },
            NewDecisionRequest {
                task_id: None,
                ..base.clone()
            },
            NewDecisionRequest {
                requested_command: Some("   "),
                ..base.clone()
            },
            NewDecisionRequest {
                requested_command: Some("echo safe\r rm -rf ~"),
                ..base.clone()
            },
            NewDecisionRequest {
                requested_command: Some("echo \u{202E}fe.sa"),
                ..base.clone()
            },
        ];
        for request in &refused {
            assert!(
                matches!(
                    store.create_decision_request(request),
                    Err(TaskStoreError::InvalidCommandDecision)
                ),
                "refused: {request:?}"
            );
        }
        let too_long = "x".repeat(MAX_COMMAND_BYTES + 1);
        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                requested_command: Some(&too_long),
                ..base.clone()
            }),
            Err(TaskStoreError::InvalidCommandDecision)
        ));

        for suggested in ["", GRANT_COMMAND_ACTION] {
            let created = store
                .create_decision_request(&NewDecisionRequest {
                    suggested_action: suggested,
                    requested_command: Some("cargo test --workspace\n\techo done"),
                    ..base.clone()
                })
                .unwrap();
            assert_eq!(
                created.allowed_actions,
                vec![GRANT_COMMAND_ACTION.to_owned()]
            );
        }
    }

    /// A task taken from Draft to Review, the last state before it can close.
    fn task_in_review(store: &TaskStore, title: &str) -> TaskId {
        let task = store.create_task(title, "/workspace/d365").unwrap().id;
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(task, state).unwrap();
        }
        task
    }

    /// ⚠️ AN ALLOW THAT COULD ONLY GRANT NOTHING (ADR 0148). On 2026-11-03 two
    /// command cards were filed 23 and 77 minutes after their task completed,
    /// both were pressed, and neither could grant. A command card on closed work is
    /// refused when it is filed, so the worker hears it at once.
    #[test]
    fn a_command_request_is_filed_only_on_an_open_task() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let completed = task_in_review(&store, "Finished");
        store
            .transition_task(completed, TaskState::Completed)
            .unwrap();
        let abandoned = store.create_task("Given up", "/workspace/d365").unwrap().id;
        store
            .transition_task(abandoned, TaskState::Abandoned)
            .unwrap();
        let removed = store.create_task("Retired", "/workspace/d365").unwrap().id;
        store
            .remove_task_as(removed, &TaskActivityActor::operator(), "Superseded")
            .unwrap();

        let before = store.list_decision_requests().unwrap().len();
        for closed in [completed, abandoned, removed] {
            assert!(
                matches!(
                    store.create_decision_request(&command_request(
                        queen.id,
                        closed,
                        FORMULA_COLUMN
                    )),
                    Err(TaskStoreError::CommandRequestTaskClosed)
                ),
                "a command card on closed work is refused"
            );
        }
        assert_eq!(
            store.list_decision_requests().unwrap().len(),
            before,
            "and nothing reaches the operator's inbox"
        );

        // Only a command card. A question about finished work can still have
        // an answer, so it files as before.
        let actions = vec!["Keep it".to_owned(), "Drop it".to_owned()];
        store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(completed),
                ..request(queen.id, &actions)
            })
            .unwrap();
        let open = task_in_review(&store, "Still open");
        store
            .create_decision_request(&command_request(queen.id, open, FORMULA_COLUMN))
            .unwrap();
    }

    /// The newest inbox invalidation, so a test can see whether one was written.
    fn last_decisions_event(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COALESCE(MAX(sequence), 0) FROM control_room_events WHERE kind = ?1",
                [ControlRoomEventKind::DecisionsChanged.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    /// Files a command card on `task`, a question on it and a command card on
    /// another task, runs `close`, and checks that only the first came down.
    fn closing_takes_the_command_card_down(
        store: &TaskStore,
        worker: WorkerId,
        path: &str,
        task: TaskId,
        close: impl FnOnce(),
    ) {
        let actions = vec!["Keep it".to_owned(), "Drop it".to_owned()];
        let file =
            |request: &NewDecisionRequest<'_>| store.create_decision_request(request).unwrap().id;
        let waiting = file(&command_request(worker, task, FORMULA_COLUMN));
        let question = file(&NewDecisionRequest {
            task_id: Some(task),
            ..request(worker, &actions)
        });
        let other_task = task_in_review(store, "Stays open");
        let elsewhere = file(&command_request(worker, other_task, FORMULA_COLUMN));
        let before = last_decisions_event(store);

        close();

        let withdrawn = store.get_decision_request(waiting).unwrap();
        assert_eq!(
            withdrawn.state,
            DecisionRequestState::Withdrawn,
            "{path}: the command card comes down"
        );
        assert_eq!(
            withdrawn.withdrawal_reason.as_deref(),
            Some(CLOSED_TASK_WITHDRAWAL),
            "{path}: and says why"
        );
        assert_eq!(
            withdrawn.withdrawn_by_worker_id, None,
            "{path}: Swarm withdrew it, not the worker"
        );
        assert_eq!(
            withdrawn.resolution_action, None,
            "{path}: nobody decided it"
        );
        assert!(
            last_decisions_event(store) > before,
            "{path}: an open inbox is told to drop it"
        );
        assert!(
            matches!(
                store.resolve_decision_request(waiting, GRANT_COMMAND_ACTION, "", "inbox"),
                Err(TaskStoreError::DecisionAlreadyResolved)
            ),
            "{path}: there is nothing left to press"
        );
        for (left, what) in [
            (question, "a question on the task"),
            (elsewhere, "another task's card"),
        ] {
            assert_eq!(
                store.get_decision_request(left).unwrap().state,
                DecisionRequestState::Pending,
                "{path}: {what} stays up"
            );
        }
    }

    /// Synchronises one Jira issue, To Do or Done, through a Hive binding.
    fn sync_launch_page_issue(store: &TaskStore, done: bool) -> swarm_domain::Task {
        use swarm_domain::{JiraProjectScope, JiraStatusMapping};

        let binding = store
            .upsert_jira_project_binding(&crate::JiraProjectBindingInput {
                project_id: "10001",
                project_key: "WEB",
                project_name: "Website Services",
                scope: JiraProjectScope::Hive,
                apiary_id: None,
            })
            .unwrap();
        let status = |id: &str, name: &str, task_state| JiraStatusMapping {
            jira_status_id: id.into(),
            jira_status_name: name.into(),
            task_state,
        };
        store
            .replace_jira_status_mappings(
                binding.id,
                &[
                    status("1", "To Do", TaskState::Ready),
                    status("5", "Done", TaskState::Completed),
                ],
            )
            .unwrap();
        let (status_id, status_name, remote_updated_at) = if done {
            ("5", "Done", "2026-11-03T12:05:00.000+0000")
        } else {
            ("1", "To Do", "2026-11-03T12:00:00.000+0000")
        };
        store
            .sync_jira_issues(
                binding.id,
                &[crate::JiraIssueSnapshot {
                    issue_id: "20001",
                    issue_key: "WEB-42",
                    summary: "Polish the launch page",
                    description: "",
                    status_id,
                    status_name,
                    assignee_account_id: None,
                    assignee_name: None,
                    reporter_name: None,
                    remote_updated_at,
                    priority: TaskPriority::Normal,
                }],
            )
            .unwrap()
            .remove(0)
    }

    /// ⚠️ EVERY WRITE THAT CLOSES A TASK TAKES ITS COMMAND CARDS DOWN (ADR 0148).
    /// A grant dies with its task, so a card left up waits for an Allow that
    /// grants nothing. Each way a task closes is driven through its own public
    /// path, because each writes the task's state with its own SQL.
    #[test]
    fn closing_a_task_any_way_takes_its_command_cards_down() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap().id;
        store
            .bind_worker_session(queen, WorkerSessionId::new())
            .unwrap();
        let check = |path: &str, task: TaskId, close: &dyn Fn()| {
            closing_takes_the_command_card_down(&store, queen, path, task, close);
        };

        let task = task_in_review(&store, "Approved");
        check("completed", task, &|| {
            store.transition_task(task, TaskState::Completed).unwrap();
        });

        let task = store.create_task("Given up", "/workspace/d365").unwrap().id;
        check("abandoned", task, &|| {
            store.transition_task(task, TaskState::Abandoned).unwrap();
        });

        let task = store.create_task("Retired", "/workspace/d365").unwrap().id;
        check("removed", task, &|| {
            store
                .remove_task_as(task, &TaskActivityActor::operator(), "Superseded")
                .unwrap();
        });

        let task = task_in_review(&store, "Ships later");
        store
            .transition_task(task, TaskState::AwaitingRelease)
            .unwrap();
        check("released", task, &|| {
            store
                .record_task_deployment(task, "production", "v1.0.0", 1_000)
                .unwrap();
            assert_eq!(store.get_task(task).unwrap().state, TaskState::Completed);
        });

        let task = sync_launch_page_issue(&store, false).id;
        check("closed in Jira", task, &|| {
            assert_eq!(
                sync_launch_page_issue(&store, true).state,
                TaskState::Completed
            );
        });
    }

    /// ⚠️ A SESSION ENDING TAKES ITS COMMAND CARDS DOWN (ADR 0148). A grant
    /// belongs to the session that asked, so a card it leaves behind waits for
    /// an Allow that grants nothing. Measured 2026-10-31: a session ended 70
    /// seconds before the operator pressed Allow on its card. The continuation
    /// handover is covered beside its own fixture in `conversation_recovery`.
    /// ADR 0307: a button chosen at an approval card's own question in the
    /// worker's terminal resolves that card, delivered, from that worker's live
    /// session only, and only with one of its own buttons.
    #[test]
    fn a_terminal_choice_resolves_only_the_askers_own_card_from_its_live_session() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let other = store
            .create_worker(
                "Other",
                ProviderKind::ClaudeCode,
                "/workspace/other",
                false,
                1,
            )
            .unwrap();
        let (session, other_session) = (WorkerSessionId::new(), WorkerSessionId::new());
        store.bind_worker_session(queen.id, session).unwrap();
        store.bind_worker_session(other.id, other_session).unwrap();
        let actions = vec!["Keep it".to_owned(), "Drop it".to_owned()];
        let card = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap()
            .id;
        let refused = |worker, session, action: &str| {
            matches!(
                store.resolve_decision_action_from_terminal(card, worker, session, action, ""),
                Err(TaskStoreError::InvalidDecisionResolution)
            )
        };
        assert!(
            refused(other.id, other_session, "Keep it"),
            "another worker"
        );
        assert!(
            refused(queen.id, other_session, "Keep it"),
            "another session"
        );
        assert!(refused(queen.id, session, "Keep it later"), "not a button");
        assert!(
            refused(queen.id, session, OPERATOR_DISMISS_ACTION),
            "a dismissal"
        );
        // A command card's grant and an order card's record are pressed on the
        // card, never in a terminal. Each offers one button and a terminal
        // question at least two, so no capture matches one; this holds anyway.
        let task = task_in_review(&store, "Still open");
        let command = store
            .create_decision_request(&command_request(queen.id, task, FORMULA_COLUMN))
            .unwrap()
            .id;
        let order = store
            .file_operator_order_card(
                queen.id,
                None,
                "Only fictional workers tonight",
                swarm_domain::OrderEnd::UntilLifted,
                None,
                1_797_000_000,
            )
            .unwrap()
            .id;
        for (card, action) in [
            (command, GRANT_COMMAND_ACTION),
            (order, swarm_domain::RECORD_ORDER_ACTION),
        ] {
            assert!(matches!(
                store.resolve_decision_action_from_terminal(card, queen.id, session, action, ""),
                Err(TaskStoreError::InvalidDecisionResolution)
            ));
        }
        assert_eq!(
            store.get_decision_request(card).unwrap().state,
            DecisionRequestState::Pending
        );

        let resolved = store
            .resolve_decision_action_from_terminal(card, queen.id, session, "Drop it", "")
            .unwrap();
        assert_eq!(resolved.resolution_action.as_deref(), Some("Drop it"));
        assert_eq!(resolved.resolution_surface, "verified_terminal");
        assert_eq!(
            resolved.delivery_state,
            Some(DecisionDeliveryState::Delivered)
        );
        assert!(
            store
                .claim_decision_deliveries(i64::MAX)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_session_ending_takes_its_command_cards_down() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let other = store
            .create_worker(
                "Other",
                ProviderKind::ClaudeCode,
                "/workspace/other",
                false,
                1,
            )
            .unwrap();
        let other_session = WorkerSessionId::new();
        store.bind_worker_session(other.id, other_session).unwrap();
        let task = task_in_review(&store, "Still open");
        let actions = vec!["Keep it".to_owned(), "Drop it".to_owned()];
        let ends_its_cards = |path: &str, end: &dyn Fn(WorkerSessionId)| {
            let session = WorkerSessionId::new();
            store.bind_worker_session(queen.id, session).unwrap();
            let waiting = store
                .create_decision_request(&command_request(queen.id, task, FORMULA_COLUMN))
                .unwrap()
                .id;
            let question = store
                .create_decision_request(&NewDecisionRequest {
                    task_id: Some(task),
                    ..request(queen.id, &actions)
                })
                .unwrap()
                .id;
            let elsewhere = store
                .create_decision_request(&command_request(other.id, task, FORMULA_COLUMN))
                .unwrap()
                .id;

            end(session);

            let withdrawn = store.get_decision_request(waiting).unwrap();
            assert_eq!(
                withdrawn.state,
                DecisionRequestState::Withdrawn,
                "{path}: the command card comes down"
            );
            assert_eq!(
                withdrawn.withdrawal_reason.as_deref(),
                Some(ENDED_SESSION_WITHDRAWAL),
                "{path}: and says why"
            );
            assert!(
                matches!(
                    store.resolve_decision_request(waiting, GRANT_COMMAND_ACTION, "", "inbox"),
                    Err(TaskStoreError::DecisionAlreadyResolved)
                ),
                "{path}: there is nothing left to press"
            );
            for (left, what) in [
                (question, "a question"),
                (elsewhere, "another session's card"),
            ] {
                assert_eq!(
                    store.get_decision_request(left).unwrap().state,
                    DecisionRequestState::Pending,
                    "{path}: {what} stays up"
                );
            }
        };

        ends_its_cards("released", &|session| {
            assert!(store.release_worker_session(session).unwrap());
        });
        ends_its_cards("missing from the terminal host", &|session| {
            assert_eq!(
                store
                    .release_missing_worker_sessions(&HashSet::from([other_session]))
                    .unwrap(),
                vec![session]
            );
        });
    }

    /// Ends a session with a bare write, as no path in the store does.
    fn end_session_by_raw_write(store: &TaskStore, session: WorkerSessionId) {
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE worker_sessions SET ended_at = unixepoch() WHERE session_id = ?1",
                [session.to_string()],
            )
            .unwrap();
    }

    /// A grant ends with its task or with the session that asked, and is spent
    /// only by the worker it was granted to.
    #[test]
    fn a_grant_ends_with_its_task_or_its_session_and_belongs_to_one_worker() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let other = store
            .create_worker(
                "Other",
                ProviderKind::ClaudeCode,
                "/workspace/other",
                false,
                1,
            )
            .unwrap();
        store
            .bind_worker_session(other.id, WorkerSessionId::new())
            .unwrap();
        let asking = WorkerSessionId::new();
        store.bind_worker_session(queen.id, asking).unwrap();
        let file = |task_id: TaskId| {
            store
                .create_decision_request(&command_request(queen.id, task_id, FORMULA_COLUMN))
                .unwrap()
                .id
        };
        let press = |decision: DecisionRequestId| {
            store
                .resolve_decision_request(decision, GRANT_COMMAND_ACTION, "", "inbox")
                .unwrap();
        };

        let task = store
            .create_task("Leaves the board", "/workspace/d365")
            .unwrap();
        press(file(task.id));
        assert_eq!(
            use_grant(&store, other.id, FORMULA_COLUMN),
            None,
            "another worker cannot spend it"
        );
        let late = file(task.id);
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET state = 'completed' WHERE id = ?1",
                [task.id.to_string()],
            )
            .unwrap();
        assert_eq!(
            use_grant(&store, queen.id, FORMULA_COLUMN),
            None,
            "a grant dies with its task"
        );
        press(late);
        let deliveries = store.claim_decision_deliveries(100).unwrap();
        assert_eq!(
            deliveries
                .iter()
                .find(|delivery| delivery.decision_id == late)
                .map(|delivery| delivery.command.clone()),
            Some(CommandGrantOutcome::NotGranted {
                command: FORMULA_COLUMN.to_owned()
            }),
            "one pressed after its task left the board is not a grant, and the worker is told so"
        );

        // However the session ends, a stand-down, a restart or a crash, the
        // next one does not inherit the grant.
        let task = store
            .create_task("Stays on the board", "/workspace/d365")
            .unwrap();
        press(file(task.id));
        let unpressed = file(task.id);
        // Outside the paths that take its cards down (ADR 0148), so what this
        // exercises is the resolve's own check.
        end_session_by_raw_write(&store, asking);
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        assert_eq!(
            use_grant(&store, queen.id, FORMULA_COLUMN),
            None,
            "a second session does not inherit a grant made for the first"
        );
        press(unpressed);
        assert_eq!(
            use_grant(&store, queen.id, FORMULA_COLUMN),
            None,
            "nor one pressed after the session that asked had ended"
        );
        let deliveries = store.claim_decision_deliveries(100).unwrap();
        assert_eq!(
            deliveries
                .iter()
                .find(|delivery| delivery.decision_id == unpressed)
                .map(|delivery| delivery.command.clone()),
            Some(CommandGrantOutcome::NotGranted {
                command: FORMULA_COLUMN.to_owned()
            }),
            "and the worker is told no grant was made, so it asks again"
        );
        press(file(task.id));
        assert!(
            use_grant(&store, queen.id, FORMULA_COLUMN).is_some(),
            "the new session can ask for its own"
        );
    }

    /// A command request can name the script it runs and the hash Swarm took
    /// of it; the operator reads both on the card and the grant carries both,
    /// so the check at run time has something to compare (ADR 0129).
    #[test]
    fn a_grant_carries_the_script_and_hash_it_was_filed_with() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Run one script", "/workspace/d365")
            .unwrap();
        let script = swarm_domain::RequestedScript {
            path: "/srv/app/release.sh".into(),
            sha256: "ab".repeat(32),
        };
        let kept = crate::ScriptSnapshot {
            text: Some("#!/bin/sh\nexec ./deploy --slot \"$1\"\n".into()),
            withheld: None,
        };
        let filed = |script: &swarm_domain::RequestedScript| crate::FiledScript {
            script: script.clone(),
            snapshot: kept.clone(),
        };
        let base = command_request(queen.id, task.id, "/srv/app/release.sh --slot staging");
        for refused in [
            swarm_domain::RequestedScript {
                path: "release.sh".into(),
                ..script.clone()
            },
            swarm_domain::RequestedScript {
                path: "/srv/app/release.sh\n/srv/app/other.sh".into(),
                ..script.clone()
            },
            swarm_domain::RequestedScript {
                sha256: "AB".repeat(32),
                ..script.clone()
            },
            swarm_domain::RequestedScript {
                sha256: "ab".repeat(31),
                ..script.clone()
            },
        ] {
            assert!(
                matches!(
                    store.create_decision_request(&NewDecisionRequest {
                        requested_script: Some(&filed(&refused)),
                        ..base.clone()
                    }),
                    Err(TaskStoreError::InvalidCommandDecision)
                ),
                "refused: {refused:?}"
            );
        }
        let actions = vec!["Go".to_owned()];
        assert!(
            matches!(
                store.create_decision_request(&NewDecisionRequest {
                    requested_script: Some(&filed(&script)),
                    ..request(queen.id, &actions)
                }),
                Err(TaskStoreError::InvalidCommandDecision)
            ),
            "a script means nothing without the command that runs it"
        );

        let decision = store
            .create_decision_request(&NewDecisionRequest {
                requested_script: Some(&filed(&script)),
                ..base.clone()
            })
            .unwrap();
        assert_eq!(decision.requested_script.as_ref(), Some(&script));
        assert_eq!(
            store
                .get_decision_request(decision.id)
                .unwrap()
                .requested_script
                .as_ref(),
            Some(&script),
            "and on a re-read, which is what the card shows"
        );
        store
            .resolve_decision_request(decision.id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        assert_eq!(
            store
                .live_command_grant(queen.id, "/srv/app/release.sh --slot staging")
                .unwrap(),
            Some(LiveCommandGrant {
                source: CommandGrantSource::Card(decision.id),
                script: Some(script),
            })
        );
    }

    /// A card keeps the text of the script it hashed, or says why it kept
    /// none: never both or neither, and never more text than the cap, so
    /// whoever answers reads what the hash pins (ADR 0187).
    #[test]
    fn a_card_keeps_its_scripts_text_or_says_why_it_kept_none() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Run one script", "/workspace/d365")
            .unwrap();
        let filed = |snapshot: crate::ScriptSnapshot| crate::FiledScript {
            script: swarm_domain::RequestedScript {
                path: "/srv/app/release.sh".into(),
                sha256: "ab".repeat(32),
            },
            snapshot,
        };
        let base = command_request(queen.id, task.id, "/srv/app/release.sh --slot staging");
        for snapshot in [
            crate::ScriptSnapshot::default(),
            crate::ScriptSnapshot {
                text: Some("echo".into()),
                withheld: Some("why".into()),
            },
            crate::ScriptSnapshot {
                text: Some("#".repeat(crate::MAX_SCRIPT_TEXT_BYTES + 1)),
                withheld: None,
            },
            crate::ScriptSnapshot {
                text: None,
                withheld: Some("  ".into()),
            },
        ] {
            assert!(
                matches!(
                    store.create_decision_request(&NewDecisionRequest {
                        requested_script: Some(&filed(snapshot.clone())),
                        ..base.clone()
                    }),
                    Err(TaskStoreError::InvalidCommandDecision)
                ),
                "refused: {snapshot:?}"
            );
        }
        for kept in [
            crate::ScriptSnapshot {
                text: Some("#!/bin/sh\nexec ./deploy --slot \"$1\"\n".into()),
                withheld: None,
            },
            crate::ScriptSnapshot {
                text: None,
                withheld: Some("Line 3 looks like a GitHub token.".into()),
            },
        ] {
            let card = store
                .create_decision_request(&NewDecisionRequest {
                    requested_script: Some(&filed(kept.clone())),
                    ..base.clone()
                })
                .unwrap();
            assert_eq!(
                store.decision_script(card.id).unwrap(),
                Some(filed(kept)),
                "what was kept is read back for whoever answers"
            );
        }
        let no_script = store.create_decision_request(&base).unwrap();
        assert_eq!(store.decision_script(no_script.id).unwrap(), None);
        assert!(matches!(
            store.decision_script(DecisionRequestId::new()),
            Err(TaskStoreError::DecisionNotFound)
        ));
    }

    /// The worker is told from the grant table, not the button label, whether
    /// its command may run.
    #[test]
    fn the_delivery_says_whether_a_command_was_granted() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let task = store
            .create_task("Run one command", "/workspace/d365")
            .unwrap();
        let granted = store
            .create_decision_request(&command_request(queen.id, task.id, FORMULA_COLUMN))
            .unwrap();
        store
            .resolve_decision_request(granted.id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        let declined = store
            .create_decision_request(&command_request(queen.id, task.id, FORMULA_COLUMN))
            .unwrap();
        store
            .resolve_decision_request(declined.id, OPERATOR_DISMISS_ACTION, "No", "inbox")
            .unwrap();
        let actions = vec!["Merge it".to_owned()];
        let approval = store
            .create_decision_request(&NewDecisionRequest {
                kind: DecisionRequestKind::Approval,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(approval.id, "Merge it", "", "inbox")
            .unwrap();

        let deliveries = store.claim_decision_deliveries(100).unwrap();
        let outcome = |id: DecisionRequestId| {
            deliveries
                .iter()
                .find(|delivery| delivery.decision_id == id)
                .map(|delivery| (delivery.command.clone(), delivery.approval))
                .unwrap()
        };
        let command = FORMULA_COLUMN.to_owned();
        assert_eq!(
            outcome(granted.id),
            (
                CommandGrantOutcome::Granted {
                    command: command.clone()
                },
                true
            )
        );
        assert_eq!(
            outcome(declined.id),
            (CommandGrantOutcome::NotGranted { command }, true)
        );
        assert_eq!(
            outcome(approval.id),
            (CommandGrantOutcome::NotRequested, true)
        );
    }

    /// A worker holding an Active task in a running session, which is where
    /// a refusal is reported from (ADR 0130).
    fn refusal_fixture(store: &TaskStore) -> (WorkerId, WorkerSessionId, TaskId) {
        let worker = store
            .create_worker(
                "Refused",
                ProviderKind::ClaudeCode,
                "/workspace/refused",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let task = store
            .create_task("Swap the staging slot", "/workspace/refused")
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &crate::TaskActivityActor::operator())
            .unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        (worker.id, session, task.id)
    }

    fn refusal_wording(approval: &FollowedApproval) -> RefusalWording {
        RefusalWording {
            title: "Allow the command auto mode refused?".into(),
            summary: format!("Refused after you approved \"{}\".", approval.action),
            reason: "Swarm filed this when the worker's Claude reported the refusal.".into(),
            risk: "Runs exactly this command once.".into(),
            evidence: format!("The approval it followed: {}.", approval.decision_id),
        }
    }

    fn file_refusal(
        store: &TaskStore,
        worker_id: WorkerId,
        session_id: WorkerSessionId,
        command: &str,
    ) -> RefusedCommandFiling {
        store
            .file_refused_command(
                &RefusedCommand {
                    worker_id,
                    session_id,
                    command,
                    reason: "[Production Deploy]",
                },
                refusal_wording,
            )
            .unwrap()
    }

    /// An approval on the worker's task as the operator pressed it.
    fn approve(
        store: &TaskStore,
        worker_id: WorkerId,
        task_id: TaskId,
        action: &str,
    ) -> DecisionRequestId {
        let actions = vec![action.to_owned()];
        let approval = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                kind: DecisionRequestKind::Approval,
                ..request(worker_id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(approval.id, action, "", "inbox")
            .unwrap();
        approval.id
    }

    const SLOT_SWAP: &str =
        "cd /workspace/refused && az webapp deployment slot swap --slot staging";

    /// ⚠️ SWARM ASKS ONLY AFTER THE OPERATOR APPROVED SOMETHING ON THE TASK.
    /// A dismissal approves nothing, a ruling on a question is not an
    /// approval, and a command request's own grant is not a ruling on the
    /// work, so none of them lets a refusal reach the operator as a card.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn a_refusal_is_asked_about_only_after_an_approval_on_the_workers_task() {
        let store = TaskStore::in_memory().unwrap();
        let idle = store
            .create_worker(
                "Idle",
                ProviderKind::ClaudeCode,
                "/workspace/idle",
                false,
                1,
            )
            .unwrap();
        let idle_session = WorkerSessionId::new();
        store.bind_worker_session(idle.id, idle_session).unwrap();
        assert_eq!(
            file_refusal(&store, idle.id, idle_session, SLOT_SWAP),
            RefusedCommandFiling::NoTask
        );

        let (worker, session, task) = refusal_fixture(&store);
        assert_eq!(
            file_refusal(&store, worker, session, SLOT_SWAP),
            RefusedCommandFiling::NoApproval,
            "nothing approved yet"
        );
        let actions = vec!["Swap the slot".to_owned()];
        let dismissed = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                ..request(worker, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(dismissed.id, OPERATOR_DISMISS_ACTION, "No", "inbox")
            .unwrap();
        let input = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task),
                ..request(worker, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(input.id, "Swap the slot", "", "inbox")
            .unwrap();
        let granted = store
            .create_decision_request(&command_request(worker, task, "./other-command"))
            .unwrap();
        store
            .resolve_decision_request(granted.id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task),
                kind: DecisionRequestKind::Approval,
                ..request(worker, &actions)
            })
            .unwrap();
        assert_eq!(
            file_refusal(&store, worker, session, SLOT_SWAP),
            RefusedCommandFiling::NoApproval,
            "a dismissal, an answered input, a command grant and a pending approval approve nothing"
        );

        let approval = approve(&store, worker, task, "Swap the slot");
        let RefusedCommandFiling::Asked {
            decision_id,
            approval: followed,
            new: true,
        } = file_refusal(&store, worker, session, SLOT_SWAP)
        else {
            panic!("an approval on the task lets Swarm ask");
        };
        assert_eq!(
            followed,
            FollowedApproval {
                decision_id: approval,
                task_id: task,
                action: "Swap the slot".to_owned()
            }
        );
        let filed = store.get_decision_request(decision_id).unwrap();
        assert_eq!(filed.requesting_worker_id, worker);
        assert_eq!(filed.task_id, Some(task));
        assert_eq!(filed.requested_command.as_deref(), Some(SLOT_SWAP));
        assert_eq!(
            filed.allowed_actions,
            vec![GRANT_COMMAND_ACTION.to_owned()],
            "Swarm's grant is the only button, and the worker wrote none"
        );
        assert_eq!(filed.title, "Allow the command auto mode refused?");
        assert_eq!(
            filed.command_refusal,
            Some(swarm_domain::CommandRefusal {
                reason: "[Production Deploy]".to_owned(),
                follows_decision_id: approval
            })
        );

        store
            .resolve_decision_request(decision_id, GRANT_COMMAND_ACTION, "", "inbox")
            .unwrap();
        assert_eq!(
            use_grant(&store, worker, SLOT_SWAP),
            Some(decision_id),
            "pressing it is the same grant a worker's own request makes"
        );
        assert_eq!(use_grant(&store, worker, SLOT_SWAP), None, "once");
    }

    /// A refused command is asked about once while it waits, and a worker
    /// has at most a few waiting, so a loop of refusals cannot flood the
    /// inbox. A worker's own command requests do not count against it.
    #[test]
    fn a_refused_command_is_asked_about_once_and_few_wait_per_worker() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, session, task) = refusal_fixture(&store);
        store
            .create_decision_request(&command_request(worker, task, "./its-own-request"))
            .unwrap();
        approve(&store, worker, task, "Swap the slot");
        let asked = |command: &str| match file_refusal(&store, worker, session, command) {
            RefusedCommandFiling::Asked {
                decision_id, new, ..
            } => Some((decision_id, new)),
            _ => None,
        };

        let (first, new) = asked(SLOT_SWAP).unwrap();
        assert!(new);
        assert_eq!(
            asked(SLOT_SWAP),
            Some((first, false)),
            "the same command again points at the card already up"
        );
        assert!(asked("cd /workspace/refused && ./second").unwrap().1);
        assert!(asked("cd /workspace/refused && ./third").unwrap().1);
        assert_eq!(
            file_refusal(&store, worker, session, "cd /workspace/refused && ./fourth"),
            RefusedCommandFiling::TooMany
        );
        assert_eq!(
            asked(SLOT_SWAP),
            Some((first, false)),
            "a waiting card is still pointed at when the worker is at its bound"
        );

        store
            .resolve_decision_request(first, OPERATOR_DISMISS_ACTION, "Not now", "inbox")
            .unwrap();
        let (again, new) = asked(SLOT_SWAP).unwrap();
        assert!(
            new && again != first,
            "once answered, a new refusal is a new question"
        );
    }

    /// Moves a ruling's timestamp so a test's ordering is decided by intent
    /// rather than by whether two writes land in the same second.
    fn backdate_resolution(store: &TaskStore, id: DecisionRequestId, seconds: i64) {
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE decision_requests SET resolved_at = resolved_at - ?2 WHERE id = ?1",
                rusqlite::params![id.to_string(), seconds],
            )
            .unwrap();
    }

    fn request(worker_id: WorkerId, actions: &[String]) -> NewDecisionRequest<'_> {
        NewDecisionRequest {
            requesting_worker_id: worker_id,
            task_id: None,
            kind: DecisionRequestKind::Input,
            urgency: DecisionUrgency::Normal,
            title: "Choose the rollout window",
            summary: "Whether to proceed, and what it costs if we do not.",
            reason: "The change is ready but needs operator timing.",
            risk: "An active user could see a brief reconnect.",
            evidence: "All automated checks passed.",
            suggested_action: "Deploy after the current session.",
            allowed_actions: actions,
            operator_actions: &[],
            questions: &[],
            deadline: None,
            requested_command: None,
            requested_script: None,
        }
    }

    /// A task a worker is actively holding, which is the shape that stalled.
    fn parked_fixture(store: &TaskStore) -> (WorkerId, TaskId) {
        let worker = store
            .create_worker(
                "Park fixture",
                swarm_domain::ProviderKind::ClaudeCode,
                "/workspace/park",
                false,
                1,
            )
            .unwrap();
        let task = store
            .create_task("Operator-only console step", "/workspace/park")
            .unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Ready)
            .unwrap();
        store
            .assign_task_to_worker_as(task.id, worker.id, &crate::TaskActivityActor::operator())
            .unwrap();
        store
            .transition_task(task.id, swarm_domain::TaskState::Active)
            .unwrap();
        (worker.id, task.id)
    }

    /// ⚠️ THE REGRESSION TEST FOR THE OWNERSHIP HOLE. Before this, answering
    /// handed the task straight back to a worker that could not act, and it sat
    /// Active firing `stale_owned_work_attention` until somebody noticed.
    #[test]
    fn an_action_the_operator_takes_on_themselves_parks_its_task() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec![
            "File it now in Play Console".to_owned(),
            "Let the worker proceed".to_owned(),
        ];
        let mine = vec!["File it now in Play Console".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(
                created.id,
                "File it now in Play Console",
                "",
                "control_room",
            )
            .unwrap();

        let task = store.get_task(task_id).unwrap();
        assert_eq!(task.state, swarm_domain::TaskState::Blocked);
        assert_eq!(
            task.park,
            Some(swarm_domain::TaskPark::OperatorDeferral),
            "it must show under Needs you / Parked"
        );
        assert_eq!(
            task.assigned_worker_id,
            Some(worker),
            "parked work is resting, not reassigned"
        );
    }

    /// ADR 0329: pressing "I ran the command" used to park the task as theirs
    /// and ask them for it again. It goes back to its worker at once, as it did
    /// after the second press. An option that leaves them the step still parks.
    #[test]
    fn an_answer_that_says_it_is_already_done_parks_nothing() {
        for (pressed, owed) in [
            ("I ran the command: the environment has it", false),
            ("Done", false),
            ("I will run it tonight", true),
            ("An editor will do it", true),
        ] {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace").unwrap();
            let (worker, task_id) = parked_fixture(&store);
            let actions = vec![pressed.to_owned(), "Leave it".to_owned()];
            let mine = vec![pressed.to_owned()];
            let created = store
                .create_decision_request(&NewDecisionRequest {
                    task_id: Some(task_id),
                    operator_actions: &mine,
                    ..request(queen.id, &actions)
                })
                .unwrap();
            store
                .resolve_decision_request(created.id, pressed, "", "control_room")
                .unwrap();

            let task = store.get_task(task_id).unwrap();
            assert_eq!(
                (
                    task.state,
                    task.park,
                    store.operator_waits(0).unwrap().len()
                ),
                if owed {
                    (
                        swarm_domain::TaskState::Blocked,
                        Some(swarm_domain::TaskPark::OperatorDeferral),
                        1,
                    )
                } else {
                    (swarm_domain::TaskState::Ready, None, 0)
                },
                "{pressed}"
            );
            assert_eq!(task.assigned_worker_id, Some(worker), "{pressed}");
        }
    }

    /// Queen filed the card, so the answer is typed to her. The worker gets it
    /// in the brief its task comes back with, the note beside the button too.
    #[test]
    fn an_answer_that_says_it_is_done_reaches_the_worker_in_its_brief() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec!["I ran the command".to_owned(), "Leave it".to_owned()];
        let mine = vec!["I ran the command".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(
                created.id,
                "I ran the command",
                "It printed two warnings.",
                "control_room",
            )
            .unwrap();

        let told = store
            .take_untold_answer(task_id, worker)
            .unwrap()
            .expect("the worker is owed the answer");
        assert_eq!(told.needs, "Choose the rollout window");
        assert_eq!(
            told.answer,
            "I ran the command\nTheir note: It printed two warnings."
        );
        let back: String = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT note FROM task_activity WHERE task_id = ?1 AND to_state = 'ready'
                 ORDER BY sequence DESC LIMIT 1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            back,
            "Came back by itself: the operator answered \"Choose the rollout window\": \"I ran \
             the command\nTheir note: It printed two warnings.\". Go on from their answer."
        );
    }

    /// The longest note the operator can write goes with the answer, cut to
    /// what a wait holds, and never makes the press fail.
    #[test]
    fn an_answer_that_says_it_is_done_takes_the_longest_note() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec!["I ran the command".to_owned(), "Leave it".to_owned()];
        let mine = vec!["I ran the command".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        let note = "x".repeat(super::MAX_RESOLUTION_NOTE_BYTES);
        store
            .resolve_decision_request(created.id, "I ran the command", &note, "control_room")
            .unwrap();

        let told = store.take_untold_answer(task_id, worker).unwrap().unwrap();
        assert_eq!(
            told.answer.chars().count(),
            crate::MAX_OPERATOR_WAIT_ANSWER_CHARS
        );
        assert!(
            told.answer
                .starts_with("I ran the command\nTheir note: xxx")
        );
    }

    /// On its own card the worker is typed the answer, so its work is not
    /// taken out of its hands. Finished work stays where the answer found it.
    #[test]
    fn an_answer_that_says_it_is_done_leaves_work_that_needs_no_telling() {
        use swarm_domain::TaskState::{Active, AwaitingRelease, Review};
        for (state, own_card) in [(Active, true), (Review, false), (AwaitingRelease, false)] {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace").unwrap();
            let (worker, task_id) = parked_fixture(&store);
            if state != Active {
                store.transition_task(task_id, Review).unwrap();
            }
            if state == AwaitingRelease {
                store.transition_task(task_id, AwaitingRelease).unwrap();
            }
            let actions = vec!["I ran the command".to_owned(), "Leave it".to_owned()];
            let mine = vec!["I ran the command".to_owned()];
            let created = store
                .create_decision_request(&NewDecisionRequest {
                    task_id: Some(task_id),
                    operator_actions: &mine,
                    ..request(if own_card { worker } else { queen.id }, &actions)
                })
                .unwrap();
            let before = store.get_task(task_id).unwrap().state;
            store
                .resolve_decision_request(created.id, "I ran the command", "", "control_room")
                .unwrap();

            let task = store.get_task(task_id).unwrap();
            assert_eq!((before, task.state, task.park), (state, state, None));
            assert!(store.operator_waits(0).unwrap().is_empty(), "{state}");
        }
    }

    /// ⚠️ THE PARK MUST BE READABLE BY THE REVIEW IT RESTS IN, and it was not.
    ///
    /// Parking writes into `queen_task_review_receipts`, whose rows the Queen
    /// review reads back as `QueenReviewDispositionInput` with unknown fields
    /// refused. The park wrote its own ad-hoc shape — `{"action":…,
    /// "decision_id":…}` — so every review that touched a parked task failed its
    /// integrity check, the whole review never reached Queen, and automation
    /// stopped on "Swarm could not confirm the last review reached Queen" until
    /// the operator pressed Resume. On this Hive it failed 229 times from the
    /// first park (2026-09-22 03:10 UTC) onward. The test above proved the park
    /// happened and never read it back, which is how it shipped.
    #[test]
    fn a_parked_task_can_still_be_reviewed() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (_, task_id) = parked_fixture(&store);
        let actions = vec![
            "Push the fix myself".to_owned(),
            "Let the worker proceed".to_owned(),
        ];
        let mine = vec!["Push the fix myself".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "Push the fix myself", "", "control_room")
            .unwrap();

        let snapshot = store
            .queen_task_review_snapshot(task_id)
            .expect("a parked task must not make its own review unreadable");
        let saved = snapshot
            .previous_assessment
            .expect("the park is recorded as the operator's deferral");
        assert_eq!(
            saved.assessment.kind,
            swarm_domain::QueenReviewDispositionKind::OperatorDeferral
        );
        assert_eq!(saved.assessment.operator_decision_id, Some(created.id));
    }

    /// ⚠️ ROWS ALREADY WRITTEN IN THE OLD SHAPE ARE REPAIRED ON UPGRADE. Fixing
    /// the writer stops new ones; the ones already on an operator's disk keep
    /// breaking every review that touches their task until rewritten. This plants
    /// the exact shape the old writer stored, rewinds the database to 192, and
    /// requires the review to load after reopening.
    #[test]
    fn a_park_recorded_in_the_old_shape_is_repaired_on_upgrade() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("swarm.sqlite3");
        let (task_id, decision_id) = {
            let store = TaskStore::open(&path).unwrap();
            let queen = store.ensure_queen("/workspace").unwrap();
            let (_, task_id) = parked_fixture(&store);
            let actions = vec![
                "Push the fix myself".to_owned(),
                "Let it proceed".to_owned(),
            ];
            let mine = vec!["Push the fix myself".to_owned()];
            let created = store
                .create_decision_request(&NewDecisionRequest {
                    task_id: Some(task_id),
                    operator_actions: &mine,
                    ..request(queen.id, &actions)
                })
                .unwrap();
            store
                .resolve_decision_request(created.id, "Push the fix myself", "", "control_room")
                .unwrap();
            let legacy = serde_json::json!({
                "source": "operator_resolution",
                "decision_id": created.id.to_string(),
                "action": "Push the fix myself",
                "parked_from_state": "active",
            })
            .to_string();
            let connection = store.connection().unwrap();
            connection
                .execute(
                    "UPDATE queen_task_review_receipts SET input_payload = ?1 WHERE task_id = ?2",
                    params![legacy, task_id.to_string()],
                )
                .unwrap();
            connection.pragma_update(None, "user_version", 192).unwrap();
            drop(connection);
            // The planted shape really does break the review, or this test
            // would pass whether or not the repair ran.
            assert!(store.queen_task_review_snapshot(task_id).is_err());
            (task_id, created.id)
        };

        let upgraded = TaskStore::open(&path).unwrap();
        let snapshot = upgraded
            .queen_task_review_snapshot(task_id)
            .expect("the upgrade must repair the park so the review can read it");
        let saved = snapshot.previous_assessment.expect("still recorded");
        assert_eq!(saved.assessment.operator_decision_id, Some(decision_id));
        assert!(saved.assessment.condition.contains("Push the fix myself"));
    }

    /// The marking is an offer. If the operator picks something else, the task
    /// goes back to the worker exactly as it always did.
    #[test]
    fn marking_an_option_parks_nothing_until_the_operator_picks_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (_, task_id) = parked_fixture(&store);
        let actions = vec![
            "File it now in Play Console".to_owned(),
            "Let the worker proceed".to_owned(),
        ];
        let mine = vec!["File it now in Play Console".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "Let the worker proceed", "", "control_room")
            .unwrap();

        let task = store.get_task(task_id).unwrap();
        assert_eq!(task.state, swarm_domain::TaskState::Active);
        assert_eq!(
            task.park, None,
            "a worker must not be able to park its own work"
        );
    }

    /// A marked label nobody can press is a park that silently never fires, so
    /// it is refused where someone is still looking.
    #[test]
    fn a_marked_action_must_be_one_of_the_offered_ones() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["Proceed".to_owned(), "Hold".to_owned()];
        let stray = vec!["Something nobody offered".to_owned()];
        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                operator_actions: &stray,
                ..request(queen.id, &actions)
            }),
            Err(TaskStoreError::InvalidDecisionActions)
        ));
    }

    /// A decision with nothing linked parks nothing and must not fail: there is
    /// simply no task to rest.
    #[test]
    fn a_marked_action_with_no_linked_task_resolves_without_parking() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["I will do it".to_owned(), "You do it".to_owned()];
        let mine = vec!["I will do it".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: None,
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        assert!(
            store
                .resolve_decision_request(created.id, "I will do it", "", "control_room")
                .is_ok()
        );
    }

    /// ADR 0119. A block on a decision comes back to its worker by itself
    /// once the operator answers, rather than waiting for Queen to judge it.
    #[test]
    fn a_block_on_a_decision_comes_back_when_the_operator_answers() {
        let store = TaskStore::in_memory().unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec!["Go".to_owned(), "Stop".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                ..request(worker, &actions)
            })
            .unwrap();
        let blocked = store
            .transition_task_with_note(
                task_id,
                swarm_domain::TaskState::Blocked,
                "Waiting for the answer.",
            )
            .unwrap();
        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Decision)
        );
        assert!(
            store
                .resume_cleared_waits(i64::MAX / 2)
                .unwrap()
                .resumed
                .is_empty()
        );

        store
            .resolve_decision_request(created.id, "Go", "", "control_room")
            .unwrap();

        assert_eq!(
            store.resume_cleared_waits(i64::MAX / 2).unwrap().resumed,
            [task_id]
        );
        let back = store.get_task(task_id).unwrap();
        assert_eq!(back.state, swarm_domain::TaskState::Ready);
        assert_eq!(back.assigned_worker_id, Some(worker));
    }

    /// A park is an operator action the task waits on (ADR 0119), so it is in
    /// Needs you, and Done is what returns it.
    ///
    /// ⚠️ THE RECEIPT MUST GO, not merely stop being read. Leaving `blocked`
    /// hides the park by derivation, but a surviving row would make the NEXT
    /// unrelated block read as an operator park and stay covered in review —
    /// a stale deferral quietly covering a real blocker.
    #[test]
    fn pressing_done_on_a_park_returns_the_work_and_discharges_its_receipt() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec!["I will do it".to_owned(), "You do it".to_owned()];
        let mine = vec!["I will do it".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "I will do it", "", "control_room")
            .unwrap();
        let owed = store.operator_waits(0).unwrap();
        assert_eq!(owed.len(), 1, "the park is owed in Needs you");
        assert_eq!(
            owed[0].needs, "Choose the rollout window (you answered \"I will do it\")",
            "the card names what the answer was about, not only the answer"
        );
        store.complete_operator_wait(task_id, i64::MAX / 2).unwrap();

        let task = store.get_task(task_id).unwrap();
        assert_eq!(task.state, swarm_domain::TaskState::Ready);
        assert_eq!(task.park, None);
        assert_eq!(task.assigned_worker_id, Some(worker));
        let receipts: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM queen_task_review_receipts WHERE task_id = ?1",
                [task_id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            receipts, 0,
            "the discharged park must leave no receipt behind"
        );
        assert!(
            store.complete_operator_wait(task_id, i64::MAX / 2).is_err(),
            "Done on work that owes the operator nothing must refuse"
        );
    }

    /// A worker's task moved to `parked_from`, then parked by the operator's
    /// answer that they will act themselves.
    fn parked_from_state(parked_from: swarm_domain::TaskState) -> (TaskStore, WorkerId, TaskId) {
        use swarm_domain::TaskState::{Active, AwaitingRelease, Review};
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        if parked_from != Active {
            store.transition_task(task_id, Review).unwrap();
        }
        if parked_from == AwaitingRelease {
            store.transition_task(task_id, AwaitingRelease).unwrap();
        }
        let actions = vec!["I will reload it myself".to_owned(), "You do it".to_owned()];
        let mine = vec!["I will reload it myself".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "I will reload it myself", "", "control_room")
            .unwrap();
        (store, worker, task_id)
    }

    /// The task's newest state change: from, to, and who made it.
    fn last_state_change(store: &TaskStore, task_id: TaskId) -> (String, String, String) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT from_state, to_state, actor_kind FROM task_activity
                 WHERE task_id = ?1 AND kind = 'state_changed'
                 ORDER BY sequence DESC LIMIT 1",
                [task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    /// ⚠️ DONE PUT FINISHED WORK BACK IN ITS WORKER'S QUEUE. On the Keeper,
    /// 2026-12-01: an answer the operator owed parked a task out of Awaiting
    /// Release, and Done brought it back as Ready, so it read as new work and had
    /// left the release queue the tag sweep closes. 10 of the 50 parks recorded
    /// there had been taken from Awaiting Release. Done now returns released work
    /// to Awaiting Release; Review and Active work still comes back to its worker
    /// as Ready (ADR 0154: Review is not a place to wait).
    #[test]
    fn pressing_done_returns_released_work_to_awaiting_release() {
        use swarm_domain::TaskState::{Active, AwaitingRelease, Blocked, Ready, Review};
        for (parked_from, after_done) in [
            (AwaitingRelease, AwaitingRelease),
            (Review, Ready),
            (Active, Ready),
        ] {
            let (store, worker, task_id) = parked_from_state(parked_from);
            let parked = store.get_task(task_id).unwrap();
            assert_eq!(parked.state, Blocked, "{parked_from}: the answer parks it");
            assert_eq!(
                store.operator_waits(0).unwrap().len(),
                1,
                "{parked_from}: the operator still gets their Done"
            );
            assert_eq!(
                last_state_change(&store, task_id),
                (
                    parked_from.to_string(),
                    "blocked".to_owned(),
                    "operator".to_owned()
                ),
                "the park names the state it took the task from"
            );
            let rows = |table: &str| -> i64 {
                store
                    .connection()
                    .unwrap()
                    .query_row(
                        &format!("SELECT count(*) FROM {table} WHERE task_id = ?1"),
                        [task_id.to_string()],
                        |row| row.get(0),
                    )
                    .unwrap()
            };
            let briefed_before = rows("task_dispatches");

            store.complete_operator_wait(task_id, i64::MAX / 2).unwrap();

            let task = store.get_task(task_id).unwrap();
            assert_eq!(
                task.state, after_done,
                "{parked_from}: where Done returns it"
            );
            assert_eq!(task.park, None);
            assert_eq!(task.assigned_worker_id, Some(worker));
            assert_eq!(
                last_state_change(&store, task_id),
                (
                    "blocked".to_owned(),
                    after_done.to_string(),
                    "system".to_owned()
                ),
                "{parked_from}: the history records the return"
            );
            if after_done == AwaitingRelease {
                assert_eq!(
                    rows("task_dispatches"),
                    briefed_before,
                    "released work owes its worker no new briefing"
                );
            }
            assert_eq!(
                rows("queen_task_review_receipts"),
                0,
                "{parked_from}: the park leaves no receipt"
            );
            assert!(
                store.complete_operator_wait(task_id, i64::MAX / 2).is_err(),
                "{parked_from}: Done a second time owes nothing"
            );
        }
    }

    /// A draft parked by an answer now names Draft as where it was parked from,
    /// so when Done clears it, it is Queen's to route like any draft whose wait
    /// cleared (ADR 0152), rather than turning Ready with nobody having routed it.
    #[test]
    fn a_draft_parked_by_an_answer_is_queens_to_route_after_done() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let draft = store
            .create_task("Operator-only console step", "/workspace/park")
            .unwrap();
        let actions = vec!["I will do it".to_owned(), "You do it".to_owned()];
        let mine = vec!["I will do it".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(draft.id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "I will do it", "", "control_room")
            .unwrap();
        assert_eq!(
            store.get_task(draft.id).unwrap().state,
            swarm_domain::TaskState::Blocked
        );

        store
            .complete_operator_wait(draft.id, i64::MAX / 2)
            .unwrap();

        let task = store.get_task(draft.id).unwrap();
        assert_eq!(task.state, swarm_domain::TaskState::Blocked);
        assert!(
            task.wait.is_some_and(|wait| wait.entered_from_draft),
            "the cleared wait reads as a draft's, Queen's to route"
        );
    }

    /// Platform, 2026-10-21: blocked on "Waiting on: operator" naming its own
    /// pending decision, it showed in Needs you twice, and stayed Blocked after
    /// the operator answered.
    #[test]
    fn waiting_on_the_operator_to_answer_a_pending_decision_waits_on_the_decision() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (worker, task_id) = parked_fixture(&store);
        let actions = vec!["Start Hidden".to_owned(), "Keep its audience".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                ..request(queen.id, &actions)
            })
            .unwrap();

        let blocked = store
            .transition_task_with_note(
                task_id,
                swarm_domain::TaskState::Blocked,
                "Waiting on: operator\nNeeds: choose whether a copy starts Hidden, in the decision",
            )
            .unwrap();

        assert_eq!(
            blocked.wait.map(|wait| wait.kind),
            Some(swarm_domain::TaskWaitKind::Decision)
        );
        assert!(
            store.operator_waits(0).unwrap().is_empty(),
            "the decision is the Needs you item, not a second card beside it"
        );
        store
            .resolve_decision_request(created.id, "Start Hidden", "", "control_room")
            .unwrap();
        assert_eq!(
            store.resume_cleared_waits(i64::MAX / 2).unwrap().resumed,
            [task_id],
            "answering the decision brings the task back"
        );
        let task = store.get_task(task_id).unwrap();
        assert_eq!(task.state, swarm_domain::TaskState::Ready);
        assert_eq!(task.assigned_worker_id, Some(worker));
    }

    /// The wait's needs and answer on `task`'s current block.
    fn current_wait(store: &TaskStore, task: TaskId) -> (Option<i64>, Option<String>) {
        store
            .connection()
            .unwrap()
            .query_row(
                "SELECT done_at, answer FROM task_waits WHERE task_id = ?1
                 ORDER BY block_sequence DESC LIMIT 1",
                [task.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    /// ⚠️ ONE ASK REACHED THE OPERATOR TWICE (ADR 0255). A worker blocked on
    /// "Waiting on: operator", Queen then filed a card on the same task asking
    /// for the same thing, and Needs you showed both. The operator answered
    /// the card and still had to press Done: answering it never touched the
    /// wait. 18 cards on 13 tasks in the 7 days to 2026-12-12.
    #[test]
    fn a_card_filed_on_a_task_waiting_on_the_operator_is_the_one_ask() {
        for (action, how) in [
            ("Done", "chose \"Done\""),
            (OPERATOR_DISMISS_ACTION, "dismissed it"),
        ] {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace").unwrap();
            let (worker, task_id) = parked_fixture(&store);
            store
                .transition_task_with_note(
                    task_id,
                    swarm_domain::TaskState::Blocked,
                    "Waiting on: operator\nNeeds: regenerate the five clients in the console",
                )
                .unwrap();
            assert_eq!(
                store.operator_waits(0).unwrap().len(),
                1,
                "the premise: the wait is shown"
            );

            let actions = vec!["Done".to_owned()];
            let card = store
                .create_decision_request(&NewDecisionRequest {
                    task_id: Some(task_id),
                    ..request(queen.id, &actions)
                })
                .unwrap();
            assert_eq!(
                store.operator_waits(0).unwrap()[0].asked_on,
                Some(card.id.to_string()),
                "the wait joins the card, the one item while it is pending"
            );

            store
                .resolve_decision_request(card.id, action, "All five regenerated.", "inbox")
                .unwrap();
            let (done_at, answer) = current_wait(&store, task_id);
            assert!(
                done_at.is_some(),
                "answering the card clears the wait it replaced"
            );
            assert_eq!(
                answer.as_deref(),
                Some(
                    format!(
                        "On the card \"Choose the rollout window\", the operator {how}. \
                         Their note: All five regenerated."
                    )
                    .as_str()
                )
            );
            assert!(
                store
                    .resume_cleared_waits(i64::MAX / 2)
                    .unwrap()
                    .resumed
                    .contains(&task_id)
            );
            let task = store.get_task(task_id).unwrap();
            assert_eq!(
                task.state,
                swarm_domain::TaskState::Ready,
                "back to its worker once"
            );
            assert_eq!(task.assigned_worker_id, Some(worker));
        }
    }

    /// With two cards pending on the task, the wait joins the older, and only
    /// that card's answer clears it: answering the other leaves it owed, on
    /// the card it was shown with (ADR 0255).
    #[test]
    fn a_wait_joins_the_oldest_card_on_its_task_and_only_its_answer_clears_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (_, task_id) = parked_fixture(&store);
        store
            .transition_task_with_note(
                task_id,
                swarm_domain::TaskState::Blocked,
                "Waiting on: operator\nNeeds: sign in to the console",
            )
            .unwrap();
        let actions = vec!["Done".to_owned()];
        let first = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                ..request(queen.id, &actions)
            })
            .unwrap();
        let second = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                title: "A second question on the same task",
                ..request(queen.id, &actions)
            })
            .unwrap();
        assert_eq!(
            store.operator_waits(0).unwrap()[0].asked_on,
            Some(first.id.to_string())
        );
        store
            .resolve_decision_request(second.id, "Done", "", "inbox")
            .unwrap();
        assert_eq!(current_wait(&store, task_id).0, None, "still owed");
        assert_eq!(
            store.operator_waits(0).unwrap()[0].asked_on,
            Some(first.id.to_string())
        );
        store
            .resolve_decision_request(first.id, "Done", "", "inbox")
            .unwrap();
        assert!(current_wait(&store, task_id).0.is_some());
        assert!(store.operator_waits(0).unwrap().is_empty());
    }

    /// Answering its questions clears the wait too, and a card withdrawn
    /// before it was answered leaves the wait shown again (ADR 0255).
    #[test]
    fn a_withdrawn_card_gives_the_wait_back_and_an_answered_one_clears_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (_, task_id) = parked_fixture(&store);
        store
            .transition_task_with_note(
                task_id,
                swarm_domain::TaskState::Blocked,
                "Waiting on: operator\nNeeds: sign in to the console",
            )
            .unwrap();
        let actions = vec!["Done".to_owned()];
        let withdrawn = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                ..request(queen.id, &actions)
            })
            .unwrap();
        assert_eq!(
            store.operator_waits(0).unwrap()[0].asked_on,
            Some(withdrawn.id.to_string())
        );
        store
            .withdraw_decision_request(withdrawn.id, queen.id, "Asked twice.")
            .unwrap();
        assert_eq!(
            store.operator_waits(0).unwrap()[0].asked_on,
            None,
            "withdrawn, the card no longer asks it, so the wait is its own item again"
        );
        assert_eq!(
            current_wait(&store, task_id).0,
            None,
            "and it is still owed"
        );

        let questions = vec![DecisionQuestion {
            header: "Where".into(),
            question: "Which console?".into(),
            options: vec!["Server Pro".into(), "Other".into()],
            option_descriptions: BTreeMap::new(),
            multi_select: false,
        }];
        let asked = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                questions: &questions,
                ..request(queen.id, &[])
            })
            .unwrap();
        assert_eq!(
            store.operator_waits(0).unwrap()[0].asked_on,
            Some(asked.id.to_string())
        );
        store
            .answer_decision_request(
                asked.id,
                &BTreeMap::from([("Where".to_owned(), vec!["Server Pro".to_owned()])]),
                "",
                "inbox",
            )
            .unwrap();
        let (done_at, answer) = current_wait(&store, task_id);
        assert!(done_at.is_some());
        assert!(answer.unwrap().contains("answered its questions"));
    }

    /// A card already in Needs you carries the old wording until it is
    /// rewritten, so the migration must find each park's decision and leave
    /// every other wait alone.
    #[test]
    fn a_park_recorded_with_the_old_wording_is_rewritten_to_name_its_decision() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let (_, task_id) = parked_fixture(&store);
        let actions = vec!["I will do it".to_owned(), "You do it".to_owned()];
        let mine = vec!["I will do it".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                task_id: Some(task_id),
                operator_actions: &mine,
                ..request(queen.id, &actions)
            })
            .unwrap();
        store
            .resolve_decision_request(created.id, "I will do it", "", "control_room")
            .unwrap();
        let other = store
            .create_task("A worker's own wait", "/workspace/park")
            .unwrap()
            .id;
        {
            let connection = store.connection().unwrap();
            connection
                .execute(
                    "UPDATE task_waits SET needs = 'You took on \"I will do it\" yourself.'
                     WHERE task_id = ?1",
                    [task_id.to_string()],
                )
                .unwrap();
            // A worker's own wait in the same words has no park note to name a
            // decision, so it must be left as written.
            connection
                .execute(
                    "INSERT INTO task_waits
                         (task_id, block_sequence, kind, needs, created_at, actor_kind)
                     VALUES (?1, 1, 'operator_action', 'You took on \"x\" yourself.', 1, 'worker')",
                    [other.to_string()],
                )
                .unwrap();
        }

        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        migrate_park_needs(&transaction).unwrap();
        transaction.commit().unwrap();
        let untouched: String = connection
            .query_row(
                "SELECT needs FROM task_waits WHERE task_id = ?1",
                [other.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        drop(connection);

        let owed = store.operator_waits(0).unwrap();
        assert_eq!(owed.len(), 1);
        assert_eq!(
            owed[0].needs,
            "Choose the rollout window (you answered \"I will do it\")"
        );
        assert_eq!(untouched, "You took on \"x\" yourself.");
    }

    #[test]
    fn no_preference_preserves_choices_and_requires_an_operator_answer() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["Amber".to_owned(), "Blue".to_owned()];
        let mut input = request(queen.id, &actions);
        input.suggested_action = "";
        let decision = store.create_decision_request(&input).unwrap();
        assert_eq!(decision.suggested_action, "");
        assert_eq!(decision.allowed_actions, actions);
        assert_eq!(decision.state, DecisionRequestState::Pending);
        assert!(decision.resolution_action.is_none());
        assert!(
            store
                .resolve_decision_request(decision.id, "", "", "inbox")
                .is_err()
        );
        input.suggested_action = "   ";
        assert!(store.create_decision_request(&input).is_err());
        input.suggested_action = "";
        input.allowed_actions = &[];
        assert!(store.create_decision_request(&input).is_err());
    }

    #[test]
    fn withdrawn_request_is_not_an_operator_resolution_or_delivery() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["Proceed".to_owned()];
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        let withdrawn = store
            .withdraw_decision_request(decision.id, queen.id, "The blocker was repaired.")
            .unwrap();
        assert_eq!(withdrawn.state, DecisionRequestState::Withdrawn);
        assert_eq!(withdrawn.withdrawn_by_worker_id, Some(queen.id));
        assert!(withdrawn.withdrawn_at.is_some());
        assert_eq!(withdrawn.resolution_action, None);
        assert_eq!(withdrawn.resolved_at, None);
        assert_eq!(withdrawn.resolved_by_operator_id, None);
        assert_eq!(withdrawn.delivery_state, None);
        assert_eq!(withdrawn.discharge, None);
        assert_eq!(
            store
                .withdraw_decision_request(decision.id, queen.id, "The blocker was repaired.")
                .unwrap(),
            withdrawn
        );
        assert!(
            store
                .withdraw_decision_request(decision.id, queen.id, "Different history")
                .is_err()
        );
        assert!(
            store
                .resolve_decision_request(decision.id, "Proceed", "", "inbox")
                .is_err()
        );
    }

    /// REVIEWED WORK WITH A RULING OPEN ON IT IS THE OPERATOR'S, NOT QUEEN'S.
    ///
    /// It read as Queen's to judge while Queen was the one who could not judge
    /// it — she was waiting too. Twice in one day she tried to move such a task
    /// to Blocked and could not: Review has no Blocked exit, and the detour
    /// through Active is refused whenever the assignee holds any other task.
    ///
    /// The second half is the one that made this the right fix rather than a new
    /// edge: it UNSETS ITSELF. Resolving the decision hands the task back to
    /// Queen with no transition, because ownership is read from the decision
    /// rather than stored beside it. A Blocked edge would have needed a return
    /// trip through Active — the same gate that caused the problem.
    #[test]
    fn a_ruling_open_on_reviewed_work_makes_it_the_operators_until_it_is_answered() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let task = store
            .create_task("Ship the thing", "/workspace/petal")
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(task.id, state).unwrap();
        }
        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            NextMoveOwner::Queen,
            "reviewed work with nothing open on it is hers to judge"
        );

        let actions = vec!["ship".into(), "hold".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(task.id);
        let decision = store.create_decision_request(&asking).unwrap();

        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            NextMoveOwner::Operator,
            "nobody in the Hive can move this while the ruling is open"
        );

        store
            .resolve_decision_request(decision.id, "ship", "Checked the artifact.", "operator")
            .unwrap();

        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            NextMoveOwner::Queen,
            "answering the decision releases it — no transition, nothing to remember"
        );
    }

    #[test]
    fn ready_decision_ownership_recovers_without_moving_or_reassigning_work() {
        for assigned in [false, true] {
            for withdraw in [false, true] {
                let store = TaskStore::in_memory().unwrap();
                let queen = store.ensure_queen("/workspace/queen").unwrap();
                let worker = store
                    .create_worker(
                        "Petal",
                        ProviderKind::ClaudeCode,
                        "/workspace/petal",
                        false,
                        1,
                    )
                    .unwrap();
                let task = store
                    .create_task("Await a scoped ruling", "/workspace/petal")
                    .unwrap();
                store.transition_task(task.id, TaskState::Ready).unwrap();
                if assigned {
                    store.assign_task_to_worker(task.id, worker.id).unwrap();
                }
                let before = store.get_task(task.id).unwrap();
                let actions = vec!["proceed".into(), "hold".into()];
                let mut asking = request(queen.id, &actions);
                asking.task_id = Some(task.id);
                let decision = store.create_decision_request(&asking).unwrap();
                let pending = store.get_task(task.id).unwrap();
                assert_eq!(pending.next_move_owner, NextMoveOwner::Operator);
                assert_eq!(pending.state, before.state);
                assert_eq!(pending.assigned_worker_id, before.assigned_worker_id);
                assert_eq!(pending.assigned_session_id, before.assigned_session_id);
                assert_eq!(pending.dispatch_state, before.dispatch_state);
                if withdraw {
                    store
                        .withdraw_decision_request(
                            decision.id,
                            queen.id,
                            "No human choice remains.",
                        )
                        .unwrap();
                } else {
                    store
                        .resolve_decision_request(
                            decision.id,
                            "proceed",
                            "Scoped answer.",
                            "operator",
                        )
                        .unwrap();
                }
                let recovered = store.get_task(task.id).unwrap();
                assert_eq!(recovered.next_move_owner, before.next_move_owner);
                assert_eq!(recovered.state, before.state);
                assert_eq!(recovered.assigned_worker_id, before.assigned_worker_id);
                assert_eq!(recovered.assigned_session_id, before.assigned_session_id);
                assert_eq!(recovered.dispatch_state, before.dispatch_state);
            }
        }
    }

    #[test]
    fn withdrawing_a_blocked_tasks_decision_returns_unstructured_block_to_queen() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let task = store
            .create_task("Waiting for an external repair", "/workspace/petal")
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Blocked] {
            store.transition_task(task.id, state).unwrap();
        }
        let actions = vec!["ship".into(), "hold".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(task.id);
        let decision = store.create_decision_request(&asking).unwrap();
        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            NextMoveOwner::Operator
        );
        store
            .withdraw_decision_request(
                decision.id,
                queen.id,
                "No human choice remains; the external repair is still pending.",
            )
            .unwrap();
        let task = store.get_task(task.id).unwrap();
        assert_eq!(task.state, TaskState::Blocked);
        // The withdrawal note is not a structured external gate. Queen still
        // owns verifying/recording that gate; the task does not become Ready.
        assert_eq!(task.next_move_owner, NextMoveOwner::Queen);
    }

    /// A ruling open on active work changes nothing. Active work
    /// is still the worker's to progress; they can keep going while an operator
    /// question sits beside it, and saying otherwise would empty the worker
    /// queue every time somebody asked something.
    #[test]
    fn a_ruling_on_active_work_leaves_it_with_the_worker() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let task = store
            .create_task("Still building", "/workspace/petal")
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active] {
            store.transition_task(task.id, state).unwrap();
        }
        let actions = vec!["ship".into(), "hold".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(task.id);
        store.create_decision_request(&asking).unwrap();

        assert_eq!(
            store.get_task(task.id).unwrap().next_move_owner,
            NextMoveOwner::Worker
        );
    }

    /// ⚠️ AN AUTHORISED ACT THAT NEVER HAPPENS HAD NO QUERY. Three times on
    /// 2026-09-03 the operator approved something, it did not happen, and no
    /// surface said so — each found by accident, one of them days later.
    ///
    /// The obvious screen cannot see it. A decision names the task that RAISED
    /// it, never the one that EXECUTES it, and the work is routinely filed on a
    /// later ticket precisely because the first went quiet. So "resolved
    /// decision whose originating task is still open" was blind to both known
    /// instances: their originating tasks are completed.
    ///
    /// The link that does work is the executing task naming the decision in its
    /// own text — already how workers write these up, so nothing new has to be
    /// remembered.
    #[test]
    fn a_ruling_is_discharged_only_by_evidence_on_a_task_that_names_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let origin = store
            .create_task("Raised the question", "/workspace/queen")
            .unwrap();
        let actions = vec!["do it".into(), "do not".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(origin.id);
        let decision = store.create_decision_request(&asking).unwrap();
        store
            .resolve_decision_request(decision.id, "do it", "Go ahead.", "operator")
            .unwrap();
        // recorded_at is server time and both land in the same second here, so
        // the ruling is backdated to make the ordering unambiguous rather than
        // leaving the assertion to race a one-second clock.
        backdate_resolution(&store, decision.id, 60);

        let named =
            |id: &str| format!("Carries out {id}, filed later because the first went quiet");

        // Nobody has written the decision down anywhere: the query cannot see the
        // act at all, and says so rather than reporting a clean board.
        let unknown = store.list_decision_requests().unwrap();
        let found = unknown.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(
            found.discharge,
            Some(DecisionDischarge::Unknown),
            "with no task naming it, neither answer is available"
        );

        // An executing task names it but has recorded nothing yet.
        let doing = store
            .create_task_with_details(
                "Carries out the ruling",
                &named(&decision.id.to_string()[..13]),
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        let listed = store.list_decision_requests().unwrap();
        let found = listed.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(found.discharge, Some(DecisionDischarge::Outstanding));

        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(doing.id, state).unwrap();
        }
        store
            .record_task_deployment(doing.id, "production", "sha abc123", i64::MAX / 4)
            .unwrap();
        let listed = store.list_decision_requests().unwrap();
        let found = listed.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(
            found.discharge,
            Some(DecisionDischarge::Discharged),
            "evidence recorded once the ruling existed discharges it"
        );
    }

    #[test]
    fn bounded_inbox_preserves_projection_with_less_history_work() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let actions = vec!["Proceed".to_owned()];
        for index in 0..MAX_DECISION_RESULTS * 3 {
            let decision = store
                .create_decision_request(&request(queen.id, &actions))
                .unwrap();
            store
                .resolve_decision_request(decision.id, "Proceed", "Fictional fixture", "operator")
                .unwrap();
            // Exercise history arriving oldest first, independently of wall-clock
            // second boundaries or random UUID tie order. Those previously made
            // the legacy sorter sometimes skip most expensive projections and
            // changed the benchmark's workload between otherwise identical runs.
            store
                .connection()
                .unwrap()
                .execute(
                    "UPDATE decision_requests SET created_at=?2 WHERE id=?1",
                    params![decision.id.to_string(), 1_000 + index],
                )
                .unwrap();
        }
        for _ in 0..24 {
            store
                .create_task_with_details(
                    "Unrelated fictional task",
                    &"No decision reference here. ".repeat(100),
                    TaskPriority::Normal,
                    "/workspace/fixture",
                )
                .unwrap();
        }
        let connection = store.connection().unwrap();
        let legacy = format!("{DECISION_COLUMNS} {}", decision_inbox_scope());
        for scope in [None, Some(queen.id.to_string())] {
            let read = |sql: &str| {
                let mut statement = connection.prepare(sql).unwrap();
                let rows = statement
                    .query_map(
                        params![MAX_DECISION_RESULTS, scope, Option::<String>::None],
                        decision_from_row,
                    )
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
                (serde_json::to_value(rows).unwrap(), steps)
            };
            let (before, before_steps) = read(&legacy);
            let copied_rows = format!(
                "WITH inbox AS MATERIALIZED (SELECT d.* {}) {DECISION_COLUMNS} FROM inbox d ORDER BY {DECISION_INBOX_ORDER}",
                decision_inbox_scope(),
            );
            let (copied, copied_steps) = read(&copied_rows);
            let (after, after_steps) = read(&decision_inbox_sql());
            assert_eq!(
                after, copied,
                "identity-only selection preserves the deployed projection"
            );
            assert!(
                after_steps < copied_steps,
                "identity-only selection must reduce full-row copying: before={copied_steps}, after={after_steps}"
            );
            assert_eq!(
                after, before,
                "every projected field and row order must be identical"
            );
            assert_eq!(
                after.as_array().unwrap().len(),
                usize::try_from(MAX_DECISION_RESULTS).unwrap()
            );
            // The unbounded legacy query can already defer projection when its
            // scan encounters favorable ordering. It is a comparison, not a
            // universal lower-bound oracle for the explicit bounded strategy.
            eprintln!(
                "decision inbox VM steps: unbounded={before_steps}, deployed_bounded={copied_steps}, identity_bounded={after_steps}"
            );
        }
    }

    /// ⚠️ WORK DONE WHERE THE RULING WAS RAISED IS STILL WORK DONE, and this is
    /// the case the first cut was blind to.
    ///
    /// The originating task was excluded on the reasoning that a decision names
    /// the ticket that RAISED it and not the one that EXECUTES it. True, and it
    /// made the query blind to the ordinary case: a ruling carried out on the
    /// very ticket that asked for it. A ruling to delete nine files was carried
    /// out in 110 seconds and closed on an approved exemption on that same
    /// ticket, and read outstanding until Queen went and checked it by hand.
    ///
    /// AND AN APPROVED EXEMPTION IS EVIDENCE. Every read-only investigation,
    /// docs change and measurement ticket closes on one with no deployment; a
    /// query that counted only deployments would call the largest class of
    /// finished work on this board outstanding forever.
    #[test]
    fn a_ruling_carried_out_on_the_task_that_raised_it_is_discharged() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let raised_and_done = store
            .create_task("Delete the nine from production", "/workspace/petal")
            .unwrap()
            .id;
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(raised_and_done, state).unwrap();
        }
        let actions = vec!["do it".into(), "do not".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(raised_and_done);
        let decision = store.create_decision_request(&asking).unwrap();
        store
            .resolve_decision_request(decision.id, "do it", "Go ahead.", "operator")
            .unwrap();
        backdate_resolution(&store, decision.id, 60);

        // Nothing names it and its own ticket shows nothing yet.
        let listed = store.list_decision_requests().unwrap();
        let found = listed.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(found.discharge, Some(DecisionDischarge::Unknown));

        // Closed on its own ticket, with no deployment anywhere.
        // A claim needs a commit report to stand on since 2026-09-04;
        // an empty list is the documented "nothing was built".
        store
            .record_task_commits(
                raised_and_done,
                "/workspace/petal",
                CommitRepositoryState::Read,
                &[],
                900,
            )
            .unwrap();
        store
            .claim_completion_exemption(
                raised_and_done,
                "Deleted them; nothing ships.",
                None,
                i64::MAX / 4,
            )
            .unwrap();
        store
            .approve_completion_exemption(
                raised_and_done,
                "queen",
                "Checked all nine 404.",
                i64::MAX / 4,
            )
            .unwrap();

        let listed = store.list_decision_requests().unwrap();
        let found = listed.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(
            found.discharge,
            Some(DecisionDischarge::Discharged),
            "an approved exemption on the originating ticket discharges the ruling"
        );
    }

    /// ⚠️ EVIDENCE THAT PREDATES THE RULING CANNOT HAVE DISCHARGED IT, and this
    /// is the case that would have made the whole query useless.
    ///
    /// The CA renewal's originating ticket already carried a deployment from
    /// ELEVEN HOURS BEFORE the ruling. Counting any evidence rather than evidence
    /// since would have read "discharged" for the entire twenty-six hours the act
    /// sat undone — a false negative on exactly the instance the query exists to
    /// catch, and one that looks identical to a real all-clear.
    #[test]
    fn evidence_older_than_the_ruling_does_not_discharge_it() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let origin = store
            .create_task("Raised the question", "/workspace/queen")
            .unwrap();
        let actions = vec!["do it".into(), "do not".into()];
        let mut asking = request(queen.id, &actions);
        asking.task_id = Some(origin.id);
        let decision = store.create_decision_request(&asking).unwrap();

        // A task that names the decision and shipped something BEFORE the ruling.
        let earlier = store
            .create_task_with_details(
                "Shipped something before the ruling",
                &format!("Mentions {} in passing", &decision.id.to_string()[..13]),
                TaskPriority::Normal,
                "/workspace/petal",
            )
            .unwrap();
        for state in [TaskState::Ready, TaskState::Active, TaskState::Review] {
            store.transition_task(earlier.id, state).unwrap();
        }
        store
            .record_task_deployment(earlier.id, "production", "sha older", 1_000)
            .unwrap();

        store
            .resolve_decision_request(decision.id, "do it", "Go ahead.", "operator")
            .unwrap();
        // Push the ruling strictly after the evidence, which is the real shape:
        // the CA deployment predated its ruling by eleven hours.
        backdate_resolution(&store, decision.id, -60);

        let listed = store.list_decision_requests().unwrap();
        let found = listed.iter().find(|d| d.id == decision.id).unwrap();
        assert_eq!(
            found.discharge,
            Some(DecisionDischarge::Outstanding),
            "a deployment older than the ruling is not evidence the ruling was carried out"
        );
    }

    /// The derivation as SQL computed it until it moved into one pass over the
    /// tasks, kept as the reference that pass must agree with.
    const SQL_DISCHARGE_REFERENCE: &str = "SELECT CASE WHEN d.state <> 'resolved' THEN NULL
         WHEN EXISTS (
             SELECT 1 FROM tasks x
             WHERE x.removed_at IS NULL
               AND (x.id = COALESCE(d.task_id, '')
                 OR x.description LIKE '%' || substr(d.id, 1, 13) || '%')
               AND (EXISTS (SELECT 1 FROM task_deployments dep
                            WHERE dep.task_id = x.id AND dep.recorded_at > d.resolved_at)
                 OR EXISTS (SELECT 1 FROM task_completion_exemptions ex
                            WHERE ex.task_id = x.id AND ex.approved_at IS NOT NULL
                              AND ex.withdrawn_at IS NULL AND ex.approved_at > d.resolved_at)))
             THEN 'discharged'
         WHEN NOT EXISTS (
             SELECT 1 FROM tasks x
             WHERE x.removed_at IS NULL AND x.id <> COALESCE(d.task_id, '')
               AND x.description LIKE '%' || substr(d.id, 1, 13) || '%')
             THEN 'unknown'
         ELSE 'outstanding' END
         FROM decision_requests d WHERE d.id = ?1";

    /// Rulings and the tasks around them, written straight to the tables so
    /// each discharge case can be set up exactly.
    struct DischargeFixture {
        store: TaskStore,
        queen: WorkerId,
        operator: String,
    }

    impl DischargeFixture {
        fn new() -> Self {
            let store = TaskStore::in_memory().unwrap();
            let queen = store.ensure_queen("/workspace/queen").unwrap().id;
            let operator = store.local_hive_identity().unwrap().operator.id.to_string();
            Self {
                store,
                queen,
                operator,
            }
        }

        fn task(&self, title: &str, description: &str) -> TaskId {
            self.store
                .create_task_with_details(title, description, TaskPriority::Normal, "/w")
                .unwrap()
                .id
        }

        /// A task names a decision by the first 13 characters of its id, which
        /// for a `UUIDv7` is the millisecond it was made. Two made in the same
        /// millisecond share a name, for the SQL and the pass alike, so each
        /// fixture decision gets a millisecond of its own.
        fn decide(&self, origin: Option<TaskId>) -> DecisionRequestId {
            std::thread::sleep(std::time::Duration::from_millis(2));
            let actions = vec!["do it".to_owned(), "do not".to_owned()];
            let mut asking = request(self.queen, &actions);
            asking.task_id = origin;
            self.store.create_decision_request(&asking).unwrap().id
        }

        fn name(id: DecisionRequestId) -> String {
            id.to_string()[..13].to_owned()
        }

        fn write(&self, sql: &str, values: &[&dyn rusqlite::ToSql]) {
            self.store
                .connection()
                .unwrap()
                .execute(sql, values)
                .unwrap();
        }

        fn describe(&self, task: TaskId, text: &str) {
            self.write(
                "UPDATE tasks SET description = ?2 WHERE id = ?1",
                &[&task.to_string(), &text],
            );
        }

        fn deploy(&self, task: TaskId, at: i64) {
            self.write(
                "INSERT INTO task_deployments (id, task_id, environment, reference,
                     deployed_at, approved_by_operator_id, recorded_at)
                 VALUES (?1 || ?3, ?1, 'production', ?3, 1, ?2, ?3)",
                &[&task.to_string(), &self.operator, &at],
            );
        }

        fn exempt(&self, task: TaskId, approved: Option<i64>, withdrawn: Option<i64>) {
            self.write(
                "INSERT INTO task_completion_exemptions
                     (task_id, reason, approved_at, approved_by, withdrawn_at)
                 VALUES (?1, 'Fixture.', ?2, CASE WHEN ?2 IS NULL THEN NULL ELSE 'queen' END, ?3)",
                &[&task.to_string(), &approved, &withdrawn],
            );
        }

        fn remove(&self, task: TaskId) {
            self.write(
                "UPDATE tasks SET removed_at = 5 WHERE id = ?1",
                &[&task.to_string()],
            );
        }

        /// Every way the SQL could read a ruling, with what it read.
        fn cases(&self) -> Vec<(DecisionRequestId, Option<DecisionDischarge>)> {
            use DecisionDischarge::{Discharged, Outstanding, Unknown};
            let name = Self::name;
            let origin_alive = self.task("Origin, alive", "");
            let origin_removed = self.task("Origin, removed", "");
            let origin_named = self.task("Origin that names its own ruling and closed it", "");
            let origin_quiet = self.task("Origin that names its own ruling and did nothing", "");
            let origin_closed = self.task("Origin that shipped and names nothing", "");
            let shipped = self.decide(None);
            let upper = self.decide(None);
            let embedded = self.decide(Some(origin_removed));
            let removed_namer = self.decide(Some(origin_alive));
            let own = self.decide(Some(origin_named));
            let own_quiet = self.decide(Some(origin_quiet));
            let raised_here = self.decide(Some(origin_closed));
            let exempted = self.decide(None);
            let unapproved = self.decide(None);
            let pending = self.decide(None);
            let withdrawn = self.decide(None);
            let resolved = [
                (shipped, Some(Discharged)),
                (upper, Some(Outstanding)),
                (embedded, Some(Outstanding)),
                (removed_namer, Some(Unknown)),
                (own, Some(Discharged)),
                (own_quiet, Some(Unknown)),
                (raised_here, Some(Discharged)),
                (exempted, Some(Discharged)),
                (unapproved, Some(Outstanding)),
            ];
            for (id, _) in resolved {
                self.store
                    .resolve_decision_request(id, "do it", "", "operator")
                    .unwrap();
            }
            self.store
                .withdraw_decision_request(withdrawn, self.queen, "Not needed.")
                .unwrap();
            self.write(
                "UPDATE decision_requests SET resolved_at = 1000 WHERE state = 'resolved'",
                &[],
            );

            self.deploy(
                self.task("Ships", &format!("{} first", name(shipped))),
                2_000,
            );
            let shouting = format!("DOES {} AND {}", name(upper).to_uppercase(), name(pending));
            self.task("Shouts", &shouting);
            let wraps = self.task("Wraps", &format!("token ffff{}abcd", name(embedded)));
            self.deploy(wraps, 500);
            self.deploy(origin_removed, 2_000);
            self.remove(origin_removed);
            let gone = self.task(
                "Removed namer",
                &format!("ends with {}", name(removed_namer)),
            );
            self.deploy(gone, 2_000);
            self.remove(gone);
            self.exempt(origin_alive, Some(2_000), Some(2_500));
            self.describe(origin_named, &format!("Raised {} here", name(own)));
            self.exempt(origin_named, Some(3_000), None);
            self.describe(origin_quiet, &format!("Raised {} here", name(own_quiet)));
            self.deploy(origin_closed, 2_000);
            let excused = self.task("Excused", &format!("Done {}", name(exempted)));
            self.exempt(excused, Some(2_000), None);
            let both = format!("Done {} {}", name(unapproved), name(withdrawn));
            self.exempt(self.task("Not yet excused", &both), None, None);
            resolved
                .into_iter()
                .chain([(pending, None), (withdrawn, None)])
                .collect()
        }
    }

    /// ⚠️ MOVING THE DERIVATION OUT OF SQL MUST NOT CHANGE ONE ANSWER. Each case
    /// is a way the SQL could read a ruling: named in upper case, inside a
    /// longer token, at either end of the text, by a removed task, on a removed
    /// origin, with evidence before the ruling, through a withdrawn or
    /// unapproved exemption, by its own origin alone, and on an origin that
    /// names nothing. All three readers must agree with it.
    #[test]
    fn the_one_pass_discharge_agrees_with_the_sql_it_replaced() {
        let fixture = DischargeFixture::new();
        let expected = fixture.cases();
        let store = &fixture.store;
        let listed = store.list_decision_requests().unwrap();
        let inbox = store.decision_inbox(None).unwrap();
        let single = expected
            .iter()
            .map(|(id, _)| store.get_decision_request(*id).unwrap().discharge)
            .collect::<Vec<_>>();
        let connection = store.connection().unwrap();
        for ((id, want), single) in expected.iter().zip(single) {
            let reference: Option<String> = connection
                .query_row(SQL_DISCHARGE_REFERENCE, [id.to_string()], |row| row.get(0))
                .unwrap();
            let label = want.map(|value| match value {
                DecisionDischarge::Discharged => "discharged",
                DecisionDischarge::Outstanding => "outstanding",
                DecisionDischarge::Unknown => "unknown",
            });
            assert_eq!(reference.as_deref(), label, "the SQL reads {id} so");
            let found = listed.iter().find(|d| d.id == *id).unwrap().discharge;
            assert_eq!(found, *want, "the inbox reads {id} as the SQL did");
            let entry = inbox.iter().find(|entry| entry.decision.id == *id).unwrap();
            assert_eq!(
                entry.decision.discharge, *want,
                "and so does the operator inbox"
            );
            assert_eq!(single, *want, "and so does a read of the one decision");
        }
    }

    #[test]
    fn withdrawn_request_event_failure_rolls_back_and_can_retry() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["Proceed".to_owned()];
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        store.connection().unwrap().execute_batch("CREATE TEMP TRIGGER reject_withdrawal_event BEFORE INSERT ON control_room_events BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
        assert!(
            store
                .withdraw_decision_request(decision.id, queen.id, "Recovered")
                .is_err()
        );
        assert_eq!(store.get_decision_request(decision.id).unwrap(), decision);
        store
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_withdrawal_event")
            .unwrap();
        assert_eq!(
            store
                .withdraw_decision_request(decision.id, queen.id, "Recovered")
                .unwrap()
                .state,
            DecisionRequestState::Withdrawn
        );
        let resolved = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        store
            .resolve_decision_request(resolved.id, "Proceed", "", "test")
            .unwrap();
        assert!(
            store
                .withdraw_decision_request(resolved.id, queen.id, "Recovered")
                .is_err()
        );
        assert_eq!(
            store.get_decision_request(resolved.id).unwrap().state,
            DecisionRequestState::Resolved
        );
    }

    #[test]
    fn withdrawn_request_authority_is_requester_or_queen_not_task_visibility() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let peer = store
            .create_worker(
                "Peer",
                ProviderKind::ClaudeCode,
                "/workspace/peer",
                false,
                2,
            )
            .unwrap();
        let actions = vec!["Proceed".to_owned()];
        let decision = store
            .create_decision_request(&request(worker.id, &actions))
            .unwrap();
        assert!(
            store
                .withdraw_decision_request(decision.id, peer.id, "Not mine")
                .is_err()
        );
        store
            .withdraw_decision_request(decision.id, worker.id, "Recovered")
            .unwrap();
        let another = store
            .create_decision_request(&request(worker.id, &actions))
            .unwrap();
        store
            .withdraw_decision_request(another.id, queen.id, "Checked recovery")
            .unwrap();
    }

    #[test]
    fn withdrawal_migration_preserves_old_requests_deliveries_and_indexes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("withdrawal.sqlite3");
        let store = TaskStore::open(&path).unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = vec!["Proceed".to_owned()];
        let pending = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        let resolved = store
            .resolve_decision_request(decision.id, "Proceed", "Keep this", "test")
            .unwrap();
        {
            let mut connection = store.connection().unwrap();
            connection
                .pragma_update(None, "foreign_keys", "OFF")
                .unwrap();
            let transaction = connection.transaction().unwrap();
            // Reconstruct the actual pre-withdrawal shape, including its old
            // CHECK constraints, so this exercises the rebuild rather than its
            // already-migrated compatibility guard.
            transaction
                .execute_batch(
                    "DROP VIEW task_decision_membership;
                DROP TABLE task_decision_links;
                DROP INDEX decision_requests_by_task_identity;
                ALTER TABLE decision_requests DROP COLUMN withdrawn_at;
                ALTER TABLE decision_requests DROP COLUMN withdrawn_by_worker_id;
                ALTER TABLE decision_requests DROP COLUMN withdrawal_reason;",
                )
                .unwrap();
            let sql: String = transaction
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE name = 'decision_requests'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let indexes = {
                let mut statement = transaction.prepare("SELECT sql FROM sqlite_master WHERE tbl_name = 'decision_requests' AND type = 'index' AND sql IS NOT NULL").unwrap();
                statement
                    .query_map([], |row| row.get::<_, String>(0))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap()
            };
            let old = sql
                .replacen("decision_requests", "decision_requests_v136", 1)
                .replace("'pending','resolved','withdrawn'", "'pending','resolved'")
                .replace(
                    "state IN ('pending','withdrawn') AND",
                    "state = 'pending' AND",
                );
            transaction.execute_batch(&old).unwrap();
            transaction.execute_batch("INSERT INTO decision_requests_v136 SELECT * FROM decision_requests;
                DROP TABLE decision_requests; ALTER TABLE decision_requests_v136 RENAME TO decision_requests;").unwrap();
            for index in &indexes {
                transaction.execute_batch(index).unwrap();
            }
            migrate_decision_withdrawal(&transaction).unwrap();
            transaction.commit().unwrap();
            connection
                .pragma_update(None, "foreign_keys", "ON")
                .unwrap();
            let broken: i64 = connection
                .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(broken, 0);
            let retained: i64 = connection.query_row("SELECT COUNT(*) FROM sqlite_master WHERE tbl_name = 'decision_requests' AND type = 'index' AND sql IS NOT NULL", [], |row| row.get(0)).unwrap();
            assert_eq!(retained, i64::try_from(indexes.len()).unwrap());
            // The fixture removed post-v136 objects before rebuilding the old
            // table. Restore the current membership schema only after proving
            // withdrawal preserved the actual old requests and indexes.
            let transaction = connection.transaction().unwrap();
            crate::task_decision_links::migrate(&transaction).unwrap();
            transaction.commit().unwrap();
        }
        assert_eq!(store.get_decision_request(pending.id).unwrap(), pending);
        assert_eq!(store.get_decision_request(resolved.id).unwrap(), resolved);
        let withdrawn = store
            .withdraw_decision_request(pending.id, queen.id, "Recovered after upgrade")
            .unwrap();
        drop(store);
        let reopened = TaskStore::open(path).unwrap();
        assert_eq!(
            reopened.get_decision_request(pending.id).unwrap(),
            withdrawn
        );
        assert_eq!(
            reopened.get_decision_request(resolved.id).unwrap(),
            resolved
        );
        reopened.verify_integrity().unwrap();
    }

    #[test]
    fn inbox_fits_every_admitted_pending_request_before_resolved_history() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let actions = vec!["wait".into()];
        let historical = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        store
            .resolve_decision_request(historical.id, "wait", "", "test")
            .unwrap();
        let mut pending = HashSet::new();
        for _ in 0..MAX_PENDING_DECISIONS {
            pending.insert(
                store
                    .create_decision_request(&request(queen.id, &actions))
                    .unwrap()
                    .id,
            );
        }
        let listed = store.list_decision_requests().unwrap();
        assert_eq!(listed.len(), pending.len());
        assert!(listed.iter().all(|decision| pending.contains(&decision.id)
            && decision.state == DecisionRequestState::Pending));
        let resolved = listed[0].id;
        store
            .resolve_decision_request(resolved, "wait", "", "test")
            .unwrap();
        let refreshed = store.list_decision_requests().unwrap();
        assert_eq!(
            refreshed
                .iter()
                .filter(|decision| decision.state == DecisionRequestState::Pending)
                .count(),
            pending.len() - 1
        );
        assert_eq!(
            refreshed.len(),
            listed.len(),
            "history stays bounded to spare capacity"
        );
    }

    #[test]
    fn decision_lifecycle_is_typed_atomic_and_audited() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let actions = vec!["deploy_now".into(), "wait".into()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        assert_eq!(created.state, DecisionRequestState::Pending);
        assert_eq!(created.allowed_actions, actions);
        assert!(matches!(
            store.resolve_decision_request(created.id, "other", "", "test"),
            Err(TaskStoreError::InvalidDecisionResolution)
        ));

        let resolved = store
            .resolve_decision_request(created.id, "wait", "Operator is still testing.", "test")
            .unwrap();
        assert_eq!(resolved.state, DecisionRequestState::Resolved);
        assert_eq!(resolved.resolution_action.as_deref(), Some("wait"));
        assert!(resolved.resolved_by_operator_id.is_some());
        assert!(matches!(
            store.resolve_decision_request(created.id, "wait", "again", "test"),
            Err(TaskStoreError::DecisionAlreadyResolved)
        ));
        let events = store.list_control_room_events(0).unwrap().events;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == ControlRoomEventKind::DecisionsChanged)
                .count(),
            2
        );
    }

    #[test]
    fn operator_can_dismiss_a_request_without_executing_a_proposed_action() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let actions = vec!["deploy_now".into(), "wait".into()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let resolved = store
            .resolve_decision_request(
                created.id,
                OPERATOR_DISMISS_ACTION,
                "The queue changed; review current work again.",
                "test",
            )
            .unwrap();

        assert_eq!(resolved.state, DecisionRequestState::Resolved);
        assert_eq!(
            resolved.resolution_action.as_deref(),
            Some(OPERATOR_DISMISS_ACTION)
        );
        assert_eq!(resolved.delivery_state, Some(DecisionDeliveryState::Queued));
    }

    fn interview(headers: &[(&str, &[&str])]) -> Vec<DecisionQuestion> {
        headers
            .iter()
            .map(|(header, options)| DecisionQuestion {
                header: (*header).to_owned(),
                question: format!("What about {header}?"),
                options: options.iter().map(|o| (*o).to_owned()).collect(),
                option_descriptions: BTreeMap::new(),
                multi_select: false,
            })
            .collect()
    }

    #[test]
    fn an_interview_collects_answers_including_one_no_option_offered() {
        // The answer that matches nothing offered is the case the asker failed
        // to guess, which is the reason interviews exist. It must survive to
        // the asker exactly as the operator gave it.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let questions = interview(&[
            ("Scope", &["This repo only", "Every repo"]),
            ("Timing", &["Now", "After the release"]),
        ]);
        let created = store
            .create_decision_request(&NewDecisionRequest {
                allowed_actions: &[],
                operator_actions: &[],
                questions: &questions,
                ..request(queen.id, &[])
            })
            .unwrap();
        assert_eq!(created.questions.len(), 2);

        let mut answers = BTreeMap::new();
        answers.insert("Scope".to_owned(), vec!["This repo only".to_owned()]);
        answers.insert(
            "Timing".to_owned(),
            vec!["Wait until the Jira mapping is fixed".to_owned()],
        );
        let resolved = store
            .answer_decision_request(created.id, &answers, "Mapping first.", "inbox_interview")
            .unwrap();

        assert_eq!(resolved.state, DecisionRequestState::Resolved);
        assert_eq!(
            resolved.resolution_answers.get("Timing").unwrap(),
            &vec!["Wait until the Jira mapping is fixed".to_owned()],
            "an answer matching no offered option must survive unmodified"
        );
        assert_eq!(
            resolved.resolution_action.as_deref(),
            Some(INTERVIEW_ANSWERED_ACTION),
            "the audit trail must name the outcome as clearly as a button does"
        );
        assert_eq!(resolved.resolution_note, "Mapping first.");
        assert_eq!(resolved.resolution_surface, "inbox_interview");
        // Delivered back to the asker the same way a ruling is.
        assert_eq!(resolved.delivery_state, Some(DecisionDeliveryState::Queued));
    }

    #[test]
    fn option_descriptions_survive_upgrade_restart_and_resolution() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("described-questions.sqlite3");
        let store = TaskStore::open(&path).unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let mut questions = interview(&[("Scope", &["Narrow", "Broad"])]);
        questions[0].option_descriptions.insert(
            "Narrow".into(),
            " No deployment.\nPreserve all data. ".into(),
        );
        let created = store
            .create_decision_request(&NewDecisionRequest {
                allowed_actions: &[],
                operator_actions: &[],
                questions: &questions,
                ..request(queen.id, &[])
            })
            .unwrap();
        store
            .connection()
            .unwrap()
            .pragma_update(None, "user_version", 160)
            .unwrap();
        drop(store);
        let store = TaskStore::open(&path).unwrap();
        assert_eq!(
            store.schema_version().unwrap(),
            crate::CURRENT_SCHEMA_VERSION
        );
        let restored = store.get_decision_request(created.id).unwrap();
        assert_eq!(restored.questions, questions);
        let answers = BTreeMap::from([("Scope".into(), vec!["Narrow".into()])]);
        assert!(matches!(
            store.answer_decision_request(created.id, &answers, "", "inbox_interview"),
            Err(TaskStoreError::DecisionQuestionSnapshotMismatch)
        ));
        let mut stale = questions.clone();
        stale[0].option_descriptions.clear();
        assert!(matches!(
            store.answer_decision_request_from_snapshot(
                created.id,
                &answers,
                "",
                "inbox_interview",
                Some(&stale)
            ),
            Err(TaskStoreError::DecisionQuestionSnapshotMismatch)
        ));
        let pending = store.get_decision_request(created.id).unwrap();
        assert_eq!(pending.state, DecisionRequestState::Pending);
        assert!(pending.resolution_answers.is_empty());
        assert!(pending.delivery_state.is_none());
        let resolved = store
            .answer_decision_request_from_snapshot(
                created.id,
                &answers,
                "",
                "inbox_interview",
                Some(&questions),
            )
            .unwrap();
        assert_eq!(resolved.questions, questions);
        questions[0]
            .option_descriptions
            .insert("Not offered".into(), "Unknown condition".into());
        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                allowed_actions: &[],
                operator_actions: &[],
                questions: &questions,
                ..request(queen.id, &[])
            }),
            Err(TaskStoreError::InvalidDecisionQuestions)
        ));
    }

    #[test]
    fn a_held_worker_reports_how_long_an_answer_has_been_owed() {
        // Spec 3.2: a held session must be visible as held, and for how long.
        // The roster showed terminal silence, which for a held worker measures
        // when output stopped rather than how long the operator has owed an
        // answer. A pinned session with no visible reason is a worse failure
        // than the guess-the-button problem it came from.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["ship".to_owned()];

        assert!(
            store
                .workers_holding_for_an_answer(1_000)
                .unwrap()
                .is_empty()
        );

        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let held = store.workers_holding_for_an_answer(1_000).unwrap();
        let queen_hold = held.get(&queen.id).expect("queen is holding");
        assert_eq!(queen_hold.since, created.created_at);
        assert!(!queen_hold.overdue, "no deadline was set");

        // Answering releases the hold.
        store
            .resolve_decision_request(created.id, "ship", "", "test")
            .unwrap();
        assert!(
            store
                .workers_holding_for_an_answer(1_000)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_wait_past_its_deadline_is_reported_as_overdue_and_keeps_holding() {
        // Operator ruling 2026-08-20: escalate, keep holding. Never invent an
        // answer, and never quietly break the hard block — but never stay
        // silent about it either.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["ship".to_owned()];
        let created = store
            .create_decision_request(&NewDecisionRequest {
                // Creation rejects a deadline already in the past, so this is a
                // real future one and the clock is moved past it by the query.
                deadline: Some(4_000_000_000),
                ..request(queen.id, &actions)
            })
            .unwrap();

        let before = store.workers_holding_for_an_answer(3_999_999_999).unwrap();
        assert!(!before.get(&queen.id).unwrap().overdue);

        let after = store.workers_holding_for_an_answer(4_000_000_001).unwrap();
        let overdue = after.get(&queen.id).expect("still holding");
        assert!(overdue.overdue);
        assert_eq!(
            store.get_decision_request(created.id).unwrap().state,
            DecisionRequestState::Pending,
            "an overdue request is escalated, not resolved on the operator's behalf"
        );
    }

    #[test]
    fn a_request_must_say_what_the_operator_is_deciding_and_say_it_briefly() {
        // Raised as: the assessment is way too long and does not give a concise
        // analysis of what is being decided. Measured on the live inbox, a
        // single request ran to roughly five thousand characters across reason,
        // risk and evidence — each of which is capped at ten thousand. A cap
        // that generous lets the argument stand in for the ask.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["ship".to_owned()];

        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                summary: "   ",
                ..request(queen.id, &actions)
            }),
            Err(TaskStoreError::InvalidDecisionSummary)
        ));
        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                summary: &"x".repeat(MAX_DECISION_SUMMARY_BYTES + 1),
                ..request(queen.id, &actions)
            }),
            Err(TaskStoreError::InvalidDecisionSummary)
        ));

        let created = store
            .create_decision_request(&NewDecisionRequest {
                summary: "Whether to ship tonight or wait for the mapping fix.",
                ..request(queen.id, &actions)
            })
            .unwrap();
        assert_eq!(
            created.summary,
            "Whether to ship tonight or wait for the mapping fix."
        );
    }

    #[test]
    fn a_ruling_can_be_answered_in_the_operators_own_words() {
        // Observed 2026-08-20: a request offered three buttons and the operator
        // wanted a fourth thing entirely — "add it to the Play Store itself via
        // the browser extension". Pressing a wrong button or dismissing were
        // the only ways out, and both lose the answer.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = [
            "Install it yourself".to_owned(),
            "Route it elsewhere".to_owned(),
        ];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let mut spoken = BTreeMap::new();
        spoken.insert(
            OPERATOR_ANSWER_HEADER.to_owned(),
            vec!["Add it to the Play Store yourself, using the browser extension.".to_owned()],
        );
        let resolved = store
            .answer_decision_request(created.id, &spoken, "", "inbox_answer")
            .unwrap();

        assert_eq!(resolved.state, DecisionRequestState::Resolved);
        assert_eq!(
            resolved.resolution_action.as_deref(),
            Some(INTERVIEW_ANSWERED_ACTION)
        );
        assert_eq!(
            resolved
                .resolution_answers
                .get(OPERATOR_ANSWER_HEADER)
                .unwrap(),
            &vec!["Add it to the Play Store yourself, using the browser extension.".to_owned()]
        );
        // Reaches the asker the same way any other resolution does.
        assert_eq!(resolved.delivery_state, Some(DecisionDeliveryState::Queued));
    }

    #[test]
    fn a_ruling_answered_in_words_takes_one_answer_and_not_a_questionnaire() {
        // A ruling declares no questions, so there is nothing to key several
        // answers by. Accepting them would invent a shape nobody declared.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["ship".to_owned()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let mut wrong_key = BTreeMap::new();
        wrong_key.insert("Scope".to_owned(), vec!["everything".to_owned()]);
        assert!(matches!(
            store.answer_decision_request(created.id, &wrong_key, "", "test"),
            Err(TaskStoreError::InvalidDecisionResolution)
        ));

        let mut blank = BTreeMap::new();
        blank.insert(OPERATOR_ANSWER_HEADER.to_owned(), vec!["  ".to_owned()]);
        assert!(matches!(
            store.answer_decision_request(created.id, &blank, "", "test"),
            Err(TaskStoreError::InvalidDecisionResolution)
        ));

        assert_eq!(
            store.get_decision_request(created.id).unwrap().state,
            DecisionRequestState::Pending
        );
    }

    #[test]
    fn an_interview_is_not_answered_until_every_question_is() {
        // The asking worker holds its session for the whole set. Resuming it on
        // half an answer gives it an incomplete picture and no way to ask the
        // rest without opening a second record.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let questions = interview(&[("Scope", &["One", "All"]), ("Timing", &["Now", "Later"])]);
        let created = store
            .create_decision_request(&NewDecisionRequest {
                allowed_actions: &[],
                operator_actions: &[],
                questions: &questions,
                ..request(queen.id, &[])
            })
            .unwrap();

        let mut partial = BTreeMap::new();
        partial.insert("Scope".to_owned(), vec!["One".to_owned()]);
        assert!(matches!(
            store.answer_decision_request(created.id, &partial, "", "test"),
            Err(TaskStoreError::IncompleteDecisionAnswers)
        ));

        // Blank is not an answer either.
        let mut blank = partial.clone();
        blank.insert("Timing".to_owned(), vec!["   ".to_owned()]);
        assert!(matches!(
            store.answer_decision_request(created.id, &blank, "", "test"),
            Err(TaskStoreError::IncompleteDecisionAnswers)
        ));
        assert_eq!(
            store.get_decision_request(created.id).unwrap().state,
            DecisionRequestState::Pending
        );
    }

    #[test]
    fn a_record_is_a_ruling_or_an_interview_and_never_both() {
        // Both would allow a record whose button says one thing and whose
        // answers say another, with no defined precedence.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["ship".to_owned()];
        assert!(matches!(
            store.create_decision_request(&NewDecisionRequest {
                allowed_actions: &actions,
                operator_actions: &[],
                questions: &interview(&[("Scope", &["One", "All"])]),
                ..request(queen.id, &actions)
            }),
            Err(TaskStoreError::InvalidDecisionQuestions)
        ));
    }

    #[test]
    fn an_interview_is_bounded_so_it_stays_an_instrument() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let too_many = interview(&[
            ("A", &["1", "2"]),
            ("B", &["1", "2"]),
            ("C", &["1", "2"]),
            ("D", &["1", "2"]),
            ("E", &["1", "2"]),
        ]);
        let one_option = interview(&[("A", &["only"])]);
        let duplicate_headers = vec![
            interview(&[("A", &["1", "2"])]).remove(0),
            interview(&[("A", &["3", "4"])]).remove(0),
        ];
        for bad in [too_many, one_option, duplicate_headers] {
            assert!(matches!(
                store.create_decision_request(&NewDecisionRequest {
                    allowed_actions: &[],
                    operator_actions: &[],
                    questions: &bad,
                    ..request(queen.id, &[])
                }),
                Err(TaskStoreError::InvalidDecisionQuestions)
            ));
        }
    }

    #[test]
    fn dismissing_an_interview_needs_a_reason_the_asker_can_act_on() {
        // The recorded failure: dismissed with an empty note, so "hold, I will
        // deal with it later" and "stop asking me about this" were stored
        // identically and the asker had to collapse both into changing nothing.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let created = store
            .create_decision_request(&NewDecisionRequest {
                allowed_actions: &[],
                operator_actions: &[],
                questions: &interview(&[("Scope", &["One", "All"])]),
                ..request(queen.id, &[])
            })
            .unwrap();

        assert!(matches!(
            store.resolve_decision_request(created.id, OPERATOR_DISMISS_ACTION, "", "test"),
            Err(TaskStoreError::DismissedInterviewNeedsReason)
        ));
        // An interview has no buttons, so no action can resolve one either.
        assert!(matches!(
            store.resolve_decision_request(created.id, "ship", "because", "test"),
            Err(TaskStoreError::InvalidDecisionResolution)
        ));

        let dismissed = store
            .resolve_decision_request(
                created.id,
                OPERATOR_DISMISS_ACTION,
                "Holding until the mapping is fixed; ask again after.",
                "test",
            )
            .unwrap();
        assert_eq!(dismissed.state, DecisionRequestState::Resolved);
        assert!(dismissed.resolution_note.contains("Holding"));
    }

    #[test]
    fn a_ruling_is_untouched_by_interviews_existing() {
        // A record without questions must behave exactly as it did before,
        // including that answers are not how it gets resolved.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["continue".to_owned(), "hold".to_owned()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        assert!(created.questions.is_empty());
        assert!(created.resolution_answers.is_empty());
        let mut answers = BTreeMap::new();
        answers.insert("Scope".to_owned(), vec!["One".to_owned()]);
        assert!(matches!(
            store.answer_decision_request(created.id, &answers, "", "test"),
            Err(TaskStoreError::InvalidDecisionResolution)
        ));

        let resolved = store
            .resolve_decision_request(created.id, "hold", "", "test")
            .unwrap();
        assert_eq!(resolved.resolution_action.as_deref(), Some("hold"));
        assert!(resolved.resolution_answers.is_empty());
    }

    #[test]
    fn a_resolution_records_where_it_came_from() {
        // An operator reported a decision recorded with an action they did not
        // choose, and nothing said where the answer arrived from, so it could
        // not be traced to a surface.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["continue".to_owned(), "hold".to_owned()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let resolved = store
            .resolve_decision_request(created.id, "hold", "", "inbox_action")
            .unwrap();

        assert_eq!(resolved.resolution_surface, "inbox_action");
        assert_eq!(
            store
                .get_decision_request(created.id)
                .unwrap()
                .resolution_surface,
            "inbox_action"
        );
    }

    #[test]
    fn a_resolution_from_an_unnamed_surface_is_still_accepted() {
        // Recording where an answer came from is for diagnosis. A client that
        // says nothing must still be able to answer, or the record becomes a
        // gate on resolving work.
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace").unwrap();
        let actions = ["continue".to_owned(), "hold".to_owned()];
        let created = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();

        let resolved = store
            .resolve_decision_request(created.id, "hold", "", "")
            .unwrap();

        assert_eq!(resolved.resolution_surface, "");
    }

    #[test]
    fn awaiting_operator_workers_follow_only_pending_decisions() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let actions = vec!["continue".into(), "stop".into()];
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        assert_eq!(
            store.workers_awaiting_operator().unwrap(),
            HashSet::from([queen.id])
        );

        store
            .resolve_decision_request(decision.id, "continue", "", "test")
            .unwrap();
        assert!(store.workers_awaiting_operator().unwrap().is_empty());
    }

    #[test]
    fn decisions_require_real_same_hive_workers_tasks_and_bounded_actions() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let task = store
            .create_task_with_details("Release", "", TaskPriority::Normal, "/workspace/queen")
            .unwrap();
        let actions = vec!["approve".into(), "decline".into()];
        let mut valid = request(queen.id, &actions);
        valid.task_id = Some(task.id);
        assert_eq!(
            store.create_decision_request(&valid).unwrap().task_id,
            Some(task.id)
        );

        let unknown = request(WorkerId::new(), &actions);
        assert!(matches!(
            store.create_decision_request(&unknown),
            Err(TaskStoreError::WorkerNotFound)
        ));
        let duplicate_actions = vec!["approve".into(), "approve".into()];
        let invalid = request(queen.id, &duplicate_actions);
        assert!(matches!(
            store.create_decision_request(&invalid),
            Err(TaskStoreError::InvalidDecisionActions)
        ));

        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let mut worker_request = request(worker.id, &actions);
        worker_request.urgency = DecisionUrgency::TimeSensitive;
        store.create_decision_request(&worker_request).unwrap();
        let inbox = store.list_decision_requests().unwrap();
        assert_eq!(inbox.len(), 2);
        assert_eq!(inbox[0].urgency, DecisionUrgency::TimeSensitive);
    }

    #[test]
    fn resolved_outcomes_wait_for_engagement_then_deliver_to_the_active_session() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let actions = vec!["continue".into(), "stop".into()];
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        let resolved = store
            .resolve_decision_request(decision.id, "continue", "Ship after tests.", "test")
            .unwrap();
        assert_eq!(resolved.delivery_state, Some(DecisionDeliveryState::Queued));

        store
            .renew_worker_engagement(session, Some(PresenceDeviceId::new()), 100, 300)
            .unwrap();
        assert!(store.claim_decision_deliveries(101).unwrap().is_empty());
        let deliveries = store.claim_decision_deliveries(401).unwrap();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].session_id, session);
        assert_eq!(deliveries[0].action, "continue");
        assert_eq!(deliveries[0].note, "Ship after tests.");
        assert_eq!(
            store
                .get_decision_request(decision.id)
                .unwrap()
                .delivery_state,
            Some(DecisionDeliveryState::Dispatching)
        );

        assert!(store.complete_decision_delivery(decision.id, 402).unwrap());
        assert_eq!(
            store
                .get_decision_request(decision.id)
                .unwrap()
                .delivery_state,
            Some(DecisionDeliveryState::Delivered)
        );
    }

    /// ADR 0204, after ADR 0016's rule for briefings: an answer held behind a
    /// busy worker is claimed and handed back on every pass without telling
    /// any page, since nothing a page shows changed. Its delivery, a failed
    /// attempt and crash recovery each still publish.
    #[test]
    fn a_held_answer_is_quiet_but_delivery_failure_and_recovery_publish() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        store
            .bind_worker_session(queen.id, WorkerSessionId::new())
            .unwrap();
        let actions = vec!["continue".into()];
        let published = |store: &TaskStore| {
            store
                .list_control_room_events(0)
                .unwrap()
                .events
                .iter()
                .filter(|event| event.kind == ControlRoomEventKind::DecisionsChanged)
                .count()
        };
        let mut answered = Vec::new();
        for _ in 0..3 {
            let decision = store
                .create_decision_request(&request(queen.id, &actions))
                .unwrap();
            store
                .resolve_decision_request(decision.id, "continue", "", "test")
                .unwrap();
            answered.push(decision.id);
        }
        let before = published(&store);
        for pass in 0..5 {
            let claimed = store.claim_decision_deliveries(100 + pass).unwrap();
            assert_eq!(claimed.len(), 3);
            for delivery in &claimed {
                assert!(
                    store
                        .defer_decision_delivery(delivery.decision_id, 100 + pass)
                        .unwrap()
                );
            }
        }
        assert_eq!(
            published(&store),
            before,
            "five held passes told no page anything"
        );
        assert_eq!(store.claim_decision_deliveries(200).unwrap().len(), 3);
        store.complete_decision_delivery(answered[0], 201).unwrap();
        assert_eq!(published(&store), before + 1, "a delivery publishes");
        store
            .fail_decision_delivery(answered[1], 202, DecisionDeliveryFailure::Retryable)
            .unwrap();
        assert_eq!(published(&store), before + 2, "a failed attempt publishes");
        assert_eq!(store.recover_inflight_decision_deliveries().unwrap(), 1);
        assert_eq!(published(&store), before + 3, "crash recovery publishes");
    }

    #[test]
    fn decision_prompt_holds_end_with_delivery_not_with_the_operators_answer() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let actions = vec!["continue".into()];
        for uncertain in [false, true] {
            let decision = store
                .create_decision_request(&request(queen.id, &actions))
                .unwrap();
            store
                .resolve_decision_request(decision.id, "continue", "", "test")
                .unwrap();
            let delivery = store.claim_decision_deliveries(100).unwrap().remove(0);
            assert_eq!(delivery.decision_id, decision.id);
            let subject = format!("decision:{}", decision.id);
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(queen.id),
                    Some(WorkerSessionId::new()),
                    "old session",
                    100,
                )
                .unwrap();
            assert!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .is_empty()
            );
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(queen.id),
                    Some(session),
                    "answer waiting",
                    101,
                )
                .unwrap();
            store.defer_decision_delivery(decision.id, 102).unwrap();
            assert_eq!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .len(),
                1
            );
            store.claim_decision_deliveries(103).unwrap();
            if uncertain {
                store
                    .fail_decision_delivery(decision.id, 104, DecisionDeliveryFailure::Uncertain)
                    .unwrap();
            } else {
                store.complete_decision_delivery(decision.id, 104).unwrap();
            }
            store
                .record_coordinator_refusal(
                    crate::REFUSAL_DELIVERY_HELD,
                    &subject,
                    Some(queen.id),
                    Some(session),
                    "late",
                    105,
                )
                .unwrap();
            assert!(
                store
                    .standing_coordinator_refusals(10_000, 0)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                store
                    .get_decision_request(decision.id)
                    .unwrap()
                    .delivery_state,
                Some(if uncertain {
                    DecisionDeliveryState::Uncertain
                } else {
                    DecisionDeliveryState::Delivered
                })
            );
        }
    }

    #[test]
    fn crash_ambiguity_never_auto_retries_a_terminal_injection() {
        let store = TaskStore::in_memory().unwrap();
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(queen.id, session).unwrap();
        let actions = vec!["continue".into()];
        let decision = store
            .create_decision_request(&request(queen.id, &actions))
            .unwrap();
        store
            .resolve_decision_request(decision.id, "continue", "", "test")
            .unwrap();
        assert_eq!(store.claim_decision_deliveries(100).unwrap().len(), 1);
        assert_eq!(store.recover_inflight_decision_deliveries().unwrap(), 1);
        assert!(store.claim_decision_deliveries(101).unwrap().is_empty());
        assert_eq!(
            store
                .get_decision_request(decision.id)
                .unwrap()
                .delivery_state,
            Some(DecisionDeliveryState::Uncertain)
        );
    }

    /// The operator, days apart: "Public Website shows a (!) saying Swarm wrote
    /// a briefing to this worker and could not confirm it landed and has been
    /// that way for ages. It has no open tasks. Same with Sculpt Studio."
    ///
    /// Briefings were given a way to stop meaning something. Answers were not,
    /// so their marks accumulated — five of them in the live database, every
    /// one against a decision already resolved on a session already ended.
    #[test]
    fn an_answer_nobody_is_waiting_for_stops_marking_its_worker() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Sculpt Studio",
                ProviderKind::ClaudeCode,
                "/workspace/ss",
                false,
                1,
            )
            .unwrap();
        let session = WorkerSessionId::new();
        store.bind_worker_session(worker.id, session).unwrap();
        let decision = store
            .create_decision_request(&NewDecisionRequest {
                requesting_worker_id: worker.id,
                task_id: None,
                kind: DecisionRequestKind::Input,
                urgency: DecisionUrgency::Normal,
                title: "Which store listing?",
                summary: "Two listings could own this build.",
                reason: "Both are configured.",
                risk: "",
                evidence: "",
                suggested_action: "Use the production listing",
                allowed_actions: &["Use the production listing".to_owned()],
                operator_actions: &[],
                questions: &[],
                deadline: None,
                requested_command: None,
                requested_script: None,
            })
            .unwrap();
        // The delivery carries the answer, so it exists once the decision is
        // resolved rather than when it is asked.
        store
            .resolve_decision_request(
                decision.id,
                "Use the production listing",
                "",
                "inbox_action",
            )
            .unwrap();
        let claimed = store.claim_decision_deliveries(10).unwrap();
        assert_eq!(claimed.len(), 1, "the answer is delivered to its asker");
        let marked = store
            .fail_decision_delivery(decision.id, 11, DecisionDeliveryFailure::Uncertain)
            .unwrap();
        assert!(marked, "the delivery is recorded as unconfirmed");

        // While that terminal is still live the mark is worth carrying: the
        // operator can go and look at it.
        assert_eq!(store.forget_moot_unconfirmed_answers().unwrap(), 0);

        // Once the session has ended there is no terminal left to check and
        // nothing left to deliver.
        store.release_worker_session(session).unwrap();
        assert_eq!(store.forget_moot_unconfirmed_answers().unwrap(), 1);
        assert_eq!(store.forget_moot_unconfirmed_answers().unwrap(), 0);
    }
}

/// ONE DECISION PROJECTION, AND THIS IS WHAT KEEPS IT ONE.
///
/// There were two SELECT lists feeding `decision_from_row`, byte-identical once
/// alias and whitespace were normalised, and every column had to be added to
/// both. 076fb33 added the discharge derivation to one and missed the other.
///
/// ⚠️ THE TASK GUARD DOES NOT COVER THIS, which is the reason this file needs its
/// own. `the_task_projection_stays_singular` in lib.rs scans for the TASK
/// projection head; a decision projection opens with its own `d.`-aliased id
/// and hive columns, and is invisible to
/// it. A guard that knows about one table is not a guard about duplication.
///
/// This file was luckier than tasks were: the discharge column is read with `?`,
/// so a copy that forgets it errors rather than returning a plausible value. The
/// duplication is still worth removing — being noisy is not the same as being
/// safe, and the next column added might not be read strictly.
#[cfg(test)]
mod the_decision_projection_stays_singular {
    const SOURCE: &str = include_str!("decisions.rs");

    /// Split so the scanner does not match its own needle — this module lives in
    /// the file it reads.
    ///
    /// ⚠️ AND THE DOC COMMENT ABOVE COUNTS TOO. It first quoted the head
    /// verbatim to explain the problem, and the scan found two copies: one real
    /// and one in the sentence describing it. Prose about a needle is a needle.
    const PROJECTION_HEAD: &str = concat!("SELECT d.id,", " d.hive_id");
    const DERIVATION: &str = concat!("derive_", "discharge(");

    #[test]
    fn there_is_exactly_one_decision_projection() {
        let copies = SOURCE.matches(PROJECTION_HEAD).count();
        assert_eq!(
            copies, 1,
            "the decision projection appears {copies} times. Every column has to \
             be added to each one. Use DECISION_COLUMNS and supply only a FROM \
             and WHERE — the columns are alias-qualified `d.`, so alias the table \
             `d`."
        );
    }

    /// The derivation is the expensive part to duplicate, and it is written
    /// once and called once: by the reader every surface goes through.
    #[test]
    fn the_discharge_derivation_is_written_once() {
        let copies = SOURCE.matches(DERIVATION).count();
        assert_eq!(
            copies, 2,
            "the discharge derivation is named {copies} times; it should be one \
             definition and one call, in `read_decisions`. Two copies drifted \
             apart once already; whether an authorised act happened must not \
             depend on which query asked."
        );
    }
}

/// An answer typed in a terminal that Swarm saw and could not use.
///
/// ⚠️ WITHOUT THIS, A REFUSAL IS INDISTINGUISHABLE FROM THE BUG. The complaint
/// being fixed is "you answer in the terminal and Needs You stays lit". A bridge
/// that refuses an answer silently reproduces that exactly — the operator
/// answered, nothing happened, nothing explained it — while the code believes it
/// is working correctly.
///
/// ONE ROW PER DECISION, LATEST WINS. This is a notice about the open question,
/// not an audit trail of attempts: a second refusal replaces the first because
/// what the operator needs is the current reason to act, and a list of four
/// would bury it.
pub(super) fn migrate_refused_native_answers(
    tx: &rusqlite::Transaction<'_>,
) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS decision_native_answer_refusals (
             decision_id TEXT PRIMARY KEY
                 REFERENCES decision_requests(id) ON DELETE CASCADE,
             reason TEXT NOT NULL CHECK (reason IN
                 ('unverified','ambiguous','no_longer_applicable','conflicting')),
             seen_at INTEGER NOT NULL CHECK (seen_at >= 0)
         );",
    )?;
    tx.pragma_update(
        None,
        "user_version",
        crate::REFUSED_NATIVE_ANSWER_SCHEMA_VERSION,
    )
}

/// Binds a command grant to the session that asked and the script it runs
/// (ADR 0129).
///
/// A command request records the session that filed it, and the script it
/// names with the hash Swarm took of it. The grant copies all three, so it is
/// live only in that session and only while the script still has that hash.
/// Absent on every earlier request: none of those ran a named script, and
/// their grants, minted for the session-long rules this replaces, are never
/// live again.
pub(super) fn migrate_command_grant_scripts(
    tx: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    for (table, column) in [
        ("decision_requests", "requested_session_id"),
        ("decision_requests", "requested_script_path"),
        ("decision_requests", "requested_script_sha256"),
        ("decision_command_grants", "session_id"),
        ("decision_command_grants", "script_path"),
        ("decision_command_grants", "script_sha256"),
    ] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            [table, column],
            |row| row.get(0),
        )?;
        if !present {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT;"))?;
        }
    }
    tx.pragma_update(None, "user_version", version)
}

/// Records why Swarm filed a command request itself (ADR 0130): Claude's
/// reason for refusing the command, and the operator approval it followed.
///
/// Absent on every earlier request, all of which a worker or Queen filed.
pub(super) fn migrate_command_refusals(
    tx: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    for column in ["refusal_reason", "refusal_follows_decision_id"] {
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('decision_requests') WHERE name = ?1)",
            [column],
            |row| row.get(0),
        )?;
        if !present {
            tx.execute_batch(&format!(
                "ALTER TABLE decision_requests ADD COLUMN {column} TEXT;"
            ))?;
        }
    }
    tx.pragma_update(None, "user_version", version)
}

/// Lets a refusal say the question was asked and never answered.
///
/// 790e64aa taught the engine and the domain that reason on 2026-09-13 and left
/// this table's CHECK at the four reasons before it, so recording one failed.
/// A CHECK cannot be widened in place; the table is small and has no
/// dependants, so it is rebuilt with its rows.
pub(super) fn migrate_never_completed_refusals(
    tx: &rusqlite::Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE decision_native_answer_refusals_next (
             decision_id TEXT PRIMARY KEY
                 REFERENCES decision_requests(id) ON DELETE CASCADE,
             reason TEXT NOT NULL CHECK (reason IN
                 ('unverified','ambiguous','no_longer_applicable','conflicting',
                  'never_completed')),
             seen_at INTEGER NOT NULL CHECK (seen_at >= 0)
         );
         INSERT INTO decision_native_answer_refusals_next (decision_id, reason, seen_at)
             SELECT decision_id, reason, seen_at FROM decision_native_answer_refusals;
         DROP TABLE decision_native_answer_refusals;
         ALTER TABLE decision_native_answer_refusals_next
             RENAME TO decision_native_answer_refusals;",
    )?;
    tx.pragma_update(None, "user_version", version)
}

#[cfg(test)]
mod never_completed_refusal_migration {
    /// The rebuild keeps every refusal already recorded, and only then
    /// accepts the reason it exists to add.
    #[test]
    fn widening_the_reasons_keeps_the_refusals_already_recorded() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        let tx = connection.transaction().unwrap();
        tx.execute_batch(
            "CREATE TABLE decision_requests (id TEXT PRIMARY KEY);
             INSERT INTO decision_requests VALUES ('asked'), ('next');",
        )
        .unwrap();
        super::migrate_refused_native_answers(&tx).unwrap();
        tx.execute(
            "INSERT INTO decision_native_answer_refusals VALUES ('asked', 'ambiguous', 7)",
            [],
        )
        .unwrap();
        let never_completed =
            "INSERT INTO decision_native_answer_refusals VALUES ('next', 'never_completed', 8)";
        assert!(tx.execute(never_completed, []).is_err());

        super::migrate_never_completed_refusals(&tx, 212).unwrap();
        let kept: (String, String, i64) = tx
            .query_row(
                "SELECT decision_id, reason, seen_at FROM decision_native_answer_refusals",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(kept, ("asked".to_owned(), "ambiguous".to_owned(), 7));
        tx.execute(never_completed, []).unwrap();
    }
}

impl TaskStore {
    /// Records that an answer was seen for this decision and could not be used.
    ///
    /// SILENT ON A DECISION THAT IS NOT PENDING. A resolved question has nothing
    /// to tell the operator to do, and a notice on one would be an alarm about
    /// work already finished.
    ///
    /// # Errors
    /// Returns an error when persistence is unavailable.
    pub fn record_refused_native_answer(
        &self,
        decision_id: swarm_domain::DecisionRequestId,
        reason: swarm_domain::NativeAnswerRefusal,
        now: i64,
    ) -> Result<bool, TaskStoreError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "INSERT INTO decision_native_answer_refusals (decision_id, reason, seen_at)
             SELECT ?1, ?2, ?3 FROM decision_requests d
              WHERE d.id = ?1 AND d.state = 'pending'
             ON CONFLICT(decision_id) DO UPDATE
                 SET reason = excluded.reason, seen_at = excluded.seen_at",
            params![decision_id.to_string(), reason.as_str(), now],
        )?;
        Ok(changed > 0)
    }
}
