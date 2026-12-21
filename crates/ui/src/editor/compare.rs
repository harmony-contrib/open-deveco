//! Compare arbitrary files or the active file against clipboard contents,
//! reusing `nsh_base::diff_view` and `ProjectService::unified_diff`.
use crate::{
    controls::{icon_button, modal_backdrop, modal_shell, scope_chip},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::{file_dialog::OpenDialog, prelude::*};
use std::path::PathBuf;

#[derive(Clone, Default)]
struct CompareState {
    selected_for_compare: Option<PathBuf>,
    modal: Option<(String, String, String)>, // (title, left_vs_right, unified_patch)
    unified: bool,
}

fn compare_state() -> Signal<CompareState> {
    crate::projects::local::<CompareState>()
}

pub(crate) fn has_selected() -> bool {
    compare_state().with(|s| s.selected_for_compare.is_some())
}

pub(crate) fn select_for_compare(path: PathBuf) {
    let label = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    compare_state().update(|s| s.selected_for_compare = Some(path));
    store::set_status_custom(format!("{}: {label}", tr("compare.selected")()));
}

pub(crate) fn compare_paths(left: PathBuf, right: PathBuf) {
    let left_text = std::fs::read_to_string(&left).unwrap_or_default();
    let right_text = std::fs::read_to_string(&right).unwrap_or_default();
    let left_name = left
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| left.display().to_string());
    let right_name = right
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| right.display().to_string());
    let patch =
        app_services()
            .project
            .unified_diff(&left_name, &left_text, &right_name, &right_text);
    compare_state().update(|s| {
        s.modal = Some((
            format!("{left_name} ↔ {right_name}"),
            format!("{left_name} / {right_name}"),
            patch,
        ));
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
    spawn(async move {
        let dialog = OpenDialog::files().title(nsh_core::t!("compare.with_file"));
        if let Ok(Some(paths)) = pick_paths(dialog).await
            && let Some(right) = paths.into_iter().next()
        {
            compare_paths(left, right);
        }
    });
}

pub(crate) fn compare_with_clipboard(path: PathBuf) {
    spawn(async move {
        let clip = clipboard_text().await;
        let disk = std::fs::read_to_string(&path).unwrap_or_default();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let patch = app_services().project.unified_diff(
            &name,
            &disk,
            &nsh_core::t!("compare.clipboard"),
            &clip,
        );
        compare_state().update(|s| {
            s.modal = Some((
                format!("{name} ↔ {}", tr("compare.clipboard")()),
                name,
                patch,
            ));
        });
    });
}

fn close() {
    compare_state().update(|s| s.modal = None);
}

pub(crate) fn is_open() -> bool {
    compare_state().with(|s| s.modal.is_some())
}

pub(crate) fn compare_modal() -> impl IntoElement {
    when(
        is_open,
        // Only bind Escape once both comparison targets have been chosen.
        || {
            crate::modals::dismiss_on_escape(close);
            let (title, patch) = compare_state().with_untracked(|s| match s.modal.as_ref() {
                Some((t, _, p)) => (t.clone(), p.clone()),
                None => (String::new(), String::new()),
            });
            let patch_shared = SharedString::from(patch.clone());
            modal_backdrop(
                title.clone(),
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
                    .child(if patch.is_empty() {
                        view()
                            .flex_1()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .child(
                                text(tr("vcs.no_diff"))
                                    .text_size(px(13.))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .into_element()
                    } else {
                        diff_view()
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
                            .patch(move || Some(patch_shared.clone()))
                            .into_element()
                    }),
            )
        },
    )
}
