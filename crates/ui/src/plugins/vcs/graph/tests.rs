use super::*;
use nsh_testing::Headless;

fn init() {
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
}

#[component]
fn DenseHistory() -> impl IntoElement {
    init();
    let entry = |name: &str, count: usize| pages::Entry {
        root: "app".into(),
        scope: 0,
        graph: GraphRow {
            timestamp: 0,
            parents: (0..count).map(|n| format!("parent-{n}")).collect(),
            refs: "HEAD -> main, origin/main".into(),
            commit: vcs::Commit {
                id: name.into(),
                author: "Author".into(),
                date: "2026-04-12T22:32:00+08:00".into(),
                message: format!("Keep {name} readable in a narrow panel"),
            },
        },
    };
    crate::projects::local::<Log>().update(|s| {
        s.rows = Arc::new(vec![entry("tip", 12), entry("parent-0", 0)]);
    });
    view().size_full().child(commits())
}

#[test]
fn graph_scrolls_as_one_table_and_preserves_the_subject_with_many_lanes() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DenseHistory>());
    config.viewport = nsh_engine::Size::new(px(344.), px(208.));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:git.subject.0")?;
    let screen = app.screen();
    let subject = screen.layout("id:git.subject.0")?.unwrap().bounds;
    let rows = screen.layout("id:git.log.rows")?.unwrap().bounds;
    assert!(subject.size.width >= px(180.), "{subject:?}");
    assert!(rows.size.width > px(344.), "{rows:?}");
    assert_eq!(
        screen
            .layout("id:git.timestamp.0")?
            .unwrap()
            .bounds
            .origin
            .x,
        screen
            .layout("id:git.timestamp.1")?
            .unwrap()
            .bounds
            .origin
            .x
    );
    Ok(())
}

#[component]
fn RevisionFiles() -> impl IntoElement {
    init();
    let rows = crate::controls::rows::Rows::new();
    let selected = signal(String::new());
    let mut list = view().size_full().flex_col();
    for (index, name) in ["Index.ets", "Other.ets"].into_iter().enumerate() {
        list = list.child(history_file(
            rows,
            index,
            &VcsChange {
                path: format!("pages/{name}"),
                status: ChangeKind::Modified,
                previous: None,
                staged: false,
                message: String::new(),
            },
            move |jump| {
                let mode = if jump { "source" } else { "diff" };
                selected.set(format!("{mode} {name}"));
            },
            move || selected.set(format!("working {name}")),
        ));
    }
    list.child(text(move || selected.get()))
}

#[test]
fn revision_file_press_previews_while_double_press_and_f4_open_source() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RevisionFiles>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    let mut app = Headless::start(config).unwrap();
    let first = "id:git.history.file.0";
    app.wait_for(first)?;
    app.press(first)?;
    app.wait_for("diff Index.ets")?;
    app.press(first)?;
    app.wait_for("source Index.ets")?;
    app.press_key("down")?;
    app.press_key("f4")?;
    app.wait_for("source Other.ets")?;
    app.press_key("mod+d")?;
    app.wait_for("diff Other.ets")?;
    app.right_click(first)?;
    app.press("Compare with Working Tree")?;
    app.wait_for("working Index.ets")
}

#[test]
fn log_arrows_select_consecutive_commits_and_keep_the_table_mounted() -> Result<(), String> {
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DenseHistory>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(cfg).unwrap();
    let first = "id:git.log.row.0";
    app.wait_for(first)?;
    let original = app.screen().id(first)?;
    app.press(first)?;
    assert!(app.screen().selected(first)?);
    app.press_key("down")?;
    assert!(app.screen().selected("id:git.log.row.1")?);
    app.press_key("up")?;
    assert_eq!(app.screen().id(first)?, original);
    assert!(app.screen().selected(first)?);
    Ok(())
}

#[component]
fn JumpHarness() -> impl IntoElement {
    init();
    view()
        .size_full()
        .flex_col()
        .child(log_filters())
        .child(text(|| {
            crate::projects::local::<Log>()
                .with(|s| format!("Jump {} {}", s.filter.search.jump, s.filter.search.text))
        }))
}

#[test]
fn jump_accepts_a_hash_without_losing_its_mode_on_input() -> Result<(), String> {
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<JumpHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(1120.), px(660.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("id:git.log.jump")?;
    app.press("id:git.log.jump")?;
    app.wait_for("id:git.log.jump_target")?;
    app.press_key("a")?;
    app.press_key("b")?;
    assert_eq!(
        app.screen().input_text("id:git.log.jump_target")?,
        Some("ab")
    );
    app.press_key("return")?;
    app.wait_for("Jump true ab")?;
    assert!(!app.screen().matches("id:git.log.jump_target")?);
    app.press("id:git.log.jump")?;
    app.wait_for("id:git.log.jump_target")?;
    app.press_key("x")?;
    app.press_key("escape")?;
    app.wait_for("Jump true ab")
}

#[component]
fn PinnedHistory() -> impl IntoElement {
    init();
    let root = PathBuf::from("repo");
    let entry = pages::Entry {
        root: root.clone(),
        scope: 0,
        graph: GraphRow {
            timestamp: 0,
            parents: vec![],
            refs: String::new(),
            commit: vcs::Commit {
                id: "tip".into(),
                author: "name".into(),
                date: "date".into(),
                message: "tip".into(),
            },
        },
    };
    crate::projects::local::<Log>().update(|s| {
        s.rows = Arc::new(vec![entry]);
        s.selected_root = root;
        s.selected = Some("tip".into());
        s.compare = Some("base".into());
    });
    view().size_full().child(dynamic(files))
}

#[test]
fn unpin_from_a_different_commit_clears_the_comparison() -> Result<(), String> {
    let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        PinnedHistory,
    >()))
    .unwrap();
    app.wait_for("base → tip")?;
    app.press("Unpin comparison base")?;
    app.wait_for("Pin or unpin comparison base")?;
    assert!(!app.screen().matches("base → tip")?);
    Ok(())
}

#[component]
fn InlineBranchHarness() -> impl IntoElement {
    untracked(|| {
        crate::projects::test_scope();
        init();
    });
    let creating = signal(false);
    view()
        .size_full()
        .flex_col()
        .child(secondary_button("Open branch", move || {
            crate::projects::local::<Draft>().update(|d| d.branch = "main".into());
            creating.set(true);
        }))
        .child(when(
            move || creating.get(),
            move || crate::plugins::vcs::panel::branch_form(Some(creating)),
        ))
}

#[test]
fn escape_after_editing_the_prefilled_branch_closes_once() -> Result<(), String> {
    let mut cfg =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<InlineBranchHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(920.), px(680.));
    let mut app = Headless::start(cfg).unwrap();
    app.wait_for("Open branch")?;
    app.press("Open branch")?;
    app.wait_for("id:git.new-branch")?;
    app.press_key("2")?;
    assert_eq!(app.screen().input_text("id:git.new-branch")?, Some("2"));
    app.press_key("escape")?;
    app.wait_for_gone("id:git.new-branch", std::time::Duration::from_secs(1))?;
    app.press("Open branch")?;
    app.wait_for("id:git.new-branch")?;
    assert_eq!(app.screen().input_text("id:git.new-branch")?, Some("main"));
    Ok(())
}
