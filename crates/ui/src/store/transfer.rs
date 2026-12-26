//! The review belongs to one workspace. All paths and edits are checked by ProjectService.
use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::ScaffoldResult;
use open_deveco_core::transfer::*;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Module,
    Scope,
    ExportModule,
    ExportScope,
    Pcid,
    Migrate,
}

impl Mode {
    pub(crate) const IMPORTS: [Self; 2] = [Self::Module, Self::Scope];
    pub(crate) const ACTIONS: [Self; 4] = [
        Self::ExportModule,
        Self::ExportScope,
        Self::Pcid,
        Self::Migrate,
    ];
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Module => "transfer.import_module",
            Self::Scope => "transfer.import_scope",
            Self::ExportModule => "transfer.export_module",
            Self::ExportScope => "transfer.export_scope",
            Self::Pcid => "transfer.pcid",
            Self::Migrate => "transfer.migrate",
        }
    }
    pub(crate) fn export(self) -> bool {
        matches!(self, Self::ExportModule | Self::ExportScope)
    }
}

#[derive(Default, Clone)]
pub(crate) struct Draft {
    pub context: Option<ProjectInfo>,
    pub mode: Mode,
    pub paths: Vec<PathBuf>,
    pub modules: Vec<String>,
    pub rename: String,
    pub zip: bool,
    pub busy: bool,
    pub applying: bool,
    pub error: String,
    pub review: Option<Arc<TransferReview>>,
    pub choices: Vec<Option<TransferChoice>>,
    pub selected: usize,
    pub complete: Option<TransferReport>,
    cancel: Arc<AtomicBool>,
}

pub(crate) fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn is_open() -> bool {
    draft().with(|d| d.context.is_some())
}
pub(crate) fn close() {
    if draft().with_untracked(|d| d.applying) {
        return;
    }
    reset_workspace();
}

// Leaving the project invalidates an applying review as well. Its eventual
// completion is gated by the token identity in current().
pub(super) fn reset_workspace() {
    draft().with_untracked(|d| d.cancel.store(true, Ordering::Release));
    draft().set(Draft::default());
}
pub(crate) fn change(f: impl FnOnce(&mut Draft)) {
    draft().update(|d| {
        if !d.busy {
            d.error.clear();
            d.review = None;
            d.selected = 0;
            d.choices.clear();
            f(d);
        }
    });
}

impl Draft {
    // Present the path chooser first. A second window created in the
    // same frame can take focus from macOS's native open panel.
    pub(crate) fn show_review_window(&self) -> bool {
        self.context.is_some()
            && (matches!(self.mode, Mode::Pcid | Mode::Migrate)
                || !self.paths.is_empty()
                || !self.error.is_empty())
    }
    fn request(&self) -> Option<ProjectTransfer> {
        let first = || self.paths.first().cloned();
        let destination = |name: &str| {
            Some(first()?.join(if self.zip {
                format!("{name}.zip")
            } else {
                name.into()
            }))
        };
        Some(match self.mode {
            Mode::Module => ProjectTransfer::ImportModule {
                source: first()?,
                name: self.rename.trim().to_owned(),
            },
            Mode::Scope => ProjectTransfer::ImportAppScope { source: first()? },
            Mode::ExportModule => {
                let module = self.modules.first()?.clone();
                ProjectTransfer::ExportModule {
                    destination: destination(&module)?,
                    module,
                }
            }
            Mode::ExportScope => ProjectTransfer::ExportAppScope {
                destination: destination("AppScope")?,
            },
            Mode::Migrate => ProjectTransfer::MigrateToOhpm,
            Mode::Pcid => ProjectTransfer::ImportPcid {
                sources: self.paths.clone(),
                modules: self.modules.clone(),
            },
        })
    }
    pub fn ready(&self) -> bool {
        !self.busy
            && self.context.is_some()
            && (self.mode == Mode::Migrate || !self.paths.is_empty())
            && (!matches!(self.mode, Mode::Pcid | Mode::ExportModule) || !self.modules.is_empty())
            && self.choices.iter().all(Option::is_some)
    }
}

pub(crate) fn directory_actions(tree: &str) -> &'static [Mode] {
    let Some((root, relative)) = project::tree_target(tree) else {
        return &[];
    };
    if relative.as_os_str().is_empty() {
        return &[Mode::Pcid, Mode::Migrate];
    }
    if relative == Path::new("AppScope") {
        return &[Mode::ExportScope];
    }
    let path = root.join(relative);
    let module = state().with_untracked(|s| {
        if s.project.root == root {
            s.project.modules.iter().any(|m| m.root == path)
        } else {
            s.files.iter().any(|f| {
                f.full_path == path.join("src/main/module.json5")
                    || f.full_path == path.join("src/main/config.json")
            })
        }
    });
    if module {
        &[Mode::ExportModule, Mode::Pcid]
    } else {
        &[]
    }
}

pub(crate) fn open(mode: Mode, tree: Option<&str>) {
    if is_open() {
        return;
    }
    let (info, dir, active) = match scaffold::context(tree) {
        Ok(ctx) => ctx,
        Err(e) => {
            set_status_custom(e);
            return;
        }
    };
    let module = info
        .modules
        .iter()
        .find(|m| dir.starts_with(&m.root))
        .or_else(|| info.modules.iter().find(|m| m.name == active))
        .or_else(|| info.modules.first());
    let modules = if mode == Mode::ExportModule {
        module.map(|m| m.name.clone()).into_iter().collect()
    } else {
        vec![]
    };
    draft().set(Draft {
        context: Some(info),
        mode,
        modules,
        zip: true,
        ..Default::default()
    });
    match mode {
        Mode::Migrate => review(),
        Mode::Pcid => (),
        _ => pick(true),
    }
}

fn current(cancel: &Arc<AtomicBool>, root: &Path) -> bool {
    !cancel.load(Ordering::Acquire)
        && draft().with_untracked(|d| Arc::ptr_eq(cancel, &d.cancel))
        && current_screen() == AppScreen::Workspace
        && workspace_folders().contains(&root.to_owned())
}

pub(crate) fn pick(initial: bool) {
    let d = draft().get_untracked();
    let Some(info) = d.context else { return };
    let dialog = match d.mode {
        Mode::Pcid => OpenDialog::files()
            .multiple(true)
            .filter(FileFilter::new("PCID", ["sc"])),
        Mode::Module | Mode::Scope => {
            OpenDialog::files_and_folders().filter(FileFilter::new("ZIP", ["zip"]))
        }
        _ => OpenDialog::folders(),
    };
    let title = if d.mode == Mode::Pcid {
        nsh_core::t!("transfer.select_pcid")
    } else {
        nsh_core::t!("transfer.select_path")
    };
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let answer = pick_paths(dialog.title(title)).await;
            if !current(&d.cancel, &info.root) {
                return;
            }
            match answer {
                Ok(Some(paths)) if !paths.is_empty() => {
                    change(|draft| {
                        if d.mode == Mode::Pcid {
                            for p in paths {
                                if !draft.paths.contains(&p) {
                                    draft.paths.push(p);
                                }
                            }
                        } else {
                            draft.paths = paths;
                        }
                    });
                    if d.mode == Mode::Pcid || d.mode.export() {
                        review();
                    }
                }
                Ok(_) => {
                    if initial {
                        close()
                    }
                }
                Err(e) => draft().update(|d| d.error = e.to_string()),
            }
        })
    });
}

pub(crate) fn review() {
    let d = draft().get_untracked();
    let Some(request) = d.request() else { return };
    let Some(info) = d.context else { return };
    if d.busy || !current(&d.cancel, &info.root) {
        return;
    }
    let root = info.root;
    let service = app_services().project;
    let cancel = d.cancel.clone();
    draft().update(|d| {
        d.busy = true;
        d.error.clear();
    });
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let path = root.clone();
            let result = blocking(move || service.review_transfer(&path, &request, &cancel))
                .await
                .map_err(|e| e.to_string())
                .and_then(|v| v.map_err(|e| e.to_string()));
            if !current(&d.cancel, &root) {
                return;
            }
            draft().update(|d| {
                d.busy = false;
                match result {
                    Err(e) => d.error = e,
                    Ok(plan) => {
                        d.choices = vec![None; plan.conflicts.len()];
                        d.review = Some(Arc::new(plan));
                        d.selected = 0;
                    }
                }
            });
        })
    });
}

fn export_source_root(mode: Mode, info: &ProjectInfo, module_name: &str) -> Option<PathBuf> {
    match mode {
        Mode::ExportModule => info
            .modules
            .iter()
            .find(|m| m.name == module_name)
            .map(|m| m.root.clone())
            .or_else(|| (!module_name.is_empty()).then(|| info.root.join(module_name))),
        Mode::ExportScope => Some(info.root.join("AppScope")),
        _ => None,
    }
}

fn find_dirty_path(
    files: &[(&Path, bool, &str)],
    plan_files: &[PathBuf],
    export_root: Option<&Path>,
) -> Option<String> {
    files
        .iter()
        .find(|(full_path, is_dirty, _)| {
            *is_dirty
                && (plan_files.iter().any(|p| p == full_path)
                    || export_root.is_some_and(|root| full_path.starts_with(root)))
        })
        .map(|(_, _, display)| (*display).to_owned())
}

fn dirty(mode: Mode, info: &ProjectInfo, plan: &TransferReview) -> Option<String> {
    let export_root = export_source_root(mode, info, plan.module_name.as_deref().unwrap_or(""));
    state().with_untracked(|s| {
        let files: Vec<_> = s
            .files
            .iter()
            .map(|f| (f.full_path.as_path(), f.dirty, f.path.as_ref()))
            .collect();
        find_dirty_path(&files, &plan.files, export_root.as_deref())
    })
}

pub(crate) fn advance() {
    let d = draft().get_untracked();
    if d.complete.is_some() {
        close();
        return;
    }
    if !d.ready() {
        return;
    }
    let Some(plan) = d.review else {
        review();
        return;
    };
    let Some(info) = d.context else { return };
    if !current(&d.cancel, &info.root) {
        return;
    }
    if let Some(path) = dirty(d.mode, &info, &plan) {
        draft().update(|d| d.error = format!("{} {path}", nsh_core::t!("scaffold.save_first")));
        return;
    }
    let root = info.root;
    let service = app_services().project;
    let cancel = d.cancel.clone();
    let choices = d.choices.into_iter().flatten().collect::<Vec<_>>();
    draft().update(|d| d.applying = true);
    draft().update(|d| {
        d.busy = true;
        d.error.clear();
    });
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let path = root.clone();
            let name = plan.module_name.clone();
            let result = blocking(move || {
                let report = service.apply_transfer(&path, &plan, &choices, &cancel)?;
                let refreshed = if d.mode.export() {
                    None
                } else {
                    Some(service.detect_project(&path))
                };
                Ok::<_, open_deveco_core::CoreError>((report, refreshed))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v.map_err(|e| e.to_string()));
            if !current(&d.cancel, &root) {
                return;
            }
            draft().update(|d| {
                d.busy = false;
                d.applying = false;
            });
            match result {
                Err(e) => draft().update(|d| {
                    d.review = None;
                    d.error = e;
                    d.choices.clear();
                }),
                Ok((report, project)) => {
                    if let Some(result) = project {
                        match result {
                            Ok(project) => {
                                let file = report
                                    .files
                                    .iter()
                                    .find(|p| {
                                        p.ends_with("module.json5")
                                            || p.ends_with("syscap.json")
                                            || p.ends_with("app.json5")
                                    })
                                    .cloned()
                                    .unwrap_or_default();
                                scaffold::integrate(
                                    ScaffoldResult {
                                        project,
                                        file,
                                        changed_files: report.files.clone(),
                                    },
                                    name.as_deref(),
                                );
                            }
                            Err(e) => {
                                set_status_custom(e.to_string());
                                close();
                                return;
                            }
                        }
                    }
                    set_status_custom(if d.mode == Mode::Migrate {
                        nsh_core::t!("transfer.migrated")
                    } else if d.mode.export() {
                        nsh_core::t!("transfer.exported")
                    } else {
                        nsh_core::t!("transfer.imported")
                    });
                    if report.install_dependencies || report.backup.is_some() {
                        draft().update(|d| d.complete = Some(report));
                    } else {
                        close();
                    }
                }
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_dirty_check_scopes_only_exported_sources() {
        let root = PathBuf::from("/workspace/demo");
        let entry_file = root.join("entry/src/main/ets/Index.ets");
        let other_file = root.join("feature/src/main/ets/Page.ets");
        let scope_file = root.join("AppScope/resources/base/element/string.json");
        let zip_out = vec![PathBuf::from("/tmp/entry.zip")];
        let info = ProjectInfo {
            arkui_x: None,
            name: "demo".into(),
            root: root.clone(),
            bundle_name: None,
            modules: vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: root.join("entry"),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            }],
            products: Vec::new(),
            build_modes: Vec::new(),
        };

        let files_dirty_entry = vec![
            (entry_file.as_path(), true, "entry/src/main/ets/Index.ets"),
            (other_file.as_path(), false, "feature/src/main/ets/Page.ets"),
        ];
        let files_dirty_other = vec![
            (entry_file.as_path(), false, "entry/src/main/ets/Index.ets"),
            (other_file.as_path(), true, "feature/src/main/ets/Page.ets"),
        ];
        let files_dirty_scope = vec![
            (
                scope_file.as_path(),
                true,
                "AppScope/resources/base/element/string.json",
            ),
            (entry_file.as_path(), false, "entry/src/main/ets/Index.ets"),
        ];

        // Module export blocks dirty file inside module, ignores unrelated files.
        let mod_root = export_source_root(Mode::ExportModule, &info, "entry");
        assert_eq!(
            find_dirty_path(&files_dirty_entry, &zip_out, mod_root.as_deref()).as_deref(),
            Some("entry/src/main/ets/Index.ets")
        );
        assert_eq!(
            find_dirty_path(&files_dirty_other, &zip_out, mod_root.as_deref()),
            None
        );
        assert_eq!(
            find_dirty_path(&files_dirty_scope, &zip_out, mod_root.as_deref()),
            None
        );

        // AppScope export blocks dirty AppScope resource, ignores unrelated module files.
        let scope_root = export_source_root(Mode::ExportScope, &info, "");
        assert_eq!(
            find_dirty_path(&files_dirty_scope, &zip_out, scope_root.as_deref()).as_deref(),
            Some("AppScope/resources/base/element/string.json")
        );
        assert_eq!(
            find_dirty_path(&files_dirty_entry, &zip_out, scope_root.as_deref()),
            None
        );
    }
}
