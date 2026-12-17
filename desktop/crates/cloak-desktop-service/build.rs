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

fn parse_manifest_pages(input: &str) -> Result<Vec<(String, String)>, String> {
    let root: serde_json::Value =
        serde_json::from_str(input).map_err(|e| format!("invalid JSON: {e}"))?;
    let items = root
        .as_object()
        .ok_or_else(|| "manifest root must be a JSON object".to_owned())?
        .get("pages")
        .ok_or_else(|| "manifest missing 'pages' array".to_owned())?
        .as_array()
        .ok_or_else(|| "manifest 'pages' field must be an array".to_owned())?;
    let mut out = Vec::with_capacity(items.len());
    let mut seen_keys = std::collections::BTreeSet::new();
    for (idx, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("pages[{idx}] must be an object"))?;
        let key = match obj.get("key") {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(serde_json::Value::String(_)) => {
                return Err(format!("pages[{idx}].key must not be empty"));
            }
            Some(_) => return Err(format!("pages[{idx}].key must be a string")),
            None => return Err(format!("pages[{idx}] missing 'key'")),
        };
        if !seen_keys.insert(key.clone()) {
            return Err(format!("duplicate page key '{key}' at pages[{idx}]"));
        }
        let rel = match obj.get("relativeFile") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(format!("pages[{idx}].relativeFile must be a string")),
            None => return Err(format!("pages[{idx}] missing 'relativeFile'")),
        };
        out.push((key, rel));
    }
    Ok(out)
}
