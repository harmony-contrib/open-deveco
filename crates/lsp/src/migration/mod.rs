//! SDK-aware, local compatibility diagnostics and upgrade reports.
mod arkts;
pub(crate) mod catalog;
mod environment;
pub(crate) use environment::{reference_dirs, versions};
mod native;

use crate::{LspManager, json5_validator::locate};
use catalog::{Api, Catalog};
use environment::Environment;
use open_deveco_core::{
    ApiMigrationReport, ApiMigrationRequest, CodeAction, CoreError, CoreResult, Diagnostic,
    DiagnosticSeverity, FileEdit, LanguageId, SysCapDiagnostic, TextEdit, TextRange, WorkspaceEdit,
};
use std::{
    ops::Range,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

struct Call<'a> {
    symbol: &'a str,
    span: Range<usize>,
    statement: Option<Range<usize>>,
    safe: bool,
    api: Api,
    old: Option<Api>,
}

struct Check<'a> {
    catalog: &'a Catalog,
    env: &'a Environment,
    module: &'a str,
    file: &'a Path,
    source: &'a str,
    findings: Vec<SysCapDiagnostic>,
    actions: Vec<CodeAction>,
    selection: Option<TextRange>,
}
impl<'a> Check<'a> {
    fn run(
        catalog: &'a Catalog,
        env: &'a Environment,
        module: &'a str,
        file: &'a Path,
        source: &'a str,
        selection: Option<TextRange>,
    ) -> Self {
        let mut this = Self {
            catalog,
            env,
            module,
            file,
            source,
            findings: vec![],
            actions: vec![],
            selection,
        };
        if LanguageId::builtin(file) == Some(LanguageId::Cpp) {
            native::inspect(&mut this)
        } else {
            arkts::inspect(&mut this)
        }
        this
    }
    fn push(&mut self, symbol: &str, span: Range<usize>, code: &str, message: String) {
        let range = locate::range_of(self.source, &span);
        self.findings.push(SysCapDiagnostic {
            symbol: symbol.into(),
            module: self.module.into(),
            diagnostic: Diagnostic {
                file: self.file.into(),
                line: range.start.line + 1,
                column: range.start.column + 1,
                code: Some(code.into()),
                message,
                severity: DiagnosticSeverity::Warning,
                range: Some(range),
            },
        })
    }
    fn action(&mut self, span: Range<usize>, title: String, kind: &str, new_text: String) {
        let range = locate::range_of(self.source, &span);
        self.actions.push(CodeAction {
            title,
            kind: Some(kind.into()),
            is_preferred: true,
            edit: Some(WorkspaceEdit {
                snapshot: None,
                file_edits: vec![FileEdit {
                    file: self.file.into(),
                    edits: vec![TextEdit { range, new_text }],
                }],
            }),
        });
    }
    fn missing(&mut self, symbol: &str, span: Range<usize>) {
        self.push(symbol,span,"ohos-api-removed",format!("{symbol} is declared in API {} but missing from the installed API {} declarations.",self.env.from,self.env.to));
    }
    fn call(&mut self, c: Call<'_>) {
        let Call {
            symbol,
            span,
            statement,
            safe,
            api,
            old,
        } = c;
        let selected = self.selection.is_some_and(|r| {
            let line = locate::position_at(self.source, span.start).line;
            (r.start.line..=r.end.line).contains(&line)
        });
        let env = self.env;
        let too_new = api.since > env.min && api.since <= env.to;
        let unavailable = api.since > env.to;
        if unavailable || (!safe && too_new) {
            let version = if unavailable { env.to } else { env.min };
            self.push(
                symbol,
                span.clone(),
                "ohos-api-since",
                format!(
                    "{symbol} requires API {}. The project targets API {version}.",
                    api.since
                ),
            );
        }
        if let Some(cap) = api.cap.as_deref()
            && !safe
        {
            let missing = env.missing(cap);
            if !missing.is_empty() {
                self.push(
                    symbol,
                    span.clone(),
                    "ohos-api-syscap",
                    format!(
                        "{symbol} requires {cap}, unavailable on {}.",
                        missing.join(", ")
                    ),
                );
            }
            if selected
                && !unavailable
                && (too_new || !missing.is_empty())
                && let Some(stmt) = statement
            {
                let indent = self.source[..stmt.start]
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .collect::<String>();
                let eol = if self.source.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                let unit = if indent.contains('\t') { "\t" } else { "  " };
                let inner = self.source[stmt.clone()].replace(eol, &format!("{eol}{unit}"));
                let test = format!("canIUse('{cap}')");
                self.action(
                    stmt,
                    format!("Wrap with {test}"),
                    "quickfix.ohos.canIUse",
                    format!("if ({test}) {{{eol}{indent}{unit}{inner}{eol}{indent}}}"),
                );
            }
        }
        if let Some(since) = api.deprecated
            && since <= env.to
            && (env.from == 0 || since == 0 || since > env.from)
        {
            let suggestion = api
                .replace
                .as_ref()
                .map_or(String::new(), |r| format!(" Use {r} instead."));
            self.push(
                symbol,
                span.clone(),
                "ohos-api-deprecated",
                format!(
                    "{symbol} is deprecated{}.{suggestion}",
                    if since == 0 {
                        String::new()
                    } else {
                        format!(" since API {since}")
                    }
                ),
            );
            if selected && let Some(replacement) = api.replace {
                let local = replacement.rsplit_once('.').map_or(
                    Some(replacement.as_str()),
                    |(owner, item)| {
                        symbol
                            .rsplit_once('.')
                            .filter(|(prefix, _)| owner == *prefix)
                            .map(|_| item)
                    },
                );
                if let Some(name) = local
                    && name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    && name != &self.source[span.clone()]
                    && !symbol.contains("?.")
                {
                    self.action(
                        span.clone(),
                        format!("Replace {symbol} with {name}"),
                        "quickfix.ohos.replace",
                        name.to_string(),
                    );
                }
            }
        }
        if env.from > 0 {
            for permission in api.permissions {
                if !env.permissions.contains(&permission)
                    && !old
                        .as_ref()
                        .is_some_and(|a| a.permissions.contains(&permission))
                {
                    self.push(
                        symbol,
                        span.clone(),
                        "ohos-api-permission",
                        format!("Review permission {permission} required by {symbol}."),
                    );
                }
            }
        }
        if env.atomic && !api.atomic {
            self.push(
                symbol,
                span.clone(),
                "ohos-api-atomic",
                format!("{symbol} is not marked for atomic services."),
            );
        }
        if env.cross && !api.cross {
            self.push(
                symbol,
                span,
                "ohos-api-cross-platform",
                format!("{symbol} is not marked for cross-platform use."),
            );
        }
    }
}

impl LspManager {
    pub(super) fn compatibility(
        &self,
        file: &Path,
        source: &str,
        selection: Option<TextRange>,
    ) -> (Vec<Diagnostic>, Vec<CodeAction>) {
        if !matches!(
            LanguageId::builtin(file),
            Some(LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Cpp)
        ) {
            return Default::default();
        }
        let Some((root, product, sdk)) = self.compatibility_context() else {
            return Default::default();
        };
        if !file.starts_with(&root) {
            return Default::default();
        }
        let module = file
            .ancestors()
            .find(|d| d.join("src/main/module.json5").is_file())
            .unwrap_or(&root);
        let env = Environment::load(&sdk, &root, module, &product, None);
        let check = Check::run(&self.api_catalog, &env, "", file, source, selection);
        (
            check.findings.into_iter().map(|f| f.diagnostic).collect(),
            check.actions,
        )
    }

    pub(super) fn scan_apis(
        &self,
        req: &ApiMigrationRequest,
        cancel: &AtomicBool,
    ) -> CoreResult<ApiMigrationReport> {
        let sdk = self
            .sdk_root_snapshot()
            .ok_or_else(|| CoreError::InvalidInput("Configure the SDK first".into()))?;
        if req.from_api == 0
            || req.from_api >= req.to_api
            || req.modules.is_empty()
            || req.memory_mb == 0
        {
            return Err(CoreError::InvalidInput(
                "Choose modules, a valid API range and a positive memory limit".into(),
            ));
        }
        let budget = (req.memory_mb as usize).saturating_mul(1024 * 1024);
        let mut report = ApiMigrationReport::default();
        let mut retained = 0;
        for module in &req.modules {
            let src = module.root.join("src");
            if !src.is_dir() {
                continue;
            }
            let env = Environment::load(
                &sdk,
                &req.root,
                &module.root,
                &req.product_name,
                Some((req.from_api, req.to_api)),
            );
            if env.dirs.is_empty() {
                return Err(CoreError::InvalidInput(
                    "No installed SDK declarations for API scan".into(),
                ));
            }
            let walker = walkdir::WalkDir::new(&src)
                .sort_by_file_name()
                .into_iter()
                .filter_entry(|e| {
                    !matches!(
                        e.file_name().to_str(),
                        Some(
                            "build" | "target" | "node_modules" | "oh_modules" | ".cxx" | ".hvigor"
                        )
                    )
                });
            for entry in walker {
                if cancel.load(Ordering::Acquire) {
                    return Err(CoreError::ProcessFailed("Scan cancelled".into()));
                }
                let entry = entry.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
                let file = entry.path();
                if !entry.file_type().is_file()
                    || !matches!(
                        LanguageId::builtin(file),
                        Some(LanguageId::ArkTs | LanguageId::TypeScript | LanguageId::Cpp)
                    )
                {
                    continue;
                }
                let size = entry
                    .metadata()
                    .map_err(|e| CoreError::ProcessFailed(e.to_string()))?
                    .len();
                if size > budget.saturating_sub(retained) as u64 {
                    return Err(CoreError::InvalidInput(
                        "API scan memory limit exceeded".into(),
                    ));
                }
                let source = self
                    .docs
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(file)
                    .map(|d| d.content.clone());
                let source = match source {
                    Some(s) => s,
                    None => std::fs::read_to_string(file).map_err(|e| {
                        CoreError::ProcessFailed(format!("{}: {e}", file.display()))
                    })?,
                };
                if source.len() > budget.saturating_sub(retained) {
                    return Err(CoreError::InvalidInput(
                        "API scan memory limit exceeded".into(),
                    ));
                }
                let check = Check::run(&self.api_catalog, &env, &module.name, file, &source, None);
                report.files += 1;
                for f in check.findings {
                    retained += std::mem::size_of::<SysCapDiagnostic>()
                        + f.symbol.len()
                        + f.module.len()
                        + f.diagnostic.message.len()
                        + file.as_os_str().len();
                    if retained.saturating_add(source.len()) > budget {
                        return Err(CoreError::InvalidInput(
                            "API scan memory limit exceeded".into(),
                        ));
                    }
                    report.findings.push(f);
                }
            }
        }
        report.findings.sort_by(|a, b| {
            (
                &a.module,
                &a.diagnostic.file,
                a.diagnostic.line,
                a.diagnostic.column,
                &a.diagnostic.code,
            )
                .cmp(&(
                    &b.module,
                    &b.diagnostic.file,
                    b.diagnostic.line,
                    b.diagnostic.column,
                    &b.diagnostic.code,
                ))
        });
        report.findings.dedup();
        Ok(report)
    }
}
