use crate::{LspManager, text::position_at};
use open_deveco_core::{
    LanguageId, LspService, TextEdit, TextPosition, ToolchainSettings, WorkspaceEdit,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn write(root: &Path, name: &str, text: &str) -> PathBuf {
    let file = root.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, text).unwrap();
    file
}

fn at(text: &str, word: &str) -> TextPosition {
    position_at(text, text.find(word).unwrap() + 1)
}

fn edited(edit: &WorkspaceEdit, file: &Path, text: &str) -> String {
    let part = edit.file_edits.iter().find(|e| e.file == file).unwrap();
    TextEdit::apply_all(text, &part.edits).unwrap()
}

#[test]
fn key_rename_tracks_all_qualifiers_and_open_buffers_but_not_unrelated_literals() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let base_text = r#"{/* title */ string:[{value:"🌐 title",name:'page-title'}],color:[{name:'page-title',value:'#fff'}]}"#;
    let base = write(
        root,
        "entry/src/main/resources/base/element/common.json5",
        base_text,
    );
    let translation = write(
        root,
        "entry/src/main/resources/zh_CN/element/labels.json",
        r#"{"string":[]}"#,
    );
    let unsaved = "{string:[{name:'page-title',value:'页面'}]}";
    let manifest_text = r#"{module:{label:"$string:page-title",description:"other page-title"}}"#;
    let manifest = write(root, "entry/src/main/module.json5", manifest_text);
    let other_text = r#"// $r('app.string.page-title')
const one = "$r('app.string.page-title')";
const two = $r( /* key */ "app.string.page-title", user);
const three = $r('app.color.page-title');
const four = user.$r("app.string.page-title");
const five = $r('app.string.page-title' + suffix);
"#;
    let other = write(root, "entry/src/main/ets/pages/Other.ets", other_text);
    let ignored = write(
        root,
        "entry/oh_modules/dep/page.ets",
        "$r('app.string.page-title')",
    );
    let active = write(root, "entry/src/main/ets/pages/Home.ets", "// disk version");
    let text = "const icon = '🌐'; Text($r('app.string.page-title'))\r\nconst key = $r(`app.string.page-title`);";
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    lsp.open_document(&translation, LanguageId::Json5, unsaved)
        .unwrap();
    lsp.open_document(&active, LanguageId::ArkTs, text).unwrap();
    let pos = at(text, "page-title");
    let refs = lsp.references(&active, text, pos, false).unwrap();
    assert_eq!(refs.len(), 4, "{refs:?}");
    let all = lsp
        .references(&base, base_text, at(base_text, "page-title"), true)
        .unwrap();
    assert_eq!(all.len(), 6, "{all:?}");
    assert_eq!(
        all,
        lsp.references(
            &manifest,
            manifest_text,
            at(manifest_text, "page-title"),
            true
        )
        .unwrap()
    );
    let edit = lsp
        .rename(&active, text, pos, "screen_title")
        .unwrap()
        .unwrap();
    assert_eq!(edit.file_edits.len(), 5);
    assert_eq!(
        edited(&edit, &active, text),
        text.replace("page-title", "screen_title")
    );
    assert_eq!(
        edited(&edit, &base, base_text),
        base_text.replacen("page-title", "screen_title", 1)
    );
    assert_eq!(
        edited(&edit, &translation, unsaved),
        unsaved.replace("page-title", "screen_title")
    );
    assert_eq!(
        edited(&edit, &manifest, manifest_text),
        manifest_text.replacen("page-title", "screen_title", 1)
    );
    assert_eq!(
        edited(&edit, &other, other_text),
        other_text.replace("page-title\", user", "screen_title\", user")
    );
    assert!(!edit.file_edits.iter().any(|e| e.file == ignored));
    assert_eq!(fs::read_to_string(base).unwrap(), base_text);
}

#[test]
fn module_qualifiers_and_app_scope_shadowing_are_resolved_per_call_site() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write(
        root,
        "build-profile.json5",
        "{modules:[{name:'shared_hsp',srcPath:'./libs/colors'},{name:'entry'}]}",
    );
    let values = "{color:[{name:'ink',value:'#000'}]}";
    let shared = write(
        root,
        "libs/colors/src/main/resources/dark/element/theme.json5",
        values,
    );
    let global = write(root, "AppScope/resources/base/element/global.json", values);
    let entry = write(
        root,
        "entry/src/main/resources/base/element/color.json",
        values,
    );
    let local = write(
        root,
        "libs/colors/src/main/ets/Page.ets",
        "$r('app.color.ink')",
    );
    let other = write(root, "reader/src/main/ets/Page.ets", "$r('app.color.ink')");
    let text = "$r('[shared_hsp].color.ink'); $r('app.color.ink'); $r('sys.color.ink');";
    let page = write(root, "entry/src/main/ets/Page.ets", text);
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let edit = lsp
        .rename(&page, text, at(text, "ink"), "accent")
        .unwrap()
        .unwrap();
    assert_eq!(edit.file_edits.len(), 3);
    assert_eq!(
        edited(&edit, &page, text),
        text.replacen("ink", "accent", 1)
    );
    assert_eq!(
        edited(&edit, &shared, values),
        values.replace("ink", "accent")
    );
    assert_eq!(
        edited(&edit, &local, "$r('app.color.ink')"),
        "$r('app.color.accent')"
    );
    let refs = lsp
        .references(&entry, values, at(values, "ink"), false)
        .unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].file, page);
    let refs = lsp
        .references(&global, values, at(values, "ink"), false)
        .unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].file, other);
    let system = position_at(text, text.rfind("ink").unwrap());
    assert!(lsp.rename(&page, text, system, "accent").unwrap().is_none());
    assert_eq!(lsp.references(&page, text, system, true).unwrap().len(), 1);
}

#[test]
fn conflicts_in_unopened_splits_and_readonly_sdk_paths_never_produce_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let text = "{string:[{name:'hello',value:'hello'}]}";
    let base = write(
        root,
        "entry/src/main/resources/base/element/labels.json5",
        text,
    );
    let second = write(
        root,
        "entry/src/main/resources/fr/element/more.json5",
        "{string:[{name:'welcome',value:'hi'}]}",
    );
    let sdk = root.join("sdk");
    let system = write(&sdk, "resources/base/element/string.json", text);
    let lsp = LspManager::in_process();
    lsp.configure_workspace(
        root,
        &ToolchainSettings {
            sdk_path: Some(sdk.to_string_lossy().into()),
            ..Default::default()
        },
    );
    let pos = at(text, "hello");
    assert!(lsp.rename(&base, text, pos, "welcome").is_err());
    assert!(lsp.rename(&base, text, pos, "bad.key").is_err());
    assert!(lsp.rename(&system, text, pos, "new").unwrap().is_none());
    let edit = lsp.rename(&base, text, pos, "caption").unwrap().unwrap();
    assert_eq!(edit.file_edits.len(), 1);
    assert_eq!(edit.file_edits[0].file, base);
    lsp.open_document(
        &second,
        LanguageId::Json5,
        "{string:[{name:'caption',value:'conflict'}]}",
    )
    .unwrap();
    assert!(lsp.rename(&base, text, pos, "caption").is_err());
    write(
        root,
        "entry/src/main/resources/base/element/duplicate.json",
        text,
    );
    assert!(lsp.rename(&base, text, pos, "different").is_err());
}

#[test]
fn a_broken_qualifier_prevents_a_partial_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "Text($r('app.string.hello'))";
    let active = write(root, "entry/Home.ets", source);
    write(
        root,
        "entry/src/main/resources/base/element/shared.json",
        "{string:[{name:'hello',value:'world'}]}",
    );
    let locale = write(
        root,
        "entry/src/main/resources/fr/element/other.json5",
        "{string:[{name:'hello',value:",
    );
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let pos = at(source, "hello");
    assert!(lsp.rename(&active, source, pos, "caption").is_err());
    lsp.open_document(
        &locale,
        LanguageId::Json5,
        "{string:[{name:'hello',value:'Bonjour'}]}",
    )
    .unwrap();
    let edit = lsp
        .rename(&active, source, pos, "caption")
        .unwrap()
        .unwrap();
    assert_eq!(edit.file_edits.len(), 3);
}

#[cfg(unix)]
#[test]
fn symlinks_and_unwritten_buffers_under_symlinks_are_not_rename_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    let source = "Text($r('app.string.hello'))";
    let active = write(&root, "entry/src/main/Page.ets", source);
    write(
        &root,
        "entry/src/main/resources/base/element/strings.json",
        "{string:[{name:'hello',value:'world'}]}",
    );
    let outside = tmp.path().join("outside");
    write(&outside, "Other.ets", source);
    let link = root.join("entry/src/main/foreign");
    std::os::unix::fs::symlink(outside, &link).unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(&root, &Default::default());
    lsp.open_document(&link.join("New.ets"), LanguageId::ArkTs, source)
        .unwrap();
    let edit = lsp
        .rename(&active, source, at(source, "hello"), "caption")
        .unwrap()
        .unwrap();
    assert_eq!(edit.file_edits.len(), 2);
    assert!(edit.file_edits.iter().all(|e| !e.file.starts_with(&link)));
}
