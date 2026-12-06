//! PostgreSQL COPY text-format encoding.

/// Append one field, escaped for COPY text format. `None` is `\N`.
pub fn push_field(line: &mut String, value: Option<&str>) {
    if !line.is_empty() {
        line.push('\t');
    }
    match value {
        None => line.push_str("\\N"),
        Some(v) => {
            for ch in v.chars() {
                match ch {
                    '\\' => line.push_str("\\\\"),
                    '\t' => line.push_str("\\t"),
                    '\n' => line.push_str("\\n"),
                    '\r' => line.push_str("\\r"),
                    c => line.push(c),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_specials_and_nulls() {
        let mut l = String::new();
        push_field(&mut l, Some("a\tb"));
        push_field(&mut l, None);
        push_field(&mut l, Some("back\\slash\nnew"));
        assert_eq!(l, "a\\tb\t\\N\tback\\\\slash\\nnew");
    }
}
