use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub fn trigger_lint() {
    let services = app_services();
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::Problems;
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(file) = s.files.get(idx).cloned() else {
            return;
        };
        let content = file.content.as_deref().unwrap_or("");
        match services.lsp.lint_document(&file.full_path, content) {
            Ok(diags) => {
                s.status_message = StatusText::Custom(
                    format!(
                        "{}: {} ({})",
                        nsh_core::t!("status.lint_done"),
                        file.display_name,
                        diags.len()
                    )
                    .into(),
                );
                push_log(
                    s,
                    format!("[lsp] Linted {} -> {} diagnostic(s)", file.path, diags.len()),
                );
                s.diagnostics = diags;
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.lint_prefix"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[lsp] Lint error: {err}"));
            }
        }
    });
}

/// 使用 LSP / oxc_codegen 格式化当前打开的源码文件。
pub fn format_active_file() {
    let services = app_services();
    state().update(|s| {
        let Some(idx) = s.active_file_index else {
            return;
        };
        let (full_path, rel_path, display_name, language, content) = {
            let Some(file) = s.files.get(idx) else {
                return;
            };
            (
                file.full_path.clone(),
                file.path.clone(),
                file.display_name.clone(),
                file.language,
                file.content.clone().unwrap_or_default(),
            )
        };
        match services.lsp.format_document(&full_path, content.as_str()) {
            Ok(formatted) => {
                if formatted != content.as_str() {
                    if let Some(file) = s.files.get_mut(idx) {
                        file.content = Some(formatted.clone().into());
                        file.dirty = true;
                    }
                    let _ = services
                        .lsp
                        .change_document(&full_path, language, &formatted);
                    s.outline = services
                        .project
                        .extract_outline(&full_path, &formatted)
                        .unwrap_or_default();
                    if let Ok(diags) = services.lsp.lint_document(&full_path, &formatted) {
                        s.diagnostics = diags;
                    }
                }
                s.status_message = StatusText::Custom(
                    format!("{}{}", nsh_core::t!("status.formatted_file"), display_name).into(),
                );
                push_log(s, format!("[lsp] Formatted {rel_path}"));
            }
            Err(err) => {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.format_failed"), format_err_detail(&err))
                        .into(),
                );
                push_log(s, format!("[lsp] Format error ({rel_path}): {err}"));
            }
        }
    });
}

/// 在当前激活文件中查询代码补全候选项（0-based 行列）。
pub fn request_completions(line: u32, column: u32) -> Vec<CompletionItem> {
    let services = app_services();
    let Some((full_path, content)) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    }) else {
        return Vec::new();
    };
    services
        .lsp
        .complete(&full_path, content.as_str(), TextPosition { line, column })
        .unwrap_or_default()
}

/// 查询当前位置悬浮提示并更新状态栏摘要（0-based 行列）。
pub fn request_hover(line: u32, column: u32, inline_diag: Option<&str>) -> Option<HoverInfo> {
    let services = app_services();
    let (full_path, content) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    })?;
    let info = services
        .lsp
        .hover(&full_path, content.as_str(), TextPosition { line, column })
        .ok()
        .flatten();

    let summary = inline_diag
        .map(str::to_owned)
        .or_else(|| {
            info.as_ref().map(|h| {
                h.contents
                    .lines()
                    .find(|l| !l.trim().is_empty() && !l.starts_with("```"))
                    .unwrap_or(h.contents.as_str())
                    .trim()
                    .to_owned()
            })
        });
    if let Some(text) = summary {
        state().update(|s| {
            s.status_message = StatusText::Custom(
                format!("{}{text}", nsh_core::t!("status.hover_prefix")).into(),
            );
        });
    }
    info
}

/// 查询符号定义位置（0-based 行列），并按需触发文件/光标跳转。
pub fn lookup_definition(line: u32, column: u32, jump: bool) -> Option<LocationLink> {
    let services = app_services();
    let (full_path, content) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| (f.full_path.clone(), f.content.clone().unwrap_or_default()))
    })?;
    let found = services
        .lsp
        .goto_definition(&full_path, content.as_str(), TextPosition { line, column })
        .ok()
        .flatten();
    if jump {
        if let Some(ref loc) = found {
            open_diagnostic_location(
                loc.file.clone(),
                loc.range.start.line + 1,
                loc.range.start.column + 1,
            );
        } else {
            state().update(|s| {
                s.status_message = StatusText::Key("status.goto_def_not_found");
            });
        }
    }
    found
}

