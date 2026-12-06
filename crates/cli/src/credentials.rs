//! Terminal password prompt. Keychain storage lives in `stratadb_store::secrets`.

use secrecy::SecretString;

/// Prompt on the terminal. Empty input means "no password" (fall back to pgpass).
pub fn prompt(label: &str) -> Result<Option<SecretString>, String> {
    let p = rpassword::prompt_password(label).map_err(|e| format!("password prompt: {e}"))?;
    Ok(if p.is_empty() {
        None
    } else {
        Some(SecretString::from(p))
    })
}
