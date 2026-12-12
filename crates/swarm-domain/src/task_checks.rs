//! Check tasks: the reading after a fix ships, as a task of its own
//! (ADR 0222).
//!
//! Finished work closes. What is left of it, "watch it run for a day", is
//! filed from the handoff's Check line as a separate task for the same
//! worker. Its clock starts when the named deployment is recorded, and it
//! closes by quoting the bar it was filed with beside the numbers it read, so
//! a miss cannot be reworded as a pass.
//!
//! A bar that is a count read at one moment, such as "0 such tasks", needs no
//! time to run: its Check line says "at once", and it is due when its
//! deployment is recorded (ADR 0233).
//!
//! A bar that has broken cannot pass, so a fail is handed in once the Check
//! has started, without waiting out its window. A pass before its time is the
//! operator's call: the handoff cites their answer on a card on the Check
//! (ADR 0235).

use serde::{Deserialize, Serialize};

/// The longest a Check line's reading or bar may be, in characters.
pub const MAX_CHECK_TEXT_CHARS: usize = 600;
/// The longest a Check may say why it stays with the worker that did the
/// work, in characters: what a pin's reason holds (ADR 0198).
pub const MAX_CHECK_STAYS_CHARS: usize = 500;
/// The shortest wait a Check may name: an hour, as a wait's Recheck.
pub const MIN_CHECK_AFTER_SECONDS: i64 = 60 * 60;
/// The longest: thirty days, as a wait's Recheck.
pub const MAX_CHECK_AFTER_SECONDS: i64 = 30 * 24 * 60 * 60;
/// "At once": a bar that is a count read at one moment is due when its
/// deployment is recorded (ADR 0233).
pub const CHECK_AT_ONCE_SECONDS: i64 = 0;

/// What a handoff writes to file a Check task.
pub const CHECK_LINE_FORM: &str = "Check: <what to read>\n\
     After: <how long, or \"at once\" for a count> from the <development|production> deployment\n\
     Pass when: <the result that counts as the fix working>\n\
     Stays with me: <optional: what only you have that reading it needs>";

/// What a Check task's own handoff writes to close it.
pub const CHECK_RESULT_FORM: &str = "Read: <what you read, with its numbers>\n\
     Pass when: <the bar, as it was filed>\n\
     Result: pass|fail";

/// The line a Check task's handoff adds to pass before its time, citing the
/// operator's answer on a card on that Check (ADR 0235).
pub const CHECK_EARLY_PASS_FORM: &str =
    "Early: decision <id of the operator's answer, on a card on this Check, to passing it now>";

/// An "Early:" line Swarm cannot read: it names no whole decision id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EarlyLineUnreadable;

/// Reads the "Early:" line a Check task's handoff cites to pass before its
/// time (ADR 0235): the whole id of a decision, lowercased. None when the
/// handoff has no such line.
#[must_use]
pub fn early_pass_decision(note: &str) -> Option<Result<String, EarlyLineUnreadable>> {
    let value = labelled(note, "early")?;
    let id = value
        .get(..9)
        .filter(|head| head.eq_ignore_ascii_case("decision "))
        .map(|_| value[9..].trim().trim_end_matches('.'));
    Some(match id {
        Some(id) if crate::date_sources::is_full_id(id) => Ok(id.to_ascii_lowercase()),
        _ => Err(EarlyLineUnreadable),
    })
}

/// Which deployment starts a Check's clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckEnvironment {
    /// A development build, such as this Hive reloaded from its checkout.
    Development,
    /// Production: where the work reaches the people it is for.
    Production,
}

impl CheckEnvironment {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Production => "production",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "development" => Some(Self::Development),
            "production" => Some(Self::Production),
            _ => None,
        }
    }

    /// Whether a deployment recorded on the checked task starts this clock.
    ///
    /// A staging record starts neither (ADR 0213). Production starts at a
    /// record that names production, or at the one that completes the task,
    /// which is how a release tag is recorded. Development starts at any
    /// other record, since production comes after it.
    #[must_use]
    pub fn started_by(self, environment: &str, completes_task: bool) -> bool {
        if crate::deployment_names_staging(environment) {
            return false;
        }
        match self {
            Self::Development => true,
            Self::Production => completes_task || crate::deployment_names_production(environment),
        }
    }
}

/// A Check line read from a handoff.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckRequest {
    pub what: String,
    pub after_seconds: i64,
    pub environment: CheckEnvironment,
    pub pass_when: String,
    /// What only the worker that did the work has, when the Check needs it
    /// (ADR 0282). Without it, any worker of the repository may read it.
    pub stays_because: Option<String>,
}

/// Why a handoff's Check line was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckLineError {
    /// One of the three parts is missing or empty.
    Missing(&'static str),
    /// The After part names no duration or no deployment.
    AfterUnreadable,
    /// The After part is under an hour or over thirty days, and not "at once".
    AfterOutOfRange,
    /// The reading or the bar is longer than the limit.
    TooLong,
    /// The line that keeps the Check with its worker gives no reason, or one
    /// over the limit.
    StaysUnreadable,
}

impl CheckLineError {
    /// What the refusal says, with the form that works.
    #[must_use]
    pub fn message(&self) -> String {
        let why = match self {
            Self::Missing(part) => format!("A Check line needs all three parts, and \"{part}\" is missing."),
            Self::AfterUnreadable => "\"After:\" needs a time and a deployment, such as \"24 hours from the production deployment\".".to_owned(),
            Self::AfterOutOfRange => "\"After:\" must be between an hour and thirty days, or \"at once\" when the bar is a count read at one moment.".to_owned(),
            Self::TooLong => format!("\"Check:\" and \"Pass when:\" may be at most {MAX_CHECK_TEXT_CHARS} characters each."),
            Self::StaysUnreadable => format!("\"Stays with me:\" says what only you have that the check needs, in at most {MAX_CHECK_STAYS_CHARS} characters. Leave it out when another worker of the repository could read the same thing."),
        };
        format!("{why} Write it as:\n{CHECK_LINE_FORM}")
    }
}

/// The value of the first line in `note` that starts with `label` and a
/// colon, ignoring case and leading spaces.
fn labelled<'a>(note: &'a str, label: &str) -> Option<&'a str> {
    note.lines().find_map(|line| {
        let line = line.trim_start();
        let (head, rest) = line.split_once(':')?;
        head.trim().eq_ignore_ascii_case(label).then(|| rest.trim())
    })
}

/// Reads a handoff's Check line (ADR 0222).
///
/// A Check line is there when the note has a "Pass when:" line, or both a
/// "Check:" and an "After:" line. A lone "Check:" line is ordinary text: past
/// handoffs used one for CI results and script names, and none of them is a
/// Check.
///
/// A fourth line, "Stays with me:", is optional. It says what only this worker
/// has, and keeps the Check with it where other workers share the repository
/// (ADR 0282).
///
/// # Errors
/// Refuses a Check line with a part missing, an After that names no time or
/// deployment or falls outside an hour to thirty days, text over the limit, or
/// a "Stays with me:" line with no reason.
pub fn parse_check_line(note: &str) -> Result<Option<CheckRequest>, CheckLineError> {
    let what = labelled(note, "check");
    let after = labelled(note, "after");
    let pass_when = labelled(note, "pass when");
    if pass_when.is_none() && !(what.is_some() && after.is_some()) {
        return Ok(None);
    }
    let what = what
        .filter(|value| !value.is_empty())
        .ok_or(CheckLineError::Missing("Check:"))?;
    let after = after
        .filter(|value| !value.is_empty())
        .ok_or(CheckLineError::Missing("After:"))?;
    let pass_when = pass_when
        .filter(|value| !value.is_empty())
        .ok_or(CheckLineError::Missing("Pass when:"))?;
    if what.chars().count() > MAX_CHECK_TEXT_CHARS
        || pass_when.chars().count() > MAX_CHECK_TEXT_CHARS
    {
        return Err(CheckLineError::TooLong);
    }
    let stays_because = labelled(note, "stays with me");
    if stays_because
        .is_some_and(|why| why.is_empty() || why.chars().count() > MAX_CHECK_STAYS_CHARS)
    {
        return Err(CheckLineError::StaysUnreadable);
    }
    let (after_seconds, environment) = parse_after(after)?;
    Ok(Some(CheckRequest {
        what: what.to_owned(),
        after_seconds,
        environment,
        pass_when: pass_when.to_owned(),
        stays_because: stays_because.map(str::to_owned),
    }))
}

/// The "After:" line a note restates, read as a Check line's After: a Check
/// task whose bar is a count is handed in before its time by restating it as
/// "at once" (ADR 0233). None when the note has no "After:" line.
#[must_use]
pub fn restated_after(note: &str) -> Option<Result<(i64, CheckEnvironment), CheckLineError>> {
    labelled(note, "after").map(parse_after)
}

/// "24 hours from the production deployment", "2d after the development
/// deployment": a number, a unit, and the deployment it counts from. Or "at
/// once from the production deployment", for a bar that is a count read at one
/// moment (ADR 0233).
fn parse_after(after: &str) -> Result<(i64, CheckEnvironment), CheckLineError> {
    let words: Vec<String> = after
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let environment = words.iter().find_map(|word| match word.as_str() {
        "production" | "prod" => Some(CheckEnvironment::Production),
        "development" | "dev" => Some(CheckEnvironment::Development),
        _ => None,
    });
    let environment = environment.ok_or(CheckLineError::AfterUnreadable)?;
    let at_once = words
        .windows(2)
        .any(|pair| pair[0] == "at" && pair[1] == "once");
    let seconds = match (at_once, duration_seconds(&words)) {
        (true, None) => return Ok((CHECK_AT_ONCE_SECONDS, environment)),
        // "At once" with a time as well says two things, and neither is read.
        (true, Some(_)) | (false, None) => return Err(CheckLineError::AfterUnreadable),
        (false, Some(seconds)) => seconds,
    };
    if !(MIN_CHECK_AFTER_SECONDS..=MAX_CHECK_AFTER_SECONDS).contains(&seconds) {
        return Err(CheckLineError::AfterOutOfRange);
    }
    Ok((seconds, environment))
}

/// The first number and unit among `words`, in seconds: "24 hours" or "24h".
fn duration_seconds(words: &[String]) -> Option<i64> {
    let unit_seconds = |unit: &str| match unit {
        "m" | "min" | "mins" | "minute" | "minutes" => Some(60),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(60 * 60),
        "d" | "day" | "days" => Some(24 * 60 * 60),
        "w" | "week" | "weeks" => Some(7 * 24 * 60 * 60),
        _ => None,
    };
    words.iter().enumerate().find_map(|(index, word)| {
        let digits_end = word
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(word.len());
        if digits_end == 0 {
            return None;
        }
        let count: i64 = word[..digits_end].parse().ok()?;
        let unit = if digits_end < word.len() {
            &word[digits_end..]
        } else {
            words.get(index + 1)?.as_str()
        };
        count.checked_mul(unit_seconds(unit)?)
    })
}

/// How a Check came out.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Pass,
    Fail,
}

impl CheckResult {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            _ => None,
        }
    }
}

/// Why a Check task's handoff was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckResultError {
    /// No "Read:" line, or one with no number in it.
    NoReading,
    /// The bar is not quoted as it was filed.
    BarNotQuoted,
    /// No "Result:" line saying pass or fail.
    NoResult,
}

impl CheckResultError {
    /// What the refusal says, with the bar to quote and the form that works.
    #[must_use]
    pub fn message(&self, pass_when: &str) -> String {
        let why = match self {
            Self::NoReading => "A Check closes on what it read: a \"Read:\" line with the numbers.",
            Self::BarNotQuoted => {
                "A Check closes by quoting its bar as it was filed, so a miss cannot be reworded as a pass."
            }
            Self::NoResult => "Say how it came out on a \"Result:\" line: pass or fail.",
        };
        format!("{why} Its bar is: {pass_when}\nWrite it as:\n{CHECK_RESULT_FORM}")
    }
}

/// Case, spacing and a closing full stop do not change a bar.
fn bar_key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_lowercase()
}

/// Reads a Check task's closing handoff against the bar it was filed with
/// (ADR 0222).
///
/// # Errors
/// Refuses a handoff with no reading carrying a number, one that does not
/// quote the bar as filed, or one with no pass or fail.
pub fn parse_check_result(note: &str, pass_when: &str) -> Result<CheckResult, CheckResultError> {
    let reading = labelled(note, "read").filter(|value| value.chars().any(|c| c.is_ascii_digit()));
    if reading.is_none() {
        return Err(CheckResultError::NoReading);
    }
    let quoted =
        labelled(note, "pass when").is_some_and(|value| bar_key(value) == bar_key(pass_when));
    if !quoted {
        return Err(CheckResultError::BarNotQuoted);
    }
    let result = labelled(note, "result").and_then(|value| {
        let word = value
            .split(|character: char| !character.is_ascii_alphabetic())
            .find(|word| !word.is_empty())?
            .to_ascii_lowercase();
        match word.as_str() {
            "pass" | "passed" => Some(CheckResult::Pass),
            "fail" | "failed" => Some(CheckResult::Fail),
            _ => None,
        }
    });
    result.ok_or(CheckResultError::NoResult)
}

/// A Check task's check, as the board shows it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskCheck {
    /// The finished task it checks.
    pub checks_task_id: crate::TaskId,
    pub checks_task_title: String,
    pub what: String,
    pub after_seconds: i64,
    pub environment: CheckEnvironment,
    pub pass_when: String,
    /// When the named deployment was recorded. None until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    /// When it comes back to be read: the deployment plus After.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CheckResult>,
    /// The task a failed check filed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_task_id: Option<crate::TaskId>,
    /// Whether the check still holds its task as the store read it: no result
    /// yet, and its deployment not yet recorded or its time not yet come
    /// (ADR 0222). Derived at each read, never stored.
    #[serde(default)]
    pub holding: bool,
}

#[cfg(test)]
mod tests {
    use super::{
        CHECK_AT_ONCE_SECONDS, CheckEnvironment, CheckLineError, CheckResult, CheckResultError,
        EarlyLineUnreadable, early_pass_decision, parse_check_line, parse_check_result,
        restated_after,
    };

    const BAR: &str = "fewer than 5 refusals an hour across the day";

    #[test]
    fn a_handoff_s_check_line_is_read_in_three_parts() {
        let note = "Merged and reloaded.\n\
             Check: the refusal count in the API log\n\
             After: 24 hours from the production deployment\n\
             Pass when: fewer than 5 refusals an hour across the day";
        let check = parse_check_line(note).unwrap().unwrap();
        assert_eq!(check.what, "the refusal count in the API log");
        assert_eq!(check.after_seconds, 24 * 3600);
        assert_eq!(check.environment, CheckEnvironment::Production);
        assert_eq!(check.pass_when, BAR);

        for (after, seconds, environment) in [
            (
                "2d after the dev deployment",
                2 * 86_400,
                CheckEnvironment::Development,
            ),
            (
                "1 week from the PRODUCTION deployment",
                7 * 86_400,
                CheckEnvironment::Production,
            ),
            (
                "90 minutes from the development deployment",
                5_400,
                CheckEnvironment::Development,
            ),
            ("36h from prod", 36 * 3600, CheckEnvironment::Production),
        ] {
            let note = format!("Check: x\nAfter: {after}\nPass when: y");
            let check = parse_check_line(&note).unwrap().unwrap();
            assert_eq!(
                (check.after_seconds, check.environment),
                (seconds, environment),
                "{after}"
            );
        }
    }

    #[test]
    fn a_count_bar_is_due_at_once_and_says_so_in_words() {
        for (after, environment) in [
            (
                "at once from the development deployment",
                CheckEnvironment::Development,
            ),
            (
                "At once, from the PRODUCTION deployment",
                CheckEnvironment::Production,
            ),
        ] {
            let note = format!("Check: x\nAfter: {after}\nPass when: 0 such tasks");
            let check = parse_check_line(&note).unwrap().unwrap();
            assert_eq!(
                (check.after_seconds, check.environment),
                (CHECK_AT_ONCE_SECONDS, environment),
                "{after}"
            );
        }
        for (after, error) in [
            // Which deployment it counts from is still needed.
            ("at once", CheckLineError::AfterUnreadable),
            // A time as well as "at once" says two things.
            (
                "at once, 24 hours from production",
                CheckLineError::AfterUnreadable,
            ),
            // "Once" alone is not "at once".
            (
                "once a day from production",
                CheckLineError::AfterUnreadable,
            ),
            // Nothing is due at once without saying so.
            ("0 hours from production", CheckLineError::AfterOutOfRange),
        ] {
            let note = format!("Check: x\nAfter: {after}\nPass when: 0 such tasks");
            assert_eq!(parse_check_line(&note), Err(error.clone()), "{after}");
            assert!(error.message().contains("at once"), "{after}");
        }
    }

    #[test]
    fn a_hand_in_restates_its_after_line_only_when_it_has_one() {
        assert_eq!(restated_after("Read: 0 tasks\nResult: pass"), None);
        assert_eq!(
            restated_after("Read: 0 tasks\nAfter: at once from the development deployment"),
            Some(Ok((CHECK_AT_ONCE_SECONDS, CheckEnvironment::Development)))
        );
        assert_eq!(
            restated_after("After: soon"),
            Some(Err(CheckLineError::AfterUnreadable))
        );
    }

    #[test]
    fn a_check_line_may_say_why_it_stays_with_its_worker() {
        let note = |stays: &str| {
            format!("Check: x\nAfter: 1d from production\nPass when: 0 such tasks{stays}")
        };
        let stays = |text: &str| {
            parse_check_line(&note(text)).map(|check| check.and_then(|check| check.stays_because))
        };
        assert_eq!(stays(""), Ok(None));
        assert_eq!(
            stays("\nStays with me: the signed-in browser profile"),
            Ok(Some("the signed-in browser profile".into()))
        );
        let too_long = format!("\nStays with me: {}", "y".repeat(501));
        for refused in ["\nStays with me:", too_long.as_str()] {
            let error = stays(refused).unwrap_err();
            assert_eq!(error, CheckLineError::StaysUnreadable);
            assert!(error.message().contains("what only you have"));
        }
        assert_eq!(
            parse_check_line("Merged. Stays with me: the folder"),
            Ok(None),
            "the line alone is ordinary text"
        );
    }

    #[test]
    fn a_note_without_a_check_line_is_left_alone() {
        for note in [
            "Merged. All four checks passed.",
            // Past handoffs used a lone Check: line for CI results.
            "CHECK: ci.yml run 42 succeeded on 8e4058e",
            "check:nav same slot: 23 destinations, zero broken",
            "After: the merge, I reloaded",
        ] {
            assert_eq!(parse_check_line(note), Ok(None), "{note}");
        }
    }

    #[test]
    fn a_check_line_missing_a_part_or_out_of_range_is_refused_with_the_form() {
        for (note, error) in [
            (
                "Check: x\nAfter: 24h from production",
                CheckLineError::Missing("Pass when:"),
            ),
            ("Pass when: y", CheckLineError::Missing("Check:")),
            ("Check: x\nPass when: y", CheckLineError::Missing("After:")),
            (
                "Check: x\nAfter: tomorrow\nPass when: y",
                CheckLineError::AfterUnreadable,
            ),
            (
                "Check: x\nAfter: 24 hours\nPass when: y",
                CheckLineError::AfterUnreadable,
            ),
            (
                "Check: x\nAfter: 30 minutes from production\nPass when: y",
                CheckLineError::AfterOutOfRange,
            ),
            (
                "Check: x\nAfter: 5 weeks from production\nPass when: y",
                CheckLineError::AfterOutOfRange,
            ),
        ] {
            assert_eq!(parse_check_line(note), Err(error.clone()), "{note}");
            assert!(error.message().contains("Pass when: <the result"), "{note}");
        }
        let long = format!(
            "Check: x\nAfter: 1d from production\nPass when: {}",
            "y".repeat(601)
        );
        assert_eq!(parse_check_line(&long), Err(CheckLineError::TooLong));
    }

    #[test]
    fn a_deployment_starts_the_clock_it_names() {
        let production = CheckEnvironment::Production;
        let development = CheckEnvironment::Development;
        assert!(production.started_by("production (app.example.org)", false));
        // A release tag is recorded as the deployment that completes the task.
        assert!(production.started_by("release", true));
        assert!(!production.started_by("release", false));
        assert!(!production.started_by("this Hive, reloaded from its checkout", false));
        assert!(development.started_by("this Hive, reloaded from its checkout", false));
        assert!(development.started_by("production", true));
        for environment in [production, development] {
            assert!(
                !environment.started_by("staging slot", true),
                "{environment:?}"
            );
        }
    }

    #[test]
    fn a_check_closes_only_by_quoting_its_bar_beside_its_numbers() {
        let pass = "Read: 3 refusals an hour at most, 41 in 24 hours\n\
             Pass when: Fewer than 5 refusals an hour across the day.\n\
             Result: pass";
        assert_eq!(parse_check_result(pass, BAR), Ok(CheckResult::Pass));
        let fail = "Read: 9 refusals in the 14:00 hour\nPass when: fewer than 5 refusals an hour across the day\nResult: FAILED";
        assert_eq!(parse_check_result(fail, BAR), Ok(CheckResult::Fail));

        for (note, error) in [
            (
                "Pass when: fewer than 5 refusals an hour across the day\nResult: pass",
                CheckResultError::NoReading,
            ),
            (
                "Read: looked fine\nPass when: fewer than 5 refusals an hour across the day\nResult: pass",
                CheckResultError::NoReading,
            ),
            // Reworded bar: "fewer than 10" is not the bar it was filed with.
            (
                "Read: 9 an hour\nPass when: fewer than 10 refusals an hour\nResult: pass",
                CheckResultError::BarNotQuoted,
            ),
            (
                "Read: 3 an hour\nPass when: fewer than 5 refusals an hour across the day\nResult: mostly",
                CheckResultError::NoResult,
            ),
        ] {
            assert_eq!(parse_check_result(note, BAR), Err(error.clone()), "{note}");
            assert!(error.message(BAR).contains(BAR), "{note}");
        }
    }

    #[test]
    fn an_early_pass_names_one_whole_decision() {
        let id = "0190F1D2-3C4B-7A5E-8F60-112233445566";
        let note = format!("Read: 0 misses in 21 hours\nEarly: Decision {id}.\nResult: pass");
        assert_eq!(
            early_pass_decision(&note),
            Some(Ok(id.to_ascii_lowercase()))
        );
        assert_eq!(early_pass_decision("Read: 0\nResult: pass"), None);
        // A prefix could match more than one record; a message is not a card.
        for line in [
            "Early: decision 0190f1d2-3c4b",
            "Early: message 0190f1d2-3c4b-7a5e-8f60-112233445566",
            "Early: the operator said so",
        ] {
            assert_eq!(
                early_pass_decision(line),
                Some(Err(EarlyLineUnreadable)),
                "{line}"
            );
        }
    }
}
