//! Standalone Application Agent availability and first-use agreement.
//! The agreement is stored apart from AI Assistant settings and nothing is
//! sent to the configured provider before the user explicitly accepts it.

use super::*;
use crate::services::app_services;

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
    state().with(|s| s.preferences.application_agent.agreement_accepted)
}

pub(crate) fn accept_agreement() {
    quick_preference(|prefs| prefs.application_agent.agreement_accepted = true);
    ui().update(|state| state.declined = false);
}

/// Declining only releases the agreement view. It never edits AI settings.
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
