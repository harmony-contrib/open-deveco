use open_deveco_core::{LanguageId, LspService, TextPosition};
use open_deveco_lsp::LspManager;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn write(root: &Path, path: &str, value: &str) -> PathBuf {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, value).unwrap();
    file
}
fn pos(line: u32, column: u32) -> TextPosition {
    TextPosition { line, column }
}

#[test]
fn native_implementation_wins_and_reverse_lookup_respects_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ts = "import kit from 'libentry.so';\nkit.add(1,2);\n// kit.add(5,6);\n";
    let file = write(root, "entry/src/main/ets/Main.ets", ts);
    let alias = "import { add as sum } from 'libentry.so';\nsum(1,2);";
    let unsaved = write(root, "entry/src/main/ets/Other.ets", "");
    let src = "/* a */\nstatic napi_value Sum(napi_env env, napi_callback_info info) { return nullptr; }\nDECLARE_NAPI_FUNCTION(\"add\",Sum);\nDECLARE_NAPI_FUNCTION(\"total\",Sum);";
    let cpp = write(root, "entry/src/main/cpp/napi_init.cpp", src);
    write(
        root,
        "entry/src/main/cpp/CMakeLists.txt",
        "add_library(entry SHARED napi_init.cpp)",
    );
    write(root, "other/src/main/cpp/napi_init.cpp", src);
    write(
        root,
        "other/src/main/ets/Same.ets",
        "import kit from 'libother.so';\nkit.add(1,2)",
    );
    let decl_text = "export const add: (a:number,b:number) => number;";
    let decl = write(
        root,
        "entry/src/main/cpp/types/libentry/index.d.ts",
        decl_text,
    );
    let lsp = LspManager::new();
    lsp.configure_workspace(root, &Default::default());
    lsp.open_document(&unsaved, LanguageId::ArkTs, alias)
        .unwrap();
    for (input, text, at) in [
        (&file, ts, pos(1, 5)),
        (&decl, decl_text, pos(0, 14)),
        (&unsaved, alias, pos(1, 1)),
    ] {
        let target = lsp.goto_definition(input, text, at).unwrap().unwrap();
        assert_eq!(target.file, cpp);
        assert_eq!(target.range.start, pos(1, 18));
    }
    let all = lsp.references(&cpp, src, pos(1, 18), true).unwrap();
    assert_eq!(
        all.iter()
            .filter(|l| l.file == cpp && l.range.start == pos(1, 18))
            .count(),
        1
    );
    let uses = lsp.references(&cpp, src, pos(1, 18), false).unwrap();
    assert!(
        uses.iter()
            .any(|l| l.file == file && l.range.start == pos(1, 4)),
        "{uses:?}"
    );
    assert!(
        uses.iter()
            .any(|l| l.file == unsaved && l.range.start == pos(1, 0)),
        "{uses:?}"
    );
    assert!(
        !uses
            .iter()
            .any(|l| l.file.ends_with("Same.ets") || l.file == file && l.range.start.line == 2)
    );
}
#[test]
fn foreign_exports_use_declared_library_names() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "engine/Cargo.toml",
        "[package]\nname='engine'\n[lib]\nname='maps'\n",
    );
    let rust = write(
        root,
        "engine/src/lib.rs",
        "#[napi(js_name=\"add\")]\npub fn sum() {}",
    );
    write(root, "bridge/cjpm.toml", "[package]\nname='math'\n");
    let cj = write(
        root,
        "bridge/src/native.cj",
        "@Interop[ArkTS]\npublic func add() : Int64 { 0 }",
    );
    let lsp = LspManager::new();
    lsp.configure_workspace(root, &Default::default());
    for (module, target) in [("maps", rust), ("math", cj)] {
        let source = format!("import native from 'lib{module}.so';\nnative.add(1,2)");
        let file = write(root, "Main.ets", &source);
        let link = lsp
            .goto_definition(&file, &source, pos(1, 8))
            .unwrap()
            .unwrap();
        assert_eq!(link.file, target);
        assert_eq!(link.range.start.line, 1);
    }
}
