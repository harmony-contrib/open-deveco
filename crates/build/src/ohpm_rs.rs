//! In-process package manager. No process-wide changes to cwd or environment.
use std::{
    path::Path,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use ohpm_core::{
    config::Config,
    install::{self, InstallOptions, modules::ModuleScope},
    registry::RegistryClient,
};
use open_deveco_core::{BuildReport, CoreError, CoreResult, OhpmDepScope, OhpmOperation};

use crate::{BuildRunner, runner::push_stream_line};

pub(super) fn run(
    runner: &BuildRunner,
    root: &Path,
    op: &OhpmOperation,
    registry: Option<&str>,
) -> CoreResult<BuildReport> {
    if !root.join("oh-package.json5").is_file() {
        return Err(CoreError::InvalidInput(format!(
            "No oh-package.json5 in {}",
            root.display()
        )));
    }
    let start = Instant::now();
    let action = match op {
        OhpmOperation::Update => "update",
        OhpmOperation::Remove { .. } => "uninstall",
        _ => "install",
    };
    let header = format!("[ohpm-core] {action} {}", root.display());
    push_stream_line(&runner.stream_output, header.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| CoreError::ProcessFailed(format!("ohpm-core runtime: {e}")))?;
    let installed = runtime.block_on(async {
        let mut task = std::pin::pin!(execute(root, op, registry, action));
        loop {
            if runner.cancel_flag.load(Ordering::SeqCst) {
                return Err(CoreError::ProcessFailed("ohpm-core cancelled".into()));
            }
            if start.elapsed() >= Duration::from_secs(300) {
                return Err(CoreError::ProcessFailed("ohpm-core timeout".into()));
            }
            if let Ok(outcome) = tokio::time::timeout(Duration::from_millis(100), &mut task).await {
                return outcome
                    .map_err(|e| CoreError::ProcessFailed(format!("ohpm-core {action}: {e}")));
            }
        }
    })?;
    let summary = format!("[ohpm-core] {action} completed, installed {installed}");
    push_stream_line(&runner.stream_output, summary.clone());
    let elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(BuildReport {
        success: true,
        logs: vec![header, summary],
        task_timings: vec![open_deveco_core::BuildTaskTiming {
            task: format!("ohpm-core {action}"),
            elapsed_ms,
            start_ms: Some(0),
            thread: "Main Thread".into(),
            ..Default::default()
        }],
        elapsed_ms,
        ..Default::default()
    })
}

async fn execute(
    root: &Path,
    op: &OhpmOperation,
    registry: Option<&str>,
    action: &str,
) -> ohpm_core::Result<usize> {
    let mut config = Config::new();
    config.load(root, None)?;
    let all = matches!(op, OhpmOperation::InstallAll);
    let mut opts = InstallOptions {
        all,
        prefix: Some(root.into()),
        module_scope: if all {
            ModuleScope::Project
        } else {
            ModuleScope::Package
        },
        registry: registry.map(str::to_owned),
        ..Default::default()
    };
    install::valid_cli_options(action, &opts)?;
    if let Some(url) = registry {
        config.set_cli("registry", url);
    }
    let client = RegistryClient::from_config(&config)?;
    match op {
        OhpmOperation::Update => Ok(install::update(&client, &config, root, &[], &opts)
            .await?
            .installed),
        OhpmOperation::Remove { name } => {
            Ok(
                install::uninstall(&client, &config, root, std::slice::from_ref(name), &opts)
                    .await?
                    .installed,
            )
        }
        _ => {
            let mut args = Vec::new();
            if let OhpmOperation::Add {
                scope,
                name,
                version,
            } = op
            {
                opts.save_prod = *scope == OhpmDepScope::Dependencies;
                opts.save_dev = *scope == OhpmDepScope::DevDependencies;
                opts.save_dynamic = *scope == OhpmDepScope::DynamicDependencies;
                args.push(if version.is_empty() {
                    name.clone()
                } else {
                    format!("{name}@{version}")
                });
            }
            Ok(install::install(&client, &config, root, &args, &opts)
                .await?
                .installed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::BuildService;
    use std::fs;

    #[test]
    fn manages_local_package_in_each_scope_without_a_cli() {
        let runner = BuildRunner::new();
        for scope in OhpmDepScope::ALL {
            let root = crate::tests::temp_workspace("packages");
            fs::create_dir(root.join("lib")).unwrap();
            fs::write(
                root.join("lib/oh-package.json5"),
                r#"{"name":"local-lib","version":"1.0.0"}"#,
            )
            .unwrap();
            let path = root.join("oh-package.json5");
            fs::write(&path, r#"{"name":"entry","version":"1.0.0"}"#).unwrap();
            let call = |op| runner.run_ohpm_rs(&root, &op, None).unwrap();
            let name = "local-lib".to_owned();
            call(OhpmOperation::Add {
                scope,
                name: name.clone(),
                version: "file:./lib".into(),
            });
            let read = || {
                json5::from_str::<serde_json::Value>(&fs::read_to_string(&path).unwrap()).unwrap()
            };
            assert!(read()[scope.json_key()][&name].is_string(), "{}", read());
            call(OhpmOperation::Install);
            call(OhpmOperation::Update);
            call(OhpmOperation::Remove { name: name.clone() });
            assert!(read()[scope.json_key()][&name].is_null());
            fs::remove_dir_all(root).unwrap();
        }
    }
}
