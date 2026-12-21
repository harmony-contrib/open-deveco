use open_deveco_core::{CoreError, CoreResult, LanguageBuildRequest, LanguageId};
use open_deveco_interop::idl::{Dialect, Schema};
use open_deveco_toolchain as tools;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::Ordering,
};

/// Refuse symlinks at every level, including the generated directory. In
/// particular, a lexically nested path is not sufficient for an atomic swap.
pub(super) fn within(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut part = root.to_owned();
    if root.is_symlink() {
        return false;
    }
    relative.components().all(|c| {
        let Component::Normal(name) = c else {
            return false;
        };
        part.push(name);
        !part.is_symlink()
    })
}

pub(super) fn module_file(root: &Path, file: &Path, module: &str) -> Option<PathBuf> {
    if module.len() > 1024
        || module.split('.').count() > 64
        || module.split('.').any(|segment| {
            segment.is_empty() || !segment.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
    {
        return None;
    }
    let idl = LanguageId::builtin(file) == Some(LanguageId::Idl);
    let ext = if idl { "idl" } else { "taihe" };
    let segments: Vec<_> = module.split('.').collect();
    for base in file
        .parent()?
        .ancestors()
        .take_while(|dir| dir.starts_with(root))
    {
        for split in 0..segments.len() {
            let mut candidate = base.to_owned();
            candidate.extend(&segments[..split]);
            candidate.push(format!("{}.{ext}", segments[split..].join(".")));
            if candidate != file && candidate.is_file() && within(root, &candidate) {
                return Some(candidate);
            }
        }
        // IDL packages declare a qualified interface but are often stored as
        // siblings named after the final segment rather than the namespace.
        if idl {
            let candidate = base.join(format!("{}.{ext}", segments.last()?));
            if candidate != file && candidate.is_file() && within(root, &candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn collect(
    file: &Path,
    dialect: Dialect,
    job: &LanguageBuildRequest<'_>,
) -> CoreResult<BTreeMap<PathBuf, String>> {
    let mut sources = BTreeMap::new();
    let mut pending = BTreeSet::from([file.to_owned()]);
    while let Some(path) = pending.pop_first() {
        if job.cancel.load(Ordering::Acquire) {
            return Err(tools::failure("Generation cancelled"));
        }
        if sources.len() >= 512
            || fs::metadata(&path).map_err(tools::failure)?.len() > 2 * 1024 * 1024
        {
            return Err(CoreError::InvalidInput(
                "Interface input limit exceeded".into(),
            ));
        }
        let text = fs::read_to_string(&path).map_err(tools::failure)?;
        let schema = Schema::parse(dialect, &text);
        for import in &schema.imports {
            if let Some(target) = module_file(job.root, &path, &import.module)
                && !sources.contains_key(&target)
            {
                pending.insert(target);
            }
        }
        sources.insert(path, text);
    }
    Ok(sources)
}

/// The SDK treats -I as a directory of compilation units, including unrelated
/// files. Supply only reachable files. Its package name is the input stem, so
/// materialize nested imports such as model/types.taihe as model.types.taihe.
pub(super) fn taihe_inputs(
    root: &Path,
    sources: &BTreeMap<PathBuf, String>,
    staging: &Path,
) -> CoreResult<BTreeMap<PathBuf, PathBuf>> {
    let mut names = BTreeMap::new();
    for (file, text) in sources {
        for import in Schema::parse(Dialect::Taihe, text).imports {
            let Some(target) = module_file(root, file, &import.module) else {
                continue;
            };
            if let Some(previous) = names.insert(target, import.module.clone())
                && previous != import.module
            {
                return Err(CoreError::InvalidInput(
                    "Conflicting Taihe package names".into(),
                ));
            }
        }
    }
    fs::create_dir(staging).map_err(tools::failure)?;
    let mut original = BTreeMap::new();
    for (file, text) in sources {
        let name = names
            .remove(file)
            .map(|module| format!("{module}.taihe").into())
            .unwrap_or_else(|| file.file_name().unwrap().to_owned());
        let copy = staging.join(name);
        if copy.exists() {
            return Err(CoreError::InvalidInput(format!(
                "Duplicate Taihe package: {}",
                file.display()
            )));
        }
        fs::write(&copy, text).map_err(tools::failure)?;
        original.insert(copy, file.clone());
    }
    Ok(original)
}
