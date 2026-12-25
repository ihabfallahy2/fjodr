use serde_json::Value;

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

/// Writes a JSON value for people: every field, texts with their real line breaks.
/// Lines inside a value are indented, so a value cannot pass for another field.
pub fn describe(value: &Value) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out.trim_end().to_string()
}

fn write(value: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let mut field = |name: &str, value: &Value| {
        out.push_str(&pad);
        out.push_str(name);
        match value {
            Value::String(s) if !s.contains('\n') => out.push_str(&format!(" {s}\n")),
            Value::String(_) | Value::Object(_) | Value::Array(_) => {
                out.push('\n');
                write(value, depth + 1, out);
            }
            other => out.push_str(&format!(" {other}\n")),
        }
    };
    match value {
        Value::Object(map) => map
            .iter()
            .for_each(|(k, v)| field(&format!("{}:", k.replace('\n', "\\n")), v)),
        Value::Array(list) => list.iter().for_each(|v| field("-", v)),
        Value::String(s) => s
            .split('\n')
            .for_each(|line| out.push_str(&format!("{pad}{line}\n"))),
        other => out.push_str(&format!("{pad}{other}\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn describes_every_field_and_no_value_fakes_one() {
        let v = json!({"path": "/a", "text": "x\nreplace_all: false", "replace_all": true});
        let shown = describe(&v);
        assert!(shown.contains("path: /a"));
        assert!(shown.contains("\n  replace_all: false"));
        assert!(shown.lines().any(|l| l == "replace_all: true"));
        assert_eq!(
            describe(&json!([{"path": "a"}, {"path": "b"}])),
            "-\n  path: a\n-\n  path: b"
        );
    }

    #[test]
    fn shows_controls_and_bidi() {
        assert_eq!(visible("a\nb"), "a\nb");
        assert_eq!(visible("a\u{0007}b"), "a\\u{0007}b");
        assert_eq!(visible("a\u{202E}b"), "a\\u{202E}b");
    }
}
