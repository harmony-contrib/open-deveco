//! A three-way editor. Range anchors live in the result buffer, so resolving
//! one conflict cannot replace manual edits in another part of the file.
mod binary;
mod inline;
mod list;

use super::*;
use crate::editor::CodeViewTypography;
use crate::{
    controls::{icon_button, primary_button},
    icons::Lucide,
    windows::{tool_window, window_title_bar},
};
use nsh_base::{
    editor,
    editor::{Editor, EditorApi, EditorDecoration, EditorGutterMark, EditorPosition, EditorRange},
    theme,
};
use nsh_core::desktop::WindowKind;
use std::ops::Range;
use vcs::{MergeDocument, MergeResult};

#[derive(Clone, Default)]
struct Session {
    text: String,
    initial_text: Option<String>,
    spans: Vec<Range<usize>>,
    initial_spans: Vec<Range<usize>>,
    initial_hunks: Vec<String>,
    resolved: Vec<bool>,
    explicit: Vec<bool>,
    joined: std::collections::BTreeSet<usize>,
    at: usize,
    dirty: bool,
    prompt: Option<Prompt>,
    sync: bool,
    ignored: Vec<[bool; 2]>,
    whitespace: bool,
    lines_only: bool,
    collapsed: bool,
    side_lines: [Vec<u32>; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    Reset,
    Discard,
}

#[derive(Clone, Copy)]
pub(super) enum FileSide {
    Yours,
    Theirs,
}

impl FileSide {
    fn content(self, source: &MergeDocument) -> &Option<String> {
        match self {
            Self::Yours => &source.ours,
            Self::Theirs => &source.theirs,
        }
    }

    pub(super) fn resolution(self, path: String, original: Arc<MergeDocument>) -> Operation {
        Operation::SaveResolution {
            result: match self {
                Self::Yours => MergeResult::Yours,
                Self::Theirs => MergeResult::Theirs,
            },
            path,
            original,
        }
    }
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
    Both,
    Base,
}

impl Session {
    fn new(doc: &MergeDocument) -> Self {
        let working = doc.working.as_deref().unwrap_or_default();
        let mut s = Self {
            sync: true,
            ..Default::default()
        };
        let mut prev = 0;
        for r in &doc.regions {
            s.text.push_str(&working[prev..r.range.start]);
            let start = s.text.len();
            let base = r.base.as_deref().unwrap_or_default();
            s.text.push_str(base);
            s.spans.push(start..s.text.len());
            s.initial_hunks.push(base.to_owned());
            s.resolved.push(false);
            s.explicit.push(false);
            s.ignored.push([false; 2]);
            prev = r.range.end;
        }
        s.text.push_str(&working[prev..]);
        s.initial_spans.clone_from(&s.spans);
        s.initial_text = Some(s.text.clone());
        s.side_lines = [side_target_lines(doc, true), side_target_lines(doc, false)];
        s
    }

    fn pane_line(&self, id: usize, idx: usize) -> Option<u32> {
        let center = self.spans.get(idx).map(|span| line(&self.text, span.start));
        match id {
            0 => self.side_lines[0].get(idx).copied().or(center),
            1 => center,
            2 => self.side_lines[1].get(idx).copied().or(center),
            _ => center,
        }
    }

    fn reset_result(&mut self, doc: &MergeDocument) {
        *self = Self {
            sync: self.sync,
            whitespace: self.whitespace,
            lines_only: self.lines_only,
            collapsed: self.collapsed,
            ..Self::new(doc)
        };
    }

    fn can_choose(&self) -> bool {
        self.at < self.spans.len() && !self.joined.contains(&self.at)
    }

    fn accept(&mut self, doc: &MergeDocument, side: Side) {
        let i = self.at;
        let Some(r) = doc.regions.get(i) else { return };
        if !self.can_choose() {
            return;
        }
        let value = match side {
            Side::Left => r.ours.clone(),
            Side::Right => r.theirs.clone(),
            Side::Both => format!("{}{}", r.ours, r.theirs),
            Side::Base => r.base.clone().unwrap_or_default(),
        };
        self.replace(i, &value);
    }

    fn ignore(&mut self, i: usize, side: usize) {
        self.at = i;
        self.ignored[i][side] = true;
        self.resolved[i] = self.ignored[i] == [true; 2];
        if self.resolved[i]
            && let Some(flag) = self.explicit.get_mut(i)
        {
            *flag = true;
        }
        self.dirty = true;
    }

    fn simple<'a>(&self, doc: &'a MergeDocument, i: usize) -> Option<&'a str> {
        if self.resolved[i] || self.ignored[i] != [false; 2] {
            return None;
        }
        doc.regions[i].edits.simple.as_deref()
    }

    fn resolve_simple(&mut self, doc: &MergeDocument) {
        for i in (0..self.spans.len()).rev() {
            if let Some(value) = self.simple(doc, i) {
                self.replace(i, value);
            }
        }
    }

    fn replace(&mut self, i: usize, value: &str) {
        let range = self.spans[i].clone();
        self.text.replace_range(range.clone(), value);
        self.spans[i].end = range.start + value.len();
        let delta = value.len() as isize - range.len() as isize;
        for rest in &mut self.spans[i + 1..] {
            rest.start = rest.start.saturating_add_signed(delta);
            rest.end = rest.end.saturating_add_signed(delta);
        }
        self.resolved[i] = true;
        if let Some(flag) = self.explicit.get_mut(i) {
            *flag = true;
        }
        self.dirty = true;
    }

    fn ignored_both(ignored: &[[bool; 2]], i: usize) -> bool {
        ignored.get(i).is_some_and(|sides| *sides == [true; 2])
    }

    fn edit(&mut self, next: &str) {
        if self.text == next {
            return;
        }
        let prefix = self
            .text
            .chars()
            .zip(next.chars())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>();
        let suffix = self.text[prefix..]
            .chars()
            .rev()
            .zip(next[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>();
        let old_end = self.text.len() - suffix;
        let new_end = next.len() - suffix;
        let shift = next.len() as isize - self.text.len() as isize;
        let mut touched = Vec::new();
        for (i, span) in self.spans.iter_mut().enumerate() {
            if span.end <= prefix && span.start != span.end {
                continue;
            }
            if span.start >= old_end && span.start != prefix {
                span.start = span.start.saturating_add_signed(shift);
                span.end = span.end.saturating_add_signed(shift);
            } else if span.end >= prefix {
                span.start = span.start.min(prefix);
                span.end = span.end.saturating_add_signed(shift).max(new_end);
                touched.push(i);
            }
        }
        // A manual edit spanning several blocks no longer has individual
        // boundaries. Keep the unrelated anchors and their unresolved state.
        if touched.len() > 1 {
            self.joined.extend(touched.iter().copied());
        }
        for i in touched {
            if let Some(flag) = self.explicit.get_mut(i) {
                *flag = false;
            }
            let matches_initial = !self.joined.contains(&i)
                && self
                    .initial_hunks
                    .get(i)
                    .is_some_and(|base| next.get(self.spans[i].clone()) == Some(base.as_str()));
            self.resolved[i] = Self::ignored_both(&self.ignored, i) || !matches_initial;
        }
        if self.initial_text.as_deref() == Some(next)
            && self.spans.len() == self.initial_spans.len()
        {
            self.spans.clone_from(&self.initial_spans);
            self.joined.clear();
            for (i, resolved) in self.resolved.iter_mut().enumerate() {
                if !self.explicit.get(i).copied().unwrap_or(false) {
                    *resolved = Self::ignored_both(&self.ignored, i);
                }
            }
        }
        self.text = next.to_owned();
        self.dirty = self.initial_text.as_deref() != Some(next)
            || self.explicit.contains(&true)
            || self.ignored.iter().any(|sides| *sides != [false; 2]);
    }
}

pub(super) fn load(doc: &MergeDocument) {
    crate::projects::local::<Session>().set(Session::new(doc));
}
pub(super) fn reset() {
    crate::projects::local::<Session>().set(Default::default());
    crate::projects::local::<List>().set(Default::default());
    crate::projects::local::<Continuation>().set(Default::default());
}

#[derive(Clone, Default, PartialEq)]
struct Continuation {
    pending: bool,
    open: bool,
    progress: Option<vcs::Progress>,
}

pub(super) fn resolution_applied() {
    crate::projects::local::<Continuation>().update(|continuation| continuation.pending = true);
}

pub(super) fn take_resolution_pending() -> bool {
    let signal = crate::projects::local::<Continuation>();
    let pending = signal.with_untracked(|continuation| continuation.pending);
    if pending {
        signal.update(|continuation| continuation.pending = false);
    }
    pending
}

pub(super) fn show_continue_prompt(progress: vcs::Progress) {
    crate::projects::local::<Continuation>().update(|continuation| {
        continuation.pending = false;
        continuation.open = true;
        continuation.progress = Some(progress);
    });
}

pub(super) fn after_status(conflicts: usize) {
    crate::projects::local::<Session>().set(Default::default());
    if conflicts > 0 {
        crate::projects::local::<Continuation>().update(|continuation| {
            continuation.open = false;
            continuation.progress = None;
        });
        show_conflicts();
    } else {
        crate::projects::local::<List>().set(List(false));
        let progress = store::git::progress().unwrap_or(vcs::Progress::Merging);
        show_continue_prompt(progress);
    }
}

pub(crate) fn prompting() -> bool {
    crate::projects::local::<Continuation>().with(|continuation| continuation.open)
}

pub(super) fn close_prompt() {
    crate::projects::local::<Continuation>().update(|continuation| {
        continuation.open = false;
        continuation.progress = None;
    });
}

fn continue_label(progress: vcs::Progress) -> &'static str {
    match progress {
        vcs::Progress::Merging => "vcs.continue_merge",
        vcs::Progress::Rebasing => "vcs.continue_rebase",
        vcs::Progress::CherryPicking => "vcs.continue_cherry_pick",
        vcs::Progress::Reverting => "vcs.continue_revert",
    }
}

pub(crate) fn continue_dialog() -> AnyElement {
    let continuation = crate::projects::local::<Continuation>().get();
    let Some(progress) = continuation.progress else {
        return view().into_element();
    };
    crate::modals::dismiss_on_escape(close_prompt);
    crate::controls::modal_backdrop(
        tr("merge_view.all_conflicts_resolved_title"),
        crate::controls::modal_shell(470.)
            .text_color(|| theme().foreground)
            .child(
                text(tr("merge_view.all_conflicts_resolved"))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(tr("modals.close"), close_prompt))
                    .child(primary_button(tr(continue_label(progress)), move || {
                        run(Operation::Workflow(vcs::Workflow::Resume {
                            progress,
                            action: vcs::Resume::Continue,
                        }));
                        close_prompt();
                    })),
            ),
    )
    .into_element()
}

fn cancel() {
    let state = crate::projects::local::<Session>();
    if state.with_untracked(|s| s.prompt.is_some()) {
        state.update(|s| s.prompt = None);
    } else if state.with_untracked(|s| s.dirty) {
        state.update(|s| s.prompt = Some(Prompt::Discard));
    } else {
        close_detail();
    }
}

pub(crate) fn active() -> bool {
    crate::projects::local::<Window>()
        .with(|w| current(w) && matches!(w.result.as_deref(), Some(Response::MergeEditor(_))))
}

pub(crate) fn window() -> impl IntoElement {
    // on_open_change fires after the native window has already disappeared.
    // Keep it mounted until the user explicitly discards the edited result.
    let mut attrs = nsh_core::desktop::WindowAttributes::default();
    attrs.close_on_press = Some(false);
    attrs.close_on_escape = Some(false);
    tool_window(
        "git-merge",
        WindowKind::Dialog,
        (1120., 680.),
        crate::i18n::tr_string("vcs.merge_title"),
        active,
        |open| {
            if !open && active() {
                close_detail();
            }
        },
        || {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                |_| cancel(),
            );
            dynamic(|| {
                let w = crate::projects::local::<Window>().get();
                if let (Some(Response::MergeEditor(doc)), Some(Operation::MergeEditor { path })) =
                    (w.result.as_deref(), w.operation)
                {
                    return editor_view(path, doc.clone());
                }
                view().into_element()
            })
        },
    )
    .attributes(attrs)
    .on_close_press(|_| cancel())
}

fn line(text: &str, offset: usize) -> u32 {
    text[..offset].bytes().filter(|&b| b == b'\n').count() as u32
}

fn side_target_lines(doc: &MergeDocument, left: bool) -> Vec<u32> {
    let text = if left { &doc.ours } else { &doc.theirs }
        .as_deref()
        .unwrap_or_default();
    anchors(doc, left)
        .into_iter()
        .map(|range| line(text, range.start))
        .collect()
}

fn anchors(doc: &MergeDocument, left: bool) -> Vec<Range<usize>> {
    let text = if left { &doc.ours } else { &doc.theirs }
        .as_deref()
        .unwrap_or_default();
    let working = doc.working.as_deref().unwrap_or_default();
    let mut start = 0;
    let mut previous = 0;
    doc.regions
        .iter()
        .map(|r| {
            let fragment = if left { &r.ours } else { &r.theirs };
            // Prefer the shared context. A conflict can contain no lines
            // on one side, or repeat text already present earlier.
            let context = &working[previous..r.range.start];
            previous = r.range.end;
            let mut hint = start;
            if text[start..].starts_with(context) {
                hint += context.len();
            } else if let Some(line) = context.split_inclusive('\n').next_back()
                && let Some(at) = text[start..].find(line)
            {
                hint += at + line.len();
            }
            let offset = text[hint..].find(fragment).map_or(hint, |n| n + hint);
            start = if text[offset..].starts_with(fragment) {
                offset + fragment.len()
            } else if text[offset..] == *fragment.trim_end_matches(['\r', '\n']) {
                text.len()
            } else {
                offset
            };
            offset..start
        })
        .collect()
}

fn mark(first: u32, end: u32, done: bool) -> EditorDecoration {
    let mut d = EditorDecoration::default();
    d.range = EditorRange::new(EditorPosition::new(first, 0), EditorPosition::new(end, 0));
    let mut gutter = EditorGutterMark::default();
    gutter.class = Some(
        if done {
            "bg-diff-added"
        } else {
            "bg-icon-warning"
        }
        .into(),
    );
    d.gutter = Some(gutter);
    d.line_class = Some(
        if done {
            "bg-diff-added/20"
        } else {
            "bg-diff-removed/15"
        }
        .into(),
    );
    d
}

type Handles = [ComponentRef<Editor>; 3];

#[derive(Clone, Copy)]
struct ScrollTargets(Stored<[Option<Points>; 3]>);

impl ScrollTargets {
    fn new() -> Self {
        Self(stored([None; 3]))
    }

    fn record(self, id: usize, offset: Points) {
        self.0.try_with(|slots| slots[id] = Some(offset));
    }

    fn clear(self, id: usize) {
        self.0.try_with(|slots| slots[id] = None);
    }

    fn absorb_programmatic(self, id: usize, y: Points, max_y: Points) -> bool {
        self.0
            .try_with(|slots| {
                let Some(expected) = slots[id] else {
                    return false;
                };
                let clamped = expected.min(max_y);
                if (y.0 - expected.0).abs() <= 0.5 {
                    slots[id] = if expected.0 > max_y.0 + 0.5 {
                        Some(max_y)
                    } else {
                        None
                    };
                    true
                } else if (y.0 - clamped.0).abs() <= 0.5 {
                    slots[id] = None;
                    true
                } else {
                    slots[id] = None;
                    false
                }
            })
            .unwrap_or(false)
    }
}

fn pane(
    doc: Arc<MergeDocument>,
    id: usize,
    refs: Handles,
    targets: ScrollTargets,
    language: SharedString,
) -> AnyElement {
    let title = match id {
        0 => format!(
            "{} · {}",
            nsh_core::t!("merge_view.your_version"),
            doc.current
        ),
        1 => nsh_core::t!("vcs.result"),
        _ if !doc.incoming.is_empty() => {
            format!("{} · {}", nsh_core::t!("merge_view.incoming"), doc.incoming)
        }
        _ => nsh_core::t!("merge_view.incoming"),
    };
    let side = if id == 0 {
        doc.ours.clone()
    } else {
        doc.theirs.clone()
    };
    let source = SharedString::from(side.unwrap_or_else(|| nsh_core::t!("vcs.absent")));
    let value = source.clone();
    let session = crate::projects::local::<Session>();
    let ranges = if id == 1 {
        Vec::new()
    } else {
        anchors(&doc, id == 0)
    };
    let bounds = ranges.clone();
    let folding_ranges = ranges.clone();
    let side_doc = doc.clone();
    let choose = move || {
        session.update(|s| s.accept(&side_doc, if id == 0 { Side::Left } else { Side::Right }))
    };
    let disable = move || session.with(|s| !s.can_choose());
    let mut frame = view().w_full().flex_1().min_h(px(0.)).flex_row();
    if id == 2 {
        frame = frame.child(inline::strip(&source, &ranges, doc.clone(), id, refs[id]));
    }
    let content = source.clone();
    let model = doc.clone();
    let folds = computed(move || {
        session.with(|s| {
            if id == 1 {
                inline::folds(&s.text, &s.spans)
            } else {
                inline::folds(&content, &folding_ranges)
            }
        })
    });
    let collapse = computed(move || session.with(|s| s.collapsed));
    effect(move || {
        let active = collapse.get();
        let next = if active { folds.get() } else { Vec::new() };
        if let Some(api) = refs[id].api::<EditorApi>() {
            api.set_folds(next);
        }
    });
    let copy = source.clone();
    frame = frame.child(
        editor()
            .test_id(&format!("git.merge.editor.{id}"))
            .component_ref(&refs[id])
            .h_full()
            .flex_1()
            .min_w(px(0.))
            .read_only(id != 1)
            .language(Some(language))
            .line_numbers(true)
            .folding(true)
            .fold_ranges(move || Some(folds.get()))
            .fixed_code_typography(12.5, 20.)
            .value(move || {
                Some(if id == 1 {
                    session.with(|s| SharedString::from(s.text.clone()))
                } else {
                    value.clone()
                })
            })
            .decorations(move || {
                session.with(|s| {
                    if id == 1 {
                        inline::decorate(&s.text, &s.spans, s, &model, id)
                    } else {
                        inline::decorate(&copy, &bounds, s, &model, id)
                    }
                })
            })
            .on_change(move |next: &SharedString| {
                if id == 1 {
                    session.update(|s| s.edit(next))
                }
            })
            .on_scroll(move |event: &nsh_base::editor::EditorEvent| {
                let nsh_base::editor::EditorEvent::Scroll(pt, content, viewport) = event else {
                    return;
                };
                let max_y = (content.height - viewport.height).max(px(0.0));
                if !session.with_untracked(|s| s.sync) {
                    targets.clear(id);
                    return;
                }
                if targets.absorb_programmatic(id, pt.y, max_y) {
                    return;
                }
                for (i, handle) in refs.iter().enumerate() {
                    if i != id
                        && let Some(api) = handle.api::<EditorApi>()
                    {
                        let mut offset = api.scroll_offset();
                        if offset.y != pt.y {
                            targets.clear(i);
                            offset.y = pt.y;
                            api.set_scroll_offset(offset);
                        }
                    }
                }
            }),
    );
    if id == 0 {
        frame = frame.child(inline::strip(&source, &ranges, doc, id, refs[id]));
    }
    crate::controls::merge::column(id, title, choose, disable)
        .child(frame)
        .into_element()
}

fn reveal_current(refs: Handles, targets: ScrollTargets) {
    let session = crate::projects::local::<Session>();
    let idx = session.with_untracked(|s| s.at);
    for (id, handle) in refs.into_iter().enumerate() {
        let Some(target) = session.with_untracked(|s| s.pane_line(id, idx)) else {
            continue;
        };
        let Some(api) = handle.api::<EditorApi>() else {
            continue;
        };
        let before = api.scroll_offset().y;
        api.reveal_position(EditorPosition::new(target, 0), true);
        let after = api.scroll_offset().y;
        if (after.0 - before.0).abs() > 0.5 {
            targets.record(id, after);
        }
    }
}

fn navigate(refs: Handles, targets: ScrollTargets, forward: bool) {
    let session = crate::projects::local::<Session>();
    if session.with_untracked(|s| s.prompt.is_some() || s.spans.len() < 2) {
        return;
    }
    session.update(|s| {
        let n = s.spans.len();
        s.at = (s.at + if forward { 1 } else { n - 1 }) % n;
    });
    reveal_current(refs, targets);
}

fn navigation_keys(refs: Handles, targets: ScrollTargets) {
    for (key, forward) in [("f7", true), ("shift+f7", false)] {
        nsh_core::element::on_key_with(
            key,
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| navigate(refs, targets, forward),
        );
    }
}

fn review_resolution(op: Operation) {
    if !writing() {
        store::git::show();
        run(op);
    }
}

fn confirmation(doc: Arc<MergeDocument>) -> AnyElement {
    let session = crate::projects::local::<Session>();
    let reset = session.with_untracked(|s| s.prompt == Some(Prompt::Reset));
    let prompt = if reset {
        "merge_view.reset_prompt"
    } else {
        "vcs.discard_prompt"
    };
    let confirm = if reset {
        "vcs.reset_result"
    } else {
        "vcs.discard_result"
    };
    crate::controls::modal_backdrop(
        tr(prompt),
        crate::controls::modal_shell(430.)
            .child(text(tr(prompt)).text_color(|| theme().foreground))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .justify_end()
                    .child(
                        secondary_button(tr(confirm), move || {
                            if reset {
                                session.update(|s| s.reset_result(&doc));
                            } else {
                                close_detail();
                            }
                        })
                        .test_id("git.merge.confirm"),
                    )
                    .child(primary_button(tr("vcs.continue_merge"), cancel)),
            ),
    )
    .into_element()
}

fn editor_view(path: String, doc: Arc<MergeDocument>) -> AnyElement {
    let refs = std::array::from_fn(|_| component_ref::<Editor>());
    editor_view_with(path, doc, refs)
}

fn editor_view_with(path: String, doc: Arc<MergeDocument>, refs: Handles) -> AnyElement {
    let session = crate::projects::local::<Session>();
    let targets = ScrollTargets::new();
    navigation_keys(refs, targets);
    let target = std::path::Path::new(&path);
    let lang = crate::highlighter::editor_language_name(
        target,
        open_deveco_core::LanguageId::from_path(target, &catalog()),
    );
    let nav = |forward: bool| {
        icon_button(
            if forward {
                Lucide::ArrowDown
            } else {
                Lucide::ArrowUp
            },
            tr(if forward {
                "vcs.next_hunk"
            } else {
                "vcs.prev_hunk"
            }),
            || false,
            move || navigate(refs, targets, forward),
        )
        .test_id(if forward {
            "git.merge.next"
        } else {
            "git.merge.prev"
        })
        .disabled(move || session.with(|s| s.spans.len() < 2))
    };
    let title = SharedString::from(path.clone());
    let both = doc.clone();
    let base = doc.clone();
    let base_available = doc.clone();
    let original = doc.clone();
    let no_blocks = move || session.with(|s| !s.can_choose());
    let simple = doc.clone();
    let available = doc.clone();
    let tools = view()
        .flex_row()
        .h(px(36.))
        .px_2()
        .w_full()
        .gap_1()
        .items_center()
        .child(nav(false))
        .child(nav(true))
        .child(
            text(move || {
                session.with(|s| {
                    if s.spans.is_empty() {
                        String::new()
                    } else {
                        format!("{} / {}", s.at + 1, s.spans.len())
                    }
                })
            })
            .text_size(px(12.))
            .text_color(|| theme().foreground),
        )
        .child(
            secondary_button(tr("vcs.both"), move || {
                session.update(|s| s.accept(&both, Side::Both))
            })
            .disabled(no_blocks),
        )
        .child(
            secondary_button(tr("vcs.base"), move || {
                session.update(|s| s.accept(&base, Side::Base))
            })
            .disabled(move || {
                session.with(|s| !s.can_choose() || base_available.regions[s.at].base.is_none())
            }),
        )
        .child(
            icon_button(
                Lucide::WandSparkles,
                tr("merge_view.simple"),
                || false,
                move || session.update(|s| s.resolve_simple(&simple)),
            )
            .disabled(move || {
                session.with(|s| !(0..s.spans.len()).any(|i| s.simple(&available, i).is_some()))
            }),
        )
        .child(icon_button(
            Lucide::Space,
            tr("merge_view.whitespace"),
            move || session.with(|s| s.whitespace),
            move || session.update(|s| s.whitespace = !s.whitespace),
        ))
        .child(icon_button(
            Lucide::Highlighter,
            tr("merge_view.words"),
            move || session.with(|s| !s.lines_only),
            move || session.update(|s| s.lines_only = !s.lines_only),
        ))
        .child(
            icon_button(
                Lucide::ChevronsDownUp,
                tr("merge_view.collapse"),
                move || session.with(|s| s.collapsed),
                move || {
                    session.update(|s| s.collapsed = !s.collapsed);
                    crate::projects::after_render(move || reveal_current(refs, targets));
                },
            )
            .test_id("git.merge.collapse"),
        )
        .child(
            icon_button(
                Lucide::Link,
                tr("vcs.sync_scroll"),
                move || session.with(|s| s.sync),
                move || session.update(|s| s.sync = !s.sync),
            )
            .test_id("git.merge.sync"),
        )
        .child(
            icon_button(
                Lucide::RotateCcw,
                tr("vcs.reset_result"),
                || false,
                move || {
                    session.update(|s| {
                        if s.dirty {
                            s.prompt = Some(Prompt::Reset);
                        } else {
                            s.reset_result(&original);
                        }
                    })
                },
            )
            .test_id("git.merge.reset"),
        )
        .child(view().flex_1())
        .child(
            text(move || {
                session.with(|s| {
                    format!(
                        "{} / {} {}",
                        s.resolved.iter().filter(|x| **x).count(),
                        s.resolved.len(),
                        nsh_core::t!("vcs.resolved")
                    )
                })
            })
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    let is_binary = doc.binary.is_some();
    let body = if let Some(b) = &doc.binary {
        binary::panes(b)
    } else {
        crate::controls::merge::panes(
            (0..3).map(|id| pane(doc.clone(), id, refs, targets, lang.into())),
        )
    };
    let all = |side: FileSide| {
        let source = doc.clone();
        let file = path.clone();
        let missing = match &source.binary {
            Some(b) => match side {
                FileSide::Yours => b.ours.is_none(),
                FileSide::Theirs => b.theirs.is_none(),
            },
            None => side.content(&source).is_none(),
        };
        let label = if missing {
            "vcs.delete_side"
        } else {
            match side {
                FileSide::Yours => "merge_view.accept_left",
                FileSide::Theirs => "merge_view.accept_right",
            }
        };
        secondary_button(tr(label), move || {
            review_resolution(side.resolution(file.clone(), source.clone()));
        })
        .disabled(writing)
    };
    let footer = view()
        .h(px(48.))
        .w_full()
        .flex_row()
        .gap_2()
        .px_3()
        .items_center()
        .bg(|| theme().sidebar)
        .child(all(FileSide::Yours))
        .child(all(FileSide::Theirs))
        .child(view().flex_1())
        .child(secondary_button(tr("modals.cancel"), cancel));
    let confirmation_doc = doc.clone();
    let footer = if is_binary {
        footer
    } else {
        footer.child(
            primary_button(tr("vcs.save_resolution"), move || {
                review_resolution(Operation::SaveResolution {
                    path: path.clone(),
                    original: doc.clone(),
                    result: MergeResult::Text(session.with_untracked(|s| s.text.clone())),
                })
            })
            .test_id("git.merge.save")
            .disabled(move || writing() || session.with(|s| s.resolved.contains(&false))),
        )
    };
    view()
        .relative()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::GitMerge,
            tr("vcs.merge_title"),
            Some(Box::new(move || title.clone())),
        ))
        .when(!is_binary, |v| v.child(tools))
        .child(body)
        .child(footer)
        .child(when(
            move || session.with(|s| s.prompt.is_some()),
            move || confirmation(confirmation_doc.clone()),
        ))
        .into_element()
}

#[derive(Default, Clone)]
struct List(bool);

pub(crate) use list::conflicts;

pub(crate) fn listing() -> bool {
    crate::projects::local::<List>().with(|s| s.0)
}
pub(super) fn show_conflicts() {
    crate::projects::local::<List>().set(List(true));
}

#[test]
fn choosing_a_side_preserves_manual_edits_and_other_regions() {
    let doc = MergeDocument {
        binary: None,
        current: "main".into(),
        incoming: "topic".into(),
        working: Some("prefix\nx\nmid\ny\nend\n".into()),
        ours: None,
        theirs: None,
        base: None,
        regions: vec![
            vcs::ConflictRegion {
                edits: Default::default(),
                range: 7..9,
                ours: "a\n".into(),
                theirs: "b\n".into(),
                base: Some("original\n".into()),
            },
            vcs::ConflictRegion {
                edits: Default::default(),
                range: 13..15,
                ours: "second\n".into(),
                theirs: "third\n".into(),
                base: Some("original\n".into()),
            },
        ],
    };
    let mut s = Session::new(&doc);
    assert_eq!(s.text, "prefix\noriginal\nmid\noriginal\nend\n");
    s.edit("📝\noriginal\nmid\noriginal\nend\n");
    s.accept(&doc, Side::Both);
    s.at = 1;
    s.accept(&doc, Side::Right);
    assert_eq!(s.text, "📝\na\nb\nmid\nthird\nend\n");
    assert_eq!(s.resolved, [true, true]);
    s.sync = false;
    s.whitespace = true;
    s.lines_only = true;
    s.collapsed = true;
    s.prompt = Some(Prompt::Reset);
    s.reset_result(&doc);
    assert!(s.collapsed && s.whitespace && s.lines_only && !s.sync);
    assert!(!s.dirty && s.prompt.is_none());
    assert_eq!(s.resolved, [false, false]);
    assert_eq!(s.text, "prefix\noriginal\nmid\noriginal\nend\n");
}

#[test]
fn editing_across_two_conflicts_keeps_the_third_unresolved() {
    let mut s = Session {
        text: "a\n-\nb\n-\nc\n".into(),
        spans: vec![0..2, 4..6, 8..10],
        resolved: vec![false; 3],
        ..Default::default()
    };
    s.edit("手动\n-\nc\n");
    assert_eq!(s.resolved, [true, true, false]);
    assert!(!s.can_choose());
    s.at = 2;
    assert!(s.can_choose());
    assert_eq!(&s.text[s.spans[2].clone()], "c\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn MergeNavigation() -> impl IntoElement {
        let session = crate::projects::local::<Session>();
        session.set(Session {
            spans: vec![0..2, 2..4, 4..6],
            text: "a\nb\nc\n".into(),
            ..Default::default()
        });
        navigation_keys(
            std::array::from_fn(|_| component_ref::<Editor>()),
            ScrollTargets::new(),
        );
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                session.with(|s| format!("Conflict {}", s.at + 1))
            }))
            .child(
                nsh_base::button()
                    .child(text("Request discard"))
                    .on_press(move || session.update(|s| s.prompt = Some(Prompt::Discard))),
            )
    }

    #[test]
    fn f7_and_shift_f7_cycle_until_discard_is_requested() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<MergeNavigation>(),
        ))
        .unwrap();
        app.wait_for("Conflict 1")?;
        app.press_key("f7")?;
        app.wait_for("Conflict 2")?;
        app.press_key("shift+f7")?;
        app.wait_for("Conflict 1")?;
        app.press_key("shift+f7")?;
        app.wait_for("Conflict 3")?;
        app.press("Request discard")?;
        app.press_key("f7")?;
        app.wait_for("Conflict 3")
    }

    #[test]
    fn reverting_manual_edits_restores_unresolved_state_until_explicitly_confirmed() {
        let doc = MergeDocument {
            binary: None,
            current: "main".into(),
            incoming: "topic".into(),
            working: Some("prefix\nx\nmid\ny\nend\n".into()),
            ours: Some("prefix\nbase\nmid\nours2\nend\n".into()),
            theirs: Some("prefix\ntheirs\nmid\ntheirs2\nend\n".into()),
            base: Some("prefix\nbase\nmid\nbase2\nend\n".into()),
            regions: vec![
                vcs::ConflictRegion {
                    edits: Default::default(),
                    range: 7..9,
                    ours: "base\n".into(),
                    theirs: "theirs\n".into(),
                    base: Some("base\n".into()),
                },
                vcs::ConflictRegion {
                    edits: Default::default(),
                    range: 13..15,
                    ours: "ours2\n".into(),
                    theirs: "theirs2\n".into(),
                    base: Some("base2\n".into()),
                },
            ],
        };
        let mut s = Session::new(&doc);
        assert_eq!(s.resolved, [false, false]);
        assert!(!s.dirty);

        // Editing inside hunk 0 resolves it manually, then deleting back restores unresolved.
        s.edit("prefix\nbxase\nmid\nbase2\nend\n");
        assert_eq!(s.resolved, [true, false]);
        assert!(s.dirty);
        assert_eq!(
            inline::decorate(&s.text, &s.spans, &s, &doc, 1)[0]
                .line_class
                .as_deref(),
            Some("bg-diff-added/20")
        );

        s.edit("prefix\nbase\nmid\nbase2\nend\n");
        assert_eq!(s.resolved, [false, false]);
        assert!(!s.dirty);
        assert_eq!(
            inline::decorate(&s.text, &s.spans, &s, &doc, 1)[0]
                .line_class
                .as_deref(),
            Some("bg-diff-removed/15")
        );

        // Explicit Base or Left matching base keeps resolved=true even without text diff.
        s.accept(&doc, Side::Base);
        assert_eq!(s.resolved, [true, false]);
        assert!(s.dirty);

        s.at = 1;
        s.edit("prefix\nbase\nmid\nbxase2\nend\n");
        assert_eq!(s.resolved, [true, true]);
        s.edit("prefix\nbase\nmid\nbase2\nend\n");
        assert_eq!(s.resolved, [true, false]);

        s.reset_result(&doc);
        s.accept(&doc, Side::Left);
        assert_eq!(s.text, "prefix\nbase\nmid\nbase2\nend\n");
        assert_eq!(s.resolved, [true, false]);
        assert!(s.dirty);

        // Undoing a cross-hunk manual edit back to the initial text restores both hunks.
        s.reset_result(&doc);
        s.edit("prefix\nend\n");
        assert_eq!(s.resolved, [true, true]);
        assert!(!s.can_choose());
        s.edit("prefix\nbase\nmid\nbase2\nend\n");
        assert_eq!(s.resolved, [false, false]);
        assert!(s.can_choose());
        assert!(!s.dirty);

        // Ignoring both sides marks resolved explicitly without modifying text.
        s.ignore(0, 0);
        assert_eq!(s.resolved, [false, false]);
        s.ignore(0, 1);
        assert_eq!(s.resolved, [true, false]);
    }

    #[component]
    fn MergeEditHarness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/work/merge-revert");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root],
            ready: true,
            ..Default::default()
        });
        let doc = Arc::new(vcs::MergeDocument {
            binary: None,
            current: "main".into(),
            incoming: "topic".into(),
            ours: Some("base\n".into()),
            theirs: Some("theirs\n".into()),
            base: Some("base\n".into()),
            working: Some("conflict\n".into()),
            regions: vec![vcs::ConflictRegion {
                edits: Default::default(),
                range: 0..9,
                ours: "base\n".into(),
                theirs: "theirs\n".into(),
                base: Some("base\n".into()),
            }],
        });
        load(&doc);
        editor_view("conflict.txt".into(), doc)
    }

    #[test]
    fn manual_edit_backspace_and_undo_revert_counts_inline_actions_and_save_until_explicit_base()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MergeEditHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1120.), px(680.));
        let mut app = nsh_testing::Headless::start(config).unwrap();

        app.wait_for("0 / 1 resolved")?;
        app.wait_for("id:merge-accept-0-0")?;
        app.wait_for("id:merge-accept-2-0")?;
        assert!(!app.screen().enabled("id:git.merge.save")?);

        // Typing inside the hunk temporarily resolves it; Backspace restores unresolved.
        app.type_text("id:git.merge.editor.1", "")?;
        app.press_key("cmd+up")?;
        app.press_key("right")?;
        app.press_key("x")?;
        app.wait_for("1 / 1 resolved")?;
        app.wait_for_gone("id:merge-accept-0-0", std::time::Duration::from_secs(1))?;
        assert!(app.screen().enabled("id:git.merge.save")?);

        app.press_key("backspace")?;
        app.wait_for("0 / 1 resolved")?;
        app.wait_for("id:merge-accept-0-0")?;
        app.wait_for("id:merge-accept-2-0")?;
        assert!(!app.screen().enabled("id:git.merge.save")?);

        // Typing again then Undoing via mod+z must also revert back to unresolved.
        app.press_key("y")?;
        app.wait_for("1 / 1 resolved")?;
        app.wait_for_gone("id:merge-accept-0-0", std::time::Duration::from_secs(1))?;
        assert!(app.screen().enabled("id:git.merge.save")?);

        app.press_key("mod+z")?;
        app.wait_for("0 / 1 resolved")?;
        app.wait_for("id:merge-accept-0-0")?;
        app.wait_for("id:merge-accept-2-0")?;
        assert!(!app.screen().enabled("id:git.merge.save")?);

        // Explicit Base adoption confirms the identical text as resolved.
        app.press("Base")?;
        app.wait_for("1 / 1 resolved")?;
        app.wait_for_gone("id:merge-accept-0-0", std::time::Duration::from_secs(1))?;
        assert!(app.screen().enabled("id:git.merge.save")?);

        // Reset, then explicitly accept Left when ours matches base text -> resolved.
        app.press("id:git.merge.reset")?;
        app.wait_for("id:git.merge.confirm")?;
        app.press("id:git.merge.confirm")?;
        app.wait_for("0 / 1 resolved")?;
        app.wait_for("id:merge-accept-0-0")?;
        assert!(!app.screen().enabled("id:git.merge.save")?);

        app.press("id:merge-accept-0-0")?;
        app.wait_for("1 / 1 resolved")?;
        app.wait_for_gone("id:merge-accept-0-0", std::time::Duration::from_secs(1))?;
        assert!(app.screen().enabled("id:git.merge.save")?);
        Ok(())
    }

    fn asymmetric_merge_doc() -> vcs::MergeDocument {
        let mut ours_hunk_0 = String::new();
        for i in 0..42 {
            ours_hunk_0.push_str(&format!("left_hunk_0_{i:02}\n"));
        }
        let mut theirs_hunk_0 = String::new();
        for i in 0..10 {
            theirs_hunk_0.push_str(&format!("right_hunk_0_{i:02}\n"));
        }
        let base_hunk_0 = "base_hunk_0_a\nbase_hunk_0_b\n";
        let ours_hunk_1 = "LEFT_HUNK_2\n";
        let theirs_hunk_1 = "RIGHT_HUNK_2\n";
        let base_hunk_1 = "BASE_HUNK_2\n";

        let header = "hdr_0\nhdr_1\n";
        let mut middle = String::new();
        for i in 0..40 {
            middle.push_str(&format!("ctx_{i:02}\n"));
        }
        let mut tail = String::new();
        for i in 0..25 {
            tail.push_str(&format!("tail_{i:02}\n"));
        }

        let marker_0 =
            format!("<<<<<<< main\n{ours_hunk_0}=======\n{theirs_hunk_0}>>>>>>> topic\n");
        let marker_1 =
            format!("<<<<<<< main\n{ours_hunk_1}=======\n{theirs_hunk_1}>>>>>>> topic\n");
        let r0_start = header.len();
        let r0_end = r0_start + marker_0.len();
        let r1_start = r0_end + middle.len();
        let r1_end = r1_start + marker_1.len();

        vcs::MergeDocument {
            binary: None,
            current: "main".into(),
            incoming: "topic".into(),
            ours: Some(format!("{header}{ours_hunk_0}{middle}{ours_hunk_1}{tail}")),
            theirs: Some(format!(
                "{header}{theirs_hunk_0}{middle}{theirs_hunk_1}{tail}"
            )),
            base: Some(format!("{header}{base_hunk_0}{middle}{base_hunk_1}{tail}")),
            working: Some(format!("{header}{marker_0}{middle}{marker_1}{tail}")),
            regions: vec![
                vcs::ConflictRegion {
                    edits: Default::default(),
                    range: r0_start..r0_end,
                    ours: ours_hunk_0,
                    theirs: theirs_hunk_0,
                    base: Some(base_hunk_0.into()),
                },
                vcs::ConflictRegion {
                    edits: Default::default(),
                    range: r1_start..r1_end,
                    ours: ours_hunk_1.into(),
                    theirs: theirs_hunk_1.into(),
                    base: Some(base_hunk_1.into()),
                },
            ],
        }
    }

    #[test]
    fn asymmetric_conflicts_resolve_distinct_per_pane_target_lines_and_follow_edits() {
        let doc = asymmetric_merge_doc();
        let mut s = Session::new(&doc);
        assert_eq!(s.pane_line(0, 0), Some(2));
        assert_eq!(s.pane_line(1, 0), Some(2));
        assert_eq!(s.pane_line(2, 0), Some(2));
        assert_eq!(s.pane_line(0, 1), Some(84));
        assert_eq!(s.pane_line(1, 1), Some(44));
        assert_eq!(s.pane_line(2, 1), Some(52));

        let edited = s.text.replacen(
            "base_hunk_0_a\n",
            "base_hunk_0_a\nextra_1\nextra_2\nextra_3\nextra_4\n",
            1,
        );
        s.edit(&edited);
        assert_eq!(s.pane_line(0, 1), Some(84));
        assert_eq!(s.pane_line(1, 1), Some(48));
        assert_eq!(s.pane_line(2, 1), Some(52));

        s.reset_result(&doc);
        assert_eq!(s.pane_line(1, 1), Some(44));

        let mut absent_left = doc;
        absent_left.ours = None;
        let absent = Session::new(&absent_left);
        assert_eq!(absent.pane_line(0, 1), Some(0));
        assert_eq!(absent.pane_line(1, 1), Some(44));
        assert_eq!(absent.pane_line(2, 1), Some(52));
    }

    #[component]
    fn AsymmetricMergeHarness() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = std::env::temp_dir().join("open-deveco-merge-nav");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root],
            ready: true,
            ..Default::default()
        });
        let doc = Arc::new(asymmetric_merge_doc());
        load(&doc);
        let refs = std::array::from_fn(|_| component_ref::<Editor>());
        let probe = signal(String::new());
        let coords = signal(String::new());
        let seq = stored(0usize);
        let snapshot = move || {
            let Some(l) = refs[0].api::<EditorApi>() else {
                return;
            };
            let Some(c) = refs[1].api::<EditorApi>() else {
                return;
            };
            let Some(r) = refs[2].api::<EditorApi>() else {
                return;
            };
            let (lv, cv, rv) = (l.visible_range(), c.visible_range(), r.visible_range());
            let (ly, cy, ry) = (
                l.scroll_offset().y.0.round() as i32,
                c.scroll_offset().y.0.round() as i32,
                r.scroll_offset().y.0.round() as i32,
            );
            let session = crate::projects::local::<Session>();
            let (at, sync, collapsed, lt, ct, rt) = session.with_untracked(|s| {
                (
                    s.at,
                    s.sync,
                    s.collapsed,
                    s.pane_line(0, s.at).unwrap_or_default(),
                    s.pane_line(1, s.at).unwrap_or_default(),
                    s.pane_line(2, s.at).unwrap_or_default(),
                )
            });
            let l_in = (lv.start.line..=lv.end.line).contains(&lt);
            let c_in = (cv.start.line..=cv.end.line).contains(&ct);
            let r_in = (rv.start.line..=rv.end.line).contains(&rt);
            let h2_off = !(lv.start.line..=lv.end.line).contains(&84)
                && !(cv.start.line..=cv.end.line).contains(&44)
                && !(rv.start.line..=rv.end.line).contains(&52);
            let distinct = ly != cy && cy != ry && ly != ry;
            let n = seq.with(|v| {
                *v += 1;
                *v
            });
            coords.set(format!(
                "l={}..{} c={}..{} r={}..{} y={ly}/{cy}/{ry}",
                lv.start.line, lv.end.line, cv.start.line, cv.end.line, rv.start.line, rv.end.line
            ));
            probe.set(format!(
                "#{n} at={at} sync={sync} collapsed={collapsed} targets={lt}/{ct}/{rt} in={l_in}/{c_in}/{r_in} distinct={distinct} h2off={h2_off}"
            ));
        };
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(
                        crate::controls::secondary_button("Snapshot Scroll", snapshot)
                            .test_id("git.merge.test.snapshot"),
                    )
                    .child(text(move || probe.get()).test_id("git.merge.test.probe"))
                    .child(text(move || coords.get())),
            )
            .child(view().flex_1().min_h(px(0.)).child(editor_view_with(
                "conflict.txt".into(),
                doc,
                refs,
            )))
    }

    fn verify_asymmetric_merge_navigation(
        scheme: nsh_core::platform::ColorScheme,
    ) -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AsymmetricMergeHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.color_scheme = scheme;
        config.viewport = Size::new(px(1120.), px(420.));
        let mut app = nsh_testing::Headless::start(config).unwrap();

        app.wait_for("1 / 2")?;
        app.wait_for("id:git.merge.editor.0 >> left_hunk_0_00")?;
        app.wait_for("id:git.merge.editor.1 >> base_hunk_0_a")?;
        app.wait_for("id:git.merge.editor.2 >> right_hunk_0_00")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#1 at=0 sync=true collapsed=false targets=2/2/2 in=true/true/true distinct=false h2off=true")?;

        // Even with synchronized scrolling enabled (default), jumping to hunk 2 centers each pane
        // at its own conflict line without cross-pane scroll feedback clobbering Left.
        app.press_key("f7")?;
        app.wait_for("2 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for(
            "#2 at=1 sync=true collapsed=false targets=84/44/52 in=true/true/true distinct=true h2off=false",
        )?;

        // Turn synchronized scrolling OFF to isolate each pane and verify Shift+F7 and Next/Prev.
        app.press("id:git.merge.sync")?;
        app.press_key("shift+f7")?;
        app.wait_for("1 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#3 at=0 sync=false collapsed=false targets=2/2/2 in=true/true/true distinct=false h2off=true")?;

        app.press("id:git.merge.next")?;
        app.wait_for("2 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for(
            "#4 at=1 sync=false collapsed=false targets=84/44/52 in=true/true/true distinct=true h2off=false",
        )?;

        app.press("id:git.merge.prev")?;
        app.wait_for("1 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#5 at=0 sync=false collapsed=false targets=2/2/2 in=true/true/true distinct=false h2off=true")?;

        // Insert 12 extra lines inside Center hunk 0 manually (44 -> 56, distinct from Right 52 and Left 84),
        // then verify navigation updates Center's target while Left and Right still hit lines 84 and 52.
        app.type_text("id:git.merge.editor.1", "")?;
        app.press_key("cmd+up")?;
        app.press_key("down")?;
        app.press_key("down")?;
        for _ in 0..12 {
            app.press_key("enter")?;
        }
        app.wait_for("1 / 2 resolved")?;
        app.press("id:git.merge.next")?;
        app.wait_for("2 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for(
            "#6 at=1 sync=false collapsed=false targets=84/56/52 in=true/true/true distinct=true h2off=false",
        )?;

        // Toggle context collapse on and verify both conflicts stay revealed across all three panes.
        app.press("id:git.merge.collapse")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#7 at=1 sync=false collapsed=true targets=84/56/52 in=true/true/true distinct=true h2off=false")?;

        app.press_key("shift+f7")?;
        app.wait_for("1 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#8 at=0 sync=false collapsed=true targets=2/2/2 in=true/true/true distinct=false h2off=true")?;

        app.press_key("f7")?;
        app.wait_for("2 / 2")?;
        app.press("id:git.merge.test.snapshot")?;
        app.wait_for("#9 at=1 sync=false collapsed=true targets=84/56/52 in=true/true/true distinct=true h2off=false")?;
        Ok(())
    }

    #[test]
    fn asymmetric_f7_and_toolbar_navigation_scrolls_each_pane_to_its_conflict_line_across_themes()
    -> Result<(), String> {
        verify_asymmetric_merge_navigation(nsh_core::platform::ColorScheme::Light)?;
        verify_asymmetric_merge_navigation(nsh_core::platform::ColorScheme::Dark)
    }
}
