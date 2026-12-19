//! Run the real NSH editor and worker over a syntax-only service. It must
//! select distinct parsers even for names that NSH aliases by default.
use super::*;
use nsh_base::{button, editor};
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
            if syntax_colors(11, language.get(), "hello") == vec![(0..5, selected.get() as u32)] {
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
            if syntax_colors(gen_id, "arkts", "let") == vec![(0..3, gen_id as u32)] {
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
