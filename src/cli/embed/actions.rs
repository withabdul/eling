use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eling::core::config::{
    default_eling_dir, expand_tilde_path, load_global_config, write_global_config, EmbedFileConfig,
    GLOBAL_CONFIG_FILENAME,
};
use eling::core::error::{ElingError, Result};
use eling::http::embedder::EmbedderConfig;

use super::EmbedProviderArg;

pub(super) const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
pub(super) const DEFAULT_OLLAMA_MODEL: &str = "embeddinggemma-2";
pub(super) const DEFAULT_OLLAMA_TIMEOUT_MS: u64 = 250;

pub(super) const DEFAULT_LLAMA_URL: &str = "http://127.0.0.1:8080/v1";
pub(super) const DEFAULT_LLAMA_MODEL: &str = "embeddinggemma-2";
pub(super) const DEFAULT_LLAMA_HF_MODEL: &str = "unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL";
pub(super) const DEFAULT_LLAMA_TIMEOUT_MS: u64 = 300;
pub(super) const DEFAULT_OPENAI_TIMEOUT_MS: u64 = 300;

const EMBED_ENV_VARS: [&str; 7] = [
    "ELING_EMBED_PROVIDER",
    "ELING_EMBED_URL",
    "ELING_EMBED_MODEL",
    "ELING_EMBED_API_KEY",
    "ELING_EMBED_DIMS",
    "ELING_EMBED_TIMEOUT_MS",
    "ELING_SLEEP_EMBED_TIMEOUT_MS",
];

#[derive(Debug, Clone)]
pub(super) struct EmbedRoots {
    pub(super) eling_dir: PathBuf,
}

impl EmbedRoots {
    pub(super) fn from_env() -> Result<Self> {
        let eling_dir = std::env::var_os("ELING_INSTALL_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .map(|p| expand_tilde_path(&p))
            .or_else(default_eling_dir)
            .ok_or_else(|| {
                ElingError::InvalidInput("unable to resolve ~/.eling directory".to_string())
            })?;
        Ok(Self { eling_dir })
    }

    pub(super) fn config_path(&self) -> PathBuf {
        self.eling_dir.join(GLOBAL_CONFIG_FILENAME)
    }

    pub(super) fn bin_dir(&self) -> PathBuf {
        self.eling_dir.join("bin")
    }
}

#[derive(Debug, Clone)]
pub(super) struct EmbedInstallRequest {
    pub(super) provider: EmbedProviderArg,
    pub(super) model: Option<String>,
    pub(super) hf_model: Option<String>,
    pub(super) url: Option<String>,
    pub(super) api_key: Option<String>,
    pub(super) dims: Option<usize>,
    pub(super) timeout_ms: Option<u64>,
    pub(super) no_pull: bool,
    pub(super) quiet_subprocess: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EmbedInstallReport {
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) url: String,
    pub(super) dims: Option<usize>,
    pub(super) timeout_ms: u64,
    pub(super) config_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hf_model: Option<String>,
    pub(super) launcher_paths: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) model_pulled: Option<bool>,
    pub(super) warnings: Vec<String>,
    pub(super) next_steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EmbedStatusReport {
    pub(super) effective_provider: String,
    pub(super) effective_model: String,
    pub(super) effective_url: String,
    pub(super) effective_dims: Option<usize>,
    pub(super) effective_timeout_ms: u64,
    pub(super) api_key_configured: bool,
    pub(super) source: String,
    pub(super) config_path: PathBuf,
    pub(super) saved_in_config: bool,
    pub(super) saved_embed: Option<EmbedFileConfig>,
    pub(super) env_overrides: Vec<String>,
    pub(super) ollama_available: bool,
    pub(super) llama_server_available: bool,
    pub(super) launcher_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EmbedUninstallReport {
    pub(super) config_path: PathBuf,
    pub(super) removed_config: bool,
    pub(super) removed_launchers: Vec<PathBuf>,
    pub(super) warnings: Vec<String>,
}

pub(super) fn install_embedding(
    roots: &EmbedRoots,
    request: &EmbedInstallRequest,
) -> Result<EmbedInstallReport> {
    if let Some(dims) = request.dims {
        if dims == 0 {
            return Err(ElingError::InvalidInput(
                "--dims must be greater than 0".to_string(),
            ));
        }
    }
    if let Some(timeout) = request.timeout_ms {
        if timeout == 0 {
            return Err(ElingError::InvalidInput(
                "--timeout-ms must be greater than 0".to_string(),
            ));
        }
    }

    let mut warnings = Vec::new();
    let mut next_steps = Vec::new();
    let mut launcher_paths = Vec::new();
    let mut model_pulled = None;

    let embed_cfg = match request.provider {
        EmbedProviderArg::Ollama => {
            let model = clean_opt(request.model.as_deref())
                .unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.to_string());
            let url =
                clean_opt(request.url.as_deref()).unwrap_or_else(|| DEFAULT_OLLAMA_URL.to_string());
            let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_OLLAMA_TIMEOUT_MS);

            if !request.no_pull {
                if command_exists("ollama") {
                    let pulled = run_ollama_pull(&model, request.quiet_subprocess);
                    if !pulled {
                        warnings.push(format!(
                            "Failed to pull '{model}'. Ensure Ollama daemon is running and retry: ollama pull {model}"
                        ));
                    }
                    model_pulled = Some(pulled);
                } else {
                    warnings.push(ollama_missing_hint(&model));
                    model_pulled = Some(false);
                }
            } else {
                model_pulled = Some(false);
            }

            next_steps.push(
                "Run 'eling sleep --json' once Ollama is running to backfill vectors.".to_string(),
            );

            EmbedFileConfig {
                provider: Some("ollama".to_string()),
                url: Some(url),
                model: Some(model),
                api_key: clean_opt(request.api_key.as_deref()),
                dims: request.dims,
                timeout_ms: Some(timeout_ms),
                sleep_timeout_ms: None,
                hf_model: None,
            }
        }
        EmbedProviderArg::LlamaServer => {
            let (hf_model, model) =
                resolve_llama_models(request.hf_model.as_deref(), request.model.as_deref())?;
            let url =
                clean_opt(request.url.as_deref()).unwrap_or_else(|| DEFAULT_LLAMA_URL.to_string());
            let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_LLAMA_TIMEOUT_MS);
            let (host, port) = extract_host_port(&url);

            launcher_paths = write_llama_launchers(&roots.bin_dir(), &hf_model, &host, port)?;
            if !command_exists("llama-server") {
                warnings.push(llama_missing_hint());
            } else {
                next_steps.push(
                    "Start the local server with 'eling-embed-server' (ensure ~/.eling/bin is on PATH)."
                        .to_string(),
                );
            }
            next_steps.push(
                "Run 'eling sleep --json' once your embedding server is running to backfill vectors."
                    .to_string(),
            );

            EmbedFileConfig {
                provider: Some("openai-compatible".to_string()),
                url: Some(url),
                model: Some(model),
                api_key: clean_opt(request.api_key.as_deref()),
                dims: request.dims,
                timeout_ms: Some(timeout_ms),
                sleep_timeout_ms: None,
                hf_model: Some(hf_model),
            }
        }
        EmbedProviderArg::OpenAiCompatible => {
            let url = clean_opt(request.url.as_deref()).ok_or_else(|| {
                ElingError::InvalidInput(
                    "--url is required for openai-compatible provider (e.g. --url http://127.0.0.1:8080/v1)"
                        .to_string(),
                )
            })?;
            let model = clean_opt(request.model.as_deref())
                .unwrap_or_else(|| DEFAULT_LLAMA_MODEL.to_string());
            let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_OPENAI_TIMEOUT_MS);

            next_steps.push(
                "Run 'eling sleep --json' to backfill vectors with your configured endpoint."
                    .to_string(),
            );

            EmbedFileConfig {
                provider: Some("openai-compatible".to_string()),
                url: Some(url),
                model: Some(model),
                api_key: clean_opt(request.api_key.as_deref()),
                dims: request.dims,
                timeout_ms: Some(timeout_ms),
                sleep_timeout_ms: None,
                hf_model: None,
            }
        }
    };

    let config_path = roots.config_path();
    let mut global = load_global_config(Some(&config_path));
    global.embed = Some(embed_cfg.clone());
    let written_path = write_global_config(Some(&config_path), &global)?;

    let env_overrides = active_embed_env_vars();
    if !env_overrides.is_empty() {
        warnings.push(format!(
            "Environment variables currently override config.json: {}",
            env_overrides.join(", ")
        ));
    }

    Ok(EmbedInstallReport {
        provider: embed_cfg.provider.unwrap_or_else(|| "none".to_string()),
        model: embed_cfg
            .model
            .unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.to_string()),
        url: embed_cfg
            .url
            .unwrap_or_else(|| DEFAULT_OLLAMA_URL.to_string()),
        dims: embed_cfg.dims,
        timeout_ms: embed_cfg.timeout_ms.unwrap_or(DEFAULT_OLLAMA_TIMEOUT_MS),
        config_path: written_path,
        hf_model: embed_cfg.hf_model,
        launcher_paths,
        model_pulled,
        warnings,
        next_steps,
    })
}

pub(super) fn inspect_embedding(roots: &EmbedRoots) -> EmbedStatusReport {
    let config_path = roots.config_path();
    let global = load_global_config(Some(&config_path));
    let saved_embed = global.embed.clone();
    let effective = EmbedderConfig::from_env_with_file(saved_embed.as_ref(), true);
    let env_overrides = active_embed_env_vars();
    let source = if env_var_non_empty("ELING_EMBED_PROVIDER") {
        "env".to_string()
    } else if saved_embed
        .as_ref()
        .and_then(|c| clean_opt(c.provider.as_deref()))
        .is_some()
    {
        "config".to_string()
    } else {
        "none".to_string()
    };

    EmbedStatusReport {
        effective_provider: effective.provider,
        effective_model: effective.model,
        effective_url: effective.base_url,
        effective_dims: effective.target_dims,
        effective_timeout_ms: effective.timeout_ms,
        api_key_configured: effective.api_key.is_some(),
        source,
        config_path,
        saved_in_config: saved_embed.is_some(),
        saved_embed: saved_embed.map(redact_api_key),
        env_overrides,
        ollama_available: command_exists("ollama"),
        llama_server_available: command_exists("llama-server"),
        launcher_paths: existing_launchers(&roots.bin_dir()),
    }
}

pub(super) fn uninstall_embedding(roots: &EmbedRoots) -> Result<EmbedUninstallReport> {
    let config_path = roots.config_path();
    let mut global = load_global_config(Some(&config_path));
    let removed_config = global.embed.take().is_some();
    if removed_config {
        write_global_config(Some(&config_path), &global)?;
    }

    let mut removed_launchers = Vec::new();
    for path in existing_launchers(&roots.bin_dir()) {
        fs::remove_file(&path)?;
        removed_launchers.push(path);
    }

    let mut warnings = Vec::new();
    let env_overrides = active_embed_env_vars();
    if !env_overrides.is_empty() {
        warnings.push(format!(
            "Environment variables still active in this shell: {}. Unset them or remove them from your shell profile / User env.",
            env_overrides.join(", ")
        ));
    }

    Ok(EmbedUninstallReport {
        config_path,
        removed_config,
        removed_launchers,
        warnings,
    })
}

fn redact_api_key(mut cfg: EmbedFileConfig) -> EmbedFileConfig {
    if cfg.api_key.is_some() {
        cfg.api_key = Some("[REDACTED]".to_string());
    }
    cfg
}

fn clean_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn resolve_llama_models(
    explicit_hf: Option<&str>,
    explicit_model: Option<&str>,
) -> Result<(String, String)> {
    let cleaned_hf = clean_opt(explicit_hf);
    let cleaned_model = clean_opt(explicit_model);

    let (hf_model, model) = match (cleaned_hf, cleaned_model) {
        (Some(hf), Some(m)) => (hf, m),
        (Some(hf), None) => (hf, DEFAULT_LLAMA_MODEL.to_string()),
        (None, Some(m)) if m.contains('/') || m.contains(':') => {
            (m, DEFAULT_LLAMA_MODEL.to_string())
        }
        (None, Some(m)) => (DEFAULT_LLAMA_HF_MODEL.to_string(), m),
        (None, None) => (
            DEFAULT_LLAMA_HF_MODEL.to_string(),
            DEFAULT_LLAMA_MODEL.to_string(),
        ),
    };

    validate_launcher_arg(&hf_model, "hf_model")?;
    Ok((hf_model, model))
}

fn validate_launcher_arg(value: &str, field: &str) -> Result<()> {
    let invalid = value.chars().any(|ch| {
        ch.is_control()
            || matches!(
                ch,
                '"' | '\'' | '`' | '$' | ';' | '&' | '|' | '<' | '>' | '%' | '!'
            )
    });
    if invalid {
        return Err(ElingError::InvalidInput(format!(
            "{field} contains unsafe shell characters: {value}"
        )));
    }
    Ok(())
}

pub(super) fn extract_host_port(url: &str) -> (String, u16) {
    let without_scheme = url
        .trim()
        .strip_prefix("http://")
        .or_else(|| url.trim().strip_prefix("https://"))
        .unwrap_or(url.trim());
    let authority = without_scheme.split('/').next().unwrap_or("");
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if !host.is_empty() && !host.contains([' ', '"', '\'', ';', '&', '|']) {
            if let Ok(port) = port_str.parse::<u16>() {
                return (host.to_string(), port);
            }
        }
    }
    ("127.0.0.1".to_string(), 8080)
}

fn write_llama_launchers(
    bin_dir: &Path,
    hf_model: &str,
    host: &str,
    port: u16,
) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(bin_dir)?;
    let mut created = Vec::new();

    #[cfg(windows)]
    {
        let ps_path = bin_dir.join("eling-embed-server.ps1");
        let cmd_path = bin_dir.join("eling-embed-server.cmd");
        let ps_content = format!(
            "& llama-server -hf \"{hf_model}\" --no-mmproj --embeddings --host {host} --port {port} -c 8192 -b 8192 -ub 8192 @args\r\n"
        );
        let cmd_content = format!(
            "@echo off\r\nllama-server -hf \"{hf_model}\" --no-mmproj --embeddings --host {host} --port {port} -c 8192 -b 8192 -ub 8192 %*\r\n"
        );
        fs::write(&ps_path, ps_content)?;
        fs::write(&cmd_path, cmd_content)?;
        created.push(ps_path);
        created.push(cmd_path);
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;

        let sh_path = bin_dir.join("eling-embed-server");
        let sh_content = format!(
            "#!/usr/bin/env sh\nset -eu\nexec llama-server -hf \"{hf_model}\" --no-mmproj --embeddings --host {host} --port {port} -c 8192 -b 8192 -ub 8192 \"$@\"\n"
        );
        fs::write(&sh_path, sh_content)?;
        let mut perms = fs::metadata(&sh_path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&sh_path, perms)?;
        created.push(sh_path);
    }

    Ok(created)
}

fn existing_launchers(bin_dir: &Path) -> Vec<PathBuf> {
    let candidates = [
        "eling-embed-server",
        "eling-embed-server.ps1",
        "eling-embed-server.cmd",
    ];
    candidates
        .into_iter()
        .map(|name| bin_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

fn env_var_non_empty(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
}

fn active_embed_env_vars() -> Vec<String> {
    EMBED_ENV_VARS
        .into_iter()
        .filter(|name| env_var_non_empty(name))
        .map(ToOwned::to_owned)
        .collect()
}

fn command_exists(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .collect()
    } else {
        vec![String::new()]
    };

    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let direct = dir.join(binary);
        if direct.is_file() {
            return true;
        }
        if cfg!(windows) {
            for ext in &exts {
                let candidate = dir.join(format!("{binary}{ext}"));
                if candidate.is_file() {
                    return true;
                }
            }
        }
    }
    false
}

fn run_ollama_pull(model: &str, quiet: bool) -> bool {
    let mut cmd = Command::new("ollama");
    cmd.args(["pull", model]);
    if quiet {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }
    cmd.status().map(|status| status.success()).unwrap_or(false)
}

fn ollama_missing_hint(model: &str) -> String {
    if cfg!(windows) {
        format!(
            "ollama not found. Install from https://ollama.com/download (or: winget install Ollama.Ollama), then run: ollama pull {model}"
        )
    } else {
        format!(
            "ollama not found. Install from https://ollama.com/download (or: curl -fsSL https://ollama.com/install.sh | sh), then run: ollama pull {model}"
        )
    }
}

fn llama_missing_hint() -> String {
    if cfg!(windows) {
        "llama-server not found. Install llama.cpp (e.g. winget install ggml.llamacpp), then run: eling-embed-server".to_string()
    } else {
        "llama-server not found. Install llama.cpp (e.g. brew install llama.cpp), then run: eling-embed-server".to_string()
    }
}
