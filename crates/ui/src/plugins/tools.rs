use super::{commands::dispatch, controller::catalog, editor::Target};
use crate::{
    controls::{menu_action, menu_divider},
    i18n::tr,
    services::app_services,
    store,
};
use nsh_core::prelude::*;

/// Resolve focus at invocation, not when the workspace shell was constructed.
pub(crate) fn main_menu(location: &'static str) -> AnyElement {
    dynamic(move || {
        let snapshot = catalog();
        let mut items = Vec::new();
        if snapshot.menus.iter().any(|m| m.location == location) {
            for action in snapshot.actions(location, &Target::focused().context()) {
                if items.is_empty() {
                    items.push(menu_divider().into_element());
                }
                let label = SharedString::from(
                    action
                        .command
                        .localized_title(store::ui_language().tag())
                        .to_owned(),
                );
                items.push(
                    menu_action(label, move || {
                        dispatch(location, &Target::focused(), &action.command.id)
                    })
                    .disabled(!action.enabled)
                    .into_element(),
                );
            }
        }
        items
    })
}

pub(crate) fn native_tools(run_menu: bool) -> AnyElement {
    dynamic(move || {
        let mut items = Vec::new();
        if !catalog().workspace_active {
            return items;
        }
        let running = store::tool_running();
        if running && !run_menu {
            items.push(menu_action(tr("plugin_tools.cancel"), store::cancel_tool).into_element());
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
                items.push(menu_divider().into_element());
            }
            if action.test_coverage {
                let runner = action.clone();
                let title = SharedString::from(format!(
                    "{} · {}",
                    action.title,
                    nsh_core::t!("coverage.run")
                ));
                items.push(
                    menu_action(title, move || store::run_coverage(runner.clone()))
                        .disabled(running)
                        .into_element(),
                );
                if action.coverage_only {
                    continue;
                }
            }
            let discover = action.test_cases.then(|| action.clone());
            let title = SharedString::from(format!("{} · {}", action.title, action.point));
            items.push(
                menu_action(title, move || store::launch_tool(action.clone()))
                    .disabled(running)
                    .into_element(),
            );
            if let Some(action) = discover {
                let title = SharedString::from(format!(
                    "{} · {}",
                    action.title,
                    nsh_core::t!("plugin_tools.discover")
                ));
                items.push(
                    menu_action(title, move || store::discover_tests(action.clone()))
                        .disabled(running)
                        .into_element(),
                );
            }
        }
        items
    })
}
