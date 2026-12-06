//! Secrets live only in the OS keychain (macOS Keychain, Windows Credential
//! Manager, Linux Secret Service). The store keeps a reference, never the
//! secret. When no keychain is available, nothing is written anywhere: callers
//! fall back to prompting, `PGPASSWORD`, or `~/.pgpass` (docs/security.md §4).
//!
//! Shared by the CLI and the desktop app, so both see the same saved passwords.

const SERVICE: &str = "stratadb";

fn account(keyring_ref: &str) -> String {
    format!("pg:{keyring_ref}")
}

/// Store a secret. `Ok(false)` means no keychain is available (nothing was written).
pub fn store(keyring_ref: &str, secret: &str) -> bool {
    let entry = match keyring::Entry::new(SERVICE, &account(keyring_ref)) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("no OS keychain available: {e}");
            return false;
        }
    };
    match entry.set_password(secret) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("could not store secret in OS keychain: {e}");
            false
        }
    }
}

/// Load a secret, if present.
pub fn load(keyring_ref: &str) -> Option<String> {
    let entry = keyring::Entry::new(SERVICE, &account(keyring_ref)).ok()?;
    match entry.get_password() {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!("could not read secret from OS keychain: {e}");
            None
        }
    }
}

/// Delete a secret (best effort).
pub fn delete(keyring_ref: &str) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, &account(keyring_ref)) {
        let _ = entry.delete_credential();
    }
}
