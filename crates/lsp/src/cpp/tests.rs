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
