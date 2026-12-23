//! Insert Live Template (Cmd+J) and Surround with Live Template (Cmd+Alt+J).
use crate::controls::{
    modal_layer, modal_shell, popup_key, popup_selection, secondary_button, text_field,
};
use crate::editor::templates;
use crate::i18n::{tr, tr_string};
use nsh_base::theme;
use nsh_core::prelude::*;

pub fn template_modal() -> impl IntoElement {
    super::dismiss_on_escape(templates::close_catalog);
    let title = || {
        if templates::catalog_surround() {
            tr("templates.surround_title")()
        } else {
            tr("templates.insert_title")()
        }
    };
    let selected = popup_selection(move || templates::catalog_matching().len());
    popup_key("enter", move || {
        templates::choose_catalog(selected.get_untracked());
    });
    let list = dynamic(move || {
        let items = templates::catalog_matching();
        let active = selected.get().min(items.len().saturating_sub(1));
        if items.is_empty() {
            return view()
                .w_full()
                .p_2()
                .child(
                    text(tr("templates.empty"))
                        .test_id("templates-empty")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let mut rows = view().w_full().flex_col().gap_0p5();
        for (index, item) in items.into_iter().enumerate() {
            rows = rows.child(
                crate::controls::button()
                    .test_id(&format!("template.{index}"))
                    .w_full()
                    .min_h(px(30.))
                    .px_2()
                    .py_1()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .justify_start()
                    .rounded(px(4.))
                    .style_when(active == index, |s| s.bg(|| theme().accent))
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || templates::choose_catalog(index))
                    .child(
                        text(item.abbreviation)
                            .w(px(96.))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(item.description)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_left()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        rows.into_element()
    });
    modal_layer(
        title,
        140,
        modal_shell(620.0)
            .test_id("templates-modal")
            .child(
                text(title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().popover_foreground),
            )
            .child(
                text_field()
                    .auto_focus(true)
                    .w_full()
                    .h(px(32.))
                    .value(templates::catalog_query)
                    .on_change(move |value: &str| {
                        templates::set_catalog_query(value.to_owned());
                        selected.set(0);
                    })
                    .on_submit(move |_: &str| {
                        templates::choose_catalog(selected.get_untracked());
                    })
                    .placeholder(tr_string("templates.placeholder")),
            )
            .child(scroll().w_full().max_h(px(320.)).child(list))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(
                        tr("modals.cancel"),
                        templates::close_catalog,
                    )),
            ),
    )
}
