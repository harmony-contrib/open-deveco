//! One isolated, reusable Wasm parser per process. Each message has a
//! little-endian u32 byte count. The initialization payload has a second
//! length for its JSON header, followed by the raw parser module. Subsequent
//! requests are UTF-8 source text or the reserved non-UTF-8 node query. All responses are JSON-encoded Results.
use crate::{Engine, Snapshot};
use open_deveco_core::plugin::{
    GrammarQueries,
    host::{
        PsiNodeInfo, PsiQueryResult, PsiSubtree, SyntaxNodeAtOptions, SyntaxQueryOptions,
        SyntaxSubtreeOptions,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

const TEXT_LIMIT: usize = 512 * 1024;
const MODULE_LIMIT: usize = 12 * 1024 * 1024;
// Eight queries can expand up to sixfold with JSON escaping.
const HEADER_LIMIT: usize = 25 * 1024 * 1024;
const INIT_LIMIT: usize = 4 + HEADER_LIMIT + MODULE_LIMIT;
const REPLY_LIMIT: usize = 16 * 1024 * 1024;
const START_TIMEOUT: Duration = Duration::from_secs(30);
const PARSE_TIMEOUT: Duration = Duration::from_secs(3);

struct Job {
    input: Vec<u8>,
    reply: Sender<Result<Vec<u8>, String>>,
}

#[derive(Serialize, Deserialize)]
enum WorkerOp {
    EnsureTree(String),
    Query(SyntaxQueryOptions),
    NodeAt(SyntaxNodeAtOptions),
    Subtree(SyntaxSubtreeOptions),
    LexicalRanges,
}

/// The caller serializes requests through &mut self. A separate thread handles
/// both sides of the pipe so even a child that never reads can be terminated.
pub struct Worker {
    child: Option<Child>,
    jobs: Option<Sender<Job>>,
    driver: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(
        program: &Path,
        grammar: &str,
        queries: &GrammarQueries,
        module: &[u8],
    ) -> Result<Self, String> {
        validate(grammar, queries, module)?;
        let header = serde_json::to_vec(&(grammar, queries)).map_err(|e| e.to_string())?;
        if header.len() > HEADER_LIMIT {
            return Err("Grammar configuration exceeds frame limit".into());
        }
        let mut init = Vec::with_capacity(4 + header.len() + module.len());
        init.extend_from_slice(&(header.len() as u32).to_le_bytes());
        init.extend_from_slice(&header);
        init.extend_from_slice(module);

        let mut command = Command::new(program);
        command.arg("--syntax-worker");
        let mut worker = Self::spawn(command)?;
        worker.request::<()>(init, START_TIMEOUT)?;
        Ok(worker)
    }

    fn spawn(mut command: Command) -> Result<Self, String> {
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start syntax worker: {e}"))?;
        let (jobs, incoming) = mpsc::channel::<Job>();
        // Establish the drop guard before any fallible setup.
        let mut worker = Self {
            child: Some(child),
            jobs: Some(jobs),
            driver: None,
        };
        let child = worker.child.as_mut().expect("just spawned");
        let mut writer = child.stdin.take().ok_or("Missing syntax worker stdin")?;
        let mut reader = child.stdout.take().ok_or("Missing syntax worker stdout")?;
        let driver = thread::Builder::new()
            .name("syntax-worker-io".into())
            .spawn(move || {
                for job in incoming {
                    let result = write_frame(&mut writer, &job.input)
                        .and_then(|()| read_frame(&mut reader, REPLY_LIMIT))
                        .and_then(|frame| {
                            frame.ok_or_else(|| "Syntax worker exited without replying".into())
                        });
                    let failed = result.is_err();
                    if job.reply.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Cannot start syntax worker transport: {e}"))?;
        worker.driver = Some(driver);
        Ok(worker)
    }

    pub fn parse(&mut self, text: &str) -> Result<Snapshot, String> {
        if text.len() > TEXT_LIMIT {
            return Err("Wasm syntax input exceeds 512 KiB".into());
        }
        self.request(text.as_bytes().to_vec(), PARSE_TIMEOUT)
    }

    pub fn ensure_tree(&mut self, text: &str) -> Result<(), String> {
        if text.len() > TEXT_LIMIT {
            return Err("Wasm syntax input exceeds 512 KiB".into());
        }
        self.control(WorkerOp::EnsureTree(text.to_owned()))?
    }

    pub fn syntax_query(&mut self, opts: &SyntaxQueryOptions) -> Result<PsiQueryResult, String> {
        self.control(WorkerOp::Query(opts.clone()))?
    }

    pub fn syntax_node_at(&mut self, opts: &SyntaxNodeAtOptions) -> Result<PsiNodeInfo, String> {
        self.control(WorkerOp::NodeAt(opts.clone()))?
    }

    pub fn syntax_subtree(&mut self, opts: &SyntaxSubtreeOptions) -> Result<PsiSubtree, String> {
        self.control(WorkerOp::Subtree(opts.clone()))?
    }

    pub fn lexical_ranges(&mut self) -> Result<open_deveco_core::LexicalRanges, String> {
        self.control(WorkerOp::LexicalRanges)
    }

    fn control<T: DeserializeOwned>(&mut self, op: WorkerOp) -> Result<T, String> {
        let mut frame = vec![0xfe];
        serde_json::to_writer(&mut frame, &op).map_err(|e| e.to_string())?;
        self.request(frame, PARSE_TIMEOUT)
    }

    pub fn nodes(&mut self) -> Result<Vec<open_deveco_core::plugin::host::SyntaxNode>, String> {
        // Application limits must not retire a healthy parser process.
        self.request::<Result<_, String>>(vec![0xff], PARSE_TIMEOUT)?
    }

    fn request<T: DeserializeOwned>(
        &mut self,
        input: Vec<u8>,
        timeout: Duration,
    ) -> Result<T, String> {
        let jobs = self
            .jobs
            .as_ref()
            .ok_or("Syntax worker is no longer active")?;
        let (reply, response) = mpsc::channel();
        let result = jobs
            .send(Job { input, reply })
            .map_err(|_| "Syntax worker transport stopped".to_owned())
            .and_then(|()| {
                response.recv_timeout(timeout).map_err(|e| match e {
                    mpsc::RecvTimeoutError::Timeout => {
                        format!("Syntax worker timed out after {timeout:?}")
                    }
                    mpsc::RecvTimeoutError::Disconnected => "Syntax worker disconnected".into(),
                })?
            })
            .and_then(|body| {
                serde_json::from_slice::<Result<T, String>>(&body)
                    .map_err(|e| format!("Malformed syntax worker response: {e}"))?
            });
        if result.is_err() {
            // Do not reuse a trapped parser, or consume a late reply on a subsequent request.
            self.stop();
        }
        result
    }

    fn stop(&mut self) {
        drop(self.jobs.take());
        if let Some(mut child) = self.child.take() {
            // The process may already have exited. Reap it in either case.
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn validate(name: &str, queries: &GrammarQueries, module: &[u8]) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("Invalid Wasm grammar name".into());
    }
    if module.len() > MODULE_LIMIT || !module.starts_with(b"\0asm\x01\0\0\0") {
        return Err("Invalid or oversized Wasm grammar module".into());
    }
    if [
        &queries.highlights,
        &queries.folds,
        &queries.outline,
        &queries.injections,
        &queries.brackets,
        &queries.indents,
        &queries.textobjects,
        &queries.runnables,
        &queries.tasks,
        &queries.overrides,
        &queries.redactions,
    ]
    .iter()
    .any(|q| q.len() > TEXT_LIMIT)
    {
        return Err("Wasm syntax query exceeds 512 KiB".into());
    }
    Ok(())
}

fn load(frame: &[u8]) -> Result<Engine, String> {
    let (prefix, data) = frame
        .split_first_chunk::<4>()
        .ok_or("Missing syntax worker header")?;
    let len = u32::from_le_bytes(*prefix) as usize;
    if len > HEADER_LIMIT || len > data.len() {
        return Err("Invalid syntax worker header length".into());
    }
    let (header, module) = data.split_at(len);
    let (name, queries): (String, GrammarQueries) = serde_json::from_slice(header)
        .map_err(|e| format!("Invalid grammar configuration: {e}"))?;
    validate(&name, &queries, module)?;
    Engine::wasm(&name, &queries, module)
}

fn read_frame(reader: &mut impl Read, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let mut size = [0; 4];
    loop {
        match reader.read(&mut size[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("Reading syntax frame: {e}")),
        }
    }
    reader
        .read_exact(&mut size[1..])
        .map_err(|e| format!("Truncated syntax frame length: {e}"))?;
    let size = u32::from_le_bytes(size) as usize;
    if size > limit {
        return Err(format!("Syntax frame exceeds {limit} bytes"));
    }
    let mut frame = vec![0; size];
    reader
        .read_exact(&mut frame)
        .map_err(|e| format!("Truncated syntax frame: {e}"))?;
    Ok(Some(frame))
}

fn write_frame(writer: &mut impl Write, frame: &[u8]) -> Result<(), String> {
    let size = u32::try_from(frame.len()).map_err(|_| "Syntax frame too large")?;
    writer
        .write_all(&size.to_le_bytes())
        .and_then(|()| writer.write_all(frame))
        .and_then(|()| writer.flush())
        .map_err(|e| format!("Writing syntax frame: {e}"))
}

// Stop serialization at the boundary, before allocating an unbounded reply.
#[derive(Default)]
struct Response(Vec<u8>);
impl Write for Response {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > REPLY_LIMIT - self.0.len() {
            return Err(io::Error::other("Syntax result exceeds 16 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn respond<T: Serialize>(
    writer: &mut impl Write,
    result: &Result<T, String>,
) -> Result<(), String> {
    let mut response = Response::default();
    if let Err(error) = serde_json::to_writer(&mut response, result) {
        let message =
            serde_json::to_vec(&Err::<(), _>(error.to_string())).map_err(|e| e.to_string())?;
        return write_frame(writer, &message);
    }
    write_frame(writer, &response.0)
}

/// Entry point for --syntax-worker. Call before initializing the UI, logging
/// or other stdout writers. A closed parent pipe ends the session.
pub fn serve() -> Result<(), String> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let init = read_frame(&mut input, INIT_LIMIT)?.ok_or("Missing worker initialization")?;
    let loaded = load(&init);
    drop(init);
    let mut engine = match loaded {
        Ok(engine) => engine,
        Err(error) => return respond(&mut output, &Err::<(), _>(error)),
    };
    respond(&mut output, &Ok(()))?;
    while let Some(frame) = read_frame(&mut input, TEXT_LIMIT)? {
        if frame == [0xff] {
            respond(&mut output, &Ok(engine.nodes()))?;
            continue;
        }
        if frame.first() == Some(&0xfe) {
            let reply = match serde_json::from_slice::<WorkerOp>(&frame[1..]) {
                Ok(WorkerOp::EnsureTree(text)) => {
                    respond(&mut output, &Ok(engine.ensure_tree(&text)))
                }
                Ok(WorkerOp::Query(opts)) => respond(&mut output, &Ok(engine.syntax_query(&opts))),
                Ok(WorkerOp::NodeAt(opts)) => {
                    respond(&mut output, &Ok(engine.syntax_node_at(&opts)))
                }
                Ok(WorkerOp::Subtree(opts)) => {
                    respond(&mut output, &Ok(engine.syntax_subtree(&opts)))
                }
                Ok(WorkerOp::LexicalRanges) => respond(&mut output, &Ok(engine.lexical_ranges())),
                Err(err) => respond(&mut output, &Err::<(), _>(err.to_string())),
            };
            reply?;
            continue;
        }
        let result = std::str::from_utf8(&frame)
            .map_err(|e| e.to_string())
            .and_then(|text| engine.parse(text));
        respond(&mut output, &result)?;
        if result.is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framed_input_distinguishes_empty_documents_from_eof_and_invalid_lengths() {
        fn assert_send<T: Send>() {}
        assert_send::<Worker>();
        let mut bytes = Vec::new();
        write_frame(&mut bytes, b"").unwrap();
        write_frame(&mut bytes, "应用".as_bytes()).unwrap();
        let mut input = bytes.as_slice();
        assert_eq!(read_frame(&mut input, 6).unwrap(), Some(vec![]));
        assert_eq!(
            read_frame(&mut input, 6).unwrap().unwrap(),
            "应用".as_bytes()
        );
        assert!(read_frame(&mut input, 6).unwrap().is_none());
        for mut invalid in [&[0, 1][..], &[5, 0, 0, 0, 1][..], &[255, 255, 255, 255][..]] {
            assert!(read_frame(&mut invalid, TEXT_LIMIT).is_err());
        }
    }

    #[test]
    fn initialization_rejects_malformed_frames_before_loading_the_parser() {
        assert!(load(&[]).is_err());
        assert!(load(&[255; 8]).is_err());
        assert!(load(&[2, 0, 0, 0, b'{', b'}']).is_err());
        let module = b"\0asm\x01\0\0\0";
        let mut queries = GrammarQueries::default();
        assert!(validate("tree_notes", &queries, module).is_ok());
        assert!(validate("../name", &queries, module).is_err());
        assert!(validate("tree_notes", &queries, &[0; 8]).is_err());
        queries.highlights = "x".repeat(TEXT_LIMIT + 1);
        assert!(validate("tree_notes", &queries, module).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn one_transport_handles_multiple_requests_and_retires_on_protocol_error() {
        // An echo process makes the request frame the complete response.
        let mut worker = Worker::spawn(Command::new("/bin/cat")).unwrap();
        for expected in [3, 7] {
            let body = serde_json::to_vec(&Ok::<i32, String>(expected)).unwrap();
            let n = worker.request::<i32>(body, PARSE_TIMEOUT).unwrap();
            assert_eq!(n, expected);
        }
        assert!(
            worker
                .request::<()>(b"invalid".to_vec(), PARSE_TIMEOUT)
                .is_err()
        );
        assert!(worker.child.is_none());
        assert!(worker.request::<()>(Vec::new(), PARSE_TIMEOUT).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn timeout_covers_a_blocked_write_and_reaps_the_child() {
        let mut command = Command::new("/bin/sleep");
        command.arg("30");
        let mut worker = Worker::spawn(command).unwrap();
        let error = worker
            .request::<()>(vec![0; 1024 * 1024], Duration::from_millis(100))
            .unwrap_err();
        assert!(error.contains("timed out"));
        assert!(worker.child.is_none());
        assert!(worker.driver.is_none());
    }
}
