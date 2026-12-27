//! Per-editor path and code navigation. Only text changes request a new
//! syntax snapshot. Moving the caret filters the current snapshot locally.
use crate::{
    controls::{hint_tooltip, lucide_icon, popup_key, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    Directory,
    File,
    Symbols,
    Collapsed,
}

#[derive(Clone, PartialEq)]
struct View {
    folder: Option<SharedString>,
    scope: Scope,
    symbol_parent: Option<usize>,
    entries: Vec<Entry>,
    current: Option<Target>,
}

#[derive(Clone, Copy)]
struct Picker {
    split: store::GroupId,
    bar: ElementRef,
    anchor: Signal<ElementRef>,
    field: ElementRef,
    open: Signal<bool>,
    returning: Signal<bool>,
    folder: Signal<Option<SharedString>>,
    scope: Signal<Scope>,
    symbol_parent: Signal<Option<usize>>,
    entries: Signal<Vec<Entry>>,
    search: Signal<String>,
    selected: Signal<usize>,
    history: Signal<Vec<View>>,
    path: Memo<Vec<Entry>>,
    symbols: Signal<Vec<BreadcrumbSymbol>>,
}

impl Picker {
    fn snapshot(self) -> View {
        let selected = self.selected.get_untracked();
        let current = self
            .entries
            .with_untracked(|entries| entries.get(selected).map(|entry| entry.target.clone()));
        View {
            folder: self.folder.get_untracked(),
            scope: self.scope.get_untracked(),
            symbol_parent: self.symbol_parent.get_untracked(),
            entries: self.entries.get_untracked(),
            current,
        }
    }

    fn show_view(self, view: View, push: bool) {
        if push {
            let current = self.snapshot();
            self.history.update(|history| {
                history.push(current);
                if history.len() > 32 {
                    history.remove(0);
                }
            });
        }
        let selected = view
            .entries
            .iter()
            .position(|entry| view.current.as_ref() == Some(&entry.target))
            .unwrap_or_default();
        self.selected.set(selected);
        self.search.set(String::new());
        self.folder.set(view.folder);
        self.scope.set(view.scope);
        self.symbol_parent.set(view.symbol_parent);
        self.entries.set(view.entries);
        self.open.set(true);
        after_render(move || self.field.focus());
    }

    fn directory_view(self, dir: SharedString, current: Option<Target>) -> View {
        View {
            folder: Some(dir.clone()),
            scope: Scope::Directory,
            symbol_parent: None,
            entries: crumbs::children(&dir),
            current,
        }
    }

    fn file_view(self, include_symbols: bool) -> View {
        let path = self.path.get_untracked();
        let folder = path.iter().rev().find_map(|entry| match &entry.target {
            Target::Directory(dir) => Some(dir.clone()),
            _ => None,
        });
        let mut entries = folder.as_deref().map(crumbs::children).unwrap_or_default();
        if include_symbols && crumbs::members() {
            entries.extend(self.symbol_list(None));
        }
        View {
            folder,
            scope: Scope::File,
            symbol_parent: None,
            entries,
            current: path.last().map(|entry| entry.target.clone()),
        }
    }

    fn symbol_list(self, parent: Option<usize>) -> Vec<Entry> {
        let symbols = self.symbols.get_untracked();
        if symbols.is_empty() {
            return if parent.is_none() {
                crumbs::outline_entries(&store::outline_symbols())
            } else {
                Vec::new()
            };
        }
        match parent {
            Some(index) => crumbs::symbol_children(&symbols, index),
            None => crumbs::root_symbols(&symbols),
        }
    }

    fn current_dir_for(self, target: &Target) -> Option<Target> {
        let path = self.path.get_untracked();
        path.iter()
            .position(|entry| entry.target == *target)
            .and_then(|position| path.get(position + 1))
            .map(|entry| entry.target.clone())
    }

    fn siblings(self, include_symbols: bool) {
        self.history.set(Vec::new());
        self.show_view(self.file_view(include_symbols), false);
    }

    fn parent_directory(self) {
        if let Some(dir) = self.folder.get_untracked()
            && let Some(parent) = crumbs::parent(&dir)
        {
            self.show_view(
                self.directory_view(parent, Some(Target::Directory(dir))),
                false,
            );
        }
    }

    fn go_left(self) {
        let previous = {
            let mut previous: Option<View> = None;
            self.history.update(|history| previous = history.pop());
            previous
        };
        if let Some(view) = previous {
            self.show_view(view, false);
            return;
        }
        match self.scope.get_untracked() {
            Scope::Directory | Scope::File => self.parent_directory(),
            Scope::Collapsed => self.show_view(self.file_view(false), false),
            Scope::Symbols => {
                let symbols = self.symbols.get_untracked();
                let parent = self.symbol_parent.get_untracked();
                if let Some(index) = parent {
                    let scope_parent = crumbs::parent_symbol(&symbols, index);
                    let current = symbols.get(index).map(|symbol| Target::Symbol {
                        index,
                        range: symbol.range,
                    });
                    let entries = crumbs::symbol_siblings(&symbols, index);
                    self.show_view(
                        View {
                            folder: None,
                            scope: Scope::Symbols,
                            symbol_parent: scope_parent,
                            entries,
                            current,
                        },
                        false,
                    );
                } else {
                    self.show_view(self.file_view(false), false);
                }
            }
        }
    }

    fn can_left(self) -> bool {
        !self.history.with(|history| history.is_empty())
            || self
                .folder
                .with(|dir| dir.as_deref().and_then(crumbs::parent).is_some())
            || !matches!(self.scope.get(), Scope::Directory | Scope::File)
    }

    fn activate_symbol(self, index: usize) {
        let symbols = self.symbols.get_untracked();
        let Some(symbol) = symbols.get(index) else {
            self.siblings(true);
            return;
        };
        let parent = crumbs::symbol_siblings(&symbols, index);
        let scope_parent = crumbs::parent_symbol(&symbols, index);
        let current = Some(Target::Symbol {
            index,
            range: symbol.range,
        });
        self.history.set(vec![self.file_view(false)]);
        self.show_view(
            View {
                folder: None,
                scope: Scope::Symbols,
                symbol_parent: scope_parent,
                entries: parent,
                current,
            },
            false,
        );
    }

    fn choose(self, target: &Target) {
        match target {
            Target::Directory(dir) => {
                let current = self.current_dir_for(target);
                self.show_view(self.directory_view(dir.clone(), current), true);
            }
            Target::Collapsed(entries) => self.show_view(
                View {
                    folder: None,
                    scope: Scope::Collapsed,
                    symbol_parent: None,
                    entries: entries.clone(),
                    current: None,
                },
                true,
            ),
            Target::File(index) => {
                self.dismiss();
                store::focus_group(self.split);
                store::keep_tab(self.split, *index);
                super::activate_file(*index);
            }
            Target::Member(_) | Target::Symbol { .. } => {
                if let Some(pos) = target.position() {
                    self.dismiss();
                    store::focus_group(self.split);
                    store::navigation::jump(pos.line + 1, pos.column + 1);
                }
            }
        }
    }

    fn drill(self, target: &Target) {
        match target {
            Target::Directory(_) => self.choose(target),
            Target::Collapsed(_) => self.choose(target),
            Target::File(index) => {
                let active =
                    self.path
                        .get_untracked()
                        .last()
                        .and_then(|entry| match &entry.target {
                            Target::File(index) => Some(*index),
                            _ => None,
                        });
                if active != Some(*index) {
                    self.choose(target);
                    return;
                }
                let view = View {
                    folder: None,
                    scope: Scope::Symbols,
                    symbol_parent: None,
                    entries: self.symbol_list(None),
                    current: None,
                };
                if view.entries.is_empty() {
                    self.choose(target);
                } else {
                    self.show_view(view, true);
                }
            }
            Target::Symbol { index, .. } => {
                let symbols = self.symbols.get_untracked();
                let children = crumbs::symbol_children(&symbols, *index);
                if children.is_empty() {
                    return;
                }
                self.show_view(
                    View {
                        folder: None,
                        scope: Scope::Symbols,
                        symbol_parent: Some(*index),
                        entries: children,
                        current: None,
                    },
                    true,
                );
            }
            Target::Member(_) => {}
        }
    }

    fn dismiss(self) {
        self.open.set(false);
        self.history.set(Vec::new());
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
            let label = entry.label.clone();
            return crate::plugins::file_icon_sized(move || label.clone(), None, None, 14.)
                .into_element();
        }
        Target::Directory(_) if root => Lucide::FolderRoot,
        Target::Directory(_) => {
            let label = entry.label.clone();
            let expanded = computed(|| false);
            return crate::plugins::file_icon_sized(
                move || label.clone(),
                None,
                Some(expanded),
                14.,
            )
            .into_element();
        }
        Target::Collapsed(_) => Lucide::Ellipsis,
        Target::Member(_) | Target::Symbol { .. } => Lucide::Braces,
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
                .filter(|row| crate::plugins::fuzzy_score(&query, &row.label).is_some())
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
    let choose = move |drill: bool| {
        let target = entries.with_untracked(|rows| {
            rows.get(picker.selected.get_untracked())
                .map(|e| e.target.clone())
        });
        if let Some(target) = target {
            if drill {
                picker.drill(&target);
            } else {
                picker.choose(&target);
            }
        }
    };
    effect(move || {
        if picker.search.with(String::is_empty) {
            popup_key("left", move || picker.go_left());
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
                            move || picker.can_left(),
                            move || {
                                crate::controls::icon_button(
                                    Lucide::ArrowLeft,
                                    tr("navigation.back"),
                                    || false,
                                    move || picker.go_left(),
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
    match target {
        Target::File(_) => {
            picker.siblings(true);
        }
        Target::Symbol { index, .. } => picker.activate_symbol(*index),
        Target::Member(_) => {
            let mut view = picker.file_view(true);
            view.current = Some(target.clone());
            picker.history.set(Vec::new());
            picker.show_view(view, false);
        }
        _ => picker.choose(target),
    }
}

fn segment(picker: Picker, entry: Entry, root: bool, anchor: ElementRef) -> impl IntoElement {
    let prefix = picker.split.prefix().to_string();
    let id = match &entry.target {
        Target::Collapsed(_) => "collapsed".to_owned(),
        Target::Directory(_) if root => "root".to_owned(),
        Target::Member(_) | Target::Symbol { .. } => format!("symbol-{}", entry.label),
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
        .h(move || px(crate::theme::display::breadcrumb_segment_height()))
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
    split: store::GroupId,
    pub(super) cursor: Signal<TextPosition>,
    symbols: Signal<Vec<BreadcrumbSymbol>>,
}

impl Bar {
    pub(super) fn new(split: impl Into<store::GroupId>) -> Self {
        let split = split.into();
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
        scope: signal(Scope::Directory),
        symbol_parent: signal(None),
        entries: signal(Vec::new()),
        search: signal(String::new()),
        selected: signal(0usize),
        history: signal(Vec::new()),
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
        .test_id(&format!("{}workspace-path", split.prefix()))
        .role(AccessibilityRole::Navigation)
        .label(tr("navigation.bar"))
        .focusable(true)
        .element_ref(&bar)
        .on_focus(move || picker.returning.set(false))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .w_full()
        .h(move || px(crate::theme::display::breadcrumbs_height()))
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

    #[component]
    fn SymbolHarness() -> impl IntoElement {
        use open_deveco_core::TextRange;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_plugin_editor_arkts(
            "@Component\nstruct Index {\n  build() {\n    Column() {\n      Text('a')\n    }\n  }\n  load() {\n    Row() {}\n  }\n}",
        );
        let range = |start: (u32, u32), end: (u32, u32)| TextRange {
            start: TextPosition {
                line: start.0,
                column: start.1,
            },
            end: TextPosition {
                line: end.0,
                column: end.1,
            },
        };
        let symbol = |name: &str, start: (u32, u32), end: (u32, u32)| BreadcrumbSymbol {
            name: name.to_owned(),
            range: range(start, end),
        };
        crumbs::seed_symbols(vec![
            symbol("Index", (1, 0), (10, 0)),
            symbol("build()", (2, 0), (7, 0)),
            symbol("Column", (3, 0), (6, 0)),
            symbol("Text('a')", (4, 0), (4, 15)),
            symbol("load()", (7, 0), (10, 0)),
            symbol("Row()", (8, 0), (9, 0)),
        ]);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| store::navigation::jump(5, 7))
                    .child(text("Move to Text")),
            )
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(crate::editor::editor_pane())
    }

    fn start_symbols() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SymbolHarness>());
        config.viewport = nsh_engine::Size::new(px(920.), px(640.));
        config.environment.os = Os::MacOs;
        Headless::start(config).unwrap()
    }

    #[test]
    fn symbol_segments_open_siblings_and_filter_with_fuzzy_search() -> Result<(), String> {
        let mut app = start_symbols();
        app.wait_for("id:workspace-path")?;
        app.press("Move to Text")?;
        app.wait_for("Cursor 5:7")?;
        app.wait_for("id:crumb-symbol-Column")?;
        app.press("id:crumb-symbol-build()")?;
        app.wait_for("id:crumb-option-load()")?;
        app.wait_for("id:crumb-option-build()")?;
        app.type_text("id:crumb-search", "load")?;
        app.wait_for_gone("id:crumb-option-build()", TIMEOUT)?;
        app.press_key("enter")?;
        app.wait_for_gone("id:crumb-search", TIMEOUT)?;
        app.wait_for("Cursor 8:1")
    }

    #[test]
    fn keyboard_drill_down_enters_symbol_children_and_left_restores_history() -> Result<(), String>
    {
        let mut app = start_symbols();
        app.wait_for("id:workspace-path")?;
        app.press("Move to Text")?;
        app.wait_for("id:crumb-symbol-Index")?;
        app.press("id:crumb-symbol-Index")?;
        app.wait_for("id:crumb-option-Index")?;
        app.press_key("right")?;
        app.wait_for("id:crumb-option-build()")?;
        app.wait_for("id:crumb-option-load()")?;
        app.press_key("right")?;
        app.wait_for("id:crumb-option-Column")?;
        app.press_key("left")?;
        app.wait_for("id:crumb-option-build()")?;
        app.press_key("left")?;
        app.wait_for("id:crumb-option-Index")?;
        Ok(())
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

    struct CrumbIconPlugins(std::sync::Arc<open_deveco_core::plugin::Catalog>);

    impl open_deveco_core::plugin::PluginService for CrumbIconPlugins {
        fn catalog(&self) -> std::sync::Arc<open_deveco_core::plugin::Catalog> {
            self.0.clone()
        }
    }

    struct RestoreCrumbIcons(open_deveco_core::AppServices);

    impl Drop for RestoreCrumbIcons {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn CrumbZedIconsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::theme::choose_icon_theme(false, Some("crumb.light".into()));
        store::seed_sample_workspace_tree();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn tabs_and_breadcrumbs_render_zed_icon_theme_across_light_and_dark() -> Result<(), String> {
        use open_deveco_core::plugin::{
            Catalog, DirectoryIconSet, FileIconEntry, IconTheme, ThemeAppearance,
        };
        use std::{collections::BTreeMap, sync::Arc};

        let old = crate::services::app_services();
        let _restore = RestoreCrumbIcons(old.clone());
        let svg_bytes: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#2288ff"/></svg>"##
                .as_slice(),
        );
        let catalog = Arc::new(Catalog {
            generation: 1,
            icon_themes: vec![
                IconTheme {
                    id: "crumb.light".into(),
                    plugin_id: "crumb-icons".into(),
                    family: "Crumb Icons".into(),
                    name: "Crumb Light".into(),
                    appearance: Some(ThemeAppearance::Light),
                    named_directory_icons: BTreeMap::from([(
                        "src".into(),
                        DirectoryIconSet {
                            collapsed: Some("icons/src.svg".into()),
                            expanded: Some("icons/src-open.svg".into()),
                        },
                    )]),
                    file_suffixes: BTreeMap::from([("ets".into(), "ets".into())]),
                    file_icons: BTreeMap::from([(
                        "ets".into(),
                        FileIconEntry {
                            path: "icons/ets.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([
                        ("icons/src.svg".into(), svg_bytes.clone()),
                        ("icons/src-open.svg".into(), svg_bytes.clone()),
                        ("icons/ets.svg".into(), svg_bytes.clone()),
                    ]),
                    ..Default::default()
                },
                IconTheme {
                    id: "crumb.dark".into(),
                    plugin_id: "crumb-icons".into(),
                    family: "Crumb Icons".into(),
                    name: "Crumb Dark".into(),
                    appearance: Some(ThemeAppearance::Dark),
                    named_directory_icons: BTreeMap::from([(
                        "src".into(),
                        DirectoryIconSet {
                            collapsed: Some("icons/dark-src.svg".into()),
                            expanded: Some("icons/dark-src-open.svg".into()),
                        },
                    )]),
                    file_suffixes: BTreeMap::from([("ets".into(), "ets".into())]),
                    file_icons: BTreeMap::from([(
                        "ets".into(),
                        FileIconEntry {
                            path: "icons/dark-ets.svg".into(),
                        },
                    )]),
                    assets: BTreeMap::from([
                        ("icons/dark-src.svg".into(), svg_bytes.clone()),
                        ("icons/dark-src-open.svg".into(), svg_bytes.clone()),
                        ("icons/dark-ets.svg".into(), svg_bytes),
                    ]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: Arc::new(CrumbIconPlugins(catalog)),
            ..old
        });

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CrumbZedIconsHarness>());
        config.viewport = nsh_engine::Size::new(px(920.), px(640.));
        config.environment.os = Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:crumb-Index.ets")?;
        app.wait_for("id:editor-tab-0 >> id:zed-icon:icons/ets.svg")?;
        app.wait_for("id:crumb-Index.ets >> id:zed-icon:icons/ets.svg")?;
        app.wait_for("id:crumb-src >> id:zed-icon:icons/src.svg")?;

        app.set_environment("dark", |env| {
            env.color_scheme = nsh_core::platform::ColorScheme::Dark;
        })?;
        app.wait_for("id:editor-tab-0 >> id:zed-icon:icons/dark-ets.svg")?;
        app.wait_for("id:crumb-Index.ets >> id:zed-icon:icons/dark-ets.svg")?;
        app.wait_for("id:crumb-src >> id:zed-icon:icons/dark-src.svg")
    }
}
