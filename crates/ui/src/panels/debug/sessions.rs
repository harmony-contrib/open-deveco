use crate::{
    controls::icon_button,
    i18n::tr,
    icons::Lucide,
    panels::run_output::tabs,
    store::{self, debug_sessions as sessions},
};
use nsh_base::theme;
use nsh_core::prelude::*;

pub(super) fn header() -> impl IntoElement {
    when(
        || sessions::selected().is_some(),
        || {
            let tabs = tabs::Tabs {
                prefix: "debug",
                tabs: sessions::tabs,
                selected: sessions::selected,
                live: sessions::live,
                label: sessions::label,
                pinned: sessions::pinned,
                toggle_pin: sessions::toggle_pin,
                select: sessions::select,
                close: sessions::ask_close,
            };
            let closing = computed(sessions::closing);
            view()
                .w_full()
                .min_w(px(0.))
                .flex_col()
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.))
                        .h(move || px(crate::theme::display::dock_header_height()))
                        .flex_row()
                        .items_center()
                        .child(tabs.strip())
                        .child(
                            icon_button(
                                Lucide::Plus,
                                tr("run_tabs.start_debug"),
                                || false,
                                store::trigger_debug,
                            )
                            .test_id("debug-new-session")
                            .disabled(|| !store::can_debug_active()),
                        ),
                )
                .child(dynamic(move || {
                    if let Some(id) = closing.get() {
                        tabs::confirm(
                            "debug",
                            move || sessions::label(id),
                            sessions::cancel_close,
                            move || sessions::stop_and_close(id),
                            store::can_stop_debugging,
                            None,
                        )
                        .into_element()
                    } else {
                        view().hidden().into_element()
                    }
                }))
        },
    )
}
