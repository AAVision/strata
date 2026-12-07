//! 64-bit ids (hashes) as JSON strings, so they survive JavaScript (exact
//! only to 2^53). Reading accepts strings and numbers, so reports stored
//! before this change still load.

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serializer};

pub fn serialize<S: Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    d.deserialize_any(U64Visitor)
}

struct U64Visitor;

impl Visitor<'_> for U64Visitor {
    type Value = u64;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an unsigned 64-bit integer as a string or number")
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<u64, E> {
        Ok(v)
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<u64, E> {
        u64::try_from(v).map_err(E::custom)
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<u64, E> {
        v.parse().map_err(E::custom)
    }
}

#[derive(Deserialize)]
struct Wrapped(#[serde(deserialize_with = "deserialize")] u64);

pub mod vec {
    use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};

    pub fn serialize<S: Serializer>(v: &[u64], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(v.len()))?;
        for x in v {
            seq.serialize_element(&x.to_string())?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u64>, D::Error> {
        Ok(Vec::<super::Wrapped>::deserialize(d)?
            .into_iter()
            .map(|w| w.0)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct T {
        #[serde(with = "super")]
        a: u64,
        #[serde(with = "super::vec")]
        b: Vec<u64>,
    }

    #[test]
    fn strings_out_strings_or_numbers_in() {
        let t = T {
            a: u64::MAX,
            b: vec![1, u64::MAX - 1],
        };
        let j = serde_json::to_string(&t).unwrap_or_default();
        assert_eq!(
            j,
            r#"{"a":"18446744073709551615","b":["1","18446744073709551614"]}"#
        );
        assert_eq!(
            serde_json::from_str::<T>(&j).ok(),
            Some(T {
                a: u64::MAX,
                b: vec![1, u64::MAX - 1]
            })
        );
        // Stored before the change: plain numbers.
        assert_eq!(
            serde_json::from_str::<T>(r#"{"a":5,"b":[7]}"#).ok(),
            Some(T { a: 5, b: vec![7] })
        );
    }
}
