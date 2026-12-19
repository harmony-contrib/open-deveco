//! NAPI glue is additive. Never replace a user callback or guess between modules.
use super::*;
use open_deveco_core::{BindingEdit, TextPosition};
use open_deveco_interop::{Export, cpp, declarations, mask};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    sync::{LazyLock, atomic::Ordering},
};

static ARRAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bnapi_property_descriptor\s+(\w+)\s*\[\s*\]\s*=\s*\{").unwrap());
static INIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[\t ]*(?:extern\s+[" C]+\s*)?(?:static\s+)?napi_value\s+\w+\s*\(\s*napi_env\s+\w+\s*,\s*napi_value\s+\w+\s*\)\s*\{"#).unwrap()
});
static MODULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\.nm_modname\s*=\s*"([\w.-]+)""#).unwrap());
static LIBRARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\badd_library\s*\(\s*"?([\w.-]+)"?\s+SHARED\b"#).unwrap());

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
    napi_property_descriptor properties[] = {{
    }};
    napi_define_properties(env, exports, sizeof(properties) / sizeof(properties[0]), properties);
    return exports;
}}

static napi_module registration = {{1, 0, nullptr, Init, "{name}", nullptr, {{0}}}};
extern "C" __attribute__((constructor)) void RegisterModule() {{
    napi_module_register(&registration);
}}
"#
    )
}
fn implementation(src: &str, names: &[String]) -> CoreResult<(String, TextPosition)> {
    let code = mask(src, true);
    let mut arrays = ARRAY.captures_iter(&code);
    let array = arrays
        .next()
        .ok_or_else(|| invalid("expected a descriptor array"))?;
    if arrays.next().is_some() {
        return Err(invalid("multiple descriptor arrays"));
    }
    let head = array.get(0).unwrap();
    let start = INIT
        .find_iter(&code[..head.start()])
        .last()
        .ok_or_else(|| invalid("no module initializer before the registration table"))?
        .start();
    let mut depth = 1;
    let end = code[head.end()..]
        .bytes()
        .position(|b| {
            match b {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map(|n| n + head.end())
        .ok_or_else(|| invalid("unclosed descriptor array"))?;
    let nl = eol(src);
    let mut functions = String::new();
    let mut descriptors = String::new();
    let mut first = 0;
    for name in names {
        if !name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()) {
            return Err(invalid("invalid callback name"));
        }
        let callback = format!("NAPI_Global_{name}");
        if code
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| word == callback.as_str())
        {
            return Err(invalid("callback name is already in use"));
        }
        functions.push_str(&format!(
            "static napi_value {callback}(napi_env env, napi_callback_info info) {{{nl}    "
        ));
        if first == 0 {
            first = functions.len()
        }
        functions.push_str(&format!("(void)info;{nl}    napi_value result = nullptr;{nl}    napi_get_undefined(env, &result);{nl}    return result;{nl}}}{nl}{nl}"));
        descriptors.push_str(&format!("{nl}        {{\"{name}\", nullptr, {callback}, nullptr, nullptr, nullptr, napi_default, nullptr}},"));
    }
    let mut out = src.to_string();
    // Replace only a literal property count for this array. Existing sizeof expressions stay intact.
    let count = Regex::new(&format!(
        r"\bnapi_define_properties\s*\([^,]+,[^,]+,\s*(\d+)\s*,\s*{}\s*\)",
        &array[1]
    ))
    .unwrap();
    if let Some(c) = count.captures(&code[end..]) {
        let token = c.get(1).unwrap();
        let size = token
            .as_str()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_add(names.len()))
            .ok_or_else(|| invalid("invalid descriptor count"))?;
        out.replace_range(end + token.start()..end + token.end(), &size.to_string());
    }
    let body = &code[head.end()..end];
    let insert = head.end() + body.trim_end().len();
    if !body.trim().is_empty() && !body.trim_end().ends_with(',') {
        descriptors.insert(0, ',')
    }
    if !src[insert..end].contains('\n') {
        descriptors.push_str(nl);
        descriptors.push_str("    ");
    }
    out.insert_str(insert, &descriptors);
    out.insert_str(start, &functions);
    let pos = cursor(&out, start + first);
    Ok((out, pos))
}

fn declaration(src: &str, names: &[String]) -> (String, TextPosition) {
    let mut out = src.to_owned();
    let nl = eol(src);
    if !src.is_empty() && !src.ends_with('\n') {
        out.push_str(nl)
    }
    let pos = cursor(&out, out.len());
    for name in names {
        out.push_str(&format!(
            "export const {name}: (...args: Object[]) => Object | undefined;{nl}"
        ));
    }
    (out, pos)
}

struct Pair {
    path: PathBuf,
    cpp: String,
    types: PathBuf,
    ts: String,
    module: String,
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
        cur.push(name);
        if cur.is_symlink() {
            return Err(invalid("refusing to edit through a symlink"));
        }
    }
    Ok(())
}
impl Pair {
    fn load(
        root: &Path,
        file: Option<&Path>,
        buffers: &BTreeMap<PathBuf, String>,
    ) -> CoreResult<Option<Self>> {
        let path = if let Some(path) = file.filter(|p| !p.ends_with("index.d.ts")) {
            path.to_owned()
        } else {
            let primary = root.join("napi_init.cpp");
            if primary.is_file() {
                primary
            } else {
                let mut found =
                    tools::discover(root, false, |s| s.ends_with(".cpp") || s.ends_with(".cc"))
                        .into_iter()
                        .filter(|p| {
                            read(p, buffers).is_ok_and(|s| s.contains("napi_property_descriptor"))
                        });
                let first = found.next();
                if found.next().is_some() {
                    return Err(invalid("choose a registration file"));
                }
                first.unwrap_or(primary)
            }
        };
        safe(root, &path)?;
        let cpp = read(&path, buffers)?;
        let cmake = read(&root.join("CMakeLists.txt"), buffers)?;
        let mut module = MODULE
            .captures(&mask(&cpp, false))
            .map(|c| c[1].to_string())
            .or_else(|| LIBRARY.captures(&cmake).map(|c| c[1].to_string()));
        let declared = tools::discover(&root.join("types"), false, |n| n == "index.d.ts");
        if module.is_none() && declared.len() == 1 {
            module = declared[0]
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("lib"))
                .map(str::to_owned);
        }
        let Some(module) = module.filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        }) else {
            return Ok(None);
        };
        let types = root
            .join("types")
            .join(format!("lib{module}"))
            .join("index.d.ts");
        if file.is_some_and(|p| p.ends_with("index.d.ts") && p != types) {
            return Ok(None);
        }
        safe(root, &types)?;
        let ts = read(&types, buffers)?;
        Ok(Some(Self {
            path,
            cpp,
            types,
            ts,
            module,
        }))
    }
    fn edit(&self, native: bool, at: Option<TextPosition>) -> CoreResult<Option<BindingEdit>> {
        let (source, entries, target, defined, file) = if native {
            (
                &self.ts,
                declarations(&self.ts),
                &self.cpp,
                cpp(&self.cpp),
                &self.path,
            )
        } else {
            (
                &self.cpp,
                cpp(&self.cpp),
                &self.ts,
                declarations(&self.ts),
                &self.types,
            )
        };
        let mut known: BTreeSet<_> = defined.into_iter().map(|e| e.name).collect();
        let selected = |e: &Export| {
            at.is_none_or(|pos| {
                [&e.span, e.definition.as_ref().unwrap_or(&e.span)]
                    .into_iter()
                    .any(|span| {
                        let first = cursor(source, span.start);
                        let last = cursor(source, span.end);
                        first.line == pos.line && (first.column..=last.column).contains(&pos.column)
                    })
            })
        };
        let names = entries
            .iter()
            .filter(|e| selected(e) && known.insert(e.name.clone()))
            .map(|e| e.name.clone())
            .collect::<Vec<_>>();
        if names.is_empty() {
            return Ok(None);
        }
        let (after, cursor) = if native {
            let stub;
            let body = if target.is_empty() {
                stub = empty_module(&self.module);
                &stub
            } else {
                target
            };
            implementation(body, &names)?
        } else {
            declaration(target, &names)
        };
        Ok(Some(BindingEdit {
            file: file.clone(),
            before: target.clone(),
            after,
            cursor,
        }))
    }
}
pub(super) fn suggest(
    file: &Path,
    text: &str,
    at: TextPosition,
    buffers: &BTreeMap<PathBuf, String>,
) -> CoreResult<Option<BindingEdit>> {
    let native = file.ends_with("index.d.ts");
    if !native && !text.contains("napi_property_descriptor") {
        return Ok(None);
    }
    let Some(root) = file
        .ancestors()
        .skip(1)
        .take(5)
        .find(|p| p.join("CMakeLists.txt").is_file())
    else {
        return Ok(None);
    };
    let Some(mut pair) = Pair::load(root, Some(file), buffers)? else {
        return Ok(None);
    };
    if native {
        pair.ts = text.to_owned()
    } else {
        pair.cpp = text.to_owned()
    }
    Ok(pair.edit(native, Some(at))?.filter(|e| e.file.is_file()))
}
pub(super) fn generate(job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
    let Some(pair) = Pair::load(job.root, None, &BTreeMap::new())? else {
        return Err(invalid("expected one native library"));
    };
    let edits = [pair.edit(true, None)?, pair.edit(false, None)?];
    let mut report = LanguageBuildReport::default();
    for edit in edits.into_iter().flatten() {
        if job.cancel.load(Ordering::Acquire) {
            return Err(tools::failure("cancelled"));
        }
        let dir = edit.file.parent().unwrap();
        fs::create_dir_all(dir).map_err(tools::failure)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(tools::failure)?;
        tmp.write_all(edit.after.as_bytes())
            .map_err(tools::failure)?;
        if read(&edit.file, &BTreeMap::new())? != edit.before {
            return Err(invalid("source changed during generation"));
        }
        if let Ok(meta) = edit.file.metadata() {
            tmp.as_file()
                .set_permissions(meta.permissions())
                .map_err(tools::failure)?;
        }
        tmp.persist(&edit.file).map_err(tools::failure)?;
        (job.output)(edit.file.display().to_string());
        report.artifacts.push(edit.file);
    }
    report.success = true;
    Ok(report)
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
