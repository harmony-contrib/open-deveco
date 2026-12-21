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
    let actions = if catalog().workspace_active {
        app_services()
            .plugin_tools
            .actions(&store::current_project_root())
    } else {
        Vec::new()
    };
    tool_items(run_menu, store::tool_running(), actions)
}

fn tool_items(
    run_menu: bool,
    running: bool,
    actions: Vec<open_deveco_core::plugin::ToolAction>,
) -> Vec<Item> {
    let mut items = Vec::new();
    if running {
        items.push(Item::separator());
        items.push(command(
            nsh_core::t!("plugin_tools.cancel").to_string(),
            true,
            store::cancel_tool,
        ));
    }
    for action in actions {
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
        items.push(command(action.title.clone(), !running, move || {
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

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::plugin::ToolAction;

    #[component]
    fn RunningTaskMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let task = ToolAction {
            id: "example.check".into(),
            title: "Inspect package".into(),
            point: "run.task".into(),
            generation: 1,
            debugger: false,
            test_cases: false,
            test_coverage: false,
            coverage_only: false,
            test_debug: None,
            discovery_events: vec![],
        };
        let menu = |title: &'static str, run| {
            crate::controls::top_menu(
                title,
                tool_items(run, true, vec![task.clone()])
                    .into_iter()
                    .map(Item::custom)
                    .collect(),
            )
        };
        view()
            .flex_row()
            .child(menu("Run", true))
            .child(menu("Tools", false))
    }

    #[test]
    fn both_menus_can_cancel_and_the_run_menu_hides_extension_ids() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<RunningTaskMenus>(),
        ))
        .unwrap();
        ui.wait_for("Run")?;
        ui.press("Run")?;
        ui.wait_for("Cancel Plugin Task")?;
        ui.wait_for("Inspect package")?;
        assert!(
            !ui.screen()
                .texts()
                .iter()
                .any(|line| line.contains("run.task"))
        );
        ui.press_key("escape")?;
        ui.press("Tools")?;
        ui.wait_for("Cancel Plugin Task")?;
        assert!(!ui.screen().matches("Inspect package")?);
        Ok(())
    }
}
