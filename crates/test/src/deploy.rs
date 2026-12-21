//! Build the selected product and its local shared dependencies before testing.
use super::*;
use open_deveco_core::ModuleKind;
use std::{collections::BTreeMap, path::PathBuf};

fn modules<'a>(
    req: &'a TestRunRequest,
    selected: &'a ModuleInfo,
) -> CoreResult<Vec<&'a ModuleInfo>> {
    let root = req.project.root.canonicalize().map_err(failure)?;
    let mut pending = vec![selected];
    let mut visited = BTreeSet::new();
    let mut packages = Vec::new();
    while let Some(module) = pending.pop() {
        if !visited.insert(module.name.as_str()) {
            continue;
        }
        let dir = module.root.canonicalize().map_err(failure)?;
        if !dir.starts_with(&root) {
            return Err(invalid("Test module is outside the project"));
        }
        if module.kind == ModuleKind::Hsp
            || (module.name == selected.name && module.kind != ModuleKind::Har)
        {
            packages.push(module);
        }
        if req.options.skip_dependencies {
            continue;
        }
        let manifest = dir.join("oh-package.json5");
        if !manifest.try_exists().map_err(failure)? {
            continue;
        }
        if manifest.is_symlink() {
            return Err(invalid("Linked module manifest"));
        }
        let doc: serde_json::Value =
            json5::from_str(&reports::load(&manifest)?).map_err(failure)?;
        for scope in ["dependencies", "devDependencies", "dynamicDependencies"] {
            for (name, spec) in doc[scope].as_object().into_iter().flatten() {
                let Some(spec) = spec.as_str() else { continue };
                let dep = if let Some(relative) = spec.strip_prefix("file:") {
                    let Ok(target) = dir.join(relative).canonicalize() else {
                        continue;
                    };
                    req.project
                        .modules
                        .iter()
                        .find(|m| m.root.canonicalize().is_ok_and(|p| p == target))
                } else if spec.starts_with("workspace:") {
                    req.project.modules.iter().find(|m| &m.name == name)
                } else {
                    None
                };
                if let Some(m) = dep {
                    pending.push(m);
                }
            }
        }
    }
    Ok(packages)
}

// A filesystem may timestamp a newly packaged file just before the process
// start time. Compare the actual target directory with its pre-build state
// instead of accepting old packages within a clock tolerance.
struct PackageSnapshot<'a> {
    directory: &'a Path,
    files: BTreeMap<PathBuf, (u64, SystemTime)>,
}

impl<'a> PackageSnapshot<'a> {
    fn capture(directory: &'a Path, extension: &str) -> CoreResult<Self> {
        let mut files = BTreeMap::new();
        let entries = match fs::read_dir(directory) {
            Ok(entries) => Some(entries),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(failure(e)),
        };
        for entry in entries.into_iter().flatten() {
            let path = entry.map_err(failure)?.path();
            if path.extension().is_some_and(|e| e == extension) {
                let metadata = path.symlink_metadata().map_err(failure)?;
                files.insert(
                    path,
                    (metadata.len(), metadata.modified().map_err(failure)?),
                );
            }
        }
        Ok(Self { directory, files })
    }

    fn changed(&self, path: &Path, root: &Path, started: SystemTime) -> bool {
        // An external signer may publish outside the observed directory.
        if path.parent() != Some(self.directory) {
            return fresh(path, root, started);
        }
        path.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.len() > 0
                && m.modified()
                    .is_ok_and(|time| self.files.get(path) != Some(&(m.len(), time)))
        }) && path.canonicalize().is_ok_and(|p| p.starts_with(root))
    }
}

fn build(
    runner: &HypiumRunner,
    run: &mut Run<'_>,
    module: &ModuleInfo,
    target: &str,
    test: bool,
) -> CoreResult<(PathBuf, SystemTime)> {
    if run.cancel.load(Ordering::Acquire) {
        return Err(failure("Test cancelled"));
    }
    let req = run.req;
    let root = req.project.root.canonicalize().map_err(failure)?;
    let (task, extension) = if !test && module.kind == ModuleKind::Hsp {
        ("assembleHsp", "hsp")
    } else {
        ("assembleHap", "hap")
    };
    let mut args = vec![
        "--mode".into(),
        "module".into(),
        "-p".into(),
        format!(
            "module={}@{}",
            identifier(&module.name)?,
            identifier(target)?
        ),
        "-p".into(),
        format!("product={}", identifier(&req.product)?),
        "--no-daemon".into(),
        task.into(),
        "--no-incremental".into(),
    ];
    if req.coverage {
        args.extend([
            "-p".into(),
            "ohos-test-coverage=true".into(),
            "-p".into(),
            "coverage=true".into(),
        ]);
        if let Some(path) = instrument::Filter::read(&root, module)?.path {
            args.extend([
                "-p".into(),
                format!("coverage-path-filter={}", path.display()),
            ]);
        }
    }
    let output = module
        .root
        .join("build")
        .join(&req.product)
        .join("outputs")
        .join(target);
    let before = PackageSnapshot::capture(&output, extension)?;
    let started = SystemTime::now();
    let mut local_sign = false;
    let status = process::run(req, &process::hvigor(req), &args, run.cancel, |line| {
        // Only delegate the specific error produced by vault-backed secrets.
        local_sign |= line.starts_with(concat!(
            "Error Message: The length of the storePassword or keyPassword ",
            "field in the signature configuration is less than 32."
        ));
        run.log(line);
    })?;
    let label = format!("{}@{target}", module.name);
    if !status.success() && !local_sign {
        return Err(failure(format!("Failed to build {label}: {status}")));
    }
    let mut packages = Vec::new();
    for entry in fs::read_dir(&output).map_err(failure)? {
        let path = entry.map_err(failure)?.path();
        if path.extension().is_some_and(|e| e == extension) && before.changed(&path, &root, started)
        {
            packages.push(path);
        }
    }
    let signed: Vec<_> = packages
        .iter()
        .filter(|p| {
            p.to_string_lossy()
                .ends_with(&format!("-signed.{extension}"))
        })
        .collect();
    if run.cancel.load(Ordering::Acquire) {
        return Err(failure("Test cancelled"));
    }
    let package = match signed.as_slice() {
        [path] if status.success() => (*path).clone(),
        [] if packages.len() == 1
            && packages[0]
                .to_string_lossy()
                .ends_with(&format!("-unsigned.{extension}")) =>
        {
            let artifact = runner.build.sign_hap(&root, &req.product, &packages[0])?;
            if !artifact.signed
                || !before.changed(&artifact.output_path, &root, started)
                || artifact
                    .output_path
                    .extension()
                    .is_none_or(|e| e != extension)
            {
                return Err(failure(format!("Unsigned or stale {label}")));
            }
            artifact.output_path
        }
        _ => {
            return Err(failure(format!(
                "Expected a freshly packaged {label} {extension}"
            )));
        }
    };
    Ok((package, started))
}

pub(super) fn packages(
    runner: &HypiumRunner,
    run: &mut Run<'_>,
    selected: &ModuleInfo,
) -> CoreResult<(Vec<PathBuf>, SystemTime)> {
    let mut packages = Vec::new();
    let hosts = if run.req.options.only_test_package {
        vec![]
    } else {
        modules(run.req, selected)?
    };
    for module in hosts {
        let target = if module.targets.is_empty() {
            "default"
        } else {
            &module
                .targets
                .iter()
                .find(|t| t.applies_to(&run.req.product))
                .ok_or_else(|| {
                    invalid(format!(
                        "No target for {} in {}",
                        module.name, run.req.product
                    ))
                })?
                .name
        };
        packages.push(build(runner, run, module, target, false)?.0);
    }
    let (test, started) = build(runner, run, selected, "ohosTest", true)?;
    packages.push(test);
    Ok((packages, started))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_detection_handles_coarse_timestamps_without_admitting_stale_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let output = root.join("outputs");
        let hap = output.join("entry-signed.hap");
        let stale = output.join("old-signed.hap");
        let clock = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let write = |path: &Path, bytes: &[u8]| {
            fs::write(path, bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(clock)
                .unwrap();
        };
        let empty = PackageSnapshot::capture(&output, "hap").unwrap();
        fs::create_dir(&output).unwrap();
        write(&hap, b"main");
        write(&stale, b"old");
        let started = clock + std::time::Duration::from_millis(1);
        assert!(empty.changed(&hap, &root, started));
        let before = PackageSnapshot::capture(&output, "hap").unwrap();
        write(&hap, b"app");
        assert!(before.changed(&hap, &root, started));
        assert!(!before.changed(&stale, &root, started));
        write(&hap, b"");
        assert!(!before.changed(&hap, &root, started));
    }
}
