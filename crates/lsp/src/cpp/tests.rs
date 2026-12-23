use super::*;
use open_deveco_core::TextEdit;
use std::fs;

fn doc(text: &str) -> Document<'_> {
    Document {
        path: Path::new("Point.h"),
        text,
    }
}

#[test]
fn cpp_members_keep_qualified_types_and_skip_methods_statics_and_arrays() {
    let text = "namespace maths { class Point { int x=0, y; const std::string label; const char *name; static long count; char bytes[4]; int getX() const; void act() {} }; }";
    let lsp = LspManager::new();
    let record = lsp.record(doc(text), TextPosition::default()).unwrap();
    assert_eq!(record.name, "Point");
    let fields: Vec<_> = record
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.ty.as_str(), f.writable))
        .collect();
    assert_eq!(
        fields,
        vec![
            ("x", "int", true),
            ("y", "int", true),
            ("label", "const std::string", false),
            ("name", "const char *", true)
        ]
    );
    let edit = lsp
        .generate(
            doc(text),
            Some(Document {
                path: Path::new("Point.cpp"),
                text: "#include \"Point.h\"\n",
            }),
            TextPosition::default(),
            Generate::GetterSetter,
            &["x".into(), "label".into()],
        )
        .unwrap();
    assert_eq!(edit.file_edits.len(), 2);
    let decl = &edit.file_edits[0].edits[0].new_text;
    let defs = &edit.file_edits[1].edits[0].new_text;
    assert!(!decl.contains("getX"));
    assert!(!decl.contains("setLabel"));
    assert!(decl.contains("void setX(int value)"));
    assert!(defs.contains("void maths::Point::setX(int value)"));
    assert!(defs.contains("auto maths::Point::getLabel() const -> const std::string"));
}

#[test]
fn cpp_record_keeps_utf16_location_line_endings_and_inline_constructor() {
    let text = "// 🌐\r\nclass Empty {};\r\nclass Point { double x; double y; };\r\n";
    let lsp = LspManager::new();
    let at = TextPosition { line: 2, column: 6 };
    let edit = lsp
        .generate(
            doc(text),
            None,
            at,
            Generate::Constructor,
            &["y".into(), "x".into()],
        )
        .unwrap();
    let body = TextEdit::apply_all(text, &edit.file_edits[0].edits).unwrap();
    assert!(body.contains("\r\npublic:\r\n    Point(double x, double y) : x(x), y(y) {}\r\n"));
    assert!(
        lsp.generate(doc(&body), None, at, Generate::Constructor, &["x".into()])
            .is_err()
    );
    assert!(
        lsp.generate(doc(text), None, at, Generate::Getter, &["missing".into()])
            .is_err()
    );
    assert!(lsp.record(doc(text), TextPosition::default()).is_err());
}

#[test]
fn cpp_include_directions_use_compiler_search_paths_live_buffers_and_cycle_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("public headers");
    fs::create_dir(&dir).unwrap();
    let a = dir.join("api.h");
    let b = dir.join("cycle.h");
    let c = root.join("client.cpp");
    fs::write(&a, "#pragma once\n#include \"cycle.h\"\n").unwrap();
    fs::write(&b, "#include \"api.h\"\n").unwrap();
    fs::write(&c, "// disk snapshot").unwrap();
    fs::write(root.join("compile_commands.json"),json!([{"directory":root,"file":"client.cpp","command":"clang++ -I'public headers' client.cpp"}]).to_string()).unwrap();
    let files = [a.clone(), b.clone(), c.clone()];
    let lsp = LspManager::new();
    let buffers = [Document {
        path: &c,
        text: "// #include \"broken.h\"\n#include <api.h>\n",
    }];
    let tree = lsp
        .include_hierarchy(&root, &c, &files, &buffers, false)
        .unwrap();
    assert_eq!(tree.children.len(), 1);
    assert_eq!(tree.children[0].path, a);
    assert_eq!(tree.children[0].line, 1);
    assert!(tree.children[0].children[0].children[0].cycle);
    let workspace = open_deveco_core::path::canonicalize_clean(&root).unwrap();
    fs::write(
        root.join("compile_commands.json"),
        json!([{
            "directory": workspace,
            "file": workspace.join("client.cpp"),
            "arguments": ["clang++", "-I", workspace.join("public headers"), "client.cpp"]
        }])
        .to_string(),
    )
    .unwrap();
    let incoming = lsp
        .include_hierarchy(&root, &a, &files, &buffers, true)
        .unwrap();
    assert!(incoming.children.iter().any(|child| child.path == c));
    assert_eq!(
        lsp.counterpart(&root, &c, &files, &buffers).unwrap(),
        Some(a.clone())
    );
    assert!(
        lsp.include_hierarchy(&root, &c, &files, &[], false)
            .unwrap()
            .children
            .is_empty()
    );
    assert!(
        lsp.include_hierarchy(&root, &a, std::slice::from_ref(&c), &buffers, true)
            .is_err()
    );
}

#[test]
fn cpp_relative_includes_stay_in_the_project_and_ignore_partial_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("src");
    let headers = tmp.path().join("include");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&headers).unwrap();
    let point = headers.join("Point.h");
    let main = source.join("test.cpp");
    let external = tmp.path().parent().unwrap().join("external.h");
    fs::write(&point, "#pragma once").unwrap();
    fs::write(
        &main,
        "#include \"../include/Point.h\"\n#include \"../../external.h\"\n#include \"未完成",
    )
    .unwrap();
    let files = [main.clone(), point.clone(), external];
    let lsp = LspManager::new();
    let tree = lsp
        .include_hierarchy(tmp.path(), &main, &files, &[], false)
        .unwrap();
    assert_eq!(tree.children.len(), 1);
    assert_eq!(tree.children[0].path, point);
    let edits = lsp
        .generate(
            Document {
                path: &point,
                text: "class Point { int x; };",
            },
            Some(Document {
                path: &main,
                text: "",
            }),
            TextPosition::default(),
            Generate::Getter,
            &["x".to_owned()],
        )
        .unwrap();
    assert!(
        edits.file_edits[1].edits[0]
            .new_text
            .starts_with("#include \"../include/Point.h\"\n")
    );
}

#[test]
fn native_servers_keep_nested_targets_in_their_own_module() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut files = vec![];
    for name in ["entry", "other"] {
        let module = root.join(name);
        let cpp = module.join("src/main/cpp");
        std::fs::create_dir_all(cpp.join("nested")).unwrap();
        std::fs::write(module.join("build-profile.json5"), "{}").unwrap();
        std::fs::write(cpp.join("nested/CMakeLists.txt"), "").unwrap();
        assert_eq!(server_root(root, &cpp.join("nested/a.cpp")), module);
        files.push(cpp.join("build/ohos-cpp/arm64-v8a/compile_commands.json"));
        files.push(cpp.join("build/ohos-cpp/host/compile_commands.json"));
    }
    assert_eq!(compilation_dir(root, &files), None);
    assert_eq!(
        compilation_dir(&root.join("entry"), &files),
        files[0].parent()
    );
    assert_eq!(
        compilation_dir(&root.join("other"), &files),
        files[2].parent()
    );
}

fn apply(edit: &WorkspaceEdit, path: &Path, text: &str) -> String {
    let file = edit
        .file_edits
        .iter()
        .find(|f| f.file.as_path() == path)
        .unwrap_or_else(|| panic!("missing edit for {}", path.display()));
    TextEdit::apply_all(text, &file.edits).unwrap()
}

fn at(line: u32, column: u32) -> TextRange {
    let pos = TextPosition { line, column };
    TextRange {
        start: pos,
        end: pos,
    }
}

#[test]
fn cpp_define_outline_moves_inline_member_preserving_crlf() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let header_path = root.join("Point.h");
    let source_path = root.join("Point.cpp");
    let header =
        "class Point {\r\npublic:\r\n    int get() const { return x; }\r\n    int x = 0;\r\n};\r\n";
    let source = "#include \"Point.h\"\r\n";
    fs::write(&header_path, header).unwrap();
    fs::write(&source_path, source).unwrap();
    let files = [header_path.clone(), source_path.clone()];
    let buffers = [
        Document {
            path: &header_path,
            text: header,
        },
        Document {
            path: &source_path,
            text: source,
        },
    ];
    let lsp = LspManager::new();
    let edit = lsp
        .refactor(
            &root,
            &header_path,
            &files,
            &buffers,
            at(2, 8),
            RefactorKind::DefineOutline,
            "",
        )
        .unwrap();
    let updated_header = apply(&edit, &header_path, header);
    let updated_source = apply(&edit, &source_path, source);
    assert!(updated_header.contains("    int get() const;\r\n"));
    assert!(!updated_header.contains("return x"));
    assert!(updated_source.contains("\r\nint Point::get() const { return x; }\r\n"));
    assert!(!updated_source.contains("\n\n\n"));
    assert!(
        lsp.refactor(
            &root,
            &source_path,
            &files,
            &buffers,
            at(0, 1),
            RefactorKind::DefineOutline,
            ""
        )
        .is_err()
    );
}

#[test]
fn cpp_define_inline_moves_definition_into_header_declaration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let header_path = root.join("Point.h");
    let source_path = root.join("Point.cpp");
    let header = "class Point {\npublic:\n    int get() const;\n    int x = 0;\n};\n";
    let source = "#include \"Point.h\"\nint Point::get() const { return x; }\n";
    fs::write(&header_path, header).unwrap();
    fs::write(&source_path, source).unwrap();
    let files = [header_path.clone(), source_path.clone()];
    let buffers = [
        Document {
            path: &header_path,
            text: header,
        },
        Document {
            path: &source_path,
            text: source,
        },
    ];
    let lsp = LspManager::new();
    let edit = lsp
        .refactor(
            &root,
            &source_path,
            &files,
            &buffers,
            at(1, 5),
            RefactorKind::DefineInline,
            "",
        )
        .unwrap();
    let updated_header = apply(&edit, &header_path, header);
    let updated_source = apply(&edit, &source_path, source);
    assert!(updated_header.contains("    int get() const { return x; }\n"));
    assert!(!updated_header.contains("int get() const;\n"));
    assert_eq!(updated_source, "#include \"Point.h\"\n");
}

#[test]
fn cpp_expand_auto_infers_common_initializers_and_rejects_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "void run() {\n    auto n = 42;\n    auto name = std::string(\"x\");\n    auto item = std::make_unique<Point>();\n    auto ref = make_shared<Node>();\n    auto flag = true;\n}\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let lsp = LspManager::new();
    for (line, expected) in [
        (1u32, "int"),
        (2, "std::string"),
        (3, "std::unique_ptr<Point>"),
        (4, "std::shared_ptr<Node>"),
        (5, "bool"),
    ] {
        let buffers = [Document { path: &path, text }];
        let edit = lsp
            .refactor(
                tmp.path(),
                &path,
                &files,
                &buffers,
                at(line, 6),
                RefactorKind::ExpandAuto,
                "",
            )
            .unwrap();
        let updated = apply(&edit, &path, text);
        assert!(
            updated.contains(&format!("    {expected} ")),
            "line {line}: {updated}"
        );
    }
    let unknown = "void run() { auto x = mystery(); }\n";
    fs::write(&path, unknown).unwrap();
    let buffers = [Document {
        path: &path,
        text: unknown,
    }];
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(0, 14),
            RefactorKind::ExpandAuto,
            ""
        )
        .is_err()
    );
}

#[test]
fn cpp_extract_variable_requires_complete_expression_and_inserts_declaration() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "int run(int a, int b) {\n    int total = a + b * 2;\n    return total;\n}\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    let start = TextPosition {
        line: 1,
        column: 16,
    };
    let end = TextPosition {
        line: 1,
        column: 25,
    };
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            TextRange { start, end },
            RefactorKind::ExtractVariable,
            "scaled",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("    int scaled = a + b * 2;\n    int total = scaled;\n"));
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            TextRange {
                start: TextPosition { line: 1, column: 5 },
                end: TextPosition { line: 1, column: 6 }
            },
            RefactorKind::ExtractVariable,
            "value",
        )
        .is_err()
    );
    let partial = TextRange {
        start: TextPosition {
            line: 1,
            column: 17,
        },
        end: TextPosition {
            line: 1,
            column: 19,
        },
    };
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            partial,
            RefactorKind::ExtractVariable,
            "x"
        )
        .is_err()
    );
}

#[test]
fn cpp_inline_variable_and_single_return_function_validate_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "int twice(int x) { return x * 2; }\nint run(int y) {\n    int step = y + 1;\n    step = step + 1;\n    return twice(step);\n}\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    // A modified variable cannot be inlined safely.
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(2, 9),
            RefactorKind::Inline,
            ""
        )
        .is_err()
    );
    // Inline the single-return function at its call site.
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(4, 13),
            RefactorKind::Inline,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("return ((step) * 2);"));
    // Inline an unmodified local variable.
    let variable = "int run(int y) {\n    int step = y + 1;\n    return step;\n}\n";
    fs::write(&path, variable).unwrap();
    let buffers = [Document {
        path: &path,
        text: variable,
    }];
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(1, 9),
            RefactorKind::Inline,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, variable);
    assert_eq!(updated, "int run(int y) {\n    return (y + 1);\n}\n");
}

#[test]
fn cpp_extract_define_handles_multiline_selection_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "#include <string>\n\nint run(int a, int b) {\n    return a * b + a;\n}\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    let range = TextRange {
        start: TextPosition {
            line: 3,
            column: 11,
        },
        end: TextPosition {
            line: 3,
            column: 20,
        },
    };
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            range,
            RefactorKind::ExtractDefine,
            "SCALE",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("#define SCALE a * b + a\n"));
    assert!(updated.contains("return SCALE;"));
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            range,
            RefactorKind::ExtractDefine,
            "bad name"
        )
        .is_err()
    );
    let after = updated.clone();
    let buffers = [Document {
        path: &path,
        text: &after,
    }];
    let return_line = after
        .lines()
        .position(|line| line.contains("return SCALE;"))
        .unwrap() as u32;
    let duplicate_range = TextRange {
        start: TextPosition {
            line: return_line,
            column: 11,
        },
        end: TextPosition {
            line: return_line,
            column: 16,
        },
    };
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            duplicate_range,
            RefactorKind::ExtractDefine,
            "SCALE"
        )
        .is_err()
    );
    // Multiline selections use backslash continuations.
    let multi_text = "int run() {\n    return 1 +\n        2;\n}\n";
    fs::write(&path, multi_text).unwrap();
    let buffers = [Document {
        path: &path,
        text: multi_text,
    }];
    let range = TextRange {
        start: TextPosition {
            line: 1,
            column: 11,
        },
        end: TextPosition { line: 2, column: 9 },
    };
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            range,
            RefactorKind::ExtractDefine,
            "SUM",
        )
        .unwrap();
    let updated = apply(&edit, &path, multi_text);
    assert!(updated.contains("#define SUM 1 + \\\n    2"));
}

#[test]
fn cpp_swap_if_branches_negates_comparisons_and_braces_nested_ifs() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "void run(int a, int b) {\n    if (a == b) { f(); } else { g(); }\n    if (a < b) f(); else if (b) g();\n}\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(1, 8),
            RefactorKind::SwapIfBranches,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("if (a != b) { g(); } else { f(); }"));
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(2, 8),
            RefactorKind::SwapIfBranches,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("if (a >= b) { if (b) g(); } else f();"));
    let no_else = "void run(int a) { if (a) f(); }\n";
    fs::write(&path, no_else).unwrap();
    let buffers = [Document {
        path: &path,
        text: no_else,
    }];
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(0, 16),
            RefactorKind::SwapIfBranches,
            ""
        )
        .is_err()
    );
}

#[test]
fn cpp_convert_raw_string_round_trips_and_rejects_numeric_escapes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text =
        "const char* a = \"line1\\nline2\\t\\\"q\\\"\";\nconst char* b = R\"raw(plain)raw\";\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(0, 20),
            RefactorKind::ConvertRawString,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("R\"cpp(line1\nline2\t\"q\")cpp\""));
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(1, 20),
            RefactorKind::ConvertRawString,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("const char* b = \"plain\";"));
    let invalid = "const char* a = \"\\x41\";\n";
    fs::write(&path, invalid).unwrap();
    let buffers = [Document {
        path: &path,
        text: invalid,
    }];
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(0, 20),
            RefactorKind::ConvertRawString,
            ""
        )
        .is_err()
    );
}

#[test]
fn cpp_add_and_remove_using_namespace_validate_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("main.cpp");
    let text = "#include <vector>\n\nstd::vector<int> make();\n";
    fs::write(&path, text).unwrap();
    let files = vec![path.clone()];
    let buffers = [Document { path: &path, text }];
    let lsp = LspManager::new();
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(2, 3),
            RefactorKind::AddUsing,
            "",
        )
        .unwrap();
    let updated = apply(&edit, &path, text);
    assert!(updated.contains("using namespace std;\n"));
    assert!(updated.find("using namespace std;") < updated.find("std::vector"));
    let buffers = [Document {
        path: &path,
        text: &updated,
    }];
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(2, 3),
            RefactorKind::AddUsing,
            "std"
        )
        .is_err()
    );
    let directive_line = updated
        .lines()
        .position(|line| line.contains("using namespace std;"))
        .unwrap() as u32;
    let edit = lsp
        .refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(directive_line, 4),
            RefactorKind::RemoveUsing,
            "",
        )
        .unwrap();
    let removed = apply(&edit, &path, &updated);
    assert!(!removed.contains("using namespace std;"));
    assert!(removed.contains("std::vector<int> make();"));
    assert!(
        lsp.refactor(
            tmp.path(),
            &path,
            &files,
            &buffers,
            at(2, 3),
            RefactorKind::AddUsing,
            "bad::"
        )
        .is_err()
    );
}

#[test]
fn cpp_generate_copy_move_declares_defaulted_members_and_detects_duplicates() {
    let header = "namespace maths {\nclass Point {\n    int x;\n};\n}\n";
    let source = "#include \"Point.h\"\n";
    let lsp = LspManager::new();
    let edit = lsp
        .generate(
            Document {
                path: Path::new("Point.h"),
                text: header,
            },
            Some(Document {
                path: Path::new("Point.cpp"),
                text: source,
            }),
            at(2, 4).start,
            Generate::CopyMove,
            &[],
        )
        .unwrap();
    let updated_header = TextEdit::apply_all(header, &edit.file_edits[0].edits).unwrap();
    let updated_source = TextEdit::apply_all(source, &edit.file_edits[1].edits).unwrap();
    assert!(updated_header.contains("public:"));
    assert!(updated_header.contains("Point(const Point&);"));
    assert!(updated_header.contains("Point(Point&&) noexcept;"));
    assert!(updated_header.contains("Point& operator=(const Point&);"));
    assert!(updated_header.contains("Point& operator=(Point&&) noexcept;"));
    assert!(updated_source.contains("maths::Point::Point(const Point&) = default;"));
    assert!(
        updated_source
            .contains("maths::Point& maths::Point::operator=(Point&&) noexcept = default;")
    );
    assert!(
        lsp.generate(
            Document {
                path: Path::new("Point.h"),
                text: &updated_header
            },
            Some(Document {
                path: Path::new("Point.cpp"),
                text: &updated_source
            }),
            at(4, 6).start,
            Generate::CopyMove,
            &[],
        )
        .is_err()
    );
    let header_only = lsp
        .generate(
            Document {
                path: Path::new("Only.h"),
                text: "struct Only { int x; };\n",
            },
            None,
            at(0, 10).start,
            Generate::CopyMove,
            &[],
        )
        .unwrap();
    let inline = TextEdit::apply_all(
        "struct Only { int x; };\n",
        &header_only.file_edits[0].edits,
    )
    .unwrap();
    assert!(inline.contains("Only(const Only&) = default;"));
}

#[test]
fn cpp_napi_binding_generates_glue_registration_and_declaration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let cpp = root.join("src/main/cpp");
    fs::create_dir_all(&cpp).unwrap();
    fs::write(
        cpp.join("CMakeLists.txt"),
        "add_library(demo SHARED napi_init.cpp)\n",
    )
    .unwrap();
    let types = root.join("types/libdemo/index.d.ts");
    fs::create_dir_all(types.parent().unwrap()).unwrap();
    fs::write(&types, "export const version: () => number;\n").unwrap();
    let source_path = cpp.join("napi_init.cpp");
    let text = "int add(int a, int b) {\n    return a + b;\n}\n";
    fs::write(&source_path, text).unwrap();
    let files = vec![source_path.clone(), types.clone()];
    let buffers = [Document {
        path: &source_path,
        text,
    }];
    let lsp = LspManager::new();
    let edit = lsp
        .napi_binding(
            &root,
            &source_path,
            &files,
            &buffers,
            TextPosition { line: 0, column: 5 },
        )
        .unwrap();
    let updated = apply(&edit, &source_path, text);
    assert!(updated.contains("#include \"napi/native_api.h\""));
    assert!(
        updated
            .contains("static napi_value NAPI_Global_add(napi_env env, napi_callback_info info)")
    );
    assert!(updated.contains("napi_get_value_int32(env, args[0], &a);"));
    assert!(updated.contains("napi_create_int32(env, result, &ret);"));
    assert!(updated.contains("napi_property_descriptor napi_global_descriptors[]"));
    assert!(updated.contains("{\"add\", nullptr, NAPI_Global_add"));
    let ts = fs::read_to_string(&types).unwrap();
    let ts_edit = apply(&edit, &types, &ts);
    assert!(ts_edit.contains("export const add: (a: number, b: number) => number;\n"));
    // Unsupported pointer parameters report a validation error.
    let bad = root.join("src/main/cpp/bad.cpp");
    let bad_text = "int bad(const char* name) { return 0; }\n";
    fs::write(&bad, bad_text).unwrap();
    let bad_files = vec![bad.clone(), types.clone()];
    let bad_buffers = [Document {
        path: &bad,
        text: bad_text,
    }];
    assert!(
        lsp.napi_binding(
            &root,
            &bad,
            &bad_files,
            &bad_buffers,
            TextPosition { line: 0, column: 5 }
        )
        .is_err()
    );
    // A second invocation on the same function reports the existing callback.
    let buffers = [Document {
        path: &source_path,
        text: &updated,
    }];
    let add_line = updated
        .lines()
        .position(|line| line.contains("int add("))
        .unwrap() as u32;
    assert!(
        lsp.napi_binding(
            &root,
            &source_path,
            &files,
            &buffers,
            TextPosition {
                line: add_line,
                column: 5
            }
        )
        .is_err()
    );
}
