//! Hvigor owns module binding. Validate the project mock map before
//! compilation, then check the map used by the actual SDK runtime.
use crate::{project::Project, protocol::invalid};
use regex::Regex;
use serde_json::{Value, json};
use std::{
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
pub(super) fn check(p: &Project) -> io::Result<Vec<String>> {
    if p.lite() {
        return Ok(vec![]);
    }
    let (_, _, data) = config(&p.module)?;
    let mut result = vec![];
    for (name, entry) in data.as_object().unwrap() {
        let path = entry["source"]
            .as_str()
            .ok_or_else(|| invalid(format!("missing mock source: {name}")))?;
        let file = p.module.join(path);
        inside(&p.module, &file)?;
        if !file.is_file() {
            return Err(invalid(format!("missing mock: {}", file.display())));
        }
        result.push(name.clone());
    }
    Ok(result)
}
pub(super) fn verify(project: &Project, mocks: &[String]) -> io::Result<()> {
    let Some(stage) = &project.stage else {
        return Ok(());
    };
    let path = stage.res.join("mock-config.json");
    let map: Value = serde_json::from_slice(
        &fs::read(&path).map_err(|e| invalid(format!("{}: {e}", path.display())))?,
    )
    .map_err(invalid)?;
    if map.as_object().is_none_or(|o| o.is_empty()) {
        return Err(invalid(format!(
            "no mock bindings emitted for {}",
            mocks.join(", ")
        )));
    }
    Ok(())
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
                    names.insert(name.to_owned());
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
pub(super) fn create(root: &Path, entry: &Path) -> io::Result<PathBuf> {
    let root = root.canonicalize()?;
    let entry = entry.canonicalize()?;
    let module = entry
        .ancestors()
        .take_while(|d| d.starts_with(&root))
        .find(|p| p.join("src/main/module.json5").is_file())
        .ok_or_else(|| invalid("no Stage module for preview"))?;
    let (path, text, current) = config(module)?;
    let source = fs::read_to_string(&entry)?;
    // Consume comments and template literals first, so example imports
    // inside them never create files. A library can have several imports.
    let imports = Regex::new(
        r#"(?ms)//[^\n]*|/\*.*?\*/|\x60(?:\\.|[^\x60\\])*\x60|^[ \t]*import\s+([\w\s{},*]+?)\s+from\s+['"](lib[\w.-]+\.so)['"]"#,
    ).unwrap();
    let mut libraries = std::collections::BTreeMap::new();
    for m in imports.captures_iter(&source) {
        if let (Some(clause), Some(name)) = (m.get(1), m.get(2)) {
            libraries
                .entry(name.as_str())
                .or_insert_with(Vec::new)
                .push(clause.as_str().trim());
        }
    }
    if libraries.is_empty() {
        return Err(invalid("no native imports in this page"));
    }
    let mut next = current.clone();
    let mut files = vec![];
    for (name, clauses) in libraries {
        if next.get(name).is_some() {
            continue;
        }
        let relative = format!("src/mock/{}.mock.ets", name.trim_end_matches(".so"));
        let stub_path = module.join(&relative);
        inside(module, &stub_path)?;
        if !stub_path.try_exists()? {
            files.push((stub_path, stub(module, name, &clauses, &source)));
        }
        next[name] = json!({"source":relative});
    }
    if current == next {
        return Ok(path);
    }
    let data = open_deveco_json5_edit::patch(&text, &current, &next).map_err(invalid)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let mut created = vec![];
    let result = (|| {
        for (file, content) in files {
            write_new(&file, &content)?;
            created.push(file);
        }
        if !path.try_exists()? {
            return write_new(&path, &data);
        }
        if fs::read_to_string(&path)? != text {
            return Err(invalid("mock configuration changed"));
        }
        let temp =
            path.with_file_name(format!(".ode-{:x}.tmp", getrandom::u64().map_err(invalid)?));
        write_new(&temp, &data)?;
        created.push(temp.clone());
        fs::rename(temp, &path)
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
