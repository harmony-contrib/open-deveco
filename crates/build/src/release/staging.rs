use super::{BuildRunner, CoreResult, Path, PathBuf, Value, fs, invalid, io};
use open_deveco_core::{ReleaseModule, ReleasePlan};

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
pub(crate) fn project(runner: &BuildRunner, root: &Path, dest: &Path) -> CoreResult<()> {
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
            ["storeFile", "profile", "certpath"]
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
    let target_parent = dest
        .parent()
        .ok_or_else(|| invalid("Missing staging parent"))?
        .canonicalize()
        .map_err(io)?;
    if target_parent.starts_with(root) {
        return Err(invalid("Staging directory must be outside the project"));
    }
    // Link aliases into the staged copy, never back to the source or a
    // mutable external package. Materialize each linked dependency once.
    let mut copies = std::collections::BTreeMap::from([(root.to_owned(), dest.to_owned())]);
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
            let dependency = output
                .strip_prefix(dest)
                .map_err(invalid)?
                .components()
                .any(|p| matches!(p.as_os_str().to_str(), Some("oh_modules" | "node_modules")));
            if from == root && name == profile
                || !dependency && name == "build"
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
                            | ".cache"
                            | ".DS_Store"
                    )
                )
                || secret(&path)
            {
                continue;
            }
            if kind.is_dir() {
                stack.push((path, output))
            } else if kind.is_file() {
                fs::copy(&path, &output).map_err(io)?;
            } else if kind.is_symlink() {
                let target = path.canonicalize().map_err(io)?;
                if credentials.contains(&target) || secret(&target) {
                    return Err(invalid("Link to sensitive signing material"));
                }
                let staged = target.ancestors().find_map(|p| {
                    copies
                        .get(p)
                        .map(|mapped| mapped.join(target.strip_prefix(p).unwrap()))
                });
                let Some(staged) = staged else {
                    // A whole dependency directory can be shared by workspace
                    // packages. A .bin shim can also precede the corresponding
                    // directory link in read_dir order.
                    let container = matches!(name.to_str(), Some("node_modules" | "oh_modules"))
                        && target.file_name() == Some(name.as_os_str())
                        && target.is_dir();
                    if dependency
                        && output
                            .parent()
                            .and_then(Path::file_name)
                            .is_some_and(|n| n == ".bin")
                        && target.is_file()
                        && target.ancestors().skip(1).take(4).any(package_root)
                    {
                        fs::copy(&target, &output).map_err(io)?;
                        continue;
                    }
                    if !dependency
                        || target_parent.starts_with(&target)
                        || root.starts_with(&target)
                        || (!container && !package_root(&target))
                    {
                        return Err(invalid(format!(
                            "Not a linked release dependency: {}",
                            path.display()
                        )));
                    }
                    copies.insert(target.clone(), output.clone());
                    stack.push((target, output));
                    continue;
                };
                if output.starts_with(&staged) {
                    return Err(invalid("Circular dependency link"));
                }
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

fn package_root(path: &Path) -> bool {
    ["oh-package.json5", "package.json"].iter().any(|manifest| {
        path.join(manifest)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    })
}

fn secret(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some(".npmrc" | ".ohpmrc" | ".netrc")
    ) || matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("p12" | "p7b" | "jks" | "keystore" | "key")
    )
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

fn copy_symbols(from: &Path, to: &Path, depth: usize, count: &mut usize) -> CoreResult<()> {
    if depth > 8 || *count >= 256 {
        return Ok(());
    }
    for item in fs::read_dir(from).map_err(io)? {
        let item = item.map_err(io)?;
        let kind = item.file_type().map_err(io)?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if matches!(
                item.file_name().to_str(),
                Some("stripped_native_libs" | "stripped" | "binxo")
            ) {
                continue;
            }
            copy_symbols(&item.path(), to, depth + 1, count)?;
        } else if kind.is_file() {
            let name = item.file_name().to_string_lossy().into_owned();
            if name.ends_with(".so") || name.ends_with(".so.debug") {
                fs::create_dir_all(to).map_err(io)?;
                fs::copy(item.path(), to.join(&name)).map_err(io)?;
                *count += 1;
            }
        }
    }
    Ok(())
}

/// Archive unstripped native `.so` files from the staged build before the
/// temporary source tree is removed. Stripped packaging outputs are skipped.
pub(super) fn symbols(
    staged: &Path,
    root: &Path,
    dest: &Path,
    plan: &ReleasePlan,
    module: &ReleaseModule,
) -> CoreResult<bool> {
    let Ok(relative) = module.directory.strip_prefix(root) else {
        return Ok(false);
    };
    let intermediates = staged
        .join(relative)
        .join("build")
        .join(&plan.product)
        .join("intermediates");
    let mut count = 0;
    let target = dest.join("symbols").join(&module.name);
    for base in [
        intermediates.join("libs").join(&module.target),
        intermediates.join(".cxx").join(&module.target),
        intermediates.join("cmake").join(&module.target),
    ] {
        if base.is_dir() {
            copy_symbols(&base, &target, 0, &mut count)?;
        }
    }
    Ok(count > 0)
}

pub(super) fn maps(
    source: &Path,
    dir: &Path,
    product: &str,
    mode: &str,
    module: &ReleaseModule,
) -> CoreResult<Vec<String>> {
    let path = source.join("build").join(product);
    let cache = path
        .join("cache")
        .join(&module.target)
        .join(format!("{}@CompileArkTS/esmodule/{mode}", module.target));
    let output = path.join("outputs").join(&module.target).join("mapping");
    let dest = dir.join(&module.name);
    let mut copied = vec![];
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
        let mut file = None;
        for path in candidates {
            match path.symlink_metadata() {
                Ok(_) => {
                    file = Some(checked(source, &path)?);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(io(e)),
            }
        }
        let Some(file) = file else {
            if module.obfuscated {
                return Err(invalid(format!("{}: missing {name}", module.name)));
            }
            continue;
        };
        let value: Value =
            serde_json::from_reader(std::io::BufReader::new(fs::File::open(&file).map_err(io)?))
                .map_err(|_| invalid(format!("Invalid {name}")))?;
        if value
            .as_object()
            .ok_or_else(|| invalid(format!("Invalid {name}")))?
            .is_empty()
        {
            if module.obfuscated {
                return Err(invalid(format!("Empty {name}")));
            }
            continue;
        }
        if copied.is_empty() {
            fs::create_dir(&dest).map_err(io)?;
        }
        fs::copy(&file, dest.join(name)).map_err(io)?;
        copied.push(name.into());
    }
    Ok(copied)
}
