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
fn resource_table_lists_qualifiers_and_delete_removes_entry() {
    let (_dir, p, root) = fixture();
    let directory = root.join("entry/src/main/resources");
    for (q, value) in [("zh_CN", "你好"), ("en_US", "Hello")] {
        let edit = ResourceEdit {
            directory: directory.clone(),
            qualifier: q.into(),
            kind: "string".into(),
            name: "greeting".into(),
            expected: None,
            value: value.into(),
        };
        p.upsert_resource(&root, &edit).unwrap();
    }
    let warning = ResourceEdit {
        directory: directory.clone(),
        qualifier: "base".into(),
        kind: "string".into(),
        name: "greeting".into(),
        expected: None,
        value: "Hi".into(),
    };
    p.upsert_resource(&root, &warning).unwrap();
    let table = p.resource_table(&root, &directory, "string").unwrap();
    assert_eq!(table.qualifiers.first().map(String::as_str), Some("base"));
    assert!(table.qualifiers.contains(&"zh_CN".into()));
    assert!(table.qualifiers.contains(&"en_US".into()));
    let row = table.rows.iter().find(|r| r.name == "greeting").unwrap();
    let cell = |q: &str| {
        row.cells
            .iter()
            .find(|c| c.qualifier == q)
            .and_then(|c| c.value.clone())
    };
    assert_eq!(cell("base").as_deref(), Some("Hi"));
    assert_eq!(cell("zh_CN").as_deref(), Some("你好"));
    assert_eq!(cell("en_US").as_deref(), Some("Hello"));

    let delete = open_deveco_core::ResourceDelete {
        directory: directory.clone(),
        qualifier: "en_US".into(),
        kind: "string".into(),
        name: "greeting".into(),
        expected: Some("wrong".into()),
    };
    assert!(p.delete_resource(&root, &delete).is_err());
    let mut delete = delete;
    delete.expected = Some("Hello".into());
    let removed = p.delete_resource(&root, &delete).unwrap();
    assert_eq!(removed, directory.join("en_US/element/string.json"));
    let table = p.resource_table(&root, &directory, "string").unwrap();
    let row = table.rows.iter().find(|r| r.name == "greeting").unwrap();
    assert_eq!(
        row.cells
            .iter()
            .find(|c| c.qualifier == "en_US")
            .and_then(|c| c.value.clone()),
        None
    );
    assert!(p.delete_resource(&root, &delete).is_err());
}

#[test]
fn resource_table_and_edits_support_element_kinds_and_reject_unsupported_categories() {
    let (_dir, p, root) = fixture();
    let directory = root.join("entry/src/main/resources");
    let media = directory.join("base/media");
    let profile = directory.join("base/profile");
    let rawfile = directory.join("rawfile");
    let resfile = directory.join("resfile");
    for folder in [&media, &profile, &rawfile, &resfile] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(profile.join("form.json"), "{}").unwrap();
    fs::write(rawfile.join("notes.txt"), "hi").unwrap();
    fs::write(resfile.join("blob.bin"), "bin").unwrap();

    for (kind, name, value) in [
        ("color", "accent", "#FF007DFF"),
        ("float", "gap", "12vp"),
        ("boolean", "enabled", "true"),
        ("integer", "columns", "3"),
        (
            "plural",
            "apples",
            r#"[{"quantity":"one","value":"%d apple"},{"quantity":"other","value":"%d apples"}]"#,
        ),
    ] {
        let edit = ResourceEdit {
            directory: directory.clone(),
            qualifier: "base".into(),
            kind: kind.into(),
            name: name.into(),
            expected: None,
            value: value.into(),
        };
        p.upsert_resource(&root, &edit).unwrap();
        let table = p.resource_table(&root, &directory, kind).unwrap();
        let row = table.rows.iter().find(|r| r.name == name).unwrap();
        assert!(
            row.cells
                .iter()
                .any(|c| c.qualifier == "base" && c.value.is_some())
        );

        let expected = row
            .cells
            .iter()
            .find(|c| c.qualifier == "base")
            .and_then(|c| c.value.clone());
        p.delete_resource(
            &root,
            &open_deveco_core::ResourceDelete {
                directory: directory.clone(),
                qualifier: "base".into(),
                kind: kind.into(),
                name: name.into(),
                expected,
            },
        )
        .unwrap();
        assert!(
            p.resource_table(&root, &directory, kind)
                .unwrap()
                .rows
                .is_empty()
        );
    }

    for unsupported in ["media", "rawfile", "resfile", "profile", "other", ""] {
        assert!(p.resource_table(&root, &directory, unsupported).is_err());
        assert!(
            p.upsert_resource(
                &root,
                &ResourceEdit {
                    directory: directory.clone(),
                    qualifier: "base".into(),
                    kind: unsupported.into(),
                    name: "item".into(),
                    expected: None,
                    value: "v".into(),
                },
            )
            .is_err()
        );
        assert!(
            p.delete_resource(
                &root,
                &open_deveco_core::ResourceDelete {
                    directory: directory.clone(),
                    qualifier: "base".into(),
                    kind: unsupported.into(),
                    name: "item".into(),
                    expected: None,
                },
            )
            .is_err()
        );
    }

    assert!(
        p.resource_table(&root, &root.join("missing/src/main/resources"), "string")
            .is_err()
    );
}

#[test]
fn media_preview_reads_raster_and_svg_dimensions() {
    let (_dir, p, root) = fixture();
    let media = root.join("entry/src/main/resources/base/media");
    fs::create_dir_all(&media).unwrap();
    let png = media.join("banner.png");
    image::RgbaImage::from_pixel(6, 4, image::Rgba([255, 0, 0, 255]))
        .save(&png)
        .unwrap();
    let preview = p.read_media_preview(&root, &png).unwrap();
    assert_eq!(preview.kind, open_deveco_core::MediaKind::Raster);
    assert_eq!((preview.width, preview.height), (6, 4));
    assert_eq!(preview.rgba.as_ref().unwrap().len(), 6 * 4 * 4);
    assert_eq!(&preview.rgba.as_ref().unwrap()[0..4], &[255, 0, 0, 255]);
    assert!(preview.byte_len > 0);

    let svg = media.join("logo.svg");
    fs::write(
        &svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24"><rect width="48" height="24" fill="#123456"/></svg>"##,
    )
    .unwrap();
    let preview = p.read_media_preview(&root, &svg).unwrap();
    assert_eq!(preview.kind, open_deveco_core::MediaKind::Svg);
    assert_eq!((preview.width, preview.height), (48, 24));
    assert!(preview.svg.unwrap().contains("<svg"));
    // Files outside the workspace are rejected.
    let outside = (_dir.path()).join("outside.png");
    image::RgbaImage::new(2, 2).save(&outside).unwrap();
    assert!(p.read_media_preview(&root, &outside).is_err());
}

#[test]
fn layered_icon_writes_assets_and_manifest() {
    let (_dir, p, root) = fixture();
    let media = root.join("entry/src/main/resources/base/media");
    fs::create_dir_all(&media).unwrap();
    let foreground = root.join("fg.svg");
    fs::write(
        &foreground,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="28" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let request = open_deveco_core::LayeredIconRequest {
        media_dir: media.clone(),
        name: "app_icon_layered_image".into(),
        foreground: foreground.clone(),
        background: None,
        background_color: Some("#00AAFF".into()),
    };
    let result = p.create_layered_icon(&root, &request).unwrap();
    assert_eq!(
        result.config_path,
        media.join("app_icon_layered_image.json")
    );
    let config = fs::read_to_string(&result.config_path).unwrap();
    assert!(config.contains("app_icon_foreground"));
    assert!(config.contains("app_icon_background"));
    assert!(media.join("app_icon_foreground.png").is_file());
    assert!(media.join("app_icon_background.png").is_file());
    assert_eq!(
        p.resource_thumbnail(&root, &result.config_path)
            .unwrap()
            .width,
        100
    );
    for path in &result.files {
        assert!(path.is_file(), "missing {}", path.display());
    }
    // The foreground raster is square and readable, proving SVG rasterization.
    let fg = image::open(media.join("app_icon_foreground.png")).unwrap();
    assert_eq!(fg.width(), fg.height());
    // Invalid colors are rejected before writing files.
    let bad = open_deveco_core::LayeredIconRequest {
        media_dir: media.clone(),
        name: "bad".into(),
        foreground: foreground.clone(),
        background: None,
        background_color: Some("nope".into()),
    };
    assert!(p.create_layered_icon(&root, &bad).is_err());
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
    let workspace = open_deveco_core::path::canonicalize_clean(&root).unwrap();
    let target = workspace.join("entry/src/main/resources/en_US/element/string.json");
    let traversal = workspace.join("entry/src/main/resources/base/../en_US/element/string.json");
    assert!(
        p.create_translation_file(&workspace, &traversal, source)
            .is_err()
    );
    assert!(!path.exists());
    p.create_translation_file(&workspace, &target, source)
        .unwrap();
    assert!(
        p.create_translation_file(&root, &path, &source.replace("title", "other"))
            .is_err()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    fs::rename(&path, locale.join("element/other.json")).unwrap();
    assert!(p.create_translation_file(&root, &path, source).is_err());
    assert!(!path.exists());
}

#[test]
fn qualifier_columns_persist_and_typed_elements_patch_the_matching_split_file() {
    let (_tmp, p, root) = fixture();
    let dir = root.join("entry/src/main/resources");
    let q = "zh_Hans_CN-horizontal-phone-dark-xldpi";
    let target = p.add_resource_qualifier(&root, &dir, q).unwrap();
    assert!(target.is_dir());
    assert!(p.add_resource_qualifier(&root, &dir, q).is_err());
    let empty = p.resource_table(&root, &dir, "integer").unwrap();
    assert_eq!(empty.qualifiers, ["base", q]);
    assert!(empty.rows.is_empty());
    for invalid in [
        "base",
        "light-dark",
        "dark-phone",
        "en_US-en",
        "../bad",
        "resfile",
        "rawfile",
        "phone--sdpi",
        "mcc1",
    ] {
        assert!(
            p.add_resource_qualifier(&root, &dir, invalid).is_err(),
            "{invalid}"
        );
    }
    let split = dir.join("base/element/navigation.json5");
    fs::write(&split,"{ // menu\n integer:[{name:'tabs',value:2,custom:true}], string:[{name:'nav',value:'Nav'}] }").unwrap();
    fs::write(
        dir.join("base/element/integer.json"),
        r#"{"integer":[{"name":"width","value":3}]}"#,
    )
    .unwrap();
    let table = p.resource_table(&root, &dir, "integer").unwrap();
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].cells[0].file_path.as_ref(), Some(&split));
    let mut edit = ResourceEdit {
        directory: dir.clone(),
        kind: "integer".into(),
        qualifier: "base".into(),
        name: "tabs".into(),
        value: "4".into(),
        expected: Some("2".into()),
    };
    assert_eq!(p.upsert_resource(&root, &edit).unwrap(), split);
    assert!(p.upsert_resource(&root, &edit).is_err());
    let raw = fs::read_to_string(&split).unwrap();
    assert!(raw.contains("// menu") && raw.contains("custom:true") && raw.contains("value:4"));
    edit.expected = None;
    edit.qualifier = q.into();
    for (kind, value) in [
        ("boolean", "true"),
        ("integer", "17"),
        ("intarray", "[2,3]"),
        ("strarray", r#"["a","b"]"#),
        ("plural", r#"[{"quantity":"other","value":"books"}]"#),
        ("pattern", r#"[{"name":"title","value":"hello"}]"#),
        ("symbol", "123"),
    ] {
        edit.kind = kind.into();
        edit.value = value.into();
        let file = p.upsert_resource(&root, &edit).unwrap();
        let data: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            data[kind][0]["value"],
            serde_json::from_str::<serde_json::Value>(value).unwrap()
        );
        let table = p.resource_table(&root, &dir, kind).unwrap();
        let cell = &table.rows.iter().find(|r| r.name == "tabs").unwrap().cells[1];
        assert!(cell.value.is_some());
        let delete = open_deveco_core::ResourceDelete {
            directory: dir.clone(),
            qualifier: q.into(),
            kind: kind.into(),
            name: "tabs".into(),
            expected: cell.value.clone(),
        };
        p.delete_resource(&root, &delete).unwrap();
        assert!(p.delete_resource(&root, &delete).is_err());
    }
    edit.qualifier = "en_US".into();
    for (kind, bad) in [
        ("integer", "5.1"),
        ("boolean", "yes"),
        ("plural", "[]"),
        ("intarray", "[false]"),
        ("strarray", "[1]"),
    ] {
        edit.kind = kind.into();
        edit.value = bad.into();
        assert!(p.upsert_resource(&root, &edit).is_err(), "{kind}");
    }
    assert!(!dir.join("en_US").exists());
    fs::write(
        dir.join("base/element/other.json"),
        r#"{"integer":[{"name":"tabs","value":5}]}"#,
    )
    .unwrap();
    assert!(p.resource_table(&root, &dir, "integer").is_err());
}

#[test]
fn resfiles_are_assets_and_explicit_modules_do_not_fall_back_to_app_values() {
    let (_tmp, p, root) = fixture();
    let dir = root.join("entry/src/main/resources");
    fs::create_dir_all(dir.join("resfile/element")).unwrap();
    fs::write(
        dir.join("resfile/element/theme.json"),
        r#"{"string":[{"name":"hello","value":"wrong"}]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("base/element/words.json"),
        r#"{"string":[{"name":"hello","value":"hello"}]}"#,
    )
    .unwrap();
    let index = p.index_resources(&root).unwrap();
    assert_eq!(index.len(), 2);
    assert!(
        index
            .iter()
            .any(|e| e.kind == "resfile" && e.name == "element/theme.json")
    );
    assert!(
        p.resolve_resource(&root, "$r('[entry].string.hello')")
            .unwrap()
            .unwrap()
            .starts_with("hello (")
    );
    assert!(
        p.resolve_resource(&root, "$r('[absent].string.hello')")
            .unwrap()
            .is_none()
    );
    fs::write(root.join("screen.ets"), "Text($r('[entry].string.hello'))").unwrap();
    assert!(
        p.resource_catalog(&root)
            .unwrap()
            .references
            .contains("$r('app.string.hello')")
    );
    fs::write(
        dir.join("base/element/broken.json5"),
        "{media:[{name:'never_clean'}]}",
    )
    .unwrap();
    assert!(unused::inspect(&root).unwrap().is_empty());
    let sdk = root.join("sdk");
    let ets = sdk.join("default/hms/ets");
    fs::create_dir_all(&ets).unwrap();
    let sys = ets.join("sysResource.js");
    fs::write(&sys, "module.exports.sys = { string: {\n hello: 123\n} };").unwrap();
    let key = resources::system_key("$r('sys.string.hello')").unwrap();
    assert!(
        resources::resolve_system(&sdk, key)
            .unwrap()
            .unwrap()
            .starts_with("123 (")
    );
    fs::write(&sys, "module.exports.sys = readSomething();").unwrap();
    assert!(resources::resolve_system(&sdk, key).unwrap().is_none());
}

#[test]
fn media_transfer_is_byte_exact_and_never_overwrites_files() {
    let (tmp, p, root) = fixture();
    let dir = root.join("entry/src/main/resources");
    let svg = tmp.path().join("logo.svg");
    let xml = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="150"><rect width="300" height="150"/></svg>"#;
    fs::write(&svg, xml).unwrap();
    let dest = p.import_resource_media(&root, &dir, "dark", &svg).unwrap();
    assert!(p.import_resource_media(&root, &dir, "dark", &svg).is_err());
    assert!(
        p.import_resource_media(&root, &dir, "resfile", &svg)
            .is_err()
    );
    let preview = p.resource_thumbnail(&root, &dest).unwrap();
    assert_eq!((preview.width, preview.height), (160, 80));
    let export = tmp.path().join("copy.svg");
    assert!(p.export_resource_media(&root, &svg, &export).is_err());
    p.export_resource_media(&root, &dest, &export).unwrap();
    assert_eq!(fs::read_to_string(&export).unwrap(), xml);
    assert!(p.export_resource_media(&root, &dest, &export).is_err());
    let fake = tmp.path().join("file.png");
    fs::write(&fake, "not a png").unwrap();
    assert!(
        p.import_resource_media(&root, &dir, "light", &fake)
            .is_err()
    );
    assert!(!dir.join("light").exists());
}

#[test]
fn copy_search_line_preserves_source_and_rechecks_the_current_match() {
    let (_dir, p, root) = fixture();
    let path = root.join("entry/source.ets");
    let short = "\t  key_1  \t ";
    let long = format!("\t{} key_2 {}\t ", "中文".repeat(105), "尾巴".repeat(100));
    let crossing = format!("\t key_{}   ", "7".repeat(190));
    let text = format!("\u{feff}{short}\r\n{long}\n{crossing}");
    fs::write(&path, &text).unwrap();
    let options = query();
    let hits = p.search_workspace(&root, &options).unwrap();
    assert_eq!(hits.len(), 3);
    assert!(hits[1].preview.starts_with("...") && hits[1].preview.ends_with("..."));
    assert!(hits[2].preview.ends_with("..."));
    for (hit, line) in hits.iter().zip([short, &long, &crossing]) {
        assert_eq!(
            p.workspace_search_line(&root, &options, hit, None)
                .unwrap()
                .as_deref(),
            Some(line)
        );
    }
    let buffer = "\t unsaved key_99  ";
    let dirty = p
        .search_workspace_buffers(
            &root,
            &options,
            &std::collections::BTreeMap::from([(path.clone(), buffer.to_owned())]),
        )
        .unwrap();
    assert_eq!(
        p.workspace_search_line(&root, &options, &dirty[0], Some(buffer))
            .unwrap()
            .as_deref(),
        Some(buffer)
    );
    assert_eq!(
        p.workspace_search_line(&root, &options, &dirty[0], None)
            .unwrap(),
        None
    );
    fs::write(&path, "changed\n").unwrap();
    assert_eq!(
        p.workspace_search_line(&root, &options, &hits[0], None)
            .unwrap(),
        None
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        p.workspace_search_line(&root, &options, &hits[1], None)
            .unwrap(),
        None
    );
}

#[test]
fn search_coordinates_match_the_editor_and_single_replace_preserves_raw_bytes() {
    let (_dir, p, root) = fixture();
    let path = root.join("entry/mixed.ets");
    let raw = "\u{feff}foo\rfoo\r\n🌳中foo foo\n\tfoo\r\n\u{feff}foo";
    fs::write(&path, raw).unwrap();
    let options = Options {
        query: "foo".into(),
        ..Default::default()
    };
    let hits = p.search_workspace(&root, &options).unwrap();
    let display = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let expected = [(1, 1), (2, 1), (3, 4), (3, 8), (4, 2), (5, 2)];
    assert_eq!(
        hits.iter().map(|h| (h.line, h.column)).collect::<Vec<_>>(),
        expected
    );
    for hit in &hits {
        let line = display.split('\n').nth((hit.line - 1) as usize).unwrap();
        let caret = line
            .encode_utf16()
            .skip((hit.column - 1) as usize)
            .take(3)
            .collect::<Vec<_>>();
        assert_eq!(String::from_utf16(&caret).unwrap(), "foo");
        assert_eq!(hit.preview, line.trim());
        assert_eq!(
            p.workspace_search_line(&root, &options, hit, None)
                .unwrap()
                .as_deref(),
            Some(line)
        );
    }
    let dirty = p
        .search_workspace_buffers(
            &root,
            &options,
            &std::collections::BTreeMap::from([(path.clone(), raw.to_owned())]),
        )
        .unwrap();
    assert_eq!(dirty, hits);
    let req = Request {
        options,
        selection: Some(hits[3].clone()),
        replacement: "bar".into(),
    };
    let preview = p.preview_workspace_replace(&root, &req).unwrap();
    assert_eq!(preview.occurrences, 1);
    assert_eq!(preview.files[0].after, "🌳中foo bar");
    p.replace_workspace_text(&root, &req, &preview).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        raw.replace("foo foo", "foo bar").as_bytes()
    );
}

#[test]
fn anchored_replacements_skip_the_bom_and_keep_each_line_separator() {
    let (_dir, p, root) = fixture();
    let path = root.join("entry/anchors.ets");
    let raw = "\u{feff}foo1\rfoo2\r\nfoo3\nfoo4";
    fs::write(&path, raw).unwrap();
    let options = Options {
        query: r"^foo(\d)$".into(),
        use_regex: true,
        ..Default::default()
    };
    let hits = p.search_workspace(&root, &options).unwrap();
    assert_eq!(hits.len(), 4);
    let req = Request {
        options,
        selection: None,
        replacement: "id-$1".into(),
    };
    let preview = p.preview_workspace_replace(&root, &req).unwrap();
    assert_eq!(preview.occurrences, 4);
    p.replace_workspace_text(&root, &req, &preview).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        raw.replace("foo", "id-").as_bytes()
    );
}

#[test]
fn buffer_snapshot_overrides_disk_across_unsaved_undo_save_and_roots() {
    let (_dir, p, root) = fixture();
    let path = root.join("entry/Index.ets");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let disk = "base line\nDiskOnlyLine\n";
    let unsaved = "base line\nconst emoji = '🌳'; UniqueUnsaved\n";
    fs::write(&path, disk).unwrap();
    let options = |query: &str| Options {
        query: query.into(),
        ..Default::default()
    };
    let search = |query: &str, buffer: Option<&str>| {
        let buffers = buffer
            .map(|content| std::collections::BTreeMap::from([(path.clone(), content.to_owned())]))
            .unwrap_or_default();
        p.search_workspace_buffers(&root, &options(query), &buffers)
            .unwrap()
    };

    let hits = search("UniqueUnsaved", Some(unsaved));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 2);
    assert_eq!(
        hits[0].column,
        "const emoji = '🌳'; ".encode_utf16().count() as u32 + 1
    );
    assert_eq!(hits[0].preview, "const emoji = '🌳'; UniqueUnsaved");
    // A line deleted in memory no longer matches even though disk retains it.
    assert_eq!(
        p.search_workspace(&root, &options("DiskOnlyLine"))
            .unwrap()
            .len(),
        1
    );
    assert!(search("DiskOnlyLine", Some(unsaved)).is_empty());
    // Undo restores the disk content without writing anything.
    assert_eq!(search("DiskOnlyLine", Some(disk)).len(), 1);
    assert!(search("UniqueUnsaved", Some(disk)).is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), disk);
    // Saving publishes the edited text to disk; clean buffers resolve to disk.
    fs::write(&path, unsaved).unwrap();
    assert!(search("DiskOnlyLine", None).is_empty());
    let hits = search("UniqueUnsaved", None);
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].line, hits[0].column), (2, 21));
    // A dirty buffer from another root cannot override this workspace.
    let other_root = root.parent().unwrap().join("other");
    let other_path = other_root.join("entry/Index.ets");
    fs::create_dir_all(other_path.parent().unwrap()).unwrap();
    fs::write(&other_path, "OtherDisk\n").unwrap();
    let buffers = std::collections::BTreeMap::from([(path.clone(), unsaved.to_owned())]);
    let other = p
        .search_workspace_buffers(&other_root, &options("OtherDisk"), &buffers)
        .unwrap();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].full_path, other_path);
    assert!(
        p.search_workspace_buffers(&other_root, &options("UniqueUnsaved"), &buffers)
            .unwrap()
            .is_empty()
    );
}

struct MockLexicalSyntax {
    calls: std::sync::atomic::AtomicUsize,
}

impl open_deveco_core::SyntaxService for MockLexicalSyntax {
    fn lexical_ranges(
        &self,
        path: &std::path::Path,
        text: &str,
    ) -> open_deveco_core::CoreResult<Option<open_deveco_core::LexicalRanges>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if path.extension().and_then(|e| e.to_str()) != Some("ets") {
            return Ok(None);
        }
        let bytes = text.as_bytes();
        let mut comments = Vec::new();
        let mut strings = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
                let start = i;
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    i += 1;
                }
                comments.push(start..i);
            } else if bytes[i] == b'"' {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                strings.push(start..i);
            } else {
                i += 1;
            }
        }
        Ok(Some(open_deveco_core::LexicalRanges { comments, strings }))
    }
}

#[test]
fn lexical_scope_filters_search_preview_replace_and_unsaved_buffers() {
    use open_deveco_core::{SearchLexicalScope, SyntaxService};
    let (_dir, p, root) = fixture();
    let file = root.join("entry/src/Sample.ets");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source = "const count = 1\nconst label = \"count\"\n// count\n";
    fs::write(&file, source).unwrap();
    let syntax = std::sync::Arc::new(MockLexicalSyntax {
        calls: Default::default(),
    });
    p.attach_syntax(syntax.clone());
    let options_with = |scope| Options {
        query: "count".into(),
        lexical_scope: scope,
        ..Default::default()
    };
    assert_eq!(
        p.search_workspace(&root, &options_with(SearchLexicalScope::Anywhere))
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        syntax.calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "ordinary full-text search must not parse syntax"
    );
    for (scope, count) in [
        (SearchLexicalScope::Anywhere, 3),
        (SearchLexicalScope::InComments, 1),
        (SearchLexicalScope::InStringLiterals, 1),
        (SearchLexicalScope::ExceptComments, 2),
        (SearchLexicalScope::ExceptStringLiterals, 2),
        (SearchLexicalScope::ExceptCommentsAndStringLiterals, 1),
    ] {
        let opts = options_with(scope);
        let hits = p.search_workspace(&root, &opts).unwrap();
        assert_eq!(hits.len(), count, "{scope:?}");
        if let Some(hit) = hits.first() {
            assert!(
                p.workspace_search_line(&root, &opts, hit, None)
                    .unwrap()
                    .is_some(),
                "{scope:?}"
            );
        }
        let request = Request {
            options: opts.clone(),
            replacement: "item".into(),
            selection: None,
        };
        let preview = p.preview_workspace_replace(&root, &request).unwrap();
        assert_eq!(preview.occurrences, count, "preview {scope:?}");
        let report = p.replace_workspace_text(&root, &request, &preview).unwrap();
        assert_eq!(report.replacements, count, "replace {scope:?}");
        assert_eq!(
            fs::read_to_string(&file).unwrap().matches("item").count(),
            count,
            "file {scope:?}"
        );
        fs::write(&file, source).unwrap();
    }
    let buffer = "const count = 1\n// count\nlet s = \"count\"\n".to_owned();
    let buffers = std::collections::BTreeMap::from([(file.clone(), buffer)]);
    let opts = options_with(SearchLexicalScope::InComments);
    let hits = p.search_workspace_buffers(&root, &opts, &buffers).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 2);
    // Unsupported languages are treated as plain code.
    let write_syntax: &dyn SyntaxService = &*syntax;
    assert!(
        write_syntax
            .lexical_ranges(&root.join("notes.txt"), "count // count")
            .unwrap()
            .is_none()
    );
    fs::write(root.join("notes.txt"), "count // count").unwrap();
    let in_comments = Options {
        query: "count".into(),
        exclude_globs: vec!["*.ets".into()],
        lexical_scope: SearchLexicalScope::InComments,
        ..Default::default()
    };
    assert!(p.search_workspace(&root, &in_comments).unwrap().is_empty());
    let except_comments = Options {
        lexical_scope: SearchLexicalScope::ExceptComments,
        ..in_comments
    };
    assert_eq!(
        p.search_workspace(&root, &except_comments).unwrap().len(),
        2
    );
}
