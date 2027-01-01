use crate::engine::events::ExecutionEvent;
use crate::promote::promote_inline;
use crate::{
    auth::{api_key_auth, ApiKey},
    config::Config,
    engine::{
        run::{run_execution, run_inline_execution},
        validate_inline::validate_inline_config,
        ExecutionMode,
    },
    inline::InlineConfig,
};
use serde_json::json;

use axum::{
    body::Body,
    debug_handler,
    http::{Request, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};

use axum::extract::{DefaultBodyLimit, State};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, time::Duration};
use tokio::net::TcpListener;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use tracing::Span;

/* ---------------- server ---------------- */

pub async fn serve(addr: &str, timeout_ms: u64) -> anyhow::Result<()> {
    let api_key = ApiKey::from_env()?;

    /*
    FIX: configure CORS properly from Config
    */
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let protected = Router::new()
        .route("/execute", post(execute).with_state(timeout_ms))
        .route("/validate", post(validate))
        .route("/promote", post(promote))
        .layer(middleware::from_fn_with_state(api_key, api_key_auth));

    let app = Router::new()
        .route("/health", get(health))
        .merge(protected)
        .layer(cors)
        .layer(DefaultBodyLimit::max(1024 * 1024)) // 1MB
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|req: &Request<Body>| {
                    tracing::info_span!(
                        "http_request",
                        method = %req.method(),
                        path = %req.uri().path(),
                    )
                })
                .on_response(|res: &Response, latency: Duration, _span: &Span| {
                    tracing::info!(
                        status = res.status().as_u16(),
                        latency_ms = latency.as_millis(),
                        "request completed"
                    );
                }),
        );

    #[cfg(unix)]
    crate::process::stop_actions_on_exit()?;

    let socket: SocketAddr = addr.parse()?;
    let listener = TcpListener::bind(socket).await?;

    tracing::info!("hsemulate runtime listening on http://{}", socket);

    serve_http1(listener, app).await
}

/// Like `axum::serve`, which can't be limited to HTTP/1.1.
async fn serve_http1(listener: TcpListener, app: Router) -> anyhow::Result<()> {
    let service = TowerToHyperService::new(app);

    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                // Usually temporary, such as too many open files
                tracing::error!("accept error: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };

        let service = service.clone();
        tokio::spawn(async move {
            let result = Builder::new(TokioExecutor::new())
                .http1_only()
                .serve_connection(TokioIo::new(stream), service)
                .await;
            if let Err(e) = result {
                tracing::debug!("connection error: {e}");
            }
        });
    }
}

/* ---------------- request models ---------------- */

#[derive(Debug, Deserialize)]
struct ExecuteRequest {
    #[serde(default)]
    mode: ExecutionMode,
    config: InlineConfig,
}

#[derive(Debug, Serialize)]
struct ExecuteResponse {
    summary: crate::engine::summary::ExecutionSummary,
    events: Vec<ExecutionEvent>,
}

/* ---------------- endpoints ---------------- */

async fn health() -> &'static str {
    "ok"
}

#[debug_handler]
async fn promote(Json(req): Json<crate::types::PromoteRequest>) -> impl IntoResponse {
    // 1. Validate selector
    if req.selector.selector_type != "secret" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "Only selector.type = 'secret' is supported"
            })),
        )
            .into_response();
    }

    // 2. Validate token presence
    if req.hubspot_token.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": "hubspot_token must be provided"
            })),
        )
            .into_response();
    }

    // 3. Promote
    match promote_inline(
        &req.hubspot_token,
        &req.workflow_id,
        &req.selector,
        &req.source_code,
        req.runtime.as_deref(),
        req.force,
        req.dry_run,
    )
    .await
    {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "ok": false,
                "error": e.to_string()
            })),
        )
            .into_response(),
    }
}

#[debug_handler]
async fn execute(
    State(timeout_ms): State<u64>,
    Json(req): Json<ExecuteRequest>,
) -> impl IntoResponse {
    // 1. Synchronous validation
    if let Err(e) = validate_inline_config(&req.config) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": e.to_string(),
            })),
        )
            .into_response();
    }

    // 2. Async execution
    match run_inline_execution(req.config, req.mode, timeout_ms).await {
        Ok((summary, sink)) => (
            StatusCode::OK,
            Json(ExecuteResponse {
                summary,
                events: sink.into_events(),
            }),
        )
            .into_response(),

        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": e.to_string(),
            })),
        )
            .into_response(),
    }
}

#[debug_handler]
async fn validate(Json(cfg): Json<Config>) -> impl IntoResponse {
    let response: Response = match run_execution(cfg, ExecutionMode::Validate).await {
        Ok((summary, _sink)) => (StatusCode::OK, Json(summary)).into_response(),

        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "ok": false,
                "error": e.to_string(),
            })),
        )
            .into_response(),
    };

    response
}
