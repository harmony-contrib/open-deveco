//! Standalone left-sidebar Programming Agent availability, first-use
//! agreement and independent data-analysis opt-in. Nothing is uploaded or
//! executed before the user accepts the agreement and submits a task.

use super::*;
use crate::services::app_services;
use open_deveco_core::ai::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Agreement,
    Declined,
    Supported,
    NotConfigured,
    ServiceUnavailable,
}

#[derive(Clone, Copy, Default)]
struct UiState {
    declined: bool,
}

fn ui() -> Signal<UiState> {
    crate::projects::local::<UiState>()
}

pub(crate) fn agreement_accepted() -> bool {
    state().with(|s| s.preferences.programming_agent.agreement_accepted)
}

pub(crate) fn data_analysis_enabled() -> bool {
    state().with(|s| s.preferences.programming_agent.data_analysis_enabled)
}

pub(crate) fn accept_agreement() {
    quick_preference(|prefs| prefs.programming_agent.agreement_accepted = true);
    ui().update(|state| state.declined = false);
}

/// Declining only releases the agreement view. It never edits AI settings or
/// the independent data-analysis preference.
pub(crate) fn decline_agreement() {
    ui().update(|state| state.declined = true);
}

pub(crate) fn review_agreement() {
    ui().update(|state| state.declined = false);
}

/// A fresh attempt to open the tool window starts at the agreement again.
pub(crate) fn reset_declined() {
    ui().update(|state| state.declined = false);
}

pub(crate) fn toggle_data_analysis() {
    let enabled = data_analysis_enabled();
    quick_preference(|prefs| prefs.programming_agent.data_analysis_enabled = !enabled);
}

/// Name of the provider configured in AI Assistant, without exposing
/// credentials or claiming a proprietary agent service.
pub(crate) fn provider_summary() -> String {
    let settings = crate::store::ai::settings();
    let model = settings.model.trim();
    if !settings.enabled {
        return nsh_core::t!("programming_agent.provider_not_configured");
    }
    let kind = match settings.provider {
        Provider::OpenAi => "OpenAI",
        Provider::Anthropic => "Anthropic",
        Provider::Ollama => "Ollama",
    };
    if model.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind} · {model}")
    }
}

pub(crate) fn status() -> Status {
    if !agreement_accepted() {
        return if ui().with(|state| state.declined) {
            Status::Declined
        } else {
            Status::Agreement
        };
    }
    // Subscribe to assistant configuration changes without altering the chat
    // or opening any connection.
    let settings = crate::store::ai::settings();
    let Some(service) = app_services().ai else {
        return Status::ServiceUnavailable;
    };
    if !settings.enabled {
        return Status::NotConfigured;
    }
    if service.provider().is_ok() {
        Status::Supported
    } else {
        Status::ServiceUnavailable
    }
}
