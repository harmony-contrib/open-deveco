//! Arkdown's initial symbol table and subsequent ArkTS quick-fix build.
use crate::{
    BuildRunner,
    runner::{push_stream_line, toolchain_env_and_paths},
};
use open_deveco_core::{
    BuildReport, BuildRequest, BuildService, BuildTarget, CoreError, CoreResult, SigningProvider,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::SystemTime,
};

fn failure(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

struct Layout {
    config: PathBuf,
    symbols: PathBuf,
    changes: PathBuf,
    output: PathBuf,
    source: PathBuf,
}

impl Layout {
    fn new(req: &BuildRequest) -> CoreResult<Self> {
        let root = req.workspace_root.canonicalize().map_err(failure)?;
        let product = &req.product_name;
        let module = &req.module_name;
        let target = if req.target_name.is_empty() {
            crate::signing::module_target(&root, module, product)?
        } else {
            req.target_name.clone()
        };
        for part in [product, module, &target] {
            if part.is_empty()
                || part.contains(['/', '\\', ':', '@'])
                || matches!(part.as_str(), "." | "..")
            {
                return Err(CoreError::InvalidInput(
                    "Invalid quick fix build target".into(),
                ));
            }
        }
        let dir = req.module_root.clone().unwrap_or_else(|| root.join(module));
        let dir = dir.canonicalize().map_err(failure)?;
        if !dir.starts_with(&root) {
            return Err(failure("Module outside workspace"));
        }
        let build = dir.join("build");
        let base = build.join(product);
        let output = base.join("outputs").join(&target);
        let intermediates = base.join("intermediates");
        let symbols = intermediates.join("loader_out").join(&target).join("ets");
        let patch = intermediates.join("patch").join(&target);
        let config = build.join("config");
        for path in [&patch, &config, &symbols] {
            for p in path.ancestors().take_while(|p| *p != root) {
                if p.is_symlink() {
                    return Err(failure(format!("Linked build directory: {}", p.display())));
                }
            }
            fs::create_dir_all(path).map_err(failure)?;
        }
        Ok(Self {
            config: config.join("buildConfig.json"),
            changes: patch.join("changedFileList.json"),
            symbols,
            output,
            source: dir.join("src/main/ets"),
        })
    }

    // The config is also used by DevEco. Restore its original bytes on both
    // success and failure, and never overwrite a concurrent external edit.
    fn configured<T>(&self, reload: bool, run: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
        let original = match fs::read(&self.config) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(failure(e)),
        };
        let mut config: Value = json5::from_str(
            std::str::from_utf8(original.as_deref().unwrap_or(b"{}")).map_err(failure)?,
        )
        .map_err(failure)?;
        if !config.is_object() {
            return Err(failure("Invalid buildConfig.json"));
        }
        let mode = if reload { "coldReload" } else { "hotReload" };
        config["patchConfig"] = json!({"mode":mode,"enableMap":"true","oldMapFilePath":self.symbols,
            "changedFileList":self.changes,"patchAbcPath":self.changes.with_file_name("ets")});
        let data = serde_json::to_vec(&config).map_err(failure)?;
        replace(&self.config, &data)?;
        let result = run();
        if fs::read(&self.config).map_err(failure)? != data {
            return Err(failure("Concurrent change to Hvigor buildConfig.json"));
        }
        if let Some(bytes) = original {
            replace(&self.config, &bytes)?
        } else {
            fs::remove_file(&self.config).map_err(failure)?;
        }
        result
    }
}

fn replace(path: &Path, data: &[u8]) -> CoreResult<()> {
    if path.is_symlink() {
        return Err(failure("Linked Hvigor configuration file"));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(failure)?;
    tmp.write_all(data).map_err(failure)?;
    tmp.persist(path).map_err(failure)?;
    Ok(())
}

fn action(
    runner: &BuildRunner,
    req: &BuildRequest,
    layout: &Layout,
    reload: bool,
) -> CoreResult<BuildReport> {
    let program =
        BuildRunner::resolve_arkdown(&req.toolchain, &toolchain_env_and_paths(&req.toolchain).1)?;
    let mut patch = req.clone();
    if req.toolchain.build_backend == open_deveco_core::BuildBackend::Hvigor {
        // Only the compatibility build understands Hvigor-specific options.
        patch.extra_args.clear();
    }
    let mut args = crate::arkdown::build_args(&patch)?;
    let task = if reload {
        "package-quickfix"
    } else {
        "hot-reload-compile"
    };
    args.extend(["--action".into(), task.into()]);
    layout.configured(reload, || {
        runner.execute(
            &req.workspace_root,
            &req.toolchain,
            vec![(program, args)],
            &req.environment,
        )
    })
}

pub(super) fn baseline(runner: &BuildRunner, req: &BuildRequest) -> CoreResult<BuildReport> {
    if req.target != Some(BuildTarget::Hap) || req.build_mode != open_deveco_core::BuildMode::Debug
    {
        return runner.run_build(req);
    }
    // A cached package can predate this launch. The HAP timestamp and symbol
    // table must both describe the current source before we can produce a delta.
    let mut fresh = req.clone();
    fresh.toolchain.disable_build_cache = true;
    let mut report = runner.run_build(&fresh)?;
    if !report.success || report.artifact.is_none() {
        return Ok(report);
    }
    let layout = Layout::new(req)?;
    let started = SystemTime::now();
    if req.toolchain.build_backend == open_deveco_core::BuildBackend::Hvigor
        && BuildRunner::resolve_arkdown(&req.toolchain, &toolchain_env_and_paths(&req.toolchain).1)
            .is_err()
    {
        let warning = "[quickfix] Configure Arkdown to compile incremental ArkTS patches.";
        push_stream_line(&runner.stream_output, warning);
        report.logs.push(warning.into());
        return Ok(report);
    }
    let symbols = action(runner, &fresh, &layout, false)?;
    report.append_timings(symbols.task_timings, symbols.elapsed_ms);
    report.logs.extend(symbols.logs);
    report.reload_ready = symbols.success
        && layout
            .symbols
            .join("symbolMap.map")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0 && m.modified().is_ok_and(|t| t >= started));
    if !report.reload_ready {
        let warning = "[quickfix] No new ArkTS symbol table. Apply Changes is unavailable.";
        push_stream_line(&runner.stream_output, warning);
        report.logs.push(warning.into());
    }
    Ok(report)
}

fn changed(root: &Path, dir: &Path, since: SystemTime, files: &mut Vec<String>) -> CoreResult<()> {
    for entry in fs::read_dir(dir).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        let path = entry.path();
        let kind = entry.file_type().map_err(failure)?;
        if kind.is_dir() {
            changed(root, &path, since, files)?
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("ets" | "ts" | "js")
            )
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .map_err(failure)?
                > since
        {
            files.push(
                path.strip_prefix(root)
                    .map_err(failure)?
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    Ok(())
}

fn validate(path: &Path) -> CoreResult<(u64, Option<Vec<u8>>)> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).map_err(failure)?).map_err(failure)?;
    use std::io::Read;
    let manifest: Value = serde_json::from_reader(
        zip.by_name("patch.json")
            .map_err(failure)?
            .take(1024 * 1024),
    )
    .map_err(failure)?;
    let version = manifest["app"]["patchVersionCode"]
        .as_u64()
        .ok_or_else(|| failure("Missing HQF patch version"))?;
    if !zip
        .by_name("ets/modules.abc")
        .is_ok_and(|entry| entry.size() > 0)
    {
        return Err(failure("Arkdown produced an HQF without ArkTS bytecode"));
    }
    match zip.by_name("ets/sourceMaps.map") {
        Ok(entry) => {
            let mut data = Vec::new();
            let max = 32 * 1024 * 1024;
            entry
                .take(max + 1)
                .read_to_end(&mut data)
                .map_err(failure)?;
            if data.len() as u64 > max {
                return Err(failure("HQF source map exceeds 32 MiB"));
            }
            Ok((version, Some(data)))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok((version, None)),
        Err(e) => Err(failure(e)),
    }
}

pub(super) fn patch(
    runner: &BuildRunner,
    req: &BuildRequest,
    installed: &Path,
) -> CoreResult<open_deveco_core::HotReloadPatch> {
    runner.cancel_flag.store(false, Ordering::SeqCst);
    let layout = Layout::new(req)?;
    let output = layout.output.canonicalize().map_err(failure)?;
    let hap = installed.canonicalize().map_err(failure)?;
    if hap.parent() != Some(output.as_path())
        || !output.starts_with(req.workspace_root.canonicalize().map_err(failure)?)
        || hap.extension().is_none_or(|e| e != "hap")
        || !layout.symbols.join("symbolMap.map").is_file()
    {
        return Err(failure("Run the selected HAP with reload support first"));
    }
    let since = fs::metadata(&hap)
        .and_then(|m| m.modified())
        .map_err(failure)?;
    let mut files = Vec::new();
    changed(&layout.source, &layout.source, since, &mut files)?;
    if files.is_empty() {
        return Err(failure("No changed ArkTS files since launch"));
    }
    files.sort();
    let config = runner.product_config(&req.workspace_root, &req.product_name)?;
    let certificate = config
        .certpath
        .as_deref()
        .ok_or_else(|| failure("Missing certpath"))?;
    if runner.verify(&hap)?.certificate.sha256 != runner.certificate(certificate)?.sha256 {
        return Err(failure("Product signer changed since launch. Deploy again"));
    }
    replace(
        &layout.changes,
        json!({"modifiedFiles":files,"removedFiles":[]})
            .to_string()
            .as_bytes(),
    )?;
    let started = SystemTime::now();
    if !action(runner, req, &layout, true)?.success {
        return Err(failure("Arkdown package-quickfix failed. See Build output"));
    }
    let mut candidates = Vec::new();
    for entry in fs::read_dir(output).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        if entry
            .file_name()
            .to_string_lossy()
            .ends_with("-unsigned.hqf")
            && entry.file_type().map_err(failure)?.is_file()
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .map_err(failure)?
                >= started
        {
            candidates.push(entry.path());
        }
    }
    let [file] = candidates.as_slice() else {
        return Err(failure("Expected one freshly packaged HQF"));
    };
    let (version, source_map) = validate(file)?;
    let package = runner
        .sign_artifact(config, file, BuildTarget::Hap)?
        .output_path;
    // package-quickfix leaves version advancement to the signer. Mirror
    // assemble-quickfix only after the local product signer has succeeded.
    advance_version(&req.workspace_root, version)?;
    Ok(open_deveco_core::HotReloadPatch {
        package,
        source_map,
    })
}

fn advance_version(root: &Path, version: u64) -> CoreResult<()> {
    let mut dir = root.to_owned();
    for part in [".hvigor", "outputs", "patch"] {
        dir.push(part);
        if dir.is_symlink() {
            return Err(failure("Linked patch version directory"));
        }
        fs::create_dir_all(&dir).map_err(failure)?;
    }
    let path = dir.join("patch.json");
    if path.is_symlink() {
        return Err(failure("Linked patch version file"));
    }
    let mut doc = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(failure)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(failure(e)),
    };
    if !doc.is_object()
        || doc
            .get("patchVersionCode")
            .is_some_and(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()) != Some(version))
    {
        return Err(failure("Patch version changed during signing"));
    }
    doc["patchVersionCode"] = json!(
        version
            .checked_add(1)
            .ok_or_else(|| failure("Patch version overflow"))?
    );
    replace(&path, doc.to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base_and_incremental_config_restore_existing_files_even_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let req = BuildRequest {
            workspace_root: dir.path().into(),
            product_name: "demo".into(),
            module_name: "entry".into(),
            ..Default::default()
        };
        fs::create_dir_all(dir.path().join("entry")).unwrap();
        let layout = Layout::new(&req).unwrap();
        let original = br#"{"compileConfig":{"other":true}}"#;
        fs::write(&layout.config, original).unwrap();
        for reload in [false, true] {
            let result = layout.configured(reload, || {
                let data: Value =
                    serde_json::from_slice(&fs::read(&layout.config).unwrap()).unwrap();
                assert_eq!(data["compileConfig"]["other"], true);
                assert_eq!(
                    data["patchConfig"]["mode"],
                    if reload { "coldReload" } else { "hotReload" }
                );
                Err::<(), _>(failure("compile error"))
            });
            assert!(result.is_err());
            assert_eq!(fs::read(&layout.config).unwrap(), original);
        }
    }
    #[test]
    fn run_and_patch_use_the_same_nested_module_and_product_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            module_root: Some(root.join("entries/app")),
            module_name: "demo".into(),
            product_name: "phone".into(),
            target_name: "mobile".into(),
            ..Default::default()
        };
        fs::create_dir_all(root.join("entries/app")).unwrap();
        let layout = Layout::new(&req).unwrap();
        assert_eq!(layout.output, crate::parser::output_dir(&req));
        assert_eq!(layout.source, root.join("entries/app/src/main/ets"));
        assert!(!root.join("demo").exists());
        req.module_root = Some(root.parent().unwrap().into());
        assert!(Layout::new(&req).is_err());
        advance_version(&root, 10).unwrap();
        assert!(advance_version(&root, 10).is_err());
        advance_version(&root, 11).unwrap();
    }

    #[test]
    fn manifest_only_is_not_a_patch() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.hqf");
        for abc in [false, true] {
            let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("patch.json", options).unwrap();
            zip.write_all(br#"{"app":{"patchVersionCode":1}}"#).unwrap();
            if abc {
                zip.start_file("ets/modules.abc", options).unwrap();
                zip.write_all(b"abc").unwrap();
            }
            zip.finish().unwrap();
            assert_eq!(validate(&file).is_ok(), abc);
        }
    }
}
