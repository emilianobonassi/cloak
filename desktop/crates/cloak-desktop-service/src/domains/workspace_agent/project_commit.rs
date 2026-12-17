//! Capability-scoped atomic `ProjectCommit`, durable pre-write intent recovery,
//! `similar::TextDiff` unified diffs/excerpts, `package.json` command inspection,
//! unread named-file detection, and 3-OS zero-network confined worker spawn.

use cap_std::ambient_authority;
use cap_std::fs::{Dir, Metadata, OpenOptions};
use chrono::Utc;
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

/// Maximum UTF-8 text file size accepted for scoped reading and atomic commits (1 MiB).
pub const PROJECT_TEXT_LIMIT: u64 = 1 << 20;

#[cfg(target_os = "macos")]
const WORKER_SEATBELT_PROFILE: &str = r#"(version 1)
(deny default)
(import "system.sb")
(deny network*)
(allow process-exec (literal (param "WORKER")))
(allow file-read* file-map-executable
    (literal (param "WORKER"))
    (subpath "/System/Library")
    (subpath "/usr/lib")
    (subpath "/private/var/db/dyld"))
(allow sysctl-read)
(allow file-read-metadata (literal "/") (literal "/private") (literal "/private/var"))
(allow file-read* file-write* (subpath (param "TEMP")) (literal "/dev/null"))
(allow file-read* (literal "/dev/random") (literal "/dev/urandom"))
"#;

pub fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Normalizes a path segment or filename to Unicode NFC lowercase for alias collision checks.
pub fn alias(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

/// Returns `true` when a single path segment is visible, safe, and not a secret/build artifact.
pub fn allowed_part(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['\\', '/', ':', '\0'])
        && !name.ends_with([' ', '.'])
        && !name.chars().any(char::is_control)
        && !matches!(
            name.to_lowercase().as_str(),
            "target"
                | "node_modules"
                | "vendor"
                | "dist"
                | "build"
                | "secrets"
                | "credentials"
                | "id_ed25519"
                | "id_rsa"
                | "credentials.json"
                | "secrets.json"
                | "__pycache__"
        )
        && !matches!(
            name.rsplit('.')
                .next()
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "pem"
                | "crt"
                | "der"
                | "key"
                | "pfx"
                | "p12"
                | "keystore"
                | "kdbx"
                | "sqlite"
                | "db"
                | "env"
        )
}

pub fn dir_identity(meta: &Metadata) -> String {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as _;
        format!("{}:{}", meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        format!("{:?}", meta.created())
    }
}

fn ordinary(meta: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as _;
        meta.is_file() && meta.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        meta.is_file() && !meta.is_symlink()
    }
}

fn file_mode(meta: &Metadata) -> u32 {
    #[cfg(unix)]
    {
        use cap_std::fs::PermissionsExt as _;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            0o444
        } else {
            0o600
        }
    }
}

fn verified_file(parent: &Dir, name: &str) -> Result<Option<FileContent>, String> {
    let metadata = match parent.symlink_metadata(name) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not inspect '{name}': {e}")),
    };
    if !ordinary(&metadata) || metadata.len() > PROJECT_TEXT_LIMIT {
        return Err(format!(
            "'{name}' must be a regular unlinked text file up to 1 MB."
        ));
    }
    let file = parent
        .open(name)
        .map_err(|e| format!("Could not open '{name}': {e}"))?;
    let opened = file
        .metadata()
        .map_err(|e| format!("Could not inspect opened '{name}': {e}"))?;
    if !ordinary(&opened) || dir_identity(&opened) != dir_identity(&metadata) {
        return Err(format!("'{name}' changed while opening."));
    }
    let mut text = String::new();
    file.take(PROJECT_TEXT_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| format!("Only UTF-8 text files can be opened ('{name}')."))?;
    if text.contains('\0') || text.len() as u64 > PROJECT_TEXT_LIMIT {
        return Err(format!("'{name}' is too large or contains binary data."));
    }
    Ok(Some(FileContent {
        text,
        mode: file_mode(&metadata),
    }))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub text: String,
    pub mode: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub destination: Option<String>,
    pub before: Option<FileContent>,
    pub after: Option<FileContent>,
    pub selected: bool,
}

impl FileChange {
    pub fn verb(&self) -> &'static str {
        if self.destination.is_some() {
            "Rename"
        } else if self.before.is_none() {
            "Create"
        } else if self.after.is_none() {
            "Remove"
        } else {
            "Edit"
        }
    }

    pub fn label(&self) -> String {
        if let Some(to) = &self.destination {
            format!("{} -> {to}", self.path)
        } else {
            self.path.clone()
        }
    }

    /// Generates a crisp `similar::TextDiff` unified diff with 3 lines of context.
    pub fn diff(&self) -> String {
        if let Some(to) = &self.destination {
            return format!("rename from {}\nrename to {to}", self.path);
        }
        let old = self.before.as_ref().map_or("", |v| v.text.as_str());
        let new = self.after.as_ref().map_or("", |v| v.text.as_str());
        let from = if self.before.is_none() {
            "/dev/null".to_owned()
        } else {
            format!("a/{}", self.path)
        };
        let to = if self.after.is_none() {
            "/dev/null".to_owned()
        } else {
            format!("b/{}", self.destination.as_deref().unwrap_or(&self.path))
        };
        similar::TextDiff::from_lines(old, new)
            .unified_diff()
            .context_radius(3)
            .header(&from, &to)
            .to_string()
    }

    /// Returns a concise up-to-3-line removed + up-to-3-line added excerpt for quick scanning.
    pub fn excerpt(&self) -> Vec<(bool, String)> {
        if self.destination.is_some() {
            return Vec::new();
        }
        let before = self.before.as_ref().map_or("", |v| v.text.as_str());
        let after = self.after.as_ref().map_or("", |v| v.text.as_str());
        let first: usize = before
            .split_inclusive('\n')
            .zip(after.split_inclusive('\n'))
            .take_while(|(a, b)| a == b)
            .map(|(line, _)| line.len())
            .sum();
        let (a, b) = (&before[first..], &after[first..]);
        let tail: usize = a
            .split_inclusive('\n')
            .rev()
            .zip(b.split_inclusive('\n').rev())
            .take_while(|(x, y)| x == y)
            .map(|(line, _)| line.len())
            .sum();
        let mut lines = Vec::new();
        for (added, body) in [(false, a), (true, b)] {
            let trimmed_len = body.len().saturating_sub(tail);
            let mut excerpt = body[..trimmed_len].lines();
            for line in excerpt.by_ref().take(3) {
                let text = if line.is_empty() {
                    "Blank line".to_owned()
                } else {
                    let mut chars = line.chars();
                    let mut out: String = chars.by_ref().take(170).collect();
                    if chars.next().is_some() {
                        out.push('…');
                    }
                    out
                };
                lines.push((added, text));
            }
            if excerpt.next().is_some() {
                lines.push((
                    added,
                    "… See exact changes for the remaining lines".to_owned(),
                ));
            }
        }
        lines
    }

    pub fn reversed(&self) -> Self {
        Self {
            path: self
                .destination
                .clone()
                .unwrap_or_else(|| self.path.clone()),
            destination: self.destination.as_ref().map(|_| self.path.clone()),
            before: self.after.clone(),
            after: self.before.clone(),
            selected: true,
        }
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.path.as_str()).chain(self.destination.as_deref())
    }
}

/// Builds a standard git-header unified diff using `similar::TextDiff` (accepted by GPUI Kit `Diff`).
pub fn unified_diff(rel_path: &str, original: &str, proposed: &str) -> String {
    let body = similar::TextDiff::from_lines(original, proposed)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{rel_path}"), &format!("b/{rel_path}"))
        .to_string();
    if body.is_empty() {
        return String::new();
    }
    format!("diff --git a/{rel_path} b/{rel_path}\n{body}")
}

/// Capability-scoped project folder handle pinning `(dev, ino)` identity across every operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRoot {
    pub path: PathBuf,
    pub name: String,
    pub read_only: bool,
    pub excluded: BTreeSet<String>,
    pub identity: String,
    #[serde(skip)]
    dir: Option<Arc<Dir>>,
}

impl ProjectRoot {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        cloak_core::storage::reject_symlink_path(&path)
            .map_err(|e| format!("Project folder symlink rejected: {e}"))?;
        let canon = path
            .canonicalize()
            .map_err(|e| format!("Folder unreadable: {e}"))?;
        let name = canon
            .file_name()
            .ok_or_else(|| "Choose a specific project folder.".to_owned())?
            .to_string_lossy()
            .into_owned();
        let dir = Dir::open_ambient_dir(&canon, ambient_authority())
            .map_err(|e| format!("Could not open folder capability: {e}"))?;
        let meta = dir
            .dir_metadata()
            .map_err(|e| format!("Could not inspect folder identity: {e}"))?;
        Ok(Self {
            path: canon,
            name,
            read_only: false,
            excluded: BTreeSet::new(),
            identity: dir_identity(&meta),
            dir: Some(Arc::new(dir)),
        })
    }

    pub fn open_verified(
        path: PathBuf,
        expected_identity: &str,
        read_only: bool,
        excluded: BTreeSet<String>,
    ) -> Result<Self, String> {
        let mut opened = Self::open(path)?;
        if !expected_identity.is_empty() && opened.identity != expected_identity {
            return Err(
                "The granted project folder was moved or replaced. Reconnect it to continue."
                    .into(),
            );
        }
        opened.read_only = read_only;
        opened.excluded = excluded;
        Ok(opened)
    }

    pub fn root(&self) -> Result<&Dir, String> {
        let dir = self
            .dir
            .as_deref()
            .ok_or_else(|| "Reconnect the project folder to continue.".to_owned())?;
        let current = Dir::open_ambient_dir(&self.path, ambient_authority())
            .map_err(|_| "The project folder is no longer available.".to_owned())?;
        let live_meta = current
            .dir_metadata()
            .map_err(|_| "Could not verify project folder identity.".to_owned())?;
        if dir_identity(&live_meta) != self.identity {
            return Err("The project folder was moved or replaced. Choose it again.".into());
        }
        Ok(dir)
    }

    pub fn resolve(&self, path: &str) -> Result<(Dir, String), String> {
        if self.excluded.iter().any(|f| alias(f) == alias(path)) {
            return Err(format!("'{path}' is excluded from project access."));
        }
        let trimmed = path.strip_prefix("./").unwrap_or(path);
        if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains('\\') {
            return Err(format!(
                "Use a relative visible path inside the project ('{path}')."
            ));
        }
        let mut parts = trimmed.split('/').peekable();
        let mut dir = self
            .root()?
            .try_clone()
            .map_err(|e| format!("Could not clone folder capability: {e}"))?;
        while let Some(part) = parts.next() {
            if !allowed_part(part) {
                return Err(format!(
                    "Secret or protected path '{path}' is excluded from project access."
                ));
            }
            if parts.peek().is_none() {
                return Ok((dir, part.to_owned()));
            }
            let meta = dir
                .symlink_metadata(part)
                .map_err(|e| format!("Folder segment '{part}' unavailable: {e}"))?;
            if !meta.is_dir() || meta.is_symlink() {
                return Err(format!("'{path}' traverses a symlink or non-directory."));
            }
            let sub = dir
                .open_dir(part)
                .map_err(|e| format!("Could not open directory '{part}': {e}"))?;
            let sub_meta = sub
                .dir_metadata()
                .map_err(|e| format!("Could not verify directory '{part}': {e}"))?;
            if dir_identity(&sub_meta) != dir_identity(&meta) {
                return Err(format!("Directory '{part}' changed while opening."));
            }
            dir = sub;
        }
        Err("Supply a filename.".into())
    }

    pub fn read_listed(&self, path: &str) -> Result<Option<FileContent>, String> {
        let (dir, name) = self.resolve(path)?;
        verified_file(&dir, &name)
    }

    /// Reads a file after verifying Unicode NFC/case spelling uniqueness in its parent directory.
    pub fn read(&self, path: &str) -> Result<Option<FileContent>, String> {
        let (dir, name) = self.resolve(path)?;
        let mut found = false;
        let normalized = alias(&name);
        let entries = dir
            .entries()
            .map_err(|e| format!("Could not list parent directory for '{path}': {e}"))?;
        for entry in entries.flatten() {
            let other = entry.file_name();
            if alias(&other.to_string_lossy()) == normalized {
                if found || other != name.as_str() {
                    return Err(format!(
                        "Use the exact filename spelling for '{path}' (Unicode/case alias rejected)."
                    ));
                }
                found = true;
            }
        }
        verified_file(&dir, &name)
    }

    pub fn list_files(&self, limit: u64, max: usize) -> Result<Vec<String>, String> {
        let root = self.root()?;
        let cloned = root
            .try_clone()
            .map_err(|e| format!("Could not clone root capability: {e}"))?;
        let mut stack = vec![(String::new(), cloned)];
        let mut paths = Vec::new();
        'walk: while let Some((prefix, dir)) = stack.pop() {
            let Ok(entries) = dir.entries() else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !allowed_part(&name) {
                    continue;
                }
                let rel = format!("{prefix}{name}");
                if self.excluded.iter().any(|ex| alias(ex) == alias(&rel)) {
                    continue;
                }
                let Ok(meta) = dir.symlink_metadata(&name) else {
                    continue;
                };
                if meta.is_dir()
                    && !meta.is_symlink()
                    && let Ok(child) = dir.open_dir(&name)
                    && child
                        .dir_metadata()
                        .is_ok_and(|o| dir_identity(&o) == dir_identity(&meta))
                {
                    stack.push((format!("{rel}/"), child));
                } else if ordinary(&meta) && meta.len() <= limit {
                    paths.push(rel);
                    if paths.len() >= max {
                        break 'walk;
                    }
                }
            }
        }
        paths.sort();
        Ok(paths)
    }

    pub fn preflight(&self, change: &FileChange) -> Result<(), String> {
        if self.read_only {
            return Err("This folder is read-only.".into());
        }
        if change.destination.is_none() && change.before.is_none() && change.after.is_none() {
            return Err(format!(
                "Empty file change for '{}' is invalid.",
                change.path
            ));
        }
        if change.destination.is_some()
            && (change.before.is_none() || change.after != change.before)
        {
            return Err(format!(
                "Rename for '{}' requires matching before and after bytes.",
                change.path
            ));
        }
        if self.read(&change.path)? != change.before {
            return Err(format!("{} changed outside Cloak.", change.path));
        }
        if change.before.as_ref().is_some_and(|b| b.mode & 0o222 == 0) {
            return Err(format!("{} is read-only.", change.path));
        }
        if change
            .after
            .as_ref()
            .is_some_and(|v| v.text.len() as u64 > PROJECT_TEXT_LIMIT || v.text.contains('\0'))
        {
            return Err("This change is too large or contains binary data.".into());
        }
        if let Some(to) = &change.destination
            && (alias(to) == alias(&change.path) || self.read(to)?.is_some())
        {
            return Err(format!("Destination '{}' is already in use.", to));
        }
        Ok(())
    }

    pub fn applied(&self, change: &FileChange) -> Result<bool, String> {
        if let Some(to) = &change.destination {
            return Ok(self.read(&change.path)?.is_none() && self.read(to)? == change.after);
        }
        Ok(self.read(&change.path)? == change.after)
    }

    /// Atomically commits one file change (Create / Edit / Rename / Delete) inside `self`.
    pub fn apply_one(&self, change: &FileChange) -> Result<(), String> {
        self.preflight(change)?;
        let (dir, name) = self.resolve(&change.path)?;
        let temp = format!(".cloak-{}", Uuid::new_v4().simple());
        if let Some(to) = &change.destination {
            let (out, to_name) = self.resolve(to)?;
            move_new(&dir, &name, &out, &to_name)
                .map_err(|e| format!("Atomic rename failed for '{}': {e}", change.path))?;
            if verified_file(&out, &to_name)? != change.after {
                let _ = move_new(&out, &to_name, &dir, &name);
                return Err(format!("'{}' changed during rename.", change.path));
            }
            sync_dir_best_effort(&out);
            sync_dir_best_effort(&dir);
        } else if let Some(next) = &change.after {
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use cap_std::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            let mut stage = dir
                .open_with(&temp, &options)
                .map_err(|e| format!("Could not create temp file for '{}': {e}", change.path))?;
            let prep = (|| -> Result<(), String> {
                stage
                    .write_all(next.text.as_bytes())
                    .map_err(|e| format!("Write failed for '{}': {e}", change.path))?;
                #[cfg(unix)]
                {
                    use cap_std::fs::{Permissions, PermissionsExt as _};
                    let safe_mode = next.mode & 0o777;
                    stage
                        .set_permissions(Permissions::from_mode(safe_mode))
                        .map_err(|e| format!("Permission restore failed: {e}"))?;
                }
                stage
                    .sync_all()
                    .map_err(|e| format!("Sync failed for '{}': {e}", change.path))?;
                self.preflight(change)?;
                Ok(())
            })();
            drop(stage);
            if let Err(err) = prep {
                let _ = dir.remove_file(&temp);
                return Err(err);
            }
            if change.before.is_none() {
                if let Err(err) = move_new(&dir, &temp, &dir, &name) {
                    let _ = dir.remove_file(&temp);
                    return Err(format!("Atomic create failed for '{}': {err}", change.path));
                }
                sync_dir_best_effort(&dir);
            } else if let Some(expected_before) = &change.before {
                swap_staged_edit(&dir, &temp, &name, expected_before, next)?;
                sync_dir_best_effort(&dir);
            }
        } else {
            move_new(&dir, &name, &dir, &temp)
                .map_err(|e| format!("Atomic delete stage failed for '{}': {e}", change.path))?;
            if !matches!(verified_file(&dir, &temp), Ok(old) if old == change.before) {
                let _ = move_new(&dir, &temp, &dir, &name);
                return Err(format!(
                    "'{}' changed externally before removal.",
                    change.path
                ));
            }
            dir.remove_file(&temp)
                .map_err(|e| format!("Could not remove '{}': {e}", change.path))?;
            sync_dir_best_effort(&dir);
        }
        if !self.applied(change)? {
            return Err(format!(
                "Could not verify saved bytes for '{}'.",
                change.path
            ));
        }
        Ok(())
    }
}

/// Atomically swaps a staged temp file with an existing target using `RenameFlags::EXCHANGE`
/// on macOS/Linux, immediately reversing the swap if the displaced file drifted concurrently.
pub fn swap_staged_edit(
    dir: &Dir,
    temp_name: &str,
    target_name: &str,
    expected_before: &FileContent,
    expected_after: &FileContent,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::fs::{RenameFlags, renameat_with};
        let swap = || renameat_with(dir, temp_name, dir, target_name, RenameFlags::EXCHANGE);
        if let Err(err) = swap() {
            let _ = dir.remove_file(temp_name);
            return Err(format!("Atomic swap failed on '{target_name}': {err}"));
        }
        if !matches!(verified_file(dir, temp_name), Ok(Some(old)) if &old == expected_before) {
            if matches!(
                verified_file(dir, target_name),
                Ok(Some(cur)) if cur.text == expected_after.text
            ) {
                match swap() {
                    Ok(()) => {
                        let _ = dir.remove_file(temp_name);
                        return Err(format!(
                            "'{target_name}' changed externally while saving; original external edit preserved."
                        ));
                    }
                    Err(swap_err) => {
                        return Err(format!(
                            concat!(
                                "'{}' changed externally while saving and rollback swap failed ({}); ",
                                "displaced bytes kept in '{}'."
                            ),
                            target_name, swap_err, temp_name
                        ));
                    }
                }
            }
            return Err(format!(
                "'{target_name}' changed externally while saving; displaced bytes kept in '{temp_name}' for inspection."
            ));
        }
        dir.remove_file(temp_name)
            .map_err(|e| format!("Could not clean temp file for '{target_name}': {e}"))?;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (expected_before, expected_after);
        dir.rename(temp_name, dir, target_name)
            .map_err(|e| format!("Atomic replace failed on '{target_name}': {e}"))
    }
}

fn sync_dir_best_effort(dir: &Dir) {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let _ = rustix::fs::fsync(dir);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = dir;
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn move_new(a: &Dir, from: &str, b: &Dir, to: &str) -> std::io::Result<()> {
    Ok(rustix::fs::renameat_with(
        a,
        from,
        b,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )?)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn move_new(a: &Dir, from: &str, b: &Dir, to: &str) -> std::io::Result<()> {
    a.hard_link(from, b, to)?;
    a.remove_file(from)
}

/// Validates a relative path strictly stays inside `root` using capability-based traversal.
pub fn validate_scoped_rel_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    if rel.trim().is_empty() || p.is_absolute() || rel.chars().any(char::is_control) {
        return Err(
            "Absolute, control, or empty paths are refused outside the granted folder.".into(),
        );
    }
    let mut normalized_parts = Vec::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if !allowed_part(&s) {
                    return Err(format!(
                        "Secret or protected path '{rel}' is excluded from agent access."
                    ));
                }
                normalized_parts.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Path escape '{rel}' is refused."));
            }
        }
    }
    if normalized_parts.is_empty() {
        return Err("Supply a filename.".into());
    }
    let normalized = normalized_parts.join("/");
    let project = ProjectRoot::open(root.to_path_buf())?;
    let (dir, leaf) = project.resolve(&normalized)?;
    match dir.symlink_metadata(&leaf) {
        Ok(meta) => {
            if meta.is_symlink() {
                return Err(format!("Symlink '{rel}' is refused inside scoped folder."));
            }
            if !ordinary(&meta) {
                return Err(format!(
                    "Hardlinked or non-regular file '{rel}' is refused inside scoped folder."
                ));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Metadata error for '{rel}': {e}")),
    }
    let mut out = project.path;
    for seg in normalized_parts {
        out.push(seg);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileDiskState {
    MatchesRequested,
    Unchanged,
    NeedsReview,
}

impl FileDiskState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::MatchesRequested => "matches requested change",
            Self::Unchanged => "unchanged",
            Self::NeedsReview => "needs review",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecoveryStatus {
    pub path: String,
    pub state: FileDiskState,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Proposed,
    Applying,
    Saved,
    Discarded,
    Undoing,
    Undone,
    Conflict(String),
    Uncertain(Vec<FileRecoveryStatus>),
}

impl ReviewState {
    pub fn uncertain_summary(&self) -> Option<String> {
        match self {
            Self::Uncertain(rows) => Some(
                rows.iter()
                    .map(|r| format!("{} · {} ({})", r.path, r.state.label(), r.detail))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    }
}

/// Persisted pre-write commit intent stored in SQLite WAL BEFORE the first filesystem write.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectCommit {
    pub operation: String,
    pub thread_id: String,
    pub patch_id: String,
    pub project: ProjectRoot,
    pub changes: Vec<FileChange>,
    pub undo: bool,
}

impl ProjectCommit {
    /// Inspects live disk state without mutating any project file.
    pub fn outcome(&self) -> ReviewState {
        if self
            .changes
            .iter()
            .all(|c| self.project.applied(c).unwrap_or(false))
        {
            return if self.undo {
                ReviewState::Undone
            } else {
                ReviewState::Saved
            };
        }
        if self
            .changes
            .iter()
            .all(|c| self.project.preflight(c).is_ok())
        {
            return if self.undo {
                ReviewState::Saved
            } else {
                ReviewState::Proposed
            };
        }
        let statuses = self
            .changes
            .iter()
            .map(|c| {
                if self.project.applied(c).unwrap_or(false) {
                    FileRecoveryStatus {
                        path: c.path.clone(),
                        state: FileDiskState::MatchesRequested,
                        detail: "Disk contents match the requested update.".into(),
                    }
                } else if self.project.preflight(c).is_ok() {
                    FileRecoveryStatus {
                        path: c.path.clone(),
                        state: FileDiskState::Unchanged,
                        detail: "Original bytes are still intact on disk.".into(),
                    }
                } else {
                    FileRecoveryStatus {
                        path: c.path.clone(),
                        state: FileDiskState::NeedsReview,
                        detail: "Disk bytes match neither expected before nor after.".into(),
                    }
                }
            })
            .collect();
        ReviewState::Uncertain(statuses)
    }

    /// Re-opens the project capability read-only and returns its live `ReviewState` without writing.
    pub fn inspect_live_outcome(&self) -> Result<ReviewState, String> {
        let live_root = ProjectRoot::open_verified(
            self.project.path.clone(),
            &self.project.identity,
            self.project.read_only,
            self.project.excluded.clone(),
        )?;
        let probe = Self {
            operation: self.operation.clone(),
            thread_id: self.thread_id.clone(),
            patch_id: self.patch_id.clone(),
            project: live_root,
            changes: self.changes.clone(),
            undo: self.undo,
        };
        Ok(probe.outcome())
    }

    /// Re-opens the project capability read-only to reconcile an interrupted intent on startup.
    pub fn reconcile_interrupted(&self) -> ReviewState {
        match self.inspect_live_outcome() {
            Ok(ReviewState::Uncertain(rows)) => ReviewState::Uncertain(rows),
            Ok(other) => {
                let matches_target = (!self.undo && other == ReviewState::Saved)
                    || (self.undo && other == ReviewState::Undone);
                let still_original = (!self.undo && other == ReviewState::Proposed)
                    || (self.undo && other == ReviewState::Saved);
                let (state, note) = if matches_target {
                    (
                        FileDiskState::MatchesRequested,
                        "Cloak closed before verification finished; files match target state.",
                    )
                } else if still_original {
                    (
                        FileDiskState::Unchanged,
                        "Cloak closed before verification finished; original bytes are intact.",
                    )
                } else {
                    (
                        FileDiskState::NeedsReview,
                        "Cloak closed before verification finished; compare files before writing.",
                    )
                };
                let rows = self
                    .changes
                    .iter()
                    .map(|c| FileRecoveryStatus {
                        path: c.path.clone(),
                        state,
                        detail: note.into(),
                    })
                    .collect();
                ReviewState::Uncertain(rows)
            }
            Err(err) => {
                let rows = self
                    .changes
                    .iter()
                    .map(|c| FileRecoveryStatus {
                        path: c.path.clone(),
                        state: FileDiskState::NeedsReview,
                        detail: format!(
                            "Cloak closed before verification finished ({err}). Nothing was written."
                        ),
                    })
                    .collect();
                ReviewState::Uncertain(rows)
            }
        }
    }

    /// Executes a durable multi-file commit:
    /// 1. Preflights EVERY file before touching disk.
    /// 2. Persists pre-write intent to SQLite WAL (`synchronous = FULL`).
    /// 3. Applies each file atomically (`apply_one`).
    /// 4. Rolls back earlier files in reverse on any failure, surfacing `ReviewState::Uncertain`
    ///    if disk state cannot be verified clean.
    pub fn commit(&self, store: &CommitIntentStore) -> ReviewState {
        if self.changes.is_empty() {
            return ReviewState::Conflict("No file changes were selected.".into());
        }
        for change in &self.changes {
            if let Err(err) = self.project.preflight(change) {
                return ReviewState::Conflict(format!("{err} No files were written."));
            }
        }
        if let Err(err) = store.record_in_progress(self) {
            return ReviewState::Conflict(format!(
                "Could not persist pre-write recovery log ({err}). No files were written."
            ));
        }
        for (ix, change) in self.changes.iter().enumerate() {
            if let Err(err) = self.project.apply_one(change) {
                for saved in self.changes[..ix].iter().rev() {
                    let _ = self.project.apply_one(&saved.reversed());
                }
                let outcome = self.outcome();
                if matches!(
                    (&outcome, self.undo),
                    (ReviewState::Proposed, false) | (ReviewState::Saved, true)
                ) {
                    let _ = store.clear_intent(&self.operation);
                    return ReviewState::Conflict(format!(
                        "{err} The original contents are in place."
                    ));
                }
                if let ReviewState::Uncertain(_) = &outcome {
                    let _ = store.mark_uncertain(&self.operation);
                } else {
                    let _ = store.clear_intent(&self.operation);
                }
                return outcome;
            }
        }
        let outcome = self.outcome();
        if matches!(outcome, ReviewState::Saved | ReviewState::Undone) {
            let _ = store.clear_intent(&self.operation);
        } else {
            let _ = store.mark_uncertain(&self.operation);
        }
        outcome
    }
}

type UnresolvedIntentCache = Option<BTreeMap<String, BTreeSet<String>>>;

/// Owner-only SQLite WAL intent journal for durable pre-write crash recovery.
#[derive(Clone, Debug)]
pub struct CommitIntentStore {
    db_path: PathBuf,
    cached_unresolved: Arc<Mutex<UnresolvedIntentCache>>,
    #[cfg(test)]
    disk_list_queries: Arc<std::sync::atomic::AtomicUsize>,
}

impl CommitIntentStore {
    pub fn new(workspace_root: &Path) -> Self {
        let db_path = workspace_root.join("project_commit_intents.sqlite");
        let initial_cache = (!db_path.exists()).then(BTreeMap::new);
        Self {
            db_path,
            cached_unresolved: Arc::new(Mutex::new(initial_cache)),
            #[cfg(test)]
            disk_list_queries: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, UnresolvedIntentCache> {
        self.cached_unresolved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns cached unresolved operation IDs for `thread_id` without touching disk.
    /// Populated at startup and kept current across `record_in_progress`, `clear_intent`,
    /// `clear_intents_for_thread`, and `list_unresolved_intents`.
    pub fn cached_unresolved_ops_for_thread(&self, thread_id: &str) -> Vec<String> {
        self.lock_cache()
            .as_ref()
            .and_then(|map| map.get(thread_id))
            .map(|ops| ops.iter().cloned().collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn disk_list_query_count(&self) -> usize {
        self.disk_list_queries
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn open_conn(&self) -> Result<Connection, String> {
        if let Some(parent) = self.db_path.parent() {
            cloak_core::storage::make_owner_only_dir(parent)
                .map_err(|e| format!("Could not prepare intent store directory: {e}"))?;
        }
        #[cfg(unix)]
        if !self.db_path.exists() {
            use std::os::unix::fs::OpenOptionsExt as _;
            let _ = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&self.db_path);
        }
        let conn = Connection::open(&self.db_path)
            .map_err(|e| format!("Could not open commit intent database: {e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA secure_delete = ON;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS pending_project_commits (
                 operation_id TEXT PRIMARY KEY,
                 thread_id TEXT NOT NULL,
                 patch_id TEXT NOT NULL,
                 status TEXT NOT NULL,
                 payload_json TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );",
        )
        .map_err(|e| format!("Could not initialize commit intent schema: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&self.db_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(conn)
    }

    pub fn record_in_progress(&self, commit: &ProjectCommit) -> Result<(), String> {
        let conn = self.open_conn()?;
        let payload = serde_json::to_string(commit)
            .map_err(|e| format!("Could not serialize commit intent: {e}"))?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT OR REPLACE INTO pending_project_commits
             (operation_id, thread_id, patch_id, status, payload_json, updated_at)
             VALUES (?1, ?2, ?3, 'in_progress', ?4, ?5)",
            params![
                commit.operation,
                commit.thread_id,
                commit.patch_id,
                payload,
                now
            ],
        )
        .map_err(|e| format!("Could not write commit intent: {e}"))?;
        if let Some(map) = self.lock_cache().as_mut() {
            map.entry(commit.thread_id.clone())
                .or_default()
                .insert(commit.operation.clone());
        }
        Ok(())
    }

    pub fn mark_uncertain(&self, operation_id: &str) -> Result<(), String> {
        let conn = self.open_conn()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE pending_project_commits SET status = 'uncertain', updated_at = ?2
             WHERE operation_id = ?1",
            params![operation_id, now],
        )
        .map_err(|e| format!("Could not update commit intent status: {e}"))?;
        Ok(())
    }

    pub fn clear_intent(&self, operation_id: &str) -> Result<(), String> {
        if !self.db_path.exists() {
            return Ok(());
        }
        let conn = self.open_conn()?;
        conn.execute(
            "DELETE FROM pending_project_commits WHERE operation_id = ?1",
            params![operation_id],
        )
        .map_err(|e| format!("Could not clear commit intent: {e}"))?;
        if let Some(map) = self.lock_cache().as_mut() {
            for ops in map.values_mut() {
                ops.remove(operation_id);
            }
            map.retain(|_, ops| !ops.is_empty());
        }
        Ok(())
    }

    pub fn clear_intents_for_thread(&self, thread_id: &str) -> Result<(), String> {
        if !self.db_path.exists() {
            if let Some(map) = self.lock_cache().as_mut() {
                map.remove(thread_id);
            }
            return Ok(());
        }
        let conn = self.open_conn()?;
        conn.execute(
            "DELETE FROM pending_project_commits WHERE thread_id = ?1",
            params![thread_id],
        )
        .map_err(|e| format!("Could not clear thread commit intents: {e}"))?;
        if let Some(map) = self.lock_cache().as_mut() {
            map.remove(thread_id);
        }
        Ok(())
    }

    /// Reads unresolved intents strictly side-effect free (read-only SQLite open; never mutates
    /// project files, DB rows, schema, or WAL state).
    pub fn list_unresolved_intents(&self) -> Result<Vec<ProjectCommit>, String> {
        #[cfg(test)]
        self.disk_list_queries
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.db_path.exists() {
            *self.lock_cache() = Some(BTreeMap::new());
            return Ok(Vec::new());
        }
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("Could not open commit intent database read-only: {e}"))?;
        let mut stmt = match conn.prepare(
            "SELECT payload_json FROM pending_project_commits
             WHERE status IN ('in_progress', 'uncertain')
             ORDER BY updated_at ASC",
        ) {
            Ok(stmt) => stmt,
            Err(rusqlite::Error::SqliteFailure(_, Some(msg))) if msg.contains("no such table") => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(format!("Could not query commit intents: {e}")),
        };
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| format!("Could not read commit intent rows: {e}"))?;
        let mut out = Vec::new();
        let mut refreshed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for item in rows {
            if let Ok(raw) = item
                && let Ok(commit) = serde_json::from_str::<ProjectCommit>(&raw)
            {
                refreshed
                    .entry(commit.thread_id.clone())
                    .or_default()
                    .insert(commit.operation.clone());
                out.push(commit);
            }
        }
        *self.lock_cache() = Some(refreshed);
        Ok(out)
    }
}

/// Distinguishes the package manager command a contributor runs from script implementations.
/// Strictly read-only inspection; never executes any command.
pub fn package_commands(name: &str, text: &str) -> Vec<String> {
    if Path::new(name)
        .file_name()
        .is_none_or(|n| n != "package.json")
    {
        return Vec::new();
    }
    let Ok(data) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some((manager, _)) = data["packageManager"]
        .as_str()
        .and_then(|v| v.split_once('@'))
    else {
        return Vec::new();
    };
    let Some(scripts) = data["scripts"].as_object() else {
        return Vec::new();
    };
    scripts
        .iter()
        .filter(|(action, val)| {
            val.is_string()
                && !action.is_empty()
                && !action.starts_with('-')
                && action
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".:_-".contains(c))
        })
        .filter_map(|(action, _)| match manager {
            "npm" if matches!(action.as_str(), "test" | "start" | "restart" | "stop") => {
                Some(format!("npm {action}"))
            }
            "yarn" | "pnpm" => Some(format!("{manager} {action}")),
            "npm" | "bun" => Some(format!("{manager} run {action}")),
            _ => None,
        })
        .collect()
}

/// Returns project files explicitly named in `question` that are absent from `read_paths`.
pub fn unread_named_files(
    project: &ProjectRoot,
    question: &str,
    read_paths: &BTreeSet<String>,
) -> Vec<String> {
    let read_aliases: BTreeSet<String> = read_paths.iter().map(|p| alias(p)).collect();
    let mut named = BTreeSet::new();
    for word in question.split_whitespace() {
        let token = word.trim_matches(|c: char| {
            matches!(
                c,
                ',' | '!'
                    | '.'
                    | ';'
                    | ':'
                    | '?'
                    | '“'
                    | '”'
                    | '\''
                    | '"'
                    | '`'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '@'
            )
        });
        let Some((base, ext)) = token.rsplit_once('.') else {
            continue;
        };
        if base.is_empty()
            || ext.is_empty()
            || !ext.chars().all(char::is_alphanumeric)
            || !token.split('/').all(allowed_part)
        {
            continue;
        }
        let exists_ordinary = project
            .resolve(token)
            .ok()
            .and_then(|(parent, leaf)| parent.symlink_metadata(leaf).ok())
            .is_some_and(|meta| ordinary(&meta) && meta.len() <= PROJECT_TEXT_LIMIT);
        if exists_ordinary && !read_aliases.contains(&alias(token)) {
            named.insert(token.to_owned());
        }
    }
    named.into_iter().collect()
}

/// Specification for spawning a zero-network confined project worker across macOS, Linux, Windows.
#[derive(Debug, Clone)]
pub struct ConfinedWorkerSpec {
    pub executable: PathBuf,
    pub args: Vec<String>,
}

/// Running handle to a 3-OS zero-network confined worker process and its isolated scratch home.
pub struct ConfinedWorkerChild {
    #[cfg(not(windows))]
    pub child: tokio::process::Child,
    #[cfg(windows)]
    pub child: cloak_win_sandbox::ConfinedWinChild,
    #[cfg(windows)]
    pub stdin: tokio::fs::File,
    #[cfg(windows)]
    pub stdout: tokio::fs::File,
    _scratch_home: tempfile::TempDir,
}

impl ConfinedWorkerChild {
    pub fn scratch_dir(&self) -> &Path {
        self._scratch_home.path()
    }
}

/// Spawns a zero-network confined worker process:
/// - macOS: `/usr/bin/sandbox-exec` with `(deny network*)` Seatbelt profile
/// - Linux: `cloak_core::linux_sandbox::wrap_command_with_bwrap` (`--unshare-net`)
/// - Windows: `cloak_win_sandbox::spawn_in_appcontainer` (`NetworkCapabilityPolicy::ZeroNetwork`)
pub async fn spawn_confined_worker(
    spec: &ConfinedWorkerSpec,
) -> Result<ConfinedWorkerChild, String> {
    let home = tempfile::tempdir().map_err(|e| format!("Could not create worker scratch: {e}"))?;
    let exe = spec
        .executable
        .canonicalize()
        .map_err(|e| format!("Worker executable unavailable: {e}"))?;

    #[cfg(not(windows))]
    {
        use std::process::Stdio;
        use tokio::process::Command;

        #[cfg(target_os = "macos")]
        let mut command = {
            let temp_canon = home
                .path()
                .canonicalize()
                .map_err(|e| format!("Scratch dir unavailable: {e}"))?;
            let mut c = Command::new("/usr/bin/sandbox-exec");
            c.arg("-D")
                .arg(format!("WORKER={}", exe.display()))
                .arg("-D")
                .arg(format!("TEMP={}", temp_canon.display()))
                .arg("-p")
                .arg(WORKER_SEATBELT_PROFILE)
                .arg(&exe)
                .args(&spec.args);
            c
        };
        #[cfg(target_os = "linux")]
        let mut command = {
            use cloak_core::linux_sandbox::{LinuxSandboxPolicy, wrap_command_with_bwrap};
            let temp_canon = home
                .path()
                .canonicalize()
                .map_err(|e| format!("Scratch dir unavailable: {e}"))?;
            let policy = LinuxSandboxPolicy::zero_egress_worker(&exe, Vec::new(), &temp_canon);
            let std_cmd = wrap_command_with_bwrap(&policy, &exe, &spec.args)
                .map_err(|e| format!("Linux zero-network worker sandbox unavailable: {e}"))?;
            Command::from(std_cmd)
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let mut command = {
            let mut c = Command::new(&exe);
            c.args(&spec.args);
            c
        };

        command
            .env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("TMPDIR", home.path())
            .env("NANOCODE_HOME", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let child = command
            .spawn()
            .map_err(|e| format!("Could not spawn confined worker: {e}"))?;
        Ok(ConfinedWorkerChild {
            child,
            _scratch_home: home,
        })
    }

    #[cfg(windows)]
    {
        use cloak_win_sandbox::{
            AppContainerProfileId, AppContainerSpawnSpec, NetworkCapabilityPolicy, StdioPolicy,
            spawn_in_appcontainer,
        };
        let app_dir = exe
            .parent()
            .ok_or_else(|| "Missing worker program directory.".to_owned())?
            .to_path_buf();
        let scratch = home.path().to_path_buf();
        let win_spec = AppContainerSpawnSpec {
            profile: AppContainerProfileId::CloakAgentWorker,
            network: NetworkCapabilityPolicy::ZeroNetwork,
            stdio: StdioPolicy::PipedStdioNullStderr,
            executable: exe,
            args: spec.args.iter().map(Into::into).collect(),
            working_dir: scratch.clone(),
            env: ["USERPROFILE", "HOME", "NANOCODE_HOME"]
                .into_iter()
                .map(|key| (key.into(), scratch.as_os_str().to_owned()))
                .collect(),
            readonly_dirs: vec![app_dir],
            readwrite_dirs: vec![scratch],
            max_active_processes: Some(1),
            max_job_memory_bytes: None,
            allow_dynamic_code: false,
        };
        let mut child = tokio::task::spawn_blocking(move || spawn_in_appcontainer(&win_spec))
            .await
            .map_err(|e| format!("AppContainer spawn join failed: {e}"))?
            .map_err(|e| format!("AppContainer zero-network spawn failed: {e}"))?;
        let stdin = tokio::fs::File::from_std(
            child
                .take_stdin()
                .ok_or_else(|| "Missing AppContainer worker stdin.".to_owned())?,
        );
        let stdout = tokio::fs::File::from_std(
            child
                .take_stdout()
                .ok_or_else(|| "Missing AppContainer worker stdout.".to_owned())?,
        );
        Ok(ConfinedWorkerChild {
            child,
            stdin,
            stdout,
            _scratch_home: home,
        })
    }
}
