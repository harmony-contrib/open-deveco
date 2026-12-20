//! Worker-side state for one background operation. Each task owns its own
//! stop flag. Clones share progress without depending on a GUI runtime.
use crate::{CoreError, CoreResult};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Default)]
struct State {
    cancel: AtomicBool,
    progress: Mutex<Progress>,
}

#[derive(Debug, Default)]
struct Progress {
    finalizing: bool,
    units: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct TaskContext(Arc<State>);

impl TaskContext {
    fn state(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.0.progress.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn flag(&self) -> &AtomicBool {
        &self.0.cancel
    }

    pub fn cancelled(&self) -> bool {
        self.flag().load(Ordering::Acquire)
    }

    pub fn cancellable(&self) -> bool {
        !self.cancelled() && !self.state().finalizing
    }

    pub fn cancel(&self) {
        let state = self.state();
        if !state.finalizing {
            self.flag().store(true, Ordering::Release);
        }
    }

    pub fn check(&self) -> CoreResult<()> {
        if self.cancelled() {
            return Err(CoreError::ProcessFailed("Task cancelled".into()));
        }
        Ok(())
    }

    /// Once the cancellable phase ends, finish atomic changes to local state.
    pub fn begin_finalization(&self) -> CoreResult<()> {
        self.state().finalizing = true;
        self.check()
    }

    /// The completed and total units in the current phase. No estimated total.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.state().units
    }

    /// A total of zero denotes a phase whose size is still unknown.
    pub fn report(&self, completed: usize, total: usize) -> CoreResult<()> {
        self.check()?;
        self.state().units = (total > 0).then_some((completed.min(total), total));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_task_only_cancels_its_own_worker_and_respects_finalization() {
        let task = TaskContext::default();
        let worker = task.clone();
        let other = TaskContext::default();
        worker.report(1, 4).unwrap();
        assert_eq!(task.progress(), Some((1, 4)));
        task.cancel();
        assert!(worker.report(2, 4).is_err());
        assert_eq!(other.progress(), None);
        other.begin_finalization().unwrap();
        other.cancel();
        assert!(!other.cancelled() && !other.cancellable());
    }
}
