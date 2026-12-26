use open_deveco_plugin::api::PluginService;
use open_deveco_plugin::{PluginHost, cli, package_digest};
use std::{ffi::OsString, fs, path::Path};
use tempfile::TempDir;

fn open_host() -> (TempDir, PluginHost) {
    let dir = tempfile::tempdir().unwrap();
    let host = PluginHost::open(dir.path().to_owned()).unwrap();
    (dir, host)
}

fn run_cli(args: &[&str]) -> Result<(), String> {
    cli::run(args.iter().map(|arg| OsString::from(*arg)))
}

#[test]
fn zed_theme_extension_auto_discovers_jsonc_themes_and_activates() {
    let (_root, host) = open_host();
    let ext_dir = tempfile::tempdir().unwrap();
    let root = ext_dir.path();
    fs::write(
        root.join("extension.toml"),
        concat!(
            "id = \"one-dark\"\n",
            "name = \"One Dark\"\n",
            "version = \"1.2.0\"\n",
            "schema_version = 1\n",
            "authors = [\"Zed Team\", \"Contributors\"]\n",
            "description = \"One Dark theme family\"\n",
            "repository = \"https://github.com/zed-industries/zed\"\n",
        ),
    )
    .unwrap();
    fs::create_dir(root.join("themes")).unwrap();
    fs::write(
        root.join("themes/one-dark.json"),
        r##"{
            // Zed JSONC theme family with shorthand/alpha hex and trailing commas
            "name": "One Dark Family",
            "author": "Zed",
            "themes": [
                {
                    "name": "One Dark",
                    "appearance": "dark",
                    "style": {
                        "background": "#282c34ff",
                        "editor.background": "#21252bff",
                        "text": "#abb",
                        "border": "#3e445180",
                        "syntax": {
                            "keyword": { "color": "#c678dd" },
                            "string": { "color": "#98c379ff" },
                        },
                    },
                },
            ],
        }"##,
    )
    .unwrap();

    // Test both declarative discovery and direct installation.
    let discovered_root = tempfile::tempdir().unwrap();
    let decl_ext = discovered_root.path().join("one-dark");
    fs::create_dir(&decl_ext).unwrap();
    fs::copy(root.join("extension.toml"), decl_ext.join("extension.toml")).unwrap();
    fs::create_dir(decl_ext.join("themes")).unwrap();
    fs::copy(
        root.join("themes/one-dark.json"),
        decl_ext.join("themes/one-dark.json"),
    )
    .unwrap();
    let (_decl_host_dir, decl_host) = open_host();
    let found = decl_host
        .discover_declarative(discovered_root.path())
        .unwrap();
    assert_eq!(found, vec!["one-dark".to_owned()]);

    let id = host.install(root).unwrap();
    assert_eq!(id, "one-dark");
    let catalog = host.catalog();
    assert_eq!(catalog.plugins.len(), 1);
    let info = &catalog.plugins[0];
    assert!(info.enabled);
    assert_eq!(info.name, "One Dark");
    assert_eq!(info.description, "One Dark theme family");
    assert!(info.permissions.is_empty());
    assert_eq!(catalog.themes.len(), 1);
    let theme = &catalog.themes[0];
    assert_eq!(theme.colors["background"], "#282c34");
    assert_eq!(theme.colors["text"], "#aabbbb");
    assert_eq!(theme.colors["border"], "#3e445180");
    assert_eq!(theme.syntax["keyword"], "#c678dd");
    assert_eq!(theme.syntax["string"], "#98c379");

    host.set_theme(Some(&theme.id)).unwrap();
    assert_eq!(
        host.catalog().active_theme.as_deref(),
        Some(theme.id.as_str())
    );
}

#[test]
fn zed_icon_theme_with_350_svgs_installs_and_cli_checks_and_packs() {
    let (_root, host) = open_host();
    let ext_dir = tempfile::tempdir().unwrap();
    let root = ext_dir.path();
    fs::write(
        root.join("extension.toml"),
        "id = \"material-icons\"\nname = \"Material Icons\"\nversion = \"2.0.0\"\nschema_version = 1\nauthors = [\"Community\"]\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("icon_themes")).unwrap();
    fs::create_dir_all(root.join("icons/folders")).unwrap();
    fs::write(
        root.join("icon_themes/material.json"),
        r#"{
            "name": "Material Icon Theme",
            "themes": [
                {
                    "name": "Material Dark",
                    "appearance": "dark",
                    "directory_icons": {
                        "collapsed": "./icons/folders/closed.svg",
                        "expanded": "./icons/folders/open.svg"
                    },
                    "file_icons": {
                        "default": { "path": "./icons/icon_000.svg" }
                    }
                },
                {
                    "name": "Material Light",
                    "appearance": "light"
                }
            ]
        }"#,
    )
    .unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16"/></svg>"#;
    fs::write(root.join("icons/folders/closed.svg"), svg).unwrap();
    fs::write(root.join("icons/folders/open.svg"), svg).unwrap();
    for i in 0..350 {
        fs::write(root.join(format!("icons/icon_{i:03}.svg")), svg).unwrap();
    }

    let id = host.install(root).unwrap();
    let catalog = host.catalog();
    assert_eq!(id, "material-icons");
    assert!(catalog.plugins[0].enabled);
    let icon_ext = catalog
        .extensions
        .iter()
        .find(|ext| ext.plugin_id == id && ext.point == "zed.iconTheme")
        .expect("zed.iconTheme contribution should exist");
    assert_eq!(icon_ext.config["name"], "Material Icon Theme");
    assert_eq!(
        icon_ext.config["appearances"],
        serde_json::json!(["dark", "light"])
    );

    let root_str = root.to_str().unwrap();
    run_cli(&["check", root_str]).unwrap();
    let packed_parent = tempfile::tempdir().unwrap();
    let packed_dir = packed_parent.path().join("packed");
    run_cli(&["pack", root_str, packed_dir.to_str().unwrap()]).unwrap();
    assert!(packed_dir.join("icons/icon_349.svg").is_file());
    assert_eq!(
        package_digest(root).unwrap(),
        package_digest(&packed_dir).unwrap()
    );
}

#[test]
fn zed_language_extension_discovers_config_wasm_grammar_queries_and_snippets() {
    let (_root, host) = open_host();

    // 1. Declarative-only language without wasm/queries grants zero permissions and auto-enables.
    let plain_dir = tempfile::tempdir().unwrap();
    fs::write(
        plain_dir.path().join("extension.toml"),
        "id = \"plain-lang\"\nname = \"Plain\"\nversion = \"0.1.0\"\nauthors = [\"Dev\"]\n",
    )
    .unwrap();
    fs::create_dir_all(plain_dir.path().join("languages/ini")).unwrap();
    fs::write(
        plain_dir.path().join("languages/ini/config.toml"),
        "name = \"INI\"\npath_suffixes = [\"ini\", \".env\"]\nline_comments = [\"; \"]\n",
    )
    .unwrap();
    let plain_id = host.install(plain_dir.path()).unwrap();
    let catalog = host.catalog();
    let plain_plugin = catalog.plugins.iter().find(|p| p.id == plain_id).unwrap();
    assert!(plain_plugin.enabled);
    assert!(plain_plugin.permissions.is_empty());
    let ini = catalog.languages.iter().find(|l| l.id == "ini").unwrap();
    assert_eq!(ini.extensions, vec!["ini"]);
    assert_eq!(ini.filenames, vec![".env"]);
    assert_eq!(ini.line_comment, "; ");

    // 2. Full language pack with .wasm grammar, .scm queries, and snippets.
    let ext_dir = tempfile::tempdir().unwrap();
    let root = ext_dir.path();
    fs::write(
        root.join("extension.toml"),
        concat!(
            "id = \"zed-toml\"\n",
            "name = \"Zed TOML\"\n",
            "version = \"0.3.0\"\n",
            "schema_version = 1\n",
            "authors = [\"Zed\"]\n",
            "snippets = \"snippets/toml.json\"\n",
            "\n",
            "[grammars.toml]\n",
            "repository = \"https://github.com/ikatyang/tree-sitter-toml\"\n",
            "rev = \"8bd2056818b21860e3d756b5a58c4f6e05fb744e\"\n",
        ),
    )
    .unwrap();
    fs::create_dir_all(root.join("languages/toml")).unwrap();
    fs::write(
        root.join("languages/toml/config.toml"),
        concat!(
            "name = \"TOML\"\n",
            "grammar = \"toml\"\n",
            "path_suffixes = [\"toml\", \"Cargo.lock\"]\n",
            "line_comments = [\"# \"]\n",
            "tab_size = 2\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("languages/toml/highlights.scm"),
        "(pair) @property",
    )
    .unwrap();
    fs::write(root.join("languages/toml/outline.scm"), "(table) @item").unwrap();
    fs::write(
        root.join("languages/toml/brackets.scm"),
        "(\"[\" \"]\") @open",
    )
    .unwrap();
    fs::write(root.join("languages/toml/indents.scm"), "(table) @indent").unwrap();
    fs::write(
        root.join("languages/toml/overrides.scm"),
        "(comment) @comment",
    )
    .unwrap();
    fs::create_dir_all(root.join("grammars")).unwrap();
    let wasm_bytes = b"\0asm\x01\0\0\0custom-toml-grammar";
    fs::write(root.join("grammars/toml.wasm"), wasm_bytes).unwrap();
    fs::create_dir_all(root.join("snippets")).unwrap();
    fs::write(
        root.join("snippets/toml.json"),
        r#"{"package":{"prefix":"pkg","body":["[package]"]}}"#,
    )
    .unwrap();

    let id = host.install(root).unwrap();
    let pre_enable = host.catalog();
    let installed = pre_enable.plugins.iter().find(|p| p.id == id).unwrap();
    assert!(
        !installed.enabled,
        "grammar/query permissions require enabling"
    );
    assert_eq!(
        installed.permissions,
        vec!["editor.read-document".to_owned()]
    );
    host.set_enabled(&id, true).unwrap();

    let catalog = host.catalog();
    let toml_lang = catalog
        .languages
        .iter()
        .find(|l| l.plugin_id == id && l.id == "toml")
        .unwrap();
    assert_eq!(toml_lang.name, "TOML");
    assert_eq!(toml_lang.grammar, "toml");
    assert_eq!(toml_lang.grammar_wasm, "grammars/toml.wasm");
    assert_eq!(toml_lang.extensions, vec!["toml"]);
    assert_eq!(toml_lang.filenames, vec!["Cargo.lock"]);
    assert_eq!(toml_lang.tab_size, 2);
    assert_eq!(toml_lang.queries.highlights, "(pair) @property");
    assert_eq!(toml_lang.queries.outline, "(table) @item");
    assert_eq!(toml_lang.queries.brackets, "(\"[\" \"]\") @open");
    assert_eq!(toml_lang.queries.indents, "(table) @indent");
    assert_eq!(toml_lang.snippet_file, "snippets/toml.json");
    assert!(toml_lang.snippet_source.contains("[package]"));

    assert!(catalog.extensions.iter().any(|ext| {
        ext.plugin_id == id && ext.point == "zed.grammar" && ext.config["grammar"] == "toml"
    }));
    assert!(catalog.extensions.iter().any(|ext| {
        ext.plugin_id == id
            && ext.point == "zed.snippets"
            && ext.config["path"] == "snippets/toml.json"
    }));
    assert_eq!(
        host.grammar_bytes(catalog.generation, "toml")
            .unwrap()
            .as_ref(),
        wasm_bytes
    );
}

#[test]
fn zed_full_capability_manifest_and_wasm_component_install_cleanly() {
    let (_root, host) = open_host();

    // 1. Minimal manifest with NO Zed-only fields in TOML, relying solely on
    //    `extension.wasm` importing `zed:extension/*`.
    let wasm_dir = tempfile::tempdir().unwrap();
    fs::write(
        wasm_dir.path().join("extension.toml"),
        "id = \"minimal-zed-wasm\"\nname = \"Minimal Zed Wasm\"\nversion = \"0.1.0\"\nschema_version = 1\n",
    )
    .unwrap();
    let zed_component = wat::parse_str(
        r#"(component
            (import "zed:extension/platform@0.1.0" (instance)))"#,
    )
    .unwrap();
    fs::write(wasm_dir.path().join("extension.wasm"), &zed_component).unwrap();
    let minimal_id = host.install(wasm_dir.path()).unwrap();
    let catalog = host.catalog();
    let minimal_plugin = catalog.plugins.iter().find(|p| p.id == minimal_id).unwrap();
    assert!(minimal_plugin.enabled);

    // 2. Full manifest exercising every Zed capability table + component Wasm.
    let full_dir = tempfile::tempdir().unwrap();
    fs::write(
        full_dir.path().join("extension.toml"),
        concat!(
            "id = \"full-zed\"\n",
            "name = \"Full Zed\"\n",
            "version = \"1.0.0\"\n",
            "schema_version = 1\n",
            "authors = [\"Zed Author\"]\n",
            "repository = \"https://github.com/example/full-zed\"\n",
            "\n",
            "[lib]\n",
            "kind = \"Rust\"\n",
            "version = \"0.2.0\"\n",
            "\n",
            "[grammars.foo]\n",
            "repository = \"https://github.com/example/ts-foo\"\n",
            "rev = \"abc123\"\n",
            "\n",
            "[language_servers.foo-lsp]\n",
            "name = \"foo-lsp\"\n",
            "language = \"Foo\"\n",
            "\n",
            "[context_servers.foo-mcp]\n",
            "command = \"foo-mcp\"\n",
            "\n",
            "[slash_commands.foo]\n",
            "description = \"Run foo\"\n",
            "requires_argument = true\n",
            "\n",
            "[indexed_docs_providers.foo-docs]\n",
            "provider = \"foo\"\n",
            "\n",
            "[debug_adapters.foo-dap]\n",
            "schema_path = \"dap.json\"\n",
            "\n",
            "[debug_locators.foo-locator]\n",
            "kind = \"cargo\"\n",
            "\n",
            "[agent_servers.foo-agent]\n",
            "name = \"Foo Agent\"\n",
            "default_mode = \"ask\"\n",
            "\n",
            "[[capabilities]]\n",
            "kind = \"process:exec\"\n",
            "command = \"foo\"\n",
        ),
    )
    .unwrap();
    fs::write(full_dir.path().join("extension.wasm"), &zed_component).unwrap();
    let full_id = host.install(full_dir.path()).unwrap();
    let catalog = host.catalog();
    assert!(catalog.plugins.iter().any(|p| p.id == full_id && p.enabled));
    let cap_ext = catalog
        .extensions
        .iter()
        .find(|ext| ext.plugin_id == full_id && ext.point == "zed.capabilities")
        .expect("zed.capabilities extension should exist");
    assert_eq!(cap_ext.config["lib"]["kind"], "Rust");
    assert!(cap_ext.config["language_servers"]["foo-lsp"].is_object());
    assert!(cap_ext.config["context_servers"]["foo-mcp"].is_object());
    assert!(cap_ext.config["slash_commands"]["foo"].is_object());
    assert!(cap_ext.config["indexed_docs_providers"]["foo-docs"].is_object());
    assert!(cap_ext.config["debug_adapters"]["foo-dap"].is_object());
    assert!(cap_ext.config["debug_locators"]["foo-locator"].is_object());
    assert!(cap_ext.config["agent_servers"]["foo-agent"].is_object());
    assert_eq!(cap_ext.config["capabilities"][0]["kind"], "process:exec");
}

#[test]
fn open_deveco_keeps_strict_unknown_field_checks_while_rejecting_invalid_zed() {
    let (_root, host) = open_host();

    // Open-DevEco manifest with unknown field must fail strict deserialization.
    let bad_open = tempfile::tempdir().unwrap();
    fs::write(
        bad_open.path().join("extension.toml"),
        "id = \"strict.open\"\nname = \"Strict\"\nversion = \"1.0.0\"\napi_version = \"1\"\nschema_version = 1\nunknown_key = true\n",
    )
    .unwrap();
    assert!(host.install(bad_open.path()).is_err());

    // Open-DevEco manifest (api_version set) mixing Zed-only `authors` must fail.
    let mixed = tempfile::tempdir().unwrap();
    fs::write(
        mixed.path().join("extension.toml"),
        "id = \"mixed.open\"\nname = \"Mixed\"\nversion = \"1.0.0\"\napi_version = \"1\"\nschema_version = 1\nauthors = [\"Mixed\"]\n",
    )
    .unwrap();
    assert!(host.install(mixed.path()).is_err());

    // Unsupported Zed schema_version (> 1) must fail.
    let bad_zed_schema = tempfile::tempdir().unwrap();
    fs::write(
        bad_zed_schema.path().join("extension.toml"),
        "id = \"bad-schema\"\nname = \"Bad Schema\"\nversion = \"1.0.0\"\nschema_version = 2\nauthors = [\"Zed\"]\n",
    )
    .unwrap();
    assert!(host.install(bad_zed_schema.path()).is_err());

    // Bare manifest with neither api_version nor Zed keys/dirs/wasm must still fail as OpenDevEco.
    let bare = tempfile::tempdir().unwrap();
    fs::write(
        bare.path().join("extension.toml"),
        "id = \"bare\"\nname = \"Bare\"\nversion = \"1.0.0\"\nschema_version = 1\n",
    )
    .unwrap();
    assert!(host.install(bare.path()).is_err());

    // Non-Zed component Wasm must NOT classify an api_version-less manifest as Zed.
    let non_zed_wasm = tempfile::tempdir().unwrap();
    fs::write(
        non_zed_wasm.path().join("extension.toml"),
        "id = \"non-zed\"\nname = \"Non Zed\"\nversion = \"1.0.0\"\nschema_version = 1\n",
    )
    .unwrap();
    let plain_component = wat::parse_str(
        r#"(component
            (import "host-call-v1" (func (param "request" string) (result (result string (error string))))))"#,
    )
    .unwrap();
    fs::write(non_zed_wasm.path().join("extension.wasm"), plain_component).unwrap();
    assert!(host.install(non_zed_wasm.path()).is_err());
}

fn write_minimal_zed_manifest(dir: &Path, extra: &str) {
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id = \"sec-zed\"\nname = \"Sec Zed\"\nversion = \"0.1.0\"\nauthors = [\"Sec\"]\n{extra}"
        ),
    )
    .unwrap();
}

#[test]
fn security_rejects_path_traversal_and_symlinks_across_zed_conventions() {
    let (_root, host) = open_host();

    for bad_manifest in [
        "themes = [\"../outside.json\"]\n",
        "themes = [\"/etc/passwd\"]\n",
        "languages = [\"C:\\\\Windows\\\\lang\"]\n",
        "snippets = \"../snippets.json\"\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_minimal_zed_manifest(dir.path(), bad_manifest);
        assert!(
            host.install(dir.path()).is_err(),
            "expected path traversal rejection for manifest: {bad_manifest}"
        );
    }

    // Traversal inside icon_theme JSON.
    let icon_escape = tempfile::tempdir().unwrap();
    write_minimal_zed_manifest(icon_escape.path(), "");
    fs::create_dir(icon_escape.path().join("icon_themes")).unwrap();
    fs::write(
        icon_escape.path().join("icon_themes/bad.json"),
        r#"{"name":"Bad","file_icons":{"default":{"path":"../escape.svg"}}}"#,
    )
    .unwrap();
    assert!(host.install(icon_escape.path()).is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.svg"), b"<svg/>").unwrap();

        let sym_icon = tempfile::tempdir().unwrap();
        write_minimal_zed_manifest(sym_icon.path(), "");
        fs::create_dir(sym_icon.path().join("icons")).unwrap();
        symlink(
            outside.path().join("secret.svg"),
            sym_icon.path().join("icons/leak.svg"),
        )
        .unwrap();
        assert!(host.install(sym_icon.path()).is_err());

        let sym_dir = tempfile::tempdir().unwrap();
        write_minimal_zed_manifest(sym_dir.path(), "");
        let lang_target = outside.path().join("outside-lang");
        fs::create_dir(&lang_target).unwrap();
        fs::write(lang_target.join("config.toml"), "name = \"Leak\"\n").unwrap();
        fs::create_dir(sym_dir.path().join("languages")).unwrap();
        symlink(&lang_target, sym_dir.path().join("languages/leak")).unwrap();
        assert!(host.install(sym_dir.path()).is_err());
    }
}
