//! A permission prompt nobody answers (ADR 0275).
//!
//! A worker stops at one until a person answers it in its terminal. After
//! thirty minutes Swarm answers no, and only ever no, so the worker goes on
//! without what it asked for.

/// How long a prompt waits for a person before Swarm answers no. The
/// operator's choice on 2026-12-12, at any hour of the day.
pub const PROMPT_WAITS_FOR_A_PERSON_SECONDS: u32 = 30 * 60;

/// The tools whose prompt is a question to the operator. Claude opens both the
/// way it opens a permission prompt, and only the operator answers a question.
const QUESTIONS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// Whether Swarm answers no to this tool's prompt when nobody has. `tool` is
/// the name Swarm shows, with the action after it when there is one:
/// `Artifact (read)`.
#[must_use]
pub fn prompt_is_answered_no(tool: &str) -> bool {
    let name = tool.split_once(" (").map_or(tool, |(name, _)| name);
    !name.is_empty() && !QUESTIONS.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::prompt_is_answered_no;

    #[test]
    fn a_question_is_never_answered_for_the_operator() {
        for tool in [
            "Artifact (read)",
            "Artifact",
            "Bash",
            "Edit",
            "mcp__files__write",
        ] {
            assert!(prompt_is_answered_no(tool), "{tool}");
        }
        for tool in [
            "AskUserQuestion",
            "AskUserQuestion (ask)",
            "ExitPlanMode",
            "",
        ] {
            assert!(!prompt_is_answered_no(tool), "{tool}");
        }
    }
}
