use super::{commands::dispatch, controller::catalog, editor::Target};
use crate::{
    app_menu::{Item, command},
    services::app_services,
    store,
};
use nsh_core::prelude::*;

/// Resolve focus at invocation, not when the workspace shell was constructed.
pub(crate) fn menu_revision() -> u64 {
    catalog().generation
}
pub(crate) fn main_menu(location: &'static str) -> Vec<(String, bool, impl Fn() + 'static)> {
    let snapshot = catalog();
    snapshot
        .actions(location, &Target::focused().context())
        .into_iter()
        .map(|action| {
            let name = action
                .command
                .localized_title(store::ui_language().tag())
                .to_owned();
            let id = action.command.id.clone();
            (name, action.enabled, move || {
                dispatch(location, &Target::focused(), &id);
            })
        })
        .collect()
}

pub(crate) fn native_tools(run_menu: bool) -> Vec<Item> {
    let mut items = Vec::new();
    if !catalog().workspace_active {
        return items;
    }
    let running = store::tool_running();
    if running && !run_menu {
        items.push(command(
            nsh_core::t!("plugin_tools.cancel").to_string(),
            true,
            store::cancel_tool,
        ));
    }
    let root = store::current_project_root();
    for action in app_services().plugin_tools.actions(&root) {
        if action.test_debug.is_some() {
            continue;
        }
        let belongs_to_run =
            action.debugger || matches!(action.point.as_str(), "run.task" | "test.runner");
        if run_menu != belongs_to_run {
            continue;
        }
        if items.is_empty() {
            items.push(Item::separator());
        }
        if action.test_coverage {
            let runner = action.clone();
            let title = SharedString::from(format!(
                "{} · {}",
                action.title,
                nsh_core::t!("coverage.run")
            ));
            items.push(command(title.to_string(), !running, move || {
                store::run_coverage(runner.clone())
            }));
            if action.coverage_only {
                continue;
            }
        }
        let discover = action.test_cases.then(|| action.clone());
        let title = SharedString::from(format!("{} · {}", action.title, action.point));
        items.push(command(title.to_string(), !running, move || {
            store::launch_tool(action.clone())
        }));
        if let Some(action) = discover {
            let title = SharedString::from(format!(
                "{} · {}",
                action.title,
                nsh_core::t!("plugin_tools.discover")
            ));
            items.push(command(title.to_string(), !running, move || {
                store::discover_tests(action.clone())
            }));
        }
    }
    items
}
