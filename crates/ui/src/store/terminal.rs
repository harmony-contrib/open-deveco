//! Stable tab keys keep the Ghostty surface and PTY together across dock switches.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nsh_core::prelude::{SharedString, Signal};
use open_deveco_core::TerminalService;

use super::{BottomTab, current_project_root, select_bottom_stripe_tab};

const MAX_HISTORY_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub(crate) struct PaneSession {
    pub pty_id: Option<u64>,
    pub service: Arc<dyn TerminalService>,
    pub history: Vec<u8>,
    pub exited: Option<SharedString>,
}

impl PaneSession {
    fn close_pty(&mut self) {
        if let Some(id) = self.pty_id.take()
            && let Err(err) = self.service.close_session(id)
        {
            log::warn!("Failed to close PTY #{id}: {err}");
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pane {
    pub id: u64,
    pub group: u64,
    pub generation: u64,
    pub cwd: Arc<Path>,
    pub shell: Option<Arc<Path>>,
    pub device: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Direction {
    Right,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Layout {
    Leaf(u64),
    Pair {
        key: u64,
        axis: Direction,
        weight: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}
impl Layout {
    fn split(&mut self, active: u64, id: u64, axis: Direction) -> bool {
        match self {
            Self::Leaf(i) if *i == active => {
                *self = Self::Pair {
                    key: id,
                    axis,
                    weight: 0.5,
                    first: Box::new(Self::Leaf(active)),
                    second: Box::new(Self::Leaf(id)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Pair { first, second, .. } => {
                first.split(active, id, axis) || second.split(active, id, axis)
            }
        }
    }
    fn first(&self) -> u64 {
        match self {
            Self::Leaf(i) => *i,
            Self::Pair { first, .. } => first.first(),
        }
    }
    // Remove one leaf and promote its sibling without replacing the sibling's PTY.
    fn remove(&mut self, id: u64) -> Option<u64> {
        let Self::Pair { first, second, .. } = self else {
            return None;
        };
        if **first == Self::Leaf(id) {
            *self = (**second).clone();
        } else if **second == Self::Leaf(id) {
            *self = (**first).clone();
        } else {
            return first.remove(id).or_else(|| second.remove(id));
        }
        Some(self.first())
    }
    fn resize(&mut self, key: u64, value: f32) {
        if let Self::Pair {
            key: id,
            first,
            second,
            weight,
            ..
        } = self
        {
            if *id == key {
                *weight = value.clamp(0.1, 0.9);
            } else {
                first.resize(key, value);
                second.resize(key, value);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    pub id: u64,
    pub cwd: Arc<Path>,
    pub shell: Option<Arc<Path>>,
    pub number: usize,
    pub device: Option<String>,
    title: Option<String>,
    focus: u64,
    layout: Layout,
    panes: Vec<Pane>,
}

impl Tab {
    fn label(&self) -> String {
        if let Some(name) = &self.title {
            return name.clone();
        }
        let title = if self.device.is_some() {
            nsh_core::t!("terminal.hdc")
        } else {
            self.shell
                .as_deref()
                .and_then(|s| s.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| nsh_core::t!("terminal.local"))
        };
        if self.number == 1 {
            title
        } else {
            format!("{title} ({})", self.number)
        }
    }
    fn current(&mut self) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == self.focus)
    }
}

#[derive(Clone, Default)]
struct Tabs {
    last_id: u64,
    active: Option<u64>,
    tabs: Vec<Tab>,
    sessions: BTreeMap<(u64, u64), PaneSession>,
}
impl Tabs {
    fn add(&mut self, cwd: PathBuf, shell: Option<PathBuf>) {
        self.launch(cwd, shell, None);
    }
    fn launch(&mut self, cwd: PathBuf, shell: Option<PathBuf>, device: Option<String>) {
        self.last_id += 1;
        let id = self.last_id;
        self.active = Some(id);
        let number = self
            .tabs
            .iter()
            .filter(|t| {
                t.shell.as_deref() == shell.as_deref() && t.device.is_some() == device.is_some()
            })
            .map(|t| t.number)
            .max()
            .unwrap_or(0)
            + 1;
        let pane = Pane {
            id,
            group: id,
            cwd: cwd.into(),
            generation: 0,
            shell: shell.map(Into::into),
            device,
        };
        self.tabs.push(Tab {
            id,
            cwd: pane.cwd.clone(),
            shell: pane.shell.clone(),
            device: pane.device.clone(),
            number,
            title: None,
            focus: id,
            layout: Layout::Leaf(id),
            panes: vec![pane],
        });
    }
    fn selected(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| Some(t.id) == self.active)
    }
    fn split(&mut self, axis: Direction) {
        let next = self.last_id + 1;
        let Some(tab) = self.selected() else {
            return;
        };
        let Some(mut pane) = tab.current().cloned() else {
            return;
        };
        if !tab.layout.split(pane.id, next, axis) {
            return;
        }
        pane.id = next;
        pane.generation = 0;
        tab.panes.push(pane);
        tab.focus = next;
        self.last_id = next;
    }
    fn take_session(&mut self, pane_id: u64) -> Vec<PaneSession> {
        let keys: Vec<(u64, u64)> = self
            .sessions
            .keys()
            .copied()
            .filter(|(id, _)| *id == pane_id)
            .collect();
        keys.into_iter()
            .filter_map(|k| self.sessions.remove(&k))
            .collect()
    }
    fn close_pane(&mut self) -> Vec<PaneSession> {
        let Some(tab) = self.selected() else {
            return Vec::new();
        };
        let target = tab.focus;
        if let Some(focus) = tab.layout.remove(target) {
            tab.panes.retain(|p| p.id != target);
            tab.focus = focus;
            self.take_session(target)
        } else {
            let group = tab.id;
            self.remove(group)
        }
    }

    fn remove(&mut self, id: u64) -> Vec<PaneSession> {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return Vec::new();
        };
        let removed = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|tab| tab.id);
        }
        removed
            .panes
            .into_iter()
            .flat_map(|p| self.take_session(p.id))
            .collect()
    }
}

pub(crate) fn visible() -> bool {
    BottomTab::Terminal.visible()
}

pub(crate) fn tabs() -> Vec<Tab> {
    crate::projects::local::<Tabs>().with(|s| s.tabs.clone())
}

pub(crate) fn active() -> Option<u64> {
    crate::projects::local::<Tabs>().with(|s| s.active)
}

pub(crate) fn select(id: u64) {
    crate::projects::local::<Tabs>().update(|s| s.active = Some(id));
}

pub(crate) fn open(cwd: PathBuf) {
    crate::projects::local::<Tabs>().update(|s| s.add(cwd, None));
}

pub(crate) fn open_shell(shell: PathBuf) {
    let cwd = current_project_root();
    crate::projects::local::<Tabs>().update(|s| s.add(cwd, Some(shell)));
}

pub(crate) fn new_session() {
    open(current_project_root());
}

pub(crate) fn open_device() {
    if let Some(device) = super::selected_device_id() {
        open_device_for(device);
    }
}
pub(crate) fn open_device_for(device: String) {
    let cwd = current_project_root();
    crate::projects::local::<Tabs>().update(|s| s.launch(cwd, None, Some(device)));
}
pub(crate) fn pane_list() -> Vec<Pane> {
    crate::projects::local::<Tabs>().with(|s| {
        s.tabs
            .iter()
            .flat_map(|t| t.panes.iter().cloned())
            .collect()
    })
}
pub(crate) fn label(id: u64) -> String {
    crate::projects::local::<Tabs>().with(|s| {
        s.tabs
            .iter()
            .find(|t| t.id == id)
            .map(Tab::label)
            .unwrap_or_default()
    })
}
pub(crate) fn rename(id: u64, value: &str) {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return;
    }
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
            tab.title = Some(value.to_owned());
        }
    });
}
pub(crate) fn layout() -> Option<Layout> {
    crate::projects::local::<Tabs>().with(|s| {
        s.tabs
            .iter()
            .find(|t| Some(t.id) == s.active)
            .map(|t| t.layout.clone())
    })
}
pub(crate) fn focused() -> Option<u64> {
    crate::projects::local::<Tabs>().with(|s| {
        s.tabs
            .iter()
            .find(|t| Some(t.id) == s.active)
            .map(|t| t.focus)
    })
}
pub(crate) fn focus(id: u64) {
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(t) = s.selected()
            && t.panes.iter().any(|p| p.id == id)
        {
            t.focus = id;
        }
    });
}

#[derive(Clone, Copy, Default)]
pub(crate) struct FocusRequest(pub bool);

pub(crate) fn focus_request() -> Signal<FocusRequest> {
    crate::projects::local::<FocusRequest>()
}

pub(crate) fn request_focus() {
    if nsh_core::element::try_os().is_some() {
        focus_request().set(FocusRequest(true));
    }
}

pub(crate) fn clear_focus_request() {
    if nsh_core::element::try_os().is_some() {
        focus_request().set(FocusRequest(false));
    }
}
fn close_sessions(mut sessions: Vec<PaneSession>) {
    for session in &mut sessions {
        session.close_pty();
    }
}

pub(crate) fn session(pane_id: u64, generation: u64) -> Option<PaneSession> {
    crate::projects::local::<Tabs>()
        .with_untracked(|s| s.sessions.get(&(pane_id, generation)).cloned())
}

pub(crate) fn attach_session(
    pane_id: u64,
    generation: u64,
    pty_id: u64,
    service: Arc<dyn TerminalService>,
) {
    crate::projects::local::<Tabs>().update(|s| {
        s.sessions.insert(
            (pane_id, generation),
            PaneSession {
                pty_id: Some(pty_id),
                service,
                history: Vec::new(),
                exited: None,
            },
        );
    });
}

pub(crate) fn record_output(pane_id: u64, generation: u64, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(entry) = s.sessions.get_mut(&(pane_id, generation)) {
            entry.history.extend_from_slice(bytes);
            if entry.history.len() > MAX_HISTORY_BYTES {
                let drop_len = entry.history.len() - MAX_HISTORY_BYTES;
                entry.history.drain(..drop_len);
            }
        }
    });
}

pub(crate) fn mark_exited(pane_id: u64, generation: u64, message: SharedString) {
    let mut to_close = None;
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(entry) = s.sessions.get_mut(&(pane_id, generation)) {
            to_close = entry.pty_id.take().map(|id| (id, entry.service.clone()));
            entry.exited = Some(message);
        }
    });
    if let Some((id, service)) = to_close
        && let Err(err) = service.close_session(id)
    {
        log::warn!("Failed to close PTY #{id}: {err}");
    }
}

pub(crate) fn restart() {
    let mut removed = Vec::new();
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(p) = s.selected().and_then(Tab::current) {
            let key = (p.id, p.generation);
            p.generation += 1;
            if let Some(entry) = s.sessions.remove(&key) {
                removed.push(entry);
            }
        }
    });
    close_sessions(removed);
}
pub(crate) fn split(axis: Direction) {
    crate::projects::local::<Tabs>().update(|s| s.split(axis));
}
pub(crate) fn resize(id: u64, weight: f32) {
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(tab) = s.selected() {
            tab.layout.resize(id, weight);
        }
    });
}
pub(crate) fn close_pane() {
    let mut removed = Vec::new();
    crate::projects::local::<Tabs>().update(|s| {
        removed = s.close_pane();
    });
    close_sessions(removed);
    if active().is_none() && visible() {
        select_bottom_stripe_tab(BottomTab::Terminal);
    }
}

pub(crate) fn close(id: u64) {
    let mut removed = Vec::new();
    crate::projects::local::<Tabs>().update(|s| {
        removed = s.remove(id);
    });
    close_sessions(removed);
    if active().is_none() && visible() {
        select_bottom_stripe_tab(BottomTab::Terminal);
    }
}

pub(crate) fn reset() {
    // Do not reuse keys if a project switch batches removal and creation.
    let mut removed = Vec::new();
    crate::projects::local::<Tabs>().update(|s| {
        s.tabs.clear();
        s.active = None;
        removed = std::mem::take(&mut s.sessions).into_values().collect();
    });
    close_sessions(removed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_splits_preserve_device_and_promote_remaining_sessions() {
        let mut tabs = Tabs::default();
        tabs.launch("project".into(), None, Some("device".into()));
        tabs.split(Direction::Right);
        tabs.split(Direction::Down);
        let t = &mut tabs.tabs[0];
        assert_eq!(t.focus, 3);
        assert!(
            t.panes
                .iter()
                .all(|p| p.device.as_deref() == Some("device"))
        );
        t.focus = 1;
        tabs.close_pane();
        assert_eq!(tabs.tabs[0].focus, 2);
        tabs.close_pane();
        assert_eq!(tabs.tabs[0].layout, Layout::Leaf(3));
        assert_eq!(tabs.tabs[0].panes[0].group, 1);
        tabs.close_pane();
        assert!(tabs.active.is_none());
    }

    #[test]
    fn closing_one_tab_preserves_neighbor_identity_and_cwd() {
        let mut tabs = Tabs::default();
        for dir in ["project", "a b'c", "third"] {
            tabs.add(dir.into(), None);
        }
        tabs.remove(1);
        assert_eq!(tabs.active, Some(3));
        tabs.remove(3);
        assert_eq!(tabs.active, Some(2));
        assert_eq!(&*tabs.tabs[0].cwd, Path::new("a b'c"));
        tabs.remove(2);
        assert_eq!(tabs.active, None);
    }
}
