use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;

use crate::core::domain::{sha256_hex, ScopeUri};
use crate::core::error::Result;
use crate::core::redact::RedactionConfig;
use crate::hooks::system_pid_alive;
use crate::http::decision::DecisionConfig;
use crate::http::embedder::{Embedder, EmbedderConfig};
use crate::http::llm::LlmConfig;
use crate::sleep::{ConsolidatorConfig, SleepConsolidator, SleepReport};
use crate::store::MemoryStore;

pub(super) struct ServerState {
    pub(super) db_path: PathBuf,
    pub(super) embedder: Box<dyn Embedder>,
    token_digest: String,
    redaction: RedactionConfig,
    sleep_lock: Mutex<()>,
}

impl ServerState {
    pub(super) fn new(db_path: PathBuf, token: &str, redaction: RedactionConfig) -> Result<Self> {
        let state = Self {
            db_path,
            embedder: EmbedderConfig::from_env(true).build(),
            token_digest: sha256_hex(token),
            redaction,
            sleep_lock: Mutex::new(()),
        };
        state.open_store()?;
        Ok(state)
    }

    pub(super) fn open_store(&self) -> Result<MemoryStore> {
        let mut store = MemoryStore::open(&self.db_path)?;
        store.set_redaction_config(self.redaction.clone());
        Ok(store)
    }

    pub(super) fn is_authorized(&self, authorization: Option<&str>) -> bool {
        let Some((scheme, token)) = authorization.and_then(|raw| raw.trim().split_once(' ')) else {
            return false;
        };
        scheme.eq_ignore_ascii_case("bearer")
            && digests_match(&sha256_hex(token.trim()), &self.token_digest)
    }

    fn try_sleep_guard(&self) -> Option<MutexGuard<'_, ()>> {
        match self.sleep_lock.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub(super) fn run_sleep(&self, config: ConsolidatorConfig) -> Result<SleepReport> {
        let Some(_guard) = self.try_sleep_guard() else {
            return Ok(SleepReport::default());
        };
        let store = self.open_store()?;
        let embedder = EmbedderConfig::from_env_for_sleep().build();
        let llm = LlmConfig::from_env().build();
        let decision = DecisionConfig::from_env().build();
        let consolidator = SleepConsolidator::new(&store, llm.as_ref(), embedder.as_ref(), config)
            .with_decision_client(decision.as_ref());
        consolidator.run_once(std::process::id(), system_pid_alive)
    }

    pub(super) fn spawn_background_sleep(self: &Arc<Self>, scope: ScopeUri) {
        let state = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("eling-sleep".to_string())
            .spawn(move || {
                if let Err(err) = state.run_sleep(ConsolidatorConfig::new(scope, None)) {
                    eprintln!("eling warning: background sleep failed: {err}");
                }
            });
        if let Err(err) = spawned {
            eprintln!("eling warning: failed to start background sleep: {err}");
        }
    }
}

fn digests_match(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}
