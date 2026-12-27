//! `ode-plugin` developer CLI: scaffold, validate, build, dev-watch, sign,
//! publish a signed static marketplace index, import Zed extensions and run
//! native MockHost tests. All host-side logic lives in this crate; the binary
//! only reports errors and exit codes.
use crate::{PluginHost, PluginManifest, api::PluginService, package_digest};
use base64::Engine as _;
use notify::Watcher as _;
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::{Cursor, Write as _},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const USAGE: &str = "\
Usage:
  ode-plugin init DIR [--id ID] [--name NAME] [--template command|theme|zed | --zed] [--force]
  ode-plugin check DIR
  ode-plugin pack DIR NEW_DIRECTORY
  ode-plugin build DIR [--release] [--no-grammar]
  ode-plugin dev DIR [--watch] [--release] [--no-build] [--profile DIR]
  ode-plugin sign DIR --key KEY_FILE [--out FILE] [--public-key]
  ode-plugin keygen [--out FILE] [--public-key-out FILE]
  ode-plugin index RELEASE_DIR... --key KEY_FILE --base-url URL
       [--out DIR_OR_INDEX_JSON] [--revision N] [--yanked]
       [--publisher NAME] [--category NAME] [--license SPDX]
       [--notes TEXT] [--released-at UNIX_SECONDS]
  ode-plugin import-zed DIR [--out FILE] [--json]
  ode-plugin test DIR [--release] [--all-targets] [-- CARGO_ARGS...]
  ode-plugin --help | --version";

pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let args = args
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Arguments must be valid UTF-8".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let Some(command) = args.first().map(String::as_str) else {
        return Err(USAGE.into());
    };
    let rest = &args[1..];
    match command {
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        "--version" | "-V" => {
            println!("ode-plugin {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => init(rest),
        "check" => check(rest),
        "pack" => pack(rest),
        "build" => build_command(rest),
        "dev" => dev(rest),
        "sign" => sign(rest),
        "keygen" => keygen(rest),
        "index" => index(rest),
        "import-zed" => import_zed(rest),
        "test" => test(rest),
        _ => Err(format!("Unknown command: {command}\n{USAGE}")),
    }
}

#[derive(Default)]
struct Parsed {
    positionals: Vec<String>,
    values: BTreeMap<String, String>,
    switches: BTreeSet<String>,
    rest: Vec<String>,
}

impl Parsed {
    fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    fn switch(&self, key: &str) -> bool {
        self.switches.contains(key)
    }

    fn required_value(&self, key: &str) -> Result<&str, String> {
        self.value(key)
            .ok_or_else(|| format!("Missing required option --{key}"))
    }

    fn positional(&self, index: usize, name: &str) -> Result<&str, String> {
        self.positionals
            .get(index)
            .map(String::as_str)
            .ok_or_else(|| format!("Missing {name}"))
    }

    fn any_value(&self, keys: &[&str]) -> Option<&str> {
        keys.iter().find_map(|key| self.value(key))
    }
}

const SWITCHES: &[&str] = &[
    "watch",
    "release",
    "no-build",
    "no-grammar",
    "zed",
    "yanked",
    "force",
    "all-targets",
    "json",
    "public-key",
    "help",
];

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut parsed = Parsed::default();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            parsed.rest = args[index + 1..].to_vec();
            break;
        }
        if let Some(flag) = arg.strip_prefix("--") {
            if let Some((name, value)) = flag.split_once('=') {
                parsed.values.insert(name.to_owned(), value.to_owned());
            } else if SWITCHES.contains(&flag) {
                parsed.switches.insert(flag.to_owned());
            } else {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| format!("Missing value for --{flag}"))?;
                parsed.values.insert(flag.to_owned(), value.clone());
                index += 1;
            }
        } else if arg == "-h" {
            parsed.switches.insert("help".into());
        } else {
            parsed.positionals.push(arg.clone());
        }
        index += 1;
    }
    if parsed.switch("help") {
        return Err(USAGE.into());
    }
    Ok(parsed)
}

fn write_new(path: &Path, bytes: impl AsRef<[u8]>, force: bool) -> Result<(), String> {
    if path.exists() && !force {
        return Err(format!("{} already exists", path.display()));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn toml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{byte:02x}");
            out
        })
}

fn hex_decode<const N: usize>(text: &str) -> Result<[u8; N], String> {
    let text = text.trim();
    if text.len() != N * 2 {
        return Err(format!("Expected {} hexadecimal digits", N * 2));
    }
    let mut bytes = [0u8; N];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * index..2 * index + 2], 16)
            .map_err(|_| "Invalid hexadecimal key".to_owned())?;
    }
    Ok(bytes)
}

fn sdk_path() -> String {
    if let Ok(path) = std::env::var("OPEN_DEVECO_SDK_PATH")
        && !path.trim().is_empty()
    {
        return path;
    }
    if let Ok(path) = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../plugin-sdk")
        .canonicalize()
        && path.is_dir()
    {
        return path.display().to_string();
    }
    "0.1.0".into()
}

fn placeholder_component() -> Result<Vec<u8>, String> {
    let payload = r#"{"op":"log","message":"placeholder; run ode-plugin build"}"#;
    let escaped = payload
        .bytes()
        .map(|byte| format!("\\{byte:02x}"))
        .collect::<Vec<_>>()
        .join("");
    let wat = format!(
        r#"(component
        (import "host-call-v1" (func $host (param "request" string) (result (result string (error string)))))
        (core module $memory
            (memory (export "mem") 8)
            (data (i32.const 16) "{escaped}")
            (data (i32.const 4088) "{{\22data\22:")
            (func (export "alloc") (param i32 i32 i32 i32) (result i32) i32.const 4096))
        (core instance $m (instantiate $memory))
        (core func $call (canon lower (func $host)
            (memory (core memory $m "mem")) (realloc (core func $m "alloc"))))
        (core module $guest
            (import "env" "mem" (memory 8))
            (import "env" "call" (func $call (param i32 i32 i32)))
            (func (export "run") (param i32 i32) (result i32)
                i32.const 16 i32.const {} i32.const 0 call $call
                i32.const 0 i32.load8_u i32.eqz if
                    i32.const 4096 i32.const 8 i32.load i32.add i32.const 125 i32.store8
                    i32.const 4 i32.const 4088 i32.store
                    i32.const 8 i32.const 8 i32.load i32.const 9 i32.add i32.store
                end i32.const 0))
        (core instance $i (instantiate $guest (with "env" (instance
            (export "mem" (memory $m "mem")) (export "call" (func $call))))))
        (func (export "invoke-v1") (param "request" string) (result (result string (error string)))
            (canon lift (core func $i "run")
             (memory (core memory $m "mem")) (realloc (core func $m "alloc")))))"#,
        payload.len()
    );
    wat::parse_str(&wat).map_err(|error| format!("Cannot build placeholder component: {error}"))
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

fn default_id(directory: &Path) -> String {
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("extension");
    let mut sanitized = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            sanitized.push(character.to_ascii_lowercase());
        } else if !sanitized.ends_with('_') {
            sanitized.push('_');
        }
    }
    let sanitized = sanitized.trim_matches('_');
    if sanitized.is_empty() {
        "example.extension".into()
    } else {
        format!("example.{sanitized}")
    }
}

fn init(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    let id = parsed
        .value("id")
        .map(str::to_owned)
        .unwrap_or_else(|| default_id(&directory));
    if !valid_id(&id) {
        return Err("Plugin ID must be dot-separated ASCII identifiers".into());
    }
    let name = parsed.value("name").map(str::to_owned).unwrap_or_else(|| {
        directory
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("My Extension")
            .to_owned()
    });
    let template = if parsed.switch("zed") {
        "zed"
    } else {
        parsed.value("template").unwrap_or("command")
    };
    let force = parsed.switch("force");
    if directory.exists()
        && !force
        && fs::read_dir(&directory)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err("Destination directory is not empty (use --force to overwrite)".into());
    }
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    match template {
        "command" => {
            let manifest = format!(
                "id = {id}\nname = {name}\nversion = \"0.1.0\"\nschema_version = 1\napi_version = \"^1.1\"\ndescription = \"A new Open-DevEco extension\"\ncomponent = \"extension.wasm\"\npermissions = [\"editor.read-selection\", \"editor.replace-selection\"]\n\n[[commands]]\nid = \"{id_plain}.uppercase\"\ntitle = \"Uppercase\"\nwhen = \"editor.hasSelection\"\nenable_when = \"!editor.readOnly\"\n\n[[menus]]\nlocation = \"editor.context\"\ncommand = \"{id_plain}.uppercase\"\ngroup = \"edit\"\norder = 10\n\n[[settings]]\nkey = \"prefix\"\ntitle = \"Prefix\"\ndescription = \"Text prepended to the result\"\nsection = \"general\"\nsection_titles = {{ zh-CN = \"常规\", zh-TW = \"一般\", ru = \"Общие\" }}\ndefault = \"\"\n",
                id = toml_string(&id),
                name = toml_string(&name),
                id_plain = id.clone(),
            );
            let crate_name = id
                .rsplit('.')
                .next()
                .unwrap_or("extension")
                .replace('-', "_");
            let cargo = format!(
                "[package]\nname = {name}\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"extension\"\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nopen-deveco-plugin-sdk = {{ path = {sdk} }}\n",
                name = toml_string(&crate_name),
                sdk = toml_string(&sdk_path()),
            );
            let source = format!(
                "use open_deveco_plugin_sdk::{{Extension, Request, Response, register_extension}};\n\nstruct ExtensionImpl;\n\nimpl Extension for ExtensionImpl {{\n    fn command(request: Request) -> Result<Response, String> {{\n        match request.command.as_str() {{\n            \"{id}.uppercase\" => {{\n                let prefix = request\n                    .settings\n                    .get(\"prefix\")\n                    .and_then(|value| value.as_str())\n                    .unwrap_or_default();\n                Ok(Response {{\n                    replace_selection: Some(format!(\"{{prefix}}{{}}\", request.selection.to_uppercase())),\n                    ..Response::default()\n                }})\n            }}\n            _ => Err(\"Unknown command\".into()),\n        }}\n    }}\n}}\n\nregister_extension!(ExtensionImpl);\n"
            );
            write_new(&directory.join("extension.toml"), manifest, force)?;
            write_new(&directory.join("Cargo.toml"), cargo, force)?;
            write_new(&directory.join("src/lib.rs"), source, force)?;
            write_new(
                &directory.join("extension.wasm"),
                placeholder_component()?,
                force,
            )?;
            println!(
                "Created Open-DevEco extension at {}. Build with `ode-plugin build {}`.",
                directory.display(),
                directory.display()
            );
        }
        "theme" => {
            let manifest = format!(
                "id = {id}\nname = {name}\nversion = \"0.1.0\"\nschema_version = 1\napi_version = \"1\"\ndescription = \"A new color theme\"\nthemes = [\"theme.json\"]\n",
                id = toml_string(&id),
                name = toml_string(&name),
            );
            let theme = format!(
                "{{\n  \"id\": \"{id}.theme\",\n  \"name\": {name},\n  \"colors\": {{\n    \"background\": \"#1e1e1e\",\n    \"foreground\": \"#d4d4d4\",\n    \"primary\": \"#4fc3f7\"\n  }}\n}}\n",
                id = id,
                name = serde_json::to_string(&name).map_err(|e| e.to_string())?,
            );
            write_new(&directory.join("extension.toml"), manifest, force)?;
            write_new(&directory.join("theme.json"), theme, force)?;
            println!(
                "Created Open-DevEco theme extension at {}",
                directory.display()
            );
        }
        "zed" => {
            let language = id.rsplit('.').next().unwrap_or("demo").replace('.', "_");
            let manifest = format!(
                "id = {id_q}\nname = {name_q}\nversion = \"0.1.0\"\nschema_version = 1\nauthors = []\ndescription = \"A new Zed extension\"\nrepository = \"https://example.com/{language}\"\n\n[grammars.{language}]\nrepository = \"https://github.com/tree-sitter/tree-sitter-{language}\"\nrev = \"main\"\n\n[languages.{language}]\ngrammar = \"{language}\"\n",
                id_q = toml_string(&id),
                name_q = toml_string(&name),
                language = language,
            );
            write_new(&directory.join("extension.toml"), manifest, force)?;
            write_new(
                &directory.join("src/lib.rs"),
                "// Zed extension entry point. Run `ode-plugin import-zed .` to preview an Open-DevEco manifest.\nuse zed_extension_api as zed;\n\nstruct Extension;\n\nimpl zed::Extension for Extension {\n    fn new() -> Self {\n        Self\n    }\n}\n\nzed::register_extension!(Extension);\n",
                force,
            )?;
            write_new(
                &directory.join(format!("languages/{language}/config.toml")),
                format!(
                    "name = {name}\ngrammar = \"{language}\"\npath_suffixes = [\"{language}\"]\nline_comments = [\"# \"]\n",
                    name = toml_string(&name),
                    language = language.as_str(),
                ),
                force,
            )?;
            write_new(
                &directory.join(format!("languages/{language}/highlights.scm")),
                "; Tree-sitter highlight queries\n",
                force,
            )?;
            println!("Created Zed extension skeleton at {}", directory.display());
        }
        other => return Err(format!("Unknown template: {other}")),
    }
    Ok(())
}

fn check(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    validate_package(Path::new(parsed.positional(0, "DIR")?)).map(|_| ())
}

fn validate_package(
    source: &Path,
) -> Result<(String, std::sync::Arc<open_deveco_core::plugin::Catalog>), String> {
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let host = PluginHost::open(staging.path().to_owned())?;
    let id = host.install(source)?;
    // Validate all contributions even if authorization is needed in the IDE.
    // No command, language server, or Wasm entry point runs during validation.
    host.set_enabled(&id, true)?;
    let catalog = host.catalog();
    println!(
        "{} {}: {} commands, {} languages, {} themes, {} contributions",
        id,
        catalog.plugins[0].version,
        catalog.commands.len(),
        catalog.languages.len(),
        catalog.themes.len(),
        catalog.extensions.len()
    );
    Ok((id, catalog))
}

fn pack(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let source = PathBuf::from(parsed.positional(0, "DIR")?);
    let destination = Path::new(parsed.positional(1, "NEW_DIRECTORY")?);
    if destination.file_name().is_none() || destination.try_exists().map_err(|e| e.to_string())? {
        return Err("Output must be a new directory".into());
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::tempdir_in(parent).map_err(|e| e.to_string())?;
    let host = PluginHost::open(staging.path().to_owned())?;
    let id = host.install(&source)?;
    host.set_enabled(&id, true)?;
    let catalog = host.catalog();
    println!(
        "{} {}: {} commands, {} languages, {} themes, {} contributions",
        id,
        catalog.plugins[0].version,
        catalog.commands.len(),
        catalog.languages.len(),
        catalog.themes.len(),
        catalog.extensions.len()
    );
    let mut entries = fs::read_dir(staging.path().join("packages")).map_err(|e| e.to_string())?;
    let entry = entries
        .next()
        .ok_or("Missing verified package")?
        .map_err(|e| e.to_string())?;
    println!(
        "SHA-256 {}",
        entry.file_name().to_str().ok_or("Invalid package hash")?
    );
    fs::rename(entry.path(), destination).map_err(|e| e.to_string())?;
    println!("Packed {}", destination.display());
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlan {
    pub component: Option<String>,
    pub cargo_args: Vec<String>,
    pub artifact: Option<PathBuf>,
    pub grammar: Option<(PathBuf, String)>,
}

fn manifest_plugin(directory: &Path) -> Result<PluginManifest, String> {
    crate::package::read_manifest_dir(directory)
}

fn cargo_lib_name(directory: &Path) -> Result<String, String> {
    let path = directory.join("Cargo.toml");
    if !path.is_file() {
        return Err("Cargo.toml is required when extension.toml declares component".into());
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: toml::Value =
        toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(name) = value
        .get("lib")
        .and_then(|lib| lib.get("name"))
        .and_then(|name| name.as_str())
    {
        return Ok(name.to_owned());
    }
    let package = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(|name| name.as_str())
        .ok_or("Cargo.toml has no [package].name or [lib].name")?;
    Ok(package.replace('-', "_"))
}

/// Pure description of a build, used both by `ode-plugin build` and tests.
pub fn build_plan(directory: &Path, release: bool, grammar: bool) -> Result<BuildPlan, String> {
    let directory = directory
        .canonicalize()
        .map_err(|e| format!("{}: {e}", directory.display()))?;
    let manifest = manifest_plugin(&directory)?;
    let component = manifest.component.clone();
    let mut cargo_args = Vec::new();
    let mut artifact = None;
    if component.is_some() {
        let lib = cargo_lib_name(&directory)?;
        let target_dir = directory.join("target");
        let profile = if release { "release" } else { "debug" };
        cargo_args.extend([
            "build".to_owned(),
            "--manifest-path".to_owned(),
            directory.join("Cargo.toml").display().to_string(),
            "--target".to_owned(),
            "wasm32-wasip2".to_owned(),
            "--target-dir".to_owned(),
            target_dir.display().to_string(),
        ]);
        if release {
            cargo_args.push("--release".into());
        }
        artifact = Some(
            target_dir
                .join("wasm32-wasip2")
                .join(profile)
                .join(format!("{lib}.wasm")),
        );
    }
    let grammar = if grammar && directory.join("grammar.js").is_file() {
        let language = manifest
            .languages
            .iter()
            .find(|language| !language.grammar_wasm.is_empty());
        let output = language
            .map(|language| language.grammar_wasm.clone())
            .unwrap_or_else(|| "grammar.wasm".into());
        Some((directory.join(output), "grammar.js".into()))
    } else {
        None
    };
    Ok(BuildPlan {
        component,
        cargo_args,
        artifact,
        grammar,
    })
}

fn run_status(mut command: Command, label: &str) -> Result<(), String> {
    let status: ExitStatus = command.status().map_err(|e| format!("{label}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} failed with {status}"))
    }
}

pub fn build(directory: &Path, release: bool, grammar: bool) -> Result<BuildPlan, String> {
    let directory = directory
        .canonicalize()
        .map_err(|e| format!("{}: {e}", directory.display()))?;
    let plan = build_plan(&directory, release, grammar)?;
    if plan.component.is_some() {
        let mut command = Command::new("cargo");
        command.args(&plan.cargo_args);
        run_status(command, "cargo build")?;
        let artifact = plan.artifact.as_ref().ok_or("Missing component artifact")?;
        let component = plan.component.as_deref().ok_or("Missing component path")?;
        let target = directory.join(component);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(artifact, &target).map_err(|e| {
            format!(
                "Cannot copy {} to {}: {e}",
                artifact.display(),
                target.display()
            )
        })?;
        println!("Built component {}", target.display());
    }
    if let Some((output, grammar_js)) = &plan.grammar {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        fs::copy(directory.join(grammar_js), temp.path().join("grammar.js"))
            .map_err(|e| e.to_string())?;
        if directory.join("src").is_dir() {
            copy_dir(&directory.join("src"), &temp.path().join("src"))?;
        }
        let mut generate = Command::new("tree-sitter");
        generate
            .current_dir(temp.path())
            .args(["generate", "--abi", "14", "--no-bindings"]);
        run_status(generate, "tree-sitter generate")?;
        let built = temp.path().join("grammar.wasm");
        let mut compile = Command::new("tree-sitter");
        compile
            .current_dir(temp.path())
            .args(["build", "--wasm", "-o"])
            .arg(&built);
        run_status(compile, "tree-sitter build --wasm")?;
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(&built, output).map_err(|e| e.to_string())?;
        println!("Built grammar {}", output.display());
    }
    let staged_zed = if grammar
        && let Some(zed) = manifest_plugin(&directory)?.zed.as_ref()
        && let Some(cache_dir) = crate::grammar_cache::cache_root()
    {
        let outputs = crate::grammar_cache::stage_zed_grammars(&directory, zed, &cache_dir)?;
        for path in &outputs {
            println!("Built grammar {}", path.display());
        }
        !outputs.is_empty()
    } else {
        false
    };
    if plan.component.is_none() && plan.grammar.is_none() && !staged_zed {
        println!("Nothing to build; validating package");
        validate_package(&directory)?;
    }
    Ok(plan)
}

fn copy_dir(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            continue;
        }
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn build_command(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    build(
        &directory,
        parsed.switch("release"),
        !parsed.switch("no-grammar"),
    )
    .map(|_| ())
}

fn profile_dir(flag: Option<&str>) -> PathBuf {
    flag.map(PathBuf::from).unwrap_or_else(|| {
        open_deveco_core::AppPaths::discover()
            .data_dir
            .join("plugins")
    })
}

fn reload_once(
    host: &PluginHost,
    directory: &Path,
    build_first: bool,
    release: bool,
) -> Result<String, String> {
    if build_first {
        build(directory, release, true)?;
    }
    let manifest = manifest_plugin(directory)?;
    let id = manifest.id;
    let installed = host
        .catalog()
        .plugins
        .iter()
        .any(|plugin| plugin.id == id && !plugin.builtin);
    if installed {
        host.reload(&id)?;
        println!("Reloaded {id}");
    } else {
        let installed = host.install(directory)?;
        println!("Installed {installed}; enable it in Settings > Plugins");
    }
    Ok(id)
}

fn dev(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    let release = parsed.switch("release");
    let build_first = !parsed.switch("no-build");
    let profile = profile_dir(parsed.value("profile"));
    fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    let host = PluginHost::open(profile)?;
    reload_once(&host, &directory, build_first, release)?;
    if !parsed.switch("watch") {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else {
            return;
        };
        if !matches!(
            event.kind,
            notify::EventKind::Create(_)
                | notify::EventKind::Modify(_)
                | notify::EventKind::Remove(_)
        ) {
            return;
        }
        if event.paths.iter().any(|path| !ignored_dev_path(path)) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| format!("Cannot watch {}: {e}", directory.display()))?;
    watcher
        .watch(&directory, notify::RecursiveMode::Recursive)
        .map_err(|e| format!("Cannot watch {}: {e}", directory.display()))?;
    println!("Watching {}. Press Ctrl+C to stop.", directory.display());
    while rx.recv().is_ok() {
        std::thread::sleep(Duration::from_millis(250));
        while rx.try_recv().is_ok() {}
        if let Err(error) = reload_once(&host, &directory, build_first, release) {
            eprintln!("Dev reload failed: {error}");
        }
    }
    Ok(())
}

fn ignored_dev_path(path: &Path) -> bool {
    path.components().any(|component| {
        matches!(
            component.as_os_str().to_str(),
            Some(
                "target"
                    | ".git"
                    | ".svn"
                    | "node_modules"
                    | "oh_modules"
                    | ".open-deveco"
                    | ".DS_Store"
            )
        )
    })
}

fn load_key(path: &Path) -> Result<Ed25519KeyPair, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() == 32 {
        return Ed25519KeyPair::from_seed_unchecked(&bytes)
            .map_err(|error| format!("Invalid Ed25519 seed: {error}"));
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        let trimmed = text.trim();
        if let Ok(seed) = hex_decode::<32>(trimmed) {
            return Ed25519KeyPair::from_seed_unchecked(&seed)
                .map_err(|error| format!("Invalid Ed25519 seed: {error}"));
        }
        if trimmed.starts_with("-----BEGIN") {
            let body = trimmed
                .lines()
                .filter(|line| !line.starts_with("-----"))
                .collect::<String>();
            let der = base64::engine::general_purpose::STANDARD
                .decode(body)
                .map_err(|_| "Invalid PEM private key".to_owned())?;
            return Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der)
                .map_err(|error| format!("Invalid Ed25519 private key: {error}"));
        }
    }
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(&bytes)
        .map_err(|error| format!("Invalid Ed25519 private key: {error}"))
}

fn signing_key(parsed: &Parsed) -> Result<Ed25519KeyPair, String> {
    let path = parsed
        .value("key")
        .or_else(|| parsed.value("private-key"))
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("OPEN_DEVECO_SIGNING_KEY")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .ok_or("Missing signing key: pass --key FILE or set OPEN_DEVECO_SIGNING_KEY")?;
    load_key(&path)
}

fn sign(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    let key = signing_key(&parsed)?;
    let digest = package_digest(&directory)?;
    let signature = key.sign(digest.as_bytes());
    let output = parsed
        .value("out")
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.join("extension.sig"));
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&output, hex_encode(signature.as_ref())).map_err(|e| e.to_string())?;
    println!(
        "SHA-256 {digest}\nPublic key {}\nSigned {}",
        hex_encode(key.public_key().as_ref()),
        output.display()
    );
    if parsed.switch("public-key") {
        println!("{}", hex_encode(key.public_key().as_ref()));
    }
    Ok(())
}

fn keygen(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let output = PathBuf::from(parsed.value("out").unwrap_or("ode-plugin.key"));
    if output.exists() && !parsed.switch("force") {
        return Err(format!("{} already exists (use --force)", output.display()));
    }
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| "Cannot generate Ed25519 key".to_owned())?;
    let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|error| format!("Generated key rejected: {error}"))?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&output, pkcs8.as_ref()).map_err(|e| e.to_string())?;
    let public = hex_encode(key.public_key().as_ref());
    if let Some(path) = parsed.value("public-key-out") {
        write_new(Path::new(path), format!("{public}\n"), true)?;
    }
    println!("Private key: {}\nPublic key: {public}", output.display());
    Ok(())
}

fn collect_package_files(
    root: &Path,
    directory: &Path,
    quota: &mut crate::package::PackageQuota,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    let mut entries = fs::read_dir(directory)
        .map_err(|e| format!("{}: {e}", directory.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_str().ok_or("Non UTF-8 file name")?;
        if matches!(
            name,
            "target" | ".git" | ".svn" | "node_modules" | "oh_modules" | ".open-deveco"
        ) {
            continue;
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!("Package contains a symlink: {name}"));
        }
        let path = entry.path();
        if kind.is_dir() {
            collect_package_files(root, &path, quota, out)?;
        } else if kind.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            let bytes = fs::read(&path).map_err(|e| e.to_string())?;
            let tier = crate::package::QuotaTier::classify(&relative);
            quota.record(tier, bytes.len() as u64)?;
            out.push((relative, bytes));
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct IndexDocument {
    schema_version: u32,
    revision: u64,
    releases: Vec<open_deveco_core::plugin::marketplace::MarketplaceRelease>,
}

fn zip_package(directory: &Path) -> Result<Vec<u8>, String> {
    let mut files = Vec::new();
    let mut quota = crate::package::PackageQuota::new(crate::package::PACKAGE_LIMIT, 0);
    collect_package_files(directory, directory, &mut quota, &mut files)?;
    let total: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    if total > crate::package::PACKAGE_LIMIT as usize {
        return Err("Package resources exceed 32 MiB".into());
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.finish()
        .map(|out| out.into_inner())
        .map_err(|e| e.to_string())
}

fn index(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    if parsed.positionals.is_empty() {
        return Err("Missing RELEASE_DIR".into());
    }
    let key = signing_key(&parsed)?;
    let base_url = parsed.required_value("base-url")?.trim_end_matches('/');
    let out_arg = parsed.value("out").unwrap_or(".");
    let (out_dir, index_name) = if out_arg.ends_with(".json") {
        let path = PathBuf::from(out_arg);
        (
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_path_buf(),
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("index.json")
                .to_owned(),
        )
    } else {
        (PathBuf::from(out_arg), "index.json".to_owned())
    };
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let index_path = out_dir.join(&index_name);
    let signature_path = out_dir.join(format!("{index_name}.sig"));
    let old = {
        if index_path.is_file() {
            let bytes = fs::read(&index_path).map_err(|e| e.to_string())?;
            Some(
                serde_json::from_slice::<IndexDocument>(&bytes)
                    .map_err(|error| format!("Existing {index_name} is invalid: {error}"))?,
            )
        } else {
            None
        }
    };
    let revision = match parsed.value("revision") {
        Some(value) => value
            .parse::<u64>()
            .map_err(|_| "Missing or invalid --revision".to_owned())?,
        None => old.as_ref().map_or(1, |document| document.revision + 1),
    };
    if revision == 0 {
        return Err("Index revision must be a positive integer".into());
    }
    let public = key.public_key().as_ref().to_vec();
    let key_sha256 = hex_encode(&Sha256::digest(&public));
    let mut directories = Vec::new();
    for positional in &parsed.positionals {
        let path = PathBuf::from(positional.as_str());
        if path.join("extension.toml").is_file() {
            directories.push(path);
        } else {
            let mut children = fs::read_dir(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            children.sort_by_key(|entry| entry.file_name());
            for child in children {
                if child.path().join("extension.toml").is_file() {
                    directories.push(child.path());
                }
            }
        }
    }
    if directories.is_empty() {
        return Err("No signed packages with extension.toml were found".into());
    }
    let mut replaced = Vec::new();
    let mut generated = Vec::new();
    for directory in directories {
        let manifest = manifest_plugin(&directory)?;
        let digest = package_digest(&directory)?;
        let sig_path = directory.join("extension.sig");
        let signature = fs::read_to_string(&sig_path).map_err(|_| {
            format!(
                "Missing signature {} (run `ode-plugin sign`)",
                sig_path.display()
            )
        })?;
        let signature = hex_decode::<64>(&signature)?;
        UnparsedPublicKey::new(&ED25519, key.public_key().as_ref())
            .verify(digest.as_bytes(), &signature)
            .map_err(|_| format!("Signature for {} was not made with this key", manifest.id))?;
        let archive = zip_package(&directory)?;
        let file_name = format!("{}-{}.zip", manifest.id, manifest.version);
        fs::write(out_dir.join(&file_name), &archive).map_err(|e| e.to_string())?;
        let metadata_existing = old
            .as_ref()
            .and_then(|document| {
                document.releases.iter().find(|release| {
                    release.id == manifest.id && release.version == manifest.version
                })
            })
            .cloned();
        let release = open_deveco_core::plugin::marketplace::MarketplaceRelease {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            publisher: parsed
                .value("publisher")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if manifest.publisher.is_empty() {
                        manifest.name.clone()
                    } else {
                        manifest.publisher.clone()
                    }
                }),
            version: manifest.version.clone(),
            api_version: manifest.api_version.clone(),
            ide_version: None,
            category: parsed
                .value("category")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if manifest.category.is_empty() {
                        "Other".into()
                    } else {
                        manifest.category.clone()
                    }
                }),
            description: manifest.description.clone(),
            license: parsed
                .value("license")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if manifest.license.is_empty() {
                        "GPL-3.0".into()
                    } else {
                        manifest.license.clone()
                    }
                }),
            url: format!("{base_url}/{file_name}"),
            sha256: hex_encode(&Sha256::digest(&archive)),
            key_sha256: key_sha256.clone(),
            permissions: manifest.permissions.clone(),
            host: manifest.host.clone(),
            yanked: parsed.switch("yanked"),
            released_at: parsed
                .value("released-at")
                .map(|value| {
                    value
                        .parse::<u64>()
                        .map_err(|_| "Invalid --released-at".to_owned())
                })
                .transpose()?
                .or_else(|| metadata_existing.as_ref().map(|old| old.released_at))
                .unwrap_or_else(|| {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |time| time.as_secs())
                }),
            notes: parsed.value("notes").map(str::to_owned).unwrap_or_else(|| {
                metadata_existing
                    .as_ref()
                    .map(|old| old.notes.clone())
                    .unwrap_or_default()
            }),
            screenshots: metadata_existing
                .map(|old| old.screenshots)
                .unwrap_or_default(),
        };
        replaced.push((manifest.id, manifest.version));
        generated.push(release);
    }
    let mut releases = old.map(|document| document.releases).unwrap_or_default();
    releases.retain(|release| {
        !replaced
            .iter()
            .any(|(id, version)| &release.id == id && &release.version == version)
    });
    releases.extend(generated);
    releases.sort_by(|a, b| (&a.id, &a.version).cmp(&(&b.id, &b.version)));
    let document = IndexDocument {
        schema_version: 1,
        revision,
        releases,
    };
    let bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    if bytes.len() > 2 << 20 {
        return Err("Marketplace index exceeds 2 MiB".into());
    }
    fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
    let signature = key.sign(&bytes);
    fs::write(&signature_path, hex_encode(signature.as_ref())).map_err(|e| e.to_string())?;
    println!(
        "Wrote {} (revision {revision}, {} releases)\nPublic key {}\nIndex signature {}",
        index_path.display(),
        document.releases.len(),
        hex_encode(&public),
        signature_path.display()
    );
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct ZedLanguagePreview {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub line_comment: String,
    pub grammar: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZedImportPreview {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub grammars: Vec<String>,
    pub languages: Vec<ZedLanguagePreview>,
    pub language_servers: Vec<String>,
    pub warnings: Vec<String>,
}

impl ZedImportPreview {
    pub fn to_open_deveco_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("# Preview generated by `ode-plugin import-zed`.\n");
        out.push_str("# Build each referenced grammar and add its .wasm path before installing.\n");
        out.push_str(&format!("id = {}\n", toml_string(&self.id)));
        out.push_str(&format!("name = {}\n", toml_string(&self.name)));
        out.push_str(&format!("version = {}\n", toml_string(&self.version)));
        out.push_str("schema_version = 1\napi_version = \"^1.5\"\n");
        if !self.description.is_empty() {
            out.push_str(&format!(
                "description = {}\n",
                toml_string(&self.description)
            ));
        }
        for warning in &self.warnings {
            out.push_str(&format!("# warning: {warning}\n"));
        }
        for grammar in &self.grammars {
            out.push_str(&format!("# grammar: {grammar}\n"));
        }
        for server in &self.language_servers {
            out.push_str(&format!("# language server: {server}\n"));
        }
        for language in &self.languages {
            out.push_str("\n[[languages]]\n");
            out.push_str(&format!("id = {}\n", toml_string(&language.id)));
            out.push_str(&format!("name = {}\n", toml_string(&language.name)));
            out.push_str(&format!(
                "extensions = [{}]\n",
                language
                    .extensions
                    .iter()
                    .map(|extension| toml_string(extension))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            out.push_str(&format!(
                "line_comment = {}\n",
                toml_string(&language.line_comment)
            ));
            if let Some(grammar) = &language.grammar {
                out.push_str(&format!("# grammar = {}\n", toml_string(grammar)));
            }
        }
        out
    }
}

fn preview_zed(directory: &Path) -> Result<ZedImportPreview, String> {
    let manifest_path = directory.join("extension.toml");
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let value: toml::Value = toml::from_str(&raw).map_err(|e| format!("extension.toml: {e}"))?;
    let table = value.as_table().ok_or("extension.toml must be a table")?;
    let id = table
        .get("id")
        .and_then(toml::Value::as_str)
        .ok_or("Missing Zed extension id")?;
    if !valid_id(id) {
        return Err("Invalid Zed extension id".into());
    }
    let name = table
        .get("name")
        .and_then(toml::Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or("Missing Zed extension name")?;
    let version = table
        .get("version")
        .and_then(toml::Value::as_str)
        .ok_or("Missing Zed extension version")?;
    semver::Version::parse(version).map_err(|e| format!("Invalid version: {e}"))?;
    let schema = table
        .get("schema_version")
        .and_then(toml::Value::as_integer)
        .unwrap_or(1);
    if schema != 1 {
        return Err(format!("Unsupported Zed schema_version {schema}"));
    }
    let description = table
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut warnings = Vec::new();
    let grammars = table
        .get("grammars")
        .and_then(toml::Value::as_table)
        .map(|grammars| grammars.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let language_servers = table
        .get("language_servers")
        .and_then(toml::Value::as_table)
        .map(|servers| servers.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if !language_servers.is_empty() {
        warnings.push(
            "Zed language servers must be configured in Open-DevEco language-servers.toml".into(),
        );
    }
    let mut languages = Vec::new();
    let languages_dir = directory.join("languages");
    if languages_dir.is_dir() {
        let mut entries = fs::read_dir(&languages_dir)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                continue;
            }
            let id = entry
                .file_name()
                .to_str()
                .ok_or("Non UTF-8 language directory")?
                .to_owned();
            let config_path = entry.path().join("config.toml");
            let config = if config_path.is_file() {
                let raw = fs::read_to_string(&config_path).map_err(|e| e.to_string())?;
                toml::from_str::<toml::Value>(&raw)
                    .map_err(|e| format!("{}: {e}", config_path.display()))?
            } else {
                toml::Value::Table(Default::default())
            };
            let table = config.as_table();
            let grammar = table
                .and_then(|table| table.get("grammar"))
                .and_then(toml::Value::as_str)
                .map(str::to_owned);
            let name = table
                .and_then(|table| table.get("name"))
                .and_then(toml::Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let extensions = table
                .and_then(|table| table.get("path_suffixes"))
                .and_then(toml::Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(toml::Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let line_comment = table
                .and_then(|table| table.get("line_comments"))
                .and_then(toml::Value::as_array)
                .and_then(|values| values.first())
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .trim_end()
                .to_owned();
            if grammar
                .as_ref()
                .is_some_and(|grammar| !grammars.iter().any(|name| name == grammar))
            {
                warnings.push(format!(
                    "Language {id} references grammar {grammar:?} absent from [grammars]"
                ));
            }
            languages.push(ZedLanguagePreview {
                id,
                name,
                extensions,
                line_comment,
                grammar,
            });
        }
    }
    if languages.is_empty() {
        warnings.push("No languages/<id>/config.toml entries were found".into());
    }
    Ok(ZedImportPreview {
        id: id.to_owned(),
        name: name.to_owned(),
        version: version.to_owned(),
        description,
        grammars,
        languages,
        language_servers,
        warnings,
    })
}

fn import_zed(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    let preview = preview_zed(&directory)?;
    let converted = preview.to_open_deveco_toml();
    if parsed.switch("json") {
        let output = serde_json::to_string_pretty(&preview).map_err(|e| e.to_string())?;
        if let Some(path) = parsed.any_value(&["out", "output"]) {
            fs::write(path, output).map_err(|e| e.to_string())?;
            println!("Wrote preview {}", path);
        } else {
            println!("{output}");
        }
    } else if let Some(path) = parsed.any_value(&["out", "output"]) {
        fs::write(path, &converted).map_err(|e| e.to_string())?;
        println!("Wrote preview {}", path);
    } else {
        print!("{converted}");
    }
    Ok(())
}

fn test(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(args)?;
    let directory = PathBuf::from(parsed.positional(0, "DIR")?);
    let manifest = directory.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!("{} is not a Cargo package", directory.display()));
    }
    let mut command = Command::new("cargo");
    command.arg("test").arg("--manifest-path").arg(&manifest);
    if parsed.switch("release") {
        command.arg("--release");
    }
    if parsed.switch("all-targets") {
        command.arg("--all-targets");
    }
    if !parsed.rest.is_empty() {
        command.arg("--").args(&parsed.rest);
    }
    run_status(command, "cargo test")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_valid_component_modules_and_ids_are_checked() {
        assert!(!placeholder_component().unwrap().is_empty());
        assert!(valid_id("example.tools"));
        assert!(!valid_id("bad/name"));
        assert_eq!(toml_string("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn zed_preview_maps_languages_and_records_warnings() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("extension.toml"),
            "id = \"example.zed\"\nname = \"Zed Demo\"\nversion = \"0.1.0\"\nschema_version = 1\ndescription = \"Demo\"\n[grammars.demo]\nrepository = \"https://example.com/demo\"\nrev = \"main\"\n[language_servers.demo]\ncommand = \"demo-lsp\"\n",
        )
        .unwrap();
        fs::create_dir_all(directory.path().join("languages/demo")).unwrap();
        fs::write(
            directory.path().join("languages/demo/config.toml"),
            "name = \"Demo\"\ngrammar = \"demo\"\npath_suffixes = [\"demo\"]\nline_comments = [\"# \"]\n",
        )
        .unwrap();
        let preview = preview_zed(directory.path()).unwrap();
        assert_eq!(preview.languages[0].id, "demo");
        assert_eq!(preview.languages[0].extensions, vec!["demo".to_owned()]);
        assert_eq!(preview.languages[0].line_comment, "#");
        assert_eq!(preview.language_servers, vec!["demo".to_owned()]);
        let converted = preview.to_open_deveco_toml();
        assert!(converted.contains("[[languages]]"));
        assert!(converted.contains("id = \"demo\""));
        assert!(converted.contains("language server: demo"));
    }
}
