//! The initialize response establishes the baseline. The DAP capabilities
//! event patches only the keys supplied by the adapter.
use super::DapClient;
use open_deveco_core::{CoreError, CoreResult, DebugCapabilities, ExceptionBreakpoints};
use serde_json::{Value, json};

fn patch(current: &mut DebugCapabilities, changes: &Value) {
    for (key, flag) in [
        (
            "supportsWriteMemoryRequest",
            &mut current.supports_write_memory,
        ),
        (
            "supportsValueFormattingOptions",
            &mut current.supports_value_formatting,
        ),
        (
            "supportsFunctionBreakpoints",
            &mut current.supports_function_breakpoints,
        ),
        (
            "supportsInstructionBreakpoints",
            &mut current.supports_instruction_breakpoints,
        ),
        ("supportsRestartFrame", &mut current.restart_frame),
        ("supportsGotoTargetsRequest", &mut current.goto_targets),
        (
            "supportsDataBreakpoints",
            &mut current.supports_data_breakpoints,
        ),
        (
            "supportsStepInTargetsRequest",
            &mut current.supports_step_in_targets,
        ),
    ] {
        if let Some(value) = changes.get(key) {
            *flag = value == true;
        }
    }
    if let Some(filters) = changes.get("exceptionBreakpointFilters") {
        current.supported_exception_filters = filters
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["filter"].as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
    }
}

fn exception_args(caps: &DebugCapabilities, mode: ExceptionBreakpoints) -> Option<Value> {
    if !caps.supports_exceptions(mode) {
        return None;
    }
    let filters = match mode {
        ExceptionBreakpoints::None => json!([]),
        ExceptionBreakpoints::Uncaught => json!(["uncaught"]),
        ExceptionBreakpoints::All
            if caps.supported_exception_filters.iter().any(|f| f == "all") =>
        {
            json!(["all"])
        }
        ExceptionBreakpoints::All => json!(["caught", "uncaught"]),
    };
    Some(json!({"filters":filters}))
}

impl DapClient {
    pub(crate) fn update_capabilities(&self, changes: &Value) -> DebugCapabilities {
        let mut caps = self.capabilities.lock().unwrap();
        patch(&mut caps, changes);
        caps.clone()
    }

    pub(crate) fn exceptions(&self, mode: ExceptionBreakpoints) -> CoreResult<()> {
        let args = {
            let caps = self.capabilities.lock().unwrap();
            if mode == ExceptionBreakpoints::None && caps.supported_exception_filters.is_empty() {
                return Ok(());
            }
            exception_args(&caps, mode).ok_or_else(|| {
                CoreError::InvalidInput(format!(
                    "Debugger does not support {mode:?} exception breakpoints"
                ))
            })?
        };
        self.request("setExceptionBreakpoints", args)?;
        Ok(())
    }

    pub(crate) fn cpp_filters(&self, modes: (bool, bool)) -> CoreResult<Value> {
        let allowed = &self
            .capabilities
            .lock()
            .unwrap()
            .supported_exception_filters;
        let mut filters = Vec::new();
        for (active, key) in [(modes.0, "cpp_catch"), (modes.1, "cpp_throw")] {
            if active {
                if !allowed.iter().any(|id| id == key) {
                    return Err(CoreError::InvalidInput(format!(
                        "Unsupported LLDB exception filter {key}"
                    )));
                }
                filters.push(key);
            }
        }
        Ok(json!({"filters":filters}))
    }

    pub(crate) fn initial_exceptions(&self, mode: ExceptionBreakpoints) -> Option<Value> {
        let caps = self.capabilities.lock().unwrap();
        // A preference applies across launches, including engines with a
        // different vocabulary. Don't block attach on an unsupported mode.
        if mode == ExceptionBreakpoints::None {
            return None;
        }
        exception_args(&caps, mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ExceptionBreakpoints::{All, Uncaught};

    #[test]
    fn capability_updates_preserve_unrelated_flags_and_replace_exception_filters() {
        let mut caps = DebugCapabilities::default();
        assert!(exception_args(&caps, All).is_none());
        assert!(exception_args(&caps, Uncaught).is_none());
        patch(
            &mut caps,
            &json!({
                "supportsStepInTargetsRequest":true, "supportsDataBreakpoints":true,
                "exceptionBreakpointFilters":[{"filter":"cpp_throw"},{"label":"all"}]
            }),
        );
        assert!(!caps.supports_exceptions(All));
        assert!(!caps.supports_exceptions(Uncaught));
        patch(
            &mut caps,
            &json!({
                "supportsDataBreakpoints":false,
                "exceptionBreakpointFilters":[{"filter":"uncaught"}]
            }),
        );
        assert!(caps.supports_step_in_targets);
        assert!(!caps.supports_data_breakpoints);
        assert!(exception_args(&caps, All).is_none());
        assert_eq!(
            exception_args(&caps, Uncaught).unwrap(),
            json!({"filters":["uncaught"]})
        );
        patch(
            &mut caps,
            &json!({"exceptionBreakpointFilters":[{"filter":"all"}]}),
        );
        assert_eq!(
            exception_args(&caps, All).unwrap(),
            json!({"filters":["all"]})
        );
        assert!(exception_args(&caps, Uncaught).is_none());
        patch(&mut caps, &json!({"exceptionBreakpointFilters":[]}));
        assert!(caps.supported_exception_filters.is_empty());
    }
}
