//! The previewer connects back to a private command socket, then announces its
//! authenticated loopback WebSocket. Only the newest frame crosses the UI boundary.
use crate::{
    ArkPreviewService,
    project::Project,
    protocol::{self, command, invalid},
};
use futures_util::{SinkExt, StreamExt};
use open_deveco_core::{
    PreviewFrame, PreviewInputEvent, PreviewRequest, PreviewState, PreviewUpdate,
};
use std::{
    io,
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
}
#[derive(Clone, Debug)]
struct Shared(Arc<Mutex<Output>>);
impl Shared {
    fn edit<R>(&self, f: impl FnOnce(&mut Output) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
    fn log(&self, line: String) {
        self.edit(|s| {
            let logs = &mut s.changes.logs;
            if logs.len() >= 128 {
                logs.drain(..32);
            }
            logs.push(line.chars().take(2048).collect());
        });
    }
}

use open_deveco_core::{DapService, DebugSessionConfig, DebugSessionStatus, PreviewDebugTarget};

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
    build: bool,
}

#[derive(Debug)]
pub(super) struct Session {
    tx: Option<mpsc::UnboundedSender<Job>>,
    worker: Option<thread::JoinHandle<()>>,
    active: Option<(Shared, mpsc::Sender<PreviewInputEvent>)>,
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
        })
    }
    pub fn target(&self) -> Option<PreviewDebugTarget> {
        self.active
            .as_ref()
            .and_then(|(o, _)| o.edit(|s| s.target.clone()))
    }
    pub fn start(
        &mut self,
        request: PreviewRequest,
        build: bool,
        debug: Option<DebugRequest>,
    ) -> io::Result<()> {
        let output = Shared(Arc::new(Mutex::new(Output {
            target: None,
            state: PreviewState::Starting,
            changes: Default::default(),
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
                    output.log(err.to_string());
                    output.edit(|s| {
                        s.state = PreviewState::Stopped;
                        s.target=None;
                        s.changes.error = Some(err.to_string());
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

async fn run(job: &mut Job, version: &mut u64) -> io::Result<()> {
    let engine = ArkPreviewService::engine(&job.request.toolchain, &job.request.entry_file)
        .ok_or_else(|| invalid("SDK Previewer unavailable"))?;
    let mut project = Project::resolve(&job.request, engine)?;
    if job.build || project.select_output().is_err() {
        let _watch_config = project.isolate_watch_config()?;
        let mut compiler = spawn(project.build(&job.request)?, &job.output, true)?;
        let status = timeout(Duration::from_secs(180), compiler.0.wait()).await??;
        if !status.success() {
            return Err(invalid(format!(
                "{}: {status}",
                if project.lite() {
                    "ace-loader"
                } else {
                    "Hvigor PreviewBuild"
                }
            )));
        }
    }
    project.select_output()?;
    let before = *version;
    if let Err(e) = render(job, &project, version).await {
        if job.source_map.is_some()
            || before == *version
            || !matches!(
                e.kind(),
                io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::UnexpectedEof
            )
        {
            return Err(e);
        }
        // A running engine disappeared. Restart once with fresh sockets and
        // the already-built bundle. Never retry build/validation errors.
        job.output.log(format!("{e}. Restarting Previewer"));
        job.output.edit(|s| s.state = PreviewState::Starting);
        while job.input.try_recv().is_ok() {}
        render(job, &project, version).await?;
    }
    Ok(())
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

async fn render(job: &mut Job, project: &Project, version: &mut u64) -> io::Result<()> {
    let base = format!("ode{}", nonce()?);
    let sid = nonce()?;
    let listener = Listener::bind(&base)?;
    let image = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = image.local_addr()?.port();
    let mut cmd = project.launch(&job.request, &base, port, &sid);
    if let Some(debug) = &mut job.debug {
        let debug_port = std::net::TcpListener::bind(("127.0.0.1", 0))?
            .local_addr()?
            .port();
        job.source_map = Some(project.prepare_debug(&mut cmd, &mut debug.config, debug_port)?);
    }
    drop(image);
    let mut child = spawn(cmd, &job.output, false)?;
    tokio::select! {
        status = child.0.wait() => Err(disconnected(format!("Previewer exited: {}", status?))),
        result = async {
            let socket = timeout(START, listener.accept()).await??;
            communicate(socket, job, project, port, &sid, version).await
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
        s.changes.frame = Some(copy);
    });
    Ok(())
}

async fn communicate(
    socket: impl AsyncRead + AsyncWrite + Unpin,
    job: &mut Job,
    project: &Project,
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
    let attachment = if let Some(DebugRequest { dap, config }) = job.debug.take() {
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
    let mut load = project.load(&job.request);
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
                    send = Some(protocol::input(event, project.lite(), screen.0, screen.1));
                }
            }
            reply = read_command(&mut reader, &mut pending) => {
                let reply = reply?;
                if reply["command"] == "inspector" {
                    let nodes = protocol::inspect(&reply["result"], &job.request.root);
                    job.output.edit(|s| s.changes.regions = Some(nodes));
                } else if reply["result"] == false {
                    let desc = format!("Previewer rejected {}", reply["command"]);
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
                        if !project.lite() && inspect_at.is_none() {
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
                        Some(DebugSessionStatus::Running|DebugSessionStatus::Starting)=>{}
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

    #[test]
    fn latest_session_reports_failure_once_and_shuts_down() {
        let mut session = Session::new().unwrap();
        assert!(session.input(PreviewInputEvent::Press(0, 0)).is_err());
        for n in 0..5 {
            session
                .start(
                    PreviewRequest {
                        root: ".".into(),
                        entry_file: format!("missing{n}.ets").into(),
                        toolchain: Default::default(),
                        target: Default::default(),
                    },
                    true,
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
        assert_eq!(update.logs.len(), 1);
        assert!(session.poll().error.is_none());
    }
}
