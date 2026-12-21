//! Transient notifications share a bounded, session-only timeline.
use nsh_base::{ToastManager, ToastMotion, ToastOptions, ToastTransitionStatus};
use nsh_core::{
    prelude::*,
    time::{Instant, now},
};
use std::{collections::VecDeque, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Output,
    Toolchain,
    LanguageToolchain,
    ArkUiX,
    Git,
    CopyGuideLink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub id: u64,
    pub level: Level,
    pub message: SharedString,
    pub count: u32,
    pub timestamp: chrono::DateTime<chrono::Local>,
    pub time: SharedString,
    pub full_time: SharedString,
    pub action: Option<Action>,
}

fn format_times(recorded_at: chrono::DateTime<chrono::Local>) -> (SharedString, SharedString) {
    (
        recorded_at.format("%H:%M").to_string().into(),
        recorded_at.format("%Y-%m-%d %H:%M:%S").to_string().into(),
    )
}

#[derive(Clone)]
struct Center {
    manager: ToastManager<u64, Notice>,
    history: VecDeque<Notice>,
    serial: u64,
    paused: bool,
}

impl Default for Center {
    fn default() -> Self {
        Self {
            manager: ToastManager::new(ToastMotion::sonner()),
            history: VecDeque::new(),
            serial: 0,
            paused: false,
        }
    }
}

impl Center {
    fn add(&mut self, level: Level, message: SharedString, action: Option<Action>, at: Instant) {
        self.add_at(level, message, action, at, chrono::Local::now());
    }

    fn add_at(
        &mut self,
        level: Level,
        message: SharedString,
        action: Option<Action>,
        at: Instant,
        recorded_at: chrono::DateTime<chrono::Local>,
    ) {
        // Only a live duplicate coalesces. A retry after dismissal is a new event.
        let duplicate = self
            .manager
            .iter()
            .find(|(_, n, phase)| {
                *phase != ToastTransitionStatus::Ending
                    && n.level == level
                    && n.message == message
                    && n.action == action
            })
            .map(|(_, n, _)| n.clone());
        let (time, full_time) = format_times(recorded_at);
        let notice = if let Some(mut n) = duplicate {
            self.history.retain(|old| old.id != n.id);
            n.count += 1;
            n.timestamp = recorded_at;
            n.time = time;
            n.full_time = full_time;
            n
        } else {
            self.serial += 1;
            Notice {
                id: self.serial,
                level,
                message,
                count: 1,
                timestamp: recorded_at,
                time,
                full_time,
                action,
            }
        };
        self.history.push_front(notice.clone());
        self.history.truncate(100);
        let seconds = if level == Level::Error { 9 } else { 5 };
        self.manager.push(
            notice.id,
            notice,
            ToastOptions::timeout(Some(Duration::from_secs(seconds))),
            at,
        );
    }
}

pub(crate) fn post(level: Level, message: impl Into<SharedString>, action: Option<Action>) {
    let message = message.into();
    if !message.trim().is_empty() {
        crate::projects::local::<Center>().update(|c| c.add(level, message, action, now()));
    }
}

#[cfg(test)]
pub(crate) fn post_at(
    level: Level,
    message: impl Into<SharedString>,
    action: Option<Action>,
    recorded_at: chrono::DateTime<chrono::Local>,
) {
    let message = message.into();
    if !message.trim().is_empty() {
        crate::projects::local::<Center>()
            .update(|c| c.add_at(level, message, action, now(), recorded_at));
    }
}

pub(crate) fn job(success: bool, cancelled: bool, message: SharedString) {
    let level = if cancelled {
        Level::Info
    } else if success {
        Level::Success
    } else {
        Level::Error
    };
    post(level, message, Some(Action::Output));
}

pub(crate) fn picker_error(detail: impl std::fmt::Display) {
    post(
        Level::Warning,
        format!("{} · {detail}", nsh_core::t!("interaction.picker")),
        None,
    );
}

pub(crate) fn start_clock() {
    let center = crate::projects::local::<Center>();
    let running = computed(move || center.with(|c| !c.manager.is_empty()));
    effect(move || {
        if running.get() {
            set_interval(Duration::from_millis(100), move || {
                center.update(|c| {
                    c.manager.advance(now(), c.paused);
                });
            });
        }
    });
}

pub(crate) fn live() -> Vec<(Notice, ToastTransitionStatus)> {
    crate::projects::local::<Center>().with(|c| {
        c.manager
            .visible(3)
            .map(|(_, n, s)| (n.clone(), s))
            .collect()
    })
}
pub(crate) fn history() -> Vec<Notice> {
    crate::projects::local::<Center>().with(|c| c.history.iter().cloned().collect())
}
pub(crate) fn pause(paused: bool) {
    crate::projects::local::<Center>().update(|c| c.paused = paused);
}
pub(crate) fn dismiss(id: u64) {
    crate::projects::local::<Center>().update(|c| {
        c.manager.dismiss(&id, now());
        c.paused = false;
    });
}
pub(crate) fn clear() {
    crate::projects::local::<Center>().update(|c| {
        c.manager.dismiss_all(now());
        c.history.clear();
        c.paused = false;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_pause_dismiss_and_retention() {
        let mut center = Center::default();
        let start = now();
        for _ in 0..2 {
            center.add(Level::Error, "build".into(), Some(Action::Output), start);
        }
        assert_eq!(center.history.len(), 1);
        assert_eq!(center.history[0].count, 2);
        center.add(Level::Success, "build".into(), None, start);
        let m = &mut center.manager;
        m.advance(start + Duration::from_secs(1), false);
        m.advance(start + Duration::from_secs(20), true);
        assert_eq!(m.len(), 2);
        m.dismiss(&1, start + Duration::from_secs(20));
        m.advance(start + Duration::from_secs(21), false);
        assert!(m.get(&1).is_none());
        assert!(m.get(&2).is_some());
        m.advance(start + Duration::from_secs(28), false);
        m.advance(start + Duration::from_secs(29), false);
        assert!(m.is_empty());
        assert_eq!(center.history.len(), 2);
        for i in 0..102 {
            center.add(
                Level::Info,
                i.to_string().into(),
                None,
                start + Duration::from_secs(30),
            );
        }
        assert_eq!(center.history.len(), 100);
        assert_eq!(center.history[0].message.as_str(), "101");
    }

    #[test]
    fn cross_day_notices_keep_full_timestamp_and_duplicates_update_it() {
        use chrono::TimeZone;

        let day1 = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 9, 15, 10)
            .single()
            .expect("valid local timestamp");
        let day2 = chrono::Local
            .with_ymd_and_hms(2026, 12, 21, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        let updated = chrono::Local
            .with_ymd_and_hms(2026, 12, 21, 9, 16, 5)
            .single()
            .expect("valid local timestamp");

        let mut center = Center::default();
        let start = now();
        center.add_at(Level::Info, "sync alpha".into(), None, start, day1);
        center.add_at(Level::Warning, "sync beta".into(), None, start, day2);

        assert_eq!(center.history.len(), 2);
        assert_eq!(center.history[0].time.as_str(), "09:15");
        assert_eq!(center.history[1].time.as_str(), "09:15");
        assert_eq!(center.history[0].full_time.as_str(), "2026-12-21 09:15:42");
        assert_eq!(center.history[1].full_time.as_str(), "2026-12-20 09:15:10");
        assert_eq!(center.history[0].timestamp, day2);
        assert_eq!(center.history[1].timestamp, day1);
        assert_ne!(center.history[0].full_time, center.history[1].full_time);

        // Coalescing a live duplicate updates its full timestamp to the latest event.
        center.add_at(Level::Warning, "sync beta".into(), None, start, updated);
        assert_eq!(center.history.len(), 2);
        assert_eq!(center.history[0].count, 2);
        assert_eq!(center.history[0].timestamp, updated);
        assert_eq!(center.history[0].time.as_str(), "09:16");
        assert_eq!(center.history[0].full_time.as_str(), "2026-12-21 09:16:05");
    }
}
