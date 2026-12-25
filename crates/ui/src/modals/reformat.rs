//! Show Reformat File Dialog (Cmd+Alt+Shift+L).
use crate::controls::{
    button, modal_layer, modal_shell, option_checkbox, primary_button, secondary_button,
};
use crate::i18n::tr;
use crate::plugins::EditorTarget;
use crate::store::{self, ReformatScope};
use nsh_base::theme;
use nsh_core::prelude::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Draft {
    open: bool,
    scope: ReformatScope,
    optimize_imports: bool,
    rearrange_entries: bool,
    code_cleanup: bool,
}

fn state() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}

pub fn open() {
    if store::format::locked(store::focused_group()) || !crate::plugins::source_open() {
        return;
    }
    state().set(Draft {
        open: true,
        ..Default::default()
    });
}

pub fn is_open() -> bool {
    state().with(|d| d.open)
}

pub fn close() {
    state().update(|d| d.open = false);
    EditorTarget::active().focus_source();
}

fn submit() {
    let draft = state().with_untracked(|d| d.clone());
    state().update(|d| d.open = false);
    let actions = open_deveco_core::SaveActions {
        reformat: true,
        changed_lines_only: draft.scope == ReformatScope::VcsChanges,
        optimize_imports: draft.optimize_imports,
        cleanup: draft.code_cleanup,
    };
    let selection = crate::plugins::refactor_range().filter(|r| r.start != r.end);
    store::reformat_file(actions, draft.scope, selection, draft.rearrange_entries);
}

fn scope_row(scope: ReformatScope, label_key: &'static str) -> impl IntoElement {
    let active = move || state().with(|d| d.scope == scope);
    button()
        .test_id(&format!(
            "reformat.scope.{}",
            label_key.rsplit('.').next().unwrap_or("")
        ))
        .w_full()
        .h(px(30.))
        .px_2()
        .justify_start()
        .rounded(px(4.))
        .flex_row()
        .items_center()
        .gap_2()
        .style_when(
            move || state().with(|d| d.scope == scope),
            |s| s.bg(|| theme().accent),
        )
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            state().update(|d| d.scope = scope);
        })
        .child(
            text(if active() { "●" } else { "○" })
                .w(px(14.))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(text(tr(label_key)).text_size(px(13.)))
}

pub fn reformat_dialog() -> impl IntoElement {
    super::dismiss_on_escape(close);
    modal_layer(
        tr("reformat.title"),
        140,
        modal_shell(480.0)
            .test_id("reformat-dialog")
            .child(
                text(tr("reformat.title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().popover_foreground),
            )
            .child(
                text(tr("reformat.scope"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(scope_row(ReformatScope::WholeFile, "reformat.whole_file"))
                    .child(scope_row(
                        ReformatScope::SelectedText,
                        "reformat.selected_text",
                    ))
                    .child(scope_row(ReformatScope::VcsChanges, "reformat.vcs_changes")),
            )
            .child(
                text(tr("reformat.options"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(option_checkbox(
                        "reformat.optimize_imports",
                        || state().with(|d| d.optimize_imports),
                        |value| state().update(|d| d.optimize_imports = value),
                    ))
                    .child(option_checkbox(
                        "reformat.rearrange_entries",
                        || state().with(|d| d.rearrange_entries),
                        |value| state().update(|d| d.rearrange_entries = value),
                    ))
                    .child(option_checkbox(
                        "reformat.code_cleanup",
                        || state().with(|d| d.code_cleanup),
                        |value| state().update(|d| d.code_cleanup = value),
                    )),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(tr("modals.cancel"), close))
                    .child(primary_button(tr("reformat.run"), submit)),
            ),
    )
}
