//! Follow-up checks: the reading after a fix ships, kept with the work it
//! reads (ADR 0222, ADR 0324).
//!
//! Finished work closes. What is left of it, "watch it run for a day", is read
//! from the handoff's Check line and kept with that task, not filed as another.
//! Its clock starts when the named deployment is recorded, and when it is due
//! Swarm gives it to a free worker of the repository as a short read. The
//! answer quotes the bar it was written with beside the numbers read, so a
//! miss cannot be reworded as a pass. Only a failed check makes a task.
//!
//! A bar that is a count read at one moment, such as "0 such tasks", needs no
//! time to run: its Check line says "at once", and it is due when its
//! deployment is recorded (ADR 0233).
//!
//! A bar that has broken cannot pass, so a fail is recorded once the check has
//! started, without waiting out its window. A pass before its time is the
//! operator's call, on a card on the task it checks (ADR 0235).

use std::{fmt, str::FromStr};

use uuid::Uuid;

use serde::{Deserialize, Serialize};

use crate::TaskId;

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

/// The longest an answer to a check may be, in characters.
pub const MAX_CHECK_READING_CHARS: usize = 2000;

/// What a handoff writes to have its work checked later.
pub const CHECK_LINE_FORM: &str = "Check: <what to read>\n\
     After: <how long, or \"at once\" for a count> from the <development|production> deployment\n\
     Pass when: <the result that counts as the fix working>\n\
     Stays with me: <optional: what only you have that reading it needs>";

/// What closes a waiting task into a check kept with the finished task whose
/// work it watches (ADR 0359).
pub const KEPT_CHECK_FORM: &str = "Kept as check on: <full id of the finished task>\n\
     Check: <what to read>\n\
     Due: <UTC time, such as 2027-01-07T15:00:00Z, or \"at once\">\n\
     Pass when: <the result that counts as it having happened>\n\
     Stays with <worker's name>: <optional: what only they have that reading it needs>";

/// The line that says a closing keeps a check.
pub const KEPT_CHECK_LABEL: &str = "kept as check on:";

/// A check's own id. One that was a Check task keeps that task's id, so a
/// note that names it still finds it (ADR 0324).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CheckId(Uuid);

impl CheckId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for CheckId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for CheckId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for CheckId {
    type Err = uuid::Error;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(value).map(Self)
    }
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

/// A check a waiting task closes into, read from the closing's note
/// (ADR 0359). Its date is a time, because the work it reads has shipped.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatedCheckRequest {
    /// The finished task the check is kept with.
    pub checks_task_id: TaskId,
    pub what: String,
    pub due_at: i64,
    pub pass_when: String,
    /// The one worker that can read it, by name, and what only they have.
    pub stays_with: Option<(String, String)>,
}

/// Why a closing's check was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DatedCheckError {
    /// The line names no full task id.
    TaskUnreadable,
    /// A part is missing or empty.
    Missing(&'static str),
    /// The Due part is no UTC time and not "at once".
    DueUnreadable,
    /// The Due part has passed, or is over thirty days ahead.
    DueOutOfRange,
    /// The reading or the bar is longer than the limit.
    TooLong,
    /// The line that gives it to one worker names none, or gives no reason.
    StaysUnreadable,
}

impl DatedCheckError {
    /// What the refusal says, with the form that works.
    #[must_use]
    pub fn message(&self) -> String {
        let why = match self {
            Self::TaskUnreadable => "\"Kept as check on:\" holds only the full id of the finished task the check reads.".to_owned(),
            Self::Missing(part) => format!("A kept check needs \"{part}\"."),
            Self::DueUnreadable => "\"Due:\" needs a UTC time such as 2027-01-07T15:00:00Z, or \"at once\".".to_owned(),
            Self::DueOutOfRange => "\"Due:\" must be ahead, by thirty days at most. Write \"at once\" for one that can be read now. One that has to wait longer is read then and put back with the result \"later\".".to_owned(),
            Self::TooLong => format!("\"Check:\" and \"Pass when:\" may be at most {MAX_CHECK_TEXT_CHARS} characters each."),
            Self::StaysUnreadable => format!("\"Stays with <worker's name>:\" names the worker and says what only they have that the check needs, in at most {MAX_CHECK_STAYS_CHARS} characters. Leave it out when any worker of the repository could read it."),
        };
        format!("{why} Write it as:\n{KEPT_CHECK_FORM}")
    }
}

/// Reads the check a waiting task's closing keeps, when its note has a "Kept
/// as check on:" line (ADR 0359).
///
/// # Errors
/// Refuses one that names no full task id, lacks a part, names a time that is
/// past or over thirty days ahead, is over the limits, or gives it to a worker
/// without a name or a reason.
pub fn parse_dated_check(
    note: &str,
    now: i64,
) -> Result<Option<DatedCheckRequest>, DatedCheckError> {
    let Some(checked) = labelled(note, KEPT_CHECK_LABEL.trim_end_matches(':')) else {
        return Ok(None);
    };
    let checks_task_id = TaskId::from_str(checked.trim_end_matches('.'))
        .map_err(|_| DatedCheckError::TaskUnreadable)?;
    let part = |label: &str, named: &'static str| {
        labelled(note, label)
            .filter(|value| !value.is_empty())
            .ok_or(DatedCheckError::Missing(named))
    };
    let what = part("check", "Check:")?;
    let due = part("due", "Due:")?;
    let pass_when = part("pass when", "Pass when:")?;
    if [what, pass_when]
        .iter()
        .any(|text| text.chars().count() > MAX_CHECK_TEXT_CHARS)
    {
        return Err(DatedCheckError::TooLong);
    }
    let due_at = if due.trim_end_matches('.').eq_ignore_ascii_case("at once") {
        now
    } else {
        let at = crate::parse_rfc3339_seconds(due).ok_or(DatedCheckError::DueUnreadable)?;
        if !(now..=now + MAX_CHECK_AFTER_SECONDS).contains(&at) {
            return Err(DatedCheckError::DueOutOfRange);
        }
        at
    };
    Ok(Some(DatedCheckRequest {
        checks_task_id,
        what: what.to_owned(),
        due_at,
        pass_when: pass_when.to_owned(),
        stays_with: named_reader(note)?,
    }))
}

/// "Stays with Petal: its signed-in browser": the worker and why. "me" names
/// nobody here, since whoever closes the task does not read its check.
fn named_reader(note: &str) -> Result<Option<(String, String)>, DatedCheckError> {
    const LABEL: &str = "stays with";
    let Some(rest) = note.lines().find_map(|line| {
        let line = line.trim();
        line.get(..LABEL.len())
            .filter(|head| head.eq_ignore_ascii_case(LABEL))
            .map(|_| &line[LABEL.len()..])
    }) else {
        return Ok(None);
    };
    let (name, why) = rest.split_once(':').unwrap_or((rest, ""));
    let (name, why) = (name.trim(), why.trim());
    if name.is_empty()
        || name.eq_ignore_ascii_case("me")
        || why.is_empty()
        || why.chars().count() > MAX_CHECK_STAYS_CHARS
    {
        return Err(DatedCheckError::StaysUnreadable);
    }
    Ok(Some((name.to_owned(), why.to_owned())))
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

/// How a check came out.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Pass,
    Fail,
    /// Reading it took more than a read, so it became one task.
    Task,
    /// Nothing is left to read: its work was abandoned, or Queen closed it.
    Dropped,
}

impl CheckResult {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Task => "task",
            Self::Dropped => "dropped",
        }
    }
}

/// Why a pass may be recorded before its check is due.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EarlyPass {
    /// Its bar is a count read at one moment, filed with a time (ADR 0233).
    Count,
    /// The operator ruled that it has read enough, on a card on the task it
    /// checks (ADR 0235). The card's full id.
    Operator(String),
}

impl EarlyPass {
    /// Reads "at once", or "decision <full id>". None when it is neither.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().trim_end_matches('.');
        if value.eq_ignore_ascii_case("at once") {
            return Some(Self::Count);
        }
        let id = value
            .get(..9)
            .filter(|head| head.eq_ignore_ascii_case("decision "))
            .map(|_| value[9..].trim())?;
        crate::date_sources::is_full_id(id).then(|| Self::Operator(id.to_ascii_lowercase()))
    }
}

/// What whoever read a check answers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CheckAnswer {
    Pass {
        early: Option<EarlyPass>,
    },
    Fail,
    /// It cannot be read yet, so it comes back at this time, in unix seconds.
    Later {
        again_at: i64,
    },
    /// It takes more than a read: a change, a sign-in, somebody's answer.
    NeedsWork,
    /// Nothing is left to read. Queen's to say.
    Dropped,
}

/// An answer to a check, with the words that carry it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckReport {
    pub answer: CheckAnswer,
    /// What was read, with its numbers; or why it was not.
    pub read: String,
    /// The bar, quoted as it was written. A pass or a fail needs it.
    pub pass_when: Option<String>,
}

/// Why an answer to a check was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckReportError {
    /// Nothing was said, or a pass or fail with no number in it.
    NoReading,
    /// Longer than the limit.
    TooLong,
    /// The bar is not quoted as it was written.
    BarNotQuoted,
    /// It comes back under an hour or over thirty days from now.
    AgainOutOfRange,
}

impl CheckReportError {
    /// What the refusal says, with the bar to quote.
    #[must_use]
    pub fn message(self, pass_when: &str) -> String {
        match self {
            Self::NoReading => "Say what you read, with its numbers. An answer that is not a pass or a fail says why instead.".to_owned(),
            Self::TooLong => format!("Say it in at most {MAX_CHECK_READING_CHARS} characters."),
            Self::BarNotQuoted => format!(
                "Quote the bar as it was written, so a miss cannot be reworded as a pass. It is: {pass_when}"
            ),
            Self::AgainOutOfRange => "A check comes back between an hour and thirty days from now.".to_owned(),
        }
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

impl CheckReport {
    /// Reads the answer against the bar it was written with, at `now`.
    ///
    /// # Errors
    /// Refuses a pass or a fail with no number read or whose bar is not quoted
    /// as written, an answer that says nothing or too much, and a return
    /// outside an hour to thirty days.
    pub fn confirm(&self, pass_when: &str, now: i64) -> Result<(), CheckReportError> {
        let read = self.read.trim();
        if read.is_empty() {
            return Err(CheckReportError::NoReading);
        }
        if read.chars().count() > MAX_CHECK_READING_CHARS {
            return Err(CheckReportError::TooLong);
        }
        match self.answer {
            CheckAnswer::Pass { .. } | CheckAnswer::Fail => {
                if !read.chars().any(|character| character.is_ascii_digit()) {
                    return Err(CheckReportError::NoReading);
                }
                let quoted = self
                    .pass_when
                    .as_deref()
                    .is_some_and(|bar| bar_key(bar) == bar_key(pass_when));
                quoted.then_some(()).ok_or(CheckReportError::BarNotQuoted)
            }
            CheckAnswer::Later { again_at } => (MIN_CHECK_AFTER_SECONDS..=MAX_CHECK_AFTER_SECONDS)
                .contains(&again_at.saturating_sub(now))
                .then_some(())
                .ok_or(CheckReportError::AgainOutOfRange),
            CheckAnswer::NeedsWork | CheckAnswer::Dropped => Ok(()),
        }
    }
}

/// A check, as the task it belongs to shows it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskCheck {
    pub id: CheckId,
    /// The task it reads the work of.
    pub checks_task_id: crate::TaskId,
    pub checks_task_title: String,
    pub what: String,
    pub after_seconds: i64,
    pub environment: CheckEnvironment,
    pub pass_when: String,
    /// The one worker that can read it, when only one can (ADR 0282).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays_with: Option<crate::WorkerId>,
    /// When the named deployment went live. None until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    /// When it is due to be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at: Option<i64>,
    /// The worker Swarm has given it to, until it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with_worker: Option<crate::WorkerId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CheckResult>,
    /// What was read, or why it was not. One that is to be read again carries
    /// what was last said of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<i64>,
    /// The task it filed: a failed check's, or the one it became.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_task_id: Option<crate::TaskId>,
}

#[cfg(test)]
mod tests {
    use super::{
        CHECK_AT_ONCE_SECONDS, CheckAnswer, CheckEnvironment, CheckLineError, CheckReport,
        CheckReportError, EarlyPass, parse_check_line,
    };

    const BAR: &str = "fewer than 5 refusals an hour across the day";

    const KEPT: &str = "Nobody has made one yet.\n\
        Kept as check on: 0199aaaa-0000-7000-8000-000000000001.\n\
        Check: the first payment for several months, in Past receipts\n\
        Due: 2026-12-20T15:00:00Z\n\
        Pass when: every line names its month";
    const KEPT_NOW: i64 = 1_797_120_000; // 2026-12-13T00:00:00Z

    #[test]
    fn a_closing_names_the_check_it_keeps() {
        let read = |note: &str| super::parse_dated_check(note, KEPT_NOW);
        let kept = read(KEPT).unwrap().unwrap();
        assert_eq!(
            kept.checks_task_id.to_string(),
            "0199aaaa-0000-7000-8000-000000000001"
        );
        assert_eq!(kept.due_at, KEPT_NOW + 7 * 86_400 + 15 * 3_600);
        assert_eq!(kept.pass_when, "every line names its month");
        assert_eq!(kept.stays_with, None);

        let at_once = read(&KEPT.replace("2026-12-20T15:00:00Z", "At once")).unwrap();
        assert_eq!(at_once.unwrap().due_at, KEPT_NOW);
        let hers = read(&format!("{KEPT}\nStays with Petal Web: its signed-in page")).unwrap();
        assert_eq!(
            hers.unwrap().stays_with,
            Some(("Petal Web".to_owned(), "its signed-in page".to_owned()))
        );
        assert_eq!(read("Carried by: that one\nCheck: it").unwrap(), None);
    }

    #[test]
    fn a_kept_check_written_wrongly_says_what_is_wrong() {
        use super::DatedCheckError as Wrong;
        for (from, to, error) in [
            ("-000000000001", "", Wrong::TaskUnreadable),
            ("Check: the", "It: the", Wrong::Missing("Check:")),
            ("Due: 2026", "On: 2026", Wrong::Missing("Due:")),
            (
                "Pass when: every line names its month",
                "Pass when:",
                Wrong::Missing("Pass when:"),
            ),
            ("2026-12-20T15:00:00Z", "next week", Wrong::DueUnreadable),
            (
                "2026-12-20T15:00:00Z",
                "2026-12-12T15:00:00Z",
                Wrong::DueOutOfRange,
            ),
            (
                "2026-12-20T15:00:00Z",
                "2027-01-13T00:00:00Z",
                Wrong::DueOutOfRange,
            ),
            (
                "names its month",
                "names its month\nStays with me: my page",
                Wrong::StaysUnreadable,
            ),
            (
                "names its month",
                "names its month\nStays with Petal",
                Wrong::StaysUnreadable,
            ),
        ] {
            let note = KEPT.replace(from, to);
            assert_ne!(note, KEPT);
            let found = super::parse_dated_check(&note, KEPT_NOW).unwrap_err();
            assert_eq!(found, error, "{note}");
            assert!(found.message().contains("Kept as check on:"));
        }
    }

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

    const NOW: i64 = 1_000_000;

    fn report(answer: CheckAnswer, read: &str, pass_when: Option<&str>) -> CheckReport {
        CheckReport {
            answer,
            read: read.to_owned(),
            pass_when: pass_when.map(str::to_owned),
        }
    }

    #[test]
    fn a_check_closes_only_by_quoting_its_bar_beside_its_numbers() {
        let pass = || CheckAnswer::Pass { early: None };
        let read = "3 refusals an hour at most, 41 in 24 hours";
        let same_bar = "Fewer than 5 refusals an hour  across the day.";
        for answer in [pass(), CheckAnswer::Fail] {
            assert_eq!(
                report(answer, read, Some(same_bar)).confirm(BAR, NOW),
                Ok(())
            );
        }
        for (read, pass_when, error) in [
            ("looked fine", Some(BAR), CheckReportError::NoReading),
            ("  ", Some(BAR), CheckReportError::NoReading),
            // Reworded bar: "fewer than 10" is not the bar it was written with.
            (
                "9 an hour",
                Some("fewer than 10 refusals an hour"),
                CheckReportError::BarNotQuoted,
            ),
            ("9 an hour", None, CheckReportError::BarNotQuoted),
        ] {
            assert_eq!(
                report(pass(), read, pass_when).confirm(BAR, NOW),
                Err(error),
                "{read}"
            );
        }
        assert!(CheckReportError::BarNotQuoted.message(BAR).contains(BAR));
    }

    #[test]
    fn an_answer_that_is_not_a_reading_says_why_and_quotes_nothing() {
        for answer in [
            CheckAnswer::NeedsWork,
            CheckAnswer::Dropped,
            CheckAnswer::Later {
                again_at: NOW + 3_600,
            },
        ] {
            assert_eq!(
                report(answer.clone(), "the page needs a sign-in", None).confirm(BAR, NOW),
                Ok(())
            );
            assert_eq!(
                report(answer, "", None).confirm(BAR, NOW),
                Err(CheckReportError::NoReading)
            );
        }
        for again_at in [NOW - 1, NOW + 3_599, NOW + 31 * 86_400] {
            assert_eq!(
                report(CheckAnswer::Later { again_at }, "too few yet", None).confirm(BAR, NOW),
                Err(CheckReportError::AgainOutOfRange),
                "{again_at}"
            );
        }
    }

    #[test]
    fn an_early_pass_is_a_count_or_names_one_whole_decision() {
        let id = "0190F1D2-3C4B-7A5E-8F60-112233445566";
        assert_eq!(
            EarlyPass::parse(&format!("Decision {id}.")),
            Some(EarlyPass::Operator(id.to_ascii_lowercase()))
        );
        assert_eq!(EarlyPass::parse(" At once"), Some(EarlyPass::Count));
        // A prefix could match more than one record; a message is not a card.
        for said in [
            "decision 0190f1d2-3c4b",
            "message 0190f1d2-3c4b-7a5e-8f60-112233445566",
            "the operator said so",
            "",
        ] {
            assert_eq!(EarlyPass::parse(said), None, "{said}");
        }
    }
}
