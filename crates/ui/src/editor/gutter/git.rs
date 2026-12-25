//! Git has a hit strip of its own, next to the code. It never forwards a
//! press to the editor's line numbers (which toggle breakpoints).
use super::*;
use crate::{
    controls::{icon_button, with_context_menu},
    editor::PaneEditorTypography,
    plugins::vcs::{self, annotate},
};
use nsh_core::element::{KeyOptions, on_key_with};
use open_deveco_core::plugin::vcs::{
    BlameLine, GitEditorInfo, GitLineChange, HunkAction, Operation,
};
use std::sync::Arc;

#[derive(Clone, Copy)]
struct Pane {
    split: crate::store::GroupId,
    handle: Handle,
    info: Memo<Arc<GitEditorInfo>>,
    active: Signal<Option<usize>>,
    viewport: Signal<Option<Viewport>>,
    doc: Memo<Option<Rc<Document>>>,
}

fn destination(
    changes: &[GitLineChange],
    current: Option<usize>,
    line: u32,
    next: bool,
) -> Option<usize> {
    if let Some(index) = current {
        return if next {
            (index + 1 < changes.len()).then_some(index + 1)
        } else {
            index.checked_sub(1)
        };
    }
    if next {
        let index = changes.partition_point(|c| c.start <= line);
        (index < changes.len()).then_some(index)
    } else {
        changes.partition_point(|c| c.start < line).checked_sub(1)
    }
}

impl Pane {
    fn select(self, index: usize) {
        let Some(api) = self.handle.api::<EditorApi>() else {
            return;
        };
        let Some(line) = self
            .info
            .with_untracked(|i| i.changes.get(index).map(|c| c.start))
        else {
            return;
        };
        store::focus_group(self.split);
        api.focus();
        api.go_to_line(line);
        api.reveal_position(EditorPosition::new(line, 0), false);
        self.active.set(Some(index));
    }

    fn step(self, next: bool) {
        let Some(api) = self.handle.api::<EditorApi>() else {
            return;
        };
        let line = api.selections().last().map_or(0, |s| s.head.line);
        let active = self.active.get_untracked();
        if let Some(i) = self
            .info
            .with_untracked(|v| destination(&v.changes, active, line, next))
        {
            self.select(i);
        }
    }

    fn close(self) {
        self.active.set(None);
        if let Some(api) = self.handle.api::<EditorApi>() {
            api.focus();
        }
    }

    fn keys(self, focused: Signal<bool>) {
        effect(move || {
            if (!focused.get() && self.active.get().is_none())
                || store::focused_group() != self.split
            {
                return;
            }
            let opts = KeyOptions {
                when: nsh_core::keymap::When::Always,
                over_focused: nsh_core::keymap::OverFocused::Always,
                ..Default::default()
            };
            for (key, next) in [("ctrl+alt+shift+up", false), ("ctrl+alt+shift+down", true)] {
                on_key_with(key, opts, move |_| {
                    if !crate::modals::is_open() {
                        self.step(next);
                    }
                });
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Added,
    Modified,
    Removed,
}

#[derive(Clone, Copy, PartialEq)]
struct Bar {
    index: usize,
    line: u32,
    top: Points,
    height: Points,
    left: Points,
    color: Kind,
}

fn visible(pane: Pane) -> Vec<Bar> {
    let Some(view) = pane.viewport.get() else {
        return vec![];
    };
    let Some(doc) = pane.doc.get() else {
        return vec![];
    };
    let Some(api) = pane.handle.api::<EditorApi>() else {
        return vec![];
    };
    let info = pane.info.get();
    let last = doc.lines.len().saturating_sub(1) as u32;
    let first = info
        .changes
        .partition_point(|c| c.start + c.added.max(1) <= view.first);
    let mut result = Vec::new();
    for (index, change) in info.changes.iter().enumerate().skip(first) {
        let line = change.start.min(last);
        if line > view.last {
            break;
        }
        let from = line.max(view.first);
        if view
            .folded
            .iter()
            .any(|f| from > f.start_line && from <= f.end_line)
        {
            continue;
        }
        let Some(bounds) = row(&api, from) else {
            continue;
        };
        let (top, height, color) = if change.added == 0 {
            // At EOF without a trailing LF the gap follows the last row.
            let edge = if change.start > last {
                bounds.bottom()
            } else {
                bounds.top()
            };
            ((edge - px(3.)).max(px(0.)), px(6.), Kind::Removed)
        } else {
            let end = (line + change.added - 1).min(view.last);
            let pos = EditorPosition::new(end, u32::MAX);
            let bottom = api
                .range_bounds(EditorRange::new(pos, pos))
                .first()
                .map_or(bounds.bottom(), |r| r.bounds.bottom());
            let color = if change.removed == 0 {
                Kind::Added
            } else {
                Kind::Modified
            };
            (bounds.top(), (bottom - bounds.top()).max(view.row), color)
        };
        result.push(Bar {
            index,
            line,
            left: px(WIDTH) + view.gutter - px(5.),
            top,
            height,
            color,
        });
    }
    result
}

#[derive(Clone, PartialEq)]
struct AnnotateBand {
    line: u32,
    index: usize,
    top: Points,
    height: Points,
    fraction: f32,
    contribution: String,
    annotation: BlameLine,
}

fn timestamps(info: &GitEditorInfo) -> (i64, i64) {
    let mut min = i64::MAX;
    let mut max = i64::MIN;
    for line in &info.annotations {
        let timestamp = if line.commit_timestamp > 0 {
            line.commit_timestamp
        } else {
            line.timestamp
        };
        if timestamp > 0 {
            min = min.min(timestamp);
            max = max.max(timestamp);
        }
    }
    if min == i64::MAX { (0, 0) } else { (min, max) }
}

fn annotation_bands(pane: Pane) -> Vec<AnnotateBand> {
    if !store::git::annotated() {
        return vec![];
    }
    let _ = annotate::prefs();
    let Some(view) = pane.viewport.get() else {
        return vec![];
    };
    let Some(doc) = pane.doc.get() else {
        return vec![];
    };
    let Some(api) = pane.handle.api::<EditorApi>() else {
        return vec![];
    };
    let info = pane.info.get();
    if info.annotations.is_empty() {
        return vec![];
    }
    let (min, max) = timestamps(&info);
    let last = doc.lines.len().saturating_sub(1) as u32;
    let start = view.first.min(last);
    let end = view.last.min(last);
    let mut result = Vec::new();
    for line in start..=end {
        let Some(annotation) = info.annotations.get(line as usize) else {
            continue;
        };
        if annotation.line != line + 1 {
            continue;
        }
        if view
            .folded
            .iter()
            .any(|fold| line > fold.start_line && line <= fold.end_line)
        {
            continue;
        }
        let Some(bounds) = row(&api, line) else {
            continue;
        };
        let start_pos = EditorPosition::new(line, 0);
        let end_pos = EditorPosition::new(line, u32::MAX);
        let bottom = api
            .range_bounds(EditorRange::new(start_pos, end_pos))
            .last()
            .map_or(bounds.bottom(), |bounds| bounds.bounds.bottom());
        let timestamp = if annotation.commit_timestamp > 0 {
            annotation.commit_timestamp
        } else {
            annotation.timestamp
        };
        let fraction = if max > min && timestamp > 0 {
            (timestamp - min) as f32 / (max - min) as f32
        } else {
            0.5
        };
        result.push(AnnotateBand {
            line,
            index: line as usize,
            top: bounds.top(),
            height: (bottom - bounds.top()).max(view.row),
            fraction,
            contribution: annotate::contribution(annotation),
            annotation: annotation.clone(),
        });
    }
    result
}

fn original(value: Arc<str>, split: crate::store::GroupId) -> impl IntoElement {
    let lines = value.lines().count().clamp(1, 7);
    let row = move || store::pane_line_height(split);
    nsh_base::editor()
        .test_id("git-hunk-original")
        .read_only(true)
        .line_numbers(false)
        .auto_focus(false)
        .classes(crate::theme::editor_classes())
        .value(Some(store::format::display(value.into())))
        .language(Some(store::pane_language(split)))
        .pane_typography(split)
        .w_full()
        .h(move || px(row() * lines as f32 + 12.))
}

// Binding a write lazily keeps the normal decoration pass independent of
// the index. The service revalidates the snapshot again at review/apply.
fn operation(pane: Pane, change: GitLineChange) -> Signal<Option<Operation>> {
    let result = signal(None);
    let Some(file) = store::pane_file_index(pane.split).and_then(store::plugin_file) else {
        return result;
    };
    if file.dirty || store::format::locked(pane.split) {
        return result;
    }
    let (Some((root, path)), Some(buffer)) = (store::git::locate(&file.full_path), file.content)
    else {
        return result;
    };
    let service = app_services().project;
    spawn(async move {
        match blocking(move || service.git_editor_hunk(&root, &path, &buffer, &change)).await {
            Ok(Ok(action)) => result.set(action),
            Ok(Err(e)) => store::set_status_custom(e.to_string()),
            Err(e) => store::set_status_custom(e.to_string()),
        }
    });
    result
}

fn line_offset(starts: &[usize], len: usize, line: usize) -> usize {
    starts.get(line).copied().unwrap_or(len)
}

fn editor_position(text: &str, offset: usize) -> EditorPosition {
    let offset = offset.min(text.len());
    let prefix = &text[..offset];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let column = text[start..offset].encode_utf16().count() as u32;
    EditorPosition::new(line, column)
}

/// Replace one Git hunk in the displayed buffer with its HEAD lines. The edit
/// is applied through `EditorApi::edit` so the editor's undo stack restores it.
fn rollback_edit(text: &str, change: &GitLineChange) -> Option<(EditorRange, String)> {
    let starts = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect::<Vec<_>>();
    let start_line = change.start as usize;
    let end_line = start_line.checked_add(change.added as usize)?;
    let start = line_offset(&starts, text.len(), start_line);
    let end = if change.added == 0 {
        start
    } else {
        line_offset(&starts, text.len(), end_line)
    };
    if start > end || end > text.len() {
        return None;
    }
    let replacement = change.original.replace("\r\n", "\n").replace('\r', "\n");
    Some((
        EditorRange::new(editor_position(text, start), editor_position(text, end)),
        replacement,
    ))
}

fn apply_rollback(pane: Pane, doc: &Document, change: &GitLineChange) -> bool {
    let Some((range, replacement)) = rollback_edit(&doc.text, change) else {
        return false;
    };
    let Some(api) = pane.handle.api::<EditorApi>() else {
        return false;
    };
    if api.value().as_str() != doc.text.as_str() {
        return false;
    }
    store::focus_group(pane.split);
    api.focus();
    api.edit(vec![EditorEdit::new(range, replacement)]);
    true
}

fn dirty_file(pane: Pane, doc: &Document) -> bool {
    store::pane_file_index(pane.split)
        .and_then(store::plugin_file)
        .is_some_and(|file| file.dirty && file.full_path == doc.path)
}

fn tools(pane: Pane, index: usize, info: Arc<GitEditorInfo>, doc: Rc<Document>) -> View {
    let change = info.changes[index].clone();
    let last = index + 1 == info.changes.len();
    let action = operation(pane, change.clone());
    let staged = move || {
        action.with(|op| {
            matches!(
                op,
                Some(Operation::Hunk {
                    action: HunkAction::Unstage,
                    ..
                })
            )
        })
    };
    let path = doc.path.clone();
    let write_doc = Rc::clone(&doc);
    let write_change = change.clone();
    let write = move |discard: bool| {
        let is_dirty = dirty_file(pane, &write_doc);
        let file = store::pane_file_index(pane.split).and_then(store::plugin_file);
        if pane.doc.get_untracked().as_deref() != Some(write_doc.as_ref())
            || !Arc::ptr_eq(&info, &store::git::editor_info(pane.split))
            || store::format::locked(pane.split)
            || file
                .as_ref()
                .is_none_or(|f| f.dirty || f.full_path != write_doc.path)
        {
            store::set_status_custom(nsh_core::t!("vcs.save_first"));
            pane.close();
            return;
        }
        if is_dirty {
            if !discard {
                store::set_status_custom(nsh_core::t!("vcs.save_first"));
                pane.close();
                return;
            }
            if apply_rollback(pane, &write_doc, &write_change) {
                pane.active.set(None);
            }
            return;
        }
        let Some(mut op) = action.get_untracked() else {
            return;
        };
        let Some((root, _)) = store::git::locate(&write_doc.path) else {
            return;
        };
        let accepted = if discard {
            let Operation::Hunk { action, .. } = &mut op else {
                return;
            };
            if *action != HunkAction::Stage {
                return;
            }
            *action = HunkAction::Discard;
            vcs::review_hunk(&root, op)
        } else {
            vcs::stage_hunk(&root, op)
        };
        if accepted {
            pane.active.set(None);
        }
    };
    let rollback = write.clone();
    let old = change.original.clone();
    let dirty_doc = Rc::clone(&doc);
    let dirty_disabled = move || {
        let dirty = dirty_file(pane, &dirty_doc);
        if dirty {
            staged()
        } else {
            action.with(Option::is_none) || staged()
        }
    };
    let stage_dirty = Rc::clone(&doc);
    view()
        .flex_row()
        .items_center()
        .px_1()
        .h(px(34.))
        .child(
            icon_button(
                Lucide::ArrowUp,
                tr("vcs.prev_hunk"),
                || false,
                move || pane.step(false),
            )
            .test_id("git-hunk-prev")
            .disabled(index == 0),
        )
        .child(
            icon_button(
                Lucide::ArrowDown,
                tr("vcs.next_hunk"),
                || false,
                move || pane.step(true),
            )
            .test_id("git-hunk-next")
            .disabled(last),
        )
        .child(
            icon_button(
                Lucide::Undo2,
                tr("vcs.rollback_lines"),
                || false,
                move || rollback(true),
            )
            .test_id("git-hunk-rollback")
            .tooltip(hint_tooltip(tr("vcs.confirm_rollback_lines")))
            .disabled(dirty_disabled),
        )
        .child(
            icon_button(
                Lucide::GitCompare,
                tr("vcs.diff_lines"),
                || false,
                move || {
                    if let Some((root, _)) = store::git::locate(&path) {
                        pane.active.set(None);
                        vcs::diff_tabs::gutter_diff(root, path.clone(), change.start as usize + 1);
                    }
                },
            )
            .test_id("git-hunk-diff"),
        )
        .child(
            icon_button(
                Lucide::Copy,
                tr("vcs.copy_original"),
                || false,
                move || {
                    drop(set_clipboard_text(old.to_string()));
                },
            )
            .test_id("git-hunk-copy")
            .disabled(change.removed == 0),
        )
        .child(dynamic(move || {
            let (icon, key) = if staged() {
                (Lucide::Minus, "vcs.unstage_hunk")
            } else {
                (Lucide::Plus, "vcs.stage_hunk")
            };
            let stage = write.clone();
            let dirty = Rc::clone(&stage_dirty);
            icon_button(icon, tr(key), || false, move || stage(false))
                .test_id("git-hunk-stage")
                .disabled(move || dirty_file(pane, &dirty) || action.with(Option::is_none))
        }))
        .child(view().flex_1())
        .child(
            text(format!(
                "{} / {}",
                index + 1,
                pane.info.with_untracked(|i| i.changes.len())
            ))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("tab_menu.close"),
                || false,
                move || pane.close(),
            )
            .test_id("git-hunk-close"),
        )
}

fn popover(pane: Pane, index: usize) -> Option<impl IntoElement> {
    let info = pane.info.get();
    let doc = pane.doc.get()?;
    let change = info.changes.get(index)?.clone();
    let line = change.start.min(doc.lines.len().saturating_sub(1) as u32);
    let anchor = move || {
        let _ = pane.viewport.get();
        let api = pane.handle.api::<EditorApi>()?;
        let start = EditorPosition::new(line, 0);
        let b = api
            .range_bounds(EditorRange::new(start, start))
            .first()?
            .page_bounds;
        Some(Bounds::new(
            Point::new(b.left() + api.scroll_offset().x, b.top()),
            b.size,
        ))
    };
    let mut body = view()
        .test_id("git-hunk-popup")
        .flex_col()
        .w(px(430.))
        .max_w(relative(1.))
        .rounded_sm()
        .border_1()
        .border_color(|| theme().border)
        .shadow_md()
        .bg(|| theme().popover)
        .child(tools(pane, index, info, doc));
    if change.removed > 0 {
        body = body.child(original(change.original, pane.split));
    }
    Some(
        nsh_core::prelude::overlay()
            .anchor_bounds(move || anchor().unwrap_or_default())
            .align(Align::Start)
            .placement(Placement::Bottom)
            .margin(px(5.))
            .offset(px(1.))
            .on_press_outside(move |_: &Point<Points>| pane.active.set(None))
            .on_cancel(move || pane.close())
            .child(body),
    )
}

pub(super) fn layer(
    split: impl Into<crate::store::GroupId>,
    handle: Handle,
    focused: Signal<bool>,
    viewport: Signal<Option<Viewport>>,
    doc: Memo<Option<Rc<Document>>>,
) -> impl IntoElement {
    let split = split.into();
    let info = computed(move || store::git::editor_info(split));
    let active = signal(None);
    let pane = Pane {
        split,
        handle,
        info,
        active,
        viewport,
        doc,
    };
    pane.keys(focused);
    effect(move || {
        doc.with(|_| ());
        info.with(|_| ());
        active.set(None);
    });
    let bars = computed(move || visible(pane));
    let band_list = computed(move || annotation_bands(pane));
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(each(
            move || band_list.get(),
            |band| {
                (
                    band.line,
                    band.index,
                    band.annotation.commit.clone(),
                    band.annotation.previous.clone(),
                )
            },
            move |band, _| {
                let data = band.get_untracked();
                let id = if split.legacy_split() {
                    "split-git"
                } else {
                    "git"
                };
                let path = pane
                    .doc
                    .with_untracked(|doc| doc.as_ref().map(|document| document.path.clone()));
                let located = path.as_ref().and_then(|path| store::git::locate(path));
                let mut row_view = view()
                    .absolute()
                    .test_id(&format!("{id}-annotate-{}", data.line + 1))
                    .left(px(WIDTH))
                    .top(move || band.get().top)
                    .h(move || band.get().height)
                    .w(px(ANNOTATE_WIDTH - 3.))
                    .flex_row()
                    .items_center()
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(move || color(annotate::band_color(band.get().fraction)))
                    .child(
                        text(move || SharedString::from(band.get().contribution.clone()))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .px_1()
                            .text_size(move || px(store::code_view_points(11.)))
                            .text_color(|| theme().foreground),
                    );
                if let Some((root, relative)) = located {
                    let display_path = relative.clone();
                    let action_path = if data.annotation.filename.is_empty() {
                        relative.clone()
                    } else {
                        data.annotation.filename.clone()
                    };
                    let root_tip = root.clone();
                    let tip_line = data.annotation.clone();
                    row_view = row_view.tooltip(annotate::tooltip(root_tip, tip_line));
                    let press_root = root.clone();
                    let press_path = action_path.clone();
                    let press_commit = data.annotation.commit.clone();
                    let press_line = data.annotation.clone();
                    row_view = row_view.on_press(move |_: &PressEvent| {
                        if !press_line.filename.is_empty() {
                            annotate::open_diff(
                                press_root.clone(),
                                press_line.filename.clone(),
                                press_line.commit.clone(),
                            );
                        } else {
                            annotate::open_diff(
                                press_root.clone(),
                                press_path.clone(),
                                press_commit.clone(),
                            );
                        }
                    });
                    let previous_root = root.clone();
                    let previous_display = display_path.clone();
                    let previous_rev_path = data
                        .annotation
                        .previous_path
                        .clone()
                        .filter(|path| !path.is_empty())
                        .unwrap_or_else(|| relative.clone());
                    let previous_line = data.annotation.clone();
                    let previous = move || {
                        crate::editor::annotate::open_previous(
                            split,
                            previous_root.clone(),
                            previous_display.clone(),
                            previous_rev_path.clone(),
                            &previous_line,
                        );
                    };
                    let items = annotate::menu_items(root, action_path, data.annotation, previous);
                    return with_context_menu(row_view, items).into_element();
                }
                row_view.into_element()
            },
        ))
        .child(each(
            move || bars.get(),
            |bar| (bar.index, bar.line),
            move |bar, _| {
                let bar_value = bar.get_untracked();
                let id = if split.legacy_split() {
                    "split-git-change"
                } else {
                    "git-change"
                };
                view()
                    .absolute()
                    .test_id(&format!("{id}-{}", bar_value.line + 1))
                    .left(move || bar.get().left)
                    .top(move || bar.get().top)
                    .h(move || bar.get().height)
                    .w(px(5.))
                    .rounded(px(2.))
                    .cursor_pointer()
                    .bg(move || match bar.get().color {
                        Kind::Added => crate::theme::success(),
                        Kind::Modified => crate::theme::link(),
                        Kind::Removed => theme().destructive,
                    })
                    .on_press(move |_: &PressEvent| pane.select(bar.get_untracked().index))
            },
        ))
        .child(dynamic(move || {
            active.get().and_then(|i| untracked(|| popover(pane, i)))
        }))
}

#[cfg(test)]
mod rollback_tests {
    use super::*;

    fn change(start: u32, added: u32, removed: u32, original: &str) -> GitLineChange {
        GitLineChange {
            start,
            added,
            removed,
            original: original.into(),
        }
    }

    fn apply(text: &str, edit: (EditorRange, String)) -> String {
        let bytes = |p: EditorPosition| -> usize {
            let mut offset = 0;
            for _ in 0..p.line {
                offset = text[offset..]
                    .find('\n')
                    .map(|i| offset + i + 1)
                    .unwrap_or(text.len());
            }
            let tail = &text[offset..];
            let mut units = 0;
            let mut end = offset;
            for ch in tail.chars() {
                if units >= p.column as usize {
                    break;
                }
                if ch == '\n' {
                    break;
                }
                units += ch.len_utf16();
                end += ch.len_utf8();
            }
            end
        };
        let (range, replacement) = edit;
        let mut out = String::new();
        out.push_str(&text[..bytes(range.start)]);
        out.push_str(&replacement);
        out.push_str(&text[bytes(range.end)..]);
        out
    }

    #[test]
    fn rollback_replaces_added_modified_and_removed_line_ranges() {
        let modified = "one\nnew\nthree\n";
        let range = rollback_edit(modified, &change(1, 1, 1, "old\n")).unwrap();
        assert_eq!(apply(modified, range), "one\nold\nthree\n");

        let added = "one\nthree\ninserted\n";
        let range = rollback_edit(added, &change(2, 1, 0, "")).unwrap();
        assert_eq!(apply(added, range), "one\nthree\n");

        let removed = "one\nthree\n";
        let range = rollback_edit(removed, &change(1, 0, 1, "two\n")).unwrap();
        assert_eq!(apply(removed, range), "one\ntwo\nthree\n");

        let last = "one\nnew";
        let range = rollback_edit(last, &change(1, 1, 1, "old")).unwrap();
        assert_eq!(apply(last, range), "one\nold");
    }

    #[test]
    fn rollback_normalizes_head_line_endings_into_the_display_buffer() {
        let text = "a\nb\n";
        let range = rollback_edit(text, &change(1, 1, 1, "old\r\n")).unwrap();
        assert_eq!(range.1, "old\n");
        assert_eq!(apply(text, range), "a\nold\n");
    }
}
