//! One selection region per console. Data and per-line actions belong to the
//! owning tool. The list mounts only its viewport and a scrolling margin.
pub(super) mod selection;
use crate::{
    controls::{FloatingMenuItem, icon_button, show_floating_context_menu, text_field},
    i18n::tr,
    icons::Lucide,
    store::hilog,
};
use nsh_base::theme;
use nsh_core::{
    element::{KeyOptions, ScrollEvent, TextSelectionEvent, after_render, list, on_key_with},
    prelude::*,
};

#[derive(Clone, Copy)]
pub(crate) struct Controls {
    prefix: &'static str,
    log: ElementRef,
    field: ElementRef,
    external: bool,
    pub(super) wrap: Signal<bool>,
    follow: Signal<bool>,
    find: Signal<bool>,
    query: Signal<String>,
    selection: Signal<String>,
}

impl Controls {
    pub(crate) fn new() -> Self {
        Self {
            prefix: "run",
            log: element_ref(),
            field: element_ref(),
            external: false,
            wrap: signal(false),
            follow: signal(true),
            find: signal(false),
            query: signal(String::new()),
            selection: signal(String::new()),
        }
    }
    pub(crate) fn prefix(mut self, value: &'static str) -> Self {
        self.prefix = value;
        self
    }
    pub(crate) fn external_search(mut self, field: ElementRef) -> Self {
        self.field = field;
        self.external = true;
        self
    }
    pub(super) fn end(self) {
        self.follow.set(true);
        self.log.scroll_to_end(true);
    }
    pub(super) fn toggle_wrap(self) {
        self.wrap.update(|v| *v = !*v);
    }
    fn open(self) {
        if !self.external {
            self.find.set(true);
        }
        after_render(move || self.field.focus());
    }
    pub(super) fn toggle_find(self) {
        if self.find.get_untracked() {
            self.find.set(false);
            self.log.focus();
        } else {
            self.open();
        }
    }
    pub(super) fn searching(self) -> bool {
        self.find.get()
    }
    pub(super) fn following(self) -> bool {
        self.follow.get()
    }
    fn filter(self, lines: Memo<Vec<SharedString>>) -> Memo<Option<Vec<usize>>> {
        computed(move || {
            if !self.find.get() {
                return None;
            }
            let query = self.query.get().to_lowercase();
            if query.is_empty() {
                return None;
            }
            Some(lines.with(|rows| {
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, line)| line.to_lowercase().contains(&query).then_some(i))
                    .collect()
            }))
        })
    }
    pub(super) fn copy_visible(self, lines: Memo<Vec<SharedString>>) {
        let query = if self.find.get_untracked() {
            self.query.get_untracked().to_lowercase()
        } else {
            String::new()
        };
        let value = lines.with_untracked(|rows| {
            rows.iter()
                .filter(|s| query.is_empty() || s.to_lowercase().contains(&query))
                .map(SharedString::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        });
        copy(value);
    }
}

pub(super) fn copy(value: impl Into<String>) {
    drop(set_clipboard_text(value.into()));
}

pub(crate) fn view_controls(c: Controls) -> View {
    view()
        .flex_row()
        .items_center()
        .child(icon_button(
            Lucide::TextWrap,
            tr("profiles.wrap"),
            move || c.wrap.get(),
            move || c.toggle_wrap(),
        ))
        .child(icon_button(
            Lucide::ChevronsDown,
            tr("profiles.end"),
            move || c.following(),
            move || c.end(),
        ))
}
pub(crate) fn toolbar(c: Controls) -> View {
    view_controls(c).child(icon_button(
        Lucide::Search,
        tr("console.find"),
        move || c.searching(),
        move || c.toggle_find(),
    ))
}

pub(crate) fn output(lines: Memo<Vec<SharedString>>, c: Controls) -> View {
    output_with(lines, c, |_| theme().foreground, |_| Vec::new())
}

fn row(value: SharedString, wrap: bool, tint: impl Fn() -> AdaptiveColor + 'static) -> AnyElement {
    let mut label = text("")
        .font_family("monospace")
        .text_size(px(12.5))
        .text_color(tint);
    if let Some((span, link)) = hilog::location_range(&value) {
        label = label
            .child(text(value[..span.start].to_owned()))
            .child(
                text(value[span.clone()].to_owned())
                    .text_color(crate::theme::link)
                    .underline()
                    .cursor_pointer()
                    .on_press(move |_: &PressEvent| hilog::jump(&link)),
            )
            .child(text(value[span.end..].to_owned()));
    } else {
        label = label.child(text(value));
    }
    if wrap {
        label.w_full().into_element()
    } else {
        scroll()
            .horizontal()
            .w_full()
            .min_w(px(0.))
            .child(label.flex_shrink_0().whitespace_nowrap())
            .into_element()
    }
}

fn track_keys(c: Controls, anchor: ElementRef) {
    let focused = signal(false);
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get() {
            return;
        }
        let opts = KeyOptions {
            when: nsh_core::keymap::When::Always,
            for_focus: true,
            ..Default::default()
        };
        on_key_with("mod+f", opts, move |_| c.open());
        if !c.selection.with(String::is_empty) {
            on_key_with("mod+c", opts, move |_| copy(c.selection.get_untracked()));
        }
    });
}

pub(super) fn at_end(e: &ScrollEvent) -> bool {
    e.offset.y + e.size.height + px(4.) >= e.content_size.height
}

pub(crate) fn output_with(
    lines: Memo<Vec<SharedString>>,
    c: Controls,
    tint: impl Fn(usize) -> AdaptiveColor + Copy + 'static,
    extras: impl Fn(usize) -> Vec<FloatingMenuItem> + Copy + 'static,
) -> View {
    let filtered = c.filter(lines);
    let locate = move |index: usize| {
        filtered.with(|selection| {
            selection
                .as_ref()
                .map_or(Some(index), |v| v.get(index).copied())
        })
    };
    let count = move || {
        filtered.with(|selection| {
            selection
                .as_ref()
                .map_or_else(|| lines.with(Vec::len), Vec::len)
        })
    };
    let menu = move |index: Option<usize>, event: &ContextMenuEvent| {
        let mut items = Vec::new();
        let selected = c.selection.get_untracked();
        if !selected.is_empty() {
            items.push(FloatingMenuItem::action(
                Some(Lucide::Copy),
                nsh_core::t!("menu.copy"),
                None,
                false,
                move || copy(selected.clone()),
            ));
        }
        if let Some(i) = index
            && let Some(line) = lines.with_untracked(|v| v.get(i).cloned())
        {
            items.push(FloatingMenuItem::action(
                None,
                nsh_core::t!("console.line"),
                None,
                false,
                move || copy(line.to_string()),
            ));
        }
        items.push(FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("build_view.copy"),
            None,
            count() == 0,
            move || c.copy_visible(lines),
        ));
        items.push(FloatingMenuItem::divider());
        items.push(FloatingMenuItem::action(
            Some(Lucide::Search),
            nsh_core::t!("console.find"),
            None,
            false,
            move || c.open(),
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::TextWrap),
            nsh_core::t!("profiles.wrap"),
            None,
            false,
            move || c.toggle_wrap(),
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::ChevronsDown),
            nsh_core::t!("profiles.end"),
            None,
            false,
            move || c.end(),
        ));
        if let Some(i) = index {
            items.extend(extras(i));
        }
        show_floating_context_menu(event.page_position, items);
    };
    track_keys(c, c.log);
    let output = list(count, move |at| {
        let item = computed(move || {
            let i = locate(at.index())?;
            lines.with(|v| v.get(i).cloned().map(|line| (i, line)))
        });
        view()
            .min_h(px(18.))
            .px_2()
            .on_context_menu(move |event: &ContextMenuEvent| menu(locate(at.index()), event))
            .child(dynamic(move || {
                item.get()
                    .map(|(i, value)| row(value, c.wrap.get(), move || tint(i)))
            }))
    })
    .test_id(&format!("{}-output-list", c.prefix))
    .estimated_item_size(px(18.))
    .initial_scroll_at_end()
    .follow_end(px(4.))
    .follow_end_animated(true)
    .element_ref(&c.log)
    .focusable(true)
    .on_press(move |_: &PressEvent| c.log.focus())
    .on_scroll(move |e: &ScrollEvent| c.follow.set(at_end(e)))
    .flex_1()
    .w_full()
    .min_w(px(0.))
    .min_h(px(0.));
    view()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .h_full()
        .child(when(
            move || c.find.get(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .w_full()
                    .child(
                        text_field()
                            .test_id(&format!("{}-filter-field", c.prefix))
                            .element_ref(&c.field)
                            .auto_focus(true)
                            .flex_1()
                            .min_w(px(0.))
                            .placeholder(crate::i18n::tr_string("console.find"))
                            .value(move || c.query.get())
                            .on_change(move |v: &str| c.query.set(v.to_owned())),
                    )
                    .child(icon_button(
                        Lucide::X,
                        tr("tab_menu.close"),
                        || false,
                        move || c.toggle_find(),
                    ))
            },
        ))
        .child(
            view()
                .test_id(&format!("{}-log-text", c.prefix))
                .selectable(true)
                .on_text_selection_change(move |ev: &TextSelectionEvent| {
                    c.selection.set(ev.text.clone())
                })
                .on_context_menu(move |event: &ContextMenuEvent| menu(None, event))
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .w_full()
                .child(output),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn Stream() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let c = Controls::new().prefix("test");
        let data = signal(
            (0..3000)
                .map(|i| SharedString::from(format!("line-{i:04}")))
                .collect::<Vec<_>>(),
        );
        let lines = computed(move || data.get());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .h(px(30.))
                    .child(
                        nsh_base::button()
                            .on_press(move || data.update(|v| v.push("appended".into())))
                            .child(text("Append")),
                    )
                    .child(
                        nsh_base::button()
                            .on_press(move || c.end())
                            .child(text("Resume")),
                    )
                    .child(text(
                        move || if c.following() { "Following" } else { "Paused" },
                    )),
            )
            .child(output(lines, c))
            .child(crate::controls::floating_context_menu_layer())
    }
    fn start() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Stream>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(520.), px(270.));
        Headless::start(config).unwrap()
    }
    #[test]
    fn scrolling_up_pauses_and_explicit_end_resumes_a_long_stream() -> Result<(), String> {
        let mut app = start();
        app.wait_for("line-2999")?;
        app.wait_for_gone("line-1500", Duration::from_secs(1))?;
        app.scroll("id:test-output-list", px(-4000.))?;
        app.wait_for("Paused")?;
        app.press("Append")?;
        app.wait_for("Paused")?;
        app.wait_for_gone("appended", Duration::from_secs(1))?;
        app.press("Resume")?;
        app.wait_for("appended")?;
        app.wait_for("Following")
    }
    #[test]
    fn keyboard_filter_and_row_copy_refer_to_the_filtered_source() -> Result<(), String> {
        let mut app = start();
        app.wait_for("line-2999")?;
        app.press("id:test-output-list")?;
        app.press_key("mod+f")?;
        app.wait_for("id:test-filter-field")?;
        app.type_text("id:test-filter-field", "line-0117")?;
        app.wait_for("id:test-output-list >> line-0117")?;
        app.right_click("id:test-output-list >> line-0117")?;
        app.wait_for("Copy Line")?;
        app.press("Copy Line")?;
        assert_eq!(app.screen().clipboard(), Some("line-0117"));
        Ok(())
    }
}
