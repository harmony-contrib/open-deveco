//! One selection region per console. Data and per-line actions belong to the
//! owning tool. The list mounts only its viewport and a scrolling margin.
mod search;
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
    options: search::Options,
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
            options: search::Options::new(),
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
            after_render(move || self.log.focus());
            self.find.set(false);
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
    pub(super) fn copy_visible(self, lines: Memo<Vec<SharedString>>) {
        let value = untracked(|| {
            lines.with(|rows| {
                let query = self.query.get_untracked();
                if self.find.get() && self.options.filter.get() && !query.is_empty() {
                    self.options
                        .matches(&query, rows)
                        .rows
                        .iter()
                        .map(|&i| rows[i].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    rows.iter()
                        .map(SharedString::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            })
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

fn row(
    value: SharedString,
    wrap: bool,
    width: Signal<f32>,
    highlight: Option<std::ops::Range<usize>>,
    location: Option<(std::ops::Range<usize>, hilog::Link)>,
    tint: impl Fn() -> AdaptiveColor + 'static,
) -> AnyElement {
    let mut label = text("")
        .font_family("monospace")
        .text_size(px(12.5))
        .text_color(tint);
    let highlight = highlight.filter(|r| value.get(r.clone()).is_some());
    if location.is_none() && highlight.is_none() {
        label = label.child(text(value));
    } else {
        // A search match can cross a source link. Split at both sets of
        // boundaries to keep the entire location clickable.
        let mut start = 0;
        let mut ends = [value.len(); 5];
        if let Some((span, _)) = &location {
            ends[0] = span.start;
            ends[1] = span.end;
        }
        if let Some(hit) = &highlight {
            ends[2] = hit.start;
            ends[3] = hit.end;
        }
        ends.sort_unstable();
        for end in ends {
            if end == start {
                continue;
            }
            let mut part = text(value[start..end].to_owned());
            if let Some((span, link)) = &location
                && span.contains(&start)
            {
                let link = link.clone();
                part = part
                    .text_color(crate::theme::link)
                    .underline()
                    .cursor_pointer()
                    .on_press(move |_: &PressEvent| hilog::jump(&link));
            }
            if highlight.as_ref().is_some_and(|hit| hit.contains(&start)) {
                part = part.bg(|| theme().ring.opacity(0.3)).underline();
            }
            label = label.child(part);
            start = end;
        }
    }
    if wrap {
        label.w_full().into_element()
    } else {
        // Realized rows contribute their measured width to one horizontal
        // viewport. Keep the extent when the widest row scrolls out of view.
        view()
            .flex_row()
            .w_full()
            .child(label.flex_shrink_0().whitespace_nowrap().on_layout(
                move |b: &Bounds<Points>| {
                    let needed = b.size.width.0.ceil() + 16.;
                    if needed > width.get_untracked() {
                        width.set(needed);
                    }
                },
            ))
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
    extras: impl Fn(Option<usize>) -> Vec<FloatingMenuItem> + Copy + 'static,
) -> View {
    render(Lines::Snapshot(lines), c, tint, extras)
}

pub(super) fn hilog_output(
    c: Controls,
    tint: impl Fn(usize) -> AdaptiveColor + Copy + 'static,
    extras: impl Fn(Option<usize>) -> Vec<FloatingMenuItem> + Copy + 'static,
) -> View {
    render(Lines::HiLog, c, tint, extras)
}

// Streaming sources already own a searchable, incrementally maintained
// visible index. Only read realized rows rather than cloning all strings.
#[derive(Clone, Copy)]
enum Lines {
    Snapshot(Memo<Vec<SharedString>>),
    HiLog,
}

impl Lines {
    fn len(self) -> usize {
        match self {
            Self::Snapshot(lines) => lines.with(Vec::len),
            Self::HiLog => hilog::count(),
        }
    }
    fn at(self, index: usize) -> Option<SharedString> {
        match self {
            Self::Snapshot(lines) => lines.with(|v| v.get(index).cloned()),
            Self::HiLog => hilog::display(index),
        }
    }
}

fn render(
    lines: Lines,
    c: Controls,
    tint: impl Fn(usize) -> AdaptiveColor + Copy + 'static,
    extras: impl Fn(Option<usize>) -> Vec<FloatingMenuItem> + Copy + 'static,
) -> View {
    let width = signal(0f32);
    let viewport = signal(0f32);
    let empty = computed(move || lines.len() == 0);
    effect(move || {
        if empty.get() {
            width.set(0.);
        }
    });
    let search = search::Search::new(
        c,
        match lines {
            Lines::Snapshot(v) => v,
            Lines::HiLog => computed(Vec::<SharedString>::new),
        },
    );
    let filtered = search.filtered();
    let locate = move |index: usize| {
        filtered.with(|selection| {
            selection
                .as_ref()
                .map_or(Some(index), |v| v.get(index).copied())
        })
    };
    let count =
        move || filtered.with(|selection| selection.as_ref().map_or_else(|| lines.len(), Vec::len));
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
            && let Some(line) = untracked(|| lines.at(i))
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
            move || match lines {
                Lines::Snapshot(v) => c.copy_visible(v),
                Lines::HiLog => copy(hilog::copy_all()),
            },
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
        items.extend(extras(index));
        show_floating_context_menu(event.page_position, items);
    };
    track_keys(c, c.log);
    let output = list(count, move |at| {
        let item = computed(move || {
            let i = locate(at.index())?;
            lines.at(i).map(|line| (i, line))
        });
        view()
            .min_h(px(18.))
            .px_2()
            .on_context_menu(move |event: &ContextMenuEvent| menu(locate(at.index()), event))
            .child(dynamic(move || {
                item.get().map(|(i, value)| {
                    let highlight = match lines {
                        Lines::Snapshot(_) => search.highlight(at.index()),
                        Lines::HiLog => hilog::highlight(&value),
                    };
                    let location = match lines {
                        Lines::Snapshot(_) => hilog::location_range(&value),
                        Lines::HiLog => hilog::row(i, |r| r.location(&value)).flatten(),
                    };
                    row(value, c.wrap.get(), width, highlight, location, move || {
                        tint(i)
                    })
                })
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
    .h_full()
    .w(move || {
        px(if c.wrap.get() {
            viewport.get()
        } else {
            viewport.get().max(width.get())
        })
    })
    .flex_shrink_0()
    .min_h(px(0.));
    view()
        .flex_col()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .h_full()
        .child(when(move || c.find.get(), move || search.bar()))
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
                .on_layout(move |b: &Bounds<Points>| viewport.set(b.size.width.0))
                .child(
                    scroll()
                        .horizontal()
                        .test_id(&format!("{}-hscroll", c.prefix))
                        .w_full()
                        .h_full()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .child(output),
                ),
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
    #[component]
    fn WideLines() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let lines = computed(|| {
            (0..100)
                .map(|i| SharedString::from(format!("row-{i:03}-{}", "W".repeat(130))))
                .collect::<Vec<_>>()
        });
        view()
            .size_full()
            .child(output(lines, Controls::new().prefix("wide")))
    }
    #[test]
    fn a_single_horizontal_offset_survives_vertical_scrolling() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WideLines>());
        config.viewport = Size::new(px(430.), px(220.));
        let mut app = Headless::start(config).unwrap();
        let list = "id:wide-output-list";
        app.wait_for(list)?;
        let before = app.screen().layout(list)?.unwrap().bounds;
        assert!(before.size.width > px(600.), "{before:?}");
        app.wheel("id:wide-hscroll", point(px(100.), px(0.)))?;
        let left = app.screen().layout(list)?.unwrap().bounds.origin.x;
        assert!(left < before.origin.x);
        app.scroll(list, px(-180.))?;
        assert_eq!(app.screen().layout(list)?.unwrap().bounds.origin.x, left);
        Ok(())
    }

    #[test]
    fn escape_closes_a_filter_without_matches_and_returns_focus_to_the_output() -> Result<(), String>
    {
        let mut app = start();
        app.wait_for("line-2999")?;
        app.press("id:test-output-list")?;
        app.press_key("mod+f")?;
        app.type_text("id:test-filter-field", "absent-text")?;
        app.wait_for("0 results")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:test-filter-field", Duration::from_secs(1))?;
        app.wait_for("line-2999")?;
        app.press_key("mod+f")?;
        app.wait_for("id:test-filter-field")
    }
    #[test]
    fn find_options_and_navigation_stay_with_the_current_console() -> Result<(), String> {
        let mut app = start();
        app.wait_for("line-2999")?;
        app.press("id:test-output-list")?;
        app.press_key("mod+f")?;
        app.wait_for("id:test-filter-field")?;
        app.type_text("id:test-filter-field", "LINE-299")?;
        app.wait_for("1/10")?;
        app.press_key("enter")?;
        app.wait_for("2/10")?;
        app.press_key("shift+enter")?;
        app.wait_for("1/10")?;
        app.press("Previous Match")?;
        app.wait_for("10/10")?;
        app.press("Next Match")?;
        app.wait_for("1/10")?;
        app.press("Match Case")?;
        app.wait_for("0 results")?;
        app.press("Match Case")?;
        app.press("Match Whole Words")?;
        app.wait_for("0 results")?;
        app.press("Match Whole Words")?;
        app.press("Use Regular Expression")?;
        app.clear("id:test-filter-field")?;
        app.type_text("id:test-filter-field", "[")?;
        app.wait_for("Invalid regular expression")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:test-filter-field", Duration::from_secs(1))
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
