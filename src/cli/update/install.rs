use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use eling::core::error::{ElingError, Result};

use super::PlatformTarget;

pub(super) struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub(super) fn create(parent: Option<&Path>) -> Result<Self> {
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

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(super) fn current_platform_target() -> Result<PlatformTarget> {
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

pub(super) fn resolve_target_executable(override_path: Option<&Path>) -> Result<PathBuf> {
    let raw = match override_path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_exe()?,
    };
    Ok(fs::canonicalize(&raw).unwrap_or(raw))
}

pub(super) fn replace_executable(staged_binary: &Path, target_exe: &Path) -> Result<()> {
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
