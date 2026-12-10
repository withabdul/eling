use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;

use crate::core::error::{ElingError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScopeUri(String);

impl ScopeUri {
    pub fn parse(raw: impl AsRef<str>) -> Result<Self> {
        let trimmed = raw.as_ref().trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
            return Err(ElingError::InvalidScope(trimmed.to_string()));
        }
        let segments: Vec<&str> = trimmed.split('/').collect();
        if segments.is_empty() {
            return Err(ElingError::InvalidScope(trimmed.to_string()));
        }
        for segment in segments {
            let Some((key, val)) = segment.split_once(':') else {
                return Err(ElingError::InvalidScope(trimmed.to_string()));
            };
            if key.is_empty() || val.is_empty() {
                return Err(ElingError::InvalidScope(trimmed.to_string()));
            }
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn for_space(space: &str, project_slug: &str) -> Self {
        let final_space = sanitize_slug(space, "personal");
        let final_slug = sanitize_slug(project_slug, "default");
        Self(format!("space:{final_space}/proj:{final_slug}"))
    }

    pub fn space_wildcard(space: &str) -> Self {
        let final_space = sanitize_slug(space, "personal");
        Self(format!("space:{final_space}/proj:*"))
    }

    pub fn default_personal(project_slug: &str) -> Self {
        Self::for_space("personal", project_slug)
    }

    pub fn from_path_or_default(path: Option<&Path>) -> Self {
        if let Some(name) = path.and_then(Path::file_name).and_then(|n| n.to_str()) {
            return Self::default_personal(name);
        }
        Self::default_personal("default")
    }

    pub fn space_name(&self) -> Option<&str> {
        let first = self.0.split('/').next()?;
        let (key, val) = first.split_once(':')?;
        if key == "space" {
            Some(val)
        } else if key == "user" && val == "me" {
            Some("personal")
        } else {
            None
        }
    }

    pub fn project_name(&self) -> Option<&str> {
        self.0.split('/').find_map(|seg| seg.strip_prefix("proj:"))
    }

    pub fn is_shared_space(&self) -> bool {
        let Some(first) = self.0.split('/').next() else {
            return false;
        };
        let Some((key, val)) = first.split_once(':') else {
            return false;
        };
        match key {
            "space" => !val.eq_ignore_ascii_case("personal"),
            "org" | "team" => true,
            _ => false,
        }
    }

    pub fn rewrite_legacy_personal(&self) -> Self {
        if let Some(rest) = self.0.strip_prefix("user:me/") {
            Self(format!("space:personal/{rest}"))
        } else if self.0 == "user:me" {
            Self("space:personal".to_string())
        } else {
            self.clone()
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn sql_like_pattern(&self) -> String {
        if let Some(prefix) = self.0.strip_suffix('*') {
            format!("{}%", escape_sql_like(prefix))
        } else {
            format!("{}/%", escape_sql_like(&self.0))
        }
    }

    pub fn matches(&self, target: &ScopeUri) -> bool {
        if let Some(prefix) = self.0.strip_suffix('*') {
            target.0.starts_with(prefix)
        } else {
            self.0 == target.0 || target.0.starts_with(&format!("{}/", self.0))
        }
    }
}

pub fn sanitize_slug(raw: &str, fallback: &str) -> String {
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = sanitized.trim_matches('-');
    if slug.is_empty() {
        fallback.to_string()
    } else {
        slug.to_string()
    }
}

fn escape_sql_like(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

impl fmt::Display for ScopeUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
