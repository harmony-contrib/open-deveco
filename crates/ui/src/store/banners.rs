//! Workspace wiring for editor-pane notification banners: collect provider
//! inputs from `IdeState`, persist dismissals and run banner actions through
//! existing store/service entry points.
use std::path::{Path, PathBuf};

use nsh_core::file_dialog::{FileFilter, OpenDialog};
use open_deveco_core::{DebugBackendKind, DebugSessionStatus};

use super::*;
use crate::editor::banner::{
    Banner, BannerAction, BannerActionKind, BannerLevel, BannerStack, ProviderContext, evaluate,
    is_cmake_file, is_config_file, is_cpp_path,
};

fn cpp_attach_source(s: &IdeState, path: Option<&Path>) -> Option<String> {
    let snapshot = s.debug_snapshot.as_ref()?;
    if snapshot.backend != DebugBackendKind::LldbDap
        || !matches!(snapshot.status, DebugSessionStatus::Paused { .. })
    {
        return None;
    }
    let frame = snapshot
        .frames
        .iter()
        .find(|frame| Some(frame.id) == snapshot.selected_frame_id)?;
    let missing = frame.file.as_ref()?;
    let available = missing.is_file()
        || s.files.iter().any(|file| {
            file.full_path == *missing
                || file.full_path.ends_with(missing)
                || missing.ends_with(&file.full_path)
        });
    if available {
        return None;
    }
    let name = missing.file_name()?.to_str()?.to_owned();
    let relevant = path.is_some_and(|path| {
        is_cpp_path(path) || path == missing.as_path() || path.ends_with(missing)
    });
    relevant.then_some(name)
}

fn context(s: &IdeState, group: GroupId) -> ProviderContext {
    let file = s.pane_index(group).and_then(|index| s.files.get(index));
    let path = file.map(|file| file.full_path.clone());
    let local: &[Diagnostic] =
        if group == s.groups.focused || s.pane_index(group) == s.pane_index(s.groups.focused) {
            &s.diagnostics
        } else {
            s.groups
                .group(group)
                .map_or(&[], |group| group.diagnostics.as_slice())
        };
    let diagnostics = file
        .map(|file| {
            s.native_diagnostics
                .iter()
                .chain(local)
                .filter(|diagnostic| {
                    diagnostic.file == file.full_path
                        || diagnostic.file.ends_with(file.path.as_str())
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let sdk_roots = [
        s.toolchain.sdk_path.as_deref(),
        s.toolchain.ndk_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|root| !root.trim().is_empty())
    .map(PathBuf::from)
    .collect();
    let libraries = super::tree_view::library_roots(s);
    let sdk_version = s
        .project
        .products
        .iter()
        .find_map(|product| {
            product
                .compile_sdk_version
                .as_deref()
                .map(str::trim)
                .filter(|version| !version.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| s.sdk_active_version.clone())
        .unwrap_or_default();
    let cmake_root = path
        .as_deref()
        .and_then(|path| super::native::cmake_root_for(s, path));
    ProviderContext {
        path: path.clone(),
        project_root: s.project.root.clone(),
        content_len: file
            .and_then(|file| file.content.as_ref())
            .map_or(0, |content| content.len()),
        readonly: file.is_some_and(|file| format::read_only(s, file)),
        locked: path
            .as_deref()
            .is_some_and(|path| format::user_locked(s, path)),
        sdk_roots,
        libraries,
        sdk_version,
        config_changes: s
            .config_changes
            .iter()
            .cloned()
            .chain(
                s.files
                    .iter()
                    .filter(|file| file.dirty && is_config_file(&file.full_path))
                    .map(|file| file.full_path.clone()),
            )
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect(),
        sync_error: s.sync_error.clone(),
        cmake_changes: s
            .cmake_changes
            .iter()
            .cloned()
            .chain(
                s.files
                    .iter()
                    .filter(|file| file.dirty && is_cmake_file(&file.full_path))
                    .map(|file| file.full_path.clone()),
            )
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect(),
        cmake_root,
        diagnostics,
        cpp_attach_source: cpp_attach_source(s, path.as_deref()),
        parse_failure: false,
        simplified: path
            .as_deref()
            .is_some_and(|path| s.simplified_editors.contains(path)),
        dismissed_session: s.banner_dismissed.iter().cloned().collect(),
        dismissed_persistent: s
            .preferences
            .dismissed_editor_banners
            .iter()
            .cloned()
            .collect(),
    }
}

pub(crate) fn for_pane(split: impl Into<GroupId>) -> BannerStack {
    let group = split.into();
    let ctx = state().with(|s| context(s, group));
    let mut stack = evaluate(&ctx);
    let plugin_items = crate::plugins::banners::for_pane(group, ctx.path.as_deref());
    if plugin_items.is_empty() {
        return stack;
    }
    let mut combined = stack.banners;
    for item in plugin_items {
        if ctx.dismissed_session.contains(&item.id) || ctx.dismissed_persistent.contains(&item.id) {
            continue;
        }
        let level = match item.severity {
            open_deveco_core::plugin::ui::BannerSeverity::Info => BannerLevel::Info,
            open_deveco_core::plugin::ui::BannerSeverity::Warning => BannerLevel::Warning,
            open_deveco_core::plugin::ui::BannerSeverity::Error => BannerLevel::Error,
        };
        let actions = item
            .actions
            .into_iter()
            .map(|act| {
                BannerAction::plugin(
                    act.command.clone(),
                    act.label,
                    item.plugin_id.clone(),
                    act.command,
                )
            })
            .collect();
        combined.push(Banner::from_plugin(
            item.id,
            level,
            item.message,
            actions,
            item.dismissible,
            item.persistent_dismiss,
        ));
    }
    stack = BannerStack::from_banners(combined);
    stack
}

pub(crate) fn simplified(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    state().with(|s| {
        s.pane_index(group)
            .and_then(|index| s.files.get(index))
            .is_some_and(|file| s.simplified_editors.contains(&file.full_path))
    })
}

pub(crate) fn dismiss_session(id: &str) {
    state().update(|s| {
        s.banner_dismissed.insert(id.to_owned());
    });
}

pub(crate) fn dismiss_persistent(id: &str) {
    super::settings::quick_preference(|prefs| {
        prefs.dismissed_editor_banners.insert(id.to_owned());
    });
}

pub(crate) fn perform(split: impl Into<GroupId>, action: BannerActionKind) {
    let group = split.into();
    match action {
        BannerActionKind::SyncNow => super::trigger_sync(),
        BannerActionKind::OpenLogs => crate::maintenance::logs(),
        BannerActionKind::OpenProjectStructure => crate::windows::signing::open_structure(),
        BannerActionKind::IgnoreConfigChanges(path) => {
            let config = format!("config-file-changed:{}", path.display());
            let lock = format!("package-lock-changed:{}", path.display());
            state().update(|s| {
                s.config_changes.clear();
                s.banner_dismissed.insert(config);
                s.banner_dismissed.insert(lock);
            });
        }
        BannerActionKind::ReloadCmake(root) => {
            let _ = super::native::reload_cmake(&root);
        }
        BannerActionKind::OpenResourceMatrix(target) => {
            crate::windows::resources::open_table(Some(target.directory), target.kind.as_str());
        }
        BannerActionKind::OpenTranslationsEditor(directory) => {
            crate::windows::resources::string_tabs::open(group.legacy_split(), directory);
        }
        BannerActionKind::NavigateToSource(path) => navigate_to_source(&path),
        BannerActionKind::ToggleSimpleHighlighting(path) => {
            state().update(|s| {
                if !s.simplified_editors.remove(&path) {
                    s.simplified_editors.insert(path);
                }
            });
        }
        BannerActionKind::AiFix(diagnostic) => super::ai::fix(diagnostic),
        BannerActionKind::OpenProblems => {
            state().update(|s| s.open_tool(BottomTab::Problems));
        }
        BannerActionKind::OpenClangdSettings => {
            super::select_settings_page(SettingsPage::Clangd);
        }
        BannerActionKind::AttachSources(name) => choose_source(name),
        BannerActionKind::UnlockFile(path) => {
            state().update(|s| super::format::set_locked(s, &path, false));
        }
        BannerActionKind::Plugin { plugin_id, command } => {
            crate::plugins::banners::invoke_banner_action(group, &plugin_id, &command);
        }
    }
}

fn declaration_candidates(path: &Path) -> Vec<PathBuf> {
    let text = path.to_string_lossy();
    let mut candidates = Vec::new();
    for suffix in [".d.ets", ".d.ts", ".d.mts", ".d.cts"] {
        if let Some(stem) = text.strip_suffix(suffix) {
            for extension in ["ets", "ts", "js", "mts", "cts"] {
                candidates.push(PathBuf::from(format!("{stem}.{extension}")));
            }
        }
    }
    candidates
}

fn navigate_to_source(path: &Path) {
    let candidates = declaration_candidates(path);
    let source = state().with_untracked(|s| {
        candidates
            .iter()
            .find(|candidate| {
                candidate.is_file() || s.files.iter().any(|file| file.full_path == **candidate)
            })
            .cloned()
    });
    if let Some(source) = source {
        super::open_diagnostic_location(source, 1, 1);
    } else {
        super::open_path_in_file_manager(path);
    }
}

fn choose_source(_name: String) {
    let root = current_project_root();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("editor.banner.choose_source"))
                .filter(FileFilter::new(
                    "C/C++",
                    ["c", "cc", "cpp", "cxx", "h", "hh", "hpp", "hxx"],
                ));
            let picked = pick_paths(dialog).await;
            if root != current_project_root() {
                return;
            }
            match picked {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        super::open_diagnostic_location(path, 1, 1);
                    }
                }
                Ok(None) => {}
                Err(error) => set_status_custom(error.to_string()),
            }
        });
    });
}

/// Remember project configuration and CMake edits so the editor pane can offer
/// sync/reload banners until the user acts on them.
/// Clear pending configuration changes when a sync starts and suppress the
/// banner for open configuration files until the next edit re-enables it.
pub(crate) fn sync_started(s: &mut IdeState) {
    let ids = s
        .files
        .iter()
        .filter(|file| is_config_file(&file.full_path))
        .flat_map(|file| {
            let path = file.full_path.display();
            [
                format!("config-file-changed:{path}"),
                format!("package-lock-changed:{path}"),
            ]
        })
        .collect::<Vec<_>>();
    s.config_changes.clear();
    s.sync_error = None;
    s.banner_dismissed.remove("sync-failed");
    s.banner_dismissed.extend(ids);
}

pub(crate) fn note_edit(s: &mut IdeState, path: &Path) {
    if is_config_file(path) {
        s.config_changes.insert(path.to_owned());
        let config = format!("config-file-changed:{}", path.display());
        let lock = format!("package-lock-changed:{}", path.display());
        s.banner_dismissed.retain(|id| id != &config && id != &lock);
    }
    if is_cmake_file(path) {
        s.cmake_changes.insert(path.to_owned());
        let cmake = format!("cmake-changed:{}", path.display());
        s.banner_dismissed.retain(|id| id != &cmake);
    }
}

pub(crate) fn note_watched(s: &mut IdeState, paths: &[PathBuf]) {
    for path in paths {
        if is_config_file(path) || is_cmake_file(path) {
            note_edit(s, path);
        }
    }
}

#[cfg(test)]
pub(crate) fn seed_editor_document(path: &str, content: &str) {
    state().update(|s| {
        let full_path = PathBuf::from(path);
        let relative = open_deveco_core::path::to_posix_rel_path(&s.project.root, &full_path)
            .unwrap_or_else(|| path.to_owned());
        let name = full_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file")
            .to_owned();
        let language = super::editor::language_for_prefs(&full_path, &s.preferences);
        s.screen = AppScreen::Workspace;
        s.files = vec![FileEntry {
            full_path,
            path: relative.into(),
            display_name: name.into(),
            language,
            content: Some(content.to_owned().into()),
            dirty: false,
            pinned: false,
        }];
        s.open_tabs = vec![0];
        s.active_file_index = Some(0);
        s.split_mode = None;
        s.split_file_index = None;
        s.groups = Default::default();
        s.diagnostics.clear();
        s.native_diagnostics.clear();
    });
}

#[cfg(test)]
pub(crate) fn seed_pane_diagnostics(diagnostics: Vec<Diagnostic>) {
    state().update(|s| s.diagnostics = diagnostics);
}

#[cfg(test)]
pub(crate) fn seed_sdk(root: &str, version: &str) {
    state().update(|s| {
        s.toolchain.sdk_path = Some(root.to_owned());
        s.project.products = vec![open_deveco_core::ProductInfo {
            name: "default".into(),
            compile_sdk_version: Some(version.to_owned()),
            ..Default::default()
        }];
    });
}
