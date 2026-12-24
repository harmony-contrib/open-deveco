//! A tool keeps its identity when it moves. Its origin determines which
//! commands operate on it, its slot determines which other tool it replaces.
use super::editor::CompactPane;
use super::*;
use crate::icons::Lucide;
pub(crate) use open_deveco_core::{DockMode as Mode, DockSlot as Slot};
use open_deveco_core::{ToolPlacement, WorkspaceDock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Left(LeftToolTab),
    Bottom(BottomTab),
    Right(RightPanelTab),
    Ohpm,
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

pub(crate) fn tools() -> impl Iterator<Item = Tool> {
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

fn side(slot: Slot) -> Option<CompactPane> {
    match slot {
        Slot::LeftTop | Slot::LeftBottom => Some(CompactPane::Left),
        Slot::RightTop | Slot::RightBottom => Some(CompactPane::Right),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
struct ActiveTool(Option<Tool>);

pub(crate) fn active_tool() -> Option<Tool> {
    crate::projects::local::<ActiveTool>()
        .with(|active| active.0)
        .filter(|tool| tool.visible())
}

pub(crate) fn set_active_tool(tool: Option<Tool>) {
    crate::projects::local::<ActiveTool>().set(ActiveTool(tool));
}

pub(crate) fn clear_active_tool(tool: Tool) {
    let active = crate::projects::local::<ActiveTool>();
    if active.with_untracked(|active| active.0 == Some(tool)) {
        active.set(ActiveTool(None));
    }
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

impl Tool {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Left(t) => t.i18n_key(),
            Self::Right(t) => t.i18n_key(),
            Self::Bottom(t) => t.i18n_key(),
            Self::Ohpm => "tabs.ohpm",
        }
    }
    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::Left(t) => t.icon(),
            Self::Right(t) => t.icon(),
            Self::Bottom(t) => t.icon(),
            Self::Ohpm => Lucide::Package,
        }
    }
    fn home(self) -> Slot {
        match self {
            Self::Left(_) => Slot::LeftTop,
            // Keep screen controls on the left bottom rail so they can coexist
            // with the right-side device file browser and preview tools.
            Self::Bottom(BottomTab::ScreenMirroring) => Slot::LeftBottom,
            Self::Right(RightPanelTab::DeviceFiles) => Slot::RightBottom,
            Self::Right(_) => Slot::RightTop,
            Self::Bottom(_) => Slot::BottomLeft,
            Self::Ohpm => Slot::RightTop,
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
            s.dock.recent.retain(|t| *t != self);
            if !s.dock.removed.contains(&self) {
                s.dock.removed.push(self);
            }
        });
        if self == Self::Ohpm {
            super::ohpm::closed();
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
pub(super) struct Layout {
    pub(super) saved: WorkspaceDock,
    open: Vec<Tool>,
    recent: Vec<Tool>,
    removed: Vec<Tool>,
    grouped_tabs: std::collections::HashSet<String>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            saved: Default::default(),
            open: vec![Tool::Left(LeftToolTab::Project)],
            recent: vec![],
            removed: vec![],
            grouped_tabs: Default::default(),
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
        (self.placement(t).mode == Mode::Dock).then(|| self.slot(t))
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
        saved
    }
    pub(super) fn restore(mut saved: WorkspaceDock) -> Self {
        let ids = std::mem::take(&mut saved.open);
        let mut seen = std::collections::HashSet::new();
        saved
            .order
            .retain(|key| tools().any(|tool| tool.key() == key) && seen.insert(key.clone()));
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
        self.maximized_bottom_tab = None;
        self.active_left_tab = LeftToolTab::Project;
        self.active_right_tab = RightPanelTab::Previewer;
        self.active_bottom_tab = BottomTab::BuildOutput;
        // The most recently shown tool on each edge is last in the snapshot.
        for &tool in &self.dock.open {
            match tool {
                Tool::Left(t) => self.active_left_tab = t,
                Tool::Right(t) => self.active_right_tab = t,
                Tool::Bottom(t) => self.active_bottom_tab = t,
                Tool::Ohpm => {}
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
        if let (Some(shown), Some(pane)) =
            (&mut self.compact_pane, self.dock.docked(t).and_then(side))
        {
            *shown = pane;
        }
        match t {
            Tool::Left(t) => self.active_left_tab = t,
            Tool::Right(t) => self.active_right_tab = t,
            Tool::Bottom(t) => self.active_bottom_tab = t,
            Tool::Ohpm => {}
        }
        self.maximized_bottom_tab = None;
        self.dock.removed.retain(|&x| x != t);
        if !self.dock.recent.contains(&t) {
            self.dock.recent.push(t);
        }
        self.dock.show(t);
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
        if self.maximized_bottom_tab.map(Tool::Bottom) == Some(t) {
            self.maximized_bottom_tab = None;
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
    if dragged.slot() == slot && dragged.mode() == Mode::Dock {
        return;
    }
    dragged.move_to(slot);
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

fn toggle(t: Tool) {
    let opening = !state().with(|s| s.tool_visible(t));
    if opening {
        match t {
            Tool::Right(RightPanelTab::ApplicationAgent) => {
                super::application_agent::reset_declined()
            }
            Tool::Left(LeftToolTab::ProgrammingAgent) => super::programming_agent::reset_declined(),
            Tool::Ohpm => super::ohpm::prepare_open(),
            _ => {}
        }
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
        }
        set_active_tool(Some(t));
    } else {
        clear_active_tool(t);
        if t == Tool::Ohpm {
            super::ohpm::closed();
        }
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

pub(crate) fn bottom_panel_maximized() -> bool {
    state().with(|s| s.maximized_bottom_tab.is_some_and(|t| s.tool_visible(t)))
}
pub(crate) fn toggle_bottom_maximize() {
    let tab = active_bottom_tab();
    state().update(|s| {
        if s.dock
            .docked(Tool::Bottom(tab))
            .is_some_and(|slot| side(slot).is_none())
        {
            s.maximized_bottom_tab = (s.maximized_bottom_tab != Some(tab)).then_some(tab);
        }
    })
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
}
