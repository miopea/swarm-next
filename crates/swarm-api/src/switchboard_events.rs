//! The switchboard says when something waits for this Hive (ADR 0343).
//!
//! Swarm holds one outbound stream open over the connection its looks use, so
//! nothing here accepts a connection. What arrives on it only starts the next
//! look sooner: it names no task and no sender, and nothing is filed from it.
//!
//! ⚠️ THE LOOK ONCE A MINUTE STAYS. The stream is refused until the agent's
//! owner chooses MCP Events there, and it ends every ten minutes. Whatever
//! arrives meanwhile is found by the look each new stream starts with, or by
//! the next one on the minute.

use std::time::Duration;

use serde_json::Value;
use tokio::time::{Instant, sleep, timeout};

use super::{AppState, switchboard::Switchboard};

/// How soon the stream is opened again. Each short one doubles the wait.
const FIRST_WAIT: Duration = Duration::from_secs(1);
/// So a stream the owner has just allowed is open within a minute.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// A stream that lasted this long was a good one, so the wait starts over.
const LASTED: Duration = Duration::from_secs(60);
/// The switchboard says something at least every 30 seconds. A stream quiet
/// for this long is gone, though nothing closed it.
const QUIET: Duration = Duration::from_secs(90);
/// An event is a few hundred bytes.
const MAX_LINE_BYTES: usize = 64 * 1024;

const PUSHING: &str = "the switchboard tells this Hive when something waits";

impl AppState {
    /// Holds the stream open for as long as a switchboard is connected. Never
    /// returns, and writes nothing, so it can be dropped at any point.
    pub async fn listen_to_switchboard(&self) {
        listen(&self.switchboard).await;
    }
}

async fn listen(switchboard: &Switchboard) {
    let mut said = String::new();
    let mut wait = FIRST_WAIT;
    loop {
        let began = Instant::now();
        if switchboard.is_connected()
            && let Err(why) = hold(switchboard, &mut said).await
        {
            say(&mut said, &why);
        }
        if began.elapsed() >= LASTED || !switchboard.is_connected() {
            wait = FIRST_WAIT;
        }
        sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

/// Logs how it stands when that changed, not on every reopening.
fn say(said: &mut String, now: &str) {
    if said != now {
        tracing::info!(state = now, "switchboard events");
        now.clone_into(said);
    }
}

/// Opens one stream and starts a look for everything it says, until it ends.
async fn hold(switchboard: &Switchboard, said: &mut String) -> Result<(), String> {
    let opened_for = switchboard.connection();
    let mut stream = switchboard.open_events().await?;
    let mut held = Vec::new();
    loop {
        let chunk = timeout(QUIET, stream.chunk())
            .await
            .map_err(|_| "the switchboard's events went quiet".to_owned())?
            .map_err(|_| "the switchboard's events were cut off".to_owned())?;
        // Disconnected, or connected as something else, in Settings.
        if switchboard.connection() != opened_for {
            return Ok(());
        }
        let Some(chunk) = chunk else {
            return Ok(());
        };
        held.extend_from_slice(&chunk);
        while let Some(end) = held.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = held.drain(..=end).collect();
            match heard(&line) {
                Heard::Nothing => {}
                Heard::Look => {
                    say(said, PUSHING);
                    switchboard.waiting().notify_one();
                }
                Heard::Ended => return Ok(()),
                Heard::Refused(why) => return Err(why),
            }
        }
        if held.len() > MAX_LINE_BYTES {
            return Err("the switchboard sent an event too long to read".to_owned());
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Heard {
    /// A heartbeat, or a line that carries no message.
    Nothing,
    /// The stream opened, or something arrived.
    Look,
    /// Its ten minutes are over.
    Ended,
    /// It will say nothing more, and why.
    Refused(String),
}

/// What one line of the stream says.
fn heard(line: &[u8]) -> Heard {
    let Some(message) = line
        .strip_prefix(b"data:")
        .and_then(|data| serde_json::from_slice::<Value>(data).ok())
    else {
        return Heard::Nothing;
    };
    let why = |error: &Value| {
        let why = error["message"].as_str().unwrap_or("it gave no reason");
        Heard::Refused(format!("the switchboard ended its events: {why}"))
    };
    match message["method"].as_str() {
        Some("notifications/events/active" | "notifications/events/event") => Heard::Look,
        Some("notifications/events/terminated") => why(&message["params"]["error"]),
        None if message.get("error").is_some() => why(&message["error"]),
        None if message.get("result").is_some() => Heard::Ended,
        _ => Heard::Nothing,
    }
}

#[cfg(test)]
#[path = "switchboard_events_tests.rs"]
mod tests;
