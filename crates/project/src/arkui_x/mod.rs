//! ArkUI-X discovery, diagnostics and staged project creation/conversion.
mod assets;
mod runner;
mod scaffold;
mod tools;

use open_deveco_core::{
    CoreError, CoreResult,
    arkui_x::{ArkUiXHealth, ArkUiXPlatforms as Platforms, ArkUiXToolchainSettings as Tools},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) use scaffold::{convert, convert_for, create, validate};
pub(super) use tools::{detect, health};

fn invalid(reason: impl ToString) -> CoreError {
    CoreError::InvalidInput(reason.to_string())
}

fn failed(error: impl ToString) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}

fn check(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(failed("ArkUI-X operation cancelled"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
