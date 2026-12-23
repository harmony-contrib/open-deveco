//! An inline question bubble anchored to the editor caret line. Questions are
//! sent only after the user presses Ask, using the configured provider.
use super::*;
use crate::{
    controls::{icon_button, lucide_icon, primary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::{EditorTarget, byte_at},
    services::app_services,
    store,
};
use nsh_base::{editor::EditorBlock, theme};
use open_deveco_core::ai::{AiContext, AiRequest, Task};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

const PROMPT_LIMIT: u32 = 4000;

#[derive(Clone)]
struct Snapshot {
    name: String,
    code: String,
    target: EditorTarget,
    path: PathBuf,
    anchor_line: u32,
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
    prompt: String,
    answer: String,
    error: String,
    pending: Option<std::rc::Rc<Job>>,
    revision: u64,
}

impl Session {
    fn clear(&mut self) {
        *self = Self {
            id: self.id.wrapping_add(1),
            ..Default::default()
        };
    }
}

fn session() -> Signal<Session> {
    crate::projects::local::<Session>()
}

pub(crate) fn active(split: bool) -> bool {
    session().with(|s| {
        s.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.target
                == (if split {
                    EditorTarget::Split
                } else {
                    EditorTarget::Primary
                })
                && snapshot.target.visible()
                && store::pane_path(split).as_ref() == Some(&snapshot.path)
        })
    })
}

pub(crate) fn begin() {
    if crate::modals::is_open() || !crate::editor::editing::writable() {
        return;
    }
    let target = EditorTarget::active();
    if !target.visible() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let Some(index) = target.index() else {
        return;
    };
    let Some(file) = store::plugin_file(index) else {
        return;
    };
    let original = store::format::display(file.content.unwrap_or_default());
    if api.value() != original.as_str() {
        return;
    }
    let Some(caret) = api.selections().last().copied() else {
        return;
    };
    let start = caret.anchor.min(caret.head);
    let end = caret.anchor.max(caret.head);
    let Some(first) = byte_at(&original, start) else {
        return;
    };
    let last = if start == end {
        first
    } else {
        let Some(last) = byte_at(&original, end) else {
            return;
        };
        last
    };
    let selected = &original[first..last];
    let code = if selected.trim().is_empty() {
        original.to_string()
    } else {
        selected.to_owned()
    };
    let snapshot = Snapshot {
        name: file.display_name.to_string(),
        code,
        target,
        path: file.full_path,
        anchor_line: caret.head.line,
    };
    session().update(|s| {
        s.clear();
        s.snapshot = Some(snapshot);
        s.revision = s.revision.wrapping_add(1);
    });
}

pub(crate) fn close(id: u64) {
    let state = session();
    let snapshot = state.with_untracked(|s| {
        if s.id != id {
            return None;
        }
        s.snapshot.clone()
    });
    let Some(snapshot) = snapshot else {
        return;
    };
    state.update(Session::clear);
    if snapshot.target.visible()
        && store::pane_path(snapshot.target == EditorTarget::Split).as_ref() == Some(&snapshot.path)
    {
        snapshot.target.focused();
        snapshot.target.focus_source();
    }
}

pub(crate) fn cancel() {
    let id = session().with_untracked(|s| s.id);
    if session().with_untracked(|s| s.snapshot.is_some()) {
        close(id);
    }
}

fn fail(message: impl Into<String>) {
    session().update(|s| {
        s.error = message.into();
        s.revision = s.revision.wrapping_add(1);
    });
}

pub(crate) fn submit(id: u64) {
    let Some((snapshot, prompt)) = session().with_untracked(|s| {
        if s.id != id || s.pending.is_some() || s.prompt.trim().is_empty() {
            return None;
        }
        Some((s.snapshot.clone()?, s.prompt.trim().to_owned()))
    }) else {
        return;
    };
    let Some(service) = app_services().ai else {
        return fail(nsh_core::t!("ai.unavailable"));
    };
    let settings = service.settings();
    if !settings.enabled {
        store::state().update(|s| s.open_tool(store::RightPanelTab::Assistant));
        super::page(super::Page::Model);
        return fail(nsh_core::t!("ai.off"));
    }
    let Ok(provider) = service.provider() else {
        return fail(nsh_core::t!("ai.unavailable"));
    };
    let knowledge = super::knowledge::retrieve(&prompt);
    let request = AiRequest {
        task: Task::Ask,
        prompt,
        context: AiContext {
            file_name: snapshot.name,
            code: snapshot.code,
            knowledge,
            ..Default::default()
        },
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, result) = mpsc::channel();
    session().update(|s| {
        s.error.clear();
        s.answer.clear();
        s.pending = Some(std::rc::Rc::new(Job {
            result,
            cancel: cancel.clone(),
        }));
        s.revision = s.revision.wrapping_add(1);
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
        match result {
            Ok(reply) => s.answer = reply,
            Err(error) => s.error = error,
        }
        s.revision = s.revision.wrapping_add(1);
    });
}

pub(crate) fn blocks(
    split: bool,
    source: Memo<SharedString>,
    path: Memo<Option<PathBuf>>,
) -> Vec<EditorBlock> {
    session().with(|s| {
        let Some(snapshot) = s.snapshot.as_ref() else {
            return Vec::new();
        };
        if snapshot.target
            != (if split {
                EditorTarget::Split
            } else {
                EditorTarget::Primary
            })
            || path.get().as_ref() != Some(&snapshot.path)
        {
            return Vec::new();
        }
        let _ = source.get();
        let line = snapshot.anchor_line;
        let height = if !s.answer.is_empty() || !s.error.is_empty() {
            196.
        } else {
            84.
        };
        vec![EditorBlock::above(
            format!("aiq:{}:{}", s.id, s.revision),
            line,
            px(height),
        )]
    })
}

fn frame() -> View {
    view()
        .size_full()
        .min_w(px(0.))
        .flex_col()
        .rounded(px(5.))
        .border_1()
        .border_color(|| theme().ring)
        .bg(|| theme().popover)
        .px_2()
        .py_1()
        .gap_1()
}

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
}

pub(crate) fn render(block: &EditorBlock) -> AnyElement {
    let id = session().with_untracked(|s| s.id);
    if !block.id.starts_with(&format!("aiq:{id}:")) {
        return view().into_element();
    }
    let field = element_ref();
    let group = element_ref();
    let focused = signal(false);
    group.on_focus_in(move || focused.set(true));
    group.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            crate::bind_main_shortcut("escape", move || close(id));
        }
    });
    nsh_core::element::after_render(move || field.focus());
    let pending = computed(|| session().with(|s| s.pending.is_some()));
    frame()
        .element_ref(&group)
        .test_id("ai-question")
        .child(
            row()
                .child(lucide_icon(Lucide::MessageCircleQuestionMark, 16., || {
                    color(theme().ring)
                }))
                .child(
                    text_field()
                        .element_ref(&field)
                        .test_id("ai-question-input")
                        .label(tr("ai.inline_question"))
                        .placeholder(tr_string("ai.inline_question_hint"))
                        .max_length(PROMPT_LIMIT)
                        .min_w(px(0.))
                        .flex_1()
                        .readonly(move || pending.get())
                        .value(|| session().with(|s| s.prompt.clone()))
                        .on_change(move |value: &str| {
                            session().update(|s| {
                                if s.id == id && s.pending.is_none() {
                                    s.prompt = value.to_owned();
                                    s.error.clear();
                                }
                            })
                        })
                        .on_submit(move |_: &str| submit(id)),
                )
                .child(when(
                    move || !pending.get(),
                    move || {
                        primary_button(tr("ai.inline_question_ask"), move || submit(id))
                            .test_id("ai-question-ask")
                            .disabled(|| session().with(|s| s.prompt.trim().is_empty()))
                    },
                ))
                .child(when(
                    move || pending.get(),
                    move || {
                        icon_button(
                            Lucide::Square,
                            tr("ai.stop"),
                            || false,
                            move || {
                                session().update(|s| {
                                    if s.id == id {
                                        s.pending = None;
                                        s.revision = s.revision.wrapping_add(1);
                                    }
                                });
                                field.focus();
                            },
                        )
                        .test_id("ai-question-stop")
                    },
                ))
                .child(
                    icon_button(
                        Lucide::X,
                        tr("ai.close_inline"),
                        || false,
                        move || close(id),
                    )
                    .test_id("ai-question-close"),
                ),
        )
        .child(when(
            move || session().with(|s| !s.answer.is_empty()),
            move || {
                scroll().w_full().flex_1().min_h(px(0.)).child(
                    text(|| session().with(|s| SharedString::from(s.answer.clone())))
                        .test_id("ai-question-answer")
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
            },
        ))
        .child(
            text(|| {
                session().with(|s| {
                    if s.error.is_empty() {
                        tr("ai.question_notice")()
                    } else {
                        SharedString::from(s.error.clone())
                    }
                })
            })
            .test_id("ai-question-notice")
            .w_full()
            .text_size(px(11.))
            .text_color(|| {
                if session().with(|s| s.error.is_empty()) {
                    theme().muted_foreground
                } else {
                    theme().destructive
                }
            }),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use crate::controls::secondary_button;
    use nsh_core::prelude::*;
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
                request.context.code.clone(),
            ));
            emit("Use LazyForEach for long lists.");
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
    }

    impl AiService for MockService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            Ok(self.provider.clone())
        }
        fn settings(&self) -> AiSettings {
            AiSettings {
                enabled: true,
                model: "mock".into(),
                ..Default::default()
            }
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
    fn QuestionHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor_arkts("let items = [];\nconst total = 1");
        crate::workbench::bind(false);
        let _poll = set_interval(Duration::from_millis(10), crate::store::ai::poll);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Open question", || {
                if let Some((_, api)) = crate::plugins::EditorTarget::active().api() {
                    api.set_selections(vec![nsh_base::editor::EditorSelection::caret(
                        nsh_base::editor::EditorPosition::new(0, 0),
                    )]);
                }
                super::begin();
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn inline_question_streams_answers_in_editor_without_uploading_early() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let provider = Arc::new(MockProvider::default());
        crate::services::set_app_services(AppServices {
            ai: Some(Arc::new(MockService {
                provider: provider.clone(),
            })),
            ..old
        });
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<QuestionHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(980.), px(700.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.wait_for("Open question")?;
        app.press("Open question")?;
        app.wait_for("id:ai-question-input")?;
        assert!(provider.requests.lock().unwrap().is_empty());
        app.type_text("id:ai-question-input", "Should I use LazyForEach?")?;
        app.press("id:ai-question-ask")?;
        app.wait_until("question request", Duration::from_secs(2), |_| {
            !provider.requests.lock().unwrap().is_empty()
        })?;
        {
            let requests = provider.requests.lock().unwrap();
            assert_eq!(requests[0].0, Task::Ask);
            assert!(requests[0].1.contains("LazyForEach"));
            assert!(requests[0].2.contains("let items = [];"));
        }
        app.wait_for("Use LazyForEach for long lists.")?;
        app.press("id:ai-question-close")?;
        app.wait_for_gone("id:ai-question-input", Duration::from_secs(1))
    }
}
