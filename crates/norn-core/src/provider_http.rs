//! HTTP checks for providers: minimal connection/key test and custom balance
//! query. API keys are redacted from all returned error messages.

use std::time::{Duration, Instant};

use norn_protocol::providers::{ApiStyle, AuthStyle, BalanceQuery, ProviderBalanceResult, ProviderTestResult};
use serde_json::{Value, json};

use crate::secrets::redact;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

fn build_client(url: &str) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("norn/", env!("CARGO_PKG_VERSION")));
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| e.to_string())
}

fn is_loopback_url(url: &str) -> bool {
    let after_scheme = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or("");
    let host = after_scheme
        .split('@')
        .next_back()
        .unwrap_or(after_scheme)
        .split(':')
        .next()
        .unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

fn normalize_base(base_url: &str, default_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        default_url.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn join_v1(base: &str, suffix: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/{suffix}")
    } else {
        format!("{base}/v1/{suffix}")
    }
}

/// Sends a minimal request to validate connectivity, credentials, and model.
pub async fn test_provider(
    api_style: ApiStyle,
    auth_style: AuthStyle,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
) -> ProviderTestResult {
    let model = model.trim().to_owned();
    let started = Instant::now();
    let (url, body) = match api_style {
        ApiStyle::Anthropic => {
            let base = normalize_base(base_url, "https://api.anthropic.com");
            (
                join_v1(&base, "messages"),
                json!({
                    "model": model,
                    "max_tokens": 1,
                    "messages": [{"role": "user", "content": "hi"}]
                }),
            )
        }
        ApiStyle::OpenaiChat => {
            let base = normalize_base(base_url, "https://api.openai.com/v1");
            (
                join_v1(&base, "chat/completions"),
                json!({
                    "model": model,
                    "max_tokens": 1,
                    "messages": [{"role": "user", "content": "hi"}]
                }),
            )
        }
        ApiStyle::OpenaiResponses => {
            let base = normalize_base(base_url, "https://api.openai.com/v1");
            (
                join_v1(&base, "responses"),
                json!({
                    "model": model,
                    "input": "hi",
                    "max_output_tokens": 16
                }),
            )
        }
        ApiStyle::Gemini => {
            let base = normalize_base(base_url, "https://generativelanguage.googleapis.com");
            let base = base.trim_end_matches('/');
            (
                format!("{base}/v1beta/models/{model}:generateContent"),
                json!({
                    "contents": [{"parts": [{"text": "hi"}]}],
                    "generationConfig": {"maxOutputTokens": 1}
                }),
            )
        }
    };

    let client = match build_client(&url) {
        Ok(c) => c,
        Err(e) => {
            return ProviderTestResult {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                http_status: None,
                model,
                message: redact(&e, api_key),
            };
        }
    };

    let mut req = client.post(&url).json(&body);
    if api_style == ApiStyle::Anthropic {
        req = req.header("anthropic-version", "2023-06-01");
    }
    if let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        req = match auth_style {
            AuthStyle::AnthropicApiKey => req.header("x-api-key", key),
            AuthStyle::AnthropicAuthToken | AuthStyle::Bearer | AuthStyle::OfficialOauth => req.bearer_auth(key),
            AuthStyle::GeminiApiKey => req.header("x-goog-api-key", key),
        };
    }

    match req.send().await {
        Ok(resp) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if status.is_success() {
                ProviderTestResult {
                    ok: true,
                    latency_ms,
                    http_status: Some(status.as_u16()),
                    model,
                    message: format!("OK ({latency_ms} ms)"),
                }
            } else {
                let detail = extract_error_message(&text)
                    .unwrap_or_else(|| status.canonical_reason().unwrap_or("request failed").to_owned());
                ProviderTestResult {
                    ok: false,
                    latency_ms,
                    http_status: Some(status.as_u16()),
                    model,
                    message: redact(&format!("HTTP {}: {detail}", status.as_u16()), api_key),
                }
            }
        }
        Err(e) => ProviderTestResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            http_status: None,
            model,
            message: redact(&e.to_string(), api_key),
        },
    }
}

/// Runs a user-configured balance/quota endpoint and extracts the numeric value
/// at `query.json_path`.
pub async fn query_balance(query: &BalanceQuery, api_key: Option<&str>) -> ProviderBalanceResult {
    let checked_at_ms = crate::now_ms();
    let fail = |msg: String| ProviderBalanceResult {
        ok: false,
        raw_value: None,
        formatted: None,
        unit: query.unit.clone(),
        message: redact(&msg, api_key),
        checked_at_ms,
    };

    let key = api_key.map(str::trim).filter(|s| !s.is_empty());
    let has_placeholder = query.url.contains("{{apiKey}}");
    let url = if has_placeholder {
        match key {
            Some(k) => query.url.replace("{{apiKey}}", k),
            None => return fail("balance query URL uses {{apiKey}}, but this provider has no API key".into()),
        }
    } else {
        query.url.trim().to_owned()
    };

    let client = match build_client(&url) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let method = query.method.as_deref().unwrap_or("GET").to_ascii_uppercase();
    let mut req = match method.as_str() {
        "POST" => client.post(&url),
        _ => client.get(&url),
    };
    if !has_placeholder && let Some(k) = key {
        if let Some(h) = query.auth_header.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(h, k);
        } else {
            req = req.bearer_auth(k);
        }
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return fail(e.to_string()),
    };
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let detail = extract_error_message(&text)
            .unwrap_or_else(|| status.canonical_reason().unwrap_or("request failed").to_owned());
        return fail(format!("HTTP {}: {detail}", status.as_u16()));
    }
    let json: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return fail(format!("response is not JSON: {e}")),
    };
    let Some(val) = extract_json_path(&json, &query.json_path) else {
        return fail(format!("path `{}` not found in response", query.json_path));
    };
    let raw = match val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let Some(raw_num) = raw else {
        return fail(format!("value at `{}` is not numeric", query.json_path));
    };
    let divisor = query.divisor.filter(|d| *d != 0.0).unwrap_or(1.0);
    let scaled = raw_num / divisor;
    let unit = query.unit.clone();
    let formatted = match unit.as_deref() {
        Some("USD") | Some("$") => format!("${scaled:.2}"),
        Some("CNY") | Some("¥") => format!("¥{scaled:.2}"),
        Some(u) if !u.is_empty() => format!("{scaled:.2} {u}"),
        _ => format!("{scaled:.2}"),
    };
    ProviderBalanceResult {
        ok: true,
        raw_value: Some(scaled),
        formatted: Some(formatted.clone()),
        unit,
        message: formatted,
        checked_at_ms,
    }
}

pub fn extract_json_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path.trim().trim_start_matches("$.").split('.') {
        if seg.is_empty() {
            continue;
        }
        if let Ok(idx) = seg.parse::<usize>()
            && let Some(arr) = cur.as_array()
        {
            cur = arr.get(idx)?;
            continue;
        }
        cur = cur.get(seg)?;
    }
    Some(cur)
}

fn extract_error_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let msg = v
        .get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .or_else(|| v.get("message"))
        .and_then(Value::as_str)?;
    let trimmed = msg.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(200).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve_once(status: &str, body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_owned();
        let body = body.to_owned();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn test_provider_ok_and_error() {
        let url = serve_once("200 OK", r#"{"id":"msg_1","content":[]}"#).await;
        let ok = test_provider(
            ApiStyle::Anthropic,
            AuthStyle::AnthropicAuthToken,
            &url,
            Some("tok-secret-123"),
            "claude-sonnet-4-5",
        )
        .await;
        assert!(ok.ok, "{ok:?}");
        assert_eq!(ok.http_status, Some(200));

        let url2 = serve_once(
            "401 Unauthorized",
            r#"{"error":{"message":"invalid key tok-secret-123"}}"#,
        )
        .await;
        let err = test_provider(
            ApiStyle::OpenaiResponses,
            AuthStyle::Bearer,
            &url2,
            Some("tok-secret-123"),
            "gpt-5.3-codex",
        )
        .await;
        assert!(!err.ok);
        assert_eq!(err.http_status, Some(401));
        assert!(!err.message.contains("tok-secret-123"), "secret must be redacted");
        assert!(err.message.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn balance_query_extracts_nested_value() {
        let base = serve_once("200 OK", r#"{"data":{"total_available":5000000}}"#).await;
        let q = BalanceQuery {
            url: format!("{base}/v1/balance"),
            method: Some("GET".into()),
            json_path: "data.total_available".into(),
            unit: Some("USD".into()),
            divisor: Some(500_000.0),
            auth_header: None,
        };
        let res = query_balance(&q, Some("sk-balance-test")).await;
        assert!(res.ok, "{res:?}");
        assert_eq!(res.formatted.as_deref(), Some("$10.00"));
    }
}
