use std::path::{Path, PathBuf};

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
                    refresh_active_lsp_analysis(&services, s, &full_path, &formatted);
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

/// 查询当前位置悬浮提示（诊断原因 + LSP Hover），并在鼠标处展示浮层与状态栏摘要。
pub fn request_hover(
    line: u32,
    column: u32,
    diagnostics: &[String],
    page_x: f32,
    page_y: f32,
) -> Option<HoverInfo> {
    let services = app_services();
    let (full_path, content) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| {
                (
                    f.full_path.clone(),
                    f.content.clone().unwrap_or_default(),
                )
            })
    })?;
    let info = services
        .lsp
        .hover(&full_path, content.as_str(), TextPosition { line, column })
        .ok()
        .flatten();

    let mut parts: Vec<String> = Vec::new();
    for diag in diagnostics {
        let text = diag.trim();
        if !text.is_empty() && !parts.iter().any(|p| p == text) {
            parts.push(text.to_owned());
        }
    }
    if let Some(hover) = &info {
        let text = hover.contents.trim();
        if !text.is_empty() {
            parts.push(text.to_owned());
        }
    }
    if parts.is_empty() {
        state().update(|s| s.hover_tooltip = None);
    } else {
        let combined = parts.join("\n");
        let first_line = parts
            .first()
            .map(|s| {
                s.lines()
                    .find(|l| !l.trim().is_empty() && !l.starts_with("```"))
                    .unwrap_or(s)
                    .trim()
                    .to_owned()
            })
            .unwrap_or_default();
        state().update(|s| {
            s.hover_tooltip = Some(HoverTooltip {
                text: combined.into(),
                x: page_x + 12.0,
                y: page_y + 14.0,
            });
            s.status_message = StatusText::Custom(
                format!("{}{first_line}", nsh_core::t!("status.hover_prefix")).into(),
            );
        });
    }
    info
}

pub fn hover_tooltip() -> Option<HoverTooltip> {
    state().with(|s| s.hover_tooltip.clone())
}

pub fn clear_hover_tooltip() {
    state().update(|s| s.hover_tooltip = None);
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

fn active_file_snapshot() -> Option<(PathBuf, String)> {
    state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| {
                (
                    f.full_path.clone(),
                    f.content.as_ref().map(|c| c.to_string()).unwrap_or_default(),
                )
            })
    })
}

fn is_symbol_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn utf16_col_to_char_idx(line: &str, column: u32) -> Option<usize> {
    let target = column as usize;
    let mut utf16 = 0usize;
    for (idx, ch) in line.chars().enumerate() {
        if utf16 == target {
            return Some(idx);
        }
        if utf16 > target {
            return None;
        }
        utf16 += ch.len_utf16();
    }
    (utf16 == target).then(|| line.chars().count())
}

fn symbol_word_at(content: &str, line: u32, column: u32) -> Option<String> {
    let line_text = content.lines().nth(line as usize)?;
    let chars: Vec<char> = line_text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let col_idx = utf16_col_to_char_idx(line_text, column).unwrap_or(chars.len());
    let mut col = col_idx.min(chars.len().saturating_sub(1));
    if !is_symbol_char(chars[col]) && col > 0 && is_symbol_char(chars[col - 1]) {
        col -= 1;
    }
    if !is_symbol_char(chars[col]) {
        return None;
    }
    let mut start = col;
    while start > 0 && is_symbol_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && is_symbol_char(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

fn char_before_cursor(content: &str, line: u32, column: u32) -> Option<char> {
    let line_text = content.lines().nth(line as usize)?;
    let chars: Vec<char> = line_text.chars().collect();
    let end = utf16_col_to_char_idx(line_text, column).unwrap_or(chars.len());
    chars[..end]
        .iter()
        .rev()
        .find(|c| !c.is_whitespace())
        .copied()
}

/// 刷新当前活动文件的诊断与折叠范围（供编辑器打开/输入/格式化后复用）。
pub fn refresh_active_lsp_analysis(
    services: &AppServices,
    s: &mut IdeState,
    full_path: &Path,
    content: &str,
) {
    if let Ok(diags) = services.lsp.lint_document(full_path, content) {
        s.diagnostics = diags;
    }
    s.folding_ranges = services
        .lsp
        .folding_ranges(full_path, content)
        .unwrap_or_default();
}

pub fn active_folding_ranges() -> Vec<FoldingRange> {
    state().with(|s| s.folding_ranges.clone())
}

pub fn set_editor_cursor(line: u32, column: u32) {
    state().update(|s| {
        s.cursor_line = line;
        s.cursor_column = column;
    });
}

pub fn cursor_position() -> (u32, u32) {
    state().with(|s| (s.cursor_line, s.cursor_column))
}

/// 光标位于函数调用 `(` / `,` 后时请求签名帮助，否则清除浮层。
pub fn refresh_signature_help() {
    let services = app_services();
    let Some((full_path, content, line, column)) = state().with(|s| {
        s.active_file_index
            .and_then(|idx| s.files.get(idx))
            .map(|f| {
                (
                    f.full_path.clone(),
                    f.content.clone().unwrap_or_default(),
                    s.cursor_line,
                    s.cursor_column,
                )
            })
    }) else {
        return;
    };
    let ch = char_before_cursor(content.as_str(), line, column);
    let help = if matches!(ch, Some('(') | Some(',')) {
        services
            .lsp
            .signature_help(&full_path, content.as_str(), TextPosition { line, column })
            .ok()
            .flatten()
    } else {
        None
    };
    state().update(|s| s.signature_help = help);
}

pub fn signature_help() -> Option<SignatureHelp> {
    state().with(|s| s.signature_help.clone())
}

/// 查找当前光标处符号的全部引用并展示在底部 References 面板。
pub fn find_references(line: u32, column: u32) {
    let services = app_services();
    let Some((full_path, content)) = active_file_snapshot() else {
        return;
    };
    let refs = services
        .lsp
        .references(
            &full_path,
            content.as_str(),
            TextPosition { line, column },
            true,
        )
        .unwrap_or_default();
    let symbol = symbol_word_at(content.as_str(), line, column).unwrap_or_default();
    state().update(|s| {
        s.reference_symbol = symbol.clone().into();
        s.reference_results = refs.clone();
        s.active_bottom_tab = BottomTab::References;
        s.show_bottom_panel = true;
        s.status_message = StatusText::Custom(
            format!("{}: {} ({symbol})", nsh_core::t!("status.references_found"), refs.len()).into(),
        );
        push_log(s, format!("[lsp] Found {} reference(s) for '{symbol}'", refs.len()));
    });
}

pub fn find_references_at_cursor() {
    let (line, column) = cursor_position();
    find_references(line, column);
}

pub fn reference_results() -> Vec<LocationLink> {
    state().with(|s| s.reference_results.clone())
}

pub fn reference_symbol() -> SharedString {
    state().with(|s| s.reference_symbol.clone())
}

pub fn clear_reference_results() {
    state().update(|s| {
        s.reference_results.clear();
        s.reference_symbol = SharedString::default();
    });
}

pub fn show_rename_symbol_modal() -> bool {
    state().with(|s| s.show_rename_symbol_modal)
}

pub fn rename_symbol_old_name() -> String {
    state().with(|s| s.rename_symbol_old_name.clone())
}

pub fn rename_symbol_new_name() -> String {
    state().with(|s| s.rename_symbol_new_name.clone())
}

pub fn set_rename_symbol_new_name(name: String) {
    state().update(|s| s.rename_symbol_new_name = name);
}

pub fn rename_symbol_error() -> Option<SharedString> {
    state().with(|s| s.rename_symbol_error.clone())
}

pub fn begin_rename_symbol(line: u32, column: u32) {
    let Some((full_path, content)) = active_file_snapshot() else {
        return;
    };
    let Some(word) = symbol_word_at(content.as_str(), line, column) else {
        state().update(|s| {
            s.status_message = StatusText::Key("status.rename_no_symbol");
        });
        return;
    };
    state().update(|s| {
        s.show_rename_symbol_modal = true;
        s.rename_symbol_old_name = word.clone();
        s.rename_symbol_new_name = word;
        s.rename_symbol_file = Some(full_path.clone());
        s.rename_symbol_position = Some((line, column));
        s.rename_symbol_error = None;
    });
}

pub fn begin_rename_symbol_at_cursor() {
    let (line, column) = cursor_position();
    begin_rename_symbol(line, column);
}

pub fn cancel_rename_symbol() {
    state().update(|s| {
        s.show_rename_symbol_modal = false;
        s.rename_symbol_error = None;
    });
}

pub fn commit_rename_symbol() {
    let services = app_services();
    let Some((file, position, old_name, new_name)) = state().with(|s| {
        s.rename_symbol_file
            .clone()
            .zip(s.rename_symbol_position)
            .map(|(file, pos)| {
                (
                    file,
                    pos,
                    s.rename_symbol_old_name.clone(),
                    s.rename_symbol_new_name.clone(),
                )
            })
    }) else {
        return;
    };
    let new_name = new_name.trim().to_owned();
    if new_name.is_empty() {
        state().update(|s| {
            s.rename_symbol_error = Some(nsh_core::t!("status.rename_empty_name").into());
        });
        return;
    }
    if new_name == old_name {
        cancel_rename_symbol();
        return;
    }
    let content = state()
        .with(|s| {
            s.files
                .iter()
                .find(|f| f.full_path == file)
                .and_then(|f| f.content.as_ref().map(|c| c.to_string()))
        })
        .or_else(|| services.project.read_project_file(&file).ok());
    let Some(content) = content else {
        state().update(|s| {
            s.rename_symbol_error = Some(nsh_core::t!("status.rename_failed").into());
        });
        return;
    };
    let (line, column) = position;
    match services.lsp.rename(
        &file,
        content.as_str(),
        TextPosition { line, column },
        &new_name,
    ) {
        Ok(Some(edit)) => match apply_workspace_edit(&services, edit, "symbol rename") {
            Ok(count) => {
                state().update(|s| {
                    s.show_rename_symbol_modal = false;
                    s.rename_symbol_error = None;
                    s.status_message = StatusText::Custom(
                        format!(
                            "{}: {old_name} -> {new_name} ({count})",
                            nsh_core::t!("status.renamed_symbol")
                        )
                        .into(),
                    );
                });
            }
            Err(err) => {
                state().update(|s| {
                    s.rename_symbol_error = Some(
                        format!("{}: {err}", nsh_core::t!("status.rename_failed")).into(),
                    );
                });
            }
        },
        Ok(None) => {
            state().update(|s| {
                s.rename_symbol_error = Some(nsh_core::t!("status.rename_no_symbol").into());
            });
        }
        Err(err) => {
            state().update(|s| {
                s.rename_symbol_error = Some(format!("{err}").into());
            });
        }
    }
}

pub fn request_code_actions(range: TextRange) {
    let services = app_services();
    let Some((full_path, content)) = active_file_snapshot() else {
        return;
    };
    let actions = services
        .lsp
        .code_actions(&full_path, content.as_str(), range)
        .unwrap_or_default();
    state().update(|s| {
        if actions.is_empty() {
            s.status_message = StatusText::Key("status.no_code_actions");
            s.show_code_actions_modal = false;
            s.code_actions.clear();
        } else {
            s.status_message = StatusText::Custom(
                format!("{}: {}", nsh_core::t!("status.code_actions"), actions.len()).into(),
            );
            s.code_actions = actions;
            s.show_code_actions_modal = true;
        }
    });
}

pub fn show_code_actions_modal() -> bool {
    state().with(|s| s.show_code_actions_modal)
}

pub fn request_code_actions_at_cursor() {
    let (line, column) = cursor_position();
    let pos = TextPosition { line, column };
    request_code_actions(TextRange {
        start: pos,
        end: pos,
    });
}

pub fn code_actions() -> Vec<CodeAction> {
    state().with(|s| s.code_actions.clone())
}

pub fn close_code_actions() {
    state().update(|s| {
        s.show_code_actions_modal = false;
        s.code_actions.clear();
    });
}

pub fn apply_code_action(index: usize) {
    let Some(action) = state().with(|s| s.code_actions.get(index).cloned()) else {
        return;
    };
    close_code_actions();
    let Some(edit) = action.edit else {
        state().update(|s| {
            s.status_message = StatusText::Custom(format!("{}: {}", nsh_core::t!("status.code_actions"), action.title).into());
        });
        return;
    };
    let services = app_services();
    match apply_workspace_edit(&services, edit, "code action") {
        Ok(_) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {}", nsh_core::t!("status.code_action_applied"), action.title).into(),
                );
            });
        }
        Err(err) => {
            state().update(|s| {
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.code_action_failed")).into(),
                );
                push_log(s, format!("[lsp] Code action error: {err}"));
            });
        }
    }
}

pub fn show_workspace_symbol_modal() -> bool {
    state().with(|s| s.show_workspace_symbol_modal)
}

pub fn workspace_symbol_query() -> String {
    state().with(|s| s.workspace_symbol_query.clone())
}

pub fn workspace_symbol_results() -> Vec<WorkspaceSymbol> {
    state().with(|s| s.workspace_symbol_results.clone())
}

pub fn open_workspace_symbol_modal() {
    let services = app_services();
    let results = services.lsp.workspace_symbols("").unwrap_or_default();
    state().update(|s| {
        s.show_workspace_symbol_modal = true;
        s.workspace_symbol_query.clear();
        s.workspace_symbol_results = results;
    });
}

pub fn close_workspace_symbol_modal() {
    state().update(|s| {
        s.show_workspace_symbol_modal = false;
    });
}

pub fn set_workspace_symbol_query(query: String) {
    let services = app_services();
    let results = services.lsp.workspace_symbols(&query).unwrap_or_default();
    state().update(|s| {
        s.workspace_symbol_query = query;
        s.workspace_symbol_results = results;
    });
}

pub fn jump_to_workspace_symbol(index: usize) {
    let Some(symbol) = state().with(|s| s.workspace_symbol_results.get(index).cloned()) else {
        return;
    };
    close_workspace_symbol_modal();
    open_diagnostic_location(
        symbol.file,
        symbol.range.start.line + 1,
        symbol.range.start.column + 1,
    );
}

fn position_to_offset(content: &str, pos: TextPosition) -> Option<usize> {
    let mut line = 0u32;
    let mut line_start = 0usize;
    if pos.line > 0 {
        for (idx, b) in content.bytes().enumerate() {
            if b == b'\n' {
                line += 1;
                line_start = idx + 1;
                if line == pos.line {
                    break;
                }
            }
        }
    }
    if line != pos.line {
        return None;
    }
    let line_end = content[line_start..]
        .find('\n')
        .map(|i| line_start + i)
        .unwrap_or(content.len());
    let line_str = &content[line_start..line_end];
    let char_idx = utf16_col_to_char_idx(line_str, pos.column)?;
    let byte_in_line = line_str
        .char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(line_str.len());
    Some(line_start + byte_in_line)
}

fn apply_text_edits(content: &str, edits: &[TextEdit]) -> Result<String, String> {
    let mut resolved: Vec<(usize, usize, &str)> = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = position_to_offset(content, edit.range.start).ok_or_else(|| {
            format!(
                "invalid edit start {}:{}",
                edit.range.start.line, edit.range.start.column
            )
        })?;
        let end = position_to_offset(content, edit.range.end).ok_or_else(|| {
            format!(
                "invalid edit end {}:{}",
                edit.range.end.line, edit.range.end.column
            )
        })?;
        if start > end {
            return Err("invalid edit range".to_owned());
        }
        resolved.push((start, end, edit.new_text.as_str()));
    }
    resolved.sort_by_key(|(start, _, _)| *start);
    for pair in resolved.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err("overlapping text edits".to_owned());
        }
    }
    let mut out = content.to_owned();
    for (start, end, text) in resolved.into_iter().rev() {
        out.replace_range(start..end, text);
    }
    Ok(out)
}

struct PreparedEdit {
    file: PathBuf,
    original: String,
    updated: String,
    open: bool,
}

/// 多文件安全应用 `WorkspaceEdit`：先校验全部编辑再写入磁盘（失败回滚），
/// 打开中的文件更新内存缓冲并记录本地历史快照。
pub fn apply_workspace_edit(
    services: &AppServices,
    edit: WorkspaceEdit,
    reason: &'static str,
) -> Result<usize, String> {
    if edit.is_empty() {
        return Ok(0);
    }
    let mut grouped: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    for file_edit in edit.file_edits {
        if let Some(existing) = grouped.iter_mut().find(|(p, _)| *p == file_edit.file) {
            existing.1.extend(file_edit.edits);
        } else {
            grouped.push((file_edit.file, file_edit.edits));
        }
    }
    let mut prepared: Vec<PreparedEdit> = Vec::new();
    for (file, edits) in grouped {
        let open_content = state().with(|s| {
            s.files
                .iter()
                .find(|f| f.full_path == file)
                .and_then(|f| f.content.as_ref().map(|c| c.to_string()))
        });
        let (original, open) = match open_content {
            Some(content) => (content, true),
            None => (
                services
                    .project
                    .read_project_file(&file)
                    .map_err(|err| format!("failed to read {}: {err}", file.display()))?,
                false,
            ),
        };
        let updated = apply_text_edits(&original, &edits)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        prepared.push(PreparedEdit {
            file,
            original,
            updated,
            open,
        });
    }

    let mut written: Vec<usize> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        if item.open {
            continue;
        }
        if let Err(err) = services.project.write_project_file(&item.file, &item.updated) {
            for &prev in written.iter().rev() {
                let _ = services
                    .project
                    .write_project_file(&prepared[prev].file, &prepared[prev].original);
            }
            return Err(format!("failed to write {}: {err}", item.file.display()));
        }
        written.push(idx);
    }

    let applied = prepared.len();
    let file_list: Vec<(PathBuf, String, String, bool)> = prepared
        .into_iter()
        .map(|p| (p.file, p.original, p.updated, p.open))
        .collect();
    state().update(|s| {
        for (file, original, updated, open) in &file_list {
            s.local_history.push(LocalHistorySnapshot {
                file: file.clone(),
                previous_content: original.clone(),
                reason: reason.into(),
            });
            if *open {
                if let Some(entry) = s.files.iter_mut().find(|f| f.full_path == *file) {
                    entry.content = Some(updated.clone().into());
                    entry.dirty = true;
                    let language = entry.language;
                    let _ = services
                        .lsp
                        .change_document(file, language, updated.as_str());
                }
            }
        }
        if s.local_history.len() > 200 {
            let overflow = s.local_history.len() - 200;
            s.local_history.drain(0..overflow);
        }
        push_log(
            s,
            format!(
                "[lsp] Applied {reason}: {applied} file(s), {} local history snapshot(s)",
                file_list.len()
            ),
        );
        if let Some(active_idx) = s.active_file_index {
            if let Some(file) = s.files.get(active_idx).cloned() {
                let content = file.content.clone().unwrap_or_default();
                refresh_active_lsp_analysis(services, s, &file.full_path, content.as_str());
            }
        }
    });
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(line: u32, start: u32, end: u32) -> TextRange {
        TextRange {
            start: TextPosition { line, column: start },
            end: TextPosition { line, column: end },
        }
    }

    #[test]
    fn apply_text_edits_handles_multiple_non_overlapping_ranges() {
        let content = "const a = 1;\nconst b = 2;\n";
        let edits = vec![
            TextEdit {
                range: range(0, 6, 7),
                new_text: "alpha".to_owned(),
            },
            TextEdit {
                range: range(1, 6, 7),
                new_text: "beta".to_owned(),
            },
        ];
        let updated = apply_text_edits(content, &edits).unwrap();
        assert_eq!(updated, "const alpha = 1;\nconst beta = 2;\n");
    }

    #[test]
    fn apply_text_edits_rejects_overlapping_or_invalid_ranges() {
        let content = "let foo = 1;\n";
        let overlapping = vec![
            TextEdit {
                range: range(0, 4, 7),
                new_text: "bar".to_owned(),
            },
            TextEdit {
                range: range(0, 5, 7),
                new_text: "baz".to_owned(),
            },
        ];
        assert!(apply_text_edits(content, &overlapping).is_err());
        let out_of_bounds = vec![TextEdit {
            range: range(3, 0, 1),
            new_text: "x".to_owned(),
        }];
        assert!(apply_text_edits(content, &out_of_bounds).is_err());
    }

    #[test]
    fn symbol_word_at_extracts_identifier_around_column() {
        assert_eq!(
            symbol_word_at("  greet('hi');", 0, 3).as_deref(),
            Some("greet")
        );
        assert_eq!(symbol_word_at("  greet('hi');", 0, 99).as_deref(), None);
    }
}

