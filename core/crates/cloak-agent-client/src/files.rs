//! Session-scoped project folder grants and safe read-only file access (`read_file`).

use std::fs;
use std::path::{Component, Path, PathBuf};

use agent_protocol::{DEFAULT_MAX_CUMULATIVE_READ_BYTES, DEFAULT_MAX_FILE_BYTES};
use cloak_core::private_inbox::is_refused_secret_file;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::AgentClientError;

const PROTECTED_DIRS: &[&str] = &[
    ".git", ".ssh", ".gnupg", ".aws", ".kube", ".cloak", ".config",
];

const PROTECTED_FILENAMES: &[&str] = &[
    ".npmrc",
    ".pypirc",
    ".netrc",
    ".git-credentials",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    "wallet.seal",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Lf,
    Crlf,
}

/// Host-owned read grant for one chosen project directory.
#[derive(Debug, Clone)]
pub struct ProjectGrant {
    pub root: PathBuf,
    pub display_name: String,
    pub root_fingerprint: String,
    pub generation: u64,
    pub revoked: bool,
}

impl ProjectGrant {
    pub fn open(dir: &Path, generation: u64) -> Result<Self, AgentClientError> {
        let meta = fs::symlink_metadata(dir)
            .map_err(|e| AgentClientError::InvalidProject(format!("Cannot inspect folder: {e}")))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(AgentClientError::InvalidProject(
                "Project path must be an existing directory, not a symlink.".into(),
            ));
        }
        let canonical = fs::canonicalize(dir)
            .map_err(|e| AgentClientError::InvalidProject(format!("Cannot resolve folder: {e}")))?;
        let display_name = canonical
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Project")
            .to_owned();
        let fp = hex::encode(Sha256::digest(canonical.to_string_lossy().as_bytes()));
        Ok(Self {
            root: canonical,
            display_name,
            root_fingerprint: fp[..16].to_owned(),
            generation,
            revoked: false,
        })
    }

    pub fn ensure_valid(&self, expected_generation: u64) -> Result<(), AgentClientError> {
        if self.revoked || self.generation != expected_generation {
            return Err(AgentClientError::GrantRevoked);
        }
        Ok(())
    }
}

/// Tunable read bounds enforced on every `read_file` call.
#[derive(Debug, Clone, Copy)]
pub struct FileReadLimits {
    pub max_file_bytes: usize,
    pub max_cumulative_turn_bytes: usize,
}

impl Default for FileReadLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_cumulative_turn_bytes: DEFAULT_MAX_CUMULATIVE_READ_BYTES,
        }
    }
}

/// Verified host record issued for a `read_file` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFileRecord {
    pub file_ref: String,
    pub relative_path: String,
    pub base_sha256: String,
    pub byte_len: usize,
    pub line_ending: LineEnding,
    pub content: String,
}

/// Validates and resolves `rel_path` strictly inside `grant.root` without traversing symlinks.
pub fn resolve_project_relative_path(
    grant: &ProjectGrant,
    rel_path: &str,
) -> Result<(String, PathBuf), AgentClientError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
        || trimmed.starts_with('~')
    {
        return Err(AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Path must be a relative UTF-8 path inside the chosen folder.".into(),
        });
    }
    let path = Path::new(trimmed);
    let mut normalized_parts = Vec::new();
    let mut cursor = grant.root.clone();

    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let seg_str = seg
                    .to_str()
                    .ok_or_else(|| AgentClientError::FileAccessDenied {
                        path: rel_path.to_owned(),
                        reason: "Path contains non-UTF-8 characters.".into(),
                    })?;
                let lower = seg_str.to_ascii_lowercase();
                if PROTECTED_DIRS.contains(&lower.as_str()) {
                    return Err(AgentClientError::FileAccessDenied {
                        path: rel_path.to_owned(),
                        reason: format!("Protected directory '{seg_str}' cannot be accessed."),
                    });
                }
                cursor.push(seg);
                let meta = fs::symlink_metadata(&cursor).map_err(|_| {
                    AgentClientError::FileAccessDenied {
                        path: rel_path.to_owned(),
                        reason: "File does not exist inside the chosen folder.".into(),
                    }
                })?;
                if meta.file_type().is_symlink() {
                    return Err(AgentClientError::FileAccessDenied {
                        path: rel_path.to_owned(),
                        reason: "Symbolic links and reparse points are not allowed.".into(),
                    });
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                    if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                        return Err(AgentClientError::FileAccessDenied {
                            path: rel_path.to_owned(),
                            reason: "Reparse points are not allowed.".into(),
                        });
                    }
                }
                normalized_parts.push(seg_str.to_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AgentClientError::FileAccessDenied {
                    path: rel_path.to_owned(),
                    reason: "Path cannot traverse outside the chosen folder.".into(),
                });
            }
        }
    }

    if normalized_parts.is_empty() {
        return Err(AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Path must name a file inside the chosen folder.".into(),
        });
    }

    let final_meta =
        fs::symlink_metadata(&cursor).map_err(|_| AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "File does not exist.".into(),
        })?;
    if !final_meta.file_type().is_file() {
        return Err(AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Only regular text files can be read.".into(),
        });
    }

    let canonical_target =
        fs::canonicalize(&cursor).map_err(|_| AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Could not canonicalize target path.".into(),
        })?;
    if !canonical_target.starts_with(&grant.root) {
        return Err(AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Resolved path falls outside the approved folder.".into(),
        });
    }

    let file_name = canonical_target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if is_refused_secret_file(&canonical_target)
        || PROTECTED_FILENAMES.contains(&file_name.as_str())
    {
        return Err(AgentClientError::FileAccessDenied {
            path: rel_path.to_owned(),
            reason: "Protected secret or credential files cannot be read.".into(),
        });
    }

    Ok((normalized_parts.join("/"), canonical_target))
}

pub fn detect_line_ending(bytes: &[u8]) -> LineEnding {
    if bytes.windows(2).any(|w| w == b"\r\n") {
        LineEnding::Crlf
    } else {
        LineEnding::Lf
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Opens `path` without following symlinks on Unix (`O_NOFOLLOW`), verifies it is a regular
/// file via descriptor metadata, and reads at most `max_bytes` bytes via `Read::take` to prevent
/// symlink-swap TOCTOU races and unbounded memory spikes.
pub(crate) fn read_regular_file_bounded(
    path: &Path,
    display_path: &str,
    max_bytes: usize,
) -> Result<(fs::Metadata, Vec<u8>), AgentClientError> {
    use std::io::Read;

    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return AgentClientError::FileAccessDenied {
                path: display_path.to_owned(),
                reason: "Symlinks and reparse points are not allowed.".into(),
            };
        }
        AgentClientError::Io(e.to_string())
    })?;
    let meta = file
        .metadata()
        .map_err(|e| AgentClientError::Io(e.to_string()))?;
    if !meta.file_type().is_file() {
        return Err(AgentClientError::FileAccessDenied {
            path: display_path.to_owned(),
            reason: "Target is no longer a regular file.".into(),
        });
    }
    let file_len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    if file_len > max_bytes {
        return Err(AgentClientError::LimitExceeded(format!(
            "'{display_path}' is {file_len} bytes, exceeding the {max_bytes} byte per-file limit."
        )));
    }
    let limit = (max_bytes as u64).saturating_add(1);
    let mut bytes = Vec::with_capacity(file_len.min(max_bytes));
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|e| AgentClientError::Io(e.to_string()))?;
    if bytes.len() > max_bytes {
        return Err(AgentClientError::LimitExceeded(format!(
            "'{display_path}' grew past the {max_bytes} byte per-file limit."
        )));
    }
    Ok((meta, bytes))
}

/// Reads one bounded UTF-8 text file, rechecking grant validity before and after the read.
pub fn read_project_file<F>(
    grant: &ProjectGrant,
    expected_generation: u64,
    rel_path: &str,
    cumulative_bytes_so_far: usize,
    limits: FileReadLimits,
    recheck_policy: F,
) -> Result<ReadFileRecord, AgentClientError>
where
    F: Fn() -> Result<(), AgentClientError>,
{
    grant.ensure_valid(expected_generation)?;
    recheck_policy()?;

    let (normalized_rel, target) = resolve_project_relative_path(grant, rel_path)?;
    let (_meta, bytes) =
        read_regular_file_bounded(&target, &normalized_rel, limits.max_file_bytes)?;
    if cumulative_bytes_so_far.saturating_add(bytes.len()) > limits.max_cumulative_turn_bytes {
        return Err(AgentClientError::LimitExceeded(format!(
            "Reading '{normalized_rel}' exceeds the {} byte per-turn read limit.",
            limits.max_cumulative_turn_bytes
        )));
    }
    if bytes.contains(&0) {
        return Err(AgentClientError::FileAccessDenied {
            path: normalized_rel,
            reason: "Binary files are not supported.".into(),
        });
    }
    let content =
        String::from_utf8(bytes.clone()).map_err(|_| AgentClientError::FileAccessDenied {
            path: normalized_rel.clone(),
            reason: "File is not valid UTF-8 text.".into(),
        })?;

    // Recheck grant and live policy BEFORE returning file bytes to the worker.
    grant.ensure_valid(expected_generation)?;
    recheck_policy()?;

    Ok(ReadFileRecord {
        file_ref: format!("fref_{}", Uuid::new_v4().simple()),
        relative_path: normalized_rel,
        base_sha256: sha256_hex(&bytes),
        byte_len: bytes.len(),
        line_ending: detect_line_ending(&bytes),
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tempfile::tempdir;

    #[test]
    fn enforces_project_bounds_symlinks_secrets_binary_and_size_limits() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        fs::write(
            dir.path().join("README.md"),
            "Run the tests with npm test.\n",
        )
        .unwrap();
        fs::write(dir.path().join(".env"), "SECRET=123\n").unwrap();
        fs::write(dir.path().join("bin.dat"), b"\x00\x01\x02binary").unwrap();
        fs::write(dir.path().join("big.txt"), vec![b'a'; 300_000]).unwrap();
        fs::write(outside.path().join("escape.txt"), "nope\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside.path().join("escape.txt"),
            dir.path().join("link.txt"),
        )
        .unwrap();

        let grant = ProjectGrant::open(dir.path(), 1).unwrap();
        let ok = read_project_file(&grant, 1, "README.md", 0, FileReadLimits::default(), || {
            Ok(())
        })
        .unwrap();
        assert_eq!(ok.relative_path, "README.md");
        assert_eq!(ok.content, "Run the tests with npm test.\n");
        assert_eq!(ok.line_ending, LineEnding::Lf);

        assert!(matches!(
            read_project_file(
                &grant,
                1,
                "../escape.txt",
                0,
                FileReadLimits::default(),
                || Ok(())
            ),
            Err(AgentClientError::FileAccessDenied { .. })
        ));
        assert!(matches!(
            read_project_file(&grant, 1, ".env", 0, FileReadLimits::default(), || Ok(())),
            Err(AgentClientError::FileAccessDenied { .. })
        ));
        assert!(matches!(
            read_project_file(
                &grant,
                1,
                "bin.dat",
                0,
                FileReadLimits::default(),
                || Ok(())
            ),
            Err(AgentClientError::FileAccessDenied { .. })
        ));
        assert!(matches!(
            read_project_file(
                &grant,
                1,
                "big.txt",
                0,
                FileReadLimits::default(),
                || Ok(())
            ),
            Err(AgentClientError::LimitExceeded(_))
        ));
        #[cfg(unix)]
        assert!(matches!(
            read_project_file(&grant, 1, "link.txt", 0, FileReadLimits::default(), || Ok(
                ()
            )),
            Err(AgentClientError::FileAccessDenied { .. })
        ));

        // Revocation mid-read prevents returning bytes.
        let allowed = AtomicBool::new(true);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let revoked_res =
            read_project_file(&grant, 1, "README.md", 0, FileReadLimits::default(), || {
                let n = calls.fetch_add(1, Ordering::AcqRel);
                if n >= 1 {
                    allowed.store(false, Ordering::Release);
                }
                if allowed.load(Ordering::Acquire) {
                    Ok(())
                } else {
                    Err(AgentClientError::GrantRevoked)
                }
            });
        assert!(matches!(revoked_res, Err(AgentClientError::GrantRevoked)));
    }
}
