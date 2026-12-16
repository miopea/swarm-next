//! What a blocked task is waiting for, and who must act (ADR 0119).
//!
//! A wait is named in the Blocked note, by marker lines, for the reason the
//! date hold already is: an MCP client fetches its tool list once when it
//! connects, so a new argument would be invisible to every worker already
//! running. A line in the note works from every session that exists, and the
//! refusal that teaches the format is a tool result, which they all see.

use serde::{Deserialize, Serialize};

/// The shortest wait a recheck or resume time may name.
pub const MIN_WAIT_SECONDS: i64 = 60 * 60;
/// The longest. A longer wait is blocked again when it comes back.
pub const MAX_WAIT_SECONDS: i64 = 30 * 86_400;
/// What must happen, in words.
pub const MAX_WAIT_NEEDS_BYTES: usize = 500;
/// The outside party's name.
pub const MAX_WAIT_PARTY_BYTES: usize = 120;

/// What a block waits for.
///
/// A wait on another task is still a prerequisite and a wait on an answer is
/// still a decision link, recorded where they always were. The `Task` and
/// `Decision` rows only say that THIS block waits on them. That matters
/// because the links outlive the block: a decision answered in September is
/// still linked when the task is blocked again in October for a reason nobody
/// recorded, and bringing that task back because its old decision is answered
/// would be wrong.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskWaitKind {
    /// Another task must finish. The prerequisites say which.
    Task,
    /// The operator must answer. The linked decision says what.
    Decision,
    /// The operator must do something. It is a Needs you item until they press
    /// Done.
    OperatorAction,
    /// A named outside party must act. The worker rechecks at `resume_at`.
    Outside,
    /// Nobody can act until `resume_at`.
    Date,
    /// Queen must answer. She is on the board, so the task is in her queue
    /// until she answers its worker on it (ADR 0166).
    Queen,
}

impl TaskWaitKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Decision => "decision",
            Self::OperatorAction => "operator_action",
            Self::Outside => "outside",
            Self::Date => "date",
            Self::Queen => "queen",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "task" => Some(Self::Task),
            "decision" => Some(Self::Decision),
            "operator_action" => Some(Self::OperatorAction),
            "outside" => Some(Self::Outside),
            "date" => Some(Self::Date),
            "queen" => Some(Self::Queen),
            _ => None,
        }
    }
}

/// A wait named in a Blocked note.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskWait {
    pub kind: TaskWaitKind,
    /// What must happen, in words.
    pub needs: String,
    /// Who must act, for an outside wait.
    pub party: Option<String>,
    /// When the task comes back by itself, for an outside or date wait.
    pub resume_at: Option<i64>,
}

/// The current wait on a blocked task, as the board shows it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskWaitView {
    pub kind: TaskWaitKind,
    pub needs: String,
    pub party: Option<String>,
    pub resume_at: Option<i64>,
    /// When the operator pressed Done, for an operator action, or when Queen
    /// answered, for a wait on her.
    pub done_at: Option<i64>,
    /// Whether it had cleared when it was read.
    pub cleared: bool,
    /// Whether the block was entered from Draft. A draft has never been made
    /// ready to start, so when its wait clears it goes back to Queen to decide
    /// rather than coming back by itself (ADR 0152). Absent in snapshots
    /// written before this existed, which read as not. Left out when false, so
    /// every task that is not a former draft serializes exactly as before and
    /// no review evidence written before this changes because of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub entered_from_draft: bool,
}

impl TaskWaitView {
    /// Whether this wait has cleared at `now`, so the task may come back.
    #[must_use]
    pub fn cleared_at(&self, now: i64) -> bool {
        match self.kind {
            // Read from the gates themselves, which the board holds.
            TaskWaitKind::Task | TaskWaitKind::Decision => self.cleared,
            TaskWaitKind::OperatorAction | TaskWaitKind::Queen => self.done_at.is_some(),
            TaskWaitKind::Outside | TaskWaitKind::Date => {
                self.resume_at.is_some_and(|resume| resume <= now)
            }
        }
    }
}

impl crate::NextMoveOwner {
    /// A typed wait names who must act, so a blocked task with one is never
    /// Queen's to judge (ADR 0119), unless it names her (ADR 0166).
    ///
    /// - An operator action that is not done is the operator's.
    /// - A wait on Queen that she has not answered is hers, whatever the
    ///   earlier rules left (ADR 0166).
    /// - An answered one that has not cleared is held only by its gates, an
    ///   unfinished prerequisite or a pending decision, and waits on them.
    /// - An outside or date wait that has not cleared is nobody's until then.
    /// - A cleared wait is the assigned worker's, provided its prerequisites
    ///   are done. Swarm moves it back to Ready by itself, and this is what the
    ///   board says in the moment before it does.
    /// - Except on a block entered from Draft: that comes back to Queen, and
    ///   nothing moves it by itself (ADR 0152).
    ///
    /// A pending decision still wins: the operator's answer is the next move.
    #[must_use]
    pub fn after_wait(
        self,
        state: crate::TaskState,
        wait: Option<&TaskWaitView>,
        assigned: bool,
        prerequisites: &[crate::TaskPrerequisite],
    ) -> Self {
        let Some(wait) = wait else {
            return self;
        };
        if state != crate::TaskState::Blocked
            || self == Self::Operator
            || matches!(wait.kind, TaskWaitKind::Task | TaskWaitKind::Decision) && !wait.cleared
        {
            return self;
        }
        if wait.cleared {
            if !prerequisites.iter().all(crate::TaskPrerequisite::satisfied) {
                return Self::Blocked;
            }
            return if assigned && !wait.entered_from_draft {
                Self::Worker
            } else {
                Self::Queen
            };
        }
        // ANSWERED IS NOT CLEARED. A wait clears when it is answered AND its
        // gates are clear, so an answer given while a prerequisite was still
        // open left it uncleared, and read by its kind it stayed with whoever
        // had answered. One task stayed in Queen's queue after she answered it
        // and raised a review run every couple of minutes. Only Queen's answer
        // and the operator's Done set done_at.
        if wait.done_at.is_some() {
            return Self::Blocked;
        }
        match wait.kind {
            TaskWaitKind::OperatorAction => Self::Operator,
            TaskWaitKind::Queen => Self::Queen,
            TaskWaitKind::Task
            | TaskWaitKind::Decision
            | TaskWaitKind::Outside
            | TaskWaitKind::Date => Self::Blocked,
        }
    }
}

/// How to name a wait, said once so every refusal teaches the same format.
pub const TASK_WAIT_FORMAT: &str = "Name the wait with marker lines in the Blocked note:\n\
     - The operator must do something:\n  Waiting on: operator\n  Needs: <what they must do>\n\
     - The operator must answer or choose: no wait line. Ask it with swarm_request_decision \
     on the task, which blocks the task until they answer.\n\
     - Queen must answer or decide:\n  Waiting on: Queen\n  Needs: <what she must answer>\n  \
     No Recheck: the task is in her queue until she answers you on it.\n  \
     Her GO on a pull request of finished work is not a wait: move the task to Review. Only \
     work with more still to do blocks on it, saying so: Still to do: <what is left>\n\
     - Someone off the board must act:\n  Waiting on: <who>\n  Needs: <what must happen>\n  \
     Recheck: <when to check again, e.g. 2026-10-20T13:00:00Z>\n\
     - Someone set a date before which nothing can happen:\n  Blocked until: <e.g. 2026-11-16T14:00:00Z>\n  \
     Source: decision <id>, message <id> (Queen's or the operator's, on this task), or task \
     text \"<the task's words naming the date>\"\n  A worker does not give itself a date: work \
     that can go on stays Ready, and finished work that needs watching takes a Check line.\n\
     Another worker on the board is not a wait: link the task it must finish with \
     prerequisite_id. So is a release, merge or deploy that a task on the board carries, \
     your own task included: link that task, and the work comes back when it completes, \
     not at a Recheck. Times are UTC with a Z, between one hour and 30 days ahead. The task \
     comes back to you by itself when the time arrives, the operator presses Done, or Queen \
     answers.";

/// Why a wait naming a task on the board is refused (ADR 0303). Its full id
/// and title come first.
pub const BOARD_TASK_NAMED_AS_A_WAIT: &str = "is a task on this board, not someone off it. \
     A wait on it rests until its Recheck, however soon the task is done. Link it with \
     prerequisite_id on this call instead, with a line \"Needs from it: <what it makes that \
     this one cannot go on without>\" and no Waiting on or Recheck lines, and the work comes \
     back when that task completes.";

/// Why a wait naming another worker on the board is refused (ADR 0166).
pub const BOARD_WORKER_NAMED_AS_A_WAIT: &str = "is a worker on this board, not someone off \
     it, and a wait on them is nobody's to act on: it rests until its Recheck and comes back \
     unchanged. If this waits on their task, link that task with prerequisite_id on this call, \
     and it comes back when that task completes. If Queen must route it, name her: \
     \"Waiting on: Queen\".";

/// Whether "Needs:" names the operator's own move: "the operator's release",
/// "the operator's word". Under another party's name, nobody would ask them.
///
/// Deliberately narrow: the possessive only, so "nothing from the operator"
/// and "report to the operator" pass. A miss records the wait as before.
#[must_use]
pub fn needs_the_operator_s_move(needs: &str) -> bool {
    let lower = needs.to_lowercase();
    lower.contains("operator's") || lower.contains("operator\u{2019}s")
}

/// The words that make the operator the carrier of someone else's answer.
const OPERATOR_CARRIES: &[&str] = &[
    "through the operator",
    "via the operator",
    "relayed by the operator",
];

/// Whether "Waiting on:" names the operator as the one who acts or carries
/// the wait: "a tester, through the operator", "operator: complete the
/// sign-in", "the operator's next reload". The move is theirs, and as an
/// outside party nobody would ask them: it rested until its Recheck in
/// Scheduled, out of Needs you (ADR 0210).
///
/// Deliberately narrow, like the "Needs:" check: the operator leading the
/// party, or carrying it. "the 2027 window (operator estimate)" and "support,
/// via the operator's ticket" pass, because there the operator's part is
/// incidental or already done. A miss records the wait as before.
#[must_use]
pub fn party_is_the_operator(party: &str) -> bool {
    let lower = party.trim().to_lowercase().replace('\u{2019}', "'");
    let ends_a_word = |rest: &str, possessive_counts: bool| {
        rest.chars()
            .next()
            .is_none_or(|next| !next.is_alphanumeric() && (possessive_counts || next != '\''))
    };
    let led = ["the operator", "operator"].iter().any(|lead| {
        lower
            .strip_prefix(lead)
            .is_some_and(|rest| ends_a_word(rest, true))
    });
    led || OPERATOR_CARRIES.iter().any(|phrase| {
        lower
            .match_indices(phrase)
            .any(|(at, _)| ends_a_word(&lower[at + phrase.len()..], false))
    })
}

/// The lane a blocked task sits in on the board (ADR 0210, ADR 0240). One
/// Blocked state in the model; the lane is read from what the block waits on,
/// so nothing is stored and nothing has to move when a wait changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockedLane {
    /// Another task has to finish first (ADR 0240). The task it waits on is
    /// the one chased, not this one.
    Blocked,
    /// Waits on a date assigned to it, or on a Check's time, and comes back by
    /// itself when it arrives.
    Scheduled,
    /// Waits on a person or party: the operator, Queen, or someone off the
    /// board (ADR 0240). The board's tab reads "Waiting on". The wire name is
    /// kept, so a Keeper and its members still read each other's counts.
    WaitingOnOthers,
}

/// One task as the lane reading sees it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaneStep {
    pub state: crate::TaskState,
    pub title: String,
    pub wait: Option<TaskWaitView>,
    pub blocked_until: Option<i64>,
    /// Its prerequisites that can still finish: neither completed, abandoned
    /// nor removed. For work in Awaiting release, what its release waits for.
    pub waits_on: Vec<crate::TaskId>,
    /// A Check task's check that still holds it: no result yet, and its
    /// time not yet come (ADR 0222).
    pub check_holds: bool,
    /// The task a Check task checks. Until its deployment is recorded the
    /// Check is Blocked by it (ADR 0240).
    pub checks: Option<crate::TaskId>,
    /// Who moves this task next, as its own row says (ADR 0248).
    pub next_move_owner: crate::NextMoveOwner,
    pub assigned_worker_id: Option<crate::WorkerId>,
    pub workspace: String,
}

/// The task another task waits on, for its row: "Blocked by <title>" (ADR
/// 0240). A Review or a Draft behind a prerequisite names it too (ADR 0248),
/// and so does merged work whose release waits for one (ADR 0280).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LaneThrough {
    pub task_id: crate::TaskId,
    pub title: String,
    /// When that task comes back by itself, when it has a date of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returns_at: Option<i64>,
    /// Who moves that task next (ADR 0248). Absent from a server before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_by: Option<WaitMover>,
}

/// Who moves the task a waiting task waits on: that task's own next move,
/// read from its own row (ADR 0248).
///
/// THE LIMIT IS THAT TASK'S OWN. Its row already turns Queen's when its own
/// limit passes (ADR 0244, ADR 0246), so the waiting task names Queen then,
/// with no timer of its own.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WaitMover {
    pub owner: crate::NextMoveOwner,
    /// Its assignee. Absent for shared Ready work, which its repository's
    /// workers take (ADR 0201).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<crate::WorkerId>,
    /// Its repository, so shared work can say whose queue it is in.
    pub workspace: String,
}

impl LaneThrough {
    /// `task_id`, as its own reading `step` names it.
    fn of(task_id: crate::TaskId, step: LaneStep) -> Self {
        Self {
            task_id,
            returns_at: step
                .wait
                .as_ref()
                .and_then(|wait| wait.resume_at)
                .or(step.blocked_until)
                .filter(|_| step.state == crate::TaskState::Blocked),
            moved_by: Some(WaitMover {
                owner: step.next_move_owner,
                worker_id: step.assigned_worker_id,
                workspace: step.workspace,
            }),
            title: step.title,
        }
    }

    /// The task a Review or a Draft waits on: the first of its
    /// prerequisites that can still finish (ADR 0248). For work in Awaiting
    /// release, the first task its release waits for (ADR 0280). A Blocked
    /// task's is read with its lane by [`BlockedLane::read`]. None in any
    /// other state, with nothing to wait on, or when `lookup` cannot find it.
    #[must_use]
    pub fn behind(
        step: &LaneStep,
        lookup: impl FnOnce(crate::TaskId) -> Option<LaneStep>,
    ) -> Option<Self> {
        if !matches!(
            step.state,
            crate::TaskState::Review | crate::TaskState::Draft | crate::TaskState::AwaitingRelease
        ) {
            return None;
        }
        let first = step.waits_on.first().copied()?;
        lookup(first).map(|prerequisite| Self::of(first, prerequisite))
    }
}

/// A blocked task's lane, and the task it waits on when it is Blocked by one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaneReading {
    pub lane: BlockedLane,
    pub through: Option<LaneThrough>,
}

impl BlockedLane {
    /// The lane of a task in `state` from its own wait alone, or none when it
    /// is not blocked. [`BlockedLane::read`] adds its prerequisites, which
    /// make it Blocked whatever its wait says.
    ///
    /// - A wait on a person or party (a decision, an operator action, Queen,
    ///   someone off the board) is Waiting on.
    /// - A date is Scheduled. So is a block with no typed wait and a
    ///   `blocked_until`: a date hold recorded before typed waits, or one past
    ///   their 30-day range.
    /// - A Check task whose check still holds is Scheduled once its
    ///   deployment wrote its date wait, and Blocked before that, by the task
    ///   it checks (ADR 0222, ADR 0240). A wait on someone set on top of it
    ///   says who, and decides.
    /// - A wait on a task is Blocked, and so is a block that names nothing,
    ///   which is refused now and only reads from before.
    #[must_use]
    pub fn of(
        state: crate::TaskState,
        wait: Option<&TaskWaitView>,
        blocked_until: Option<i64>,
        check_holds: bool,
    ) -> Option<Self> {
        if state != crate::TaskState::Blocked {
            return None;
        }
        let kind = wait.map(|wait| wait.kind);
        if check_holds && kind.is_none() {
            return Some(Self::Blocked);
        }
        Some(match kind {
            Some(TaskWaitKind::Date) => Self::Scheduled,
            Some(
                TaskWaitKind::Decision
                | TaskWaitKind::OperatorAction
                | TaskWaitKind::Queen
                | TaskWaitKind::Outside,
            ) => Self::WaitingOnOthers,
            None if blocked_until.is_some() => Self::Scheduled,
            Some(TaskWaitKind::Task) | None => Self::Blocked,
        })
    }

    /// The lane of a blocked task (ADR 0240). Any prerequisite that can still
    /// finish makes it Blocked, wherever that task's own wait ends, and its
    /// row names the first of them, with that task's own date when it has
    /// one. Otherwise its own wait decides, as [`BlockedLane::of`] reads it,
    /// and a Check waiting for its deployment names the task it checks.
    ///
    /// `lookup` is asked for the named prerequisite only, so a reading costs
    /// one look however long the chain behind it. A prerequisite it cannot
    /// find is still waited on: the row names nothing. None when `step` is
    /// not blocked.
    #[must_use]
    pub fn read(
        step: &LaneStep,
        mut lookup: impl FnMut(crate::TaskId) -> Option<LaneStep>,
    ) -> Option<LaneReading> {
        let lane = Self::of(
            step.state,
            step.wait.as_ref(),
            step.blocked_until,
            step.check_holds,
        )?;
        let waiting_for_its_deployment = step.check_holds && step.wait.is_none();
        let Some(first) = step
            .waits_on
            .first()
            .copied()
            .or(step.checks.filter(|_| waiting_for_its_deployment))
        else {
            return Some(LaneReading {
                lane,
                through: None,
            });
        };
        let through = lookup(first).map(|prerequisite| LaneThrough::of(first, prerequisite));
        Some(LaneReading {
            lane: Self::Blocked,
            through,
        })
    }
}

/// Why an agent's operator action that asks for a decision is refused.
pub const DECISION_NAMED_AS_AN_ACTION: &str = "\"Needs:\" asks the operator to decide: to \
     approve, choose, rule or give a go. An operator action has only a Done button, which \
     carries no answer, so it would sit in Needs you as a to-do they cannot answer. Ask it \
     with swarm_request_decision on this task instead. The task blocks on the decision and \
     comes back to you when they answer. \"Waiting on: operator\" is for something they do \
     themselves, such as signing in or arranging a person.";

/// Words that open a request for a decision rather than an action.
const DECISION_OPENINGS: &[&str] = &[
    "approve",
    "approval",
    "authorise",
    "authorize",
    "authorisation",
    "authorization",
    "call",
    "calls",
    "choice",
    "choose",
    "consent",
    "decide",
    "decision",
    "go",
    "go-ahead",
    "go/no-go",
    "ok",
    "okay",
    "permission",
    "pick",
    "ruling",
    "select",
    "sign-off",
    "whether",
];

/// Whether "Needs:" asks the operator to decide rather than to do something.
///
/// ⚠️ DONE ANSWERS NOTHING. Of the twelve operator actions workers had named on
/// the Keeper by 2026-10-21, nine were approvals or questions: "approve the
/// merge of PR #112", "a go to commit … and to deploy it", "the operator's
/// calls on (a) … (b) … (c)". Each sat in Needs you as a to-do with only Done,
/// and a Done press came back to one worker carrying no plan.
///
/// Deliberately narrow: the opening word, past articles and a possessive, or a
/// question mark. A miss records the action as before. A hit costs the worker
/// one call to `swarm_request_decision`.
#[must_use]
pub fn asks_the_operator_to_decide(needs: &str) -> bool {
    if needs.contains('?') {
        return true;
    }
    let lower = needs.to_lowercase();
    lower
        .split_whitespace()
        .find(|word| {
            !matches!(*word, "the" | "a" | "an" | "your")
                && !word.ends_with("'s")
                && !word.ends_with('\'')
        })
        .map(|word| word.trim_end_matches([',', ':', ';', '.']))
        .is_some_and(|word| DECISION_OPENINGS.contains(&word))
}

/// Why a wait in a note could not be recorded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskWaitError {
    MissingNeeds,
    NeedsTooLong,
    PartyTooLong,
    OutsideNeedsRecheck,
    OperatorHasNoRecheck,
    UnreadableTime(String),
    TimeOutOfRange,
    RecheckWithoutParty,
    QueenHasNoRecheck,
    NeedsTheOperator,
    PartyIsTheOperator,
    /// A wait on Queen's GO for a pull request of finished work (ADR 0224).
    GoIsAReview,
}

impl std::fmt::Display for TaskWaitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let problem = match self {
            Self::MissingNeeds => "\"Waiting on:\" needs a \"Needs:\" line saying what must happen.".to_owned(),
            Self::NeedsTooLong => format!("\"Needs:\" is longer than {MAX_WAIT_NEEDS_BYTES} bytes."),
            Self::PartyTooLong => format!("\"Waiting on:\" is longer than {MAX_WAIT_PARTY_BYTES} bytes."),
            Self::OutsideNeedsRecheck => "An outside wait needs a \"Recheck:\" time, so it comes back to be checked.".to_owned(),
            Self::OperatorHasNoRecheck => "An operator action has no \"Recheck:\". It waits until the operator presses Done.".to_owned(),
            Self::UnreadableTime(value) => format!("\"{value}\" is not a UTC time like 2026-10-20T13:00:00Z."),
            Self::TimeOutOfRange => "The time must be between one hour and 30 days ahead.".to_owned(),
            Self::RecheckWithoutParty => "\"Recheck:\" belongs with \"Waiting on:\" an outside party. For a date alone, use \"Blocked until:\".".to_owned(),
            Self::QueenHasNoRecheck => "Queen is on the board, so a wait on her has no \"Recheck:\". The task is in her queue, and her answer to you on it brings it back. Drop the Recheck line and keep \"Waiting on: Queen\" with \"Needs:\".".to_owned(),
            Self::NeedsTheOperator => "\"Needs:\" names the operator's move under someone else's name, so nobody would ask them. If they must do something, name them: \"Waiting on: operator\". If they must decide or approve, ask with swarm_request_decision on this task, or send the command as a command request. If Queen must get it from them, name her: \"Waiting on: Queen\".".to_owned(),
            Self::GoIsAReview => "Finished work waiting on Queen's GO for a pull request goes to Review, not Blocked (ADR 0224). Move it to Review with a handoff naming the pull request and its head, and a Check line if it needs watching once it ships. Her GO and the merge move it on. If the task has more to do than this pull request and nothing else can move, say what with \"Still to do: <the done-when lines not yet met>\" and block.".to_owned(),
            Self::PartyIsTheOperator => "\"Waiting on:\" names the operator as the one who acts or carries it, so the move is theirs, and as an outside party nobody would ask them: it would rest in Scheduled until its Recheck. Name them: \"Waiting on: operator\", with \"Needs:\" saying what they must do, such as getting someone's answer to you. It goes to Needs you, and comes back when they press Done. If they must decide or approve, ask with swarm_request_decision on this task.".to_owned(),
        };
        write!(formatter, "{problem}\n\n{TASK_WAIT_FORMAT}")
    }
}

impl std::error::Error for TaskWaitError {}

pub(crate) fn marker<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.lines()
        .find_map(|line| line.trim().strip_prefix(key))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn within_range(at: i64, now: i64) -> bool {
    let ahead = at.saturating_sub(now);
    (MIN_WAIT_SECONDS..=MAX_WAIT_SECONDS).contains(&ahead)
}

/// Whether a wait on Queen asks for her GO on a pull request (ADR 0224): it
/// names one ("PR", "pull request", "#12" or a /pull/ address) and asks her to
/// GO, merge, land or review it. A GO on a plan names no pull request, and a
/// choice about one asks for no GO, so both stay waits.
#[must_use]
pub fn asks_queen_for_a_pull_request_go(needs: &str) -> bool {
    let lower = needs.to_lowercase();
    let words: Vec<&str> = needs
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let names_one = words.iter().any(|word| matches!(*word, "PR" | "PRs"))
        || lower.contains("pull request")
        || lower.contains("/pull/")
        || needs
            .as_bytes()
            .windows(2)
            .any(|pair| pair[0] == b'#' && pair[1].is_ascii_digit());
    let lower_words: Vec<String> = lower
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    let asks_go = words.contains(&"GO")
        || lower.contains("merge")
        || lower.contains("go-ahead")
        || lower_words
            .iter()
            .any(|word| word.starts_with("review") || word == "land");
    names_one && asks_go
}

/// Reads the wait a Blocked note names, if it names one.
///
/// `Blocked until:` alone is the date hold that already existed. It is a typed
/// wait only inside the range; outside it, it keeps its old meaning, a hold
/// with no owner, rather than refusing notes that were accepted before.
///
/// # Errors
/// Refuses a note that starts to name a wait and gets it wrong, with the format.
pub fn parse_block_wait(note: &str, now: i64) -> Result<Option<TaskWait>, TaskWaitError> {
    let party = marker(note, "Waiting on:");
    let needs = marker(note, "Needs:");
    let recheck = marker(note, "Recheck:");
    let Some(party) = party else {
        if recheck.is_some() {
            return Err(TaskWaitError::RecheckWithoutParty);
        }
        return Ok(marker(note, "Blocked until:")
            .and_then(parse_rfc3339_seconds)
            .filter(|at| within_range(*at, now))
            .map(|at| TaskWait {
                kind: TaskWaitKind::Date,
                needs: needs.map_or_else(
                    || "Nothing can happen until this date.".to_owned(),
                    str::to_owned,
                ),
                party: None,
                resume_at: Some(at),
            }));
    };
    let needs = needs.ok_or(TaskWaitError::MissingNeeds)?;
    if needs.len() > MAX_WAIT_NEEDS_BYTES {
        return Err(TaskWaitError::NeedsTooLong);
    }
    if party.len() > MAX_WAIT_PARTY_BYTES {
        return Err(TaskWaitError::PartyTooLong);
    }
    if matches!(
        party.to_ascii_lowercase().as_str(),
        "operator" | "the operator"
    ) {
        if recheck.is_some() {
            return Err(TaskWaitError::OperatorHasNoRecheck);
        }
        return Ok(Some(TaskWait {
            kind: TaskWaitKind::OperatorAction,
            needs: needs.to_owned(),
            party: None,
            resume_at: None,
        }));
    }
    // ⚠️ QUEEN IS ON THE BOARD. Read as an outside party, a wait on her was
    // nobody's: thirteen tasks waiting on her answer sat in no queue, and each
    // Recheck sent one back to a worker who found nothing changed (ADR 0166).
    if party.eq_ignore_ascii_case("queen") {
        if recheck.is_some() {
            return Err(TaskWaitError::QueenHasNoRecheck);
        }
        // ⚠️ HALF THE WAITS ON QUEEN WERE A REVIEW. In the 30 days to
        // 2026-12-08, 546 of 1,088 asked for her GO on a pull request: finished
        // work, shown as Blocked for the minutes until she answered (ADR 0224).
        if asks_queen_for_a_pull_request_go(needs) && marker(note, "Still to do:").is_none() {
            return Err(TaskWaitError::GoIsAReview);
        }
        return Ok(Some(TaskWait {
            kind: TaskWaitKind::Queen,
            needs: needs.to_owned(),
            party: None,
            resume_at: None,
        }));
    }
    // Checked before "Needs:", whose refusal says to name the operator: this
    // one already did, under another party's name (ADR 0210).
    if party_is_the_operator(party) {
        return Err(TaskWaitError::PartyIsTheOperator);
    }
    if needs_the_operator_s_move(needs) {
        return Err(TaskWaitError::NeedsTheOperator);
    }
    let recheck = recheck.ok_or(TaskWaitError::OutsideNeedsRecheck)?;
    let at = parse_rfc3339_seconds(recheck)
        .ok_or_else(|| TaskWaitError::UnreadableTime(recheck.to_owned()))?;
    if !within_range(at, now) {
        return Err(TaskWaitError::TimeOutOfRange);
    }
    Ok(Some(TaskWait {
        kind: TaskWaitKind::Outside,
        needs: needs.to_owned(),
        party: Some(party.to_owned()),
        resume_at: Some(at),
    }))
}

/// Seconds since the epoch for an RFC3339 instant, without pulling in a clock
/// crate for one field.
///
/// Deliberately strict: it accepts what a worker is told to write and refuses
/// the rest, because a half-understood timestamp is worse than none. Only the
/// `Z` form, because an offset that is silently ignored would shift a deadline
/// by hours in whichever direction nobody checked.
#[must_use]
pub fn parse_rfc3339_seconds(value: &str) -> Option<i64> {
    let value = value.strip_suffix('Z')?;
    let (date, time) = value.split_once('T')?;
    let mut date = date.split('-');
    let (year, month, day) = (
        date.next()?.parse::<i64>().ok()?,
        date.next()?.parse::<i64>().ok()?,
        date.next()?.parse::<i64>().ok()?,
    );
    if date.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut time = time.split(':');
    let (hour, minute, second) = (
        time.next()?.parse::<i64>().ok()?,
        time.next()?.parse::<i64>().ok()?,
        time.next()?.split('.').next()?.parse::<i64>().ok()?,
    );
    if time.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from the civil calendar, Howard Hinnant's algorithm. Exact for every
    // date this will ever see and it needs no dependency.
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// RFC3339 with a `Z` for a unix time: the form `parse_rfc3339_seconds`
/// accepts, so a note Swarm writes can be read back exactly.
#[must_use]
pub fn format_rfc3339_seconds(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NextMoveOwner;

    #[test]
    fn a_formatted_time_reads_back_exactly() {
        for at in [0, NOW, NOW + 13 * 3_600 + 7, 951_782_400] {
            assert_eq!(parse_rfc3339_seconds(&format_rfc3339_seconds(at)), Some(at));
        }
    }

    // 2026-10-18T00:00:00Z.
    const NOW: i64 = 1_792_281_600;

    #[test]
    fn the_operator_owes_an_action() {
        let wait = parse_block_wait(
            "Phase E needs the portal.\nWaiting on: operator\nNeeds: Sign in to the Entra portal and approve M2",
            NOW,
        )
        .unwrap()
        .unwrap();
        assert_eq!(wait.kind, TaskWaitKind::OperatorAction);
        assert_eq!(wait.needs, "Sign in to the Entra portal and approve M2");
        assert_eq!((wait.party, wait.resume_at), (None, None));
    }

    #[test]
    fn an_outside_party_comes_back_to_be_rechecked() {
        let wait = parse_block_wait(
            "Waiting on: Spectrum\nNeeds: X4 back to Available\nRecheck: 2026-10-20T13:00:00Z",
            NOW,
        )
        .unwrap()
        .unwrap();
        assert_eq!(wait.kind, TaskWaitKind::Outside);
        assert_eq!(wait.party.as_deref(), Some("Spectrum"));
        assert_eq!(
            wait.resume_at,
            parse_rfc3339_seconds("2026-10-20T13:00:00Z")
        );
    }

    #[test]
    fn a_date_alone_is_a_date_wait_inside_the_range_and_the_old_hold_outside_it() {
        let wait = parse_block_wait("Blocked until: 2026-11-16T14:00:00Z", NOW)
            .unwrap()
            .unwrap();
        assert_eq!(wait.kind, TaskWaitKind::Date);
        assert_eq!(
            parse_block_wait("Blocked until: 2027-03-01T00:00:00Z", NOW).unwrap(),
            None,
            "beyond 30 days it keeps its old meaning rather than refusing"
        );
        assert_eq!(
            parse_block_wait("Waiting for the vendor.", NOW).unwrap(),
            None
        );
    }

    /// Every operator action workers had named on the Keeper by 2026-10-21,
    /// cut short, sorted by what the operator actually owed.
    #[test]
    fn a_need_that_asks_for_a_decision_is_told_apart_from_an_action() {
        for decision in [
            "choose how I get read-only Exchange access (decision 01a154f1-9aa3)",
            "the operator/editors' ruling on the 1,826 old unpublished products",
            "approve the merge of rcg-member-services PR #112 (feat/preview-mode)",
            "the operator's calls on (a) whether the 7 jobs get a new full",
            "choose whether a duplicated product starts Hidden (no groups)",
            "a go to commit branch fix/hunt-activity-dedupe and to deploy it",
            "decide whether I may deploy main 6617a891 to the STAGING slot",
            "Which account should I use?",
        ] {
            assert!(asks_the_operator_to_decide(decision), "{decision}");
        }
        for action in [
            "tell the RCG Networks worker in its terminal when you are ready to sign in",
            "recover the Backup-Veeam VM, paused since 17:26:50Z",
            "arrange Jaco's (jviljoen) agreement and timing, with him at his PC",
            "Sign in to the Entra portal and approve M2",
            "Jaco's PC on the VPN for an hour",
        ] {
            assert!(!asks_the_operator_to_decide(action), "{action}");
        }
    }

    #[test]
    fn a_wait_named_wrongly_is_refused_with_the_format() {
        for (note, error) in [
            ("Waiting on: Spectrum", TaskWaitError::MissingNeeds),
            (
                "Waiting on: Spectrum\nNeeds: X4 back",
                TaskWaitError::OutsideNeedsRecheck,
            ),
            (
                "Waiting on: operator\nNeeds: approve\nRecheck: 2026-10-20T13:00:00Z",
                TaskWaitError::OperatorHasNoRecheck,
            ),
            (
                "Waiting on: Spectrum\nNeeds: X4 back\nRecheck: Tuesday",
                TaskWaitError::UnreadableTime("Tuesday".into()),
            ),
            (
                "Waiting on: Spectrum\nNeeds: X4 back\nRecheck: 2026-10-18T00:30:00Z",
                TaskWaitError::TimeOutOfRange,
            ),
            (
                "Recheck: 2026-10-20T13:00:00Z",
                TaskWaitError::RecheckWithoutParty,
            ),
        ] {
            let refused = parse_block_wait(note, NOW).unwrap_err();
            assert_eq!(refused, error, "{note}");
            assert!(refused.to_string().contains("Waiting on: operator"));
        }
    }

    /// Queen is on the board. "Waiting on: Queen" was read as an outside
    /// party, whose uncleared wait is nobody's, so thirteen tasks waiting on
    /// her answer sat in no queue at all: not hers, not the operator's
    /// (ADR 0166). Named alone, she is the party, and the move is hers.
    #[test]
    fn waiting_on_queen_is_her_move() {
        use crate::TaskState;
        for party in ["Queen", "queen", "QUEEN"] {
            let wait = parse_block_wait(
                &format!(
                    "Draft PR #12 is ready.\nWaiting on: {party}\nNeeds: her GO on the exact head"
                ),
                NOW,
            )
            .unwrap_or_else(|error| panic!("{party}: {error}"))
            .expect("a wait is named");
            assert_eq!(wait.kind.as_str(), "queen", "{party}");
            assert_eq!(wait.needs, "her GO on the exact head");
            assert_eq!((wait.party.as_deref(), wait.resume_at), (None, None));
            let waiting = TaskWaitView {
                kind: wait.kind,
                needs: wait.needs,
                party: None,
                resume_at: None,
                done_at: None,
                cleared: false,
                entered_from_draft: false,
            };
            assert!(!waiting.cleared_at(NOW + MAX_WAIT_SECONDS));
            // Hers whatever the earlier rules left, an unfinished
            // prerequisite included: her answer is owed either way.
            for base in [NextMoveOwner::Queen, NextMoveOwner::Blocked] {
                assert_eq!(
                    base.after_wait(TaskState::Blocked, Some(&waiting), true, &[]),
                    NextMoveOwner::Queen
                );
            }
            let answered = TaskWaitView {
                done_at: Some(NOW),
                cleared: true,
                ..waiting
            };
            assert!(answered.cleared_at(NOW));
            assert_eq!(
                NextMoveOwner::Queen.after_wait(TaskState::Blocked, Some(&answered), true, &[]),
                NextMoveOwner::Worker,
                "her answer brings it back to its worker"
            );
        }
    }

    /// ANSWERED IS NOT CLEARED. Queen answered a task whose prerequisite was
    /// still Active, so its wait never cleared, and read by its kind it stayed
    /// hers: a review run every couple of minutes, each checking the same
    /// condition. The prerequisite holds it now, its lane follows the
    /// prerequisite, and an operator's Done has the same gap.
    #[test]
    fn an_answered_wait_that_a_prerequisite_holds_waits_on_it() {
        use crate::{TaskPrerequisite, TaskState};
        let blocked = TaskState::Blocked;
        let active = crate::TaskId::new();
        let dated = crate::TaskId::new();
        let open = TaskPrerequisite {
            task_id: crate::TaskId::new(),
            prerequisite_id: active,
            title: "Platform piece".to_owned(),
            state: TaskState::Active,
            assigned_worker_id: None,
            removed: false,
            reason: "Required".to_owned(),
            created_at: 1,
        };
        let board = [
            (active, lane_step(TaskState::Active, None, None, &[])),
            (
                dated,
                lane_step(blocked, Some(TaskWaitKind::Date), Some(NOW + 10), &[]),
            ),
        ];
        for (kind, unanswered_owner) in [
            (TaskWaitKind::Queen, NextMoveOwner::Queen),
            (TaskWaitKind::OperatorAction, NextMoveOwner::Operator),
        ] {
            let unanswered = TaskWaitView {
                resume_at: None,
                ..view(kind, false)
            };
            let answered = TaskWaitView {
                done_at: Some(NOW),
                ..unanswered.clone()
            };
            for base in [NextMoveOwner::Queen, NextMoveOwner::Blocked] {
                let prerequisites = std::slice::from_ref(&open);
                assert_eq!(
                    base.after_wait(blocked, Some(&answered), true, prerequisites),
                    NextMoveOwner::Blocked,
                    "answered {kind:?} from {base:?} waits on its prerequisite"
                );
                assert_eq!(
                    base.after_wait(blocked, Some(&unanswered), true, prerequisites),
                    unanswered_owner,
                    "unanswered {kind:?} from {base:?} is still owed"
                );
            }
            assert_eq!(
                NextMoveOwner::Operator.after_wait(blocked, Some(&answered), true, &[]),
                NextMoveOwner::Operator,
                "a pending decision is still the next move"
            );

            let step = |waits_on: &[crate::TaskId], wait: &TaskWaitView| LaneStep {
                wait: Some(wait.clone()),
                ..lane_step(blocked, Some(kind), None, waits_on)
            };
            let blocked_by_dated = Some(LaneReading {
                lane: BlockedLane::Blocked,
                through: Some(LaneThrough {
                    task_id: dated,
                    title: "Some(Date)".into(),
                    returns_at: Some(NOW + 10),
                    moved_by: Some(shared_mover()),
                }),
            });
            assert_eq!(
                read_with(&step(&[dated], &answered), &board),
                blocked_by_dated,
                "answered {kind:?}: Blocked, naming the task it waits on"
            );
            assert_eq!(
                read_with(&step(&[active], &answered), &board).map(|reading| reading.lane),
                Some(BlockedLane::Blocked),
                "answered {kind:?} behind work someone is moving"
            );
            // Unanswered, it waits on a task and a person: Blocked, naming the
            // task, while the next move stays its answerer's (ADR 0240).
            assert_eq!(
                read_with(&step(&[dated], &unanswered), &board),
                blocked_by_dated,
                "unanswered {kind:?} behind a task"
            );
            assert_eq!(
                read_with(&step(&[], &unanswered), &board).map(|reading| reading.lane),
                Some(BlockedLane::WaitingOnOthers),
                "unanswered {kind:?} alone waits on its answerer"
            );
        }
    }

    /// The form older briefs taught for Queen carried a Recheck, and that
    /// timer is the loop: the task came back, nothing had changed, and it was
    /// blocked again. Her answer brings the task back, so the line is refused
    /// with the form that works.
    #[test]
    fn a_wait_on_queen_has_no_recheck() {
        let refused = parse_block_wait(
            "Waiting on: Queen\nNeeds: her GO on the exact head\nRecheck: 2026-10-20T13:00:00Z",
            NOW,
        )
        .expect_err("older briefs' form for Queen left the task to nobody");
        assert_eq!(refused, TaskWaitError::QueenHasNoRecheck);
        let said = refused.to_string();
        assert!(said.contains("Queen is on the board"), "{said}");
        assert!(said.contains("Waiting on: Queen"), "{said}");
    }

    /// A GO on a pull request of finished work is a review, not a wait
    /// (ADR 0224). Shapes from waits workers wrote on the Keeper, numbers and
    /// heads changed. A GO on a plan, a choice about a pull request, and work
    /// with more still to do stay waits on Queen.
    #[test]
    fn queen_s_go_on_a_pull_request_is_a_review_not_a_wait() {
        for needs in [
            "your GO, or changes, for draft PR #41 at exact head 5efae364",
            "a GO to mark the platform PR #11 ready and merge it at head bd7e9516",
            "a fresh GO (or changes) on #13 at EXACT head c7f9bc62",
            "her read of https://example.org/acme/app/pull/7 and a go-ahead to land it",
            "review of draft pull request 259 at exactly 28cd8b8d",
        ] {
            let note = format!("Waiting on: Queen\nNeeds: {needs}");
            assert!(asks_queen_for_a_pull_request_go(needs), "{needs}");
            let refused = parse_block_wait(&note, NOW).expect_err(needs);
            assert_eq!(refused, TaskWaitError::GoIsAReview, "{needs}");
            assert!(refused.to_string().contains("goes to Review"), "{needs}");
            let still = format!("{note}\nStill to do: step 4, the export page");
            assert_eq!(
                parse_block_wait(&still, NOW).unwrap().map(|wait| wait.kind),
                Some(TaskWaitKind::Queen),
                "{needs}"
            );
        }
        for needs in [
            "a GO on the B6 slices in her message (slice 1 the page, slice 2 the moves)",
            "GO on the Stage 3 plan, or changes to it",
            "her choice for #122 (override or dismissal)",
            "her answer on how the export closes",
        ] {
            assert!(!asks_queen_for_a_pull_request_go(needs), "{needs}");
            let note = format!("Waiting on: Queen\nNeeds: {needs}");
            assert_eq!(
                parse_block_wait(&note, NOW).unwrap().map(|wait| wait.kind),
                Some(TaskWaitKind::Queen),
                "{needs}"
            );
        }
    }

    /// The other half of the same evening: nine of those waits needed "the
    /// operator's combined release" under Queen's name, and nobody asked the
    /// operator. Under an outside party, a need that is the operator's is
    /// refused: they are named as the party, or asked. A need that only
    /// mentions the operator is left alone.
    #[test]
    fn an_outside_party_the_operator_carries_or_leads_is_refused() {
        // Shapes from the parties workers wrote on the Keeper, names changed.
        for party in [
            "A tester, through the operator",
            "a reviewer via the operator",
            "the board's answer, relayed by the operator",
            "operator: complete the device-code sign-in",
            "operator (reader B for the flip test), then Queen's release order.",
            "Operator sends the check-in email, then relays the replies",
            "the operator's next reload, then a week of log lines",
            "the operator\u{2019}s worker engine update",
            "The Operator bringing the window to the front.",
        ] {
            let refused = parse_block_wait(
                &format!("Waiting on: {party}\nNeeds: an answer\nRecheck: 2026-10-20T13:00:00Z"),
                NOW,
            )
            .expect_err(party);
            assert_eq!(refused, TaskWaitError::PartyIsTheOperator, "{party}");
            assert!(
                refused.to_string().contains("Waiting on: operator"),
                "{refused}"
            );
        }
        for party in [
            "the 2027 window (operator estimate 2027-07-01)",
            "support tech, via the operator's ticket to support",
            "a speaker, found by the operator",
            "operators of the partner site",
            "Queen's read of the design, then the operator's re-confirmation",
        ] {
            let wait = parse_block_wait(
                &format!("Waiting on: {party}\nNeeds: an answer\nRecheck: 2026-10-20T13:00:00Z"),
                NOW,
            )
            .unwrap()
            .unwrap();
            assert_eq!(wait.kind, TaskWaitKind::Outside, "{party}");
        }
        // Naming them is still the way to do it.
        let named = parse_block_wait(
            "Waiting on: operator\nNeeds: get the tester's answer to me",
            NOW,
        )
        .unwrap()
        .unwrap();
        assert_eq!(named.kind, TaskWaitKind::OperatorAction);
    }

    #[test]
    fn a_blocked_task_s_lane_is_read_from_what_it_waits_on() {
        let wait = |kind| TaskWaitView {
            kind,
            needs: "x".into(),
            party: None,
            resume_at: None,
            done_at: None,
            cleared: false,
            entered_from_draft: false,
        };
        let blocked = crate::TaskState::Blocked;
        // Blocked is only a wait on another task; every person is Waiting on
        // (ADR 0240).
        for (kind, lane) in [
            (TaskWaitKind::Task, BlockedLane::Blocked),
            (TaskWaitKind::Decision, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::OperatorAction, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Queen, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Outside, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Date, BlockedLane::Scheduled),
        ] {
            assert_eq!(
                BlockedLane::of(blocked, Some(&wait(kind)), None, false),
                Some(lane),
                "{kind:?}"
            );
            // The typed wait decides, not a date left beside it.
            assert_eq!(
                BlockedLane::of(blocked, Some(&wait(kind)), Some(NOW), false),
                Some(lane),
                "{kind:?}"
            );
        }
        assert_eq!(
            BlockedLane::of(blocked, None, None, false),
            Some(BlockedLane::Blocked)
        );
        assert_eq!(
            BlockedLane::of(blocked, None, Some(NOW), false),
            Some(BlockedLane::Scheduled),
            "a date hold with no typed wait"
        );
        // A Check task waiting for its deployment has no date yet: it is
        // Blocked by the task it checks. One waiting for its time has the
        // date wait its deployment wrote (ADR 0222, ADR 0240).
        assert_eq!(
            BlockedLane::of(blocked, None, None, true),
            Some(BlockedLane::Blocked),
            "a check waiting for its deployment"
        );
        assert_eq!(
            BlockedLane::of(blocked, Some(&wait(TaskWaitKind::Date)), Some(NOW), true),
            Some(BlockedLane::Scheduled),
            "a check waiting for its time"
        );
        // A wait on someone set on top of a check says who must act.
        for (kind, lane) in [
            (TaskWaitKind::OperatorAction, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Queen, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Decision, BlockedLane::WaitingOnOthers),
            (TaskWaitKind::Outside, BlockedLane::WaitingOnOthers),
        ] {
            assert_eq!(
                BlockedLane::of(blocked, Some(&wait(kind)), None, true),
                Some(lane),
                "a check re-blocked on {kind:?}"
            );
        }
        assert_eq!(
            BlockedLane::of(
                crate::TaskState::Ready,
                Some(&wait(TaskWaitKind::Date)),
                Some(NOW),
                true
            ),
            None
        );
    }

    fn lane_step(
        state: crate::TaskState,
        kind: Option<TaskWaitKind>,
        resume_at: Option<i64>,
        waits_on: &[crate::TaskId],
    ) -> LaneStep {
        LaneStep {
            state,
            title: format!("{kind:?}"),
            wait: kind.map(|kind| TaskWaitView {
                kind,
                needs: "x".into(),
                party: None,
                resume_at,
                done_at: None,
                cleared: false,
                entered_from_draft: false,
            }),
            blocked_until: None,
            waits_on: waits_on.to_vec(),
            check_holds: false,
            checks: None,
            next_move_owner: NextMoveOwner::Worker,
            assigned_worker_id: None,
            workspace: "/work".into(),
        }
    }

    /// Who `lane_step`'s tasks name as their mover: shared work in /work.
    fn shared_mover() -> WaitMover {
        WaitMover {
            owner: NextMoveOwner::Worker,
            worker_id: None,
            workspace: "/work".into(),
        }
    }

    /// ADR 0248: a Review or a Draft behind a prerequisite names it and the
    /// one who moves it, read from that task's own row. Queen once that row
    /// says so: the limit is the waited-on task's own.
    #[test]
    fn work_behind_a_task_names_who_moves_that_task() {
        use crate::TaskState::{Active, Blocked, Draft, Ready, Review};
        let upstream = crate::TaskId::new();
        let platform = crate::WorkerId::new();
        let shared = lane_step(Ready, None, None, &[]);
        for state in [Review, Draft] {
            let behind = LaneThrough::behind(&lane_step(state, None, None, &[upstream]), |id| {
                (id == upstream).then(|| shared.clone())
            })
            .expect("names what it waits on");
            assert_eq!(behind.task_id, upstream);
            assert_eq!(
                behind.moved_by,
                Some(shared_mover()),
                "{state:?}: the shared queue"
            );
        }
        let held = LaneStep {
            next_move_owner: NextMoveOwner::Queen,
            ..shared.clone()
        };
        assert_eq!(
            LaneThrough::behind(&lane_step(Review, None, None, &[upstream]), |_| Some(
                held.clone()
            ))
            .and_then(|through| through.moved_by)
            .map(|mover| mover.owner),
            Some(NextMoveOwner::Queen),
            "past its own limit, that task is Queen's, and so is the wait"
        );
        let taken = LaneStep {
            assigned_worker_id: Some(platform),
            ..lane_step(Active, None, None, &[])
        };
        assert_eq!(
            LaneThrough::behind(&lane_step(Review, None, None, &[upstream]), |_| Some(
                taken.clone()
            ))
            .and_then(|through| through.moved_by)
            .and_then(|mover| mover.worker_id),
            Some(platform),
            "work someone holds names them"
        );
        assert_eq!(
            LaneThrough::behind(&lane_step(Review, None, None, &[]), |_| Some(
                shared.clone()
            )),
            None,
            "nothing to wait on"
        );
        for state in [Active, Ready, Blocked] {
            assert_eq!(
                LaneThrough::behind(&lane_step(state, None, None, &[upstream]), |_| Some(
                    shared.clone()
                )),
                None,
                "{state:?} is read with its lane, or holds no wait"
            );
        }
        assert_eq!(
            LaneThrough::behind(&lane_step(Review, None, None, &[upstream]), |_| None),
            None,
            "a task it cannot find names nothing"
        );
    }

    fn read_with(step: &LaneStep, board: &[(crate::TaskId, LaneStep)]) -> Option<LaneReading> {
        BlockedLane::read(step, |id| {
            board
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, step)| step.clone())
        })
    }

    #[test]
    fn a_wait_on_a_task_is_blocked_wherever_that_task_waits() {
        use crate::TaskState::{Active, Blocked, Ready, Review};
        let dated = crate::TaskId::new();
        let outside = crate::TaskId::new();
        let on_queen = crate::TaskId::new();
        let moving = crate::TaskId::new();
        let board = [
            (
                dated,
                lane_step(Blocked, Some(TaskWaitKind::Date), Some(NOW + 10), &[]),
            ),
            (
                outside,
                lane_step(Blocked, Some(TaskWaitKind::Outside), Some(NOW + 30), &[]),
            ),
            (
                on_queen,
                lane_step(Blocked, Some(TaskWaitKind::Queen), None, &[]),
            ),
            (moving, lane_step(Active, None, None, &[])),
        ];

        // The case that started it: the task it waits on only waits on a
        // date, which used to file this one under Scheduled.
        let on_dated = lane_step(Blocked, Some(TaskWaitKind::Task), None, &[dated]);
        assert_eq!(
            read_with(&on_dated, &board),
            Some(LaneReading {
                lane: BlockedLane::Blocked,
                through: Some(LaneThrough {
                    task_id: dated,
                    title: "Some(Date)".into(),
                    returns_at: Some(NOW + 10),
                    moved_by: Some(shared_mover()),
                }),
            }),
            "Blocked, naming the task and its own date"
        );
        for upstream in [outside, on_queen] {
            assert_eq!(
                read_with(
                    &lane_step(Blocked, Some(TaskWaitKind::Task), None, &[upstream]),
                    &board
                )
                .unwrap()
                .lane,
                BlockedLane::Blocked,
                "whoever that task waits on"
            );
        }
        // A task that is moving has no date to name.
        let on_moving = lane_step(Blocked, Some(TaskWaitKind::Task), None, &[moving]);
        assert_eq!(
            read_with(&on_moving, &board)
                .unwrap()
                .through
                .unwrap()
                .returns_at,
            None
        );
        // Its own wait does not take it out of Blocked while a task holds it:
        // a person, a date, or an answer already given (ADR 0240).
        for kind in [
            Some(TaskWaitKind::Outside),
            Some(TaskWaitKind::Date),
            Some(TaskWaitKind::Queen),
            Some(TaskWaitKind::Decision),
            None,
        ] {
            let step = lane_step(Blocked, kind, Some(NOW + 99), &[dated]);
            assert_eq!(
                read_with(&step, &board).unwrap().lane,
                BlockedLane::Blocked,
                "{kind:?} behind a task"
            );
        }
        // With nothing left to finish, its own wait decides again.
        let answered = lane_step(Blocked, Some(TaskWaitKind::Outside), Some(NOW), &[]);
        assert_eq!(
            read_with(&answered, &board),
            Some(LaneReading {
                lane: BlockedLane::WaitingOnOthers,
                through: None
            })
        );
        for state in [Ready, Active, Review] {
            assert_eq!(
                read_with(&lane_step(state, None, None, &[dated]), &board),
                None
            );
        }
    }

    #[test]
    fn a_lost_or_finished_prerequisite_still_reads_as_blocked() {
        use crate::TaskState::Blocked;
        let lost = lane_step(
            Blocked,
            Some(TaskWaitKind::Task),
            None,
            &[crate::TaskId::new()],
        );
        assert_eq!(
            read_with(&lost, &[]),
            Some(LaneReading {
                lane: BlockedLane::Blocked,
                through: None
            }),
            "still waited on, though the row cannot name it"
        );
        let stale = lane_step(Blocked, Some(TaskWaitKind::Task), None, &[]);
        assert_eq!(
            read_with(&stale, &[]).unwrap().lane,
            BlockedLane::Blocked,
            "every prerequisite finished: the next pass moves it on"
        );
        // A Check waiting for its deployment is Blocked by the task it
        // checks; once the deployment writes its date wait it is Scheduled.
        let original = crate::TaskId::new();
        let checked = [(
            original,
            lane_step(crate::TaskState::AwaitingRelease, None, None, &[]),
        )];
        let check = LaneStep {
            check_holds: true,
            checks: Some(original),
            ..lane_step(Blocked, None, None, &[])
        };
        assert_eq!(
            read_with(&check, &checked),
            Some(LaneReading {
                lane: BlockedLane::Blocked,
                through: Some(LaneThrough {
                    task_id: original,
                    title: "None".into(),
                    returns_at: None,
                    moved_by: Some(shared_mover()),
                }),
            }),
            "named, with no date of its own while it is not blocked"
        );
        let deployed = LaneStep {
            check_holds: true,
            checks: Some(original),
            ..lane_step(Blocked, Some(TaskWaitKind::Date), Some(NOW), &[])
        };
        assert_eq!(
            read_with(&deployed, &checked),
            Some(LaneReading {
                lane: BlockedLane::Scheduled,
                through: None
            })
        );
        // Two tasks that wait on each other are both Blocked, and reading
        // one looks at the other once, not round the loop.
        let first = crate::TaskId::new();
        let second = crate::TaskId::new();
        let looped = [
            (
                first,
                lane_step(Blocked, Some(TaskWaitKind::Task), None, &[second]),
            ),
            (
                second,
                lane_step(Blocked, Some(TaskWaitKind::Task), None, &[first]),
            ),
        ];
        let mut reads = 0;
        let reading = BlockedLane::read(&looped[0].1, |id| {
            reads += 1;
            looped
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, step)| step.clone())
        });
        assert_eq!(reading.unwrap().lane, BlockedLane::Blocked);
        assert_eq!(reads, 1);
    }

    /// The most prerequisites a task may have cost one look: the row names
    /// the first, and the rest are on the task.
    #[test]
    fn a_reading_looks_up_only_the_task_it_names() {
        use crate::TaskState::Blocked;
        let prerequisites = (0..crate::MAX_TASK_PREREQUISITES)
            .map(|_| crate::TaskId::new())
            .collect::<Vec<_>>();
        let mut asked = Vec::new();
        let reading = BlockedLane::read(
            &lane_step(Blocked, Some(TaskWaitKind::Task), None, &prerequisites),
            |id| {
                asked.push(id);
                Some(lane_step(Blocked, Some(TaskWaitKind::Date), Some(NOW), &[]))
            },
        )
        .unwrap();
        assert_eq!(asked, [prerequisites[0]]);
        assert_eq!(reading.through.unwrap().task_id, prerequisites[0]);
    }

    #[test]
    fn an_outside_wait_that_needs_the_operator_s_move_is_refused() {
        for needs in [
            "the operator's combined --with-migration release",
            "the sweep's parent; the Operator’s word on the panel's IP",
        ] {
            let refused = parse_block_wait(
                &format!("Waiting on: Platform 1\nNeeds: {needs}\nRecheck: 2026-10-20T13:00:00Z"),
                NOW,
            )
            .expect_err(needs);
            assert_eq!(refused, TaskWaitError::NeedsTheOperator, "{needs}");
            let said = refused.to_string();
            assert!(said.contains("Waiting on: operator"), "{said}");
            assert!(said.contains("swarm_request_decision"), "{said}");
        }
        for needs in [
            "nothing from the operator. Unity read done (seq 31273).",
            "read the audit log daily; S1 to the operator if none new",
        ] {
            let wait = parse_block_wait(
                &format!(
                    "Waiting on: iDRAC collector\nNeeds: {needs}\nRecheck: 2026-10-20T13:00:00Z"
                ),
                NOW,
            )
            .unwrap()
            .unwrap();
            assert_eq!(wait.kind, TaskWaitKind::Outside, "{needs}");
        }
    }

    fn view(kind: TaskWaitKind, cleared: bool) -> TaskWaitView {
        TaskWaitView {
            kind,
            needs: "approve".into(),
            party: None,
            resume_at: Some(NOW + 3_600),
            done_at: None,
            cleared,
            entered_from_draft: false,
        }
    }

    /// Only a former draft's wait says so. Every other wait serializes as it
    /// did before the flag existed, so review evidence hashed from it does not
    /// change, and a snapshot without it reads as not (ADR 0152).
    #[test]
    fn only_a_former_draft_s_wait_carries_the_flag() {
        let ordinary = serde_json::to_value(view(TaskWaitKind::Task, false)).unwrap();
        assert!(ordinary.get("entered_from_draft").is_none(), "{ordinary}");
        let former_draft = TaskWaitView {
            entered_from_draft: true,
            ..view(TaskWaitKind::Task, false)
        };
        let written = serde_json::to_value(&former_draft).unwrap();
        assert_eq!(written["entered_from_draft"], true);
        assert_eq!(
            serde_json::from_value::<TaskWaitView>(written).unwrap(),
            former_draft
        );
        assert_eq!(
            serde_json::from_value::<TaskWaitView>(ordinary).unwrap(),
            view(TaskWaitKind::Task, false)
        );
    }

    #[test]
    fn a_wait_clears_on_done_or_on_its_time() {
        let mut operator = view(TaskWaitKind::OperatorAction, false);
        operator.resume_at = None;
        assert!(!operator.cleared_at(NOW));
        operator.done_at = Some(NOW);
        assert!(operator.cleared_at(NOW));
        let outside = view(TaskWaitKind::Outside, false);
        assert!(!outside.cleared_at(NOW + 3_599));
        assert!(outside.cleared_at(NOW + 3_600));
    }

    #[test]
    fn a_typed_wait_names_its_owner_and_never_leaves_it_to_queen() {
        use crate::TaskState;
        let blocked = TaskState::Blocked;
        // What the earlier rules leave a gate-less block: Queen's to judge.
        let base = NextMoveOwner::Queen;
        assert_eq!(
            base.after_wait(
                blocked,
                Some(&view(TaskWaitKind::OperatorAction, false)),
                true,
                &[]
            ),
            NextMoveOwner::Operator
        );
        for kind in [TaskWaitKind::Outside, TaskWaitKind::Date] {
            assert_eq!(
                base.after_wait(blocked, Some(&view(kind, false)), true, &[]),
                NextMoveOwner::Blocked
            );
            assert_eq!(
                base.after_wait(blocked, Some(&view(kind, true)), true, &[]),
                NextMoveOwner::Worker
            );
            assert_eq!(
                base.after_wait(blocked, Some(&view(kind, true)), false, &[]),
                NextMoveOwner::Queen
            );
        }
        assert_eq!(
            base.after_wait(blocked, None, true, &[]),
            NextMoveOwner::Queen,
            "untyped stays Queen's"
        );
        // A block entered from Draft goes back to Queen when it clears, even
        // with a worker assigned, and waits like any other until then
        // (ADR 0152).
        for kind in [TaskWaitKind::Task, TaskWaitKind::Decision] {
            let from_draft = |cleared| TaskWaitView {
                entered_from_draft: true,
                ..view(kind, cleared)
            };
            assert_eq!(
                base.after_wait(blocked, Some(&from_draft(true)), true, &[]),
                NextMoveOwner::Queen
            );
            assert_eq!(
                NextMoveOwner::Blocked.after_wait(blocked, Some(&from_draft(false)), true, &[]),
                NextMoveOwner::Blocked
            );
            assert_eq!(
                base.after_wait(blocked, Some(&view(kind, true)), true, &[]),
                NextMoveOwner::Worker
            );
        }
        assert_eq!(
            NextMoveOwner::Operator.after_wait(
                blocked,
                Some(&view(TaskWaitKind::Outside, false)),
                true,
                &[]
            ),
            NextMoveOwner::Operator,
            "a pending decision is still the next move"
        );
    }
}
