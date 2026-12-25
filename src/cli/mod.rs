mod args;
mod dispatch;
mod embed;
mod integrations;
mod memory;
mod ops;
mod redact;
mod remote;
mod review;
mod status;
mod update;

use std::io::{self, Read};
use std::path::PathBuf;

use eling::core::config::{default_eling_dir, expand_tilde_path, ResolvedContext};
use eling::core::domain::ScopeUri;
use eling::core::error::{ElingError, Result};

pub fn run() -> Result<()> {
    dispatch::run()
}

pub(crate) fn resolve_rules_path(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(expand_tilde_path(&path));
    }
    if let Ok(plugin_root) = std::env::var("PLUGIN_ROOT") {
        if !plugin_root.trim().is_empty() {
            return Some(
                expand_tilde_path(&PathBuf::from(plugin_root))
                    .join("rules")
                    .join("AGENTS.md"),
            );
        }
    }
    default_eling_dir().map(|dir| dir.join("AGENTS.md"))
}

pub(crate) fn resolve_read_scopes(
    resolved: &ResolvedContext,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
) -> Result<Vec<ScopeUri>> {
    if !read_scopes.is_empty() {
        let mut parsed = Vec::new();
        for raw in read_scopes {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let scope = if trimmed.contains(':') {
                ScopeUri::parse(trimmed)?
            } else if all_projects {
                ScopeUri::space_wildcard(trimmed)
            } else {
                ScopeUri::for_space(trimmed, &resolved.project)
            };
            if !parsed.contains(&scope) {
                parsed.push(scope);
            }
        }
        if !parsed.is_empty() {
            return Ok(parsed);
        }
    }

    let base = if no_merge {
        vec![resolved.write_scope.clone()]
    } else {
        resolved.read_scopes.clone()
    };

    if !all_projects {
        return Ok(base);
    }

    let mut wildcards = Vec::new();
    for scope in base {
        let wildcard = match scope.space_name() {
            Some(space) => ScopeUri::space_wildcard(space),
            None => scope,
        };
        if !wildcards.contains(&wildcard) {
            wildcards.push(wildcard);
        }
    }
    Ok(wildcards)
}

pub(crate) fn resolve_text_input(
    arg: Option<String>,
    use_stdin: bool,
    field_name: &str,
) -> Result<String> {
    let raw = if use_stdin || arg.as_deref() == Some("-") {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        buf.trim_start_matches('\u{feff}').trim().to_string()
    } else if let Some(text) = arg {
        text.trim().to_string()
    } else {
        return Err(ElingError::InvalidInput(format!(
            "{field_name} argument or --stdin is required"
        )));
    };
    if raw.is_empty() {
        return Err(ElingError::InvalidInput(format!(
            "{field_name} must not be empty"
        )));
    }
    Ok(raw)
}
