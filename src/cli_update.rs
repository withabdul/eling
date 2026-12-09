use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use ureq::Agent;
use uuid::Uuid;

use eling::core::error::{ElingError, Result};

const DEFAULT_REPO: &str = "withabdul/eling";
const DEFAULT_API_BASE: &str = "https://api.github.com";
const DEFAULT_GITHUB_BASE: &str = "https://github.com";
const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS.txt";
const METADATA_TIMEOUT_SECS: u64 = 20;
const DOWNLOAD_TIMEOUT_SECS: u64 = 180;
const STREAM_BUFFER_BYTES: usize = 32 * 1024;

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
struct PlatformTarget {
    triple: &'static str,
    archive_ext: &'static str,
    bin_name: &'static str,
}

impl PlatformTarget {
    fn cli_asset_name(self) -> String {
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
struct ResolvedRelease {
    version: String,
    asset_name: String,
    download_url: String,
    checksum_url: Option<String>,
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn create(parent: Option<&Path>) -> Result<Self> {
        let base = parent
            .filter(|dir| dir.is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let dir_name = format!(
            ".eling-update-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        );
        let candidate = base.join(&dir_name);
        match fs::create_dir_all(&candidate) {
            Ok(()) => Ok(Self { path: candidate }),
            Err(_) => {
                let fallback = std::env::temp_dir().join(dir_name);
                fs::create_dir_all(&fallback)?;
                Ok(Self { path: fallback })
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

fn current_platform_target() -> Result<PlatformTarget> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Ok(PlatformTarget {
            triple: "x86_64-pc-windows-msvc",
            archive_ext: "zip",
            bin_name: "eling.exe",
        })
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok(PlatformTarget {
            triple: "x86_64-unknown-linux-gnu",
            archive_ext: "tar.gz",
            bin_name: "eling",
        })
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok(PlatformTarget {
            triple: "aarch64-apple-darwin",
            archive_ext: "tar.gz",
            bin_name: "eling",
        })
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok(PlatformTarget {
            triple: "x86_64-apple-darwin",
            archive_ext: "tar.gz",
            bin_name: "eling",
        })
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64")
    )))]
    {
        Err(ElingError::InvalidInput(format!(
            "no prebuilt release archive for {}/{}; build from source with `cargo build --release`",
            std::env::consts::OS,
            std::env::consts::ARCH
        )))
    }
}

fn resolve_target_executable(override_path: Option<&Path>) -> Result<PathBuf> {
    let raw = match override_path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_exe()?,
    };
    Ok(fs::canonicalize(&raw).unwrap_or(raw))
}

fn resolve_release(options: &UpdateOptions, target: PlatformTarget) -> Result<ResolvedRelease> {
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

fn build_update_agent(timeout_secs: u64) -> Agent {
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

fn download_to_file_with_sha256(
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

fn verify_release_checksum(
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

fn parse_sha256sums(content: &str, asset_name: &str) -> Option<String> {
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

fn extract_binary_from_archive(
    archive_path: &Path,
    stage_dir: &Path,
    target: PlatformTarget,
) -> Result<PathBuf> {
    if target.archive_ext == "zip" {
        extract_zip_archive(archive_path, stage_dir)?;
    } else {
        extract_tar_gz_archive(archive_path, stage_dir)?;
    }

    let nested = stage_dir.join("bin").join(target.bin_name);
    if nested.is_file() {
        return Ok(nested);
    }

    let flat = stage_dir.join(target.bin_name);
    if flat.is_file() {
        return Ok(flat);
    }

    Err(ElingError::InvalidInput(format!(
        "release archive did not contain bin/{}",
        target.bin_name
    )))
}

fn extract_tar_gz_archive(archive_path: &Path, stage_dir: &Path) -> Result<()> {
    let output = Command::new("tar")
        .arg("-xzf")
        .arg(archive_path)
        .arg("-C")
        .arg(stage_dir)
        .output()
        .map_err(|err| {
            ElingError::Io(io::Error::new(
                err.kind(),
                format!("failed to run tar: {err}"),
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ElingError::InvalidInput(format!(
            "tar extraction failed: {}",
            stderr.trim()
        )));
    }
    Ok(())
}

fn extract_zip_archive(archive_path: &Path, stage_dir: &Path) -> Result<()> {
    let tar_attempt = Command::new("tar")
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(stage_dir)
        .output();

    if let Ok(output) = tar_attempt {
        if output.status.success() {
            return Ok(());
        }
    }

    #[cfg(windows)]
    {
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::ExtractToDirectory($env:ELING_SRC_ZIP, $env:ELING_DST_DIR)",
            ])
            .env("ELING_SRC_ZIP", archive_path)
            .env("ELING_DST_DIR", stage_dir)
            .output()
            .map_err(|err| {
                ElingError::Io(io::Error::new(
                    err.kind(),
                    format!("failed to extract zip archive: {err}"),
                ))
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ElingError::InvalidInput(format!(
                "zip extraction failed: {}",
                stderr.trim()
            )));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let output = Command::new("unzip")
            .arg("-oq")
            .arg(archive_path)
            .arg("-d")
            .arg(stage_dir)
            .output()
            .map_err(|err| {
                ElingError::Io(io::Error::new(
                    err.kind(),
                    format!("failed to extract zip archive with tar or unzip: {err}"),
                ))
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ElingError::InvalidInput(format!(
                "zip extraction failed: {}",
                stderr.trim()
            )));
        }
        Ok(())
    }
}

fn replace_executable(staged_binary: &Path, target_exe: &Path) -> Result<()> {
    let parent = target_exe.parent().ok_or_else(|| {
        ElingError::InvalidInput(format!(
            "cannot resolve parent directory for {}",
            target_exe.display()
        ))
    })?;
    fs::create_dir_all(parent)?;

    let metadata = fs::metadata(staged_binary)?;
    if metadata.len() == 0 {
        return Err(ElingError::InvalidInput(
            "extracted eling binary is empty".to_string(),
        ));
    }

    let file_name = target_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("eling");
    let staging_target = parent.join(format!(
        ".{file_name}.new.{}.{}",
        std::process::id(),
        Uuid::new_v4().simple()
    ));

    fs::copy(staged_binary, &staging_target)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staging_target, fs::Permissions::from_mode(0o755))?;
    }

    #[cfg(windows)]
    {
        let backup_exe = parent.join(format!("{file_name}.old"));
        if backup_exe.exists() {
            let _ = fs::remove_file(&backup_exe);
        }
        let had_existing = target_exe.exists();
        if had_existing {
            if let Err(err) = fs::rename(target_exe, &backup_exe) {
                let _ = fs::remove_file(&staging_target);
                return Err(ElingError::Io(io::Error::new(
                    err.kind(),
                    format!(
                        "could not move running binary {} aside for replacement: {err}",
                        target_exe.display()
                    ),
                )));
            }
        }
        if let Err(err) = fs::rename(&staging_target, target_exe) {
            if had_existing {
                let _ = fs::rename(&backup_exe, target_exe);
            }
            let _ = fs::remove_file(&staging_target);
            return Err(ElingError::Io(err));
        }
        if had_existing {
            let _ = fs::remove_file(&backup_exe);
        }
    }

    #[cfg(not(windows))]
    {
        if let Err(err) = fs::rename(&staging_target, target_exe) {
            let _ = fs::remove_file(&staging_target);
            return Err(ElingError::Io(err));
        }
    }

    Ok(())
}

fn format_release_tag(raw: &str) -> Result<String> {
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

fn strip_v_prefix(raw: &str) -> String {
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

fn compare_versions(current: &str, target: &str) -> Ordering {
    match (parse_semver(current), parse_semver(target)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => current.cmp(target),
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn spawn_mock_http_server(routes: HashMap<String, (u16, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");
        let max_requests = routes.len().max(1) + 4;
        thread::spawn(move || {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                        break;
                    }
                }
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let (status, body) = routes
                    .get(&path)
                    .cloned()
                    .unwrap_or_else(|| (404, b"not found".to_vec()));
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    _ => "Error",
                };
                let header = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        format!("http://{addr}")
    }

    fn create_test_archive(
        dir: &Path,
        target: PlatformTarget,
        payload: &[u8],
    ) -> (PathBuf, String) {
        let stage = dir.join("pack");
        let bin_dir = stage.join("bin");
        fs::create_dir_all(&bin_dir).expect("create bin dir");
        let bin_path = bin_dir.join(target.bin_name);
        fs::write(&bin_path, payload).expect("write payload");

        let archive_path = dir.join(target.cli_asset_name());
        if target.archive_ext == "zip" {
            let status = Command::new("tar")
                .arg("-a")
                .arg("-cf")
                .arg(&archive_path)
                .arg("-C")
                .arg(&stage)
                .arg("bin")
                .status()
                .expect("create zip via tar");
            assert!(status.success(), "zip archive creation failed");
        } else {
            let status = Command::new("tar")
                .arg("-czf")
                .arg(&archive_path)
                .arg("-C")
                .arg(&stage)
                .arg("bin")
                .status()
                .expect("create tar.gz via tar");
            assert!(status.success(), "tar.gz archive creation failed");
        }

        let bytes = fs::read(&archive_path).expect("read archive");
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        (archive_path, hex_lower(&hasher.finalize()))
    }

    #[test]
    fn semver_ordering_handles_prefixes_and_prereleases() {
        assert_eq!(compare_versions("0.5.3", "v0.5.4"), Ordering::Less);
        assert_eq!(compare_versions("v0.5.3", "0.5.3"), Ordering::Equal);
        assert_eq!(compare_versions("0.10.0", "0.9.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.6.0-rc.1", "0.6.0"), Ordering::Less);
        assert_eq!(compare_versions("0.6.0", "0.6.0-rc.1"), Ordering::Greater);
    }

    #[test]
    fn parse_sha256sums_handles_gnu_and_binary_formats() {
        let digest = "a".repeat(64);
        let sums = format!(
            "# comment\n{digest}  eling-cli-x86_64-unknown-linux-gnu.tar.gz\n{digest} *./eling-cli-x86_64-pc-windows-msvc.zip\n"
        );
        assert_eq!(
            parse_sha256sums(&sums, "eling-cli-x86_64-unknown-linux-gnu.tar.gz"),
            Some(digest.clone())
        );
        assert_eq!(
            parse_sha256sums(&sums, "eling-cli-x86_64-pc-windows-msvc.zip"),
            Some(digest)
        );
        assert_eq!(parse_sha256sums(&sums, "missing.zip"), None);
    }

    #[test]
    fn check_only_reports_update_available_without_replacing_binary() {
        let tmp = tempdir().expect("tempdir");
        let target = current_platform_target().expect("supported test target");
        let exe_path = tmp.path().join(target.bin_name);
        fs::write(&exe_path, b"old-binary").expect("write old binary");

        let asset_name = target.cli_asset_name();
        let release_json = serde_json::json!({
            "tag_name": "v0.6.0",
            "assets": [{
                "name": asset_name,
                "browser_download_url": "http://127.0.0.1:9/unused"
            }]
        })
        .to_string();

        let mut routes = HashMap::new();
        routes.insert(
            "/repos/withabdul/eling/releases/latest".to_string(),
            (200, release_json.into_bytes()),
        );
        let base_url = spawn_mock_http_server(routes);

        let report = execute_update(&UpdateOptions {
            check_only: true,
            requested_version: None,
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: Some(base_url),
            download_base_url: None,
            current_version: "0.5.3".to_string(),
            target_exe_override: Some(exe_path.clone()),
        })
        .expect("check update");

        assert_eq!(report.status, "update_available");
        assert_eq!(report.current_version, "0.5.3");
        assert_eq!(report.target_version, "0.6.0");
        assert_eq!(fs::read(&exe_path).expect("read exe"), b"old-binary");
    }

    #[test]
    fn execute_update_verifies_sha256_and_replaces_binary() {
        let tmp = tempdir().expect("tempdir");
        let target = current_platform_target().expect("supported test target");
        let exe_path = tmp.path().join("install").join(target.bin_name);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, b"old-eling-binary").expect("write old");

        let (archive_path, sha256) = create_test_archive(tmp.path(), target, b"new-eling-0.6.0");
        let archive_bytes = fs::read(&archive_path).expect("read archive");
        let asset_name = target.cli_asset_name();
        let sums_body = format!("{sha256}  {asset_name}\n");

        let mut routes = HashMap::new();
        routes.insert(format!("/{asset_name}"), (200, archive_bytes));
        routes.insert(
            format!("/{CHECKSUM_ASSET_NAME}"),
            (200, sums_body.into_bytes()),
        );
        let base_url = spawn_mock_http_server(routes);

        let report = execute_update(&UpdateOptions {
            check_only: false,
            requested_version: Some("v0.6.0".to_string()),
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: None,
            download_base_url: Some(base_url),
            current_version: "0.5.3".to_string(),
            target_exe_override: Some(exe_path.clone()),
        })
        .expect("execute update");

        assert_eq!(report.status, "updated");
        assert_eq!(report.checksum_status.as_deref(), Some("verified"));
        assert_eq!(report.sha256.as_deref(), Some(sha256.as_str()));
        assert_eq!(
            fs::read(&exe_path).expect("read replaced"),
            b"new-eling-0.6.0"
        );
    }

    #[test]
    fn execute_update_fails_closed_on_sha256_mismatch() {
        let tmp = tempdir().expect("tempdir");
        let target = current_platform_target().expect("supported test target");
        let exe_path = tmp.path().join("install").join(target.bin_name);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, b"original-binary").expect("write original");

        let (archive_path, _) = create_test_archive(tmp.path(), target, b"tampered-binary");
        let archive_bytes = fs::read(&archive_path).expect("read archive");
        let asset_name = target.cli_asset_name();
        let bad_sums = format!("{}  {asset_name}\n", "0".repeat(64));

        let mut routes = HashMap::new();
        routes.insert(format!("/{asset_name}"), (200, archive_bytes));
        routes.insert(
            format!("/{CHECKSUM_ASSET_NAME}"),
            (200, bad_sums.into_bytes()),
        );
        let base_url = spawn_mock_http_server(routes);

        let err = execute_update(&UpdateOptions {
            check_only: false,
            requested_version: Some("v0.6.0".to_string()),
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: None,
            download_base_url: Some(base_url),
            current_version: "0.5.3".to_string(),
            target_exe_override: Some(exe_path.clone()),
        })
        .expect_err("checksum mismatch must fail");

        assert!(err.to_string().contains("checksum mismatch"));
        assert_eq!(
            fs::read(&exe_path).expect("read untouched"),
            b"original-binary"
        );
    }

    #[test]
    fn execute_update_allows_legacy_release_without_sha256sums() {
        let tmp = tempdir().expect("tempdir");
        let target = current_platform_target().expect("supported test target");
        let exe_path = tmp.path().join("install").join(target.bin_name);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, b"old-binary").expect("write old");

        let (archive_path, sha256) = create_test_archive(tmp.path(), target, b"legacy-0.5.3");
        let archive_bytes = fs::read(&archive_path).expect("read archive");
        let asset_name = target.cli_asset_name();

        let mut routes = HashMap::new();
        routes.insert(format!("/{asset_name}"), (200, archive_bytes));
        let base_url = spawn_mock_http_server(routes);

        let report = execute_update(&UpdateOptions {
            check_only: false,
            requested_version: Some("v0.5.3".to_string()),
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: None,
            download_base_url: Some(base_url),
            current_version: "0.5.2".to_string(),
            target_exe_override: Some(exe_path.clone()),
        })
        .expect("legacy release without SHA256SUMS.txt should succeed");

        assert_eq!(report.status, "updated");
        assert_eq!(
            report.checksum_status.as_deref(),
            Some("unavailable_legacy_release")
        );
        assert_eq!(report.sha256.as_deref(), Some(sha256.as_str()));
        assert_eq!(fs::read(&exe_path).expect("read updated"), b"legacy-0.5.3");
    }

    #[test]
    fn execute_update_skips_when_already_up_to_date_or_ahead() {
        let tmp = tempdir().expect("tempdir");
        let target = current_platform_target().expect("supported test target");
        let exe_path = tmp.path().join(target.bin_name);
        fs::write(&exe_path, b"current").expect("write current");

        let up_to_date = execute_update(&UpdateOptions {
            check_only: false,
            requested_version: Some("0.5.3".to_string()),
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: None,
            download_base_url: Some("http://127.0.0.1:9".to_string()),
            current_version: "0.5.3".to_string(),
            target_exe_override: Some(exe_path.clone()),
        })
        .expect("up to date");
        assert_eq!(up_to_date.status, "up_to_date");

        let release_json = serde_json::json!({
            "tag_name": "v0.5.2",
            "assets": []
        })
        .to_string();
        let mut routes = HashMap::new();
        routes.insert(
            "/repos/withabdul/eling/releases/latest".to_string(),
            (200, release_json.into_bytes()),
        );
        let base_url = spawn_mock_http_server(routes);

        let ahead = execute_update(&UpdateOptions {
            check_only: false,
            requested_version: None,
            force: false,
            json: true,
            repo: DEFAULT_REPO.to_string(),
            api_base_url: Some(base_url),
            download_base_url: None,
            current_version: "0.5.3".to_string(),
            target_exe_override: Some(exe_path),
        })
        .expect("ahead");
        assert_eq!(ahead.status, "ahead");
    }
}
