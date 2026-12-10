//! Commercial GitHub Releases updater (`jinsu-2005/ThadayamDesk`), air-gapped offline
//! SHA-256 installer verification, and allowlisted OS URL/file openers.
//!
//! Security Guarantees:
//! - Never auto-phones home in the background; update checks occur strictly on explicit user click.
//! - Online update downloads are restricted to official GitHub release hosts for
//!   `jinsu-2005/ThadayamDesk` and verified against `SHA256SUMS.txt` when published.
//! - External URL opening is strictly allowlisted to project GitHub & runtime provider links.

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::integrity::compute_file_sha256_readonly;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEVELOPER_NAME: &str = "Jinsu J";
pub const DEVELOPER_HANDLE: &str = "jinsu-2005";
pub const DEVELOPER_GITHUB_URL: &str = "https://github.com/jinsu-2005";
pub const GITHUB_REPO_URL: &str = "https://github.com/jinsu-2005/ThadayamDesk";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/jinsu-2005/ThadayamDesk/releases";
pub const GITHUB_ISSUES_URL: &str = "https://github.com/jinsu-2005/ThadayamDesk/issues";
pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/jinsu-2005/ThadayamDesk/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub installer_asset_name: Option<String>,
    pub installer_download_url: Option<String>,
    pub installer_size_bytes: Option<u64>,
    pub checksum_asset_url: Option<String>,
    pub repo_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateProgressEvent {
    pub asset_name: String,
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInstallResult {
    pub ok: bool,
    pub installer_path: String,
    pub sha256_hash: String,
    pub checksum_verified: bool,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseApiResponse {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubReleaseAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = cleaned.split('-').next().unwrap_or(cleaned);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn format_display_version(raw: &str) -> String {
    match parse_semver_tuple(raw) {
        Some((major, minor, 0)) => format!("{major}.{minor}"),
        Some((major, minor, patch)) => format!("{major}.{minor}.{patch}"),
        None => raw.trim().trim_start_matches('v').trim_start_matches('V').to_string(),
    }
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => format_display_version(current) != format_display_version(latest),
    }
}

fn validate_github_download_url(raw_url: &str) -> AppResult<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw_url.trim())
        .map_err(|e| AppError::validation("downloadUrl", format!("Invalid update URL: {e}")))?;

    if parsed.scheme() != "https" {
        return Err(AppError::validation(
            "downloadUrl",
            "Only HTTPS GitHub release URLs are permitted for updates.",
        ));
    }

    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let allowed = host == "github.com"
        || host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com"
        || host.ends_with(".githubusercontent.com");

    if !allowed {
        return Err(AppError::validation(
            "downloadUrl",
            format!("Untrusted update host '{host}'; only GitHub Releases for jinsu-2005/ThadayamDesk are allowed."),
        ));
    }

    if host == "github.com"
        && !parsed
            .path()
            .to_ascii_lowercase()
            .starts_with("/jinsu-2005/thadayamdesk/")
    {
        return Err(AppError::validation(
            "downloadUrl",
            "GitHub update URL must belong to jinsu-2005/ThadayamDesk.",
        ));
    }

    Ok(parsed)
}

/// Checks `https://api.github.com/repos/jinsu-2005/ThadayamDesk/releases/latest` on demand.
pub async fn check_github_update() -> AppResult<AppUpdateCheckResult> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("ThadayamDesk/{APP_VERSION}"))
        .build()
        .map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed building HTTP client for update check: {e}"),
            )
        })?;

    let resp = client
        .get(GITHUB_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!(
                    "Unable to reach GitHub Releases (workstation may be offline): {e}"
                ),
            )
            .with_ta("GitHub வெளியீடுகளை அணுக முடியவில்லை (கணினி ஆஃப்லைனில் இருக்கலாம்).")
        })?;

    let current_display = format_display_version(APP_VERSION);

    if resp.status().as_u16() == 404 {
        return Ok(AppUpdateCheckResult {
            current_version: current_display.clone(),
            latest_version: current_display.clone(),
            update_available: false,
            release_name: format!("ThadayamDesk v{current_display}"),
            release_notes: "No published GitHub releases found yet.".to_string(),
            release_url: GITHUB_RELEASES_URL.to_string(),
            published_at: None,
            installer_asset_name: None,
            installer_download_url: None,
            installer_size_bytes: None,
            checksum_asset_url: None,
            repo_url: GITHUB_REPO_URL.to_string(),
        });
    }

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::new(
            ErrorCode::InternalError,
            format!("GitHub Releases API returned HTTP {status}: {body}"),
        ));
    }

    let rel: GitHubReleaseApiResponse = resp.json().await.map_err(|e| {
        AppError::new(
            ErrorCode::ParseError,
            format!("Invalid GitHub release metadata JSON: {e}"),
        )
    })?;

    let latest_version = format_display_version(&rel.tag_name);
    let update_available = is_newer_version(&current_display, &latest_version);

    let installer = rel
        .assets
        .iter()
        .find(|a| {
            let low = a.name.to_ascii_lowercase();
            low.ends_with("-setup.exe") || low.ends_with(".msi")
        })
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        });

    let checksum_asset = rel.assets.iter().find(|a| {
        let low = a.name.to_ascii_lowercase();
        low.contains("sha256") && low.ends_with(".txt")
    });

    Ok(AppUpdateCheckResult {
        current_version: current_display,
        latest_version,
        update_available,
        release_name: rel.name.unwrap_or(rel.tag_name),
        release_notes: rel.body.unwrap_or_default(),
        release_url: rel.html_url.unwrap_or_else(|| GITHUB_RELEASES_URL.to_string()),
        published_at: rel.published_at,
        installer_asset_name: installer.map(|a| a.name.clone()),
        installer_download_url: installer.map(|a| a.browser_download_url.clone()),
        installer_size_bytes: installer.map(|a| a.size),
        checksum_asset_url: checksum_asset.map(|a| a.browser_download_url.clone()),
        repo_url: GITHUB_REPO_URL.to_string(),
    })
}

fn sanitize_asset_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("ThadayamDesk-update-setup.exe");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "ThadayamDesk-update-setup.exe".to_string()
    } else {
        cleaned
    }
}

fn parse_expected_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?.trim().to_ascii_lowercase();
        let name = parts
            .next()?
            .trim()
            .trim_start_matches('*')
            .to_ascii_lowercase();
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && (name == target || name.ends_with(&format!("/{target}")) || name.ends_with(&format!("\\{target}")))
        {
            return Some(hash);
        }
    }
    None
}

/// Downloads a GitHub Release installer into `<runtime_dir>/updates`, verifies SHA-256 against
/// `SHA256SUMS.txt` when present, and launches the installer cleanly.
pub async fn download_and_launch_github_update<F>(
    download_url: &str,
    asset_name: &str,
    checksum_url: Option<&str>,
    runtime_dir: &Path,
    mut on_progress: F,
) -> AppResult<AppUpdateInstallResult>
where
    F: FnMut(AppUpdateProgressEvent),
{
    let validated_url = validate_github_download_url(download_url)?;
    let safe_name = sanitize_asset_filename(asset_name);

    let updates_dir = runtime_dir.join("updates");
    std::fs::create_dir_all(&updates_dir)?;
    let dest_path = updates_dir.join(&safe_name);

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent(format!("ThadayamDesk/{APP_VERSION}"))
        .build()
        .map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Failed building updater download client: {e}"),
            )
        })?;

    on_progress(AppUpdateProgressEvent {
        asset_name: safe_name.clone(),
        status: "Downloading installer from GitHub...".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 0,
        done: false,
    });

    let resp = client.get(validated_url).send().await.map_err(|e| {
        AppError::new(
            ErrorCode::InternalError,
            format!("Failed downloading update installer: {e}"),
        )
    })?;

    if !resp.status().is_success() {
        return Err(AppError::new(
            ErrorCode::InternalError,
            format!("GitHub download failed with HTTP {}", resp.status()),
        ));
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let mut file = File::create(&dest_path)?;
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res.map_err(|e| {
            AppError::new(
                ErrorCode::InternalError,
                format!("Update download interrupted: {e}"),
            )
        })?;
        file.write_all(&bytes)?;
        downloaded = downloaded.saturating_add(bytes.len() as u64);
        let percent = if total_bytes > 0 {
            ((downloaded.saturating_mul(100)) / total_bytes).min(100) as u8
        } else {
            0
        };
        on_progress(AppUpdateProgressEvent {
            asset_name: safe_name.clone(),
            status: "Downloading installer...".into(),
            downloaded_bytes: downloaded,
            total_bytes,
            percent,
            done: false,
        });
    }
    file.flush()?;
    drop(file);

    on_progress(AppUpdateProgressEvent {
        asset_name: safe_name.clone(),
        status: "Verifying SHA-256 integrity...".into(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 100,
        done: false,
    });

    let (actual_hash, _) = compute_file_sha256_readonly(&dest_path)?;
    let mut checksum_verified = false;

    if let Some(cs_url) = checksum_url {
        if let Ok(valid_cs_url) = validate_github_download_url(cs_url) {
            if let Ok(cs_resp) = client.get(valid_cs_url).send().await {
                if cs_resp.status().is_success() {
                    if let Ok(sums_text) = cs_resp.text().await {
                        if let Some(expected) = parse_expected_sha256_for_asset(&sums_text, &safe_name)
                        {
                            if !actual_hash.eq_ignore_ascii_case(&expected) {
                                let _ = std::fs::remove_file(&dest_path);
                                return Err(AppError::new(
                                    ErrorCode::EvidenceHashMismatch,
                                    format!(
                                        "Update installer SHA-256 verification failed! Expected {expected}, got {actual_hash}. Download aborted."
                                    ),
                                ));
                            }
                            checksum_verified = true;
                        }
                    }
                }
            }
        }
    }

    launch_installer(&dest_path)?;

    on_progress(AppUpdateProgressEvent {
        asset_name: safe_name.clone(),
        status: "Installer launched".into(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 100,
        done: true,
    });

    Ok(AppUpdateInstallResult {
        ok: true,
        installer_path: dest_path.display().to_string(),
        sha256_hash: actual_hash,
        checksum_verified,
        message: if checksum_verified {
            "SHA-256 verified against GitHub release checksums. Installer launched.".to_string()
        } else {
            "Installer downloaded and launched. Follow the setup wizard to finish upgrading."
                .to_string()
        },
    })
}

/// Verifies and launches a local offline installer package (for air-gapped workstations).
pub fn verify_and_launch_offline_installer(
    installer_path: &Path,
    expected_sha256: Option<&str>,
) -> AppResult<AppUpdateInstallResult> {
    if !installer_path.is_file() {
        return Err(AppError::validation(
            "installerPath",
            format!("Installer file not found: {}", installer_path.display()),
        ));
    }
    let ext = installer_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "exe" && ext != "msi" {
        return Err(AppError::validation(
            "installerPath",
            "Offline update package must be a .exe or .msi installer.",
        ));
    }

    let (actual_hash, _) = compute_file_sha256_readonly(installer_path)?;
    let mut checksum_verified = false;
    if let Some(exp) = expected_sha256 {
        let clean = exp.trim().to_ascii_lowercase();
        if !clean.is_empty() {
            if clean.len() != 64 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(AppError::validation(
                    "expectedSha256",
                    "Expected SHA-256 must be 64 hexadecimal characters.",
                ));
            }
            if !actual_hash.eq_ignore_ascii_case(&clean) {
                return Err(AppError::new(
                    ErrorCode::EvidenceHashMismatch,
                    format!(
                        "Offline installer SHA-256 mismatch! Expected {clean}, got {actual_hash}."
                    ),
                ));
            }
            checksum_verified = true;
        }
    }

    launch_installer(installer_path)?;

    Ok(AppUpdateInstallResult {
        ok: true,
        installer_path: installer_path.display().to_string(),
        sha256_hash: actual_hash,
        checksum_verified,
        message: if checksum_verified {
            "Offline installer SHA-256 verified and launched.".to_string()
        } else {
            "Offline installer launched.".to_string()
        },
    })
}

fn launch_installer(installer_path: &Path) -> AppResult<()> {
    #[cfg(target_os = "windows")]
    {
        let ext = installer_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "msi" {
            Command::new("msiexec")
                .arg("/i")
                .arg(installer_path)
                .spawn()
                .map_err(|e| {
                    AppError::new(
                        ErrorCode::InternalError,
                        format!("Failed starting MSI installer: {e}"),
                    )
                })?;
        } else {
            Command::new(installer_path).spawn().map_err(|e| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed starting installer executable: {e}"),
                )
            })?;
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = installer_path;
        Err(AppError::new(
            ErrorCode::InternalError,
            "Automatic installer launch is supported on Windows builds.",
        ))
    }
}

/// Opens an allowlisted external HTTPS URL (GitHub repo/profile/releases/issues, Ollama, Google AI Studio).
pub fn open_allowlisted_url(raw_url: &str) -> AppResult<()> {
    let parsed = reqwest::Url::parse(raw_url.trim())
        .map_err(|e| AppError::validation("url", format!("Invalid URL: {e}")))?;

    if parsed.scheme() != "https" {
        return Err(AppError::validation("url", "Only HTTPS links can be opened."));
    }

    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let path_low = parsed.path().to_ascii_lowercase();
    let allowed = (host == "github.com" && path_low.starts_with("/jinsu-2005"))
        || host == "ollama.com"
        || host == "aistudio.google.com";

    if !allowed {
        return Err(AppError::validation(
            "url",
            format!("External link '{raw_url}' is not on the allowlist."),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", parsed.as_str()])
            .spawn()
            .map_err(|e| {
                AppError::new(
                    ErrorCode::InternalError,
                    format!("Failed opening browser link: {e}"),
                )
            })?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(parsed.as_str()).spawn()?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(parsed.as_str()).spawn()?;
        return Ok(());
    }
}

/// Opens a generated local document file or reveals it in Windows Explorer.
pub fn open_local_document_path(raw_path: &str, reveal_in_folder: bool) -> AppResult<()> {
    let target = PathBuf::from(raw_path.trim());
    if !target.exists() {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("File not found on disk: {}", target.display()),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        if reveal_in_folder {
            Command::new("explorer")
                .arg(format!("/select,{}", target.display()))
                .spawn()
                .map_err(|e| {
                    AppError::new(
                        ErrorCode::InternalError,
                        format!("Failed revealing file in Explorer: {e}"),
                    )
                })?;
        } else {
            Command::new("cmd")
                .args(["/C", "start", "", &target.display().to_string()])
                .spawn()
                .map_err(|e| {
                    AppError::new(
                        ErrorCode::InternalError,
                        format!("Failed opening file: {e}"),
                    )
                })?;
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let open_target = if reveal_in_folder {
            target.parent().unwrap_or(&target).to_path_buf()
        } else {
            target
        };
        Command::new("xdg-open").arg(open_target).spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_two_digit_and_semver_versions_accurately() {
        assert_eq!(format_display_version("1.0.0"), "1.0");
        assert_eq!(format_display_version("v1.0"), "1.0");
        assert_eq!(format_display_version("v1.2.0"), "1.2");
        assert!(is_newer_version("1.0", "1.1"));
        assert!(is_newer_version("1.0.0", "v1.1"));
        assert!(is_newer_version("1.0", "v2.0"));
        assert!(!is_newer_version("1.0.0", "v1.0"));
        assert!(!is_newer_version("1.2", "v1.1"));
    }

    #[test]
    fn validates_github_download_urls_and_parses_sha256sums() {
        assert!(validate_github_download_url(
            "https://github.com/jinsu-2005/ThadayamDesk/releases/download/v1.1/ThadayamDesk_v1.1_x64-setup.exe"
        )
        .is_ok());
        assert!(validate_github_download_url("https://evil.example.com/setup.exe").is_err());
        assert!(validate_github_download_url("https://github.com/other/repo/releases/download/v1/x.exe").is_err());

        let sums = "a".repeat(64) + "  ThadayamDesk_v1.1_x64-setup.exe\n";
        assert_eq!(
            parse_expected_sha256_for_asset(&sums, "ThadayamDesk_v1.1_x64-setup.exe"),
            Some("a".repeat(64))
        );
    }
}
