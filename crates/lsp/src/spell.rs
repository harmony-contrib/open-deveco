//! Local spell checking restricted to comments, string literals and Markdown
//! prose. Splits camelCase, snake_case and acronym tokens and supports custom
//! project/user dictionaries with zero network access.
use open_deveco_core::{
    Diagnostic, DiagnosticSeverity, EditorConfigOptions, EndOfLine, IndentStyle, TextPosition,
    TextRange,
};
use std::{collections::HashSet, path::Path, sync::OnceLock};

const COMMON_WORDS: &str = r#"
a about above access action active add added adding address after again against all allow allowed
allows almost along already also always amount and another any app append apply are area args
array as ask async at attach auto available await back background bar base based basic because
before begin being below between binary binding block bool boolean border bottom branch break
browse buffer build builder built button byte bytes cache call called caller calling can cancel
cannot capture card case catch category change changed changes channel char charset check checked
checker child children choose class clean clear click close closed code collapse color column
command comment commit common compare compile compiler complete component config configure
configured confirm conflict connect connected console constant container content context
control copy copyright core count could create created current cursor custom dark data database
date debug debugger default define defined delete deleted delta depth describe description
design desktop detail details detect device devices dialog diff dir directory disable
disabled display doc docs document domain done double down download drag drop duration each
edit editor element emit empty enable enabled encoding end engine ensure enter entry enum
env error errors event events even exact example exclude exist existing exists exit expand
expanded export extend extension external fail failed fails failure false fast fetch field
file filename files filter find finish first fix fixed flag flow focus focused fold folder
font for force form format formatter forward found frame framework from full function fuzzy
general generate generated get git global go good graph grid group grow guard handle handler
has have head header heading height help helper here hex hide highlight hilog history hit home
horizontal host hover how html http https icon id ide ideal ignore image impl import imports
include index info init initial initialize inline input insert inside inspect inspector install
installed instance instead int interface internal into invalid invoke item items java join json
just key keyboard keys keymap keyword kind label lang language last launch layout lazy left
length less level lib library license light limit line lines link linked links lint linter
list listen listener live load loaded loading local locale lock log logger logging logs
long look loop lower main maintain make many map mark marker match matched matches matchers
matrix max maybe menu merge message metadata method methods min minimal mode model module
modules monitor more most move much multi multiple must name named names namespace native
navigation need nested network new next node nodes none normal not note notes notify null number
object offline offset okay old once one online only onto open opened option options optional
order org original other our ours out outline output over override overview own owner package
page pages panel panels parameter params parent parse parsed parser part pass patch path paths
pattern patterns pause pending percent performance persist phase picker pin pinned pixel pixels
placeholder plain plan platform play please plugin plugins point pointer policy poll pool pop
popup port position possible post power prefix prepare preview previewer primary print
private problem problems process product profile profiler project projects prompt prop
property properties protected protocol provide provider public pull push query queue quick
quit range raw read reader ready real recent record recording recover redirect reduce ref
refresh regex region register registered related relative release reload remove rename
render rendered renderer replace report request require required reset resize resolve
resource resources response restart restore result results return reuse reverse review
right root round route row rows rule rules run runner runtime safe same save saved scale scan
scanner scene schema scope screen scroll search section select selected selection self send
separator sequence server service services session set setting settings shall share shared
shell shift short should show shown side sidecar sidebar sign signing signal signature simple
single site size skip slice slow small snapshot socket solid some sort source space spaces span
spell spelling split square stack stage start started state static status step steps still stop
stopped store stream string strings struct structure style sub submit subtree such summary
support supported supports surface switch symbol symbols sync syntax system tab table tabs
tag target task tasks template term terminal test tests than that the their them then there
these they this those theme thread throw time timeout timeline timer title toggle token tokens
tool toolbar toolchain tools top trace track tree trigger trim true truncate try type types ui
under undo unicode unified unit unmark unlock unmount unused up update updated updates upgrade
upload upon url usage use used user uses using utf valid validate validation value values var
variable variables vector version very vertical view viewport visible visit wait warn warning
watch watcher web well were what when where which while width will win window windows with
within without word words work workbench worker workspace would wrap write writer wrong yaml
yes yet your zip zoom
arkts arkui cangjie cjpm clang clangd cpp cmake css debeveco deveco dts ets ftrace gcc git
gpui hap har hdc hilog hiprofiler hml hvigor hypium idl json5 jsonc lldb lsp md mdast
napi ndk nsh ohos ohpm openharmony oxc png pss qemu qmp rust rustc rustfmt rs sdk sha
shiki svg syscap taihe toml ts tsx uitest uri utf8 vcs wasm wasmtime xml xmind
"#;

const KNOWN_MISSPELLINGS: &[(&str, &str)] = &[
    ("teh", "the"),
    ("recieve", "receive"),
    ("occured", "occurred"),
    ("definately", "definitely"),
    ("seperate", "separate"),
    ("untill", "until"),
    ("wich", "which"),
    ("thier", "their"),
    ("becuase", "because"),
    ("adress", "address"),
    ("calender", "calendar"),
    ("compatability", "compatibility"),
    ("concurent", "concurrent"),
    ("enviroment", "environment"),
    ("existance", "existence"),
    ("funtion", "function"),
    ("independant", "independent"),
    ("mispelled", "misspelled"),
    ("neccessary", "necessary"),
    ("parrallel", "parallel"),
    ("performace", "performance"),
    ("persistant", "persistent"),
    ("refered", "referred"),
    ("resouce", "resource"),
    ("responsiblity", "responsibility"),
    ("retreive", "retrieve"),
    ("statment", "statement"),
    ("succesful", "successful"),
    ("succesfully", "successfully"),
    ("sytem", "system"),
    ("targer", "target"),
    ("triger", "trigger"),
    ("writting", "writing"),
    ("compoment", "component"),
    ("deprected", "deprecated"),
    ("configuation", "configuration"),
    ("paramter", "parameter"),
    ("intialize", "initialize"),
];

fn builtin_words() -> &'static HashSet<&'static str> {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| COMMON_WORDS.split_whitespace().collect())
}

fn known_suggestion(word: &str) -> Option<&'static str> {
    KNOWN_MISSPELLINGS
        .iter()
        .find(|(bad, _)| *bad == word)
        .map(|(_, fix)| *fix)
}

fn in_dictionary(word: &str, extra: &HashSet<String>) -> bool {
    let lower = word.to_ascii_lowercase();
    if lower.len() <= 2 || extra.contains(&lower) {
        return true;
    }
    let dict = builtin_words();
    if dict.contains(lower.as_str()) {
        return true;
    }
    // Lightweight suffix stripping so inflections match the embedded stem list.
    for suffix in [
        "ies", "ing", "ers", "est", "ion", "ted", "ed", "er", "es", "ly", "s",
    ] {
        if let Some(stem) = lower.strip_suffix(suffix) {
            if stem.len() >= 2 && dict.contains(stem) {
                return true;
            }
            if suffix == "ies" {
                let y = format!("{stem}y");
                if dict.contains(y.as_str()) {
                    return true;
                }
            }
            if matches!(suffix, "ing" | "ed" | "er") {
                let e = format!("{stem}e");
                if dict.contains(e.as_str()) {
                    return true;
                }
            }
        }
    }
    false
}

/// Split camelCase, PascalCase, snake_case, kebab-case and acronym tokens
/// into `(word, byte_offset_within_token)` slices.
pub fn split_words(token: &str) -> Vec<(&str, usize)> {
    let bytes = token.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let start = i;
        if start >= bytes.len() {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            let prev = bytes[i - 1];
            let cur = bytes[i];
            let next = bytes.get(i + 1).copied();
            if prev.is_ascii_lowercase() && cur.is_ascii_uppercase() {
                break;
            }
            if prev.is_ascii_uppercase()
                && cur.is_ascii_uppercase()
                && next.is_some_and(|n| n.is_ascii_lowercase())
            {
                break;
            }
            i += 1;
        }
        out.push((&token[start..i], start));
    }
    out
}

fn check_segment(
    path: &Path,
    line_num: u32,
    line_col_base: u32,
    segment: &str,
    extra: &HashSet<String>,
    out: &mut Vec<Diagnostic>,
) {
    let mut pos = 0usize;
    let bytes = segment.as_bytes();
    while pos < bytes.len() {
        // Skip URLs and whitespace.
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let raw = &segment[start..pos];
        if raw.contains("://") || raw.starts_with("http:") || raw.starts_with("0x") {
            continue;
        }
        for (word, inner_offset) in split_words(raw) {
            if word.len() <= 2 {
                continue;
            }
            // Skip all-uppercase short acronyms (e.g. AST, CPU, DPI, EOF).
            if word.len() <= 4 && word.bytes().all(|b| b.is_ascii_uppercase()) {
                continue;
            }
            let lower = word.to_ascii_lowercase();
            let suggestion = known_suggestion(&lower);
            if suggestion.is_none() && in_dictionary(&lower, extra) {
                continue;
            }
            if extra.contains(&lower) {
                continue;
            }
            // Flag either known typos or clear unknown words in comments/prose.
            let should_flag = suggestion.is_some() || lower.len() >= 4;
            if !should_flag {
                continue;
            }
            // Limit noise per file.
            if out.len() >= 100 {
                return;
            }
            let char_offset = segment[..start + inner_offset].chars().count() as u32;
            let col = line_col_base + char_offset;
            let end_col = col + word.chars().count() as u32;
            let message = match suggestion {
                Some(fix) => format!("Possible misspelling: \"{word}\" (did you mean \"{fix}\"?)"),
                None => format!("Unknown word: \"{word}\""),
            };
            out.push(Diagnostic {
                file: path.to_path_buf(),
                line: line_num,
                column: col,
                range: Some(TextRange {
                    start: TextPosition {
                        line: line_num.saturating_sub(1),
                        column: col.saturating_sub(1),
                    },
                    end: TextPosition {
                        line: line_num.saturating_sub(1),
                        column: end_col.saturating_sub(1),
                    },
                }),
                severity: DiagnosticSeverity::Information,
                code: Some(format!("spell:{lower}")),
                message,
            });
        }
    }
}

fn is_markdown(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx")
    )
}

fn is_hash_comment_lang(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("py" | "sh" | "bash" | "yaml" | "yml" | "toml" | "cmake")
    )
}

/// Strip inline backtick code spans from a Markdown line while preserving column
/// positions by replacing code characters with spaces.
fn mask_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if in_code {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Spell-check comments and Markdown prose only. Code identifiers outside
/// comments are ignored so source files stay noise-free.
pub fn spell_check(path: &Path, content: &str, extra_words: &[String]) -> Vec<Diagnostic> {
    let extra: HashSet<String> = extra_words
        .iter()
        .map(|w| w.trim().to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let mut diagnostics = Vec::new();

    if is_markdown(path) {
        let mut in_fence = false;
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence {
                continue;
            }
            let masked = mask_inline_code(line);
            check_segment(path, idx as u32 + 1, 1, &masked, &extra, &mut diagnostics);
        }
        return diagnostics;
    }

    let hash_comments = is_hash_comment_lang(path);
    let mut in_block_comment = false;
    for (idx, line) in content.lines().enumerate() {
        let line_num = idx as u32 + 1;
        if hash_comments {
            if let Some(pos) = line.find('#') {
                let col = line[..pos + 1].chars().count() as u32 + 1;
                check_segment(
                    path,
                    line_num,
                    col,
                    &line[pos + 1..],
                    &extra,
                    &mut diagnostics,
                );
            }
            continue;
        }
        let mut rest = line;
        let mut base_col = 1u32;
        while !rest.is_empty() {
            if in_block_comment {
                if let Some(end) = rest.find("*/") {
                    check_segment(
                        path,
                        line_num,
                        base_col,
                        &rest[..end],
                        &extra,
                        &mut diagnostics,
                    );
                    base_col += rest[..end + 2].chars().count() as u32;
                    rest = &rest[end + 2..];
                    in_block_comment = false;
                } else {
                    check_segment(path, line_num, base_col, rest, &extra, &mut diagnostics);
                    break;
                }
            } else {
                let slash = rest.find("//");
                let block = rest.find("/*");
                match (slash, block) {
                    (Some(s), Some(b)) if s < b => {
                        let col = base_col + rest[..s + 2].chars().count() as u32;
                        check_segment(
                            path,
                            line_num,
                            col,
                            &rest[s + 2..],
                            &extra,
                            &mut diagnostics,
                        );
                        break;
                    }
                    (_, Some(b)) => {
                        let col = base_col + rest[..b + 2].chars().count() as u32;
                        base_col = col;
                        rest = &rest[b + 2..];
                        in_block_comment = true;
                    }
                    (Some(s), None) => {
                        let col = base_col + rest[..s + 2].chars().count() as u32;
                        check_segment(
                            path,
                            line_num,
                            col,
                            &rest[s + 2..],
                            &extra,
                            &mut diagnostics,
                        );
                        break;
                    }
                    (None, None) => break,
                }
            }
        }
    }
    diagnostics
}

/// Apply `.editorconfig` whitespace, indentation conversion, line ending and
/// final newline options after formatting a buffer.
pub fn apply_editorconfig(content: &str, options: &EditorConfigOptions) -> String {
    let mut text = content.replace("\r\n", "\n").replace('\r', "\n");
    let width = options
        .tab_width
        .or(options.indent_size)
        .unwrap_or(4)
        .clamp(1, 16) as usize;
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|raw| {
            let mut line = if options.trim_trailing_whitespace == Some(true) {
                raw.trim_end_matches([' ', '\t']).to_owned()
            } else {
                raw.to_owned()
            };
            if let Some(style) = options.indent_style {
                let leading_bytes = line
                    .bytes()
                    .take_while(|b| *b == b' ' || *b == b'\t')
                    .count();
                if leading_bytes > 0 {
                    let prefix = &line[..leading_bytes];
                    let cols: usize = prefix
                        .bytes()
                        .map(|b| if b == b'\t' { width } else { 1 })
                        .sum();
                    let rebuilt = match style {
                        IndentStyle::Tab => {
                            let tabs = cols / width;
                            let rem = cols % width;
                            format!("{}{}", "\t".repeat(tabs), " ".repeat(rem))
                        }
                        IndentStyle::Space => " ".repeat(cols),
                    };
                    line = format!("{rebuilt}{}", &line[leading_bytes..]);
                }
            }
            line
        })
        .collect();
    if let Some(insert) = options.insert_final_newline {
        if insert {
            if lines.last().is_some_and(|l| !l.is_empty()) {
                lines.push(String::new());
            }
        } else {
            while lines.last().is_some_and(String::is_empty) && lines.len() > 1 {
                lines.pop();
            }
        }
    }
    text = lines.join("\n");
    if let Some(eol) = options.end_of_line
        && eol != EndOfLine::Lf
    {
        text = text.replace('\n', eol.as_str());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_camel_snake_and_acronym_words() {
        let words: Vec<&str> = split_words("HTTPServer_configValue")
            .into_iter()
            .map(|(w, _)| w)
            .collect();
        assert_eq!(words, vec!["HTTP", "Server", "config", "Value"]);
    }

    #[test]
    fn checks_comments_and_markdown_prose_but_skips_code_and_custom_words() {
        let code = "let recieve = 1;\n// Check teh value\n/* customword */\n";
        let diags = spell_check(Path::new("Index.ets"), code, &["customword".into()]);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code.as_deref(), Some("spell:teh"));
        assert_eq!(diags[0].line, 2);

        let md = "This line has `recieve` inside code.\n\n```ts\n// occured\n```\n\nPlease recieve it.\n";
        let md_diags = spell_check(Path::new("README.md"), md, &[]);
        assert_eq!(md_diags.len(), 1);
        assert_eq!(md_diags[0].line, 7);
    }

    #[test]
    fn applies_editorconfig_indentation_trim_eol_and_final_newline() {
        let opts = EditorConfigOptions {
            indent_style: Some(IndentStyle::Space),
            indent_size: Some(4),
            tab_width: Some(4),
            end_of_line: Some(EndOfLine::Crlf),
            trim_trailing_whitespace: Some(true),
            insert_final_newline: Some(true),
            ..Default::default()
        };
        let out = apply_editorconfig("\tlet x = 1;  \n  let y = 2;", &opts);
        assert_eq!(out, "    let x = 1;\r\n  let y = 2;\r\n");
    }
}
