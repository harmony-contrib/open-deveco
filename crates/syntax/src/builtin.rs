//! Compiled parsers and their upstream queries. Plugin queries override each
//! part independently so a language can inherit only the pieces it needs.
use open_deveco_core::plugin::GrammarQueries;
use std::path::Path;
use tree_sitter::Language;

pub const LANGUAGES: &[&str] = &[
    "arkts",
    "typescript",
    "idl",
    "taihe",
    "tsx",
    "javascript",
    "jsx",
    "c",
    "cpp",
    "rust",
    "cangjie",
    "cmake",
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
    "markdown",
    "toml",
];

pub fn for_path(path: &Path) -> Option<&'static str> {
    if path.ends_with("CMakeLists.txt") {
        return Some("cmake");
    }
    if path.file_name().and_then(|n| n.to_str()) == Some("Cargo.lock") {
        return Some("toml");
    }
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "ets" => "arkts",
            "idl" => "idl",
            "taihe" => "taihe",
            "ts" | "mts" | "cts" => "typescript",
            "tsx" => "tsx",
            "js" | "mjs" | "cjs" => "javascript",
            "jsx" => "jsx",
            "c" => "c",
            "h" | "hpp" | "hh" | "hxx" | "cc" | "cpp" | "cxx" | "inl" => "cpp",
            "rs" => "rust",
            "cj" => "cangjie",
            "cmake" => "cmake",
            "json" => "json",
            "json5" | "jsonc" => "json5",
            "py" | "pyi" | "pyw" => "python",
            "go" => "go",
            "java" => "java",
            "html" | "htm" => "html",
            "hml" => "hml",
            "css" => "css",
            "sh" | "bash" => "bash",
            "yml" | "yaml" => "yaml",
            "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx" => "markdown",
            "toml" => "toml",
            _ => return None,
        },
    )
}

pub fn grammar(id: &str) -> Result<(Language, GrammarQueries), String> {
    use tree_sitter_javascript as js;
    use tree_sitter_typescript as ts;
    let (language, highlights) = match id {
        // oxk-zed 177d6cc, distributed with its MIT license in queries/arkts.
        "arkts" => (
            tree_sitter_arkts::LANGUAGE,
            include_str!("../queries/arkts/highlights.scm"),
        ),
        "javascript" | "jsx" => (js::LANGUAGE, js::HIGHLIGHT_QUERY),
        "typescript" => (ts::LANGUAGE_TYPESCRIPT, js::HIGHLIGHT_QUERY),
        // Reuse the declaration grammar for lexical coloring. The SDK owns validation.
        "idl" | "taihe" => (
            ts::LANGUAGE_TYPESCRIPT,
            r#"
            (comment) @comment
            (string) @string
            (number) @number
            ["interface" "function" "enum" "import" "from" "type"] @keyword
            ((identifier) @keyword (#match? @keyword "^(in|out|inout|oneway|sequenceable|struct|union|package|namespace|extends)$"))
            ((identifier) @type.builtin (#match? @type.builtin "^(int|long|short|float|double|void|boolean|bool|String|string|[iuf][0-9]+)$"))
            (type_identifier) @type
            (predefined_type) @type.builtin
            (function_signature name: (identifier) @function)
            (method_signature name: (property_identifier) @function)
        "#,
        ),
        "tsx" => (ts::LANGUAGE_TSX, js::HIGHLIGHT_QUERY),
        "c" => (tree_sitter_c::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY),
        "cpp" => (tree_sitter_cpp::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY),
        "rust" => (
            tree_sitter_rust::LANGUAGE,
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
        "json" => (
            tree_sitter_json::LANGUAGE,
            tree_sitter_json::HIGHLIGHTS_QUERY,
        ),
        // JavaScript's object literals cover JSON5 comments, bare keys,
        // trailing commas, hex numbers and single-quoted strings.
        "json5" => (
            js::LANGUAGE,
            r#"
            (comment) @comment
            (string) @string
            (number) @number
            [(true) (false) (null)] @constant.builtin
            (pair key: (_) @property)
            (labeled_statement label: (_) @property)
            ["{" "}" "[" "]"] @punctuation.bracket
            [":" ","] @punctuation.delimiter
        "#,
        ),
        "python" => (
            tree_sitter_python::LANGUAGE,
            tree_sitter_python::HIGHLIGHTS_QUERY,
        ),
        "go" => (tree_sitter_go::LANGUAGE, tree_sitter_go::HIGHLIGHTS_QUERY),
        "java" => (
            tree_sitter_java::LANGUAGE,
            tree_sitter_java::HIGHLIGHTS_QUERY,
        ),
        "html" | "hml" => (
            tree_sitter_html::LANGUAGE,
            tree_sitter_html::HIGHLIGHTS_QUERY,
        ),
        "css" => (tree_sitter_css::LANGUAGE, tree_sitter_css::HIGHLIGHTS_QUERY),
        "bash" => (
            tree_sitter_bash::LANGUAGE,
            tree_sitter_bash::HIGHLIGHT_QUERY,
        ),
        "yaml" => (
            tree_sitter_yaml::LANGUAGE,
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
        ),
        "markdown" => (
            tree_sitter_md::LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
        ),
        "markdown_inline" => (
            tree_sitter_md::INLINE_LANGUAGE,
            tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
        ),
        "toml" => (
            tree_sitter_toml_ng::LANGUAGE,
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
        ),
        _ => return Err(format!("Unknown Tree-sitter grammar: {id}")),
    };
    let mut queries = GrammarQueries {
        highlights: highlights.into(),
        ..Default::default()
    };
    for extra in [
        matches!(id, "typescript" | "tsx").then_some(ts::HIGHLIGHTS_QUERY),
        matches!(id, "jsx" | "tsx" | "javascript").then_some(js::JSX_HIGHLIGHT_QUERY),
        (id == "cpp").then_some(tree_sitter_cpp::HIGHLIGHT_QUERY),
    ]
    .into_iter()
    .flatten()
    {
        queries.highlights.push('\n');
        queries.highlights.push_str(extra);
    }
    if id == "hml" {
        queries.highlights.push_str(
            r#"
            ((text) @variable (#match? @variable "[{][{]"))
            ((attribute_value) @variable (#match? @variable "[{][{]"))
            (attribute (attribute_name) @event (quoted_attribute_value (attribute_value) @function)
             (#match? @event "^on[a-zA-Z]+$"))
        "#,
        );
    }
    if matches!(id, "html" | "hml") {
        queries.injections = tree_sitter_html::INJECTIONS_QUERY.into();
    }
    if id == "markdown" {
        queries.injections = tree_sitter_md::INJECTION_QUERY_BLOCK.into();
        queries.folds = r#"
            [(fenced_code_block) (indented_code_block) (block_quote) (list) (pipe_table) (html_block)] @fold
        "#
        .into();
        queries.outline = r#"
            ((atx_heading (inline) @name) @item (#set! kind "heading"))
            ((setext_heading (paragraph) @name) @item (#set! kind "heading"))
        "#
        .into();
        queries.brackets = r#"
            (_ "(" @open ")" @close)
            (_ "[" @open "]" @close)
            (_ "{" @open "}" @close)
        "#
        .into();
    }
    if id == "markdown_inline" {
        queries.injections = tree_sitter_md::INJECTION_QUERY_INLINE.into();
    }
    if id == "toml" {
        queries.folds = "[(table) (table_array_element) (array) (inline_table)] @fold".into();
        queries.outline = r#"
            ((table (bare_key) @name) @item (#set! kind "table"))
            ((table (quoted_key) @name) @item (#set! kind "table"))
            ((table (dotted_key) @name) @item (#set! kind "table"))
            ((table_array_element (bare_key) @name) @item (#set! kind "table"))
            ((table_array_element (quoted_key) @name) @item (#set! kind "table"))
            ((table_array_element (dotted_key) @name) @item (#set! kind "table"))
        "#
        .into();
    }
    if matches!(id, "arkts" | "typescript" | "tsx" | "javascript" | "jsx") {
        queries.brackets = r#"
           (_ "{" @open "}" @close)
           (_ "(" @open ")" @close)
           (_ "[" @open "]" @close)
        "#
        .into();
        queries.indents = "[(statement_block) (class_body) (object) (array)] @indent".into();
        queries.textobjects = r#"
           (function_declaration body: (statement_block) @function.inside) @function.around
           (method_definition body: (statement_block) @function.inside) @function.around
           (class_declaration body: (class_body) @class.inside) @class.around
        "#
        .into();
        queries.folds = "[(statement_block) (class_body) (object) (array) (comment)] @fold".into();
        queries.outline = r#"
           ((class_declaration name: (_) @name) @item (#set! kind "class"))
           ((function_declaration name: (_) @name) @item (#set! kind "function"))
           ((method_definition name: (_) @name) @item (#set! kind "method"))
        "#
        .into();
        if matches!(id, "arkts" | "typescript" | "tsx") {
            queries.outline.push_str(
                r#"
                ((interface_declaration name: (_) @name) @item (#set! kind "interface"))
                ((enum_declaration name: (_) @name) @item (#set! kind "enum"))
                ((function_signature name: (_) @name) @item (#set! kind "function"))
                ((method_signature name: (_) @name) @item (#set! kind "method"))
                ((abstract_class_declaration name: (_) @name) @item (#set! kind "class"))
                ((type_alias_declaration name: (_) @name) @item (#set! kind "type"))
            "#,
            );
        }
        if id == "arkts" {
            queries
                .textobjects
                .push_str("(struct_declaration) @struct.around");
            queries.outline.push_str(
                r#"
                ((struct_declaration name: (_) @name) @item (#set! kind "struct"))
                ((annotation_declaration name: (_) @name) @item (#set! kind "annotation"))
            "#,
            );
        }
    }
    Ok((language.into(), queries))
}
