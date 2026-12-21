//! Welcome transfer sessions publish only the groups explicitly confirmed in the review.
use super::*;
use crate::{
    controls::primary_button,
    store::ide_maintenance,
    windows::{tool_window, window_title_bar},
};
use nsh_core::{
    desktop::WindowKind,
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
};
use open_deveco_core::{IdePreferences, PortableIdeSettings};
use std::path::PathBuf;

mod export;
mod preview;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Import,
    Export,
    Restore,
}

impl Action {
    fn title(self) -> &'static str {
        match self {
            Self::Import => "ide_maintenance.import_title",
            Self::Export => "ide_maintenance.export_title",
            Self::Restore => "ide_maintenance.restore_title",
        }
    }
}

#[derive(Clone)]
struct Plan {
    action: Action,
    original: PortableIdeSettings,
    incoming: PortableIdeSettings,
    selected: [bool; 3],
    path: Option<PathBuf>,
    busy: bool,
    error: Option<String>,
}

impl Plan {
    fn selected(&self) -> PortableIdeSettings {
        let mut next = self.incoming.clone();
        if !self.selected[0] {
            next.appearance = None;
        }
        if !self.selected[1] {
            next.editor = None;
        }
        if !self.selected[2] {
            next.workspace = None;
        }
        next
    }
    fn available(&self) -> [bool; 3] {
        [
            self.incoming.appearance.is_some(),
            self.incoming.editor.is_some(),
            self.incoming.workspace.is_some(),
        ]
    }
}

#[derive(Clone, Default)]
struct Dialog {
    generation: u64,
    plan: Option<Plan>,
}

fn dialog() -> Signal<Dialog> {
    projects::local()
}
fn action() -> Option<Action> {
    dialog().with(|s| s.plan.as_ref().map(|p| p.action))
}
pub(super) fn is_open() -> bool {
    action().is_some()
}
fn busy() -> bool {
    dialog().with(|s| s.plan.as_ref().is_some_and(|p| p.busy))
}

fn edit(f: impl FnOnce(&mut Plan)) {
    dialog().update(|s| {
        if let Some(plan) = &mut s.plan {
            f(plan);
        }
    });
}

fn close() {
    dialog().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.plan = None;
    });
}

fn open(action: Action, settings: Option<PortableIdeSettings>, path: Option<PathBuf>) {
    let original = PortableIdeSettings::from(&store::preferences());
    let mut plan = Plan {
        action,
        incoming: settings.unwrap_or_else(|| original.clone()),
        original,
        path,
        selected: [false; 3],
        busy: false,
        error: None,
    };
    plan.selected = plan.available();
    dialog().update(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.plan = Some(plan);
    });
}

fn fail(error: impl ToString) {
    edit(|p| {
        p.busy = false;
        p.error = Some(error.to_string());
    });
}

fn current(generation: u64) -> bool {
    store::current_screen() == store::AppScreen::Welcome
        && dialog().with_untracked(|s| s.generation == generation)
}

pub(crate) fn import_settings() {
    if store::current_screen() != store::AppScreen::Welcome || is_open() {
        return;
    }
    close();
    let generation = dialog().with_untracked(|s| s.generation);
    let project = app_services().project;
    plugins::app_owner().run(|| {
        spawn(async move {
            let picker = OpenDialog::files()
                .title(nsh_core::t!("ide_maintenance.import_title"))
                .filter(FileFilter::new("ZIP / JSON", ["zip", "json"]));
            let selected = pick_paths(picker).await;
            if !current(generation) {
                return;
            }
            let path = match selected {
                Ok(Some(paths)) => paths.into_iter().next(),
                Ok(None) => None,
                Err(e) => {
                    show(Notice::Message(
                        "ide_maintenance.import_title",
                        e.to_string(),
                    ));
                    return;
                }
            };
            let Some(path) = path else {
                return;
            };
            let file = path.clone();
            let result = blocking(move || project.read_ide_settings(&file)).await;
            if !current(generation) {
                return;
            }
            match result {
                Ok(Ok(data)) => open(Action::Import, Some(data), Some(path)),
                Ok(Err(e)) => show(Notice::Message(
                    "ide_maintenance.import_title",
                    e.to_string(),
                )),
                Err(e) => show(Notice::Message(
                    "ide_maintenance.import_title",
                    e.to_string(),
                )),
            }
        })
    });
}

pub(crate) fn export_settings() {
    if store::current_screen() == store::AppScreen::Welcome && !is_open() {
        let path = open_deveco_core::AppPaths::discover()
            .config_dir
            .join("settings.zip");
        open(Action::Export, None, Some(path));
    }
}
pub(crate) fn restore_settings() {
    if store::current_screen() == store::AppScreen::Welcome && !is_open() {
        open(
            Action::Restore,
            Some(PortableIdeSettings::from(&IdePreferences::default())),
            None,
        );
    }
}
fn apply() {
    let Some(plan) = dialog().with_untracked(|s| s.plan.clone()) else {
        return;
    };
    if store::current_screen() != store::AppScreen::Welcome
        || plan.busy
        || !plan.selected.contains(&true)
    {
        return;
    }
    let settings = plan.selected();
    match plan.action {
        Action::Export => export::write(plan.path, settings),
        Action::Import | Action::Restore => {
            match ide_maintenance::apply_settings(&plan.original, &settings) {
                Ok(()) => {
                    close();
                    let msg = nsh_core::t!("ide_maintenance.applied");
                    store::notices::post(store::notices::Level::Success, msg, None);
                }
                Err(e) => fail(e),
            }
        }
    }
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let title = || action().map(|a| tr(a.title())()).unwrap_or_default();
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(Lucide::Settings, title, None))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .p_4()
                .gap_3()
                .child(preview::body())
                .child(when(
                    || dialog().with(|s| s.plan.as_ref().is_some_and(|p| p.error.is_some())),
                    || {
                        text(|| {
                            dialog().with(|s| {
                                s.plan
                                    .as_ref()
                                    .and_then(|p| p.error.clone())
                                    .unwrap_or_default()
                            })
                        })
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                    },
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(when(|| action() == Some(Action::Export), export::selection))
                        .child(view().flex_1())
                        .child(secondary_button(tr("modals.cancel"), close).test_id("ide-cancel"))
                        .child(
                            primary_button(
                                || {
                                    tr(match action() {
                                        Some(Action::Export) => "modals.ok",
                                        Some(Action::Restore) => "ide_maintenance.restore_button",
                                        _ => "ide_maintenance.import_button",
                                    })()
                                },
                                apply,
                            )
                            .test_id("ide-confirm")
                            .disabled(|| {
                                dialog().with(|s| {
                                    s.plan.as_ref().is_none_or(|p| {
                                        p.busy
                                            || !p.selected.contains(&true)
                                            || (p.action == Action::Export
                                                && p.path
                                                    .as_ref()
                                                    .is_none_or(|p| p.as_os_str().is_empty()))
                                    })
                                })
                            }),
                        ),
                ),
        )
}

pub(super) fn windows() -> impl IntoElement {
    cleanup(close);
    let title = || {
        action()
            .map(|a| nsh_core::t!(a.title()))
            .unwrap_or_default()
    };
    view()
        .child(tool_window(
            "ide-settings-transfer",
            WindowKind::Dialog,
            (650., 486.),
            title,
            || action().is_some_and(|a| matches!(a, Action::Import | Action::Restore)),
            |open| {
                if !open && action().is_some_and(|a| matches!(a, Action::Import | Action::Restore))
                {
                    close();
                }
            },
            content,
        ))
        .child(tool_window(
            "ide-export",
            WindowKind::Dialog,
            (562., 328.),
            title,
            || action() == Some(Action::Export),
            |open| {
                if !open && action() == Some(Action::Export) {
                    close();
                }
            },
            content,
        ))
}
