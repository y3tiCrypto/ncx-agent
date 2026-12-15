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
