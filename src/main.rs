mod upstream;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{Query, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, PRAGMA, REFERRER_POLICY};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::upstream::{is_valid_app, UpstreamClient, UpstreamError, APP_NAME};

const INDEX_HTML: &str = include_str!("../templates/index.html");
const APP_JS: &str = include_str!("../static/app.js");
const STYLES_CSS: &str = include_str!("../static/styles.css");

const STATIC_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const NO_STORE_CACHE_CONTROL: &str = "no-store, private, max-age=0";

#[derive(Clone)]
pub struct AppState {
    pub upstream: Arc<UpstreamClient>,
}

#[derive(Deserialize)]
struct TokenRequest {
    #[serde(default = "default_app")]
    app: String,
}

#[derive(Deserialize)]
struct ResultRequest {
    uid: String,
    #[serde(default = "default_app")]
    app: String,
}

fn default_app() -> String {
    "android".to_string()
}

fn json_error(status: StatusCode, detail: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": detail.into() }))).into_response()
}

fn upstream_err_response(err: UpstreamError) -> Response {
    json_error(err.status, err.detail)
}

async fn health() -> Json<serde_json::Value> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Json(json!({
        "ok": true,
        "name": APP_NAME,
        "time": now,
    }))
}

async fn qrcode_token(State(state): State<AppState>, body: Bytes) -> Response {
    let app = if body.iter().all(|b| b.is_ascii_whitespace()) {
        default_app()
    } else {
        match serde_json::from_slice::<TokenRequest>(&body) {
            Ok(req) => req.app,
            Err(_) => return json_error(StatusCode::BAD_REQUEST, "Invalid JSON body"),
        }
    };

    if !is_valid_app(&app) {
        return json_error(StatusCode::BAD_REQUEST, "Unsupported app type");
    }

    match state.upstream.fetch_qrcode_token(&app).await {
        Ok(data) => (StatusCode::OK, Json(data)).into_response(),
        Err(err) => upstream_err_response(err),
    }
}

async fn qrcode_status(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let uid = params.get("uid").map(String::as_str).unwrap_or("");
    let time = params.get("time").map(String::as_str).unwrap_or("");
    let sign = params.get("sign").map(String::as_str).unwrap_or("");

    if uid.trim().is_empty() || time.trim().is_empty() || sign.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Missing required query parameters");
    }

    match state.upstream.fetch_qrcode_status(uid, time, sign).await {
        Ok(data) => (StatusCode::OK, Json(data)).into_response(),
        Err(err) => upstream_err_response(err),
    }
}

async fn qrcode_result(
    State(state): State<AppState>,
    body: Bytes,
) -> Response {
    let payload = match serde_json::from_slice::<ResultRequest>(&body) {
        Ok(req) => req,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Invalid JSON body"),
    };

    if payload.uid.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "Missing uid");
    }
    if !is_valid_app(&payload.app) {
        return json_error(StatusCode::BAD_REQUEST, "Unsupported app type");
    }

    match state
        .upstream
        .fetch_qrcode_result(&payload.app, &payload.uid)
        .await
    {
        Ok(data) => (StatusCode::OK, Json(data)).into_response(),
        Err(err) => upstream_err_response(err),
    }
}

async fn static_styles() -> Response {
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "text/css; charset=utf-8"),
            (CACHE_CONTROL, STATIC_CACHE_CONTROL),
        ],
        STYLES_CSS,
    )
        .into_response()
}

async fn static_app_js() -> Response {
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (CACHE_CONTROL, STATIC_CACHE_CONTROL),
        ],
        APP_JS,
    )
        .into_response()
}

async fn favicon() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn fallback_handler(req: Request) -> Response {
    let path = req.uri().path();
    if path == "/api" || path.starts_with("/api/") {
        return json_error(StatusCode::NOT_FOUND, "Not Found");
    }
    if path == "/static" || path.starts_with("/static/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if *req.method() == Method::GET || *req.method() == Method::HEAD {
        return (
            StatusCode::OK,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            INDEX_HTML,
        )
            .into_response();
    }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

async fn security_headers(req: Request, next: Next) -> Response {
    let is_static = req.uri().path().starts_with("/static/");
    let mut response = next.run(req).await;
    let headers = response.headers_mut();

    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );

    if !is_static {
        headers.insert(
            CACHE_CONTROL,
            HeaderValue::from_static(NO_STORE_CACHE_CONTROL),
        );
        headers.insert(PRAGMA, HeaderValue::from_static("no-cache"));
    }

    response
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/qrcode/token", post(qrcode_token))
        .route("/api/qrcode/status", get(qrcode_status))
        .route("/api/qrcode/result", post(qrcode_result))
        .route("/static/styles.css", get(static_styles).head(static_styles))
        .route("/static/app.js", get(static_app_js).head(static_app_js))
        .route("/favicon.ico", get(favicon).head(favicon))
        .fallback(fallback_handler)
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

fn read_env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(default)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c().await.ok();
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8080);
    let upstream_timeout_secs = read_env_f64("UPSTREAM_TIMEOUT", 12.0);
    let status_timeout_secs = read_env_f64("STATUS_TIMEOUT", upstream_timeout_secs.max(35.0));

    let upstream = UpstreamClient::new(
        Duration::from_secs_f64(upstream_timeout_secs),
        Duration::from_secs_f64(status_timeout_secs),
    )
    .expect("failed to build upstream HTTP client");

    let app = build_router(AppState {
        upstream: Arc::new(upstream),
    });

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind TCP listener");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server error");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use axum::http::HeaderMap;
    use tokio::net::TcpListener;

    async fn spawn_server(router: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn full_api_and_static_routes() {
        let token_hits_400 = Arc::new(AtomicUsize::new(0));
        let token_hits_500 = Arc::new(AtomicUsize::new(0));
        let result_hits_500 = Arc::new(AtomicUsize::new(0));

        let mock_router = {
            let token_hits_400 = token_hits_400.clone();
            let token_hits_500 = token_hits_500.clone();
            let result_hits_500 = result_hits_500.clone();

            Router::new()
                .route(
                    "/api/1.0/android/1.0/token/",
                    get(|| async {
                        (
                            StatusCode::OK,
                            [(CONTENT_TYPE, "text/html; charset=UTF-8")],
                            r#"{"state":1,"data":{"uid":"u1","time":1,"sign":"s1","qrcode":"https://115.com/scan/dg-u1"}}"#,
                        )
                    }),
                )
                .route(
                    "/api/1.0/tv/1.0/token/",
                    get(|| async {
                        Json(json!({
                            "state": 1,
                            "data": { "uid": "tv1", "time": 2, "sign": "s2" }
                        }))
                    }),
                )
                .route(
                    "/api/1.0/ios/1.0/token/",
                    get(|| async {
                        Json(json!({ "state": 0, "data": [] }))
                    }),
                )
                .route(
                    "/api/1.0/web/1.0/token/",
                    get(move || {
                        let hits = token_hits_400.clone();
                        async move {
                            hits.fetch_add(1, Ordering::SeqCst);
                            StatusCode::BAD_REQUEST
                        }
                    }),
                )
                .route(
                    "/api/1.0/115ipad/1.0/token/",
                    get(move || {
                        let hits = token_hits_500.clone();
                        async move {
                            let n = hits.fetch_add(1, Ordering::SeqCst);
                            if n == 0 {
                                (StatusCode::INTERNAL_SERVER_ERROR, "").into_response()
                            } else {
                                (
                                    StatusCode::OK,
                                    Json(json!({
                                        "state": 1,
                                        "data": { "uid": "ipad1", "time": 3, "sign": "s3" }
                                    })),
                                )
                                    .into_response()
                            }
                        }
                    }),
                )
                .route(
                    "/get/status/",
                    get(|| async {
                        Json(json!({ "state": 1, "data": { "status": 1 } }))
                    }),
                )
                .route(
                    "/app/1.0/android/1.0/login/qrcode/",
                    post(|| async {
                        Json(json!({
                            "state": 1,
                            "data": { "cookie": { "UID": "1", "CID": "2" } }
                        }))
                    }),
                )
                .route(
                    "/app/1.0/tv/1.0/login/qrcode/",
                    post(|| async {
                        let mut headers = HeaderMap::new();
                        headers.append(
                            axum::http::header::SET_COOKIE,
                            HeaderValue::from_static("acw_tc=waf; Path=/"),
                        );
                        headers.append(
                            axum::http::header::SET_COOKIE,
                            HeaderValue::from_static("USERSESSIONID=sess999; Path=/; HttpOnly"),
                        );
                        (
                            StatusCode::OK,
                            headers,
                            Json(json!({ "state": 1, "data": null })),
                        )
                    }),
                )
                .route(
                    "/app/1.0/ios/1.0/login/qrcode/",
                    post(|| async {
                        let mut headers = HeaderMap::new();
                        headers.append(
                            axum::http::header::SET_COOKIE,
                            HeaderValue::from_static("USERSESSIONID=ignored; Path=/"),
                        );
                        (
                            StatusCode::OK,
                            headers,
                            Json(json!({ "state": 0, "data": [] })),
                        )
                    }),
                )
                .route(
                    "/app/1.0/web/1.0/login/qrcode/",
                    post(move || {
                        let hits = result_hits_500.clone();
                        async move {
                            hits.fetch_add(1, Ordering::SeqCst);
                            StatusCode::INTERNAL_SERVER_ERROR
                        }
                    }),
                )
        };

        let mock_base = spawn_server(mock_router).await;
        let upstream = UpstreamClient::with_bases(
            mock_base.clone(),
            mock_base,
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .unwrap();
        let app_base = spawn_server(build_router(AppState {
            upstream: Arc::new(upstream),
        }))
        .await;

        let client = reqwest::Client::new();

        // /api/health
        let resp = client.get(format!("{app_base}/api/health")).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some(NO_STORE_CACHE_CONTROL)
        );
        let health: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(health["ok"], true);

        // /api/qrcode/token empty body defaults to android (and parses text/html JSON)
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["data"]["uid"], "u1");
        assert!(body["data"]["qrcode_png"]
            .as_str()
            .unwrap()
            .starts_with("data:image/svg+xml;base64,"));

        // Invalid app -> 400
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .json(&json!({ "app": "invalid" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        // TV missing qrcode -> synthesized fallback URL + SVG
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .json(&json!({ "app": "tv" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["data"]["qrcode"], "https://115.com/scan/dg-tv1");
        assert!(body["data"]["qrcode_png"]
            .as_str()
            .unwrap()
            .starts_with("data:image/svg+xml;base64,"));

        // data: [] -> 502 (not 500)
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .json(&json!({ "app": "ios" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);

        // 4xx does NOT retry
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .json(&json!({ "app": "web" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(token_hits_400.load(Ordering::SeqCst), 1);

        // 5xx retries and succeeds on 2nd attempt
        let resp = client
            .post(format!("{app_base}/api/qrcode/token"))
            .json(&json!({ "app": "115ipad" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(token_hits_500.load(Ordering::SeqCst), 2);

        // /api/qrcode/status
        let resp = client
            .get(format!("{app_base}/api/qrcode/status?uid=u1&time=1&sign=s1"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let status_body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(status_body["data"]["status"], 1);

        // /api/qrcode/result JSON cookie
        let resp = client
            .post(format!("{app_base}/api/qrcode/result"))
            .json(&json!({ "uid": "u1", "app": "android" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let res_body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(res_body["data"]["cookie"]["UID"], "1");

        // /api/qrcode/result Set-Cookie fallback when data is null (filters acw_tc)
        let resp = client
            .post(format!("{app_base}/api/qrcode/result"))
            .json(&json!({ "uid": "tv1", "app": "tv" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let res_body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(res_body["data"]["cookie_header"], "USERSESSIONID=sess999");

        // /api/qrcode/result state: 0 does NOT attach Set-Cookie fallback
        let resp = client
            .post(format!("{app_base}/api/qrcode/result"))
            .json(&json!({ "uid": "i1", "app": "ios" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let res_body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(res_body["state"], 0);
        assert!(res_body["data"].is_array());

        // /api/qrcode/result does NOT retry on 5xx
        let resp = client
            .post(format!("{app_base}/api/qrcode/result"))
            .json(&json!({ "uid": "w1", "app": "web" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(result_hits_500.load(Ordering::SeqCst), 1);

        // /static/* immutable caching
        let resp = client
            .get(format!("{app_base}/static/app.js"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some(STATIC_CACHE_CONTROL)
        );

        // /api/unknown -> 404 JSON
        let resp = client
            .get(format!("{app_base}/api/unknown"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let err_body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(err_body["detail"], "Not Found");

        // / GET & HEAD -> HTML with no-store & GitHub link
        let resp = client.get(format!("{app_base}/")).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some(NO_STORE_CACHE_CONTROL)
        );
        let html = resp.text().await.unwrap();
        assert!(html.contains("https://github.com/OrionG-hub/115-cookie-scanner"));

        let resp = client.head(format!("{app_base}/")).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // /favicon.ico -> 204
        let resp = client
            .get(format!("{app_base}/favicon.ico"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    }
}
