use open_deveco_plugin::cli;
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use std::{ffi::OsString, fs, path::Path};

fn run(args: &[&str]) -> Result<(), String> {
    cli::run(args.iter().map(|arg| OsString::from(*arg)))
}

fn write_theme(dir: &Path) {
    fs::write(
        dir.join("extension.toml"),
        "id = \"studio.cli\"\nname = \"CLI Theme\"\nversion = \"1.0.0\"\nschema_version = 1\napi_version = \"1\"\nthemes = [\"theme.json\"]\npublisher = \"Studio\"\ncategory = \"Themes\"\nlicense = \"MIT\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("theme.json"),
        r##"{"id":"studio.cli.theme","name":"CLI","colors":{"background":"#101010"}}"##,
    )
    .unwrap();
}

#[test]
fn init_generates_a_packable_and_checkable_extension_skeleton() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("hello");
    let path = project.to_str().unwrap();
    run(&["init", path, "--id", "example.hello", "--name", "Hello"]).unwrap();
    assert!(project.join("extension.toml").is_file());
    assert!(project.join("Cargo.toml").is_file());
    assert!(project.join("src/lib.rs").is_file());
    assert!(project.join("extension.wasm").is_file());
    run(&["check", path]).unwrap();
    let packed = root.path().join("packed");
    run(&["pack", path, packed.to_str().unwrap()]).unwrap();
    assert!(packed.join("extension.toml").is_file());
    assert!(packed.join("extension.wasm").is_file());
}

#[test]
fn sign_keygen_and_index_produce_a_verifiable_marketplace_release() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("studio-cli");
    fs::create_dir(&source).unwrap();
    write_theme(&source);
    let key_path = root.path().join("release.key");
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    fs::write(&key_path, pkcs8.as_ref()).unwrap();
    let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    run(&[
        "sign",
        source.to_str().unwrap(),
        "--key",
        key_path.to_str().unwrap(),
    ])
    .unwrap();
    let signature = hex_decode(
        fs::read_to_string(source.join("extension.sig"))
            .unwrap()
            .trim(),
    );
    let digest = open_deveco_plugin::package_digest(&source).unwrap();
    UnparsedPublicKey::new(&ED25519, key.public_key().as_ref())
        .verify(digest.as_bytes(), &signature)
        .unwrap();
    let out = root.path().join("public");
    run(&[
        "index",
        source.to_str().unwrap(),
        "--key",
        key_path.to_str().unwrap(),
        "--base-url",
        "https://plugins.example.org",
        "--out",
        out.to_str().unwrap(),
        "--revision",
        "3",
    ])
    .unwrap();
    let index = fs::read(out.join("index.json")).unwrap();
    let index_sig = hex_decode(
        fs::read_to_string(out.join("index.json.sig"))
            .unwrap()
            .trim(),
    );
    UnparsedPublicKey::new(&ED25519, key.public_key().as_ref())
        .verify(&index, &index_sig)
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&index).unwrap();
    assert_eq!(parsed["schema_version"], serde_json::json!(1));
    assert_eq!(parsed["revision"], serde_json::json!(3));
    let release = &parsed["releases"][0];
    assert_eq!(release["id"], serde_json::json!("studio.cli"));
    assert_eq!(release["version"], serde_json::json!("1.0.0"));
    assert_eq!(release["publisher"], serde_json::json!("Studio"));
    assert_eq!(release["category"], serde_json::json!("Themes"));
    assert_eq!(release["license"], serde_json::json!("MIT"));
    assert_eq!(
        release["url"],
        serde_json::json!("https://plugins.example.org/studio.cli-1.0.0.zip")
    );
    let archive = fs::read(out.join("studio.cli-1.0.0.zip")).unwrap();
    assert_eq!(release["sha256"], sha256_hex(&archive));
    assert_eq!(release["key_sha256"], sha256_hex(key.public_key().as_ref()));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
    assert!(zip.by_name("extension.toml").is_ok());
    assert!(zip.by_name("extension.sig").is_ok());
    // Rebuilding without an explicit revision increments and merges records.
    run(&[
        "index",
        source.to_str().unwrap(),
        "--key",
        key_path.to_str().unwrap(),
        "--base-url",
        "https://plugins.example.org",
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let next: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("index.json")).unwrap()).unwrap();
    assert_eq!(next["revision"], serde_json::json!(4));
    assert_eq!(next["releases"].as_array().unwrap().len(), 1);
    // keygen writes a usable private key and prints a public key.
    let generated = root.path().join("generated.key");
    run(&["keygen", "--out", generated.to_str().unwrap()]).unwrap();
    assert!(generated.is_file());
    assert!(fs::read(generated).unwrap().len() > 32);
}

#[test]
fn import_zed_validates_and_previews_conversion_without_rewriting_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("zed-demo");
    fs::create_dir_all(source.join("languages/demo")).unwrap();
    fs::write(
        source.join("extension.toml"),
        "id = \"zed.demo\"\nname = \"Zed Demo\"\nversion = \"0.1.0\"\nschema_version = 1\ndescription = \"Demo\"\n[grammars.demo]\nrepository = \"https://github.com/tree-sitter/tree-sitter-demo\"\nrev = \"main\"\n",
    )
    .unwrap();
    fs::write(
        source.join("languages/demo/config.toml"),
        "name = \"Demo\"\ngrammar = \"demo\"\npath_suffixes = [\"demo\", \"dm\"]\nline_comments = [\"// \"]\n",
    )
    .unwrap();
    let output = root.path().join("preview.toml");
    run(&[
        "import-zed",
        source.to_str().unwrap(),
        "--out",
        output.to_str().unwrap(),
    ])
    .unwrap();
    let preview = fs::read_to_string(&output).unwrap();
    assert!(preview.contains("id = \"zed.demo\""));
    assert!(preview.contains("[[languages]]"));
    assert!(preview.contains("extensions = [\"demo\", \"dm\"]"));
    assert!(preview.contains("line_comment = \"//\""));
    assert!(preview.contains("# grammar: demo"));
    assert!(!source.join("preview.toml").exists());
    let bad = root.path().join("bad-zed");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("extension.toml"), "name = \"Missing ID\"\n").unwrap();
    assert!(run(&["import-zed", bad.to_str().unwrap()]).is_err());
}

#[test]
fn build_plan_detects_components_and_tree_sitter_grammars() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("plugin");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("Cargo.toml"),
        "[package]\nname = \"demo-plugin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[lib]\nname = \"extension\"\ncrate-type = [\"cdylib\"]\n",
    )
    .unwrap();
    fs::write(
        source.join("extension.toml"),
        "id = \"example.demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\nschema_version = 1\napi_version = \"1\"\ncomponent = \"extension.wasm\"\n",
    )
    .unwrap();
    let plan = cli::build_plan(&source, true, true).unwrap();
    assert_eq!(plan.component.as_deref(), Some("extension.wasm"));
    assert!(plan.cargo_args.iter().any(|arg| arg == "--release"));
    assert!(
        plan.artifact
            .as_ref()
            .unwrap()
            .ends_with("wasm32-wasip2/release/extension.wasm")
    );
    fs::write(
        source.join("grammar.js"),
        "module.exports = grammar({name: 'demo'});",
    )
    .unwrap();
    let plan = cli::build_plan(&source, false, true).unwrap();
    assert!(plan.grammar.is_some());
    assert!(
        cli::build_plan(&source, false, false)
            .unwrap()
            .grammar
            .is_none()
    );
}

#[test]
fn zed_import_preview_reports_grammars_and_line_comments() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("zed-full");
    fs::create_dir_all(source.join("languages/zig")).unwrap();
    fs::write(
        source.join("extension.toml"),
        "id = \"zed.zig\"\nname = \"Zed Zig\"\nversion = \"0.1.0\"\nschema_version = 1\n[grammars.zig]\nrepository = \"https://github.com/maxxnino/tree-sitter-zig\"\ncommit = \"deadbeef\"\n",
    )
    .unwrap();
    fs::write(
        source.join("languages/zig/config.toml"),
        "name = \"Zig\"\ngrammar = \"zig\"\npath_suffixes = [\"zig\"]\nline_comments = [\"// \"]\n",
    )
    .unwrap();
    let out = root.path().join("preview.json");
    run(&[
        "import-zed",
        source.to_str().unwrap(),
        "--json",
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(parsed["grammars"], serde_json::json!(["zig"]));
    assert_eq!(
        parsed["languages"][0]["line_comment"],
        serde_json::json!("//")
    );
}

fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("")
}
