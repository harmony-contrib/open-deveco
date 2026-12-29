//! Transient notifications share a bounded history split into actionable
//! suggestions and ordinary timeline records. Do Not Disturb keeps recording
//! events without presenting toast bubbles. Unread records stay pending per
//! project until a mounted Timeline views them.
use nsh_base::{ToastManager, ToastMotion, ToastOptions, ToastTransitionStatus};
use nsh_core::{
    prelude::*,
    time::{Instant, now},
};
use open_deveco_core::plugin::host::PluginNotification;
use std::{
    collections::{BTreeSet, VecDeque},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Level {
    Info,
    Success,
    Warning,
    Error,
}

impl Level {
    pub const ALL: [Self; 4] = [Self::Error, Self::Warning, Self::Info, Self::Success];

    pub fn key(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Info => "interaction.info",
            Self::Success => "interaction.success",
            Self::Warning => "interaction.warning",
            Self::Error => "interaction.error",
        }
    }
}

/// Source bucket shown in the Notifications panel and used by "Don't show again".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NotificationGroup {
    Build,
    Toolchain,
    Git,
    Device,
    Debug,
    Learn,
    Plugins,
    General,
}

impl NotificationGroup {
    pub const ALL: [Self; 8] = [
        Self::Build,
        Self::Toolchain,
        Self::Git,
        Self::Device,
        Self::Debug,
        Self::Learn,
        Self::Plugins,
        Self::General,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Toolchain => "toolchain",
            Self::Git => "git",
            Self::Device => "device",
            Self::Debug => "debug",
            Self::Learn => "learn",
            Self::Plugins => "plugins",
            Self::General => "general",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Build => "interaction.group_build",
            Self::Toolchain => "interaction.group_toolchain",
            Self::Git => "interaction.group_git",
            Self::Device => "interaction.group_device",
            Self::Debug => "interaction.group_debug",
            Self::Learn => "interaction.group_learn",
            Self::Plugins => "interaction.group_plugins",
            Self::General => "interaction.group_general",
        }
    }

    fn from_plugin(group: &str) -> Self {
        match group {
            "build" => Self::Build,
            "toolchain" => Self::Toolchain,
            "git" => Self::Git,
            "device" => Self::Device,
            "debug" => Self::Debug,
            "learn" => Self::Learn,
            "plugins" => Self::Plugins,
            _ => Self::General,
        }
    }

    fn for_action(action: Option<&Action>) -> Self {
        match action {
            None => Self::General,
            Some(action) => match action {
                Action::Output => Self::Build,
                Action::Toolchain | Action::LanguageToolchain | Action::ArkUiX => Self::Toolchain,
                Action::Git => Self::Git,
                Action::CopyGuideLink => Self::Learn,
                Action::Plugin { .. } => Self::Plugins,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Timeline,
    Suggestion,
}

impl NoticeKind {
    fn from_actions(actions: &[Action]) -> Self {
        if actions.is_empty() {
            Self::Timeline
        } else {
            Self::Suggestion
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Output,
    Toolchain,
    LanguageToolchain,
    ArkUiX,
    Git,
    CopyGuideLink,
    Plugin {
        plugin_id: String,
        command: String,
        title: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub id: u64,
    pub level: Level,
    pub group: NotificationGroup,
    pub kind: NoticeKind,
    pub message: SharedString,
    pub count: u32,
    pub timestamp: chrono::DateTime<chrono::Local>,
    pub time: SharedString,
    pub full_time: SharedString,
    pub actions: Vec<Action>,
    pub read: bool,
    pub handled: bool,
}

impl Notice {
    pub(crate) fn is_active_suggestion(&self) -> bool {
        self.kind == NoticeKind::Suggestion && !self.handled
    }
}

#[derive(Clone)]
struct CachedNotificationPrefs(open_deveco_core::NotificationPreferences);

impl Default for CachedNotificationPrefs {
    fn default() -> Self {
        Self(
            crate::services::app_services()
                .project
                .load_preferences()
                .map(|prefs| prefs.notifications)
                .unwrap_or_default(),
        )
    }
}

fn cached_prefs() -> Signal<CachedNotificationPrefs> {
    crate::projects::local::<CachedNotificationPrefs>()
}

/// Keep a per-window copy so notice posting inside state updates never
/// re-enters the main IdeState signal.
pub(crate) fn sync_preferences(prefs: &open_deveco_core::NotificationPreferences) {
    cached_prefs().set(CachedNotificationPrefs(prefs.clone()));
}

#[derive(Clone, Default)]
struct ExpandedNotices(BTreeSet<u64>);

pub(crate) fn is_expanded(id: u64) -> bool {
    crate::projects::local::<ExpandedNotices>().with(|set| set.0.contains(&id))
}

pub(crate) fn toggle_expanded(id: u64) {
    crate::projects::local::<ExpandedNotices>().update(|set| {
        if !set.0.remove(&id) {
            set.0.insert(id);
        }
    });
}

/// Whether transient toast bubbles are suppressed for this workspace.
pub(crate) fn dnd() -> bool {
    cached_prefs().with(|prefs| prefs.0.do_not_disturb)
}

pub(crate) fn set_dnd(enabled: bool) {
    if dnd() == enabled {
        return;
    }
    super::quick_preference(|refs| refs.notifications.do_not_disturb = enabled);
    if enabled {
        crate::projects::local::<Center>().update(|c| {
            c.manager.dismiss_all(now());
            c.paused = false;
        });
    }
}

pub(crate) fn toggle_dnd() {
    set_dnd(!dnd());
}

pub(crate) fn muted(group: NotificationGroup) -> bool {
    cached_prefs().with(|prefs| prefs.0.muted_groups.contains(group.key()))
}

pub(crate) fn set_muted(group: NotificationGroup, muted: bool) {
    if self::muted(group) == muted {
        return;
    }
    super::quick_preference(|prefs| {
        if muted {
            prefs
                .notifications
                .muted_groups
                .insert(group.key().to_owned());
        } else {
            prefs.notifications.muted_groups.remove(group.key());
        }
    });
}

pub(crate) fn toggle_muted(group: NotificationGroup) {
    set_muted(group, !muted(group));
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
    /// Messages shown as new during the currently open Timeline panel.
    fresh: BTreeSet<u64>,
    /// Whether a Timeline panel is mounted and viewing this project's history.
    viewing: bool,
}

impl Default for Center {
    fn default() -> Self {
        Self {
            manager: ToastManager::new(ToastMotion::sonner()),
            history: VecDeque::new(),
            serial: 0,
            paused: false,
            fresh: BTreeSet::new(),
            viewing: false,
        }
    }
}

impl Center {
    #[cfg(test)]
    fn add(
        &mut self,
        group: NotificationGroup,
        level: Level,
        message: SharedString,
        actions: Vec<Action>,
        at: Instant,
    ) {
        self.add_at(
            group,
            level,
            message,
            actions,
            at,
            chrono::Local::now(),
            false,
        );
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn add_at(
        &mut self,
        group: NotificationGroup,
        level: Level,
        message: SharedString,
        actions: Vec<Action>,
        at: Instant,
        recorded_at: chrono::DateTime<chrono::Local>,
        silent: bool,
    ) {
        let kind = NoticeKind::from_actions(&actions);
        self.add_kind_at(
            group,
            level,
            message,
            actions,
            at,
            recorded_at,
            silent,
            kind,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn add_kind_at(
        &mut self,
        group: NotificationGroup,
        level: Level,
        message: SharedString,
        actions: Vec<Action>,
        at: Instant,
        recorded_at: chrono::DateTime<chrono::Local>,
        silent: bool,
        kind: NoticeKind,
    ) {
        let matches = |n: &Notice| {
            n.kind == kind && n.level == level && n.message == message && n.actions == actions
        };
        // Only a live duplicate coalesces. In Do Not Disturb history entries
        // coalesce while unread; a retry after reading is a new event.
        let duplicate = if !silent {
            self.manager
                .iter()
                .find(|(_, n, phase)| *phase != ToastTransitionStatus::Ending && matches(n))
                .map(|(_, n, _)| n.clone())
        } else {
            self.history.iter().find(|n| !n.read && matches(n)).cloned()
        };
        let (time, full_time) = format_times(recorded_at);
        let notice = if let Some(mut n) = duplicate {
            self.history.retain(|old| old.id != n.id);
            n.count += 1;
            n.timestamp = recorded_at;
            n.time = time;
            n.full_time = full_time;
            n.read = false;
            n.handled = false;
            n
        } else {
            self.serial += 1;
            Notice {
                id: self.serial,
                level,
                group,
                kind,
                message,
                count: 1,
                timestamp: recorded_at,
                time,
                full_time,
                actions,
                read: false,
                handled: false,
            }
        };
        self.history.push_front(notice.clone());
        self.history.truncate(100);
        self.fresh
            .retain(|id| self.history.iter().any(|notice| notice.id == *id));
        // A notice that arrives while the Timeline is open is still unread
        // until the next viewing, but marks the new row in the current view.
        if self.viewing {
            self.fresh.insert(notice.id);
        }
        if !silent {
            let seconds = if level == Level::Error { 9 } else { 5 };
            self.manager.push(
                notice.id,
                notice,
                ToastOptions::timeout(Some(Duration::from_secs(seconds))),
                at,
            );
        }
    }

    fn handle(&mut self, id: u64, at: Instant) {
        self.manager.dismiss(&id, at);
        self.paused = false;
        self.fresh.remove(&id);
        if let Some(notice) = self.history.iter_mut().find(|notice| notice.id == id) {
            notice.handled = true;
            notice.read = true;
        }
    }

    /// Mark everything currently unread as read once the Timeline is shown
    /// and remember those rows as new for this viewing session.
    fn mark_viewed(&mut self) {
        if !self.viewing {
            self.viewing = true;
            self.fresh.clear();
        }
        for notice in &mut self.history {
            if !notice.read {
                notice.read = true;
                self.fresh.insert(notice.id);
            }
        }
    }

    fn end_view(&mut self) {
        self.viewing = false;
        self.fresh.clear();
    }

    fn dismiss_toast(&mut self, id: u64, at: Instant) {
        self.manager.dismiss(&id, at);
        self.paused = false;
    }

    fn mark_all_read(&mut self) {
        self.fresh.clear();
        for notice in &mut self.history {
            notice.read = true;
        }
    }

    fn clear(&mut self) {
        self.manager.dismiss_all(now());
        self.history.clear();
        self.fresh.clear();
        self.paused = false;
    }

    fn unread_count(&self) -> usize {
        self.history.iter().filter(|notice| !notice.read).count()
    }
}

fn post_actions_kind(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    actions: Vec<Action>,
    kind: NoticeKind,
) {
    let message = message.into();
    if message.trim().is_empty() || muted(group) {
        return;
    }
    let silent = dnd();
    crate::projects::local::<Center>().update(|c| {
        c.add_kind_at(
            group,
            level,
            message,
            actions,
            now(),
            chrono::Local::now(),
            silent,
            kind,
        )
    });
}

fn post_actions_group(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    actions: Vec<Action>,
) {
    let kind = NoticeKind::from_actions(&actions);
    post_actions_kind(group, level, message, actions, kind);
}

fn plugin_notice(
    notification: PluginNotification,
) -> (NotificationGroup, Level, SharedString, Vec<Action>) {
    let group = NotificationGroup::from_plugin(&notification.group);
    let level = match notification.severity.as_str() {
        "error" => Level::Error,
        "warning" => Level::Warning,
        "success" => Level::Success,
        _ => Level::Info,
    };
    let message = if notification.body.trim().is_empty() {
        notification.title.into()
    } else {
        format!("{}\n{}", notification.title, notification.body).into()
    };
    let plugin_id = notification.plugin_id;
    let actions = notification
        .actions
        .into_iter()
        .map(|action| Action::Plugin {
            plugin_id: plugin_id.clone(),
            command: action.command,
            title: action.title,
        })
        .collect();
    (group, level, message, actions)
}

/// Present a host-validated plugin notification as a toast and history entry.
pub(crate) fn post_plugin(notification: PluginNotification) {
    let (group, level, message, actions) = plugin_notice(notification);
    post_actions_group(group, level, message, actions);
}

pub(crate) fn post_in(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    action: Option<Action>,
) {
    post_actions(group, level, message, action.into_iter().collect());
}

pub(crate) fn post_actions(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    actions: Vec<Action>,
) {
    post_actions_group(group, level, message, actions);
}

pub(crate) fn post(level: Level, message: impl Into<SharedString>, action: Option<Action>) {
    let group = NotificationGroup::for_action(action.as_ref());
    post_in(group, level, message, action);
}

#[cfg(test)]
pub(crate) fn post_at(
    level: Level,
    message: impl Into<SharedString>,
    action: Option<Action>,
    recorded_at: chrono::DateTime<chrono::Local>,
) {
    let group = NotificationGroup::for_action(action.as_ref());
    post_at_in(group, level, message, action, recorded_at);
}

#[cfg(test)]
pub(crate) fn post_at_in(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    action: Option<Action>,
    recorded_at: chrono::DateTime<chrono::Local>,
) {
    post_actions_at_in(
        group,
        level,
        message,
        action.into_iter().collect(),
        recorded_at,
    );
}

#[cfg(test)]
pub(crate) fn post_actions_at_in(
    group: NotificationGroup,
    level: Level,
    message: impl Into<SharedString>,
    actions: Vec<Action>,
    recorded_at: chrono::DateTime<chrono::Local>,
) {
    let message = message.into();
    if message.trim().is_empty() || muted(group) {
        return;
    }
    let silent = dnd();
    let kind = NoticeKind::from_actions(&actions);
    crate::projects::local::<Center>().update(|c| {
        c.add_kind_at(
            group,
            level,
            message,
            actions,
            now(),
            recorded_at,
            silent,
            kind,
        )
    });
}

pub(crate) fn job(success: bool, cancelled: bool, message: SharedString) {
    let level = if cancelled {
        Level::Info
    } else if success {
        Level::Success
    } else {
        Level::Error
    };
    post_actions_kind(
        NotificationGroup::Build,
        level,
        message,
        vec![Action::Output],
        NoticeKind::Timeline,
    );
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
    if dnd() {
        return Vec::new();
    }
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
pub(crate) fn unread_count() -> usize {
    crate::projects::local::<Center>().with(Center::unread_count)
}
pub(crate) fn is_fresh(id: u64) -> bool {
    crate::projects::local::<Center>().with(|c| c.fresh.contains(&id))
}
/// Called when the Timeline panel mounts: clear the unread bell and keep
/// the rows that were unread highlighted for this viewing session.
pub(crate) fn mark_viewed() {
    crate::projects::local::<Center>().update(Center::mark_viewed);
}
/// Called when the Timeline panel unmounts: a later opening starts fresh.
pub(crate) fn end_view() {
    crate::projects::local::<Center>().update(Center::end_view);
}
pub(crate) fn pause(paused: bool) {
    crate::projects::local::<Center>().update(|c| c.paused = paused);
}
/// Hide a transient toast without marking its history record as read.
pub(crate) fn dismiss(id: u64) {
    crate::projects::local::<Center>().update(|c| c.dismiss_toast(id, now()));
}

pub(crate) fn has_live() -> bool {
    crate::projects::local::<Center>().with(|c| c.manager.visible(1).next().is_some())
}

/// Dismiss the first visible toast without clearing Timeline history or unread counts.
pub(crate) fn dismiss_live_first() {
    let at = now();
    crate::projects::local::<Center>().update(|c| {
        let first = c.manager.visible(1).next().map(|(_, n, _)| n.id);
        if let Some(id) = first {
            c.dismiss_toast(id, at);
        }
    });
}

/// Dismiss all currently visible toasts without clearing Timeline history or unread counts.
pub(crate) fn dismiss_live_all() {
    let at = now();
    crate::projects::local::<Center>().update(|c| {
        let ids: Vec<u64> = c
            .manager
            .visible(usize::MAX)
            .map(|(_, n, _)| n.id)
            .collect();
        for id in ids {
            c.dismiss_toast(id, at);
        }
    });
}
pub(crate) fn mark_read(id: u64) {
    crate::projects::local::<Center>().update(|c| {
        c.fresh.remove(&id);
        if let Some(notice) = c.history.iter_mut().find(|n| n.id == id) {
            notice.read = true;
        }
    });
}
pub(crate) fn handle(id: u64) {
    crate::projects::local::<Center>().update(|c| c.handle(id, now()));
}
pub(crate) fn mark_all_read() {
    crate::projects::local::<Center>().update(Center::mark_all_read);
}
pub(crate) fn clear() {
    crate::projects::local::<Center>().update(Center::clear);
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FocusRequest(pub bool);

/// Ask the next mounted Timeline to take keyboard focus after it renders.
pub(crate) fn request_focus() {
    crate::projects::local::<FocusRequest>().set(FocusRequest(true));
}

pub(crate) fn focus_request() -> Signal<FocusRequest> {
    crate::projects::local::<FocusRequest>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_pause_dismiss_and_retention() {
        let mut center = Center::default();
        let start = now();
        for _ in 0..2 {
            center.add(
                NotificationGroup::Build,
                Level::Error,
                "build".into(),
                vec![Action::Output],
                start,
            );
        }
        assert_eq!(center.history.len(), 1);
        assert_eq!(center.history[0].count, 2);
        center.add(
            NotificationGroup::Build,
            Level::Success,
            "build".into(),
            vec![],
            start,
        );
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
                NotificationGroup::General,
                Level::Info,
                i.to_string().into(),
                vec![],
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
        center.add_at(
            NotificationGroup::General,
            Level::Info,
            "sync alpha".into(),
            vec![],
            start,
            day1,
            false,
        );
        center.add_at(
            NotificationGroup::General,
            Level::Warning,
            "sync beta".into(),
            vec![],
            start,
            day2,
            false,
        );

        assert_eq!(center.history.len(), 2);
        assert_eq!(center.history[0].time.as_str(), "09:15");
        assert_eq!(center.history[1].time.as_str(), "09:15");
        assert_eq!(center.history[0].full_time.as_str(), "2026-12-21 09:15:42");
        assert_eq!(center.history[1].full_time.as_str(), "2026-12-20 09:15:10");
        assert_eq!(center.history[0].timestamp, day2);
        assert_eq!(center.history[1].timestamp, day1);
        assert_ne!(center.history[0].full_time, center.history[1].full_time);

        // Coalescing a live duplicate updates its full timestamp to the latest event.
        center.add_at(
            NotificationGroup::General,
            Level::Warning,
            "sync beta".into(),
            vec![],
            start,
            updated,
            false,
        );
        assert_eq!(center.history.len(), 2);
        assert_eq!(center.history[0].count, 2);
        assert_eq!(center.history[0].timestamp, updated);
        assert_eq!(center.history[0].time.as_str(), "09:16");
        assert_eq!(center.history[0].full_time.as_str(), "2026-12-21 09:16:05");
    }

    #[test]
    fn viewing_marks_unread_new_and_keeps_later_arrivals_unread() {
        let mut center = Center::default();
        let start = now();
        center.add(
            NotificationGroup::Build,
            Level::Success,
            "sync done".into(),
            vec![Action::Output],
            start,
        );
        center.add(
            NotificationGroup::General,
            Level::Info,
            "device online".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 2);
        assert!(!center.fresh.contains(&1));

        center.mark_viewed();
        assert_eq!(center.unread_count(), 0);
        assert!(center.fresh.contains(&1));
        assert!(center.fresh.contains(&2));

        // A message arriving while the Timeline is open stays unread and is
        // highlighted in the current view instead of being lost as read.
        center.add(
            NotificationGroup::Git,
            Level::Warning,
            "fetch failed".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 1);
        assert!(center.fresh.contains(&3));

        center.end_view();
        assert!(!center.fresh.contains(&1));
        assert!(!center.fresh.contains(&3));

        // A fresh opening highlights only messages that are still unread.
        center.mark_viewed();
        assert_eq!(center.unread_count(), 0);
        assert!(!center.fresh.contains(&1));
        assert!(center.fresh.contains(&3));

        // Coalescing a read notice while viewing counts it as unread again.
        center.add(
            NotificationGroup::Git,
            Level::Warning,
            "fetch failed".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 1);
        assert_eq!(center.history[0].count, 2);
        assert!(center.fresh.contains(&3));
    }

    #[test]
    fn dismissing_a_transient_toast_keeps_the_record_unread() {
        let mut center = Center::default();
        let start = now();
        center.add(
            NotificationGroup::Toolchain,
            Level::Warning,
            "configure toolchain".into(),
            vec![Action::Toolchain],
            start,
        );
        center.dismiss_toast(1, start + Duration::from_secs(1));
        assert_eq!(center.unread_count(), 1);
        assert!(!center.history[0].read);
        assert!(!center.history[0].handled);
        assert_eq!(
            center.manager.iter().next().map(|(_, _, status)| status),
            Some(ToastTransitionStatus::Ending)
        );
    }

    #[test]
    fn mark_all_read_clear_and_new_messages_update_unread_and_fresh() {
        let mut center = Center::default();
        let start = now();
        center.add(
            NotificationGroup::General,
            Level::Info,
            "first".into(),
            vec![],
            start,
        );
        center.mark_viewed();
        center.add(
            NotificationGroup::General,
            Level::Info,
            "second".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 1);
        assert!(center.fresh.contains(&2));

        // Marking all read clears the unread prompt and current highlights.
        center.mark_all_read();
        assert_eq!(center.unread_count(), 0);
        assert!(center.fresh.is_empty());
        assert!(center.history.iter().all(|notice| notice.read));

        center.add(
            NotificationGroup::General,
            Level::Info,
            "third".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 1);
        center.clear();
        assert_eq!(center.unread_count(), 0);
        assert!(center.history.is_empty());
        assert!(center.fresh.is_empty());

        // Clearing the list keeps the unread boundary working for new input.
        center.add(
            NotificationGroup::General,
            Level::Info,
            "fourth".into(),
            vec![],
            start,
        );
        assert_eq!(center.unread_count(), 1);
        assert_eq!(center.history.len(), 1);
    }

    #[test]
    fn plugin_notifications_map_group_severity_body_and_actions() {
        let (group, level, message, actions) = plugin_notice(PluginNotification {
            plugin_id: "demo.tools".into(),
            generation: 4,
            group: "plugins".into(),
            severity: "success".into(),
            title: "Upload complete".into(),
            body: "All artifacts were published".into(),
            actions: vec![open_deveco_core::plugin::host::NotificationAction::new(
                "Open report",
                "demo.tools.report",
            )],
        });
        assert_eq!(group, NotificationGroup::Plugins);
        assert_eq!(level, Level::Success);
        assert_eq!(
            message.as_str(),
            "Upload complete\nAll artifacts were published"
        );
        assert_eq!(
            actions,
            [Action::Plugin {
                plugin_id: "demo.tools".into(),
                command: "demo.tools.report".into(),
                title: "Open report".into(),
            }]
        );
        let (_, level, message, actions) = plugin_notice(PluginNotification {
            plugin_id: "demo.tools".into(),
            generation: 4,
            group: "build".into(),
            severity: "warning".into(),
            title: "Title only".into(),
            body: "  ".into(),
            actions: vec![],
        });
        assert_eq!(level, Level::Warning);
        assert_eq!(message.as_str(), "Title only");
        assert!(actions.is_empty());
    }

    #[test]
    fn silent_mode_records_history_without_mounted_toasts() {
        let mut center = Center::default();
        let start = now();
        center.add_at(
            NotificationGroup::Build,
            Level::Error,
            "offline".into(),
            vec![],
            start,
            chrono::Local::now(),
            true,
        );
        assert_eq!(center.history.len(), 1);
        assert!(center.manager.is_empty());
        assert!(!center.history[0].read);
        center.add_at(
            NotificationGroup::Build,
            Level::Error,
            "offline".into(),
            vec![],
            start,
            chrono::Local::now(),
            true,
        );
        assert_eq!(center.history.len(), 1);
        assert_eq!(center.history[0].count, 2);
        assert!(center.manager.is_empty());
    }

    #[test]
    fn actionable_notices_are_suggestions_until_handled_and_jobs_stay_timeline() {
        let mut center = Center::default();
        let start = now();
        center.add(
            NotificationGroup::Toolchain,
            Level::Warning,
            "configure toolchain".into(),
            vec![Action::Toolchain],
            start,
        );
        assert_eq!(center.history[0].kind, NoticeKind::Suggestion);
        assert!(center.history[0].is_active_suggestion());
        assert!(!center.history[0].read);

        center.handle(1, start + Duration::from_secs(1));
        assert!(center.history[0].read);
        assert!(center.history[0].handled);
        assert!(!center.history[0].is_active_suggestion());

        center.add_kind_at(
            NotificationGroup::Build,
            Level::Success,
            "build done".into(),
            vec![Action::Output],
            start,
            chrono::Local::now(),
            false,
            NoticeKind::Timeline,
        );
        let job = center.history.iter().find(|notice| notice.id == 2).unwrap();
        assert_eq!(job.kind, NoticeKind::Timeline);
        assert!(!job.is_active_suggestion());
    }
}
