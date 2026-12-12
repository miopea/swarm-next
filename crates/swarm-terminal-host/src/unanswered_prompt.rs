//! Tells Swarm that nobody answered a permission prompt (ADR 0275).
//!
//! `swarm-terminal-host provider-unanswered <worker MCP config>` is run by the
//! worker's grant mod when a prompt has waited for a person long enough. It
//! reads `{"tool","action"}` from the mod, tells Swarm, and prints what the
//! worker should read. It prints nothing when Swarm could not be told, and the
//! mod then uses words of its own. It answers nothing itself.
use std::{
    io,
    os::fd::AsFd,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use swarm_engine_types::{
    PROMPT_WAITS_FOR_A_PERSON_SECONDS, PromptAnswerId, prompt_is_answered_no,
};
use swarm_terminal::permission_prompt_tool;

use crate::{provider_grant::post, provider_session_start::read_input};

/// The mod hands its input over at once.
const INPUT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_INPUT_BYTES: usize = 4 * 1024;
/// Swarm is told before the prompt is answered, so a reload in those seconds
/// must not lose the record: this many tries, this far apart.
const REPORT_TRIES: u32 = 3;
const BETWEEN_TRIES: Duration = Duration::from_secs(5);

pub(crate) async fn run(config: Option<&str>) {
    let Some(config) = config else {
        eprintln!("usage: swarm-terminal-host provider-unanswered <worker MCP config>");
        return;
    };
    match tell(Path::new(config)).await {
        Ok(note) => println!("{note}"),
        Err(error) => eprintln!("swarm-terminal-host provider-unanswered: {error}"),
    }
}

async fn tell(config: &Path) -> Result<String, String> {
    let descriptor = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| "the input could not be read")?;
    let input = read_input(
        &mut std::fs::File::from(descriptor),
        Instant::now() + INPUT_TIMEOUT,
        MAX_INPUT_BYTES,
    )
    .map_err(|_| "the input could not be read")?;
    let tool = unanswered_tool(&input).ok_or("the input names no prompt Swarm answers")?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .ok_or("the time could not be read")?;
    let asked_at = now - i64::from(PROMPT_WAITS_FOR_A_PERSON_SECONDS);
    report(config, &tool, asked_at, BETWEEN_TRIES).await
}

/// The prompt as Swarm names it: none when it is a question, or names no tool.
fn unanswered_tool(input: &[u8]) -> Option<String> {
    let input: Value = serde_json::from_slice(input).ok()?;
    let tool = permission_prompt_tool(
        input.get("tool")?.as_str()?,
        input.get("action").and_then(Value::as_str),
    );
    prompt_is_answered_no(&tool).then_some(tool)
}

/// Tells Swarm, and returns what the worker should read. The same id goes with
/// each try, so a try whose answer was lost is not a second unanswered prompt.
async fn report(
    config: &Path,
    tool: &str,
    asked_at: i64,
    between: Duration,
) -> Result<String, String> {
    let body = json!({
        "id": PromptAnswerId::new(),
        "tool": tool,
        "asked_at": asked_at,
    });
    let mut tried = 1;
    loop {
        let answer = post(config, swarm_terminal::UNANSWERED_PROMPT_PATH_SUFFIX, &body).await;
        match answer {
            Ok(answer) => {
                return answer
                    .get("note")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "Swarm's answer carries no note".to_owned());
            }
            Err(error) if tried == REPORT_TRIES => return Err(error),
            Err(_) => {
                tried += 1;
                tokio::time::sleep(between).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_grant::tests::{config_for, one_answer};

    #[test]
    fn only_a_prompt_it_can_name_and_that_is_no_question_is_told() {
        let tool = |input: Value| unanswered_tool(input.to_string().as_bytes());
        assert_eq!(
            tool(json!({"tool": "Artifact", "action": "read"})),
            Some("Artifact (read)".to_owned())
        );
        assert_eq!(tool(json!({"tool": "Bash"})), Some("Bash".to_owned()));
        assert_eq!(
            tool(json!({"tool": "Artifact", "action": "https://private.example/a"})),
            Some("Artifact".to_owned()),
            "only a word is an action"
        );
        for question in ["AskUserQuestion", "ExitPlanMode", ""] {
            assert_eq!(tool(json!({"tool": question})), None, "{question}");
        }
        assert_eq!(tool(json!({"action": "read"})), None);
        assert_eq!(unanswered_tool(b"not json"), None);
    }

    #[tokio::test]
    async fn swarm_is_told_the_tool_and_when_and_its_note_is_what_the_worker_reads() {
        let directory = tempfile::tempdir().unwrap();
        let (url, served) = one_answer("200 OK", r#"{"note":"On your task."}"#).await;
        let config = config_for(&directory, &url);
        assert_eq!(
            report(&config, "Artifact (read)", 1_797_000_000, Duration::ZERO).await,
            Ok("On your task.".to_owned())
        );
        let request = served.await.unwrap();
        assert!(
            request.starts_with("POST /mcp/unanswered-prompt "),
            "{request}"
        );
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["tool"], "Artifact (read)");
        assert_eq!(body["asked_at"], 1_797_000_000);
        assert!(
            body["id"]
                .as_str()
                .unwrap()
                .parse::<PromptAnswerId>()
                .is_ok()
        );
    }

    /// A reload takes Swarm away for a moment. The later try says the same id.
    #[tokio::test]
    async fn a_try_swarm_missed_is_made_again_and_the_tries_end() {
        let directory = tempfile::tempdir().unwrap();
        let (url, served) = one_answer("503 Service Unavailable", "").await;
        let config = config_for(&directory, &url);
        // One answer, then nobody listens: the rest are refused at once.
        assert!(
            report(&config, "Bash", 1_797_000_000, Duration::ZERO)
                .await
                .is_err()
        );
        served.await.unwrap();

        let (url, served) = one_answer("200 OK", r#"{"asked":false}"#).await;
        let config = config_for(&directory, &url);
        assert!(
            report(&config, "Bash", 1_797_000_000, Duration::ZERO)
                .await
                .is_err(),
            "an answer without words for the worker is not a record"
        );
        served.await.unwrap();
    }
}
