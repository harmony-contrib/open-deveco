//! One active server per IDE workspace. The host supplies a stateless factory.
use super::*;
use open_deveco_core::{
    AppServices, CoreError, CoreResult,
    mcp::{Approval, Audit, Service, Session, Settings, Transport, View},
};
use std::sync::{Arc, OnceLock};

type Factory = fn(AppServices) -> Arc<dyn Service>;
static FACTORY: OnceLock<Factory> = OnceLock::new();

pub fn set_mcp_factory(factory: Factory) {
    FACTORY.set(factory).expect("MCP factory already installed");
}
pub(crate) fn service() -> Option<Arc<dyn Service>> {
    FACTORY.get().map(|factory| factory(app_services()))
}

#[derive(Default, Clone)]
pub(super) struct ServerState {
    settings: Settings,
    draft: Option<Settings>,
    port: Option<String>,
    live: Option<Arc<dyn Session>>,
    audit: Vec<Audit>,
    pending: Option<Approval>,
}
impl ServerState {
    fn config(&self) -> CoreResult<Settings> {
        let mut config = self.draft.as_ref().unwrap_or(&self.settings).clone();
        // The port field is hidden while disabled. An incomplete draft must
        // never prevent the current listener from being stopped.
        if !config.enabled {
            config.allow.clear();
        } else if let Some(port) = &self.port {
            config.port = port
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| CoreError::InvalidInput(nsh_core::t!("mcp.port_error")))?;
        }
        Ok(config)
    }
}
pub(super) fn discard(s: &mut IdeState) {
    s.mcp.draft = None;
    s.mcp.port = None;
}
pub(crate) fn changed() -> bool {
    state().with(|s| {
        s.mcp.draft.as_ref().is_some_and(|d| d != &s.mcp.settings)
            || s.mcp
                .port
                .as_ref()
                .is_some_and(|p| p != &s.mcp.settings.port.to_string())
    })
}
pub(crate) fn hidden_tools() -> std::collections::BTreeSet<String> {
    state().with_untracked(|s| s.mcp.settings.hidden.clone())
}

pub(crate) fn draft<T>(get: impl FnOnce(&Settings) -> T) -> T {
    state().with(|s| get(s.mcp.draft.as_ref().unwrap_or(&s.mcp.settings)))
}
pub(crate) fn edit(f: impl FnOnce(&mut Settings)) {
    state().update(|s| {
        s.preference_error = None;
        f(s.mcp.draft.get_or_insert_with(|| s.mcp.settings.clone()))
    })
}
pub(crate) fn port() -> String {
    state().with(|s| {
        s.mcp
            .port
            .clone()
            .unwrap_or_else(|| s.mcp.settings.port.to_string())
    })
}
pub(crate) fn set_port(value: &str) {
    state().update(|s| {
        s.preference_error = None;
        s.mcp.port = Some(value.to_string());
    })
}
pub(crate) fn active_port() -> Option<u16> {
    state().with(|s| s.mcp.live.as_ref().map(|l| l.port()))
}
fn live() -> Option<Arc<dyn Session>> {
    state().with(|s| s.mcp.live.clone())
}
pub(crate) fn copy(client: &str, mode: Transport) -> bool {
    if changed() {
        return false;
    }
    if let Some(live) = live() {
        match live.snippet(client, mode) {
            Ok(snippet) => {
                drop(set_clipboard_text(snippet));
                return true;
            }
            Err(e) => state().update(|s| s.preference_error = Some(e.to_string().into())),
        }
    }
    false
}

pub(super) fn stop() {
    if let Some(old) = live() {
        old.stop();
    }
    state().update(|s| s.mcp = ServerState::default());
}
// Validate the listener draft before the settings dialog writes any page.
// Constructing a service must not stop the running project listener.
pub(super) struct Prepared {
    config: Settings,
    host: Option<Arc<dyn Service>>,
}

pub(super) fn prepare() -> CoreResult<Option<Prepared>> {
    if !changed() {
        return Ok(None);
    }
    let config = state().with(|s| s.mcp.config())?;
    let host = if config.enabled {
        if current_screen() != AppScreen::Workspace {
            return Err(CoreError::InvalidInput(nsh_core::t!("mcp.project")));
        }
        Some(service().ok_or(CoreError::NotImplemented("MCP"))?)
    } else {
        None
    };
    Ok(Some(Prepared { config, host }))
}

pub(super) fn apply(prepared: Option<Prepared>) -> CoreResult<()> {
    let Some(Prepared { config, host }) = prepared else {
        return Ok(());
    };
    let next = if let Some(host) = host {
        let project = state().with(|s| s.project.clone());
        if let Some(old) = live() {
            old.stop();
            state().update(|s| {
                s.mcp.live = None;
                s.mcp.pending = None;
                s.mcp.settings.enabled = false;
                s.mcp.draft = Some(config.clone());
            });
        }
        Some(host.start(project, config.clone())?)
    } else {
        if let Some(old) = live() {
            old.stop()
        }
        None
    };
    state().update(|s| {
        discard(s);
        s.mcp.settings = config;
        s.mcp.live = next;
        s.mcp.pending = None;
    });
    Ok(())
}

pub(super) fn snapshot() -> View {
    let busy = build_busy() || debug_active();
    let diagnostics = diagnostics();
    // The general output pane may still contain messages from a previous
    // project. Build analysis is reset on each project switch.
    let build_log = analysis::history()
        .first()
        .map(|r| {
            r.logs[r.logs.len().saturating_sub(100)..]
                .iter()
                .map(|(_, line)| line.clone())
                .collect()
        })
        .unwrap_or_default();
    state().with(|s| View {
        editors: s
            .open_tabs
            .iter()
            .chain(s.split_file_index.iter())
            .filter_map(|i| s.files.get(*i))
            .map(|f| f.full_path.clone())
            .collect(),
        active: s
            .active_file_index
            .and_then(|i| s.files.get(i))
            .map(|f| f.full_path.clone()),
        profiles: Some(s.profiles.clone()),
        debug_session: s.live_session_id().map(str::to_owned),
        diagnostics,
        busy,
        build_log,
    })
}
pub(super) fn editor(request: open_deveco_core::mcp::EditorRequest) -> Result<String, String> {
    let stale = || nsh_core::t!("ai.stale");
    let (index, before, was_dirty, was_open) = state()
        .with_untracked(|s| {
            if s.project.root != request.root
                || s.screen != AppScreen::Workspace
                || !request.path.starts_with(&request.root)
                || source::blocked(s, &request.path)
            {
                return None;
            }
            let index = s.files.iter().position(|f| f.full_path == request.path)?;
            let file = &s.files[index];
            let open = s.open_tabs.contains(&index);
            if (!open && s.split_file_index != Some(index))
                || format::read_only(s, file)
                || !format::is_text(&request.path)
            {
                return None;
            }
            Some((index, file.content.clone()?, file.dirty, open))
        })
        .ok_or_else(stale)?;
    let Some((expected, next)) = request.replacement else {
        return Ok(before.to_string());
    };
    if before.as_str() != expected {
        return Err(stale());
    }
    let change = lsp::PluginBuffer {
        index,
        before,
        after: next.into(),
        was_dirty,
        was_open,
        after_dirty: true,
        path: request.path,
        disk: false,
    };
    if !lsp::apply_inspection(vec![change]) {
        return Err(stale());
    }
    Ok(String::new())
}

pub(super) fn poll() {
    if let Some(session) = live() {
        session.poll_editor(&mut editor);
        let (pending, events) = session.poll(&mut snapshot);
        if !events.is_empty() || state().with(|s| s.mcp.pending != pending) {
            state().update(|s| {
                s.mcp.pending = pending;
                s.mcp.audit.extend(events);
                let extra = s.mcp.audit.len().saturating_sub(100);
                s.mcp.audit.drain(..extra);
            });
        }
    }
}
pub(crate) fn approval() -> Option<Approval> {
    state().with(|s| s.mcp.pending.clone())
}
pub(crate) fn decide(id: u64, allow: bool) {
    if let Some(session) = live()
        && approval().is_some_and(|p| p.id == id)
    {
        session.decide(id, allow);
        state().update(|s| s.mcp.pending = None);
    }
}
pub(crate) fn audit() -> Vec<Audit> {
    state().with(|s| s.mcp.audit.clone())
}

#[test]
fn stopping_ignores_the_hidden_port_draft_and_clears_privileges() {
    let mut server = ServerState::default();
    server.settings.enabled = true;
    server.settings.allow.insert("build_project".into());
    server.draft = Some(Settings {
        enabled: false,
        ..server.settings.clone()
    });
    server.port = Some(String::new());
    let disabled = server.config().unwrap();
    assert!(!disabled.enabled);
    assert!(disabled.allow.is_empty());
    assert_eq!(disabled.port, server.settings.port);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root, Size};
    use nsh_testing::Headless;

    #[component]
    fn BufferHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        let root = PathBuf::from("/samples/Mercury");
        let path = root.join("Index.ets");
        state().update(|s| {
            s.project.root = root.clone();
            s.screen = AppScreen::Workspace;
            s.files = vec![FileEntry {
                full_path: path.clone(),
                path: "Index.ets".into(),
                display_name: "Index.ets".into(),
                language: LanguageId::ArkTs,
                content: Some("unsaved 🌍".into()),
                dirty: true,
                pinned: false,
            }];
            s.open_tabs = vec![0];
            s.active_file_index = Some(0);
        });
        let request = |replacement| open_deveco_core::mcp::EditorRequest {
            root: root.clone(),
            path: path.clone(),
            replacement,
        };
        assert_eq!(editor(request(None)).unwrap(), "unsaved 🌍");
        assert!(editor(request(Some(("disk".into(), "wrong".into())))).is_err());
        editor(request(Some(("unsaved 🌍".into(), "merged 🌍".into())))).unwrap();
        assert_eq!(editor(request(None)).unwrap(), "merged 🌍");
        assert!(lsp::undo_plugin_workspace_edit());
        assert_eq!(editor(request(None)).unwrap(), "unsaved 🌍");
        assert!(state().with_untracked(|s| s.files[0].dirty));
        view().size_full().test_id("editor-undo-ok")
    }

    #[test]
    fn approved_mcp_edit_preserves_dirty_text_and_undo() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(Root::of::<BufferHarness>()))
            .expect("editor harness");
        app.wait_for("id:editor-undo-ok")?;
        Ok(())
    }

    static DECISION: Mutex<Option<(u64, bool)>> = Mutex::new(None);
    struct Prompt;
    impl Session for Prompt {
        fn port(&self) -> u16 {
            64342
        }
        fn snippet(&self, _: &str, _: Transport) -> CoreResult<String> {
            unreachable!()
        }
        fn poll(&self, _: &mut dyn FnMut() -> View) -> (Option<Approval>, Vec<Audit>) {
            (
                Some(Approval {
                    id: 73,
                    tool: "create_new_file",
                    details: r#"{"path":"Demo.ets","text":"example"}"#.into(),
                }),
                vec![],
            )
        }
        fn decide(&self, id: u64, allow: bool) {
            *DECISION.lock().unwrap() = Some((id, allow));
        }
        fn stop(&self) {}
    }

    #[component]
    fn ApprovalHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        state().update(|s| {
            s.project.root = PathBuf::from("/samples/Mercury");
            s.mcp.live = Some(Arc::new(Prompt));
        });
        poll();
        view()
            .size_full()
            .child(crate::windows::settings::mcp::approval_window())
    }

    #[test]
    fn mcp_approval_buttons_answer_only_the_displayed_request() -> Result<(), String> {
        for (button, permit) in [("id:mcp-deny", false), ("id:mcp-allow", true)] {
            let mut app = Headless::start(EngineConfig {
                viewport: Size::new(px(800.), px(560.)),
                ..EngineConfig::new(Root::of::<ApprovalHarness>())
            })
            .expect("approval window");
            app.wait_for("create_new_file")?;
            app.wait_for("/samples/Mercury")?;
            app.wait_for(r#"{"path":"Demo.ets","text":"example"}"#)?;
            app.press(button)?;
            assert_eq!(DECISION.lock().unwrap().take(), Some((73, permit)));
        }
        Ok(())
    }
}
