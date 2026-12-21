//! Platform-abstracted credential store (Windows Credential Manager / DPAPI via `keyring`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::VaultStoreError;

/// Credential namespace used in Windows Credential Manager.
pub const SERVICE_NAME: &str = "io.github.quarkoad.desktop";
/// Key storing the serialized Quark Drive cookie header (`__pus`, `__puus`, etc.).
pub const KEY_QUARK_COOKIE: &str = "quark_cookie";
/// Key storing the user's vault encryption password.
pub const KEY_VAULT_PASSWORD: &str = "vault_password";
/// Key storing the user's optional custom vault salt (`password2`).
pub const KEY_VAULT_SALT: &str = "vault_salt";

/// Platform-abstracted secret store. Secrets must never be written to SQLite, logs, or configs.
pub trait CredentialStore: Send + Sync {
    fn get_secret(&self, key: &str) -> Result<Option<String>, VaultStoreError>;
    fn set_secret(&self, key: &str, value: &str) -> Result<(), VaultStoreError>;
    fn delete_secret(&self, key: &str) -> Result<(), VaultStoreError>;
}

/// In-memory credential store intended for unit tests and non-Windows host development.
#[derive(Default)]
pub struct MemoryCredentialStore {
    inner: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, VaultStoreError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        Ok(guard.get(key).cloned())
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), VaultStoreError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        guard.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete_secret(&self, key: &str) -> Result<(), VaultStoreError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        guard.remove(key);
        Ok(())
    }
}

/// Windows Credential Manager / DPAPI backend powered by `keyring` (`windows-native`).
#[cfg(windows)]
pub struct WindowsKeyringStore;

#[cfg(windows)]
impl CredentialStore for WindowsKeyringStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, VaultStoreError> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)
            .map_err(|e| VaultStoreError::Credential(e.to_string()))?;
        match entry.get_password() {
            Ok(val) => Ok(Some(val)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(VaultStoreError::Credential(e.to_string())),
        }
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), VaultStoreError> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)
            .map_err(|e| VaultStoreError::Credential(e.to_string()))?;
        entry
            .set_password(value)
            .map_err(|e| VaultStoreError::Credential(e.to_string()))
    }

    fn delete_secret(&self, key: &str) -> Result<(), VaultStoreError> {
        let entry = keyring::Entry::new(SERVICE_NAME, key)
            .map_err(|e| VaultStoreError::Credential(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(VaultStoreError::Credential(e.to_string())),
        }
    }
}

/// Returns the default platform credential store (`WindowsKeyringStore` on Windows).
pub fn default_credential_store() -> Arc<dyn CredentialStore> {
    #[cfg(windows)]
    {
        Arc::new(WindowsKeyringStore)
    }
    #[cfg(not(windows))]
    {
        Arc::new(MemoryCredentialStore::default())
    }
}
