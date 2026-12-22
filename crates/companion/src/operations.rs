//! Explicit project operations never transport a local executable or key store.
use super::*;
use crate::build::Build;
use open_deveco_core::{HotReloadPatch, HvigorDaemon, HvigorTask, OhpmOperation, ReleasePlan};

#[derive(Serialize, serde::Deserialize)]
pub(super) enum Operation {
    Tasks(Build, Vec<(String, String)>),
    Task(Build, HvigorTask),
    Daemon(Build, HvigorDaemon),
    Restool(String, Vec<String>),
    Ohpm(String, OhpmOperation, Option<String>, Option<String>),
    Analyze(String),
    Sign(String, String),
    Release(Vec<ReleasePlan>),
    Patch(Build, String, bool),
    Applied(Build, HotReloadPatch),
}

impl Client {
    pub(super) fn project_connection(&self, root: &Path) -> CoreResult<Arc<Connection>> {
        let conn = self.connection()?;
        if root != conn.root {
            return Err(invalid("Connect the active project first"));
        }
        conn.synchronize()?;
        Ok(conn)
    }
}

pub(super) fn wire(path: &Path) -> CoreResult<&str> {
    path.to_str()
        .ok_or_else(|| invalid("Expected a UTF-8 project path"))
}

pub(super) fn endpoint_url(value: Option<&str>) -> CoreResult<Option<String>> {
    let Some(url) = value.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let uri = url
        .parse::<ureq::http::Uri>()
        .map_err(|_| invalid("Invalid registry or proxy URL"))?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || uri.query().is_some()
        || url.contains('#')
    {
        return Err(invalid("Use a registry or proxy URL without credentials"));
    }
    Ok(Some(url.to_owned()))
}

#[cfg(feature = "server")]
pub(super) fn handle(node: &Node, args: serde_json::Value) -> CoreResult<serde_json::Value> {
    use serde_json::to_value;
    let _guard = node
        .building
        .try_lock()
        .map_err(|_| failed("Another build is running"))?;
    let service = &node.services.build;
    let report = match serde_json::from_value(args).map_err(invalid)? {
        Operation::Tasks(req, modules) => {
            return to_value(service.hvigor_tasks(&req.request(node)?, &modules)?).map_err(failed);
        }
        Operation::Task(req, task) => service.run_hvigor_task(&req.request(node)?, &task)?,
        Operation::Daemon(req, cmd) => service.hvigor_daemon(&req.request(node)?, cmd)?,
        Operation::Restool(cwd, args) => {
            build::validate(&args, &[])?;
            let mut local = Vec::new();
            for arg in args {
                if let Some(rel) = arg.strip_prefix("project:/") {
                    local.push(node.resolve(rel)?.display().to_string());
                } else if Path::new(&arg).is_absolute() {
                    return Err(invalid("restool paths must be project-relative"));
                } else {
                    local.push(arg);
                }
            }
            service.run_restool(&node.resolve(&cwd)?, &local, &node.toolchain())?
        }
        Operation::Ohpm(cwd, op, reg, proxy) => service.run_ohpm_with_proxy(
            &node.resolve(&cwd)?,
            &op,
            endpoint_url(reg.as_deref())?.as_deref(),
            endpoint_url(proxy.as_deref())?.as_deref(),
        )?,
        Operation::Analyze(path) => {
            sync::package_input(&path, false)?;
            return to_value(service.analyze_package(&node.resolve(&path)?)?).map_err(failed);
        }
        Operation::Sign(product, path) => {
            sync::package_input(&path, true)?;
            let mut artifact = service.sign_hap(&node.root, &product, &node.resolve(&path)?)?;
            artifact.output_path = relative(&node.root, &artifact.output_path)?.into();
            return to_value(artifact).map_err(failed);
        }
        Operation::Release(mut plans) => {
            for module in plans.iter_mut().flat_map(|p| &mut p.modules) {
                module.directory = node.resolve(wire(&module.directory)?)?;
            }
            let mut archives = service.release(&node.root, &node.toolchain(), &plans)?;
            for output in &mut archives {
                output.directory = relative(&node.root, &output.directory)?.into();
            }
            return to_value(archives).map_err(failed);
        }
        Operation::Patch(req, installed, allow_unchanged) => {
            let req = req.request(node)?;
            let installed = node.resolve(&installed)?;
            let mut patch = if allow_unchanged {
                service.build_update(&req, &installed)?
            } else {
                Some(service.build_patch(&req, &installed)?)
            };
            if let Some(patch) = &mut patch {
                patch.package = relative(&node.root, &patch.package)?.into();
            }
            return to_value(patch).map_err(failed);
        }
        Operation::Applied(req, mut patch) => {
            patch.package = node.resolve(wire(&patch.package)?)?;
            service.patch_applied(&req.request(node)?, &patch)?;
            return Ok(serde_json::Value::Null);
        }
    };
    build::wire_report(node, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_credentials_are_not_forwarded() {
        assert!(endpoint_url(Some("https://secret@example.test")).is_err());
        assert!(endpoint_url(Some("https://example.test/?key=secret")).is_err());
        assert!(endpoint_url(Some("https://example.test/registry")).is_ok());
    }
}
