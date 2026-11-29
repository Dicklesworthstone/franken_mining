//! Strict, bounded, canonical RFC 8259 JSON parser and serializer (`BD-244`).
//! Determinism: BitwisePortable

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fmine_evidence::{Refusal, RefusalCode};

/// Maximum JSON payload size accepted by the MCP server (`4 MiB`).
pub const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;

/// Maximum JSON nesting depth accepted by the MCP parser.
pub const MAX_JSON_DEPTH: usize = 64;

/// Canonical JSON AST using `BTreeMap` for deterministic key ordering (`INV-010`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    /// Non-integer JSON number preserved verbatim as validated RFC 8259 lexeme.
    Number(String),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    #[must_use]
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|map| map.get(key))
    }

    /// Build a JSON object from `(key, value)` pairs in deterministic `BTreeMap` order.
    #[must_use]
    pub fn object<const N: usize>(entries: [(&str, JsonValue); N]) -> Self {
        let mut map = BTreeMap::new();
        for (k, v) in entries {
            map.insert(k.to_string(), v);
        }
        Self::Object(map)
    }
}

fn json_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::OutsidePhysicalDomain109,
        format!("fmine-mcp json: {}", detail.into()),
    )
}

/// Escape a string according to RFC 8259 without surrounding quotes.
#[must_use]
pub fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Serialize a [`JsonValue`] into compact, canonical UTF-8 JSON (`BTreeMap` sorted keys).
#[must_use]
pub fn to_canonical_json(value: &JsonValue) -> String {
    let mut out = String::new();
    write_json(value, &mut out);
    out
}

fn write_json(value: &JsonValue, out: &mut String) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Int(v) => {
            let _ = write!(out, "{v}");
        }
        JsonValue::Number(lex) => out.push_str(lex),
        JsonValue::Str(s) => {
            out.push('"');
            out.push_str(&escape_json_str(s));
            out.push('"');
        }
        JsonValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('"');
                out.push_str(&escape_json_str(k));
                out.push_str("\":");
                write_json(v, out);
            }
            out.push('}');
        }
    }
}

/// Parse strict RFC 8259 JSON with bounded byte length (`MAX_JSON_BYTES`) and depth (`MAX_JSON_DEPTH`).
pub fn parse_json(input: &str) -> Result<JsonValue, Refusal> {
    if input.len() > MAX_JSON_BYTES {
        return Err(json_err(format!(
            "payload length {} exceeds MAX_JSON_BYTES ({MAX_JSON_BYTES})",
            input.len()
        )));
    }
    let mut parser = Parser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(json_err(format!(
            "unexpected trailing content at byte {}",
            parser.pos
        )));
    }
    Ok(val)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Result<u8, Refusal> {
        let b = self
            .bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| json_err("unexpected end of input"))?;
        self.pos += 1;
        Ok(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, Refusal> {
        if depth > MAX_JSON_DEPTH {
            return Err(json_err(format!(
                "JSON nesting depth exceeds MAX_JSON_DEPTH ({MAX_JSON_DEPTH})"
            )));
        }
        self.skip_ws();
        let b = self
            .peek()
            .ok_or_else(|| json_err("expected JSON value, found EOF"))?;
        match b {
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            b't' => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            b'"' => self.parse_string().map(JsonValue::Str),
            b'[' => self.parse_array(depth + 1),
            b'{' => self.parse_object(depth + 1),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(json_err(format!(
                "unexpected byte 0x{other:02x} at offset {}",
                self.pos
            ))),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), Refusal> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(json_err(format!("invalid literal at offset {}", self.pos)))
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, Refusal> {
        let mut acc = 0u16;
        for _ in 0..4 {
            let b = self.next_byte()?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => {
                    return Err(json_err(format!(
                        "invalid \\uXXXX hex digit at {}",
                        self.pos
                    )));
                }
            };
            acc = (acc << 4) | digit;
        }
        Ok(acc)
    }

    fn parse_string(&mut self) -> Result<String, Refusal> {
        if self.next_byte()? != b'"' {
            return Err(json_err("expected opening quote"));
        }
        let mut out = String::new();
        loop {
            let b = self.next_byte()?;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = self.next_byte()?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate must be followed by \uXXXX low surrogate.
                                if self.next_byte()? != b'\\' || self.next_byte()? != b'u' {
                                    return Err(json_err("unpaired UTF-16 high surrogate"));
                                }
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(json_err("invalid UTF-16 low surrogate"));
                                }
                                let cp = 0x1_0000
                                    + ((u32::from(code) - 0xD800) << 10)
                                    + (u32::from(low) - 0xDC00);
                                let ch = char::from_u32(cp)
                                    .ok_or_else(|| json_err("invalid surrogate scalar value"))?;
                                out.push(ch);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err(json_err("unexpected UTF-16 low surrogate"));
                            } else {
                                let ch = char::from_u32(u32::from(code))
                                    .ok_or_else(|| json_err("invalid unicode scalar"))?;
                                out.push(ch);
                            }
                        }
                        other => {
                            return Err(json_err(format!("invalid escape byte 0x{other:02x}")));
                        }
                    }
                }
                c if c < 0x20 => {
                    return Err(json_err(format!(
                        "unescaped control byte 0x{c:02x} inside JSON string"
                    )));
                }
                c if c < 0x80 => out.push(char::from(c)),
                _ => {
                    // Valid UTF-8 multi-byte sequence from already-validated &str input.
                    let start = self.pos - 1;
                    while self.pos < self.bytes.len() && (self.bytes[self.pos] & 0xC0) == 0x80 {
                        self.pos += 1;
                    }
                    let slice = std::str::from_utf8(&self.bytes[start..self.pos])
                        .map_err(|_| json_err("invalid UTF-8 inside JSON string"))?;
                    out.push_str(slice);
                }
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, Refusal> {
        if depth > MAX_JSON_DEPTH {
            return Err(json_err(format!(
                "JSON nesting depth exceeds MAX_JSON_DEPTH ({MAX_JSON_DEPTH})"
            )));
        }
        if self.next_byte()? != b'[' {
            return Err(json_err("expected '['"));
        }
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b']' => return Ok(JsonValue::Array(items)),
                other => {
                    return Err(json_err(format!(
                        "expected ',' or ']' in array, got 0x{other:02x}"
                    )));
                }
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, Refusal> {
        if depth > MAX_JSON_DEPTH {
            return Err(json_err(format!(
                "JSON nesting depth exceeds MAX_JSON_DEPTH ({MAX_JSON_DEPTH})"
            )));
        }
        if self.next_byte()? != b'{' {
            return Err(json_err("expected '{'"));
        }
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.next_byte()? != b':' {
                return Err(json_err(format!("expected ':' after key {key:?}")));
            }
            let val = self.parse_value(depth)?;
            if map.insert(key.clone(), val).is_some() {
                return Err(json_err(format!("duplicate JSON object key {key:?}")));
            }
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b'}' => return Ok(JsonValue::Object(map)),
                other => {
                    return Err(json_err(format!(
                        "expected ',' or '}}' in object, got 0x{other:02x}"
                    )));
                }
            }
        }
    }

    fn parse_number(&mut self) -> Result<JsonValue, Refusal> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(json_err(format!("malformed number at offset {start}"))),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(json_err(format!("missing fractional digits at {start}")));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(json_err(format!("missing exponent digits at {start}")));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let lex = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| json_err("invalid number utf-8"))?;
        if !is_float && let Ok(v) = lex.parse::<i64>() {
            return Ok(JsonValue::Int(v));
        }
        Ok(JsonValue::Number(lex.to_string()))
    }
}
