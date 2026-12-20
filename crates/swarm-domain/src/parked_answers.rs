//! What an operator's answer means for the work that waited on it (ADR 0281).
//!
//! An answer ends the wait on its question. The work goes back to the queue,
//! because that is what the operator chose on every card that ever asked: 79
//! answers of 79. The one exception is an answer that itself says to wait.
//!
//! An answer that takes the step on themselves parks the work as theirs
//! (ADR 0106). One that says the step is already done does not (ADR 0329).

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

/// What a button says when the thing has happened, with nobody named.
///
/// Words that no real label used this way, and that often describe a thing,
/// are left out: "Published apps only", "Saved draft first".
const HAPPENED: [&str; 19] = [
    "done",
    "finished",
    "signed",
    "submitted",
    "connected",
    "reconnected",
    "checked",
    "looked",
    "tried",
    "installed",
    "uploaded",
    "exported",
    "pasted",
    "supplied",
    "sent",
    "ran",
    "turned",
    "released",
    "worked",
];

/// What "I" has done where the verb does not end in "-ed".
///
/// "Read", "put" and "cut" are left out: "I read it" may be now. So is "did":
/// "I did half of it".
const I_DID: [&str; 16] = [
    "done", "ran", "set", "reset", "sent", "made", "told", "gave", "got", "took", "found", "wrote",
    "built", "bought", "brought", "paid",
];

/// What "I" has done that leaves the thing itself undone: "I decided to run it
/// myself".
const ONLY_MEANT: [&str; 7] = [
    "decided",
    "planned",
    "wanted",
    "needed",
    "agreed",
    "started",
    "scheduled",
];

/// Words that leave something still to come, whatever was done before them.
const STILL_TO_COME: [&str; 15] = [
    "need", "except", "will", "i'll", "going", "waiting", "when", "once", "later", "yet", "until",
    "still", "soon", "tonight", "tomorrow",
];

/// Whether the button an operator pressed says they have already done the
/// thing: "Done: I signed in", "I ran the command", "Both released".
///
/// ⚠️ THE TWO MISTAKES COST DIFFERENT THINGS. Missed, the operator is asked to
/// press Done on what they just said they did, as before. Read as done when
/// it was not, the work goes back to a worker that cannot do it and the
/// operator's step shows nowhere, which is what ADR 0106 ended. So an answer
/// counts only when it starts by saying so, and not when any of it is still
/// to come.
///
/// For a button somebody worded, never for what the operator typed: "I signed
/// in and there is nothing there, what do you want me to check?"
#[must_use]
pub fn answer_says_done(action: &str) -> bool {
    let words = action
        .split(|character: char| !character.is_alphanumeric() && !matches!(character, '\'' | '’'))
        .filter(|word| !word.is_empty())
        .map(|word| word.replace('’', "'").to_lowercase())
        .collect::<Vec<_>>();
    let words = words.iter().map(String::as_str).collect::<Vec<_>>();
    if words.iter().any(|word| STILL_TO_COME.contains(word)) {
        return false;
    }
    let words = match words.as_slice() {
        ["already", said @ ..] => said,
        words => words,
    };
    match words {
        ["i" | "i've", said @ ..] => i_did(said),
        // "Both released", "All three worked".
        ["both" | "all", said @ ..] => {
            said.first() != Some(&"not") && said.iter().take(2).any(|word| HAPPENED.contains(word))
        }
        ["nothing" | "none" | "nobody" | "neither", ..] | [] => false,
        // "Chrome is connected and signed in".
        [_, "is" | "are", word, ..] | [word, ..] => HAPPENED.contains(word),
    }
}

/// Whether what follows "I" is something already done: "ran it", "have just
/// signed in". "Need more time" and "did not run it" are not.
fn i_did(said: &[&str]) -> bool {
    match said {
        ["have" | "just" | "already" | "now" | "re", rest @ ..] => i_did(rest),
        [_, "not", ..] | [] => false,
        [word, ..] if ONLY_MEANT.contains(word) => false,
        [word, ..] => (word.ends_with("ed") && !word.ends_with("eed")) || I_DID.contains(word),
    }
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

    /// ADR 0329: labels as cards really worded them. Each says the operator has
    /// done the thing, so nothing is left for them.
    #[test]
    fn an_answer_that_says_it_is_done_is_read_as_done() {
        for done in [
            "Done",
            "Done: I signed in and checked",
            "I ran the command: the environment has DATABASE_URL",
            "I re-ran the merge myself",
            "I've just submitted what was missing",
            "I’ve exported it",
            "I have signed in",
            "I set it to 0",
            "I tried it and it failed",
            "I checked it myself: it is NOT there",
            "Signed in, go ahead",
            "Submitted, here's the ID",
            "Reconnected",
            "Installed, but it never asked about notifications",
            "Both released",
            "All three worked",
            "Chrome is connected and signed in",
            "Already ran it: worker does the rest",
        ] {
            assert!(answer_says_done(done), "{done}");
        }
    }

    /// What still leaves the operator something, or only might, is not done.
    #[test]
    fn an_answer_that_leaves_something_to_do_is_not_read_as_done() {
        for open in [
            "I will run it tonight",
            "I'll reload now",
            "I’ll press Test in the portal",
            "An editor will do it",
            "Open its logs",
            "Reload when quiet",
            "Release now; I will run the sign-in checks right after",
            "I've sent it, or will myself",
            "Done: limit set at $500/month; key later",
            "Not done yet",
            "I did not run it",
            "I have not signed in",
            "I need more time",
            "I check the device list myself",
            "I read the settings and reply",
            "I decided to run it myself",
            "I ran step 1, I'm going to run step 2",
            "I sent it to the editor; waiting on them",
            "Done when the editor signs",
            "Nothing is done",
            "Neither is done",
            "Both not done",
            "Done, except the key",
            "I opened it, need to finish the rest",
            "I scheduled it for Monday",
            "I did half of it",
            "Already handling it off-board",
            "Allow them",
            "Published apps only",
            "",
        ] {
            assert!(!answer_says_done(open), "{open}");
        }
    }
}
