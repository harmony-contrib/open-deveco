//! Explicit, user-initiated AI requests. No filesystem or implicit project access.
use crate::CoreResult;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::atomic::AtomicBool};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    OpenAi,
    Ollama,
    Anthropic,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    pub name: String,
    pub endpoint: String,
    pub command: String,
    pub args: Vec<String>,
    /// Explicitly inherited environment variable names, never secret values.
    pub env: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub name: String,
    pub prompt: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: Provider,
    pub endpoint: String,
    pub model: String,
    /// Optional infill model on the same provider.
    pub completion_model: String,
    pub completion_imports: bool,
    /// Zero keeps the original eight-round default.
    pub max_turns: usize,
    pub mcp_endpoint: String,
    /// Optional HTTP header name. Empty means Bearer authorization.
    /// The credential itself is never a serializable setting.
    pub mcp_header: String,
    /// Explicit stdio executable, mutually exclusive with mcp_endpoint.
    pub mcp_command: String,
    /// Individual non-secret argument values, never shell syntax.
    pub mcp_args: Vec<String>,
    pub mcp_env: Vec<String>,
    /// Other servers never inherit primary credentials.
    pub mcp_servers: Vec<McpServer>,
    /// Explicit user trust grants for plugin-provided `[context_servers]`.
    pub trusted_plugin_mcp: Vec<crate::PluginContextServerTrust>,
    pub instructions: String,
    /// User-created prompt presets stored with assistant settings.
    pub prompt_templates: Vec<PromptTemplate>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
    #[default]
    Ask,
    Edit,
    Explain,
    Fix,
    Component,
    UiGeneration,
    Tests,
    Complete,
}

#[derive(Clone, Default)]
pub struct AiContext {
    pub file_name: String,
    pub code: String,
    pub suffix: String,
    /// An explicitly selected, transient PNG screenshot in base64.
    pub screenshot: Option<String>,
    pub diagnostic: String,
    pub sdk: String,
    pub tool_result: String,
    /// Local knowledge snippets explicitly attached to the request.
    pub knowledge: String,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillSource {
    #[default]
    Project,
    Global,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillAvailability {
    #[default]
    Available,
    MissingFile,
    Invalid,
    Unreadable,
}

/// A locally discovered `SKILL.md` instruction folder. Listing skills is
/// read-only: it never executes tasks or changes tool authorization.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantSkill {
    pub name: String,
    pub description: String,
    pub source: SkillSource,
    /// Path shown to the user, relative to the skill root where possible.
    pub location: String,
    pub enabled: bool,
    pub availability: SkillAvailability,
}

/// Provider-reported counts and explicitly public summaries only.
/// Never serialized with conversation history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub summary: String,
}

pub trait AiProvider: Send + Sync {
    /// Blocks the calling worker, pushing text deltas. Never called during indexing.
    fn stream(
        &self,
        request: &AiRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(&str),
    ) -> CoreResult<()>;
    /// The caller is the only authority for tool execution and approval.
    /// Providers without tool support remain regular text-only assistants.
    fn agent(
        &self,
        request: &AiRequest,
        cancel: &AtomicBool,
        _tools: &[McpTool],
        emit: &mut dyn FnMut(&str),
        _call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
    ) -> CoreResult<()> {
        self.stream(request, cancel, emit)
    }
    fn agent_with_usage(
        &self,
        request: &AiRequest,
        cancel: &AtomicBool,
        tools: &[McpTool],
        emit: &mut dyn FnMut(&str),
        call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
        _usage: &mut dyn FnMut(AiUsage),
    ) -> CoreResult<()> {
        if tools.is_empty() {
            self.stream(request, cancel, emit)
        } else {
            self.agent(request, cancel, tools, emit, call)
        }
    }
    fn tools(&self, cancel: &AtomicBool) -> CoreResult<Vec<McpTool>>;
    fn call_tool(&self, name: &str, arguments: &str, cancel: &AtomicBool) -> CoreResult<String>;
}

/// A transcript only contains the visible exchange. No editor snapshots, tools or secrets.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatExchange {
    pub prompt: String,
    pub reply: String,
    pub complete: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ChatRecord {
    /// Unique within a project. A revision orders asynchronous saves of this transcript.
    pub id: i64,
    pub revision: i64,
    pub title: String,
    pub exchanges: Vec<ChatExchange>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CredentialStatus {
    #[default]
    Empty,
    Stored,
    SessionOnly,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CredentialState {
    pub api: CredentialStatus,
    pub mcp: CredentialStatus,
    /// A replaced credential may need manual removal from the OS keychain.
    pub cleanup_failed: bool,
}

pub trait AiService: Send + Sync {
    /// Capture the provider and credentials before handing work to a background thread.
    fn provider(&self) -> CoreResult<std::sync::Arc<dyn AiProvider>>;
    fn settings(&self) -> AiSettings;
    /// Monotonic configuration revision for detecting cross-window updates.
    fn revision(&self) -> u64 {
        0
    }
    /// A blank key retains the current credential only for the same provider and endpoint.
    fn configure(&self, settings: AiSettings, key: String) -> CoreResult<()>;
    /// The MCP token is scoped to its own HTTP endpoint and authentication header.
    fn configure_with_mcp(
        &self,
        settings: AiSettings,
        key: String,
        mcp_key: String,
    ) -> CoreResult<()> {
        if !mcp_key.is_empty() {
            return Err(crate::CoreError::NotImplemented("MCP credentials"));
        }
        self.configure(settings, key)
    }
    /// Update only instructions on top of the latest live settings without overwriting other fields.
    fn configure_rules(&self, instructions: String) -> CoreResult<()> {
        let mut settings = self.settings();
        settings.instructions = instructions;
        self.configure(settings, String::new())
    }
    /// Update only prompt templates on top of the latest live settings.
    fn configure_prompt_templates(&self, templates: Vec<PromptTemplate>) -> CoreResult<()> {
        let mut settings = self.settings();
        settings.prompt_templates = templates;
        self.configure(settings, String::new())
    }
    /// Save configuration only if `expected_revision` still matches the live configuration.
    /// Returns `Ok(false)` without modifying persisted settings when stale.
    fn configure_checked(
        &self,
        expected_revision: u64,
        settings: AiSettings,
        key: String,
        mcp_key: String,
    ) -> CoreResult<bool> {
        if self.revision() != expected_revision {
            return Ok(false);
        }
        self.configure_with_mcp(settings, key, mcp_key)?;
        Ok(true)
    }
    /// Read-only discovery of project and global assistant skills. Never
    /// executes a skill, runs a task or changes tool authorization.
    fn skills(&self, _project_root: Option<&Path>) -> CoreResult<Vec<AssistantSkill>> {
        Ok(Vec::new())
    }
    /// Does not read the system credential store or disclose secret values.
    fn credential_state(&self) -> CredentialState {
        CredentialState::default()
    }
    /// Remove known credential values from a transcript before persistence or export.
    fn redact_chat(&self, _chat: &mut ChatRecord) {}
    /// Wire plugin discovery & Zed runtime resolution without exposing concrete plugin crates.
    #[doc(hidden)]
    fn attach_plugin_context(
        &self,
        _plugins: std::sync::Arc<dyn crate::plugin::PluginService>,
        _provider: std::sync::Arc<dyn crate::PluginDapAiProvider>,
    ) {
    }
    /// Discover enabled plugin MCP context servers along with trust & live connection state.
    fn plugin_context_servers(&self) -> Vec<crate::PluginContextServerState> {
        Vec::new()
    }
    /// Grant or revoke spawn consent for a plugin MCP context server.
    fn set_plugin_context_server_trusted(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _trusted: bool,
    ) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("plugin context servers"))
    }
    /// Immediately evict any pooled context server connections whose plugin or grant was revoked.
    fn sync_plugin_context_servers(&self) -> CoreResult<()> {
        Ok(())
    }
    /// Discover AI slash commands contributed by enabled plugins.
    fn plugin_slash_commands(&self) -> Vec<crate::PluginSlashCommandSpec> {
        Vec::new()
    }
    /// Complete arguments for a plugin-provided slash command.
    fn complete_plugin_slash_command(
        &self,
        _plugin_id: &str,
        _command_name: &str,
        _args: &[String],
    ) -> CoreResult<Vec<crate::PluginSlashCommandCompletion>> {
        Ok(Vec::new())
    }
    /// Execute a plugin-provided slash command into structured output sections.
    fn run_plugin_slash_command(
        &self,
        _plugin_id: &str,
        _command_name: &str,
        _args: &[String],
        _workspace_root: Option<&Path>,
    ) -> CoreResult<crate::PluginSlashCommandOutput> {
        Err(crate::CoreError::NotImplemented("plugin slash commands"))
    }
    /// Request Ghost Text inline completion from authorized `ai.inlineCompletion` plugins.
    fn plugin_inline_completion(
        &self,
        _request: &crate::plugin::AiInlineCompletionInput,
    ) -> CoreResult<Option<crate::plugin::AiInlineCompletionOutput>> {
        Ok(None)
    }
    /// Collect supplemental context snippets from authorized `ai.contextProvider` plugins.
    fn plugin_context_snippets(
        &self,
        _request: &crate::plugin::AiContextProviderInput,
    ) -> CoreResult<Vec<crate::plugin::AiContextSnippet>> {
        Ok(Vec::new())
    }
    /// Discover authorized `ai.tool` contributions.
    fn plugin_ai_tools(&self) -> Vec<crate::plugin::AiToolSpec> {
        Vec::new()
    }
    /// Invoke a registered `ai.tool` plugin with JSON arguments.
    fn run_plugin_ai_tool(
        &self,
        _tool_name: &str,
        _arguments: serde_json::Value,
        _workspace_root: Option<&Path>,
    ) -> CoreResult<crate::plugin::AiToolOutput> {
        Err(crate::CoreError::NotImplemented("plugin ai tools"))
    }
    /// Discover indexed documentation providers contributed by enabled plugins.
    fn plugin_indexed_docs_providers(&self) -> Vec<crate::PluginIndexedDocsProviderSpec> {
        Vec::new()
    }
    /// Suggest available package names for an indexed documentation provider.
    fn suggest_plugin_docs_packages(
        &self,
        _plugin_id: &str,
        _provider_name: &str,
    ) -> CoreResult<Vec<String>> {
        Ok(Vec::new())
    }
    /// Index documentation entries for a package via its plugin provider.
    fn index_plugin_docs(
        &self,
        _plugin_id: &str,
        _provider_name: &str,
        _package_name: &str,
    ) -> CoreResult<std::collections::BTreeMap<String, String>> {
        Err(crate::CoreError::NotImplemented("plugin indexed docs"))
    }
    /// Discover external coding agent servers declared by enabled plugins.
    fn plugin_agent_servers(&self) -> Vec<crate::PluginAgentServerSpec> {
        Vec::new()
    }
    /// Inspect runtime install/running status of external agent servers.
    fn plugin_agent_server_statuses(&self) -> Vec<crate::PluginAgentServerStatus> {
        Vec::new()
    }
    /// Explicitly confirm user trust and launch a plugin-defined external agent server.
    fn launch_plugin_agent_server(
        &self,
        _plugin_id: &str,
        _server_id: &str,
        _trusted_confirm: bool,
        _allow_download: bool,
        _workspace_root: Option<&Path>,
    ) -> CoreResult<crate::PluginAgentServerStatus> {
        Err(crate::CoreError::NotImplemented("plugin agent servers"))
    }
    /// Stop and reap a running plugin-defined external agent server process.
    fn stop_plugin_agent_server(&self, _plugin_id: &str, _server_id: &str) -> CoreResult<()> {
        Err(crate::CoreError::NotImplemented("plugin agent servers"))
    }
}
