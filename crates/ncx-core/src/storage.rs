use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent::{Conversation, ConversationTurn};
use crate::config::{AppConfig, CURRENT_SCHEMA_VERSION, McpServerConfig};
use crate::crypto::{EncryptedEnvelope, decrypt_envelope, encrypt_envelope};
use crate::error::{NcxError, Result};

fn default_mcp_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

/// Maximum JSON file size read from local app storage (16 MiB) to guard against
/// accidental corruption or memory exhaustion.
const MAX_STORAGE_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConfigFile {
    #[serde(default = "default_mcp_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub servers: Vec<McpServerConfig>,
}

impl Default for McpConfigFile {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            servers: Vec::new(),
        }
    }
}

/// Manages atomic, pure-Rust JSON persistence inside the OS-standard NCX-Agent
/// configuration and data directories.
#[derive(Debug, Clone)]
pub struct AppStorage {
    base_dir: PathBuf,
}

impl AppStorage {
    /// Resolves the OS-standard application data directory (`%APPDATA%/ncx-agent` on Windows,
    /// `~/.config/ncx-agent` on Linux, `~/Library/Application Support/ncx-agent` on macOS).
    pub fn default_location() -> Result<Self> {
        let root = dirs::config_dir()
            .ok_or_else(|| NcxError::Storage("unable to locate OS config directory".to_owned()))?
            .join("ncx-agent");
        Self::at_dir(root)
    }

    /// Creates an `AppStorage` rooted at an explicit directory (useful for tests or portable runs).
    pub fn at_dir(base_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&base_dir)?;
        fs::create_dir_all(base_dir.join("conversations"))?;
        fs::create_dir_all(base_dir.join("skills"))?;
        fs::create_dir_all(base_dir.join("logs"))?;
        // Harden local storage ACLs across all platforms (Unix 0o700 + Windows user-only NTFS ACL).
        ncx_sandbox::harden_storage_dir_permissions(&base_dir);
        ncx_sandbox::harden_storage_dir_permissions(&base_dir.join("conversations"));
        ncx_sandbox::harden_storage_dir_permissions(&base_dir.join("logs"));
        Ok(Self { base_dir })
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn global_skills_dir(&self) -> PathBuf {
        self.base_dir.join("skills")
    }

    pub fn global_workflows_dir(&self) -> PathBuf {
        self.base_dir.join("workflows")
    }

    pub fn schedules_path(&self) -> PathBuf {
        self.base_dir.join("schedules.json")
    }

    pub fn wake_templates_path(&self) -> PathBuf {
        self.base_dir.join("wake_templates.json")
    }

    pub fn routines_path(&self) -> PathBuf {
        self.base_dir.join("routines.json")
    }

    pub fn conversations_dir(&self) -> PathBuf {
        self.base_dir.join("conversations")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.base_dir.join("logs")
    }

    pub fn memory_dir(&self) -> PathBuf {
        self.base_dir.join("memory")
    }

    pub fn generated_media_dir(&self) -> PathBuf {
        self.base_dir.join("generated")
    }

    pub fn memory_store(&self) -> Result<crate::memory::store::MemoryStore> {
        crate::memory::store::MemoryStore::new(&self.base_dir)
    }

    pub fn config_path(&self) -> PathBuf {
        self.base_dir.join("config.json")
    }

    pub fn mcp_config_path(&self) -> PathBuf {
        self.base_dir.join("mcp.json")
    }

    pub fn conversation_index_path(&self) -> PathBuf {
        self.base_dir.join("conversations_index.json")
    }

    /// Returns a strictly UUID-constrained path for an individual conversation file.
    pub fn conversation_file_path(&self, id: Uuid) -> PathBuf {
        self.conversations_dir().join(format!("{id}.json"))
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        let path = self.config_path();
        if !path.exists() {
            return Ok(AppConfig::default());
        }
        match read_json_bounded::<AppConfig>(&path) {
            Ok(mut cfg) => {
                cfg.sanitize();
                Ok(cfg)
            }
            Err(_) => {
                let _ = quarantine_corrupt_file(&path);
                Ok(AppConfig::default())
            }
        }
    }

    /// Reads JSON from `path`, quarantining corrupt files to `<name>.corrupt.<ts>.bak`
    /// so user state is never silently wiped during upgrades.
    pub fn read_json_or_quarantine<T: DeserializeOwned>(
        &self,
        path: &Path,
    ) -> (Option<T>, Option<PathBuf>) {
        if !path.exists() {
            return (None, None);
        }
        match read_json_bounded::<T>(path) {
            Ok(val) => (Some(val), None),
            Err(_) => (None, quarantine_corrupt_file(path)),
        }
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<()> {
        write_json_atomic(&self.config_path(), config)
    }

    pub fn load_mcp_config(&self) -> Result<McpConfigFile> {
        let path = self.mcp_config_path();
        if !path.exists() {
            return Ok(McpConfigFile::default());
        }
        read_json_bounded(&path)
    }

    pub fn save_mcp_config(&self, mcp: &McpConfigFile) -> Result<()> {
        write_json_atomic(&self.mcp_config_path(), mcp)
    }

    pub fn load_schedules(&self) -> crate::scheduler::SchedulesFile {
        let path = self.schedules_path();
        if !path.exists() {
            return crate::scheduler::SchedulesFile::default();
        }
        read_json_bounded(&path).unwrap_or_default()
    }

    pub fn save_schedules(&self, schedules: &crate::scheduler::SchedulesFile) -> Result<()> {
        write_json_atomic(&self.schedules_path(), schedules)
    }

    pub fn load_wake_templates(&self) -> crate::voice::WakeTemplatesFile {
        let path = self.wake_templates_path();
        if !path.exists() {
            return crate::voice::WakeTemplatesFile::default();
        }
        read_json_bounded(&path).unwrap_or_default()
    }

    pub fn save_wake_templates(&self, templates: &crate::voice::WakeTemplatesFile) -> Result<()> {
        write_json_atomic(&self.wake_templates_path(), templates)
    }

    pub fn load_routines(&self) -> crate::routines::RoutinesFile {
        let path = self.routines_path();
        if !path.exists() {
            return crate::routines::RoutinesFile::default();
        }
        read_json_bounded(&path).unwrap_or_default()
    }

    pub fn save_routines(&self, routines: &crate::routines::RoutinesFile) -> Result<()> {
        write_json_atomic(&self.routines_path(), routines)
    }

    pub fn read_json<T: DeserializeOwned>(&self, path: &Path) -> Result<T> {
        read_json_bounded(path)
    }

    pub fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> Result<()> {
        write_json_atomic(path, value)
    }

    pub fn delete_conversation_file(&self, id: Uuid) -> Result<()> {
        let path = self.conversation_file_path(id);
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    /// Saves a conversation atomically — encrypted with HKDF-SHA-512 + ChaCha20-Poly1305
    /// when `master_key` is provided, or plaintext JSON otherwise.
    pub fn save_conversation(
        &self,
        conv: &Conversation,
        master_key: Option<&[u8; 32]>,
    ) -> Result<()> {
        let path = self.conversation_file_path(conv.id);
        if let Some(key) = master_key {
            let raw = serde_json::to_vec(conv)
                .map_err(|e| NcxError::Storage(format!("failed serializing conversation: {e}")))?;
            let ctx = format!("conversation:{}", conv.id);
            let env = encrypt_envelope(key, &ctx, &raw)?;
            write_json_atomic(&path, &env)
        } else {
            write_json_atomic(&path, conv)
        }
    }

    /// Loads a conversation file, transparently decrypting `EncryptedEnvelope` payloads
    /// while remaining backwards-compatible with existing plaintext conversations.
    pub fn load_conversation(
        &self,
        id: Uuid,
        master_key: Option<&[u8; 32]>,
    ) -> Result<Conversation> {
        let path = self.conversation_file_path(id);
        let meta = fs::metadata(&path)?;
        if meta.len() > MAX_STORAGE_FILE_BYTES {
            return Err(NcxError::Storage(format!(
                "conversation file exceeds safety limit of {MAX_STORAGE_FILE_BYTES} bytes"
            )));
        }
        let bytes = fs::read(&path)?;
        if let Ok(env) = serde_json::from_slice::<EncryptedEnvelope>(&bytes)
            && env.ncx_encrypted
        {
            let key = master_key.ok_or_else(|| {
                NcxError::Security(
                    "conversation is encrypted but local master key was not found in OS Credential Vault"
                        .to_owned(),
                )
            })?;
            let ctx = format!("conversation:{id}");
            let decrypted = decrypt_envelope(key, &ctx, &env)?;
            return serde_json::from_slice(&decrypted).map_err(|e| {
                NcxError::Storage(format!("corrupt decrypted conversation JSON: {e}"))
            });
        }
        serde_json::from_slice(&bytes).map_err(|e| {
            NcxError::Storage(format!(
                "corrupt conversation JSON at '{}': {e}",
                path.display()
            ))
        })
    }

    /// Exports all saved conversations into a single JSON or Markdown archive at `dest_path`.
    pub fn export_conversations_to_path(
        &self,
        dest_path: &Path,
        markdown: bool,
        master_key: Option<&[u8; 32]>,
    ) -> Result<usize> {
        let mut conversations = Vec::new();
        if let Ok(entries) = fs::read_dir(self.conversations_dir()) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                    && let Ok(id) = Uuid::parse_str(stem)
                    && let Ok(conv) = self.load_conversation(id, master_key)
                {
                    conversations.push(conv);
                }
            }
        }
        conversations.sort_by(|a, b| b.updated_utc.cmp(&a.updated_utc));
        let count = conversations.len();

        if markdown {
            let mut out = format!("# NCX-Agent Conversation Export ({count} conversations)\n\n");
            for conv in &conversations {
                out.push_str(&format!("## {} (`{}`)\n\n", conv.title, conv.id));
                for turn in &conv.turns {
                    match turn {
                        ConversationTurn::User { content, .. } => {
                            out.push_str("### User\n\n");
                            out.push_str(content);
                            out.push_str("\n\n");
                        }
                        ConversationTurn::Assistant(a) => {
                            out.push_str(&format!("### Assistant ({})\n\n", a.model_id));
                            out.push_str(&a.content);
                            out.push_str("\n\n");
                        }
                        ConversationTurn::SystemNotice { content, .. } => {
                            out.push_str(&format!("> *Notice*: {content}\n\n"));
                        }
                    }
                }
                out.push_str("---\n\n");
            }
            fs::write(dest_path, out)?;
        } else {
            write_json_atomic(dest_path, &conversations)?;
        }
        Ok(count)
    }

    /// Deletes all saved conversations, persistent memories, index files, and rotating diagnostic logs locally.
    pub fn wipe_all_local_data(&self) -> Result<()> {
        for dir in [
            self.conversations_dir(),
            self.logs_dir(),
            self.memory_dir(),
            self.generated_media_dir(),
        ] {
            if dir.exists() {
                let _ = fs::remove_dir_all(&dir);
                let _ = fs::create_dir_all(&dir);
                ncx_sandbox::harden_storage_dir_permissions(&dir);
            }
        }
        let idx = self.conversation_index_path();
        if idx.exists() {
            let _ = fs::remove_file(idx);
        }
        let wake = self.wake_templates_path();
        if wake.exists() {
            let _ = fs::remove_file(wake);
        }
        let routines = self.routines_path();
        if routines.exists() {
            let _ = fs::remove_file(routines);
        }
        Ok(())
    }
}

/// Quarantines an unreadable or corrupt JSON file to `<name>.corrupt.<ts>.bak`
/// so user state is never silently lost during upgrades or power loss.
pub fn quarantine_corrupt_file(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let parent = path.parent()?;
    let file_name = path.file_name()?.to_string_lossy();
    let ts = jiff::Timestamp::now().as_second();
    let backup = parent.join(format!("{file_name}.corrupt.{ts}.bak"));
    if fs::rename(path, &backup).is_ok() {
        Some(backup)
    } else {
        None
    }
}

pub fn read_json_bounded<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let meta = fs::metadata(path)?;
    if meta.len() > MAX_STORAGE_FILE_BYTES {
        return Err(NcxError::Storage(format!(
            "storage file exceeds safety limit of {} bytes",
            MAX_STORAGE_FILE_BYTES
        )));
    }
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes)
        .map_err(|e| NcxError::Storage(format!("corrupt JSON at '{}': {e}", path.display())))
}

/// Writes JSON atomically using a unique sibling temporary file, `sync_all()`, and atomic rename.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| NcxError::Storage("storage path missing parent directory".to_owned()))?;
    fs::create_dir_all(parent)?;

    let serialized = serde_json::to_vec_pretty(value)
        .map_err(|e| NcxError::Storage(format!("failed to serialize JSON: {e}")))?;

    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("data"),
        Uuid::new_v4()
    );
    let tmp_path = parent.join(tmp_name);

    {
        let mut file = File::create(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        file.write_all(&serialized)?;
        file.sync_all()?;
    }

    // On Windows, `fs::rename` fails if the destination exists unless replaced; handle gracefully.
    if let Err(err) = fs::rename(&tmp_path, path) {
        if path.exists() {
            let backup_path = parent.join(format!(
                ".{}.{}.bak",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("data"),
                Uuid::new_v4()
            ));
            fs::rename(path, &backup_path)?;
            if let Err(rename_err) = fs::rename(&tmp_path, path) {
                let _ = fs::rename(&backup_path, path);
                let _ = fs::remove_file(&tmp_path);
                return Err(NcxError::Io(rename_err));
            }
            let _ = fs::remove_file(&backup_path);
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(NcxError::Io(err));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ncx-agent-test-{}", Uuid::new_v4()));
        let storage = AppStorage::at_dir(dir.clone()).unwrap();

        let mut cfg = AppConfig {
            theme: crate::config::ThemeMode::Light,
            ..AppConfig::default()
        };
        cfg.inference.num_ctx = 2_000_000; // should be clamped on load

        storage.save_config(&cfg).unwrap();
        let loaded = storage.load_config().unwrap();
        assert_eq!(loaded.theme, crate::config::ThemeMode::Light);
        assert_eq!(loaded.inference.num_ctx, crate::config::MAX_NUM_CTX);

        // Second overwrite exercises Windows atomic replacement path.
        storage.save_config(&loaded).unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn quarantines_corrupt_config_without_losing_backup() {
        let dir = std::env::temp_dir().join(format!("ncx-agent-corrupt-{}", Uuid::new_v4()));
        let storage = AppStorage::at_dir(dir.clone()).unwrap();
        fs::write(storage.config_path(), "{ not valid json").unwrap();

        let (parsed, backup) = storage.read_json_or_quarantine::<AppConfig>(&storage.config_path());
        assert!(parsed.is_none());
        let backup_path = backup.expect("corrupt file should be quarantined");
        assert!(backup_path.exists());
        assert!(!storage.config_path().exists());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn encrypted_conversation_roundtrip_export_and_wipe() {
        let dir = std::env::temp_dir().join(format!("ncx-agent-enc-{}", Uuid::new_v4()));
        let storage = AppStorage::at_dir(dir.clone()).unwrap();
        let master = [0x42u8; 32];

        let mut conv = Conversation::new();
        conv.push_user("Top secret on-prem prompt".to_owned());
        storage.save_conversation(&conv, Some(&master)).unwrap();

        // Confirm plaintext is NOT stored on disk when encrypted.
        let disk_text = fs::read_to_string(storage.conversation_file_path(conv.id)).unwrap();
        assert!(!disk_text.contains("Top secret on-prem prompt"));
        assert!(disk_text.contains("hkdf-sha512+chacha20poly1305"));

        // Confirm decryption fails without master key and succeeds with master key.
        assert!(storage.load_conversation(conv.id, None).is_err());
        let loaded = storage.load_conversation(conv.id, Some(&master)).unwrap();
        assert_eq!(loaded.turns.len(), 1);

        // Export to Markdown and verify content.
        let md_path = dir.join("export.md");
        let count = storage
            .export_conversations_to_path(&md_path, true, Some(&master))
            .unwrap();
        assert_eq!(count, 1);
        assert!(
            fs::read_to_string(&md_path)
                .unwrap()
                .contains("Top secret on-prem prompt")
        );

        // Wipe removes all conversation files.
        storage.wipe_all_local_data().unwrap();
        assert!(!storage.conversation_file_path(conv.id).exists());

        let _ = fs::remove_dir_all(dir);
    }
}
