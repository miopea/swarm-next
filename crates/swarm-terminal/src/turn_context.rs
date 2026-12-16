//! Text the engine holds for a busy Claude session until the worker's own
//! after-batch hook takes it (ADR 0305).
//!
//! The API cannot type into a terminal that is working: a permission prompt
//! could open between its read of the screen and the Enter, and take the Enter
//! as its answer. So it hands the text to the engine instead, and the worker's
//! next `PostToolBatch` hook prints it as `additionalContext`. Nothing is
//! typed.
//!
//! Every hold ends one way only. The hook takes it, or the API withdraws it to
//! type it at rest. Both happen under the session's lock, so a text is never
//! both shown to the worker and typed.

use serde::{Deserialize, Serialize};

/// The most text one hold may carry, in characters.
///
/// Claude saves a hook's text to a file and shows the model only its start
/// once it is longer than its own limit. Probed on Claude Code 2.1.348: 9,500
/// characters arrived whole, and 10,500 were saved to a file, with the end
/// missing from what the model read. A message cut short but counted as
/// delivered is worse than a late one, so the API holds no more than this and
/// leaves the rest to be typed at rest.
pub const MAX_TURN_CONTEXT_CHARS: usize = 8_000;

/// How a hold ended, as the engine saw it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TurnContextSettlement {
    /// The worker's hook took it at this second. The worker read it.
    Taken { at: i64 },
    /// Nobody has taken it, and it was not withdrawn: it is still held.
    Held,
    /// Nobody took it, and it is gone now. It may be typed.
    Withdrawn,
    /// The engine holds nothing by this id for this session. It restarted,
    /// or the session ended. Whether it was taken is unknown.
    Unknown,
}

/// Why the engine refused to hold text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnContextRefusal {
    /// Another hold for this session has not been settled yet.
    Occupied,
    /// Nothing to hold, or more than [`MAX_TURN_CONTEXT_CHARS`].
    Size,
}

#[derive(Debug)]
struct Held {
    hold_id: String,
    text: String,
    taken_at: Option<i64>,
}

/// One session's hold. At most one at a time, so the API always knows which
/// text a hook took.
#[derive(Debug, Default)]
pub(crate) struct TurnContextSlot {
    held: Option<Held>,
}

impl TurnContextSlot {
    /// Holds `text` under `hold_id`, if nothing is held already.
    pub(crate) fn hold(&mut self, hold_id: &str, text: &str) -> Result<(), TurnContextRefusal> {
        if text.is_empty() || text.chars().count() > MAX_TURN_CONTEXT_CHARS {
            return Err(TurnContextRefusal::Size);
        }
        if self.held.is_some() {
            return Err(TurnContextRefusal::Occupied);
        }
        self.held = Some(Held {
            hold_id: hold_id.to_owned(),
            text: text.to_owned(),
            taken_at: None,
        });
        Ok(())
    }

    /// Hands the held text to the hook, once. A taken text stays recorded as
    /// taken until the API settles it, so the API learns it was read.
    pub(crate) fn take(&mut self, now: i64) -> Option<String> {
        let held = self.held.as_mut()?;
        if held.taken_at.is_some() {
            return None;
        }
        held.taken_at = Some(now);
        Some(held.text.clone())
    }

    /// Says how the hold `hold_id` stands, and ends it unless it is still
    /// held and `withdraw` is false.
    pub(crate) fn settle(&mut self, hold_id: &str, withdraw: bool) -> TurnContextSettlement {
        let Some(held) = self.held.as_ref().filter(|held| held.hold_id == hold_id) else {
            return TurnContextSettlement::Unknown;
        };
        match held.taken_at {
            Some(at) => {
                self.held = None;
                TurnContextSettlement::Taken { at }
            }
            None if withdraw => {
                self.held = None;
                TurnContextSettlement::Withdrawn
            }
            None => TurnContextSettlement::Held,
        }
    }
}

/// Whether a Claude hook input is a `PostToolBatch` from the worker's own
/// conversation. A subagent's batch carries `agent_id`: text handed to it
/// would reach the subagent and never the worker.
#[must_use]
pub fn is_worker_tool_batch(input: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Batch {
        hook_event_name: String,
        #[serde(default)]
        agent_id: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_slice::<Batch>(input)
        .is_ok_and(|batch| batch.hook_event_name == "PostToolBatch" && batch.agent_id.is_none())
}

/// What the hook prints so Claude attaches `text` to the batch's results.
#[must_use]
pub fn turn_context_hook_output(text: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PostToolBatch",
            "additionalContext": text,
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_is_taken_once_and_then_settles_as_taken() {
        let mut slot = TurnContextSlot::default();
        slot.hold("h1", "Queen: merge it").unwrap();
        assert_eq!(slot.take(100).as_deref(), Some("Queen: merge it"));
        assert_eq!(slot.take(101), None, "a hold is handed over once");
        assert_eq!(
            slot.settle("h1", true),
            TurnContextSettlement::Taken { at: 100 },
            "a withdraw after the take reports the take, so the text is not typed"
        );
        assert_eq!(slot.settle("h1", true), TurnContextSettlement::Unknown);
    }

    #[test]
    fn a_withdrawn_hold_can_no_longer_be_taken() {
        let mut slot = TurnContextSlot::default();
        slot.hold("h1", "text").unwrap();
        assert_eq!(slot.settle("h1", false), TurnContextSettlement::Held);
        assert_eq!(slot.settle("h1", true), TurnContextSettlement::Withdrawn);
        assert_eq!(slot.take(5), None);
    }

    #[test]
    fn one_hold_at_a_time_and_only_its_own_id_settles_it() {
        let mut slot = TurnContextSlot::default();
        slot.hold("h1", "first").unwrap();
        assert_eq!(slot.hold("h2", "second"), Err(TurnContextRefusal::Occupied));
        assert_eq!(slot.settle("h2", true), TurnContextSettlement::Unknown);
        assert_eq!(slot.take(1).as_deref(), Some("first"));
        assert_eq!(
            slot.hold("h2", "second"),
            Err(TurnContextRefusal::Occupied),
            "a taken hold still occupies the slot until the API settles it"
        );
        assert_eq!(
            slot.settle("h1", false),
            TurnContextSettlement::Taken { at: 1 }
        );
        slot.hold("h2", "second").unwrap();
    }

    #[test]
    fn text_claude_would_save_to_a_file_is_refused() {
        let mut slot = TurnContextSlot::default();
        assert_eq!(slot.hold("h", ""), Err(TurnContextRefusal::Size));
        let long = "é".repeat(MAX_TURN_CONTEXT_CHARS + 1);
        assert_eq!(slot.hold("h", &long), Err(TurnContextRefusal::Size));
        slot.hold("h", &"é".repeat(MAX_TURN_CONTEXT_CHARS)).unwrap();
    }

    #[test]
    fn only_the_workers_own_batch_takes_text() {
        assert!(is_worker_tool_batch(
            br#"{"hook_event_name":"PostToolBatch","session_id":"s","tool_calls":[]}"#
        ));
        assert!(
            !is_worker_tool_batch(
                br#"{"hook_event_name":"PostToolBatch","agent_id":"a1","agent_type":"general-purpose"}"#
            ),
            "a subagent's batch"
        );
        assert!(!is_worker_tool_batch(
            br#"{"hook_event_name":"PostToolUse","tool_name":"Bash"}"#
        ));
        assert!(!is_worker_tool_batch(b"not json"));
    }

    #[test]
    fn the_hook_output_is_what_claude_reads_as_added_context() {
        let output: serde_json::Value =
            serde_json::from_str(&turn_context_hook_output("line \"one\"\nline two")).unwrap();
        assert_eq!(
            output["hookSpecificOutput"]["hookEventName"],
            "PostToolBatch"
        );
        assert_eq!(
            output["hookSpecificOutput"]["additionalContext"],
            "line \"one\"\nline two"
        );
    }
}
