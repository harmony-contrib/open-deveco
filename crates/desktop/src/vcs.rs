//! Route one explicit UI request to a granted Wasm reader or to Git. Guest
//! data is never treated as shell arguments, approval or a replacement action.
use open_deveco_core::{
    ProjectService,
    plugin::{
        PluginService,
        vcs::{self, Operation, Request, Response},
    },
};
use open_deveco_plugin::PluginHost;
use std::path::Path;

pub(super) fn execute(
    host: &PluginHost,
    project: &dyn ProjectService,
    workspace: &Path,
    mut request: Request,
) -> Result<Response, String> {
    if request.git.is_some() {
        return Err("VCS read snapshots can only be supplied by the host".into());
    }
    let generation = request.generation;
    let current = || host.workspace_matches(workspace, generation);
    if !current() {
        return Err("VCS workspace changed".into());
    }
    if request
        .operation
        .path()
        .is_some_and(|path| !vcs::valid_path(path))
    {
        return Err("Invalid VCS path".into());
    }
    if !request.provider.is_empty() {
        let catalog = host.catalog();
        let provider = vcs::providers(&catalog)
            .into_iter()
            .find(|provider| provider.id == request.provider)
            .ok_or("VCS provider unavailable")?;
        if !provider.supports(request.operation.name()) {
            return Err("VCS operation unavailable".into());
        }
        // The plugin can decline a preview or supply its own read model. On
        // confirmation, never re-enter guest code with the trusted snapshot.
        if request.confirmation.is_none() {
            if provider.git && !request.operation.writes() {
                if !current() {
                    return Err("VCS permission changed".into());
                }
                let snapshot = project
                    .git_vcs(workspace, &request)
                    .map_err(|e| e.to_string())?;
                if !current() {
                    return Err("VCS permission changed".into());
                }
                validate(&request.operation, &snapshot)?;
                request.git = Some(snapshot);
            }
            let output = host.invoke(open_deveco_core::plugin::Request {
                generation: request.generation,
                kind: "extension".into(),
                command: provider.id,
                data: serde_json::json!({"point":vcs::POINT,"input":request}),
                ..Default::default()
            })?;
            if !current() {
                return Err("VCS permission changed".into());
            }
            let response = serde_json::from_value(output.data).map_err(|e| e.to_string())?;
            if !matches!(response, Response::DelegateGit) {
                validate(&request.operation, &response)?;
                return Ok(response);
            }
            // The guest delegated after receiving its read result. Do not
            // query again: the UI and guest must see the same revision.
            if let Some(snapshot) = request.git.take() {
                return Ok(snapshot);
            }
        }
    }
    if !current() {
        return Err("VCS workspace changed".into());
    }
    project
        .git_vcs(workspace, &request)
        .map_err(|e| e.to_string())
}

fn validate(operation: &Operation, response: &Response) -> Result<(), String> {
    let label = |text: &str| text.len() <= 512 && !text.chars().any(char::is_control);
    let valid = match (operation, response) {
        (Operation::Status, Response::Status { branch, changes }) => {
            label(branch)
                && changes.len() <= 4096
                && changes.iter().all(|change| {
                    vcs::valid_path(&change.path)
                        && change.previous.as_deref().is_none_or(vcs::valid_path)
                        && change.message.len() <= 4096
                })
        }
        (Operation::Diff { .. }, Response::Diff { patch }) => patch.len() <= 1024 * 1024,
        (Operation::Blame { .. }, Response::Blame { lines }) => {
            lines.len() <= 4096
                && lines.iter().enumerate().all(|(i, line)| {
                    line.line as usize == i + 1
                        && label(&line.commit)
                        && label(&line.author)
                        && line.summary.len() <= 8192
                        && line.text.len() <= 1024 * 1024
                        && line.previous.as_deref().is_none_or(&label)
                        && line.previous_path.as_deref().is_none_or(vcs::valid_path)
                        && (line.filename.is_empty() || vcs::valid_path(&line.filename))
                })
        }
        (Operation::History { .. }, Response::History { commits }) => {
            commits.len() <= 100
                && commits.iter().all(|c| {
                    label(&c.id) && label(&c.author) && label(&c.date) && c.message.len() <= 8192
                })
        }
        (Operation::Branches, Response::Branches { current, names }) => {
            label(current) && names.len() <= 4096 && names.iter().all(|name| label(name))
        }
        (Operation::Conflict { .. }, Response::Conflict { base, ours, theirs }) => {
            [base, ours, theirs]
                .iter()
                .all(|text| text.as_ref().is_none_or(|t| t.len() <= 1024 * 1024))
        }
        _ => false,
    };
    if !valid {
        return Err("VCS provider returned an unexpected or invalid response".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "build the demo-tools WebAssembly component using scripts/test-plugin.sh"]
    fn vcs_guest_reads_a_real_repository_and_loses_access_when_disabled() {
        let profile = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(root.join("edited.txt"), "new").unwrap();
        let host = PluginHost::open(profile.path().to_owned()).unwrap();
        let id = host
            .install(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/demo-tools"),
            )
            .unwrap();
        host.set_workspace(Some(root));
        host.set_enabled(&id, true).unwrap();
        let project =
            open_deveco_project::ProjectManager::with_db_path(profile.path().join("test.db"));
        let request = Request {
            provider: format!("{id}.review"),
            generation: host.catalog().generation,
            operation: Operation::Status,
            git: None,
            confirmation: None,
        };
        let Response::Status { branch, changes } =
            execute(&host, &project, root, request.clone()).unwrap()
        else {
            panic!()
        };
        assert_eq!(branch, "Demo · main");
        assert_eq!(changes[0].path, "edited.txt");
        let mut forged = request.clone();
        forged.git = Some(Response::DelegateGit);
        assert!(execute(&host, &project, root, forged).is_err());
        let mut stage = request.clone();
        stage.operation = Operation::Stage {
            path: "edited.txt".into(),
        };
        assert!(execute(&host, &project, root, stage).is_err());
        host.set_enabled(&id, false).unwrap();
        assert!(execute(&host, &project, root, request).is_err());
    }

    #[test]
    fn rejects_misleading_mutation_receipts_and_foreign_paths() {
        let mut status = Response::Status {
            branch: "main".into(),
            changes: vec![open_deveco_core::plugin::VcsChange {
                path: "../private".into(),
                status: open_deveco_core::plugin::ChangeKind::Modified,
                previous: None,
                staged: false,
                message: String::new(),
            }],
        };
        assert!(validate(&Operation::Status, &status).is_err());
        if let Response::Status { changes, .. } = &mut status {
            changes[0].path = "a.txt".into();
        }
        assert!(validate(&Operation::Status, &status).is_ok());
        assert!(
            validate(
                &Operation::Stage {
                    path: "a.txt".into()
                },
                &status
            )
            .is_err()
        );
        assert!(
            validate(
                &Operation::Status,
                &Response::Applied {
                    summary: String::new()
                }
            )
            .is_err()
        );
    }
}
