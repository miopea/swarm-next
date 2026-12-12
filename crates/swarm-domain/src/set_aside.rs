//! Setting Active work aside for something that goes first (ADR 0270).
//!
//! A worker holds one Active task, so one that must do something else leaves
//! it. Ready is the honest state for that: the work could go on, and something
//! else only goes first. Blocked is for work that cannot go on, and Review for
//! work that is finished.

use serde::{Deserialize, Serialize};

use crate::task_waits::marker;

/// Why a Ready task that had started is not being worked on, while that is
/// still so: it ends when the task moves.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskSetAside {
    /// The note of the move, in the words of whoever made it.
    pub why: String,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SetAsideError {
    NoReason,
    NamesAWait,
}

impl std::fmt::Display for SetAsideError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::NoReason => {
                "Say in the note what goes first. Moving Active work to Ready sets it aside: it \
                 stays with its worker, the board shows the note beside it, and it comes back by \
                 itself (ADR 0270). Finished work goes to Review instead."
            }
            Self::NamesAWait => {
                "This note names a wait, and Ready holds none: Swarm hands the task out again as \
                 soon as its worker rests. If the work cannot go on until then, move it to Blocked \
                 with this note. If something else only goes first, leave the \"Waiting on:\", \
                 \"Recheck:\" or \"Blocked until:\" line out, and it comes back by itself."
            }
        })
    }
}

impl std::error::Error for SetAsideError {}

/// Checks the note an agent sets Active work aside with.
///
/// # Errors
/// Refuses one that says nothing, and one that names a wait Ready would drop.
pub fn check_set_aside_note(note: &str) -> Result<(), SetAsideError> {
    if note.trim().is_empty() {
        return Err(SetAsideError::NoReason);
    }
    if ["Waiting on:", "Recheck:", "Blocked until:"]
        .iter()
        .any(|line| marker(note, line).is_some())
    {
        return Err(SetAsideError::NamesAWait);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_work_aside_says_what_goes_first() {
        assert_eq!(
            check_set_aside_note("Paused to run the granted card on the export task."),
            Ok(())
        );
        assert_eq!(check_set_aside_note("  \n"), Err(SetAsideError::NoReason));
        assert!(SetAsideError::NoReason.to_string().contains("Review"));
    }

    /// A Ready task is handed out at once, so a date in its note would hold
    /// nothing while its writer believed it did.
    #[test]
    fn a_note_that_names_a_wait_is_sent_to_blocked() {
        for wait in [
            "Waiting on: Queen\nNeeds: which table it goes in",
            "Paused for the export.\nBlocked until: 2026-12-12T18:00:00Z",
            "Recheck: 2026-12-12T18:00:00Z",
        ] {
            assert_eq!(check_set_aside_note(wait), Err(SetAsideError::NamesAWait));
        }
        assert!(SetAsideError::NamesAWait.to_string().contains("Blocked"));
        // Prose about waiting names no wait.
        assert_eq!(
            check_set_aside_note("The operator is waiting on the import, so that goes first."),
            Ok(())
        );
    }
}
