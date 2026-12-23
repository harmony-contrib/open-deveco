//! Review and apply project assets without running code from the imported project.
mod archive;
mod migration;
mod module;
mod pcid;
mod scope;
#[cfg(test)]
mod tests;
pub(crate) mod write;

use crate::{ProjectManager, scanner};
use archive::Files;
pub(crate) use migration::needs_migration;
use open_deveco_core::path::canonicalize_clean;
use open_deveco_core::{CoreError, CoreResult, ProjectInfo, ProjectService, transfer::*};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(e.to_string())
}
fn io(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}
fn check_cancel(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(io("Transfer cancelled"));
    }
    Ok(())
}
fn parse(bytes: &[u8]) -> CoreResult<Value> {
    json5::from_str(std::str::from_utf8(bytes).map_err(invalid)?).map_err(invalid)
}
fn patch(bytes: &[u8], next: &Value) -> CoreResult<Vec<u8>> {
    let old = parse(bytes)?;
    Ok(
        open_deveco_json5_edit::patch(std::str::from_utf8(bytes).map_err(invalid)?, &old, next)
            .map_err(invalid)?
            .into_bytes(),
    )
}
fn pretty(value: &Value) -> CoreResult<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(invalid)
}

struct Plan<'a> {
    review: TransferReview,
    root: PathBuf,
    project: ProjectInfo,
    seen: BTreeSet<PathBuf>,
    edits: Vec<write::Edit>,
    empty_dirs: Vec<PathBuf>,
    hash: Sha256,
    cancel: &'a AtomicBool,
    choices: &'a [TransferChoice],
}

impl Plan<'_> {
    fn record(&mut self, bytes: &[u8]) {
        self.hash.update((bytes.len() as u64).to_le_bytes());
        self.hash.update(bytes);
    }
    fn target(&mut self, path: &Path) -> CoreResult<Option<Vec<u8>>> {
        let bytes = write::read(&self.root, path)?;
        self.record(path.as_os_str().as_encoded_bytes());
        self.record(&[u8::from(bytes.is_some())]);
        if let Some(data) = &bytes {
            self.record(data);
        }
        Ok(bytes)
    }
    fn change(
        &mut self,
        path: PathBuf,
        old: Option<Vec<u8>>,
        next: Option<Vec<u8>>,
    ) -> CoreResult<()> {
        if !self.seen.insert(path.clone()) {
            return Err(invalid(format!(
                "Duplicate destination: {}",
                path.display()
            )));
        }
        self.review.files.push(path.clone());
        if old != next {
            self.edits.push(write::Edit { path, old, next });
        }
        Ok(())
    }
    fn create(&mut self, path: PathBuf, bytes: Vec<u8>) -> CoreResult<()> {
        if self.target(&path)?.is_some() {
            return Err(invalid(format!("Already exists: {}", path.display())));
        }
        self.record(&bytes);
        self.change(path, None, Some(bytes))
    }
    fn package(&mut self, path: &Path, markers: &[&str]) -> CoreResult<Files> {
        let files = archive::unwrapped(archive::collect(path, self.cancel)?, markers)?;
        for (key, data) in &files {
            self.record(key.as_bytes());
            self.record(data);
        }
        Ok(files)
    }
    fn export(
        &mut self,
        dir: &Path,
        destination: &Path,
        manifest: Option<Value>,
    ) -> CoreResult<()> {
        let parent = destination
            .parent()
            .ok_or_else(|| invalid("Choose a new folder or a ZIP file"))?;
        let parent = canonicalize_clean(parent).map_err(io)?;
        let name = destination
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("Missing export name"))?;
        archive::safe(name)?;
        let target = parent.join(name);
        if target.try_exists().map_err(io)? || target.starts_with(dir) {
            return Err(invalid(format!(
                "Choose a new destination outside {}",
                dir.display()
            )));
        }
        let mut files = archive::collect(dir, self.cancel)?;
        if let Some(meta) = manifest
            && files
                .insert(module::METADATA.into(), pretty(&meta)?)
                .is_some()
        {
            return Err(invalid("Reserved transfer metadata name"));
        }
        self.root = parent;
        if archive::zip_name(&target) {
            let base = dir
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("Missing directory name"))?;
            let payload = files
                .into_iter()
                .map(|(file, bytes)| (format!("{base}/{file}"), bytes))
                .collect();
            self.create(target, archive::zip(&payload, self.cancel)?)?;
        } else {
            for (name, bytes) in files {
                self.create(target.join(name), bytes)?;
            }
        }
        Ok(())
    }
}

fn prepare<'a>(
    manager: &ProjectManager,
    root: &Path,
    request: &ProjectTransfer,
    cancel: &'a AtomicBool,
    choices: &'a [TransferChoice],
) -> CoreResult<Plan<'a>> {
    check_cancel(cancel)?;
    let project = scanner::detect_project(root)?;
    let root = project.root.clone();
    let mut plan = Plan {
        review: TransferReview {
            request: request.clone(),
            revision: String::new(),
            files: vec![],
            conflicts: vec![],
            archived_outputs: vec![],
            backup: None,
            install_dependencies: false,
            module_name: None,
            capabilities: vec![],
        },
        root: root.clone(),
        project,
        seen: BTreeSet::new(),
        edits: vec![],
        empty_dirs: vec![],
        hash: Sha256::new(),
        cancel,
        choices,
    };
    plan.record(root.as_os_str().as_encoded_bytes());
    let profile = plan
        .target(&root.join("build-profile.json5"))?
        .ok_or_else(|| invalid("Missing build-profile.json5"))?;
    parse(&profile)?;
    for item in &plan.project.modules {
        let relative = item.root.strip_prefix(&root).map_err(invalid)?;
        archive::safe(
            &relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/"),
        )?;
        if canonicalize_clean(&item.root).map_err(io)? != item.root {
            return Err(invalid("Module is linked outside the project"));
        }
    }
    match request {
        ProjectTransfer::ImportModule { source, name } => {
            module::import(&mut plan, source, name, profile)?
        }
        ProjectTransfer::ExportModule {
            module,
            destination,
        } => module::export(&mut plan, module, destination)?,
        ProjectTransfer::ExportAppScope { destination } => {
            plan.export(&root.join("AppScope"), destination, None)?
        }
        ProjectTransfer::ImportAppScope { source } => scope::import(&mut plan, source)?,
        ProjectTransfer::ImportPcid { modules, sources } => pcid::import(
            &mut plan,
            modules,
            sources,
            &manager.load_toolchain_settings()?,
        )?,
        ProjectTransfer::MigrateToOhpm => migration::plan(&mut plan)?,
    }
    plan.review.revision = format!("{:x}", plan.hash.clone().finalize());
    Ok(plan)
}

pub(super) fn review(
    manager: &ProjectManager,
    root: &Path,
    request: &ProjectTransfer,
    cancel: &AtomicBool,
) -> CoreResult<TransferReview> {
    Ok(prepare(manager, root, request, cancel, &[])?.review)
}

pub(super) fn apply(
    manager: &ProjectManager,
    root: &Path,
    review: &TransferReview,
    choices: &[TransferChoice],
    cancel: &AtomicBool,
) -> CoreResult<TransferReport> {
    if matches!(&review.request,ProjectTransfer::ImportPcid{modules,..} if modules.is_empty()) {
        return Err(invalid("Select at least one module"));
    }
    if choices.len() != review.conflicts.len() {
        return Err(invalid("Resolve every conflict before applying"));
    }
    let _lock = write::WRITER
        .lock()
        .map_err(|_| io("Previous transfer interrupted"))?;
    let plan = prepare(manager, root, &review.request, cancel, choices)?;
    if &plan.review != review {
        return Err(invalid(
            "Project or import source changed. Review the transfer again.",
        ));
    }
    // Keep the previous editable content. Credentials, lock files, compiled
    // assets and binary data belong only to the private on-disk backup.
    for edit in &plan.edits {
        check_cancel(cancel)?;
        let Some(bytes) = &edit.old else { continue };
        if !matches!(
            edit.path.extension().and_then(|s| s.to_str()),
            Some("json5" | "json" | "svg" | "xml" | "txt")
        ) || edit.path.ends_with("package-lock.json")
            || edit.path.ends_with("npm-shrinkwrap.json")
        {
            continue;
        }
        if let Ok(text) = std::str::from_utf8(bytes) {
            let path = edit
                .path
                .strip_prefix(&plan.root)
                .map_err(invalid)?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            manager.save_local_history(&plan.root, &path, text, Some("Before project transfer"))?;
        }
    }
    write::commit(
        &plan.root,
        &plan.edits,
        &plan.review.archived_outputs,
        &plan.empty_dirs,
        cancel,
    )?;
    Ok(TransferReport {
        files: plan.edits.into_iter().map(|e| e.path).collect(),
        backup: review.backup.clone(),
        install_dependencies: review.install_dependencies,
    })
}
