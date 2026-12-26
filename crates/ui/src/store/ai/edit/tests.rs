use super::*;
use crate::controls::secondary_button;
use nsh_base::editor::{EditorPosition, EditorSelection};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreError, CoreResult,
    ai::{AiProvider, AiRequest, AiService, AiSettings, McpTool, Task},
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn editor() -> Rc<EditorApi> {
    EditorTarget::Primary.api().unwrap().1
}

#[component]
fn Harness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor_arkts("one\ntwo\nthree");
    crate::workbench::bind(false);
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            format!("Buffer {}", store::active_content().replace('\n', "|"))
        }))
        .child(secondary_button("Open second", || {
            store::split_tab(1, store::SplitDirection::Down)
        }))
        .child(secondary_button("Inspect target", || {
            let s = Snapshot::capture().unwrap();
            assert_eq!(s.target, EditorTarget::Split);
            assert_eq!(s.path, Path::new("inactive.rs"));
            assert_eq!(s.original.as_str(), "abc");
            s.preview("changed", true);
        }))
        .child(secondary_button("Focus editor", || {
            editor().focus();
        }))
        .child(secondary_button("Review changes", || {
            let api = editor();
            api.set_selections(vec![EditorSelection::new(
                EditorPosition::new(0, 0),
                EditorPosition::new(2, 5),
            )]);
            let snapshot = Snapshot::capture().unwrap();
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(1, 1))]);
            snapshot.preview("ONE\ntwo\nTHREE", false);
        }))
        .child(secondary_button("Review multiline", || {
            let api = editor();
            api.set_selections(vec![EditorSelection::new(
                EditorPosition::new(0, 0),
                EditorPosition::new(2, 5),
            )]);
            let snapshot = Snapshot::capture().unwrap();
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(1, 1))]);
            snapshot.preview("ONE\nTWO\nthree", false);
        }))
        .child(secondary_button("Generate at caret", || {
            let api = editor();
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(1, 0))]);
            begin();
            let (send, result) = mpsc::channel();
            session().update(|s| {
                s.pending = Some(Rc::new(Job {
                    result,
                    cancel: Arc::new(AtomicBool::new(false)),
                    followup: false,
                }));
            });
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(2, 1))]);
            send.send(Ok("```ets\nnew \n```".to_owned())).unwrap();
            poll();
        }))
        .child(secondary_button("Change last line", || {
            editor().edit(vec![EditorEdit::new(
                EditorRange::new(EditorPosition::new(2, 0), EditorPosition::new(2, 5)),
                "local".to_owned(),
            )]);
        }))
        .child(secondary_button("Insert snippet", || {
            editor().set_selections(vec![EditorSelection::caret(EditorPosition::new(1, 2))]);
            insert("🌟");
        }))
        .child(secondary_button("Invoke batch accept", || {
            let id = session().with_untracked(|s| s.id);
            decide(id, None, true);
        }))
        .child(secondary_button("Accept second hunk directly", || {
            let id = session().with_untracked(|s| s.id);
            decide(id, Some(1), true);
        }))
        .child(text(|| {
            session().with(|s| {
                format!(
                    "ErrorState={:?}:{}",
                    s.error_hunk,
                    if s.error.is_empty() { "none" } else { "set" }
                )
            })
        }))
        .child(crate::editor::editor_pane())
        .child({
            let _poll = set_interval(Duration::from_millis(10), crate::store::ai::poll);
            view()
        })
}

fn start_editor() -> Result<Headless, String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = nsh_engine::Size::new(px(1050.), px(730.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Buffer one|two|three")?;
    Ok(app)
}

#[test]
fn split_review_captures_and_applies_only_the_focused_document() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Open second")?;
    app.wait_for("Buffer abc")?;
    app.press("Inspect target")?;
    app.wait_for("id:ai-accept-0")?;
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer changed")?;
    app.press("id:editor-tab-0")?;
    app.wait_for("Buffer one|two|three")
}

#[test]
fn inline_shortcut_opens_and_escape_restores_editor() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Focus editor")?;
    app.press_key("mod+i")?;
    app.wait_for("0/8000")?;
    assert!(!app.screen().enabled("id:ai-submit")?);
    app.press_key("x")?;
    app.wait_for("1/8000")?;
    assert!(app.screen().enabled("id:ai-submit")?);
    app.press_key("escape")?;
    app.wait_for_gone("id:ai-instruction", Duration::from_secs(1))?;
    app.press_key("mod+i")?;
    app.wait_for("0/8000")?;
    app.press("id:ai-close")?;
    app.wait_for("Buffer one|two|three")
}

#[test]
fn cursor_movement_preserves_the_selection_and_accepting_one_hunk_is_undoable() -> Result<(), String>
{
    let mut app = start_editor()?;
    app.press("Review changes")?;
    app.wait_for("id:ai-reject-1")?;
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer ONE|two|three")?;
    // The buffer can update before the editor moves the remaining hunk to slot 0.
    app.wait_for("1 / 1")?;
    app.wait_for_gone("id:ai-review-1", Duration::from_secs(1))?;
    app.press("id:ai-reject-0")?;
    app.wait_for_gone("id:ai-review-0", Duration::from_secs(1))?;
    app.press_key("mod+z")?;
    app.wait_for("Buffer one|two|three")?;
    app.press("Insert snippet")?;
    app.wait_for("Buffer one|tw🌟o|three")
}

#[test]
fn accept_all_does_not_partially_apply_a_conflicting_plan() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Review changes")?;
    app.wait_for("id:ai-accept-1")?;
    assert!(app.screen().enabled("id:ai-accept-all-0")?);
    assert!(app.screen().enabled("id:ai-accept-all-1")?);
    app.press("Change last line")?;
    app.wait_for("Buffer one|two|local")?;
    assert!(!app.screen().enabled("id:ai-accept-1")?);
    assert!(app.screen().enabled("id:ai-accept-0")?);
    assert!(!app.screen().enabled("id:ai-accept-all-0")?);
    assert!(!app.screen().enabled("id:ai-accept-all-1")?);
    app.wait_for("id:ai-conflict-hint-0")?;
    app.wait_for("id:ai-locate-conflict-0")?;
    assert_eq!(
        app.screen()
            .count("id:ai-review-0 >> text:/The target changed/")?,
        0
    );
    app.wait_for("id:ai-review-1 >> text:/The target changed/")?;
    app.press("Invoke batch accept")?;
    app.wait_for("Buffer one|two|local")?;
    app.wait_for("ErrorState=None:none")?;
    assert_eq!(
        app.screen()
            .count("id:ai-review-0 >> text:/The target changed/")?,
        0
    );
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer ONE|two|local")?;
    // The buffer can update before the editor moves the remaining hunk to slot 0.
    app.wait_for("1 / 1")?;
    app.wait_for_gone("id:ai-review-1", Duration::from_secs(1))?;
    app.press("id:ai-reject-0")?;
    app.wait_for_gone("id:ai-review-0", Duration::from_secs(1))?;
    app.press_key("mod+z")?;
    app.wait_for("Buffer one|two|local")
}

#[test]
fn an_inline_reply_uses_the_original_caret_even_after_a_move() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Generate at caret")?;
    app.wait_for("id:ai-accept-0")?;
    app.wait_for("Buffer one|two|three")?;
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer one|new two|three")
}

#[test]
fn accepting_all_changes_is_one_editor_undo() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Review changes")?;
    app.wait_for("id:ai-accept-all-0")?;
    app.press("id:ai-accept-all-0")?;
    app.wait_for("Buffer ONE|two|THREE")?;
    app.press_key("mod+z")?;
    app.wait_for("Buffer one|two|three")
}

#[test]
fn new_file_requires_a_relative_text_path_inside_the_workspace() {
    let root = Path::new("MyApp");
    assert_eq!(
        destination(root, "entry/Index.ets"),
        Some(root.join("entry/Index.ets"))
    );
    for invalid in [
        "",
        " ",
        "..",
        "/tmp/File.ets",
        "src/../../file",
        "src/",
        "entry\\Index.ets",
        "C:/file.ts",
        "icon.png",
    ] {
        assert_eq!(destination(root, invalid), None, "{invalid:?}");
    }
    assert_eq!(destination(Path::new(""), "Index.ets"), None);
}

#[derive(Default)]
struct MockProvider {
    requests: Mutex<Vec<(open_deveco_core::ai::Task, String, String)>>,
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
        if request.prompt.contains("LazyForEach") {
            emit("```ets\nLazyForEach\nTWO\nthree\n```");
        } else if request.prompt.contains("EmbeddedBackticks") {
            emit(
                "Intro\n```ets\nconst literal = \"before ``` after\";\n/*\n * ```\n */\nconst tail = 9;\n```\nOutro",
            );
        } else if request.prompt.contains("FourBackticks") {
            emit("````ets\n```ets\nconst nested = 4;\n```\n````\n");
        } else if request.prompt.contains("UnclosedFence") {
            emit("Intro\n```ets\nconst trap = \"```\";\nconst unclosed = 1;");
        } else {
            emit("```ets\nONE\nTWO\nthree\n```");
        }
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

fn mock_services() -> (Arc<MockProvider>, Restore) {
    let old = crate::services::default_services();
    let restore = Restore(old.clone());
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
    (provider, restore)
}

#[test]
fn further_edit_refines_pending_diff_and_accept_part_applies_one_line() -> Result<(), String> {
    let (provider, _restore) = mock_services();
    let mut app = start_editor()?;
    app.press("Review multiline")?;
    app.wait_for("id:ai-accept-part-0-0")?;
    app.type_text("id:ai-further-input", "改用 LazyForEach")?;
    app.press("id:ai-further-0")?;
    app.wait_until("further edit request", Duration::from_secs(2), |_| {
        !provider.requests.lock().unwrap().is_empty()
    })?;
    {
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests[0].0, Task::Edit);
        assert!(requests[0].1.contains("LazyForEach"));
        assert!(requests[0].2.contains("ONE"));
        assert!(requests[0].2.contains("TWO"));
    }
    app.wait_for("LazyForEach")?;
    app.press("id:ai-accept-part-0-0")?;
    app.wait_for("Buffer LazyForEach|two|three")?;
    app.wait_for("id:ai-reject-0")?;
    app.press("id:ai-reject-0")?;
    app.wait_for("Buffer LazyForEach|two|three")
}

#[test]
fn hunk_shortcuts_step_accept_selected_and_escape_closes() -> Result<(), String> {
    let mut app = start_editor()?;
    app.press("Review changes")?;
    app.wait_for("id:ai-review-0")?;
    app.wait_for("id:ai-review-1")?;
    app.press("Focus editor")?;
    app.press_key("alt+down")?;
    app.press_key("mod+enter")?;
    app.wait_for("Buffer one|two|THREE")?;
    app.wait_for_gone("id:ai-review-1", Duration::from_secs(1))?;
    app.press("Focus editor")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:ai-review-0", Duration::from_secs(1))?;
    app.wait_for("Buffer one|two|THREE")
}

#[test]
fn inline_edit_preserves_embedded_backticks_four_ticks_and_rejects_unclosed() -> Result<(), String>
{
    let (_provider, _restore) = mock_services();
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.viewport = nsh_engine::Size::new(px(1050.), px(730.));
    let mut app = nsh_testing::Headless::start(config).unwrap();
    app.wait_for("Buffer one|two|three")?;

    // 1. Embedded triple backticks in string literal and comment must not truncate code.
    app.press("Focus editor")?;
    app.press_key("mod+a")?;
    app.press_key("mod+i")?;
    app.wait_for("id:ai-instruction")?;
    app.type_text("id:ai-instruction", "EmbeddedBackticks")?;
    app.press("id:ai-submit")?;
    app.wait_for("id:ai-accept-0")?;
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer const literal = \"before ``` after\";|/*| * ```| */|const tail = 9;")?;

    // 2. Outer four-backtick fence wraps inner triple-backtick markdown lines verbatim.
    app.press("Focus editor")?;
    app.press_key("mod+a")?;
    app.press_key("mod+i")?;
    app.wait_for("id:ai-instruction")?;
    app.type_text("id:ai-instruction", "FourBackticks")?;
    app.press("id:ai-submit")?;
    app.wait_for("id:ai-accept-0")?;
    app.press("id:ai-accept-0")?;
    app.wait_for("Buffer ```ets|const nested = 4;|```")?;

    // 3. Unclosed fence containing inline backticks must fail cleanly without partial diff.
    app.press("Focus editor")?;
    app.press_key("mod+a")?;
    app.press_key("mod+i")?;
    app.wait_for("id:ai-instruction")?;
    app.type_text("id:ai-instruction", "UnclosedFence")?;
    app.press("id:ai-submit")?;
    app.wait_for("Expected one complete code block. Adjust the prompt and retry.")?;
    assert_eq!(app.screen().count("id:ai-accept-0")?, 0);
    assert_eq!(app.screen().count("id:ai-accept-all-0")?, 0);
    app.press("id:ai-close")?;
    app.wait_for_gone("id:ai-instruction", Duration::from_secs(1))?;
    app.wait_for("Buffer ```ets|const nested = 4;|```")
}

#[component]
fn MultiHunkConflictHarness() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor_arkts("alpha\nkeep1\nbeta\nkeep2\ngamma");
    crate::workbench::bind(false);
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            format!("Buffer {}", store::active_content().replace('\n', "|"))
        }))
        .child(text(|| {
            session().with(|s| format!("Selected={}", s.selected))
        }))
        .child(text(|| {
            session().with(|s| {
                format!(
                    "ErrorState={:?}:{}",
                    s.error_hunk,
                    if s.error.is_empty() { "none" } else { "set" }
                )
            })
        }))
        .child(secondary_button("Focus editor", || {
            editor().focus();
        }))
        .child(secondary_button("Review three changes", || {
            let api = editor();
            api.set_selections(vec![EditorSelection::new(
                EditorPosition::new(0, 0),
                EditorPosition::new(4, 5),
            )]);
            let snapshot = Snapshot::capture().unwrap();
            api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 0))]);
            snapshot.preview("ALPHA\nkeep1\nBETA\nkeep2\nGAMMA", false);
        }))
        .child(secondary_button("Edit middle hunk", || {
            editor().edit(vec![EditorEdit::new(
                EditorRange::new(EditorPosition::new(2, 0), EditorPosition::new(2, 4)),
                "local".to_owned(),
            )]);
        }))
        .child(secondary_button("Invoke batch accept", || {
            let id = session().with_untracked(|s| s.id);
            decide(id, None, true);
        }))
        .child(secondary_button("Accept hunk two directly", || {
            let id = session().with_untracked(|s| s.id);
            decide(id, Some(1), true);
        }))
        .child(crate::editor::editor_pane())
        .child({
            let _poll = set_interval(Duration::from_millis(10), crate::store::ai::poll);
            view()
        })
}

#[test]
fn partial_conflict_disables_all_accept_all_isolates_errors_and_recovers_across_themes()
-> Result<(), String> {
    let gone = Duration::from_secs(1);
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MultiHunkConflictHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.color_scheme = scheme;
        config.viewport = nsh_engine::Size::new(px(1100.), px(900.));
        let mut app = nsh_testing::Headless::start(config).expect("multi-hunk conflict workspace");
        app.wait_for("Buffer alpha|keep1|beta|keep2|gamma")?;

        app.press("Review three changes")?;
        app.wait_for("id:ai-accept-2")?;
        for idx in 0..3 {
            assert!(app.screen().enabled(&format!("id:ai-accept-{idx}"))?);
            assert!(app.screen().enabled(&format!("id:ai-accept-all-{idx}"))?);
        }

        // Edit the middle hunk so only hunk #2 (index 1) conflicts.
        app.press("Edit middle hunk")?;
        app.wait_for("Buffer alpha|keep1|local|keep2|gamma")?;
        app.wait_for("id:ai-conflict-hint-0")?;
        app.wait_for("id:ai-conflict-hint-2")?;
        for idx in 0..3 {
            assert!(
                !app.screen().enabled(&format!("id:ai-accept-all-{idx}"))?,
                "expected id:ai-accept-all-{idx} disabled on {scheme:?}"
            );
        }
        assert!(app.screen().enabled("id:ai-accept-0")?);
        assert!(!app.screen().enabled("id:ai-accept-1")?);
        assert!(app.screen().enabled("id:ai-reject-1")?);
        assert!(app.screen().enabled("id:ai-accept-2")?);

        // Healthy hunks show the conflict hint/locator naming #2 without any false ai.stale error.
        assert_eq!(
            app.screen()
                .count("id:ai-review-0 >> text:/The target changed/")?,
            0
        );
        assert_eq!(
            app.screen()
                .count("id:ai-review-2 >> text:/The target changed/")?,
            0
        );
        app.wait_for("id:ai-review-1 >> text:/The target changed/")?;
        app.wait_for("id:ai-conflict-hint-0 >> text:/#2/")?;

        // Locate Conflict selects the conflicting hunk; defense-in-depth batch and mod+enter
        // calls neither mutate the buffer nor show false ai.stale on healthy hunks.
        app.press("id:ai-locate-conflict-0")?;
        app.wait_for("Selected=1")?;
        app.press("Invoke batch accept")?;
        app.press("Accept hunk two directly")?;
        app.wait_for("ErrorState=Some(1):set")?;
        app.press("Focus editor")?;
        app.press_key("mod+enter")?;
        app.wait_for("Buffer alpha|keep1|local|keep2|gamma")?;
        assert_eq!(
            app.screen()
                .count("id:ai-review-0 >> text:/The target changed/")?,
            0
        );
        assert_eq!(
            app.screen()
                .count("id:ai-review-2 >> text:/The target changed/")?,
            0
        );

        // Rejecting the conflicting hunk clears the conflict and re-enables Accept All for the
        // remaining healthy hunks, which then apply in one undoable transaction.
        app.press("id:ai-reject-1")?;
        app.wait_for("ErrorState=None:none")?;
        app.wait_for_gone("id:ai-review-2", gone)?;
        app.wait_for_gone("id:ai-conflict-hint-0", gone)?;
        assert!(app.screen().enabled("id:ai-accept-all-0")?);
        assert!(app.screen().enabled("id:ai-accept-all-1")?);
        assert_eq!(app.screen().count("text:/The target changed/")?, 0);

        app.press("id:ai-accept-all-0")?;
        app.wait_for("Buffer ALPHA|keep1|local|keep2|GAMMA")?;
        app.wait_for_gone("id:ai-review-0", gone)?;

        app.press_key("mod+z")?;
        app.wait_for("Buffer alpha|keep1|local|keep2|gamma")?;
    }
    Ok(())
}
