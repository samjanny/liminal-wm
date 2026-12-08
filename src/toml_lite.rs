//! A small, dependency-free parser for the subset of TOML that Liminal's
//! configuration needs.
//!
//! Supported: comments, `[table]` / `[a.b]` headers, bare and quoted keys,
//! basic strings (with `\" \\ \n \t \r \uXXXX \UXXXXXXXX` escapes), literal
//! strings, integers (decimal with `_`, hex `0x`), floats, booleans and
//! (possibly multi-line) arrays of those values.
//!
//! Not supported (rejected with an error, never silently misread): multi-line
//! strings, inline tables, arrays of tables, dates, dotted keys.
//!
//! The result is a flat list of `("table.key", Value)` pairs in file order.
//! Duplicate keys are an error, as in TOML.

use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Array(Vec<Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

pub type Document = Vec<(String, Value)>;

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl<'a> Parser<'a> {
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError { line: self.line, message: msg.into() })
    }

    fn peek(&mut self) -> Option<char> {
        self.chars.peek().copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.next();
        if c == Some('\n') {
            self.line += 1;
        }
        c
    }

    /// Skips spaces and tabs (not newlines).
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.bump();
        }
    }

    /// Skips whitespace, newlines and comments (used inside arrays).
    fn skip_ws_nl_comments(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\r' | '\n') => {
                    self.bump();
                }
                Some('#') => self.skip_comment(),
                _ => break,
            }
        }
    }

    fn skip_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.bump();
        }
    }

    /// After a statement: only whitespace / comment until end of line.
    fn expect_eol(&mut self) -> Result<(), ParseError> {
        self.skip_ws();
        match self.peek() {
            None => Ok(()),
            Some('#') => {
                self.skip_comment();
                Ok(())
            }
            Some('\r') => {
                self.bump();
                if self.peek() == Some('\n') {
                    self.bump();
                    Ok(())
                } else {
                    self.err("bare carriage return")
                }
            }
            Some('\n') => {
                self.bump();
                Ok(())
            }
            Some(c) => self.err(format!("unexpected character {c:?} after value")),
        }
    }

    fn parse_key(&mut self) -> Result<String, ParseError> {
        match self.peek() {
            Some('"') => {
                self.bump();
                self.parse_basic_string_body()
            }
            Some('\'') => {
                self.bump();
                self.parse_literal_string_body()
            }
            _ => {
                let mut key = String::new();
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        key.push(c);
                        self.bump();
                    } else {
                        break;
                    }
                }
                if key.is_empty() {
                    return self.err("expected a key");
                }
                if self.peek() == Some('.') {
                    return self.err("dotted keys are not supported; use a [table] header");
                }
                Ok(key)
            }
        }
    }

    fn parse_table_header(&mut self) -> Result<String, ParseError> {
        // '[' already consumed
        if self.peek() == Some('[') {
            return self.err("arrays of tables ([[...]]) are not supported");
        }
        let mut parts = Vec::new();
        loop {
            self.skip_ws();
            let mut part = String::new();
            while let Some(c) = self.peek() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    part.push(c);
                    self.bump();
                } else {
                    break;
                }
            }
            if part.is_empty() {
                return self.err("empty table name");
            }
            parts.push(part);
            self.skip_ws();
            match self.bump() {
                Some('.') => continue,
                Some(']') => break,
                _ => return self.err("expected ']' to close table header"),
            }
        }
        Ok(parts.join("."))
    }

    fn parse_basic_string_body(&mut self) -> Result<String, ParseError> {
        let mut s = String::new();
        loop {
            match self.bump() {
                None | Some('\n') => return self.err("unterminated string"),
                Some('"') => {
                    if s.is_empty() && self.peek() == Some('"') {
                        return self.err("multi-line strings are not supported");
                    }
                    return Ok(s);
                }
                Some('\\') => match self.bump() {
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some('r') => s.push('\r'),
                    Some('b') => s.push('\u{8}'),
                    Some('f') => s.push('\u{c}'),
                    Some('u') => s.push(self.parse_unicode_escape(4)?),
                    Some('U') => s.push(self.parse_unicode_escape(8)?),
                    Some(c) => return self.err(format!("invalid escape \\{c}")),
                    None => return self.err("unterminated string"),
                },
                Some(c) if (c as u32) < 0x20 && c != '\t' => {
                    return self.err("control character in string")
                }
                Some(c) => s.push(c),
            }
        }
    }

    fn parse_unicode_escape(&mut self, digits: usize) -> Result<char, ParseError> {
        let mut v: u32 = 0;
        for _ in 0..digits {
            let Some(d) = self.bump().and_then(|c| c.to_digit(16)) else {
                return self.err("invalid unicode escape");
            };
            v = v * 16 + d;
        }
        match char::from_u32(v) {
            Some(c) => Ok(c),
            None => self.err("unicode escape is not a scalar value"),
        }
    }

    fn parse_literal_string_body(&mut self) -> Result<String, ParseError> {
        let mut s = String::new();
        loop {
            match self.bump() {
                None | Some('\n') => return self.err("unterminated string"),
                Some('\'') => {
                    if s.is_empty() && self.peek() == Some('\'') {
                        return self.err("multi-line strings are not supported");
                    }
                    return Ok(s);
                }
                Some(c) => s.push(c),
            }
        }
    }

    fn parse_value(&mut self) -> Result<Value, ParseError> {
        match self.peek() {
            Some('"') => {
                self.bump();
                Ok(Value::String(self.parse_basic_string_body()?))
            }
            Some('\'') => {
                self.bump();
                Ok(Value::String(self.parse_literal_string_body()?))
            }
            Some('[') => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_ws_nl_comments();
                    if self.peek() == Some(']') {
                        self.bump();
                        break;
                    }
                    items.push(self.parse_value()?);
                    self.skip_ws_nl_comments();
                    match self.bump() {
                        Some(',') => continue,
                        Some(']') => break,
                        _ => return self.err("expected ',' or ']' in array"),
                    }
                }
                Ok(Value::Array(items))
            }
            Some('{') => self.err("inline tables are not supported"),
            Some(_) => {
                let mut tok = String::new();
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '.') {
                        tok.push(c);
                        self.bump();
                    } else {
                        break;
                    }
                }
                self.parse_scalar(&tok)
            }
            None => self.err("expected a value"),
        }
    }

    fn parse_scalar(&self, tok: &str) -> Result<Value, ParseError> {
        match tok {
            "" => return self.err("expected a value"),
            "true" => return Ok(Value::Boolean(true)),
            "false" => return Ok(Value::Boolean(false)),
            _ => {}
        }
        if tok.contains("__") || tok.starts_with('_') || tok.ends_with('_') {
            return self.err(format!("invalid number {tok:?}"));
        }
        let clean: String = tok.chars().filter(|&c| c != '_').collect();
        if let Some(hex) = clean.strip_prefix("0x") {
            return i64::from_str_radix(hex, 16)
                .map(Value::Integer)
                .or_else(|_| self.err(format!("invalid hex integer {tok:?}")));
        }
        let digits = clean.trim_start_matches(['+', '-']);
        if digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") {
            return self.err(format!("leading zeros are not allowed: {tok:?}"));
        }
        if let Ok(i) = clean.parse::<i64>() {
            return Ok(Value::Integer(i));
        }
        let is_float_syntax = clean
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
            && clean.chars().any(|c| c.is_ascii_digit());
        if is_float_syntax {
            if let Ok(f) = clean.parse::<f64>() {
                return Ok(Value::Float(f));
            }
        }
        self.err(format!("invalid value {tok:?} (strings must be quoted)"))
    }
}

/// Parses `src` into a flat list of `("table.key", value)` pairs.
pub fn parse(src: &str) -> Result<Document, ParseError> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut p = Parser { chars: src.chars().peekable(), line: 1 };
    let mut doc = Document::new();
    let mut seen_keys = HashSet::new();
    let mut seen_tables = HashSet::new();
    let mut table = String::new();
    loop {
        p.skip_ws();
        match p.peek() {
            None => break,
            Some('#') => {
                p.skip_comment();
            }
            Some('\r' | '\n') => {
                p.expect_eol()?;
            }
            Some('[') => {
                p.bump();
                table = p.parse_table_header()?;
                if !seen_tables.insert(table.clone()) {
                    return p.err(format!("table [{table}] defined twice"));
                }
                p.expect_eol()?;
            }
            Some(_) => {
                let key = p.parse_key()?;
                p.skip_ws();
                if p.bump() != Some('=') {
                    return p.err(format!("expected '=' after key {key:?}"));
                }
                p.skip_ws();
                let value = p.parse_value()?;
                let full = if table.is_empty() { key } else { format!("{table}.{key}") };
                if !seen_keys.insert(full.clone()) {
                    return p.err(format!("duplicate key {full:?}"));
                }
                doc.push((full, value));
                p.expect_eol()?;
            }
        }
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(doc: &'a Document, k: &str) -> &'a Value {
        &doc.iter().find(|(key, _)| key == k).unwrap().1
    }

    #[test]
    fn parses_tables_and_scalars() {
        let doc = parse(
            "# comment\ntop = 1\n[taskbar]\nposition = \"bottom\" # trailing\nsize = 32\nshow = true\nratio = 1.5\n[a.b]\nx = -0x10\n",
        );
        // -0x10 is not valid TOML hex; make sure it errors rather than misreads
        assert!(doc.is_err());
        let doc = parse(
            "# comment\ntop = 1\n[taskbar]\nposition = \"bottom\" # trailing\nsize = 32\nshow = true\nratio = 1.5\n[a.b]\nx = 0x10\n",
        )
        .unwrap();
        assert_eq!(get(&doc, "top"), &Value::Integer(1));
        assert_eq!(get(&doc, "taskbar.position"), &Value::String("bottom".into()));
        assert_eq!(get(&doc, "taskbar.size"), &Value::Integer(32));
        assert_eq!(get(&doc, "taskbar.show"), &Value::Boolean(true));
        assert_eq!(get(&doc, "taskbar.ratio"), &Value::Float(1.5));
        assert_eq!(get(&doc, "a.b.x"), &Value::Integer(16));
    }

    #[test]
    fn string_escapes_and_unicode() {
        let doc = parse("p = \"C:\\\\Program Files\\\\A \\\"b\\\"\"\nl = 'C:\\raw\\path'\nu = \"caf\\u00e9 \\U0001F600\"\nn = \"città\"\n").unwrap();
        assert_eq!(get(&doc, "p"), &Value::String("C:\\Program Files\\A \"b\"".into()));
        assert_eq!(get(&doc, "l"), &Value::String("C:\\raw\\path".into()));
        assert_eq!(get(&doc, "u"), &Value::String("café \u{1F600}".into()));
        assert_eq!(get(&doc, "n"), &Value::String("città".into()));
    }

    #[test]
    fn arrays_multiline_with_comments() {
        let doc = parse("a = [1, 2,\n  # c\n  3,\n]\nb = [\"x\", 'y']\ne = []\n").unwrap();
        assert_eq!(
            get(&doc, "a"),
            &Value::Array(vec![Value::Integer(1), Value::Integer(2), Value::Integer(3)])
        );
        assert_eq!(
            get(&doc, "b"),
            &Value::Array(vec![Value::String("x".into()), Value::String("y".into())])
        );
        assert_eq!(get(&doc, "e"), &Value::Array(vec![]));
    }

    #[test]
    fn crlf_and_bom() {
        let doc = parse("\u{feff}[t]\r\nk = 'v'\r\n").unwrap();
        assert_eq!(get(&doc, "t.k"), &Value::String("v".into()));
    }

    #[test]
    fn errors_have_line_numbers() {
        let e = parse("a = 1\nb = \n").unwrap_err();
        assert_eq!(e.line, 2);
        let e = parse("a = 1\na = 2\n").unwrap_err();
        assert!(e.message.contains("duplicate"));
        let e = parse("[t]\n[t]\n").unwrap_err();
        assert!(e.message.contains("twice"));
        assert!(parse("a = bare\n").is_err());
        assert!(parse("a = \"unterminated\n").is_err());
        assert!(parse("a = 1 2\n").is_err());
        assert!(parse("a = 012\n").is_err());
        assert!(parse("a = {x = 1}\n").is_err());
        assert!(parse("[[t]]\n").is_err());
        assert!(parse("a.b = 1\n").is_err());
        assert!(parse("a = \"\"\"x\"\"\"\n").is_err());
        assert!(parse("a = 1__0\n").is_err());
    }

    #[test]
    fn empty_and_comment_only() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("# only\n\n   # comments\n").unwrap().is_empty());
        assert_eq!(get(&parse("e = \"\"\n").unwrap(), "e"), &Value::String(String::new()));
    }
}
