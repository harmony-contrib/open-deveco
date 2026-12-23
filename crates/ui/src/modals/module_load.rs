//! Load / Unload Modules dialog for large multi-module workspaces.
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::controls::{
    labeled_checkbox, modal_backdrop, modal_shell, primary_button, secondary_button, tool_title,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store;

pub(crate) fn dialog() -> impl IntoElement {
    when(store::tree_view::module_load_dialog_open, || {
        crate::modals::dismiss_on_escape(store::tree_view::close_module_load_dialog);
        let modules = store::project_modules();
        let rows = modules.into_iter().map(|module| {
            let name = module.name.clone();
            let label_name = module.name.clone();
            let test_id = format!("module-load-{}", module.name);
            let kind = module.kind;
            labeled_checkbox(
                move || format!("{} · {}", label_name, nsh_core::t!(kind.i18n_key())).into(),
                move || store::tree_view::module_load_draft_loaded(&name),
                move |loaded| {
                    let key = module.name.clone();
                    store::tree_view::set_module_load_draft(&key, loaded);
                },
            )
            .test_id(&test_id)
            .into_element()
        });
        modal_backdrop(
            tr("explorer.load_unload_modules"),
            modal_shell(440.)
                .test_id("module-load-dialog")
                .child(tool_title(
                    Lucide::Layers,
                    tr("explorer.load_unload_modules"),
                ))
                .child(
                    text(tr("explorer.load_unload_hint"))
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    scroll()
                        .w_full()
                        .max_h(px(280.))
                        .child(view().w_full().flex_col().gap_1().children(rows)),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(
                            tr("modals.cancel"),
                            store::tree_view::close_module_load_dialog,
                        ))
                        .child(primary_button(
                            tr("modals.ok"),
                            store::tree_view::apply_module_load_dialog,
                        )),
                ),
        )
    })
}
