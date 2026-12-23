//! Execution controls and temporary breakpoints shared by DAP and Ark CDP.
use crate::{
    DapManager,
    inspection::{Inspector, invalid},
    manager::{TransportHandle, group_breakpoints},
};
use open_deveco_core::{
    CoreError, CoreResult, DebugExecutionControl, DebugSessionSnapshot, DebugSessionStatus,
    DebugVariable, SourceBreakpoint, VariableDisplayOptions,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

type Points = BTreeMap<PathBuf, Vec<SourceBreakpoint>>;
pub(super) type Cursor = Mutex<Option<Points>>;
type Setter<'a> = dyn Fn(&Path, &[SourceBreakpoint]) -> CoreResult<Vec<SourceBreakpoint>> + 'a;

pub(super) fn restore(cursor: &Cursor, set: &Setter<'_>) -> CoreResult<()> {
    let Some(saved) = cursor.lock().unwrap().take() else {
        return Ok(());
    };
    let mut errors = Vec::new();
    for (file, points) in saved {
        if let Err(e) = set(&file, &points) {
            errors.push(format!("{}: {e}", file.display()));
        }
    }
    if !errors.is_empty() {
        return Err(CoreError::ProcessFailed(format!(
            "Restore breakpoints: {}",
            errors.join(", ")
        )));
    }
    Ok(())
}

impl TransportHandle {
    pub(super) fn cursor(&self) -> &Cursor {
        match self {
            Self::Dap(c) => &c.cursor,
            Self::ArkCdp(c) => &c.cursor,
        }
    }
    fn to_cursor(
        &self,
        snap: &DebugSessionSnapshot,
        file: PathBuf,
        line: u32,
        force: bool,
    ) -> CoreResult<()> {
        if line == 0 || file.as_os_str().is_empty() {
            return Err(invalid());
        }
        let mut saved = group_breakpoints(&snap.breakpoints);
        if !force {
            saved.retain(|p, _| p == &file);
        }
        saved.entry(file.clone()).or_default();
        let set = |file: &Path, points: &[SourceBreakpoint]| match self {
            Self::Dap(c) => c.set_points(file, points),
            Self::ArkCdp(c) => c.set_points(file, points),
        };
        {
            let mut cursor = self.cursor().lock().unwrap();
            if cursor.is_some() {
                return Err(invalid());
            }
            *cursor = Some(saved.clone());
        }
        let mut run = || {
            if force {
                for other in saved.keys().filter(|p| **p != file) {
                    set(other, &[])?;
                }
            }
            let mut temp = if force {
                Vec::new()
            } else {
                saved.remove(&file).unwrap()
            };
            temp.retain(|bp| bp.line != line);
            temp.push(SourceBreakpoint {
                file: file.clone(),
                line,
                ..Default::default()
            });
            if !set(&file, &temp)?.last().is_some_and(|bp| bp.verified) {
                return Err(CoreError::ProcessFailed(
                    "Cursor breakpoint was not resolved".into(),
                ));
            }
            match self {
                Self::Dap(c) => c.continue_thread(snap.active_thread_id.ok_or_else(invalid)?),
                Self::ArkCdp(c) => c.resume(),
            }
        };
        if let Err(e) = run() {
            restore(self.cursor(), &set)?;
            return Err(e);
        }
        Ok(())
    }
}

impl DapManager {
    pub(super) fn control(&self, sid: &str, command: DebugExecutionControl) -> CoreResult<()> {
        let session = self.execution_session(sid)?;
        let s = session.snapshot.lock().unwrap().clone();
        if s.offline || !matches!(s.status, DebugSessionStatus::Paused { .. }) {
            return Err(invalid());
        }
        match command {
            DebugExecutionControl::RestartFrame(id) => {
                if !s.capabilities.restart_frame
                    || !s.frames.iter().any(|f| f.id == id && f.can_restart)
                {
                    return Err(invalid());
                }
                match &session.transport {
                    TransportHandle::Dap(c) => {
                        c.request("restartFrame", json!({"frameId":id}))?;
                    }
                    TransportHandle::ArkCdp(c) => c.restart(id)?,
                }
            }
            DebugExecutionControl::SetExecutionPoint { file, line } => {
                let TransportHandle::Dap(c) = &session.transport else {
                    return Err(invalid());
                };
                if !s.capabilities.goto_targets || line == 0 || file.as_os_str().is_empty() {
                    return Err(invalid());
                }
                let result =
                    c.request("gotoTargets", json!({"source":{"path":file},"line":line}))?;
                let id = result["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|t| t["line"] == line)
                    .and_then(|t| t["id"].as_i64())
                    .ok_or_else(invalid)?;
                if session.snapshot.lock().unwrap().revision != s.revision {
                    return Err(invalid());
                }
                c.request(
                    "goto",
                    json!({"threadId":s.active_thread_id.ok_or_else(invalid)?,"targetId":id}),
                )?;
            }
            DebugExecutionControl::SetExecutionPointToAddress { address } => {
                let address = address.trim();
                let digits = address
                    .strip_prefix("0x")
                    .or_else(|| address.strip_prefix("0X"))
                    .unwrap_or(address);
                if address.is_empty()
                    || address.chars().any(char::is_control)
                    || digits.is_empty()
                    || !digits.bytes().all(|b| b.is_ascii_hexdigit())
                    || u64::from_str_radix(digits, 16).is_err()
                {
                    return Err(invalid());
                }
                let TransportHandle::Dap(c) = &session.transport else {
                    return Err(invalid());
                };
                if session.snapshot.lock().unwrap().revision != s.revision {
                    return Err(invalid());
                }
                c.request(
                    "setExecutionPoint",
                    json!({"instructionReference": address}),
                )?;
            }
            DebugExecutionControl::RunToCursor { file, line, force } => {
                session.transport.to_cursor(&s, file, line, force)?
            }
        }
        let mut snap = session.snapshot.lock().unwrap();
        if snap.revision == s.revision {
            crate::inspection::clear(&mut snap);
            snap.status = DebugSessionStatus::Running;
        }
        Ok(())
    }

    pub(super) fn display(&self, sid: &str, options: VariableDisplayOptions) -> CoreResult<()> {
        let session = self.frame_session(sid, None)?;
        let frame = {
            let mut s = session.snapshot.lock().unwrap();
            let refresh = s.display.mute != options.mute || s.display.hex != options.hex;
            if let TransportHandle::Dap(c) = &session.transport {
                c.hex
                    .store(options.hex, std::sync::atomic::Ordering::Relaxed);
            }
            s.display = options;
            if !refresh {
                return Ok(());
            }
            s.revision += 1;
            s.selected_frame_id
        };
        if let Some(frame) = frame {
            session
                .transport
                .inspector()
                .select(&session.snapshot, frame)?;
        }
        Ok(())
    }
    pub(super) fn copy_json(&self, sid: &str, parent: i64, name: &str) -> CoreResult<String> {
        let session = self.frame_session(sid, None)?;
        let (revision, variable) = {
            let s = session.snapshot.lock().unwrap();
            if s.selected_frame_id.is_none() || s.display.mute {
                return Err(invalid());
            }
            let list = if parent == 0 {
                &s.watches
            } else {
                s.children.get(&parent).ok_or_else(invalid)?
            };
            (
                s.revision,
                list.iter()
                    .find(|v| v.name == name)
                    .cloned()
                    .ok_or_else(invalid)?,
            )
        };
        let mut budget = 512;
        let value = encode(
            session.transport.inspector(),
            &variable,
            &mut Vec::new(),
            &mut budget,
        )?;
        if session.snapshot.lock().unwrap().revision != revision {
            return Err(invalid());
        }
        Ok(serde_json::to_string_pretty(&value).expect("JSON value"))
    }
    pub(super) fn copy_json_variable(
        &self,
        sid: &str,
        variable: &DebugVariable,
    ) -> CoreResult<String> {
        let session = self.frame_session(sid, None)?;
        let revision = {
            let s = session.snapshot.lock().unwrap();
            if s.selected_frame_id.is_none() || s.display.mute {
                return Err(invalid());
            }
            s.revision
        };
        let mut budget = 512;
        let value = encode(
            session.transport.inspector(),
            variable,
            &mut Vec::new(),
            &mut budget,
        )?;
        if session.snapshot.lock().unwrap().revision != revision {
            return Err(invalid());
        }
        Ok(serde_json::to_string_pretty(&value).expect("JSON value"))
    }
}

// Expand the adapter's own variable tree. Never evaluate a getter or inject
// JSON.stringify into the selected runtime.
fn encode(
    api: &dyn Inspector,
    v: &DebugVariable,
    path: &mut Vec<i64>,
    budget: &mut usize,
) -> CoreResult<Value> {
    if path.len() >= 12 || *budget == 0 {
        return Err(CoreError::InvalidInput(
            "Variable exceeds JSON copy limits".into(),
        ));
    }
    *budget -= 1;
    let id = v.variables_reference;
    if id <= 0 {
        if matches!(
            v.var_type.as_deref(),
            Some("string" | "String" | "std::string")
        ) && !v.value.starts_with('"')
        {
            return Ok(json!(v.value));
        }
        return Ok(serde_json::from_str(&v.value).unwrap_or_else(|_| json!(v.value)));
    }
    if path.contains(&id) {
        return Err(CoreError::InvalidInput("Cyclic variable".into()));
    }
    path.push(id);
    let children = api.children(id)?;
    let mut map = serde_json::Map::new();
    let mut array = !children.is_empty() || v.var_type.as_deref() == Some("array");
    for (i, item) in children.iter().enumerate() {
        let key = &item.name;
        array &= *key == i.to_string() || *key == format!("[{i}]");
        map.insert(key.clone(), encode(api, item, path, budget)?);
    }
    path.pop();
    if array {
        Ok(Value::Array(
            children
                .iter()
                .map(|k| map.remove(&k.name).unwrap())
                .collect(),
        ))
    } else {
        Ok(Value::Object(map))
    }
}

#[cfg(test)]
mod tests;
