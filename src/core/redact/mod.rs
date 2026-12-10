mod env_assign;
mod keys;
mod patterns;
mod scanner;
mod tokens;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

use crate::core::config::{GlobalConfig, WorkspaceConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedactionKind {
    PrivateKey,
    ConnectionString,
    AuthHeader,
    Jwt,
    ApiKey,
    EnvSecret,
}

impl RedactionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PrivateKey => "private_key",
            Self::ConnectionString => "connection_string",
            Self::AuthHeader => "auth_header",
            Self::Jwt => "jwt",
            Self::ApiKey => "api_key",
            Self::EnvSecret => "env_secret",
        }
    }

    pub fn placeholder(&self) -> &'static str {
        match self {
            Self::PrivateKey => "[REDACTED:private_key]",
            Self::ConnectionString => "[REDACTED:connection_string]",
            Self::AuthHeader => "[REDACTED:auth_header]",
            Self::Jwt => "[REDACTED:jwt]",
            Self::ApiKey => "[REDACTED:api_key]",
            Self::EnvSecret => "[REDACTED:env_secret]",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "private_key" | "pem" => Some(Self::PrivateKey),
            "connection_string" | "conn_string" | "db_url" | "uri" => Some(Self::ConnectionString),
            "auth_header" | "header" | "bearer" | "basic" => Some(Self::AuthHeader),
            "jwt" => Some(Self::Jwt),
            "api_key" | "token" | "provider_token" => Some(Self::ApiKey),
            "env_secret" | "env" | "assignment" => Some(Self::EnvSecret),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RedactionFileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_kinds: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionConfig {
    pub enabled: bool,
    pub allow_values: Vec<String>,
    pub allow_keys: HashSet<String>,
    pub disabled_kinds: HashSet<RedactionKind>,
}

impl Default for RedactionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_values: Vec::new(),
            allow_keys: HashSet::new(),
            disabled_kinds: HashSet::new(),
        }
    }
}

impl RedactionConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        cfg.apply_env_overrides();
        cfg
    }

    pub fn resolve(global: &GlobalConfig, workspace: Option<&WorkspaceConfig>) -> Self {
        let mut cfg = Self::default();
        if let Some(ref file_cfg) = global.redaction {
            cfg.apply_file_config(file_cfg);
        }
        if let Some(file_cfg) = workspace.and_then(|w| w.redaction.as_ref()) {
            cfg.apply_file_config(file_cfg);
        }
        cfg.apply_env_overrides();
        cfg
    }

    pub fn apply_file_config(&mut self, file_cfg: &RedactionFileConfig) {
        if let Some(enabled) = file_cfg.enabled {
            self.enabled = enabled;
        }
        for value in &file_cfg.allow_values {
            let trimmed = value.trim();
            if !trimmed.is_empty() && !self.allow_values.iter().any(|v| v == trimmed) {
                self.allow_values.push(trimmed.to_string());
            }
        }
        for key in &file_cfg.allow_keys {
            let norm = key.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                self.allow_keys.insert(norm);
            }
        }
        for raw_kind in &file_cfg.disabled_kinds {
            if let Some(kind) = RedactionKind::parse(raw_kind) {
                self.disabled_kinds.insert(kind);
            }
        }
    }

    pub fn apply_env_overrides(&mut self) {
        if let Ok(raw) = std::env::var("ELING_REDACT") {
            match raw.trim().to_ascii_lowercase().as_str() {
                "0" | "false" | "off" | "no" => self.enabled = false,
                "1" | "true" | "on" | "yes" => self.enabled = true,
                _ => {}
            }
        }
        if let Ok(raw) = std::env::var("ELING_REDACT_ALLOW") {
            for item in raw.split(',') {
                let trimmed = item.trim();
                if !trimmed.is_empty() && !self.allow_values.iter().any(|v| v == trimmed) {
                    self.allow_values.push(trimmed.to_string());
                }
            }
        }
        if let Ok(raw) = std::env::var("ELING_REDACT_ALLOW_KEYS") {
            for item in raw.split(',') {
                let norm = item.trim().to_ascii_lowercase();
                if !norm.is_empty() {
                    self.allow_keys.insert(norm);
                }
            }
        }
        if let Ok(raw) = std::env::var("ELING_REDACT_DISABLE_KINDS") {
            for item in raw.split(',') {
                if let Some(kind) = RedactionKind::parse(item) {
                    self.disabled_kinds.insert(kind);
                }
            }
        }
    }

    pub fn is_kind_enabled(&self, kind: RedactionKind) -> bool {
        self.enabled && !self.disabled_kinds.contains(&kind)
    }

    pub fn is_value_allowed(&self, value: &str) -> bool {
        self.allow_values
            .iter()
            .any(|allowed| !allowed.is_empty() && (value == allowed || value.contains(allowed)))
    }

    pub fn is_key_allowed(&self, key: &str) -> bool {
        self.allow_keys.contains(&key.trim().to_ascii_lowercase())
    }

    pub fn redact(&self, input: &str) -> RedactionOutcome {
        redact_text_with_config(input, self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RedactionOutcome {
    pub text: String,
    pub total_replacements: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
}

impl RedactionOutcome {
    pub fn unchanged(input: &str) -> Self {
        Self {
            text: input.to_string(),
            total_replacements: 0,
            counts_by_kind: BTreeMap::new(),
        }
    }

    pub fn was_redacted(&self) -> bool {
        self.total_replacements > 0
    }
}

pub fn redact_text(input: &str) -> RedactionOutcome {
    redact_text_with_config(input, &RedactionConfig::default())
}

pub fn redact_text_with_config(input: &str, config: &RedactionConfig) -> RedactionOutcome {
    scanner::scan_and_redact(input, config)
}
