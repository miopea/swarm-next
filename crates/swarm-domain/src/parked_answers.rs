//! What an operator's answer means for the work that waited on it (ADR 0281).
//!
//! An answer ends the wait on its question. The work goes back to the queue,
//! because that is what the operator chose on every card that ever asked: 79
//! answers of 79. The one exception is an answer that itself says to wait.

/// Words that tell somebody to wait, each on its own.
const WAIT_WORDS: [&str; 16] = [
    "wait",
    "waits",
    "hold",
    "holds",
    "until",
    "later",
    "postpone",
    "postponed",
    "pause",
    "paused",
    "defer",
    "deferred",
    "park",
    "parked",
    "shelve",
    "revisit",
];

/// Two words that tell somebody to wait only together.
const WAIT_PAIRS: [(&str, &str); 2] = [("not", "now"), ("not", "yet")];

/// Words that turn a wait word round when they come shortly before it in the
/// same clause: "no reason to wait", "don't hold it", "release the parked
/// work".
const REVERSED_BY: [&str; 8] = [
    "no", "not", "don't", "dont", "never", "stop", "without", "release",
];

/// How many words before a wait word are read for one that turns it round.
const REVERSAL_REACH: usize = 4;

/// Wait words that name a thing after "a": "add a pause button", "a 1-minute
/// wait".
const ALSO_A_THING: [&str; 3] = ["wait", "pause", "park"];

/// How many words before one of those are read for its "a".
const ARTICLE_REACH: usize = 3;

/// Whether the operator's answer, the button they pressed and the note they
/// wrote with it, says that the work should wait.
///
/// ⚠️ THE TWO MISTAKES COST DIFFERENT THINGS. Read as a wait when it was not,
/// the operator gets one card. Missed, the task goes back to its worker, who
/// reads the same answer and blocks it again with its date. So the list is
/// short and plain, and "after" and "once" are left out: they name an order
/// far more often than a wait.
#[must_use]
pub fn answer_says_to_wait(action: &str, note: &str) -> bool {
    [action, note].into_iter().any(|text| {
        text.to_lowercase()
            .split(['.', ',', ';', ':', '!', '?', '\n', '—', '–', '(', ')'])
            .any(clause_says_to_wait)
    })
}

fn clause_says_to_wait(clause: &str) -> bool {
    let words = clause
        .split(|character: char| !character.is_alphanumeric() && !matches!(character, '\'' | '’'))
        .filter(|word| !word.is_empty())
        .map(|word| word.replace('’', "'"))
        .collect::<Vec<_>>();
    let before = |at: usize, reach: usize, any_of: &[&str]| {
        words[at.saturating_sub(reach)..at]
            .iter()
            .any(|word| any_of.contains(&word.as_str()))
    };
    let waits = words.iter().enumerate().any(|(at, word)| {
        let word = word.as_str();
        WAIT_WORDS.contains(&word)
            && !before(at, REVERSAL_REACH, &REVERSED_BY)
            && !(ALSO_A_THING.contains(&word) && before(at, ARTICLE_REACH, &["a", "an"]))
            // "Later bot updates" are not work put off until later.
            && (word != "later" || at == 0 || at + 1 == words.len())
    });
    waits
        || words.windows(2).any(|pair| {
            WAIT_PAIRS
                .iter()
                .any(|(first, second)| pair[0] == *first && pair[1] == *second)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_says_to_wait_is_read_as_one() {
        for answer in [
            "Wait and watch, it should recover",
            "Not now; real rows will be the first use",
            "Not yet: measure the automation first",
            "Keep it parked until I pick it up",
            "Park A2b with a dated hold",
            "Defer — revisit before the renewal",
            "Hold all updates on these PCs",
            "No, hold it until Monday",
            "Later; keep the swap held",
            "Merge them now, update the engine later",
        ] {
            assert!(answer_says_to_wait(answer, ""), "{answer}");
        }
        assert!(
            answer_says_to_wait("Approve", "Shelve this until Monday, I'm away."),
            "the note is part of the answer"
        );
    }

    #[test]
    fn an_answer_that_lets_the_work_go_on_is_not() {
        for answer in [
            "Allow the command shown in this request",
            "Merge it",
            "Commit and push (Recommended)",
            "Blank, keep the Primary Contact as Head",
            "I've sent it, or will myself",
            "Check first, swap after",
            "Start Nexus once to write the plan only",
            "Do it now. There's no reason to wait.",
            "Stop waiting: accept the unit tests",
            "Don't hold it any longer",
            "Release the parked work",
            "Add a pause button",
            "Add a 1-minute wait",
            "Merge this and later bot updates, each on a go",
            "",
        ] {
            assert!(!answer_says_to_wait(answer, ""), "{answer}");
        }
    }
}
