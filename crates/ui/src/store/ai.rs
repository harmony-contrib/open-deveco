mod edit;
pub(crate) use edit::{Part, Snapshot, parts};

use super::*;
use crate::plugins::{EditorTarget, byte_at};
use nsh_base::editor::EditorInlineCompletionRequest;
use open_deveco_core::ai::{AiContext, AiRequest, Task};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Default, Clone)]
pub(crate) struct Turn {
    pub prompt: String,
    pub reply: String,
    pub complete: bool,
    pub snapshot: Option<Snapshot>,
    pub whole: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Context {
    #[default]
    None,
    Selection,
    File,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Chat,
    History,
    Agents,
    Model,
    Tools,
    Rules,
}

struct Pending {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<String, String>>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}

#[derive(Default, Clone)]
pub(crate) struct Chat {
    pub generation: u64,
    pub page: Page,
    pub history: Vec<Vec<Turn>>,
    pub turns: Vec<Turn>,
    pub prompt: String,
    pub task: Task,
    pub context: Context,
    pub diagnostic: Option<Diagnostic>,
    pub thinking: bool,
    pub error: String,
    pub tool_result: String,
    pub inline: bool,
    pending: Option<std::rc::Rc<Pending>>,
    suggestion: Option<Arc<AtomicBool>>,
}

pub(crate) fn chat() -> Signal<Chat> {
    crate::projects::local::<Chat>()
}
pub(crate) fn reset() {
    chat().update(|c| {
        if let Some(cancel) = c.suggestion.take() {
            cancel.store(true, Ordering::Release)
        }
        *c = Chat::default();
    })
}
pub(crate) fn configured(clear: bool, inline: bool) {
    dismiss_inline();
    chat().update(|c| {
        let generation = c.generation.wrapping_add(1);
        c.suggestion = None;
        if clear {
            *c = Chat::default()
        }
        c.pending = None;
        c.error.clear();
        c.inline = inline;
        c.page = Page::Chat;
        c.generation = generation;
    })
}
pub(crate) fn busy() -> bool {
    chat().with(|s| s.pending.is_some())
}
pub(crate) fn stop() {
    chat().update(|c| c.pending = None)
}
pub(crate) fn page(next: Page) {
    chat().update(|c| c.page = next)
}
pub(crate) fn new_chat(index: Option<usize>) {
    chat().update(|c| {
        let generation = c.generation;
        let inline = c.inline;
        let mut history = std::mem::take(&mut c.history);
        let turns = index.map(|i| history.remove(i)).unwrap_or_default();
        if !c.turns.is_empty() {
            let mut old = std::mem::take(&mut c.turns);
            for turn in &mut old {
                turn.snapshot = None
            }
            history.insert(0, old);
            history.truncate(15);
        }
        *c = Chat {
            generation,
            history,
            turns,
            inline,
            suggestion: c.suggestion.take(),
            ..Default::default()
        };
    });
}

pub(crate) fn prepare(task: Task, diagnostic: Option<Diagnostic>) {
    chat().update(|s| {
        s.task = task;
        s.page = Page::Chat;
        s.context = if diagnostic.is_some() {
            Context::File
        } else {
            Context::Selection
        };
        s.diagnostic = diagnostic;
        s.error.clear();
    });
    state().update(|s| {
        s.active_right_tab = RightPanelTab::Assistant;
        s.show_right_panel = true;
    });
}

pub(crate) fn task_key(task: Task) -> &'static str {
    match task {
        Task::Ask => "ai.ask",
        Task::Edit => "ai.act",
        Task::Fix => "ai.fix",
        Task::Explain => "ai.explain",
        Task::Tests => "ai.tests",
        Task::Component => "ai.component",
        Task::Complete => "ai.inline",
    }
}
pub(crate) fn error(msg: impl ToString) {
    chat().update(|c| c.error = msg.to_string())
}

pub(crate) fn send() {
    let Some(service) = app_services().ai else {
        return;
    };
    if busy() {
        return;
    }
    let Ok(service) = service.provider() else {
        page(Page::Model);
        return;
    };
    let (mut req, context, diagnostic) = chat().with_untracked(|s| {
        let prompt = if s.prompt.trim().is_empty() && s.task != Task::Ask {
            nsh_core::t!(task_key(s.task)).to_string()
        } else {
            s.prompt.trim().to_owned()
        };
        (
            AiRequest {
                task: s.task,
                prompt,
                thinking: s.thinking,
                context: AiContext {
                    tool_result: s.tool_result.clone(),
                    ..Default::default()
                },
                history: s
                    .turns
                    .iter()
                    .rev()
                    .take(8)
                    .rev()
                    .filter(|t| t.complete)
                    .map(|t| (t.prompt.clone(), t.reply.clone()))
                    .collect(),
            },
            s.context,
            s.diagnostic.clone(),
        )
    });
    if req.prompt.is_empty() {
        return;
    }
    let snapshot = Snapshot::capture(diagnostic.is_some());
    if context != Context::None {
        let Some(s) = &snapshot else {
            error(nsh_core::t!("ai.no_source"));
            return;
        };
        if let Some(d) = diagnostic.as_ref() {
            if active_file_index()
                .and_then(plugin_file)
                .is_none_or(|f| f.full_path != d.file)
            {
                error(nsh_core::t!("ai.stale"));
                return;
            }
            req.context.diagnostic = format!(
                "{}:{} {} {}",
                d.line,
                d.column,
                d.code.as_deref().unwrap_or_default(),
                d.message
            );
        }
        req.context.file_name = s.name.clone();
        req.context.code = if context == Context::File {
            s.original.to_string()
        } else {
            s.selection.clone()
        };
        if req.context.code.is_empty() {
            error(nsh_core::t!("ai.no_source"));
            return;
        }
        req.context.sdk = state().with_untracked(|s| {
            s.project
                .products
                .iter()
                .find(|p| p.name == configurations::active(s).product_name)
                .and_then(|p| p.compile_sdk_version.clone())
                .unwrap_or_default()
        });
    }
    let (tx, rx) = mpsc::sync_channel(512);
    let cancel = Arc::new(AtomicBool::new(false));
    chat().update(|s| {
        s.turns.push(Turn {
            prompt: req.prompt.clone(),
            snapshot,
            whole: context == Context::File,
            ..Default::default()
        });
        s.pending = Some(std::rc::Rc::new(Pending {
            rx,
            cancel: cancel.clone(),
        }));
        s.error.clear();
        s.prompt.clear();
        s.tool_result.clear();
        s.diagnostic = None;
        s.context = Context::None;
    });
    std::thread::spawn(move || {
        let result = service.stream(&req, &cancel, &mut |s| {
            let _ = tx.send(Ok(s.to_owned()));
        });
        let _ = tx.send(result.map(|_| String::new()).map_err(|e| e.to_string()));
    });
}

pub(super) fn poll() {
    let mut delta = String::new();
    let mut done = None;
    chat().with_untracked(|c| {
        if let Some(p) = &c.pending {
            for _ in 0..512 {
                match p.rx.try_recv() {
                    Ok(Ok(s)) if !s.is_empty() => delta.push_str(&s),
                    Ok(result) => {
                        done = Some(result);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = Some(Err(nsh_core::t!("ai.stopped")));
                        break;
                    }
                }
            }
        }
    });
    if delta.is_empty() && done.is_none() {
        return;
    }
    chat().update(|c| {
        if let Some(turn) = c.turns.last_mut() {
            turn.reply.push_str(&delta);
            if let Some(result) = done {
                turn.complete = result.is_ok();
                if let Err(e) = result {
                    c.error = e
                }
                c.pending = None;
            }
        }
    });
}

// Escape also cancels a request during the debounce or before ghost text arrives.
pub(crate) fn dismiss_inline() {
    if !chat().with_untracked(|s| s.inline) {
        return;
    }
    if let Some((_, api)) = EditorTarget::Primary.api() {
        api.hide_inline_completion();
    }
    chat().with_untracked(|s| {
        if let Some(cancel) = &s.suggestion {
            cancel.store(true, Ordering::Release)
        }
    });
}

pub(crate) fn inline(req: &EditorInlineCompletionRequest) {
    if !chat().with_untracked(|s| s.inline) {
        return;
    }
    let Some(service) = app_services().ai else {
        return;
    };
    let Ok(service) = service.provider() else {
        return;
    };
    let target = EditorTarget::Primary;
    let Some((revision, api)) = target.api() else {
        return;
    };
    let Some(file) = active_file_index().and_then(plugin_file) else {
        return;
    };
    if !matches!(file.language, LanguageId::ArkTs | LanguageId::TypeScript)
        || !crate::plugins::source_open()
    {
        return;
    }
    let source = api.value();
    let Some(offset) = byte_at(&source, req.position) else {
        return;
    };
    let prefix = &source[..offset];
    let start = prefix.ceil_char_boundary(prefix.len().saturating_sub(8192));
    let request = AiRequest {
        task: Task::Complete,
        context: AiContext {
            file_name: file.display_name.to_string(),
            code: prefix[start..].to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    chat().update(|s| {
        if let Some(old) = s.suggestion.replace(cancel.clone()) {
            old.store(true, Ordering::Release)
        }
    });
    let id = req.id;
    let worker = cancel.clone();
    spawn(async move {
        let answer = blocking(move || {
            let mut text = String::new();
            service
                .stream(&request, &worker, &mut |s| text.push_str(s))
                .map(|_| text)
        })
        .await;
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if let Some((current, api)) = target.api()
            && current == revision
            && chat().with_untracked(|c| c.inline)
        {
            match answer {
                Ok(Ok(text)) => api.present_inline_completion(id, text),
                Ok(Err(e)) => error(e),
                Err(e) => error(e),
            }
        }
    });
}
