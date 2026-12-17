//! Developer CLI. The temporary registry validates the exact bytes that will ship.
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use open_deveco_plugin::{PluginHost, api::PluginService};

fn run() -> Result<(), String> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let (source, destination) = match args.as_slice() {
        [cmd, path] if cmd == "check" => (path, None),
        [cmd, path, dest] if cmd == "pack" => (path, Some(Path::new(dest))),
        _ => return Err("Usage: ode-plugin check DIR | ode-plugin pack DIR NEW_DIRECTORY".into()),
    };
    let staging = if let Some(dest) = destination {
        if dest.file_name().is_none() || dest.try_exists().map_err(|e| e.to_string())? {
            return Err("Output must be a new directory".into());
        }
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        tempfile::tempdir_in(parent)
    } else {
        tempfile::tempdir()
    }
    .map_err(|e| e.to_string())?;
    let host = PluginHost::open(staging.path().to_owned())?;
    let id = host.install(Path::new(source))?;
    // Validate all contributions even if authorization is needed in the IDE.
    // No command, language server, or Wasm entry point runs during validation.
    host.set_enabled(&id, true)?;
    let catalog = host.catalog();
    println!(
        "{} {}: {} commands, {} languages, {} themes, {} contributions",
        id,
        catalog.plugins[0].version,
        catalog.commands.len(),
        catalog.languages.len(),
        catalog.themes.len(),
        catalog.extensions.len()
    );
    let mut entries = fs::read_dir(staging.path().join("packages")).map_err(|e| e.to_string())?;
    let entry = entries
        .next()
        .ok_or("Missing verified package")?
        .map_err(|e| e.to_string())?;
    println!(
        "SHA-256 {}",
        entry.file_name().to_str().ok_or("Invalid package hash")?
    );
    if let Some(dest) = destination {
        fs::rename(entry.path(), dest).map_err(|e| e.to_string())?;
        println!("Packed {}", dest.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
