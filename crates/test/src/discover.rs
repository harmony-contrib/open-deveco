use crate::{failure, invalid};
use open_deveco_core::{CoreResult, ProjectInfo, TestCase, TestKind, TestSuite};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tree_sitter::{Node, Parser};

fn sources(dir: &Path, files: &mut Vec<PathBuf>) -> CoreResult<()> {
    let mut stack = vec![dir.to_owned()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(folder).map_err(failure)? {
            let entry = entry.map_err(failure)?;
            let ty = entry.file_type().map_err(failure)?;
            if ty.is_dir() {
                stack.push(entry.path())
            } else if ty.is_file() && entry.file_name().to_string_lossy().ends_with(".test.ets") {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(())
}

fn call<'a>(node: Node<'_>, src: &'a [u8]) -> Option<(&'a str, String)> {
    if node.kind() != "call_expression" {
        return None;
    }
    let name = node.child_by_field_name("function")?.utf8_text(src).ok()?;
    if !matches!(name, "it" | "describe") {
        return None;
    }
    let args = node.child_by_field_name("arguments")?;
    let first = args
        .named_children(&mut args.walk())
        .find(|n| n.kind() != "comment")?;
    let literal = first.utf8_text(src).ok()?;
    let value = match first.kind() {
        "string" => json5::from_str::<String>(literal).ok()?,
        "template_string" if !literal.contains("${") => {
            literal.strip_prefix('`')?.strip_suffix('`')?.to_owned()
        }
        _ => return None,
    };
    (!value.trim().is_empty()).then_some((name, value))
}

pub(crate) fn discover(project: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_arkts::LANGUAGE.into())
        .map_err(failure)?;
    let mut suites = Vec::<TestSuite>::new();
    let root = project.root.canonicalize().map_err(failure)?;
    for module in &project.modules {
        for (source, kind) in [
            ("test", TestKind::LocalTest),
            ("ohosTest", TestKind::OhosInstrumentTest),
        ] {
            let dir = module.root.join("src").join(source);
            if !dir.try_exists().map_err(failure)? {
                continue;
            }
            let dir = dir.canonicalize().map_err(failure)?;
            if !dir.starts_with(&root) {
                return Err(invalid("Test sources outside workspace"));
            }
            let mut files = vec![];
            sources(&dir, &mut files)?;
            for file in files {
                let src = fs::read(&file).map_err(failure)?;
                let tree = parser
                    .parse(&src, None)
                    .ok_or_else(|| invalid("Cannot parse test source"))?;
                let mut stack = vec![(tree.root_node(), None::<usize>)];
                while let Some((node, mut owner)) = stack.pop() {
                    let line = node.start_position().row as u32 + 1;
                    if let Some((name, title)) = call(node, &src) {
                        if name == "describe" {
                            owner = Some(suites.len());
                            suites.push(TestSuite {
                                module: module.name.clone(),
                                kind,
                                file: file.strip_prefix(&root).map_err(failure)?.into(),
                                name: title,
                                line,
                                cases: vec![],
                            });
                        } else if let Some(i) = owner {
                            suites[i].cases.push(TestCase { name: title, line });
                        }
                    }
                    for idx in (0..node.named_child_count()).rev() {
                        if let Some(child) = node.named_child(idx as _) {
                            stack.push((child, owner));
                        }
                    }
                }
            }
        }
    }
    Ok(suites)
}
