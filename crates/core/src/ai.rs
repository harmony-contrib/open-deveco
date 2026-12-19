//! Explicit, user-initiated AI requests. No filesystem or implicit project access.
use crate::CoreResult;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    OpenAi,
    Ollama,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: Provider,
    pub endpoint: String,
    pub model: String,
    pub mcp_endpoint: String,
    pub instructions: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
    #[default]
    Ask,
    Edit,
    Explain,
    Fix,
    Component,
    Tests,
    Complete,
}

#[derive(Clone, Default)]
pub struct AiContext {
    pub file_name: String,
    pub code: String,
    pub diagnostic: String,
    pub sdk: String,
    pub tool_result: String,
}

#[derive(Clone, Default)]
pub struct AiRequest {
    pub task: Task,
    pub prompt: String,
    pub context: AiContext,
    pub history: Vec<(String, String)>,
    pub thinking: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: String,
}

pub trait AiProvider: Send + Sync {
    /// Blocks the calling worker, pushing text deltas. Never called during indexing.
    fn stream(
        &self,
        request: &AiRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(&str),
    ) -> CoreResult<()>;
    fn tools(&self, cancel: &AtomicBool) -> CoreResult<Vec<McpTool>>;
    fn call_tool(&self, name: &str, arguments: &str, cancel: &AtomicBool) -> CoreResult<String>;
}

pub trait AiService: Send + Sync {
    /// Capture the provider and credentials before handing work to a background thread.
    fn provider(&self) -> CoreResult<std::sync::Arc<dyn AiProvider>>;
    fn settings(&self) -> AiSettings;
    /// A provided key is session-only. A blank key keeps credentials only for the same endpoint.
    fn configure(&self, settings: AiSettings, key: String) -> CoreResult<()>;
}
