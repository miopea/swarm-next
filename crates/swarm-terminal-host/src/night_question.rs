//! Asks Swarm whether night watch refuses a worker's question (ADR 0310).
//!
//! `swarm-terminal-host provider-night-question <worker MCP config>` is run by
//! the worker's grant mod as a question is about to open in its terminal. It
//! prints the words the worker reads with the refusal, and nothing when
//! Swarm lets the question ask. Every failure prints nothing too: a question
//! is refused only on Swarm's own word, and otherwise waits for a person as
//! it would have.
use std::path::Path;

use serde_json::{Value, json};

use crate::provider_grant::post;

pub(crate) async fn run(config: Option<&str>) {
    let refused = match config {
        Some(config) => ask(Path::new(config)).await,
        None => {
            Err("usage: swarm-terminal-host provider-night-question <worker MCP config>".into())
        }
    };
    match refused {
        Ok(Some(note)) => println!("{note}"),
        Ok(None) => {}
        Err(error) => eprintln!("swarm-terminal-host provider-night-question: {error}"),
    }
}

/// One try: a question can wait for a person, and a worker should not stand
/// still for Swarm twice.
async fn ask(config: &Path) -> Result<Option<String>, String> {
    let answer = post(
        config,
        swarm_terminal::NIGHT_QUESTION_PATH_SUFFIX,
        &json!({}),
    )
    .await?;
    Ok(answer
        .get("note")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_grant::tests::{config_for, one_answer};

    #[tokio::test]
    async fn only_swarms_own_words_refuse_a_question() {
        let directory = tempfile::tempdir().unwrap();
        for (status, body, refused) in [
            (
                "200 OK",
                r#"{"note":"Night watch is on."}"#,
                Ok(Some("Night watch is on.")),
            ),
            ("200 OK", r#"{"note":null}"#, Ok(None)),
            ("200 OK", r#"{"note":"  "}"#, Ok(None)),
            ("200 OK", r#"{"note":true}"#, Ok(None)),
            ("200 OK", "{}", Ok(None)),
            ("503 Service Unavailable", "", Err(())),
        ] {
            let (url, served) = one_answer(status, body).await;
            let config = config_for(&directory, &url);
            assert_eq!(
                ask(&config).await.map_err(drop),
                refused.map(|note| note.map(str::to_owned)),
                "{status} {body}"
            );
            let request = served.await.unwrap();
            assert!(
                request.starts_with("POST /mcp/night-question "),
                "{request}"
            );
        }
        assert!(ask(Path::new("/nonexistent/worker.json")).await.is_err());
    }
}
