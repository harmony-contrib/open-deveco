use super::*;
use open_deveco_core::{LspService, ToolchainSettings};

fn selected_text(text: &str, part: &str) -> TextRange {
    let start = text.find(part).unwrap();
    TextRange {
        start: position(text, start),
        end: position(text, start + part.len()),
    }
}

fn preview(text: &str, part: &str, action: ArkAction, param: &str) -> CoreResult<String> {
    let mut plan = LspManager::in_process().ark_refactor(
        Path::new("Main.ets"),
        text,
        selected_text(text, part),
        action,
        param,
    )?;
    Ok(plan.changes.remove(0).after)
}

#[test]
fn async_static_and_top_level_extraction_preserve_receivers_and_returns() {
    let text = "class Meter { static calc(n: number) { return n + 1; } }";
    let code = preview(text, "n + 1", Method, "delta").unwrap();
    assert!(code.contains("return Meter.delta(n);"), "{code}");
    assert!(code.contains("static delta(n: number)"), "{code}");
    let text = "async function read(id: number) { return await fetchData(id); }";
    let code = preview(text, "return await fetchData(id);", Method, "load").unwrap();
    assert!(code.contains("return await load(id);"), "{code}");
    assert!(code.contains("async function load(id: number)"), "{code}");
    assert!(code.contains("return await fetchData(id);"), "{code}");
    let text = "class M { async run() { await task(); } }";
    let code = preview(text, "await task();", Method, "step").unwrap();
    assert!(code.contains("await this.step();"), "{code}");
    assert!(code.contains("async step()"), "{code}");
    assert!(
        preview(
            "function f(x: number) { x += 2; }",
            "x += 2;",
            Method,
            "unsafeWrite"
        )
        .is_err()
    );
}

#[test]
fn constructor_forwards_required_and_optional_parameters_before_own_fields() {
    let code = "class Base { constructor(private id: number, title?: string) {} }\nclass Child extends Base { count: number; }";
    let after = preview(code, "count", Constructor, "").unwrap();
    assert!(
        after.contains("constructor(id: number, count: number, title?: string)"),
        "{after}"
    );
    assert!(
        after.contains("super(id, title)\n    this.count = count"),
        "{after}"
    );
    assert!(preview(&after, "count", Constructor, "").is_err());
    assert!(
        preview(
            "class Unsafe extends Unknown { id: string; }",
            "id",
            Constructor,
            ""
        )
        .is_err()
    );
}

#[test]
fn sdk_overrides_follow_kit_aliases_select_multiple_and_import_parameter_types() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    let sdk = tmp.path().join("sdk");
    let api = sdk.join("26/ets/api");
    let kit = sdk.join("26/ets/kits");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&api).unwrap();
    fs::create_dir_all(&kit).unwrap();
    fs::write(
        root.join("build-profile.json5"),
        "{app:{compileSdkVersion:26}}",
    )
    .unwrap();
    fs::write(
        api.join("@ohos.app.ability.Want.d.ts"),
        "export default class Want {}",
    )
    .unwrap();
    fs::write(
        api.join("@ohos.app.ability.Ability.d.ts"),
        "export default class Ability { onBackground(): void; }",
    )
    .unwrap();
    let sdk_text = "import Ability from '@ohos.app.ability.Ability';\nimport Want from '@ohos.app.ability.Want';\nexport default class UIAbility extends Ability {\n readonly context: string;\n private internal(): void;\n static helper(): void;\n onCreate(want: Want): void;\n onDestroy(): void | Promise<void>;\n onForeground(): void;\n}";
    let base = api.join("@ohos.app.ability.UIAbility.d.ts");
    fs::write(&base, sdk_text).unwrap();
    fs::write(kit.join("@kit.AbilityKit.d.ts"),"import UIAbility from '@ohos.app.ability.UIAbility';\nimport Want from '@ohos.app.ability.Want';\nexport { UIAbility, Want };").unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(
        &root,
        &ToolchainSettings {
            sdk_path: Some(sdk.to_string_lossy().into_owned()),
            ..Default::default()
        },
    );
    let text = "import { UIAbility as Base } from '@kit.AbilityKit';\nclass EntryAbility extends Base {\n  onForeground(): void {}\n}";
    let source = root.join("EntryAbility.ets");
    let at = selected_text(text, "onForeground");
    let choices = lsp.refactor_options(&source, text, at, Override).unwrap();
    assert_eq!(
        choices.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
        [
            "UIAbility.context",
            "UIAbility.onCreate",
            "UIAbility.onDestroy",
            "Ability.onBackground",
            "Object.toString",
            "Object.toLocaleString",
            "Object.valueOf",
            "Object.hasOwnProperty",
            "Object.isPrototypeOf",
            "Object.propertyIsEnumerable"
        ]
    );
    assert!(choices[0].field);
    assert_eq!(choices[1].label, "onCreate(want: Want): void");
    assert!(
        lsp.ark_refactor(&source, text, at, Override, "UIAbility.internal")
            .is_err()
    );
    let plan = lsp
        .ark_refactor(
            &source,
            text,
            at,
            Override,
            "UIAbility.onCreate\nUIAbility.onDestroy\nAbility.onBackground\nObject.hasOwnProperty",
        )
        .unwrap();
    assert_eq!(plan.changes.len(), 1);
    let code = &plan.changes[0].after;
    assert!(
        code.lines()
            .any(|s| s.starts_with("import ") && s.contains("Want")),
        "{code}"
    );
    assert!(code.contains("super.onCreate(want)"), "{code}");
    assert!(code.contains("return super.onDestroy()"), "{code}");
    assert!(code.contains("super.onBackground()"), "{code}");
    assert!(code.contains("return super.hasOwnProperty(v)"), "{code}");
    assert_eq!(fs::read_to_string(base).unwrap(), sdk_text);
}

#[test]
fn surround_validates_node_boundaries_and_preserves_multiline_indentation() {
    let text = "function f() {\r\n  run();\r\n  finish();\r\n}";
    let after = preview(text, "run();\r\n  finish();", Surround, "try").unwrap();
    assert!(
        after.contains("try {\r\n    run();\r\n    finish();\r\n  } catch (error)"),
        "{after}"
    );
    let after = preview(text, "run();", Surround, "if").unwrap();
    assert!(after.contains("if (true) {"), "{after}");
    assert!(preview(text, "run();", Surround, "Row").is_err());
    assert!(preview(text, "run(", Surround, "try").is_err());
    let ui = "@Component\nstruct Page {\n  build() {\n    Text('Go')\n  }\n}";
    for key in ["Column", "Row", "Stack"] {
        let code = preview(ui, "Text('Go')", Surround, key).unwrap();
        assert!(
            code.contains(&format!("{key}() {{\n      Text('Go')\n    }}")),
            "{code}"
        );
    }
    assert!(
        preview(
            "function f(){ const n = 1; use(n); }",
            "const n = 1;",
            Surround,
            "if"
        )
        .is_err()
    );
}

#[test]
fn inline_uses_bindings_not_strings_or_shadowed_names() {
    let text = "const n = 3; function keep(n: number) { return n; } const answer = 2 * n;";
    let code = preview(text, "n = 3", Inline, "").unwrap();
    assert!(code.contains("return n;"), "{code}");
    assert!(code.contains("2 * (3)"), "{code}");
    let code = preview(
        "function plus(n: number) { return n + 1; } const answer = plus(4);",
        "plus",
        Inline,
        "",
    )
    .unwrap();
    assert!(code.contains("answer = (4 + 1)"), "{code}");
    let text = "@Component\nstruct Page {\n  @Builder\n  paint(name: string) {\n    Text(name)\n  }\n  build() {\n    this.paint('Hello')\n  }\n}";
    let code = preview(text, "paint", Inline, "").unwrap();
    assert!(code.contains("Text('Hello')"), "{code}");
    assert!(
        !code.contains("paint") && !code.contains("@Builder"),
        "{code}"
    );
    for (code, id) in [
        ("let x=1; x++; use(x);", "x"),
        ("let x=side(); use(x);", "x"),
        (
            "function inc(n:number){ return ++n; } let x=1; inc(x);",
            "inc",
        ),
        ("function first(){ return arguments[0]; } first();", "first"),
        (
            "function twice(n:number){return n+n;} twice(side());",
            "twice",
        ),
    ] {
        assert!(preview(code, id, Inline, "").is_err(), "{code}")
    }
}

#[test]
fn delete_and_change_signature_consider_closed_files_imported_under_an_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("math.ets");
    let client = root.join("main.ets");
    let text = "export function sub(a: number, b: number): number { return a - b; }";
    let consumer = "import { sub as minus } from './math';\nconst x = minus(9, 4);";
    fs::write(&src, text).unwrap();
    fs::write(&client, consumer).unwrap();
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let at = selected_text(text, "sub");
    let initial = lsp
        .refactor_options(&src, text, at, ChangeSignature)
        .unwrap();
    assert_eq!(initial[0].label, "sub(a: number, b: number): number");
    let error = lsp
        .ark_refactor(&src, text, at, SafeDelete, "")
        .unwrap_err();
    assert!(error.to_string().contains("main.ets"), "{error}");
    let plan = lsp
        .ark_refactor(
            &src,
            text,
            at,
            ChangeSignature,
            "subtract(b: number, a: number): number",
        )
        .unwrap();
    assert_eq!(plan.changes.len(), 2);
    let changed = plan.changes.iter().find(|c| c.path == client).unwrap();
    assert!(changed.after.contains("subtract as minus"), "{changed:?}");
    assert!(changed.after.contains("minus(4, 9)"), "{changed:?}");
    assert_eq!(fs::read_to_string(client).unwrap(), consumer);
    assert!(preview("const used = 1; show(used);", "used", SafeDelete, "").is_err());
    assert_eq!(
        preview("const unused = 1;", "unused", SafeDelete, "").unwrap(),
        ""
    );
    assert!(
        preview(
            "function f(n:number){return n;} f(side());",
            "f(",
            ChangeSignature,
            "f()"
        )
        .is_err()
    );
    let code = preview(
        "function calc(a:number){return a;} calc(3);",
        "calc",
        ChangeSignature,
        "calc(value: number, limit?: number)",
    )
    .unwrap_err();
    assert!(!code.to_string().is_empty());
}

#[test]
fn move_symbol_builds_a_new_module_and_preserves_existing_exports_without_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("source.ets");
    let text = "import { inc } from './other';\n/** Add one. */\nexport function plus(x: number) { return inc(x); }\nconst answer = plus(1);";
    fs::write(&src, text).unwrap();
    fs::write(
        root.join("other.ets"),
        "export function inc(n: number) { return n + 1; }",
    )
    .unwrap();
    fs::create_dir(root.join("utils")).unwrap();
    let dst = root.join("utils/plus.ets");
    let lsp = LspManager::in_process();
    lsp.configure_workspace(root, &Default::default());
    let sel = selected_text(text, "plus");
    let plan = lsp
        .ark_refactor(&src, text, sel, MoveSymbol, "utils/plus.ets")
        .unwrap();
    assert_eq!(plan.changes.len(), 2);
    assert!(
        plan.changes[0]
            .after
            .contains("import { plus } from './utils/plus'")
    );
    assert!(
        plan.changes[0]
            .after
            .contains("export { plus } from './utils/plus'")
    );
    assert!(plan.changes[1].before.is_none());
    assert!(
        plan.changes[1].after.contains("from '../other'"),
        "{:?}",
        plan.changes
    );
    assert!(
        plan.changes[1]
            .after
            .contains("/** Add one. */\nexport function plus")
    );
    assert!(!plan.changes[0].after.contains("Add one."));
    assert_eq!(fs::read_to_string(&src).unwrap(), text);
    assert!(!dst.exists());
    for invalid in [
        "source.ets",
        "../bad.ets",
        "oh_modules/dep.ets",
        "utils/plus.json",
    ] {
        assert!(
            lsp.ark_refactor(&src, text, sel, MoveSymbol, invalid)
                .is_err()
        );
    }
}
