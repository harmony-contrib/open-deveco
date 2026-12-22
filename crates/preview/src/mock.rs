//! Hvigor owns module binding. Validate the project mock map before
//! compilation, then check the map used by the actual SDK runtime.
use crate::{project::Project, protocol::invalid};
use open_deveco_core::path::canonicalize_clean;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

fn inside(module: &Path, path: &Path) -> io::Result<()> {
    if !path.starts_with(module) || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(invalid("mock path outside preview module"));
    }
    for parent in path.ancestors().take_while(|p| *p != module) {
        if parent.is_symlink() {
            return Err(invalid("unexpected mock symlink"));
        }
    }
    Ok(())
}
fn config(module: &Path) -> io::Result<(PathBuf, String, Value)> {
    let path = module.join("src/mock/mock-config.json5");
    inside(module, &path)?;
    let text = if path.try_exists()? {
        fs::read_to_string(&path)?
    } else {
        "{}\n".to_string()
    };
    let data: Value = json5::from_str(&text).map_err(invalid)?;
    if !data.is_object() {
        return Err(invalid("expected an object in mock-config.json5"));
    }
    Ok((path, text, data))
}
type Mocks = BTreeMap<String, String>;
pub(super) fn check(p: &Project) -> io::Result<Mocks> {
    if p.lite() {
        return Ok(Mocks::new());
    }
    let (_, _, data) = config(&p.module)?;
    let mut result = Mocks::new();
    for (name, entry) in data.as_object().unwrap() {
        let path = entry["source"]
            .as_str()
            .ok_or_else(|| invalid(format!("missing mock source: {name}")))?;
        let file = p.module.join(path);
        inside(&p.module, &file)?;
        if !file.is_file() {
            return Err(invalid(format!("missing mock: {}", file.display())));
        }
        result.insert(name.clone(), path.into());
    }
    Ok(result)
}
pub(super) fn verify(project: &Project, mocks: &Mocks) -> io::Result<()> {
    let Some(stage) = &project.stage else {
        return Ok(());
    };
    let path = stage.res.join("mock-config.json");
    inside(&project.module, &path)?;
    let mut map: Value = serde_json::from_slice(
        &fs::read(&path).map_err(|e| invalid(format!("{}: {e}", path.display())))?,
    )
    .map_err(invalid)?;
    if mocks.keys().any(|k| k.starts_with("@kit.")) {
        let original = map.clone();
        let bindings = map
            .as_object_mut()
            .ok_or_else(|| invalid("invalid SDK mock map"))?;
        let compiled = stage.cache(&project.module).join(
            project
                .module
                .strip_prefix(&project.root)
                .map_err(invalid)?,
        );
        inside(&project.module, &compiled)?;
        for (name, source) in kit_bindings(&project.module, &compiled, mocks)? {
            let resource = format!("@bundle:{}/{}/{}", stage.bundle, project.name, source);
            bindings
                .entry(name)
                .or_insert_with(|| json!({"source":resource}));
        }
        if map != original {
            // Only replace the generated runtime copy. Keep the source map
            // and compiler's incremental cache intact.
            replace_file(&path, &serde_json::to_string(&map).map_err(invalid)?)?;
        }
    }
    if map.as_object().is_none_or(|o| o.is_empty()) {
        return Err(invalid(format!(
            "no mock bindings emitted for {}",
            mocks.keys().cloned().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(())
}

fn import_pattern() -> Regex {
    // Consume comments and template literals first, so example imports
    // inside them never create files. A library can have several imports.
    Regex::new(
        r#"(?ms)//[^\n]*|/\*.*?\*/|\x60(?:\\.|[^\x60\\])*\x60|^[ \t]*import\s+([\w\s{},*]+?)\s+from\s+['"]([@\w:./-]+)['"]"#,
    ).unwrap()
}

fn imports<'a>(re: &Regex, text: &'a str) -> BTreeMap<&'a str, &'a str> {
    let mut bindings = BTreeMap::new();
    for m in re.captures_iter(text) {
        if let (Some(clause), Some(name)) = (m.get(1), m.get(2)) {
            for item in clause.as_str().split(',') {
                let binding = item.trim().trim_matches(['{', '}']).trim();
                if !binding.starts_with("type ")
                    && let Some(local) = binding.split_whitespace().last()
                {
                    bindings.insert(local, name.as_str());
                }
            }
        }
    }
    bindings
}

// The SDK expands a Kit facade into the actual runtime modules. Match
// imported local names before/after that lowering, including aliases, so
// no API catalog or platform-specific package list is needed in the IDE.
fn kit_bindings(module: &Path, compiled: &Path, mocks: &Mocks) -> io::Result<Mocks> {
    let mut bindings = Mocks::new();
    let re = import_pattern();
    let pages = compiled.join("src/main/ets");
    inside(module, &pages)?;
    if !pages.try_exists()? {
        return Ok(bindings);
    }
    for file in walkdir::WalkDir::new(pages) {
        let file = file.map_err(invalid)?;
        if !file.file_type().is_file() || file.path().extension().is_none_or(|ext| ext != "ts") {
            continue;
        }
        let source = module.join(file.path().strip_prefix(compiled).map_err(invalid)?);
        let ark = source.with_extension("ets");
        let source = if ark.try_exists()? { ark } else { source };
        inside(module, &source)?;
        if !source.is_file() {
            continue;
        }
        let page = fs::read_to_string(source)?;
        if !page.contains("@kit.") {
            continue;
        }
        let generated = fs::read_to_string(file.path())?;
        let runtime = imports(&re, &generated);
        for (local, kit) in imports(&re, &page) {
            if !kit.starts_with("@kit.") {
                continue;
            }
            let (Some(mock), Some(&key)) = (mocks.get(kit), runtime.get(local)) else {
                continue;
            };
            if !key.starts_with("@ohos:")
                && !key.starts_with("@hms:")
                && !key.starts_with("@native:")
            {
                continue;
            }
            let target = Path::new(mock).with_extension("");
            let target = target
                .components()
                .filter_map(|item| match item {
                    Component::Normal(value) => value.to_str(),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if bindings
                .insert(key.into(), target.clone())
                .is_some_and(|old| old != target)
            {
                return Err(invalid(format!("ambiguous Kit mock for {key}")));
            }
        }
    }
    Ok(bindings)
}

fn stub(module: &Path, library: &str, clauses: &[&str], source: &str) -> String {
    let mut names = std::collections::BTreeSet::new();
    let identifier = Regex::new(r"^[a-zA-Z_][a-zA-Z0-9_]*$").unwrap();
    for clause in clauses {
        if let Some((_, named)) = clause.split_once('{') {
            for item in named.trim_end_matches('}').split(',') {
                if let Some(name) = item
                    .split_whitespace()
                    .next()
                    .filter(|v| identifier.is_match(v))
                {
                    if name == "type" {
                        continue;
                    }
                    names.insert(name.to_owned());
                    // Kit symbols normally become default imports of their
                    // underlying runtime modules. Include calls on their aliases.
                    if library.starts_with('@')
                        && let Some(local) = item
                            .split_whitespace()
                            .last()
                            .filter(|s| identifier.is_match(s))
                    {
                        let uses = Regex::new(&format!(r"\b{local}\s*\.\s*(\w+)\s*\(")).unwrap();
                        for cap in uses.captures_iter(source) {
                            names.insert(cap[1].to_owned());
                        }
                    }
                }
            }
        }
        let alias = clause
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches("* as ");
        if identifier.is_match(alias) {
            let uses = Regex::new(&format!(r"\b{alias}\s*\.\s*(\w+)\s*\(")).unwrap();
            for cap in uses.captures_iter(source) {
                names.insert(cap[1].to_owned());
            }
        }
    }
    let declaration = module
        .join("src/main/cpp/types")
        .join(library.trim_end_matches(".so"))
        .join("index.d.ts");
    let dts = if inside(module, &declaration).is_ok() {
        fs::read_to_string(declaration).unwrap_or_default()
    } else {
        String::new()
    };
    let mut exports = String::new();
    let mut methods = String::new();
    for name in names {
        let sig = Regex::new(&format!(
            r"\b{name}\s*:?\s*\(([^()]*)\)\s*(?:=>|:)\s*(string|boolean|number|void)\b"
        ))
        .unwrap();
        let cap = sig.captures(&dts);
        let output = cap.as_ref().map(|c| &c[2]).unwrap_or("number");
        let params = cap.as_ref().map(|c| &c[1]).unwrap_or("...args: number[]");
        let body = match output {
            "string" => "return ''",
            "boolean" => "return false",
            "void" => "",
            _ => "return 0",
        };
        let definition = format!("{name}({params}): {output} {{ {body} }}\n");
        exports.push_str(&format!("export function {definition}"));
        methods.push_str(&format!("  {definition}"));
    }
    format!("{exports}\nclass PreviewMock {{\n{methods}}}\n\nexport default new PreviewMock()\n")
}

fn write_new(file: &Path, content: &str) -> io::Result<()> {
    let mut f = fs::File::create_new(file)?;
    if let Err(e) = f.write_all(content.as_bytes()) {
        let _ = fs::remove_file(file);
        return Err(e);
    }
    Ok(())
}
fn replace_file(path: &Path, data: &str) -> io::Result<()> {
    let temp = path.with_file_name(format!(".ode-{:x}.tmp", getrandom::u64().map_err(invalid)?));
    write_new(&temp, data)?;
    if let Err(err) = fs::rename(&temp, path) {
        if let Err(cleanup) = fs::remove_file(temp) {
            log::warn!("Mock cleanup: {cleanup}");
        }
        return Err(err);
    }
    Ok(())
}

// Follow only relative module imports reachable from the selected page.
// Never scan unrelated pages, installed libraries or generated build folders.
fn source_graph(module: &Path, entry: &Path, imports: &Regex) -> io::Result<String> {
    let mut visited = std::collections::BTreeSet::new();
    let mut pending = vec![entry.to_owned()];
    let mut source = String::new();
    let base = module.join("src/main");
    while let Some(path) = pending.pop() {
        if !visited.insert(path.clone()) {
            continue;
        }
        inside(module, &path)?;
        if visited.len() > 512 || source.len() as u64 + fs::metadata(&path)?.len() > 8 * 1024 * 1024
        {
            return Err(invalid("preview mock import graph exceeds limits"));
        }
        let text = fs::read_to_string(&path)?;
        for m in imports.captures_iter(&text) {
            let Some(name) = m
                .get(2)
                .map(|m| m.as_str())
                .filter(|name| name.starts_with("./") || name.starts_with("../"))
            else {
                continue;
            };
            let local = path
                .parent()
                .ok_or_else(|| invalid("missing import directory"))?
                .join(name);
            for candidate in [
                local.clone(),
                local.with_extension("ets"),
                local.with_extension("ts"),
                local.join("Index.ets"),
                local.join("index.ts"),
            ] {
                if candidate
                    .extension()
                    .is_some_and(|ext| ext == "ets" || ext == "ts")
                    && candidate.is_file()
                {
                    let real = canonicalize_clean(&candidate)?;
                    if real.starts_with(&base) {
                        pending.push(real);
                    }
                    break;
                }
            }
        }
        source.push_str(&text);
        source.push('\n');
    }
    Ok(source)
}

pub(super) fn create(root: &Path, entry: &Path) -> io::Result<PathBuf> {
    let root = canonicalize_clean(root)?;
    let entry = canonicalize_clean(entry)?;
    let module = entry
        .ancestors()
        .take_while(|d| d.starts_with(&root))
        .find(|p| p.join("src/main/module.json5").is_file())
        .ok_or_else(|| invalid("no Stage module for preview"))?;
    let (path, text, current) = config(module)?;
    let imports = import_pattern();
    let source = source_graph(module, &entry, &imports)?;
    let supported = Regex::new(r"^(?:lib[\w.-]+\.so|@(?:ohos|kit)\.[A-Za-z_][\w.]*)$").unwrap();
    let mut libraries = std::collections::BTreeMap::new();
    for m in imports.captures_iter(&source) {
        if let (Some(clause), Some(name)) = (m.get(1), m.get(2)) {
            if !supported.is_match(name.as_str()) || clause.as_str().trim().starts_with("type ") {
                continue;
            }
            libraries
                .entry(name.as_str())
                .or_insert_with(Vec::new)
                .push(clause.as_str().trim());
        }
    }
    if libraries.is_empty() {
        return Err(invalid("no Native, @ohos or @kit imports in this page"));
    }
    let mut next = current.clone();
    let mut files = vec![];
    for (name, clauses) in libraries {
        let relative = format!("src/mock/{}.mock.ets", name.trim_end_matches(".so"));
        let stub_path = module.join(&relative);
        if let Some(mapping) = current.get(name) {
            let source = mapping["source"]
                .as_str()
                .ok_or_else(|| invalid(format!("missing mock source: {name}")))?;
            let mapped = module.join(source);
            inside(module, &mapped)?;
            if mapped.is_file() {
                continue;
            }
            // Only regenerate our conventional stub. A custom mapping is
            // user-owned and must never choose a new file for us to write.
            if mapped != stub_path {
                return Err(invalid(format!("missing mock: {}", mapped.display())));
            }
        } else {
            next[name] = json!({"source":relative});
        }
        inside(module, &stub_path)?;
        if !stub_path.try_exists()? {
            files.push((stub_path, stub(module, name, &clauses, &source)));
        } else if !stub_path.is_file() {
            return Err(invalid(format!("invalid mock: {}", stub_path.display())));
        }
    }
    if current == next && files.is_empty() {
        return Ok(path);
    }
    let data = (current != next)
        .then(|| open_deveco_json5_edit::patch(&text, &current, &next))
        .transpose()
        .map_err(invalid)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let mut created = vec![];
    let result = (|| {
        for (file, content) in files {
            write_new(&file, &content)?;
            created.push(file);
        }
        if let Some(data) = &data
            && !path.try_exists()?
        {
            return write_new(&path, data);
        }
        if fs::read_to_string(&path)? != text {
            return Err(invalid("mock configuration changed"));
        }
        if let Some(data) = data {
            replace_file(&path, &data)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for file in created {
            if let Err(err) = fs::remove_file(file) {
                log::warn!("Mock cleanup: {err}");
            }
        }
        return Err(e);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_relative_imports_once_and_generates_kit_and_system_stubs() {
        let tmp = tempfile::tempdir().unwrap();
        let module = tmp.path();
        let pages = module.join("src/main/ets/pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(module.join("src/main/module.json5"), "{}").unwrap();
        let page = pages.join("Page.ets");
        fs::write(&page, "import { helper } from '../Helper'\nimport { promptAction as popup } from '@kit.ArkUI'\npopup.showToast({message: 'OK'})").unwrap();
        fs::write(pages.join("../Helper.ets"), "import { page } from './pages/Page'\nimport wifi from '@ohos.wifi'\nwifi.isWifiActive()").unwrap();
        fs::write(pages.join("Unused.ets"), "import audio from '@ohos.audio'").unwrap();
        let path = create(module, &page).unwrap();
        let map = fs::read_to_string(path).unwrap();
        assert!(
            map.contains("@kit.ArkUI")
                && map.contains("@ohos.wifi")
                && !map.contains("@ohos.audio")
        );
        let dir = module.join("src/mock");
        assert!(
            fs::read_to_string(dir.join("@kit.ArkUI.mock.ets"))
                .unwrap()
                .contains("showToast(")
        );
        assert!(
            fs::read_to_string(dir.join("@ohos.wifi.mock.ets"))
                .unwrap()
                .contains("isWifiActive(")
        );
    }

    #[test]
    fn kit_aliases_bind_only_modules_imported_by_the_page() {
        let tmp = tempfile::tempdir().unwrap();
        let module = tmp.path();
        let compiled = module.join(".preview/compiled/entry");
        for dir in [module.to_owned(), compiled.clone()] {
            fs::create_dir_all(dir.join("src/main/ets")).unwrap();
        }
        fs::write(module.join("src/main/ets/Page.ets"), "import { deviceInfo as info,\n battery } from '@kit.BasicServicesKit'\nimport other from '@ohos.other'").unwrap();
        fs::write(compiled.join("src/main/ets/Page.ts"), "import info from '@ohos:deviceInfo';\nimport battery from '@ohos:battery';\nimport other from '@ohos:other';").unwrap();
        let mocks = Mocks::from([(
            "@kit.BasicServicesKit".into(),
            "./src/mock/kit.mock.ets".into(),
        )]);
        let result = kit_bindings(module, &compiled, &mocks).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result["@ohos:deviceInfo"], "src/mock/kit.mock");
        assert_eq!(result["@ohos:battery"], "src/mock/kit.mock");
    }

    #[test]
    fn regenerate_missing_default_stub_without_rewriting_custom_mappings() {
        let tmp = tempfile::tempdir().unwrap();
        let module = tmp.path();
        fs::create_dir_all(module.join("src/main")).unwrap();
        fs::create_dir_all(module.join("src/mock")).unwrap();
        fs::write(module.join("src/main/module.json5"), "{}").unwrap();
        let file = module.join("src/main/Page.ets");
        fs::write(&file, "import { sum } from 'libentry.so'").unwrap();
        let mapping = module.join("src/mock/mock-config.json5");
        let stub = module.join("src/mock/libentry.mock.ets");
        let original =
            "{ // keep\n 'libentry.so': {source:'src/mock/libentry.mock.ets', extra:true}}";
        fs::write(&mapping, original).unwrap();
        let written = create(module, &file).unwrap();
        let workspace = open_deveco_core::path::normalize_workspace_path(module);
        assert_eq!(written, workspace.join("src/mock/mock-config.json5"));
        assert!(fs::read_to_string(&stub).unwrap().contains("function sum"));
        assert_eq!(fs::read_to_string(&mapping).unwrap(), original);

        fs::remove_file(&stub).unwrap();
        let custom = original.replace("libentry.mock.ets", "handmade.ets");
        fs::write(&mapping, &custom).unwrap();
        let handmade = module.join("src/mock/handmade.ets");
        assert!(create(module, &file).is_err());
        assert!(!stub.exists() && !handmade.exists());
        fs::write(&handmade, "custom").unwrap();
        create(module, &file).unwrap();
        assert_eq!(fs::read_to_string(handmade).unwrap(), "custom");
        assert!(!stub.exists());
        assert_eq!(fs::read_to_string(mapping).unwrap(), custom);
    }

    #[test]
    fn native_stubs_preserve_existing_user_mocks_and_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let module = tmp.path();
        fs::create_dir_all(module.join("src/main")).unwrap();
        fs::create_dir_all(module.join("src/mock")).unwrap();
        fs::write(module.join("src/main/module.json5"), "{}").unwrap();
        let file = module.join("src/main/Page.ets");
        fs::write(
            &file,
            "/*\nimport hidden from 'libhidden.so'\n*/\n\
           import add from 'libentry.so'\nimport { sub } from 'libentry.so'\n\
           import { say as text } from 'libgreet.so'\nadd.sum(1,2)",
        )
        .unwrap();
        let path = module.join("src/mock/mock-config.json5");
        fs::write(&path, "{ // keep\n '@kit.Ui':{source:'src/mock/x.ets'}}").unwrap();
        create(module, &file).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert!(data.contains("// keep") && data.contains("@kit.Ui"));
        assert!(
            fs::read_to_string(module.join("src/mock/libgreet.mock.ets"))
                .unwrap()
                .contains("function say")
        );
        let stub = module.join("src/mock/libentry.mock.ets");
        assert!(!data.contains("libhidden.so"));
        let generated = fs::read_to_string(&stub).unwrap();
        assert!(generated.contains("sum(") && generated.contains("sub("));
        fs::write(&stub, "custom").unwrap();
        create(module, &file).unwrap();
        assert_eq!(fs::read_to_string(stub).unwrap(), "custom");
    }
}
