use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{NcxError, Result};

const SERVICE_NAME: &str = "ncx-agent";

/// Memory-scrubbed secret wrapper.
///
/// - Automatically zeroizes heap bytes on drop (`ZeroizeOnDrop`).
/// - `Debug` and `Display` ALWAYS render `[REDACTED]` so secrets cannot leak into
///   logs, panics, or error chains.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretString {
    inner: String,
}

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            inner: value.into(),
        }
    }

    pub fn expose_secret(&self) -> &str {
        &self.inner
    }

    pub fn is_empty(&self) -> bool {
        self.inner.trim().is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Abstract credential store allowing OS Credential Manager in production and
/// deterministic in-memory isolation in unit tests.
pub trait SecretVault: Send + Sync {
    fn set_secret(&self, account: &str, secret: &SecretString) -> Result<()>;
    fn get_secret(&self, account: &str) -> Result<Option<SecretString>>;
    fn delete_secret(&self, account: &str) -> Result<()>;
    fn has_secret(&self, account: &str) -> Result<bool> {
        Ok(self.get_secret(account)?.is_some())
    }
}

static STORE_INIT: OnceLock<std::result::Result<(), String>> = OnceLock::new();

fn ensure_os_keyring_store() -> Result<()> {
    let init = STORE_INIT.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            let store = windows_native_keyring_store::Store::new()
                .map_err(|e| format!("failed to initialize Windows Credential Manager: {e}"))?;
            keyring_core::set_default_store(store);
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            let store = apple_native_keyring_store::keychain::Store::new()
                .map_err(|e| format!("failed to initialize macOS Keychain: {e}"))?;
            keyring_core::set_default_store(store);
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            let store = linux_keyutils_keyring_store::Store::new()
                .map_err(|e| format!("failed to initialize Linux Kernel Keyutils store: {e}"))?;
            keyring_core::set_default_store(store);
            Ok(())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            Err("unsupported OS for native keyring store".to_owned())
        }
    });

    init.clone().map_err(NcxError::Vault)
}

fn validate_account_key(account: &str) -> Result<()> {
    if account.is_empty() || account.len() > 128 {
        return Err(NcxError::Vault(
            "invalid vault account key length".to_owned(),
        ));
    }
    if !account
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.'))
    {
        return Err(NcxError::Vault(
            "vault account key contains disallowed characters".to_owned(),
        ));
    }
    Ok(())
}

/// Production credential vault backed by the native OS Credential Manager.
#[derive(Debug, Default, Clone)]
pub struct OsKeyringVault;

impl OsKeyringVault {
    pub fn new() -> Self {
        Self
    }

    /// Runs a blocking OS Keyring get on Tokio's blocking thread pool so async workers never stall.
    pub async fn get_secret_async(
        vault: Arc<dyn SecretVault>,
        account: String,
    ) -> Result<Option<SecretString>> {
        tokio::task::spawn_blocking(move || vault.get_secret(&account))
            .await
            .map_err(|e| NcxError::Vault(format!("vault task join failure: {e}")))?
    }

    /// Runs a blocking OS Keyring set on Tokio's blocking thread pool.
    pub async fn set_secret_async(
        vault: Arc<dyn SecretVault>,
        account: String,
        secret: SecretString,
    ) -> Result<()> {
        tokio::task::spawn_blocking(move || vault.set_secret(&account, &secret))
            .await
            .map_err(|e| NcxError::Vault(format!("vault task join failure: {e}")))?
    }

    /// Runs a blocking OS Keyring delete on Tokio's blocking thread pool.
    pub async fn delete_secret_async(vault: Arc<dyn SecretVault>, account: String) -> Result<()> {
        tokio::task::spawn_blocking(move || vault.delete_secret(&account))
            .await
            .map_err(|e| NcxError::Vault(format!("vault task join failure: {e}")))?
    }
}

impl SecretVault for OsKeyringVault {
    fn set_secret(&self, account: &str, secret: &SecretString) -> Result<()> {
        validate_account_key(account)?;
        ensure_os_keyring_store()?;
        let entry = keyring_core::Entry::new(SERVICE_NAME, account)
            .map_err(|e| NcxError::Vault(format!("failed to create keyring entry: {e}")))?;
        entry
            .set_password(secret.expose_secret())
            .map_err(|e| NcxError::Vault(format!("failed to save credential to OS vault: {e}")))
    }

    fn get_secret(&self, account: &str) -> Result<Option<SecretString>> {
        validate_account_key(account)?;
        ensure_os_keyring_store()?;
        let entry = keyring_core::Entry::new(SERVICE_NAME, account)
            .map_err(|e| NcxError::Vault(format!("failed to open keyring entry: {e}")))?;
        match entry.get_password() {
            Ok(pw) => Ok(Some(SecretString::new(pw))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(NcxError::Vault(format!(
                "failed to read credential from OS vault: {e}"
            ))),
        }
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        validate_account_key(account)?;
        ensure_os_keyring_store()?;
        let entry = keyring_core::Entry::new(SERVICE_NAME, account)
            .map_err(|e| NcxError::Vault(format!("failed to open keyring entry: {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(NcxError::Vault(format!(
                "failed to delete credential from OS vault: {e}"
            ))),
        }
    }
}

/// Thread-safe in-memory vault for automated unit and integration tests.
#[derive(Debug, Default)]
pub struct InMemoryVault {
    entries: Mutex<HashMap<String, SecretString>>,
}

impl InMemoryVault {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretVault for InMemoryVault {
    fn set_secret(&self, account: &str, secret: &SecretString) -> Result<()> {
        validate_account_key(account)?;
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| NcxError::Vault("in-memory vault lock poisoned".to_owned()))?;
        guard.insert(account.to_owned(), secret.clone());
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Option<SecretString>> {
        validate_account_key(account)?;
        let guard = self
            .entries
            .lock()
            .map_err(|_| NcxError::Vault("in-memory vault lock poisoned".to_owned()))?;
        Ok(guard.get(account).cloned())
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        validate_account_key(account)?;
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| NcxError::Vault("in-memory vault lock poisoned".to_owned()))?;
        guard.remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let s = SecretString::new("sk-mf-super-secret-value-12345");
        assert!(!format!("{s:?}").contains("super-secret"));
        assert!(!format!("{s}").contains("super-secret"));
        assert_eq!(format!("{s}"), "[REDACTED]");
        assert_eq!(s.expose_secret(), "sk-mf-super-secret-value-12345");
    }

    #[test]
    fn in_memory_vault_crud_and_key_validation() {
        let vault = InMemoryVault::new();
        assert!(vault.set_secret("../bad", &SecretString::new("x")).is_err());

        vault
            .set_secret("profile:test-1", &SecretString::new("sk-ncx-123"))
            .unwrap();
        assert_eq!(
            vault
                .get_secret("profile:test-1")
                .unwrap()
                .unwrap()
                .expose_secret(),
            "sk-ncx-123"
        );
        vault.delete_secret("profile:test-1").unwrap();
        assert!(vault.get_secret("profile:test-1").unwrap().is_none());
    }
}
