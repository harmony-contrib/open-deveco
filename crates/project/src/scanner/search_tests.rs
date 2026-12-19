use super::*;
use crate::ProjectManager;
use open_deveco_core::{
    ProjectService, ResourceEdit, WorkspaceReplaceRequest as Request,
    WorkspaceSearchOptions as Options,
};
use std::path::PathBuf;

fn fixture() -> (tempfile::TempDir, ProjectManager, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("demo");
    let project = ProjectManager::with_db_path(tmp.path().join("history.db"));
    fs::create_dir_all(root.join("entry/src/main/resources/base/element")).unwrap();
    (tmp, project, root)
}
fn query() -> Options {
    Options {
        query: r"key_(\d+)".into(),
        whole_word: true,
        use_regex: true,
        include_globs: vec!["*.ets".into()],
        exclude_globs: vec!["**/excluded/**".into()],
        ..Default::default()
    }
}

#[test]
fn search_respects_nested_ignores_globs_utf16_and_limits() {
    let (_dir, p, root) = fixture();
    for name in [
        "entry/src/file.ets",
        "excluded/file.ets",
        "entry/src/skip.ets",
        "entry/src/keep.ets",
        "ignored/file.ets",
        "main.ts",
        "build/file.ets",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "notkey_1 Key_2x\r\n🔎中 key_4 and KEY_5").unwrap();
    }
    fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
    fs::write(
        root.join("entry/src/.gitignore"),
        "skip.ets\nk*.ets\n!keep.ets\n",
    )
    .unwrap();
    fs::write(root.join("binary.ets"), b"key_5\0").unwrap();
    let mut opts = query();
    let hits = p.search_workspace(&root, &opts).unwrap();
    assert_eq!(hits.len(), 4);
    assert_eq!(
        (hits[0].relative_path.as_str(), hits[0].line, hits[0].column),
        ("entry/src/file.ets", 2, 5)
    );
    opts.respect_gitignore = false;
    assert_eq!(p.search_workspace(&root, &opts).unwrap().len(), 8);
    opts.case_sensitive = true;
    assert_eq!(p.search_workspace(&root, &opts).unwrap().len(), 4);
    opts.limit = 1;
    assert_eq!(p.search_workspace(&root, &opts).unwrap(), hits[..1]);
    opts.query = "[".into();
    assert!(p.search_workspace(&root, &opts).is_err());
    opts = query();
    opts.include_globs = vec!["[".into()];
    assert!(p.search_workspace(&root, &opts).is_err());
}

#[test]
fn replace_all_rechecks_the_snapshot_and_keeps_rollback_content() {
    let (_dir, p, root) = fixture();
    let a = root.join("one.ets");
    let b = root.join("entry/two.ets");
    let original = "KEY_1 key_2\r\nkey_3\r\n";
    for file in [&a, &b] {
        fs::write(file, original).unwrap()
    }
    let mut req = Request {
        options: query(),
        replacement: "id=$1".into(),
        selection: None,
    };
    req.options.limit = 1;
    let preview = p.preview_workspace_replace(&root, &req).unwrap();
    assert_eq!(preview.occurrences, 6);
    assert_eq!(preview.files[0].after, "id=1 id=2");
    fs::write(&a, format!("{original}other edit")).unwrap();
    assert!(p.replace_workspace_text(&root, &req, &preview).is_err());
    assert_eq!(fs::read_to_string(&b).unwrap(), original);
    fs::write(&a, original).unwrap();
    let report = p.replace_workspace_text(&root, &req, &preview).unwrap();
    assert_eq!(report.replacements, 6);
    for file in &report.changed_files {
        assert_eq!(
            fs::read_to_string(root.join(file)).unwrap(),
            "id=1 id=2\r\nid=3\r\n"
        );
        let history = p.list_local_history(&root, file).unwrap();
        assert_eq!(history[0].content, original);
        p.write_project_file(&root.join(file), &history[0].content)
            .unwrap();
    }
    req.options = Options {
        query: "key_2".into(),
        ..Default::default()
    };
    req.selection = Some(p.search_workspace(&root, &req.options).unwrap().remove(0));
    let preview = p.preview_workspace_replace(&root, &req).unwrap();
    let report = p.replace_workspace_text(&root, &req, &preview).unwrap();
    assert_eq!(report.replacements, 1);
    assert_eq!(fs::read_to_string(&b).unwrap(), "KEY_1 id=$1\r\nkey_3\r\n");
    assert_eq!(fs::read_to_string(&a).unwrap(), original);
}

#[test]
fn history_failure_prevents_any_write() {
    let (_dir, _, root) = fixture();
    let p = ProjectManager::with_db_path(root.clone());
    let file = root.join("one.ets");
    fs::write(&file, "key_1").unwrap();
    let req = Request {
        options: query(),
        replacement: "changed".into(),
        selection: None,
    };
    let preview = p.preview_workspace_replace(&root, &req).unwrap();
    assert!(p.replace_workspace_text(&root, &req, &preview).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "key_1");
}

#[test]
fn resource_edits_preserve_comments_siblings_history_and_qualifiers() {
    let (_dir, p, root) = fixture();
    let directory = root.join("entry/src/main/resources");
    let path = directory.join("base/element/strings.json5");
    let source = "{ // widget\n string: [{name:'hello',value:'Hi', extra:1},], other: true }";
    fs::write(&path, source).unwrap();
    fs::write(root.join("main.ets"), "Text($r('app.string.hello'))").unwrap();
    let mut edit = ResourceEdit {
        directory: directory.clone(),
        qualifier: "base".into(),
        kind: "string".into(),
        name: "hello".into(),
        value: "Hi \"world\"".into(),
        expected: Some("Hi".into()),
    };
    assert_eq!(p.upsert_resource(&root, &edit).unwrap(), path);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        source.replace("'Hi'", r#""Hi \"world\"""#)
    );
    assert!(p.upsert_resource(&root, &edit).is_err());
    assert_eq!(
        p.list_local_history(&root, "entry/src/main/resources/base/element/strings.json5")
            .unwrap()[0]
            .content,
        source
    );
    edit.expected = None;
    for (q, kind, value) in [
        ("zh_CN", "string", "你好"),
        ("en_US", "string", "Hi"),
        ("dark", "color", "#001122"),
        ("tablet", "float", "18fp"),
    ] {
        edit.qualifier = q.into();
        edit.kind = kind.into();
        edit.value = value.into();
        p.upsert_resource(&root, &edit).unwrap();
        assert!(p.upsert_resource(&root, &edit).is_err());
        edit.name = "second".into();
        p.upsert_resource(&root, &edit).unwrap();
        edit.name = "hello".into();
    }
    let cat = p.resource_catalog(&root).unwrap();
    assert!(cat.qualifiers.contains(&"zh_CN".into()));
    assert!(cat.references.contains("$r('app.string.hello')"));
    assert_eq!(p.index_resources(&root).unwrap().len(), 9);
    edit.qualifier = "../escape".into();
    assert!(p.upsert_resource(&root, &edit).is_err());
}

#[test]
fn media_thumbnails_are_bounded_and_confined() {
    let (_dir, p, root) = fixture();
    let media = root.join("entry/src/main/resources/base/media");
    fs::create_dir(&media).unwrap();
    let path = media.join("icon.png");
    image::RgbaImage::new(320, 80).save(&path).unwrap();
    let thumb = p.resource_thumbnail(&root, &path).unwrap();
    assert_eq!(
        (thumb.width, thumb.height, thumb.rgba.len()),
        (160, 40, 160 * 40 * 4)
    );
    let other = root.join("other.png");
    fs::copy(&path, &other).unwrap();
    assert!(p.resource_thumbnail(&root, &other).is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_do_not_escape_search_or_resource_writes() {
    let (dir, p, root) = fixture();
    let outside = dir.path().join("outside.ets");
    fs::write(&outside, "key_1").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link.ets")).unwrap();
    assert!(p.search_workspace(&root, &query()).unwrap().is_empty());
    let directory = root.join("entry/src/main/resources");
    std::os::unix::fs::symlink(dir.path(), directory.join("zh_CN")).unwrap();
    let edit = ResourceEdit {
        directory,
        qualifier: "zh_CN".into(),
        name: "name".into(),
        kind: "string".into(),
        expected: None,
        value: "text".into(),
    };
    assert!(p.upsert_resource(&root, &edit).is_err());
    assert!(!dir.path().join("element").exists());
}

#[test]
fn missing_translation_file_respects_module_boundaries_and_preserves_existing_data() {
    let (_dir, p, root) = fixture();
    let locale = root.join("entry/src/main/resources/en_US");
    fs::create_dir_all(&locale).unwrap();
    let path = locale.join("element/string.json");
    let source = r#"{"string":[{"name":"title","value":"Map","comment":"[TODO]"}]}"#;
    assert!(
        p.create_translation_file(&root, &locale.join("element/color.json"), source)
            .is_err()
    );
    assert!(
        p.create_translation_file(&root, &root.join("element/string.json"), source)
            .is_err()
    );
    p.create_translation_file(&root, &path, source).unwrap();
    assert!(
        p.create_translation_file(&root, &path, &source.replace("title", "other"))
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    fs::rename(&path, locale.join("element/other.json")).unwrap();
    assert!(p.create_translation_file(&root, &path, source).is_err());
    assert!(!path.exists());
}
