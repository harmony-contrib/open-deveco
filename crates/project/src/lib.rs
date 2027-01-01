//! `open-deveco-project` 独立工程、SQLite 历史记录、配置持久化、资源索引与磁盘监听模块。

mod arkui_x;
mod catalog;
mod cloud;
mod db;
mod diagnostics;
mod editor_support;
mod git;
mod inspection_profile;
mod kit;
mod manifest;
mod migration;

pub use git::vcs::edit_rebase_sequence;
mod ohpm;
pub use ohpm::patch_dependency_scoped;
mod portable_settings;
mod project_terminal;
mod samples;
mod scaffold;
mod scanner;
mod sdk_manager;
mod syscap;
mod syscap_tool;
mod theme;
mod toolchain;
mod transfer;
mod watcher;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use open_deveco_core::{
    CoreError, CoreResult, GitCommitEntry, LocalHistoryEntry, LogRecordLevel, NewProjectConfig,
    OhpmCategoryCatalog, OhpmDepScope, OhpmModuleDeps, OhpmPackageChangelog, OhpmPackageDetail,
    OhpmPackageReadme, OhpmSearchResult, OutlineSymbol, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, RunConfigurations, ScratchFile,
    SdkDownloadProgress, SdkInstalledVersion, SdkManagerConfig, SdkPackageInfo, ToolchainSettings,
    WorkspaceSearchMatch,
};

use db::{ProjectDb, default_db_path};
use scanner::history;
use watcher::WorkspaceWatcher;

// Windows have separate watchers and service objects. Invalidate all cached
// Git options after a successful preferences write. Each manager still reads
// only its own database, including in hosts with separate profiles.
static PREFERENCES_REVISION: AtomicUsize = AtomicUsize::new(0);

/// 工程解析、SQLite 持久化、资源索引与文件监听管理器。
pub struct ProjectManager {
    db: ProjectDb,
    git_options: std::sync::RwLock<Option<(usize, git::Options)>>,
    project_directory: Option<PathBuf>,
    watcher: WorkspaceWatcher,
    history: history::Tracker,
    editorconfig: editor_support::EditorConfigCache,
    sdk_cancels: std::sync::Mutex<Vec<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    plugins: std::sync::RwLock<Option<std::sync::Arc<dyn open_deveco_core::plugin::PluginService>>>,
    syntax: std::sync::RwLock<Option<std::sync::Arc<dyn open_deveco_core::SyntaxService>>>,
}

impl std::fmt::Debug for ProjectManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectManager")
            .field("project_directory", &self.project_directory)
            .finish_non_exhaustive()
    }
}

// This local history stores only socket addresses, never device serial
// numbers, project paths, HDC arguments, or pairing credentials.
fn wireless_addresses(values: &[String]) -> CoreResult<Vec<String>> {
    let mut recent = Vec::new();
    for value in values {
        let addr = value
            .parse::<std::net::SocketAddr>()
            .ok()
            .filter(|addr| {
                addr.port() != 0 && !addr.ip().is_unspecified() && !addr.ip().is_multicast()
            })
            .ok_or_else(|| CoreError::InvalidInput("Expected IP:port".into()))?;
        let address = addr.to_string();
        if !recent.contains(&address) {
            recent.push(address);
        }
        if recent.len() == 12 {
            break;
        }
    }
    Ok(recent)
}

impl Default for ProjectManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProjectManager {
    pub fn new() -> Self {
        Self::with_db_path(default_db_path())
    }

    pub fn with_db_path(db_path: PathBuf) -> Self {
        Self {
            db: ProjectDb::new(db_path),
            git_options: Default::default(),
            project_directory: None,
            watcher: WorkspaceWatcher::new(),
            history: Default::default(),
            editorconfig: Default::default(),
            sdk_cancels: Default::default(),
            plugins: std::sync::RwLock::new(None),
            syntax: std::sync::RwLock::new(None),
        }
    }

    /// Attach the plugin host service used to enforce bounded `vcs.preCommit` hooks.
    pub fn attach_plugins(
        &self,
        plugins: std::sync::Arc<dyn open_deveco_core::plugin::PluginService>,
    ) {
        *self.plugins.write().unwrap_or_else(|e| e.into_inner()) = Some(plugins);
    }

    /// Attach the language syntax service used by scoped workspace search.
    pub fn attach_syntax(&self, syntax: std::sync::Arc<dyn open_deveco_core::SyntaxService>) {
        *self.syntax.write().unwrap_or_else(|e| e.into_inner()) = Some(syntax);
    }

    fn syntax_service(&self) -> Option<std::sync::Arc<dyn open_deveco_core::SyntaxService>> {
        self.syntax
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn enforce_vcs_pre_commit(
        &self,
        workspace_root: &Path,
        operation: &open_deveco_core::plugin::vcs::Operation,
        confirmation: Option<&open_deveco_core::plugin::vcs::Preview>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> CoreResult<()> {
        let Some(preview) = confirmation else {
            return Ok(());
        };
        let Some(plugins) = self
            .plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return Ok(());
        };
        enforce_vcs_pre_commit_with_service(&plugins, workspace_root, operation, preview, cancel)
    }

    /// Use a local project directory as the starting point for the host's folder browser.
    pub fn with_project_directory(mut self, path: PathBuf) -> Self {
        self.project_directory = Some(path);
        self
    }

    fn with_git<T>(&self, f: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
        self.with_git_task(None, f)
    }
    fn with_git_task<T>(
        &self,
        task: Option<&open_deveco_core::TaskContext>,
        f: impl FnOnce() -> CoreResult<T>,
    ) -> CoreResult<T> {
        let revision = PREFERENCES_REVISION.load(Ordering::Acquire);
        let current = |(version, _): &&(usize, git::Options)| *version == revision;
        let cached = self
            .git_options
            .read()
            .unwrap()
            .as_ref()
            .filter(current)
            .cloned();
        let mut options = if let Some((_, options)) = cached {
            options
        } else {
            let mut lock = self.git_options.write().unwrap();
            if let Some((_, options)) = lock.as_ref().filter(current) {
                options.clone()
            } else {
                let options = git::Options::from(&self.db.load_preferences()?);
                *lock = Some((revision, options.clone()));
                options
            }
        };
        // Cancellation belongs to this invocation, never to cached Git settings.
        options.task = task.cloned();
        git::scoped(options, f)
    }

    pub fn db_path(&self) -> &Path {
        self.db.db_path()
    }

    fn write_history_encoded_document_impl(
        &self,
        root: &Path,
        path: &Path,
        content: &[u8],
        encoding: Option<open_deveco_core::FileEncoding>,
    ) -> CoreResult<()> {
        let result = history::review::write_encoded(self, root, path, content, encoding);
        if result.is_ok() && editor_support::is_editorconfig_path(path) {
            self.editorconfig.invalidate_path(&root.join(path));
        }
        result
    }
}

fn enforce_vcs_pre_commit_with_service(
    plugins: &std::sync::Arc<dyn open_deveco_core::plugin::PluginService>,
    workspace_root: &Path,
    operation: &open_deveco_core::plugin::vcs::Operation,
    preview: &open_deveco_core::plugin::vcs::Preview,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> CoreResult<()> {
    use open_deveco_core::plugin::vcs::{Operation, Workflow};
    let (message, amend, explicit_only) = match operation {
        Operation::Commit { message } => (message.clone(), false, None),
        Operation::CommitFile { path, message } => (message.clone(), false, Some(path.clone())),
        Operation::Amend { message } => (message.clone(), true, None),
        Operation::Workflow(Workflow::Commit {
            message,
            only,
            options,
        }) => (message.clone(), options.amend, only.clone()),
        _ => return Ok(()),
    };
    let mut files: Vec<String> = Vec::new();
    if let Some(only) = explicit_only {
        files.push(only);
    } else if let Some(patch) = &preview.patch {
        for line in patch.lines() {
            if let Some(path) = line
                .strip_prefix("+++ b/")
                .or_else(|| line.strip_prefix("+++ "))
                .map(str::trim)
                .filter(|p| {
                    !p.is_empty()
                        && *p != "/dev/null"
                        && open_deveco_core::plugin::vcs::valid_path(p)
                })
            {
                let owned = path.to_owned();
                if !files.contains(&owned) {
                    files.push(owned);
                }
            }
        }
    }
    let input = open_deveco_core::plugin::VcsPreCommitInput {
        workspace_root: workspace_root.to_string_lossy().into_owned(),
        message,
        files,
        amend,
    };
    let outcome = open_deveco_core::plugin::invoke_vcs_pre_commit(plugins, &input, cancel);
    if !outcome.allowed {
        let reason = outcome
            .reason
            .unwrap_or_else(|| "Rejected by vcs.preCommit hook".into());
        return Err(CoreError::InvalidInput(format!(
            "vcs.preCommit blocked commit: {reason}"
        )));
    }
    Ok(())
}

impl ProjectService for ProjectManager {
    fn arkui_x_health(
        &self,
        tools: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::arkui_x::ArkUiXHealth> {
        arkui_x::health(tools, cancel)
    }
    fn create_arkui_x(
        &self,
        config: &NewProjectConfig,
        tools: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<ProjectInfo> {
        let project = arkui_x::create(config, tools, cancel)?;
        self.db.upsert_project(&project)?;
        Ok(project)
    }
    fn convert_arkui_x(
        &self,
        root: &Path,
        module: &str,
        tools: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        arkui_x::convert(root, module, tools, cancel)
    }

    fn convert_arkui_x_for(
        &self,
        root: &Path,
        module: &str,
        target: &open_deveco_core::arkui_x::ArkUiXPlatforms,
        tools: &open_deveco_core::arkui_x::ArkUiXToolchainSettings,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        arkui_x::convert_for(root, module, tools, *target, cancel)
    }

    fn cloud_project(&self) -> Option<&dyn open_deveco_core::cloud::CloudProject> {
        Some(self)
    }
    fn needs_ohpm_migration(&self, root: &Path) -> CoreResult<bool> {
        transfer::needs_migration(root)
    }
    fn review_transfer(
        &self,
        root: &Path,
        request: &open_deveco_core::transfer::ProjectTransfer,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::transfer::TransferReview> {
        transfer::review(self, root, request, cancel)
    }
    fn apply_transfer(
        &self,
        root: &Path,
        review: &open_deveco_core::transfer::TransferReview,
        choices: &[open_deveco_core::transfer::TransferChoice],
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::transfer::TransferReport> {
        transfer::apply(self, root, review, choices, cancel)
    }
    fn name(&self) -> &'static str {
        "project-manager(sqlite+fs+watch)"
    }

    fn validate_syscap(
        &self,
        request: &open_deveco_core::BuildRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<()> {
        syscap::preflight(request, cancel)
    }

    fn project_directory(&self) -> Option<&Path> {
        self.project_directory.as_deref()
    }

    fn child_directories(&self, parent: &Path) -> CoreResult<Vec<PathBuf>> {
        if !parent.is_absolute() {
            return Err(CoreError::InvalidInput(parent.display().to_string()));
        }
        let io_error =
            |err: std::io::Error| CoreError::Internal(format!("{}: {err}", parent.display()));
        let mut paths = Vec::new();
        // Keep folder picker entries in the same namespace as detected and recent projects.
        let directory = open_deveco_core::path::normalize_workspace_path(parent);
        for entry in std::fs::read_dir(directory).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            if entry.file_type().map_err(io_error)?.is_dir() {
                paths.push(entry.path());
            }
        }
        paths.sort();
        Ok(paths)
    }

    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo> {
        log::info!("Detecting project at {}", workspace_root.display());
        match scanner::detect_project(workspace_root) {
            Ok(info) => {
                log::info!(
                    "Detected project '{}' ({} module(s))",
                    info.name,
                    info.modules.len()
                );
                Ok(info)
            }
            Err(err) => {
                log::error!(
                    "Failed to detect project at {}: {err}",
                    workspace_root.display()
                );
                Err(err)
            }
        }
    }

    fn project_template_hint(&self, root: &Path) -> Option<open_deveco_core::ProjectTemplateKind> {
        scanner::project_template_hint(root)
    }

    fn project_model(&self, project: &ProjectInfo) -> Option<open_deveco_core::ProjectModel> {
        use open_deveco_core::{ModuleKind, ProjectModel};
        let module = project
            .modules
            .iter()
            .find(|m| m.kind == ModuleKind::Entry)
            .or_else(|| project.modules.first())?;
        let dir = module.root.join("src/main");
        match (
            dir.join("module.json5").is_file(),
            dir.join("config.json").is_file(),
        ) {
            (true, false) => Some(ProjectModel::Stage),
            (false, true) => Some(ProjectModel::Fa),
            _ => None,
        }
    }

    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        self.db.list_recent().inspect_err(|err| {
            log::error!("Failed to list recent projects from SQLite: {err}");
        })
    }

    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        log::info!(
            "Saving recent project '{}' ({})",
            project.name,
            project.root.display()
        );
        self.db.upsert_project(project).inspect_err(|err| {
            log::error!("Failed to save recent project '{}': {err}", project.name);
        })
    }

    fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        scanner::list_project_files(workspace_root).inspect_err(|err| {
            log::error!(
                "Failed to list project files under {}: {err}",
                workspace_root.display()
            );
        })
    }

    fn list_project_files_excluding(
        &self,
        workspace_root: &Path,
        excluded_roots: &[PathBuf],
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        scanner::list_project_files_excluding(workspace_root, excluded_roots)
    }

    fn list_project_children(
        &self,
        root: &Path,
        relative_dir: &Path,
        show_excluded: bool,
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        scanner::files::project_children(root, relative_dir, show_excluded)
    }

    fn external_library_roots(
        &self,
        root: &Path,
        tools: &ToolchainSettings,
    ) -> CoreResult<Vec<open_deveco_core::ExternalLibraryRoot>> {
        scanner::files::library_roots(root, tools)
    }

    fn list_library_children(
        &self,
        library_root: &Path,
        relative_dir: &Path,
    ) -> CoreResult<Vec<ProjectTreeItem>> {
        scanner::files::library_children(library_root, relative_dir)
    }

    fn transfer_project_entries(
        &self,
        root: &Path,
        entries: &[(PathBuf, PathBuf)],
        copy: bool,
    ) -> CoreResult<()> {
        let result = scanner::entries::transfer(root, entries, copy);
        if result.is_ok() {
            for (from, to) in entries {
                self.editorconfig.invalidate_path(&root.join(to));
                if !copy {
                    self.editorconfig.invalidate_path(&root.join(from));
                }
            }
        }
        result
    }

    fn delete_project_entries(&self, root: &Path, entries: &[PathBuf]) -> CoreResult<()> {
        let result = history::delete(self, root, entries);
        if result.is_ok() {
            for entry in entries {
                self.editorconfig.invalidate_path(&root.join(entry));
            }
        }
        result
    }

    fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
        scanner::read_project_file(file_path).inspect_err(|err| {
            log::error!("Failed to read file {}: {err}", file_path.display());
        })
    }

    fn read_project_file_bytes(&self, file_path: &Path) -> std::io::Result<Vec<u8>> {
        scanner::read_file_bytes(file_path)
    }

    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
        self.write_project_file_bytes(file_path, content.as_bytes())
    }

    fn write_project_file_bytes(&self, file_path: &Path, content: &[u8]) -> CoreResult<()> {
        log::info!("Writing project file {}", file_path.display());
        let result = scanner::write_project_file_bytes(file_path, content).inspect_err(|err| {
            log::error!("Failed to write file {}: {err}", file_path.display());
        });
        if result.is_ok() && editor_support::is_editorconfig_path(file_path) {
            self.editorconfig.invalidate_path(file_path);
        }
        result
    }

    fn prepare_resource(
        &self,
        root: &Path,
        edit: &open_deveco_core::ResourceEdit,
    ) -> CoreResult<open_deveco_core::source::SourceChange> {
        scanner::source::resource(root, edit)
    }
    fn apply_source_plan(
        &self,
        root: &Path,
        plan: &open_deveco_core::source::SourcePlan,
        undo: bool,
    ) -> CoreResult<()> {
        scanner::source::apply(self, root, plan, undo)
    }
    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
        log::info!(
            "Renaming project file {} -> {}",
            old_path.display(),
            new_path.display()
        );
        let result = scanner::rename_project_file(old_path, new_path).inspect_err(|err| {
            log::error!(
                "Failed to rename {} -> {}: {err}",
                old_path.display(),
                new_path.display()
            );
        });
        if result.is_ok() {
            self.editorconfig.invalidate_path(old_path);
            self.editorconfig.invalidate_path(new_path);
        }
        result
    }

    fn validate_template_targets(&self, root: &Path, files: &[PathBuf]) -> CoreResult<()> {
        scanner::entries::template_targets(root, files).map(|_| ())
    }

    fn create_template_files(&self, root: &Path, files: &[(PathBuf, String)]) -> CoreResult<()> {
        let result = scanner::entries::create_template_files(root, files);
        if result.is_ok() {
            for (path, _) in files {
                if editor_support::is_editorconfig_path(path) {
                    self.editorconfig.invalidate_path(&root.join(path));
                }
            }
        }
        result
    }

    fn create_resource_file(&self, root: &Path, relative: &Path, content: &str) -> CoreResult<()> {
        scaffold::create_resource_file(root, relative, content)
    }

    fn create_project_entry(
        &self,
        workspace_root: &Path,
        relative_path: &Path,
        is_dir: bool,
    ) -> CoreResult<()> {
        log::info!(
            "Creating {} '{}' under {}",
            if is_dir { "directory" } else { "file" },
            relative_path.display(),
            workspace_root.display()
        );
        let result = scanner::create_project_entry(workspace_root, relative_path, is_dir)
            .inspect_err(|err| {
                log::error!(
                    "Failed to create entry '{}': {err}",
                    relative_path.display()
                );
            });
        if result.is_ok() {
            self.editorconfig
                .invalidate_path(&workspace_root.join(relative_path));
        }
        result
    }

    fn delete_project_entry(&self, workspace_root: &Path, relative_path: &Path) -> CoreResult<()> {
        log::warn!(
            "Deleting project entry '{}' under {}",
            relative_path.display(),
            workspace_root.display()
        );
        self.delete_project_entries(workspace_root, &[relative_path.to_path_buf()])
            .inspect_err(|err| {
                log::error!(
                    "Failed to delete entry '{}': {err}",
                    relative_path.display()
                );
            })
    }

    fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
        scanner::index_resources(workspace_root)
    }

    fn unused_resources(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::UnusedResource>> {
        scanner::unused::inspect(root)
    }

    fn unused_resources_with_progress(
        &self,
        root: &Path,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<open_deveco_core::UnusedResource>> {
        scanner::unused::inspect_with_progress(root, task)
    }
    fn clean_unused_resources(
        &self,
        root: &Path,
        selected: &[open_deveco_core::UnusedResource],
    ) -> CoreResult<PathBuf> {
        scanner::unused::clean(self, root, selected)
    }
    fn extract_outline(&self, file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
        scanner::extract_outline(file_path, content)
    }

    fn scratch_directory(&self) -> CoreResult<PathBuf> {
        Ok(open_deveco_core::AppPaths::discover()
            .config_dir
            .join("scratches"))
    }

    fn list_scratch_files(&self) -> CoreResult<Vec<ScratchFile>> {
        scanner::list_scratch_files(&self.scratch_directory()?)
    }

    fn create_scratch_file(&self, name: &str) -> CoreResult<ScratchFile> {
        scanner::create_scratch_file(&self.scratch_directory()?, name)
    }

    fn rename_scratch_file(&self, path: &Path, new_name: &str) -> CoreResult<ScratchFile> {
        scanner::rename_scratch_file(&self.scratch_directory()?, path, new_name)
    }

    fn delete_scratch_file(&self, path: &Path) -> CoreResult<()> {
        scanner::delete_scratch_file(&self.scratch_directory()?, path)
    }

    fn load_run_configurations(&self, root: &Path) -> CoreResult<Option<RunConfigurations>> {
        self.db.load_run_configurations(root)
    }

    fn save_run_configurations(&self, root: &Path, profiles: &RunConfigurations) -> CoreResult<()> {
        self.db.save_run_configurations(root, profiles)
    }

    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.db.load_toolchain_settings().map(toolchain::normalize)
    }

    fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        log::info!("Saving toolchain settings to SQLite");
        self.db
            .save_toolchain_settings(&toolchain::normalize(settings.clone()))
            .inspect_err(|err| {
                log::error!("Failed to save toolchain settings: {err}");
            })
    }

    fn load_watches(&self, root: &Path) -> CoreResult<Vec<String>> {
        self.db
            .load_setting_pub(&format!("debug.watches.{}", root.display()))?
            .map(|json| serde_json::from_str(&json).map_err(|e| CoreError::Internal(e.to_string())))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn save_watches(&self, root: &Path, expressions: &[String]) -> CoreResult<()> {
        let value =
            serde_json::to_string(expressions).map_err(|e| CoreError::Internal(e.to_string()))?;
        self.db.save_setting_pub(
            &format!("debug.watches.{}", root.display()),
            (!expressions.is_empty()).then_some(value.as_str()),
        )
    }

    fn load_breakpoints(&self, root: &Path) -> CoreResult<open_deveco_core::DebugBreakpoints> {
        self.db.load_breakpoints(root)
    }

    fn save_breakpoints(
        &self,
        root: &Path,
        state: &open_deveco_core::DebugBreakpoints,
    ) -> CoreResult<()> {
        self.db.save_breakpoints(root, state)
    }

    fn project_directory_exists(&self, root: &Path) -> bool {
        root.is_dir()
    }
    fn samples(&self, refresh: bool) -> CoreResult<Vec<open_deveco_core::SampleProject>> {
        samples::catalog(&self.db, refresh)
    }
    fn sample_readme(&self, sample: &open_deveco_core::SampleProject) -> CoreResult<String> {
        samples::readme(sample)
    }
    fn clone_sample(
        &self,
        sample: &open_deveco_core::SampleProject,
        parent: &Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<PathBuf> {
        self.with_git(|| samples::import(sample, parent, cancel))
    }
    fn load_welcome(&self) -> CoreResult<open_deveco_core::WelcomeSettings> {
        self.db
            .load_setting_pub("ide.welcome")?
            .map(|v| serde_json::from_str(&v).map_err(|e| CoreError::InvalidInput(e.to_string())))
            .transpose()
            .map(Option::unwrap_or_default)
    }
    fn save_welcome(&self, value: &open_deveco_core::WelcomeSettings) -> CoreResult<()> {
        self.db.save_setting_pub(
            "ide.welcome",
            Some(
                &serde_json::to_string(value)
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))?,
            ),
        )
    }
    fn load_theme(&self) -> CoreResult<open_deveco_core::ThemeSettings> {
        self.appearance()
    }
    fn save_theme(&self, settings: &open_deveco_core::ThemeSettings) -> CoreResult<()> {
        self.save_appearance(settings)
    }
    fn read_theme(
        &self,
        path: &Path,
        known: Option<(std::time::SystemTime, u64)>,
    ) -> CoreResult<Option<open_deveco_core::ThemeUpdate>> {
        theme::read(path, known)
    }
    fn export_theme(&self, path: &Path, data: &open_deveco_core::ThemeDocument) -> CoreResult<()> {
        theme::export(path, data)
    }
    fn load_preferences(&self) -> CoreResult<open_deveco_core::IdePreferences> {
        self.db.load_preferences()
    }
    /// Read a bounded JSON document or single-entry ZIP into a reviewable selection.
    fn read_ide_settings(&self, path: &Path) -> CoreResult<open_deveco_core::PortableIdeSettings> {
        portable_settings::read(path)
    }
    /// Export only the supplied groups to a new file, refusing replacement.
    fn write_ide_settings(
        &self,
        path: &Path,
        settings: &open_deveco_core::PortableIdeSettings,
    ) -> CoreResult<()> {
        portable_settings::write(path, settings)
    }
    fn read_inspection_profile(
        &self,
        path: &Path,
    ) -> CoreResult<open_deveco_core::InspectionProfileDocument> {
        inspection_profile::read(path)
    }
    fn write_inspection_profile(
        &self,
        path: &Path,
        profile: &open_deveco_core::InspectionProfileDocument,
    ) -> CoreResult<()> {
        inspection_profile::write(path, profile)
    }
    fn save_preferences(&self, prefs: &open_deveco_core::IdePreferences) -> CoreResult<()> {
        self.db.save_preferences(prefs)?;
        PREFERENCES_REVISION.fetch_add(1, Ordering::Release);
        Ok(())
    }
    fn obfuscation(
        &self,
        root: &Path,
        module: &str,
        file: usize,
    ) -> CoreResult<open_deveco_core::Obfuscation> {
        scanner::obfuscation::read(root, module, file)
    }
    fn obfuscation_for_mode(
        &self,
        root: &Path,
        module: &str,
        file: usize,
        mode: &str,
    ) -> CoreResult<open_deveco_core::Obfuscation> {
        scanner::obfuscation::read_mode(root, module, file, mode)
    }
    fn save_obfuscation(
        &self,
        root: &Path,
        draft: &open_deveco_core::Obfuscation,
    ) -> CoreResult<open_deveco_core::Obfuscation> {
        scanner::obfuscation::save(self, root, draft)
    }
    fn release_plan(
        &self,
        root: &Path,
        product: &str,
    ) -> CoreResult<open_deveco_core::ReleasePlan> {
        scanner::obfuscation::plan(root, product)
    }
    fn release_plan_for_mode(
        &self,
        root: &Path,
        product: &str,
        mode: &str,
    ) -> CoreResult<open_deveco_core::ReleasePlan> {
        scanner::obfuscation::plan_mode(root, product, mode)
    }

    fn project_structure(
        &self,
        root: &Path,
    ) -> CoreResult<open_deveco_core::ProjectStructureSnapshot> {
        scanner::structure::read(root)
    }
    fn save_project_structure(
        &self,
        root: &Path,
        draft: &open_deveco_core::ProjectStructureSnapshot,
    ) -> CoreResult<open_deveco_core::ProjectStructureSnapshot> {
        scanner::structure::save(self, root, draft)
    }
    fn archived_releases(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::ArchivedRelease>> {
        cloud::archived_releases(root)
    }
    fn release_symbol_dir(&self, _root: &Path, directory: &Path) -> Option<std::path::PathBuf> {
        cloud::release_symbol_dir(directory)
    }
    fn preview_presets(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::PreviewPreset>> {
        let key = format!("preview.profiles.{}", root.display());
        self.db
            .load_setting_pub(&key)?
            .map(|v| {
                serde_json::from_str(&v)
                    .map_err(|e| open_deveco_core::CoreError::InvalidInput(e.to_string()))
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn save_preview_presets(
        &self,
        root: &Path,
        presets: &[open_deveco_core::PreviewPreset],
    ) -> CoreResult<()> {
        let mut ids = std::collections::HashSet::new();
        if presets.iter().any(|p| {
            p.id.trim().is_empty()
                || p.id.len() > 96
                || !ids.insert(&p.id)
                || !p.profile.valid()
                || p.corner_radius
                    .is_some_and(|r| r > p.profile.width.min(p.profile.height) / 2)
        }) {
            return Err(open_deveco_core::CoreError::InvalidInput(
                "invalid preview profile".into(),
            ));
        }
        let value = serde_json::to_string(presets)
            .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?;
        self.db.save_setting_pub(
            &format!("preview.profiles.{}", root.display()),
            Some(&value),
        )
    }

    fn wireless_history(&self) -> CoreResult<Vec<String>> {
        let Some(value) = self.db.load_setting_pub("devices.ip_history")? else {
            return Ok(Vec::new());
        };
        let addresses: Vec<String> =
            serde_json::from_str(&value).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        wireless_addresses(&addresses)
    }
    fn save_wireless_history(&self, addresses: &[String]) -> CoreResult<()> {
        let addresses = wireless_addresses(addresses)?;
        let json = serde_json::to_string(&addresses)
            .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        self.db.save_setting_pub(
            "devices.ip_history",
            (!addresses.is_empty()).then_some(json.as_str()),
        )
    }

    fn load_keymap(&self) -> CoreResult<open_deveco_core::KeymapSettings> {
        self.db.load_keymap()
    }
    fn save_keymap(&self, settings: &open_deveco_core::KeymapSettings) -> CoreResult<()> {
        self.db.save_keymap(settings)
    }
    fn load_layouts(&self) -> CoreResult<Option<open_deveco_core::LayoutSettings>> {
        self.db.load_layouts()
    }
    fn save_layouts(
        &self,
        settings: &open_deveco_core::LayoutSettings,
    ) -> CoreResult<Option<open_deveco_core::LayoutSettings>> {
        self.db.save_layouts(settings)
    }
    fn load_workspace_session(
        &self,
        root: &Path,
    ) -> CoreResult<Option<open_deveco_core::WorkspaceSession>> {
        self.db.load_workspace_session(root)
    }
    fn save_workspace_session(
        &self,
        root: &Path,
        session: &open_deveco_core::WorkspaceSession,
    ) -> CoreResult<()> {
        self.db.save_workspace_session(root, session)
    }
    fn load_bookmarks(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::Bookmark>> {
        self.db.load_bookmarks(root)
    }
    fn save_bookmarks(
        &self,
        root: &Path,
        bookmarks: &[open_deveco_core::Bookmark],
    ) -> CoreResult<()> {
        self.db.save_bookmarks(root, bookmarks)
    }
    fn load_bookmark_lists(
        &self,
        root: &Path,
    ) -> CoreResult<open_deveco_core::model::BookmarkWorkspaceLists> {
        self.db.load_bookmark_lists(root)
    }
    fn save_bookmark_lists(
        &self,
        root: &Path,
        lists: &open_deveco_core::model::BookmarkWorkspaceLists,
    ) -> CoreResult<()> {
        self.db.save_bookmark_lists(root, lists)
    }

    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        self.db.load_ui_locale().inspect_err(|err| {
            log::warn!("Failed to read ui.locale from SQLite: {err}");
        })
    }

    fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        log::info!("Persisting UI locale setting: {:?}", locale);
        self.db.save_ui_locale(locale).inspect_err(|err| {
            log::error!("Failed to save ui.locale: {err}");
        })
    }

    fn load_log_level(&self) -> CoreResult<Option<String>> {
        self.db.load_log_level().inspect_err(|err| {
            log::warn!("Failed to read log.level from SQLite: {err}");
        })
    }

    fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
        log::info!("Persisting log.level setting: {}", level.as_str());
        self.db.save_log_level(level.as_str()).inspect_err(|err| {
            log::error!("Failed to save log.level: {err}");
        })
    }

    fn normalize_toolchain_settings(&self, settings: ToolchainSettings) -> ToolchainSettings {
        toolchain::normalize(settings)
    }

    fn sdk_version_paths(
        &self,
        tools: &mut ToolchainSettings,
        root: &Path,
        version: &SdkInstalledVersion,
    ) {
        toolchain::apply_version_paths(tools, root, version);
    }

    fn diagnose_environment(
        &self,
        settings: &ToolchainSettings,
        registry: Option<&str>,
        proxy: Option<&str>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> CoreResult<open_deveco_core::EnvironmentReport> {
        diagnostics::check(
            settings,
            &self.db.load_preferences()?,
            registry,
            proxy,
            cancel,
        )
    }
    fn export_diagnostics(
        &self,
        report: &open_deveco_core::EnvironmentReport,
        logs: &[String],
        archive: &Path,
    ) -> CoreResult<()> {
        diagnostics::export(report, logs, archive)
    }
    fn analyze_ohpm(&self, root: &Path) -> CoreResult<open_deveco_core::OhpmAnalysis> {
        ohpm::analysis::analyze(root)
    }
    fn pin_ohpm_version(
        &self,
        root: &Path,
        conflict: &open_deveco_core::OhpmVersionConflict,
        version: &str,
    ) -> CoreResult<()> {
        ohpm::analysis::pin(root, conflict, version)
    }
    fn migration_model_versions(
        &self,
        root: &Path,
    ) -> CoreResult<open_deveco_core::migration::MigrationModelVersions> {
        migration::model_versions(root)
    }
    fn plan_migration(
        &self,
        request: &open_deveco_core::migration::MigrationPlanRequest,
    ) -> CoreResult<open_deveco_core::migration::MigrationPlan> {
        migration::plan(self, request)
    }
    fn apply_migration(
        &self,
        root: &Path,
        changes: &[open_deveco_core::migration::MigrationChange],
    ) -> CoreResult<open_deveco_core::migration::MigrationApplyReport> {
        migration::apply(self, root, changes)
    }
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(toolchain::detect_toolchain_settings())
    }

    fn watch_workspace(&self, workspace_root: &Path) -> CoreResult<()> {
        log::info!("Watching workspace directory {}", workspace_root.display());
        self.editorconfig.clear();
        self.watcher
            .watch(workspace_root)
            .and_then(|_| {
                self.history
                    .start(&self.db, &[workspace_root.to_path_buf()])
            })
            .inspect_err(|err| {
                log::error!(
                    "Failed to watch workspace {}: {err}",
                    workspace_root.display()
                );
            })
    }

    fn watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()> {
        self.editorconfig.clear();
        self.watcher.watch_folders(folders)?;
        self.history.start(&self.db, folders)
    }

    fn git_roots(&self, folders: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
        self.with_git(|| git::roots::discover(folders))
    }

    fn git_init(&self, folder: &Path) -> CoreResult<()> {
        self.with_git(|| git::roots::init(folder))
    }

    fn take_preview_changed(&self) -> bool {
        self.watcher.take_preview_changed()
    }

    fn take_git_changed(&self) -> bool {
        self.watcher.take_git_changed()
    }

    fn take_workspace_changed(&self) -> bool {
        match self.watcher.take_changes() {
            Some(paths) => {
                self.editorconfig.invalidate_watch_paths(&paths);
                true
            }
            None => false,
        }
    }

    fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
        self.watcher.take_changes().inspect(|paths| {
            self.editorconfig.invalidate_watch_paths(paths);
            self.history.changed(paths);
        })
    }

    fn resolve_resource(
        &self,
        workspace_root: &Path,
        resource_expr: &str,
    ) -> CoreResult<Option<String>> {
        if let Some(key) = scanner::resources::system_key(resource_expr) {
            let sdk = self
                .load_toolchain_settings()?
                .sdk_path
                .or_else(|| toolchain::detect_toolchain_settings().sdk_path);
            return match sdk {
                Some(sdk) => scanner::resources::resolve_system(Path::new(&sdk), key),
                None => Ok(None),
            };
        }
        scanner::resolve_resource(workspace_root, resource_expr)
    }

    fn kit_catalog(&self, sdk: &Path) -> CoreResult<open_deveco_core::kit::KitCatalog> {
        kit::catalog(
            sdk,
            Some(
                &open_deveco_core::AppPaths::discover()
                    .config_dir
                    .join("partner-sdks.toml"),
            ),
        )
    }
    fn kit_plan(
        &self,
        target: &open_deveco_core::kit::KitTarget,
        snippet: &open_deveco_core::kit::KitSnippet,
    ) -> CoreResult<open_deveco_core::kit::KitPlan> {
        kit::plan(target, snippet)
    }
    fn ohpm_repository(&self, root: &Path, registry: &str, confirm: bool) -> CoreResult<bool> {
        kit::repository(root, registry, confirm)
    }
    fn list_ohpm_modules(&self, workspace_root: &Path) -> CoreResult<Vec<OhpmModuleDeps>> {
        ohpm::list_ohpm_modules(workspace_root)
    }

    fn update_ohpm_dependency(
        &self,
        oh_package_path: &Path,
        package_name: &str,
        version: Option<&str>,
    ) -> CoreResult<PathBuf> {
        ohpm::update_ohpm_dependency(oh_package_path, package_name, version)
    }

    fn search_ohpm_registry(
        &self,
        custom_host: Option<&str>,
        keywords: &str,
        page: u32,
    ) -> CoreResult<OhpmSearchResult> {
        let prefs = self.db.load_preferences()?;
        ohpm::search_ohpm_registry(None, custom_host, keywords, page, &prefs)
    }

    fn search_ohpm_registry_in(
        &self,
        dir: &Path,
        custom_host: Option<&str>,
        keywords: &str,
        page: u32,
    ) -> CoreResult<OhpmSearchResult> {
        ohpm::search_ohpm_registry(
            Some(dir),
            custom_host,
            keywords,
            page,
            &self.db.load_preferences()?,
        )
    }

    fn fetch_ohpm_categories(
        &self,
        dir: &Path,
        custom_host: Option<&str>,
    ) -> CoreResult<OhpmCategoryCatalog> {
        ohpm::fetch_ohpm_categories(Some(dir), custom_host, &self.db.load_preferences()?)
    }

    fn fetch_ohpm_package_detail(
        &self,
        dir: &Path,
        custom_host: Option<&str>,
        package_name: &str,
    ) -> CoreResult<OhpmPackageDetail> {
        ohpm::fetch_ohpm_package_detail(
            Some(dir),
            custom_host,
            package_name,
            &self.db.load_preferences()?,
        )
    }

    fn fetch_ohpm_package_changelog(
        &self,
        dir: &Path,
        custom_host: Option<&str>,
        package_name: &str,
        version: Option<&str>,
        language: Option<&str>,
    ) -> CoreResult<OhpmPackageChangelog> {
        ohpm::fetch_ohpm_package_changelog(
            Some(dir),
            custom_host,
            package_name,
            version,
            language,
            &self.db.load_preferences()?,
        )
    }

    fn fetch_ohpm_package_readme(
        &self,
        dir: &Path,
        custom_host: Option<&str>,
        package_name: &str,
        version: Option<&str>,
        language: Option<&str>,
    ) -> CoreResult<OhpmPackageReadme> {
        ohpm::fetch_ohpm_package_readme(
            Some(dir),
            custom_host,
            package_name,
            version,
            language,
            &self.db.load_preferences()?,
        )
    }

    fn update_ohpm_dependency_scoped(
        &self,
        oh_package_path: &Path,
        scope: OhpmDepScope,
        package_name: &str,
        version: Option<&str>,
    ) -> CoreResult<PathBuf> {
        ohpm::update_ohpm_dependency_scoped(oh_package_path, scope, package_name, version)
    }

    fn load_ohpm_custom_host(&self) -> CoreResult<Option<String>> {
        self.db.load_ohpm_custom_host().inspect_err(|err| {
            log::warn!("Failed to load ohpm.custom_host from SQLite: {err}");
        })
    }

    fn save_ohpm_custom_host(&self, host: Option<&str>) -> CoreResult<()> {
        log::info!("Persisting ohpm.custom_host setting");
        self.db.save_ohpm_custom_host(host).inspect_err(|err| {
            log::error!("Failed to save ohpm.custom_host: {err}");
        })
    }

    fn remove_recent_project(&self, root: &Path) -> CoreResult<()> {
        log::info!("Removing recent project from SQLite: {}", root.display());
        self.db.remove_recent_project(root).inspect_err(|err| {
            log::error!("Failed to remove recent project {}: {err}", root.display());
        })
    }

    fn remove_missing_recent_projects(&self, paths: &[PathBuf]) -> CoreResult<Vec<PathBuf>> {
        self.db.remove_missing_recent_projects(paths)
    }

    fn open_project_terminal(&self, root: &Path) -> CoreResult<()> {
        project_terminal::open(root, &self.db.load_preferences()?.external_terminal)
    }

    fn add_module(
        &self,
        root: &Path,
        config: &open_deveco_core::NewModuleConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_module(root, config)
    }
    fn add_module_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewModuleConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_module_with_task(root, config, Some(task))
    }
    fn add_page(
        &self,
        root: &Path,
        config: &open_deveco_core::NewPageConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_page(root, config)
    }
    fn add_page_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewPageConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_page_with_task(root, config, Some(task))
    }
    fn add_widget(
        &self,
        root: &Path,
        config: &open_deveco_core::NewWidgetConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_widget(root, config)
    }
    fn add_widget_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewWidgetConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_widget_with_task(root, config, Some(task))
    }
    fn add_kit(
        &self,
        root: &Path,
        config: &open_deveco_core::NewKitConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_kit(root, config)
    }
    fn add_kit_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewKitConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_kit_with_task(root, config, Some(task))
    }
    fn add_napi(
        &self,
        root: &Path,
        config: &open_deveco_core::NewNapiConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_napi(root, config)
    }
    fn add_napi_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewNapiConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_napi_with_task(root, config, Some(task))
    }
    fn read_manifest(
        &self,
        kind: open_deveco_core::ManifestKind,
        source: &str,
    ) -> CoreResult<serde_json::Value> {
        manifest::read(kind, source)
    }
    fn patch_manifest(
        &self,
        kind: open_deveco_core::ManifestKind,
        source: &str,
        edited: &serde_json::Value,
    ) -> CoreResult<String> {
        manifest::patch(kind, source, edited)
    }
    fn manifest_catalog(
        &self,
        file: &Path,
        sdk: &Path,
    ) -> CoreResult<open_deveco_core::ManifestCatalog> {
        manifest::catalog(file, sdk)
    }
    fn add_worker(
        &self,
        root: &Path,
        config: &open_deveco_core::NewWorkerConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_worker(root, config)
    }
    fn add_startup_task(
        &self,
        root: &Path,
        config: &open_deveco_core::NewStartupTaskConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_startup_task(root, config)
    }
    fn add_insight_intent(
        &self,
        root: &Path,
        config: &open_deveco_core::NewInsightIntentConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_insight_intent(root, config)
    }
    fn add_ability(
        &self,
        root: &Path,
        config: &open_deveco_core::NewAbilityConfig,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_ability(root, config)
    }
    fn add_ability_with_progress(
        &self,
        root: &Path,
        config: &open_deveco_core::NewAbilityConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::ScaffoldResult> {
        scaffold::add_ability_with_task(root, config, Some(task))
    }
    fn create_project_with_entry(
        &self,
        config: &NewProjectConfig,
        source: &str,
    ) -> CoreResult<ProjectInfo> {
        let info = scanner::with_entry(config, Some(source))?;
        if let Err(error) = self.db.upsert_project(&info) {
            let _ = std::fs::remove_dir_all(&info.root);
            return Err(error);
        }
        Ok(info)
    }
    fn create_project_with_entry_with_progress(
        &self,
        config: &NewProjectConfig,
        source: &str,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        let info = scanner::with_entry_progress(config, Some(source), task)?;
        if let Err(error) = self.db.upsert_project(&info) {
            let _ = std::fs::remove_dir_all(&info.root);
            return Err(error);
        }
        Ok(info)
    }
    fn create_project_with_files_with_progress(
        &self,
        config: &NewProjectConfig,
        source: Option<&str>,
        files: &[(String, String)],
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        let info = scanner::with_entry_files_progress(config, source, files, task)?;
        if let Err(error) = self.db.upsert_project(&info) {
            let _ = std::fs::remove_dir_all(&info.root);
            return Err(error);
        }
        Ok(info)
    }
    fn create_scaffold_files(&self, root: &Path, files: &[(String, String)]) -> CoreResult<()> {
        let result = scanner::create_scaffold_files(root, files);
        if result.is_ok() {
            for (path, _) in files {
                let path = Path::new(path);
                if editor_support::is_editorconfig_path(path) {
                    self.editorconfig.invalidate_path(&root.join(path));
                }
            }
        }
        result
    }

    fn project_sdk_health(&self, root: &Path) -> Vec<(u32, open_deveco_core::HealthStatus)> {
        diagnostics::project_sdk_health(root)
    }

    fn project_sdk_versions(&self, root: &Path) -> Vec<open_deveco_core::ProjectSdkVersion> {
        toolchain::project_sdk_versions(root)
    }

    fn project_input_error(
        &self,
        config: &NewProjectConfig,
    ) -> Option<open_deveco_core::ProjectInputError> {
        if config.options.arkui_x.is_some() {
            arkui_x::validate(config).err()
        } else {
            scanner::validate_project(config).err()
        }
    }

    fn project_templates(
        &self,
        source: &str,
    ) -> CoreResult<Vec<open_deveco_core::ProjectTemplateMeta>> {
        catalog::load(source)
    }
    fn project_templates_with_progress(
        &self,
        source: &str,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<Vec<open_deveco_core::ProjectTemplateMeta>> {
        catalog::load_with_task(source, task)
    }

    fn create_project(&self, config: &NewProjectConfig) -> CoreResult<ProjectInfo> {
        log::info!(
            "Creating project '{}' ({:?}) under {}",
            config.project_name,
            config.template,
            config.parent_dir.display()
        );
        let info = scanner::create_project(config).inspect_err(|err| {
            log::error!("Failed to create project '{}': {err}", config.project_name);
        })?;
        if let Err(err) = self.db.upsert_project(&info) {
            log::error!(
                "Failed to persist newly created project '{}' to SQLite: {err}",
                info.name
            );
            let _ = std::fs::remove_dir_all(&info.root);
            return Err(err);
        }
        Ok(info)
    }
    fn create_project_with_progress(
        &self,
        config: &NewProjectConfig,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<ProjectInfo> {
        log::info!(
            "Creating project '{}' ({:?}) under {}",
            config.project_name,
            config.template,
            config.parent_dir.display()
        );
        let info = scanner::create_project_with_progress(config, task).inspect_err(|err| {
            log::error!("Failed to create project '{}': {err}", config.project_name);
        })?;
        if let Err(err) = self.db.upsert_project(&info) {
            log::error!(
                "Failed to persist newly created project '{}' to SQLite: {err}",
                info.name
            );
            let _ = std::fs::remove_dir_all(&info.root);
            return Err(err);
        }
        Ok(info)
    }

    fn search_workspace_text(
        &self,
        workspace_root: &Path,
        query: &str,
        case_sensitive: bool,
        limit: usize,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        self.search_workspace(
            workspace_root,
            &open_deveco_core::WorkspaceSearchOptions {
                query: query.into(),
                case_sensitive,
                limit,
                ..Default::default()
            },
        )
        .inspect_err(|err| {
            log::error!(
                "Workspace text search failed under {}: {err}",
                workspace_root.display()
            );
        })
    }

    fn search_workspace(
        &self,
        root: &Path,
        options: &open_deveco_core::WorkspaceSearchOptions,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        let syntax = self.syntax_service();
        scanner::search::search(root, options, syntax.as_deref())
    }
    /// Find against the latest editor snapshots, without writing the files.
    fn search_workspace_buffers(
        &self,
        root: &Path,
        options: &open_deveco_core::WorkspaceSearchOptions,
        buffers: &std::collections::BTreeMap<std::path::PathBuf, String>,
    ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
        let syntax = self.syntax_service();
        scanner::search::with_buffers(root, options, buffers, syntax.as_deref())
    }

    fn workspace_search_line(
        &self,
        root: &Path,
        options: &open_deveco_core::WorkspaceSearchOptions,
        hit: &WorkspaceSearchMatch,
        buffer: Option<&str>,
    ) -> CoreResult<Option<String>> {
        let syntax = self.syntax_service();
        scanner::search::matched_line(root, options, hit, buffer, syntax.as_deref())
    }

    fn preview_workspace_replace(
        &self,
        root: &Path,
        request: &open_deveco_core::WorkspaceReplaceRequest,
    ) -> CoreResult<open_deveco_core::WorkspaceReplacePreview> {
        let syntax = self.syntax_service();
        scanner::search::preview(root, request, syntax.as_deref())
    }
    fn replace_workspace_text(
        &self,
        root: &Path,
        request: &open_deveco_core::WorkspaceReplaceRequest,
        preview: &open_deveco_core::WorkspaceReplacePreview,
    ) -> CoreResult<open_deveco_core::WorkspaceReplaceReport> {
        let syntax = self.syntax_service();
        let report = scanner::search::replace(self, root, request, preview, syntax.as_deref())?;
        for relative in &report.changed_files {
            let path = Path::new(relative);
            if editor_support::is_editorconfig_path(path) {
                self.editorconfig.invalidate_path(&root.join(path));
            }
        }
        Ok(report)
    }
    fn resource_catalog(&self, root: &Path) -> CoreResult<open_deveco_core::ResourceCatalog> {
        scanner::resource_edit::catalog(root)
    }
    fn add_resource_qualifier(
        &self,
        root: &Path,
        directory: &Path,
        qualifier: &str,
    ) -> CoreResult<PathBuf> {
        scanner::resource_edit::add_qualifier(root, directory, qualifier)
    }
    fn import_resource_media(
        &self,
        root: &Path,
        directory: &Path,
        qualifier: &str,
        source: &Path,
    ) -> CoreResult<PathBuf> {
        scanner::resource_edit::import_media(root, directory, qualifier, source)
    }
    fn export_resource_media(
        &self,
        root: &Path,
        file: &Path,
        destination: &Path,
    ) -> CoreResult<()> {
        scanner::resource_edit::export_media(root, file, destination)
    }
    fn upsert_resource(
        &self,
        root: &Path,
        edit: &open_deveco_core::ResourceEdit,
    ) -> CoreResult<PathBuf> {
        scanner::resource_edit::upsert(self, root, edit)
    }
    fn create_translation_file(&self, root: &Path, file: &Path, contents: &str) -> CoreResult<()> {
        scanner::resource_edit::create_translation(self, root, file, contents)
    }
    fn resource_thumbnail(
        &self,
        root: &Path,
        file: &Path,
    ) -> CoreResult<open_deveco_core::ResourceThumbnail> {
        scanner::resource_edit::thumbnail(root, file)
    }
    fn read_media_preview(
        &self,
        root: &Path,
        file: &Path,
    ) -> CoreResult<open_deveco_core::MediaPreview> {
        scanner::resource_edit::read_media_preview(root, file)
    }
    fn estimate_image_conversion(
        &self,
        root: &Path,
        request: &open_deveco_core::ImageConvertRequest,
    ) -> CoreResult<open_deveco_core::ImageConvertReport> {
        scanner::image_convert::estimate(root, request)
    }
    fn convert_images(
        &self,
        root: &Path,
        request: &open_deveco_core::ImageConvertRequest,
    ) -> CoreResult<open_deveco_core::ImageConvertReport> {
        scanner::image_convert::convert(root, request)
    }
    fn preview_image_conversion(
        &self,
        root: &Path,
        source: &Path,
        options: &open_deveco_core::ImageConvertOptions,
    ) -> CoreResult<open_deveco_core::ImageConvertPreview> {
        scanner::image_convert::preview(root, source, options)
    }
    fn resource_table(
        &self,
        root: &Path,
        directory: &Path,
        kind: &str,
    ) -> CoreResult<open_deveco_core::ResourceTable> {
        scanner::resource_edit::table(root, directory, kind)
    }
    fn delete_resource(
        &self,
        root: &Path,
        request: &open_deveco_core::ResourceDelete,
    ) -> CoreResult<PathBuf> {
        scanner::resource_edit::delete(self, root, request)
    }
    fn create_layered_icon(
        &self,
        root: &Path,
        request: &open_deveco_core::LayeredIconRequest,
    ) -> CoreResult<open_deveco_core::LayeredIconResult> {
        scanner::resource_edit::layered_icon(self, root, request)
    }
    fn list_ai_chats(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::ai::ChatRecord>> {
        self.db.list_ai_chats(root)
    }
    fn save_ai_chat(&self, root: &Path, chat: &open_deveco_core::ai::ChatRecord) -> CoreResult<()> {
        self.db.save_ai_chat(root, chat)
    }
    fn save_local_history(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &str,
        label: Option<&str>,
    ) -> CoreResult<()> {
        self.db
            .save_local_history(workspace_root, relative_path, content, label)
            .inspect_err(|err| {
                log::error!("Failed to save local history for '{relative_path}': {err}");
            })
    }
    fn save_local_history_bytes(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &[u8],
        label: Option<&str>,
    ) -> CoreResult<()> {
        let encoding = history::encoding::document_encoding(content, None).inspect_err(|err| {
            log::error!("Failed to record local history for '{relative_path}': {err}");
        })?;
        self.db
            .save_local_history_encoded(workspace_root, relative_path, content, encoding, label)
            .inspect_err(|err| {
                log::error!("Failed to save local history for '{relative_path}': {err}");
            })
    }
    fn save_local_history_encoded(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        content: &[u8],
        encoding: open_deveco_core::FileEncoding,
        label: Option<&str>,
    ) -> CoreResult<()> {
        self.db
            .save_local_history_encoded(workspace_root, relative_path, content, encoding, label)
            .inspect_err(|err| {
                log::error!("Failed to save local history for '{relative_path}': {err}");
            })
    }
    fn editorconfig_for_file(
        &self,
        root: &Path,
        file: &Path,
    ) -> open_deveco_core::EditorConfigOptions {
        self.editorconfig.resolve(root, file)
    }
    fn load_copyright_settings(
        &self,
        root: &Path,
    ) -> CoreResult<open_deveco_core::CopyrightSettings> {
        editor_support::load_copyright(root)
    }
    fn save_copyright_settings(
        &self,
        root: &Path,
        settings: &open_deveco_core::CopyrightSettings,
    ) -> CoreResult<()> {
        editor_support::save_copyright(root, settings)
    }
    fn format_copyright_header(
        &self,
        path: &Path,
        settings: &open_deveco_core::CopyrightSettings,
        project_name: &str,
        year: u32,
    ) -> Option<String> {
        editor_support::format_copyright_header(path, settings, project_name, year)
    }
    fn update_copyright_headers(
        &self,
        root: &Path,
        settings: &open_deveco_core::CopyrightSettings,
        year: u32,
    ) -> CoreResult<open_deveco_core::CopyrightUpdate> {
        editor_support::update_copyright_headers(root, settings, year)
    }
    fn shared_search_scopes(
        &self,
        root: &Path,
    ) -> CoreResult<Vec<open_deveco_core::model::SearchScope>> {
        editor_support::shared_scopes(root)
    }
    fn save_shared_search_scopes(
        &self,
        root: &Path,
        before: &[open_deveco_core::model::SearchScope],
        next: &[open_deveco_core::model::SearchScope],
    ) -> CoreResult<()> {
        editor_support::save_shared_scopes(root, before, next)
    }
    fn load_todo_patterns(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::TodoPattern>> {
        editor_support::load_todo_patterns(root)
    }
    fn save_todo_patterns(
        &self,
        root: &Path,
        patterns: &[open_deveco_core::TodoPattern],
    ) -> CoreResult<()> {
        editor_support::save_todo_patterns(root, patterns)
    }
    fn scan_todos(
        &self,
        root: &Path,
        patterns: &[open_deveco_core::TodoPattern],
    ) -> CoreResult<Vec<open_deveco_core::TodoMatch>> {
        editor_support::scan_todos(root, patterns)
    }
    fn scan_todos_in_file(
        &self,
        path: &Path,
        patterns: &[open_deveco_core::TodoPattern],
    ) -> CoreResult<Vec<open_deveco_core::TodoMatch>> {
        editor_support::scan_todos_in_file(path, patterns)
    }
    fn scan_todo_patterns(
        &self,
        path: &Path,
        is_file: bool,
        patterns: &[open_deveco_core::TodoPattern],
        multiline: bool,
    ) -> CoreResult<Vec<open_deveco_core::TodoMatch>> {
        editor_support::scan_todo_patterns(path, is_file, patterns, multiline)
    }
    fn scan_todo_buffer(
        &self,
        path: &Path,
        text: &str,
        patterns: &[open_deveco_core::TodoPattern],
        multiline: bool,
    ) -> CoreResult<Vec<open_deveco_core::TodoMatch>> {
        editor_support::scan_todo_buffer(path, text, patterns, multiline)
    }
    fn load_spell_dictionary(&self, root: &Path) -> CoreResult<Vec<String>> {
        editor_support::load_spell_dictionary(root)
    }
    fn save_spell_dictionary(&self, root: &Path, words: &[String]) -> CoreResult<()> {
        editor_support::save_spell_dictionary(root, words)
    }
    fn unified_diff(&self, left_label: &str, left: &str, right_label: &str, right: &str) -> String {
        editor_support::unified_diff(left_label, left, right_label, right)
    }

    fn compare_directories(
        &self,
        left: &Path,
        right: &Path,
    ) -> CoreResult<open_deveco_core::diff::DirectoryComparison> {
        editor_support::compare_directories(left, right)
    }

    fn sync_comparison_entry(&self, source: &Path, target: &Path) -> CoreResult<()> {
        let result = editor_support::sync_comparison_entry(source, target);
        if result.is_ok() {
            self.editorconfig.invalidate_path(target);
        }
        result
    }

    fn write_compare_file(&self, path: &Path, content: &str) -> CoreResult<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                CoreError::Internal(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        self.write_project_file(path, content)
    }

    fn write_history_document(&self, root: &Path, path: &Path, content: &str) -> CoreResult<()> {
        let result = history::review::write(self, root, path, content);
        if result.is_ok() && editor_support::is_editorconfig_path(path) {
            self.editorconfig.invalidate_path(&root.join(path));
        }
        result
    }
    fn write_history_bytes_document(
        &self,
        root: &Path,
        path: &Path,
        content: &[u8],
    ) -> CoreResult<()> {
        self.write_history_encoded_document_impl(root, path, content, None)
    }
    fn write_history_encoded_document(
        &self,
        root: &Path,
        path: &Path,
        content: &[u8],
        encoding: open_deveco_core::FileEncoding,
    ) -> CoreResult<()> {
        self.write_history_encoded_document_impl(root, path, content, Some(encoding))
    }
    fn review_local_history(
        &self,
        root: &Path,
        scope: &str,
        directory: bool,
        selected: i64,
        mode: open_deveco_core::history::ReviewMode,
    ) -> CoreResult<open_deveco_core::history::Review> {
        self.history.flush(root)?;
        history::review::prepare(self, root, scope, directory, selected, mode)
    }
    fn apply_history_review(
        &self,
        root: &Path,
        review: &open_deveco_core::history::Review,
    ) -> CoreResult<Vec<PathBuf>> {
        history::review::apply(self, root, review)
    }
    fn export_history_patch(
        &self,
        root: &Path,
        review: &open_deveco_core::history::Review,
        destination: &Path,
        reverse: bool,
    ) -> CoreResult<()> {
        history::review::export(self, root, review, destination, reverse)
    }
    fn local_history_timeline(
        &self,
        root: &Path,
        path: &str,
        directory: bool,
        query: &str,
    ) -> CoreResult<open_deveco_core::history::Timeline> {
        self.history.flush(root)?;
        self.db.history_timeline(root, path, directory, query)
    }
    fn preview_local_history(
        &self,
        root: &Path,
        id: i64,
    ) -> CoreResult<open_deveco_core::history::Preview> {
        history::preview(self, root, id)
    }
    fn restore_local_history(
        &self,
        root: &Path,
        ids: &[i64],
        expected: Option<&str>,
    ) -> CoreResult<Vec<PathBuf>> {
        history::restore(self, root, ids, expected)
    }
    fn label_local_history_entry(&self, root: &Path, path: &str, label: &str) -> CoreResult<()> {
        history::label(self, root, path, label)
    }
    fn set_local_history_days(&self, days: u16) -> CoreResult<()> {
        self.db.set_history_days(days)
    }
    fn list_local_history(
        &self,
        workspace_root: &Path,
        relative_path: &str,
    ) -> CoreResult<Vec<LocalHistoryEntry>> {
        self.db
            .list_local_history(workspace_root, relative_path)
            .inspect_err(|err| {
                log::error!("Failed to list local history for '{relative_path}': {err}");
            })
    }

    fn git_vcs(
        &self,
        workspace_root: &Path,
        request: &open_deveco_core::plugin::vcs::Request,
    ) -> CoreResult<open_deveco_core::plugin::vcs::Response> {
        self.enforce_vcs_pre_commit(
            workspace_root,
            &request.operation,
            request.confirmation.as_ref(),
            None,
        )?;
        self.with_git(|| git::vcs::execute(workspace_root, request))
    }

    fn git_sync_plan(
        &self,
        roots: &[PathBuf],
        operation: &open_deveco_core::plugin::vcs::Operation,
        generation: u64,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::git_sync::Plan> {
        self.with_git_task(Some(task), || {
            git::vcs::sync::plan(roots, operation, generation, task)
        })
    }

    fn git_sync_apply(
        &self,
        plan: &open_deveco_core::git_sync::Plan,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::git_sync::Outcome> {
        if let Some(plugins) = self
            .plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            for step in &plan.steps {
                if let Some(preview) = &step.preview {
                    enforce_vcs_pre_commit_with_service(
                        &plugins,
                        &step.root,
                        &plan.operation,
                        preview,
                        Some(task.flag()),
                    )?;
                }
            }
        }
        self.with_git_task(Some(task), || git::vcs::sync::apply(plan, task))
    }

    fn git_vcs_with_progress(
        &self,
        workspace_root: &Path,
        request: &open_deveco_core::plugin::vcs::Request,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<open_deveco_core::plugin::vcs::Response> {
        task.check()?;
        self.enforce_vcs_pre_commit(
            workspace_root,
            &request.operation,
            request.confirmation.as_ref(),
            Some(task.flag()),
        )?;
        self.with_git_task(Some(task), || git::vcs::execute(workspace_root, request))
    }

    fn git_change_lists(
        &self,
        root: &Path,
        request: &open_deveco_core::change_lists::Request,
    ) -> CoreResult<open_deveco_core::change_lists::Snapshot> {
        self.with_git(|| git::vcs::change_lists::execute(root, request))
    }

    fn git_lint_changes(&self, root: &Path) -> CoreResult<Vec<open_deveco_core::LintChange>> {
        self.with_git(|| git::vcs::lint_changes(root))
    }

    fn git_format_changes(
        &self,
        root: &Path,
        path: &str,
        buffer: &str,
        formatted: &str,
    ) -> CoreResult<String> {
        let info = self.git_line_changes(root, path, buffer, false)?;
        Ok(git::vcs::format_changes(buffer, formatted, &info.changes))
    }

    fn git_line_changes(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        buffer: &str,
        annotate: bool,
    ) -> CoreResult<open_deveco_core::plugin::vcs::GitEditorInfo> {
        self.with_git(|| git::vcs::editor_info(workspace_root, relative_path, buffer, annotate))
    }

    fn git_editor_info(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        buffer: &str,
        annotate: Option<&open_deveco_core::plugin::vcs::AnnotateOptions>,
    ) -> CoreResult<open_deveco_core::plugin::vcs::GitEditorInfo> {
        self.with_git(|| {
            git::vcs::editor_info_with(workspace_root, relative_path, buffer, annotate)
        })
    }

    fn git_annotate_revision(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        revision: &str,
        options: &open_deveco_core::plugin::vcs::AnnotateOptions,
    ) -> CoreResult<open_deveco_core::plugin::vcs::AnnotatedRevision> {
        self.with_git(|| {
            git::vcs::annotate_revision(workspace_root, relative_path, revision, options)
        })
    }

    fn git_editor_hunk(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        buffer: &str,
        change: &open_deveco_core::plugin::vcs::GitLineChange,
    ) -> CoreResult<Option<open_deveco_core::plugin::vcs::Operation>> {
        self.with_git(|| git::vcs::editor_hunk(workspace_root, relative_path, buffer, change))
    }

    fn git_branch(&self, workspace_root: &Path) -> CoreResult<Option<String>> {
        self.with_git(|| git::git_branch(workspace_root))
    }

    fn git_clone(&self, repo_url: &str, target_dir: &Path) -> CoreResult<()> {
        log::info!("Cloning git repository to {}", target_dir.display());
        self.with_git(|| git::git_clone(repo_url, target_dir))
            .inspect_err(|err| {
                log::error!("git clone failed: {err}");
            })
    }

    fn git_clone_with_progress(
        &self,
        repo_url: &str,
        target_dir: &Path,
        task: &open_deveco_core::TaskContext,
    ) -> CoreResult<()> {
        self.with_git_task(Some(task), || {
            git::clone_with_task(repo_url, target_dir, task)
        })
    }

    fn git_file_history(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        limit: usize,
    ) -> CoreResult<Vec<GitCommitEntry>> {
        self.with_git(|| git::git_file_history(workspace_root, relative_path, limit))
    }

    fn git_diff_file(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        commit: Option<&str>,
    ) -> CoreResult<String> {
        self.with_git(|| git::git_diff_file(workspace_root, relative_path, commit))
    }

    fn git_show_file_at_commit(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        commit: &str,
    ) -> CoreResult<String> {
        self.with_git(|| git::git_show_file_at_commit(workspace_root, relative_path, commit))
    }

    fn git_rollback_file(&self, workspace_root: &Path, relative_path: &str) -> CoreResult<()> {
        log::warn!("Rolling back '{}' via git checkout", relative_path);
        self.with_git(|| git::git_rollback_file(workspace_root, relative_path))
            .inspect_err(|err| {
                log::error!("git rollback failed for '{relative_path}': {err}");
            })
    }

    fn load_git_favorite_branches(&self, repo_root: &Path) -> CoreResult<Vec<String>> {
        self.db.load_git_favorite_branches(repo_root)
    }

    fn save_git_favorite_branches(&self, repo_root: &Path, refs: &[String]) -> CoreResult<()> {
        self.db.save_git_favorite_branches(repo_root, refs)
    }
}

impl open_deveco_core::SdkService for ProjectManager {
    fn name(&self) -> &'static str {
        "sdk-manager(scan+download+verify+extract)"
    }

    fn scan_installed_versions(&self, sdk_root: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
        sdk_manager::scan_installed_versions(sdk_root)
    }

    fn offline_sdk_package(
        &self,
        archive: &Path,
        api_version: &str,
        component: open_deveco_core::SdkComponentKind,
    ) -> CoreResult<SdkPackageInfo> {
        sdk_manager::offline_sdk_package(archive, api_version, component)
    }

    fn list_sdk_packages(
        &self,
        sdk_root: &Path,
        mirror_url: Option<&str>,
        proxy_url: Option<&str>,
    ) -> CoreResult<Vec<SdkPackageInfo>> {
        let installed = sdk_manager::scan_installed_versions(sdk_root)?;
        sdk_manager::fetch_packages(sdk_root, mirror_url, proxy_url, &installed)
    }

    fn install_sdk_packages(
        &self,
        sdk_root: &Path,
        packages: &[SdkPackageInfo],
        mirror_url: Option<&str>,
        proxy_url: Option<&str>,
        progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
        cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> CoreResult<Vec<SdkInstalledVersion>> {
        let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            self.sdk_cancels
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(token.clone());
        }
        struct Reset<'a> {
            tokens: &'a std::sync::Mutex<Vec<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
            token: &'a std::sync::Arc<std::sync::atomic::AtomicBool>,
        }
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.tokens
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|t| !std::sync::Arc::ptr_eq(t, self.token));
            }
        }
        let _guard = Reset {
            tokens: &self.sdk_cancels,
            token: &token,
        };
        let combined = || cancelled() || token.load(Ordering::Acquire);
        sdk_manager::install_packages(
            sdk_root, packages, mirror_url, proxy_url, progress, &combined,
        )
    }

    fn uninstall_sdk_package(
        &self,
        sdk_root: &Path,
        api_version: &str,
        component: Option<&str>,
    ) -> CoreResult<()> {
        sdk_manager::uninstall_sdk_package(sdk_root, api_version, component)
    }

    fn load_sdk_manager_config(&self) -> CoreResult<SdkManagerConfig> {
        Ok(SdkManagerConfig {
            install_dir: self
                .db
                .load_setting_pub(sdk_manager::CONFIG_KEY_INSTALL_DIR)?,
            mirror_url: self.db.load_setting_pub(sdk_manager::CONFIG_KEY_MIRROR)?,
            proxy_url: self.db.load_setting_pub(sdk_manager::CONFIG_KEY_PROXY)?,
            active_version: self
                .db
                .load_setting_pub(sdk_manager::CONFIG_KEY_ACTIVE_VERSION)?,
        })
    }

    fn save_sdk_manager_config(&self, config: &SdkManagerConfig) -> CoreResult<()> {
        self.db.save_settings_pub(&[
            (
                sdk_manager::CONFIG_KEY_INSTALL_DIR,
                config.install_dir.as_deref(),
            ),
            (sdk_manager::CONFIG_KEY_MIRROR, config.mirror_url.as_deref()),
            (sdk_manager::CONFIG_KEY_PROXY, config.proxy_url.as_deref()),
            (
                sdk_manager::CONFIG_KEY_ACTIVE_VERSION,
                config.active_version.as_deref(),
            ),
        ])
    }

    fn cancel_sdk_task(&self) -> CoreResult<()> {
        for token in self
            .sdk_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            token.store(true, Ordering::Release);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use open_deveco_core::{CoreError, ModuleKind, ProjectTemplateKind};

    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(tag: &str) -> PathBuf {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("open_deveco_proj_{tag}_{uniq}_{seq}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn preview_presets_are_project_local_and_validate_before_writing() {
        use open_deveco_core::PreviewPreset;
        let dir = temp_test_dir("preview");
        let db = dir.join("history.db");
        let project = ProjectManager::with_db_path(db.clone());
        let first = dir.join("one");
        let preset = PreviewPreset {
            id: "Reader".into(),
            profile: Default::default(),
            corner_radius: Some(28),
        };
        let presets = std::slice::from_ref(&preset);
        project.save_preview_presets(&first, presets).unwrap();
        assert!(
            project
                .save_preview_presets(&first, &[preset.clone(), preset.clone()])
                .is_err()
        );
        drop(project);

        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(reopened.preview_presets(&first).unwrap(), presets);
        assert!(
            reopened
                .preview_presets(&dir.join("two"))
                .unwrap()
                .is_empty()
        );
        reopened.save_preview_presets(&first, &[]).unwrap();
        assert!(reopened.preview_presets(&first).unwrap().is_empty());
        drop(reopened);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn editorconfig_cache_invalidates_through_file_operations() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = ProjectManager::with_db_path(root.join("history.db"));
        let file = root.join("entry/src/Index.ets");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let config = root.join(".editorconfig");
        fs::write(
            &config,
            "root = true\n[*.ets]\nindent_style = space\nindent_size = 2\n",
        )
        .unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(2)
        );

        // Raw disk writes stay invisible until the service or watcher invalidates.
        fs::write(
            &config,
            "root = true\n[*.ets]\nindent_style = space\nindent_size = 4\n",
        )
        .unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(2)
        );

        project
            .write_project_file(
                &config,
                "root = true\n[*.ets]\nindent_style = space\nindent_size = 4\n",
            )
            .unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(4)
        );

        let nested_rel = PathBuf::from("entry/.editorconfig");
        project
            .create_project_entry(root, &nested_rel, false)
            .unwrap();
        let nested = root.join(&nested_rel);
        project
            .write_project_file(
                &nested,
                "root = true\n[*.ets]\nindent_style = tab\ntab_width = 3\nindent_size = tab\n",
            )
            .unwrap();
        let nested_options = project.editorconfig_for_file(root, &file);
        assert_eq!(nested_options.indent_size, Some(3));
        assert_eq!(
            nested_options.indent_style,
            Some(open_deveco_core::IndentStyle::Tab)
        );

        let backup = root.join("entry/.editorconfig.bak");
        project.rename_project_file(&nested, &backup).unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(4)
        );
        project.rename_project_file(&backup, &nested).unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(3)
        );

        project.delete_project_entry(root, &nested_rel).unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &file).indent_size,
            Some(4)
        );

        let source_rel = PathBuf::from("entry/moved");
        project
            .create_project_entry(root, &source_rel, true)
            .unwrap();
        let moved_dir = root.join(&source_rel);
        let moved_config = moved_dir.join(".editorconfig");
        project
            .write_project_file(&moved_config, "root = true\n[*.ets]\nindent_size = 5\n")
            .unwrap();
        let moved_file = moved_dir.join("Page.ets");
        assert_eq!(
            project.editorconfig_for_file(root, &moved_file).indent_size,
            Some(5)
        );

        project
            .transfer_project_entries(
                root,
                &[(PathBuf::from("entry/moved"), PathBuf::from("moved"))],
                true,
            )
            .unwrap();
        let copied_file = root.join("moved/Page.ets");
        assert_eq!(
            project
                .editorconfig_for_file(root, &copied_file)
                .indent_size,
            Some(5)
        );
        fs::remove_dir_all(root.join("moved")).unwrap();
        project
            .transfer_project_entries(
                root,
                &[(PathBuf::from("entry/moved"), PathBuf::from("moved"))],
                false,
            )
            .unwrap();
        assert_eq!(
            project.editorconfig_for_file(root, &moved_file).indent_size,
            Some(4)
        );
        assert_eq!(
            project
                .editorconfig_for_file(root, &copied_file)
                .indent_size,
            Some(5)
        );
    }

    #[test]
    fn named_layouts_survive_restart_independently_of_project_sessions() {
        use open_deveco_core::{
            DockMode, DockSlot, LayoutSettings, ToolPlacement, WorkspaceDock, WorkspaceSession,
            WorkspaceTab,
        };
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("workbench.db");
        let project = ProjectManager::with_db_path(db.clone());
        assert_eq!(project.load_layouts().unwrap(), None);
        let session = WorkspaceSession {
            tabs: vec![WorkspaceTab {
                path: "private.ets".into(),
                pinned: true,
            }],
            cursor: Some((8, 17)),
            ..Default::default()
        };
        project
            .save_workspace_session(dir.path(), &session)
            .unwrap();
        let mut layouts = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        let debug = WorkspaceDock {
            open: vec!["tabs.debug".into()],
            pins: Some(["tabs.debug".into()].into()),
            tools: [(
                "tabs.debug".into(),
                ToolPlacement {
                    slot: Some(DockSlot::RightBottom),
                    mode: DockMode::Float,
                    width: Some(350.),
                    height: Some(240.),
                },
            )]
            .into(),
            bottom_split: Some(0.6),
            ..Default::default()
        };
        layouts.add("调试", debug.clone()).unwrap();
        let layouts = project.save_layouts(&layouts).unwrap().unwrap();
        let json = project
            .db
            .load_setting_pub("workbench.layouts")
            .unwrap()
            .unwrap();
        assert!(!json.contains("private.ets"));
        drop(project);

        let reopened = ProjectManager::with_db_path(db);
        let mut saved = reopened.load_layouts().unwrap().unwrap();
        assert_eq!(saved, layouts);
        assert_eq!(saved.active_layout().unwrap().dock, debug);
        saved.active = saved.layouts[0].id;
        let switched = reopened.save_layouts(&saved).unwrap().unwrap();
        assert_eq!(reopened.load_layouts().unwrap().as_ref(), Some(&switched));
        assert_eq!(switched.active_layout().unwrap().name, "Custom");
        assert_eq!(switched.layouts, layouts.layouts);
        let mut deleted = switched;
        deleted.delete(2).unwrap();
        let deleted = reopened.save_layouts(&deleted).unwrap().unwrap();
        assert_eq!(deleted.layouts.len(), 1);
        assert_eq!(reopened.load_layouts().unwrap(), Some(deleted));
        assert_eq!(
            reopened.load_workspace_session(dir.path()).unwrap(),
            Some(session)
        );
    }

    #[test]
    fn default_layout_survives_restart_without_any_named_layouts() {
        use open_deveco_core::{LayoutSettings, WorkspaceDock};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("workbench.db");
        let project = ProjectManager::with_db_path(db.clone());
        let mut settings = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        settings.active = 0;
        let mut settings = project.save_layouts(&settings).unwrap().unwrap();
        assert_eq!(project.load_layouts().unwrap().as_ref(), Some(&settings));
        settings.delete(1).unwrap();
        let settings = project.save_layouts(&settings).unwrap().unwrap();
        drop(project);

        let reopened = ProjectManager::with_db_path(db);
        let mut saved = reopened.load_layouts().unwrap().unwrap();
        assert_eq!(saved, settings);
        saved.add("Debug", WorkspaceDock::default()).unwrap();
        assert_eq!(saved.active, 2);
        let saved = reopened.save_layouts(&saved).unwrap().unwrap();
        assert_eq!(reopened.load_layouts().unwrap(), Some(saved));
    }

    #[test]
    fn stale_layout_submissions_cannot_overwrite_another_managers_changes() {
        use open_deveco_core::{LayoutSettings, WorkspaceDock};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("workbench.db");
        let first = ProjectManager::with_db_path(db.clone());
        let second = ProjectManager::with_db_path(db);
        assert_eq!(first.load_layouts().unwrap(), None);
        assert_eq!(second.load_layouts().unwrap(), None);
        let initial = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        let mut first_draft = first.save_layouts(&initial).unwrap().unwrap();
        assert_eq!(first_draft.revision, 1);
        assert_eq!(second.save_layouts(&initial).unwrap(), None);
        let mut second_draft = second.load_layouts().unwrap().unwrap();
        first_draft.add("Debug", WorkspaceDock::default()).unwrap();
        second_draft
            .add("Review", WorkspaceDock::default())
            .unwrap();
        let committed = first.save_layouts(&first_draft).unwrap().unwrap();
        assert_eq!(committed.revision, 2);
        assert_eq!(second.save_layouts(&second_draft).unwrap(), None);
        assert_eq!(second.load_layouts().unwrap(), Some(committed));
    }

    #[test]
    fn invalid_layouts_and_failed_writes_preserve_the_last_saved_selection() {
        use open_deveco_core::{LayoutSettings, WorkspaceDock};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("workbench.db");
        let project = ProjectManager::with_db_path(db.clone());
        let original = LayoutSettings::new("Custom".into(), WorkspaceDock::default());
        let original = project.save_layouts(&original).unwrap().unwrap();
        let mut candidate = original.clone();
        candidate.add("Debug", WorkspaceDock::default()).unwrap();
        let mut invalid = candidate.clone();
        invalid.active = 99;
        assert!(project.save_layouts(&invalid).is_err());
        invalid.active = original.active;
        invalid.layouts[1].id = original.active;
        assert!(project.save_layouts(&invalid).is_err());
        invalid = candidate.clone();
        for name in [" ", " Custom "] {
            invalid.layouts[1].name = name.into();
            assert!(project.save_layouts(&invalid).is_err());
        }
        rusqlite::Connection::open(db)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_layout BEFORE UPDATE ON settings
             WHEN OLD.key = 'workbench.layouts'
             BEGIN SELECT RAISE(ABORT, 'cannot update layouts'); END;",
            )
            .unwrap();
        assert!(matches!(
            project.save_layouts(&candidate),
            Err(CoreError::Internal(_))
        ));
        assert_eq!(project.load_layouts().unwrap(), Some(original));
    }

    #[test]
    fn workspace_sessions_are_isolated_and_keymap_is_shared() {
        use open_deveco_core::{
            KeymapPreset, KeymapSettings, WorkspacePanel, WorkspaceSession, WorkspaceSplit,
            WorkspaceTab,
        };
        let dir = temp_test_dir("workbench");
        let db = dir.join("history.db");
        let project = ProjectManager::with_db_path(db.clone());
        let first = dir.join("one");
        let second = dir.join("two");
        fs::create_dir(&first).unwrap();
        let path = PathBuf::from("entry/src/演示.ets");
        let session = WorkspaceSession {
            tabs: vec![WorkspaceTab {
                path: path.clone(),
                pinned: true,
            }],
            active: Some(path.clone()),
            cursor: Some((18, 3)),
            split: Some((WorkspaceSplit::Down, path)),
            split_ratio: Some(0.4),
            left: WorkspacePanel {
                visible: true,
                tab: "tabs.project".to_owned(),
                size: Some(273.),
            },
            ..Default::default()
        };
        project.save_workspace_session(&first, &session).unwrap();
        let mut bindings = KeymapSettings {
            preset: KeymapPreset::VsCode,
            ..Default::default()
        };
        bindings
            .overrides
            .entry(bindings.preset)
            .or_default()
            .insert("build".into(), "mod+shift+b".into());
        project.save_keymap(&bindings).unwrap();
        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(
            reopened.load_workspace_session(&first.join(".")).unwrap(),
            Some(session)
        );
        assert_eq!(reopened.load_workspace_session(&second).unwrap(), None);
        assert_eq!(reopened.load_keymap().unwrap(), bindings);
        reopened
            .save_workspace_session(&first, &WorkspaceSession::default())
            .unwrap();
        assert_eq!(
            reopened.load_workspace_session(&first).unwrap(),
            Some(WorkspaceSession::default())
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wireless_history_is_bounded_and_rejects_non_addresses() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("history.db");
        let project = ProjectManager::with_db_path(db.clone());
        assert!(project.wireless_history().unwrap().is_empty());
        let mut addresses = vec!["[::1]:5555".to_string(), "[0:0:0:0:0:0:0:1]:5555".into()];
        addresses.extend((1..=15).map(|i| format!("192.0.2.{i}:12345")));
        project.save_wireless_history(&addresses).unwrap();
        let reopened = ProjectManager::with_db_path(db);
        for invalid in [
            "serial",
            "host:5555",
            "192.0.2.1:0",
            "192.0.2.1:5555 -remove",
        ] {
            assert!(reopened.save_wireless_history(&[invalid.into()]).is_err());
        }
        let saved = reopened.wireless_history().unwrap();
        assert_eq!(saved.len(), 12);
        assert_eq!(saved[0], "[::1]:5555");
        assert_eq!(saved[11], "192.0.2.11:12345");
        reopened.save_wireless_history(&[]).unwrap();
        assert!(reopened.wireless_history().unwrap().is_empty());
    }

    #[test]
    fn watches_survive_reopen_and_stay_with_their_project() {
        let dir = temp_test_dir("watches");
        let root = dir.join("one");
        let db = dir.join("history.db");
        let expressions = vec!["count > 5".to_string(), "map.get('值')".to_string()];
        ProjectManager::with_db_path(db.clone())
            .save_watches(&root, &expressions)
            .unwrap();
        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(reopened.load_watches(&root).unwrap(), expressions);
        assert!(reopened.load_watches(&dir.join("two")).unwrap().is_empty());
        reopened.save_watches(&root, &[]).unwrap();
        assert!(reopened.load_watches(&root).unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn breakpoints_and_exceptions_survive_reopen_and_stay_with_their_project() {
        use open_deveco_core::{DebugBreakpoints, ExceptionBreakpoints, SourceBreakpoint};
        let dir = temp_test_dir("breakpoints");
        let root = dir.join("one");
        let other = dir.join("two");
        let db = dir.join("history.db");
        let payload = DebugBreakpoints {
            breakpoints: vec![SourceBreakpoint {
                file: root.join("entry/src/main/ets/pages/Index.ets"),
                line: 15,
                condition: Some("count > 5".into()),
                hit_condition: Some("3".into()),
                log_message: Some("hit {count}".into()),
                enabled: false,
                ..Default::default()
            }],
            exceptions: ExceptionBreakpoints::All,
            native_exceptions: (true, true),
        };
        ProjectManager::with_db_path(db.clone())
            .save_breakpoints(&root, &payload)
            .unwrap();
        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(reopened.load_breakpoints(&root).unwrap(), payload);
        assert_eq!(
            reopened.load_breakpoints(&other).unwrap(),
            DebugBreakpoints::default()
        );
        reopened
            .save_breakpoints(&root, &DebugBreakpoints::default())
            .unwrap();
        assert_eq!(
            reopened.load_breakpoints(&root).unwrap(),
            DebugBreakpoints::default()
        );
        fs::remove_dir_all(dir).unwrap();
    }

    fn run_git_test_cmd(cwd: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .expect("git must be available for unit tests");
        assert!(
            out.status.success(),
            "git {:?} failed: stdout={}, stderr={}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn saves_recent_project_to_sqlite_and_scans_real_files() {
        let temp_root = temp_test_dir("recent");
        let project_dir = temp_root.join("MyHarmonyApp");
        let db_file = temp_root.join("db").join("history.db");

        fs::create_dir_all(project_dir.join("AppScope")).unwrap();
        fs::create_dir_all(project_dir.join("entry/src/main/ets/pages")).unwrap();
        fs::write(
            project_dir.join("oh-package.json5"),
            r#"{ "name": "my-harmony-app", "version": "1.0.0" }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("AppScope/app.json5"),
            r#"{ "app": { "bundleName": "com.example.myharmony" } }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("build-profile.json5"),
            r#"{ "modules": [{ "name": "entry", "srcPath": "./entry" }] }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("entry/src/main/module.json5"),
            r#"{ "module": { "name": "entry", "type": "entry" } }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("entry/src/main/ets/pages/Index.ets"),
            "struct Index {}",
        )
        .unwrap();

        let pm = ProjectManager::with_db_path(db_file);
        let info = pm.detect_project(&project_dir).unwrap();
        assert_eq!(info.name, "my-harmony-app");
        assert_eq!(info.bundle_name.as_deref(), Some("com.example.myharmony"));
        assert_eq!(info.modules.len(), 1);
        assert_eq!(info.modules[0].kind, ModuleKind::Entry);

        pm.save_recent_project(&info).unwrap();
        let recent = pm.list_recent_projects().unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].name, "my-harmony-app");

        let tree = pm.list_project_files(&project_dir).unwrap();
        assert!(
            tree.iter()
                .any(|item| item.name == "Index.ets" && !item.is_dir)
        );

        let content = pm
            .read_project_file(&project_dir.join("entry/src/main/ets/pages/Index.ets"))
            .unwrap();
        assert_eq!(content, "struct Index {}");

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn manages_scoped_ohpm_deps_custom_host_and_removes_recent_projects() {
        let temp_root = temp_test_dir("ohpm_db");
        let db_file = temp_root.join("db").join("state.db");
        let pm = ProjectManager::with_db_path(db_file);

        // 1. ohpm.custom_host persistence
        assert_eq!(pm.load_ohpm_custom_host().unwrap(), None);
        pm.save_ohpm_custom_host(Some("  https://ohpm.corp.local/  "))
            .unwrap();
        assert_eq!(
            pm.load_ohpm_custom_host().unwrap().as_deref(),
            Some("https://ohpm.corp.local/")
        );
        pm.save_ohpm_custom_host(None).unwrap();
        assert_eq!(pm.load_ohpm_custom_host().unwrap(), None);

        // 2. create two projects and test remove_recent_project
        let proj_a = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "AlphaApp".to_owned(),
                bundle_name: "com.example.alpha".to_owned(),
                template: ProjectTemplateKind::EmptyAbility,
                options: Default::default(),
            })
            .unwrap();
        let proj_b = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "BetaApp".to_owned(),
                bundle_name: "com.example.beta".to_owned(),
                template: ProjectTemplateKind::EmptyAbility,
                options: Default::default(),
            })
            .unwrap();
        assert_eq!(pm.list_recent_projects().unwrap().len(), 2);

        pm.remove_recent_project(&proj_a.root).unwrap();
        let remaining = pm.list_recent_projects().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].root, proj_b.root);
        let parent = temp_root.canonicalize().unwrap();
        assert_eq!(
            proj_b.root,
            open_deveco_core::path::normalize_workspace_path(&parent.join("BetaApp"))
        );
        assert!(
            pm.child_directories(&parent)
                .unwrap()
                .contains(&proj_b.root)
        );

        // 3. scoped ohpm dependencies via ProjectService
        let root_pkg = proj_b.root.join("oh-package.json5");
        pm.update_ohpm_dependency_scoped(
            &root_pkg,
            OhpmDepScope::Dependencies,
            "@ohos/axios",
            Some("^2.2.4"),
        )
        .unwrap();
        pm.update_ohpm_dependency_scoped(
            &root_pkg,
            OhpmDepScope::DevDependencies,
            "@ohos/hamock",
            Some("^1.0.0"),
        )
        .unwrap();
        pm.update_ohpm_dependency_scoped(
            &root_pkg,
            OhpmDepScope::DynamicDependencies,
            "feature_har",
            Some("file:./feature"),
        )
        .unwrap();

        let modules = pm.list_ohpm_modules(&proj_b.root).unwrap();
        let root_mod = modules.iter().find(|m| m.module_name == "BetaApp").unwrap();
        assert_eq!(
            root_mod.dependencies,
            vec![("@ohos/axios".to_owned(), "^2.2.4".to_owned())]
        );
        assert_eq!(
            root_mod.dev_dependencies,
            vec![
                ("@ohos/hamock".to_owned(), "^1.0.0".to_owned()),
                ("@ohos/hypium".to_owned(), "1.0.19".to_owned()),
            ]
        );
        assert_eq!(
            root_mod.dynamic_dependencies,
            vec![("feature_har".to_owned(), "file:./feature".to_owned())]
        );

        pm.update_ohpm_dependency_scoped(
            &root_pkg,
            OhpmDepScope::DynamicDependencies,
            "feature_har",
            None,
        )
        .unwrap();
        let after = pm.list_ohpm_modules(&proj_b.root).unwrap();
        let root_after = after.iter().find(|m| m.module_name == "BetaApp").unwrap();
        assert!(root_after.dynamic_dependencies.is_empty());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn keeps_all_local_history_snapshots_within_the_retention_window() {
        let temp_root = temp_test_dir("local_history");
        let ws = temp_root.join("App");
        fs::create_dir_all(&ws).unwrap();
        let pm = ProjectManager::with_db_path(temp_root.join("db/history.db"));

        for i in 1..=55 {
            let content = format!("snapshot-{i:02}");
            let label = (i % 10 == 0).then(|| format!("checkpoint-{i}"));
            pm.save_local_history(
                &ws,
                "entry/src/main/ets/pages/Index.ets",
                &content,
                label.as_deref(),
            )
            .unwrap();
        }
        pm.save_local_history(&ws, "oh-package.json5", "{\"name\":\"app\"}", Some("init"))
            .unwrap();

        let entries = pm
            .list_local_history(&ws, "entry/src/main/ets/pages/Index.ets")
            .unwrap();
        assert_eq!(entries.len(), 55);
        assert_eq!(entries[0].content, "snapshot-55");
        assert_eq!(entries[0].byte_len, "snapshot-55".len());
        assert_eq!(entries[5].label.as_deref(), Some("checkpoint-50"));
        assert_eq!(entries[54].content, "snapshot-01");

        let other = pm.list_local_history(&ws, "oh-package.json5").unwrap();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].label.as_deref(), Some("init"));

        let empty_err = pm.save_local_history(&ws, "   ", "bad", None);
        assert!(matches!(empty_err, Err(CoreError::InvalidInput(_))));

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn sdk_manager_trait_scans_persists_and_uninstalls() {
        let temp_root = temp_test_dir("sdk_trait");
        let pm = ProjectManager::with_db_path(temp_root.join("db/sdk.db"));
        let sdk_root = temp_root.join("sdk");
        let api = sdk_root.join("API12");
        fs::create_dir_all(api.join("ets")).unwrap();
        fs::create_dir_all(api.join("toolchains")).unwrap();
        let scanned =
            open_deveco_core::SdkService::scan_installed_versions(&pm, &sdk_root).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].api_version, "API12");

        let config = open_deveco_core::SdkManagerConfig {
            install_dir: Some(sdk_root.display().to_string()),
            mirror_url: Some("https://example.com/sdk-manifest.json".into()),
            proxy_url: Some("http://127.0.0.1:7890".into()),
            active_version: Some("API12".into()),
        };
        open_deveco_core::SdkService::save_sdk_manager_config(&pm, &config).unwrap();
        let loaded = open_deveco_core::SdkService::load_sdk_manager_config(&pm).unwrap();
        assert_eq!(loaded, config);

        open_deveco_core::SdkService::uninstall_sdk_package(&pm, &sdk_root, "API12", Some("ets"))
            .unwrap();
        assert!(!api.join("ets").exists());
        assert!(api.join("toolchains").exists());
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn sdk_manager_save_config_rolls_back_all_keys_on_partial_sqlite_failure() {
        let temp_root = temp_test_dir("sdk_atomic_cfg");
        let db_path = temp_root.join("db/sdk.db");
        let pm = ProjectManager::with_db_path(db_path.clone());

        let initial = open_deveco_core::SdkManagerConfig {
            install_dir: Some(temp_root.join("sdk-a").display().to_string()),
            mirror_url: Some("https://mirror-a.example/manifest.json".into()),
            proxy_url: Some("http://127.0.0.1:7890".into()),
            active_version: Some("API14".into()),
        };
        open_deveco_core::SdkService::save_sdk_manager_config(&pm, &initial).unwrap();

        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let active_key = sdk_manager::CONFIG_KEY_ACTIVE_VERSION.replace('\'', "''");
        conn.execute_batch(&format!(
            "CREATE TRIGGER abort_active_insert BEFORE INSERT ON settings
             WHEN NEW.key = '{active_key}'
             BEGIN SELECT RAISE(ABORT, 'simulated write error'); END;
             CREATE TRIGGER abort_active_update BEFORE UPDATE ON settings
             WHEN NEW.key = '{active_key}'
             BEGIN SELECT RAISE(ABORT, 'simulated write error'); END;"
        ))
        .unwrap();

        let replacement = open_deveco_core::SdkManagerConfig {
            install_dir: Some(temp_root.join("sdk-b").display().to_string()),
            mirror_url: Some("https://mirror-b.example/manifest.json".into()),
            proxy_url: None,
            active_version: Some("API15".into()),
        };
        let err =
            open_deveco_core::SdkService::save_sdk_manager_config(&pm, &replacement).unwrap_err();
        assert!(
            matches!(err, CoreError::Internal(ref msg) if msg.contains("simulated write error")),
            "unexpected error: {err:?}"
        );

        conn.execute_batch(
            "DROP TRIGGER IF EXISTS abort_active_insert;
             DROP TRIGGER IF EXISTS abort_active_update;",
        )
        .unwrap();
        drop(conn);

        let loaded = open_deveco_core::SdkService::load_sdk_manager_config(&pm).unwrap();
        assert_eq!(loaded, initial);
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn sdk_manager_cancel_task_interrupts_active_install() {
        let temp_root = temp_test_dir("sdk_cancel");
        let pm = ProjectManager::with_db_path(temp_root.join("db/sdk.db"));
        let sdk_root = temp_root.join("sdk");
        let pkg = open_deveco_core::SdkPackageInfo {
            api_version: "API14".into(),
            component: open_deveco_core::SdkComponentKind::Ets,
            name: "ets-linux-x64.zip".into(),
            version: "5.0.2".into(),
            platform: "linux".into(),
            size_bytes: 100,
            sha256: "0".repeat(64),
            url: "http://127.0.0.1:1/ets.zip".into(),
            installed: false,
            installed_version: None,
            update_available: false,
            installed_path: None,
            disk_size_bytes: 0,
        };
        let err = open_deveco_core::SdkService::install_sdk_packages(
            &pm,
            &sdk_root,
            &[pkg],
            None,
            None,
            &|_| {
                open_deveco_core::SdkService::cancel_sdk_task(&pm).unwrap();
            },
            &|| false,
        )
        .unwrap_err();
        assert!(
            matches!(err, CoreError::ProcessFailed(ref msg) if msg.contains("cancelled")),
            "unexpected error: {err:?}"
        );
        // After the cancelled task finishes, its token is cleared cleanly.
        let after = open_deveco_core::SdkService::install_sdk_packages(
            &pm,
            &sdk_root,
            &[],
            None,
            None,
            &|_| {},
            &|| false,
        )
        .unwrap();
        assert!(after.is_empty());
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn creates_builtin_project_templates_and_validates_inputs() {
        let temp_root = temp_test_dir("templates");
        let pm = ProjectManager::with_db_path(temp_root.join("db/projects.db"));

        // 1. Validation checks
        for bad_name in ["", "  ", ".", "..", "../escape", "a/b", "a\\b"] {
            let err = pm
                .create_project(&NewProjectConfig {
                    parent_dir: temp_root.clone(),
                    project_name: bad_name.to_owned(),
                    bundle_name: "com.example.valid".to_owned(),
                    template: ProjectTemplateKind::EmptyAbility,
                    options: Default::default(),
                })
                .unwrap_err();
            assert!(matches!(err, CoreError::InvalidInput(_)));
        }

        for bad_bundle in ["", "nodot", "com..app", ".com.app", "com.bad app"] {
            let err = pm
                .create_project(&NewProjectConfig {
                    parent_dir: temp_root.clone(),
                    project_name: "ValidName".to_owned(),
                    bundle_name: bad_bundle.to_owned(),
                    template: ProjectTemplateKind::EmptyAbility,
                    options: Default::default(),
                })
                .unwrap_err();
            assert!(matches!(err, CoreError::InvalidInput(_)));
        }

        // Non-empty target directory must error
        let occupied = temp_root.join("OccupiedApp");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join("existing.txt"), "keep").unwrap();
        let occupied_err = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "OccupiedApp".to_owned(),
                bundle_name: "com.example.occupied".to_owned(),
                template: ProjectTemplateKind::EmptyAbility,
                options: Default::default(),
            })
            .unwrap_err();
        assert!(matches!(occupied_err, CoreError::InvalidInput(_)));

        // An existing directory is reserved even when empty
        let empty_existing = temp_root.join("EmptyPrecreated");
        fs::create_dir_all(&empty_existing).unwrap();
        let pre = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "EmptyPrecreated".to_owned(),
                bundle_name: "com.example.precreated".to_owned(),
                template: ProjectTemplateKind::EmptyAbility,
                options: Default::default(),
            })
            .unwrap_err();
        assert!(matches!(pre, CoreError::InvalidInput(_)));

        // 2. EmptyAbility
        let empty_info = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "TplEmpty".to_owned(),
                bundle_name: "com.example.empty".to_owned(),
                template: ProjectTemplateKind::EmptyAbility,
                options: Default::default(),
            })
            .unwrap();
        assert_eq!(empty_info.bundle_name.as_deref(), Some("com.example.empty"));
        assert!(
            empty_info
                .root
                .join("AppScope/resources/base/media/app_icon.svg")
                .is_file()
        );
        for path in [
            "hvigorfile.ts",
            "hvigor/hvigor-config.json5",
            "entry/hvigorfile.ts",
        ] {
            assert!(empty_info.root.join(path).is_file(), "{path}");
        }
        assert!(
            fs::read_to_string(empty_info.root.join("entry/src/main/module.json5"))
                .unwrap()
                .contains("startWindowIcon")
        );
        assert!(
            empty_info
                .root
                .join("entry/src/main/ets/pages/Index.ets")
                .is_file()
        );

        // 3. AtomicService
        let atomic_info = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "TplAtomic".to_owned(),
                bundle_name: "com.example.atomic".to_owned(),
                template: ProjectTemplateKind::AtomicService,
                options: Default::default(),
            })
            .unwrap();
        let atomic_app_json =
            fs::read_to_string(atomic_info.root.join("AppScope/app.json5")).unwrap();
        assert!(atomic_app_json.contains("\"bundleType\": \"atomicService\""));
        assert!(
            atomic_info
                .root
                .join("entry/src/main/ets/entryformability/EntryFormAbility.ets")
                .is_file()
        );
        assert!(
            atomic_info
                .root
                .join("entry/src/main/resources/base/profile/form_config.json")
                .is_file()
        );

        // 4. NativeCpp
        let cpp_info = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "TplCpp".to_owned(),
                bundle_name: "com.example.cpp".to_owned(),
                template: ProjectTemplateKind::NativeCpp,
                options: Default::default(),
            })
            .unwrap();
        assert!(
            cpp_info
                .root
                .join("entry/src/main/cpp/CMakeLists.txt")
                .is_file()
        );
        assert!(
            cpp_info
                .root
                .join("entry/src/main/cpp/napi_init.cpp")
                .is_file()
        );
        assert!(
            cpp_info
                .root
                .join("entry/src/main/cpp/types/libentry/index.d.ts")
                .is_file()
        );
        let cpp_index =
            fs::read_to_string(cpp_info.root.join("entry/src/main/ets/pages/Index.ets")).unwrap();
        assert!(cpp_index.contains("testNapi.add"));

        // 5. RustNative
        let rs_info = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "TplRust".to_owned(),
                bundle_name: "com.example.rust".to_owned(),
                template: ProjectTemplateKind::RustNative,
                options: Default::default(),
            })
            .unwrap();
        assert!(rs_info.root.join("native/Cargo.toml").is_file());
        assert!(rs_info.root.join("native/src/lib.rs").is_file());
        assert!(
            rs_info
                .root
                .join("entry/src/main/ets/pages/Index.ets")
                .is_file()
        );

        // 6. CangjieInterop
        let cj_info = pm
            .create_project(&NewProjectConfig {
                parent_dir: temp_root.clone(),
                project_name: "TplCangjie".to_owned(),
                bundle_name: "com.example.cangjie".to_owned(),
                template: ProjectTemplateKind::CangjieInterop,
                options: Default::default(),
            })
            .unwrap();
        assert!(
            cj_info
                .root
                .join("entry/src/main/cangjie/cjpm.toml")
                .is_file()
        );
        assert!(
            cj_info
                .root
                .join("entry/src/main/cangjie/main.cj")
                .is_file()
        );
        assert!(
            cj_info
                .root
                .join("entry/src/main/ets/pages/Index.ets")
                .is_file()
        );

        for (project, expected) in [
            (&empty_info, ProjectTemplateKind::EmptyAbility),
            (&atomic_info, ProjectTemplateKind::AtomicService),
            (&cpp_info, ProjectTemplateKind::NativeCpp),
            (&rs_info, ProjectTemplateKind::RustNative),
            (&cj_info, ProjectTemplateKind::CangjieInterop),
        ] {
            assert_eq!(pm.project_template_hint(&project.root), Some(expected));
        }
        assert_eq!(pm.project_template_hint(&temp_root), None);
        assert_eq!(pm.project_template_hint(&temp_root.join("missing")), None);

        // Generated templates integrate cleanly with scanner/ohpm APIs
        assert!(!pm.index_resources(&atomic_info.root).unwrap().is_empty());
        let cpp_files = pm.list_project_files(&cpp_info.root).unwrap();
        assert!(cpp_files.iter().any(|f| f.name == "CMakeLists.txt"));
        let cpp_ohpm = pm.list_ohpm_modules(&cpp_info.root).unwrap();
        let cpp_entry_ohpm = cpp_ohpm.iter().find(|m| m.module_name == "entry").unwrap();
        assert_eq!(
            cpp_entry_ohpm.dependencies,
            vec![(
                "libentry.so".to_owned(),
                "file:./src/main/cpp/types/libentry".to_owned()
            )]
        );

        let recent = pm.list_recent_projects().unwrap();
        assert_eq!(recent.len(), 5);
        assert!(!recent.iter().any(|p| p.root == empty_existing));
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn searches_workspace_text_skipping_caches_and_binaries() {
        let temp_root = temp_test_dir("search");
        let pm = ProjectManager::with_db_path(temp_root.join("db/search.db"));

        let ws = temp_root.join("SearchApp");
        fs::create_dir_all(ws.join("entry/src/main/ets/pages")).unwrap();
        fs::write(
            ws.join("entry/src/main/ets/pages/Index.ets"),
            "import hilog from '@ohos.hilog';\nconst greeting = 'Hello Needle World';\nconst second = 'needle lowercase';\n",
        )
        .unwrap();

        let long_line = format!("{}NEEDLE_CENTER{}", "a".repeat(120), "b".repeat(120));
        fs::write(ws.join("entry/src/main/ets/pages/Long.ets"), &long_line).unwrap();
        fs::write(
            ws.join("entry/src/main/ets/pages/Unicode.ets"),
            "// 中文注释：NeedleCase\n",
        )
        .unwrap();

        // Ignored directories
        for skipped_dir in [
            "oh_modules",
            "build",
            ".hvigor",
            ".git",
            "target",
            "node_modules",
        ] {
            let d = ws.join(skipped_dir);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("ignored.ets"), "Needle inside ignored dir").unwrap();
        }

        // Binary files & >2MB oversized file
        fs::write(ws.join("entry/icon.png"), b"\x89PNG\r\n\x1a\nNeedle").unwrap();
        fs::write(ws.join("entry/blob.dat"), b"Needle\x00binary").unwrap();
        let big_payload = format!("Needle {}", "x".repeat(2 * 1024 * 1024 + 64));
        fs::write(ws.join("entry/huge.txt"), big_payload).unwrap();

        // Case-sensitive search
        let cs = pm.search_workspace_text(&ws, "Needle", true, 50).unwrap();
        assert_eq!(cs.len(), 2);
        let idx_hit = cs
            .iter()
            .find(|m| m.relative_path == "entry/src/main/ets/pages/Index.ets")
            .unwrap();
        assert_eq!(idx_hit.line, 2);
        assert_eq!(idx_hit.column, 25);
        assert_eq!(idx_hit.preview, "const greeting = 'Hello Needle World';");
        let unicode_hit = cs
            .iter()
            .find(|m| m.relative_path == "entry/src/main/ets/pages/Unicode.ets")
            .unwrap();
        assert_eq!(unicode_hit.line, 1);
        assert_eq!(unicode_hit.column, 9);

        // Case-insensitive search
        let ci = pm.search_workspace_text(&ws, "needle", false, 50).unwrap();
        assert_eq!(ci.len(), 4);
        let long_hit = ci
            .iter()
            .find(|m| m.relative_path == "entry/src/main/ets/pages/Long.ets")
            .unwrap();
        assert!(long_hit.preview.contains("NEEDLE_CENTER"));
        assert!(long_hit.preview.len() <= 170);

        // Limit cap
        let limited = pm.search_workspace_text(&ws, "needle", false, 2).unwrap();
        assert_eq!(limited.len(), 2);

        // Empty query returns empty vec
        assert!(
            pm.search_workspace_text(&ws, "", false, 10)
                .unwrap()
                .is_empty()
        );

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn executes_git_operations_and_enforces_security_boundaries() {
        let temp_root = temp_test_dir("git");
        let pm = ProjectManager::with_db_path(temp_root.join("db/git.db"));

        // Non-git folder
        let plain_dir = temp_root.join("plain");
        fs::create_dir_all(&plain_dir).unwrap();
        assert_eq!(pm.git_branch(&plain_dir).unwrap(), None);
        assert!(
            pm.git_file_history(&plain_dir, "a.txt", 10)
                .unwrap()
                .is_empty()
        );

        // Real git repository in temp dir (including unborn branch before first commit)
        let repo = temp_root.join("repo");
        fs::create_dir_all(repo.join("entry/src")).unwrap();
        run_git_test_cmd(&repo, &["init", "-b", "main"]);
        // The clone does not inherit the source repository's local Git config.
        fs::write(repo.join(".gitattributes"), "*.ets text eol=lf\n").unwrap();
        run_git_test_cmd(&repo, &["config", "user.name", "OpenDevEco Test"]);
        run_git_test_cmd(&repo, &["config", "user.email", "test@opendeveco.local"]);
        assert_eq!(pm.git_branch(&repo).unwrap().as_deref(), Some("main"));
        assert!(
            pm.git_file_history(&repo, "entry/src/Index.ets", 10)
                .unwrap()
                .is_empty()
        );

        let file_rel = "entry/src/Index.ets";
        let file_abs = repo.join(file_rel);
        fs::write(&file_abs, "line1\nversion1\n").unwrap();
        run_git_test_cmd(&repo, &["add", "."]);
        run_git_test_cmd(&repo, &["commit", "-m", "initial commit"]);

        fs::write(&file_abs, "line1\nversion2\n").unwrap();
        run_git_test_cmd(&repo, &["add", "."]);
        run_git_test_cmd(&repo, &["commit", "-m", "update to v2"]);

        assert_eq!(pm.git_branch(&repo).unwrap().as_deref(), Some("main"));

        let history = pm.git_file_history(&repo, file_rel, 10).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].message, "update to v2");
        assert_eq!(history[1].message, "initial commit");
        assert_eq!(history[0].author, "OpenDevEco Test");
        assert!(!history[0].short_hash.is_empty());

        let first_content = pm
            .git_show_file_at_commit(&repo, file_rel, &history[1].hash)
            .unwrap();
        assert_eq!(first_content, "line1\nversion1\n");

        // Modify working tree and verify diff + rollback
        fs::write(&file_abs, "line1\nworking-dirty\n").unwrap();
        let head_diff = pm.git_diff_file(&repo, file_rel, None).unwrap();
        assert!(head_diff.contains("-version2"));
        assert!(head_diff.contains("+working-dirty"));

        let old_diff = pm
            .git_diff_file(&repo, file_rel, Some(&history[1].hash))
            .unwrap();
        assert!(old_diff.contains("-version1"));
        assert!(old_diff.contains("+working-dirty"));

        pm.git_rollback_file(&repo, file_rel).unwrap();
        assert_eq!(fs::read_to_string(&file_abs).unwrap(), "line1\nversion2\n");

        // Clone local repository
        let cloned_dir = temp_root.join("cloned_repo");
        let task = open_deveco_core::TaskContext::default();
        task.cancel();
        assert!(matches!(
            pm.git_clone_with_progress(repo.to_str().unwrap(), &cloned_dir, &task),
            Err(CoreError::ProcessFailed(reason)) if reason.contains("cancelled")
        ));
        assert!(!cloned_dir.exists());
        pm.git_clone(repo.to_str().unwrap(), &cloned_dir).unwrap();
        assert_eq!(
            fs::read_to_string(cloned_dir.join(file_rel)).unwrap(),
            "line1\nversion2\n"
        );
        assert_eq!(pm.git_branch(&cloned_dir).unwrap().as_deref(), Some("main"));

        // Security boundary rejections
        for bad_url in [
            "",
            "--upload-pack=touch /tmp/pwn",
            "-u origin",
            "ext::sh -c echo pwn",
            "fd::1",
            "ftp://example.com/repo.git",
        ] {
            let err = pm
                .git_clone(bad_url, &temp_root.join("should_not_exist"))
                .unwrap_err();
            assert!(matches!(err, CoreError::InvalidInput(_)));
        }

        for bad_rel in ["", "../secret.txt", "/etc/passwd", "entry/../../escape"] {
            assert!(matches!(
                pm.git_file_history(&repo, bad_rel, 5),
                Err(CoreError::InvalidInput(_))
            ));
            assert!(matches!(
                pm.git_diff_file(&repo, bad_rel, None),
                Err(CoreError::InvalidInput(_))
            ));
            assert!(matches!(
                pm.git_show_file_at_commit(&repo, bad_rel, "HEAD"),
                Err(CoreError::InvalidInput(_))
            ));
            assert!(matches!(
                pm.git_rollback_file(&repo, bad_rel),
                Err(CoreError::InvalidInput(_))
            ));
        }

        for bad_commit in ["", "-p", "HEAD:other", "a..b", "HEAD --option"] {
            assert!(matches!(
                pm.git_diff_file(&repo, file_rel, Some(bad_commit)),
                Err(CoreError::InvalidInput(_))
            ));
            assert!(matches!(
                pm.git_show_file_at_commit(&repo, file_rel, bad_commit),
                Err(CoreError::InvalidInput(_))
            ));
        }

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn favorite_branches_persist_across_manager_reopen_and_isolate_repos() {
        let dir = temp_test_dir("git_favorite_branches");
        let repo_a = dir.join("repo-a");
        let repo_b = dir.join("repo-b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        let db = dir.join("favorites.db");

        let manager = ProjectManager::with_db_path(db.clone());
        manager
            .save_git_favorite_branches(
                &repo_a,
                &[
                    "refs/heads/origin/main".into(),
                    "refs/remotes/origin/main".into(),
                ],
            )
            .unwrap();
        manager
            .save_git_favorite_branches(&repo_b, &["refs/heads/main".into()])
            .unwrap();

        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(
            reopened.load_git_favorite_branches(&repo_a).unwrap(),
            vec!["refs/heads/origin/main", "refs/remotes/origin/main"]
        );
        assert_eq!(
            reopened.load_git_favorite_branches(&repo_b).unwrap(),
            vec!["refs/heads/main"]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bookmark_lists_and_bookmarks_persist_across_manager_reopen() {
        let dir = temp_test_dir("bookmark_lists");
        let root = dir.join("app");
        fs::create_dir_all(&root).unwrap();
        let db = dir.join("bookmarks.db");

        let lists = open_deveco_core::model::BookmarkWorkspaceLists {
            lists: vec![
                open_deveco_core::model::BookmarkList {
                    name: "Sprint".into(),
                    collapsed: false,
                },
                open_deveco_core::model::BookmarkList {
                    name: "QA".into(),
                    collapsed: true,
                },
            ],
            active_list: "Sprint".into(),
            default_collapsed: false,
            breakpoints_collapsed: true,
        };
        let mut mark = open_deveco_core::Bookmark::new("src/Index.ets", 12, 4);
        mark.description = "Keep target".into();
        mark.mnemonic = Some('A');
        mark.list = "QA".into();

        let manager = ProjectManager::with_db_path(db.clone());
        manager.save_bookmark_lists(&root, &lists).unwrap();
        manager
            .save_bookmarks(&root, std::slice::from_ref(&mark))
            .unwrap();

        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(reopened.load_bookmark_lists(&root).unwrap(), lists);
        assert_eq!(reopened.load_bookmarks(&root).unwrap(), vec![mark]);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod configuration_tests {
    use super::*;
    use open_deveco_core::{BuildMode, BuildTarget, Deployment, ModuleKind, RunConfiguration};
    use std::fs;

    #[test]
    fn reads_product_constraints_and_restores_profiles_per_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("libs/base/src/main")).unwrap();
        fs::write(root.join("build-profile.json5"),r#"{
            app:{products:[{name:'free',compileSdkVersion:12},{name:'pro',signingConfig:'release',bundleName:'com.app.pro',compileSdkVersion:'6.0.0(20)',compatibleSdkVersion:15,runtimeOS:'HarmonyOS'}],buildModeSet:[{name:'test'}]},
            modules:[{name:'foundation',srcPath:'./libs/base',targets:[{name:'lite',applyToProducts:['free']}]}]
        }"#).unwrap();
        fs::write(
            root.join("libs/base/build-profile.json5"),
            "{targets:[{name:'lite'},{name:'ohosTest'}]}",
        )
        .unwrap();
        fs::write(
            root.join("libs/base/src/main/module.json5"),
            "{module:{type:'shared'}}",
        )
        .unwrap();
        let db = root.join("app.db");
        let manager = ProjectManager::with_db_path(db.clone());
        let p = manager.detect_project(root).unwrap();
        assert_eq!(p.products[0].name, "free");
        assert_eq!(p.products[0].compile_sdk_version.as_deref(), Some("12"));
        assert_eq!(
            p.products[1],
            open_deveco_core::ProductInfo {
                name: "pro".into(),
                signing_config: Some("release".into()),
                bundle_name: Some("com.app.pro".into()),
                compile_sdk_version: Some("6.0.0(20)".into()),
                compatible_sdk_version: Some("15".into()),
                target_sdk_version: None,
                runtime_os: Some("HarmonyOS".into())
            }
        );
        assert_eq!(p.build_modes, ["debug", "release", "test"]);
        let module = &p.modules[0];
        assert_eq!(module.kind, ModuleKind::Hsp);
        assert_eq!(module.root, p.root.join("libs/base"));
        assert_eq!(
            module
                .targets
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["lite", "ohosTest"]
        );
        assert_eq!(module.targets[0].apply_to_products, ["free"]);
        let mut saved = RunConfigurations {
            items: vec![
                RunConfiguration::default(),
                RunConfiguration {
                    name: "free lite".into(),
                    store_as_file: true,
                    environment: vec![("LOCAL".into(), "only-on-host".into())],
                    module_name: module.name.clone(),
                    product_name: "free".into(),
                    target_name: "lite".into(),
                    target: BuildTarget::Hsp,
                    build_mode: BuildMode::Custom("test".into()),
                    auto_apply: true,
                    pinned: true,
                    build_backend: Some(open_deveco_core::BuildBackend::Arkdown),
                    deployment: Deployment::InstallOnly,
                    extra_args: vec!["--coverage".into()],
                    launch_args: vec!["--ps".into(), "key".into(), "hello world".into()],
                    sign: true,
                    replace: false,
                    ..Default::default()
                },
            ],
            active: 1,
        };
        manager.save_run_configurations(root, &saved).unwrap();
        let tools = ToolchainSettings {
            arkdown_path: Some("/tools/arkdown".into()),
            ohpm_path: Some("/tools/ohpm-rs".into()),
            hvigorw_path: Some("/tools/hvigorw".into()),
            build_backend: open_deveco_core::BuildBackend::Hvigor,
            disable_build_cache: true,
            build_jobs: std::num::NonZeroU16::new(4),
            ..Default::default()
        };
        manager.save_toolchain_settings(&tools).unwrap();
        let reopened = ProjectManager::with_db_path(db);
        assert_eq!(reopened.load_toolchain_settings().unwrap(), tools);
        assert_eq!(
            reopened.load_run_configurations(root).unwrap(),
            Some(saved.clone())
        );
        assert!(
            reopened
                .load_run_configurations(&root.join("other"))
                .unwrap()
                .is_none()
        );
        let file = root.join(".run/open-deveco.json");
        let json = std::fs::read_to_string(&file).unwrap();
        assert!(!json.contains("only-on-host"));
        let shared: RunConfigurations = serde_json::from_str(&json).unwrap();
        assert_eq!(shared.items.len(), 1);
        assert_eq!(shared.items[0].name, "free lite");
        assert!(shared.items[0].pinned);
        saved.items[1].store_as_file = false;
        reopened.save_run_configurations(root, &saved).unwrap();
        assert!(!file.exists());
        saved.active = 2;
        assert!(reopened.save_run_configurations(root, &saved).is_err());
    }

    #[test]
    fn vcs_pre_commit_hook_blocks_invalid_git_commit_and_preserves_head() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_IDE_EVENTS, PluginInfo, PluginService, Request, Response, vcs,
        };
        use std::process::Command;

        struct HookPlugin {
            catalog: Catalog,
            allow: std::sync::atomic::AtomicBool,
        }
        impl PluginService for HookPlugin {
            fn catalog(&self) -> std::sync::Arc<Catalog> {
                std::sync::Arc::new(self.catalog.clone())
            }
            fn invoke(&self, request: Request) -> Result<Response, String> {
                if request.data["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("BLOCK"))
                    && !self.allow.load(std::sync::atomic::Ordering::Acquire)
                {
                    return Ok(Response {
                        data: serde_json::json!({
                            "allow": false,
                            "reason": "Missing ticket ID in commit message"
                        }),
                        ..Default::default()
                    });
                }
                Ok(Response {
                    data: serde_json::json!({"allow": true}),
                    ..Default::default()
                })
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let run_git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {:?}", out);
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        run_git(&["init"]);
        run_git(&["config", "user.email", "dev@example.com"]);
        run_git(&["config", "user.name", "Dev"]);
        std::fs::write(root.join("Index.ets"), "let a = 1;\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "initial"]);
        let initial_head = run_git(&["rev-parse", "HEAD"]);

        std::fs::write(root.join("Index.ets"), "let a = 2;\n").unwrap();
        run_git(&["add", "Index.ets"]);

        let db = root.join(".project-test.db");
        let manager = ProjectManager::with_db_path(db);
        let plugin = std::sync::Arc::new(HookPlugin {
            catalog: Catalog {
                generation: 1,
                plugins: vec![PluginInfo {
                    id: "compliance".into(),
                    enabled: true,
                    permissions: vec!["extension.ide.events".into()],
                    ..Default::default()
                }],
                extensions: vec![Extension {
                    id: "compliance.preCommit".into(),
                    plugin_id: "compliance".into(),
                    point: POINT_IDE_EVENTS.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({"events": ["vcs.preCommit"]}),
                }],
                ..Default::default()
            },
            allow: std::sync::atomic::AtomicBool::new(false),
        });
        manager.attach_plugins(plugin.clone());

        let preview_req = vcs::Request {
            provider: String::new(),
            generation: 0,
            operation: vcs::Operation::Commit {
                message: "BLOCK bad commit".into(),
            },
            git: None,
            confirmation: None,
        };
        let vcs::Response::Preview(preview) = manager.git_vcs(root, &preview_req).unwrap() else {
            panic!("expected commit preview");
        };
        let confirmed_req = vcs::Request {
            confirmation: Some(preview),
            ..preview_req
        };
        let err = manager.git_vcs(root, &confirmed_req).unwrap_err();
        assert!(
            err.to_string()
                .contains("Missing ticket ID in commit message")
        );
        assert_eq!(run_git(&["rev-parse", "HEAD"]), initial_head);

        plugin
            .allow
            .store(true, std::sync::atomic::Ordering::Release);
        manager.git_vcs(root, &confirmed_req).unwrap();
        assert_ne!(run_git(&["rev-parse", "HEAD"]), initial_head);
    }
}
