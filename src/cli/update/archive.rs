use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use eling::core::error::{ElingError, Result};

use super::PlatformTarget;

pub(super) fn extract_binary_from_archive(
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
