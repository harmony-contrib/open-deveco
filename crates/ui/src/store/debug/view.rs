//! Workspace-scoped debugger view state shared by the debug panel, Evaluate and Hover.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum InspectTab {
    #[default]
    Variables,
    Memory,
    Assembly,
    Registers,
    Watchpoints,
}

impl InspectTab {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Variables => "debugger.variables",
            Self::Memory => "debugger.memory",
            Self::Assembly => "debugger.disassembly",
            Self::Registers => "debugger.registers",
            Self::Watchpoints => "debugger.watchpoints",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ValueViewMode {
    #[default]
    Default,
    Hex,
    Decimal,
    Binary,
    String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RegisterBase {
    #[default]
    Hex,
    Decimal,
    Binary,
}

impl RegisterBase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hex => "debugger.format_hex",
            Self::Decimal => "debugger.format_decimal",
            Self::Binary => "debugger.format_binary",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QuickEvalState {
    Pending,
    Result(DebugVariable, u64),
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuickEval {
    pub expression: String,
    pub x: f32,
    pub y: f32,
    pub state: QuickEvalState,
    pub session: String,
    pub revision: u64,
    generation: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InspectTarget {
    pub address: String,
    pub offset: i64,
    /// The address and offset the user explicitly asked to read. Typing a new
    /// address clears it so a later pause resumes the old request only once.
    pub loaded: Option<(String, i64)>,
    pub request: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValueViewerState {
    pub name: String,
    pub value: String,
    pub var_type: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ThreadStack {
    pub thread: DebugThread,
    pub frames: Vec<DebugStackFrame>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ThreadDumpState {
    pub open: bool,
    pub busy: bool,
    pub error: String,
    pub session: String,
    pub revision: u64,
    pub threads: Vec<ThreadStack>,
    pub text: String,
    generation: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ViewState {
    inspect_tab: InspectTab,
    inspect: InspectTarget,
    inspect_session: Option<String>,
    show_arkts_stack_frame: bool,
    hide_library_frames: bool,
    value_viewer: Option<ValueViewerState>,
    thread_dump: Option<ThreadDumpState>,
    pub(crate) quick_eval: Option<QuickEval>,
    quick_eval_generation: u64,
    interleave_source: bool,
    register_base: RegisterBase,
}

pub(crate) fn debug_view() -> ViewState {
    state().with(|s| s.debug_view.clone())
}

pub(crate) fn inspect_tab() -> InspectTab {
    state().with(|s| s.debug_view.inspect_tab)
}

pub(crate) fn inspect_target() -> InspectTarget {
    state().with(|s| s.debug_view.inspect.clone())
}

pub(crate) fn quick_eval() -> Option<QuickEval> {
    let value = state().with(|s| s.debug_view.quick_eval.clone())?;
    let live = read_debug(|s| {
        s.session_id == value.session
            && s.revision == value.revision
            && matches!(s.status, DebugSessionStatus::Paused { .. })
    })
    .unwrap_or(false);
    live.then_some(value)
}

pub(crate) fn quick_evaluate(expression: String, x: f32, y: f32) {
    let expression = expression.trim().to_owned();
    if expression.is_empty() {
        return;
    }
    let Some((session, revision)) = read_debug(|s| {
        matches!(s.status, DebugSessionStatus::Paused { .. })
            .then(|| (s.session_id.clone(), s.revision))
    })
    .flatten() else {
        return;
    };
    let generation = state().with(|s| s.debug_view.quick_eval_generation.wrapping_add(1));
    state().update(|s| {
        s.debug_view.quick_eval_generation = generation;
        s.debug_view.quick_eval = Some(QuickEval {
            expression: expression.clone(),
            x,
            y,
            state: QuickEvalState::Pending,
            session: session.clone(),
            revision,
            generation,
        });
    });
    evaluate_variable_async(expression, move |reply| {
        state().update(|s| {
            let Some(current) = s.debug_view.quick_eval.as_mut() else {
                return;
            };
            if current.generation != generation {
                return;
            }
            current.state = match reply {
                Ok((variable, revision)) => QuickEvalState::Result(variable, revision),
                Err(error) => QuickEvalState::Error(error),
            };
        });
    });
}

pub(crate) fn close_quick_eval() {
    if state().with_untracked(|s| s.debug_view.quick_eval.is_some()) {
        state().update(|s| s.debug_view.quick_eval = None);
    }
}

pub(crate) fn interleave_source() -> bool {
    state().with(|s| s.debug_view.interleave_source)
}

pub(crate) fn toggle_interleave_source() {
    state().update(|s| s.debug_view.interleave_source = !s.debug_view.interleave_source);
}

pub(crate) fn register_base() -> RegisterBase {
    state().with(|s| s.debug_view.register_base)
}

pub(crate) fn set_register_base(base: RegisterBase) {
    state().update(|s| s.debug_view.register_base = base);
}

pub(crate) fn format_register_value(value: &str, base: RegisterBase) -> String {
    let mode = match base {
        RegisterBase::Hex => ValueViewMode::Hex,
        RegisterBase::Decimal => ValueViewMode::Decimal,
        RegisterBase::Binary => ValueViewMode::Binary,
    };
    format_value(
        value,
        None,
        VariableDisplayOptions {
            types: false,
            ..Default::default()
        },
        mode,
    )
}

/// Path, line and window of source rows around the selected frame.
pub(crate) type SourceContext = (PathBuf, u32, Vec<(u32, String)>);

/// Source lines around the selected frame for the disassembly source view.
pub(crate) fn execution_source_context(radius: u32) -> Option<SourceContext> {
    let (file, line, _) = selected_frame_location()?;
    let text = crate::store::source_text_for_path(&file)?;
    let start = line.saturating_sub(radius).max(1);
    let end = line.saturating_add(radius);
    let rows = text
        .lines()
        .enumerate()
        .map(|(index, text)| ((index + 1) as u32, text.to_owned()))
        .filter(|(number, _)| *number >= start && *number <= end)
        .collect::<Vec<_>>();
    (!rows.is_empty()).then_some((file, line, rows))
}

pub(crate) fn inspect_memory_allowed(revision: Option<u64>) -> bool {
    read_debug(|s| {
        s.backend == DebugBackendKind::LldbDap
            && matches!(s.status, DebugSessionStatus::Paused { .. })
            && s.active_thread_id.is_some()
            && s.selected_frame_id.is_some()
            && revision.is_none_or(|r| r == s.revision)
    })
    .unwrap_or(false)
}

pub(crate) fn show_arkts_stack_frame() -> bool {
    state().with(|s| s.debug_view.show_arkts_stack_frame)
}

pub(crate) fn toggle_show_arkts_stack_frame() {
    state().update(|s| {
        let show = &mut s.debug_view.show_arkts_stack_frame;
        *show = !*show;
    });
}

pub(crate) fn hide_library_frames() -> bool {
    state().with(|s| s.debug_view.hide_library_frames)
}

pub(crate) fn toggle_hide_library_frames() {
    state().update(|s| {
        let hide = &mut s.debug_view.hide_library_frames;
        *hide = !*hide;
    });
}

/// Reset the inspector tab and address when the foreground session changes.
/// A target opened from Hover before the panel mounts already records the
/// matching session, so it is not discarded.
pub(crate) fn sync_inspect_session() {
    let Some(sid) = read_debug(|s| s.session_id.clone()) else {
        return;
    };
    if state().with(|s| s.debug_view.inspect_session.as_deref() == Some(sid.as_str())) {
        return;
    }
    state().update(|s| {
        let view = &mut s.debug_view;
        view.inspect_tab = InspectTab::Variables;
        view.inspect = InspectTarget::default();
        view.inspect_session = Some(sid);
    });
}

fn program_counter() -> String {
    read_debug(|s| {
        s.frames
            .iter()
            .find(|f| Some(f.id) == s.selected_frame_id)
            .and_then(|f| f.instruction_pointer.clone())
    })
    .flatten()
    .unwrap_or_default()
}

pub(crate) fn select_inspect_tab(tab: InspectTab) {
    if inspection().pending || inspect_tab() == tab {
        return;
    }
    dismiss_inspection();
    let address = matches!(tab, InspectTab::Memory | InspectTab::Assembly)
        .then(program_counter)
        .unwrap_or_default();
    let session = read_debug(|s| s.session_id.clone());
    state().update(|s| {
        let view = &mut s.debug_view;
        view.inspect_tab = tab;
        view.inspect_session = session;
        if matches!(tab, InspectTab::Memory | InspectTab::Assembly) {
            view.inspect.address = address.clone();
            view.inspect.offset = 0;
            view.inspect.loaded = Some((address, 0));
            view.inspect.request = view.inspect.request.wrapping_add(1);
        } else {
            view.inspect.loaded = None;
        }
    });
}

pub(crate) fn open_inspect_memory(address: String) {
    let Some(session) = read_debug(|s| {
        (s.backend == DebugBackendKind::LldbDap
            && matches!(s.status, DebugSessionStatus::Paused { .. })
            && s.active_thread_id.is_some()
            && s.selected_frame_id.is_some())
        .then(|| s.session_id.clone())
    })
    .flatten() else {
        return;
    };
    if inspection().pending {
        return;
    }
    dismiss_inspection();
    state().update(|s| {
        let view = &mut s.debug_view;
        view.inspect_tab = InspectTab::Memory;
        view.inspect_session = Some(session);
        view.inspect.address = address.clone();
        view.inspect.offset = 0;
        view.inspect.loaded = Some((address, 0));
        view.inspect.request = view.inspect.request.wrapping_add(1);
        if !s.tool_visible(BottomTab::Debug) {
            s.open_tool(BottomTab::Debug);
        }
    });
}

pub(crate) fn set_inspect_address(address: String) {
    state().update(|s| {
        let target = &mut s.debug_view.inspect;
        target.address = address;
        target.offset = 0;
        target.loaded = None;
    });
}

pub(crate) fn request_inspect_load(offset: i64) {
    let target = inspect_target();
    if target.address.trim().is_empty() {
        return;
    }
    let loaded = (target.address, offset);
    state().update(|s| {
        let target = &mut s.debug_view.inspect;
        target.offset = offset;
        target.loaded = Some(loaded);
        target.request = target.request.wrapping_add(1);
    });
}

pub(crate) fn open_disassembly_at_frame(frame_id: i64) {
    let Some((session, address)) = read_debug(|s| {
        let frame = s.frames.iter().find(|f| f.id == frame_id)?;
        let address = frame
            .instruction_pointer
            .clone()
            .or_else(|| {
                s.frames
                    .iter()
                    .find(|f| Some(f.id) == s.selected_frame_id)
                    .and_then(|f| f.instruction_pointer.clone())
            })
            .unwrap_or_default();
        Some((s.session_id.clone(), address))
    })
    .flatten() else {
        return;
    };
    if inspection().pending {
        return;
    }
    dismiss_inspection();
    state().update(|s| {
        let view = &mut s.debug_view;
        view.inspect_tab = InspectTab::Assembly;
        view.inspect_session = Some(session);
        view.inspect.address = address.clone();
        view.inspect.offset = 0;
        view.inspect.loaded = Some((address, 0));
        view.inspect.request = view.inspect.request.wrapping_add(1);
    });
}

pub(crate) fn value_viewer() -> Option<ValueViewerState> {
    state().with(|s| s.debug_view.value_viewer.clone())
}

pub(crate) fn open_value_viewer(name: String, value: String, var_type: Option<String>) {
    state().update(|s| {
        s.debug_view.value_viewer = Some(ValueViewerState {
            name,
            value,
            var_type,
        });
    });
}

pub(crate) fn close_value_viewer() {
    state().update(|s| s.debug_view.value_viewer = None);
}

pub(crate) fn thread_dump() -> Option<ThreadDumpState> {
    state().with(|s| s.debug_view.thread_dump.clone())
}

pub(crate) fn thread_dump_open() -> bool {
    state().with(|s| s.debug_view.thread_dump.as_ref().is_some_and(|d| d.open))
}

fn snapshot_thread_stacks(snap: &DebugSessionSnapshot) -> Vec<ThreadStack> {
    let mut threads = snap.threads.clone();
    if threads.is_empty() {
        threads.push(DebugThread {
            id: snap.active_thread_id.unwrap_or(0),
            name: format!(
                "{} {}",
                nsh_core::t!("debugger.thread"),
                snap.active_thread_id.unwrap_or(0)
            ),
        });
    }
    let synthetic = snap.threads.is_empty();
    threads
        .into_iter()
        .map(|thread| {
            let frames = if synthetic || Some(thread.id) == snap.active_thread_id {
                snap.frames.clone()
            } else {
                Vec::new()
            };
            ThreadStack { thread, frames }
        })
        .collect()
}

pub(crate) fn open_thread_dump() {
    let Some(snap) = read_debug(Clone::clone) else {
        return;
    };
    if !matches!(snap.status, DebugSessionStatus::Paused { .. }) {
        return;
    }
    let fallback = snapshot_thread_stacks(&snap);
    let text = format_thread_dump(&fallback);
    let session = snap.session_id.clone();
    let revision = snap.revision;
    let generation = state().with(|s| {
        s.debug_view
            .thread_dump
            .as_ref()
            .map_or(0, |d| d.generation)
            .wrapping_add(1)
    });
    state().update(|s| {
        s.debug_view.thread_dump = Some(ThreadDumpState {
            open: true,
            busy: true,
            error: String::new(),
            session: session.clone(),
            revision,
            threads: fallback,
            text,
            generation,
        });
    });
    let dap = app_services().dap;
    crate::plugins::background_task(
        move |_| {
            dap.thread_stacks(&session, revision)
                .map_err(|e| e.to_string())
        },
        move |result| {
            state().update(|s| {
                let Some(dump) = s.debug_view.thread_dump.as_mut() else {
                    return;
                };
                if !dump.open || dump.generation != generation {
                    return;
                }
                dump.busy = false;
                match result {
                    Ok(list) => {
                        let threads = list
                            .into_iter()
                            .map(|(thread, frames)| ThreadStack { thread, frames })
                            .collect::<Vec<_>>();
                        dump.text = format_thread_dump(&threads);
                        dump.threads = threads;
                        dump.error.clear();
                    }
                    Err(error) => dump.error = error,
                }
            });
        },
    );
}

pub(crate) fn close_thread_dump() {
    state().update(|s| s.debug_view.thread_dump = None);
}

pub(crate) fn copy_thread_dump() {
    if let Some(dump) = thread_dump() {
        crate::store::copy_text_to_clipboard("Thread dump", dump.text);
    }
}

pub(crate) fn analyze_thread_dump() {
    let Some(dump) = thread_dump() else {
        return;
    };
    if dump.text.trim().is_empty() {
        return;
    }
    close_thread_dump();
    state().update(|s| {
        if !s.tool_visible(BottomTab::HiLog) {
            s.open_tool(BottomTab::HiLog);
        }
    });
    crate::panels::faultlog::open_thread_dump(dump.text);
}

pub(crate) fn jump_to_thread_dump_frame(thread_id: i64, frame_id: i64) {
    let Some(dump) = thread_dump() else {
        return;
    };
    let Some(frame) = dump
        .threads
        .iter()
        .find(|t| t.thread.id == thread_id)
        .and_then(|t| t.frames.iter().find(|f| f.id == frame_id))
        .cloned()
    else {
        return;
    };
    let Some(file) = frame.file.clone() else {
        return;
    };
    if frame.line == 0 {
        return;
    }
    let active = read_debug(|s| {
        s.session_id == dump.session
            && s.revision == dump.revision
            && s.active_thread_id == Some(thread_id)
            && s.frames
                .iter()
                .any(|f| f.id == frame.id && f.origin != FrameOrigin::Async)
    })
    .unwrap_or(false);
    close_thread_dump();
    if active {
        debug_select_frame(frame.id, Some(file), frame.line, frame.column);
    } else {
        crate::store::open_diagnostic_location(file, frame.line, frame.column);
    }
}

pub(crate) fn selected_frame_location() -> Option<(PathBuf, u32, u32)> {
    read_debug(|s| {
        let frame = s
            .frames
            .iter()
            .find(|f| Some(f.id) == s.selected_frame_id)?;
        let file = frame.file.clone()?;
        (frame.line > 0).then_some((file, frame.line, frame.column.max(1)))
    })
    .flatten()
}

pub(crate) fn jump_to_debug_source(location: Option<(PathBuf, u32, u32)>) -> bool {
    let Some((file, line, column)) = location.or_else(selected_frame_location) else {
        set_status_custom(nsh_core::t!("debugger.no_source"));
        return false;
    };
    crate::store::open_diagnostic_location(file, line, column);
    true
}

pub(crate) fn jump_to_debug_type_source(location: Option<(PathBuf, u32, u32)>) {
    let Some((file, line, column)) = location.or_else(selected_frame_location) else {
        set_status_custom(nsh_core::t!("debugger.no_source"));
        return;
    };
    let pos = TextPosition {
        line: line.saturating_sub(1),
        column: column.saturating_sub(1),
    };
    let lsp = app_services().lsp;
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| {
            let text = project
                .read_project_file(&file)
                .map_err(|e| e.to_string())?;
            lsp.goto_type_definition(&file, &text, pos)
                .map_err(|e| e.to_string())
        },
        move |result| match result {
            Ok(sites) if !sites.is_empty() => {
                let site = &sites[0];
                let start = site.location.range.start;
                crate::store::open_diagnostic_location(
                    site.location.file.clone(),
                    start.line.saturating_add(1),
                    start.column.saturating_add(1),
                );
            }
            Ok(_) => set_status_custom(nsh_core::t!("status.goto_def_not_found")),
            Err(error) => report_error(error),
        },
    );
}

pub(crate) fn compare_value_with_clipboard(name: String, value: String) {
    crate::editor::compare::compare_value_with_clipboard(name, value);
}

fn is_string_type(var_type: Option<&str>) -> bool {
    matches!(var_type, Some("string" | "String" | "std::string"))
}

fn parse_integer(text: &str) -> Option<i128> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let value = if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        i128::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        i128::from_str_radix(bin, 2).ok()?
    } else if let Some(oct) = rest.strip_prefix("0o").or_else(|| rest.strip_prefix("0O")) {
        i128::from_str_radix(oct, 8).ok()?
    } else {
        rest.parse::<i128>().ok()?
    };
    Some(if negative { -value } else { value })
}

fn integer_format(value: i128, mode: ValueViewMode) -> String {
    let (sign, magnitude) = if value < 0 {
        ("-", value.unsigned_abs())
    } else {
        ("", value.unsigned_abs())
    };
    match mode {
        ValueViewMode::Default | ValueViewMode::Decimal => value.to_string(),
        ValueViewMode::Hex => format!("{sign}0x{magnitude:x}"),
        ValueViewMode::Binary => format!("{sign}0b{magnitude:b}"),
        ValueViewMode::String => value.to_string(),
    }
}

pub(crate) fn format_value(
    value: &str,
    var_type: Option<&str>,
    display: VariableDisplayOptions,
    mode: ValueViewMode,
) -> String {
    let mut result = value.to_owned();
    match mode {
        ValueViewMode::Default => {
            if display.hex
                && !is_string_type(var_type)
                && let Some(number) = parse_integer(&result)
            {
                result = integer_format(number, ValueViewMode::Hex);
            }
        }
        ValueViewMode::Hex | ValueViewMode::Decimal | ValueViewMode::Binary => {
            if let Some(number) = parse_integer(&result) {
                result = integer_format(number, mode);
            }
        }
        ValueViewMode::String => {
            if let Ok(unquoted) = serde_json::from_str::<String>(&result) {
                result = unquoted;
            } else if result.len() >= 2 && result.starts_with('\'') && result.ends_with('\'') {
                result = result[1..result.len() - 1].to_owned();
            }
        }
    }
    if display.types
        && let Some(ty) = var_type
    {
        result = format!("{{{ty}}} {result}");
    }
    result
}

pub(crate) fn hex_dump(bytes: &[u8]) -> String {
    bytes
        .chunks(16)
        .enumerate()
        .map(|(row, chunk)| {
            let offset = row * 16;
            let hex = chunk
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            let ascii = chunk
                .iter()
                .map(|&b| {
                    if b.is_ascii_graphic() || b == b' ' {
                        b as char
                    } else {
                        '.'
                    }
                })
                .collect::<String>();
            format!("{offset:08X}  {hex:<47}  {ascii}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn format_thread_dump(threads: &[ThreadStack]) -> String {
    let mut out = String::new();
    for (index, entry) in threads.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "Thread {} \"{}\"\n",
            entry.thread.id, entry.thread.name
        ));
        if entry.frames.is_empty() {
            out.push_str("    <no stack frames>\n");
        }
        for (i, frame) in entry.frames.iter().enumerate() {
            let location = frame
                .file
                .as_ref()
                .map(|file| format!("{}:{}:{}", file.display(), frame.line, frame.column))
                .unwrap_or_else(|| "<unknown>".to_owned());
            let module = frame
                .module
                .as_ref()
                .map(|module| format!(" [{module}]"))
                .unwrap_or_default();
            out.push_str(&format!(
                "    #{i:<2} {} ({location}){module}\n",
                frame.name
            ));
        }
    }
    out
}

pub(crate) fn is_library_frame(frame: &DebugStackFrame) -> bool {
    if frame.origin != FrameOrigin::Native {
        return false;
    }
    if let Some(module) = &frame.module {
        let lower = module.to_ascii_lowercase();
        if lower.contains(".so")
            || lower.contains(".dylib")
            || lower.contains(".dll")
            || lower.ends_with("framework")
        {
            return true;
        }
    }
    match &frame.file {
        None => true,
        Some(path) => {
            let text = path.to_string_lossy();
            text.starts_with("/system/")
                || text.starts_with("/usr/")
                || text.starts_with("/lib/")
                || text.starts_with("/vendor/")
        }
    }
}

pub(crate) fn frame_visible(
    snapshot: &DebugSessionSnapshot,
    view: &ViewState,
    frame: &DebugStackFrame,
) -> bool {
    if !view.show_arkts_stack_frame
        && snapshot.backend == DebugBackendKind::LldbDap
        && frame.origin == FrameOrigin::ArkTs
    {
        return false;
    }
    if view.hide_library_frames && is_library_frame(frame) {
        return false;
    }
    true
}

pub(crate) fn visible_frames(snapshot: &DebugSessionSnapshot) -> Vec<DebugStackFrame> {
    let view = state().with(|s| s.debug_view.clone());
    snapshot
        .frames
        .iter()
        .filter(|frame| frame_visible(snapshot, &view, frame))
        .cloned()
        .collect()
}

fn frame_location(frame: &DebugStackFrame) -> String {
    frame
        .file
        .as_ref()
        .map(|file| format!("{}:{}:{}", file.display(), frame.line, frame.column))
        .unwrap_or_else(|| "<unknown>".to_owned())
}

pub(crate) fn copy_stack() {
    let Some(snapshot) = read_debug(Clone::clone) else {
        return;
    };
    let frames = visible_frames(&snapshot);
    let thread = snapshot
        .threads
        .iter()
        .find(|t| Some(t.id) == snapshot.active_thread_id)
        .map(|t| t.name.clone())
        .unwrap_or_else(|| nsh_core::t!("debugger.thread").to_string());
    let mut text = format!("Thread \"{thread}\"\n");
    if frames.is_empty() {
        text.push_str(&format!("    {}\n", nsh_core::t!("debugger.no_frames")));
    }
    for frame in frames {
        text.push_str(&format!(
            "    at {} ({})\n",
            frame.name,
            frame_location(&frame)
        ));
    }
    crate::store::copy_text_to_clipboard("Stack", text);
}

/// Format a value by itself (without the row's `{type}` prefix) for Copy Value.
pub(crate) fn copy_value_text(
    var: &DebugVariable,
    display: VariableDisplayOptions,
    mode: ValueViewMode,
) -> String {
    let mut display = display;
    display.types = false;
    format_value(&var.value, var.var_type.as_deref(), display, mode)
}

pub(crate) fn format_row_value(
    variable: &DebugVariable,
    display: VariableDisplayOptions,
    mode: ValueViewMode,
) -> String {
    format_value(&variable.value, variable.var_type.as_deref(), display, mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(value: &str, var_type: Option<&str>) -> DebugVariable {
        DebugVariable {
            memory_reference: None,
            name: "value".into(),
            value: value.into(),
            var_type: var_type.map(str::to_owned),
            variables_reference: 0,
        }
    }

    #[test]
    fn view_as_formats_integers_strings_and_keeps_non_numbers() {
        let var = variable("42", Some("int"));
        let display = VariableDisplayOptions::default();
        assert_eq!(
            format_row_value(&var, display, ValueViewMode::Default),
            "{int} 42"
        );
        assert_eq!(
            format_row_value(&var, display, ValueViewMode::Hex),
            "{int} 0x2a"
        );
        assert_eq!(
            format_row_value(&var, display, ValueViewMode::Decimal),
            "{int} 42"
        );
        assert_eq!(
            format_row_value(&var, display, ValueViewMode::Binary),
            "{int} 0b101010"
        );
        assert_eq!(
            format_row_value(&variable("-16", Some("int")), display, ValueViewMode::Hex),
            "{int} -0x10"
        );
        assert_eq!(
            format_row_value(
                &variable("\"hello\"", Some("string")),
                display,
                ValueViewMode::String
            ),
            "{string} hello"
        );
        assert_eq!(
            format_row_value(&variable("ptr", Some("void*")), display, ValueViewMode::Hex),
            "{void*} ptr"
        );
    }

    #[test]
    fn hex_dump_and_thread_dump_preserve_every_row() {
        assert_eq!(
            hex_dump(b"Hi"),
            "00000000  48 69                                            Hi"
        );
        let threads = vec![
            ThreadStack {
                thread: DebugThread {
                    id: 7,
                    name: "main".into(),
                },
                frames: vec![DebugStackFrame {
                    origin: FrameOrigin::Native,
                    instruction_pointer: Some("0x4000".into()),
                    module: Some("core".into()),
                    can_restart: true,
                    id: 1,
                    name: "run".into(),
                    file: Some("src/main.rs".into()),
                    line: 12,
                    column: 3,
                }],
            },
            ThreadStack {
                thread: DebugThread {
                    id: 8,
                    name: "worker".into(),
                },
                frames: Vec::new(),
            },
        ];
        let dump = format_thread_dump(&threads);
        assert!(dump.contains("Thread 7 \"main\""));
        assert!(dump.contains("#0  run (src/main.rs:12:3) [core]"));
        assert!(dump.contains("Thread 8 \"worker\""));
        assert!(dump.contains("<no stack frames>"));
    }

    #[test]
    fn library_and_arkts_frame_filters_only_apply_in_native_stacks() {
        let native = DebugSessionSnapshot {
            backend: DebugBackendKind::LldbDap,
            ..Default::default()
        };
        let mut view = ViewState::default();
        let ark = DebugStackFrame {
            origin: FrameOrigin::ArkTs,
            instruction_pointer: None,
            module: None,
            can_restart: false,
            id: 1,
            name: "ark".into(),
            file: Some("a.ets".into()),
            line: 1,
            column: 1,
        };
        let lib = DebugStackFrame {
            origin: FrameOrigin::Native,
            instruction_pointer: None,
            module: Some("libc.so".into()),
            can_restart: false,
            id: 2,
            name: "abort".into(),
            file: None,
            line: 0,
            column: 0,
        };
        assert!(!frame_visible(&native, &view, &ark));
        view.show_arkts_stack_frame = true;
        assert!(frame_visible(&native, &view, &ark));
        assert!(!view.hide_library_frames);
        assert!(frame_visible(&native, &view, &lib));
        view.hide_library_frames = true;
        assert!(!frame_visible(&native, &view, &lib));
        let ark_only = DebugSessionSnapshot {
            backend: DebugBackendKind::ArktsDap,
            ..Default::default()
        };
        assert!(frame_visible(&ark_only, &ViewState::default(), &ark));
    }
}
