use crate::theme::role;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{Draft, advance, change, draft};
use crate::controls::{field_frame, icon_button, inline_input, lucide_icon, select_trigger};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;

use super::{
    Kind, Step,
    form::{input, module_picker},
};
use crate::controls::{labeled_checkbox, menu_action, popup_menu};
use crate::modals::dialogs::form_row;
use open_deveco_core::{NewWidgetConfig, WidgetTemplate as Template};

fn title(t: Template) -> &'static str {
    use Template::*;
    match t {
        HelloWorld => "widget.hello",
        ControlButton => "widget.buttons",
        ControlSearch => "widget.search",
        Image => "widget.image",
        Immersive => "widget.full",
        List => "widget.list",
        MusicControl => "widget.music",
    }
}
fn hint(t: Template) -> &'static str {
    use Template::*;
    match t {
        HelloWorld => "widget.hello_hint",
        ControlButton => "widget.buttons_hint",
        ControlSearch => "widget.search_hint",
        Image => "widget.image_hint",
        Immersive => "widget.full_hint",
        List => "widget.list_hint",
        MusicControl => "widget.music_hint",
    }
}
impl Draft {
    pub(super) fn init_widget(&mut self, description: String) {
        let dynamic = self.kind == Kind::DynamicWidget;
        self.name = "widget".into();
        self.ability_name = super::ability_name(&format!("{}Form", self.module));
        self.widget = NewWidgetConfig {
            description,
            display_name: self.name.clone(),
            dimensions: vec!["2*2".into()],
            default_dimension: "2*2".into(),
            dynamic,
            template: if dynamic {
                Template::HelloWorld
            } else {
                Template::ControlButton
            },
            ..Default::default()
        };
    }
    fn widget_matches(&self) -> Vec<Template> {
        use Template::*;
        let values = if self.widget.dynamic {
            [HelloWorld, Image, Immersive, List, MusicControl]
        } else {
            [ControlButton, ControlSearch, HelloWorld, Image, Immersive]
        };
        let query = self.query.trim().to_lowercase();
        values
            .into_iter()
            .filter(|&t| {
                tr_string(title(t))().to_lowercase().contains(&query)
                    || format!("{t:?}")
                        .to_lowercase()
                        .contains(&query.replace(' ', ""))
            })
            .collect()
    }
    pub(super) fn widget_error(&self) -> Option<&'static str> {
        if self.step == Step::Template {
            return self
                .widget_matches()
                .is_empty()
                .then_some("scaffold.no_matches");
        }
        if self.module.is_empty() {
            return Some("scaffold.no_module");
        }
        if self.name.len() > 127
            || [&self.name, &self.ability_name].iter().any(|s| {
                !s.starts_with(|c: char| c.is_ascii_alphabetic())
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return Some("scaffold.invalid_name");
        }
        if !(1..=30).contains(&self.widget.display_name.trim().chars().count())
            || !(1..=255).contains(&self.widget.description.trim().chars().count())
        {
            return Some("widget.invalid");
        }
        (!self
            .widget
            .dimensions
            .contains(&self.widget.default_dimension))
        .then_some("widget.need_size")
    }
    pub(super) fn dimension(&mut self, size: &str, checked: bool) {
        let w = &mut self.widget;
        w.dimensions.retain(|d| d != size);
        if checked {
            w.dimensions.push(size.into());
        }
        if !w.dimensions.contains(&w.default_dimension) {
            w.default_dimension = w.dimensions.first().cloned().unwrap_or_default();
        }
    }
}

fn preview(tile: Template) -> impl IntoElement {
    use Template::*;
    let bar = |w, h| {
        view()
            .w(px(w))
            .h(px(h))
            .rounded(px(1.))
            .bg(|| role("preview-focus"))
    };
    let image = |size| {
        view()
            .w_full()
            .h(px(size))
            .flex_row()
            .items_center()
            .justify_center()
            .bg(|| role("preview-placeholder"))
            .child(lucide_icon(Lucide::Image, size * 0.4, || {
                color(role("preview-muted"))
            }))
    };
    let mut body = view()
        .w(px(122.))
        .h(px(172.))
        .rounded(px(4.))
        .flex_col()
        .items_center()
        .p_2()
        .gap_2()
        .justify_center()
        .bg(|| role("preview-surface"));
    match tile {
        HelloWorld => body.child(bar(51., 7.)).child(bar(98., 7.)),
        Immersive => body
            .bg(|| role("preview-placeholder"))
            .child(lucide_icon(Lucide::Image, 88., || {
                color(role("preview-muted"))
            }))
            .child(view().w(px(82.)).h(px(10.)).bg(|| role("preview-content"))),
        Image => body
            .child(image(114.))
            .child(bar(68., 6.))
            .child(bar(94., 6.)),
        List => {
            for i in 0..3 {
                body = body.child(
                    view()
                        .flex_row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(bar(if i == 0 { 56. } else { 70. }, 7.))
                        .child(bar(22., 22.)),
                );
            }
            body
        }
        ControlSearch | ControlButton => body.bg(|| role("preview-placeholder")).child(
            view()
                .flex_col()
                .p_2()
                .w_full()
                .gap_3()
                .bg(|| role("preview-surface"))
                .child(bar(if tile == ControlButton { 42. } else { 83. }, 12.))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_between()
                        .children((0..4).map(|_| bar(13., 13.))),
                ),
        ),
        MusicControl => body
            .child(image(86.))
            .child(bar(75., 8.))
            .child(text("◀    ▶    ▶▶").text_color(|| role("preview-focus"))),
    }
}
fn card(tile: Template) -> impl IntoElement {
    let selected = move || draft().with(|d| d.widget.template == tile);
    button()
        .test_id(title(tile))
        .selected(selected)
        .on_press(move || {
            change(|d| {
                if d.widget.template != tile {
                    d.widget.template = tile
                }
            })
        })
        .w(relative(0.196))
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
                .child(preview(tile)),
        )
        .child(
            text(tr(title(tile)))
                .max_w(relative(1.))
                .text_center()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn gallery() -> impl IntoElement {
    let matches = computed(|| draft().with(Draft::widget_matches));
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
                                    let tiles = d.widget_matches();
                                    if !tiles.contains(&d.widget.template)
                                        && let Some(tile) = tiles.first()
                                    {
                                        d.widget.template = *tile;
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
                        text(|| draft().with(|d| tr(title(d.widget.template))()))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(16.)),
                    )
                    .child(
                        text(|| draft().with(|d| tr(hint(d.widget.template))()))
                            .text_size(px(12.5))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
}
fn language(js: bool) -> impl IntoElement {
    let active = move || draft().with(|d| d.widget.javascript == js);
    button()
        .flex_row()
        .items_center()
        .gap_1()
        .h(px(26.))
        .px_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .selected(active)
        .on_press(move || change(|d| d.widget.javascript = js))
        .child(lucide_icon(
            move || {
                if active() {
                    Lucide::CircleDot
                } else {
                    Lucide::Circle
                }
            },
            15.,
            move || {
                color(if active() {
                    crate::theme::link()
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(text(if js { "JS" } else { "ArkTS" }).text_size(px(13.)))
}

pub(super) fn form() -> impl IntoElement {
    let dynamic_card = draft().with_untracked(|d| d.widget.dynamic);
    let dimensions = computed(|| draft().with(|d| d.widget.dimensions.clone()));
    scroll().w_full().min_h(px(0.)).flex_1().child(
        view()
            .w_full()
            .flex_col()
            .py_2()
            .gap_4()
            .child(input(
                "widget.name",
                true,
                |d| &d.name,
                |d, v| {
                    if d.widget.display_name == d.name {
                        d.widget.display_name = v.into();
                    }
                    d.name = v.into()
                },
            ))
            .child(input(
                "widget.display",
                false,
                |d| &d.widget.display_name,
                |d, v| d.widget.display_name = v.into(),
            ))
            .child(input(
                "widget.description",
                false,
                |d| &d.widget.description,
                |d, v| d.widget.description = v.into(),
            ))
            .child(form_row(
                "widget.language",
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(language(false))
                    .child(dynamic_card.then(|| language(true))),
            ))
            .child(form_row(
                "widget.sizes",
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .children(NewWidgetConfig::DIMENSIONS.map(|size| {
                        labeled_checkbox(
                            move || size.into(),
                            move || draft().with(|d| d.widget.dimensions.iter().any(|s| s == size)),
                            move |checked| change(|d| d.dimension(size, checked)),
                        )
                    })),
            ))
            .child(form_row(
                "widget.default",
                dynamic(move || {
                    popup_menu()
                        .trigger(
                            select_trigger()
                                .h(px(28.))
                                .w_full()
                                .test_id("widget-default")
                                .child(
                                    text(|| draft().with(|d| d.widget.default_dimension.clone()))
                                        .flex_1()
                                        .text_size(px(13.)),
                                )
                                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                                    color(theme().muted_foreground)
                                })),
                        )
                        .children(dimensions.get().into_iter().map(|s| {
                            menu_action(s.clone(), move || {
                                change(|d| d.widget.default_dimension = s.clone())
                            })
                            .into_element()
                        }))
                }),
            ))
            .child(input(
                "scaffold.ability_name",
                false,
                |d| &d.ability_name,
                |d, v| d.ability_name = v.into(),
            ))
            .child(module_picker()),
    )
}
