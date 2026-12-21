//! Index declaration names once. Keep byte offsets rather than retaining the
//! SDK sources; read the documentation of matching declarations on demand.
use super::*;
use open_deveco_core::{LanguageBuildReport, LanguageBuildRequest};
use open_deveco_toolchain::{discover, stream};
use regex::Regex;
use std::{
    collections::BTreeMap,
    io::Write,
    process::Command,
    sync::{LazyLock, atomic::Ordering},
    time::SystemTime,
};

#[derive(Default)]
pub(crate) struct ApiIndex {
    roots: Vec<PathBuf>,
    revisions: Vec<Option<(SystemTime, u64)>>,
    modules: Vec<Module>,
}
struct Module {
    path: PathBuf,
    name: String,
    search: String,
    declarations: Vec<Declaration>,
}
struct Declaration {
    key: String,
    name: Range<usize>,
    signature: Range<usize>,
    docs: Range<usize>,
    line: u32,
}

static DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?:(?:export|declare|default|static|public|readonly|abstract|async|get|set|final)\s+)*(?:(?:function|class|namespace|interface|enum|struct|type|const|let|var)\s+)?([\w$]+)\s*(?:\??[:(]|[<={]|extends\b|implements\b)"
).unwrap()
});
fn declarations(text: &str, sdk: bool) -> Vec<Declaration> {
    let mut items = vec![];
    let mut comment = None;
    let mut pending = None;
    let mut offset = 0;
    for (line_no, raw) in text.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += raw.len();
        let mut line = raw.trim_start();
        if line.starts_with("/*") {
            comment = Some(start);
        }
        if let Some(from) = comment {
            let Some((_, remaining)) = line.split_once("*/") else {
                continue;
            };
            comment = None;
            if text[from..].trim_start().starts_with("/**") {
                pending = Some(from..offset - remaining.len());
            }
            line = remaining.trim_start();
        }
        if line.is_empty() || line.starts_with('@') || line.starts_with("//") {
            continue;
        }
        let at = offset - line.len();
        let docs = pending.take().unwrap_or(at..at);
        if docs.is_empty() && !line.starts_with("export ") && !(sdk && line.starts_with("declare "))
        {
            continue;
        }
        let Some(caps) = DECL.captures(line) else {
            continue;
        };
        let id = caps.get(1).unwrap();
        // A kit's module documentation can precede an import or re-export.
        // The declarations themselves are indexed under the source modules.
        if sdk && matches!(id.as_str(), "import" | "export") {
            continue;
        }
        let mut end = at;
        let mut balance = 0_i32;
        for part in text[at..].split_inclusive('\n').take(32) {
            for c in part.chars() {
                match c {
                    '(' => balance += 1,
                    ')' => balance -= 1,
                    _ => {}
                }
            }
            end += part.len();
            if balance <= 0 {
                break;
            }
        }
        let name = at + id.start()..at + id.end();
        items.push(Declaration {
            key: id.as_str().to_lowercase(),
            name,
            signature: at..end,
            docs,
            line: line_no as u32,
        });
    }
    items
}
impl Module {
    fn entry(&self, text: &str, decl: &Declaration) -> CoreResult<ApiEntry> {
        let name = text
            .get(decl.name.clone())
            .filter(|s| s.to_lowercase() == decl.key)
            .ok_or_else(|| invalid("SDK declarations changed. Refresh the index."))?;
        let raw = text
            .get(decl.signature.clone())
            .ok_or_else(|| invalid("SDK signature changed"))?;
        let mut signature = raw.trim().trim_end_matches('{').trim_end();
        if !self.path.to_string_lossy().contains(".d.")
            && let Some((before, _)) = signature.split_once(" {")
        {
            signature = before;
        }
        let column = text[..decl.name.start]
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32;
        let pos = |column| TextPosition {
            line: decl.line,
            column,
        };
        let range = TextRange {
            start: pos(column),
            end: pos(column + name.encode_utf16().count() as u32),
        };
        let mut entry = ApiEntry {
            site: SymbolSite {
                label: name.into(),
                location: LocationLink {
                    file: self.path.clone(),
                    range,
                },
            },
            module: self.name.clone(),
            signature: signature.into(),
            summary: String::new(),
            since: String::new(),
            permission: String::new(),
            syscap: String::new(),
            parameters: vec![],
            example: String::new(),
        };
        let mut section = "";
        for raw in text
            .get(decl.docs.clone())
            .ok_or_else(|| invalid("SDK documentation changed"))?
            .trim()
            .trim_start_matches("/**")
            .trim_end_matches("*/")
            .lines()
        {
            let mut line = raw.trim().trim_start_matches('*').trim_start();
            if line.starts_with('@') {
                let (tag, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                line = value.trim();
                section = tag;
            }
            if line.is_empty() {
                continue;
            }
            match section {
                "" | "@description" => {
                    if !entry.summary.is_empty() {
                        entry.summary.push(' ');
                    }
                    entry.summary.push_str(line);
                }
                "@since" if entry.since.is_empty() => entry.since = line.into(),
                "@syscap" => entry.syscap = line.into(),
                "@permission" => entry.permission = line.into(),
                "@param" => {
                    let line = line
                        .strip_prefix('{')
                        .and_then(|s| s.split_once('}'))
                        .map_or(line, |(_, s)| s.trim_start());
                    let (param, desc) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                    entry
                        .parameters
                        .push((param.into(), desc.trim_start_matches(['-', ' ']).into()));
                    section = "@continuation";
                }
                "@example" => {
                    entry.example.push_str(line);
                    entry.example.push('\n');
                }
                _ => {}
            }
        }
        Ok(entry)
    }
}
fn module_id(path: &Path) -> String {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    file.strip_suffix(".d.ets")
        .or_else(|| file.strip_suffix(".d.ts"))
        .unwrap_or(&file)
        .to_owned()
}
impl ApiIndex {
    // Probe the declaration directories and package revision, not the
    // potentially thousands of declarations, on each keystroke.
    fn revisions(roots: &[PathBuf]) -> Vec<Option<(SystemTime, u64)>> {
        roots
            .iter()
            .flat_map(|root| {
                ["api", "kits", "oh-uni-package.json"].map(|name| {
                    let meta = root.join(name).metadata().ok()?;
                    Some((meta.modified().ok()?, meta.len()))
                })
            })
            .collect()
    }

    fn build(roots: Vec<PathBuf>) -> CoreResult<Self> {
        let revisions = Self::revisions(&roots);
        let mut kits = BTreeMap::new();
        let mut modules = vec![];
        let is_api = |s: &str| s.ends_with(".d.ets") || s.ends_with(".d.ts");
        for root in &roots {
            for path in discover(&root.join("kits"), false, is_api) {
                let text = fs::read_to_string(&path).map_err(invalid)?;
                for line in text.lines() {
                    if let Some((_, spec)) = line.rsplit_once(" from ") {
                        let spec = spec.trim().trim_end_matches(';').trim_matches(['\'', '"']);
                        kits.insert(spec.to_owned(), module_id(&path));
                    }
                }
            }
        }
        for root in &roots {
            for dir in ["kits", "api"] {
                for path in discover(&root.join(dir), false, is_api) {
                    let text = fs::read_to_string(&path).map_err(invalid)?;
                    let declarations = declarations(&text, true);
                    if declarations.is_empty() {
                        continue;
                    }
                    let id = module_id(&path);
                    let name = kits
                        .get(&id)
                        .map_or_else(|| id.clone(), |kit| format!("{kit} / {id}"));
                    modules.push(Module {
                        path,
                        search: name.to_lowercase(),
                        name,
                        declarations,
                    });
                }
            }
        }
        Ok(Self {
            roots,
            revisions,
            modules,
        })
    }
    fn query(&self, term: &str) -> CoreResult<Vec<ApiEntry>> {
        let term = term.trim().to_lowercase();
        let mut results = vec![];
        for rank in 0..3 {
            for module in &self.modules {
                let by_module = module.search.contains(&term);
                let mut source = None;
                for item in &module.declarations {
                    let score = if item.key == term {
                        0
                    } else if item.key.starts_with(&term) {
                        1
                    } else if by_module || item.key.contains(&term) {
                        2
                    } else {
                        continue;
                    };
                    if score != rank {
                        continue;
                    }
                    if source.is_none() {
                        source = Some(fs::read_to_string(&module.path).map_err(invalid)?);
                    }
                    results.push(module.entry(source.as_deref().unwrap(), item)?);
                    if results.len() >= 100 {
                        return Ok(results);
                    }
                }
            }
        }
        Ok(results)
    }
}
impl LspManager {
    pub(crate) fn sdk_reference(&self, query: &str) -> CoreResult<Vec<ApiEntry>> {
        let roots = self.sdk_ets_dirs();
        if roots.is_empty() {
            return Err(invalid(
                "Configure the HarmonyOS SDK to browse API Reference",
            ));
        }
        self.query_reference(query, roots)
            .map(Option::unwrap_or_default)
    }

    pub(crate) fn sdk_reference_for(
        &self,
        query: &str,
        sdk: Option<&Path>,
        api: Option<u32>,
    ) -> CoreResult<Option<Vec<ApiEntry>>> {
        let roots = sdk
            .filter(|p| p.is_absolute() && p.is_dir())
            .map(|root| crate::migration::reference_dirs(root, api))
            .unwrap_or_default();
        self.query_reference(query, roots)
    }

    fn query_reference(
        &self,
        query: &str,
        roots: Vec<PathBuf>,
    ) -> CoreResult<Option<Vec<ApiEntry>>> {
        let mut index = self.api_index.lock().unwrap_or_else(|e| e.into_inner());
        if self.api_index_dirty.swap(false, Ordering::AcqRel)
            || index.roots != roots
            || index.revisions != ApiIndex::revisions(&roots)
        {
            // A failed reload must not leave the previous revision reusable.
            *index = ApiIndex::default();
            *index = ApiIndex::build(roots)?;
        }
        if index.modules.is_empty() {
            // The SDK manager can finish installing declarations at the same path.
            *index = ApiIndex::default();
            return Ok(None);
        }
        index.query(query).map(Some)
    }
}
fn render(entry: &ApiEntry, html: bool) -> String {
    let mut details = vec![entry.signature.clone(), entry.summary.clone()];
    for (tag, value) in [
        ("since", &entry.since),
        ("syscap", &entry.syscap),
        ("permission", &entry.permission),
    ] {
        if !value.is_empty() {
            details.push(format!("@{tag} {value}"));
        }
    }
    for (name, value) in &entry.parameters {
        details.push(format!("@param {name} {value}"));
    }
    details.push(entry.example.clone());
    let body = details.join("\n");
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    if html {
        format!(
            "<h2>{}</h2><pre>{}</pre>\n",
            escape(&entry.site.label),
            escape(&body)
        )
    } else {
        format!(
            "## {}\n\n{}\n",
            entry.site.label,
            body.lines()
                .map(|s| format!("    {s}\n"))
                .collect::<String>()
        )
    }
}
pub(crate) fn export(
    req: &DocExport,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    let root = job.root.canonicalize().map_err(invalid)?;
    let input = job.root.join(&req.input).canonicalize().map_err(invalid)?;
    if !input.starts_with(&root) || req.output.as_os_str().is_empty() {
        return Err(invalid("Select a project scope and output directory"));
    }
    let output = job.root.join(&req.output);
    if output
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || output.is_symlink()
    {
        return Err(invalid("Choose a dedicated output directory"));
    }
    fs::create_dir_all(&output).map_err(invalid)?;
    let output = output.canonicalize().map_err(invalid)?;
    if input.starts_with(&output) || output.read_dir().map_err(invalid)?.next().is_some() {
        return Err(invalid(
            "Select an empty output directory outside the source files",
        ));
    }
    let excludes = req
        .excludes
        .iter()
        .map(|s| root.join(s))
        .collect::<Vec<_>>();
    let artifact = if req.format == DocFormat::ArkTsDoc {
        let sdk = job
            .toolchain
            .sdk_path
            .as_deref()
            .ok_or_else(|| invalid("Configure the DevEco SDK"))?;
        let tools = Path::new(sdk)
            .ancestors()
            .map(|p| p.join("tools"))
            .find(|p| p.join("arktsdoc/index.js").is_file())
            .ok_or_else(|| invalid("Cannot find tools/arktsdoc"))?;
        let node = job
            .toolchain
            .node_path
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                tools.join(if cfg!(windows) {
                    "node/node.exe"
                } else {
                    "node/bin/node"
                })
            });
        let mut command = Command::new(node);
        command
            .arg(tools.join("arktsdoc/index.js"))
            .arg("-w")
            .arg(&root)
            .arg("-i")
            .arg(&input)
            .arg("-d")
            .arg(&output);
        if !excludes.is_empty() {
            command.arg("-e").arg(
                excludes
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(";"),
            );
        }
        if !stream(&mut command, job, |_| {})? {
            return Err(CoreError::ProcessFailed("ArkTSDoc failed".into()));
        }
        discover(&output, true, |name| name == "index.html")
            .into_iter()
            .next()
            .unwrap_or(output)
    } else {
        let html = req.format == DocFormat::Html;
        let mut doc = if html {
            "<!doctype html><meta charset=\"utf-8\"><title>ArkTS API</title><h1>ArkTS API</h1>\n"
        } else {
            "# ArkTS API\n\n"
        }
        .to_owned();
        let files = if input.is_file() {
            vec![input]
        } else {
            discover(&input, false, |s| s.ends_with(".ets") || s.ends_with(".ts"))
        };
        let mut count = 0;
        for path in files {
            if job.cancel.load(Ordering::Acquire) {
                return Err(invalid("cancelled"));
            }
            if excludes.iter().any(|dir| path.starts_with(dir)) {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(invalid)?;
            let module = Module {
                name: module_id(&path),
                path,
                search: String::new(),
                declarations: declarations(&text, false),
            };
            for decl in &module.declarations {
                doc.push_str(&render(&module.entry(&text, decl)?, html));
                count += 1;
            }
        }
        if count == 0 {
            return Err(invalid("No API declarations found"));
        }
        let path = output.join(if html { "index.html" } else { "README.md" });
        fs::File::create_new(&path)
            .and_then(|mut f| f.write_all(doc.as_bytes()))
            .map_err(invalid)?;
        path
    };
    Ok(LanguageBuildReport {
        success: true,
        artifacts: vec![artifact],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{LspService, ToolchainSettings};

    fn install_declaration(root: &Path, name: &str) {
        let api = root.join("ets/api");
        fs::create_dir_all(&api).unwrap();
        fs::write(
            api.join(format!("{name}.d.ets")),
            format!("export function {name}(): void;"),
        )
        .unwrap();
    }

    #[test]
    fn reference_follows_the_selected_sdk_and_product_without_reconfiguring_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        install_declaration(&sdk.join("API12"), "twelve");
        install_declaration(&sdk.join("API13/openharmony"), "thirteen");
        install_declaration(&sdk.join("API13/hms"), "extension");
        let bundled = dir.path().join("bundled");
        install_declaration(&bundled.join("default/openharmony"), "bundled");
        let lsp = LspManager::in_process();
        lsp.configure_workspace(
            dir.path(),
            &ToolchainSettings {
                sdk_path: Some(bundled.display().to_string()),
                ..Default::default()
            },
        );
        let names = |api| {
            lsp.api_reference_for("", Some(&sdk), Some(api))
                .unwrap()
                .unwrap()
                .into_iter()
                .map(|item| item.site.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(12), ["twelve"]);
        assert_eq!(names(13), ["thirteen", "extension"]);
        assert_eq!(names(12), ["twelve"]);
        assert_eq!(
            lsp.api_reference_for("", Some(&sdk), Some(14)).unwrap(),
            None
        );
        assert_eq!(lsp.api_reference("").unwrap()[0].site.label, "bundled");
    }

    #[test]
    fn reference_distinguishes_missing_declarations_from_no_matches() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lsp = LspManager::in_process();
        assert!(lsp.api_reference("").is_err());
        assert_eq!(lsp.api_reference_for("", None, None).unwrap(), None);
        fs::create_dir_all(root.join("ets/api")).unwrap();
        fs::write(root.join("ets/api/empty.d.ts"), "// no declarations").unwrap();
        let lookup = |term| lsp.api_reference_for(term, Some(root), None).unwrap();
        assert_eq!(lookup("ring"), None);
        fs::write(root.join("ets/api/ring.d.ets"), [0xff]).unwrap();
        assert!(lsp.api_reference_for("ring", Some(root), None).is_err());
        install_declaration(root, "ring");
        assert_eq!(lookup("unknown"), Some(vec![]));
        assert_eq!(lookup("ring").unwrap()[0].site.label, "ring");
        let direct = root.join("ets");
        assert_eq!(
            lsp.api_reference_for("ring", Some(&direct), None).unwrap(),
            lookup("ring")
        );
    }

    #[test]
    fn reference_checks_bundled_and_direct_ets_versions() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join("default/openharmony");
        let ets = bundled.join("ets");
        install_declaration(&bundled, "ring");
        let lsp = LspManager::in_process();
        let search = |sdk: &Path, api| lsp.api_reference_for("ring", Some(sdk), Some(api)).unwrap();
        assert_eq!(search(dir.path(), 12).unwrap().len(), 1);
        fs::write(ets.join("oh-uni-package.json"), r#"{"apiVersion":20}"#).unwrap();
        for root in [dir.path(), &bundled, &ets] {
            assert_eq!(search(root, 12), None);
            assert_eq!(search(root, 20).unwrap().len(), 1);
        }
    }

    #[test]
    fn reference_refreshes_when_components_change_at_the_same_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let lsp = LspManager::in_process();
        let tools = ToolchainSettings {
            sdk_path: Some(root.display().to_string()),
            ..Default::default()
        };
        lsp.configure_workspace(root, &tools);
        let search = |term| lsp.api_reference_for(term, Some(root), None).unwrap();
        install_declaration(root, "first");
        assert_eq!(search("").unwrap().len(), 1);
        let kits = root.join("ets/kits");
        fs::create_dir(&kits).unwrap();
        let kit = kits.join("@kit.Bell.d.ts");
        fs::write(&kit, "export function ring(): void;").unwrap();
        assert_eq!(search("").unwrap().len(), 2);
        fs::remove_dir_all(root.join("ets/api")).unwrap();
        assert_eq!(search("first"), Some(vec![]));
        // SDK Manager notifies the service even when an upgrade rewrites
        // the same declaration files without changing their parent directory.
        fs::write(&kit, "export function chime(): void;").unwrap();
        lsp.configure_workspace(root, &tools);
        assert_eq!(search("chime").unwrap().len(), 1);
        assert_eq!(search("ring"), Some(vec![]));
        fs::remove_file(&kit).unwrap();
        lsp.configure_workspace(root, &tools);
        assert_eq!(search("chime"), None);
    }

    #[test]
    fn module_export_respects_exclusions_and_existing_outputs() {
        use std::sync::atomic::AtomicBool;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("library")).unwrap();
        fs::write(
            root.join("library/Bell.ets"),
            "/** Sound */\nexport function ring(): string { return 'ok' }",
        )
        .unwrap();
        fs::write(root.join("library/Excluded.ets"), "export class Hidden {}").unwrap();
        let mut job = LanguageBuildRequest {
            root: &root,
            toolchain: &Default::default(),
            cancel: &AtomicBool::new(false),
            output: &mut |_| {},
        };
        for (format, folder) in [(DocFormat::Html, "html"), (DocFormat::Markdown, "md")] {
            let req = DocExport {
                input: "library".into(),
                output: folder.into(),
                format,
                excludes: vec!["library/Excluded.ets".into()],
            };
            let report = export(&req, &mut job).unwrap();
            let result = fs::read_to_string(&report.artifacts[0]).unwrap();
            assert!(result.contains("ring(): string") && result.contains("Sound"));
            assert!(!result.contains("Hidden") && !result.contains("return"));
            assert!(export(&req, &mut job).is_err());
        }
    }
    #[test]
    fn kit_api_search_includes_metadata_and_escapes_html() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("kits")).unwrap();
        fs::create_dir(root.join("api")).unwrap();
        fs::write(
            root.join("kits/@kit.Bell.d.ts"),
            "/** Bell Kit */\nimport {ring} from '@ohos.ring';\nexport { ring };",
        )
        .unwrap();
        fs::write(root.join("api/@ohos.ring.d.ets"),"/** Ring <bell>\n * @since 11\n * @syscap SystemCapability.Test\n * @permission ohos.TEST\n * @param {string} name - Label\n * @example ring('Hi')\n */\nexport function ring(name: string): void;").unwrap();
        let index = ApiIndex::build(vec![root.into()]).unwrap();
        let entries = index.query("").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].site.label, "ring");
        let item = index.query("@KIT.bell").unwrap().remove(0);
        assert_eq!(item.site.label, "ring");
        assert_eq!(item.since, "11");
        assert_eq!(item.parameters, [("name".into(), "Label".into())]);
        assert_eq!(item.syscap, "SystemCapability.Test");
        assert_eq!(item.permission, "ohos.TEST");
        assert_eq!(item.example.trim(), "ring('Hi')");
        assert!(render(&item, true).contains("Ring &lt;bell&gt;"));
    }
}
