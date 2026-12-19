//! Shared current / result / incoming view for file and metadata conflicts.
use super::*;
use crate::i18n::tr;
pub(crate) fn column(
    id: usize,
    title: String,
    choose: impl Fn() + Clone + 'static,
    disable: impl Fn() -> bool + Clone + 'static,
) -> View {
    let mut header = view()
        .w_full()
        .h(px(32.))
        .px_2()
        .gap_1()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar);
    if id == 2 {
        header = header.child(
            icon_button(
                Lucide::ChevronsLeft,
                tr("vcs.take_right"),
                || false,
                choose.clone(),
            )
            .disabled(disable.clone()),
        );
    }
    header = header.child(
        text(SharedString::from(title))
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.))
            .text_color(|| theme().foreground),
    );
    if id == 0 {
        header = header.child(
            icon_button(Lucide::ChevronsRight, tr("vcs.take_left"), || false, choose)
                .disabled(disable),
        );
    }
    view()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border)
        .child(header)
}
