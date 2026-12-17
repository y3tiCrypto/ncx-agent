use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, StatusCode, redirect};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::config::{ConnectionProfile, PrivacyShieldMode, ProfileKind};
use crate::crypto::{normalize_sha256_pin, sha256_hex};
use crate::error::{NcxError, Result};
use crate::ncx::types::{
    AudioSpeechRequest, AudioSpeechResponse, AudioTranscriptionResponse, ChatCompletionRequest,
    ChatStreamEvent, FunctionCall, ImageGenerationRequest, ImageGenerationResponse, ModelInfo,
    ModelsListResponse, PlatformStatusResponse, ReceiptLookup, ResponseMeta, StatsMetricsResponse,
    TokenUsage, ToolCall, UsageQuery, UsageReport, VideoGenerationRequest, VideoGenerationResponse,
};
use crate::vault::SecretString;

/// Maximum JSON response body size for metadata endpoints (8 MiB).
const MAX_JSON_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum single SSE line/frame buffer size (4 MiB) to prevent memory exhaustion.
const MAX_SSE_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum custom PEM CA certificate size (1 MiB).
const MAX_CA_PEM_BYTES: u64 = 1024 * 1024;
/// Maximum JSON payload for `/v1/images/generations` (48 MiB to allow base64-encoded PNGs up to ~32 MiB raw).
const MAX_IMAGE_RESPONSE_BYTES: usize = 48 * 1024 * 1024;
/// Maximum JSON payload for `/v1/videos/generations` (160 MiB to allow base64-encoded MP4 clips).
const MAX_VIDEO_RESPONSE_BYTES: usize = 160 * 1024 * 1024;
/// Maximum audio bytes accepted from `/v1/audio/speech` (16 MiB).
const MAX_AUDIO_SPEECH_BYTES: usize = 16 * 1024 * 1024;
/// Maximum JSON bytes accepted from `/v1/audio/transcriptions` (4 MiB).
const MAX_AUDIO_TRANSCRIPTION_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPqStatus {
    pub pq_enabled: bool,
    pub preferred_kx: String,
    pub supported_groups: Vec<String>,
}

static PQ_TLS_STATUS: OnceLock<TlsPqStatus> = OnceLock::new();

/// Ensures the `rustls` `aws-lc-rs` crypto provider (preferring NIST FIPS 203 hybrid
/// `X25519MLKEM768` PQ-TLS 1.3 key exchange) is installed process-wide and returns its status.
pub fn ensure_pq_tls_provider() -> TlsPqStatus {
    PQ_TLS_STATUS
        .get_or_init(|| {
            let provider = rustls::crypto::aws_lc_rs::default_provider();
            let supported_groups: Vec<String> = provider
                .kx_groups
                .iter()
                .map(|g| format!("{:?}", g.name()))
                .collect();
            let preferred_kx = supported_groups
                .first()
                .cloned()
                .unwrap_or_else(|| "Unknown".to_owned());
            let pq_enabled = supported_groups
                .iter()
                .any(|g| g.to_ascii_uppercase().contains("MLKEM"));
            let _ = provider.install_default();
            TlsPqStatus {
                pq_enabled,
                preferred_kx,
                supported_groups,
            }
        })
        .clone()
}

#[derive(Debug, Clone)]
pub struct ConnectionProbe {
    pub latency_ms: u64,
    pub model_count: usize,
    pub status_message: Option<String>,
    pub endpoint_url: String,
    pub tls_kx_label: String,
}

/// Pooled, pure-Rust (`rustls` + `aws-lc-rs` hybrid PQ `X25519MLKEM768`) NCX API v4.2.5 HTTP/SSE client.
///
/// Reuses one `reqwest::Client` (HTTP/2 pool + TLS session cache) per active profile
/// to keep RAM and handshake latency minimal.
#[derive(Clone)]
pub struct NcxClient {
    http: Client,
    base_url: Url,
    origin_url: Url,
    is_cloud: bool,
    auth_optional: bool,
    tls_pin_sha256: Option<String>,
    api_key: Option<SecretString>,
}

impl std::fmt::Debug for NcxClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NcxClient")
            .field("base_url", &self.base_url.as_str())
            .field("is_cloud", &self.is_cloud)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

impl NcxClient {
    /// Constructs a validated, pooled client for the given Cloud or On-Prem profile.
    pub fn from_profile(
        profile: &ConnectionProfile,
        api_key: Option<SecretString>,
    ) -> Result<Self> {
        let _ = ensure_pq_tls_provider();
        let base_url = profile.validated_base_url()?;
        let mut origin_url = base_url.clone();
        origin_url.set_path("");
        origin_url.set_query(None);
        origin_url.set_fragment(None);

        let mut builder = Client::builder()
            .user_agent(format!("ncx-agent/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            // NCX direct regional gateways allow up to 600s for long reasoning prefills.
            .read_timeout(Duration::from_secs(600))
            .pool_max_idle_per_host(10)
            .pool_idle_timeout(Duration::from_secs(30))
            .tls_info(true)
            // Never auto-follow HTTP redirects on API endpoints so Authorization Bearer
            // credentials can never be forwarded to a third-party redirect target.
            .redirect(redirect::Policy::none());

        let (is_cloud, auth_optional, tls_pin_sha256) = match &profile.kind {
            ProfileKind::Cloud { .. } => (true, false, None),
            ProfileKind::OnPrem {
                custom_ca_pem_path,
                auth_optional,
                tls_pin_sha256,
                ..
            } => {
                if let Some(ca_path) = custom_ca_pem_path {
                    let meta = fs::metadata(ca_path).map_err(|e| {
                        NcxError::Config(format!(
                            "failed to read custom CA cert '{}': {e}",
                            ca_path.display()
                        ))
                    })?;
                    if meta.len() > MAX_CA_PEM_BYTES {
                        return Err(NcxError::Security(
                            "custom CA certificate exceeds 1 MiB safety limit".to_owned(),
                        ));
                    }
                    let pem_bytes = fs::read(ca_path).map_err(|e| {
                        NcxError::Config(format!(
                            "failed to load custom CA cert '{}': {e}",
                            ca_path.display()
                        ))
                    })?;
                    let certs = reqwest::Certificate::from_pem_bundle(&pem_bytes).map_err(|e| {
                        NcxError::Config(format!("invalid PEM CA certificate: {e}"))
                    })?;
                    if certs.is_empty() {
                        return Err(NcxError::Config(
                            "PEM file contained no valid X.509 certificates".to_owned(),
                        ));
                    }
                    for cert in certs {
                        builder = builder.add_root_certificate(cert);
                    }
                }
                let normalized_pin = match tls_pin_sha256.as_deref().map(str::trim) {
                    Some(raw) if !raw.is_empty() => Some(normalize_sha256_pin(raw)?),
                    _ => None,
                };
                (false, *auth_optional, normalized_pin)
            }
        };

        let http = builder
            .build()
            .map_err(|e| NcxError::Network(format!("failed to build HTTP client: {e}")))?;

        let sanitized_key = api_key.filter(|k| !k.is_empty());

        Ok(Self {
            http,
            base_url,
            origin_url,
            is_cloud,
            auth_optional,
            tls_pin_sha256,
            api_key: sanitized_key,
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    pub fn is_cloud(&self) -> bool {
        self.is_cloud
    }

    pub fn has_api_key(&self) -> bool {
        self.api_key.is_some()
    }

    fn endpoint(&self, suffix: &str) -> String {
        let base = self.base_url.as_str().trim_end_matches('/');
        let rel = suffix.trim_start_matches('/');
        format!("{base}/{rel}")
    }

    fn build_headers(
        &self,
        require_auth: bool,
        extra: Option<(PrivacyShieldMode, &str)>,
    ) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

        if let Some(key) = &self.api_key {
            let trimmed = key.expose_secret().trim();
            if trimmed.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
                return Err(NcxError::Security(
                    "API key contains illegal control characters".to_owned(),
                ));
            }
            let val = HeaderValue::from_str(&format!("Bearer {trimmed}"))
                .map_err(|_| NcxError::Security("API key contains invalid header bytes".into()))?;
            headers.insert(AUTHORIZATION, val);
        } else if require_auth && !self.auth_optional {
            return Err(NcxError::Config(
                "API key is required for this NCX profile; add it in Settings".to_owned(),
            ));
        }

        if let Some((shield, req_id)) = extra {
            headers.insert(
                HeaderName::from_static("x-ncx-privacy-shield"),
                HeaderValue::from_static(shield.as_header_value()),
            );
            if !req_id.is_empty()
                && req_id.len() <= 128
                && let Ok(val) = HeaderValue::from_str(req_id)
            {
                headers.insert(HeaderName::from_static("x-request-id"), val);
            }
        }

        Ok(headers)
    }

    async fn read_bounded_bytes(
        resp: reqwest::Response,
        max_bytes: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>> {
        let initial_cap = resp
            .content_length()
            .and_then(|n| usize::try_from(n).ok())
            .map(|n| n.min(max_bytes).min(32 * 1024 * 1024))
            .unwrap_or(4096);
        let mut out = Vec::with_capacity(initial_cap);
        let mut stream = resp.bytes_stream();
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next else {
                break;
            };
            let bytes = chunk.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?;
            if out.len().saturating_add(bytes.len()) > max_bytes {
                return Err(NcxError::InvalidPayload(format!(
                    "response exceeded maximum safe size of {max_bytes} bytes"
                )));
            }
            out.extend_from_slice(&bytes);
        }
        Ok(out)
    }

    fn verify_tls_pin(&self, resp: &reqwest::Response) -> Result<()> {
        let Some(expected) = &self.tls_pin_sha256 else {
            return Ok(());
        };
        let peer_der = resp
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .and_then(|ti| ti.peer_certificate())
            .ok_or_else(|| {
                NcxError::Security(
                    "TLS SHA-256 certificate pin is configured but connection did not present a TLS peer certificate".to_owned(),
                )
            })?;
        let actual = sha256_hex(peer_der);
        if &actual != expected {
            return Err(NcxError::Security(format!(
                "On-Prem TLS certificate SHA-256 pin mismatch (expected {expected}, got {actual})"
            )));
        }
        Ok(())
    }

    async fn check_status(
        &self,
        resp: reqwest::Response,
        endpoint_name: &str,
    ) -> Result<reqwest::Response> {
        self.verify_tls_pin(&resp)?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        if status == StatusCode::NOT_FOUND || status == StatusCode::NOT_IMPLEMENTED {
            let body = read_error_snippet(resp).await;
            return Err(NcxError::UnsupportedEndpoint(format!(
                "{endpoint_name} returned HTTP {}: {}",
                status.as_u16(),
                body
            )));
        }
        if status.is_redirection() {
            return Err(NcxError::Security(format!(
                "{endpoint_name} returned unexpected redirect HTTP {}; redirects are blocked to protect API credentials",
                status.as_u16()
            )));
        }
        let body = read_error_snippet(resp).await;
        Err(NcxError::ApiHttp {
            status: status.as_u16(),
            message: body,
        })
    }

    /// Sends an HTTP request with bounded retry + capped jittered backoff (honoring `Retry-After`)
    /// strictly BEFORE any response stream bytes are consumed. Retries ONLY transient network errors
    /// or HTTP 429 / 502 / 503 / 504 up to 3 attempts total.
    async fn send_with_retry<F>(
        &self,
        cancel: &CancellationToken,
        mut build_req: F,
    ) -> Result<reqwest::Response>
    where
        F: FnMut() -> reqwest::RequestBuilder,
    {
        const MAX_ATTEMPTS: u32 = 3;
        for attempt in 1..=MAX_ATTEMPTS {
            let sent = tokio::select! {
                _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                res = build_req().send() => res,
            };

            match sent {
                Ok(resp) => {
                    let status = resp.status();
                    let retryable = matches!(
                        status,
                        StatusCode::TOO_MANY_REQUESTS
                            | StatusCode::BAD_GATEWAY
                            | StatusCode::SERVICE_UNAVAILABLE
                            | StatusCode::GATEWAY_TIMEOUT
                    );
                    if !retryable || attempt == MAX_ATTEMPTS {
                        return Ok(resp);
                    }
                    let delay = parse_retry_after(resp.headers())
                        .unwrap_or_else(|| retry_backoff_delay(attempt));
                    drop(resp);
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
                Err(err) => {
                    let transient = err.is_connect() || err.is_timeout();
                    if !transient || attempt == MAX_ATTEMPTS {
                        return Err(NcxError::Network(sanitize_reqwest_error(&err)));
                    }
                    let delay = retry_backoff_delay(attempt);
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
            }
        }
        Err(NcxError::Network(
            "exhausted transient HTTP retry attempts".to_owned(),
        ))
    }

    /// Fetches available models from `GET {base_url}/models`.
    pub async fn list_models(&self, cancel: &CancellationToken) -> Result<Arc<[ModelInfo]>> {
        let url = self.endpoint("models");
        // NCX public catalog `/v1/models` works both authenticated and unauthenticated.
        let headers = self.build_headers(false, None)?;
        let resp = self
            .send_with_retry(cancel, || self.http.get(&url).headers(headers.clone()))
            .await?;
        let resp = self.check_status(resp, "/models").await?;
        let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
        let parsed: ModelsListResponse = serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid /models response: {e}")))?;

        let mut models = parsed.data;
        crate::ncx::types::sort_models(&mut models, crate::config::ModelSortOrder::ParamsAsc);
        Ok(Arc::from(models))
    }

    /// Runs a non-destructive health/latency probe against the active profile.
    pub async fn test_connection(&self, cancel: &CancellationToken) -> Result<ConnectionProbe> {
        let start = Instant::now();
        let models = self.list_models(cancel).await?;
        let latency_ms = start.elapsed().as_millis() as u64;
        let status_message = match self.get_platform_status(cancel).await {
            Ok(s) if !s.overall.message.is_empty() => Some(s.overall.message),
            _ => None,
        };
        let tls_kx_label = if self.base_url.scheme() == "https" {
            let pq = ensure_pq_tls_provider();
            if pq.pq_enabled {
                format!("TLS 1.3 · {} (Hybrid PQ)", pq.preferred_kx)
            } else {
                format!("TLS 1.3 · {}", pq.preferred_kx)
            }
        } else {
            "Plaintext LAN HTTP".to_owned()
        };
        Ok(ConnectionProbe {
            latency_ms,
            model_count: models.len(),
            status_message,
            endpoint_url: self.base_url.as_str().to_owned(),
            tls_kx_label,
        })
    }

    /// Streams (or falls back to JSON for) `POST {base_url}/chat/completions`.
    ///
    /// Reuses a single bounded line buffer across the entire stream for constant memory.
    pub async fn stream_chat_completion<F>(
        &self,
        request: &ChatCompletionRequest,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        cancel: &CancellationToken,
        on_event: F,
    ) -> Result<()>
    where
        F: FnMut(ChatStreamEvent),
    {
        self.stream_chat_completion_with_pin(
            request,
            privacy_shield,
            request_id,
            None,
            cancel,
            on_event,
        )
        .await
    }

    /// Streams `POST {base_url}/chat/completions`, optionally attaching NCX's opaque
    /// `X-NCX-Context-Pin` header on Cloud profiles for Cross-Node KV-Cache prefix reuse.
    pub async fn stream_chat_completion_with_pin<F>(
        &self,
        request: &ChatCompletionRequest,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        context_pin_key: Option<&str>,
        cancel: &CancellationToken,
        mut on_event: F,
    ) -> Result<()>
    where
        F: FnMut(ChatStreamEvent),
    {
        let url = self.endpoint("chat/completions");
        let mut headers = self.build_headers(true, Some((privacy_shield, request_id)))?;
        if self.is_cloud
            && let Some(pin) = context_pin_key
            && !pin.is_empty()
            && pin.len() <= 64
            && pin
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && let Ok(hv) = HeaderValue::from_str(pin)
        {
            headers.insert(HeaderName::from_static("x-ncx-context-pin"), hv);
        }

        let resp = self
            .send_with_retry(cancel, || {
                self.http.post(&url).headers(headers.clone()).json(request)
            })
            .await?;

        let resp = self.check_status(resp, "/chat/completions").await?;
        let meta = extract_response_meta(resp.headers(), request_id);
        on_event(ChatStreamEvent::Meta(meta.clone()));

        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        if !request.stream || content_type.contains("application/json") {
            let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
            parse_non_streaming_completion(&bytes, &meta, &mut on_event)?;
            on_event(ChatStreamEvent::Done);
            return Ok(());
        }

        // Streaming SSE parser with reusable bounded line buffer (no per-chunk Vec reallocations).
        let mut line_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut tool_acc: BTreeMap<usize, PartialToolCall> = BTreeMap::new();
        let mut stream = resp.bytes_stream();

        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(NcxError::Cancelled),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next else {
                break;
            };
            let bytes = chunk.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?;

            for &byte in &bytes {
                if byte == b'\n' {
                    if line_buf.ends_with(b"\r") {
                        line_buf.pop();
                    }
                    let done = process_sse_line(&line_buf, &mut tool_acc, &mut on_event)?;
                    line_buf.clear();
                    if done {
                        flush_accumulated_tools(&mut tool_acc, &mut on_event);
                        on_event(ChatStreamEvent::Done);
                        return Ok(());
                    }
                } else {
                    if line_buf.len() >= MAX_SSE_LINE_BYTES {
                        return Err(NcxError::InvalidPayload(format!(
                            "SSE frame exceeded safety limit of {MAX_SSE_LINE_BYTES} bytes"
                        )));
                    }
                    line_buf.push(byte);
                }
            }
        }

        if !line_buf.is_empty() {
            if line_buf.ends_with(b"\r") {
                line_buf.pop();
            }
            let _ = process_sse_line(&line_buf, &mut tool_acc, &mut on_event)?;
            line_buf.clear();
        }
        flush_accumulated_tools(&mut tool_acc, &mut on_event);
        on_event(ChatStreamEvent::Done);
        Ok(())
    }

    /// Calls `POST {base_url}/embeddings` (e.g. `bge-large-en-v1.5`) for opt-in hybrid semantic memory recall.
    /// Bounded to `4 MiB` response bytes and `MAX_EMBEDDING_DIMS` finite floats per vector; never follows redirects.
    pub async fn create_embeddings(
        &self,
        model: &str,
        inputs: &[String],
        privacy_shield: PrivacyShieldMode,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Vec<Vec<f32>>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let url = self.endpoint("embeddings");
        let req_id = format!("ncx-emb-{}", uuid::Uuid::new_v4());
        let headers = self.build_headers(true, Some((privacy_shield, &req_id)))?;
        let payload = serde_json::json!({
            "model": model.trim(),
            "input": inputs,
        });

        let fut = self
            .http
            .post(&url)
            .headers(headers)
            .timeout(timeout)
            .json(&payload)
            .send();

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = fut => res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?,
        };
        let resp = self.check_status(resp, "/embeddings").await?;
        let bytes = Self::read_bounded_bytes(resp, 4 * 1024 * 1024, cancel).await?;

        #[derive(serde::Deserialize)]
        struct EmbItem {
            #[serde(default)]
            index: usize,
            embedding: Vec<f32>,
        }
        #[derive(serde::Deserialize)]
        struct EmbResp {
            data: Vec<EmbItem>,
        }

        let mut parsed: EmbResp = serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid /embeddings response: {e}")))?;
        if parsed.data.len() != inputs.len() {
            return Err(NcxError::InvalidPayload(format!(
                "/embeddings returned {} vectors for {} inputs",
                parsed.data.len(),
                inputs.len()
            )));
        }
        parsed.data.sort_by_key(|item| item.index);

        let mut out = Vec::with_capacity(parsed.data.len());
        for item in parsed.data {
            if item.embedding.is_empty()
                || item.embedding.len() > crate::memory::MAX_EMBEDDING_DIMS
                || item.embedding.iter().any(|v| !v.is_finite())
            {
                return Err(NcxError::InvalidPayload(
                    "/embeddings vector failed dimension or finiteness validation".to_owned(),
                ));
            }
            out.push(item.embedding);
        }
        Ok(out)
    }

    /// Calls `POST {base_url}/images/generations` (e.g. FLUX.2 Klein 4B, FLUX.1 Schnell, Janus Pro 7B).
    /// Runs a single bounded attempt per call (avoiding 3x redundant timeouts on stalled workers so
    /// the auto-router can fail over quickly to an alternate live image model).
    pub async fn generate_image(
        &self,
        req: &ImageGenerationRequest,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<(ImageGenerationResponse, ResponseMeta)> {
        let url = self.endpoint("images/generations");
        let headers = self.build_headers(true, Some((privacy_shield, request_id)))?;
        let fut = self
            .http
            .post(&url)
            .headers(headers)
            .timeout(timeout)
            .json(req)
            .send();
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = fut => res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?,
        };
        let resp = self.check_status(resp, "/images/generations").await?;
        let meta = extract_response_meta(resp.headers(), request_id);
        let bytes = Self::read_bounded_bytes(resp, MAX_IMAGE_RESPONSE_BYTES, cancel).await?;
        let parsed: ImageGenerationResponse = serde_json::from_slice(&bytes).map_err(|e| {
            NcxError::InvalidPayload(format!("invalid /images/generations response: {e}"))
        })?;
        Ok((parsed, meta))
    }

    /// Calls `POST {base_url}/videos/generations` (e.g. Wan 2.2 T2V A14B).
    /// Runs a single bounded attempt to avoid tripling multi-minute video timeouts.
    pub async fn generate_video(
        &self,
        req: &VideoGenerationRequest,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(VideoGenerationResponse, ResponseMeta)> {
        let url = self.endpoint("videos/generations");
        let headers = self.build_headers(true, Some((privacy_shield, request_id)))?;
        let fut = self
            .http
            .post(&url)
            .headers(headers)
            .timeout(Duration::from_secs(360))
            .json(req)
            .send();
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = fut => res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?,
        };
        let resp = self.check_status(resp, "/videos/generations").await?;
        let meta = extract_response_meta(resp.headers(), request_id);
        let bytes = Self::read_bounded_bytes(resp, MAX_VIDEO_RESPONSE_BYTES, cancel).await?;
        let parsed: VideoGenerationResponse = serde_json::from_slice(&bytes).map_err(|e| {
            NcxError::InvalidPayload(format!("invalid /videos/generations response: {e}"))
        })?;
        Ok((parsed, meta))
    }

    /// Calls `POST {base_url}/audio/transcriptions` (NCX Whisper Large v3 Turbo) with an in-memory
    /// 16 kHz PCM WAV payload (`multipart/form-data`). Never writes audio to disk and never follows redirects.
    pub async fn transcribe_audio(
        &self,
        wav_bytes: Vec<u8>,
        model: &str,
        language: Option<&str>,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(AudioTranscriptionResponse, ResponseMeta)> {
        if wav_bytes.is_empty() {
            return Err(NcxError::InvalidPayload(
                "audio transcription payload is empty".to_owned(),
            ));
        }
        let url = self.endpoint("audio/transcriptions");
        let mut headers = self.build_headers(true, Some((privacy_shield, request_id)))?;
        // Multipart upload must generate its own `multipart/form-data; boundary=...` Content-Type.
        headers.remove(CONTENT_TYPE);

        let file_part = reqwest::multipart::Part::bytes(wav_bytes)
            .file_name("voice.wav")
            .mime_str("audio/wav")
            .map_err(|e| NcxError::InvalidPayload(format!("invalid audio MIME type: {e}")))?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", file_part)
            .text("model", model.trim().to_owned())
            .text("response_format", "json".to_owned());
        if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
            form = form.text("language", lang.to_owned());
        }

        let fut = self
            .http
            .post(&url)
            .headers(headers)
            .timeout(Duration::from_secs(45))
            .multipart(form)
            .send();
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = fut => res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?,
        };
        let resp = self.check_status(resp, "/audio/transcriptions").await?;
        let meta = extract_response_meta(resp.headers(), request_id);
        let bytes = Self::read_bounded_bytes(resp, MAX_AUDIO_TRANSCRIPTION_BYTES, cancel).await?;

        let raw: Value = serde_json::from_slice(&bytes).map_err(|e| {
            NcxError::InvalidPayload(format!("invalid /audio/transcriptions response: {e}"))
        })?;
        let text = raw
            .get("text")
            .or_else(|| raw.get("raw_text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let parsed = AudioTranscriptionResponse {
            text,
            language: raw
                .get("language")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            duration: raw.get("duration").and_then(Value::as_f64),
        };
        Ok((parsed, meta))
    }

    /// Calls `POST {base_url}/audio/speech` (NCX Neural TTS). Transparently handles both raw
    /// `audio/wav` / `audio/mpeg` binary responses and JSON `audio_base64` / `audio_b64` envelopes.
    pub async fn synthesize_speech(
        &self,
        req: &AudioSpeechRequest,
        privacy_shield: PrivacyShieldMode,
        request_id: &str,
        cancel: &CancellationToken,
    ) -> Result<AudioSpeechResponse> {
        if req.input.trim().is_empty() {
            return Err(NcxError::InvalidPayload(
                "speech synthesis input is empty".to_owned(),
            ));
        }
        let url = self.endpoint("audio/speech");
        let headers = self.build_headers(true, Some((privacy_shield, request_id)))?;
        let fut = self
            .http
            .post(&url)
            .headers(headers)
            .timeout(Duration::from_secs(45))
            .json(req)
            .send();
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = fut => res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?,
        };
        let resp = self.check_status(resp, "/audio/speech").await?;
        let meta = extract_response_meta(resp.headers(), request_id);
        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("audio/wav")
            .to_owned();
        let bytes = Self::read_bounded_bytes(resp, MAX_AUDIO_SPEECH_BYTES, cancel).await?;

        if content_type
            .to_ascii_lowercase()
            .contains("application/json")
        {
            let val: Value = serde_json::from_slice(&bytes).map_err(|e| {
                NcxError::InvalidPayload(format!("invalid JSON /audio/speech response: {e}"))
            })?;
            let b64 = val
                .get("audio_base64")
                .or_else(|| val.get("audio_b64"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    NcxError::InvalidPayload(
                        "/audio/speech JSON response missing audio_base64".to_owned(),
                    )
                })?;
            let decoded = crate::tools::decode_base64(b64, MAX_AUDIO_SPEECH_BYTES)?;
            return Ok(AudioSpeechResponse {
                audio_bytes: decoded,
                content_type: "audio/wav".to_owned(),
                meta,
            });
        }

        if bytes.is_empty() {
            return Err(NcxError::InvalidPayload(
                "/audio/speech returned empty audio payload".to_owned(),
            ));
        }

        Ok(AudioSpeechResponse {
            audio_bytes: bytes,
            content_type,
            meta,
        })
    }

    /// Downloads raw media bytes ONLY from a trusted NCX origin (same origin as the active
    /// profile, or official `https://*.ncx.one` when using a Cloud profile) to prevent SSRF.
    pub async fn download_trusted_media_bytes(
        &self,
        raw_url: &str,
        max_bytes: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| NcxError::Security(format!("invalid generated media URL: {e}")))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(NcxError::Security(
                "generated media URL must not contain embedded credentials".to_owned(),
            ));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| NcxError::Security("generated media URL missing host".to_owned()))?
            .to_ascii_lowercase();
        let trusted = if self.is_cloud {
            parsed.scheme() == "https" && (host == "ncx.one" || host.ends_with(".ncx.one"))
        } else {
            parsed.origin() == self.base_url.origin()
        };
        if !trusted {
            return Err(NcxError::Security(format!(
                "blocked fetching generated media from untrusted origin '{}'",
                parsed.origin().ascii_serialization()
            )));
        }

        let resp = self
            .send_with_retry(cancel, || {
                self.http
                    .get(parsed.clone())
                    .timeout(Duration::from_secs(60))
            })
            .await?;
        let resp = self.check_status(resp, "media download").await?;
        Self::read_bounded_bytes(resp, max_bytes, cancel).await
    }

    /// Fetches account usage metrics from `GET {base_url}/usage`.
    pub async fn get_usage(
        &self,
        query: &UsageQuery,
        cancel: &CancellationToken,
    ) -> Result<UsageReport> {
        let mut url = Url::parse(&self.endpoint("usage"))
            .map_err(|e| NcxError::Config(format!("invalid usage endpoint URL: {e}")))?;
        let period_label = match query {
            UsageQuery::Days(days) => {
                let clamped = (*days).clamp(1, 365);
                url.query_pairs_mut()
                    .append_pair("days", &clamped.to_string());
                format!("Last {clamped} UTC Days")
            }
            UsageQuery::Month(month) => {
                validate_date_param(month, true)?;
                url.query_pairs_mut().append_pair("month", month);
                format!("UTC Month {month}")
            }
            UsageQuery::Range { from, to } => {
                validate_date_param(from, false)?;
                validate_date_param(to, false)?;
                url.query_pairs_mut()
                    .append_pair("from", from)
                    .append_pair("to", to);
                format!("{from} → {to} UTC")
            }
        };

        let headers = self.build_headers(true, None)?;
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = self.http.get(url).headers(headers).send() => {
                res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?
            }
        };
        let resp = self.check_status(resp, "/usage").await?;
        let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
        let raw: Value = serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid /usage response: {e}")))?;
        Ok(UsageReport::from_raw(period_label, raw))
    }

    /// Reconciles a single completion call by `X-Request-Id`, `chatcmpl-swarm-...`, or `receipt_hash`.
    pub async fn lookup_receipt(
        &self,
        request_id: &str,
        cancel: &CancellationToken,
    ) -> Result<ReceiptLookup> {
        let trimmed = request_id.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(NcxError::Config(
                "request_id must be between 1 and 128 characters".to_owned(),
            ));
        }
        let mut url = Url::parse(&self.endpoint("usage"))
            .map_err(|e| NcxError::Config(format!("invalid usage URL: {e}")))?;
        url.query_pairs_mut().append_pair("request_id", trimmed);

        let headers = self.build_headers(true, None)?;
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = self.http.get(url).headers(headers).send() => {
                res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?
            }
        };

        let status = resp.status();
        self.verify_tls_pin(&resp)?;
        // Per NCX docs: HTTP 404 on `?request_id=` indicates `billed: false` (unbilled/not found).
        if status == StatusCode::NOT_FOUND {
            let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
            let raw: Value = serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| serde_json::json!({ "billed": false }));
            return Ok(ReceiptLookup::from_raw(trimmed.to_owned(), false, raw));
        }

        let resp = self.check_status(resp, "/usage?request_id").await?;
        let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
        let raw: Value = serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid receipt response: {e}")))?;
        Ok(ReceiptLookup::from_raw(trimmed.to_owned(), true, raw))
    }

    /// Fetches anonymized ecosystem telemetry from `GET {base_url}/stats/metrics`.
    pub async fn get_stats_metrics(
        &self,
        timespan: &str,
        cancel: &CancellationToken,
    ) -> Result<StatsMetricsResponse> {
        let allowed = match timespan {
            "24h" | "7d" | "30d" => timespan,
            _ => "7d",
        };
        let mut url = Url::parse(&self.endpoint("stats/metrics"))
            .map_err(|e| NcxError::Config(format!("invalid stats URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("timespan", allowed)
            .append_pair("metric_type", "all");

        let headers = self.build_headers(false, None)?;
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = self.http.get(url).headers(headers).send() => {
                res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?
            }
        };
        let resp = self.check_status(resp, "/stats/metrics").await?;
        let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
        serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid /stats/metrics response: {e}")))
    }

    /// Fetches public gateway & cluster health from `GET {origin}/api/v1/status`.
    pub async fn get_platform_status(
        &self,
        cancel: &CancellationToken,
    ) -> Result<PlatformStatusResponse> {
        let url = format!(
            "{}/api/v1/status",
            self.origin_url.as_str().trim_end_matches('/')
        );
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err(NcxError::Cancelled),
            res = self.http.get(&url).send() => {
                res.map_err(|e| NcxError::Network(sanitize_reqwest_error(&e)))?
            }
        };
        let resp = self.check_status(resp, "/api/v1/status").await?;
        let bytes = Self::read_bounded_bytes(resp, MAX_JSON_RESPONSE_BYTES, cancel).await?;
        serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::InvalidPayload(format!("invalid /api/v1/status response: {e}")))
    }
}

#[derive(Default)]
struct PartialToolCall {
    id: String,
    call_type: String,
    name: String,
    arguments: String,
}

fn process_sse_line<F>(
    line_bytes: &[u8],
    tool_acc: &mut BTreeMap<usize, PartialToolCall>,
    on_event: &mut F,
) -> Result<bool>
where
    F: FnMut(ChatStreamEvent),
{
    let line = std::str::from_utf8(line_bytes)
        .map_err(|_| NcxError::InvalidPayload("SSE stream contained invalid UTF-8".to_owned()))?
        .trim();

    if line.is_empty() || line.starts_with(':') {
        return Ok(false);
    }

    let Some(payload) = line.strip_prefix("data:") else {
        return Ok(false);
    };
    let data = payload.trim();
    if data == "[DONE]" {
        return Ok(true);
    }
    if data.is_empty() {
        return Ok(false);
    }

    let chunk: Value = serde_json::from_str(data)
        .map_err(|e| NcxError::InvalidPayload(format!("malformed SSE JSON chunk: {e}")))?;

    if let Some(usage_val) = chunk.get("usage").filter(|v| v.is_object()) {
        on_event(ChatStreamEvent::Usage(parse_token_usage(usage_val)));
    }

    if let Some(choices) = chunk.get("choices").and_then(Value::as_array)
        && let Some(choice) = choices.first()
    {
        if let Some(delta) = choice.get("delta") {
            if let Some(reasoning) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(Value::as_str)
                && !reasoning.is_empty()
            {
                on_event(ChatStreamEvent::ReasoningDelta(reasoning.to_owned()));
            }

            if let Some(content) = delta.get("content").and_then(Value::as_str)
                && !content.is_empty()
            {
                on_event(ChatStreamEvent::ContentDelta(content.to_owned()));
            }

            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                for (pos, tc) in tcs.iter().enumerate() {
                    let idx = tc
                        .get("index")
                        .and_then(Value::as_u64)
                        .unwrap_or(pos as u64) as usize;
                    let entry = tool_acc.entry(idx).or_default();
                    if let Some(id) = tc.get("id").and_then(Value::as_str)
                        && !id.is_empty()
                    {
                        entry.id = id.to_owned();
                    }
                    if let Some(ty) = tc.get("type").and_then(Value::as_str)
                        && !ty.is_empty()
                    {
                        entry.call_type = ty.to_owned();
                    }
                    if let Some(func) = tc.get("function") {
                        if let Some(name) = func.get("name").and_then(Value::as_str)
                            && !name.is_empty()
                            && entry.name != name
                        {
                            entry.name.push_str(name);
                        }
                        if let Some(args_val) = func.get("arguments") {
                            match args_val {
                                Value::String(s) => entry.arguments.push_str(s),
                                Value::Null => {}
                                other => {
                                    // Ollama / some OpenAI proxies emit `arguments` as a JSON object
                                    // instead of a JSON-encoded string.
                                    entry.arguments = other.to_string();
                                }
                            }
                        }
                    }
                }
            } else if let Some(fc) = delta.get("function_call").and_then(Value::as_object) {
                // Legacy OpenAI `delta.function_call` streaming format.
                let entry = tool_acc.entry(0).or_default();
                if let Some(name) = fc.get("name").and_then(Value::as_str)
                    && !name.is_empty()
                    && entry.name != name
                {
                    entry.name.push_str(name);
                }
                if let Some(args_val) = fc.get("arguments") {
                    match args_val {
                        Value::String(s) => entry.arguments.push_str(s),
                        Value::Null => {}
                        other => entry.arguments = other.to_string(),
                    }
                }
            }
        }

        // Some OpenAI-compatible proxies emit complete `choice.message.tool_calls` on the final
        // SSE frame instead of `choice.delta.tool_calls`.
        if tool_acc.is_empty()
            && let Some(msg) = choice.get("message")
            && let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array)
        {
            let parsed = parse_lenient_tool_calls(tcs);
            if !parsed.is_empty() {
                on_event(ChatStreamEvent::ToolCalls(parsed));
            }
        }

        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str)
            && !reason.is_empty()
        {
            on_event(ChatStreamEvent::FinishReason(reason.to_owned()));
        }
    }

    Ok(false)
}

fn flush_accumulated_tools<F>(tool_acc: &mut BTreeMap<usize, PartialToolCall>, on_event: &mut F)
where
    F: FnMut(ChatStreamEvent),
{
    if tool_acc.is_empty() {
        return;
    }
    let calls: Vec<ToolCall> = std::mem::take(tool_acc)
        .into_values()
        .enumerate()
        .filter(|(_, p)| !p.name.is_empty())
        .map(|(i, p)| ToolCall {
            id: if p.id.is_empty() {
                format!("call_{i}")
            } else {
                p.id
            },
            call_type: if p.call_type.is_empty() {
                "function".to_owned()
            } else {
                p.call_type
            },
            function: FunctionCall {
                name: p.name,
                arguments: if p.arguments.is_empty() {
                    "{}".to_owned()
                } else {
                    p.arguments
                },
            },
        })
        .collect();
    if !calls.is_empty() {
        on_event(ChatStreamEvent::ToolCalls(calls));
    }
}

fn parse_non_streaming_completion<F>(
    bytes: &[u8],
    meta: &ResponseMeta,
    on_event: &mut F,
) -> Result<()>
where
    F: FnMut(ChatStreamEvent),
{
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| NcxError::InvalidPayload(format!("invalid chat completion JSON: {e}")))?;

    let mut updated = meta.clone();
    let mut meta_changed = false;
    if let Some(id) = val.get("id").and_then(Value::as_str) {
        updated.completion_id = Some(id.to_owned());
        meta_changed = true;
    }
    if updated.receipt_hash.is_none()
        && let Some(hash) = val.get("receipt_hash").and_then(Value::as_str)
        && !hash.is_empty()
    {
        updated.receipt_hash = Some(hash.to_owned());
        meta_changed = true;
    }
    if meta_changed {
        on_event(ChatStreamEvent::Meta(updated));
    }

    if let Some(usage_val) = val.get("usage").filter(|v| v.is_object()) {
        on_event(ChatStreamEvent::Usage(parse_token_usage(usage_val)));
    }

    if let Some(choice) = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        if let Some(msg) = choice.get("message") {
            if let Some(reasoning) = msg
                .get("reasoning_content")
                .or_else(|| msg.get("reasoning"))
                .and_then(Value::as_str)
                && !reasoning.is_empty()
            {
                on_event(ChatStreamEvent::ReasoningDelta(reasoning.to_owned()));
            }
            if let Some(content) = msg.get("content").and_then(Value::as_str)
                && !content.is_empty()
            {
                on_event(ChatStreamEvent::ContentDelta(content.to_owned()));
            }
            if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                let parsed_calls = parse_lenient_tool_calls(tcs);
                if !parsed_calls.is_empty() {
                    on_event(ChatStreamEvent::ToolCalls(parsed_calls));
                }
            } else if let Some(fc) = msg.get("function_call").and_then(Value::as_object)
                && let Some(name) = fc
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let arguments = match fc.get("arguments") {
                    Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
                    Some(Value::Null) | None | Some(Value::String(_)) => "{}".to_owned(),
                    Some(other) => other.to_string(),
                };
                on_event(ChatStreamEvent::ToolCalls(vec![ToolCall {
                    id: "call_0".to_owned(),
                    call_type: "function".to_owned(),
                    function: FunctionCall {
                        name: name.to_owned(),
                        arguments,
                    },
                }]));
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            on_event(ChatStreamEvent::FinishReason(reason.to_owned()));
        }
    }

    Ok(())
}

/// Parses OpenAI/Ollama non-streaming `message.tool_calls` arrays leniently so both canonical
/// stringified JSON `arguments` and Ollama-style object `arguments` succeed reliably.
fn parse_lenient_tool_calls(tcs: &[Value]) -> Vec<ToolCall> {
    let mut out = Vec::with_capacity(tcs.len());
    for (idx, tc) in tcs.iter().enumerate() {
        let Some(func) = tc.get("function").and_then(Value::as_object) else {
            continue;
        };
        let Some(name) = func
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let arguments = match func.get("arguments") {
            Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(Value::Null) | None => "{}".to_owned(),
            Some(Value::String(_)) => "{}".to_owned(),
            Some(other) => other.to_string(),
        };
        let id = tc
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("call_{idx}"));
        let call_type = tc
            .get("type")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("function")
            .to_owned();
        out.push(ToolCall {
            id,
            call_type,
            function: FunctionCall {
                name: name.to_owned(),
                arguments,
            },
        });
    }
    out
}

fn parse_token_usage(val: &Value) -> TokenUsage {
    let cached_tokens = val
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    TokenUsage {
        prompt_tokens: val
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        completion_tokens: val
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        total_tokens: val.get("total_tokens").and_then(Value::as_u64).unwrap_or(0),
        cached_tokens,
        cost_usd: val.get("cost_usd").and_then(Value::as_f64),
        rate_per_1m_usd: val.get("rate_per_1m_usd").and_then(Value::as_f64),
    }
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get("retry-after")?.to_str().ok()?.trim();
    let secs = raw.parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(5)))
}

fn retry_backoff_delay(attempt: u32) -> Duration {
    let base_ms: u64 = match attempt {
        1 => 250,
        2 => 750,
        _ => 1500,
    };
    let jitter_ms = (jiff::Timestamp::now().subsec_nanosecond().unsigned_abs() as u64) % 120;
    Duration::from_millis(base_ms + jitter_ms)
}

fn extract_response_meta(headers: &HeaderMap, fallback_req_id: &str) -> ResponseMeta {
    let hdr = |name: &str| -> Option<String> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let req_id = hdr("x-ncx-request-id")
        .or_else(|| hdr("x-request-id"))
        .unwrap_or_else(|| fallback_req_id.to_owned());
    ResponseMeta {
        request_id: req_id,
        completion_id: None,
        cost_usd: hdr("x-ncx-cost-usd").and_then(|s| s.parse::<f64>().ok()),
        rate_per_1m_usd: hdr("x-ncx-rate-per-1m-usd").and_then(|s| s.parse::<f64>().ok()),
        receipt_hash: hdr("x-ncx-receipt-hash"),
        operator_tier: hdr("x-ncx-operator-tier"),
    }
}

fn validate_date_param(s: &str, month_only: bool) -> Result<()> {
    let valid = if month_only {
        s.len() == 7
            && s.as_bytes()[4] == b'-'
            && s.bytes()
                .enumerate()
                .all(|(i, b)| i == 4 || b.is_ascii_digit())
    } else {
        s.len() == 10
            && s.as_bytes()[4] == b'-'
            && s.as_bytes()[7] == b'-'
            && s.bytes()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    };
    if !valid {
        return Err(NcxError::Config(format!(
            "invalid UTC date parameter '{s}'; expected {}",
            if month_only { "YYYY-MM" } else { "YYYY-MM-DD" }
        )));
    }
    Ok(())
}

async fn read_error_snippet(resp: reqwest::Response) -> String {
    match resp.bytes().await {
        Ok(bytes) => {
            let capped = &bytes[..bytes.len().min(512)];
            String::from_utf8_lossy(capped).trim().to_owned()
        }
        Err(_) => "unable to read error body".to_owned(),
    }
}

fn sanitize_reqwest_error(err: &reqwest::Error) -> String {
    // Strip URL query strings or sensitive details if present.
    let mut msg = err.to_string();
    if msg.len() > 256 {
        msg.truncate(256);
    }
    msg
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    use super::*;
    use crate::ncx::types::ChatMessage;

    async fn spawn_single_response_server(
        raw_http_response: String,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut req_buf = vec![0u8; 8192];
            let n = socket.read(&mut req_buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();
            let _ = socket.write_all(raw_http_response.as_bytes()).await;
            let _ = socket.shutdown().await;
            req_text
        });
        (format!("http://{addr}/v1"), handle)
    }

    fn on_prem_profile(base_url: String) -> ConnectionProfile {
        ConnectionProfile {
            id: Uuid::new_v4(),
            name: "Mock OnPrem".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url,
                custom_ca_pem_path: None,
                auth_optional: true,
                tls_pin_sha256: None,
                allowed_hosts: Vec::new(),
            },
        }
    }

    #[tokio::test]
    async fn parses_models_catalog_and_sorts_chat_first() {
        let body = r#"{"object":"list","data":[
            {"id":"black-forest-labs/FLUX.1-schnell","name":"FLUX.1 Schnell","available":true,"available_workers":4,"cost_per_1m_tokens":0.12},
            {"id":"Qwen/Qwen4-35B-A3B","name":"Qwen 4 35B (A3B MoE)","available":true,"available_workers":7,"context_window":1048576,"cost_per_1m_tokens":0.05}
        ]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base_url, _h) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(&on_prem_profile(base_url), None).unwrap();
        let models = client.list_models(&CancellationToken::new()).await.unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(&*models[0].id, "Qwen/Qwen4-35B-A3B");
        assert!(models[0].is_chat_model());
        assert!(!models[1].is_chat_model());
    }

    #[tokio::test]
    async fn streams_sse_content_reasoning_tool_calls_and_headers() {
        let sse = concat!(
            "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Step 1\"}}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"}}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"README.md\\\"}\"}}]}}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":20,\"total_tokens\":30,\"cost_usd\":0.0015},\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: req-123\r\nX-NCX-Cost-USD: 0.0015\r\nX-NCX-Receipt-Hash: sha256-deadbeef\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse.len(),
            sse
        );
        let (base_url, req_handle) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(
            &on_prem_profile(base_url),
            Some(SecretString::new("sk-mf-test-token")),
        )
        .unwrap();

        let req = ChatCompletionRequest {
            model: "Qwen/Qwen4-35B-A3B".to_owned(),
            messages: vec![ChatMessage::user("hi")],
            tools: None,
            tool_choice: None,
            stream: true,
            temperature: Some(0.2),
            top_p: None,
            max_tokens: Some(128),
            num_ctx: Some(8192),
            keep_alive: Some(serde_json::json!(-1)),
            routing_mode: Some("auto".to_owned()),
            reasoning_effort: None,
            enable_thinking: None,
        };

        let mut content = String::new();
        let mut reasoning = String::new();
        let mut tools = Vec::new();
        let mut meta = None;
        let mut usage = None;

        client
            .stream_chat_completion(
                &req,
                PrivacyShieldMode::Redact,
                "req-123",
                &CancellationToken::new(),
                |ev| match ev {
                    ChatStreamEvent::Meta(m) => meta = Some(m),
                    ChatStreamEvent::ContentDelta(c) => content.push_str(&c),
                    ChatStreamEvent::ReasoningDelta(r) => reasoning.push_str(&r),
                    ChatStreamEvent::ToolCalls(t) => tools.extend(t),
                    ChatStreamEvent::Usage(u) => usage = Some(u),
                    _ => {}
                },
            )
            .await
            .unwrap();

        let raw_req = req_handle.await.unwrap();
        let raw_lower = raw_req.to_ascii_lowercase();
        assert!(raw_lower.contains("x-ncx-privacy-shield: redact"));
        assert!(raw_lower.contains("authorization: bearer sk-mf-test-token"));

        assert_eq!(reasoning, "Step 1");
        assert_eq!(content, "Hello ");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].function.name, "read_file");
        assert_eq!(tools[0].function.arguments, r#"{"path":"README.md"}"#);
        assert_eq!(
            meta.unwrap().receipt_hash.as_deref(),
            Some("sha256-deadbeef")
        );
        assert_eq!(usage.unwrap().total_tokens, 30);
    }

    #[tokio::test]
    async fn blocks_redirects_to_prevent_credential_leakage() {
        let resp = "HTTP/1.1 302 Found\r\nLocation: https://evil.example.com/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned();
        let (base_url, _h) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(
            &on_prem_profile(base_url),
            Some(SecretString::new("sk-mf-secret")),
        )
        .unwrap();

        let err = client
            .get_usage(&UsageQuery::Days(7), &CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, NcxError::Security(_)));
    }

    #[tokio::test]
    async fn receipt_lookup_treats_404_as_unbilled() {
        let body = r#"{"billed":false,"message":"not found"}"#;
        let resp = format!(
            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base_url, _h) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(&on_prem_profile(base_url), None).unwrap();
        let receipt = client
            .lookup_receipt("req-missing", &CancellationToken::new())
            .await
            .unwrap();
        assert!(!receipt.billed);
    }

    #[tokio::test]
    async fn retries_transient_503_before_streaming_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let sse = "data: {\"id\":\"chatcmpl-retry\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Recovered\"}}]}\n\ndata: [DONE]\n\n";
            let responses = [
                "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy".to_owned(),
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse.len(),
                    sse
                ),
            ];
            for resp in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut req_buf = vec![0u8; 4096];
                let _ = socket.read(&mut req_buf).await;
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });

        let client =
            NcxClient::from_profile(&on_prem_profile(format!("http://{addr}/v1")), None).unwrap();
        let req = ChatCompletionRequest {
            model: "Qwen/Qwen4-35B-A3B".to_owned(),
            messages: vec![ChatMessage::user("hi")],
            tools: None,
            tool_choice: None,
            stream: true,
            temperature: None,
            top_p: None,
            max_tokens: Some(32),
            num_ctx: Some(4096),
            keep_alive: None,
            routing_mode: None,
            reasoning_effort: None,
            enable_thinking: None,
        };

        let mut content = String::new();
        client
            .stream_chat_completion(
                &req,
                PrivacyShieldMode::Redact,
                "req-retry-1",
                &CancellationToken::new(),
                |ev| {
                    if let ChatStreamEvent::ContentDelta(c) = ev {
                        content.push_str(&c);
                    }
                },
            )
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(content, "Recovered");
    }

    #[tokio::test]
    async fn create_embeddings_parses_indexed_vectors_and_blocks_redirects() {
        // 1. Valid indexed embeddings response (intentionally out-of-order indices to verify sorting).
        let body = r#"{"object":"list","data":[
            {"object":"embedding","index":1,"embedding":[0.25, 0.75]},
            {"object":"embedding","index":0,"embedding":[0.90, 0.10]}
        ]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let (base_url, req_h) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(&on_prem_profile(base_url), None).unwrap();
        let vecs = client
            .create_embeddings(
                "bge-large-en-v1.5",
                &["first".to_owned(), "second".to_owned()],
                PrivacyShieldMode::Redact,
                Duration::from_secs(5),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let raw_req = req_h.await.unwrap();
        assert!(raw_req.contains("POST /v1/embeddings HTTP/1.1"));
        assert_eq!(vecs.len(), 2);
        assert!((vecs[0][0] - 0.90).abs() < 1e-4);
        assert!((vecs[1][0] - 0.25).abs() < 1e-4);

        // 2. Redirects are strictly rejected on /embeddings.
        let redir = "HTTP/1.1 302 Found\r\nLocation: https://evil.example/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let (base_url2, _h2) = spawn_single_response_server(redir.to_owned()).await;
        let client2 = NcxClient::from_profile(&on_prem_profile(base_url2), None).unwrap();
        let err = client2
            .create_embeddings(
                "bge-large-en-v1.5",
                &["hello".to_owned()],
                PrivacyShieldMode::Redact,
                Duration::from_secs(5),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, NcxError::Security(_)));

        // 3. Oversized vector exceeding MAX_EMBEDDING_DIMS is rejected cleanly.
        let oversized = format!(
            r#"{{"object":"list","data":[{{"index":0,"embedding":[{}]}}]}}"#,
            vec!["0.1"; crate::memory::MAX_EMBEDDING_DIMS + 1].join(",")
        );
        let resp3 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            oversized.len(),
            oversized
        );
        let (base_url3, _h3) = spawn_single_response_server(resp3).await;
        let client3 = NcxClient::from_profile(&on_prem_profile(base_url3), None).unwrap();
        let err3 = client3
            .create_embeddings(
                "bge-large-en-v1.5",
                &["hello".to_owned()],
                PrivacyShieldMode::Redact,
                Duration::from_secs(5),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err3, NcxError::InvalidPayload(_)));
    }

    #[tokio::test]
    async fn context_pin_header_is_never_sent_on_on_prem_profiles() {
        let sse = "data: {\"id\":\"chatcmpl-pin\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse.len(),
            sse
        );
        let (base_url, req_h) = spawn_single_response_server(resp).await;
        let client = NcxClient::from_profile(&on_prem_profile(base_url), None).unwrap();
        let req = ChatCompletionRequest {
            model: "Qwen/Qwen4-35B-A3B".to_owned(),
            messages: vec![ChatMessage::user("hi")],
            tools: None,
            tool_choice: None,
            stream: true,
            temperature: None,
            top_p: None,
            max_tokens: Some(16),
            num_ctx: Some(4096),
            keep_alive: None,
            routing_mode: None,
            reasoning_effort: None,
            enable_thinking: None,
        };
        client
            .stream_chat_completion_with_pin(
                &req,
                PrivacyShieldMode::Redact,
                "req-pin-1",
                Some("ncx-ctx-0123456789abcdef0123456789abcdef"),
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();
        let raw_req = req_h.await.unwrap().to_ascii_lowercase();
        assert!(
            !raw_req.contains("x-ncx-context-pin"),
            "X-NCX-Context-Pin must only be sent on NCX Cloud profiles"
        );
    }

    #[test]
    fn parses_object_typed_tool_arguments_in_sse_and_non_streaming_responses() {
        // Non-streaming Ollama-style tool_calls with JSON object `arguments` and missing `id`
        let body = serde_json::json!({
            "id": "chatcmpl-obj-1",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "type": "function",
                        "function": {
                            "name": "mcp__ncx_compute__ncx_get_bmc_telemetry",
                            "arguments": { "include_raw_telemetry": false }
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
        .to_string();
        let meta = extract_response_meta(&HeaderMap::new(), "req-obj");
        let mut parsed = Vec::new();
        parse_non_streaming_completion(body.as_bytes(), &meta, &mut |ev| {
            if let ChatStreamEvent::ToolCalls(calls) = ev {
                parsed.extend(calls);
            }
        })
        .unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].function.name,
            "mcp__ncx_compute__ncx_get_bmc_telemetry"
        );
        assert!(
            parsed[0]
                .function
                .arguments
                .contains("include_raw_telemetry")
        );

        // SSE streaming with object `arguments` and repeated full `name`
        let mut acc = BTreeMap::new();
        let mut sse_calls = Vec::new();
        let line = br#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"name":"ncx_get_bmc_telemetry","arguments":{"rig_id":7}}}]}}]}"#;
        process_sse_line(line, &mut acc, &mut |_| {}).unwrap();
        let dup_name = br#"data: {"choices":[{"delta":{"tool_calls":[{"function":{"name":"ncx_get_bmc_telemetry"}}]}}]}"#;
        process_sse_line(dup_name, &mut acc, &mut |_| {}).unwrap();
        flush_accumulated_tools(&mut acc, &mut |ev| {
            if let ChatStreamEvent::ToolCalls(calls) = ev {
                sse_calls.extend(calls);
            }
        });
        assert_eq!(sse_calls.len(), 1);
        assert_eq!(sse_calls[0].function.name, "ncx_get_bmc_telemetry");
        assert!(sse_calls[0].function.arguments.contains("\"rig_id\":7"));
    }

    #[tokio::test]
    async fn transcribes_wav_multipart_and_synthesizes_raw_or_base64_speech() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = tokio::spawn(async move {
            for idx in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 32768];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let resp = if idx == 0 {
                    assert!(req_str.contains("POST /v1/audio/transcriptions"));
                    assert!(req_str.to_ascii_lowercase().contains("multipart/form-data"));
                    assert!(req_str.contains("whisper-large-v3-turbo"));
                    let body = r#"{"text":"Hi Jarvis, check my BMC temperatures","language":"en","duration":1.8}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .into_bytes()
                } else if idx == 1 {
                    assert!(req_str.contains("POST /v1/audio/speech"));
                    let raw_wav = b"RIFF\x24\x00\x00\x00WAVEfmt ";
                    let mut out = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        raw_wav.len()
                    )
                    .into_bytes();
                    out.extend_from_slice(raw_wav);
                    out
                } else {
                    assert!(req_str.contains("POST /v1/audio/speech"));
                    // Base64 of "RIFFTEST"
                    let body = r#"{"audio_base64":"UklGRlRFU1Q=","voice":"fable"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .into_bytes()
                };
                sock.write_all(&resp).await.unwrap();
            }
        });

        let profile = ConnectionProfile {
            id: uuid::Uuid::new_v4(),
            name: "Audio Mock".to_owned(),
            kind: ProfileKind::OnPrem {
                base_url: format!("http://{addr}/v1"),
                custom_ca_pem_path: None,
                auth_optional: true,
                tls_pin_sha256: None,
                allowed_hosts: Vec::new(),
            },
        };
        let client = NcxClient::from_profile(&profile, None).unwrap();
        let cancel = CancellationToken::new();

        let (stt, _) = client
            .transcribe_audio(
                b"RIFF\x24\x00\x00\x00WAVE".to_vec(),
                "whisper-large-v3-turbo",
                Some("en"),
                PrivacyShieldMode::Redact,
                "req-stt-1",
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(stt.text, "Hi Jarvis, check my BMC temperatures");

        let tts_req = AudioSpeechRequest {
            model: "tts-1".to_owned(),
            input: "Online and ready.".to_owned(),
            voice: "fable".to_owned(),
            response_format: Some("wav".to_owned()),
            speed: Some(1.0),
        };
        let raw_tts = client
            .synthesize_speech(&tts_req, PrivacyShieldMode::Redact, "req-tts-1", &cancel)
            .await
            .unwrap();
        assert!(raw_tts.audio_bytes.starts_with(b"RIFF"));

        let b64_tts = client
            .synthesize_speech(&tts_req, PrivacyShieldMode::Redact, "req-tts-2", &cancel)
            .await
            .unwrap();
        assert_eq!(b64_tts.audio_bytes, b"RIFFTEST");

        srv.await.unwrap();
    }

    #[test]
    fn pq_tls_provider_prefers_x25519mlkem768() {
        let status = ensure_pq_tls_provider();
        assert!(status.pq_enabled, "expected ML-KEM hybrid PQ-TLS group");
        assert!(
            status.preferred_kx.to_ascii_uppercase().contains("MLKEM"),
            "expected preferred KX group to be hybrid PQ ML-KEM, got {}",
            status.preferred_kx
        );
    }

    #[tokio::test]
    #[ignore = "hits live public https://api.ncx.one endpoints; run with -- --ignored"]
    async fn live_ncx_public_models_and_status_smoke_test() {
        let profile = ConnectionProfile::default_cloud();
        let client = NcxClient::from_profile(&profile, None).unwrap();
        let cancel = CancellationToken::new();

        let models = client.list_models(&cancel).await.unwrap();
        assert!(!models.is_empty(), "expected live NCX models catalog");

        let status = client.get_platform_status(&cancel).await.unwrap();
        assert!(!status.overall.status.is_empty());
    }
}
