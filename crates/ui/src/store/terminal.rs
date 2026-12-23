//! Stable tab keys keep the Ghostty surface and PTY together across dock switches.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{BottomTab, current_project_root, select_bottom_stripe_tab};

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
    fn close_pane(&mut self) {
        let Some(tab) = self.selected() else {
            return;
        };
        if let Some(focus) = tab.layout.remove(tab.focus) {
            tab.panes.retain(|p| p.id != tab.focus);
            tab.focus = focus;
        } else {
            let group = tab.id;
            self.remove(group);
        }
    }

    fn remove(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|tab| tab.id);
        }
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
pub(crate) fn restart() {
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(p) = s.selected().and_then(Tab::current) {
            p.generation += 1;
        }
    });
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
    crate::projects::local::<Tabs>().update(Tabs::close_pane);
    if active().is_none() && visible() {
        select_bottom_stripe_tab(BottomTab::Terminal);
    }
}

pub(crate) fn close(id: u64) {
    crate::projects::local::<Tabs>().update(|s| s.remove(id));
    if active().is_none() && visible() {
        select_bottom_stripe_tab(BottomTab::Terminal);
    }
}

pub(crate) fn reset() {
    // Do not reuse keys if a project switch batches removal and creation.
    crate::projects::local::<Tabs>().update(|s| {
        s.tabs.clear();
        s.active = None;
    });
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
