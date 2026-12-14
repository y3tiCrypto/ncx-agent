use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, redirect};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{NcxError, Result};
use crate::mcp::protocol::{
    JsonRpcNotification, JsonRpcRequest, JsonRpcResponse, MAX_MCP_FRAME_BYTES,
};
use crate::mcp::stdio::normalize_mcp_vault_key;
use crate::vault::{OsKeyringVault, SecretString, SecretVault};

const FORBIDDEN_MCP_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "proxy-authorization",
    "upgrade",
];

/// Native MCP Streamable HTTP / SSE JSON-RPC 2.0 transport.
pub struct HttpMcpTransport {
    http: Client,
    url: Url,
    extra_headers: BTreeMap<String, String>,
    bearer_secret: Option<SecretString>,
    session_id: AsyncMutex<Option<String>>,
    next_id: AtomicU64,
}

impl HttpMcpTransport {
    pub async fn connect(
        raw_url: &str,
        extra_headers: &BTreeMap<String, String>,
        auth_vault_key: Option<&str>,
        vault: &Arc<dyn SecretVault>,
    ) -> Result<Self> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| NcxError::Mcp(format!("invalid MCP HTTP URL: {e}")))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(NcxError::Security(format!(
                "unsupported MCP URL scheme '{}'",
                parsed.scheme()
            )));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(NcxError::Security(
                "credentials must not be embedded in MCP URLs; use OS Credential Vault".to_owned(),
            ));
        }

        let bearer_secret = if let Some(key_name) = auth_vault_key.filter(|s| !s.trim().is_empty())
        {
            let scoped = normalize_mcp_vault_key(key_name)?;
            OsKeyringVault::get_secret_async(Arc::clone(vault), scoped).await?
        } else {
            None
        };

        let http = Client::builder()
            .user_agent(format!("ncx-agent/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(120))
            .pool_max_idle_per_host(2)
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|e| NcxError::Mcp(format!("failed to create MCP HTTP client: {e}")))?;

        Ok(Self {
            http,
            url: parsed,
            extra_headers: extra_headers.clone(),
            bearer_secret,
            session_id: AsyncMutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    async fn build_headers(&self) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );

        for (k, v) in &self.extra_headers {
            if FORBIDDEN_MCP_HEADERS.contains(&k.trim().to_ascii_lowercase().as_str()) {
                return Err(NcxError::Security(format!(
                    "MCP HTTP header '{k}' is forbidden (request smuggling protection)"
                )));
            }
            let name = HeaderName::from_bytes(k.as_bytes())
                .map_err(|_| NcxError::Security(format!("invalid MCP header name '{k}'")))?;
            let val = HeaderValue::from_str(v)
                .map_err(|_| NcxError::Security(format!("invalid MCP header value for '{k}'")))?;
            headers.insert(name, val);
        }

        if let Some(secret) = &self.bearer_secret {
            let val =
                HeaderValue::from_str(&format!("Bearer {}", secret.expose_secret().trim()))
                    .map_err(|_| NcxError::Security("invalid MCP bearer token bytes".to_owned()))?;
            headers.insert(AUTHORIZATION, val);
        }

        if let Some(sid) = self.session_id.lock().await.as_deref()
            && let Ok(val) = HeaderValue::from_str(sid)
        {
            headers.insert(HeaderName::from_static("mcp-session-id"), val);
        }

        Ok(headers)
    }

    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest::new(id, method, params);
        let headers = self.build_headers().await?;

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = tokio::time::timeout(timeout, self.http.post(self.url.clone()).headers(headers).json(&req).send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => return Err(NcxError::Mcp(format!("MCP HTTP request failed: {e}"))),
                    Err(_) => return Err(NcxError::Timeout(timeout.as_secs())),
                }
            }
        };

        if resp.status().is_redirection() {
            return Err(NcxError::Security(
                "MCP HTTP server returned a redirect; blocked to protect credentials".to_owned(),
            ));
        }
        if !resp.status().is_success() {
            return Err(NcxError::Mcp(format!(
                "MCP HTTP endpoint returned status {}",
                resp.status().as_u16()
            )));
        }

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            *self.session_id.lock().await = Some(sid.to_owned());
        }

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let bytes = read_bounded_http_body(resp, MAX_MCP_FRAME_BYTES, cancel).await?;
        let rpc_resp = if content_type.contains("text/event-stream") {
            extract_jsonrpc_from_sse(&bytes, id)?
        } else {
            serde_json::from_slice::<JsonRpcResponse>(&bytes)
                .map_err(|e| NcxError::Mcp(format!("invalid MCP HTTP JSON-RPC reply: {e}")))?
        };

        if let Some(err) = rpc_resp.error {
            return Err(NcxError::Mcp(format!(
                "MCP JSON-RPC error {}: {}",
                err.code, err.message
            )));
        }
        Ok(rpc_resp.result.unwrap_or(Value::Null))
    }

    pub async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        let notif = JsonRpcNotification::new(method, params);
        let headers = self.build_headers().await?;
        let _ = self
            .http
            .post(self.url.clone())
            .headers(headers)
            .json(&notif)
            .send()
            .await
            .map_err(|e| NcxError::Mcp(format!("MCP HTTP notification failed: {e}")))?;
        Ok(())
    }
}

async fn read_bounded_http_body(
    resp: reqwest::Response,
    max_bytes: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(2048);
    let mut stream = resp.bytes_stream();
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = next else {
            break;
        };
        let bytes = chunk.map_err(|e| NcxError::Mcp(format!("MCP HTTP stream error: {e}")))?;
        if out.len().saturating_add(bytes.len()) > max_bytes {
            return Err(NcxError::Mcp(format!(
                "MCP HTTP payload exceeded {max_bytes} byte safety cap"
            )));
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

fn extract_jsonrpc_from_sse(bytes: &[u8], expected_id: u64) -> Result<JsonRpcResponse> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| NcxError::Mcp("MCP SSE response was invalid UTF-8".to_owned()))?;
    let mut last_valid: Option<JsonRpcResponse> = None;
    for line in text.lines() {
        if let Some(payload) = line.trim().strip_prefix("data:") {
            let data = payload.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(resp) = serde_json::from_str::<JsonRpcResponse>(data) {
                if resp.id.as_ref().and_then(Value::as_u64) == Some(expected_id) {
                    return Ok(resp);
                }
                last_valid = Some(resp);
            }
        }
    }
    last_valid.ok_or_else(|| NcxError::Mcp("MCP SSE stream contained no JSON-RPC reply".to_owned()))
}
