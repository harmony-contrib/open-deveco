//! Editor behavior. A missing language profile inherits the existing formatter
//! and general editor defaults, including the user's previous indentation.
use super::*;
use crate::LanguageId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorOptions {
    pub general: GeneralOptions,
    pub auto_import: AutoImportOptions,
    pub folding: FoldingOptions,
    pub sticky_lines: StickyLinesOptions,
    pub smart_keys: SmartKeys,
    pub editor_tabs: EditorTabs,
    pub code_style: CodeStyles,
    /// Honour `.editorconfig` files when resolving indentation and line endings.
    pub editorconfig: bool,
    /// Extension associations applied before built-in language detection.
    pub file_types: Vec<FileTypeRule>,
    /// Per-directory or per-file encoding rules, evaluated in order.
    pub file_encodings: Vec<FileEncodingRule>,
    /// Inlay hint options keyed by language key. Missing keys use defaults.
    pub inlay_hint_languages: BTreeMap<String, InlayHintOptions>,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            general: GeneralOptions::default(),
            auto_import: AutoImportOptions::default(),
            folding: FoldingOptions::default(),
            sticky_lines: StickyLinesOptions::default(),
            smart_keys: SmartKeys::default(),
            editor_tabs: EditorTabs::default(),
            code_style: CodeStyles::default(),
            editorconfig: true,
            file_types: Vec::new(),
            file_encodings: Vec::new(),
            inlay_hint_languages: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTypeRule {
    /// Extension without a leading dot, for example "mjs".
    pub extension: String,
    /// Portable language name such as "typescript" or "plaintext".
    pub language: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileEncodingRule {
    /// A workspace-relative file path, directory prefix or glob-like suffix.
    pub pattern: String,
    pub encoding: crate::FileEncoding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InlayHintOptions {
    pub enabled: bool,
    pub types: bool,
    pub parameters: bool,
    pub return_types: bool,
}

impl Default for InlayHintOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            types: true,
            parameters: true,
            return_types: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralOptions {
    pub line_numbers: bool,
    pub active_line: bool,
    pub indent_guides: bool,
    pub whitespaces: bool,
    /// Show the print margin ruler at `ruler_column`.
    pub rulers: bool,
    /// Column, in characters, of the print margin ruler.
    pub ruler_column: u16,
    /// Keep empty rows below the last line in view.
    pub scroll_beyond_last_line: bool,
}

impl Default for GeneralOptions {
    fn default() -> Self {
        Self {
            line_numbers: true,
            active_line: true,
            indent_guides: true,
            whitespaces: false,
            rulers: false,
            ruler_column: 120,
            scroll_beyond_last_line: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickyLinesOptions {
    pub enabled: bool,
    pub max_lines: u8,
}

impl Default for StickyLinesOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            max_lines: 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoImportOptions {
    pub arkts: bool,
    pub typescript: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoldingOptions {
    pub enabled: bool,
    pub file_header: bool,
    pub imports: bool,
    pub comments: bool,
    pub methods: bool,
    pub regions: bool,
}

impl Default for FoldingOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            file_header: false,
            imports: false,
            comments: false,
            methods: false,
            regions: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SmartKeys {
    pub paired_brackets: bool,
    pub paired_quotes: bool,
    pub surround_selection: bool,
    pub tab_out: bool,
    pub smart_indent: bool,
    pub close_comment: bool,
    pub documentation_stub: bool,
}

impl Default for SmartKeys {
    fn default() -> Self {
        Self {
            paired_brackets: true,
            paired_quotes: true,
            surround_selection: true,
            tab_out: false,
            smart_indent: true,
            close_comment: false,
            documentation_stub: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabsLayout {
    #[default]
    Scroll,
    Squeeze,
    MultipleRows,
}
/// Where an editor group places its tab bar. `None` hides the bar while the
/// group still owns its tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabPosition {
    #[default]
    Top,
    Left,
    Right,
    Bottom,
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabPolicy {
    #[default]
    Unchanged,
    Unused,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterClose {
    Left,
    #[default]
    Right,
    Recent,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorTabs {
    pub limit: u16,
    pub policy: TabPolicy,
    pub after_close: AfterClose,
    pub layout: TabsLayout,
    pub position: TabPosition,
    pub icons: bool,
    pub extensions: bool,
    pub parent_on_duplicate: bool,
    pub full_path: bool,
    pub alphabetical: bool,
    pub preview: bool,
}
impl Default for EditorTabs {
    fn default() -> Self {
        Self {
            limit: 30,
            policy: TabPolicy::Unchanged,
            after_close: AfterClose::Right,
            layout: TabsLayout::Scroll,
            position: TabPosition::Top,
            icons: true,
            extensions: true,
            parent_on_duplicate: true,
            full_path: true,
            alphabetical: false,
            preview: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrailingComma {
    #[default]
    Keep,
    Remove,
    Multiline,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LanguageStyle {
    pub tab_width: u8,
    pub spaces: bool,
    pub single_quotes: bool,
    pub semicolons: bool,
    pub trailing_comma: TrailingComma,
    pub bracket_spacing: bool,
    pub brace_next_line: bool,
    pub import_sort: bool,
    pub line_width: u16,
}
impl Default for LanguageStyle {
    fn default() -> Self {
        Self {
            tab_width: 2,
            spaces: true,
            single_quotes: true,
            semicolons: true,
            trailing_comma: TrailingComma::Keep,
            bracket_spacing: true,
            brace_next_line: false,
            import_sort: false,
            line_width: 100,
        }
    }
}
impl LanguageStyle {
    pub fn valid(self) -> bool {
        (1..=16).contains(&self.tab_width) && (40..=320).contains(&self.line_width)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeStyles {
    pub arkts: Option<LanguageStyle>,
    pub typescript: Option<LanguageStyle>,
    pub json5: Option<LanguageStyle>,
    pub cpp: Option<LanguageStyle>,
    pub xml: Option<LanguageStyle>,
    pub css: Option<LanguageStyle>,
}
impl CodeStyles {
    pub fn get(self, language: LanguageId) -> Option<LanguageStyle> {
        match language {
            LanguageId::ArkTs => self.arkts,
            LanguageId::TypeScript => self.typescript,
            LanguageId::Json5 => self.json5,
            LanguageId::Cpp => self.cpp,
            LanguageId::Hml => self.xml,
            LanguageId::Css => self.css,
            _ => None,
        }
        .filter(|s| s.valid())
    }
}
impl EditorOptions {
    pub fn valid(&self) -> bool {
        let s = self.code_style;
        (1..=1000).contains(&self.editor_tabs.limit)
            && (1..=10).contains(&self.sticky_lines.max_lines)
            && (20..=320).contains(&self.general.ruler_column)
            && [s.arkts, s.typescript, s.json5, s.cpp, s.xml, s.css]
                .into_iter()
                .flatten()
                .all(LanguageStyle::valid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_editor_options_have_portable_defaults_and_validate_ranges() {
        let mut options = EditorOptions::default();
        assert!(!options.general.rulers);
        assert_eq!(options.general.ruler_column, 120);
        assert!(options.general.scroll_beyond_last_line);
        assert!(options.sticky_lines.enabled);
        assert_eq!(options.sticky_lines.max_lines, 5);
        assert_eq!(options.editor_tabs.position, TabPosition::Top);
        assert_eq!(options.editor_tabs.limit, 30);
        assert!(options.valid());
        options.sticky_lines.max_lines = 0;
        assert!(!options.valid());
        options.sticky_lines.max_lines = 11;
        assert!(!options.valid());
        options.general.ruler_column = 10;
        assert!(!options.valid());
        let json = serde_json::to_string(&EditorOptions::default()).unwrap();
        let decoded: EditorOptions = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, EditorOptions::default());
    }
}

/// The active profile is the workspace's normal code-linter.json5 policy.
/// Only inactive profiles need snapshots. Keeping overrides keyed by rule ID
/// lets new rules retain the engine default after an upgrade.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InspectionProfile {
    #[default]
    Project,
    Default,
    Named(String),
}

pub type InspectionOverrides = BTreeMap<String, (bool, crate::DiagnosticSeverity)>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectionProfiles {
    pub active: InspectionProfile,
    pub project: InspectionOverrides,
    pub default_rules: InspectionOverrides,
    pub named: BTreeMap<String, InspectionOverrides>,
}
