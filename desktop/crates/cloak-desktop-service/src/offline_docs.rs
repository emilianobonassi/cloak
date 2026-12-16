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
    index_entries: Vec<SearchIndexEntry>,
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
        Self {
            source_commit: manifest.source_commit,
            pages: manifest.pages,
            degraded_manifest: false,
            degraded_index,
            bodies,
            index_entries,
        }
    }

    fn compiled_recovery_fallback() -> Self {
        let mut bodies = BTreeMap::new();
        bodies.insert(
            RECOVERY_GUIDE_KEY.to_owned(),
            RECOVERY_GUIDE_MARKDOWN.to_owned(),
        );
        Self {
            source_commit: "recovery-builtin".into(),
            pages: vec![GuidePageMeta {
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
            }],
            degraded_manifest: true,
            degraded_index: true,
            bodies,
            index_entries: Vec::new(),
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

    /// Searches bundled offline guide pages (falls back cleanly to title scan if index is damaged).
    pub fn search(&self, query: &str) -> Vec<GuideSearchHit> {
        let q = query.trim().to_ascii_lowercase();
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
                })
                .collect();
        }
        let terms: Vec<&str> = q
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();

        let mut scored: Vec<GuideSearchHit> = if !self.index_entries.is_empty() {
            self.index_entries
                .iter()
                .filter_map(|e| {
                    let mut score = 0u32;
                    let title = e.title.to_ascii_lowercase();
                    let aliases = e.aliases.join(" ").to_ascii_lowercase();
                    let headings = e.headings.join(" ").to_ascii_lowercase();
                    let body = e.body_excerpt.to_ascii_lowercase();
                    if aliases.contains(&q) {
                        score += 100;
                    }
                    if title.contains(&q) {
                        score += 80;
                    }
                    if headings.contains(&q) {
                        score += 60;
                    }
                    if body.contains(&q) {
                        score += 40;
                    }
                    for t in &terms {
                        if title.contains(t) {
                            score += 10;
                        }
                        if aliases.contains(t) {
                            score += 10;
                        }
                        if headings.contains(t) {
                            score += 6;
                        }
                        if body.contains(t) {
                            score += 3;
                        }
                    }
                    (score > 0).then(|| GuideSearchHit {
                        key: e.key.clone(),
                        group: e.group.clone(),
                        title: e.title.clone(),
                        path: e.path.clone(),
                        score,
                    })
                })
                .collect()
        } else {
            // Degraded-index fallback: browse and filter by page title/description cleanly.
            self.pages
                .iter()
                .filter_map(|p| {
                    let hay = format!("{} {}", p.title, p.description).to_ascii_lowercase();
                    let score: u32 = terms.iter().filter(|t| hay.contains(**t)).count() as u32 * 10;
                    (score > 0).then(|| GuideSearchHit {
                        key: p.key.clone(),
                        group: p.group.clone(),
                        title: p.title.clone(),
                        path: p.path.clone(),
                        score,
                    })
                })
                .collect()
        };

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
