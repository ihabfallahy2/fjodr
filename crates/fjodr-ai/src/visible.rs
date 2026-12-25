/// Makes control characters and bidirectional overrides visible in plain text.
pub fn visible(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}' => {
                out.push_str(&format!("\\u{{{:04X}}}", c as u32));
            }
            c if c.is_control() => {
                out.push_str(&format!("\\u{{{:04X}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_controls_and_bidi() {
        assert_eq!(visible("a\nb"), "a\nb");
        assert_eq!(visible("a\u{0007}b"), "a\\u{0007}b");
        assert_eq!(visible("a\u{202E}b"), "a\\u{202E}b");
    }
}
