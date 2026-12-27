//! Run the real NSH editor and worker over a syntax-only service. It must
//! select distinct parsers even for names that NSH aliases by default.
use super::*;
use nsh_base::{button, editor, editor::EditorPosition};
use nsh_core::prelude::*;
use nsh_testing::Headless;
use open_deveco_core::{
    CoreResult, PluginHighlight,
    plugin::{Language, Theme},
};

const IDS: &[&str] = &[
    "arkts",
    "typescript",
    "tsx",
    "javascript",
    "jsx",
    "c",
    "cpp",
    "rust",
    "json",
    "json5",
    "python",
    "go",
    "java",
    "html",
    "hml",
    "css",
    "bash",
    "yaml",
];
const EXTENSIONS: &[&str] = &[
    "ets", "ts", "tsx", "js", "jsx", "c", "cpp", "rs", "json", "json5", "py", "go", "java", "html",
    "hml", "css", "sh", "yaml", "demo",
];

struct Syntax;
impl SyntaxService for Syntax {
    fn languages(&self) -> &'static [&'static str] {
        IDS
    }
    fn language_for_path(&self, path: &Path) -> Option<&'static str> {
        let ext = path.extension()?.to_str()?;
        let index = EXTENSIONS.iter().position(|s| *s == ext)?;
        IDS.get(index).copied()
    }
    fn highlight(&self, id: &str, source: &str) -> CoreResult<Vec<PluginHighlight>> {
        Ok(vec![PluginHighlight {
            range: 0..source.len(),
            scope: format!("keyword.{id}"),
        }])
    }
}

struct Host(Arc<Catalog>);
impl PluginService for Host {
    fn catalog(&self) -> Arc<Catalog> {
        self.0.clone()
    }
}

#[component]
fn SyntaxEditor() -> impl IntoElement {
    register_language(&ARKTS_LANGUAGE);
    register_language(&JSON5_LANGUAGE);
    register_language(&HML_LANGUAGE);
    super::Overlay::initialize();
    let theme = Theme {
        id: "test".into(),
        syntax: IDS
            .iter()
            .copied()
            .chain(["plugin:demo"])
            .enumerate()
            .map(|(i, name)| (format!("keyword.{name}"), format!("#{i:06x}")))
            .collect(),
        ..Default::default()
    };
    let catalog = Arc::new(Catalog {
        generation: 11,
        languages: vec![Language {
            id: "demo".into(),
            extensions: vec!["demo".into()],
            grammar_wasm: "demo.wasm".into(),
            ..Default::default()
        }],
        active_theme: Some(theme.id.clone()),
        themes: vec![theme],
        ..Default::default()
    });
    let syntax: Arc<dyn SyntaxService> = Arc::new(Syntax);
    let plugins: Arc<dyn PluginService> = Arc::new(Host(catalog.clone()));
    bind_languages(&catalog, &syntax, &plugins);
    let selected = signal(0usize);
    let language = computed(move || {
        let ext = EXTENSIONS[selected.get()];
        let path = format!("source.{ext}");
        let class = if ext == "demo" {
            LanguageId::Plugin
        } else {
            LanguageId::builtin(Path::new(&path)).unwrap_or(LanguageId::PlainText)
        };
        resolve(Path::new(&path), class, syntax.as_ref(), plugins.as_ref())
    });
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(
            button()
                .on_press(move || selected.update(|i| *i += 1))
                .child(text("Next language")),
        )
        .child(text(move || {
            let ext = EXTENSIONS[selected.get()];
            if syntax_colors(11, language.get(), "hello").as_ref()
                == [(
                    EditorRange::new(EditorPosition::default(), EditorPosition::new(0, 5)),
                    Hsla::parse_hex(&format!("#{:06x}", selected.get()))
                        .unwrap()
                        .into(),
                )]
            {
                format!("Parsed {ext}")
            } else {
                format!("Waiting for {ext}")
            }
        }))
        .child(
            editor()
                .w_full()
                .h(px(180.0))
                .language(move || Some(SharedString::from(language.get())))
                .value(|| Some(SharedString::from("hello"))),
        )
}

#[test]
fn editor_routes_files_through_syntax_without_a_language_server() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        SyntaxEditor,
    >()))
    .expect("editor");
    for (index, ext) in EXTENSIONS.iter().enumerate() {
        if index > 0 {
            ui.press("Next language")?;
        }
        ui.wait_for(&format!("Parsed {ext}"))?;
    }
    Ok(())
}

#[component]
fn ProviderChange() -> impl IntoElement {
    register_language(&ARKTS_LANGUAGE);
    super::Overlay::initialize();
    let generation = signal(1u64);
    let bind = move |version: u64| {
        let syntax: Arc<dyn SyntaxService> = Arc::new(Syntax);
        let catalog = Arc::new(Catalog {
            generation: version,
            languages: vec![Language {
                id: "aux".into(),
                targets: vec!["arkts".into()],
                providers: vec!["semanticTokens".into()],
                ..Default::default()
            }],
            active_theme: Some("theme".into()),
            themes: vec![Theme {
                id: "theme".into(),
                syntax: [("keyword.arkts".into(), format!("#{version:06x}"))].into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let plugins: Arc<dyn PluginService> = Arc::new(Host(catalog.clone()));
        bind_languages(&catalog, &syntax, &plugins);
        generation.set(version);
    };
    bind(1);
    view()
        .size_full()
        .flex_col()
        .child(
            button()
                .on_press(move || bind(2))
                .child(text("Reload providers")),
        )
        .child(text(move || {
            let gen_id = generation.get();
            if syntax_colors(gen_id, "arkts", "let").as_ref()
                == [(
                    EditorRange::new(EditorPosition::default(), EditorPosition::new(0, 3)),
                    Hsla::parse_hex(&format!("#{gen_id:06x}")).unwrap().into(),
                )]
            {
                format!("Bound {gen_id}")
            } else {
                "Loading".into()
            }
        }))
        .child(
            editor()
                .w_full()
                .h(px(180.))
                .language(|| Some(SharedString::from("arkts")))
                .value(|| Some(SharedString::from("let"))),
        )
}

#[test]
fn provider_reload_reparses_a_native_file_without_an_edit() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        ProviderChange,
    >()))
    .expect("providers");
    ui.wait_for("Bound 1")?;
    ui.press("Reload providers")?;
    ui.wait_for("Bound 2")
}

struct Switchable(std::sync::Mutex<Catalog>);
impl PluginService for Switchable {
    fn catalog(&self) -> Arc<Catalog> {
        Arc::new(self.0.lock().unwrap().clone())
    }
    fn set_theme(&self, theme: Option<&str>) -> Result<(), String> {
        let mut catalog = self.0.lock().unwrap();
        catalog.active_theme = theme.map(str::to_owned);
        catalog.generation += 1;
        Ok(())
    }
}

fn scheme(id: &str, color: &str) -> Theme {
    Theme {
        id: id.into(),
        syntax: [("keyword.arkts".into(), color.into())].into(),
        ..Default::default()
    }
}

fn arkts(value: impl Fn() -> SharedString + 'static) -> impl IntoElement {
    editor()
        .w_full()
        .h(px(180.))
        .language(|| Some(SharedString::from("arkts")))
        .value(move || Some(value()))
}

#[component]
fn ThemeSwitch() -> impl IntoElement {
    crate::plugins::initialize();
    register_ide_languages();
    let mut body = view().size_full().flex_col();
    for id in ["Compact", "Alpha", "Default"] {
        body = body.child(button().child(text(id)).on_press(move || {
            crate::theme::persist(None, (id != "Default").then(|| id.into())).unwrap();
        }));
    }
    body.child(text(|| {
        let catalog = crate::plugins::catalog();
        let generation = catalog.generation;
        let tint = syntax_colors(generation, "arkts", "let")
            .first()
            .map(|(_, c)| c.color.to_hex());
        let old =
            crate::projects::local::<Option<Bindings>>().with(|b| b.as_ref().map(|b| b.generation));
        if old != Some(generation) {
            return "Stale".to_string();
        }
        format!(
            "Scheme {generation} {}",
            tint.as_deref().unwrap_or("native")
        )
    }))
    .child(arkts(|| "let".into()))
}

#[test]
fn changing_the_plugin_theme_rebinds_open_editors_and_preserves_alpha() -> Result<(), String> {
    use crate::services::set_app_services;
    use open_deveco_core::AppServices;
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }
    let old = app_services();
    let _restore = Restore(old.clone());
    set_app_services(AppServices {
        syntax: Arc::new(Syntax),
        plugins: Arc::new(Switchable(std::sync::Mutex::new(Catalog {
            themes: vec![scheme("Compact", "#abc"), scheme("Alpha", "#01020380")],
            ..Default::default()
        }))),
        ..old
    });
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        ThemeSwitch,
    >()))
    .unwrap();
    ui.wait_for("Scheme 0 native")?;
    ui.press("Compact")?;
    ui.wait_for("Scheme 1 #AABBCC")?;
    ui.press("Alpha")?;
    ui.wait_for("Scheme 2 #01020380")?;
    ui.press("Default")?;
    ui.wait_for("Scheme 3 native")?;
    ui.press("Compact")?;
    ui.wait_for("Scheme 4 #AABBCC")
}

fn project_editor(
    generation: u64,
    color: &'static str,
    source: Signal<SharedString>,
) -> impl IntoElement {
    crate::projects::test_scope();
    register_language(&ARKTS_LANGUAGE);
    super::Overlay::initialize();
    let catalog = Arc::new(Catalog {
        generation,
        themes: vec![scheme("Local", color)],
        active_theme: Some("Local".into()),
        ..Default::default()
    });
    let syntax: Arc<dyn SyntaxService> = Arc::new(Syntax);
    let plugins: Arc<dyn PluginService> = Arc::new(Host(catalog.clone()));
    bind_languages(&catalog, &syntax, &plugins);
    view()
        .w_full()
        .flex_col()
        .child(text(move || {
            let source = source.get();
            let spans = syntax_colors(generation, "arkts", &source);
            if spans
                .first()
                .is_some_and(|(_, tint)| tint.color.to_hex() == color)
            {
                format!("Project {generation} colored {source}")
            } else {
                format!("Loading {generation}")
            }
        }))
        .child(arkts(move || source.get()))
}

#[component]
fn ProjectEditors() -> impl IntoElement {
    let secondary = signal(false);
    let source = signal(SharedString::from("first"));
    view()
        .size_full()
        .flex_col()
        .child(project_editor(11, "#AA0000", source))
        .child(
            button()
                .child(text("Second window"))
                .on_press(move || secondary.set(true)),
        )
        .child(button().child(text("Edit first")).on_press(move || {
            source.set(if secondary.get_untracked() {
                "both".into()
            } else {
                "alone".into()
            });
        }))
        .child(
            crate::project_window("second".into(), String::from("Second"))
                .open(move || secondary.get())
                .content(move || {
                    view()
                        .size_full()
                        .flex_col()
                        .child(project_editor(12, "#00BB00", signal("first".into())))
                        .child(
                            button()
                                .child(text("Close second"))
                                .on_press(move || secondary.set(false)),
                        )
                }),
        )
}

#[test]
fn a_second_project_cannot_replace_or_destroy_the_first_editors_mailbox() -> Result<(), String> {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProjectEditors>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    let mut ui = Headless::start(config).unwrap();
    ui.wait_for("Project 11 colored first")?;
    ui.press("Second window")?;
    ui.wait_for("Project 12 colored first")?;
    ui.press("Edit first")?;
    ui.wait_for("Project 11 colored both")?;
    ui.press("Close second")?;
    ui.wait_for_gone("Close second", Duration::from_secs(1))?;
    ui.press("Edit first")?;
    ui.wait_for("Project 11 colored alone")
}

struct ThousandLineSyntax;
impl SyntaxService for ThousandLineSyntax {
    fn languages(&self) -> &'static [&'static str] {
        IDS
    }
    fn language_for_path(&self, path: &Path) -> Option<&'static str> {
        Syntax.language_for_path(path)
    }
    fn highlight(&self, _id: &str, source: &str) -> CoreResult<Vec<PluginHighlight>> {
        let mut spans = Vec::new();
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            let trimmed = line.strip_suffix('\n').unwrap_or(line);
            if let Some(comment_at) = trimmed.find("//") {
                if comment_at >= 3 {
                    spans.push(PluginHighlight {
                        range: offset..offset + 3,
                        scope: "keyword".into(),
                    });
                }
                spans.push(PluginHighlight {
                    range: offset + comment_at..offset + trimmed.len(),
                    scope: "comment".into(),
                });
            }
            offset += line.len();
        }
        Ok(spans)
    }
}

#[component]
fn LargeZedSyntaxEditor() -> impl IntoElement {
    use open_deveco_core::plugin::{ThemeAppearance, ThemeFontStyle, ThemeSyntaxStyle};
    register_language(&ARKTS_LANGUAGE);
    super::Overlay::initialize();
    let mut theme = Theme {
        id: "zed.large".into(),
        appearance: Some(ThemeAppearance::Dark),
        ..Default::default()
    };
    theme
        .colors
        .insert("editor-foreground".into(), "#cdd6f4".into());
    theme.syntax.insert("comment".into(), "#6c7086".into());
    theme.syntax.insert("keyword".into(), "#cba6f7".into());
    theme.syntax_styles.insert(
        "comment".into(),
        ThemeSyntaxStyle {
            color: Some("#6c7086".into()),
            background_color: None,
            font_style: Some(ThemeFontStyle::Italic),
            font_weight: None,
        },
    );
    theme.syntax_styles.insert(
        "keyword".into(),
        ThemeSyntaxStyle {
            color: Some("#cba6f7".into()),
            background_color: Some("#313244".into()),
            font_style: None,
            font_weight: Some(700),
        },
    );

    let catalog = Arc::new(Catalog {
        generation: 42,
        active_theme: Some(theme.id.clone()),
        themes: vec![theme],
        ..Default::default()
    });
    let syntax: Arc<dyn SyntaxService> = Arc::new(ThousandLineSyntax);
    let plugins: Arc<dyn PluginService> = Arc::new(Host(catalog.clone()));
    bind_languages(&catalog, &syntax, &plugins);

    // Build a >72 KiB (1,500 lines) ArkTS source file exceeding the old 64 KiB and 512-span limits.
    let line = "let value_placeholder_item_with_long_name_padding = 42; // zed italic comment\n";
    let body = line.repeat(1500);
    assert!(body.len() > 64 * 1024);
    let body_signal = signal(SharedString::from(body));

    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(text(move || {
            let text_val = body_signal.get();
            let spans = syntax_colors(42, "arkts", &text_val);
            let last_line_kw = spans
                .iter()
                .rev()
                .find(|(r, s)| r.start.line == 1499 && s.bold);
            let first_line_comment = spans.iter().find(|(r, s)| r.start.line == 0 && s.italic);
            match (first_line_comment, last_line_kw) {
                (Some((_, comment_style)), Some((_, kw_style))) => format!(
                    "Colored {} spans {} italic={} bold={} bg={}",
                    spans.len(),
                    comment_style.color.to_hex(),
                    comment_style.italic,
                    kw_style.bold,
                    kw_style.background.is_some()
                ),
                _ => "Pending".into(),
            }
        }))
        .child(arkts(move || body_signal.get()))
}

#[test]
fn zed_syntax_styles_preserve_italic_bold_and_exceed_64kib_and_1000_lines() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        LargeZedSyntaxEditor,
    >()))
    .expect("large zed syntax editor");
    ui.wait_for("Colored 3000 spans #6C7086 italic=true bold=true bg=true")?;

    // Verify NSH EditorDecoration carries StyleRefinement font_weight(BOLD), italic(), and bg().
    use nsh_core::element::StyleRefinement;
    let kw = SyntaxStyle {
        color: Hsla::parse_hex("#cba6f7").unwrap(),
        background: Some(Hsla::parse_hex("#313244").unwrap()),
        stripe: None,
        bold: true,
        italic: false,
        underline: false,
        effect: None,
    };
    let deco = crate::plugins::syntax_decoration(
        EditorRange::new(EditorPosition::new(0, 0), EditorPosition::new(0, 3)),
        kw,
    );
    let expected = StyleRefinement::default()
        .text_color(Hsla::parse_hex("#cba6f7").unwrap())
        .bg(Hsla::parse_hex("#313244").unwrap())
        .font_weight(FontWeight::BOLD)
        .into();
    assert_eq!(deco.style, Some(expected));

    let cm = SyntaxStyle {
        color: Hsla::parse_hex("#6c7086").unwrap(),
        background: None,
        stripe: None,
        bold: false,
        italic: true,
        underline: false,
        effect: None,
    };
    let cm_deco = crate::plugins::syntax_decoration(
        EditorRange::new(EditorPosition::new(0, 5), EditorPosition::new(0, 12)),
        cm,
    );
    let cm_expected = StyleRefinement::default()
        .text_color(Hsla::parse_hex("#6c7086").unwrap())
        .italic()
        .into();
    assert_eq!(cm_deco.style, Some(cm_expected));
    Ok(())
}

#[test]
fn plugin_slot_maps_full_zed_config_and_first_line_pattern() {
    struct ContentPluginSyntax;
    impl SyntaxService for ContentPluginSyntax {
        fn languages(&self) -> &'static [&'static str] {
            IDS
        }
        fn language_for_path(&self, path: &Path) -> Option<&'static str> {
            Syntax.language_for_path(path)
        }
        fn language_for_content(&self, _path: &Path, text: &str) -> Option<String> {
            text.starts_with("// mode: zedlang\n")
                .then(|| "plugin:zedlang".into())
        }
    }

    let mut lang = Language {
        id: "zedlang".into(),
        name: "ZedLang".into(),
        line_comments: vec!["# ".into(), "; ".into()],
        block_comment: Some(("#|".into(), "|#".into())),
        word_characters: vec!["$".into(), "-".into()],
        hard_tabs: true,
        tab_size: 2,
        // Use Oniguruma lookahead to confirm Onig support for first_line_pattern and indents.
        first_line_pattern: r"^#!.*\bzedlang\b(?!.*--no-syntax)".into(),
        increase_indent_pattern: r"(?!.*;\s*$)\{\s*$".into(),
        decrease_indent_pattern: r"^\s*\}".into(),
        code_fence_block_name: "zl".into(),
        grammar_wasm: "grammars/zedlang.wasm".into(),
        ..Default::default()
    };
    lang.push_bracket("{", "}", true, true, vec![]);
    lang.push_bracket("\"", "\"", true, false, vec!["string".into()]);

    let first = plugin::slot(0, 1, &lang);
    assert!(std::ptr::eq(first, plugin::slot(0, 3, &lang)));
    assert!(!std::ptr::eq(first, plugin::slot(0, 2, &lang)));

    let catalog = Arc::new(Catalog {
        generation: 15,
        languages: vec![lang],
        ..Default::default()
    });
    let syntax: Arc<dyn SyntaxService> = Arc::new(Syntax);
    let plugins: Arc<dyn PluginService> = Arc::new(Host(catalog.clone()));
    let (slot_name, label) = resolve_mode_with_content(
        Path::new("bin/extensionless"),
        "#!/usr/bin/env zedlang\nlet x = 1\n",
        LanguageId::PlainText,
        syntax.as_ref(),
        plugins.as_ref(),
    );
    assert_eq!(slot_name, first.name());
    assert_eq!(label.as_deref(), Some("ZedLang"));
    assert_eq!(
        resolve_with_content(
            Path::new("bin/extensionless"),
            "#!/usr/bin/env zedlang --no-syntax\nlet x = 1\n",
            LanguageId::PlainText,
            syntax.as_ref(),
            plugins.as_ref(),
        ),
        "plaintext"
    );

    let fallback_syntax: Arc<dyn SyntaxService> = Arc::new(ContentPluginSyntax);
    let (mode_slot, mode_label) = resolve_mode_with_content(
        Path::new("bin/header-detected"),
        "// mode: zedlang\n{}",
        LanguageId::PlainText,
        fallback_syntax.as_ref(),
        plugins.as_ref(),
    );
    assert_eq!(mode_slot, first.name());
    assert_eq!(mode_label.as_deref(), Some("ZedLang"));
}
