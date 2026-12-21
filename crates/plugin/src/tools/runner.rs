//! Stdio is consumed off the supervisor thread so silent servers and full pipes
//! cannot prevent cancellation. Only the direct child is owned by this runner.
use super::{MCP, Profile, TaskOutput};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: u64 = 1 << 20;
const MCP_VERSION: &str = "2025-11-25";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn capture(stream: impl Read) -> Result<String, String> {
    let mut output = Vec::new();
    stream
        .take(LIMIT + 1)
        .read_to_end(&mut output)
        .map_err(|e| e.to_string())?;
    if output.len() as u64 > LIMIT {
        return Err("Output exceeds 1 MiB".into());
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

pub(super) enum Completion {
    Mcp(String),
    Process(TaskOutput),
}

pub(super) fn run(
    profile: &Profile,
    operation: &crate::api::TestRequest,
    limit: Duration,
    cancelled: impl Fn() -> bool,
) -> Result<Completion, String> {
    if cancelled() {
        return Err("Tool request expired".into());
    }
    let mcp = profile.point == MCP;
    let mut command = Command::new(&profile.executable);
    if profile.test_cases || profile.test_coverage {
        // Only a user-selected test runner sees this value. Never substitute
        // guest data in arguments, commands or debugger configurations.
        command.env(
            "OPEN_DEVECO_TEST_REQUEST",
            serde_json::to_string(operation).map_err(|e| e.to_string())?,
        );
    }
    let mut child = Process(
        command
            .args(&profile.args)
            .current_dir(&profile.workspace)
            .stdin(if mcp { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", profile.id))?,
    );
    let stdin = child.0.stdin.take();
    let stdout = child.0.stdout.take().ok_or("Missing tool stdout")?;
    let stderr = child.0.stderr.take().ok_or("Missing tool stderr")?;
    let request = json!({"jsonrpc":"2.0","id":2,"method":profile.method,"params":profile.params});
    let (tx, rx) = mpsc::channel();
    let errors = tx.clone();
    thread::spawn(move || {
        let _ = errors.send((true, capture(stderr)));
    });
    thread::spawn(move || {
        let result = match stdin {
            Some(stdin) => exchange(stdin, stdout, request),
            None => capture(stdout),
        };
        let _ = tx.send((false, result));
    });
    let deadline = Instant::now() + limit;
    let mut out = None;
    let mut err = None;
    loop {
        if cancelled() {
            return Err("Tool cancelled or plugin changed".into());
        }
        if Instant::now() >= deadline {
            return Err("Tool timed out".into());
        }
        if mcp && let Some(result) = out.take() {
            return Ok(Completion::Mcp(result));
        }
        if out.is_some()
            && err.is_some()
            && let Some(status) = child.0.try_wait().map_err(|e| e.to_string())?
        {
            return Ok(Completion::Process(TaskOutput {
                stdout: out.take().unwrap(),
                stderr: err.take().unwrap(),
                status,
            }));
        }
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok((true, result)) => err = Some(result?),
            Ok((false, result)) => out = Some(result?),
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) if out.is_some() && err.is_some() => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return Err("Tool output reader failed".into()),
        }
    }
}

fn send(writer: &mut impl Write, msg: &Value) -> Result<(), String> {
    writeln!(writer, "{msg}")
        .and_then(|_| writer.flush())
        .map_err(|e| e.to_string())
}

fn response(reader: &mut impl BufRead, writer: &mut impl Write, id: u64) -> Result<Value, String> {
    let mut budget = LIMIT;
    loop {
        let mut line = Vec::new();
        let n = reader
            .by_ref()
            .take(budget + 1)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())? as u64;
        if n == 0 {
            return Err("MCP server closed before reply".into());
        }
        budget = budget.checked_sub(n).ok_or("MCP reply exceeds 1 MiB")?;
        let msg: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
        if msg["jsonrpc"] != "2.0" {
            return Err("Invalid MCP envelope".into());
        }
        if let Some(method) = msg.get("method") {
            if let Some(request_id) = msg.get("id") {
                let reply = if method == "ping" {
                    json!({"jsonrpc":"2.0","id":request_id,"result":{}})
                } else {
                    json!({"jsonrpc":"2.0","id":request_id,"error":{"code":-32601,"message":"No such client method"}})
                };
                send(writer, &reply)?;
            }
            continue;
        }
        if msg["id"] != id {
            return Err("Unexpected MCP response ID".into());
        }
        if let Some(error) = msg.get("error") {
            return Err(format!("MCP error: {error}"));
        }
        return msg
            .get("result")
            .cloned()
            .ok_or_else(|| "Missing MCP result".into());
    }
}

fn exchange(mut input: ChildStdin, output: ChildStdout, request: Value) -> Result<String, String> {
    let mut reader = BufReader::new(output);
    send(
        &mut input,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":MCP_VERSION,"capabilities":{},
            "clientInfo":{"name":"Open-DevEco","version":env!("CARGO_PKG_VERSION")}
        }}),
    )?;
    let hello = response(&mut reader, &mut input, 1)?;
    if !matches!(
        hello["protocolVersion"].as_str(),
        Some(MCP_VERSION | "2025-06-18" | "2025-03-26" | "2024-11-05")
    ) {
        return Err("Unsupported MCP protocol version".into());
    }
    let feature = request["method"]
        .as_str()
        .and_then(|m| m.split('/').next())
        .ok_or("Invalid MCP method")?;
    if !hello["capabilities"][feature].is_object() {
        return Err(format!("MCP server lacks {feature}"));
    }
    send(
        &mut input,
        &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )?;
    send(&mut input, &request)?;
    let result = response(&mut reader, &mut input, 2)?;
    if result["isError"] == true {
        return Err(format!("MCP tool failed: {result}"));
    }
    serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
}
