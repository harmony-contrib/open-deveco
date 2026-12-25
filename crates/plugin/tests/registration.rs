use open_deveco_plugin::{PluginHost, api::PluginService};

mod support;
use std::{fs, path::Path};
use tempfile::TempDir;

fn fixture(id: &str, body: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    write_manifest(dir.path(), id, body);
    dir
}
fn write_manifest(dir: &Path, id: &str, body: &str) {
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id='{id}'\nname='Sample'\nversion='0.1.0'\napi_version='1'\nschema_version=1\n{body}"
        ),
    )
    .unwrap();
}
fn host() -> (TempDir, PluginHost) {
    let dir = tempfile::tempdir().unwrap();
    let host = PluginHost::open(dir.path().to_owned()).unwrap();
    (dir, host)
}
const THEME: &str = "themes=['theme.json']";
const LANGUAGE: &str = "[[languages]]\nid='sample'\nname='Sample'\nextensions=['sample']\n";
fn theme(dir: &Path, color: &str) {
    fs::write(
        dir.join("theme.json"),
        format!(r##"{{"name":"A","id":"sample.a","colors":{{"primary":"{color}"}}}}"##),
    )
    .unwrap();
}

#[test]
fn atomic_refresh_with_permission_upgrade_and_reversible_removal() {
    let (root, host) = host();
    let src = fixture("sample", THEME);
    theme(src.path(), "#005588");
    let id = host.install(src.path()).unwrap();
    assert!(host.install(src.path()).is_err());
    host.set_theme(Some("sample.a")).unwrap();
    let snapshot = host.catalog();
    theme(src.path(), "invalid");
    assert!(host.reload(&id).is_err());
    assert_eq!(host.catalog().generation, snapshot.generation);
    assert_eq!(host.catalog().themes[0].colors["primary"], "#005588");
    write_manifest(src.path(), "renamed", THEME);
    assert!(host.reload(&id).is_err());
    write_manifest(
        src.path(),
        "sample",
        &format!("permissions=['editor.read-selection']\n{THEME}"),
    );
    theme(src.path(), "#abcdef");
    host.reload(&id).unwrap();
    assert!(!host.catalog().plugins[0].enabled);
    assert!(host.catalog().themes.is_empty() && host.catalog().active_theme.is_none());
    host.set_enabled(&id, true).unwrap();
    assert_eq!(host.catalog().themes[0].colors["primary"], "#abcdef");
    assert_eq!(snapshot.themes[0].colors["primary"], "#005588");
    host.set_theme(Some("sample.a")).unwrap();
    drop(host);
    let host = PluginHost::open(root.path().to_owned()).unwrap();
    assert_eq!(host.catalog().active_theme.as_deref(), Some("sample.a"));
    host.set_enabled(&id, false).unwrap();
    assert!(host.catalog().active_theme.is_none());
    host.uninstall(&id).unwrap();
    assert!(src.path().join("extension.toml").exists());
    assert!(
        root.path()
            .join("packages")
            .read_dir()
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn package_copy_outlives_source_and_detects_tampering_without_blocking_other_plugins() {
    let (root, host) = host();
    let src = fixture("sample", THEME);
    theme(src.path(), "#ffffff");
    host.install(src.path()).unwrap();
    let copy = root
        .path()
        .join("packages")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    drop(src);
    let lang = fixture("other", LANGUAGE);
    host.install(lang.path()).unwrap();
    assert_eq!(host.catalog().themes.len(), 1);
    assert!(host.reload("sample").is_err());
    drop(host);
    theme(&copy, "#112233");
    let host = PluginHost::open(root.path().to_owned()).unwrap();
    let snapshot = host.catalog();
    assert!(
        snapshot
            .plugins
            .iter()
            .any(|p| p.id == "sample" && !p.enabled && p.error.is_some())
    );
    assert!(snapshot.themes.is_empty());
    assert_eq!(
        snapshot
            .language_for_path(Path::new("foo.SAMPLE"))
            .unwrap()
            .id,
        "sample"
    );
    host.uninstall("sample").unwrap();
    assert_eq!(host.catalog().plugins.len(), 1);
}

#[test]
fn conflict_does_not_publish_or_drop_an_active_provider() {
    let (_dir, host) = host();
    let src = fixture("first", LANGUAGE);
    let other = fixture("second", LANGUAGE);
    host.install(src.path()).unwrap();
    assert!(host.install(other.path()).is_err());
    host.set_enabled("first", false).unwrap();
    host.install(other.path()).unwrap();
    assert!(host.set_enabled("first", true).is_err());
    assert_eq!(host.catalog().languages[0].plugin_id, "second");
    for _ in 0..3 {
        host.reload("second").unwrap();
    }
    assert_eq!(host.catalog().languages.len(), 1);
}

#[test]
fn invalid_inputs_do_not_change_registry() {
    let (_dir, host) = host();
    let before = host.catalog().generation;
    for bad in [
        "permissions=['network']",
        "themes=['../theme.json']",
        "themes=['/etc/passwd']",
        "themes=['C:\\bad.json']",
        "component='bad.wasm'",
        "unknown='field'",
        "[[commands]]\nid='other.bad'\ntitle='X'",
        "[[menus]]\ncommand='missing'\nlocation='editor.context'",
        "[[languages]]\nid='bad'\nname='Bad'\nextensions=['foo']\nserver=true",
        "[[languages]]\nid='bad'\nname='Bad'\nextensions=['foo']\nproviders=['hover']",
    ] {
        let src = fixture("sample", bad);
        assert!(host.install(src.path()).is_err(), "accepted {bad}");
    }
    let src = fixture("sample", "");
    for bad in ["schema_version=2", "api_version='100'"] {
        fs::write(
            src.path().join("extension.toml"),
            format!("id='sample'\nname='Sample'\nversion='1.0.0'\n{bad}\n"),
        )
        .unwrap();
        assert!(host.install(src.path()).is_err());
    }
    assert_eq!(before, host.catalog().generation);
}

#[test]
fn concurrent_profile_writers_do_not_clobber_the_active_registry() {
    let (root, first) = host();
    let other = PluginHost::open(root.path().to_owned()).unwrap();
    let src = fixture("a", LANGUAGE);
    first.install(src.path()).unwrap();
    let src = fixture("b", "");
    // A stale writer merges the profile committed by the first host instead
    // of rejecting the edit. Both installations survive the merge.
    other.install(src.path()).unwrap();
    let merged = PluginHost::open(root.path().to_owned()).unwrap();
    let ids = merged
        .catalog()
        .plugins
        .iter()
        .map(|plugin| plugin.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["a", "b"]);
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_and_preserves_non_unicode_source_paths() {
    use std::os::unix::{ffi::OsStringExt, fs::symlink};
    let (root, host) = host();
    let src = fixture("sample", THEME);
    theme(src.path(), "#004488");
    let raw = std::ffi::OsString::from_vec(vec![b'x', 0xff]);
    let encoded = serde_json::to_vec(&raw).unwrap();
    assert_eq!(
        serde_json::from_slice::<std::ffi::OsString>(&encoded).unwrap(),
        raw
    );
    // APFS rejects non UTF-8 filenames. Still verify the registry encoding above.
    let dir = src.path().join(if cfg!(target_os = "macos") {
        std::ffi::OsString::from("示例")
    } else {
        raw
    });
    fs::create_dir(&dir).unwrap();
    write_manifest(&dir, "sample", THEME);
    symlink(src.path().join("theme.json"), dir.join("theme.json")).unwrap();
    assert!(host.install(&dir).is_err());
    fs::remove_file(dir.join("theme.json")).unwrap();
    theme(&dir, "#654321");
    host.install(&dir).unwrap();
    drop(host);
    let host = PluginHost::open(root.path().to_owned()).unwrap();
    host.reload("sample").unwrap();
    assert_eq!(host.catalog().themes[0].colors["primary"], "#654321");
}

#[test]
fn workspace_grants_are_persistent_scoped_and_revocable() {
    let (dir, host) = host();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let src = fixture(
        "sample",
        &format!("permissions=['editor.read-document']\n{LANGUAGE}"),
    );
    host.install(src.path()).unwrap();
    assert!(
        host.enable_in_workspace("sample", host.catalog().generation)
            .is_err()
    );
    let stale = host.catalog().generation;
    host.set_workspace(Some(&a));
    assert!(host.enable_in_workspace("sample", stale).is_err());
    host.enable_in_workspace("sample", host.catalog().generation)
        .unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.authorized && plugin.enabled);
    assert!(plugin.workspace_authorized && plugin.workspace_only);
    assert!(!plugin.global_authorized);
    assert_eq!(plugin.workspace_grants, 1);
    assert_eq!(host.catalog().languages.len(), 1);

    host.set_workspace(Some(&b));
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(!plugin.authorized && !plugin.enabled);
    assert!(!plugin.workspace_authorized && !plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 1);
    assert!(host.catalog().languages.is_empty());
    host.enable_in_workspace("sample", host.catalog().generation)
        .unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.authorized && plugin.enabled && plugin.workspace_authorized);
    assert!(!plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 2);

    host.set_workspace(Some(&a));
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.authorized && plugin.enabled && plugin.workspace_authorized);
    assert!(!plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 2);
    assert_eq!(host.catalog().languages.len(), 1);

    drop(host);
    let host = PluginHost::open(dir.path().to_owned()).unwrap();
    assert!(host.catalog().languages.is_empty());
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(!plugin.authorized && !plugin.workspace_authorized);
    assert_eq!(plugin.workspace_grants, 2);
    host.set_workspace(Some(&a));
    assert_eq!(host.catalog().plugins[0].workspace_grants, 2);
    assert_eq!(host.catalog().languages.len(), 1);

    let stale = host.catalog().generation;
    host.set_workspace(Some(&b));
    assert!(host.disable_in_workspace("sample", stale).is_err());
    host.disable_in_workspace("sample", host.catalog().generation)
        .unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(!plugin.authorized && !plugin.workspace_authorized);
    assert!(!plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 1);
    assert!(host.catalog().languages.is_empty());

    host.set_workspace(Some(&a));
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.authorized && plugin.enabled && plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 1);
    assert_eq!(host.catalog().languages.len(), 1);

    host.set_enabled("sample", true).unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.global_authorized && plugin.authorized && plugin.enabled);
    assert!(!plugin.workspace_authorized && !plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 0);
    // Enabling in a project never downgrades or clears a global grant.
    host.enable_in_workspace("sample", host.catalog().generation)
        .unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.global_authorized && plugin.authorized);
    assert_eq!(plugin.workspace_grants, 0);
    assert!(
        host.disable_in_workspace("sample", host.catalog().generation)
            .is_err()
    );

    host.set_workspace(Some(&b));
    assert!(host.catalog().plugins[0].authorized);
    host.set_enabled("sample", false).unwrap();
    assert!(!host.catalog().plugins[0].authorized);
    host.set_workspace(Some(&a));
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(!plugin.authorized && !plugin.enabled);
    assert_eq!(plugin.workspace_grants, 0);
    assert!(host.catalog().languages.is_empty());
    host.set_workspace(None);
    assert!(
        host.disable_in_workspace("sample", host.catalog().generation)
            .is_err()
    );
}

#[test]
fn legacy_global_and_project_grants_migrate_without_resurrecting_access() {
    let (dir, host) = host();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let src = fixture(
        "sample",
        &format!("permissions=['editor.read-document']\n{LANGUAGE}"),
    );
    host.install(src.path()).unwrap();
    host.set_workspace(Some(&a));
    host.enable_in_workspace("sample", host.catalog().generation)
        .unwrap();
    drop(host);

    let file = dir.path().join("registry.json");
    let mut index: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    index["records"]["sample"]["enabled"] = serde_json::json!(true);
    index["records"]["sample"]["workspaces"] = serde_json::json!([
        serde_json::to_value(a.as_os_str().to_os_string()).unwrap(),
        serde_json::to_value(b.as_os_str().to_os_string()).unwrap(),
    ]);
    fs::write(&file, serde_json::to_vec(&index).unwrap()).unwrap();

    let host = PluginHost::open(dir.path().to_owned()).unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(plugin.global_authorized && plugin.authorized && plugin.enabled);
    assert!(!plugin.workspace_authorized && !plugin.workspace_only);
    assert_eq!(plugin.workspace_grants, 0);
    assert_eq!(host.catalog().languages.len(), 1);

    // Redundant project entries beside a global grant are dropped, not
    // restored as project grants after the global grant is revoked.
    host.set_enabled("sample", false).unwrap();
    host.set_workspace(Some(&a));
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert!(!plugin.authorized && !plugin.enabled);
    assert_eq!(plugin.workspace_grants, 0);
    assert!(host.catalog().languages.is_empty());
}

const PREFERENCES: &str = r#"
[[settings]]
key = "enabled"
title = "Enable warnings"
default = true
[[settings]]
key = "limit"
title = "Warning limit"
default = 2
min = 1
max = 5
[[settings]]
key = "color"
title = "Color"
default = "green"
choices = ["red", "green"]
"#;

#[test]
fn preferences_are_isolated_persistent_and_migrated_atomically() {
    use serde_json::json;
    let (profile, host) = host();
    let first = fixture("a", PREFERENCES);
    let second = fixture("b", PREFERENCES);
    host.install(first.path()).unwrap();
    host.install(second.path()).unwrap();
    let generation = host.catalog().generation;
    host.set_settings(
        "a",
        generation,
        [
            ("enabled".into(), json!(false)),
            ("limit".into(), json!(5)),
            ("color".into(), json!("green")),
        ]
        .into(),
    )
    .unwrap();
    assert!(
        host.set_settings("a", generation, Default::default())
            .is_err()
    );
    assert_eq!(host.catalog().plugins[0].values["enabled"], false);
    assert_eq!(host.catalog().plugins[1].values["enabled"], true);
    drop(host);
    let host = PluginHost::open(profile.path().into()).unwrap();
    assert_eq!(host.catalog().plugins[0].values["limit"], 5);
    let generation = host.catalog().generation;
    for (key, value) in [
        ("unknown", json!(true)),
        ("limit", json!(0)),
        ("enabled", json!(1)),
        ("color", json!("blue")),
    ] {
        assert!(
            host.set_settings("a", generation, [(key.into(), value)].into())
                .is_err()
        );
        assert_eq!(host.catalog().generation, generation);
    }
    write_manifest(
        first.path(),
        "a",
        &PREFERENCES.replace("max = 5", "max = 4"),
    );
    // A newer schema migrates compatible overrides instead of failing reload.
    host.reload("a").unwrap();
    assert_eq!(host.catalog().plugins[0].values["limit"], 4);
    write_manifest(
        first.path(),
        "a",
        &PREFERENCES.replace("default = \"green\"", "default = \"red\""),
    );
    host.reload("a").unwrap();
    assert_eq!(host.catalog().plugins[0].values["color"], "red");
    assert_eq!(host.catalog().plugins[0].values["limit"], 4);
    host.set_settings("a", host.catalog().generation, Default::default())
        .unwrap();
    assert_eq!(host.catalog().plugins[0].values["limit"], 2);
    assert_eq!(host.catalog().plugins[0].values["enabled"], true);
}

#[test]
fn malformed_schema_and_unrelated_grants_fail_at_install() {
    let (_profile, host) = host();
    for invalid in [
        format!("{PREFERENCES}\n{PREFERENCES}"),
        PREFERENCES.replace("max = 5", "max = 1"),
        PREFERENCES.replace("default = true", "default = []"),
        PREFERENCES.replace("default = \"green\"", "default = \"blue\""),
        PREFERENCES.replace("\"red\", \"green\"", "\"green\", \"green\""),
        "permissions=['extension.something.unrelated']".into(),
    ] {
        let dir = fixture("sample", &invalid);
        assert!(host.install(dir.path()).is_err(), "accepted {invalid}");
    }
}

#[test]
fn compatible_api_ranges_and_scoped_extension_grants() {
    let (_profile, host) = host();
    let dir = fixture("sample", "");
    let path = dir.path().join("extension.toml");
    let base = fs::read_to_string(&path).unwrap();
    for invalid in ["^2", "<1.0.0", "invalid"] {
        fs::write(
            &path,
            base.replace("api_version='1'", &format!("api_version='{invalid}'")),
        )
        .unwrap();
        assert!(host.install(dir.path()).is_err());
    }
    let body = r#"
permissions=["extension.tools.check"]
[[extensions]]
id="sample.inspect"
point="tools.check"
version=2
"#;
    fs::write(
        &path,
        base.replace("api_version='1'", "api_version='>=1.0, <2'") + body,
    )
    .unwrap();
    let id = host.install(dir.path()).unwrap();
    assert!(!host.catalog().has_permission(&id, "extension.tools.check"));
    host.set_enabled(&id, true).unwrap();
    assert!(host.catalog().has_permission(&id, "extension.tools.check"));
    assert_eq!(host.catalog().contributions("tools.check", 2).count(), 1);
    let upgraded = fs::read_to_string(&path)
        .unwrap()
        .replace("tools.check", "tools.review");
    fs::write(&path, upgraded).unwrap();
    host.reload(&id).unwrap();
    assert!(!host.catalog().has_permission(&id, "extension.tools.review"));
    assert!(host.catalog().extensions.is_empty());
}

#[test]
fn workspace_languages_require_separate_read_and_edit_grants() {
    let (_root, host) = host();
    for (permissions, missing) in [
        (
            "'editor.read-document','editor.edit-document'",
            "editor.read-workspace",
        ),
        (
            "'editor.read-document','editor.edit-document','editor.read-workspace'",
            "editor.edit-workspace",
        ),
    ] {
        let body =
            format!("permissions=[{permissions}]\n{LANGUAGE}workspace=true\nproviders=['rename']");
        let dir = fixture("sample", &body);
        let error = host.install(dir.path()).unwrap_err();
        assert!(error.contains(missing), "{error}");
    }
}

#[test]
fn discovers_user_resources_without_executing_or_shadowing_plugins() {
    let (_root, host) = host();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("sample");
    fs::create_dir(&source).unwrap();
    let resources = r#"themes=['theme.json']
[[extensions]]
id='sample.home'
point='project.template'
version=1
config={title='Home',index='@Entry @Component struct Home {}'}
[[extensions]]
id='sample.schema'
point='json5.schema'
version=1
config={filename='custom.json5',schema={type='object',required=['id']}}
"#;
    write_manifest(&source, "sample", resources);
    theme(&source, "#115599");
    assert_eq!(host.discover_declarative(dir.path()).unwrap(), ["sample"]);
    let catalog = host.catalog();
    assert_eq!(catalog.themes[0].colors["primary"], "#115599");
    assert_eq!(
        catalog
            .extensions
            .iter()
            .find_map(|e| e.project_template())
            .unwrap()
            .title,
        "Home"
    );
    assert!(
        catalog
            .extensions
            .iter()
            .any(|e| e.json5_schema().is_some())
    );
    assert!(host.discover_declarative(dir.path()).unwrap().is_empty());
    let duplicate = dir.path().join("copy");
    fs::create_dir(&duplicate).unwrap();
    theme(&duplicate, "#225588");
    write_manifest(&duplicate, "sample", THEME);
    assert!(host.discover_declarative(dir.path()).unwrap().is_empty());
    host.set_enabled("sample", false).unwrap();
    theme(&source, "#000000");
    host.discover_declarative(dir.path()).unwrap();
    assert!(host.catalog().extensions.is_empty());
    host.set_enabled("sample", true).unwrap();
    assert_eq!(host.catalog().themes[0].colors["primary"], "#000000");
    write_manifest(
        &source,
        "sample",
        &resources.replace("type='object'", "'$ref'='https://example.org/rule'"),
    );
    assert!(host.reload("sample").is_err());
    write_manifest(
        &source,
        "sample",
        &format!("permissions=['editor.read-document']\n{resources}"),
    );
    assert!(host.discover_declarative(dir.path()).unwrap().is_empty());
    assert!(
        host.catalog()
            .plugins
            .iter()
            .find(|p| p.id == "sample")
            .unwrap()
            .permissions
            .is_empty()
    );
}

const MODERN_SETTINGS: &str = r#"
[[settings]]
key = "enabled"
title = "Enable"
default = true
[[settings]]
key = "limit"
title = "Limit"
default = 2
min = 1
max = 5
section = "general"
order = 1
[[settings]]
key = "ratio"
title = "Ratio"
default = 0.5
min = 0.0
max = 1.0
section = "general"
subsection = "advanced"
order = 2
[[settings]]
key = "tags"
title = "Tags"
default = ["a"]
choices = ["a", "b", "c"]
section = "filters"
order = 3
[[settings]]
key = "extra"
title = "Extra"
default = []
items = "string"
[[settings]]
key = "token"
title = "Token"
default = ""
format = "password"
[[settings]]
key = "folder"
title = "Folder"
default = ""
format = "folder"
"#;

#[test]
fn workspace_settings_override_global_layer_and_migrate_gently() {
    use open_deveco_plugin::workspace_settings_path;
    use serde_json::json;
    let profile = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let source = fixture("layered", MODERN_SETTINGS);
    let host = PluginHost::open(profile.path().to_owned()).unwrap();
    host.set_workspace(Some(workspace.path()));
    host.install(source.path()).unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert_eq!(plugin.values["ratio"], json!(0.5));
    assert_eq!(plugin.values["tags"], json!(["a"]));
    let generation = host.catalog().generation;
    host.set_settings(
        "layered",
        generation,
        [
            ("limit".into(), json!(3)),
            ("ratio".into(), json!(0.75)),
            ("tags".into(), json!(["a", "b"])),
            ("token".into(), json!("global-token")),
        ]
        .into(),
    )
    .unwrap();
    let global = host.catalog().plugins[0].global_values.clone();
    assert_eq!(global["limit"], json!(3));
    assert_eq!(host.catalog().plugins[0].values["limit"], json!(3));
    host.set_workspace_settings(
        "layered",
        host.catalog().generation,
        [
            ("limit".into(), json!(4)),
            ("ratio".into(), json!(0.75)),
            ("tags".into(), json!(["c"])),
        ]
        .into(),
    )
    .unwrap();
    let catalog = host.catalog();
    let plugin = &catalog.plugins[0];
    assert_eq!(plugin.global_values["limit"], json!(3));
    assert_eq!(plugin.values["limit"], json!(4));
    assert_eq!(plugin.values["tags"], json!(["c"]));
    assert_eq!(plugin.global_values["tags"], json!(["a", "b"]));
    let file = workspace_settings_path(workspace.path());
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(raw["schema_version"], json!(1));
    assert_eq!(raw["plugins"]["layered"]["limit"], json!(4));
    assert!(raw["plugins"]["layered"].get("ratio").is_none());
    // A freshly opened host sees the workspace layer after selecting the project.
    let reopened = PluginHost::open(profile.path().to_owned()).unwrap();
    reopened.set_workspace(Some(workspace.path()));
    assert_eq!(reopened.catalog().plugins[0].values["limit"], 4);
    // Clearing workspace overrides inherits the global layer again.
    reopened
        .set_workspace_settings("layered", reopened.catalog().generation, Default::default())
        .unwrap();
    assert_eq!(reopened.catalog().plugins[0].values["limit"], 3);
    // A schema upgrade removes keys and clamps out-of-range numbers.
    reopened
        .set_workspace_settings(
            "layered",
            reopened.catalog().generation,
            [
                ("limit".into(), json!(5)),
                ("extra".into(), json!(["draft"])),
            ]
            .into(),
        )
        .unwrap();
    let upgraded = MODERN_SETTINGS.replace("max = 5", "max = 4")
        + "\n[[settings]]\nkey = \"newFlag\"\ntitle = \"New\"\ndefault = false\n";
    let trimmed = upgraded.replace(
        "[[settings]]\nkey = \"extra\"\ntitle = \"Extra\"\ndefault = []\nitems = \"string\"\n",
        "",
    );
    assert_ne!(trimmed, upgraded);
    write_manifest(source.path(), "layered", &trimmed);
    reopened.reload("layered").unwrap();
    let catalog = reopened.catalog();
    let plugin = &catalog.plugins[0];
    assert_eq!(plugin.values["limit"], 4);
    assert!(!plugin.values.contains_key("extra"));
    assert_eq!(plugin.values["newFlag"], false);
}

#[test]
fn catalog_change_events_and_dev_source_watch_reload_without_restart() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    write_manifest(source.path(), "sample", THEME);
    theme(source.path(), "#112233");
    let host = Arc::new(PluginHost::open(profile.path().to_owned()).unwrap());
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    host.subscribe_changes(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    host.install(source.path()).unwrap();
    assert!(seen.load(Ordering::SeqCst) >= 1);
    assert!(host.take_catalog_change().is_some());
    assert!(host.take_catalog_change().is_none());
    host.watch_dev_sources().unwrap();
    host.watch_profile().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    theme(source.path(), "#abcdef");
    while host.catalog().themes[0].colors["primary"] != "#abcdef" {
        assert!(
            Instant::now() < deadline,
            "dev extension was not reloaded automatically"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(seen.load(Ordering::SeqCst) >= 2);
}

#[test]
fn ui_extension_points_validate_configs_permissions_and_nested_action_groups() {
    use open_deveco_plugin::api::{Context, MenuEntry};

    let (root, host) = host();
    let wasm = support::component(serde_json::json!({"op":"context"}));
    let decorator = fixture(
        "sample",
        "component='plugin.wasm'\npermissions=['extension.ui.projectViewDecorator']\n\
[[extensions]]\nid='sample.decorate'\npoint='ui.projectViewDecorator'\nversion=1\nexecutable=true\n\
config={paths=['entry/src/main/ets']}\n",
    );
    fs::write(decorator.path().join("plugin.wasm"), &wasm).unwrap();
    host.install(decorator.path()).unwrap();
    host.set_enabled("sample", true).unwrap();
    assert!(
        host.catalog()
            .extensions
            .iter()
            .any(|e| e.point == "ui.projectViewDecorator")
    );

    let missing = fixture(
        "missing",
        "component='plugin.wasm'\n[[extensions]]\nid='missing.decorate'\npoint='ui.projectViewDecorator'\nversion=1\nexecutable=true\nconfig={}\n",
    );
    fs::write(missing.path().join("plugin.wasm"), &wasm).unwrap();
    assert!(
        host.install(missing.path())
            .unwrap_err()
            .contains("extension.ui.projectViewDecorator")
    );
    let bad_tree = fixture(
        "badtree",
        "component='plugin.wasm'\npermissions=['extension.ui.treeProvider']\n\
[[extensions]]\nid='badtree.tree'\npoint='ui.treeProvider'\nversion=1\nexecutable=true\nconfig={mode='view'}\n",
    );
    fs::write(bad_tree.path().join("plugin.wasm"), &wasm).unwrap();
    assert!(
        host.install(bad_tree.path())
            .unwrap_err()
            .contains("ui.treeProvider")
    );
    let search = fixture(
        "search",
        "component='plugin.wasm'\npermissions=['extension.ui.searchEverywhere']\n\
[[extensions]]\nid='search.results'\npoint='ui.searchEverywhere'\nversion=1\nexecutable=true\n\
config={title='Docs',mode='tab'}\n",
    );
    fs::write(search.path().join("plugin.wasm"), &wasm).unwrap();
    host.install(search.path()).unwrap();
    host.set_enabled("search", true).unwrap();
    assert!(
        host.catalog()
            .extensions
            .iter()
            .any(|e| e.point == "ui.searchEverywhere")
    );

    let groups = fixture(
        "groups",
        "component='plugin.wasm'\n[[commands]]\nid='groups.one'\ntitle='One'\ndescription='First command'\nicon='Puzzle'\n\
[[commands]]\nid='groups.two'\ntitle='Two'\n\
[[action_groups]]\nid='groups.tools'\ntitle='Tools'\nlocation='editor.context'\norder=1\n\
[[action_groups]]\nid='groups.more'\ntitle='More'\nlocation='editor.context'\nparent='groups.tools'\n\
[[menus]]\ncommand='groups.one'\nlocation='editor.context'\nparent='groups.tools'\n\
[[menus]]\ncommand='groups.two'\nlocation='editor.context'\nparent='groups.more'\n",
    );
    fs::write(groups.path().join("plugin.wasm"), &wasm).unwrap();
    host.install(groups.path()).unwrap();
    host.set_enabled("groups", true).unwrap();
    let catalog = host.catalog();
    let entries = catalog.menu_entries("editor.context", &Context::default());
    let Some(MenuEntry::Group {
        group, children, ..
    }) = entries.first()
    else {
        panic!("expected action group");
    };
    assert_eq!(group.id.as_str(), "groups.tools");
    let Some(MenuEntry::Group {
        group, children, ..
    }) = children.first()
    else {
        panic!("expected nested group");
    };
    assert_eq!(group.id.as_str(), "groups.more");
    let Some(MenuEntry::Action(action)) = children.first() else {
        panic!("expected nested action");
    };
    assert_eq!(action.command.id.as_str(), "groups.two");
    assert_eq!(
        catalog
            .commands
            .iter()
            .find(|command| command.id == "groups.one")
            .unwrap()
            .description,
        "First command"
    );

    let invalid = fixture(
        "broken",
        "component='plugin.wasm'\n[[commands]]\nid='broken.one'\ntitle='One'\n\
[[menus]]\ncommand='broken.one'\nlocation='editor.context'\nparent='broken.missing'\n",
    );
    fs::write(invalid.path().join("plugin.wasm"), &wasm).unwrap();
    assert!(host.install(invalid.path()).is_err());

    // Declarative v2 project templates and file template groups are discovered
    // without granting executable capabilities.
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("declarative");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("extension.toml"),
        r#"id='declarative'
name='Declarative'
version='0.1.0'
api_version='1'
schema_version=1
[[extensions]]
id='declarative.module'
point='project.template'
version=2
config={title='Feature Module',kind='module',files={'{{module}}/src/Main.ets'='// {{project}}'},fields=[{key='feature',title='Feature',default='demo'}]}
[[extensions]]
id='declarative.files'
point='project.fileTemplate'
version=1
config={title='ArkTS',templates=[{name='Model',extension='ets',text='export {}'}]}
"#,
    )
    .unwrap();
    assert_eq!(
        host.discover_declarative(dir.path()).unwrap(),
        ["declarative"]
    );
    let catalog = host.catalog();
    assert!(
        catalog
            .extensions
            .iter()
            .any(|e| e.project_template_v2().is_some())
    );
    assert!(
        catalog
            .extensions
            .iter()
            .any(|e| e.file_template_group().is_some())
    );
    drop(root);
}
