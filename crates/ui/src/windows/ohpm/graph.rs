//! The OHPM package window reuses the shared OHPM Index panel.
use crate::panels::ohpm_index;
use nsh_core::prelude::*;

pub(super) fn visible() -> bool {
    super::local_state().with(|s| s.graph)
}
pub(super) fn show(active: bool) {
    super::local_state().update(|s| s.graph = active);
}
pub(super) fn reset_workspace() {
    ohpm_index::reset_workspace();
}
pub(super) fn body() -> impl IntoElement {
    ohpm_index::body()
}
