//! One active server per IDE workspace. The host supplies a stateless factory.
use super::*;
use open_deveco_core::{
    AppServices, CoreError, CoreResult,
    mcp::{Approval, Audit, Service, Session, Settings, Transport, View},
};
use std::sync::{Arc, OnceLock};

type Factory = fn(AppServices) -> Arc<dyn Service>;
static FACTORY: OnceLock<Factory> = OnceLock::new();
#[cfg(test)]
static TEST_SERVICE: std::sync::RwLock<Option<Arc<dyn Service>>> = std::sync::RwLock::new(None);

pub fn set_mcp_factory(factory: Factory) {
    FACTORY.set(factory).expect("MCP factory already installed");
}
pub(crate) fn service() -> Option<Arc<dyn Service>> {
    #[cfg(test)]
    if let Some(service) = TEST_SERVICE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(service);
    }
    FACTORY.get().map(|factory| factory(app_services()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CopyTarget {
    Client(&'static str),
    Stdio,
    Http,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CopyState {
    None,
    Current,
    Stale,
}

#[derive(Default, Clone)]
pub(super) struct ServerState {
    settings: Settings,
    draft: Option<Settings>,
    port: Option<String>,
    live: Option<Arc<dyn Session>>,
    generation: u64,
    copied: Option<(u64, u16, CopyTarget)>,
    error: Option<SharedString>,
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
    s.mcp.error = None;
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
        s.mcp.error = None;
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
        s.mcp.error = None;
        s.mcp.port = Some(value.to_string());
    })
}
pub(crate) fn port_invalid() -> bool {
    state().with(|s| {
        let enabled = s.mcp.draft.as_ref().unwrap_or(&s.mcp.settings).enabled;
        if !enabled {
            return false;
        }
        s.mcp
            .port
            .as_deref()
            .is_some_and(|port| port.parse::<u16>().ok().filter(|p| *p > 0).is_none())
    })
}
pub(crate) fn error() -> Option<SharedString> {
    state().with(|s| s.mcp.error.clone())
}
#[cfg(test)]
pub(crate) fn session_id() -> Option<u64> {
    state().with(|s| s.mcp.live.as_ref().map(|_| s.mcp.generation))
}
pub(crate) fn active_port() -> Option<u16> {
    state().with(|s| s.mcp.live.as_ref().map(|l| l.port()))
}
fn live() -> Option<Arc<dyn Session>> {
    state().with(|s| s.mcp.live.clone())
}
pub(crate) fn copy(client: &str, mode: Transport, target: CopyTarget) -> bool {
    if changed() {
        return false;
    }
    if let Some(live) = live() {
        match live.snippet(client, mode) {
            Ok(snippet) => {
                drop(set_clipboard_text(snippet));
                let port = live.port();
                state().update(|s| {
                    s.mcp.copied = Some((s.mcp.generation, port, target));
                });
                return true;
            }
            Err(e) => state().update(|s| {
                s.mcp.copied = None;
                s.preference_error = Some(e.to_string().into());
            }),
        }
    }
    false
}

pub(crate) fn copy_state_for(target: CopyTarget) -> CopyState {
    copy_state_matching(|saved| saved == target)
}

pub(crate) fn manual_copy_state() -> CopyState {
    copy_state_matching(|saved| matches!(saved, CopyTarget::Stdio | CopyTarget::Http))
}

fn copy_state_matching(matches: impl FnOnce(CopyTarget) -> bool) -> CopyState {
    if changed() {
        return CopyState::None;
    }
    state().with(|s| {
        let Some(live) = s.mcp.live.as_ref() else {
            return CopyState::None;
        };
        let Some((generation, port, saved)) = s.mcp.copied else {
            return CopyState::None;
        };
        if !matches(saved) {
            return CopyState::None;
        }
        if generation == s.mcp.generation && port == live.port() {
            CopyState::Current
        } else {
            CopyState::Stale
        }
    })
}

pub(super) fn stop() {
    if let Some(old) = live() {
        old.stop();
    }
    state().update(|s| {
        let generation = s.mcp.generation.wrapping_add(1);
        s.mcp = ServerState {
            generation,
            ..ServerState::default()
        };
    });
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

fn format_start_error(port: u16, err: &CoreError) -> SharedString {
    let owned;
    let reason = match err {
        CoreError::InvalidInput(msg) | CoreError::ProcessFailed(msg) | CoreError::Internal(msg) => {
            msg.as_str()
        }
        _ => {
            owned = err.to_string();
            owned.as_str()
        }
    };
    let port_text = port.to_string();
    nsh_core::t!(
        "mcp.start_error",
        port = port_text.as_str(),
        reason = reason
    )
    .into()
}

pub(super) fn apply(prepared: Option<Prepared>) -> CoreResult<()> {
    let Some(Prepared { config, host }) = prepared else {
        return Ok(());
    };
    let project = state().with(|s| s.project.clone());
    let (old, old_settings) = state().with(|s| (s.mcp.live.clone(), s.mcp.settings.clone()));
    let mut config = config;
    let next = if let Some(host) = host {
        match old {
            Some(old) if old.port() == config.port => {
                // Reconfiguring on the same loopback port must release the old
                // listener before binding the replacement. If starting fails,
                // restore the previous listener so an active session stays live.
                old.stop();
                match host.start(project.clone(), config.clone()) {
                    Ok(next) => {
                        config.port = next.port();
                        Some(next)
                    }
                    Err(err) => {
                        let message = format_start_error(config.port, &err);
                        let restored = old_settings
                            .enabled
                            .then(|| host.start(project, old_settings.clone()).ok())
                            .flatten();
                        state().update(|s| {
                            s.mcp.pending = None;
                            s.mcp.error = Some(message);
                            s.mcp.generation = s.mcp.generation.wrapping_add(1);
                            if let Some(session) = restored {
                                s.mcp.settings = old_settings;
                                s.mcp.live = Some(session);
                            } else {
                                s.mcp.live = None;
                                s.mcp.settings.enabled = false;
                                s.mcp.draft = Some(config.clone());
                            }
                        });
                        return Err(err);
                    }
                }
            }
            old => {
                // Bind and start the new listener BEFORE stopping any active
                // session so failures (e.g. an already-in-use port) leave the
                // running server, enabled state, and real port untouched.
                let next = match host.start(project, config.clone()) {
                    Ok(next) => next,
                    Err(err) => {
                        let message = format_start_error(config.port, &err);
                        state().update(|s| s.mcp.error = Some(message));
                        return Err(err);
                    }
                };
                config.port = next.port();
                if let Some(old) = old {
                    old.stop();
                }
                Some(next)
            }
        }
    } else {
        if let Some(old) = old {
            old.stop();
        }
        None
    };
    state().update(|s| {
        discard(s);
        s.mcp.settings = config;
        s.mcp.live = next;
        s.mcp.pending = None;
        s.mcp.generation = s.mcp.generation.wrapping_add(1);
    });
    Ok(())
}

fn open_editor_paths(s: &IdeState) -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut seen = HashSet::new();
    let mut editors = Vec::new();
    let mut open_indices = HashSet::new();
    let mut push_index = |index: usize| {
        if let Some(file) = s.files.get(index) {
            open_indices.insert(index);
            if seen.insert(file.full_path.clone()) {
                editors.push(file.full_path.clone());
            }
        }
    };
    for &index in &s.open_tabs {
        push_index(index);
    }
    for id in s.groups.group_ids() {
        for index in s.group_tabs(id) {
            push_index(index);
        }
    }
    let active_index = s
        .pane_index(s.groups.focused)
        .or(s.active_file_index)
        .filter(|index| open_indices.contains(index));
    let active = active_index
        .and_then(|i| s.files.get(i))
        .map(|f| f.full_path.clone());
    (editors, active)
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
    state().with(|s| {
        let (editors, active) = open_editor_paths(s);
        View {
            editors,
            active,
            profiles: Some(s.profiles.clone()),
            debug_session: s.live_session_id().map(str::to_owned),
            diagnostics,
            busy,
            build_log,
        }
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
            if !open || format::read_only(s, file) || !format::is_text(&request.path) {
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

    type CapturedSnapshots = std::sync::Mutex<Vec<(Vec<PathBuf>, Option<PathBuf>)>>;

    #[derive(Default)]
    struct PollCaptureSession {
        snapshots: CapturedSnapshots,
    }

    impl PollCaptureSession {
        fn last(&self) -> (Vec<PathBuf>, Option<PathBuf>) {
            self.snapshots.lock().unwrap().last().cloned().unwrap()
        }
    }

    impl Session for PollCaptureSession {
        fn port(&self) -> u16 {
            64342
        }

        fn snippet(&self, _: &str, _: Transport) -> CoreResult<String> {
            unreachable!()
        }

        fn poll(&self, view: &mut dyn FnMut() -> View) -> (Option<Approval>, Vec<Audit>) {
            let snapshot = view();
            self.snapshots
                .lock()
                .unwrap()
                .push((snapshot.editors, snapshot.active));
            (None, Vec::new())
        }

        fn decide(&self, _: u64, _: bool) {}

        fn stop(&self) {}
    }

    #[component]
    fn SplitMcpHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        let root = PathBuf::from("/samples/SplitMcp");
        let a = root.join("entry/A.ets");
        let b = root.join("entry/B.ets");
        let c = root.join("entry/C.ets");
        let session = Arc::new(PollCaptureSession::default());
        state().update(|s| {
            s.project.root = root.clone();
            s.screen = AppScreen::Workspace;
            s.mcp.live = Some(session.clone());
            s.files = vec![
                FileEntry {
                    full_path: a.clone(),
                    path: "entry/A.ets".into(),
                    display_name: "A.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("export const a = 1;".into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: b.clone(),
                    path: "entry/B.ets".into(),
                    display_name: "B.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("export const b = 2;".into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: c.clone(),
                    path: "entry/C.ets".into(),
                    display_name: "C.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some("export const c = 3;".into()),
                    dirty: false,
                    pinned: false,
                },
            ];
            s.open_tabs = vec![0, 1];
            s.active_file_index = Some(0);
        });

        let poll_now = || {
            poll();
            session.last()
        };

        // 1. Baseline single pane: A & B open, A active.
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));

        // 2. Same document A split across both panes: still deduplicated on either focus side.
        super::super::editor::split_tab(0, SplitDirection::Right);
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));
        focus_group(GroupId::PRIMARY);
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));

        // 3. Different documents (A on Left, B on Right): focus left <-> right updates only active.
        focus_group(GroupId::SPLIT);
        select_file(1);
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(b.clone())));
        focus_group(GroupId::PRIMARY);
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));
        focus_group(GroupId::SPLIT);
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(b.clone())));

        // 4. Close split pane cleanly: tabs remain deduplicated and focused pane active holds.
        super::super::editor::close_split();
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));

        // 5. Exclusive tab C in secondary pane stays listed regardless of left/right focus.
        select_file(2);
        let split =
            super::super::editor::split_tab_in(2, GroupId::PRIMARY, SplitDirection::Right, true)
                .expect("exclusive split group");
        assert_eq!(
            poll_now(),
            (vec![a.clone(), b.clone(), c.clone()], Some(c.clone()))
        );
        focus_group(GroupId::PRIMARY);
        assert_eq!(
            poll_now(),
            (vec![a.clone(), b.clone(), c.clone()], Some(a.clone()))
        );

        // 6. Closing the exclusive secondary tab collapses the split and updates open/active files.
        focus_group(split);
        assert_eq!(
            poll_now(),
            (vec![a.clone(), b.clone(), c.clone()], Some(c.clone()))
        );
        super::super::editor::close_active_tab();
        assert_eq!(poll_now(), (vec![a.clone(), b.clone()], Some(a.clone())));

        state().update(|s| s.mcp.live = None);
        view().size_full().test_id("split-mcp-ok")
    }

    #[test]
    fn split_panes_deduplicate_open_files_and_track_focused_active_tab() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            SplitMcpHarness,
        >()))
        .expect("split mcp harness");
        app.wait_for("id:split-mcp-ok")
    }

    #[test]
    fn open_editor_paths_deduplicates_identical_paths_and_ignores_stale_active() {
        let root = PathBuf::from("/samples/UnitSplit");
        let a = root.join("A.ets");
        let b = root.join("B.ets");
        let c = root.join("C.ets");

        // Duplicate index and duplicate FileEntry path plus secondary group active index.
        let mut s = IdeState {
            files: vec![
                FileEntry {
                    full_path: a.clone(),
                    path: "A.ets".into(),
                    display_name: "A.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: b.clone(),
                    path: "B.ets".into(),
                    display_name: "B.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: a.clone(),
                    path: "A.ets".into(),
                    display_name: "A.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: c.clone(),
                    path: "C.ets".into(),
                    display_name: "C.ets".into(),
                    language: LanguageId::ArkTs,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
            ],
            open_tabs: vec![0, 1, 0, 2],
            ..IdeState::default()
        };
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(3, split);
        s.set_group_active(split, Some(3));
        s.groups.focused = GroupId::PRIMARY;
        s.active_file_index = Some(0);
        assert_eq!(
            open_editor_paths(&s),
            (vec![a.clone(), b.clone(), c.clone()], Some(a.clone()))
        );

        s.change_group(split);
        assert_eq!(
            open_editor_paths(&s),
            (vec![a.clone(), b.clone(), c.clone()], Some(c.clone()))
        );

        // Unsplit merges secondary tabs back cleanly without duplicates.
        s.unsplit();
        assert_eq!(open_editor_paths(&s), (vec![a, b, c.clone()], Some(c)));

        // Stale active index after clearing open tabs and groups must not report a closed file.
        s.open_tabs.clear();
        s.active_file_index = Some(0);
        assert_eq!(open_editor_paths(&s), (Vec::new(), None));
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) struct TestServiceGuard;
    impl Drop for TestServiceGuard {
        fn drop(&mut self) {
            *TEST_SERVICE.write().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    pub(crate) fn install_test_service(service: Arc<dyn Service>) -> TestServiceGuard {
        *TEST_SERVICE.write().unwrap_or_else(|e| e.into_inner()) = Some(service);
        TestServiceGuard
    }

    pub(crate) fn prepare_test_workspace(root: PathBuf) {
        state().update(|s| {
            s.project.root = root;
            s.screen = AppScreen::Workspace;
        });
    }

    pub(crate) fn stop_server() {
        stop();
    }

    pub(crate) fn free_loopback_port() -> u16 {
        std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    pub(crate) struct LoopbackSession {
        port: u16,
        stopped: Arc<std::sync::atomic::AtomicBool>,
        thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    }

    impl LoopbackSession {
        fn bind(port: u16) -> CoreResult<Self> {
            use std::sync::atomic::{AtomicBool, Ordering};
            let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
                .map_err(|e| CoreError::Internal(e.to_string()))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| CoreError::Internal(e.to_string()))?;
            let bound_port = listener
                .local_addr()
                .map_err(|e| CoreError::Internal(e.to_string()))?
                .port();
            let stopped = Arc::new(AtomicBool::new(false));
            let flag = stopped.clone();
            let thread = std::thread::spawn(move || {
                while !flag.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => drop(stream),
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            });
            Ok(Self {
                port: bound_port,
                stopped,
                thread: Mutex::new(Some(thread)),
            })
        }
    }

    impl Session for LoopbackSession {
        fn port(&self) -> u16 {
            self.port
        }
        fn snippet(&self, client: &str, transport: Transport) -> CoreResult<String> {
            Ok(format!(
                "{client}:{transport:?}:http://127.0.0.1:{}/mcp",
                self.port
            ))
        }
        fn poll(&self, _: &mut dyn FnMut() -> View) -> (Option<Approval>, Vec<Audit>) {
            (None, Vec::new())
        }
        fn decide(&self, _: u64, _: bool) {}
        fn stop(&self) {
            self.stopped
                .store(true, std::sync::atomic::Ordering::Release);
            if let Some(thread) = self.thread.lock().unwrap().take() {
                let _ = thread.join();
            }
        }
    }

    impl Drop for LoopbackSession {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub(crate) struct MockLoopbackService {
        pub clients: Vec<&'static str>,
        pub tools: Vec<open_deveco_core::mcp::Tool>,
        pub fail_allow: Mutex<Option<String>>,
    }

    impl Default for MockLoopbackService {
        fn default() -> Self {
            Self {
                clients: vec!["VSCode"],
                tools: vec![open_deveco_core::mcp::Tool {
                    group: "AnalysisToolset",
                    name: "build_project",
                    requires_approval: true,
                }],
                fail_allow: Mutex::new(None),
            }
        }
    }

    impl Service for MockLoopbackService {
        fn clients(&self) -> Vec<&'static str> {
            self.clients.clone()
        }
        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            self.tools.clone()
        }
        fn start(&self, _: ProjectInfo, settings: Settings) -> CoreResult<Arc<dyn Session>> {
            if !settings.enabled {
                return Err(CoreError::InvalidInput("MCP is disabled".into()));
            }
            if let Some(blocked) = self.fail_allow.lock().unwrap().as_deref()
                && settings.allow.contains(blocked)
            {
                return Err(CoreError::Internal("rejected permission change".into()));
            }
            Ok(Arc::new(LoopbackSession::bind(settings.port)?))
        }
    }
}

#[cfg(test)]
mod switch_tests {
    use super::test_support::*;
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;

    #[test]
    fn switching_to_occupied_port_preserves_session_and_cancel_keeps_enabled_state()
    -> Result<(), String> {
        let _guard = install_test_service(Arc::new(MockLoopbackService::default()));

        #[component]
        fn Runner() -> impl IntoElement {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            prepare_test_workspace(PathBuf::from("/samples/Mercury"));
            let blocker = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
            let occupied = blocker.local_addr().unwrap().port();
            let p1 = free_loopback_port();
            let mut p2 = free_loopback_port();
            while p2 == p1 || p2 == occupied {
                p2 = free_loopback_port();
            }

            // 1. Start initial server on p1.
            edit(|s| s.enabled = true);
            set_port(&p1.to_string());
            apply(prepare().unwrap()).unwrap();
            let gen1 = session_id().unwrap();
            assert_eq!(active_port(), Some(p1));
            assert!(draft(|s| s.enabled));
            assert!(!changed());
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok());

            // 2. Attempt switching to an already-bound port.
            set_port(&occupied.to_string());
            assert!(changed());
            let err = apply(prepare().unwrap()).unwrap_err();
            assert!(matches!(err, CoreError::Internal(_)));
            assert!(error().is_some());
            assert_eq!(active_port(), Some(p1));
            assert_eq!(session_id(), Some(gen1));
            assert!(
                std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok(),
                "old listener must remain reachable when switching ports fails"
            );

            // 3. Cancel discards draft without stopping old listener or flipping enabled=false.
            state().update(discard);
            assert!(!changed());
            assert!(error().is_none());
            assert!(draft(|s| s.enabled));
            assert_eq!(port(), p1.to_string());
            assert_eq!(active_port(), Some(p1));
            assert_eq!(session_id(), Some(gen1));
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok());

            // 4. Clean port switch to free port p2 stops p1 only after p2 is bound.
            set_port(&p2.to_string());
            apply(prepare().unwrap()).unwrap();
            assert!(!changed());
            assert!(error().is_none());
            assert!(draft(|s| s.enabled));
            assert_eq!(port(), p2.to_string());
            assert_eq!(active_port(), Some(p2));
            assert_ne!(session_id(), Some(gen1));
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p2)).is_ok());
            assert!(
                std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, p1)),
                    std::time::Duration::from_millis(200),
                )
                .is_err()
            );

            stop();
            drop(blocker);
            view().size_full().test_id("switch-ok")
        }

        let mut app =
            Headless::start(EngineConfig::new(Root::of::<Runner>())).expect("switch harness");
        app.wait_for("id:switch-ok")?;
        Ok(())
    }

    #[test]
    fn same_port_reconfigure_failure_restores_previous_session() -> Result<(), String> {
        let mock = Arc::new(MockLoopbackService::default());
        *mock.fail_allow.lock().unwrap() = Some("build_project".into());
        let _guard = install_test_service(mock);

        #[component]
        fn RestoreHarness() -> impl IntoElement {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            prepare_test_workspace(PathBuf::from("/samples/Mercury"));
            let p1 = free_loopback_port();

            edit(|s| s.enabled = true);
            set_port(&p1.to_string());
            apply(prepare().unwrap()).unwrap();
            let gen1 = session_id().unwrap();
            assert_eq!(active_port(), Some(p1));
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok());

            edit(|s| {
                s.allow.insert("build_project".into());
            });
            let err = apply(prepare().unwrap()).unwrap_err();
            assert!(matches!(err, CoreError::Internal(_)));
            assert!(error().is_some());
            assert_eq!(active_port(), Some(p1));
            assert_ne!(session_id(), Some(gen1));
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok());

            state().update(discard);
            assert!(draft(|s| s.enabled));
            assert!(draft(|s| s.allow.is_empty()));
            assert_eq!(active_port(), Some(p1));
            assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, p1)).is_ok());

            stop();
            view().size_full().test_id("restore-ok")
        }

        let mut app = Headless::start(EngineConfig::new(Root::of::<RestoreHarness>()))
            .expect("restore harness");
        app.wait_for("id:restore-ok")?;
        Ok(())
    }

    #[test]
    fn copy_state_tracks_active_session_port_and_marks_restarts_stale() -> Result<(), String> {
        let mock = Arc::new(MockLoopbackService::default());
        *mock.fail_allow.lock().unwrap() = Some("build_project".into());
        let _guard = install_test_service(mock);

        #[component]
        fn CopyStateHarness() -> impl IntoElement {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            prepare_test_workspace(PathBuf::from("/samples/Mercury"));
            let p1 = free_loopback_port();
            let mut p2 = free_loopback_port();
            while p2 == p1 {
                p2 = free_loopback_port();
            }

            assert_eq!(manual_copy_state(), CopyState::None);
            edit(|s| s.enabled = true);
            set_port(&p1.to_string());
            apply(prepare().unwrap()).unwrap();
            assert_eq!(manual_copy_state(), CopyState::None);

            // Copy HTTP config on active session p1.
            assert!(copy("", Transport::Http, CopyTarget::Http));
            assert_eq!(manual_copy_state(), CopyState::Current);
            assert_eq!(
                copy_state_for(CopyTarget::Client("VSCode")),
                CopyState::None
            );

            // Unsaved edit hides copy indicator; reverting without restart keeps Current.
            set_port(&p2.to_string());
            assert_eq!(manual_copy_state(), CopyState::None);
            assert!(!copy("", Transport::Http, CopyTarget::Http));
            set_port(&p1.to_string());
            assert_eq!(manual_copy_state(), CopyState::Current);

            // Failed reconfigure that restarts/restores same-port session marks copy Stale.
            edit(|s| {
                s.allow.insert("build_project".into());
            });
            assert!(apply(prepare().unwrap()).is_err());
            state().update(discard);
            assert_eq!(manual_copy_state(), CopyState::Stale);

            // Re-copying on restored session restores Current.
            assert!(copy("", Transport::Http, CopyTarget::Http));
            assert_eq!(manual_copy_state(), CopyState::Current);

            // Switching to p2 marks previous copy Stale until copied again.
            set_port(&p2.to_string());
            apply(prepare().unwrap()).unwrap();
            assert_eq!(manual_copy_state(), CopyState::Stale);
            assert!(copy("", Transport::Http, CopyTarget::Http));
            assert_eq!(manual_copy_state(), CopyState::Current);

            // Stop clears copy history completely.
            stop();
            assert_eq!(manual_copy_state(), CopyState::None);
            view().size_full().test_id("copy-state-ok")
        }

        let mut app = Headless::start(EngineConfig::new(Root::of::<CopyStateHarness>()))
            .expect("copy state harness");
        app.wait_for("id:copy-state-ok")?;
        Ok(())
    }
}
