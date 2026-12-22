//! ACE often prints a directory containing several variants, including old
//! packages. Only use the requested type and platform from this invocation.
use super::*;
use std::{collections::BTreeMap, fs, time::SystemTime};

pub(super) type Outputs = BTreeMap<PathBuf, (SystemTime, u64)>;

fn extension(target: Target) -> &'static str {
    match target {
        Target::AndroidApk => "apk",
        Target::AndroidAab => "aab",
        Target::IosSimulator | Target::IosDevice => "app",
        Target::IosFramework => "framework",
    }
}

fn append(files: &mut Outputs, root: &Path, path: PathBuf, target: Target) -> CoreResult<()> {
    if !path.starts_with(root)
        || path
            .ancestors()
            .take_while(|p| *p != root)
            .any(Path::is_symlink)
        || path.extension().and_then(|v| v.to_str()) != Some(extension(target))
    {
        return Ok(());
    }
    let bundle = if target.is_android() {
        path.clone()
    } else {
        path.join("Info.plist")
    };
    if !bundle.is_file() || bundle.is_symlink() {
        return Ok(());
    }
    let metadata = bundle.metadata().map_err(failed)?;
    if metadata.len() > 0 {
        let date = metadata
            .modified()
            .map_err(failed)?
            .max(path.metadata().and_then(|m| m.modified()).map_err(failed)?);
        files.insert(path, (date, metadata.len()));
    }
    Ok(())
}

fn failed(error: impl ToString) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

fn children(path: &Path) -> CoreResult<Vec<PathBuf>> {
    if !path.is_dir() || path.is_symlink() {
        return Ok(vec![]);
    }
    fs::read_dir(path)
        .map_err(failed)?
        .map(|entry| entry.map(|e| e.path()).map_err(failed))
        .collect()
}

pub(super) fn outputs(req: &BuildRequest, target: Target) -> CoreResult<Outputs> {
    let root = &req.workspace_root;
    let platform = bridge(root, target);
    let mode = req.build_mode.as_str();
    let mut dirs = Vec::new();
    if target.is_android() {
        let kind = if target == Target::AndroidApk {
            "apk"
        } else {
            "bundle"
        };
        for module in children(&platform)? {
            if !module.is_dir() || module.is_symlink() {
                continue;
            }
            let dir = module.join("build/outputs").join(kind);
            let flavor = android::flavor(req)?;
            if flavor.is_none() {
                dirs.push(dir.join(mode));
            }
            for variant in children(&dir)? {
                let Some(name) = variant.file_name().and_then(|v| v.to_str()) else {
                    continue;
                };
                if kind == "apk" && flavor.is_none_or(|wanted| name == wanted) {
                    dirs.push(variant.join(mode));
                } else if kind == "bundle"
                    && name
                        .strip_suffix(&android::capitalized(mode))
                        .is_some_and(|prefix| {
                            !prefix.is_empty() && flavor.is_none_or(|wanted| wanted == prefix)
                        })
                {
                    dirs.push(variant);
                }
            }
        }
    } else {
        let sdk = if target == Target::IosSimulator {
            "iphonesimulator"
        } else {
            "iphoneos"
        };
        let configuration = match mode {
            "debug" => "Debug",
            "profile" => "Profile",
            _ => "Release",
        };
        let build = platform.join("build");
        dirs.push(
            build
                .join("outputs")
                .join(if target == Target::IosFramework {
                    "ios-framework"
                } else {
                    "app"
                }),
        );
        dirs.push(build.join(format!("{configuration}-{sdk}")));
    }
    let mut files = Outputs::new();
    for dir in dirs {
        if dir
            .ancestors()
            .take_while(|p| *p != root)
            .any(Path::is_symlink)
        {
            continue;
        }
        for path in children(&dir)? {
            append(&mut files, root, path, target)?;
        }
    }
    Ok(files)
}

// Gradle caches each module and variant independently. A dependency's
// UP-TO-DATE line says nothing about the selected application's output.
fn cached_module(req: &BuildRequest, target: Target, path: &Path, logs: &[String]) -> bool {
    let Some(module) = path
        .strip_prefix(bridge(&req.workspace_root, target))
        .ok()
        .and_then(|rel| rel.iter().next())
        .and_then(|name| name.to_str())
    else {
        return false;
    };
    let suffix = if target == Target::AndroidAab {
        "Bundle"
    } else {
        ""
    };
    let Some(dir) = path.parent() else {
        return false;
    };
    let Some(name) = dir.file_name().and_then(|v| v.to_str()) else {
        return false;
    };
    let variant =
        if target == Target::AndroidApk && !dir.parent().is_some_and(|p| p.ends_with("apk")) {
            let Some(flavor) = dir
                .parent()
                .and_then(Path::file_name)
                .and_then(|v| v.to_str())
            else {
                return false;
            };
            format!("{flavor}{name}")
        } else {
            name.to_owned()
        };
    let marker = format!(":{module}:package{variant}{suffix} UP-TO-DATE");
    logs.iter().any(|line| {
        let task = line.trim();
        task.strip_prefix("> Task ")
            .unwrap_or(task)
            .eq_ignore_ascii_case(&marker)
    })
}

pub(super) fn select(
    req: &BuildRequest,
    target: Target,
    previous: &Outputs,
    logs: &[String],
) -> CoreResult<PathBuf> {
    let root = &req.workspace_root;
    let files = outputs(req, target)?;
    let reported = logs.iter().rev().find_map(|line| {
        let line = diagnostics::plain(line);
        let value = line
            .trim()
            .strip_prefix("File path:")?
            .trim()
            .trim_matches(['\'', '"']);
        let path = root.join(value);
        // A path printed by a build script can only disambiguate artifacts
        // in this project. It must never become the deployment path itself.
        if !path.starts_with(root) && !path.starts_with(root.canonicalize().ok()?) {
            return None;
        }
        path.canonicalize().ok()
    });
    let mut paths = Vec::new();
    let mut confirmed = Vec::new();
    for (path, stamp) in files {
        let exact = reported
            .as_ref()
            .is_some_and(|p| path.canonicalize().is_ok_and(|full| &full == p));
        let cached = target.is_android()
            && !req.toolchain.disable_build_cache
            && cached_module(req, target, &path, logs);
        if !exact && !cached && previous.get(&path) == Some(&stamp) {
            continue;
        }
        if exact {
            return Ok(path);
        }
        if reported
            .as_ref()
            .is_some_and(|p| path.canonicalize().is_ok_and(|full| full.starts_with(p)))
        {
            confirmed.push(path.clone());
        }
        paths.push(path);
    }
    if !confirmed.is_empty() {
        paths = confirmed;
    }
    match paths.as_slice() {
        [path] => Ok(path.clone()),
        [] => Err(failed(format!(
            "ACE produced no current .{} output for {} ({}) in {}",
            extension(target),
            target.as_str(),
            req.build_mode.as_str(),
            bridge(root, target).display()
        ))),
        _ => Err(failed(format!(
            "ACE produced multiple .{} outputs for {}. Select a single bridge variant.",
            extension(target),
            target.as_str()
        ))),
    }
}
