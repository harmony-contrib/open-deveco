//! One tool session per submitted Agent prompt. Only the UI owns approval
//! controls, and every reply is bound to a specific pending call.
use super::*;
use open_deveco_core::{
    CoreError, CoreResult,
    ai::{AiProvider, McpTool},
    mcp::AgentSession,
};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU8, AtomicU64},
    time::{Duration, Instant},
};

const MAX_TOOL_NAME: usize = 64;
const ALIAS_PREFIX: &str = "mcp_";
const MAX_AGENT_TOOLS: usize = 128;
const MAX_AGENT_SCHEMA_BYTES: usize = 2 * 1024 * 1024;
const MAX_SKIPPED_NOTICES: usize = 32;
const CONSENT_PENDING: u8 = 0;
const CONSENT_CONSUMED: u8 = 1;
const CONSENT_EXPIRED: u8 = 2;
const EXTERNAL_APPROVAL_TIMEOUT: Duration = Duration::from_secs(90);
pub(crate) const SOURCE_EXTERNAL: &str = "agent.external_source";
pub(crate) const SOURCE_WORKSPACE: &str = "agent.workspace_source";

#[cfg(test)]
static TEST_APPROVAL_TIMEOUT_MS: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) struct TestApprovalTimeoutGuard;

#[cfg(test)]
impl Drop for TestApprovalTimeoutGuard {
    fn drop(&mut self) {
        TEST_APPROVAL_TIMEOUT_MS.store(0, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) fn set_test_approval_timeout(ms: u64) -> TestApprovalTimeoutGuard {
    TEST_APPROVAL_TIMEOUT_MS.store(ms, Ordering::Release);
    TestApprovalTimeoutGuard
}

fn external_approval_timeout() -> Duration {
    #[cfg(test)]
    {
        let ms = TEST_APPROVAL_TIMEOUT_MS.load(Ordering::Acquire);
        if ms > 0 {
            return Duration::from_millis(ms);
        }
    }
    EXTERNAL_APPROVAL_TIMEOUT
}

pub(crate) type Local = Arc<dyn AgentSession>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub name: String,
    pub status: &'static str,
    pub source: Option<&'static str>,
}

#[derive(Clone)]
pub(crate) enum Permit {
    Workspace(u64),
    External(mpsc::Sender<bool>),
}

#[derive(Clone)]
pub(crate) struct Consent {
    pub id: u64,
    pub name: String,
    pub source: Option<&'static str>,
    pub details: String,
    pub permit: Permit,
    state: Arc<AtomicU8>,
}

impl Consent {
    fn new(name: String, source: Option<&'static str>, details: String, permit: Permit) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            name,
            source,
            details,
            permit,
            state: Arc::new(AtomicU8::new(CONSENT_PENDING)),
        }
    }

    pub(crate) fn invalidate(&self) {
        if self
            .state
            .compare_exchange(
                CONSENT_PENDING,
                CONSENT_EXPIRED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
            && let Permit::External(reply) = &self.permit
        {
            let _ = reply.send(false);
        }
    }
}

pub(super) enum Event {
    Ready,
    PreFlightFailed(mentions::ResolveFailure),
    Usage(AiUsage),
    Text(String),
    Start {
        name: String,
        source: Option<&'static str>,
    },
    Finish(bool),
    Skipped {
        name: String,
        source: Option<&'static str>,
    },
    Ask(Consent),
    ClearAsk(u64),
    SlashSections(Vec<open_deveco_core::PluginSlashCommandSection>),
    Done(Result<(), String>),
}

struct RemoteTool {
    raw_name: String,
    display_name: String,
}

fn escape_display(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' => {
                c.escape_unicode().collect::<Vec<_>>()
            }
            _ => vec![c],
        })
        .collect()
}

fn clean_display(raw: &str) -> String {
    let stripped: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_ascii_control())
        .collect();
    escape_display(&stripped)
}

fn tool_hash(raw: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in raw.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let folded = hash ^ (hash >> 24);
    format!("{:010x}", folded & 0x00ff_ffff_ffff)
}

fn ascii_slug(raw: &str) -> String {
    let mut slug = String::with_capacity(raw.len().min(MAX_TOOL_NAME));
    let mut prev_underscore = false;
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            slug.push(byte as char);
            prev_underscore = false;
        } else if !prev_underscore && !slug.is_empty() {
            slug.push('_');
            prev_underscore = true;
        }
    }
    while slug.ends_with('_') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("tool");
    }
    slug
}

fn make_alias(raw: &str, used: &mut HashSet<String>) -> Option<String> {
    if raw.trim().is_empty() || raw.bytes().any(|b| b.is_ascii_control()) {
        return None;
    }
    let clean = raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if clean && ALIAS_PREFIX.len() + raw.len() <= MAX_TOOL_NAME {
        let direct = format!("{ALIAS_PREFIX}{raw}");
        if used.insert(direct.clone()) {
            return Some(direct);
        }
    }
    let tag = tool_hash(raw);
    let slug = ascii_slug(raw);
    for seq in 0usize.. {
        let suffix = if seq == 0 {
            format!("_{tag}")
        } else {
            format!("_{tag}_{seq}")
        };
        let budget = MAX_TOOL_NAME.checked_sub(ALIAS_PREFIX.len() + suffix.len())?;
        let prefix_len = slug.len().min(budget);
        let head = slug[..prefix_len].trim_end_matches('_');
        let head = if head.is_empty() { "t" } else { head };
        let candidate = format!("{ALIAS_PREFIX}{head}{suffix}");
        if used.insert(candidate.clone()) {
            return Some(candidate);
        }
    }
    None
}

fn valid_schema(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .is_ok_and(|v| v.is_object() && (v.get("type").is_none() || v["type"] == "object"))
}

pub(super) fn connect() -> CoreResult<Local> {
    let service =
        crate::store::mcp::service().ok_or(CoreError::NotImplemented("workspace tools"))?;
    let project = state().with_untracked(|s| s.project.clone());
    service.agent(project, crate::store::mcp::hidden_tools())
}

pub(super) struct Runner {
    pub provider: Arc<dyn AiProvider>,
    pub local: Option<Local>,
    pub denied: String,
    pub cancelled: String,
    pub external: bool,
    pub workspace_root: Option<PathBuf>,
    pub tx: mpsc::SyncSender<Event>,
    pub cancel: Arc<AtomicBool>,
}

impl Runner {
    fn stopped(&self) -> CoreError {
        CoreError::ProcessFailed(self.cancelled.clone())
    }

    fn emit_skipped(&self, name: String, count: &mut usize) -> CoreResult<()> {
        if *count >= MAX_SKIPPED_NOTICES {
            return Ok(());
        }
        *count += 1;
        self.tx
            .send(Event::Skipped {
                name,
                source: Some(SOURCE_EXTERNAL),
            })
            .map_err(|_| self.stopped())
    }

    fn register_external_tools(
        &self,
        tools: &mut Vec<McpTool>,
    ) -> CoreResult<HashMap<String, RemoteTool>> {
        let mut external = HashMap::new();
        if !self.external {
            return Ok(external);
        }
        let mut used: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
        let mut used_bytes: usize = tools
            .iter()
            .map(|t| t.name.len() + t.description.len() + t.input_schema.len())
            .sum();
        let mut seen_remote = HashSet::new();
        let mut skipped = 0;
        for t in self.provider.tools(&self.cancel)? {
            if self.cancel.load(Ordering::Acquire) {
                return Err(self.stopped());
            }
            let display_name = clean_display(&t.name);
            if !seen_remote.insert(t.name.clone()) || !valid_schema(&t.input_schema) {
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            }
            let Some(alias) = make_alias(&t.name, &mut used) else {
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            };
            let entry_bytes = alias.len() + t.description.len() + t.input_schema.len();
            if tools.len() >= MAX_AGENT_TOOLS
                || used_bytes.saturating_add(entry_bytes) > MAX_AGENT_SCHEMA_BYTES
            {
                used.remove(&alias);
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            }
            used_bytes += entry_bytes;
            external.insert(
                alias.clone(),
                RemoteTool {
                    raw_name: t.name.clone(),
                    display_name,
                },
            );
            tools.push(McpTool { name: alias, ..t });
        }
        Ok(external)
    }

    fn confirm_external_with_timeout(
        &self,
        name: &str,
        source: Option<&'static str>,
        args: &str,
        timeout: Duration,
    ) -> CoreResult<()> {
        let (send, recv) = mpsc::channel();
        let details = escape_display(args);
        let item = Consent::new(name.to_owned(), source, details, Permit::External(send));
        let ask_id = item.id;
        let state = item.state.clone();
        self.tx.send(Event::Ask(item)).map_err(|_| self.stopped())?;
        let started = Instant::now();
        loop {
            if self.cancel.load(Ordering::Acquire) {
                break;
            }
            let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
                break;
            };
            match recv.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(true)
                    if !self.cancel.load(Ordering::Acquire)
                        && state.load(Ordering::Acquire) != CONSENT_EXPIRED =>
                {
                    let _ = state.compare_exchange(
                        CONSENT_PENDING,
                        CONSENT_CONSUMED,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    return Ok(());
                }
                Ok(_) => {
                    let _ = state.compare_exchange(
                        CONSENT_PENDING,
                        CONSENT_EXPIRED,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    return Err(CoreError::ProcessFailed(self.denied.clone()));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        state.store(CONSENT_EXPIRED, Ordering::Release);
        let _ = self.tx.send(Event::ClearAsk(ask_id));
        Err(self.stopped())
    }

    fn confirm_external(
        &self,
        name: &str,
        source: Option<&'static str>,
        args: &str,
    ) -> CoreResult<()> {
        self.confirm_external_with_timeout(name, source, args, external_approval_timeout())
    }

    fn register_plugin_tools(
        &self,
        tools: &mut Vec<McpTool>,
    ) -> CoreResult<HashMap<String, String>> {
        let mut plugin_tools = HashMap::new();
        let Some(ai_service) = crate::services::app_services().ai else {
            return Ok(plugin_tools);
        };
        let mut used: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
        let mut used_bytes: usize = tools
            .iter()
            .map(|t| t.name.len() + t.description.len() + t.input_schema.len())
            .sum();
        let mut seen_plugin = HashSet::new();
        let mut skipped = 0;
        for spec in ai_service.plugin_ai_tools() {
            if self.cancel.load(Ordering::Acquire) {
                return Err(self.stopped());
            }
            if !spec.executable {
                continue;
            }
            let display_name = clean_display(&spec.name);
            let schema = if spec.parameters_schema.is_null() {
                r#"{"type":"object"}"#.to_owned()
            } else {
                serde_json::to_string(&spec.parameters_schema).unwrap_or_default()
            };
            if !seen_plugin.insert(spec.name.clone()) || !valid_schema(&schema) {
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            }
            let clean_direct = !spec.name.trim().is_empty()
                && spec.name.len() <= MAX_TOOL_NAME
                && !spec.name.bytes().any(|b| b.is_ascii_control())
                && used.insert(spec.name.clone());
            let tool_key = if clean_direct {
                spec.name.clone()
            } else if let Some(alias) = make_alias(&spec.name, &mut used) {
                alias
            } else {
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            };
            let entry_bytes = tool_key.len() + spec.description.len() + schema.len();
            if tools.len() >= MAX_AGENT_TOOLS
                || used_bytes.saturating_add(entry_bytes) > MAX_AGENT_SCHEMA_BYTES
            {
                used.remove(&tool_key);
                self.emit_skipped(display_name, &mut skipped)?;
                continue;
            }
            used_bytes += entry_bytes;
            plugin_tools.insert(tool_key.clone(), spec.name);
            tools.push(McpTool {
                name: tool_key,
                description: spec.description,
                input_schema: schema,
            });
        }
        Ok(plugin_tools)
    }

    pub fn run(&self, req: &AiRequest, agent: bool) -> CoreResult<()> {
        let mut emit = |s: &str| {
            if !s.is_empty() && self.tx.send(Event::Text(s.to_owned())).is_err() {
                self.cancel.store(true, Ordering::Release);
            }
        };
        let mut usage = |value| {
            if self.tx.send(Event::Usage(value)).is_err() {
                self.cancel.store(true, Ordering::Release);
            }
        };
        if !agent {
            return self.provider.agent_with_usage(
                req,
                &self.cancel,
                &[],
                &mut emit,
                &mut |_, _| Err(self.stopped()),
                &mut usage,
            );
        }
        let local = self.local.as_ref();
        let mut tools = local.map(|session| session.tools()).unwrap_or_default();
        let external = self.register_external_tools(&mut tools)?;
        let plugin_tools = self.register_plugin_tools(&mut tools)?;
        if local.is_none() && external.is_empty() && plugin_tools.is_empty() {
            return Err(self.stopped());
        }
        let mut call = |name: &str, args: &str| -> CoreResult<String> {
            if self.cancel.load(Ordering::Acquire) {
                return Err(self.stopped());
            }
            if !tools.iter().any(|t| t.name == name) || args.len() > 512 * 1024 {
                return Err(CoreError::InvalidInput(name.to_owned()));
            }
            let remote = external.get(name);
            let plugin_name = plugin_tools.get(name);
            let (display_name, source) = match (remote, plugin_name) {
                (Some(entry), _) => (entry.display_name.clone(), Some(SOURCE_EXTERNAL)),
                (None, Some(spec_name)) => (clean_display(spec_name), Some(SOURCE_EXTERNAL)),
                (None, None) => (name.to_owned(), Some(SOURCE_WORKSPACE)),
            };
            self.tx
                .send(Event::Start {
                    name: display_name.clone(),
                    source,
                })
                .map_err(|_| self.stopped())?;
            let response = if let Some(entry) = remote {
                self.confirm_external(&display_name, source, args)
                    .and_then(|()| self.provider.call_tool(&entry.raw_name, args, &self.cancel))
            } else if let Some(spec_name) = plugin_name {
                let parsed: serde_json::Value = if args.trim().is_empty() {
                    serde_json::json!({})
                } else {
                    serde_json::from_str(args)
                        .map_err(|err| CoreError::InvalidInput(err.to_string()))?
                };
                self.confirm_external(&display_name, source, args)
                    .and_then(|()| {
                        let svc = crate::services::app_services()
                            .ai
                            .ok_or(CoreError::NotImplemented("plugin ai tools"))?;
                        let out = svc.run_plugin_ai_tool(
                            spec_name,
                            parsed,
                            self.workspace_root.as_deref(),
                        )?;
                        if out.is_error {
                            Err(CoreError::ProcessFailed(out.content))
                        } else {
                            Ok(out.content)
                        }
                    })
            } else if let Some(local) = local {
                local.call(name, args, &self.cancel)
            } else {
                Err(self.stopped())
            };
            self.tx
                .send(Event::Finish(response.is_ok()))
                .map_err(|_| self.stopped())?;
            response
        };
        self.provider
            .agent_with_usage(req, &self.cancel, &tools, &mut emit, &mut call, &mut usage)
    }
}

pub(crate) fn decide_request(id: u64, allow: bool) -> bool {
    let pending = chat().with_untracked(|s| {
        let request = s.pending.clone()?;
        let item = s.consent.as_ref().filter(|x| x.id == id)?;
        if request.cancel.load(Ordering::Acquire) {
            return None;
        }
        Some((request, item.clone()))
    });
    let Some((request, item)) = pending else {
        chat().update(|c| {
            if c.consent.as_ref().is_some_and(|x| x.id == id)
                && let Some(old) = c.consent.take()
            {
                old.invalidate();
            }
        });
        return false;
    };
    if item
        .state
        .compare_exchange(
            CONSENT_PENDING,
            CONSENT_CONSUMED,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
        || request.cancel.load(Ordering::Acquire)
    {
        item.state.store(CONSENT_EXPIRED, Ordering::Release);
        chat().update(|c| {
            if c.consent.as_ref().is_some_and(|x| x.id == id) {
                c.consent = None;
            }
        });
        return false;
    }
    match &item.permit {
        Permit::Workspace(local_id) => {
            if let Some(local) = &request.local {
                local.decide(*local_id, allow)
            }
        }
        Permit::External(reply) => {
            let _ = reply.send(allow);
        }
    }
    chat().update(|c| {
        if c.consent.as_ref().is_some_and(|x| x.id == id) {
            c.consent = None;
        }
    });
    true
}

pub(crate) fn decide(id: u64, allow: bool) {
    let _ = decide_request(id, allow);
}

pub(super) fn poll() {
    let Some(request) = chat().with_untracked(|c| c.pending.clone()) else {
        return;
    };
    if let Some(session) = &request.local {
        session.poll_editor(&mut crate::store::mcp::editor);
    }
    let approval = request
        .local
        .as_ref()
        .and_then(|s| s.poll(&mut crate::store::mcp::snapshot));
    let fresh = approval.filter(|a| {
        chat().with_untracked(|c| {
            !matches!(
                c.consent.as_ref().map(|p| &p.permit),
                Some(Permit::Workspace(id)) if *id == a.id
            )
        })
    });
    let mut events = Vec::new();
    for _ in 0..512 {
        match request.rx.try_recv() {
            Ok(event) => {
                let done = matches!(event, Event::Done(_) | Event::PreFlightFailed(_));
                events.push(event);
                if done {
                    break;
                }
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                let preflight = chat().with_untracked(|c| {
                    c.staged
                        .as_ref()
                        .is_some_and(|s| s.request_id == request.request_id)
                });
                if preflight {
                    events.push(Event::PreFlightFailed(mentions::ResolveFailure {
                        item_id: None,
                        item_title: None,
                        message: nsh_core::t!("ai.stopped"),
                        cancelled: false,
                    }));
                } else {
                    events.push(Event::Done(Err(nsh_core::t!("ai.stopped"))));
                }
                break;
            }
        }
    }
    if events.is_empty() && fresh.is_none() {
        return;
    }
    let mut save = false;
    chat().update(|c| {
        if !c
            .pending
            .as_ref()
            .is_some_and(|p| p.request_id == request.request_id)
        {
            return;
        }
        if let Some(a) = fresh
            && (c.staged.is_none() || events.iter().any(|e| matches!(e, Event::Ready)))
        {
            if let Some(old) = c.consent.take() {
                old.invalidate();
            }
            c.consent = Some(Consent::new(
                a.tool.to_owned(),
                Some(SOURCE_WORKSPACE),
                a.details,
                Permit::Workspace(a.id),
            ));
        }
        for event in events {
            match event {
                Event::Ready => {
                    if let Some(staged) = c.staged.take() {
                        c.turns.push(staged.turn);
                        save = true;
                    }
                }
                Event::PreFlightFailed(failure) => {
                    if let Some(old) = c.consent.take() {
                        old.invalidate();
                    }
                    c.pending = None;
                    if let Some(staged) = c.staged.take() {
                        super::handle_preflight_failure(c, staged.draft, failure);
                    } else {
                        c.error = failure.display_message();
                    }
                }
                Event::Text(s) => {
                    if let Some(turn) = c.turns.last_mut() {
                        turn.reply.push_str(&s);
                    }
                }
                Event::SlashSections(sections) => {
                    if let Some(turn) = c.turns.last_mut() {
                        turn.slash_sections = sections;
                    }
                }
                Event::Usage(usage) => {
                    let Some(turn) = c.turns.last_mut() else {
                        continue;
                    };
                    let sum = |total: Option<u64>, value: Option<u64>| {
                        value
                            .map(|n| total.unwrap_or(0).saturating_add(n))
                            .or(total)
                    };
                    turn.usage.input = sum(turn.usage.input, usage.input);
                    turn.usage.output = sum(turn.usage.output, usage.output);
                    if !usage.summary.is_empty() {
                        turn.usage.summary = usage.summary;
                    }
                }
                Event::Start { name, source } => {
                    if let Some(turn) = c.turns.last_mut() {
                        turn.calls.push(Card {
                            name,
                            status: "agent.running",
                            source,
                        });
                    }
                }
                Event::Skipped { name, source } => {
                    if let Some(turn) = c.turns.last_mut() {
                        turn.calls.push(Card {
                            name,
                            status: "agent.skipped",
                            source,
                        });
                    }
                }
                Event::Ask(item) => {
                    if let Some(old) = c.consent.take() {
                        old.invalidate();
                    }
                    c.consent = Some(item);
                }
                Event::ClearAsk(ask_id) => {
                    if c.consent.as_ref().is_some_and(|item| item.id == ask_id)
                        && let Some(old) = c.consent.take()
                    {
                        old.invalidate();
                    }
                }
                Event::Finish(ok) => {
                    if let Some(old) = c.consent.take() {
                        old.invalidate();
                    }
                    if let Some(last) = c.turns.last_mut().and_then(|t| t.calls.last_mut())
                        && last.status == "agent.running"
                    {
                        last.status = if ok { "agent.done" } else { "agent.failed" };
                    }
                }
                Event::Done(result) => {
                    if let Some(turn) = c.turns.last_mut() {
                        turn.complete = result.is_ok();
                        save = true;
                    }
                    if let Err(e) = result {
                        c.error = e;
                    }
                    if let Some(old) = c.consent.take() {
                        old.invalidate();
                    }
                    c.pending = None;
                }
            }
        }
    });
    if save {
        history::save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Tools(Mutex<Vec<String>>);

    impl AgentSession for Tools {
        fn tools(&self) -> Vec<McpTool> {
            vec![]
        }
        fn call(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            panic!("remote tools must not be forwarded to the workspace")
        }
        fn decide(&self, _: u64, _: bool) {
            panic!("unexpected local consent");
        }
        fn stop(&self) {}
        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }
    }

    impl AiProvider for Tools {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            panic!("agent must request tool support")
        }
        fn agent(
            &self,
            _: &AiRequest,
            _: &AtomicBool,
            tools: &[McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
        ) -> CoreResult<()> {
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].name, "mcp_update");
            assert!(call("update", "{}").is_err());
            emit(&call("mcp_update", r#"{"path":"a"}"#)?);
            call("mcp_update", r#"{"path":"b"}"#)?;
            Ok(())
        }
        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(vec![McpTool {
                name: "update".into(),
                description: String::new(),
                input_schema: "{}".into(),
            }])
        }
        fn call_tool(&self, name: &str, args: &str, _: &AtomicBool) -> CoreResult<String> {
            assert_eq!(name, "update");
            self.0.lock().unwrap().push(args.into());
            Ok("updated".into())
        }
    }

    #[test]
    fn remote_permission_cannot_be_reused_for_another_call() {
        let tools = Arc::new(Tools(Mutex::new(vec![])));
        let (tx, rx) = mpsc::sync_channel(8);
        let runner = Runner {
            provider: tools.clone(),
            local: Some(tools.clone()),
            denied: "denied".into(),
            cancelled: "cancelled".into(),
            external: true,
            workspace_root: None,
            tx,
            cancel: Arc::default(),
        };
        let worker = std::thread::spawn(move || runner.run(&AiRequest::default(), true));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let ask = || {
            assert!(matches!(
                next(),
                Event::Start { name, source }
                    if name == "update" && source == Some(SOURCE_EXTERNAL)
            ));
            let Event::Ask(item) = next() else {
                panic!("missing approval")
            };
            assert_eq!(item.name, "update");
            assert_eq!(item.source, Some(SOURCE_EXTERNAL));
            let Permit::External(reply) = item.permit else {
                panic!("wrong authority")
            };
            (item.id, item.details, reply)
        };
        let (first, details, allow) = ask();
        assert_eq!(details, r#"{"path":"a"}"#);
        assert!(tools.0.lock().unwrap().is_empty());
        allow.send(true).unwrap();
        assert!(matches!(next(), Event::Finish(true)));
        assert!(matches!(next(),Event::Text(result) if result=="updated"));
        let (second, details, deny) = ask();
        assert_ne!(first, second);
        assert_eq!(details, r#"{"path":"b"}"#);
        assert!(allow.send(true).is_err());
        deny.send(false).unwrap();
        assert!(matches!(next(), Event::Finish(false)));
        assert!(worker.join().unwrap().is_err());
        assert_eq!(*tools.0.lock().unwrap(), [r#"{"path":"a"}"#]);
    }

    struct MixedSession {
        local_calls: Mutex<Vec<String>>,
        remote_calls: Mutex<Vec<(String, String)>>,
    }

    impl AgentSession for MixedSession {
        fn tools(&self) -> Vec<McpTool> {
            vec![
                McpTool {
                    name: "read_file".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "mcp_update".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
            ]
        }

        fn call(&self, name: &str, args: &str, _: &AtomicBool) -> CoreResult<String> {
            self.local_calls
                .lock()
                .unwrap()
                .push(format!("{name}:{args}"));
            Ok(format!("local:{name}"))
        }

        fn decide(&self, _: u64, _: bool) {
            panic!("unexpected local consent");
        }

        fn stop(&self) {}

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }
    }

    impl AiProvider for MixedSession {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            panic!("agent must request tool support")
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            let long_a = "very_long_namespace_segment_that_exceeds_sixty_four_bytes_alpha_001";
            let long_b = "very_long_namespace_segment_that_exceeds_sixty_four_bytes_alpha_002";
            Ok(vec![
                McpTool {
                    name: "search_docs".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "docs.search".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "docs_search".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "ns:find".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "update".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: long_a.into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: long_b.into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "broken.schema".into(),
                    description: String::new(),
                    input_schema: r#"{"type":"string"}"#.into(),
                },
                McpTool {
                    name: "docs.search".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: String::new(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
            ])
        }

        fn agent(
            &self,
            _: &AiRequest,
            _: &AtomicBool,
            tools: &[McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
        ) -> CoreResult<()> {
            assert_eq!(tools.len(), 9);
            let mut unique = HashSet::new();
            for tool in tools {
                assert!(tool.name.len() <= MAX_TOOL_NAME, "{}", tool.name);
                assert!(
                    tool.name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                    "{}",
                    tool.name
                );
                assert!(unique.insert(tool.name.as_str()), "{}", tool.name);
            }
            assert!(tools.iter().any(|t| t.name == "read_file"));
            assert!(tools.iter().any(|t| t.name == "mcp_update"));
            assert!(tools.iter().any(|t| t.name == "mcp_search_docs"));
            assert!(tools.iter().any(|t| t.name == "mcp_docs_search"));

            let dotted = tools
                .iter()
                .find(|t| t.name.starts_with("mcp_docs_search_"))
                .expect("dotted alias")
                .name
                .clone();
            let colon = tools
                .iter()
                .find(|t| t.name.starts_with("mcp_ns_find_"))
                .expect("colon alias")
                .name
                .clone();
            let disambiguated_update = tools
                .iter()
                .find(|t| t.name.starts_with("mcp_update_"))
                .expect("local collision alias")
                .name
                .clone();
            let long_aliases: Vec<_> = tools
                .iter()
                .filter(|t| t.name.starts_with("mcp_very_long_namespace_"))
                .collect();
            assert_eq!(long_aliases.len(), 2);
            assert_ne!(long_aliases[0].name, long_aliases[1].name);

            assert!(call("docs.search", "{}").is_err());
            emit(&call("read_file", r#"{"path":"Entry.ets"}"#)?);
            emit(&call("mcp_update", r#"{"local":true}"#)?);
            emit(&call(&dotted, r#"{"q":"arkui"}"#)?);
            emit(&call("mcp_docs_search", r#"{"q":"clean"}"#)?);
            emit(&call(&colon, r#"{"id":"1"}"#)?);
            emit(&call(&disambiguated_update, r#"{"remote":true}"#)?);
            Ok(())
        }

        fn call_tool(&self, name: &str, args: &str, _: &AtomicBool) -> CoreResult<String> {
            self.remote_calls
                .lock()
                .unwrap()
                .push((name.to_owned(), args.to_owned()));
            Ok(format!("remote:{name}"))
        }
    }

    #[test]
    fn mixed_dotted_colon_and_long_external_tools_alias_deterministically_without_blocking_workspace()
     {
        let session = Arc::new(MixedSession {
            local_calls: Mutex::new(Vec::new()),
            remote_calls: Mutex::new(Vec::new()),
        });
        let (tx, rx) = mpsc::sync_channel(64);
        let runner = Runner {
            provider: session.clone(),
            local: Some(session.clone()),
            denied: "denied".into(),
            cancelled: "cancelled".into(),
            external: true,
            workspace_root: None,
            tx,
            cancel: Arc::default(),
        };
        let worker = std::thread::spawn(move || runner.run(&AiRequest::default(), true));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();

        assert!(matches!(
            next(),
            Event::Skipped { name, source } if name == "broken.schema" && source == Some(SOURCE_EXTERNAL)
        ));
        assert!(matches!(
            next(),
            Event::Skipped { name, source } if name == "docs.search" && source == Some(SOURCE_EXTERNAL)
        ));
        assert!(matches!(
            next(),
            Event::Skipped { name, source } if name.is_empty() && source == Some(SOURCE_EXTERNAL)
        ));

        assert!(matches!(
            next(),
            Event::Start { name, source } if name == "read_file" && source == Some(SOURCE_WORKSPACE)
        ));
        assert!(matches!(next(), Event::Finish(true)));
        assert!(matches!(next(), Event::Text(text) if text == "local:read_file"));

        assert!(matches!(
            next(),
            Event::Start { name, source } if name == "mcp_update" && source == Some(SOURCE_WORKSPACE)
        ));
        assert!(matches!(next(), Event::Finish(true)));
        assert!(matches!(next(), Event::Text(text) if text == "local:mcp_update"));

        for (expected_name, expected_args) in [
            ("docs.search", r#"{"q":"arkui"}"#),
            ("docs_search", r#"{"q":"clean"}"#),
            ("ns:find", r#"{"id":"1"}"#),
            ("update", r#"{"remote":true}"#),
        ] {
            assert!(matches!(
                next(),
                Event::Start { name, source }
                    if name == expected_name && source == Some(SOURCE_EXTERNAL)
            ));
            let Event::Ask(item) = next() else {
                panic!("missing external approval for {expected_name}");
            };
            assert_eq!(item.name, expected_name);
            assert_eq!(item.source, Some(SOURCE_EXTERNAL));
            assert_eq!(item.details, expected_args);
            let Permit::External(allow) = item.permit else {
                panic!("expected external permit for {expected_name}");
            };
            allow.send(true).unwrap();
            assert!(matches!(next(), Event::Finish(true)));
            let expected_reply = format!("remote:{expected_name}");
            assert!(matches!(next(), Event::Text(text) if text == expected_reply));
        }

        worker.join().unwrap().unwrap();
        assert_eq!(
            *session.local_calls.lock().unwrap(),
            [
                r#"read_file:{"path":"Entry.ets"}"#,
                r#"mcp_update:{"local":true}"#,
            ]
        );
        assert_eq!(
            *session.remote_calls.lock().unwrap(),
            [
                ("docs.search".to_owned(), r#"{"q":"arkui"}"#.to_owned()),
                ("docs_search".to_owned(), r#"{"q":"clean"}"#.to_owned()),
                ("ns:find".to_owned(), r#"{"id":"1"}"#.to_owned()),
                ("update".to_owned(), r#"{"remote":true}"#.to_owned()),
            ]
        );
    }

    struct OverflowProvider;

    impl AgentSession for OverflowProvider {
        fn tools(&self) -> Vec<McpTool> {
            vec![McpTool {
                name: "local_only".into(),
                description: String::new(),
                input_schema: "{}".into(),
            }]
        }

        fn call(&self, name: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            Ok(name.to_owned())
        }

        fn decide(&self, _: u64, _: bool) {}

        fn stop(&self) {}

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            None
        }
    }

    impl AiProvider for OverflowProvider {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            unreachable!()
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok((0..MAX_AGENT_TOOLS + 4)
                .map(|i| McpTool {
                    name: format!("tool.{i}"),
                    description: String::new(),
                    input_schema: "{}".into(),
                })
                .collect())
        }

        fn agent(
            &self,
            _: &AiRequest,
            _: &AtomicBool,
            tools: &[McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
        ) -> CoreResult<()> {
            assert_eq!(tools.len(), MAX_AGENT_TOOLS);
            emit(&call("local_only", "{}")?);
            Ok(())
        }

        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            unreachable!()
        }
    }

    #[test]
    fn aliasing_stays_deterministic_across_orders_and_skips_capacity_overflow() {
        let mut forward = HashSet::new();
        let a_dotted = make_alias("docs.search", &mut forward).unwrap();
        let a_clean = make_alias("docs_search", &mut forward).unwrap();
        let mut reverse = HashSet::new();
        let b_clean = make_alias("docs_search", &mut reverse).unwrap();
        let b_dotted = make_alias("docs.search", &mut reverse).unwrap();
        assert_eq!(a_dotted, b_dotted);
        assert_eq!(a_clean, b_clean);
        assert_eq!(a_clean, "mcp_docs_search");
        assert_ne!(a_dotted, a_clean);

        let provider = Arc::new(OverflowProvider);
        let (tx, rx) = mpsc::sync_channel(32);
        let runner = Runner {
            provider: provider.clone(),
            local: Some(provider),
            denied: "denied".into(),
            cancelled: "cancelled".into(),
            external: true,
            workspace_root: None,
            tx,
            cancel: Arc::default(),
        };
        runner.run(&AiRequest::default(), true).unwrap();
        let events: Vec<_> = rx.try_iter().collect();
        let skipped_count = events
            .iter()
            .filter(|e| matches!(e, Event::Skipped { .. }))
            .count();
        assert_eq!(skipped_count, 5);
        assert!(events.iter().any(
            |e| matches!(e, Event::Start { name, source } if name == "local_only" && *source == Some(SOURCE_WORKSPACE))
        ));
    }

    #[test]
    fn confirm_external_timeout_emits_clear_ask_and_marks_consent_expired() {
        struct DelayedTool(Mutex<Vec<String>>);

        impl AgentSession for DelayedTool {
            fn tools(&self) -> Vec<McpTool> {
                vec![]
            }
            fn call(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
                unreachable!()
            }
            fn decide(&self, _: u64, _: bool) {
                unreachable!()
            }
            fn stop(&self) {}
            fn poll(
                &self,
                _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
            ) -> Option<open_deveco_core::mcp::Approval> {
                None
            }
        }

        impl AiProvider for DelayedTool {
            fn stream(
                &self,
                _: &AiRequest,
                _: &AtomicBool,
                _: &mut dyn FnMut(&str),
            ) -> CoreResult<()> {
                unreachable!()
            }
            fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
                Ok(vec![McpTool {
                    name: "slow_write".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                }])
            }
            fn agent(
                &self,
                _: &AiRequest,
                _: &AtomicBool,
                tools: &[McpTool],
                _: &mut dyn FnMut(&str),
                call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
            ) -> CoreResult<()> {
                let err = call(&tools[0].name, r#"{"path":"a.ets"}"#).unwrap_err();
                Err(err)
            }
            fn call_tool(&self, name: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
                self.0.lock().unwrap().push(name.to_owned());
                Ok("ok".into())
            }
        }

        let _timeout = set_test_approval_timeout(60);
        let tool = Arc::new(DelayedTool(Mutex::new(Vec::new())));
        let (tx, rx) = mpsc::sync_channel(16);
        let runner = Runner {
            provider: tool.clone(),
            local: Some(tool.clone()),
            denied: "denied".into(),
            cancelled: "cancelled".into(),
            external: true,
            workspace_root: None,
            tx,
            cancel: Arc::default(),
        };
        let worker = std::thread::spawn(move || runner.run(&AiRequest::default(), true));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();

        assert!(matches!(
            next(),
            Event::Start { name, source } if name == "slow_write" && source == Some(SOURCE_EXTERNAL)
        ));
        let Event::Ask(item) = next() else {
            panic!("expected pending consent event");
        };
        let ask_id = item.id;
        assert_eq!(item.state.load(Ordering::Acquire), CONSENT_PENDING);
        assert!(matches!(next(), Event::ClearAsk(id) if id == ask_id));
        assert!(matches!(next(), Event::Finish(false)));
        assert!(worker.join().unwrap().is_err());
        assert_eq!(item.state.load(Ordering::Acquire), CONSENT_EXPIRED);
        assert!(tool.0.lock().unwrap().is_empty());
        if let Permit::External(reply) = &item.permit {
            assert!(reply.send(true).is_err());
        }
    }

    #[test]
    fn plugin_ai_tool_registers_requires_consent_and_executes() {
        use open_deveco_core::ai::AiService;
        use open_deveco_core::plugin::{AiToolOutput, AiToolSpec};

        struct Restore(open_deveco_core::AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }
        struct PluginAiSvc(Mutex<Vec<(String, serde_json::Value)>>);
        impl AiService for PluginAiSvc {
            fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
                unreachable!()
            }
            fn settings(&self) -> open_deveco_core::ai::AiSettings {
                Default::default()
            }
            fn configure(&self, _: open_deveco_core::ai::AiSettings, _: String) -> CoreResult<()> {
                Ok(())
            }
            fn plugin_ai_tools(&self) -> Vec<AiToolSpec> {
                vec![AiToolSpec {
                    id: "kits.lookup_api".into(),
                    plugin_id: "kits".into(),
                    name: "lookup_api".into(),
                    description: "Look up HarmonyOS API".into(),
                    parameters_schema: serde_json::json!({"type": "object"}),
                    executable: true,
                    timeout_ms: 1000,
                }]
            }
            fn run_plugin_ai_tool(
                &self,
                tool_name: &str,
                arguments: serde_json::Value,
                _: Option<&std::path::Path>,
            ) -> CoreResult<AiToolOutput> {
                self.0
                    .lock()
                    .unwrap()
                    .push((tool_name.to_owned(), arguments));
                Ok(AiToolOutput {
                    content: "UIContext API OK".into(),
                    is_error: false,
                })
            }
        }
        struct AgentMock;
        impl AiProvider for AgentMock {
            fn stream(
                &self,
                _: &AiRequest,
                _: &AtomicBool,
                _: &mut dyn FnMut(&str),
            ) -> CoreResult<()> {
                unreachable!()
            }
            fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
                Ok(Vec::new())
            }
            fn agent(
                &self,
                _: &AiRequest,
                _: &AtomicBool,
                tools: &[McpTool],
                emit: &mut dyn FnMut(&str),
                call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
            ) -> CoreResult<()> {
                assert!(tools.iter().any(|t| t.name == "lookup_api"));
                let reply = call("lookup_api", r#"{"symbol":"Router"}"#)?;
                emit(&reply);
                Ok(())
            }
            fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
                unreachable!()
            }
        }

        let ai_svc = Arc::new(PluginAiSvc(Mutex::new(Vec::new())));
        let prev = crate::services::app_services();
        let _restore = Restore(prev.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            ai: Some(ai_svc.clone()),
            ..prev
        });

        let (tx, rx) = mpsc::sync_channel(16);
        let runner = Runner {
            provider: Arc::new(AgentMock),
            local: None,
            denied: "denied".into(),
            cancelled: "cancelled".into(),
            external: false,
            workspace_root: Some(PathBuf::from("/tmp/ws")),
            tx,
            cancel: Arc::default(),
        };
        let worker = std::thread::spawn(move || runner.run(&AiRequest::default(), true));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(
            next(),
            Event::Start { name, source } if name == "lookup_api" && source == Some(SOURCE_EXTERNAL)
        ));
        let Event::Ask(consent) = next() else {
            panic!("expected consent for plugin ai.tool");
        };
        let Permit::External(reply) = consent.permit else {
            panic!("expected external consent");
        };
        reply.send(true).unwrap();
        assert!(matches!(next(), Event::Finish(true)));
        assert!(matches!(next(), Event::Text(txt) if txt == "UIContext API OK"));
        worker.join().unwrap().unwrap();
        assert_eq!(ai_svc.0.lock().unwrap().len(), 1);
    }
}
