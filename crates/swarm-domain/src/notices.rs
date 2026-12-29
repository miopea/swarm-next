//! Read-later notices (ADR 0209): what a worker posts for the operator to
//! read, with nothing waiting on it. Needs you is for what the operator must
//! do; a notice asks nothing, so it lives on its own page.
use serde::{Deserialize, Serialize};

use crate::{NoticeId, TaskId, WorkerId};

/// One line the page can show whole.
pub const NOTICE_TITLE_MAX_CHARS: usize = 120;
/// Room for a digest, and a bound on what one post can store.
pub const NOTICE_BODY_MAX_BYTES: usize = 16_384;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub id: NoticeId,
    pub title: String,
    pub body: String,
    pub task_id: Option<TaskId>,
    /// The linked task's title when it was read, if the task still exists.
    pub task_title: Option<String>,
    pub posted_by: WorkerId,
    /// The poster's name when it was read, if the worker still exists.
    pub posted_by_name: Option<String>,
    pub posted_at: i64,
    pub read_at: Option<i64>,
    /// Set on a notice that something broke and was not undone (ADR 0345).
    pub problem: Option<NoticeProblem>,
}

/// Whether what a notice says is broken still is, as far as Swarm knows.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeProblem {
    Open,
    Over,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NoticeList {
    pub notices: Vec<Notice>,
    pub unread_count: u32,
    pub retained_count: u32,
    pub max_retained: u32,
    pub retention_days: u32,
}

/// Why a notice was refused before anything was stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeRefusal {
    EmptyTitle,
    TitleTooLong,
    TitleHasLineBreak,
    EmptyBody,
    BodyTooLong,
}

impl NoticeRefusal {
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::EmptyTitle => "title is empty",
            Self::TitleTooLong => "title is longer than 120 characters",
            Self::TitleHasLineBreak => "title must be one line",
            Self::EmptyBody => "body is empty",
            Self::BodyTooLong => "body is longer than 16384 bytes",
        }
    }
}

/// A notice's text, checked before it is stored.
///
/// # Errors
/// Returns the first reason the text cannot be posted.
pub fn validate_notice(title: &str, body: &str) -> Result<(), NoticeRefusal> {
    if title.trim().is_empty() {
        return Err(NoticeRefusal::EmptyTitle);
    }
    if title.chars().count() > NOTICE_TITLE_MAX_CHARS {
        return Err(NoticeRefusal::TitleTooLong);
    }
    if title.contains(['\n', '\r']) {
        return Err(NoticeRefusal::TitleHasLineBreak);
    }
    if body.trim().is_empty() {
        return Err(NoticeRefusal::EmptyBody);
    }
    if body.len() > NOTICE_BODY_MAX_BYTES {
        return Err(NoticeRefusal::BodyTooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_is_one_titled_line_and_a_bounded_body() {
        assert_eq!(
            validate_notice("Proofing digest", "Two values flagged."),
            Ok(())
        );
        let longest = "é".repeat(NOTICE_TITLE_MAX_CHARS);
        assert_eq!(
            validate_notice(&longest, "b"),
            Ok(()),
            "counted in characters"
        );
        assert_eq!(
            validate_notice(&"b".repeat(NOTICE_BODY_MAX_BYTES), "x").err(),
            Some(NoticeRefusal::TitleTooLong)
        );
        assert_eq!(
            validate_notice("t", &"b".repeat(NOTICE_BODY_MAX_BYTES)),
            Ok(())
        );
        for (title, body, refusal) in [
            (" ", "b", NoticeRefusal::EmptyTitle),
            ("two\nlines", "b", NoticeRefusal::TitleHasLineBreak),
            ("t", "\n ", NoticeRefusal::EmptyBody),
        ] {
            assert_eq!(
                validate_notice(title, body),
                Err(refusal),
                "{title:?} {body:?}"
            );
        }
        assert_eq!(
            validate_notice("t", &"b".repeat(NOTICE_BODY_MAX_BYTES + 1)),
            Err(NoticeRefusal::BodyTooLong)
        );
        assert_eq!(
            validate_notice(&"t".repeat(NOTICE_TITLE_MAX_CHARS + 1), "b"),
            Err(NoticeRefusal::TitleTooLong)
        );
    }
}
