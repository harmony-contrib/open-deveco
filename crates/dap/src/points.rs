//! Route source and global breakpoints to the owning engine. Keep the user's
//! enabled state independent of temporary muting and transport verification.
use crate::{
    DapManager,
    manager::{ManagedDebugSession, TransportHandle},
    orchestration::native_point,
};
use open_deveco_core::{
    BreakpointTarget, CoreError, CoreResult, DebugBackendKind, SourceBreakpoint,
};
use std::{path::Path, sync::Arc};

fn invalid_point() -> CoreError {
    CoreError::InvalidInput("Invalid breakpoint".into())
}
fn validate(path: &Path, p: &SourceBreakpoint) -> bool {
    if p.file != path
        || p.column == Some(0)
        || p.hit_condition
            .as_deref()
            .is_some_and(|h| !open_deveco_core::valid_hit_condition(h))
    {
        return false;
    }
    if let Some((file, line)) = &p.after
        && (*line == 0
            || file.as_os_str().is_empty()
            || (file == path && *line == p.line && p.column.is_none()))
    {
        return false;
    }
    if p.target == BreakpointTarget::Source {
        return p.line > 0 && !path.as_os_str().is_empty();
    }
    if p.column.is_some() || p.line != 0 || !path.as_os_str().is_empty() {
        return false;
    }
    let valid = |s: &str| !s.trim().is_empty() && !s.chars().any(char::is_control);
    match &p.target {
        BreakpointTarget::ArkSymbol { method } => valid(method),
        BreakpointTarget::CppSymbol { symbol, module } => {
            valid(symbol) && module.as_deref().is_none_or(valid)
        }
        BreakpointTarget::Instruction { address } => address
            .strip_prefix("0x")
            .or_else(|| address.strip_prefix("0X"))
            .is_some_and(|s| u64::from_str_radix(s, 16).is_ok_and(|n| n > 0)),
        BreakpointTarget::Source => false,
    }
}

fn install(
    session: &ManagedDebugSession,
    path: &Path,
    points: &[SourceBreakpoint],
    muted: bool,
) -> CoreResult<Vec<SourceBreakpoint>> {
    if session.transport.cursor().lock().unwrap().is_some() {
        return Err(CoreError::InvalidInput(
            "Pause run to cursor before changing breakpoints".into(),
        ));
    }
    let active = if muted { &[][..] } else { points };
    let _lock = match &session.transport {
        TransportHandle::Dap(c) if path.as_os_str().is_empty() => {
            Some(c.symbols_lock.lock().unwrap())
        }
        _ => None,
    };
    let mut installed = match &session.transport {
        TransportHandle::Dap(c) => c.set_points(path, active)?,
        TransportHandle::ArkCdp(c) => c.set_points(path, active)?,
    };
    if muted {
        installed = points.to_vec();
        for p in &mut installed {
            p.verified = false;
            p.verification_message = None;
        }
    }
    let mut snapshot = session.snapshot.lock().unwrap();
    snapshot.breakpoints.retain(|p| p.file != path);
    snapshot
        .consumed_breakpoints
        .retain(|old| !points.iter().any(|p| p.same_location(old)));
    snapshot.breakpoints.extend(installed.iter().cloned());
    Ok(installed)
}

impl DapManager {
    fn point_sessions(&self, id: &str) -> CoreResult<Vec<Arc<ManagedDebugSession>>> {
        let mut linked = self.linked_engines(id);
        if linked.is_empty() {
            linked.push(id.into());
        }
        linked
            .into_iter()
            .map(|key| self.get_session(&key))
            .collect()
    }

    pub(crate) fn replace_session_points(
        &self,
        id: &str,
        path: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        if !points.iter().all(|p| validate(path, p)) {
            return Err(invalid_point());
        }
        if !path.as_os_str().is_empty() {
            let Some(session) = self.breakpoint_session(id, path)? else {
                return Ok(Vec::new());
            };
            let muted = session.snapshot.lock().unwrap().breakpoints_muted;
            return install(&session, path, points, muted);
        }
        let mut installed = Vec::new();
        for session in self.point_sessions(id)? {
            let (native, muted) = {
                let s = session.snapshot.lock().unwrap();
                (s.backend == DebugBackendKind::LldbDap, s.breakpoints_muted)
            };
            let own = points
                .iter()
                .filter(|p| native_point(p) == native)
                .cloned()
                .collect::<Vec<_>>();
            installed.extend(install(&session, path, &own, muted)?);
        }
        Ok(installed)
    }

    pub(crate) fn set_muted(&self, id: &str, muted: bool) -> CoreResult<()> {
        let mut changed = Vec::new();
        for session in self.point_sessions(id)? {
            let points = {
                let s = session.snapshot.lock().unwrap();
                if s.offline {
                    return Err(invalid_point());
                }
                if s.breakpoints_muted == muted {
                    continue;
                }
                crate::manager::group_breakpoints(&s.breakpoints)
            };
            for (path, group) in points {
                changed.push((session.clone(), path.clone(), group.clone()));
                if let Err(error) = install(&session, &path, &group, muted) {
                    for (previous, path, group) in changed.into_iter().rev() {
                        if let Err(rollback) = install(&previous, &path, &group, !muted) {
                            previous
                                .snapshot
                                .lock()
                                .unwrap()
                                .console_lines
                                .push(rollback.to_string());
                        }
                        previous.snapshot.lock().unwrap().breakpoints_muted = !muted;
                    }
                    return Err(error);
                }
            }
            session.snapshot.lock().unwrap().breakpoints_muted = muted;
        }
        Ok(())
    }
}

#[test]
fn rejects_ambiguous_or_invalid_breakpoint_identities() {
    let path = Path::new("app/Main.ets");
    let mut p = SourceBreakpoint {
        file: path.into(),
        line: 5,
        after: Some((path.into(), 5)),
        ..Default::default()
    };
    assert!(!validate(path, &p));
    p.column = Some(4);
    assert!(validate(path, &p));
    p.target = BreakpointTarget::Instruction {
        address: "0x23".into(),
    };
    assert!(!validate(path, &p));
    p.file.clear();
    p.line = 0;
    p.column = None;
    assert!(validate(Path::new(""), &p));
}
