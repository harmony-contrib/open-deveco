use super::{BuildRunner, CoreResult, Path, PathBuf, Value, fs, invalid, io};
use open_deveco_core::ReleaseModule;

pub(super) fn archive_root(root: &Path) -> CoreResult<PathBuf> {
    let mut path = root.to_owned();
    for name in ["build", "releases"] {
        path.push(name);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::AlreadyExists
                    && path.symlink_metadata().map_err(io)?.is_dir() => {}
            Err(e) => return Err(io(e)),
        }
    }
    Ok(path)
}

// Build each channel in a fresh tree. Hvigor cannot consume passwords stored
// in our local vault. Exclude configured credentials and common key stores.
pub(super) fn project(runner: &BuildRunner, root: &Path, dest: &Path) -> CoreResult<()> {
    let resolved = root.canonicalize().map_err(io)?;
    let root = resolved.as_path();
    let profile = "build-profile.json5";
    let mut data: Value = json5::from_str(&fs::read_to_string(root.join(profile)).map_err(io)?)
        .map_err(|_| invalid("Invalid build profile"))?;
    let app = data["app"]
        .as_object_mut()
        .ok_or_else(|| invalid("Missing app"))?;
    let configs = app.remove("signingConfigs").unwrap_or_default();
    let credentials = configs
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| {
            ["storeFile", "profile"]
                .into_iter()
                .filter_map(move |key| item["material"][key].as_str())
        })
        .filter_map(|path| root.join(path).canonicalize().ok())
        .collect::<std::collections::BTreeSet<_>>();
    for product in app
        .get_mut("products")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| invalid("Missing products"))?
    {
        product
            .as_object_mut()
            .ok_or_else(|| invalid("Invalid product"))?
            .remove("signingConfig");
    }
    if dest.starts_with(root) {
        return Err(invalid("Staging directory must be outside the project"));
    }
    let mut stack = vec![(root.to_owned(), dest.to_owned())];
    while let Some((from, to)) = stack.pop() {
        fs::create_dir(&to).map_err(io)?;
        for item in fs::read_dir(&from).map_err(io)? {
            runner.release_active()?;
            let item = item.map_err(io)?;
            let name = item.file_name();
            let path = item.path();
            let output = to.join(&name);
            let kind = item.file_type().map_err(io)?;
            if from == root && name == profile
                || credentials.contains(&path)
                || matches!(
                    name.to_str(),
                    Some(
                        ".git"
                            | ".idea"
                            | ".hvigor"
                            | ".preview"
                            | ".cxx"
                            | "target"
                            | "build"
                            | ".cache"
                            | ".DS_Store"
                    )
                )
                || matches!(
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("p12" | "p7b" | "jks" | "keystore" | "key")
                )
            {
                continue;
            }
            if kind.is_dir() {
                stack.push((path, output))
            } else if kind.is_file() {
                fs::copy(&path, &output).map_err(io)?;
            } else if kind.is_symlink() {
                let target = path.canonicalize().map_err(io)?;
                let relative = target
                    .strip_prefix(root)
                    .map_err(|_| invalid("External links cannot be staged for release"))?;
                let staged = dest.join(relative);
                #[cfg(unix)]
                std::os::unix::fs::symlink(staged, output).map_err(io)?;
                #[cfg(windows)]
                if target.is_dir() {
                    std::os::windows::fs::symlink_dir(staged, output).map_err(io)?
                } else {
                    std::os::windows::fs::symlink_file(staged, output).map_err(io)?
                }
            }
        }
    }
    fs::write(dest.join(profile), data.to_string()).map_err(io)
}

pub(super) fn checked(root: &Path, path: &Path) -> CoreResult<PathBuf> {
    let actual = path.canonicalize().map_err(io)?;
    if !actual.starts_with(root.canonicalize().map_err(io)?)
        || !path.symlink_metadata().map_err(io)?.is_file()
    {
        return Err(invalid("Unexpected release output path"));
    }
    Ok(actual)
}

pub(super) fn maps(
    source: &Path,
    dir: &Path,
    product: &str,
    module: &ReleaseModule,
) -> CoreResult<()> {
    let path = source.join("build").join(product);
    let cache = path
        .join("cache")
        .join(&module.target)
        .join(format!("{}@CompileArkTS/esmodule/release", module.target));
    let output = path.join("outputs").join(&module.target).join("mapping");
    let dest = dir.join(&module.name);
    fs::create_dir(&dest).map_err(io)?;
    for (name, candidates) in [
        (
            "sourceMaps.map",
            [output.join("sourceMaps.map"), cache.join("sourceMaps.map")],
        ),
        (
            "nameCache.json",
            [
                cache.join("obfuscation/nameCache.json"),
                output.join("nameCache.json"),
            ],
        ),
    ] {
        let file = candidates
            .iter()
            .find(|p| p.is_file())
            .ok_or_else(|| invalid(format!("{}: missing {name}", module.name)))?;
        let file = checked(source, file)?;
        let value: Value =
            serde_json::from_reader(std::io::BufReader::new(fs::File::open(&file).map_err(io)?))
                .map_err(|_| invalid(format!("Invalid {name}")))?;
        if value.as_object().is_none_or(|v| v.is_empty()) {
            return Err(invalid(format!("Empty {name}")));
        }
        fs::copy(&file, dest.join(name)).map_err(io)?;
    }
    Ok(())
}
