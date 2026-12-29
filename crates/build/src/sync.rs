//! Structured Build Sync phases, failure explanations and one-click repairs.
//!
//! Hvigor / ohpm-core only stream text and diagnostics. This module turns that
//! evidence into a phase tree whose statuses reflect what actually happened,
//! attaches the file and line to open, and proposes concrete repair actions.
use open_deveco_core::{
    BuildReport, BuildSyncAction, BuildSyncFailure, BuildSyncLocation, BuildSyncPhase,
    BuildSyncPhaseKind, BuildSyncRepair, BuildSyncReport, BuildSyncStatus, BuildTaskStatus,
    Diagnostic, DiagnosticSeverity,
};
use regex::Regex;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn report(
    root: &Path,
    module: &str,
    ohpm_report: Option<&BuildReport>,
    ohpm_error: Option<&str>,
    check_report: Option<&BuildReport>,
    check_error: Option<&str>,
    check_ran: bool,
    cancelled: bool,
) -> BuildSyncReport {
    let mut phases = Vec::new();
    let mut all_text = String::new();
    let mut all_diagnostics: Vec<Diagnostic> = Vec::new();
    if let Some(report) = ohpm_report {
        all_text.push_str(&report.logs.join("\n"));
        all_text.push('\n');
        all_diagnostics.extend(report.diagnostics.iter().cloned());
    }
    if let Some(report) = check_report {
        all_text.push_str(&report.logs.join("\n"));
        all_text.push('\n');
        all_diagnostics.extend(report.diagnostics.iter().cloned());
    }
    if let Some(error) = ohpm_error {
        all_text.push_str(error);
        all_text.push('\n');
    }
    if let Some(error) = check_error {
        all_text.push_str(error);
        all_text.push('\n');
    }

    if ohpm_report.is_some() || ohpm_error.is_some() {
        let error = match (ohpm_error, ohpm_report) {
            (Some(error), _) => Some(error.to_owned()),
            (None, Some(report)) if !report.success => Some(first_error(
                &report.logs,
                &report.diagnostics,
                "OHPM dependency installation failed",
            )),
            _ => None,
        };
        let diagnostics = ohpm_report
            .map(|report| report.diagnostics.as_slice())
            .unwrap_or_default();
        let logs = ohpm_report
            .map(|report| report.logs.as_slice())
            .unwrap_or_default();
        let warning = first_warning(logs, diagnostics);
        let status = phase_status(
            error.is_some(),
            warning.is_some(),
            cancelled,
            ohpm_report.is_some_and(|report| report.success),
        );
        let detail = error
            .clone()
            .or_else(|| warning.clone())
            .unwrap_or_default();
        let text = detail.clone();
        let failure = if status.is_issue() {
            classify(&text).or(Some(BuildSyncFailure::DependenciesMissing))
        } else {
            None
        };
        let mut repairs = Vec::new();
        if status.is_issue() {
            repairs.push(action_registry(
                BuildSyncRepair::InstallDependencies,
                "",
                None,
            ));
            if let Some(location) = locate(root, "oh-package.json5", &text, diagnostics) {
                repairs.push(action_registry(
                    BuildSyncRepair::OpenOhPackage,
                    "",
                    Some(location),
                ));
            }
        }
        phases.push(BuildSyncPhase {
            id: "ohpm-install".into(),
            kind: BuildSyncPhaseKind::OhpmInstall,
            module: String::new(),
            status,
            elapsed_ms: ohpm_report.map_or(0, |report| report.elapsed_ms),
            detail: detail.clone(),
            failure,
            location: locate(root, "oh-package.json5", &text, diagnostics),
            repairs,
            children: Vec::new(),
        });
    }

    if check_ran || check_report.is_some() || check_error.is_some() {
        let error = match (check_error, check_report) {
            (Some(error), _) => Some(error.to_owned()),
            (None, Some(report)) if !report.success => Some(first_error(
                &report.logs,
                &report.diagnostics,
                "Hvigor project init failed",
            )),
            _ => None,
        };
        let logs = check_report
            .map(|report| report.logs.as_slice())
            .unwrap_or_default();
        let diagnostics = check_report
            .map(|report| report.diagnostics.as_slice())
            .unwrap_or_default();
        let warning = first_warning(logs, diagnostics);
        let status = phase_status(
            error.is_some(),
            warning.is_some(),
            cancelled,
            check_report.is_some_and(|report| report.success),
        );
        let detail = error
            .clone()
            .or_else(|| warning.clone())
            .unwrap_or_default();
        let failure = if status.is_issue() {
            classify(&detail)
        } else {
            None
        };
        let root_text = format!("{}\n{}", all_text, detail);
        let location = config_location(root, "hvigorfile.ts", &root_text, diagnostics)
            .or_else(|| config_location(root, "build-profile.json5", &root_text, diagnostics));
        let mut repairs = Vec::new();
        if status.is_issue() {
            push_repair(
                &mut repairs,
                BuildSyncRepair::InstallArkdown,
                "",
                None,
                failure == Some(BuildSyncFailure::ArkdownMissing),
            );
            push_repair(
                &mut repairs,
                BuildSyncRepair::InstallOhpmRs,
                "",
                None,
                failure == Some(BuildSyncFailure::OhpmRsMissing),
            );
            push_repair(
                &mut repairs,
                BuildSyncRepair::InstallSdk,
                "",
                None,
                failure == Some(BuildSyncFailure::SdkMissing),
            );
            push_repair(
                &mut repairs,
                BuildSyncRepair::ConfigureSigning,
                "",
                None,
                failure == Some(BuildSyncFailure::SigningMissing),
            );
            push_repair(
                &mut repairs,
                BuildSyncRepair::InstallDependencies,
                "",
                None,
                failure == Some(BuildSyncFailure::DependenciesMissing),
            );
            push_repair(
                &mut repairs,
                BuildSyncRepair::ConfigureCmake,
                "",
                cmake_location(root, "", &root_text, diagnostics),
                failure == Some(BuildSyncFailure::CmakeConfig),
            );
            if let Some(location) = config_location(root, "hvigorfile.ts", &root_text, diagnostics)
            {
                push_action(
                    &mut repairs,
                    action_registry(BuildSyncRepair::OpenHvigorfile, "", Some(location)),
                );
            }
            if let Some(location) =
                config_location(root, "build-profile.json5", &root_text, diagnostics)
            {
                push_action(
                    &mut repairs,
                    action_registry(BuildSyncRepair::OpenBuildProfile, "", Some(location)),
                );
            }
            if let Some(location) =
                config_location(root, "oh-package.json5", &root_text, diagnostics)
            {
                push_action(
                    &mut repairs,
                    action_registry(BuildSyncRepair::OpenOhPackage, "", Some(location)),
                );
            }
            if repairs.is_empty() {
                push_action(
                    &mut repairs,
                    action_registry(BuildSyncRepair::OpenHvigorfile, "", location.clone()),
                );
            }
        }
        let modules = discover_modules(root, module, logs, check_report, diagnostics);
        let children = module_phases(
            root,
            &modules,
            check_report,
            logs,
            diagnostics,
            status,
            cancelled,
            &root_text,
        );
        phases.push(BuildSyncPhase {
            id: "hvigor-init".into(),
            kind: if check_report.is_some_and(|report| !report.task_timings.is_empty()) {
                BuildSyncPhaseKind::HvigorCheck
            } else {
                BuildSyncPhaseKind::HvigorInit
            },
            module: String::new(),
            status,
            elapsed_ms: check_report.map_or(0, |report| report.elapsed_ms),
            detail: detail.clone(),
            failure,
            location,
            repairs,
            children,
        });
        if let Some(location) = cmake_location(root, module, &root_text, diagnostics) {
            let cmake_error =
                status == BuildSyncStatus::Failed && failure == Some(BuildSyncFailure::CmakeConfig);
            let cmake_warning = status.is_issue() && detail.to_ascii_lowercase().contains("cmake");
            let cmake_status = if cmake_error {
                BuildSyncStatus::Failed
            } else if cmake_warning {
                BuildSyncStatus::Warning
            } else {
                BuildSyncStatus::Success
            };
            let mut repairs = Vec::new();
            if cmake_status.is_issue() {
                push_action(
                    &mut repairs,
                    action_registry(
                        BuildSyncRepair::ConfigureCmake,
                        module,
                        Some(location.clone()),
                    ),
                );
                if let Some(profile) =
                    module_profile_location(root, module, &root_text, diagnostics)
                {
                    push_action(
                        &mut repairs,
                        action_registry(
                            BuildSyncRepair::OpenModuleBuildProfile,
                            module,
                            Some(profile),
                        ),
                    );
                }
            }
            phases.push(BuildSyncPhase {
                id: "cmake-configure".into(),
                kind: BuildSyncPhaseKind::CmakeConfigure,
                module: module.to_owned(),
                status: cmake_status,
                elapsed_ms: 0,
                detail: if cmake_status.is_issue() {
                    detail.clone()
                } else {
                    String::new()
                },
                failure: cmake_status
                    .is_issue()
                    .then_some(BuildSyncFailure::CmakeConfig),
                location: Some(location),
                repairs,
                children: Vec::new(),
            });
        }
    }

    let message = phases
        .iter()
        .find(|phase| phase.status == BuildSyncStatus::Failed)
        .map(|phase| phase.detail.clone())
        .unwrap_or_default();
    BuildSyncReport { phases, message }
}

fn phase_status(
    has_error: bool,
    has_warning: bool,
    cancelled: bool,
    success: bool,
) -> BuildSyncStatus {
    if cancelled {
        BuildSyncStatus::Cancelled
    } else if has_error || !success {
        BuildSyncStatus::Failed
    } else if has_warning {
        BuildSyncStatus::Warning
    } else {
        BuildSyncStatus::Success
    }
}

fn action_registry(
    kind: BuildSyncRepair,
    module: &str,
    location: Option<BuildSyncLocation>,
) -> BuildSyncAction {
    BuildSyncAction {
        kind,
        module: module.to_owned(),
        location,
    }
}

fn push_action(repairs: &mut Vec<BuildSyncAction>, action: BuildSyncAction) {
    if !repairs.iter().any(|existing| {
        existing.kind == action.kind
            && existing.module == action.module
            && existing.location == action.location
    }) {
        repairs.push(action);
    }
}

fn push_repair(
    repairs: &mut Vec<BuildSyncAction>,
    kind: BuildSyncRepair,
    module: &str,
    location: Option<BuildSyncLocation>,
    active: bool,
) {
    if active {
        push_action(repairs, action_registry(kind, module, location));
    }
}

fn first_error(logs: &[String], diagnostics: &[Diagnostic], fallback: &str) -> String {
    diagnostics
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message.clone())
        .or_else(|| {
            logs.iter().find_map(|line| {
                let trimmed = line.trim();
                let lower = trimmed.to_ascii_lowercase();
                if lower.contains("error") || lower.contains("failed") || lower.contains("failed.")
                {
                    Some(trimmed.chars().take(400).collect())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| fallback.to_owned())
}

fn first_warning(logs: &[String], diagnostics: &[Diagnostic]) -> Option<String> {
    diagnostics
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Warning)
        .map(|d| d.message.clone())
        .or_else(|| {
            logs.iter().find_map(|line| {
                let trimmed = line.trim();
                let lower = trimmed.to_ascii_lowercase();
                (lower.contains("warn")).then(|| trimmed.chars().take(400).collect())
            })
        })
}

fn classify(text: &str) -> Option<BuildSyncFailure> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("signing")
        || lower.contains("signap")
        || lower.contains("certificate")
        || lower.contains("keystore")
        || lower.contains("certpath")
        || lower.contains("storepassword")
        || lower.contains("profile is missing")
        || lower.contains("sign failed")
    {
        Some(BuildSyncFailure::SigningMissing)
    } else if lower.contains("cmake") || lower.contains("cmakelists") {
        Some(BuildSyncFailure::CmakeConfig)
    } else if lower.contains("arkdown")
        && (lower.contains("not found")
            || lower.contains("missing")
            || lower.contains("install arkdown"))
    {
        Some(BuildSyncFailure::ArkdownMissing)
    } else if (lower.contains("ohpm-rs") || lower.contains("ohpmrs"))
        && (lower.contains("not found")
            || lower.contains("missing")
            || lower.contains("required")
            || lower.contains("invalid ohpm-rs path"))
    {
        Some(BuildSyncFailure::OhpmRsMissing)
    } else if lower.contains("sdk")
        || lower.contains("api version")
        || lower.contains("toolchain")
        || lower.contains("command not found")
    {
        Some(BuildSyncFailure::SdkMissing)
    } else if lower.contains("ohpm")
        || lower.contains("oh-package")
        || lower.contains("dependency")
        || lower.contains("dependencies")
        || lower.contains("cannot find module")
        || lower.contains("install failed")
    {
        Some(BuildSyncFailure::DependenciesMissing)
    } else if lower.contains("hvigor")
        || lower.contains("build-profile")
        || lower.contains("json5")
        || lower.contains("module")
    {
        Some(BuildSyncFailure::HvigorConfig)
    } else {
        None
    }
}

fn line_column(text: &str, name: &str) -> Option<(PathBuf, u32, u32)> {
    let pattern = format!(
        r#"(?i)([A-Za-z0-9_./\\-]*{})(?::(\d+)(?::(\d+))?)?"#,
        regex::escape(name)
    );
    let re = Regex::new(&pattern).ok()?;
    let captures = re.captures(text)?;
    let path = captures.get(1)?.as_str().to_owned();
    let line = captures
        .get(2)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(1);
    let column = captures
        .get(3)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(0);
    Some((PathBuf::from(path), line, column))
}

fn resolve(root: &Path, raw: &Path, name: &str) -> PathBuf {
    if raw.is_absolute() {
        return raw.to_owned();
    }
    let direct = root.join(raw);
    if direct.is_file() {
        return direct;
    }
    // Logs often contain only the basename or a module-relative path.
    let stripped = raw.strip_prefix(".").unwrap_or(raw);
    let candidate = root.join(stripped);
    if candidate.is_file() {
        return candidate;
    }
    let mut parts = raw.components().rev();
    if parts
        .next()
        .is_some_and(|c| c.as_os_str().to_str() == Some(name))
        && parts.next().is_none()
    {
        return root.join(name);
    }
    root.join(raw)
}

fn locate(
    root: &Path,
    name: &str,
    text: &str,
    diagnostics: &[Diagnostic],
) -> Option<BuildSyncLocation> {
    if let Some(diag) = diagnostics.iter().find(|d| {
        d.file
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    }) {
        return Some(BuildSyncLocation {
            file: diag.file.clone(),
            line: diag.line,
            column: diag.column,
        });
    }
    let (raw, line, column) = line_column(text, name)?;
    Some(BuildSyncLocation {
        file: resolve(root, &raw, name),
        line,
        column,
    })
}

fn first_existing(
    root: &Path,
    name: &str,
    text: &str,
    diagnostics: &[Diagnostic],
) -> Option<BuildSyncLocation> {
    let location = locate(root, name, text, diagnostics)?;
    location.file.is_file().then_some(location)
}

/// Prefer the file:line named in the error text, then fall back to the
/// workspace config file when it exists so failure links always work.
fn config_location(
    root: &Path,
    name: &str,
    text: &str,
    diagnostics: &[Diagnostic],
) -> Option<BuildSyncLocation> {
    first_existing(root, name, text, diagnostics).or_else(|| {
        let file = root.join(name);
        file.is_file().then_some(BuildSyncLocation {
            file,
            line: 1,
            column: 0,
        })
    })
}

fn cmake_location(
    root: &Path,
    module: &str,
    text: &str,
    diagnostics: &[Diagnostic],
) -> Option<BuildSyncLocation> {
    let has_hint = text.to_ascii_lowercase().contains("cmake");
    let explicit = first_existing(root, "CMakeLists.txt", text, diagnostics);
    if explicit.is_some() {
        return explicit;
    }
    if !has_hint {
        return None;
    }
    let mut candidates = vec![root.join("CMakeLists.txt")];
    if !module.is_empty() {
        candidates.push(root.join(module).join("CMakeLists.txt"));
        candidates.push(root.join(module).join("src/main/cpp/CMakeLists.txt"));
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .map(|file| BuildSyncLocation {
            file,
            line: 1,
            column: 0,
        })
}

fn module_profile_location(
    root: &Path,
    module: &str,
    text: &str,
    diagnostics: &[Diagnostic],
) -> Option<BuildSyncLocation> {
    let name = "build-profile.json5";
    if !module.is_empty() {
        let file = root.join(module).join(name);
        if file.is_file() {
            let line = diagnostics
                .iter()
                .find(|d| d.file == file)
                .map_or(1, |d| d.line.max(1));
            return Some(BuildSyncLocation {
                file,
                line,
                column: 0,
            });
        }
    }
    first_existing(root, name, text, diagnostics)
}

fn discover_modules(
    root: &Path,
    request_module: &str,
    logs: &[String],
    report: Option<&BuildReport>,
    diagnostics: &[Diagnostic],
) -> Vec<String> {
    let mut modules = BTreeSet::new();
    if !request_module.is_empty() {
        modules.insert(request_module.to_owned());
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "node_modules" || name == "oh_modules" {
                continue;
            }
            if path.join("build-profile.json5").is_file()
                || path.join("module.json5").is_file()
                || path.join("src/main/module.json5").is_file()
            {
                modules.insert(name);
            }
        }
    }
    static TASK_MODULE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\\s*:?([A-Za-z0-9_-]+):").unwrap());
    for line in logs {
        if let Some(captures) = TASK_MODULE.captures(line) {
            let name = &captures[1];
            if name != "hvigor" && root.join(name).is_dir() {
                modules.insert(name.to_owned());
            }
        }
    }
    if let Some(report) = report {
        for task in &report.task_timings {
            if !task.module.is_empty() && root.join(&task.module).is_dir() {
                modules.insert(task.module.clone());
            }
        }
    }
    for diagnostic in diagnostics {
        if let Ok(relative) = diagnostic.file.strip_prefix(root)
            && let Some(first) = relative.components().next()
            && let Some(name) = first.as_os_str().to_str()
            && root.join(name).is_dir()
        {
            modules.insert(name.to_owned());
        }
    }
    modules.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn module_phases(
    root: &Path,
    modules: &[String],
    report: Option<&BuildReport>,
    logs: &[String],
    diagnostics: &[Diagnostic],
    parent_status: BuildSyncStatus,
    cancelled: bool,
    root_text: &str,
) -> Vec<BuildSyncPhase> {
    if modules.is_empty() {
        return Vec::new();
    }
    modules
        .iter()
        .map(|module| {
            let module_prefix = root.join(module);
            let module_diagnostics = diagnostics
                .iter()
                .filter(|d| d.file.starts_with(&module_prefix))
                .cloned()
                .collect::<Vec<_>>();
            let module_logs = logs
                .iter()
                .filter(|line| {
                    line.contains(&format!(":{module}:"))
                        || line.contains(module.as_str())
                        || !module_prefix.as_os_str().is_empty()
                            && line.contains(&module_prefix.display().to_string())
                })
                .cloned()
                .collect::<Vec<_>>();
            let tasks = report
                .map(|report| {
                    report
                        .task_timings
                        .iter()
                        .filter(|task| task.module == *module)
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let error = module_diagnostics
                .iter()
                .find(|d| d.severity == DiagnosticSeverity::Error)
                .map(|d| d.message.clone())
                .or_else(|| {
                    tasks
                        .iter()
                        .find(|task| task.effective_status() == BuildTaskStatus::Failed)
                        .map(|task| format!("{} failed", task.key()))
                })
                .or_else(|| first_error(&module_logs, &[], "").into_non_empty());
            let warning = module_diagnostics
                .iter()
                .find(|d| d.severity == DiagnosticSeverity::Warning)
                .map(|d| d.message.clone())
                .or_else(|| first_warning(&module_logs, &[]));
            let status = if cancelled {
                BuildSyncStatus::Cancelled
            } else if error.is_some() {
                BuildSyncStatus::Failed
            } else if warning.is_some() {
                BuildSyncStatus::Warning
            } else if parent_status == BuildSyncStatus::Failed
                && module_diagnostics.is_empty()
                && tasks.is_empty()
            {
                // Keep unrelated modules neutral; the parent phase carries the failure.
                BuildSyncStatus::Success
            } else {
                BuildSyncStatus::Success
            };
            let detail = error
                .clone()
                .or_else(|| warning.clone())
                .unwrap_or_default();
            let text = format!("{root_text}\n{detail}");
            let failure = if status.is_issue() {
                classify(&text)
            } else {
                None
            };
            let location = module_profile_location(root, module, &text, diagnostics)
                .or_else(|| config_location(&module_prefix, "oh-package.json5", &text, diagnostics))
                .or_else(|| config_location(&module_prefix, "hvigorfile.ts", &text, diagnostics));
            let mut repairs = Vec::new();
            if status.is_issue() {
                push_repair(
                    &mut repairs,
                    BuildSyncRepair::InstallArkdown,
                    module,
                    None,
                    failure == Some(BuildSyncFailure::ArkdownMissing),
                );
                push_repair(
                    &mut repairs,
                    BuildSyncRepair::InstallOhpmRs,
                    module,
                    None,
                    failure == Some(BuildSyncFailure::OhpmRsMissing),
                );
                push_repair(
                    &mut repairs,
                    BuildSyncRepair::InstallSdk,
                    module,
                    None,
                    failure == Some(BuildSyncFailure::SdkMissing),
                );
                push_repair(
                    &mut repairs,
                    BuildSyncRepair::ConfigureSigning,
                    module,
                    None,
                    failure == Some(BuildSyncFailure::SigningMissing),
                );
                push_repair(
                    &mut repairs,
                    BuildSyncRepair::InstallDependencies,
                    module,
                    None,
                    failure == Some(BuildSyncFailure::DependenciesMissing),
                );
                if let Some(location) = module_profile_location(root, module, &text, diagnostics) {
                    push_action(
                        &mut repairs,
                        action_registry(
                            BuildSyncRepair::OpenModuleBuildProfile,
                            module,
                            Some(location),
                        ),
                    );
                }
                if let Some(location) =
                    config_location(&module_prefix, "oh-package.json5", &text, diagnostics)
                {
                    push_action(
                        &mut repairs,
                        action_registry(BuildSyncRepair::OpenOhPackage, module, Some(location)),
                    );
                }
                if let Some(location) =
                    config_location(&module_prefix, "hvigorfile.ts", &text, diagnostics)
                {
                    push_action(
                        &mut repairs,
                        action_registry(BuildSyncRepair::OpenHvigorfile, module, Some(location)),
                    );
                }
                if let Some(location) = cmake_location(&module_prefix, "", &text, diagnostics) {
                    push_action(
                        &mut repairs,
                        action_registry(BuildSyncRepair::ConfigureCmake, module, Some(location)),
                    );
                }
            }
            let children = tasks
                .iter()
                .map(|task| {
                    let task_status = match task.effective_status() {
                        BuildTaskStatus::Failed => BuildSyncStatus::Failed,
                        BuildTaskStatus::Skipped => BuildSyncStatus::Pending,
                        _ => BuildSyncStatus::Success,
                    };
                    BuildSyncPhase {
                        id: format!("task-{}-{}", task.module, task.task),
                        kind: BuildSyncPhaseKind::Other,
                        module: module.clone(),
                        status: task_status,
                        elapsed_ms: task.elapsed_ms,
                        detail: String::new(),
                        failure: (task_status == BuildSyncStatus::Failed)
                            .then_some(BuildSyncFailure::HvigorConfig),
                        location: None,
                        repairs: Vec::new(),
                        children: Vec::new(),
                    }
                })
                .collect();
            BuildSyncPhase {
                id: format!("module-{module}"),
                kind: BuildSyncPhaseKind::ModuleSync,
                module: module.clone(),
                status,
                elapsed_ms: tasks.iter().map(|task| task.elapsed_ms).sum(),
                detail,
                failure,
                location,
                repairs,
                children,
            }
        })
        .collect()
}

trait IntoNonEmpty {
    fn into_non_empty(self) -> Option<String>;
}

impl IntoNonEmpty for String {
    fn into_non_empty(self) -> Option<String> {
        (!self.is_empty()).then_some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::BuildTaskTiming;

    #[allow(clippy::too_many_arguments)]
    fn report_sync(
        root: &Path,
        module: &str,
        ohpm: Option<&BuildReport>,
        ohpm_error: Option<&str>,
        check: Option<&BuildReport>,
        check_error: Option<&str>,
        check_ran: bool,
        cancelled: bool,
    ) -> BuildSyncReport {
        report(
            root,
            module,
            ohpm,
            ohpm_error,
            check,
            check_error,
            check_ran,
            cancelled,
        )
    }

    fn workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("hvigorfile.ts"), "export default {}".repeat(4)).unwrap();
        fs::write(root.join("build-profile.json5"), "{}").unwrap();
        fs::write(root.join("oh-package.json5"), "{}").unwrap();
        fs::create_dir_all(root.join("entry/src/main")).unwrap();
        fs::write(root.join("entry/build-profile.json5"), "{}").unwrap();
        fs::write(root.join("entry/oh-package.json5"), "{}").unwrap();
        fs::create_dir_all(root.join("entry/src/main/cpp")).unwrap();
        fs::write(
            root.join("entry/src/main/cpp/CMakeLists.txt"),
            "project(demo)",
        )
        .unwrap();
        dir
    }

    #[test]
    fn failed_phrase_reports_real_phase_status_and_repairs() {
        let ws = workspace();
        let root = ws.path();
        let logs = vec![
            "hvigorfile.ts:4:2 error: missing product configuration".to_owned(),
            "ERROR: FAILED :entry:default@CompileArkTS".to_owned(),
        ];
        let diagnostics = vec![Diagnostic {
            file: root.join("entry/src/Main.ets"),
            line: 9,
            column: 3,
            severity: DiagnosticSeverity::Error,
            code: Some("ArkTS:ERROR".into()),
            message: "Cannot find module '@ohos/hypium'".into(),
            range: None,
        }];
        let report = BuildReport {
            success: false,
            logs: logs.clone(),
            diagnostics: diagnostics.clone(),
            elapsed_ms: 120,
            task_timings: vec![BuildTaskTiming {
                module: "entry".into(),
                task: "default@CompileArkTS".into(),
                elapsed_ms: 80,
                state: BuildTaskStatus::Failed,
                ..Default::default()
            }],
            ..Default::default()
        };
        let sync = report_sync(root, "entry", None, None, Some(&report), None, true, false);
        assert!(sync.has_issue());
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Failed);
        assert_eq!(init.failure, Some(BuildSyncFailure::DependenciesMissing));
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallDependencies)
        );
        let open_hvigor = init
            .repairs
            .iter()
            .find(|a| a.kind == BuildSyncRepair::OpenHvigorfile)
            .unwrap();
        let location = open_hvigor.location.as_ref().unwrap();
        assert_eq!(location.file, root.join("hvigorfile.ts"));
        assert_eq!(location.line, 4);
        assert_eq!(location.column, 2);
        // The failing module is marked failed, not assumed successful.
        let entry = init.children.iter().find(|p| p.module == "entry").unwrap();
        assert_eq!(entry.status, BuildSyncStatus::Failed);
        assert!(
            entry
                .children
                .iter()
                .any(|p| p.status == BuildSyncStatus::Failed)
        );
        assert!(
            entry
                .repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::OpenModuleBuildProfile)
        );
    }

    #[test]
    fn warnings_and_cancelled_states_are_not_forced_to_success() {
        let ws = workspace();
        let root = ws.path();
        let diagnostics = vec![Diagnostic {
            file: root.join("entry/src/Main.ets"),
            line: 1,
            column: 1,
            severity: DiagnosticSeverity::Warning,
            code: None,
            message: "deprecated API".into(),
            range: None,
        }];
        let report = BuildReport {
            success: true,
            diagnostics,
            elapsed_ms: 30,
            ..Default::default()
        };
        let sync = report_sync(root, "entry", None, None, Some(&report), None, true, false);
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Warning);
        let entry = init.children.iter().find(|p| p.module == "entry").unwrap();
        assert_eq!(entry.status, BuildSyncStatus::Warning);
        let cancelled = report_sync(root, "entry", None, None, Some(&report), None, true, true);
        assert!(
            cancelled
                .phases
                .iter()
                .any(|p| p.status == BuildSyncStatus::Cancelled)
        );
    }

    #[test]
    fn signing_cmake_and_sdk_failures_attach_direct_actions() {
        let ws = workspace();
        let root = ws.path();
        let cmake_logs = vec![
            "CMake Error at entry/src/main/cpp/CMakeLists.txt:7: could not find toolchain".into(),
        ];
        let cmake_report = BuildReport {
            success: false,
            logs: cmake_logs,
            ..Default::default()
        };
        let sync = report_sync(
            root,
            "entry",
            None,
            None,
            Some(&cmake_report),
            None,
            true,
            false,
        );
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.failure, Some(BuildSyncFailure::CmakeConfig));
        let cmake = sync
            .phases
            .iter()
            .find(|p| p.kind == BuildSyncPhaseKind::CmakeConfigure)
            .unwrap();
        assert_eq!(cmake.status, BuildSyncStatus::Failed);
        let action = cmake
            .repairs
            .iter()
            .find(|a| a.kind == BuildSyncRepair::ConfigureCmake)
            .unwrap();
        assert_eq!(
            action.location.as_ref().unwrap().file,
            root.join("entry/src/main/cpp/CMakeLists.txt")
        );
        assert_eq!(action.location.as_ref().unwrap().line, 7);
        assert!(
            cmake
                .repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::OpenModuleBuildProfile)
        );

        let signing_report = BuildReport {
            success: false,
            logs: vec!["ERROR: signingConfig 'debug' is missing profile".into()],
            ..Default::default()
        };
        let sync = report_sync(
            root,
            "entry",
            None,
            None,
            Some(&signing_report),
            None,
            true,
            false,
        );
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.failure, Some(BuildSyncFailure::SigningMissing));
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::ConfigureSigning)
        );
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::OpenBuildProfile)
        );

        let sdk_error = "Failed to find the OpenHarmony SDK at configured path";
        let sync = report_sync(
            root,
            "entry",
            None,
            None,
            None,
            Some(sdk_error),
            true,
            false,
        );
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Failed);
        assert_eq!(init.failure, Some(BuildSyncFailure::SdkMissing));
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallSdk)
        );
        assert!(
            sync.repairs()
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallSdk)
        );

        let arkdown_error =
            "arkdown not found. Install arkdown or configure its path in Toolchains";
        let sync = report_sync(
            root,
            "entry",
            None,
            None,
            None,
            Some(arkdown_error),
            true,
            false,
        );
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Failed);
        assert_eq!(init.failure, Some(BuildSyncFailure::ArkdownMissing));
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallArkdown)
        );

        let ohpm_rs_error = "ohpm-rs >= 0.7.0 required for native builds";
        let sync = report_sync(
            root,
            "entry",
            None,
            None,
            None,
            Some(ohpm_rs_error),
            true,
            false,
        );
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Failed);
        assert_eq!(init.failure, Some(BuildSyncFailure::OhpmRsMissing));
        assert!(
            init.repairs
                .iter()
                .any(|a| a.kind == BuildSyncRepair::InstallOhpmRs)
        );
    }

    #[test]
    fn ohpm_phase_and_module_hierarchy_are_reported() {
        let ws = workspace();
        let root = ws.path();
        let ohpm = BuildReport {
            success: true,
            elapsed_ms: 12,
            ..Default::default()
        };
        let check = BuildReport {
            success: true,
            elapsed_ms: 42,
            task_timings: vec![BuildTaskTiming {
                module: "entry".into(),
                task: "default@CompileArkTS".into(),
                elapsed_ms: 33,
                state: BuildTaskStatus::Executed,
                ..Default::default()
            }],
            ..Default::default()
        };
        let sync = report_sync(
            root,
            "entry",
            Some(&ohpm),
            None,
            Some(&check),
            None,
            true,
            false,
        );
        assert_eq!(sync.modules(), vec!["entry".to_owned()]);
        let phase = sync
            .phases
            .iter()
            .find(|p| p.kind == BuildSyncPhaseKind::OhpmInstall)
            .unwrap();
        assert_eq!(phase.status, BuildSyncStatus::Success);
        let init = sync.phases.iter().find(|p| p.id == "hvigor-init").unwrap();
        assert_eq!(init.status, BuildSyncStatus::Success);
        assert_eq!(init.children[0].module, "entry");
        assert_eq!(init.children[0].children[0].elapsed_ms, 33);
        assert!(sync.flattened().len() >= 4);
    }
}
