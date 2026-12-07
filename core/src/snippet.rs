//! Text of an input shown inside an error message.

/// The first 40 characters of `s`, then `...` if there are more, for an error message that quotes the input.
/// A control character (a line feed, an escape, a carriage return) is written as an escape such as `\n`, so text in the
/// input can neither add a line to the message, which starts with `line N:`, nor move a terminal that prints it.
pub(crate) fn short(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    for c in chars.by_ref().take(40) {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn cuts_at_40_characters_not_bytes() {
        assert_eq!(short("abc"), "abc");
        assert_eq!(short(&"é".repeat(40)), "é".repeat(40));
        assert_eq!(short(&"é".repeat(41)), format!("{}...", "é".repeat(40)));
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(short("a\nline 9: x\r\u{1b}[2J\u{7f}\u{85}\t"), "a\\nline 9: x\\r\\u{1b}[2J\\u{7f}\\u{85}\\t");
    }

    #[test]
    fn escapes_are_counted_as_the_characters_they_stand_for() {
        assert_eq!(short(&"\n".repeat(41)), format!("{}...", "\\n".repeat(40)));
    }
}
