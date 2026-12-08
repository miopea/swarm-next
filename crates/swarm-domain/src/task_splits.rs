//! A handoff's Split line: the tasks a task's work was split into (ADR 0227).
//!
//! An umbrella task whose work is filed as its own tasks is finished: the
//! pieces carry the work, each with its own Check. Its worker hands it off
//! with one line naming them, and it closes with links to them instead of
//! waiting in Blocked behind its own pieces.

use serde::{Deserialize, Serialize};

use crate::TaskId;

/// A task a task's work was split into, as the board links it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskSplitPiece {
    pub task_id: TaskId,
    pub title: String,
    pub state: crate::TaskState,
}

/// The Split line, as a refusal shows it.
pub const SPLIT_LINE_FORM: &str = "Split into: <full task id>, <full task id>";

/// The most tasks one Split line may name.
pub const MAX_SPLIT_PIECES: usize = 16;

/// Why a Split line was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SplitLineError {
    /// It names no task.
    Empty,
    /// A word in it is not a full task id.
    Unreadable(String),
    /// It names more than [`MAX_SPLIT_PIECES`] tasks.
    TooMany,
}

impl SplitLineError {
    /// The refusal, with the form.
    #[must_use]
    pub fn message(&self) -> String {
        let why = match self {
            Self::Empty => {
                "A Split line names the tasks this task's work was split into.".to_owned()
            }
            Self::Unreadable(word) => format!("\"{word}\" is not a full task id."),
            Self::TooMany => format!("A Split line names at most {MAX_SPLIT_PIECES} tasks."),
        };
        format!("{why} Write it as:\n{SPLIT_LINE_FORM}")
    }
}

/// Reads a handoff's Split line, or `None` when the note has none.
///
/// The ids are read in order, once each, separated by commas, spaces or
/// "and".
///
/// # Errors
/// Refuses a Split line naming no task, a word that is not a full task id,
/// or more than [`MAX_SPLIT_PIECES`] tasks.
pub fn parse_split_line(note: &str) -> Result<Option<Vec<TaskId>>, SplitLineError> {
    let Some(value) = note.lines().find_map(|line| {
        let (head, rest) = line.trim_start().split_once(':')?;
        head.trim()
            .eq_ignore_ascii_case("split into")
            .then_some(rest)
    }) else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    for word in value
        .split(|character: char| character == ',' || character.is_whitespace())
        .map(|word| word.trim_matches(|character: char| matches!(character, '.' | ';')))
        .filter(|word| !word.is_empty() && !word.eq_ignore_ascii_case("and"))
    {
        let piece: TaskId = word
            .parse()
            .map_err(|_| SplitLineError::Unreadable(word.chars().take(60).collect()))?;
        if !pieces.contains(&piece) {
            pieces.push(piece);
        }
    }
    if pieces.is_empty() {
        return Err(SplitLineError::Empty);
    }
    if pieces.len() > MAX_SPLIT_PIECES {
        return Err(SplitLineError::TooMany);
    }
    Ok(Some(pieces))
}

#[cfg(test)]
mod tests {
    use super::{MAX_SPLIT_PIECES, SplitLineError, parse_split_line};

    const FIRST: &str = "0199aaaa-0000-7000-8000-000000000001";
    const SECOND: &str = "0199aaaa-0000-7000-8000-000000000002";

    #[test]
    fn a_split_line_names_the_tasks_a_task_was_split_into() {
        assert_eq!(
            parse_split_line("Ready for review.\nCheck: CI green"),
            Ok(None)
        );
        let read = parse_split_line(&format!(
            "The export work is filed as two tasks.\nsplit into: {FIRST}, {SECOND} and {FIRST}."
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            read.iter().map(ToString::to_string).collect::<Vec<_>>(),
            [FIRST, SECOND],
            "in order, once each"
        );
    }

    #[test]
    fn a_split_line_names_full_task_ids_and_a_bounded_number_of_them() {
        assert_eq!(parse_split_line("Split into:"), Err(SplitLineError::Empty));
        assert_eq!(
            parse_split_line("Split into: 0199aaaa, the export page"),
            Err(SplitLineError::Unreadable("0199aaaa".into()))
        );
        let many = (1..=MAX_SPLIT_PIECES + 1)
            .map(|n| format!("0199aaaa-0000-7000-8000-{n:012}"))
            .collect::<Vec<_>>()
            .join(", ");
        assert_eq!(
            parse_split_line(&format!("Split into: {many}")),
            Err(SplitLineError::TooMany)
        );
        assert!(
            SplitLineError::Empty
                .message()
                .ends_with("Split into: <full task id>, <full task id>")
        );
    }
}
