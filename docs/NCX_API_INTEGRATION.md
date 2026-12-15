# NCX API v4.2.5 Integration Reference

NCX-Agent integrates directly with the [NuCompute Exchange (NCX) API v4.2.5](https://ncx.one/api-docs) specifications using a pooled pure-Rust `reqwest` + `rustls` (`aws-lc-rs` hybrid PQ-TLS 1.3 `X25519MLKEM768`) client (`crates/ncx-core/src/ncx/`).

---

## Supported Endpoints

| Feature | Method & Path | Cloud | On-Prem | Notes |
|---|---|---|---|---|
| **Live Model Catalog** | `GET {base_url}/models` | Yes | Yes | Pulls `id`, `name`, `available`, `available_workers`, `context_window`, `vram_required_gb`, `cost_per_1m_tokens`, `supports_system_role`; sorted deterministically (`Params ↑ | Params ↓ | A–Z`) |
| **Streaming Inference & Tool Calling** | `POST {base_url}/chat/completions` | Yes | Yes | SSE streaming (`stream: true`) with multimodal `image_url` payloads, pre-stream bounded retries (`429`/`502`/`503`/`504`), automatic non-streaming swarm tool-call fallback, `reasoning_content`, and NCX billing headers |
| **Image Generation (Auto-Routed)** | `POST {base_url}/images/generations` | Yes | Optional | Routes image generation (`FLUX.2 Klein 4B`, `FLUX.1 Schnell`, `Janus Pro 7B`) automatically under `routing_mode = "auto"`, via `/image <prompt>`, or via the `generate_image` agent tool, saving PNG/JPEG locally and rendering inline in chat while restoring your active chat model |
| **Video Generation (Auto-Routed)** | `POST {base_url}/videos/generations` | Yes | Optional | Routes text-to-video (`Wan 2.2 T2V A14B`) automatically under `routing_mode = "auto"`, via `/video <prompt>`, or via the `generate_video` agent tool, saving H.264 MP4 clips locally with inline playback/export cards |
| **Dense Vector Embeddings** | `POST {base_url}/embeddings` | Yes | Optional | Opt-in hybrid semantic recall for Persistent Memory (`bge-large-en-v1.5`, 3s timeout with graceful local BM25 fallback) |
| **Account Usage Metering** | `GET {base_url}/usage` | Yes | Optional | Supports `?days=N`, `?month=YYYY-MM`, `?from=YYYY-MM-DD&to=YYYY-MM-DD`; gracefully reports unsupported on minimal On-Prem servers (`404`/`501`) |
| **Single-Call Receipt Lookup** | `GET {base_url}/usage?request_id=...` | Yes | Optional | Reconciles `X-Request-Id`, `chatcmpl-swarm-...`, or `receipt_hash`; treats HTTP 404 as `"billed": false` ($0.00) |
| **Ecosystem Telemetry Graphs** | `GET {base_url}/stats/metrics?timespan=...&metric_type=all` | Yes | Optional | Powers native `egui_plot` timeseries charts (`24h` / `7d` / `30d`) and fleet summary KPIs |
| **Platform Operational Status** | `GET {origin}/api/v1/status` | Yes | Optional | Displays live gateway, load balancer, and cluster node health & heartbeats |

---

## Inference Controls & Headers

Every completion sent to `POST /v1/chat/completions` includes:

- **`Authorization: Bearer <key>`**: Resolved from the native OS Credential Manager (omitted only when `OnPrem { auth_optional: true }` and no key is configured).
- **`X-Request-Id: ncx-agent-<uuid-v4>`**: Unique correlation UUID generated per step so you can deterministically verify billing on any completed or timed-out call via the **Receipt Verifier**.
- **`X-NCX-Privacy-Shield`**: Configurable in Settings; defaults safely to **`redact`** (automatically scrubs API keys, private keys, JWTs, PANs, SSNs, emails, and phones on the NCX gateway before worker dispatch). Supports `redact`, `strict` (HTTP 422 rejection on secrets/injections), and `off` (displays a prominent warning in the UI).
- **Reasoning Controls (`reasoning_effort` & `enable_thinking`)**:
  - Choosing **`Off`** sends `"reasoning_effort": "none"` and `"enable_thinking": false` to suppress chain-of-thought on reasoning models (`Qwen4*`, `DeepSeek-R1*`, `GLM-5.3-Flash`).
  - When enabled, streamed `delta.reasoning_content` is cleanly separated into collapsible **"Thought Process"** drawers.
- **Context Window & VRAM Pinning**:
  - `num_ctx`: Configurable from `4,096` up to **`1,048,576` (`1M` tokens)** with one-click `16K | 64K | 128K | 256K | 1M` presets in Settings → Models & Inference (default `16,384`; live Context Budget meter warns at `>= 80%` with one-click **Compact**).
  - `keep_alive`: Defaults to `-1` (hot VRAM pinning to avoid cold-start model swapping latency); supports `"1h"`, `"5m"`, `"0"`, etc.
  - `routing_mode`: Defaults to `"auto"`; also supports `vllm_speculative`, `moa_consensus`, `sharded_pipeline`, and `slora_swarm`.
- **Resilience & Swarm Tool-Call Reliability**:
  - Bounded pre-stream HTTP retries (max 3 attempts, capped jittered backoff honoring `Retry-After` up to `5s`) on transient connect/timeout errors and HTTP `429`/`502`/`503`/`504` strictly before stream bytes arrive.
  - If a tool-enabled SSE stream completes empty on an Ollama-backed NCX swarm worker, the harness automatically performs one non-streaming fallback (`stream: false`) to capture native `tool_calls` and `receipt_hash` reliably.
- **Per-Turn Cost & Telemetry Headers**:
  - Captures `X-Request-Id`, `X-NCX-Request-Id`, `X-NCX-Cost-USD`, `X-NCX-Rate-Per-1M-USD`, `X-NCX-Receipt-Hash`, `X-NCX-Operator-Tier`, and response `usage` (`prompt_tokens`, `completion_tokens`, `total_tokens`, `prompt_tokens_details.cached_tokens`, `cost_usd`).

---

## Regional Cloud Gateways & Long-Running Timeouts

NCX-Agent uses a **600-second read timeout** and **SSE streaming (`stream: true`)** by default to avoid Cloudflare's 100-second HTTP 524 proxy timeout during deep reasoning or large context prefills. For extra-long non-streaming or deep-reasoning workloads, select the direct **`https://api-lon-01.ncx.one/v1`** regional gateway in Settings.

---

## Concurrent Swarm Inference Pooling & Cloud-Only PyPI SDK Checks (`v1.4.0`)

- **Multi-Agent Swarm Connection Pool**: `NcxClient` configures `pool_max_idle_per_host(10)` so up to **8 concurrent Swarm workers** (`SwarmConfig.max_concurrent_workers`, default `4`, max `8`), the **Coordinator**, and concurrent **`/btw`** side-queries share warm HTTP/2 + hybrid PQ-TLS 1.3 (`X25519MLKEM768`) connections with minimal handshake overhead.
- **Specialist Model Routing**: When `SwarmConfig.allow_specialist_models` is enabled, the Coordinator dynamically matches worker roles (`Coding & SWE`, `Deep Reasoning`, `Fast & Edge`) against the live `GET /v1/models` catalog while defaulting cleanly to your active chat model.
- **Cloud-Only PyPI `ncx-sdk` Check**: PyPI metadata lookups (`https://pypi.org/pypi/ncx-sdk/json`) run **strictly on NCX Cloud profiles** and are disabled completely on On-Prem profiles to preserve air-gap isolation.

---

## On-Premises Compatibility Behavior

When connected to an On-Prem orchestrator:
- Core chat inference, Swarm mode, and model switching require only `GET /v1/models` and `POST /v1/chat/completions`.
- External release checks (GitHub Releases and PyPI `ncx-sdk`) are strictly short-circuited with zero outbound traffic.
- If `/v1/usage`, `/v1/stats/metrics`, or `/api/v1/status` return HTTP `404` or `501`, NCX-Agent displays a clean notice in the **Usage & Stats** tab while keeping the **Active Conversation Local Ledger** (local per-model token and cost tracking) fully operational.
