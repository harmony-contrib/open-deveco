//! Compare text snapshots, preferring unsaved edits over the on-disk file.
use crate::{
    controls::{icon_button, modal_backdrop, modal_shell, scope_chip},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::{file_dialog::OpenDialog, prelude::*};
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
struct CompareState {
    selected_for_compare: Option<PathBuf>,
    request: u64,
    modal: Option<Comparison>,
    unified: bool,
}

#[derive(Clone, PartialEq)]
struct Comparison {
    title: SharedString,
    result: Option<Result<SharedString, SharedString>>,
}

impl CompareState {
    fn begin(&mut self, title: SharedString) {
        self.request += 1;
        self.modal = Some(Comparison {
            title,
            result: None,
        });
    }

    fn finish(&mut self, request: u64, result: Result<String, String>) {
        if self.request == request
            && let Some(modal) = &mut self.modal
        {
            modal.result = Some(result.map(Into::into).map_err(Into::into));
        }
    }
}

fn compare_state() -> Signal<CompareState> {
    crate::projects::local::<CompareState>()
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn has_selected() -> bool {
    compare_state().with(|s| s.selected_for_compare.is_some())
}

pub(crate) fn select_for_compare(path: PathBuf) {
    let label = name(&path);
    compare_state().update(|s| s.selected_for_compare = Some(path));
    store::set_status_custom(format!("{}: {label}", tr("compare.selected")()));
}

enum Source {
    Disk(PathBuf),
    Buffer(SharedString),
}

impl Source {
    fn file(path: PathBuf) -> Self {
        if let Some(file) = store::search_file_index(&path).and_then(store::plugin_file)
            && file.dirty
            && let Some(text) = file.content
        {
            return Self::Buffer(text);
        }
        Self::Disk(path)
    }

    fn read(
        self,
        read: impl FnOnce(&Path) -> open_deveco_core::CoreResult<String>,
        label: &str,
        binary: &str,
    ) -> Result<SharedString, String> {
        let text = match self {
            Self::Buffer(text) => text,
            Self::Disk(path) => read(&path)
                .map_err(|error| format!("{label}: {error}"))?
                .into(),
        };
        if text.contains('\0') {
            return Err(format!("{label}: {binary}"));
        }
        Ok(store::format::display(text))
    }
}

pub(crate) fn compare_paths(left: PathBuf, right: PathBuf) {
    compare(left, Some(right));
}

fn compare(left: PathBuf, right: Option<PathBuf>) {
    let left_name = name(&left);
    let right_name = right
        .as_deref()
        .map(name)
        .unwrap_or_else(|| nsh_core::t!("compare.clipboard"));
    let state = compare_state();
    state.update(|s| s.begin(format!("{left_name} ↔ {right_name}").into()));
    let request = state.with_untracked(|s| s.request);
    let left = Source::file(left);
    let right = right.map(Source::file);
    let binary = nsh_core::t!("compare.binary");
    let project = app_services().project;

    // The context menu is gone by the time a clipboard or disk read finishes.
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let right = match right {
                Some(source) => source,
                None => Source::Buffer(clipboard_text().await.into()),
            };
            if !state.with_untracked(|s| s.request == request && s.modal.is_some()) {
                return;
            }
            let result = blocking(move || {
                let read = |file: &Path| project.read_project_file(file);
                let left = left.read(read, &left_name, &binary)?;
                let right = right.read(read, &right_name, &binary)?;
                Ok(project.unified_diff(&left_name, &left, &right_name, &right))
            })
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result);
            state.update(|s| s.finish(request, result));
        });
    });
}

pub(crate) fn compare_with_selected(right: PathBuf) {
    let Some(left) = compare_state().with_untracked(|s| s.selected_for_compare.clone()) else {
        select_for_compare(right);
        return;
    };
    compare_paths(left, right);
}

pub(crate) fn compare_with_picked_file(left: PathBuf) {
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files().title(nsh_core::t!("compare.with_file"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(right) = paths.into_iter().next() {
                        compare_paths(left, right);
                    }
                }
                Ok(None) => {}
                Err(error) => store::set_status_custom(error.to_string()),
            }
        });
    });
}

pub(crate) fn compare_with_clipboard(path: PathBuf) {
    compare(path, None);
}

/// Compare a debugger value with the clipboard without touching a file.
pub(crate) fn compare_value_with_clipboard(name: String, value: String) {
    let clipboard_label = nsh_core::t!("compare.clipboard").to_string();
    let state = compare_state();
    state.update(|s| s.begin(format!("{name} ↔ {clipboard_label}").into()));
    let request = state.with_untracked(|s| s.request);
    let project = app_services().project;
    let left_label = name.clone();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let clipboard = clipboard_text().await;
            let result = blocking(move || {
                project.unified_diff(&left_label, &value, &clipboard_label, &clipboard)
            })
            .await
            .map_err(|error| error.to_string());
            state.update(|s| s.finish(request, result));
        });
    });
}

fn close() {
    compare_state().update(|s| s.modal = None);
}

pub(crate) fn is_open() -> bool {
    compare_state().with(|s| s.modal.is_some())
}

fn result_view(result: Option<Result<SharedString, SharedString>>) -> AnyElement {
    let (message, error) = match result {
        None => (tr("compare.comparing")(), false),
        Some(Err(message)) => (message, true),
        Some(Ok(patch)) if patch.is_empty() => (tr("vcs.no_diff")(), false),
        Some(Ok(patch)) => {
            return diff_view()
                .classes(crate::theme::diff_classes())
                .soft_wrap(true)
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .layout(move || {
                    if compare_state().with(|s| s.unified) {
                        DiffLayout::Unified
                    } else {
                        DiffLayout::Split
                    }
                })
                .patch(move || Some(patch.clone()))
                .into_element();
        }
    };
    view()
        .flex_1()
        .w_full()
        .items_center()
        .justify_center()
        .child(text(message).text_size(px(13.)).text_color(move || {
            if error {
                theme().destructive
            } else {
                theme().muted_foreground
            }
        }))
        .into_element()
}

pub(crate) fn compare_modal() -> impl IntoElement {
    when(is_open, || {
        crate::modals::dismiss_on_escape(close);
        let modal = computed(|| compare_state().with(|s| s.modal.clone()));
        let title = move || modal.with(|m| m.as_ref().map(|m| m.title.clone()).unwrap_or_default());
        modal_backdrop(
            title,
            modal_shell(860.)
                .h(px(560.))
                .gap_2()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(title)
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(14.)),
                        )
                        .child(scope_chip(
                            tr("compare.split"),
                            || compare_state().with(|s| !s.unified),
                            || compare_state().update(|s| s.unified = false),
                        ))
                        .child(scope_chip(
                            tr("compare.unified"),
                            || compare_state().with(|s| s.unified),
                            || compare_state().update(|s| s.unified = true),
                        ))
                        .child(icon_button(Lucide::X, tr("modals.cancel"), || false, close)),
                )
                .child(dynamic(move || {
                    result_view(modal.get().and_then(|m| m.result))
                })),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_failures_and_binary_inputs_never_become_empty_text() {
        let disk = || Source::Disk("test.bin".into());
        let err = disk()
            .read(
                |_| {
                    Err(open_deveco_core::CoreError::InvalidInput(
                        "unreadable".into(),
                    ))
                },
                "test.bin",
                "binary",
            )
            .unwrap_err();
        assert!(err.contains("test.bin") && err.contains("unreadable"));
        assert_eq!(
            disk()
                .read(|_| Ok("test\0data".into()), "test.bin", "binary")
                .unwrap_err(),
            "test.bin: binary"
        );
        assert_eq!(
            disk()
                .read(|_| Ok("\u{feff}one\r\ntwo\r".into()), "readme", "binary")
                .unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn late_workers_cannot_overwrite_or_reopen_a_new_comparison() {
        let mut state = CompareState::default();
        state.begin("older".into());
        let stale = state.request;
        state.begin("latest".into());
        state.finish(stale, Ok("obsolete".into()));
        assert!(state.modal.as_ref().unwrap().result.is_none());
        state.finish(state.request, Ok("visible".into()));
        assert_eq!(
            state
                .modal
                .as_ref()
                .unwrap()
                .result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap(),
            "visible"
        );
        state.modal = None;
        state.finish(state.request, Err("cancelled".into()));
        assert!(state.modal.is_none());
    }

    #[component]
    fn Compare() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::update_file_content(0, "unsaved left".into());
        store::update_file_content(1, "unsaved right".into());
        for (path, expected) in [
            ("active.ets", "unsaved left"),
            ("inactive.rs", "unsaved right"),
        ] {
            let snapshot = Source::file(path.into())
                .read(
                    |_| panic!("dirty buffer must not read disk"),
                    path,
                    "binary",
                )
                .unwrap();
            assert_eq!(snapshot, expected);
        }
        compare_paths("active.ets".into(), "inactive.rs".into());
        // Simulate a second command dispatched while the modal is mounted.
        crate::controls::popup_key("f7", || {
            store::update_file_content(1, "binary\0value".into());
            compare_paths("inactive.rs".into(), "active.ets".into());
        });
        view().size_full().child(compare_modal())
    }

    #[test]
    fn an_open_comparison_refreshes_its_title_and_dirty_contents() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Compare>());
        config.viewport = nsh_engine::Size::new(px(930.), px(620.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("role:dialog[active.ets ↔ inactive.rs]")?;
        app.press_key("f7")?;
        app.wait_for("role:dialog[inactive.rs ↔ active.ets]")?;
        app.wait_for("inactive.rs: Cannot compare binary content as text.")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "role:dialog[inactive.rs ↔ active.ets]",
            std::time::Duration::from_secs(1),
        )
    }
}
