use crate::{CppNdkManager, OUT, configure, source_lists, tools};
use open_deveco_core::{
    CoreError, CoreResult, FileEdit, LanguageBuildReport, LanguageBuildRequest, TextEdit,
    TextPosition, TextRange, WorkspaceEdit,
    cpp::{CMakeTarget, CppAssistant, CppClassTemplate, FileKind},
};
use std::{
    fs::{self, File},
    io::Write,
    path::{Component, Path, PathBuf},
};

fn invalid(s: &str) -> CoreError {
    CoreError::InvalidInput(s.into())
}

fn identifier(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && !"alignas alignof and and_eq asm auto bitand bitor bool break case catch char char8_t char16_t char32_t class compl concept const consteval constexpr constinit const_cast continue co_await co_return co_yield decltype default delete do double dynamic_cast else enum explicit export extern false float for friend goto if inline int long mutable namespace new noexcept not not_eq nullptr operator or or_eq private protected public register reinterpret_cast requires return short signed sizeof static static_assert static_cast struct switch template this thread_local throw true try typedef typeid typename union unsigned using virtual void volatile wchar_t while xor xor_eq".split_ascii_whitespace().any(|word| word == name)
}

fn render(t: &CppClassTemplate) -> CoreResult<Vec<(PathBuf, String)>> {
    let name = &t.name;
    if !identifier(name)
        || (!t.namespace.is_empty() && !t.namespace.split("::").all(identifier))
        || !matches!(t.header.as_str(), "h" | "hh" | "hpp" | "hxx")
        || !matches!(t.source.as_str(), "c" | "cc" | "cpp" | "cxx")
        || (t.kind == FileKind::Class && t.source == "c")
    {
        return Err(invalid("invalid C/C++ name or extension"));
    }
    let mut files = Vec::new();
    let header = format!("{name}.{}", t.header);
    if t.kind != FileKind::Source {
        let mut body = String::new();
        for part in t.namespace.split("::").filter(|s| !s.is_empty()) {
            body.push_str(&format!("namespace {part} {{\n"));
        }
        if t.kind == FileKind::Class {
            body.push_str(&format!("class {name} {{\n}};\n"));
        }
        for part in t.namespace.rsplit("::").filter(|s| !s.is_empty()) {
            body.push_str(&format!("}} // namespace {part}\n"));
        }
        let guard = format!(
            "{}_{}",
            t.namespace.replace("::", "_"),
            header.replace('.', "_")
        )
        .trim_start_matches('_')
        .to_ascii_uppercase();
        let content = if t.pragma_once {
            format!("#pragma once\n\n{body}")
        } else {
            format!("#ifndef {guard}\n#define {guard}\n\n{body}\n#endif // {guard}\n")
        };
        files.push((t.directory.join(&header), content));
    }
    if t.kind == FileKind::Source || (t.kind == FileKind::Class && !t.header_only) {
        let content = if t.kind == FileKind::Source {
            String::new()
        } else {
            format!("#include \"{header}\"\n")
        };
        files.push((t.directory.join(format!("{name}.{}", t.source)), content));
    }
    Ok(files)
}

fn directory(root: &Path, path: &Path) -> CoreResult<()> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| invalid("outside workspace"))?;
    let mut current = root.to_owned();
    for component in rel.components() {
        current.push(component);
        if !matches!(component, Component::Normal(_)) || current.is_symlink() {
            return Err(invalid("invalid or linked directory"));
        }
    }
    if !root.is_absolute() || !path.is_dir() {
        return Err(invalid("missing directory"));
    }
    Ok(())
}

fn nearest(root: &Path, dir: &Path) -> CoreResult<Option<(PathBuf, String)>> {
    directory(root, dir)?;
    for base in dir.ancestors().take_while(|p| p.starts_with(root)) {
        let manifest = base.join("CMakeLists.txt");
        if manifest.is_symlink() {
            return Err(invalid("linked CMakeLists.txt"));
        }
        if manifest.is_file() {
            if manifest.metadata().map_err(tools::failure)?.len() > 2_097_152 {
                return Err(invalid("CMakeLists.txt too large"));
            }
            let text = fs::read_to_string(&manifest).map_err(tools::failure)?;
            return Ok(Some((manifest, text)));
        }
    }
    Ok(None)
}

fn relative(manifest: &Path, source: &Path) -> CoreResult<String> {
    let dir = manifest
        .parent()
        .ok_or_else(|| invalid("missing CMake directory"))?;
    let path = source
        .strip_prefix(dir)
        .map_err(|_| invalid("source outside CMake directory"))?;
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(invalid("invalid CMake source path"));
    }
    let path = path
        .to_str()
        .ok_or_else(|| invalid("invalid path encoding"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    if path.is_empty() || path.contains(['"', '$', ';', '\\', '\r', '\n', '\0']) {
        return Err(invalid("invalid CMake source path"));
    }
    Ok(if path.contains([' ', '(', ')', '#', '\t', '[', ']']) {
        format!("\"{path}\"")
    } else {
        path
    })
}

fn new_edit(file: PathBuf, at: TextPosition, new_text: String) -> FileEdit {
    FileEdit {
        file,
        edits: vec![TextEdit {
            range: TextRange { start: at, end: at },
            new_text,
        }],
    }
}

impl CppAssistant for CppNdkManager {
    fn targets(&self, root: &Path, directory: &Path) -> CoreResult<Vec<CMakeTarget>> {
        let Some((manifest, text)) = nearest(root, directory)? else {
            return Ok(Vec::new());
        };
        Ok(source_lists::targets(&text)
            .into_iter()
            .map(|t| CMakeTarget {
                manifest: manifest.clone(),
                name: t.name.into(),
                line: t.line,
            })
            .collect())
    }

    fn create(&self, root: &Path, t: &CppClassTemplate) -> CoreResult<WorkspaceEdit> {
        directory(root, &t.directory)?;
        let mut plan = WorkspaceEdit::default();
        for (path, content) in render(t)? {
            plan.file_edits
                .push(new_edit(path, TextPosition::default(), content));
        }
        let new_count = plan.file_edits.len();
        let mut update = None;
        if !t.targets.is_empty()
            && let Some(source) = plan.file_edits.last()
            && (t.kind == FileKind::Source || (t.kind == FileKind::Class && !t.header_only))
        {
            let (manifest, text) =
                nearest(root, &t.directory)?.ok_or_else(|| invalid("missing CMakeLists.txt"))?;
            let path = relative(&manifest, &source.file)?;
            let targets = source_lists::targets(&text);
            let mut edits = Vec::new();
            for chosen in &t.targets {
                let Some(item) = targets.iter().find(|c| {
                    chosen.manifest == manifest && c.name == chosen.name && c.line == chosen.line
                }) else {
                    return Err(invalid("CMake target changed"));
                };
                if let Some(edit) = item.append(&text, &path) {
                    edits.push(edit);
                }
            }
            edits.sort_by_key(|e| (e.range.start.line, e.range.start.column));
            edits.dedup();
            if !edits.is_empty() {
                let updated = TextEdit::apply_all(&text, &edits)?;
                plan.file_edits.push(FileEdit {
                    file: manifest.clone(),
                    edits,
                });
                update = Some((manifest, text, updated));
            }
        }
        let mut created = Vec::new();
        let result = (|| {
            for file in &plan.file_edits[..new_count] {
                let mut out = File::create_new(&file.file).map_err(tools::failure)?;
                created.push(&file.file);
                out.write_all(file.edits[0].new_text.as_bytes())
                    .map_err(tools::failure)?;
            }
            if let Some((manifest, original, updated)) = update {
                let mut tmp = tempfile::NamedTempFile::new_in(manifest.parent().unwrap())
                    .map_err(tools::failure)?;
                tmp.as_file()
                    .set_permissions(manifest.metadata().map_err(tools::failure)?.permissions())
                    .map_err(tools::failure)?;
                tmp.write_all(updated.as_bytes()).map_err(tools::failure)?;
                if manifest.is_symlink()
                    || fs::read_to_string(&manifest).map_err(tools::failure)? != original
                {
                    return Err(invalid("CMakeLists.txt changed before save"));
                }
                tmp.persist(&manifest).map_err(tools::failure)?;
            }
            Ok(())
        })();
        if let Err(err) = result {
            for path in created {
                if let Err(e) = fs::remove_file(path) {
                    log::error!("C++ creation rollback: {e}");
                }
            }
            return Err(err);
        }
        Ok(plan)
    }

    fn insert_path(
        &self,
        manifest: &Path,
        source: &Path,
        at: TextPosition,
    ) -> CoreResult<WorkspaceEdit> {
        Ok(WorkspaceEdit {
            file_edits: vec![new_edit(manifest.into(), at, relative(manifest, source)?)],
            snapshot: None,
        })
    }

    fn refresh(&self, job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
        let root = job.root;
        let mut cmd = configure(root, job.toolchain)?;
        let mut report = LanguageBuildReport::default();
        report.success = tools::stream(&mut cmd, job, |line| {
            if let Some(d) = tools::located_message(root, line) {
                report.diagnostics.push(d);
            }
        })?;
        if report.success {
            report.artifacts = tools::discover(&root.join(OUT), true, |name| {
                name == "compile_commands.json"
            });
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(root: &Path) -> CppClassTemplate {
        let directory = root.join("view models");
        fs::create_dir(&directory).unwrap();
        CppClassTemplate {
            targets: CppNdkManager.targets(root, &directory).unwrap(),
            directory,
            name: "Point".into(),
            namespace: "view::model".into(),
            source: "cpp".into(),
            header: "h".into(),
            kind: FileKind::Class,
            pragma_once: false,
            header_only: false,
        }
    }

    #[test]
    fn class_adds_quoted_source_only_to_selected_target() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let manifest = root.join("CMakeLists.txt");
        let text = "add_library(alpha SHARED x.cpp)\nadd_library(beta STATIC y.cpp) # keep\n";
        fs::write(&manifest, text).unwrap();
        let mut t = class(root);
        assert_eq!(t.targets.len(), 2);
        t.targets.remove(0);
        let edit = CppNdkManager.create(root, &t).unwrap();
        assert_eq!(edit.file_edits.len(), 3);
        let h = fs::read_to_string(t.directory.join("Point.h")).unwrap();
        assert!(h.starts_with("#ifndef VIEW_MODEL_POINT_H\n#define VIEW_MODEL_POINT_H"));
        assert!(h.contains("namespace view {\nnamespace model {\nclass Point"));
        assert_eq!(
            fs::read_to_string(t.directory.join("Point.cpp")).unwrap(),
            "#include \"Point.h\"\n"
        );
        assert_eq!(
            fs::read_to_string(&manifest).unwrap(),
            text.replace("y.cpp", "y.cpp \"view models/Point.cpp\"")
        );
        assert!(CppNdkManager.create(root, &t).is_err());
        t.kind = FileKind::Source;
        t.source = "c".into();
        t.name = "util".into();
        CppNdkManager.create(root, &t).unwrap();
        assert!(t.directory.join("util.c").exists());
        assert!(!t.directory.join("util.h").exists());
        t.kind = FileKind::Header;
        t.pragma_once = true;
        t.namespace.clear();
        CppNdkManager.create(root, &t).unwrap();
        assert!(
            fs::read_to_string(t.directory.join("util.h"))
                .unwrap()
                .starts_with("#pragma once")
        );
        assert!(!fs::read_to_string(manifest).unwrap().contains("util.h"));
    }

    #[test]
    fn rejects_stale_targets_and_rolls_back_new_header_on_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("CMakeLists.txt");
        fs::write(&path, "add_library(entry SHARED foo.cpp)").unwrap();
        let mut t = class(root);
        let existing = t.directory.join("Point.cpp");
        fs::write(&existing, "user data").unwrap();
        assert!(CppNdkManager.create(root, &t).is_err());
        assert!(!t.directory.join("Point.h").exists());
        assert_eq!(fs::read_to_string(existing).unwrap(), "user data");
        t.name = "../test".into();
        assert!(CppNdkManager.create(root, &t).is_err());
        t.name = "Line".into();
        fs::write(path, "add_library(other SHARED foo.cpp)").unwrap();
        assert!(CppNdkManager.create(root, &t).is_err());
        assert!(!t.directory.join("Line.h").exists());
    }

    #[test]
    fn insert_path_quotes_and_checks_project_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let cmake = root.join("CMakeLists.txt");
        let edit = CppNdkManager
            .insert_path(
                &cmake,
                &root.join("src dir/file.cpp"),
                TextPosition::default(),
            )
            .unwrap();
        assert_eq!(edit.file_edits[0].edits[0].new_text, "\"src dir/file.cpp\"");
        for path in ["../escape.cpp", "$(x).c", "a;b.c"] {
            assert!(
                CppNdkManager
                    .insert_path(&cmake, &root.join(path), TextPosition::default())
                    .is_err()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_writes_through_directory_and_manifest_links() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let t = class(root);
        symlink(outside.path(), root.join("link")).unwrap();
        assert!(CppNdkManager.targets(root, &root.join("link")).is_err());
        let outside_cmake = outside.path().join("CMakeLists.txt");
        fs::write(&outside_cmake, "add_library(entry SHARED x.cpp)").unwrap();
        symlink(outside_cmake, t.directory.join("CMakeLists.txt")).unwrap();
        assert!(CppNdkManager.targets(root, &t.directory).is_err());
    }
}
