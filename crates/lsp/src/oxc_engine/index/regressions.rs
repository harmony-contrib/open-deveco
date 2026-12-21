use crate::{LspManager, text::position_at};
use open_deveco_core::{
    CompletionItem, LanguageId, LspService, TextEdit, TextPosition, TextRange, ToolchainSettings,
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
    position_at(text, text.rfind(word).unwrap() + 1)
}

fn completion(lsp: &LspManager, path: &Path, text: &str, word: &str) -> CompletionItem {
    let items = lsp
        .complete(path, text, position_at(text, text.len()))
        .unwrap();
    items
        .iter()
        .find(|c| c.label == word)
        .unwrap_or_else(|| panic!("{word} not found in {items:?}"))
        .clone()
}

fn applied(text: &str, item: CompletionItem) -> String {
    assert_eq!(item.additional_text_edits.len(), 1, "{item:?}");
    assert!(item.resolve_id.is_none());
    let mut edits = item.additional_text_edits;
    edits.push(TextEdit {
        range: item.range.unwrap(),
        new_text: item.insert_text.unwrap_or(item.label),
    });
    TextEdit::apply_all(text, &edits).unwrap()
}

#[test]
fn closed_sources_merge_imports_and_keep_directives_comments_and_utf16_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("pages/Home.ets");
    let lib = write(
        root,
        "pages/Model.ts",
        "export const Ready = true; export class Widget {}\n",
    );
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let text = "/* Copyright 🔎 */\r\n'use strict';\r\nconst title='🌐'; const card = Wid";
    let item = completion(&lsp, &path, text, "Widget");
    assert_eq!(
        applied(text, item),
        "/* Copyright 🔎 */\r\n'use strict';\r\nimport { Widget } from './Model';\r\nconst title='🌐'; const card = Widget"
    );
    let text = "/* Copyright */\nimport { Ready as State, } from \"./Model\"; // keep\nWid";
    assert_eq!(
        applied(text, completion(&lsp, &path, text, "Widget")),
        "/* Copyright */\nimport { Ready as State, Widget, } from \"./Model\"; // keep\nWidget"
    );
    let text = "/* Copyright */\nimport { Ready } from './Model';\nWidget";
    let position = at(text, "Widget");
    let action = lsp
        .code_actions(
            &path,
            text,
            TextRange {
                start: position,
                end: position,
            },
        )
        .unwrap()
        .into_iter()
        .find(|a| a.title.contains("Widget"))
        .unwrap();
    let edit = action.edit.unwrap();
    assert_eq!(edit.file_edits[0].edits[0].new_text, ", Widget");
    let expected = lsp
        .unambiguous_import(&path, text, position_at(text, text.len()))
        .unwrap()
        .unwrap();
    assert_eq!(expected, edit.file_edits[0].edits[0]);
    lsp.open_document(&lib, LanguageId::TypeScript, "const Widget=1;")
        .unwrap();
    assert!(
        lsp.unambiguous_import(&path, text, position_at(text, text.len()))
            .unwrap()
            .is_none()
    );
    lsp.close_document(&lib).unwrap();
    assert!(
        lsp.unambiguous_import(&path, text, position_at(text, text.len()))
            .unwrap()
            .is_some()
    );
}

#[test]
fn file_dependencies_and_ohpm_store_subpaths_resolve_to_public_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let file = root.join("entry/src/main/ets/Index.ets");
    write(
        root,
        "entry/oh-package.json5",
        "{dependencies:{'@acme/ui':'file:../library'}}",
    );
    write(
        root,
        "library/oh-package.json5",
        "{name:'@acme/ui',main:'Index.ets'}",
    );
    write(
        root,
        "library/Index.ets",
        "export { Card } from './src/main/ets/Card';",
    );
    let card = write(
        root,
        "library/src/main/ets/Card.ets",
        "export class Card {}",
    );
    let helper = write(
        root,
        "library/src/main/ets/internal/Helper.ts",
        "export default function Helper() {}",
    );
    let external = write(
        root,
        "oh_modules/.ohpm/@acme+util@1/oh_modules/@acme/util/entry.d.ets",
        "export declare function renderCard(): void;",
    );
    write(
        root,
        "oh_modules/.ohpm/@acme+util@1/oh_modules/@acme/util/oh-package.json5",
        "{types:'entry.d.ets'}",
    );
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    assert_eq!(
        applied("Car", completion(&lsp, &file, "Car", "Card")),
        "import { Card } from '@acme/ui';\nCard"
    );
    assert_eq!(
        applied("renderC", completion(&lsp, &file, "renderC", "renderCard")),
        "import { renderCard } from '@acme/util';\nrenderCard"
    );
    for (spec, name, target) in [
        ("@acme/ui", "{ Card as View }", card),
        ("@acme/ui/internal/Helper", "View", helper),
        ("@acme/util", "{ renderCard as View }", external),
    ] {
        let text = format!("import {name} from '{spec}';\nView();");
        let pos = at(&text, "View");
        let target_at = lsp.goto_definition(&file, &text, pos).unwrap().unwrap();
        assert_eq!(target_at.file, target, "{text}");
        assert!(target_at.range.start.column > 0, "{target_at:?}");
        let hover = lsp.hover(&file, &text, pos).unwrap().unwrap();
        // The fixture joins a slash-separated relative path. On Windows
        // directory enumeration uses native separators for the same file.
        let normalized = |text: &str| text.replace(std::path::MAIN_SEPARATOR, "/");
        assert!(
            normalized(&hover.contents).contains(&normalized(&target.to_string_lossy())),
            "{spec}: {}",
            hover.contents
        );
    }
}

#[test]
fn aliases_contribute_to_definitions_references_and_rename_without_rewriting_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let definition = "export function paint(){}\nexport default class Palette {}";
    let owner = write(root, "library/Colors.ts", definition);
    write(
        root,
        "tsconfig.json",
        "{compilerOptions:{baseUrl:'.',paths:{'@lib/*':['library/*']}}}",
    );
    write(
        root,
        "entry/build-profile.json5",
        "{buildOption:{arkOptions:{paths:{'@theme':['../library/Colors.ts']}}}}",
    );
    let alias = write(
        root,
        "entry/App.ets",
        "import { paint as draw } from '@theme';\ndraw();",
    );
    let ns_text = "import * as colors from '@lib/Colors';\ncolors.paint();\nfunction local(colors: Object){colors.paint();}";
    let ns = write(root, "other/NS.ts", ns_text);
    let default_text = "import Local from '@theme';\nnew Local();";
    let default = write(root, "entry/Default.ts", default_text);
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let links = lsp
        .references(&owner, definition, at(definition, "paint"), true)
        .unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.file == alias && l.range.start.line == 1),
        "{links:?}"
    );
    assert!(
        links
            .iter()
            .any(|l| l.file == ns && l.range.start.line == 1),
        "{links:?}"
    );
    assert!(
        !links
            .iter()
            .any(|l| l.file == ns && l.range.start.line == 2)
    );
    let pos = TextPosition { line: 1, column: 9 };
    let jump = lsp.goto_definition(&ns, ns_text, pos).unwrap().unwrap();
    assert_eq!(jump.file, owner);
    assert_eq!(jump.range.start.column, 16);
    let refs = lsp.references(&ns, ns_text, pos, true).unwrap();
    assert_eq!(links, refs);
    let links = lsp
        .references(&default, default_text, at(default_text, "Local"), true)
        .unwrap();
    assert!(
        links
            .iter()
            .any(|l| l.file == owner && l.range.start.line == 1),
        "{links:?}"
    );
    let renamed = lsp
        .rename(&owner, definition, at(definition, "paint"), "render")
        .unwrap()
        .unwrap();
    let edits = &renamed
        .file_edits
        .iter()
        .find(|e| e.file == alias)
        .unwrap()
        .edits;
    let result = TextEdit::apply_all(&fs::read_to_string(&alias).unwrap(), edits).unwrap();
    assert_eq!(result, "import { render as draw } from '@theme';\ndraw();");
    assert_eq!(
        applied("pai", completion(&lsp, &alias, "pai", "paint")),
        "import { paint } from '@theme';\npaint"
    );
}

#[test]
fn sdk_kit_aliases_follow_default_ohos_declarations_and_never_rename_the_sdk() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    let sdk = tmp.path().join("sdk");
    write(&root, "build-profile.json5", "{app:{compileSdkVersion:26}}");
    let file = root.join("entry/Index.ets");
    let owner = write(
        &sdk,
        "26/ets/api/@ohos.app.ability.UIAbility.d.ts",
        "/** SDK */\nexport default class UIAbility { }",
    );
    write(
        &sdk,
        "26/ets/api/@ohos.window.d.ets",
        "declare namespace window { function openStage(): void; }\nexport default window;",
    );
    write(
        &sdk,
        "26/ets/kits/@kit.AbilityKit.d.ts",
        "import UIAbility from '@ohos.app.ability.UIAbility';\nimport window from '@ohos.window';\nexport { UIAbility, window };",
    );
    let lsp = LspManager::in_process();
    lsp.configure_workspace(
        &root,
        &ToolchainSettings {
            sdk_path: Some(sdk.to_string_lossy().into_owned()),
            ..Default::default()
        },
    );
    let text = "import { UIAbility as Base, window } from '@kit.AbilityKit';\nclass EntryAbility extends Base {}\nwindow.openStage();";
    let pos = at(text, "Base");
    let jump = lsp.goto_definition(&file, text, pos).unwrap().unwrap();
    assert_eq!(jump.file, owner);
    assert_eq!(
        jump.range.start,
        TextPosition {
            line: 1,
            column: 21
        }
    );
    let jump = lsp
        .goto_definition(&file, text, at(text, "openStage"))
        .unwrap()
        .unwrap();
    assert!(jump.file.ends_with("@ohos.window.d.ets"));
    assert_eq!(jump.range.start.column, 36);
    assert!(
        lsp.workspace_symbols("UIAbility")
            .unwrap()
            .iter()
            .any(|s| s.file == owner)
    );
    assert_eq!(
        applied("UIAb", completion(&lsp, &file, "UIAb", "UIAbility")),
        "import { UIAbility } from '@kit.AbilityKit';\nUIAbility"
    );
    let merged = "import {window} from '@kit.AbilityKit';\nUIAb";
    assert_eq!(
        applied(merged, completion(&lsp, &file, merged, "UIAbility")),
        "import {window, UIAbility} from '@kit.AbilityKit';\nUIAbility"
    );
    let edit = lsp.rename(&file, text, pos, "OtherBase").unwrap().unwrap();
    assert!(edit.file_edits.iter().all(|e| e.file == file));
}

#[test]
fn disk_notifications_refresh_unopened_sources_and_suppress_ambiguous_insertions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = write(root, "one/Model.ts", "export class Model {}");
    let path = root.join("entry/Index.ts");
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let query = || {
        lsp.unambiguous_import(&path, "Model", TextPosition { line: 0, column: 5 })
            .unwrap()
    };
    assert!(query().is_some());
    write(root, "two/Model.ts", "export class Model {}");
    lsp.invalidate_offline_index();
    assert!(query().is_none());
    fs::remove_file(source).unwrap();
    lsp.invalidate_offline_index();
    assert_eq!(
        query().unwrap().new_text,
        "import { Model } from '../two/Model';\n"
    );
}

#[test]
fn import_layout_protects_shebang_bom_comments_and_type_only_clauses() {
    let path = Path::new("Index.ts");
    for (text, expected) in [
        (
            "#!/usr/bin/env node\n// Copyright 2026\nFoo",
            "#!/usr/bin/env node\n// Copyright 2026\nimport { Foo } from 'lib';\nFoo",
        ),
        (
            "\u{feff}/* SPDX-License-Identifier: MIT */\nFoo",
            "\u{feff}/* SPDX-License-Identifier: MIT */\nimport { Foo } from 'lib';\nFoo",
        ),
        (
            "import type { Options } from 'lib';\nFoo",
            "import type { Options } from 'lib';\nimport { Foo } from 'lib';\nFoo",
        ),
        (
            "import Bar from 'lib';\nFoo",
            "import Bar, { Foo } from 'lib';\nFoo",
        ),
        (
            "import {\n  Bar,\n} from 'lib';\nFoo",
            "import {\n  Bar,\n  Foo,\n} from 'lib';\nFoo",
        ),
    ] {
        let edit = super::layout::Layout::new(path, text)
            .plan("Foo", "lib", false)
            .unwrap();
        assert_eq!(TextEdit::apply_all(text, &[edit]).unwrap(), expected);
    }
    assert!(
        super::layout::Layout::new(path, "Foo")
            .plan("Foo", "a';bad()//", false)
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn installed_version_link_beats_other_store_versions_without_following_external_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("workspace");
    let file = root.join("Index.ets");
    write(
        &root,
        "oh_modules/.ohpm/pkg@1/oh_modules/pkg/index.d.ts",
        "export declare function work(): void;",
    );
    let selected = write(
        &root,
        "oh_modules/.ohpm/pkg@2/oh_modules/pkg/index.d.ts",
        "export declare function work(): boolean;",
    );
    let outside = dir.path().join("outside");
    write(&outside, "Index.ets", "export function secret() {}");
    std::os::unix::fs::symlink(".ohpm/pkg@2/oh_modules/pkg", root.join("oh_modules/pkg")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("oh_modules/outsider")).unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(&root, &Default::default());
    let text = "import {work} from 'pkg';\nwork();";
    assert_eq!(
        lsp.goto_definition(&file, text, at(text, "work"))
            .unwrap()
            .unwrap()
            .file,
        selected
    );
    assert!(lsp.workspace_symbols("secret").unwrap().is_empty());
    assert!(
        lsp.unambiguous_import(&file, "secret", TextPosition { line: 0, column: 6 })
            .unwrap()
            .is_none()
    );
}
