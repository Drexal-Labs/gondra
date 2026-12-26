//! Remove PostgreSQL credentials before rendering diagnostics or subprocess output.
use regex::Regex;
use std::sync::LazyLock;

static URI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bpostgres(?:ql)?://[^\s\x1b<>\x22`]+"#).expect("valid URI pattern")
});
static PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b((?:ssl)?password\s*=\s*)(?:'(?:\\[\s\S]|[^'\\])*(?:'|$)|"(?:\\[\s\S]|[^"\\])*(?:"|$)|(?:\\[\s\S]|[^\s;,])+)"#).expect("valid conninfo pattern")
});

pub fn redact_credentials(text: &str) -> String {
    let without_urls = URI.replace_all(text, "postgresql://[REDACTED]");
    PASSWORD
        .replace_all(&without_urls, "${1}[REDACTED]")
        .into_owned()
}

/// Preserve character positions used by the lexer and diagnostic labels. Literal
/// values may be credentials even when the schema has invalid or incomplete syntax.
pub(super) fn diagnostic_source(source: &str) -> String {
    let mut masked = String::with_capacity(source.len());
    let mut quoted = false;
    let mut escaped = false;
    let mut comment = false;
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        if comment {
            if ch == '\n' {
                comment = false;
                masked.push(ch);
            } else {
                masked.push('*');
            }
        } else if quoted {
            if ch == '"' && !escaped {
                quoted = false;
                masked.push(ch);
            } else if ch == '\n' {
                masked.push(ch);
                escaped = false;
            } else {
                masked.push('*');
                escaped = ch == '\\' && !escaped;
            }
        } else if ch == '/' && chars.peek() == Some(&'/') {
            chars.next();
            masked.push_str("//");
            comment = true;
        } else {
            quoted = ch == '"';
            masked.push(ch);
            escaped = false;
        }
    }
    masked
}
