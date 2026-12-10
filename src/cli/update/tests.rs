use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use tempfile::tempdir;

use super::github::{hex_lower, parse_sha256sums};
use super::install::current_platform_target;
use super::{
    compare_versions, execute_update, PlatformTarget, UpdateOptions, CHECKSUM_ASSET_NAME,
    DEFAULT_REPO,
};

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

fn create_test_archive(dir: &Path, target: PlatformTarget, payload: &[u8]) -> (PathBuf, String) {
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
