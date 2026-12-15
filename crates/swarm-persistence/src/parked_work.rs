//! The one pass that converts work parked before Swarm could tell its waits
//! apart (ADR 0228).
//!
//! Two kinds of parked work go to Queen, each as a wait on her, so her queue
//! is the one list and the tabs count right the day this ships:
//!
//! - A worker's date hold that names no source (ADR 0223). Queen says who
//!   set the date, or that nobody did. Work that recorded commits may be a
//!   measurement window, which its worker hands off with a Check line instead
//!   (ADR 0222).
//! - A task blocked only on tasks its own worker filed after it, which may be
//!   an umbrella over its pieces. Queen removes the links of a real one, and
//!   its worker hands it off with a Split line (ADR 0227).
//!
//! The pass runs once, in the schema step that adds its record, so it cannot
//! run twice or half.

use std::collections::{BTreeMap, btree_map::Entry};

use rusqlite::{Transaction, params};
use swarm_domain::{TaskActivityActor, TaskActivityActorKind, TaskId};

use crate::TaskStoreError;

/// How many tasks the pass converts. A live board had 25.
const MAX_PARKED_CONVERSIONS: i64 = 512;

pub(crate) fn migrate_parked_work(
    transaction: &Transaction<'_>,
    version: i64,
) -> rusqlite::Result<()> {
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS parked_work_conversions (
             task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
             block_sequence INTEGER NOT NULL,
             unsourced_date INTEGER NOT NULL CHECK (unsourced_date IN (0, 1)),
             split_pieces INTEGER NOT NULL CHECK (split_pieces >= 0),
             was_kind TEXT,
             was_resume_at INTEGER,
             was_blocked_until INTEGER,
             converted_at INTEGER NOT NULL,
             CHECK (unsourced_date = 1 OR split_pieces > 0)
         );",
    )?;
    let now: i64 = transaction.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
    convert(transaction, now)?;
    transaction.pragma_update(None, "user_version", version)
}

/// One blocked task the pass hands to Queen, and why.
#[derive(Default)]
struct Conversion {
    block_sequence: i64,
    was_kind: Option<String>,
    was_resume_at: Option<i64>,
    was_blocked_until: Option<i64>,
    /// The date an unsourced hold named, and whether the task recorded
    /// commits.
    unsourced_date: Option<(i64, bool)>,
    pieces: Vec<String>,
}

/// The current block's entry and wait, as both halves of the pass read them.
const CURRENT_BLOCK: &str = "FROM tasks t
     JOIN task_activity entry ON entry.task_id = t.id
      AND entry.sequence = (SELECT max(e.sequence) FROM task_activity e
                            WHERE e.task_id = t.id AND e.kind = 'state_changed')
     LEFT JOIN task_waits w ON w.task_id = t.id AND w.block_sequence = entry.sequence";

/// Converts the parked work this module describes, and returns how many tasks
/// it handed to Queen.
pub(crate) fn convert(transaction: &Transaction<'_>, now: i64) -> rusqlite::Result<usize> {
    let mut conversions: BTreeMap<String, Conversion> = BTreeMap::new();
    for held in unsourced_date_holds(transaction, now)? {
        conversions.insert(held.0, held.1);
    }
    for (task, found) in umbrellas(transaction)? {
        match conversions.entry(task) {
            Entry::Occupied(mut held) => held.get_mut().pieces = found.pieces,
            Entry::Vacant(slot) => {
                slot.insert(found);
            }
        }
    }
    for (task, conversion) in &conversions {
        write(transaction, task, conversion, now)?;
    }
    Ok(conversions.len())
}

fn unsourced_date_holds(
    transaction: &Transaction<'_>,
    now: i64,
) -> rusqlite::Result<Vec<(String, Conversion)>> {
    type Row = (
        String,
        i64,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        bool,
    );
    let rows: Vec<Row> = transaction
        .prepare(&format!(
            "SELECT t.id, entry.sequence, COALESCE(entry.note, ''), entry.actor_kind,
                    entry.actor_id, w.kind, w.resume_at, t.blocked_until,
                    EXISTS(SELECT 1 FROM task_commits k WHERE k.task_id = t.id)
             {CURRENT_BLOCK}
             WHERE t.state = 'blocked' AND t.removed_at IS NULL
               AND (w.kind = 'date' OR (w.task_id IS NULL AND t.blocked_until IS NOT NULL))
               AND COALESCE(w.resume_at, t.blocked_until) > ?1
               AND NOT EXISTS(SELECT 1 FROM task_checks c WHERE c.task_id = t.id
                   AND c.result IS NULL AND (c.due_at IS NULL OR c.due_at > ?1))
             ORDER BY t.position, t.id LIMIT ?2"
        ))?
        .query_map(params![now, MAX_PARKED_CONVERSIONS], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut held = Vec::new();
    for (task, sequence, note, actor_kind, actor_id, kind, resume_at, blocked_until, built) in rows
    {
        let Ok(kind_of_actor) = actor_kind.parse::<TaskActivityActorKind>() else {
            continue;
        };
        let Ok(task_id) = task.parse::<TaskId>() else {
            continue;
        };
        let actor = TaskActivityActor {
            kind: kind_of_actor,
            id: actor_id,
        };
        // ADR 0223's own check, run over the note that made the hold.
        match crate::date_sources::ensure_date_source(transaction, task_id, &note, &actor, false) {
            Ok(()) => continue,
            Err(TaskStoreError::InvalidTaskWait(_)) => {}
            Err(TaskStoreError::Sql(error)) => return Err(error),
            Err(other) => return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(other))),
        }
        let Some(date) = resume_at.or(blocked_until) else {
            continue;
        };
        held.push((
            task,
            Conversion {
                block_sequence: sequence,
                was_kind: kind,
                was_resume_at: resume_at,
                was_blocked_until: blocked_until,
                unsourced_date: Some((date, built)),
                pieces: Vec::new(),
            },
        ));
    }
    Ok(held)
}

/// Blocked tasks whose every open prerequisite was filed after them by their
/// own worker, with those prerequisites.
fn umbrellas(transaction: &Transaction<'_>) -> rusqlite::Result<Vec<(String, Conversion)>> {
    type Row = (
        String,
        i64,
        Option<String>,
        Option<i64>,
        Option<i64>,
        String,
    );
    let rows: Vec<Row> = transaction
        .prepare(&format!(
            "SELECT t.id, entry.sequence, w.kind, w.resume_at, t.blocked_until,
                    group_concat(piece.id, ',')
             {CURRENT_BLOCK}
             JOIN task_prerequisites p ON p.task_id = t.id
             JOIN tasks piece ON piece.id = p.prerequisite_id
             WHERE t.state = 'blocked' AND t.removed_at IS NULL
               AND t.assigned_worker_id IS NOT NULL
               AND (w.task_id IS NULL OR w.kind IN ('task', 'date'))
               AND piece.removed_at IS NULL AND piece.state NOT IN ('completed', 'abandoned')
               AND NOT EXISTS(SELECT 1 FROM task_checks c WHERE c.task_id = t.id)
             GROUP BY t.id
             HAVING SUM(CASE WHEN piece.created_at >= t.created_at AND EXISTS(
                        SELECT 1 FROM task_activity filed WHERE filed.task_id = piece.id
                          AND filed.kind = 'created' AND filed.actor_kind = 'worker'
                          AND filed.actor_id = t.assigned_worker_id)
                      THEN 0 ELSE 1 END) = 0
             ORDER BY t.position, t.id LIMIT ?1"
        ))?
        .query_map([MAX_PARKED_CONVERSIONS], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .map(|(task, sequence, kind, resume_at, blocked_until, pieces)| {
            let mut pieces: Vec<String> = pieces.split(',').map(str::to_owned).collect();
            pieces.sort();
            pieces.dedup();
            let conversion = Conversion {
                block_sequence: sequence,
                was_kind: kind,
                was_resume_at: resume_at,
                was_blocked_until: blocked_until,
                unsourced_date: None,
                pieces,
            };
            (task, conversion)
        })
        .collect())
}

/// What Queen is asked, in the wait's Needs line. At most about 900
/// characters, under the wait's 1,000.
fn needs(conversion: &Conversion) -> String {
    let mut asks = Vec::new();
    if let Some((date, built)) = conversion.unsourced_date {
        let mut ask = format!(
            "Its worker held it until {} without saying who set that date (ADR 0223). Say who \
             did in a message here, and its worker blocks it again citing you, or say nobody \
             did, and it goes back to its worker.",
            swarm_domain::format_rfc3339_seconds(date)
        );
        if built {
            ask.push_str(
                " It recorded commits: if the date is a window to measure released work, its \
                 worker hands it off with a Check line instead.",
            );
        }
        asks.push(ask);
    }
    if !conversion.pieces.is_empty() {
        let named = if conversion.pieces.len() <= 4 {
            conversion.pieces.join(", ")
        } else {
            format!(
                "{} and {} more",
                conversion.pieces[..4].join(", "),
                conversion.pieces.len() - 4
            )
        };
        asks.push(format!(
            "It waits only on tasks its own worker filed after it: {named}. If its work was split \
             into them, remove those links and move it to Ready, and its worker hands it off \
             with a Split line. If they are steps before it, say so here, and it keeps waiting \
             on them."
        ));
    }
    asks.join(" ")
}

fn write(
    transaction: &Transaction<'_>,
    task: &str,
    conversion: &Conversion,
    now: i64,
) -> rusqlite::Result<()> {
    let needs = needs(conversion);
    if conversion.was_kind.is_some() {
        transaction.execute(
            "UPDATE task_waits SET kind = 'queen', needs = ?3, party = NULL, resume_at = NULL,
                 done_at = NULL, answer = NULL, created_at = ?4,
                 actor_kind = 'system', actor_id = NULL
             WHERE task_id = ?1 AND block_sequence = ?2",
            params![task, conversion.block_sequence, needs, now],
        )?;
    } else {
        transaction.execute(
            "INSERT INTO task_waits
                 (task_id, block_sequence, kind, needs, created_at, actor_kind, actor_id)
             VALUES (?1, ?2, 'queen', ?3, ?4, 'system', NULL)",
            params![task, conversion.block_sequence, needs, now],
        )?;
    }
    transaction.execute(
        "UPDATE tasks SET blocked_until = NULL, updated_at = ?2 WHERE id = ?1",
        params![task, now],
    )?;
    let why = match (
        conversion.unsourced_date.is_some(),
        conversion.pieces.is_empty(),
    ) {
        (true, true) => "its worker's date hold named no source",
        (false, _) => "it may be an umbrella over tasks its worker filed after it",
        (true, false) => {
            "its worker's date hold named no source, and it may be an umbrella over tasks its \
             worker filed after it"
        }
    };
    transaction.execute(
        "INSERT INTO task_activity (task_id, kind, note, actor_kind, actor_id)
         VALUES (?1, 'noted', ?2, 'system', NULL)",
        params![
            task,
            format!(
                "Swarm's one-time pass over parked work (ADR 0228) moved this to wait on Queen: \
                 {why}."
            )
        ],
    )?;
    transaction.execute(
        "INSERT INTO parked_work_conversions (task_id, block_sequence, unsourced_date,
             split_pieces, was_kind, was_resume_at, was_blocked_until, converted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            task,
            conversion.block_sequence,
            conversion.unsourced_date.is_some(),
            i64::try_from(conversion.pieces.len()).unwrap_or(i64::MAX),
            conversion.was_kind,
            conversion.was_resume_at,
            conversion.was_blocked_until,
            now
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use swarm_domain::{
        BlockedLane, CommitRepositoryState, CommitVerdict, NextMoveOwner, ProviderKind,
        TaskActivityActor, TaskCommit, TaskId, TaskPriority, TaskState, TaskWaitKind, WorkerId,
        WorkerMessagePurpose, WorkerSessionId,
    };

    use crate::TaskStore;

    fn now(store: &TaskStore) -> i64 {
        store
            .connection()
            .unwrap()
            .query_row("SELECT unixepoch()", [], |row| row.get(0))
            .unwrap()
    }

    fn worker(store: &TaskStore) -> WorkerId {
        let worker = store
            .create_worker("Builder", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        store
            .bind_worker_session(worker.id, WorkerSessionId::new())
            .unwrap();
        worker.id
    }

    /// A task its worker holds Active.
    fn active(store: &TaskStore, worker: WorkerId, title: &str) -> TaskId {
        let task = store.create_task(title, "/workspace").unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task_to_worker(task.id, worker).unwrap();
        store.transition_task(task.id, TaskState::Active).unwrap();
        task.id
    }

    fn hold_note(store: &TaskStore, days: i64) -> String {
        format!(
            "Moving on to the other work first.\nBlocked until: {}",
            swarm_domain::format_rfc3339_seconds(now(store) + days * 86_400)
        )
    }

    /// A date hold as a worker set one before ADR 0223 checked them: the
    /// operator's move, then put down to the worker.
    fn worker_s_old_hold(store: &TaskStore, task: TaskId, by: WorkerId) {
        store
            .transition_task_with_note_as(
                task,
                TaskState::Blocked,
                &hold_note(store, 3),
                &TaskActivityActor::operator(),
            )
            .unwrap();
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE task_activity SET actor_kind = 'worker', actor_id = ?2
                 WHERE sequence = (SELECT max(sequence) FROM task_activity
                                   WHERE task_id = ?1 AND kind = 'state_changed')",
                [task.to_string(), by.to_string()],
            )
            .unwrap();
    }

    fn run_pass(store: &TaskStore) -> usize {
        let at = now(store);
        let mut connection = store.connection().unwrap();
        let transaction = connection.transaction().unwrap();
        let converted = super::convert(&transaction, at).unwrap();
        transaction.commit().unwrap();
        converted
    }

    fn wait_kind(store: &TaskStore, task: TaskId) -> TaskWaitKind {
        store.get_task(task).unwrap().wait.unwrap().kind
    }

    /// Holds the pass leaves alone: one citing Queen's message, Queen's own,
    /// the operator's, and one whose date has come.
    fn holds_the_pass_leaves(store: &TaskStore, builder: WorkerId) -> [TaskId; 4] {
        // A worker's hold citing Queen's message on it is sourced.
        let sourced = active(store, builder, "Open the spring sale");
        let message = uuid::Uuid::now_v7().to_string();
        store
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO task_messages (id, task_id, sender, recipient, body)
                 VALUES (?1, ?2, 'queen', 'worker', 'Hold it until the sale opens.')",
                [message.clone(), sourced.to_string()],
            )
            .unwrap();
        store
            .transition_task_with_note_as(
                sourced,
                TaskState::Blocked,
                &format!("{}\nSource: message {message}", hold_note(store, 3)),
                &TaskActivityActor::worker(builder),
            )
            .unwrap();

        // Queen's and the operator's dates need no source.
        let queen = store.ensure_queen("/workspace/queen").unwrap();
        let queen_s = active(store, builder, "Renew the certificate");
        store
            .transition_task_with_note_as(
                queen_s,
                TaskState::Blocked,
                &hold_note(store, 3),
                &TaskActivityActor::worker(queen.id),
            )
            .unwrap();
        let operator_s = active(store, builder, "Send the invoices");
        store
            .transition_task_with_note_as(
                operator_s,
                TaskState::Blocked,
                &hold_note(store, 3),
                &TaskActivityActor::operator(),
            )
            .unwrap();

        // A hold whose date has come returns by itself on the next pass.
        let due = active(store, builder, "Read the export timings");
        worker_s_old_hold(store, due, builder);
        store
            .connection()
            .unwrap()
            .execute_batch(&format!(
                "UPDATE task_waits SET resume_at = unixepoch() - 60 WHERE task_id = '{due}';
                 UPDATE tasks SET blocked_until = unixepoch() - 60 WHERE id = '{due}';"
            ))
            .unwrap();

        [sourced, queen_s, operator_s, due]
    }

    #[test]
    fn the_pass_hands_queen_each_worker_s_date_hold_that_names_no_source() {
        let store = TaskStore::in_memory().unwrap();
        let builder = worker(&store);

        let unsourced = active(&store, builder, "Tidy the export page");
        worker_s_old_hold(&store, unsourced, builder);

        let built = active(&store, builder, "Speed up the nightly export");
        let commit = TaskCommit {
            sha: "2222222222222222222222222222222222222222".into(),
            verdict: CommitVerdict::Present,
            subject: "perf: batch the nightly export".into(),
            changed_paths: vec!["src/export.rs".into()],
            found_in: None,
            on_default_branch: Some(true),
        };
        store
            .record_task_commits(
                built,
                "/workspace",
                CommitRepositoryState::Read,
                &[commit],
                1,
            )
            .unwrap();
        worker_s_old_hold(&store, built, builder);

        let exempt = holds_the_pass_leaves(&store, builder);

        assert_eq!(run_pass(&store), 2);
        for task in [unsourced, built] {
            let converted = store.get_task(task).unwrap();
            let wait = converted.wait.unwrap();
            assert_eq!(wait.kind, TaskWaitKind::Queen);
            assert_eq!(wait.resume_at, None);
            assert!(
                wait.needs.contains("without saying who set that date"),
                "{}",
                wait.needs
            );
            assert_eq!(converted.blocked_until, None);
            assert_eq!(converted.lane, Some(BlockedLane::WaitingOnOthers));
            assert_eq!(converted.next_move_owner, NextMoveOwner::Queen);
        }
        assert!(
            !store
                .get_task(unsourced)
                .unwrap()
                .wait
                .unwrap()
                .needs
                .contains("Check line"),
            "only work that built something is asked about a measurement window"
        );
        assert!(
            store
                .get_task(built)
                .unwrap()
                .wait
                .unwrap()
                .needs
                .contains("Check line")
        );
        for task in exempt {
            assert_eq!(wait_kind(&store, task), TaskWaitKind::Date, "{task}");
        }
        let recorded: i64 = store
            .connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM parked_work_conversions
                 WHERE unsourced_date = 1 AND split_pieces = 0 AND was_kind = 'date'
                   AND was_resume_at IS NOT NULL AND was_blocked_until IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recorded, 2);
        assert_eq!(
            run_pass(&store),
            0,
            "a converted task is not converted again"
        );

        // Queen's answer sends it back to its worker, as any wait on her.
        store
            .send_queen_worker_message(
                unsourced,
                builder,
                WorkerMessagePurpose::AssignedTask,
                "Nobody set that date. Go on with it.",
                None,
                now(&store),
            )
            .unwrap();
        store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(store.get_task(unsourced).unwrap().state, TaskState::Active);
    }

    /// What the pass recorded: each task, whether its date was unsourced, and
    /// how many pieces it named.
    fn recorded(store: &TaskStore) -> Vec<(String, bool, i64)> {
        store
            .connection()
            .unwrap()
            .prepare(
                "SELECT task_id, unsourced_date, split_pieces FROM parked_work_conversions
                 ORDER BY task_id",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn complete(store: &TaskStore, task: TaskId) {
        for state in [
            TaskState::Ready,
            TaskState::Active,
            TaskState::Review,
            TaskState::Completed,
        ] {
            store.transition_task(task, state).unwrap();
        }
    }

    #[test]
    fn the_pass_asks_queen_about_tasks_blocked_only_on_pieces_their_worker_filed_after_them() {
        let store = TaskStore::in_memory().unwrap();
        let builder = worker(&store);
        let as_builder = TaskActivityActor::worker(builder);
        let file = |title: &str| {
            store
                .create_task_with_details_as(
                    title,
                    "",
                    TaskPriority::Normal,
                    "/workspace",
                    &as_builder,
                )
                .unwrap()
                .id
        };
        let link = |task: TaskId, piece: TaskId| {
            store
                .add_task_prerequisite(task, piece, "Carries part of it", &as_builder, 1)
                .unwrap();
        };

        let umbrella = active(&store, builder, "The export work");
        let piece = file("The export page");
        store.transition_task(umbrella, TaskState::Blocked).unwrap();
        link(umbrella, piece);

        // Filed by someone else, or before it: ordinary sequencing.
        let follows_other = active(&store, builder, "Announce the export");
        let other_worker = store
            .create_worker("Helper", ProviderKind::ClaudeCode, "/workspace", false, 1)
            .unwrap();
        let others = store
            .create_task_with_details_as(
                "The export email",
                "",
                TaskPriority::Normal,
                "/workspace",
                &TaskActivityActor::worker(other_worker.id),
            )
            .unwrap()
            .id;
        store
            .transition_task(follows_other, TaskState::Blocked)
            .unwrap();
        link(follows_other, others);
        let earlier = file("The export schema");
        store
            .connection()
            .unwrap()
            .execute(
                "UPDATE tasks SET created_at = created_at - 600 WHERE id = ?1",
                [earlier.to_string()],
            )
            .unwrap();
        let follows_earlier = active(&store, builder, "Document the export");
        store
            .transition_task(follows_earlier, TaskState::Blocked)
            .unwrap();
        link(follows_earlier, earlier);

        // Both at once: asked once, about both.
        let both = active(&store, builder, "The import work");
        let both_piece = file("The import page");
        worker_s_old_hold(&store, both, builder);
        link(both, both_piece);

        assert_eq!(run_pass(&store), 2);
        let needs = store.get_task(umbrella).unwrap().wait.unwrap();
        assert_eq!(needs.kind, TaskWaitKind::Queen);
        assert!(
            needs.needs.contains(&piece.to_string()) && needs.needs.contains("Split line"),
            "{}",
            needs.needs
        );
        let asked_both = store.get_task(both).unwrap().wait.unwrap().needs;
        assert!(
            asked_both.contains("without saying who set that date")
                && asked_both.contains(&both_piece.to_string()),
            "{asked_both}"
        );
        for task in [follows_other, follows_earlier] {
            assert_ne!(wait_kind(&store, task), TaskWaitKind::Queen, "{task}");
        }
        let recorded = recorded(&store);
        let mut expected = vec![
            (umbrella.to_string(), false, 1),
            (both.to_string(), true, 1),
        ];
        expected.sort();
        assert_eq!(recorded, expected);

        // Queen says they are steps before it: it keeps waiting on them, and
        // comes back once they are done.
        store
            .send_queen_worker_message(
                umbrella,
                builder,
                WorkerMessagePurpose::AssignedTask,
                "Those are steps before it, not its pieces.",
                None,
                now(&store),
            )
            .unwrap();
        store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(store.get_task(umbrella).unwrap().state, TaskState::Blocked);
        complete(&store, piece);
        store.resume_cleared_waits(now(&store)).unwrap();
        assert_eq!(store.get_task(umbrella).unwrap().state, TaskState::Active);
    }
}
