//! The date a parked task's release waits for (ADR 0293).
//!
//! Queen parks finished work in Awaiting release and sometimes writes that it
//! ships only after a date, such as a launch. In words, nothing acted on it:
//! nobody was told when the date came, and merged work was chased before it.
//! A "Held until:" line records it, as "Blocked until:" does for a block.

use crate::{MAX_WAIT_SECONDS, MIN_WAIT_SECONDS, parse_rfc3339_seconds};

/// How a park names the date its release waits for, said once so every
/// refusal teaches the same.
pub const RELEASE_DATE_FORMAT: &str = "Held until: <UTC time, e.g. 2026-12-22T05:00:00Z>\n\
     Source: <who set the date, e.g. decision <id>, or the words that name it>";

/// The longest Source a release date keeps, in characters.
pub const MAX_RELEASE_DATE_SOURCE_CHARS: usize = 300;

/// The date a release waits for, as a park names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseDate {
    /// Unix seconds.
    pub until: i64,
    /// Who set the date, as the Source line says it. The notice quotes it.
    pub source: Option<String>,
}

/// Why a park's "Held until:" line was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReleaseDateError {
    UnreadableTime(String),
    TimeOutOfRange,
    SourceTooLong,
}

impl std::fmt::Display for ReleaseDateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let problem = match self {
            Self::UnreadableTime(value) => {
                format!("\"{value}\" is not a UTC time like 2026-12-22T05:00:00Z.")
            }
            Self::TimeOutOfRange => {
                "The date a release is held until must be between one hour and 30 days ahead."
                    .to_owned()
            }
            Self::SourceTooLong => format!(
                "The Source line is longer than {MAX_RELEASE_DATE_SOURCE_CHARS} characters."
            ),
        };
        write!(formatter, "{problem}\n\n{RELEASE_DATE_FORMAT}")
    }
}

impl std::error::Error for ReleaseDateError {}

/// Reads the date a park note holds its release until, if it names one.
///
/// # Errors
/// Refuses a "Held until:" line that is not a UTC time between an hour and
/// 30 days ahead, and a Source line too long to keep.
pub fn parse_release_date(note: &str, now: i64) -> Result<Option<ReleaseDate>, ReleaseDateError> {
    let Some(value) = line_value(note, "Held until:") else {
        return Ok(None);
    };
    let until = parse_rfc3339_seconds(value)
        .ok_or_else(|| ReleaseDateError::UnreadableTime(value.to_owned()))?;
    let ahead = until - now;
    if !(MIN_WAIT_SECONDS..=MAX_WAIT_SECONDS).contains(&ahead) {
        return Err(ReleaseDateError::TimeOutOfRange);
    }
    let source = line_value(note, "Source:").map(str::to_owned);
    if source
        .as_ref()
        .is_some_and(|source| source.chars().count() > MAX_RELEASE_DATE_SOURCE_CHARS)
    {
        return Err(ReleaseDateError::SourceTooLong);
    }
    Ok(Some(ReleaseDate { until, source }))
}

/// The rest of the first line that starts with `key`, ignoring case.
fn line_value<'a>(note: &'a str, key: &str) -> Option<&'a str> {
    note.lines()
        .find_map(|line| {
            let line = line.trim();
            line.get(..key.len())
                .filter(|head| head.eq_ignore_ascii_case(key))
                .map(|_| line[key.len()..].trim())
        })
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_120_000; // 2026-12-13T00:00:00Z

    #[test]
    fn a_park_names_the_date_its_release_waits_for_on_a_line_of_its_own() {
        let note = "Accepted as built, not merged.\n\
                    Held until: 2026-12-22T05:00:00Z\n\
                    Source: decision 0199aaaa-0000-7000-8000-000000000001";
        let date = parse_release_date(note, NOW).unwrap().unwrap();
        assert_eq!(
            date.until,
            parse_rfc3339_seconds("2026-12-22T05:00:00Z").unwrap()
        );
        assert_eq!(
            date.source.as_deref(),
            Some("decision 0199aaaa-0000-7000-8000-000000000001")
        );
        let unsourced = parse_release_date("held until: 2026-12-22T05:00:00Z", NOW)
            .unwrap()
            .unwrap();
        assert_eq!(unsourced.source, None, "a Source line is not required");
        for prose in [
            "No merge or publish before go-live, Tue Dec 22.",
            "stays a draft until after go-live, 2026-12-22.",
            "Blocked until: 2026-12-22T05:00:00Z",
        ] {
            assert_eq!(parse_release_date(prose, NOW), Ok(None), "{prose}");
        }
    }

    #[test]
    fn a_held_until_line_swarm_cannot_act_on_is_refused_with_the_form() {
        for (note, expected) in [
            (
                "Held until: Dec 22",
                ReleaseDateError::UnreadableTime("Dec 22".to_owned()),
            ),
            (
                "Held until: 2026-12-13T00:30:00Z",
                ReleaseDateError::TimeOutOfRange,
            ),
            (
                "Held until: 2027-02-01T00:00:00Z",
                ReleaseDateError::TimeOutOfRange,
            ),
        ] {
            let refused = parse_release_date(note, NOW).unwrap_err();
            assert_eq!(refused, expected, "{note}");
            assert!(refused.to_string().contains("Held until: <UTC time"));
        }
        let long = format!(
            "Held until: 2026-12-22T05:00:00Z\nSource: {}",
            "x".repeat(MAX_RELEASE_DATE_SOURCE_CHARS + 1)
        );
        assert_eq!(
            parse_release_date(&long, NOW),
            Err(ReleaseDateError::SourceTooLong)
        );
    }
}
