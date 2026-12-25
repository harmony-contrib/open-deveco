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
    tabs().update(|t| {
        let g = &mut t.groups[split as usize];
        g.serial += 1;
        g.preview = None;
        g.active = false;
    });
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
    let serial = (!split).then(|| crate::projects::local::<Window>().with_untracked(|w| w.serial));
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
        });
    });
    activate(split, true);
    graph::read(root, operation, move |result| {
        let mut target = None;
        state.update(|t| {
            let g = &mut t.groups[slot];
            if g.serial != serial {
                return;
            }
            let Some(p) = &mut g.preview else { return };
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
    view()
        .element_ref(&anchor)
        .h(px(40.))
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
                .child(lucide_icon(Lucide::GitCompare, 15., || color(theme().ring)))
                .child(
                    text(SharedString::from(title))
                        .max_w(px(228.))
                        .truncate()
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
        })
        .child(icon_button(
            Lucide::X,
            tr("tab_menu.close"),
            || false,
            close,
        ))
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
    let Some(result) = &p.result else {
        return view().p_3().child(note(tr("vcs.busy"))).into_element();
    };
    if let Err(message) = result {
        return view()
            .p_3()
            .child(
                text(SharedString::from(message.clone()))
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive),
            )
            .into_element();
    }
    let Some(patch) = p.patch() else {
        return view().p_3().child(note(tr("vcs.no_diff"))).into_element();
    };
    let first = (patch.len() <= super::panel::RICH_PATCH)
        .then(|| first_change(patch))
        .flatten();
    let initial = p.line.or(first).unwrap_or(1);
    let dv = component_ref::<DiffView>();
    let body = if first.is_none() {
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
        let missing = !owned_file(&root, &path) || !root.join(&path).is_file();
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
            if !missing && focus.get() {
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
            .disabled(missing),
        );
    }
    if matches!(p.operation, Operation::Inspect { .. })
        && matches!(result,Ok(r) if matches!(r.as_ref(), Response::Patch{hunks,..} if !hunks.is_empty()))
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
}
