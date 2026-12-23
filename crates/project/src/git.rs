//! 系统 `git` CLI 封装（带超时控制、防参数注入与工作区路径边界校验）。

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use open_deveco_core::{CoreError, CoreResult, GitCommitEntry};

mod console;
pub(crate) mod roots;
pub(crate) mod vcs;

const GIT_CMD_TIMEOUT: Duration = Duration::from_secs(15);
const GIT_CLONE_TIMEOUT: Duration = Duration::from_secs(120);

// Git requests run synchronously within the project service. Scope the
// executable and strategy to this call, including nested review commands.
#[derive(Clone, Default)]
pub(super) struct Options {
    binary: String,
    proxy: String,
    pull: open_deveco_core::PullStrategy,
    pub(super) task: Option<open_deveco_core::TaskContext>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitOptions")
            .field("pull", &self.pull)
            .finish_non_exhaustive()
    }
}
impl From<&open_deveco_core::IdePreferences> for Options {
    fn from(p: &open_deveco_core::IdePreferences) -> Self {
        Self {
            binary: p.git.clone(),
            proxy: p.http_proxy.clone(),
            pull: p.pull,
            task: None,
        }
    }
}

thread_local! {static OPTIONS:std::cell::RefCell<Options>=std::cell::RefCell::default();}
pub(super) fn scoped<T>(options: Options, run: impl FnOnce() -> T) -> T {
    struct Reset(Options);
    impl Drop for Reset {
        fn drop(&mut self) {
            OPTIONS.set(std::mem::take(&mut self.0));
        }
    }
    let _guard = Reset(OPTIONS.replace(options));
    run()
}

struct GitOutput {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl GitOutput {
    fn success(&self) -> bool {
        self.exit_code == Some(0)
    }

    fn err_summary(&self) -> String {
        let err = self.stderr.trim();
        if !err.is_empty() {
            return err.to_owned();
        }
        let out = self.stdout.trim();
        if !out.is_empty() {
            return out.to_owned();
        }
        format!("exit code {:?}", self.exit_code)
    }
}

fn run_git<I, S>(cwd: Option<&Path>, args: I, timeout: Duration) -> CoreResult<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git_inner(cwd, args, timeout, None)
}

fn run_git_inner<I, S>(
    cwd: Option<&Path>,
    args: I,
    timeout: Duration,
    limit: Option<usize>,
) -> CoreResult<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git_input(cwd, args, timeout, limit, None)
}

fn run_git_input<I, S>(
    cwd: Option<&Path>,
    args: I,
    timeout: Duration,
    limit: Option<usize>,
    input: Option<&str>,
) -> CoreResult<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_cancellable(cwd, args, timeout, limit, input, None)
}

fn run_cancellable<I, S>(
    cwd: Option<&Path>,
    args: I,
    timeout: Duration,
    limit: Option<usize>,
    input: Option<&str>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> CoreResult<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git_configured(cwd, args, timeout, limit, input, cancel, None)
}

enum GitOverride<'a> {
    Sequence(&'a str),
    Index(&'a Path),
    Environment(&'a [(String, String)]),
}

fn run_git_configured<I, S>(
    cwd: Option<&Path>,
    args: I,
    timeout: Duration,
    limit: Option<usize>,
    input: Option<&str>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    override_: Option<GitOverride<'_>>,
) -> CoreResult<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let (exit_code, stdout_bytes, stderr_bytes) =
        run_git_bytes(cwd, args, timeout, limit, input, cancel, override_)?;
    if limit.is_some() && std::str::from_utf8(&stdout_bytes).is_err() {
        return Err(CoreError::InvalidInput("Git output must be UTF-8".into()));
    }

    Ok(GitOutput {
        exit_code,
        stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
        stderr: String::from_utf8_lossy(&stderr_bytes).to_string(),
    })
}

fn run_git_bytes<I, S>(
    cwd: Option<&Path>,
    args: I,
    timeout: Duration,
    limit: Option<usize>,
    input: Option<&str>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    override_: Option<GitOverride<'_>>,
) -> CoreResult<(Option<i32>, Vec<u8>, Vec<u8>)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args = args.into_iter().collect::<Vec<_>>();
    let worktree = cwd.map(console::worktree);
    let result = collect_git(cwd, &args, timeout, limit, input, cancel, override_);
    if let Some(root) = worktree {
        console::record(root, &args, &result);
    }
    result
}

fn collect_git<S: AsRef<OsStr>>(
    cwd: Option<&Path>,
    args: &[S],
    timeout: Duration,
    limit: Option<usize>,
    input: Option<&str>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    override_: Option<GitOverride<'_>>,
) -> CoreResult<(Option<i32>, Vec<u8>, Vec<u8>)> {
    if cfg!(target_env = "ohos") {
        return Err(CoreError::NotImplemented("git CLI"));
    }
    let mut cmd = OPTIONS.with_borrow(|options| {
        let mut cmd = Command::new(if options.binary.is_empty() {
            "git"
        } else {
            &options.binary
        });
        if !options.proxy.is_empty() {
            cmd.env("https_proxy", &options.proxy)
                .env("http_proxy", &options.proxy);
        }
        cmd
    });
    if limit.is_some() {
        // Never let the IDE's own environment redirect a user-selected
        // index mutation to an unrelated worktree or inject pathspecs.
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_NAMESPACE",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_GLOB_PATHSPECS",
            "GIT_NOGLOB_PATHSPECS",
            "GIT_ICASE_PATHSPECS",
            "GIT_EXTERNAL_DIFF",
        ] {
            cmd.env_remove(key);
        }
        cmd.args([
            "--literal-pathspecs",
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "color.ui=never",
        ]);
    }
    if limit.is_some() {
        cmd.env_remove("GIT_SEQUENCE_EDITOR")
            .env_remove("GIT_EDITOR")
            .env_remove("OPEN_DEVECO_REBASE_PLAN");
    }
    if let Some(GitOverride::Index(path)) = override_ {
        cmd.env("GIT_INDEX_FILE", path);
    }
    if let Some(GitOverride::Sequence(plan)) = override_ {
        // Give Git a plain executable name, never a script or a shell command.
        // The executable directory can contain spaces and stays out of argv.
        let executable = std::env::current_exe().map_err(|e| CoreError::Internal(e.to_string()))?;
        let name = executable
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| {
                s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
            .ok_or_else(|| CoreError::InvalidInput("Invalid sequence editor name".into()))?;
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            executable
                .parent()
                .into_iter()
                .map(Path::to_owned)
                .chain(std::env::split_paths(&paths)),
        )
        .map_err(|e| CoreError::Internal(e.to_string()))?;
        cmd.env("PATH", path)
            .env("GIT_SEQUENCE_EDITOR", name)
            .env("OPEN_DEVECO_REBASE_PLAN", plan);
    }
    if let Some(GitOverride::Environment(env)) = override_ {
        for (key, value) in env {
            cmd.env(key, value);
        }
    }
    cmd.args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| CoreError::ProcessFailed(format!("failed to spawn git CLI: {err}")))?;

    let writer = input.map(|text| {
        let data = text.to_owned();
        let mut pipe = child.stdin.take().expect("piped Git input");
        thread::spawn(move || pipe.write_all(data.as_bytes()))
    });
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    fn read_output(
        pipe: Option<impl Read + Send + 'static>,
        limit: Option<usize>,
    ) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let max = limit.map_or(u64::MAX, |n| n as u64 + 1);
                pipe.by_ref().take(max).read_to_end(&mut buf)?;
                if buf.len() as u64 == max {
                    std::io::copy(&mut pipe, &mut std::io::sink())?;
                }
            }
            Ok(buf)
        })
    }
    let stdout_handle = read_output(stdout_pipe, limit);
    let stderr_handle = read_output(stderr_pipe, limit);

    let started = Instant::now();
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                let cancelled =
                    cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire));
                if cancelled || started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    if cancelled {
                        return Err(CoreError::ProcessFailed("Git command cancelled".into()));
                    }
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(CoreError::ProcessFailed(format!(
                        "git command timed out after {}s",
                        timeout.as_secs()
                    )));
                }
                thread::sleep(Duration::from_millis(15));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(CoreError::ProcessFailed(format!(
                    "failed waiting on git process: {err}"
                )));
            }
        }
    };

    let collect = |worker: thread::JoinHandle<std::io::Result<Vec<u8>>>| -> CoreResult<Vec<u8>> {
        let output = worker
            .join()
            .map_err(|_| CoreError::ProcessFailed("Git output worker failed".into()))?
            .map_err(|error| CoreError::ProcessFailed(error.to_string()))?;
        if limit.is_some_and(|n| output.len() > n) {
            return Err(CoreError::InvalidInput(
                "Git output exceeds the review limit".into(),
            ));
        }
        Ok(output)
    };
    if let Some(worker) = writer {
        let result = worker
            .join()
            .map_err(|_| CoreError::ProcessFailed("Git input worker failed".into()))?;
        // Git can close stdin early on failure. Prefer its own diagnostic.
        if exit_code == Some(0) {
            result.map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        }
    }
    let stdout_bytes = collect(stdout_handle)?;
    let stderr_bytes = collect(stderr_handle)?;
    Ok((exit_code, stdout_bytes, stderr_bytes))
}

fn validate_workspace_dir(workspace_root: &Path) -> CoreResult<PathBuf> {
    if !workspace_root.exists() || !workspace_root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "workspace directory does not exist: {}",
            workspace_root.display()
        )));
    }
    Ok(fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf()))
}

fn validate_workspace_relative_path(
    workspace_root: &Path,
    relative_path: &str,
) -> CoreResult<String> {
    let trimmed = relative_path.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
        return Err(CoreError::InvalidInput(
            "relative file path cannot be empty or contain control characters".to_owned(),
        ));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') || Path::new(trimmed).is_absolute() {
        return Err(CoreError::InvalidInput(format!(
            "path must be relative to workspace: '{relative_path}'"
        )));
    }

    let normalized_input = trimmed.replace('\\', "/");
    let mut parts = Vec::new();
    for comp in Path::new(&normalized_input).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if !s.is_empty() {
                    parts.push(s.to_string());
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::InvalidInput(format!(
                    "unsafe path outside workspace boundary: '{relative_path}'"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(CoreError::InvalidInput(
            "relative file path cannot be empty".to_owned(),
        ));
    }

    let joined = parts.join("/");
    let root_canon =
        fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    let candidate = root_canon.join(&joined);

    // 若文件或其父目录已存在，校验规范化路径不通过符号链接逃逸工作区
    let mut probe = candidate.as_path();
    loop {
        if probe.exists() {
            let canon = fs::canonicalize(probe).map_err(|err| {
                CoreError::InvalidInput(format!("cannot resolve path {}: {err}", probe.display()))
            })?;
            if !canon.starts_with(&root_canon) {
                return Err(CoreError::InvalidInput(format!(
                    "path escapes workspace boundary via symlink: '{relative_path}'"
                )));
            }
            break;
        }
        let Some(parent) = probe.parent() else {
            break;
        };
        if parent == root_canon || parent.as_os_str().is_empty() {
            break;
        }
        probe = parent;
    }

    Ok(joined)
}

fn validate_commit_ref(commit: &str) -> CoreResult<&str> {
    let clean = commit.trim();
    if clean.is_empty()
        || clean.starts_with('-')
        || clean.contains(':')
        || clean.contains("..")
        || clean.contains('\0')
        || clean.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid git commit reference: '{commit}'"
        )));
    }
    Ok(clean)
}

fn validate_clone_url(repo_url: &str) -> CoreResult<String> {
    let url = repo_url.trim();
    if url.is_empty()
        || url.starts_with('-')
        || url.contains('\0')
        || url.contains('\n')
        || url.contains('\r')
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid git repository URL: '{repo_url}'"
        )));
    }

    let lower = url.to_ascii_lowercase();
    if lower.starts_with("ext::") || lower.starts_with("fd::") {
        return Err(CoreError::InvalidInput(format!(
            "disallowed git transport protocol in URL: '{repo_url}'"
        )));
    }

    let has_safe_scheme = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("ssh://")
        || lower.starts_with("git://")
        || lower.starts_with("file://");

    if has_safe_scheme {
        if url.chars().any(char::is_whitespace) {
            return Err(CoreError::InvalidInput(format!(
                "repository URL cannot contain whitespace: '{repo_url}'"
            )));
        }
        let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
        if after_scheme.is_empty() {
            return Err(CoreError::InvalidInput(format!(
                "incomplete git repository URL: '{repo_url}'"
            )));
        }
        return Ok(url.to_owned());
    }

    // 支持 SCP 风格 SSH 地址（如 `git@gitee.com:org/repo.git`），禁止 `::` 与空白
    if !url.contains("::")
        && !url.chars().any(char::is_whitespace)
        && let Some((user_host, path_part)) = url.split_once(':')
        && let Some((user, host)) = user_host.split_once('@')
        && !user.is_empty()
        && !user.starts_with('-')
        && !host.is_empty()
        && !host.contains('/')
        && !path_part.is_empty()
    {
        return Ok(url.to_owned());
    }

    // 支持已存在的本地仓库目录路径（如离线克隆测试或本地裸仓库）
    if !url.contains("://") && !url.contains("::") && Path::new(url).exists() {
        return Ok(url.to_owned());
    }

    Err(CoreError::InvalidInput(format!(
        "repository URL must start with https://, http://, ssh://, git://, file://, user@host:path, or be an existing local repository: '{repo_url}'"
    )))
}

fn is_git_work_tree(root: &Path) -> CoreResult<bool> {
    let out = run_git(
        Some(root),
        ["rev-parse", "--is-inside-work-tree"],
        GIT_CMD_TIMEOUT,
    )?;
    Ok(out.success() && out.stdout.trim() == "true")
}

fn has_head_commit(root: &Path) -> CoreResult<bool> {
    let out = run_git(
        Some(root),
        ["rev-parse", "--verify", "-q", "HEAD"],
        GIT_CMD_TIMEOUT,
    )?;
    Ok(out.success())
}

/// 获取工作区当前 Git 分支名称（非 Git 目录返回 `Ok(None)`）。
pub fn git_branch(workspace_root: &Path) -> CoreResult<Option<String>> {
    let root = validate_workspace_dir(workspace_root)?;
    if !is_git_work_tree(&root)? {
        return Ok(None);
    }

    let sym = run_git(
        Some(&root),
        ["symbolic-ref", "--short", "-q", "HEAD"],
        GIT_CMD_TIMEOUT,
    )?;
    if sym.success() {
        let name = sym.stdout.trim();
        if !name.is_empty() {
            return Ok(Some(name.to_owned()));
        }
    }

    let head = run_git(
        Some(&root),
        ["rev-parse", "--short", "HEAD"],
        GIT_CMD_TIMEOUT,
    )?;
    if head.success() {
        let short = head.stdout.trim();
        if !short.is_empty() {
            return Ok(Some(format!("HEAD ({short})")));
        }
    }

    Ok(None)
}

/// 将指定 Git 仓库克隆到目标目录（校验 URL 合法性并禁止参数注入）。
pub fn git_clone(repo_url: &str, target_dir: &Path) -> CoreResult<()> {
    clone_with_task(repo_url, target_dir, &Default::default())
}

pub(super) fn clone_with_task(
    repo_url: &str,
    target_dir: &Path,
    task: &open_deveco_core::TaskContext,
) -> CoreResult<()> {
    task.check()?;
    let clean_url = validate_clone_url(repo_url)?;
    if target_dir.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "clone target directory cannot be empty".to_owned(),
        ));
    }
    if target_dir.exists() {
        if !target_dir.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "clone target exists and is not a directory: {}",
                target_dir.display()
            )));
        }
        let mut rd = fs::read_dir(target_dir).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "cannot inspect clone target {}: {err}",
                target_dir.display()
            ))
        })?;
        if rd.next().is_some() {
            return Err(CoreError::InvalidInput(format!(
                "clone target directory already exists and is not empty: {}",
                target_dir.display()
            )));
        }
    } else if let Some(parent) = target_dir.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            CoreError::ProcessFailed(format!(
                "failed to create clone parent directory {}: {err}",
                parent.display()
            ))
        })?;
    }

    let args: Vec<OsString> = vec![
        OsString::from("clone"),
        OsString::from("--"),
        OsString::from(&clean_url),
        target_dir.as_os_str().to_os_string(),
    ];
    task.check()?;
    let out = run_cancellable(None, args, GIT_CLONE_TIMEOUT, None, None, Some(task.flag()))?;
    if !out.success() {
        return Err(CoreError::ProcessFailed(format!(
            "git clone failed: {}",
            out.err_summary()
        )));
    }
    Ok(())
}

/// 查询工作区内指定文件的 Git 提交历史。
pub fn git_file_history(
    workspace_root: &Path,
    relative_path: &str,
    limit: usize,
) -> CoreResult<Vec<GitCommitEntry>> {
    let root = validate_workspace_dir(workspace_root)?;
    let rel = validate_workspace_relative_path(&root, relative_path)?;
    if limit == 0 {
        return Ok(Vec::new());
    }
    if !is_git_work_tree(&root)? || !has_head_commit(&root)? {
        return Ok(Vec::new());
    }

    let limit_str = limit.to_string();
    let args = [
        "-c",
        "core.quotePath=false",
        "log",
        "-n",
        &limit_str,
        "--follow",
        "--date=iso",
        "--format=%H%x1f%h%x1f%an%x1f%ad%x1f%s%x1e",
        "--",
        &rel,
    ];
    let out = run_git(Some(&root), args, GIT_CMD_TIMEOUT)?;
    if !out.success() {
        return Err(CoreError::ProcessFailed(format!(
            "git log failed: {}",
            out.err_summary()
        )));
    }

    let mut entries = Vec::new();
    for record in out.stdout.split('\x1e') {
        let clean = record.trim();
        if clean.is_empty() {
            continue;
        }
        let mut fields = clean.splitn(5, '\x1f');
        let (Some(hash), Some(short_hash), Some(author), Some(date), Some(message)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        entries.push(GitCommitEntry {
            hash: hash.trim().to_owned(),
            short_hash: short_hash.trim().to_owned(),
            author: author.trim().to_owned(),
            date: date.trim().to_owned(),
            message: message.trim().to_owned(),
        });
    }
    Ok(entries)
}

/// 获取工作区内指定文件与 `commit`（缺省为 `HEAD`）之间的 Diff 文本。
pub fn git_diff_file(
    workspace_root: &Path,
    relative_path: &str,
    commit: Option<&str>,
) -> CoreResult<String> {
    let root = validate_workspace_dir(workspace_root)?;
    let rel = validate_workspace_relative_path(&root, relative_path)?;
    if !is_git_work_tree(&root)? {
        return Err(CoreError::InvalidInput(format!(
            "not a git repository: {}",
            root.display()
        )));
    }

    let out = if let Some(raw_commit) = commit {
        let rev = validate_commit_ref(raw_commit)?;
        run_git(
            Some(&root),
            ["-c", "core.quotePath=false", "diff", rev, "--", &rel],
            GIT_CMD_TIMEOUT,
        )?
    } else if has_head_commit(&root)? {
        run_git(
            Some(&root),
            ["-c", "core.quotePath=false", "diff", "HEAD", "--", &rel],
            GIT_CMD_TIMEOUT,
        )?
    } else {
        run_git(
            Some(&root),
            ["-c", "core.quotePath=false", "diff", "--", &rel],
            GIT_CMD_TIMEOUT,
        )?
    };

    if !out.success() {
        return Err(CoreError::ProcessFailed(format!(
            "git diff failed: {}",
            out.err_summary()
        )));
    }
    Ok(out.stdout)
}

/// 读取指定历史提交中的文件完整内容。
pub fn git_show_file_at_commit(
    workspace_root: &Path,
    relative_path: &str,
    commit: &str,
) -> CoreResult<String> {
    let root = validate_workspace_dir(workspace_root)?;
    let rel = validate_workspace_relative_path(&root, relative_path)?;
    let rev = validate_commit_ref(commit)?;
    if !is_git_work_tree(&root)? {
        return Err(CoreError::InvalidInput(format!(
            "not a git repository: {}",
            root.display()
        )));
    }

    let spec = format!("{rev}:{rel}");
    let out = run_git(
        Some(&root),
        ["-c", "core.quotePath=false", "show", &spec],
        GIT_CMD_TIMEOUT,
    )?;
    if !out.success() {
        return Err(CoreError::ProcessFailed(format!(
            "git show failed for '{spec}': {}",
            out.err_summary()
        )));
    }
    Ok(out.stdout)
}

/// 将工作区内指定文件回滚到 `HEAD`（或暂存区）版本。
pub fn git_rollback_file(workspace_root: &Path, relative_path: &str) -> CoreResult<()> {
    let root = validate_workspace_dir(workspace_root)?;
    let rel = validate_workspace_relative_path(&root, relative_path)?;
    if !is_git_work_tree(&root)? {
        return Err(CoreError::InvalidInput(format!(
            "not a git repository: {}",
            root.display()
        )));
    }

    let out = if has_head_commit(&root)? {
        run_git(
            Some(&root),
            ["checkout", "HEAD", "--", &rel],
            GIT_CMD_TIMEOUT,
        )?
    } else {
        run_git(Some(&root), ["checkout", "--", &rel], GIT_CMD_TIMEOUT)?
    };
    if !out.success() {
        return Err(CoreError::ProcessFailed(format!(
            "git rollback failed for '{rel}': {}",
            out.err_summary()
        )));
    }
    Ok(())
}

pub(super) fn clone_sample(
    repository: &str,
    relative: &str,
    into: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> CoreResult<()> {
    let execute = |dir: Option<&Path>, args: &[&str]| -> CoreResult<()> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(CoreError::ProcessFailed("Import cancelled".into()));
        }
        let result = run_cancellable(
            dir,
            args,
            GIT_CLONE_TIMEOUT,
            Some(1024 * 1024),
            None,
            Some(cancel),
        )?;
        if !result.success() {
            return Err(CoreError::ProcessFailed(result.err_summary()));
        }
        Ok(())
    };
    let target = into
        .to_str()
        .ok_or_else(|| CoreError::InvalidInput("Non-UTF-8 destination".into()))?;
    let url = format!("https://github.com/{repository}.git");
    execute(
        None,
        &[
            "clone",
            "--no-tags",
            "--depth=1",
            "--filter=blob:none",
            "--no-checkout",
            "--",
            &url,
            target,
        ],
    )?;
    if !relative.is_empty() {
        execute(
            Some(into),
            &["sparse-checkout", "set", "--cone", "--", relative],
        )?;
    }
    execute(Some(into), &["checkout", "--quiet", "HEAD"])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_git_settings_follow_the_shared_profile() {
        use crate::ProjectManager;
        use open_deveco_core::{IdePreferences, ProjectService, PullStrategy};

        let tmp = tempfile::tempdir().unwrap();
        let manager = |name: &str| ProjectManager::with_db_path(tmp.path().join(name));
        let first = manager("shared.db");
        let second = manager("shared.db");
        let independent = manager("other.db");
        let read = |pm: &ProjectManager| {
            pm.with_git(|| Ok(OPTIONS.with_borrow(Clone::clone)))
                .unwrap()
        };
        assert!(read(&second).binary.is_empty());
        assert!(read(&independent).binary.is_empty());
        let prefs = IdePreferences {
            git: tmp.path().join("custom-git").to_string_lossy().into_owned(),
            http_proxy: "http://localhost:8080".into(),
            pull: PullStrategy::Rebase,
            ..Default::default()
        };
        first.save_preferences(&prefs).unwrap();
        let current = read(&second);
        assert_eq!(current.binary, prefs.git);
        assert_eq!(current.proxy, prefs.http_proxy);
        assert_eq!(current.pull, prefs.pull);
        assert!(read(&independent).binary.is_empty());
        assert_eq!(read(&first).binary, prefs.git);
        second.save_preferences(&IdePreferences::default()).unwrap();
        assert!(read(&first).binary.is_empty());
    }

    #[test]
    fn validates_clone_urls_and_commit_refs() {
        assert!(validate_clone_url("https://gitee.com/openharmony/docs.git").is_ok());
        assert!(validate_clone_url("http://git.internal.local/team/app.git").is_ok());
        assert!(validate_clone_url("ssh://git@github.com/org/repo.git").is_ok());
        assert!(validate_clone_url("git://example.com/repo.git").is_ok());
        assert!(validate_clone_url("file:///tmp/some-repo").is_ok());
        assert!(validate_clone_url("git@gitee.com:openharmony/arkui.git").is_ok());

        for bad in [
            "",
            "   ",
            "-u",
            "--upload-pack=evil",
            "ext::sh -c id",
            "fd::1",
            "https://",
            "https://example.com/has space",
            "git@host/slash:repo.git",
            "ftp://example.com/repo.git",
        ] {
            assert!(
                validate_clone_url(bad).is_err(),
                "expected url '{bad}' to be rejected"
            );
        }

        assert_eq!(validate_commit_ref("HEAD~1").unwrap(), "HEAD~1");
        assert_eq!(validate_commit_ref("abc1234").unwrap(), "abc1234");
        assert!(validate_commit_ref("-n").is_err());
        assert!(validate_commit_ref("HEAD:file").is_err());
        assert!(validate_commit_ref("a..b").is_err());
    }
}
