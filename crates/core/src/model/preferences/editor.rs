//! Editor behavior. A missing language profile inherits the existing formatter
//! and general editor defaults, including the user's previous indentation.
use super::wrapping::{
    ArrayWrapping, ImportWrapping, ObjectWrapping, UnionIntersectionWrapping, VariableWrapping,
};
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
    /// Infer indentation from file content when no explicit indent setting applies.
    #[serde(default = "default_true")]
    pub detect_indent: bool,
    /// Extension associations applied before built-in language detection.
    pub file_types: Vec<FileTypeRule>,
    /// Per-directory or per-file encoding rules, evaluated in order from the
    /// project root or as absolute paths.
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
            detect_indent: true,
            file_types: Vec::new(),
            file_encodings: Vec::new(),
            inlay_hint_languages: BTreeMap::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Canonical language name stored for the default Plain Text association.
pub const DEFAULT_FILE_TYPE_LANGUAGE: &str = "plaintext";

/// Normalize an association language into the key used to decide whether two
/// rules map an extension to the same effective language. Aliases such as
/// `ts`/`typescript` and blank legacy values resolve to one canonical key.
pub fn normalize_file_type_language(raw: &str) -> String {
    if let Some(language) = LanguageId::from_setting_name(raw) {
        return language.setting_name().to_owned();
    }
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        DEFAULT_FILE_TYPE_LANGUAGE.to_owned()
    } else {
        trimmed
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileTypeRule {
    /// Extension without a leading dot, for example "mjs".
    pub extension: String,
    /// Portable language name such as "typescript" or "plaintext".
    pub language: String,
}

impl Default for FileTypeRule {
    fn default() -> Self {
        Self {
            extension: String::new(),
            language: DEFAULT_FILE_TYPE_LANGUAGE.to_owned(),
        }
    }
}

/// Normalize a file-type extension entry into its canonical storage form.
///
/// Surrounding whitespace is trimmed, one leading `*.` or any leading `.`
/// marker is dropped, and ASCII letters are lowercased. Composite expressions
/// such as `*.d.ts` therefore keep their inner dot so validation can reject
/// them instead of silently storing an association that never matches.
pub fn normalized_file_type_extension(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_star = trimmed.strip_prefix("*.").unwrap_or(trimmed);
    without_star.trim_start_matches('.').to_ascii_lowercase()
}

/// Whether an already normalized extension names one concrete filename suffix.
///
/// File-type associations match the final path extension only, so multi-segment
/// patterns (`d.ts`), wildcards, path separators and whitespace are rejected.
pub fn valid_file_type_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.chars().all(|ch| {
            !ch.is_whitespace() && !ch.is_control() && !matches!(ch, '.' | '*' | '?' | '/' | '\\')
        })
}

impl FileTypeRule {
    /// Canonicalize the extension accepted in Settings fields and stored data.
    pub fn normalize_extension(&mut self) {
        self.extension = normalized_file_type_extension(&self.extension);
    }

    /// Legacy preferences stored an empty language when Settings displayed
    /// Plain Text, so loading migrates that value to its canonical name.
    pub fn normalize_language(&mut self) {
        if self.language.trim().is_empty() {
            self.language = DEFAULT_FILE_TYPE_LANGUAGE.to_owned();
        }
    }

    /// Normalize both fields for loading and persistence.
    pub fn normalize(&mut self) {
        self.normalize_extension();
        self.normalize_language();
    }

    /// Normalize and validate the extension in one step.
    pub fn has_valid_extension(&self) -> bool {
        valid_file_type_extension(&normalized_file_type_extension(&self.extension))
    }
}

/// A later file-type association that cannot change language resolution
/// because an earlier association already maps the same normalized extension
/// to a different language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTypeConflict {
    /// Index of the earlier association that wins for the shared extension.
    pub earlier: usize,
    /// Normalized extension shared by both associations.
    pub extension: String,
    /// Configured language of the winning earlier association.
    pub earlier_language: String,
}

/// Find later associations whose normalized extension is already mapped to a
/// different effective language by an earlier association. Normalization is
/// case-insensitive and ignores surrounding whitespace and leading dots.
/// Identical extensions mapped to the same language are redundant but
/// consistent, so they do not conflict; empty extensions never match files.
pub fn file_type_conflicts(rules: &[FileTypeRule]) -> Vec<Option<FileTypeConflict>> {
    let mut first: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut conflicts = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        let extension = normalized_file_type_extension(&rule.extension);
        if extension.is_empty() {
            conflicts.push(None);
            continue;
        }
        match first.get(&extension) {
            Some(&earlier) => {
                let earlier_rule = &rules[earlier];
                if normalize_file_type_language(&earlier_rule.language)
                    != normalize_file_type_language(&rule.language)
                {
                    conflicts.push(Some(FileTypeConflict {
                        earlier,
                        extension,
                        earlier_language: earlier_rule.language.clone(),
                    }));
                } else {
                    conflicts.push(None);
                }
            }
            None => {
                first.insert(extension, index);
                conflicts.push(None);
            }
        }
    }
    conflicts
}

impl<'de> serde::Deserialize<'de> for FileTypeRule {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        #[serde(default)]
        struct LegacyFileTypeRule {
            extension: String,
            language: String,
        }
        impl Default for LegacyFileTypeRule {
            fn default() -> Self {
                let rule = FileTypeRule::default();
                Self {
                    extension: rule.extension,
                    language: rule.language,
                }
            }
        }
        let legacy: LegacyFileTypeRule = serde::Deserialize::deserialize(deserializer)?;
        let mut rule = Self {
            extension: legacy.extension,
            language: legacy.language,
        };
        rule.normalize();
        Ok(rule)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileEncodingRule {
    /// An exact project-root-relative path or directory prefix, an absolute
    /// path, or an explicit wildcard such as `*.ets` or `*.d.ts`. Relative
    /// rules match from the project root only; they never match nested paths
    /// by suffix.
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
impl TabPosition {
    /// Left and Right place the tab strip vertically. Horizontal-only tab
    /// layout choices do not apply there.
    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// `None` hides the tab bar while the group keeps owning its tabs.
    pub fn is_hidden(self) -> bool {
        matches!(self, Self::None)
    }

    /// Top and Bottom place a visible horizontal tab strip. Left, Right and
    /// the hidden `None` placement do not support horizontal-only features.
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
}
/// Where an editor tab renders its close button. `None` hides the button while
/// keeping tab closure available from the context menu and shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseButtonPosition {
    Left,
    #[default]
    Right,
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabPolicy {
    #[default]
    Unchanged,
    Unused,
}
/// Where a newly opened tab joins its editor group. `End` appends to the end
/// of the group while `NextToCurrent` places it immediately after the active
/// tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabInsertion {
    #[default]
    End,
    NextToCurrent,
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
    pub close_button_position: CloseButtonPosition,
    /// Show a dot marking modified tabs. Hiding the marker only changes its
    /// visibility; unsaved state and close confirmation stay active.
    pub mark_modified: bool,
    pub icons: bool,
    pub extensions: bool,
    pub parent_on_duplicate: bool,
    pub full_path: bool,
    pub alphabetical: bool,
    pub preview: bool,
    /// Placement of tabs opened into an editor group. Legacy settings missing
    /// this field keep appending new tabs at the end.
    pub insertion: TabInsertion,
    /// Show pinned tabs in their own row above regular tabs. Legacy settings
    /// missing this field keep the shared-row behavior.
    pub pinned_separate_row: bool,
    /// Render tab labels, icons and close controls with the compact small-font
    /// metrics without changing editor text. Legacy settings keep the standard
    /// label size.
    pub small_font: bool,
}
impl EditorTabs {
    /// Whether tab-bar-only appearance choices (layout, icons, titles and
    /// hover paths) have a visible target. Closing policy, tab limits, preview
    /// tabs and alphabetical ordering stay active while the bar is hidden.
    pub fn appearance_enabled(self) -> bool {
        !self.position.is_hidden()
    }

    /// Whether the horizontal tab layout selector applies to the current
    /// placement. Hidden bars and vertical strips disable horizontal layouts.
    pub fn layout_enabled(self) -> bool {
        self.appearance_enabled() && !self.position.is_vertical()
    }

    /// Layout used for rendering and shown by the layout selector. Vertical
    /// strips always render one scrolling column; a hidden bar keeps showing
    /// the stored choice, which is preserved for a later visible placement.
    pub fn effective_layout(self) -> TabsLayout {
        if self.position.is_vertical() {
            TabsLayout::Scroll
        } else {
            self.layout
        }
    }

    /// Whether pinned tabs render in their own horizontal row. The stored
    /// preference survives temporary vertical or hidden placements.
    pub fn pinned_row_enabled(self) -> bool {
        self.pinned_separate_row && self.position.is_horizontal()
    }
}
impl Default for EditorTabs {
    fn default() -> Self {
        Self {
            limit: 30,
            policy: TabPolicy::Unchanged,
            after_close: AfterClose::Right,
            layout: TabsLayout::Scroll,
            position: TabPosition::Top,
            close_button_position: CloseButtonPosition::Right,
            mark_modified: true,
            icons: true,
            extensions: true,
            parent_on_duplicate: true,
            full_path: true,
            alphabetical: false,
            preview: true,
            insertion: TabInsertion::End,
            pinned_separate_row: false,
            small_font: false,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LanguageStyle {
    /// Columns a tab character occupies when rendered.
    pub tab_width: u8,
    /// Columns of one indentation level inserted and formatted with spaces.
    pub indent_width: u8,
    pub spaces: bool,
    pub single_quotes: bool,
    pub semicolons: bool,
    pub trailing_comma: TrailingComma,
    pub bracket_spacing: bool,
    /// ArkTS: insert a space before parentheses in function, component and
    /// method declarations and function expressions.
    pub space_before_declaration_parentheses: bool,
    /// ArkTS: insert a space before parentheses in function and component
    /// calls.
    pub space_before_call_parentheses: bool,
    /// ArkTS: insert a space before parentheses in control conditions
    /// (`if`, `for`, `while`, `do ... while`, `switch`, `catch`, `with`).
    pub space_before_control_parentheses: bool,
    /// ArkTS: insert spaces around binary, assignment, arrow and type
    /// operators.
    pub space_around_operators: bool,
    /// ArkTS: insert a space before block and declaration left braces.
    pub space_before_left_brace: bool,
    pub brace_next_line: bool,
    pub import_sort: bool,
    pub line_width: u16,
    pub keep_indents_on_empty_lines: bool,
    /// Maximum consecutive blank lines kept in script code.
    pub keep_blank_lines_in_code: u8,
    /// Minimum blank lines between the import block and the following code.
    pub blank_lines_after_imports: u8,
    /// Minimum blank lines around class, interface, struct and enum declarations.
    pub blank_lines_around_class: u8,
    /// Minimum blank lines around class fields.
    pub blank_lines_around_field: u8,
    /// Minimum blank lines around class methods.
    pub blank_lines_around_method: u8,
    /// Minimum blank lines around top-level and nested function declarations.
    pub blank_lines_around_function: u8,
    /// Minimum blank lines around interface fields.
    pub blank_lines_around_field_in_interface: u8,
    /// Minimum blank lines around interface methods.
    pub blank_lines_around_method_in_interface: u8,
    /// Minimum blank lines around ArkUI struct fields.
    pub blank_lines_around_field_in_struct: u8,
    /// Minimum blank lines around ArkUI struct methods and component statements.
    pub blank_lines_around_method_in_struct: u8,
    /// Arrays, object literals/type members, variable declarations, ES6
    /// import/export specifier lists and union/intersection types.
    pub array_wrapping: ArrayWrapping,
    pub object_wrapping: ObjectWrapping,
    pub variable_wrapping: VariableWrapping,
    pub import_wrapping: ImportWrapping,
    pub union_wrapping: UnionIntersectionWrapping,
}
impl Default for LanguageStyle {
    fn default() -> Self {
        let blank = crate::BlankLineRules::default();
        Self {
            tab_width: 2,
            indent_width: 2,
            spaces: true,
            single_quotes: true,
            semicolons: true,
            trailing_comma: TrailingComma::Keep,
            bracket_spacing: true,
            space_before_declaration_parentheses: false,
            space_before_call_parentheses: false,
            space_before_control_parentheses: true,
            space_around_operators: true,
            space_before_left_brace: true,
            brace_next_line: false,
            import_sort: false,
            line_width: 100,
            keep_indents_on_empty_lines: false,
            keep_blank_lines_in_code: blank.keep_in_code,
            blank_lines_after_imports: blank.after_imports,
            blank_lines_around_class: blank.around_class,
            blank_lines_around_field: blank.around_field,
            blank_lines_around_method: blank.around_method,
            blank_lines_around_function: blank.around_function,
            blank_lines_around_field_in_interface: blank.around_field_in_interface,
            blank_lines_around_method_in_interface: blank.around_method_in_interface,
            blank_lines_around_field_in_struct: blank.around_field_in_struct,
            blank_lines_around_method_in_struct: blank.around_method_in_struct,
            array_wrapping: ArrayWrapping::default(),
            object_wrapping: ObjectWrapping::default(),
            variable_wrapping: VariableWrapping::default(),
            import_wrapping: ImportWrapping::default(),
            union_wrapping: UnionIntersectionWrapping::default(),
        }
    }
}
impl<'de> Deserialize<'de> for LanguageStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default)]
        struct Raw {
            tab_width: Option<u8>,
            indent_width: Option<u8>,
            spaces: bool,
            single_quotes: bool,
            semicolons: bool,
            trailing_comma: TrailingComma,
            bracket_spacing: bool,
            space_before_declaration_parentheses: bool,
            space_before_call_parentheses: bool,
            space_before_control_parentheses: bool,
            space_around_operators: bool,
            space_before_left_brace: bool,
            brace_next_line: bool,
            import_sort: bool,
            line_width: u16,
            keep_indents_on_empty_lines: bool,
            keep_blank_lines_in_code: u8,
            blank_lines_after_imports: u8,
            blank_lines_around_class: u8,
            blank_lines_around_field: u8,
            blank_lines_around_method: u8,
            blank_lines_around_function: u8,
            blank_lines_around_field_in_interface: u8,
            blank_lines_around_method_in_interface: u8,
            blank_lines_around_field_in_struct: u8,
            blank_lines_around_method_in_struct: u8,
            array_wrapping: ArrayWrapping,
            object_wrapping: ObjectWrapping,
            variable_wrapping: VariableWrapping,
            import_wrapping: ImportWrapping,
            union_wrapping: UnionIntersectionWrapping,
        }
        impl Default for Raw {
            fn default() -> Self {
                let default = LanguageStyle::default();
                Self {
                    tab_width: None,
                    indent_width: None,
                    spaces: default.spaces,
                    single_quotes: default.single_quotes,
                    semicolons: default.semicolons,
                    trailing_comma: default.trailing_comma,
                    bracket_spacing: default.bracket_spacing,
                    space_before_declaration_parentheses: default
                        .space_before_declaration_parentheses,
                    space_before_call_parentheses: default.space_before_call_parentheses,
                    space_before_control_parentheses: default.space_before_control_parentheses,
                    space_around_operators: default.space_around_operators,
                    space_before_left_brace: default.space_before_left_brace,
                    brace_next_line: default.brace_next_line,
                    import_sort: default.import_sort,
                    line_width: default.line_width,
                    keep_indents_on_empty_lines: default.keep_indents_on_empty_lines,
                    keep_blank_lines_in_code: default.keep_blank_lines_in_code,
                    blank_lines_after_imports: default.blank_lines_after_imports,
                    blank_lines_around_class: default.blank_lines_around_class,
                    blank_lines_around_field: default.blank_lines_around_field,
                    blank_lines_around_method: default.blank_lines_around_method,
                    blank_lines_around_function: default.blank_lines_around_function,
                    blank_lines_around_field_in_interface: default
                        .blank_lines_around_field_in_interface,
                    blank_lines_around_method_in_interface: default
                        .blank_lines_around_method_in_interface,
                    blank_lines_around_field_in_struct: default.blank_lines_around_field_in_struct,
                    blank_lines_around_method_in_struct: default
                        .blank_lines_around_method_in_struct,
                    array_wrapping: default.array_wrapping,
                    object_wrapping: default.object_wrapping,
                    variable_wrapping: default.variable_wrapping,
                    import_wrapping: default.import_wrapping,
                    union_wrapping: default.union_wrapping,
                }
            }
        }
        let raw = Raw::deserialize(deserializer)?;
        let default = LanguageStyle::default();
        // Older profiles stored one width for both tabs and indentation.
        let (tab_width, indent_width) = match (raw.tab_width, raw.indent_width) {
            (Some(tab), Some(indent)) => (tab, indent),
            (Some(tab), None) => (tab, tab),
            (None, Some(indent)) => (indent, indent),
            (None, None) => (default.tab_width, default.indent_width),
        };
        Ok(Self {
            tab_width,
            indent_width,
            spaces: raw.spaces,
            single_quotes: raw.single_quotes,
            semicolons: raw.semicolons,
            trailing_comma: raw.trailing_comma,
            bracket_spacing: raw.bracket_spacing,
            space_before_declaration_parentheses: raw.space_before_declaration_parentheses,
            space_before_call_parentheses: raw.space_before_call_parentheses,
            space_before_control_parentheses: raw.space_before_control_parentheses,
            space_around_operators: raw.space_around_operators,
            space_before_left_brace: raw.space_before_left_brace,
            brace_next_line: raw.brace_next_line,
            import_sort: raw.import_sort,
            line_width: raw.line_width,
            keep_indents_on_empty_lines: raw.keep_indents_on_empty_lines,
            keep_blank_lines_in_code: raw.keep_blank_lines_in_code,
            blank_lines_after_imports: raw.blank_lines_after_imports,
            blank_lines_around_class: raw.blank_lines_around_class,
            blank_lines_around_field: raw.blank_lines_around_field,
            blank_lines_around_method: raw.blank_lines_around_method,
            blank_lines_around_function: raw.blank_lines_around_function,
            blank_lines_around_field_in_interface: raw.blank_lines_around_field_in_interface,
            blank_lines_around_method_in_interface: raw.blank_lines_around_method_in_interface,
            blank_lines_around_field_in_struct: raw.blank_lines_around_field_in_struct,
            blank_lines_around_method_in_struct: raw.blank_lines_around_method_in_struct,
            array_wrapping: raw.array_wrapping,
            object_wrapping: raw.object_wrapping,
            variable_wrapping: raw.variable_wrapping,
            import_wrapping: raw.import_wrapping,
            union_wrapping: raw.union_wrapping,
        })
    }
}
impl LanguageStyle {
    pub fn valid(self) -> bool {
        (1..=16).contains(&self.tab_width)
            && (1..=16).contains(&self.indent_width)
            && (40..=320).contains(&self.line_width)
            && self.blank_line_rules().valid()
            && self.array_wrapping.valid()
            && self.object_wrapping.valid()
            && self.variable_wrapping.valid()
            && self.import_wrapping.valid()
            && self.union_wrapping.valid()
    }

    pub fn blank_line_rules(self) -> crate::BlankLineRules {
        crate::BlankLineRules {
            keep_in_code: self.keep_blank_lines_in_code,
            after_imports: self.blank_lines_after_imports,
            around_class: self.blank_lines_around_class,
            around_field: self.blank_lines_around_field,
            around_method: self.blank_lines_around_method,
            around_function: self.blank_lines_around_function,
            around_field_in_interface: self.blank_lines_around_field_in_interface,
            around_method_in_interface: self.blank_lines_around_method_in_interface,
            around_field_in_struct: self.blank_lines_around_field_in_struct,
            around_method_in_struct: self.blank_lines_around_method_in_struct,
        }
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
    /// Normalize file-type associations loaded outside serde: extensions lose
    /// whitespace, leading dots and case, and legacy empty languages migrate to
    /// the canonical Plain Text name.
    pub fn normalize_file_types(&mut self) {
        for rule in &mut self.file_types {
            rule.normalize();
        }
    }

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
    use super::super::wrapping::WrapStrategy;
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
        assert_eq!(
            options.editor_tabs.close_button_position,
            CloseButtonPosition::Right
        );
        assert_eq!(options.editor_tabs.limit, 30);
        assert!(options.editor_tabs.mark_modified);
        let legacy_tabs: EditorTabs = serde_json::from_str("{}").unwrap();
        assert_eq!(
            legacy_tabs.close_button_position,
            CloseButtonPosition::Right
        );
        assert!(legacy_tabs.mark_modified);
        for value in [
            CloseButtonPosition::Left,
            CloseButtonPosition::Right,
            CloseButtonPosition::None,
        ] {
            let encoded = serde_json::to_string(&value).unwrap();
            let decoded: CloseButtonPosition = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, value);
        }
        assert_eq!(options.editor_tabs.insertion, TabInsertion::End);
        assert!(!options.editor_tabs.pinned_separate_row);
        assert!(!options.editor_tabs.pinned_row_enabled());
        assert!(!options.editor_tabs.small_font);
        assert!(options.valid());
        assert!(options.editorconfig);
        assert!(options.detect_indent);
        let legacy: EditorOptions = serde_json::from_str(r#"{"editorconfig":false}"#).unwrap();
        assert!(!legacy.editorconfig);
        assert!(legacy.detect_indent);
        options.sticky_lines.max_lines = 0;
        assert!(!options.valid());
        options.sticky_lines.max_lines = 11;
        assert!(!options.valid());
        options.general.ruler_column = 10;
        assert!(!options.valid());
        let json = serde_json::to_string(&EditorOptions::default()).unwrap();
        let decoded: EditorOptions = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, EditorOptions::default());

        let mut tabs = EditorTabs {
            layout: TabsLayout::MultipleRows,
            position: TabPosition::Left,
            ..Default::default()
        };
        assert!(!tabs.layout_enabled());
        assert_eq!(tabs.effective_layout(), TabsLayout::Scroll);
        assert_eq!(tabs.layout, TabsLayout::MultipleRows);
        tabs.position = TabPosition::Right;
        assert_eq!(tabs.effective_layout(), TabsLayout::Scroll);
        tabs.position = TabPosition::Bottom;
        assert!(tabs.layout_enabled());
        assert_eq!(tabs.effective_layout(), TabsLayout::MultipleRows);
        assert_eq!(tabs.layout, TabsLayout::MultipleRows);

        tabs.position = TabPosition::None;
        assert!(tabs.position.is_hidden());
        assert!(!tabs.appearance_enabled());
        assert!(!tabs.layout_enabled());
        assert_eq!(tabs.effective_layout(), TabsLayout::MultipleRows);
        assert_eq!(tabs.layout, TabsLayout::MultipleRows);
        tabs.position = TabPosition::Top;
        assert!(!tabs.position.is_hidden());
        assert!(tabs.appearance_enabled());
        assert!(tabs.layout_enabled());
        assert_eq!(tabs.effective_layout(), TabsLayout::MultipleRows);
        let legacy_tabs: EditorTabs = serde_json::from_str(r#"{"position":"Top"}"#).unwrap();
        assert_eq!(legacy_tabs.insertion, TabInsertion::End);
        assert!(!legacy_tabs.pinned_separate_row);
        assert!(!legacy_tabs.pinned_row_enabled());
        tabs.mark_modified = false;
        assert!(!tabs.mark_modified);
        assert!(!legacy_tabs.small_font);
        for value in [TabInsertion::End, TabInsertion::NextToCurrent] {
            let encoded = serde_json::to_string(&value).unwrap();
            let decoded: TabInsertion = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, value);
        }
        tabs.pinned_separate_row = true;
        for position in [TabPosition::Top, TabPosition::Bottom] {
            tabs.position = position;
            assert!(position.is_horizontal());
            assert!(tabs.pinned_row_enabled());
        }
        for position in [TabPosition::Left, TabPosition::Right, TabPosition::None] {
            tabs.position = position;
            assert!(!position.is_horizontal());
            assert!(!tabs.pinned_row_enabled());
            assert!(tabs.pinned_separate_row, "stored preference must survive");
        }
        tabs.small_font = true;
        let json = serde_json::to_string(&tabs).unwrap();
        let restored: EditorTabs = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, tabs);
        assert!(restored.small_font);
    }

    #[test]
    fn file_type_rules_default_to_plaintext_and_migrate_empty_language() {
        let default_rule = FileTypeRule::default();
        assert_eq!(default_rule.extension, "");
        assert_eq!(default_rule.language, DEFAULT_FILE_TYPE_LANGUAGE);
        assert_eq!(
            serde_json::to_value(&default_rule).unwrap()["language"],
            "plaintext"
        );

        for raw in [
            r#"{"extension":"ets","language":""}"#,
            r#"{"extension":"ets","language":"   "}"#,
            r#"{"extension":"ets"}"#,
        ] {
            let migrated: FileTypeRule = serde_json::from_str(raw).unwrap();
            assert_eq!(migrated.extension, "ets");
            assert_eq!(migrated.language, "plaintext", "migrating {raw}");
        }

        let explicit: FileTypeRule =
            serde_json::from_str(r#"{"extension":"ets","language":"rust"}"#).unwrap();
        assert_eq!(explicit.language, "rust");
        let reopened: FileTypeRule =
            serde_json::from_str(&serde_json::to_string(&explicit).unwrap()).unwrap();
        assert_eq!(reopened, explicit);

        let legacy_prefs: crate::IdePreferences = serde_json::from_str(
            r#"{"editor_options":{"file_types":[{"extension":"ets","language":""}]}}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_prefs.editor_options.file_types[0].language,
            "plaintext"
        );

        let mut prefs = crate::IdePreferences::default();
        prefs.editor_options.file_types.push(FileTypeRule {
            extension: "ets".into(),
            language: " ".into(),
        });
        prefs.normalize_file_types();
        assert_eq!(prefs.editor_options.file_types[0].language, "plaintext");
    }

    #[test]
    fn file_type_extensions_normalize_clear_forms_and_reject_composites() {
        for (raw, expected) in [
            ("ets", "ets"),
            ("*.ets", "ets"),
            (".ets", "ets"),
            ("  *.ETS  ", "ets"),
            ("\t.mjs\n", "mjs"),
            ("C++", "c++"),
            ("*.d.ts", "d.ts"),
            ("", ""),
            ("   ", ""),
        ] {
            assert_eq!(
                normalized_file_type_extension(raw),
                expected,
                "normalizing {raw:?}"
            );
        }

        for valid in ["ets", "mjs", "c++", "c_1", "x-y"] {
            assert!(valid_file_type_extension(valid), "{valid}");
        }
        for invalid in [
            "", "d.ts", "*.d.ts", "*", "ets*", "et?s", "ets.", ".ets", "a/b", "a\\b", "et s",
            "../ets",
        ] {
            assert!(!valid_file_type_extension(invalid), "{invalid}");
        }

        let mut rule = FileTypeRule {
            extension: "  *.ETS ".into(),
            language: "rust".into(),
        };
        rule.normalize_extension();
        assert_eq!(rule.extension, "ets");
        assert!(rule.has_valid_extension());

        let mut composite = FileTypeRule {
            extension: "*.d.ts".into(),
            language: "rust".into(),
        };
        composite.normalize_extension();
        assert_eq!(composite.extension, "d.ts");
        assert!(!composite.has_valid_extension());

        let migrated: FileTypeRule =
            serde_json::from_str(r#"{"extension":"*.ets","language":"rust"}"#).unwrap();
        assert_eq!(migrated.extension, "ets");
        assert!(migrated.has_valid_extension());
        let loaded_composite: FileTypeRule =
            serde_json::from_str(r#"{"extension":"*.d.ts","language":"rust"}"#).unwrap();
        assert_eq!(loaded_composite.extension, "d.ts");
        assert!(!loaded_composite.has_valid_extension());

        let mut prefs = crate::IdePreferences::default();
        prefs.editor_options.file_types.push(FileTypeRule {
            extension: " .Log ".into(),
            language: "plaintext".into(),
        });
        prefs.normalize_file_types();
        assert_eq!(prefs.editor_options.file_types[0].extension, "log");
    }

    #[test]
    fn file_type_rules_normalize_extensions_and_flag_ambiguous_duplicates() {
        assert_eq!(normalized_file_type_extension("  .ETS \t"), "ets");
        assert_eq!(normalized_file_type_extension("..d.ts"), "d.ts");
        assert_eq!(normalized_file_type_extension("  "), "");
        assert_eq!(normalize_file_type_language("  TS "), "typescript");
        assert_eq!(normalize_file_type_language("xml"), "hml");
        assert_eq!(normalize_file_type_language("  "), "plaintext");
        assert_eq!(normalize_file_type_language("Custom"), "custom");

        let loaded: FileTypeRule =
            serde_json::from_str(r#"{"extension":"  .ETS  ","language":"Rust"}"#).unwrap();
        assert_eq!(loaded.extension, "ets");
        assert_eq!(loaded.language, "Rust");

        let mut prefs = crate::IdePreferences::default();
        prefs.editor_options.file_types = vec![
            FileTypeRule {
                extension: "  .ETS  ".into(),
                language: "Rust".into(),
            },
            FileTypeRule {
                extension: "ets".into(),
                language: "rust".into(),
            },
        ];
        prefs.normalize_file_types();
        assert_eq!(prefs.editor_options.file_types[0].extension, "ets");
        assert_eq!(prefs.editor_options.file_types[1].extension, "ets");

        let rule = |extension: &str, language: &str| FileTypeRule {
            extension: extension.into(),
            language: language.into(),
        };
        let conflicts = file_type_conflicts(&[
            rule("ets", "rust"),
            rule(" .ETS ", "Rust"),
            rule("ETS", "css"),
            rule(".ets", "ts"),
            rule("ts", "css"),
            rule("", "rust"),
            rule(" . ", "css"),
        ]);
        assert_eq!(conflicts.len(), 7);
        assert!(conflicts[0].is_none());
        assert!(conflicts[1].is_none(), "same language is consistent");
        assert_eq!(
            conflicts[2],
            Some(FileTypeConflict {
                earlier: 0,
                extension: "ets".into(),
                earlier_language: "rust".into(),
            })
        );
        assert_eq!(
            conflicts[3],
            Some(FileTypeConflict {
                earlier: 0,
                extension: "ets".into(),
                earlier_language: "rust".into(),
            })
        );
        assert!(conflicts[4].is_none());
        assert!(conflicts[5].is_none(), "empty extension never matches");
        assert!(conflicts[6].is_none(), "dots-only extension never matches");

        let aliases = file_type_conflicts(&[
            rule("ets", "typescript"),
            rule(".ETS", "ts"),
            rule("ets", "javascript"),
        ]);
        assert!(aliases.iter().all(Option::is_none));
    }

    #[test]
    fn language_style_serializes_indent_width_and_migrates_legacy_tab_width() {
        let legacy: LanguageStyle =
            serde_json::from_str(r#"{"tab_width":4,"spaces":false}"#).unwrap();
        assert_eq!(legacy.tab_width, 4);
        assert_eq!(legacy.indent_width, 4);
        assert!(!legacy.spaces);

        let style = LanguageStyle {
            tab_width: 4,
            indent_width: 2,
            spaces: true,
            ..Default::default()
        };
        let saved = serde_json::to_value(style).unwrap();
        assert_eq!(saved["tab_width"], 4);
        assert_eq!(saved["indent_width"], 2);
        let restored: LanguageStyle = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, style);

        let missing: LanguageStyle = serde_json::from_str("{}").unwrap();
        assert_eq!(missing, LanguageStyle::default());
        let only_indent: LanguageStyle = serde_json::from_str(r#"{"indent_width":3}"#).unwrap();
        assert_eq!((only_indent.tab_width, only_indent.indent_width), (3, 3));

        let mut options = EditorOptions::default();
        options.code_style.arkts = Some(style);
        let reopened: EditorOptions =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(reopened.code_style.arkts, Some(style));
        options.code_style.arkts.as_mut().unwrap().indent_width = 0;
        assert!(!options.valid());

        let mut prefs = crate::IdePreferences::default();
        prefs.editor_options.code_style.arkts = Some(style);
        let reopened: crate::IdePreferences =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(reopened.editor_options.code_style.arkts, Some(style));

        let legacy_prefs: crate::IdePreferences =
            serde_json::from_str(r#"{"editor_options":{"code_style":{"arkts":{"tab_width":6}}}}"#)
                .unwrap();
        let migrated = legacy_prefs.editor_options.code_style.arkts.unwrap();
        assert_eq!((migrated.tab_width, migrated.indent_width), (6, 6));
        assert_eq!(migrated.keep_blank_lines_in_code, 2);
        assert_eq!(migrated.blank_lines_after_imports, 1);
        assert_eq!(migrated.blank_lines_around_field_in_struct, 0);
    }

    #[test]
    fn language_style_blank_line_rules_validate_and_round_trip() {
        let mut style = LanguageStyle {
            keep_blank_lines_in_code: 4,
            blank_lines_after_imports: 2,
            blank_lines_around_class: 1,
            blank_lines_around_field: 1,
            blank_lines_around_method: 2,
            blank_lines_around_function: 2,
            blank_lines_around_field_in_interface: 1,
            blank_lines_around_method_in_interface: 2,
            blank_lines_around_field_in_struct: 1,
            blank_lines_around_method_in_struct: 2,
            ..Default::default()
        };
        assert!(style.valid());
        let saved = serde_json::to_value(style).unwrap();
        assert_eq!(saved["keep_blank_lines_in_code"], 4);
        assert_eq!(saved["blank_lines_around_field_in_struct"], 1);
        let restored: LanguageStyle = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, style);
        assert_eq!(restored.blank_line_rules().keep_in_code, 4);
        assert_eq!(restored.blank_line_rules().around_method_in_struct, 2);

        // Profiles saved before blank-line settings existed keep DevEco defaults.
        let legacy: LanguageStyle =
            serde_json::from_str(r#"{"indent_width":4,"keep_indents_on_empty_lines":true}"#)
                .unwrap();
        assert_eq!(legacy.keep_blank_lines_in_code, 2);
        assert_eq!(legacy.blank_lines_after_imports, 1);
        assert_eq!(legacy.blank_lines_around_class, 1);
        assert_eq!(legacy.blank_lines_around_method_in_struct, 1);

        style.keep_blank_lines_in_code = crate::MAX_BLANK_LINES + 1;
        assert!(!style.valid());
        style.keep_blank_lines_in_code = 2;
        style.blank_lines_around_field_in_struct = crate::MAX_BLANK_LINES + 1;
        assert!(!style.valid());
    }

    #[test]
    fn arkts_spacing_defaults_serialize_and_migrate_legacy_profiles() {
        let defaults = LanguageStyle::default();
        assert!(!defaults.space_before_declaration_parentheses);
        assert!(!defaults.space_before_call_parentheses);
        assert!(defaults.space_before_control_parentheses);
        assert!(defaults.space_around_operators);
        assert!(defaults.space_before_left_brace);
        assert!(defaults.bracket_spacing);

        let legacy: LanguageStyle =
            serde_json::from_str(r#"{"tab_width":4,"spaces":true,"bracket_spacing":false}"#)
                .unwrap();
        assert_eq!(
            (
                legacy.tab_width,
                legacy.indent_width,
                legacy.bracket_spacing,
                legacy.space_before_declaration_parentheses,
                legacy.space_before_call_parentheses,
                legacy.space_before_control_parentheses,
                legacy.space_around_operators,
                legacy.space_before_left_brace,
            ),
            (4, 4, false, false, false, true, true, true)
        );

        let style = LanguageStyle {
            space_before_declaration_parentheses: true,
            space_before_call_parentheses: true,
            space_before_control_parentheses: false,
            space_around_operators: false,
            space_before_left_brace: false,
            bracket_spacing: false,
            ..Default::default()
        };
        let saved = serde_json::to_value(style).unwrap();
        assert_eq!(saved["space_before_declaration_parentheses"], true);
        assert_eq!(saved["space_before_call_parentheses"], true);
        assert_eq!(saved["space_before_control_parentheses"], false);
        assert_eq!(saved["space_around_operators"], false);
        assert_eq!(saved["space_before_left_brace"], false);
        let restored: LanguageStyle = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, style);

        let mut options = EditorOptions::default();
        options.code_style.arkts = Some(style);
        let reopened: EditorOptions =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(reopened.code_style.arkts, Some(style));
        assert!(reopened.valid());
    }

    #[test]
    fn language_style_wrapping_rules_round_trip_with_legacy_defaults() {
        let legacy: LanguageStyle = serde_json::from_str(
            r#"{"line_width":80,"array_wrapping":{"strategy":"WrapAlways"},
                "object_wrapping":{"strategy":"ChopDownIfLong"},
                "variable_wrapping":{"strategy":"DoNotWrap"},
                "union_wrapping":{"strategy":"WrapAlways","align_when_multiline":true}}"#,
        )
        .unwrap();
        assert_eq!(legacy.array_wrapping.strategy, WrapStrategy::WrapAlways);
        assert!(legacy.array_wrapping.new_line_after_open_bracket);
        assert!(legacy.array_wrapping.closing_bracket_on_new_line);
        assert_eq!(
            legacy.object_wrapping.strategy,
            WrapStrategy::ChopDownIfLong
        );
        assert_eq!(legacy.variable_wrapping.strategy, WrapStrategy::DoNotWrap);
        assert_eq!(
            legacy.import_wrapping.strategy,
            WrapStrategy::WrapIfNecessary
        );
        assert_eq!(legacy.union_wrapping.strategy, WrapStrategy::WrapAlways);
        assert!(legacy.union_wrapping.align_when_multiline);
        assert!(legacy.valid());

        let style = LanguageStyle {
            array_wrapping: ArrayWrapping {
                strategy: WrapStrategy::DoNotWrap,
                new_line_after_open_bracket: false,
                closing_bracket_on_new_line: false,
                align_when_multiline: true,
            },
            object_wrapping: ObjectWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            variable_wrapping: VariableWrapping {
                strategy: WrapStrategy::ChopDownIfLong,
            },
            import_wrapping: ImportWrapping {
                strategy: WrapStrategy::WrapAlways,
            },
            union_wrapping: UnionIntersectionWrapping {
                strategy: WrapStrategy::DoNotWrap,
                align_when_multiline: true,
            },
            ..Default::default()
        };
        let saved = serde_json::to_value(style).unwrap();
        assert_eq!(saved["array_wrapping"]["strategy"], "DoNotWrap");
        assert_eq!(saved["import_wrapping"]["strategy"], "WrapAlways");
        let restored: LanguageStyle = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, style);

        let mut options = EditorOptions::default();
        options.code_style.arkts = Some(style);
        let reopened: EditorOptions =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(reopened.code_style.arkts, Some(style));
        assert!(reopened.valid());
        assert!(
            serde_json::from_str::<LanguageStyle>(r#"{"import_wrapping":{"strategy":"Bad"}}"#)
                .is_err()
        );
    }
}

/// The active profile is the workspace's normal code-linter.json5 policy.
/// Only inactive profiles need snapshots. Keeping overrides keyed by rule ID
/// lets new rules retain the engine default after an upgrade unless the
/// profile asks for newly introduced rules to start disabled.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InspectionProfile {
    #[default]
    Project,
    Default,
    /// A named profile stored in the current project's preferences.
    Named(String),
    /// A named profile stored in IDE preferences and shared by all projects.
    Ide(String),
}

/// Named project-relative glob scope used by inspection rule overrides.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectionScope {
    pub name: String,
    /// Glob patterns relative to the workspace root, in priority order.
    pub patterns: Vec<String>,
}

/// One rule's state inside an inactive inspection profile. Scoped overrides
/// travel with the rule so switching profiles does not lose file-scope settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    from = "InspectionRuleOverrideRepr",
    into = "InspectionRuleOverrideRepr"
)]
pub struct InspectionRuleOverride {
    pub enabled: bool,
    pub severity: crate::DiagnosticSeverity,
    pub scopes: Vec<crate::LintRuleScope>,
}

impl Default for InspectionRuleOverride {
    fn default() -> Self {
        Self {
            enabled: false,
            severity: crate::DiagnosticSeverity::Warning,
            scopes: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum InspectionRuleOverrideRepr {
    Legacy((bool, crate::DiagnosticSeverity)),
    Full {
        enabled: bool,
        severity: crate::DiagnosticSeverity,
        #[serde(default)]
        scopes: Vec<crate::LintRuleScope>,
    },
}

impl From<InspectionRuleOverrideRepr> for InspectionRuleOverride {
    fn from(value: InspectionRuleOverrideRepr) -> Self {
        match value {
            InspectionRuleOverrideRepr::Legacy((enabled, severity)) => Self {
                enabled,
                severity,
                scopes: Vec::new(),
            },
            InspectionRuleOverrideRepr::Full {
                enabled,
                severity,
                scopes,
            } => Self {
                enabled,
                severity,
                scopes,
            },
        }
    }
}

impl From<InspectionRuleOverride> for InspectionRuleOverrideRepr {
    fn from(value: InspectionRuleOverride) -> Self {
        if value.scopes.is_empty() {
            Self::Legacy((value.enabled, value.severity))
        } else {
            Self::Full {
                enabled: value.enabled,
                severity: value.severity,
                scopes: value.scopes,
            }
        }
    }
}

pub type InspectionOverrides = BTreeMap<String, InspectionRuleOverride>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectionProfiles {
    pub active: InspectionProfile,
    pub project: InspectionOverrides,
    pub default_rules: InspectionOverrides,
    pub named: BTreeMap<String, InspectionOverrides>,
    /// Rules added after the project profile was configured start disabled.
    pub project_disable_new: bool,
    /// Rules added after the default profile was configured start disabled.
    pub default_disable_new: bool,
    /// Named profiles that disable newly introduced rules by default.
    pub named_disable_new: BTreeMap<String, bool>,
}

/// Portable single-profile document exchanged through Export/Import Profile.
pub const INSPECTION_PROFILE_FORMAT: &str = "open-deveco-inspection-profile";
pub const INSPECTION_PROFILE_VERSION: u8 = 1;
pub const MAX_INSPECTION_PROFILE_RULES: usize = 4096;
const MAX_INSPECTION_PROFILE_NAME: usize = 100;
const MAX_INSPECTION_PROFILE_CODE: usize = 256;
const MAX_INSPECTION_PROFILE_SCOPES: usize = 64;
const MAX_INSPECTION_PROFILE_FILES: usize = 64;
const MAX_INSPECTION_PROFILE_PATTERN: usize = 256;

/// One rule override stored inside an exported inspection profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectionProfileRule {
    pub enabled: bool,
    pub severity: crate::DiagnosticSeverity,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<crate::LintRuleScope>,
}

/// Self-describing JSON document for one inspection profile. The format tag
/// and version keep unrelated JSON files from being accepted as profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectionProfileDocument {
    pub format: String,
    pub version: u8,
    pub name: String,
    #[serde(default)]
    pub disable_new_rules: bool,
    #[serde(default)]
    pub rules: BTreeMap<String, InspectionProfileRule>,
}

fn invalid_profile(reason: impl std::fmt::Display) -> crate::CoreError {
    crate::CoreError::InvalidInput(format!("Invalid inspection profile: {}", reason))
}

impl InspectionProfileDocument {
    pub fn from_overrides(
        name: impl Into<String>,
        disable_new_rules: bool,
        overrides: &InspectionOverrides,
    ) -> Self {
        let rules = overrides
            .iter()
            .map(|(code, rule)| {
                (
                    code.clone(),
                    InspectionProfileRule {
                        enabled: rule.enabled,
                        severity: rule.severity,
                        scopes: rule.scopes.clone(),
                    },
                )
            })
            .collect();
        Self {
            format: INSPECTION_PROFILE_FORMAT.into(),
            version: INSPECTION_PROFILE_VERSION,
            name: name.into(),
            disable_new_rules,
            rules,
        }
    }

    pub fn overrides(&self) -> InspectionOverrides {
        self.rules
            .iter()
            .map(|(code, rule)| {
                (
                    code.clone(),
                    InspectionRuleOverride {
                        enabled: rule.enabled,
                        severity: rule.severity,
                        scopes: rule.scopes.clone(),
                    },
                )
            })
            .collect()
    }

    pub fn validate(&self) -> crate::CoreResult<()> {
        if self.format != INSPECTION_PROFILE_FORMAT {
            return Err(invalid_profile(format!(
                "unsupported format {:?}",
                self.format
            )));
        }
        if self.version != INSPECTION_PROFILE_VERSION {
            return Err(invalid_profile(format!(
                "unsupported version {}",
                self.version
            )));
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > MAX_INSPECTION_PROFILE_NAME
            || self.name.chars().any(char::is_control)
        {
            return Err(invalid_profile(
                "name must contain 1 to 100 characters without control characters",
            ));
        }
        if self.rules.len() > MAX_INSPECTION_PROFILE_RULES {
            return Err(invalid_profile(format!(
                "at most {MAX_INSPECTION_PROFILE_RULES} rules are supported"
            )));
        }
        for (code, rule) in &self.rules {
            if code.trim().is_empty()
                || code.chars().count() > MAX_INSPECTION_PROFILE_CODE
                || code.chars().any(char::is_control)
            {
                return Err(invalid_profile(
                    "rule codes must be non-empty and without control characters",
                ));
            }
            if rule.scopes.len() > MAX_INSPECTION_PROFILE_SCOPES {
                return Err(invalid_profile(format!(
                    "rule {code} has more than {MAX_INSPECTION_PROFILE_SCOPES} scopes"
                )));
            }
            for scope in &rule.scopes {
                if scope.files.is_empty()
                    || scope.files.len() > MAX_INSPECTION_PROFILE_FILES
                    || scope.files.iter().any(|pattern| {
                        pattern.trim().is_empty()
                            || pattern.chars().count() > MAX_INSPECTION_PROFILE_PATTERN
                            || pattern.chars().any(char::is_control)
                    })
                {
                    return Err(invalid_profile(format!(
                        "rule {code} has an invalid scope pattern"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Parse and validate a JSON document read from an import file.
    pub fn parse_json(source: &str) -> crate::CoreResult<Self> {
        let document: Self = serde_json::from_str(source).map_err(invalid_profile)?;
        document.validate()?;
        Ok(document)
    }

    /// Validate and serialize a document written to an export file.
    pub fn to_json(&self) -> crate::CoreResult<String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(invalid_profile)
    }
}

impl InspectionProfiles {
    /// Snapshot stored for a project-scope `id`. Only `Project` and `Default`
    /// always exist; IDE-scope profiles live in [`IdeInspectionProfiles`].
    pub fn overrides(&self, id: &InspectionProfile) -> Option<&InspectionOverrides> {
        match id {
            InspectionProfile::Project => Some(&self.project),
            InspectionProfile::Default => Some(&self.default_rules),
            InspectionProfile::Named(name) => self.named.get(name),
            InspectionProfile::Ide(_) => None,
        }
    }

    pub fn overrides_mut(&mut self, id: &InspectionProfile) -> Option<&mut InspectionOverrides> {
        match id {
            InspectionProfile::Project => Some(&mut self.project),
            InspectionProfile::Default => Some(&mut self.default_rules),
            InspectionProfile::Named(name) => self.named.get_mut(name),
            InspectionProfile::Ide(_) => None,
        }
    }

    /// Whether rules introduced after the profile was configured start disabled.
    pub fn disable_new_rules(&self, id: &InspectionProfile) -> bool {
        match id {
            InspectionProfile::Project => self.project_disable_new,
            InspectionProfile::Default => self.default_disable_new,
            InspectionProfile::Named(name) => {
                self.named_disable_new.get(name).copied().unwrap_or(false)
            }
            InspectionProfile::Ide(_) => false,
        }
    }

    pub fn set_disable_new_rules(&mut self, id: &InspectionProfile, disable: bool) {
        match id {
            InspectionProfile::Project => self.project_disable_new = disable,
            InspectionProfile::Default => self.default_disable_new = disable,
            InspectionProfile::Named(name) => {
                if disable {
                    self.named_disable_new.insert(name.clone(), true);
                } else {
                    self.named_disable_new.remove(name);
                }
            }
            InspectionProfile::Ide(_) => {}
        }
    }
}

/// Named inspection profiles stored in IDE preferences and shared across every
/// project. Project-scope profiles remain in
/// [`IdePreferences::inspection_profiles`](crate::IdePreferences).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdeInspectionProfiles {
    pub named: BTreeMap<String, InspectionOverrides>,
    /// Named IDE profiles that disable newly introduced rules by default.
    pub named_disable_new: BTreeMap<String, bool>,
}

impl IdeInspectionProfiles {
    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.named_disable_new.is_empty()
    }

    pub fn overrides(&self, name: &str) -> Option<&InspectionOverrides> {
        self.named.get(name)
    }

    pub fn overrides_mut(&mut self, name: &str) -> Option<&mut InspectionOverrides> {
        self.named.get_mut(name)
    }

    pub fn disable_new_rules(&self, name: &str) -> bool {
        self.named_disable_new.get(name).copied().unwrap_or(false)
    }

    pub fn set_disable_new_rules(&mut self, name: &str, disable: bool) {
        if disable {
            self.named_disable_new.insert(name.to_owned(), true);
        } else {
            self.named_disable_new.remove(name);
        }
    }
}

#[cfg(test)]
mod inspection_profile_tests {
    use super::*;

    #[test]
    fn portable_profile_document_round_trips_overrides_and_policy() {
        let mut overrides = InspectionOverrides::new();
        overrides.insert(
            "arkts-no-var".into(),
            InspectionRuleOverride {
                enabled: false,
                severity: crate::DiagnosticSeverity::Error,
                scopes: vec![crate::LintRuleScope {
                    files: vec!["tests/**".into()],
                    enabled: true,
                    severity: crate::DiagnosticSeverity::Information,
                }],
            },
        );
        let document = InspectionProfileDocument::from_overrides("Mobile", true, &overrides);
        let json = document.to_json().unwrap();
        let restored = InspectionProfileDocument::parse_json(&json).unwrap();
        assert_eq!(restored.name, "Mobile");
        assert!(restored.disable_new_rules);
        assert_eq!(restored.overrides(), overrides);
        assert_eq!(
            restored.to_json().unwrap(),
            json,
            "exercises deterministic rule ordering"
        );
    }

    #[test]
    fn portable_profile_document_rejects_bad_format_names_and_rules() {
        let valid = || InspectionProfileDocument {
            format: INSPECTION_PROFILE_FORMAT.into(),
            version: INSPECTION_PROFILE_VERSION,
            name: "Mobile".into(),
            disable_new_rules: false,
            rules: BTreeMap::new(),
        };
        assert!(InspectionProfileDocument::parse_json(&valid().to_json().unwrap()).is_ok());
        for source in [
            "{}",
            r#"{"format":"other","version":1,"name":"Mobile"}"#,
            r#"{"format":"open-deveco-inspection-profile","version":2,"name":"Mobile"}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":""}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","extra":true}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":{"arkts-no-var":{"enabled":true,"severity":"Error","unknown":1}}}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":{"arkts-no-var":{"enabled":true}}}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":{"arkts-no-var":{"enabled":true,"severity":"Error","scopes":[{"files":[],"enabled":true,"severity":"Warning"}]}}}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":{"arkts-no-var":{"enabled":true,"severity":"Error","scopes":[{"files":["\n"],"enabled":true,"severity":"Warning"}]}}}"#,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":{"":{"enabled":true,"severity":"Error"}}}"#,
        ] {
            assert!(
                InspectionProfileDocument::parse_json(source).is_err(),
                "should reject {source}"
            );
        }
        let mut long_name = valid();
        long_name.name = "x".repeat(101);
        assert!(long_name.validate().is_err());
        let mut control_name = valid();
        control_name.name = "Mo\nbile".into();
        assert!(control_name.validate().is_err());
        let mut too_many = valid();
        for index in 0..=MAX_INSPECTION_PROFILE_RULES {
            too_many.rules.insert(
                format!("rule-{index}"),
                InspectionProfileRule {
                    enabled: true,
                    severity: crate::DiagnosticSeverity::Warning,
                    scopes: Vec::new(),
                },
            );
        }
        assert!(too_many.validate().is_err());
    }

    #[test]
    fn existing_saved_profiles_keep_their_policy_at_defaults() {
        let json = r#"{
            "active": {"Named": "Mobile"},
            "project": {"arkts-no-var": [false, "Warning"]},
            "default_rules": {},
            "named": {"Mobile": {"arkts-no-var": [true, "Error"]}}
        }"#;
        let mut profiles: InspectionProfiles = serde_json::from_str(json).unwrap();
        assert_eq!(profiles.active, InspectionProfile::Named("Mobile".into()));
        let saved = &profiles.named["Mobile"]["arkts-no-var"];
        assert!(saved.enabled);
        assert_eq!(saved.severity, crate::DiagnosticSeverity::Error);
        assert!(saved.scopes.is_empty());
        assert!(!profiles.disable_new_rules(&InspectionProfile::Project));
        assert!(!profiles.disable_new_rules(&InspectionProfile::Default));
        assert!(!profiles.disable_new_rules(&InspectionProfile::Named("Mobile".into())));
        profiles.set_disable_new_rules(&InspectionProfile::Named("Mobile".into()), true);
        let encoded = serde_json::to_string(&profiles).unwrap();
        let restored: InspectionProfiles = serde_json::from_str(&encoded).unwrap();
        assert!(restored.disable_new_rules(&InspectionProfile::Named("Mobile".into())));
        assert!(!restored.disable_new_rules(&InspectionProfile::Project));
        profiles.set_disable_new_rules(&InspectionProfile::Named("Mobile".into()), false);
        assert!(profiles.named_disable_new.is_empty());
        assert!(profiles.named.contains_key("Mobile"));
    }

    #[test]
    fn ide_scope_profiles_round_trip_independently_of_project_profiles() {
        let json = r#"{
            "active": {"Ide": "Shared"},
            "project": {},
            "default_rules": {},
            "named": {"Local": {"arkts-no-var": [false, "Warning"]}}
        }"#;
        let profiles: InspectionProfiles = serde_json::from_str(json).unwrap();
        assert_eq!(profiles.active, InspectionProfile::Ide("Shared".into()));
        assert!(profiles.overrides(&profiles.active).is_none());
        assert!(!profiles.disable_new_rules(&profiles.active));

        let mut ide = IdeInspectionProfiles::default();
        ide.named.insert(
            "Shared".into(),
            [(
                "arkts-no-var".into(),
                InspectionRuleOverride {
                    enabled: true,
                    severity: crate::DiagnosticSeverity::Error,
                    scopes: Vec::new(),
                },
            )]
            .into(),
        );
        ide.set_disable_new_rules("Shared", true);
        let restored: IdeInspectionProfiles =
            serde_json::from_str(&serde_json::to_string(&ide).unwrap()).unwrap();
        assert_eq!(restored, ide);
        assert!(restored.disable_new_rules("Shared"));
        restored
            .overrides("Shared")
            .expect("IDE profile snapshot")
            .contains_key("arkts-no-var");
        ide.set_disable_new_rules("Shared", false);
        assert!(ide.named_disable_new.is_empty());
        assert!(!ide.is_empty());
    }
}

/// Editor-only rendering style for one inspection rule. Missing entries (and
/// `Default`) follow the rule's diagnostic severity; visual overrides never
/// change diagnostics, problem counts, exports or build results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EditorHighlightStyle {
    #[default]
    Default,
    Error,
    Warning,
    Information,
    Hint,
    None,
}

impl EditorHighlightStyle {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Error,
        Self::Warning,
        Self::Information,
        Self::Hint,
        Self::None,
    ];

    /// The severity whose editor rendering to use, or `None` for no highlight.
    pub fn effective_severity(
        self,
        severity: crate::DiagnosticSeverity,
    ) -> Option<crate::DiagnosticSeverity> {
        use crate::DiagnosticSeverity::*;
        match self {
            Self::Default => Some(severity),
            Self::Error => Some(Error),
            Self::Warning => Some(Warning),
            Self::Information => Some(Information),
            Self::Hint => Some(Hint),
            Self::None => None,
        }
    }
}

#[cfg(test)]
mod editor_highlight_tests {
    use super::*;
    use crate::DiagnosticSeverity as Severity;

    #[test]
    fn editor_highlight_styles_override_rendering_without_changing_severity() {
        assert_eq!(
            EditorHighlightStyle::default().effective_severity(Severity::Warning),
            Some(Severity::Warning)
        );
        assert_eq!(
            EditorHighlightStyle::Hint.effective_severity(Severity::Warning),
            Some(Severity::Hint)
        );
        assert_eq!(
            EditorHighlightStyle::Error.effective_severity(Severity::Warning),
            Some(Severity::Error)
        );
        assert_eq!(
            EditorHighlightStyle::None.effective_severity(Severity::Error),
            None
        );
        assert_eq!(EditorHighlightStyle::ALL.len(), 6);
        let prefs = crate::IdePreferences {
            inspection_highlighting: [(String::from("arkts-no-var"), EditorHighlightStyle::Hint)]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(json.matches("arkts-no-var").count(), 1);
        assert_eq!(json.matches("Hint").count(), 1);
        assert_eq!(
            prefs,
            serde_json::from_str::<crate::IdePreferences>(&json).unwrap()
        );
        assert!(
            serde_json::from_str::<crate::IdePreferences>("{}")
                .unwrap()
                .inspection_highlighting
                .is_empty()
        );
    }
}
