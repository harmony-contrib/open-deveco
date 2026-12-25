//! Translate IDE data into bounded, project-relative MCP results.
use crate::{bridge::Bridge, files, protocol::Backend};
use open_deveco_core::*;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) struct Workspace {
    pub services: AppServices,
    pub project: ProjectInfo,
    pub dir: cap_std::fs::Dir,
    pub bridge: Arc<Bridge>,
    pub logs: Mutex<Vec<String>>,
}
pub(super) fn err(e: CoreError) -> String {
    e.to_string()
}

pub(crate) fn relative_path(root: &Path, file: &Path) -> Option<String> {
    let path = file
        .strip_prefix(root)
        .ok()?
        .to_str()?
        .replace(std::path::MAIN_SEPARATOR, "/");
    files::allowed(&path).then_some(path)
}

pub(crate) fn open_file_paths(root: &Path, view: mcp::View) -> Value {
    let mut seen = std::collections::HashSet::new();
    let mut files = Vec::new();
    for path in &view.editors {
        if let Some(rel) = relative_path(root, path)
            && seen.insert(rel.clone())
        {
            files.push(rel);
        }
    }
    let active = view.active.and_then(|f| relative_path(root, &f));
    if let Some(active_path) = &active
        && seen.insert(active_path.clone())
    {
        files.push(active_path.clone());
    }
    json!({"files": files, "active": active})
}

impl Workspace {
    pub fn new(
        services: AppServices,
        project: ProjectInfo,
        bridge: Arc<Bridge>,
    ) -> Result<Self, String> {
        let dir = files::open(&project.root)?;
        Ok(Self {
            dir,
            services,
            project,
            bridge,
            logs: Mutex::default(),
        })
    }

    fn relative(&self, file: &Path) -> Option<String> {
        relative_path(&self.project.root, file)
    }

    fn modules(&self) -> Value {
        let p = &self.project;
        let modules=p.modules.iter().map(|m|{
            let targets=m.targets.iter().map(|t|json!({"name":t.name,"applyToProducts":t.apply_to_products})).collect::<Vec<_>>();
            json!({"name":m.name,"path":self.relative(&m.root),"kind":format!("{:?}",m.kind),"abilities":m.abilities,"targets":targets})
        }).collect::<Vec<_>>();
        let products=p.products.iter().map(|product|json!({"name":product.name,"runtimeOS":product.runtime_os,"compatibleSdk":product.compatible_sdk_version})).collect::<Vec<_>>();
        json!({"name":p.name,"bundle":p.bundle_name,"modules":modules,"products":products,"buildModes":p.build_modes})
    }

    fn dependencies(&self) -> Result<Value, String> {
        let mut deps = Vec::new();
        for folder in std::iter::once(String::new()).chain(
            self.project
                .modules
                .iter()
                .filter_map(|m| self.relative(&m.root))
                .map(|f| format!("{f}/")),
        ) {
            for file in ["oh-package.json5", "oh-package-lock.json5"] {
                let path = format!("{folder}{file}");
                if !self.dir.try_exists(&path).map_err(|e| e.to_string())? {
                    continue;
                }
                let mut doc: Value = json5::from_str(&files::read(&self.dir, &path)?)
                    .map_err(|_| format!("Invalid package manifest: {path}"))?;
                let mut package = json!({"path":path});
                for group in [
                    "dependencies",
                    "devDependencies",
                    "dynamicDependencies",
                    "peerDependencies",
                    "specifiers",
                ] {
                    if doc[group].is_object() {
                        package[group] = doc[group].take()
                    }
                }
                if let Some(nodes) = doc["packages"].as_object() {
                    for (id, v) in nodes {
                        package["packages"][id] = json!({"name":v["name"],"version":v["version"],"dependencies":v["dependencies"]});
                    }
                }
                deps.push(package);
            }
        }
        Ok(json!({"dependencies":deps}))
    }

    pub fn profiles(&self, view: &mut mcp::View) -> Result<RunConfigurations, String> {
        let profiles = if let Some(profiles) = view.profiles.take() {
            profiles
        } else if let Some(profiles) = self
            .services
            .project
            .load_run_configurations(&self.project.root)
            .map_err(err)?
        {
            profiles
        } else {
            let product = self
                .project
                .products
                .first()
                .map_or("default", |p| p.name.as_str());
            let mut items: Vec<_> = self
                .project
                .modules
                .iter()
                .map(|m| RunConfiguration {
                    name: m.name.clone(),
                    module_name: m.name.clone(),
                    product_name: product.into(),
                    target_name: m
                        .targets
                        .iter()
                        .find(|t| t.applies_to(product))
                        .map_or("default", |t| t.name.as_str())
                        .to_owned(),
                    ability_name: m
                        .abilities
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "EntryAbility".into()),
                    ..Default::default()
                })
                .collect();
            if items.is_empty() {
                items.push(RunConfiguration::default())
            }
            RunConfigurations {
                items,
                active: self
                    .project
                    .modules
                    .iter()
                    .position(|m| m.kind == ModuleKind::Entry)
                    .unwrap_or(0),
            }
        };
        profiles.validate().map_err(err)?;
        Ok(profiles)
    }

    fn analyse(&self, name: &str, path: &str, args: &Value) -> Result<Value, String> {
        let text = files::read(&self.dir, path)?;
        let file = self.project.root.join(path);
        let lsp = &self.services.lsp;
        if name == "get_file_problems" {
            let mut problems = lsp.lint_document(&file, &text).map_err(err)?;
            for item in self.bridge.snapshot()?.diagnostics {
                if item.file == file && !problems.contains(&item) {
                    problems.push(item)
                }
            }
            let problems=problems.iter().filter(|d|d.file==file||d.file==Path::new(path)).take(250).map(|d|json!({
                "path":path,"line":d.line,"column":d.column,"message":d.message,"severity":format!("{:?}",d.severity),"code":d.code
            })).collect::<Vec<_>>();
            return Ok(json!({"problems":problems}));
        }
        let pos = TextPosition {
            line: args["line"].as_u64().unwrap() as u32,
            column: args["column"].as_u64().unwrap() as u32,
        };
        TextRange::byte_ranges(
            &text,
            [TextRange {
                start: pos,
                end: pos,
            }],
        )
        .map_err(err)?;
        let location = |loc: LocationLink| {
            self.relative(&loc.file).map(|file|json!({"path":file,"line":loc.range.start.line,"column":loc.range.start.column}))
        };
        let hover = lsp
            .hover(&file, &text, pos)
            .map_err(err)?
            .map(|h| h.contents);
        let definition = lsp
            .goto_definition(&file, &text, pos)
            .map_err(err)?
            .and_then(location);
        let refs = lsp
            .references(&file, &text, pos, true)
            .map_err(err)?
            .into_iter()
            .filter_map(location)
            .take(250)
            .collect::<Vec<_>>();
        Ok(json!({"hover":hover,"definition":definition,"references":refs}))
    }

    pub(super) fn active(&self, cancel: &AtomicBool) -> Result<(), String> {
        if self.bridge.stopped.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
            return Err("Request cancelled".into());
        }
        Ok(())
    }
}

impl Backend for Workspace {
    fn invoke(&self, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Value, String> {
        self.active(cancel)?;
        let path = args["path"].as_str().unwrap_or("");
        match name {
            "get_project_modules" => Ok(self.modules()),
            "get_project_dependencies" => self.dependencies(),
            "list_directory_tree"
            | "find_files_by_glob"
            | "find_files_by_name_keyword"
            | "search_text"
            | "search_regex" => self.search(name, args, cancel),
            "get_all_open_file_paths" => {
                Ok(open_file_paths(&self.project.root, self.bridge.snapshot()?))
            }
            "get_file_text_by_path" | "read_file" => Ok(json!({"text":self.document(path)?})),
            "get_editor_text" => Ok(json!({"text":self.buffer(path,None,cancel)?})),
            "delete_file" => self.remove_or_move(path, None, cancel),
            "rename_file" => self.remove_or_move(
                path,
                Some(args["newPath"].as_str().ok_or("Missing destination")?),
                cancel,
            ),
            "get_project_problems" => {
                let problems = self.bridge.snapshot()?.diagnostics.into_iter().filter_map(|d| {
                    let file = self.relative(&d.file)?;
                    Some(json!({"path":file,"line":d.line,"column":d.column,"message":d.message,"severity":format!("{:?}",d.severity),"code":d.code}))
                }).take(500).collect::<Vec<_>>();
                Ok(json!({"problems":problems}))
            }
            "git_status" | "git_diff" => {
                use open_deveco_core::plugin::vcs::{Operation, Request, Response};
                let operation = if name == "git_status" {
                    Operation::Status
                } else {
                    files::read(&self.dir, path)?;
                    Operation::Diff {
                        path: path.into(),
                        staged: args["staged"].as_bool().unwrap_or(false),
                    }
                };
                let request = Request {
                    provider: String::new(),
                    generation: 0,
                    operation,
                    git: None,
                    confirmation: None,
                };
                match self
                    .services
                    .project
                    .git_vcs(&self.project.root, &request)
                    .map_err(err)?
                {
                    Response::Status { branch, changes } => {
                        let changes=changes.into_iter().filter(|c|files::allowed(&c.path) && c.previous.as_ref().is_none_or(|p|files::allowed(p)))
                            .map(|c|json!({"path":c.path,"staged":c.staged,"status":format!("{:?}",c.status)})).collect::<Vec<_>>();
                        Ok(json!({"branch":branch,"changes":changes}))
                    }
                    Response::Diff { patch } => Ok(json!({"patch":patch})),
                    _ => Err("Unexpected Git result".into()),
                }
            }
            "preview_document" => {
                let source = files::read(&self.dir, path)?;
                let tools = self
                    .services
                    .project
                    .load_toolchain_settings()
                    .map_err(err)?;
                let snapshot = self
                    .services
                    .preview
                    .render_snapshot(&self.project.root.join(path), Some(&source), &tools)
                    .map_err(err)?;
                let nodes = snapshot
                    .nodes
                    .iter()
                    .take(500)
                    .map(|n| json!({"kind":n.kind,"depth":n.depth,"label":n.label}))
                    .collect::<Vec<_>>();
                Ok(
                    json!({"component": snapshot.component_name, "nodes": nodes, "state": format!("{:?}",self.services.preview.state())}),
                )
            }
            "get_debug_state" => {
                let Some(id) = self.bridge.snapshot()?.debug_session else {
                    return Ok(json!({"status":"inactive","frames":[]}));
                };
                let state = self
                    .services
                    .dap
                    .snapshot(&id)
                    .ok_or("Debug session has ended")?;
                let frames=state.frames.iter().take(128).filter_map(|frame|{
                    let path = self.relative(frame.file.as_deref()?)?;
                    Some(json!({"name":frame.name, "path":path,"line":frame.line,"column":frame.column}))
                }).collect::<Vec<_>>();
                Ok(json!({"status":state.status,"frames":frames}))
            }
            "create_new_file" | "replace_text_in_file" | "rename_symbol" | "format_file" => {
                self.publish(path, args, name == "create_new_file", cancel)
            }
            "get_file_problems" | "get_symbol_info" => self.analyse(name, path, args),
            "get_run_configurations" => {
                let profiles = self.profiles(&mut self.bridge.snapshot()?)?;
                let items=profiles.items.iter().map(|c|json!({"name":c.name,"module":c.module_name,"target":c.target_name,"product":c.product_name,"mode":c.build_mode.as_str()})).collect::<Vec<_>>();
                Ok(json!({"configurations":items,"active":profiles.items[profiles.active].name}))
            }
            "get_build_log" => {
                let mut lines = self.logs.lock().unwrap().clone();
                if lines.is_empty() {
                    lines = self.bridge.snapshot()?.build_log;
                }
                Ok(json!({"lines":lines}))
            }
            "list_devices" => {
                let devices=self.services.device.list_devices().map_err(err)?.iter().map(|d|json!({"id":d.id,"name":d.name,"state":format!("{:?}",d.state),"emulator":d.is_emulator})).collect::<Vec<_>>();
                Ok(json!({"devices":devices}))
            }
            "execute_terminal_command" => self.terminal(args["command"].as_str().unwrap(), cancel),
            "build_project"
            | "execute_run_configuration"
            | "run_tests"
            | "get_hilog"
            | "get_ui_inspector" => self.execute(name, args, cancel),
            _ => Err("Unsupported tool".into()),
        }
    }
}
