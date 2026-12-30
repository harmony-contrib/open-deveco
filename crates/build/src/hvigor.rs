//! Invoke the wrapper in its project directory. Never interpret task names as
//! command lines. The daemon is scoped by Hvigor to the project and SDK.
mod options;
mod unsigned;
use crate::{
    BuildRunner,
    runner::{resolve_executable, toolchain_env_and_paths},
};
use open_deveco_core::{
    BuildBackend, BuildReport, BuildRequest, BuildService, BuildTarget, BuildTask, CoreError,
    CoreResult, HvigorTask,
};
use regex::Regex;
use std::{
    path::PathBuf,
    sync::{LazyLock, atomic::Ordering},
};
pub(super) use unsigned::StagedBuild;

fn invalid(reason: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(reason.into())
}

pub(super) fn wrapper(req: &BuildRequest) -> CoreResult<PathBuf> {
    let names = if cfg!(windows) {
        &["hvigorw.bat", "hvigorw.cmd", "hvigorw.exe"][..]
    } else {
        &["hvigorw"][..]
    };
    let tools = &req.toolchain;
    if let Some(path) = tools
        .hvigorw_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && !names.contains(p))
    {
        let path = std::path::absolute(path).map_err(|e| invalid(e.to_string()))?;
        return path
            .is_file()
            .then_some(path)
            .ok_or_else(|| invalid("Invalid configured hvigorw path"));
    }
    let mut dirs = vec![req.workspace_root.clone()];
    if let Some(home) = tools
        .sdk_path
        .as_ref()
        .and_then(|sdk| std::path::Path::new(sdk).parent())
    {
        dirs.push(home.join("tools/hvigor/bin"));
    }
    dirs.extend(toolchain_env_and_paths(tools).1);
    resolve_executable(None, names, &dirs).ok_or_else(|| invalid("Configure hvigorw in Settings"))
}

fn valid(s: &str) -> bool {
    !s.is_empty()
        && !matches!(s, "." | "..")
        && !s.starts_with('-')
        && s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
}

/// Append the heap limits supported by Hvigor: V8 old-space for the selected
/// build mode and, for daemon builds, the JVM daemon maximum heap. Hvigor and
/// its daemon do not expose an initial heap size.
pub(super) fn memory_args(
    memory: &open_deveco_core::model::MemorySettings,
    daemon: bool,
    args: &mut Vec<String>,
) -> CoreResult<()> {
    let max = if daemon {
        memory.daemon_xmx_mb
    } else {
        memory.hvigor_xmx_mb
    };
    if !(16..=65536).contains(&max) {
        return Err(invalid("Invalid Hvigor heap size"));
    }
    args.push(format!("--max-old-space-size={max}"));
    if daemon {
        args.extend(["--Xmx".to_owned(), max.to_string()]);
    }
    Ok(())
}

pub(super) fn args(
    req: &BuildRequest,
    module: Option<&(String, String)>,
    name: &str,
) -> CoreResult<Vec<String>> {
    if !valid(&req.product_name) || !valid(req.build_mode.as_str()) || !name.split('@').all(valid) {
        return Err(invalid("Invalid Hvigor product, mode or task"));
    }
    let mut args = vec!["--mode".into()];
    if let Some((module, target)) = module {
        if !valid(module) || !valid(target) {
            return Err(invalid("Invalid Hvigor module or target"));
        }
        args.extend([
            "module".into(),
            "-p".into(),
            format!("module={module}@{target}"),
        ]);
    } else {
        args.push("project".into())
    }
    args.extend([
        "-p".into(),
        format!("product={}", req.product_name),
        "-p".into(),
        format!("buildMode={}", req.build_mode.as_str()),
    ]);
    options::append(req, &mut args)?;
    args.push(name.into());
    Ok(args)
}

pub(super) fn assembly(req: &BuildRequest) -> CoreResult<Vec<String>> {
    let name = match req.target.unwrap_or_default() {
        BuildTarget::Hap => "assembleHap",
        BuildTarget::Hsp => "assembleHsp",
        BuildTarget::Har => "assembleHar",
        BuildTarget::App => "assembleApp",
        BuildTarget::ArkUiX(_) => return Err(invalid("ArkUI-X targets require ACE")),
    };
    let module = (req.target != Some(BuildTarget::App))
        .then(|| (req.module_name.clone(), req.target_name.clone()));
    args(req, module.as_ref(), name)
}

fn parse(lines: &[String], module: Option<&(String, String)>) -> Vec<HvigorTask> {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
    let mut group = String::new();
    let mut tasks = Vec::new();
    for line in lines {
        let clean = ANSI.replace_all(line, "");
        let line = clean.trim();
        if let Some(category) = line.strip_suffix(" tasks")
            && !line.contains(" - ")
        {
            group = category.to_lowercase();
            continue;
        }
        if line.is_empty() || line.starts_with('>') {
            group.clear();
            continue;
        }
        if group.is_empty() {
            continue;
        }
        let (name, description) = line.split_once(" - ").unwrap_or((line, ""));
        if name.split('@').all(valid) {
            tasks.push(HvigorTask {
                module: module.cloned(),
                group: group.clone(),
                name: name.into(),
                description: description.into(),
            });
        }
    }
    tasks
}

pub(super) fn list(
    runner: &BuildRunner,
    req: &BuildRequest,
    modules: &[(String, String)],
) -> CoreResult<Vec<HvigorTask>> {
    runner.cancel_flag.store(false, Ordering::SeqCst);
    let program = wrapper(req)?;
    let mut tasks = Vec::new();
    for scope in std::iter::once(None).chain(modules.iter().map(Some)) {
        let report = runner.execute(
            &req.workspace_root,
            &req.toolchain,
            vec![(program.clone(), args(req, scope, "tasks")?)],
            &req.environment,
        )?;
        let found = parse(&report.logs, scope);
        if !report.success || found.is_empty() {
            return Err(CoreError::ProcessFailed(
                "Cannot list Hvigor tasks. See Build output".into(),
            ));
        }
        tasks.extend(found);
    }
    Ok(tasks)
}

pub(super) fn run(
    runner: &BuildRunner,
    req: &BuildRequest,
    task: &HvigorTask,
) -> CoreResult<BuildReport> {
    runner.cancel_flag.store(false, Ordering::SeqCst);
    let argv = args(req, task.module.as_ref(), &task.name)?;
    // Use the regular artifact path for assemble tasks so signing and App
    // validation apply regardless of where the build was started.
    if let Some(target) = task.assembly_target() {
        let mut build = req.clone();
        if let Some((module, variant)) = &task.module
            && (module != &req.module_name || variant != &req.target_name)
        {
            return Err(invalid(
                "Task does not match the selected module and target",
            ));
        }
        build.target = Some(target);
        build.task = BuildTask::Build;
        build.toolchain.build_backend = BuildBackend::Hvigor;
        return runner.run_build(&build);
    }
    runner.execute(
        &req.workspace_root,
        &req.toolchain,
        vec![(wrapper(req)?, argv)],
        &req.environment,
    )
}

pub(super) fn artifact(
    req: &BuildRequest,
    report: &BuildReport,
    started: std::time::SystemTime,
    unsigned_only: bool,
) -> CoreResult<PathBuf> {
    let directory = crate::parser::output_dir(req);
    let root = req
        .workspace_root
        .canonicalize()
        .map_err(|e| invalid(e.to_string()))?;
    if !directory
        .canonicalize()
        .is_ok_and(|dir| dir.starts_with(&root))
        || directory
            .ancestors()
            .take_while(|path| *path != req.workspace_root)
            .any(|p| p.is_symlink())
    {
        return Err(invalid("Hvigor output outside project, linked or missing"));
    }
    let target = req.target.unwrap_or_default();
    let packaging = match target {
        BuildTarget::App => "PackageApp".to_owned(),
        BuildTarget::ArkUiX(_) => return Err(invalid("ArkUI-X targets require ACE")),
        BuildTarget::Hap | BuildTarget::Hsp | BuildTarget::Har => {
            let ext = match target {
                BuildTarget::Hap => "Hap",
                BuildTarget::Hsp => "Hsp",
                _ => "Har",
            };
            format!("{}@Package{ext}", req.target_name)
        }
    };
    let cached = !unsigned_only
        && !req.toolchain.disable_build_cache
        && report.task_timings.iter().any(|t| {
            t.cached
                && t.task == packaging
                && if target == BuildTarget::App {
                    t.module.is_empty()
                } else {
                    t.module == req.module_name
                }
        });
    let mut files = vec![];
    for entry in std::fs::read_dir(&directory).map_err(|e| invalid(e.to_string()))? {
        let entry = entry.map_err(|e| invalid(e.to_string()))?;
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_file())
            || path.extension().is_none_or(|e| e != target.as_str())
        {
            continue;
        }
        let is_signed = crate::parser::signed(&path);
        let fresh = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|time| time >= started);
        if (fresh || (cached && !is_signed))
            && (!unsigned_only
                || (!is_signed
                    && path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.ends_with("-unsigned"))))
        {
            files.push((!fresh, req.sign != is_signed, path))
        }
    }
    files.sort();
    if let [(a, b, _), (c, d, _), ..] = files.as_slice()
        && (a, b) == (c, d)
    {
        return Err(invalid("Ambiguous Hvigor output"));
    }
    files
        .into_iter()
        .next()
        .map(|(_, _, path)| path)
        .ok_or_else(|| {
            invalid(format!(
                "Missing Hvigor .{} output in {}",
                target.as_str(),
                directory.display()
            ))
        })
}

pub(super) fn local_signing_required(
    req: &BuildRequest,
    report: &BuildReport,
    config: &open_deveco_core::SigningConfig,
) -> bool {
    let stage = match req.target.unwrap_or_default() {
        BuildTarget::Hap => "Hap",
        BuildTarget::Hsp => "Hsp",
        _ => return false,
    };
    let full = format!(":{}:{}@", req.module_name, req.target_name);
    let failed = format!("Failed {full}Sign{stage}...");
    if !report
        .logs
        .iter()
        .any(|line| line == crate::runner::HVIGOR_LOCAL_SIGNING_REQUIRED)
        || report
            .diagnostics
            .iter()
            .any(|d| d.severity == open_deveco_core::DiagnosticSeverity::Error)
        || !report.task_timings.iter().any(|t| {
            !t.cached
                && t.module == req.module_name
                && t.task == format!("{}@Package{stage}", req.target_name)
        })
    {
        return false;
    }
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
    let mut failures = report
        .logs
        .iter()
        .map(|line| ANSI.replace_all(line, ""))
        .filter(|line| line.contains("ERROR:"));
    if !failures
        .next()
        .is_some_and(|line| line.trim() == format!("> hvigor ERROR: {failed}"))
        || !failures
            .next()
            .is_some_and(|line| line.trim() == "> hvigor ERROR: 00303116 Configuration Error")
        || !failures
            .next()
            .is_some_and(|line| line.starts_with("> hvigor ERROR: BUILD FAILED in "))
        || failures.next().is_some()
    {
        return false;
    }
    vault_profile(req, config)
}

pub(super) fn vault_profile(req: &BuildRequest, config: &open_deveco_core::SigningConfig) -> bool {
    config
        .store_password
        .as_ref()
        .is_some_and(|s| !s.is_empty())
        && crate::signing::parse_signing_configs(&req.workspace_root).is_ok_and(|configs| {
            configs.iter().any(|c| {
                c.name == config.name && c.store_password.is_none() && c.key_password.is_none()
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debug_line_is_a_typed_hvigor_property() {
        let mut req = BuildRequest {
            product_name: "default".into(),
            ..Default::default()
        };
        let argv = |req: &BuildRequest| args(req, None, "assembleApp").unwrap();
        assert!(!argv(&req).iter().any(|x| x.contains("debugLine")));
        req.debug_line = true;
        assert!(
            argv(&req)
                .windows(2)
                .any(|pair| pair == ["-p", "debugLine=true"])
        );
        assert!(crate::arkdown::build_args(&req).is_err());
        req.extra_args.push("debugLine=false".into());
        assert!(args(&req, None, "assembleApp").is_err());
    }

    #[test]
    fn task_descriptions_are_optional_and_options_are_not_tasks() {
        let lines = [
            "All tasks from hvigor node 'entry'",
            "Help tasks",
            "-------------",
            "tasks - Display all tasks",
            "",
            "Customize tasks",
            "-------------",
            "greetAtlas",
            "default@CompileNative - Build native code",
            "--daemon",
            "bad;name",
            "> hvigor Finished :entry:tasks... after 1 ms ",
        ]
        .map(String::from);
        let scope = ("entry".into(), "default".into());
        let tasks = parse(&lines, Some(&scope));
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[1].name, "greetAtlas");
        assert_eq!(tasks[2].module, Some(scope));
        assert_eq!(tasks[2].group, "customize");
        assert_eq!(tasks[2].description, "Build native code");
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_lists_scopes_runs_custom_tasks_and_collects_diagnostics() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let wrapper = root.path().join("hvigorw");
        fs::write(&wrapper,r#"#!/bin/sh
echo "$*" >> calls
case "$*" in
 *tasks) printf 'Customize tasks\n-------------\ngreetAtlas\n';;
 *greetAtlas) echo 'ERROR: ArkTS:ERROR File: libs/chat/src/Main.ets:12:1';echo 'Unexpected value';exit 1;;
 *assembleHar) mkdir -p libs/chat/build/phone/outputs/lite;echo library > libs/chat/build/phone/outputs/lite/chat.har;;
 *) exit 42;;
esac"#).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = BuildRunner::new();
        let req = BuildRequest {
            workspace_root: root.path().to_owned(),
            module_root: Some(root.path().join("libs/chat")),
            module_name: "chat".into(),
            target_name: "lite".into(),
            product_name: "phone".into(),
            ..Default::default()
        };
        let mut tasks = runner
            .hvigor_tasks(&req, &[("chat".into(), "lite".into())])
            .unwrap();
        assert_eq!(tasks.len(), 2);
        let mut task = tasks.pop().unwrap();
        let report = runner.run_hvigor_task(&req, &task).unwrap();
        assert!(!report.success);
        assert_eq!(report.diagnostics[0].line, 12);
        task.name = "assembleHar".into();
        assert_eq!(
            runner
                .run_hvigor_task(&req, &task)
                .unwrap()
                .artifact
                .unwrap()
                .target,
            BuildTarget::Har
        );
        for bad in ["--stop-daemon", "x y", "../other", "x;echo", "@test"] {
            task.name = bad.into();
            assert!(runner.run_hvigor_task(&req, &task).is_err())
        }
        let log = fs::read_to_string(root.path().join("calls")).unwrap();
        assert_eq!(log.lines().count(), 4);
        assert!(log.contains(
            "--mode module -p module=chat@lite -p product=phone -p buildMode=debug --daemon --max-old-space-size=1536 --Xmx 1536 greetAtlas"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn heap_settings_reach_normal_and_daemon_builds_and_restart_daemon() {
        use open_deveco_core::model::MemorySettings;
        use open_deveco_core::{BuildService, ToolchainSettings};
        use std::{fs, os::unix::fs::PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let wrapper = root.path().join("hvigorw");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> calls
printf 'Xmx=%s\n' "${Xmx-}" >> env
heap=$(printf '%s\n' "$*" | sed -n 's/.*--max-old-space-size=\([0-9][0-9]*\).*/\1/p')
case " $* " in
  *" --daemon "*)
    if [ -f daemon-heap ]; then
      old=$(cat daemon-heap)
      if [ "$old" = "$heap" ]; then
        echo "reuse $heap" >> daemon-log
      else
        echo "restart $old->$heap" >> daemon-log
        echo "$heap" > daemon-heap
      fi
    else
      echo "start $heap" >> daemon-log
      echo "$heap" > daemon-heap
    fi
    ;;
esac
mkdir -p entry/build/default/outputs/default
echo hap > entry/build/default/outputs/default/entry-default-unsigned.hap
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let runner = BuildRunner::new();
        let mut req = BuildRequest {
            workspace_root: root.path().to_owned(),
            module_name: "entry".into(),
            target_name: "default".into(),
            product_name: "default".into(),
            target: Some(BuildTarget::Hap),
            toolchain: ToolchainSettings {
                hvigorw_path: Some(wrapper.display().to_string()),
                build_backend: open_deveco_core::BuildBackend::Hvigor,
                disable_hvigor_daemon: true,
                ..Default::default()
            },
            memory: MemorySettings {
                hvigor_xmx_mb: 2048,
                daemon_xmx_mb: 3072,
                ..Default::default()
            },
            ..Default::default()
        };
        let last_call = || {
            fs::read_to_string(root.path().join("calls"))
                .unwrap()
                .lines()
                .last()
                .unwrap_or_default()
                .to_owned()
        };
        let daemon_log = || fs::read_to_string(root.path().join("daemon-log")).unwrap_or_default();
        let last_env = || {
            fs::read_to_string(root.path().join("env"))
                .unwrap()
                .lines()
                .last()
                .unwrap_or_default()
                .to_owned()
        };

        // Hvigor hashes child execArgv into the daemon identity, so a changed
        // --max-old-space-size starts a new daemon while equal values reuse it.
        assert!(runner.run_build(&req).unwrap().success);
        let call = last_call();
        assert!(call.contains("--no-daemon"), "{call}");
        assert!(call.contains("--max-old-space-size=2048"), "{call}");
        assert!(!call.contains("--Xmx") && !call.contains("-Xms"), "{call}");
        assert!(!last_env().starts_with("Xmx=2048") && !last_env().starts_with("Xmx=2560"));

        req.memory.hvigor_xmx_mb = 2560;
        assert!(runner.run_build(&req).unwrap().success);
        let call = last_call();
        assert!(call.contains("--max-old-space-size=2560"), "{call}");

        req.toolchain.disable_hvigor_daemon = false;
        assert!(runner.run_build(&req).unwrap().success);
        let call = last_call();
        assert!(call.contains("--daemon"), "{call}");
        assert!(call.contains("--max-old-space-size=3072"), "{call}");
        assert!(call.contains("--Xmx 3072"), "{call}");
        assert_eq!(last_env(), "Xmx=3072");
        assert_eq!(daemon_log(), "start 3072\n");

        assert!(runner.run_build(&req).unwrap().success);
        assert_eq!(last_env(), "Xmx=3072");
        assert_eq!(daemon_log(), "start 3072\nreuse 3072\n");

        req.memory.hvigor_xmx_mb = 3584;
        assert!(runner.run_build(&req).unwrap().success);
        assert!(
            last_call().contains("--max-old-space-size=3072"),
            "{}",
            last_call()
        );
        assert_eq!(daemon_log(), "start 3072\nreuse 3072\nreuse 3072\n");

        req.memory.daemon_xmx_mb = 4096;
        assert!(runner.run_build(&req).unwrap().success);
        let call = last_call();
        assert!(call.contains("--max-old-space-size=4096"), "{call}");
        assert!(call.contains("--Xmx 4096"), "{call}");
        assert_eq!(last_env(), "Xmx=4096");
        assert_eq!(
            daemon_log(),
            "start 3072\nreuse 3072\nreuse 3072\nrestart 3072->4096\n"
        );

        req.toolchain.disable_hvigor_daemon = true;
        assert!(runner.run_build(&req).unwrap().success);
        let call = last_call();
        assert!(call.contains("--no-daemon"), "{call}");
        assert!(call.contains("--max-old-space-size=3584"), "{call}");
        assert!(!call.contains("--Xmx"), "{call}");
        assert!(!last_env().starts_with("Xmx=3584") && !last_env().starts_with("Xmx=4096"));
    }
}
