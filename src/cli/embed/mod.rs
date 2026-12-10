mod actions;

#[cfg(test)]
mod tests;

use clap::{Subcommand, ValueEnum};

use eling::core::error::Result;

use actions::{
    inspect_embedding, install_embedding, uninstall_embedding, EmbedInstallRequest, EmbedRoots,
};

#[derive(Debug, Subcommand)]
pub(crate) enum EmbedCommands {
    #[command(about = "Configure local or OpenAI-compatible embeddings in ~/.eling/config.json")]
    Install {
        #[arg(value_enum, default_value_t = EmbedProviderArg::Ollama)]
        provider: EmbedProviderArg,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        hf_model: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        api_key: Option<String>,
        #[arg(long)]
        dims: Option<usize>,
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[arg(long)]
        no_pull: bool,
        #[arg(long)]
        json: bool,
    },
    #[command(about = "Show effective embedding configuration, overrides, and local binaries")]
    Status {
        #[arg(long)]
        json: bool,
    },
    #[command(
        visible_aliases = ["disable", "remove"],
        about = "Remove saved embedding configuration and local llama-server launchers"
    )]
    Uninstall {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum EmbedProviderArg {
    #[value(name = "ollama")]
    Ollama,
    #[value(
        name = "llama-server",
        aliases = ["llama", "llama.cpp", "unsloth", "gguf"]
    )]
    LlamaServer,
    #[value(name = "openai-compatible", alias = "openai")]
    OpenAiCompatible,
}

pub(crate) fn handle_embed_command(action: EmbedCommands) -> Result<()> {
    let roots = EmbedRoots::from_env()?;
    match action {
        EmbedCommands::Install {
            provider,
            model,
            hf_model,
            url,
            api_key,
            dims,
            timeout_ms,
            no_pull,
            json,
        } => {
            let request = EmbedInstallRequest {
                provider,
                model,
                hf_model,
                url,
                api_key,
                dims,
                timeout_ms,
                no_pull,
                quiet_subprocess: json,
            };
            let report = install_embedding(&roots, &request)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Configured embedding provider: {} ({})",
                    report.provider, report.model
                );
                println!("  URL:         {}", report.url);
                println!(
                    "  Dimensions:  {}",
                    report
                        .dims
                        .map_or_else(|| "full".to_string(), |d| d.to_string())
                );
                println!("  Timeout:     {} ms", report.timeout_ms);
                println!("  Config:      {}", report.config_path.display());
                if let Some(hf) = &report.hf_model {
                    println!("  HF GGUF:     {hf}");
                }
                for launcher in &report.launcher_paths {
                    println!("  Launcher:    {}", launcher.display());
                }
                if let Some(pulled) = report.model_pulled {
                    println!(
                        "  Ollama Pull: {}",
                        if pulled { "ok" } else { "skipped or failed" }
                    );
                }
                for warning in &report.warnings {
                    eprintln!("eling warning: {warning}");
                }
                for step in &report.next_steps {
                    println!("  Next:        {step}");
                }
            }
            Ok(())
        }
        EmbedCommands::Status { json } => {
            let status = inspect_embedding(&roots);
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                println!("Eling Embedding Status");
                println!(
                    "  Active:      {} (source: {})",
                    status.effective_provider, status.source
                );
                println!("  Model:       {}", status.effective_model);
                println!("  URL:         {}", status.effective_url);
                println!(
                    "  Dimensions:  {}",
                    status
                        .effective_dims
                        .map_or_else(|| "full".to_string(), |d| d.to_string())
                );
                println!("  Timeout:     {} ms", status.effective_timeout_ms);
                println!(
                    "  API Key:     {}",
                    if status.api_key_configured {
                        "set"
                    } else {
                        "not set"
                    }
                );
                println!(
                    "  Config:      {} ({})",
                    status.config_path.display(),
                    if status.saved_in_config {
                        "embed configured"
                    } else {
                        "no embed entry"
                    }
                );
                println!(
                    "  Binaries:    ollama={} | llama-server={}",
                    if status.ollama_available {
                        "found"
                    } else {
                        "missing"
                    },
                    if status.llama_server_available {
                        "found"
                    } else {
                        "missing"
                    }
                );
                if !status.launcher_paths.is_empty() {
                    let rendered: Vec<String> = status
                        .launcher_paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    println!("  Launchers:   {}", rendered.join(", "));
                }
                if !status.env_overrides.is_empty() {
                    println!("  Env Vars:    {}", status.env_overrides.join(", "));
                }
            }
            Ok(())
        }
        EmbedCommands::Uninstall { json } => {
            let report = uninstall_embedding(&roots)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Embedding configuration cleared.");
                println!("  Config:      {}", report.config_path.display());
                println!(
                    "  Removed:     {}",
                    if report.removed_config {
                        "embed entry removed"
                    } else {
                        "no embed entry in config"
                    }
                );
                for launcher in &report.removed_launchers {
                    println!("  Deleted:     {}", launcher.display());
                }
                for warning in &report.warnings {
                    eprintln!("eling warning: {warning}");
                }
            }
            Ok(())
        }
    }
}
