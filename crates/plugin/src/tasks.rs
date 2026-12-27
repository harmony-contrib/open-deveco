//! Background task progress and notification outbox owned by the plugin host.
//! Guests supply display data only; the host binds plugin identity, generation
//! and cancellation tokens before the UI drains the bounded queue.

use open_deveco_core::plugin::host::{PluginNotification, PluginTaskUpdate, PluginUiEvent};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_TASKS: usize = 32;
const MAX_EVENTS: usize = 256;

#[derive(Default)]
pub(crate) struct TaskHub {
    state: Mutex<HubState>,
}

#[derive(Default)]
struct HubState {
    tasks: BTreeMap<(String, String), TaskEntry>,
    events: VecDeque<PluginUiEvent>,
}

struct TaskEntry {
    generation: u64,
    fraction: f32,
    message: String,
    cancellable: bool,
    cancel: Arc<AtomicBool>,
}

pub(crate) fn valid_task_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn valid_message(value: &str) -> bool {
    value.len() <= 256 && !value.chars().any(char::is_control)
}

impl TaskEntry {
    fn update(&self, plugin_id: &str, task_id: &str, active: bool) -> PluginUiEvent {
        PluginUiEvent::Task(PluginTaskUpdate {
            plugin_id: plugin_id.to_owned(),
            generation: self.generation,
            task_id: task_id.to_owned(),
            fraction: self.fraction,
            message: self.message.clone(),
            cancellable: self.cancellable && active,
            active,
        })
    }
}

fn push_task(state: &mut HubState, update: PluginTaskUpdate) -> Result<(), String> {
    if state.events.len() < MAX_EVENTS {
        state.events.push_back(PluginUiEvent::Task(update));
        return Ok(());
    }
    if let Some(existing) = state.events.iter_mut().rev().find(|event| {
        matches!(
            event,
            PluginUiEvent::Task(task)
                if task.plugin_id == update.plugin_id && task.task_id == update.task_id
        )
    }) {
        *existing = PluginUiEvent::Task(update);
        return Ok(());
    }
    if let Some(index) = state
        .events
        .iter()
        .position(|event| matches!(event, PluginUiEvent::Task(_)))
    {
        state.events.remove(index);
        state.events.push_back(PluginUiEvent::Task(update));
        return Ok(());
    }
    Err("Plugin UI event queue full".into())
}

impl TaskHub {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn report(
        &self,
        plugin_id: &str,
        generation: u64,
        task_id: &str,
        fraction: f32,
        message: &str,
        cancellable: bool,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), String> {
        if !valid_task_id(task_id) {
            return Err("Task ID must be 1–64 ASCII letters, digits or . _ -".into());
        }
        if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
            return Err("Task progress must be between 0 and 1".into());
        }
        if !valid_message(message) {
            return Err("Task progress message must be one line up to 256 bytes".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Task cancelled".into());
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = (plugin_id.to_owned(), task_id.to_owned());
        if let Some(entry) = state.tasks.get_mut(&key) {
            if !Arc::ptr_eq(&entry.cancel, &cancel) {
                return Err("Task ID is already active in another invocation".into());
            }
            entry.generation = generation;
            entry.fraction = fraction;
            entry.message = message.to_owned();
            entry.cancellable = cancellable;
            let event = entry.update(plugin_id, task_id, true);
            push_task(
                &mut state,
                match event {
                    PluginUiEvent::Task(update) => update,
                    _ => unreachable!(),
                },
            )?;
            return Ok(());
        }
        if state.tasks.len() >= MAX_TASKS {
            return Err("Too many active plugin tasks".into());
        }
        let entry = TaskEntry {
            generation,
            fraction,
            message: message.to_owned(),
            cancellable,
            cancel,
        };
        let event = entry.update(plugin_id, task_id, true);
        state.tasks.insert(key, entry);
        push_task(
            &mut state,
            match event {
                PluginUiEvent::Task(update) => update,
                _ => unreachable!(),
            },
        )?;
        Ok(())
    }

    pub(crate) fn finish(&self, plugin_id: &str, task_ids: &[String], cancel: &Arc<AtomicBool>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for task_id in task_ids {
            let key = (plugin_id.to_owned(), task_id.clone());
            let Some(entry) = state.tasks.get(&key) else {
                continue;
            };
            if !Arc::ptr_eq(&entry.cancel, cancel) {
                continue;
            }
            let event = entry.update(plugin_id, task_id, false);
            state.tasks.remove(&key);
            if let PluginUiEvent::Task(update) = event {
                let _ = push_task(&mut state, update);
            }
        }
    }

    pub(crate) fn cancel(&self, plugin_id: &str, task_id: &str) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = (plugin_id.to_owned(), task_id.to_owned());
        let Some(entry) = state.tasks.get_mut(&key) else {
            return false;
        };
        if !entry.cancellable || entry.cancel.swap(true, Ordering::AcqRel) {
            return false;
        }
        entry.cancellable = false;
        let event = entry.update(plugin_id, task_id, true);
        if let PluginUiEvent::Task(update) = event {
            let _ = push_task(&mut state, update);
        }
        true
    }

    pub(crate) fn retire_except(&self, generation: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let keys: Vec<_> = state
            .tasks
            .iter()
            .filter(|(_, entry)| entry.generation != generation)
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(entry) = state.tasks.remove(&key) {
                entry.cancel.store(true, Ordering::Release);
                let event = entry.update(&key.0, &key.1, false);
                if let PluginUiEvent::Task(update) = event {
                    let _ = push_task(&mut state, update);
                }
            }
        }
    }

    pub(crate) fn notify(&self, notification: PluginNotification) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.events.len() >= MAX_EVENTS {
            return Err("Plugin UI event queue full".into());
        }
        state
            .events
            .push_back(PluginUiEvent::Notification(notification));
        Ok(())
    }

    pub(crate) fn push_ui_event(&self, event: PluginUiEvent) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.events.len() >= MAX_EVENTS {
            let replaced =
                state
                    .events
                    .iter_mut()
                    .rev()
                    .find(|existing| match (existing, &event) {
                        (
                            PluginUiEvent::StatusBarWidget(old),
                            PluginUiEvent::StatusBarWidget(new),
                        ) => old.plugin_id == new.plugin_id && old.widget_id == new.widget_id,
                        (PluginUiEvent::ToolWindow(old), PluginUiEvent::ToolWindow(new)) => {
                            old.plugin_id == new.plugin_id && old.window_id == new.window_id
                        }
                        (PluginUiEvent::EditorBanner(old), PluginUiEvent::EditorBanner(new)) => {
                            old.plugin_id == new.plugin_id
                                && old.extension_id == new.extension_id
                                && old.path == new.path
                        }
                        _ => false,
                    });
            if let Some(slot) = replaced {
                *slot = event;
                return Ok(());
            }
            return Err("Plugin UI event queue full".into());
        }
        state.events.push_back(event);
        Ok(())
    }

    pub(crate) fn drain(&self) -> Vec<PluginUiEvent> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut state.events).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::plugin::host::NotificationAction;

    #[test]
    fn progress_updates_finish_and_cancel_emit_ordered_events() {
        let hub = TaskHub::default();
        let cancel = Arc::new(AtomicBool::new(false));
        hub.report("demo", 2, "sync", 0.25, "fetching", true, cancel.clone())
            .unwrap();
        hub.report("demo", 2, "sync", 0.5, "applying", true, cancel.clone())
            .unwrap();
        assert!(
            hub.report("demo", 2, "sync", 1.5, "bad", true, cancel.clone())
                .is_err()
        );
        assert!(
            hub.report("demo", 2, "sync", 0.5, "a\nb", true, cancel.clone())
                .is_err()
        );
        let events = hub.drain();
        assert_eq!(events.len(), 2);
        let PluginUiEvent::Task(first) = &events[0] else {
            panic!("expected task update");
        };
        assert_eq!((first.plugin_id.as_str(), first.fraction), ("demo", 0.25));
        assert!(first.cancellable && first.active);

        assert!(hub.cancel("demo", "sync"));
        assert!(!hub.cancel("demo", "sync"));
        assert!(cancel.load(Ordering::Acquire));
        let events = hub.drain();
        let PluginUiEvent::Task(update) = &events[0] else {
            panic!("expected task update");
        };
        assert!(!update.cancellable && update.active);

        hub.finish("demo", &["sync".into()], &cancel);
        let events = hub.drain();
        let PluginUiEvent::Task(done) = &events[0] else {
            panic!("expected task completion");
        };
        assert!(!done.active && done.fraction == 0.5);
        assert!(hub.drain().is_empty());
    }

    #[test]
    fn task_ids_are_scoped_by_plugin_and_reject_concurrent_reuse() {
        let hub = TaskHub::default();
        let a = Arc::new(AtomicBool::new(false));
        let b = Arc::new(AtomicBool::new(false));
        hub.report("first", 1, "work", 0.0, "start", true, a.clone())
            .unwrap();
        hub.report("second", 1, "work", 0.0, "start", true, b.clone())
            .unwrap();
        assert!(
            hub.report("first", 1, "work", 0.0, "again", true, b.clone())
                .unwrap_err()
                .contains("already active")
        );
        assert_eq!(hub.drain().len(), 2);
        hub.retire_except(2);
        assert!(a.load(Ordering::Acquire) && b.load(Ordering::Acquire));
        let events = hub.drain();
        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|event| matches!(event, PluginUiEvent::Task(update) if !update.active))
        );
    }

    #[test]
    fn notifications_preserve_caller_actions_and_the_outbox_is_bounded() {
        let hub = TaskHub::default();
        let notification = PluginNotification {
            plugin_id: "demo".into(),
            generation: 3,
            group: "plugins".into(),
            severity: "success".into(),
            title: "Upload complete".into(),
            body: "All artifacts were published".into(),
            actions: vec![NotificationAction::new("Open report", "demo.report")],
        };
        hub.notify(notification.clone()).unwrap();
        let events = hub.drain();
        assert_eq!(events, [PluginUiEvent::Notification(notification)]);
        for i in 0..MAX_EVENTS {
            hub.notify(PluginNotification {
                plugin_id: "demo".into(),
                generation: 3,
                group: "general".into(),
                severity: "info".into(),
                title: format!("notice {i}"),
                body: String::new(),
                actions: vec![],
            })
            .unwrap();
        }
        assert!(
            hub.notify(PluginNotification {
                plugin_id: "demo".into(),
                generation: 3,
                group: "general".into(),
                severity: "info".into(),
                title: "overflow".into(),
                body: String::new(),
                actions: vec![],
            })
            .is_err()
        );
    }
}
