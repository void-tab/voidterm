//! `voidterm plugin`: inspect, validate, install, and remove plugin packages.
//!
//! Installation stages a validated package; the app's Settings → Plugins page records approval
//! and enablement. Until then the package cannot start.

use std::process::ExitCode;

use ::plugin::{
    install::{self, InstalledPlugin},
    manifest::PluginManifest,
};

use crate::PluginCommand;

pub fn run(command: PluginCommand) -> ExitCode {
    match command {
        PluginCommand::List => list(),
        PluginCommand::Validate { dir } => validate(&dir),
        PluginCommand::Install { dir } => install(&dir),
        PluginCommand::Remove { id, purge_data } => remove(&id, purge_data),
    }
}

fn list() -> ExitCode {
    let discovery = install::discover(None);
    if discovery.plugins.is_empty() {
        println!("no plugins installed");
    }
    for plugin in &discovery.plugins {
        print_plugin(plugin);
    }
    for problem in &discovery.problems {
        eprintln!("plugin: {}: {}", problem.path.display(), problem.error);
    }
    ExitCode::SUCCESS
}

fn print_plugin(plugin: &InstalledPlugin) {
    let status = if plugin.is_approved() {
        if plugin.state.enabled {
            "enabled"
        } else {
            "approved, disabled"
        }
    } else {
        "approval required"
    };
    let scope = if plugin.project_local {
        "project"
    } else {
        "global"
    };
    println!(
        "{} {} {} [{status}, {scope}]",
        plugin.id, plugin.manifest.name, plugin.manifest.version
    );
    println!("  path: {}", plugin.dir.display());
    let capabilities = plugin
        .manifest
        .capabilities
        .requested()
        .iter()
        .map(|capability| capability.id())
        .collect::<Vec<_>>();
    if !capabilities.is_empty() {
        println!("  capabilities: {}", capabilities.join(", "));
    }
    if !plugin.manifest.tools.is_empty() {
        let tools = plugin
            .manifest
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        println!("  tools: {}", tools.join(", "));
    }
}

fn validate(dir: &std::path::Path) -> ExitCode {
    match PluginManifest::load(dir) {
        Ok(manifest) => {
            println!("{} {} {}", manifest.id, manifest.name, manifest.version);
            let capabilities: Vec<&str> = manifest
                .capabilities
                .requested()
                .iter()
                .map(|capability| capability.id())
                .collect();
            println!("  capabilities: {}", join_or_none(&capabilities));
            let tools: Vec<&str> = manifest.tools.iter().map(|tool| tool.id.as_str()).collect();
            println!("  tools: {}", join_or_none(&tools));
            match manifest.fingerprint(dir) {
                Ok(fingerprint) => println!("  fingerprint: {fingerprint}"),
                Err(error) => {
                    eprintln!("plugin: {error}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("plugin: {}: {error}", dir.display());
            ExitCode::FAILURE
        }
    }
}

fn install(dir: &std::path::Path) -> ExitCode {
    match install::install_global(dir) {
        Ok(plugin) => {
            println!(
                "installed {} {} at {}",
                plugin.id,
                plugin.manifest.version,
                plugin.dir.display()
            );
            match plugin.fingerprint() {
                Some(fingerprint) => println!("fingerprint: {fingerprint}"),
                None => eprintln!("plugin: the package could not be hashed"),
            }
            println!("approval required before the plugin can start");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("plugin: {error}");
            ExitCode::FAILURE
        }
    }
}

fn remove(id: &str, purge_data: bool) -> ExitCode {
    let id = match ::plugin::PluginId::new(id) {
        Ok(id) => id,
        Err(error) => {
            eprintln!("plugin: invalid id: {error}");
            return ExitCode::FAILURE;
        }
    };
    match install::remove_global(&id, purge_data) {
        Ok(()) => {
            println!("removed {id}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("plugin: {error}");
            ExitCode::FAILURE
        }
    }
}

fn join_or_none(values: &[&str]) -> String {
    if values.is_empty() {
        "none".to_owned()
    } else {
        values.join(", ")
    }
}
