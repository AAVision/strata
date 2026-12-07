//! Secrets live only in the OS keychain (macOS Keychain, Windows Credential
//! Manager, Linux Secret Service). The store keeps a reference, never the
//! secret. When no keychain is available, nothing is written anywhere: callers
//! fall back to prompting, `PGPASSWORD`, or `~/.pgpass` (docs/security.md §4).
//!
//! Shared by the CLI and the desktop app, so both see the same saved passwords.

//! Each secret is read from the keychain at most once per process and then
//! kept in memory (as it would be anyway while in use): on macOS every
//! keychain read can show a password prompt, so repeated reads (one per
//! query, poll or Séance summon) meant repeated prompts.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SERVICE: &str = "strata";

/// account -> secret (`None`: known to be absent). Process memory only.
fn cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached(account: &str) -> Option<Option<String>> {
    cache().lock().ok()?.get(account).cloned()
}

fn remember(account: &str, v: Option<String>) {
    if let Ok(mut c) = cache().lock() {
        c.insert(account.to_owned(), v);
    }
}
/// Keychain service used before the rename from StrataDB; read (and copied to
/// the new service) when the new one has no entry, and deleted with it.
const LEGACY_SERVICE: &str = "stratadb";

fn account(keyring_ref: &str) -> String {
    format!("pg:{keyring_ref}")
}

/// The key for keyed value hashes (ADR-0004), created on first use. Returns
/// `None` when no keychain is available (callers fall back to a per-run key,
/// which makes hashes incomparable across runs).
pub fn value_hash_key() -> Option<String> {
    if let Some(k) = load_account("value-hash-key") {
        return Some(k);
    }
    let mut seed = Vec::new();
    for _ in 0..4 {
        seed.extend_from_slice(uuid_like().as_bytes());
    }
    let key: String = blake3::hash(&seed)
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    store_account("value-hash-key", &key).then_some(key)
}

fn uuid_like() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h.write_u128(now);
    format!("{:016x}{now}", h.finish())
}

/// AWS keys pasted for a CloudWatch source (JSON: id, secret, token), keyed by source name.
pub fn store_aws(source_name: &str, json: &str) -> bool {
    store_account(&format!("aws:{source_name}"), json)
}

pub fn load_aws(source_name: &str) -> Option<String> {
    load_account(&format!("aws:{source_name}"))
}

pub fn delete_aws(source_name: &str) {
    delete_account(&format!("aws:{source_name}"));
}

/// Store a secret. `Ok(false)` means no keychain is available (nothing was written).
pub fn store(keyring_ref: &str, secret: &str) -> bool {
    store_account(&account(keyring_ref), secret)
}

fn store_account(account: &str, secret: &str) -> bool {
    let entry = match keyring::Entry::new(SERVICE, account) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("no OS keychain available: {e}");
            return false;
        }
    };
    match entry.set_password(secret) {
        Ok(()) => {
            remember(account, Some(secret.to_owned()));
            true
        }
        Err(e) => {
            tracing::warn!("could not store secret in OS keychain: {e}");
            false
        }
    }
}

/// Load a secret, if present.
pub fn load(keyring_ref: &str) -> Option<String> {
    load_account(&account(keyring_ref))
}

fn read(service: &str, account: &str) -> Option<String> {
    let entry = keyring::Entry::new(service, account).ok()?;
    match entry.get_password() {
        Ok(p) => Some(p),
        Err(keyring::Error::NoEntry) => None,
        Err(e) => {
            tracing::warn!("could not read secret from OS keychain: {e}");
            None
        }
    }
}

fn load_account(account: &str) -> Option<String> {
    if let Some(v) = cached(account) {
        return v;
    }
    let v = read(SERVICE, account).or_else(|| {
        // Entry saved before the rename: copy it to the new service, keep the old one.
        let p = read(LEGACY_SERVICE, account)?;
        store_account(account, &p);
        Some(p)
    });
    remember(account, v.clone());
    v
}

/// Delete a secret (best effort).
pub fn delete(keyring_ref: &str) {
    delete_account(&account(keyring_ref));
}

fn delete_account(account: &str) {
    remember(account, None);
    for service in [SERVICE, LEGACY_SERVICE] {
        if let Ok(entry) = keyring::Entry::new(service, account) {
            let _ = entry.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_answers_without_the_keychain() {
        remember("t:cached", Some("s3cret".into()));
        assert_eq!(load_account("t:cached").as_deref(), Some("s3cret"));
        remember("t:absent", None);
        assert_eq!(load_account("t:absent"), None);
    }
}
