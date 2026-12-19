//! Frame-scoped debugger requests. Adapter handles are meaningful only during one stop.
use crate::{
    DapManager,
    dap_client::DapClient,
    inspection::{clear, invalid},
    manager::TransportHandle,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{
    CoreError, CoreResult, DataBreakpoint, DebugBackendKind, DebugCommand as Command,
    DebugResponse as Reply, DebugSessionStatus, StepTarget, WatchAccess,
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

fn set_watches(client: &DapClient, watches: &[DataBreakpoint]) -> CoreResult<()> {
    let items: Vec<_> = watches
        .iter()
        .map(|w| json!({"dataId":w.data_id,"accessType":access(w.access)}))
        .collect();
    let body = client.request("setDataBreakpoints", json!({"breakpoints":items}))?;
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

fn targets(body: Value) -> CoreResult<Reply> {
    let items = body["targets"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|row| {
            Ok(StepTarget {
                id: row["id"].as_i64().ok_or_else(invalid)?,
                label: row["label"].as_str().ok_or_else(invalid)?.to_string(),
            })
        })
        .collect::<CoreResult<Vec<_>>>()?;
    if items.is_empty() {
        return Err(error("No step targets on this line"));
    }
    Ok(Reply::StepTargets(items))
}

impl DapManager {
    pub(super) fn command(&self, id: &str, revision: u64, cmd: Command) -> CoreResult<Reply> {
        let view = self
            .snapshot_for(id)
            .filter(|s| {
                s.revision == revision && matches!(s.status, DebugSessionStatus::Paused { .. })
            })
            .ok_or_else(invalid)?;
        let frame = view.selected_frame_id.ok_or_else(invalid)?;
        let thread = view.active_thread_id.ok_or_else(invalid)?;
        let session = self.get_session(id)?;
        let original = {
            let s = session.snapshot.lock().unwrap();
            if s.backend != view.backend || s.selected_frame_id != Some(frame) {
                return Err(invalid());
            }
            s.revision
        };
        let mut watches = view.data_breakpoints.clone();
        let reply = match (&session.transport, cmd) {
            (TransportHandle::Dap(c), Command::StepTargets) if !view.offline => {
                if c.native_caps.get().is_some_and(|caps| !caps.step_targets) {
                    return Err(CoreError::NotImplemented("LLDB smart stepping"));
                }
                targets(c.request("stepInTargets", json!({"frameId":frame}))?)?
            }
            (TransportHandle::ArkCdp(c), Command::StepTargets) => {
                Reply::StepTargets(c.step_targets(frame)?)
            }
            (TransportHandle::Dap(c), Command::StepInto(target)) if !view.offline => {
                c.request("stepIn", json!({"threadId":thread,"targetId":target}))?;
                Reply::Done
            }
            (TransportHandle::ArkCdp(c), Command::StepInto(target)) => {
                c.smart_step(frame, target)?;
                Reply::Done
            }
            (TransportHandle::Dap(c), command) if view.backend == DebugBackendKind::LldbDap => {
                match command {
                    Command::ReadMemory {
                        address,
                        offset,
                        count,
                    } if c.native_caps.get().is_some_and(|caps| !caps.memory) => {
                        range(&address, count, 4096)?;
                        crate::native_inspection::memory(c, frame, &address, offset, count)?
                    }
                    Command::Disassemble {
                        address,
                        offset,
                        count,
                    } if c.native_caps.get().is_some_and(|caps| !caps.assembly) => {
                        range(&address, count, 256)?;
                        crate::native_inspection::assembly(c, frame, &address, offset, count)?
                    }
                    Command::ReadMemory {
                        address,
                        offset,
                        count,
                    } => {
                        range(&address, count, 4096)?;
                        decode_memory(
                            &c.request(
                                "readMemory",
                                json!({"memoryReference":address,"offset":offset,"count":count}),
                            )?,
                            count,
                        )?
                    }
                    Command::Disassemble {
                        address,
                        offset,
                        count,
                    } => {
                        range(&address, count, 256)?;
                        let body=c.request("disassemble",json!({"memoryReference":address,"instructionOffset":offset,"instructionCount":count,"resolveSymbols":true}))?;
                        let lines = body["instructions"]
                            .as_array()
                            .ok_or_else(invalid)?
                            .iter()
                            .take(count as usize)
                            .map(|i| {
                                let addr = i["address"].as_str().ok_or_else(invalid)?.to_owned();
                                let label =
                                    i["instruction"].as_str().ok_or_else(invalid)?.to_owned();
                                Ok((addr, label))
                            })
                            .collect::<CoreResult<Vec<_>>>()?;
                        Reply::Instructions(lines)
                    }
                    _ if view.offline => return Err(invalid()),
                    _ if c
                        .native_caps
                        .get()
                        .is_some_and(|caps| !caps.data_breakpoints) =>
                    {
                        return Err(CoreError::NotImplemented("LLDB data breakpoints"));
                    }
                    cmd => {
                        match cmd {
                            Command::Watch {
                                parent,
                                name,
                                access: mode,
                            } => {
                                if !view
                                    .children
                                    .get(&parent)
                                    .is_some_and(|items| items.iter().any(|v| v.name == name))
                                {
                                    return Err(invalid());
                                }
                                let data=c.request("dataBreakpointInfo",json!({"variablesReference":parent,"name":name,"frameId":frame}))?;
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
                                    .is_some_and(|v| !v.iter().any(|m| m == access(mode)))
                                {
                                    return Err(error("Unsupported watchpoint access type"));
                                }
                                watches.retain(|w| w.data_id != data_id);
                                watches.push(DataBreakpoint {
                                    name,
                                    data_id: data_id.into(),
                                    access: mode,
                                });
                            }
                            Command::RemoveWatch(key) => {
                                watches.retain(|w| w.data_id != key);
                                if watches.len() == view.data_breakpoints.len() {
                                    return Err(invalid());
                                }
                            }
                            _ => return Err(invalid()),
                        }
                        if let Err(e) = set_watches(c, &watches) {
                            set_watches(c, &view.data_breakpoints)?;
                            return Err(e);
                        }
                        session.snapshot.lock().unwrap().data_breakpoints = watches;
                        return Ok(Reply::Done);
                    }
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
        assert!(targets(json!({"targets":[{"label":"foo"}]})).is_err());
        assert_eq!(
            targets(json!({"targets":[{"label":"foo","id":0}]})).unwrap(),
            Reply::StepTargets(vec![StepTarget {
                id: 0,
                label: "foo".into()
            }])
        );
    }
}
