mod actions;
mod hermes_yaml;
mod paths;
mod templates;

#[cfg(test)]
mod tests;

use clap::{Subcommand, ValueEnum};

use eling::core::error::Result;

use actions::{install_harness, uninstall_harness};
use paths::{
    inspect_harness, HarnessKind, InstallRoots, IntegrationActionResult, IntegrationStatus,
};

#[derive(Debug, Subcommand)]
pub(crate) enum IntegrationsCommands {
    List {
        #[arg(long)]
        json: bool,
    },
    Install {
        #[arg(value_enum, required = true, num_args = 1..)]
        targets: Vec<IntegrationTarget>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        no_config: bool,
        #[arg(long)]
        json: bool,
    },
    Uninstall {
        #[arg(value_enum, required = true, num_args = 1..)]
        targets: Vec<IntegrationTarget>,
        #[arg(long)]
        no_config: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum IntegrationTarget {
    Hermes,
    Antigravity,
    Codex,
    Cursor,
    Opencode,
    All,
}

pub(crate) fn handle_integrations_command(action: IntegrationsCommands) -> Result<()> {
    let roots = InstallRoots::from_env()?;
    match action {
        IntegrationsCommands::List { json } => {
            let statuses: Vec<IntegrationStatus> = HarnessKind::ALL
                .into_iter()
                .map(|kind| inspect_harness(&roots, kind))
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&statuses)?);
            } else {
                for item in statuses {
                    let marker = if item.installed { "[x]" } else { "[ ]" };
                    println!(
                        "{marker} {:<12} {} ({})",
                        item.harness,
                        item.path.display(),
                        item.detail
                    );
                }
            }
            Ok(())
        }
        IntegrationsCommands::Install {
            targets,
            force,
            no_config,
            json,
        } => {
            let kinds = expand_targets(&targets);
            let mut results: Vec<IntegrationActionResult> = Vec::with_capacity(kinds.len());
            for kind in kinds {
                results.push(install_harness(&roots, kind, force, no_config)?);
            }
            print_action_results(&results, json)?;
            Ok(())
        }
        IntegrationsCommands::Uninstall {
            targets,
            no_config,
            json,
        } => {
            let kinds = expand_targets(&targets);
            let mut results: Vec<IntegrationActionResult> = Vec::with_capacity(kinds.len());
            for kind in kinds {
                results.push(uninstall_harness(&roots, kind, no_config)?);
            }
            print_action_results(&results, json)?;
            Ok(())
        }
    }
}

fn expand_targets(targets: &[IntegrationTarget]) -> Vec<HarnessKind> {
    let mut kinds = Vec::new();
    for target in targets {
        match target {
            IntegrationTarget::All => {
                for kind in HarnessKind::ALL {
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                }
            }
            IntegrationTarget::Hermes => push_unique(&mut kinds, HarnessKind::Hermes),
            IntegrationTarget::Antigravity => push_unique(&mut kinds, HarnessKind::Antigravity),
            IntegrationTarget::Codex => push_unique(&mut kinds, HarnessKind::Codex),
            IntegrationTarget::Cursor => push_unique(&mut kinds, HarnessKind::Cursor),
            IntegrationTarget::Opencode => push_unique(&mut kinds, HarnessKind::Opencode),
        }
    }
    kinds
}

fn push_unique(list: &mut Vec<HarnessKind>, item: HarnessKind) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn print_action_results(results: &[IntegrationActionResult], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(results)?);
    } else {
        for item in results {
            println!(
                "[{}] {:<12} {} — {}",
                item.status,
                item.harness,
                item.path.display(),
                item.detail
            );
        }
    }
    Ok(())
}
