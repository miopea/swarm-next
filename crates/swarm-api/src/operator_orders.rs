//! The operator's recorded orders on the board (ADR 0247).
//!
//! Reading them is the board's ordinary read. Recording and lifting one take
//! the operator's own credential, never the loopback trust a local agent
//! shares: an order binds Queen, so only the operator writes one.
use std::{str::FromStr, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use swarm_domain::{OperatorOrderId, OrderEnd, OrderKind};

use crate::{
    ApiError, AppState, auth::authorize_operator_credential, authorize, task_store,
    task_store_error, unix_timestamp,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordOrder {
    words: String,
    /// Absent is "the next morning", the end an order given with none has.
    end: Option<OrderEnd>,
    /// What Swarm itself holds the order to, if anything (ADR 0250).
    #[serde(default)]
    kind: Option<OrderKind>,
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let orders = task_store(&state)?
        .operator_orders(unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(orders)).into_response())
}

pub(super) async fn record(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(request): Json<RecordOrder>,
) -> Result<Response, ApiError> {
    authorize_operator_credential(&state, &headers)?;
    let order = task_store(&state)?
        .record_operator_order(
            &request.words,
            request.end.unwrap_or(OrderEnd::NextMorning),
            request.kind,
            unix_timestamp(),
        )
        .map_err(|error| task_store_error(&error))?;
    Ok((StatusCode::CREATED, Json(order)).into_response())
}

pub(super) async fn lift(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    authorize_operator_credential(&state, &headers)?;
    let id = OperatorOrderId::from_str(&id).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_operator_order_id",
            "That is not an order id",
        )
    })?;
    let order = task_store(&state)?
        .lift_operator_order(id, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    Ok(Json(order).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostClient, router};
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request},
    };
    use swarm_domain::{OrderEnd, ProviderKind, RECORD_ORDER_ACTION};
    use swarm_persistence::TaskStore;
    use tower::ServiceExt;

    fn app(store: TaskStore) -> axum::Router {
        router(
            AppState::default()
                .with_terminal_host(HostClient::new("/unreachable/socket"), "secret")
                .with_task_store(store),
        )
    }

    /// `Operator` carries the credential; `Loopback` is a local process on the
    /// machine, trusted for reads and nothing that binds Queen.
    #[derive(Clone, Copy)]
    enum Caller {
        Operator,
        Loopback,
        Nobody,
    }

    fn request(method: Method, uri: &str, caller: Caller, body: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        match caller {
            Caller::Operator => builder = builder.header("authorization", "Bearer secret"),
            Caller::Loopback => builder = builder.header("host", "127.0.0.1:8766"),
            Caller::Nobody => {}
        }
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        builder
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_owned())))
            .unwrap()
    }

    async fn json(response: Response) -> serde_json::Value {
        serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn only_the_operator_records_or_lifts_an_order_and_any_local_reader_sees_it() {
        let store = TaskStore::in_memory().unwrap();
        let app = app(store.clone());
        let body = r#"{"words":"Only main workers tonight","end":{"kind":"until_lifted"}}"#;
        for caller in [Caller::Nobody, Caller::Loopback] {
            let response = app
                .clone()
                .oneshot(request(
                    Method::POST,
                    "/api/v1/operator-orders",
                    caller,
                    Some(body),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        assert!(
            store
                .operator_orders_in_force(unix_timestamp())
                .unwrap()
                .is_empty()
        );

        let response = app
            .clone()
            .oneshot(request(
                Method::POST,
                "/api/v1/operator-orders",
                Caller::Operator,
                Some(body),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let recorded = json(response).await;
        assert_eq!(recorded["words"], "Only main workers tonight");
        assert_eq!(recorded["ends_at"], serde_json::Value::Null);
        let id = recorded["id"].as_str().unwrap().to_owned();

        let response = app
            .clone()
            .oneshot(request(
                Method::GET,
                "/api/v1/operator-orders",
                Caller::Loopback,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let listed = json(response).await;
        assert_eq!(listed["in_force"][0]["id"], id.as_str());
        assert_eq!(listed["next_morning"], serde_json::Value::Null);

        let lift = format!("/api/v1/operator-orders/{id}/lift");
        let response = app
            .clone()
            .oneshot(request(Method::POST, &lift, Caller::Loopback, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let response = app
            .clone()
            .oneshot(request(Method::POST, &lift, Caller::Operator, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(json(response).await["lifted_at"].is_i64());
        let response = app
            .clone()
            .oneshot(request(Method::POST, &lift, Caller::Operator, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(json(response).await["code"], "operator_order_not_in_force");
    }

    #[tokio::test]
    async fn a_refused_order_says_what_works_instead() {
        let app = app(TaskStore::in_memory().unwrap());
        // No end named, and this Hive has no Night Watch hours.
        let response = app
            .clone()
            .oneshot(request(
                Method::POST,
                "/api/v1/operator-orders",
                Caller::Operator,
                Some(r#"{"words":"No releases tonight"}"#),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let refused = json(response).await;
        assert_eq!(refused["code"], "invalid_operator_order");
        assert!(
            refused["message"]
                .as_str()
                .unwrap()
                .contains("Name its end, or record it until lifted"),
            "{refused}"
        );
        let response = app
            .oneshot(request(
                Method::POST,
                "/api/v1/operator-orders/not-an-id/lift",
                Caller::Operator,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn pressing_record_this_order_takes_the_operators_credential() {
        let store = TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Petal",
                ProviderKind::ClaudeCode,
                "/workspace/petal",
                false,
                1,
            )
            .unwrap();
        let card = store
            .file_operator_order_card(
                worker.id,
                None,
                "Only main workers tonight",
                OrderEnd::UntilLifted,
                Some(OrderKind::NoSpareWorkers),
                unix_timestamp(),
            )
            .unwrap();
        assert!(
            card.reason.contains(OrderKind::NoSpareWorkers.effect()),
            "the card says what pressing it makes Swarm do"
        );
        let app = app(store.clone());
        let resolve = format!("/api/v1/decisions/{}/resolution", card.id);
        let press =
            serde_json::json!({ "action": RECORD_ORDER_ACTION, "surface": "inbox" }).to_string();
        let response = app
            .clone()
            .oneshot(request(
                Method::PATCH,
                &resolve,
                Caller::Loopback,
                Some(&press),
            ))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "the agent that filed the card cannot press it from this machine"
        );
        assert!(
            store
                .operator_orders_in_force(unix_timestamp())
                .unwrap()
                .is_empty()
        );

        let response = app
            .oneshot(request(
                Method::PATCH,
                &resolve,
                Caller::Operator,
                Some(&press),
            ))
            .await
            .unwrap();
        assert!(response.status().is_success(), "{}", response.status());
        let orders = store.operator_orders_in_force(unix_timestamp()).unwrap();
        assert_eq!(orders.len(), 1);
        assert_eq!(orders[0].decision_id, Some(card.id));
        assert_eq!(
            orders[0].kind,
            Some(OrderKind::NoSpareWorkers),
            "the press records the kind the card was filed with (ADR 0250)"
        );
    }
}
