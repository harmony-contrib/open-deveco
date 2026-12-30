//! A tool keeps its identity when it moves. Its origin determines which
//! commands operate on it, its slot determines which other tool it replaces.
use super::editor::CompactPane;
use super::*;
use crate::icons::Lucide;
pub(crate) use open_deveco_core::{DockMode as Mode, DockSlot as Slot};
use open_deveco_core::{ToolPlacement, WorkspaceDock};

/// Workspace metrics used to keep keyboard and menu resizing inside the same
/// bounds as the splitter layout.
pub(crate) const EDITOR_MIN: f32 = 260.;
pub(crate) const LEFT_MIN: f32 = 210.;
pub(crate) const RIGHT_MIN: f32 = 220.;
/// Below this main-row width the splitter layout keeps compact panes and does
/// not persist side-panel sizes.
pub(crate) const WORKSPACE_COMPACT_WIDTH: f32 = 710.;
/// One stretch step, matching the tool window's horizontal and vertical
/// character-based scroll increments.
pub(crate) const RESIZE_STEP: f32 = 48.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Viewport {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeDirection {
    Left,
    Right,
    Up,
    Down,
}

impl ResizeDirection {
    pub(crate) const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub(crate) fn is_horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub(crate) fn action_key(self) -> &'static str {
        match self {
            Self::Left => "window.resize_left",
            Self::Right => "window.resize_right",
            Self::Up => "window.resize_up",
            Self::Down => "window.resize_down",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DockEdge {
    Left,
    Right,
    Bottom,
}

impl DockEdge {
    pub(crate) fn from_slot(slot: Slot) -> Self {
        match slot {
            Slot::LeftTop | Slot::LeftBottom => Self::Left,
            Slot::RightTop | Slot::RightBottom => Self::Right,
            Slot::BottomLeft | Slot::BottomRight => Self::Bottom,
        }
    }
}

pub(crate) const LOCATIONS: [(Slot, &str); 6] = [
    (Slot::LeftTop, "dock.left_top"),
    (Slot::LeftBottom, "dock.left_bottom"),
    (Slot::BottomLeft, "dock.bottom_left"),
    (Slot::BottomRight, "dock.bottom_right"),
    (Slot::RightBottom, "dock.right_bottom"),
    (Slot::RightTop, "dock.right_top"),
];

pub(crate) fn move_to_action_key(slot: Slot) -> &'static str {
    match slot {
        Slot::LeftTop => "window.move_to_left_top",
        Slot::LeftBottom => "window.move_to_left_bottom",
        Slot::BottomLeft => "window.move_to_bottom_left",
        Slot::BottomRight => "window.move_to_bottom_right",
        Slot::RightBottom => "window.move_to_right_bottom",
        Slot::RightTop => "window.move_to_right_top",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaximizeAvailability {
    Enabled,
    /// Detached (`Mode::Float` or `Mode::Window`) has no workspace dock region.
    Detached,
    /// No active or contextual dock tool is available.
    Inactive,
}

impl MaximizeAvailability {
    pub(crate) fn enabled(self) -> bool {
        self == Self::Enabled
    }

    pub(crate) fn reason_key(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::Detached => Some("window.maximize_unavailable_detached"),
            Self::Inactive => Some("window.resize_unavailable_inactive"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeAvailability {
    Enabled,
    Inactive,
    Floating,
    WrongEdge,
    InsufficientSpace,
}

impl ResizeAvailability {
    pub(crate) fn enabled(self) -> bool {
        self == Self::Enabled
    }

    pub(crate) fn detail_key(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::Inactive => Some("window.resize_unavailable_inactive"),
            Self::Floating => Some("window.resize_unavailable_floating"),
            Self::WrongEdge => Some("window.resize_unavailable_edge"),
            Self::InsufficientSpace => Some("window.resize_unavailable_space"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResizeState {
    pub left: ResizeAvailability,
    pub right: ResizeAvailability,
    pub up: ResizeAvailability,
    pub down: ResizeAvailability,
}

impl ResizeState {
    const fn uniform(availability: ResizeAvailability) -> Self {
        Self {
            left: availability,
            right: availability,
            up: availability,
            down: availability,
        }
    }

    pub(crate) fn get(self, direction: ResizeDirection) -> ResizeAvailability {
        match direction {
            ResizeDirection::Left => self.left,
            ResizeDirection::Right => self.right,
            ResizeDirection::Up => self.up,
            ResizeDirection::Down => self.down,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SizeBounds {
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct PluginToolId(u32);

struct PluginToolTable {
    by_id: std::collections::HashMap<String, PluginToolId>,
    entries: Vec<(&'static str, &'static str)>,
}

impl PluginToolTable {
    fn new() -> Self {
        Self {
            by_id: std::collections::HashMap::new(),
            entries: Vec::new(),
        }
    }
}

fn plugin_tool_table() -> &'static std::sync::Mutex<PluginToolTable> {
    static TABLE: std::sync::OnceLock<std::sync::Mutex<PluginToolTable>> =
        std::sync::OnceLock::new();
    TABLE.get_or_init(|| std::sync::Mutex::new(PluginToolTable::new()))
}

impl PluginToolId {
    pub(crate) fn intern(id: &str) -> Self {
        let mut guard = plugin_tool_table().lock().unwrap();
        if let Some(&existing) = guard.by_id.get(id) {
            return existing;
        }
        let key: &'static str = Box::leak(format!("plugin:{id}").into_boxed_str());
        let raw_id: &'static str = Box::leak(id.to_owned().into_boxed_str());
        let handle = Self(guard.entries.len() as u32);
        guard.entries.push((key, raw_id));
        guard.by_id.insert(id.to_owned(), handle);
        handle
    }

    pub(crate) fn key(self) -> &'static str {
        let guard = plugin_tool_table().lock().unwrap();
        guard.entries[self.0 as usize].0
    }

    pub(crate) fn id(self) -> &'static str {
        let guard = plugin_tool_table().lock().unwrap();
        guard.entries[self.0 as usize].1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Left(LeftToolTab),
    Bottom(BottomTab),
    Right(RightPanelTab),
    Ohpm,
    Plugin(PluginToolId),
}

macro_rules! dock_tool {
    ($tab:ty, $variant:ident) => {
        impl From<$tab> for Tool {
            fn from(t: $tab) -> Tool {
                Tool::$variant(t)
            }
        }
        impl $tab {
            pub(crate) fn visible(self) -> bool {
                Tool::from(self).visible()
            }
        }
    };
}
dock_tool!(LeftToolTab, Left);
dock_tool!(BottomTab, Bottom);
dock_tool!(RightPanelTab, Right);

/// Payload carried by a stripe tool button while the user drags it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DockDrag(pub Tool);

pub(crate) fn dragged_tool(value: &DragValue) -> Option<Tool> {
    value.downcast_ref::<DockDrag>().map(|drag| drag.0)
}

fn ensure_order(order: &mut Vec<String>) {
    for tool in tools() {
        if !order.iter().any(|key| key == tool.key()) {
            order.push(tool.key().to_owned());
        }
    }
}

pub(crate) fn builtin_tools() -> impl Iterator<Item = Tool> {
    use BottomTab as B;
    use RightPanelTab as R;
    LeftToolTab::ALL
        .into_iter()
        .map(Tool::Left)
        .chain(
            [
                B::Reports,
                B::ApiChange,
                B::MigrateAssistant,
                B::References,
                B::Tests,
                B::Todo,
                B::Find,
                B::Inspector,
                B::UiGeneration,
                B::Operation,
                B::Requestor,
                B::HiLog,
                B::PreviewerLog,
                B::Profiler,
                B::Debug,
                B::Run,
                B::BuildOutput,
                B::Terminal,
                B::CodeLinter,
                B::CodeScanner,
                B::Problems,
                B::Git,
                B::Services,
            ]
            .into_iter()
            .map(Tool::Bottom),
        )
        .chain(
            [
                R::Notifications,
                R::Assistant,
                R::ApplicationAgent,
                R::QuickStart,
                R::Kits,
                R::DeviceFiles,
                R::Database,
                R::Hvigor,
                R::AppAnalyzer,
                R::Previewer,
                R::GraphicsProfiler,
                R::Simulator,
                R::Obfuscation,
                R::Hierarchy,
                R::IncludeHierarchy,
                R::ApiReference,
                R::Documentation,
            ]
            .into_iter()
            .map(Tool::Right),
        )
        .chain([
            Tool::Bottom(B::ScreenMirroring),
            Tool::Bottom(B::SimulatorProfiler),
        ])
        .chain(std::iter::once(Tool::Ohpm))
}

pub(crate) fn tools() -> impl Iterator<Item = Tool> {
    let plugins = crate::plugins::dock_tools::dockable_ids()
        .into_iter()
        .map(|id| Tool::Plugin(PluginToolId::intern(&id)))
        .collect::<Vec<_>>();
    builtin_tools().chain(plugins)
}

pub(crate) fn detached_plugin_tools() -> Vec<(Tool, Mode)> {
    state().with(|s| {
        s.dock
            .open
            .iter()
            .copied()
            .filter_map(|t| {
                t.plugin_id()?;
                let mode = s.dock.placement(t).mode;
                (!mode.is_docked() && s.tool_visible(t)).then_some((t, mode))
            })
            .collect()
    })
}

fn side(slot: Slot) -> Option<CompactPane> {
    match slot {
        Slot::LeftTop | Slot::LeftBottom => Some(CompactPane::Left),
        Slot::RightTop | Slot::RightBottom => Some(CompactPane::Right),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
struct ActiveTool(Option<Tool>);

#[derive(Clone, Copy, Default)]
struct FocusRequest {
    tool: Option<Tool>,
    seq: u64,
}

fn focus_request_signal() -> Signal<FocusRequest> {
    crate::projects::local::<FocusRequest>()
}

pub(crate) fn focus_request() -> Option<(Tool, u64)> {
    nsh_core::element::try_os()?;
    focus_request_signal()
        .get()
        .tool
        .map(|tool| (tool, focus_request_signal().get_untracked().seq))
}

pub(crate) fn clear_focus_request(seq: u64) {
    if nsh_core::element::try_os().is_none() {
        return;
    }
    let sig = focus_request_signal();
    if sig.with_untracked(|req| req.tool.is_some() && req.seq == seq) {
        sig.set(FocusRequest { tool: None, seq });
    }
}

fn request_ui_focus(tool: Tool) {
    match tool {
        Tool::Right(RightPanelTab::Notifications) => super::notices::request_focus(),
        Tool::Left(LeftToolTab::Bookmarks) => crate::panels::bookmarks::request_focus(),
        Tool::Left(LeftToolTab::Search) => crate::panels::search::focus_panel(),
        Tool::Right(RightPanelTab::ApiReference) => super::source::reference::request_focus(),
        #[cfg(feature = "terminal")]
        Tool::Bottom(BottomTab::Terminal) => super::terminal::request_focus(),
        _ => {}
    }
    if nsh_core::element::try_os().is_some() {
        focus_request_signal().update(|req| {
            req.tool = Some(tool);
            req.seq = req.seq.wrapping_add(1);
        });
    }
}

fn is_tool_available_in_focus_history(s: &IdeState, tool: Tool) -> bool {
    if s.dock.removed.contains(&tool) {
        return false;
    }
    match tool {
        Tool::Left(LeftToolTab::Git) => crate::plugins::vcs::commit_available(),
        Tool::Plugin(p) => crate::plugins::dock_tools::exists(p.id()),
        _ => true,
    }
}

fn record_tool_focus(tool: Tool) {
    if state().with_untracked(|s| {
        s.dock_focus_history.last() == Some(&tool) || !is_tool_available_in_focus_history(s, tool)
    }) {
        return;
    }
    state().update(|s| {
        if s.dock_focus_history.last() == Some(&tool)
            || !is_tool_available_in_focus_history(s, tool)
        {
            return;
        }
        s.dock_focus_history.retain(|t| *t != tool);
        s.dock_focus_history.push(tool);
    });
}

pub(crate) fn active_tool() -> Option<Tool> {
    crate::projects::local::<ActiveTool>()
        .with(|active| active.0)
        .filter(|tool| tool.visible())
}

pub(crate) fn set_active_tool(tool: Option<Tool>) {
    if nsh_core::element::try_os().is_some() {
        crate::projects::local::<ActiveTool>().set(ActiveTool(tool));
        if let Some(tool) = tool {
            record_tool_focus(tool);
        }
    }
}

pub(crate) fn clear_active_tool(tool: Tool) {
    if nsh_core::element::try_os().is_none() {
        return;
    }
    let active = crate::projects::local::<ActiveTool>();
    if active.with_untracked(|active| active.0 == Some(tool)) {
        active.set(ActiveTool(None));
    }
}

fn active_tool_untracked() -> Option<Tool> {
    nsh_core::element::try_os()?;
    crate::projects::local::<ActiveTool>().with_untracked(|active| active.0)
}

#[derive(Clone, Copy, Default)]
struct DockMounted(usize);

pub(crate) fn dock_mounted() -> bool {
    crate::projects::local::<DockMounted>().with(|count| count.0 > 0)
}

pub(crate) fn mount_dock_area() {
    let mounted = crate::projects::local::<DockMounted>();
    mounted.update(|count| count.0 = count.0.saturating_add(1));
    nsh_core::element::cleanup(move || {
        if untracked(|| mounted.try_get()).is_some() {
            mounted.update(|count| count.0 = count.0.saturating_sub(1));
        }
    });
}

pub(crate) fn sync_plugin_tools(active_ids: &[String]) {
    let active_keys: std::collections::HashSet<&'static str> = active_ids
        .iter()
        .map(|id| PluginToolId::intern(id).key())
        .collect();
    let mut cleared_active = false;
    state().update(|s| {
        let stale: Vec<Tool> = s
            .dock
            .open
            .iter()
            .copied()
            .filter(|t| t.plugin_id().is_some() && !active_keys.contains(t.key()))
            .collect();
        let active = active_tool_untracked();
        for tool in stale {
            s.hide_tool(tool);
            if active == Some(tool) {
                cleared_active = true;
            }
        }
        if let Some(snapshot) = &mut s.hidden_tools_snapshot
            && !snapshot.retain_available(|tool| {
                tool.plugin_id().is_none() || active_keys.contains(tool.key())
            })
        {
            s.hidden_tools_snapshot = None;
        }
        s.dock
            .recent
            .retain(|t| t.plugin_id().is_none() || active_keys.contains(t.key()));
        s.dock
            .removed
            .retain(|t| t.plugin_id().is_none() || active_keys.contains(t.key()));
        s.dock_focus_history
            .retain(|t| t.plugin_id().is_none() || active_keys.contains(t.key()));
        let mut still_pending = Vec::new();
        let pending_ids = std::mem::take(&mut s.dock.pending_plugin_open);
        for key in pending_ids {
            if active_keys.contains(key.as_str())
                && let Some(raw_id) = key.strip_prefix("plugin:")
            {
                let tool = Tool::Plugin(PluginToolId::intern(raw_id));
                s.open_tool(tool);
            } else if key.starts_with("plugin:") {
                still_pending.push(key);
            }
        }
        s.dock.pending_plugin_open = still_pending;
    });
    if cleared_active {
        set_active_tool(None);
    }
}

pub(crate) fn retire_plugin_tools() {
    if active_tool_untracked().is_some_and(|t| t.plugin_id().is_some()) {
        set_active_tool(None);
    }
    state().update(|s| {
        let open_plugins: Vec<Tool> = s
            .dock
            .open
            .iter()
            .copied()
            .filter(|t| t.plugin_id().is_some())
            .collect();
        for tool in open_plugins {
            s.hide_tool(tool);
        }
        s.dock.recent.retain(|t| t.plugin_id().is_none());
        s.dock.removed.retain(|t| t.plugin_id().is_none());
        s.dock_focus_history.retain(|t| t.plugin_id().is_none());
        s.dock.pending_plugin_open.clear();
        if s.maximized_tool.is_some_and(|t| t.plugin_id().is_some()) {
            s.maximized_tool = None;
        }
        if let Some(snapshot) = &mut s.hidden_tools_snapshot
            && !snapshot.retain_available(|tool| tool.plugin_id().is_none())
        {
            s.hidden_tools_snapshot = None;
        }
    });
}

pub(crate) fn tool_by_key(key: &str) -> Option<Tool> {
    tools().find(|tool| tool.key() == key)
}

/// Tool windows whose content tabs can collapse into one grouped selector.
pub(crate) fn supports_grouped_tabs(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Bottom(
            BottomTab::BuildOutput | BottomTab::Terminal | BottomTab::Run | BottomTab::Debug
        )
    )
}

fn terminal_tab_count() -> usize {
    #[cfg(feature = "terminal")]
    {
        crate::store::terminal::tabs().len()
    }
    #[cfg(not(feature = "terminal"))]
    {
        0
    }
}

fn tab_count(tool: Tool) -> usize {
    match tool {
        Tool::Bottom(BottomTab::BuildOutput) => crate::store::build_output::tab_count(),
        Tool::Bottom(BottomTab::Terminal) => terminal_tab_count(),
        Tool::Bottom(BottomTab::Run) => crate::store::run_output::tabs().len(),
        Tool::Bottom(BottomTab::Debug) => crate::store::debug_sessions::tabs().len(),
        _ => 0,
    }
}

pub(crate) fn tabs_grouped(tool: Tool) -> bool {
    supports_grouped_tabs(tool) && state().with(|s| s.dock.grouped_tabs.contains(tool.key()))
}

pub(crate) fn can_group_tabs(tool: Tool) -> bool {
    supports_grouped_tabs(tool) && tab_count(tool) > 1
}

pub(crate) fn set_tabs_grouped(tool: Tool, grouped: bool) {
    if !supports_grouped_tabs(tool) || (grouped && !can_group_tabs(tool)) {
        return;
    }
    state().update(|s| {
        if grouped {
            s.dock.grouped_tabs.insert(tool.key().to_owned());
        } else {
            s.dock.grouped_tabs.remove(tool.key());
        }
    });
}

pub(crate) fn toggle_tabs_grouped(tool: Tool) {
    set_tabs_grouped(tool, !tabs_grouped(tool));
}

pub(crate) fn can_group_active_tabs() -> bool {
    active_tool().is_some_and(can_group_tabs)
}

pub(crate) fn toggle_active_tabs_grouped() {
    if let Some(tool) = active_tool().filter(|&tool| can_group_tabs(tool)) {
        set_tabs_grouped(tool, !tabs_grouped(tool));
    }
}

pub(crate) fn can_select_active_tabs() -> bool {
    active_tool().is_some_and(|tool| tabs_for(tool).len() > 1)
}

pub(crate) fn select_next_active_tab() {
    select_active_tab(1);
}

pub(crate) fn select_previous_active_tab() {
    select_active_tab(-1);
}

/// Why closing a tool window tab needs an explicit confirmation first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabRisk {
    Build,
    #[cfg_attr(not(feature = "terminal"), allow(dead_code))]
    Terminal,
    Session,
    /// Reserved for plugin tool window form drafts once panels are dockable.
    #[allow(dead_code)]
    Draft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolTab {
    pub key: String,
    pub label: String,
    pub selected: bool,
    pub closable: bool,
    pub risk: Option<TabRisk>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseAction {
    Active,
    Others,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuState {
    pub active: Option<Tool>,
    pub has_visible_side: bool,
    pub has_visible_tools: bool,
    pub can_restore_all: bool,
    pub can_jump_last: bool,
    pub mode: Option<Mode>,
    pub slot: Option<Slot>,
    pub resize: ResizeState,
    pub maximize: MaximizeAvailability,
    pub maximized: bool,
    pub can_group: bool,
    pub grouped: bool,
    pub can_close_active: bool,
    pub can_close_other: bool,
    pub can_close_all: bool,
    pub can_select_tabs: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingCloseView {
    pub tool: Tool,
    pub action: CloseAction,
    pub tabs: Vec<ToolTab>,
}

#[derive(Clone)]
struct PendingTabClose {
    tool: Tool,
    action: CloseAction,
    tabs: Vec<ToolTab>,
    origin: crate::controls::viewport::InputFocus,
}

#[derive(Clone, Default)]
struct PendingClose(Option<PendingTabClose>);

fn pending() -> Signal<PendingClose> {
    crate::projects::local()
}

pub(crate) fn close_confirm_open() -> bool {
    pending().with(|pending| pending.0.is_some())
}

pub(crate) fn close_confirm_in_workspace() -> bool {
    pending().with(|pending| {
        pending
            .0
            .as_ref()
            .is_some_and(|pending| pending.tool.mode().is_docked())
    })
}

pub(crate) fn close_confirm_for_detached(tool: Tool) -> bool {
    pending().with(|pending| {
        pending
            .0
            .as_ref()
            .is_some_and(|pending| pending.tool == tool && !pending.tool.mode().is_docked())
    })
}

pub(crate) fn pending_close() -> Option<PendingCloseView> {
    pending().with(|pending| {
        pending.0.as_ref().map(|pending| PendingCloseView {
            tool: pending.tool,
            action: pending.action,
            tabs: pending.tabs.clone(),
        })
    })
}

fn hilog_label(id: u64, device: Option<String>) -> String {
    let name = nsh_core::t!("tabs.hilog").to_string();
    match device {
        Some(value) if id != 1 => format!("{name} {id} · {value}"),
        Some(value) => format!("{name} · {value}"),
        None if id != 1 => format!("{name} {id}"),
        None => name,
    }
}

fn tabs_for(tool: Tool) -> Vec<ToolTab> {
    match tool {
        Tool::Bottom(BottomTab::BuildOutput) => {
            let analysis_visible = analysis::visible();
            let sync_open = build_output::opened(build_output::Page::Sync);
            let mut tabs = Vec::new();
            for (page, key, label_key) in [
                (build_output::Page::Sync, "sync", "toolbar.sync"),
                (build_output::Page::Build, "build", "analysis.output"),
                (
                    build_output::Page::Tools,
                    "tools",
                    "settings_categories.external_tools",
                ),
            ] {
                if !build_output::opened(page) {
                    continue;
                }
                let running = build_output::summary(page).status == build_output::Status::Running;
                let base_closable = page != build_output::Page::Build || sync_open;
                tabs.push(ToolTab {
                    key: key.into(),
                    label: nsh_core::t!(label_key).to_string(),
                    selected: !analysis_visible && build_output::selected() == page,
                    closable: base_closable,
                    risk: (base_closable && running).then_some(TabRisk::Build),
                });
            }
            if analysis::opened() {
                tabs.push(ToolTab {
                    key: "analysis".into(),
                    label: nsh_core::t!("analysis.build").to_string(),
                    selected: analysis_visible,
                    closable: true,
                    risk: None,
                });
            }
            tabs
        }
        Tool::Bottom(BottomTab::Terminal) => {
            #[cfg(feature = "terminal")]
            {
                let active = terminal::active();
                terminal::tabs()
                    .into_iter()
                    .map(|tab| ToolTab {
                        key: tab.id.to_string(),
                        label: terminal::label(tab.id),
                        selected: active == Some(tab.id),
                        closable: true,
                        risk: Some(TabRisk::Terminal),
                    })
                    .collect()
            }
            #[cfg(not(feature = "terminal"))]
            {
                Vec::new()
            }
        }
        Tool::Bottom(BottomTab::Run) => {
            let active = run_output::selected();
            run_output::tabs()
                .into_iter()
                .map(|id| {
                    let closeable = !run_output::pinned(id);
                    ToolTab {
                        key: id.to_string(),
                        label: run_output::label(id).to_string(),
                        selected: active == Some(id),
                        closable: closeable,
                        risk: (closeable && run_output::needs_confirmation(id))
                            .then_some(TabRisk::Session),
                    }
                })
                .collect()
        }
        Tool::Bottom(BottomTab::Debug) => {
            let active = debug_sessions::selected();
            debug_sessions::tabs()
                .into_iter()
                .map(|id| {
                    let closeable = !debug_sessions::pinned(id);
                    ToolTab {
                        key: id.to_string(),
                        label: debug_sessions::label(id).to_string(),
                        selected: active == Some(id),
                        closable: closeable,
                        risk: (closeable && debug_sessions::live(id)).then_some(TabRisk::Session),
                    }
                })
                .collect()
        }
        Tool::Bottom(BottomTab::HiLog) => {
            let active = hilog::selected();
            let entries = hilog::tabs();
            let count = entries.len();
            entries
                .into_iter()
                .map(|(id, device, _)| {
                    let closable = count > 1 || device.is_some();
                    ToolTab {
                        key: id.to_string(),
                        label: hilog_label(id, device),
                        selected: active == id,
                        closable,
                        risk: None,
                    }
                })
                .collect()
        }
        Tool::Plugin(p) => {
            let dirty = crate::plugins::dock_tools::has_dirty_draft(p.id());
            crate::plugins::dock_tools::tabs(p.id())
                .into_iter()
                .map(|(key, label, selected)| ToolTab {
                    key,
                    label,
                    selected,
                    closable: false,
                    risk: dirty.then_some(TabRisk::Draft),
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

pub(crate) fn can_close_active_tab() -> bool {
    active_tool().is_some_and(|tool| {
        tabs_for(tool)
            .into_iter()
            .any(|tab| tab.selected && tab.closable)
    })
}

pub(crate) fn can_close_other_tabs() -> bool {
    active_tool().is_some_and(|tool| {
        tabs_for(tool)
            .into_iter()
            .any(|tab| !tab.selected && tab.closable)
    })
}

pub(crate) fn can_close_all_tabs() -> bool {
    active_tool().is_some_and(|tool| tabs_for(tool).into_iter().any(|tab| tab.closable))
}

pub(crate) fn menu_state() -> MenuState {
    let active = active_tool();
    let non_df_active =
        if nsh_core::prelude::try_global::<()>().is_some() && super::distraction_free_layout() {
            None
        } else {
            active
        };
    let tabs = active.map(tabs_for).unwrap_or_default();
    MenuState {
        active,
        has_visible_side: has_visible_side_tools(),
        has_visible_tools: has_visible_tools(),
        can_restore_all: can_restore_all_tools(),
        can_jump_last: can_jump_to_last_tool(),
        mode: active.map(Tool::mode),
        slot: non_df_active.map(Tool::slot),
        resize: resize_state(),
        maximize: maximize_availability_for(active),
        maximized: active.is_some_and(is_tool_maximized),
        can_group: active.is_some_and(can_group_tabs),
        grouped: active.is_some_and(tabs_grouped),
        can_close_active: tabs.iter().any(|tab| tab.selected && tab.closable),
        can_close_other: tabs.iter().any(|tab| !tab.selected && tab.closable),
        can_close_all: tabs.iter().any(|tab| tab.closable),
        can_select_tabs: tabs.len() > 1,
    }
}

fn next_tab_index(current: Option<usize>, count: usize, offset: isize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match current {
        Some(index) if index < count => {
            (index as isize + offset).rem_euclid(count as isize) as usize
        }
        _ if offset >= 0 => 0,
        _ => count - 1,
    })
}

fn select_active_tab(offset: isize) {
    let Some(tool) = active_tool() else { return };
    let tabs = tabs_for(tool);
    if tabs.len() <= 1 {
        return;
    }
    let index = next_tab_index(tabs.iter().position(|tab| tab.selected), tabs.len(), offset);
    let Some(key) = index.and_then(|index| tabs.get(index).map(|tab| tab.key.clone())) else {
        return;
    };
    select_tab_now(tool, &key);
}

fn select_tab_now(tool: Tool, key: &str) {
    match tool {
        Tool::Bottom(BottomTab::BuildOutput) => match key {
            "analysis" => analysis::show(),
            "sync" => build_output::select(build_output::Page::Sync),
            "build" => build_output::select(build_output::Page::Build),
            "tools" => build_output::select(build_output::Page::Tools),
            _ => {}
        },
        Tool::Bottom(BottomTab::Terminal) =>
        {
            #[cfg(feature = "terminal")]
            if let Ok(id) = key.parse::<u64>() {
                terminal::select(id);
            }
        }
        Tool::Bottom(BottomTab::Run) => {
            if let Ok(id) = key.parse::<u64>() {
                run_output::select(id);
            }
        }
        Tool::Bottom(BottomTab::Debug) => {
            if let Ok(id) = key.parse::<u64>() {
                debug_sessions::select(id);
            }
        }
        Tool::Bottom(BottomTab::HiLog) => {
            if let Ok(id) = key.parse::<u64>() {
                hilog::select(id);
            }
        }
        Tool::Plugin(p) => {
            crate::plugins::dock_tools::select_tab(p.id(), key);
        }
        _ => {}
    }
}

fn close_tab_now(tool: Tool, key: &str) {
    match tool {
        Tool::Bottom(BottomTab::BuildOutput) => match key {
            "analysis" => analysis::hide(true),
            "sync" => build_output::force_close(build_output::Page::Sync),
            "build" => build_output::force_close(build_output::Page::Build),
            "tools" => build_output::force_close(build_output::Page::Tools),
            _ => {}
        },
        Tool::Bottom(BottomTab::Terminal) =>
        {
            #[cfg(feature = "terminal")]
            if let Ok(id) = key.parse::<u64>() {
                terminal::close(id);
            }
        }
        Tool::Bottom(BottomTab::Run) => {
            if let Ok(id) = key.parse::<u64>() {
                run_output::close_now(id);
            }
        }
        Tool::Bottom(BottomTab::Debug) => {
            if let Ok(id) = key.parse::<u64>() {
                debug_sessions::close_now(id);
            }
        }
        Tool::Bottom(BottomTab::HiLog) => {
            if let Ok(id) = key.parse::<u64>() {
                hilog::close(id);
            }
        }
        _ => {}
    }
}

fn close_tabs(tool: Tool, action: CloseAction, tabs: Vec<ToolTab>) {
    if tabs.is_empty() {
        return;
    }
    if tabs.iter().any(|tab| tab.risk.is_some()) {
        let origin = crate::controls::viewport::InputFocus::capture();
        pending().set(PendingClose(Some(PendingTabClose {
            tool,
            action,
            tabs,
            origin,
        })));
        return;
    }
    for tab in tabs {
        close_tab_now(tool, &tab.key);
    }
}

pub(crate) fn close_active_tab() {
    let Some(tool) = active_tool() else { return };
    let tabs: Vec<_> = tabs_for(tool)
        .into_iter()
        .filter(|tab| tab.selected && tab.closable)
        .collect();
    close_tabs(tool, CloseAction::Active, tabs);
}

pub(crate) fn close_other_tabs() {
    let Some(tool) = active_tool() else { return };
    let tabs: Vec<_> = tabs_for(tool)
        .into_iter()
        .filter(|tab| !tab.selected && tab.closable)
        .collect();
    close_tabs(tool, CloseAction::Others, tabs);
}

pub(crate) fn close_all_tabs() {
    let Some(tool) = active_tool() else { return };
    let tabs: Vec<_> = tabs_for(tool)
        .into_iter()
        .filter(|tab| tab.closable)
        .collect();
    close_tabs(tool, CloseAction::All, tabs);
}

pub(crate) fn can_hide_active_tool() -> bool {
    active_tool().is_some()
}

fn is_side_tool(s: &IdeState, tool: Tool) -> bool {
    s.dock.docked(tool).is_some_and(|slot| side(slot).is_some())
}

pub(crate) fn has_visible_side_tools() -> bool {
    !super::distraction_free_layout()
        && state().with(|s| {
            s.dock
                .open
                .iter()
                .copied()
                .any(|tool| is_side_tool(s, tool) && s.tool_visible(tool))
        })
}

pub(crate) fn can_hide_side_tools() -> bool {
    has_visible_side_tools()
}

pub(crate) fn has_visible_tools() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() || super::distraction_free_layout() {
        return false;
    }
    state().with(|s| s.dock.open.iter().copied().any(|tool| s.tool_visible(tool)))
}

pub(crate) fn can_restore_all_tools() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none()
        || super::distraction_free_layout()
        || has_visible_tools()
    {
        return false;
    }
    state().with(|s| {
        s.hidden_tools_snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.open.is_empty())
    })
}

pub(crate) fn can_hide_or_restore_all_tools() -> bool {
    has_visible_tools() || can_restore_all_tools()
}

pub(crate) fn last_focused_tool() -> Option<Tool> {
    if nsh_core::prelude::try_global::<()>().is_none() || super::distraction_free_layout() {
        return None;
    }
    state().with(|s| {
        s.dock_focus_history
            .iter()
            .rev()
            .copied()
            .find(|&tool| is_tool_available_in_focus_history(s, tool))
    })
}

pub(crate) fn can_jump_to_last_tool() -> bool {
    last_focused_tool().is_some()
}

pub(crate) fn jump_to_last_tool() {
    let Some(tool) = last_focused_tool() else {
        return;
    };
    if !tool.visible() {
        tool.toggle();
        if !tool.visible() {
            toggle(tool);
        }
    }
    if !tool.visible() {
        return;
    }
    set_active_tool(Some(tool));
    request_ui_focus(tool);
}

fn return_focus_to_editor() {
    crate::projects::after_render(|| {
        if !crate::modals::is_open() {
            crate::plugins::EditorTarget::active().focus_source();
        }
    });
}

pub(crate) fn hide_tool_and_focus_editor(tool: Tool) {
    if !tool.visible() {
        clear_active_tool(tool);
        return;
    }
    toggle(tool);
    set_active_tool(None);
    return_focus_to_editor();
}

pub(crate) fn hide_active_tool() {
    let Some(tool) = active_tool() else {
        return;
    };
    hide_tool_and_focus_editor(tool);
}

/// Collapse all currently open workspace-docked side tool windows across left
/// and right slots while keeping bottom and detached windows untouched.
pub(crate) fn hide_side_tools() {
    if !has_visible_side_tools() {
        return;
    }
    let to_hide: Vec<Tool> = state().with(|s| {
        s.dock
            .open
            .iter()
            .copied()
            .filter(|&tool| is_side_tool(s, tool))
            .collect()
    });
    if to_hide.is_empty() {
        return;
    }
    for &tool in &to_hide {
        prepare_hide_tool(tool);
    }
    let active = active_tool();
    let mut maximized_hidden = false;
    state().update(|s| {
        maximized_hidden = s.maximized_tool.is_some_and(|m| to_hide.contains(&m));
        for &tool in &to_hide {
            s.hide_tool(tool);
        }
    });
    for &tool in &to_hide {
        finish_hide_tool(tool);
    }
    if active.is_some_and(|tool| to_hide.contains(&tool)) || (active.is_none() && maximized_hidden)
    {
        set_active_tool(None);
        return_focus_to_editor();
    }
}

/// Snapshot and hide every open tool window in the current project while keeping
/// main chrome and background sessions intact, then return focus to the editor.
pub(crate) fn hide_all_tools() {
    if super::distraction_free_layout() {
        return;
    }
    let to_hide: Vec<Tool> = state().with(|s| {
        if s.dock.open.iter().copied().any(|tool| s.tool_visible(tool)) {
            s.dock.open.clone()
        } else {
            Vec::new()
        }
    });
    if to_hide.is_empty() {
        return;
    }
    let snapshot = state().with_untracked(|s| HiddenToolsSnapshot {
        placements: to_hide
            .iter()
            .copied()
            .map(|tool| (tool, s.dock.saved.tools.get(tool.key()).copied()))
            .collect(),
        open: to_hide.clone(),
        left_split: s.dock.saved.left_split,
        right_split: s.dock.saved.right_split,
        bottom_split: s.dock.saved.bottom_split,
        active_left_tab: s.active_left_tab,
        active_right_tab: s.active_right_tab,
        active_bottom_tab: s.active_bottom_tab,
        maximized_tool: s.maximized_tool,
        compact_pane: s.compact_pane,
    });
    for &tool in &to_hide {
        prepare_hide_tool(tool);
    }
    state().update(|s| {
        for &tool in &to_hide {
            s.hide_tool(tool);
        }
        s.hidden_tools_snapshot = Some(snapshot);
    });
    for &tool in &to_hide {
        finish_hide_tool(tool);
    }
    set_active_tool(None);
    return_focus_to_editor();
}

/// Restore the tool windows and dock layout last collapsed by `hide_all_tools`.
pub(crate) fn restore_all_tools() {
    if super::distraction_free_layout() || has_visible_tools() {
        return;
    }
    let mut snapshot = None;
    state().update(|s| {
        snapshot = s.hidden_tools_snapshot.take();
    });
    let Some(snapshot) = snapshot else {
        return;
    };
    if snapshot.open.is_empty() {
        return;
    }
    for &tool in &snapshot.open {
        prepare_open_tool(tool);
    }
    state().update(|s| {
        for (tool, placement) in snapshot.placements {
            match placement {
                Some(p) => {
                    s.dock.saved.tools.insert(tool.key().into(), p);
                }
                None => {
                    s.dock.saved.tools.remove(tool.key());
                }
            }
        }
        s.dock.saved.left_split = snapshot.left_split;
        s.dock.saved.right_split = snapshot.right_split;
        s.dock.saved.bottom_split = snapshot.bottom_split;
        for &tool in &snapshot.open {
            s.open_tool(tool);
        }
        s.active_left_tab = snapshot.active_left_tab;
        s.active_right_tab = snapshot.active_right_tab;
        s.active_bottom_tab = snapshot.active_bottom_tab;
        if s.compact_pane.is_some()
            && let Some(pane) = snapshot.compact_pane
        {
            s.compact_pane = Some(pane);
        }
        s.maximized_tool = snapshot
            .maximized_tool
            .filter(|&tool| s.tool_visible(tool) && s.dock.placement(tool).mode.is_docked());
    });
}

pub(crate) fn toggle_all_tools() {
    if has_visible_tools() {
        hide_all_tools();
    } else if can_restore_all_tools() {
        restore_all_tools();
    }
}

fn restore_pending_origin(origin: crate::controls::viewport::InputFocus) {
    crate::projects::after_render(move || {
        if !crate::modals::is_open() {
            origin.restore();
        }
    });
}

fn take_pending() -> Option<PendingTabClose> {
    let pending_close = pending().with_untracked(|pending| pending.0.clone());
    if pending_close.is_some() {
        pending().set(PendingClose(None));
    }
    pending_close
}

pub(crate) fn cancel_pending_close() {
    let Some(pending_close) = take_pending() else {
        return;
    };
    restore_pending_origin(pending_close.origin);
}

pub(crate) fn accept_pending_close() {
    let Some(pending_close) = take_pending() else {
        return;
    };
    for tab in pending_close.tabs {
        close_tab_now(pending_close.tool, &tab.key);
    }
    restore_pending_origin(pending_close.origin);
}

impl Tool {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Left(t) => t.i18n_key(),
            Self::Right(t) => t.i18n_key(),
            Self::Bottom(t) => t.i18n_key(),
            Self::Ohpm => "tabs.ohpm",
            Self::Plugin(p) => p.key(),
        }
    }
    pub(crate) fn plugin_id(self) -> Option<&'static str> {
        match self {
            Self::Plugin(p) => Some(p.id()),
            _ => None,
        }
    }
    pub(crate) fn display_title(self) -> nsh_core::prelude::SharedString {
        match self {
            Self::Plugin(p) => crate::plugins::dock_tools::title(p.id()),
            _ => crate::i18n::tr(self.key())(),
        }
    }
    pub(crate) fn title_string(self) -> String {
        match self {
            Self::Plugin(p) => crate::plugins::dock_tools::title(p.id()).to_string(),
            _ => nsh_core::t!(self.key()).to_string(),
        }
    }
    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::Left(t) => t.icon(),
            Self::Right(t) => t.icon(),
            Self::Bottom(t) => t.icon(),
            Self::Ohpm => Lucide::Package,
            Self::Plugin(p) => crate::plugins::dock_tools::lucide_icon_for(p.id()),
        }
    }
    fn home(self) -> Slot {
        match self {
            Self::Left(LeftToolTab::Bookmarks) => Slot::LeftBottom,
            Self::Left(_) => Slot::LeftTop,
            // Keep screen controls on the left bottom rail so they can coexist
            // with the right-side device file browser and preview tools.
            Self::Bottom(BottomTab::ScreenMirroring) => Slot::LeftBottom,
            Self::Right(RightPanelTab::DeviceFiles) => Slot::RightBottom,
            Self::Right(_) => Slot::RightTop,
            Self::Bottom(_) => Slot::BottomLeft,
            Self::Ohpm => Slot::RightTop,
            Self::Plugin(p) => match crate::plugins::dock_tools::anchor(p.id()) {
                open_deveco_core::plugin::ui::ToolWindowAnchor::Left => Slot::LeftTop,
                open_deveco_core::plugin::ui::ToolWindowAnchor::Right => Slot::RightTop,
                open_deveco_core::plugin::ui::ToolWindowAnchor::Bottom => Slot::BottomLeft,
            },
        }
    }
    pub(crate) fn slot(self) -> Slot {
        state().with(|s| s.dock.slot(self))
    }
    pub(crate) fn mode(self) -> Mode {
        state().with(|s| s.dock.placement(self).mode)
    }
    pub(crate) fn visible(self) -> bool {
        state().with(|s| s.tool_visible(self))
    }
    pub(crate) fn in_stripe(self) -> bool {
        if self == Self::Left(LeftToolTab::Git) && !crate::plugins::vcs::commit_available() {
            return false;
        }
        if self.visible() || stripe_tool_pinned(self.key()) {
            return true;
        }
        if state().with(|s| s.dock.removed.contains(&self)) {
            return false;
        }
        state().with(|s| s.dock.recent.contains(&self))
            || match self {
                Self::Bottom(BottomTab::PreviewerLog) => preview::has_output(),
                Self::Bottom(BottomTab::CodeLinter) => inspection::linter::visible(),
                Self::Bottom(BottomTab::ApiChange) => migration::visible(),
                Self::Bottom(BottomTab::MigrateAssistant) => migration::migrate_visible(),
                Self::Bottom(BottomTab::Reports) => has_report(),
                Self::Plugin(p) => crate::plugins::dock_tools::exists(p.id()),
                _ => false,
            }
    }
    pub(crate) fn toggle(self) {
        match self {
            Self::Left(LeftToolTab::Git) => crate::plugins::vcs::toggle(),
            Self::Bottom(BottomTab::Git) => crate::plugins::vcs::graph::toggle(),
            _ => toggle(self),
        }
        if self.visible() {
            set_active_tool(Some(self));
        } else {
            clear_active_tool(self);
        }
    }
    pub(crate) fn remove(self) {
        clear_active_tool(self);
        if stripe_tool_pinned(self.key()) {
            toggle_stripe_pin(self.key());
        }
        state().update(|s| {
            s.hide_tool(self);
            if let Some(snapshot) = &mut s.hidden_tools_snapshot
                && !snapshot.retain_available(|tool| tool != self)
            {
                s.hidden_tools_snapshot = None;
            }
            s.dock.recent.retain(|t| *t != self);
            s.dock_focus_history.retain(|t| *t != self);
            if !s.dock.removed.contains(&self) {
                s.dock.removed.push(self);
            }
        });
        if self == Self::Ohpm {
            super::ohpm::closed();
        } else {
            super::migration::on_removed(self);
        }
    }
    pub(crate) fn move_to(self, slot: Slot) {
        state().update(|s| {
            {
                let p = s.dock.saved.tools.entry(self.key().into()).or_default();
                p.slot = Some(slot);
                p.mode = Mode::Dock;
            }
            let order = &mut s.dock.saved.order;
            ensure_order(order);
            order.retain(|key| key != self.key());
            order.push(self.key().to_owned());
            s.open_tool(self);
        });
        set_active_tool(Some(self));
    }
    pub(crate) fn set_mode(self, mode: Mode) {
        state().update(|s| {
            s.dock
                .saved
                .tools
                .entry(self.key().into())
                .or_default()
                .mode = mode;
            s.open_tool(self);
        });
        set_active_tool(Some(self));
    }
}

#[derive(Clone)]
pub(super) struct HiddenToolsSnapshot {
    open: Vec<Tool>,
    placements: Vec<(Tool, Option<ToolPlacement>)>,
    left_split: Option<f32>,
    right_split: Option<f32>,
    bottom_split: Option<f32>,
    active_left_tab: LeftToolTab,
    active_right_tab: RightPanelTab,
    active_bottom_tab: BottomTab,
    maximized_tool: Option<Tool>,
    compact_pane: Option<CompactPane>,
}

impl HiddenToolsSnapshot {
    fn retain_available(&mut self, keep: impl Fn(Tool) -> bool) -> bool {
        self.open.retain(|&tool| keep(tool));
        self.placements.retain(|(tool, _)| keep(*tool));
        if self.maximized_tool.is_some_and(|tool| !keep(tool)) {
            self.maximized_tool = None;
        }
        !self.open.is_empty()
    }
}

#[derive(Clone)]
pub(super) struct Layout {
    pub(super) saved: WorkspaceDock,
    open: Vec<Tool>,
    recent: Vec<Tool>,
    removed: Vec<Tool>,
    grouped_tabs: std::collections::HashSet<String>,
    pending_plugin_open: Vec<String>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            saved: Default::default(),
            open: vec![Tool::Left(LeftToolTab::Project)],
            recent: vec![],
            removed: vec![],
            grouped_tabs: Default::default(),
            pending_plugin_open: vec![],
        }
    }
}

impl Layout {
    pub(super) fn forget_recent(&mut self, key: &str) {
        self.recent.retain(|tool| tool.key() != key);
    }
    pub(super) fn clear_temporary(&mut self) {
        self.removed.clear();
        self.recent.clear();
    }
    pub(super) fn is_open(&self, t: impl Into<Tool>) -> bool {
        self.open.contains(&t.into())
    }

    pub(super) fn placement(&self, t: impl Into<Tool>) -> ToolPlacement {
        self.saved
            .tools
            .get(t.into().key())
            .copied()
            .unwrap_or_default()
    }
    fn slot(&self, t: Tool) -> Slot {
        self.placement(t).slot.unwrap_or_else(|| t.home())
    }
    fn docked(&self, t: Tool) -> Option<Slot> {
        self.placement(t).mode.is_docked().then(|| self.slot(t))
    }
    fn show(&mut self, t: Tool) {
        let slot = self.docked(t);
        let replaced = slot.and_then(|slot| {
            self.open
                .iter()
                .copied()
                .find(|&other| other != t && self.docked(other) == Some(slot))
        });
        self.open
            .retain(|other| *other != t && Some(*other) != replaced);
        self.open.push(t);
    }
    pub(super) fn snapshot(&self) -> WorkspaceDock {
        let mut saved = self.saved.clone();
        saved.open = self.open.iter().map(|t| t.key().to_owned()).collect();
        for pending in &self.pending_plugin_open {
            if !saved.open.contains(pending) {
                saved.open.push(pending.clone());
            }
        }
        saved
    }
    pub(super) fn restore(mut saved: WorkspaceDock) -> Self {
        let ids = std::mem::take(&mut saved.open);
        let mut seen = std::collections::HashSet::new();
        saved.order.retain(|key| {
            (tools().any(|tool| tool.key() == key) || key.starts_with("plugin:"))
                && seen.insert(key.clone())
        });
        for p in saved.tools.values_mut() {
            let valid = |v: &f32| v.is_finite() && *v > 0.;
            p.width = p.width.filter(valid);
            p.height = p.height.filter(valid);
        }
        let mut layout = Self {
            saved,
            open: vec![],
            ..Default::default()
        };
        for id in ids {
            if let Some(t) = tools().find(|t| t.key() == id) {
                layout.show(t);
            } else if id.starts_with("plugin:") {
                layout.pending_plugin_open.push(id);
            }
        }
        layout
    }
}

impl IdeState {
    // A named layout changes tool windows only. Keep the project session's
    // buffers, caret and editor groups intact, even in a narrow workspace.
    pub(super) fn apply_dock(&mut self, saved: WorkspaceDock) {
        self.dock = Layout::restore(saved);
        self.hidden_tools_snapshot = None;
        self.maximized_tool = None;
        self.active_left_tab = LeftToolTab::Project;
        self.active_right_tab = RightPanelTab::Previewer;
        self.active_bottom_tab = BottomTab::BuildOutput;
        // The most recently shown tool on each edge is last in the snapshot.
        for &tool in &self.dock.open {
            match tool {
                Tool::Left(t) => self.active_left_tab = t,
                Tool::Right(t) => self.active_right_tab = t,
                Tool::Bottom(t) => self.active_bottom_tab = t,
                Tool::Ohpm | Tool::Plugin(_) => {}
            }
        }
        if let Some(pane) = self.compact_pane
            && !self
                .dock
                .open
                .iter()
                .any(|&t| self.dock.docked(t).and_then(side) == Some(pane))
        {
            self.compact_pane = Some(CompactPane::Editor);
        }
    }

    pub(super) fn tool_visible(&self, t: impl Into<Tool>) -> bool {
        let t = t.into();
        self.dock.open.contains(&t)
            && self
                .compact_pane
                .zip(self.dock.docked(t).and_then(side))
                .is_none_or(|(shown, pane)| shown == pane)
    }
    pub(super) fn open_tool(&mut self, t: impl Into<Tool>) {
        let t = t.into();
        self.hidden_tools_snapshot = None;
        if let (Some(shown), Some(pane)) =
            (&mut self.compact_pane, self.dock.docked(t).and_then(side))
        {
            *shown = pane;
        }
        match t {
            Tool::Left(t) => self.active_left_tab = t,
            Tool::Right(t) => self.active_right_tab = t,
            Tool::Bottom(t) => self.active_bottom_tab = t,
            Tool::Ohpm | Tool::Plugin(_) => {}
        }
        self.maximized_tool = None;
        self.dock.removed.retain(|&x| x != t);
        if !self.dock.recent.contains(&t) {
            self.dock.recent.push(t);
        }
        self.dock.show(t);
    }

    /// Show or focus a tool window according to a run configuration's
    /// Activate/Focus tool window policy.
    pub(super) fn reveal_output(&mut self, t: impl Into<Tool>, activation: OutputActivation) {
        if !activation.show() {
            return;
        }
        let tool = t.into();
        self.open_tool(tool);
        if activation.focus() {
            request_ui_focus(tool);
        }
    }
    pub(super) fn hide_tool(&mut self, t: Tool) {
        self.dock.open.retain(|v| *v != t);
        if let Some(pane) = self.dock.docked(t).and_then(side)
            && self.compact_pane == Some(pane)
            && !self
                .dock
                .open
                .iter()
                .any(|&other| self.dock.docked(other).and_then(side) == Some(pane))
        {
            self.compact_pane = Some(CompactPane::Editor);
        }
        if self.maximized_tool == Some(t)
            || self.maximized_tool.is_some_and(|m| !self.tool_visible(m))
        {
            self.maximized_tool = None;
        }
    }
}

pub(crate) fn at(slot: Slot) -> Option<Tool> {
    state().with(|s| {
        s.dock
            .open
            .iter()
            .copied()
            .find(|&t| s.dock.docked(t) == Some(slot) && s.tool_visible(t))
    })
}
/// Pinned tools docked at `slot`, in persisted stripe order.
pub(crate) fn slot_tools(slot: Slot) -> Vec<Tool> {
    let order = state().with(|s| s.dock.saved.order.clone());
    let mut items: Vec<(usize, Tool)> = tools()
        .filter(|tool| tool.slot() == slot && tool.in_stripe())
        .enumerate()
        .collect();
    items.sort_by_key(|(index, tool)| {
        (
            order
                .iter()
                .position(|key| key == tool.key())
                .unwrap_or(usize::MAX),
            *index,
        )
    });
    items.into_iter().map(|(_, tool)| tool).collect()
}

/// Drop `dragged` onto `target`'s stripe icon, reordering within a slot or
/// moving it to the target slot.
pub(crate) fn drop_on_icon(dragged: Tool, target: Tool, before: bool) {
    if dragged == target {
        return;
    }
    let source_slot = dragged.slot();
    let target_slot = target.slot();
    state().update(|s| {
        let order = &mut s.dock.saved.order;
        ensure_order(order);
        order.retain(|key| key != dragged.key());
        let pos = order
            .iter()
            .position(|key| key == target.key())
            .unwrap_or(order.len());
        let at = if before {
            pos
        } else {
            (pos + 1).min(order.len())
        };
        order.insert(at, dragged.key().to_owned());
        if source_slot != target_slot {
            let p = s.dock.saved.tools.entry(dragged.key().into()).or_default();
            p.slot = Some(target_slot);
            p.mode = Mode::Dock;
            s.open_tool(dragged);
        }
    });
    if source_slot != target_slot {
        set_active_tool(Some(dragged));
    }
}

/// Drop `dragged` on an empty part of the stripe segment for `slot`.
pub(crate) fn drop_on_slot(dragged: Tool, slot: Slot) {
    if dragged.slot() == slot && dragged.mode().is_docked() {
        return;
    }
    dragged.move_to(slot);
}

pub(crate) fn move_tool_to(tool: Tool, slot: Slot) {
    if nsh_core::prelude::try_global::<()>().is_some() && super::distraction_free_layout() {
        return;
    }
    if tool.slot() == slot {
        return;
    }
    tool.move_to(slot);
    request_ui_focus(tool);
}

pub(crate) fn can_move_active_to(slot: Slot) -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() || super::distraction_free_layout() {
        return false;
    }
    active_tool().is_some_and(|tool| tool.slot() != slot)
}

pub(crate) fn move_active_to(slot: Slot) {
    if let Some(tool) = active_tool() {
        move_tool_to(tool, slot);
    }
}

pub(crate) fn pair(slot: Slot) -> (Slot, Slot) {
    match side(slot) {
        Some(CompactPane::Left) => (Slot::LeftTop, Slot::LeftBottom),
        Some(CompactPane::Right) => (Slot::RightTop, Slot::RightBottom),
        _ => (Slot::BottomLeft, Slot::BottomRight),
    }
}

fn leading(slot: Slot) -> Option<Tool> {
    state().with(|s| {
        s.dock
            .open
            .iter()
            .rev()
            .copied()
            .find(|&t| s.dock.docked(t).is_some_and(|v| side(v) == side(slot)) && s.tool_visible(t))
    })
}
pub(crate) fn size(slot: Slot) -> Option<f32> {
    let edge = side(slot);
    let along_width = edge.is_some();
    state().with(|s| {
        s.dock
            .open
            .iter()
            .rev()
            .filter(|t| s.dock.docked(**t).is_some_and(|v| side(v) == edge) && s.tool_visible(**t))
            .find_map(|t| {
                let p = s.dock.placement(*t);
                if along_width { p.width } else { p.height }
            })
    })
}
pub(crate) fn resize(slot: Slot, value: f32) {
    let edge = side(slot);
    let along_width = edge.is_some();
    if value <= 0. || !value.is_finite() {
        return;
    }
    let fallback_tool = leading(slot);
    state().update(|s| {
        let visible = s
            .dock
            .open
            .iter()
            .copied()
            .filter(|t| s.dock.docked(*t).is_some_and(|v| side(v) == edge) && s.tool_visible(*t))
            .collect::<Vec<_>>();
        let fallback = if visible.is_empty() {
            fallback_tool.into_iter().collect::<Vec<_>>()
        } else {
            visible
        };
        for t in fallback {
            let p = s.dock.saved.tools.entry(t.key().into()).or_default();
            if along_width {
                p.width = Some(value);
            } else {
                p.height = Some(value);
            }
        }
    })
}
fn ratio(d: &mut WorkspaceDock, slot: Slot) -> &mut Option<f32> {
    match side(slot) {
        Some(CompactPane::Left) => &mut d.left_split,
        Some(CompactPane::Right) => &mut d.right_split,
        _ => &mut d.bottom_split,
    }
}
pub(crate) fn split(slot: Slot) -> f32 {
    state().with(|s| {
        let d = &s.dock.saved;
        match side(slot) {
            Some(CompactPane::Left) => d.left_split,
            Some(CompactPane::Right) => d.right_split,
            _ => d.bottom_split,
        }
        .filter(|v| (0.0..1.0).contains(v) && *v > 0.)
        .unwrap_or(0.5)
    })
}
pub(crate) fn set_split(slot: Slot, value: f32) {
    let (a, b) = pair(slot);
    if at(a).is_some() && at(b).is_some() && value > 0. && value < 1. {
        state().update(|s| *ratio(&mut s.dock.saved, slot) = Some(value))
    }
}

fn viewport_signal() -> Signal<Viewport> {
    crate::projects::local::<Viewport>()
}

fn viewport() -> Viewport {
    viewport_signal().with(|v| *v)
}

/// The workspace layout reports its main-row width so menu enablement and
/// resizing share the splitter's compact/expanded decision.
pub(crate) fn set_viewport_width(width: f32) {
    if !width.is_finite() || width <= 0. {
        return;
    }
    let signal = viewport_signal();
    if signal.with_untracked(|v| v.width != width) {
        signal.update(|v| v.width = width);
    }
}

/// The workspace layout reports its work-area height for bottom tool windows.
pub(crate) fn set_viewport_height(height: f32) {
    if !height.is_finite() || height <= 0. {
        return;
    }
    let signal = viewport_signal();
    if signal.with_untracked(|v| v.height != height) {
        signal.update(|v| v.height = height);
    }
}

pub(crate) fn preferred_bottom_height(height: f32) -> f32 {
    (height * 0.36).clamp(180., 340.)
}

pub(crate) fn bottom_bounds(height: f32) -> SizeBounds {
    let min = (height * 0.45).min(140.);
    let main_min = (height * 0.46).min(165.);
    SizeBounds {
        min,
        max: (height - main_min).max(min),
    }
}

pub(crate) fn preferred_width(slot: Slot, width: f32) -> f32 {
    size(slot).unwrap_or_else(|| match at(slot) {
        Some(Tool::Right(RightPanelTab::Database)) => 510.,
        Some(Tool::Right(RightPanelTab::Kits | RightPanelTab::QuickStart)) => 464.,
        Some(Tool::Right(
            RightPanelTab::Assistant | RightPanelTab::ApplicationAgent | RightPanelTab::AppAnalyzer,
        )) => 440.,
        Some(Tool::Right(RightPanelTab::GraphicsProfiler | RightPanelTab::Simulator)) => 460.,
        Some(Tool::Right(RightPanelTab::Documentation)) => 430.,
        Some(Tool::Ohpm) => 860.,
        _ => (width * 0.35).clamp(if slot == Slot::LeftTop { 252. } else { 268. }, 462.),
    })
}

/// The same minimum and maximum width the outer splitter applies to each
/// side edge. `left_shown`/`right_shown` reflect the visible panes.
pub(crate) fn side_bounds(
    slot: Slot,
    width: f32,
    left_shown: bool,
    right_shown: bool,
    left_preferred: f32,
) -> SizeBounds {
    let left = matches!(side(slot), Some(CompactPane::Left));
    let min = if left { LEFT_MIN } else { RIGHT_MIN };
    let available = width - EDITOR_MIN - 2.;
    let left_max = (available - RIGHT_MIN).max(LEFT_MIN);
    let max = if left {
        if right_shown {
            left_max
        } else {
            width - EDITOR_MIN - 1.
        }
    } else if left_shown {
        (available - left_preferred.clamp(LEFT_MIN, left_max)).max(RIGHT_MIN)
    } else {
        width - EDITOR_MIN - 1.
    };
    SizeBounds {
        min,
        max: max.max(min),
    }
}

fn edge_anchor(slot: Slot) -> Slot {
    match side(slot) {
        Some(CompactPane::Left) => Slot::LeftTop,
        Some(CompactPane::Right) => Slot::RightTop,
        _ => Slot::BottomLeft,
    }
}

fn side_delta(edge: CompactPane, direction: ResizeDirection) -> Option<f32> {
    Some(match (edge, direction) {
        (CompactPane::Left, ResizeDirection::Left) => -RESIZE_STEP,
        (CompactPane::Left, ResizeDirection::Right) => RESIZE_STEP,
        (CompactPane::Right, ResizeDirection::Left) => RESIZE_STEP,
        (CompactPane::Right, ResizeDirection::Right) => -RESIZE_STEP,
        _ => return None,
    })
}

fn resized_size(current: f32, delta: f32, bounds: SizeBounds) -> Option<f32> {
    if !current.is_finite()
        || !delta.is_finite()
        || !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || bounds.min > bounds.max
    {
        return None;
    }
    let current = current.clamp(bounds.min, bounds.max);
    let target = (current + delta).clamp(bounds.min, bounds.max);
    (target != current).then_some(target)
}

fn side_resize_target(slot: Slot, direction: ResizeDirection, viewport: Viewport) -> Option<f32> {
    let edge = side(slot)?;
    if !direction.is_horizontal()
        || !viewport.width.is_finite()
        || viewport.width < WORKSPACE_COMPACT_WIDTH
    {
        return None;
    }
    let anchor = edge_anchor(slot);
    let left_preferred = preferred_width(Slot::LeftTop, viewport.width);
    let bounds = side_bounds(
        anchor,
        viewport.width,
        show_left_sidebar(),
        show_right_panel(),
        left_preferred,
    );
    let delta = side_delta(edge, direction)?;
    resized_size(preferred_width(anchor, viewport.width), delta, bounds)
}

fn bottom_resize_target(direction: ResizeDirection, viewport: Viewport) -> Option<f32> {
    if direction.is_horizontal() || !viewport.height.is_finite() || viewport.height <= 0. {
        return None;
    }
    let bounds = bottom_bounds(viewport.height);
    let current =
        size(Slot::BottomLeft).unwrap_or_else(|| preferred_bottom_height(viewport.height));
    let delta = if direction == ResizeDirection::Up {
        RESIZE_STEP
    } else {
        -RESIZE_STEP
    };
    resized_size(current, delta, bounds)
}

fn resize_availability(
    active: Option<Tool>,
    viewport: Viewport,
    workspace_maximized: bool,
    direction: ResizeDirection,
) -> ResizeAvailability {
    let Some(tool) = active else {
        return ResizeAvailability::Inactive;
    };
    if !tool.mode().is_docked() {
        return ResizeAvailability::Floating;
    }
    let slot = tool.slot();
    let side_edge = side(slot);
    if direction.is_horizontal() != side_edge.is_some() {
        return ResizeAvailability::WrongEdge;
    }
    if workspace_maximized {
        return ResizeAvailability::InsufficientSpace;
    }
    let target = if direction.is_horizontal() {
        side_resize_target(slot, direction, viewport)
    } else {
        bottom_resize_target(direction, viewport)
    };
    if target.is_some() {
        ResizeAvailability::Enabled
    } else {
        ResizeAvailability::InsufficientSpace
    }
}

fn resize_availability_for(direction: ResizeDirection) -> ResizeAvailability {
    resize_availability(
        active_tool(),
        viewport(),
        maximized_edge().is_some(),
        direction,
    )
}

pub(crate) fn resize_state() -> ResizeState {
    let active = active_tool();
    if active.is_none() {
        return ResizeState::uniform(ResizeAvailability::Inactive);
    }
    let viewport = viewport();
    let workspace_maximized = maximized_edge().is_some();
    ResizeState {
        left: resize_availability(active, viewport, workspace_maximized, ResizeDirection::Left),
        right: resize_availability(
            active,
            viewport,
            workspace_maximized,
            ResizeDirection::Right,
        ),
        up: resize_availability(active, viewport, workspace_maximized, ResizeDirection::Up),
        down: resize_availability(active, viewport, workspace_maximized, ResizeDirection::Down),
    }
}

pub(crate) fn can_resize_active(direction: ResizeDirection) -> bool {
    resize_availability_for(direction).enabled()
}

pub(crate) fn resize_active(direction: ResizeDirection) {
    let availability = resize_availability_for(direction);
    if !availability.enabled() {
        return;
    }
    let Some(tool) = active_tool() else { return };
    let slot = tool.slot();
    let viewport = viewport();
    if direction.is_horizontal() {
        let Some(target) = side_resize_target(slot, direction, viewport) else {
            return;
        };
        resize(edge_anchor(slot), target);
    } else {
        let Some(target) = bottom_resize_target(direction, viewport) else {
            return;
        };
        resize(Slot::BottomLeft, target);
    }
}

pub fn show_left_sidebar() -> bool {
    leading(Slot::LeftTop).is_some()
}
pub fn show_right_panel() -> bool {
    leading(Slot::RightTop).is_some()
}
pub fn show_bottom_panel() -> bool {
    leading(Slot::BottomLeft).is_some()
}

// A panel's own controls must target that instance even if a different
// panel has most recently been opened on the same edge.
pub fn active_left_tab() -> LeftToolTab {
    match use_context::<Tool>() {
        Some(Tool::Left(t)) => t,
        _ => state().with(|s| s.active_left_tab),
    }
}
pub fn active_bottom_tab() -> BottomTab {
    match use_context::<Tool>() {
        Some(Tool::Bottom(t)) => t,
        _ => state().with(|s| s.active_bottom_tab),
    }
}
pub fn active_right_tab() -> RightPanelTab {
    match use_context::<Tool>() {
        Some(Tool::Right(t)) => t,
        _ => state().with(|s| s.active_right_tab),
    }
}

fn prepare_open_tool(t: Tool) {
    match t {
        Tool::Right(RightPanelTab::ApplicationAgent) => super::application_agent::reset_declined(),
        Tool::Left(LeftToolTab::ProgrammingAgent) => super::programming_agent::reset_declined(),
        Tool::Ohpm => super::ohpm::prepare_open(),
        Tool::Bottom(BottomTab::ApiChange) => super::migration::prepare_api_toggle(true),
        Tool::Bottom(BottomTab::MigrateAssistant) => super::migration::prepare_migrate_toggle(true),
        _ => {}
    }
}

fn prepare_hide_tool(t: Tool) {
    match t {
        Tool::Bottom(BottomTab::ApiChange) => super::migration::prepare_api_toggle(false),
        Tool::Bottom(BottomTab::MigrateAssistant) => {
            super::migration::prepare_migrate_toggle(false)
        }
        _ => {}
    }
}

fn finish_hide_tool(t: Tool) {
    clear_active_tool(t);
    if t == Tool::Ohpm {
        super::ohpm::closed();
    }
    #[cfg(feature = "terminal")]
    if t == Tool::Bottom(BottomTab::Terminal) {
        super::terminal::clear_focus_request();
    }
}

fn toggle(t: Tool) {
    let opening = !state().with(|s| s.tool_visible(t));
    if opening {
        prepare_open_tool(t);
    } else {
        prepare_hide_tool(t);
    }
    state().update(|s| {
        if s.tool_visible(t) {
            s.hide_tool(t)
        } else {
            s.open_tool(t)
        }
    });
    if opening {
        if t == Tool::Right(RightPanelTab::Notifications) {
            super::notices::request_focus();
        } else if t == Tool::Left(LeftToolTab::Bookmarks) {
            crate::panels::bookmarks::request_focus();
        }
        set_active_tool(Some(t));
    } else {
        finish_hide_tool(t);
    }
}
fn toggle_edge(slot: Slot, last: Tool) {
    let target = use_context::<Tool>()
        .or_else(|| leading(slot))
        .unwrap_or(last);
    toggle(target)
}
pub fn toggle_left_sidebar() {
    toggle_edge(Slot::LeftTop, Tool::Left(active_left_tab()))
}
pub fn toggle_right_panel() {
    toggle_edge(Slot::RightTop, Tool::Right(active_right_tab()))
}
pub fn toggle_bottom_panel() {
    toggle_edge(Slot::BottomLeft, Tool::Bottom(active_bottom_tab()))
}

pub(crate) fn current_context_tool() -> Option<Tool> {
    use_context::<Tool>()
}

fn target_tool(contextual: Option<Tool>) -> Option<Tool> {
    contextual.or_else(active_tool)
}

fn edge_maximized(s: &IdeState) -> Option<DockEdge> {
    s.maximized_tool
        .filter(|&tool| s.tool_visible(tool) && s.dock.placement(tool).mode.is_docked())
        .map(|tool| DockEdge::from_slot(s.dock.slot(tool)))
}

pub(crate) fn maximized_edge() -> Option<DockEdge> {
    state().with(edge_maximized)
}

/// Collapse all visible tool windows whose dock mode is `DockUnpinned` without
/// altering their dock mode, slot, or stripe icon pin state.
pub(crate) fn collapse_unpinned_tools() {
    state().update(|s| {
        let to_hide: Vec<Tool> = s
            .dock
            .open
            .iter()
            .copied()
            .filter(|&tool| s.dock.placement(tool).mode == Mode::DockUnpinned)
            .collect();
        if to_hide.is_empty() {
            return;
        }
        s.dock.open.retain(|tool| !to_hide.contains(tool));
        if s.maximized_tool.is_some_and(|m| to_hide.contains(&m)) {
            s.maximized_tool = None;
        }
    });
}

pub(crate) fn maximize_availability_for(tool: Option<Tool>) -> MaximizeAvailability {
    if nsh_core::prelude::try_global::<()>().is_some() && super::distraction_free_layout() {
        return MaximizeAvailability::Inactive;
    }
    let Some(tool) = tool else {
        return MaximizeAvailability::Inactive;
    };
    if !tool.mode().is_docked() {
        MaximizeAvailability::Detached
    } else {
        MaximizeAvailability::Enabled
    }
}

pub(crate) fn maximize_availability_in(contextual: Option<Tool>) -> MaximizeAvailability {
    maximize_availability_for(target_tool(contextual))
}

pub(crate) fn is_tool_maximized(tool: Tool) -> bool {
    state().with(|s| {
        !s.is_distraction_free_layout()
            && s.tool_visible(tool)
            && s.dock.placement(tool).mode.is_docked()
            && edge_maximized(s) == Some(DockEdge::from_slot(s.dock.slot(tool)))
    })
}

pub(crate) fn tool_maximized_in(contextual: Option<Tool>) -> bool {
    target_tool(contextual).is_some_and(is_tool_maximized)
}

pub(crate) fn toggle_maximize_tool(tool: Tool) {
    let mut toggled = false;
    state().update(|s| {
        if s.is_distraction_free_layout() || !s.dock.placement(tool).mode.is_docked() {
            return;
        }
        let tool_edge = DockEdge::from_slot(s.dock.slot(tool));
        let was_visible = s.tool_visible(tool);
        if was_visible && edge_maximized(s) == Some(tool_edge) {
            s.maximized_tool = None;
            toggled = true;
            return;
        }
        if !was_visible {
            s.open_tool(tool);
        }
        if !s.tool_visible(tool) {
            return;
        }
        s.maximized_tool = Some(tool);
        toggled = true;
    });
    if toggled {
        set_active_tool(Some(tool));
    }
}

pub(crate) fn toggle_tool_maximize_in(contextual: Option<Tool>) {
    if let Some(tool) = target_tool(contextual) {
        toggle_maximize_tool(tool);
    }
}

pub(crate) fn can_maximize_active_tool() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() || super::distraction_free_layout() {
        return false;
    }
    maximize_availability_for(active_tool()).enabled()
}

pub(crate) fn is_active_tool_maximized() -> bool {
    if nsh_core::prelude::try_global::<()>().is_none() || super::distraction_free_layout() {
        return false;
    }
    active_tool().is_some_and(is_tool_maximized)
}

pub(crate) fn toggle_maximize_active_tool() {
    if !can_maximize_active_tool() {
        return;
    }
    if let Some(tool) = active_tool() {
        toggle_maximize_tool(tool);
    }
}
pub fn select_left_stripe_tab(tab: LeftToolTab) {
    toggle(Tool::Left(tab))
}
/// Show a tool window without hiding it when it is already visible.
pub(crate) fn ensure_tool(tab: impl Into<Tool>) {
    let tool = tab.into();
    if state().with(|s| s.tool_visible(tool)) {
        set_active_tool(Some(tool));
    } else {
        toggle(tool);
    }
}
pub fn select_right_stripe_tab(tab: RightPanelTab) {
    if tab == RightPanelTab::Inspector {
        select_bottom_stripe_tab(BottomTab::Inspector)
    } else {
        toggle(Tool::Right(tab))
    }
}
pub fn select_bottom_stripe_tab(tab: BottomTab) {
    toggle(Tool::Bottom(tab))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_dock_keeps_valid_stripe_order_and_drops_unknown_keys() {
        let saved = WorkspaceDock {
            open: vec!["tabs.project".into()],
            order: vec![
                "tabs.structure".into(),
                "removed.tool".into(),
                "tabs.structure".into(),
                "vcs.commit_tab".into(),
            ],
            ..Default::default()
        };
        let layout = Layout::restore(saved);
        assert_eq!(
            layout.snapshot().order,
            vec!["tabs.structure".to_owned(), "vcs.commit_tab".to_owned()]
        );
        assert!(layout.is_open(LeftToolTab::Project));
    }

    #[test]
    fn plugin_tool_window_layout_persists_slot_mode_pin_and_retires_cleanly() -> Result<(), String>
    {
        #[component]
        fn PluginDockPersistenceHarness() -> impl IntoElement {
            crate::projects::test_scope();

            let plugin_tool = Tool::Plugin(PluginToolId::intern("demo.profiler"));
            let key = plugin_tool.key();
            assert_eq!(key, "plugin:demo.profiler");
            assert_eq!(plugin_tool.plugin_id(), Some("demo.profiler"));

            // Restoring a workspace layout BEFORE plugins finish catalog sync keeps plugin order
            // and remembers open plugin tool windows until `sync_plugin_tools` activates them.
            let mut saved = WorkspaceDock {
                open: vec!["tabs.project".into(), key.into()],
                order: vec![key.into(), "tabs.project".into(), "unknown.tool".into()],
                ..Default::default()
            };
            saved.tools.insert(
                key.into(),
                ToolPlacement {
                    slot: Some(Slot::RightBottom),
                    mode: Mode::Float,
                    width: Some(420.),
                    height: None,
                },
            );
            let restored = Layout::restore(saved);
            assert_eq!(
                restored.snapshot().order,
                vec![key.to_owned(), "tabs.project".to_owned()]
            );
            assert!(restored.snapshot().open.contains(&key.to_owned()));

            state().update(|s| {
                s.dock = restored;
            });
            sync_plugin_tools(&["demo.profiler".into()]);
            assert!(plugin_tool.visible());
            assert_eq!(plugin_tool.slot(), Slot::RightBottom);
            assert_eq!(plugin_tool.mode(), Mode::Float);
            assert_eq!(detached_plugin_tools(), vec![(plugin_tool, Mode::Float)]);

            // Disabling or removing the plugin closes runtime state cleanly while keeping
            // saved placement preferences for re-enable / restore.
            sync_plugin_tools(&[]);
            assert!(!plugin_tool.visible());
            assert!(detached_plugin_tools().is_empty());
            assert_eq!(plugin_tool.slot(), Slot::RightBottom);
            assert_eq!(plugin_tool.mode(), Mode::Float);

            // Re-opening & workspace retirement cleans up active plugin tools
            sync_plugin_tools(&["demo.profiler".into()]);
            state().update(|s| s.open_tool(plugin_tool));
            assert!(plugin_tool.visible());
            retire_plugin_tools();
            assert!(!plugin_tool.visible());
            assert!(detached_plugin_tools().is_empty());
            state().update(|s| s.dock = Layout::default());

            text("plugin-dock-persistence-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PluginDockPersistenceHarness,
        >());
        nsh_testing::Headless::start(config)
            .expect("plugin dock persistence tests")
            .wait_for("plugin-dock-persistence-ok")
    }

    #[test]
    fn tab_navigation_wraps_and_handles_a_missing_selection() {
        assert_eq!(next_tab_index(Some(0), 2, 1), Some(1));
        assert_eq!(next_tab_index(Some(1), 2, 1), Some(0));
        assert_eq!(next_tab_index(Some(0), 2, -1), Some(1));
        assert_eq!(next_tab_index(Some(1), 2, -1), Some(0));
        assert_eq!(next_tab_index(None, 3, 1), Some(0));
        assert_eq!(next_tab_index(None, 3, -1), Some(2));
        assert_eq!(next_tab_index(Some(7), 3, 1), Some(0));
        assert_eq!(next_tab_index(Some(0), 0, 1), None);
    }

    #[test]
    fn resize_bounds_match_layout_limits_for_each_edge() {
        assert_eq!(
            side_bounds(Slot::LeftTop, 1080., true, true, 378.),
            SizeBounds {
                min: 210.,
                max: 598.
            }
        );
        assert_eq!(
            side_bounds(Slot::LeftBottom, 1080., true, true, 378.),
            SizeBounds {
                min: 210.,
                max: 598.
            }
        );
        assert_eq!(
            side_bounds(Slot::LeftTop, 1080., true, false, 378.),
            SizeBounds {
                min: 210.,
                max: 819.
            }
        );
        assert_eq!(
            side_bounds(Slot::RightTop, 1080., true, true, 378.),
            SizeBounds {
                min: 220.,
                max: 440.
            }
        );
        assert_eq!(
            side_bounds(Slot::RightTop, 1080., false, true, 378.),
            SizeBounds {
                min: 220.,
                max: 819.
            }
        );
        assert_eq!(
            side_bounds(Slot::RightTop, 900., true, true, 500.),
            SizeBounds {
                min: 220.,
                max: 220.
            }
        );
        assert_eq!(
            bottom_bounds(660.),
            SizeBounds {
                min: 140.,
                max: 495.
            }
        );
        assert!((preferred_bottom_height(660.) - 237.6).abs() < 0.01);
        assert_eq!(preferred_bottom_height(100.), 180.);
        assert_eq!(preferred_bottom_height(1200.), 340.);
    }

    #[test]
    fn resize_steps_move_along_screen_direction_and_clamp_to_bounds() {
        assert_eq!(
            side_delta(CompactPane::Left, ResizeDirection::Left),
            Some(-RESIZE_STEP)
        );
        assert_eq!(
            side_delta(CompactPane::Left, ResizeDirection::Right),
            Some(RESIZE_STEP)
        );
        assert_eq!(
            side_delta(CompactPane::Right, ResizeDirection::Left),
            Some(RESIZE_STEP)
        );
        assert_eq!(
            side_delta(CompactPane::Right, ResizeDirection::Right),
            Some(-RESIZE_STEP)
        );
        assert_eq!(side_delta(CompactPane::Left, ResizeDirection::Up), None);

        let bounds = SizeBounds {
            min: 210.,
            max: 598.,
        };
        assert_eq!(resized_size(210., -RESIZE_STEP, bounds), None);
        assert_eq!(resized_size(210., RESIZE_STEP, bounds), Some(258.));
        assert_eq!(resized_size(598., RESIZE_STEP, bounds), None);
        assert_eq!(resized_size(598., -RESIZE_STEP, bounds), Some(550.));
        assert_eq!(resized_size(580., RESIZE_STEP, bounds), Some(598.));
        // A restored size outside the current window starts from the clamp.
        assert_eq!(resized_size(3000., -RESIZE_STEP, bounds), Some(550.));
        assert_eq!(resized_size(3000., RESIZE_STEP, bounds), None);
        assert_eq!(
            resized_size(
                300.,
                RESIZE_STEP,
                SizeBounds {
                    min: 210.,
                    max: 210.
                }
            ),
            None
        );
    }

    #[test]
    fn maximize_operates_on_each_dock_edge_and_restores_slot_mode_and_splits() -> Result<(), String>
    {
        #[component]
        fn DockMaximizeHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();

            let project = Tool::Left(LeftToolTab::Project);
            let structure = Tool::Left(LeftToolTab::Structure);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let assistant = Tool::Right(RightPanelTab::Assistant);
            let profiler = Tool::Bottom(BottomTab::Profiler);
            let build = Tool::Bottom(BottomTab::BuildOutput);

            project.move_to(Slot::LeftTop);
            structure.move_to(Slot::LeftBottom);
            previewer.move_to(Slot::RightTop);
            assistant.move_to(Slot::RightBottom);
            profiler.move_to(Slot::BottomLeft);
            build.move_to(Slot::BottomRight);

            set_viewport_width(1280.);
            set_viewport_height(760.);
            resize(Slot::LeftTop, 288.);
            resize(Slot::RightTop, 336.);
            resize(Slot::BottomLeft, 212.);
            set_split(Slot::LeftTop, 0.41);
            set_split(Slot::RightTop, 0.37);
            set_split(Slot::BottomLeft, 0.44);

            assert_eq!(
                maximize_availability_for(None),
                MaximizeAvailability::Inactive
            );
            assert_eq!(
                MaximizeAvailability::Detached.reason_key(),
                Some("window.maximize_unavailable_detached")
            );
            assert_eq!(
                MaximizeAvailability::Inactive.reason_key(),
                Some("window.resize_unavailable_inactive")
            );

            // Maximizing Left operates on the Left dock region and keeps saved sizes/splits.
            toggle_maximize_tool(project);
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            assert!(is_tool_maximized(project));
            assert!(!is_tool_maximized(previewer));
            assert!(!is_tool_maximized(profiler));
            assert_eq!(
                resize_state().left,
                ResizeAvailability::InsufficientSpace,
                "resizing stays blocked while a dock edge is maximized"
            );
            toggle_maximize_tool(project);
            assert_eq!(maximized_edge(), None);
            assert_eq!(project.slot(), Slot::LeftTop);
            assert_eq!(project.mode(), Mode::Dock);
            assert_eq!(size(Slot::LeftTop), Some(288.));
            assert!((split(Slot::LeftTop) - 0.41).abs() < 0.001);

            // Maximizing Right operates on the Right dock region, including moved panels.
            build.move_to(Slot::RightTop);
            resize(Slot::RightTop, 352.);
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), Some(DockEdge::Right));
            assert!(is_tool_maximized(build));
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), None);
            assert_eq!(build.slot(), Slot::RightTop);
            assert_eq!(build.mode(), Mode::Dock);
            assert_eq!(size(Slot::RightTop), Some(352.));
            assert!((split(Slot::RightTop) - 0.37).abs() < 0.001);

            // Detached Float and Window modes cannot be maximized and ignore toggles.
            build.set_mode(Mode::Float);
            assert_eq!(
                maximize_availability_for(Some(build)),
                MaximizeAvailability::Detached
            );
            assert!(!is_tool_maximized(build));
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), None);

            build.set_mode(Mode::Window);
            assert_eq!(
                maximize_availability_for(Some(build)),
                MaximizeAvailability::Detached
            );
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), None);

            // Returning to Dock restores availability and original Bottom split state remains intact.
            profiler.move_to(Slot::BottomRight);
            build.move_to(Slot::BottomLeft);
            resize(Slot::BottomLeft, 212.);
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            build.move_to(Slot::LeftBottom);
            assert_eq!(maximized_edge(), None);
            assert_eq!(build.slot(), Slot::LeftBottom);
            assert_eq!(size(Slot::BottomLeft), Some(212.));
            assert!((split(Slot::BottomLeft) - 0.44).abs() < 0.001);

            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            build.toggle();
            assert_eq!(maximized_edge(), None);

            text("dock-maximize-unit-ok")
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DockMaximizeHarness>());
        nsh_testing::Headless::start(config)
            .expect("dock maximize store tests")
            .wait_for("dock-maximize-unit-ok")
    }

    #[test]
    fn side_by_side_restore_unmaximizes_edge_in_one_toggle_and_preserves_splits()
    -> Result<(), String> {
        #[component]
        fn SideBySideMaximizeHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();

            let project = Tool::Left(LeftToolTab::Project);
            let structure = Tool::Left(LeftToolTab::Structure);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let assistant = Tool::Right(RightPanelTab::Assistant);
            let build = Tool::Bottom(BottomTab::BuildOutput);
            let terminal = Tool::Bottom(BottomTab::Terminal);

            project.move_to(Slot::LeftTop);
            structure.move_to(Slot::LeftBottom);
            previewer.move_to(Slot::RightTop);
            assistant.move_to(Slot::RightBottom);
            build.move_to(Slot::BottomLeft);
            terminal.move_to(Slot::BottomRight);

            resize(Slot::LeftTop, 288.);
            resize(Slot::RightTop, 336.);
            resize(Slot::BottomLeft, 212.);
            set_split(Slot::LeftTop, 0.41);
            set_split(Slot::RightTop, 0.37);
            set_split(Slot::BottomLeft, 0.44);

            // Bottom side-by-side: Build maximized -> restoring from Terminal clears edge in one call.
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            assert!(is_tool_maximized(build));
            assert!(is_tool_maximized(terminal));
            assert!(!is_tool_maximized(project));

            toggle_maximize_tool(terminal);
            assert_eq!(maximized_edge(), None);
            assert!(!is_tool_maximized(build));
            assert!(!is_tool_maximized(terminal));
            assert!(build.visible() && terminal.visible());
            assert_eq!(active_tool(), Some(terminal));
            assert_eq!(size(Slot::BottomLeft), Some(212.));
            assert!((split(Slot::BottomLeft) - 0.44).abs() < 0.001);

            // Reverse order: Terminal maximized -> restoring from Build clears edge in one call.
            toggle_maximize_tool(terminal);
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), None);
            assert!(build.visible() && terminal.visible());
            assert_eq!(active_tool(), Some(build));
            assert_eq!(size(Slot::BottomLeft), Some(212.));
            assert!((split(Slot::BottomLeft) - 0.44).abs() < 0.001);

            // Left and Right split edges behave symmetrically.
            toggle_maximize_tool(project);
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            assert!(is_tool_maximized(structure));
            toggle_maximize_tool(structure);
            assert_eq!(maximized_edge(), None);
            assert!(project.visible() && structure.visible());
            assert!((split(Slot::LeftTop) - 0.41).abs() < 0.001);

            toggle_maximize_tool(previewer);
            assert_eq!(maximized_edge(), Some(DockEdge::Right));
            assert!(is_tool_maximized(assistant));
            toggle_maximize_tool(assistant);
            assert_eq!(maximized_edge(), None);
            assert!(previewer.visible() && assistant.visible());
            assert!((split(Slot::RightTop) - 0.37).abs() < 0.001);

            // Cross-edge toggle moves maximize to the newly requested edge without treating it as restore.
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            assert!(!is_tool_maximized(previewer));
            toggle_maximize_tool(previewer);
            assert_eq!(maximized_edge(), Some(DockEdge::Right));
            assert!(!is_tool_maximized(build));
            toggle_maximize_tool(assistant);
            assert_eq!(maximized_edge(), None);

            // Hidden sibling is not reported as maximized until opened.
            terminal.toggle();
            assert!(!terminal.visible());
            toggle_maximize_tool(build);
            assert!(is_tool_maximized(build));
            assert!(!is_tool_maximized(terminal));
            toggle_maximize_tool(terminal);
            assert!(terminal.visible() && build.visible());
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            toggle_maximize_tool(build);
            assert_eq!(maximized_edge(), None);

            text("dock-side-by-side-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SideBySideMaximizeHarness,
        >());
        nsh_testing::Headless::start(config)
            .expect("side-by-side dock maximize tests")
            .wait_for("dock-side-by-side-ok")
    }

    #[test]
    fn bookmarks_default_slot_coexists_with_commit_and_keeps_stripe_resident_when_hidden()
    -> Result<(), String> {
        #[component]
        fn BookmarksSlotHarness() -> impl IntoElement {
            crate::projects::test_scope();

            let commit = Tool::Left(LeftToolTab::Git);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            assert_eq!(bookmarks.home(), Slot::LeftBottom);
            assert_eq!(bookmarks.slot(), Slot::LeftBottom);
            assert!(!bookmarks.visible());

            state().update(|s| {
                s.open_tool(commit);
                s.open_tool(bookmarks);
            });
            assert_eq!(at(Slot::LeftTop), Some(commit));
            assert_eq!(at(Slot::LeftBottom), Some(bookmarks));
            assert!(commit.visible() && bookmarks.visible());

            bookmarks.toggle();
            assert!(!bookmarks.visible());
            assert!(commit.visible());
            assert_eq!(at(Slot::LeftTop), Some(commit));
            assert_eq!(at(Slot::LeftBottom), None);
            assert!(bookmarks.in_stripe());

            bookmarks.toggle();
            assert!(bookmarks.visible() && commit.visible());
            assert_eq!(at(Slot::LeftTop), Some(commit));
            assert_eq!(at(Slot::LeftBottom), Some(bookmarks));

            text("bookmarks-dock-slot-ok")
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BookmarksSlotHarness>());
        nsh_testing::Headless::start(config)
            .expect("bookmarks dock slot tests")
            .wait_for("bookmarks-dock-slot-ok")
    }

    #[test]
    fn dock_unpinned_collapses_on_editor_focus_and_preserves_mode_and_pin() -> Result<(), String> {
        #[component]
        fn UnpinnedHarness() -> impl IntoElement {
            crate::projects::test_scope();
            let project = Tool::Left(LeftToolTab::Project);
            let build = Tool::Bottom(BottomTab::BuildOutput);
            project.set_mode(Mode::DockUnpinned);
            build.set_mode(Mode::Dock);
            state().update(|s| {
                s.open_tool(project);
                s.open_tool(build);
            });
            assert!(project.visible());
            assert!(build.visible());
            assert_eq!(project.mode(), Mode::DockUnpinned);
            assert_eq!(build.mode(), Mode::Dock);

            // Returning focus to the editor collapses only DockUnpinned panels.
            collapse_unpinned_tools();
            assert!(!project.visible());
            assert!(build.visible());
            assert_eq!(project.mode(), Mode::DockUnpinned);
            assert!(project.in_stripe());

            // Re-activating restores the unpinned panel in its dock mode.
            project.toggle();
            assert!(project.visible());
            assert_eq!(project.mode(), Mode::DockUnpinned);

            text("dock-unpinned-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<UnpinnedHarness>());
        nsh_testing::Headless::start(config)
            .expect("dock unpinned tests")
            .wait_for("dock-unpinned-ok")
    }

    #[test]
    fn undock_preserves_original_slot_and_size_on_redock() -> Result<(), String> {
        #[component]
        fn UndockHarness() -> impl IntoElement {
            crate::projects::test_scope();
            let project = Tool::Left(LeftToolTab::Project);
            project.move_to(Slot::LeftBottom);
            state().update(|s| {
                let entry = s
                    .dock
                    .saved
                    .tools
                    .entry(project.key().to_owned())
                    .or_default();
                entry.width = Some(320.);
                s.open_tool(project);
            });
            assert_eq!(project.slot(), Slot::LeftBottom);
            assert_eq!(project.mode(), Mode::Dock);

            // Switch to Undock -> distinct mode, keeps original slot and size.
            project.set_mode(Mode::Undock);
            assert_eq!(project.mode(), Mode::Undock);
            assert_eq!(project.slot(), Slot::LeftBottom);
            assert_eq!(
                state().with(|s| s.dock.placement(project).width),
                Some(320.)
            );
            assert!(project.visible());

            // Re-docking restores previous slot and width.
            project.set_mode(Mode::Dock);
            assert_eq!(project.mode(), Mode::Dock);
            assert_eq!(project.slot(), Slot::LeftBottom);
            assert_eq!(
                state().with(|s| s.dock.placement(project).width),
                Some(320.)
            );
            assert!(project.visible());

            text("undock-mode-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<UndockHarness>());
        nsh_testing::Headless::start(config)
            .expect("undock mode tests")
            .wait_for("undock-mode-ok")
    }

    #[test]
    fn hide_side_tools_collapses_only_side_slots_and_preserves_layout_and_focus()
    -> Result<(), String> {
        #[component]
        fn HideSideToolsStateHarness() -> impl IntoElement {
            crate::projects::test_scope();
            let project = Tool::Left(LeftToolTab::Project);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let terminal = Tool::Bottom(BottomTab::Terminal);
            let run = Tool::Bottom(BottomTab::Run);
            let structure = Tool::Left(LeftToolTab::Structure);
            let docs = Tool::Right(RightPanelTab::Documentation);

            // Place moved built-in tools across bottom/side slots and open detached Float.
            terminal.move_to(Slot::RightBottom);
            structure.move_to(Slot::BottomRight);
            if !stripe_tool_pinned(bookmarks.key()) {
                toggle_stripe_pin(bookmarks.key());
            }
            previewer.set_mode(Mode::DockUnpinned);
            docs.set_mode(Mode::Float);
            state().update(|s| {
                s.dock
                    .saved
                    .tools
                    .entry(project.key().to_owned())
                    .or_default()
                    .width = Some(312.);
                s.dock
                    .saved
                    .tools
                    .entry(previewer.key().to_owned())
                    .or_default()
                    .width = Some(476.);
                s.dock.saved.left_split = Some(0.62);
                s.dock.saved.right_split = Some(0.42);
                s.open_tool(project);
                s.open_tool(bookmarks);
                s.open_tool(previewer);
                s.open_tool(terminal);
                s.open_tool(run);
                s.open_tool(structure);
            });

            assert!(has_visible_side_tools());
            assert!(
                project.visible()
                    && bookmarks.visible()
                    && previewer.visible()
                    && terminal.visible()
                    && run.visible()
                    && structure.visible()
                    && docs.visible()
            );

            // Active side tool becomes cleared on collapse; non-side panels stay open.
            toggle_maximize_tool(bookmarks);
            assert_eq!(active_tool(), Some(bookmarks));
            assert!(is_tool_maximized(bookmarks));
            hide_side_tools();

            assert!(!project.visible());
            assert!(!bookmarks.visible());
            assert!(!previewer.visible());
            assert!(!terminal.visible());
            assert!(run.visible());
            assert!(structure.visible());
            assert!(docs.visible());
            assert!(!has_visible_side_tools());
            assert!(!can_hide_side_tools());
            assert_eq!(active_tool(), None);
            assert_eq!(maximized_edge(), None);

            // Plugin tools are classified by their actual dock slot as well.
            let plugin_side = Tool::Plugin(PluginToolId::intern("test.side_plugin"));
            let plugin_bottom = Tool::Plugin(PluginToolId::intern("test.bottom_plugin"));
            plugin_side.move_to(Slot::LeftTop);
            plugin_bottom.move_to(Slot::BottomLeft);
            assert!(has_visible_side_tools() && plugin_side.visible() && plugin_bottom.visible());
            hide_side_tools();
            assert!(!plugin_side.visible() && plugin_bottom.visible());
            assert!(!has_visible_side_tools());

            // Reopening side tools restores slot, width, split ratios, mode, and stripe pin.
            project.toggle();
            bookmarks.toggle();
            previewer.toggle();
            terminal.toggle();
            assert_eq!(project.slot(), Slot::LeftTop);
            assert_eq!(bookmarks.slot(), Slot::LeftBottom);
            assert_eq!(previewer.slot(), Slot::RightTop);
            assert_eq!(terminal.slot(), Slot::RightBottom);
            assert_eq!(previewer.mode(), Mode::DockUnpinned);
            assert!(stripe_tool_pinned(bookmarks.key()));
            assert!(bookmarks.in_stripe());
            assert_eq!(split(Slot::LeftTop), 0.62);
            assert_eq!(split(Slot::RightTop), 0.42);
            assert_eq!(
                state().with(|s| s.dock.placement(project).width),
                Some(312.)
            );
            assert_eq!(
                state().with(|s| s.dock.placement(previewer).width),
                Some(476.)
            );

            // Bottom tool focus is preserved when side tools collapse.
            run.set_mode(Mode::Dock);
            set_active_tool(Some(run));
            hide_side_tools();
            assert!(!project.visible() && !previewer.visible() && !terminal.visible());
            assert_eq!(active_tool(), Some(run));
            assert!(run.visible());
            assert!(!has_visible_side_tools());

            // Distraction-free layout disables side-tool hiding without mutating state.
            project.toggle();
            assert!(has_visible_side_tools());
            crate::store::toggle_distraction_free();
            assert!(!has_visible_side_tools());
            hide_side_tools();
            crate::store::toggle_distraction_free();
            assert!(project.visible() && has_visible_side_tools());

            text("hide-side-tools-state-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            HideSideToolsStateHarness,
        >());
        nsh_testing::Headless::start(config)
            .expect("hide side tools unit tests")
            .wait_for("hide-side-tools-state-ok")
    }

    #[test]
    fn hide_all_tools_snapshots_restores_layout_preserves_sessions_and_handles_overrides()
    -> Result<(), String> {
        #[component]
        fn HideAllStateHarness() -> impl IntoElement {
            crate::projects::test_scope();
            let project = Tool::Left(LeftToolTab::Project);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let docs = Tool::Right(RightPanelTab::Documentation);
            let notifications = Tool::Right(RightPanelTab::Notifications);
            let build = Tool::Bottom(BottomTab::BuildOutput);
            let run = Tool::Bottom(BottomTab::Run);
            let terminal = Tool::Bottom(BottomTab::Terminal);
            let ohpm = Tool::Ohpm;
            let plugin = Tool::Plugin(PluginToolId::intern("demo.inspector"));

            #[cfg(feature = "terminal")]
            let session_count_before = {
                crate::store::terminal::reset();
                crate::store::terminal::new_session();
                crate::store::terminal::tabs().len()
            };
            #[cfg(not(feature = "terminal"))]
            let session_count_before = 0usize;

            project.set_mode(Mode::Dock);
            bookmarks.set_mode(Mode::Dock);
            notifications.move_to(Slot::RightBottom);
            previewer.set_mode(Mode::DockUnpinned);
            docs.set_mode(Mode::Float);
            build.set_mode(Mode::Dock);
            terminal.move_to(Slot::BottomRight);
            run.set_mode(Mode::Window);
            ohpm.set_mode(Mode::Undock);
            plugin.set_mode(Mode::Float);
            sync_plugin_tools(&["demo.inspector".into()]);
            state().update(|s| s.open_tool(plugin));

            resize(Slot::LeftTop, 314.);
            resize(Slot::RightTop, 438.);
            resize(Slot::BottomLeft, 246.);
            set_split(Slot::LeftTop, 0.61);
            set_split(Slot::RightTop, 0.43);
            set_split(Slot::BottomLeft, 0.47);
            toggle_maximize_tool(bookmarks);
            set_active_tool(Some(bookmarks));

            assert!(has_visible_tools());
            assert!(!can_restore_all_tools());
            assert!(can_hide_or_restore_all_tools());
            assert!(is_tool_maximized(bookmarks));

            // First invocation hides every visible tool without touching background sessions
            // or non-dock UI chrome preferences, and clears active/maximized state.
            let toolbar_before = crate::store::toolbar_visible();
            let status_before = crate::store::status_bar_visible();
            let bars_before = crate::store::tool_window_bars_visible();
            toggle_all_tools();

            assert!(!has_visible_tools());
            assert!(can_restore_all_tools());
            assert!(can_hide_or_restore_all_tools());
            assert_eq!(active_tool(), None);
            assert_eq!(maximized_edge(), None);
            assert!(!crate::store::distraction_free_layout());
            assert_eq!(crate::store::toolbar_visible(), toolbar_before);
            assert_eq!(crate::store::status_bar_visible(), status_before);
            assert_eq!(crate::store::tool_window_bars_visible(), bars_before);
            for tool in [
                project,
                bookmarks,
                previewer,
                docs,
                notifications,
                build,
                run,
                terminal,
                ohpm,
                plugin,
            ] {
                assert!(!tool.visible(), "expected {} hidden", tool.key());
            }
            #[cfg(feature = "terminal")]
            assert_eq!(
                crate::store::terminal::tabs().len(),
                session_count_before,
                "Hide All Windows must preserve live terminal sessions"
            );

            // Second invocation restores exact tool set, modes, slots, sizes, splits, and maximize.
            toggle_all_tools();
            assert!(has_visible_tools());
            assert!(!can_restore_all_tools());
            for tool in [
                project,
                bookmarks,
                previewer,
                docs,
                notifications,
                build,
                run,
                terminal,
                ohpm,
            ] {
                assert!(tool.visible(), "expected {} restored", tool.key());
            }
            assert_eq!(previewer.mode(), Mode::DockUnpinned);
            assert_eq!(docs.mode(), Mode::Float);
            assert_eq!(run.mode(), Mode::Window);
            assert_eq!(ohpm.mode(), Mode::Undock);
            assert_eq!(notifications.slot(), Slot::RightBottom);
            assert_eq!(terminal.slot(), Slot::BottomRight);
            assert_eq!(size(Slot::LeftTop), Some(314.));
            assert_eq!(size(Slot::RightTop), Some(438.));
            assert_eq!(size(Slot::BottomLeft), Some(246.));
            assert!((split(Slot::LeftTop) - 0.61).abs() < 0.001);
            assert!((split(Slot::RightTop) - 0.43).abs() < 0.001);
            assert!((split(Slot::BottomLeft) - 0.47).abs() < 0.001);
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            assert!(is_tool_maximized(bookmarks));
            #[cfg(feature = "terminal")]
            assert_eq!(crate::store::terminal::tabs().len(), session_count_before);

            // Disabling a plugin while tools are hidden skips that plugin cleanly on restore.
            plugin.set_mode(Mode::Dock);
            plugin.move_to(Slot::LeftTop);
            state().update(|s| s.open_tool(plugin));
            toggle_all_tools();
            assert!(!has_visible_tools() && can_restore_all_tools());
            sync_plugin_tools(&[]);
            toggle_all_tools();
            assert!(!plugin.visible());
            assert!(bookmarks.visible() && notifications.visible() && run.visible());

            // Manually opening a tool while hidden supersedes the saved snapshot so the next
            // Hide All Windows captures only the newly visible tool set.
            let structure = Tool::Left(LeftToolTab::Structure);
            toggle_all_tools();
            assert!(!has_visible_tools() && can_restore_all_tools());
            structure.toggle();
            assert!(structure.visible());
            assert!(!can_restore_all_tools());
            toggle_all_tools();
            assert!(!structure.visible() && can_restore_all_tools());
            toggle_all_tools();
            assert!(structure.visible());
            assert!(!bookmarks.visible() && !notifications.visible() && !run.visible());

            // Distraction-free toggles do not erase a stored snapshot; apply_dock does clear it.
            toggle_all_tools();
            assert!(can_restore_all_tools());
            crate::store::toggle_distraction_free();
            assert!(!can_hide_or_restore_all_tools());
            crate::store::toggle_distraction_free();
            assert!(can_restore_all_tools());
            state().update(|s| s.apply_dock(WorkspaceDock::default()));
            assert!(!can_restore_all_tools());

            let _ = session_count_before;
            text("hide-all-tools-state-ok")
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HideAllStateHarness>());
        nsh_testing::Headless::start(config)
            .expect("hide all tools unit tests")
            .wait_for("hide-all-tools-state-ok")
    }

    #[test]
    fn jump_to_last_tool_tracks_mru_reopens_hidden_and_filters_removed() -> Result<(), String> {
        #[component]
        fn JumpLastStateHarness() -> impl IntoElement {
            let project = Tool::Left(LeftToolTab::Project);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let run = Tool::Bottom(BottomTab::Run);
            let git_commit = Tool::Left(LeftToolTab::Git);
            let plugin = Tool::Plugin(PluginToolId::intern("demo.jump"));
            let jump_catalog = open_deveco_core::plugin::Catalog {
                extensions: vec![open_deveco_core::plugin::Extension {
                    id: "demo.jump".into(),
                    plugin_id: "demo".into(),
                    point: "ui.toolWindow".into(),
                    version: 1,
                    executable: false,
                    config: serde_json::json!({
                        "title": "Demo Jump",
                        "anchor": "left",
                        "dockable": true,
                        "text": "Demo Jump Body"
                    }),
                }],
                ..Default::default()
            };
            crate::plugins::dock_tools::sync_catalog(&jump_catalog);

            assert_eq!(last_focused_tool(), None);
            assert!(!can_jump_to_last_tool());

            // Focusing unavailable LeftToolTab::Git without a repo is not recorded.
            if !crate::plugins::vcs::commit_available() {
                set_active_tool(Some(git_commit));
                assert_eq!(last_focused_tool(), None);
            }

            // Record A -> B -> A MRU order even when re-focusing an already open panel.
            for tool in [project, bookmarks, previewer, run] {
                if !tool.visible() {
                    tool.toggle();
                }
            }
            set_active_tool(Some(project));
            set_active_tool(Some(previewer));
            set_active_tool(Some(project));
            assert_eq!(last_focused_tool(), Some(project));
            assert!(can_jump_to_last_tool());

            // Focusing editor clears active_tool while preserving MRU history.
            set_active_tool(None);
            assert_eq!(active_tool(), None);
            assert_eq!(last_focused_tool(), Some(project));

            // Jumping focuses an already-open MRU tool.
            jump_to_last_tool();
            assert_eq!(active_tool(), Some(project));
            assert!(focus_request().is_some_and(|(t, _)| t == project));

            // Shift+Escape / Hide Side / Hide All closes tools; F12 reopens and activates MRU tool.
            hide_active_tool();
            assert!(!project.visible());
            assert_eq!(active_tool(), None);
            assert_eq!(last_focused_tool(), Some(project));
            jump_to_last_tool();
            assert!(project.visible());
            assert_eq!(active_tool(), Some(project));

            hide_side_tools();
            assert!(!project.visible() && !previewer.visible());
            jump_to_last_tool();
            assert!(project.visible() && !previewer.visible());
            assert_eq!(active_tool(), Some(project));

            toggle_all_tools();
            assert!(!has_visible_tools() && can_jump_to_last_tool());
            jump_to_last_tool();
            assert!(project.visible());
            assert_eq!(active_tool(), Some(project));
            assert!(!can_restore_all_tools());

            // DockUnpinned mode survives hide & F12 reopen.
            bookmarks.set_mode(Mode::DockUnpinned);
            set_active_tool(Some(bookmarks));
            hide_active_tool();
            assert!(!bookmarks.visible());
            jump_to_last_tool();
            assert!(bookmarks.visible());
            assert_eq!(bookmarks.mode(), Mode::DockUnpinned);
            assert_eq!(active_tool(), Some(bookmarks));

            // Float & Plugin tools reopen cleanly when MRU; retiring plugin falls back to earlier tool.
            plugin.set_mode(Mode::Float);
            set_active_tool(Some(plugin));
            plugin.toggle();
            assert!(!plugin.visible());
            jump_to_last_tool();
            assert!(plugin.visible());
            assert_eq!(plugin.mode(), Mode::Float);
            assert_eq!(active_tool(), Some(plugin));

            crate::plugins::dock_tools::retire_all();
            assert_eq!(last_focused_tool(), Some(bookmarks));

            // Sidebar removal skips removed tools cleanly and falls back down MRU until empty.
            bookmarks.remove();
            assert_eq!(last_focused_tool(), Some(project));
            project.remove();
            assert_eq!(last_focused_tool(), Some(previewer));
            previewer.remove();
            assert_eq!(last_focused_tool(), Some(run));
            run.remove();
            assert_eq!(last_focused_tool(), None);
            assert!(!can_jump_to_last_tool());

            // Distraction-free disables jumping temporarily without erasing MRU history.
            let structure = Tool::Left(LeftToolTab::Structure);
            structure.toggle();
            assert_eq!(last_focused_tool(), Some(structure));
            crate::store::toggle_distraction_free();
            assert!(!can_jump_to_last_tool());
            assert_eq!(last_focused_tool(), None);
            crate::store::toggle_distraction_free();
            assert!(can_jump_to_last_tool());
            assert_eq!(last_focused_tool(), Some(structure));

            text("jump-last-state-ok")
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<JumpLastStateHarness>());
        nsh_testing::Headless::start(config)
            .expect("jump to last tool unit tests")
            .wait_for("jump-last-state-ok")
    }

    #[test]
    fn active_tool_maximize_tracks_focus_dock_modes_and_preserves_layout() -> Result<(), String> {
        #[component]
        fn ActiveMaximizeDockHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();

            let project = Tool::Left(LeftToolTab::Project);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            let previewer = Tool::Right(RightPanelTab::Previewer);
            let terminal = Tool::Bottom(BottomTab::Terminal);

            project.move_to(Slot::LeftTop);
            bookmarks.move_to(Slot::LeftBottom);
            previewer.move_to(Slot::RightTop);
            terminal.move_to(Slot::BottomLeft);

            set_viewport_width(1280.);
            set_viewport_height(760.);
            resize(Slot::LeftTop, 294.);
            resize(Slot::RightTop, 332.);
            resize(Slot::BottomLeft, 206.);
            set_split(Slot::LeftTop, 0.39);

            // Inactive focus disables maximize and ignores toggles.
            set_active_tool(None);
            assert!(!can_maximize_active_tool());
            assert!(!is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), None);

            // Switching focus targets the newly focused docked tool and restores prior layout.
            set_active_tool(Some(bookmarks));
            assert!(can_maximize_active_tool());
            assert!(!is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            assert!(is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), None);
            assert!(!is_active_tool_maximized());
            assert_eq!(size(Slot::LeftTop), Some(294.));
            assert_eq!(size(Slot::RightTop), Some(332.));
            assert_eq!(size(Slot::BottomLeft), Some(206.));
            assert!((split(Slot::LeftTop) - 0.39).abs() < 0.001);

            // Switching active focus to Right and Bottom operates on each active region.
            set_active_tool(Some(previewer));
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), Some(DockEdge::Right));
            assert!(is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), None);

            set_active_tool(Some(terminal));
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), Some(DockEdge::Bottom));
            assert!(is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), None);
            assert_eq!(size(Slot::BottomLeft), Some(206.));

            // DockUnpinned keeps maximize support and preserves unpinned mode on restore.
            bookmarks.set_mode(Mode::DockUnpinned);
            set_active_tool(Some(bookmarks));
            assert!(can_maximize_active_tool());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), Some(DockEdge::Left));
            assert!(is_active_tool_maximized());
            toggle_maximize_active_tool();
            assert_eq!(maximized_edge(), None);
            assert_eq!(bookmarks.mode(), Mode::DockUnpinned);

            // Detached Undock/Float/Window modes disable active maximize and ignore toggles.
            for mode in [Mode::Undock, Mode::Float, Mode::Window] {
                bookmarks.set_mode(mode);
                set_active_tool(Some(bookmarks));
                assert_eq!(
                    maximize_availability_for(Some(bookmarks)),
                    MaximizeAvailability::Detached
                );
                assert!(!can_maximize_active_tool());
                assert!(!is_active_tool_maximized());
                toggle_maximize_active_tool();
                assert_eq!(maximized_edge(), None);
            }
            bookmarks.set_mode(Mode::Dock);

            // Distraction-free layout disables all maximize entry points cleanly without losing placements.
            set_active_tool(Some(project));
            crate::store::toggle_distraction_free();
            assert!(!can_maximize_active_tool());
            assert!(!is_active_tool_maximized());
            assert!(!is_tool_maximized(project));
            assert_eq!(
                maximize_availability_for(Some(project)),
                MaximizeAvailability::Inactive
            );
            assert_eq!(
                maximize_availability_in(Some(project)),
                MaximizeAvailability::Inactive
            );
            let df_menu = menu_state();
            assert_eq!(df_menu.maximize, MaximizeAvailability::Inactive);
            assert!(!df_menu.maximized);
            toggle_maximize_active_tool();
            toggle_maximize_tool(project);
            assert_eq!(maximized_edge(), None);
            crate::store::toggle_distraction_free();
            assert!(can_maximize_active_tool());
            assert_eq!(menu_state().maximize, MaximizeAvailability::Enabled);
            assert_eq!(size(Slot::LeftTop), Some(294.));
            assert!((split(Slot::LeftTop) - 0.39).abs() < 0.001);

            text("active-maximize-unit-ok")
        }

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ActiveMaximizeDockHarness,
        >());
        nsh_testing::Headless::start(config)
            .expect("active tool maximize store tests")
            .wait_for("active-maximize-unit-ok")
    }

    #[test]
    fn move_active_to_traverses_six_slots_guards_current_and_distraction_free() -> Result<(), String>
    {
        #[component]
        fn MoveToDockHarness() -> impl IntoElement {
            let project = Tool::Left(LeftToolTab::Project);
            let bookmarks = Tool::Left(LeftToolTab::Bookmarks);
            let previewer = Tool::Right(RightPanelTab::Previewer);

            assert_eq!(active_tool(), None);
            assert_eq!(menu_state().slot, None);
            for (slot, _) in LOCATIONS {
                assert!(!can_move_active_to(slot));
            }
            move_active_to(Slot::RightTop);
            assert_eq!(project.slot(), Slot::LeftTop);

            bookmarks.set_mode(Mode::Dock);
            assert_eq!(menu_state().slot, Some(bookmarks.slot()));
            assert!(!can_move_active_to(bookmarks.slot()));

            // Traverse all 6 slots cleanly while guarding against redundant move to current slot.
            for (target, _) in LOCATIONS {
                let prev = bookmarks.slot();
                if target != prev {
                    assert!(can_move_active_to(target));
                    move_active_to(target);
                    assert_eq!(bookmarks.slot(), target);
                    assert!(bookmarks.visible());
                    assert_eq!(bookmarks.mode(), Mode::Dock);
                    assert_eq!(active_tool(), Some(bookmarks));
                    assert_eq!(menu_state().slot, Some(target));
                    assert!(!can_move_active_to(target));
                    assert!(can_move_active_to(prev));
                    assert!(focus_request().is_some_and(|(t, _)| t == bookmarks));
                }
            }
            // Return to LeftTop from RightTop so LeftTop target is explicitly verified too.
            move_active_to(Slot::LeftTop);
            assert_eq!(bookmarks.slot(), Slot::LeftTop);
            assert!(!can_move_active_to(Slot::LeftTop));

            // Returning focus to editor disables all 6 Move to targets and sets menu slot to None.
            set_active_tool(None);
            assert_eq!(menu_state().slot, None);
            for (slot, _) in LOCATIONS {
                assert!(!can_move_active_to(slot));
            }

            // Detached/Float or DockUnpinned tools still respect current slot and dock on move.
            previewer.set_mode(Mode::Float);
            let float_slot = previewer.slot();
            assert!(!can_move_active_to(float_slot));
            let dock_target = Slot::BottomLeft;
            assert!(can_move_active_to(dock_target));
            move_active_to(dock_target);
            assert_eq!(previewer.slot(), dock_target);
            assert_eq!(previewer.mode(), Mode::Dock);
            assert!(previewer.visible());

            // Distraction Free Mode disables Move to menu state and commands despite preserved ActiveTool.
            crate::store::toggle_distraction_free();
            assert_eq!(menu_state().slot, None);
            for (slot, _) in LOCATIONS {
                assert!(!can_move_active_to(slot));
            }
            move_active_to(Slot::RightTop);
            assert_eq!(previewer.slot(), dock_target);
            crate::store::toggle_distraction_free();
            assert_eq!(menu_state().slot, Some(dock_target));
            assert!(can_move_active_to(Slot::RightTop));

            text("move-to-unit-ok")
        }

        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MoveToDockHarness>());
        nsh_testing::Headless::start(config)
            .expect("move to dock unit tests")
            .wait_for("move-to-unit-ok")
    }
}
