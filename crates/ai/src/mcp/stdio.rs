//! A private newline-delimited JSON-RPC connection per configured server.
//! Only the configured executable and its explicit argument vector are used.
use super::*;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Instant,
};

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        // Drop also runs on malformed output, interruption and handshake failure.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) fn validate_env_key(name: &str) -> CoreResult<()> {
    let upper = name.to_ascii_uppercase();
    if name.is_empty()
        || name.len() > 128
        || !name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
        || matches!(
            upper.as_str(),
            "PATH" | "HOME" | "SHELL" | "BASH_ENV" | "ENV" | "IFS"
        )
        || ["LD_", "DYLD_", "NODE_", "PYTHON", "RUBY", "PERL"]
            .iter()
            .any(|prefix| upper.starts_with(prefix))
    {
        return Err(invalid("Invalid MCP environment variable name"));
    }
    Ok(())
}

pub(super) struct Pipe {
    _child: Process,
    request: mpsc::SyncSender<(String, Option<u32>)>,
    reply: mpsc::Receiver<CoreResult<Value>>,
}

impl Pipe {
    pub(super) fn open(settings: &AiSettings) -> CoreResult<Self> {
        let empty = BTreeMap::new();
        Self::open_exec(
            &settings.mcp_command,
            &settings.mcp_args,
            &settings.mcp_env,
            &empty,
        )
    }

    pub(super) fn open_exec(
        exec_path: &str,
        args: &[String],
        env_names: &[String],
        explicit_env: &BTreeMap<String, String>,
    ) -> CoreResult<Self> {
        let path = std::path::Path::new(exec_path);
        if !path.is_absolute()
            || !path.is_file()
            || path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("cmd") || v.eq_ignore_ascii_case("bat"))
        {
            return Err(invalid("Use an absolute path to an MCP executable"));
        }
        if args.len() > 128 || args.iter().any(|arg| arg.contains('\0')) {
            return Err(invalid("Invalid MCP argument vector"));
        }
        let mut command = Command::new(path);
        command
            .args(args)
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_clear();
        for name in [
            "PATH",
            "HOME",
            "TMPDIR",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "SystemRoot",
            "LANG",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        for name in env_names {
            validate_env_key(name)?;
            let value = std::env::var_os(name)
                .ok_or_else(|| invalid("Missing MCP environment variable"))?;
            command.env(name, value);
        }
        for (key, value) in explicit_env {
            validate_env_key(key)?;
            if value.contains('\0') {
                return Err(invalid("Invalid MCP environment variable value"));
            }
            command.env(key, value);
        }
        let mut child = Process(command.spawn().map_err(failed)?);
        let mut input = child
            .0
            .stdin
            .take()
            .ok_or_else(|| failed("Missing MCP stdin"))?;
        let output = child
            .0
            .stdout
            .take()
            .ok_or_else(|| failed("Missing MCP stdout"))?;
        let (request, requests) = mpsc::sync_channel::<(String, Option<u32>)>(1);
        let (replies, reply) = mpsc::sync_channel(1);
        // Keep both reads and writes off the waiting thread. A stalled peer
        // can stop draining stdin just as easily as it can stop replying.
        thread::Builder::new()
            .name("mcp-stdio".into())
            .spawn(move || {
                let mut reader = BufReader::new(output);
                for (data, id) in requests {
                    let result = (|| {
                        writeln!(input, "{data}").map_err(failed)?;
                        input.flush().map_err(failed)?;
                        let Some(id) = id else { return Ok(Value::Null) };
                        let mut packet = (&mut reader).take(MAX_REPLY + 1);
                        let mut line = String::new();
                        loop {
                            line.clear();
                            if packet.read_line(&mut line).map_err(failed)? == 0 {
                                return Err(failed("MCP server closed its output"));
                            }
                            if packet.limit() == 0 {
                                return Err(failed("MCP response exceeds 4 MiB"));
                            }
                            let item: Value = serde_json::from_str(&line).map_err(|e| {
                                invalid(format!(
                                    "Invalid MCP protocol response: malformed JSON line ({e})"
                                ))
                            })?;
                            if item["id"] == id {
                                return Ok(item);
                            }
                            if !item["method"].is_string() || item.get("id").is_some() {
                                return Err(invalid(
                                    "Invalid MCP protocol response: unexpected response ID",
                                ));
                            }
                        }
                    })();
                    let failed = result.is_err();
                    if replies.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(failed)?;
        Ok(Self {
            _child: child,
            request,
            reply,
        })
    }

    pub(super) fn send(
        &self,
        data: String,
        id: Option<u32>,
        cancel: &AtomicBool,
    ) -> CoreResult<Value> {
        check(cancel)?;
        let started = Instant::now();
        self.request
            .send((data, id))
            .map_err(|_| failed("MCP server stopped"))?;
        loop {
            check(cancel)?;
            if started.elapsed() >= Duration::from_secs(120) {
                return Err(failed("MCP server timed out"));
            }
            match self.reply.recv_timeout(Duration::from_millis(35)) {
                Ok(value) => return value,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(failed("MCP server stopped"));
                }
            }
        }
    }
}
