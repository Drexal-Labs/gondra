use super::{schema, Result};

struct Token<'a> {
    text: &'a str,
    line: usize,
}

fn tokens(source: &str) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut line = 1;
    let mut out = Vec::new();
    while i < bytes.len() {
        let start = i;
        let first = source[i..].chars().next().unwrap();
        if first.is_whitespace() {
            line += usize::from(first == '\n');
            i += first.len_utf8();
            continue;
        }
        if source[i..].starts_with("//") {
            i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
        } else if first == '"' {
            i += 1;
            while i < bytes.len() {
                let ch = bytes[i];
                i += 1;
                if ch == b'\\' {
                    i = (i + 1).min(bytes.len())
                } else if ch == b'"' {
                    break;
                }
            }
        } else if first.is_ascii_alphanumeric() || first == '_' || first == '-' {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
        } else {
            i += first.len_utf8();
        }
        out.push(Token {
            text: &source[start..i],
            line,
        });
    }
    out
}
fn expression(t: &[&str], mut i: usize) -> usize {
    // Skip an identifier/literal and its balanced argument list.
    i += 1;
    if t.get(i) == Some(&"(") {
        let mut depth = 0;
        while i < t.len() {
            match t[i] {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => (),
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
    }
    i
}
fn members(t: &[&str]) -> Vec<bool> {
    let mut start = vec![false; t.len()];
    let mut i = 0;
    while i < t.len() {
        let decl = t[i];
        i += 3; // declaration name {
        while i < t.len() && t[i] != "}" {
            start[i] = true;
            match decl {
                "model" if t[i] == "@" => {
                    i += 2;
                    i = expression(t, i);
                }
                "model" => {
                    i += 2;
                    if t.get(i) == Some(&"?") {
                        i += 1;
                    } else if t.get(i) == Some(&"[") {
                        i += 2;
                    }
                    while t.get(i) == Some(&"@") && t.get(i + 1) != Some(&"@") {
                        i = expression(t, i + 1);
                    }
                }
                "enum" => {
                    i += 1;
                }
                _ => {
                    i = expression(t, i + 2);
                }
            }
        }
        i += 1;
    }
    start
}
pub fn format(source: &str) -> Result<String> {
    let original = schema::parse(source)?;
    let all = tokens(source);
    let meaningful = all
        .iter()
        .filter(|t| !t.text.starts_with("//"))
        .map(|t| t.text)
        .collect::<Vec<_>>();
    let starts = members(&meaningful);
    let mut out = String::new();
    let mut depth = 0;
    let mut i = 0;
    let mut prev = "";
    let mut prev_line = 0;
    for token in all {
        let s = token.text;
        if s.starts_with("//") {
            if token.line == prev_line && !out.ends_with('\n') {
                out.push(' ');
            } else {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if depth > 0 {
                    out.push_str("  ");
                }
            }
            out.push_str(s);
            out.push('\n');
            prev_line = token.line;
            continue;
        }
        if s == "}" {
            depth = 0;
        }
        let block =
            matches!(s, "model" | "enum" | "datasource" | "generator") && depth == 0 && prev == "}";
        if starts[i] || s == "}" || block {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if block {
                out.push('\n');
            }
        }
        if out.ends_with('\n') && depth > 0 {
            out.push_str("  ");
        } else if !out.is_empty() && !out.ends_with('\n') {
            let attached = matches!(s, "(" | ")" | "]" | "," | ":" | "?")
                || matches!(prev, "(" | "[" | "@")
                || (s == "[" && prev != ":" && prev != "=");
            if !attached {
                out.push(' ');
            }
        }
        out.push_str(s);
        if s == "{" {
            depth = 1;
        }
        prev = s;
        prev_line = token.line;
        i += 1;
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if schema::parse(&out)? != original {
        return Err("formatting changed the schema semantics".into());
    }
    Ok(out)
}
