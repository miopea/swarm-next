//! When a task is due and who it affects (ADR 0263).
//!
//! Both are facts the ranking of Ready work reads (ADR 0262). Whoever files or
//! works on a task proposes them, and they decide nothing until Queen or the
//! operator confirms them.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::TaskPriority;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A calendar day, in the operator's own time zone. Days compare in order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(into = "String")]
pub struct TaskDueDate {
    year: u16,
    month: u8,
    day: u8,
}

impl TaskDueDate {
    /// A day that exists, from 1900 to 9999.
    #[must_use]
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        ((1900..=9999).contains(&year) && (1..=days).contains(&day)).then_some(Self {
            year,
            month,
            day,
        })
    }

    /// The day as a row shows it, such as "Dec 15". Another year is named.
    #[must_use]
    pub fn label(self, today: Self) -> String {
        let month = MONTHS[usize::from(self.month) - 1];
        if self.year == today.year {
            format!("{month} {}", self.day)
        } else {
            format!("{month} {} {}", self.day, self.year)
        }
    }
}

impl fmt::Display for TaskDueDate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}",
            self.year, self.month, self.day
        )
    }
}

impl From<TaskDueDate> for String {
    fn from(date: TaskDueDate) -> Self {
        date.to_string()
    }
}

/// What a due date that cannot be read is answered with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotADueDate;

impl fmt::Display for NotADueDate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a due date is one day, written as YYYY-MM-DD")
    }
}

impl std::error::Error for NotADueDate {}

impl FromStr for TaskDueDate {
    type Err = NotADueDate;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let digits = |range: std::ops::Range<usize>| {
            value
                .get(range)
                .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|part| part.parse::<u16>().ok())
        };
        let parts =
            (value.len() == 10 && value.get(4..5) == Some("-") && value.get(7..8) == Some("-"))
                .then(|| Some((digits(0..4)?, digits(5..7)?, digits(8..10)?)))
                .flatten();
        parts
            .and_then(|(year, month, day)| {
                Self::new(year, u8::try_from(month).ok()?, u8::try_from(day).ok()?)
            })
            .ok_or(NotADueDate)
    }
}

impl<'de> Deserialize<'de> for TaskDueDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Who a task matters to.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskImpact {
    /// People are met by something broken or wrong now.
    BrokenNow,
    Security,
    /// A launch with a date needs it. The date is the due date.
    DatedLaunch,
    Improvement,
    TidyUp,
}

impl TaskImpact {
    /// Whether it goes with urgent work, whatever its priority says.
    #[must_use]
    pub const fn is_urgent(self) -> bool {
        matches!(self, Self::BrokenNow | Self::Security)
    }

    /// As a row and a history line say it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::BrokenNow => "broken for people now",
            Self::Security => "a security risk",
            Self::DatedLaunch => "needed for a launch",
            Self::Improvement => "an improvement",
            Self::TidyUp => "tidying up",
        }
    }

    /// As it is stored and as the tools take it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::BrokenNow => "broken_now",
            Self::Security => "security",
            Self::DatedLaunch => "dated_launch",
            Self::Improvement => "improvement",
            Self::TidyUp => "tidy_up",
        }
    }

    pub const ALL: [Self; 5] = [
        Self::BrokenNow,
        Self::Security,
        Self::DatedLaunch,
        Self::Improvement,
        Self::TidyUp,
    ];

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|impact| impact.name() == name)
    }
}

/// A due date, an impact or both, that somebody proposed and nobody has
/// confirmed. A fact left out is not proposed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProposedImportance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<TaskDueDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact: Option<TaskImpact>,
    /// What shows it.
    pub reason: String,
}

/// What to do with a fact that can be left alone, set or cleared. Absent in
/// JSON leaves it, `null` clears it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FactChange<T> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<T> FactChange<T> {
    #[must_use]
    pub const fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }

    /// The fact after the change.
    #[must_use]
    pub fn apply(self, was: Option<T>) -> Option<T> {
        match self {
            Self::Keep => was,
            Self::Clear => None,
            Self::Set(value) => Some(value),
        }
    }
}

impl<T: Serialize> Serialize for FactChange<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Set(value) => value.serialize(serializer),
            Self::Keep | Self::Clear => serializer.serialize_none(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FactChange<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::deserialize(deserializer)?.map_or(Self::Clear, Self::Set))
    }
}

/// A correction of how important a task is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
pub struct ImportanceChange {
    #[serde(default)]
    pub priority: Option<TaskPriority>,
    #[serde(default)]
    pub due_on: FactChange<TaskDueDate>,
    #[serde(default)]
    pub impact: FactChange<TaskImpact>,
}

impl ImportanceChange {
    /// Whether it changes nothing at all.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.priority.is_none() && self.due_on.is_keep() && self.impact.is_keep()
    }
}

/// What a task's record says about its due date and who it affects.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskImportance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<TaskDueDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact: Option<TaskImpact>,
    /// What somebody proposed and nobody has confirmed. It decides nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed: Option<StandingProposal>,
}

/// A proposal, with who made it and when.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StandingProposal {
    #[serde(flatten)]
    pub facts: ProposedImportance,
    /// The proposer's name. `None` when the operator's own record made it.
    #[serde(default)]
    pub by: Option<String>,
    pub at: i64,
}

/// The two facts in words: "due 2026-12-15, broken for people now".
#[must_use]
pub fn importance_in_words(due_on: Option<TaskDueDate>, impact: Option<TaskImpact>) -> String {
    [
        due_on.map(|date| format!("due {date}")),
        impact.map(|impact| impact.label().to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(value: &str) -> TaskDueDate {
        value.parse().unwrap()
    }

    #[test]
    fn a_due_date_is_a_day_that_exists() {
        assert_eq!(day("2026-12-15").to_string(), "2026-12-15");
        assert_eq!(day("2028-02-29").to_string(), "2028-02-29");
        for wrong in [
            "",
            "soon",
            "2026-13-01",
            "2026-02-29",
            "2100-02-29",
            "2026-00-10",
            "2026-11-31",
            "26-12-15",
            "2026-12-15T00:00:00Z",
            "2026/12/15",
            "+026-12-15",
        ] {
            assert_eq!(wrong.parse::<TaskDueDate>(), Err(NotADueDate), "{wrong}");
        }
        assert!(day("2026-12-31") < day("2027-01-01"));
    }

    #[test]
    fn a_day_reads_short_and_names_another_year() {
        let today = day("2026-12-12");
        assert_eq!(day("2026-12-15").label(today), "Dec 15");
        assert_eq!(day("2027-01-05").label(today), "Jan 5 2027");
    }

    /// The difference between "leave it" and "take it away", which a plain
    /// option cannot say.
    #[test]
    fn a_change_leaves_clears_or_sets_a_fact() {
        let read = |json: &str| serde_json::from_str::<ImportanceChange>(json).unwrap();
        let was = Some(day("2026-12-15"));
        assert!(read("{}").is_empty());
        assert_eq!(read("{}").due_on.apply(was), was);
        assert_eq!(read(r#"{"due_on": null}"#).due_on.apply(was), None);
        assert_eq!(
            read(r#"{"due_on": "2026-12-20"}"#).due_on.apply(was),
            Some(day("2026-12-20"))
        );
        assert!(serde_json::from_str::<ImportanceChange>(r#"{"due_on": "Friday"}"#).is_err());
    }

    #[test]
    fn every_impact_is_stored_under_the_name_it_is_sent_as() {
        for impact in TaskImpact::ALL {
            assert_eq!(serde_json::to_value(impact).unwrap(), impact.name());
            assert_eq!(TaskImpact::from_name(impact.name()), Some(impact));
        }
        assert_eq!(TaskImpact::from_name("urgent"), None);
    }
}
