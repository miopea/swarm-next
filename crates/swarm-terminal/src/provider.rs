use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use swarm_engine_types::{ProviderConversationId, ProviderKind};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ClaudeConversationStart {
    New {
        session_id: ProviderConversationId,
    },
    Resume {
        session_id: ProviderConversationId,
    },
    Continue,
    /// A new conversation, under `session_id`, that begins where `from` stands
    /// (ADR 0160). Claude copies `from` from its last compaction onwards, which
    /// is exactly what resuming it would load, and leaves `from` untouched, so
    /// a conversation that only ever grew stops being written. Sent only to an
    /// engine that `supports_conversation_fork`.
    Fork {
        from: ProviderConversationId,
        session_id: ProviderConversationId,
    },
}

impl ProviderCommand {
    /// The conversation this command forks into, read from the arguments
    /// Claude is given, so the engine expects exactly the id Claude was told.
    #[must_use]
    pub fn forked_conversation(&self) -> Option<ProviderConversationId> {
        if !self
            .arguments
            .iter()
            .any(|argument| argument == "--fork-session")
        {
            return None;
        }
        self.arguments
            .windows(2)
            .find(|pair| pair[0] == "--session-id")
            .and_then(|pair| pair[1].parse().ok())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CodexConversationStart {
    New,
    Resume { session_id: ProviderConversationId },
    Continue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderCommand {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub working_directory: PathBuf,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ProviderCommandError {
    #[error("workspace must be an absolute path")]
    WorkspaceNotAbsolute,
    #[error("MCP configuration path must be valid UTF-8")]
    McpConfigNotUtf8,
    #[error("Claude settings path must be valid UTF-8")]
    ClaudeSettingsNotUtf8,
    #[error("provider has a first-class adapter and must not start as an alpha provider")]
    ProviderNotAlpha,
}

pub trait ProviderTerminalAdapter {
    /// Builds the provider command for an absolute workspace path.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderCommandError::WorkspaceNotAbsolute`] when the caller
    /// has not resolved the workspace through the trusted workspace boundary.
    fn command_for(
        &self,
        workspace: &Path,
        conversation: ClaudeConversationStart,
    ) -> Result<ProviderCommand, ProviderCommandError> {
        self.command_for_with_mcp(workspace, conversation, None)
    }

    /// Builds a provider command with an optional explicit MCP configuration.
    ///
    /// # Errors
    /// Returns an error for a relative workspace or a non-UTF-8 MCP configuration path.
    fn command_for_with_mcp(
        &self,
        workspace: &Path,
        conversation: ClaudeConversationStart,
        mcp_config: Option<&Path>,
    ) -> Result<ProviderCommand, ProviderCommandError>;
}

/// Builds the command for a scratch shell in `workspace`.
///
/// Not a `ProviderTerminalAdapter`, and deliberately so — that trait exists to
/// start an AGENT with a conversation and an MCP configuration, and a shell has
/// neither. Implementing it here would put a shell into every provider match in
/// the codebase, which is precisely the coupling this feature must not create.
///
/// `-l` because the host runs as a systemd user service, which does not source
/// the operator's profile: without it the shell starts with a PATH that has none
/// of their tooling on it, which reads as a broken shell rather than a bare one.
///
/// `SHELL` is usually absent under systemd for the same reason, so the fallback
/// is the ordinary path rather than the exceptional one.
///
/// # Errors
/// Returns an error when the workspace is not absolute.
pub fn shell_command(workspace: &Path) -> Result<ProviderCommand, ProviderCommandError> {
    if !workspace.is_absolute() {
        return Err(ProviderCommandError::WorkspaceNotAbsolute);
    }
    Ok(ProviderCommand {
        executable: std::env::var_os("SHELL")
            .map_or_else(|| PathBuf::from("/bin/bash"), PathBuf::from),
        arguments: vec!["-l".into()],
        working_directory: workspace.to_path_buf(),
    })
}

#[derive(Clone, Debug, Default)]
pub struct ClaudeCodeAdapter;

impl ClaudeCodeAdapter {
    /// Builds a Claude command that keeps Swarm's isolated session profile while
    /// layering the operator's machine settings onto the provider process.
    ///
    /// # Errors
    /// Returns an error for invalid workspace, MCP, or settings paths.
    pub fn command_for_with_configuration(
        &self,
        workspace: &Path,
        conversation: ClaudeConversationStart,
        mcp_config: Option<&Path>,
        settings: Option<&Path>,
        plugin_dirs: &[&Path],
        model: Option<&str>,
    ) -> Result<ProviderCommand, ProviderCommandError> {
        let mut command = self.command_for_with_mcp(workspace, conversation, mcp_config)?;
        if let Some(settings) = settings {
            let settings = settings
                .to_str()
                .ok_or(ProviderCommandError::ClaudeSettingsNotUtf8)?;
            command.arguments.push("--settings".into());
            command.arguments.push(settings.into());
        }
        // Swarm's grant mod (ADR 0129) and Swarm's skills (ADR 0191), in that
        // order. Folders Claude loads for this session alone, so they never
        // touch the operator's own plugins or settings.
        for plugin_dir in plugin_dirs {
            let plugin_dir = plugin_dir
                .to_str()
                .ok_or(ProviderCommandError::ClaudeSettingsNotUtf8)?;
            command.arguments.push("--plugin-dir".into());
            command.arguments.push(plugin_dir.into());
        }
        // ⚠️ AN ARGUMENT, NOT A SETTINGS KEY, and that is the whole point of the
        // rebuild. The first attempt wrote `model` into the per-worker settings
        // file and it never reached the provider: `merged_settings` copies only
        // `permissions.allow` out of that file and discards everything else, and
        // it REFUSES the file outright when it lists no commands -- which a file
        // carrying only a model does not. Two silent drops in one path.
        //
        // A launch argument cannot be quietly discarded by a merge that does not
        // know about it, and it is visible in `ps` to anyone asking what a worker
        // is actually running. The caller decides WHO gets one; this only relays
        // it, so nothing here needs to know a Queen from a repository worker.
        if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
            command.arguments.push("--model".into());
            command.arguments.push(model.into());
        }
        Ok(command)
    }
}

impl ProviderTerminalAdapter for ClaudeCodeAdapter {
    fn command_for_with_mcp(
        &self,
        workspace: &Path,
        conversation: ClaudeConversationStart,
        mcp_config: Option<&Path>,
    ) -> Result<ProviderCommand, ProviderCommandError> {
        if !workspace.is_absolute() {
            return Err(ProviderCommandError::WorkspaceNotAbsolute);
        }
        let mut arguments = match conversation {
            ClaudeConversationStart::New { session_id } => {
                vec!["--session-id".into(), session_id.to_string()]
            }
            ClaudeConversationStart::Resume { session_id } => {
                vec!["--resume".into(), session_id.to_string()]
            }
            ClaudeConversationStart::Continue => vec!["--continue".into()],
            ClaudeConversationStart::Fork { from, session_id } => vec![
                "--resume".into(),
                from.to_string(),
                "--fork-session".into(),
                "--session-id".into(),
                session_id.to_string(),
            ],
        };
        if let Some(config) = mcp_config {
            let config = config
                .to_str()
                .ok_or(ProviderCommandError::McpConfigNotUtf8)?;
            arguments.push("--mcp-config".into());
            arguments.push(config.into());
            // Worker authority is deliberately defined by the role-scoped
            // Swarm config. Loading account or project MCP servers alongside
            // it can hide the required tools after a resumed conversation and
            // gives unattended workers capabilities the Hive did not grant.
            arguments.push("--strict-mcp-config".into());
        }
        Ok(ProviderCommand {
            executable: PathBuf::from("claude"),
            arguments,
            working_directory: workspace.to_path_buf(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct CodexAdapter;

impl CodexAdapter {
    /// Builds the interactive Codex CLI command for a repository-owned worker.
    /// Codex owns its thread identifier. Exact imported identities are resumed
    /// directly; ordinary recovery uses its cwd-scoped `resume --last` contract.
    /// # Errors
    /// Returns an error when the workspace is not an allowed absolute path.
    pub fn command_for(
        &self,
        workspace: &Path,
        conversation: CodexConversationStart,
        mcp_config: Option<&Path>,
    ) -> Result<ProviderCommand, ProviderCommandError> {
        if !workspace.is_absolute() {
            return Err(ProviderCommandError::WorkspaceNotAbsolute);
        }
        // THE OVERRIDE GOES FIRST, BEFORE ANY SUBCOMMAND. Measured against
        // codex-cli 0.147.0 rather than read from its documentation, because
        // this file's own rule is not to write arguments for a CLI nobody can
        // run — and Codex, unlike the alpha providers, is installed:
        //
        //   $ codex -c 'mcp_servers.swarmtest={command="echo"}' mcp list
        //   swarmtest  echo  ...  enabled
        //
        // Accepted on the bare invocation and before `resume`, so it covers
        // New, Resume and Continue alike.
        let mut arguments: Vec<String> = mcp_config
            .and_then(codex_mcp_override)
            .map(|value| vec!["-c".to_owned(), value])
            .unwrap_or_default();
        arguments.extend(match conversation {
            CodexConversationStart::New => Vec::new(),
            CodexConversationStart::Resume { session_id } => {
                vec!["resume".to_owned(), session_id.to_string()]
            }
            CodexConversationStart::Continue => vec!["resume".to_owned(), "--last".to_owned()],
        });
        Ok(ProviderCommand {
            executable: PathBuf::from("codex"),
            arguments,
            working_directory: workspace.to_path_buf(),
        })
    }
}

/// Turns the per-worker MCP config into one Codex `-c` value.
///
/// Swarm already mints this config — a stdio bridge command plus a per-worker
/// bearer token — and writes it as Claude's `mcpServers` JSON. Codex reads TOML
/// and takes overrides as `-c <dotted.path>=<toml>`, so the same facts are
/// re-expressed rather than a second config being invented. The token is minted
/// per worker by `ensure_worker_config`, which is why the reporter could not
/// make this work by hand: "the working config uses a per-worker token that only
/// swarm can mint."
///
/// Returns `None` rather than a partial override when anything is missing. A
/// Codex session with no tools is today's behaviour and is survivable; one
/// pointed at a half-built server is not.
fn codex_mcp_override(config: &Path) -> Option<String> {
    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(config).ok()?).ok()?;
    let (name, server) = parsed.get("mcpServers")?.as_object()?.iter().next()?;
    let command = server.get("command")?.as_str()?;
    let args = server
        .get("args")
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(toml_string))
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    let env = server
        .get("env")
        .and_then(|value| value.as_object())
        .map(|pairs| {
            pairs
                .iter()
                .filter_map(|(key, value)| {
                    value
                        .as_str()
                        .map(|value| format!("{key}={}", toml_string(value)))
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    Some(format!(
        "mcp_servers.{name}={{command={},args=[{args}],env={{{env}}}}}",
        toml_string(command)
    ))
}

/// A TOML basic string, escaped so a value cannot end the string it sits in.
///
/// The token goes through here. A bearer credential that breaks out of its
/// quoting would land in Codex's argv as separate arguments, which is both a
/// broken config and a secret in a place nothing expects one.
fn toml_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The three ALPHA providers, started identically.
///
/// One adapter rather than three because everything that would distinguish them
/// -- resume syntax, MCP configuration flags, settings paths -- is unknown here.
/// None of the three CLIs is installed on this machine, so writing per-provider
/// arguments would be transcribing documentation into code that nobody can run,
/// which is the same failure the activity classifier refuses to commit.
///
/// So this starts the bare CLI in the workspace and nothing more. A worker on
/// one of these can be typed into and watched; it has no conversation resume,
/// and like Codex it carries no MCP configuration, so it does not reach the
/// swarm tools. That gap is what the ALPHA label is for.
pub struct AlphaProviderAdapter;

impl AlphaProviderAdapter {
    /// Builds the command for an alpha provider in an absolute workspace.
    ///
    /// # Errors
    /// Returns [`ProviderCommandError::WorkspaceNotAbsolute`] for a workspace the
    /// caller has not resolved, and [`ProviderCommandError::ProviderNotAlpha`]
    /// for a provider that has a real adapter of its own -- so this can never
    /// become a second, worse way to start Claude or Codex.
    pub fn command_for(
        &self,
        provider: ProviderKind,
        workspace: &Path,
    ) -> Result<ProviderCommand, ProviderCommandError> {
        if !workspace.is_absolute() {
            return Err(ProviderCommandError::WorkspaceNotAbsolute);
        }
        let executable = match provider {
            ProviderKind::Gemini => "gemini",
            ProviderKind::Grok => "grok",
            ProviderKind::OpenCode => "opencode",
            ProviderKind::ClaudeCode | ProviderKind::Codex | ProviderKind::Unsupported => {
                return Err(ProviderCommandError::ProviderNotAlpha);
            }
        };
        Ok(ProviderCommand {
            executable: PathBuf::from(executable),
            arguments: Vec::new(),
            working_directory: workspace.to_path_buf(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute_workspace() -> &'static Path {
        if cfg!(windows) {
            Path::new("C:/workspaces/example")
        } else {
            Path::new("/workspaces/example")
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_provider_release_is_the_versioned_file_a_symlink_points_at() {
        // Claude installs each release beside the others and moves a symlink,
        // so a worker started before an update keeps running the older file
        // until it restarts. This is what tells those two apart.
        let root = tempfile::TempDir::new().unwrap();
        let versions = root.path().join("versions");
        std::fs::create_dir_all(&versions).unwrap();
        let older = versions.join("2.1.235");
        let newer = versions.join("2.1.236");
        std::fs::write(&older, b"old").unwrap();
        std::fs::write(&newer, b"new").unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let link = bin.join("claude");
        std::os::unix::fs::symlink(&older, &link).unwrap();

        let search = bin.to_string_lossy().into_owned();
        let before = provider_release(Path::new("claude"), Some(&search)).unwrap();
        assert_eq!(before.version.as_deref(), Some("2.1.235"));

        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&newer, &link).unwrap();
        let after = provider_release(Path::new("claude"), Some(&search)).unwrap();

        assert_eq!(after.version.as_deref(), Some("2.1.236"));
        assert_ne!(before.resolved_path, after.resolved_path);
    }

    #[test]
    fn a_provider_with_no_version_in_its_path_is_still_told_apart() {
        // Nothing is invented for a layout that does not carry a version. The
        // resolved path still distinguishes one install from another.
        let root = tempfile::TempDir::new().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("codex"), b"binary").unwrap();

        let release = provider_release(Path::new("codex"), Some(&bin.to_string_lossy())).unwrap();

        assert_eq!(release.version, None);
        assert!(release.resolved_path.ends_with("codex"));
    }

    #[test]
    fn a_session_older_than_the_installed_release_is_superseded() {
        // A provider process runs the release it started with. This is the
        // whole question the runtime area needs answered: is this worker still
        // executing something that has since been replaced on disk.
        let release = ProviderRelease {
            resolved_path: "/versions/2.1.236".into(),
            version: Some("2.1.236".into()),
            installed_at: Some(1_000),
        };

        assert!(provider_release_superseded(Some(&release), 999, None));
        assert!(!provider_release_superseded(Some(&release), 1_000, None));
        assert!(!provider_release_superseded(Some(&release), 1_001, None));
    }

    #[test]
    fn an_unknown_release_never_asks_for_a_restart() {
        // Reporting a restart that is not needed teaches the operator to ignore
        // the one that is.
        assert!(!provider_release_superseded(None, 0, None));
        assert!(!provider_release_superseded(
            Some(&ProviderRelease {
                resolved_path: "/usr/bin/codex".into(),
                version: None,
                installed_at: None,
            }),
            0,
            None
        ));
    }

    /// Measured 2026-10-23 against Claude 2.1.309: `/restart` kept the process
    /// id and re-executed it as 2.1.310. The session's start time did not move,
    /// so start time alone would have called the updated worker superseded.
    #[test]
    fn a_worker_restarted_in_place_is_current_by_the_release_it_runs() {
        let release = ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.310".into(),
            version: Some("2.1.310".into()),
            installed_at: Some(1_000),
        };
        let started_before_the_install = 999;

        assert!(!provider_release_superseded(
            Some(&release),
            started_before_the_install,
            Some("/home/op/.local/share/claude/versions/2.1.310"),
        ));
        assert!(provider_release_superseded(
            Some(&release),
            1_001,
            Some("/home/op/.local/share/claude/versions/2.1.309"),
        ));
        // Claude prunes old releases; the running image is then reported as
        // deleted, and it is still the older release.
        assert!(provider_release_superseded(
            Some(&release),
            1_001,
            Some("/home/op/.local/share/claude/versions/2.1.308 (deleted)"),
        ));
    }

    /// An installer that replaces the file at the same path leaves the older
    /// process reporting that path, marked deleted. It is still behind.
    #[test]
    fn a_binary_replaced_at_the_same_path_is_still_superseded() {
        let release = ProviderRelease {
            resolved_path: "/usr/local/bin/codex".into(),
            version: None,
            installed_at: Some(1_000),
        };

        assert_eq!(
            running_release_current(&release, "/usr/local/bin/codex (deleted)"),
            Some(false)
        );
        assert_eq!(
            running_release_current(&release, "/usr/local/bin/codex"),
            Some(true)
        );
        assert!(provider_release_superseded(
            Some(&release),
            1_001,
            Some("/usr/local/bin/codex (deleted)"),
        ));
    }

    #[test]
    fn an_executable_outside_the_release_directory_is_no_evidence() {
        // A launcher script runs as its interpreter. Comparing that with the
        // release file would report a difference no restart can remove.
        let release = ProviderRelease {
            resolved_path: "/home/op/.local/share/claude/versions/2.1.310".into(),
            version: Some("2.1.310".into()),
            installed_at: Some(1_000),
        };

        assert_eq!(running_release_current(&release, "/usr/bin/bash"), None);
        assert!(!provider_release_superseded(
            Some(&release),
            1_001,
            Some("/usr/bin/bash")
        ));
        assert!(provider_release_superseded(
            Some(&release),
            999,
            Some("/usr/bin/bash")
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_running_executable_is_read_from_the_kernel() {
        let own = running_executable(std::process::id()).unwrap();

        assert_eq!(
            std::path::Path::new(&own),
            std::env::current_exe().unwrap().as_path()
        );
    }

    #[test]
    fn a_provider_that_is_not_on_the_path_reports_nothing() {
        let root = tempfile::TempDir::new().unwrap();
        assert!(
            provider_release(Path::new("claude"), Some(&root.path().to_string_lossy())).is_none()
        );
        assert!(provider_release(Path::new("claude"), None).is_none());
    }

    #[test]
    fn claude_starts_a_new_exact_conversation_without_overriding_permissions() {
        let session_id = ProviderConversationId::new();
        let command = ClaudeCodeAdapter
            .command_for(
                absolute_workspace(),
                ClaudeConversationStart::New { session_id },
            )
            .expect("absolute workspace should be valid");
        assert_eq!(command.executable, PathBuf::from("claude"));
        assert_eq!(command.arguments, ["--session-id", &session_id.to_string()]);
    }

    #[test]
    fn claude_resumes_an_exact_conversation_when_known() {
        let session_id = ProviderConversationId::new();
        let command = ClaudeCodeAdapter
            .command_for(
                absolute_workspace(),
                ClaudeConversationStart::Resume { session_id },
            )
            .unwrap();
        assert_eq!(command.arguments, ["--resume", &session_id.to_string()]);
    }

    /// Measured on Claude Code 2.1.318: these arguments write a new file under
    /// `session_id` that begins at `from`'s last compaction, and leave `from`'s
    /// size and modification time unchanged.
    #[test]
    fn claude_forks_an_exact_conversation_into_the_id_swarm_chose() {
        let from = ProviderConversationId::new();
        let session_id = ProviderConversationId::new();
        let command = ClaudeCodeAdapter
            .command_for(
                absolute_workspace(),
                ClaudeConversationStart::Fork { from, session_id },
            )
            .unwrap();
        assert_eq!(
            command.arguments,
            [
                "--resume",
                &from.to_string(),
                "--fork-session",
                "--session-id",
                &session_id.to_string()
            ]
        );
        assert_eq!(command.forked_conversation(), Some(session_id));
    }

    /// Only a fork names a conversation the engine should expect a fork into.
    #[test]
    fn no_other_start_is_read_as_a_fork() {
        for start in [
            ClaudeConversationStart::New {
                session_id: ProviderConversationId::new(),
            },
            ClaudeConversationStart::Resume {
                session_id: ProviderConversationId::new(),
            },
            ClaudeConversationStart::Continue,
        ] {
            let command = ClaudeCodeAdapter
                .command_for(absolute_workspace(), start)
                .unwrap();
            assert_eq!(command.forked_conversation(), None, "{start:?}");
        }
    }

    #[test]
    fn claude_continues_the_workspace_for_migrated_profiles() {
        let command = ClaudeCodeAdapter
            .command_for(absolute_workspace(), ClaudeConversationStart::Continue)
            .unwrap();
        assert_eq!(command.arguments, ["--continue"]);
    }

    #[test]
    fn claude_loads_the_private_mcp_config_in_every_recovery_mode() {
        let config = Path::new("/state/swarm/agents/worker.json");
        for start in [
            ClaudeConversationStart::New {
                session_id: ProviderConversationId::new(),
            },
            ClaudeConversationStart::Resume {
                session_id: ProviderConversationId::new(),
            },
            ClaudeConversationStart::Continue,
            ClaudeConversationStart::Fork {
                from: ProviderConversationId::new(),
                session_id: ProviderConversationId::new(),
            },
        ] {
            let command = ClaudeCodeAdapter
                .command_for_with_mcp(absolute_workspace(), start, Some(config))
                .unwrap();
            assert_eq!(
                &command.arguments[command.arguments.len() - 3..],
                [
                    "--mcp-config",
                    "/state/swarm/agents/worker.json",
                    "--strict-mcp-config"
                ]
            );
        }
    }

    /// ⚠️ THE ACCEPTANCE THE FIRST ATTEMPT COULD NOT MEET.
    ///
    /// That version asserted a FILE the code under test had just written, and
    /// passed while the model never reached the provider at all --
    /// `merged_settings` copies only `permissions.allow` out of that file and
    /// refuses it outright when it lists no commands. This asserts the
    /// constructed command instead, which is the thing the provider is actually
    /// launched with.
    #[test]
    fn a_model_named_for_this_worker_reaches_the_launched_command() {
        let command = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                Some(Path::new("/home/operator/.claude/settings.json")),
                &[],
                Some("sonnet"),
            )
            .unwrap();

        let position = command
            .arguments
            .iter()
            .position(|argument| argument == "--model")
            .expect("the command must name the model");
        assert_eq!(command.arguments[position + 1], "sonnet");
    }

    /// ADR 0129: Swarm's grant mod is loaded into the worker's session.
    #[test]
    fn a_grant_mod_folder_reaches_the_launched_command() {
        let command = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                None,
                &[Path::new("/state/swarm/agents/worker.grant-mod")],
                None,
            )
            .unwrap();
        let position = command
            .arguments
            .iter()
            .position(|argument| argument == "--plugin-dir")
            .expect("the command must load the grant mod");
        assert_eq!(
            command.arguments[position + 1],
            "/state/swarm/agents/worker.grant-mod"
        );
    }

    /// ADR 0191: Swarm's skills load as a second plugin, each folder after its
    /// own `--plugin-dir`, so neither is read as the other's value.
    #[test]
    fn every_plugin_folder_reaches_the_launched_command_in_order() {
        let command = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                None,
                &[
                    Path::new("/state/swarm/agents/worker.grant-mod"),
                    Path::new("/state/swarm/agents/worker.skills"),
                ],
                None,
            )
            .unwrap();
        let loaded: Vec<&str> = command
            .arguments
            .windows(2)
            .filter(|pair| pair[0] == "--plugin-dir")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(
            loaded,
            [
                "/state/swarm/agents/worker.grant-mod",
                "/state/swarm/agents/worker.skills"
            ]
        );
    }

    /// A worker with no model of its own is launched exactly as before, so this
    /// cannot become a fleet-wide downgrade nobody asked for.
    #[test]
    fn a_worker_with_no_model_of_its_own_is_launched_unchanged() {
        let with_model = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                None,
                &[],
                Some("sonnet"),
            )
            .unwrap();
        let without = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                None,
                &[],
                None,
            )
            .unwrap();

        assert!(!without.arguments.contains(&"--model".to_owned()));
        // Blank is treated as absent rather than passed through as an empty
        // model, which the provider would reject.
        let blank = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                None,
                &[],
                Some("   "),
            )
            .unwrap();
        assert_eq!(blank.arguments, without.arguments);
        assert_eq!(with_model.arguments.len(), without.arguments.len() + 2);
    }

    #[test]
    fn claude_layers_operator_settings_without_replacing_private_session_state() {
        let command = ClaudeCodeAdapter
            .command_for_with_configuration(
                absolute_workspace(),
                ClaudeConversationStart::Continue,
                Some(Path::new("/state/swarm/agents/worker.json")),
                Some(Path::new("/home/operator/.claude/settings.json")),
                &[],
                None,
            )
            .unwrap();
        assert_eq!(
            command.arguments,
            [
                "--continue",
                "--mcp-config",
                "/state/swarm/agents/worker.json",
                "--strict-mcp-config",
                "--settings",
                "/home/operator/.claude/settings.json",
            ]
        );
    }
    #[test]
    fn relative_workspace_fails_closed() {
        assert_eq!(
            ClaudeCodeAdapter
                .command_for(Path::new("relative"), ClaudeConversationStart::Continue,),
            Err(ProviderCommandError::WorkspaceNotAbsolute)
        );
    }

    #[test]
    fn codex_starts_new_and_recovers_the_latest_repository_thread() {
        let adapter = CodexAdapter;
        let fresh = adapter
            .command_for(absolute_workspace(), CodexConversationStart::New, None)
            .unwrap();
        assert_eq!(fresh.executable, PathBuf::from("codex"));
        assert!(fresh.arguments.is_empty());
        let recovered = adapter
            .command_for(absolute_workspace(), CodexConversationStart::Continue, None)
            .unwrap();
        assert_eq!(recovered.arguments, ["resume", "--last"]);
        let session_id = ProviderConversationId::new();
        let imported = adapter
            .command_for(
                absolute_workspace(),
                CodexConversationStart::Resume { session_id },
                None,
            )
            .unwrap();
        assert_eq!(imported.arguments, ["resume", &session_id.to_string()]);
    }

    /// A CODEX WORKER REACHES THE BOARD, which is the whole defect.
    ///
    /// Reported: "The Codex worker gets the assignment notification but has no
    /// swarm tools in its session, so it cannot open the task or read its body,
    /// and cannot move it to review." The workaround was putting the entire
    /// brief in the task TITLE, because the notification was all it could see.
    ///
    /// The override shape is measured against codex-cli 0.147.0, not read from
    /// its documentation — `codex -c 'mcp_servers.x={command="echo"}' mcp list`
    /// lists the server. This file refuses to write arguments for CLIs nobody
    /// can run, and Codex is installed, so it is held to that standard.
    #[test]
    fn a_codex_worker_is_handed_the_swarm_mcp_server_on_its_command_line() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        // The exact payload AgentBridge::ensure_worker_config writes.
        std::fs::write(
            &config,
            r#"{"mcpServers":{"swarm":{"type":"stdio","command":"swarm-terminal-host",
               "args":["mcp-proxy"],"env":{"SWARM_MCP_URL":"http://127.0.0.1:8766/agent",
               "SWARM_MCP_AUTHORIZATION":"Bearer abc123"}}}}"#,
        )
        .unwrap();

        let command = CodexAdapter
            .command_for(
                absolute_workspace(),
                CodexConversationStart::New,
                Some(&config),
            )
            .unwrap();

        assert_eq!(command.arguments.first().map(String::as_str), Some("-c"));
        let override_ = &command.arguments[1];
        assert!(override_.starts_with("mcp_servers.swarm="), "{override_}");
        assert!(
            override_.contains(r#"command="swarm-terminal-host""#),
            "{override_}"
        );
        assert!(override_.contains(r#"args=["mcp-proxy"]"#), "{override_}");
        // The per-worker token is the thing that could not be supplied by hand.
        assert!(
            override_.contains(r#"SWARM_MCP_AUTHORIZATION="Bearer abc123""#),
            "{override_}"
        );
    }

    /// THE OVERRIDE PRECEDES THE SUBCOMMAND, on every conversation path.
    ///
    /// `codex -c ... resume --last` is accepted and `codex resume --last -c ...`
    /// is a different thing; putting it after would be a config that silently
    /// does nothing, which is the failure this fixes wearing a new hat.
    #[test]
    fn the_override_comes_before_resume_rather_than_after_it() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(
            &config,
            r#"{"mcpServers":{"swarm":{"command":"swarm-terminal-host","args":[],"env":{}}}}"#,
        )
        .unwrap();

        let command = CodexAdapter
            .command_for(
                absolute_workspace(),
                CodexConversationStart::Continue,
                Some(&config),
            )
            .unwrap();

        assert_eq!(command.arguments[0], "-c");
        assert_eq!(command.arguments[2], "resume");
        assert_eq!(command.arguments[3], "--last");
    }

    /// NO CONFIG MEANS NO FLAG, not an empty one.
    ///
    /// A worker whose bridge is unavailable starts exactly as it does today —
    /// bare — rather than with `-c` and nothing after it, which Codex would
    /// reject and which would turn a missing feature into a worker that will
    /// not start at all.
    #[test]
    fn a_codex_worker_without_a_config_starts_exactly_as_before() {
        let command = CodexAdapter
            .command_for(absolute_workspace(), CodexConversationStart::New, None)
            .unwrap();
        assert!(command.arguments.is_empty());
    }

    /// A TOKEN CANNOT BREAK OUT OF ITS QUOTING.
    ///
    /// The bearer credential goes into a TOML string inside a shell argument.
    /// A value that ended the string early would split into separate argv
    /// entries — a broken config, and a secret somewhere nothing expects one.
    #[test]
    fn a_quote_in_a_value_cannot_end_the_string_it_sits_in() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("worker.json");
        std::fs::write(
            &config,
            r#"{"mcpServers":{"swarm":{"command":"c","args":[],"env":{"T":"a\"b"}}}}"#,
        )
        .unwrap();

        let command = CodexAdapter
            .command_for(
                absolute_workspace(),
                CodexConversationStart::New,
                Some(&config),
            )
            .unwrap();

        assert!(
            command.arguments[1].contains(r#"T="a\"b""#),
            "{}",
            command.arguments[1]
        );
    }
}

/// What a provider executable resolves to on disk right now.
///
/// Claude and Codex update themselves. A running provider keeps executing the
/// release it was started with, so an update that lands while workers are up is
/// installed but not running, and stays that way until each worker restarts.
/// Recording what a session started against is what makes that difference
/// visible instead of silent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderRelease {
    /// The executable after following every symlink.
    pub resolved_path: String,
    /// The release name, when the resolved path carries one.
    ///
    /// Claude installs each release as `.../versions/<version>` and points a
    /// symlink at it, so the file name is the version. Nothing is invented when
    /// a layout does not work that way; the resolved path still distinguishes
    /// one release from another.
    pub version: Option<String>,
    /// When this release landed on disk, in unix seconds.
    ///
    /// A provider process runs the release it started with, so a session that
    /// began before this is running something older no matter which version
    /// that was. That comparison is what makes "installed but not running"
    /// answerable without recording a version per session.
    pub installed_at: Option<i64>,
}

/// Resolves a provider executable the way exec would, and reports what it found.
///
/// `search_path` is the `PATH` to search, so a caller can ask about an
/// environment other than its own — the terminal host spawns providers, and its
/// `PATH` is the one that decides which release a worker gets.
#[must_use]
pub fn provider_release(executable: &Path, search_path: Option<&str>) -> Option<ProviderRelease> {
    let candidate = if executable.components().count() > 1 {
        executable.to_path_buf()
    } else {
        search_path?
            .split(':')
            .filter(|entry| !entry.is_empty())
            .map(|entry| Path::new(entry).join(executable))
            .find(|candidate| candidate.is_file())?
    };
    let resolved = std::fs::canonicalize(candidate).ok()?;
    let version = resolved
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.starts_with(|c: char| c.is_ascii_digit()) && name.contains('.'))
        .map(ToOwned::to_owned);
    let installed_at = std::fs::metadata(&resolved)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_secs()).ok());
    Some(ProviderRelease {
        resolved_path: resolved.to_string_lossy().into_owned(),
        version,
        installed_at,
    })
}

/// The executable a running process is executing now, as the kernel records it.
///
/// Claude's `/restart` re-executes the same process onto the release on disk,
/// so the process id and the session's start time both stay where they were
/// while the release it runs moves on. Only the kernel's record of the image
/// says which release a worker is running after one.
#[cfg(target_os = "linux")]
#[must_use]
pub fn running_executable(process_id: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{process_id}/exe"))
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

#[cfg(not(target_os = "linux"))]
#[must_use]
pub const fn running_executable(_process_id: u32) -> Option<String> {
    None
}

/// Whether a process running `executable` is on the installed `release`, when
/// the executable can say.
///
/// It can say only when it sits beside the release, in the same versions
/// directory, which is how Claude's installer lays releases out. A launcher
/// script or a package-managed binary has a running image that is not the
/// release file, and comparing it would report a difference no restart can
/// remove. `None` is that: no evidence either way.
///
/// Linux names an image whose file has since been removed with a " (deleted)"
/// suffix. Claude prunes old releases, so that is an ordinary state for a
/// long-lived worker, and the path still names the release it runs.
///
/// ⚠️ A DELETED IMAGE IS NEVER THE INSTALLED RELEASE, even at the same path. An
/// installer without versions in its paths replaces the file in place, so the
/// older process reports the very path now installed, marked deleted. Matching
/// on the path alone would call it current.
#[must_use]
pub fn running_release_current(release: &ProviderRelease, executable: &str) -> Option<bool> {
    let deleted = executable.strip_suffix(" (deleted)");
    let running = Path::new(deleted.unwrap_or(executable));
    let installed = Path::new(&release.resolved_path);
    (running.parent().is_some() && running.parent() == installed.parent())
        .then(|| deleted.is_none() && running == installed)
}

/// Whether a session is running an older release than its provider now
/// resolves to.
///
/// THE RUNNING EXECUTABLE DECIDES WHENEVER IT CAN. A session restarted in place
/// keeps its start time, so judged by start time alone a worker that has just
/// updated reads as superseded for as long as it lives, and would be asked to
/// restart again and again. Start time is the answer only when the executable
/// is unknown or cannot be compared.
///
/// Conservative on purpose: with no release, no install time, or no session
/// start it answers no. Reporting a restart that is not needed teaches the
/// operator to ignore the one that is.
#[must_use]
pub fn provider_release_superseded(
    release: Option<&ProviderRelease>,
    session_started_at: i64,
    running_executable: Option<&str>,
) -> bool {
    let Some(release) = release else {
        return false;
    };
    if let Some(current) =
        running_executable.and_then(|running| running_release_current(release, running))
    {
        return !current;
    }
    release
        .installed_at
        .is_some_and(|installed_at| session_started_at < installed_at)
}

/// The flag Claude's `/restart` command is gated on, as Claude 2.1.311 names it.
const CLAUDE_RESTART_FLAG: &str = "tengu_fancy_wand";

/// Where Claude keeps its global config: `.claude.json` in `CLAUDE_CONFIG_DIR`
/// when that is set, and in the home directory otherwise. Read from Claude
/// 2.1.311, which joins the same name onto whichever of the two it has.
#[must_use]
pub fn claude_global_config(config_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    config_dir
        .or(home)
        .map(|directory| directory.join(".claude.json"))
}

/// Whether Claude's `/restart` is switched on, as Claude last cached it (ADR 0125).
///
/// Every installed release has the command. It is behind a feature flag set
/// for the account, and while that is off Claude answers "Unknown command:
/// /restart". On 2026-10-26 the copy Claude caches in its global config read
/// `false`, and every worker Swarm asked onto 2.1.311 answered exactly that.
///
/// `None` is no evidence: no file, no cache, or a flag a later release renamed.
/// The caller then asks as before and Claude's own answer is the backstop.
#[must_use]
pub fn claude_restart_enabled(global_config: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(global_config).ok()?;
    let config = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    config
        .get("cachedGrowthBookFeatures")?
        .get(CLAUDE_RESTART_FLAG)?
        .as_bool()
}

#[cfg(test)]
mod claude_restart_tests {
    use std::path::Path;

    use super::{claude_global_config, claude_restart_enabled};

    #[test]
    fn the_config_lives_in_the_config_directory_when_one_is_set() {
        let home = Path::new("/home/op");
        assert_eq!(
            claude_global_config(None, Some(home)),
            Some(home.join(".claude.json"))
        );
        assert_eq!(
            claude_global_config(Some(Path::new("/srv/claude")), Some(home)),
            Some(Path::new("/srv/claude/.claude.json").to_path_buf())
        );
        assert_eq!(claude_global_config(None, None), None);
    }

    #[test]
    fn the_restart_flag_is_read_as_claude_cached_it() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join(".claude.json");
        let cached = |features: &str| {
            std::fs::write(
                &config,
                format!(r#"{{"numStartups":3,"cachedGrowthBookFeatures":{features}}}"#),
            )
            .unwrap();
            claude_restart_enabled(&config)
        };

        assert_eq!(cached(r#"{"tengu_fancy_wand":false}"#), Some(false));
        assert_eq!(cached(r#"{"tengu_fancy_wand":true}"#), Some(true));
        // A renamed flag, or one cached as something other than a switch, says
        // nothing about the command.
        assert_eq!(cached(r#"{"tengu_other":false}"#), None);
        assert_eq!(cached(r#"{"tengu_fancy_wand":"off"}"#), None);
        std::fs::write(&config, "not json").unwrap();
        assert_eq!(claude_restart_enabled(&config), None);
        assert_eq!(
            claude_restart_enabled(&directory.path().join("missing.json")),
            None
        );
    }
}
