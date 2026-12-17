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

#[derive(Debug, Clone, Default)]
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
        let index_entries = serde_json::from_str::<SearchIndexFile>(index_json)
            .map(|index| index.entries)
            .unwrap_or_default();
        let degraded_index = index_entries.is_empty();
        let prepared_entries = build_prepared_entries(&manifest.pages, index_entries, &bodies);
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
        let prepared_entries = build_prepared_entries(&pages, Vec::new(), &bodies);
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
        let prefixed = (target_key != "cloak" && !target_key.starts_with("cloak/"))
            .then(|| format!("cloak/{target_key}"));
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
        let query = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if query.is_empty() {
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
        let terms: Vec<&str> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();

        let mut scored: Vec<GuideSearchHit> = self
            .prepared_entries
            .iter()
            .filter_map(|entry| {
                let score = match_score(&entry.aliases_lower, &query, &terms, 100, 10)
                    + match_score(&entry.title_lower, &query, &terms, 80, 10)
                    + match_score(&entry.headings_lower, &query, &terms, 60, 6)
                    + match_score(&entry.excerpt_lower, &query, &terms, 40, 3)
                    + match_score(&entry.body_lower, &query, &terms, 24, 2);
                if score == 0 {
                    return None;
                }
                let (matched_anchor, matched_snippet) =
                    find_best_passage(&entry.sections, &query, &terms);
                Some(GuideSearchHit {
                    key: entry.key.clone(),
                    group: entry.group.clone(),
                    title: entry.title.clone(),
                    path: entry.path.clone(),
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
        let Some(fragment) = trimmed.strip_prefix('#') else {
            return self.resolve_link(trimmed, strict_offline);
        };
        if has_disallowed_link_chars(trimmed) {
            return blocked_link("Link contains disallowed control or bidi characters.");
        }
        let anchor = fragment.trim();
        if anchor.is_empty() || anchor.chars().any(char::is_whitespace) {
            return blocked_link("Invalid section anchor.");
        }
        if self.page_meta(current_key).is_none() {
            return blocked_link("Current guide page unavailable.");
        }
        GuideLinkTarget::InternalPage {
            key: current_key.to_owned(),
            anchor: Some(anchor.to_owned()),
        }
    }

    /// Resolves any clicked link inside the offline guide without ever fetching remote resources.
    pub fn resolve_link(&self, href: &str, strict_offline: bool) -> GuideLinkTarget {
        let trimmed = href.trim();
        if trimmed.is_empty() {
            return blocked_link("Empty link target.");
        }
        if has_disallowed_link_chars(trimmed) {
            return blocked_link("Link contains disallowed control or bidi characters.");
        }
        // Internal Cloak settings/sphere deep links (navigation & highlight only).
        if strip_ascii_prefix_ci(trimmed, "cloak://").is_some()
            || strip_ascii_prefix_ci(trimmed, "cloak-dev://").is_some()
        {
            return match CloakDestination::parse_cloak_url(trimmed) {
                Ok(CloakDestination::OAuthCallbackRedacted { .. }) => {
                    blocked_link("OAuth callback links cannot be invoked from the offline guide.")
                }
                Ok(_) => GuideLinkTarget::AppRoute {
                    url: trimmed.to_owned(),
                },
                Err(err) => blocked_link(err),
            };
        }
        // Internal manual routes (`/docs/cloak...`, `https://regents.sh/docs/cloak...`,
        // `cloak-help://...`, bare `cloak/...`). Host boundary is strictly enforced so
        // `https://regents.shcloak/...` is never mistaken for `https://regents.sh`!
        let internal = if let Some(rest) = strip_ascii_prefix_ci(trimmed, "https://regents.sh") {
            is_guide_path(rest, "/docs/cloak").then_some(rest)
        } else if is_guide_path(trimmed, "/docs/cloak") || is_guide_path(trimmed, "cloak") {
            Some(trimmed)
        } else {
            strip_ascii_prefix_ci(trimmed, "cloak-help://")
        };
        if let Some(raw) = internal {
            let (path, anchor) = raw.split_once('#').unwrap_or((raw, ""));
            let anchor = anchor.trim();
            let path_part = path
                .split('?')
                .next()
                .unwrap_or_default()
                .trim_end_matches('/');
            let Some(meta) = self.resolve_page_key(path_part) else {
                return blocked_link(format!("Offline guide topic not found: {path_part}"));
            };
            return GuideLinkTarget::InternalPage {
                key: meta.key.clone(),
                anchor: (!anchor.is_empty()).then(|| anchor.to_owned()),
            };
        }
        // Root-relative `regents.sh` paths bundled in offline docs (e.g. `/cloak/download`,
        // `/cloak/download/mac`, `/cloak/download#platform-linux`, `/cloak/vs`,
        // `/changelog/cloak`, `/docs/iphone`, `/mobile`, `/mobile#ios-testflight-invite`).
        let url = if trimmed.starts_with('/') && !trimmed.starts_with("//") {
            if trimmed.contains("..")
                || trimmed.contains('\\')
                || trimmed.chars().any(char::is_whitespace)
            {
                return blocked_link(format!("Invalid site path: {trimmed}"));
            }
            format!("https://regents.sh{trimmed}")
        } else if strip_ascii_prefix_ci(trimmed, "https://").is_some()
            || strip_ascii_prefix_ci(trimmed, "http://").is_some()
        {
            trimmed.to_owned()
        } else {
            return blocked_link(format!("Disallowed link scheme: {trimmed}"));
        };
        match ExternalBrowserConfirmState::prepare(&url, strict_offline) {
            Ok(_) if strict_offline => GuideLinkTarget::ExternalCopyOnly { url },
            Ok(_) => GuideLinkTarget::ExternalConfirm { url },
            Err(reason) => blocked_link(reason),
        }
    }
}

fn blocked_link(reason: impl Into<String>) -> GuideLinkTarget {
    GuideLinkTarget::Blocked {
        reason: reason.into(),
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

fn is_guide_path(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with(['/', '#', '?']))
}

fn build_prepared_entries(
    pages: &[GuidePageMeta],
    mut entries: Vec<SearchIndexEntry>,
    bodies: &BTreeMap<String, String>,
) -> Vec<PreparedSearchEntry> {
    // Fill gaps in a partial index, including when the entire index is unavailable.
    for page in pages {
        if !entries.iter().any(|entry| entry.key == page.key) {
            entries.push(SearchIndexEntry {
                key: page.key.clone(),
                group: page.group.clone(),
                title: page.title.clone(),
                path: page.path.clone(),
                aliases: page.aliases.clone(),
                headings: page
                    .headings
                    .iter()
                    .map(|heading| heading.title.clone())
                    .collect(),
                body_excerpt: page.description.clone(),
            });
        }
    }
    entries
        .into_iter()
        .map(|entry| {
            let markdown = bodies.get(&entry.key).map_or("", String::as_str);
            PreparedSearchEntry {
                key: entry.key,
                group: entry.group,
                title_lower: entry.title.to_lowercase(),
                title: entry.title,
                path: entry.path,
                aliases_lower: entry.aliases.join(" ").to_lowercase(),
                headings_lower: entry.headings.join(" ").to_lowercase(),
                excerpt_lower: entry.body_excerpt.to_lowercase(),
                body_lower: markdown.to_lowercase(),
                sections: parse_prepared_sections(markdown),
            }
        })
        .collect()
}

/// Computes a GitHub / offline-manifest compatible heading slug shared with the Help reader.
pub fn guide_heading_anchor_slug(raw_heading: &str) -> String {
    let mut slug = String::with_capacity(raw_heading.len());
    let mut separator = false;
    for ch in raw_heading.chars() {
        if ch.is_ascii_alphanumeric() {
            if separator {
                slug.push('-');
            }
            slug.push(ch.to_ascii_lowercase());
            separator = false;
        } else if ch == '-' || ch.is_whitespace() {
            separator = !slug.is_empty();
        }
    }
    slug
}

/// Parses an ATX Markdown heading line (`# .. ######`) and extracts `(clean_line, title, explicit_anchor)`.
/// Shared between offline guide full-text indexing and the F1 Help reader so section anchors never drift.
pub fn parse_guide_heading_line(trimmed: &str) -> Option<(String, String, Option<String>)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let raw_title = rest.trim().trim_end_matches('#').trim();
    let explicit = raw_title
        .strip_suffix('}')
        .and_then(|text| text.rsplit_once("{#"))
        .map(|(title, anchor)| (title.trim(), anchor.trim()))
        .filter(|(_, anchor)| {
            !anchor.is_empty()
                && anchor
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        });
    let (title, explicit) = match explicit {
        Some((title, anchor)) => (title, Some(anchor.to_ascii_lowercase())),
        None => (raw_title, None),
    };
    if title.is_empty() {
        return None;
    }
    let clean_line = format!("{} {title}", &trimmed[..hashes]);
    Some((clean_line, title.to_owned(), explicit))
}

fn parse_prepared_sections(md: &str) -> Vec<PreparedSection> {
    let mut sections = Vec::new();
    let mut current = PreparedSection::default();
    let mut seen_slugs = BTreeMap::<String, usize>::new();
    let mut in_fence: Option<&str> = None;

    for line in md.lines() {
        let trimmed = line.trim_start();
        let text = if let Some(fence) = in_fence {
            if trimmed.starts_with(fence) {
                in_fence = None;
                continue;
            }
            // Code keeps trailing whitespace and lines made entirely of punctuation.
            trimmed
        } else if let Some(fence) = ["```", "~~~"]
            .into_iter()
            .find(|&mark| trimmed.starts_with(mark))
        {
            in_fence = Some(fence);
            continue;
        } else if let Some((_, title, explicit_anchor)) = parse_guide_heading_line(trimmed) {
            if !current.lines.is_empty() || current.heading_raw.is_some() {
                sections.push(current);
            }
            let base = explicit_anchor.unwrap_or_else(|| guide_heading_anchor_slug(&title));
            let anchor = (!base.is_empty()).then(|| {
                let count = seen_slugs.entry(base.clone()).or_default();
                *count += 1;
                if *count == 1 {
                    base
                } else {
                    format!("{base}-{}", *count - 1)
                }
            });
            current = PreparedSection {
                anchor,
                heading_lower: title.to_lowercase(),
                heading_raw: Some(title),
                lines: Vec::new(),
            };
            continue;
        } else {
            let text = trimmed.trim_end();
            if text
                .chars()
                .all(|ch| matches!(ch, '-' | '_' | '*' | '=' | '|' | ':' | ' '))
            {
                continue;
            }
            text
        };
        if !text.is_empty() {
            current.lines.push(PreparedLine {
                raw: text.to_owned(),
                lower: text.to_lowercase(),
            });
        }
    }
    if !current.lines.is_empty() || current.heading_raw.is_some() {
        sections.push(current);
    }
    sections
}

fn match_score(
    text: &str,
    query: &str,
    terms: &[&str],
    phrase_points: u32,
    term_points: u32,
) -> u32 {
    let mut score = if text.contains(query) {
        phrase_points
    } else {
        0
    };
    for term in terms {
        if text.contains(term) {
            score += term_points;
        }
    }
    score
}

fn find_best_passage(
    sections: &[PreparedSection],
    query: &str,
    terms: &[&str],
) -> (Option<String>, Option<String>) {
    let mut best_score = 0;
    let mut best_anchor = None;
    let mut best_snippet = None;
    for section in sections {
        let head_score = match_score(&section.heading_lower, query, terms, 40, 8);
        if head_score > best_score {
            best_score = head_score;
            best_anchor = section.anchor.as_ref();
            best_snippet = section
                .lines
                .first()
                .map(|line| &line.raw)
                .or(section.heading_raw.as_ref());
        }
        for line in &section.lines {
            let mut score = match_score(&line.lower, query, terms, 36, 7);
            if score > 0 && head_score > 0 {
                score += 4;
            }
            if score > best_score {
                best_score = score;
                best_anchor = section.anchor.as_ref();
                best_snippet = Some(&line.raw);
            }
        }
    }
    (
        best_anchor.cloned(),
        best_snippet.map(|text| clean_snippet(text)),
    )
}

fn strip_markdown_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, after_open)) = rest.split_once('[') {
        out.push_str(prefix);
        if let Some((label, after_paren)) = after_open.split_once("](")
            && let Some((_, suffix)) = after_paren.split_once(')')
        {
            out.push_str(label);
            rest = suffix;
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
