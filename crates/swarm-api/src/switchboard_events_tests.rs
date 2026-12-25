use std::time::Duration;

use serde_json::json;
use tokio::time::timeout;

use super::*;
use crate::switchboard::tests::outside;

fn line(message: &Value) -> String {
    format!("event: message\ndata: {message}\n\n")
}

fn notice(name: &str, params: &Value) -> String {
    line(&json!({
        "jsonrpc": "2.0", "method": format!("notifications/events/{name}"), "params": params,
    }))
}

/// Whether a look was asked for since this was last read.
async fn look_asked_for(hive: &Switchboard) -> bool {
    timeout(Duration::from_millis(50), hive.waiting().notified())
        .await
        .is_ok()
}

/// The done line: an arrival asks for a look without waiting for the minute.
/// So does the stream opening, for what arrived while there was none.
#[tokio::test]
async fn an_arrival_asks_for_a_look_at_once() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let hive = outside.connected(directory.path()).await;
    let opened = notice("active", &json!({ "cursor": "4", "heartbeatMs": 30000 }));
    let arrived = notice(
        "event",
        &json!({ "name": "items.waiting", "data": { "waiting": 1 }, "cursor": "5" }),
    );
    let quiet = notice("heartbeat", &json!({ "cursor": "5" })) + ": keepalive\n\n";
    let ended = line(&json!({ "jsonrpc": "2.0", "id": 1, "result": {} }));

    for (says, asks) in [
        (opened + &ended, true),
        (arrived + &ended, true),
        (quiet + &ended, false),
    ] {
        outside.seen.lock().unwrap().streams = vec![says];
        assert_eq!(hold(&hive, &mut String::new()).await, Ok(()));
        assert_eq!(look_asked_for(&hive).await, asks);
    }
}

/// Until the owner allows it, and once they take it back, the switchboard says
/// why, and no look is asked for because of it.
#[tokio::test]
async fn a_stream_the_owner_has_not_allowed_says_why() {
    let outside = outside().await;
    let directory = tempfile::tempdir().unwrap();
    let hive = outside.connected(directory.path()).await;

    let refused = hold(&hive, &mut String::new()).await.unwrap_err();
    assert!(
        refused.contains("has not turned on MCP Events"),
        "{refused}"
    );

    let error = json!({ "error": { "code": -32024, "message": "No longer." } });
    outside.seen.lock().unwrap().streams = vec![notice("terminated", &error)];
    let ended = hold(&hive, &mut String::new()).await.unwrap_err();
    assert!(ended.contains("No longer."), "{ended}");
    assert!(!look_asked_for(&hive).await);
}
