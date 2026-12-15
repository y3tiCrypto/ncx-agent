use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as AsyncMutex, oneshot};
use tokio_util::sync::CancellationToken;

use crate::error::{NcxError, Result};
use crate::mcp::protocol::{
    JsonRpcNotification, JsonRpcRequest, JsonRpcResponse, MAX_MCP_FRAME_BYTES,
};
use crate::ncx::ensure_pq_tls_provider;
use crate::security::sanitized_child_env;
use crate::updater::is_strictly_newer_semver;
use crate::vault::{OsKeyringVault, SecretVault};

/// Canonical PyPI JSON endpoint for `ncx-sdk` version checks (Cloud profiles only).
const PYPI_NCX_SDK_URL: &str = "https://pypi.org/pypi/ncx-sdk/json";
/// Hard cap on PyPI JSON metadata payload (512 KiB).
const MAX_PYPI_RESPONSE_BYTES: usize = 512 * 1024;

/// Snapshot of local and PyPI `ncx-sdk` (`ncx-mcp`) version status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NcxSdkUpdateStatus {
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    /// `true` when PyPI was queried (Cloud profiles only); `false` on On-Prem or offline checks.
    pub checked_online: bool,
    pub checked_utc: String,
    pub error: Option<String>,
}

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

/// Native JSON-RPC 2.0 `stdio` MCP transport.
///
/// Security invariants:
/// - Launches `command` directly via `Command::new(command).args(args)` (NEVER via `cmd /C` or `sh -c`).
/// - Starts from `env_clear()` + allowlisted safe OS env + explicit server env overrides.
/// - Resolves `${keyring:<account>}` env placeholders at spawn time so secrets never touch `mcp.json`.
/// - Caps incoming JSON-RPC frames at 4 MiB and cleans up child processes on disconnect (`kill_on_drop`).
pub struct StdioMcpTransport {
    next_id: AtomicU64,
    stdin: AsyncMutex<Option<ChildStdin>>,
    child: AsyncMutex<Option<Child>>,
    pending: PendingMap,
    reader_task: tokio::task::JoinHandle<()>,
    stderr_task: tokio::task::JoinHandle<()>,
    recent_stderr: Arc<Mutex<String>>,
}

impl StdioMcpTransport {
    pub async fn spawn(
        command: &str,
        args: &[String],
        env_overrides: &BTreeMap<String, String>,
        vault: &Arc<dyn SecretVault>,
    ) -> Result<Self> {
        let trimmed_cmd = command.trim();
        if trimmed_cmd.is_empty() {
            return Err(NcxError::Mcp(
                "MCP stdio command must not be empty".to_owned(),
            ));
        }
        if trimmed_cmd.bytes().any(|b| b == 0 || b < 0x20) {
            return Err(NcxError::Security(
                "MCP stdio command contains illegal control characters".to_owned(),
            ));
        }
        for arg in args {
            if arg.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
                return Err(NcxError::Security(
                    "MCP stdio argument contains illegal NUL or newline control characters"
                        .to_owned(),
                ));
            }
        }

        // Build clean environment and resolve any `${keyring:<account>}` secrets securely.
        let mut child_env = sanitized_child_env();
        for (k, v) in env_overrides {
            if k.is_empty() || k.contains('=') || k.bytes().any(|b| b == 0) {
                return Err(NcxError::Security(format!(
                    "invalid MCP environment variable name '{k}'"
                )));
            }
            let resolved = resolve_vault_placeholder(v, vault).await?;
            child_env.insert(k.clone(), resolved);
        }

        let (resolved_cmd, resolved_args) =
            resolve_stdio_executable(trimmed_cmd, args, &child_env).await?;

        let mut cmd = Command::new(&resolved_cmd);
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.args(&resolved_args)
            .current_dir(std::env::temp_dir())
            .env_clear()
            .envs(child_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            NcxError::Mcp(format!(
                "failed to spawn MCP executable '{trimmed_cmd}': {e}"
            ))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| NcxError::Mcp("failed to attach MCP stdin pipe".to_owned()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| NcxError::Mcp("failed to attach MCP stdout pipe".to_owned()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| NcxError::Mcp("failed to attach MCP stderr pipe".to_owned()))?;

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = Arc::clone(&pending);

        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut buf: Vec<u8> = Vec::with_capacity(4096);
            loop {
                buf.clear();
                match read_bounded_line(&mut reader, &mut buf, MAX_MCP_FRAME_BYTES).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf);
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(resp) = serde_json::from_str::<JsonRpcResponse>(trimmed)
                            && let Some(id_num) = resp.id.as_ref().and_then(Value::as_u64)
                        {
                            let tx = pending_reader
                                .lock()
                                .ok()
                                .and_then(|mut map| map.remove(&id_num));
                            if let Some(tx) = tx {
                                let result = if let Some(err) = resp.error {
                                    Err(NcxError::Mcp(format!(
                                        "JSON-RPC error {}: {}",
                                        err.code, err.message
                                    )))
                                } else {
                                    Ok(resp.result.unwrap_or(Value::Null))
                                };
                                let _ = tx.send(result);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }

            // Fail any remaining waiters if the MCP server exited unexpectedly.
            if let Ok(mut map) = pending_reader.lock() {
                for (_, tx) in map.drain() {
                    let _ = tx.send(Err(NcxError::Mcp(
                        "MCP stdio server closed stdout stream".to_owned(),
                    )));
                }
            }
        });

        let recent_stderr = Arc::new(Mutex::new(String::new()));
        let stderr_buf_ref = Arc::clone(&recent_stderr);
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(mut guard) = stderr_buf_ref.lock() {
                            if guard.len() > 4096 {
                                let drain_to = guard.len() - 2048;
                                let split = guard.ceil_char_boundary(drain_to);
                                guard.drain(..split);
                            }
                            guard.push_str(&line);
                        }
                    }
                }
            }
        });

        Ok(Self {
            next_id: AtomicU64::new(1),
            stdin: AsyncMutex::new(Some(stdin)),
            child: AsyncMutex::new(Some(child)),
            pending,
            reader_task,
            stderr_task,
            recent_stderr,
        })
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
        let mut payload = serde_json::to_string(&req)
            .map_err(|e| NcxError::Mcp(format!("failed to serialize MCP request: {e}")))?;
        payload.push('\n');

        let (tx, rx) = oneshot::channel();
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| NcxError::Mcp("MCP pending map lock poisoned".to_owned()))?;
            map.insert(id, tx);
        }

        if let Err(err) = self.write_line(payload.as_bytes()).await {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&id);
            }
            return Err(err);
        }

        let res = tokio::select! {
            _ = cancel.cancelled() => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                return Err(NcxError::Cancelled);
            }
            outcome = tokio::time::timeout(timeout, rx) => outcome,
        };

        match res {
            Ok(Ok(inner)) => inner,
            Ok(Err(_)) => Err(NcxError::Mcp(format!(
                "MCP server terminated while awaiting '{method}' (stderr: {})",
                self.stderr_tail()
            ))),
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(NcxError::Timeout(timeout.as_secs()))
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        let notif = JsonRpcNotification::new(method, params);
        let mut payload = serde_json::to_string(&notif)
            .map_err(|e| NcxError::Mcp(format!("failed to serialize MCP notification: {e}")))?;
        payload.push('\n');
        self.write_line(payload.as_bytes()).await
    }

    async fn write_line(&self, bytes: &[u8]) -> Result<()> {
        let mut guard = self.stdin.lock().await;
        let Some(stdin) = guard.as_mut() else {
            return Err(NcxError::Mcp("MCP stdio pipe is already closed".to_owned()));
        };
        stdin
            .write_all(bytes)
            .await
            .map_err(|e| NcxError::Mcp(format!("failed writing to MCP stdin: {e}")))?;
        stdin
            .flush()
            .await
            .map_err(|e| NcxError::Mcp(format!("failed flushing MCP stdin: {e}")))?;
        Ok(())
    }

    pub fn stderr_tail(&self) -> String {
        self.recent_stderr
            .lock()
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    }

    /// Gracefully shuts down the MCP subprocess (close stdin -> wait 2s -> kill).
    pub async fn shutdown(&self) {
        {
            let mut stdin_guard = self.stdin.lock().await;
            stdin_guard.take();
        }
        {
            let mut child_guard = self.child.lock().await;
            if let Some(mut child) = child_guard.take()
                && tokio::time::timeout(Duration::from_secs(2), child.wait())
                    .await
                    .is_err()
            {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
        self.reader_task.abort();
        self.stderr_task.abort();
    }
}

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<usize> {
    let mut total = 0;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "MCP JSON-RPC frame exceeded max byte limit",
                ));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            total += take;
            return Ok(total);
        } else {
            let len = available.len();
            if buf.len().saturating_add(len) > max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "MCP JSON-RPC frame exceeded max byte limit",
                ));
            }
            buf.extend_from_slice(available);
            reader.consume(len);
            total += len;
        }
    }
}

/// Resolves `${keyring:<name>}` placeholders strictly within the `mcp:` namespace (AUDIT-05),
/// preventing any MCP server configuration from reading NCX profile API keys (`profile:*`).
async fn resolve_vault_placeholder(raw: &str, vault: &Arc<dyn SecretVault>) -> Result<String> {
    if let Some(inner) = raw
        .strip_prefix("${keyring:")
        .and_then(|s| s.strip_suffix('}'))
    {
        let normalized = normalize_mcp_vault_key(inner)?;
        let secret = OsKeyringVault::get_secret_async(Arc::clone(vault), normalized).await?;
        match secret {
            Some(s) => Ok(s.expose_secret().to_owned()),
            None => Err(NcxError::Vault(format!(
                "MCP server references OS vault key '{inner}', which is not set in the MCP vault"
            ))),
        }
    } else {
        Ok(raw.to_owned())
    }
}

pub fn normalize_mcp_vault_key(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NcxError::Security("MCP vault key name is empty".to_owned()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("profile:") {
        return Err(NcxError::Security(
            "MCP servers are strictly forbidden from referencing NCX profile API keys (`profile:*`)"
                .to_owned(),
        ));
    }
    if lower.starts_with("mcp:") {
        Ok(trimmed.to_owned())
    } else {
        Ok(format!("mcp:{trimmed}"))
    }
}

/// Searches `PATH` and common Python user/system script locations for the `ncx-mcp` executable.
/// Pure filesystem lookup (zero subprocesses, zero shell).
pub fn find_ncx_mcp_executable() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let bin_name = "ncx-mcp.exe";
    #[cfg(not(target_os = "windows"))]
    let bin_name = "ncx-mcp";

    if let Some(found) = find_on_path(bin_name, None) {
        return Some(found);
    }

    for dir in candidate_python_script_dirs() {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

/// Locates a real Python 3 interpreter (skipping the Windows Store alias stub in `WindowsApps`).
pub fn find_python_executable() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let names: &[&str] = &["python.exe", "python3.exe", "py.exe"];
    #[cfg(not(target_os = "windows"))]
    let names: &[&str] = &["python3", "python"];

    for name in names {
        if let Some(found) = find_on_path(name, None)
            && !is_windows_store_python_stub(&found)
        {
            return Some(found);
        }
    }

    #[cfg(target_os = "windows")]
    {
        for root_env in ["LOCALAPPDATA", "ProgramFiles"] {
            if let Some(root) = std::env::var_os(root_env) {
                let base = PathBuf::from(root).join("Programs").join("Python");
                if let Some(py) = find_versioned_file(&base, "Python", "python.exe") {
                    return Some(py);
                }
            }
        }
        if let Some(py) = find_versioned_file(Path::new(r"C:\"), "Python", "python.exe") {
            return Some(py);
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        for p in [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/usr/bin/python3",
        ] {
            let path = PathBuf::from(p);
            if path.is_file() {
                return Some(path);
            }
        }
    }

    None
}

/// Detects the locally installed `ncx-sdk` Python package version via `importlib.metadata`
/// with zero shell invocation, zero Windows console flash (`CREATE_NO_WINDOW`), sanitized env,
/// and a strict 5-second timeout.
pub async fn detect_installed_ncx_sdk_version(cancel: &CancellationToken) -> Option<String> {
    let python = find_python_executable()?;
    let mut cmd = Command::new(&python);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args([
        "-c",
        "import importlib.metadata as m; print(m.version('ncx-sdk'))",
    ])
    .current_dir(std::env::temp_dir())
    .env_clear()
    .envs(sanitized_child_env())
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let child = cmd.spawn().ok()?;
    let output = tokio::select! {
        _ = cancel.cancelled() => return None,
        res = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output()) => {
            res.ok()?.ok()?
        }
    };
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if raw.is_empty() || raw.len() > 64 || raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    Some(raw)
}

/// Parses `info.version` from a PyPI `/pypi/<pkg>/json` payload.
pub fn parse_pypi_latest_version(json_bytes: &[u8]) -> Result<String> {
    let val: Value = serde_json::from_slice(json_bytes)
        .map_err(|e| NcxError::InvalidPayload(format!("invalid PyPI JSON response: {e}")))?;
    let ver = val
        .get("info")
        .and_then(|i| i.get("version"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .ok_or_else(|| {
            NcxError::InvalidPayload("PyPI response missing info.version field".to_owned())
        })?;
    Ok(ver.to_owned())
}

/// Evaluates whether `latest` is strictly newer than `installed` under SemVer ordering.
pub fn is_ncx_sdk_update_available(installed: Option<&str>, latest: Option<&str>) -> bool {
    match (installed, latest) {
        (Some(cur), Some(lat)) => is_strictly_newer_semver(cur, lat),
        _ => false,
    }
}

/// Checks local `ncx-sdk` version and — strictly on Cloud profiles when `allow_network` is true —
/// queries PyPI (`https://pypi.org/pypi/ncx-sdk/json`) over verified `rustls` HTTPS (no redirects,
/// 512 KiB cap, 10s timeout).
///
/// Security guarantee: Whenever `is_cloud_profile == false` (On-Prem / air-gapped), ZERO outbound
/// network requests are made.
pub async fn check_ncx_sdk_update(
    is_cloud_profile: bool,
    allow_network: bool,
    cancel: &CancellationToken,
) -> NcxSdkUpdateStatus {
    let checked_utc = jiff::Timestamp::now().to_string();
    let installed_version = detect_installed_ncx_sdk_version(cancel).await;

    if !is_cloud_profile || !allow_network {
        return NcxSdkUpdateStatus {
            installed_version,
            latest_version: None,
            update_available: false,
            checked_online: false,
            checked_utc,
            error: None,
        };
    }

    let _ = ensure_pq_tls_provider();
    let client = match reqwest::Client::builder()
        .user_agent(format!("ncx-agent/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return NcxSdkUpdateStatus {
                installed_version,
                latest_version: None,
                update_available: false,
                checked_online: true,
                checked_utc,
                error: Some(format!("HTTP client init failed: {e}")),
            };
        }
    };

    let resp_res = tokio::select! {
        _ = cancel.cancelled() => {
            return NcxSdkUpdateStatus {
                installed_version,
                latest_version: None,
                update_available: false,
                checked_online: false,
                checked_utc,
                error: None,
            };
        }
        r = client.get(PYPI_NCX_SDK_URL).header("Accept", "application/json").send() => r,
    };

    let mut resp = match resp_res {
        Ok(r) => r,
        Err(e) => {
            return NcxSdkUpdateStatus {
                installed_version,
                latest_version: None,
                update_available: false,
                checked_online: true,
                checked_utc,
                error: Some(format!("PyPI lookup failed: {e}")),
            };
        }
    };

    if !resp.status().is_success() {
        return NcxSdkUpdateStatus {
            installed_version,
            latest_version: None,
            update_available: false,
            checked_online: true,
            checked_utc,
            error: Some(format!("PyPI returned HTTP {}", resp.status().as_u16())),
        };
    }

    let mut body = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if body.len().saturating_add(chunk.len()) > MAX_PYPI_RESPONSE_BYTES {
            return NcxSdkUpdateStatus {
                installed_version,
                latest_version: None,
                update_available: false,
                checked_online: true,
                checked_utc,
                error: Some("PyPI response exceeded 512 KiB safety cap".to_owned()),
            };
        }
        body.extend_from_slice(&chunk);
    }

    match parse_pypi_latest_version(&body) {
        Ok(latest) => {
            let update_available =
                is_ncx_sdk_update_available(installed_version.as_deref(), Some(latest.as_str()));
            NcxSdkUpdateStatus {
                installed_version,
                latest_version: Some(latest),
                update_available,
                checked_online: true,
                checked_utc,
                error: None,
            }
        }
        Err(e) => NcxSdkUpdateStatus {
            installed_version,
            latest_version: None,
            update_available: false,
            checked_online: true,
            checked_utc,
            error: Some(e.to_string()),
        },
    }
}

/// Installs the official `ncx-sdk` Python package (which bundles `ncx-mcp` and `ncx_mcp_server`)
/// via a direct shell-free `python -m pip install --user --upgrade ncx-sdk` invocation.
/// Only ever called in response to an explicit user button click.
pub async fn install_ncx_mcp_sdk(cancel: &CancellationToken) -> Result<String> {
    let python = find_python_executable().ok_or_else(|| {
        NcxError::Mcp(
            "Python 3 was not found on this machine. Install Python 3 and run: pip install ncx-sdk"
                .to_owned(),
        )
    })?;

    let first = run_pip_install(
        &python,
        &["-m", "pip", "install", "--user", "--upgrade", "ncx-sdk"],
        cancel,
    )
    .await?;
    if first.0 {
        return Ok("Installed official ncx-sdk — `ncx-mcp` is ready to connect.".to_owned());
    }

    // Retry without `--user` if running inside a virtualenv or managed environment that rejects `--user`.
    let stderr_l = first.1.to_ascii_lowercase();
    if stderr_l.contains("--user") || stderr_l.contains("virtualenv") {
        let second = run_pip_install(
            &python,
            &["-m", "pip", "install", "--upgrade", "ncx-sdk"],
            cancel,
        )
        .await?;
        if second.0 {
            return Ok("Installed official ncx-sdk — `ncx-mcp` is ready to connect.".to_owned());
        }
        return Err(NcxError::Mcp(format!(
            "Failed installing ncx-sdk via pip: {}",
            summarize_pip_error(&second.1)
        )));
    }

    Err(NcxError::Mcp(format!(
        "Failed installing ncx-sdk via pip: {}",
        summarize_pip_error(&first.1)
    )))
}

async fn run_pip_install(
    python: &Path,
    args: &[&str],
    cancel: &CancellationToken,
) -> Result<(bool, String)> {
    let mut cmd = Command::new(python);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(args)
        .current_dir(std::env::temp_dir())
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn().map_err(|e| {
        NcxError::Mcp(format!(
            "Failed launching Python pip ({}): {e}",
            python.display()
        ))
    })?;

    let out = tokio::select! {
        _ = cancel.cancelled() => return Err(NcxError::Cancelled),
        res = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()) => {
            match res {
                Ok(Ok(o)) => o,
                Ok(Err(e)) => return Err(NcxError::Mcp(format!("pip process error: {e}"))),
                Err(_) => return Err(NcxError::Mcp("pip install ncx-sdk timed out after 120s".to_owned())),
            }
        }
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok((out.status.success(), combined))
}

fn summarize_pip_error(raw: &str) -> String {
    let trimmed = raw
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("unknown pip error")
        .trim();
    trimmed.chars().take(240).collect()
}

async fn resolve_stdio_executable(
    trimmed_cmd: &str,
    args: &[String],
    child_env: &BTreeMap<String, String>,
) -> Result<(OsString, Vec<String>)> {
    let is_ncx_mcp = trimmed_cmd.eq_ignore_ascii_case("ncx-mcp")
        || trimmed_cmd.eq_ignore_ascii_case("ncx-mcp.exe");

    if is_ncx_mcp {
        if let Some(exe) = find_ncx_mcp_executable() {
            return Ok((exe.into_os_string(), args.to_vec()));
        }

        // Fall back to `python -m ncx_mcp_server` if `ncx-sdk` is installed in Python but its Scripts folder isn't on PATH.
        if let Some(python) = find_python_executable()
            && python_has_ncx_mcp_module(&python, child_env).await
        {
            let mut full_args = Vec::with_capacity(args.len() + 2);
            full_args.push("-m".to_owned());
            full_args.push("ncx_mcp_server".to_owned());
            full_args.extend(args.iter().cloned());
            return Ok((python.into_os_string(), full_args));
        }

        return Err(NcxError::Mcp(
            "`ncx-mcp` is not installed yet. Click 'Install ncx-sdk' (or run `pip install ncx-sdk`), then click Connect."
                .to_owned(),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        if !trimmed_cmd.contains('\\')
            && !trimmed_cmd.contains('/')
            && !trimmed_cmd.to_ascii_lowercase().ends_with(".exe")
            && let Some(exe) = find_on_path(&format!("{trimmed_cmd}.exe"), child_env.get("PATH"))
        {
            return Ok((exe.into_os_string(), args.to_vec()));
        }
    }

    #[cfg(not(target_os = "windows"))]
    let _ = child_env;

    Ok((OsString::from(trimmed_cmd), args.to_vec()))
}

async fn python_has_ncx_mcp_module(python: &Path, child_env: &BTreeMap<String, String>) -> bool {
    let mut cmd = Command::new(python);
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args([
        "-c",
        "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('ncx_mcp_server') else 1)",
    ])
    .env_clear()
    .envs(child_env)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    matches!(
        tokio::time::timeout(Duration::from_secs(5), cmd.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

fn find_on_path(file_name: &str, custom_path: Option<&String>) -> Option<PathBuf> {
    let path_os = match custom_path {
        Some(p) => OsString::from(p),
        None => std::env::var_os("PATH")?,
    };
    for dir in std::env::split_paths(&path_os) {
        let candidate = dir.join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_windows_store_python_stub(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        lower.contains(r"\microsoft\windowsapps\")
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        false
    }
}

#[cfg(target_os = "windows")]
fn find_versioned_file(base: &Path, dir_prefix: &str, file_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(base).ok()?;
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name
                .to_ascii_lowercase()
                .starts_with(&dir_prefix.to_ascii_lowercase())
            {
                let candidate = e.path().join(file_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            None
        })
        .collect();
    // Prefer newest Python version first (reverse lexicographical e.g. Python314 before Python311).
    matches.sort();
    matches.pop()
}

fn candidate_python_script_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let py_base = PathBuf::from(appdata).join("Python");
            collect_versioned_subdirs(&py_base, "Python", "Scripts", &mut dirs);
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let py_base = PathBuf::from(local).join("Programs").join("Python");
            collect_versioned_subdirs(&py_base, "Python", "Scripts", &mut dirs);
        }
        collect_versioned_subdirs(Path::new(r"C:\"), "Python", "Scripts", &mut dirs);
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            dirs.push(PathBuf::from(profile).join(".local").join("bin"));
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let home_p = PathBuf::from(home);
            dirs.push(home_p.join(".local").join("bin"));
            let mac_py = home_p.join("Library").join("Python");
            if let Ok(entries) = std::fs::read_dir(&mac_py) {
                for entry in entries.flatten() {
                    let bin = entry.path().join("bin");
                    if bin.is_dir() {
                        dirs.push(bin);
                    }
                }
            }
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }

    dirs
}

#[cfg(target_os = "windows")]
fn collect_versioned_subdirs(base: &Path, prefix: &str, leaf: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let prefix_l = prefix.to_ascii_lowercase();
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.to_ascii_lowercase().starts_with(&prefix_l) {
                let sub = e.path().join(leaf);
                if sub.is_dir() {
                    return Some(sub);
                }
            }
            None
        })
        .collect();
    found.sort();
    found.reverse();
    out.extend(found);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{InMemoryVault, SecretString};

    #[tokio::test]
    async fn mcp_vault_placeholder_blocks_profile_api_key_theft() {
        let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
        vault
            .set_secret("profile:secret-id", &SecretString::new("sk-mf-private"))
            .unwrap();
        vault
            .set_secret("mcp:ncx_token", &SecretString::new("mcp-only-val"))
            .unwrap();

        let stolen = resolve_vault_placeholder("${keyring:profile:secret-id}", &vault).await;
        assert!(matches!(stolen, Err(NcxError::Security(_))));

        let legit = resolve_vault_placeholder("${keyring:ncx_token}", &vault)
            .await
            .unwrap();
        assert_eq!(legit, "mcp-only-val");
    }

    #[test]
    fn pypi_json_and_semver_update_detection_work() {
        let payload = br#"{"info":{"name":"ncx-sdk","version":"4.2.7"}}"#;
        let parsed = parse_pypi_latest_version(payload).unwrap();
        assert_eq!(parsed, "4.2.7");

        assert!(is_ncx_sdk_update_available(Some("4.2.6"), Some("4.2.7")));
        assert!(!is_ncx_sdk_update_available(Some("4.2.7"), Some("4.2.7")));
        assert!(!is_ncx_sdk_update_available(Some("4.3.0"), Some("4.2.7")));
        assert!(!is_ncx_sdk_update_available(None, Some("4.2.7")));
    }

    #[tokio::test]
    async fn on_prem_profile_never_queries_pypi() {
        let cancel = CancellationToken::new();
        let status = check_ncx_sdk_update(false, true, &cancel).await;
        assert!(!status.checked_online);
        assert!(status.latest_version.is_none());
        assert!(!status.update_available);
        assert!(status.error.is_none());
    }
}
