//! Claude's own report of each turn, from the hooks Swarm installs (ADR 0123).
//!
//! The screen says what a terminal LOOKS like. These say what Claude DID: a
//! prompt was taken, the turn ended, the turn died on an API error, a question
//! or permission dialog is waiting, auto mode refused a tool. Parsing is not
//! authentication; the host accepts an observation only from the live
//! provider's capability.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use swarm_domain::{
    PROMPT_WAITS_FOR_A_PERSON_SECONDS, ProviderConversationId, prompt_is_answered_no,
};

use crate::PlanUsage;

/// The largest hook input the turn helper reads.
///
/// Larger than the lifecycle limit on purpose. A Stop carries Claude's whole
/// final message and a `UserPromptSubmit` the whole prompt, and losing the
/// event because a worker wrote a long answer would leave the turn open. The
/// helper forwards only the compact form this module writes, never the input.
pub const MAX_PROVIDER_TURN_INPUT_BYTES: usize = 8 * 1024 * 1024;

const MAX_DENIED_TOOL_CHARS: usize = 64;
/// The longest permission-prompt tool name kept; the rest is cut (ADR 0206).
const MAX_PERMISSION_TOOL_CHARS: usize = 64;
/// The longest tool action kept with it; a longer one is left off (ADR 0236).
const MAX_PERMISSION_ACTION_CHARS: usize = 24;
const MAX_DENIAL_REASON_CHARS: usize = 160;
const MAX_TOOL_CALL_ID_CHARS: usize = 64;
const MAX_PROMPT_ID_CHARS: usize = 64;
/// The longest subagent id kept, to match a dialog to its batch (ADR 0237).
const MAX_AGENT_ID_CHARS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTurnPhase {
    /// A prompt was taken and no `Stop` or `StopFailure` has followed it.
    Working,
    /// The latest turn finished normally.
    Ended,
    /// The latest turn ended on an API error.
    Failed,
}

/// Why a turn ended on an API error, grouped by what would fix it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTurnFailure {
    RateLimit,
    Overloaded,
    Authentication,
    Billing,
    Server,
    Other,
}

/// What Claude is waiting on someone for, mid-turn or after it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTurnWait {
    /// An `AskUserQuestion` menu or an MCP elicitation dialog.
    Question,
    /// A permission dialog that has waited about six seconds.
    Permission,
    /// A usage limit reset and Claude did not carry on by itself.
    UsageLimit,
}

/// What a finished turn left running, by the kind Claude names.
///
/// ⚠️ TWO DIFFERENT THINGS ARE BOTH CALLED `monitor`, and only one is work.
/// - An MCP server's monitor names its `server` and `tool`. Measured on 2.1.310
///   on 2026-10-24: live workers carried one to three of them for minutes, with
///   no process behind them and nothing on Claude's own footer. Counting them
///   kept resting workers Buzzing, so they are not counted.
/// - A Monitor tool watch carries the `command` it runs. On 2.1.310 Claude
///   listed it as a `shell`. Measured on 2.1.334 on 2026-12-01, it is listed as
///   a `monitor`, and skipping every `monitor` showed a worker watching its CI
///   as Resting. It is counted in `watches`.
///
/// An engine from before 2026-10-24 sends a `monitors` count that includes the
/// MCP kind, so that name is still ignored, and `watches` is absent from it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderTurnBackground {
    pub shells: u16,
    /// Monitor tool watches.
    #[serde(default)]
    pub watches: u16,
    pub workflows: u16,
    /// Subagents, teammates, cloud sessions, MCP tasks and kinds this build
    /// does not know by name.
    pub others: u16,
}

impl ProviderTurnBackground {
    #[must_use]
    pub const fn is_running(self) -> bool {
        self.shells > 0 || self.watches > 0 || self.workflows > 0 || self.others > 0
    }
}

/// A tool call auto mode refused. Never the call's input, which can carry
/// command lines and file contents.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderDenial {
    pub tool: String,
    pub reason: String,
    /// The refused call's id, so the batch it belongs to is not read as Claude
    /// moving on. Kept by the host and never sent on: nothing else needs it.
    #[serde(skip)]
    pub call: Option<String>,
}

/// The turn state the host keeps per provider session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderTurn {
    /// Counts every accepted observation, so a reader can tell a new report
    /// from the one it already saw.
    pub sequence: u64,
    pub phase: ProviderTurnPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ProviderTurnFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<ProviderTurnWait>,
    /// From the latest Stop. Absent before one, and when Claude could not
    /// reach its task registry, so the screen is read instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<ProviderTurnBackground>,
    /// The latest refusal in the current turn, kept until Claude runs another
    /// tool after it or the next turn starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denial: Option<ProviderDenial>,
    /// The tool the latest permission dialog asks about, by name only, until
    /// that dialog's call resolves or the turn ends (ADR 0206). Its input is
    /// never read. Absent from an engine that predates the hook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_tool: Option<String>,
    /// The subagent whose dialog that is, when a subagent asked. Its dialog is
    /// not the main session's, so the main session's turn does not end it; its
    /// own call resolving does (ADR 0237). Kept by the host and never sent on.
    #[serde(skip)]
    pub permission_agent: Option<String>,
    /// When Swarm answers that dialog no if nobody has answered it first (ADR
    /// 0275). Absent for a question, and from an engine whose sessions wait for
    /// a person however long it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_no_at: Option<i64>,
    /// The newest reading of the plan's usage from this session's status line
    /// (ADR 0238). It says nothing about the turn: it rides here because this
    /// report is what the API already reads from every session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_usage: Option<PlanUsage>,
}

impl Default for ProviderTurn {
    fn default() -> Self {
        Self {
            sequence: 0,
            phase: ProviderTurnPhase::Ended,
            failure: None,
            waiting: None,
            background: None,
            denial: None,
            permission_tool: None,
            permission_agent: None,
            permission_no_at: None,
            plan_usage: None,
        }
    }
}

/// One hook, reduced to what it means for the turn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProviderTurnEvent {
    /// `UserPromptSubmit`: a prompt was taken, typed or started by Claude itself.
    Submitted,
    /// `Stop`.
    Ended {
        background: Option<ProviderTurnBackground>,
    },
    /// `StopFailure`.
    Failed(ProviderTurnFailure),
    Waiting(ProviderTurnWait),
    /// An `AskUserQuestion` was answered.
    Resolved,
    /// `PostToolBatch`: every call in a batch resolved, named by id.
    BatchResolved {
        calls: Vec<String>,
    },
    /// `PermissionDenied`.
    Denied(ProviderDenial),
    /// `PermissionRequest`: a permission dialog opened for this tool, asked by
    /// the main session or by the subagent named. It is not yet a wait;
    /// Claude's notification about six seconds later is.
    PermissionAsked {
        tool: String,
        agent: Option<String>,
        /// When Swarm answers it no, which Swarm's own helper adds: no Claude
        /// hook says it (ADR 0275).
        no_at: Option<i64>,
    },
    /// A subagent's `PostToolBatch`: every call in that subagent's batch
    /// resolved, so a dialog it opened is answered (ADR 0237).
    SubagentBatchResolved {
        agent: String,
    },
    /// The session's status line read the plan's usage (ADR 0238). Not a hook,
    /// and nothing about the turn.
    PlanUsage(PlanUsage),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderTurnObservation {
    pub conversation: ProviderConversationId,
    pub event: ProviderTurnEvent,
    /// The hook also feeds native interview capture, which must still see it.
    pub interview: bool,
    /// Claude's `prompt_id`: the prompt a submit was taken under, or the one a
    /// `Stop` ended. Bounded, and never the prompt's text. Only maintenance
    /// admission reads it (ADR 0156).
    pub prompt: Option<String>,
    /// How many session crons a `Stop` listed. `None` when the hook did not
    /// say, which is unknown rather than none.
    pub scheduled: Option<u16>,
}

impl ProviderTurnObservation {
    /// Says when Swarm answers the dialog this reports, opened at `now`, when
    /// nobody has by then (ADR 0275). A question is never answered.
    pub fn answered_no_from(&mut self, now: i64) {
        if let ProviderTurnEvent::PermissionAsked { tool, no_at, .. } = &mut self.event
            && prompt_is_answered_no(tool)
        {
            *no_at = Some(now.saturating_add(PROMPT_WAITS_FOR_A_PERSON_SECONDS.into()));
        }
    }
}

impl ProviderTurn {
    /// Applies one accepted observation.
    pub fn apply(&mut self, event: &ProviderTurnEvent) {
        self.sequence = self.sequence.saturating_add(1);
        match event {
            ProviderTurnEvent::Submitted => {
                // A message typed mid-turn is reported mid-turn, under the
                // running prompt, and must not wipe what that turn recorded.
                if self.phase != ProviderTurnPhase::Working {
                    self.failure = None;
                    self.denial = None;
                    self.end_main_waits();
                }
                self.phase = ProviderTurnPhase::Working;
            }
            ProviderTurnEvent::Ended { background } => {
                self.phase = ProviderTurnPhase::Ended;
                self.failure = None;
                self.end_main_waits();
                // Claude lists every subagent still running, as "others". A
                // Stop that lists none proves no subagent's dialog is open,
                // which bounds one whose own batch never came.
                if background.is_some_and(|tasks| tasks.others == 0 && tasks.workflows == 0) {
                    self.end_subagent_dialog();
                }
                self.background = *background;
            }
            ProviderTurnEvent::Failed(failure) => {
                self.phase = ProviderTurnPhase::Failed;
                self.failure = Some(*failure);
                self.end_main_waits();
            }
            ProviderTurnEvent::Waiting(wait) => self.waiting = Some(*wait),
            ProviderTurnEvent::Resolved => self.resolve_main_wait(),
            ProviderTurnEvent::BatchResolved { calls } => {
                self.resolve_main_wait();
                // Measured on 2.1.310: the refused call's own batch resolves
                // right after the refusal and names it. A batch without it
                // means Claude ran something else, so it has moved on. One it
                // stopped on stays through the Stop until the next prompt.
                if self
                    .denial
                    .as_ref()
                    .and_then(|denial| denial.call.as_ref())
                    .is_some_and(|call| !calls.contains(call))
                {
                    self.denial = None;
                }
            }
            ProviderTurnEvent::Denied(denial) => self.denial = Some(denial.clone()),
            ProviderTurnEvent::PermissionAsked { tool, agent, no_at } => {
                self.permission_tool = Some(tool.clone());
                self.permission_agent.clone_from(agent);
                self.permission_no_at = *no_at;
            }
            ProviderTurnEvent::SubagentBatchResolved { agent } => {
                if self.permission_agent.as_ref() == Some(agent) {
                    self.end_subagent_dialog();
                }
            }
            // Two status line runs can finish out of order, so an older
            // reading never replaces a newer one.
            ProviderTurnEvent::PlanUsage(usage) => {
                if self
                    .plan_usage
                    .as_ref()
                    .is_none_or(|held| held.read_at <= usage.read_at)
                {
                    self.plan_usage = Some(usage.clone());
                }
            }
        }
    }

    /// The main session's turn ended or moved on. A background subagent's
    /// dialog is still open whatever the main session does, with its tool
    /// named and Claude's wait on it, until that subagent's call resolves
    /// (measured on 2.1.340, ADR 0237).
    fn end_main_waits(&mut self) {
        if self.permission_agent.is_none() {
            self.waiting = None;
            self.forget_dialog();
        } else if self.waiting != Some(ProviderTurnWait::Permission) {
            self.waiting = None;
        }
    }

    /// A main-session call resolved, allowed or not, so its dialog or question
    /// asks nothing now. A subagent's dialog is not among its calls.
    fn resolve_main_wait(&mut self) {
        if self.permission_agent.is_none() {
            self.forget_dialog();
            if matches!(
                self.waiting,
                Some(ProviderTurnWait::Question | ProviderTurnWait::Permission)
            ) {
                self.waiting = None;
            }
        } else if self.waiting == Some(ProviderTurnWait::Question) {
            self.waiting = None;
        }
    }

    fn end_subagent_dialog(&mut self) {
        if self.permission_agent.take().is_some() {
            self.forget_dialog();
            if self.waiting == Some(ProviderTurnWait::Permission) {
                self.waiting = None;
            }
        }
    }

    fn forget_dialog(&mut self) {
        self.permission_tool = None;
        self.permission_no_at = None;
    }
}

#[derive(Deserialize)]
struct ClaudeHook<'a> {
    #[serde(borrow)]
    hook_event_name: Cow<'a, str>,
    #[serde(borrow)]
    session_id: Cow<'a, str>,
    #[serde(default, borrow)]
    agent_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    tool_name: Option<Cow<'a, str>>,
    #[serde(default)]
    tool_input: Option<ToolAction>,
    #[serde(default, borrow)]
    tool_use_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    tool_calls: Option<Vec<ClaudeToolCall<'a>>>,
    #[serde(default, borrow)]
    notification_type: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    error: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    reason: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    background_tasks: Option<Vec<ClaudeBackgroundTask<'a>>>,
    #[serde(default, borrow)]
    prompt_id: Option<Cow<'a, str>>,
    #[serde(default)]
    session_crons: Option<Vec<serde::de::IgnoredAny>>,
    /// Swarm's own status line reading, under Swarm's own event name: no
    /// Claude hook carries it (ADR 0238). Held to its bounds as it is read.
    #[serde(default, deserialize_with = "crate::plan_usage::bounded_on_read")]
    plan_usage: Option<PlanUsage>,
    /// Added by Swarm's own helper, which also answers the dialog (ADR 0275).
    #[serde(default)]
    swarm_no_at: Option<i64>,
    // Prompts, messages, tool inputs and responses, paths and every future
    // field are skipped unread.
}

#[derive(Deserialize)]
struct ClaudeBackgroundTask<'a> {
    #[serde(borrow, rename = "type")]
    kind: Cow<'a, str>,
    /// Present on a shell and on a Monitor tool watch. Only its presence is
    /// read; the command itself is skipped.
    #[serde(default)]
    command: Option<serde::de::IgnoredAny>,
    /// Present on an MCP server's monitor or task.
    #[serde(default)]
    server: Option<serde::de::IgnoredAny>,
}

/// The one field of a tool's input that is read (ADR 0236): an `action` that is
/// a single short word, as the Artifact tool's `read` or `publish`. Every other
/// field is skipped unread, and so is an input of any other shape, so the hook
/// still reads as before.
#[derive(Debug, Default)]
struct ToolAction(Option<String>);

impl<'de> Deserialize<'de> for ToolAction {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ToolActionVisitor)
    }
}

struct ToolActionVisitor;

impl<'de> serde::de::Visitor<'de> for ToolActionVisitor {
    type Value = ToolAction;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a tool's input")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<ToolAction, A::Error> {
        let mut action = None;
        while let Some(key) = map.next_key::<Cow<'de, str>>()? {
            if key == "action" {
                action = map
                    .next_value::<serde_json::Value>()?
                    .as_str()
                    .and_then(action_word);
            } else {
                map.next_value::<serde::de::IgnoredAny>()?;
            }
        }
        Ok(ToolAction(action))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<ToolAction, A::Error> {
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(ToolAction(None))
    }

    fn visit_str<E>(self, _: &str) -> Result<ToolAction, E> {
        Ok(ToolAction(None))
    }

    fn visit_bool<E>(self, _: bool) -> Result<ToolAction, E> {
        Ok(ToolAction(None))
    }

    fn visit_i64<E>(self, _: i64) -> Result<ToolAction, E> {
        Ok(ToolAction(None))
    }

    fn visit_u64<E>(self, _: u64) -> Result<ToolAction, E> {
        Ok(ToolAction(None))
    }

    fn visit_f64<E>(self, _: f64) -> Result<ToolAction, E> {
        Ok(ToolAction(None))
    }
}

/// An action kept only when it is a word: lowercase letters, digits and
/// underscores, starting with a letter. A URL, a path or a sentence is not one,
/// so no text a person wrote can come through it.
fn action_word(action: &str) -> Option<String> {
    let word = action.len() <= MAX_PERMISSION_ACTION_CHARS
        && action.starts_with(|first: char| first.is_ascii_lowercase())
        && action.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        });
    word.then(|| action.to_owned())
}

/// One call in a `PostToolBatch`. Its input and response are skipped unread.
#[derive(Deserialize)]
struct ClaudeToolCall<'a> {
    #[serde(default, borrow)]
    tool_use_id: Option<Cow<'a, str>>,
}

/// Reads one Claude hook payload for what it says about the turn.
///
/// Returns nothing for hooks that say nothing about it, for subagent hooks
/// other than a permission dialog and the batch that answers it, and for
/// malformed input. Accepts both Claude's own payload and the compact form
/// [`compact_turn_payload`] writes from it.
#[must_use]
pub fn read_claude_turn_event(input: &[u8]) -> Option<ProviderTurnObservation> {
    if input.len() > MAX_PROVIDER_TURN_INPUT_BYTES {
        return None;
    }
    let hook: ClaudeHook<'_> = serde_json::from_slice(input).ok()?;
    // A subagent's permission dialog opens in the main session, under the main
    // session's id, and Claude's notification that it waits comes from the main
    // session with no agent_id (measured on 2.1.339, ADR 0236). So that
    // dialog's tool names the main session's wait, and that subagent's own
    // batch, allowed or denied, is what answers it (measured on 2.1.340, ADR
    // 0237). Every other subagent hook says nothing about the main session's
    // turn.
    let agent = hook.agent_id.as_deref().map(agent_key);
    let subagent_hook = matches!(
        hook.hook_event_name.as_ref(),
        "PermissionRequest" | "PostToolBatch"
    );
    if (agent.is_some() && !subagent_hook) || hook.session_id.len() != 36 {
        return None;
    }
    let conversation = hook.session_id.parse().ok()?;
    let tool = hook.tool_name.as_deref();
    let (event, interview) = match hook.hook_event_name.as_ref() {
        "UserPromptSubmit" => (ProviderTurnEvent::Submitted, false),
        "Stop" => (
            ProviderTurnEvent::Ended {
                background: hook.background_tasks.as_deref().map(background),
            },
            false,
        ),
        "StopFailure" => (
            ProviderTurnEvent::Failed(failure(hook.error.as_deref().unwrap_or_default())),
            false,
        ),
        "Notification" => (
            ProviderTurnEvent::Waiting(match hook.notification_type.as_deref()? {
                "permission_prompt" => ProviderTurnWait::Permission,
                "elicitation_dialog" => ProviderTurnWait::Question,
                "quota_auto_resume_stale" | "quota_auto_resume_disabled" => {
                    ProviderTurnWait::UsageLimit
                }
                _ => return None,
            }),
            false,
        ),
        "PermissionDenied" => (
            ProviderTurnEvent::Denied(ProviderDenial {
                tool: bounded(tool?, MAX_DENIED_TOOL_CHARS),
                reason: bounded(
                    hook.reason.as_deref().unwrap_or_default(),
                    MAX_DENIAL_REASON_CHARS,
                ),
                call: hook.tool_use_id.as_deref().map(call_id),
            }),
            false,
        ),
        "PermissionRequest" => (
            ProviderTurnEvent::PermissionAsked {
                tool: bounded(
                    &match hook.tool_input.and_then(|input| input.0) {
                        Some(action) => format!("{} ({action})", tool?),
                        None => tool?.to_owned(),
                    },
                    MAX_PERMISSION_TOOL_CHARS,
                ),
                agent,
                no_at: hook.swarm_no_at,
            },
            false,
        ),
        "PreToolUse" if tool == Some("AskUserQuestion") => {
            (ProviderTurnEvent::Waiting(ProviderTurnWait::Question), true)
        }
        "PostToolUse" if tool == Some("AskUserQuestion") => (ProviderTurnEvent::Resolved, true),
        // Native interview capture still sees it, as it did before it was read.
        "PostToolBatch" if agent.is_some() => (
            ProviderTurnEvent::SubagentBatchResolved {
                agent: agent.unwrap_or_default(),
            },
            true,
        ),
        "PostToolBatch" => (
            ProviderTurnEvent::BatchResolved {
                calls: hook
                    .tool_calls
                    .iter()
                    .flatten()
                    .filter_map(|call| call.tool_use_id.as_deref().map(call_id))
                    .collect(),
            },
            true,
        ),
        "SwarmPlanUsage" => (ProviderTurnEvent::PlanUsage(hook.plan_usage?), false),
        _ => return None,
    };
    let scheduled = matches!(event, ProviderTurnEvent::Ended { .. })
        .then(|| {
            hook.session_crons
                .as_ref()
                .map(|crons| u16::try_from(crons.len()).unwrap_or(u16::MAX))
        })
        .flatten();
    Some(ProviderTurnObservation {
        conversation,
        event,
        interview,
        prompt: hook.prompt_id.as_deref().map(prompt_key),
        scheduled,
    })
}

/// The smallest payload that reads back as the same observation.
///
/// The helper reads Claude's full input and forwards this instead, so a long
/// prompt or answer never meets the host's request limit and no prompt or
/// message text leaves the helper.
#[must_use]
pub fn compact_turn_payload(observation: &ProviderTurnObservation) -> Option<String> {
    let session_id = observation.conversation.to_string();
    let mut payload = match &observation.event {
        ProviderTurnEvent::Submitted => {
            serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": session_id})
        }
        ProviderTurnEvent::Ended { background } => {
            let mut payload =
                serde_json::json!({"hook_event_name": "Stop", "session_id": session_id});
            if let Some(background) = background {
                // A watch is written with an empty command, which is what makes
                // it read back as a watch rather than an MCP monitor.
                let tasks = [
                    (serde_json::json!({"type": "shell"}), background.shells),
                    (
                        serde_json::json!({"type": "monitor", "command": ""}),
                        background.watches,
                    ),
                    (
                        serde_json::json!({"type": "workflow"}),
                        background.workflows,
                    ),
                    (serde_json::json!({"type": "other"}), background.others),
                ]
                .into_iter()
                .flat_map(|(task, count)| std::iter::repeat_n(task, usize::from(count)))
                .collect::<Vec<_>>();
                payload["background_tasks"] = tasks.into();
            }
            payload
        }
        ProviderTurnEvent::Failed(failure) => serde_json::json!({
            "hook_event_name": "StopFailure",
            "session_id": session_id,
            "error": failure_name(*failure),
        }),
        ProviderTurnEvent::Waiting(wait) => serde_json::json!({
            "hook_event_name": "Notification",
            "session_id": session_id,
            "notification_type": match wait {
                ProviderTurnWait::Permission => "permission_prompt",
                ProviderTurnWait::Question => "elicitation_dialog",
                ProviderTurnWait::UsageLimit => "quota_auto_resume_disabled",
            },
        }),
        ProviderTurnEvent::Denied(denial) => serde_json::json!({
            "hook_event_name": "PermissionDenied",
            "session_id": session_id,
            "tool_name": denial.tool,
            "tool_use_id": denial.call,
            "reason": denial.reason,
        }),
        ProviderTurnEvent::PermissionAsked { tool, agent, no_at } => {
            let mut payload = serde_json::json!({
                "hook_event_name": "PermissionRequest",
                "session_id": session_id,
                "tool_name": tool,
            });
            if let Some(agent) = agent {
                payload["agent_id"] = agent.as_str().into();
            }
            if let Some(no_at) = no_at {
                payload["swarm_no_at"] = (*no_at).into();
            }
            payload
        }
        ProviderTurnEvent::PlanUsage(usage) => serde_json::json!({
            "hook_event_name": "SwarmPlanUsage",
            "session_id": session_id,
            "plan_usage": usage,
        }),
        // These reach the host through the interview hook, unchanged.
        ProviderTurnEvent::Resolved
        | ProviderTurnEvent::BatchResolved { .. }
        | ProviderTurnEvent::SubagentBatchResolved { .. } => return None,
    };
    if let Some(prompt) = &observation.prompt {
        payload["prompt_id"] = prompt.as_str().into();
    }
    if let (ProviderTurnEvent::Ended { .. }, Some(count)) =
        (&observation.event, observation.scheduled)
    {
        payload["session_crons"] = std::iter::repeat_n(serde_json::json!({}), usize::from(count))
            .collect::<Vec<_>>()
            .into();
    }
    Some(payload.to_string())
}

fn background(tasks: &[ClaudeBackgroundTask<'_>]) -> ProviderTurnBackground {
    let mut counted = ProviderTurnBackground::default();
    // Every entry is in flight: Claude lists only tasks it is still running.
    for task in tasks {
        let slot = match task.kind.as_ref() {
            "shell" => &mut counted.shells,
            // A Monitor tool watch runs its command. An MCP server's monitor
            // names its server and has nothing running behind it; see
            // `ProviderTurnBackground`.
            "monitor" if task.command.is_some() && task.server.is_none() => &mut counted.watches,
            "monitor" => continue,
            "workflow" => &mut counted.workflows,
            _ => &mut counted.others,
        };
        *slot = slot.saturating_add(1);
    }
    counted
}

fn failure(error: &str) -> ProviderTurnFailure {
    match error {
        "rate_limit" => ProviderTurnFailure::RateLimit,
        "overloaded" => ProviderTurnFailure::Overloaded,
        "authentication_failed" | "oauth_org_not_allowed" | "cloud_credential_error" => {
            ProviderTurnFailure::Authentication
        }
        "billing_error" | "account_on_hold" => ProviderTurnFailure::Billing,
        "server_error" => ProviderTurnFailure::Server,
        _ => ProviderTurnFailure::Other,
    }
}

const fn failure_name(failure: ProviderTurnFailure) -> &'static str {
    match failure {
        ProviderTurnFailure::RateLimit => "rate_limit",
        ProviderTurnFailure::Overloaded => "overloaded",
        ProviderTurnFailure::Authentication => "authentication_failed",
        ProviderTurnFailure::Billing => "billing_error",
        ProviderTurnFailure::Server => "server_error",
        ProviderTurnFailure::Other => "unknown",
    }
}

/// Bounded the same way on both sides, so a refusal and its batch still match.
fn call_id(id: &str) -> String {
    bounded(id, MAX_TOOL_CALL_ID_CHARS)
}

/// Claude's prompt ids are UUIDs; anything longer is cut the same way on the
/// helper and the host, so a submit and its `Stop` still match.
fn prompt_key(id: &str) -> String {
    bounded(id, MAX_PROMPT_ID_CHARS)
}

/// Cut the same way on the helper and the host, so a subagent's dialog and its
/// batch still match (ADR 0237).
fn agent_key(id: &str) -> String {
    bounded(id, MAX_AGENT_ID_CHARS)
}

pub(crate) fn bounded(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONVERSATION: &str = "00000000-0000-0000-0000-000000000001";

    fn read(value: &serde_json::Value) -> Option<ProviderTurnObservation> {
        read_claude_turn_event(&serde_json::to_vec(value).unwrap())
    }

    fn hook(name: &str) -> serde_json::Value {
        serde_json::json!({
            "hook_event_name": name,
            "session_id": CONVERSATION,
            "transcript_path": "/private/transcript.jsonl",
            "cwd": "/private/workspace",
            "prompt_id": "550e8400-e29b-41d4-a716-446655440000",
            "permission_mode": "auto",
        })
    }

    fn event(value: &serde_json::Value) -> Option<ProviderTurnEvent> {
        read(value).map(|observation| observation.event)
    }

    /// Shapes measured from Claude Code 2.1.310 on 2026-10-23, not the docs.
    #[test]
    fn each_turn_hook_reads_as_what_it_means() {
        let mut submit = hook("UserPromptSubmit");
        submit["prompt"] = "private prompt text".into();
        assert_eq!(event(&submit), Some(ProviderTurnEvent::Submitted));

        let mut stop = hook("Stop");
        stop["last_assistant_message"] = "private answer".into();
        stop["stop_hook_active"] = false.into();
        stop["session_crons"] = serde_json::json!([]);
        stop["background_tasks"] = serde_json::json!([
            {"id": "bt3oi8uod", "type": "shell", "status": "running", "description": "Sleep", "command": "sleep 25"},
            {"id": "b0shd59sm", "type": "shell", "status": "running", "description": "Sleep", "command": "sleep 12"},
            {"id": "m1", "type": "monitor", "status": "running", "server": "s", "tool": "t"},
            {"id": "w1", "type": "workflow", "status": "running", "name": "review"},
            {"id": "a1", "type": "subagent", "status": "running", "agent_type": "Explore"},
            {"id": "c1", "type": "cloud session", "status": "running"},
        ]);
        assert_eq!(
            event(&stop),
            Some(ProviderTurnEvent::Ended {
                background: Some(ProviderTurnBackground {
                    shells: 2,
                    watches: 0,
                    workflows: 1,
                    others: 2,
                }),
            })
        );
        stop["background_tasks"] = serde_json::json!([]);
        assert_eq!(
            event(&stop),
            Some(ProviderTurnEvent::Ended {
                background: Some(ProviderTurnBackground::default()),
            })
        );
        // Absent when Claude cannot reach its task registry: unknown, not none.
        stop.as_object_mut().unwrap().remove("background_tasks");
        assert_eq!(
            event(&stop),
            Some(ProviderTurnEvent::Ended { background: None })
        );

        for (error, expected) in [
            ("rate_limit", ProviderTurnFailure::RateLimit),
            ("overloaded", ProviderTurnFailure::Overloaded),
            ("authentication_failed", ProviderTurnFailure::Authentication),
            ("oauth_org_not_allowed", ProviderTurnFailure::Authentication),
            (
                "cloud_credential_error",
                ProviderTurnFailure::Authentication,
            ),
            ("billing_error", ProviderTurnFailure::Billing),
            ("account_on_hold", ProviderTurnFailure::Billing),
            ("server_error", ProviderTurnFailure::Server),
            ("max_output_tokens", ProviderTurnFailure::Other),
            ("a_future_error", ProviderTurnFailure::Other),
        ] {
            let mut failed = hook("StopFailure");
            failed["error"] = error.into();
            failed["last_assistant_message"] = "API Error: private".into();
            assert_eq!(
                event(&failed),
                Some(ProviderTurnEvent::Failed(expected)),
                "{error}"
            );
        }
    }

    #[test]
    fn only_notifications_that_mean_waiting_are_read() {
        for (kind, expected) in [
            ("permission_prompt", Some(ProviderTurnWait::Permission)),
            ("elicitation_dialog", Some(ProviderTurnWait::Question)),
            (
                "quota_auto_resume_stale",
                Some(ProviderTurnWait::UsageLimit),
            ),
            (
                "quota_auto_resume_disabled",
                Some(ProviderTurnWait::UsageLimit),
            ),
            ("quota_auto_resume_fired", None),
            ("idle_prompt", None),
            ("agent_needs_input", None),
            ("auth_success", None),
        ] {
            let mut notification = hook("Notification");
            notification["notification_type"] = kind.into();
            notification["message"] = "private".into();
            assert_eq!(
                event(&notification),
                expected.map(ProviderTurnEvent::Waiting),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_denial_keeps_the_tool_and_reason_and_never_the_input() {
        let mut denied = hook("PermissionDenied");
        denied["tool_name"] = "Bash".into();
        denied["tool_input"] = serde_json::json!({"command": "rm -rf /private/secret"});
        denied["tool_use_id"] = "toolu_1".into();
        denied["reason"] = "[Irreversible Local Destruction]".into();
        let observation = read(&denied).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::Denied(ProviderDenial {
                tool: "Bash".into(),
                reason: "[Irreversible Local Destruction]".into(),
                call: Some("toolu_1".into()),
            })
        );
        assert!(!format!("{observation:?}").contains("secret"));

        denied["tool_name"] = "x".repeat(500).into();
        denied["reason"] = format!("line\nbreak{}", "y".repeat(500)).into();
        let ProviderTurnEvent::Denied(bounded) = read(&denied).unwrap().event else {
            panic!("expected a denial");
        };
        assert_eq!(bounded.tool.chars().count(), MAX_DENIED_TOOL_CHARS);
        assert_eq!(bounded.reason.chars().count(), MAX_DENIAL_REASON_CHARS);
        assert!(!bounded.reason.contains('\n'));
    }

    #[test]
    fn a_permission_dialog_names_its_tool_and_never_its_input() {
        let mut asked = hook("PermissionRequest");
        asked["tool_name"] = "Artifact".into();
        asked["tool_input"] = serde_json::json!({"url": "https://private.example/secret"});
        asked["permission_suggestions"] = serde_json::json!([{"type": "addRules"}]);
        let observation = read(&asked).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::PermissionAsked {
                tool: "Artifact".into(),
                agent: None,
                no_at: None,
            }
        );
        assert!(!observation.interview);
        assert!(!format!("{observation:?}").contains("secret"));
        let compact = compact_turn_payload(&observation).unwrap();
        assert!(!compact.contains("secret") && !compact.contains("addRules"));
        assert_eq!(
            read_claude_turn_event(compact.as_bytes()).unwrap().event,
            observation.event
        );

        asked["tool_name"] = "x".repeat(500).into();
        let Some(ProviderTurnEvent::PermissionAsked { tool, .. }) = event(&asked) else {
            panic!("expected a permission dialog");
        };
        assert_eq!(tool.chars().count(), MAX_PERMISSION_TOOL_CHARS);
        let mut nameless = hook("PermissionRequest");
        nameless["tool_input"] = serde_json::json!({});
        assert_eq!(event(&nameless), None, "a dialog with no tool says nothing");
    }

    /// ADR 0236, measured on 2.1.339: a subagent's dialog fires
    /// `PermissionRequest` with its `agent_id` under the main session's id,
    /// and the notification that it waits comes with none.
    #[test]
    fn a_subagents_permission_dialog_names_the_main_sessions_wait() {
        let mut asked = hook("PermissionRequest");
        asked["agent_id"] = "a1".into();
        asked["agent_type"] = "general-purpose".into();
        asked["tool_name"] = "Bash".into();
        asked["tool_input"] = serde_json::json!({"command": "touch private-file"});
        let observation = read(&asked).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::PermissionAsked {
                tool: "Bash".into(),
                agent: Some("a1".into()),
                no_at: None,
            }
        );
        assert!(!format!("{observation:?}").contains("private-file"));
        let compact = compact_turn_payload(&observation).unwrap();
        assert!(
            !compact.contains("private-file") && !compact.contains("general-purpose"),
            "{compact}"
        );
        assert_eq!(
            read_claude_turn_event(compact.as_bytes()).unwrap().event,
            observation.event
        );

        // Nothing else a subagent does is the main session's turn, apart from
        // the batch that answers its dialog (ADR 0237).
        for (name, tool) in [
            ("Stop", None),
            ("StopFailure", None),
            ("UserPromptSubmit", None),
            ("PermissionDenied", Some("Bash")),
            ("PreToolUse", Some("AskUserQuestion")),
            ("PostToolUse", Some("AskUserQuestion")),
            ("PostToolUse", Some("Bash")),
            ("SubagentStop", None),
        ] {
            let mut child = hook(name);
            child["agent_id"] = "a1".into();
            if let Some(tool) = tool {
                child["tool_name"] = tool.into();
            }
            assert!(read(&child.clone()).is_none(), "{name}");
            if name != "SubagentStop" && tool != Some("Bash") {
                child.as_object_mut().unwrap().remove("agent_id");
                assert!(read(&child).is_some(), "{name} from the main session");
            }
        }
        let mut notified = hook("Notification");
        notified["notification_type"] = "permission_prompt".into();
        notified["agent_id"] = "a1".into();
        assert_eq!(event(&notified), None);
    }

    /// ADR 0236: the dialog names the tool's action when its input gives one
    /// as a single word, so an Artifact read and an Artifact publish differ.
    #[test]
    fn a_permission_dialog_names_its_action_only_when_it_is_a_word() {
        let named = |input: serde_json::Value| {
            let mut asked = hook("PermissionRequest");
            asked["tool_name"] = "Artifact".into();
            asked["tool_input"] = input;
            match event(&asked) {
                Some(ProviderTurnEvent::PermissionAsked { tool, .. }) => tool,
                other => panic!("expected a permission dialog, got {other:?}"),
            }
        };
        assert_eq!(
            named(serde_json::json!({"action": "read", "url": "https://private.example/secret"})),
            "Artifact (read)"
        );
        assert_eq!(
            named(serde_json::json!({"url": "https://private.example/a", "action": "publish"})),
            "Artifact (publish)"
        );
        for not_a_word in [
            serde_json::json!({"action": "https://private.example/secret"}),
            serde_json::json!({"action": "Read"}),
            serde_json::json!({"action": "read it now"}),
            serde_json::json!({"action": "_read"}),
            serde_json::json!({"action": ""}),
            serde_json::json!({"action": "a".repeat(MAX_PERMISSION_ACTION_CHARS + 1)}),
            serde_json::json!({"action": 5}),
            serde_json::json!({"action": {"nested": "read"}}),
            serde_json::json!({}),
            serde_json::json!("a string input"),
            serde_json::json!(["read"]),
            serde_json::json!(7),
            serde_json::json!(true),
            serde_json::Value::Null,
        ] {
            assert_eq!(named(not_a_word.clone()), "Artifact", "{not_a_word}");
        }
        assert_eq!(
            named(serde_json::json!({"action": "a".repeat(MAX_PERMISSION_ACTION_CHARS)})).len(),
            "Artifact ()".len() + MAX_PERMISSION_ACTION_CHARS
        );

        // A long tool name and its action are cut together.
        let mut long = hook("PermissionRequest");
        long["tool_name"] = "x".repeat(60).into();
        long["tool_input"] = serde_json::json!({"action": "publish"});
        let Some(ProviderTurnEvent::PermissionAsked { tool, .. }) = event(&long) else {
            panic!("expected a permission dialog");
        };
        assert_eq!(tool.chars().count(), MAX_PERMISSION_TOOL_CHARS);

        // Only the dialog reads it: a refusal still names the tool alone.
        let mut denied = hook("PermissionDenied");
        denied["tool_name"] = "Artifact".into();
        denied["tool_input"] = serde_json::json!({"action": "read"});
        let Some(ProviderTurnEvent::Denied(denial)) = event(&denied) else {
            panic!("expected a denial");
        };
        assert_eq!(denial.tool, "Artifact");
    }

    /// ADR 0275: the helper says when Swarm answers the dialog no, it crosses
    /// to the host, and it goes with the dialog it was said about.
    #[test]
    fn a_dialog_says_when_swarm_answers_it_and_a_question_never_does() {
        let at = 1_797_000_000;
        let mut asked = hook("PermissionRequest");
        asked["tool_name"] = "Artifact".into();
        asked["tool_input"] = serde_json::json!({"action": "read"});
        let mut observation = read(&asked).unwrap();
        observation.answered_no_from(at);
        let compact = compact_turn_payload(&observation).unwrap();
        let received = read_claude_turn_event(compact.as_bytes()).unwrap().event;
        let ProviderTurnEvent::PermissionAsked { no_at, .. } = &received else {
            panic!("expected a permission dialog");
        };
        assert_eq!(*no_at, Some(at + 30 * 60));

        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&received);
        assert_eq!(turn.permission_no_at, Some(at + 30 * 60));
        turn.apply(&ProviderTurnEvent::BatchResolved { calls: Vec::new() });
        assert_eq!(turn.permission_no_at, None);

        for question in ["AskUserQuestion", "ExitPlanMode"] {
            asked["tool_name"] = question.into();
            let mut observation = read(&asked).unwrap();
            observation.answered_no_from(at);
            let ProviderTurnEvent::PermissionAsked { no_at, .. } = observation.event else {
                panic!("expected a permission dialog");
            };
            assert_eq!(no_at, None, "{question}");
        }
        let mut stopped = read(&hook("Stop")).unwrap();
        let before = stopped.clone();
        stopped.answered_no_from(at);
        assert_eq!(stopped, before);
    }

    #[test]
    fn a_permission_dialogs_tool_lasts_until_its_call_resolves_or_the_turn_ends() {
        let asked = ProviderTurnEvent::PermissionAsked {
            tool: "Artifact".into(),
            agent: None,
            no_at: None,
        };
        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&asked);
        assert_eq!(
            turn.waiting, None,
            "a dialog is not a wait until Claude says so"
        );
        assert_eq!(turn.permission_tool.as_deref(), Some("Artifact"));
        turn.apply(&ProviderTurnEvent::Waiting(ProviderTurnWait::Permission));
        assert_eq!(turn.waiting, Some(ProviderTurnWait::Permission));
        assert_eq!(turn.permission_tool.as_deref(), Some("Artifact"));
        turn.apply(&ProviderTurnEvent::BatchResolved {
            calls: vec!["toolu_1".into()],
        });
        assert_eq!(turn.waiting, None);
        assert_eq!(turn.permission_tool, None, "answered, so it asks nothing");

        for end in [
            ProviderTurnEvent::Ended { background: None },
            ProviderTurnEvent::Failed(ProviderTurnFailure::Other),
        ] {
            turn.apply(&ProviderTurnEvent::Submitted);
            turn.apply(&asked);
            turn.apply(&end);
            assert_eq!(turn.permission_tool, None, "{end:?} ends the dialog");
        }
    }

    /// ADR 0237, measured on 2.1.340: a background subagent's dialog opens,
    /// the main session's turn ends, and only then does Claude say it waits.
    /// The main session's Stop is not that dialog's answer; the subagent's own
    /// batch is, allowed or denied.
    #[test]
    fn a_subagents_dialog_outlives_the_main_sessions_turn_until_its_batch() {
        let mut turn = ProviderTurn::default();
        let mut apply = |value: &serde_json::Value| {
            let observation = read(value).expect("a turn hook");
            turn.apply(&observation.event);
            turn.clone()
        };
        let mut launched = hook("PostToolBatch");
        launched["tool_calls"] = serde_json::json!([{"tool_use_id": "toolu_agent"}]);
        let mut asked = hook("PermissionRequest");
        asked["agent_id"] = "a1".into();
        asked["tool_name"] = "Artifact".into();
        asked["tool_input"] =
            serde_json::json!({"action": "read", "url": "https://private.example/x"});
        let mut stopped = hook("Stop");
        stopped["background_tasks"] = serde_json::json!([{"type": "subagent"}]);
        let mut notified = hook("Notification");
        notified["notification_type"] = "permission_prompt".into();
        let mut answered = hook("PostToolBatch");
        answered["agent_id"] = "a1".into();
        answered["tool_calls"] = serde_json::json!([{"tool_use_id": "toolu_read"}]);

        apply(&hook("UserPromptSubmit"));
        apply(&launched);
        apply(&asked);
        let after_stop = apply(&stopped);
        assert_eq!(
            after_stop.permission_tool.as_deref(),
            Some("Artifact (read)")
        );
        let waiting = apply(&notified);
        assert_eq!(waiting.waiting, Some(ProviderTurnWait::Permission));
        assert_eq!(
            waiting.permission_tool.as_deref(),
            Some("Artifact (read)"),
            "the wait Claude reports after the main Stop is the subagent's dialog"
        );

        // Nothing the main session does next answers it, nor another
        // subagent's batch.
        let mut other = answered.clone();
        other["agent_id"] = "a2".into();
        for main in [
            hook("UserPromptSubmit"),
            launched.clone(),
            stopped.clone(),
            hook("StopFailure"),
            other,
        ] {
            let held = apply(&main);
            assert_eq!(held.waiting, Some(ProviderTurnWait::Permission), "{main}");
            assert_eq!(
                held.permission_tool.as_deref(),
                Some("Artifact (read)"),
                "{main}"
            );
        }

        // A question the main session asks takes the one wait, as before, and
        // answering it ends that question without ending the dialog's name.
        let mut question = hook("PreToolUse");
        question["tool_name"] = "AskUserQuestion".into();
        assert_eq!(apply(&question).waiting, Some(ProviderTurnWait::Question));
        question["hook_event_name"] = "PostToolUse".into();
        let after_question = apply(&question);
        assert_eq!(after_question.waiting, None, "the question was answered");
        assert_eq!(
            after_question.permission_tool.as_deref(),
            Some("Artifact (read)")
        );
        apply(&notified);

        let resolved = apply(&answered);
        assert_eq!(resolved.waiting, None, "its own batch answers it");
        assert_eq!(resolved.permission_tool, None);
        assert_eq!(resolved.permission_agent, None);
    }

    /// ADR 0237: Claude lists every subagent it still runs on a Stop, so one
    /// that lists none proves no subagent's dialog is open. A Stop that could
    /// not list, or still lists one, proves nothing.
    #[test]
    fn a_stop_that_lists_no_subagent_ends_a_subagents_dialog() {
        let asked = ProviderTurnEvent::PermissionAsked {
            tool: "Bash".into(),
            agent: Some("a1".into()),
            no_at: None,
        };
        let running = |others, workflows| {
            Some(ProviderTurnBackground {
                shells: 1,
                watches: 0,
                workflows,
                others,
            })
        };
        for (background, kept) in [
            (None, true),
            (running(1, 0), true),
            (running(0, 1), true),
            (running(0, 0), false),
            (Some(ProviderTurnBackground::default()), false),
        ] {
            let mut turn = ProviderTurn::default();
            turn.apply(&ProviderTurnEvent::Submitted);
            turn.apply(&asked);
            turn.apply(&ProviderTurnEvent::Waiting(ProviderTurnWait::Permission));
            turn.apply(&ProviderTurnEvent::Ended { background });
            assert_eq!(turn.permission_tool.is_some(), kept, "{background:?}");
            assert_eq!(
                turn.waiting == Some(ProviderTurnWait::Permission),
                kept,
                "{background:?}"
            );
        }

        // A later dialog of the main session's own is the main session's again.
        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&asked);
        turn.apply(&ProviderTurnEvent::PermissionAsked {
            tool: "Edit".into(),
            agent: None,
            no_at: None,
        });
        turn.apply(&ProviderTurnEvent::Ended { background: None });
        assert_eq!(turn.permission_tool, None);
    }

    #[test]
    fn a_subagents_batch_names_only_its_agent_and_still_goes_to_capture() {
        let mut answered = hook("PostToolBatch");
        answered["agent_id"] = "a".repeat(MAX_AGENT_ID_CHARS + 10).into();
        answered["tool_calls"] =
            serde_json::json!([{"tool_use_id": "toolu_1", "tool_response": "private-output"}]);
        let observation = read(&answered).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::SubagentBatchResolved {
                agent: "a".repeat(MAX_AGENT_ID_CHARS)
            }
        );
        assert!(
            observation.interview,
            "native interview capture still sees it"
        );
        assert_eq!(compact_turn_payload(&observation), None);

        let mut asked = hook("PermissionRequest");
        asked["agent_id"] = answered["agent_id"].clone();
        asked["tool_name"] = "Bash".into();
        let Some(ProviderTurnEvent::PermissionAsked { agent, .. }) = event(&asked) else {
            panic!("expected a permission dialog");
        };
        assert_eq!(
            agent.as_deref(),
            Some("a".repeat(MAX_AGENT_ID_CHARS).as_str()),
            "bounded the same way, so the dialog and its batch still match"
        );
    }

    #[test]
    fn questions_are_read_from_the_interview_hooks_and_still_go_to_capture() {
        let mut asked = hook("PreToolUse");
        asked["tool_name"] = "AskUserQuestion".into();
        let observation = read(&asked).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::Waiting(ProviderTurnWait::Question)
        );
        assert!(observation.interview);

        asked["hook_event_name"] = "PostToolUse".into();
        assert_eq!(read(&asked).unwrap().event, ProviderTurnEvent::Resolved);
        let batch = hook("PostToolBatch");
        assert_eq!(
            read(&batch).unwrap().event,
            ProviderTurnEvent::BatchResolved { calls: Vec::new() }
        );
        assert!(read(&batch).unwrap().interview);

        // Any other tool says nothing about the turn.
        asked["hook_event_name"] = "PreToolUse".into();
        asked["tool_name"] = "Bash".into();
        assert_eq!(read(&asked), None);
    }

    #[test]
    fn subagent_malformed_oversized_and_unrelated_hooks_produce_nothing() {
        let mut child = hook("Stop");
        child["agent_id"] = "a1".into();
        assert_eq!(read(&child), None);
        for name in [
            "SubagentStop",
            "SessionStart",
            "SessionEnd",
            "PreCompact",
            "PermissionRequest",
        ] {
            assert_eq!(read(&hook(name)), None, "{name}");
        }
        let mut wrong = hook("Stop");
        wrong["session_id"] = "not-a-conversation".into();
        assert_eq!(read(&wrong), None);
        assert_eq!(read_claude_turn_event(b"{not json"), None);
        assert_eq!(
            read_claude_turn_event(&vec![b' '; MAX_PROVIDER_TURN_INPUT_BYTES + 1]),
            None
        );
    }

    #[test]
    fn the_compact_payload_reads_back_as_the_same_observation_without_content() {
        let mut stop = hook("Stop");
        stop["last_assistant_message"] = "private answer".repeat(10_000).into();
        stop["background_tasks"] =
            serde_json::json!([{"type": "shell"}, {"type": "subagent"}, {"type": "workflow"}]);
        let mut denied = hook("PermissionDenied");
        denied["tool_name"] = "Bash".into();
        denied["tool_use_id"] = "toolu_01Q8hrpWNB".into();
        denied["reason"] = "[Data Exfiltration]".into();
        let mut failed = hook("StopFailure");
        failed["error"] = "overloaded".into();
        let mut waiting = hook("Notification");
        waiting["notification_type"] = "quota_auto_resume_stale".into();
        let mut submit = hook("UserPromptSubmit");
        submit["prompt"] = "private prompt".into();
        for original in [stop, denied, failed, waiting, submit] {
            let observation = read(&original).unwrap();
            let compact = compact_turn_payload(&observation).unwrap();
            assert!(compact.len() < 1024, "{compact}");
            assert!(!compact.contains("private"));
            assert_eq!(
                read_claude_turn_event(compact.as_bytes()),
                Some(observation)
            );
        }
        let mut stop = hook("Stop");
        stop.as_object_mut().unwrap().remove("background_tasks");
        let observation = read(&stop).unwrap();
        let compact = compact_turn_payload(&observation).unwrap();
        assert_eq!(
            read_claude_turn_event(compact.as_bytes()),
            Some(observation)
        );
    }

    /// Measured on Claude Code 2.1.318 on 2026-11-05 (ADR 0156): a submit and
    /// the `Stop` that ends its turn carry the same `prompt_id`, and every
    /// `Stop` lists `session_crons`. Maintenance admission needs both, so both
    /// must survive the helper's compact form.
    #[test]
    fn a_stop_names_its_prompt_and_its_crons_and_both_survive_the_compact_form() {
        let observed = |value: &serde_json::Value| {
            let observation = read(value).unwrap();
            (observation.prompt, observation.scheduled)
        };
        let prompt = Some("550e8400-e29b-41d4-a716-446655440000".to_owned());
        assert_eq!(observed(&hook("UserPromptSubmit")), (prompt.clone(), None));

        let mut stop = hook("Stop");
        assert_eq!(
            observed(&stop),
            (prompt.clone(), None),
            "no list is unknown"
        );
        stop["session_crons"] = serde_json::json!([]);
        assert_eq!(observed(&stop), (prompt.clone(), Some(0)));
        stop["session_crons"] = serde_json::json!([
            {"id": "c1", "cron": "*/5 * * * *", "prompt": "private"},
            {"id": "c2", "cron": "0 9 * * *", "prompt": "private"},
        ]);
        assert_eq!(observed(&stop), (prompt.clone(), Some(2)));
        let observation = read(&stop).unwrap();
        let compact = compact_turn_payload(&observation).unwrap();
        assert!(!compact.contains("private"), "{compact}");
        assert_eq!(
            read_claude_turn_event(compact.as_bytes()),
            Some(observation)
        );

        // Only a Stop's list means "scheduled after this turn".
        let mut denied = hook("PermissionDenied");
        denied["tool_name"] = "Bash".into();
        denied["session_crons"] = serde_json::json!([{"id": "c1"}]);
        assert_eq!(observed(&denied), (prompt, None));

        let mut long = hook("UserPromptSubmit");
        long["prompt_id"] = "p".repeat(500).into();
        assert_eq!(observed(&long).0.map(|id| id.len()), Some(64));
        long.as_object_mut().unwrap().remove("prompt_id");
        assert_eq!(observed(&long), (None, None));
    }

    /// Measured on live workers on 2026-10-24: Swarm Next listed one MCP
    /// `monitor` and Platform three, with neither a process nor a footer
    /// count behind them. On that Claude (2.1.310) a Monitor tool watch was
    /// listed as a shell.
    #[test]
    fn an_mcp_monitor_is_not_work_and_an_older_engine_s_count_is_ignored() {
        let mut stop = hook("Stop");
        stop["background_tasks"] = serde_json::json!([
            {"id": "m1", "type": "monitor", "status": "running", "server": "s", "tool": "t"},
            {"id": "m2", "type": "monitor", "status": "running", "server": "s", "tool": "u"},
        ]);
        let Some(ProviderTurnEvent::Ended {
            background: Some(left),
        }) = event(&stop)
        else {
            panic!("a Stop with a task list ends the turn with that list");
        };
        assert!(!left.is_running());

        stop["background_tasks"] = serde_json::json!([
            {"id": "bwthnd08i", "type": "shell", "status": "running",
             "description": "tick after 25 seconds", "command": "sleep 25; echo tick"},
        ]);
        assert_eq!(
            event(&stop),
            Some(ProviderTurnEvent::Ended {
                background: Some(ProviderTurnBackground {
                    shells: 1,
                    ..ProviderTurnBackground::default()
                }),
            })
        );

        // The engine running before this release reports them as a count.
        let older: ProviderTurn = serde_json::from_value(serde_json::json!({
            "sequence": 32,
            "phase": "ended",
            "background": {"shells": 0, "monitors": 3, "workflows": 0, "others": 0},
        }))
        .unwrap();
        assert!(!older.background.unwrap().is_running());
    }

    /// Operator, 2026-12-01: a worker watching its CI read Resting beside
    /// "1 monitor still running". Measured on Claude Code 2.1.334 the same day,
    /// with a Monitor watch, a background agent and a background shell
    /// running: the watch is listed as a `monitor` carrying its `command`, and
    /// no `server`. These are the entries of that first `Stop`, ids and all.
    #[test]
    fn a_monitor_tool_watch_is_work_and_survives_the_compact_form() {
        let mut stop = hook("Stop");
        stop["background_tasks"] = serde_json::json!([
            {"id": "bumjoupfd", "type": "monitor", "status": "running",
             "description": "sleep 45 then tick", "command": "sleep 45; echo tick"},
            {"id": "a3cde9c9b65eaa04b", "type": "subagent", "status": "running",
             "description": "Background sleep agent", "agent_type": "general-purpose"},
            {"id": "b1fdbdita", "type": "shell", "status": "running",
             "description": "Sleep 40 seconds in background", "command": "sleep 40"},
        ]);
        let observation = read(&stop).unwrap();
        assert_eq!(
            observation.event,
            ProviderTurnEvent::Ended {
                background: Some(ProviderTurnBackground {
                    shells: 1,
                    watches: 1,
                    workflows: 0,
                    others: 1,
                }),
            }
        );
        let compact = compact_turn_payload(&observation).unwrap();
        assert!(!compact.contains("sleep"), "{compact}");
        assert_eq!(
            read_claude_turn_event(compact.as_bytes()),
            Some(observation)
        );

        // The last task left, as that session's fourth Stop listed it.
        stop["background_tasks"] = serde_json::json!([
            {"id": "bumjoupfd", "type": "monitor", "status": "running",
             "description": "sleep 45 then tick", "command": "sleep 45; echo tick"},
        ]);
        let Some(ProviderTurnEvent::Ended {
            background: Some(left),
        }) = event(&stop)
        else {
            panic!("a Stop with a task list ends the turn with that list");
        };
        assert!(left.is_running(), "the watch alone is still running");

        // A monitor naming an MCP server is still not work, even with a command.
        stop["background_tasks"] = serde_json::json!([
            {"id": "m1", "type": "monitor", "status": "running",
             "server": "s", "tool": "t", "command": "x"},
        ]);
        let Some(ProviderTurnEvent::Ended {
            background: Some(left),
        }) = event(&stop)
        else {
            panic!("a Stop with a task list ends the turn with that list");
        };
        assert!(!left.is_running());

        // A host from before this reports no watches at all.
        let older: ProviderTurn = serde_json::from_value(serde_json::json!({
            "sequence": 7,
            "phase": "ended",
            "background": {"shells": 1, "workflows": 0, "others": 0},
        }))
        .unwrap();
        assert_eq!(older.background.unwrap().watches, 0);
    }

    #[test]
    fn a_turn_opens_on_a_prompt_and_closes_on_its_end() {
        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        assert_eq!(turn.phase, ProviderTurnPhase::Working);
        turn.apply(&ProviderTurnEvent::Waiting(ProviderTurnWait::Question));
        assert_eq!(turn.waiting, Some(ProviderTurnWait::Question));
        turn.apply(&ProviderTurnEvent::Resolved);
        assert_eq!(turn.waiting, None);
        let left = ProviderTurnBackground {
            shells: 1,
            ..ProviderTurnBackground::default()
        };
        turn.apply(&ProviderTurnEvent::Ended {
            background: Some(left),
        });
        assert_eq!(turn.phase, ProviderTurnPhase::Ended);
        assert_eq!(turn.background, Some(left));
        assert_eq!(turn.sequence, 4);
    }

    #[test]
    fn a_failure_is_kept_until_the_next_turn_and_a_usage_wait_survives_it() {
        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&ProviderTurnEvent::Failed(ProviderTurnFailure::RateLimit));
        assert_eq!(turn.phase, ProviderTurnPhase::Failed);
        turn.apply(&ProviderTurnEvent::Waiting(ProviderTurnWait::UsageLimit));
        // Resolving a tool batch is not answering a usage limit.
        turn.apply(&ProviderTurnEvent::Resolved);
        assert_eq!(turn.waiting, Some(ProviderTurnWait::UsageLimit));
        assert_eq!(turn.failure, Some(ProviderTurnFailure::RateLimit));
        turn.apply(&ProviderTurnEvent::Submitted);
        assert_eq!(turn.failure, None);
        assert_eq!(turn.waiting, None);
    }

    /// Measured: a message typed while Claude streams fires `UserPromptSubmit` at
    /// once, under the running prompt's id. It is part of the same turn.
    #[test]
    fn a_message_typed_mid_turn_keeps_what_the_turn_recorded() {
        let mut turn = ProviderTurn::default();
        let denial = ProviderDenial {
            tool: "Bash".into(),
            reason: "[Data Exfiltration]".into(),
            call: Some("toolu_1".into()),
        };
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&ProviderTurnEvent::Denied(denial.clone()));
        turn.apply(&ProviderTurnEvent::Submitted);
        assert_eq!(turn.denial, Some(denial.clone()));
        turn.apply(&ProviderTurnEvent::Ended { background: None });
        assert_eq!(turn.denial, Some(denial), "kept after the turn ends");
        turn.apply(&ProviderTurnEvent::Submitted);
        assert_eq!(turn.denial, None, "a new turn starts clean");
    }

    /// Measured on 2.1.310 on 2026-10-25 with a session-only `hard_deny`
    /// rule: `PermissionDenied` names the refused call, and the batch it was
    /// in resolves straight after, naming it too. Platform carried on past a
    /// refusal for 45 minutes of one turn while the roster kept showing it.
    #[test]
    fn a_refusal_clears_once_claude_runs_something_else_and_stays_if_it_stopped() {
        let mut denied = hook("PermissionDenied");
        denied["tool_name"] = "Bash".into();
        denied["tool_input"] = serde_json::json!({"command": "echo swarmprobeblock"});
        denied["tool_use_id"] = "toolu_01Q8hrpWNB".into();
        denied["reason"] =
            "The server-side auto mode classifier judged this action dangerous (it gave no explanation)"
                .into();
        let batch = |id: &str, response: &str| {
            let mut batch = hook("PostToolBatch");
            batch["tool_calls"] = serde_json::json!([{
                "tool_name": "Bash",
                "tool_input": {"command": "private command"},
                "tool_use_id": id,
                "tool_response": response,
            }]);
            event(&batch).unwrap()
        };
        let refused = event(&denied).unwrap();
        let refused_batch = batch(
            "toolu_01Q8hrpWNB",
            "Permission for this action was denied by the Claude Code auto mode classifier.",
        );

        let mut carried_on = ProviderTurn::default();
        carried_on.apply(&ProviderTurnEvent::Submitted);
        carried_on.apply(&refused);
        carried_on.apply(&refused_batch);
        assert!(
            carried_on.denial.is_some(),
            "its own batch is not moving on"
        );
        carried_on.apply(&batch("toolu_01Vo3NLY2X", "carried-on"));
        assert_eq!(carried_on.denial, None);

        let mut stopped = ProviderTurn::default();
        stopped.apply(&ProviderTurnEvent::Submitted);
        stopped.apply(&refused);
        stopped.apply(&refused_batch);
        stopped.apply(&ProviderTurnEvent::Ended {
            background: Some(ProviderTurnBackground::default()),
        });
        assert!(stopped.denial.is_some(), "what stopped the worker is kept");

        // A refusal that names no call cannot be told from its own batch.
        let mut unnamed = ProviderTurn::default();
        denied.as_object_mut().unwrap().remove("tool_use_id");
        unnamed.apply(&event(&denied).unwrap());
        unnamed.apply(&batch("toolu_01Vo3NLY2X", "carried-on"));
        assert!(unnamed.denial.is_some());
    }

    #[test]
    fn a_plan_reading_is_kept_newest_first_and_changes_nothing_about_the_turn() {
        let reading = |read_at: i64, used_percent: u8| {
            ProviderTurnEvent::PlanUsage(PlanUsage {
                read_at,
                five_hour: None,
                seven_day: Some(crate::PlanUsageWindow {
                    used_percent,
                    resets_at: 1_797_357_600,
                }),
                account: None,
                plan: None,
            })
        };
        let mut turn = ProviderTurn::default();
        turn.apply(&ProviderTurnEvent::Submitted);
        turn.apply(&ProviderTurnEvent::Waiting(ProviderTurnWait::Permission));
        turn.apply(&ProviderTurnEvent::PermissionAsked {
            tool: "Bash".into(),
            agent: None,
            no_at: None,
        });
        let before = turn.clone();
        turn.apply(&reading(20, 18));
        assert_eq!(
            ProviderTurn {
                sequence: before.sequence,
                plan_usage: None,
                ..turn.clone()
            },
            before,
            "the turn is as it was"
        );
        // A run that finished late does not replace a newer reading.
        turn.apply(&reading(10, 17));
        assert_eq!(turn.plan_usage.as_ref().unwrap().read_at, 20);
        turn.apply(&reading(30, 19));
        assert_eq!(
            turn.plan_usage
                .as_ref()
                .unwrap()
                .seven_day
                .unwrap()
                .used_percent,
            19
        );
        // It crosses to the API with the rest of the report, and an engine
        // that predates it sends a report the API still reads.
        let wire = serde_json::to_string(&turn).unwrap();
        assert_eq!(
            serde_json::from_str::<ProviderTurn>(&wire)
                .unwrap()
                .plan_usage,
            turn.plan_usage
        );
        let old = serde_json::json!({"sequence": 1, "phase": "ended"});
        assert_eq!(
            serde_json::from_value::<ProviderTurn>(old)
                .unwrap()
                .plan_usage,
            None
        );
    }
}
