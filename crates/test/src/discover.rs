use crate::{failure, invalid, selection};
use open_deveco_core::{CoreResult, ProjectInfo, TestCase, TestKind, TestSuite};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tree_sitter::Parser;
mod ast;

fn sources(dir: &Path, files: &mut Vec<PathBuf>) -> CoreResult<()> {
    let mut stack = vec![dir.to_owned()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(folder).map_err(failure)? {
            let entry = entry.map_err(failure)?;
            let ty = entry.file_type().map_err(failure)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ty.is_dir()
                && !matches!(
                    &*name,
                    "node_modules" | "oh_modules" | "build" | ".hvigor" | ".test"
                )
            {
                stack.push(entry.path())
            } else if ty.is_file()
                && name.rsplit_once('.').is_some_and(|(stem, ext)| {
                    matches!(ext, "ets" | "ts" | "js") && !stem.ends_with(".d")
                })
            {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    Ok(())
}

fn parse(
    parser: &mut Parser,
    file: &Path,
    module: &str,
    kind: TestKind,
    text: &str,
    suites: &mut Vec<TestSuite>,
) -> CoreResult<()> {
    let conventional = file
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".test") || s.ends_with(".spec"));
    if !conventional && !text.contains("hypium") {
        return Ok(());
    }
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| invalid("Cannot parse test source"))?;
    let bindings = ast::Bindings::read(tree.root_node(), text, conventional);
    if !conventional && !bindings.imported {
        return Ok(());
    }
    let mut stack = vec![(tree.root_node(), None::<usize>)];
    while let Some((node, owner)) = stack.pop() {
        let Some(call) = bindings.call(node) else {
            stack.extend(ast::children(node).rev().map(|child| (child, owner)));
            continue;
        };
        if call.title.is_empty() || call.args.len() < 2 {
            continue;
        }
        let line = node.start_position().row as u32 + 1;
        let parent = owner.map(|i| &suites[i]);
        let skipped = call.name.starts_with('x') || parent.is_some_and(|s| s.skipped);
        if matches!(call.name, "describe" | "xdescribe") {
            let mut parents = vec![];
            if let Some(parent) = parent {
                parents.clone_from(&parent.parents);
                parents.push(parent.name.clone());
            }
            let next = suites.len();
            suites.push(TestSuite {
                module: module.into(),
                kind,
                file: file.into(),
                name: call.title,
                line,
                parents,
                skipped,
                cases: vec![],
            });
            // Don't attribute tests embedded in other arguments, names or
            // arbitrary spec bodies to this describe.
            stack.push((call.args[1], Some(next)));
        } else if let Some(owner) = owner {
            let mut case = TestCase {
                name: call.title,
                line,
                skipped,
                ..Default::default()
            };
            if call.args.len() >= 3 {
                bindings.tags(call.args[1], &mut case);
            }
            suites[owner].cases.push(case);
        }
    }
    Ok(())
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
                let src = fs::read_to_string(&file).map_err(failure)?;
                parse(
                    &mut parser,
                    file.strip_prefix(&root).map_err(failure)?,
                    &module.name,
                    kind,
                    &src,
                    &mut suites,
                )?;
            }
        }
    }
    Ok(suites)
}
