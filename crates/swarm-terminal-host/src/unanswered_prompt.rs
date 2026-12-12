//! Answers no to a permission prompt nobody answered (ADR 0275).
//!
//! `swarm-terminal-host provider-unanswered <worker MCP config>` is a second
//! hook on Claude's `PermissionRequest`, beside the one that reports the
//! dialog. Claude shows the dialog at once and runs this meanwhile. When a
//! person answers first, Claude ends this process and nothing was said. When
//! nobody has after thirty minutes, it tells Swarm and then answers no.
//!
//! It never answers yes, and it answers nothing it cannot name: a question to
//! the operator, or input it could not read, waits for a person as before.
use std::{
    io,
    os::fd::AsFd,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use serde_json::{Value, json};
use swarm_domain::{PROMPT_WAITS_FOR_A_PERSON_SECONDS, PromptAnswerId, prompt_is_answered_no};
use swarm_terminal::{MAX_PROVIDER_TURN_INPUT_BYTES, ProviderTurnEvent, read_claude_turn_event};

use crate::{provider_grant::post, provider_session_start::read_input};

/// Claude hands its hook's input over at once.
const INPUT_TIMEOUT: Duration = Duration::from_secs(3);
/// Swarm is told before the prompt is answered, so a reload in those seconds
/// must not lose the record: this many tries, this far apart.
const REPORT_TRIES: u32 = 3;
const BETWEEN_TRIES: Duration = Duration::from_secs(5);

/// What the worker reads when Swarm could not be told. Swarm's own words, with
/// the task they are on, come back from the report otherwise.
const NOT_RECORDED: &str = "[Swarm] Nobody answered this prompt in 30 minutes, so Swarm answered no. The operator has not refused it. Go on without it: do not ask for the same thing again, and do not look for another way to do it. Swarm could not write this down, so say on your task that this prompt went unanswered and what you could not read or run.";

pub(crate) async fn run(config: Option<&str>) {
    let Some(config) = config else {
        eprintln!("usage: swarm-terminal-host provider-unanswered <worker MCP config>");
        return;
    };
    let wait = Duration::from_secs(PROMPT_WAITS_FOR_A_PERSON_SECONDS.into());
    let Some((tool, asked_at)) = asked() else {
        return;
    };
    if !nobody_answered(&io::stdout(), wait) {
        return;
    }
    let message = match report(Path::new(config), &tool, asked_at, BETWEEN_TRIES).await {
        Ok(note) => note,
        Err(error) => {
            eprintln!("swarm-terminal-host provider-unanswered: {error}");
            NOT_RECORDED.to_owned()
        }
    };
    println!("{}", answer_no(&message));
}

/// The prompt this hook was started for, and when: none when it is a question
/// or could not be read.
fn asked() -> Option<(String, i64)> {
    let descriptor = io::stdin().as_fd().try_clone_to_owned().ok()?;
    let input = read_input(
        &mut std::fs::File::from(descriptor),
        Instant::now() + INPUT_TIMEOUT,
        MAX_PROVIDER_TURN_INPUT_BYTES,
    )
    .ok()?;
    Some((prompt_to_answer(&input)?, now()?))
}

fn prompt_to_answer(input: &[u8]) -> Option<String> {
    match read_claude_turn_event(input)?.event {
        ProviderTurnEvent::PermissionAsked { tool, .. } if prompt_is_answered_no(&tool) => {
            Some(tool)
        }
        _ => None,
    }
}

fn now() -> Option<i64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_secs()).ok()
}

/// Waits out `wait` on the pipe Claude reads this hook's answer from. Claude
/// ends the process when a person answers, so returning at all means nobody
/// had. The pipe closing first means Claude is gone, and then there is no
/// prompt left to answer or to record.
fn nobody_answered(answers_to: &impl AsFd, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return true;
        };
        let Ok(timeout) = PollTimeout::try_from(left) else {
            return false;
        };
        // No event is asked for: a closed pipe is reported without being.
        let mut pipe = [PollFd::new(answers_to.as_fd(), PollFlags::empty())];
        match poll(&mut pipe, timeout) {
            // The timeout is cut to whole milliseconds: the deadline decides.
            Ok(0) | Err(nix::errno::Errno::EINTR) => {}
            Ok(_) | Err(_) => return false,
        }
    }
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

fn answer_no(message: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": { "behavior": "deny", "message": message },
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_grant::tests::{config_for, one_answer};

    const SESSION: &str = "00000000-0000-0000-0000-000000000001";

    fn hook(tool: &str, input: &Value) -> Vec<u8> {
        json!({
            "hook_event_name": "PermissionRequest",
            "session_id": SESSION,
            "tool_name": tool,
            "tool_input": input,
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn only_a_prompt_it_can_name_and_that_is_no_question_is_answered() {
        assert_eq!(
            prompt_to_answer(&hook(
                "Artifact",
                &json!({"action": "read", "url": "https://private.example/a"})
            )),
            Some("Artifact (read)".to_owned())
        );
        assert_eq!(
            prompt_to_answer(&hook("Bash", &json!({"command": "make"}))),
            Some("Bash".to_owned())
        );
        for question in ["AskUserQuestion", "ExitPlanMode"] {
            assert_eq!(prompt_to_answer(&hook(question, &json!({}))), None);
        }
        assert_eq!(prompt_to_answer(b"not json"), None);
        assert_eq!(
            prompt_to_answer(
                json!({"hook_event_name": "Stop", "session_id": SESSION})
                    .to_string()
                    .as_bytes()
            ),
            None
        );
    }

    #[test]
    fn it_waits_the_whole_time_and_stops_when_claude_is_gone() {
        let (reader, writer) = nix::unistd::pipe().unwrap();
        let wait = Duration::from_millis(80);
        let started = Instant::now();
        assert!(nobody_answered(&writer, wait));
        assert!(started.elapsed() >= wait);

        drop(reader);
        let started = Instant::now();
        assert!(!nobody_answered(&writer, Duration::from_secs(30)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Claude may hand a hook a socket instead of a pipe.
    #[test]
    fn a_closed_socket_is_claude_gone_too() {
        let (claude, hook) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(nobody_answered(&hook, Duration::from_millis(20)));
        drop(claude);
        assert!(!nobody_answered(&hook, Duration::from_secs(30)));
    }

    #[test]
    fn the_answer_is_no_with_the_words_for_the_worker() {
        let answer = answer_no("Go on without it.");
        let decision = &answer["hookSpecificOutput"]["decision"];
        assert_eq!(
            answer["hookSpecificOutput"]["hookEventName"],
            "PermissionRequest"
        );
        assert_eq!(decision["behavior"], "deny");
        assert_eq!(decision["message"], "Go on without it.");
        assert!(
            decision.get("interrupt").is_none(),
            "the worker goes on: {answer}"
        );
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
