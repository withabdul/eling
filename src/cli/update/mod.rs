mod archive;
mod github;
mod install;
#[cfg(test)]
mod tests;

use serde::Serialize;
use std::cmp::Ordering;
use std::fs;
use std::path::PathBuf;

use eling::core::error::{ElingError, Result};

use archive::extract_binary_from_archive;
use github::{
    build_update_agent, download_to_file_with_sha256, resolve_release, verify_release_checksum,
};
use install::{
    current_platform_target, replace_executable, resolve_target_executable, TempDirGuard,
};

pub(super) const DEFAULT_REPO: &str = "withabdul/eling";
pub(super) const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS.txt";
const METADATA_TIMEOUT_SECS: u64 = 20;
const DOWNLOAD_TIMEOUT_SECS: u64 = 180;

#[derive(Debug, Clone)]
pub struct UpdateOptions {
    pub check_only: bool,
    pub requested_version: Option<String>,
    pub force: bool,
    pub json: bool,
    pub repo: String,
    pub api_base_url: Option<String>,
    pub download_base_url: Option<String>,
    pub current_version: String,
    pub target_exe_override: Option<PathBuf>,
}

impl UpdateOptions {
    pub fn from_cli(
        check_only: bool,
        requested_version: Option<String>,
        force: bool,
        json: bool,
        repo: Option<String>,
    ) -> Self {
        let resolved_repo = repo
            .or_else(|| env_non_empty("ELING_REPO"))
            .unwrap_or_else(|| DEFAULT_REPO.to_string());
        Self {
            check_only,
            requested_version,
            force,
            json,
            repo: resolved_repo,
            api_base_url: env_non_empty("ELING_UPDATE_API_BASE"),
            download_base_url: env_non_empty("ELING_DOWNLOAD_BASE_URL"),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            target_exe_override: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateReport {
    pub status: String,
    pub current_version: String,
    pub target_version: String,
    pub target_triple: String,
    pub asset_name: String,
    pub download_url: String,
    pub executable_path: PathBuf,
    pub checksum_status: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PlatformTarget {
    pub(super) triple: &'static str,
    pub(super) archive_ext: &'static str,
    pub(super) bin_name: &'static str,
}

impl PlatformTarget {
    pub(super) fn cli_asset_name(self) -> String {
        format!("eling-cli-{}.{}", self.triple, self.archive_ext)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn handle_update_command(options: UpdateOptions) -> Result<()> {
    let report = execute_update(&options)?;
    if options.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    print_human_report(&report);
    Ok(())
}

pub fn execute_update(options: &UpdateOptions) -> Result<UpdateReport> {
    let target = current_platform_target()?;
    let executable_path = resolve_target_executable(options.target_exe_override.as_deref())?;
    let release = resolve_release(options, target)?;

    let current_clean = strip_v_prefix(&options.current_version);
    let target_clean = strip_v_prefix(&release.version);
    let explicit_version = options
        .requested_version
        .as_deref()
        .map(str::trim)
        .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("latest"));

    let version_cmp = compare_versions(&current_clean, &target_clean);

    if version_cmp == Ordering::Equal && !options.force {
        return Ok(UpdateReport {
            status: "up_to_date".to_string(),
            current_version: current_clean,
            target_version: target_clean,
            target_triple: target.triple.to_string(),
            asset_name: release.asset_name,
            download_url: release.download_url,
            executable_path,
            checksum_status: None,
            sha256: None,
        });
    }

    if version_cmp == Ordering::Greater && !explicit_version && !options.force {
        return Ok(UpdateReport {
            status: "ahead".to_string(),
            current_version: current_clean,
            target_version: target_clean,
            target_triple: target.triple.to_string(),
            asset_name: release.asset_name,
            download_url: release.download_url,
            executable_path,
            checksum_status: None,
            sha256: None,
        });
    }

    if options.check_only {
        return Ok(UpdateReport {
            status: "update_available".to_string(),
            current_version: current_clean,
            target_version: target_clean,
            target_triple: target.triple.to_string(),
            asset_name: release.asset_name,
            download_url: release.download_url,
            executable_path,
            checksum_status: None,
            sha256: None,
        });
    }

    let temp_dir = TempDirGuard::create(executable_path.parent())?;
    let archive_path = temp_dir.path().join(&release.asset_name);
    let stage_dir = temp_dir.path().join("extract");
    fs::create_dir_all(&stage_dir)?;

    let download_agent = build_update_agent(DOWNLOAD_TIMEOUT_SECS);
    let actual_sha256 = download_to_file_with_sha256(
        &download_agent,
        &release.download_url,
        &archive_path,
        &options.current_version,
    )?;

    let metadata_agent = build_update_agent(METADATA_TIMEOUT_SECS);
    let checksum_status = verify_release_checksum(
        &metadata_agent,
        release.checksum_url.as_deref(),
        &release.asset_name,
        &actual_sha256,
        &options.current_version,
        options.json,
    )?;

    let staged_binary = extract_binary_from_archive(&archive_path, &stage_dir, target)?;
    replace_executable(&staged_binary, &executable_path)?;

    Ok(UpdateReport {
        status: "updated".to_string(),
        current_version: current_clean,
        target_version: target_clean,
        target_triple: target.triple.to_string(),
        asset_name: release.asset_name,
        download_url: release.download_url,
        executable_path,
        checksum_status: Some(checksum_status),
        sha256: Some(actual_sha256),
    })
}

fn print_human_report(report: &UpdateReport) {
    match report.status.as_str() {
        "up_to_date" => {
            println!(
                "eling {} is already up to date ({})",
                report.current_version,
                report.executable_path.display()
            );
        }
        "ahead" => {
            println!(
                "eling {} is newer than latest release {} (use --force or --version to downgrade)",
                report.current_version, report.target_version
            );
        }
        "update_available" => {
            println!(
                "Update available: {} -> {} ({})",
                report.current_version, report.target_version, report.asset_name
            );
            println!("Run `eling update` to install.");
        }
        "updated" => {
            let checksum_note = match report.checksum_status.as_deref() {
                Some("verified") => "SHA-256 verified",
                Some("unavailable_legacy_release") => "no SHA256SUMS.txt in release",
                _ => "unverified",
            };
            println!(
                "Updated eling {} -> {} ({}, {})",
                report.current_version,
                report.target_version,
                report.executable_path.display(),
                checksum_note
            );
        }
        other => {
            println!(
                "eling update status: {other} ({} -> {})",
                report.current_version, report.target_version
            );
        }
    }
}

pub(super) fn format_release_tag(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ElingError::InvalidInput(
            "release version must not be empty".to_string(),
        ));
    }
    let stripped = strip_v_prefix(trimmed);
    if stripped.is_empty()
        || !stripped
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return Err(ElingError::InvalidInput(format!(
            "invalid release version '{raw}'"
        )));
    }
    Ok(format!("v{stripped}"))
}

pub(super) fn strip_v_prefix(raw: &str) -> String {
    raw.trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or(raw.trim())
        .to_string()
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let clean = strip_v_prefix(raw);
    let without_build = clean.split('+').next()?;
    let mut split_pre = without_build.splitn(2, '-');
    let core = split_pre.next()?;
    let prerelease = split_pre
        .next()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let mut nums = core.split('.');
    let major = nums.next()?.parse::<u64>().ok()?;
    let minor = nums.next()?.parse::<u64>().ok()?;
    let patch = nums.next()?.parse::<u64>().ok()?;
    if nums.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

pub(super) fn compare_versions(current: &str, target: &str) -> Ordering {
    match (parse_semver(current), parse_semver(target)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => current.cmp(target),
    }
}

pub(super) fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}
