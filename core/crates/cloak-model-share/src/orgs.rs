//! Curated Official Organization allowlist and homoglyph / Levenshtein typosquat guard,
//! ported for byte-for-byte parity with `openface-ai/openface` `v0.4.0` (`pkg/catalog/orgs.go`)
//! plus NFKC / Cyrillic-Greek confusable folding.

use std::collections::HashMap;
use std::sync::OnceLock;

use unicode_normalization::UnicodeNormalization;

/// Curated allowlist of canonical AI labs, research institutions, open dataset publishers,
/// and established quantization maintainers (`openface-ai/openface` `v0.4.0`).
pub const OFFICIAL_ORGS: &[&str] = &[
    "01-ai",
    "BAAI",
    "ByteDance",
    "CohereForAI",
    "CohereLabs",
    "CompVis",
    "EleutherAI",
    "FacebookAI",
    "HuggingFaceFW",
    "HuggingFaceH4",
    "HuggingFaceTB",
    "LGAI-EXAONE",
    "LiquidAI",
    "McGill-NLP",
    "MiniMaxAI",
    "NousResearch",
    "PaddlePaddle",
    "PleIAs",
    "Qwen",
    "RedHatAI",
    "ResembleAI",
    "Salesforce",
    "ServiceNow-AI",
    "Systran",
    "THUDM",
    "Tongyi-MAI",
    "Ultralytics",
    "Wan-AI",
    "allenai",
    "apple",
    "argilla",
    "baidu",
    "bartowski",
    "bigcode",
    "bigscience",
    "black-forest-labs",
    "databricks",
    "deepseek-ai",
    "facebook",
    "ggml-org",
    "google",
    "google-bert",
    "google-t5",
    "hexgrad",
    "ibm-granite",
    "inclusionAI",
    "internlm",
    "kyutai",
    "lerobot",
    "livecodebench",
    "meta-llama",
    "meta-models",
    "microsoft",
    "mistralai",
    "mlx-community",
    "moonshotai",
    "mosaicml",
    "nomic-ai",
    "nvidia",
    "open-r1",
    "open-thoughts",
    "openai",
    "openai-community",
    "openbmb",
    "openeurollm",
    "princeton-nlp",
    "prism-ml",
    "runwayml",
    "sentence-transformers",
    "stabilityai",
    "stepfun-ai",
    "swe-bench",
    "tencent",
    "thinkingmachines",
    "tiiuae",
    "unsloth",
    "wikimedia",
    "zai-org",
];

struct OrgIndex {
    exact: HashMap<String, &'static str>,
    skel: HashMap<String, &'static str>,
}

fn org_index() -> &'static OrgIndex {
    static INDEX: OnceLock<OrgIndex> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut exact = HashMap::with_capacity(OFFICIAL_ORGS.len());
        let mut skel = HashMap::with_capacity(OFFICIAL_ORGS.len());
        for &org in OFFICIAL_ORGS {
            exact.insert(org.to_ascii_lowercase(), org);
            skel.insert(org_skeleton(org), org);
        }
        OrgIndex { exact, skel }
    })
}

/// Extracts the organization prefix from a `org/repo` identifier, or `""` if none.
pub fn repo_org_prefix(repo_id: &str) -> &str {
    let trimmed = repo_id.trim().trim_start_matches('/');
    match trimmed.split_once('/') {
        Some((org, _)) => org.trim(),
        None => "",
    }
}

/// Returns true iff the organization prefix of `repo_id` is an exact (case-insensitive) match
/// on OpenFace's curated Official Org allowlist.
pub fn is_official_org(repo_id: &str) -> bool {
    let org = repo_org_prefix(repo_id);
    if org.is_empty() {
        return false;
    }
    org_index().exact.contains_key(&org.to_ascii_lowercase())
}

fn fold_confusable_char(c: char) -> char {
    match c {
        // Common Cyrillic lookalikes
        '\u{0430}' => 'a',
        '\u{0435}' => 'e',
        '\u{043E}' => 'o',
        '\u{0440}' => 'p',
        '\u{0441}' => 'c',
        '\u{0445}' => 'x',
        '\u{0456}' => 'i',
        '\u{0443}' => 'y',
        '\u{043A}' => 'k',
        '\u{043C}' => 'm',
        '\u{0442}' => 't',
        '\u{043D}' => 'h',
        '\u{0455}' => 's',
        '\u{04CF}' => 'i',
        '\u{051D}' => 'w',
        // Common Greek lookalikes
        '\u{03B1}' => 'a',
        '\u{03B5}' => 'e',
        '\u{03BF}' => 'o',
        '\u{03C1}' => 'p',
        '\u{03B9}' => 'i',
        '\u{03BA}' => 'k',
        '\u{03BC}' => 'm',
        '\u{03BD}' => 'v',
        '\u{03C4}' => 't',
        other => other,
    }
}

/// Normalizes an organization string by NFKC folding, lowercasing, Cyrillic/Greek confusable
/// mapping, stripping separators (`-`, `_`, `.`, space), and folding ASCII homoglyphs
/// (`0->o`, `1/l->i`, `3->e`, `5->s`, `rn->m`).
pub fn org_skeleton(s: &str) -> String {
    let nfkc: String = s.trim().nfkc().flat_map(|c| c.to_lowercase()).map(fold_confusable_char).collect();
    let folded = nfkc.replace("rn", "m");
    let mut out = String::with_capacity(folded.len());
    for ch in folded.chars() {
        match ch {
            '-' | '_' | '.' | ' ' => continue,
            '0' => out.push('o'),
            '1' | 'l' => out.push('i'),
            '3' => out.push('e'),
            '5' => out.push('s'),
            other => out.push(other),
        }
    }
    out
}

/// Checks whether the organization prefix of `repo_id` looks suspiciously like a curated Official
/// Org (homoglyph / separator spoofing, `<official>official` impersonation suffix, or edit
/// distance 1–2) without being an exact allowlisted org. Returns `Some((canonical_org, distance))`.
pub fn check_typosquat(repo_id: &str) -> Option<(String, usize)> {
    let org = repo_org_prefix(repo_id);
    if org.is_empty() {
        return None;
    }
    let idx = org_index();
    let lower = org.to_lowercase();
    if idx.exact.contains_key(&lower) {
        return None;
    }

    let skel = org_skeleton(org);
    if let Some(&canonical) = idx.skel.get(&skel) {
        return Some((canonical.to_string(), 1));
    }
    let official_suffix = org_skeleton("official");
    if let Some(base) = skel.strip_suffix(&official_suffix)
        && let Some(&canonical) = idx.skel.get(base)
    {
        return Some((canonical.to_string(), 1));
    }

    let mut best_org: Option<&'static str> = None;
    let mut best_dist = usize::MAX;
    for &canonical in OFFICIAL_ORGS {
        let c_lower = canonical.to_ascii_lowercase();
        let c_skel = org_skeleton(canonical);
        let d = levenshtein(&lower, &c_lower).min(levenshtein(&skel, &c_skel));
        if d == 0 {
            return Some((canonical.to_string(), 1));
        }
        let max_dist = if c_skel.chars().count() <= 5 { 1 } else { 2 };
        if d <= max_dist && d < best_dist {
            best_dist = d;
            best_org = Some(canonical);
        }
    }
    best_org.map(|org| (org.to_string(), best_dist))
}

/// Convenience helper returning only the impersonated canonical org name, if any.
pub fn typosquat_target(repo_id: &str) -> Option<String> {
    check_typosquat(repo_id).map(|(canonical, _)| canonical)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let ra: Vec<char> = a.chars().collect();
    let rb: Vec<char> = b.chars().collect();
    let (la, lb) = (ra.len(), rb.len());
    if la == 0 {
        return lb;
    }
    if lb == 0 {
        return la;
    }
    let mut prev: Vec<usize> = (0..=lb).collect();
    let mut curr = vec![0usize; lb + 1];
    for i in 1..=la {
        curr[0] = i;
        for j in 1..=lb {
            let cost = usize::from(ra[i - 1] != rb[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[lb]
}
