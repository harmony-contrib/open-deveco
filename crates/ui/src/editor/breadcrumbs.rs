//! Per-editor path and code navigation. Only text changes request a new
//! syntax snapshot. Moving the caret filters the current snapshot locally.
use crate::{
    controls::{hint_tooltip, lucide_icon, popup_key, semantic_icon, text_field},
    i18n::{tr, tr_string},
    icons::{self, Lucide},
    store::{
        self,
        breadcrumbs::{self as crumbs, Entry, Position, Target},
    },
};
use nsh_base::theme;
use nsh_core::{element::after_render, prelude::*};
use open_deveco_core::{BreadcrumbSymbol, TextPosition};

fn compact(mut path: Vec<Entry>, members: Vec<Entry>, width: f32) -> Vec<Entry> {
    // Fold parent directories first. Reserve the filename even in narrow splits.
    let estimate = |entry: &Entry| {
        let text: f32 = entry
            .label
            .chars()
            .map(|c| if c.is_ascii() { 7. } else { 13. })
            .sum();
        36. + text.min(140.)
    };
    let mut total = path.iter().chain(&members).map(estimate).sum::<f32>();
    let mut hidden = Vec::new();
    while path.len() > 2 && total > width {
        if hidden.is_empty() {
            total += 32.;
        }
        let dir = path.remove(1);
        total -= estimate(&dir);
        hidden.push(dir);
    }
    if !hidden.is_empty() {
        path.insert(
            1,
            Entry {
                label: "…".into(),
                target: Target::Collapsed(hidden),
            },
        );
    }
    path.extend(members);
    path
}

#[derive(Clone, Copy)]
struct Picker {
    split: bool,
    bar: ElementRef,
    anchor: Signal<ElementRef>,
    field: ElementRef,
    open: Signal<bool>,
    returning: Signal<bool>,
    folder: Signal<Option<SharedString>>,
    entries: Signal<Vec<Entry>>,
    search: Signal<String>,
    selected: Signal<usize>,
    path: Memo<Vec<Entry>>,
    symbols: Signal<Vec<BreadcrumbSymbol>>,
}

impl Picker {
    fn show(self, dir: Option<SharedString>, entries: Vec<Entry>, current: Option<&Target>) {
        let selected = entries
            .iter()
            .position(|e| Some(&e.target) == current)
            .unwrap_or_default();
        self.selected.set(selected);
        self.search.set(String::new());
        self.folder.set(dir);
        self.entries.set(entries);
        self.open.set(true);
        after_render(move || self.field.focus());
    }

    fn directory(self, dir: SharedString, current: Option<&Target>) {
        let children = crumbs::children(&dir);
        self.show(Some(dir), children, current);
    }

    fn parent(self) {
        if let Some(dir) = self.folder.get_untracked()
            && let Some(parent) = crumbs::parent(&dir)
        {
            self.directory(parent, Some(&Target::Directory(dir)));
        }
    }

    fn siblings(self, include_symbols: bool) {
        let path = self.path.get_untracked();
        let folder = path.iter().rev().find_map(|entry| match &entry.target {
            Target::Directory(dir) => Some(dir.clone()),
            _ => None,
        });
        let mut entries = folder.as_deref().map(crumbs::children).unwrap_or_default();
        if include_symbols && crumbs::members() {
            // Language plugins can provide a document outline without precise
            // scope extents. Retain their jump targets in the file menu.
            self.symbols.with_untracked(|all| {
                if all.is_empty() {
                    entries.extend(store::outline_symbols().into_iter().map(|symbol| Entry {
                        label: symbol.name.into(),
                        target: Target::Member(TextPosition {
                            line: symbol.line.saturating_sub(1),
                            column: 0,
                        }),
                    }));
                } else {
                    entries.extend(all.iter().map(Entry::member));
                }
            });
        }
        self.show(folder, entries, path.last().map(|e| &e.target));
    }

    fn choose(self, target: &Target) {
        match target {
            Target::Directory(dir) => {
                let current = self.path.with_untracked(|path| {
                    let pos = path.iter().position(|entry| entry.target == *target)?;
                    path.get(pos + 1).map(|e| e.target.clone())
                });
                self.directory(dir.clone(), current.as_ref());
            }
            Target::Collapsed(entries) => self.show(None, entries.clone(), None),
            Target::File(index) => {
                self.dismiss();
                store::focus_group(self.split);
                store::keep_tab(self.split, *index);
                super::activate_file(*index);
            }
            Target::Member(pos) => {
                self.dismiss();
                store::focus_group(self.split);
                store::navigation::jump(pos.line + 1, pos.column + 1);
            }
        }
    }

    fn dismiss(self) {
        self.open.set(false);
        crumbs::dismiss(self.split);
    }

    fn back_to_bar(self) {
        // Removing the focused search field emits a focus-out before the
        // platform acknowledges focus on the bar. This is an internal move.
        self.returning.set(true);
        self.open.set(false);
        after_render(move || self.bar.focus());
    }
}

fn icon(entry: &Entry, root: bool) -> AnyElement {
    let symbol = match entry.target {
        Target::File(_) => {
            return semantic_icon(icons::file_icon_for_path(&entry.label, None), 14.)
                .into_element();
        }
        Target::Directory(_) if root => Lucide::FolderRoot,
        Target::Directory(_) => Lucide::Folder,
        Target::Collapsed(_) => Lucide::Ellipsis,
        Target::Member(_) => Lucide::Braces,
    };
    lucide_icon(symbol, 14., move || {
        color(if root {
            theme().ring
        } else {
            theme().muted_foreground
        })
    })
    .into_element()
}

fn choice(picker: Picker, entry: Entry, index: usize) -> impl IntoElement {
    let anchor = element_ref();
    let active = move || picker.selected.get() == index;
    effect(move || {
        if active() {
            anchor.reveal(Default::default())
        }
    });
    view()
        .role(AccessibilityRole::Option)
        .test_id(&format!("crumb-option-{}", entry.label))
        .accessibility_state(move || AccessibilityState {
            selected: active(),
            ..Default::default()
        })
        .element_ref(&anchor)
        .w_full()
        .h(px(25.))
        .flex_row()
        .flex_shrink_0()
        .px_2()
        .gap_1p5()
        .items_center()
        .rounded(px(3.))
        .style_when(active, |s| s.bg(|| theme().sidebar_primary))
        .hover(|s| s.bg(|| theme().accent))
        .child(icon(&entry, false))
        .child(text(entry.label).flex_1().truncate().text_size(px(12.5)))
        .when(matches!(&entry.target, Target::Directory(_)), |v| {
            v.child(lucide_icon(Lucide::ChevronRight, 12., || {
                color(theme().muted_foreground)
            }))
        })
        .on_press(move || picker.choose(&entry.target))
}

fn options(picker: Picker, placement: Placement) -> impl IntoElement {
    let entries = computed(move || {
        let query = picker.search.get().to_lowercase();
        picker.entries.with(|rows| {
            rows.iter()
                .filter(|row| query.is_empty() || row.label.to_lowercase().contains(&query))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    for (key, down) in [("up", false), ("down", true)] {
        popup_key(key, move || {
            let n = entries.with_untracked(Vec::len).max(1);
            picker
                .selected
                .update(|i| *i = (*i + if down { 1 } else { n - 1 }) % n);
        });
    }
    let choose = move |directory_only: bool| {
        let target = entries.with_untracked(|rows| {
            rows.get(picker.selected.get_untracked())
                .map(|e| e.target.clone())
        });
        if let Some(target) = target
            && (!directory_only || matches!(target, Target::Directory(_)))
        {
            picker.choose(&target);
        }
    };
    effect(move || {
        if picker.search.with(String::is_empty) {
            popup_key("left", move || picker.parent());
            popup_key("right", move || choose(true));
        }
    });
    popup_key("escape", move || picker.back_to_bar());
    overlay()
        .anchor(&picker.anchor.get_untracked())
        .placement(placement)
        .align(Align::Start)
        .offset(px(2.))
        .margin(px(6.))
        .on_cancel(move || picker.back_to_bar())
        .on_press_outside(move |_: &Point<Points>| picker.dismiss())
        .child(
            view()
                .w(px(272.))
                .max_w(relative(1.))
                .flex_col()
                .p_1()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
                .bg(|| theme().popover)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .child(when(
                            move || {
                                picker
                                    .folder
                                    .with(|dir| dir.as_deref().and_then(crumbs::parent).is_some())
                            },
                            move || {
                                crate::controls::icon_button(
                                    Lucide::ArrowLeft,
                                    tr("navigation.back"),
                                    || false,
                                    move || picker.parent(),
                                )
                            },
                        ))
                        .child(
                            text_field()
                                .test_id("crumb-search")
                                .element_ref(&picker.field)
                                .flex_1()
                                .auto_focus(true)
                                .placeholder(tr_string("tabs.search"))
                                .value(move || picker.search.get())
                                .on_change(move |s: &str| {
                                    picker.selected.set(0);
                                    picker.search.set(s.to_owned());
                                })
                                .on_submit(move |_: &str| choose(false)),
                        ),
                )
                .child(
                    scroll().w_full().max_h(px(300.)).child(
                        view()
                            .role(AccessibilityRole::Listbox)
                            .w_full()
                            .flex_col()
                            .child(dynamic(move || {
                                entries
                                    .get()
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, e)| choice(picker, e, i).into_element())
                                    .collect::<Vec<_>>()
                            }))
                            .child(when(
                                move || entries.with(Vec::is_empty),
                                || {
                                    text(tr("panels.search_no_matches"))
                                        .p_2()
                                        .text_size(px(12.))
                                },
                            )),
                    ),
                ),
        )
}

fn activate(picker: Picker, anchor: ElementRef, target: &Target) {
    store::focus_group(picker.split);
    picker.anchor.set(anchor);
    if matches!(target, Target::File(_)) {
        picker.siblings(true);
    } else {
        picker.choose(target);
    }
}

fn segment(picker: Picker, entry: Entry, root: bool, anchor: ElementRef) -> impl IntoElement {
    let prefix = if picker.split { "split-" } else { "" };
    let id = match &entry.target {
        Target::Collapsed(_) => "collapsed".to_owned(),
        Target::Directory(_) if root => "root".to_owned(),
        Target::Member(_) => format!("symbol-{}", entry.label),
        _ => entry.label.to_string(),
    };
    let tip: SharedString = match &entry.target {
        Target::Collapsed(hidden) => hidden
            .iter()
            .map(|e| e.label.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
            .into(),
        Target::File(i) => store::tab_path(*i),
        _ => entry.label.clone(),
    };
    let collapsed = matches!(entry.target, Target::Collapsed(_));
    view()
        .element_ref(&anchor)
        .test_id(&format!("{prefix}crumb-{id}"))
        .role(AccessibilityRole::Button)
        .focusable(true)
        .label(entry.label.clone())
        .tooltip(hint_tooltip(tip))
        .h(px(23.))
        .min_w(px(if collapsed { 22. } else { 0. }))
        .flex_row()
        .items_center()
        .px_1()
        .gap_1()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .child(icon(&entry, root))
        .when(!collapsed, |v| {
            v.child(
                text(entry.label)
                    .max_w(px(140.))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
        })
        .on_press(move || activate(picker, anchor, &entry.target))
}

#[derive(Clone, Copy)]
pub(super) struct Bar {
    split: bool,
    pub(super) cursor: Signal<TextPosition>,
    symbols: Signal<Vec<BreadcrumbSymbol>>,
}

impl Bar {
    pub(super) fn new(split: bool) -> Self {
        Self {
            split,
            cursor: signal(TextPosition::default()),
            symbols: crumbs::symbols(split),
        }
    }

    pub(super) fn slot(self, at: Position) -> impl IntoElement {
        let split = self.split;

        when(
            move || {
                store::pane_file_index(split).is_some()
                    && (crumbs::position() == at
                        || (at == Position::Top
                            && crumbs::position() == Position::Hidden
                            && crumbs::requested(split)))
            },
            move || navigation(self, at),
        )
    }
}

fn navigation(bar: Bar, at: Position) -> impl IntoElement {
    let Bar {
        split,
        cursor,
        symbols,
    } = bar;
    let document = computed(move || (store::pane_file_index(split), store::pane_path(split)));
    let path = computed(move || document.get().0.map(crumbs::path).unwrap_or_default());
    let current = computed(move || symbols.with(|all| crumbs::at_cursor(all, cursor.get())));
    let width = signal(0f32);
    let trail = computed(move || compact(path.get(), current.get(), width.get()));
    let bar = element_ref();
    let picker = Picker {
        split,
        bar,
        path,
        symbols,
        anchor: signal(bar),
        field: element_ref(),
        open: signal(false),
        returning: signal(false),
        folder: signal(None),
        entries: signal(Vec::new()),
        search: signal(String::new()),
        selected: signal(0usize),
    };
    let focused = signal(false);
    bar.on_focus_in(move || focused.set(true));
    let selected = signal(None::<usize>);
    bar.on_focus_out(move || {
        focused.set(false);
        if !picker.open.get_untracked()
            && !picker.returning.get_untracked()
            && crumbs::position() == Position::Hidden
            && crumbs::requested(split)
        {
            picker.dismiss();
        }
    });
    effect(move || {
        if crumbs::requested(split) {
            untracked(move || {
                picker.anchor.set(bar);
                picker.siblings(false);
            });
        }
    });
    effect(move || {
        if focused.get() && !picker.open.get() {
            popup_key("escape", move || {
                picker.dismiss();
                store::focus_group(split);
                crate::projects::after_render(|| super::editing::target().focus_source());
            });
        }
    });
    let placement = if at == Position::Top {
        Placement::Bottom
    } else {
        Placement::Top
    };
    view()
        .test_id(if split {
            "split-workspace-path"
        } else {
            "workspace-path"
        })
        .role(AccessibilityRole::Navigation)
        .label(tr("navigation.bar"))
        .focusable(true)
        .element_ref(&bar)
        .on_focus(move || picker.returning.set(false))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .w_full()
        .h(px(27.))
        .flex_row()
        .flex_shrink_0()
        .min_w(px(0.))
        .items_center()
        .px_1()
        .bg(|| theme().sidebar)
        .style_when(move || at == Position::Top, |s| s.border_b_1())
        .style_when(move || at == Position::Bottom, |s| s.border_t_1())
        .border_color(|| theme().border)
        .focus(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .flex_row()
                .items_center()
                .child(dynamic(move || {
                    let mut children = Vec::new();
                    let entries = trail.get();
                    let anchors: Vec<_> = entries.iter().map(|_| element_ref()).collect();
                    let controls = anchors.clone();
                    effect(move || {
                        if !focused.get() || picker.open.get() || controls.is_empty() {
                            return;
                        }
                        let last = controls.len() - 1;
                        for (key, back) in [("left", true), ("right", false)] {
                            let refs = controls.clone();
                            popup_key(key, move || {
                                let i = selected.get_untracked().unwrap_or(last).min(last);
                                let next = if back {
                                    i.saturating_sub(1)
                                } else {
                                    (i + 1).min(last)
                                };
                                refs[next].focus();
                            });
                        }
                        let refs = controls.clone();
                        popup_key("down", move || {
                            if let Some(i) = selected.get_untracked().filter(|&i| i < refs.len()) {
                                let entries = trail.get_untracked();
                                if let Some(entry) = entries.get(i) {
                                    activate(picker, refs[i], &entry.target);
                                }
                            } else {
                                picker.siblings(false);
                            }
                        });
                    });
                    for (index, entry) in entries.into_iter().enumerate() {
                        let anchor = anchors[index];
                        // The bar tracks focus across its entire subtree.
                        // Leaving a segment for its neighbor is not a blur.
                        anchor.on_focus_in(move || selected.set(Some(index)));
                        if index > 0 {
                            children.push(
                                lucide_icon(Lucide::ChevronRight, 12., || {
                                    color(theme().muted_foreground)
                                })
                                .into_element(),
                            );
                        }
                        children.push(segment(picker, entry, index == 0, anchor).into_element());
                    }
                    children
                })),
        )
        .child(when(
            move || picker.open.get(),
            move || options(picker, placement),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_testing::Headless;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(1);

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_sample_workspace_tree();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .child(
                        nsh_base::button()
                            .on_press(|| crumbs::set_position(Position::Bottom))
                            .child(text("Bottom")),
                    )
                    .child(
                        nsh_base::button()
                            .on_press(|| crumbs::set_position(Position::Hidden))
                            .child(text("Hidden")),
                    ),
            )
            .child(text(|| format!("Buffer {}", store::active_content())))
            .child(crate::editor::editor_pane())
    }

    fn start(width: f32) -> Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(width), px(640.));
        config.environment.os = Os::MacOs;
        Headless::start(config).unwrap()
    }

    #[test]
    fn navigation_bar_selects_the_current_child_and_returns_focus_on_second_escape()
    -> Result<(), String> {
        let mut app = start(920.);
        app.wait_for("id:crumb-Index.ets")?;
        app.press("id:editor-tab-0")?;
        app.press_key("cmd+up")?;
        app.wait_for("id:crumb-search")?;
        assert!(app.screen().selected("id:crumb-option-Index.ets")?);
        app.press_key("left")?;
        app.wait_for("id:crumb-option-src")?;
        assert!(app.screen().selected("id:crumb-option-src")?);
        app.press_key("left")?;
        app.wait_for("id:crumb-option-entry")?;
        assert!(app.screen().selected("id:crumb-option-entry")?);
        app.press_key("down")?;
        assert!(app.screen().selected("id:crumb-option-tools")?);
        app.press_key("up")?;
        assert!(app.screen().selected("id:crumb-option-entry")?);
        app.type_text("id:crumb-search", "TOOL")?;
        app.wait_for_gone("id:crumb-option-entry", TIMEOUT)?;
        app.press_key("enter")?;
        app.wait_for("id:crumb-option-run.rs")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:crumb-search", TIMEOUT)?;
        app.press_key("down")?;
        app.wait_for("id:crumb-search")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.press_key("x")?;
        app.wait_for("Buffer xsample")
    }

    #[test]
    fn temporary_path_navigates_segments_and_dismisses_on_blur() -> Result<(), String> {
        let mut app = start(920.);
        app.wait_for("id:workspace-path")?;
        app.press("Hidden")?;
        app.wait_for_gone("id:workspace-path", TIMEOUT)?;
        app.press("id:editor-tab-0")?;
        app.press_key("cmd+up")?;
        app.wait_for("id:crumb-search")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:crumb-search", TIMEOUT)?;
        app.wait_for("id:workspace-path")?;
        app.press_key("left")?;
        app.wait_for("id:crumb-src")?;
        app.press_key("left")?;
        app.wait_for("id:crumb-entry")?;
        app.press_key("right")?;
        app.press_key("down")?;
        app.wait_for("id:crumb-option-Index.ets")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:crumb-search", TIMEOUT)?;
        app.press("id:editor-tab-0")?;
        app.wait_for_gone("id:workspace-path", TIMEOUT)
    }

    #[test]
    fn collapsed_folders_are_keyboard_navigable() -> Result<(), String> {
        let mut app = start(205.);
        app.wait_for("id:crumb-collapsed")?;
        app.press("id:crumb-collapsed")?;
        app.wait_for("id:crumb-option-entry")?;
        app.press_key("down")?;
        assert!(app.screen().selected("id:crumb-option-src")?);
        app.press_key("right")?;
        app.wait_for("id:crumb-option-Index.ets")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:crumb-search", TIMEOUT)?;
        app.press_key("x")?;
        app.wait_for("Buffer xsample")
    }

    #[test]
    fn split_navigation_and_position_follow_physical_editors() -> Result<(), String> {
        let mut app = start(1100.);
        app.wait_for("id:workspace-path")?;
        assert!(
            app.screen()
                .layout("id:workspace-path")?
                .unwrap()
                .bounds
                .bottom()
                <= app
                    .screen()
                    .layout("id:workspace-editor")?
                    .unwrap()
                    .bounds
                    .top()
        );
        app.press("Split Right")?;
        app.wait_for("id:split-crumb-root")?;
        app.press("id:split-crumb-root")?;
        app.press("id:crumb-option-tools")?;
        app.press("id:crumb-option-run.rs")?;
        app.wait_for("id:split-crumb-run.rs")?;
        app.wait_for("id:crumb-Index.ets")?;
        app.press("Bottom")?;
        for prefix in ["", "split-"] {
            let path = app
                .screen()
                .layout(&format!("id:{prefix}workspace-path"))?
                .unwrap()
                .bounds;
            let editor = if prefix.is_empty() {
                "id:workspace-editor"
            } else {
                "id:split-editor"
            };
            assert!(path.top() >= app.screen().layout(editor)?.unwrap().bounds.bottom());
        }
        app.press("Hidden")?;
        app.wait_for_gone("id:workspace-path", TIMEOUT)?;
        app.wait_for_gone("id:split-workspace-path", TIMEOUT)?;
        app.press("id:split-editor-tab-1")?;
        app.press_key("cmd+up")?;
        app.wait_for("id:crumb-option-run.rs")?;
        app.press_key("escape")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:split-workspace-path", TIMEOUT)
    }

    #[test]
    fn members_follow_the_caret_without_including_siblings_or_exclusive_ends() {
        use open_deveco_core::TextRange;
        let pos = |line| TextPosition { line, column: 0 };
        let symbol = |label: &str, start, end| BreadcrumbSymbol {
            name: label.to_owned(),
            range: TextRange {
                start: pos(start),
                end: pos(end),
            },
        };
        let symbols = [
            symbol("Index", 0, 12),
            symbol("load()", 2, 5),
            symbol("build()", 5, 11),
            symbol("Column", 6, 9),
        ];
        let names = |line| {
            crumbs::at_cursor(&symbols, pos(line))
                .into_iter()
                .map(|e| e.label.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(7), ["Index", "build()", "Column"]);
        assert_eq!(names(9), ["Index", "build()"]);
        assert_eq!(names(4), ["Index", "load()"]);
        assert!(names(12).is_empty());
    }
}
