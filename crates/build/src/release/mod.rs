//! Assemble the selected variant, verify the distribution identity and publish
//! the entire batch only after all products have passed inspection.
mod package;
mod staging;
pub(crate) use staging::project as unsigned_project;

use crate::{
    BuildRunner,
    runner::{push_stream_line, resolve_executable, toolchain_env_and_paths},
    signing::release_profile,
};
use open_deveco_core::model::MemorySettings;
use open_deveco_core::{
    CoreError, CoreResult, ModuleKind, ReleaseArchive, ReleaseModule, ReleasePlan, SigningConfig,
    SigningProvider, ToolchainSettings,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

fn invalid(reason: impl ToString) -> CoreError {
    CoreError::InvalidInput(reason.to_string())
}
fn io(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

fn identifier(name: &str) -> CoreResult<()> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.starts_with('-')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "._-".contains(c))
    {
        return Err(invalid("Invalid release product, target or module name"));
    }
    Ok(())
}

struct Identity {
    config: SigningConfig,
    bundle: String,
    fingerprint: String,
    profile: Value,
}

fn hvigor(tools: &ToolchainSettings) -> CoreResult<PathBuf> {
    let (_, mut dirs) = toolchain_env_and_paths(tools);
    if let Some(home) = tools
        .sdk_path
        .as_ref()
        .and_then(|sdk| Path::new(sdk).parent())
    {
        dirs.push(home.join("tools/hvigor/bin"));
    }
    resolve_executable(
        tools.hvigorw_path.as_deref(),
        if cfg!(windows) {
            &["hvigorw.bat", "hvigorw.cmd"]
        } else {
            &["hvigorw"]
        },
        &dirs,
    )
    .ok_or_else(|| invalid("Configure Hvigor in Settings"))
}

fn libraries(plan: &ReleasePlan) -> impl Iterator<Item = &ReleaseModule> {
    let app = plan.modules.iter().any(|m| m.kind == ModuleKind::Entry);
    plan.modules
        .iter()
        .filter(move |m| m.kind == ModuleKind::Har || (!app && m.kind == ModuleKind::Hsp))
}

fn arguments(plan: &ReleasePlan, memory: &MemorySettings) -> CoreResult<Vec<Vec<String>>> {
    identifier(&plan.build_mode)?;
    if plan.build_mode.eq_ignore_ascii_case("debug") {
        return Err(invalid("Debug builds cannot be published"));
    }
    let mut memory_args = Vec::new();
    crate::hvigor::memory_args(memory, false, &mut memory_args)?;
    let mut tasks = vec![];
    let app = plan.modules.iter().any(|m| m.kind == ModuleKind::Entry);
    if app {
        tasks.push((None, "assembleApp"));
    } else if plan.modules.iter().any(|m| m.kind == ModuleKind::Feature) {
        return Err(invalid("Feature module requires an entry module"));
    }
    for module in libraries(plan) {
        tasks.push((
            Some(module),
            if module.kind == ModuleKind::Har {
                "assembleHar"
            } else {
                "assembleHsp"
            },
        ));
    }
    Ok(tasks
        .into_iter()
        .map(|(module, task)| {
            let mut args = vec!["--mode".into()];
            if let Some(m) = module {
                args.extend([
                    "module".into(),
                    "-p".into(),
                    format!("module={}@{}", m.name, m.target),
                ]);
            } else {
                args.push("project".into());
            }
            args.extend([
                "-p".into(),
                format!("product={}", plan.product),
                "-p".into(),
                format!("buildMode={}", plan.build_mode),
            ]);
            args.extend(memory_args.iter().cloned());
            args.extend(["--no-incremental".into(), "--no-daemon".into(), task.into()]);
            args
        })
        .collect())
}

impl BuildRunner {
    fn release_active(&self) -> CoreResult<()> {
        if self.cancel_flag.load(Ordering::SeqCst) {
            return Err(io("Release cancelled"));
        }
        Ok(())
    }

    fn identity(&self, root: &Path, plan: &ReleasePlan) -> CoreResult<Identity> {
        identifier(&plan.product)?;
        let mut names = BTreeSet::new();
        for module in &plan.modules {
            identifier(&module.name)?;
            identifier(&module.target)?;
            if module.directory == root
                || !module.directory.starts_with(root)
                || module.directory.canonicalize().map_err(io)? != module.directory
                || !names.insert(&module.name)
            {
                return Err(invalid("Invalid release module"));
            }
        }
        if names.is_empty() {
            return Err(invalid("No release modules"));
        }
        let settings = self.settings(root)?;
        let product = settings
            .products
            .iter()
            .find(|p| p.name == plan.product)
            .ok_or_else(|| invalid("Unknown product"))?;
        let config = self.product_config(root, &plan.product)?;
        let (cert, profile) = release_profile(&config, &product.bundle)?;
        let alias = config
            .key_alias
            .as_deref()
            .ok_or_else(|| invalid("Missing key alias"))?;
        if let Some(remote) = alias.strip_prefix("agc:") {
            let chain = self
                .remote()
                .ok_or_else(|| invalid("Missing AGC signer"))?
                .certificates(remote)?;
            if chain.is_empty() {
                return Err(invalid("Missing distribution key"));
            }
        } else {
            let store = config
                .store_file
                .as_ref()
                .ok_or_else(|| invalid("Missing keystore"))?;
            let password = config.store_password.as_deref().unwrap_or_default();
            let key = hapsigner::SigningKey::from_keystore(
                &fs::read(store).map_err(io)?,
                password,
                alias,
                config.key_password.as_deref().unwrap_or(password),
            )
            .map_err(|_| invalid("Check the keystore, alias and passwords in Signing Configs"))?;
            if key.cert_chain.is_empty() {
                return Err(invalid("Missing signing key certificate"));
            }
        }
        Ok(Identity {
            config,
            bundle: product.bundle.clone(),
            fingerprint: cert.sha256,
            profile,
        })
    }

    pub(super) fn publish_local(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
        plans: &[ReleasePlan],
        memory: &MemorySettings,
    ) -> CoreResult<Vec<ReleaseArchive>> {
        self.cancel_flag.store(false, Ordering::SeqCst);
        let root = root.canonicalize().map_err(io)?;
        let products: BTreeSet<_> = plans.iter().map(|p| &p.product).collect();
        if products.is_empty() || products.len() != plans.len() {
            return Err(invalid("Select distinct products"));
        }
        let identities = plans
            .iter()
            .map(|plan| {
                self.identity(&root, plan)
                    .map_err(|e| invalid(format!("{}: {e}", plan.product)))
            })
            .collect::<CoreResult<Vec<_>>>()?;
        let program = hvigor(tools)?;
        let mut tools = tools.clone();
        if let Some(home) = program.ancestors().nth(3) {
            let node = home
                .join("node/bin")
                .join(if cfg!(windows) { "node.exe" } else { "node" });
            if tools.node_path.is_none() && node.is_file() {
                tools.node_path = Some(node.to_string_lossy().into())
            }
            let sdk = home.parent().unwrap_or(home).join("sdk");
            if tools.sdk_path.is_none() && sdk.is_dir() {
                tools.sdk_path = Some(sdk.to_string_lossy().into())
            }
        }
        let archive = staging::archive_root(&root)?;
        let batch = tempfile::tempdir_in(&archive).map_err(io)?;
        let destination = archive.join(uuid::Uuid::new_v4().to_string());
        let mut reports = vec![];
        for (plan, identity) in plans.iter().zip(identities) {
            self.release_active()?;
            let work = tempfile::tempdir().map_err(io)?;
            let source = work.path().join(
                root.file_name()
                    .ok_or_else(|| invalid("Missing project name"))?,
            );
            unsigned_project(self, &root, &source)?;
            let result = self.execute(
                &source,
                &tools,
                arguments(plan, memory)?
                    .into_iter()
                    .map(|args| (program.clone(), args))
                    .collect(),
                &[],
            )?;
            self.release_active()?;
            if !result.success {
                return Err(io(format!(
                    "{}: Hvigor release failed. See Build output",
                    plan.product
                )));
            }
            let dir = batch.path().join(&plan.product);
            fs::create_dir(&dir).map_err(io)?;
            let mut permissions = BTreeSet::new();
            if plan.modules.iter().any(|m| m.kind == ModuleKind::Entry) {
                permissions.extend(package::collect(
                    self, &source, &dir, plan, &identity, &tools,
                )?);
            }
            for module in libraries(plan) {
                self.release_active()?;
                let relative = module.directory.strip_prefix(&root).map_err(invalid)?;
                permissions.extend(package::library(
                    self,
                    &source.join(relative),
                    &dir,
                    plan,
                    module,
                    &identity,
                    &tools,
                )?);
            }
            let mut mappings = BTreeMap::new();
            let mut symbols = false;
            for module in &plan.modules {
                self.release_active()?;
                let relative = module.directory.strip_prefix(&root).map_err(invalid)?;
                let files = staging::maps(
                    &source.join(relative),
                    &dir,
                    &plan.product,
                    &plan.build_mode,
                    module,
                )?;
                if !files.is_empty() {
                    mappings.insert(module.name.clone(), files);
                }
                self.release_active()?;
                symbols |= staging::symbols(&source, &root, &dir, plan, module)?;
            }
            let mut packages = Vec::new();
            for item in fs::read_dir(&dir).map_err(io)? {
                let path = item.map_err(io)?.path();
                let extension = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if path.is_file() && matches!(extension.as_str(), "app" | "hap" | "hsp" | "har") {
                    packages.push(path);
                }
            }
            packages.sort();
            let directory = destination.join(&plan.product);
            reports.push(ReleaseArchive {
                symbols: symbols.then(|| directory.join("symbols")),
                packages,
                directory,
                product: plan.product.clone(),
                bundle: identity.bundle,
                permissions: permissions.into_iter().collect(),
                mappings,
                modules: plan.modules.iter().map(|m| m.name.clone()).collect(),
            });
        }
        self.release_active()?;
        fs::rename(batch.path(), &destination).map_err(io)?;
        push_stream_line(
            &self.stream_output,
            format!("[release] {}", destination.display()),
        );
        Ok(reports)
    }
}

#[cfg(test)]
mod tests;
