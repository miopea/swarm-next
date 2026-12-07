//! The operator's read-later notices page (ADR 0209).
use std::{str::FromStr, sync::Arc};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use swarm_domain::NoticeId;
use swarm_persistence::NoticeRead;

use crate::{ApiError, AppState, authorize, task_store, unix_timestamp};

#[derive(Deserialize)]
pub(super) struct NoticesQuery {
    limit: Option<u32>,
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "notices_unavailable",
        "Notices are unavailable; no empty list was inferred",
    )
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<NoticesQuery>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let notices = task_store(&state)?
        .notices(unix_timestamp(), query.limit.unwrap_or(100))
        .map_err(|_| unavailable())?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(notices)).into_response())
}

pub(super) async fn mark_read(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let id = NoticeId::from_str(&id).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_notice_id",
            "That is not a notice id",
        )
    })?;
    match task_store(&state)?
        .mark_notice_read(id, unix_timestamp())
        .map_err(|_| unavailable())?
    {
        NoticeRead::Marked | NoticeRead::AlreadyRead => Ok(StatusCode::NO_CONTENT.into_response()),
        NoticeRead::Missing => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "notice_not_found",
            "No such notice; it may have aged out",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HostClient, router};
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request},
    };
    use swarm_domain::ProviderKind;
    use swarm_persistence::TaskStore;
    use tower::ServiceExt;

    fn app(store: TaskStore) -> axum::Router {
        router(
            AppState::default()
                .with_terminal_host(HostClient::new("/unreachable/socket"), "secret")
                .with_task_store(store),
        )
    }

    fn request(method: Method, uri: &str, authorized: bool) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        if authorized {
            builder = builder.header("authorization", "Bearer secret");
        }
        builder.body(Body::empty()).unwrap()
    }

    async fn json(response: Response) -> serde_json::Value {
        serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn the_operator_reads_notices_and_marks_one_read() {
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
        let id = store
            .post_notice(
                worker.id,
                "Proofing digest",
                "Two values flagged.",
                None,
                unix_timestamp(),
            )
            .unwrap()
            .unwrap();
        let app = app(store);
        for (method, uri) in [
            (Method::GET, "/api/v1/notices".to_owned()),
            (Method::POST, format!("/api/v1/notices/{id}/read")),
        ] {
            assert_eq!(
                app.clone()
                    .oneshot(request(method, &uri, false))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::UNAUTHORIZED,
                "{uri}"
            );
        }
        let response = app
            .clone()
            .oneshot(request(Method::GET, "/api/v1/notices?limit=10", true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let payload = json(response).await;
        assert_eq!(payload["unread_count"], 1);
        assert_eq!(payload["notices"][0]["title"], "Proofing digest");
        assert_eq!(payload["notices"][0]["posted_by_name"], "Petal");
        assert_eq!(payload["notices"][0]["read_at"], serde_json::Value::Null);

        let read = format!("/api/v1/notices/{id}/read");
        for _ in 0..2 {
            assert_eq!(
                app.clone()
                    .oneshot(request(Method::POST, &read, true))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::NO_CONTENT,
                "marking read twice is not an error"
            );
        }
        let payload = json(
            app.clone()
                .oneshot(request(Method::GET, "/api/v1/notices", true))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(payload["unread_count"], 0);
        assert!(payload["notices"][0]["read_at"].is_i64());
        assert_eq!(
            app.clone()
                .oneshot(request(
                    Method::POST,
                    &format!("/api/v1/notices/{}/read", NoticeId::new()),
                    true
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.oneshot(request(
                Method::POST,
                "/api/v1/notices/not-an-id/read",
                true
            ))
            .await
            .unwrap()
            .status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn a_missing_store_is_an_error_not_an_empty_list() {
        let app = router(
            AppState::default()
                .with_terminal_host(HostClient::new("/unreachable/socket"), "secret"),
        );
        let response = app
            .oneshot(request(Method::GET, "/api/v1/notices", true))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
