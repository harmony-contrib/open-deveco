//! OS-keyring backed credentials scoped to one plugin ID and workspace root.
//! Guest code supplies only an account key; the host derives the keyring
//! account from the active registry workspace so plugins cannot read each
//! other's or another workspace's secrets.

use open_deveco_core::plugin::storage::validate_key;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};

const MAX_SECRET_BYTES: usize = 4096;

/// Durable secret backend. Implementations must be isolated by exact account.
pub trait SecretVault: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<bool, String>;
}

/// In-memory vault for headless hosts and tests. It deliberately does not
/// persist across process restarts.
#[derive(Default)]
pub struct MemorySecretVault {
    entries: Mutex<BTreeMap<String, String>>,
}

impl MemorySecretVault {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretVault for MemorySecretVault {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(account)
            .cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool, String> {
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(account)
            .is_some())
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
))]
mod native {
    pub(super) struct System;

    fn entry(account: &str) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("com.opendeveco.desktop.plugins", account)
    }

    impl super::SecretVault for System {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            match entry(account).and_then(|e| e.get_password()) {
                Ok(secret) => Ok(Some(secret)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(error) => Err(format!("System keyring unavailable: {error}")),
            }
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            entry(account)
                .and_then(|e| e.set_password(secret))
                .map_err(|error| format!("System keyring unavailable: {error}"))
        }

        fn delete(&self, account: &str) -> Result<bool, String> {
            match entry(account).and_then(|e| e.delete_credential()) {
                Ok(()) => Ok(true),
                Err(keyring::Error::NoEntry) => Ok(false),
                Err(error) => Err(format!("System keyring unavailable: {error}")),
            }
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
)))]
struct Unavailable;

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", not(target_env = "ohos"))
)))]
impl SecretVault for Unavailable {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Err("System keyring unavailable on this platform".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("System keyring unavailable on this platform".into())
    }
    fn delete(&self, _: &str) -> Result<bool, String> {
        Err("System keyring unavailable on this platform".into())
    }
}

pub(super) fn system() -> Arc<dyn SecretVault> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    {
        Arc::new(native::System)
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(target_os = "linux", not(target_env = "ohos"))
    )))]
    {
        Arc::new(Unavailable)
    }
}

/// Derive the opaque keyring account. Hashing keeps plugin IDs, paths and
/// secret names out of the OS keychain labels.
pub(super) fn account(plugin: &str, workspace: &Path, key: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"open-deveco-plugin-secret-v1\0");
    hash.update(plugin.as_bytes());
    hash.update([0]);
    hash.update(workspace.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(key.as_bytes());
    format!("{:x}", hash.finalize())
}

pub(super) fn validate_value(value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > MAX_SECRET_BYTES || value.contains('\0') {
        return Err(format!(
            "Secret values must be 1–{MAX_SECRET_BYTES} bytes without NUL characters"
        ));
    }
    Ok(())
}

pub(super) fn validate(name: &str) -> Result<(), String> {
    validate_key(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_stable_and_isolated_by_plugin_workspace_and_key() {
        let workspace = Path::new("/work/alpha");
        let base = account("demo.plugin", workspace, "token");
        assert_eq!(base, account("demo.plugin", workspace, "token"));
        assert_ne!(base, account("other.plugin", workspace, "token"));
        assert_ne!(
            base,
            account("demo.plugin", Path::new("/work/beta"), "token")
        );
        assert_ne!(base, account("demo.plugin", workspace, "other"));
        assert_eq!(base.len(), 64);
    }

    #[test]
    fn secret_keys_and_values_are_bounded_and_reject_controls() {
        assert!(validate("api.token").is_ok());
        assert!(validate("").is_err());
        assert!(validate("bad\nkey").is_err());
        assert!(validate_value("token-value").is_ok());
        assert!(validate_value("").is_err());
        assert!(validate_value("line\nbreak").is_ok());
        assert!(validate_value("has\0nul").is_err());
        assert!(validate_value(&"x".repeat(MAX_SECRET_BYTES + 1)).is_err());
    }

    #[test]
    fn memory_vault_round_trips_and_deletes() {
        let vault = MemorySecretVault::new();
        assert_eq!(vault.get("account").unwrap(), None);
        vault.set("account", "secret").unwrap();
        assert_eq!(vault.get("account").unwrap().as_deref(), Some("secret"));
        assert!(vault.delete("account").unwrap());
        assert!(!vault.delete("account").unwrap());
        assert_eq!(vault.get("account").unwrap(), None);
    }
}
