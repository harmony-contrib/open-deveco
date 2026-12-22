//! Common inspection policy. Never hold the snapshot mutex over adapter I/O.
use open_deveco_core::{
    CoreError, CoreResult, DebugScope, DebugSessionSnapshot as Snapshot,
    DebugSessionStatus as Status, DebugStackFrame, DebugThread, DebugVariable,
};
use std::sync::Mutex;

pub(crate) fn invalid() -> CoreError {
    CoreError::InvalidInput("The selected debug context is no longer available".into())
}

pub(crate) fn pending(expressions: &[String]) -> Vec<DebugVariable> {
    expressions
        .iter()
        .map(|name| DebugVariable {
            memory_reference: None,
            name: name.clone(),
            value: String::new(),
            var_type: None,
            variables_reference: 0,
        })
        .collect()
}

pub(crate) fn clear(s: &mut Snapshot) {
    s.revision += 1;
    s.frames.clear();
    s.scopes.clear();
    s.variables.clear();
    s.children.clear();
    s.selected_frame_id = None;
    for w in &mut s.watches {
        w.value.clear();
        w.var_type = None;
        w.variables_reference = 0;
        w.memory_reference = None;
    }
}

pub(crate) trait Inspector {
    fn threads_named(&self) -> CoreResult<Vec<DebugThread>>;
    fn stack(&self, thread: i64) -> CoreResult<Vec<DebugStackFrame>>;
    /// Read a stack without changing the debugger's active thread or frame.
    fn stack_for_dump(&self, thread: i64) -> CoreResult<Vec<DebugStackFrame>> {
        self.stack(thread)
    }
    fn scopes_for(&self, frame: i64) -> CoreResult<Vec<DebugScope>>;
    fn children(&self, parent: i64) -> CoreResult<Vec<DebugVariable>>;
    fn inspect(&self, frame: i64, expr: &str, context: &str) -> CoreResult<DebugVariable>;
    fn assign(&self, frame: i64, parent: i64, name: &str, value: &str) -> CoreResult<()>;

    fn watch_values(&self, frame: i64, mut watches: Vec<DebugVariable>) -> Vec<DebugVariable> {
        for w in &mut watches {
            match self.inspect(frame, &w.name, "watch") {
                Ok(value) => *w = value,
                Err(e) => {
                    w.value = e.to_string();
                    w.var_type = Some("Error".into());
                    w.variables_reference = 0;
                    w.memory_reference = None;
                }
            }
        }
        watches
    }

    fn pause(&self, snapshot: &Mutex<Snapshot>, thread: i64, reason: String) {
        let threads = self.threads_named().unwrap_or_else(|e| {
            log::warn!("threads: {e}");
            Vec::new()
        });
        let mut frames = self.stack(thread).unwrap_or_else(|e| {
            snapshot.lock().unwrap().console_lines.push(e.to_string());
            Vec::new()
        });
        let first = frames.first().map(|f| f.id);
        {
            let mut snap = snapshot.lock().unwrap();
            clear(&mut snap);
            snap.threads = threads;
            use open_deveco_core::{DebugBackendKind as Backend, FrameOrigin as Origin};
            for frame in &mut frames {
                if frame.origin != Origin::Async {
                    frame.origin = match snap.backend {
                        Backend::LldbDap
                            if frame
                                .file
                                .as_deref()
                                .is_some_and(|p| !crate::orchestration::native_file(p)) =>
                        {
                            Origin::ArkTs
                        }
                        Backend::LldbDap => Origin::Native,
                        Backend::Plugin => Origin::Adapter,
                        _ => Origin::ArkTs,
                    }
                }
            }
            snap.frames = frames;
            snap.active_thread_id = Some(thread);
            snap.console_lines
                .push(format!("[debug] Paused ({thread}: {reason})"));
            snap.status = Status::Paused {
                thread_id: thread,
                reason,
            };
        }
        if let Some(id) = first
            && let Err(e) = self.select(snapshot, id)
        {
            snapshot.lock().unwrap().console_lines.push(e.to_string());
        }
    }

    fn select(&self, snapshot: &Mutex<Snapshot>, frame: i64) -> CoreResult<()> {
        let (revision, watches, read_pc) = {
            let mut s = snapshot.lock().unwrap();
            if !s
                .frames
                .iter()
                .any(|f| f.id == frame && f.origin != open_deveco_core::FrameOrigin::Async)
            {
                return Err(invalid());
            }
            if s.display.mute {
                s.revision += 1;
                s.selected_frame_id = Some(frame);
                s.variables.clear();
                s.scopes.clear();
                s.children.clear();
                for watch in &mut s.watches {
                    watch.value.clear();
                    watch.var_type = None;
                    watch.variables_reference = 0;
                    watch.memory_reference = None;
                }
                return Ok(());
            }
            let read_pc = s.backend == open_deveco_core::DebugBackendKind::LldbDap
                && s.frames
                    .iter()
                    .any(|f| f.id == frame && f.instruction_pointer.is_none());
            (s.revision, s.watches.clone(), read_pc)
        };
        let scopes = self.scopes_for(frame)?;
        let pc = if read_pc {
            match self
                .inspect(frame, "$pc", "watch")
                .and_then(|v| crate::native_inspection::address(v.value.trim()))
            {
                Ok(value) => Some(format!("0x{value:x}")),
                Err(error) => {
                    log::debug!("No instruction pointer for frame {frame}: {error}");
                    None
                }
            }
        } else {
            None
        };
        let mut children = std::collections::BTreeMap::new();
        let mut variables = Vec::new();
        let mut errors = Vec::new();
        for scope in &scopes {
            match self.children(scope.variables_reference) {
                Ok(vars) => {
                    variables.extend_from_slice(&vars);
                    children.insert(scope.variables_reference, vars);
                }
                Err(e) => errors.push(format!("{}: {e}", scope.name)),
            }
        }
        let results = self.watch_values(frame, watches);
        let mut s = snapshot.lock().unwrap();
        if s.revision != revision {
            return Err(invalid());
        }
        s.revision += 1;
        s.selected_frame_id = Some(frame);
        if let Some(pc) = pc
            && let Some(f) = s.frames.iter_mut().find(|f| f.id == frame)
        {
            f.instruction_pointer = Some(pc);
        }
        s.variables = variables;
        s.scopes = scopes;
        s.children = children;
        s.console_lines.extend(errors);
        if s.watches
            .iter()
            .map(|w| &w.name)
            .eq(results.iter().map(|w| &w.name))
        {
            s.watches = results;
        }
        Ok(())
    }
}
