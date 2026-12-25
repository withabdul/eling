mod hook;

#[cfg(test)]
mod tests;

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use ureq::Agent;

use crate::core::error::{ElingError, Result};
use crate::http::normalize_base_url;

pub use hook::{run_remote_hook, RemoteHookCall};

pub const SERVER_URL_ENV: &str = "ELING_SERVER_URL";
pub const SERVER_TOKEN_ENV: &str = "ELING_SERVER_TOKEN";

const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct RemoteConfig {
    pub base_url: String,
    pub token: String,
}

impl RemoteConfig {
    pub fn from_env() -> Result<Option<Self>> {
        Self::from_values(
            std::env::var(SERVER_URL_ENV).ok(),
            std::env::var(SERVER_TOKEN_ENV).ok(),
        )
    }

    pub fn from_values(url: Option<String>, token: Option<String>) -> Result<Option<Self>> {
        let Some(url) = non_empty(url) else {
            return Ok(None);
        };
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(ElingError::InvalidInput(format!(
                "{SERVER_URL_ENV} must start with http:// or https://"
            )));
        }
        let Some(token) = non_empty(token) else {
            return Err(ElingError::InvalidInput(format!(
                "{SERVER_TOKEN_ENV} is required when {SERVER_URL_ENV} is set"
            )));
        };
        Ok(Some(Self {
            base_url: normalize_base_url(&url),
            token,
        }))
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty())
}

pub struct RemoteClient {
    agent: Agent,
    base_url: String,
    authorization: String,
}

impl RemoteClient {
    pub fn new(config: &RemoteConfig, timeout: Duration) -> Self {
        let agent_config = Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .max_redirects(0)
            .build();
        Self {
            agent: Agent::new_with_config(agent_config),
            base_url: config.base_url.clone(),
            authorization: format!("Bearer {}", config.token),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn post<T, R>(&self, path: &str, request: &T) -> Result<R>
    where
        T: Serialize,
        R: DeserializeOwned,
    {
        let body = serde_json::to_vec(request)?;
        let mut response = self
            .agent
            .post(format!("{}{path}", self.base_url))
            .header("Authorization", self.authorization.as_str())
            .header("Content-Type", "application/json")
            .send(body.as_slice())
            .map_err(|err| ElingError::Http(format!("eling server request failed: {err}")))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(|err| ElingError::Http(format!("eling server response failed: {err}")))?;
        if !(200..300).contains(&status) {
            return Err(ElingError::Http(format!(
                "eling server returned {status}: {}",
                error_message(&text)
            )));
        }
        Ok(serde_json::from_str(&text)?)
    }
}

fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("error")?.as_str().map(ToString::to_string))
        .unwrap_or_else(|| "unexpected response".to_string())
}
