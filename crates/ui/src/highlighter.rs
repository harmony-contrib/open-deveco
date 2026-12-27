//! NSH runs each editor's syntax parser on its worker. Language selection and
//! parsing belong to SyntaxService, independently of document analysis.
mod captures;
mod overlay;
mod plugin;

use nsh_base::editor::{
    EditorHighlighter, EditorLanguage, EditorPosition, EditorRange, EditorText, EditorTextEdit,
    EditorToken, EditorTokens, register_highlighter, register_language,
};
use nsh_core::prelude::{Hsla, Styled};
use open_deveco_core::model::TodoEffect;
use open_deveco_core::{
    LanguageId, SyntaxService,
    model::EditorTint,
    plugin::{Catalog, PluginService},
};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    ops::Range,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::services::app_services;
use captures::Captures;
use overlay::Overlay;
use plugin::Keywords;

type Tokens = Vec<(Range<usize>, EditorToken)>;
pub(crate) type TokenSpans = Arc<[(EditorRange, EditorToken)]>;
pub(crate) fn positioned<T: Copy>(
    source: &str,
    spans: &[(Range<usize>, T)],
) -> Vec<(EditorRange, T)> {
    let mut cursor = 0;
    let mut position = EditorPosition::default();
    spans
        .iter()
        .filter_map(|(range, item)| {
            if range.start < cursor || range.end > source.len() || range.start > range.end {
                return None;
            }
            crate::editor::advance(&mut position, &source[cursor..range.start]);
            let start = position;
            crate::editor::advance(&mut position, &source[range.clone()]);
            cursor = range.end;
            Some((EditorRange::new(start, position), *item))
        })
        .collect()
}
#[derive(Debug, Copy, Clone, PartialEq)]
pub(crate) struct SyntaxStyle {
    pub color: Hsla,
    pub background: Option<Hsla>,
    pub stripe: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub effect: Option<(TodoEffect, Hsla)>,
}

pub(crate) fn apply_todo_effect<S: Styled>(style: S, effect: TodoEffect, color: Hsla) -> S {
    use nsh_core::prelude::px;
    match effect {
        TodoEffect::Underline => style.underline().text_decoration_color(color),
        TodoEffect::BoldUnderline => style
            .underline()
            .text_decoration_color(color)
            .text_decoration_thickness(px(2.)),
        TodoEffect::Wave => style
            .underline()
            .text_decoration_color(color)
            .text_decoration_wavy(),
        TodoEffect::Border => style.border_1().border_color(color),
        TodoEffect::Strikeout => style.line_through().text_decoration_color(color),
        TodoEffect::Dotted => style
            .underline()
            .text_decoration_color(color)
            .text_decoration_dotted(),
        TodoEffect::Faded => style.text_color(color).opacity(0.55),
    }
}

impl From<Hsla> for SyntaxStyle {
    fn from(color: Hsla) -> Self {
        Self {
            color,
            background: None,
            stripe: None,
            bold: false,
            italic: false,
            underline: false,
            effect: None,
        }
    }
}
type Colors = BTreeMap<String, SyntaxStyle>;
type ColoredRanges = Vec<(Range<usize>, SyntaxStyle)>;
type EditorColors = Arc<[(EditorRange, SyntaxStyle)]>;

static ARKTS_LANGUAGE: EditorLanguage = EditorLanguage::new("ArkTS")
    .aliases(&["arkts", "ets"])
    .extensions(&["ets"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')])
    .auto_close(&[
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ])
    .word_chars("$@")
    .string_quotes("\"'`")
    .tab_size(2);

// NSH otherwise aliases JSON5 to JSON. Registering both factories on one
// language silently replaces the strict JSON parser with the JSON5 parser.
static JSON5_LANGUAGE: EditorLanguage = EditorLanguage::new("JSON5")
    .extensions(&["json5", "jsonc"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .tab_size(2);

static HML_LANGUAGE: EditorLanguage = EditorLanguage::new("HML")
    .extensions(&["hml"])
    .block_comment("<!--", "-->")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}'), ('<', '>')])
    .auto_close(&[('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')])
    .word_chars("-$")
    .tab_size(2);

static CANGJIE_LANGUAGE: EditorLanguage = EditorLanguage::new("Cangjie")
    .extensions(&["cj"])
    .line_comment("//")
    .block_comment("/*", "*/")
    .brackets(&[('(', ')'), ('[', ']'), ('{', '}')])
    .word_chars("@")
    .tab_size(4);
static IDL_LANGUAGE: EditorLanguage = EditorLanguage::new("IDL")
    .aliases(&["idl"])
    .extensions(&["idl"])
    .line_comment("//")
    .block_comment("/*", "*/");
static TAIHE_LANGUAGE: EditorLanguage = EditorLanguage::new("Taihe")
    .aliases(&["taihe"])
    .extensions(&["taihe"])
    .line_comment("//")
    .block_comment("/*", "*/");
static CMAKE_LANGUAGE: EditorLanguage = EditorLanguage::new("CMake")
    .extensions(&["cmake"])
    .line_comment("#")
    .block_comment("#[[", "]]")
    .tab_size(2);

pub(crate) fn register_ide_languages() {
    register_language(&CANGJIE_LANGUAGE);
    register_language(&CMAKE_LANGUAGE);
    register_language(&IDL_LANGUAGE);
    register_language(&TAIHE_LANGUAGE);
    register_language(&ARKTS_LANGUAGE);
    register_language(&JSON5_LANGUAGE);
    register_language(&HML_LANGUAGE);
    Overlay::initialize();
    register_plugin_languages(&app_services().plugins.catalog());
    // Keep the global palette and worker overlays in step with Apply, not
    // individual keystrokes in the settings preview or the editor.
    use nsh_core::prelude::{computed, effect, untracked};
    let colors = computed(|| crate::store::editor_pref(|p| p.customization.colors.clone()));
    effect(move || {
        let colors = colors.get();
        let plugin = colors.is_empty()
            || crate::theme::use_plugin_syntax(crate::plugins::catalog().active_theme.as_deref());
        let tints = crate::projects::local::<Applied>();
        if tints.with_untracked(|old| old.colors.as_slice() == colors && old.plugin == plugin) {
            return;
        }
        tints.set(Applied {
            colors: Arc::new(colors),
            plugin,
        });
        untracked(|| {
            let catalog = crate::plugins::catalog();
            crate::theme::apply_plugin_theme(&catalog);
            register_plugin_languages(&catalog);
        });
    });
}

#[derive(Clone, PartialEq, Eq)]
struct Applied {
    colors: Arc<Vec<EditorTint>>,
    plugin: bool,
}
impl Default for Applied {
    fn default() -> Self {
        Self {
            colors: Arc::default(),
            plugin: true,
        }
    }
}

// Keep the underlying values for Reset / Inherit previews. Reading them
// directly from the active palette would return the last applied overrides.
#[derive(Default)]
struct Inherited(BTreeMap<String, nsh_core::prelude::AdaptiveColor>);

pub(crate) fn inherited_color(role: &str) -> nsh_core::prelude::AdaptiveColor {
    crate::projects::local::<Inherited>()
        .with(|base| base.0.get(role).copied())
        .unwrap_or_else(|| crate::theme::role(role))
}

pub(crate) fn apply_editor_tints(palette: &mut nsh_core::element::Tokens) {
    let mut base = Inherited::default();
    crate::projects::local::<Applied>().with_untracked(|applied| {
        for tint in applied.colors.iter().filter(|v| v.language.is_empty()) {
            if matches!(
                tint.role.as_str(),
                "editor-foreground"
                    | "editor-background"
                    | "editor-muted-foreground"
                    | "editor-sidebar-primary"
            ) && let Ok(color) = Hsla::parse_hex(&tint.color)
            {
                if let Some(color) = palette.color(&tint.role) {
                    base.0.insert(tint.role.clone(), color);
                }
                palette.set_color(
                    &tint.role,
                    nsh_core::prelude::AdaptiveColor::new(color, color),
                );
            }
        }
    });
    crate::projects::local::<Inherited>().set(base);
}

pub(crate) fn has_tints(language: &str) -> bool {
    crate::projects::local::<Applied>()
        .with(|applied| applied.colors.iter().any(|v| v.language == language))
}

/// The language identifier for a document service is not a grammar selector.
/// For example .js and .tsx share the TypeScript service but not their parsers.
pub(crate) fn editor_language_name(path: &Path, language: LanguageId) -> &'static str {
    editor_language_for_content(path, "", language)
}

pub(crate) fn editor_language_for_content(
    path: &Path,
    content: &str,
    language: LanguageId,
) -> &'static str {
    editor_mode_for_content(path, content, language).0
}

/// Resolve both the NSH `EditorLanguage` name and any matched plugin display name.
pub(crate) fn editor_mode_for_content(
    path: &Path,
    content: &str,
    language: LanguageId,
) -> (&'static str, Option<String>) {
    if let Some(bindings) = crate::projects::try_local::<Option<Bindings>>() {
        // Plugin slots alternate by catalog generation. A theme or reload can
        // change the slot even when the file and its text stay unchanged.
        bindings.with(|_| ());
    }
    let services = app_services();
    resolve_mode_with_content(
        path,
        content,
        language,
        services.syntax.as_ref(),
        services.plugins.as_ref(),
    )
}

pub(crate) fn plugin_slot_name(
    index: usize,
    generation: u64,
    language: &open_deveco_core::plugin::Language,
) -> &'static str {
    plugin::slot(index, generation, language).name()
}

fn plugin_language_for_first_line<'a>(
    catalog: &'a Catalog,
    text: &str,
) -> Option<(usize, &'a open_deveco_core::plugin::Language)> {
    let first = text.lines().next()?.trim_end_matches('\r');
    if first.is_empty() {
        return None;
    }
    let cap = first
        .char_indices()
        .take_while(|(idx, _)| *idx < 1024)
        .last()
        .map_or(0, |(idx, ch)| idx + ch.len_utf8());
    let first = &first[..cap];
    catalog.languages.iter().enumerate().find(|(_, lang)| {
        lang.targets.is_empty()
            && !lang.first_line_pattern.is_empty()
            && matches_first_line(&lang.first_line_pattern, first)
    })
}

fn matches_first_line(pattern: &str, line: &str) -> bool {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<BTreeMap<String, Option<onig::Regex>>>> =
        std::sync::OnceLock::new();
    if pattern.is_empty() || pattern.len() > 512 {
        return false;
    }
    let mut cache = CACHE
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !cache.contains_key(pattern) {
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(pattern.to_owned(), onig::Regex::new(pattern).ok());
    }
    cache
        .get(pattern)
        .and_then(Option::as_ref)
        .is_some_and(|re| re.is_match(line))
}

#[cfg(test)]
fn resolve(
    path: &Path,
    language: LanguageId,
    syntax: &dyn SyntaxService,
    plugins: &dyn PluginService,
) -> &'static str {
    resolve_with_content(path, "", language, syntax, plugins)
}

#[cfg(test)]
fn resolve_with_content(
    path: &Path,
    content: &str,
    language: LanguageId,
    syntax: &dyn SyntaxService,
    plugins: &dyn PluginService,
) -> &'static str {
    resolve_mode_with_content(path, content, language, syntax, plugins).0
}

fn resolve_mode_with_content(
    path: &Path,
    content: &str,
    language: LanguageId,
    syntax: &dyn SyntaxService,
    plugins: &dyn PluginService,
) -> (&'static str, Option<String>) {
    let builtin = syntax.language_for_path(path);
    if language == LanguageId::Plugin {
        let catalog = plugins.catalog();
        if let Some(item) = catalog.language_for_path(path)
            && (item.is_highlighted() || builtin.is_none())
            && let Some(index) = catalog.languages.iter().position(|l| l.id == item.id)
        {
            return (
                plugin::slot(index, catalog.generation, item).name(),
                Some(item.name.clone()),
            );
        }
    }
    if let Some(name) = builtin {
        return (name, None);
    }
    if !content.is_empty() {
        let catalog = plugins.catalog();
        if let Some((index, item)) = plugin_language_for_first_line(&catalog, content) {
            return (
                plugin::slot(index, catalog.generation, item).name(),
                Some(item.name.clone()),
            );
        }
        if let Some(detected) = syntax.language_for_content(path, content) {
            if let Some(plugin_id) = detected.strip_prefix("plugin:")
                && let Some(index) = catalog.languages.iter().position(|l| l.id == plugin_id)
            {
                let item = &catalog.languages[index];
                return (
                    plugin::slot(index, catalog.generation, item).name(),
                    Some(item.name.clone()),
                );
            }
            if let Some(name) = syntax.languages().iter().copied().find(|l| *l == detected) {
                return (name, None);
            }
        }
    }
    ("plaintext", None)
}

pub(crate) fn register_plugin_languages(catalog: &Catalog) {
    let services = app_services();
    bind_languages(catalog, &services.syntax, &services.plugins);
}

// NSH keeps one factory per language for the whole engine. It creates a
// parser in the editor's owner, which is where the project's services,
// catalog version and overlay mailbox must be resolved.
#[derive(Clone)]
struct Bindings {
    syntax: Arc<dyn SyntaxService>,
    plugins: Arc<dyn PluginService>,
    generation: u64,
    epoch: u64,
    applied: Applied,
    overlay: Overlay,
    styles: Option<Styles>,
}

impl Bindings {
    fn current() -> Option<Self> {
        crate::projects::local::<Option<Self>>().get_untracked()
    }

    fn parser(self, name: &'static str, grammar: Cow<'static, str>) -> Box<dyn EditorHighlighter> {
        Box::new(SyntaxHighlighter::new(
            self.syntax,
            name,
            grammar,
            (self.plugins, self.generation),
            self.styles
                .and_then(|s| s.for_language(name, &self.applied.colors)),
            self.overlay,
            self.epoch,
        ))
    }
}

fn bind_languages(
    catalog: &Catalog,
    syntax: &Arc<dyn SyntaxService>,
    plugins: &Arc<dyn PluginService>,
) {
    let generation = catalog.generation;
    let applied = crate::projects::local::<Applied>().get_untracked();
    let bindings = crate::projects::local::<Option<Bindings>>();
    if bindings.with_untracked(|binding| {
        binding.as_ref().is_some_and(|old| {
            old.generation == generation
                && old.applied == applied
                && Arc::ptr_eq(&old.syntax, syntax)
                && Arc::ptr_eq(&old.plugins, plugins)
        })
    }) {
        return;
    }
    // A late parser result for the previous color scheme must not win a
    // race with the replacement under an unchanged plugin generation.
    let epoch =
        bindings.with_untracked(|old| old.as_ref().map_or(generation, |b| b.epoch.wrapping_add(1)));
    let overlay = Overlay::bind(epoch);
    let styles = Styles::current(catalog, &applied);
    bindings.set(Some(Bindings {
        syntax: syntax.clone(),
        plugins: plugins.clone(),
        generation,
        epoch,
        applied,
        overlay,
        styles,
    }));
    // A changed factory invalidates NSH's cached parser even for a native
    // language whose name stays the same across provider or theme changes.
    for &language in syntax.languages() {
        register_highlighter(language, move || {
            let Some(binding) = Bindings::current() else {
                return Box::new(KeywordHighlighter::default());
            };
            binding.parser(language, language.into())
        });
    }
    for (index, language) in catalog.languages.iter().enumerate() {
        if !language.targets.is_empty() {
            continue;
        }
        let config = plugin::slot(index, generation, language);
        register_language(config);
        let name = config.name();
        register_highlighter(name, move || {
            let Some(binding) = Bindings::current() else {
                return Box::new(KeywordHighlighter::default());
            };
            let current = binding.plugins.catalog();
            let Some(language) = current.languages.get(index).filter(|item| {
                current.generation == binding.generation
                    && item.targets.is_empty()
                    && plugin::slot(index, current.generation, item).name() == name
            }) else {
                return Box::new(KeywordHighlighter::default());
            };
            if !language.is_highlighted() {
                return Box::new(KeywordHighlighter {
                    rules: Some(Keywords::from(language)),
                    ..Default::default()
                });
            }
            binding.parser(name, format!("plugin:{}", language.id).into())
        });
    }
}

#[derive(Clone)]
struct Styles {
    colors: Arc<Colors>,
}

impl Styles {
    fn current(catalog: &Catalog, applied: &Applied) -> Option<Self> {
        let colors = crate::theme::active_plugin_theme(catalog)
            .filter(|theme| {
                applied.plugin && (!theme.syntax.is_empty() || !theme.syntax_styles.is_empty())
            })
            .map(|theme| {
                let fallback_fg = theme
                    .colors
                    .get("editor-foreground")
                    .or_else(|| theme.colors.get("foreground"))
                    .and_then(|hex| Hsla::parse_hex(hex).ok())
                    .unwrap_or_else(|| match theme.appearance {
                        Some(open_deveco_core::plugin::ThemeAppearance::Light) => {
                            crate::theme::role("foreground").light
                        }
                        Some(open_deveco_core::plugin::ThemeAppearance::Dark) => {
                            crate::theme::role("foreground").dark
                        }
                        None => nsh_core::prelude::color(crate::theme::role("editor-foreground")),
                    });
                let mut map = Colors::new();
                for (name, spec) in &theme.syntax_styles {
                    let color = spec
                        .color
                        .as_deref()
                        .or_else(|| theme.syntax.get(name).map(String::as_str))
                        .and_then(|hex| Hsla::parse_hex(hex).ok())
                        .unwrap_or(fallback_fg);
                    let background = spec
                        .background_color
                        .as_deref()
                        .and_then(|hex| Hsla::parse_hex(hex).ok());
                    let italic = matches!(
                        spec.font_style,
                        Some(
                            open_deveco_core::plugin::ThemeFontStyle::Italic
                                | open_deveco_core::plugin::ThemeFontStyle::Oblique
                        )
                    );
                    let bold = spec.font_weight.is_some_and(|w| w >= 600);
                    map.insert(
                        name.clone(),
                        SyntaxStyle {
                            color,
                            background,
                            stripe: None,
                            bold,
                            italic,
                            underline: false,
                            effect: None,
                        },
                    );
                }
                for (name, value) in &theme.syntax {
                    if !map.contains_key(name)
                        && let Ok(color) = Hsla::parse_hex(value)
                    {
                        map.insert(name.clone(), color.into());
                    }
                }
                Arc::new(map)
            });
        colors
            .or_else(|| {
                applied
                    .colors
                    .iter()
                    .any(|v| !v.language.is_empty())
                    .then(Arc::default)
            })
            .map(|colors| Styles { colors })
    }
    fn for_language(mut self, language: &str, tints: &[EditorTint]) -> Option<Self> {
        apply_tints(&mut self.colors, language, tints);
        (!self.colors.is_empty()).then_some(self)
    }
}

fn apply_tints(colors: &mut Arc<Colors>, language: &str, tints: &[EditorTint]) {
    for tint in tints.iter().filter(|v| v.language == language) {
        if let Ok(color) = Hsla::parse_hex(&tint.color) {
            let colors = Arc::make_mut(colors);
            colors.insert(
                format!("!{}", tint.role),
                SyntaxStyle {
                    color,
                    background: Hsla::parse_hex(&tint.background).ok(),
                    stripe: Hsla::parse_hex(&tint.stripe).ok(),
                    bold: tint.bold,
                    italic: tint.italic,
                    underline: tint.underline,
                    effect: None,
                },
            );
        }
    }
}

pub(crate) fn preview_styles(
    language: &str,
    text: &str,
    spans: Vec<open_deveco_core::PluginHighlight>,
    tints: &[EditorTint],
) -> Vec<(EditorRange, SyntaxStyle)> {
    let mut colors = Arc::<Colors>::default();
    apply_tints(&mut colors, language, tints);
    let mut position = nsh_base::editor::EditorPosition::default();
    let mut cursor = 0;
    Captures::new(text, spans, Some(&colors))
        .colors
        .into_iter()
        .map(|(range, style)| {
            crate::editor::advance(&mut position, &text[cursor..range.start]);
            let start = position;
            cursor = range.end;
            crate::editor::advance(&mut position, &text[range]);
            (EditorRange::new(start, position), style)
        })
        .collect()
}

struct SyntaxHighlighter {
    syntax: Arc<dyn SyntaxService>,
    name: &'static str,
    grammar: Cow<'static, str>,
    registry: (Arc<dyn PluginService>, u64),
    styles: Option<Styles>,
    overlay: Overlay,
    epoch: u64,
    frontier: usize,
    captures: Captures,
    warned: bool,
}

impl SyntaxHighlighter {
    fn new(
        syntax: Arc<dyn SyntaxService>,
        name: &'static str,
        grammar: Cow<'static, str>,
        registry: (Arc<dyn PluginService>, u64),
        styles: Option<Styles>,
        overlay: Overlay,
        epoch: u64,
    ) -> Self {
        Self {
            syntax,
            name,
            grammar,
            registry,
            styles,
            overlay,
            epoch,
            frontier: 0,
            captures: Captures::default(),
            warned: false,
        }
    }

    fn current(&self) -> bool {
        let (service, generation) = &self.registry;
        service.catalog().generation == *generation
    }

    fn parse(&mut self, text: &EditorText) -> Captures {
        let limit = if self.grammar.starts_with("plugin:") {
            512 * 1024
        } else {
            2 * 1024 * 1024
        };
        if text.is_empty() || text.len() > limit || !self.current() {
            return Captures::default();
        }
        let source = text.rope().to_string();
        let spans = match self.syntax.highlight(&self.grammar, &source) {
            Ok(spans) => {
                self.warned = false;
                spans
            }
            Err(error) => {
                if !self.warned {
                    log::warn!("Syntax {:.96}: {:.512}", self.grammar, error.to_string());
                    self.warned = true;
                }
                return Captures::default();
            }
        };
        if !self.current() {
            return Captures::default();
        }
        let captures = Captures::new(
            &source,
            spans,
            self.styles.as_ref().map(|s| s.colors.as_ref()),
        );
        // Publish token spans for sticky lines and colors for custom schemes.
        let colors: EditorColors = positioned(&source, &captures.colors).into();
        let tokens: TokenSpans = positioned(&source, &captures.tokens).into();
        self.overlay
            .publish(self.epoch, self.name, source, colors, tokens);
        captures
    }
}

impl EditorHighlighter for SyntaxHighlighter {
    fn edited(&mut self, _: &EditorTextEdit) {
        self.frontier = 0;
        self.captures = Captures::default();
    }
    fn frontier(&self) -> usize {
        self.frontier
    }
    fn highlight(
        &mut self,
        text: &EditorText,
        last_line: usize,
        budget: Duration,
        tokens: &mut EditorTokens,
    ) -> bool {
        let started = Instant::now();
        if self.frontier == 0 {
            self.captures = self.parse(text);
        }
        let rope = text.rope();
        let last = last_line.min(rope.len_lines().saturating_sub(1));
        if self.frontier > last {
            return true;
        }
        let mut start = rope.line_to_byte(self.frontier);
        while self.frontier <= last {
            let line = self.frontier;
            let end = if line + 1 < rope.len_lines() {
                rope.line_to_byte(line + 1) - 1
            } else {
                text.len()
            };
            tokens.line(line, self.captures.line(start..end));
            self.frontier += 1;
            start = end + 1;
            if started.elapsed() >= budget {
                break;
            }
        }
        self.frontier > last
    }
}

#[derive(Default)]
struct KeywordHighlighter {
    frontier: usize,
    buffer: String,
    rules: Option<Keywords>,
}

impl EditorHighlighter for KeywordHighlighter {
    fn edited(&mut self, edit: &EditorTextEdit) {
        self.frontier = self.frontier.min(edit.first_line);
    }
    fn frontier(&self) -> usize {
        self.frontier
    }
    fn highlight(
        &mut self,
        text: &EditorText,
        last_line: usize,
        budget: Duration,
        tokens: &mut EditorTokens,
    ) -> bool {
        let started = Instant::now();
        let rope = text.rope();
        let last = last_line.min(rope.len_lines().saturating_sub(1));
        while self.frontier <= last {
            let line = self.frontier;
            if let Some(rules) = &self.rules
                && rope.line(line).len_bytes() <= 64 * 1024
            {
                text.read_line(rope.line_to_byte(line), &mut self.buffer);
                tokens.line(line, rules.line(self.buffer.trim_end_matches('\n')));
            } else {
                tokens.line(line, std::iter::empty());
            }
            self.frontier += 1;
            if started.elapsed() >= budget {
                break;
            }
        }
        self.frontier > last
    }
}

pub(crate) fn apply_plugin_syntax(
    palette: &mut nsh_core::element::Tokens,
    theme: &open_deveco_core::plugin::Theme,
) {
    apply_scheme_for(palette, &theme.syntax, theme.appearance);
    let mut extras = BTreeMap::new();
    for (scope, style) in &theme.syntax_styles {
        if !theme.syntax.contains_key(scope)
            && let Some(hex) = &style.color
        {
            extras.insert(scope.clone(), hex.clone());
        }
    }
    if !extras.is_empty() {
        apply_scheme_for(palette, &extras, theme.appearance);
    }
}

/// Resolve scheme names using the same capture classification as the parser.
/// NSH looks up these adaptive colors when drawing cached EditorTokens, so a
/// theme switch does not have to parse or replace an open document.
pub(crate) fn apply_scheme(
    palette: &mut nsh_core::element::Tokens,
    syntax: &BTreeMap<String, String>,
) {
    apply_scheme_for(palette, syntax, None);
}

fn apply_scheme_for(
    palette: &mut nsh_core::element::Tokens,
    syntax: &BTreeMap<String, String>,
    appearance: Option<open_deveco_core::plugin::ThemeAppearance>,
) {
    use EditorToken::*;
    use nsh_core::prelude::AdaptiveColor;
    use open_deveco_core::plugin::ThemeAppearance;
    for (scope, value) in syntax {
        // Exact plugin scopes use the parser worker's overlay. A rule for
        // e.g. function.method must not recolor every function name.
        if scope.contains(['.', ' ']) {
            continue;
        }
        let role = match scope.as_str() {
            "attribute" | "attr" => "attribute",
            "title" => "title",
            "type" | "builtin" => "type",
            "operator" => "operator",
            _ => match captures::editor_token(scope) {
                Some(Keyword) => "keyword",
                Some(Comment) => "comment",
                Some(Number) => "number",
                Some(String) => "string",
                Some(Title) => "title",
                Some(Built) => "type",
                Some(Attr) => "attribute",
                _ => continue,
            },
        };
        if let Ok(tint) = Hsla::parse_hex(value) {
            let token_key = format!("syntax-{role}");
            let pair = match appearance {
                Some(ThemeAppearance::Light) => {
                    let mut p = palette
                        .color(&token_key)
                        .unwrap_or_else(|| AdaptiveColor::new(tint, tint));
                    p.light = tint;
                    p
                }
                Some(ThemeAppearance::Dark) => {
                    let mut p = palette
                        .color(&token_key)
                        .unwrap_or_else(|| AdaptiveColor::new(tint, tint));
                    p.dark = tint;
                    p
                }
                None => AdaptiveColor::new(tint, tint),
            };
            palette.set_color(&token_key, pair);
        }
    }
}

pub(crate) fn syntax_tokens(language: &str, text: &str) -> TokenSpans {
    let epoch = crate::projects::local::<Option<Bindings>>()
        .with(|binding| binding.as_ref().map(|b| b.epoch));
    epoch
        .map(|epoch| Overlay::tokens(epoch, language, text))
        .unwrap_or_default()
}

pub(crate) fn syntax_colors(generation: u64, language: &str, text: &str) -> EditorColors {
    let epoch = crate::projects::local::<Option<Bindings>>().with(|binding| {
        binding
            .as_ref()
            .filter(|b| b.generation == generation)
            .map(|b| b.epoch)
    });
    epoch
        .map(|epoch| Overlay::ranges(epoch, language, text))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
