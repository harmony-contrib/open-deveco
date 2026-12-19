//! ArkGuard is invoked by Hvigor. Only the release variant is edited here.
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

fn options(doc: &Value) -> CoreResult<&Value> {
    if !doc.is_object() || (!doc["buildOptionSet"].is_null() && !doc["buildOptionSet"].is_array()) {
        return Err(invalid("Invalid buildOptionSet"));
    }
    let mut variants = doc["buildOptionSet"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["name"] == "release");
    let release = variants.next().unwrap_or(&Value::Null);
    if variants.next().is_some() {
        return Err(invalid("Duplicate release variant"));
    }
    let local = &release["arkOptions"]["obfuscation"]["ruleOptions"];
    let base = &doc["buildOption"]["arkOptions"]["obfuscation"]["ruleOptions"];
    let result = if local.is_null() { base } else { local };
    if !result.is_null() && !result.is_object()
        || !result["enable"].is_null() && !result["enable"].is_boolean()
    {
        return Err(invalid("Invalid ArkGuard ruleOptions"));
    }
    Ok(result)
}

fn snapshot(root: &Path, module: &ModuleInfo, selected: usize) -> CoreResult<Snapshot> {
    // Compare native canonical paths on both sides of the containment check.
    let root = root.canonicalize().map_err(io)?;
    let dir = module.root.canonicalize().map_err(io)?;
    if !dir.starts_with(&root) || dir == root {
        return Err(invalid("Invalid module path"));
    }
    let profile = dir.join(PROFILE);
    let original = document(&profile)?;
    let doc: Value = json5::from_str(original.as_deref().unwrap_or("{}"))
        .map_err(|_| invalid("Invalid module build-profile.json5"))?;
    let options = options(&doc)?;
    let enabled = options["enable"].as_bool().unwrap_or(false);
    let mut files = Vec::new();
    if !options["files"].is_null() {
        for file in options["files"]
            .as_array()
            .ok_or_else(|| invalid("Invalid ruleOptions.files"))?
        {
            let name = file
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalid("Expected an ArkGuard rule path"))?;
            files.push(name.to_string())
        }
    }
    if files.is_empty() {
        files.push(RULES.into())
    }
    let name = Path::new(
        files
            .get(selected)
            .ok_or_else(|| invalid("Missing ArkGuard rule file"))?,
    );
    if name.is_absolute() || name.extension().and_then(|s| s.to_str()) != Some("txt") {
        return Err(invalid("Expected a relative .txt file"));
    }
    let path = dir.join(name);
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Invalid rules path"))?
        .canonicalize()
        .map_err(io)?;
    if !parent.starts_with(&root) {
        return Err(invalid("Rules outside the project"));
    }
    let rule = parent.join(
        name.file_name()
            .ok_or_else(|| invalid("Invalid rules filename"))?,
    );
    let text = document(&rule)?;
    let mut hash = Sha256::new();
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

fn load(root: &Path, module: &str, selected: usize) -> CoreResult<Snapshot> {
    let info = super::detect_project(root)?;
    let module = info
        .modules
        .iter()
        .find(|m| m.name == module)
        .ok_or_else(|| invalid("Unknown module"))?;
    snapshot(&info.root, module, selected)
}

pub(crate) fn read(root: &Path, module: &str, file: usize) -> CoreResult<Obfuscation> {
    Ok(load(root, module, file)?.draft)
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
            | "-keep-source-of-decorator"
            | "-apply-namecache"
            | "-print-namecache" => true,
            "-disable-obfuscation" if release => {
                return Err(invalid(format!("ArkGuard {number}: {flag}")));
            }
            "-disable-obfuscation"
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
        pending = (list && !arg && !matches!(flag, "-print-kept-names" | "-print-namecache"))
            .then_some(number);
    }
    if let Some(n) = pending {
        return Err(invalid(format!("ArkGuard {n}: expected a path or name")));
    }
    Ok(())
}

fn release_options(doc: &mut Value) -> CoreResult<&mut Value> {
    if doc["buildOptionSet"].is_null() {
        doc["buildOptionSet"] = json!([])
    }
    let set = doc["buildOptionSet"]
        .as_array_mut()
        .ok_or_else(|| invalid("Invalid buildOptionSet"))?;
    let i = set
        .iter()
        .position(|v| v["name"] == "release")
        .unwrap_or_else(|| {
            set.push(json!({"name":"release"}));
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
    validate(&draft.rules, draft.enabled)?;
    let s = load(root, &draft.module, draft.selected)?;
    if s.draft.revision != draft.revision || s.draft.files != draft.files {
        return Err(invalid("ArkGuard files changed. Reload the module."));
    }
    let mut next = s.doc.clone();
    let opts = release_options(&mut next)?;
    opts["enable"] = draft.enabled.into();
    opts["files"] = json!(draft.files);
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
    read(root, &draft.module, draft.selected)
}

pub(crate) fn plan(root: &Path, product: &str) -> CoreResult<ReleasePlan> {
    let info = super::detect_project(root)?;
    if !info.products.iter().any(|p| p.name == product) {
        return Err(invalid("Unknown release product"));
    }
    let mut modules = vec![];
    for module in &info.modules {
        if module.kind == ModuleKind::Har {
            continue;
        }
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
        let first = snapshot(&info.root, module, 0)?;
        if !first.draft.enabled
            || options(&first.doc)?["files"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            return Err(invalid(format!(
                "{}: enable ArkGuard in ObfuscationHelper",
                module.name
            )));
        }
        for i in 0..first.draft.files.len() {
            let file = if i == 0 {
                &first
            } else {
                &snapshot(&info.root, module, i)?
            };
            let text = file
                .text
                .as_deref()
                .ok_or_else(|| invalid(format!("Missing {}", file.draft.files[i])))?;
            validate(text, true)?;
        }
        modules.push(ReleaseModule {
            name: module.name.clone(),
            directory: module.root.canonicalize().map_err(io)?,
            target: target.name.clone(),
        });
    }
    if modules.is_empty() {
        return Err(invalid("No modules for this product"));
    }
    Ok(ReleasePlan {
        product: product.into(),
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
        assert!(plan(root, "store").is_err());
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
