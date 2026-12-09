//! The plan's usage limits, as Claude's status line reports them (ADR 0238).
//!
//! Claude hands a status line command a JSON document on stdin, and on a
//! Claude.ai plan it carries `rate_limits`: each window the plan has, as the
//! percentage used and when it resets in Unix seconds. Only that object is
//! read. A plan without a five-hour window has no `five_hour` (measured on an
//! Ultra plan, Claude Code 2.1.340), Claude drops a window once it resets, and
//! there is no `rate_limits` at all before the session's first API response.
//!
//! The status line says nothing about which account it is. The account is
//! read from Claude's own config file, where Claude runs, at the same moment:
//! its email address and its plan's name, and nothing else in that file.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::provider_turn::bounded;
use crate::{ProviderTurnEvent, ProviderTurnObservation};

/// The most of a status line input the helper reads. Claude's is a few
/// kilobytes: no prompt or message text is in it.
pub const MAX_STATUS_LINE_INPUT_BYTES: usize = 256 * 1024;
/// The most of Claude's own config file read for the account. This Hive's is
/// about 300 KB; a larger one is left unread and the account goes unnamed.
pub const MAX_CLAUDE_CONFIG_BYTES: u64 = 16 * 1024 * 1024;
/// An email address is at most 254 characters; this keeps any real one whole
/// enough to recognise.
const MAX_ACCOUNT_CHARS: usize = 128;
const MAX_PLAN_CHARS: usize = 32;

/// One reading of the plan's usage, from one worker's status line.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanUsage {
    /// When the status line ran, Unix seconds. Claude runs it after each
    /// assistant message, so a quiet Hive's reading ages.
    pub read_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<PlanUsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<PlanUsageWindow>,
    /// The email address of the account Claude was signed in to when it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// That account's plan, as Claude names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

/// One limit window.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanUsageWindow {
    /// Whole percent used, 0 to 100, rounded down so a window is never shown
    /// as spent before it is.
    pub used_percent: u8,
    /// When the window resets, Unix seconds.
    pub resets_at: i64,
}

/// The account a reading belongs to, from Claude's config file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClaudeAccount {
    pub email: Option<String>,
    pub plan: Option<String>,
}

#[derive(Deserialize)]
struct StatusLineInput<'a> {
    #[serde(borrow)]
    session_id: Cow<'a, str>,
    #[serde(default)]
    rate_limits: Option<RateLimits>,
    // The model, workspace, cost, context window, paths and every future
    // field are skipped unread.
}

/// Each window is read on its own, so one Claude writes differently loses
/// that window and not the reading.
#[derive(Deserialize)]
struct RateLimits {
    #[serde(default)]
    five_hour: Option<serde_json::Value>,
    #[serde(default)]
    seven_day: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ClaudeConfig {
    #[serde(default, rename = "oauthAccount")]
    oauth_account: Option<OauthAccount>,
    // Everything else, MCP server settings among it, is skipped unread.
}

#[derive(Deserialize)]
struct OauthAccount {
    #[serde(default, rename = "emailAddress")]
    email_address: Option<String>,
    #[serde(default, rename = "planDisplayName")]
    plan_display_name: Option<String>,
}

/// Reads one status line input as a plan reading for its conversation.
///
/// Nothing when Claude has no `rate_limits` yet, or when neither window reads.
#[must_use]
pub fn read_claude_status_line(
    input: &[u8],
    read_at: i64,
    account: ClaudeAccount,
) -> Option<ProviderTurnObservation> {
    if input.len() > MAX_STATUS_LINE_INPUT_BYTES {
        return None;
    }
    let line: StatusLineInput<'_> = serde_json::from_slice(input).ok()?;
    if line.session_id.len() != 36 {
        return None;
    }
    let conversation = line.session_id.parse().ok()?;
    let limits = line.rate_limits?;
    let usage = PlanUsage {
        read_at,
        five_hour: limits.five_hour.as_ref().and_then(window),
        seven_day: limits.seven_day.as_ref().and_then(window),
        account: account.email,
        plan: account.plan,
    };
    if usage.five_hour.is_none() && usage.seven_day.is_none() {
        return None;
    }
    Some(ProviderTurnObservation {
        conversation,
        event: ProviderTurnEvent::PlanUsage(usage.bounded()),
        interview: false,
        prompt: None,
        scheduled: None,
    })
}

/// The signed-in account from the contents of Claude's config file.
#[must_use]
pub fn read_claude_account(config: &[u8]) -> ClaudeAccount {
    let account = serde_json::from_slice::<ClaudeConfig>(config)
        .ok()
        .and_then(|config| config.oauth_account);
    let field = |value: Option<String>, limit: usize| {
        value
            .map(|text| bounded(text.trim(), limit))
            .filter(|text| !text.is_empty())
    };
    account.map_or_else(ClaudeAccount::default, |account| ClaudeAccount {
        email: field(account.email_address, MAX_ACCOUNT_CHARS),
        plan: field(account.plan_display_name, MAX_PLAN_CHARS),
    })
}

impl PlanUsage {
    /// Cut the same way on the helper and the host, so a reading a helper
    /// wrote reads back unchanged and one that arrives otherwise is held to
    /// the bounds.
    #[must_use]
    pub(crate) fn bounded(self) -> Self {
        let clamp = |window: Option<PlanUsageWindow>| {
            window.map(|window| PlanUsageWindow {
                used_percent: window.used_percent.min(100),
                resets_at: window.resets_at,
            })
        };
        let text = |value: Option<String>, limit: usize| {
            value
                .map(|text| bounded(&text, limit))
                .filter(|text| !text.is_empty())
        };
        Self {
            read_at: self.read_at,
            five_hour: clamp(self.five_hour),
            seven_day: clamp(self.seven_day),
            account: text(self.account, MAX_ACCOUNT_CHARS),
            plan: text(self.plan, MAX_PLAN_CHARS),
        }
    }
}

/// Reads a reading from the wire already held to its bounds.
pub(crate) fn bounded_on_read<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PlanUsage>, D::Error> {
    Option::<PlanUsage>::deserialize(deserializer).map(|usage| usage.map(PlanUsage::bounded))
}

fn window(value: &serde_json::Value) -> Option<PlanUsageWindow> {
    let used = value.get("used_percentage")?.as_f64()?;
    // Unix seconds, as an integer (documented, and measured on 2.1.340).
    let resets_at = value.get("resets_at")?.as_i64().filter(|at| *at > 0)?;
    // The largest whole percent not above what Claude reported, without a
    // float-to-integer cast: 99.6 is 99, and anything past 100 is 100.
    let used_percent = (0..=100u8)
        .rev()
        .find(|percent| f64::from(*percent) <= used)
        .unwrap_or(0);
    Some(PlanUsageWindow {
        used_percent,
        resets_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "0f9b3c51-6f0e-4b8e-9a43-1c2d3e4f5a6b";

    fn usage(observation: &ProviderTurnObservation) -> &PlanUsage {
        match &observation.event {
            ProviderTurnEvent::PlanUsage(usage) => usage,
            other => panic!("not a plan reading: {other:?}"),
        }
    }

    #[test]
    fn a_status_line_reads_each_window_the_plan_has_and_nothing_else() {
        let input = format!(
            r#"{{"session_id":"{SESSION}","model":{{"id":"claude-opus-5-5"}},"workspace":{{"current_dir":"/srv/private"}},"cost":{{"total_cost_usd":1.5}},"rate_limits":{{"five_hour":{{"used_percentage":42.7,"resets_at":1797300000}},"seven_day":{{"used_percentage":18,"resets_at":1797357600}}}}}}"#
        );
        let account = ClaudeAccount {
            email: Some("operator@example.com".into()),
            plan: Some("Max".into()),
        };
        let observation =
            read_claude_status_line(input.as_bytes(), 1_797_000_000, account).expect("a reading");
        assert_eq!(observation.conversation.to_string(), SESSION);
        assert!(!observation.interview);
        assert_eq!(
            usage(&observation),
            &PlanUsage {
                read_at: 1_797_000_000,
                five_hour: Some(PlanUsageWindow {
                    used_percent: 42,
                    resets_at: 1_797_300_000,
                }),
                seven_day: Some(PlanUsageWindow {
                    used_percent: 18,
                    resets_at: 1_797_357_600,
                }),
                account: Some("operator@example.com".into()),
                plan: Some("Max".into()),
            }
        );
        // What crosses to the host carries no path, model or cost.
        let payload = crate::compact_turn_payload(&observation).expect("a payload");
        for absent in ["/srv/private", "claude-opus", "total_cost"] {
            assert!(!payload.contains(absent), "{absent} crossed: {payload}");
        }
        let back = crate::read_claude_turn_event(payload.as_bytes()).expect("reads back");
        assert_eq!(back, observation);
    }

    #[test]
    fn a_plan_without_a_five_hour_window_reads_only_its_week() {
        // The shape measured on an Ultra plan.
        let input = format!(
            r#"{{"session_id":"{SESSION}","rate_limits":{{"seven_day":{{"used_percentage":18,"resets_at":1797357600}}}}}}"#
        );
        let observation =
            read_claude_status_line(input.as_bytes(), 5, ClaudeAccount::default()).unwrap();
        assert_eq!(usage(&observation).five_hour, None);
        assert_eq!(usage(&observation).seven_day.unwrap().used_percent, 18);
        assert_eq!(usage(&observation).account, None);
    }

    #[test]
    fn no_rate_limits_or_no_readable_window_is_no_reading() {
        for input in [
            format!(r#"{{"session_id":"{SESSION}"}}"#),
            format!(r#"{{"session_id":"{SESSION}","rate_limits":{{}}}}"#),
            // A reset written as a date, or a percentage as text, is unread.
            format!(
                r#"{{"session_id":"{SESSION}","rate_limits":{{"seven_day":{{"used_percentage":18,"resets_at":"2026-12-15T23:00:00Z"}}}}}}"#
            ),
            format!(
                r#"{{"session_id":"{SESSION}","rate_limits":{{"seven_day":{{"used_percentage":"18","resets_at":1797357600}}}}}}"#
            ),
            r#"{"session_id":"short","rate_limits":{"seven_day":{"used_percentage":1,"resets_at":2}}}"#.to_owned(),
            "not json".to_owned(),
        ] {
            assert_eq!(
                read_claude_status_line(input.as_bytes(), 5, ClaudeAccount::default()),
                None,
                "{input}"
            );
        }
        let oversized = vec![b' '; MAX_STATUS_LINE_INPUT_BYTES + 1];
        assert_eq!(
            read_claude_status_line(&oversized, 5, ClaudeAccount::default()),
            None
        );
    }

    #[test]
    fn one_unreadable_window_does_not_lose_the_other() {
        let input = format!(
            r#"{{"session_id":"{SESSION}","rate_limits":{{"five_hour":{{"used_percentage":3}},"seven_day":{{"used_percentage":18,"resets_at":1797357600}}}}}}"#
        );
        let observation =
            read_claude_status_line(input.as_bytes(), 5, ClaudeAccount::default()).unwrap();
        assert_eq!(usage(&observation).five_hour, None);
        assert!(usage(&observation).seven_day.is_some());
    }

    #[test]
    fn a_percentage_rounds_down_and_stays_within_zero_and_a_hundred() {
        for (reported, shown) in [
            ("0", 0),
            ("0.4", 0),
            ("99.6", 99),
            ("100", 100),
            ("140", 100),
            ("-3", 0),
        ] {
            let input = format!(
                r#"{{"session_id":"{SESSION}","rate_limits":{{"seven_day":{{"used_percentage":{reported},"resets_at":9}}}}}}"#
            );
            let observation =
                read_claude_status_line(input.as_bytes(), 5, ClaudeAccount::default()).unwrap();
            assert_eq!(
                usage(&observation).seven_day.unwrap().used_percent,
                shown,
                "{reported}"
            );
        }
    }

    #[test]
    fn the_account_is_its_email_and_plan_and_nothing_else_in_the_file() {
        let config = br#"{"numStartups":4,"mcpServers":{"x":{"env":{"TOKEN":"secret-value"}}},"oauthAccount":{"accountUuid":"u","emailAddress":" operator@example.com ","displayName":"Someone","organizationName":"Org","planDisplayName":"Ultra"}}"#;
        assert_eq!(
            read_claude_account(config),
            ClaudeAccount {
                email: Some("operator@example.com".into()),
                plan: Some("Ultra".into()),
            }
        );
        for unreadable in [&b"{}"[..], b"not json", br#"{"oauthAccount":null}"#] {
            assert_eq!(read_claude_account(unreadable), ClaudeAccount::default());
        }
        let long = format!(
            r#"{{"oauthAccount":{{"emailAddress":"{}@example.com","planDisplayName":"{}"}}}}"#,
            "a".repeat(400),
            "p".repeat(80)
        );
        let account = read_claude_account(long.as_bytes());
        assert_eq!(account.email.unwrap().chars().count(), MAX_ACCOUNT_CHARS);
        assert_eq!(account.plan.unwrap().chars().count(), MAX_PLAN_CHARS);
    }

    #[test]
    fn a_reading_from_the_wire_is_held_to_the_same_bounds() {
        let payload = format!(
            r#"{{"hook_event_name":"SwarmPlanUsage","session_id":"{SESSION}","plan_usage":{{"read_at":5,"seven_day":{{"used_percent":250,"resets_at":9}},"account":"{}","plan":"\u0007Ultra"}}}}"#,
            "b".repeat(300)
        );
        let observation = crate::read_claude_turn_event(payload.as_bytes()).unwrap();
        let usage = usage(&observation);
        assert_eq!(usage.seven_day.unwrap().used_percent, 100);
        assert_eq!(usage.account.as_ref().unwrap().len(), MAX_ACCOUNT_CHARS);
        assert_eq!(usage.plan.as_deref(), Some("Ultra"));
        // A status line input is not a hook: it never reads as a turn report.
        let raw = format!(
            r#"{{"session_id":"{SESSION}","rate_limits":{{"seven_day":{{"used_percentage":18,"resets_at":9}}}}}}"#
        );
        assert_eq!(crate::read_claude_turn_event(raw.as_bytes()), None);
    }
}
