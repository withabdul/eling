use std::fs;

use eling::core::error::Result;

use super::hermes_yaml::{disable_hermes_provider, enable_hermes_provider, YamlConfigUpdate};
use super::paths::{HarnessKind, InstallRoots, IntegrationActionResult};
use super::templates::{
    hermes_plugin_files, ANTIGRAVITY_HOOKS_JSON, ANTIGRAVITY_PLUGIN_JSON, ANTIGRAVITY_RULES_MD,
    CODEX_HOOKS_JSON, CURSOR_HOOKS_JSON, OPENCODE_PLUGIN_TS,
};

pub(super) fn install_harness(
    roots: &InstallRoots,
    kind: HarnessKind,
    force: bool,
    no_config: bool,
) -> Result<IntegrationActionResult> {
    match kind {
        HarnessKind::Hermes => install_hermes(roots, no_config),
        HarnessKind::Antigravity => install_antigravity(roots),
        HarnessKind::Codex => install_json_hooks(roots, kind, CODEX_HOOKS_JSON, force),
        HarnessKind::Cursor => install_json_hooks(roots, kind, CURSOR_HOOKS_JSON, force),
        HarnessKind::Opencode => install_opencode(roots),
    }
}

pub(super) fn uninstall_harness(
    roots: &InstallRoots,
    kind: HarnessKind,
    no_config: bool,
) -> Result<IntegrationActionResult> {
    let path = roots.target_path(kind);
    match kind {
        HarnessKind::Hermes => {
            let mut removed = false;
            if path.exists() {
                fs::remove_dir_all(&path)?;
                removed = true;
            }
            let cfg_note = if no_config {
                "config.yaml untouched (--no-config)".to_string()
            } else {
                let config_path = roots.hermes_home.join("config.yaml");
                match disable_hermes_provider(&config_path)? {
                    YamlConfigUpdate::Removed => "removed memory.provider from config.yaml".into(),
                    _ => "config.yaml unchanged".into(),
                }
            };
            Ok(IntegrationActionResult {
                harness: kind.as_str().to_string(),
                action: "uninstall".to_string(),
                status: if removed { "removed" } else { "not_installed" }.to_string(),
                path,
                detail: cfg_note,
            })
        }
        HarnessKind::Antigravity => {
            let mut removed = false;
            for file in ["plugin.json", "hooks.json"] {
                let target = path.join(file);
                if target.is_file() {
                    fs::remove_file(target)?;
                    removed = true;
                }
            }
            Ok(IntegrationActionResult {
                harness: kind.as_str().to_string(),
                action: "uninstall".to_string(),
                status: if removed { "removed" } else { "not_installed" }.to_string(),
                path,
                detail: if removed {
                    "removed plugin.json and hooks.json (preserved rules/AGENTS.md)".to_string()
                } else {
                    "not installed".to_string()
                },
            })
        }
        HarnessKind::Codex | HarnessKind::Cursor => {
            let sidecar = path.with_file_name("hooks.eling.json");
            let mut removed_sidecar = false;
            if sidecar.is_file() {
                fs::remove_file(&sidecar)?;
                removed_sidecar = true;
            }
            if path.is_file() {
                let raw = fs::read_to_string(&path)?;
                let expected = if kind == HarnessKind::Codex {
                    CODEX_HOOKS_JSON
                } else {
                    CURSOR_HOOKS_JSON
                };
                if raw.trim() == expected.trim() {
                    fs::remove_file(&path)?;
                    return Ok(IntegrationActionResult {
                        harness: kind.as_str().to_string(),
                        action: "uninstall".to_string(),
                        status: "removed".to_string(),
                        path,
                        detail: "removed hooks.json".to_string(),
                    });
                }
                if raw.contains("eling hook") {
                    return Ok(IntegrationActionResult {
                        harness: kind.as_str().to_string(),
                        action: "uninstall".to_string(),
                        status: "manual_edit_required".to_string(),
                        path,
                        detail: "hooks.json contains custom hooks; remove eling entries manually"
                            .to_string(),
                    });
                }
            }
            Ok(IntegrationActionResult {
                harness: kind.as_str().to_string(),
                action: "uninstall".to_string(),
                status: if removed_sidecar {
                    "removed"
                } else {
                    "not_installed"
                }
                .to_string(),
                path,
                detail: if removed_sidecar {
                    "removed hooks.eling.json".to_string()
                } else {
                    "not installed".to_string()
                },
            })
        }
        HarnessKind::Opencode => {
            let removed = if path.is_file() {
                fs::remove_file(&path)?;
                true
            } else {
                false
            };
            Ok(IntegrationActionResult {
                harness: kind.as_str().to_string(),
                action: "uninstall".to_string(),
                status: if removed { "removed" } else { "not_installed" }.to_string(),
                path,
                detail: if removed {
                    "removed eling-plugin.ts".to_string()
                } else {
                    "not installed".to_string()
                },
            })
        }
    }
}

fn install_hermes(roots: &InstallRoots, no_config: bool) -> Result<IntegrationActionResult> {
    let dest = roots.target_path(HarnessKind::Hermes);
    fs::create_dir_all(&dest)?;
    for (filename, contents) in hermes_plugin_files() {
        fs::write(dest.join(filename), contents)?;
    }

    let detail = if no_config {
        "installed plugin files; skipped config.yaml (--no-config)".to_string()
    } else {
        let config_path = roots.hermes_home.join("config.yaml");
        match enable_hermes_provider(&config_path)? {
            YamlConfigUpdate::Created => format!(
                "installed plugin files and created {} with memory.provider: eling",
                config_path.display()
            ),
            YamlConfigUpdate::Updated => format!(
                "installed plugin files and set memory.provider: eling in {}",
                config_path.display()
            ),
            YamlConfigUpdate::Unchanged => format!(
                "updated plugin files; {} already has memory.provider: eling",
                config_path.display()
            ),
            YamlConfigUpdate::Removed => unreachable!(),
        }
    };

    Ok(IntegrationActionResult {
        harness: HarnessKind::Hermes.as_str().to_string(),
        action: "install".to_string(),
        status: "installed".to_string(),
        path: dest,
        detail,
    })
}

fn install_antigravity(roots: &InstallRoots) -> Result<IntegrationActionResult> {
    let dest = roots.target_path(HarnessKind::Antigravity);
    let rules_dir = dest.join("rules");
    fs::create_dir_all(&rules_dir)?;
    fs::write(dest.join("plugin.json"), ANTIGRAVITY_PLUGIN_JSON)?;
    fs::write(dest.join("hooks.json"), ANTIGRAVITY_HOOKS_JSON)?;
    let rules_file = rules_dir.join("AGENTS.md");
    if !rules_file.exists() {
        fs::write(&rules_file, ANTIGRAVITY_RULES_MD)?;
    }
    Ok(IntegrationActionResult {
        harness: HarnessKind::Antigravity.as_str().to_string(),
        action: "install".to_string(),
        status: "installed".to_string(),
        path: dest,
        detail: "installed plugin.json and hooks.json (preserved existing rules/AGENTS.md)"
            .to_string(),
    })
}

fn install_json_hooks(
    roots: &InstallRoots,
    kind: HarnessKind,
    template: &str,
    force: bool,
) -> Result<IntegrationActionResult> {
    let dest = roots.target_path(kind);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if !dest.exists() || force {
        fs::write(&dest, template)?;
        return Ok(IntegrationActionResult {
            harness: kind.as_str().to_string(),
            action: "install".to_string(),
            status: "installed".to_string(),
            path: dest,
            detail: "wrote hooks.json".to_string(),
        });
    }

    let existing = fs::read_to_string(&dest)?;
    if existing.contains("eling hook") {
        return Ok(IntegrationActionResult {
            harness: kind.as_str().to_string(),
            action: "install".to_string(),
            status: "already_configured".to_string(),
            path: dest,
            detail: "hooks.json already references eling hook (use --force to overwrite)"
                .to_string(),
        });
    }

    let sidecar = dest.with_file_name("hooks.eling.json");
    fs::write(&sidecar, template)?;
    Ok(IntegrationActionResult {
        harness: kind.as_str().to_string(),
        action: "install".to_string(),
        status: "sidecar_written".to_string(),
        path: sidecar,
        detail: format!(
            "{} already exists; saved template to hooks.eling.json (merge manually or rerun with --force)",
            dest.display()
        ),
    })
}

fn install_opencode(roots: &InstallRoots) -> Result<IntegrationActionResult> {
    let dest = roots.target_path(HarnessKind::Opencode);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&dest, OPENCODE_PLUGIN_TS)?;
    Ok(IntegrationActionResult {
        harness: HarnessKind::Opencode.as_str().to_string(),
        action: "install".to_string(),
        status: "installed".to_string(),
        path: dest,
        detail: "wrote eling-plugin.ts".to_string(),
    })
}
