//! Module-scoped symbols and confirmed hot-reload watermarks for Arkdown and Hvigor.
mod sources;
mod tasks;
use crate::{
    BuildRunner,
    runner::{push_stream_line, toolchain_env_and_paths},
};
use open_deveco_core::{
    BuildBackend, BuildReport, BuildRequest, BuildService, BuildTarget, CoreError, CoreResult,
    HotReloadPatch, SigningProvider,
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

pub(super) struct Layout {
    workspace: PathBuf,
    module: PathBuf,
    target: String,
    state: PathBuf,
    pub(super) config: PathBuf,
    symbols: PathBuf,
    changes: PathBuf,
    output: PathBuf,
    source: PathBuf,
}

impl Layout {
    pub(super) fn new(req: &BuildRequest) -> CoreResult<Self> {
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
        let state = base.join("open-deveco").join(&target);
        for path in [&patch.join("ets"), &config, &symbols, &state] {
            for p in path.ancestors().take_while(|p| *p != root) {
                if p.is_symlink() {
                    return Err(failure(format!("Linked build directory: {}", p.display())));
                }
            }
            fs::create_dir_all(path).map_err(failure)?;
        }
        Ok(Self {
            workspace: root,
            module: dir.clone(),
            state,
            target,
            config: config.join("buildConfig.json"),
            changes: patch.join("changedFileList.json"),
            symbols,
            output,
            source: dir.join("src/main/ets"),
        })
    }

    pub(super) fn patch_config(&self, mode: &str) -> Value {
        json!({"mode":mode,"enableMap":"true","oldMapFilePath":self.symbols,
            "changedFileList":self.changes,"patchAbcPath":self.changes.with_file_name("ets")})
    }

    fn read(&self, file: &str) -> CoreResult<Option<Value>> {
        let path = self.state.join(file);
        if path.is_symlink() {
            return Err(failure("Linked reload metadata"));
        }
        match fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).map_err(failure)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(failure(e)),
        }
    }

    fn save(&self, file: &str, document: &Value) -> CoreResult<()> {
        replace(
            &self.state.join(file),
            &serde_json::to_vec(document).map_err(failure)?,
        )
    }

    // The config is also used by DevEco. Restore its original bytes on both
    // success and failure, and never overwrite a concurrent external edit.
    fn configured<T>(&self, mode: &str, run: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
        if self.config.is_symlink() {
            return Err(failure("Linked reload configuration"));
        }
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
        config["patchConfig"] = self.patch_config(mode);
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

const BASE: &str = "deployment.json";
const PENDING: &str = "pending.json";

fn symbol_file(layout: &Layout) -> PathBuf {
    layout.symbols.join("symbolMap.map")
}

fn fresh_file(file: &Path, since: SystemTime) -> bool {
    file.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0 && m.modified().is_ok_and(|t| t >= since))
}

/// Keep the regular build cache. An unchanged package can reuse its verified
/// symbol table, and some toolchains emit one during the regular assembly.
pub(super) fn baseline(runner: &BuildRunner, req: &BuildRequest) -> CoreResult<BuildReport> {
    if !crate::hot_reload::supported(req) {
        return runner.run_build(req);
    }
    runner.cancel_flag.store(false, Ordering::SeqCst);
    let layout = Layout::new(req)?;
    let before = sources::scan(&layout, req, &runner.cancel_flag)?;
    let started = SystemTime::now();
    let mut report = runner.run_build(req)?;
    if !report.success || report.artifact.is_none() {
        return Ok(report);
    }
    // Clean/rebuild can remove all the working directories.
    let layout = Layout::new(req)?;
    let artifact = report.artifact.as_ref().unwrap().output_path.clone();
    let package = sources::digest(&artifact, &runner.cancel_flag)?;
    let backend = format!("{:?}", req.toolchain.build_backend);
    let file = symbol_file(&layout);
    let prior = layout.read(BASE)?;
    let reused = !req.toolchain.disable_build_cache
        && prior.as_ref().is_some_and(|old| {
            old["backend"] == backend
                && old["package"] == package
                && old["baseline"] == before
                && sources::digest(&file, &runner.cancel_flag)
                    .is_ok_and(|hash| old["symbols"] == hash)
        });
    let mut tasks = tasks::Tasks::default();
    let mut ready = fresh_file(&file, started);
    if reused {
        tasks = tasks::Tasks::load(&prior.unwrap());
        ready = true;
    } else if !ready {
        tasks = tasks::Tasks::discover(runner, req, &layout)?;
        let start = SystemTime::now();
        let symbols = tasks.compile(runner, req, &layout)?;
        report.append_timings(symbols.task_timings, symbols.elapsed_ms);
        report.logs.extend(symbols.logs);
        ready = symbols.success && fresh_file(&file, start);
    }
    if ready && sources::scan(&layout, req, &runner.cancel_flag)? == before {
        let hash = sources::digest(&file, &runner.cancel_flag)?;
        layout.save(
            BASE,
            &json!({
                "backend":backend, "package":package,"symbols":hash,
                "baseline":before,"current":before,
                "hotTask":tasks.hot,"packageTask":tasks.package,
                "generation":uuid::Uuid::new_v4().to_string()
            }),
        )?;
        report.reload_ready = true;
    } else {
        let warning = "[quickfix] Sources changed during launch or no current ArkTS symbol table was produced. Run again to enable Apply Changes.";
        push_stream_line(&runner.stream_output, warning);
        report.logs.push(warning.into());
    }
    Ok(report)
}

fn validate(
    path: &Path,
    module: &str,
    scripts: bool,
    resources: bool,
) -> CoreResult<(u64, Option<Vec<u8>>)> {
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
    if manifest["module"]["name"]
        .as_str()
        .is_some_and(|name| name != module)
    {
        return Err(failure("HQF belongs to a different module"));
    }
    let missing_abc = scripts
        && !zip
            .by_name("ets/modules.abc")
            .is_ok_and(|entry| entry.size() > 0);
    let missing_resources = resources
        && !(0..zip.len()).any(|i| {
            zip.by_index(i).is_ok_and(|item| {
                item.is_file()
                    && item.name().is_ok_and(|name| {
                        name.starts_with("resources/")
                            || (name == "resources.index" && item.size() > 0)
                    })
            })
        });
    if missing_abc || missing_resources {
        return Err(failure(
            "HQF contains no applicable payload. Rebuild and deploy the application.",
        ));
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
) -> CoreResult<HotReloadPatch> {
    update(runner, req, installed)?.ok_or_else(|| failure("No changes since the last deployment"))
}

pub(super) fn update(
    runner: &BuildRunner,
    req: &BuildRequest,
    installed: &Path,
) -> CoreResult<Option<HotReloadPatch>> {
    runner.cancel_flag.store(false, Ordering::SeqCst);
    if !crate::hot_reload::supported(req) {
        return Err(failure("Expected a debug HAP or HSP"));
    }
    let layout = Layout::new(req)?;
    let output = layout.output.canonicalize().map_err(failure)?;
    let base_package = installed.canonicalize().map_err(failure)?;
    if base_package.parent() != Some(output.as_path())
        || output != layout.output
        || base_package
            .extension()
            .is_none_or(|e| e != req.target.unwrap_or_default().as_str())
    {
        return Err(failure("Run the selected module with reload support first"));
    }
    let base = layout
        .read(BASE)?
        .ok_or_else(|| failure("Run the selected module with reload support first"))?;
    if base["backend"] != format!("{:?}", req.toolchain.build_backend)
        || base["package"] != sources::digest(&base_package, &runner.cancel_flag)?
        || base["symbols"] != sources::digest(&symbol_file(&layout), &runner.cancel_flag)?
    {
        return Err(failure(
            "The installed package or symbol table changed. Deploy again",
        ));
    }
    let current = sources::scan(&layout, req, &runner.cancel_flag)?;
    let Some(changes) = sources::compare(&layout, &base["current"], &current)? else {
        return Ok(None);
    };
    let config = runner.product_config(&req.workspace_root, &req.product_name)?;
    let certificate = config
        .certpath
        .as_deref()
        .ok_or_else(|| failure("Missing certpath"))?;
    let identity = runner.certificate(certificate)?.sha256;
    if runner.verify(&base_package)?.certificate.sha256 != identity {
        return Err(failure("Product signer changed since launch. Deploy again"));
    }
    replace(
        &layout.changes,
        &serde_json::to_vec(&changes.list).map_err(failure)?,
    )?;
    let tasks = tasks::Tasks::load(&base);
    let (file, signed) = tasks.package(runner, req, &layout, &changes, &config, &base_package)?;
    let (version, source_map) =
        validate(&file, &req.module_name, changes.scripts, changes.resources)?;
    if current != sources::scan(&layout, req, &runner.cancel_flag)? {
        return Err(failure(
            "Sources changed during reload. Apply changes again",
        ));
    }
    let package = if signed {
        file
    } else {
        runner
            .sign_artifact(config, &file, BuildTarget::Hap)?
            .output_path
    };
    if runner.verify(&package)?.certificate.sha256 != identity {
        return Err(failure("HQF signer differs from the installed package"));
    }
    if !signed {
        advance_version(&layout.workspace, version)?;
    }
    layout.save(
        PENDING,
        &json!({"generation":base["generation"], "snapshot":current,
        "digest":sources::digest(&package,&runner.cancel_flag)?}),
    )?;
    Ok(Some(HotReloadPatch {
        package,
        source_map,
    }))
}

pub(super) fn applied(req: &BuildRequest, patch: &HotReloadPatch) -> CoreResult<()> {
    let layout = Layout::new(req)?;
    let mut base = layout
        .read(BASE)?
        .ok_or_else(|| failure("No active deployment"))?;
    let mut pending = layout
        .read(PENDING)?
        .ok_or_else(|| failure("Missing pending update"))?;
    if pending["generation"] != base["generation"]
        || patch.package.parent() != Some(layout.output.as_path())
        || pending["digest"]
            != sources::digest(&patch.package, &std::sync::atomic::AtomicBool::new(false))?
    {
        return Err(failure("The update belongs to a different deployment"));
    }
    base["current"] = pending["snapshot"].take();
    base["generation"] = json!(uuid::Uuid::new_v4().to_string());
    layout.save(BASE, &base)
}

fn patch_version(root: &Path) -> CoreResult<u64> {
    let path = root.join(".hvigor/outputs/patch/patch.json");
    if path
        .ancestors()
        .take_while(|p| *p != root)
        .any(|p| p.is_symlink())
    {
        return Err(failure("Linked patch version path"));
    }
    let data = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(failure)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(3_000_000),
        Err(e) => return Err(failure(e)),
    };
    let code = &data["patchVersionCode"];
    code.as_u64()
        .or_else(|| code.as_str()?.parse().ok())
        .ok_or_else(|| failure("Invalid patch version"))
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
        for mode in ["hotReload", "coldReload"] {
            let result = layout.configured(mode, || {
                let data: Value =
                    serde_json::from_slice(&fs::read(&layout.config).unwrap()).unwrap();
                assert_eq!(data["compileConfig"]["other"], true);
                assert_eq!(data["patchConfig"]["mode"], mode);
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
            assert_eq!(validate(&file, "entry", true, false).is_ok(), abc);
            assert!(validate(&file, "entry", false, true).is_err());
            assert!(validate(&file, "entry", true, true).is_err());
        }
    }
}

#[cfg(test)]
mod workflow;
