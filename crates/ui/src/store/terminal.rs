//! Stable tab keys keep the Ghostty surface and PTY together across dock switches.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{
    BottomTab, active_bottom_tab, current_project_root, show_bottom_panel, toggle_bottom_panel,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    pub id: u64,
    pub cwd: Arc<Path>,
    pub generation: u64,
    pub shell: Option<Arc<Path>>,
    pub number: usize,
}

#[derive(Clone, Default)]
struct Tabs {
    last_id: u64,
    active: Option<u64>,
    tabs: Vec<Tab>,
}

impl Tabs {
    fn add(&mut self, cwd: PathBuf, shell: Option<PathBuf>) {
        self.last_id += 1;
        self.active = Some(self.last_id);
        let number = self
            .tabs
            .iter()
            .filter(|tab| tab.shell.as_deref() == shell.as_deref())
            .map(|tab| tab.number)
            .max()
            .unwrap_or(0)
            + 1;
        self.tabs.push(Tab {
            id: self.last_id,
            cwd: cwd.into(),
            generation: 0,
            shell: shell.map(Into::into),
            number,
        });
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
    show_bottom_panel() && active_bottom_tab() == BottomTab::Terminal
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

pub(crate) fn restart() {
    crate::projects::local::<Tabs>().update(|s| {
        if let Some(tab) = s.tabs.iter_mut().find(|tab| Some(tab.id) == s.active) {
            tab.generation += 1;
        }
    });
}

pub(crate) fn close(id: u64) {
    crate::projects::local::<Tabs>().update(|s| s.remove(id));
    if active().is_none() && visible() {
        toggle_bottom_panel();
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
