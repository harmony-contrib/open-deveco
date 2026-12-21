use super::*;
use crate::{manager::LspManager, text::position_at};
use open_deveco_core::LspService;

const MODEL: &str = r#"enum Mode: i32 { Idle = 0, Ready = 1, }
struct Record {
    @readonly title: String;
    kind: Mode;
}
union Payload { data: Record; problem: String; }
"#;
const API: &str = r#"from model.types use Record as Row, Payload;
use model.types as types;
interface Repository {
    take(filter: (r: Row) => bool): Array<Row>;
    read(key: String): Optional<Payload>;
}
function byMode(mode: types.Mode): Map<String, Row>;
"#;

#[test]
fn projection_resolves_nested_modules_aliases_types_and_callbacks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir_all(root.join("model")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    let model = root.join("model/types.taihe");
    let api = root.join("src/feed.taihe");
    fs::write(&model, MODEL).unwrap();
    fs::write(&api, API).unwrap();
    let definitions = projection::declarations(root, &model, MODEL).unwrap();
    for fragment in [
        "export enum Mode",
        "Ready = 1",
        "readonly title: string;",
        "export type Payload = Record | string;",
    ] {
        assert!(definitions.contains(fragment), "{definitions}");
    }
    let declarations = projection::declarations(root, &api, API).unwrap();
    for fragment in [
        r#"import { Record as Row } from "../model/types";"#,
        r#"import * as types from "../model/types";"#,
        "take(filter: ((r: Row) => boolean)): Array<Row>;",
        "read(key: string): Payload | undefined;",
        "byMode(mode: types.Mode): Map<string, Row>;",
    ] {
        assert!(declarations.contains(fragment), "{declarations}");
    }
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &ToolchainSettings::default());
    assert!(lsp.lint_document(&api, API).unwrap().is_empty());
    let pos = position_at(API, API.find("Row)").unwrap() + 1);
    let target = lsp.goto_definition(&api, API, pos).unwrap().unwrap();
    assert_eq!(target.file, model);
    assert_eq!(target.range.start.line, 1);
    lsp.open_document(&model, LanguageId::Taihe, &format!("// updated\n{MODEL}"))
        .unwrap();
    let target = lsp.goto_definition(&api, API, pos).unwrap().unwrap();
    assert_eq!(target.range.start.line, 2);
    assert!(
        lsp.hover(&api, API, pos)
            .unwrap()
            .unwrap()
            .contents
            .contains("struct Record")
    );
    let pos = position_at(API, API.find(".Mode").unwrap() + 2);
    assert_eq!(
        lsp.goto_definition(&api, API, pos)
            .unwrap()
            .unwrap()
            .range
            .start
            .line,
        1
    );
    assert_eq!(lsp.document_symbols(&api, API).unwrap()[1].depth, 1);
    assert_eq!(
        lsp.structure_symbols(&api, API).unwrap()[1].symbol.name,
        "take"
    );
    assert_eq!(lsp.breadcrumbs(&api, API).unwrap()[0].name, "Repository");
    assert_eq!(lsp.folding_ranges(&api, API).unwrap()[0].start_line, 2);
}

#[test]
fn local_diagnostics_keep_utf16_positions_and_obey_idl_parameters() {
    let lsp = LspManager::in_process();
    let path = Path::new("Service.IDL");
    assert_eq!(LanguageId::builtin(path), Some(LanguageId::Idl));
    let src = "sequenceable org.demo.Person;\ninterface org.demo.Service { int Lookup([in] String name, [out] Person person); }";
    assert!(lsp.lint_document(path, src).unwrap().is_empty());
    let broken = src.replace("[out]", "[sideways]");
    assert!(!lsp.lint_document(path, &broken).unwrap().is_empty());
    let text = "/* 📝 */ function set(key: Missing);";
    let path = Path::new("test.taihe");
    let errors = lsp.lint_document(path, text).unwrap();
    assert_eq!(
        errors[0].range.unwrap().start,
        position_at(text, text.find("Missing").unwrap())
    );
    for invalid in [
        "struct Bad { a: ; }",
        "struct Bad { a: i32; a: i32; }",
        "function bad(): Map<String>;",
        "/* unclosed",
    ] {
        assert!(
            !lsp.lint_document(path, invalid).unwrap().is_empty(),
            "{invalid}"
        );
    }
}

#[cfg(unix)]
#[test]
fn generation_enables_ani_only_when_advertised_and_keeps_previous_bindings() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bin = root.join("toolchains/taihe/bin/taihec");
    fs::create_dir_all(bin.parent().unwrap()).unwrap();
    fs::create_dir_all(root.join("model")).unwrap();
    let model = root.join("model/types.taihe");
    let api = root.join("feed.taihe");
    fs::write(&model, MODEL).unwrap();
    fs::write(&api, API).unwrap();
    let settings = ToolchainSettings {
        sdk_path: Some(root.display().to_string()),
        ..Default::default()
    };
    let mut job = LanguageBuildRequest {
        root,
        toolchain: &settings,
        cancel: &false.into(),
        output: &mut |_| {},
    };
    let script = r#"#!/bin/sh
if [ "$1" = "--help" ]; then
    echo "{abi-header,cpp-user,ani-bridge}"
    exit 0
fi
[ "$1" = "-O" ] || exit 2
mkdir -p "$2"
printf '%s\n' "$@" > "$2/commands.txt"
"#;
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let args = root.join("build/generated/feed.taihe/cpp/commands.txt");
    for ani in [true, false] {
        if !ani {
            fs::write(&bin, script.replace(",ani-bridge", "")).unwrap();
        }
        let report = generate(&api, &mut job).unwrap();
        assert!(report.success);
        assert!(
            report
                .artifacts
                .iter()
                .any(|p| p.ends_with("model/types.d.ts"))
        );
        let args = fs::read_to_string(&args).unwrap();
        assert_eq!(args.contains("ani-bridge"), ani);
        assert!(
            args.lines()
                .any(|p| Path::new(p).ends_with("model.types.taihe"))
        );
        assert!(!args.lines().any(|a| a == "-I"));
    }
    let previous = fs::read_to_string(&args).unwrap();
    fs::write(&model, "struct Broken {").unwrap();
    assert!(generate(&api, &mut job).is_err());
    assert_eq!(fs::read_to_string(&args).unwrap(), previous);
    symlink(root.join("model"), root.join("escape")).unwrap();
    assert!(generate(&root.join("escape/types.taihe"), &mut job).is_err());
    assert!(generate(&root.join("model/../feed.taihe"), &mut job).is_err());
}
