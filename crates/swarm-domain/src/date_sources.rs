//! Where a date hold comes from (ADR 0223).
//!
//! A date on a task is there because someone assigned it: the operator, in a
//! decision, Queen, in a message on the task, or the task's own words. A
//! worker does not give itself one. Work it would have dated stays Ready, or
//! is finished and handed off with a Check line (ADR 0222).

/// The forms a Source line takes, said once so every refusal teaches the same.
pub const DATE_SOURCE_FORM: &str = "Source: decision <id of a resolved operator decision on this task>\n\
     Source: message <id of Queen's or the operator's message on this task>\n\
     Source: task text \"<the task's own words naming the date, such as not before Dec 16>\"";

/// The longest quote of a task's text a Source line may carry.
pub const MAX_DATE_SOURCE_QUOTE_CHARS: usize = 300;

/// Who a date hold cites as having set it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DateSource {
    /// A resolved operator decision, by id.
    Decision(String),
    /// A message from Queen or the operator on the task, by id.
    Message(String),
    /// The task's own words naming the date.
    TaskText(String),
}

/// Why a date hold's Source line was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateSourceError {
    Missing,
    Unreadable,
    QuoteNamesNoDate,
}

impl DateSourceError {
    /// The refusal, with what to do instead and the forms that work.
    #[must_use]
    pub fn message(self) -> String {
        let why = match self {
            Self::Missing => "A date hold must say who set it.",
            Self::Unreadable => "The Source line is not one Swarm can read.",
            Self::QuoteNamesNoDate => "The quoted task text names no date.",
        };
        format!("{why} {}", date_source_advice())
    }
}

/// What a refused date hold can do instead, and the Source forms.
#[must_use]
pub fn date_source_advice() -> String {
    format!(
        "A worker does not give itself a date (ADR 0223). If the work can go on, leave it \
         Ready. If it is finished and only needs watching, hand it off with a Check line. If \
         someone did set the date, add one of these under \"Blocked until:\":\n{DATE_SOURCE_FORM}"
    )
}

/// Whether a Blocked note holds the task to a date: a "Blocked until:" line.
#[must_use]
pub fn names_a_date_hold(note: &str) -> bool {
    note.lines()
        .any(|line| line.trim_start().starts_with("Blocked until:"))
}

/// Reads the Source line a date hold cites.
///
/// # Errors
/// Refuses a note with no Source line, one Swarm cannot read, and a quote of
/// the task's text with no digit in it, which cannot name a date.
pub fn parse_date_source(note: &str) -> Result<DateSource, DateSourceError> {
    let value = note
        .lines()
        .find_map(|line| {
            let line = line.trim();
            line.get(..7)
                .filter(|head| head.eq_ignore_ascii_case("source:"))
                .map(|_| line[7..].trim())
        })
        .ok_or(DateSourceError::Missing)?;
    let lower = value.to_ascii_lowercase();
    for (prefix, make) in [
        (
            "decision ",
            DateSource::Decision as fn(String) -> DateSource,
        ),
        ("queen message ", DateSource::Message),
        ("operator message ", DateSource::Message),
        ("message ", DateSource::Message),
    ] {
        if lower.starts_with(prefix) {
            let id = value[prefix.len()..].trim().trim_end_matches('.');
            return if is_full_id(id) {
                Ok(make(id.to_ascii_lowercase()))
            } else {
                Err(DateSourceError::Unreadable)
            };
        }
    }
    if lower.starts_with("task text ") {
        let quote =
            unquote(value["task text ".len()..].trim()).ok_or(DateSourceError::Unreadable)?;
        if quote.chars().count() > MAX_DATE_SOURCE_QUOTE_CHARS {
            return Err(DateSourceError::Unreadable);
        }
        if !quote.chars().any(|character| character.is_ascii_digit()) {
            return Err(DateSourceError::QuoteNamesNoDate);
        }
        return Ok(DateSource::TaskText(quote.to_owned()));
    }
    Err(DateSourceError::Unreadable)
}

/// A whole id as Swarm prints one: 36 characters, hyphens at 8, 13, 18 and
/// 23, hex between. A prefix could match more than one record.
pub(crate) fn is_full_id(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(at, character)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                character == '-'
            } else {
                character.is_ascii_hexdigit()
            }
        })
}

/// The text between a matching pair of straight or curly double quotes.
fn unquote(value: &str) -> Option<&str> {
    let inner = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\u{201c}')
                .and_then(|rest| rest.strip_suffix('\u{201d}'))
        })?
        .trim();
    (!inner.is_empty()).then_some(inner)
}

/// Text folded for finding a quote in it: lowercase, one space between
/// words, and straight quotes for curly ones.
#[must_use]
pub fn fold_for_quote(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0199aaaa-0000-7000-8000-000000000001";

    #[test]
    fn a_date_hold_cites_a_decision_a_message_or_the_task_s_own_words() {
        let hold = "Blocked until: 2026-12-16T14:00:00Z\n";
        assert_eq!(
            parse_date_source(&format!("{hold}Source: decision {ID}")),
            Ok(DateSource::Decision(ID.to_owned()))
        );
        for line in [
            format!("source: Queen message {ID}."),
            format!("Source: message {}", ID.to_ascii_uppercase()),
            format!("Source: operator message {ID}"),
        ] {
            assert_eq!(
                parse_date_source(&format!("{hold}{line}")),
                Ok(DateSource::Message(ID.to_owned())),
                "{line}"
            );
        }
        assert_eq!(
            parse_date_source(&format!(
                "{hold}Source: task text \u{201c}not before Dec 16\u{201d}"
            )),
            Ok(DateSource::TaskText("not before Dec 16".to_owned()))
        );
        assert!(names_a_date_hold(hold));
        assert!(!names_a_date_hold(
            "Waiting on: Vendor\nRecheck: 2026-12-16T14:00:00Z"
        ));
    }

    #[test]
    fn a_date_hold_without_a_readable_source_is_refused_with_the_forms() {
        let hold = "Blocked until: 2026-12-16T14:00:00Z\n";
        for (note, error) in [
            (hold.to_owned(), DateSourceError::Missing),
            (
                format!("{hold}Source: I chose this"),
                DateSourceError::Unreadable,
            ),
            // A prefix of an id could match more than one record.
            (
                format!("{hold}Source: decision 0199aaaa"),
                DateSourceError::Unreadable,
            ),
            (
                format!("{hold}Source: task text not before Dec 16"),
                DateSourceError::Unreadable,
            ),
            (
                format!("{hold}Source: task text \"\""),
                DateSourceError::Unreadable,
            ),
            (
                format!("{hold}Source: task text \"after the launch\""),
                DateSourceError::QuoteNamesNoDate,
            ),
        ] {
            assert_eq!(parse_date_source(&note), Err(error), "{note}");
            let said = error.message();
            assert!(
                said.contains("leave it Ready") && said.contains("Check line"),
                "{said}"
            );
            assert!(said.contains(DATE_SOURCE_FORM), "{said}");
        }
    }

    #[test]
    fn a_quote_is_found_whatever_its_spacing_case_or_quote_marks() {
        assert_eq!(
            fold_for_quote("Launch  hold:\n“Not before Dec 16”"),
            "launch hold: \"not before dec 16\""
        );
    }
}
