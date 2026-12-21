//! Prepare against the host before running the compiler, then validate all
//! requested outputs before touching even the first installed library.
use super::*;
use open_deveco_core::{LanguageBuildReport, LanguageBuildRequest};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    sync::atomic::Ordering,
    time::SystemTime,
};
use tempfile::NamedTempFile;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Producer {
    Rust,
    Cangjie,
}

pub struct Bindings {
    producer: Producer,
    root: PathBuf,
    host: PathBuf,
    boundary: PathBuf,
    name: String,
    targets: Vec<Abi>,
    metadata: String,
    original: String,
    updated: String,
    snapshots: BTreeMap<PathBuf, Option<(u64, SystemTime)>>,
}

fn stamp(path: &Path) -> CoreResult<Option<(u64, SystemTime)>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !m.permissions().readonly() => {
            Ok(Some((m.len(), m.modified().map_err(failure)?)))
        }
        Ok(_) => Err(invalid(format!(
            "not a writable regular file: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(e)),
    }
}

fn abi(path: &Path) -> CoreResult<Abi> {
    let mut header = [0u8; 20];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(failure)?;
    if !header.starts_with(b"\x7fELF") || header[5] != 1 || header[16..18] != [3, 0] {
        return Err(invalid(format!(
            "expected an ELF shared library: {}",
            path.display()
        )));
    }
    match (header[4], u16::from_le_bytes([header[18], header[19]])) {
        (2, 183) => Ok(Abi::Arm64),
        (2, 62) => Ok(Abi::X86_64),
        (1, 40) => Ok(Abi::Arm32),
        _ => Err(invalid("unsupported ELF architecture")),
    }
}

impl Bindings {
    pub fn prepare(
        root: &Path,
        profile: &Profile,
        name: &str,
        producer: Producer,
    ) -> CoreResult<Option<Self>> {
        safe(&profile.boundary, root)?;
        if profile.targets.is_empty() {
            return Err(invalid("no native targets"));
        }
        if profile.ambiguous {
            return Err(invalid(
                "select a native package inside a single host module",
            ));
        }
        let Some(host) = profile.host.as_ref() else {
            return if producer == Producer::Rust {
                Ok(None)
            } else {
                Err(invalid("missing host module oh-package.json5"))
            };
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
            || name.starts_with('.')
        {
            return Err(invalid("invalid native library name"));
        }
        let lib = format!("lib{name}");
        let so = format!("{lib}.so");
        let types = host.join("types").join(&lib);
        let config = host.join("oh-package.json5");
        safe(&profile.boundary, &config)?;
        let original = fs::read_to_string(&config).map_err(failure)?;
        let old: Value =
            json5::from_str(original.trim_start_matches('\u{feff}')).map_err(failure)?;
        let mut new = old.clone();
        let deps = new
            .as_object_mut()
            .ok_or_else(|| invalid("expected module object"))?
            .entry("dependencies")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| invalid("expected dependencies object"))?;
        let target = json!(format!("file:./types/{lib}"));
        if deps.get(&so).is_some_and(|v| *v != target) {
            return Err(invalid("host already maps this library elsewhere"));
        }
        deps.insert(so.clone(), target);
        let prefix = if original.starts_with('\u{feff}') {
            "\u{feff}"
        } else {
            ""
        };
        let mut updated = String::from(prefix);
        updated.push_str(
            &open_deveco_json5_edit::patch(&original[prefix.len()..], &old, &new)
                .map_err(failure)?,
        );
        let owner = match producer {
            Producer::Rust => "open-deveco-rs",
            Producer::Cangjie => "open-deveco-cj",
        };
        let metadata =
            json!({"name":so,"version":"1.0.0","types":"./index.d.ts","generatedBy":owner});
        let marker = types.join("oh-package.json5");
        safe(&profile.boundary, &marker)?;
        let managed = stamp(&marker)?.is_some();
        if managed && read(&marker)? != metadata {
            return Err(invalid(
                "existing type package is not managed by this generator",
            ));
        }
        let mut snapshots = BTreeMap::new();
        for file in profile
            .targets
            .iter()
            .map(|target| host.join("libs").join(target.directory()).join(&so))
            .chain([types.join("index.d.ts"), marker])
        {
            safe(&profile.boundary, &file)?;
            let state = stamp(&file)?;
            if !managed && state.is_some() {
                return Err(invalid(format!("unmanaged binding: {}", file.display())));
            }
            snapshots.insert(file, state);
        }
        snapshots.insert(config.clone(), stamp(&config)?);
        Ok(Some(Self {
            host: host.clone(),
            root: root.into(),
            boundary: profile.boundary.clone(),
            targets: profile.targets.clone(),
            name: name.into(),
            producer,
            metadata: metadata.to_string(),
            original,
            updated,
            snapshots,
        }))
    }

    fn check(&self, path: &Path) -> CoreResult<()> {
        safe(&self.boundary, path)?;
        if self.snapshots.get(path) != Some(&stamp(path)?) {
            return Err(invalid(format!(
                "destination changed during build: {}",
                path.display()
            )));
        }
        Ok(())
    }

    pub fn publish(
        self,
        job: &LanguageBuildRequest<'_>,
        report: &mut LanguageBuildReport,
    ) -> CoreResult<()> {
        if !report.success || job.root != self.root || job.cancel.load(Ordering::Acquire) {
            return Err(invalid("cancelled or package changed"));
        }
        let profile = Profile::load(job.root, job.toolchain)?;
        if profile.host.as_ref() != Some(&self.host) || profile.targets != self.targets {
            return Err(invalid("host or targets changed during build"));
        }
        let lib = format!("lib{}", self.name);
        let so = format!("{lib}.so");
        let types = self.host.join("types").join(&lib);
        let config = self.host.join("oh-package.json5");
        let mut libraries = BTreeMap::new();
        let mut declarations = None;
        for path in &report.artifacts {
            let Ok(rel) = path.strip_prefix(&self.root) else {
                continue;
            };
            if !(rel.starts_with("dist")
                || self.producer == Producer::Cangjie
                    && (rel.starts_with("target") || rel.starts_with("build")))
            {
                continue;
            }
            safe(&self.boundary, path)?;
            let Some(file) = path.file_name().and_then(|p| p.to_str()) else {
                continue;
            };
            if file == so {
                let target = abi(path)?;
                if self.producer == Producer::Rust
                    && let Some(dir) = rel
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|p| p.to_str())
                    && let Ok(declared) = Abi::parse(dir)
                    && target != declared
                {
                    return Err(invalid(format!(
                        "ELF architecture mismatch: {}",
                        path.display()
                    )));
                }
                if self.targets.contains(&target) && libraries.insert(target, path).is_some() {
                    return Err(invalid(
                        "duplicate library for an ABI; clean selected package first",
                    ));
                }
            } else if file == format!("{}.d.ts", self.name)
                || file == format!("{lib}.d.ts")
                || file == "index.d.ts"
                    && (rel == Path::new("dist/index.d.ts")
                        || rel
                            .parent()
                            .is_some_and(|p| p.ends_with(&lib) || p.ends_with(&self.name)))
            {
                let text = fs::read_to_string(path).map_err(failure)?;
                if text.trim().is_empty() || declarations.as_ref().is_some_and(|old| old != &text) {
                    return Err(invalid("empty or inconsistent declarations across ABIs"));
                }
                declarations = Some(text);
            }
        }
        let declarations = declarations.ok_or_else(|| invalid("missing generated .d.ts"))?;
        for target in &self.targets {
            if !libraries.contains_key(target) {
                return Err(invalid(format!("missing {so} for {}", target.directory())));
            }
        }
        for path in self.snapshots.keys() {
            self.check(path)?;
        }
        if fs::read_to_string(&config).map_err(failure)? != self.original {
            return Err(invalid("module changed during build"));
        }
        let mut staged = Vec::new();
        for (target, input) in libraries {
            let dest = self.host.join("libs").join(target.directory()).join(&so);
            staged.push(Staged::new(dest, fs::File::open(input).map_err(failure)?)?);
        }
        staged.push(Staged::new(
            types.join("index.d.ts"),
            declarations.as_bytes(),
        )?);
        let metadata = types.join("oh-package.json5");
        if self.snapshots[&metadata].is_none() {
            staged.push(Staged::new(metadata, self.metadata.as_bytes())?);
        }
        if self.original != self.updated {
            staged.push(Staged::new(config, self.updated.as_bytes())?);
        }
        let committed = commit(staged, |path| {
            if job.cancel.load(Ordering::Acquire) {
                return Err(invalid("cancelled"));
            }
            self.check(path)
        })?;
        report.artifacts.extend(committed);
        Ok(())
    }
}

struct Staged {
    path: PathBuf,
    file: NamedTempFile,
    backup: Option<NamedTempFile>,
}

impl Staged {
    fn new(path: PathBuf, input: impl Read) -> CoreResult<Self> {
        let parent = path
            .parent()
            .ok_or_else(|| invalid("missing binding directory"))?;
        fs::create_dir_all(parent).map_err(failure)?;
        let stage = |source: &mut dyn Read| -> CoreResult<NamedTempFile> {
            let mut file = NamedTempFile::new_in(parent).map_err(failure)?;
            std::io::copy(source, &mut file).map_err(failure)?;
            file.flush().map_err(failure)?;
            if path.is_file() {
                file.as_file()
                    .set_permissions(fs::metadata(&path).map_err(failure)?.permissions())
                    .map_err(failure)?;
            }
            Ok(file)
        };
        let file = stage(&mut std::io::BufReader::new(input))?;
        let backup = if path.is_file() {
            Some(stage(&mut fs::File::open(&path).map_err(failure)?)?)
        } else {
            None
        };
        Ok(Self { path, file, backup })
    }
}

fn commit(
    staged: Vec<Staged>,
    check: impl Fn(&Path) -> CoreResult<()>,
) -> CoreResult<Vec<PathBuf>> {
    let mut done = Vec::<(PathBuf, Option<NamedTempFile>)>::new();
    for Staged { path, file, backup } in staged {
        let applied = check(&path).and_then(|_| {
            if backup.is_some() {
                file.persist(&path)
            } else {
                file.persist_noclobber(&path)
            }
            .map(|_| ())
            .map_err(failure)
        });
        if let Err(error) = applied {
            let mut warnings = Vec::new();
            for (dest, before) in done.into_iter().rev() {
                let restore = if let Some(before) = before {
                    before.persist(&dest).map(|_| ()).map_err(|e| e.error)
                } else {
                    fs::remove_file(&dest)
                };
                if let Err(err) = restore {
                    warnings.push(format!("{}: {err}", dest.display()));
                }
            }
            if warnings.is_empty() {
                return Err(error);
            }
            return Err(failure(format!(
                "{error}; failed to restore {}",
                warnings.join(", ")
            )));
        }
        done.push((path, backup));
    }
    Ok(done.into_iter().map(|(file, _)| file).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commit_restores_modified_and_created_files_on_later_failure() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("old");
        let second = dir.path().join("new");
        let third = dir.path().join("manifest");
        fs::write(&first, "baseline").unwrap();
        let staged = [&first, &second, &third]
            .map(|p| Staged::new(p.clone(), "updated".as_bytes()).unwrap());
        assert!(
            commit(staged.into(), |p| if p == third {
                Err(invalid("changed"))
            } else {
                Ok(())
            })
            .is_err()
        );
        assert_eq!(fs::read_to_string(first).unwrap(), "baseline");
        assert!(!second.exists() && !third.exists());
    }
}
