use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::core::domain::{sanitize_slug, ScopeUri};
use crate::core::error::{ElingError, Result};
use crate::core::redact::{RedactionConfig, RedactionFileConfig};

pub const DEFAULT_SPACE: &str = "personal";
pub const DEFAULT_AUTHOR: &str = "me";
pub const WORKSPACE_CONFIG_FILENAME: &str = ".eling.json";
pub const GLOBAL_CONFIG_FILENAME: &str = "config.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbedFileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dims: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep_timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hf_model: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GlobalConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redaction: Option<RedactionFileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed: Option<EmbedFileConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_spaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redaction: Option<RedactionFileConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedContext {
    pub write_scope: ScopeUri,
    pub read_scopes: Vec<ScopeUri>,
    pub space: String,
    pub project: String,
    pub author_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_config_path: Option<PathBuf>,
}

pub fn resolve_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

pub fn default_eling_dir() -> Option<PathBuf> {
    resolve_home_dir().map(|home| home.join(".eling"))
}

pub fn default_central_db_path() -> PathBuf {
    default_eling_dir()
        .map(|dir| dir.join("memory.db"))
        .unwrap_or_else(|| PathBuf::from("eling.db"))
}

pub fn default_global_config_path() -> Option<PathBuf> {
    default_eling_dir().map(|dir| dir.join(GLOBAL_CONFIG_FILENAME))
}

pub fn load_global_config(path: Option<&Path>) -> GlobalConfig {
    let owned;
    let target = match path {
        Some(p) => p,
        None => match default_global_config_path() {
            Some(p) => {
                owned = p;
                &owned
            }
            None => return GlobalConfig::default(),
        },
    };
    let Ok(raw) = std::fs::read_to_string(target) else {
        return GlobalConfig::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn write_global_config(path: Option<&Path>, config: &GlobalConfig) -> Result<PathBuf> {
    let target = match path {
        Some(p) => p.to_path_buf(),
        None => default_global_config_path().ok_or_else(|| {
            ElingError::InvalidInput("unable to resolve global config path".to_string())
        })?,
    };
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let encoded = serde_json::to_string_pretty(config)?;
    std::fs::write(&target, format!("{encoded}\n"))?;
    Ok(target)
}

pub fn load_workspace_config(start_dir: Option<&Path>) -> Option<(PathBuf, WorkspaceConfig)> {
    let mut current = start_dir?.to_path_buf();
    loop {
        let candidate = current.join(WORKSPACE_CONFIG_FILENAME);
        if candidate.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&candidate) {
                if let Ok(parsed) = serde_json::from_str::<WorkspaceConfig>(&raw) {
                    return Some((candidate, parsed));
                }
            }
            return None;
        }
        if !current.pop() {
            return None;
        }
    }
}

pub fn write_workspace_config(dir: &Path, config: &WorkspaceConfig) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(WORKSPACE_CONFIG_FILENAME);
    let encoded = serde_json::to_string_pretty(config)?;
    std::fs::write(&path, format!("{encoded}\n"))?;
    Ok(path)
}

pub fn expand_tilde_path(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    let Some(home) = resolve_home_dir() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        return home;
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let mut out = home;
        for part in rest.split(['/', '\\']).filter(|s| !s.is_empty()) {
            out.push(part);
        }
        return out;
    }
    path.to_path_buf()
}

pub fn resolve_db_path(explicit: Option<PathBuf>, global: &GlobalConfig) -> PathBuf {
    if let Some(path) = explicit {
        return expand_tilde_path(&path);
    }
    if let Some(path) = global
        .db_path
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        return expand_tilde_path(path);
    }
    default_central_db_path()
}

pub fn resolve_author(
    explicit: Option<&str>,
    workspace: Option<&WorkspaceConfig>,
    global: &GlobalConfig,
) -> String {
    let env_author = std::env::var("ELING_AUTHOR").ok();
    let os_user = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("USERNAME").ok());
    let candidate = explicit
        .or(env_author.as_deref())
        .or_else(|| workspace.and_then(|w| w.author.as_deref()))
        .or(global.default_author.as_deref())
        .or(os_user.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match candidate {
        Some(raw) => sanitize_slug(raw, DEFAULT_AUTHOR),
        None => DEFAULT_AUTHOR.to_string(),
    }
}

pub fn resolve_context(
    cwd: Option<&Path>,
    explicit_scope: Option<&ScopeUri>,
    explicit_space: Option<&str>,
    explicit_author: Option<&str>,
    global: &GlobalConfig,
) -> ResolvedContext {
    let found_workspace = load_workspace_config(cwd);
    let workspace_config_path = found_workspace.as_ref().map(|(p, _)| p.clone());
    let workspace_cfg = found_workspace.as_ref().map(|(_, c)| c);
    let author_id = resolve_author(explicit_author, workspace_cfg, global);

    if let Some(scope) = explicit_scope {
        let space = scope
            .space_name()
            .map(|s| sanitize_slug(s, DEFAULT_SPACE))
            .unwrap_or_else(|| DEFAULT_SPACE.to_string());
        let project = scope
            .project_name()
            .map(|p| sanitize_slug(p, "default"))
            .unwrap_or_else(|| "default".to_string());
        return ResolvedContext {
            write_scope: scope.clone(),
            read_scopes: vec![scope.clone()],
            space,
            project,
            author_id,
            workspace_config_path,
        };
    }

    let env_space = std::env::var("ELING_SPACE").ok();
    let raw_space = explicit_space
        .or(env_space.as_deref())
        .or_else(|| workspace_cfg.and_then(|w| w.space.as_deref()))
        .or(global.default_space.as_deref())
        .unwrap_or(DEFAULT_SPACE);
    let space = sanitize_slug(raw_space, DEFAULT_SPACE);

    let derived_project = workspace_cfg
        .and_then(|w| w.project.as_deref())
        .or_else(|| cwd.and_then(Path::file_name).and_then(|name| name.to_str()))
        .unwrap_or("default");
    let project = sanitize_slug(derived_project, "default");

    let write_scope = ScopeUri::for_space(&space, &project);
    let mut read_scopes = vec![write_scope.clone()];

    let configured_reads = workspace_cfg
        .map(|w| w.read_spaces.as_slice())
        .unwrap_or(&[]);
    if !configured_reads.is_empty() {
        for rs in configured_reads {
            let candidate = ScopeUri::for_space(rs, &project);
            if !read_scopes.contains(&candidate) {
                read_scopes.push(candidate);
            }
        }
    } else if space != DEFAULT_SPACE {
        let personal_scope = ScopeUri::for_space(DEFAULT_SPACE, &project);
        if !read_scopes.contains(&personal_scope) {
            read_scopes.push(personal_scope);
        }
    }

    ResolvedContext {
        write_scope,
        read_scopes,
        space,
        project,
        author_id,
        workspace_config_path,
    }
}

pub fn resolve_redaction_config(cwd: Option<&Path>, global: &GlobalConfig) -> RedactionConfig {
    let found_workspace = load_workspace_config(cwd);
    let workspace_cfg = found_workspace.as_ref().map(|(_, c)| c);
    RedactionConfig::resolve(global, workspace_cfg)
}
