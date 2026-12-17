//! RFC 8785 JSON Canonicalization Scheme (JCS), duplicate-key-rejecting strict parser,
//! and pinned `ApprovalBindingV3` decision-signing payload bytes (`v3|{decision}|{jcs}`).

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use thiserror::Error;

pub const MAX_JS_SAFE_INTEGER: i64 = (1i64 << 53) - 1;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JcsError {
    #[error("JSON serialization failed: {0}")]
    Serialize(String),
    #[error("invalid JSON syntax: {0}")]
    Syntax(String),
    #[error("duplicate JSON object key '{0}' rejected")]
    DuplicateKey(String),
    #[error("non-finite or out-of-range numeric value in canonical JSON")]
    UnsupportedNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecisionKind {
    Approved,
    Rejected,
}

impl DecisionKind {
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

/// Computes `"sha256:" + lowercase_hex(SHA-256(bytes))`.
pub fn sha256_prefixed_bytes(bytes: &[u8]) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
}

/// Serializes any `Serialize` value into RFC 8785 JCS canonical UTF-8 bytes.
pub fn canonical_jcs_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, JcsError> {
    let v = serde_json::to_value(value).map_err(|e| JcsError::Serialize(e.to_string()))?;
    let mut out = String::new();
    write_canonical_value(&v, &mut out)?;
    Ok(out.into_bytes())
}

pub fn canonical_jcs_string<T: Serialize>(value: &T) -> Result<String, JcsError> {
    String::from_utf8(canonical_jcs_bytes(value)?).map_err(|e| JcsError::Serialize(e.to_string()))
}

/// Computes `"sha256:" + lowercase_hex(SHA-256(JCS(value)))`.
pub fn sha256_prefixed_jcs<T: Serialize>(value: &T) -> Result<String, JcsError> {
    Ok(sha256_prefixed_bytes(&canonical_jcs_bytes(value)?))
}

/// Builds the pinned `ApprovalBindingV3` decision-signing string `v3|{decision}|{canonical_jcs}`
/// and its `"sha256:<hex>"` digest, matching `reference/fixtures/jcs-policy-vectors.v1.json`.
pub fn decision_signing_payload(
    binding_canonical_jcs: &str,
    decision: DecisionKind,
) -> (String, String) {
    let payload = format!("v3|{}|{binding_canonical_jcs}", decision.wire_str());
    let digest = sha256_prefixed_bytes(payload.as_bytes());
    (payload, digest)
}

/// Parses UTF-8 JSON while rejecting duplicate object keys at any nesting depth.
pub fn parse_strict_json_no_dups(input: &[u8]) -> Result<Value, JcsError> {
    let text = std::str::from_utf8(input).map_err(|e| JcsError::Syntax(e.to_string()))?;
    let mut parser = StrictParser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(JcsError::Syntax("trailing bytes after JSON value".into()));
    }
    Ok(val)
}

fn write_canonical_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_canonical_number(n: &serde_json::Number, out: &mut String) -> Result<(), JcsError> {
    if let Some(u) = n.as_u64() {
        if u > MAX_JS_SAFE_INTEGER as u64 {
            return Err(JcsError::UnsupportedNumber);
        }
        out.push_str(&u.to_string());
    } else if let Some(i) = n.as_i64() {
        if !(-MAX_JS_SAFE_INTEGER..=MAX_JS_SAFE_INTEGER).contains(&i) {
            return Err(JcsError::UnsupportedNumber);
        }
        out.push_str(&i.to_string());
    } else if let Some(f) = n.as_f64() {
        if !f.is_finite() {
            return Err(JcsError::UnsupportedNumber);
        }
        if f == 0.0 {
            out.push('0');
        } else {
            let s = serde_json::to_string(&f).map_err(|_| JcsError::UnsupportedNumber)?;
            out.push_str(&s);
        }
    } else {
        return Err(JcsError::UnsupportedNumber);
    }
    Ok(())
}

fn write_canonical_value(v: &Value, out: &mut String) -> Result<(), JcsError> {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_canonical_number(n, out)?,
        Value::String(s) => write_canonical_string(s, out),
        Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_value(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|(ka, _), (kb, _)| ka.encode_utf16().cmp(kb.encode_utf16()));
            out.push('{');
            for (i, (k, val)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_string(k, out);
                out.push(':');
                write_canonical_value(val, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

struct StrictParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> StrictParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, JcsError> {
        if depth > 64 {
            return Err(JcsError::Syntax("JSON nesting depth exceeded".into()));
        }
        self.skip_ws();
        match self
            .peek()
            .ok_or_else(|| JcsError::Syntax("unexpected EOF".into()))?
        {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => Ok(Value::String(self.parse_string()?)),
            b't' => self.consume_lit(b"true", Value::Bool(true)),
            b'f' => self.consume_lit(b"false", Value::Bool(false)),
            b'n' => self.consume_lit(b"null", Value::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(JcsError::Syntax(format!("unexpected byte 0x{other:02x}"))),
        }
    }

    fn consume_lit(&mut self, lit: &[u8], val: Value) -> Result<Value, JcsError> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(JcsError::Syntax("invalid literal".into()))
        }
    }

    fn parse_string(&mut self) -> Result<String, JcsError> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(JcsError::Syntax("expected '\"'".into()));
        }
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    self.pos += 2;
                    if self.pos > self.bytes.len() {
                        return Err(JcsError::Syntax("unterminated escape".into()));
                    }
                }
                b'"' => {
                    self.pos += 1;
                    return serde_json::from_slice::<String>(&self.bytes[start..self.pos])
                        .map_err(|e| JcsError::Syntax(e.to_string()));
                }
                _ => self.pos += 1,
            }
        }
        Err(JcsError::Syntax("unterminated string".into()))
    }

    fn parse_number(&mut self) -> Result<Value, JcsError> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(
                self.bytes[self.pos],
                b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
            )
        {
            self.pos += 1;
        }
        serde_json::from_slice::<Value>(&self.bytes[start..self.pos])
            .map_err(|e| JcsError::Syntax(e.to_string()))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, JcsError> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(JcsError::Syntax("expected ',' or ']' in array".into())),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, JcsError> {
        self.pos += 1;
        let mut map = serde_json::Map::new();
        let mut seen = BTreeSet::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            if !seen.insert(key.clone()) {
                return Err(JcsError::DuplicateKey(key));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(JcsError::Syntax("expected ':' after object key".into()));
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Value::Object(map));
                }
                _ => return Err(JcsError::Syntax("expected ',' or '}' in object".into())),
            }
        }
    }
}
