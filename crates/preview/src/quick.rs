//! SDK Fast Preview. The bytecode is produced by the SDK's compiler and
//! applied to the live view identified by the inspector, never to the host.
use crate::{
    project::Project,
    protocol::{command, invalid},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{PreviewDeviceProfile, PreviewRequest};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, SystemTime},
};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

type Inputs = BTreeMap<PathBuf, (u64, SystemTime)>;
#[derive(Debug)]
pub(super) struct Artifact {
    pub project: Project,
    page: Option<(String, Inputs)>,
}
impl Artifact {
    pub fn capture(project: Project, request: &PreviewRequest) -> Self {
        let page = source(&project, request).ok();
        Self { project, page }
    }
}
fn source(project: &Project, req: &PreviewRequest) -> io::Result<(String, Inputs)> {
    let stage = project
        .stage
        .as_ref()
        .filter(|s| !s.card && req.target.component.is_none())
        .ok_or_else(|| invalid("not a Stage page"))?;
    let entry = req.entry_file.canonicalize()?;
    let relative = entry.strip_prefix(&project.root).map_err(invalid)?;
    let cache = stage
        .cache(&project.module)
        .join(relative)
        .with_extension("ts");
    if !cache.canonicalize()?.starts_with(&project.module) || cache.metadata()?.len() > 1024 * 1024
    {
        return Err(invalid("unexpected preview cache"));
    }
    let mut inputs = Inputs::default();
    for file in walkdir::WalkDir::new(&project.root)
        .into_iter()
        .filter_entry(|e| {
            !e.file_type().is_dir()
                || e.depth() == 0
                || !matches!(
                    e.file_name().to_str(),
                    Some(
                        ".preview"
                            | ".git"
                            | ".test"
                            | ".idea"
                            | ".hvigor"
                            | ".cxx"
                            | "build"
                            | "target"
                            | "node_modules"
                            | "oh_modules"
                    )
                )
        })
    {
        let file = file.map_err(invalid)?;
        if file.file_type().is_file()
            && file.path() != entry
            && (matches!(
                file.path().extension().and_then(|s| s.to_str()),
                Some("ts" | "ets" | "js" | "mjs" | "json" | "json5" | "css" | "hml" | "so")
            ) || file
                .path()
                .components()
                .any(|p| p.as_os_str() == "resources"))
        {
            let m = file.metadata().map_err(invalid)?;
            inputs.insert(file.into_path(), (m.len(), m.modified()?));
        }
    }
    Ok((fs::read_to_string(cache)?, inputs))
}

pub(super) fn switches_fold(before: &PreviewDeviceProfile, after: &PreviewDeviceProfile) -> bool {
    use open_deveco_core::PreviewDevice::{Folded, Unfolded};
    matches!(
        (before.device, after.device),
        (Folded, Unfolded) | (Unfolded, Folded)
    )
}

pub(super) fn settings(before: &PreviewDeviceProfile, after: &PreviewDeviceProfile) -> Vec<u8> {
    let mut out = vec![];
    if before.dark != after.dark {
        out.extend(command(
            "ColorMode",
            "set",
            json!({"ColorMode":if after.dark{"dark"}else{"light"}}),
        ));
    }
    if before.landscape != after.landscape {
        out.extend(command(
            "Orientation",
            "set",
            json!({"Orientation":if after.landscape{"landscape"}else{"portrait"}}),
        ));
    }
    if switches_fold(before, after) {
        out.extend(command(
            "FoldStatus", "set",
            json!({
                "FoldStatus": if after.device == open_deveco_core::PreviewDevice::Folded { "fold" } else { "unfold" },
                "width": after.width,
                "height": after.height
            }),
        ));
    }
    if before.locale != after.locale {
        out.extend(command("Language", "set", json!({"Language":after.locale})));
    }
    out
}

fn collect(tree: &Value, scale: u16, nodes: &mut Vec<Value>) {
    if let (Some(id), Some(view), Some(line)) = (
        tree["$ID"].as_i64(),
        tree["$viewID"].as_str().and_then(|s| s.parse::<u64>().ok()),
        tree["$debugLine"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok()),
    ) {
        let font = tree["$attrs"]["fontSize"]
            .as_str()
            .and_then(|v| v.strip_suffix("fp"))
            .and_then(|n| n.parse::<f64>().ok())
            .map(|n| n * 100. / f64::from(scale));
        nodes.push(
            json!({"id":id,"name":tree["$type"],"view":view,"line":line["$line"],"baseFont":font}),
        );
    }
    if let Some(children) = tree["$children"].as_array() {
        for child in children {
            collect(child, scale, nodes);
        }
    }
}

#[cfg(unix)]
fn group(cmd: &mut Command) {
    cmd.process_group(0);
}
#[cfg(not(unix))]
fn group(_: &mut Command) {}
async fn execute(mut cmd: Command, data: Option<Vec<u8>>) -> io::Result<Vec<u8>> {
    group(&mut cmd);
    let mut child = cmd
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let out = timeout(Duration::from_secs(10), async move {
        if let Some(data) = data {
            child.stdin.take().unwrap().write_all(&data).await?;
        }
        child.wait_with_output().await
    })
    .await??;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        return Err(invalid(
            message
                .lines()
                .find(|s| s.starts_with("Error:"))
                .unwrap_or("SDK preview compiler failed"),
        ));
    }
    Ok(out.stdout)
}

fn tools(project: &Project, req: &PreviewRequest) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    let loader = project
        .engine
        .ancestors()
        .map(|p| p.join("ets/build-tools/ets-loader"))
        .find(|p| p.join("node_modules/typescript").is_dir())
        .ok_or_else(|| invalid("missing SDK ets-loader"))?;
    let exe = if cfg!(windows) { "node.exe" } else { "node" };
    let node = req
        .toolchain
        .node_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .map(|p| if p.is_dir() { p.join(exe) } else { p })
        .or_else(|| {
            loader
                .ancestors()
                .map(|p| p.join("tools/node/bin").join(exe))
                .find(|p| p.is_file())
        })
        .unwrap_or_else(|| exe.into());
    let compiler = if cfg!(target_os = "macos") {
        "build-mac/bin/es2abc"
    } else if cfg!(windows) {
        "build-win/bin/es2abc.exe"
    } else {
        "build/bin/es2abc"
    };
    Ok((
        node,
        loader.join("node_modules/typescript"),
        loader.join("bin/ark").join(compiler),
    ))
}

pub(super) async fn patch(
    before: &Artifact,
    after: &Artifact,
    tree: &Value,
    req: &PreviewRequest,
    scale: u16,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(((prev, old), (current, new))) = before.page.as_ref().zip(after.page.as_ref()) else {
        return Err(invalid("no supported Stage page cache"));
    };
    if old != new {
        return Err(invalid("resources, imports or project settings changed"));
    }
    let mut nodes = vec![];
    collect(tree, scale, &mut nodes);
    let (node, ts, abc) = tools(&after.project, req)?;
    let mut cmd = Command::new(node);
    cmd.arg("-e").arg(include_str!("quick.cjs")).arg(ts);
    let percent = req.target.profile.font_scale;
    let input = json!({"before":prev,"after":current,"nodes":nodes,"resize":scale!=percent,"percent":percent,"live":!std::ptr::eq(before,after)});
    let results: Vec<Value> = serde_json::from_slice(
        &execute(cmd, Some(serde_json::to_vec(&input).map_err(invalid)?)).await?,
    )
    .map_err(invalid)?;
    if results.len() > 32 {
        return Err(invalid("too many component updates"));
    }
    let mut output = vec![];
    for component in results {
        let script = component["script"]
            .as_str()
            .ok_or_else(|| invalid("missing generated script"))?;
        if script.len() > if cfg!(windows) { 16000 } else { 90000 } {
            return Err(invalid("component exceeds the SDK command limit"));
        }
        let mut cmd = Command::new(&abc);
        cmd.arg("--base64Input")
            .arg(STANDARD.encode(script))
            .arg("--base64Output");
        let data = execute(cmd, None).await?;
        let code = std::str::from_utf8(&data).map_err(invalid)?.trim();
        if !code.starts_with("UEFOREE") {
            return Err(invalid("invalid preview bytecode"));
        }
        output.push(command("MemoryRefresh","set",json!({"id":component["id"],"viewID":component["viewID"],"type":"UpdateComponent","jsCode":code})));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fold_command_carries_the_new_physical_viewport() {
        use open_deveco_core::PreviewDevice::{Folded, Unfolded};
        let folded = PreviewDeviceProfile::new(Folded);
        let unfolded = PreviewDeviceProfile::new(Unfolded);
        for (before, after, state) in [(&folded, &unfolded, "unfold"), (&unfolded, &folded, "fold")]
        {
            let message = settings(before, after);
            let payload: Value =
                serde_json::from_slice(message.strip_suffix(&[0]).unwrap()).unwrap();
            assert_eq!(payload["command"], "FoldStatus");
            assert_eq!(
                payload["args"],
                json!({"FoldStatus":state,"width":after.width,"height":after.height})
            );
        }
        assert!(!switches_fold(&PreviewDeviceProfile::default(), &folded));
    }

    #[test]
    fn dynamic_properties_never_change_screen_density() {
        let from = PreviewDeviceProfile::default();
        let mut to = from.clone();
        to.font_scale = 175;
        assert!(settings(&from, &to).is_empty());
        to.dark = true;
        to.landscape = true;
        let frames = settings(&from, &to);
        let commands: Vec<Value> = frames
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_slice(s).unwrap())
            .collect();
        assert_eq!(commands[0]["args"]["ColorMode"], "dark");
        assert_eq!(commands[1]["args"]["Orientation"], "landscape");
        assert_eq!(to.dpi, from.dpi);
    }
    #[test]
    fn inspect_maps_live_ids_and_unscaled_dimensions() {
        let mut nodes = vec![];
        collect(
            &json!({"$children":[{"$ID":7,"$viewID":"3","$type":"Text","$debugLine":"{\"$line\":\"A.ets(2:3)\"}","$attrs":{"fontSize":"24.00fp"}}]}),
            150,
            &mut nodes,
        );
        assert_eq!(nodes[0]["view"], 3);
        assert_eq!(nodes[0]["baseFont"], 16.);
    }
}
