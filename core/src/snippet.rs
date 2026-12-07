//! Text of an input shown inside an error message.

/// The first 40 characters of `s`, then `...` if there are more, for an error message that quotes the input.
pub(crate) fn short(s: &str) -> String {
    match s.char_indices().nth(40) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

/// `message` with every control character (a line feed, an escape, a C1 control such as U+0085) and the line and
/// paragraph separators U+2028 and U+2029 written as an escape such as `\n` or `\u{85}`.
///
/// The HTML and SVG adapters quote input in their messages, and a character reference (`&#10;`) turns into a real
/// line feed there. A message starts with `line N:`, so input must not be able to add a line of its own, or move a
/// terminal that prints it. This is applied where the adapters make their errors, so it holds for every quote and
/// not only the ones that call [`short`]. A backslash is left as it is: `\n` typed in the input reads the same as an
/// escaped line feed, but it cannot add a line.
pub(crate) fn escaped(message: String) -> String {
    let unsafe_char = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if !message.chars().any(unsafe_char) {
        return message;
    }
    let mut out = String::with_capacity(message.len() + 8);
    for c in message.chars() {
        if unsafe_char(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{escaped, short};

    #[test]
    fn short_cuts_at_40_characters_not_bytes() {
        assert_eq!(short("abc"), "abc");
        assert_eq!(short(&"é".repeat(40)), "é".repeat(40));
        assert_eq!(short(&"é".repeat(41)), format!("{}...", "é".repeat(40)));
    }

    #[test]
    fn control_characters_and_line_separators_are_escaped() {
        assert_eq!(escaped("a\nline 9: x\r\u{1b}[2J\u{7f}\u{85}\t".into()), "a\\nline 9: x\\r\\u{1b}[2J\\u{7f}\\u{85}\\t");
        assert_eq!(escaped("a\u{2028}b\u{2029}c".into()), "a\\u{2028}b\\u{2029}c");
    }

    #[test]
    fn other_text_is_returned_as_it_is() {
        for s in ["", "line 1: <img> is bad", "é ü 日本 \\n \\ \u{a0}"] {
            assert_eq!(escaped(s.into()), s);
        }
    }
}
