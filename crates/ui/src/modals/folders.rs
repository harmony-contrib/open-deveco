//! Project folder selection on hosts whose document picker cannot return directories.
use std::path::PathBuf;

use nsh_base::theme;
use nsh_core::{desktop::WindowKind, file_dialog::OpenDialog, prelude::*};

use super::dialogs::{dialog_footer, dialog_surface};
use crate::{
    controls::{
        button, icon_button, lucide_icon, modal_backdrop, modal_shell, primary_button,
        secondary_button, text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};

#[derive(Clone, Default)]
struct Browser {
    open: bool,
    location: String,
    folders: Vec<PathBuf>,
    error: String,
    on_select: Option<fn(String)>,
}

fn browser() -> Signal<Browser> {
    crate::projects::local::<Browser>()
}

pub(crate) fn is_open() -> bool {
    browser().with(|s| s.open)
}

fn close() {
    browser().set(Browser::default());
}

pub(crate) fn choose(path: PathBuf, on_select: Option<fn(String)>) {
    browser().set(Browser {
        open: true,
        on_select,
        ..Default::default()
    });
    navigate(open_deveco_core::path::expand_user_input_path(
        &path.to_string_lossy(),
    ));
}

fn navigate(path: PathBuf) {
    let children = app_services().project.child_directories(&path);
    browser().update(|s| {
        s.location = path.display().to_string();
        match children {
            Ok(paths) => {
                s.error.clear();
                s.folders = paths;
            }
            Err(error) => {
                s.error = error.to_string();
                s.folders.clear();
            }
        }
    });
}

fn path() -> PathBuf {
    browser().with(|s| open_deveco_core::path::expand_user_input_path(s.location.trim()))
}

fn confirm() {
    let chosen = path();
    navigate(chosen.clone());
    if browser().with_untracked(|s| !s.error.is_empty()) {
        return;
    }
    let callback = browser().with_untracked(|s| s.on_select);
    close();
    if let Some(accept) = callback {
        accept(chosen.display().to_string());
    } else {
        store::import_and_open_project(chosen);
    }
}

fn system_picker() {
    spawn(async move {
        let picked = pick_paths(OpenDialog::folders().title(nsh_core::t!("modals.location"))).await;
        if is_open() {
            match picked {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        navigate(path);
                    }
                }
                Ok(None) => {}
                Err(error) => browser().update(|s| s.error = error.to_string()),
            }
        }
    });
}

fn content() -> impl IntoElement {
    let selecting = browser().with_untracked(|s| s.on_select.is_some());
    super::dismiss_on_escape(close);
    let body = if selecting {
        dialog_surface(Lucide::FolderOpen, "modals.location")
    } else {
        modal_shell(670.)
            .h(px(470.))
            .gap_0()
            .child(tool_title(Lucide::FolderOpen, tr("welcome.open_project")))
    };
    body.child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_1()
            .p_3()
            .child(
                icon_button(
                    Lucide::House,
                    tr("modals.projects_home"),
                    || false,
                    || {
                        if let Some(home) = app_services().project.project_directory() {
                            navigate(home.to_path_buf());
                        }
                    },
                )
                .disabled(|| app_services().project.project_directory().is_none()),
            )
            .child(
                icon_button(
                    Lucide::ArrowUp,
                    tr("modals.parent_folder"),
                    || false,
                    || {
                        if let Some(dir) = path().parent() {
                            navigate(dir.to_path_buf());
                        }
                    },
                )
                .disabled(|| path().parent().is_none_or(|p| p.as_os_str().is_empty())),
            )
            .child(
                text_field()
                    .flex_1()
                    .min_w(px(0.))
                    .auto_focus(true)
                    .value(|| browser().with(|s| s.location.clone()))
                    .on_change(|value: &str| browser().update(|s| s.location = value.to_owned()))
                    .on_submit(|value: &str| {
                        navigate(open_deveco_core::path::expand_user_input_path(value.trim()))
                    }),
            )
            .child(secondary_button(tr("modals.browse"), system_picker)),
    )
    .child(
        scroll().flex_1().w_full().min_h(px(0.)).child(
            view()
                .w_full()
                .flex_col()
                .px_3()
                .child(when(
                    || browser().with(|s| !s.error.is_empty()),
                    || {
                        text(|| browser().with(|s| SharedString::from(s.error.clone())))
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(when(
                    || browser().with(|s| s.error.is_empty() && s.folders.is_empty()),
                    || {
                        text(tr("modals.empty_folders"))
                            .p_2()
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(each(
                    || browser().with(|s| s.folders.clone()),
                    |p| p.clone(),
                    |entry, _| {
                        let path = entry.get_untracked();
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        button()
                            .test_id(&format!("folder-select:{name}"))
                            .on_press(move || navigate(path.clone()))
                            .w_full()
                            .h(px(30.))
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap_2()
                            .px_2()
                            .hover(|v| v.bg(|| theme().accent))
                            .child(lucide_icon(Lucide::Folder, 15., || {
                                color(theme().muted_foreground)
                            }))
                            .child(text(name).flex_1().truncate())
                            .child(lucide_icon(Lucide::ChevronRight, 13., || {
                                color(theme().muted_foreground)
                            }))
                    },
                )),
        ),
    )
    .child(
        dialog_footer()
            .child(secondary_button(tr("modals.cancel"), close))
            .child(
                primary_button(
                    tr(if selecting {
                        "modals.choose_folder"
                    } else {
                        "welcome.open_project"
                    }),
                    confirm,
                )
                .test_id("folder-confirm"),
            ),
    )
}

pub(crate) fn window() -> impl IntoElement {
    // Keep the project transition on the primary surface. Only selection
    // inside an existing wizard needs a separate child window.
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(when(
            || browser().with(|s| s.open && s.on_select.is_none()),
            || modal_backdrop(tr("welcome.open_project"), content()),
        ))
        .child(crate::windows::tool_window(
            "open-deveco-project-folder",
            WindowKind::Dialog,
            (670., 470.),
            tr_string("modals.location"),
            || browser().with(|s| s.open && s.on_select.is_some()),
            |open| {
                if !open {
                    close()
                }
            },
            content,
        ))
}
