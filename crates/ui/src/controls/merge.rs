//! Shared current / result / incoming view for file and metadata conflicts.
use super::*;
use crate::i18n::tr;
use nsh_base::{h_resizable, resizable_panel};

pub(crate) fn panes(columns: impl IntoIterator<Item = AnyElement>) -> View {
    view().flex_1().min_h(px(0.)).w_full().child(
        h_resizable()
            .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
            .children(columns.into_iter().map(|column| {
                resizable_panel()
                    .min_size(px(144.))
                    .child(column)
                    .into_element()
            })),
    )
}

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
        .test_id(&format!("merge-column-{id}"))
        .size_full()
        .min_w(px(0.))
        .flex_col()
        .child(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::point;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view().size_full().flex_col().child(panes(
            (0..3).map(|id| column(id, id.to_string(), || {}, || false).into_element()),
        ))
    }

    #[test]
    fn both_merge_dividers_resize_the_result_and_fit_narrow_windows() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(920.), px(320.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable >> nth=1")?;
        let widths = |app: &Headless| -> Result<[Points; 3], String> {
            let width = |id| -> Result<Points, String> {
                Ok(app
                    .screen()
                    .layout(&format!("id:merge-column-{id}"))?
                    .unwrap()
                    .bounds
                    .size
                    .width)
            };
            Ok([width(0)?, width(1)?, width(2)?])
        };
        let before = widths(&app)?;
        app.drag(
            "role:adjustable >> nth=0",
            point(px(46.), px(0.)),
            Default::default(),
        )?;
        let first = widths(&app)?;
        assert!(first[0] > before[0] && first[1] < before[1]);
        app.drag(
            "role:adjustable >> nth=1",
            point(px(38.), px(0.)),
            Default::default(),
        )?;
        let second = widths(&app)?;
        assert!(second[1] > first[1] && second[2] < first[2]);
        app.set_viewport(Size::new(px(384.), px(320.)))?;
        let last = app.screen().layout("id:merge-column-2")?.unwrap();
        assert!(!last.clipped && last.bounds.origin.x + last.bounds.size.width <= px(384.));
        Ok(())
    }
}
