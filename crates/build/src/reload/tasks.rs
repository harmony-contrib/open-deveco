//! Backend task discovery is scoped to the deployed module. Never execute
//! an arbitrary task name read from the workspace's incremental metadata.
use super::*;
use crate::{hot_reload::hvigor_args, hvigor};
use open_deveco_core::SigningConfig;

pub(super) struct Tasks {
    pub hot: &'static str,
    pub package: &'static str,
}

impl Default for Tasks {
    fn default() -> Self {
        Self {
            hot: "HotReloadBuild",
            package: "assembleDevHqf",
        }
    }
}

impl Tasks {
    pub fn load(metadata: &Value) -> Self {
        let mut names = Self::default();
        if metadata["hotTask"] == "hotReloadBuild" {
            names.hot = "hotReloadBuild";
        }
        if metadata["packageTask"] == "assembleHqf" {
            names.package = "assembleHqf";
        }
        names
    }

    pub fn discover(runner: &BuildRunner, req: &BuildRequest, layout: &Layout) -> CoreResult<Self> {
        if req.toolchain.build_backend != BuildBackend::Hvigor {
            return Ok(Self::default());
        }
        let args = hvigor_args(req, "tasks", None)?;
        let report = execute(runner, req, layout, hvigor::wrapper(req)?, args)?;
        if !report.success {
            return Err(failure("Cannot enumerate Hvigor reload tasks"));
        }
        let names: Vec<_> = report
            .logs
            .iter()
            .filter_map(|line| line.split_whitespace().next())
            .map(|token| token.rsplit('@').next().unwrap_or(token))
            .collect();
        let mut tasks = Self::default();
        if !names.contains(&tasks.hot) && names.contains(&"hotReloadBuild") {
            tasks.hot = "hotReloadBuild";
        }
        if !names.contains(&tasks.package) && names.contains(&"assembleHqf") {
            tasks.package = "assembleHqf";
        }
        Ok(tasks)
    }

    pub fn compile(
        &self,
        runner: &BuildRunner,
        req: &BuildRequest,
        layout: &Layout,
    ) -> CoreResult<BuildReport> {
        layout.configured("hotReload", || {
            let (program, args) = match req.toolchain.build_backend {
                BuildBackend::Arkdown => arkdown(req, "hot-reload-compile")?,
                BuildBackend::Hvigor => (
                    hvigor::wrapper(req)?,
                    hvigor_args(req, self.hot, Some("--hot-reload-build"))?,
                ),
            };
            execute(runner, req, layout, program, args)
        })
    }

    pub fn package(
        &self,
        runner: &BuildRunner,
        req: &BuildRequest,
        layout: &Layout,
        changes: &sources::Changes,
        config: &SigningConfig,
        installed: &Path,
    ) -> CoreResult<(PathBuf, bool)> {
        let started = SystemTime::now();
        let mut hot = false;
        let (program, args) = match req.toolchain.build_backend {
            BuildBackend::Arkdown => arkdown(req, "package-quickfix")?,
            BuildBackend::Hvigor => {
                let wrapper = hvigor::wrapper(req)?;
                let mut args = hvigor_args(req, self.package, None)?;
                // DevEco 26 dispatches this specific task/flag pair to the
                // running HotReload worker. A new file needs full resolution.
                hot = changes.hot
                    && self.package == "assembleDevHqf"
                    && args.iter().any(|a| a == "--daemon");
                if hot {
                    args.insert(args.len() - 1, "--hot-compile".into());
                } else if hvigor::vault_profile(req, config) {
                    // The native SignHqf task cannot read our local vault.
                    args = hvigor_args(req, &format!("{}@PackageHqf", layout.target), None)?;
                }
                (wrapper, args)
            }
        };
        let mode = if hot { "hotReload" } else { "coldReload" };
        let report = layout.configured(mode, || execute(runner, req, layout, program, args))?;
        if !report.success {
            return Err(failure("HQF build failed. See Build output"));
        }
        // A packager that ignored removedFiles may still rewrap a previous
        // modules.abc in a fresh HQF. Do not confirm that stale snapshot.
        if changes.deleted_scripts
            && !fresh_file(
                &layout.changes.with_file_name("ets").join("modules.abc"),
                started,
            )
        {
            return Err(failure(
                "No new bytecode for deleted files. Rebuild and deploy the application.",
            ));
        }
        let mut signed = Vec::new();
        let mut unsigned = Vec::new();
        for entry in fs::read_dir(&layout.output).map_err(failure)? {
            let entry = entry.map_err(failure)?;
            let path = entry.path();
            if !fresh_file(&path, started) {
                continue;
            }
            let name = entry.file_name();
            if name.to_string_lossy().ends_with("-signed.hqf") {
                signed.push(path);
            } else if name.to_string_lossy().ends_with("-unsigned.hqf") {
                unsigned.push(path);
            }
        }
        match (signed.as_slice(), unsigned.as_slice()) {
            ([file], []) | ([file], [_]) => Ok((file.clone(), true)),
            ([], [file]) => Ok((file.clone(), false)),
            ([], []) if hot => {
                package_worker_output(runner, req, layout, installed, started).map(|p| (p, false))
            }
            _ => Err(failure("Expected one freshly packaged HQF")),
        }
    }
}

fn arkdown(req: &BuildRequest, task: &str) -> CoreResult<(PathBuf, Vec<String>)> {
    let program =
        BuildRunner::resolve_arkdown(&req.toolchain, &toolchain_env_and_paths(&req.toolchain).1)?;
    let mut args = crate::arkdown::build_args(req)?;
    args.extend(["--action".into(), task.into()]);
    Ok((program, args))
}

fn execute(
    runner: &BuildRunner,
    req: &BuildRequest,
    layout: &Layout,
    program: PathBuf,
    args: Vec<String>,
) -> CoreResult<BuildReport> {
    runner.execute(
        &layout.workspace,
        &req.toolchain,
        vec![(program, args)],
        &req.environment,
    )
}

// --hot-compile can stop at a fresh hot modules.abc. Package that exact
// worker output with the SDK's packer instead of invoking ColdReloadArkTS.
fn package_worker_output(
    runner: &BuildRunner,
    req: &BuildRequest,
    layout: &Layout,
    installed: &Path,
    started: SystemTime,
) -> CoreResult<PathBuf> {
    use std::io::Read;
    let ets = layout.changes.with_file_name("ets");
    let script = ets.join("modules.abc");
    if !fresh_file(&script, started) {
        return Err(failure(
            "Hot Reload generated no fresh bytecode. Run the module again",
        ));
    }
    let mut zip =
        zip::ZipArchive::new(fs::File::open(installed).map_err(failure)?).map_err(failure)?;
    let module: Value = serde_json::from_reader(
        zip.by_name("module.json")
            .map_err(failure)?
            .take(4 * 1024 * 1024),
    )
    .map_err(failure)?;
    if module["module"]["name"] != req.module_name
        || !module["app"]["bundleName"].is_string()
        || !module["app"]["versionCode"].is_number()
    {
        return Err(failure("Installed package has no matching module identity"));
    }
    let dir = tempfile::tempdir_in(&layout.state).map_err(failure)?;
    let payload = dir.path().join("ets");
    fs::create_dir(&payload).map_err(failure)?;
    fs::copy(&script, payload.join("modules.abc")).map_err(failure)?;
    let map = ets.join("sourceMaps.map");
    if fresh_file(&map, started) {
        fs::copy(&map, payload.join("sourceMaps.map")).map_err(failure)?;
    }
    let meta = dir.path().join("patch.json");
    let code = super::patch_version(&layout.workspace)?;
    replace(&meta,&serde_json::to_vec(&json!({
        "app":{"bundleName":module["app"]["bundleName"],"versionCode":module["app"]["versionCode"],
            "versionName":module["app"]["versionName"],"patchVersionCode":code,"patchVersionName":code.to_string()},
        "module":{"name":req.module_name,"type":"patch","deviceTypes":module["module"]["deviceTypes"],"originalModuleHash":""}
    })).map_err(failure)?)?;
    let dirs = toolchain_env_and_paths(&req.toolchain).1;
    let java = crate::runner::resolve_executable(
        None,
        if cfg!(windows) {
            &["java.exe"]
        } else {
            &["java"]
        },
        &dirs,
    )
    .ok_or_else(|| failure("Configure Java to package the hot update"))?;
    let packer = dirs
        .iter()
        .filter(|base| base.ends_with("toolchains"))
        .map(|base| base.join("lib/app_packing_tool.jar"))
        .find(|jar| jar.is_file())
        .ok_or_else(|| failure("SDK app_packing_tool.jar is unavailable"))?;
    let file = layout.output.join(format!(
        "{}-{}-unsigned.hqf",
        req.module_name, layout.target
    ));
    if file.is_symlink() {
        return Err(failure("Linked HQF output"));
    }
    let args = vec![
        "-jar".into(),
        packer.display().to_string(),
        "--mode".into(),
        "hqf".into(),
        "--json-path".into(),
        meta.display().to_string(),
        "--ets-path".into(),
        payload.display().to_string(),
        "--out-path".into(),
        file.display().to_string(),
        "--force".into(),
        "true".into(),
    ];
    if !execute(runner, req, layout, java, args)?.success || !fresh_file(&file, started) {
        return Err(failure("SDK failed to package the hot update"));
    }
    Ok(file)
}
