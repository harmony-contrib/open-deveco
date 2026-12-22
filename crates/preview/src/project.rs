//! Build the preview variant of one Stage module or liteWearable application.
use crate::protocol::{command, device, invalid};
use open_deveco_core::{PreviewDevice, PreviewDeviceProfile, PreviewRequest};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};
use tokio::process::Command;

#[derive(Debug)]
pub(super) struct Project {
    pub root: PathBuf,
    pub engine: PathBuf,
    pub(super) module: PathBuf,
    pub(super) name: String,
    route: String,
    js: PathBuf,
    pub(super) stage: Option<Stage>,
}

#[derive(Debug)]
pub(super) struct Stage {
    pub(super) card: bool,
    pub(super) bundle: String,
    pub(super) res: PathBuf,
    loader: PathBuf,
    pages: String,
    pub(super) target: String,
    pub(super) product: String,
}

impl Stage {
    pub(super) fn cache(&self, module: &Path) -> PathBuf {
        module
            .join(".preview")
            .join(&self.product)
            .join("cache")
            .join(&self.target)
            .join(format!("{}@PreviewArkTS/esmodule/debug", self.target))
    }
}

fn read_config(path: &Path) -> io::Result<Value> {
    let data = fs::read_to_string(path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    json5::from_str(&data).map_err(invalid)
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['.', '-'])
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}
fn setting(s: Option<&str>) -> Option<&Path> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(Path::new)
}

fn route(entry: &Path, base: &Path) -> io::Result<String> {
    let relative = entry
        .strip_prefix(base)
        .map_err(|_| invalid("page outside preview source root"))?;
    let route = relative
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/");
    if !route.split('/').all(valid_name) {
        return Err(invalid("invalid preview page path"));
    }
    Ok(route)
}

// Match the manifest path rather than classifying ordinary components ending in Card.
fn is_form(module: &Path, info: &Value, route: &str) -> bool {
    let src = format!("ets/{route}.ets");
    info["extensionAbilities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["type"] == "form")
        .flat_map(|a| a["metadata"].as_array().into_iter().flatten())
        .filter(|m| m["name"] == "ohos.extension.form")
        .filter_map(|m| m["resource"].as_str()?.strip_prefix("$profile:"))
        .filter(|s| valid_name(s))
        .filter_map(|file| {
            read_config(
                &module
                    .join("src/main/resources/base/profile")
                    .join(format!("{file}.json")),
            )
            .ok()
        })
        .any(|config| {
            config["forms"].as_array().is_some_and(|forms| {
                forms.iter().any(|form| {
                    form["src"]
                        .as_str()
                        .is_some_and(|v| v.trim_start_matches("./") == src)
                })
            })
        })
}

// Studio writes a watch-mode configuration with a fixed previewPagePath
// and a serialized router table. Hvigor gives it precedence over -p even
// when building a different page. Isolate only that generated cache during
// PreviewBuild and restore it without overwriting a newer Studio session.
pub(super) struct WatchConfig {
    original: PathBuf,
    saved: PathBuf,
}
impl Drop for WatchConfig {
    fn drop(&mut self) {
        if let Err(e) = fs::hard_link(&self.saved, &self.original) {
            log::warn!(
                "Preserved previous SDK preview config at {}: {e}",
                self.saved.display()
            );
        } else if let Err(e) = fs::remove_file(&self.saved) {
            log::warn!("Failed to remove SDK preview config backup: {e}");
        }
    }
}

impl Project {
    pub fn isolate_watch_config(&self) -> io::Result<Option<WatchConfig>> {
        let original = self.module.join(".preview/config/buildConfig.json");
        if self.lite() || !original.try_exists()? {
            return Ok(None);
        }
        if original.canonicalize()? != original {
            return Err(invalid("unexpected SDK preview config symlink"));
        }
        let data = read_config(&original)?;
        if data["previewPagePath"].as_str().is_none() {
            return Ok(None);
        }
        let mut random = [0; 8];
        getrandom::fill(&mut random).map_err(invalid)?;
        let saved =
            original.with_file_name(format!("studio-{:016x}.json", u64::from_ne_bytes(random)));
        fs::rename(&original, &saved)?;
        Ok(Some(WatchConfig { original, saved }))
    }

    pub fn resolve(req: &PreviewRequest, engine: PathBuf) -> io::Result<Self> {
        let root = req.root.canonicalize()?;
        let entry = req.entry_file.canonicalize()?;
        if !entry.starts_with(&root) || !entry.is_file() {
            return Err(invalid("preview entry outside project"));
        }
        if matches!(
            engine.file_stem().and_then(|s| s.to_str()),
            Some("Simulator" | "lite_previewer")
        ) {
            let module = entry
                .ancestors()
                .take_while(|p| p.starts_with(&root))
                .find(|p| p.join("app.js").is_file() && p.join("manifest.json").is_file())
                .ok_or_else(|| invalid("liteWearable requires app.js and manifest.json"))?
                .to_owned();
            let data = read_config(&module.join("manifest.json"))?;
            let name = data["appID"]
                .as_str()
                .filter(|s| valid_name(s))
                .ok_or_else(|| invalid("invalid lite appID"))?
                .to_owned();
            let route = route(&entry, &module)?;
            let js = module.join(".preview/bundle");
            return Ok(Self {
                root,
                module,
                engine,
                name,
                route,
                js,
                stage: None,
            });
        }
        let module = entry
            .ancestors()
            .take_while(|p| p.starts_with(&root))
            .find(|p| p.join("src/main/module.json5").is_file())
            .ok_or_else(|| invalid("preview requires a module with src/main/module.json5"))?
            .to_owned();
        let manifest = read_config(&module.join("src/main/module.json5"))?;
        let info = &manifest["module"];
        let name = info["name"]
            .as_str()
            .filter(|n| valid_name(n))
            .ok_or_else(|| invalid("invalid module name"))?
            .to_owned();
        let config = read_config(&root.join("build-profile.json5"))?;
        let module_config = config["modules"].as_array().and_then(|list| {
            list.iter().find(|item| {
                item["name"] == name
                    || item["srcPath"]
                        .as_str()
                        .is_some_and(|src| root.join(src) == module)
            })
        });
        let requested = &req.variant;
        let products = &config["app"]["products"];
        let targets = module_config.and_then(|m| m["targets"].as_array());
        let selection = requested.targets.get(&name);
        let target_config = targets.and_then(|items| {
            items.iter().find(|item| {
                selection.is_none_or(|t| item["name"] == t.as_str())
                    && (requested.product.is_empty()
                        || item["applyToProducts"].as_array().is_none_or(|list| {
                            list.is_empty() || list.iter().any(|p| p == requested.product.as_str())
                        }))
            })
        });
        if target_config.is_none() && targets.is_some_and(|items| !items.is_empty()) {
            return Err(invalid(format!(
                "no matching preview target in module {name} for product {}",
                requested.product
            )));
        }
        let target = target_config
            .and_then(|m| m["name"].as_str())
            .or_else(|| selection.map(String::as_str))
            .unwrap_or("default")
            .to_owned();
        let product = if requested.product.is_empty() {
            target_config
                .and_then(|m| m["applyToProducts"][0].as_str())
                .or_else(|| products[0]["name"].as_str())
                .unwrap_or("default")
                .to_owned()
        } else {
            if products.as_array().is_some_and(|items| {
                !items.is_empty() && !items.iter().any(|p| p["name"] == requested.product)
            }) {
                return Err(invalid("unknown preview product"));
            }
            requested.product.clone()
        };
        if !valid_name(&target) || !valid_name(&product) {
            return Err(invalid("invalid preview target"));
        }
        let app = read_config(&root.join("AppScope/app.json5"))?;
        let bundle = products
            .as_array()
            .and_then(|list| list.iter().find(|item| item["name"] == product))
            .and_then(|item| item["bundleName"].as_str())
            .or_else(|| app["app"]["bundleName"].as_str())
            .unwrap_or_default()
            .to_owned();
        if !valid_name(&bundle) {
            return Err(invalid("invalid bundle name"));
        }
        let pages = info["pages"]
            .as_str()
            .and_then(|s| s.strip_prefix("$profile:"))
            .filter(|n| valid_name(n))
            .unwrap_or("main_pages")
            .to_owned();
        let route = route(&entry, &module.join("src/main/ets"))?;
        let card = req.target.card || is_form(&module, info, &route);
        let base = module.join(".preview").join(&product).join("intermediates");
        let js = base.join("loader_out").join(&target).join("ets");
        let res = base.join("res").join(&target);
        let loader = base.join("loader").join(&target).join("loader.json");
        Ok(Self {
            root,
            module,
            engine,
            name,
            route,
            js,
            stage: Some(Stage {
                card,
                bundle,
                res,
                loader,
                pages,
                product,
                target,
            }),
        })
    }

    pub fn lite(&self) -> bool {
        self.stage.is_none()
    }

    pub fn build(&self, req: &PreviewRequest) -> io::Result<Command> {
        let tools = &req.toolchain;
        let sdk = setting(tools.sdk_path.as_deref());
        let studio = sdk.and_then(|p| {
            p.ancestors()
                .find(|dir| dir.join("tools/hvigor/bin").is_dir())
        });
        let Some(stage) = &self.stage else {
            let loader = self
                .engine
                .ancestors()
                .map(|p| p.join("js/build-tools/ace-loader"))
                .find(|p| p.join("webpack.lite.config.js").is_file())
                .ok_or_else(|| invalid("missing SDK liteWearable ace-loader"))?;
            let exe = if cfg!(windows) { "node.exe" } else { "node" };
            let node = setting(tools.node_path.as_deref())
                .map(|p| {
                    if p.is_dir() {
                        p.join(exe)
                    } else {
                        p.to_owned()
                    }
                })
                .or_else(|| {
                    studio
                        .map(|p| p.join("tools/node/bin").join(exe))
                        .filter(|p| p.is_file())
                })
                .unwrap_or_else(|| exe.into());
            let mut cmd = Command::new(node);
            cmd.current_dir(&self.module)
                .arg(loader.join("node_modules/webpack/bin/webpack.js"))
                .arg("--config")
                .arg(loader.join("webpack.lite.config.js"))
                .args(["--env", "deviceType=liteWearable", "--env"])
                .arg(format!("aceModuleBuild={}", self.js.display()))
                .arg("--env")
                .arg(format!(
                    "cachePath={}",
                    self.module.join(".preview/cache").display()
                ));
            return Ok(cmd);
        };
        let wrapper = if cfg!(windows) {
            "hvigorw.bat"
        } else {
            "hvigorw"
        };
        let hvigor = setting(tools.hvigorw_path.as_deref())
            .map(PathBuf::from)
            .or_else(|| {
                studio
                    .map(|s| s.join("tools/hvigor/bin").join(wrapper))
                    .filter(|p| p.is_file())
            })
            .or_else(|| Some(self.root.join(wrapper)).filter(|p| p.is_file()))
            .unwrap_or_else(|| wrapper.into());
        let mut cmd = Command::new(hvigor);
        let mut dirs = Vec::new();
        if let Some(node) = setting(tools.node_path.as_deref()) {
            dirs.push(if node.is_dir() {
                node.to_owned()
            } else {
                node.parent()
                    .ok_or_else(|| invalid("invalid Node path"))?
                    .to_owned()
            });
        }
        if let Some(s) = studio {
            dirs.extend([
                s.join("tools/node/bin"),
                s.join("tools/node"),
                s.join("tools/ohpm/bin"),
            ]);
            cmd.env("DEVECO_SDK_HOME", s.join("sdk"));
        } else if let Some(s) = sdk.filter(|p| p.is_dir()) {
            cmd.env("DEVECO_SDK_HOME", s);
        }
        if let Some(java) = setting(tools.java_home.as_deref()) {
            cmd.env("JAVA_HOME", java);
        }
        dirs.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        cmd.env("PATH", env::join_paths(dirs).map_err(invalid)?)
            .current_dir(&self.root)
            .args(["--mode", "module"]);
        for item in [
            format!("module={}@{}", self.name, stage.target),
            format!("product={}", stage.product),
            "buildMode=debug".into(),
            "previewer=true".into(),
            "buildRoot=.preview".into(),
            "previewMode=true".into(),
            format!("requiredDeviceType={}", device(&req.target.profile)),
            format!("pageType={}", if stage.card { "card" } else { "page" }),
            format!("previewer.replace.page={}", self.route),
        ] {
            cmd.arg("-p").arg(item);
        }
        // A cancelled card build can leave an up-to-date task with no
        // widgets.abc. Compile the selected card explicitly when changing
        // sources. Profile-only updates reuse a running session's output.
        let mode = if stage.card {
            "--no-incremental"
        } else {
            "--incremental"
        };
        cmd.args(["PreviewBuild", mode, "--daemon"]);
        Ok(cmd)
    }
    pub fn select_output(&mut self) -> io::Result<()> {
        let name = match &self.stage {
            None => "app.js",
            Some(stage) if stage.card => "widgets.abc",
            _ => "modules.abc",
        };
        if let Some(stage) = &self.stage {
            // SDK releases use either assets or loader_out. Both can be present
            // after a project was opened with a different compiler.
            let base = self
                .module
                .join(".preview")
                .join(&stage.product)
                .join("intermediates");
            if let Some((_, folder)) = ["assets", "loader_out"]
                .into_iter()
                .filter_map(|dir| {
                    let folder = base.join(dir).join(&stage.target).join("ets");
                    let time = folder.join(name).metadata().ok()?.modified().ok()?;
                    Some((time, folder))
                })
                .max_by_key(|(modified, _)| *modified)
            {
                self.js = folder;
            }
        }
        let file = self.js.join(name);
        if !file.is_file() {
            return Err(invalid(format!(
                "missing preview output: {}",
                file.display()
            )));
        }
        Ok(())
    }
    pub fn prepare_debug(
        &self,
        cmd: &mut Command,
        config: &mut open_deveco_core::DebugSessionConfig,
        port: u16,
    ) -> io::Result<PathBuf> {
        let stage = self
            .stage
            .as_ref()
            .filter(|s| !s.card)
            .ok_or_else(|| invalid("Previewer (Debug) requires a Stage page"))?;
        let manifest = read_config(&self.module.join("src/main/module.json5"))?;
        let info = &manifest["module"];
        let ability = info["abilities"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|a| a["name"] == info["mainElement"])
                    .or_else(|| list.first())
            })
            .ok_or_else(|| invalid("No preview ability"))?;
        let name = ability["name"]
            .as_str()
            .filter(|s| valid_name(s))
            .ok_or_else(|| invalid("Invalid ability name"))?;
        let path = ability["srcEntry"]
            .as_str()
            .and_then(|s| s.strip_suffix(".ets"))
            .map(|s| s.strip_prefix("./").unwrap_or(s))
            .filter(|s| s.starts_with("ets/") && s.split('/').all(valid_name))
            .ok_or_else(|| invalid("Invalid ability entry"))?;
        let map = self.js.join("sourceMaps.map").canonicalize()?;
        if !map.starts_with(&self.root) || !map.is_file() {
            return Err(invalid("Invalid preview source map"));
        }
        cmd.args(["-d", "-p", &port.to_string(), "-abp", path, "-abn", name]);
        config.local_debug_port = Some(port);
        config.workspace_root = Some(self.root.clone());
        config.bundle_name = stage.bundle.clone();
        config.ability_name = Some(name.to_owned());
        Ok(map)
    }

    pub fn launch(&self, req: &PreviewRequest, base: &str, port: u16, sid: &str) -> Command {
        let p = &req.target.profile;
        let mut cmd = Command::new(&self.engine);
        let (w, h) = (p.width.to_string(), p.height.to_string());
        // The card frontend resolves ets/widgets.abc relative to the asset root.
        let url = if self.stage.as_ref().is_some_and(|s| s.card) {
            format!("./ets/{}.ets", self.route)
        } else {
            self.route.clone()
        };
        let assets = if self.stage.as_ref().is_some_and(|s| s.card) {
            self.js.parent().unwrap()
        } else {
            &self.js
        };
        let circle = self.lite() || p.device == PreviewDevice::Wearable;
        cmd.current_dir(self.engine.parent().unwrap_or(&self.module))
            .args([
                "-device",
                if self.lite() {
                    "liteWearable"
                } else {
                    device(p)
                },
                "-shape",
                if circle { "circle" } else { "rect" },
                "-or",
                &w,
                &h,
                "-cr",
                &w,
                &h,
                "-s",
                base,
                "-sid",
                sid,
                "-lws",
                &port.to_string(),
                "-n",
                &self.name,
                "-url",
                &url,
                "-j",
            ])
            .arg(assets);
        if let Some(stage) = &self.stage {
            cmd.args([
                "-pm",
                "Stage",
                "-av",
                "ACE_2_0",
                "-projectID",
                base,
                "-bn",
                &stage.bundle,
                "-o",
                orientation(p),
                "-cm",
                color(p),
                "-sd",
                &p.dpi.to_string(),
                "-l",
                &p.locale,
                "-refresh",
                "full",
                "-arp",
            ])
            .arg(&stage.res)
            // The asset manager resolves this profile *name* itself. An
            // absolute path makes non-default page lists render an empty root.
            .arg("-pages")
            .arg(&stage.pages)
            .arg("-ljPath")
            .arg(&stage.loader);
            if p.device.foldable() {
                let (fw, fh) = if p.landscape {
                    ("2504", "1080")
                } else {
                    ("1080", "2504")
                };
                cmd.args([
                    "-foldable",
                    "true",
                    "-foldStatus",
                    crate::protocol::fold_status(p.device),
                    "-fr",
                    fw,
                    fh,
                ]);
            }
            if req.target.component.is_some() {
                cmd.args(["-cpm", "true"]);
            }
            if stage.card {
                cmd.args(["-card", "true"]);
            }
        }
        cmd
    }
    pub fn load(&self, req: &PreviewRequest) -> Option<Vec<u8>> {
        let p = &req.target.profile;
        if self.lite() {
            return Some(command(
                "Language",
                "set",
                json!({"Language":p.locale.replace('_',"-")}),
            ));
        }
        let name = req.target.component.as_ref()?;
        Some(command(
            "LoadDocument",
            "set",
            json!({"className":name,"url":self.route,"previewParam":{
                "width":p.width,"height":p.height,"dpi":p.dpi,"colorMode":color(p),
                "deviceType":device(p),"locale":p.locale,"orientation":orientation(p),
                "isRound":p.device == PreviewDevice::Wearable
            }}),
        ))
    }
}
fn orientation(p: &PreviewDeviceProfile) -> &'static str {
    if p.landscape { "landscape" } else { "portrait" }
}
fn color(p: &PreviewDeviceProfile) -> &'static str {
    if p.dark { "dark" } else { "light" }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args(cmd: &Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect()
    }
    fn write(path: &Path, data: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn stage(dir: &Path) -> PreviewRequest {
        let root = dir.canonicalize().unwrap();
        write(
            &root.join("build-profile.json5"),
            r#"{
           app:{products:[{name:'other'},{name:'demo',bundleName:'org.demo'}]},
           modules:[{name:'entry',srcPath:'./entry',targets:[{name:'phone',applyToProducts:['demo']}]}]
        }"#,
        );
        write(
            &root.join("AppScope/app.json5"),
            "{app:{bundleName:'org.other'}}",
        );
        write(
            &root.join("entry/src/main/module.json5"),
            r#"{module:{name:'entry',extensionAbilities:[
            {type:'form',metadata:[{name:'ohos.extension.form',resource:'$profile:forms'}]}]}}"#,
        );
        write(
            &root.join("entry/src/main/resources/base/profile/forms.json"),
            "{forms:[{src:'./ets/pages/Tile.ets'}]}",
        );
        let entry_file = root.join("entry/src/main/ets/pages/Tile.ets");
        write(&entry_file, "@Entry @Component struct Tile {}");
        PreviewRequest {
            variant: Default::default(),
            root,
            entry_file,
            target: Default::default(),
            toolchain: Default::default(),
        }
    }
    #[test]
    fn debug_keeps_the_image_socket_and_uses_the_main_ability() {
        let tmp = tempfile::tempdir().unwrap();
        let req = stage(tmp.path());
        let card = Project::resolve(&req, "Previewer".into()).unwrap();
        let mut cfg = open_deveco_core::DebugSessionConfig::default();
        let mut launch = card.launch(&req, "pipe", 3211, "token");
        assert!(card.prepare_debug(&mut launch, &mut cfg, 3212).is_err());
        write(
            &req.root.join("entry/src/main/module.json5"),
            r#"{module:{name:"entry",mainElement:"Home",abilities:[{name:"Other"},{name:"Home",srcEntry:"./ets/home/Home.ets"}]}}"#,
        );
        let page = Project::resolve(&req, "Previewer".into()).unwrap();
        write(&page.js.join("sourceMaps.map"), "{}");
        let mut launch = page.launch(&req, "pipe", 3211, "token");
        assert!(!args(&launch).iter().any(|s| s == "-d"));
        page.prepare_debug(&mut launch, &mut cfg, 3212).unwrap();
        let flags = args(&launch);
        assert!(flags.windows(2).any(|pair| pair == ["-lws", "3211"]));
        assert!(flags.ends_with(
            &["-d", "-p", "3212", "-abp", "ets/home/Home", "-abn", "Home"].map(String::from)
        ));
        assert_eq!(cfg.local_debug_port, Some(3212));
        assert_eq!(cfg.workspace_root, Some(req.root));
    }

    #[test]
    fn device_types_shapes_and_fold_posture_reach_the_sdk() {
        let tmp = tempfile::tempdir().unwrap();
        let mut req = stage(tmp.path());
        let project = Project::resolve(&req, "Previewer".into()).unwrap();
        for (kind, name, shape) in [
            (PreviewDevice::Wearable, "wearable", "circle"),
            (PreviewDevice::SquareWearable, "wearable", "rect"),
            (PreviewDevice::Tv, "tv", "rect"),
            (PreviewDevice::Car, "car", "rect"),
            (PreviewDevice::HalfFolded, "phone", "rect"),
        ] {
            req.target.profile = PreviewDeviceProfile::new(kind);
            let flags = args(&project.launch(&req, "pipe", 3211, "token"));
            assert!(flags.windows(2).any(|pair| pair == ["-device", name]));
            assert!(flags.windows(2).any(|pair| pair == ["-shape", shape]));
            if kind.foldable() {
                assert!(
                    flags
                        .windows(2)
                        .any(|pair| pair == ["-foldStatus", "half_fold"])
                );
            }
        }
    }

    #[test]
    fn active_variant_selects_bundle_output_and_target_together() {
        let tmp = tempfile::tempdir().unwrap();
        let mut req = stage(tmp.path());
        write(
            &req.root.join("build-profile.json5"),
            r#"{
            app:{products:[{name:'other'},{name:'demo',bundleName:'org.demo'}]},
            modules:[{name:'entry',targets:[{name:'debug',applyToProducts:['other']},
                {name:'phone',applyToProducts:['demo']},{name:'tv',applyToProducts:['demo']}]}]
        }"#,
        );
        req.variant.product = "demo".into();
        req.variant.targets.insert("entry".into(), "tv".into());
        let project = Project::resolve(&req, "Previewer".into()).unwrap();
        let build = args(&project.build(&req).unwrap());
        assert!(build.iter().any(|item| item == "module=entry@tv"));
        assert!(
            project
                .js
                .ends_with(".preview/demo/intermediates/loader_out/tv/ets")
        );
        assert_eq!(project.stage.unwrap().bundle, "org.demo");
        req.variant.product = "other".into();
        assert!(Project::resolve(&req, "Previewer".into()).is_err());
    }

    #[test]
    fn module_product_form_route_and_bundle_are_consistent() {
        let tmp = tempfile::tempdir().unwrap();
        let mut req = stage(tmp.path());
        req.target.profile = PreviewDeviceProfile::new(PreviewDevice::Unfolded);
        req.target.profile.dark = true;
        let mut project = Project::resolve(&req, "Previewer".into()).unwrap();
        let build = args(&project.build(&req).unwrap());
        for value in [
            "module=entry@phone",
            "product=demo",
            "pageType=card",
            "previewer.replace.page=pages/Tile",
            "--no-incremental",
        ] {
            assert!(build.iter().any(|s| s == value));
        }
        assert!(project.select_output().is_err());
        let assets = req
            .root
            .join("entry/.preview/demo/intermediates/assets/phone/ets");
        write(&assets.join("widgets.abc"), "abc");
        project.select_output().unwrap();
        assert_eq!(project.js, assets);
        let launch = args(&project.launch(&req, "pipe", 12345, "id"));
        for value in [
            "org.demo",
            "./ets/pages/Tile.ets",
            "-card",
            "dark",
            "unfold",
            "2224",
            "2496",
        ] {
            assert!(launch.iter().any(|s| s == value));
        }
        req.root = req.root.join("AppScope");
        assert!(Project::resolve(&req, "Previewer".into()).is_err());
    }

    #[test]
    fn normal_pages_continue_to_use_incremental_builds() {
        let tmp = tempfile::tempdir().unwrap();
        let mut req = stage(tmp.path());
        req.entry_file.set_file_name("Index.ets");
        write(&req.entry_file, "@Entry @Component struct Index {}");
        let project = Project::resolve(&req, "Previewer".into()).unwrap();
        let build = args(&project.build(&req).unwrap());
        assert!(build.iter().any(|s| s == "pageType=page"));
        assert!(build.iter().any(|s| s == "--incremental"));
    }

    #[test]
    fn studio_generated_watch_config_is_restored_without_clobbering_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let req = stage(tmp.path());
        let p = Project::resolve(&req, "Previewer".into()).unwrap();
        assert!(p.isolate_watch_config().unwrap().is_none());
        let path = req.root.join("entry/.preview/config/buildConfig.json");
        let original = r#"{"previewPagePath":"somewhere.ets","isPreview":"true"}"#;
        write(&path, original);
        let guard = p.isolate_watch_config().unwrap().unwrap();
        assert!(!path.exists());
        drop(guard);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let guard = p.isolate_watch_config().unwrap();
        write(&path, "new");
        drop(guard);
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn lite_uses_the_application_manifest_and_entry_route() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let entry_file = root.join("pages/index/index.hml");
        write(&entry_file, "<div/>");
        write(&root.join("app.js"), "");
        write(&root.join("manifest.json"), r#"{"appID":"dev.demo"}"#);
        let req = PreviewRequest {
            variant: Default::default(),
            root,
            entry_file,
            target: Default::default(),
            toolchain: Default::default(),
        };
        let p = Project::resolve(&req, "Simulator".into()).unwrap();
        assert!(p.lite());
        assert_eq!(p.route, "pages/index/index");
        assert!(
            args(&p.launch(&req, "pipe", 123, "key"))
                .iter()
                .any(|s| s == "liteWearable")
        );
        assert!(!valid_name("--option"));
        assert!(!valid_name("a/b"));
    }
}
