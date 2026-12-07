pub mod decision;
pub mod embedder;
pub mod llm;

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

use std::time::Duration;
use ureq::Agent;

pub(crate) fn build_agent(timeout_ms: u64, min_timeout_ms: u64) -> Agent {
    let config = Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(timeout_ms.max(min_timeout_ms))))
        .build();
    Agent::new_with_config(config)
}

pub(crate) fn normalize_base_url(base_url: &str) -> String {
    base_url.trim_end_matches('/').to_string()
}
