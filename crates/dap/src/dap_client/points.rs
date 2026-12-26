//! Keep adapter breakpoint IDs private to their connection. Source paths,
//! function names and instruction addresses use separate replace operations.
use super::*;
use open_deveco_core::BreakpointTarget as Target;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Breakpoints {
    installed: HashMap<PathBuf, Vec<(Option<i64>, SourceBreakpoint)>>,
    seen: BTreeSet<(PathBuf, u32)>,
}
fn special(p: &SourceBreakpoint) -> bool {
    p.after.is_some()
        || p.temporary
        || p.suspend.is_some()
        || matches!(
            p.target,
            Target::CppSymbol {
                module: Some(_),
                ..
            }
        )
        || (p.log_message.is_some() && p.target != Target::Source)
}
fn wire(p: &SourceBreakpoint) -> Value {
    let mut point = match &p.target {
        Target::Source => json!({"line":p.line}),
        Target::ArkSymbol { method } => json!({"name":method}),
        Target::CppSymbol { symbol, .. } => json!({"name":symbol}),
        Target::Instruction { address } => json!({"instructionReference":address}),
    };
    if let Some(column) = p.column {
        point["column"] = json!(column);
    }
    if let Some(value) = &p.condition {
        point["condition"] = json!(value);
    }
    if let Some(value) = &p.hit_condition {
        point["hitCondition"] = json!(value);
    }
    if !special(p)
        && let Some(log) = &p.log_message
    {
        point["logMessage"] = json!(log);
    }
    point
}

impl DapClient {
    pub(crate) fn replace_points(
        &self,
        path: &Path,
        points: &[SourceBreakpoint],
        mut send: impl FnMut(&str, Value) -> CoreResult<Value>,
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        let mut result = points.to_vec();
        for point in &mut result {
            point.verified = false;
        }
        let mut installed = Vec::new();
        let operations = if path.as_os_str().is_empty() {
            &["setFunctionBreakpoints", "setInstructionBreakpoints"][..]
        } else {
            &["setBreakpoints"][..]
        };
        let caps = self.capabilities.lock().unwrap().clone();
        for &op in operations {
            let relevant = |p: &SourceBreakpoint| match p.target {
                Target::Instruction { .. } => op == "setInstructionBreakpoints",
                Target::Source => op == "setBreakpoints",
                _ => op == "setFunctionBreakpoints",
            };
            let entries: Vec<_> = result
                .iter_mut()
                .filter(|bp| bp.enabled && relevant(bp))
                .collect();
            if entries.is_empty()
                && path.as_os_str().is_empty()
                && !self
                    .hits
                    .lock()
                    .unwrap()
                    .installed
                    .get(path)
                    .is_some_and(|v| v.iter().any(|(_, p)| relevant(p)))
            {
                continue;
            }
            if (op == "setInstructionBreakpoints" && !caps.supports_instruction_breakpoints)
                || (op == "setFunctionBreakpoints" && !caps.supports_function_breakpoints)
            {
                // Keep pending points editable when switching between adapters.
                continue;
            }
            let mut args =
                json!({"breakpoints":entries.iter().map(|p|wire(p)).collect::<Vec<_>>()});
            if op == "setBreakpoints" {
                args["source"] = json!({"path":path.to_string_lossy(),"name":path.file_name().unwrap_or_default().to_string_lossy()});
                args["sourceModified"] = json!(false);
            }
            let response = send(op, args)?;
            for (index, point) in entries.into_iter().enumerate() {
                let returned = &response["breakpoints"][index];
                point.verified = returned["verified"] == true;
                point.verification_message = if point.verified {
                    None
                } else {
                    returned["message"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                if point.target == Target::Source
                    && let Some(n) = returned["line"]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| *n != 0)
                {
                    point.line = n;
                }
                installed.push((returned["id"].as_i64(), point.clone()));
            }
        }
        self.hits
            .lock()
            .unwrap()
            .installed
            .insert(path.into(), installed);
        Ok(result)
    }

    pub(crate) fn set_points(
        &self,
        path: &Path,
        points: &[SourceBreakpoint],
    ) -> CoreResult<Vec<SourceBreakpoint>> {
        self.replace_points(path, points, |op, args| self.request(op, args))
    }

    // Request bounded pages until the reported end. Some legacy adapters
    // ignore offsets and repeat their first page. Never append that twice.
    pub(super) fn pages(&self, op: &str, mut args: Value) -> CoreResult<Value> {
        let (field, start, count, size) = if op == "stackTrace" {
            ("stackFrames", "startFrame", "levels", 64)
        } else {
            ("variables", "start", "count", 128)
        };
        if self.hex.load(Ordering::Relaxed)
            && self.capabilities.lock().unwrap().supports_value_formatting
        {
            args["format"] = json!({"hex":true});
        }
        let mut all = Vec::new();
        let mut total = None;
        while all.len() < 65536 {
            args[start] = json!(all.len());
            args[count] = json!(size);
            let mut next = self.request(op, args.clone())?;
            if let Some(n) = next["totalFrames"].as_u64() {
                total = Some(n);
            }
            let Some(page) = next[field].as_array_mut() else {
                break;
            };
            let len = page.len();
            if len == 0 || (all.len() >= len && &all[..len] == page.as_slice()) {
                break;
            }
            all.append(page);
            if total.map_or(len < size, |n| all.len() as u64 >= n) {
                break;
            }
        }
        let mut body = json!({});
        body[field] = Value::Array(all);
        Ok(body)
    }

    pub(super) fn filter_breakpoints(
        &self,
        snapshot: &Mutex<DebugSessionSnapshot>,
        body: &Value,
        thread: i64,
    ) -> CoreResult<bool> {
        if !matches!(
            body["reason"].as_str(),
            Some("breakpoint" | "function breakpoint" | "instruction breakpoint")
        ) {
            return Ok(false);
        }
        let ids = body["hitBreakpointIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect::<BTreeSet<_>>();
        let candidates = {
            let registry = self.hits.lock().unwrap();
            if !registry
                .installed
                .values()
                .flatten()
                .any(|(_, p)| special(p))
            {
                return Ok(false);
            }
            registry
                .installed
                .values()
                .flatten()
                .filter(|(id, _)| ids.is_empty() || id.is_some_and(|id| ids.contains(&id)))
                .cloned()
                .collect::<Vec<_>>()
        };
        if candidates.is_empty() {
            return Ok(false);
        }
        let need_frame = ids.is_empty()
            || candidates.iter().any(|(_, p)| {
                p.log_message.is_some()
                    || matches!(
                        p.target,
                        Target::CppSymbol {
                            module: Some(_),
                            ..
                        }
                    )
            });
        let frame = if need_frame {
            self.stack_trace(thread)?.into_iter().next()
        } else {
            None
        };
        let mut remove = Vec::new();
        let mut logs = Vec::new();
        let mut suspend = false;
        let mut matched = false;
        for (_, p) in candidates {
            if ids.is_empty()
                && !frame.as_ref().is_some_and(|f| match &p.target {
                    Target::Source => {
                        f.file.as_ref() == Some(&p.file)
                            && f.line == p.line
                            && p.column.is_none_or(|x| x == f.column)
                    }
                    Target::CppSymbol { symbol, .. } => &f.name == symbol,
                    Target::ArkSymbol { method } => &f.name == method,
                    Target::Instruction { address } => {
                        f.instruction_pointer.as_ref() == Some(address)
                    }
                })
            {
                continue;
            }
            matched = true;
            if let Target::CppSymbol {
                module: Some(name), ..
            } = &p.target
                && !frame
                    .as_ref()
                    .and_then(|f| f.module.as_ref())
                    .is_some_and(|m| m == name || Path::new(m).ends_with(name))
            {
                continue;
            }
            {
                let mut registry = self.hits.lock().unwrap();
                if p.after
                    .as_ref()
                    .is_some_and(|key| !registry.seen.contains(key))
                {
                    continue;
                }
                if p.target == Target::Source && p.column.is_none() {
                    registry.seen.insert((p.file.clone(), p.line));
                }
            }
            suspend |= p.suspends();
            if let Some(text) = &p.log_message {
                let mut rest = text.as_str();
                let mut output = String::new();
                while let Some((left, tail)) = rest.split_once('{') {
                    let Some((expr, right)) = tail.split_once('}') else {
                        break;
                    };
                    output.push_str(left);
                    output.push_str(&self.evaluate(frame.as_ref().map(|f| f.id), expr)?);
                    rest = right;
                }
                output.push_str(rest);
                logs.push(output);
            }
            if p.temporary {
                remove.push(p);
            }
        }
        if !matched {
            return Ok(false);
        }
        snapshot.lock().unwrap().console_lines.extend(logs);
        for point in remove {
            let mut group = snapshot
                .lock()
                .unwrap()
                .breakpoints
                .iter()
                .filter(|p| p.file == point.file)
                .cloned()
                .collect::<Vec<_>>();
            group.retain(|p| !p.same_location(&point));
            self.set_points(&point.file, &group)?;
            let mut snap = snapshot.lock().unwrap();
            snap.breakpoints.retain(|p| !p.same_location(&point));
            snap.consumed_breakpoints.push(point);
        }
        if !suspend {
            self.continue_thread(thread)?;
        }
        Ok(!suspend)
    }
}

#[test]
fn adapter_payload_preserves_target_and_column() {
    let mut bp = SourceBreakpoint {
        column: Some(12),
        ..Default::default()
    };
    assert_eq!(wire(&bp), json!({"line":1,"column":12}));
    bp.column = None;
    bp.target = Target::CppSymbol {
        symbol: "Show".into(),
        module: None,
    };
    assert_eq!(wire(&bp), json!({"name":"Show"}));
    bp.target = Target::Instruction {
        address: "0x114".into(),
    };
    assert_eq!(wire(&bp), json!({"instructionReference":"0x114"}));
}
