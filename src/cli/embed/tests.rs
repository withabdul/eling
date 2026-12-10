use tempfile::tempdir;

use eling::core::config::{load_global_config, write_global_config, GlobalConfig};

use super::actions::{
    extract_host_port, inspect_embedding, install_embedding, resolve_llama_models,
    uninstall_embedding, EmbedInstallRequest, EmbedRoots, DEFAULT_LLAMA_HF_MODEL,
    DEFAULT_LLAMA_MODEL, DEFAULT_LLAMA_URL, DEFAULT_OLLAMA_MODEL, DEFAULT_OLLAMA_URL,
};
use super::EmbedProviderArg;

#[test]
fn install_ollama_writes_config_and_preserves_other_fields() {
    let dir = tempdir().expect("tempdir");
    let roots = EmbedRoots {
        eling_dir: dir.path().to_path_buf(),
    };
    write_global_config(
        Some(&roots.config_path()),
        &GlobalConfig {
            default_author: Some("abdul".to_string()),
            default_space: Some("work".to_string()),
            ..GlobalConfig::default()
        },
    )
    .expect("seed config");

    let report = install_embedding(
        &roots,
        &EmbedInstallRequest {
            provider: EmbedProviderArg::Ollama,
            model: None,
            hf_model: None,
            url: None,
            api_key: None,
            dims: Some(512),
            timeout_ms: None,
            no_pull: true,
            quiet_subprocess: true,
        },
    )
    .expect("install ollama");

    assert_eq!(report.provider, "ollama");
    assert_eq!(report.model, DEFAULT_OLLAMA_MODEL);
    assert_eq!(report.url, DEFAULT_OLLAMA_URL);
    assert_eq!(report.dims, Some(512));

    let reloaded = load_global_config(Some(&roots.config_path()));
    assert_eq!(reloaded.default_author.as_deref(), Some("abdul"));
    assert_eq!(reloaded.default_space.as_deref(), Some("work"));
    let embed = reloaded.embed.expect("embed config saved");
    assert_eq!(embed.provider.as_deref(), Some("ollama"));
    assert_eq!(embed.dims, Some(512));
}

#[test]
fn install_and_uninstall_llama_server_manages_launchers() {
    let dir = tempdir().expect("tempdir");
    let roots = EmbedRoots {
        eling_dir: dir.path().to_path_buf(),
    };

    let report = install_embedding(
        &roots,
        &EmbedInstallRequest {
            provider: EmbedProviderArg::LlamaServer,
            model: Some("unsloth/embeddinggemma-2-GGUF:UD-Q8_K_XL".to_string()),
            hf_model: None,
            url: Some("http://127.0.0.1:8090/v1".to_string()),
            api_key: None,
            dims: None,
            timeout_ms: None,
            no_pull: true,
            quiet_subprocess: true,
        },
    )
    .expect("install llama-server");

    assert_eq!(report.provider, "openai-compatible");
    assert_eq!(report.model, DEFAULT_LLAMA_MODEL);
    assert_eq!(report.url, "http://127.0.0.1:8090/v1");
    assert_eq!(
        report.hf_model.as_deref(),
        Some("unsloth/embeddinggemma-2-GGUF:UD-Q8_K_XL")
    );
    assert!(!report.launcher_paths.is_empty());
    for launcher in &report.launcher_paths {
        assert!(launcher.is_file());
        let text = std::fs::read_to_string(launcher).expect("read launcher");
        assert!(text.contains("--port 8090"));
        assert!(text.contains("unsloth/embeddinggemma-2-GGUF:UD-Q8_K_XL"));
    }

    let status = inspect_embedding(&roots);
    assert!(status.saved_in_config);
    assert!(!status.launcher_paths.is_empty());

    let removed = uninstall_embedding(&roots).expect("uninstall");
    assert!(removed.removed_config);
    assert_eq!(removed.removed_launchers.len(), report.launcher_paths.len());
    for launcher in &report.launcher_paths {
        assert!(!launcher.exists());
    }
    assert!(load_global_config(Some(&roots.config_path()))
        .embed
        .is_none());
}

#[test]
fn install_openai_compatible_requires_url_and_redacts_key_in_status() {
    let dir = tempdir().expect("tempdir");
    let roots = EmbedRoots {
        eling_dir: dir.path().to_path_buf(),
    };

    let err = install_embedding(
        &roots,
        &EmbedInstallRequest {
            provider: EmbedProviderArg::OpenAiCompatible,
            model: Some("text-embedding-3-small".to_string()),
            hf_model: None,
            url: None,
            api_key: None,
            dims: None,
            timeout_ms: None,
            no_pull: true,
            quiet_subprocess: true,
        },
    )
    .expect_err("url required");
    assert!(err.to_string().contains("--url is required"));

    install_embedding(
        &roots,
        &EmbedInstallRequest {
            provider: EmbedProviderArg::OpenAiCompatible,
            model: Some("text-embedding-3-small".to_string()),
            hf_model: None,
            url: Some("https://api.openai.com/v1".to_string()),
            api_key: Some("sk-test-secret".to_string()),
            dims: Some(256),
            timeout_ms: Some(1200),
            no_pull: true,
            quiet_subprocess: true,
        },
    )
    .expect("install openai-compatible");

    let status = inspect_embedding(&roots);
    assert_eq!(
        status
            .saved_embed
            .as_ref()
            .and_then(|e| e.api_key.as_deref()),
        Some("[REDACTED]")
    );
}

#[test]
fn resolve_llama_models_and_extract_host_port_work() {
    assert_eq!(
        resolve_llama_models(None, None).expect("defaults"),
        (
            DEFAULT_LLAMA_HF_MODEL.to_string(),
            DEFAULT_LLAMA_MODEL.to_string()
        )
    );
    assert_eq!(
        resolve_llama_models(None, Some("custom-model")).expect("model override"),
        (
            DEFAULT_LLAMA_HF_MODEL.to_string(),
            "custom-model".to_string()
        )
    );
    assert!(resolve_llama_models(Some("bad;rm -rf /"), None).is_err());
    assert_eq!(
        extract_host_port(DEFAULT_LLAMA_URL),
        ("127.0.0.1".to_string(), 8080)
    );
    assert_eq!(
        extract_host_port("http://0.0.0.0:9001/v1"),
        ("0.0.0.0".to_string(), 9001)
    );
}
