//! Bridge the creation dialogs and the current editor session.
use std::path::{Path, PathBuf};

use open_deveco_core::{
    ModuleTemplate, NewAbilityConfig, NewInsightIntentConfig, NewKitConfig, NewModuleConfig,
    NewNapiConfig, NewPageConfig, NewStartupTaskConfig, NewWorkerConfig, PageKind, ProjectInfo,
    RunConfigurations, ScaffoldResult, TaskContext,
};

use super::*;

/// Resolve only the selected physical tree node, keeping attachment slot prefixes.
pub(crate) fn menu_directory() -> Option<String> {
    let selected = tree_ops::new_selection()?;
    state().with_untracked(|s| {
        let node = s.tree_nodes.iter().find(|node| node.id == selected)?;
        if tree_view::external(&node.id) {
            return None;
        }
        Some(if node.is_dir {
            node.id.to_string()
        } else {
            node.id
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_owned())
                .unwrap_or_default()
        })
    })
}

pub(crate) fn context(tree_dir: Option<&str>) -> Result<(ProjectInfo, PathBuf, String), String> {
    let (root, dir) = if let Some(id) = tree_dir {
        let (root, relative) =
            project::tree_target(id).ok_or_else(|| nsh_core::t!("scaffold.no_module"))?;
        (root.clone(), root.join(relative))
    } else {
        state().with_untracked(|s| {
            let root = s.project.root.clone();
            let dir = s
                .active_file_index
                .and_then(|i| s.files.get(i))
                .and_then(|f| f.full_path.parent())
                .filter(|p| p.starts_with(&root))
                .unwrap_or(&root);
            (root.clone(), dir.to_owned())
        })
    };
    let info = if root == current_project_root() {
        state().with_untracked(|s| s.project.clone())
    } else {
        app_services()
            .project
            .detect_project(&root)
            .map_err(|e| e.to_string())?
    };
    let selected = state().with_untracked(|s| configurations::active(s).module_name.clone());
    Ok((info, dir, selected))
}

/// Detection may add a fallback build product. A new module can only
/// reference products actually declared in the profile it is going to edit.
pub(crate) fn module_context(
    tree_dir: Option<&str>,
) -> Result<(ProjectInfo, PathBuf, String), String> {
    let (mut info, dir, active) = context(tree_dir)?;
    let structure = app_services()
        .project
        .project_structure(&info.root)
        .map_err(|e| e.to_string())?;
    info.products = structure.products;
    Ok((info, dir, active))
}

pub(crate) fn page_sources() -> Vec<PathBuf> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .filter(|f| f.full_path.extension().is_some_and(|ext| ext == "ets"))
            .map(|f| f.full_path.clone())
            .collect()
    })
}

pub(crate) enum Request {
    Module(NewModuleConfig),
    Page(NewPageConfig),
    Ability(NewAbilityConfig),
    Widget(open_deveco_core::NewWidgetConfig),
    Kit(NewKitConfig),
    Napi(NewNapiConfig),
    Worker(NewWorkerConfig),
    Intent(NewInsightIntentConfig),
    Startup(NewStartupTaskConfig),
}

fn affects(request: &Request, project: &ProjectInfo, path: &Path) -> bool {
    let module = match request {
        Request::Module(c) => {
            return (c.template == open_deveco_core::ModuleTemplate::AtomicService
                && path == project.root.join("AppScope/app.json5"))
                || path == project.root.join("build-profile.json5")
                || path == project.root.join("oh-package.json5");
        }
        Request::Page(c) if matches!(c.kind, PageKind::Component | PageKind::Package) => {
            return false;
        }
        Request::Page(c) => &c.module,
        Request::Ability(c) => &c.module,
        Request::Widget(c) => &c.module,
        Request::Kit(c) => &c.module,
        Request::Napi(c) => &c.module,
        Request::Worker(c) => &c.module,
        Request::Intent(c) => &c.module,
        Request::Startup(c) => &c.module,
    };
    project
        .modules
        .iter()
        .find(|m| &m.name == module)
        .is_some_and(|m| {
            if matches!(request, Request::Worker(_) | Request::Napi(_)) {
                return path == m.root.join("build-profile.json5")
                    || matches!(request, Request::Napi(_))
                        && path == m.root.join("oh-package.json5");
            }
            let main = m.root.join("src/main");
            path == main.join("module.json5")
                || path.starts_with(main.join("resources/base/profile"))
        })
}

pub(crate) fn module_needs_cmake(template: ModuleTemplate) -> bool {
    matches!(
        template,
        ModuleTemplate::NativeCpp
            | ModuleTemplate::NativeEntry(_)
            | ModuleTemplate::NativeFeature(_)
            | ModuleTemplate::NativeHar(_)
            | ModuleTemplate::NativeHsp(_)
    )
}

pub(crate) fn submit(
    project: &ProjectInfo,
    request: Request,
    task: TaskContext,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    if task.cancelled() {
        done(Err(nsh_core::t!("status.task_stopped")));
        return;
    }
    if !workspace_folders().contains(&project.root) {
        done(Err(nsh_core::t!("scaffold.no_module")));
        return;
    }
    if let Some(path) = state().with_untracked(|s| {
        s.files
            .iter()
            .find(|f| f.dirty && affects(&request, project, &f.full_path))
            .map(|f| f.path.clone())
    }) {
        done(Err(format!(
            "{} {path}",
            nsh_core::t!("scaffold.save_first")
        )));
        return;
    }
    let root = project.root.clone();
    let service = app_services().project;
    let (new_module, sync, cmake) = match &request {
        Request::Module(c) => (Some(c.name.clone()), true, module_needs_cmake(c.template)),
        _ => (None, false, false),
    };
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let worker = task.clone();
            let result = blocking(move || match request {
                Request::Module(c) => service.add_module_with_progress(&root, &c, &worker),
                Request::Page(c) => service.add_page_with_progress(&root, &c, &worker),
                Request::Ability(c) => service.add_ability_with_progress(&root, &c, &worker),
                Request::Widget(c) => service.add_widget_with_progress(&root, &c, &worker),
                Request::Kit(c) => service.add_kit_with_progress(&root, &c, &worker),
                Request::Napi(c) => service.add_napi_with_progress(&root, &c, &worker),
                Request::Worker(c) => service.add_worker(&root, &c),
                Request::Intent(c) => service.add_insight_intent(&root, &c),
                Request::Startup(c) => service.add_startup_task(&root, &c),
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            if task.cancelled() {
                done(Err(nsh_core::t!("status.task_stopped")));
                return;
            }
            match result {
                Ok(result) => {
                    if current_screen() == AppScreen::Workspace
                        && workspace_folders().contains(&result.project.root)
                    {
                        integrate_with_sync(result, new_module.as_deref(), sync, cmake);
                    }
                    done(Ok(()));
                }
                Err(e) => done(Err(e)),
            }
        });
    });
}

fn insert_profile(project: &ProjectInfo, profiles: &mut RunConfigurations, name: &str) {
    let Some(mut item) = configurations::defaults(project)
        .items
        .into_iter()
        .find(|item| item.module_name == name)
    else {
        return;
    };
    if let Some(active) = profiles.items.get(profiles.active) {
        configurations::choose_product(project, &mut item, &active.product_name);
    }
    let mut suffix = 2;
    while profiles.items.iter().any(|c| c.name == item.name) {
        item.name = format!("{name} ({suffix})");
        suffix += 1;
    }
    profiles.items.push(item);
}

pub(crate) fn sync_after_create(root: &Path, configure_cpp: bool) {
    if current_screen() == AppScreen::Workspace && current_project_root() == root {
        super::build::sync_after_create(root, configure_cpp);
    }
}

pub(super) fn integrate(result: ScaffoldResult, new_module: Option<&str>) {
    integrate_with_sync(result, new_module, false, false);
}

pub(super) fn integrate_with_sync(
    result: ScaffoldResult,
    new_module: Option<&str>,
    sync: bool,
    cmake: bool,
) {
    let services = app_services();
    let primary = result.project.root == current_project_root();
    let root = result.project.root.clone();
    let previous = configurations::active_product();
    let mut save = None;
    state().update(|s| {
        if primary {
            let first =
                s.project.modules.is_empty() && s.profiles == configurations::defaults(&s.project);
            s.project = result.project;
            if let Some(name) = new_module {
                if first {
                    s.profiles = configurations::defaults(&s.project);
                } else {
                    insert_profile(&s.project, &mut s.profiles, name);
                }
                save = Some(s.profiles.clone());
            }
        }
        // Only refresh files touched by the wizard. An unrelated, dirty tab
        // and its undo history must survive creation.
        for f in &mut s.files {
            if f.dirty || f.content.is_none() || !result.changed_files.contains(&f.full_path) {
                continue;
            }
            match services.project.read_project_file(&f.full_path) {
                Ok(content) => {
                    if let Err(e) = services
                        .lsp
                        .change_document(&f.full_path, f.language, &content)
                    {
                        log::warn!("Scaffold document refresh: {e}");
                    }
                    f.content = Some(content.into());
                }
                Err(e) => log::warn!("Scaffold reload: {e}"),
            }
        }
    });
    super::migration::product_changed(&previous);
    project::refresh_workspace_tree_inner(&format!(
        "[project] {}",
        nsh_core::t!("activity.sources_created")
    ));
    if primary && new_module.is_some() {
        refresh_ohpm_modules();
    }
    if let Some(index) =
        state().with_untracked(|s| s.files.iter().position(|f| f.full_path == result.file))
    {
        select_file(index);
        locate_active_file();
    }
    if let Some(profiles) = save {
        configurations::persist(profiles);
    }
    if sync
        && primary
        && current_screen() == AppScreen::Workspace
        && workspace_folders().contains(&root)
    {
        super::build::sync_after_create(&root, cmake);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{
        BuildTarget, ModuleInfo, ModuleKind, ModuleTargetInfo, ProductInfo, RunConfiguration,
    };

    #[test]
    fn adding_library_preserves_custom_profile_and_selects_only_applicable_target() {
        let project = ProjectInfo {
            arkui_x: None,
            name: "demo".into(),
            root: "/demo".into(),
            bundle_name: None,
            build_modes: vec![],
            products: ["free", "pro"]
                .into_iter()
                .map(|name| ProductInfo {
                    name: name.into(),
                    ..Default::default()
                })
                .collect(),
            modules: vec![ModuleInfo {
                name: "store".into(),
                root: "/demo/store".into(),
                kind: ModuleKind::Har,
                abilities: vec![],
                device_types: vec![],
                targets: vec![ModuleTargetInfo {
                    name: "paid".into(),
                    apply_to_products: vec!["pro".into()],
                }],
            }],
        };
        let active = RunConfiguration {
            name: "store".into(),
            product_name: "free".into(),
            ..Default::default()
        };
        let mut profiles = RunConfigurations {
            items: vec![active.clone()],
            active: 0,
        };
        insert_profile(&project, &mut profiles, "store");
        profiles.validate().unwrap();
        assert_eq!(profiles.items[profiles.active], active);
        let added = &profiles.items[1];
        assert_eq!(added.name, "store (2)");
        assert_eq!(added.module_name, "store");
        assert_eq!(added.target, BuildTarget::Har);
        assert_eq!(added.product_name, "pro");
        assert_eq!(added.target_name, "paid");
    }
}
