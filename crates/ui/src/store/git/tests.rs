use super::*;
use nsh_testing::Headless;
use open_deveco_core::plugin::vcs::GitLineChange;
use std::time::Duration;

fn snapshot() -> GitEditorInfo {
    let line = |start, added, original: &str| GitLineChange {
        start,
        added,
        removed: u32::from(!original.is_empty()),
        original: original.into(),
    };
    GitEditorInfo {
        changes: vec![line(1, 1, "old\n"), line(3, 1, ""), line(5, 0, "removed\n")],
        annotations: vec![],
    }
}

#[component]
fn EditedFile() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(LanguageOption::En);
    crate::plugins::initialize();
    seed_plugin_editor_arkts("one\nnew\nthree\ninserted\nfive\nsix");
    crate::projects::local::<Overlay>().update(|o| o.primary = Arc::new(snapshot()));
    assert!(editor_info(true).changes.is_empty());
    let marks = decorations(false);
    assert_eq!(marks.len(), 3);
    for (mark, color) in marks
        .iter()
        .zip(["bg-blue-500", "bg-green-500", "bg-red-500"])
    {
        assert!(
            mark.gutter.is_none(),
            "Git must not share the breakpoint strip"
        );
        let ruler = mark.overview_ruler.as_ref().unwrap();
        assert_eq!(ruler.lane, EditorOverviewRulerLane::Left);
        assert_eq!(ruler.class.as_deref(), Some(color));
    }
    view()
        .size_full()
        .flex_col()
        .child(text(|| format!("Breakpoints {}", pane_points(false).len())))
        .child(crate::editor::editor_pane())
}

#[test]
fn clicking_a_change_navigates_without_toggling_a_breakpoint() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EditedFile>());
    config.viewport = nsh_engine::Size::new(px(940.), px(530.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:git-change-2")?;
    app.press("id:git-change-2")?;
    app.wait_for("id:git-hunk-original")?;
    app.wait_for("Breakpoints 0")?;
    assert!(!app.screen().enabled("id:git-hunk-prev")?);
    assert!(app.screen().enabled("id:git-hunk-copy")?);
    assert!(!app.screen().enabled("id:git-hunk-stage")?);
    app.press_key("ctrl+alt+shift+down")?;
    app.wait_for("2 / 3")?;
    assert!(!app.screen().enabled("id:git-hunk-copy")?);
    app.press("id:git-hunk-next")?;
    app.wait_for("3 / 3")?;
    assert!(!app.screen().enabled("id:git-hunk-next")?);
    app.press("id:git-hunk-prev")?;
    app.wait_for("2 / 3")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:git-hunk-popup", Duration::from_secs(1))?;
    app.press_key("ctrl+alt+shift+up")?;
    app.wait_for("1 / 3")?;
    app.press("id:git-hunk-close")?;
    app.wait_for("Breakpoints 0")
}
