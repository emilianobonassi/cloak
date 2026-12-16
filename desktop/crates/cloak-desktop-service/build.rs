//! Embeds the reviewed `docs/offline/` Cloak Guide snapshot directly into `cloak-desktop-service`
//! so every desktop build opens the complete searchable manual offline with zero network calls.

use std::env;
use std::fs;
use std::path::PathBuf;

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

    let mut pages = Vec::<(String, String)>::new();
    let mut current_key: Option<String> = None;
    for line in manifest_str.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("\"key\": \"")
            && let Some(key) = rest.strip_suffix("\",")
        {
            current_key = Some(key.to_owned());
        } else if let Some(rest) = trimmed.strip_prefix("\"relativeFile\": \"")
            && let Some(rel) = rest.strip_suffix("\",")
            && let Some(key) = current_key.take()
        {
            let full = offline_dir.join(rel);
            println!("cargo:rerun-if-changed={}", full.display());
            let body = fs::read_to_string(&full)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
            pages.push((key, body));
        }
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
}
