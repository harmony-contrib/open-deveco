//! The previewer connects back to a private command socket, then announces its
//! authenticated loopback WebSocket. Only the newest frame crosses the UI boundary.
use crate::{
    ArkPreviewService,
    project::Project,
    protocol::{self, command, invalid},
    quick::{self, Artifact},
};
use futures_util::{SinkExt, StreamExt};
use open_deveco_core::{
    PreviewFailure, PreviewFrame, PreviewInputEvent, PreviewRequest, PreviewState, PreviewUpdate,
};
use std::{
    io,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
    sync::mpsc,
    time::{Instant, timeout},
};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const START: Duration = Duration::from_secs(15);

#[derive(Debug)]
struct Output {
    target: Option<PreviewDebugTarget>,
    state: PreviewState,
    changes: PreviewUpdate,
    recent_errors: Vec<String>,
}
#[derive(Clone, Debug)]
struct Shared(Arc<Mutex<Output>>);
impl Shared {
    fn edit<R>(&self, f: impl FnOnce(&mut Output) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn log(&self, line: String) {
        self.edit(|s| {
            let line: String = line.chars().take(2048).collect();
            let logs = &mut s.changes.logs;
            if logs.len() >= 128 {
                logs.drain(..32);
            }
            if looks_like_error(&line) {
                if s.recent_errors.len() >= 16 {
                    s.recent_errors.remove(0);
                }
                s.recent_errors.push(line.clone());
            }
            logs.push(line);
        });
    }
    fn recent_errors(&self) -> Vec<String> {
        self.edit(|s| s.recent_errors.clone())
    }
    fn set_error(&self, message: String, entry_file: &Path) {
        let details = self.recent_errors();
        let failure =
            PreviewFailure::from_output(&message, Some(entry_file.to_path_buf()), &details);
        self.edit(|s| {
            s.changes.error = Some(message);
            s.changes.failure = Some(failure);
        });
    }
}

fn looks_like_error(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.contains("0 error") || lower.contains("no errors") {
        return false;
    }
    [
        "error",
        "failed",
        "failure",
        "exception",
        "uncaught",
        "cannot resolve",
        "cannot find",
        "not assignable",
        "unresolved",
        "syntax",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// A generation is shared by all viewports. Exactly one worker runs Hvigor,
/// and everyone sees the selected artifacts or the same build failure.
#[derive(Debug, Default)]
pub(super) struct Build {
    artifact: tokio::sync::OnceCell<Result<Arc<Artifact>, String>>,
    // Different generations use the same Hvigor output and watch config.
    writer: Arc<tokio::sync::Mutex<()>>,
}
impl Build {
    pub fn next(&self) -> Self {
        Self {
            writer: self.writer.clone(),
            ..Default::default()
        }
    }
    async fn prepare(
        &self,
        request: &PreviewRequest,
        output: &Shared,
    ) -> io::Result<Arc<Artifact>> {
        self.artifact
            .get_or_init(|| async {
                let _writer = self.writer.lock().await;
                compile(request, output)
                    .await
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            })
            .await
            .clone()
            .map_err(invalid)
    }
}

#[derive(Debug, Clone)]
struct Change {
    request: PreviewRequest,
    build: Arc<Build>,
}

struct Prepared {
    change: Change,
    artifact: Arc<Artifact>,
    patch: io::Result<Vec<Vec<u8>>>,
}

impl Change {
    async fn prepare(
        self,
        before: Arc<Artifact>,
        inspector: serde_json::Value,
        output: Shared,
        scale: u16,
        emulate_font_scale: bool,
    ) -> io::Result<Prepared> {
        let artifact = self.build.prepare(&self.request, &output).await?;
        let mut target = self.request.clone();
        // Native system scaling also applies to components replaced later.
        let scale = if emulate_font_scale {
            scale
        } else {
            target.target.profile.font_scale = 100;
            100
        };
        let patch = if !Arc::ptr_eq(&before, &artifact) || target.target.profile.font_scale != scale
        {
            quick::patch(&before, &artifact, &inspector, &target, scale).await
        } else {
            Ok(Vec::new())
        };
        Ok(Prepared {
            change: self,
            artifact,
            patch,
        })
    }
}
use open_deveco_core::{DapService, DebugSessionConfig, DebugSessionStatus, PreviewDebugTarget};

#[derive(Clone)]
pub(super) struct DebugRequest {
    pub dap: Arc<dyn DapService>,
    pub config: DebugSessionConfig,
}
struct Attachment {
    dap: Arc<dyn DapService>,
    target: PreviewDebugTarget,
}
impl Drop for Attachment {
    fn drop(&mut self) {
        if let Err(e) = self.dap.stop_session(&self.target.handle) {
            log::warn!("Stop Previewer debugger: {e}");
        }
    }
}

struct Job {
    debug: Option<DebugRequest>,
    source_map: Option<std::path::PathBuf>,
    request: PreviewRequest,
    output: Shared,
    input: mpsc::Receiver<PreviewInputEvent>,
    build: Arc<Build>,
    refresh: tokio::sync::watch::Receiver<Change>,
}

#[derive(Debug)]
pub(super) struct Session {
    tx: Option<mpsc::UnboundedSender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
    active: Option<(Shared, mpsc::Sender<PreviewInputEvent>)>,
    refresh: Option<tokio::sync::watch::Sender<Change>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Session {
    pub fn new() -> io::Result<Self> {
        let (tx, rx) = mpsc::unbounded_channel::<Job>();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let worker = thread::Builder::new()
            .name("arkui-preview".into())
            .spawn(move || runtime.block_on(work(rx)))?;
        Ok(Self {
            tx: Some(tx),
            worker: Some(worker),
            active: None,
            refresh: None,
        })
    }
    pub fn update(&self, request: &PreviewRequest, build: &Arc<Build>) -> bool {
        let Some(tx) = &self.refresh else {
            return false;
        };
        if self.state() != Some(PreviewState::Running) {
            return false;
        }
        let old = tx.borrow();
        if &old.request == request && Arc::ptr_eq(&old.build, build) {
            return true;
        }
        let before = &old.request.target.profile;
        let after = &request.target.profile;
        let same_size = if before.landscape == after.landscape {
            (before.width, before.height) == (after.width, after.height)
        } else {
            (before.width, before.height) == (after.height, after.width)
        };
        if before.dpi != after.dpi
            || ((!same_size || before.device != after.device)
                && !quick::switches_fold(before, after))
        {
            return false;
        }
        drop(old);
        tx.send(Change {
            request: request.clone(),
            build: build.clone(),
        })
        .is_ok()
    }
    pub fn target(&self) -> Option<PreviewDebugTarget> {
        self.active
            .as_ref()
            .and_then(|(o, _)| o.edit(|s| s.target.clone()))
    }
    pub fn start(
        &mut self,
        request: PreviewRequest,
        build: Arc<Build>,
        debug: Option<DebugRequest>,
    ) -> io::Result<()> {
        let (sender, refresh) = tokio::sync::watch::channel(Change {
            request: request.clone(),
            build: build.clone(),
        });
        self.refresh = Some(sender);
        let output = Shared(Arc::new(Mutex::new(Output {
            target: None,
            state: PreviewState::Starting,
            changes: Default::default(),
            recent_errors: vec![],
        })));
        let (tx, input) = mpsc::channel(128);
        self.tx
            .as_ref()
            .unwrap()
            .send(Job {
                debug,
                source_map: None,
                request,
                output: output.clone(),
                input,
                build,
                refresh,
            })
            .map_err(|_| invalid("preview worker stopped"))?;
        self.active = Some((output, tx));
        Ok(())
    }
    pub fn input(&self, event: PreviewInputEvent) -> io::Result<()> {
        let (_, tx) = self
            .active
            .as_ref()
            .ok_or_else(|| invalid("no active SDK preview"))?;
        if matches!(event, PreviewInputEvent::Move(..)) && tx.capacity() < 8 {
            return Ok(());
        }
        tx.try_send(event).map_err(invalid)
    }
    pub fn state(&self) -> Option<PreviewState> {
        self.active.as_ref().map(|(o, _)| o.edit(|s| s.state))
    }
    pub fn poll(&self) -> PreviewUpdate {
        self.active
            .as_ref()
            .map(|(o, _)| o.edit(|s| std::mem::take(&mut s.changes)))
            .unwrap_or_default()
    }
}

// A newer request cancels both the build and the frame stream. Each job
// owns its output mailbox so late log lines can never reach another page.
async fn work(mut rx: mpsc::UnboundedReceiver<Job>) {
    let mut next = rx.recv().await;
    let mut version = 0;
    while let Some(mut job) = next {
        while let Ok(newest) = rx.try_recv() {
            job = newest;
        }
        let output = job.output.clone();
        tokio::select! {
            biased;
            event = rx.recv() => {
                next = event;
                continue;
            }
            result = run(&mut job, &mut version) => {
                if let Err(err) = result {
                    let message = err.to_string();
                    output.log(message.clone());
                    output.set_error(message, &job.request.entry_file);
                    output.edit(|s| {
                        s.state = PreviewState::Stopped;
                        s.target=None;
                    });
                }
            }
        }
        next = rx.recv().await;
    }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(id) = self.0.id() {
            #[cfg(unix)]
            // SAFETY: every child is its own process group leader. Its PID
            // cannot be reused before this owned child has been reaped.
            unsafe {
                libc::kill(-(id as i32), libc::SIGKILL);
            }
            #[cfg(windows)]
            if let Some(root) = std::env::var_os("SystemRoot") {
                let _ = std::process::Command::new(
                    std::path::PathBuf::from(root).join("System32/taskkill.exe"),
                )
                .args(["/T", "/F", "/PID", &id.to_string()])
                .output();
            }
            let _ = self.0.start_kill();
        }
    }
}

fn plain_log(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.next_if_eq(&'[').is_some() {
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

async fn log_pipe(pipe: impl AsyncRead + Unpin, output: Shared, build: bool) {
    let mut reader = BufReader::new(pipe);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        use tokio::io::AsyncReadExt;
        match (&mut reader)
            .take(16384)
            .read_until(b'\n', &mut bytes)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes);
                let line = plain_log(text.trim());
                if !line.is_empty()
                    && (build
                        || line.contains("Console")
                        || line.contains("JsApp")
                        || line.contains("JSApp")
                        || line.contains("JSAPP")
                        || line.contains("[ERROR]")
                            && ![
                                "SendResult",
                                "[LocalSocket.cpp]",
                                "[TraceTool.cpp]",
                                "No persistent properties",
                                "[JsonReader.cpp]",
                                "[StageContext.cpp]",
                            ]
                            .iter()
                            .any(|part| line.contains(part))
                        || line.starts_with("at ")
                        || line.contains("Stacktrace:")
                        || line.contains("Stacktrace :")
                        || line.contains("Error name:")
                        || line.contains("Error message:")
                        || line.contains("FATAL")
                        || line.contains("Uncaught")
                        || line.contains("ArkCompiler: [ecmascript] Error"))
                {
                    output.log(line);
                }
            }
        }
    }
}

fn spawn(mut cmd: Command, output: &Shared, build: bool) -> io::Result<Process> {
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            invalid(format!(
                "{}: {e}",
                cmd.as_std().get_program().to_string_lossy()
            ))
        })?;
    tokio::spawn(log_pipe(
        child.stdout.take().unwrap(),
        output.clone(),
        build,
    ));
    tokio::spawn(log_pipe(
        child.stderr.take().unwrap(),
        output.clone(),
        build,
    ));
    Ok(Process(child))
}

async fn compile(request: &PreviewRequest, output: &Shared) -> io::Result<Artifact> {
    let engine = ArkPreviewService::engine(&request.toolchain, &request.entry_file)
        .ok_or_else(|| invalid("SDK Previewer unavailable"))?;
    let mut project = Project::resolve(request, engine)?;
    let mocks = crate::mock::check(&project)?;
    {
        let _watch_config = project.isolate_watch_config()?;
        let mut compiler = spawn(project.build(request)?, output, true)?;
        let status = timeout(Duration::from_secs(180), compiler.0.wait()).await??;
        if !status.success() {
            let tool = if project.lite() {
                "ace-loader"
            } else {
                "Hvigor PreviewBuild"
            };
            let recent = output.recent_errors();
            let reason = recent
                .iter()
                .rev()
                .find(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.contains("error:") || lower.contains("error ") || lower.contains("failed")
                })
                .or_else(|| recent.last());
            return Err(invalid(match reason {
                Some(reason) => format!("{tool}: {reason}"),
                None => format!("{tool}: {status}"),
            }));
        }
    }
    if !mocks.is_empty() {
        crate::mock::verify(&project, &mocks)?;
    }
    project.select_output()?;
    Ok(Artifact::capture(project, request))
}

async fn run(job: &mut Job, version: &mut u64) -> io::Result<()> {
    let mut artifact = job.build.prepare(&job.request, &job.output).await?;
    let mut restarted = false;
    loop {
        let before = *version;
        match render(job, &mut artifact, version).await {
            Ok(()) => {
                job.output
                    .log("Reloading Previewer with the updated bundle".into());
            }
            Err(e)
                if job.source_map.is_none()
                    && !restarted
                    && before != *version
                    && matches!(
                        e.kind(),
                        io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::UnexpectedEof
                    ) =>
            {
                restarted = true;
                job.output.log(format!("{e}. Restarting Previewer"));
            }
            Err(e) => return Err(e),
        }
        job.output.edit(|s| {
            s.target = None;
            s.state = PreviewState::Starting;
        });
        while job.input.try_recv().is_ok() {}
    }
}

#[cfg(unix)]
struct Listener(tokio::net::UnixListener, std::path::PathBuf);
#[cfg(unix)]
impl Listener {
    fn bind(base: &str) -> io::Result<Self> {
        let path = std::path::PathBuf::from(format!("/tmp/{base}_commandPipe"));
        let socket = tokio::net::UnixListener::bind(&path)?;
        let listener = Self(socket, path);
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&listener.1, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }
    async fn accept(self) -> io::Result<tokio::net::UnixStream> {
        Ok(self.0.accept().await?.0)
    }
}
#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.1);
    }
}

#[cfg(windows)]
struct Listener(tokio::net::windows::named_pipe::NamedPipeServer);
#[cfg(windows)]
impl Listener {
    fn bind(base: &str) -> io::Result<Self> {
        use tokio::net::windows::named_pipe::ServerOptions;
        Ok(Self(
            ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(format!(r"\\.\pipe\{base}_commandPipe"))?,
        ))
    }
    async fn accept(self) -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
        self.0.connect().await?;
        Ok(self.0)
    }
}

fn disconnected(text: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, text.to_string())
}
fn nonce() -> io::Result<String> {
    let mut data = [0; 16];
    getrandom::fill(&mut data).map_err(invalid)?;
    Ok(format!("{:032x}", u128::from_ne_bytes(data)))
}

async fn render(job: &mut Job, artifact: &mut Arc<Artifact>, version: &mut u64) -> io::Result<()> {
    let base = format!("ode{}", nonce()?);
    let sid = nonce()?;
    let listener = Listener::bind(&base)?;
    let image = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = image.local_addr()?.port();
    let mut cmd = artifact.project.launch(&job.request, &base, port, &sid);
    if let Some(debug) = &mut job.debug {
        let debug_port = std::net::TcpListener::bind(("127.0.0.1", 0))?
            .local_addr()?
            .port();
        job.source_map = Some(artifact.project.prepare_debug(
            &mut cmd,
            &mut debug.config,
            debug_port,
        )?);
    }
    drop(image);
    let mut child = spawn(cmd, &job.output, false)?;
    tokio::select! {
        status = child.0.wait() => Err(disconnected(format!("Previewer exited: {}", status?))),
        result = async {
            let socket = timeout(START, listener.accept()).await??;
            communicate(socket, job, artifact, port, &sid, version).await
        } => result,
    }
}

const MAX_COMMAND: u64 = 8 * 1024 * 1024;

async fn read_command<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    pending: &mut Vec<u8>,
) -> io::Result<serde_json::Value> {
    use tokio::io::AsyncReadExt;
    if reader
        .take(MAX_COMMAND - pending.len() as u64)
        .read_until(0, pending)
        .await?
        == 0
    {
        return Err(disconnected("preview command socket closed"));
    }
    if pending.last() != Some(&0) {
        return Err(invalid("oversized preview message"));
    }
    pending.pop();
    let data = serde_json::from_slice(pending).map_err(invalid)?;
    pending.clear();
    Ok(data)
}

// Avoid asking the UI to build a new mipmap for every frame. Keep the SDK
// pixels for 1:1 zoom and regenerate a display copy only when the level changes.
async fn display(frame: &PreviewFrame, viewport: u32, output: &Shared) -> io::Result<()> {
    let mut copy = frame.clone();
    if viewport > 0 && copy.width >= 2 * viewport {
        let mut width = copy.width;
        while width >= 2 * viewport {
            width /= 2;
        }
        let height =
            ((u64::from(copy.height) * u64::from(width)) / u64::from(copy.width)).max(1) as u32;
        copy = tokio::task::spawn_blocking(move || {
            let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                copy.width,
                copy.height,
                &*copy.rgba,
            )
            .expect("validated frame");
            let pixels = image::imageops::thumbnail(&src, width, height);
            PreviewFrame {
                width,
                height,
                rgba: pixels.into_raw().into(),
                ..copy
            }
        })
        .await?;
    }
    output.edit(|s| {
        s.state = PreviewState::Running;
        s.changes.original_frame = (copy.width != frame.width).then(|| frame.clone());
        s.changes.frame = Some(copy);
    });
    Ok(())
}

async fn communicate(
    socket: impl AsyncRead + AsyncWrite + Unpin,
    job: &mut Job,
    artifact: &mut Arc<Artifact>,
    port: u16,
    sid: &str,
    version: &mut u64,
) -> io::Result<()> {
    let (read, mut write) = tokio::io::split(socket);
    let mut reader = BufReader::new(read);
    let mut pending = Vec::new();
    let mut ws = timeout(START, async {
        loop {
            let reply = read_command(&mut reader, &mut pending).await?;
            if reply["MessageType"] == "imageWebsocket" {
                let announced = &reply["args"]["port"];
                if announced != port
                    && announced.as_str().and_then(|s| s.parse::<u16>().ok()) != Some(port)
                {
                    return Err(invalid("unexpected preview port"));
                }
                break;
            }
        }
        // The SDK sends imageWebsocket from the command thread before
        // the image thread finishes bind/listen. Only this startup race
        // is transient. The handshake shares the outer startup deadline.
        let stream = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(stream) => break stream,
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(e) => return Err(e),
            }
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(protocol::MAX_PACKET))
            .max_frame_size(Some(protocol::MAX_PACKET));
        let (ws, _) = tokio_tungstenite::client_async_with_config(
            format!("ws://127.0.0.1:{port}/{sid}"),
            stream,
            Some(config),
        )
        .await
        .map_err(invalid)?;
        Ok::<_, io::Error>(ws)
    })
    .await??;
    let attachment = if let Some(DebugRequest { dap, config }) = job.debug.clone() {
        let map = job
            .source_map
            .clone()
            .ok_or_else(|| invalid("Missing preview source map"))?;
        let port = config
            .local_debug_port
            .ok_or_else(|| invalid("Missing debug port"))?;
        let link = tokio::task::spawn_blocking(move || {
            let handle = dap.attach_previewer(config, &map).map_err(invalid)?;
            Ok::<_, io::Error>(Attachment {
                dap,
                target: PreviewDebugTarget { port, handle },
            })
        })
        .await??;
        job.output.edit(|s| s.target = Some(link.target.clone()));
        Some(link)
    } else {
        None
    };
    let mut load = artifact.project.load(&job.request);
    let lite = artifact.project.lite();
    let mut tree = serde_json::Value::Null;
    let mut pending_refresh = tokio::task::JoinSet::<io::Result<Prepared>>::new();
    let mut settings = job.request.target.profile.clone();
    let mut initial_scale = settings.font_scale != 100;
    let mut awaiting = 0usize;
    let mut deadline = None;
    let mut font_command: Option<Change> = None;
    let mut emulate_font_scale = false;
    let mut change: Option<Change> = None;
    let mut paused = false;

    let mut heartbeat = tokio::time::interval(Duration::from_secs(5));
    heartbeat.tick().await;
    let mut last_seen = Instant::now();
    let started = last_seen;
    let mut first = true;
    let mut inspect_at = None;
    let mut viewport = 0;
    let mut last_frame = None;
    let mut screen = (
        job.request.target.profile.width,
        job.request.target.profile.height,
    );
    loop {
        let mut send = None;
        tokio::select! {
            Some(event) = job.input.recv() => {
                if let PreviewInputEvent::Viewport(w) = event {
                    let w = w.min(3000);
                    if viewport != w && let Some(frame) = &last_frame {
                        display(frame, w, &job.output).await?;
                    }
                    viewport = w;
                } else {
                    send = Some(protocol::input(event, lite, screen.0, screen.1));
                }
            }
            Ok(()) = job.refresh.changed(), if !paused && deadline.is_none() && pending_refresh.is_empty() => {
                if let Some(link) = &attachment
                    && matches!(link.dap.snapshot(&link.target.handle.session_id).map(|s|s.status),
                        Some(DebugSessionStatus::Paused{..})) {
                    // Defer the latest saved version until the debuggee resumes.
                    paused = true;
                    continue;
                }
                initial_scale = false;
                change = Some(job.refresh.borrow_and_update().clone());
            }
            Some(result) = pending_refresh.join_next() => {
                let prepared = match result? {
                    Ok(next) => next,
                    Err(err) => {
                        let message = err.to_string();
                        job.output.log(message.clone());
                        job.output.set_error(message, &job.request.entry_file);
                        continue;
                    }
                };
                let live = !Arc::ptr_eq(artifact, &prepared.artifact);
                *artifact = prepared.artifact;
                job.request = prepared.change.request;
                job.build = prepared.change.build;
                let profile = &job.request.target.profile;
                let mut data = quick::settings(&settings, profile);
                let previous_scale = settings.font_scale;
                settings = profile.clone();
                match prepared.patch {
                    Ok(messages) => {
                        awaiting = messages.len();
                        if awaiting > 0 {
                            deadline = Some(Instant::now() + START);
                        }
                        for message in messages {
                            data.extend(message);
                        }
                    }
                    Err(err) => {
                        job.output.log(format!("Fast Preview: {err}"));
                        if live {
                            return Ok(());
                        }
                        settings.font_scale = previous_scale;
                        job.output.set_error(err.to_string(), &job.request.entry_file);
                    }
                }
                if !data.is_empty() {
                    send = Some(data);
                }
            }
            _ = async {
                if let Some(at) = deadline {
                    tokio::time::sleep_until(at).await;
                }
            }, if deadline.is_some() => {
                if let Some(request) = font_command.take() {
                    emulate_font_scale = true;
                    change = Some(request);
                    deadline = None;
                } else {
                    job.output.log("Previewer did not confirm a component refresh".into());
                    job.request.target.profile.font_scale = 100;
                    return Ok(());
                }
            }
            reply = read_command(&mut reader, &mut pending) => {
                let reply = reply?;
                if reply["command"] == "inspector" {
                    tree = match reply["result"].as_str() {
                        Some(data) => serde_json::from_str(data).unwrap_or_default(),
                        None => reply["result"].clone(),
                    };
                    let (components, regions) = protocol::inspect(&tree, &job.request.root);
                    job.output.edit(|s| {
                        s.changes.components = Some(components);
                        s.changes.regions = Some(regions);
                    });
                    if awaiting == 0 && font_command.is_none() {
                        deadline = None;
                    }
                    if initial_scale && !tree["$children"].is_null() {
                        initial_scale = false;
                        settings.font_scale = 100;
                        change = Some(Change {
                            request: job.request.clone(),
                            build: job.build.clone(),
                        });
                    }
                } else if reply["command"] == "FontScale" {
                    if let Some(update) = font_command.take() {
                        deadline = None;
                        if reply["result"] == true {
                            settings.font_scale = update.request.target.profile.font_scale;
                        } else {
                            emulate_font_scale = true;
                        }
                        change = Some(update);
                    }
                } else if reply["MessageType"] == "MemoryRefresh"
                    || (reply["command"] == "MemoryRefresh" && reply["result"] != true)
                {
                    // Some engines acknowledge receipt, then send a separate failure.
                    // Do not retry a failed font patch on every fresh startup.
                    job.output.log("Previewer rejected MemoryRefresh".into());
                    job.request.target.profile.font_scale = 100;
                    return Ok(());
                } else if reply["command"] == "MemoryRefresh" {
                    awaiting = awaiting.saturating_sub(1);
                    if awaiting == 0 {
                        // Wait for new element IDs before accepting the next patch.
                        inspect_at = Some(Instant::now() + Duration::from_millis(100));
                    }
                } else if reply["result"] == false || reply["result"] == "Unsupported command" {
                    let desc = format!("Previewer rejected {}", reply["command"]);
                    if matches!(reply["command"].as_str(), Some("ColorMode" | "Orientation" | "Language" | "FoldStatus")) && !lite {
                        job.output.log(desc);
                        return Ok(());
                    }
                    if reply["command"] == "LoadDocument" {
                        return Err(invalid(desc));
                    }
                    job.output.log(desc);
                }
            }
            msg = ws.next() => {
                last_seen = Instant::now();
                match msg.ok_or_else(|| disconnected("preview stream ended"))?.map_err(disconnected)? {
                    Message::Binary(data) => {
                        let n = version.wrapping_add(1);
                        let frame = tokio::task::spawn_blocking(move || protocol::frame(&data, n)).await??;
                        *version = n;
                        first = false;
                        screen = (frame.screen_width, frame.screen_height);
                        display(&frame, viewport, &job.output).await?;
                        last_frame = Some(frame);
                        if !lite && inspect_at.is_none() {
                            inspect_at = Some(Instant::now() + Duration::from_millis(110));
                        }
                        send = load.take();
                    }
                    Message::Close(_) => return Err(disconnected("preview WebSocket closed")),
                    Message::Ping(_) => { ws.flush().await.map_err(disconnected)?; }
                    _ => {}
                }
            }
            _ = heartbeat.tick() => {
                if let Some(link)=&attachment{
                    match link.dap.snapshot(&link.target.handle.session_id).map(|s|s.status){
                        Some(DebugSessionStatus::Paused{..})=>{last_seen=Instant::now();continue;}
                        Some(DebugSessionStatus::Running|DebugSessionStatus::Starting)=>{
                            if paused {
                                paused = false;
                                initial_scale = false;
                                change = Some(job.refresh.borrow_and_update().clone());
                            }
                        }
                        _=>return Err(disconnected("Previewer debugger stopped")),
                    }
                }
                if first && started.elapsed() >= START {
                    return Err(disconnected("preview frame timed out"));
                }
                if last_seen.elapsed() >= START {
                    return Err(disconnected("preview heartbeat expired"));
                }
                ws.send(Message::Ping(Default::default())).await.map_err(disconnected)?;
            }
            _ = async {
                if let Some(at) = inspect_at {
                    tokio::time::sleep_until(at).await;
                }
            }, if inspect_at.is_some() => {
                inspect_at = None;
                send = Some(command("inspector", "action", serde_json::json!({})));
            }
        }
        if let Some(update) = change.take() {
            let percent = update.request.target.profile.font_scale;
            if percent != settings.font_scale && !emulate_font_scale {
                send = Some(command(
                    "FontScale",
                    "set",
                    serde_json::json!({
                        "FontScale": f64::from(percent) / 100.
                    }),
                ));
                font_command = Some(update);
                deadline = Some(Instant::now() + START);
            } else {
                pending_refresh.spawn(update.prepare(
                    artifact.clone(),
                    tree.clone(),
                    job.output.clone(),
                    settings.font_scale,
                    emulate_font_scale,
                ));
            }
        }
        if let Some(data) = send {
            timeout(Duration::from_secs(2), write.write_all(&data)).await??;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn command_stream_preserves_message_boundaries_and_reports_eof() {
        let mut reader = BufReader::with_capacity(2, &b"{\"n\":1}\0{\"n\":2}\0"[..]);
        let mut pending = Vec::new();
        for n in [1, 2] {
            assert_eq!(
                read_command(&mut reader, &mut pending).await.unwrap()["n"],
                n
            );
        }
        assert_eq!(
            read_command(&mut reader, &mut pending)
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        let mut reader = BufReader::new(&b"{}"[..]);
        assert!(read_command(&mut reader, &mut pending).await.is_err());
        assert_eq!(plain_log("\x1b[33mWARN\x1b[0m\r"), "WARN");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn display_coalesces_frames_without_rescaling_input_coordinates() {
        let output = Shared(Arc::new(Mutex::new(Output {
            target: None,
            state: PreviewState::Starting,
            changes: Default::default(),
            recent_errors: vec![],
        })));
        let mut frame = PreviewFrame {
            version: 1,
            width: 12,
            height: 8,
            screen_width: 24,
            screen_height: 16,
            rgba: vec![123; 12 * 8 * 4].into(),
        };
        display(&frame, 0, &output).await.unwrap();
        frame.version = 2;
        display(&frame, 3, &output).await.unwrap();
        output.edit(|o| {
            assert_eq!(o.state, PreviewState::Running);
            let f = o.changes.frame.take().unwrap();
            assert_eq!((f.version, f.width, f.height), (2, 3, 2));
            assert_eq!((f.screen_width, f.screen_height), (24, 16));
        });
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runtime_log_preserves_exception_and_stack_frames() {
        let output = Shared(Arc::new(Mutex::new(Output {
            target: None,
            state: PreviewState::Running,
            changes: Default::default(),
            recent_errors: vec![],
        })));
        let input =
            b"keepalive\nUncaught TypeError: missing\nStacktrace:\n  at render (Index.ets:8:2)\n";
        log_pipe(&input[..], output.clone(), false).await;
        output.edit(|state| {
            assert_eq!(
                state.changes.logs,
                [
                    "Uncaught TypeError: missing",
                    "Stacktrace:",
                    "at render (Index.ets:8:2)"
                ]
            );
        });
    }

    #[test]
    fn latest_session_reports_failure_once_and_shuts_down() {
        let mut session = Session::new().unwrap();
        assert!(session.input(PreviewInputEvent::Press(0, 0)).is_err());
        for n in 0..5 {
            session
                .start(
                    PreviewRequest {
                        variant: Default::default(),
                        root: ".".into(),
                        entry_file: format!("missing{n}.ets").into(),
                        toolchain: Default::default(),
                        target: Default::default(),
                    },
                    Arc::new(Build::default()),
                    None,
                )
                .unwrap();
        }
        let start = Instant::now();
        while session.state() == Some(PreviewState::Starting) {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(session.state(), Some(PreviewState::Stopped));
        let update = session.poll();
        assert_eq!(update.error.as_deref(), Some("SDK Previewer unavailable"));
        assert_eq!(
            update.failure.as_ref().map(|failure| failure.kind),
            Some(open_deveco_core::PreviewFailureKind::SdkUnavailable)
        );
        assert_eq!(update.logs.len(), 1);
        assert!(session.poll().error.is_none());
    }

    #[test]
    fn build_failure_prefers_the_real_compiler_reason() {
        let failure = PreviewFailure::from_output(
            "Hvigor PreviewBuild: exit status: 1",
            Some("entry/src/main/ets/pages/Index.ets".into()),
            &[
                "ERROR: ArkTS:ERROR File: entry/src/main/ets/pages/Index.ets:12:3".into(),
                "Type 'string' is not assignable to type 'number'.".into(),
            ],
        );
        assert_eq!(failure.kind, open_deveco_core::PreviewFailureKind::Compile);
        assert!(failure.message.contains("not assignable"));
        assert!(
            failure
                .details
                .iter()
                .any(|line| line.contains("Index.ets:12:3"))
        );
        assert_eq!(failure.details.len(), 2);
    }
}
