use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{AppConfig, McpServerConfig};
use crate::error::{NcxError, Result};

/// Maximum JSON file size read from local app storage (16 MiB) to guard against
/// accidental corruption or memory exhaustion.
const MAX_STORAGE_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpConfigFile {
    #[serde(default)]
    pub servers: Vec<McpServerConfig>,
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&base_dir, fs::Permissions::from_mode(0o700));
            let _ = fs::set_permissions(
                base_dir.join("conversations"),
                fs::Permissions::from_mode(0o700),
            );
        }
        Ok(Self { base_dir })
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn global_skills_dir(&self) -> PathBuf {
        self.base_dir.join("skills")
    }

    pub fn conversations_dir(&self) -> PathBuf {
        self.base_dir.join("conversations")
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
        let mut cfg: AppConfig = read_json_bounded(&path)?;
        cfg.sanitize();
        Ok(cfg)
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
        cfg.inference.num_ctx = 999_999; // should be clamped on load

        storage.save_config(&cfg).unwrap();
        let loaded = storage.load_config().unwrap();
        assert_eq!(loaded.theme, crate::config::ThemeMode::Light);
        assert_eq!(loaded.inference.num_ctx, 131_072);

        // Second overwrite exercises Windows atomic replacement path.
        storage.save_config(&loaded).unwrap();
        let _ = fs::remove_dir_all(dir);
    }
}
