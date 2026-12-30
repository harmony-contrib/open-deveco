//! Window-scoped loading overlay state for long-running background operations.
use nsh_core::prelude::*;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct LoadingState {
    pub(crate) active: bool,
    pub(crate) title: SharedString,
    pub(crate) detail: SharedString,
    /// Optional progress percentage in `0..=100`.
    pub(crate) percent: Option<u8>,
}

fn slot() -> Signal<LoadingState> {
    crate::projects::local::<LoadingState>()
}

pub(crate) fn is_open() -> bool {
    slot().with(|s| s.active)
}

pub(crate) fn current() -> LoadingState {
    slot().with(Clone::clone)
}

pub(crate) fn begin(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    percent: Option<u8>,
) {
    let next = LoadingState {
        active: true,
        title: title.into(),
        detail: detail.into(),
        percent: percent.map(|p| p.min(100)),
    };
    if slot().with_untracked(|s| *s != next) {
        slot().set(next);
    }
}

pub(crate) fn update(detail: impl Into<SharedString>, percent: Option<u8>) {
    let detail = detail.into();
    let percent = percent.map(|p| p.min(100));
    if slot().with_untracked(|s| s.active && (s.detail != detail || s.percent != percent)) {
        slot().update(|s| {
            s.detail = detail;
            s.percent = percent;
        });
    }
}

pub(crate) fn finish() {
    if slot().with_untracked(|s| s.active) {
        slot().set(LoadingState::default());
    }
}
