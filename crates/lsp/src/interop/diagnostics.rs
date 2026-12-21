use super::*;

fn primitive(ty: &str) -> Option<&str> {
    match ty.trim() {
        name @ ("number" | "string" | "boolean" | "bigint" | "void" | "ArrayBuffer" | "Buffer") => {
            Some(name)
        }
        _ => None,
    }
}

impl LspManager {
    pub(crate) fn interop_diagnostics(
        &self,
        path: &Path,
        text: &str,
        fix_range: Option<TextRange>,
    ) -> (Vec<Diagnostic>, Vec<CodeAction>) {
        if !relevant(path, text) || (!native(path) && !declaration(path)) {
            return (vec![], vec![]);
        }
        let Some(root) = self
            .workspace_root_snapshot()
            .filter(|p| path.starts_with(p))
        else {
            return Default::default();
        };
        let Some(graph) = Graph::load(self, &root, path, text) else {
            return Default::default();
        };
        let Some(target_module) = graph.modules.get(path) else {
            return Default::default();
        };
        let is_dts = declaration(path);
        let mut dts_files = Vec::new();
        let mut native_map = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        for (module, file, sig) in &graph.signals {
            if module == target_module && native_map.insert(sig.name.clone(), (file, sig)).is_some()
            {
                ambiguous.insert(sig.name.clone());
            }
        }
        if native_map.is_empty() {
            return Default::default();
        }
        for (file, module) in &graph.modules {
            if module == target_module && declaration(file) && (!is_dts || file == path) {
                let source = &graph.docs[file];
                dts_files.push((
                    file.clone(),
                    source.clone(),
                    symbols::declaration_signatures(source),
                ));
            }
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
                if ambiguous.contains(&decl.name) {
                    continue;
                }
                let Some(&(native_path, native)) = native_map.get(&decl.name) else {
                    if is_dts && dts_path == path {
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
                let Some((original_params, original_return)) =
                    symbols::declaration_types(dts_text, decl)
                else {
                    continue;
                };
                let cpp = LanguageId::builtin(native_path) == Some(LanguageId::Cpp);
                let mut sync_params = native.ts_params.clone();
                if cpp && let Some(params) = &native.ts_params {
                    let mut replacement = Vec::new();
                    for (i, native_arg) in params.split(", ").filter(|v| !v.is_empty()).enumerate()
                    {
                        let Some((_, ty)) = native_arg.split_once(": ") else {
                            continue;
                        };
                        let Some(original) = original_params.get(i) else {
                            replacement.push(native_arg.to_string());
                            continue;
                        };
                        if let (Some(expected), Some(actual)) = (primitive(original), primitive(ty))
                            && expected != actual
                        {
                            reasons.push(format!("parameter '{}' type mismatch (.d.ts expects {expected}, native reads {actual})",decl.params[i].name));
                        }
                        let optional = if native.params[i].optional { "?" } else { "" };
                        let ty = if ty == "Object" {
                            original.as_str()
                        } else {
                            ty
                        };
                        replacement.push(format!("{}{optional}: {ty}", decl.params[i].name));
                    }
                    sync_params = Some(replacement.join(", "));
                }
                if cpp
                    && let Some(expected) = primitive(&original_return)
                    && let Some(actual) = native.ts_return.as_deref().and_then(primitive)
                    && actual != expected
                {
                    reasons.push(format!(
                        "return type mismatch (.d.ts expects {expected}, native returns {actual})"
                    ));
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
                let target_range = if is_dts && dts_path == path {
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
                    && let Some(ref ts_params) = sync_params
                {
                    let original_decl = &dts_text[decl.decl_span.clone()];
                    let sep = if original_decl.contains("=>") {
                        " => "
                    } else {
                        ": "
                    };
                    let ret = native
                        .ts_return
                        .as_deref()
                        .filter(|s| {
                            !cpp || !matches!(*s, "Object" | "Promise<Object>")
                                || decl.returns_promise != native.returns_promise.unwrap_or(false)
                        })
                        .unwrap_or(&original_return);
                    let new_text = if decl.name.ends_with(".constructor") {
                        format!("({ts_params})")
                    } else {
                        format!("({ts_params}){sep}{ret}")
                    };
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
