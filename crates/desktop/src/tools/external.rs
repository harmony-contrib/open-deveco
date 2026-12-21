//! User-created tools are scoped to the workspace where they were approved.
//! Only the host reads executable paths. Project profiles carry an ID.
use open_deveco_core::{
    model::developer_tools::ExternalTool,
    plugin::{TestRequest, ToolRequest, ToolResult},
};
use open_deveco_plugin::tools::Profile;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

fn resolve(tool: &ExternalTool, workspace: &Path) -> Result<Profile, String> {
    if workspace != tool.workspace {
        return Err("The workspace no longer matches the approved project".into());
    }
    let mut program = tool
        .approved_program()
        .ok_or("An approved absolute executable path is required")?
        .to_owned();
    if tool.approved_project_program.is_some() {
        let relative = program.strip_prefix(workspace).map_err(|e| e.to_string())?;
        let root = workspace.canonicalize().map_err(|e| e.to_string())?;
        let target = program.canonicalize().map_err(|e| e.to_string())?;
        if target != root.join(relative) || !target.is_file() {
            return Err("The project program no longer matches its approved path".into());
        }
        program = target;
    }
    let expand = |value: &str| {
        value
            .replace(
                "$ProjectName$",
                &workspace.file_name().unwrap_or_default().to_string_lossy(),
            )
            .replace("$ProjectFileDir$", &workspace.to_string_lossy())
    };
    let cwd = if tool.directory.trim().is_empty() {
        workspace.to_owned()
    } else {
        let path = PathBuf::from(expand(&tool.directory));
        if !path.is_absolute() {
            return Err("Select an absolute working directory".into());
        }
        path
    };
    Ok(Profile {
        id: tool.action().id,
        title: tool.name.clone(),
        plugin: String::new(),
        contribution: String::new(),
        point: "run.task".into(),
        workspace: cwd,
        executable: program,
        args: tool.arguments.iter().map(|a| expand(a)).collect(),
        format: Default::default(),
        test_cases: false,
        test_coverage: false,
        test_debug: None,
        method: String::new(),
        params: Default::default(),
        adapter: String::new(),
        timeout_secs: 120,
    })
}

pub(super) fn run(request: ToolRequest, saved: &[ExternalTool]) -> Result<ToolResult, String> {
    if request.operation != TestRequest::Run {
        return Err("Only a manual tool launch is supported".into());
    }
    let tool = saved
        .iter()
        .find(|tool| {
            let action = tool.action();
            tool.workspace == request.workspace
                && action.id == request.id
                && action.generation == request.generation
        })
        .ok_or("The tool has changed or is unavailable in this project")?;
    let profile = resolve(tool, &request.workspace)?;
    let output = profile.run_task(|| request.cancelled.load(Ordering::Acquire))?;
    Ok(ToolResult::External {
        stdout: output.stdout,
        stderr: output.stderr,
        success: output.status.success(),
        status: output.status.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn macros_preserve_arguments_and_grants_cannot_cross_projects() {
        let dir = std::env::temp_dir().join("sample project");
        let tool = ExternalTool {
            workspace: dir.clone(),
            name: "Inspect".into(),
            program: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            arguments: vec![
                "$ProjectName$".into(),
                "$ProjectFileDir$".into(),
                "A B".into(),
            ],
            directory: "$ProjectFileDir$".into(),
            ..Default::default()
        };
        let profile = resolve(&tool, &dir).unwrap();
        assert_eq!(profile.workspace, dir);
        assert_eq!(
            profile.args,
            vec!["sample project", &*dir.to_string_lossy(), "A B"]
        );
        assert!(resolve(&tool, &dir.join("sibling")).is_err());
        let initial = tool.action();
        let changed = ExternalTool {
            program: "relative".into(),
            ..tool
        };
        assert_ne!(initial.generation, changed.action().generation);
        assert!(resolve(&changed, &dir).is_err());
    }

    #[test]
    fn project_program_is_rechecked_without_launching_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut tool = ExternalTool {
            workspace: dir.path().to_owned(),
            program: "$ProjectFileDir$/sample".into(),
            ..Default::default()
        };
        let path = dir.path().join("sample");
        assert!(resolve(&tool, dir.path()).is_err());
        tool.approved_project_program = Some(path.clone());
        assert!(resolve(&tool, dir.path()).is_err());
        std::fs::write(&path, b"fixture").unwrap();
        assert_eq!(
            resolve(&tool, dir.path()).unwrap().executable,
            path.canonicalize().unwrap()
        );
        #[cfg(unix)]
        {
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(std::env::current_exe().unwrap(), &path).unwrap();
            assert!(resolve(&tool, dir.path()).is_err());
        }
    }
}
