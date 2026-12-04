//! Read-only forensic file hashing and canonical path boundary enforcement
//! (FR-4.1, FR-4.2, FR-12.6).

use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult, ErrorCode};

const HASH_CHUNK_SIZE: usize = 64 * 1024;

/// Computes the lowercase 64-character hex SHA-256 hash and exact byte length
/// of a file using strictly read-only file access (`read(true).write(false)`),
/// streaming 64 KiB chunks so large evidence files stay constant-memory and
/// original evidence bytes/timestamps are never modified (FR-4.1).
pub fn compute_file_sha256_readonly(path: &Path) -> AppResult<(String, u64)> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(false)
        .open(path)
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => AppError::new(
                ErrorCode::NotFound,
                format!("Evidence file not found: {}", display_clean_path(path)),
            ),
            std::io::ErrorKind::PermissionDenied => AppError::new(
                ErrorCode::EvidenceReadOnlyViolation,
                format!(
                    "Permission denied while reading file: {}",
                    display_clean_path(path)
                ),
            ),
            _ => AppError::new(
                ErrorCode::InternalError,
                format!("Failed to open file read-only: {err}"),
            ),
        })?;

    let mut hasher = Sha256::new();
    let mut buffer = [0u8; HASH_CHUNK_SIZE];
    let mut total_bytes: u64 = 0;

    loop {
        let bytes_read = file.read(&mut buffer).map_err(|err| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed to read bytes while hashing file: {err}"),
            )
        })?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
        total_bytes += bytes_read as u64;
    }

    Ok((hex::encode(hasher.finalize()), total_bytes))
}

/// Computes the lowercase 64-character hex SHA-256 digest of an in-memory byte slice.
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Verifies a file's read-only SHA-256 digest against an expected 64-char hex digest.
pub fn verify_file_sha256_readonly(path: &Path, expected_sha256: &str) -> AppResult<bool> {
    let (actual, _) = compute_file_sha256_readonly(path)?;
    Ok(actual.eq_ignore_ascii_case(expected_sha256.trim()))
}

/// Strips Windows extended-length verbatim path prefixes (`\\?\`) for clean storage/display.
pub fn display_clean_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{stripped}");
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    raw.into_owned()
}

/// Lexically normalizes a path by collapsing `.` and resolving `..` components
/// without touching the filesystem.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolves a path canonically when it exists, or canonicalizes the deepest
/// existing ancestor and joins remaining normalized components.
fn canonicalize_best_effort(path: &Path) -> AppResult<PathBuf> {
    if path.exists() {
        return std::fs::canonicalize(path).map_err(|err| {
            AppError::new(
                ErrorCode::EvidenceFolderInvalid,
                format!(
                    "Unable to resolve path '{}': {err}",
                    display_clean_path(path)
                ),
            )
        });
    }

    let abs = if path.is_absolute() {
        normalize_lexical(path)
    } else {
        let cwd = std::env::current_dir()?;
        normalize_lexical(&cwd.join(path))
    };

    let mut existing = abs.as_path();
    let mut suffix_parts: Vec<std::ffi::OsString> = Vec::new();

    while !existing.exists() {
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                suffix_parts.push(name.to_os_string());
                existing = parent;
            }
            _ => break,
        }
    }

    let mut base = if existing.exists() {
        std::fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf())
    } else {
        existing.to_path_buf()
    };

    for part in suffix_parts.into_iter().rev() {
        base.push(part);
    }
    Ok(normalize_lexical(&base))
}

/// Cross-platform prefix check between two already-canonicalized/normalized paths.
/// Case-insensitive on Windows to handle drive-letter or NTFS casing differences.
fn normalized_starts_with(candidate: &Path, root: &Path) -> bool {
    let cand_str = display_clean_path(candidate);
    let root_str = display_clean_path(root);

    #[cfg(windows)]
    {
        let c = cand_str
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        let r = root_str
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if c == r {
            return true;
        }
        c.starts_with(&format!("{r}\\"))
    }

    #[cfg(not(windows))]
    {
        let c = cand_str.trim_end_matches('/');
        let r = root_str.trim_end_matches('/');
        if c == r {
            return true;
        }
        if r.is_empty() {
            return c.starts_with('/');
        }
        c.starts_with(&format!("{r}/"))
    }
}

/// Ensures `path` resolves inside `root_folder`, preventing directory traversal (`..`)
/// and symlink escapes outside the assigned folder boundary.
pub fn ensure_path_within_folder(path: &Path, root_folder: &Path) -> AppResult<PathBuf> {
    if !root_folder.exists() || !root_folder.is_dir() {
        return Err(AppError::new(
            ErrorCode::EvidenceFolderInvalid,
            format!(
                "Root folder does not exist or is not a directory: {}",
                display_clean_path(root_folder)
            ),
        ));
    }

    let canon_root = std::fs::canonicalize(root_folder).map_err(|err| {
        AppError::new(
            ErrorCode::EvidenceFolderInvalid,
            format!(
                "Failed to canonicalize root folder '{}': {err}",
                display_clean_path(root_folder)
            ),
        )
    })?;

    let resolved_candidate = if path.is_absolute() {
        canonicalize_best_effort(path)?
    } else {
        canonicalize_best_effort(&canon_root.join(path))?
    };

    if !normalized_starts_with(&resolved_candidate, &canon_root) {
        return Err(AppError::new(
            ErrorCode::EvidenceReadOnlyViolation,
            format!(
                "Path '{}' escapes allowed folder boundary '{}'.",
                display_clean_path(path),
                display_clean_path(&canon_root)
            ),
        ));
    }

    Ok(resolved_candidate)
}

/// Returns `true` if `path` equals or lies inside `output_dir` (FR-12.6 output folder exclusion).
/// Safe to call even if `output_dir` or `path` does not yet exist on disk.
pub fn is_inside_excluded_output_dir(path: &Path, output_dir: &Path) -> bool {
    let resolved_path = match canonicalize_best_effort(path) {
        Ok(p) => p,
        Err(_) => normalize_lexical(path),
    };
    let resolved_output = match canonicalize_best_effort(output_dir) {
        Ok(p) => p,
        Err(_) => normalize_lexical(output_dir),
    };
    normalized_starts_with(&resolved_path, &resolved_output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn hashes_bytes_and_files_identically_without_modifying_mtime() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("sample.csv");
        let payload = b"calling,called,duration\n9840011111,9840022222,45\n";
        fs::write(&file_path, payload).unwrap();

        let before_meta = fs::metadata(&file_path).unwrap();
        let before_mtime = before_meta.modified().unwrap();

        let (file_hash, file_len) = compute_file_sha256_readonly(&file_path).unwrap();
        let bytes_hash = compute_bytes_sha256(payload);

        let after_meta = fs::metadata(&file_path).unwrap();
        let after_mtime = after_meta.modified().unwrap();

        assert_eq!(file_hash.len(), 64);
        assert_eq!(file_hash, bytes_hash);
        assert_eq!(file_len, payload.len() as u64);
        assert_eq!(before_mtime, after_mtime);
        assert!(verify_file_sha256_readonly(&file_path, &bytes_hash).unwrap());
    }

    #[test]
    fn enforces_folder_boundary_and_output_exclusion() {
        let dir = tempdir().unwrap();
        let evidence_root = dir.path().join("evidence");
        let output_dir = evidence_root.join("_thadayam_output");
        let outside_dir = dir.path().join("outside");
        fs::create_dir_all(&output_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();

        let valid_file = evidence_root.join("cdr.csv");
        let output_file = output_dir.join("report.pdf");
        let outside_file = outside_dir.join("secret.txt");
        fs::write(&valid_file, b"ok").unwrap();
        fs::write(&output_file, b"out").unwrap();
        fs::write(&outside_file, b"nope").unwrap();

        assert!(ensure_path_within_folder(&valid_file, &evidence_root).is_ok());

        let traversal = evidence_root.join("..").join("outside").join("secret.txt");
        let err = ensure_path_within_folder(&traversal, &evidence_root).unwrap_err();
        assert_eq!(err.code, ErrorCode::EvidenceReadOnlyViolation);

        assert!(is_inside_excluded_output_dir(&output_dir, &output_dir));
        assert!(is_inside_excluded_output_dir(&output_file, &output_dir));
        assert!(!is_inside_excluded_output_dir(&valid_file, &output_dir));
        assert!(!is_inside_excluded_output_dir(&evidence_root, &output_dir));
    }
}
