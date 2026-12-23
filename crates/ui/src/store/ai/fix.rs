//! One-click AI Fix flow for build, lint and analyzer diagnostics.
//! Opens the source location, selects the failing line and starts an inline
//! diff request through the configured provider.
use super::*;
use crate::{plugins::EditorTarget, store};
use nsh_base::editor::{EditorPosition, EditorSelection};
use open_deveco_core::Diagnostic;
use std::path::Path;

#[derive(Clone)]
struct FixRequest {
    diagnostic: Diagnostic,
    prompt: String,
}

fn pending() -> Signal<Option<FixRequest>> {
    crate::projects::local::<Option<FixRequest>>()
}

fn line_range(source: &str, line: u32) -> std::ops::Range<usize> {
    let index = line.saturating_sub(1) as usize;
    let mut start = 0;
    for _ in 0..index {
        match source[start..].find('\n') {
            Some(offset) => start += offset + 1,
            None => return source.len()..source.len(),
        }
    }
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    let end = if source.as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r') {
        end.saturating_sub(1)
    } else {
        end
    };
    start..end.max(start)
}

fn offset(source: &str, position: open_deveco_core::TextPosition) -> Option<usize> {
    let mut offset = 0;
    for _ in 0..position.line {
        offset += source.get(offset..)?.find('\n')? + 1;
    }
    let line = source.get(offset..)?.split('\n').next()?;
    let mut units = 0u32;
    for (byte, ch) in line.char_indices() {
        if units >= position.column {
            return Some(offset + byte);
        }
        units += ch.len_utf16() as u32;
    }
    Some(offset + line.len())
}

fn target_range(source: &str, diagnostic: &Diagnostic) -> std::ops::Range<usize> {
    if let Some(range) = diagnostic.range
        && let (Some(start), Some(end)) = (offset(source, range.start), offset(source, range.end))
        && start < end
        && end <= source.len()
    {
        return start..end;
    }
    line_range(source, diagnostic.line.max(1))
}

fn same_file(active: &Path, target: &Path) -> bool {
    active == target
        || active.ends_with(target)
        || target.ends_with(active)
        || active
            .canonicalize()
            .ok()
            .zip(target.canonicalize().ok())
            .is_some_and(|(a, b)| a == b)
}

pub(crate) fn diagnostic(diagnostic: Diagnostic) {
    if diagnostic.file.as_os_str().is_empty() {
        let message = nsh_core::t!("ai.fix_no_location").to_string();
        super::error(message.clone());
        store::set_status_custom(message);
        return;
    }
    let context = format!(
        "{}:{}:{} {} {}",
        diagnostic.file.display(),
        diagnostic.line,
        diagnostic.column,
        diagnostic.code.as_deref().unwrap_or_default(),
        diagnostic.message
    );
    let prompt = format!("{} — {context}", nsh_core::t!("ai.fix_action"));
    store::open_diagnostic_location(diagnostic.file.clone(), diagnostic.line, diagnostic.column);
    pending().set(Some(FixRequest { diagnostic, prompt }));
}

pub(super) fn poll() {
    let Some(request) = pending().with_untracked(Clone::clone) else {
        return;
    };
    if store::has_pending_jump() {
        return;
    }
    let Some((path, content)) = store::active_file_snapshot() else {
        return;
    };
    if !same_file(&path, &request.diagnostic.file) {
        return;
    }
    let display = store::format::display(content);
    let target = EditorTarget::active();
    if !target.visible() || store::format::locked(target.split() != store::split_focused()) {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    if api.value() != display.as_str() {
        return;
    }
    let range = target_range(&display, &request.diagnostic);
    let start = display.floor_char_boundary(range.start);
    let end = display.floor_char_boundary(range.end);
    let position = |byte: usize| {
        let mut line = 0u32;
        let mut column = 0u32;
        for (index, ch) in display.char_indices() {
            if index >= byte {
                break;
            }
            if ch == '\n' {
                line += 1;
                column = 0;
            } else {
                column += ch.len_utf16() as u32;
            }
        }
        EditorPosition::new(line, column)
    };
    let selection = EditorSelection::new(position(start), position(end));
    target.focused();
    api.set_selections(vec![selection]);
    pending().set(None);
    if !super::edit::fix_at_selection(request.diagnostic, request.prompt) {
        let message = nsh_core::t!("ai.no_editor").to_string();
        super::error(message.clone());
        store::set_status_custom(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::secondary_button;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult,
        ai::{AiProvider, AiRequest, AiService, AiSettings, McpTool, Task},
    };
    use std::{
        sync::{Arc, Mutex, atomic::AtomicBool},
        time::Duration,
    };

    #[derive(Default)]
    struct MockProvider {
        requests: Mutex<Vec<(Task, String, String)>>,
    }

    impl AiProvider for MockProvider {
        fn stream(
            &self,
            request: &AiRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> CoreResult<()> {
            self.requests.lock().unwrap().push((
                request.task,
                request.prompt.clone(),
                request.context.diagnostic.clone(),
            ));
            emit("```ets\nlet items = new LazyForEach();\n```");
            Ok(())
        }
        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(Vec::new())
        }
        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            Err(CoreError::NotImplemented("mock"))
        }
    }

    struct MockService {
        provider: Arc<MockProvider>,
        settings: AiSettings,
    }

    impl AiService for MockService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            Ok(self.provider.clone())
        }
        fn settings(&self) -> AiSettings {
            self.settings.clone()
        }
        fn configure(&self, _: AiSettings, _: String) -> CoreResult<()> {
            Ok(())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn FixHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor_arkts("let items = [];\nconst total = 1");
        crate::workbench::bind(false);
        let _poll = set_interval(Duration::from_millis(10), crate::store::ai::poll);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Trigger fix", || {
                super::diagnostic(Diagnostic {
                    file: "active.ets".into(),
                    line: 1,
                    column: 1,
                    severity: open_deveco_core::DiagnosticSeverity::Error,
                    code: Some("arkts-lazy".into()),
                    message: "Use LazyForEach for long lists".into(),
                    range: None,
                });
            }))
            .child(text(|| {
                format!(
                    "Buffer {}",
                    crate::store::active_content().replace('\n', "|")
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn ai_fix_opens_source_and_renders_inline_hunk_diff() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let provider = Arc::new(MockProvider::default());
        let service = Arc::new(MockService {
            provider: provider.clone(),
            settings: AiSettings {
                enabled: true,
                model: "mock".into(),
                ..Default::default()
            },
        });
        crate::services::set_app_services(AppServices {
            ai: Some(service),
            ..old
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FixHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(700.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Buffer let items = [];|const total = 1")?;
        app.press("Trigger fix")?;
        app.wait_until("fix request", Duration::from_secs(3), |_| {
            !provider.requests.lock().unwrap().is_empty()
        })?;
        {
            let requests = provider.requests.lock().unwrap();
            assert_eq!(requests[0].0, Task::Fix);
            assert!(requests[0].1.contains("Use LazyForEach for long lists"));
            assert!(requests[0].2.contains("arkts-lazy"));
        }
        app.wait_for("id:ai-accept-0")?;
        app.press("id:ai-accept-0")?;
        app.wait_for("Buffer let items = new LazyForEach();|const total = 1")
    }

    #[component]
    fn NoLocationHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Trigger fix", || {
                super::diagnostic(Diagnostic {
                    file: Default::default(),
                    line: 0,
                    column: 0,
                    severity: open_deveco_core::DiagnosticSeverity::Error,
                    code: None,
                    message: "No file".into(),
                    range: None,
                });
            }))
            .child(text(|| crate::store::ai::chat().with(|c| c.error.clone())))
    }

    #[test]
    fn diagnostic_without_location_is_rejected_honestly() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NoLocationHarness>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(360.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Trigger fix")?;
        app.press("Trigger fix")?;
        app.wait_for("This diagnostic has no source location.")?;
        Ok(())
    }
}
