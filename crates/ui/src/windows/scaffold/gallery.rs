use crate::theme::role;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{Draft, advance, change, draft};
use crate::controls::{field_frame, icon_button, inline_input, lucide_icon};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Tile {
    #[default]
    Empty,
    Native,
    Shared,
    Static,
    Widget,
    Rust,
    Cangjie,
    Atomic,
}

impl Tile {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Empty => "scaffold.empty",
            Self::Native => "scaffold.native",
            Self::Shared => "scaffold.shared",
            Self::Static => "scaffold.static",
            Self::Widget => "scaffold.widget",
            Self::Rust => "project_wizard.rust",
            Self::Cangjie => "project_wizard.cangjie",
            Self::Atomic => "project_wizard.atomic",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Empty => "scaffold.empty_hint",
            Self::Native => "project_wizard.native_hint",
            Self::Shared => "scaffold.shared_hint",
            Self::Static => "scaffold.static_hint",
            Self::Widget => "scaffold.widget_hint",
            Self::Rust => "project_wizard.rust_hint",
            Self::Cangjie => "project_wizard.cangjie_hint",
            Self::Atomic => "project_wizard.atomic_hint",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Empty => Lucide::Smartphone,
            Self::Native | Self::Rust | Self::Cangjie => Lucide::CodeXml,
            Self::Atomic => Lucide::Blocks,
            Self::Shared => Lucide::Share2,
            Self::Static => Lucide::PanelsLeftBottom,
            Self::Widget => Lucide::LayoutGrid,
        }
    }
}

impl Draft {
    pub(super) fn matches(&self) -> Vec<Tile> {
        use Tile::*;
        let query = self.query.trim().to_lowercase();
        // Exact artifact names take priority over partial text matches
        // ("shared" also contains "har").
        match query.as_str() {
            "har" => return vec![Static],
            "hsp" => return vec![Shared],
            _ => {}
        }
        [Empty, Native, Shared, Static, Widget, Rust, Cangjie, Atomic]
            .into_iter()
            .filter(|t| {
                query.is_empty()
                    || tr_string(t.title())().to_lowercase().contains(&query)
                    || match t {
                        Empty => ["entry", "feature", "ability"]
                            .into_iter()
                            .any(|s| s.contains(&query)),
                        Native => "native c++".contains(&query),
                        Shared => "shared library hsp".contains(&query),
                        Static => "static library har".contains(&query),
                        Widget => "arkui widget".contains(&query),
                        Rust => "rust napi".contains(&query),
                        Cangjie => "cangjie interop".contains(&query),
                        Atomic => "atomic service".contains(&query),
                    }
            })
            .collect()
    }
}

pub(super) fn preview(tile: Tile, large: bool) -> impl IntoElement {
    let (width, height) = if large { (180., 360.) } else { (120., 170.) };
    let body = view().w_full().flex_1().items_center().justify_center();
    view()
        .w(px(width))
        .h(px(height))
        .flex_col()
        .overflow_hidden()
        .rounded(px(4.))
        .style_when(
            move || large,
            |s| s.border_1().border_color(|| role("preview-frame")),
        )
        .bg(|| role("preview-surface"))
        .child((!large).then(|| {
            view()
                .w_full()
                .h(px(20.))
                .px_2()
                .justify_center()
                .bg(|| role("preview-button"))
                .child(view().w(px(32.)).h(px(5.)).bg(|| role("preview-on-button")))
        }))
        .child(
            if matches!(tile, Tile::Empty | Tile::Native | Tile::Atomic) {
                body.child(large.then(|| {
                    text("Hello World")
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(19.))
                        .text_color(|| role("preview-content"))
                }))
            } else {
                body.child(lucide_icon(
                    tile.icon(),
                    if large { 54. } else { 34. },
                    || color(role("preview-muted")),
                ))
            },
        )
}

fn card(tile: Tile) -> impl IntoElement {
    let selected = move || draft().with(|d| d.template == tile);
    button()
        .test_id(tile.title())
        .selected(selected)
        .on_press(move || {
            change(|d| {
                if d.template != tile {
                    d.choose(tile)
                }
            })
        })
        .w(relative(0.196))
        .min_w(px(146.))
        .flex_shrink_0()
        .flex_col()
        .items_center()
        .gap_1p5()
        .py_1()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            view()
                .p_2()
                .rounded(px(5.))
                .border_1()
                .border_color(|| role("preview-frame"))
                .style_when(selected, |s| {
                    s.border_color(|| role("preview-focus"))
                        .outline(px(1.))
                        .outline_color(|| role("preview-focus"))
                })
                .child(preview(tile, false)),
        )
        .child(
            text(tr(tile.title()))
                .max_w(relative(1.))
                .truncate()
                .text_center()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn gallery() -> impl IntoElement {
    let matches = computed(|| draft().with(Draft::matches));
    view()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_3()
        .w_full()
        .child(
            view().w_full().flex_row().justify_end().child(
                field_frame()
                    .w(px(224.))
                    .h(px(28.))
                    .pr_0()
                    .child(lucide_icon(Lucide::Search, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        inline_input()
                            .test_id("scaffold-search")
                            .flex_1()
                            .h(px(26.))
                            .placeholder(tr_string("modals.template_search"))
                            .auto_focus(true)
                            .value(|| draft().with(|d| d.query.clone()))
                            .on_change(|v: &str| {
                                change(|d| {
                                    d.query = v.into();
                                    let tiles = d.matches();
                                    if !tiles.contains(&d.template)
                                        && let Some(tile) = tiles.first()
                                    {
                                        d.choose(*tile);
                                    }
                                })
                            })
                            .on_submit(|_: &str| advance()),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("scaffold.clear"),
                            || false,
                            || change(|d| d.query.clear()),
                        )
                        .disabled(|| draft().with(|d| d.query.is_empty())),
                    ),
            ),
        )
        .child(
            scroll().w_full().flex_1().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .child(dynamic(move || {
                        matches
                            .get()
                            .into_iter()
                            .map(|t| card(t).into_element())
                            .collect::<Vec<_>>()
                    })),
            ),
        )
        .child(when(
            move || !matches.get().is_empty(),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .pb_2()
                    .child(
                        text(|| draft().with(|d| tr(d.template.title())()))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(16.)),
                    )
                    .child(
                        text(|| draft().with(|d| tr(d.template.description())()))
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
}
