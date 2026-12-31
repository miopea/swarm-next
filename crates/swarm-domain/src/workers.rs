use crate::{HiveId, ProviderConversationId, ProviderKind, WorkerSessionId};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkerId(Uuid);

impl WorkerId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for WorkerId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for WorkerId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for WorkerId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(value).map(Self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerRole {
    Queen,
    Worker,
}

impl fmt::Display for WorkerRole {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Queen => "queen",
            Self::Worker => "worker",
        })
    }
}

impl FromStr for WorkerRole {
    type Err = ParseWorkerRoleError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "queen" => Ok(Self::Queen),
            "worker" => Ok(Self::Worker),
            _ => Err(ParseWorkerRoleError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseWorkerRoleError;

impl fmt::Display for ParseWorkerRoleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown worker role")
    }
}

impl std::error::Error for ParseWorkerRoleError {}

/// Presence can restrict automation, never promote an experimental provider.
#[must_use]
pub fn permits_automation_in(provider: ProviderKind, presence: crate::PresenceMode) -> bool {
    presence != crate::PresenceMode::NightWatch || provider.night_watch_approved()
}

/// Which of Swarm's own service commands a worker may run without being asked.
///
/// ⚠️ ENFORCED BY SWARM, NOT BY THE OPERATING SYSTEM. Every worker's terminal
/// runs as the same Unix user, so what separates one worker from another is the
/// per-worker `permissions.allow` list Claude Code reads at launch: a command
/// outside it prompts rather than runs, and nothing here is launched with a
/// permission-bypass flag. This enum decides what goes into that list, which
/// makes that file a boundary rather than a convenience.
///
/// Defaults to `None` everywhere, including for every worker that existed before
/// this was added.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemAccess {
    /// Nothing beyond the commands an operator has approved one at a time.
    #[default]
    None,
    /// Looking, without asking first, and without the ability to change
    /// anything: disk, memory, processes, block devices, journals, `/proc`.
    ///
    /// ⚠️ THIS IS THE LEVEL THAT SOLVES THE PROBLEM PEOPLE ACTUALLY HIT. The
    /// operator's example was being unable to investigate free space. Measured
    /// on this machine, every command that investigation needs — `df`, `du`,
    /// `lsblk`, `free`, reading `/proc` and `/var/log/syslog` — already works
    /// with no elevation at all. What stopped it was the PROMPT: a worker that
    /// must stop and ask before running `df -h` cannot explore a machine, and
    /// that reads exactly like "it cannot see system details" while looking
    /// nothing like a permissions problem.
    ///
    /// Deliberately no `sudo` here. Everything at this level works as the
    /// ordinary user, so it cannot hang on a password prompt nobody can answer,
    /// and a worker holding it cannot change the machine even by accident. A
    /// few root-owned directories stay out of reach; that is the trade.
    Inspect,
    /// Everything Inspect can see, plus control of Swarm's own units: restart
    /// them, read their journals with the elevation that needs.
    ///
    /// Enough for a worker to recover a wedged Hive, and bounded to that.
    Services,
    /// Every shell command, without being asked — and nothing beyond that.
    ///
    /// ⚠️ WHAT CHANGES IS THE GATE, NOT THE CEILING, and an earlier version of
    /// this comment got that wrong by calling the level "bounded by the
    /// machine's own sudoers rules". True about the ceiling, silent about the
    /// part that matters. Today a worker reaching for a command it has no grant
    /// for STOPS and asks the operator. At this level it does not ask. That is
    /// unattended command execution, at any hour, with nobody watching, and it
    /// is the whole point of the level rather than a side effect of it.
    ///
    /// ⚠️ TWO WRONG MECHANISMS WERE TRIED BEFORE THIS ONE, both caught by the
    /// operator, and the mistakes are worth keeping because each looked right:
    ///
    /// 1. `Bash(sudo:*)` — silences commands beginning with `sudo` and leaves
    ///    every ordinary one still prompting. Neither full, nor honestly named.
    /// 2. `--permission-mode bypassPermissions` — the provider's "ask me
    ///    nothing" switch, which also stops asking about file writes, network
    ///    calls and every other tool. That is a different and much larger grant
    ///    than "let it run commands".
    ///
    /// So this grants the BASH TOOL and only that. Reads, writes and every other
    /// tool keep whatever rules they had, which is the line the operator drew:
    /// "bypass permissions is ALL open, that is too far".
    ///
    /// The ceiling stays whatever the machine permits that user. Swarm does not
    /// write sudoers and cannot widen it — but note that this removes the one
    /// thing standing between an agent and that ceiling.
    Full,
}

impl SystemAccess {
    /// The stored form, which is also the wire form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Inspect => "inspect",
            Self::Services => "services",
            Self::Full => "full",
        }
    }

    /// Reads a stored value, treating anything unrecognised as `None`.
    ///
    /// ⚠️ UNRECOGNISED MEANS NONE, NEVER MORE. A row written by a newer build, or
    /// damaged, must never be read as a WIDER grant than it says. Failing closed
    /// costs a worker a capability until somebody looks; failing open is not
    /// recoverable by noticing later.
    #[must_use]
    pub fn from_stored(value: &str) -> Self {
        match value {
            "inspect" => Self::Inspect,
            "services" => Self::Services,
            "full" => Self::Full,
            _ => Self::None,
        }
    }

    /// The exact allow-list entries this level puts in a worker's settings.
    ///
    /// ⚠️ ENTRIES, NOT COMMANDS, and the difference is the whole of the top
    /// level: every other level is a list of `Bash(...)` patterns, while Full is
    /// the bare tool name `Bash`, which permits every shell command. Returning
    /// commands and wrapping them at the call site made that impossible to
    /// express, and produced the first wrong implementation of Full.
    ///
    /// Named patterns rather than wildcards everywhere else: `sudo systemctl *`
    /// would also permit masking sshd, and a list nobody can read at a glance is
    /// not a list anyone will review.
    #[must_use]
    pub fn allow_entries(self) -> &'static [&'static str] {
        // Looking only, and all of it works as the ordinary user.
        const LOOKING: &[&str] = &[
            "Bash(df:*)",
            "Bash(du:*)",
            "Bash(lsblk:*)",
            "Bash(free:*)",
            "Bash(ps:*)",
            "Bash(uptime:*)",
            "Bash(uname:*)",
            "Bash(lscpu:*)",
            "Bash(systemctl status:*)",
            "Bash(systemctl list-units:*)",
            "Bash(journalctl:*)",
            "Bash(cat /proc/:*)",
            "Bash(cat /var/log/:*)",
            "Bash(ip addr:*)",
            "Bash(ip route show:*)",
        ];
        const SERVICES: &[&str] = &[
            "Bash(df:*)",
            "Bash(du:*)",
            "Bash(lsblk:*)",
            "Bash(free:*)",
            "Bash(ps:*)",
            "Bash(uptime:*)",
            "Bash(uname:*)",
            "Bash(lscpu:*)",
            "Bash(systemctl status:*)",
            "Bash(systemctl list-units:*)",
            "Bash(journalctl:*)",
            "Bash(cat /proc/:*)",
            "Bash(cat /var/log/:*)",
            "Bash(ip addr:*)",
            "Bash(ip route show:*)",
            // The elevated few, each naming its unit. A worker at this level can
            // restart Swarm and read its logs, and cannot touch sshd.
            "Bash(sudo systemctl restart swarm-api:*)",
            "Bash(sudo systemctl restart swarm-terminal-host:*)",
            "Bash(sudo journalctl -u swarm-api:*)",
            "Bash(sudo journalctl -u swarm-terminal-host:*)",
        ];
        match self {
            Self::None => &[],
            Self::Inspect => LOOKING,
            Self::Services => SERVICES,
            // One entry, and it has to be one. An operator choosing this is
            // choosing "stop asking me about commands", and a list pretending to
            // enumerate what that covers would be a comforting lie.
            Self::Full => &["Bash"],
        }
    }
}

impl fmt::Display for SystemAccess {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent operator setting on one worker and none excludes another: a worker can start automatically, be temporary, resume a conversation and read the board in any combination. Collapsing them into an enum would assert an exclusivity the roster does not have, and this record mirrors stored columns a person edits one at a time"
)]
pub struct WorkerProfile {
    pub id: WorkerId,
    pub hive_id: HiveId,
    pub name: String,
    /// Operator-reviewed routing context describing what this worker owns.
    pub description: String,
    pub role: WorkerRole,
    pub provider: ProviderKind,
    pub workspace: String,
    pub autostart: bool,
    pub position: i64,
    pub active_session_id: Option<WorkerSessionId>,
    /// Provider-owned conversation identity used for exact process recovery.
    #[serde(skip)]
    pub provider_conversation_id: Option<ProviderConversationId>,
    /// Whether this profile should resume a provider conversation, because it
    /// previously launched here or imported an exact provider-owned identity.
    #[serde(skip)]
    pub has_session_history: bool,
    /// Expiry of the active operator engagement lease, when one exists.
    #[serde(skip)]
    pub engagement_expires_at: Option<i64>,
    /// Whether this worker is TEMPORARY: spawned beside another to try a second
    /// provider, and not yet adopted into the Hive.
    ///
    /// Serialized rather than skipped because the roster has to show it. A
    /// temporary worker that looks permanent is one an operator will rely on and
    /// then lose.
    pub ephemeral: bool,
    /// Whether this worker may READ the whole board.
    ///
    /// ⚠️ READING ONLY, AND DELIBERATELY NOT AN AUTHORITY. It widens what the
    /// worker can see and nothing else: what it may ACT on is still its own
    /// assignment, decided by the same gate as every other worker. The two were
    /// welded together before -- Queen could see everything because she may
    /// move everything -- and this exists to take them apart, so asking "what
    /// is happening" does not have to cost a turn from the one agent that can
    /// also change it.
    pub board_read: bool,
    /// Which service commands this worker may run unasked. See `SystemAccess`.
    #[serde(default)]
    pub system_access: SystemAccess,
    /// Whether Queen takes this worker's word as the operator's (ADR 0274).
    ///
    /// What it may do itself is unchanged: Queen makes every change it asks
    /// her for.
    #[serde(default)]
    pub operator_word: bool,
    /// Whether the operator keeps this worker out of shared work (ADR 0330).
    ///
    /// Swarm hands it no shared task and no due check of its repository. What
    /// is named for it still reaches it: the operator's pins, its own assigned
    /// work, a check that stays with it, and what it has started.
    #[serde(default)]
    pub no_shared_work: bool,
    /// Whether this worker also loads the MCP servers the operator added to
    /// Claude for its repository or for everything, beside Swarm's own (ADR
    /// 0355). It takes them when it next starts.
    #[serde(default)]
    pub other_mcp: bool,
    /// The bee this worker wears, when an operator chose one.
    ///
    /// None is the ordinary case and means "derive it from my id", so a Hive
    /// where nobody has chosen anything is still dressed. An unrecognised value
    /// falls back to the derived mark at the render boundary rather than
    /// failing — a choice from a newer build, or one since retired, must not
    /// cost a worker its face.
    #[serde(default)]
    pub mark: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerAttentionState {
    Sleeping,
    Resting,
    Buzzing,
    WithOperator,
    AwaitingOperator,
    Blocked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerSessionState {
    Starting,
    Running,
    Exited,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WorkerSession {
    pub id: WorkerSessionId,
    pub worker_id: WorkerId,
    pub provider: ProviderKind,
    pub state: WorkerSessionState,
}
