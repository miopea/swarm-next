//! Asks Swarm whether the operator lets a permission prompt pass (ADR 0276).
//!
//! `swarm-terminal-host provider-prompt-pass <worker MCP config>` is run by
//! the worker's grant mod as a prompt opens that the operator can have chosen
//! to let pass. It reads `{"tool","action"}` from the mod and prints `pass`
//! only when Swarm says so. Every failure prints `ask`, so the prompt waits
//! for a person as it would have.
use std::path::Path;

use serde_json::{Value, json};
use swarm_engine_types::{PromptAnswerId, PromptPassKind};
use swarm_terminal::permission_prompt_tool;

use crate::provider_grant::{post, read_input};

pub(crate) async fn run(config: Option<&str>) {
    let passes = match config {
        Some(config) => match read_input().await {
            Ok(input) => ask(Path::new(config), &input).await,
            Err(error) => Err(error),
        },
        None => Err("usage: swarm-terminal-host provider-prompt-pass <worker MCP config>".into()),
    };
    match passes {
        Ok(true) => println!("pass"),
        Ok(false) => println!("ask"),
        Err(error) => {
            eprintln!("swarm-terminal-host provider-prompt-pass: {error}");
            println!("ask");
        }
    }
}

/// One try: a prompt the operator is already shown can wait for them, and a
/// worker should not stand still for Swarm twice.
async fn ask(config: &Path, input: &[u8]) -> Result<bool, String> {
    let Some(tool) = passing_tool(input) else {
        return Ok(false);
    };
    let answer = post(
        config,
        swarm_terminal::PROMPT_PASS_PATH_SUFFIX,
        &json!({ "id": PromptAnswerId::new(), "tool": tool }),
    )
    .await?;
    Ok(answer.get("passes").and_then(Value::as_bool) == Some(true))
}

/// The prompt as Swarm names it, when it is of a kind the operator can let
/// pass.
fn passing_tool(input: &[u8]) -> Option<String> {
    let input: Value = serde_json::from_slice(input).ok()?;
    let tool = permission_prompt_tool(
        input.get("tool")?.as_str()?,
        input.get("action").and_then(Value::as_str),
    );
    PromptPassKind::of_prompt(&tool).map(|_| tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_grant::tests::{config_for, one_answer};

    #[tokio::test]
    async fn only_swarms_plain_yes_lets_a_prompt_pass() {
        let directory = tempfile::tempdir().unwrap();
        let reading = json!({"tool": "Bash"}).to_string();
        for (status, body, passes) in [
            ("200 OK", r#"{"passes":true}"#, Ok(true)),
            ("200 OK", r#"{"passes":false}"#, Ok(false)),
            ("200 OK", r#"{"passes":"true"}"#, Ok(false)),
            ("200 OK", "{}", Ok(false)),
            ("503 Service Unavailable", "", Err(())),
        ] {
            let (url, served) = one_answer(status, body).await;
            let config = config_for(&directory, &url);
            assert_eq!(
                ask(&config, reading.as_bytes()).await.map_err(drop),
                passes,
                "{status} {body}"
            );
            let request = served.await.unwrap();
            assert!(request.starts_with("POST /mcp/prompt-pass "), "{request}");
            let (_, sent) = request.split_once("\r\n\r\n").unwrap();
            let sent: Value = serde_json::from_str(sent).unwrap();
            assert_eq!(sent["tool"], "Bash");
            assert!(
                sent["id"]
                    .as_str()
                    .unwrap()
                    .parse::<PromptAnswerId>()
                    .is_ok()
            );
        }
    }

    /// Swarm is not even asked about a prompt of no kind it lets pass.
    #[tokio::test]
    async fn any_other_prompt_asks_without_asking_swarm() {
        let nowhere = Path::new("/nonexistent/worker.json");
        for input in [
            // ADR 0276, amended 2026-12-17: an artifact read waits for a person.
            json!({"tool": "Artifact", "action": "read"}),
            json!({"tool": "Artifact", "action": "list"}),
            json!({"tool": "Artifact", "action": "publish"}),
            json!({"tool": "Artifact"}),
            json!({"tool": "Write"}),
            json!({"tool": "AskUserQuestion"}),
            json!({"action": "read"}),
        ] {
            assert_eq!(
                ask(nowhere, input.to_string().as_bytes()).await,
                Ok(false),
                "{input}"
            );
        }
        assert_eq!(ask(nowhere, b"not json").await, Ok(false));
        // With one it does let pass, it would have.
        assert!(ask(nowhere, br#"{"tool":"Bash"}"#).await.is_err());
    }
}
