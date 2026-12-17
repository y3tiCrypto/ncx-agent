//! Live NCX Cloud End-to-End Test Suite (targeting Qwen 4 35B, 1M CTX).
//!
//! Strictly gated behind `#[ignore]` and reads the ephemeral key solely from the
//! `NCX_E2E_API_KEY` environment variable (NEVER hardcoded or committed).
//!
//! Run locally with:
//! ```powershell
//! $env:NCX_E2E_API_KEY = "<ephemeral-key>"
//! cargo test -p ncx-core --test e2e_live_ncx -- --ignored --nocapture
//! Remove-Item Env:NCX_E2E_API_KEY
//! ```

use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Mutex};

use ncx_core::{
    AgentEventSink, AgentMode, AgentTurnConfig, ApprovalBroker, ApprovalDecision, ApprovalPolicy,
    ApprovalRequest, ChatCompletionRequest, ChatMessage, ChatStreamEvent, CheckpointStore,
    ConnectionProfile, Conversation, InMemoryVault, InferenceDefaults, McpManager, ModelInfo,
    NcxClient, PrivacyShieldMode, SecretString, SecretVault, ToolInvocationRecord, UsageQuery,
    ensure_pq_tls_provider, run_agent_turn,
};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn resolve_qwen4_35b_model(models: &[ModelInfo]) -> &ModelInfo {
    models
        .iter()
        .find(|m| {
            let id = m.id.to_ascii_lowercase();
            let name = m.display_name().to_ascii_lowercase();
            m.available
                && ((id.contains("qwen") && id.contains("35b"))
                    || (name.contains("qwen") && name.contains("35b")))
        })
        .or_else(|| {
            models.iter().find(|m| {
                let id = m.id.to_ascii_lowercase();
                let name = m.display_name().to_ascii_lowercase();
                (id.contains("qwen") && id.contains("35b"))
                    || (name.contains("qwen") && name.contains("35b"))
            })
        })
        .or_else(|| {
            models
                .iter()
                .filter(|m| m.is_chat_model() && m.available)
                .min_by(|a, b| {
                    a.cost_per_1m_tokens
                        .unwrap_or(999.0)
                        .total_cmp(&b.cost_per_1m_tokens.unwrap_or(999.0))
                })
        })
        .expect("expected at least one available NCX chat model")
}

struct LiveAutoApproveSink {
    approvals: Arc<ApprovalBroker>,
    tools_called: Arc<Mutex<Vec<String>>>,
}

impl AgentEventSink for LiveAutoApproveSink {
    fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}

    fn on_tool_update(&self, _turn_id: Uuid, record: ToolInvocationRecord) {
        if let Ok(mut list) = self.tools_called.lock()
            && !list.contains(&record.tool_name)
        {
            list.push(record.tool_name);
        }
    }

    fn on_approval_required(&self, request: ApprovalRequest) {
        self.approvals
            .resolve(request.id, ApprovalDecision::ApproveOnce);
    }
}

#[tokio::test]
#[ignore = "hits live NCX Cloud API with ephemeral NCX_E2E_API_KEY env var"]
async fn live_ncx_cloud_e2e_on_qwen4_35b() {
    let raw_key = std::env::var("NCX_E2E_API_KEY")
        .expect("NCX_E2E_API_KEY environment variable must be set to run live E2E test");
    assert!(
        !raw_key.trim().is_empty(),
        "NCX_E2E_API_KEY must not be empty"
    );

    // 1. Verify hybrid Post-Quantum TLS 1.3 (X25519MLKEM768) is installed & active.
    let pq = ensure_pq_tls_provider();
    println!(
        "[E2E] TLS PQ provider: preferred={}, pq_enabled={}",
        pq.preferred_kx, pq.pq_enabled
    );
    assert!(pq.pq_enabled);

    let profile = ConnectionProfile::default_cloud();
    let client = NcxClient::from_profile(&profile, Some(SecretString::new(raw_key))).unwrap();
    let cancel = CancellationToken::new();

    // 2. Connection probe & GET /api/v1/status + GET /v1/models
    let probe = client
        .test_connection(&cancel)
        .await
        .expect("connection probe failed");
    println!(
        "[E2E] Connected to {} in {}ms ({} models, {})",
        probe.endpoint_url, probe.latency_ms, probe.model_count, probe.tls_kx_label
    );
    assert!(probe.model_count > 0);

    let models = client
        .list_models(&cancel)
        .await
        .expect("list_models failed");
    let target_model = resolve_qwen4_35b_model(&models);
    println!(
        "[E2E] Selected model: id='{}', name='{}', ctx={:?}, cost_per_1m={:?}",
        target_model.id,
        target_model.display_name(),
        target_model.effective_context_window(),
        target_model.cost_per_1m_tokens
    );

    // 3. Direct streaming /v1/chat/completions with PrivacyShieldMode::Redact
    let req_id = format!("ncx-e2e-{}", Uuid::new_v4());
    let req = ChatCompletionRequest {
        model: target_model.id.to_string(),
        messages: vec![ChatMessage::user(
            "Reply with the exact word NCX_E2E_OK and nothing else.",
        )],
        tools: None,
        tool_choice: None,
        stream: true,
        temperature: Some(0.0),
        top_p: None,
        max_tokens: Some(64),
        num_ctx: Some(16_384),
        keep_alive: Some(serde_json::json!(-1)),
        routing_mode: Some("auto".to_owned()),
        reasoning_effort: Some("none".to_owned()),
        enable_thinking: Some(false),
    };

    let mut streamed_text = String::new();
    let mut streamed_reasoning = String::new();
    let mut captured_meta = None;
    let mut captured_usage = None;

    client
        .stream_chat_completion(
            &req,
            PrivacyShieldMode::Redact,
            &req_id,
            &cancel,
            |ev| match ev {
                ChatStreamEvent::Meta(m) => captured_meta = Some(m),
                ChatStreamEvent::ContentDelta(c) => streamed_text.push_str(&c),
                ChatStreamEvent::ReasoningDelta(r) => streamed_reasoning.push_str(&r),
                ChatStreamEvent::Usage(u) => captured_usage = Some(u),
                _ => {}
            },
        )
        .await
        .expect("live streaming completion failed");

    println!(
        "[E2E] Streamed reply: {:?} (reasoning len={}, usage={:?})",
        streamed_text.trim(),
        streamed_reasoning.len(),
        captured_usage
    );
    assert!(
        !streamed_text.trim().is_empty() || !streamed_reasoning.trim().is_empty(),
        "expected non-empty live streaming response from NCX"
    );

    // 4. Full live Agent Harness turn with workspace read/write + checkpoint revert!
    let ws = std::env::temp_dir().join(format!("ncx-live-ws-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();
    let demo_file = ws.join("hello.txt");
    fs::write(&demo_file, "status=pending\n").unwrap();

    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp = Arc::new(RwLock::new(McpManager::new(Vec::new(), vault)));
    let approvals = Arc::new(ApprovalBroker::new());
    let session_approved = Arc::new(Mutex::new(HashSet::new()));
    let checkpoints = Arc::new(CheckpointStore::new());

    let mut conv = Conversation::new();
    conv.push_user(
        "Use the write_file tool to update hello.txt so its exact contents are 'status=verified\\n', then reply DONE."
            .to_owned(),
    );

    let turn_id = Uuid::new_v4();
    let sink = Arc::new(LiveAutoApproveSink {
        approvals: Arc::clone(&approvals),
        tools_called: Arc::new(Mutex::new(Vec::new())),
    });

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::clone(&target_model.id),
        supports_system_role: target_model.supports_system_role,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults {
            temperature: 0.0,
            max_tokens: 2048,
            num_ctx: 16_384,
            max_agent_steps: 5,
            reasoning_effort: ncx_core::ReasoningEffort::None,
            privacy_shield: PrivacyShieldMode::Redact,
            ..InferenceDefaults::default()
        },
        workspace_path: Some(ws.clone()),
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: Arc::from(Vec::new()),
        generated_media_dir: ws.join("generated"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let turn_res = run_agent_turn(
        &client,
        &mcp,
        &approvals,
        &session_approved,
        &checkpoints,
        &conv,
        turn_id,
        &cfg,
        &cancel,
        Arc::clone(&sink) as Arc<dyn AgentEventSink>,
    )
    .await
    .expect("live agent harness turn failed");

    let tools_used = sink.tools_called.lock().unwrap().clone();
    println!(
        "[E2E] Agent harness completed: tools={:?}, final_reply={:?}, reasoning_len={}, usage={:?}, files_changed={:?}",
        tools_used,
        turn_res.final_content.trim(),
        turn_res.final_reasoning.len(),
        turn_res.usage,
        turn_res.files_changed
    );

    assert!(
        !tools_used.is_empty(),
        "expected Qwen 4 35B to invoke write_file tool during live agent harness test"
    );
    assert!(
        turn_res
            .files_changed
            .as_ref()
            .is_some_and(|fc| !fc.is_empty()),
        "expected files_changed checkpoint summary after live write_file tool call"
    );
    let reverted = checkpoints.revert_turn(turn_id, &ws).unwrap();
    println!("[E2E] Reverted {reverted} file(s) via CheckpointStore");
    assert_eq!(reverted, 1);
    assert_eq!(fs::read_to_string(&demo_file).unwrap(), "status=pending\n");
    let _ = fs::remove_dir_all(&ws);

    // 5. Usage metering (`GET /v1/usage?days=7`), single-call receipt lookup, & fleet telemetry
    let usage_report = client
        .get_usage(&UsageQuery::Days(7), &cancel)
        .await
        .expect("GET /v1/usage?days=7 failed");
    println!(
        "[E2E] Usage 7d: balance=${:?}, tokens={:?}, cost=${:?}",
        usage_report.balance_usd, usage_report.total_tokens, usage_report.total_cost_usd
    );

    let lookup_id = captured_meta
        .as_ref()
        .map(|m| m.request_id.as_str())
        .unwrap_or(&req_id);
    let receipt = client
        .lookup_receipt(lookup_id, &cancel)
        .await
        .expect("GET /v1/usage?request_id failed");
    println!(
        "[E2E] Receipt lookup ({lookup_id}): billed={}",
        receipt.billed
    );

    let stats = client
        .get_stats_metrics("7d", &cancel)
        .await
        .expect("GET /v1/stats/metrics failed");
    println!("[E2E] Stats metrics fetched (summary={:?})", stats.summary);

    let status = client
        .get_platform_status(&cancel)
        .await
        .expect("GET /api/v1/status failed");
    println!(
        "[E2E] Platform status: {} ({})",
        status.overall.status, status.overall.message
    );
    assert!(!status.overall.status.is_empty());
}
