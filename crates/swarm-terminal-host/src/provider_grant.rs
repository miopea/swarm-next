//! Asks Swarm about a command for the grant mod (ADR 0129, ADR 0130).
//!
//! `swarm-terminal-host provider-grant <worker MCP config>` is run by the
//! mod's `tool.check` hook with `{"command": "...", "cwd": "..."}` on standard
//! input, `cwd` being the directory the worker's shell is in. It prints
//! `granted` only when Swarm spent a live grant for exactly that command
//! there, and `not granted` otherwise. Every failure reads as `not granted`,
//! so the worker's permission checks decide exactly as they would have
//! without a grant. When the grant was a command card's, a second line names
//! the card, whose run that starts (ADR 0294).
//!
//! `swarm-terminal-host provider-run-over <worker MCP config>` is run when
//! that card's call came back in the foreground, with `{"decision_id"}` on
//! standard input, and tells Swarm the run is over. It prints nothing.
//!
//! `swarm-terminal-host provider-refused <worker MCP config>` is run when
//! Claude's auto mode has refused a command, with `"reason"` added to that
//! input. Swarm may put its grant button up for it; this prints what Swarm
//! says the worker should read beside the refusal, and nothing when Swarm
//! says nothing or cannot be reached.
use std::{path::Path, time::Duration};

use reqwest::{Client, header};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

/// Larger than any command a request may carry, with room for JSON escaping.
const MAX_INPUT_BYTES: u64 = 64 * 1024;
/// A worker's MCP config is a few hundred bytes.
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
/// Every shell command waits on this answer, so a stalled API costs at most
/// this much before the worker's own checks decide.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) async fn run_refused(config: Option<&str>) {
    let note = match config {
        Some(config) => match read_input().await {
            Ok(input) => report(Path::new(config), &input).await,
            Err(error) => Err(error),
        },
        None => Err("usage: swarm-terminal-host provider-refused <worker MCP config>".into()),
    };
    match note {
        Ok(Some(note)) => println!("{note}"),
        Ok(None) => {}
        Err(error) => eprintln!("swarm-terminal-host provider-refused: {error}"),
    }
}

pub(crate) async fn run(config: Option<&str>) {
    let granted = match config {
        Some(config) => match read_input().await {
            Ok(input) => ask(Path::new(config), &input).await,
            Err(error) => Err(error),
        },
        None => Err("usage: swarm-terminal-host provider-grant <worker MCP config>".into()),
    };
    match granted {
        Ok(Spent { granted: true, run }) => {
            println!("granted");
            if let Some(run) = run {
                println!("{run}");
            }
        }
        Ok(Spent { granted: false, .. }) => println!("not granted"),
        Err(error) => {
            eprintln!("swarm-terminal-host provider-grant: {error}");
            println!("not granted");
        }
    }
}

pub(crate) async fn run_over(config: Option<&str>) {
    let told = match config {
        Some(config) => match read_input().await {
            Ok(input) => tell_over(Path::new(config), &input).await,
            Err(error) => Err(error),
        },
        None => Err("usage: swarm-terminal-host provider-run-over <worker MCP config>".into()),
    };
    if let Err(error) = told {
        eprintln!("swarm-terminal-host provider-run-over: {error}");
    }
}

/// What Swarm answered a grant check: whether it spent a grant, and the card
/// whose run that started, when the grant was a card's (ADR 0294).
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Spent {
    pub(crate) granted: bool,
    pub(crate) run: Option<String>,
}

pub(crate) async fn read_input() -> Result<Vec<u8>, String> {
    let mut input = Vec::new();
    tokio::io::stdin()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut input)
        .await
        .map_err(|error| format!("could not read the command: {error}"))?;
    Ok(input)
}

pub(crate) async fn ask(config: &Path, input: &[u8]) -> Result<Spent, String> {
    spend(config, input, false).await
}

/// As `ask`, but only a grant the operator pressed counts, never one Queen
/// granted (ADR 0179).
pub(crate) async fn ask_operator(config: &Path, input: &[u8]) -> Result<bool, String> {
    Ok(spend(config, input, true).await?.granted)
}

async fn spend(config: &Path, input: &[u8], operator_only: bool) -> Result<Spent, String> {
    let (command, cwd, _) = command_input(input)?;
    let mut body = json!({ "command": command, "cwd": cwd });
    if operator_only {
        body["operator_only"] = Value::Bool(true);
    }
    let answer = post(config, swarm_terminal::COMMAND_GRANT_PATH_SUFFIX, &body).await?;
    let granted = answer.get("granted").and_then(Value::as_bool) == Some(true);
    // Only an id goes back to the mod, which hands it on as it is.
    let run = answer
        .get("run")
        .and_then(Value::as_str)
        .filter(|run| granted && is_card_id(run))
        .map(str::to_owned);
    Ok(Spent { granted, run })
}

/// Tells Swarm that the call a card's grant let start came back in the
/// foreground, so its run is over (ADR 0294).
async fn tell_over(config: &Path, input: &[u8]) -> Result<(), String> {
    if input.len() as u64 > MAX_INPUT_BYTES {
        return Err("the input is too long to name a card".into());
    }
    let input = serde_json::from_slice::<Value>(input).map_err(|_| "the input is not JSON")?;
    let decision_id = input
        .get("decision_id")
        .and_then(Value::as_str)
        .filter(|id| is_card_id(id))
        .ok_or("the input names no card")?;
    post(
        config,
        swarm_terminal::COMMAND_RUN_OVER_PATH_SUFFIX,
        &json!({ "decision_id": decision_id }),
    )
    .await
    .map(drop)
}

/// Tells Swarm that auto mode refused this command, and returns what Swarm
/// says the worker should read beside the refusal.
async fn report(config: &Path, input: &[u8]) -> Result<Option<String>, String> {
    let (command, cwd, reason) = command_input(input)?;
    let answer = post(
        config,
        swarm_terminal::COMMAND_REFUSED_PATH_SUFFIX,
        &json!({ "command": command, "cwd": cwd, "reason": reason }),
    )
    .await?;
    Ok(answer
        .get("note")
        .and_then(Value::as_str)
        .filter(|note| !note.trim().is_empty())
        .map(str::to_owned))
}

/// A card's id as Swarm writes it: a hyphenated UUID. Swarm reads it as a
/// card; this only keeps anything else from passing through.
fn is_card_id(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, letter)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                letter == '-'
            } else {
                letter.is_ascii_hexdigit()
            }
        })
}

/// The command, the shell's directory and any refusal reason from the mod.
pub(crate) fn command_input(
    input: &[u8],
) -> Result<(String, Option<String>, Option<String>), String> {
    if input.len() as u64 > MAX_INPUT_BYTES {
        return Err("the command is longer than any grant can carry".into());
    }
    let input = serde_json::from_slice::<Value>(input).map_err(|_| "the input is not JSON")?;
    let text = |field: &str| input.get(field).and_then(Value::as_str).map(str::to_owned);
    let command = text("command").ok_or("the input names no command")?;
    Ok((command, text("cwd"), text("reason")))
}

/// Posts to one of Swarm's worker endpoints with the worker's own credential.
pub(crate) async fn post(config: &Path, suffix: &str, body: &Value) -> Result<Value, String> {
    let mut config_bytes = Vec::new();
    tokio::fs::File::open(config)
        .await
        .map_err(|error| format!("could not open the worker's MCP config: {error}"))?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut config_bytes)
        .await
        .map_err(|error| format!("could not read the worker's MCP config: {error}"))?;
    let (url, authorization) = endpoint(&config_bytes, suffix)?;
    let client = Client::builder()
        .timeout(ANSWER_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .post(url)
        .header(header::AUTHORIZATION, authorization)
        .json(body)
        .send()
        .await
        .map_err(|error| format!("Swarm did not answer: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("Swarm answered {}", response.status()));
    }
    response
        .json::<Value>()
        .await
        .map_err(|error| format!("Swarm's answer was not JSON: {error}"))
}

/// A Swarm worker endpoint and the worker's own credential, from its MCP config.
///
/// The config names Swarm's server under whichever name it was written with,
/// so the server is found by the two variables the MCP proxy itself reads.
fn endpoint(config: &[u8], suffix: &str) -> Result<(String, String), String> {
    if config.len() as u64 > MAX_CONFIG_BYTES {
        return Err("the worker's MCP config is too large".into());
    }
    let config: Value =
        serde_json::from_slice(config).map_err(|_| "the worker's MCP config is not JSON")?;
    let servers = config
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or("the worker's MCP config names no servers")?;
    servers
        .values()
        .find_map(|server| {
            let env = server.get("env")?;
            let url = env.get("SWARM_MCP_URL")?.as_str()?;
            let authorization = env.get("SWARM_MCP_AUTHORIZATION")?.as_str()?;
            Some((
                format!("{}{suffix}", url.trim_end_matches('/')),
                authorization.to_owned(),
            ))
        })
        .ok_or_else(|| "the worker's MCP config does not name Swarm".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_endpoint_is_the_worker_mcp_url_with_the_grant_path() {
        let config = json!({
            "mcpServers": {
                "other": { "command": "x" },
                "swarm": {
                    "command": "swarm-terminal-host",
                    "env": {
                        "SWARM_MCP_URL": "http://127.0.0.1:8766/mcp",
                        "SWARM_MCP_AUTHORIZATION": "Bearer worker-token"
                    }
                }
            }
        });
        let grant = swarm_terminal::COMMAND_GRANT_PATH_SUFFIX;
        assert_eq!(
            endpoint(config.to_string().as_bytes(), grant).unwrap(),
            (
                "http://127.0.0.1:8766/mcp/command-grant".to_owned(),
                "Bearer worker-token".to_owned()
            )
        );
        assert_eq!(
            endpoint(
                config.to_string().as_bytes(),
                swarm_terminal::COMMAND_REFUSED_PATH_SUFFIX
            )
            .unwrap()
            .0,
            "http://127.0.0.1:8766/mcp/command-refused"
        );
        assert!(endpoint(b"{}", grant).is_err());
        assert!(endpoint(b"not json", grant).is_err());
    }

    /// Serves one canned HTTP answer and hands back the request it read.
    pub(crate) async fn one_answer(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 4096];
            loop {
                let read = stream.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= split + 4 + length {
                        break;
                    }
                }
            }
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(answer.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (url, served)
    }

    pub(crate) fn config_for(directory: &tempfile::TempDir, url: &str) -> std::path::PathBuf {
        let path = directory.path().join("worker.json");
        std::fs::write(
            &path,
            json!({ "mcpServers": { "swarm": { "env": {
                "SWARM_MCP_URL": url,
                "SWARM_MCP_AUTHORIZATION": "Bearer worker-token"
            } } } })
            .to_string(),
        )
        .unwrap();
        path
    }

    #[tokio::test]
    async fn granted_only_when_swarm_says_it_spent_a_grant_for_this_command() {
        let directory = tempfile::tempdir().unwrap();
        let input =
            json!({ "command": "cd /srv && ./release --slot 'a*'", "cwd": "/home/w" }).to_string();

        let (url, served) = one_answer("200 OK", r#"{"granted":true}"#).await;
        let config = config_for(&directory, &url);
        assert_eq!(
            ask(&config, input.as_bytes()).await,
            Ok(Spent {
                granted: true,
                run: None
            })
        );
        let request = served.await.unwrap();
        assert!(request.starts_with("POST /mcp/command-grant "), "{request}");
        assert!(
            request.contains("authorization: Bearer worker-token"),
            "{request}"
        );
        assert!(
            request.ends_with(r#"{"command":"cd /srv && ./release --slot 'a*'","cwd":"/home/w"}"#),
            "the exact text, and where it runs, are what Swarm compares: {request}"
        );

        let (url, served) = one_answer("200 OK", r#"{"granted":false}"#).await;
        let config = config_for(&directory, &url);
        assert_eq!(
            ask(&config, input.as_bytes())
                .await
                .map(|spent| spent.granted),
            Ok(false)
        );
        served.await.unwrap();

        let (url, served) = one_answer("401 Unauthorized", "").await;
        let config = config_for(&directory, &url);
        assert!(ask(&config, input.as_bytes()).await.is_err());
        served.await.unwrap();
    }

    /// ADR 0294: a card's grant names the card, so the mod can say when its
    /// call came back, and that is told to Swarm with the card alone. Only
    /// an id is passed on, either way.
    #[tokio::test]
    async fn a_cards_grant_names_its_run_and_its_end_is_told_to_swarm() {
        let directory = tempfile::tempdir().unwrap();
        let input = json!({ "command": "bash /scratch/w.sh" }).to_string();
        let card = "0199aaaa-0000-7000-8000-000000000002";
        for (answer, run) in [
            (
                r#"{"granted":true,"run":"0199aaaa-0000-7000-8000-000000000002"}"#,
                Some(card),
            ),
            (r#"{"granted":true,"run":"card; rm -rf /"}"#, None),
            (
                r#"{"granted":false,"run":"0199aaaa-0000-7000-8000-000000000002"}"#,
                None,
            ),
        ] {
            let (url, served) = one_answer("200 OK", answer).await;
            let config = config_for(&directory, &url);
            let spent = ask(&config, input.as_bytes()).await.unwrap();
            assert_eq!(spent.run.as_deref(), run, "{answer}");
            served.await.unwrap();
        }

        let (url, served) = one_answer("200 OK", r#"{"settled":true}"#).await;
        let config = config_for(&directory, &url);
        let over = json!({ "decision_id": card }).to_string();
        assert_eq!(tell_over(&config, over.as_bytes()).await, Ok(()));
        let request = served.await.unwrap();
        assert!(
            request.starts_with("POST /mcp/command-run-over "),
            "{request}"
        );
        assert!(
            request.contains("authorization: Bearer worker-token"),
            "{request}"
        );
        assert!(
            request.ends_with(&format!(r#"{{"decision_id":"{card}"}}"#)),
            "{request}"
        );
        for unnamed in [r#"{"decision_id":"x"}"#, "{}", "not json"] {
            assert!(
                tell_over(&config, unnamed.as_bytes()).await.is_err(),
                "{unnamed}"
            );
        }
    }

    /// A refusal is reported with the exact text, the folder and Claude's
    /// reason, and Swarm's words come back for the worker to read. Anything
    /// else, a failure included, adds nothing to the refusal.
    #[tokio::test]
    async fn a_refusal_is_reported_and_only_swarms_note_comes_back() {
        let directory = tempfile::tempdir().unwrap();
        let input = json!({
            "command": "./release --slot 'a*'",
            "cwd": "/srv/app",
            "reason": "[Production Deploy]"
        })
        .to_string();

        let (url, served) = one_answer(
            "200 OK",
            r#"{"asked":true,"note":"Swarm has asked the operator."}"#,
        )
        .await;
        let config = config_for(&directory, &url);
        assert_eq!(
            report(&config, input.as_bytes()).await,
            Ok(Some("Swarm has asked the operator.".to_owned()))
        );
        let request = served.await.unwrap();
        assert!(
            request.starts_with("POST /mcp/command-refused "),
            "{request}"
        );
        assert!(
            request.contains("authorization: Bearer worker-token"),
            "{request}"
        );
        assert!(
            request.ends_with(
                r#"{"command":"./release --slot 'a*'","cwd":"/srv/app","reason":"[Production Deploy]"}"#
            ),
            "{request}"
        );

        for body in [r#"{"asked":false}"#, r#"{"asked":true,"note":"  "}"#] {
            let (url, served) = one_answer("200 OK", body).await;
            let config = config_for(&directory, &url);
            assert_eq!(report(&config, input.as_bytes()).await, Ok(None), "{body}");
            served.await.unwrap();
        }

        let (url, served) = one_answer("503 Service Unavailable", "").await;
        let config = config_for(&directory, &url);
        assert!(report(&config, input.as_bytes()).await.is_err());
        served.await.unwrap();
    }

    #[tokio::test]
    async fn unreadable_input_or_an_absent_swarm_grants_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let config = config_for(&directory, "http://127.0.0.1:9/mcp");
        let input = json!({ "command": "true" }).to_string();
        assert!(ask(&config, input.as_bytes()).await.is_err());
        assert!(ask(&config, b"not json").await.is_err());
        let oversized = vec![b' '; usize::try_from(MAX_INPUT_BYTES).unwrap() + 1];
        assert!(ask(&config, &oversized).await.is_err());
    }
}
