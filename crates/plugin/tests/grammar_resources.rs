//! Package and trust-boundary checks. The language host separately validates
//! the parser exports and compiles the individual Tree-sitter queries.
use open_deveco_plugin::{PluginHost, api::PluginService, package_digest};
use std::{fs, path::Path, sync::Arc};
use tempfile::TempDir;

const MODULE: &[u8] = b"\0asm\x01\0\0\0";
const PERMISSION: &str = "permissions=['editor.read-document']";
const QUERIES: &str = r#"
grammar = "test_json-v1"
grammar_wasm = "lang/parser.wasm"
queries.highlights = "lang/highlights.scm"
queries.folds = "lang/folds.scm"
queries.outline = "lang/outline.scm"
queries.injections = "lang/injections.scm"
"#;

fn source() -> TempDir {
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("lang");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("parser.wasm"), MODULE).unwrap();
    for (role, query) in [
        ("highlights", "(string) @string"),
        ("folds", "(object) @fold"),
        ("outline", "(pair) @item"),
        ("injections", "(string) @injection.content"),
    ] {
        fs::write(dir.join(format!("{role}.scm")), query).unwrap();
    }
    src
}

fn manifest(dir: &Path, root: &str, languages: &[(&str, &str)]) {
    let mut body = format!(
        "id='example.lang'\nname='Parser'\nversion='1.0.0'\nschema_version=1\napi_version='1'\n{root}\n"
    );
    for (id, spec) in languages {
        body.push_str(&format!(
            "[[languages]]\nid='{id}'\nname='{id}'\nextensions=['{id}']\n{spec}\n"
        ));
    }
    fs::write(dir.join("extension.toml"), body).unwrap();
}

fn host(root: &TempDir) -> PluginHost {
    PluginHost::open(root.path().to_owned()).unwrap()
}

#[test]
fn grammar_only_packages_share_bytes_and_observe_workspace_approval_and_generations() {
    let src = source();
    manifest(
        src.path(),
        PERMISSION,
        &[("first", QUERIES), ("second", QUERIES)],
    );
    let profile = tempfile::tempdir().unwrap();
    let registry = host(&profile);
    let id = registry.install(src.path()).unwrap();
    let inactive = registry.catalog();
    assert!(inactive.languages.is_empty());
    assert!(
        registry
            .grammar_bytes(inactive.generation, "first")
            .is_err()
    );
    registry.set_workspace(Some(profile.path()));
    registry
        .enable_in_workspace(&id, registry.catalog().generation)
        .unwrap();
    let active = registry.catalog();
    assert_eq!(active.languages.len(), 2);
    for lang in &active.languages {
        assert_eq!(lang.queries.highlights, "(string) @string");
        assert_eq!(lang.queries.folds, "(object) @fold");
        assert_eq!(lang.queries.outline, "(pair) @item");
        assert_eq!(lang.queries.injections, "(string) @injection.content");
    }
    let bytes = registry.grammar_bytes(active.generation, "first").unwrap();
    assert_eq!(&*bytes, MODULE);
    let second = registry.grammar_bytes(active.generation, "second").unwrap();
    assert!(Arc::ptr_eq(&bytes, &second));
    for bad in ["lang/parser.wasm", "test_json-v1", "unknown"] {
        assert!(registry.grammar_bytes(active.generation, bad).is_err());
    }
    assert!(registry.grammar_bytes(0, "first").is_err());
    assert!(
        registry
            .grammar_bytes(inactive.generation, "first")
            .is_err()
    );
    registry.set_workspace(None);
    assert!(registry.grammar_bytes(active.generation, "first").is_err());
    assert!(
        registry
            .grammar_bytes(registry.catalog().generation, "first")
            .is_err()
    );
    registry.set_enabled(&id, true).unwrap();
    assert_eq!(
        &*registry
            .grammar_bytes(registry.catalog().generation, "second")
            .unwrap(),
        MODULE
    );
    registry.uninstall(&id).unwrap();
    assert!(
        registry
            .grammar_bytes(registry.catalog().generation, "first")
            .is_err()
    );
}

#[test]
fn invalid_reload_preserves_the_verified_copy_and_new_resources_change_the_digest() {
    let src = source();
    manifest(src.path(), PERMISSION, &[("sample", QUERIES)]);
    let profile = tempfile::tempdir().unwrap();
    let registry = host(&profile);
    let id = registry.install(src.path()).unwrap();
    registry.set_enabled(&id, true).unwrap();
    let old = registry.catalog().generation;
    let original = package_digest(src.path()).unwrap();
    let wasm = src.path().join("lang/parser.wasm");
    fs::write(&wasm, b"not a module").unwrap();
    assert!(registry.reload(&id).is_err());
    assert_eq!(registry.catalog().generation, old);
    assert_eq!(&*registry.grammar_bytes(old, "sample").unwrap(), MODULE);

    let replacement = wat::parse_str("(module (memory 1))").unwrap();
    fs::write(&wasm, &replacement).unwrap();
    let revised = package_digest(src.path()).unwrap();
    assert_ne!(original, revised);
    fs::write(src.path().join("lang/highlights.scm"), "(number) @number").unwrap();
    let digest = package_digest(src.path()).unwrap();
    assert_ne!(revised, digest);
    registry.reload(&id).unwrap();
    assert!(registry.grammar_bytes(old, "sample").is_err());
    drop(registry);
    drop(src);

    let registry = host(&profile);
    let installed = registry.catalog();
    assert_eq!(installed.languages[0].queries.highlights, "(number) @number");
    let file = profile
        .path()
        .join("packages")
        .join(digest)
        .join("lang/parser.wasm");
    fs::write(file, MODULE).unwrap();
    // A lookup reads the verified bytes, without going back to mutable disk.
    assert_eq!(
        &*registry
            .grammar_bytes(installed.generation, "sample")
            .unwrap(),
        replacement.as_slice()
    );
    drop(registry);
    let reopened = host(&profile);
    let catalog = reopened.catalog();
    assert!(catalog.plugins[0].error.is_some());
    assert!(
        reopened
            .grammar_bytes(catalog.generation, "sample")
            .is_err()
    );
}

#[test]
fn host_grammars_and_text_resources_preserve_legacy_permissions() {
    let src = source();
    fs::write(src.path().join("lang/syntax.json"), "{}").unwrap();
    manifest(
        src.path(),
        "",
        &[
            (
                "ark",
                "grammar='arkts'",
            ),
            ("ns", "grammar='typescript'"),
            ("rules", "grammar_file='lang/syntax.json'"),
            (
                "query",
                "grammar='arkts'\nqueries.highlights='lang/highlights.scm'",
            ),
        ],
    );
    let root = tempfile::tempdir().unwrap();
    let registry = host(&root);
    registry.install(src.path()).unwrap();
    let catalog = registry.catalog();
    assert!(catalog.plugins[0].enabled);
    assert!(catalog.languages[0].queries.highlights.is_empty());
    assert_eq!(catalog.languages[1].grammar, "typescript");
    assert_eq!(catalog.languages[2].grammar_source, "{}");
    assert_eq!(catalog.languages[3].queries.highlights, "(string) @string");
    for lang in &catalog.languages {
        assert!(
            registry
                .grammar_bytes(catalog.generation, &lang.id)
                .is_err()
        );
    }
    manifest(src.path(), "", &[("sample", QUERIES)]);
    assert!(
        package_digest(src.path())
            .unwrap_err()
            .contains("editor.read-document")
    );
}

#[test]
fn reject_unsafe_names_ambiguous_roles_non_core_wasm_and_non_utf8_queries() {
    let src = source();
    let dir = src.path();
    fs::write(dir.join("parser.wasm"), MODULE).unwrap();
    fs::write(dir.join("lang/parser.bin"), MODULE).unwrap();
    fs::write(dir.join("lang/highlights.txt"), "(number) @number").unwrap();
    for spec in [
        QUERIES.replace("test_json-v1", ""),
        QUERIES.replace("test_json-v1", "../json"),
        QUERIES.replace("test_json-v1", "a.b"),
        QUERIES.replace("test_json-v1", "é"),
        QUERIES.replace("lang/parser.wasm", "lang/../parser.wasm"),
        QUERIES.replace("lang/parser.wasm", "lang/parser.bin"),
        QUERIES.replace("highlights.scm", "highlights.txt"),
        QUERIES.replace("folds.scm", "highlights.scm"),
        QUERIES.replace("lang/folds.scm", "lang/../lang/folds.scm"),
        format!("{QUERIES}highlights='(string) @string'"),
        format!("{QUERIES}grammar_file='lang/highlights.scm'"),
    ] {
        manifest(dir, PERMISSION, &[("sample", &spec)]);
        assert!(package_digest(dir).is_err(), "{spec}");
    }
    manifest(dir, PERMISSION, &[("sample", QUERIES)]);
    for bad in [
        vec![0; 8],
        MODULE[..4].to_vec(),
        wat::parse_str("(component)").unwrap(),
    ] {
        fs::write(dir.join("lang/parser.wasm"), bad).unwrap();
        assert!(package_digest(dir).is_err());
    }
    fs::write(dir.join("lang/parser.wasm"), MODULE).unwrap();
    fs::write(dir.join("lang/folds.scm"), [0xff]).unwrap();
    assert!(package_digest(dir).unwrap_err().contains("UTF-8"));
}

#[test]
fn resource_limits_are_inclusive_and_apply_per_file() {
    let src = source();
    let dir = src.path();
    manifest(dir, PERMISSION, &[("sample", QUERIES)]);
    let resize = |name: &str, len| {
        fs::OpenOptions::new()
            .write(true)
            .open(dir.join(name))
            .unwrap()
            .set_len(len)
            .unwrap()
    };
    resize("lang/outline.scm", 512 * 1024);
    assert!(package_digest(dir).is_ok());
    resize("lang/outline.scm", 512 * 1024 + 1);
    assert!(package_digest(dir).unwrap_err().contains("size limit"));
    resize("lang/outline.scm", 32);
    resize("lang/parser.wasm", 12 * 1024 * 1024);
    assert!(package_digest(dir).is_ok());
    resize("lang/parser.wasm", 12 * 1024 * 1024 + 1);
    assert!(package_digest(dir).unwrap_err().contains("size limit"));
}

#[cfg(unix)]
#[test]
fn grammar_modules_and_queries_never_follow_symlinks() {
    use std::os::unix::fs::symlink;
    for path in ["lang/parser.wasm", "lang/folds.scm"] {
        let src = source();
        manifest(src.path(), PERMISSION, &[("sample", QUERIES)]);
        let file = src.path().join(path);
        let real = src.path().join("original");
        fs::rename(&file, &real).unwrap();
        symlink(real, file).unwrap();
        assert!(package_digest(src.path()).unwrap_err().contains("Symlink"));
    }
}
