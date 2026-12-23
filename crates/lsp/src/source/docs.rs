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

/// Parsed ArkTSDoc comment shared by SDK API reference, hover and Quick Documentation.
#[derive(Debug, Clone, Default)]
pub(crate) struct DocComment {
    pub summary: String,
    pub metadata: open_deveco_core::DocMetadata,
    pub parameters: Vec<(String, String)>,
    pub example: String,
}

impl DocComment {
    pub(crate) fn links(&self, own_name: &str) -> Vec<open_deveco_core::DocLink> {
        let mut texts = vec![self.summary.as_str(), self.example.as_str()];
        texts.extend(self.parameters.iter().map(|(_, doc)| doc.as_str()));
        doc_links(&texts, own_name)
    }

    pub(crate) fn summary_markdown(&self) -> String {
        link_markdown(&self.summary)
    }

    pub(crate) fn parameter_markdown(&self, value: &str) -> String {
        link_markdown(value)
    }
}

static DOC_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\s)(@(?:since|syscap|permission|atomicservice|form|crossplatform|deprecated|param|example|description|returns)\b)",
    )
    .unwrap()
});

/// Parse `/** ... */` ArkTSDoc lines. Tags may share a line (`/** @since 9 @deprecated ... */`).
pub(crate) fn parse_doc_comment(raw: &str) -> DocComment {
    let mut output = DocComment::default();
    let mut section = String::new();
    let push_summary = |output: &mut DocComment, line: &str| {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        if !output.summary.is_empty() {
            output.summary.push(' ');
        }
        output.summary.push_str(line);
    };
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line == "/**" || line == "*/" {
            continue;
        }
        let line = line.strip_prefix('*').unwrap_or(line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut body = line;
        // Strip the surrounding comment markers when tags are on the same line.
        if body.starts_with("/**") {
            body = body.trim_start_matches("/**").trim_start();
        }
        if let Some(stripped) = body.strip_suffix("*/") {
            body = stripped.trim_end();
        }
        if body.is_empty() {
            continue;
        }
        let matches: Vec<(usize, usize, &str)> = DOC_TAG
            .captures_iter(body)
            .filter_map(|c| {
                let m = c.get(1)?;
                Some((m.start(), m.end(), m.as_str()))
            })
            .collect();
        if matches.is_empty() {
            match section.as_str() {
                "@param" => {
                    if let Some(last) = output.parameters.last_mut() {
                        if !last.1.is_empty() {
                            last.1.push(' ');
                        }
                        last.1.push_str(body);
                    } else {
                        push_summary(&mut output, body);
                    }
                }
                "@example" => {
                    output.example.push_str(body);
                    output.example.push('\n');
                }
                _ => push_summary(&mut output, body),
            }
            continue;
        }
        let before = body[..matches[0].0].trim();
        if !before.is_empty() {
            match section.as_str() {
                "@param" => {
                    if let Some(last) = output.parameters.last_mut() {
                        if !last.1.is_empty() {
                            last.1.push(' ');
                        }
                        last.1.push_str(before);
                    } else {
                        push_summary(&mut output, before);
                    }
                }
                "@example" => {
                    output.example.push_str(before);
                    output.example.push('\n');
                }
                _ => push_summary(&mut output, before),
            }
        }
        for (index, (_, tag_end, tag)) in matches.iter().enumerate() {
            let value_end = matches
                .get(index + 1)
                .map_or(body.len(), |(start, _, _)| *start);
            let value = body[*tag_end..value_end].trim();
            section = (*tag).to_owned();
            match *tag {
                "@description" => push_summary(&mut output, value),
                "@since" if output.metadata.since.is_empty() && !value.is_empty() => {
                    output.metadata.since = value.to_owned();
                }
                "@syscap" if !value.is_empty() => {
                    if !output.metadata.syscap.is_empty() {
                        output.metadata.syscap.push_str(", ");
                    }
                    output.metadata.syscap.push_str(value);
                }
                "@permission" if !value.is_empty() => {
                    if !output.metadata.permission.is_empty() {
                        output.metadata.permission.push_str(", ");
                    }
                    output.metadata.permission.push_str(value);
                }
                "@atomicservice" => output.metadata.atomicservice = true,
                "@form" => output.metadata.form = true,
                "@crossplatform" => output.metadata.crossplatform = true,
                "@deprecated" => {
                    output.metadata.deprecated = if value.is_empty() {
                        "deprecated".into()
                    } else {
                        value.to_owned()
                    };
                }
                "@param" if !value.is_empty() => {
                    let line = value
                        .strip_prefix('{')
                        .and_then(|s| s.split_once('}'))
                        .map_or(value, |(_, s)| s.trim_start());
                    let (param, desc) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                    output.parameters.push((
                        param.trim().into(),
                        desc.trim().trim_start_matches(['-', ' ']).into(),
                    ));
                }
                "@example" if !value.is_empty() => {
                    output.example.push_str(value);
                    output.example.push('\n');
                }
                _ => {}
            }
        }
    }
    output
}

/// Find the `/** ... */` comment immediately preceding a declaration or its decorators.
pub(crate) fn doc_comment_before(text: &str, declaration_start: usize) -> Option<&str> {
    let declaration_start = declaration_start.min(text.len());
    let mut search_end = declaration_start;
    loop {
        let before = text[..search_end].trim_end();
        if !before.ends_with("*/") {
            return None;
        }
        let close = before.len();
        let open = before[..close - 2].rfind("/**")?;
        let gap = &text[close..declaration_start];
        if gap.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with('@') || line.starts_with("//")
        }) {
            return Some(&text[open..close]);
        }
        if open == 0 {
            return None;
        }
        search_end = open;
    }
}

static DOC_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{@link\s+([^}\s]+)(?:\s+([^}]+))?\}").unwrap());
static DOC_LINK_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\{@link\s+([^}\s]+)(?:\s+[^}]+)?\}").unwrap());
static BACKTICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
static CAPITALIZED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z][A-Za-z0-9_]{2,})\b").unwrap());
static IDENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*$").unwrap());

fn skip_link(name: &str, own_name: &str) -> bool {
    name.eq_ignore_ascii_case(own_name)
        || matches!(
            name,
            "API"
                | "ArkTS"
                | "SDK"
                | "JSON"
                | "HTTP"
                | "HTTPS"
                | "URL"
                | "URI"
                | "README"
                | "Markdown"
                | "HTML"
                | "Promise"
                | "Array"
                | "Record"
                | "Map"
                | "Set"
                | "String"
                | "Number"
                | "Boolean"
                | "Object"
                | "Void"
                | "Any"
                | "Unknown"
                | "Never"
        )
}

/// Collect clickable symbol references from documentation text.
pub(crate) fn doc_links(texts: &[&str], own_name: &str) -> Vec<open_deveco_core::DocLink> {
    let mut out: Vec<open_deveco_core::DocLink> = Vec::new();
    let mut push = |label: &str, target: &str| {
        let target = target.trim().trim_matches(['\'', '"', ',', ';']);
        if target.is_empty() || skip_link(target, own_name) {
            return;
        }
        if out.iter().any(|existing| existing.target == target) || out.len() >= 16 {
            return;
        }
        let label = if label.trim().is_empty() {
            target
        } else {
            label.trim()
        };
        out.push(open_deveco_core::DocLink {
            label: label.into(),
            target: target.into(),
        });
    };
    for text in texts {
        for caps in DOC_LINK_LABEL.captures_iter(text) {
            push(&caps[1], &caps[2]);
        }
        for caps in DOC_LINK.captures_iter(text) {
            let target = &caps[1];
            let label = caps.get(2).map_or(target, |m| m.as_str());
            push(label, target);
        }
        for caps in BACKTICK.captures_iter(text) {
            let raw = caps[1].trim();
            let raw = raw
                .split(['<', '(', '[', ' ', ','])
                .next()
                .unwrap_or(raw)
                .trim_start_matches("this.");
            if IDENT.is_match(raw) {
                push(raw, raw);
            }
        }
        for caps in CAPITALIZED.captures_iter(text) {
            let name = &caps[1];
            // Avoid sentence-initial prose words; real type names are CamelCase
            // (or come from explicit {@link}/backtick references above).
            if IDENT.is_match(name) && name.chars().skip(1).any(char::is_uppercase) {
                push(name, name);
            }
        }
    }
    out
}

/// Convert ArkTSDoc `{@link ...}` references to internal Markdown symbol links.
pub(crate) fn link_markdown(text: &str) -> String {
    let labelled = DOC_LINK_LABEL
        .replace_all(text, "[$1](symbol:$2)")
        .into_owned();
    DOC_LINK
        .replace_all(&labelled, |caps: &regex::Captures<'_>| {
            let target = &caps[1];
            let label = caps.get(2).map_or(target, |m| m.as_str().trim());
            format!("[{label}](symbol:{target})")
        })
        .into_owned()
}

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
        let raw_docs = text
            .get(decl.docs.clone())
            .ok_or_else(|| invalid("SDK documentation changed"))?;
        let docs = parse_doc_comment(raw_docs);
        Ok(ApiEntry {
            site: SymbolSite {
                label: name.into(),
                location: LocationLink {
                    file: self.path.clone(),
                    range,
                },
            },
            module: self.name.clone(),
            signature: signature.into(),
            summary: docs.summary,
            since: docs.metadata.since,
            permission: docs.metadata.permission,
            syscap: docs.metadata.syscap,
            atomicservice: docs.metadata.atomicservice,
            form: docs.metadata.form,
            crossplatform: docs.metadata.crossplatform,
            deprecated: docs.metadata.deprecated,
            parameters: docs.parameters,
            example: docs.example,
        })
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
        ("deprecated", &entry.deprecated),
    ] {
        if !value.is_empty() {
            details.push(format!("@{tag} {value}"));
        }
    }
    for (tag, enabled) in [
        ("atomicservice", entry.atomicservice),
        ("form", entry.form),
        ("crossplatform", entry.crossplatform),
    ] {
        if enabled {
            details.push(format!("@{tag}"));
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

    #[test]
    fn parser_structures_metadata_multi_tags_and_markdown_links() {
        let doc = parse_doc_comment(
            "/** Ring <bell>\n * @since 11\n * @syscap SystemCapability.Test\n * @permission ohos.A\n * @permission ohos.B\n * @atomicservice\n * @form\n * @crossplatform\n * @deprecated since 17 use {@link ring.RingOptions}\n * @param {string} name - Label\n */",
        );
        assert_eq!(doc.summary, "Ring <bell>");
        assert_eq!(doc.metadata.since, "11");
        assert_eq!(doc.metadata.syscap, "SystemCapability.Test");
        assert_eq!(doc.metadata.permission, "ohos.A, ohos.B");
        assert!(doc.metadata.atomicservice && doc.metadata.form && doc.metadata.crossplatform);
        assert!(doc.metadata.deprecated.contains("since 17"));
        assert_eq!(doc.parameters, [("name".into(), "Label".into())]);
        let compact = parse_doc_comment("/** @since 9 @deprecated since 17 use capture instead */");
        assert_eq!(compact.metadata.since, "9");
        assert_eq!(compact.metadata.deprecated, "since 17 use capture instead");
        let linked =
            parse_doc_comment("/** Returns {@link ring.RingOptions} and {@link RingOptions}. */");
        assert_eq!(
            linked.summary_markdown(),
            "Returns [ring.RingOptions](symbol:ring.RingOptions) and [RingOptions](symbol:RingOptions)."
        );
        let links = linked.links("ring");
        assert!(links.iter().any(|link| link.target == "ring.RingOptions"));
        assert!(links.iter().any(|link| link.target == "RingOptions"));
    }
}
