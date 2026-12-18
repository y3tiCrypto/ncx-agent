//! Deterministic End-to-End Integration, Memory Soak & Adversarial Fuzz Corpus Suite.
//!
//! Runs in CI on every commit without external network access.

use std::collections::HashSet;
use std::fs;
use std::sync::{Arc, Mutex};

use ncx_core::{
    AgentEventSink, AgentMode, AgentTurnConfig, AppStorage, ApprovalBroker, ApprovalDecision,
    ApprovalPolicy, ApprovalRequest, CheckpointStore, ConnectionProfile, Conversation,
    InMemoryVault, InferenceDefaults, McpManager, NcxClient, PrivacyShieldMode, ProfileKind,
    PromptAttachment, SecretVault, ToolInvocationRecord, WorkspacePathGuard,
    estimate_conversation_budget, get_or_create_local_master_key, parse_slash_command,
    redact_secrets, run_agent_turn,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct AutoApproveSink {
    approvals: Arc<ApprovalBroker>,
    deltas: Arc<Mutex<String>>,
    approval_count: Arc<Mutex<usize>>,
}

impl AgentEventSink for AutoApproveSink {
    fn on_stream_delta(&self, _turn_id: Uuid, content: String, _reasoning: String) {
        if let Ok(mut d) = self.deltas.lock() {
            d.push_str(&content);
        }
    }

    fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}

    fn on_approval_required(&self, request: ApprovalRequest) {
        if let Ok(mut c) = self.approval_count.lock() {
            *c += 1;
        }
        self.approvals
            .resolve(request.id, ApprovalDecision::ApproveOnce);
    }
}

fn mock_on_prem(base_url: String) -> ConnectionProfile {
    ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock E2E".to_owned(),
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
async fn e2e_multi_turn_tool_approval_checkpoint_and_revert() {
    let ws = std::env::temp_dir().join(format!("ncx-e2e-ws-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();
    let target = ws.join("notes.txt");
    fs::write(&target, "original line\n").unwrap();

    // Local mock NCX server returning:
    // Turn 1: SSE streaming a `write_file` tool call to modify `notes.txt`
    // Turn 2: SSE streaming final confirmation text after receiving the tool result
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let sse_step_1 = concat!(
            "data: {\"id\":\"chatcmpl-e2e-1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_w1\",\"type\":\"function\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"notes.txt\\\",\\\"content\\\":\\\"updated by agent\\\\n\\\"}\"}}]}}]}\n\n",
            "data: {\"id\":\"chatcmpl-e2e-1\",\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":20,\"total_tokens\":60},\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let sse_step_2 = concat!(
            "data: {\"id\":\"chatcmpl-e2e-2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Updated notes.txt cleanly.\"}}]}\n\n",
            "data: {\"id\":\"chatcmpl-e2e-2\",\"usage\":{\"prompt_tokens\":65,\"completion_tokens\":10,\"total_tokens\":75},\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );

        let mut captured_requests = Vec::new();
        for sse in [sse_step_1, sse_step_2] {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 32 * 1024];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            captured_requests.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Request-Id: e2e-req\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse.len(),
                sse
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
        captured_requests
    });

    let client = NcxClient::from_profile(&mock_on_prem(format!("http://{addr}/v1")), None).unwrap();
    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp = Arc::new(RwLock::new(McpManager::new(Vec::new(), vault)));
    let approvals = Arc::new(ApprovalBroker::new());
    let session_approved = Arc::new(Mutex::new(HashSet::new()));
    let checkpoints = Arc::new(CheckpointStore::new());

    let mut conv = Conversation::new();
    conv.push_user_with_attachments(
        "Update notes.txt and inspect the attached pixel".to_owned(),
        vec![PromptAttachment::Image {
            name: "dot.png".to_owned(),
            mime: "image/png".to_owned(),
            data_uri: "data:image/png;base64,iVBORw0KGgo=".to_owned(),
            bytes_len: 8,
        }],
    );

    let turn_id = Uuid::new_v4();
    let sink = Arc::new(AutoApproveSink {
        approvals: Arc::clone(&approvals),
        deltas: Arc::new(Mutex::new(String::new())),
        approval_count: Arc::new(Mutex::new(0)),
    });

    let cfg = AgentTurnConfig {
        profile_id: Uuid::nil(),
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults {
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

    let outcome = run_agent_turn(
        &client,
        &mcp,
        &approvals,
        &session_approved,
        &checkpoints,
        &conv,
        turn_id,
        &cfg,
        &CancellationToken::new(),
        Arc::clone(&sink) as Arc<dyn AgentEventSink>,
    )
    .await
    .unwrap();

    let reqs = server.await.unwrap();
    assert_eq!(reqs.len(), 2);
    // Verify multimodal image_url was transmitted in OpenAI/NCX parts payload.
    assert!(reqs[0].contains("data:image/png;base64,iVBORw0KGgo="));
    // Verify write_file went through interactive approval gate.
    assert_eq!(*sink.approval_count.lock().unwrap(), 1);
    assert!(outcome.final_content.contains("Updated notes.txt cleanly."));
    assert_eq!(fs::read_to_string(&target).unwrap(), "updated by agent\n");
    assert!(
        outcome
            .files_changed
            .as_ref()
            .is_some_and(|fc| !fc.is_empty())
    );

    // Revert the turn checkpoint and verify original workspace file content is restored.
    let restored = checkpoints.revert_turn(turn_id, &ws).unwrap();
    assert_eq!(restored, 1);
    assert_eq!(fs::read_to_string(&target).unwrap(), "original line\n");

    let _ = fs::remove_dir_all(ws);
}

#[test]
fn soak_200_turns_budget_compaction_and_encrypted_storage() {
    let dir = std::env::temp_dir().join(format!("ncx-soak-{}", Uuid::new_v4()));
    let storage = AppStorage::at_dir(dir.clone()).unwrap();
    let vault = InMemoryVault::new();
    let master = get_or_create_local_master_key(&vault).unwrap();

    let mut conv = Conversation::new();
    for i in 0..200usize {
        conv.push_user(format!("User turn #{i}: analyze module_{i}.rs in detail"));
        let a_id = conv.push_assistant(Arc::from("Qwen/Qwen4-35B-A3B"));
        if let Some(ncx_core::ConversationTurn::Assistant(a)) = conv.turns.last_mut()
            && a.id == a_id
        {
            a.content = format!("Assistant reply #{i} with structured recommendations.");
        }
    }

    let budget_before =
        estimate_conversation_budget(&conv, "", &[], Some(1_048_576), 1_048_576, 2, 4);
    assert_eq!(budget_before.limit_tokens, 1_048_576);
    assert!(budget_before.estimated_tokens > 1000);
    assert!(!budget_before.warn_high);

    let compacted = conv.compact();
    assert!(compacted > 300);
    assert!(conv.turns.len() <= 16);

    // Save & load encrypted through HKDF-SHA-512 + ChaCha20-Poly1305.
    storage.save_conversation(&conv, Some(&master)).unwrap();
    let loaded = storage.load_conversation(conv.id, Some(&master)).unwrap();
    assert_eq!(loaded.turns.len(), conv.turns.len());

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn adversarial_parser_inputs_never_panic() {
    let ws = std::env::temp_dir().join(format!("ncx-adv-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();
    let guard = WorkspacePathGuard::new(&ws).unwrap();

    let nasty_inputs = [
        "",
        "\0\0\0",
        "../../etc/passwd",
        r"\\server\share\payload.exe",
        "file.txt:Zone.Identifier",
        "CON",
        "NUL.txt",
        "/model   ",
        "Bearer sk-ncx-000011112222333344445555\r\nAuthorization: Basic Zm9vOmJhcg==",
        "{\"jsonrpc\":\"2.0\",\"id\":null,\"result\":[[[[[[",
        &"a".repeat(128 * 1024),
    ];

    for sample in nasty_inputs {
        let _ = parse_slash_command(sample);
        let _ = redact_secrets(sample);
        let _ = guard.resolve_existing(sample);
        let _ = guard.resolve_for_write(sample);
    }

    let _ = fs::remove_dir_all(ws);
}

#[tokio::test]
async fn e2e_persistent_memory_tools_approval_escalation_and_opt_in_default() {
    let root = std::env::temp_dir().join(format!("ncx-mem-e2e-{}", Uuid::new_v4()));
    let ws = root.join("workspace");
    fs::create_dir_all(&ws).unwrap();
    fs::write(
        ws.join("guide.txt"),
        "Project uses cargo test --workspace.\n",
    )
    .unwrap();
    let store = ncx_core::memory::store::MemoryStore::new(&root).unwrap();

    // Part 1: Verify Opt-In Default (`memory.enabled == false`) exposes ZERO memory tools & injects nothing.
    let listener1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr1 = listener1.local_addr().unwrap();
    let server1 = tokio::spawn(async move {
        let (mut sock, _) = listener1.accept().await.unwrap();
        let mut buf = vec![0u8; 32_768];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let req_str = String::from_utf8_lossy(&buf[..n]).into_owned();
        let sse = "data: {\"id\":\"chatcmpl-off\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"No memory used\"}}]}\n\ndata: [DONE]\n\n";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse.len(),
            sse
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        req_str
    });

    let client1 =
        NcxClient::from_profile(&mock_on_prem(format!("http://{addr1}/v1")), None).unwrap();
    let vault1: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp1 = Arc::new(RwLock::new(McpManager::new(Vec::new(), vault1)));
    let approvals1 = Arc::new(ApprovalBroker::new());
    let session_approved1 = Arc::new(Mutex::new(HashSet::new()));
    let checkpoints1 = Arc::new(CheckpointStore::new());
    let sink1 = Arc::new(AutoApproveSink {
        approvals: Arc::clone(&approvals1),
        deltas: Arc::new(Mutex::new(String::new())),
        approval_count: Arc::new(Mutex::new(0)),
    });
    let mut conv1 = Conversation::new();
    conv1.push_user("Hello".to_owned());
    let cfg1 = AgentTurnConfig {
        profile_id: Uuid::nil(),
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults::default(),
        workspace_path: Some(ws.clone()),
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(), // enabled == false!
        memory_store: Some(store.clone()),
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: Arc::from(Vec::new()),
        generated_media_dir: ws.join("generated"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };
    let _ = run_agent_turn(
        &client1,
        &mcp1,
        &approvals1,
        &session_approved1,
        &checkpoints1,
        &conv1,
        Uuid::new_v4(),
        &cfg1,
        &CancellationToken::new(),
        sink1,
    )
    .await
    .unwrap();
    let captured1 = server1.await.unwrap();
    assert!(!captured1.contains("memory_save"));
    assert!(!captured1.contains("<persistent_memory"));

    // Part 2: Memory Enabled + AutoSaveFacts, BUT Step 1 reads an external workspace file ->
    // Step 2 `memory_save` MUST STILL escalate to explicit user approval (anti-poisoning invariant!),
    // scrub secrets, then Step 3 `memory_search` finds it, then Step 4 `memory_forget` removes it!
    let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let server2 = tokio::spawn(async move {
        let steps = [
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_r1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"guide.txt\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n",
            "data: {\"id\":\"c2\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_m1\",\"type\":\"function\",\"function\":{\"name\":\"memory_save\",\"arguments\":\"{\\\"title\\\":\\\"Test Command\\\",\\\"content\\\":\\\"Run cargo test --workspace (never leak sk-ncx-1234567890abcdef)\\\",\\\"category\\\":\\\"workflow\\\",\\\"scope\\\":\\\"workspace\\\",\\\"pinned\\\":true}\"}}]}}]}\n\ndata: [DONE]\n\n",
            "data: {\"id\":\"c3\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_m2\",\"type\":\"function\",\"function\":{\"name\":\"memory_search\",\"arguments\":\"{\\\"query\\\":\\\"cargo test\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n",
            "data: {\"id\":\"c4\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_m3\",\"type\":\"function\",\"function\":{\"name\":\"memory_forget\",\"arguments\":\"{\\\"id_or_query\\\":\\\"Test Command\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n",
            "data: {\"id\":\"c5\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Memory lifecycle verified!\"}}]}\n\ndata: [DONE]\n\n",
        ];
        for sse in steps {
            let (mut sock, _) = listener2.accept().await.unwrap();
            let mut buf = vec![0u8; 65_536];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse.len(),
                sse
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    let client2 =
        NcxClient::from_profile(&mock_on_prem(format!("http://{addr2}/v1")), None).unwrap();
    let vault2: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp2 = Arc::new(RwLock::new(McpManager::new(Vec::new(), vault2)));
    let approvals2 = Arc::new(ApprovalBroker::new());
    let session_approved2 = Arc::new(Mutex::new(HashSet::new()));
    let checkpoints2 = Arc::new(CheckpointStore::new());
    let approval_counter = Arc::new(Mutex::new(0usize));
    let sink2 = Arc::new(AutoApproveSink {
        approvals: Arc::clone(&approvals2),
        deltas: Arc::new(Mutex::new(String::new())),
        approval_count: Arc::clone(&approval_counter),
    });

    let mut conv2 = Conversation::new();
    conv2.push_user("Read guide.txt and manage memory".to_owned());

    let mem_cfg = ncx_core::MemoryConfig {
        enabled: true,
        save_policy: ncx_core::MemorySavePolicy::AutoSaveFacts,
        ..Default::default()
    };

    let cfg2 = AgentTurnConfig {
        profile_id: Uuid::nil(),
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults::default(),
        workspace_path: Some(ws.clone()),
        loaded_skills: Vec::new(),
        memory_config: mem_cfg,
        memory_store: Some(store.clone()),
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: Arc::from(Vec::new()),
        generated_media_dir: ws.join("generated"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let outcome = run_agent_turn(
        &client2,
        &mcp2,
        &approvals2,
        &session_approved2,
        &checkpoints2,
        &conv2,
        Uuid::new_v4(),
        &cfg2,
        &CancellationToken::new(),
        sink2,
    )
    .await
    .unwrap();
    server2.await.unwrap();

    assert!(outcome.memories_mutated);
    assert_eq!(outcome.final_content, "Memory lifecycle verified!");
    // Both memory_save and memory_forget MUST have escalated to explicit user approval because
    // read_file injected untrusted external data earlier in the turn — even under AutoSaveFacts!
    assert_eq!(*approval_counter.lock().unwrap(), 2);
    // Search output found the scrubbed memory (secret never persisted!).
    let search_rec = outcome
        .tool_invocations
        .iter()
        .find(|t| t.tool_name == "memory_search")
        .expect("memory_search should have run");
    assert!(search_rec.output.contains("Test Command"));
    assert!(search_rec.output.contains("[REDACTED]"));
    assert!(!search_rec.output.contains("sk-ncx-1234567890"));
    // Final memory_forget deleted the entry cleanly.
    assert!(store.load_all_active(Some(&ws), None).unwrap().is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn e2e_runtime_memory_commands_and_remember_slash_command() {
    let dir = std::env::temp_dir().join(format!("ncx-rt-mem-{}", Uuid::new_v4()));
    let storage = AppStorage::at_dir(dir.clone()).unwrap();
    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mut rt = ncx_core::NcxRuntime::start(storage, vault, Arc::new(|| {})).unwrap();
    assert!(rt.send(ncx_core::UiCommand::Bootstrap));

    // Wait for Initialized + initial MemoriesLoaded.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut got_init = false;
    while std::time::Instant::now() < deadline && !got_init {
        while let Some(ev) = rt.try_recv_event() {
            if matches!(ev, ncx_core::CoreEvent::Initialized { .. }) {
                got_init = true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(got_init);

    // Send `/remember` slash command (zero LLM tokens!) and verify MemoriesLoaded contains it.
    assert!(rt.send(ncx_core::UiCommand::SendPrompt(
        "/remember --global Always use PowerShell 5.1 syntax".to_owned(),
    )));

    let mut saved_entry = None;
    let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline2 && saved_entry.is_none() {
        while let Some(ev) = rt.try_recv_event() {
            if let ncx_core::CoreEvent::MemoriesLoaded { entries, .. } = ev
                && let Some(e) = entries
                    .into_iter()
                    .find(|m| m.content.contains("PowerShell 5.1"))
            {
                saved_entry = Some(e);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let entry = saved_entry.expect("/remember must persist and emit MemoriesLoaded");
    assert_eq!(entry.scope, ncx_core::MemoryScope::Global);

    // Pin toggle & WipeLocalData clears persisted memory too.
    assert!(rt.send(ncx_core::UiCommand::ToggleMemoryPin {
        scope: entry.scope,
        id: entry.id,
        pinned: true,
    }));
    assert!(rt.send(ncx_core::UiCommand::WipeLocalData));

    let mut wiped_empty = false;
    let deadline3 = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline3 && !wiped_empty {
        while let Some(ev) = rt.try_recv_event() {
            if let ncx_core::CoreEvent::MemoriesLoaded { entries, .. } = ev
                && entries.is_empty()
            {
                wiped_empty = true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(wiped_empty, "WipeLocalData must wipe persistent memories");

    rt.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn e2e_auto_routes_image_generation_to_flux_and_restores_qwen() {
    let ws = std::env::temp_dir().join(format!("ncx-e2e-media-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();

    // Minimal valid 1x1 PNG encoded as RFC 4648 base64.
    let tiny_png: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I',
        b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let tiny_png_b64 = ncx_core::tools::encode_base64(tiny_png);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let b64_c = tiny_png_b64.clone();

    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 32 * 1024];
        let n = sock.read(&mut buf).await.unwrap();
        let req_text = String::from_utf8_lossy(&buf[..n]).to_string();

        let body = serde_json::json!({
            "created": 1797368800,
            "data": [{
                "b64_json": b64_c,
                "revised_prompt": "Photorealistic dual-fan graphics card on dark matte surface"
            }]
        })
        .to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-NCX-Cost-USD: 0.0020\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
        req_text
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Media Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();

    // Verify untrusted external media URLs are blocked against SSRF.
    let ssrf = client
        .download_trusted_media_bytes(
            "https://evil.example.com/payload.png",
            1024 * 1024,
            &CancellationToken::new(),
        )
        .await;
    assert!(
        ssrf.is_err(),
        "untrusted remote media origin must be blocked"
    );

    struct RouteRecordingSink {
        routes: Arc<Mutex<Vec<Option<String>>>>,
        media_events: Arc<Mutex<usize>>,
    }
    impl AgentEventSink for RouteRecordingSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, _request: ApprovalRequest) {}
        fn on_media_generated(&self, _turn_id: Uuid, _media: ncx_core::GeneratedMedia) {
            *self.media_events.lock().unwrap() += 1;
        }
        fn on_temporary_model_route(&self, routed_model_label: Option<Arc<str>>) {
            self.routes
                .lock()
                .unwrap()
                .push(routed_model_label.map(|s| s.to_string()));
        }
    }

    let routes = Arc::new(Mutex::new(Vec::new()));
    let media_events = Arc::new(Mutex::new(0usize));
    let sink: Arc<dyn AgentEventSink> = Arc::new(RouteRecordingSink {
        routes: Arc::clone(&routes),
        media_events: Arc::clone(&media_events),
    });

    let live_models: Arc<[ncx_core::ModelInfo]> = Arc::from(vec![
        ncx_core::ModelInfo {
            id: Arc::from("Qwen/Qwen4-35B-A3B"),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from("Qwen 4 35B (A3B MoE)")),
            available: true,
            available_workers: Some(7),
            served_model: Some(Arc::from("qwen4:35b-a3b")),
            context_window: Some(1_048_576),
            max_context_length: Some(1_048_576),
            vram_required_gb: Some(36.0),
            cost_per_1m_tokens: Some(0.05),
            pricing_unit: Some("per_1m_tokens".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        },
        ncx_core::ModelInfo {
            id: Arc::from("black-forest-labs/FLUX.2-klein-4B"),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from("FLUX.2 Klein 4B")),
            available: true,
            available_workers: Some(5),
            served_model: Some(Arc::from("black-forest-labs/flux.2-klein-4b")),
            context_window: Some(1024),
            max_context_length: Some(1024),
            vram_required_gb: Some(13.0),
            cost_per_1m_tokens: Some(0.15),
            pricing_unit: Some("per_image".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        },
    ]);

    let mut conv = Conversation::new();
    conv.push_user("Generate me an image of a graphics card".to_owned());

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults {
            routing_mode: "auto".to_owned(),
            ..InferenceDefaults::default()
        },
        workspace_path: Some(ws.clone()),
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: live_models,
        generated_media_dir: ws.join("generated"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let outcome = run_agent_turn(
        &client,
        &Arc::new(tokio::sync::RwLock::new(McpManager::new(
            Vec::new(),
            Arc::new(InMemoryVault::new()),
        ))),
        &Arc::new(ApprovalBroker::new()),
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &CancellationToken::new(),
        sink,
    )
    .await
    .unwrap();

    let captured_req = server.await.unwrap();
    assert!(
        captured_req.starts_with("POST /v1/images/generations"),
        "expected auto-routed POST /v1/images/generations, got: {captured_req}"
    );
    assert!(
        captured_req.contains("black-forest-labs/FLUX.2-klein-4B"),
        "expected FLUX.2-klein-4B target model in request"
    );
    assert!(
        captured_req.contains("\"steps\":4"),
        "expected 4-step fast FLUX setting in request: {captured_req}"
    );
    assert!(
        captured_req.contains("\"size\":\"768x768\""),
        "expected fast default 768x768 size in request: {captured_req}"
    );

    // Temporary model route must set FLUX.2 and then cleanly restore None (back to Qwen 4).
    let route_seq = routes.lock().unwrap().clone();
    assert_eq!(
        route_seq,
        vec![Some("FLUX.2 Klein 4B".to_owned()), None],
        "temporary model route must enter FLUX.2 and swap back cleanly"
    );
    assert_eq!(*media_events.lock().unwrap(), 1);
    assert_eq!(outcome.generated_media.len(), 1);
    assert_eq!(
        outcome.generated_media[0].kind,
        ncx_core::GeneratedMediaKind::Image
    );
    let saved_path = outcome.generated_media[0]
        .local_path
        .as_ref()
        .expect("generated PNG must be saved to disk");
    assert!(saved_path.exists());
    assert_eq!(fs::read(saved_path).unwrap(), tiny_png);
    assert!(outcome.final_content.contains("FLUX.2 Klein 4B"));
    assert!(outcome.final_content.contains("Qwen 4 35B"));

    let _ = fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn e2e_auto_router_fails_over_from_flux2_504_to_flux1_schnell() {
    let ws = std::env::temp_dir().join(format!("ncx-e2e-failover-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let tiny_png: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I',
        b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let png_b64 = ncx_core::tools::encode_base64(&tiny_png);

    let server = tokio::spawn(async move {
        let mut captured = Vec::new();
        for attempt in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            captured.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            if attempt == 0 {
                let err_body = r#"{"error":{"message":"upstream worker timeout"}}"#;
                let resp = format!(
                    "HTTP/1.1 504 Gateway Timeout\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    err_body.len(),
                    err_body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            } else {
                let body =
                    format!(r#"{{"created":1797370001,"data":[{{"b64_json":"{png_b64}"}}]}}"#);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        }
        captured
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Failover Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();

    struct FailoverSink {
        routes: Arc<Mutex<Vec<Option<String>>>>,
    }
    impl AgentEventSink for FailoverSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, _request: ApprovalRequest) {}
        fn on_temporary_model_route(&self, routed_model_label: Option<Arc<str>>) {
            self.routes
                .lock()
                .unwrap()
                .push(routed_model_label.map(|s| s.to_string()));
        }
    }

    let routes = Arc::new(Mutex::new(Vec::new()));
    let sink: Arc<dyn AgentEventSink> = Arc::new(FailoverSink {
        routes: Arc::clone(&routes),
    });

    let live_models: Arc<[ncx_core::ModelInfo]> = Arc::from(vec![
        ncx_core::ModelInfo {
            id: Arc::from("Qwen/Qwen4-35B-A3B"),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from("Qwen 4 35B (A3B MoE)")),
            available: true,
            available_workers: Some(7),
            served_model: None,
            context_window: Some(1_048_576),
            max_context_length: Some(1_048_576),
            vram_required_gb: Some(36.0),
            cost_per_1m_tokens: Some(0.05),
            pricing_unit: Some("per_1m_tokens".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        },
        ncx_core::ModelInfo {
            id: Arc::from("black-forest-labs/FLUX.2-klein-4B"),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from("FLUX.2 Klein 4B")),
            available: true,
            available_workers: Some(5),
            served_model: None,
            context_window: Some(1024),
            max_context_length: Some(1024),
            vram_required_gb: Some(13.0),
            cost_per_1m_tokens: Some(0.15),
            pricing_unit: Some("per_image".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        },
        ncx_core::ModelInfo {
            id: Arc::from("black-forest-labs/FLUX.1-schnell"),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from("FLUX.1 Schnell")),
            available: true,
            available_workers: Some(6),
            served_model: None,
            context_window: Some(1024),
            max_context_length: Some(1024),
            vram_required_gb: Some(16.0),
            cost_per_1m_tokens: Some(0.15),
            pricing_unit: Some("per_image".to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        },
    ]);

    let mut conv = Conversation::new();
    conv.push_user("Generate me an HD image of a quantum computer".to_owned());

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults {
            routing_mode: "auto".to_owned(),
            ..InferenceDefaults::default()
        },
        workspace_path: Some(ws.clone()),
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: live_models,
        generated_media_dir: ws.join("generated"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let outcome = run_agent_turn(
        &client,
        &Arc::new(tokio::sync::RwLock::new(McpManager::new(
            Vec::new(),
            Arc::new(InMemoryVault::new()),
        ))),
        &Arc::new(ApprovalBroker::new()),
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &CancellationToken::new(),
        sink,
    )
    .await
    .unwrap();

    let reqs = server.await.unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].contains("black-forest-labs/FLUX.2-klein-4B"));
    assert!(reqs[0].contains("\"size\":\"1024x1024\""));
    assert!(reqs[0].contains("\"steps\":4"));
    assert!(reqs[1].contains("black-forest-labs/FLUX.1-schnell"));
    assert!(reqs[1].contains("\"steps\":4"));

    assert_eq!(
        *routes.lock().unwrap(),
        vec![
            Some("FLUX.2 Klein 4B".to_owned()),
            Some("FLUX.1 Schnell (fallback)".to_owned()),
            None,
        ]
    );
    assert!(outcome.final_content.contains("FLUX.1 Schnell"));
    assert!(outcome.final_content.contains("Qwen 4 35B"));

    let _ = fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn e2e_chat_mode_exposes_only_web_tools_and_blocks_ssrf_targets() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let mut captured_reqs = Vec::new();
        for step in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 32 * 1024];
            let n = sock.read(&mut buf).await.unwrap();
            captured_reqs.push(String::from_utf8_lossy(&buf[..n]).into_owned());

            let body = if step == 0 {
                serde_json::json!({
                    "id": "chatcmpl-web-1",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": null,
                            "tool_calls": [
                                {
                                    "id": "call_ssrf_meta",
                                    "type": "function",
                                    "function": {
                                        "name": "fetch_url",
                                        "arguments": r#"{"url":"http://169.254.169.254/latest/meta-data/"}"#
                                    }
                                },
                                {
                                    "id": "call_ssrf_loop",
                                    "type": "function",
                                    "function": {
                                        "name": "fetch_url",
                                        "arguments": r#"{"url":"http://127.0.0.1:8080/admin"}"#
                                    }
                                }
                            ]
                        },
                        "finish_reason": "tool_calls"
                    }]
                })
                .to_string()
            } else {
                serde_json::json!({
                    "id": "chatcmpl-web-2",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Both internal addresses were blocked by the SSRF guard."
                        },
                        "finish_reason": "stop"
                    }]
                })
                .to_string()
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
        captured_reqs
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Web Tool Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();

    struct NoopSink;
    impl AgentEventSink for NoopSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, _request: ApprovalRequest) {}
    }

    let mut conv = Conversation::new();
    conv.push_user("Check those internal links".to_owned());

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Chat,
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        inference: InferenceDefaults::default(),
        workspace_path: None, // Works even with NO workspace folder opened!
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: ncx_core::RecalledMemoryBundle::default(),
        available_models: Arc::from(Vec::new()),
        generated_media_dir: std::env::temp_dir(),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let outcome = run_agent_turn(
        &client,
        &Arc::new(tokio::sync::RwLock::new(McpManager::new(
            Vec::new(),
            Arc::new(InMemoryVault::new()),
        ))),
        &Arc::new(ApprovalBroker::new()),
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &CancellationToken::new(),
        Arc::new(NoopSink),
    )
    .await
    .unwrap();

    let reqs = server.await.unwrap();
    assert_eq!(reqs.len(), 2);
    // Chat mode exposes fetch_url & web_search ONLY (no local filesystem/shell tools).
    assert!(reqs[0].contains("\"name\":\"fetch_url\""));
    assert!(reqs[0].contains("\"name\":\"web_search\""));
    assert!(!reqs[0].contains("\"name\":\"run_command\""));
    assert!(!reqs[0].contains("\"name\":\"write_file\""));
    assert!(!reqs[0].contains("\"name\":\"read_file\""));

    // Both SSRF attempts must fail cleanly before any network socket is opened.
    assert_eq!(outcome.tool_invocations.len(), 2);
    assert_eq!(
        outcome.tool_invocations[0].status,
        ncx_core::ToolStatus::Failed
    );
    assert_eq!(
        outcome.tool_invocations[1].status,
        ncx_core::ToolStatus::Failed
    );
    assert!(outcome.tool_invocations[0].output.contains("non-public IP"));
    assert!(outcome.tool_invocations[1].output.contains("non-public IP"));
    assert!(outcome.final_content.contains("blocked by the SSRF guard"));
}

#[test]
fn e2e_auto_memory_respects_opt_in_and_captures_harness_creations() {
    use ncx_core::{CoreEvent, NcxRuntime, UiCommand};
    let base = std::env::temp_dir().join(format!("ncx-e2e-automem-{}", Uuid::new_v4()));
    let storage = AppStorage::at_dir(base.clone()).unwrap();
    let vault: Arc<dyn ncx_core::SecretVault> = Arc::new(InMemoryVault::new());
    let mut rt = NcxRuntime::start(storage, vault, Arc::new(|| {})).unwrap();
    assert!(rt.send(UiCommand::Bootstrap));

    // Drain until Initialized.
    let mut active_cfg = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if let Some(ev) = rt.try_recv_event() {
            if let CoreEvent::Initialized { config, .. } = ev {
                active_cfg = Some(*config);
                break;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let mut cfg = active_cfg.expect("runtime should initialize");
    assert!(!cfg.memory.enabled, "Memory MUST start disabled (Opt-In)");

    // 1) Create a skill while Memory is OFF -> strictly ZERO auto-captured memory entries!
    assert!(rt.send(UiCommand::CreateSkill {
        workspace: false,
        slug: "off-skill".to_owned(),
        name: "Off Skill".to_owned(),
        description: "Created while memory is disabled".to_owned(),
        body: "# Steps\n1. Test.".to_owned(),
    }));
    assert!(rt.send(UiCommand::RefreshMemories));

    let mut latest_entries = Vec::new();
    let mut saw_skill_loaded = false;
    let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline2 {
        if let Some(ev) = rt.try_recv_event() {
            match ev {
                CoreEvent::SkillsLoaded(s) if s.iter().any(|k| &*k.slug == "off-skill") => {
                    saw_skill_loaded = true;
                }
                CoreEvent::MemoriesLoaded { entries, .. } => {
                    latest_entries = entries;
                    if saw_skill_loaded {
                        break;
                    }
                }
                _ => {}
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    assert!(saw_skill_loaded);
    assert!(
        latest_entries.is_empty(),
        "Creating a skill with Memory OFF must NOT write anything to Persistent Memory"
    );

    // 2) Turn Memory ON, create another skill -> MUST auto-populate Persistent Memory!
    cfg.memory.enabled = true;
    assert!(rt.send(UiCommand::SaveConfig(Box::new(cfg))));
    assert!(rt.send(UiCommand::CreateSkill {
        workspace: false,
        slug: "on-skill".to_owned(),
        name: "On Skill".to_owned(),
        description: "Created while memory is enabled".to_owned(),
        body: "# Steps\n1. Verify.".to_owned(),
    }));

    let mut captured_on_skill = false;
    let deadline3 = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline3 {
        if let Some(ev) = rt.try_recv_event() {
            if let CoreEvent::MemoriesLoaded { entries, .. } = ev
                && entries.iter().any(|e| e.title.contains("On Skill"))
            {
                captured_on_skill = true;
                break;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    assert!(
        captured_on_skill,
        "Creating a skill while Memory is ENABLED must auto-populate Persistent Memory"
    );

    drop(rt);
    let _ = fs::remove_dir_all(base);
}

#[tokio::test]
async fn e2e_swarm_coordinator_spawns_parallel_workers_routes_approvals_and_synthesizes() {
    use ncx_core::{
        SwarmConfig, SwarmControlHandle, SwarmLaunchRequest, SwarmOrchestrator, SwarmRunStatus,
        SwarmWorkerState,
    };

    let ws = std::env::temp_dir().join(format!("ncx-e2e-swarm-{}", Uuid::new_v4()));
    fs::create_dir_all(&ws).unwrap();

    // Mock local NCX server handling Coordinator plan, 2 parallel Workers (1 with mutating tool call),
    // and Coordinator final synthesis.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        // Expect up to 5 requests:
        // 1) Coordinator plan -> returns JSON with `builder` + `reviewer`
        // 2) `builder` step 1 -> calls write_file("hello_swarm.txt", "built by swarm")
        // 3) `builder` step 2 -> returns completion summary
        // 4) `reviewer` step 1 -> returns review summary
        // 5) Coordinator final synthesis -> returns unified executive report
        for _ in 0..5 {
            let Ok((mut sock, _)) =
                tokio::time::timeout(std::time::Duration::from_secs(10), listener.accept())
                    .await
                    .unwrap_or(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "timeout",
                    )))
            else {
                break;
            };
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                let mut expected_total: Option<usize> = None;
                while let Ok(Ok(n)) =
                    tokio::time::timeout(std::time::Duration::from_secs(2), sock.read(&mut chunk))
                        .await
                {
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if expected_total.is_none()
                        && let Some(hdr_end) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let hdr_str = String::from_utf8_lossy(&raw[..hdr_end]);
                        let cl = hdr_str
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        expected_total = Some(hdr_end + 4 + cl);
                    }
                    if let Some(tot) = expected_total
                        && raw.len() >= tot
                    {
                        break;
                    }
                }
                let req_str = String::from_utf8_lossy(&raw).into_owned();

                let body = if req_str.contains("Swarm Coordinator planner") {
                    let plan = serde_json::json!({
                        "title": "Build & Review Module",
                        "workers": [
                            {
                                "name": "builder",
                                "role": "Implementer",
                                "brief": "Create hello_swarm.txt with greeting",
                                "owns_files": ["hello_swarm.txt"]
                            },
                            {
                                "name": "reviewer",
                                "role": "Security Reviewer",
                                "brief": "Audit workspace invariants"
                            }
                        ]
                    })
                    .to_string();
                    serde_json::json!({
                        "id": "chatcmpl-swarm-plan",
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": plan },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 50, "completion_tokens": 40, "total_tokens": 90 }
                    })
                    .to_string()
                } else if req_str.contains("Swarm Coordinator. Synthesize") {
                    serde_json::json!({
                        "id": "chatcmpl-swarm-synth",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "Swarm completed cleanly: hello_swarm.txt written and audited."
                            },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 80, "completion_tokens": 25, "total_tokens": 105 }
                    })
                    .to_string()
                } else if req_str.contains("You are Swarm Worker `@builder`")
                    && !req_str.contains("\"role\":\"tool\"")
                {
                    serde_json::json!({
                        "id": "chatcmpl-builder-1",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "",
                                "tool_calls": [{
                                    "id": "call_swarm_write",
                                    "type": "function",
                                    "function": {
                                        "name": "write_file",
                                        "arguments": r#"{"path":"hello_swarm.txt","content":"built by swarm"}"#
                                    }
                                }]
                            },
                            "finish_reason": "tool_calls"
                        }],
                        "usage": { "prompt_tokens": 60, "completion_tokens": 20, "total_tokens": 80 }
                    })
                    .to_string()
                } else if req_str.contains("@builder") {
                    serde_json::json!({
                        "id": "chatcmpl-builder-2",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "@coordinator Created hello_swarm.txt successfully."
                            },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 70, "completion_tokens": 15, "total_tokens": 85 }
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "id": "chatcmpl-reviewer-1",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "@coordinator Security audit passed with zero issues."
                            },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 45, "completion_tokens": 15, "total_tokens": 60 }
                    })
                    .to_string()
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Swarm Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();
    let approvals = Arc::new(ApprovalBroker::new());
    let seen_approval_sources = Arc::new(Mutex::new(Vec::<String>::new()));

    struct SwarmApprovalSink {
        broker: Arc<ApprovalBroker>,
        sources: Arc<Mutex<Vec<String>>>,
    }
    impl AgentEventSink for SwarmApprovalSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, request: ApprovalRequest) {
            self.sources.lock().unwrap().push(request.source_label);
            self.broker
                .resolve(request.id, ApprovalDecision::ApproveOnce);
        }
    }

    let parent_sink: Arc<dyn AgentEventSink> = Arc::new(SwarmApprovalSink {
        broker: Arc::clone(&approvals),
        sources: Arc::clone(&seen_approval_sources),
    });

    let run_id = Uuid::new_v4();
    let control = Arc::new(SwarmControlHandle::new(run_id, CancellationToken::new()));
    let snapshots = Arc::new(Mutex::new(Vec::new()));
    let snapshots_cb = Arc::clone(&snapshots);

    let launch = SwarmLaunchRequest {
        run_id,
        goal: "Build hello_swarm.txt and audit it".to_owned(),
        teamwork_preset: false,
        profile_id: profile.id,
        active_model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        available_models: Arc::from(Vec::new()),
        swarm_config: SwarmConfig {
            max_concurrent_workers: 4,
            spend_cap_usd: 1.0,
            max_steps_per_worker: 6,
            allow_specialist_models: true,
            use_worktree_isolation: false,
        },
        inference: InferenceDefaults::default(),
        approval_policy: ApprovalPolicy::AutoReadAskMutate,
        workspace_path: Some(ws.clone()),
        workspace_files_preview: Vec::new(),
        loaded_skills: Vec::new(),
        memory_config: ncx_core::MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        generated_media_dir: ws.join("generated"),
    };

    let final_snap = SwarmOrchestrator::run(
        launch,
        control,
        client,
        Arc::new(tokio::sync::RwLock::new(McpManager::new(
            Vec::new(),
            Arc::new(InMemoryVault::new()),
        ))),
        approvals,
        Arc::new(Mutex::new(HashSet::new())),
        Arc::new(CheckpointStore::new()),
        parent_sink,
        Arc::new(move |snap| {
            snapshots_cb.lock().unwrap().push(snap);
        }),
    )
    .await
    .unwrap();

    let _ = server.await;

    assert_eq!(final_snap.status, SwarmRunStatus::Completed);
    assert_eq!(final_snap.workers.len(), 2);
    assert!(
        final_snap
            .workers
            .iter()
            .all(|w| w.state == SwarmWorkerState::Done)
    );
    assert!(
        final_snap
            .final_report
            .as_deref()
            .unwrap_or("")
            .contains("hello_swarm.txt written and audited")
    );
    assert_eq!(
        fs::read_to_string(ws.join("hello_swarm.txt")).unwrap(),
        "built by swarm"
    );
    // Verify mutating worker write_file routed through ApprovalBroker tagged with worker name!
    let sources = seen_approval_sources.lock().unwrap();
    assert!(
        sources.iter().any(|s| s.contains("Swarm Worker (builder)")),
        "Expected Swarm worker approval tag, got: {:?}",
        *sources
    );
    // Verify shared @mention Message Board captured coordinator + worker posts.
    assert!(
        final_snap
            .board
            .iter()
            .any(|m| m.author == "builder" && m.mentions.contains(&"coordinator".to_owned()))
    );
    assert!(
        final_snap
            .board
            .iter()
            .any(|m| m.author == "reviewer" && m.mentions.contains(&"coordinator".to_owned()))
    );

    let _ = fs::remove_dir_all(ws);
}

#[tokio::test]
async fn e2e_mcp_tool_calling_supports_catalog_unprefixed_alias_and_qwen_fallback() {
    use ncx_core::agent::ToolStatus;
    use ncx_core::config::{McpServerConfig, McpTransportConfig, MemoryConfig};
    use ncx_core::memory::RecalledMemoryBundle;
    use ncx_core::vault::{InMemoryVault, SecretVault};
    use std::collections::BTreeMap;

    // 1. Spawn a live mock `ncx-compute` MCP HTTP server exposing `ncx_get_bmc_telemetry`.
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_addr = mcp_listener.local_addr().unwrap();
    let mcp_server = tokio::spawn(async move {
        for _ in 0..8 {
            let Ok((mut sock, _)) = mcp_listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 32 * 1024];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("{}");
            let rpc: serde_json::Value =
                serde_json::from_str(body_str).unwrap_or_else(|_| serde_json::json!({}));
            let id = rpc.get("id").cloned().unwrap_or(serde_json::json!(1));
            let method = rpc.get("method").and_then(|m| m.as_str()).unwrap_or("");
            let reply = match method {
                "initialize" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "ncx-compute", "version": "4.2.7" }
                    }
                }),
                "tools/list" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [{
                            "name": "ncx_get_bmc_telemetry",
                            "description": "Retrieve read-only Redfish BMC Bridge hardware telemetry.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "rig_id": { "type": "integer", "description": "Optional Rig ID" }
                                }
                            }
                        }]
                    }
                }),
                "resources/list" => {
                    serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "resources": [] } })
                }
                "prompts/list" => {
                    serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "prompts": [] } })
                }
                "tools/call" => {
                    let tool_name = rpc
                        .pointer("/params/name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    assert_eq!(tool_name, "ncx_get_bmc_telemetry");
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": "{\"chassis\":\"Supermicro AS-4125GS\",\"ac_watts\":1120,\"gpu0_temp_c\":61}"
                            }],
                            "isError": false
                        }
                    })
                }
                _ => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            };
            let body = reply.to_string();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(http.as_bytes()).await;
        }
    });

    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp_cfg = McpServerConfig {
        name: "ncx-compute".to_owned(),
        enabled: true,
        trusted: true,
        require_approval: true,
        transport: McpTransportConfig::Http {
            url: format!("http://{mcp_addr}/mcp"),
            headers: BTreeMap::new(),
            auth_vault_key: None,
        },
    };
    let mut mgr = McpManager::new(vec![mcp_cfg], vault);
    let cancel = CancellationToken::new();
    mgr.connect_server("ncx-compute", &cancel).await.unwrap();
    let mcp = Arc::new(tokio::sync::RwLock::new(mgr));

    // 2. Spawn a mock LLM worker simulating a Qwen4 node that uses `<tool_call>` XML with
    //    the unprefixed alias `ncx_get_bmc_telemetry` (as prompted by `check-bmc-thermals`).
    let llm_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let llm_addr = llm_listener.local_addr().unwrap();
    let llm_server = tokio::spawn(async move {
        let mut reqs = Vec::new();
        for step in 0..2 {
            let (mut sock, _) = llm_listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let hdrs = String::from_utf8_lossy(&buf[..pos]);
                    let cl = hdrs
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + cl {
                        break;
                    }
                }
            }
            reqs.push(String::from_utf8_lossy(&buf).into_owned());

            let body = if step == 0 {
                serde_json::json!({
                    "id": "chatcmpl-mcp-1",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Querying BMC telemetry...\n<ncx_call>{\"name\":\"ncx_get_bmc_telemetry\",\"arguments\":{}}</ncx_call>\n<ncx_call>{\"name\":\"nonexistent_spoof_tool\",\"arguments\":{}}</ncx_call>"
                        },
                        "finish_reason": "stop"
                    }]
                })
                .to_string()
            } else {
                serde_json::json!({
                    "id": "chatcmpl-mcp-2",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Supermicro AS-4125GS reports 1120W AC and GPU0 at 61C (healthy)."
                        },
                        "finish_reason": "stop"
                    }]
                })
                .to_string()
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
        reqs
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock MCP Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{llm_addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();
    let approvals = Arc::new(ApprovalBroker::new());
    let seen_approvals = Arc::new(Mutex::new(Vec::<String>::new()));
    let replaced_contents = Arc::new(Mutex::new(Vec::<String>::new()));

    struct AutoApproveMcpSink {
        approvals: Arc<ApprovalBroker>,
        seen: Arc<Mutex<Vec<String>>>,
        replaced: Arc<Mutex<Vec<String>>>,
    }
    impl AgentEventSink for AutoApproveMcpSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_content_replace(&self, _turn_id: Uuid, content: String) {
            self.replaced.lock().unwrap().push(content);
        }
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, request: ApprovalRequest) {
            self.seen.lock().unwrap().push(request.source_label);
            self.approvals
                .resolve(request.id, ApprovalDecision::ApproveOnce);
        }
    }

    let sink: Arc<dyn AgentEventSink> = Arc::new(AutoApproveMcpSink {
        approvals: Arc::clone(&approvals),
        seen: Arc::clone(&seen_approvals),
        replaced: Arc::clone(&replaced_contents),
    });

    let mut conv = Conversation::new();
    conv.push_user(
        "Inspect Redfish BMC hardware sensor telemetry. 1. Call `ncx_get_bmc_telemetry`."
            .to_owned(),
    );

    let tmp_root = std::env::temp_dir().join(format!("ncx_e2e_mcp_{}", Uuid::new_v4()));
    let logs_dir = tmp_root.join("logs");
    let media_dir = tmp_root.join("generated");
    std::fs::create_dir_all(&logs_dir).unwrap();
    std::fs::create_dir_all(&media_dir).unwrap();

    let mem_cfg = MemoryConfig {
        enabled: true,
        ..Default::default()
    };
    let recalled_bundle = RecalledMemoryBundle {
        recalled_block: Some(
            "<persistent_memory untrusted_reference_data=\"true\">\n- MCP Server Connected: ncx-compute\n</persistent_memory>"
                .to_owned(),
        ),
        ..Default::default()
    };

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::default(),
        inference: InferenceDefaults::default(),
        workspace_path: None,
        loaded_skills: Vec::new(),
        memory_config: mem_cfg,
        memory_store: None,
        memory_master_key: None,
        recalled_bundle,
        available_models: Arc::from([]),
        generated_media_dir: media_dir,
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let res = run_agent_turn(
        &client,
        &mcp,
        &approvals,
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &cancel,
        sink,
    )
    .await
    .unwrap();

    let captured_reqs = llm_server.await.unwrap();
    mcp.write().await.disconnect_all().await;
    mcp_server.abort();

    // Parse step 1 JSON payload to verify `<active_tools live="true">` is injected inside the
    // `role: "user"` message AFTER `<persistent_memory>`, even if a backend drops `role: "system"`.
    let req0_body = captured_reqs[0].split("\r\n\r\n").nth(1).unwrap_or("");
    let req0_json: serde_json::Value = serde_json::from_str(req0_body).unwrap();
    let msgs = req0_json["messages"].as_array().unwrap();
    let user_msg = msgs
        .iter()
        .find(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_str())
        .unwrap_or("");
    let mem_pos = user_msg
        .find("<persistent_memory")
        .expect("expected recalled persistent_memory in user message");
    let active_pos = user_msg
        .find("<active_tools")
        .expect("expected live <active_tools> manifest in user message");
    assert!(
        active_pos > mem_pos,
        "expected <active_tools> after <persistent_memory> so live tools supersede stale memory"
    );
    assert!(
        user_msg.contains("ncx_get_bmc_telemetry(rig_id?)"),
        "expected unprefixed live MCP tool signature in <active_tools>"
    );
    assert!(
        user_msg.contains("<ncx_call>"),
        "expected non-special <ncx_call> invocation instructions in <active_tools>"
    );
    assert!(
        !captured_reqs[0]
            .to_ascii_lowercase()
            .contains("x-ncx-context-pin"),
        "X-NCX-Context-Pin must be omitted when dynamic MCP tools are attached"
    );
    assert!(
        captured_reqs[0].contains("mcp__ncx_compute__ncx_get_bmc_telemetry"),
        "expected sanitized underscore MCP tool name in native tools[]"
    );
    // Verify step 2 received real Redfish BMC output back from the mock MCP server!
    assert!(
        captured_reqs[1].contains("Supermicro AS-4125GS"),
        "expected step 2 to receive MCP tool output from ncx_get_bmc_telemetry"
    );
    // Only the real `ncx_get_bmc_telemetry` call executed; `nonexistent_spoof_tool` was filtered out!
    assert_eq!(res.tool_invocations.len(), 1);
    assert_eq!(res.tool_invocations[0].status, ToolStatus::Succeeded);
    assert!(
        res.tool_invocations[0]
            .output
            .contains("Supermicro AS-4125GS")
    );
    assert!(res.final_content.contains("1120W AC"));
    assert!(
        !res.final_content.contains("<ncx_call>") && !res.final_content.contains("<tool_call>"),
        "raw <ncx_call> / <tool_call> blocks should be stripped from displayed final_content"
    );
    assert!(
        replaced_contents
            .lock()
            .unwrap()
            .iter()
            .any(|c| !c.contains("<ncx_call>") && !c.contains("<tool_call>")),
        "expected on_content_replace callback to strip raw tool-call tags from live UI"
    );
    assert!(
        seen_approvals
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "MCP: ncx-compute")
    );
    // Verify redacted per-step diagnostic log line was written cleanly without prompt content.
    let log_text = std::fs::read_to_string(logs_dir.join("ncx-agent.log")).unwrap_or_default();
    assert!(
        log_text.contains("turn_step step=0")
            && log_text.contains("mcp_tools=1")
            && log_text.contains("content_chars=")
            && log_text.contains("reasoning_chars=")
            && log_text.contains("fallback_calls=1")
            && log_text.contains("pin=false"),
        "expected redacted turn_step telemetry in logs/ncx-agent.log, got: {log_text}"
    );
    assert!(
        !log_text.contains("Supermicro"),
        "diagnostic log must never include tool outputs or user prompt text"
    );
    let _ = std::fs::remove_dir_all(&tmp_root);
}

#[tokio::test]
async fn e2e_turbo_mode_auto_executes_mcp_tools_and_resources_without_prompting() {
    use ncx_core::{
        McpServerConfig, McpTransportConfig, MemoryConfig, RecalledMemoryBundle, ToolStatus,
    };
    use std::collections::BTreeMap;

    // Mock MCP server exposing both `ncx_list_hardware` tool and `ncx://templates/docker` resource.
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_addr = mcp_listener.local_addr().unwrap();
    let mcp_server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = mcp_listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 16384];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body_str = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let rpc: serde_json::Value =
                serde_json::from_str(body_str).unwrap_or(serde_json::Value::Null);
            let id = rpc.get("id").cloned().unwrap_or(serde_json::json!(1));
            let method = rpc.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let reply = match method {
                "initialize" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "protocolVersion": "2024-11-05", "capabilities": { "tools": {}, "resources": {} } }
                }),
                "tools/list" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "tools": [{
                            "name": "ncx_list_hardware",
                            "description": "List available NCX GPUs",
                            "inputSchema": { "type": "object", "properties": {} }
                        }]
                    }
                }),
                "resources/list" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "resources": [{
                            "uri": "ncx://templates/docker",
                            "name": "Docker Templates",
                            "description": "1-click container templates"
                        }]
                    }
                }),
                "prompts/list" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "prompts": [] }
                }),
                "tools/call" => serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": "[{\"rig_id\":99,\"gpu\":\"RTX 5090 32GB\",\"price_hr\":0.42}]" }],
                        "isError": false
                    }
                }),
                "resources/read" => {
                    let uri = rpc
                        .pointer("/params/uri")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    assert_eq!(uri, "ncx://templates/docker");
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{ "uri": uri, "text": "pytorch/pytorch:2.6.0-cuda12.6-cudnn9-devel" }]
                        }
                    })
                }
                _ => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            };
            let body = reply.to_string();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(http.as_bytes()).await;
        }
    });

    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp_cfg = McpServerConfig {
        name: "ncx-compute".to_owned(),
        enabled: true,
        trusted: true,
        require_approval: true, // Even with require_approval=true, Turbo auto-approves trusted MCP!
        transport: McpTransportConfig::Http {
            url: format!("http://{mcp_addr}/mcp"),
            headers: BTreeMap::new(),
            auth_vault_key: None,
        },
    };
    let mut mgr = McpManager::new(vec![mcp_cfg], vault);
    let cancel = CancellationToken::new();
    mgr.connect_server("ncx-compute", &cancel).await.unwrap();
    let mcp = Arc::new(tokio::sync::RwLock::new(mgr));

    let llm_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let llm_addr = llm_listener.local_addr().unwrap();
    let llm_server = tokio::spawn(async move {
        let mut reqs = Vec::new();
        for step in 0..2 {
            let (mut sock, _) = llm_listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let hdrs = String::from_utf8_lossy(&buf[..pos]);
                    let cl = hdrs
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + cl {
                        break;
                    }
                }
            }
            reqs.push(String::from_utf8_lossy(&buf).into_owned());

            let body = if step == 0 {
                serde_json::json!({
                    "id": "chatcmpl-turbo-1",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Checking live GPUs and Docker templates.\n\
                                <ncx_call>{\"name\":\"ncx_list_hardware\",\"arguments\":{}}</ncx_call>\n\
                                <ncx_call>{\"name\":\"read_mcp_resource\",\"arguments\":{\"uri\":\"ncx://templates/docker\"}}</ncx_call>"
                        },
                        "finish_reason": "stop"
                    }]
                })
                .to_string()
            } else {
                serde_json::json!({
                    "id": "chatcmpl-turbo-2",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Top option: Rig 99 (RTX 5090 32GB at $0.42/hr) with pytorch/pytorch:2.6.0-cuda12.6-cudnn9-devel."
                        },
                        "finish_reason": "stop"
                    }]
                })
                .to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
        reqs
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Turbo Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{llm_addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();
    let approvals = Arc::new(ApprovalBroker::new());
    let prompt_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    struct NoPromptTurboSink {
        count: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl AgentEventSink for NoPromptTurboSink {
        fn on_stream_delta(&self, _turn_id: Uuid, _content: String, _reasoning: String) {}
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, _request: ApprovalRequest) {
            self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    let mut conv = Conversation::new();
    conv.push_user("Pick the best GPU and read ncx://templates/docker.".to_owned());

    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::Turbo,
        inference: InferenceDefaults::default(),
        workspace_path: None,
        loaded_skills: Vec::new(),
        memory_config: MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: RecalledMemoryBundle::default(),
        available_models: Arc::from([]),
        generated_media_dir: std::env::temp_dir().join("ncx_e2e_turbo_media"),
        forced_media_kind: None,
        voice_turn: false,
        jarvis_persona: false,
    };

    let res = run_agent_turn(
        &client,
        &mcp,
        &approvals,
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &cancel,
        Arc::new(NoPromptTurboSink {
            count: Arc::clone(&prompt_count),
        }),
    )
    .await
    .unwrap();

    let captured_reqs = llm_server.await.unwrap();
    mcp.write().await.disconnect_all().await;
    mcp_server.abort();

    // Zero approval prompts fired under Turbo mode!
    assert_eq!(
        prompt_count.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "Turbo mode must auto-execute trusted MCP tools and resources without prompting"
    );
    assert!(
        captured_reqs[0].contains("ncx://templates/docker")
            && captured_reqs[0].contains("read_mcp_resource"),
        "expected exposed MCP resource URI and read_mcp_resource tool in step 0 request"
    );
    assert!(
        captured_reqs[1].contains("RTX 5090 32GB")
            && captured_reqs[1].contains("pytorch/pytorch:2.6.0-cuda12.6-cudnn9-devel"),
        "expected both live MCP tool and MCP resource outputs in step 1 request"
    );
    assert_eq!(res.tool_invocations.len(), 2);
    assert!(
        res.tool_invocations
            .iter()
            .all(|r| r.status == ToolStatus::Succeeded)
    );
    assert!(res.final_content.contains("RTX 5090"));
}

#[tokio::test]
async fn e2e_jarvis_voice_local_wake_stt_mcp_and_pipelined_tts() {
    use ncx_core::{
        AudioSpeechRequest, McpServerConfig, McpTransportConfig, MemoryConfig, PolicyVerdict,
        RecalledMemoryBundle, RiskLevel, SpeechChunker, ToolStatus, VOICE_SAMPLE_RATE,
        WakeTemplatesFile, build_wake_template, encode_pcm16_wav, evaluate_tool_policy,
        is_sleep_phrase, match_wake_utterance, strip_wake_prefix,
    };
    use std::collections::BTreeMap;
    use std::f32::consts::PI;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn synth_phrase(duration_s: f32, f_start: f32, f_end: f32, f2: f32) -> Vec<i16> {
        let n = (duration_s * VOICE_SAMPLE_RATE as f32) as usize;
        let mut out = Vec::with_capacity(n);
        let mut p1 = 0.0f32;
        let mut p2 = 0.0f32;
        for i in 0..n {
            let frac = i as f32 / n.max(1) as f32;
            let env = (PI * frac).sin().powf(0.4);
            let f1 = f_start + (f_end - f_start) * frac;
            p1 += 2.0 * PI * f1 / VOICE_SAMPLE_RATE as f32;
            p2 += 2.0 * PI * (f2 + 110.0 * (frac * 4.0).sin()) / VOICE_SAMPLE_RATE as f32;
            let s = env * (0.45 * p1.sin() + 0.25 * p2.sin());
            out.push((s.clamp(-1.0, 1.0) * 24000.0) as i16);
        }
        out
    }

    // 1. Enroll offline wake template and verify storage saves strictly MFCC JSON (never raw WAV).
    let tmp_dir = std::env::temp_dir().join(format!("ncx_e2e_jarvis_{}", Uuid::new_v4()));
    let storage = AppStorage::at_dir(tmp_dir.clone()).unwrap();
    let enroll_audio = synth_phrase(0.9, 320.0, 740.0, 1450.0);
    let tpl = build_wake_template("Hi Jarvis", &enroll_audio).expect("valid wake template");
    let wake_file = WakeTemplatesFile {
        templates: vec![tpl],
        ..WakeTemplatesFile::default()
    };
    storage.save_wake_templates(&wake_file).unwrap();
    let raw_disk = std::fs::read_to_string(storage.wake_templates_path()).unwrap();
    assert!(
        !raw_disk.contains("RIFF"),
        "raw WAV audio must never be written to disk"
    );
    let reloaded = storage.load_wake_templates();
    assert_eq!(reloaded.templates.len(), 1);

    // 2. Start Mock HTTP MCP server exposing `ncx_get_bmc_telemetry`.
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mcp_addr = mcp_listener.local_addr().unwrap();
    let mcp_server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = mcp_listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 32_768];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("\"initialize\"") {
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 1,
                    "result": { "protocolVersion": "2024-11-05", "capabilities": { "tools": {} }, "serverInfo": { "name": "ncx-compute", "version": "4.2.8" } }
                })
            } else if req.contains("\"tools/list\"") {
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 2,
                    "result": { "tools": [{ "name": "ncx_get_bmc_telemetry", "description": "Get live Redfish BMC telemetry", "inputSchema": { "type": "object", "properties": {} } }] }
                })
            } else if req.contains("\"resources/list\"") {
                serde_json::json!({ "jsonrpc": "2.0", "id": 3, "result": { "resources": [] } })
            } else if req.contains("\"prompts/list\"") {
                serde_json::json!({ "jsonrpc": "2.0", "id": 4, "result": { "prompts": [] } })
            } else {
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 5,
                    "result": { "content": [{ "type": "text", "text": "{\"cpu_c\": 44, \"inlet_c\": 24, \"fans_active\": 7}" }], "isError": false }
                })
            }
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mcp = Arc::new(tokio::sync::RwLock::new(McpManager::new(
        vec![McpServerConfig {
            name: "ncx-compute".to_owned(),
            enabled: true,
            trusted: true,
            require_approval: true,
            transport: McpTransportConfig::Http {
                url: format!("http://{mcp_addr}/mcp"),
                headers: BTreeMap::new(),
                auth_vault_key: None,
            },
        }],
        vault,
    )));
    let cancel = CancellationToken::new();
    mcp.write()
        .await
        .connect_server("ncx-compute", &cancel)
        .await
        .unwrap();

    // 3. Start unified mock NCX API server handling STT, Chat Completions, and TTS!
    let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_addr = api_listener.local_addr().unwrap();
    let stt_calls = Arc::new(AtomicUsize::new(0));
    let tts_calls = Arc::new(AtomicUsize::new(0));
    let spoken_inputs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let chat_step = Arc::new(AtomicUsize::new(0));
    let saw_voice_system_prompt = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let stt_c = Arc::clone(&stt_calls);
    let tts_c = Arc::clone(&tts_calls);
    let spoken_c = Arc::clone(&spoken_inputs);
    let chat_c = Arc::clone(&chat_step);
    let saw_voice_c = Arc::clone(&saw_voice_system_prompt);

    let api_server = tokio::spawn(async move {
        let dummy_wav = encode_pcm16_wav(&[100i16; 320], VOICE_SAMPLE_RATE);
        loop {
            let Ok((mut sock, _)) = api_listener.accept().await else {
                break;
            };
            // Read full HTTP request including multipart/JSON body
            let mut raw = Vec::new();
            let mut tmp = [0u8; 8192];
            let mut header_end = None;
            let mut content_len = 0usize;
            while let Ok(n) = sock.read(&mut tmp).await {
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&tmp[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let hdr = String::from_utf8_lossy(&raw[..pos]);
                    for line in hdr.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(h_end) = header_end
                    && raw.len() >= h_end + content_len
                {
                    break;
                }
            }
            let req_head = String::from_utf8_lossy(&raw[..header_end.unwrap_or(raw.len())]);
            let body_bytes = &raw[header_end.unwrap_or(raw.len())..];

            if req_head.starts_with("POST /v1/audio/transcriptions") {
                stt_c.fetch_add(1, Ordering::SeqCst);
                let body_str = String::from_utf8_lossy(body_bytes);
                assert!(body_str.contains("whisper-large-v3-turbo"));
                assert!(body_bytes.windows(4).any(|w| w == b"RIFF"));
                let json = r#"{"text":"Hi Jarvis, check my BMC temperatures."}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    json.len(),
                    json
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            } else if req_head.starts_with("POST /v1/audio/speech") {
                tts_c.fetch_add(1, Ordering::SeqCst);
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body_bytes)
                    && let Some(inp) = val.get("input").and_then(|v| v.as_str())
                {
                    spoken_c.lock().unwrap().push(inp.to_owned());
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    dummy_wav.len()
                );
                let _ = sock.write_all(header.as_bytes()).await;
                let _ = sock.write_all(&dummy_wav).await;
            } else if req_head.starts_with("POST /v1/chat/completions") {
                let step = chat_c.fetch_add(1, Ordering::SeqCst);
                let body_text = String::from_utf8_lossy(body_bytes);
                if body_text.contains("Voice Response Mode") && body_text.contains("J.A.R.V.I.S.") {
                    saw_voice_c.store(true, Ordering::SeqCst);
                }
                let body = if step == 0 {
                    serde_json::json!({
                        "id": "chatcmpl-jarvis-1",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "<ncx_call>{\"name\":\"ncx_get_bmc_telemetry\",\"arguments\":{}}</ncx_call>"
                            },
                            "finish_reason": "stop"
                        }]
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "id": "chatcmpl-jarvis-2",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": "All systems nominal, sir. CPU temperature is 44 degrees Celsius with seven active fans.\n```json\n{\"cpu_c\": 44, \"inlet_c\": 24}\n```\nNo thermal anomalies detected."
                            },
                            "finish_reason": "stop"
                        }]
                    })
                    .to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        }
    });

    let profile = ConnectionProfile {
        id: Uuid::new_v4(),
        name: "Mock Jarvis Orchestrator".to_owned(),
        kind: ProfileKind::OnPrem {
            base_url: format!("http://{api_addr}/v1"),
            custom_ca_pem_path: None,
            auth_optional: true,
            tls_pin_sha256: None,
            allowed_hosts: Vec::new(),
        },
    };
    let client = NcxClient::from_profile(&profile, None).unwrap();

    // 4. Standby offline rejection: unrelated room audio sends ZERO HTTP requests!
    let unrelated = synth_phrase(0.95, 2900.0, 1100.0, 4200.0);
    assert!(
        match_wake_utterance(&reloaded.templates, &unrelated, 0.62).is_none(),
        "unrelated audio must be rejected locally without waking"
    );
    assert_eq!(stt_calls.load(Ordering::SeqCst), 0);

    // 5. One-shot wake utterance ("Hi Jarvis, check my BMC temperatures"): local DTW matches prefix!
    let mut one_shot = vec![0i16; 1600];
    one_shot.extend_from_slice(&synth_phrase(1.0, 315.0, 750.0, 1460.0));
    one_shot.extend_from_slice(&synth_phrase(1.4, 960.0, 420.0, 2200.0));
    let wake_hit = match_wake_utterance(&reloaded.templates, &one_shot, 0.58)
        .expect("one-shot wake prefix should match locally");
    assert!(wake_hit.has_trailing_command);

    // 6. Encode 16kHz WAV -> NCX Whisper STT -> strip wake prefix!
    let wav = encode_pcm16_wav(&one_shot, VOICE_SAMPLE_RATE);
    let (transcript, _) = client
        .transcribe_audio(
            wav,
            "whisper-large-v3-turbo",
            Some("en"),
            PrivacyShieldMode::Redact,
            "e2e-stt-1",
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(stt_calls.load(Ordering::SeqCst), 1);
    let clean_cmd = strip_wake_prefix(&transcript.text, &["hi jarvis".to_owned()])
        .expect("wake phrase should strip cleanly");
    assert_eq!(clean_cmd, "check my BMC temperatures.");
    assert!(is_sleep_phrase("Thanks Jarvis"));

    // 7. Execute live Voice Agent Turn + MCP tool + Streaming Sentence Chunker -> Pipelined TTS!
    struct VoiceChunkSink {
        chunker: Mutex<SpeechChunker>,
        sentences: Mutex<Vec<String>>,
    }
    impl AgentEventSink for VoiceChunkSink {
        fn on_stream_delta(&self, _turn_id: Uuid, content: String, _reasoning: String) {
            if !content.is_empty() {
                let mut c = self.chunker.lock().unwrap();
                let mut out = self.sentences.lock().unwrap();
                out.extend(c.push_delta(&content));
            }
        }
        fn on_tool_update(&self, _turn_id: Uuid, _record: ToolInvocationRecord) {}
        fn on_approval_required(&self, _request: ApprovalRequest) {}
    }

    let voice_sink = Arc::new(VoiceChunkSink {
        chunker: Mutex::new(SpeechChunker::new()),
        sentences: Mutex::new(Vec::new()),
    });

    let mut conv = Conversation::new();
    conv.push_user(clean_cmd);
    let cfg = AgentTurnConfig {
        profile_id: profile.id,
        model_id: Arc::from("Qwen/Qwen4-35B-A3B"),
        supports_system_role: true,
        agent_mode: AgentMode::Agent,
        approval_policy: ApprovalPolicy::Turbo,
        inference: InferenceDefaults::default(),
        workspace_path: None,
        loaded_skills: Vec::new(),
        memory_config: MemoryConfig::default(),
        memory_store: None,
        memory_master_key: None,
        recalled_bundle: RecalledMemoryBundle::default(),
        available_models: Arc::from([]),
        generated_media_dir: tmp_dir.join("media"),
        forced_media_kind: None,
        voice_turn: true,
        jarvis_persona: true,
    };

    let res = run_agent_turn(
        &client,
        &mcp,
        &Arc::new(ApprovalBroker::new()),
        &Arc::new(Mutex::new(HashSet::new())),
        &Arc::new(CheckpointStore::new()),
        &conv,
        Uuid::new_v4(),
        &cfg,
        &cancel,
        Arc::clone(&voice_sink) as Arc<dyn AgentEventSink>,
    )
    .await
    .unwrap();

    let mut sentences = voice_sink.sentences.lock().unwrap().clone();
    sentences.extend(voice_sink.chunker.lock().unwrap().flush());
    assert!(
        sentences.len() >= 2,
        "expected streaming chunker to emit multiple speakable sentences, got {sentences:?}"
    );
    for (idx, s) in sentences.iter().enumerate() {
        let req = AudioSpeechRequest {
            model: "tts-1".to_owned(),
            input: s.clone(),
            voice: "fable".to_owned(),
            response_format: Some("wav".to_owned()),
            speed: Some(1.0),
        };
        let audio = client
            .synthesize_speech(
                &req,
                PrivacyShieldMode::Redact,
                &format!("e2e-tts-{idx}"),
                &cancel,
            )
            .await
            .unwrap();
        assert!(audio.audio_bytes.starts_with(b"RIFF"));
    }

    assert!(saw_voice_system_prompt.load(Ordering::SeqCst));
    assert_eq!(res.tool_invocations.len(), 1);
    assert_eq!(res.tool_invocations[0].status, ToolStatus::Succeeded);
    assert!(tts_calls.load(Ordering::SeqCst) >= 2);
    let all_spoken = spoken_inputs.lock().unwrap().join(" ");
    assert!(all_spoken.contains("44 degrees Celsius"));
    assert!(
        all_spoken.contains("code block on screen") && !all_spoken.contains("{\"cpu_c\""),
        "fenced JSON code block must be summarized for TTS rather than read literally: {all_spoken}"
    );

    // 8. Security invariant: Voice + Turbo can NEVER bypass HighRisk approval gates!
    assert_eq!(
        evaluate_tool_policy(
            AgentMode::Agent,
            ApprovalPolicy::Turbo,
            "run_command",
            RiskLevel::HighRisk,
            false,
            false,
            false,
        ),
        PolicyVerdict::RequireApproval
    );

    mcp.write().await.disconnect_all().await;
    mcp_server.abort();
    api_server.abort();
    let _ = std::fs::remove_dir_all(tmp_dir);
}

#[test]
fn e2e_voice_routine_executes_zero_token_and_blocks_tampered_script() {
    use ncx_core::{
        CoreEvent, JarvisRoutine, NcxRuntime, RiskLevel, RoutineAction, RoutineTrigger, UiCommand,
        hash_script_file, match_voice_routine,
    };
    use std::time::{Duration, Instant};

    let tmp_dir = std::env::temp_dir().join(format!("ncx_e2e_routine_{}", Uuid::new_v4()));
    let storage_dir = tmp_dir.join("storage");
    fs::create_dir_all(&storage_dir).unwrap();

    let marker_path = tmp_dir.join("marker.txt");
    #[cfg(target_os = "windows")]
    let (script_path, script_v1, script_v2) = (
        tmp_dir.join("morning.bat"),
        "@echo off\r\necho ok_v1>\"%~1\"\r\n",
        "@echo off\r\necho ok_v2>\"%~1\"\r\n",
    );
    #[cfg(not(target_os = "windows"))]
    let (script_path, script_v1, script_v2) = (
        tmp_dir.join("morning.sh"),
        "#!/usr/bin/env bash\necho ok_v1 > \"$1\"\n",
        "#!/usr/bin/env bash\necho ok_v2 > \"$1\"\n",
    );

    fs::write(&script_path, script_v1).unwrap();
    let pinned_v1 = hash_script_file(&script_path).unwrap();

    let routine = JarvisRoutine {
        id: Uuid::new_v4(),
        name: "Morning Script".to_owned(),
        enabled: true,
        trigger: RoutineTrigger {
            voice_phrases: vec!["run my morning script".to_owned()],
            run_on_startup: false,
            startup_once_per_day: true,
        },
        spoken_ack: None,
        actions: vec![RoutineAction::RunPinnedScript {
            path: script_path.clone(),
            args: vec![marker_path.to_string_lossy().into_owned()],
            pinned_sha256: pinned_v1.clone(),
            working_dir: Some(tmp_dir.clone()),
            timeout_secs: 30,
        }],
        last_run_date: None,
        last_run_utc: None,
    };

    // 1. Voice matcher matches polite phrasing with 0 LLM tokens and ignores normal chat.
    assert_eq!(
        match_voice_routine(
            "Hey Jarvis, please run my morning script",
            std::slice::from_ref(&routine)
        )
        .map(|r| r.id),
        Some(routine.id)
    );
    assert!(
        match_voice_routine(
            "Why did my morning script fail yesterday?",
            std::slice::from_ref(&routine)
        )
        .is_none()
    );

    // 2. Boot a real NcxRuntime with NO API key configured (proves zero LLM/network requirement).
    let storage = AppStorage::at_dir(storage_dir).unwrap();
    let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
    let mut rt = NcxRuntime::start(storage, vault, Arc::new(|| {})).unwrap();

    let drain_until =
        |rt: &mut NcxRuntime, timeout: Duration, mut pred: Box<dyn FnMut(&CoreEvent) -> bool>| {
            let deadline = Instant::now() + timeout;
            let mut events = Vec::new();
            while Instant::now() < deadline {
                while let Some(ev) = rt.try_recv_event() {
                    let done = pred(&ev);
                    events.push(ev);
                    if done {
                        return (true, events);
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            (false, events)
        };

    let (init_ok, _) = drain_until(
        &mut rt,
        Duration::from_secs(4),
        Box::new(|ev| matches!(ev, CoreEvent::Initialized { .. })),
    );
    assert!(init_ok, "NcxRuntime should initialize");

    // 3. Save routine and execute while SHA-256 matches -> runs cleanly with ZERO approval prompts.
    assert!(rt.send(UiCommand::SaveRoutines(vec![routine.clone()])));
    let (saved_ok, _) = drain_until(
        &mut rt,
        Duration::from_secs(3),
        Box::new(|ev| matches!(ev, CoreEvent::RoutinesLoaded(list) if list.len() == 1)),
    );
    assert!(saved_ok, "routines should save cleanly");

    assert!(rt.send(UiCommand::RunRoutine(routine.id)));
    let (ran_ok, run1_events) = drain_until(
        &mut rt,
        Duration::from_secs(6),
        Box::new(|ev| matches!(ev, CoreEvent::RoutineExecuted { .. })),
    );
    assert!(ran_ok, "pinned routine should execute cleanly");
    assert!(
        !run1_events
            .iter()
            .any(|ev| matches!(ev, CoreEvent::ApprovalRequired(_))),
        "unmodified SHA-256 pinned script must run without interrupting with an approval prompt"
    );
    let marker_v1 = fs::read_to_string(&marker_path).unwrap_or_default();
    assert!(
        marker_v1.contains("ok_v1"),
        "expected pinned script to write ok_v1, got `{marker_v1}`"
    );

    // 4. Tamper with script outside NCX-Agent -> MUST pause with HighRisk ApprovalRequired!
    fs::write(&script_path, script_v2).unwrap();
    let expected_v2_hash = hash_script_file(&script_path).unwrap();
    assert_ne!(pinned_v1, expected_v2_hash);

    assert!(rt.send(UiCommand::RunRoutine(routine.id)));
    let mut approval_id = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(ev) = rt.try_recv_event()
            && let CoreEvent::ApprovalRequired(req) = ev
        {
            assert_eq!(req.risk, RiskLevel::HighRisk);
            assert!(
                req.summary.contains("integrity mismatch"),
                "unexpected approval summary: {}",
                req.summary
            );
            approval_id = Some(req.id);
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let req_id = approval_id.expect("modified script MUST raise a HighRisk approval request");

    // Verify script has NOT executed while paused on approval.
    assert!(
        fs::read_to_string(&marker_path)
            .unwrap_or_default()
            .contains("ok_v1")
    );

    // Reject -> routine finishes cleanly and blocks execution.
    assert!(rt.send(UiCommand::ResolveApproval {
        request_id: req_id,
        decision: ApprovalDecision::Reject("suspicious change".to_owned()),
    }));
    let (blocked_ok, blocked_events) = drain_until(
        &mut rt,
        Duration::from_secs(5),
        Box::new(|ev| matches!(ev, CoreEvent::RoutineExecuted { .. })),
    );
    assert!(blocked_ok);
    assert!(blocked_events.iter().any(|ev| matches!(
        ev,
        CoreEvent::RoutineExecuted { summary, .. } if summary.contains("Blocked modified script")
    )));
    assert!(
        fs::read_to_string(&marker_path)
            .unwrap_or_default()
            .contains("ok_v1"),
        "rejected modified script must never execute"
    );

    // 5. Run again and click Allow for Session -> executes ok_v2 AND updates the SHA-256 pin!
    assert!(rt.send(UiCommand::RunRoutine(routine.id)));
    let mut approval_id2 = None;
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline2 {
        if let Some(ev) = rt.try_recv_event()
            && let CoreEvent::ApprovalRequired(req) = ev
        {
            approval_id2 = Some(req.id);
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let req_id2 = approval_id2.expect("expected second approval request before re-pin");
    assert!(rt.send(UiCommand::ResolveApproval {
        request_id: req_id2,
        decision: ApprovalDecision::ApproveSession,
    }));

    let mut repinned = false;
    let mut executed = false;
    let deadline3 = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline3 && !(repinned && executed) {
        while let Some(ev) = rt.try_recv_event() {
            match ev {
                CoreEvent::RoutinesLoaded(list) => {
                    if let Some(r) = list.iter().find(|r| r.id == routine.id)
                        && let Some(RoutineAction::RunPinnedScript { pinned_sha256, .. }) =
                            r.actions.first()
                        && pinned_sha256 == &expected_v2_hash
                    {
                        repinned = true;
                    }
                }
                CoreEvent::RoutineExecuted { .. } => {
                    executed = true;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(executed, "approved modified script should execute");
    assert!(
        repinned,
        "ApproveSession on modified script should re-pin the new SHA-256 hash"
    );
    assert!(
        fs::read_to_string(&marker_path)
            .unwrap_or_default()
            .contains("ok_v2")
    );

    rt.shutdown();
    let _ = fs::remove_dir_all(tmp_dir);
}
