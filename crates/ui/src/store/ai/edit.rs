//! AI suggestions are anchored to a document and a byte range, not a cursor
//! revision. No writer is invoked until the user accepts or creates a file.
mod changes;
mod inline;
#[cfg(test)]
mod tests;
pub(crate) use inline::{blocks, render};

use crate::{
    plugins::{EditorTarget, byte_at, source_open},
    services::app_services,
    store,
};
use changes::{Alignment, Document, Hunk, advance, hunks};
use nsh_base::editor::{EditorApi, EditorEdit, EditorRange};
use nsh_core::prelude::*;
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
    path: PathBuf,
    range: Range<usize>,
    anchor_line: u32,
}

fn visible(target: EditorTarget) -> bool {
    (target == EditorTarget::Split || source_open())
        && !crate::plugins::vcs::diff_tabs::visible(target == EditorTarget::Split)
}

impl Snapshot {
    pub(super) fn capture(primary: bool) -> Option<Self> {
        let target = if !primary && store::split_focused() {
            EditorTarget::Split
        } else {
            EditorTarget::Primary
        };
        if !visible(target) {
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

    fn split(&self) -> bool {
        self.target == EditorTarget::Split
    }

    fn current(&self) -> Option<(Rc<EditorApi>, SharedString)> {
        if !visible(self.target)
            || store::pane_path(self.split()).as_ref() != Some(&self.path)
            || store::format::locked(self.split() != store::split_focused())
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
        session().update(|s| s.start(self.clone(), hunks));
        api.focus();
        api.reveal_position(point, true);
    }
}

pub(crate) fn insert(code: &str) {
    let Some((api, _)) = Snapshot::capture(false).and_then(|s| s.current()) else {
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
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone, Default)]
struct Session {
    id: u64,
    snapshot: Option<Snapshot>,
    hunks: Vec<Hunk>,
    prompt: String,
    pending: Option<Rc<Job>>,
    error: String,
}

impl Session {
    fn clear(&mut self) {
        *self = Self {
            id: self.id.wrapping_add(1),
            ..Default::default()
        };
    }
    fn start(&mut self, snapshot: Snapshot, hunks: Vec<Hunk>) {
        self.clear();
        self.snapshot = Some(snapshot);
        self.hunks = hunks;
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
    let Some(snapshot) = Snapshot::capture(false) else {
        return;
    };
    super::dismiss_inline();
    if let Some((_, api)) = snapshot.target.api() {
        api.reveal_position(
            Document::new(&snapshot.original).position(snapshot.range.start),
            true,
        );
    }
    session().update(|s| s.start(snapshot, Vec::new()));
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
    if visible(snapshot.target)
        && store::pane_path(snapshot.split()).as_ref() == Some(&snapshot.path)
    {
        snapshot.target.focused();
        snapshot.target.focus_source();
    }
}

fn submit(id: u64) {
    let Some((snapshot, prompt)) = session().with_untracked(|s| {
        if s.id != id || s.pending.is_some() || !s.hunks.is_empty() || s.prompt.trim().is_empty() {
            return None;
        }
        Some((s.snapshot.clone()?, s.prompt.trim().to_owned()))
    }) else {
        return;
    };
    let Some((_, current)) = snapshot.current() else {
        return fail(nsh_core::t!("ai.stale"));
    };
    if Alignment::new(&snapshot.original, &current)
        .locate(&snapshot.range)
        .is_none()
    {
        return fail(nsh_core::t!("ai.stale"));
    }
    let Some(service) = app_services().ai else {
        return fail(nsh_core::t!("ai.unavailable"));
    };
    if !service.settings().enabled {
        fail(nsh_core::t!("ai.off"));
        store::state().update(|s| s.open_tool(store::RightPanelTab::Assistant));
        super::page(super::Page::Model);
        return;
    }
    let provider = match service.provider() {
        Ok(provider) => provider,
        Err(error) => return fail(error.to_string()),
    };
    let request = AiRequest {
        prompt,
        task: Task::Edit,
        context: AiContext {
            file_name: snapshot.name,
            code: snapshot.selection,
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, result) = mpsc::channel();
    session().update(|s| {
        s.error.clear();
        s.pending = Some(Rc::new(Job {
            result,
            cancel: cancel.clone(),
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

fn fail(error: String) {
    session().update(|s| s.error = error);
}

pub(super) fn poll() {
    let Some(result) = session().with_untracked(|s| match s.pending.as_ref()?.result.try_recv() {
        Ok(result) => Some(result),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => Some(Err(nsh_core::t!("ai.stopped"))),
    }) else {
        return;
    };
    session().update(|s| {
        s.pending = None;
        let Some(snapshot) = &s.snapshot else { return };
        let reply = match result {
            Ok(reply) => reply,
            Err(e) => {
                s.error = e;
                return;
            }
        };
        let mut snippets = parts(&reply).into_iter().filter_map(|part| match part {
            Part::Code { value, .. } => Some(value),
            _ => None,
        });
        let (Some(code), None) = (snippets.next(), snippets.next()) else {
            s.error = nsh_core::t!("ai.expected_code");
            return;
        };
        s.hunks = snapshot.proposal(code, false);
        if s.hunks.is_empty() {
            s.error = nsh_core::t!("ai.unchanged");
        } else {
            s.id = s.id.wrapping_add(1);
        }
    });
}

fn decide(id: u64, index: Option<usize>, accept: bool) {
    let state = session();
    let Some((snapshot, hunks)) = state.with_untracked(|s| {
        if s.id != id || s.hunks.is_empty() || index.is_some_and(|i| i >= s.hunks.len()) {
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
        let edits = hunks
            .iter()
            .enumerate()
            .filter(|(i, _)| index.is_none_or(|j| j == *i))
            .map(|(_, h)| {
                Some(EditorEdit::new(
                    doc.range(live.locate(&h.range)?),
                    h.text.to_string(),
                ))
            })
            .collect::<Option<Vec<_>>>();
        let Some(edits) = edits else {
            return fail(nsh_core::t!("ai.stale"));
        };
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
        if accept && let Some(snapshot) = s.snapshot.as_mut() {
            advance(&mut snapshot.original, &mut s.hunks, hunk);
        }
        s.error.clear();
        s.id = s.id.wrapping_add(1);
    });
}

#[derive(PartialEq, Debug)]
pub(crate) enum Part<'a> {
    Text(&'a str),
    Code { language: &'a str, value: &'a str },
}

// An unterminated fence is explanatory text, never an actionable edit.
pub(crate) fn parts(mut reply: &str) -> Vec<Part<'_>> {
    let fence = "\u{60}\u{60}\u{60}";
    let mut result = Vec::new();
    while let Some((text, rest)) = reply.split_once(fence) {
        let Some((lang, content)) = rest.split_once('\n') else {
            break;
        };
        if lang.contains(fence) {
            break;
        }
        let Some((code, tail)) = content.split_once(fence) else {
            break;
        };
        if !text.trim().is_empty() {
            result.push(Part::Text(text.trim()));
        }
        if !code.trim().is_empty() {
            let value = code
                .strip_suffix("\r\n")
                .or_else(|| code.strip_suffix('\n'))
                .unwrap_or(code);
            result.push(Part::Code {
                language: lang.split_whitespace().next().unwrap_or_default(),
                value,
            });
        }
        reply = tail;
    }
    if !reply.trim().is_empty() {
        result.push(Part::Text(reply.trim()));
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
