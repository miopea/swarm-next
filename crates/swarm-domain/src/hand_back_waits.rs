//! What a hand-back waits on (ADR 0248).
//!
//! Queen hands reviewed work back to its worker with a request. When the
//! request says the worker must wait for another task, that wait has to be a
//! link, or the board names the worker as the one who moves while the
//! worker cannot. So a hand-back names the tasks it waits on, and Swarm links
//! them; a task its request names without saying either way is refused.

use crate::TaskId;

/// The most tasks one hand-back waits on.
pub const MAX_HAND_BACK_WAITS: usize = 8;
/// The most tasks one hand-back says it only mentions.
pub const MAX_HAND_BACK_MENTIONS: usize = 16;
/// How many task ids one request is read for. A request is at most 4,000
/// characters, so this bounds the lookups, not what Queen may write.
pub const MAX_HAND_BACK_REFERENCES: usize = 40;
/// The reason on each link a hand-back makes.
pub const HAND_BACK_LINK_REASON: &str = "Queen handed this review back waiting on it (ADR 0248).";

/// What one hand-back says about the tasks around it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HandBackWaits {
    waits_on: Vec<TaskId>,
    not_waiting_on: Vec<TaskId>,
}

impl HandBackWaits {
    /// # Errors
    /// Refuses more than the bounds allow, or a task in both lists.
    pub fn new(
        waits_on: Vec<TaskId>,
        not_waiting_on: Vec<TaskId>,
    ) -> Result<Self, HandBackWaitError> {
        let waits_on = distinct(waits_on);
        let not_waiting_on = distinct(not_waiting_on);
        if waits_on.len() > MAX_HAND_BACK_WAITS {
            return Err(HandBackWaitError::TooManyWaits);
        }
        if not_waiting_on.len() > MAX_HAND_BACK_MENTIONS {
            return Err(HandBackWaitError::TooManyMentions);
        }
        if let Some(both) = waits_on.iter().find(|id| not_waiting_on.contains(id)) {
            return Err(HandBackWaitError::ListedTwice(*both));
        }
        Ok(Self {
            waits_on,
            not_waiting_on,
        })
    }

    /// The tasks the worker waits on, each linked as a prerequisite.
    #[must_use]
    pub fn waits_on(&self) -> &[TaskId] {
        &self.waits_on
    }

    /// Whether the request may name `task` without a link: Queen said it
    /// waits on it, or that it only mentions it.
    #[must_use]
    pub fn accounts_for(&self, task: TaskId) -> bool {
        self.waits_on.contains(&task) || self.not_waiting_on.contains(&task)
    }
}

fn distinct(ids: Vec<TaskId>) -> Vec<TaskId> {
    let mut seen = Vec::with_capacity(ids.len());
    for id in ids {
        if !seen.contains(&id) {
            seen.push(id);
        }
    }
    seen
}

/// A task a refused hand-back named, as it was written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NamedTask {
    pub written: String,
    pub id: TaskId,
    pub title: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HandBackWaitError {
    TooManyWaits,
    TooManyMentions,
    ListedTwice(TaskId),
    /// The request names tasks that can still finish, and says neither that
    /// the worker waits on them nor that it does not.
    NamedWithoutLink(Vec<NamedTask>),
    /// A short id that starts more than one task's id.
    Ambiguous(String),
}

impl std::fmt::Display for HandBackWaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyWaits => write!(
                f,
                "A hand-back waits on at most {MAX_HAND_BACK_WAITS} tasks. Nothing was handed back."
            ),
            Self::TooManyMentions => write!(
                f,
                "A hand-back lists at most {MAX_HAND_BACK_MENTIONS} tasks in not_waiting_on. Nothing was handed back."
            ),
            Self::ListedTwice(id) => write!(
                f,
                "{id} is in both waits_on and not_waiting_on. The worker waits on a task or it does not. Nothing was handed back."
            ),
            Self::NamedWithoutLink(named) => {
                f.write_str("This hand-back names ")?;
                for (index, task) in named.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{} “{}” ({})", task.written, task.title, task.id)?;
                }
                f.write_str(
                    ", which can still finish and is not linked to this task. If the worker \
                     waits on it, pass its full id in waits_on: Swarm links it, and the review \
                     waits for it instead of reading as the worker's move. If the request only \
                     mentions it, pass its full id in not_waiting_on. Nothing was handed back.",
                )
            }
            Self::Ambiguous(written) => write!(
                f,
                "This hand-back writes {written}, which starts more than one task's id. Write \
                 the full id, and pass it in waits_on or not_waiting_on. Nothing was handed back."
            ),
        }
    }
}

impl std::error::Error for HandBackWaitError {}

/// The task ids a request writes: whole, or cut short the way the board
/// writes them, at least eight characters, a dash and four more
/// (`0d00d1e5-0042`). Distinct, lower case, in the order written, at most
/// [`MAX_HAND_BACK_REFERENCES`].
///
/// An eight-character token alone is left out: commit SHAs are written that
/// way, and the two cannot be told apart.
#[must_use]
pub fn task_references(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for token in text.split(|character: char| !(character.is_ascii_hexdigit() || character == '-'))
    {
        let token = token.trim_matches('-').to_ascii_lowercase();
        if (13..=36).contains(&token.len()) && shaped_like_an_id(&token) && !found.contains(&token)
        {
            found.push(token);
            if found.len() == MAX_HAND_BACK_REFERENCES {
                break;
            }
        }
    }
    found
}

/// A UUID, or its start: dashes at 8, 13, 18 and 23 and hex digits elsewhere.
fn shaped_like_an_id(token: &str) -> bool {
    token.char_indices().all(|(index, character)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            character == '-'
        } else {
            character.is_ascii_hexdigit()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_task_ids_whole_or_as_the_board_writes_them() {
        let whole = "0c0ffee0-1234-7abc-8def-0123456789ab";
        let text = format!(
            "After Platform runs task {whole}, and 0b1d2c3e-4f5a, merge (squash 5ca1ab1e, \
             head c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00). Again: {whole}. 0B1D2C3E-4F5A."
        );
        assert_eq!(
            task_references(&text),
            vec![whole.to_owned(), "0b1d2c3e-4f5a".to_owned()],
            "whole and short ids once each; commit SHAs and bare hex are not ids"
        );
        assert_eq!(
            task_references("0d00d1e50042 and 0d00d1e5-00 and 0d00d1e5-0042-").len(),
            1
        );
        let many = (0..60)
            .map(|n| format!("01a2{n:04x}-0000"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(task_references(&many).len(), MAX_HAND_BACK_REFERENCES);
    }

    #[test]
    fn a_hand_back_says_each_task_once_and_within_its_bounds() {
        let one = TaskId::new();
        let other = TaskId::new();
        let waits = HandBackWaits::new(vec![one, one], vec![other]).unwrap();
        assert_eq!(waits.waits_on(), &[one]);
        assert!(waits.accounts_for(one) && waits.accounts_for(other));
        assert!(!waits.accounts_for(TaskId::new()));
        assert_eq!(
            HandBackWaits::new(vec![one], vec![one]),
            Err(HandBackWaitError::ListedTwice(one))
        );
        let too_many: Vec<TaskId> = (0..=MAX_HAND_BACK_WAITS).map(|_| TaskId::new()).collect();
        assert_eq!(
            HandBackWaits::new(too_many, Vec::new()),
            Err(HandBackWaitError::TooManyWaits)
        );
        let mentions: Vec<TaskId> = (0..=MAX_HAND_BACK_MENTIONS)
            .map(|_| TaskId::new())
            .collect();
        assert_eq!(
            HandBackWaits::new(Vec::new(), mentions),
            Err(HandBackWaitError::TooManyMentions)
        );
        let refused = HandBackWaitError::NamedWithoutLink(vec![NamedTask {
            written: "0b1d2c3e-4f5a".into(),
            id: one,
            title: "Ingest six strings".into(),
        }])
        .to_string();
        assert!(refused.contains("0b1d2c3e-4f5a “Ingest six strings”"));
        assert!(refused.contains("waits_on") && refused.contains("not_waiting_on"));
        assert!(refused.ends_with("Nothing was handed back."));
    }
}
