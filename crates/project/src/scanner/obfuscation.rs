//! ArkGuard is invoked by Hvigor. Edit the selected non-debug variant only.
use super::changes::{Change, commit, invalid, io};
use open_deveco_core::{
    CoreResult, ModuleInfo, ModuleKind, Obfuscation, ProjectService, ReleaseModule, ReleasePlan,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const PROFILE: &str = "build-profile.json5";
const RULES: &str = "./obfuscation-rules.txt";

fn document(path: &Path) -> CoreResult<Option<String>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= 4 * 1024 * 1024 => {
            fs::read_to_string(path).map(Some).map_err(io)
        }
        Ok(_) => Err(invalid(format!(
            "Expected a regular file under 4 MiB: {}",
            path.display()
        ))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io(err)),
    }
}

struct Snapshot {
    profile: PathBuf,
    original: Option<String>,
    doc: Value,
    rule: PathBuf,
    text: Option<String>,
    draft: Obfuscation,
}

struct Options {
    enabled: bool,
    files: Vec<String>,
    consumers: Vec<String>,
}

fn options(doc: &Value, mode: &str, kind: ModuleKind) -> CoreResult<Options> {
    if !doc.is_object() || (!doc["buildOptionSet"].is_null() && !doc["buildOptionSet"].is_array()) {
        return Err(invalid("Invalid buildOptionSet"));
    }
    let mut variants = doc["buildOptionSet"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["name"] == mode);
    let variant = variants.next().unwrap_or(&Value::Null);
    if variants.next().is_some() {
        return Err(invalid(format!("Duplicate build variant: {mode}")));
    }
    for mut node in [variant, &doc["buildOption"]] {
        for key in ["arkOptions", "obfuscation", "ruleOptions"] {
            node = &node[key];
            if !node.is_null() && !node.is_object() {
                return Err(invalid(format!("Invalid {key}")));
            }
        }
    }
    let local = &variant["arkOptions"]["obfuscation"];
    let base = &doc["buildOption"]["arkOptions"]["obfuscation"];
    let resolve = |key: &str| {
        if local["ruleOptions"][key].is_null() {
            &base["ruleOptions"][key]
        } else {
            &local["ruleOptions"][key]
        }
    };
    let enabled = match resolve("enable") {
        Value::Null => false,
        Value::Bool(value) => *value,
        _ => return Err(invalid("Invalid ArkGuard ruleOptions.enable")),
    };
    let paths = |v: &Value| -> CoreResult<Vec<String>> {
        if v.is_null() {
            return Ok(vec![]);
        }
        v.as_array()
            .ok_or_else(|| invalid("Invalid ArkGuard rule files"))?
            .iter()
            .map(|file| {
                file.as_str()
                    .filter(|name| !name.trim().is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| invalid("Expected an ArkGuard rule path"))
            })
            .collect()
    };
    let consumers = if matches!(kind, ModuleKind::Har | ModuleKind::Hsp) {
        paths(local.get("consumerFiles").unwrap_or(&base["consumerFiles"]))?
    } else {
        Vec::new()
    };
    Ok(Options {
        enabled,
        files: paths(resolve("files"))?,
        consumers,
    })
}

fn profile(root: &Path, module: &ModuleInfo) -> CoreResult<(PathBuf, Option<String>, Value)> {
    let dir = module.root.canonicalize().map_err(io)?;
    if !dir.starts_with(root) || dir == root {
        return Err(invalid("Invalid module path"));
    }
    let profile = dir.join(PROFILE);
    let original = document(&profile)?;
    let doc: Value = json5::from_str(original.as_deref().unwrap_or("{}"))
        .map_err(|_| invalid("Invalid module build-profile.json5"))?;
    Ok((profile, original, doc))
}

fn rule_path(root: &Path, dir: &Path, file: &str) -> CoreResult<PathBuf> {
    let name = Path::new(file);
    if name.is_absolute() || name.extension().and_then(|s| s.to_str()) != Some("txt") {
        return Err(invalid("Expected a relative .txt file"));
    }
    let path = dir.join(name);
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Invalid rules path"))?
        .canonicalize()
        .map_err(io)?;
    if !parent.starts_with(root) {
        return Err(invalid("Rules outside the project"));
    }
    Ok(parent.join(
        name.file_name()
            .ok_or_else(|| invalid("Invalid rules filename"))?,
    ))
}

fn snapshot(root: &Path, module: &ModuleInfo, selected: usize, mode: &str) -> CoreResult<Snapshot> {
    let root = root.canonicalize().map_err(io)?;
    let (profile, original, doc) = profile(&root, module)?;
    let Options {
        enabled,
        mut files,
        consumers,
    } = options(&doc, mode, module.kind)?;
    if files.is_empty() {
        files.push(RULES.into());
    }
    let name = files
        .iter()
        .chain(&consumers)
        .nth(selected)
        .ok_or_else(|| invalid("Missing ArkGuard rule file"))?;
    let rule = rule_path(&root, profile.parent().unwrap(), name)?;
    let text = document(&rule)?;
    let mut hash = Sha256::new();
    hash.update(mode.as_bytes());
    for (p, body) in [(&profile, &original), (&rule, &text)] {
        hash.update(p.as_os_str().as_encoded_bytes());
        hash.update([body.is_some() as u8]);
        if let Some(raw) = body {
            hash.update(Sha256::digest(raw))
        }
    }
    let revision = format!("{:x}", hash.finalize());
    let draft = Obfuscation {
        module: module.name.clone(),
        build_mode: mode.into(),
        consumer_files: consumers,
        enabled,
        files,
        selected,
        rules: text.clone().unwrap_or_default(),
        revision,
    };
    Ok(Snapshot {
        profile,
        original,
        doc,
        rule,
        text,
        draft,
    })
}

fn check_mode(modes: &[String], mode: &str) -> CoreResult<()> {
    if mode.is_empty() || mode.eq_ignore_ascii_case("debug") || !modes.iter().any(|m| m == mode) {
        return Err(invalid("Unknown or debug release mode"));
    }
    Ok(())
}

fn load(root: &Path, module: &str, selected: usize, mode: &str) -> CoreResult<Snapshot> {
    let info = super::detect_project(root)?;
    check_mode(&info.build_modes, mode)?;
    let module = info
        .modules
        .iter()
        .find(|m| m.name == module)
        .ok_or_else(|| invalid("Unknown module"))?;
    snapshot(&info.root, module, selected, mode)
}

pub(crate) fn read(root: &Path, module: &str, file: usize) -> CoreResult<Obfuscation> {
    read_mode(root, module, file, "release")
}

pub(crate) fn read_mode(
    root: &Path,
    module: &str,
    file: usize,
    mode: &str,
) -> CoreResult<Obfuscation> {
    Ok(load(root, module, file, mode)?.draft)
}

// Validate directives before staging either file. ArkGuard also accepts a list
// of paths or identifiers on subsequent lines after a keep directive.
fn validate(text: &str, release: bool) -> CoreResult<()> {
    if text.len() > 4 * 1024 * 1024 || text.contains('\0') {
        return Err(invalid("Invalid rules file"));
    }
    let mut list = false;
    let mut pending = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let number = i + 1;
        if !line.starts_with('-') {
            if !list {
                return Err(invalid(format!("ArkGuard {number}: expected a directive")));
            }
            pending = None;
            continue;
        }
        if let Some(n) = pending {
            return Err(invalid(format!("ArkGuard {n}: expected a path or name")));
        }
        let mut parts = line.split_whitespace();
        let flag = parts.next().unwrap();
        list = match flag {
            "-keep"
            | "-keep-global-name"
            | "-keep-property-name"
            | "-keep-file-name"
            | "-keep-dts"
            | "-keep-comments"
            | "-keep-uncompact"
            | "-remove-nosideeffects-calls"
            | "-extra-options"
            | "-keep-source-of-decorator"
            | "-apply-namecache"
            | "-print-namecache" => true,
            "-disable-obfuscation" if release => {
                return Err(invalid(format!("ArkGuard {number}: {flag}")));
            }
            "-disable-obfuscation"
            | "-enable-bytecode-obfuscation"
            | "-enable-bytecode-obfuscation-arkui"
            | "-enable-bytecode-obfuscation-debugging"
            | "-enable-bytecode-obfuscation-enhanced"
            | "-enable-lib-obfuscation-options"
            | "-use-keep-in-source"
            | "-keep-parameter-names"
            | "-keep-object-props"
            | "-enable-property-obfuscation"
            | "-enable-toplevel-obfuscation"
            | "-enable-filename-obfuscation"
            | "-enable-export-obfuscation"
            | "-compact"
            | "-remove-log"
            | "-remove-comments"
            | "-enable-string-property-obfuscation"
            | "-enable-local-obfuscation"
            | "-enable-at-keep"
            | "-enable-keep-parameter-names" => false,
            "-print-kept-names" => true,
            _ => return Err(invalid(format!("ArkGuard {number}: unknown rule {flag}"))),
        };
        let arg = parts.next().is_some();
        if !list && arg {
            return Err(invalid(format!("ArkGuard {number}: unexpected value")));
        }
        pending = (list
            && !arg
            && !matches!(
                flag,
                "-print-kept-names" | "-print-namecache" | "-extra-options"
            ))
        .then_some(number);
    }
    if let Some(n) = pending {
        return Err(invalid(format!("ArkGuard {n}: expected a path or name")));
    }
    Ok(())
}

fn release_options<'a>(doc: &'a mut Value, mode: &str) -> CoreResult<&'a mut Value> {
    if doc["buildOptionSet"].is_null() {
        doc["buildOptionSet"] = json!([])
    }
    let set = doc["buildOptionSet"]
        .as_array_mut()
        .ok_or_else(|| invalid("Invalid buildOptionSet"))?;
    let i = set
        .iter()
        .position(|v| v["name"] == mode)
        .unwrap_or_else(|| {
            set.push(json!({"name":mode}));
            set.len() - 1
        });
    let mut node = &mut set[i];
    for key in ["arkOptions", "obfuscation", "ruleOptions"] {
        if node[key].is_null() {
            node[key] = json!({})
        }
        node = node
            .get_mut(key)
            .filter(|v| v.is_object())
            .ok_or_else(|| invalid(format!("Invalid {key}")))?;
    }
    Ok(node)
}

pub(crate) fn save(
    project: &dyn ProjectService,
    root: &Path,
    draft: &Obfuscation,
) -> CoreResult<Obfuscation> {
    let consumer = draft.selected >= draft.files.len();
    validate(&draft.rules, draft.enabled && !consumer)?;
    let s = load(root, &draft.module, draft.selected, &draft.build_mode)?;
    if s.draft.revision != draft.revision
        || s.draft.files != draft.files
        || s.draft.consumer_files != draft.consumer_files
    {
        return Err(invalid("ArkGuard files changed. Reload the module."));
    }
    let mut next = s.doc.clone();
    if s.draft.enabled != draft.enabled || !consumer && s.text.is_none() {
        let opts = release_options(&mut next, &draft.build_mode)?;
        opts["enable"] = draft.enabled.into();
        if !consumer {
            opts["files"] = json!(draft.files);
        }
    }
    let mut changes = vec![];
    if s.text.as_deref() != Some(&draft.rules) {
        changes.push(Change {
            path: s.rule,
            original: s.text,
            next: draft.rules.clone(),
        });
    }
    if s.doc != next {
        let updated =
            open_deveco_json5_edit::patch(s.original.as_deref().unwrap_or("{}"), &s.doc, &next)
                .map_err(invalid)?;
        changes.push(Change {
            path: s.profile,
            original: s.original,
            next: updated,
        });
    }
    commit(
        project,
        &root.canonicalize().map_err(io)?,
        &changes,
        "ArkGuard",
    )?;
    read_mode(root, &draft.module, draft.selected, &draft.build_mode)
}

pub(crate) fn plan(root: &Path, product: &str) -> CoreResult<ReleasePlan> {
    plan_mode(root, product, "release")
}

pub(crate) fn plan_mode(root: &Path, product: &str, mode: &str) -> CoreResult<ReleasePlan> {
    let info = super::detect_project(root)?;
    if !info.products.iter().any(|p| p.name == product) {
        return Err(invalid("Unknown release product"));
    }
    check_mode(&info.build_modes, mode)?;
    let root = info.root.canonicalize().map_err(io)?;
    let mut modules = vec![];
    for module in &info.modules {
        let mut targets = module.targets.iter().filter(|t| t.applies_to(product));
        let Some(target) = targets.next() else {
            continue;
        };
        if targets.next().is_some() {
            return Err(invalid(format!(
                "{}: ambiguous product target",
                module.name
            )));
        }
        let (path, _, doc) = profile(&root, module)?;
        let directory = path.parent().unwrap();
        let options = options(&doc, mode, module.kind)?;
        // Library consumers are independent of the library's own setting.
        // Unconfigured and disabled local rules have no required rule file.
        for (files, enabled) in [(&options.files, true), (&options.consumers, false)] {
            if enabled && !options.enabled {
                continue;
            }
            for file in files {
                let text = document(&rule_path(&root, directory, file)?)?
                    .ok_or_else(|| invalid(format!("{}: missing {file}", module.name)))?;
                validate(&text, enabled)?;
            }
        }
        modules.push(ReleaseModule {
            name: module.name.clone(),
            kind: module.kind,
            obfuscated: options.enabled,
            directory: directory.to_path_buf(),
            target: target.name.clone(),
        });
    }
    if modules.is_empty() {
        return Err(invalid("No modules for this product"));
    }
    Ok(ReleasePlan {
        product: product.into(),
        build_mode: mode.into(),
        modules,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectManager;
    fn fixture() -> (tempfile::TempDir, ProjectManager) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(PROFILE),"{app:{products:[{name:'store'},{name:'other'}]},modules:[{name:'entry',targets:[{name:'phone',applyToProducts:['store']}]}]}").unwrap();
        fs::create_dir(root.join("entry")).unwrap();
        fs::write(
            root.join("entry").join(PROFILE),
            "{/*keep*/ buildOptionSet:[{name:'debug',custom:1}]}",
        )
        .unwrap();
        let svc = ProjectManager::with_db_path(root.join("project.db"));
        (dir, svc)
    }
    #[test]
    fn preserves_the_debug_variant_and_prevents_stale_writes() {
        let (dir, svc) = fixture();
        let root = dir.path();
        let mut draft = read(root, "entry", 0).unwrap();
        assert!(!plan(root, "store").unwrap().modules[0].obfuscated);
        draft.enabled = true;
        draft.rules =
            "# protected\n-enable-property-obfuscation\n-compact\n-keep\n./src/**/Api.ets\n".into();
        let saved = save(&svc, root, &draft).unwrap();
        assert_eq!(draft.rules, saved.rules);
        assert!(saved.enabled);
        assert!(save(&svc, root, &draft).is_err());
        let raw = fs::read_to_string(root.join("entry").join(PROFILE)).unwrap();
        assert!(raw.contains("/*keep*/") && raw.contains("custom"));
        assert_eq!(plan(root, "store").unwrap().modules[0].target, "phone");
        assert!(plan(root, "other").is_err());
        fs::write(root.join("entry").join(RULES), "-disable-obfuscation").unwrap();
        assert!(save(&svc, root, &saved).is_err());
        assert!(plan(root, "store").is_err());
    }
    #[test]
    fn reading_rules_for_display_never_rewrites_project_files() {
        let (dir, _) = fixture();
        let root = dir.path();
        let profile = root.join("entry").join(PROFILE);
        let before = fs::read(&profile).unwrap();
        let draft = read(root, "entry", 0).unwrap();
        assert!(draft.files == [RULES]);
        assert!(draft.rules.is_empty());
        assert!(!root.join("entry").join(RULES).exists());
        assert_eq!(fs::read(&profile).unwrap(), before);
    }

    #[test]
    fn checks_each_file_and_keeps_custom_paths_and_options() {
        let (dir, svc) = fixture();
        let root = dir.path();
        let module = root.join("entry");
        fs::write(module.join(PROFILE),"{buildOptionSet:[{name:'release',arkOptions:{obfuscation:{ruleOptions:{enable:true,files:['a.txt','b.txt'],custom:42}}}}]}").unwrap();
        fs::write(module.join("a.txt"), "-compact\n").unwrap();
        assert!(plan(root, "store").is_err());
        let mut draft = read(root, "entry", 1).unwrap();
        draft.rules = "-keep".into();
        assert!(save(&svc, root, &draft).is_err());
        assert!(!module.join("b.txt").exists());
        draft.rules = "-keep-global-name\nPublicAPI".into();
        let result = save(&svc, root, &draft).unwrap();
        assert_eq!(result.files, ["a.txt", "b.txt"]);
        assert_eq!(
            fs::read_to_string(module.join("a.txt")).unwrap(),
            "-compact\n"
        );
        assert!(plan(root, "store").is_ok());
        fs::write(
            module.join(PROFILE),
            "{buildOption:{arkOptions:{obfuscation:{ruleOptions:{files:['../../outside.txt']}}}}}",
        )
        .unwrap();
        assert!(read(root, "entry", 0).is_err());
    }
    #[test]
    fn custom_modes_keep_library_consumer_files_separate_and_validate_every_rule() {
        let (dir, svc) = fixture();
        let root = dir.path();
        fs::write(
            root.join(PROFILE),
            r#"{
            app: {products:[{name:"store"}], buildModeSet:[{name:"production"}]},
            modules:[{name:"api"},{name:"widgets"}]
        }"#,
        )
        .unwrap();
        for (name, kind) in [("api", "har"), ("widgets", "shared")] {
            let module = root.join(name);
            fs::create_dir_all(module.join("src/main")).unwrap();
            fs::write(
                module.join("src/main/module.json5"),
                format!("{{module:{{type:'{kind}'}}}}"),
            )
            .unwrap();
            fs::write(
                module.join(PROFILE),
                r#"{
                buildOption:{arkOptions:{obfuscation:{
                    consumerFiles:["api.txt"],
                    ruleOptions:{enable:false, files:["missing.txt"]}
                }}},
                buildOptionSet:[{name:"production", arkOptions:{obfuscation:{
                    ruleOptions:{enable:true,files:["publish.txt"]}
                }}}]
            }"#,
            )
            .unwrap();
            fs::write(module.join("api.txt"), "-keep-global-name Library\n").unwrap();
            fs::write(module.join("publish.txt"), "-enable-bytecode-obfuscation\n").unwrap();
        }
        let plain = svc.release_plan(root, "store").unwrap();
        assert!(plain.modules.iter().all(|m| !m.obfuscated));
        let selected = svc
            .release_plan_for_mode(root, "store", "production")
            .unwrap();
        assert_eq!(selected.build_mode, "production");
        assert_eq!(selected.modules.len(), 2);
        assert_eq!(selected.modules[0].kind, ModuleKind::Har);
        assert_eq!(selected.modules[1].kind, ModuleKind::Hsp);
        assert!(selected.modules.iter().all(|m| m.obfuscated));
        assert!(plan_mode(root, "store", "missing").is_err());
        assert!(plan_mode(root, "store", "debug").is_err());
        let mut draft = svc
            .obfuscation_for_mode(root, "api", 1, "production")
            .unwrap();
        assert_eq!(draft.consumer_files, ["api.txt"]);
        assert_eq!(draft.files, ["publish.txt"]);
        draft.rules = "-keep-global-name Consumer\n".into();
        let original = fs::read(root.join("api").join(PROFILE)).unwrap();
        svc.save_obfuscation(root, &draft).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("api/api.txt")).unwrap(),
            draft.rules
        );
        assert_eq!(fs::read(root.join("api").join(PROFILE)).unwrap(), original);
        let mut custom = read_mode(root, "api", 0, "production").unwrap();
        custom.enabled = false;
        svc.save_obfuscation(root, &custom).unwrap();
        assert!(!plan_mode(root, "store", "production").unwrap().modules[0].obfuscated);
        assert_eq!(read(root, "api", 0).unwrap().files, ["missing.txt"]);
        fs::write(root.join("widgets/api.txt"), "-keep").unwrap();
        assert!(plan_mode(root, "store", "production").is_err());
        assert!(plan(root, "store").is_err());
    }

    #[test]
    fn bytecode_and_source_options_keep_their_argument_contracts() {
        let rules = "-enable-bytecode-obfuscation\n-enable-bytecode-obfuscation-arkui\n-enable-bytecode-obfuscation-debugging\n-enable-bytecode-obfuscation-enhanced\n-enable-lib-obfuscation-options\n-use-keep-in-source\n-keep-parameter-names\n-keep-object-props\n-keep-uncompact\n./src/index.ets\n-remove-nosideeffects-calls console.info\n";
        validate(rules, true).unwrap();
        assert!(validate("-enable-bytecode-obfuscation xyz", true).is_err());
        assert!(validate("-enable-bytecode-obfuscation-unknown", true).is_err());
        assert!(validate("-keep-uncompact", true).is_err());
    }

    #[test]
    fn reports_malformed_rules_with_the_line() {
        for bad in [
            "-keep",
            "-compact arg",
            "-typo",
            "orphan",
            "-disable-obfuscation",
        ] {
            assert!(
                validate(&format!("# ok\n{bad}"), true)
                    .unwrap_err()
                    .to_string()
                    .contains("2")
            );
        }
        assert!(validate("-keep ./src/** # keep API\n-compact", true).is_ok());
    }
}
