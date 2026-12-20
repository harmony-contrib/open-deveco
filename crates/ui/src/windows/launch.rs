//! Review a data-only launch.json mapping before starting a local executable.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::LaunchJsonImport;

#[derive(Clone, Default)]
struct Review {
    open: bool,
    root: std::path::PathBuf,
    entries: Vec<LaunchJsonImport>,
    selected: usize,
    error: String,
}
fn review() -> Signal<Review> {
    crate::projects::local::<Review>()
}
fn close() {
    review().set(Default::default());
}
pub(crate) fn is_open() -> bool {
    review().with(|r| r.open)
}
pub(crate) fn open() {
    if store::debug_active() || store::build_busy() {
        return;
    }
    let root = store::current_project_root();
    review().set(Review {
        open: true,
        root: root.clone(),
        ..Default::default()
    });
    let api = app_services().dap;
    crate::plugins::background_task(
        move |_| api.import_launch_json(&root).map_err(|e| e.to_string()),
        move |result| {
            review().update(|r| {
                if !r.open || r.root != store::current_project_root() {
                    return;
                }
                match result {
                    Ok(entries) => r.entries = entries,
                    Err(e) => r.error = e,
                }
            });
        },
    );
}

fn launch() {
    let r = review().get_untracked();
    if !r.open || r.root != store::current_project_root() {
        close();
        return;
    }
    if let Some(item) = r.entries.get(r.selected) {
        close();
        store::launch_native(item.clone());
    }
}

fn detail(label: &'static str, value: String) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .gap_2()
        .child(
            text(tr(label))
                .w(px(155.))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(text(value).flex_1().text_size(px(12.)))
}

pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "native-launch",
        WindowKind::Dialog,
        (680., 440.),
        tr_string("debugger.launch"),
        || review().with(|s| s.open && s.root == store::current_project_root()),
        |show| {
            if !show {
                close()
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            view()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(window_title_bar(Lucide::Bug, tr("debugger.launch"), None))
                .child(scroll().flex_1().min_h(px(0.)).child(dynamic(|| {
                    let data = review().get();
                    let mut content = view().w_full().flex_col().p_3().gap_2();
                    if let Some(item) = data.entries.get(data.selected) {
                        let run = &item.configuration;
                        for (index, entry) in data.entries.iter().enumerate() {
                            let label = format!(
                                "{}{}",
                                if data.selected == index { "✓ " } else { "" },
                                entry.configuration.name
                            );
                            content = content.child(secondary_button(label, move || {
                                review().update(|r| r.selected = index)
                            }));
                        }
                        content = content
                            .child(detail(
                                "debugger.program",
                                item.program.display().to_string(),
                            ))
                            .child(detail("debugger.cwd", item.cwd.display().to_string()))
                            .child(detail("debugger.args", format!("{:?}", run.launch_args)))
                            .child(detail(
                                "debugger.env",
                                run.environment
                                    .iter()
                                    .map(|(key, _)| key.clone())
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            ))
                            .child(detail(
                                "debugger.entry",
                                nsh_core::t!(if item.stop_on_entry {
                                    "debugger.yes"
                                } else {
                                    "debugger.no"
                                }),
                            ))
                            .child(detail("debugger.ignored", item.ignored.join(", ")))
                            .child(text(tr("debugger.trust")).text_size(px(12.)));
                    } else {
                        content = content.child(text(data.error).text_size(px(13.)));
                    }
                    content
                })))
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("debugger.cancel"), close))
                        .child(
                            primary_button(tr("debugger.launch_confirm"), launch).disabled(|| {
                                review().with(|s| s.entries.is_empty())
                                    || store::debug_active()
                                    || store::build_busy()
                            }),
                        ),
                )
        },
    )
}
