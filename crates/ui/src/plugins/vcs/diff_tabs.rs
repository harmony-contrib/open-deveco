//! Git previews are editor-group tabs. Keep the source buffer and its split
//! partner mounted in the workbench model, independent of the Commit tool.
use super::*;
use crate::editor::CodeViewTypography;
use crate::{
    controls::{hint_tooltip, icon_button, lucide_icon},
    icons::Lucide,
};
use nsh_base::{DiffLayout, DiffView, DiffViewApi, diff_view, theme};
use std::path::Path;

#[derive(Clone)]
struct Preview {
    root: PathBuf,
    operation: Operation,
    result: Option<Result<Arc<Response>, String>>,
    line: Option<u32>,
    unified: bool,
    loading: bool,
    stale: bool,
}

fn is_working_tree_diff(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Inspect { .. }
            | Operation::Compare { .. }
            | Operation::CompareWorkingTree { .. }
    )
}

impl Preview {
    fn path(&self) -> Option<&str> {
        self.operation.path().filter(|path| !path.is_empty())
    }

    fn label(&self) -> String {
        let prefix = match &self.operation {
            Operation::Inspect { staged: true, .. } => nsh_core::t!("plugin_tools.staged"),
            Operation::Inspect { staged: false, .. } => nsh_core::t!("plugin_tools.unstaged"),
            Operation::CommitDiff { id, .. } => id.chars().take(8).collect(),
            Operation::CompareCommits { from, to, .. } => format!(
                "{} ↔ {}",
                from.chars().take(8).collect::<String>(),
                to.chars().take(8).collect::<String>()
            ),
            Operation::CompareWorkingTree { .. } => nsh_core::t!("vcs.compare_with_local"),
            Operation::CompareBranches { from, to, .. } => {
                format!("{} ↔ {}", from.name, to.name)
            }
            _ => nsh_core::t!("vcs.git"),
        };
        match self.path().and_then(|p| p.rsplit('/').next()) {
            Some(name) => format!("{prefix}: {name}"),
            None => prefix,
        }
    }

    fn patch(&self) -> Option<&str> {
        match self.result.as_ref()?.as_ref().ok()?.as_ref() {
            Response::Patch { patch, .. } => Some(patch),
            Response::Diff { patch } => Some(patch),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
struct Group {
    serial: u64,
    active: bool,
    preview: Option<Preview>,
}
#[derive(Clone, Default)]
struct Tabs {
    groups: [Group; 2],
    hidden_review: Option<u64>,
}

fn tabs() -> Signal<Tabs> {
    crate::projects::local()
}

#[cfg(test)]
pub(super) fn active_patch(split: bool) -> String {
    tabs().with(|t| {
        t.groups[split as usize]
            .preview
            .as_ref()
            .filter(|p| !p.stale && !p.loading)
            .and_then(|p| p.patch())
            .unwrap_or_default()
            .to_owned()
    })
}

pub(super) fn reset() {
    close_group(false);
    close_group(true);
}

pub(crate) fn close_group(split: bool) {
    if crate::projects::try_local::<Tabs>().is_none() {
        return;
    }
    tabs().update(|t| {
        let g = &mut t.groups[split as usize];
        g.serial += 1;
        g.preview = None;
        g.active = false;
    });
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct GroupTabs {
    pub(crate) preview: bool,
    pub(crate) review: bool,
}

impl GroupTabs {
    pub(crate) fn any(self) -> bool {
        self.preview || self.review
    }
}

pub(crate) fn group_tabs(split: bool) -> GroupTabs {
    if crate::projects::try_local::<Tabs>().is_none() {
        return GroupTabs::default();
    }
    let preview = tabs().with(|t| t.groups[split as usize].preview.is_some());
    let review = !split && crate::projects::try_local::<super::Window>().is_some() && has_detail();
    GroupTabs { preview, review }
}

pub(crate) fn group_tabs_untracked(split: bool) -> GroupTabs {
    if crate::projects::try_local::<Tabs>().is_none() {
        return GroupTabs::default();
    }
    let preview = tabs().with_untracked(|t| t.groups[split as usize].preview.is_some());
    let review = !split && crate::projects::try_local::<super::Window>().is_some() && has_detail();
    GroupTabs { preview, review }
}

pub(crate) fn close_group_tabs(split: bool, close: GroupTabs) {
    if crate::projects::try_local::<Tabs>().is_none() {
        return;
    }
    if close.preview {
        close_group(split);
    }
    if close.review && !split && crate::projects::try_local::<super::Window>().is_some() {
        close_detail();
    }
}

pub(crate) fn ensure_visible(split: bool) {
    if crate::projects::try_local::<Tabs>().is_none() {
        return;
    }
    let has_preview = tabs().with_untracked(|t| t.groups[split as usize].preview.is_some());
    if has_preview {
        activate(split, true);
    } else if !split && crate::projects::try_local::<super::Window>().is_some() && has_detail() {
        tabs().update(|t| t.hidden_review = None);
    }
}

pub(crate) fn has_project_scope() -> bool {
    crate::projects::try_local::<Tabs>().is_some()
}

#[cfg(test)]
pub(crate) fn has_preview(split: bool) -> bool {
    group_tabs(split).preview
}

#[cfg(test)]
pub(crate) fn seed_preview(split: bool, path: &str) {
    tabs().update(|t| {
        t.groups[split as usize].preview = Some(Preview {
            root: PathBuf::from("repo"),
            operation: Operation::Inspect {
                path: path.into(),
                staged: false,
            },
            line: None,
            result: Some(Ok(Arc::new(Response::Patch {
                patch: format!(
                    "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,2 @@\n-old\n+new\n"
                )
                .into(),
                hunks: vec![],
            }))),
            unified: false,
            loading: false,
            stale: false,
        });
    });
    activate(split, true);
}

fn review(split: bool) -> bool {
    !split
        && has_detail()
        && tabs().with(|t| t.hidden_review)
            != Some(crate::projects::local::<Window>().with(|w| w.serial))
}

pub(crate) fn has_tabs(split: bool) -> bool {
    (!split && has_detail()) || tabs().with(|t| t.groups[split as usize].preview.is_some())
}

pub(crate) fn visible(split: bool) -> bool {
    if crate::editor::compare::visible(split) {
        return false;
    }
    review(split)
        || tabs().with(|t| {
            let g = &t.groups[split as usize];
            g.preview.is_some()
                && (g.active
                    || (store::pane_file_index(split).is_none()
                        && !crate::windows::resources::string_tabs::active(split)))
        })
}

fn activate(split: bool, active: bool) {
    if active {
        crate::windows::resources::string_tabs::source(split);
        crate::editor::compare::source(split);
    }
    let serial = (!split && crate::projects::try_local::<super::Window>().is_some())
        .then(|| crate::projects::local::<Window>().with_untracked(|w| w.serial));
    tabs().update(|t| {
        if !split {
            t.hidden_review = serial;
        }
        let g = &mut t.groups[split as usize];
        g.active = active;
    });
}

pub(crate) fn source(split: bool) {
    if crate::projects::try_local::<Tabs>().is_some() {
        activate(split, false);
    }
}

pub(crate) fn focused() -> bool {
    visible(store::split_focused())
}

pub(crate) fn close_active(split: bool) -> bool {
    if review(split) {
        close_detail();
    } else if visible(split) {
        close_group(split);
    } else {
        return false;
    }
    true
}

pub(super) fn preview_change(change: &VcsChange) {
    change_detail(change, false);
}
pub(super) fn edit_change(change: &VcsChange) {
    change_detail(change, true);
}
fn change_detail(change: &VcsChange, jump: bool) {
    if let Some(root) = store::git::selected() {
        if jump && change.status == ChangeKind::Conflicted {
            jump_source(store::split_focused(), &root, &change.path, 1);
            return;
        }
        open(
            root,
            Operation::Inspect {
                path: change.path.clone(),
                staged: change.staged,
            },
            jump,
            None,
        );
    }
}

pub(super) fn history_detail(root: PathBuf, operation: Operation, jump: bool) {
    open(root, operation, jump, None);
}

pub(crate) fn gutter_diff(root: PathBuf, path: PathBuf, line: usize) {
    let path = root.join(path);
    let Some((owner, path)) = store::git::locate(&path) else {
        return;
    };
    if owner == root {
        open(
            root,
            Operation::Compare { path, id: None },
            false,
            Some(line as u32),
        );
    }
}

// Hunk headers include context. F4 should land on the first changed
// line, or the line immediately after a deletion.
fn first_change(patch: &str) -> Option<u32> {
    let mut lines = patch.lines();
    let header = lines.find(|line| line.starts_with("@@ -"))?;
    let (_, range) = header.split_once(" +")?;
    let start: u32 = range.split([',', ' ']).next()?.parse().ok()?;
    let context = lines.take_while(|line| line.starts_with(' ')).count();
    Some(start.saturating_add(context as u32).max(1))
}

fn jump_source(split: bool, root: &Path, path: &str, line: u32) {
    if !owned_file(root, path) {
        return;
    }
    let file = root.join(path);
    if !file.is_file() {
        return;
    }
    store::focus_group(split);
    activate(split, false);
    store::open_diagnostic_location(file, line, 1);
}

fn read_preview(slot: usize, serial: u64, root: PathBuf, operation: Operation, jump: bool) {
    let split = slot != 0;
    let state = tabs();
    graph::read(root, operation, move |result| {
        let mut target = None;
        state.update(|t| {
            let g = &mut t.groups[slot];
            if g.serial != serial {
                return;
            }
            let Some(p) = &mut g.preview else { return };
            p.loading = false;
            p.stale = false;
            p.result = Some(result.map(Arc::new));
            if jump
                && g.active
                && let Some(path) = p.path()
            {
                target = Some((
                    p.root.clone(),
                    path.to_owned(),
                    p.patch().and_then(first_change).unwrap_or(1),
                ));
            }
        });
        if let Some((root, path, line)) = target
            && store::split_focused() == split
            && !review(split)
        {
            jump_source(split, &root, &path, line);
        }
    });
}

fn refresh_slot(slot: usize) {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    let state = tabs();
    let target = state.with_untracked(|t| {
        let g = &t.groups[slot];
        let p = g.preview.as_ref()?;
        is_working_tree_diff(&p.operation)
            .then(|| (g.serial + 1, p.root.clone(), p.operation.clone()))
    });
    let Some((serial, root, operation)) = target else {
        return;
    };
    let repos = store::git::roots().repos;
    if !repos.contains(&root) {
        state.update(|t| {
            let g = &mut t.groups[slot];
            if !repos.is_empty() {
                g.serial += 1;
                g.preview = None;
                g.active = false;
            } else if let Some(p) = &mut g.preview
                && is_working_tree_diff(&p.operation)
            {
                g.serial = serial;
                p.line = None;
                p.loading = false;
                p.stale = true;
            }
        });
        return;
    }
    state.update(|t| {
        let g = &mut t.groups[slot];
        if let Some(p) = &mut g.preview
            && is_working_tree_diff(&p.operation)
            && p.root == root
            && p.operation == operation
        {
            g.serial = serial;
            p.line = None;
            p.loading = true;
            p.stale = false;
            p.result = None;
        }
    });
    read_preview(slot, serial, root, operation, false);
}

pub(crate) fn refresh_for_status(root: &Path, _changes: &[VcsChange]) {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    for slot in 0..2 {
        let matches = tabs().with_untracked(|t| {
            t.groups[slot]
                .preview
                .as_ref()
                .is_some_and(|p| p.root == root && is_working_tree_diff(&p.operation))
        });
        if matches {
            refresh_slot(slot);
        }
    }
}

pub(crate) fn refresh_path(root: &Path, relative: &str) {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    for slot in 0..2 {
        let matches = tabs().with_untracked(|t| {
            t.groups[slot].preview.as_ref().is_some_and(|p| {
                p.root == root
                    && is_working_tree_diff(&p.operation)
                    && p.path().is_none_or(|path| path == relative)
            })
        });
        if matches {
            refresh_slot(slot);
        }
    }
}

pub(crate) fn mark_stale(root: &Path) {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    tabs().update(|t| {
        for g in &mut t.groups {
            if let Some(p) = &mut g.preview
                && p.root == root
                && is_working_tree_diff(&p.operation)
            {
                g.serial += 1;
                p.line = None;
                p.loading = false;
                p.stale = true;
            }
        }
    });
}

pub(crate) fn repository_changed(next: Option<&Path>) {
    if nsh_core::prelude::try_global::<()>().is_none() {
        return;
    }
    tabs().update(|t| {
        for g in &mut t.groups {
            if let Some(p) = &g.preview
                && is_working_tree_diff(&p.operation)
                && next != Some(p.root.as_path())
            {
                g.serial += 1;
                g.preview = None;
                g.active = false;
            }
        }
    });
}

fn open(root: PathBuf, operation: Operation, jump: bool, line: Option<u32>) {
    if !matches!(
        operation,
        Operation::Inspect { .. }
            | Operation::CommitDiff { .. }
            | Operation::CompareCommits { .. }
            | Operation::Compare { .. }
            | Operation::CompareWorkingTree { .. }
            | Operation::CompareBranches { .. }
    ) || operation.path().is_some_and(|p| !owned_file(&root, p))
    {
        return;
    }
    let split = store::split_focused();
    let slot = split as usize;
    let state = tabs();
    let serial = state.with_untracked(|t| t.groups[slot].serial + 1);
    state.update(|t| {
        let g = &mut t.groups[slot];
        g.serial = serial;
        g.preview = Some(Preview {
            root: root.clone(),
            operation: operation.clone(),
            result: None,
            line,
            unified: g.preview.as_ref().is_some_and(|p| p.unified),
            loading: true,
            stale: false,
        });
    });
    activate(split, true);
    read_preview(slot, serial, root, operation, jump);
}

fn tab(split: bool, is_review: bool, title: String, path: String) -> impl IntoElement {
    let active = computed(move || visible(split) && review(split) == is_review);
    let anchor = element_ref();
    effect(move || {
        if active.get() {
            anchor.reveal(Default::default());
        }
    });
    let close = move || {
        if is_review {
            close_detail()
        } else {
            close_group(split)
        }
    };
    let item = view()
        .element_ref(&anchor)
        .h(move || px(crate::theme::display::editor_tab_height()))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .pr_1()
        .bg(move || {
            if active.get() {
                theme().background
            } else {
                theme().sidebar
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active.get() {
                    theme().background
                } else {
                    theme().sidebar_accent
                }
            })
        })
        .border_b(px(2.))
        .border_color(move || {
            if active.get() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .on_mouse_up(move |e: &nsh_core::MouseEvent| {
            if e.button == Some(nsh_core::MouseButton::Middle) {
                close()
            }
        })
        .child({
            let tip = SharedString::from(format!("{title} · {path}"));
            view()
                .role(AccessibilityRole::Tab)
                .accessible(true)
                .label(title.clone())
                .cursor_pointer()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .accessibility_state(move || AccessibilityState {
                    selected: active.get(),
                    ..Default::default()
                })
                .focusable(true)
                .test_id(if is_review {
                    "git-review-tab"
                } else if split {
                    "split-git-diff-tab"
                } else {
                    "git-diff-tab"
                })
                .when(!path.is_empty(), |v| v.tooltip(hint_tooltip(tip)))
                .h_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .px_2()
                .on_press(move |_: &PressEvent| {
                    store::focus_group(split);
                    if is_review {
                        tabs().update(|t| t.hidden_review = None)
                    } else {
                        activate(split, true)
                    }
                })
                .child(crate::controls::reactive_lucide_icon(
                    Lucide::GitCompare,
                    crate::theme::display::editor_tab_icon_size,
                    || color(theme().ring),
                ))
                .child(
                    text(SharedString::from(title))
                        .max_w(px(228.))
                        .truncate()
                        .text_size(move || {
                            px(crate::theme::display::editor_tab_overlay_label_size())
                        })
                        .text_color(|| theme().foreground),
                )
        })
        .child(icon_button(
            Lucide::X,
            tr("tab_menu.close"),
            || false,
            close,
        ));
    crate::controls::with_context_menu(
        item,
        crate::editor::tab_menu::diff_tab_context_menu_items(split, is_review),
    )
}

pub(crate) fn strip(split: bool) -> impl IntoElement {
    let title = computed(move || {
        tabs().with(|t| {
            t.groups[split as usize]
                .preview
                .as_ref()
                .map(|p| (p.label(), p.path().unwrap_or_default().to_owned()))
        })
    });
    view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .child(dynamic(move || {
            title
                .get()
                .map(|(label, path)| tab(split, false, label, path))
        }))
        .child(when(
            move || !split && has_detail(),
            || {
                dynamic(|| {
                    let path = crate::projects::local::<Window>().with(|w| {
                        w.operation
                            .as_ref()
                            .and_then(Operation::path)
                            .unwrap_or_default()
                            .to_owned()
                    });
                    let label = match path.rsplit('/').next().filter(|s| !s.is_empty()) {
                        Some(name) => format!("Git: {name}"),
                        None => nsh_core::t!("vcs.git"),
                    };
                    tab(false, true, label, path)
                })
            },
        ))
}

pub(crate) fn content(split: bool) -> impl IntoElement {
    view().flex_1().w_full().min_w(px(0.)).min_h(px(0.)).child(
        when(move || review(split), detail).otherwise(move || {
            dynamic(move || {
                tabs()
                    .with(|t| t.groups[split as usize].preview.clone())
                    .map(move |p| render(split, p))
            })
        }),
    )
}

fn hunk_line(api: &DiffViewApi, h: &nsh_base::DiffHunk) -> Option<u32> {
    api.line_info(nsh_base::DiffSide::New, h.new_start)
        .map(|l| l.number as u32)
        .or_else(|| {
            api.line_info(nsh_base::DiffSide::Old, h.old_start)
                .map(|l| l.number as u32)
        })
}

fn inspect_sides(root: &Path, path: &str) -> (bool, bool) {
    crate::projects::local::<Window>().with(|w| {
        if w.root.as_deref() != Some(root) {
            return (false, false);
        }
        let staged = w
            .changes
            .iter()
            .any(|c| c.path == path && c.staged && c.status != ChangeKind::Conflicted);
        let unstaged = w
            .changes
            .iter()
            .any(|c| c.path == path && !c.staged && c.status != ChangeKind::Conflicted);
        (staged, unstaged)
    })
}

fn side_button(
    label: impl Fn() -> SharedString + Copy + 'static,
    hint: impl Fn() -> SharedString + Copy + 'static,
    active: bool,
    id: &'static str,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    crate::controls::button()
        .test_id(id)
        .accessibility_label(label)
        .selected(move || active)
        .tooltip(hint_tooltip(hint))
        .on_press(on_press)
        .h(px(24.))
        .px_2()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .border_1()
        .border_color(move || {
            if active {
                theme().ring
            } else {
                crate::theme::role("button-border")
            }
        })
        .bg(move || {
            if active {
                theme().sidebar_primary
            } else {
                theme().secondary
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if active {
                    theme().sidebar_primary
                } else {
                    theme().accent
                }
            })
        })
        .child(
            text(label)
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(move || {
                    if active {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
        .into_element()
}

fn side_badge(
    label: impl Fn() -> SharedString + Copy + 'static,
    hint: impl Fn() -> SharedString + Copy + 'static,
    staged: bool,
    id: &'static str,
) -> AnyElement {
    view()
        .test_id(id)
        .tooltip(hint_tooltip(hint))
        .h(px(22.))
        .px_1p5()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .bg(|| theme().card)
        .border_1()
        .border_color(move || {
            if staged {
                theme().ring.opacity(0.6)
            } else {
                theme().border
            }
        })
        .child(
            text(label)
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if staged {
                        theme().ring
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
        .into_element()
}

fn render(split: bool, p: Preview) -> AnyElement {
    use super::super::manager::note;
    if !p.stale && (p.loading || p.result.is_none()) {
        return view().p_3().child(note(tr("vcs.busy"))).into_element();
    }
    if !p.stale
        && let Some(Err(message)) = &p.result
    {
        return view()
            .p_3()
            .child(
                text(SharedString::from(message.clone()))
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive),
            )
            .into_element();
    }
    let patch = if p.stale {
        p.patch().unwrap_or("")
    } else if let Some(patch) = p.patch() {
        patch
    } else {
        return view().p_3().child(note(tr("vcs.no_diff"))).into_element();
    };
    let empty = patch.is_empty();
    let first = (!p.stale && !empty && patch.len() <= super::panel::RICH_PATCH)
        .then(|| first_change(patch))
        .flatten();
    let initial = p.line.or(first).unwrap_or(1);
    let dv = component_ref::<DiffView>();
    let body = if p.stale {
        view()
            .test_id("git.diff.stale")
            .p_3()
            .flex_col()
            .items_start()
            .gap_2()
            .child(
                text(tr("vcs.diff_stale"))
                    .text_size(px(12.5))
                    .text_color(crate::theme::warning),
            )
            .child(
                crate::controls::secondary_button(tr("vcs.refresh_diff"), move || {
                    refresh_slot(split as usize);
                    store::git::refresh();
                })
                .test_id("git.diff.refresh"),
            )
            .into_element()
    } else if empty {
        view()
            .test_id("git.diff.empty")
            .p_3()
            .child(note(tr("vcs.no_diff")))
            .into_element()
    } else if first.is_none() {
        super::panel::diff(patch)
    } else {
        let value = SharedString::from(patch.to_owned());
        let target = p.line;
        diff_view()
            .classes(crate::theme::diff_classes())
            .component_ref(&dv)
            .soft_wrap(true)
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .layout(if p.unified {
                DiffLayout::Unified
            } else {
                DiffLayout::Split
            })
            .fixed_code_typography(13., 20.)
            .patch(move || Some(value.clone()))
            .on_stats_change(move |_: &nsh_base::DiffStats| {
                if let Some(line) = target {
                    let owner = Owner::current();
                    nsh_core::element::after_render(move || {
                        if owner.is_live()
                            && let Some(api) = dv.api::<DiffViewApi>()
                            && let Some(h) = api
                                .hunks()
                                .into_iter()
                                .min_by_key(|h| hunk_line(&api, h).unwrap_or(1).abs_diff(line))
                        {
                            api.go_to_hunk(h.index);
                        }
                    });
                }
            })
            .into_element()
    };
    let mut toolbar = view()
        .w_full()
        .h(px(36.))
        .items_center()
        .flex_row()
        .gap_1()
        .px_2()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            icon_button(
                Lucide::ChevronUp,
                tr("vcs.prev_hunk"),
                || false,
                move || {
                    if let Some(api) = dv.api::<DiffViewApi>() {
                        api.previous_hunk();
                    }
                },
            )
            .test_id("git.diff.prev")
            .disabled(first.is_none()),
        )
        .child(
            icon_button(
                Lucide::ChevronDown,
                tr("vcs.next_hunk"),
                || false,
                move || {
                    if let Some(api) = dv.api::<DiffViewApi>() {
                        api.next_hunk();
                    }
                },
            )
            .test_id("git.diff.next")
            .disabled(first.is_none()),
        )
        .child(
            icon_button(
                if p.unified {
                    Lucide::Columns2
                } else {
                    Lucide::Rows2
                },
                tr(if p.unified {
                    "vcs.split"
                } else {
                    "vcs.unified"
                }),
                || false,
                move || {
                    tabs().update(|t| {
                        if let Some(p) = &mut t.groups[split as usize].preview {
                            p.unified = !p.unified;
                        }
                    });
                },
            )
            .test_id("git.diff.layout")
            .disabled(first.is_none()),
        )
        .child(
            text(SharedString::from(
                p.path().map(str::to_owned).unwrap_or_else(|| p.label()),
            ))
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.5))
            .text_color(|| theme().foreground),
        );
    if let Operation::Inspect { path, staged } = &p.operation {
        let (has_staged, has_unstaged) = inspect_sides(&p.root, path);
        if has_staged && has_unstaged {
            let staged_root = p.root.clone();
            let staged_path = path.clone();
            let unstaged_root = p.root.clone();
            let unstaged_path = path.clone();
            let active_staged = *staged;
            toolbar = toolbar
                .child(
                    view()
                        .test_id("git.diff.mixed")
                        .tooltip(hint_tooltip(tr("change_lists.mixed_hint")))
                        .h(px(22.))
                        .px_1p5()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(4.))
                        .bg(|| theme().card)
                        .border_1()
                        .border_color(|| crate::theme::warning().opacity(0.6))
                        .child(lucide_icon(Lucide::TriangleExclamationPoint, 12., || {
                            color(crate::theme::warning())
                        }))
                        .child(
                            text(tr("change_lists.mixed"))
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(side_button(
                    tr("plugin_tools.staged"),
                    tr("vcs.inspect_staged_hint"),
                    active_staged,
                    "git.diff.staged",
                    move || {
                        if !active_staged {
                            store::focus_group(split);
                            open(
                                staged_root.clone(),
                                Operation::Inspect {
                                    path: staged_path.clone(),
                                    staged: true,
                                },
                                false,
                                None,
                            );
                        }
                    },
                ))
                .child(side_button(
                    tr("plugin_tools.unstaged"),
                    tr("vcs.inspect_unstaged_hint"),
                    !active_staged,
                    "git.diff.unstaged",
                    move || {
                        if active_staged {
                            store::focus_group(split);
                            open(
                                unstaged_root.clone(),
                                Operation::Inspect {
                                    path: unstaged_path.clone(),
                                    staged: false,
                                },
                                false,
                                None,
                            );
                        }
                    },
                ));
        } else {
            toolbar = toolbar.child(side_badge(
                tr(if *staged {
                    "plugin_tools.staged"
                } else {
                    "plugin_tools.unstaged"
                }),
                tr(if *staged {
                    "vcs.inspect_staged_hint"
                } else {
                    "vcs.inspect_unstaged_hint"
                }),
                *staged,
                if *staged {
                    "git.diff.staged"
                } else {
                    "git.diff.unstaged"
                },
            ));
        }
    }
    let anchor = element_ref();
    if let Some(path) = p.path().map(str::to_owned) {
        let root = p.root.clone();
        let disabled = p.stale || empty || !owned_file(&root, &path) || !root.join(&path).is_file();
        let jump = stored(move || {
            let line = dv
                .api::<DiffViewApi>()
                .and_then(|api| {
                    let index = api.current_hunk()?;
                    let h = api.hunks().into_iter().find(|h| h.index == index)?;
                    hunk_line(&api, &h)
                })
                .unwrap_or(initial);
            jump_source(split, &root, &path, line)
        });
        let focus = signal(false);
        anchor.on_focus_in(move || {
            store::focus_group(split);
            focus.set(true)
        });
        anchor.on_focus_out(move || focus.set(false));
        effect(move || {
            if !disabled && focus.get() {
                on_key_with(
                    "f4",
                    KeyOptions {
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| jump.with(|f| f()),
                );
            }
        });
        toolbar = toolbar.child(
            icon_button(
                Lucide::FileCode,
                tr("vcs.jump_source"),
                || false,
                move || jump.with(|f| f()),
            )
            .test_id("git.diff.source")
            .disabled(disabled),
        );
    }
    if !p.stale
        && !empty
        && matches!(p.operation, Operation::Inspect { .. })
        && matches!(
            &p.result,
            Some(Ok(r)) if matches!(r.as_ref(), Response::Patch { hunks, .. } if !hunks.is_empty())
        )
    {
        toolbar = toolbar.child(secondary_button(tr("vcs.review_hunks"), move || {
            if store::git::select(p.root.clone()) {
                begin(Provider::git(), p.operation.clone());
            }
        }));
    }
    view()
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .min_w(px(0.))
        .focusable(true)
        .element_ref(&anchor)
        .child(toolbar)
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(body),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    const PATCH: &str = "diff --git a/active.ets b/active.ets\n--- a/active.ets\n+++ b/active.ets\n@@ -2,3 +2,3 @@\n same\n-before\n+after\n next\n";

    #[test]
    fn jump_skips_leading_context_and_handles_deletions() {
        assert_eq!(first_change(PATCH), Some(3));
        assert_eq!(first_change("@@ -1 +0,0 @@\n-gone\n"), Some(1));
        assert_eq!(first_change("@@ -1,0 +2 @@\n+insert\n"), Some(2));
        assert_eq!(first_change("Binary files differ"), None);
    }

    #[component]
    fn BinaryDiff() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        render(
            false,
            Preview {
                root: "/work/old".into(),
                operation: Operation::Inspect {
                    path: "deleted.png".into(),
                    staged: false,
                },
                line: None,
                result: Some(Ok(Arc::new(Response::Diff {
                    patch: "Binary files differ".into(),
                }))),
                unified: false,
                loading: false,
                stale: false,
            },
        )
    }

    #[test]
    fn binary_diff_disables_hunk_and_layout_actions_and_missing_source() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            BinaryDiff,
        >()))
        .unwrap();
        app.wait_for("Binary files differ")?;
        for id in [
            "id:git.diff.prev",
            "id:git.diff.next",
            "id:git.diff.layout",
            "id:git.diff.source",
        ] {
            assert!(!app.screen().enabled(id)?, "{id}");
        }
        Ok(())
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("original");
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(nsh_base::button().child(text("Review patch")).on_press(|| {
                let split = store::split_focused();
                tabs().update(|t| {
                    t.groups[split as usize].preview = Some(Preview {
                        root: "/root".into(),
                        operation: Operation::Inspect {
                            path: "active.ets".into(),
                            staged: false,
                        },
                        line: None,
                        result: Some(Ok(Arc::new(Response::Patch {
                            patch: PATCH.into(),
                            hunks: vec![],
                        }))),
                        unified: false,
                        loading: false,
                        stale: false,
                    });
                });
                activate(split, true);
            }))
            .child(text(|| format!("Shared: {}", store::pane_content(false))))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn diff_is_scoped_to_one_split_and_closes_without_closing_source() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1280.), px(720.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.press_key("x")?;
        app.wait_for("Shared: xoriginal")?;
        app.press("Review patch")?;
        app.wait_for("id:split-git-diff-tab")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for_gone("id:split-editor", std::time::Duration::from_secs(1))?;
        app.press("Unified")?;
        app.wait_for("Side by side")?;
        app.press("id:split-editor-tab-0")?;
        app.wait_for("id:split-editor")?;
        app.press_key("y")?;
        app.wait_for("Shared: xyoriginal")?;
        app.press("id:split-git-diff-tab")?;
        app.wait_for("Side by side")?;
        // Go to Line must leave Close Tab available on a focused diff.
        app.press_key("mod+g")?;
        app.press_key("mod+w")?;
        app.wait_for_gone("id:split-git-diff-tab", std::time::Duration::from_secs(1))?;
        app.wait_for("id:split-editor")?;
        app.wait_for("Shared: xyoriginal")
    }

    #[test]
    fn mixed_mm_and_am_inspect_switches_between_staged_and_unstaged_without_writes()
    -> Result<(), String> {
        use crate::services::set_app_services;
        use open_deveco_core::{
            AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo,
            ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
        };
        use std::sync::Mutex;

        struct MixedInspectProject {
            recorded: Mutex<Vec<Operation>>,
        }

        impl ProjectService for MixedInspectProject {
            fn name(&self) -> &'static str {
                "mixed-inspect-test"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "open-deveco".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
                    modules: Vec::new(),
                    products: Vec::new(),
                    build_modes: Vec::new(),
                })
            }
            fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
                Ok(Vec::new())
            }
            fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
                Ok(())
            }
            fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                Ok(Vec::new())
            }
            fn read_project_file(&self, _: &Path) -> CoreResult<String> {
                Ok(String::new())
            }
            fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
                Ok(())
            }
            fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
                Ok(Vec::new())
            }
            fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
                Ok(Vec::new())
            }
            fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(ToolchainSettings::default())
            }
            fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
                Ok(())
            }
            fn load_ui_locale(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
                Ok(())
            }
            fn load_log_level(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
                Ok(())
            }
            fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(ToolchainSettings::default())
            }
            fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn take_workspace_changed(&self) -> bool {
                false
            }
            fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
                Ok(folders.to_vec())
            }
            fn git_change_lists(
                &self,
                _: &Path,
                _: &open_deveco_core::change_lists::Request,
            ) -> CoreResult<open_deveco_core::change_lists::Snapshot> {
                Ok(Default::default())
            }
            fn git_vcs(&self, _: &Path, request: &Request) -> CoreResult<Response> {
                assert!(!request.operation.writes());
                self.recorded
                    .lock()
                    .unwrap()
                    .push(request.operation.clone());
                match &request.operation {
                    Operation::Inspect { path, staged } => {
                        let patch = match (path.as_str(), *staged) {
                            ("mm.ets", true) => {
                                "diff --git a/mm.ets b/mm.ets\n--- a/mm.ets\n+++ b/mm.ets\n@@ -1 +1 @@\n-head\n+staged_mm\n"
                            }
                            ("mm.ets", false) => {
                                "diff --git a/mm.ets b/mm.ets\n--- a/mm.ets\n+++ b/mm.ets\n@@ -1 +1 @@\n-staged_mm\n+unstaged_mm\n"
                            }
                            ("am.ets", true) => {
                                "diff --git a/am.ets b/am.ets\nnew file mode 100644\n--- /dev/null\n+++ b/am.ets\n@@ -0,0 +1 @@\n+staged_am\n"
                            }
                            ("am.ets", false) => {
                                "diff --git a/am.ets b/am.ets\n--- a/am.ets\n+++ b/am.ets\n@@ -1 +1,2 @@\n staged_am\n+unstaged_am\n"
                            }
                            _ => "",
                        };
                        Ok(Response::Patch {
                            patch: patch.into(),
                            hunks: vec![],
                        })
                    }
                    _ => Err(CoreError::NotImplemented("unexpected test operation")),
                }
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        let original = crate::services::app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MixedInspectProject {
            recorded: Mutex::new(Vec::new()),
        });
        set_app_services(AppServices {
            project: project.clone(),
            ..original
        });

        #[component]
        fn MixedHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                let root = PathBuf::from("/work/mixed-diff");
                crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                    selected: root.clone(),
                    repos: vec![root.clone()],
                    ready: true,
                    ..Default::default()
                });
                let changes = vec![
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "mm.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Added,
                        staged: true,
                        previous: None,
                        message: String::new(),
                    },
                    VcsChange {
                        path: "am.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    },
                ];
                crate::projects::local::<Window>().set(Window {
                    root: Some(root),
                    provider: Some(Provider::git()),
                    generation: catalog().generation,
                    operation: Some(Operation::Status),
                    changes: Arc::new(changes),
                    ..Default::default()
                });
            });
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(secondary_button("Inspect MM", || {
                            preview_change(&VcsChange {
                                path: "mm.ets".into(),
                                status: ChangeKind::Modified,
                                staged: true,
                                previous: None,
                                message: String::new(),
                            });
                        }))
                        .child(secondary_button("Inspect AM", || {
                            preview_change(&VcsChange {
                                path: "am.ets".into(),
                                status: ChangeKind::Added,
                                staged: true,
                                previous: None,
                                message: String::new(),
                            });
                        })),
                )
                .child(text(|| {
                    let patch = tabs().with(|t| {
                        t.groups[0]
                            .preview
                            .as_ref()
                            .and_then(|p| p.patch())
                            .unwrap_or_default()
                            .to_owned()
                    });
                    SharedString::from(format!("Loaded patch: {patch}"))
                }))
                .child(strip(false))
                .child(view().flex_1().min_h(px(0.)).child(content(false)))
        }

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MixedHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Inspect MM")?;
        app.press("Inspect MM")?;
        app.wait_for("Staged: mm.ets")?;
        app.wait_for("id:git.diff.mixed")?;
        app.wait_for("staged_mm")?;
        assert!(app.screen().selected("id:git.diff.staged")?);
        assert!(!app.screen().selected("id:git.diff.unstaged")?);
        app.press("id:git.diff.unstaged")?;
        app.wait_for("Unstaged: mm.ets")?;
        app.wait_for("unstaged_mm")?;
        assert!(!app.screen().selected("id:git.diff.staged")?);
        assert!(app.screen().selected("id:git.diff.unstaged")?);

        app.press("Inspect AM")?;
        app.wait_for("Staged: am.ets")?;
        app.wait_for("staged_am")?;
        app.press("id:git.diff.unstaged")?;
        app.wait_for("Unstaged: am.ets")?;
        app.wait_for("unstaged_am")?;

        let ops = project.recorded.lock().unwrap().clone();
        assert_eq!(
            ops,
            vec![
                Operation::Inspect {
                    path: "mm.ets".into(),
                    staged: true
                },
                Operation::Inspect {
                    path: "mm.ets".into(),
                    staged: false
                },
                Operation::Inspect {
                    path: "am.ets".into(),
                    staged: true
                },
                Operation::Inspect {
                    path: "am.ets".into(),
                    staged: false
                },
            ]
        );
        Ok(())
    }

    struct TempWorkdir(PathBuf);

    impl TempWorkdir {
        fn new(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "open-deveco-diff-tabs-{prefix}-{}-{id}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp workdir");
            Self(dir)
        }
    }

    impl Drop for TempWorkdir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct RestoreDiffServices(open_deveco_core::AppServices);

    impl Drop for RestoreDiffServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct AsyncSlowGate {
        entered_tx: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
        finished_tx: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release: (std::sync::Mutex<bool>, std::sync::Condvar),
    }

    #[derive(Default)]
    struct DiffMockState {
        patches: std::collections::HashMap<(PathBuf, String, bool), String>,
        compare_patch: String,
        compare_wt_patch: String,
        commit_patch: String,
        status_by_repo: std::collections::HashMap<PathBuf, Result<Vec<VcsChange>, String>>,
        inspect_error_path: Option<String>,
        workspace_changes: Option<Vec<PathBuf>>,
        git_changed: bool,
        recorded: Vec<(PathBuf, Operation)>,
        slow_gate: Option<Arc<AsyncSlowGate>>,
    }

    struct DiffRefreshProject {
        state: Arc<std::sync::Mutex<DiffMockState>>,
    }

    impl open_deveco_core::ProjectService for DiffRefreshProject {
        fn name(&self) -> &'static str {
            "diff-refresh-test"
        }

        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "open-deveco".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }

        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }

        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn list_project_files(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            if root.join("active.ets").is_file() {
                Ok(vec![open_deveco_core::ProjectTreeItem {
                    relative_path: "active.ets".into(),
                    name: "active.ets".into(),
                    parent_relative_path: None,
                    depth: 0,
                    is_dir: false,
                    language: Some(open_deveco_core::LanguageId::ArkTs),
                    directory_role: None,
                    module_kind: None,
                    modified_ms: None,
                }])
            } else {
                Ok(Vec::new())
            }
        }

        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            Ok(std::fs::read_to_string(path).unwrap_or_default())
        }

        fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }

        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }

        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }

        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }

        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn take_workspace_changed(&self) -> bool {
            false
        }

        fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
            self.state.lock().unwrap().workspace_changes.take()
        }

        fn take_git_changed(&self) -> bool {
            std::mem::take(&mut self.state.lock().unwrap().git_changed)
        }

        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn git_roots(&self, folders: &[PathBuf]) -> open_deveco_core::CoreResult<Vec<PathBuf>> {
            Ok(folders.to_vec())
        }

        fn git_change_lists(
            &self,
            _: &Path,
            _: &open_deveco_core::change_lists::Request,
        ) -> open_deveco_core::CoreResult<open_deveco_core::change_lists::Snapshot> {
            Ok(Default::default())
        }

        fn git_vcs(
            &self,
            root: &Path,
            request: &Request,
        ) -> open_deveco_core::CoreResult<Response> {
            let slow_gate = {
                let mut st = self.state.lock().unwrap();
                st.recorded
                    .push((root.to_path_buf(), request.operation.clone()));
                if matches!(
                    &request.operation,
                    Operation::Inspect { path, .. } if path == "slow.ets"
                ) {
                    st.slow_gate.clone()
                } else {
                    None
                }
            };
            if let Some(gate) = slow_gate {
                if let Some(tx) = gate.entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let (lock, cvar) = &gate.release;
                let guard = lock.lock().unwrap();
                let _ =
                    cvar.wait_timeout_while(guard, std::time::Duration::from_secs(2), |released| {
                        !*released
                    });
                let st = self.state.lock().unwrap();
                let patch: Arc<str> = st
                    .patches
                    .get(&(root.to_path_buf(), "slow.ets".into(), false))
                    .map_or_else(|| Arc::from(""), |s| Arc::from(s.as_str()));
                if let Some(tx) = gate.finished_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                return Ok(Response::Patch {
                    patch,
                    hunks: vec![],
                });
            }
            let st = self.state.lock().unwrap();
            match &request.operation {
                Operation::Status => match st.status_by_repo.get(root) {
                    Some(Err(err)) => Err(open_deveco_core::CoreError::ProcessFailed(err.clone())),
                    Some(Ok(changes)) => Ok(Response::Status {
                        branch: "main".into(),
                        changes: changes.clone(),
                    }),
                    None => Ok(Response::Status {
                        branch: "main".into(),
                        changes: vec![],
                    }),
                },
                Operation::References => Ok(Response::References { items: vec![] }),
                Operation::Query(vcs::Query::Progress) => {
                    Ok(Response::Snapshot(vcs::Snapshot::Progress(None)))
                }
                Operation::Inspect { path, staged } => {
                    if st.inspect_error_path.as_deref() == Some(path.as_str()) {
                        return Err(open_deveco_core::CoreError::ProcessFailed(
                            "inspect backend error".into(),
                        ));
                    }
                    let patch: Arc<str> = st
                        .patches
                        .get(&(root.to_path_buf(), path.clone(), *staged))
                        .map_or_else(|| Arc::from(""), |s| Arc::from(s.as_str()));
                    Ok(Response::Patch {
                        patch,
                        hunks: vec![],
                    })
                }
                Operation::Compare { .. } => Ok(Response::Patch {
                    patch: Arc::from(st.compare_patch.as_str()),
                    hunks: vec![],
                }),
                Operation::CompareWorkingTree { .. } => Ok(Response::Patch {
                    patch: Arc::from(st.compare_wt_patch.as_str()),
                    hunks: vec![],
                }),
                Operation::CommitDiff { .. } | Operation::CompareCommits { .. } => {
                    Ok(Response::Patch {
                        patch: Arc::from(st.commit_patch.as_str()),
                        hunks: vec![],
                    })
                }
                Operation::StageGroup { .. } => {
                    if request.confirmation.is_some() {
                        Ok(Response::Applied {
                            summary: String::new(),
                        })
                    } else {
                        Ok(Response::Preview(vcs::Preview {
                            provider: request.provider.clone(),
                            generation: request.generation,
                            operation: request.operation.clone(),
                            detail: "Stage".into(),
                            patch: None,
                            revision: "head".into(),
                            target_revision: None,
                        }))
                    }
                }
                _ => Err(open_deveco_core::CoreError::NotImplemented(
                    "unexpected test git operation",
                )),
            }
        }
    }

    fn make_patch(file: &str, old: &str, new: &str) -> String {
        format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -1,4 +1,4 @@\n head\n line2\n line3\n-{old}\n+{new}\n"
        )
    }

    #[derive(Clone)]
    struct HarnessContext {
        root: PathBuf,
        other_root: PathBuf,
        state: Arc<std::sync::Mutex<DiffMockState>>,
    }

    static HARNESS_CTX: std::sync::Mutex<Option<HarnessContext>> = std::sync::Mutex::new(None);

    fn screen_has(app: &Headless, needle: &str) -> bool {
        app.screen()
            .texts()
            .iter()
            .any(|item| item.contains(needle))
    }

    #[test]
    fn working_tree_diffs_refresh_on_stage_revert_same_status_save_and_watcher_across_themes()
    -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let workdir = TempWorkdir::new("refresh");
            let root = workdir.0.clone();
            std::fs::write(root.join("active.ets"), "head\nline2\nline3\nline4\n")
                .map_err(|e| e.to_string())?;

            let initial_status = vec![VcsChange {
                path: "active.ets".into(),
                status: ChangeKind::Modified,
                staged: false,
                previous: None,
                message: String::new(),
            }];
            let mut patches = std::collections::HashMap::new();
            patches.insert(
                (root.clone(), "active.ets".into(), false),
                make_patch("active.ets", "line4", "unstaged_v1"),
            );
            let mut status_by_repo = std::collections::HashMap::new();
            status_by_repo.insert(root.clone(), Ok(initial_status.clone()));

            let state = Arc::new(std::sync::Mutex::new(DiffMockState {
                patches,
                compare_patch: make_patch("active.ets", "line4", "cmp_v1"),
                compare_wt_patch: make_patch("active.ets", "line4", "wt_v1"),
                status_by_repo,
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreDiffServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: Arc::new(DiffRefreshProject {
                    state: state.clone(),
                }),
                ..original
            });

            *HARNESS_CTX.lock().unwrap() = Some(HarnessContext {
                root: root.clone(),
                other_root: PathBuf::new(),
                state: state.clone(),
            });

            #[component]
            fn RefreshTestHarness() -> impl IntoElement {
                let ctx = HARNESS_CTX.lock().unwrap().clone().unwrap();
                let (root, mock) = (ctx.root, ctx.state);
                let root_init = root.clone();
                untracked(|| {
                    crate::projects::test_scope();
                    crate::projects::test_focus_scope();
                    crate::theme::apply_ide_theme();
                    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                    crate::plugins::initialize();
                    store::open_here(vec![root_init.clone()]);
                    store::open_diagnostic_location(root_init.join("active.ets"), 1, 1);
                    crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                        selected: root_init.clone(),
                        repos: vec![root_init.clone()],
                        ready: true,
                        ..Default::default()
                    });
                    crate::projects::local::<Window>().set(Window {
                        root: Some(root_init),
                        provider: Some(Provider::git()),
                        generation: catalog().generation,
                        operation: Some(Operation::Status),
                        ..Default::default()
                    });
                });
                let root_gutter = root.clone();
                let root_wt = root.clone();
                let root_status = root.clone();
                let mock_status = mock.clone();
                let root_stage = root.clone();
                view()
                    .size_full()
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(secondary_button("Open Gutter", move || {
                                gutter_diff(root_gutter.clone(), PathBuf::from("active.ets"), 4);
                            }))
                            .child(secondary_button("Open CompareWT", move || {
                                history_detail(
                                    root_wt.clone(),
                                    Operation::CompareWorkingTree {
                                        reference: "deadbeef".into(),
                                    },
                                    false,
                                );
                            }))
                            .child(secondary_button("Open Unstaged", || {
                                preview_change(&VcsChange {
                                    path: "active.ets".into(),
                                    status: ChangeKind::Modified,
                                    staged: false,
                                    previous: None,
                                    message: String::new(),
                                });
                            }))
                            .child(secondary_button("Trigger Live Status", move || {
                                let res = match mock_status
                                    .lock()
                                    .unwrap()
                                    .status_by_repo
                                    .get(&root_status)
                                {
                                    Some(Ok(changes)) => Ok(Response::Status {
                                        branch: "main".into(),
                                        changes: changes.clone(),
                                    }),
                                    Some(Err(err)) => Err(err.clone()),
                                    None => Ok(Response::Status {
                                        branch: "main".into(),
                                        changes: vec![],
                                    }),
                                };
                                super::live_status(res);
                            }))
                            .child(secondary_button("Save Active", || {
                                store::save_active_file();
                            }))
                            .child(secondary_button("Stage Group", move || {
                                let change = VcsChange {
                                    path: "active.ets".into(),
                                    status: ChangeKind::Modified,
                                    staged: false,
                                    previous: None,
                                    message: String::new(),
                                };
                                let _ = super::apply_index(
                                    &root_stage,
                                    Operation::StageGroup {
                                        changes: vec![change],
                                    },
                                );
                            }))
                            .child(secondary_button("Poll Watcher", || {
                                store::poll_workspace_fs_changes();
                            }))
                            .child(secondary_button("Submit Status", || {
                                super::run(Operation::Status);
                            })),
                    )
                    .child(text(|| {
                        let line =
                            tabs().with(|t| t.groups[0].preview.as_ref().and_then(|p| p.line));
                        SharedString::from(format!("Line0:{line:?}"))
                    }))
                    .child(text(|| {
                        SharedString::from(format!("Patch0:{}", active_patch(false)))
                    }))
                    .child(strip(false))
                    .child(view().flex_1().min_h(px(0.)).child(content(false)))
            }

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RefreshTestHarness>());
            cfg.environment.os = Os::MacOs;
            cfg.environment.idiom = Idiom::Desktop;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
            let mut app = Headless::start(cfg).unwrap();
            app.wait_for("Open Gutter")?;

            // Gutter Compare diff caches line 4, then clears it on status refresh.
            app.press("Open Gutter")?;
            app.wait_for("cmp_v1")?;
            app.wait_for("Line0:Some(4)")?;
            state.lock().unwrap().compare_patch = make_patch("active.ets", "line4", "cmp_v2");
            app.press("Trigger Live Status")?;
            app.wait_for("cmp_v2")?;
            app.wait_for("Line0:None")?;
            assert!(screen_has(&app, "cmp_v2"));
            assert!(!screen_has(&app, "cmp_v1"));

            // CompareWorkingTree depends on the working tree and refreshes on status update.
            app.press("Open CompareWT")?;
            app.wait_for("wt_v1")?;
            state.lock().unwrap().compare_wt_patch = make_patch("active.ets", "line4", "wt_v2");
            app.press("Trigger Live Status")?;
            app.wait_for("wt_v2")?;
            assert!(!screen_has(&app, "wt_v1"));

            // External edit keeping the exact same Modified status still refreshes Inspect.
            app.press("Open Unstaged")?;
            app.wait_for("unstaged_v1")?;
            assert!(app.screen().enabled("id:git.diff.source")?);
            state.lock().unwrap().patches.insert(
                (root.clone(), "active.ets".into(), false),
                make_patch("active.ets", "line4", "same_status_v2"),
            );
            app.press("Trigger Live Status")?;
            app.wait_for("same_status_v2")?;
            assert!(!screen_has(&app, "unstaged_v1"));

            // Editor save refreshes matching diff tab via diff_tabs::refresh_path.
            state.lock().unwrap().patches.insert(
                (root.clone(), "active.ets".into(), false),
                make_patch("active.ets", "line4", "saved_v3"),
            );
            app.press("Save Active")?;
            app.wait_for("saved_v3")?;
            assert!(!screen_has(&app, "same_status_v2"));

            // Partial stage via StageGroup triggers refresh via apply_index_in_project.
            state.lock().unwrap().patches.insert(
                (root.clone(), "active.ets".into(), false),
                make_patch("active.ets", "line4", "after_partial_stage"),
            );
            app.press("Stage Group")?;
            app.wait_for("after_partial_stage")?;
            assert!(!screen_has(&app, "saved_v3"));

            // Workspace watcher refreshes matching diff tab via poll_workspace_fs_changes.
            {
                let mut st = state.lock().unwrap();
                st.patches.insert(
                    (root.clone(), "active.ets".into(), false),
                    make_patch("active.ets", "line4", "watcher_v4"),
                );
                st.workspace_changes = Some(vec![root.join("active.ets")]);
            }
            app.press("Poll Watcher")?;
            app.wait_for("watcher_v4")?;
            assert!(!screen_has(&app, "after_partial_stage"));

            // Reverting cleanly to HEAD via Status renders empty state and disables jump controls.
            {
                let mut st = state.lock().unwrap();
                st.patches
                    .insert((root.clone(), "active.ets".into(), false), String::new());
                st.status_by_repo.insert(root.clone(), Ok(vec![]));
            }
            app.press("Submit Status")?;
            app.wait_for("id:git.diff.empty")?;
            app.wait_for("No differences")?;
            assert!(!screen_has(&app, "watcher_v4"));
            for id in [
                "id:git.diff.source",
                "id:git.diff.prev",
                "id:git.diff.next",
                "id:git.diff.layout",
            ] {
                assert!(!app.screen().enabled(id)?, "{id} should be disabled");
            }
        }
        Ok(())
    }

    #[test]
    fn stale_warning_recovery_and_repo_switch_keep_commit_diffs_stable() -> Result<(), String> {
        use nsh_core::platform::{ColorScheme, Idiom, Os};

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let dir_a = TempWorkdir::new("repo-a");
            let dir_b = TempWorkdir::new("repo-b");
            let repo_a = dir_a.0.clone();
            let repo_b = dir_b.0.clone();
            std::fs::write(repo_a.join("a.ets"), "head\nline2\nline3\nline4\n")
                .map_err(|e| e.to_string())?;
            std::fs::write(repo_b.join("b.ets"), "head\n").map_err(|e| e.to_string())?;

            let mut patches = std::collections::HashMap::new();
            patches.insert(
                (repo_a.clone(), "a.ets".into(), false),
                make_patch("a.ets", "line4", "patch_a_v1"),
            );
            let mut status_by_repo = std::collections::HashMap::new();
            status_by_repo.insert(
                repo_a.clone(),
                Ok(vec![VcsChange {
                    path: "a.ets".into(),
                    status: ChangeKind::Modified,
                    staged: false,
                    previous: None,
                    message: String::new(),
                }]),
            );

            let state = Arc::new(std::sync::Mutex::new(DiffMockState {
                patches,
                commit_patch: make_patch("a.ets", "line4", "commit_abcdef12"),
                status_by_repo,
                ..Default::default()
            }));

            let original = crate::services::app_services();
            let _restore = RestoreDiffServices(original.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: Arc::new(DiffRefreshProject {
                    state: state.clone(),
                }),
                ..original
            });

            *HARNESS_CTX.lock().unwrap() = Some(HarnessContext {
                root: repo_a.clone(),
                other_root: repo_b.clone(),
                state: state.clone(),
            });

            #[component]
            fn RepoSwitchHarness() -> impl IntoElement {
                let ctx = HARNESS_CTX.lock().unwrap().clone().unwrap();
                let (repo_a, repo_b, mock) = (ctx.root, ctx.other_root, ctx.state);
                let repo_a_init = repo_a.clone();
                let repo_b_init = repo_b.clone();
                untracked(|| {
                    crate::projects::test_scope();
                    crate::theme::apply_ide_theme();
                    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                    crate::plugins::initialize();
                    store::seed_plugin_editor();
                    store::split_tab(0, store::SplitDirection::Right);
                    store::focus_group(false);
                    crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                        selected: repo_a_init.clone(),
                        repos: vec![repo_a_init.clone(), repo_b_init],
                        ready: true,
                        ..Default::default()
                    });
                    crate::projects::local::<Window>().set(Window {
                        root: Some(repo_a_init),
                        provider: Some(Provider::git()),
                        generation: catalog().generation,
                        operation: Some(Operation::Status),
                        ..Default::default()
                    });
                });
                let repo_a_commit = repo_a.clone();
                let repo_a_status = repo_a.clone();
                let mock_status = mock.clone();
                let repo_b_sel = repo_b.clone();
                view()
                    .size_full()
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(secondary_button("Open A Inspect", || {
                                store::focus_group(false);
                                preview_change(&VcsChange {
                                    path: "a.ets".into(),
                                    status: ChangeKind::Modified,
                                    staged: false,
                                    previous: None,
                                    message: String::new(),
                                });
                            }))
                            .child(secondary_button("Open Commit Diff Split", move || {
                                store::focus_group(true);
                                history_detail(
                                    repo_a_commit.clone(),
                                    Operation::CommitDiff {
                                        id: "abcdef123456".into(),
                                        path: Some("a.ets".into()),
                                    },
                                    false,
                                );
                            }))
                            .child(secondary_button("Emit Live Status", move || {
                                let res = match mock_status
                                    .lock()
                                    .unwrap()
                                    .status_by_repo
                                    .get(&repo_a_status)
                                {
                                    Some(Ok(changes)) => Ok(Response::Status {
                                        branch: "main".into(),
                                        changes: changes.clone(),
                                    }),
                                    Some(Err(err)) => Err(err.clone()),
                                    None => Ok(Response::Status {
                                        branch: "main".into(),
                                        changes: vec![],
                                    }),
                                };
                                super::live_status(res);
                            }))
                            .child(secondary_button("Submit Status", || {
                                super::run(Operation::Status);
                            }))
                            .child(secondary_button("Select Repo B", move || {
                                let _ = store::git::select(repo_b_sel.clone());
                            })),
                    )
                    .child(text(|| {
                        let h0 = has_tabs(false);
                        let h1 = has_tabs(true);
                        SharedString::from(format!("HasTabs:{h0}:{h1}"))
                    }))
                    .child(text(|| {
                        let p0 = active_patch(false);
                        let p1 = active_patch(true);
                        SharedString::from(format!("P0:{p0} P1:{p1}"))
                    }))
                    .child(
                        view()
                            .flex_1()
                            .flex_row()
                            .min_h(px(0.))
                            .child(
                                view()
                                    .flex_1()
                                    .flex_col()
                                    .min_w(px(0.))
                                    .min_h(px(0.))
                                    .child(strip(false))
                                    .child(view().flex_1().min_h(px(0.)).child(content(false))),
                            )
                            .child(
                                view()
                                    .flex_1()
                                    .flex_col()
                                    .min_w(px(0.))
                                    .min_h(px(0.))
                                    .child(strip(true))
                                    .child(view().flex_1().min_h(px(0.)).child(content(true))),
                            ),
                    )
            }

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RepoSwitchHarness>());
            cfg.environment.os = Os::MacOs;
            cfg.environment.idiom = Idiom::Desktop;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1200.), px(720.));
            let mut app = Headless::start(cfg).unwrap();
            app.wait_for("Open A Inspect")?;

            // Phase A: verify stale state UI & recovery while only split 0 has controls.
            app.press("Open A Inspect")?;
            app.wait_for("patch_a_v1")?;
            assert!(app.screen().enabled("id:git.diff.source")?);

            state
                .lock()
                .unwrap()
                .status_by_repo
                .insert(repo_a.clone(), Err("git status locked".into()));
            app.press("Emit Live Status")?;
            app.wait_for("id:git.diff.stale")?;
            app.wait_for("Diff may be out of date. Refresh to load current changes.")?;
            app.wait_for("id:git.diff.refresh")?;
            assert!(!screen_has(&app, "patch_a_v1"));
            for id in [
                "id:git.diff.source",
                "id:git.diff.prev",
                "id:git.diff.next",
                "id:git.diff.layout",
            ] {
                assert!(!app.screen().enabled(id)?, "{id} disabled when stale");
            }

            // Recover via Refresh button.
            {
                let mut st = state.lock().unwrap();
                st.patches.insert(
                    (repo_a.clone(), "a.ets".into(), false),
                    make_patch("a.ets", "line4", "patch_a_v2"),
                );
                st.status_by_repo.insert(
                    repo_a.clone(),
                    Ok(vec![VcsChange {
                        path: "a.ets".into(),
                        status: ChangeKind::Modified,
                        staged: false,
                        previous: None,
                        message: String::new(),
                    }]),
                );
            }
            app.press("id:git.diff.refresh")?;
            app.wait_for("patch_a_v2")?;
            app.wait_for_gone("id:git.diff.stale", std::time::Duration::from_secs(1))?;
            assert!(app.screen().enabled("id:git.diff.source")?);

            // Phase B: open immutable CommitDiff in split 1; verify Submit Status failure
            // only marks mutable split 0 stale and repo switch preserves CommitDiff.
            app.press("Open Commit Diff Split")?;
            app.wait_for("commit_abcdef12")?;
            let commit_calls_before = state
                .lock()
                .unwrap()
                .recorded
                .iter()
                .filter(|(_, op)| matches!(op, Operation::CommitDiff { .. }))
                .count();
            assert_eq!(commit_calls_before, 1);

            state
                .lock()
                .unwrap()
                .status_by_repo
                .insert(repo_a.clone(), Err("temporary status error".into()));
            app.press("Submit Status")?;
            app.wait_for("id:git.diff.stale")?;
            assert!(screen_has(&app, "commit_abcdef12"));
            assert!(!screen_has(&app, "patch_a_v2"));

            // Recover and then switch repository to repo_b.
            state.lock().unwrap().status_by_repo.insert(
                repo_a.clone(),
                Ok(vec![VcsChange {
                    path: "a.ets".into(),
                    status: ChangeKind::Modified,
                    staged: false,
                    previous: None,
                    message: String::new(),
                }]),
            );
            app.press("Emit Live Status")?;
            app.wait_for("patch_a_v2")?;
            app.press("Select Repo B")?;
            app.wait_for("HasTabs:false:true")?;
            app.wait_for_gone("id:git-diff-tab", std::time::Duration::from_secs(1))?;
            assert!(!screen_has(&app, "patch_a_v2"));
            assert!(screen_has(&app, "commit_abcdef12"));

            let commit_calls_after = state
                .lock()
                .unwrap()
                .recorded
                .iter()
                .filter(|(_, op)| matches!(op, Operation::CommitDiff { .. }))
                .count();
            assert_eq!(commit_calls_after, 1);
        }
        Ok(())
    }

    #[test]
    fn stale_async_inspect_response_is_ignored_without_overwriting_newer_or_jumping()
    -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let workdir = TempWorkdir::new("async-race");
        let root = workdir.0.clone();
        std::fs::write(root.join("slow.ets"), "head\nline2\nline3\nslow\n")
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join("fast.ets"), "head\nline2\nline3\nfast\n")
            .map_err(|e| e.to_string())?;

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (finished_tx, finished_rx) = std::sync::mpsc::channel();
        let slow_gate = Arc::new(AsyncSlowGate {
            entered_tx: std::sync::Mutex::new(Some(entered_tx)),
            finished_tx: std::sync::Mutex::new(Some(finished_tx)),
            release: (std::sync::Mutex::new(false), std::sync::Condvar::new()),
        });

        let mut patches = std::collections::HashMap::new();
        patches.insert(
            (root.clone(), "slow.ets".into(), false),
            make_patch("slow.ets", "line4", "slow_stale_patch"),
        );
        patches.insert(
            (root.clone(), "fast.ets".into(), false),
            make_patch("fast.ets", "line4", "fast_fresh_patch"),
        );

        let state = Arc::new(std::sync::Mutex::new(DiffMockState {
            patches,
            slow_gate: Some(slow_gate.clone()),
            ..Default::default()
        }));

        let original = crate::services::app_services();
        let _restore = RestoreDiffServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: Arc::new(DiffRefreshProject {
                state: state.clone(),
            }),
            ..original
        });

        *HARNESS_CTX.lock().unwrap() = Some(HarnessContext {
            root: root.clone(),
            other_root: PathBuf::new(),
            state: state.clone(),
        });

        #[component]
        fn AsyncRaceHarness() -> impl IntoElement {
            let root = HARNESS_CTX.lock().unwrap().clone().unwrap().root;
            let echo = signal(0usize);
            let root_init = root.clone();
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                store::seed_plugin_editor_arkts("original");
                crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                    selected: root_init.clone(),
                    repos: vec![root_init],
                    ready: true,
                    ..Default::default()
                });
            });
            let root_fast = root.clone();
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(secondary_button("Slow Jump", || {
                            edit_change(&VcsChange {
                                path: "slow.ets".into(),
                                status: ChangeKind::Modified,
                                staged: false,
                                previous: None,
                                message: String::new(),
                            });
                        }))
                        .child(secondary_button("Newer Diff", move || {
                            open(
                                root_fast.clone(),
                                Operation::Inspect {
                                    path: "fast.ets".into(),
                                    staged: false,
                                },
                                false,
                                None,
                            );
                        }))
                        .child(secondary_button("Echo", move || {
                            echo.update(|n| *n += 1);
                        })),
                )
                .child(text(move || {
                    SharedString::from(format!("Echo:{}", echo.get()))
                }))
                .child(text(|| {
                    SharedString::from(format!("Content:{}", store::pane_content(false)))
                }))
                .child(text(|| {
                    SharedString::from(format!("Patch:{}", active_patch(false)))
                }))
                .child(strip(false))
                .child(view().flex_1().min_h(px(0.)).child(content(false)))
        }

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AsyncRaceHarness>());
        cfg.environment.os = Os::MacOs;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Slow Jump")?;

        app.press("Slow Jump")?;
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| "slow inspect did not enter git_vcs".to_string())?;

        app.press("Newer Diff")?;
        app.wait_for("fast_fresh_patch")?;
        app.wait_for("Unstaged: fast.ets")?;

        {
            let (lock, cvar) = &slow_gate.release;
            let mut released = lock.lock().unwrap();
            *released = true;
            cvar.notify_all();
        }
        finished_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| "slow inspect did not finish git_vcs".to_string())?;

        std::thread::sleep(std::time::Duration::from_millis(30));
        app.press("Echo")?;
        app.wait_for("Echo:1")?;
        app.press("Echo")?;
        app.wait_for("Echo:2")?;

        assert!(screen_has(&app, "fast_fresh_patch"));
        assert!(screen_has(&app, "Unstaged: fast.ets"));
        assert!(!screen_has(&app, "slow_stale_patch"));
        assert!(screen_has(&app, "Content:original"));
        Ok(())
    }

    #[test]
    fn mark_stale_interrupting_inflight_open_or_error_shows_stale_banner_and_recovers()
    -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let workdir = TempWorkdir::new("stale-inflight");
        let root = workdir.0.clone();
        std::fs::write(root.join("slow.ets"), "head\nline2\nline3\nslow\n")
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join("err.ets"), "head\n").map_err(|e| e.to_string())?;

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (finished_tx, finished_rx) = std::sync::mpsc::channel();
        let slow_gate = Arc::new(AsyncSlowGate {
            entered_tx: std::sync::Mutex::new(Some(entered_tx)),
            finished_tx: std::sync::Mutex::new(Some(finished_tx)),
            release: (std::sync::Mutex::new(false), std::sync::Condvar::new()),
        });

        let mut patches = std::collections::HashMap::new();
        patches.insert(
            (root.clone(), "slow.ets".into(), false),
            make_patch("slow.ets", "line4", "slow_dropped_patch"),
        );

        let state = Arc::new(std::sync::Mutex::new(DiffMockState {
            patches,
            slow_gate: Some(slow_gate.clone()),
            inspect_error_path: Some("err.ets".into()),
            ..Default::default()
        }));

        let original = crate::services::app_services();
        let _restore = RestoreDiffServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: Arc::new(DiffRefreshProject {
                state: state.clone(),
            }),
            ..original
        });

        *HARNESS_CTX.lock().unwrap() = Some(HarnessContext {
            root: root.clone(),
            other_root: PathBuf::new(),
            state: state.clone(),
        });

        #[component]
        fn InflightStaleHarness() -> impl IntoElement {
            let root = HARNESS_CTX.lock().unwrap().clone().unwrap().root;
            let echo = signal(0usize);
            let root_init = root.clone();
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                crate::projects::local::<store::git::Roots>().set(store::git::Roots {
                    selected: root_init.clone(),
                    repos: vec![root_init],
                    ready: true,
                    ..Default::default()
                });
            });
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(secondary_button("Open Slow", || {
                            preview_change(&VcsChange {
                                path: "slow.ets".into(),
                                status: ChangeKind::Modified,
                                staged: false,
                                previous: None,
                                message: String::new(),
                            });
                        }))
                        .child(secondary_button("Open Err", || {
                            preview_change(&VcsChange {
                                path: "err.ets".into(),
                                status: ChangeKind::Modified,
                                staged: false,
                                previous: None,
                                message: String::new(),
                            });
                        }))
                        .child(secondary_button("Mark Stale", || {
                            super::live_status(Err("git status failed".into()));
                        }))
                        .child(secondary_button("Echo", move || {
                            echo.update(|n| *n += 1);
                        })),
                )
                .child(text(move || {
                    SharedString::from(format!("Echo:{}", echo.get()))
                }))
                .child(strip(false))
                .child(view().flex_1().min_h(px(0.)).child(content(false)))
        }

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<InflightStaleHarness>());
        cfg.environment.os = Os::MacOs;
        cfg.environment.idiom = Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Open Slow")?;

        // 1. mark_stale while open() is still in flight (p.result == None) clears loading
        //    and shows the stale banner + refresh action instead of sticking on Working….
        app.press("Open Slow")?;
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| "slow inspect did not enter git_vcs".to_string())?;
        app.wait_for("Working…")?;

        app.press("Mark Stale")?;
        app.wait_for("id:git.diff.stale")?;
        app.wait_for("Diff may be out of date. Refresh to load current changes.")?;
        app.wait_for("id:git.diff.refresh")?;
        assert!(!screen_has(&app, "Working…"));
        for id in [
            "id:git.diff.source",
            "id:git.diff.prev",
            "id:git.diff.next",
            "id:git.diff.layout",
        ] {
            assert!(!app.screen().enabled(id)?, "{id} disabled while stale");
        }

        // Dropping the late response must leave the stale banner visible without overwriting it.
        {
            let (lock, cvar) = &slow_gate.release;
            let mut released = lock.lock().unwrap();
            *released = true;
            cvar.notify_all();
        }
        finished_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| "slow inspect did not finish git_vcs".to_string())?;
        std::thread::sleep(std::time::Duration::from_millis(30));
        app.press("Echo")?;
        app.wait_for("Echo:1")?;
        app.press("Echo")?;
        app.wait_for("Echo:2")?;
        assert!(!screen_has(&app, "slow_dropped_patch"));
        app.wait_for("id:git.diff.stale")?;

        // Recovering via Refresh reloads the fresh patch.
        {
            let mut st = state.lock().unwrap();
            st.slow_gate = None;
            st.patches.insert(
                (root.clone(), "slow.ets".into(), false),
                make_patch("slow.ets", "line4", "slow_recovered_patch"),
            );
        }
        app.press("id:git.diff.refresh")?;
        app.wait_for("slow_recovered_patch")?;
        app.wait_for_gone("id:git.diff.stale", std::time::Duration::from_secs(1))?;

        // 2. mark_stale on a tab whose prior load errored (Some(Err(_))) also shows stale + Refresh.
        app.press("Open Err")?;
        app.wait_for("process failed: inspect backend error")?;
        app.press("Mark Stale")?;
        app.wait_for("id:git.diff.stale")?;
        app.wait_for("id:git.diff.refresh")?;
        assert!(!screen_has(&app, "inspect backend error"));

        {
            let mut st = state.lock().unwrap();
            st.inspect_error_path = None;
            st.patches.insert(
                (root, "err.ets".into(), false),
                make_patch("err.ets", "line4", "err_recovered_patch"),
            );
        }
        app.press("id:git.diff.refresh")?;
        app.wait_for("err_recovered_patch")?;
        app.wait_for_gone("id:git.diff.stale", std::time::Duration::from_secs(1))?;
        Ok(())
    }
}
