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
