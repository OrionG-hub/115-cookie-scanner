use std::time::Duration;

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use qrcode::render::svg;
use qrcode::QrCode;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ORIGIN, REFERER, SET_COOKIE, USER_AGENT};
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};

pub const APP_NAME: &str = "115 Cookie Scanner";
pub const QRCODE_BASE: &str = "https://qrcodeapi.115.com";
pub const PASSPORT_BASE: &str = "https://passportapi.115.com";

pub const APP_TYPES: &[&str] = &[
    "web",
    "android",
    "115android",
    "ios",
    "115ipad",
    "tv",
    "alipaymini",
    "wechatmini",
    "qandroid",
    "115ios",
];

const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

pub fn is_valid_app(app: &str) -> bool {
    APP_TYPES.contains(&app)
}

#[derive(Debug, Clone)]
pub struct UpstreamError {
    pub status: StatusCode,
    pub detail: String,
}

impl UpstreamError {
    pub fn bad_gateway(detail: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            detail: detail.into(),
        }
    }
}

pub struct UpstreamClient {
    client: Client,
    qrcode_base: String,
    passport_base: String,
    default_timeout: Duration,
    status_timeout: Duration,
}

impl UpstreamClient {
    pub fn new(default_timeout: Duration, status_timeout: Duration) -> Result<Self, reqwest::Error> {
        Self::with_bases(
            QRCODE_BASE.to_string(),
            PASSPORT_BASE.to_string(),
            default_timeout,
            status_timeout,
        )
    }

    pub fn with_bases(
        qrcode_base: String,
        passport_base: String,
        default_timeout: Duration,
        status_timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::limited(5))
            .default_headers(headers)
            .build()?;

        Ok(Self {
            client,
            qrcode_base: qrcode_base.trim_end_matches('/').to_string(),
            passport_base: passport_base.trim_end_matches('/').to_string(),
            default_timeout,
            status_timeout,
        })
    }

    async fn send_with_retry<F>(
        &self,
        retries: usize,
        mut build_request: F,
    ) -> Result<Response, UpstreamError>
    where
        F: FnMut(&Client) -> reqwest::RequestBuilder,
    {
        let mut last_detail = "request".to_string();

        for attempt in 0..=retries {
            let result = build_request(&self.client).send().await;
            match result {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        return Ok(resp);
                    }
                    last_detail = format!("HTTP {}", status.as_u16());
                    let should_retry =
                        status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
                    if !should_retry || attempt >= retries {
                        return Err(UpstreamError::bad_gateway(format!(
                            "115 上游请求失败：{last_detail}"
                        )));
                    }
                }
                Err(err) => {
                    let kind = classify_reqwest_error(&err);
                    last_detail = kind.to_string();
                    let should_retry = err.is_timeout() || err.is_connect() || err.is_request();
                    if !should_retry || attempt >= retries {
                        return Err(UpstreamError::bad_gateway(format!(
                            "115 上游请求失败：{last_detail}"
                        )));
                    }
                }
            }

            let backoff = Duration::from_millis(350 * (attempt as u64 + 1));
            tokio::time::sleep(backoff).await;
        }

        Err(UpstreamError::bad_gateway(format!(
            "115 上游请求失败：{last_detail}"
        )))
    }

    pub async fn fetch_qrcode_token(&self, app: &str) -> Result<Value, UpstreamError> {
        let url = format!("{}/api/1.0/{app}/1.0/token/", self.qrcode_base);
        let timeout = self.default_timeout;
        let resp = self
            .send_with_retry(2, |client| client.request(Method::GET, &url).timeout(timeout))
            .await?;

        let mut data = parse_json_body(resp).await?;
        let Some(root_obj) = data.as_object_mut() else {
            return Err(UpstreamError::bad_gateway("115 返回的二维码 token 格式异常"));
        };
        let Some(inner) = root_obj.get_mut("data").and_then(Value::as_object_mut) else {
            return Err(UpstreamError::bad_gateway("115 返回的二维码 token 缺少 uid"));
        };

        let uid = inner
            .get("uid")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .ok_or_else(|| UpstreamError::bad_gateway("115 返回的二维码 token 缺少 uid"))?;

        let qr_text = match inner
            .get("qrcode")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            Some(existing) => existing.to_string(),
            None => {
                let fallback = format!("https://115.com/scan/dg-{uid}");
                inner.insert("qrcode".to_string(), Value::String(fallback.clone()));
                fallback
            }
        };

        let svg_data_url = render_qr_svg_data_url(&qr_text)?;
        inner.insert("qrcode_png".to_string(), Value::String(svg_data_url));

        Ok(data)
    }

    pub async fn fetch_qrcode_status(
        &self,
        uid: &str,
        time: &str,
        sign: &str,
    ) -> Result<Value, UpstreamError> {
        let url = format!("{}/get/status/", self.qrcode_base);
        let timeout = self.status_timeout;
        let resp = self
            .send_with_retry(0, |client| {
                client
                    .request(Method::GET, &url)
                    .query(&[("uid", uid), ("time", time), ("sign", sign)])
                    .header(REFERER, "https://115.com/")
                    .timeout(timeout)
            })
            .await?;

        parse_json_body(resp).await
    }

    pub async fn fetch_qrcode_result(&self, app: &str, uid: &str) -> Result<Value, UpstreamError> {
        let url = format!("{}/app/1.0/{app}/1.0/login/qrcode/", self.passport_base);
        let timeout = self.default_timeout;
        let resp = self
            .send_with_retry(0, |client| {
                client
                    .request(Method::POST, &url)
                    .header(ORIGIN, "https://115.com")
                    .header(REFERER, "https://115.com/")
                    .form(&[("app", app), ("account", uid)])
                    .timeout(timeout)
            })
            .await?;

        let cookie_header = extract_cookie_header(resp.headers());
        let mut data = parse_json_body(resp).await?;

        let Some(root_obj) = data.as_object_mut() else {
            return Err(UpstreamError::bad_gateway("115 返回了无法识别的登录结果"));
        };

        let login_failed = root_obj.get("state").and_then(Value::as_i64) == Some(0);
        let has_cookie = root_obj
            .get("data")
            .and_then(Value::as_object)
            .and_then(|d| d.get("cookie"))
            .is_some_and(is_non_empty_cookie);

        if !has_cookie && !login_failed {
            if let Some(header) = cookie_header {
                if let Some(inner) = root_obj.get_mut("data").and_then(Value::as_object_mut) {
                    inner.insert("cookie_header".to_string(), Value::String(header));
                } else {
                    root_obj.insert("data".to_string(), json!({ "cookie_header": header }));
                }
            }
        }

        Ok(data)
    }
}

fn classify_reqwest_error(err: &reqwest::Error) -> &'static str {
    if err.is_timeout() {
        "timeout"
    } else if err.is_connect() {
        "connect"
    } else if err.is_decode() {
        "decode"
    } else {
        "request"
    }
}

async fn parse_json_body(resp: Response) -> Result<Value, UpstreamError> {
    let bytes = resp
        .bytes()
        .await
        .map_err(|err| UpstreamError::bad_gateway(format!("115 上游请求失败：{}", classify_reqwest_error(&err))))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| UpstreamError::bad_gateway("115 上游返回了非 JSON 数据"))
}

fn is_non_empty_cookie(val: &Value) -> bool {
    match val {
        Value::String(s) => !s.trim().is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => false,
    }
}

pub fn render_qr_svg_data_url(content: &str) -> Result<String, UpstreamError> {
    let code = QrCode::new(content.as_bytes())
        .map_err(|_| UpstreamError::bad_gateway("二维码生成失败"))?;
    let svg = code
        .render::<svg::Color<'_>>()
        .min_dimensions(280, 280)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Ok(format!(
        "data:image/svg+xml;base64,{}",
        BASE64_STANDARD.encode(svg.as_bytes())
    ))
}

pub fn extract_cookie_header(headers: &HeaderMap) -> Option<String> {
    let mut pairs: Vec<(String, String)> = Vec::new();

    for value in headers.get_all(SET_COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        let first_part = raw.split(';').next().unwrap_or("");
        let Some((name, val)) = first_part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        if name.is_empty() || val.is_empty() || name.eq_ignore_ascii_case("acw_tc") {
            continue;
        }
        if let Some(existing) = pairs.iter_mut().find(|(k, _)| k == name) {
            existing.1 = val.to_string();
        } else {
            pairs.push((name.to_string(), val.to_string()));
        }
    }

    if pairs.is_empty() {
        None
    } else {
        Some(
            pairs
                .into_iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_cookie_header_filters_waf_and_deduplicates() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("acw_tc=waf123; Path=/; HttpOnly"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("UID=111; Path=/; Domain=.115.com"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("CID=abc; Path=/; Secure"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("UID=222; Path=/; Domain=.115.com"),
        );
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("EMPTY=; Path=/"),
        );

        let result = extract_cookie_header(&headers);
        assert_eq!(result.as_deref(), Some("UID=222; CID=abc"));
    }

    #[test]
    fn extract_cookie_header_returns_none_when_only_waf() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            HeaderValue::from_static("acw_tc=waf123; Path=/; HttpOnly"),
        );
        assert_eq!(extract_cookie_header(&headers), None);
    }

    #[test]
    fn render_qr_svg_data_url_produces_base64_svg() {
        let url = render_qr_svg_data_url("https://115.com/scan/dg-test123").unwrap();
        let encoded = url
            .strip_prefix("data:image/svg+xml;base64,")
            .expect("svg data url prefix");
        let decoded = BASE64_STANDARD.decode(encoded).expect("valid base64");
        let svg = String::from_utf8(decoded).expect("utf8 svg");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }
}
