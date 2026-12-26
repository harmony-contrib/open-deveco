//! A private, non-listening tool session for one user-initiated Agent turn.
use super::*;
use open_deveco_core::ai::McpTool;
use std::sync::atomic::AtomicBool;

pub(super) struct Local(pub(super) Arc<Server>);

impl AgentSession for Local {
    fn tools(&self) -> Vec<McpTool> {
        catalog::TOOLS
            .iter()
            .filter(|s| !self.0.settings.hidden.contains(s.tool.name))
            .map(|s| McpTool {
                name: s.tool.name.to_owned(),
                description: s.description.to_owned(),
                input_schema: s.schema()["inputSchema"].to_string(),
            })
            .collect()
    }

    fn call(&self, name: &str, arguments: &str, cancel: &AtomicBool) -> CoreResult<String> {
        let invalid = || CoreError::InvalidInput("MCP tool or arguments".into());
        let spec = catalog::find(name).ok_or_else(invalid)?;
        if self.0.settings.hidden.contains(name) {
            return Err(CoreError::InvalidInput(format!(
                "MCP tool disabled: {name}"
            )));
        }
        if arguments.len() > MAX_REQUEST {
            return Err(invalid());
        }
        let args: Value = serde_json::from_str(arguments).map_err(|_| invalid())?;
        if !spec.valid(&args) {
            return Err(invalid());
        }
        self.0
            .invoke_checked(spec.tool, &args, cancel, std::time::Instant::now())
            .map(|value| value.to_string())
            .map_err(CoreError::ProcessFailed)
    }

    fn poll(&self, view: &mut dyn FnMut() -> View) -> Option<Approval> {
        self.0.bridge.poll(view).0
    }

    fn poll_editor(&self, handle: &mut open_deveco_core::mcp::EditorHandler<'_>) {
        self.0.bridge.poll_editor(handle);
    }
    fn decide(&self, id: u64, permit: bool) {
        self.0.bridge.decide(id, permit)
    }

    fn stop(&self) {
        self.0.bridge.stop()
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        self.stop()
    }
}
