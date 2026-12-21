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

fn write(root: &Path, path: &str, text: &str) -> PathBuf {
    let p = root.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
    p
}
fn at(text: &str, name: &str) -> TextPosition {
    crate::text::position_at(text, text.find(name).unwrap() + 1)
}
fn changed(edit: &WorkspaceEdit, path: &Path, text: &str) -> String {
    let file = edit
        .file_edits
        .iter()
        .find(|v| v.file == path)
        .unwrap_or_else(|| panic!("{} absent in {edit:?}", path.display()));
    TextEdit::apply_all(text, &file.edits).unwrap()
}

#[test]
fn split_napi_prefers_open_implementation_checks_primitives_and_preserves_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let reg = r#"napi_property_descriptor desc[]={{"add", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr}};"#;
    let init = write(root, "cpp/napi_init.cpp", reg);
    write(
        root,
        "cpp/CMakeLists.txt",
        "add_library(demo SHARED napi_init.cpp math.cpp)\nadd_library(other SHARED other.cpp)",
    );
    let body = "/* 🧭 */ napi_value Add(napi_env env, napi_callback_info info){\n size_t n=2; napi_value argv[2]; napi_get_cb_info(env, info, &n, argv, nullptr, nullptr);\n double d; bool f; napi_get_value_double(env,argv[0],&d); napi_get_value_bool(env,argv[1],&f);\n napi_value out; napi_create_double(env,d,&out);return out;\n}";
    let cpp = write(root, "cpp/math.cpp", "// unsaved");
    let other = write(root, "cpp/other.cpp", body);
    let types = "export function add(left: string, on: boolean): number;";
    let dts = write(root, "cpp/types/libdemo/index.d.ts", types);
    let input = "import {add as plus} from 'libdemo.so';\nimport demo from 'libdemo.so';\nplus(3,true); demo.add(3,true);\nfunction nested(demo: Object) { demo.add(); }\n// demo.add(8)\n";
    let main = write(root, "App.ets", input);
    let manager = LspManager::in_process();
    manager.configure_workspace(root, &Default::default());
    manager.open_document(&cpp, LanguageId::Cpp, body).unwrap();
    let pos = at(input, "plus(");
    let link = manager.goto_definition(&main, input, pos).unwrap().unwrap();
    assert_eq!(link.file, cpp);
    assert_eq!(
        link.range.start,
        crate::text::position_at(body, body.find("Add").unwrap())
    );
    let (rows, actions) = manager.interop_diagnostics(&dts, types, None);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].message.contains("left") && rows[0].message.contains("native reads number"));
    let corrected = changed(actions[0].edit.as_ref().unwrap(), &dts, types);
    assert_eq!(
        corrected,
        "export function add(left: number, on: boolean): number;"
    );
    let (native, _) = manager.interop_diagnostics(&cpp, body, None);
    assert_eq!(native[0].range, Some(link.range));
    let edit = manager.rename(&main, input, pos, "sum").unwrap().unwrap();
    assert_eq!(
        changed(&edit, &main, input),
        input
            .replace("add as plus", "sum as plus")
            .replace("demo.add(3", "demo.sum(3")
    );
    assert!(changed(&edit, &init, reg).contains("\"sum\", nullptr, Sum"));
    assert!(changed(&edit, &cpp, body).contains("napi_value Sum"));
    assert!(changed(&edit, &dts, types).contains("function sum"));
    assert!(!edit.file_edits.iter().any(|f| f.file == other));
    assert_eq!(fs::read_to_string(cpp).unwrap(), "// unsaved");
}

#[test]
fn local_har_reexport_and_class_receiver_keep_method_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "bridge/oh-package.json5",
        "{name:'@vendor/bridge',main:'Index.ets'}",
    );
    let public = "export { Counter as Tally } from 'libdemo.so';";
    let index = write(root, "bridge/Index.ets", public);
    write(
        root,
        "bridge/cpp/CMakeLists.txt",
        "add_library(demo SHARED napi_init.cpp tick.cpp)",
    );
    let cpp = "napi_value Tick(napi_env env,napi_callback_info cb){return nullptr;}";
    let tick = write(root, "bridge/cpp/tick.cpp", cpp);
    let reg = r#"napi_value Init(napi_env env,napi_value exports){
        napi_property_descriptor api[] = {DECLARE_NAPI_METHOD("tick", Tick)};
        napi_define_class(env, "Counter", NAPI_AUTO_LENGTH, NewCounter, nullptr, 1, api, &ctor);
        napi_set_named_property(env, exports, "Counter", ctor);
        return exports;
    }"#;
    let init = write(root, "bridge/cpp/napi_init.cpp", reg);
    let defs = "export class Counter { constructor(); tick(): number; }";
    let dts = write(root, "bridge/cpp/types/libdemo/index.d.ts", defs);
    let app = "import { Tally } from '@vendor/bridge';\nconst c = new Tally(); c.tick();\nconst other={tick:()=>1}; other.tick();";
    let main = write(root, "entry/Main.ets", app);
    let manager = LspManager::in_process();
    manager.configure_workspace(root, &Default::default());
    let pos = at(app, "tick()");
    assert_eq!(
        manager
            .goto_definition(&main, app, pos)
            .unwrap()
            .unwrap()
            .file,
        tick
    );
    let edit = manager.rename(&main, app, pos, "step").unwrap().unwrap();
    assert_eq!(
        changed(&edit, &main, app),
        app.replace("c.tick()", "c.step()")
    );
    assert!(changed(&edit, &dts, defs).contains("step(): number"));
    let class = manager
        .rename(&dts, defs, at(defs, "Counter"), "Meter")
        .unwrap()
        .unwrap();
    assert_eq!(changed(&class, &init, reg).matches("\"Meter\"").count(), 2);
    assert!(changed(&class, &index, public).contains("Meter as Tally"));
    assert!(!class.file_edits.iter().any(|e| e.file == main));
}

#[test]
fn rust_and_cangjie_class_members_are_not_free_functions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, "driver/Cargo.toml", "[package]\nname='driver'");
    let rs = "#[napi] pub struct Native { pub id:i32 }\n#[napi] impl Native { #[napi] pub fn get_id(&self) -> i32 { self.id } pub fn read(&self) -> i32 { self.get_id() } }
impl Unrelated { fn other(&self) -> i32 { self.get_id() } }";
    let rust = write(root, "driver/src/lib.rs", rs);
    write(root, "cj/cjpm.toml", "[package]\nname='bridge'");
    let cj = "@Interop[ArkTS] public class Counter { public func count():Int32 { 2 } }";
    let foreign = write(root, "cj/src/lib.cj", cj);
    let src = "import {Native} from 'libdriver.so';\nimport {Counter} from 'libbridge.so';\nconst x=new Native(); const y=new Counter(); x.getId(); y.count();";
    let file = write(root, "Main.ets", src);
    let manager = LspManager::in_process();
    manager.configure_workspace(root, &Default::default());
    for (needle, target, buf, name, check) in [
        ("getId()", &rust, rs, "readId", "fn read_id"),
        ("count()", &foreign, cj, "read", "func read"),
    ] {
        let pos = at(src, needle);
        let dest = manager.goto_definition(&file, src, pos).unwrap().unwrap();
        assert_eq!(&dest.file, target);
        let edit = manager.rename(&file, src, pos, name).unwrap().unwrap();
        let result = changed(&edit, target, buf);
        assert!(result.contains(check));
        if target == &rust {
            assert!(result.contains("self.read_id()"));
            assert!(result.contains("impl Unrelated { fn other(&self) -> i32 { self.get_id()"));
        }
        assert!(changed(&edit, &file, src).contains(&format!(".{name}()")));
    }
}

#[test]
fn conflicting_or_shared_callbacks_do_not_enable_an_ambiguous_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(root, "CMakeLists.txt", "add_library(demo SHARED api.cpp)");
    let src = "napi_value Sum(napi_env env,napi_callback_info cb){return nullptr;}\nDECLARE_NAPI_FUNCTION(\"sum\", Sum);\nDECLARE_NAPI_FUNCTION(\"add\", Sum);";
    let file = write(root, "api.cpp", src);
    let manager = LspManager::in_process();
    manager.configure_workspace(root, &Default::default());
    assert!(
        manager
            .rename(&file, src, at(src, "Sum("), "total")
            .is_err()
    );
    assert!(manager.rename(&file, src, at(src, "sum"), "add").is_err());
    let edit = manager
        .rename(&file, src, at(src, "sum"), "total")
        .unwrap()
        .unwrap();
    assert_eq!(
        changed(&edit, &file, src),
        src.replace("\"sum\"", "\"total\"")
    );
}
