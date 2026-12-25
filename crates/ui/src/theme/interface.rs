//! Shared Welcome and Settings controls. Only the welcome form saves immediately.
use super::{
    combo,
    display::{InterfaceScale, ZOOM_LEVELS},
};
use crate::{
    controls::{icon_menu_radio_action, lucide_icon, option_checkbox, select_trigger_flex},
    i18n::tr,
    icons::Lucide,
    store,
};
use nsh_base::{SelectEntry, SelectItem, select, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::model::InterfacePreferences;

pub(crate) fn number_combo(
    id: &'static str,
    values: impl IntoIterator<Item = u16>,
    suffix: &'static str,
    current: impl Fn() -> u16 + Copy + 'static,
    choose: impl Fn(u16) + Copy + 'static,
) -> impl IntoElement {
    let mut menu = combo(id, move || format!("{}{suffix}", current()).into());
    for value in values {
        menu = menu.child(
            icon_menu_radio_action(
                move || current() == value,
                format!("{value}{suffix}"),
                move || choose(value),
            )
            .test_id(&format!("{id}.option.{value}")),
        );
    }
    menu
}

#[derive(Clone, Copy)]
pub(crate) enum Form {
    Welcome,
    Settings,
}

impl Form {
    fn read<T>(self, get: impl FnOnce(&InterfacePreferences) -> T) -> T {
        match self {
            Self::Welcome => store::editor_pref(|p| get(&p.interface)),
            Self::Settings => store::draft_pref(|p| get(&p.interface)),
        }
    }

    fn edit(self, set: impl Fn(&mut InterfacePreferences)) {
        match self {
            Self::Welcome => store::quick_preference(|p| set(&mut p.interface)),
            Self::Settings => store::edit_pref(|p| set(&mut p.interface)),
        }
    }

    pub(crate) fn zoom(self) -> impl IntoElement {
        number_combo(
            match self {
                Self::Welcome => "customize.zoom",
                Self::Settings => "appearance.zoom",
            },
            ZOOM_LEVELS,
            "%",
            move || self.read(|p| p.zoom_percent),
            move |v| self.edit(|p| p.zoom_percent = v),
        )
    }

    pub(crate) fn font_size(self) -> impl IntoElement {
        number_combo(
            match self {
                Self::Welcome => "customize.font_size",
                Self::Settings => "appearance.font_size",
            },
            [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72],
            "",
            move || self.read(|p| p.font_size),
            move |v| self.edit(|p| p.font_size = v),
        )
    }

    pub(crate) fn red_green(self) -> impl IntoElement {
        option_checkbox(
            "customize.red_green",
            move || self.read(|p| p.red_green),
            move |enabled| self.edit(|p| p.red_green = enabled),
        )
    }

    pub(crate) fn font_family(self) -> impl IntoElement {
        let host = nsh_core::element::engine_context::<InterfaceScale>();
        let family = move || self.read(|p| p.font_family.clone());
        let label = move || {
            let name = family();
            if name.is_empty() {
                tr("projects.system")()
            } else {
                name.into()
            }
        };
        select()
            .test_id(match self {
                Self::Welcome => "customize.font_family",
                Self::Settings => "appearance.font_family",
            })
            .accessibility_label(tr("customize.font_family"))
            .searchable(true)
            .search_placeholder(tr("customize.font_search"))
            .search_accessibility_label(tr("customize.font_search"))
            .w(px(198.))
            .style_when(
                move || crate::controls::text_scale() > 1.0,
                |s| s.w(relative(1.0)),
            )
            .cover(false)
            .items(move || {
                let mut items = vec![SelectItem::new("", tr("projects.system")())];
                let fonts = host.as_deref().map_or(&[][..], InterfaceScale::fonts);
                if fonts.is_empty() {
                    items.extend(
                        ["sans-serif", "serif", "monospace"].map(|s| SelectItem::new(s, s)),
                    );
                } else {
                    items.extend(
                        fonts
                            .iter()
                            .map(|name| SelectItem::new(name.clone(), name.clone())),
                    );
                }
                items
            })
            .value(move || Some(SharedString::from(family())))
            .trigger(
                select_trigger_flex(27.)
                    .child(
                        text(label)
                            .truncate()
                            .flex_1()
                            .text_size(px(13.5))
                            .line_height(LineHeight::Normal),
                    )
                    .child(lucide_icon(Lucide::ChevronDown, 13., || {
                        color(theme().muted_foreground)
                    })),
            )
            .popup_style(|s| {
                s.p_1()
                    .min_w(px(198.))
                    .bg(|| theme().popover)
                    .rounded_md()
                    .border_1()
                    .border_color(|| theme().border)
                    .shadow_md()
            })
            .list_style(|s| s.max_h(px(256.)))
            .item_class("focus:bg-accent hover:bg-accent")
            .render_item(|e: &SelectEntry| text(e.title.clone()).text_size(px(13.)).px_2().py_1())
            .on_change(move |value: &Option<SharedString>| {
                if let Some(value) = value {
                    self.edit(|p| p.font_family = value.to_string());
                }
            })
    }
}
