use serde::Serialize;
use std::fs;
use std::path::PathBuf;

use eling::core::config::{expand_tilde_path, resolve_home_dir};
use eling::core::error::{ElingError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HarnessKind {
    Hermes,
    Antigravity,
    Codex,
    Cursor,
    Opencode,
}

impl HarnessKind {
    pub(super) const ALL: [Self; 5] = [
        Self::Hermes,
        Self::Antigravity,
        Self::Codex,
        Self::Cursor,
        Self::Opencode,
    ];

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Hermes => "hermes",
            Self::Antigravity => "antigravity",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Opencode => "opencode",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct InstallRoots {
    pub(super) home_dir: PathBuf,
    pub(super) hermes_home: PathBuf,
    pub(super) xdg_config_home: PathBuf,
}

impl InstallRoots {
    pub(super) fn from_env() -> Result<Self> {
        let home_dir = resolve_home_dir().ok_or_else(|| {
            ElingError::InvalidInput("unable to resolve home directory".to_string())
        })?;
        let hermes_home = env_path("HERMES_HOME").unwrap_or_else(|| home_dir.join(".hermes"));
        let xdg_config_home =
            env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home_dir.join(".config"));
        Ok(Self {
            home_dir,
            hermes_home,
            xdg_config_home,
        })
    }

    pub(super) fn target_path(&self, kind: HarnessKind) -> PathBuf {
        match kind {
            HarnessKind::Hermes => self.hermes_home.join("plugins").join("eling"),
            HarnessKind::Antigravity => self
                .home_dir
                .join(".gemini")
                .join("config")
                .join("plugins")
                .join("eling"),
            HarnessKind::Codex => self.home_dir.join(".codex").join("hooks.json"),
            HarnessKind::Cursor => self.home_dir.join(".cursor").join("hooks.json"),
            HarnessKind::Opencode => self
                .xdg_config_home
                .join("opencode")
                .join("plugins")
                .join("eling-plugin.ts"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct IntegrationStatus {
    pub(super) harness: String,
    pub(super) installed: bool,
    pub(super) path: PathBuf,
    pub(super) detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct IntegrationActionResult {
    pub(super) harness: String,
    pub(super) action: String,
    pub(super) status: String,
    pub(super) path: PathBuf,
    pub(super) detail: String,
}

pub(super) fn inspect_harness(roots: &InstallRoots, kind: HarnessKind) -> IntegrationStatus {
    let path = roots.target_path(kind);
    match kind {
        HarnessKind::Hermes => {
            let plugin_installed =
                path.join("__init__.py").is_file() && path.join("plugin.yaml").is_file();
            let config_path = roots.hermes_home.join("config.yaml");
            let provider_active = fs::read_to_string(&config_path)
                .map(|raw| raw.contains("provider: \"eling\"") || raw.contains("provider: eling"))
                .unwrap_or(false);
            let detail = match (plugin_installed, provider_active) {
                (true, true) => "plugin installed and memory.provider active".to_string(),
                (true, false) => "plugin installed (memory.provider not set)".to_string(),
                (false, _) => "not installed".to_string(),
            };
            IntegrationStatus {
                harness: kind.as_str().to_string(),
                installed: plugin_installed,
                path,
                detail,
            }
        }
        HarnessKind::Antigravity => {
            let installed = path.join("plugin.json").is_file() && path.join("hooks.json").is_file();
            IntegrationStatus {
                harness: kind.as_str().to_string(),
                installed,
                path,
                detail: if installed {
                    "plugin installed".to_string()
                } else {
                    "not installed".to_string()
                },
            }
        }
        HarnessKind::Codex | HarnessKind::Cursor => {
            let installed = fs::read_to_string(&path)
                .map(|raw| raw.contains("eling hook"))
                .unwrap_or(false);
            let sidecar = path.with_file_name("hooks.eling.json").is_file();
            let detail = if installed {
                "hooks configured".to_string()
            } else if sidecar {
                "template saved at hooks.eling.json (manual merge pending)".to_string()
            } else {
                "not installed".to_string()
            };
            IntegrationStatus {
                harness: kind.as_str().to_string(),
                installed,
                path,
                detail,
            }
        }
        HarnessKind::Opencode => {
            let installed = path.is_file();
            IntegrationStatus {
                harness: kind.as_str().to_string(),
                installed,
                path,
                detail: if installed {
                    "plugin installed".to_string()
                } else {
                    "not installed".to_string()
                },
            }
        }
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var(key)
        .ok()
        .map(|val| val.trim().to_string())
        .filter(|val| !val.is_empty())
        .map(|val| expand_tilde_path(&PathBuf::from(val)))
}
