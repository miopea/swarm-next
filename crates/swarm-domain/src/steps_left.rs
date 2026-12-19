//! The steps a task still owes once its work is in production (ADR 0266).
//!
//! Released work is finished work. A step left after the release, such as a
//! look by a person or a data load, is a task of its own: the released task
//! closes with links to them, instead of waiting in Awaiting release for
//! something no release will bring.

use crate::{
    ProofAnswer, ProofEntry, ProofEntryError, TaskId, TaskWait, TaskWaitError, TaskWaitKind,
    parse_block_wait, parse_proof_entry,
};

/// The most steps one deployment record may name.
pub const MAX_STEPS_LEFT: usize = 8;

/// The longest one step may be. It becomes a task's description.
pub const MAX_STEP_LEFT_BYTES: usize = 2000;

/// How to write a step, as a refusal shows it.
pub const STEPS_LEFT_FORM: &str = "Write each step as: <what to do, and what shows it is done>. \
     The first line is its title. A step somebody else must do adds lines to it: \"Waiting on: \
     <who>\", \"Needs: <what must happen>\" and, for anyone but the operator, \"Recheck: <UTC \
     time>\". A step another task already carries is that task's full id, alone.";

/// Why a record of production that says "not all of it" is refused on work
/// that was only waiting for its release, unless git shows what is missing.
pub const RELEASE_NAMES_WHAT_IS_LEFT: &str = "This task is accepted work that waited only for its \
     release, and production now has it, so the record has to say what is left (ADR 0266). Send it \
     again with steps_left, one text for each thing still owed. Swarm files each as its own task, \
     and this one completes. When nothing is owed, leave delivers_whole_task out. If this build does not hold all the code the task recorded, name the \
     commit it serves in the reference: git then shows what is missing, and the task goes on \
     waiting for its release.";

/// One step a released task leaves, as its recorder named it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StepLeft {
    /// A task on the board already carries it.
    CarriedBy(TaskId),
    /// It becomes a task: Ready work, or Blocked on the wait it names.
    File {
        title: String,
        text: String,
        wait: Option<TaskWait>,
    },
    /// People check it: it becomes the released task's proof entry, and no
    /// task waits for them (ADR 0322).
    Look(ProofEntry),
}

/// Why the steps named beside a deployment were refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StepsLeftError {
    /// One is empty.
    Empty,
    /// There are more than [`MAX_STEPS_LEFT`].
    TooMany,
    /// One is longer than [`MAX_STEP_LEFT_BYTES`].
    TooLong,
    /// One waits on a date alone, which names nobody who will do it.
    OnlyADate,
    /// One names a wait and gets it wrong.
    Wait(TaskWaitError),
    /// One is a proof entry and gets it wrong.
    Look(ProofEntryError),
    /// One says that a person has nothing to check, which is no step.
    NothingToCheck,
    /// More than one is a proof entry. A task has one.
    TwoLooks,
}

impl std::fmt::Display for StepsLeftError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(formatter, "A step left is empty. {STEPS_LEFT_FORM}"),
            Self::TooMany => write!(
                formatter,
                "One record names at most {MAX_STEPS_LEFT} steps left. Put steps the same \
                 person does together in one."
            ),
            Self::TooLong => write!(
                formatter,
                "A step left may be at most {MAX_STEP_LEFT_BYTES} bytes."
            ),
            Self::OnlyADate => write!(
                formatter,
                "A step that waits on a date alone names nobody who does it. Say who it waits \
                 on, with a Recheck. {STEPS_LEFT_FORM}"
            ),
            Self::Wait(error) => write!(formatter, "{error}"),
            Self::Look(error) => write!(formatter, "{}", error.message()),
            Self::NothingToCheck => write!(
                formatter,
                "A step that says a person has nothing to check is no step. Leave it out."
            ),
            Self::TwoLooks => write!(
                formatter,
                "A task has one proof entry. Put everything a person checks in one, with each \
                 thing to do on its \"Do:\" line."
            ),
        }
    }
}

/// Reads the steps a deployment record names, in order, each once.
///
/// # Errors
/// Refuses an empty or overlong step, more than [`MAX_STEPS_LEFT`], and one
/// whose wait is written wrongly or is only a date.
pub fn read_steps_left(steps: &[String], now: i64) -> Result<Vec<StepLeft>, StepsLeftError> {
    if steps.len() > MAX_STEPS_LEFT {
        return Err(StepsLeftError::TooMany);
    }
    let mut read: Vec<StepLeft> = Vec::with_capacity(steps.len());
    for step in steps {
        let step = read_step(step.trim(), now)?;
        if !read.contains(&step) {
            if matches!(step, StepLeft::Look(_))
                && read.iter().any(|other| matches!(other, StepLeft::Look(_)))
            {
                return Err(StepsLeftError::TwoLooks);
            }
            read.push(step);
        }
    }
    Ok(read)
}

fn read_step(text: &str, now: i64) -> Result<StepLeft, StepsLeftError> {
    if text.len() > MAX_STEP_LEFT_BYTES {
        return Err(StepsLeftError::TooLong);
    }
    if let Ok(task) = text.parse::<TaskId>() {
        return Ok(StepLeft::CarriedBy(task));
    }
    let title = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or(StepsLeftError::Empty)?;
    match parse_proof_entry(text).map_err(StepsLeftError::Look)? {
        Some(ProofAnswer::Entry(entry)) => return Ok(StepLeft::Look(entry)),
        Some(ProofAnswer::Nothing { .. }) => return Err(StepsLeftError::NothingToCheck),
        None => {}
    }
    let wait = parse_block_wait(text, now).map_err(StepsLeftError::Wait)?;
    if wait
        .as_ref()
        .is_some_and(|wait| wait.kind == TaskWaitKind::Date)
    {
        return Err(StepsLeftError::OnlyADate);
    }
    Ok(StepLeft::File {
        title: title.to_owned(),
        text: text.to_owned(),
        wait,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_000_000;

    fn read(steps: &[&str]) -> Result<Vec<StepLeft>, StepsLeftError> {
        let steps = steps
            .iter()
            .map(|step| (*step).to_owned())
            .collect::<Vec<_>>();
        read_steps_left(&steps, NOW)
    }

    #[test]
    fn a_step_is_a_task_to_file_or_one_that_already_carries_it() {
        let carried = TaskId::new();
        let steps = read(&[
            "Load the 20 regions into production\nDone when the page lists 20.",
            &format!(" {carried} "),
            &carried.to_string(),
        ])
        .unwrap();

        // The same task named twice is one step.
        assert_eq!(steps.len(), 2);
        assert!(
            matches!(&steps[0], StepLeft::File { title, text, wait: None }
                if title == "Load the 20 regions into production" && text.contains("lists 20"))
        );
        assert_eq!(steps[1], StepLeft::CarriedBy(carried));
    }

    #[test]
    fn a_step_somebody_else_does_names_them_and_what_they_do() {
        let steps = read(&[
            "Look at the new bar on an iPad\nWaiting on: Cora\nNeeds: a look at the bar on an \
             iPad, signed in\nRecheck: 2026-12-20T15:00:00Z",
            "Turn the form on for everyone\nWaiting on: operator\nNeeds: turn the form on in \
             Settings, under Forms",
        ])
        .unwrap();

        let waits = steps
            .iter()
            .map(|step| match step {
                StepLeft::File {
                    wait: Some(wait), ..
                } => (wait.kind, wait.party.as_deref()),
                other => panic!("a wait was not read: {other:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            waits,
            [
                (TaskWaitKind::Outside, Some("Cora")),
                (TaskWaitKind::OperatorAction, None)
            ]
        );
    }

    #[test]
    fn a_step_people_check_is_the_tasks_proof_entry() {
        let look = |title: &str| {
            format!(
                "Proof entry: {title}\nPage: https://kitchen.example/soup\nDo: Open it.\n\
                 Right when: The soup shows.\nSign in: no one"
            )
        };
        let steps = read(&[&look("The soup page"), "Load the 20 regions"]).unwrap();
        assert!(matches!(&steps[0], StepLeft::Look(entry) if entry.title == "The soup page"));
        assert_eq!(
            read(&[&look("The soup page"), &look("The salad page")]),
            Err(StepsLeftError::TwoLooks)
        );
        assert_eq!(
            read(&["Proof entry: none, because nothing shows"]),
            Err(StepsLeftError::NothingToCheck)
        );
        assert!(matches!(
            read(&["Proof entry: The soup page"]),
            Err(StepsLeftError::Look(_))
        ));
    }

    #[test]
    fn a_step_that_cannot_stand_as_a_task_is_refused() {
        assert_eq!(read(&["  \n "]), Err(StepsLeftError::Empty));
        assert_eq!(read(&["look"; 9]), Err(StepsLeftError::TooMany));
        assert_eq!(
            read(&["x".repeat(MAX_STEP_LEFT_BYTES + 1).as_str()]),
            Err(StepsLeftError::TooLong)
        );
        assert_eq!(
            read(&["Look again\nBlocked until: 2026-12-20T15:00:00Z"]),
            Err(StepsLeftError::OnlyADate)
        );
        assert!(matches!(
            read(&["A look on an iPad\nWaiting on: Cora"]),
            Err(StepsLeftError::Wait(_))
        ));
        // Nothing left is not an error: the record says nothing about steps.
        assert_eq!(read(&[]), Ok(Vec::new()));
    }
}
