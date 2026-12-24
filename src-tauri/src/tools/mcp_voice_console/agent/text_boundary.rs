/// Byte-safe UTF-8 prefix (at most `max_bytes` bytes, never splits a scalar value).
pub fn utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Byte-safe UTF-8 suffix: last `max_bytes` bytes of `text`, aligned to a char boundary.
pub fn utf8_suffix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_does_not_split_cyrillic() {
        let s = "Создай модель лодки";
        let prefix = utf8_prefix(s, 54);
        assert!(prefix.ends_with('л') || prefix.len() < 54);
        assert!(std::str::from_utf8(prefix.as_bytes()).is_ok());
    }

    #[test]
    fn suffix_does_not_split_cyrillic() {
        let s = format!("{}{}", "x".repeat(3400), "Создай модель лодки");
        let tail = utf8_suffix(&s, 500);
        assert!(tail.contains('л') || tail.starts_with("Создай"));
        assert!(std::str::from_utf8(tail.as_bytes()).is_ok());
    }
}
