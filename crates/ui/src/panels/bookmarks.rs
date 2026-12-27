//! Bookmarks tool window: grouped named bookmark lists and breakpoints with
//! list creation/renaming, expand/collapse controls, source preview, and
//! bookmark description editing.
use crate::controls::{
    code, context_menu_action, context_menu_radio_action, context_submenu, hint_tooltip,
    icon_button, icon_menu_action, lucide_icon, menu_divider, modal_layer, modal_shell, popup_menu,
    primary_button, rows::Rows, secondary_button, select_trigger, selected_input, state_checkbox,
    text_field, with_context_menu,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store;
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::element::{KeyOptions, after_render, on_key_with};
use nsh_core::keymap::{OverFocused, When};
use nsh_core::prelude::*;
use open_deveco_core::model::BookmarkListNameError;
use open_deveco_core::{Bookmark, SourceBreakpoint};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Selection {
    List(String),
    Bookmark(PathBuf, u32),
    BreakpointsGroup,
    Breakpoint(PathBuf, u32),
}

impl Default for Selection {
    fn default() -> Self {
        Self::List(String::new())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ListDialog {
    Create {
        name: String,
        make_default: bool,
        move_bookmark: Option<(PathBuf, u32)>,
        error: Option<&'static str>,
        touched: bool,
    },
    Rename {
        original: String,
        name: String,
        make_default: bool,
        error: Option<&'static str>,
        touched: bool,
    },
}

#[derive(Clone, Default)]
struct PanelState {
    selected: Selection,
    dialog: Option<ListDialog>,
}

#[derive(Clone, Default)]
struct FocusState {
    pending: Option<Selection>,
    return_to: Option<ElementRef>,
    focused: Option<Selection>,
}

#[derive(Clone, Default)]
struct PanelFocused(bool);

fn state() -> Signal<PanelState> {
    crate::projects::local::<PanelState>()
}

fn focus_state() -> Signal<FocusState> {
    crate::projects::local::<FocusState>()
}

fn panel_focused() -> Signal<PanelFocused> {
    crate::projects::local::<PanelFocused>()
}

fn preview_cache() -> Signal<PreviewCache> {
    crate::projects::local::<PreviewCache>()
}

fn description_draft() -> Signal<DescriptionDraft> {
    crate::projects::local::<DescriptionDraft>()
}

fn set_selected(next: Selection) {
    if state().with_untracked(|s| s.selected != next) {
        state().update(|s| s.selected = next);
    }
}

fn set_focused_target(target: Selection) {
    focus_state().update(|f| f.focused = Some(target));
}

fn clear_focused_target(target: &Selection) {
    if focus_state().with_untracked(|f| f.focused.as_ref() == Some(target)) {
        focus_state().update(|f| {
            if f.focused.as_ref() == Some(target) {
                f.focused = None;
            }
        });
    }
}

fn default_list_label() -> String {
    let project = store::project_name();
    if project.is_empty() {
        tr("tabs.bookmarks")().to_string()
    } else {
        project.to_string()
    }
}

fn list_display_name(key: &str, project_name: &str) -> SharedString {
    if key.is_empty() {
        if project_name.is_empty() {
            tr("tabs.bookmarks")()
        } else {
            SharedString::from(project_name.to_owned())
        }
    } else {
        SharedString::from(key.to_owned())
    }
}

fn selected_named_list() -> Option<String> {
    state().with(|s| match &s.selected {
        Selection::List(name) if !name.trim().is_empty() => Some(name.trim().to_owned()),
        Selection::Bookmark(path, line) => store::navigation::bookmarks_all()
            .into_iter()
            .find(|bookmark| bookmark.same_location(path, *line))
            .map(|bookmark| bookmark.list.trim().to_owned())
            .filter(|name| !name.is_empty()),
        _ => None,
    })
}

fn list_name_error_key(err: BookmarkListNameError) -> &'static str {
    match err {
        BookmarkListNameError::Empty => "navigation.bookmark_list_empty",
        BookmarkListNameError::Duplicate | BookmarkListNameError::Protected => {
            "navigation.bookmark_list_duplicate"
        }
    }
}

fn open_create_dialog(move_bookmark: Option<(PathBuf, u32)>, return_to: Option<ElementRef>) {
    focus_state().update(|f| f.return_to = return_to);
    state().update(|s| {
        s.dialog = Some(ListDialog::Create {
            name: String::new(),
            make_default: true,
            move_bookmark,
            error: None,
            touched: false,
        });
    });
}

fn open_rename_dialog(list_name: &str, return_to: Option<ElementRef>) {
    let trimmed = list_name.trim().to_owned();
    if trimmed.is_empty() {
        return;
    }
    let make_default = store::navigation::active_bookmark_list() == trimmed;
    focus_state().update(|f| f.return_to = return_to);
    state().update(|s| {
        s.dialog = Some(ListDialog::Rename {
            original: trimmed.clone(),
            name: trimmed,
            make_default,
            error: None,
            touched: false,
        });
    });
}

fn open_selected_rename_dialog(return_to: Option<ElementRef>) {
    if let Some(name) = selected_named_list() {
        open_rename_dialog(&name, return_to);
    }
}

fn close_dialog_and_restore_focus() {
    let return_to = focus_state().with_untracked(|f| f.return_to);
    state().update(|s| s.dialog = None);
    focus_state().update(|f| f.return_to = None);
    if let Some(target) = return_to {
        after_render(move || target.focus());
    }
}

fn update_dialog_name(value: &str) {
    let default_label = default_list_label();
    state().update(|s| {
        let Some(dialog) = s.dialog.as_mut() else {
            return;
        };
        let (original, name, error, touched) = match dialog {
            ListDialog::Create {
                name,
                error,
                touched,
                ..
            } => (None, name, error, touched),
            ListDialog::Rename {
                original,
                name,
                error,
                touched,
                ..
            } => (Some(original.as_str()), name, error, touched),
        };
        *name = value.to_owned();
        *touched = true;
        *error = store::navigation::validate_bookmark_list_name(name, original, &default_label)
            .err()
            .map(list_name_error_key);
    });
}

fn submit_dialog(input_ref: ElementRef) {
    let Some(dialog) = state().with_untracked(|s| s.dialog.clone()) else {
        return;
    };
    let default_label = default_list_label();
    let result = match dialog {
        ListDialog::Create {
            name,
            make_default,
            move_bookmark,
            ..
        } => store::navigation::create_bookmark_list(&name, &default_label, make_default).inspect(
            |created| {
                if let Some((path, line)) = move_bookmark {
                    store::navigation::move_bookmark_to_list(&path, line, created);
                }
            },
        ),
        ListDialog::Rename {
            original,
            name,
            make_default,
            ..
        } => store::navigation::rename_bookmark_list(
            &original,
            &name,
            &default_label,
            Some(make_default),
        ),
    };
    match result {
        Ok(list_name) => {
            state().update(|s| {
                s.dialog = None;
                s.selected = Selection::List(list_name.clone());
            });
            focus_state().update(|f| {
                f.return_to = None;
                f.pending = Some(Selection::List(list_name));
            });
        }
        Err(err) => {
            let key = list_name_error_key(err);
            state().update(|s| {
                if let Some(
                    ListDialog::Create { error, touched, .. }
                    | ListDialog::Rename { error, touched, .. },
                ) = s.dialog.as_mut()
                {
                    *error = Some(key);
                    *touched = true;
                }
            });
            after_render(move || input_ref.focus());
        }
    }
}

fn bind_tree_shortcuts(
    anchor: ElementRef,
    target: Selection,
    rename_list_name: Option<String>,
    activate: impl Fn() + 'static,
    activate_on_key: bool,
) {
    let activate = stored(activate);
    effect(move || {
        let is_focused = focus_state().with(|f| f.focused.as_ref() == Some(&target))
            && state().with(|s| s.dialog.is_none());
        if !is_focused {
            return;
        }
        let opts = KeyOptions {
            for_focus: true,
            when: When::Always,
            ..Default::default()
        };
        if activate_on_key {
            on_key_with("enter", opts, move |_| activate.with(|f| f()));
            on_key_with("space", opts, move |_| activate.with(|f| f()));
        }
        on_key_with("mod+n", opts, move |_| {
            open_create_dialog(None, Some(anchor));
        });
        if let Some(list_name) = rename_list_name.clone() {
            for key in ["f2", "shift+f6"] {
                let list_name = list_name.clone();
                on_key_with(key, opts, move |_| {
                    open_rename_dialog(&list_name, Some(anchor));
                });
            }
        }
    });
}

fn bind_pending_focus(anchor: ElementRef, target: Selection) {
    effect(move || {
        if focus_state().with(|f| f.pending.as_ref() == Some(&target)) {
            focus_state().update(|f| {
                if f.pending.as_ref() == Some(&target) {
                    f.pending = None;
                }
            });
            after_render(move || anchor.focus());
        }
    });
}

fn focus_editor() {
    crate::plugins::EditorTarget::active().focus_source();
}

fn selection_is_valid(
    selection: &Selection,
    groups: &[(String, Vec<Bookmark>)],
    points: &[SourceBreakpoint],
) -> bool {
    match selection {
        Selection::List(name) => groups.iter().any(|(key, _)| key == name),
        Selection::Bookmark(path, line) => groups
            .iter()
            .flat_map(|(_, marks)| marks.iter())
            .any(|bookmark| bookmark.same_location(path, *line)),
        Selection::BreakpointsGroup => true,
        Selection::Breakpoint(file, line) => points
            .iter()
            .any(|point| point.file == *file && point.line == *line),
    }
}

fn focus_selection(selection: &Selection) -> Selection {
    let groups = store::navigation::bookmark_groups();
    let points = store::all_breakpoints();
    let (default_collapsed, custom_collapsed, breakpoints_collapsed) =
        store::navigation::bookmark_collapse_snapshot();
    match selection {
        Selection::List(name) if groups.iter().any(|(key, _)| key == name) => {
            Selection::List(name.clone())
        }
        Selection::Bookmark(path, line) => {
            if let Some(bookmark) = groups
                .iter()
                .flat_map(|(_, marks)| marks.iter())
                .find(|bookmark| bookmark.same_location(path, *line))
            {
                let key = bookmark.list.trim();
                let collapsed = if key.is_empty() {
                    default_collapsed
                } else {
                    custom_collapsed.get(key).copied().unwrap_or(false)
                };
                if collapsed {
                    Selection::List(key.to_owned())
                } else {
                    Selection::Bookmark(bookmark.path.clone(), bookmark.line)
                }
            } else {
                Selection::List(String::new())
            }
        }
        Selection::BreakpointsGroup => Selection::BreakpointsGroup,
        Selection::Breakpoint(file, line) => {
            if points
                .iter()
                .any(|point| point.file == *file && point.line == *line)
            {
                if breakpoints_collapsed {
                    Selection::BreakpointsGroup
                } else {
                    Selection::Breakpoint(file.clone(), *line)
                }
            } else {
                Selection::List(String::new())
            }
        }
        _ => Selection::List(String::new()),
    }
}

/// Focuses the active selection (or the project-named default list when no valid target exists).
pub(crate) fn request_focus() {
    store::navigation::ensure_bookmark_lists_loaded();
    let target = focus_selection(&state().with_untracked(|s| s.selected.clone()));
    if state().with_untracked(|s| s.selected != target) {
        state().update(|s| s.selected = target.clone());
    }
    focus_state().update(|f| f.pending = Some(target));
}

fn select_bookmark(bookmark: Bookmark) {
    set_selected(Selection::Bookmark(bookmark.path.clone(), bookmark.line));
    store::open_diagnostic_location(bookmark.path, bookmark.line, bookmark.column);
}

fn select_breakpoint(point: SourceBreakpoint) {
    set_selected(Selection::Breakpoint(point.file.clone(), point.line));
    store::open_diagnostic_location(point.file, point.line, point.column.unwrap_or(1));
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned()
}

fn selectable_row(
    test_id: String,
    rank: usize,
    rows: Rows,
    anchor: ElementRef,
    selected: Memo<bool>,
    on_focus: impl Fn() + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    rows.bind(move || rank, 1, anchor, || None, || {});
    anchor.on_focus_in(on_focus);
    view()
        .element_ref(&anchor)
        .test_id(&test_id)
        .role(AccessibilityRole::Option)
        .accessible(true)
        .focusable(true)
        .accessibility_state(move || AccessibilityState {
            selected: selected.get(),
            ..Default::default()
        })
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_1()
        .rounded(px(3.))
        .style_when(move || selected.get(), |s| s.bg(|| theme().sidebar_primary))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press_down(move || anchor.focus())
        .on_press(on_press)
}

fn move_to_list_submenu(
    path: PathBuf,
    line: u32,
    current_list: String,
    lists: &[String],
    project_name: &str,
    anchor: ElementRef,
) -> AnyElement {
    let mut items: Vec<AnyElement> = Vec::new();
    for key in lists {
        let key_owned = key.clone();
        let target_path = path.clone();
        let label = list_display_name(key, project_name);
        let is_current = current_list == *key;
        items.push(
            context_menu_radio_action(
                move || is_current,
                label,
                None,
                || false,
                move || {
                    store::navigation::move_bookmark_to_list(&target_path, line, &key_owned);
                },
            )
            .into_element(),
        );
    }
    items.push(menu_divider().into_element());
    let move_target = (path, line);
    items.push(
        context_menu_action(
            Some(Lucide::FolderPlus),
            tr("navigation.create_bookmark_list"),
            None,
            || false,
            move || open_create_dialog(Some(move_target.clone()), Some(anchor)),
        )
        .into_element(),
    );
    context_submenu(
        Some(Lucide::FolderInput),
        tr("navigation.move_bookmark_to_list"),
        items,
    )
    .into_element()
}

fn bookmark_row(
    index: usize,
    rank: usize,
    rows: Rows,
    bookmark: Bookmark,
    lists: &[String],
    project_name: &str,
) -> impl IntoElement {
    let location = format!("{}:{}", file_name(&bookmark.path), bookmark.line);
    let description = bookmark.description.clone();
    let mnemonic = bookmark.mnemonic;
    let list_name = bookmark.list.trim().to_owned();
    let selected = {
        let path = bookmark.path.clone();
        let line = bookmark.line;
        computed(move || {
            state().with(
                |s| matches!(&s.selected, Selection::Bookmark(p, l) if p == &path && *l == line),
            )
        })
    };
    let anchor = element_ref();
    let row_target = Selection::Bookmark(bookmark.path.clone(), bookmark.line);
    let focus_in_target = row_target.clone();
    let focus_out_target = row_target.clone();
    anchor.on_focus_in(move || set_focused_target(focus_in_target.clone()));
    anchor.on_focus_out(move || clear_focused_target(&focus_out_target));
    bind_pending_focus(anchor, row_target.clone());

    let activate_bookmark = bookmark.clone();
    bind_tree_shortcuts(
        anchor,
        row_target,
        (!list_name.is_empty()).then_some(list_name.clone()),
        move || select_bookmark(activate_bookmark.clone()),
        true,
    );

    let focus_path = bookmark.path.clone();
    let focus_line = bookmark.line;
    let press_bookmark = bookmark.clone();
    let row = selectable_row(
        format!("bookmarks.item-{index}"),
        rank,
        rows,
        anchor,
        selected,
        move || set_selected(Selection::Bookmark(focus_path.clone(), focus_line)),
        move || select_bookmark(press_bookmark.clone()),
    )
    .when(mnemonic.is_some(), |row| {
        row.child(
            text(mnemonic.map(|key| key.to_string()).unwrap_or_default())
                .px_1()
                .py_0p5()
                .rounded(px(3.))
                .bg(|| theme().sidebar_primary)
                .font_family("monospace")
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(10.5))
                .text_color(|| theme().sidebar_primary_foreground),
        )
    })
    .child(
        view()
            .flex_1()
            .min_w(px(0.))
            .flex_col()
            .gap_0p5()
            .child(
                text(location)
                    .truncate()
                    .text_size(px(12.))
                    .text_color(move || {
                        if selected.get() {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
            )
            .when(!description.is_empty(), {
                let description = description.clone();
                move |row| {
                    row.child(
                        text(description.clone())
                            .truncate()
                            .text_size(px(11.))
                            .text_color(move || {
                                if selected.get() {
                                    theme().sidebar_primary_foreground.opacity(0.82)
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
                }
            }),
    );

    let remove_path = bookmark.path.clone();
    let remove_line = bookmark.line;
    let mut menu_items = vec![move_to_list_submenu(
        bookmark.path,
        bookmark.line,
        list_name.clone(),
        lists,
        project_name,
        anchor,
    )];
    if !list_name.is_empty() {
        menu_items.push(
            context_menu_action(
                Some(Lucide::Pencil),
                tr("navigation.rename_bookmark_list"),
                None,
                || false,
                move || open_rename_dialog(&list_name, Some(anchor)),
            )
            .into_element(),
        );
    }
    menu_items.push(menu_divider().into_element());
    menu_items.push(
        context_menu_action(
            Some(Lucide::X),
            tr("navigation.remove_bookmark"),
            None,
            || false,
            move || {
                store::navigation::remove_bookmark(&remove_path, remove_line);
            },
        )
        .into_element(),
    );
    with_context_menu(row, menu_items)
}

fn breakpoint_row(
    index: usize,
    rank: usize,
    rows: Rows,
    point: SourceBreakpoint,
) -> impl IntoElement {
    let location = format!("{}:{}", file_name(&point.file), point.line);
    let enabled = point.enabled;
    let detail = point
        .condition
        .clone()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            point
                .log_message
                .clone()
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_default();
    let selected = {
        let file = point.file.clone();
        let line = point.line;
        computed(move || {
            state().with(
                |s| matches!(&s.selected, Selection::Breakpoint(f, l) if f == &file && *l == line),
            )
        })
    };
    let anchor = element_ref();
    let row_target = Selection::Breakpoint(point.file.clone(), point.line);
    let focus_in_target = row_target.clone();
    let focus_out_target = row_target.clone();
    anchor.on_focus_in(move || set_focused_target(focus_in_target.clone()));
    anchor.on_focus_out(move || clear_focused_target(&focus_out_target));
    bind_pending_focus(anchor, row_target.clone());

    let activate_point = point.clone();
    bind_tree_shortcuts(
        anchor,
        row_target,
        None,
        move || select_breakpoint(activate_point.clone()),
        true,
    );

    let focus_file = point.file.clone();
    let focus_line = point.line;
    let press_point = point.clone();
    selectable_row(
        format!("bookmarks.breakpoint-{index}"),
        rank,
        rows,
        anchor,
        selected,
        move || set_selected(Selection::Breakpoint(focus_file.clone(), focus_line)),
        move || select_breakpoint(press_point.clone()),
    )
    .child(
        view()
            .w(px(8.))
            .h(px(8.))
            .flex_shrink_0()
            .rounded(px(4.))
            .bg(move || {
                if enabled {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            }),
    )
    .child(
        view()
            .flex_1()
            .min_w(px(0.))
            .flex_col()
            .gap_0p5()
            .child(
                text(location)
                    .truncate()
                    .text_size(px(12.))
                    .text_color(move || {
                        if selected.get() {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
            )
            .when(!detail.is_empty(), {
                let detail = detail.clone();
                move |row| {
                    row.child(
                        text(detail.clone())
                            .truncate()
                            .font_family("monospace")
                            .text_size(px(10.5))
                            .text_color(move || {
                                if selected.get() {
                                    theme().sidebar_primary_foreground.opacity(0.82)
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
                }
            }),
    )
}

struct GroupHeaderSpec {
    test_id: String,
    label: SharedString,
    count: usize,
    rank: usize,
    expanded: bool,
    selected: Memo<bool>,
    is_default_target: Option<Memo<bool>>,
}

fn group_header_button(
    spec: GroupHeaderSpec,
    rows: Rows,
    anchor: ElementRef,
    on_focus: impl Fn() + 'static,
    on_toggle: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let GroupHeaderSpec {
        test_id,
        label,
        count,
        rank,
        expanded,
        selected,
        is_default_target,
    } = spec;
    let on_toggle = stored(on_toggle);
    let toggle = move || {
        on_toggle.with(|f| f());
        rows.restore_after_render(rank);
    };
    anchor.on_focus_in(on_focus);
    rows.node(move || rank, 0, anchor, move || Some(expanded), toggle)
        .test_id(&test_id)
        .selected(move || selected.get())
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .py_1()
        .justify_start()
        .rounded(px(3.))
        .style_when(move || selected.get(), |s| s.bg(|| theme().sidebar_primary))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(toggle)
        .child(lucide_icon(
            if expanded {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            },
            12.,
            move || {
                color(if selected.get() {
                    theme().sidebar_primary_foreground
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_left()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.5))
                .text_color(move || {
                    if selected.get() {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
        .when_some(is_default_target, |row, default_target| {
            row.child(when(
                move || default_target.get(),
                move || {
                    text(tr("navigation.bookmark_list_default"))
                        .test_id("bookmarks.list-active")
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(move || {
                            if selected.get() {
                                theme().sidebar_primary_foreground.opacity(0.18)
                            } else {
                                theme().muted
                            }
                        })
                        .text_size(px(9.5))
                        .text_color(move || {
                            if selected.get() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().muted_foreground
                            }
                        })
                },
            ))
        })
        .child(
            text(count.to_string())
                .text_size(px(10.5))
                .text_color(move || {
                    if selected.get() {
                        theme().sidebar_primary_foreground.opacity(0.82)
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

struct ListHeaderSpec {
    group_index: usize,
    key: String,
    label: SharedString,
    count: usize,
    rank: usize,
    expanded: bool,
    has_custom_lists: bool,
}

fn bookmark_list_header(spec: ListHeaderSpec, rows: Rows) -> impl IntoElement {
    let ListHeaderSpec {
        group_index,
        key,
        label,
        count,
        rank,
        expanded,
        has_custom_lists,
    } = spec;
    let anchor = element_ref();
    let list_target = Selection::List(key.clone());
    let focus_in_target = list_target.clone();
    let focus_out_target = list_target.clone();
    anchor.on_focus_in(move || set_focused_target(focus_in_target.clone()));
    anchor.on_focus_out(move || clear_focused_target(&focus_out_target));

    bind_pending_focus(anchor, list_target.clone());

    let key_for_selected = key.clone();
    let selected = computed(move || {
        state().with(|s| matches!(&s.selected, Selection::List(k) if k == &key_for_selected))
    });
    let key_for_default = key.clone();
    let is_default_target = computed(move || {
        (!key_for_default.is_empty() || has_custom_lists)
            && store::navigation::active_bookmark_list() == key_for_default
    });
    let key_for_focus = key.clone();
    let key_for_toggle = key.clone();

    let rename_key = (!key.is_empty()).then_some(key.clone());
    bind_tree_shortcuts(anchor, list_target, rename_key, || {}, false);

    let button_row = group_header_button(
        GroupHeaderSpec {
            test_id: format!("bookmarks.list-{group_index}"),
            label,
            count,
            rank,
            expanded,
            selected,
            is_default_target: Some(is_default_target),
        },
        rows,
        anchor,
        move || set_selected(Selection::List(key_for_focus.clone())),
        move || {
            set_selected(Selection::List(key_for_toggle.clone()));
            store::navigation::toggle_bookmark_list_collapsed(&key_for_toggle);
        },
    );

    let is_custom = !key.is_empty();
    let menu_key_rename = key.clone();
    let menu_key_default = key.clone();
    let menu_key_checked = key.clone();
    let menu_key_delete = key;
    with_context_menu(
        button_row,
        [
            context_menu_action(
                Some(Lucide::FolderPlus),
                tr("navigation.create_bookmark_list"),
                None,
                || false,
                move || open_create_dialog(None, Some(anchor)),
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Pencil),
                tr("navigation.rename_bookmark_list"),
                None,
                move || !is_custom,
                move || open_rename_dialog(&menu_key_rename, Some(anchor)),
            )
            .into_element(),
            context_menu_radio_action(
                move || store::navigation::active_bookmark_list() == menu_key_checked,
                tr("navigation.bookmark_list_set_default"),
                None,
                || false,
                move || {
                    store::navigation::set_active_bookmark_list(&menu_key_default);
                },
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Trash),
                tr("navigation.delete_bookmark_list"),
                None,
                move || !is_custom,
                move || {
                    store::navigation::delete_bookmark_list(&menu_key_delete);
                },
            )
            .into_element(),
            menu_divider().into_element(),
            context_menu_action(
                Some(Lucide::ChevronsUpDown),
                tr("navigation.bookmarks_expand_all"),
                None,
                || false,
                store::navigation::expand_all_bookmark_lists,
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::ChevronsDownUp),
                tr("navigation.bookmarks_collapse_all"),
                None,
                || false,
                store::navigation::collapse_all_bookmark_lists,
            )
            .into_element(),
        ],
    )
}

fn list_entries(rows: Rows) -> impl IntoElement {
    let groups = computed(store::navigation::bookmark_groups);
    let project = computed(store::project_name);
    let all = computed(store::navigation::bookmarks_all);
    let points = computed(store::all_breakpoints);
    let collapse = computed(store::navigation::bookmark_collapse_snapshot);
    dynamic(move || {
        let groups = groups.get();
        let project = project.get();
        let all = all.get();
        let points = points.get();
        let (default_collapsed, custom_collapsed, breakpoints_collapsed) = collapse.get();
        let has_custom_lists = groups.len() > 1;
        let list_keys: Vec<String> = groups.iter().map(|(key, _)| key.clone()).collect();
        let mut body = view()
            .test_id("bookmarks.tree")
            .w_full()
            .flex_col()
            .gap_0p5();
        let mut rank = 0usize;

        for (group_index, (key, bookmarks)) in groups.into_iter().enumerate() {
            let label = list_display_name(&key, &project);
            let collapsed = if key.is_empty() {
                default_collapsed
            } else {
                custom_collapsed.get(&key).copied().unwrap_or(false)
            };
            let expanded = !collapsed;
            body = body.child(bookmark_list_header(
                ListHeaderSpec {
                    group_index,
                    key: key.clone(),
                    label,
                    count: bookmarks.len(),
                    rank,
                    expanded,
                    has_custom_lists,
                },
                rows,
            ));
            rank += 1;
            if expanded {
                if bookmarks.is_empty() {
                    if key.is_empty() {
                        body = body.child(
                            text(tr("navigation.bookmarks_empty"))
                                .test_id("bookmarks.empty")
                                .px_2()
                                .py_1()
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        );
                    } else {
                        body = body.child(
                            text(tr("navigation.bookmark_list_empty_items"))
                                .test_id(&format!("bookmarks.list-empty-{group_index}"))
                                .px_2()
                                .py_1()
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                }
                for bookmark in bookmarks {
                    let index = all
                        .iter()
                        .position(|item| item.path == bookmark.path && item.line == bookmark.line)
                        .unwrap_or(0);
                    body = body.child(bookmark_row(
                        index, rank, rows, bookmark, &list_keys, &project,
                    ));
                    rank += 1;
                }
            }
        }

        let bp_anchor = element_ref();
        bp_anchor.on_focus_in(|| set_focused_target(Selection::BreakpointsGroup));
        bp_anchor.on_focus_out(|| clear_focused_target(&Selection::BreakpointsGroup));
        bind_pending_focus(bp_anchor, Selection::BreakpointsGroup);
        bind_tree_shortcuts(bp_anchor, Selection::BreakpointsGroup, None, || {}, false);
        let bp_selected =
            computed(|| state().with(|s| matches!(s.selected, Selection::BreakpointsGroup)));
        body = body.child(group_header_button(
            GroupHeaderSpec {
                test_id: "bookmarks.breakpoints-group".to_owned(),
                label: tr("navigation.breakpoints_group")(),
                count: points.len(),
                rank,
                expanded: !breakpoints_collapsed,
                selected: bp_selected,
                is_default_target: None,
            },
            rows,
            bp_anchor,
            || set_selected(Selection::BreakpointsGroup),
            || {
                set_selected(Selection::BreakpointsGroup);
                store::navigation::toggle_breakpoints_collapsed();
            },
        ));
        rank += 1;
        if !breakpoints_collapsed {
            for (index, point) in points.into_iter().enumerate() {
                body = body.child(breakpoint_row(index, rank, rows, point));
                rank += 1;
            }
        }
        body.into_element()
    })
}

enum Resolved {
    Bookmark(Bookmark),
    Breakpoint(SourceBreakpoint),
}

fn resolve(
    selection: &Selection,
    bookmarks: &[Bookmark],
    points: &[SourceBreakpoint],
) -> Option<Resolved> {
    match selection {
        Selection::List(list_name) => bookmarks
            .iter()
            .find(|bookmark| bookmark.list.trim() == list_name.trim())
            .cloned()
            .map(Resolved::Bookmark)
            .or_else(|| fallback(bookmarks, points)),
        Selection::Bookmark(path, line) => bookmarks
            .iter()
            .find(|bookmark| bookmark.same_location(path, *line))
            .cloned()
            .map(Resolved::Bookmark)
            .or_else(|| fallback(bookmarks, points)),
        Selection::Breakpoint(file, line) => points
            .iter()
            .find(|point| point.file == *file && point.line == *line)
            .cloned()
            .map(Resolved::Breakpoint)
            .or_else(|| fallback(bookmarks, points)),
        Selection::BreakpointsGroup => points
            .first()
            .cloned()
            .map(Resolved::Breakpoint)
            .or_else(|| fallback(bookmarks, points)),
    }
}

fn fallback(bookmarks: &[Bookmark], points: &[SourceBreakpoint]) -> Option<Resolved> {
    bookmarks
        .first()
        .cloned()
        .map(Resolved::Bookmark)
        .or_else(|| points.first().cloned().map(Resolved::Breakpoint))
}

#[derive(Clone, Default, PartialEq)]
struct PreviewCache {
    path: Option<PathBuf>,
    result: Option<Result<SharedString, String>>,
}

#[derive(Clone, Default, PartialEq)]
struct DescriptionDraft {
    key: Option<(PathBuf, u32)>,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PreviewTarget {
    Empty,
    Bookmark(PathBuf, u32),
    Breakpoint(PathBuf, u32),
}

fn bookmark_list_selector(
    path: PathBuf,
    line: u32,
    active: Memo<Option<Bookmark>>,
) -> impl IntoElement {
    let selector_ref = element_ref();
    let trigger = select_trigger()
        .element_ref(&selector_ref)
        .test_id("bookmarks.bookmark-list")
        .flex_1()
        .min_w(px(0.))
        .justify_between()
        .label(tr("navigation.bookmark_list_label"))
        .tooltip(hint_tooltip(tr("navigation.move_bookmark_to_list")))
        .child(
            text(move || {
                let project = store::project_name();
                let current_list = active.with(|item| {
                    item.as_ref()
                        .map(|bookmark| bookmark.list.trim().to_owned())
                        .unwrap_or_default()
                });
                list_display_name(&current_list, &project)
            })
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.))
            .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }));
    popup_menu().trigger(trigger).child(dynamic(move || {
        let project = store::project_name();
        let current_list = active.with(|item| {
            item.as_ref()
                .map(|bookmark| bookmark.list.trim().to_owned())
                .unwrap_or_default()
        });
        let groups = store::navigation::bookmark_groups();
        let mut items: Vec<AnyElement> = Vec::new();
        for (group_index, (key, _)) in groups.into_iter().enumerate() {
            let label = list_display_name(&key, &project);
            let is_current = current_list == key;
            let target_path = path.clone();
            items.push(
                crate::controls::icon_menu_radio_action(
                    move || is_current,
                    label,
                    move || {
                        store::navigation::move_bookmark_to_list(&target_path, line, &key);
                    },
                )
                .test_id(&format!("bookmarks.bookmark-list-item-{group_index}"))
                .into_element(),
            );
        }
        items.push(menu_divider().into_element());
        let target = (path.clone(), line);
        items.push(
            icon_menu_action(
                Some(Lucide::FolderPlus),
                tr("navigation.create_bookmark_list"),
                None,
                move || open_create_dialog(Some(target.clone()), Some(selector_ref)),
            )
            .test_id("bookmarks.bookmark-list-create")
            .into_element(),
        );
        items
    }))
}

fn preview_snippet(owner: Owner, path: PathBuf, line: u32) -> impl IntoElement {
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_1()
        .child(
            text(tr("navigation.preview_title"))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let buffer = store::source_text_for_path(&path);
                    let cache = preview_cache();
                    if buffer.is_none() && cache.with_untracked(|c| c.path.as_ref() != Some(&path))
                    {
                        cache.set(PreviewCache {
                            path: Some(path.clone()),
                            result: None,
                        });
                        let project = crate::services::app_services().project;
                        let file = path.clone();
                        owner.run(|| {
                            spawn(async move {
                                let request = file.clone();
                                let result = blocking(move || project.read_project_file(&request))
                                    .await
                                    .map_err(|error| error.to_string())
                                    .and_then(|result| {
                                        result
                                            .map(SharedString::from)
                                            .map_err(|error| error.to_string())
                                    });
                                preview_cache().update(|c| {
                                    if c.path.as_ref() == Some(&file) {
                                        c.result = Some(result);
                                    }
                                });
                            });
                        });
                    }
                    let content = if !store::format::is_text(&path) {
                        Ok(None)
                    } else if let Some(text) = buffer {
                        Ok(Some(text))
                    } else {
                        match cache.with(|c| {
                            (c.path.as_ref() == Some(&path))
                                .then(|| c.result.clone())
                                .flatten()
                        }) {
                            Some(result) => result.map(|text| Some(text.to_string())),
                            None => Err(String::new()),
                        }
                    };
                    match content {
                        Ok(Some(text)) => {
                            let (lines, target) = code::excerpt(text.as_str(), line, 4);
                            code::snippet("bookmarks.preview", &lines, target, &path, 12)
                                .into_element()
                        }
                        Ok(None) => text(tr("navigation.preview_unavailable"))
                            .test_id("bookmarks.preview-unavailable")
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground)
                            .into_element(),
                        Err(message) if message.is_empty() => {
                            text(tr("navigation.preview_loading"))
                                .test_id("bookmarks.preview-loading")
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                                .into_element()
                        }
                        Err(message) => text(message)
                            .test_id("bookmarks.preview-error")
                            .text_size(px(11.5))
                            .text_color(|| theme().destructive)
                            .into_element(),
                    }
                })),
        )
}

fn preview(owner: Owner) -> impl IntoElement {
    let target = computed(move || {
        let selection = state().with(|s| s.selected.clone());
        let bookmarks = store::navigation::bookmarks_all();
        let points = store::all_breakpoints();
        match resolve(&selection, &bookmarks, &points) {
            Some(Resolved::Bookmark(bookmark)) => {
                PreviewTarget::Bookmark(bookmark.path, bookmark.line)
            }
            Some(Resolved::Breakpoint(point)) => PreviewTarget::Breakpoint(point.file, point.line),
            None => PreviewTarget::Empty,
        }
    });
    dynamic(move || match target.get() {
        PreviewTarget::Empty => view()
            .test_id("bookmarks.preview-empty")
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .p_3()
            .child(
                text(tr("navigation.preview_empty"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element(),
        PreviewTarget::Bookmark(path, line) => {
            let lookup_path = path.clone();
            let active = computed(move || {
                store::navigation::bookmarks_all()
                    .into_iter()
                    .find(|item| item.same_location(&lookup_path, line))
            });
            let draft_path = path.clone();
            effect(move || {
                let desc = active.with(|item| {
                    item.as_ref()
                        .map(|bookmark| bookmark.description.clone())
                        .unwrap_or_default()
                });
                let key = (draft_path.clone(), line);
                if description_draft().with_untracked(|current| current.key.as_ref() != Some(&key))
                {
                    description_draft().set(DescriptionDraft {
                        key: Some(key),
                        text: desc,
                    });
                }
            });
            let name = file_name(&path);
            let remove_path = path.clone();
            let header = view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    text(move || {
                        let column = active.with(|item| item.as_ref().map_or(1, |b| b.column));
                        format!("{name}:{line}:{column}")
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
                .child(when(
                    move || active.with(|item| item.as_ref().and_then(|b| b.mnemonic).is_some()),
                    move || {
                        text(move || {
                            active.with(|item| {
                                item.as_ref()
                                    .and_then(|b| b.mnemonic)
                                    .map(|key| key.to_string())
                                    .unwrap_or_default()
                            })
                        })
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().sidebar_primary)
                        .font_family("monospace")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(10.5))
                        .text_color(|| theme().sidebar_primary_foreground)
                    },
                ))
                .child(
                    icon_button(
                        Lucide::X,
                        tr("navigation.remove_bookmark"),
                        || false,
                        move || {
                            store::navigation::remove_bookmark(&remove_path, line);
                        },
                    )
                    .test_id("bookmarks.remove"),
                );
            let submit_key = (path.clone(), line);
            let blur_key = (path.clone(), line);
            view()
                .w_full()
                .h_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .flex_col()
                .gap_2()
                .p_2()
                .child(header)
                .child(
                    text(path.display().to_string())
                        .w_full()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(tr("navigation.bookmark_list_label"))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(bookmark_list_selector(path.clone(), line, active)),
                )
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(tr("navigation.description"))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text_field()
                                .test_id("bookmarks.description")
                                .w_full()
                                .value(move || {
                                    description_draft().with(|current| current.text.clone())
                                })
                                .placeholder(tr_string("navigation.description_placeholder"))
                                .on_change(move |value: &str| {
                                    description_draft()
                                        .update(|current| current.text = value.to_owned());
                                })
                                .on_submit(move |value: &str| {
                                    store::navigation::set_bookmark_description(
                                        &submit_key.0,
                                        submit_key.1,
                                        value,
                                    );
                                })
                                .on_blur(move || {
                                    let value = description_draft()
                                        .with_untracked(|current| current.text.clone());
                                    store::navigation::set_bookmark_description(
                                        &blur_key.0,
                                        blur_key.1,
                                        &value,
                                    );
                                }),
                        ),
                )
                .child(preview_snippet(owner, path, line))
                .into_element()
        }
        PreviewTarget::Breakpoint(path, line) => {
            let lookup_path = path.clone();
            let active = computed(move || {
                store::all_breakpoints()
                    .into_iter()
                    .find(|point| point.file == lookup_path && point.line == line)
            });
            let detail = computed(move || {
                active.with(|item| {
                    item.as_ref().and_then(|point| {
                        point
                            .condition
                            .as_ref()
                            .map(|condition| format!("condition: {condition}"))
                            .or_else(|| point.log_message.clone())
                    })
                })
            });
            let name = file_name(&path);
            let jump_path = path.clone();
            let header = view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    text(move || {
                        let column =
                            active.with(|item| item.as_ref().and_then(|p| p.column).unwrap_or(1));
                        format!("{name}:{line}:{column}")
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::ExternalLink,
                        tr("navigation.preview_reveal"),
                        || false,
                        move || {
                            let column = active.with_untracked(|item| {
                                item.as_ref().and_then(|p| p.column).unwrap_or(1)
                            });
                            store::open_diagnostic_location(jump_path.clone(), line, column);
                        },
                    )
                    .test_id("bookmarks.reveal"),
                );
            view()
                .w_full()
                .h_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .flex_col()
                .gap_2()
                .p_2()
                .child(header)
                .child(
                    text(path.display().to_string())
                        .w_full()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(when(
                    move || detail.get().is_some(),
                    move || {
                        text(move || detail.get().unwrap_or_default())
                            .w_full()
                            .font_family("monospace")
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(preview_snippet(owner, path, line))
                .into_element()
        }
    })
}

fn options_menu(create_btn: ElementRef, rename_btn: ElementRef) -> impl IntoElement {
    let options_label = tr("navigation.bookmarks_options");
    let trigger = view()
        .test_id("bookmarks.options")
        .w(px(26.0))
        .h(px(26.0))
        .accessible(true)
        .label(options_label)
        .focusable(true)
        .cursor_pointer()
        .items_center()
        .justify_center()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip(options_label))
        .child(lucide_icon(Lucide::EllipsisVertical, 15.6, || {
            color(theme().sidebar_foreground)
        }));
    popup_menu().trigger(trigger).child(dynamic(move || {
        let can_modify_list = selected_named_list().is_some();
        vec![
            icon_menu_action(
                Some(Lucide::FolderPlus),
                tr("navigation.create_bookmark_list"),
                None,
                move || open_create_dialog(None, Some(create_btn)),
            )
            .test_id("bookmarks.options-create")
            .into_element(),
            icon_menu_action(
                Some(Lucide::Pencil),
                tr("navigation.rename_bookmark_list"),
                None,
                move || open_selected_rename_dialog(Some(rename_btn)),
            )
            .test_id("bookmarks.options-rename")
            .disabled(move || !can_modify_list)
            .into_element(),
            icon_menu_action(
                Some(Lucide::Trash),
                tr("navigation.delete_bookmark_list"),
                None,
                move || {
                    if let Some(name) = selected_named_list() {
                        store::navigation::delete_bookmark_list(&name);
                    }
                },
            )
            .test_id("bookmarks.options-delete")
            .disabled(move || !can_modify_list)
            .into_element(),
            menu_divider().into_element(),
            icon_menu_action(
                Some(Lucide::ChevronsUpDown),
                tr("navigation.bookmarks_expand_all"),
                None,
                store::navigation::expand_all_bookmark_lists,
            )
            .test_id("bookmarks.options-expand-all")
            .into_element(),
            icon_menu_action(
                Some(Lucide::ChevronsDownUp),
                tr("navigation.bookmarks_collapse_all"),
                None,
                store::navigation::collapse_all_bookmark_lists,
            )
            .test_id("bookmarks.options-collapse-all")
            .into_element(),
            menu_divider().into_element(),
            icon_menu_action(
                Some(Lucide::Minus),
                tr("explorer.hide_panel"),
                None,
                store::toggle_left_sidebar,
            )
            .test_id("bookmarks.options-hide")
            .into_element(),
        ]
    }))
}

fn toolbar() -> impl IntoElement {
    let create_btn = element_ref();
    let rename_btn = element_ref();
    view()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(
            icon_button(
                Lucide::BookmarkPlus,
                tr("navigation.mark"),
                || false,
                store::navigation::toggle_bookmark,
            )
            .test_id("bookmarks.add"),
        )
        .child(
            icon_button(
                Lucide::FolderPlus,
                tr("navigation.create_bookmark_list"),
                || false,
                move || open_create_dialog(None, Some(create_btn)),
            )
            .element_ref(&create_btn)
            .test_id("bookmarks.create_list"),
        )
        .child(
            icon_button(
                Lucide::Pencil,
                tr("navigation.rename_bookmark_list"),
                || false,
                move || open_selected_rename_dialog(Some(rename_btn)),
            )
            .element_ref(&rename_btn)
            .disabled(move || selected_named_list().is_none())
            .test_id("bookmarks.rename_list"),
        )
        .child(
            icon_button(
                Lucide::ChevronsUpDown,
                tr("navigation.bookmarks_expand_all"),
                || false,
                store::navigation::expand_all_bookmark_lists,
            )
            .test_id("bookmarks.expand_all"),
        )
        .child(
            icon_button(
                Lucide::ChevronsDownUp,
                tr("navigation.bookmarks_collapse_all"),
                || false,
                store::navigation::collapse_all_bookmark_lists,
            )
            .test_id("bookmarks.collapse_all"),
        )
        .child(options_menu(create_btn, rename_btn))
}

fn list_dialog_modal() -> impl IntoElement {
    let Some(initial) = state().with_untracked(|s| s.dialog.clone()) else {
        return view().into_element();
    };
    let (title_key, initial_name) = match &initial {
        ListDialog::Create { name, .. } => ("navigation.create_bookmark_list_title", name.clone()),
        ListDialog::Rename { name, .. } => ("navigation.rename_bookmark_list_title", name.clone()),
    };
    let end = initial_name.encode_utf16().count() as u32;
    let (input_ref, name_input) = selected_input(initial_name, end);
    let submit_from_input = input_ref;
    let submit_from_button = input_ref;
    let submit_from_key = input_ref;

    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            over_focused: OverFocused::Always,
            ..Default::default()
        },
        move |_| close_dialog_and_restore_focus(),
    );
    on_key_with(
        "enter",
        KeyOptions {
            when: When::Always,
            ..Default::default()
        },
        move |_| submit_dialog(submit_from_key),
    );

    let name_value = move || {
        state().with(|s| match &s.dialog {
            Some(ListDialog::Create { name, .. } | ListDialog::Rename { name, .. }) => name.clone(),
            None => String::new(),
        })
    };
    let error_key = computed(|| {
        state().with(|s| match &s.dialog {
            Some(ListDialog::Create { error, .. } | ListDialog::Rename { error, .. }) => *error,
            None => None,
        })
    });
    let make_default = move || {
        state().with(|s| match &s.dialog {
            Some(
                ListDialog::Create { make_default, .. } | ListDialog::Rename { make_default, .. },
            ) => *make_default,
            None => false,
        })
    };
    let set_make_default = move |checked: bool| {
        state().update(|s| {
            if let Some(
                ListDialog::Create { make_default, .. } | ListDialog::Rename { make_default, .. },
            ) = s.dialog.as_mut()
            {
                *make_default = checked;
            }
        });
    };

    modal_layer(
        tr(title_key),
        145,
        modal_shell(380.0)
            .test_id("bookmarks.list-dialog")
            .child(
                text(tr(title_key))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().popover_foreground),
            )
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        text(tr("navigation.bookmark_list_name"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        name_input
                            .test_id("bookmarks.list-name")
                            .w_full()
                            .value(name_value)
                            .placeholder(tr_string("navigation.bookmark_list_name_placeholder"))
                            .on_change(update_dialog_name)
                            .on_submit(move |_: &str| submit_dialog(submit_from_input)),
                    )
                    .child(when(
                        move || error_key.get().is_some(),
                        move || {
                            text(move || error_key.get().map(|key| tr(key)()).unwrap_or_default())
                                .test_id("bookmarks.list-error")
                                .text_size(px(11.5))
                                .text_color(|| theme().destructive)
                        },
                    )),
            )
            .child(
                state_checkbox(
                    tr("navigation.bookmark_list_set_default"),
                    move || {
                        if make_default() {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }
                    },
                    || false,
                    set_make_default,
                )
                .test_id("bookmarks.list-default-toggle"),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(tr("modals.cancel"), close_dialog_and_restore_focus)
                            .test_id("bookmarks.list-cancel"),
                    )
                    .child(
                        primary_button(tr("modals.ok"), move || submit_dialog(submit_from_button))
                            .test_id("bookmarks.list-submit"),
                    ),
            ),
    )
    .into_element()
}

pub(crate) fn panel() -> View {
    let owner = Owner::current();
    let rows = Rows::new();
    let panel_ref = element_ref();
    panel_ref.on_focus_in(|| panel_focused().set(PanelFocused(true)));
    panel_ref.on_focus_out(|| panel_focused().set(PanelFocused(false)));
    nsh_core::element::cleanup(|| {
        panel_focused().set(PanelFocused(false));
        focus_state().update(|f| f.focused = None);
    });
    let dialog_kind = computed(|| {
        state().with(|s| {
            s.dialog.as_ref().map(|dialog| match dialog {
                ListDialog::Create { .. } => (false, String::new()),
                ListDialog::Rename { original, .. } => (true, original.clone()),
            })
        })
    });
    effect(move || {
        let _ = store::navigation::project_root();
        store::navigation::ensure_bookmark_lists_loaded();
        let groups = store::navigation::bookmark_groups();
        let points = store::all_breakpoints();
        let invalid =
            state().with_untracked(|s| !selection_is_valid(&s.selected, &groups, &points));
        if invalid {
            state().update(|s| s.selected = Selection::List(String::new()));
        }
    });
    effect(move || {
        if panel_focused().with(|f| f.0) && dialog_kind.get().is_none() {
            on_key_with(
                "escape",
                KeyOptions {
                    when: When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if !crate::modals::is_open() && state().with_untracked(|s| s.dialog.is_none()) {
                        focus_editor();
                    }
                },
            );
        }
    });
    view()
        .element_ref(&panel_ref)
        .test_id("bookmarks.panel")
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(|| theme().sidebar_border)
                .child(
                    text(tr("tabs.bookmarks"))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(toolbar()),
        )
        .child(
            view().flex_1().w_full().min_h(px(0.)).child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .size(px(176.))
                            .size_range(px(112.)..px(260.))
                            .child(scroll().w_full().h_full().p_1p5().child(list_entries(rows))),
                    )
                    .child(
                        resizable_panel().min_size(px(128.)).child(
                            view()
                                .w_full()
                                .h_full()
                                .min_w(px(0.))
                                .bg(|| theme().background)
                                .child(preview(owner)),
                        ),
                    ),
            ),
        )
        .child(when(move || dialog_kind.get().is_some(), list_dialog_modal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(5);

    #[component]
    fn BookmarksHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(PathBuf::from("/samples/bookmarks-panel-486"));
        store::seed_plugin_editor_arkts("l1\nl2\nl3\nl4\nl5\nl6");
        store::set_editor_cursor_pos(3, 1);
        store::navigation::toggle_bookmark_with_mnemonic('1', "Entry point");
        store::update_breakpoints(
            vec![open_deveco_core::SourceBreakpoint {
                file: PathBuf::from("active.ets"),
                line: 5,
                ..Default::default()
            }],
            None,
        );
        view()
            .size_full()
            .flex_row()
            .child(view().w(px(560.)).h_full().child(panel()))
            .child(view().w(px(220.)).flex_col().child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!(
                    "Cursor {line}:{column} Description {:?}",
                    store::navigation::bookmark_description(Path::new("active.ets"), 3)
                )
            })))
    }

    fn start() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BookmarksHarness>());
        config.viewport = nsh_engine::Size::new(px(820.), px(560.));
        config.environment.os = nsh_core::platform::Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn bookmarks_panel_groups_previews_edits_description_and_jumps() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.wait_for("id:bookmarks.breakpoints-group")?;
        app.wait_for("id:bookmarks.breakpoint-0")?;
        app.wait_for("id:bookmarks.preview")?;
        app.wait_for("id:bookmarks.description")?;
        app.wait_for("Cursor 3:1 Description Some(\"Entry point\")")?;
        app.clear("id:bookmarks.description")?;
        app.type_text("id:bookmarks.description", "Renamed")?;
        app.press_key("enter")?;
        app.wait_for("Cursor 3:1 Description Some(\"Renamed\")")?;
        app.press("id:bookmarks.breakpoint-0")?;
        app.wait_for("Cursor 5:1 Description Some(\"Renamed\")")?;
        app.wait_for("active.ets:5:1")?;
        assert!(app.screen().selected("id:bookmarks.breakpoint-0")?);
        assert!(!app.screen().selected("id:bookmarks.item-0")?);
        app.press("id:bookmarks.item-0")?;
        app.wait_for("Cursor 3:1 Description Some(\"Renamed\")")?;
        assert!(app.screen().selected("id:bookmarks.item-0")?);
        assert!(!app.screen().selected("id:bookmarks.breakpoint-0")?);
        app.press("id:bookmarks.breakpoints-group")?;
        app.wait_for_gone("id:bookmarks.breakpoint-0", TIMEOUT)
    }

    #[component]
    fn NamedListsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(PathBuf::from("/samples/bookmarks-lists-342"));
        store::seed_plugin_editor_arkts("l1\nl2\nl3\nl4\nl5\nl6");
        store::set_editor_cursor_pos(3, 1);
        store::navigation::toggle_bookmark_with_mnemonic('1', "Entry point");
        store::set_editor_cursor_pos(1, 1);
        let open = signal(true);

        view()
            .size_full()
            .flex_row()
            .child(when(
                move || open.get(),
                move || view().w(px(560.)).h_full().child(panel()),
            ))
            .child(
                view()
                    .w(px(260.))
                    .flex_col()
                    .gap_1()
                    .child(text(|| {
                        let (line, column) = store::editor_cursor_pos();
                        format!("Cursor {line}:{column}")
                    }))
                    .child(text(|| {
                        let groups: Vec<_> = store::navigation::bookmark_groups()
                            .into_iter()
                            .map(|(name, marks)| {
                                (
                                    name,
                                    marks
                                        .into_iter()
                                        .map(|m| (m.line, m.column, m.description, m.mnemonic))
                                        .collect::<Vec<_>>(),
                                )
                            })
                            .collect();
                        format!("Groups {groups:?}")
                    }))
                    .child(
                        crate::controls::secondary_button("Top", || {
                            store::set_editor_cursor_pos(1, 1);
                        })
                        .test_id("bookmarks.cursor-top"),
                    )
                    .child(
                        crate::controls::secondary_button("Toggle Panel", move || {
                            open.update(|v| *v = !*v)
                        })
                        .test_id("bookmarks.toggle-host"),
                    )
                    .child(
                        crate::controls::secondary_button("Light Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Light,
                                    ..Default::default()
                                },
                                None,
                            );
                        })
                        .test_id("bookmarks.theme-light"),
                    )
                    .child(
                        crate::controls::secondary_button("Dark Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Dark,
                                    ..Default::default()
                                },
                                None,
                            );
                        })
                        .test_id("bookmarks.theme-dark"),
                    ),
            )
    }

    fn run_named_list_flow(theme_btn: &str) -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NamedListsHarness>());
        config.viewport = nsh_engine::Size::new(px(860.), px(620.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:bookmarks.panel")?;
        app.press(theme_btn)?;
        app.wait_for("id:bookmarks.list-0")?;
        app.wait_for("id:bookmarks.item-0")?;

        // Default list is protected against rename.
        app.press("id:bookmarks.list-0")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;
        assert!(!app.screen().enabled("id:bookmarks.rename_list")?);
        app.press("id:bookmarks.list-0")?;
        app.wait_for("id:bookmarks.item-0")?;

        // Empty name, whitespace, default-name duplicate, and Escape cancel create nothing.
        app.press("id:bookmarks.create_list")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.press("id:bookmarks.list-submit")?;
        app.wait_for("id:bookmarks.list-error")?;
        app.wait_for("List name cannot be empty.")?;
        app.type_text("id:bookmarks.list-name", "open-deveco")?;
        app.wait_for("A bookmark list with this name already exists.")?;
        app.clear("id:bookmarks.list-name")?;
        app.type_text("id:bookmarks.list-name", "   ")?;
        app.press_key("enter")?;
        app.wait_for("List name cannot be empty.")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        assert_eq!(app.screen().count("id:bookmarks.list-1")?, 0);

        // Create named empty list via keyboard (mod+n) while tree has focus.
        app.press("id:bookmarks.item-0")?;
        app.press_key("ctrl+n")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.type_text("id:bookmarks.list-name", "Sprint")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        app.wait_for("id:bookmarks.list-1")?;
        app.wait_for("Sprint")?;
        app.wait_for("id:bookmarks.list-empty-1")?;
        app.wait_for("id:bookmarks.list-active")?;

        // Duplicate name rejected and Cancel closes without adding another group.
        app.press("id:bookmarks.create_list")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.type_text("id:bookmarks.list-name", "Sprint")?;
        app.wait_for("A bookmark list with this name already exists.")?;
        app.press("id:bookmarks.list-cancel")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        assert_eq!(app.screen().count("id:bookmarks.list-2")?, 0);

        // Move bookmark to named list via preview dropdown, preserving metadata & location.
        app.press("id:bookmarks.item-0")?;
        app.wait_for("id:bookmarks.bookmark-list")?;
        app.press("id:bookmarks.bookmark-list")?;
        app.wait_for("id:bookmarks.bookmark-list-item-1")?;
        app.press("id:bookmarks.bookmark-list-item-1")?;
        app.wait_for("id:bookmarks.empty")?;
        app.wait_for("Groups [(\"\", []), (\"Sprint\", [(3, 1, \"Entry point\", Some('1'))])]")?;

        // Expand All & Collapse All controls.
        app.press("id:bookmarks.collapse_all")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;
        app.press("id:bookmarks.expand_all")?;
        app.wait_for("id:bookmarks.item-0")?;

        // Collapse Sprint list, close and reopen Bookmarks panel -> state persists intact.
        app.press("id:bookmarks.list-1")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for_gone("id:bookmarks.panel", TIMEOUT)?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for("id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.list-1")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;

        // Re-focus Sprint header and verify keyboard Left collapse + F2 rename + Escape focus restore.
        app.press("id:bookmarks.list-1")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.press_key("left")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;

        assert!(app.screen().enabled("id:bookmarks.rename_list")?);
        app.press_key("f2")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.clear("id:bookmarks.list-name")?;
        app.press("id:bookmarks.list-submit")?;
        app.wait_for("List name cannot be empty.")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        app.wait_for("Sprint")?;

        // Escape restored focus to Sprint header, so F2 opens rename again right away.
        app.press_key("f2")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.clear("id:bookmarks.list-name")?;
        app.type_text("id:bookmarks.list-name", "QA Review")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        app.wait_for("QA Review")?;
        // Preserved collapsed state after rename and untouched target file/line/mnemonic.
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;
        app.wait_for("Groups [(\"\", []), (\"QA Review\", [(3, 1, \"Entry point\", Some('1'))])]")?;

        // Focus stayed on renamed QA Review header: Right expands, reset cursor to 1:1, focus header -> Right/Down/Enter jumps to 3:1.
        app.press_key("right")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.press("id:bookmarks.cursor-top")?;
        app.wait_for("Cursor 1:1")?;
        app.press("id:bookmarks.list-1")?;
        app.wait_for_gone("id:bookmarks.item-0", TIMEOUT)?;
        app.press_key("right")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Cursor 3:1")
    }

    #[test]
    fn bookmarks_panel_named_lists_validation_rename_collapse_keyboard_light_and_dark()
    -> Result<(), String> {
        run_named_list_flow("id:bookmarks.theme-light")?;
        run_named_list_flow("id:bookmarks.theme-dark")
    }

    #[component]
    fn EmptyBookmarksHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(PathBuf::from("/samples/empty-bookmarks-341"));
        store::seed_plugin_editor_arkts("line 1\nline 2");
        view()
            .size_full()
            .child(view().w(px(560.)).h_full().child(panel()))
    }

    #[test]
    fn empty_bookmarks_panel_selects_project_named_default_list_by_default() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EmptyBookmarksHarness>());
        config.viewport = nsh_engine::Size::new(px(600.), px(420.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.list-0 >> open-deveco")?;
        app.wait_for("id:bookmarks.empty")?;
        app.wait_for("id:bookmarks.preview-empty")?;
        assert!(app.screen().selected("id:bookmarks.list-0")?);
        Ok(())
    }

    #[test]
    fn toggling_focused_panel_and_moving_via_preview_dropdown_leaves_no_disposed_signal_panics()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NamedListsHarness>());
        config.viewport = nsh_engine::Size::new(px(860.), px(620.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.press("id:bookmarks.item-0")?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for_gone("id:bookmarks.panel", TIMEOUT)?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for("id:bookmarks.panel")?;

        app.press("id:bookmarks.create_list")?;
        app.wait_for("id:bookmarks.list-dialog")?;
        app.type_text("id:bookmarks.list-name", "Stable")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:bookmarks.list-dialog", TIMEOUT)?;
        app.wait_for("id:bookmarks.list-1")?;

        // Focusing Stable then focusing item-0 keeps preview dropdown stable without rebuilding popup_menu.
        app.press("id:bookmarks.item-0")?;
        app.wait_for("id:bookmarks.bookmark-list")?;
        app.press("id:bookmarks.bookmark-list")?;
        app.wait_for("id:bookmarks.bookmark-list-item-1")?;
        app.press("id:bookmarks.bookmark-list-item-1")?;
        app.wait_for("Groups [(\"\", []), (\"Stable\", [(3, 1, \"Entry point\", Some('1'))])]")?;

        // Unmounting panel while dropdown/tree row had focus must never panic on disposed owner signals.
        app.press("id:bookmarks.list-1")?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for_gone("id:bookmarks.panel", TIMEOUT)?;
        app.press("id:bookmarks.toggle-host")?;
        app.wait_for("id:bookmarks.panel")?;
        Ok(())
    }
}
