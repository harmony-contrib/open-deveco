//! One tool session per submitted Agent prompt. Only the UI owns approval
//! controls, and every reply is bound to a specific pending call.
use super::*;
use open_deveco_core::{
    CoreError, CoreResult,
    ai::{AiProvider, McpTool},
    mcp::AgentSession,
};
use std::{
    collections::HashMap,
    sync::atomic::AtomicU64,
    time::{Duration, Instant},
};

pub(crate) type Local = Arc<dyn AgentSession>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub name: String,
    pub status: &'static str,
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
    pub details: String,
    pub permit: Permit,
}

impl Consent {
    fn new(name: String, details: String, permit: Permit) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            name,
            details,
            permit,
        }
    }
}

pub(super) enum Event {
    Usage(AiUsage),
    Text(String),
    Start(String),
    Finish(bool),
    Ask(Consent),
    Done(Result<(), String>),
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
    pub tx: mpsc::SyncSender<Event>,
    pub cancel: Arc<AtomicBool>,
}

impl Runner {
    fn stopped(&self) -> CoreError {
        CoreError::ProcessFailed(self.cancelled.clone())
    }

    fn confirm_external(&self, name: &str, args: &str) -> CoreResult<()> {
        let (send, recv) = mpsc::channel();
        let details = args
            .chars()
            .flat_map(|c| match c {
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' => {
                    c.escape_unicode().collect::<Vec<_>>()
                }
                _ => vec![c],
            })
            .collect();
        self.tx
            .send(Event::Ask(Consent::new(
                name.to_owned(),
                details,
                Permit::External(send),
            )))
            .map_err(|_| self.stopped())?;
        let started = Instant::now();
        while !self.cancel.load(Ordering::Acquire) && started.elapsed() < Duration::from_secs(90) {
            match recv.recv_timeout(Duration::from_millis(100)) {
                Ok(true) if !self.cancel.load(Ordering::Acquire) => return Ok(()),
                Ok(_) => return Err(CoreError::ProcessFailed(self.denied.clone())),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Err(self.stopped())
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
        let local = self.local.as_ref().ok_or_else(|| self.stopped())?;
        let mut tools = local.tools();
        let mut external = HashMap::new();
        if self.external {
            for t in self.provider.tools(&self.cancel)? {
                // Never let a remote server shadow or impersonate a local tool.
                let name = format!("mcp_{}", t.name);
                if name.len() > 64
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                    || tools.iter().any(|tool| tool.name == name)
                {
                    return Err(CoreError::InvalidInput(name));
                }
                external.insert(name.clone(), t.name.clone());
                tools.push(McpTool { name, ..t });
            }
        }
        let mut call = |name: &str, args: &str| -> CoreResult<String> {
            if self.cancel.load(Ordering::Acquire) {
                return Err(self.stopped());
            }
            if !tools.iter().any(|t| t.name == name) || args.len() > 512 * 1024 {
                return Err(CoreError::InvalidInput(name.to_owned()));
            }
            self.tx
                .send(Event::Start(name.to_owned()))
                .map_err(|_| self.stopped())?;
            let response = if let Some(remote) = external.get(name) {
                self.confirm_external(name, args)
                    .and_then(|()| self.provider.call_tool(remote, args, &self.cancel))
            } else {
                local.call(name, args, &self.cancel)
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

pub(crate) fn decide(id: u64, allow: bool) {
    let pending = chat().with_untracked(|s| {
        let item = s.consent.as_ref().filter(|x| x.id == id)?;
        Some((s.pending.clone()?, item.permit.clone()))
    });
    let Some((request, permit)) = pending else {
        return;
    };
    match permit {
        Permit::Workspace(local_id) => {
            if let Some(local) = &request.local {
                local.decide(local_id, allow)
            }
        }
        Permit::External(reply) => {
            let _ = reply.send(allow);
        }
    }
    chat().update(|c| c.consent = None);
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
        chat().with_untracked(|c|
        !matches!(c.consent.as_ref().map(|p|&p.permit), Some(Permit::Workspace(id)) if *id == a.id))
    });
    let mut events = Vec::new();
    for _ in 0..512 {
        match request.rx.try_recv() {
            Ok(event) => {
                let done = matches!(event, Event::Done(_));
                events.push(event);
                if done {
                    break;
                }
            }
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => {
                events.push(Event::Done(Err(nsh_core::t!("ai.stopped"))));
                break;
            }
        }
    }
    if events.is_empty() && fresh.is_none() {
        return;
    }
    let mut save = false;
    chat().update(|c| {
        let Some(turn) = c.turns.last_mut() else {
            return;
        };
        if let Some(a) = fresh {
            c.consent = Some(Consent::new(
                a.tool.to_owned(),
                a.details,
                Permit::Workspace(a.id),
            ));
        }
        for event in events {
            match event {
                Event::Text(s) => turn.reply.push_str(&s),
                Event::Usage(usage) => {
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
                Event::Start(name) => turn.calls.push(Card {
                    name,
                    status: "agent.running",
                }),
                Event::Ask(item) => c.consent = Some(item),
                Event::Finish(ok) => {
                    c.consent = None;
                    if let Some(last) = turn.calls.last_mut() {
                        last.status = if ok { "agent.done" } else { "agent.failed" }
                    }
                }
                Event::Done(result) => {
                    turn.complete = result.is_ok();
                    if let Err(e) = result {
                        c.error = e;
                    }
                    c.consent = None;
                    c.pending = None;
                    save = true;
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
            tx,
            cancel: Arc::default(),
        };
        let worker = std::thread::spawn(move || runner.run(&AiRequest::default(), true));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let ask = || {
            assert!(matches!(next(),Event::Start(name) if name=="mcp_update"));
            let Event::Ask(item) = next() else {
                panic!("missing approval")
            };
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
}
