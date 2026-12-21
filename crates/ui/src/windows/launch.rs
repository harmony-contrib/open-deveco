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
    generation: u64,
    pending: bool,
    root: std::path::PathBuf,
    entries: Vec<LaunchJsonImport>,
    selected: usize,
    error: String,
}
fn review() -> Signal<Review> {
    crate::projects::local::<Review>()
}
fn close() {
    review().update(|r| {
        *r = Review {
            generation: r.generation,
            ..Default::default()
        };
    });
}
pub(crate) fn is_open() -> bool {
    review().with(|r| r.open && r.root == store::current_project_root())
}
fn begin(root: std::path::PathBuf) -> u64 {
    let generation = review().with_untracked(|r| r.generation.wrapping_add(1));
    review().set(Review {
        open: true,
        pending: true,
        root,
        generation,
        ..Default::default()
    });
    generation
}
fn finish(generation: u64, result: Result<Vec<LaunchJsonImport>, String>) {
    review().update(|r| {
        if !r.open
            || !r.pending
            || r.generation != generation
            || r.root != store::current_project_root()
        {
            return;
        }
        r.pending = false;
        match result {
            Ok(entries) => r.entries = entries,
            Err(e) => r.error = e,
        }
    });
}
pub(crate) fn open() {
    if store::debug_active() || store::build_busy() {
        return;
    }
    let root = store::current_project_root();
    let generation = begin(root.clone());
    let api = app_services().dap;
    crate::plugins::background_task(
        move |_| api.import_launch_json(&root).map_err(|e| e.to_string()),
        move |result| finish(generation, result),
    );
}

fn disabled() -> bool {
    !is_open()
        || review().with(|r| r.pending || r.entries.get(r.selected).is_none())
        || store::debug_active()
        || store::build_busy()
}

fn launch() {
    if disabled() {
        return;
    }
    if let Some(item) = review().with_untracked(|r| r.entries.get(r.selected).cloned()) {
        close();
        store::launch_native(item);
    }
}

// Presentation only. Never pass this joined string back to the debugger.
fn display_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_-./:=+@,".contains(c))
            {
                arg.clone()
            } else {
                format!(
                    "\"{}\"",
                    arg.replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('\n', "\\n")
                        .replace('\r', "\\r")
                        .replace('\t', "\\t")
                )
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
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
        .child(text(value).min_w(px(0.)).flex_1().text_size(px(12.)))
}

pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "native-launch",
        WindowKind::Dialog,
        (680., 440.),
        tr_string("debugger.launch"),
        is_open,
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
                            .child(detail("debugger.args", display_args(&run.launch_args)))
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
                    } else if !data.error.is_empty() {
                        content = content.child(
                            text(data.error)
                                .test_id("launch.error")
                                .text_size(px(13.))
                                .text_color(|| theme().destructive),
                        );
                    } else {
                        let (id, key) = if data.pending {
                            ("launch.loading", "debugger.launch_loading")
                        } else {
                            ("launch.empty", "debugger.launch_empty")
                        };
                        content = content.child(
                            text(tr(key))
                                .test_id(id)
                                .text_size(px(13.))
                                .text_color(|| theme().muted_foreground),
                        );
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
                        .child(
                            secondary_button(tr("debugger.cancel"), close).test_id("launch.cancel"),
                        )
                        .child(
                            primary_button(tr("debugger.launch_confirm"), launch)
                                .test_id("launch.confirm")
                                .disabled(disabled),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        view()
            .child(primary_button("Pending", || {
                let old = begin(store::current_project_root());
                close();
                begin(store::current_project_root());
                finish(old, Err("stale".into()));
            }))
            .child(primary_button("Empty", || {
                let id = begin(store::current_project_root());
                finish(id, Ok(Vec::new()));
            }))
            .child(primary_button("Failed", || {
                let id = begin(store::current_project_root());
                finish(id, Err("Invalid configuration".into()));
            }))
            .child(primary_button("Ready", || {
                let id = begin(store::current_project_root());
                let configuration = open_deveco_core::RunConfiguration {
                    name: "Local".into(),
                    launch_args: vec!["--name".into(), "Hello world".into()],
                    ..Default::default()
                };
                let entry = LaunchJsonImport {
                    configuration,
                    program: "program".into(),
                    cwd: "cwd".into(),
                    ignored: Vec::new(),
                    stop_on_entry: false,
                };
                finish(id, Ok(vec![entry]));
                finish(id.wrapping_sub(1), Err("old".into()));
            }))
            .child(window())
    }

    #[test]
    fn review_ignores_old_results_and_requires_a_configuration() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(900.), px(620.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        for (button, state) in [
            ("Pending", "id:launch.loading"),
            ("Empty", "id:launch.empty"),
            ("Failed", "Invalid configuration"),
        ] {
            ui.wait_for(button)?;
            ui.press(button)?;
            ui.wait_for(state)?;
            assert!(!ui.screen().enabled("id:launch.confirm")?);
            ui.press("id:launch.cancel")?;
            ui.wait_for_gone("id:launch.confirm", std::time::Duration::from_secs(1))?;
        }
        ui.press("Ready")?;
        ui.wait_for("--name \"Hello world\"")?;
        assert!(ui.screen().enabled("id:launch.confirm")?);
        Ok(())
    }
    #[test]
    fn argument_preview_preserves_empty_words_quotes_and_unicode() {
        assert_eq!(
            display_args(&["".into(), "界面".into(), "two words".into(), "a\"b".into()]),
            "\"\" 界面 \"two words\" \"a\\\"b\""
        );
    }
}
