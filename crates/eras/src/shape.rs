//! Shape classes: a value with digits mapped to `9`, lower-case letters to `a`,
//! upper-case letters to `A`, runs collapsed, punctuation and whitespace kept,
//! truncated to 32 characters. Shapes carry format, not content:
//! `(555) 123-4567` → `(9) 9-9`, `alice@example.com` → `a@a.a`.

pub const MAX_SHAPE_CHARS: usize = 32;

pub fn shape(value: &str) -> String {
    let mut out = String::with_capacity(16);
    let mut last: Option<char> = None;
    let mut n = 0;
    for c in value.chars() {
        let class = if c.is_ascii_digit() {
            '9'
        } else if c.is_lowercase() {
            'a'
        } else if c.is_uppercase() {
            'A'
        } else if c.is_alphabetic() {
            // Scripts without case.
            'a'
        } else if c == '\t' || c == '\n' || c == '\r' {
            '_'
        } else if c.is_whitespace() {
            ' '
        } else if c.is_ascii() {
            c
        } else {
            '?'
        };
        // Collapse runs of the same letter/digit class; punctuation is kept as is
        // except that runs of spaces collapse too (a double space is a trait, see `Traits`).
        if last == Some(class) && matches!(class, '9' | 'a' | 'A' | ' ' | '?' | '_') {
            continue;
        }
        out.push(class);
        last = Some(class);
        n += 1;
        if n >= MAX_SHAPE_CHARS {
            out.push('…');
            break;
        }
    }
    if out.is_empty() {
        out.push_str("<empty>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples() {
        assert_eq!(shape("(555) 123-4567"), "(9) 9-9");
        assert_eq!(shape("+1-555-123-4567"), "+9-9-9-9");
        assert_eq!(shape("alice@example.com"), "a@a.a");
        assert_eq!(shape("alice@example.com "), "a@a.a ");
        assert_eq!(shape("pending"), "a");
        assert_eq!(shape("PENDING"), "A");
        assert_eq!(shape("Ünïcode"), "Aa");
        assert_eq!(shape(""), "<empty>");
        assert!(shape(&"a.".repeat(100)).chars().count() <= MAX_SHAPE_CHARS + 1);
    }
}
