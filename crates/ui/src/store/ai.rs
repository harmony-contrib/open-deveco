pub(crate) mod agent;
pub(crate) mod edit;
mod fix;
pub(crate) mod history;
pub(crate) mod knowledge;
pub(crate) mod mentions;
pub(crate) mod question;
pub(crate) mod skills;
pub(crate) use edit::{Part, Snapshot, parts};

use super::*;
use crate::plugins::{EditorTarget, byte_at};
use nsh_base::editor::EditorInlineCompletionRequest;
use open_deveco_core::ai::{AiContext, AiRequest, AiSettings, AiUsage, Task};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

#[derive(Default, Clone)]
pub(crate) struct Turn {
    pub prompt: String,
    pub reply: String,
    pub usage: AiUsage,
    pub complete: bool,
    pub snapshot: Option<Snapshot>,
    pub whole: bool,
    pub calls: Vec<agent::Card>,
    pub attached: Vec<String>,
    pub slash_sections: Vec<open_deveco_core::PluginSlashCommandSection>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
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
    Skills,
    Rules,
    Prompts,
    Knowledge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub prompt: String,
    pub task: Task,
    pub context: Context,
    pub diagnostic: Option<Diagnostic>,
    pub attachments: Vec<mentions::Item>,
    pub tool_result: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecoverableDraft {
    pub draft: Draft,
    pub failed_attachment_id: Option<String>,
    pub reason: String,
}

#[derive(Clone)]
pub(super) struct StagedTurn {
    pub request_id: u64,
    pub draft: Draft,
    pub turn: Turn,
}

struct Pending {
    request_id: u64,
    cancel: Arc<AtomicBool>,
    rx: Receiver<agent::Event>,
    local: Option<agent::Local>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(local) = &self.local {
            local.stop()
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Chat {
    pub generation: u64,
    pub page: Page,
    pub history: history::History,
    pub turns: Vec<Turn>,
    pub prompt: String,
    pub task: Task,
    pub context: Context,
    pub diagnostic: Option<Diagnostic>,
    pub thinking: bool,
    pub agent: bool,
    pub consent: Option<agent::Consent>,
    pub attachments: Vec<mentions::Item>,
    pub error: String,
    pub failed_attachment_id: Option<String>,
    pub recoverable_draft: Option<RecoverableDraft>,
    pub tool_result: String,
    pub inline: bool,
    pub focus_consent: u64,
    staged: Option<StagedTurn>,
    pending: Option<std::rc::Rc<Pending>>,
    suggestion: Option<(EditorTarget, Arc<AtomicBool>)>,
}

fn abort_pending(c: &mut Chat) {
    c.staged = None;
    let pending = c.pending.take();
    if let Some(consent) = c.consent.take() {
        if let agent::Permit::Workspace(local_id) = consent.permit
            && let Some(local) = pending.as_ref().and_then(|p| p.local.as_ref())
        {
            local.decide(local_id, false);
        }
        consent.invalidate();
    }
    if let Some(pending) = pending {
        pending.cancel.store(true, Ordering::Release);
        if let Some(local) = &pending.local {
            local.stop();
        }
    }
}

pub(crate) fn chat() -> Signal<Chat> {
    crate::projects::local::<Chat>()
}
pub(crate) fn reset() {
    edit::reset();
    chat().update(|c| {
        abort_pending(c);
        if let Some((_, cancel)) = c.suggestion.take() {
            cancel.store(true, Ordering::Release)
        }
        *c = Chat::default();
    })
}
#[derive(Default, Clone)]
struct SettingsRevision(u64);

fn read_settings_revision() -> u64 {
    if try_global::<()>().is_some() {
        global::<SettingsRevision>().with(|r| r.0)
    } else {
        0
    }
}

pub(crate) fn sync_settings_revision() {
    if try_global::<()>().is_some() {
        global::<SettingsRevision>().update(|r| r.0 = r.0.wrapping_add(1));
    }
}

pub(crate) fn settings_revision() -> u64 {
    let ui_rev = read_settings_revision();
    ui_rev ^ app_services().ai.map_or(0, |s| s.revision())
}

/// Provider settings are shared across windows. Keep invalidation in the
/// surface globals so model switches and disables reach every open project.
pub(crate) fn settings() -> AiSettings {
    let _ = read_settings_revision();
    app_services().ai.map(|s| s.settings()).unwrap_or_default()
}

pub(crate) fn configured(clear: bool, inline: bool) {
    let enabled = app_services()
        .ai
        .is_some_and(|service| service.settings().enabled);
    dismiss_inline();
    if clear || !enabled {
        edit::reset();
    }
    chat().update(|c| {
        c.suggestion = None;
        // Do not carry a transcript, attachments or tool authorizations to
        // another provider. A model or instructions edit stays in this chat.
        if clear {
            abort_pending(c);
            let mut history = std::mem::take(&mut c.history);
            history.active = None;
            *c = Chat {
                history,
                page: c.page,
                generation: c.generation,
                ..Default::default()
            };
        }
        c.inline = enabled && inline;
    });
    crate::projects::other_windows(|| {
        dismiss_inline();
        if clear || !enabled {
            edit::reset();
        }
        chat().update(|c| {
            // Preserve each window's chat history, transcript, and tool approvals.
            if clear || !enabled {
                c.suggestion = None;
                c.error.clear();
            }
            if !enabled {
                c.inline = false;
            }
        });
    });
    sync_settings_revision();
}

pub(crate) fn active_history_id() -> Option<i64> {
    chat().with(|c| c.history.active)
}

pub(crate) fn can_send() -> bool {
    chat().with(|c| c.pending.is_none() && (c.task != Task::Ask || !c.prompt.trim().is_empty()))
}

pub(crate) fn busy() -> bool {
    chat().with(|s| s.pending.is_some())
}
fn is_composer_clean(c: &Chat, sent_task: Task) -> bool {
    c.prompt.is_empty()
        && c.attachments.is_empty()
        && c.diagnostic.is_none()
        && c.tool_result.is_empty()
        && c.context == Context::None
        && c.task == sent_task
}

fn apply_draft(c: &mut Chat, draft: Draft) {
    c.prompt = draft.prompt;
    c.task = draft.task;
    c.context = draft.context;
    c.diagnostic = draft.diagnostic;
    c.attachments = draft.attachments;
    c.tool_result = draft.tool_result;
}

fn handle_preflight_failure(c: &mut Chat, draft: Draft, failure: mentions::ResolveFailure) {
    let reason = if failure.cancelled {
        String::new()
    } else {
        failure.display_message()
    };
    let failed_id = if failure.cancelled {
        None
    } else {
        failure.item_id
    };
    if is_composer_clean(c, draft.task) {
        apply_draft(c, draft);
        c.failed_attachment_id = failed_id;
        c.recoverable_draft = None;
        c.error = reason;
    } else {
        c.failed_attachment_id = None;
        c.recoverable_draft = Some(RecoverableDraft {
            draft,
            failed_attachment_id: failed_id,
            reason: reason.clone(),
        });
        c.error = reason;
    }
}

pub(crate) fn preparing_attachments() -> bool {
    chat().with(|c| c.pending.is_some() && c.staged.is_some())
}

pub(crate) fn has_failed_attachment() -> bool {
    chat().with(|c| {
        c.failed_attachment_id
            .as_ref()
            .is_some_and(|id| c.attachments.iter().any(|entry| &entry.id == id))
    })
}

pub(crate) fn remove_failed_attachment() {
    chat().update(|c| {
        let Some(failed_id) = c.failed_attachment_id.take() else {
            return;
        };
        let before = c.attachments.len();
        c.attachments.retain(|entry| entry.id != failed_id);
        if c.attachments.len() != before {
            c.error.clear();
        }
    });
}

pub(crate) fn restore_draft() {
    chat().update(|c| {
        let Some(recovered) = c.recoverable_draft.take() else {
            return;
        };
        apply_draft(c, recovered.draft);
        c.failed_attachment_id = recovered.failed_attachment_id;
        c.error = recovered.reason;
    });
}

pub(crate) fn dismiss_recoverable_draft() {
    chat().update(|c| {
        c.recoverable_draft = None;
        c.error.clear();
    });
}

pub(crate) fn recoverable_draft_preview() -> SharedString {
    chat().with(|c| {
        let Some(recovered) = &c.recoverable_draft else {
            return SharedString::default();
        };
        let first_line = recovered
            .draft
            .prompt
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim();
        let prompt_snippet: String = if first_line.chars().count() > 64 {
            let head: String = first_line.chars().take(63).collect();
            format!("{head}…")
        } else {
            first_line.to_owned()
        };
        let attachments_count = recovered.draft.attachments.len();
        let summary = if c.error.is_empty() && !recovered.reason.is_empty() {
            if prompt_snippet.is_empty() {
                recovered.reason.clone()
            } else {
                format!("{prompt_snippet} — {}", recovered.reason)
            }
        } else if attachments_count > 0 && !prompt_snippet.is_empty() {
            format!("{prompt_snippet} ({attachments_count})")
        } else {
            prompt_snippet
        };
        SharedString::from(summary)
    })
}

pub(crate) fn stop() {
    let mut should_save = false;
    chat().update(|c| {
        let staged = c.staged.take();
        abort_pending(c);
        if let Some(staged) = staged {
            handle_preflight_failure(
                c,
                staged.draft,
                mentions::ResolveFailure::cancelled(String::new()),
            );
            return;
        }
        should_save = !c.turns.is_empty();
        if let Some(last) = c.turns.last_mut().and_then(|t| t.calls.last_mut())
            && last.status == "agent.running"
        {
            last.status = "ai.stopped";
        }
    });
    if should_save {
        history::save();
    }
}
pub(crate) fn page(next: Page) {
    if next == Page::History {
        history::load();
    }
    chat().update(|c| c.page = next)
}
pub(crate) fn view_consent() {
    chat().update(|c| {
        c.page = Page::Chat;
        if c.consent.is_some() {
            c.focus_consent = c.focus_consent.wrapping_add(1);
        }
    });
}
/// Open the assistant tool window on a specific page from a menu or shortcut.
pub(crate) fn open(next: Page) {
    state().update(|s| s.open_tool(RightPanelTab::Assistant));
    self::page(next);
}
pub(crate) fn new_chat(id: Option<i64>) {
    if id.is_some() && chat().with_untracked(|c| c.history.active == id) {
        page(Page::Chat);
        return;
    }
    history::save();
    chat().update(|c| {
        abort_pending(c);
        let mut history = std::mem::take(&mut c.history);
        let turns = history.restore(id);
        *c = Chat {
            generation: c.generation.wrapping_add(1),
            history,
            turns,
            inline: c.inline,
            suggestion: c.suggestion.take(),
            ..Default::default()
        };
    });
}

pub(crate) fn fix(diagnostic: Diagnostic) {
    fix::diagnostic(diagnostic);
}

pub(crate) fn configured_ready() -> bool {
    let settings = settings();
    settings.enabled
        && app_services()
            .ai
            .as_ref()
            .is_some_and(|service| service.provider().is_ok() && service.settings().enabled)
}

fn run_agent_task(
    prompt: &str,
    agreement_accepted: fn() -> bool,
    empty_key: &'static str,
    required_key: &'static str,
    not_configured_key: &'static str,
) -> bool {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        error(nsh_core::t!(empty_key));
        return false;
    }
    if !agreement_accepted() {
        error(nsh_core::t!(required_key));
        return false;
    }
    if !configured_ready() {
        error(nsh_core::t!(not_configured_key));
        return false;
    }
    if busy() {
        return false;
    }
    chat().update(|c| {
        c.agent = true;
        c.task = Task::Ask;
        c.context = Context::None;
        c.page = Page::Chat;
        c.prompt = prompt.to_owned();
        c.diagnostic = None;
        c.error.clear();
        c.tool_result.clear();
    });
    send();
    true
}

pub(crate) fn run_agent(prompt: &str) -> bool {
    run_agent_task(
        prompt,
        crate::store::application_agent::agreement_accepted,
        "application_agent.empty_prompt",
        "application_agent.agreement_required",
        "application_agent.not_configured",
    )
}

/// Run a left-sidebar Programming Agent task with its own first-use gate.
pub(crate) fn run_programming_agent(prompt: &str) -> bool {
    run_agent_task(
        prompt,
        crate::store::programming_agent::agreement_accepted,
        "programming_agent.empty_prompt",
        "programming_agent.agreement_required",
        "programming_agent.not_configured",
    )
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
    state().update(|s| s.open_tool(RightPanelTab::Assistant));
}

pub(crate) fn attach_tool_result(output: String) {
    chat().update(|s| {
        s.tool_result = output;
        s.page = Page::Chat;
        s.error.clear();
    });
}

pub(crate) fn clear_diagnostic() {
    chat().update(|s| {
        s.diagnostic = None;
        s.error.clear();
    });
}

pub(crate) fn clear_tool_result() {
    chat().update(|s| {
        s.tool_result.clear();
        s.error.clear();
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
        Task::UiGeneration => "ai.ui_generation",
        Task::Complete => "ai.inline",
    }
}
pub(crate) fn effective_task(c: &Chat) -> Task {
    mentions::command(&c.prompt).map_or(c.task, |(task, _)| task)
}

pub(crate) fn requires_source(task: Task) -> bool {
    matches!(task, Task::Explain | Task::Tests | Task::Fix)
}

pub(crate) fn has_explicit_context(c: &Chat) -> bool {
    c.context != Context::None || !c.attachments.is_empty() || !c.tool_result.is_empty()
}

pub(crate) fn active_file_name() -> Option<SharedString> {
    state().with(|st| {
        st.active_file_index
            .and_then(|idx| st.files.get(idx))
            .map(|f| f.display_name.clone())
    })
}

#[cfg(test)]
pub(crate) fn seed_scoped_chat_context(sdk: &str, diagnostic_message: &str) {
    let sdk = sdk.to_owned();
    let diagnostic_message = diagnostic_message.to_owned();
    state().update(|s| {
        s.project.root = std::path::PathBuf::from("/workspace/demo");
        for file in &mut s.files {
            file.full_path = s.project.root.join(&file.full_path);
        }
        let product_name = s.profiles.items[s.profiles.active].product_name.clone();
        s.project.products.push(open_deveco_core::ProductInfo {
            name: product_name,
            compile_sdk_version: Some(sdk),
            ..Default::default()
        });
        s.diagnostics.push(open_deveco_core::Diagnostic {
            file: s.project.root.join("other.ets"),
            line: 3,
            column: 1,
            severity: open_deveco_core::DiagnosticSeverity::Error,
            code: None,
            message: diagnostic_message,
            range: None,
        });
    });
}

#[cfg(test)]
pub(crate) fn seed_test_diagnostic(diagnostic: Diagnostic) {
    state().update(|s| s.diagnostics.push(diagnostic));
}

#[cfg(test)]
pub(crate) fn apply_mcp_draft_for_test() {
    let prepared = super::mcp::prepare().unwrap();
    super::mcp::apply(prepared).unwrap();
}

pub(crate) fn error(msg: impl ToString) {
    chat().update(|c| {
        c.error = msg.to_string();
        c.failed_attachment_id = None;
    })
}

pub(crate) fn send() {
    static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
    if !can_send() {
        return;
    }
    let (active, attachments, draft) = chat().with_untracked(|c| {
        (
            c.agent,
            c.attachments.clone(),
            Draft {
                prompt: c.prompt.clone(),
                task: c.task,
                context: c.context,
                diagnostic: c.diagnostic.clone(),
                attachments: c.attachments.clone(),
                tool_result: c.tool_result.clone(),
            },
        )
    });
    let (mut req, context, diagnostic) = chat().with_untracked(|s| {
        let (task, raw) = mentions::command(&s.prompt).unwrap_or((s.task, s.prompt.trim()));
        let prompt = if raw.is_empty() && task != Task::Ask {
            nsh_core::t!(task_key(task)).to_string()
        } else {
            raw.to_owned()
        };
        (
            AiRequest {
                task,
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
    if requires_source(req.task)
        && context == Context::None
        && attachments.is_empty()
        && req.context.tool_result.is_empty()
    {
        error(nsh_core::t!("ai.context_required"));
        return;
    }
    let Some(service) = app_services().ai else {
        error(nsh_core::t!("ai.unavailable"));
        return;
    };
    if let Some((spec, slash_args)) = mentions::plugin_command_call(&draft.prompt) {
        let (tx, rx) = mpsc::sync_channel(16);
        let cancel = Arc::new(AtomicBool::new(false));
        let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        let cancelled = nsh_core::t!("agent.cancelled");
        let turn = Turn {
            prompt: draft.prompt.clone(),
            snapshot: Snapshot::capture(),
            whole: context == Context::File,
            attached: attachments.iter().map(|a| a.title.clone()).collect(),
            ..Default::default()
        };
        chat().update(|s| {
            s.staged = None;
            s.turns.push(turn);
            s.pending = Some(std::rc::Rc::new(Pending {
                request_id,
                rx,
                local: None,
                cancel: cancel.clone(),
            }));
            if let Some(old) = s.consent.take() {
                old.invalidate();
            }
            s.attachments.clear();
            s.error.clear();
            s.failed_attachment_id = None;
            s.recoverable_draft = None;
            s.prompt.clear();
            s.tool_result.clear();
            s.diagnostic = None;
            s.context = Context::None;
        });
        history::save();
        let workspace_root = {
            let root = current_project_root();
            (!root.as_os_str().is_empty()).then_some(root)
        };
        let arg_tokens = shell_words::split(&slash_args)
            .unwrap_or_else(|_| slash_args.split_whitespace().map(str::to_owned).collect());
        std::thread::spawn(move || {
            if cancel.load(Ordering::Acquire) {
                let _ = tx.send(agent::Event::Done(Err(cancelled)));
                return;
            }
            match service.run_plugin_slash_command(
                &spec.plugin_id,
                &spec.name,
                &arg_tokens,
                workspace_root.as_deref(),
            ) {
                Ok(out) => {
                    if !out.text.is_empty() {
                        let _ = tx.send(agent::Event::Text(out.text));
                    }
                    if !out.sections.is_empty() {
                        let _ = tx.send(agent::Event::SlashSections(out.sections));
                    }
                    let _ = tx.send(agent::Event::Done(Ok(())));
                }
                Err(err) => {
                    let _ = tx.send(agent::Event::Done(Err(err.to_string())));
                }
            }
        });
        return;
    }
    let Ok(provider) = service.provider() else {
        let enabled = service.settings().enabled;
        sync_settings_revision();
        error(nsh_core::t!(if enabled {
            "ai.unavailable"
        } else {
            "ai.off"
        }));
        return;
    };
    let settings = service.settings();
    if !settings.enabled {
        sync_settings_revision();
        error(nsh_core::t!("ai.off"));
        return;
    }
    let service = provider;
    req.context.knowledge = knowledge::retrieve(&req.prompt);
    let snapshot = Snapshot::capture();
    if context != Context::None {
        let Some(s) = &snapshot else {
            error(nsh_core::t!("ai.no_source"));
            return;
        };
        if let Some(d) = diagnostic.as_ref() {
            if s.path != d.file {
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
    if let Some((item, tool)) = attachments
        .iter()
        .find_map(|item| mentions::blocked_mcp_tool(&item.source).map(|tool| (item, tool)))
    {
        let header = item.prompt_header();
        let message = format!("{} · {header}", mentions::permission_error_for_tool(tool));
        let item_id = item.id.clone();
        chat().update(|c| {
            c.error = message;
            c.failed_attachment_id = Some(item_id);
        });
        return;
    }
    let has_plugin_tools = active
        && app_services()
            .ai
            .is_some_and(|svc| svc.plugin_ai_tools().iter().any(|t| t.executable));
    let has_path_attachments = attachments.iter().any(|item| {
        matches!(
            item.source,
            mentions::Source::File(_) | mentions::Source::Folder(_)
        )
    });
    let local = if active || has_path_attachments {
        match agent::connect() {
            Ok(local) => Some(local),
            Err(_) if active && has_plugin_tools && !has_path_attachments => None,
            Err(e) => {
                error(e);
                return;
            }
        }
    } else {
        None
    };
    let external = active
        && (!settings.mcp_servers.is_empty()
            || !settings.mcp_endpoint.is_empty()
            || !settings.mcp_command.is_empty()
            || app_services()
                .ai
                .is_some_and(|svc| svc.plugin_context_servers().iter().any(|s| s.trusted)));
    let (tx, rx) = mpsc::sync_channel(512);
    let cancel = Arc::new(AtomicBool::new(false));
    let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    let has_attachments = !attachments.is_empty();
    let turn = Turn {
        prompt: req.prompt.clone(),
        snapshot,
        whole: context == Context::File,
        attached: attachments.iter().map(|a| a.title.clone()).collect(),
        ..Default::default()
    };
    chat().update(|s| {
        if has_attachments {
            s.staged = Some(StagedTurn {
                request_id,
                draft,
                turn,
            });
        } else {
            s.staged = None;
            s.turns.push(turn);
        }
        s.pending = Some(std::rc::Rc::new(Pending {
            request_id,
            rx,
            local: local.clone(),
            cancel: cancel.clone(),
        }));
        if let Some(old) = s.consent.take() {
            old.invalidate();
        }
        s.attachments.clear();
        s.error.clear();
        s.failed_attachment_id = None;
        s.recoverable_draft = None;
        s.prompt.clear();
        s.tool_result.clear();
        s.diagnostic = None;
        s.context = Context::None;
    });
    if !has_attachments {
        history::save();
    }
    let services = app_services();
    let workspace_root = state().with_untracked(|s| s.project.root.clone());
    let live_buffers = mentions::capture_live_buffers(&attachments);
    let hidden_tools = crate::store::mcp::hidden_tools();
    let too_large = nsh_core::t!("agent.too_large");
    let denied = nsh_core::t!("agent.denied");
    let cancelled = nsh_core::t!("agent.cancelled");
    let unavailable = nsh_core::t!("agent.unavailable");
    let disabled_read_file = mentions::permission_error_for_tool("read_file");
    let disabled_list_tree = mentions::permission_error_for_tool("list_directory_tree");
    std::thread::spawn(move || {
        let runner = agent::Runner {
            provider: service,
            local,
            external,
            workspace_root: Some(workspace_root),
            tx,
            cancel,
            denied,
            cancelled: cancelled.clone(),
        };
        if !has_attachments {
            if let Some(ai_svc) = services.ai.as_ref() {
                enrich_with_plugin_context(ai_svc.as_ref(), &mut req);
            }
            let result = if runner.cancel.load(Ordering::Acquire) {
                Err(unavailable)
            } else {
                runner.run(&req, active).map_err(|e| e.to_string())
            };
            let _ = runner.tx.send(agent::Event::Done(result));
            return;
        }
        match mentions::resolve_detailed(
            &mut req,
            attachments,
            &mentions::ResolveEnv {
                local: runner.local.as_ref(),
                live_buffers: &live_buffers,
                hidden_tools: &hidden_tools,
                services: &services,
                cancel: &runner.cancel,
                too_large: &too_large,
                unavailable: &unavailable,
                disabled_read_file: &disabled_read_file,
                disabled_list_tree: &disabled_list_tree,
            },
        ) {
            Ok(()) => {
                if runner.cancel.load(Ordering::Acquire) {
                    let _ = runner.tx.send(agent::Event::PreFlightFailed(
                        mentions::ResolveFailure::cancelled(cancelled),
                    ));
                } else if runner.tx.send(agent::Event::Ready).is_ok() {
                    if let Some(ai_svc) = services.ai.as_ref() {
                        enrich_with_plugin_context(ai_svc.as_ref(), &mut req);
                    }
                    let result = runner.run(&req, active).map_err(|e| e.to_string());
                    let _ = runner.tx.send(agent::Event::Done(result));
                }
            }
            Err(failure) => {
                let _ = runner.tx.send(agent::Event::PreFlightFailed(failure));
            }
        }
    });
}

pub(crate) fn poll() {
    edit::poll();
    fix::poll();
    question::poll();
    agent::poll();
}

// Escape also cancels a request during the debounce or before ghost text arrives.
pub(crate) fn dismiss_inline() {
    if !chat().with_untracked(|s| s.inline) {
        return;
    }
    if let Some((target, cancel)) = chat().with_untracked(|s| s.suggestion.clone()) {
        cancel.store(true, Ordering::Release);
        if let Some((_, api)) = target.api() {
            api.hide_inline_completion();
        }
    }
}

fn enrich_with_plugin_context(ai_svc: &dyn open_deveco_core::ai::AiService, req: &mut AiRequest) {
    let input = open_deveco_core::plugin::AiContextProviderInput {
        prompt: req.prompt.clone(),
        task: format!("{:?}", req.task),
        file_path: (!req.context.file_name.is_empty()).then(|| req.context.file_name.clone()),
        code: (!req.context.code.is_empty()).then(|| req.context.code.clone()),
        query: Some(req.prompt.clone()),
    };
    if let Ok(snippets) = ai_svc.plugin_context_snippets(&input)
        && !snippets.is_empty()
    {
        let mut block = String::new();
        for s in snippets {
            if !block.is_empty() {
                block.push_str("\n\n");
            }
            block.push_str(&format!("[{}: {}]\n{}", s.source, s.title, s.content));
        }
        if !req.context.knowledge.is_empty() {
            req.context.knowledge.push_str("\n\n");
        }
        req.context.knowledge.push_str(&block);
    }
}

pub(crate) fn inline(target: EditorTarget, req: &EditorInlineCompletionRequest) {
    if target != EditorTarget::active() || target.locked() || !chat().with_untracked(|s| s.inline) {
        return;
    }
    let services = app_services();
    let ai_service = services.ai;
    let has_plugin_inline =
        !open_deveco_core::plugin::ai_inline_completion_providers(&services.plugins.catalog())
            .is_empty();
    let (settings, provider) = match &ai_service {
        Some(svc) => {
            let settings = svc.settings();
            let provider = if settings.enabled {
                svc.provider().ok()
            } else {
                None
            };
            (settings, provider)
        }
        None => (open_deveco_core::ai::AiSettings::default(), None),
    };
    if provider.is_none() && !has_plugin_inline {
        return;
    }
    let include_imports = settings.completion_imports;
    let Some((revision, api)) = target.api() else {
        return;
    };
    let Some(file) = target.index().and_then(plugin_file) else {
        return;
    };
    if !matches!(file.language, LanguageId::ArkTs | LanguageId::TypeScript) && !has_plugin_inline {
        return;
    }
    if !crate::plugins::source_open() {
        return;
    }
    let source = api.value();
    if source != super::format::display(file.content.unwrap_or_default()).as_str() {
        return;
    }
    let Some(offset) = byte_at(&source, req.position) else {
        return;
    };
    let prefix = &source[..offset];
    let start = prefix.ceil_char_boundary(prefix.len().saturating_sub(8192));
    let imports = (include_imports && source.len() <= 256 * 1024).then(|| {
        (
            services.lsp.clone(),
            file.full_path.clone(),
            source.to_string(),
        )
    });
    let catalog = services.plugins.catalog();
    let lang_str = match file.language {
        LanguageId::ArkTs => "arkts".to_owned(),
        LanguageId::TypeScript => "typescript".to_owned(),
        LanguageId::Cangjie => "cangjie".to_owned(),
        LanguageId::Rust => "rust".to_owned(),
        LanguageId::Cpp => "cpp".to_owned(),
        _ => catalog
            .language_for_path(&file.full_path)
            .map(|l| l.id.clone())
            .or_else(|| {
                services
                    .syntax
                    .language_for_path(&file.full_path)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "plaintext".to_owned()),
    };
    let plugin_input = open_deveco_core::plugin::AiInlineCompletionInput {
        file_path: file.full_path.to_string_lossy().into_owned(),
        language: lang_str,
        prefix: prefix[start..].to_owned(),
        suffix: source[offset..source.floor_char_boundary((offset + 4096).min(source.len()))]
            .to_owned(),
        line: req.position.line,
        column: req.position.column,
    };
    let mut request = AiRequest {
        task: Task::Complete,
        context: AiContext {
            file_name: file.display_name.to_string(),
            code: plugin_input.prefix.clone(),
            suffix: plugin_input.suffix.clone(),
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    chat().update(|s| {
        if let Some((previous, old)) = s.suggestion.replace((target, cancel.clone())) {
            old.store(true, Ordering::Release);
            if previous != target
                && let Some((_, api)) = previous.api()
            {
                api.hide_inline_completion();
            }
        }
    });
    let id = req.id;
    let worker = cancel.clone();
    let plugins = services.plugins;
    spawn(async move {
        let answer = blocking(move || {
            if has_plugin_inline {
                let plugin_reply = match &ai_service {
                    Some(svc) => svc.plugin_inline_completion(&plugin_input),
                    None => open_deveco_core::plugin::invoke_ai_inline_completion(
                        &plugins,
                        &plugin_input,
                        Some(&worker),
                    )
                    .map_err(open_deveco_core::CoreError::ProcessFailed),
                };
                if let Ok(Some(plugin_out)) = plugin_reply
                    && !plugin_out.completion.trim().is_empty()
                {
                    return Ok(plugin_out.completion);
                }
            }
            let Some(service) = provider else {
                return Ok(String::new());
            };
            if let Some((lsp, path, source)) = imports {
                request
                    .context
                    .code
                    .insert_str(0, &lsp.completion_imports(&path, &source));
            }
            let mut text = String::new();
            service
                .stream(&request, &worker, &mut |s| text.push_str(s))
                .map(|_| text)
        })
        .await;
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if target == EditorTarget::active()
            && target.visible()
            && !target.locked()
            && target.index().and_then(tab_file_path).as_ref() == Some(&file.full_path)
            && let Some((current, api)) = target.api()
            && current == revision
            && chat().with_untracked(|c| c.inline)
        {
            match answer {
                Ok(Ok(text)) if !text.is_empty() => api.present_inline_completion(id, text),
                Ok(Ok(_)) => api.hide_inline_completion(),
                Ok(Err(e)) => error(e),
                Err(e) => error(e),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn VerifyAttachmentStatePreservation() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let file = std::env::temp_dir()
            .join("open-deveco-ai-test")
            .join("App.ets");
        let diag = Diagnostic {
            file,
            line: 4,
            column: 2,
            severity: open_deveco_core::DiagnosticSeverity::Error,
            code: Some("arkts-no-any".into()),
            message: "Avoid explicit any".into(),
            range: None,
        };

        // Order A: MCP tool result first, then diagnostic via prepare().
        attach_tool_result("MCP_OUT_A".into());
        prepare(Task::Fix, Some(diag.clone()));
        chat().with_untracked(|s| {
            assert_eq!(s.tool_result, "MCP_OUT_A");
            assert_eq!(
                s.diagnostic.as_ref().map(|d| d.message.as_str()),
                Some("Avoid explicit any")
            );
            assert_eq!(s.context, Context::File);
        });

        // Removing diagnostic preserves MCP tool result and file context.
        clear_diagnostic();
        chat().with_untracked(|s| {
            assert!(s.diagnostic.is_none());
            assert_eq!(s.tool_result, "MCP_OUT_A");
            assert_eq!(s.context, Context::File);
        });

        // Order B: diagnostic first, then MCP tool result via attach_tool_result().
        prepare(Task::Fix, Some(diag));
        attach_tool_result("MCP_OUT_B".into());
        chat().with_untracked(|s| {
            assert_eq!(s.tool_result, "MCP_OUT_B");
            assert_eq!(
                s.diagnostic.as_ref().map(|d| d.message.as_str()),
                Some("Avoid explicit any")
            );
            assert_eq!(s.context, Context::File);
        });

        // Removing MCP tool result preserves diagnostic and file context.
        clear_tool_result();
        chat().with_untracked(|s| {
            assert!(s.tool_result.is_empty());
            assert_eq!(
                s.diagnostic.as_ref().map(|d| d.message.as_str()),
                Some("Avoid explicit any")
            );
            assert_eq!(s.context, Context::File);
        });

        view().size_full().child(text("ai-attachments-ok"))
    }

    #[test]
    fn diagnostic_and_tool_result_attach_and_clear_independently() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            VerifyAttachmentStatePreservation,
        >());
        cfg.viewport = nsh_engine::Size::new(px(600.), px(400.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("ai-attachments-ok")
    }

    #[test]
    fn preflight_failure_preserves_or_stages_draft_recovery_and_cancel_leaves_no_ghost_turn() {
        let clean_draft = Draft {
            prompt: "Explain broken attachment".into(),
            task: Task::Ask,
            context: Context::Selection,
            diagnostic: None,
            attachments: vec![
                mentions::Item::new(
                    "@file valid.ets",
                    mentions::Source::File("valid.ets".into()),
                ),
                mentions::Item::new(
                    "@file broken.ets",
                    mentions::Source::File("broken.ets".into()),
                ),
            ],
            tool_result: "mcp-out".into(),
        };

        let mut c = Chat {
            task: Task::Ask,
            ..Default::default()
        };
        handle_preflight_failure(
            &mut c,
            clean_draft.clone(),
            mentions::ResolveFailure {
                item_id: Some("@file broken.ets".into()),
                item_title: Some("@file broken.ets".into()),
                message: "Permission denied".into(),
                cancelled: false,
            },
        );
        assert!(c.turns.is_empty());
        assert_eq!(c.prompt, "Explain broken attachment");
        assert_eq!(c.context, Context::Selection);
        assert_eq!(c.tool_result, "mcp-out");
        assert_eq!(c.attachments.len(), 2);
        assert_eq!(c.failed_attachment_id.as_deref(), Some("@file broken.ets"));
        assert_eq!(c.error, "Permission denied · @file broken.ets");
        assert!(c.recoverable_draft.is_none());

        // When user has started typing a new draft, async pre-flight failure keeps it untouched
        // and surfaces a recoverable draft snapshot.
        let mut busy_new_draft = Chat {
            prompt: "New question while resolving".into(),
            task: Task::Ask,
            attachments: vec![mentions::Item::new(
                "@problems",
                mentions::Source::Text("problem".into()),
            )],
            ..Default::default()
        };
        handle_preflight_failure(
            &mut busy_new_draft,
            clean_draft,
            mentions::ResolveFailure {
                item_id: Some("@file broken.ets".into()),
                item_title: Some("@file broken.ets".into()),
                message: "Permission denied".into(),
                cancelled: false,
            },
        );
        assert!(busy_new_draft.turns.is_empty());
        assert_eq!(busy_new_draft.prompt, "New question while resolving");
        assert_eq!(busy_new_draft.attachments.len(), 1);
        assert_eq!(busy_new_draft.failed_attachment_id, None);
        let recovered = busy_new_draft.recoverable_draft.as_ref().unwrap();
        assert_eq!(recovered.draft.prompt, "Explain broken attachment");
        assert_eq!(
            recovered.failed_attachment_id.as_deref(),
            Some("@file broken.ets")
        );
    }
}
