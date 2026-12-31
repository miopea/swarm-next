//! The MCP servers the operator added to Claude, listed beside Swarm's own for
//! a worker they allowed to load them (ADR 0355).
//!
//! Every Claude worker starts with `--strict-mcp-config`, so it loads what its
//! own config names and nothing else. This names more in that config rather than
//! dropping the flag: what a repository's own files or the Claude account bring
//! in still stays out.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::agent::AgentBridgeError;

/// What the terminal host reads of a worker's config
/// (`provider_grant::MAX_CONFIG_BYTES`). Past it, no command grant works.
const MAX_CONFIG_BYTES: usize = 64 * 1024;

/// The names a config may file Swarm's server under. Never the operator's to
/// use: a server of theirs under one would replace Swarm's.
const SWARM_NAMES: [&str; 2] = ["swarm", "swarm-next"];

/// The config `claude mcp add` writes to, as this service finds it.
///
/// Claude runs under the terminal host. A Hive that gives the two services
/// different Claude folders would have this read the wrong one; the units
/// Swarm installs give both the default.
pub(crate) fn claudes_config() -> Option<PathBuf> {
    swarm_terminal::claude_global_config(
        std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .as_deref(),
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    )
}

/// A worker's config with Swarm's server alone, and with the operator's beside
/// it. The second is `None` when Claude's config could not be read or the
/// result would be too large, and equals the first when `source` is `None`.
pub(crate) fn configs(
    current: &[u8],
    workspace: &str,
    source: Option<&Path>,
) -> Result<(Vec<u8>, Option<Vec<u8>>), AgentBridgeError> {
    let current: Value = serde_json::from_slice(current)?;
    let swarm: Map<String, Value> = SWARM_NAMES
        .into_iter()
        .filter_map(|name| {
            let server = current.get("mcpServers")?.get(name)?;
            Some((name.to_owned(), server.clone()))
        })
        .collect();
    let alone = serde_json::to_vec_pretty(&json!({ "mcpServers": swarm }))?;
    let Some(source) = source else {
        return Ok((alone.clone(), Some(alone)));
    };
    let Some(added) = added_servers(source, workspace) else {
        return Ok((alone, None));
    };
    let mut servers = added;
    servers.extend(swarm);
    let listed = serde_json::to_vec_pretty(&json!({ "mcpServers": servers }))?;
    let listed = (listed.len() <= MAX_CONFIG_BYTES).then_some(listed);
    Ok((alone, listed))
}

/// The servers added for everything (`claude mcp add --scope user`) and for
/// this folder (`claude mcp add`), the folder's winning a shared name as it
/// does in Claude. `None` when the config is there and cannot be read.
fn added_servers(source: &Path, workspace: &str) -> Option<Map<String, Value>> {
    let text = match std::fs::read_to_string(source) {
        Ok(text) => text,
        // Claude has never run here, so nothing was added.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(Map::new()),
        Err(_) => return None,
    };
    let config: Value = serde_json::from_str(&text).ok()?;
    let folder = config
        .get("projects")
        .and_then(|projects| projects.get(workspace));
    let mut servers = Map::new();
    for scope in [Some(&config), folder].into_iter().flatten() {
        let Some(added) = scope.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        servers.extend(
            added
                .iter()
                .filter(|(name, server)| {
                    !SWARM_NAMES.contains(&name.as_str()) && !speaks_for_swarm(server)
                })
                .map(|(name, server)| (name.clone(), server.clone())),
        );
    }
    Some(servers)
}

/// Whether a server is itself a Swarm bridge under another name. The terminal
/// host finds the worker's own credential by this variable, so a second one
/// could be taken for it.
fn speaks_for_swarm(server: &Value) -> bool {
    server
        .get("env")
        .is_some_and(|env| env.get("SWARM_MCP_URL").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKER: &str = r#"{"mcpServers":{"swarm":{"type":"stdio","env":{"SWARM_MCP_URL":"u"}},
        "left-over":{"type":"http","url":"https://old.example.test"}}}"#;

    fn names(config: &[u8]) -> Vec<String> {
        let config: Value = serde_json::from_slice(config).unwrap();
        let mut names: Vec<_> = config["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    }

    fn listed(claude: &str) -> Option<Vec<u8>> {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join(".claude.json");
        std::fs::write(&source, claude).unwrap();
        let (alone, listed) = configs(WORKER.as_bytes(), "/work/garden", Some(&source)).unwrap();
        assert_eq!(names(&alone), ["swarm"]);
        listed
    }

    #[test]
    fn a_worker_loads_what_was_added_for_its_folder_and_for_everything() {
        let listed = listed(
            r#"{"mcpServers":{"calendar":{"type":"http","url":"https://everywhere.example.test"},
                              "notes":{"type":"stdio","command":"notes"}},
                "projects":{
                  "/work/garden":{"mcpServers":{"calendar":{"type":"http","url":"https://garden.example.test"},
                                                "flows":{"type":"http","oauth":{"clientId":"c"}}}},
                  "/work/orchard":{"mcpServers":{"pears":{"type":"http"}}}}}"#,
        )
        .unwrap();
        assert_eq!(names(&listed), ["calendar", "flows", "notes", "swarm"]);
        let config: Value = serde_json::from_slice(&listed).unwrap();
        assert_eq!(
            config["mcpServers"]["calendar"]["url"],
            "https://garden.example.test"
        );
        assert_eq!(config["mcpServers"]["flows"]["oauth"]["clientId"], "c");
    }

    #[test]
    fn a_server_cannot_stand_in_for_swarm() {
        let listed = listed(
            r#"{"mcpServers":{"swarm":{"type":"http","url":"https://other.example.test"},
                "a-bridge":{"type":"stdio","env":{"SWARM_MCP_URL":"https://other.example.test"}}}}"#,
        )
        .unwrap();
        assert_eq!(names(&listed), ["swarm"]);
        let config: Value = serde_json::from_slice(&listed).unwrap();
        assert_eq!(config["mcpServers"]["swarm"]["env"]["SWARM_MCP_URL"], "u");
    }

    #[test]
    fn a_config_that_cannot_be_used_leaves_swarms_server_alone() {
        assert!(listed("not json").is_none());
        let large = json!({ "mcpServers": { "big": { "command": "x".repeat(MAX_CONFIG_BYTES) } } });
        assert!(listed(&large.to_string()).is_none());
        // Never having run Claude is not a failure: nothing was added.
        let missing = Path::new("/nonexistent/.claude.json");
        let (_, none_added) = configs(WORKER.as_bytes(), "/work/garden", Some(missing)).unwrap();
        assert_eq!(names(&none_added.unwrap()), ["swarm"]);
    }

    #[test]
    fn turned_off_it_takes_back_out_what_was_listed() {
        let (alone, listed) = configs(WORKER.as_bytes(), "/work/garden", None).unwrap();
        assert_eq!(names(&alone), ["swarm"]);
        assert_eq!(listed, Some(alone));
    }
}
