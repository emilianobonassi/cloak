//! Bundled offline Cloak Guide catalog, sub-millisecond local search, link sanitizer,
//! and damaged-manifest/index recovery fallback (PRD Rev 1 §12).

use cloak_platform::chrome::{CloakDestination, ExternalBrowserConfirmState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod bundled {
    include!(concat!(env!("OUT_DIR"), "/offline_docs_bundle.rs"));
}

pub const RECOVERY_GUIDE_KEY: &str = "cloak/recovery";

const RECOVERY_GUIDE_MARKDOWN: &str = "\
# Cloak Offline Recovery Guide\n\n\
The bundled guide index or manifest could not be loaded cleanly. Essential offline recovery:\n\n\
- **Turn off cloud:** Open Settings -> General (`Cmd+,` / `Ctrl+,`) and select **Local only** or **Offline Session**.\n\
- **Where did my files go?:** Cloak never modifies project files until you explicitly approve **Apply changes**.\n\
- **Linux checks unavailable:** Reading files and reviewing diffs remain available without an execution guest.\n\
- **Delete a conversation:** Delete from the Chat sidebar to stop active turns and clear saved thread data.\n";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuideHeading {
    pub anchor: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidePageMeta {
    pub key: String,
    pub group: String,
    pub title: String,
    pub description: String,
    pub path: String,
    pub canonical_url: String,
    pub relative_file: String,
    pub sha256: String,
    pub source_commit: String,
    #[serde(default)]
    pub supplement: bool,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub headings: Vec<GuideHeading>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuideManifestFile {
    pub source_commit: String,
    pub pages: Vec<GuidePageMeta>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchIndexEntry {
    pub key: String,
    pub group: String,
    pub title: String,
    pub path: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub headings: Vec<String>,
    #[serde(default)]
    pub body_excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchIndexFile {
    pub entries: Vec<SearchIndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuideSearchHit {
    pub key: String,
    pub group: String,
    pub title: String,
    pub path: String,
    pub score: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_anchor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_snippet: Option<String>,
}

#[derive(Debug, Clone)]
struct PreparedLine {
    raw: String,
    lower: String,
}

#[derive(Debug, Clone)]
struct PreparedSection {
    anchor: Option<String>,
    heading_raw: Option<String>,
    heading_lower: String,
    lines: Vec<PreparedLine>,
}

#[derive(Debug, Clone)]
struct PreparedSearchEntry {
    key: String,
    group: String,
    title: String,
    path: String,
    title_lower: String,
    aliases_lower: String,
    headings_lower: String,
    excerpt_lower: String,
    body_lower: String,
    sections: Vec<PreparedSection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuideLinkTarget {
    InternalPage { key: String, anchor: Option<String> },
    AppRoute { url: String },
    ExternalCopyOnly { url: String },
    ExternalConfirm { url: String },
    Blocked { reason: String },
}

/// Complete offline manual catalog with built-in damaged-index and damaged-manifest fallbacks.
#[derive(Debug, Clone)]
pub struct OfflineGuideCatalog {
    pub source_commit: String,
    pub pages: Vec<GuidePageMeta>,
    pub degraded_manifest: bool,
    pub degraded_index: bool,
    bodies: BTreeMap<String, String>,
    prepared_entries: Vec<PreparedSearchEntry>,
}

impl OfflineGuideCatalog {
    /// Loads the compiled-in 51-page Cloak Guide + Desktop Supplements (zero disk/network I/O).
    pub fn bundled() -> Self {
        let map: BTreeMap<String, String> = bundled::BUNDLED_PAGES
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Self::from_json_and_pages(
            bundled::BUNDLED_MANIFEST_JSON,
            bundled::BUNDLED_SEARCH_INDEX_JSON,
            map,
        )
    }

    /// Parses a manifest + search index with safe degradation if either payload is damaged.
    pub fn from_json_and_pages(
        manifest_json: &str,
        index_json: &str,
        bodies: BTreeMap<String, String>,
    ) -> Self {
        let Ok(manifest) = serde_json::from_str::<GuideManifestFile>(manifest_json) else {
            return Self::compiled_recovery_fallback();
        };
        if manifest.pages.is_empty() {
            return Self::compiled_recovery_fallback();
        }
        let (index_entries, degraded_index) =
            match serde_json::from_str::<SearchIndexFile>(index_json) {
                Ok(idx) if !idx.entries.is_empty() => (idx.entries, false),
                _ => (Vec::new(), true),
            };
        let prepared_entries = build_prepared_entries(&manifest.pages, &index_entries, &bodies);
        Self {
            source_commit: manifest.source_commit,
            pages: manifest.pages,
            degraded_manifest: false,
            degraded_index,
            bodies,
            prepared_entries,
        }
    }

    fn compiled_recovery_fallback() -> Self {
        let mut bodies = BTreeMap::new();
        bodies.insert(
            RECOVERY_GUIDE_KEY.to_owned(),
            RECOVERY_GUIDE_MARKDOWN.to_owned(),
        );
        let pages = vec![GuidePageMeta {
            key: RECOVERY_GUIDE_KEY.into(),
            group: "Recovery".into(),
            title: "Cloak Offline Recovery Guide".into(),
            description: "Compiled-in fallback when guide metadata is damaged.".into(),
            path: "/docs/cloak/recovery".into(),
            canonical_url: "https://regents.sh/docs/cloak".into(),
            relative_file: "recovery.md".into(),
            sha256: String::new(),
            source_commit: "recovery-builtin".into(),
            supplement: true,
            aliases: vec!["recovery".into(), "help".into()],
            headings: Vec::new(),
        }];
        let prepared_entries = build_prepared_entries(&pages, &[], &bodies);
        Self {
            source_commit: "recovery-builtin".into(),
            pages,
            degraded_manifest: true,
            degraded_index: true,
            bodies,
            prepared_entries,
        }
    }

    pub fn page_meta(&self, key: &str) -> Option<&GuidePageMeta> {
        self.pages.iter().find(|p| p.key == key)
    }

    /// Resolves a page key, `/docs/cloak/...` path, short slug (`install`), or alias.
    pub fn resolve_page_key(&self, raw: &str) -> Option<&GuidePageMeta> {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let target_key = trimmed
            .strip_prefix("/docs/")
            .unwrap_or(trimmed)
            .trim_matches('/');
        let prefixed = if target_key.starts_with("cloak/") || target_key == "cloak" {
            None
        } else {
            Some(format!("cloak/{target_key}"))
        };
        self.pages.iter().find(|p| {
            p.key == target_key
                || p.path == trimmed
                || prefixed.as_deref() == Some(p.key.as_str())
                || p.aliases.iter().any(|a| a == trimmed || a == target_key)
        })
    }

    pub fn page_markdown(&self, key: &str) -> Option<&str> {
        self.bodies.get(key).map(String::as_str)
    }

    /// Searches bundled offline guide pages against pre-normalized title, aliases, headings,
    /// excerpt, and full bundled Markdown (zero per-call full-body lowercasing).
    pub fn search(&self, query: &str) -> Vec<GuideSearchHit> {
        let q = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if q.is_empty() {
            return self
                .pages
                .iter()
                .map(|p| GuideSearchHit {
                    key: p.key.clone(),
                    group: p.group.clone(),
                    title: p.title.clone(),
                    path: p.path.clone(),
                    score: 1,
                    matched_anchor: None,
                    matched_snippet: None,
                })
                .collect();
        }
        let terms: Vec<&str> = q
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();

        let mut scored: Vec<GuideSearchHit> = self
            .prepared_entries
            .iter()
            .filter_map(|e| {
                let mut score = 0u32;
                if e.aliases_lower.contains(&q) {
                    score += 100;
                }
                if e.title_lower.contains(&q) {
                    score += 80;
                }
                if e.headings_lower.contains(&q) {
                    score += 60;
                }
                if e.excerpt_lower.contains(&q) {
                    score += 40;
                }
                if e.body_lower.contains(&q) {
                    score += 24;
                }
                for t in &terms {
                    if e.title_lower.contains(t) {
                        score += 10;
                    }
                    if e.aliases_lower.contains(t) {
                        score += 10;
                    }
                    if e.headings_lower.contains(t) {
                        score += 6;
                    }
                    if e.excerpt_lower.contains(t) {
                        score += 3;
                    }
                    if e.body_lower.contains(t) {
                        score += 2;
                    }
                }
                if score == 0 {
                    return None;
                }
                let (matched_anchor, matched_snippet) = find_best_passage(&e.sections, &q, &terms);
                Some(GuideSearchHit {
                    key: e.key.clone(),
                    group: e.group.clone(),
                    title: e.title.clone(),
                    path: e.path.clone(),
                    score,
                    matched_anchor,
                    matched_snippet,
                })
            })
            .collect();

        scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.key.cmp(&b.key)));
        scored
    }

    /// Resolves a clicked link relative to `current_key`, supporting same-page `#anchor` jumps
    /// in addition to all internal guide, `cloak://`, root-relative `regents.sh`, and external links.
    pub fn resolve_link_from(
        &self,
        current_key: &str,
        href: &str,
        strict_offline: bool,
    ) -> GuideLinkTarget {
        let trimmed = href.trim();
        if has_disallowed_link_chars(trimmed) {
            return GuideLinkTarget::Blocked {
                reason: "Link contains disallowed control or bidi characters.".into(),
            };
        }
        if let Some(frag) = trimmed.strip_prefix('#') {
            let anchor = frag.trim();
            if anchor.is_empty() || anchor.chars().any(char::is_whitespace) {
                return GuideLinkTarget::Blocked {
                    reason: "Invalid section anchor.".into(),
                };
            }
            return if self.page_meta(current_key).is_some() {
                GuideLinkTarget::InternalPage {
                    key: current_key.to_owned(),
                    anchor: Some(anchor.to_owned()),
                }
            } else {
                GuideLinkTarget::Blocked {
                    reason: "Current guide page unavailable.".into(),
                }
            };
        }
        self.resolve_link(href, strict_offline)
    }

    /// Resolves any clicked link inside the offline guide without ever fetching remote resources.
    pub fn resolve_link(&self, href: &str, strict_offline: bool) -> GuideLinkTarget {
        let trimmed = href.trim();
        if trimmed.is_empty() {
            return GuideLinkTarget::Blocked {
                reason: "Empty link target.".into(),
            };
        }
        if has_disallowed_link_chars(trimmed) {
            return GuideLinkTarget::Blocked {
                reason: "Link contains disallowed control or bidi characters.".into(),
            };
        }
        // Internal Cloak settings/sphere deep links (navigation & highlight only).
        if strip_ascii_prefix_ci(trimmed, "cloak://").is_some()
            || strip_ascii_prefix_ci(trimmed, "cloak-dev://").is_some()
        {
            return match CloakDestination::parse_cloak_url(trimmed) {
                Ok(CloakDestination::OAuthCallbackRedacted { .. }) => GuideLinkTarget::Blocked {
                    reason: "OAuth callback links cannot be invoked from the offline guide.".into(),
                },
                Ok(_) => GuideLinkTarget::AppRoute {
                    url: trimmed.to_owned(),
                },
                Err(err) => GuideLinkTarget::Blocked { reason: err },
            };
        }
        // Internal manual routes (`/docs/cloak...`, `https://regents.sh/docs/cloak...`,
        // `cloak-help://...`, bare `cloak/...`). Host boundary is strictly enforced so
        // `https://regents.shcloak/...` is never mistaken for `https://regents.sh`!
        let internal_candidate: Option<&str> =
            if let Some(rest) = strip_ascii_prefix_ci(trimmed, "cloak-help://") {
                Some(rest)
            } else if let Some(rest) = strip_ascii_prefix_ci(trimmed, "https://regents.sh") {
                is_docs_cloak_path(rest).then_some(rest)
            } else if is_docs_cloak_path(trimmed) || is_bare_cloak_key(trimmed) {
                Some(trimmed)
            } else {
                None
            };
        if let Some(internal_raw) = internal_candidate {
            let (before_frag, anchor) = match internal_raw.split_once('#') {
                Some((p, a)) => {
                    let a_trim = a.trim();
                    (p, (!a_trim.is_empty()).then(|| a_trim.to_owned()))
                }
                None => (internal_raw, None),
            };
            let path_part = before_frag
                .split('?')
                .next()
                .unwrap_or("")
                .trim_end_matches('/');
            if let Some(meta) = self.resolve_page_key(path_part) {
                return GuideLinkTarget::InternalPage {
                    key: meta.key.clone(),
                    anchor,
                };
            }
            return GuideLinkTarget::Blocked {
                reason: format!("Offline guide topic not found: {path_part}"),
            };
        }
        // Root-relative `regents.sh` paths bundled in offline docs (e.g. `/cloak/download`,
        // `/cloak/download/mac`, `/cloak/download#platform-linux`, `/cloak/vs`,
        // `/changelog/cloak`, `/docs/iphone`, `/mobile`, `/mobile#ios-testflight-invite`).
        if trimmed.starts_with('/') && !trimmed.starts_with("//") {
            if trimmed.contains("..")
                || trimmed.contains('\\')
                || trimmed.chars().any(char::is_whitespace)
            {
                return GuideLinkTarget::Blocked {
                    reason: format!("Invalid site path: {trimmed}"),
                };
            }
            let mapped = format!("https://regents.sh{trimmed}");
            return match ExternalBrowserConfirmState::prepare(&mapped, strict_offline) {
                Ok(_) if strict_offline => GuideLinkTarget::ExternalCopyOnly { url: mapped },
                Ok(_) => GuideLinkTarget::ExternalConfirm { url: mapped },
                Err(reason) => GuideLinkTarget::Blocked { reason },
            };
        }
        if strip_ascii_prefix_ci(trimmed, "https://").is_some()
            || strip_ascii_prefix_ci(trimmed, "http://").is_some()
        {
            return match ExternalBrowserConfirmState::prepare(trimmed, strict_offline) {
                Ok(_) if strict_offline => GuideLinkTarget::ExternalCopyOnly {
                    url: trimmed.to_owned(),
                },
                Ok(_) => GuideLinkTarget::ExternalConfirm {
                    url: trimmed.to_owned(),
                },
                Err(reason) => GuideLinkTarget::Blocked { reason },
            };
        }
        GuideLinkTarget::Blocked {
            reason: format!("Disallowed link scheme: {trimmed}"),
        }
    }
}

fn has_disallowed_link_chars(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
}

fn strip_ascii_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

fn is_docs_cloak_path(s: &str) -> bool {
    let Some(tail) = s.strip_prefix("/docs/cloak") else {
        return false;
    };
    tail.is_empty() || tail.starts_with('/') || tail.starts_with('#') || tail.starts_with('?')
}

fn is_bare_cloak_key(s: &str) -> bool {
    let Some(tail) = s.strip_prefix("cloak") else {
        return false;
    };
    tail.is_empty() || tail.starts_with('/') || tail.starts_with('#') || tail.starts_with('?')
}

fn build_prepared_entries(
    pages: &[GuidePageMeta],
    index_entries: &[SearchIndexEntry],
    bodies: &BTreeMap<String, String>,
) -> Vec<PreparedSearchEntry> {
    if !index_entries.is_empty() {
        let mut out: Vec<PreparedSearchEntry> = index_entries
            .iter()
            .map(|e| {
                let md = bodies.get(&e.key).map(String::as_str).unwrap_or("");
                PreparedSearchEntry {
                    key: e.key.clone(),
                    group: e.group.clone(),
                    title: e.title.clone(),
                    path: e.path.clone(),
                    title_lower: e.title.to_lowercase(),
                    aliases_lower: e.aliases.join(" ").to_lowercase(),
                    headings_lower: e.headings.join(" ").to_lowercase(),
                    excerpt_lower: e.body_excerpt.to_lowercase(),
                    body_lower: md.to_lowercase(),
                    sections: parse_prepared_sections(md),
                }
            })
            .collect();
        // Ensure any page present in manifest but missing from index is still searchable.
        for p in pages {
            if out.iter().any(|e| e.key == p.key) {
                continue;
            }
            let md = bodies.get(&p.key).map(String::as_str).unwrap_or("");
            let headings_joined = p
                .headings
                .iter()
                .map(|h| h.title.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            out.push(PreparedSearchEntry {
                key: p.key.clone(),
                group: p.group.clone(),
                title: p.title.clone(),
                path: p.path.clone(),
                title_lower: p.title.to_lowercase(),
                aliases_lower: p.aliases.join(" ").to_lowercase(),
                headings_lower: headings_joined.to_lowercase(),
                excerpt_lower: p.description.to_lowercase(),
                body_lower: md.to_lowercase(),
                sections: parse_prepared_sections(md),
            });
        }
        return out;
    }

    // Degraded-index fallback: pre-normalize directly from manifest metadata + bundled Markdown.
    pages
        .iter()
        .map(|p| {
            let md = bodies.get(&p.key).map(String::as_str).unwrap_or("");
            let headings_joined = p
                .headings
                .iter()
                .map(|h| h.title.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            PreparedSearchEntry {
                key: p.key.clone(),
                group: p.group.clone(),
                title: p.title.clone(),
                path: p.path.clone(),
                title_lower: p.title.to_lowercase(),
                aliases_lower: p.aliases.join(" ").to_lowercase(),
                headings_lower: headings_joined.to_lowercase(),
                excerpt_lower: p.description.to_lowercase(),
                body_lower: md.to_lowercase(),
                sections: parse_prepared_sections(md),
            }
        })
        .collect()
}

/// Computes a GitHub / offline-manifest compatible heading slug shared with the Help reader.
pub fn guide_heading_anchor_slug(raw_heading: &str) -> String {
    let mut cleaned = String::with_capacity(raw_heading.len());
    for ch in raw_heading.trim().chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_alphanumeric() || low == '-' || low.is_whitespace() {
            cleaned.push(low);
        }
    }
    let mut slug = String::with_capacity(cleaned.len());
    let mut prev_dash = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() || ch == '-' {
            if !slug.is_empty() && !prev_dash {
                slug.push('-');
                prev_dash = true;
            }
        } else {
            slug.push(ch);
            prev_dash = false;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

/// Parses an ATX Markdown heading line (`# .. ######`) and extracts `(clean_line, title, explicit_anchor)`.
/// Shared between offline guide full-text indexing and the F1 Help reader so section anchors never drift.
pub fn parse_guide_heading_line(trimmed: &str) -> Option<(String, String, Option<String>)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let raw_title = rest.trim().trim_end_matches('#').trim();
    if raw_title.is_empty() {
        return None;
    }
    let (title, explicit) = if let Some(start) = raw_title.rfind("{#")
        && raw_title.ends_with('}')
    {
        let cand = raw_title[start + 2..raw_title.len() - 1].trim();
        let valid = !cand.is_empty()
            && cand
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if valid {
            (
                raw_title[..start].trim().to_owned(),
                Some(cand.to_ascii_lowercase()),
            )
        } else {
            (raw_title.to_owned(), None)
        }
    } else {
        (raw_title.to_owned(), None)
    };
    if title.is_empty() {
        return None;
    }
    let clean_line = format!("{} {title}", &trimmed[..hashes]);
    Some((clean_line, title, explicit))
}

fn parse_prepared_sections(md: &str) -> Vec<PreparedSection> {
    let mut sections: Vec<PreparedSection> = Vec::new();
    let mut cur_anchor: Option<String> = None;
    let mut cur_heading_raw: Option<String> = None;
    let mut cur_heading_lower = String::new();
    let mut cur_lines: Vec<PreparedLine> = Vec::new();
    let mut seen_slugs: BTreeMap<String, usize> = BTreeMap::new();
    let mut in_fence: Option<&str> = None;

    for line in md.lines() {
        let trimmed = line.trim_start();
        if let Some(fence) = in_fence {
            if trimmed.starts_with(fence) {
                in_fence = None;
            } else if !trimmed.is_empty() {
                cur_lines.push(PreparedLine {
                    raw: trimmed.to_owned(),
                    lower: trimmed.to_lowercase(),
                });
            }
            continue;
        }
        if trimmed.starts_with("```") {
            in_fence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            in_fence = Some("~~~");
            continue;
        }
        if let Some((_, title, explicit_anchor)) = parse_guide_heading_line(trimmed) {
            if !cur_lines.is_empty() || cur_heading_raw.is_some() {
                sections.push(PreparedSection {
                    anchor: cur_anchor.take(),
                    heading_raw: cur_heading_raw.take(),
                    heading_lower: std::mem::take(&mut cur_heading_lower),
                    lines: std::mem::take(&mut cur_lines),
                });
            }
            let base = explicit_anchor.unwrap_or_else(|| guide_heading_anchor_slug(&title));
            let unique_slug = if base.is_empty() {
                None
            } else {
                let count = seen_slugs.entry(base.clone()).or_insert(0);
                let out = if *count == 0 {
                    base
                } else {
                    format!("{base}-{}", *count)
                };
                *count += 1;
                Some(out)
            };
            cur_anchor = unique_slug;
            cur_heading_lower = title.to_lowercase();
            cur_heading_raw = Some(title);
            continue;
        }
        let cleaned = trimmed.trim();
        if is_substantive_markdown_line(cleaned) {
            cur_lines.push(PreparedLine {
                raw: cleaned.to_owned(),
                lower: cleaned.to_lowercase(),
            });
        }
    }

    if !cur_lines.is_empty() || cur_heading_raw.is_some() {
        sections.push(PreparedSection {
            anchor: cur_anchor,
            heading_raw: cur_heading_raw,
            heading_lower: cur_heading_lower,
            lines: cur_lines,
        });
    }
    sections
}

fn is_substantive_markdown_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    if trimmed
        .chars()
        .all(|c| matches!(c, '-' | '_' | '*' | '=' | '|' | ':' | ' '))
    {
        return false;
    }
    true
}

fn find_best_passage(
    sections: &[PreparedSection],
    q: &str,
    terms: &[&str],
) -> (Option<String>, Option<String>) {
    let mut best_score = 0u32;
    let mut best_anchor: Option<String> = None;
    let mut best_snippet: Option<String> = None;

    for sec in sections {
        let mut head_score = 0u32;
        if !sec.heading_lower.is_empty() {
            if sec.heading_lower.contains(q) {
                head_score += 40;
            }
            for t in terms {
                if sec.heading_lower.contains(t) {
                    head_score += 8;
                }
            }
        }
        if head_score > best_score {
            best_score = head_score;
            best_anchor = sec.anchor.clone();
            let preview = sec
                .lines
                .first()
                .map(|l| clean_snippet(&l.raw))
                .or_else(|| sec.heading_raw.as_deref().map(clean_snippet));
            best_snippet = preview;
        }
        for line in &sec.lines {
            let mut line_score = 0u32;
            if line.lower.contains(q) {
                line_score += 36;
            }
            for t in terms {
                if line.lower.contains(t) {
                    line_score += 7;
                }
            }
            if line_score > 0 && head_score > 0 {
                line_score += 4;
            }
            if line_score > best_score {
                best_score = line_score;
                best_anchor = sec.anchor.clone();
                best_snippet = Some(clean_snippet(&line.raw));
            }
        }
    }
    (best_anchor, best_snippet)
}

fn strip_markdown_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open_br) = rest.find('[') {
        out.push_str(&rest[..open_br]);
        let after_open = &rest[open_br + 1..];
        let Some(close_br) = after_open.find("](") else {
            out.push('[');
            rest = after_open;
            continue;
        };
        let label = &after_open[..close_br];
        let after_paren = &after_open[close_br + 2..];
        if let Some(close_paren) = after_paren.find(')') {
            out.push_str(label);
            rest = &after_paren[close_paren + 1..];
        } else {
            out.push('[');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

fn clean_snippet(raw: &str) -> String {
    let delinked = strip_markdown_links(raw);
    let stripped = delinked
        .trim()
        .trim_start_matches(['#', '>', '-', '*', ' '])
        .replace("**", "")
        .replace('`', "");
    let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = collapsed.chars().take(112).collect();
    if collapsed.chars().count() > 112 {
        format!("{clipped}…")
    } else {
        clipped
    }
}
