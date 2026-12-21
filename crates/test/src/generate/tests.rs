use super::*;
use open_deveco_core::{ModuleInfo, ModuleKind};
use serde_json::Value;

fn fixture() -> (tempfile::TempDir, ProjectInfo, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = canonicalize_clean(temp.path()).unwrap();
    let module = root.join("nested/app");
    fs::create_dir_all(module.join("src/main/ets/common")).unwrap();
    let project = ProjectInfo {
        name: "demo".into(),
        root,
        bundle_name: Some("test.org".into()),
        arkui_x: None,
        modules: vec![ModuleInfo {
            name: "entry".into(),
            root: module.clone(),
            kind: ModuleKind::Entry,
            targets: vec![],
            abilities: vec!["FirstAbility".into()],
            device_types: vec![],
        }],
        products: vec![],
        build_modes: vec![],
    };
    (temp, project, module)
}

fn checked(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &text, SourceType::ets()).parse();
    assert!(
        parsed.diagnostics.is_empty(),
        "{text}\n{:?}",
        parsed.diagnostics
    );
    text
}

fn json(path: &Path) -> Value {
    json5::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn ui_test_uses_module_launch_ability_and_selected_arkui_id() {
    let (_temp, p, m) = fixture();
    let file = m.join("src/main/ets/common/Page.ets");
    fs::write(
        m.join("src/main/module.json5"),
        "{module:{mainElement:'RealAbility'}}",
    )
    .unwrap();
    fs::write(
        &file,
        r#"@Entry
@Component
struct Page {
  build() {
    Column() {
      Text('Hello').id('greeting')
    }
  }
}
"#,
    )
    .unwrap();
    let before = fs::read(&file).unwrap();
    let generated = create_ui(&p, &file, 6).unwrap();
    assert!(generated.ends_with("src/ohosTest/ets/test/PageUITest.test.ets"));
    let code = checked(&generated);
    for needle in [
        "from '@kit.TestKit'",
        "getArguments().bundleName",
        "RealAbility",
        "Driver.create()",
        "ON.id(\"greeting\")",
        "await driver.waitForComponent",
        "assertComponentExist",
    ] {
        assert!(code.contains(needle), "{code}");
    }
    assert!(!code.contains("FirstAbility") && !code.contains("import { Page }"));
    let list = generated.with_file_name("List.test.ets");
    let original = checked(&list);
    assert!(original.contains("PageUITest();"));
    assert!(create_ui(&p, &file, 6).is_err());
    assert_eq!(checked(&list), original);
    assert_eq!(fs::read(&file).unwrap(), before);
    assert!(
        crate::discover::discover(&p)
            .unwrap()
            .iter()
            .any(|s| s.name == "PageUITest" && s.kind == TestKind::OhosInstrumentTest)
    );
    assert!(!m.join("src/mock").exists());
}

#[test]
fn hamock_handles_typescript_async_and_private_types_and_preserves_user_settings() {
    let (_temp, p, m) = fixture();
    let source = m.join("src/main/ets/common/Repo.ts");
    fs::write(&source,"interface Request { id: number }\nexport default class Repo {\n load(req: Request): Promise<Request[]> { return Promise.resolve([req]); }\n static names(keys: string[]): string[] { return keys; }\n private secret(): void {}\n}").unwrap();
    let manifest = p.root.join("oh-package.json5");
    fs::write(
        &manifest,
        "{ /* existing settings */ devDependencies: {'@ohos/hypium':'1.0.19'} }",
    )
    .unwrap();
    let folder = m.join("src/mock");
    fs::create_dir_all(&folder).unwrap();
    let config = folder.join("mock-config.json5");
    fs::write(
        &config,
        "{ // custom binding\n 'libother.so': {source:'src/mock/other.ets'}, }",
    )
    .unwrap();
    let result = create(&p, &source, 3, TestKind::LocalTest, true).unwrap();
    let code = checked(&result);
    for needle in [
        "@ohos/hamock",
        "new MockKit()",
        "mocker.mockFunc(subject, subject.load)",
        "when(mocked)(arg0).afterReturn(expected)",
        "expect(subject.load(arg0))",
        "MockRepo.names(arg0)",
    ] {
        assert!(code.contains(needle), "{code}");
    }
    assert!(result.ends_with("src/test/RepoMockTest.test.ets"));
    let mock = checked(&folder.join("Repo.mock.ets"));
    assert!(
        mock.contains("Promise<Object[]>") && mock.contains("names(keys: string[]): string[]"),
        "{mock}"
    );
    assert!(!mock.contains("secret") && !mock.contains("TODO"));
    assert!(mock.contains("export default MockRepo;"));
    assert_eq!(
        json(&config)["common/Repo.ts"]["source"],
        "src/mock/Repo.mock.ets"
    );
    assert_eq!(json(&config)["libother.so"]["source"], "src/mock/other.ets");
    assert!(
        fs::read_to_string(config)
            .unwrap()
            .contains("// custom binding")
    );
    assert_eq!(json(&manifest)["devDependencies"]["@ohos/hamock"], "1.0.0");
    assert!(
        fs::read_to_string(&manifest)
            .unwrap()
            .contains("/* existing settings */")
    );
    assert!(checked(&result.with_file_name("List.test.ets")).contains("RepoMockTest();"));
}

#[test]
fn exported_function_mock_forwards_arguments_and_preserves_existing_hamock_version() {
    let (_temp, p, m) = fixture();
    let source = m.join("src/main/ets/common/Calc.ets");
    fs::write(&source,"export function sum(x: number, y: number): number { return x + y; }\nexport function multiply(): void {}").unwrap();
    let manifest = m.join("oh-package.json5");
    let original = "{dependencies:{'@ohos/hamock':'^1.0.1'}}";
    fs::write(&manifest, original).unwrap();
    let code = checked(&create(&p, &source, 1, TestKind::LocalTest, true).unwrap());
    assert!(code.contains("import { sum as mapped } from '../main/ets/common/Calc'"));
    assert!(code.contains("expect(mapped).assertEqual(invoke)"));
    assert!(code.contains("expect(invoke(arg0, arg1)).assertEqual(expected)"));
    let stub = checked(&m.join("src/mock/sum.mock.ets"));
    assert!(stub.contains("return mocksum.sum(x, y);"));
    assert!(stub.contains("export * from '../main/ets/common/Calc'"));
    assert_eq!(fs::read_to_string(manifest).unwrap(), original);
    assert!(!p.root.join("oh-package.json5").exists());
}

#[test]
fn local_mock_accepts_unexported_component_v2_without_constructing_it() {
    let (_temp, p, m) = fixture();
    let source = m.join("src/main/ets/common/Panel.ets");
    fs::write(&source,"@ComponentV2\nstruct Panel {\n tap(label:string): boolean { return true; }\n build() { Text('hi') }\n}").unwrap();
    let test = checked(&create(&p, &source, 3, TestKind::LocalTest, true).unwrap());
    assert!(test.contains("new MockPanel()") && test.contains("subject.tap(arg0)"));
    assert!(!test.contains("new Panel()"));
    let mock = checked(&m.join("src/mock/Panel.mock.ets"));
    assert!(mock.contains("tap(label: string): boolean"));
    assert!(!mock.contains("export *"));
}

#[test]
fn conflicting_bindings_or_existing_stubs_cannot_replace_files() {
    let (_temp, p, m) = fixture();
    let source = m.join("src/main/ets/common/Calc.ets");
    fs::write(&source, "export function sum(): number { return 1; }").unwrap();
    let folder = m.join("src/mock");
    fs::create_dir_all(&folder).unwrap();
    let config = folder.join("mock-config.json5");
    let list = m.join("src/test/List.test.ets");
    let test = m.join("src/test/sumMockTest.test.ets");
    for value in [
        "{'common/Calc.ets':{source:'src/mock/owned.ets'}}",
        "[]",
        "{ invalid }",
    ] {
        fs::write(&config, value).unwrap();
        assert!(create(&p, &source, 1, TestKind::LocalTest, true).is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), value);
        assert!(!list.exists() && !test.exists());
    }
    fs::write(&config, "{}").unwrap();
    let mock = folder.join("sum.mock.ets");
    fs::write(&mock, "owned").unwrap();
    assert!(create(&p, &source, 1, TestKind::LocalTest, true).is_err());
    assert!(!list.exists() && !test.exists());
    assert_eq!(fs::read_to_string(mock).unwrap(), "owned");
}

#[test]
fn late_index_conflict_rolls_back_new_files_and_existing_mapping_only() {
    let (_temp, p, _) = fixture();
    let stub = p.root.join("Stub.ets");
    let map = p.root.join("mock-config.json5");
    let list = p.root.join("List.test.ets");
    fs::write(&map, "old").unwrap();
    fs::write(&list, "external edit").unwrap();
    let changes = [
        Change::new(stub.clone(), None, "test".into()),
        Change::new(map.clone(), Some("old".into()), "next".into()),
        Change::new(list.clone(), Some("previous".into()), "ours".into()),
    ];
    assert!(files::publish(&p.root, &changes).is_err());
    assert!(!stub.exists());
    assert_eq!(fs::read_to_string(map).unwrap(), "old");
    assert_eq!(fs::read_to_string(list).unwrap(), "external edit");
}

#[cfg(unix)]
#[test]
fn generation_never_follows_a_mock_output_or_manifest_symlink() {
    let (_temp, p, m) = fixture();
    let outside = tempfile::tempdir().unwrap();
    let source = m.join("src/main/ets/common/Demo.ts");
    fs::write(&source, "export class Demo { sum(): number { return 0; } }").unwrap();
    let folder = m.join("src/mock");
    std::os::unix::fs::symlink(outside.path(), &folder).unwrap();
    assert!(create(&p, &source, 1, TestKind::LocalTest, true).is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    fs::remove_file(&folder).unwrap();
    let manifest = outside.path().join("oh-package.json5");
    fs::write(&manifest, "{}").unwrap();
    std::os::unix::fs::symlink(&manifest, p.root.join("oh-package.json5")).unwrap();
    assert!(create(&p, &source, 1, TestKind::LocalTest, true).is_err());
    assert_eq!(fs::read_to_string(manifest).unwrap(), "{}");
    assert!(!m.join("src/test/DemoMockTest.test.ets").exists());
}
