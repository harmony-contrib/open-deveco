//! Frame-scoped debugger requests. Adapter handles are meaningful only during one stop.
use crate::{
    DapManager,
    inspection::{clear, invalid},
    manager::TransportHandle,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{
    CoreError, CoreResult, DataBreakpoint, DebugBackendKind, DebugCommand as Command,
    DebugResponse as Reply, DebugSessionSnapshot as Snapshot, DebugSessionStatus, StepTarget,
    WatchAccess,
};
use serde_json::{Value, json};

fn error(msg: &str) -> CoreError {
    CoreError::ProcessFailed(msg.into())
}
fn access(mode: WatchAccess) -> &'static str {
    match mode {
        WatchAccess::Read => "read",
        WatchAccess::Write => "write",
        WatchAccess::ReadWrite => "readWrite",
    }
}

fn set_watches(
    request: impl FnOnce(&str, Value) -> CoreResult<Value>,
    watches: &[DataBreakpoint],
) -> CoreResult<()> {
    let items: Vec<_> = watches
        .iter()
        .map(|w| json!({"dataId":w.data_id,"accessType":access(w.access)}))
        .collect();
    let body = request("setDataBreakpoints", json!({"breakpoints":items}))?;
    let points = body["breakpoints"].as_array().ok_or_else(invalid)?;
    if let Some(p) = points.iter().find(|p| p["verified"] != true) {
        return Err(error(
            p["message"].as_str().unwrap_or("Data breakpoint rejected"),
        ));
    }
    if points.len() != items.len() {
        return Err(error("Incomplete watchpoint response"));
    }
    Ok(())
}

fn range(address: &str, count: u32, max: u32) -> CoreResult<()> {
    if address.is_empty()
        || address.len() > 512
        || address.chars().any(char::is_control)
        || !(1..=max).contains(&count)
    {
        return Err(CoreError::InvalidInput("Invalid debugger range".into()));
    }
    Ok(())
}

fn decode_memory(body: &Value, count: u32) -> CoreResult<Reply> {
    let data = body["data"].as_str().unwrap_or_default();
    if data.len() > 4 * (count as usize).div_ceil(3) {
        return Err(error("Oversized memory response"));
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| error("Invalid memory data"))?;
    let unreadable = body["unreadableBytes"].as_u64().unwrap_or_default();
    if bytes.len() as u64 + unreadable.min(u32::MAX as u64) > u64::from(count)
        || bytes.is_empty() && unreadable == 0
    {
        return Err(error("Invalid memory range"));
    }
    Ok(Reply::Memory {
        address: body["address"].as_str().ok_or_else(invalid)?.into(),
        bytes,
        unreadable: unreadable as u32,
    })
}

/// DAP target IDs are adapter-owned and are valid only for the query
/// that returned them. A new pause or a different frame invalidates them.
pub(super) struct StepTargets {
    revision: u64,
    frame: i64,
    ids: Vec<i64>,
}

fn targets(body: Value) -> CoreResult<Vec<StepTarget>> {
    body["targets"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            Ok(StepTarget {
                id: row["id"].as_i64().ok_or_else(invalid)?,
                label: row["label"].as_str().ok_or_else(invalid)?.to_string(),
            })
        })
        .collect()
}

// A merged session has its own public revision. Pin the underlying engine's
// stop separately: adapters can reuse thread and frame IDs after resuming.
fn check_stop(view: &Snapshot, live: &Snapshot, original: u64, cmd: &Command) -> CoreResult<()> {
    if live.revision != original
        || live.backend != view.backend
        || live.selected_frame_id != view.selected_frame_id
        || live.active_thread_id != view.active_thread_id
        || !matches!(live.status, DebugSessionStatus::Paused { thread_id, .. }
            if Some(thread_id) == live.active_thread_id)
    {
        return Err(invalid());
    }
    let offline = live.offline || view.offline;
    match cmd {
        // CDP derives support from this frame's script location in snapshot_for.
        Command::StepTargets | Command::StepInto(_)
            if offline
                || !view.capabilities.supports_step_in_targets
                || (live.backend != DebugBackendKind::ArkCdp
                    && !live.capabilities.supports_step_in_targets) =>
        {
            Err(CoreError::InvalidInput(
                "Debugger does not support smart stepping".into(),
            ))
        }
        Command::Watch { .. } | Command::RemoveWatch(_)
            if offline
                || !view.capabilities.supports_data_breakpoints
                || !live.capabilities.supports_data_breakpoints =>
        {
            Err(CoreError::InvalidInput(
                "Debugger does not support data breakpoints".into(),
            ))
        }
        Command::WriteMemory { .. }
            if offline
                || !view.capabilities.supports_write_memory
                || !live.capabilities.supports_write_memory =>
        {
            Err(error("This session cannot write memory"))
        }
        _ => Ok(()),
    }
}

impl DapManager {
    pub(super) fn command(&self, id: &str, revision: u64, cmd: Command) -> CoreResult<Reply> {
        let session = self.get_session(id)?;
        let original = session.snapshot.lock().unwrap().revision;
        let view = self
            .snapshot_for(id)
            .filter(|s| {
                s.revision == revision && matches!(s.status, DebugSessionStatus::Paused { .. })
            })
            .ok_or_else(invalid)?;
        let frame = view.selected_frame_id.ok_or_else(invalid)?;
        let thread = view.active_thread_id.ok_or_else(invalid)?;
        check_stop(&view, &session.snapshot.lock().unwrap(), original, &cmd)?;
        let begin = |name: &str, args: Value| {
            let TransportHandle::Dap(client) = &session.transport else {
                return Err(invalid());
            };
            // Target selection or a previous adapter response may have blocked.
            // Only enqueue under the snapshot lock. Events must run while we wait.
            let live = session.snapshot.lock().unwrap();
            check_stop(&view, &live, original, &cmd)?;
            client.begin(name, args)
        };
        let request = |name: &str, args| begin(name, args)?.wait(name);
        let reply = match (&session.transport, &cmd) {
            (TransportHandle::Dap(c), Command::StepTargets) => {
                let mut last = c.step_targets.lock().unwrap();
                let pending = begin("stepInTargets", json!({"frameId":frame}))?;
                *last = None;
                let items = targets(pending.wait("stepInTargets")?)?;
                *last = Some(StepTargets {
                    revision,
                    frame,
                    ids: items.iter().map(|t| t.id).collect(),
                });
                Reply::StepTargets(items)
            }
            (TransportHandle::ArkCdp(c), Command::StepTargets) => {
                Reply::StepTargets(c.step_targets(frame)?)
            }
            (TransportHandle::Dap(c), Command::StepInto(target)) => {
                let mut last = c.step_targets.lock().unwrap();
                if !last.as_ref().is_some_and(|list| {
                    list.revision == revision && list.frame == frame && list.ids.contains(target)
                }) {
                    return Err(invalid());
                }
                request("stepIn", json!({"threadId":thread,"targetId":target}))?;
                *last = None;
                Reply::Done
            }
            (TransportHandle::ArkCdp(c), Command::StepInto(target)) => {
                c.smart_step(frame, *target)?;
                Reply::Done
            }
            (TransportHandle::Dap(_), cmd @ (Command::Watch { .. } | Command::RemoveWatch(_))) => {
                let mut watches = view.data_breakpoints.clone();
                match cmd {
                    Command::Watch {
                        parent,
                        name,
                        access: mode,
                    } => {
                        if !view
                            .children
                            .get(parent)
                            .is_some_and(|items| items.iter().any(|v| v.name == *name))
                        {
                            return Err(invalid());
                        }
                        let data = request(
                            "dataBreakpointInfo",
                            json!({"variablesReference":parent,"name":name,"frameId":frame}),
                        )?;
                        let data_id = data["dataId"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| {
                                error(
                                    data["description"]
                                        .as_str()
                                        .unwrap_or("Variable has no data address"),
                                )
                            })?;
                        if data["accessTypes"]
                            .as_array()
                            .is_some_and(|v| !v.iter().any(|m| m == access(*mode)))
                        {
                            return Err(error("Unsupported watchpoint access type"));
                        }
                        watches.retain(|w| w.data_id != data_id);
                        watches.push(DataBreakpoint {
                            name: name.clone(),
                            data_id: data_id.into(),
                            access: *mode,
                        });
                    }
                    Command::RemoveWatch(key) => {
                        watches.retain(|w| w.data_id != *key);
                        if watches.len() == view.data_breakpoints.len() {
                            return Err(invalid());
                        }
                    }
                    _ => return Err(invalid()),
                }
                if let Err(e) = set_watches(request, &watches) {
                    set_watches(request, &view.data_breakpoints)?;
                    return Err(e);
                }
                session.snapshot.lock().unwrap().data_breakpoints = watches;
                return Ok(Reply::Done);
            }
            (TransportHandle::Dap(c), command) if view.backend == DebugBackendKind::LldbDap => {
                match command {
                    Command::WriteMemory {
                        address,
                        offset,
                        bytes,
                    } => {
                        let count = u32::try_from(bytes.len()).map_err(|_| invalid())?;
                        range(address, count, 4096)?;
                        let body = request(
                            "writeMemory",
                            json!({"memoryReference":address,"offset":offset,"data":STANDARD.encode(bytes),"allowPartial":false}),
                        )?;
                        if body["bytesWritten"]
                            .as_u64()
                            .is_some_and(|n| n != u64::from(count))
                        {
                            return Err(error("Incomplete memory write"));
                        }
                        decode_memory(
                            &request(
                                "readMemory",
                                json!({"memoryReference":address,"offset":offset,"count":count}),
                            )?,
                            count,
                        )?
                    }
                    Command::ReadMemory {
                        address,
                        offset,
                        count,
                    } if c.native_caps.get().is_some_and(|caps| !caps.memory) => {
                        range(address, *count, 4096)?;
                        crate::native_inspection::memory(c, frame, address, *offset, *count)?
                    }
                    Command::Disassemble {
                        address,
                        offset,
                        count,
                    } if c.native_caps.get().is_some_and(|caps| !caps.assembly) => {
                        range(address, *count, 256)?;
                        crate::native_inspection::assembly(c, frame, address, *offset, *count)?
                    }
                    Command::ReadMemory {
                        address,
                        offset,
                        count,
                    } => {
                        range(address, *count, 4096)?;
                        decode_memory(
                            &request(
                                "readMemory",
                                json!({"memoryReference":address,"offset":offset,"count":count}),
                            )?,
                            *count,
                        )?
                    }
                    Command::Disassemble {
                        address,
                        offset,
                        count,
                    } => {
                        range(address, *count, 256)?;
                        let body = request(
                            "disassemble",
                            json!({"memoryReference":address,"instructionOffset":offset,"instructionCount":count,"resolveSymbols":true}),
                        )?;
                        let lines = body["instructions"]
                            .as_array()
                            .ok_or_else(invalid)?
                            .iter()
                            .take(*count as usize)
                            .map(|i| {
                                let addr = i["address"].as_str().ok_or_else(invalid)?.to_owned();
                                let label =
                                    i["instruction"].as_str().ok_or_else(invalid)?.to_owned();
                                Ok((addr, label))
                            })
                            .collect::<CoreResult<Vec<_>>>()?;
                        Reply::Instructions(lines)
                    }
                    _ => return Err(invalid()),
                }
            }
            _ => return Err(invalid()),
        };
        let mut snap = session.snapshot.lock().unwrap();
        if reply == Reply::Done {
            if snap.revision == original {
                clear(&mut snap);
                snap.status = DebugSessionStatus::Running;
            }
        } else if snap.revision != original {
            return Err(invalid());
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn paused() -> Snapshot {
        Snapshot {
            backend: DebugBackendKind::LldbDap,
            status: DebugSessionStatus::Paused {
                thread_id: 2,
                reason: "breakpoint".into(),
            },
            selected_frame_id: Some(4),
            active_thread_id: Some(2),
            capabilities: open_deveco_core::DebugCapabilities {
                supports_step_in_targets: true,
                supports_data_breakpoints: true,
                ..Default::default()
            },
            revision: 3,
            ..Default::default()
        }
    }

    #[test]
    fn a_queued_command_must_still_address_the_original_engine_stop() {
        let mut live = paused();
        let original = live.revision;
        // A dual-session view uses a different revision from the engine.
        let view = Snapshot {
            revision: 80,
            ..live.clone()
        };
        let check = |s: &Snapshot| check_stop(&view, s, original, &Command::StepInto(5));
        check(&live).unwrap();
        live.revision += 1; // Later pause, same thread and frame numbers.
        assert!(check(&live).is_err());
        live = paused();
        live.status = DebugSessionStatus::Running;
        assert!(check(&live).is_err());
        live = paused();
        live.active_thread_id = Some(7);
        assert!(check(&live).is_err());
        live = paused();
        live.selected_frame_id = Some(9);
        assert!(check(&live).is_err());
    }

    #[test]
    fn a_queued_command_rechecks_live_capabilities_but_cdp_uses_the_projected_frame() {
        let mut view = paused();
        let mut live = view.clone();
        live.capabilities = Default::default();
        for cmd in [
            Command::StepTargets,
            Command::StepInto(5),
            Command::RemoveWatch("byte".into()),
            Command::Watch {
                parent: 20,
                name: "pc".into(),
                access: WatchAccess::Write,
            },
        ] {
            assert!(check_stop(&view, &live, live.revision, &cmd).is_err());
        }
        live.backend = DebugBackendKind::ArkCdp;
        view.backend = live.backend;
        check_stop(&view, &live, live.revision, &Command::StepTargets).unwrap();
        view.capabilities.supports_step_in_targets = false;
        assert!(check_stop(&view, &live, live.revision, &Command::StepTargets).is_err());
    }

    #[test]
    fn native_memory_and_step_targets_reject_corrupt_replies() {
        assert_eq!(
            decode_memory(
                &json!({"address":"0xff","data":"AQI=","unreadableBytes":1}),
                3
            )
            .unwrap(),
            Reply::Memory {
                address: "0xff".into(),
                bytes: vec![1, 2],
                unreadable: 1
            }
        );
        assert!(decode_memory(&json!({"address":"0x0","data":"AQI="}), 1).is_err());
        assert!(decode_memory(&json!({"address":"0x0","data":"??"}), 5).is_err());
        assert!(targets(json!({"targets":[]})).unwrap().is_empty());
        assert!(targets(json!({"targets":[{"label":"foo"}]})).is_err());
        assert_eq!(
            targets(json!({"targets":[{"label":"foo","id":0}]})).unwrap(),
            vec![StepTarget {
                id: 0,
                label: "foo".into()
            }]
        );
    }
}
