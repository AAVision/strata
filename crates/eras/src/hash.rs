//! Keyed value hashing (ADR-0004). Categorical values are stored only as
//! 64-bit prefixes of a BLAKE3 keyed hash. The key lives in the OS keychain in
//! the app; offline evaluation uses a random per-run key.

/// Hashes values with a secret key so a copied store cannot be brute-forced offline.
#[derive(Clone)]
pub struct ValueHasher {
    key: [u8; 32],
}

impl std::fmt::Debug for ValueHasher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ValueHasher(<key redacted>)")
    }
}

impl ValueHasher {
    pub fn new(key: [u8; 32]) -> Self {
        Self { key }
    }

    /// A key derived from process randomness (std's `RandomState`) and the clock.
    /// Good enough for a per-run key whose only job is to make stored hashes
    /// unlinkable across runs; the app uses a keychain-held key instead.
    pub fn ephemeral() -> Self {
        use std::hash::{BuildHasher, Hasher};
        let mut seed = Vec::with_capacity(64);
        for i in 0..4u64 {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            seed.extend_from_slice(&h.finish().to_le_bytes());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        seed.extend_from_slice(&now.to_le_bytes());
        Self::new(*blake3::hash(&seed).as_bytes())
    }

    /// Parse a hex key as stored in the keychain.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim();
        if hex.len() != 64 {
            return None;
        }
        let mut key = [0u8; 32];
        for (i, k) in key.iter_mut().enumerate() {
            *k = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some(Self::new(key))
    }

    pub fn to_hex(&self) -> String {
        self.key.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn hash(&self, value: &str) -> u64 {
        let h = blake3::keyed_hash(&self.key, value.as_bytes());
        let mut b = [0u8; 8];
        b.copy_from_slice(&h.as_bytes()[..8]);
        // Reserve u64::MAX for the "other" bucket.
        u64::from_le_bytes(b).min(u64::MAX - 1)
    }
}

/// Short display label for a value hash: `#` + 8 hex digits.
pub fn label(h: u64) -> String {
    format!("#{:08x}", h >> 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyed_and_stable() {
        let a = ValueHasher::new([1; 32]);
        let b = ValueHasher::new([2; 32]);
        assert_eq!(a.hash("paid"), a.hash("paid"));
        assert_ne!(a.hash("paid"), b.hash("paid"));
        assert_ne!(a.hash("paid"), a.hash("PAID"));
        let r = ValueHasher::from_hex(&a.to_hex()).expect("hex");
        assert_eq!(r.hash("x"), a.hash("x"));
        assert!(!format!("{a:?}").contains("01"));
    }
}
