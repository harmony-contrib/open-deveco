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
};

#[derive(Default)]
pub(crate) struct ApiIndex {
    roots: Vec<PathBuf>,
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
    fn build(roots: Vec<PathBuf>) -> CoreResult<Self> {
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
                    let id = module_id(&path);
                    let name = kits
                        .get(&id)
                        .map_or_else(|| id.clone(), |kit| format!("{kit} / {id}"));
                    modules.push(Module {
                        path,
                        search: name.to_lowercase(),
                        name,
                        declarations: declarations(&text, true),
                    });
                }
            }
        }
        Ok(Self { roots, modules })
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
        let mut index = self.api_index.lock().unwrap_or_else(|e| e.into_inner());
        if index.roots != roots {
            *index = ApiIndex::build(roots)?;
        }
        index.query(query)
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
            "import {ring} from '@ohos.ring';",
        )
        .unwrap();
        fs::write(root.join("api/@ohos.ring.d.ets"),"/** Ring <bell>\n * @since 11\n * @syscap SystemCapability.Test\n * @permission ohos.TEST\n * @param {string} name - Label\n * @example ring('Hi')\n */\nexport function ring(name: string): void;").unwrap();
        let index = ApiIndex::build(vec![root.into()]).unwrap();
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
