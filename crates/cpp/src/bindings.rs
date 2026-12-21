//! NAPI glue is additive. Never replace a user callback or guess between modules.
use super::*;
use open_deveco_core::{BindingEdit, TextPosition};
use open_deveco_interop::{self as symbols, CppBinding, ItemKind, mask};
#[cfg(test)]
use open_deveco_interop::{cpp, declarations};
mod emit;
mod unit;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    sync::{LazyLock, atomic::Ordering},
};
use unit::Module;

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(format!("NAPI: {s}"))
}
fn cursor(s: &str, byte: usize) -> TextPosition {
    let prefix = &s[..byte];
    TextPosition {
        line: prefix.bytes().filter(|c| *c == b'\n').count() as u32,
        column: prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32,
    }
}
fn eol(s: &str) -> &'static str {
    if s.contains("\r\n") { "\r\n" } else { "\n" }
}
fn empty_module(name: &str) -> String {
    format!(
        r#"#include "napi/native_api.h"

static napi_value Init(napi_env env, napi_value exports) {{
    return exports;
}}

static napi_module registration = {{1, 0, nullptr, Init, "{name}", nullptr, {{0}}}};
extern "C" __attribute__((constructor)) void RegisterModule() {{
    napi_module_register(&registration);
}}
"#
    )
}
fn read(path: &Path, buffers: &BTreeMap<PathBuf, String>) -> CoreResult<String> {
    if let Some(text) = buffers.get(path) {
        return Ok(text.clone());
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(tools::failure(e)),
    }
}
fn safe(root: &Path, p: &Path) -> CoreResult<()> {
    let rel = p
        .strip_prefix(root)
        .map_err(|_| invalid("outside the selected module"))?;
    let mut cur = root.to_owned();
    for name in rel.components() {
        if !matches!(name, std::path::Component::Normal(_)) {
            return Err(invalid("invalid destination"));
        }
        cur.push(name);
        if cur.is_symlink() {
            return Err(invalid("refusing to edit through a symlink"));
        }
    }
    Ok(())
}

pub(super) fn suggest(
    file: &Path,
    text: &str,
    at: TextPosition,
    buffers: &BTreeMap<PathBuf, String>,
) -> CoreResult<Option<BindingEdit>> {
    let native = file.ends_with("index.d.ts");
    if !native && !text.contains("napi_") && !text.contains("DECLARE_NAPI") {
        return Ok(None);
    }
    let Some(root) = file
        .ancestors()
        .skip(1)
        .find(|p| p.join("CMakeLists.txt").is_file())
    else {
        return Ok(None);
    };
    let mut overlay = buffers.clone();
    overlay.insert(file.into(), text.into());
    let Some(unit) = Module::load(root, Some(file), &overlay)? else {
        return Ok(None);
    };
    let edit = if native {
        let mut edits = unit.native(Some(at))?;
        if edits.len() > 1 {
            return Err(invalid(
                "use module synchronization to change multiple files",
            ));
        }
        edits.pop()
    } else {
        unit.types(Some((file, at)))?
    };
    Ok(edit.filter(|edit| edit.file.is_file()))
}

fn persist(edit: &BindingEdit, existed: bool, rollback: bool) -> CoreResult<()> {
    let (before, after) = if rollback {
        (&edit.after, &edit.before)
    } else {
        (&edit.before, &edit.after)
    };
    let dir = edit
        .file
        .parent()
        .ok_or_else(|| invalid("missing destination directory"))?;
    fs::create_dir_all(dir).map_err(tools::failure)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(tools::failure)?;
    tmp.write_all(after.as_bytes()).map_err(tools::failure)?;
    if edit.file.try_exists().map_err(tools::failure)? != (rollback || existed)
        || read(&edit.file, &BTreeMap::new())? != *before
    {
        return Err(invalid("source changed during generation"));
    }
    if rollback && !existed {
        fs::remove_file(&edit.file).map_err(tools::failure)?;
    } else if existed {
        let meta = edit.file.metadata().map_err(tools::failure)?;
        if meta.permissions().readonly() {
            return Err(invalid("destination is read-only"));
        }
        tmp.as_file()
            .set_permissions(meta.permissions())
            .map_err(tools::failure)?;
        tmp.persist(&edit.file).map_err(tools::failure)?;
    } else {
        tmp.persist_noclobber(&edit.file).map_err(tools::failure)?;
    }
    Ok(())
}

pub(super) fn generate(job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
    if job.cancel.load(Ordering::Acquire) {
        return Err(tools::failure("cancelled"));
    }
    let Some(unit) = Module::load(job.root, None, &BTreeMap::new())? else {
        return Err(invalid("expected one native library"));
    };
    let mut changes = unit.native(None)?;
    changes.extend(unit.types(None)?);
    let mut committed = Vec::new();
    for edit in &changes {
        let write = || -> CoreResult<bool> {
            if job.cancel.load(Ordering::Acquire) {
                return Err(tools::failure("cancelled"));
            }
            safe(job.root, &edit.file)?;
            let existed = edit.file.try_exists().map_err(tools::failure)?;
            persist(edit, existed, false)?;
            Ok(existed)
        };
        match write() {
            Ok(existed) => committed.push((edit, existed)),
            Err(err) => {
                for (prior, existed) in committed.into_iter().rev() {
                    if let Err(undo) =
                        safe(job.root, &prior.file).and_then(|_| persist(prior, existed, true))
                    {
                        return Err(tools::failure(format!(
                            "{err}; rollback of {} failed: {undo}",
                            prior.file.display()
                        )));
                    }
                }
                return Err(err);
            }
        }
    }
    let artifacts = changes
        .into_iter()
        .map(|e| {
            (job.output)(e.file.display().to_string());
            e.file
        })
        .collect();
    Ok(LanguageBuildReport {
        success: true,
        artifacts,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(root: &Path) -> PathBuf {
        let d = root.join("types/libdemo/index.d.ts");
        fs::create_dir_all(d.parent().unwrap()).unwrap();
        fs::write(
            root.join("CMakeLists.txt"),
            "add_library(demo SHARED napi_init.cpp)",
        )
        .unwrap();
        fs::write(
            &d,
            "export const add: (a:number,b:number) => number;\nexport function sub(): void;\n",
        )
        .unwrap();
        d
    }
    #[test]
    fn sync_preserves_existing_implementation_and_is_repeatable() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let types = fixture(root);
        let file = root.join("napi_init.cpp");
        fs::write(
            &file,
            r#"static napi_value Mine(napi_env env, napi_callback_info info) { return nullptr; }
static napi_value Init(napi_env env, napi_value exports) {
    napi_property_descriptor items[] = {
        DECLARE_NAPI_FUNCTION("old", Mine) // preserved
    };
    napi_define_properties(env, exports, 1, items);
    return exports;
}"#,
        )
        .unwrap();
        let before = fs::read_to_string(&types).unwrap();
        let edit = suggest(
            &types,
            &before,
            TextPosition {
                line: 0,
                column: 14,
            },
            &BTreeMap::new(),
        )
        .unwrap()
        .unwrap();
        assert!(edit.after.contains("NAPI_Global_add"));
        assert!(!edit.after.contains("NAPI_Global_sub"));
        assert_eq!(edit.before, fs::read_to_string(&file).unwrap());
        assert_eq!(edit.cursor.column, 4);
        let mut job = LanguageBuildRequest {
            root,
            toolchain: &Default::default(),
            cancel: &Default::default(),
            output: &mut |_| {},
        };
        assert_eq!(generate(&mut job).unwrap().artifacts.len(), 2);
        let src = fs::read_to_string(&file).unwrap();
        assert_eq!(cpp(&src).len(), 3);
        assert!(src.contains("// preserved"));
        assert!(src.contains("exports, 3, items"));
        assert_eq!(declarations(&fs::read_to_string(&types).unwrap()).len(), 3);
        assert!(generate(&mut job).unwrap().artifacts.is_empty());
    }
    #[test]
    fn no_overwrite_for_invalid_or_ambiguous_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fixture(root);
        let file = root.join("napi_init.cpp");
        fs::write(&file, "// keep owner content\n").unwrap();
        assert!(
            generate(&mut LanguageBuildRequest {
                root,
                toolchain: &Default::default(),
                cancel: &Default::default(),
                output: &mut |_| {}
            })
            .is_err()
        );
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "// keep owner content\n"
        );
    }
    #[test]
    #[ignore = "requires an installed OpenHarmony NDK with CMake and host CTest"]
    fn sdk_build_and_host_test() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let cpp = root.join("src/main/cpp");
        fixture(&cpp);
        fs::write(root.join("build-profile.json5"),r#"{buildOption:{externalNativeOptions:{path:"./src/main/cpp/CMakeLists.txt",abiFilters:["arm64-v8a","x86_64"],arguments:"-DDEMO=ON",cppFlags:"-DCOMPASS=1"}}}"#).unwrap();
        fs::write(cpp.join("CMakeLists.txt"),"cmake_minimum_required(VERSION 3.16)\nproject(demo)\nif(NOT DEMO)\nmessage(FATAL_ERROR \"missing flag\")\nendif()\nadd_library(demo SHARED napi_init.cpp)\ntarget_link_libraries(demo PUBLIC libace_napi.z.so)\n").unwrap();
        let settings = ToolchainSettings {
            sdk_path: Some(env::var("OHOS_SDK_ROOT").unwrap()),
            ..Default::default()
        };
        let mut job = LanguageBuildRequest {
            root: &cpp,
            toolchain: &settings,
            cancel: &Default::default(),
            output: &mut |s| eprintln!("{s}"),
        };
        assert!(CppNdkManager.generate_bindings(&mut job).unwrap().success);
        let r = CppNdkManager.run_build(&mut job).unwrap();
        assert!(r.success, "{r:?}");
        for (abi, machine) in [("arm64-v8a", 183u16), ("x86_64", 62)] {
            let dir = cpp.join(cmake::OUT).join(abi);
            let lib = dir.join("libdemo.so");
            assert!(r.artifacts.contains(&lib));
            let bytes = fs::read(&lib).unwrap();
            assert_eq!(&bytes[..4], b"\x7fELF");
            assert_eq!(&bytes[18..20], &machine.to_le_bytes());
            assert!(
                fs::read_to_string(dir.join("compile_commands.json"))
                    .unwrap()
                    .contains("-DCOMPASS=1")
            );
        }
        fs::create_dir(cpp.join("tests")).unwrap();
        fs::write(cpp.join("tests/CMakeLists.txt"),"cmake_minimum_required(VERSION 3.16)\nproject(host NONE)\nenable_testing()\nadd_test(NAME smoke COMMAND ${CMAKE_COMMAND} -E true)\n").unwrap();
        assert!(
            CppNdkManager
                .run(LanguageBuildAction::Test, &mut job)
                .unwrap()
                .success
        );
        assert!(CppNdkManager.run_clean(&mut job).unwrap().success);
    }
}

#[cfg(test)]
mod typed_tests {
    use super::*;
    fn put(root: &Path, name: &str, text: &str) -> PathBuf {
        let file = root.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    }
    fn sync(root: &Path) -> CoreResult<LanguageBuildReport> {
        generate(&mut LanguageBuildRequest {
            root,
            toolchain: &Default::default(),
            cancel: &Default::default(),
            output: &mut |_| {},
        })
    }

    #[test]
    fn typed_stubs_include_constructor_arguments_static_methods_and_class_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(
            root,
            "CMakeLists.txt",
            "add_library(demo SHARED napi_init.cpp)",
        );
        let ts = "export function greet(user:string,active?:boolean): string;\nexport class Counter { constructor(start:number); tick(delta:number): number; static check(): boolean; read(id?: number): Promise<string>; }";
        let dts = put(root, "types/libdemo/index.d.ts", ts);
        assert_eq!(sync(root).unwrap().artifacts.len(), 1);
        let file = root.join("napi_init.cpp");
        let src = fs::read_to_string(&file).unwrap();
        for marker in [
            "napi_get_value_string_utf8",
            "napi_get_value_bool",
            "napi_create_string_utf8",
            "napi_define_class",
            "napi_set_named_property",
            "napi_get_value_double",
            "napi_get_boolean",
            "napi_static",
        ] {
            assert!(src.contains(marker), "missing {marker} in {src}")
        }
        let sigs = symbols::cpp_signatures(&src);
        let tick = sigs.iter().find(|s| s.name == "Counter.tick").unwrap();
        assert_eq!(tick.ts_params.as_deref(), Some("arg0: number"));
        assert_eq!(tick.ts_return.as_deref(), Some("number"));
        let read = sigs.iter().find(|s| s.name == "Counter.read").unwrap();
        assert_eq!(read.min_args, Some(0));
        assert_eq!(read.ts_return.as_deref(), Some("Promise<string>"));
        assert_eq!(
            sigs.iter()
                .find(|s| s.name == "Counter.constructor")
                .unwrap()
                .argc,
            Some(1)
        );
        assert!(sync(root).unwrap().artifacts.is_empty());
        assert_eq!(fs::read_to_string(&dts).unwrap(), ts);
        let updated = ts.replace(
            "tick(delta:number)",
            "getName(): string; tick(delta:number)",
        );
        fs::write(&dts, updated).unwrap();
        assert_eq!(
            sync(root).unwrap().artifacts.as_slice(),
            std::slice::from_ref(&file)
        );
        let after = fs::read_to_string(&file).unwrap();
        assert_eq!(after.matches("napi_define_class").count(), 1);
        assert!(
            symbols::cpp(&after)
                .iter()
                .any(|e| e.name == "Counter.getName")
        );
        assert!(sync(root).unwrap().artifacts.is_empty());
    }

    #[test]
    fn class_only_module_can_gain_its_first_method_and_global_without_empty_arrays() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(
            root,
            "CMakeLists.txt",
            "add_library(demo SHARED napi_init.cpp)",
        );
        let dts = put(root, "types/libdemo/index.d.ts", "export class A {}");
        let file = root.join("napi_init.cpp");
        sync(root).unwrap();
        let src = fs::read_to_string(&file).unwrap();
        assert!(!src.contains("napi_property_descriptor"));
        assert!(src.contains("napi_define_class"));
        fs::write(
            &dts,
            "export class A { identify(): string; }
export function create(): A;",
        )
        .unwrap();
        sync(root).unwrap();
        let src = fs::read_to_string(&file).unwrap();
        assert_eq!(src.matches("napi_define_class").count(), 1);
        assert_eq!(src.matches("napi_define_properties").count(), 1);
        assert!(symbols::cpp(&src).iter().any(|e| e.name == "A.identify"));
        assert!(sync(root).unwrap().artifacts.is_empty());
    }

    #[test]
    fn reverse_generation_uses_the_right_translation_unit_and_unsaved_buffer() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(
            root,
            "CMakeLists.txt",
            "add_library(demo SHARED napi_init.cpp math.cpp)",
        );
        let code = "napi_value Sum(napi_env env, napi_callback_info info){size_t n=1; napi_get_cb_info(env,info,&n,args,nullptr,nullptr); double x; napi_get_value_double(env,args[0],&x); napi_value result; napi_create_double(env,x,&result); return result;}";
        let body = put(root, "math.cpp", code);
        let reg = r#"napi_value Init(napi_env env,napi_value exports){
            napi_property_descriptor properties[] = {DECLARE_NAPI_FUNCTION("sum",Sum)};
            napi_define_properties(env,exports,1,properties);
            return exports;
        }"#;
        let init = put(root, "napi_init.cpp", reg);
        let types = put(root, "types/libdemo/index.d.ts", "// owned\n");
        let buffer = code.replace("napi_get_value_double", "napi_get_value_bool");
        let edit = suggest(
            &body,
            &buffer,
            cursor(&buffer, buffer.find("Sum").unwrap()),
            &BTreeMap::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(edit.file, types);
        assert!(
            edit.after.contains("sum: (arg0: boolean) => number;"),
            "{edit:?}"
        );
        assert_eq!(
            sync(root).unwrap().artifacts.as_slice(),
            std::slice::from_ref(&types)
        );
        let dts = fs::read_to_string(&types).unwrap();
        assert!(dts.contains("sum: (arg0: number) => number;"), "{dts}");
        assert_eq!(fs::read_to_string(&body).unwrap(), code);
        assert_eq!(fs::read_to_string(&init).unwrap(), reg);
        assert!(sync(root).unwrap().artifacts.is_empty());
    }

    #[test]
    fn refuses_ambiguous_libraries_and_unsupported_overloads_before_editing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let cmake = put(
            root,
            "CMakeLists.txt",
            "add_library(one SHARED one.cpp)\nadd_library(two SHARED two.cpp)",
        );
        let a = put(root, "one.cpp", "DECLARE_NAPI_FUNCTION(\"one\",First)");
        put(root, "two.cpp", "DECLARE_NAPI_FUNCTION(\"two\",Second)");
        assert!(sync(root).is_err());
        assert_eq!(
            fs::read_to_string(&a).unwrap(),
            "DECLARE_NAPI_FUNCTION(\"one\",First)"
        );
        assert!(!root.join("types").exists());
        fs::write(&cmake, "add_library(demo SHARED napi_init.cpp)").unwrap();
        let ts = "export function value(n:number):number;\nexport function value(s:string):string;";
        let dts = put(root, "types/libdemo/index.d.ts", ts);
        assert!(sync(root).is_err());
        assert_eq!(fs::read_to_string(&dts).unwrap(), ts);
        assert!(!root.join("napi_init.cpp").exists());
    }
}
