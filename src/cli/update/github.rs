use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;
use ureq::Agent;

use eling::core::error::{ElingError, Result};

use super::{
    env_non_empty, format_release_tag, strip_v_prefix, PlatformTarget, UpdateOptions,
    CHECKSUM_ASSET_NAME, METADATA_TIMEOUT_SECS,
};

const DEFAULT_API_BASE: &str = "https://api.github.com";
const DEFAULT_GITHUB_BASE: &str = "https://github.com";
const STREAM_BUFFER_BYTES: usize = 32 * 1024;

#[derive(Debug, Deserialize)]
struct GithubReleaseResponse {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
pub(super) struct ResolvedRelease {
    pub(super) version: String,
    pub(super) asset_name: String,
    pub(super) download_url: String,
    pub(super) checksum_url: Option<String>,
}

pub(super) fn resolve_release(
    options: &UpdateOptions,
    target: PlatformTarget,
) -> Result<ResolvedRelease> {
    let asset_name = target.cli_asset_name();
    let requested = options
        .requested_version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("latest"));

    if let Some(version_raw) = requested {
        let tag = format_release_tag(version_raw)?;
        let (download_url, checksum_url) = match options.download_base_url.as_deref() {
            Some(base) => {
                let trimmed = base.trim_end_matches('/');
                (
                    format!("{trimmed}/{asset_name}"),
                    Some(format!("{trimmed}/{CHECKSUM_ASSET_NAME}")),
                )
            }
            None => (
                format!(
                    "{DEFAULT_GITHUB_BASE}/{}/releases/download/{tag}/{asset_name}",
                    options.repo
                ),
                Some(format!(
                    "{DEFAULT_GITHUB_BASE}/{}/releases/download/{tag}/{CHECKSUM_ASSET_NAME}",
                    options.repo
                )),
            ),
        };
        return Ok(ResolvedRelease {
            version: strip_v_prefix(&tag),
            asset_name,
            download_url,
            checksum_url,
        });
    }

    let api_base = options
        .api_base_url
        .as_deref()
        .unwrap_or(DEFAULT_API_BASE)
        .trim_end_matches('/');
    let latest_url = format!("{api_base}/repos/{}/releases/latest", options.repo);
    let agent = build_update_agent(METADATA_TIMEOUT_SECS);
    let release = fetch_github_release(&agent, &latest_url, &options.current_version)?;
    let tag = format_release_tag(&release.tag_name)?;

    let (download_url, checksum_url) = match options.download_base_url.as_deref() {
        Some(base) => {
            let trimmed = base.trim_end_matches('/');
            (
                format!("{trimmed}/{asset_name}"),
                Some(format!("{trimmed}/{CHECKSUM_ASSET_NAME}")),
            )
        }
        None => {
            let asset_url = release
                .assets
                .iter()
                .find(|a| a.name == asset_name)
                .map(|a| a.browser_download_url.clone())
                .unwrap_or_else(|| {
                    format!(
                        "{DEFAULT_GITHUB_BASE}/{}/releases/download/{tag}/{asset_name}",
                        options.repo
                    )
                });
            let sums_url = release
                .assets
                .iter()
                .find(|a| a.name == CHECKSUM_ASSET_NAME)
                .map(|a| a.browser_download_url.clone())
                .or_else(|| {
                    if release.assets.is_empty() {
                        Some(format!(
                            "{DEFAULT_GITHUB_BASE}/{}/releases/download/{tag}/{CHECKSUM_ASSET_NAME}",
                            options.repo
                        ))
                    } else {
                        None
                    }
                });
            (asset_url, sums_url)
        }
    };

    Ok(ResolvedRelease {
        version: strip_v_prefix(&tag),
        asset_name,
        download_url,
        checksum_url,
    })
}

pub(super) fn build_update_agent(timeout_secs: u64) -> Agent {
    let config = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .build();
    Agent::new_with_config(config)
}

fn user_agent(current_version: &str) -> String {
    format!("eling/{}", strip_v_prefix(current_version))
}

fn github_auth_token() -> Option<String> {
    env_non_empty("GITHUB_TOKEN").or_else(|| env_non_empty("GH_TOKEN"))
}

fn fetch_github_release(
    agent: &Agent,
    url: &str,
    current_version: &str,
) -> Result<GithubReleaseResponse> {
    let mut req = agent
        .get(url)
        .header("User-Agent", &user_agent(current_version))
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = github_auth_token() {
        req = req.header("Authorization", &format!("Bearer {token}"));
    }
    let mut resp = req.call().map_err(|err| {
        ElingError::Http(format!("failed to query latest release at {url}: {err}"))
    })?;
    resp.body_mut()
        .read_json::<GithubReleaseResponse>()
        .map_err(|err| ElingError::Http(format!("failed to parse GitHub release metadata: {err}")))
}

pub(super) fn download_to_file_with_sha256(
    agent: &Agent,
    url: &str,
    dest_path: &Path,
    current_version: &str,
) -> Result<String> {
    if let Some(local_path) = url.strip_prefix("file://") {
        let mut src = File::open(local_path)?;
        let mut dst = File::create(dest_path)?;
        return copy_with_sha256(&mut src, &mut dst);
    }

    let mut resp = agent
        .get(url)
        .header("User-Agent", &user_agent(current_version))
        .call()
        .map_err(|err| ElingError::Http(format!("failed to download {url}: {err}")))?;

    let mut reader = resp.body_mut().as_reader();
    let mut dst = File::create(dest_path)?;
    copy_with_sha256(&mut reader, &mut dst)
}

fn copy_with_sha256<R: Read, W: Write>(reader: &mut R, writer: &mut W) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; STREAM_BUFFER_BYTES];
    let mut total_bytes: u64 = 0;

    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buf[..read])?;
        hasher.update(&buf[..read]);
        total_bytes += read as u64;
    }
    writer.flush()?;

    if total_bytes == 0 {
        return Err(ElingError::Http(
            "downloaded release archive is empty".to_string(),
        ));
    }

    Ok(hex_lower(&hasher.finalize()))
}

pub(super) fn verify_release_checksum(
    agent: &Agent,
    checksum_url: Option<&str>,
    asset_name: &str,
    actual_sha256: &str,
    current_version: &str,
    quiet_stderr: bool,
) -> Result<String> {
    let Some(url) = checksum_url else {
        if !quiet_stderr {
            eprintln!(
                "eling warning: release does not publish {CHECKSUM_ASSET_NAME}; continuing without checksum verification"
            );
        }
        return Ok("unavailable_legacy_release".to_string());
    };

    let maybe_content = fetch_optional_text(agent, url, current_version)?;
    let Some(content) = maybe_content else {
        if !quiet_stderr {
            eprintln!(
                "eling warning: {CHECKSUM_ASSET_NAME} not found in release (legacy release); continuing without checksum verification"
            );
        }
        return Ok("unavailable_legacy_release".to_string());
    };

    let expected = parse_sha256sums(&content, asset_name).ok_or_else(|| {
        ElingError::Http(format!(
            "{CHECKSUM_ASSET_NAME} was present but did not contain an entry for {asset_name}"
        ))
    })?;

    if !expected.eq_ignore_ascii_case(actual_sha256) {
        return Err(ElingError::Http(format!(
            "SHA-256 checksum mismatch for {asset_name}: expected {expected}, got {actual_sha256}"
        )));
    }

    Ok("verified".to_string())
}

fn fetch_optional_text(agent: &Agent, url: &str, current_version: &str) -> Result<Option<String>> {
    if let Some(local_path) = url.strip_prefix("file://") {
        return match fs::read_to_string(local_path) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(ElingError::Io(err)),
        };
    }

    match agent
        .get(url)
        .header("User-Agent", &user_agent(current_version))
        .call()
    {
        Ok(mut resp) => {
            let text = resp.body_mut().read_to_string().map_err(|err| {
                ElingError::Http(format!("failed to read checksum file {url}: {err}"))
            })?;
            Ok(Some(text))
        }
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(err) => Err(ElingError::Http(format!(
            "failed to fetch checksum file {url}: {err}"
        ))),
    }
}

pub(super) fn parse_sha256sums(content: &str, asset_name: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_ascii_whitespace());
        let hash = parts.next()?.trim();
        let file_part = parts.next()?.trim();
        let normalized_name = file_part
            .trim_start_matches('*')
            .trim_start_matches("./")
            .trim_start_matches(".\\");
        if normalized_name == asset_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub(super) fn hex_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}
