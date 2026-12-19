//! A handoff's proof entry: what a person looks at once the work is live
//! (ADR 0322).
//!
//! Some folders have a hook that keeps an outside board of things people check
//! (ADR 0317). There, a handoff says what a person should look at, in words
//! for whoever does the looking, or says in one line that nobody has anything
//! to check. The hook files it when the work ships, so a person's look is an
//! entry on that board and never a task that waits.

use serde::{Deserialize, Serialize};

/// The longest a proof entry's title may be, in characters.
pub const MAX_PROOF_TITLE_CHARS: usize = 200;
/// The longest its steps, or what shows it is right, may be, in characters.
pub const MAX_PROOF_TEXT_CHARS: usize = 1_500;
/// The longest its sign-in line, or why there is none, may be, in characters.
pub const MAX_PROOF_LINE_CHARS: usize = 400;
/// The longest an address in it may be, in characters.
pub const MAX_PROOF_ADDRESS_CHARS: usize = 500;

/// What a handoff writes, as a refusal shows it.
pub const PROOF_ENTRY_FORM: &str = "Proof entry: <what changed, in plain words>\n\
     Page: <the page's full https address>\n\
     Do: <what to do there>\n\
     Right when: <what shows it is right>\n\
     Sign in: <no one, a member, or who can see it>\n\
     Design: <optional: the https link to the design it follows>\n\
     Or, when nobody can see the change: \"Proof entry: none, because <why>\".";

/// The line that keeps a step or a wait off the proof board.
pub const NOT_A_PROOF_ENTRY_FORM: &str = "Not for the proof board: <why a task has to hold it>";

/// What a person checks, for someone who was not there when it was built.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProofEntry {
    pub title: String,
    pub page: String,
    pub steps: String,
    pub right_when: String,
    pub sign_in: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<String>,
}

/// What a handoff says about a person's look.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProofAnswer {
    Entry(ProofEntry),
    /// A person has nothing to check, and why.
    Nothing {
        why: String,
    },
}

/// Why a proof entry was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProofEntryError {
    /// A part is missing or empty.
    Missing(&'static str),
    /// A part is longer than its limit.
    TooLong(&'static str),
    /// An address is not one whole https address.
    NotAnAddress(&'static str),
    /// It holds an email address. People read these entries.
    NamesAPerson,
}

impl ProofEntryError {
    /// What the refusal says, with the form that works.
    #[must_use]
    pub fn message(&self) -> String {
        let why = match self {
            Self::Missing(part) => format!("A proof entry needs \"{part}\"."),
            Self::TooLong(part) => format!("\"{part}\" in the proof entry is too long."),
            Self::NotAnAddress(part) => {
                format!("\"{part}\" in the proof entry is one full https address and nothing else.")
            }
            Self::NamesAPerson => "A proof entry holds no email address or personal details. Say \
                 what kind of person signs in, not who."
                .to_owned(),
        };
        format!("{why} Write it as:\n{PROOF_ENTRY_FORM}")
    }
}

/// The parts of a proof entry that follow its first line.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Part {
    Page,
    Do,
    RightWhen,
    SignIn,
    Design,
}

const PARTS: [(Part, &str); 5] = [
    (Part::Page, "page"),
    (Part::Do, "do"),
    (Part::RightWhen, "right when"),
    (Part::SignIn, "sign in"),
    (Part::Design, "design"),
];

/// Labels of the other lines a note carries for Swarm. They end a part that
/// would otherwise run on into them.
const NOT_OF_THE_ENTRY: [&str; 9] = [
    "check",
    "after",
    "pass when",
    "split",
    "waiting on",
    "needs",
    "recheck",
    "blocked until",
    "not for the proof board",
];

/// The label a line starts with, such as "Do" in "Do: open it", and the rest.
/// A list mark or bold around the label is not part of it. An address is not
/// a label: nothing of it stands before "://".
fn label(line: &str) -> Option<(String, &str)> {
    let (head, rest) = line.split_once(':')?;
    let mark = |character: char| character.is_whitespace() || "*_-#>`".contains(character);
    let head = head.trim_matches(mark);
    let is_label = !rest.starts_with("//")
        && !head.is_empty()
        && head.len() <= 24
        && head
            .chars()
            .all(|character| character.is_ascii_alphabetic() || character == ' ');
    is_label.then(|| {
        let rest = rest.trim();
        let rest = rest.strip_prefix("**").map_or(rest, str::trim);
        (head.to_ascii_lowercase(), rest)
    })
}

/// Which of the entry's parts a line starts.
fn part_of(line: &str) -> Option<(usize, &str)> {
    let (head, rest) = label(line)?;
    let part = PARTS.iter().position(|(_, name)| *name == head)?;
    Some((part, rest))
}

/// Reads a handoff's proof entry, or `None` when the note has none.
///
/// It starts at the "Proof entry:" line, and its parts may come in any order.
/// What to do and what shows it is right may run over several lines, with
/// blank ones between them while a part is still to come: a step dropped here
/// would leave a person with half an instruction. The other parts are a line.
///
/// # Errors
/// Refuses an entry with a part missing, too long or not an address, and one
/// that holds an email address.
pub fn parse_proof_entry(note: &str) -> Result<Option<ProofAnswer>, ProofEntryError> {
    let mut lines = note.lines();
    let Some(title) = lines.by_ref().find_map(|line| {
        label(line).and_then(|(head, rest)| (head == "proof entry").then(|| rest.to_owned()))
    }) else {
        return Ok(None);
    };
    if let Some(why) = nothing_because(&title) {
        return match why.chars().count() {
            0 => Err(ProofEntryError::Missing("because <why>")),
            1..=MAX_PROOF_LINE_CHARS => Ok(Some(ProofAnswer::Nothing {
                why: why.to_owned(),
            })),
            _ => Err(ProofEntryError::TooLong("because <why>")),
        };
    }
    let lines: Vec<&str> = lines.collect();
    // Where the last of the entry's parts starts. The first of each part is
    // the entry's. A later one belongs to something else in the note.
    let mut seen = [false; PARTS.len()];
    let mut last = 0;
    for (at, line) in lines.iter().enumerate() {
        if let Some((part, _)) = part_of(line)
            && !std::mem::replace(&mut seen[part], true)
        {
            last = at;
        }
    }
    let mut read: [String; PARTS.len()] = Default::default();
    let mut started = [false; PARTS.len()];
    let mut open: Option<usize> = None;
    for (at, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            open = open.filter(|_| at < last);
        } else if let Some((part, rest)) = part_of(line) {
            let first = !std::mem::replace(&mut started[part], true);
            if first {
                rest.clone_into(&mut read[part]);
            }
            open = (first && matches!(PARTS[part].0, Part::Do | Part::RightWhen)).then_some(part);
        } else if label(line).is_some_and(|(head, _)| NOT_OF_THE_ENTRY.contains(&head.as_str())) {
            open = None;
        } else if let Some(part) = open {
            if !read[part].is_empty() {
                read[part].push('\n');
            }
            read[part].push_str(line.trim());
        }
    }
    let [page, steps, right_when, sign_in, design] = read;
    let entry = ProofEntry {
        title: held("Proof entry:", title, MAX_PROOF_TITLE_CHARS)?,
        page: address("Page:", page)?,
        steps: held("Do:", steps, MAX_PROOF_TEXT_CHARS)?,
        right_when: held("Right when:", right_when, MAX_PROOF_TEXT_CHARS)?,
        sign_in: held("Sign in:", sign_in, MAX_PROOF_LINE_CHARS)?,
        design: (!design.is_empty())
            .then(|| address("Design:", design))
            .transpose()?,
    };
    if [
        &entry.title,
        &entry.page,
        &entry.steps,
        &entry.right_when,
        &entry.sign_in,
    ]
    .into_iter()
    .chain(&entry.design)
    .any(|text| holds_an_email_address(text))
    {
        return Err(ProofEntryError::NamesAPerson);
    }
    Ok(Some(ProofAnswer::Entry(entry)))
}

/// "none, because <why>": what follows the "none", or `None` for a title.
fn nothing_because(title: &str) -> Option<&str> {
    let rest = title
        .get(..4)
        .filter(|head| head.eq_ignore_ascii_case("none"))
        .map(|_| &title[4..])?;
    let separator = |character: char| {
        character.is_whitespace() || matches!(character, ',' | '.' | ';' | ':' | '-' | '–' | '—')
    };
    let why = rest.trim_start_matches(separator);
    let because = why
        .get(..7)
        .filter(|head| head.eq_ignore_ascii_case("because"))
        .map(|_| why[7..].trim_start_matches(separator));
    // "None of the links…" is a title. "None: no page changed" is not.
    let punctuated = rest
        .trim_start()
        .starts_with([',', '.', ';', ':', '-', '–', '—']);
    match because {
        Some(why) => Some(why.trim_end()),
        None if rest.trim().is_empty() || punctuated => Some(why.trim_end()),
        None => None,
    }
}

fn held(part: &'static str, text: String, most: usize) -> Result<String, ProofEntryError> {
    match text.chars().count() {
        0 => Err(ProofEntryError::Missing(part)),
        length if length > most => Err(ProofEntryError::TooLong(part)),
        _ => Ok(text),
    }
}

fn address(part: &'static str, text: String) -> Result<String, ProofEntryError> {
    let text = held(part, text, MAX_PROOF_ADDRESS_CHARS)?;
    let host = text
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or_default();
    if host.contains('.') && !host.contains('@') && !text.contains(char::is_whitespace) {
        Ok(text)
    } else {
        Err(ProofEntryError::NotAnAddress(part))
    }
}

fn holds_an_email_address(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        word.split_once('@').is_some_and(|(name, host)| {
            name.ends_with(|character: char| character.is_ascii_alphanumeric())
                && host.trim_end_matches(['.', ',', ';', ')']).contains('.')
        })
    })
}

/// Words that name people checking something, whatever else is said.
const PEOPLE_CHECKING: [&str; 12] = [
    "proofer",
    "proofers",
    "proof board",
    "proof item",
    "proof items",
    "proof entry",
    "proof store",
    "proof list",
    "staff proof",
    "staff test",
    "real iphone",
    "real ipad",
];

/// Words that name people, who may be doing anything.
const PEOPLE: [&str; 6] = [
    "tester",
    "testers",
    "a person",
    "a human",
    "someone",
    "real people",
];

/// Somebody's own look, or their own device: "her look", "on their phone". A
/// worker's signed-in look is its work, so "look" alone names nobody.
const WHOSE: [&str; 3] = ["her", "his", "their"];
const OWN: [&str; 7] = [
    "look", "check", "phone", "iphone", "ipad", "tablet", "laptop",
];

/// What people do when they check. With it, words that name people say who
/// checks; without it, "someone there raises the quota" is another's work.
const CHECKING: [&str; 23] = [
    "check",
    "checks",
    "checked",
    "checklist",
    "look",
    "looks",
    "see",
    "sees",
    "open",
    "opens",
    "try",
    "tries",
    "confirm",
    "confirms",
    "tap",
    "taps",
    "watch",
    "watches",
    "listens",
    "reads",
    "test",
    "tests",
    "proofs",
];

/// The words of a text, lower case and single spaced, to find phrases in.
struct Words(String);

impl Words {
    fn of(text: &str) -> Self {
        let words: Vec<String> = text
            .split(|character: char| !character.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        Self(format!(" {} ", words.join(" ")))
    }

    fn say(&self, phrases: &[&str]) -> bool {
        phrases
            .iter()
            .any(|phrase| self.0.contains(&format!(" {phrase} ")))
    }

    fn name_people(&self) -> bool {
        self.say(&PEOPLE)
            || WHOSE.iter().any(|whose| {
                OWN.iter()
                    .any(|own| self.0.contains(&format!(" {whose} {own} ")))
            })
    }

    /// Whether they name people who check something, where a proof entry is
    /// what reaches them.
    fn name_people_checking(&self) -> bool {
        self.say(&PEOPLE_CHECKING) || (self.name_people() && self.say(&CHECKING))
    }
}

/// Whether a note says why a task has to hold the check itself.
fn kept_off_the_board(note: &str) -> bool {
    note.lines().any(|line| {
        label(line).is_some_and(|(head, why)| head == "not for the proof board" && !why.is_empty())
    })
}

/// Whether a block waits on people to check something (ADR 0322): who it
/// waits on, or what it needs people to check. A need that asks for an answer is a
/// question, and one the operator is asked to do is theirs, whatever it names.
#[must_use]
pub fn block_waits_on_people_checking(note: &str) -> bool {
    if kept_off_the_board(note) {
        return false;
    }
    let lines: Vec<(String, &str)> = note.lines().filter_map(label).collect();
    let said = |name: &str| {
        lines
            .iter()
            .find(|(head, _)| head == name)
            .map_or("", |(_, rest)| *rest)
    };
    let (party, needs) = (Words::of(said("waiting on")), Words::of(said("needs")));
    let waits_on = |who: &str| party.0.starts_with(&format!(" {who} "));
    !waits_on("queen")
        && (party.say(&PEOPLE_CHECKING)
            || party.say(&PEOPLE)
            || (!party.0.trim().is_empty()
                && !waits_on("operator")
                && !needs.say(&["answer", "answers", "decision"])
                && needs.name_people_checking()))
}

/// Whether a step left after a release is people checking something (ADR
/// 0322): what its first line, the title of the task it would become, says.
#[must_use]
pub fn step_is_people_checking(step: &str) -> bool {
    !kept_off_the_board(step)
        && step
            .lines()
            .find(|line| !line.trim().is_empty())
            .is_some_and(|line| Words::of(line).name_people_checking())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "Built and pushed.\n\n\
        Proof entry: The recipe page keeps your place\n\
        Page: https://kitchen.example/recipes/soup\n\
        Do: Scroll halfway down and tap a step.\n\
        Then press Back.\n\
        Right when: The page opens where you left it: not at the top.\n\
        Sign in: no one\n\
        Design: https://design.example/soup#v2\n\n\
        Check: the error log\n\
        Do: something else";

    #[test]
    fn a_handoff_carries_what_a_person_checks() {
        assert_eq!(
            parse_proof_entry(ENTRY),
            Ok(Some(ProofAnswer::Entry(ProofEntry {
                title: "The recipe page keeps your place".into(),
                page: "https://kitchen.example/recipes/soup".into(),
                steps: "Scroll halfway down and tap a step.\nThen press Back.".into(),
                right_when: "The page opens where you left it: not at the top.".into(),
                sign_in: "no one".into(),
                design: Some("https://design.example/soup#v2".into()),
            })))
        );
        assert_eq!(
            parse_proof_entry("Proof: 12 tests pass\nPage: /soup"),
            Ok(None)
        );
    }

    /// A dropped line is a tester with half an instruction.
    #[test]
    fn every_step_reaches_the_person_who_checks() {
        let Ok(Some(ProofAnswer::Entry(entry))) = parse_proof_entry(
            "- **Proof entry:** The soup page\n\
             - **Page**: https://kitchen.example/soup\n\
             - **Do:**\n\n\
             1. Open a step.\n\
             Then: press Back.\n\n\
             Last, reload.\n\
             **Sign in:** no one\n\
             PR: 12\n\
             Right when: it stays.\n\
             Nothing: jumps.\n\
             Check: the error log\n\
             After: 24 hours",
        ) else {
            panic!("the entry is whole");
        };
        assert_eq!(entry.title, "The soup page");
        assert_eq!(entry.page, "https://kitchen.example/soup");
        assert_eq!(
            entry.steps,
            "1. Open a step.\nThen: press Back.\nLast, reload."
        );
        assert_eq!(entry.sign_in, "no one");
        assert_eq!(entry.right_when, "it stays.\nNothing: jumps.");
    }

    #[test]
    fn a_handoff_may_say_a_person_has_nothing_to_check() {
        for note in [
            "Proof entry: none, because only the log line changed",
            "proof entry: None: only the log line changed",
            "Proof entry: none because only the log line changed",
            "Proof entry: none — only the log line changed",
        ] {
            assert_eq!(
                parse_proof_entry(note),
                Ok(Some(ProofAnswer::Nothing {
                    why: "only the log line changed".into()
                })),
                "{note}"
            );
        }
        for note in ["Proof entry: none", "Proof entry: none, because"] {
            assert_eq!(
                parse_proof_entry(note),
                Err(ProofEntryError::Missing("because <why>")),
                "{note}"
            );
        }
        assert_eq!(
            parse_proof_entry("Proof entry: None of the menu links wrap"),
            Err(ProofEntryError::Missing("Page:")),
            "a title may start with the word"
        );
    }

    #[test]
    fn an_entry_a_person_could_not_follow_is_refused() {
        let without = |line: &str| ENTRY.replace(line, "");
        assert_eq!(
            parse_proof_entry(&without("Sign in: no one\n")),
            Err(ProofEntryError::Missing("Sign in:"))
        );
        for (from, to) in [
            ("https://kitchen.example/recipes/soup", "/recipes/soup"),
            ("https://kitchen.example/recipes/soup", "the soup page"),
            (
                "https://kitchen.example/recipes/soup",
                "https://kitchen.example/a and https://kitchen.example/b",
            ),
        ] {
            assert_eq!(
                parse_proof_entry(&ENTRY.replace(from, to)),
                Err(ProofEntryError::NotAnAddress("Page:")),
                "{to}"
            );
        }
        assert_eq!(
            parse_proof_entry(&ENTRY.replace("no one", "as cook@kitchen.example")),
            Err(ProofEntryError::NamesAPerson)
        );
        assert_eq!(
            parse_proof_entry(
                &ENTRY.replace("keeps your place", &"x".repeat(MAX_PROOF_TITLE_CHARS))
            ),
            Err(ProofEntryError::TooLong("Proof entry:"))
        );
        assert!(
            ProofEntryError::NamesAPerson
                .message()
                .contains("none, because <why>")
        );
    }

    #[test]
    fn a_wait_on_people_checking_is_told_from_other_waits() {
        for waits in [
            "Waiting on: a proofer (the board)\nNeeds: someone signed in opens it",
            "Waiting on: staff testers\nNeeds: two recordings",
            "Waiting on: Cora\nNeeds: her check of the header on a real iPad",
            "Waiting on: Cora\nNeeds: a person signs in and opens the page",
            "Waiting on: Cora\nNeeds: her look at the new header on her phone",
            "Waiting on: a human editor\nNeeds: one caption edited",
        ] {
            assert!(block_waits_on_people_checking(waits), "{waits}");
        }
        for other in [
            "Waiting on: Queen\nNeeds: her answer on the proof item",
            "Waiting on: Cora\nNeeds: her decision on the header",
            "Waiting on: Cora\nNeeds: her answer on proof item header-2",
            "Waiting on: operator\nNeeds: while joined as a tester, send the form once",
            "Waiting on: the package listing proof 0.1.8\nNeeds: the tag pushed",
            "Waiting on: the host's support desk\nNeeds: someone there raises the quota",
            "Needs from it: the route a person opens",
            "Waiting on: a proofer\nNeeds: the answer\n\
             Not for the proof board: the next release waits for it",
        ] {
            assert!(!block_waits_on_people_checking(other), "{other}");
        }
    }

    #[test]
    fn a_step_for_people_is_told_from_one_a_worker_does() {
        for people in [
            "A person signed in as an editor checks two points",
            "\nTry the phone menu on a real iPhone",
            "Staff proof: undo a change and see it gone",
            "Cora checks the header on her phone",
        ] {
            assert!(step_is_people_checking(people), "{people}");
        }
        for work in [
            "Signed-in look at the statistics page: 15 titles have no row",
            "Add a way for a person to save a recipe",
            "Build the testers report export",
            "Load the 20 regions\nDone when a person sees 20",
            "A person checks the page\nNot for the proof board: it gates the swap",
        ] {
            assert!(!step_is_people_checking(work), "{work}");
        }
    }
}
