//! Resolve an explicit lib*.so import through its declaration and registration.
//! Prefer unsaved buffers. Do not cross libraries on a coincidental method name.
use crate::{LspManager, json5_validator::locate::range_of};
use open_deveco_core::{
    CodeAction, Diagnostic, DiagnosticSeverity, FileEdit, LanguageId, LocationLink, TextEdit,
    TextPosition, TextRange, WorkspaceEdit,
};
use open_deveco_interop as symbols;
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    ops::Range,
    path::Path,
    sync::LazyLock,
};

static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)\bimport\s+([^;'"]+?)\s+from\s*['"]lib([\w.-]+)\.so['"]"#).unwrap()
});
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Za-z_$][\w$]*)(?:\s*\??\.\s*([\w$]+))?\s*(?:<[^<>\n;]+>)?\s*\(").unwrap()
});
static MODULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\.nm_modname\s*=\s*"([\w.-]+)""#).unwrap());
static CMAKE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\badd_library\s*\(\s*"?([\w.-]+)"?\s+SHARED\b"#).unwrap());

#[derive(Clone, Debug, PartialEq, Eq)]
struct Symbol {
    module: String,
    public: String,
}

fn calls(text: &str) -> Vec<(Symbol, Range<usize>)> {
    if !text.contains(".so") {
        return vec![];
    }
    let tokens = symbols::mask(text, true);
    let mut namespaces = HashMap::new();
    let mut direct = HashMap::new();
    let imports = symbols::mask(text, false);
    for import in IMPORT.captures_iter(&imports) {
        if tokens.as_bytes()[import.get(0).unwrap().start()] == b' ' {
            continue;
        }
        let module = import.get(2).unwrap().as_str();
        let spec = import.get(1).unwrap().as_str();
        let (head, named) = spec.split_once('{').unwrap_or((spec, ""));
        for name in head.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            namespaces.insert(name.strip_prefix("* as ").unwrap_or(name), module);
        }
        for item in named.trim_end_matches('}').split(',') {
            let words = item.split_whitespace().collect::<Vec<_>>();
            if let (Some(public), Some(local)) = (words.first(), words.last()) {
                direct.insert(*local, (module, *public));
            }
        }
    }
    let mut out = vec![];
    for call in CALL.captures_iter(&tokens) {
        let obj = call.get(1).unwrap();
        if tokens[..obj.start()].trim_end().ends_with('.') {
            continue;
        }
        let (module, public, span) = if let Some(member) = call.get(2) {
            let Some(module) = namespaces.get(obj.as_str()) else {
                continue;
            };
            (*module, member.as_str(), member.range())
        } else {
            let Some((module, public)) = direct.get(obj.as_str()) else {
                continue;
            };
            (*module, *public, obj.range())
        };
        out.push((
            Symbol {
                module: module.to_string(),
                public: public.to_string(),
            },
            span,
        ));
    }
    out
}

fn types_module(file: &Path) -> Option<String> {
    if !file.ends_with("index.d.ts") {
        return None;
    }
    let folder = file.parent()?;
    if !folder.parent()?.ends_with("types") {
        return None;
    }
    Some(
        folder
            .file_name()?
            .to_str()?
            .trim_end_matches(".so")
            .strip_prefix("lib")?
            .to_owned(),
    )
}
fn source_module(root: &Path, file: &Path, text: &str, lang: LanguageId) -> Option<String> {
    if lang == LanguageId::Cpp
        && let Some(c) = MODULE.captures(&symbols::mask(text, false))
    {
        return Some(c[1].to_string());
    }
    for parent in file.ancestors().skip(1).take_while(|p| p.starts_with(root)) {
        if lang == LanguageId::Cpp {
            if let Ok(s) = fs::read_to_string(parent.join("CMakeLists.txt"))
                && let Some(c) = CMAKE.captures(&s)
            {
                return Some(c[1].to_string());
            }
            if parent.ends_with("cpp")
                && let Some(module) = parent.ancestors().nth(3).and_then(Path::file_name)
            {
                return module.to_str().map(str::to_owned);
            }
        } else {
            let file = parent.join(if lang == LanguageId::Rust {
                "Cargo.toml"
            } else {
                "cjpm.toml"
            });
            if let Ok(s) = fs::read_to_string(file)
                && let Ok(manifest) = toml::from_str::<toml::Table>(&s)
            {
                for section in ["lib", "package"] {
                    if let Some(name) = manifest
                        .get(section)
                        .and_then(|s| s.get("name"))
                        .and_then(|s| s.as_str())
                    {
                        return Some(if lang == LanguageId::Rust {
                            name.replace('-', "_")
                        } else {
                            name.into()
                        });
                    }
                }
            }
        }
    }
    None
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Call,
    Declaration,
    Registration,
    Body,
}
struct Site {
    key: Symbol,
    span: Range<usize>,
    kind: Kind,
}
fn sites(root: &Path, path: &Path, text: &str) -> Vec<Site> {
    if let Some(module) = types_module(path) {
        return symbols::declarations(text)
            .into_iter()
            .map(|e| Site {
                key: Symbol {
                    module: module.clone(),
                    public: e.name,
                },
                span: e.span,
                kind: Kind::Declaration,
            })
            .collect();
    }
    let Some(lang) = LanguageId::builtin(path) else {
        return vec![];
    };
    let exports = match lang {
        LanguageId::ArkTs | LanguageId::TypeScript => {
            return calls(text)
                .into_iter()
                .map(|(key, span)| Site {
                    key,
                    span,
                    kind: Kind::Call,
                })
                .collect();
        }
        LanguageId::Cpp if text.contains("napi_") || text.contains("DECLARE_NAPI") => {
            symbols::cpp(text)
        }
        LanguageId::Cangjie if text.contains("@Interop") => symbols::cangjie(text),
        LanguageId::Rust if text.contains("napi") || text.contains("ohos_ability") => {
            symbols::rust(text)
        }
        _ => return vec![],
    };
    if exports.is_empty() {
        return vec![];
    }
    let Some(module) = source_module(root, path, text, lang) else {
        return vec![];
    };
    let mut result = vec![];
    for e in exports {
        let key = Symbol {
            module: module.clone(),
            public: e.name,
        };
        if e.definition.as_ref() != Some(&e.span) {
            result.push(Site {
                key: key.clone(),
                span: e.span,
                kind: Kind::Registration,
            });
        }
        if let Some(span) = e.definition {
            result.push(Site {
                key,
                span,
                kind: Kind::Body,
            })
        }
    }
    result
}

impl LspManager {
    pub(super) fn native_links(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        refs: Option<bool>,
    ) -> Vec<LocationLink> {
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|r| path.starts_with(r))
        else {
            return vec![];
        };
        let active = sites(&root, path, text);
        if active.is_empty() {
            return vec![];
        }
        let Ok(ranges) = TextRange::byte_ranges(
            text,
            [TextRange {
                start: pos,
                end: pos,
            }],
        ) else {
            return vec![];
        };
        let at = ranges[0].start;
        let selected = active
            .iter()
            .filter(|s| s.span.start <= at && at <= s.span.end)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return vec![];
        }
        let mut files = open_deveco_toolchain::discover(&root, false, |name| {
            let p = Path::new(name);
            matches!(
                LanguageId::builtin(p),
                Some(LanguageId::Cpp | LanguageId::Rust | LanguageId::Cangjie)
            ) || name == "index.d.ts"
                || (refs.is_some()
                    && matches!(
                        LanguageId::builtin(p),
                        Some(LanguageId::ArkTs | LanguageId::TypeScript)
                    ))
        })
        .into_iter()
        .collect::<BTreeSet<_>>();
        files.extend(
            self.docs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .filter(|p| p.starts_with(&root))
                .cloned(),
        );
        let mut results = vec![];
        for file in files {
            let current = if file == path {
                Some(text.to_owned())
            } else {
                self.docs
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&file)
                    .map(|d| d.content.clone())
            };
            let Some(content) = current.or_else(|| fs::read_to_string(&file).ok()) else {
                continue;
            };
            for site in sites(&root, &file, &content) {
                if !selected.iter().any(|s| s.key == site.key) {
                    continue;
                }
                if refs == Some(false) && site.kind != Kind::Call {
                    continue;
                }
                if refs.is_none()
                    && (site.kind == Kind::Call || file == path && site.span.contains(&at))
                {
                    continue;
                }
                let rank = match site.kind {
                    Kind::Body => 0,
                    Kind::Declaration => 1,
                    Kind::Registration => 2,
                    Kind::Call => 3,
                };
                results.push((
                    rank,
                    LocationLink {
                        file: file.clone(),
                        range: range_of(&content, &site.span),
                    },
                ));
            }
        }
        results.sort_by_key(|(rank, _)| *rank);
        // Different exported names can share one native callback.
        let mut seen = BTreeSet::new();
        results
            .into_iter()
            .map(|(_, v)| v)
            .filter(|v| seen.insert((v.file.clone(), v.range.start.line, v.range.start.column)))
            .collect()
    }

    fn read_buffer_or_disk(
        &self,
        file: &Path,
        active_path: &Path,
        active_text: &str,
    ) -> Option<String> {
        if file == active_path {
            return Some(active_text.to_owned());
        }
        self.docs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(file)
            .map(|d| d.content.clone())
            .or_else(|| fs::read_to_string(file).ok())
    }

    /// Compare `types/lib<mod>/index.d.ts` declarations against C++ `napi_get_cb_info`,
    /// Rust `#[napi]`, and Cangjie `@Interop[ArkTS]` implementations, emitting mismatch
    /// diagnostics and Quick Fixes to sync `.d.ts`.
    pub(super) fn interop_diagnostics(
        &self,
        path: &Path,
        text: &str,
        fix_range: Option<TextRange>,
    ) -> (Vec<Diagnostic>, Vec<CodeAction>) {
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|r| path.starts_with(r))
        else {
            return (vec![], vec![]);
        };
        let is_dts = types_module(path);
        let native_lang = LanguageId::builtin(path)
            .filter(|l| matches!(l, LanguageId::Cpp | LanguageId::Rust | LanguageId::Cangjie));
        if is_dts.is_none() && native_lang.is_none() {
            return (vec![], vec![]);
        }

        let target_module = if let Some(m) = is_dts.clone() {
            m
        } else if let Some(lang) = native_lang {
            let Some(m) = source_module(&root, path, text, lang) else {
                return (vec![], vec![]);
            };
            m
        } else {
            return (vec![], vec![]);
        };

        let mut files = open_deveco_toolchain::discover(&root, false, |name| {
            let p = Path::new(name);
            matches!(
                LanguageId::builtin(p),
                Some(LanguageId::Cpp | LanguageId::Rust | LanguageId::Cangjie)
            ) || name == "index.d.ts"
        })
        .into_iter()
        .collect::<BTreeSet<_>>();
        files.extend(
            self.docs
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .filter(|p| p.starts_with(&root))
                .cloned(),
        );

        let mut dts_files: Vec<(std::path::PathBuf, String, Vec<symbols::Signature>)> = Vec::new();
        let mut native_map: HashMap<String, (std::path::PathBuf, symbols::NativeSignature)> =
            HashMap::new();
        let mut has_native_for_module = false;

        for file in files {
            if let Some(m) = types_module(&file) {
                if m == target_module
                    && let Some(content) = self.read_buffer_or_disk(&file, path, text)
                {
                    let sigs = symbols::declaration_signatures(&content);
                    dts_files.push((file, content, sigs));
                }
                continue;
            }
            let Some(lang) = LanguageId::builtin(&file) else {
                continue;
            };
            if !matches!(
                lang,
                LanguageId::Cpp | LanguageId::Rust | LanguageId::Cangjie
            ) {
                continue;
            }
            let Some(content) = self.read_buffer_or_disk(&file, path, text) else {
                continue;
            };
            let matches_marker = match lang {
                LanguageId::Cpp => content.contains("napi_") || content.contains("DECLARE_NAPI"),
                LanguageId::Rust => content.contains("napi") || content.contains("ohos_ability"),
                LanguageId::Cangjie => content.contains("@Interop"),
                _ => false,
            };
            if !matches_marker {
                continue;
            }
            if source_module(&root, &file, &content, lang).as_deref()
                != Some(target_module.as_str())
            {
                continue;
            }
            let sigs = match lang {
                LanguageId::Cpp => symbols::cpp_signatures(&content),
                LanguageId::Rust => symbols::rust_signatures(&content),
                LanguageId::Cangjie => symbols::cangjie_signatures(&content),
                _ => vec![],
            };
            if !sigs.is_empty() {
                has_native_for_module = true;
            }
            for sig in sigs {
                native_map
                    .entry(sig.name.clone())
                    .or_insert((file.clone(), sig));
            }
        }

        if dts_files.is_empty() || !has_native_for_module {
            return (vec![], vec![]);
        }

        let mut diagnostics = Vec::new();
        let mut actions = Vec::new();
        let overlaps = |span: TextRange| {
            fix_range.is_none_or(|req| {
                span.start.line <= req.end.line && span.end.line >= req.start.line
            })
        };

        for (dts_path, dts_text, decls) in &dts_files {
            for decl in decls {
                let decl_range = range_of(dts_text, &decl.span);
                let Some((native_path, native)) = native_map.get(&decl.name) else {
                    if is_dts.is_some() && dts_path == path {
                        diagnostics.push(Diagnostic {
                            file: dts_path.clone(),
                            line: decl_range.start.line + 1,
                            column: decl_range.start.column + 1,
                            severity: DiagnosticSeverity::Warning,
                            code: Some("@interop/unregistered-export".into()),
                            message: format!(
                                "Export '{}' in lib{target_module}.so has no matching native registration.",
                                decl.name
                            ),
                            range: Some(decl_range),
                        });
                    }
                    continue;
                };

                let mut reasons = Vec::new();
                if let Some(native_argc) = native.argc {
                    let count_ok = match decl.max_args {
                        Some(max) => (decl.min_args..=max).contains(&native_argc),
                        None => native_argc >= decl.min_args,
                    };
                    let min_ok = native
                        .min_args
                        .is_none_or(|n_min| decl.min_args >= n_min || decl.min_args == native_argc);
                    if !count_ok {
                        let expected = match decl.max_args {
                            Some(max) if max == decl.min_args => format!("{max}"),
                            Some(max) => format!("{}..={max}", decl.min_args),
                            None => format!("{}+", decl.min_args),
                        };
                        reasons.push(format!(
                            "parameter count mismatch (.d.ts expects {expected}, native reads {native_argc})"
                        ));
                    } else if !min_ok
                        && let Some(n_min) = native.min_args
                        && n_min != decl.min_args
                    {
                        reasons.push(format!(
                            "required parameter count mismatch (.d.ts requires {}, native requires {n_min})",
                            decl.min_args
                        ));
                    }
                }
                if !native.params.is_empty() && native.params.len() == decl.params.len() {
                    for (dp, np) in decl.params.iter().zip(native.params.iter()) {
                        // Only flag nullability when native type information explicitly tracks it (Rust/Cangjie).
                        if native.return_nullable.is_some() && dp.nullable != np.nullable {
                            reasons.push(format!(
                                "parameter '{}' nullability mismatch (.d.ts nullable={}, native nullable={})",
                                dp.name, dp.nullable, np.nullable
                            ));
                        }
                    }
                }
                if let Some(native_promise) = native.returns_promise
                    && decl.returns_promise != native_promise
                {
                    reasons.push(format!(
                        "Promise return mismatch (.d.ts returns_promise={}, native returns_promise={native_promise})",
                        decl.returns_promise
                    ));
                }
                if let Some(native_ret_null) = native.return_nullable
                    && decl.return_nullable != native_ret_null
                {
                    reasons.push(format!(
                        "return nullability mismatch (.d.ts nullable={}, native nullable={native_ret_null})",
                        decl.return_nullable
                    ));
                }

                if reasons.is_empty() {
                    continue;
                }
                let message = format!(
                    "Cross-language signature mismatch for '{}': {}.",
                    decl.name,
                    reasons.join("; ")
                );
                let target_range = if is_dts.is_some() && dts_path == path {
                    Some(decl_range)
                } else if native_path == path {
                    Some(range_of(text, &native.span))
                } else {
                    None
                };
                let Some(diag_range) = target_range else {
                    continue;
                };
                diagnostics.push(Diagnostic {
                    file: path.to_path_buf(),
                    line: diag_range.start.line + 1,
                    column: diag_range.start.column + 1,
                    severity: DiagnosticSeverity::Warning,
                    code: Some("@interop/signature-mismatch".into()),
                    message,
                    range: Some(diag_range),
                });

                if overlaps(diag_range)
                    && let Some(ref ts_params) = native.ts_params
                {
                    let original_decl = &dts_text[decl.decl_span.clone()];
                    let sep = if original_decl.contains("=>") {
                        " => "
                    } else {
                        ": "
                    };
                    let ret = native.ts_return.as_deref().unwrap_or_else(|| {
                        if let Some((_, existing)) = original_decl.split_once(sep.trim()) {
                            existing.trim()
                        } else {
                            "Object"
                        }
                    });
                    let new_text = format!("({ts_params}){sep}{ret}");
                    let edit_range = range_of(dts_text, &decl.decl_span);
                    actions.push(CodeAction {
                        title: format!("Sync '{}' signature in index.d.ts", decl.name),
                        kind: Some("quickfix".into()),
                        edit: Some(WorkspaceEdit {
                            snapshot: None,
                            file_edits: vec![FileEdit {
                                file: dts_path.clone(),
                                edits: vec![TextEdit {
                                    range: edit_range,
                                    new_text,
                                }],
                            }],
                        }),
                        is_preferred: true,
                    });
                }
            }
        }
        (diagnostics, actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::LspService;

    #[test]
    fn reports_signature_mismatches_unregistered_exports_and_offers_dts_sync_fix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cpp_dir = root.join("entry/src/main/cpp");
        let dts_dir = cpp_dir.join("types/libentry");
        fs::create_dir_all(&dts_dir).unwrap();

        let dts_path = dts_dir.join("index.d.ts");
        let cpp_path = cpp_dir.join("napi_init.cpp");
        let dts = r#"export const add: (a: number, b: number, c: number) => number;
export function missingExport(x: string): void;
"#;
        let cpp = r#"
static napi_value Add(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    return nullptr;
}
static napi_value Init(napi_env env, napi_value exports) {
    napi_property_descriptor desc[] = {
        { "add", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr }
    };
    return exports;
}
static napi_module demoModule = { .nm_modname = "entry", .nm_register_func = Init };
"#;
        fs::write(&dts_path, dts).unwrap();
        fs::write(&cpp_path, cpp).unwrap();

        let lsp = LspManager::in_process();
        lsp.configure_workspace(root, &Default::default());
        let diags = lsp.lint_document(&dts_path, dts).unwrap();
        assert!(
            diags
                .iter()
                .any(|d| d.code.as_deref() == Some("@interop/signature-mismatch")
                    && d.message.contains("add")
                    && d.message.contains("native reads 2")),
            "{diags:?}"
        );
        assert!(
            diags.iter().any(
                |d| d.code.as_deref() == Some("@interop/unregistered-export")
                    && d.message.contains("missingExport")
            ),
            "{diags:?}"
        );
        let actions = lsp
            .code_actions(
                &dts_path,
                dts,
                TextRange {
                    start: TextPosition { line: 0, column: 0 },
                    end: TextPosition {
                        line: 0,
                        column: 10,
                    },
                },
            )
            .unwrap();
        assert!(
            actions
                .iter()
                .any(|a| a.title.contains("Sync 'add' signature")),
            "{actions:?}"
        );
    }
}
