//! Historical Git annotate view. "Annotate Previous Revision" opens the file
//! at the line's parent revision with line-aligned annotations and the same
//! nested actions as the live editor gutter.
use super::gutter::ANNOTATE_WIDTH;
use crate::controls::{secondary_button, with_context_menu};
use crate::i18n::tr;
use crate::plugins::vcs::annotate;
use crate::services::app_services;
use crate::store;
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::plugin::vcs::{AnnotateOptions, BlameLine};
use std::path::PathBuf;

#[derive(Clone, PartialEq)]
struct Revision {
    split: crate::store::GroupId,
    root: PathBuf,
    display_path: String,
    rev_path: String,
    revision: String,
    options: AnnotateOptions,
    content: String,
    lines: Vec<BlameLine>,
    loading: bool,
    error: Option<String>,
    serial: u64,
}

#[derive(Clone, Default, PartialEq)]
struct State {
    revision: Option<Revision>,
    next: u64,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

pub(crate) fn active(split: impl Into<crate::store::GroupId>) -> bool {
    let split = split.into();
    state().with(|state| {
        state
            .revision
            .as_ref()
            .is_some_and(|revision| revision.split == split)
    })
}

pub(crate) fn open_previous(
    split: impl Into<crate::store::GroupId>,
    root: PathBuf,
    display_path: String,
    rev_path: String,
    line: &BlameLine,
) {
    if annotate::is_uncommitted(&line.commit) {
        return;
    }
    let Some(commit) = line.previous.clone().filter(|commit| !commit.is_empty()) else {
        return;
    };
    let path = line
        .previous_path
        .clone()
        .filter(|path| !path.is_empty())
        .unwrap_or(rev_path);
    open_revision(split.into(), root, display_path, path, commit);
}

fn open_revision(
    split: crate::store::GroupId,
    root: PathBuf,
    display_path: String,
    rev_path: String,
    revision: String,
) {
    let options = annotate::prefs().backend();
    let signal = state();
    let serial = signal.with_untracked(|state| state.next.wrapping_add(1));
    signal.update(|state| {
        state.next = serial;
        state.revision = Some(Revision {
            split,
            root: root.clone(),
            display_path: display_path.clone(),
            rev_path: rev_path.clone(),
            revision: revision.clone(),
            options: options.clone(),
            content: String::new(),
            lines: Vec::new(),
            loading: true,
            error: None,
            serial,
        });
    });
    let project = app_services().project;
    let source = root.clone();
    let path = rev_path.clone();
    let target = revision.clone();
    let options_for_task = options.clone();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                project.git_annotate_revision(&source, &path, &target, &options_for_task)
            })
            .await;
            signal.update(|state| {
                let Some(current) = state.revision.as_mut() else {
                    return;
                };
                if current.serial != serial {
                    return;
                }
                current.loading = false;
                match result {
                    Ok(Ok(file)) => {
                        current.content = file.content;
                        current.lines = file.lines;
                        current.error = None;
                    }
                    Ok(Err(error)) => current.error = Some(error.to_string()),
                    Err(error) => current.error = Some(error.to_string()),
                }
            });
        });
    });
}

pub(crate) fn refresh_active() {
    let current = state().with_untracked(|state| state.revision.clone());
    let Some(current) = current else {
        return;
    };
    if current.options == annotate::prefs().backend() {
        return;
    }
    open_revision(
        current.split,
        current.root,
        current.display_path,
        current.rev_path,
        current.revision,
    );
}

pub(crate) fn close(split: impl Into<crate::store::GroupId>) {
    let split = split.into();
    let signal = state();
    if signal.with_untracked(|state| {
        state
            .revision
            .as_ref()
            .is_some_and(|revision| revision.split == split)
    }) {
        signal.update(|state| state.revision = None);
    }
}

fn timestamps(lines: &[BlameLine]) -> (i64, i64) {
    let mut min = i64::MAX;
    let mut max = i64::MIN;
    for line in lines {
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

fn line_row(
    split: crate::store::GroupId,
    current: &Revision,
    line: BlameLine,
    code: String,
    min: i64,
    max: i64,
) -> AnyElement {
    let timestamp = if line.commit_timestamp > 0 {
        line.commit_timestamp
    } else {
        line.timestamp
    };
    let fraction = if max > min && timestamp > 0 {
        (timestamp - min) as f32 / (max - min) as f32
    } else {
        0.5
    };
    let contribution = annotate::contribution(&line);
    let root = current.root.clone();
    let display = current.display_path.clone();
    let rev_path = current.rev_path.clone();
    let action_path = if line.filename.is_empty() {
        rev_path.clone()
    } else {
        line.filename.clone()
    };
    let line_number = line.line;
    let previous_root = root.clone();
    let previous_display = display.clone();
    let previous_path = line.previous_path.clone().unwrap_or(rev_path);
    let previous_line = line.clone();
    let previous = move || {
        open_previous(
            split,
            previous_root.clone(),
            previous_display.clone(),
            previous_path.clone(),
            &previous_line,
        );
    };
    let items = annotate::menu_items(root.clone(), action_path.clone(), line.clone(), previous);
    let root_tip = root.clone();
    let tip_line = line.clone();
    let press_root = root;
    let press_path = action_path;
    let press_line = line;
    let row = view()
        .test_id(&format!("annotate-revision-line-{line_number}"))
        .w_full()
        .h(px(20.))
        .flex_row()
        .items_center()
        .cursor_pointer()
        .hover(|style| style.bg(|| theme().accent))
        .on_press(move |_: &PressEvent| {
            let path = if press_line.filename.is_empty() {
                press_path.clone()
            } else {
                press_line.filename.clone()
            };
            annotate::open_diff(press_root.clone(), path, press_line.commit.clone());
        })
        .child(
            view()
                .w(px(ANNOTATE_WIDTH - 3.))
                .h_full()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .overflow_hidden()
                .px_1()
                .bg(move || color(annotate::band_color(fraction)))
                .child(
                    text(SharedString::from(contribution))
                        .truncate()
                        .text_size(move || px(store::code_view_points(11.)))
                        .text_color(|| color(theme().foreground)),
                ),
        )
        .child(
            text(SharedString::from(format!("{line_number:>4} ")))
                .w(px(48.))
                .flex_shrink_0()
                .font_family("monospace")
                .text_size(move || px(store::code_view_points(11.5)))
                .text_color(|| color(theme().muted_foreground)),
        )
        .child(
            text(SharedString::from(code))
                .flex_1()
                .min_w(px(0.))
                .font_family("monospace")
                .text_size(move || px(store::code_view_points(12.5)))
                .text_color(|| color(crate::theme::role("editor-foreground"))),
        );
    with_context_menu(row.tooltip(annotate::tooltip(root_tip, tip_line)), items).into_element()
}

pub(crate) fn revision_view(split: impl Into<crate::store::GroupId>) -> AnyElement {
    let split = split.into();
    let _ = annotate::prefs();
    let current = state().get().revision;
    let Some(current) = current else {
        return view().into_element();
    };
    let short: String = current.revision.chars().take(10).collect();
    let title = format!(
        "{}  ·  {}  ·  {}",
        current.display_path,
        short,
        nsh_core::t!("vcs.annotate_revision")
    );
    let header = view()
        .w_full()
        .h(px(34.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .bg(|| theme().card)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            secondary_button(tr("vcs.back_to_source"), move || close(split))
                .test_id("annotate-revision-close"),
        )
        .child(
            text(SharedString::from(title))
                .test_id("annotate-revision-title")
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(|| color(theme().foreground)),
        );
    let body = if current.loading {
        view()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                text(tr("vcs.busy"))
                    .text_size(px(12.))
                    .text_color(|| color(theme().muted_foreground)),
            )
            .into_element()
    } else if let Some(error) = &current.error {
        view()
            .size_full()
            .p_3()
            .child(
                text(SharedString::from(error.clone()))
                    .text_size(px(12.))
                    .text_color(|| color(theme().destructive)),
            )
            .into_element()
    } else {
        let (min, max) = timestamps(&current.lines);
        let content_lines = current
            .content
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut rows = view().w_full().flex_col();
        for (index, line) in current.lines.iter().cloned().enumerate() {
            let code = content_lines.get(index).cloned().unwrap_or_default();
            rows = rows.child(line_row(split, &current, line, code, min, max));
        }
        scroll().size_full().child(rows).into_element()
    };
    view()
        .test_id("annotate-revision-view")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| color(crate::theme::role("editor-background")))
        .text_color(|| color(theme().foreground))
        .child(header)
        .child(view().w_full().flex_1().min_h(px(0.)).child(body))
        .into_element()
}
