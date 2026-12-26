//! AI suggestions are anchored to a document and a byte range, not a cursor
//! revision. No writer is invoked until the user accepts or creates a file.
mod changes;
mod inline;
#[cfg(test)]
mod tests;
pub(crate) use inline::{blocks, render};

use crate::{
    plugins::{EditorTarget, byte_at},
    services::app_services,
    store,
    store::GroupId,
};
use changes::{Alignment, Document, Hunk, advance, apply_hunks, hunks, map_range, parts_of};
use nsh_base::editor::{EditorApi, EditorEdit, EditorRange};
use nsh_core::prelude::*;
use open_deveco_core::Diagnostic;
use open_deveco_core::{
    ai::{AiContext, AiRequest, Task},
    source::{SourceChange, SourcePlan},
};
use std::{
    ops::Range,
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub name: String,
    pub original: SharedString,
    pub selection: String,
    target: EditorTarget,
    pub(super) path: PathBuf,
    range: Range<usize>,
    anchor_line: u32,
}

impl Snapshot {
    pub(super) fn capture() -> Option<Self> {
        let target = EditorTarget::active();
        if !target.visible() {
            return None;
        }
        let (_, api) = target.api()?;
        let file = store::plugin_file(target.index()?)?;
        let original = store::format::display(file.content?);
        let caret = *api.selections().last()?;
        if api.value() != original.as_str() {
            return None;
        }
        let start = caret.anchor.min(caret.head);
        let end = caret.anchor.max(caret.head);
        let first = byte_at(&original, start)?;
        let last = if start == end {
            first
        } else {
            byte_at(&original, end)?
        };
        let range = first..last;
        Some(Self {
            name: file.display_name.to_string(),
            selection: original[range.clone()].to_owned(),
            target,
            path: file.full_path,
            original,
            range,
            anchor_line: start.line,
        })
    }

    fn split(&self) -> GroupId {
        self.target.group()
    }

    fn current(&self) -> Option<(Rc<EditorApi>, SharedString)> {
        if !self.target.visible()
            || store::pane_path(self.split()).as_ref() != Some(&self.path)
            || store::format::locked(self.split())
        {
            return None;
        }
        let (_, api) = self.target.api()?;
        let source = store::format::display(store::pane_content(self.split()));
        (source.as_str() == api.value()).then_some((api, source))
    }

    fn proposal(&self, code: &str, whole: bool) -> Vec<Hunk> {
        let (before, base) = if whole {
            (self.original.as_str(), 0)
        } else {
            (self.selection.as_str(), self.range.start)
        };
        let mut code = code.replace("\r\n", "\n");
        // Markdown uses the final newline to close its fence. A selected
        // line ending must not disappear and join the next source line.
        if before.ends_with('\n') && !code.is_empty() && !code.ends_with('\n') {
            code.push('\n');
        }
        hunks(before, &code, base)
    }

    pub(crate) fn preview(&self, code: &str, whole: bool) {
        let Some((api, current)) = self.current() else {
            super::error(nsh_core::t!("ai.stale"));
            return;
        };
        let hunks = self.proposal(code, whole);
        let Some(first) = hunks.first() else {
            super::error(nsh_core::t!("ai.unchanged"));
            return;
        };
        let live = Alignment::new(&self.original, &current);
        let byte = live
            .locate(&first.range)
            .map_or(first.range.start.min(current.len()), |r| r.start);
        let point = Document::new(&current).position(current.floor_char_boundary(byte));
        store::focus_group(self.split());
        super::error("");
        session().update(|s| s.start(self.clone(), hunks, whole));
        api.focus();
        api.reveal_position(point, true);
    }
}

pub(crate) fn insert(code: &str) {
    let Some((api, _)) = Snapshot::capture().and_then(|s| s.current()) else {
        super::error(nsh_core::t!("ai.no_editor"));
        return;
    };
    if let Some(caret) = api.selections().last() {
        super::error("");
        api.edit(vec![EditorEdit::new(
            EditorRange::new(caret.head, caret.head),
            code.replace("\r\n", "\n"),
        )]);
        api.focus();
    }
}

fn destination(root: &Path, relative: &str) -> Option<PathBuf> {
    let value = relative.trim();
    let relative = Path::new(value);
    if root.as_os_str().is_empty()
        || value.ends_with('/')
        || value.contains(['\\', ':', '\0'])
        || relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        || !store::format::is_text(relative)
    {
        return None;
    }
    Some(root.join(relative))
}

pub(crate) fn create(root: &Path, relative: &str, code: &str) -> Result<(), String> {
    let path = destination(root, relative).ok_or_else(|| nsh_core::t!("inline.invalid_name"))?;
    if store::current_project_root() != root {
        return Err(nsh_core::t!("ai.stale"));
    }
    store::state().with_untracked(|s| store::source::check_writable(s, [path.as_path()]))?;
    let plan = SourcePlan {
        changes: vec![SourceChange {
            path: path.clone(),
            before: None,
            after: code.to_owned(),
        }],
        ..Default::default()
    };
    app_services()
        .project
        .apply_source_plan(root, &plan, false)
        .map_err(|e| e.to_string())?;
    store::refresh_workspace_tree();
    store::open_tab_by_path(&path);
    Ok(())
}

struct Job {
    result: mpsc::Receiver<Result<String, String>>,
    cancel: Arc<AtomicBool>,
    followup: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone)]
struct Session {
    id: u64,
    snapshot: Option<Snapshot>,
    hunks: Vec<Hunk>,
    prompt: String,
    further: String,
    pending: Option<Rc<Job>>,
    error: String,
    error_hunk: Option<usize>,
    selected: usize,
    whole: bool,
    target: Range<usize>,
    diagnostic: String,
    task: Task,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            id: 0,
            snapshot: None,
            hunks: Vec::new(),
            prompt: String::new(),
            further: String::new(),
            pending: None,
            error: String::new(),
            error_hunk: None,
            selected: 0,
            whole: false,
            target: 0..0,
            diagnostic: String::new(),
            task: Task::Edit,
        }
    }
}

impl Session {
    fn clear(&mut self) {
        *self = Self {
            id: self.id.wrapping_add(1),
            ..Default::default()
        };
    }
    fn set_error(&mut self, hunk: Option<usize>, message: impl Into<String>) {
        self.error = message.into();
        self.error_hunk = hunk;
    }
    fn clear_error(&mut self) {
        self.error.clear();
        self.error_hunk = None;
    }
    fn start(&mut self, snapshot: Snapshot, hunks: Vec<Hunk>, whole: bool) {
        let target = if whole {
            0..snapshot.original.len()
        } else {
            snapshot.range.clone()
        };
        self.clear();
        self.snapshot = Some(snapshot);
        self.hunks = hunks;
        self.whole = whole;
        self.target = target;
    }
}

fn session() -> Signal<Session> {
    crate::projects::local::<Session>()
}

pub(super) fn reset() {
    session().update(Session::clear);
}

pub(crate) fn begin() {
    if crate::modals::is_open() || !crate::editor::editing::writable() {
        return;
    }
    let Some(snapshot) = Snapshot::capture() else {
        return;
    };
    super::dismiss_inline();
    if let Some((_, api)) = snapshot.target.api() {
        api.reveal_position(
            Document::new(&snapshot.original).position(snapshot.range.start),
            true,
        );
    }
    session().update(|s| s.start(snapshot, Vec::new(), false));
}

pub(crate) fn fix_at_selection(diagnostic: Diagnostic, prompt: String) -> bool {
    if crate::modals::is_open() || !crate::editor::editing::writable() {
        return false;
    }
    let Some(snapshot) = Snapshot::capture() else {
        return false;
    };
    super::dismiss_inline();
    if let Some((_, api)) = snapshot.target.api() {
        api.reveal_position(
            Document::new(&snapshot.original).position(snapshot.range.start),
            true,
        );
    }
    let context = format!(
        "{}:{} {} {}",
        diagnostic.line,
        diagnostic.column,
        diagnostic.code.as_deref().unwrap_or_default(),
        diagnostic.message
    );
    session().update(|s| {
        s.start(snapshot, Vec::new(), false);
        s.prompt = prompt;
        s.diagnostic = context;
        s.task = Task::Fix;
    });
    let id = session().with_untracked(|s| s.id);
    submit(id);
    true
}

pub(crate) fn active(split: impl Into<GroupId>) -> bool {
    let split = split.into();
    session().with(|s| {
        s.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.split() == split
                && snapshot.target.visible()
                && store::pane_path(split).as_ref() == Some(&snapshot.path)
        })
    })
}

fn close(id: u64) {
    let Some(snapshot) = session().with_untracked(|s| {
        if s.id != id {
            return None;
        }
        s.snapshot.clone()
    }) else {
        return;
    };
    reset();
    if snapshot.target.visible()
        && store::pane_path(snapshot.split()).as_ref() == Some(&snapshot.path)
    {
        snapshot.target.focused();
        snapshot.target.focus_source();
    }
}

fn check_service() -> Result<Arc<dyn open_deveco_core::ai::AiProvider>, String> {
    let Some(service) = app_services().ai else {
        return Err(nsh_core::t!("ai.unavailable"));
    };
    let settings = service.settings();
    if !settings.enabled {
        store::state().update(|s| s.open_tool(store::RightPanelTab::Assistant));
        super::page(super::Page::Model);
        return Err(nsh_core::t!("ai.off"));
    }
    match service.provider() {
        Ok(provider) => Ok(provider),
        Err(error) => Err(if settings.enabled {
            error.to_string()
        } else {
            nsh_core::t!("ai.off")
        }),
    }
}

fn spawn_request(
    provider: Arc<dyn open_deveco_core::ai::AiProvider>,
    request: AiRequest,
    followup: bool,
) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, result) = mpsc::channel();
    session().update(|s| {
        s.clear_error();
        s.pending = Some(Rc::new(Job {
            result,
            cancel: cancel.clone(),
            followup,
        }));
    });
    std::thread::spawn(move || {
        let mut reply = String::new();
        let response = provider
            .stream(&request, &cancel, &mut |chunk| reply.push_str(chunk))
            .map(|_| reply)
            .map_err(|err| err.to_string());
        let _ = tx.send(response);
    });
}

fn submit(id: u64) {
    let Some((snapshot, prompt, task, diagnostic)) = session().with_untracked(|s| {
        if s.id != id || s.pending.is_some() || !s.hunks.is_empty() || s.prompt.trim().is_empty() {
            return None;
        }
        Some((
            s.snapshot.clone()?,
            s.prompt.trim().to_owned(),
            s.task,
            s.diagnostic.clone(),
        ))
    }) else {
        return;
    };
    let Some((_, current)) = snapshot.current() else {
        return fail(nsh_core::t!("ai.stale"));
    };
    let target = session().with_untracked(|s| s.target.clone());
    if Alignment::new(&snapshot.original, &current)
        .locate(&target)
        .is_none()
    {
        return fail(nsh_core::t!("ai.stale"));
    }
    let provider = match check_service() {
        Ok(provider) => provider,
        Err(error) => return fail(error),
    };
    let knowledge = super::knowledge::retrieve(&prompt);
    let request = AiRequest {
        prompt,
        task,
        context: AiContext {
            file_name: snapshot.name,
            code: snapshot.selection,
            diagnostic,
            knowledge,
            ..Default::default()
        },
        ..Default::default()
    };
    spawn_request(provider, request, false);
}

pub(crate) fn further_submit(id: u64) {
    let Some((snapshot, prompt, task)) = session().with_untracked(|s| {
        if s.id != id || s.pending.is_some() || s.hunks.is_empty() || s.further.trim().is_empty() {
            return None;
        }
        Some((s.snapshot.clone()?, s.further.trim().to_owned(), s.task))
    }) else {
        return;
    };
    let Some((_, current)) = snapshot.current() else {
        return fail(nsh_core::t!("ai.stale"));
    };
    if Alignment::new(&snapshot.original, &current)
        .locate(&session().with_untracked(|s| s.target.clone()))
        .is_none()
    {
        return fail_hunk(0, nsh_core::t!("ai.stale"));
    }
    let proposed = session().with_untracked(|s| apply_hunks(&snapshot.original, &s.hunks));
    let mapped = session().with_untracked(|s| map_range(&s.target, &s.hunks));
    let Some(code) = proposed.get(mapped.clone()).map(ToOwned::to_owned) else {
        return fail_hunk(0, nsh_core::t!("ai.stale"));
    };
    let provider = match check_service() {
        Ok(provider) => provider,
        Err(error) => return fail(error),
    };
    let knowledge = super::knowledge::retrieve(&prompt);
    let request = AiRequest {
        prompt,
        task,
        context: AiContext {
            file_name: snapshot.name,
            code,
            diagnostic: session().with_untracked(|s| s.diagnostic.clone()),
            knowledge,
            ..Default::default()
        },
        ..Default::default()
    };
    session().update(|s| s.further.clear());
    spawn_request(provider, request, true);
}

fn select_hunk(target_index: usize, expected_id: Option<u64>) {
    let state = session();
    state.update(|s| {
        if s.hunks.is_empty() || expected_id.is_some_and(|id| s.id != id) {
            return;
        }
        let last = s.hunks.len().saturating_sub(1);
        s.selected = target_index.min(last);
        s.id = s.id.wrapping_add(1);
    });
    let target = state.with_untracked(|s| {
        let snapshot = s.snapshot.clone()?;
        let hunk = s.hunks.get(s.selected)?;
        Some((snapshot, hunk.range.start))
    });
    if let Some((snapshot, byte)) = target
        && let Some((api, _)) = snapshot.current()
    {
        let current = store::format::display(store::pane_content(snapshot.split()));
        let byte = byte.min(current.len());
        api.reveal_position(
            Document::new(&current).position(current.floor_char_boundary(byte)),
            true,
        );
    }
}

pub(crate) fn step(delta: isize) {
    let Some(next) = session().with_untracked(|s| {
        if s.hunks.is_empty() {
            return None;
        }
        let last = s.hunks.len().saturating_sub(1);
        Some(if delta < 0 {
            s.selected.saturating_sub(delta.unsigned_abs())
        } else {
            s.selected.saturating_add(delta as usize).min(last)
        })
    }) else {
        return;
    };
    select_hunk(next, None);
}

pub(super) fn focus_hunk(id: u64, index: usize) {
    select_hunk(index, Some(id));
}

pub(crate) fn accept_selected() {
    let Some((id, index)) = session().with_untracked(|s| {
        if s.hunks.is_empty() || s.pending.is_some() {
            return None;
        }
        Some((s.id, s.selected.min(s.hunks.len() - 1)))
    }) else {
        return;
    };
    decide(id, Some(index), true);
}

pub(crate) fn cancel() {
    let id = session().with_untracked(|s| s.id);
    close(id);
}

fn fail(error: String) {
    session().update(|s| s.set_error(None, error));
}

fn fail_hunk(index: usize, error: String) {
    session().update(|s| s.set_error(Some(index), error));
}

pub(super) fn poll() {
    let Some((result, followup)) = session().with_untracked(|s| {
        let job = s.pending.as_ref()?;
        match job.result.try_recv() {
            Ok(result) => Some((result, job.followup)),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some((Err(nsh_core::t!("ai.stopped")), job.followup))
            }
        }
    }) else {
        return;
    };
    session().update(|s| {
        s.pending = None;
        let Some(snapshot) = s.snapshot.clone() else {
            return;
        };
        let reply = match result {
            Ok(reply) => reply,
            Err(e) => {
                s.set_error(None, e);
                return;
            }
        };
        let mut snippets = parts(&reply).into_iter().filter_map(|part| match part {
            Part::Code { value, .. } => Some(value),
            _ => None,
        });
        let (Some(code), None) = (snippets.next(), snippets.next()) else {
            s.set_error(None, nsh_core::t!("ai.expected_code"));
            return;
        };
        if followup {
            let proposed = apply_hunks(&snapshot.original, &s.hunks);
            let mapped = map_range(&s.target, &s.hunks);
            if mapped.end > proposed.len() || mapped.start > mapped.end {
                s.set_error(None, nsh_core::t!("ai.stale"));
                return;
            }
            let mut next = String::with_capacity(proposed.len() + code.len());
            next.push_str(&proposed[..mapped.start]);
            next.push_str(code);
            next.push_str(&proposed[mapped.end..]);
            s.hunks = hunks(&snapshot.original, &next, 0);
        } else {
            s.hunks = snapshot.proposal(code, s.whole);
        }
        if s.hunks.is_empty() {
            s.set_error(None, nsh_core::t!("ai.unchanged"));
            return;
        }
        s.selected = s.selected.min(s.hunks.len() - 1);
        s.clear_error();
        s.id = s.id.wrapping_add(1);
    });
}

fn decide(id: u64, index: Option<usize>, accept: bool) {
    let state = session();
    let Some((snapshot, hunks)) = state.with_untracked(|s| {
        if s.id != id
            || s.hunks.is_empty()
            || s.pending.is_some()
            || index.is_some_and(|i| i >= s.hunks.len())
        {
            return None;
        }
        Some((s.snapshot.clone()?, s.hunks.clone()))
    }) else {
        return;
    };
    if accept {
        let Some((api, current)) = snapshot.current() else {
            return fail(nsh_core::t!("ai.stale"));
        };
        let live = Alignment::new(&snapshot.original, &current);
        let doc = Document::new(&current);
        let mut edits = Vec::new();
        for (i, h) in hunks.iter().enumerate() {
            if !index.is_none_or(|j| j == i) {
                continue;
            }
            let Some(located) = live.locate(&h.range) else {
                if let Some(target) = index {
                    fail_hunk(target, nsh_core::t!("ai.stale"));
                }
                return;
            };
            edits.push(EditorEdit::new(doc.range(located), h.text.to_string()));
        }
        // Preflight every selected hunk before touching the buffer. Issuing
        // one edit batch preserves the editor's native undo transaction.
        snapshot.target.focused();
        api.edit(edits);
    }
    let Some(index) = index.filter(|_| hunks.len() > 1) else {
        return close(id);
    };
    state.update(|s| {
        if s.id != id {
            return;
        }
        let hunk = s.hunks.remove(index);
        if accept {
            let whole = s.whole;
            if let Some(snapshot) = s.snapshot.as_mut() {
                advance(&mut snapshot.original, &mut s.hunks, hunk.clone());
                s.target = if whole {
                    0..snapshot.original.len()
                } else {
                    map_range(&s.target, std::slice::from_ref(&hunk))
                };
            }
        }
        s.selected = s.selected.min(s.hunks.len().saturating_sub(1));
        s.clear_error();
        s.id = s.id.wrapping_add(1);
    });
}

pub(crate) fn decide_part(id: u64, index: usize, part_index: usize, accept: bool) {
    let Some((snapshot, hunks, whole)) = session().with_untracked(|s| {
        if s.id != id || s.pending.is_some() || s.hunks.is_empty() || index >= s.hunks.len() {
            return None;
        }
        Some((s.snapshot.clone()?, s.hunks.clone(), s.whole))
    }) else {
        return;
    };
    let parts = parts_of(&snapshot.original, &hunks[index]);
    let Some(part) = parts.get(part_index).cloned() else {
        return;
    };
    let proposed = apply_hunks(&snapshot.original, &hunks);
    if accept {
        let Some((api, current)) = snapshot.current() else {
            return fail(nsh_core::t!("ai.stale"));
        };
        let Some(located) = Alignment::new(&snapshot.original, &current).locate(&part.old) else {
            return fail_hunk(index, nsh_core::t!("ai.stale"));
        };
        let doc = Document::new(&current);
        let mut baseline = snapshot.original.to_string();
        baseline.replace_range(part.old.clone(), &part.text);
        let remaining = changes::hunks(&baseline, &proposed, 0);
        snapshot.target.focused();
        api.edit(vec![EditorEdit::new(
            doc.range(located),
            part.text.to_string(),
        )]);
        let state = session();
        if remaining.is_empty() {
            close(id);
            return;
        }
        let applied = Hunk {
            range: part.old,
            text: part.text,
        };
        state.update(|s| {
            if s.id != id {
                return;
            }
            let next_target = if whole {
                0..baseline.len()
            } else {
                map_range(&s.target, std::slice::from_ref(&applied))
            };
            if let Some(snapshot) = s.snapshot.as_mut() {
                snapshot.original = baseline.into();
            }
            s.target = next_target;
            s.hunks = remaining;
            s.selected = s.selected.min(s.hunks.len().saturating_sub(1));
            s.clear_error();
            s.id = s.id.wrapping_add(1);
        });
    } else {
        let shift: isize = hunks[..index]
            .iter()
            .map(|hunk| hunk.text.len() as isize - hunk.range.len() as isize)
            .sum();
        let hunk = &hunks[index];
        let base = hunk.range.start as isize + shift;
        if base < 0 {
            return fail_hunk(index, nsh_core::t!("ai.stale"));
        }
        let base = base as usize;
        let range = base + part.new.start..base + part.new.end;
        if range.end > proposed.len() || proposed.get(range.clone()) != Some(part.text.as_str()) {
            return fail_hunk(index, nsh_core::t!("ai.stale"));
        }
        let mut next = proposed;
        next.replace_range(range, &snapshot.original[part.old]);
        let remaining = changes::hunks(&snapshot.original, &next, 0);
        let state = session();
        if remaining.is_empty() {
            close(id);
            return;
        }
        state.update(|s| {
            if s.id != id {
                return;
            }
            s.hunks = remaining;
            s.selected = s.selected.min(s.hunks.len().saturating_sub(1));
            s.clear_error();
            s.id = s.id.wrapping_add(1);
        });
    }
}

#[derive(PartialEq, Debug)]
pub(crate) enum Part<'a> {
    Text(&'a str),
    Code { language: &'a str, value: &'a str },
}

struct LineSpan {
    start: usize,
    content_end: usize,
    next_start: usize,
}

fn next_line(text: &str, from: usize) -> Option<LineSpan> {
    if from >= text.len() {
        return None;
    }
    let rest = &text[from..];
    match rest.find('\n') {
        Some(rel) => {
            let nl = from + rel;
            let content_end = if nl > from && text.as_bytes()[nl - 1] == b'\r' {
                nl - 1
            } else {
                nl
            };
            Some(LineSpan {
                start: from,
                content_end,
                next_start: nl + 1,
            })
        }
        None => {
            let content_end = if rest.ends_with('\r') {
                text.len() - 1
            } else {
                text.len()
            };
            Some(LineSpan {
                start: from,
                content_end,
                next_start: text.len(),
            })
        }
    }
}

struct Fence<'a> {
    marker: u8,
    len: usize,
    language: &'a str,
}

fn parse_open_fence(line: &str) -> Option<Fence<'_>> {
    let bytes = line.as_bytes();
    let indent = bytes.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = *rest.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let len = rest.bytes().take_while(|&b| b == marker).count();
    if len < 3 {
        return None;
    }
    let info = &rest[len..];
    if marker == b'`' && info.contains('`') {
        return None;
    }
    Some(Fence {
        marker,
        len,
        language: info.split_whitespace().next().unwrap_or_default(),
    })
}

fn is_close_fence(line: &str, marker: u8, open_len: usize) -> bool {
    let bytes = line.as_bytes();
    let indent = bytes.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let len = rest.bytes().take_while(|&b| b == marker).count();
    if len < open_len {
        return false;
    }
    rest[len..].bytes().all(|b| b == b' ' || b == b'\t')
}

// An unterminated fence is explanatory text, never an actionable edit.
pub(crate) fn parts(reply: &str) -> Vec<Part<'_>> {
    let mut result = Vec::new();
    let mut text_start = 0;
    let mut cursor = 0;
    while let Some(line) = next_line(reply, cursor) {
        let Some(open) = parse_open_fence(&reply[line.start..line.content_end]) else {
            cursor = line.next_start;
            continue;
        };
        let code_start = line.next_start;
        let mut scan = code_start;
        let mut closed = None;
        while let Some(candidate) = next_line(reply, scan) {
            if is_close_fence(
                &reply[candidate.start..candidate.content_end],
                open.marker,
                open.len,
            ) {
                closed = Some((candidate.start, candidate.next_start));
                break;
            }
            scan = candidate.next_start;
        }
        let Some((code_end, after_close)) = closed else {
            break;
        };
        let text = reply[text_start..line.start].trim();
        if !text.is_empty() {
            result.push(Part::Text(text));
        }
        let code = &reply[code_start..code_end];
        if !code.trim().is_empty() {
            let value = code
                .strip_suffix("\r\n")
                .or_else(|| code.strip_suffix('\n'))
                .unwrap_or(code);
            result.push(Part::Code {
                language: open.language,
                value,
            });
        }
        text_start = after_close;
        cursor = after_close;
    }
    let tail = reply[text_start..].trim();
    if !tail.is_empty() {
        result.push(Part::Text(tail));
    }
    result
}

#[test]
fn only_complete_blocks_offer_edits_in_order() {
    let fence = "\u{60}\u{60}\u{60}";
    assert_eq!(
        parts(&format!(
            "Intro\n{fence}ets title=Index.ets\n  a\n{fence}\nNext\n{fence}ts\nb\n{fence}\n{fence}ets\nc"
        )),
        [
            Part::Text("Intro"),
            Part::Code {
                language: "ets",
                value: "  a"
            },
            Part::Text("Next"),
            Part::Code {
                language: "ts",
                value: "b"
            },
            Part::Text(&format!("{fence}ets\nc"))
        ]
    );
}

#[test]
fn fence_parser_preserves_embedded_backticks_outer_four_backticks_and_rejects_unclosed() {
    let code_with_backticks = concat!(
        "const literal = \"before ``` after\";\n",
        "/*\n",
        " * ```\n",
        "    ```\n",
        " */\n",
        "const after = 42;"
    );
    let reply = format!("Intro\n```ets\n{code_with_backticks}\n```\nOutro");
    assert_eq!(
        parts(&reply),
        [
            Part::Text("Intro"),
            Part::Code {
                language: "ets",
                value: code_with_backticks,
            },
            Part::Text("Outro"),
        ]
    );

    let nested_md = "```ets\nconst inner = 1;\n```";
    let four_tick = format!("````markdown\n{nested_md}\n````\nDone");
    assert_eq!(
        parts(&four_tick),
        [
            Part::Code {
                language: "markdown",
                value: nested_md,
            },
            Part::Text("Done"),
        ]
    );

    let tilde = "~~~ets\nconst tick = \"```\";\n~~~\n";
    assert_eq!(
        parts(tilde),
        [Part::Code {
            language: "ets",
            value: "const tick = \"```\";",
        }]
    );

    let unclosed = "Header\n```ets\nconst trap = \"```\";\nconst trailing = 1;";
    assert_eq!(parts(unclosed), [Part::Text(unclosed)]);

    let inline_backticks = "Use ```inline``` syntax.";
    assert_eq!(parts(inline_backticks), [Part::Text(inline_backticks)]);
}
