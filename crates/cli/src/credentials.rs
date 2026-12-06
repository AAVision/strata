//! Secrets live in the OS keychain (macOS Keychain, Windows Credential Manager,
//! Linux Secret Service). When no keychain is available, nothing is written to
//! disk: the password is prompted for each session, or taken from libpq's
//! `PGPASSWORD` / `~/.pgpass` (handled by SQLx). See docs/security.md §4.

use secrecy::SecretString;

const SERVICE: &str = "stratadb";

fn account(keyring_ref: &str) -> String {
    format!("pg:{keyring_ref}")
}

/// Try to store a secret. Returns `Ok(false)` when no keychain is available.
pub fn store(keyring_ref: &str, password: &str) -> Result<bool, String> {
    let entry = match keyring::Entry::new(SERVICE, &account(keyring_ref)) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("no OS keychain available: {e}");
            return Ok(false);
        }
    };
    match entry.set_password(password) {
        Ok(()) => Ok(true),
        Err(e) => {
            tracing::warn!("could not store password in OS keychain: {e}");
            Ok(false)
        }
    }
}

pub fn load(keyring_ref: &str) -> Option<SecretString> {
    let entry = keyring::Entry::new(SERVICE, &account(keyring_ref)).ok()?;
    match entry.get_password() {
        Ok(p) => Some(SecretString::from(p)),
        Err(e) => {
            tracing::warn!("could not read password from OS keychain: {e}");
            None
        }
    }
}

pub fn delete(keyring_ref: &str) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, &account(keyring_ref)) {
        let _ = entry.delete_credential();
    }
}

/// Prompt on the terminal. Empty input means "no password" (fall back to pgpass).
pub fn prompt(label: &str) -> Result<Option<SecretString>, String> {
    let p = rpassword::prompt_password(label).map_err(|e| format!("password prompt: {e}"))?;
    Ok(if p.is_empty() {
        None
    } else {
        Some(SecretString::from(p))
    })
}
