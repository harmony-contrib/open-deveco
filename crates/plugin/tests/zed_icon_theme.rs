use open_deveco_core::plugin::{PluginService, ThemeAppearance};
use open_deveco_plugin::PluginHost;
use std::fs;
use tempfile::TempDir;

fn open_host() -> (TempDir, PluginHost) {
    let dir = tempfile::tempdir().unwrap();
    let host = PluginHost::open(dir.path().to_owned()).unwrap();
    (dir, host)
}

#[test]
fn zed_icon_theme_family_bundles_multi_hundred_svgs_and_pngs_and_resolves_variants() {
    let (_dir, host) = open_host();
    let ext = tempfile::tempdir().unwrap();
    let root = ext.path();
    fs::write(
        root.join("extension.toml"),
        "id = \"catppuccin-icons\"\nname = \"Catppuccin Icons\"\nversion = \"1.0.0\"\nschema_version = 1\nauthors = [\"Catppuccin\"]\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("icon_themes")).unwrap();
    fs::create_dir_all(root.join("icons/latte")).unwrap();
    fs::create_dir_all(root.join("icons/mocha")).unwrap();

    fs::write(
        root.join("icon_themes/catppuccin.json"),
        r#"{
            // Zed Icon Theme v0.2.0 JSONC
            "$schema": "https://zed.dev/schema/icon_themes/v0.2.0.json",
            "name": "Catppuccin Icons",
            "author": "Catppuccin",
            "themes": [
                {
                    "name": "Catppuccin Latte",
                    "appearance": "light",
                    "directory_icons": {
                        "collapsed": "./icons/latte/folder.svg",
                        "expanded": "./icons/latte/folder-open.svg"
                    },
                    "named_directory_icons": {
                        "src": {
                            "collapsed": "./icons/latte/folder-src.svg",
                            "expanded": "./icons/latte/folder-src-open.svg"
                        }
                    },
                    "chevron_icons": {
                        "collapsed": "./icons/latte/chevron-right.svg",
                        "expanded": "./icons/latte/chevron-down.svg"
                    },
                    "file_stems": {
                        "Cargo.toml": "cargo",
                        "Dockerfile": "docker",
                        ".gitignore": "git"
                    },
                    "file_suffixes": {
                        "d.ts": "dts",
                        "ts": "ts",
                        "test.ets": "ets_test",
                        "ets": "ets"
                    },
                    "file_icons": {
                        "default": { "path": "./icons/latte/file.svg" },
                        "cargo": { "path": "./icons/latte/cargo.svg" },
                        "docker": { "path": "./icons/latte/docker.svg" },
                        "git": { "path": "./icons/latte/git.svg" },
                        "dts": { "path": "./icons/latte/dts.svg" },
                        "ts": { "path": "./icons/latte/ts.svg" },
                        "ets_test": { "path": "./icons/latte/ets-test.svg" },
                        "ets": { "path": "./icons/latte/ets.svg" },
                        "badge": { "path": "./icons/latte/badge.png" }
                    }
                },
                {
                    "name": "Catppuccin Mocha",
                    "appearance": "dark",
                    "directory_icons": {
                        "collapsed": "./icons/mocha/folder.svg",
                        "expanded": "./icons/mocha/folder-open.svg"
                    },
                    "named_directory_icons": {
                        "src": {
                            "collapsed": "./icons/mocha/folder-src.svg",
                            "expanded": "./icons/mocha/folder-src-open.svg"
                        }
                    },
                    "chevron_icons": {
                        "collapsed": "./icons/mocha/chevron-right.svg",
                        "expanded": "./icons/mocha/chevron-down.svg"
                    },
                    "file_stems": {
                        "Cargo.toml": "cargo",
                        "Dockerfile": "docker",
                        ".gitignore": "git"
                    },
                    "file_suffixes": {
                        "d.ts": "dts",
                        "ts": "ts",
                        "test.ets": "ets_test",
                        "ets": "ets"
                    },
                    "file_icons": {
                        "default": { "path": "./icons/mocha/file.svg" },
                        "cargo": { "path": "./icons/mocha/cargo.svg" },
                        "docker": { "path": "./icons/mocha/docker.svg" },
                        "git": { "path": "./icons/mocha/git.svg" },
                        "dts": { "path": "./icons/mocha/dts.svg" },
                        "ts": { "path": "./icons/mocha/ts.svg" },
                        "ets_test": { "path": "./icons/mocha/ets-test.svg" },
                        "ets": { "path": "./icons/mocha/ets.svg" }
                    }
                }
            ]
        }"#,
    )
    .unwrap();

    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#1e66f5"/><circle cx="8" cy="8" r="4" fill="#df8e1d"/></svg>"##;
    for dir in ["latte", "mocha"] {
        for name in [
            "folder",
            "folder-open",
            "folder-src",
            "folder-src-open",
            "chevron-right",
            "chevron-down",
            "file",
            "cargo",
            "docker",
            "git",
            "dts",
            "ts",
            "ets-test",
            "ets",
        ] {
            fs::write(root.join(format!("icons/{dir}/{name}.svg")), svg).unwrap();
        }
    }
    fs::write(
        root.join("icons/latte/badge.png"),
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR",
    )
    .unwrap();
    for i in 0..320 {
        fs::write(root.join(format!("icons/mocha/extra_{i:03}.svg")), svg).unwrap();
    }

    let id = host.install(root).unwrap();
    assert_eq!(id, "catppuccin-icons");
    let catalog = host.catalog();
    assert_eq!(catalog.icon_themes.len(), 2);

    let mocha = catalog
        .icon_themes
        .iter()
        .find(|t| t.name == "Catppuccin Mocha")
        .unwrap();
    let light_pair = catalog
        .resolve_icon_theme(Some(&mocha.id), ThemeAppearance::Light)
        .unwrap();
    assert_eq!(light_pair.name, "Catppuccin Latte");
    assert_eq!(
        light_pair.resolve_directory("src", true),
        Some("icons/latte/folder-src-open.svg")
    );
    assert_eq!(
        light_pair.resolve_chevron(false),
        Some("icons/latte/chevron-right.svg")
    );
    assert_eq!(
        light_pair.resolve_file("api.d.ts"),
        Some("icons/latte/dts.svg")
    );

    let dark_pair = catalog
        .resolve_icon_theme(Some(&mocha.id), ThemeAppearance::Dark)
        .unwrap();
    assert_eq!(dark_pair.name, "Catppuccin Mocha");
    assert_eq!(
        dark_pair.resolve_file("feature.test.ets"),
        Some("icons/mocha/ets-test.svg")
    );
    assert_eq!(
        dark_pair.resolve_file("Cargo.toml"),
        Some("icons/mocha/cargo.svg")
    );
    assert!(dark_pair.asset("icons/mocha/cargo.svg").is_some());
}

#[test]
fn zed_icon_theme_install_rejects_path_traversal_and_outside_files() {
    let (_dir, host) = open_host();
    let ext = tempfile::tempdir().unwrap();
    let root = ext.path();
    fs::write(
        root.join("extension.toml"),
        "id = \"bad-icons\"\nname = \"Bad Icons\"\nversion = \"1.0.0\"\nauthors = [\"Test\"]\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("icon_themes")).unwrap();
    fs::write(
        root.join("icon_themes/bad.json"),
        r#"{
            "name": "Bad",
            "themes": [{
                "name": "Bad",
                "appearance": "dark",
                "file_icons": { "default": { "path": "../outside.svg" } }
            }]
        }"#,
    )
    .unwrap();
    assert!(host.install(root).is_err());
}
