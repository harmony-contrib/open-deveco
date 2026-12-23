//! Read-only skill catalog lookup for the assistant Skills page.
use crate::services::app_services;
use open_deveco_core::ai::AssistantSkill;

/// Query the configured assistant backend for locally discovered skills.
/// Returning an empty catalog when no backend is injected keeps the page's
/// configuration guidance visible instead of treating browsing as an error.
pub(crate) fn list() -> Result<Vec<AssistantSkill>, String> {
    let root = crate::store::current_project_root();
    let root = (!root.as_os_str().is_empty()).then_some(root);
    match app_services().ai {
        Some(service) => service
            .skills(root.as_deref())
            .map_err(|error| error.to_string()),
        None => Ok(Vec::new()),
    }
}
