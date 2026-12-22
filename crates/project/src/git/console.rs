//! Local, bounded transcript of actual Git invocations, including failed ones.
//! Keep stdin (patches, file contents) and transport credentials out of it.
use super::*;
use open_deveco_core::plugin::vcs::ConsoleEntry;
use std::{collections::VecDeque, sync::Mutex};

type Transcript = VecDeque<(PathBuf, ConsoleEntry)>;

static HISTORY: Mutex<Transcript> = Mutex::new(VecDeque::new());
const RETAIN: usize = 512;
const DISPLAY_BYTES: usize = 8192;

// The runner can receive a symlinked or relative working directory while
// workspace queries use its canonical path. Identify each worktree by the
// same directory in both cases, without holding HISTORY across filesystem IO.
pub(super) fn worktree(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_owned())
}

fn display(bytes: &[u8]) -> String {
    let end = bytes.len().min(DISPLAY_BYTES);
    let mut result = String::new();
    for word in String::from_utf8_lossy(&bytes[..end]).split_inclusive(char::is_whitespace) {
        if word.contains("://") || word.contains("oauth2:") {
            result.push_str("[…]");
            result.push_str(&word[word.trim_end().len()..]);
        } else {
            result.push_str(word);
        }
    }
    if end < bytes.len() {
        result.push_str(" […]");
    }
    result.replace('\0', "␀")
}

pub(super) fn record<S: AsRef<OsStr>>(
    root: PathBuf,
    args: &[S],
    result: &CoreResult<(Option<i32>, Vec<u8>, Vec<u8>)>,
) {
    let mut command = "git".to_owned();
    for arg in args {
        command.push(' ');
        let arg = arg.as_ref().to_string_lossy();
        if arg.contains(char::is_whitespace) {
            command.push_str(&format!("{:?}", display(arg.as_bytes())));
        } else {
            command.push_str(&display(arg.as_bytes()));
        }
        if command.len() > DISPLAY_BYTES {
            command.push_str(" […]");
            break;
        }
    }
    let (exit_code, stdout, stderr) = match result {
        Ok((code, out, err)) => (*code, display(out), display(err)),
        Err(error) => (None, String::new(), display(error.to_string().as_bytes())),
    };
    let mut history = HISTORY.lock().unwrap_or_else(|err| err.into_inner());
    if history.len() == RETAIN {
        history.pop_front();
    }
    history.push_back((
        root,
        ConsoleEntry {
            command,
            stdout,
            stderr,
            exit_code,
        },
    ));
}

pub(super) fn read(root: &Path) -> Vec<ConsoleEntry> {
    let root = worktree(root);
    HISTORY
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .iter()
        .filter(|(path, _)| path == &root)
        .map(|(_, item)| item.clone())
        .collect()
}
