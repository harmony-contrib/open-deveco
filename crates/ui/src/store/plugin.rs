use super::{FileEntry, state};

/// Editor command snapshots borrow only in-memory entries, never opening a file.
pub(crate) fn plugin_file(index: usize) -> Option<FileEntry> {
    state().with(|s| s.files.get(index).cloned())
}

pub(crate) fn split_file_index() -> Option<usize> {
    super::pane_file_index(super::GroupId::SPLIT)
}

#[cfg(test)]
pub(crate) fn seed_plugin_editor() {
    use open_deveco_core::LanguageId;
    use std::path::PathBuf;

    state().update(|s| {
        s.screen = super::AppScreen::Workspace;
        s.files = ["active.ets", "inactive.rs"]
            .into_iter()
            .map(|name| FileEntry {
                full_path: PathBuf::from(name),
                path: name.into(),
                display_name: name.into(),
                content: Some("abc".into()),
                language: LanguageId::ArkTs,
                dirty: false,
                pinned: false,
            })
            .collect();
        s.open_tabs = vec![0, 1];
        s.active_file_index = Some(0);
    });
}

#[cfg(test)]
pub(crate) fn seed_plugin_editor_arkts(content: &str) {
    seed_plugin_editor();
    let content: nsh_core::prelude::SharedString = content.to_owned().into();
    state().update(move |s| {
        if let Some(file) = s.files.first_mut() {
            file.content = Some(content);
        }
    });
}
