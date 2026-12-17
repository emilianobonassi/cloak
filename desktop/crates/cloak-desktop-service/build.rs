//! Embeds the reviewed `docs/offline/` Cloak Guide snapshot directly into `cloak-desktop-service`
//! so every desktop build opens the complete searchable manual offline with zero network calls.

use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let offline_dir = manifest_dir.join("../../../docs/offline");
    let manifest_path = offline_dir.join("manifest.json");
    let index_path = offline_dir.join("search-index.json");

    println!("cargo:rerun-if-changed={}", manifest_path.display());
    println!("cargo:rerun-if-changed={}", index_path.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let out_file = out_dir.join("offline_docs_bundle.rs");

    let manifest_str = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", manifest_path.display()));
    let index_str = fs::read_to_string(&index_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", index_path.display()));

    let page_entries = parse_manifest_pages(&manifest_str)
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", manifest_path.display()));
    assert!(
        !page_entries.is_empty(),
        "{} contained zero pages",
        manifest_path.display()
    );

    let mut pages = Vec::<(String, String)>::with_capacity(page_entries.len());
    for (key, rel) in page_entries {
        validate_relative_page_path(&rel)
            .unwrap_or_else(|e| panic!("invalid relativeFile '{rel}' for '{key}': {e}"));
        let full = offline_dir.join(&rel);
        println!("cargo:rerun-if-changed={}", full.display());
        let body = fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        pages.push((key, body));
    }

    let mut code = String::with_capacity(256 * 1024);
    code.push_str("pub const BUNDLED_MANIFEST_JSON: &str = ");
    code.push_str(&format!("{manifest_str:?};\n"));
    code.push_str("pub const BUNDLED_SEARCH_INDEX_JSON: &str = ");
    code.push_str(&format!("{index_str:?};\n"));
    code.push_str("pub const BUNDLED_PAGES: &[(&str, &str)] = &[\n");
    for (k, body) in &pages {
        code.push_str(&format!("    ({k:?}, {body:?}),\n"));
    }
    code.push_str("];\n");

    fs::write(&out_file, code).expect("write offline_docs_bundle.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // `ort-sys` statically links CoreML ObjC objects referencing `___isPlatformVersionAtLeast`,
        // which lives in `libclang_rt.osx.a` (omitted by `rustc`'s `-nodefaultlibs` on release link).
        println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
        let clang = std::process::Command::new("/usr/bin/xcrun")
            .args(["--find", "clang"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/usr/bin/clang".to_owned());
        if let Ok(out) = std::process::Command::new(clang)
            .arg("--print-resource-dir")
            .output()
            && out.status.success()
        {
            let res_dir = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let darwin_dir = PathBuf::from(&res_dir).join("lib/darwin");
            if !res_dir.is_empty() && darwin_dir.join("libclang_rt.osx.a").is_file() {
                println!("cargo:rustc-link-search=native={}", darwin_dir.display());
                println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
            }
        }
    }
}

fn validate_relative_page_path(rel: &str) -> Result<(), String> {
    if rel.trim().is_empty() {
        return Err("path is empty".into());
    }
    if rel.contains('\\') || rel.contains('\0') {
        return Err("path contains disallowed separator or NUL byte".into());
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err("path must be relative".into());
    }
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err("path traversal is disallowed".into());
        }
    }
    Ok(())
}

enum JsonValue {
    Null,
    Bool,
    Number,
    Str(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

fn parse_manifest_pages(input: &str) -> Result<Vec<(String, String)>, String> {
    let mut parser = JsonParser::new(input);
    let root = parser.parse_value()?;
    parser.skip_ws();
    if !parser.is_eof() {
        return Err(format!("trailing bytes at offset {}", parser.pos));
    }
    let JsonValue::Object(entries) = root else {
        return Err("manifest root must be a JSON object".into());
    };
    let pages_val = entries
        .into_iter()
        .find_map(|(k, v)| (k == "pages").then_some(v))
        .ok_or_else(|| "manifest missing 'pages' array".to_owned())?;
    let JsonValue::Array(items) = pages_val else {
        return Err("manifest 'pages' field must be an array".into());
    };
    let mut out = Vec::with_capacity(items.len());
    let mut seen_keys = std::collections::BTreeSet::new();
    for (idx, item) in items.into_iter().enumerate() {
        let JsonValue::Object(fields) = item else {
            return Err(format!("pages[{idx}] must be an object"));
        };
        let mut key: Option<String> = None;
        let mut rel: Option<String> = None;
        for (k, v) in fields {
            if k == "key" {
                let JsonValue::Str(s) = v else {
                    return Err(format!("pages[{idx}].key must be a string"));
                };
                key = Some(s);
            } else if k == "relativeFile" {
                let JsonValue::Str(s) = v else {
                    return Err(format!("pages[{idx}].relativeFile must be a string"));
                };
                rel = Some(s);
            }
        }
        let k = key.ok_or_else(|| format!("pages[{idx}] missing 'key'"))?;
        if k.trim().is_empty() {
            return Err(format!("pages[{idx}].key must not be empty"));
        }
        if !seen_keys.insert(k.clone()) {
            return Err(format!("duplicate page key '{k}' at pages[{idx}]"));
        }
        let r = rel.ok_or_else(|| format!("pages[{idx}] missing 'relativeFile'"))?;
        out.push((k, r));
    }
    Ok(out)
}

const MAX_JSON_DEPTH: usize = 64;

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        let bytes = input.as_bytes();
        let pos = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            3
        } else {
            0
        };
        Self {
            bytes,
            pos,
            depth: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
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

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(b) => Err(format!(
                "expected '{}' at offset {}, found byte 0x{b:02x}",
                expected as char, self.pos
            )),
            None => Err(format!(
                "expected '{}' at offset {}, found EOF",
                expected as char, self.pos
            )),
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonValue::Str),
            Some(b't') => self.expect_literal(b"true").map(|()| JsonValue::Bool),
            Some(b'f') => self.expect_literal(b"false").map(|()| JsonValue::Bool),
            Some(b'n') => self.expect_literal(b"null").map(|()| JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number().map(|()| JsonValue::Number),
            Some(b) => Err(format!("unexpected byte 0x{b:02x} at offset {}", self.pos)),
            None => Err("unexpected EOF while parsing JSON value".into()),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("invalid literal at offset {}", self.pos))
        }
    }

    fn parse_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at offset {}", self.pos)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("invalid fraction at offset {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("invalid exponent at offset {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(format!(
                "JSON nesting depth exceeded at offset {}",
                self.pos
            ));
        }
        self.depth += 1;
        let res = (|| {
            self.expect_byte(b'[')?;
            self.skip_ws();
            let mut items = Vec::new();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(JsonValue::Array(items));
            }
            loop {
                items.push(self.parse_value()?);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(JsonValue::Array(items));
                    }
                    _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
                }
            }
        })();
        self.depth -= 1;
        res
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        if self.depth >= MAX_JSON_DEPTH {
            return Err(format!(
                "JSON nesting depth exceeded at offset {}",
                self.pos
            ));
        }
        self.depth += 1;
        let res = (|| {
            self.expect_byte(b'{')?;
            self.skip_ws();
            let mut fields = Vec::new();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(JsonValue::Object(fields));
            }
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.skip_ws();
                self.expect_byte(b':')?;
                let val = self.parse_value()?;
                fields.push((key, val));
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(JsonValue::Object(fields));
                    }
                    _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
                }
            }
        })();
        self.depth -= 1;
        res
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while !self.is_eof() {
            let start = self.pos;
            while let Some(b) = self.peek() {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.pos += 1;
            }
            if self.pos > start {
                let chunk = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|e| format!("invalid UTF-8 at offset {start}: {e}"))?;
                out.push_str(chunk);
            }
            match self.peek() {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| "unterminated escape in JSON string".to_owned())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex_u16()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err(format!(
                                        "missing low surrogate at offset {}",
                                        self.pos
                                    ));
                                }
                                self.pos += 2;
                                let low = self.parse_hex_u16()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(format!(
                                        "invalid low surrogate 0x{low:04x} at offset {}",
                                        self.pos
                                    ));
                                }
                                let scalar = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                char::from_u32(scalar)
                                    .ok_or_else(|| format!("invalid Unicode scalar 0x{scalar:x}"))?
                            } else {
                                char::from_u32(code as u32).ok_or_else(|| {
                                    format!("invalid Unicode escape \\u{code:04x}")
                                })?
                            };
                            out.push(ch);
                        }
                        other => {
                            return Err(format!(
                                "invalid escape byte 0x{other:02x} at offset {}",
                                self.pos
                            ));
                        }
                    }
                }
                Some(b) => {
                    return Err(format!(
                        "unescaped control byte 0x{b:02x} in JSON string at offset {}",
                        self.pos
                    ));
                }
                None => return Err("unterminated JSON string".into()),
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_hex_u16(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "truncated \\uXXXX escape".to_owned())?;
        self.pos += 4;
        let mut val = 0u16;
        for &b in slice {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(format!("invalid hex digit 0x{b:02x} in \\u escape")),
            };
            val = (val << 4) | d;
        }
        Ok(val)
    }
}
