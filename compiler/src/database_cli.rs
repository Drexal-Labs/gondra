use super::{studio, Result};
use gondra::migration;
use postgres::{Client, SimpleQueryMessage};
use serde_json::{json, Value};
use std::io::{self, IsTerminal, Read, Write};

pub fn inspect(key: &str) -> Result<(String, Value)> {
    let catalog = studio::inspect(key)?;
    let text = serde_json::to_string_pretty(&catalog)?;
    Ok((text, catalog))
}

fn query(client: &mut Client, sql: &str) -> Result<(String, Value)> {
    let mut results = vec![];
    let mut display = vec![];
    let mut columns: Vec<String> = vec![];
    let mut rows = vec![];
    for message in client.simple_query(sql)? {
        match message {
            SimpleQueryMessage::RowDescription(desc) => {
                columns = desc.iter().map(|c| c.name().to_owned()).collect();
                display.push(columns.join("\t"));
            }
            SimpleQueryMessage::Row(row) => {
                let values: Vec<_> = (0..row.len())
                    .map(|i| row.get(i).map(str::to_owned))
                    .collect();
                display.push(
                    values
                        .iter()
                        .map(|v| v.as_deref().unwrap_or("NULL"))
                        .collect::<Vec<_>>()
                        .join("\t"),
                );
                rows.push(values);
            }
            SimpleQueryMessage::CommandComplete(count) => {
                display.push(format!("({count} rows)"));
                results.push(json!({"columns": columns, "rows": rows, "row_count":count}));
                columns.clear();
                rows.clear();
            }
            _ => {}
        }
    }
    Ok((display.join("\n"), json!({"results":results})))
}

#[derive(Default, PartialEq)]
enum Region {
    #[default]
    Code,
    Quoted {
        delimiter: u8,
        escapes: bool,
    },
    Dollar(Vec<u8>),
    Comment(usize),
}

#[derive(Default)]
struct Input {
    sql: String,
    region: Region,
    parentheses: usize,
    atomic_depth: usize,
    previous_begin: bool,
    ended: bool,
    explicit: bool,
}

fn ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || !byte.is_ascii()
}

fn dollar_tag(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.starts_with(b"$$") {
        return Some(&bytes[..2]);
    }
    if !bytes.get(1).is_some_and(|&b| ident_start(b)) {
        return None;
    }
    let end = bytes[1..]
        .iter()
        .position(|&b| !ident_start(b) && !b.is_ascii_digit())?
        + 1;
    (bytes[end] == b'$').then(|| &bytes[..=end])
}

impl Input {
    // Only decide when to send the buffer. PostgreSQL parses and executes the
    // original bytes. Comments and quote bodies can span any number of lines.
    fn push(&mut self, line: &str) -> bool {
        self.sql.push_str(line);
        let mut bytes = line.as_bytes();
        while let Some(&ch) = bytes.first() {
            match &mut self.region {
                Region::Dollar(marker) => {
                    if bytes.starts_with(marker) {
                        bytes = &bytes[marker.len()..];
                        self.region = Region::Code;
                    } else {
                        bytes = &bytes[1..];
                    }
                }
                Region::Quoted { delimiter, escapes } => {
                    if ch == *delimiter {
                        if bytes.get(1) == Some(delimiter) {
                            bytes = &bytes[2..];
                        } else {
                            self.region = Region::Code;
                            bytes = &bytes[1..];
                        }
                    } else if ch == b'\\' && *escapes {
                        bytes = &bytes[bytes.len().min(2)..];
                    } else if ch == b'\\' && *delimiter == b'\'' {
                        let count = bytes.iter().take_while(|&&b| b == b'\\').count();
                        // A plain string's backslash-quote depends on the server's
                        // standard_conforming_strings setting. Let the user send
                        // this buffer explicitly instead of guessing that setting.
                        if count % 2 == 1 && bytes.get(count) == Some(&b'\'') {
                            self.explicit = true;
                        }
                        bytes = &bytes[count..];
                    } else {
                        bytes = &bytes[1..];
                    }
                }
                Region::Comment(depth) => {
                    if bytes.starts_with(b"/*") {
                        *depth += 1;
                        bytes = &bytes[2..];
                    } else if bytes.starts_with(b"*/") {
                        *depth -= 1;
                        if *depth == 0 {
                            self.region = Region::Code;
                        }
                        bytes = &bytes[2..];
                    } else {
                        bytes = &bytes[1..];
                    }
                }
                Region::Code => {
                    if ch.is_ascii_whitespace() {
                        bytes = &bytes[1..];
                        continue;
                    }
                    if bytes.starts_with(b"--") {
                        break;
                    }
                    if bytes.starts_with(b"/*") {
                        self.region = Region::Comment(1);
                        bytes = &bytes[2..];
                        continue;
                    }
                    self.ended = false;
                    if ident_start(ch) {
                        let n = bytes
                            .iter()
                            .take_while(|&&b| ident_start(b) || b.is_ascii_digit() || b == b'$')
                            .count();
                        let (word, rest) = bytes.split_at(n);
                        bytes = rest;
                        if self.previous_begin && word.eq_ignore_ascii_case(b"ATOMIC") {
                            self.atomic_depth += 1;
                        } else if self.atomic_depth > 0 {
                            if word.eq_ignore_ascii_case(b"CASE") {
                                self.atomic_depth += 1;
                            } else if word.eq_ignore_ascii_case(b"END") {
                                self.atomic_depth -= 1;
                            }
                        }
                        self.previous_begin = word.eq_ignore_ascii_case(b"BEGIN");
                        if word.eq_ignore_ascii_case(b"E") && bytes.starts_with(b"'") {
                            self.region = Region::Quoted {
                                delimiter: b'\'',
                                escapes: true,
                            };
                            bytes = &bytes[1..];
                        }
                        continue;
                    }
                    self.previous_begin = false;
                    if ch == b'$' {
                        if let Some(tag) = dollar_tag(bytes) {
                            self.region = Region::Dollar(tag.to_vec());
                            bytes = &bytes[tag.len()..];
                            continue;
                        }
                    }
                    match ch {
                        b'\'' | b'"' => {
                            self.region = Region::Quoted {
                                delimiter: ch,
                                escapes: false,
                            }
                        }
                        b'(' => self.parentheses += 1,
                        b')' => self.parentheses = self.parentheses.saturating_sub(1),
                        b';' => self.ended = self.parentheses == 0 && self.atomic_depth == 0,
                        _ => {}
                    }
                    bytes = &bytes[1..];
                }
            }
        }
        self.ended && self.region == Region::Code && !self.explicit
    }
}

pub fn connect(key: &str, sql: Option<String>, interactive: bool) -> Result<(String, Value)> {
    let mut client = migration::connect_unlocked(key)?;
    if let Some(sql) = sql {
        return query(&mut client, &sql);
    }
    let mut stdin = io::stdin();
    if !stdin.is_terminal() {
        let mut sql = String::new();
        stdin.read_to_string(&mut sql)?;
        return query(&mut client, &sql);
    }
    if !interactive {
        return Err("provide --command SQL or pipe a SQL script in noninteractive mode".into());
    }
    eprintln!("Connected to PostgreSQL. End SQL with a top-level ; or enter \\g to send, \\r to clear, and \\q to quit.");
    let mut input = Input::default();
    loop {
        eprint!(
            "{}",
            if input.sql.is_empty() {
                "gondra> "
            } else {
                "      > "
            }
        );
        io::stderr().flush()?;
        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        match line.trim() {
            "\\q" => break,
            "\\r" => {
                input = Input::default();
                continue;
            }
            "\\g" => {}
            _ if !input.push(&line) => continue,
            _ => {}
        }
        if !input.sql.trim().is_empty() {
            match query(&mut client, &input.sql) {
                Ok((message, _)) => println!("{message}"),
                Err(error) => {
                    eprintln!("{}", gondra::schema::redact_credentials(&error.to_string()))
                }
            }
        }
        input = Input::default();
    }
    Ok(("Disconnected.".into(), json!({})))
}

#[cfg(test)]
mod tests {
    use super::Input;

    #[test]
    fn preserves_multiline_function_bodies_and_comments() {
        let mut input = Input::default();
        let lines = [
            "CREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $body$\n",
            "BEGIN\n",
            "  RETURN 3; -- not a dispatch point\n",
            "END;\n",
            "$body$; /* a multiline /* nested */ comment;\n",
            "still a comment */ -- finished\n",
        ];
        for (i, line) in lines.iter().enumerate() {
            assert_eq!(input.push(line), i + 1 == lines.len());
        }
        assert_eq!(input.sql, lines.concat());
    }

    #[test]
    fn honors_quotes_doubled_and_escaped_delimiters() {
        for (first, last) in [
            (
                "SELECT 'that''s a semicolon;\n",
                "more'; -- trailing comment\n",
            ),
            ("SELECT E'escaped\\' quote ;\n", "end';\n"),
            ("SELECT \"semi\"\"colon;\n", "column\";\n"),
            ("SELECT $$;\n", "$$;\n"),
            ("SELECT $Ünicode$;\n", "$Ünicode$;\n"),
        ] {
            let mut input = Input::default();
            assert!(!input.push(first));
            assert!(input.push(last));
        }
        assert!(Input::default().push("SELECT some$identifier;\n"));
        assert!(!Input::default().push("SELECT 1 -- ;\n"));
        assert!(Input::default().push("SELECT 1; SELECT 2; /* done */\n"));
        assert!(!Input::default().push("SELECT 1; SELECT 2\n"));
        assert!(!Input::default().push(r#"SELECT 'a\';"#));
    }

    #[test]
    fn keeps_parenthesized_rule_actions_and_unquoted_atomic_bodies_together() {
        let mut rule = Input::default();
        assert!(!rule.push("CREATE RULE r AS ON INSERT TO t DO (SELECT 1;\n"));
        assert!(rule.push("SELECT 2);\n"));
        let mut function = Input::default();
        assert!(!function
            .push("CREATE FUNCTION f() RETURNS int LANGUAGE SQL BEGIN /* body */ ATOMIC\n"));
        assert!(!function.push("SELECT CASE WHEN true THEN 1 ELSE 0 END;\n"));
        assert!(function.push("END;\n"));
        assert!(Input::default().push("BEGIN;\n"));
    }
}
