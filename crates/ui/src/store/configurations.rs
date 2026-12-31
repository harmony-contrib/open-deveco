//! The toolbar and the dialog share a saved selection. A dialog edits a private
//! copy so changing rows or pressing Escape never mutates an in-flight request.
use open_deveco_core::{
    AppAnalyzerCategory, BuildMode, BuildRequest, BuildTarget, BuildTask, CloudTestRequest,
    Deployment, ModuleInfo, ModuleKind, OhpmModuleDeps, ProjectInfo, RunConfiguration,
    RunConfigurationKind, RunConfigurations, ToolchainSettings,
};

use super::{IdeState, StatusText, app_services, push_log, state};
use nsh_core::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    pub config: RunConfiguration,
    pub build_flags: String,
    pub launch_flags: String,
    pub install_flags: String,
    pub port: String,
    pub saved_environment: Vec<(String, String)>,
    /// Legacy sync/clean switches that the user set independently of a listed
    /// step. Adding a step mirrors its switch on; removing the last matching
    /// step restores the switch to this value.
    manual_sync_before_build: bool,
    manual_clean_before_build: bool,
}

impl From<RunConfiguration> for Draft {
    fn from(config: RunConfiguration) -> Self {
        let has_sync_step = config
            .before_launch
            .iter()
            .any(|step| matches!(step, open_deveco_core::BeforeLaunchStep::SyncProject));
        let has_clean_step = config
            .before_launch
            .iter()
            .any(|step| matches!(step, open_deveco_core::BeforeLaunchStep::CleanBuild));
        Self {
            build_flags: shell_words::join(&config.extra_args),
            install_flags: shell_words::join(&config.install_args),
            port: config.lldb_port.to_string(),
            launch_flags: shell_words::join(&config.launch_args),
            saved_environment: config.environment.clone(),
            manual_sync_before_build: config.sync_before_build && !has_sync_step,
            manual_clean_before_build: config.clean_before_build && !has_clean_step,
            config,
        }
    }
}

impl Draft {
    fn has_before_launch_step(
        &self,
        matches: impl Fn(&open_deveco_core::BeforeLaunchStep) -> bool,
    ) -> bool {
        self.config.before_launch.iter().any(matches)
    }

    pub(crate) fn set_sync_before_build(&mut self, enabled: bool) {
        self.config.sync_before_build = enabled;
        self.manual_sync_before_build = enabled;
    }

    pub(crate) fn set_clean_before_build(&mut self, enabled: bool) {
        self.config.clean_before_build = enabled;
        self.manual_clean_before_build = enabled;
    }

    /// Append a Before-Launch step. Legacy sync/clean switches mirror the
    /// listed step while it exists so older execution paths stay consistent.
    pub(crate) fn push_before_launch_step(&mut self, step: open_deveco_core::BeforeLaunchStep) {
        use open_deveco_core::BeforeLaunchStep;
        match &step {
            BeforeLaunchStep::SyncProject => self.config.sync_before_build = true,
            BeforeLaunchStep::CleanBuild => self.config.clean_before_build = true,
            _ => {}
        }
        self.config.before_launch.push(step);
    }

    /// Remove one Before-Launch step and restore a mirrored legacy switch when
    /// the last equivalent step disappears.
    pub(crate) fn remove_before_launch_step(&mut self, index: usize) -> bool {
        use open_deveco_core::BeforeLaunchStep;
        if index >= self.config.before_launch.len() {
            return false;
        }
        match self.config.before_launch.remove(index) {
            BeforeLaunchStep::SyncProject
                if !self.has_before_launch_step(|step| {
                    matches!(step, BeforeLaunchStep::SyncProject)
                }) =>
            {
                self.config.sync_before_build = self.manual_sync_before_build;
            }
            BeforeLaunchStep::CleanBuild
                if !self.has_before_launch_step(|step| {
                    matches!(step, BeforeLaunchStep::CleanBuild)
                }) =>
            {
                self.config.clean_before_build = self.manual_clean_before_build;
            }
            _ => {}
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValidationField {
    Name,
    Variant,
    BuildFlags,
    InstallFlags,
    LaunchFlags,
    EnvironmentKey(usize),
    Port,
    HvigorBinxo,
    PluginType,
    PluginField,
    BeforeLaunch,
}

impl ValidationField {
    pub(crate) fn tab(self) -> Option<usize> {
        match self {
            Self::Name => None,
            Self::Variant
            | Self::BuildFlags
            | Self::InstallFlags
            | Self::LaunchFlags
            | Self::EnvironmentKey(_)
            | Self::PluginType
            | Self::PluginField
            | Self::BeforeLaunch => Some(0),
            Self::Port => Some(1),
            Self::HvigorBinxo => Some(3),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidationIssue {
    pub row: usize,
    pub field: ValidationField,
    pub nonce: u64,
    pub focus_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ValidationError {
    row: usize,
    field: ValidationField,
    key: &'static str,
}

/// A user-initiated launch waiting for confirmation on the configuration page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaunchIntent {
    Run,
    Debug,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingLaunch {
    intent: LaunchIntent,
    config_name: String,
}

/// Pending choice for a Before-Launch external tool step. Selection stays
/// outside the configuration draft until the picker is confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExternalToolPicker {
    /// Step index being edited; `None` when adding a new step.
    pub editing: Option<usize>,
    /// Stable registry ID selected in the picker.
    pub selected: String,
}

/// A selectable Before-Launch target, with whether its kind can run nested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigurationTargetChoice {
    pub name: String,
    pub kind: open_deveco_core::RunConfigurationKind,
    pub supported: bool,
}

fn before_launch_target_unsupported_reason(
    kind: open_deveco_core::RunConfigurationKind,
) -> Option<&'static str> {
    match kind {
        open_deveco_core::RunConfigurationKind::App
        | open_deveco_core::RunConfigurationKind::Native
        | open_deveco_core::RunConfigurationKind::HvigorTask
        | open_deveco_core::RunConfigurationKind::Plugin => None,
        open_deveco_core::RunConfigurationKind::OhosTest
        | open_deveco_core::RunConfigurationKind::LocalTest
        | open_deveco_core::RunConfigurationKind::Compound
        | open_deveco_core::RunConfigurationKind::Attach => Some("run_config.target_unsupported"),
    }
}

/// Kinds that can run synchronously and report failure/cancellation as a
/// Before-Launch step. Interactive or asynchronous kinds stay selectable only
/// through their own launch entries.
pub(crate) fn before_launch_target_supported(kind: open_deveco_core::RunConfigurationKind) -> bool {
    before_launch_target_unsupported_reason(kind).is_none()
}

/// Fields and pages consumed by each configuration kind's execution path.
///
/// Visibility, validation, and request construction share this matrix so a
/// value hidden for one kind is neither validated nor sent by that kind, while
/// the saved field remains intact when switching back to an application kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KindRelevance {
    pub module: bool,
    pub product: bool,
    pub target: bool,
    pub build_target: bool,
    pub mode: bool,
    pub deployment: bool,
    pub environment: bool,
    pub before_launch: bool,
    pub build_flags: bool,
    pub build_backend: bool,
    pub sign: bool,
    pub auto_apply: bool,
    pub allow_multiple: bool,
    pub output_activation: bool,
    pub debugger_type: bool,
    pub debug_options: bool,
    pub show_globals_only: bool,
    pub multi_deploy: bool,
    pub sanitizers: bool,
    pub launch_diagnostics: bool,
    pub debug_line: bool,
}

impl KindRelevance {
    const NONE: Self = Self {
        module: false,
        product: false,
        target: false,
        build_target: false,
        mode: false,
        deployment: false,
        environment: false,
        before_launch: false,
        build_flags: false,
        build_backend: false,
        sign: false,
        auto_apply: false,
        allow_multiple: false,
        output_activation: false,
        debugger_type: false,
        debug_options: false,
        show_globals_only: false,
        multi_deploy: false,
        sanitizers: false,
        launch_diagnostics: false,
        debug_line: false,
    };

    const APPLICATION: Self = Self {
        module: true,
        product: true,
        target: true,
        build_target: true,
        mode: true,
        deployment: true,
        environment: true,
        before_launch: true,
        build_flags: true,
        build_backend: true,
        sign: true,
        auto_apply: true,
        allow_multiple: true,
        output_activation: true,
        debugger_type: true,
        debug_options: true,
        show_globals_only: false,
        multi_deploy: true,
        sanitizers: true,
        launch_diagnostics: true,
        debug_line: true,
    };

    pub(crate) fn debugger_tab(self) -> bool {
        self.debugger_type || self.debug_options || self.show_globals_only
    }

    pub(crate) fn diagnostics_tab(self) -> bool {
        self.sanitizers || self.launch_diagnostics
    }

    pub(crate) fn build_section(self) -> bool {
        self.build_target || self.build_flags || self.build_backend || self.sign || self.mode
    }
}

pub(crate) fn kind_relevance(kind: RunConfigurationKind) -> KindRelevance {
    match kind {
        RunConfigurationKind::App | RunConfigurationKind::Native => KindRelevance::APPLICATION,
        RunConfigurationKind::OhosTest | RunConfigurationKind::LocalTest => KindRelevance {
            module: true,
            product: true,
            show_globals_only: true,
            ..KindRelevance::NONE
        },
        RunConfigurationKind::Attach => KindRelevance {
            product: true,
            debugger_type: true,
            debug_options: true,
            ..KindRelevance::NONE
        },
        RunConfigurationKind::Compound => KindRelevance::NONE,
        RunConfigurationKind::HvigorTask => KindRelevance {
            module: true,
            product: true,
            target: true,
            build_target: true,
            mode: true,
            environment: true,
            before_launch: true,
            build_flags: true,
            sanitizers: true,
            ..KindRelevance::NONE
        },
        RunConfigurationKind::Plugin => KindRelevance {
            module: true,
            product: true,
            target: true,
            build_target: true,
            mode: true,
            environment: true,
            before_launch: true,
            build_flags: true,
            output_activation: true,
            ..KindRelevance::NONE
        },
    }
}

pub(crate) fn tab_available(kind: RunConfigurationKind, tab: usize) -> bool {
    let relevance = kind_relevance(kind);
    match tab {
        0 => true,
        1 => relevance.debugger_tab(),
        2 => relevance.multi_deploy,
        3 => relevance.diagnostics_tab(),
        _ => false,
    }
}

/// A run configuration that can be chosen as the target of a Before-Launch
/// "Run Another Configuration" step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigurationTarget {
    pub name: String,
    pub kind: open_deveco_core::RunConfigurationKind,
}

/// Pending choice for a Before-Launch "Run Another Configuration" step.
/// Selection stays outside the configuration draft until confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ConfigurationPicker {
    /// Step index being edited; `None` when adding a new step.
    pub editing: Option<usize>,
    /// Configuration name selected in the picker.
    pub selected: String,
}

/// Pending choice for a Before-Launch Hvigor task step. Like the external
/// tool chooser, selection stays outside the configuration draft until
/// confirmed, so cancelling leaves the row unchanged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HvigorTaskPicker {
    /// Step index being edited; `None` when adding a new step.
    pub editing: Option<usize>,
    /// Module name for a module-level task, or `None` for a project task.
    pub module: Option<String>,
    /// Task name selected in the picker.
    pub name: String,
}

#[derive(Clone)]
pub(super) struct Editor {
    rows: Vec<Draft>,
    selected: usize,
    tab: usize,
    error: Option<String>,
    issue: Option<ValidationIssue>,
    next_nonce: u64,
    pending_launch: Option<PendingLaunch>,
    external_tool_picker: Option<ExternalToolPicker>,
    configuration_picker: Option<ConfigurationPicker>,
    hvigor_task_picker: Option<HvigorTaskPicker>,
    origin: crate::controls::viewport::InputFocus,
}

impl Editor {
    fn new(rows: Vec<Draft>, selected: usize) -> Self {
        Self {
            rows,
            selected,
            tab: 0,
            error: None,
            issue: None,
            next_nonce: 0,
            pending_launch: None,
            external_tool_picker: None,
            configuration_picker: None,
            hvigor_task_picker: None,
            origin: crate::controls::viewport::InputFocus::capture(),
        }
    }
}

pub(crate) fn install_flags_active(config: &RunConfiguration) -> bool {
    kind_relevance(config.kind).deployment
        && config.target == BuildTarget::Hap
        && config.deployment != Deployment::LaunchOnly
}

pub(crate) fn launch_flags_active(config: &RunConfiguration) -> bool {
    kind_relevance(config.kind).deployment && config.supports_auto_webview()
}

fn environment_active(config: &RunConfiguration) -> bool {
    kind_relevance(config.kind).environment && !matches!(config.target, BuildTarget::ArkUiX(_))
}

fn targets_for(module: &ModuleInfo, product: &str) -> Vec<String> {
    module
        .targets
        .iter()
        .filter(|target| target.applies_to(product))
        .map(|target| target.name.clone())
        .collect()
}

fn select_module(config: &mut RunConfiguration, module: &ModuleInfo, project: &ProjectInfo) {
    config.module_name.clone_from(&module.name);
    config.deploy_modules.clear();
    config.specified_ability = false;
    config.target = match module.kind {
        ModuleKind::Har => BuildTarget::Har,
        ModuleKind::Hsp => BuildTarget::Hsp,
        _ => BuildTarget::Hap,
    };
    config.ability_name = module.abilities.first().cloned().unwrap_or_default();
    if targets_for(module, &config.product_name).is_empty()
        && let Some(product) = project
            .products
            .iter()
            .find(|p| !targets_for(module, &p.name).is_empty())
    {
        config.product_name.clone_from(&product.name);
    }
    config.target_name = targets_for(module, &config.product_name)
        .into_iter()
        .next()
        .unwrap_or_default();
}

pub(super) fn defaults(project: &ProjectInfo) -> RunConfigurations {
    let mut items: Vec<_> = project
        .modules
        .iter()
        .map(|module| {
            let mut c = RunConfiguration {
                name: module.name.clone(),
                product_name: project
                    .products
                    .first()
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "default".into()),
                ..Default::default()
            };
            select_module(&mut c, module, project);
            c
        })
        .collect();
    if items.is_empty() {
        items.push(RunConfiguration::default());
    }
    let active = project
        .modules
        .iter()
        .position(|m| m.kind == ModuleKind::Entry)
        .unwrap_or(0);
    RunConfigurations { items, active }
}

pub(super) fn active(s: &IdeState) -> &RunConfiguration {
    &s.profiles.items[s.profiles.active]
}

pub(crate) fn quality_target() -> open_deveco_core::AppQualityRequest {
    state().with(|s| {
        let c = active(s);
        let module = s.project.modules.iter().find(|m| m.name == c.module_name);
        let ability = if c.ability_name.is_empty() {
            module
                .and_then(|m| m.abilities.first())
                .cloned()
                .unwrap_or_default()
        } else {
            c.ability_name.clone()
        };
        open_deveco_core::AppQualityRequest {
            launch: open_deveco_core::LaunchConfig {
                device_id: s.selected_device_id.clone().unwrap_or_default(),
                bundle_name: active_bundle(s),
                module_name: Some(c.module_name.clone()),
                ability_name: ability,
                ..Default::default()
            },
            product: c.product_name.clone(),
            build_mode: c.build_mode.as_str().to_owned(),
            project_root: s.project.root.clone(),
            module_root: module.map(|m| m.root.clone()).unwrap_or_default(),
            ..Default::default()
        }
    })
}

pub(crate) fn active_product() -> String {
    state().with(|s| active(s).product_name.clone())
}

/// Bundle of the active product, matching the scope used by AppAnalyzer.
pub(crate) fn active_bundle_name() -> String {
    state().with(active_bundle)
}

/// Cloud Testing shares the active product, module, target and build mode
/// with local AppAnalyzer sessions, but always builds an APP package.
pub(crate) fn cloud_test_request(
    categories: Vec<AppAnalyzerCategory>,
    toolchain: ToolchainSettings,
) -> CloudTestRequest {
    state().with(|s| {
        let c = active(s);
        let module = s.project.modules.iter().find(|m| m.name == c.module_name);
        CloudTestRequest {
            project_root: s.project.root.clone(),
            module_root: module.map(|m| m.root.clone()).unwrap_or_default(),
            module_name: c.module_name.clone(),
            product: c.product_name.clone(),
            target_name: c.target_name.clone(),
            build_mode: c.build_mode.as_str().to_owned(),
            bundle_name: active_bundle(s),
            categories: categories.clone(),
            toolchain: toolchain.clone(),
        }
    })
}

/// Read-only build inputs needed to resolve configuration requests.
///
/// Implemented by both the reactive [`IdeState`] and [`WorkspaceSnapshot`] so
/// background workers can reuse the request builders without touching signals.
pub(super) trait WorkspaceView {
    fn project(&self) -> &ProjectInfo;
    fn toolchain(&self) -> &ToolchainSettings;
    fn signing_products(&self) -> &[open_deveco_core::ProductSigning];
    fn hvigor_preferences(&self) -> &open_deveco_core::model::developer_tools::HvigorPreferences;
    fn memory(&self) -> &open_deveco_core::model::developer_tools::MemorySettings;
    fn ohpm_modules(&self) -> &[OhpmModuleDeps];
    fn package_registry(&self) -> Option<&str>;
    fn package_proxy(&self) -> Option<&str>;
    fn selected_device_id(&self) -> Option<&str>;
}

impl WorkspaceView for IdeState {
    fn project(&self) -> &ProjectInfo {
        &self.project
    }
    fn toolchain(&self) -> &ToolchainSettings {
        &self.toolchain
    }
    fn signing_products(&self) -> &[open_deveco_core::ProductSigning] {
        &self.signing_products
    }
    fn hvigor_preferences(&self) -> &open_deveco_core::model::developer_tools::HvigorPreferences {
        &self.preferences.developer_tools.hvigor
    }
    fn memory(&self) -> &open_deveco_core::model::developer_tools::MemorySettings {
        &self.preferences.developer_tools.memory
    }
    fn ohpm_modules(&self) -> &[OhpmModuleDeps] {
        &self.ohpm_modules
    }
    fn package_registry(&self) -> Option<&str> {
        let host = self.ohpm_custom_host.trim();
        (self.ohpm_use_custom_host && !host.is_empty()).then_some(host)
    }
    fn package_proxy(&self) -> Option<&str> {
        [
            self.preferences.developer_tools.ohpm.proxy.as_str(),
            self.preferences.http_proxy.as_str(),
        ]
        .into_iter()
        .map(str::trim)
        .find(|p| !p.is_empty())
    }
    fn selected_device_id(&self) -> Option<&str> {
        self.selected_device_id.as_deref()
    }
}

/// Localized notices resolved on the engine thread for worker helpers.
///
/// `nsh_core::t!` reads reactive signals, so worker code receives these plain
/// strings instead of translating on its own thread.
#[derive(Clone)]
pub(super) struct WorkerMessages {
    pub(super) hvigor_invalid: String,
    pub(super) hvigor_tasks_stale: String,
    pub(super) run_config_hap_required: String,
    pub(super) run_config_no_ability: String,
    pub(super) status_no_hdc_device: String,
}

/// Plain snapshot of the workspace state consumed by build worker threads.
///
/// Capture on the engine thread before spawning and pass into worker helpers
/// such as Before-Launch execution and nested configuration runners.
#[derive(Clone)]
pub(super) struct WorkspaceSnapshot {
    project: ProjectInfo,
    toolchain: ToolchainSettings,
    signing_products: Vec<open_deveco_core::ProductSigning>,
    hvigor_preferences: open_deveco_core::model::developer_tools::HvigorPreferences,
    memory: open_deveco_core::model::developer_tools::MemorySettings,
    ohpm_modules: Vec<OhpmModuleDeps>,
    package_registry: Option<String>,
    package_proxy: Option<String>,
    selected_device_id: Option<String>,
    messages: WorkerMessages,
}

impl WorkspaceSnapshot {
    pub(super) fn capture(s: &IdeState) -> Self {
        Self {
            project: s.project.clone(),
            toolchain: s.toolchain.clone(),
            signing_products: s.signing_products.clone(),
            hvigor_preferences: s.preferences.developer_tools.hvigor.clone(),
            memory: s.preferences.developer_tools.memory.clone(),
            ohpm_modules: s.ohpm_modules.clone(),
            package_registry: super::ohpm::registry(s),
            package_proxy: super::ohpm::proxy(s),
            selected_device_id: s.selected_device_id.clone(),
            messages: WorkerMessages {
                hvigor_invalid: nsh_core::t!("hvigor.invalid").to_string(),
                hvigor_tasks_stale: nsh_core::t!("hvigor.tasks_stale").to_string(),
                run_config_hap_required: nsh_core::t!("run_config.hap_required").to_string(),
                run_config_no_ability: nsh_core::t!("run_config.no_ability").to_string(),
                status_no_hdc_device: nsh_core::t!("status.no_hdc_device").to_string(),
            },
        }
    }

    pub(super) fn messages(&self) -> &WorkerMessages {
        &self.messages
    }
}

impl WorkspaceView for WorkspaceSnapshot {
    fn project(&self) -> &ProjectInfo {
        &self.project
    }
    fn toolchain(&self) -> &ToolchainSettings {
        &self.toolchain
    }
    fn signing_products(&self) -> &[open_deveco_core::ProductSigning] {
        &self.signing_products
    }
    fn hvigor_preferences(&self) -> &open_deveco_core::model::developer_tools::HvigorPreferences {
        &self.hvigor_preferences
    }
    fn memory(&self) -> &open_deveco_core::model::developer_tools::MemorySettings {
        &self.memory
    }
    fn ohpm_modules(&self) -> &[OhpmModuleDeps] {
        &self.ohpm_modules
    }
    fn package_registry(&self) -> Option<&str> {
        self.package_registry.as_deref()
    }
    fn package_proxy(&self) -> Option<&str> {
        self.package_proxy.as_deref()
    }
    fn selected_device_id(&self) -> Option<&str> {
        self.selected_device_id.as_deref()
    }
}

fn product<'a, S: WorkspaceView + ?Sized>(
    s: &'a S,
    config: &RunConfiguration,
) -> Option<&'a open_deveco_core::ProductSigning> {
    s.signing_products()
        .iter()
        .find(|p| p.name == config.product_name)
}

pub(super) fn active_bundle(s: &IdeState) -> String {
    active_bundle_for(s, active(s))
}

pub(super) fn active_bundle_for<S: WorkspaceView + ?Sized>(
    s: &S,
    config: &RunConfiguration,
) -> String {
    product(s, config)
        .filter(|p| !p.bundle.is_empty())
        .map(|p| p.bundle.clone())
        .or_else(|| {
            s.project()
                .products
                .iter()
                .find(|p| p.name == config.product_name)?
                .bundle_name
                .clone()
        })
        .or_else(|| s.project().bundle_name.clone())
        .unwrap_or_default()
}

fn deployable(module: &ModuleInfo, product: &str) -> bool {
    module.kind != ModuleKind::Har
        && module
            .targets
            .iter()
            .any(|target| target.applies_to(product))
}

fn retain_deployable(project: &ProjectInfo, profile: &mut RunConfiguration) {
    profile.deploy_modules.retain(|name| {
        *name != profile.module_name
            && project
                .modules
                .iter()
                .any(|module| module.name == *name && deployable(module, &profile.product_name))
    });
}

// A product selected in Project Structure must still support the profile's module.
pub(super) fn choose_product(project: &ProjectInfo, profile: &mut RunConfiguration, name: &str) {
    if profile.product_name == name || !project.products.iter().any(|p| p.name == name) {
        return;
    }
    let Some(module) = project
        .modules
        .iter()
        .find(|m| m.name == profile.module_name)
    else {
        return;
    };
    let targets = targets_for(module, name);
    if let Some(first) = targets.first() {
        if !targets.contains(&profile.target_name) {
            profile.target_name.clone_from(first);
        }
        profile.product_name = name.to_owned();
        retain_deployable(project, profile);
    }
}

pub(crate) fn apply_signing(settings: &open_deveco_core::SigningSettings) {
    state().update(|s| {
        s.signing_products.clone_from(&settings.products);
        for product in &mut s.project.products {
            if let Some(binding) = settings.products.iter().find(|b| b.name == product.name) {
                product.signing_config.clone_from(&binding.config);
            }
        }
    });
    let profiles = state().with(|s| {
        let mut profiles = s.profiles.clone();
        choose_product(
            &s.project,
            &mut profiles.items[profiles.active],
            &settings.selected_product,
        );
        (profiles != s.profiles).then_some(profiles)
    });
    if let Some(profiles) = profiles {
        persist(profiles);
    }
}

pub(super) fn request(s: &IdeState, task: BuildTask) -> BuildRequest {
    request_for(s, active(s), task)
}

/// Whether the configuration's own signed-output choice applies to its kind.
pub(super) fn config_sign(config: &RunConfiguration) -> bool {
    kind_relevance(config.kind).sign && config.sign
}

pub(super) fn request_for<S: WorkspaceView + ?Sized>(
    s: &S,
    c: &RunConfiguration,
    task: BuildTask,
) -> BuildRequest {
    let project = s.project();
    let toolchain = s.toolchain();
    let relevance = kind_relevance(c.kind);
    let backend = if relevance.build_backend {
        c.build_backend.unwrap_or(toolchain.build_backend)
    } else {
        toolchain.build_backend
    };
    let native = !matches!(c.target, BuildTarget::ArkUiX(_));
    BuildRequest {
        workspace_root: project.root.clone(),
        module_root: project
            .modules
            .iter()
            .find(|m| m.name == c.module_name)
            .map(|m| m.root.clone()),
        module_name: c.module_name.clone(),
        product_name: c.product_name.clone(),
        target_name: c.target_name.clone(),
        target: Some(c.target),
        build_mode: c.build_mode.clone(),
        sign: config_sign(c) || (native && product(s, c).is_some_and(|p| p.sign_on_build)),
        extra_args: {
            let mut args = if relevance.build_flags {
                c.extra_args.clone()
            } else {
                Vec::new()
            };
            if relevance.build_flags && native && backend == open_deveco_core::BuildBackend::Hvigor
            {
                let prefs = s.hvigor_preferences();
                if prefs.offline && !args.iter().any(|a| a == "--offline") {
                    args.push("--offline".into());
                }
                if let Some(level) = prefs.log_level
                    && !args
                        .iter()
                        .any(|a| matches!(a.as_str(), "--debug" | "--info" | "--warn" | "--error"))
                {
                    args.push(level.flag().into());
                }
            }
            args
        },
        toolchain: open_deveco_core::ToolchainSettings {
            build_backend: backend,
            ..toolchain.clone()
        },
        package_registry: s.package_registry().map(str::to_owned),
        package_proxy: s.package_proxy().map(str::to_owned),
        task,
        environment: if relevance.environment {
            c.environment.clone()
        } else {
            Vec::new()
        },
        sanitizer: if native && relevance.sanitizers {
            c.sanitizer
        } else {
            None
        },
        binxo: native && relevance.sanitizers && c.binxo,
        debug_line: relevance.debug_line
            && c.debug_line
            && c.supports_debug_line(toolchain.build_backend),
        black_coverage: native && relevance.sanitizers && c.black_coverage,
        memory: s.memory().clone(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigSummary {
    pub index: usize,
    pub name: String,
    pub module_name: String,
    pub product_name: String,
    pub target_name: String,
    pub build_mode: BuildMode,
    pub target: BuildTarget,
    pub active: bool,
    pub pinned: bool,
}

pub(crate) fn selected_module_label() -> SharedString {
    state().with(|s| match s.profiles.items.get(s.profiles.active) {
        Some(profile) => profile.name.clone().into(),
        None => nsh_core::t!("run_config.new").into(),
    })
}

pub(crate) fn active_target() -> BuildTarget {
    // With no configuration the device picker still lists HarmonyOS
    // devices. Deployment stays disabled until a profile is selected.
    state().with(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .map(|profile| profile.target)
            .unwrap_or_default()
    })
}

pub(crate) fn summaries() -> Vec<ConfigSummary> {
    state().with(|s| {
        s.profiles
            .items
            .iter()
            .enumerate()
            .map(|(index, c)| ConfigSummary {
                index,
                name: c.name.clone(),
                module_name: c.module_name.clone(),
                product_name: c.product_name.clone(),
                target_name: c.target_name.clone(),
                build_mode: c.build_mode.clone(),
                target: c.target,
                active: index == s.profiles.active,
                pinned: c.pinned,
            })
            .collect()
    })
}

pub(crate) fn summary() -> SharedString {
    state().with(|s| {
        let Some(c) = s.profiles.items.get(s.profiles.active) else {
            return nsh_core::t!("run_config.new").into();
        };
        format!(
            "{} · {} · {} · {}",
            c.product_name,
            c.target_name,
            c.build_mode.as_str(),
            c.target.as_str().to_uppercase()
        )
        .into()
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HvigorConfig {
    pub index: usize,
    pub name: String,
    pub task: String,
}

fn hvigor_configs_of(s: &IdeState) -> Vec<HvigorConfig> {
    s.profiles
        .items
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == open_deveco_core::RunConfigurationKind::HvigorTask)
        .map(|(index, c)| HvigorConfig {
            index,
            name: c.name.clone(),
            task: c.hvigor_task.clone(),
        })
        .collect()
}

/// Only task configurations saved from Hvigor belong in its task tree.
pub(crate) fn hvigor_configs() -> Vec<HvigorConfig> {
    state().with(hvigor_configs_of)
}

pub(super) fn persist(profiles: RunConfigurations) -> bool {
    let root = super::current_project_root();
    if let Err(e) = app_services()
        .project
        .save_run_configurations(&root, &profiles)
    {
        state().update(|s| {
            if let Some(editor) = &mut s.profile_editor {
                editor.error = Some(e.to_string());
                editor.issue = None;
            }
            s.status_message = StatusText::Custom(e.to_string().into());
            push_log(s, format!("[configurations] {e}"));
        });
        return false;
    }
    let previous = active_product();
    state().update(|s| s.profiles = profiles);
    super::migration::product_changed(&previous);
    super::check_current_project_sdk();
    true
}

fn activate(i: usize) -> bool {
    let mut profiles = state().with(|s| s.profiles.clone());
    if i >= profiles.items.len() {
        return false;
    }
    if profiles.active == i {
        return true;
    }
    profiles.active = i;
    persist(profiles)
}

pub(crate) fn choose(i: usize) {
    activate(i);
}

fn run_config_guard(index: usize) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    let target_ok = state().with(|s| {
        s.profiles
            .items
            .get(index)
            .is_some_and(|cfg| super::arkui_x::target_allows_run(cfg.target))
    });
    if !target_ok {
        return Err(nsh_core::t!("run_anything.target_unavailable"));
    }
    if super::run_output::conflicting_busy() {
        return Err(nsh_core::t!("run_anything.busy"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn can_run_config(index: usize) -> bool {
    run_config_guard(index).is_ok()
}

pub(crate) fn run_config(index: usize) {
    let _ = try_run_config(index);
}

pub(crate) fn try_run_config(index: usize) -> Result<(), String> {
    run_config_guard(index)?;
    if !activate(index) {
        return Err(super::status_message().to_string());
    }
    let active = state().with_untracked(|s| super::configurations::active(s).clone());
    if request_launch_confirmation(LaunchIntent::Run, &active) {
        return Ok(());
    }
    match active.kind {
        open_deveco_core::RunConfigurationKind::OhosTest
        | open_deveco_core::RunConfigurationKind::LocalTest => super::testing::run_all_for(&active),
        _ => {
            super::trigger_run();
            Ok(())
        }
    }
}

/// Gate a menu, toolbar or configuration-row launch through the configuration
/// page when the target has Show this page enabled. Returns true when the page
/// now owns the launch and the caller must not start anything.
pub(crate) fn request_launch_confirmation(intent: LaunchIntent, config: &RunConfiguration) -> bool {
    if !config.show_before_launch {
        return false;
    }
    state().update(|s| {
        let selected = s
            .profiles
            .items
            .iter()
            .position(|c| c.name == config.name)
            .unwrap_or(s.profiles.active);
        if let Some(editor) = s.profile_editor.as_mut() {
            match &mut editor.pending_launch {
                // Rapid repeat clicks keep the page and the original intent.
                Some(pending) if pending.config_name == config.name => {}
                Some(pending) => {
                    editor.selected = selected;
                    editor.error = None;
                    editor.issue = None;
                    pending.config_name.clone_from(&config.name);
                    pending.intent = intent;
                }
                None => {
                    editor.selected = selected;
                    editor.error = None;
                    editor.issue = None;
                    editor.pending_launch = Some(PendingLaunch {
                        intent,
                        config_name: config.name.clone(),
                    });
                }
            }
        } else {
            let mut editor = Editor::new(
                s.profiles.items.iter().cloned().map(Draft::from).collect(),
                selected,
            );
            editor.pending_launch = Some(PendingLaunch {
                intent,
                config_name: config.name.clone(),
            });
            s.profile_editor = Some(editor);
        }
    });
    true
}

pub(crate) fn pending_launch_intent() -> Option<LaunchIntent> {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .and_then(|editor| editor.pending_launch.as_ref().map(|pending| pending.intent))
    })
}

pub(super) fn debug_kind_disabled_reason(config: &RunConfiguration) -> Option<&'static str> {
    match config.kind {
        open_deveco_core::RunConfigurationKind::Compound => Some("run_config.compound_no_debug"),
        open_deveco_core::RunConfigurationKind::HvigorTask => Some("run_config.hvigor_no_debug"),
        open_deveco_core::RunConfigurationKind::Plugin => {
            let catalog = app_services().plugins.catalog();
            let supported = open_deveco_core::plugin::find_run_configuration_type(
                &catalog,
                &config.plugin_type,
            )
            .is_some_and(|spec| spec.supports_debug);
            (!supported).then_some("run_config.plugin_no_debug")
        }
        _ => None,
    }
}

pub(super) fn debug_config_disabled_reason(config: &RunConfiguration) -> Option<&'static str> {
    if let Some(reason) = debug_kind_disabled_reason(config) {
        return Some(reason);
    }
    if config.kind == open_deveco_core::RunConfigurationKind::Plugin {
        return None;
    }
    super::arkui_x::debug_disabled_reason(config.target)
}

pub(crate) fn debug_disabled_reason(index: usize) -> Option<&'static str> {
    state().with(|s| {
        s.profiles
            .items
            .get(index)
            .and_then(debug_config_disabled_reason)
    })
}

pub(crate) fn active_debug_disabled_reason() -> Option<&'static str> {
    state().with(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .and_then(debug_config_disabled_reason)
    })
}

pub(crate) fn can_debug_config(index: usize) -> bool {
    let allowed = state().with(|s| {
        s.profiles
            .items
            .get(index)
            .is_some_and(|cfg| debug_config_disabled_reason(cfg).is_none())
    });
    allowed && super::debug_sessions::can_launch()
}

pub(crate) fn can_debug_active() -> bool {
    let allowed = state().with(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .is_some_and(|cfg| debug_config_disabled_reason(cfg).is_none())
    });
    allowed && super::debug_sessions::can_launch()
}

pub(crate) fn debug_config(index: usize) {
    if !can_debug_config(index) {
        return;
    }
    if activate(index) {
        super::trigger_debug();
    }
}

fn resolve_config_index(
    items: &[RunConfiguration],
    index: usize,
    expected_name: &str,
) -> Option<usize> {
    if items.get(index).is_some_and(|c| c.name == expected_name) {
        Some(index)
    } else {
        items.iter().position(|c| c.name == expected_name)
    }
}

pub(crate) fn has_active() -> bool {
    state().with(|s| !s.profiles.items.is_empty() && s.profiles.active < s.profiles.items.len())
}

pub(crate) fn active_name() -> String {
    state().with(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn can_edit_active() -> bool {
    has_active()
}

pub(crate) fn edit_active() {
    let (valid, active) = state().with_untracked(|s| {
        (
            !s.profiles.items.is_empty() && s.profiles.active < s.profiles.items.len(),
            s.profiles.active,
        )
    });
    if valid {
        edit_config(active);
    }
}

pub(crate) fn edit_config_named(index: usize, expected_name: &str) {
    let target =
        state().with_untracked(|s| resolve_config_index(&s.profiles.items, index, expected_name));
    if let Some(idx) = target {
        edit_config(idx);
    }
}

pub(crate) fn toggle_pin_config(index: usize, expected_name: &str) {
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    let Some(idx) = resolve_config_index(&profiles.items, index, expected_name) else {
        return;
    };
    profiles.items[idx].pinned = !profiles.items[idx].pinned;
    persist(profiles);
}

fn active_execution_busy() -> bool {
    super::run_output::conflicting_busy()
        || super::arkui_x::running()
        || super::debug_active()
        || super::testing::running()
}

fn delete_guard_reason(valid: bool, count: usize) -> Option<&'static str> {
    if !valid {
        None
    } else if active_execution_busy() {
        Some("run_config.delete_busy")
    } else if count < 2 {
        Some("run_config.delete_last")
    } else {
        None
    }
}

pub(crate) fn delete_disabled_reason() -> Option<&'static str> {
    state().with(|s| {
        let active_valid =
            !s.profiles.items.is_empty() && s.profiles.active < s.profiles.items.len();
        delete_guard_reason(active_valid, s.profiles.items.len())
    })
}

pub(crate) fn can_delete_active() -> bool {
    has_active() && delete_disabled_reason().is_none()
}

pub(crate) fn config_delete_disabled_reason(
    index: usize,
    expected_name: &str,
) -> Option<&'static str> {
    state().with(|s| {
        let valid = resolve_config_index(&s.profiles.items, index, expected_name).is_some();
        delete_guard_reason(valid, s.profiles.items.len())
    })
}

pub(crate) fn can_delete_config(index: usize, expected_name: &str) -> bool {
    state().with(|s| {
        resolve_config_index(&s.profiles.items, index, expected_name).is_some()
            && delete_guard_reason(true, s.profiles.items.len()).is_none()
    })
}

pub(crate) fn request_delete_active() {
    let target = state().with_untracked(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .map(|c| (s.profiles.active, c.name.clone()))
    });
    if let Some((index, expected_name)) = target {
        request_delete_config(index, &expected_name);
    }
}

pub(crate) fn request_delete_config(index: usize, expected_name: &str) {
    if active_execution_busy() {
        return;
    }
    state().update(|s| {
        if s.profiles.items.len() < 2 {
            return;
        }
        if let Some(idx) = resolve_config_index(&s.profiles.items, index, expected_name) {
            s.profile_delete_confirm = Some((idx, s.profiles.items[idx].name.clone()));
        }
    });
}

pub(crate) fn delete_confirm_open() -> bool {
    state().with(|s| s.profile_delete_confirm.is_some())
}

pub(crate) fn delete_confirm_name() -> String {
    state().with(|s| {
        s.profile_delete_confirm
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default()
    })
}

pub(crate) fn cancel_delete() {
    state().update(|s| s.profile_delete_confirm = None);
}

pub(crate) fn confirm_delete() {
    let Some((index, expected_name)) = state().with_untracked(|s| s.profile_delete_confirm.clone())
    else {
        return;
    };
    state().update(|s| s.profile_delete_confirm = None);
    if active_execution_busy() {
        return;
    }
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    if profiles.items.len() < 2 {
        return;
    }
    let Some(idx) = resolve_config_index(&profiles.items, index, &expected_name) else {
        return;
    };
    let was_active = profiles.active;
    profiles.items.remove(idx);
    profiles.active = if was_active == idx {
        idx.min(profiles.items.len() - 1)
    } else if was_active > idx {
        was_active - 1
    } else {
        was_active.min(profiles.items.len() - 1)
    };
    persist(profiles);
}

pub(crate) fn edit_config(index: usize) {
    state().update(|s| {
        let selected = if index < s.profiles.items.len() {
            index
        } else {
            s.profiles.active
        };
        s.profile_editor = Some(Editor::new(
            s.profiles.items.iter().cloned().map(Draft::from).collect(),
            selected,
        ));
    });
}

pub(crate) fn duplicate_active() {
    open();
    add(true);
}

fn quick(change: impl FnOnce(&mut RunConfiguration)) {
    let mut profiles = state().with(|s| s.profiles.clone());
    change(&mut profiles.items[profiles.active]);
    persist(profiles);
}

pub(crate) fn mode() -> BuildMode {
    state().with(|s| active(s).build_mode.clone())
}

/// Active build mode and the modes defined by the project, shared by Hvigor
/// and AppAnalyzer. A not-yet-scanned project has no mode list; callers keep
/// validating against `project_modes` once a project is loaded.
pub(crate) fn modes() -> (String, Vec<String>) {
    state().with(|s| {
        (
            active(s).build_mode.as_str().to_owned(),
            s.project.build_modes.clone(),
        )
    })
}

pub(crate) fn project_modes() -> Vec<String> {
    state().with(|s| s.project.build_modes.clone())
}

/// Whether the project defines `mode`. Before a project model is loaded only
/// the standard modes remain valid so a fallback workspace can still run.
pub(crate) fn mode_supported(mode: &str) -> bool {
    state().with(|s| {
        if s.project.build_modes.is_empty() {
            matches!(mode, "debug" | "release")
        } else {
            s.project.build_modes.iter().any(|m| m == mode)
        }
    })
}

pub(crate) fn set_mode(mode: BuildMode) {
    quick(|c| c.build_mode = mode);
}

pub(crate) fn toggle_sign() {
    quick(|c| c.sign = !c.sign);
}

pub(crate) fn sign_action() -> SharedString {
    state().with(|s| {
        if active(s).sign {
            nsh_core::t!("run_config.sign_off")
        } else {
            nsh_core::t!("run_config.sign_on")
        }
        .into()
    })
}

pub(crate) fn selected_variant(product: &str, target: &str) -> bool {
    state().with(|s| {
        s.profiles
            .items
            .get(s.profiles.active)
            .is_some_and(|c| c.product_name == product && c.target_name == target)
    })
}

pub(crate) fn variants() -> Vec<(String, String)> {
    state().with(|s| {
        let Some(c) = s.profiles.items.get(s.profiles.active) else {
            return vec![];
        };
        let Some(module) = s.project.modules.iter().find(|m| m.name == c.module_name) else {
            return vec![];
        };
        s.project
            .products
            .iter()
            .flat_map(|p| {
                targets_for(module, &p.name)
                    .into_iter()
                    .map(|t| (p.name.clone(), t))
            })
            .collect()
    })
}

fn variant_available(s: &IdeState, product: &str, target: &str) -> bool {
    let c = active(s);
    let Some(module) = s.project.modules.iter().find(|m| m.name == c.module_name) else {
        return false;
    };
    s.project.products.iter().any(|p| p.name == product)
        && targets_for(module, product).iter().any(|t| t == target)
}

fn variant_valid(project: &ProjectInfo, c: &RunConfiguration) -> bool {
    if project.modules.is_empty() {
        return true;
    }
    project.products.iter().any(|p| p.name == c.product_name)
        && project.modules.iter().any(|m| {
            m.name == c.module_name && targets_for(m, &c.product_name).contains(&c.target_name)
        })
}

/// Validate the active product and target against the project model without
/// rewriting the selection.
pub(crate) fn active_variant_valid() -> bool {
    state().with(|s| variant_valid(&s.project, active(s)))
}

pub(crate) fn switch_variant(product: &str, target: &str) {
    if !state().with_untracked(|s| variant_available(s, product, target)) {
        return;
    }
    let project = state().with_untracked(|s| s.project.clone());
    quick(|c| {
        c.product_name = product.to_owned();
        c.target_name = target.to_owned();
        retain_deployable(&project, c);
    });
}

pub(crate) fn is_open() -> bool {
    state().with(|s| s.profile_editor.is_some())
}

pub(crate) fn open() {
    state().update(|s| {
        s.profile_editor = Some(Editor::new(
            s.profiles.items.iter().cloned().map(Draft::from).collect(),
            s.profiles.active,
        ));
    });
}

pub(crate) fn close() {
    let mut origin = None;
    state().update(|s| {
        origin = s.profile_editor.take().map(|editor| editor.origin);
    });
    if let Some(origin) = origin {
        crate::projects::after_render(move || {
            if crate::projects::active() && !crate::modals::is_open() {
                origin.restore();
            }
        });
    }
}

/// Confirm the configuration page. A pending launch applies and starts once
/// with the edited parameters and original Run/Debug intent; otherwise this
/// behaves like the ordinary OK button.
pub(crate) fn confirm() -> bool {
    let Some(intent) = pending_launch_intent() else {
        return apply(true);
    };
    if !apply(false) {
        return false;
    }
    close();
    dispatch_confirmed(intent);
    true
}

/// Launch directly from the configuration editor with an explicit Run/Debug
/// choice, applying validation first without re-opening the confirmation page.
pub(crate) fn launch_from_editor(intent: LaunchIntent) -> bool {
    if !apply(false) {
        return false;
    }
    close();
    dispatch_confirmed(intent);
    true
}

fn dispatch_confirmed(intent: LaunchIntent) {
    match intent {
        LaunchIntent::Run => super::build::dispatch_run_confirmed(),
        LaunchIntent::Debug => super::debug::dispatch_debug_confirmed(),
    }
}

pub(crate) fn rows() -> (usize, Vec<String>) {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .map(|e| {
                (
                    e.selected,
                    e.rows.iter().map(|d| d.config.name.clone()).collect(),
                )
            })
            .unwrap_or_default()
    })
}

pub(crate) fn draft() -> Draft {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .and_then(|e| e.rows.get(e.selected).cloned())
            .unwrap_or_else(|| active(s).clone().into())
    })
}

pub(crate) fn error() -> Option<String> {
    state().with(|s| s.profile_editor.as_ref().and_then(|e| e.error.clone()))
}

pub(crate) fn active_tab() -> usize {
    state().with(|s| {
        s.profile_editor.as_ref().map_or(0, |e| {
            let kind = e
                .rows
                .get(e.selected)
                .map_or(RunConfigurationKind::App, |row| row.config.kind);
            if tab_available(kind, e.tab) { e.tab } else { 0 }
        })
    })
}

pub(crate) fn select_tab(tab: usize) {
    state().update(|s| {
        if let Some(e) = &mut s.profile_editor {
            let kind = e
                .rows
                .get(e.selected)
                .map_or(RunConfigurationKind::App, |row| row.config.kind);
            if tab_available(kind, tab) {
                e.tab = tab;
            }
        }
    });
}

pub(crate) fn active_issue() -> Option<ValidationIssue> {
    state().with(|s| {
        let e = s.profile_editor.as_ref()?;
        e.issue
            .as_ref()
            .filter(|issue| issue.row == e.selected)
            .cloned()
    })
}

pub(crate) fn is_field_invalid(field: ValidationField) -> bool {
    active_issue().is_some_and(|issue| issue.field == field)
}

pub(crate) fn take_focus(nonce: u64) -> bool {
    let mut claimed = false;
    state().update(|s| {
        if let Some(e) = &mut s.profile_editor
            && let Some(issue) = &mut e.issue
            && issue.row == e.selected
            && issue.nonce == nonce
            && issue.focus_pending
        {
            issue.focus_pending = false;
            claimed = true;
        }
    });
    claimed
}

fn edit(change: impl FnOnce(&mut Editor, &ProjectInfo)) {
    state().update(|s| {
        if let Some(e) = &mut s.profile_editor {
            e.error = None;
            e.issue = None;
            change(e, &s.project);
        }
    });
}

pub(crate) fn update(change: impl FnOnce(&mut Draft)) {
    edit(|e, _| {
        if let Some(draft) = e.rows.get_mut(e.selected) {
            change(draft);
        }
    });
}

fn find_external_tool<'a>(
    tools: &'a [open_deveco_core::model::developer_tools::ExternalTool],
    reference: &str,
) -> Option<&'a open_deveco_core::model::developer_tools::ExternalTool> {
    let reference = reference.trim();
    if reference.is_empty() {
        return None;
    }
    tools
        .iter()
        .find(|tool| tool.action().id == reference)
        .or_else(|| tools.iter().find(|tool| tool.action().title == reference))
}

pub(crate) fn external_tool_picker() -> Option<ExternalToolPicker> {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .and_then(|e| e.external_tool_picker.clone())
    })
}

pub(crate) fn open_external_tool_picker(editing: Option<usize>) {
    let tools = super::external_tools();
    edit(|e, _| {
        let reference = editing.and_then(|index| {
            let row = e.rows.get(e.selected)?;
            match row.config.before_launch.get(index)? {
                open_deveco_core::BeforeLaunchStep::ExternalTool { command } => {
                    Some(command.clone())
                }
                _ => None,
            }
        });
        if editing.is_some() && reference.is_none() {
            return;
        }
        let selected = reference
            .as_deref()
            .and_then(|reference| find_external_tool(&tools, reference))
            .map(|tool| tool.action().id)
            .unwrap_or_default();
        e.external_tool_picker = Some(ExternalToolPicker { editing, selected });
    });
}

pub(crate) fn select_external_tool(id: &str) {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor
            && let Some(picker) = &mut editor.external_tool_picker
        {
            picker.selected = id.to_owned();
        }
    });
}

pub(crate) fn cancel_external_tool_picker() {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor {
            editor.external_tool_picker = None;
        }
    });
}

pub(crate) fn external_tool_picker_selection_valid() -> bool {
    let Some(picker) = external_tool_picker() else {
        return false;
    };
    !picker.selected.is_empty()
        && super::external_tools()
            .iter()
            .any(|tool| tool.action().id == picker.selected)
}

pub(crate) fn confirm_external_tool_picker() {
    let Some(picker) = external_tool_picker() else {
        return;
    };
    let tools = super::external_tools();
    let Some(tool) = tools
        .iter()
        .find(|tool| tool.action().id == picker.selected)
    else {
        return;
    };
    let id = tool.action().id;
    state().update(|s| {
        let Some(editor) = &mut s.profile_editor else {
            return;
        };
        let row = editor.selected;
        let applied = if let Some(index) = picker.editing {
            match editor
                .rows
                .get_mut(row)
                .and_then(|draft| draft.config.before_launch.get_mut(index))
            {
                Some(open_deveco_core::BeforeLaunchStep::ExternalTool { command }) => {
                    *command = id.clone();
                    true
                }
                _ => false,
            }
        } else if let Some(draft) = editor.rows.get_mut(row) {
            draft
                .config
                .before_launch
                .push(open_deveco_core::BeforeLaunchStep::ExternalTool {
                    command: id.clone(),
                });
            true
        } else {
            false
        };
        if applied {
            editor.external_tool_picker = None;
        }
    });
}

fn configuration_targets_in(rows: &[Draft], selected: usize) -> Vec<ConfigurationTarget> {
    let mut seen = std::collections::HashSet::new();
    rows.iter()
        .enumerate()
        .filter(|(index, _)| *index != selected)
        .filter_map(|(_, row)| {
            let name = row.config.name.trim();
            (!name.is_empty() && seen.insert(name.to_owned())).then(|| ConfigurationTarget {
                name: name.to_owned(),
                kind: row.config.kind,
            })
        })
        .collect()
}

pub(crate) fn configuration_targets() -> Vec<ConfigurationTarget> {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .map(|e| configuration_targets_in(&e.rows, e.selected))
            .unwrap_or_default()
    })
}

/// Other configurations visible in the picker, including unsupported kinds so
/// the chooser can explain why they cannot be nested.
pub(crate) fn configuration_target_choices() -> Vec<ConfigurationTargetChoice> {
    let current = draft().config.name;
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .map(|e| {
                e.rows
                    .iter()
                    .filter(|row| row.config.name != current)
                    .filter(|row| !row.config.name.trim().is_empty())
                    .map(|row| ConfigurationTargetChoice {
                        name: row.config.name.clone(),
                        kind: row.config.kind,
                        supported: before_launch_target_supported(row.config.kind),
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn configuration_picker_state(
    rows: &[Draft],
    selected: usize,
    editing: Option<usize>,
) -> Option<ConfigurationPicker> {
    let reference = match editing {
        Some(index) => match rows.get(selected)?.config.before_launch.get(index)? {
            open_deveco_core::BeforeLaunchStep::RunConfiguration { name } => Some(name.clone()),
            _ => return None,
        },
        None => None,
    };
    let targets = configuration_targets_in(rows, selected);
    let selected = reference
        .as_deref()
        .map(str::trim)
        .filter(|reference| targets.iter().any(|target| target.name == *reference))
        .unwrap_or_default()
        .to_owned();
    Some(ConfigurationPicker { editing, selected })
}

pub(crate) fn configuration_picker() -> Option<ConfigurationPicker> {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .and_then(|e| e.configuration_picker.clone())
    })
}

pub(crate) fn open_configuration_picker(editing: Option<usize>) {
    edit(|e, _| {
        if let Some(picker) = configuration_picker_state(&e.rows, e.selected, editing) {
            e.configuration_picker = Some(picker);
        }
    });
}

pub(crate) fn select_configuration_target(name: &str) {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor
            && let Some(picker) = &mut editor.configuration_picker
        {
            picker.selected = name.to_owned();
        }
    });
}

pub(crate) fn cancel_configuration_picker() {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor {
            editor.configuration_picker = None;
        }
    });
}

pub(crate) fn configuration_picker_selection_valid() -> bool {
    let Some(picker) = configuration_picker() else {
        return false;
    };
    !picker.selected.trim().is_empty()
        && configuration_target_choices()
            .iter()
            .any(|choice| choice.name == picker.selected.trim() && choice.supported)
}

fn apply_configuration_picker_target(
    row: &mut Draft,
    picker: &ConfigurationPicker,
    target: &str,
) -> bool {
    let target = target.trim();
    if target.is_empty() {
        return false;
    }
    if let Some(index) = picker.editing {
        match row.config.before_launch.get_mut(index) {
            Some(open_deveco_core::BeforeLaunchStep::RunConfiguration { name }) => {
                *name = target.to_owned();
                true
            }
            _ => false,
        }
    } else {
        row.config
            .before_launch
            .push(open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: target.to_owned(),
            });
        true
    }
}

pub(crate) fn confirm_configuration_picker() {
    let Some(picker) = configuration_picker() else {
        return;
    };
    let target = picker.selected.trim().to_owned();
    if target.is_empty() || !configuration_picker_selection_valid() {
        return;
    }
    state().update(|s| {
        let Some(editor) = &mut s.profile_editor else {
            return;
        };
        let applied = editor
            .rows
            .get_mut(editor.selected)
            .is_some_and(|row| apply_configuration_picker_target(row, &picker, &target));
        if applied {
            editor.configuration_picker = None;
        }
    });
}

pub(crate) fn hvigor_task_picker() -> Option<HvigorTaskPicker> {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .and_then(|e| e.hvigor_task_picker.clone())
    })
}

/// Choices offered by the Before-Launch Hvigor task picker. Target variants
/// collapse to their module because saved steps select a module and the
/// executor resolves the target applicable to the configuration's product.
pub(crate) fn hvigor_task_choices() -> Vec<open_deveco_core::HvigorTask> {
    let (config, editing) = state().with(|s| {
        let draft = s
            .profile_editor
            .as_ref()
            .and_then(|e| e.rows.get(e.selected))
            .map(|d| d.config.clone());
        let config = draft.clone().unwrap_or_else(|| active(s).clone());
        let editing = draft.as_ref().and_then(|config| {
            let editor = s.profile_editor.as_ref()?;
            let index = editor.hvigor_task_picker.as_ref()?.editing?;
            match config.before_launch.get(index)? {
                open_deveco_core::BeforeLaunchStep::HvigorTask { name, module } => {
                    Some((name.clone(), module.clone()))
                }
                _ => None,
            }
        });
        (config, editing)
    });
    let mut rows = super::hvigor::tasks_for(&config);
    let mut seen = std::collections::HashSet::new();
    rows.retain(|task| {
        let module = task.module.as_ref().map(|(name, _)| name.clone());
        seen.insert((module, task.name.clone()))
    });
    if let Some((name, module)) = editing
        && !rows.iter().any(|task| {
            task.name == name && task.module.as_ref().map(|(m, _)| m) == module.as_ref()
        })
    {
        rows.push(open_deveco_core::HvigorTask {
            module: module.map(|name| (name, String::new())),
            name,
            ..Default::default()
        });
    }
    rows.sort_by(|a, b| {
        let a_scope = a.module.as_ref().map_or("", |(name, _)| name.as_str());
        let b_scope = b.module.as_ref().map_or("", |(name, _)| name.as_str());
        a_scope.cmp(b_scope).then_with(|| a.name.cmp(&b.name))
    });
    rows
}

pub(crate) fn open_hvigor_task_picker(editing: Option<usize>) {
    edit(|e, _| {
        let current = editing.and_then(|index| {
            let row = e.rows.get(e.selected)?;
            match row.config.before_launch.get(index)? {
                open_deveco_core::BeforeLaunchStep::HvigorTask { name, module } => {
                    Some((name.clone(), module.clone()))
                }
                _ => None,
            }
        });
        if editing.is_some() && current.is_none() {
            return;
        }
        let (name, module) = current.unwrap_or_default();
        e.hvigor_task_picker = Some(HvigorTaskPicker {
            editing,
            module,
            name,
        });
    });
}

pub(crate) fn select_hvigor_task(module: Option<&str>, name: &str) {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor
            && let Some(picker) = &mut editor.hvigor_task_picker
        {
            picker.module = module.map(str::to_owned);
            picker.name = name.to_owned();
        }
    });
}

pub(crate) fn cancel_hvigor_task_picker() {
    state().update(|s| {
        if let Some(editor) = &mut s.profile_editor {
            editor.hvigor_task_picker = None;
        }
    });
}

pub(crate) fn hvigor_task_picker_selection_valid() -> bool {
    let Some(picker) = hvigor_task_picker() else {
        return false;
    };
    !picker.name.is_empty()
        && hvigor_task_choices().iter().any(|task| {
            task.name == picker.name
                && task.module.as_ref().map(|(module, _)| module) == picker.module.as_ref()
        })
}

pub(crate) fn confirm_hvigor_task_picker() {
    let Some(picker) = hvigor_task_picker() else {
        return;
    };
    if !hvigor_task_picker_selection_valid() {
        return;
    }
    let step = open_deveco_core::BeforeLaunchStep::HvigorTask {
        name: picker.name,
        module: picker.module,
    };
    state().update(|s| {
        let Some(editor) = &mut s.profile_editor else {
            return;
        };
        let row = editor.selected;
        let applied = if let Some(index) = picker.editing {
            match editor
                .rows
                .get_mut(row)
                .and_then(|draft| draft.config.before_launch.get_mut(index))
            {
                Some(existing)
                    if matches!(
                        existing,
                        open_deveco_core::BeforeLaunchStep::HvigorTask { .. }
                    ) =>
                {
                    *existing = step.clone();
                    true
                }
                _ => false,
            }
        } else if let Some(draft) = editor.rows.get_mut(row) {
            draft.config.before_launch.push(step.clone());
            true
        } else {
            false
        };
        if applied {
            editor.hvigor_task_picker = None;
        }
    });
}

/// Label a Run Another Configuration row, surfacing stale or unsupported
/// references saved in an existing configuration.
pub(crate) fn configuration_step_label(name: &str) -> String {
    let base = format!("{}: {name}", nsh_core::t!("run_config.step_config"));
    let status = state().with(|s| {
        let Some(editor) = s.profile_editor.as_ref() else {
            return "missing";
        };
        let current = editor
            .rows
            .get(editor.selected)
            .map(|row| row.config.name.as_str());
        let target = editor
            .rows
            .iter()
            .find(|row| row.config.name == name && Some(row.config.name.as_str()) != current);
        match target {
            None => "missing",
            Some(row) if !before_launch_target_supported(row.config.kind) => "unsupported",
            Some(_) => "ok",
        }
    });
    match status {
        "missing" if name.trim().is_empty() => nsh_core::t!("run_config.step_config_missing"),
        "missing" => nsh_core::t!("run_config.step_config_deleted", name = name),
        "unsupported" => format!(
            "{base} ({})",
            nsh_core::t!("run_config.step_config_unsupported")
        ),
        _ => base,
    }
}

pub(crate) fn select(i: usize) {
    edit(|e, _| {
        if i < e.rows.len() {
            e.selected = i;
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditorRowSummary {
    pub index: usize,
    pub name: String,
    pub kind: open_deveco_core::RunConfigurationKind,
    pub pinned: bool,
}

pub(crate) fn grouped_rows() -> (usize, Vec<EditorRowSummary>) {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .map(|e| {
                (
                    e.selected,
                    e.rows
                        .iter()
                        .enumerate()
                        .map(|(index, d)| EditorRowSummary {
                            index,
                            name: d.config.name.clone(),
                            kind: d.config.kind,
                            pinned: d.config.pinned,
                        })
                        .collect(),
                )
            })
            .unwrap_or_default()
    })
}

pub(crate) fn plugin_run_types() -> Vec<open_deveco_core::plugin::PluginRunConfigurationType> {
    open_deveco_core::plugin::run_configuration_types(&app_services().plugins.catalog())
}

pub(crate) fn draft_plugin_run_type() -> Option<open_deveco_core::plugin::PluginRunConfigurationType>
{
    let type_id = draft().config.plugin_type;
    let catalog = app_services().plugins.catalog();
    open_deveco_core::plugin::find_run_configuration_type(&catalog, &type_id)
}

pub(crate) fn set_plugin_type(type_id: &str) {
    let catalog = app_services().plugins.catalog();
    let spec = open_deveco_core::plugin::find_run_configuration_type(&catalog, type_id);
    edit(|e, _| {
        let Some(row) = e.rows.get_mut(e.selected) else {
            return;
        };
        row.config.kind = open_deveco_core::RunConfigurationKind::Plugin;
        row.config.plugin_type = type_id.to_owned();
        if let Some(spec) = spec.as_ref() {
            for field in &spec.fields {
                row.config
                    .plugin_fields
                    .entry(field.key.clone())
                    .or_insert_with(|| field.default_value.clone());
            }
            if row.config.before_launch.is_empty() && !spec.default_before_launch.is_empty() {
                row.config.before_launch =
                    spec.default_before_launch.iter().map(Into::into).collect();
            }
        }
    });
}

pub(crate) fn set_plugin_field(key: &str, value: String) {
    let owned_key = key.to_owned();
    edit(|e, _| {
        if let Some(row) = e.rows.get_mut(e.selected) {
            row.config.plugin_fields.insert(owned_key.clone(), value);
        }
    });
}

pub(crate) fn validate_plugin_config(
    cfg: &open_deveco_core::RunConfiguration,
    root: &std::path::Path,
) -> Result<String, String> {
    let out = open_deveco_core::plugin::validate_plugin_run_configuration(
        &app_services().plugins,
        cfg,
        root,
    )?;
    if !out.valid {
        return Err(if out.errors.is_empty() {
            nsh_core::t!("run_config.invalid_plugin").to_string()
        } else {
            out.errors.join("; ")
        });
    }
    Ok(if out.summary.trim().is_empty() {
        nsh_core::t!("run_config.plugin_valid").to_string()
    } else {
        out.summary
    })
}

pub(crate) fn add_plugin_kind(type_id: &str) {
    let catalog = app_services().plugins.catalog();
    let Some(spec) = open_deveco_core::plugin::find_run_configuration_type(&catalog, type_id)
    else {
        return;
    };
    edit(|e, p| {
        let initial = defaults(p);
        let template = &initial.items[initial.active];
        let mut cfg = open_deveco_core::plugin::build_plugin_run_configuration(
            &spec,
            spec.title.clone(),
            template.module_name.clone(),
            template.product_name.clone(),
        );
        cfg.target_name.clone_from(&template.target_name);
        let base = spec.title.clone();
        let mut n = 2;
        while e.rows.iter().any(|d| d.config.name == cfg.name) {
            cfg.name = format!("{base} ({n})");
            n += 1;
        }
        e.selected = e.rows.len();
        e.rows.push(cfg.into());
    });
}

/// Capture active editor input needed to discover runnable candidates off the UI thread.
pub(crate) fn active_file_runnable_input() -> Option<(std::path::PathBuf, String, String)> {
    let (path, content) = super::active_file_snapshot()?;
    let services = app_services();
    let catalog = services.plugins.catalog();
    let language = catalog
        .language_for_path(&path)
        .map(|l| format!("plugin:{}", l.id))
        .or_else(|| services.syntax.language_for_path(&path).map(str::to_owned))?;
    let text = super::format::display(content).to_string();
    Some((path, language, text))
}

/// Inspect pre-captured active editor text (`tasks.scm` / `runnables.scm`) on a worker
/// thread and map runnables against registered `run.configurationType` entries.
pub(crate) fn resolve_runnable_candidates(
    path: std::path::PathBuf,
    language: String,
    text: String,
) -> Vec<(String, String, String, std::path::PathBuf)> {
    let services = app_services();
    let catalog = services.plugins.catalog();
    let Ok(tree) = services.syntax.structure(&language, &path, &text) else {
        return Vec::new();
    };
    let types = open_deveco_core::plugin::run_configuration_types(&catalog);
    let mut out = Vec::new();
    for runnable in tree.runnables.into_iter().take(16) {
        if let Some(spec) = types
            .iter()
            .find(|spec| spec.matches_runnable(&runnable.kind))
        {
            let name = if runnable.name.trim().is_empty() {
                spec.title.clone()
            } else {
                runnable.name.clone()
            };
            out.push((
                format!("{} · {name}", spec.title),
                runnable.kind,
                name,
                path.clone(),
            ));
        }
    }
    out
}

/// Automatically match a `tasks.scm`/`runnables.scm` runnable kind against active
/// `run.configurationType` contributions, persisting and activating it without restart.
pub(crate) fn match_and_add_runnable(
    runnable_kind: &str,
    runnable_name: &str,
    file_path: Option<&std::path::Path>,
) -> Option<usize> {
    let catalog = app_services().plugins.catalog();
    let (module_name, product_name) = state().with_untracked(|s| {
        let cur = active(s);
        (cur.module_name.clone(), cur.product_name.clone())
    });
    let mut cfg = open_deveco_core::plugin::match_runnable_configuration(
        &catalog,
        runnable_kind,
        runnable_name,
        file_path,
        &module_name,
        &product_name,
    )?;
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    if let Some(existing) = profiles.items.iter().position(|c| {
        c.kind == open_deveco_core::RunConfigurationKind::Plugin
            && c.plugin_type == cfg.plugin_type
            && c.plugin_fields.get("_runnable_kind") == cfg.plugin_fields.get("_runnable_kind")
            && c.plugin_fields.get("_runnable_name") == cfg.plugin_fields.get("_runnable_name")
    }) {
        profiles.active = existing;
        persist(profiles);
        return Some(existing);
    }
    let base = cfg.name.clone();
    let mut n = 2;
    while profiles.items.iter().any(|c| c.name == cfg.name) {
        cfg.name = format!("{base} ({n})");
        n += 1;
    }
    let index = profiles.items.len();
    profiles.items.push(cfg);
    profiles.active = index;
    if persist(profiles) { Some(index) } else { None }
}

pub(crate) fn add_kind(kind: open_deveco_core::RunConfigurationKind) {
    let first_plugin = (kind == open_deveco_core::RunConfigurationKind::Plugin)
        .then(plugin_run_types)
        .and_then(|mut list| list.drain(..).next());
    edit(|e, p| {
        let initial = defaults(p);
        let mut row: Draft = initial.items[initial.active].clone().into();
        row.config.kind = kind;
        let base = match kind {
            open_deveco_core::RunConfigurationKind::App => row.config.name.clone(),
            open_deveco_core::RunConfigurationKind::OhosTest => "OHOS Test".into(),
            open_deveco_core::RunConfigurationKind::LocalTest => "Local Test".into(),
            open_deveco_core::RunConfigurationKind::Native => "Native".into(),
            open_deveco_core::RunConfigurationKind::Compound => "Compound".into(),
            open_deveco_core::RunConfigurationKind::Attach => "Attach".into(),
            open_deveco_core::RunConfigurationKind::HvigorTask => {
                row.config.hvigor_task = "assembleApp".into();
                "Hvigor Task".into()
            }
            open_deveco_core::RunConfigurationKind::Plugin => {
                if let Some(spec) = first_plugin.as_ref() {
                    row.config.plugin_type.clone_from(&spec.id);
                    for field in &spec.fields {
                        row.config
                            .plugin_fields
                            .insert(field.key.clone(), field.default_value.clone());
                    }
                    if row.config.before_launch.is_empty() && !spec.default_before_launch.is_empty()
                    {
                        row.config.before_launch =
                            spec.default_before_launch.iter().map(Into::into).collect();
                    }
                    spec.title.clone()
                } else {
                    "Plugin Task".into()
                }
            }
        };
        row.config.name = base.clone();
        let mut n = 2;
        while e.rows.iter().any(|d| d.config.name == row.config.name) {
            row.config.name = format!("{base} ({n})");
            n += 1;
        }
        e.selected = e.rows.len();
        e.rows.push(row);
    });
}

pub(crate) fn save_hvigor_task(task: &open_deveco_core::HvigorTask) {
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    let active_cfg = profiles.items[profiles.active].clone();
    let label = match &task.module {
        Some((m, _)) => format!("{m}:{}", task.name),
        None => task.name.clone(),
    };
    let mut name = label.clone();
    let mut n = 2;
    while profiles.items.iter().any(|c| c.name == name) {
        name = format!("{label} ({n})");
        n += 1;
    }
    let mut cfg = RunConfiguration {
        name,
        kind: open_deveco_core::RunConfigurationKind::HvigorTask,
        hvigor_task: label,
        product_name: active_cfg.product_name,
        build_mode: active_cfg.build_mode,
        ..Default::default()
    };
    if let Some((module, target)) = &task.module {
        cfg.module_name.clone_from(module);
        cfg.target_name.clone_from(target);
    }
    profiles.active = profiles.items.len();
    profiles.items.push(cfg);
    persist(profiles);
    state().update(|s| {
        s.status_message = StatusText::Key("hvigor.saved_config");
    });
}

pub(crate) fn add_before_launch(step: open_deveco_core::BeforeLaunchStep) {
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    let cfg = &mut profiles.items[profiles.active];
    match &step {
        open_deveco_core::BeforeLaunchStep::SyncProject => cfg.sync_before_build = true,
        open_deveco_core::BeforeLaunchStep::CleanBuild => cfg.clean_before_build = true,
        _ => {}
    }
    cfg.before_launch.push(step);
    persist(profiles);
    state().update(|s| {
        s.status_message = StatusText::Key("hvigor.added_before_launch");
    });
}

pub(crate) fn module_variants() -> Vec<(String, String, Vec<String>)> {
    state().with(|s| {
        let cur = active(s);
        let product = &cur.product_name;
        s.project
            .modules
            .iter()
            .filter_map(|m| {
                let targets = targets_for(m, product);
                if targets.is_empty() {
                    return None;
                }
                let selected = s
                    .profiles
                    .items
                    .iter()
                    .filter(|c| c.module_name == m.name && c.product_name == *product)
                    .min_by_key(|c| !std::ptr::eq(*c, cur))
                    .map(|c| c.target_name.clone())
                    .filter(|t| targets.contains(t))
                    .unwrap_or_else(|| targets[0].clone());
                Some((m.name.clone(), selected, targets))
            })
            .collect()
    })
}

pub(crate) fn set_module_target(module: &str, target: &str) {
    let mut profiles = state().with_untracked(|s| s.profiles.clone());
    let product = profiles.items[profiles.active].product_name.clone();
    let mut updated = false;
    for cfg in &mut profiles.items {
        if cfg.module_name == module && cfg.product_name == product {
            cfg.target_name = target.into();
            updated = true;
        }
    }
    if !updated {
        profiles.items[profiles.active].target_name = target.into();
    }
    persist(profiles);
}

pub(crate) fn add(copy: bool) {
    edit(|e, p| {
        let mut row = if copy {
            let mut duplicated = e.rows[e.selected].clone();
            duplicated.config.pinned = false;
            duplicated
        } else {
            let initial = defaults(p);
            initial.items[initial.active].clone().into()
        };
        let base = row.config.name.clone();
        let mut n = 2;
        while e.rows.iter().any(|d| d.config.name == row.config.name) {
            row.config.name = format!("{base} ({n})");
            n += 1;
        }
        e.selected = e.rows.len();
        e.rows.push(row);
    });
}

pub(crate) fn remove() {
    edit(|e, _| {
        if e.rows.len() > 1 {
            e.rows.remove(e.selected);
            e.selected = e.selected.min(e.rows.len() - 1);
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) enum Field {
    Module,
    Product,
    Target,
    Mode,
    Ability,
}

pub(crate) fn options(field: Field) -> Vec<String> {
    let c = draft().config;
    state().with(|s| {
        let p = &s.project;
        let module = p.modules.iter().find(|m| m.name == c.module_name);
        match field {
            Field::Module => p.modules.iter().map(|m| m.name.clone()).collect(),
            Field::Product => p
                .products
                .iter()
                .filter(|product| module.is_none_or(|m| !targets_for(m, &product.name).is_empty()))
                .map(|p| p.name.clone())
                .collect(),
            Field::Target => module
                .map(|m| targets_for(m, &c.product_name))
                .unwrap_or_default(),
            Field::Mode => p.build_modes.clone(),
            Field::Ability => module.map(|m| m.abilities.clone()).unwrap_or_default(),
        }
    })
}

pub(crate) fn set(field: Field, value: &str) {
    edit(|e, p| {
        let Some(row) = e.rows.get_mut(e.selected) else {
            return;
        };
        let c = &mut row.config;
        match field {
            Field::Module => {
                if let Some(module) = p.modules.iter().find(|m| m.name == value) {
                    select_module(c, module, p);
                }
            }
            Field::Product => choose_product(p, c, value),
            Field::Target => c.target_name = value.into(),
            Field::Mode => c.build_mode = BuildMode::from(value),
            Field::Ability => c.ability_name = value.into(),
        }
    })
}

fn variant_valid_for(
    project: &ProjectInfo,
    c: &RunConfiguration,
    relevance: KindRelevance,
) -> bool {
    if project.modules.is_empty() || (!relevance.module && !relevance.product && !relevance.target)
    {
        return true;
    }
    if relevance.product && !project.products.iter().any(|p| p.name == c.product_name) {
        return false;
    }
    let Some(module) = project.modules.iter().find(|m| m.name == c.module_name) else {
        return !relevance.module;
    };
    !relevance.target || targets_for(module, &c.product_name).contains(&c.target_name)
}

fn collect(e: &Editor, project: &ProjectInfo) -> Result<RunConfigurations, ValidationError> {
    let mut items = Vec::<RunConfiguration>::new();
    for (i, row) in e.rows.iter().enumerate() {
        let mut c = row.config.clone();
        c.name = c.name.trim().to_owned();
        if c.name.is_empty() || items.iter().any(|other| other.name == c.name) {
            return Err(ValidationError {
                row: i,
                field: ValidationField::Name,
                key: "run_config.invalid_name",
            });
        }
        let relevance = kind_relevance(c.kind);
        if !variant_valid_for(project, &c, relevance) {
            return Err(ValidationError {
                row: i,
                field: ValidationField::Variant,
                key: "run_config.invalid_variant",
            });
        }
        if relevance.multi_deploy {
            retain_deployable(project, &mut c);
        }
        if relevance.deployment
            && !c.specified_ability
            && let Some(ability) = project
                .modules
                .iter()
                .find(|m| m.name == c.module_name)
                .and_then(|m| m.abilities.first())
        {
            c.ability_name.clone_from(ability);
        }
        if install_flags_active(&c) {
            c.install_args =
                shell_words::split(&row.install_flags).map_err(|_| ValidationError {
                    row: i,
                    field: ValidationField::InstallFlags,
                    key: "run_config.invalid_install_args",
                })?;
        }
        if launch_flags_active(&c) {
            c.launch_args = shell_words::split(&row.launch_flags).map_err(|_| ValidationError {
                row: i,
                field: ValidationField::LaunchFlags,
                key: "run_config.invalid_launch_args",
            })?;
        }
        if environment_active(&c) {
            let mut keys = std::collections::HashSet::new();
            if let Some((idx, _)) = c.environment.iter().enumerate().find(|(_, (k, _))| {
                k.is_empty()
                    || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || !keys.insert(k)
            }) {
                return Err(ValidationError {
                    row: i,
                    field: ValidationField::EnvironmentKey(idx),
                    key: "run_config.invalid_environment",
                });
            }
        } else if matches!(c.target, BuildTarget::ArkUiX(_)) {
            c.environment.clone_from(&row.saved_environment);
        }
        if relevance.build_flags {
            c.extra_args = shell_words::split(&row.build_flags).map_err(|_| ValidationError {
                row: i,
                field: ValidationField::BuildFlags,
                key: "run_config.invalid_build_args",
            })?;
        }
        if relevance.debug_options && c.debugger != open_deveco_core::DebuggerType::ArkTs {
            c.lldb_port = row
                .port
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0 && row.port.bytes().all(|b| b.is_ascii_digit()))
                .ok_or(ValidationError {
                    row: i,
                    field: ValidationField::Port,
                    key: "run_config.invalid_port",
                })?;
        }
        if c.kind == open_deveco_core::RunConfigurationKind::Plugin {
            if c.plugin_type.trim().is_empty() {
                return Err(ValidationError {
                    row: i,
                    field: ValidationField::PluginType,
                    key: "run_config.invalid_plugin",
                });
            }
            let catalog = app_services().plugins.catalog();
            if let Some(spec) =
                open_deveco_core::plugin::find_run_configuration_type(&catalog, &c.plugin_type)
                && !spec.validate_fields(&c.plugin_fields).is_empty()
            {
                return Err(ValidationError {
                    row: i,
                    field: ValidationField::PluginField,
                    key: "run_config.invalid_plugin",
                });
            }
        }
        items.push(c);
    }
    validate_before_launch_references(&items)?;
    Ok(RunConfigurations {
        items,
        active: e.selected,
    })
}

fn validate_before_launch_references(items: &[RunConfiguration]) -> Result<(), ValidationError> {
    for (row, config) in items.iter().enumerate() {
        if !kind_relevance(config.kind).before_launch {
            continue;
        }
        for step in &config.before_launch {
            let open_deveco_core::BeforeLaunchStep::RunConfiguration { name } = step else {
                continue;
            };
            if *name == config.name {
                return Err(ValidationError {
                    row,
                    field: ValidationField::BeforeLaunch,
                    key: "run_config.invalid_before_launch_cycle",
                });
            }
            let Some(target) = items.iter().find(|item| item.name == *name) else {
                return Err(ValidationError {
                    row,
                    field: ValidationField::BeforeLaunch,
                    key: "run_config.invalid_before_launch_missing",
                });
            };
            if !before_launch_target_supported(target.kind) {
                return Err(ValidationError {
                    row,
                    field: ValidationField::BeforeLaunch,
                    key: "run_config.invalid_before_launch_unsupported",
                });
            }
        }
    }
    fn has_cycle(items: &[RunConfiguration], name: &str, stack: &mut Vec<String>) -> bool {
        if stack.iter().any(|entry| entry == name) {
            return true;
        }
        let Some(config) = items.iter().find(|item| item.name == name) else {
            return false;
        };
        if !kind_relevance(config.kind).before_launch {
            return false;
        }
        stack.push(name.to_owned());
        for step in &config.before_launch {
            if let open_deveco_core::BeforeLaunchStep::RunConfiguration { name: next } = step
                && has_cycle(items, next, stack)
            {
                return true;
            }
        }
        stack.pop();
        false
    }
    for (row, config) in items.iter().enumerate() {
        if kind_relevance(config.kind).before_launch
            && has_cycle(items, &config.name, &mut Vec::new())
        {
            return Err(ValidationError {
                row,
                field: ValidationField::BeforeLaunch,
                key: "run_config.invalid_before_launch_cycle",
            });
        }
    }
    Ok(())
}

pub(crate) fn changed() -> bool {
    state().with(|s| {
        s.profile_editor
            .as_ref()
            .is_some_and(|e| collect(e, &s.project).as_ref().ok() != Some(&s.profiles))
    })
}

pub(crate) fn apply(finish: bool) -> bool {
    let result = state().with(|s| {
        s.profile_editor.as_ref().map(|e| {
            let profiles = collect(e, &s.project)?;
            if let Some(index) = profiles.items.iter().position(|cfg| {
                let relevance = kind_relevance(cfg.kind);
                let backend = if relevance.build_backend {
                    cfg.build_backend.unwrap_or(s.toolchain.build_backend)
                } else {
                    s.toolchain.build_backend
                };
                relevance.sanitizers
                    && cfg.binxo
                    && !matches!(cfg.target, BuildTarget::ArkUiX(_))
                    && (cfg.kind == RunConfigurationKind::HvigorTask
                        || backend == open_deveco_core::BuildBackend::Hvigor)
                    && cfg.sanitizer != Some(open_deveco_core::Sanitizer::HardwareAddress)
            }) {
                return Err(ValidationError {
                    row: index,
                    field: ValidationField::HvigorBinxo,
                    key: "run_config.hvigor_binxo",
                });
            }
            Ok(profiles)
        })
    });
    match result {
        Some(Ok(profiles)) => {
            let unchanged = state().with_untracked(|s| s.profiles == profiles);
            if !unchanged && !persist(profiles) {
                return false;
            }
            if finish {
                close();
            } else if !unchanged {
                state().update(|s| {
                    if let Some(e) = &mut s.profile_editor {
                        for (row, saved) in e.rows.iter_mut().zip(&s.profiles.items) {
                            row.config.name.clone_from(&saved.name);
                            row.config.pinned = saved.pinned;
                            row.config.extra_args.clone_from(&saved.extra_args);
                            row.config.install_args.clone_from(&saved.install_args);
                            row.config.launch_args.clone_from(&saved.launch_args);
                            row.config.lldb_port = saved.lldb_port;
                            row.config.ability_name.clone_from(&saved.ability_name);
                            row.config.deploy_modules.clone_from(&saved.deploy_modules);
                            row.config.plugin_type.clone_from(&saved.plugin_type);
                            row.config.plugin_fields.clone_from(&saved.plugin_fields);
                            row.saved_environment.clone_from(&saved.environment);
                        }
                    }
                });
            }
            true
        }
        Some(Err(err)) => {
            edit(|e, _| {
                e.selected = err.row;
                if let Some(tab) = err.field.tab() {
                    e.tab = tab;
                }
                e.error = Some(nsh_core::t!(err.key));
                e.next_nonce += 1;
                e.issue = Some(ValidationIssue {
                    row: err.row,
                    field: err.field,
                    nonce: e.next_nonce,
                    focus_pending: true,
                });
            });
            false
        }
        None => false,
    }
}

pub(crate) fn sort_rows() {
    edit(|e, _| {
        let mut rows = e.rows.drain(..).enumerate().collect::<Vec<_>>();
        rows.sort_by_key(|(_, row)| row.config.name.to_lowercase());
        e.selected = rows
            .iter()
            .position(|(i, _)| *i == e.selected)
            .unwrap_or_default();
        e.rows = rows.into_iter().map(|(_, r)| r).collect();
    })
}

pub(crate) fn deployable_modules() -> Vec<String> {
    let c = draft().config;
    state().with(|s| {
        s.project
            .modules
            .iter()
            .filter(|m| deployable(m, &c.product_name))
            .map(|m| m.name.clone())
            .collect()
    })
}

/// Resolve the explicit selections and local shared-library graph before
/// starting any build. A module must belong to the selected product.
pub(super) fn deployment_requests(s: &IdeState) -> Result<Vec<BuildRequest>, String> {
    deployment_requests_for(s, active(s))
}

pub(super) fn deployment_requests_for<S: WorkspaceView + ?Sized>(
    s: &S,
    c: &RunConfiguration,
) -> Result<Vec<BuildRequest>, String> {
    // Clean is scheduled as an ordered Before-Launch step so it can share the
    // configuration's step list without executing twice.
    let mut base = request_for(s, c, BuildTask::Build);
    // Every HAP or HSP sent to HDC must pass the product signing checks.
    base.sign = true;
    let mut requests = vec![base.clone()];
    let mut selected = vec![c.module_name.clone()];
    if c.multi_deploy {
        selected.extend(c.deploy_modules.iter().cloned());
    }
    let mut seen = std::collections::HashSet::new();
    let mut i = 0;
    let project = s.project();
    while i < selected.len() {
        let name = selected[i].clone();
        i += 1;
        if !seen.insert(name.clone()) {
            continue;
        }
        let module = project
            .modules
            .iter()
            .find(|m| m.name == name && m.kind != ModuleKind::Har)
            .ok_or_else(|| format!("{} {name}", nsh_core::t!("run_config.invalid_variant")))?;
        let targets = targets_for(module, &c.product_name);
        if name != c.module_name {
            let target_name = targets
                .iter()
                .find(|t| *t == &c.target_name)
                .or_else(|| targets.first())
                .ok_or_else(|| format!("{} {name}", nsh_core::t!("run_config.invalid_variant")))?
                .clone();
            requests.push(BuildRequest {
                module_name: name.clone(),
                module_root: Some(module.root.clone()),
                target: Some(if module.kind == ModuleKind::Hsp {
                    BuildTarget::Hsp
                } else {
                    BuildTarget::Hap
                }),
                target_name,
                task: BuildTask::Build,
                ..base.clone()
            });
        }
        if c.auto_dependencies
            && let Some(deps) = s
                .ohpm_modules()
                .iter()
                .find(|m| m.package_dir == module.root)
        {
            for shared in project.modules.iter().filter(|m| {
                m.kind == ModuleKind::Hsp && deps.local_dependency_roots.contains(&m.root)
            }) {
                selected.push(shared.name.clone());
            }
        }
    }
    Ok(requests)
}

pub(crate) fn show_error(error: String) {
    edit(|e, _| e.error = Some(error));
}

#[cfg(test)]
pub(crate) fn seed_quality_fixture(project: ProjectInfo, profile: RunConfiguration) {
    state().update(|s| {
        s.project = project;
        s.profiles = RunConfigurations {
            items: vec![profile],
            active: 0,
        };
    });
}

#[cfg(test)]
pub(crate) fn seed_profiles_for_test(project: ProjectInfo, profiles: RunConfigurations) {
    state().update(|s| {
        s.project = project;
        s.profiles = profiles;
    });
}

#[cfg(test)]
pub(crate) fn seed_devices_for_test(devices: Vec<open_deveco_core::DeviceInfo>, selected: &str) {
    state().update(|s| {
        s.devices = devices;
        s.selected_device_id = Some(selected.to_owned());
        s.run_devices = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn SavedSelection() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .flex_col()
            .child(crate::controls::primary_button("Start", || {
                state().update(|s| {
                    let mut second = active(s).clone();
                    second.name = "second".into();
                    s.profiles.items.push(second);
                });
                open();
                // The fallback project service cannot persist a new selection.
                assert!(activate(0));
                assert!(!activate(9));
                assert!(!activate(1));
                assert!(error().is_some());
                run_config(1);
                debug_config(1);
                assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                assert!(state().with_untracked(|s| s.job.is_none()));
            }))
    }

    #[test]
    fn persistence_failure_blocks_both_launch_actions() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<SavedSelection>(),
        ))
        .unwrap();
        app.wait_for("Start")?;
        app.press("Start")
    }

    #[test]
    fn ports_are_drafts_until_apply_and_do_not_discard_other_rows() {
        let s = IdeState::default();
        let mut config = active(&s).clone();
        config.debugger = open_deveco_core::DebuggerType::Native;
        let mut editor = Editor::new(vec![config.clone().into()], 0);
        for port in ["", "0", "1x", "-1", "65536"] {
            editor.rows[0].port = port.into();
            assert_eq!(
                collect(&editor, &s.project).unwrap_err(),
                ValidationError {
                    row: 0,
                    field: ValidationField::Port,
                    key: "run_config.invalid_port",
                }
            );
            assert_eq!(editor.rows[0].config.lldb_port, config.lldb_port);
        }
        editor.rows[0].port = "65535".into();
        assert_eq!(
            collect(&editor, &s.project).unwrap().items[0].lldb_port,
            65535
        );
    }

    #[test]
    fn removing_before_launch_steps_restores_legacy_switch_state() {
        use open_deveco_core::BeforeLaunchStep;
        let mut draft = Draft::from(RunConfiguration {
            name: "entry".into(),
            ..Default::default()
        });
        draft.push_before_launch_step(BeforeLaunchStep::CleanBuild);
        assert!(draft.config.clean_before_build);
        assert!(!draft.config.sync_before_build);
        draft.push_before_launch_step(BeforeLaunchStep::CleanBuild);
        draft.push_before_launch_step(BeforeLaunchStep::SyncProject);
        assert_eq!(draft.config.before_launch.len(), 3);

        assert!(draft.remove_before_launch_step(0));
        assert!(
            draft.config.clean_before_build,
            "duplicate clean keeps switch"
        );
        assert!(draft.config.sync_before_build);
        assert!(draft.remove_before_launch_step(0));
        assert!(!draft.config.clean_before_build, "last clean restores off");
        assert!(draft.config.sync_before_build);
        assert!(draft.remove_before_launch_step(0));
        assert!(!draft.config.sync_before_build, "last sync restores off");
        assert!(!draft.remove_before_launch_step(0));

        assert!(!draft.config.sync_before_build);
        assert!(!draft.config.clean_before_build);
        assert!(draft.config.before_launch.is_empty());
        assert!(super::super::build::before_launch_steps(&draft.config).is_empty());
    }

    #[test]
    fn removing_steps_preserves_manually_enabled_legacy_switches() {
        use open_deveco_core::BeforeLaunchStep;
        let mut draft = Draft::from(RunConfiguration {
            name: "entry".into(),
            sync_before_build: true,
            clean_before_build: true,
            ..Default::default()
        });
        draft.push_before_launch_step(BeforeLaunchStep::SyncProject);
        draft.push_before_launch_step(BeforeLaunchStep::CleanBuild);
        draft.push_before_launch_step(BeforeLaunchStep::SyncProject);
        assert!(draft.remove_before_launch_step(0));
        assert!(draft.config.sync_before_build);
        assert!(draft.remove_before_launch_step(0));
        assert!(draft.config.clean_before_build);
        assert!(draft.remove_before_launch_step(0));
        assert!(
            draft.config.sync_before_build,
            "manual sync switch restored"
        );
        assert!(draft.config.clean_before_build, "manual clean switch kept");

        assert_eq!(
            super::super::build::before_launch_steps(&draft.config),
            vec![BeforeLaunchStep::SyncProject, BeforeLaunchStep::CleanBuild]
        );
    }

    #[test]
    fn manual_switch_toggles_define_step_removal_result() {
        use open_deveco_core::BeforeLaunchStep;
        let mut draft = Draft::from(RunConfiguration {
            name: "entry".into(),
            ..Default::default()
        });
        draft.set_sync_before_build(true);
        draft.push_before_launch_step(BeforeLaunchStep::SyncProject);
        assert!(draft.remove_before_launch_step(0));
        assert!(draft.config.sync_before_build);

        draft.set_sync_before_build(false);
        draft.push_before_launch_step(BeforeLaunchStep::SyncProject);
        assert!(draft.remove_before_launch_step(0));
        assert!(!draft.config.sync_before_build);
    }

    #[test]
    fn saved_mirrored_switch_does_not_survive_removal_of_its_step() {
        use open_deveco_core::BeforeLaunchStep;
        let mut draft = Draft::from(RunConfiguration {
            name: "entry".into(),
            clean_before_build: true,
            before_launch: vec![BeforeLaunchStep::CleanBuild],
            ..Default::default()
        });
        assert!(draft.remove_before_launch_step(0));
        assert!(!draft.config.clean_before_build);
        assert!(super::super::build::before_launch_steps(&draft.config).is_empty());
    }

    #[test]
    fn configuration_picker_lists_other_configs_and_applies_only_confirmed_targets() {
        let cfg = |name: &str| RunConfiguration {
            name: name.into(),
            ..Default::default()
        };
        let mut rows: Vec<Draft> = vec![
            cfg("entry").into(),
            cfg("Attach").into(),
            cfg("Task").into(),
        ];
        rows[1]
            .config
            .before_launch
            .push(open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "entry".into(),
            });
        assert_eq!(
            configuration_targets_in(&rows, 1)
                .into_iter()
                .map(|target| target.name)
                .collect::<Vec<_>>(),
            ["entry", "Task"]
        );

        let add = configuration_picker_state(&rows, 1, None).expect("add picker");
        assert_eq!(add.selected, "");
        assert!(!apply_configuration_picker_target(&mut rows[1], &add, ""));
        assert_eq!(rows[1].config.before_launch.len(), 1);
        assert!(apply_configuration_picker_target(
            &mut rows[1],
            &add,
            "Task"
        ));
        assert_eq!(
            rows[1].config.before_launch.last(),
            Some(&open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Task".into()
            })
        );

        let edit = configuration_picker_state(&rows, 1, Some(0)).expect("edit picker");
        assert_eq!(edit.selected, "entry");
        assert!(apply_configuration_picker_target(
            &mut rows[1],
            &edit,
            "Task"
        ));
        assert_eq!(
            rows[1].config.before_launch.first(),
            Some(&open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Task".into()
            })
        );
        assert!(
            configuration_targets_in(&rows, 1)
                .iter()
                .any(|target| target.name == "entry")
        );
        assert!(configuration_picker_state(&rows, 1, Some(9)).is_none());

        rows[2].config.name = "Task Renamed".into();
        assert_eq!(
            configuration_targets_in(&rows, 1)
                .into_iter()
                .map(|target| target.name)
                .collect::<Vec<_>>(),
            ["entry", "Task Renamed"]
        );
        let edit = configuration_picker_state(&rows, 1, Some(0)).expect("edit picker");
        assert_eq!(edit.selected, "");
        assert!(apply_configuration_picker_target(
            &mut rows[1],
            &edit,
            "Task Renamed"
        ));
        assert_eq!(
            rows[1].config.before_launch.first(),
            Some(&open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Task Renamed".into()
            })
        );
    }

    #[test]
    fn switching_products_preserves_only_available_deployment_modules() {
        let mut project = IdeState::default().project;
        project.products = ["free", "paid"]
            .into_iter()
            .map(|name| open_deveco_core::ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect();
        let module = |name: &str, kind, products: &[&str]| ModuleInfo {
            name: name.into(),
            kind,
            root: name.into(),
            targets: vec![open_deveco_core::ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: products.iter().map(|s| s.to_string()).collect(),
            }],
            abilities: vec![],
            device_types: vec![],
        };
        project.modules = vec![
            module("entry", ModuleKind::Entry, &["free", "paid"]),
            module("shared", ModuleKind::Hsp, &["free", "paid"]),
            module("only_free", ModuleKind::Feature, &["free"]),
            module("archive", ModuleKind::Har, &["paid"]),
        ];
        let mut profile = defaults(&project).items.remove(0);
        profile.deploy_modules = ["only_free", "archive", "deleted", "shared"]
            .map(String::from)
            .into();
        choose_product(&project, &mut profile, "paid");
        assert_eq!(profile.product_name, "paid");
        assert_eq!(profile.deploy_modules, ["shared"]);
        choose_product(&project, &mut profile, "free");
        assert_eq!(profile.deploy_modules, ["shared"]);
    }

    #[test]
    fn switching_build_backends_preserves_options_without_sending_incompatible_flags() {
        use open_deveco_core::{BuildBackend, Sanitizer};
        let mut s = IdeState::default();
        s.toolchain.build_backend = BuildBackend::Hvigor;
        let profile = &mut s.profiles.items[0];
        profile.target = BuildTarget::Hap;
        profile.build_backend = None;
        profile.debug_line = true;
        profile.sanitizer = Some(Sanitizer::Address);
        profile.binxo = true;
        profile.black_coverage = true;
        let hvigor = request(&s, BuildTask::Build);
        assert!(hvigor.debug_line);
        assert!(
            hvigor.binxo && hvigor.black_coverage && hvigor.sanitizer == Some(Sanitizer::Address)
        );
        s.profiles.items[0].build_backend = Some(BuildBackend::Arkdown);
        let arkdown = request(&s, BuildTask::Build);
        assert!(!arkdown.debug_line);
        assert!(arkdown.binxo && arkdown.black_coverage);
        assert_eq!(arkdown.sanitizer, Some(Sanitizer::Address));
        assert!(s.profiles.items[0].debug_line);
    }

    #[test]
    fn build_requests_capture_applied_memory_limits() {
        let mut s = IdeState::default();
        s.preferences.developer_tools.memory.hvigor_xmx_mb = 2560;
        s.preferences.developer_tools.memory.daemon_xmx_mb = 4096;
        let memory = request(&s, BuildTask::Build).memory;
        assert_eq!(memory.hvigor_xmx_mb, 2560);
        assert_eq!(memory.daemon_xmx_mb, 4096);
    }

    #[test]
    fn hvigor_configs_exclude_ordinary_application_profiles() {
        let s = IdeState {
            profiles: RunConfigurations {
                items: vec![
                    RunConfiguration {
                        name: "entry".into(),
                        ..Default::default()
                    },
                    RunConfiguration {
                        name: "Build Atlas".into(),
                        kind: open_deveco_core::RunConfigurationKind::HvigorTask,
                        hvigor_task: "entry:assembleHap".into(),
                        ..Default::default()
                    },
                    RunConfiguration {
                        name: "second".into(),
                        ..Default::default()
                    },
                ],
                active: 0,
            },
            ..Default::default()
        };
        let configs = hvigor_configs_of(&s);
        assert_eq!(
            configs,
            vec![HvigorConfig {
                index: 1,
                name: "Build Atlas".into(),
                task: "entry:assembleHap".into(),
            }]
        );
    }

    #[test]
    fn selecting_a_signing_product_keeps_the_build_target_and_launch_bundle_in_sync() {
        let mut s = IdeState::default();
        s.project.products = ["default", "pro", "other"]
            .into_iter()
            .map(|name| open_deveco_core::ProductInfo {
                name: name.into(),
                ..Default::default()
            })
            .collect();
        s.project.bundle_name = Some("org.example.app".into());
        s.project.products[1].compile_sdk_version = Some("6.0.0(20)".into());
        s.project.products[1].bundle_name = Some("org.example.fromprofile".into());
        assert_eq!(
            crate::store::missing_sdk_version_for_project(&s.project, "pro", &[]).as_deref(),
            Some("6.0.0(20)")
        );
        assert_eq!(
            crate::store::missing_sdk_version_for_project(&s.project, "default", &[]),
            None
        );
        s.project.modules.push(ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "entry".into(),
            targets: [("default", "default"), ("lite", "pro")]
                .into_iter()
                .map(|(name, p)| open_deveco_core::ModuleTargetInfo {
                    name: name.into(),
                    apply_to_products: vec![p.into()],
                })
                .collect(),
            abilities: vec![],
            device_types: vec![],
        });
        s.profiles = defaults(&s.project);
        s.signing_products.push(open_deveco_core::ProductSigning {
            name: "pro".into(),
            bundle: "org.example.pro".into(),
            sign_on_build: true,
            ..Default::default()
        });
        assert!(!request(&s, BuildTask::Build).sign);
        assert!(deployment_requests(&s).unwrap()[0].sign);
        assert_eq!(active_bundle(&s), "org.example.app");
        choose_product(&s.project, &mut s.profiles.items[0], "pro");
        let req = request(&s, BuildTask::Build);
        assert_eq!(req.product_name, "pro");
        assert_eq!(req.target_name, "lite");
        assert!(req.sign);
        assert_eq!(active_bundle(&s), "org.example.pro");
        s.signing_products.clear();
        assert_eq!(active_bundle(&s), "org.example.fromprofile");
        choose_product(&s.project, &mut s.profiles.items[0], "other");
        assert_eq!(active(&s).product_name, "pro");
    }

    #[test]
    fn switching_to_launch_only_skips_hidden_install_flags_and_preserves_draft_and_saved_args() {
        let project = IdeState::default().project;
        let saved = RunConfiguration {
            deployment: Deployment::InstallAndLaunch,
            install_args: vec!["-g".into()],
            launch_args: vec!["--ps".into(), "key".into(), "val".into()],
            ..Default::default()
        };
        let mut editor = Editor::new(vec![saved.into()], 0);
        editor.rows[0].install_flags = "-g 'unclosed".into();
        assert_eq!(
            collect(&editor, &project).unwrap_err(),
            ValidationError {
                row: 0,
                field: ValidationField::InstallFlags,
                key: "run_config.invalid_install_args",
            }
        );

        editor.rows[0].config.deployment = Deployment::LaunchOnly;
        editor.rows[0].config.specified_ability = true;
        editor.rows[0].launch_flags = "--ps env prod".into();
        let collected = collect(&editor, &project).expect("launch-only skips hidden install flags");
        assert_eq!(collected.items[0].deployment, Deployment::LaunchOnly);
        assert_eq!(collected.items[0].install_args, vec!["-g"]);
        assert_eq!(collected.items[0].launch_args, vec!["--ps", "env", "prod"]);
        assert_eq!(editor.rows[0].install_flags, "-g 'unclosed");
    }

    #[test]
    fn switching_to_install_only_skips_hidden_launch_flags_and_preserves_draft_and_saved_args() {
        let project = IdeState::default().project;
        let saved = RunConfiguration {
            deployment: Deployment::InstallAndLaunch,
            install_args: vec!["-g".into()],
            launch_args: vec!["--ps".into(), "key".into(), "val".into()],
            ..Default::default()
        };
        let mut editor = Editor::new(vec![saved.into()], 0);
        editor.rows[0].launch_flags = "--ps 'unclosed".into();
        assert_eq!(
            collect(&editor, &project).unwrap_err(),
            ValidationError {
                row: 0,
                field: ValidationField::LaunchFlags,
                key: "run_config.invalid_launch_args",
            }
        );

        editor.rows[0].config.deployment = Deployment::InstallOnly;
        editor.rows[0].config.specified_ability = false;
        editor.rows[0].install_flags = "-u 100".into();
        let collected = collect(&editor, &project).expect("install-only skips hidden launch flags");
        assert_eq!(collected.items[0].deployment, Deployment::InstallOnly);
        assert_eq!(collected.items[0].install_args, vec!["-u", "100"]);
        assert_eq!(collected.items[0].launch_args, vec!["--ps", "key", "val"]);
        assert_eq!(editor.rows[0].launch_flags, "--ps 'unclosed");
    }

    #[test]
    fn switching_target_away_from_hap_skips_hidden_install_launch_and_environment() {
        let project = IdeState::default().project;
        let saved = RunConfiguration {
            target: BuildTarget::Hap,
            install_args: vec!["-g".into()],
            launch_args: vec!["-R".into()],
            environment: vec![("GOOD_KEY".into(), "1".into())],
            ..Default::default()
        };
        let mut editor = Editor::new(vec![saved.into()], 0);
        editor.rows[0].install_flags = "'bad-install".into();
        editor.rows[0].launch_flags = "'bad-launch".into();
        editor.rows[0].config.environment = vec![("bad key".into(), "2".into())];
        editor.rows[0].config.target = BuildTarget::Har;

        assert_eq!(
            collect(&editor, &project).unwrap_err(),
            ValidationError {
                row: 0,
                field: ValidationField::EnvironmentKey(0),
                key: "run_config.invalid_environment",
            }
        );

        editor.rows[0].config.target =
            BuildTarget::ArkUiX(open_deveco_core::arkui_x::ArkUiXTarget::AndroidApk);
        let collected = collect(&editor, &project).expect("arkui-x skips hidden hap/native fields");
        assert_eq!(collected.items[0].install_args, vec!["-g"]);
        assert_eq!(collected.items[0].launch_args, vec!["-R"]);
        assert_eq!(
            collected.items[0].environment,
            vec![("GOOD_KEY".into(), "1".into())]
        );
        assert_eq!(editor.rows[0].install_flags, "'bad-install");
        assert_eq!(editor.rows[0].launch_flags, "'bad-launch");
    }

    fn kind_test_project() -> ProjectInfo {
        let module = |name: &str, kind: ModuleKind| ModuleInfo {
            name: name.into(),
            kind,
            root: format!("demo/{name}").into(),
            targets: vec![open_deveco_core::ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: vec!["default".into()],
            }],
            abilities: vec!["EntryAbility".into()],
            device_types: vec!["phone".into()],
        };
        ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: "demo".into(),
            bundle_name: Some("com.example.demo".into()),
            modules: vec![
                module("entry", ModuleKind::Entry),
                module("feature", ModuleKind::Feature),
            ],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                bundle_name: Some("com.example.demo".into()),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }

    #[test]
    fn kind_switches_skip_hidden_validation_and_preserve_application_fields() {
        use open_deveco_core::{BuildMode, DebuggerType, Sanitizer};
        let project = kind_test_project();
        let saved = RunConfiguration {
            name: "entry".into(),
            kind: RunConfigurationKind::App,
            module_name: "entry".into(),
            product_name: "default".into(),
            target_name: "default".into(),
            build_mode: BuildMode::Debug,
            target: BuildTarget::Hap,
            sign: true,
            extra_args: vec!["--custom".into()],
            environment: vec![("APP_ENV".into(), "1".into())],
            deployment: Deployment::InstallAndLaunch,
            auto_webview: true,
            multi_deploy: true,
            deploy_modules: vec!["feature".into()],
            install_args: vec!["-g".into()],
            launch_args: vec!["--ps".into(), "env".into(), "prod".into()],
            specified_ability: true,
            ability_name: "EntryAbility".into(),
            debugger: DebuggerType::Native,
            lldb_port: 4321,
            sanitizer: Some(Sanitizer::Address),
            black_coverage: true,
            before_launch: vec![open_deveco_core::BeforeLaunchStep::SyncProject],
            sync_before_build: true,
            activate_output: true,
            show_before_launch: true,
            allow_multiple: true,
            ..Default::default()
        };
        let mut editor = Editor::new(vec![saved.clone().into()], 0);

        // Attach hides install, launch and build options; hidden invalid draft
        // strings do not block applying, and application values stay intact.
        editor.rows[0].config.kind = RunConfigurationKind::Attach;
        editor.rows[0].install_flags = "'bad-install".into();
        editor.rows[0].launch_flags = "'bad-launch".into();
        editor.rows[0].build_flags = "'bad-build".into();
        editor.rows[0].config.environment = vec![("APP_ENV".into(), "custom".into())];
        editor.rows[0].config.before_launch =
            vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Ghost".into(),
            }];
        let attach = collect(&editor, &project)
            .expect("attach skips hidden application fields")
            .items
            .remove(0);
        assert_eq!(attach.kind, RunConfigurationKind::Attach);
        assert!(attach.sign);
        assert_eq!(attach.install_args, saved.install_args);
        assert_eq!(attach.launch_args, saved.launch_args);
        assert_eq!(attach.extra_args, saved.extra_args);
        assert_eq!(
            attach.environment,
            vec![("APP_ENV".into(), "custom".into())]
        );
        assert_eq!(attach.ability_name, "EntryAbility");
        assert_eq!(attach.deploy_modules, vec!["feature"]);
        assert_eq!(
            attach.before_launch,
            vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Ghost".into(),
            }]
        );
        assert_eq!(attach.lldb_port, 4321);
        assert_eq!(attach.debugger, DebuggerType::Native);
        assert!(attach.auto_webview);

        // Compound owns only its target list, so variant, flags, port,
        // environment and before-launch validation are skipped while values
        // are preserved.
        editor.rows[0].config.kind = RunConfigurationKind::Compound;
        editor.rows[0].config.module_name = "missing".into();
        editor.rows[0].config.product_name = "missing".into();
        editor.rows[0].config.target_name = "missing".into();
        editor.rows[0].port = "not-a-port".into();
        editor.rows[0].config.environment = vec![("bad key".into(), "x".into())];
        let compound = collect(&editor, &project)
            .expect("compound skips application validation")
            .items
            .remove(0);
        assert_eq!(compound.module_name, "missing");
        assert_eq!(compound.product_name, "missing");
        assert_eq!(compound.target_name, "missing");
        assert_eq!(compound.lldb_port, 4321);
        assert_eq!(compound.environment, vec![("bad key".into(), "x".into())]);
        assert!(compound.sign);
        assert_eq!(compound.install_args, saved.install_args);
        assert_eq!(compound.extra_args, saved.extra_args);
        assert_eq!(compound.deploy_modules, saved.deploy_modules);
        assert_eq!(compound.before_launch.len(), 1);

        // Hvigor Task validates and parses its build flags, environment and
        // before-launch references, but skips launch/install flags, port and
        // sign.
        editor.rows[0].config.kind = RunConfigurationKind::HvigorTask;
        editor.rows[0].config.before_launch = saved.before_launch.clone();
        editor.rows[0].config.module_name = "entry".into();
        editor.rows[0].config.product_name = "default".into();
        editor.rows[0].config.target_name = "default".into();
        editor.rows[0].config.environment = vec![("TASK_ENV".into(), "1".into())];
        editor.rows[0].build_flags = "--task-flag".into();
        editor.rows[0].install_flags = "'bad-install".into();
        editor.rows[0].launch_flags = "'bad-launch".into();
        let task = collect(&editor, &project)
            .expect("hvigor task skips hidden application validation")
            .items
            .remove(0);
        assert_eq!(task.extra_args, vec!["--task-flag"]);
        assert_eq!(task.environment, vec![("TASK_ENV".into(), "1".into())]);
        assert_eq!(task.install_args, saved.install_args);
        assert_eq!(task.launch_args, saved.launch_args);
        assert_eq!(task.lldb_port, 4321);
        assert!(task.sign);

        // Plugin configurations keep plugin fields and build flags while
        // skipping application install/launch and debugger validation.
        editor.rows[0].config.kind = RunConfigurationKind::Plugin;
        editor.rows[0].config.plugin_type = "demo.missing".into();
        editor.rows[0].config.environment = vec![("PLUGIN_ENV".into(), "1".into())];
        editor.rows[0].build_flags = "--plugin-flag".into();
        editor.rows[0].install_flags = "'bad-install".into();
        editor.rows[0].launch_flags = "'bad-launch".into();
        editor.rows[0].port = "not-a-port".into();
        let plugin = collect(&editor, &project)
            .expect("plugin skips hidden application validation")
            .items
            .remove(0);
        assert_eq!(plugin.extra_args, vec!["--plugin-flag"]);
        assert_eq!(plugin.environment, vec![("PLUGIN_ENV".into(), "1".into())]);
        assert_eq!(plugin.install_args, saved.install_args);
        assert_eq!(plugin.launch_args, saved.launch_args);
        assert_eq!(plugin.lldb_port, 4321);
        assert!(plugin.sign);

        // Tests use module/product/filter only; target and build fields stay
        // untouched for a later switch back to an application kind.
        editor.rows[0].config.kind = RunConfigurationKind::LocalTest;
        editor.rows[0].config.target_name = "missing".into();
        editor.rows[0].config.environment = vec![("bad key".into(), "x".into())];
        editor.rows[0].build_flags = "'bad-build".into();
        editor.rows[0].port = "not-a-port".into();
        let test = collect(&editor, &project)
            .expect("test skips hidden target and build validation")
            .items
            .remove(0);
        assert_eq!(test.target_name, "missing");
        assert_eq!(test.extra_args, saved.extra_args);
        assert_eq!(test.lldb_port, 4321);
        assert_eq!(test.environment, vec![("bad key".into(), "x".into())]);

        // Returning to App restores application validation and keeps values.
        editor.rows[0].config.kind = RunConfigurationKind::App;
        editor.rows[0].config.target_name = "default".into();
        editor.rows[0].config.environment = vec![("APP_ENV".into(), "custom".into())];
        editor.rows[0].port = "4321".into();
        editor.rows[0].install_flags = "'bad-install".into();
        editor.rows[0].launch_flags = "'bad-launch".into();
        editor.rows[0].build_flags = "'bad-build".into();
        assert_eq!(
            collect(&editor, &project).unwrap_err().field,
            ValidationField::InstallFlags
        );
        editor.rows[0].install_flags = "-u 100".into();
        editor.rows[0].launch_flags = "--ps a b".into();
        editor.rows[0].config.environment = vec![("bad key".into(), "1".into())];
        assert_eq!(
            collect(&editor, &project).unwrap_err().field,
            ValidationField::EnvironmentKey(0)
        );
        editor.rows[0].config.environment = vec![("APP_ENV".into(), "custom".into())];
        editor.rows[0].build_flags = "--app2".into();
        let app = collect(&editor, &project)
            .expect("app validates its own fields again")
            .items
            .remove(0);
        assert_eq!(app.kind, RunConfigurationKind::App);
        assert_eq!(app.install_args, vec!["-u", "100"]);
        assert_eq!(app.launch_args, vec!["--ps", "a", "b"]);
        assert_eq!(app.extra_args, vec!["--app2"]);
        assert_eq!(app.environment, vec![("APP_ENV".into(), "custom".into())]);
        assert!(app.sign);
        assert_eq!(app.ability_name, "EntryAbility");
        assert_eq!(app.deploy_modules, vec!["feature"]);
        assert_eq!(app.lldb_port, 4321);
        assert_eq!(app.before_launch, saved.before_launch);
    }

    #[test]
    fn kind_requests_ignore_hidden_application_fields_and_tabs_match_kinds() {
        use open_deveco_core::{BuildBackend, DebuggerType, Sanitizer};
        let mut s = IdeState {
            project: kind_test_project(),
            ..Default::default()
        };
        s.toolchain.build_backend = BuildBackend::Hvigor;
        s.preferences.developer_tools.hvigor.offline = false;
        s.preferences.developer_tools.hvigor.log_level = None;
        let app = RunConfiguration {
            name: "app".into(),
            kind: RunConfigurationKind::App,
            module_name: "entry".into(),
            product_name: "default".into(),
            target_name: "default".into(),
            sign: true,
            build_backend: None,
            extra_args: vec!["--custom".into()],
            environment: vec![("APP_ENV".into(), "1".into())],
            debug_line: true,
            sanitizer: Some(Sanitizer::Address),
            black_coverage: true,
            debugger: DebuggerType::Native,
            ..Default::default()
        };
        let app_req = request_for(&s, &app, BuildTask::Build);
        assert!(app_req.sign);
        assert_eq!(app_req.toolchain.build_backend, BuildBackend::Hvigor);
        assert_eq!(app_req.extra_args, vec!["--custom"]);
        assert_eq!(app_req.environment, vec![("APP_ENV".into(), "1".into())]);
        assert_eq!(app_req.sanitizer, Some(Sanitizer::Address));
        assert!(app_req.black_coverage);
        assert!(app_req.debug_line);

        let for_kind = |kind: RunConfigurationKind| RunConfiguration {
            kind,
            build_backend: Some(BuildBackend::Arkdown),
            ..app.clone()
        };

        let hvigor = request_for(
            &s,
            &for_kind(RunConfigurationKind::HvigorTask),
            BuildTask::Build,
        );
        assert!(!hvigor.sign);
        assert_eq!(hvigor.toolchain.build_backend, BuildBackend::Hvigor);
        assert_eq!(hvigor.extra_args, vec!["--custom"]);
        assert_eq!(hvigor.environment, vec![("APP_ENV".into(), "1".into())]);
        assert_eq!(hvigor.sanitizer, Some(Sanitizer::Address));
        assert!(hvigor.black_coverage);
        assert!(!hvigor.debug_line);

        let plugin = request_for(
            &s,
            &for_kind(RunConfigurationKind::Plugin),
            BuildTask::Build,
        );
        assert!(!plugin.sign);
        assert_eq!(plugin.toolchain.build_backend, BuildBackend::Hvigor);
        assert_eq!(plugin.extra_args, vec!["--custom"]);
        assert_eq!(plugin.environment, vec![("APP_ENV".into(), "1".into())]);
        assert_eq!(plugin.sanitizer, None);
        assert!(!plugin.black_coverage);
        assert!(!plugin.debug_line);

        for kind in [
            RunConfigurationKind::Attach,
            RunConfigurationKind::Compound,
            RunConfigurationKind::LocalTest,
            RunConfigurationKind::OhosTest,
        ] {
            let req = request_for(&s, &for_kind(kind), BuildTask::Build);
            assert!(!req.sign, "{kind:?}");
            assert_eq!(
                req.toolchain.build_backend,
                BuildBackend::Hvigor,
                "{kind:?}"
            );
            assert!(req.extra_args.is_empty(), "{kind:?}");
            assert!(req.environment.is_empty(), "{kind:?}");
            assert_eq!(req.sanitizer, None, "{kind:?}");
            assert!(!req.black_coverage, "{kind:?}");
            assert!(!req.debug_line, "{kind:?}");
        }

        assert!(tab_available(RunConfigurationKind::App, 1));
        assert!(tab_available(RunConfigurationKind::App, 2));
        assert!(tab_available(RunConfigurationKind::App, 3));
        assert!(tab_available(RunConfigurationKind::Attach, 1));
        assert!(!tab_available(RunConfigurationKind::Attach, 2));
        assert!(!tab_available(RunConfigurationKind::Attach, 3));
        assert!(!tab_available(RunConfigurationKind::Compound, 1));
        assert!(!tab_available(RunConfigurationKind::Compound, 2));
        assert!(!tab_available(RunConfigurationKind::Compound, 3));
        assert!(!tab_available(RunConfigurationKind::HvigorTask, 1));
        assert!(!tab_available(RunConfigurationKind::HvigorTask, 2));
        assert!(tab_available(RunConfigurationKind::HvigorTask, 3));
        assert!(!tab_available(RunConfigurationKind::Plugin, 1));
        assert!(!tab_available(RunConfigurationKind::Plugin, 2));
        assert!(!tab_available(RunConfigurationKind::Plugin, 3));
        assert!(tab_available(RunConfigurationKind::LocalTest, 1));
        assert!(!tab_available(RunConfigurationKind::LocalTest, 2));
        assert!(!tab_available(RunConfigurationKind::LocalTest, 3));
    }

    #[test]
    fn active_validation_errors_report_exact_field_and_tab() {
        let project = IdeState::default().project;
        let mut editor = Editor::new(vec![RunConfiguration::default().into()], 0);

        editor.rows[0].build_flags = "'unclosed".into();
        let build_err = collect(&editor, &project).unwrap_err();
        assert_eq!(build_err.field, ValidationField::BuildFlags);
        assert_eq!(build_err.field.tab(), Some(0));
        assert_eq!(build_err.key, "run_config.invalid_build_args");

        editor.rows[0].build_flags.clear();
        editor.rows[0].config.environment =
            vec![("VALID".into(), "1".into()), ("".into(), "2".into())];
        let env_err = collect(&editor, &project).unwrap_err();
        assert_eq!(env_err.field, ValidationField::EnvironmentKey(1));
        assert_eq!(env_err.field.tab(), Some(0));
    }

    #[test]
    fn debug_config_blocks_arkui_x_rows_without_changing_active_config_or_failing_session()
    -> Result<(), String> {
        use open_deveco_core::arkui_x::ArkUiXTarget;

        #[component]
        fn ArkUiXDebugGuard() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            view()
                .flex_col()
                .child(crate::controls::primary_button("Verify Guard", || {
                    let project = ProjectInfo {
                        arkui_x: Some(open_deveco_core::ArkUiXInfo {
                            bridge: Some("/cross/.arkui-x".into()),
                            config: None,
                            android: Some("/cross/.arkui-x/android".into()),
                            ios: Some("/cross/.arkui-x/ios".into()),
                        }),
                        name: "cross".into(),
                        root: "/cross".into(),
                        bundle_name: Some("com.example.cross".into()),
                        modules: vec![ModuleInfo {
                            name: "entry".into(),
                            kind: ModuleKind::Entry,
                            root: "/cross/entry".into(),
                            targets: Vec::new(),
                            abilities: vec!["EntryAbility".into()],
                            device_types: Vec::new(),
                        }],
                        products: Vec::new(),
                        build_modes: Vec::new(),
                    };
                    seed_profiles_for_test(
                        project,
                        RunConfigurations {
                            items: vec![
                                RunConfiguration {
                                    name: "HarmonyApp".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::Hap,
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "CrossAndroid".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "CrossIos".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
                                    ..Default::default()
                                },
                            ],
                            active: 0,
                        },
                    );
                    assert!(can_debug_config(0));
                    assert!(!can_debug_config(1));
                    assert!(!can_debug_config(2));
                    assert!(!can_debug_config(9));
                    assert!(super::super::arkui_x::allows_debug());
                    assert_eq!(
                        super::super::arkui_x::debug_disabled_reason(BuildTarget::Hap),
                        None
                    );
                    assert_eq!(
                        super::super::arkui_x::debug_disabled_reason(BuildTarget::ArkUiX(
                            ArkUiXTarget::AndroidApk
                        )),
                        Some("cross.run_only")
                    );

                    debug_config(1);
                    debug_config(2);

                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert!(state().with_untracked(|s| s.job.is_none()));
                    assert!(super::super::run_output::tabs().is_empty());
                    assert!(super::super::debug_sessions::tabs().is_empty());
                    assert!(error().is_none());
                }))
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ArkUiXDebugGuard>(),
        ))
        .unwrap();
        app.wait_for("Verify Guard")?;
        app.press("Verify Guard")
    }

    #[test]
    fn run_config_blocks_build_only_arkui_x_rows_without_changing_active_config_or_failing_session()
    -> Result<(), String> {
        use open_deveco_core::arkui_x::ArkUiXTarget;

        #[component]
        fn ArkUiXRunGuard() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            view()
                .flex_col()
                .child(crate::controls::primary_button("Verify Run Guard", || {
                    let root = std::env::temp_dir().join("open-deveco-test-cross-run");
                    let project = ProjectInfo {
                        arkui_x: Some(open_deveco_core::ArkUiXInfo {
                            bridge: Some(root.join(".arkui-x")),
                            config: None,
                            android: Some(root.join(".arkui-x/android")),
                            ios: Some(root.join(".arkui-x/ios")),
                        }),
                        name: "cross-run".into(),
                        root: root.clone(),
                        bundle_name: Some("com.example.cross".into()),
                        modules: vec![ModuleInfo {
                            name: "entry".into(),
                            kind: ModuleKind::Entry,
                            root: root.join("entry"),
                            targets: Vec::new(),
                            abilities: vec!["EntryAbility".into()],
                            device_types: Vec::new(),
                        }],
                        products: Vec::new(),
                        build_modes: Vec::new(),
                    };
                    seed_profiles_for_test(
                        project,
                        RunConfigurations {
                            items: vec![
                                RunConfiguration {
                                    name: "HarmonyApp".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::Hap,
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "CrossApk".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "CrossAab".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "CrossFramework".into(),
                                    module_name: "entry".into(),
                                    target: BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
                                    ..Default::default()
                                },
                            ],
                            active: 0,
                        },
                    );
                    assert!(can_run_config(0));
                    assert!(can_run_config(1));
                    assert!(!can_run_config(2));
                    assert!(!can_run_config(3));
                    assert!(!can_run_config(9));
                    assert!(super::super::arkui_x::allows_run());
                    assert_eq!(
                        super::super::arkui_x::run_disabled_reason(BuildTarget::Hap),
                        None
                    );
                    assert_eq!(
                        super::super::arkui_x::run_disabled_reason(BuildTarget::ArkUiX(
                            ArkUiXTarget::AndroidApk
                        )),
                        None
                    );
                    assert_eq!(
                        super::super::arkui_x::run_disabled_reason(BuildTarget::ArkUiX(
                            ArkUiXTarget::AndroidAab
                        )),
                        Some("cross.build_only")
                    );
                    assert_eq!(
                        super::super::arkui_x::run_disabled_reason(BuildTarget::ArkUiX(
                            ArkUiXTarget::IosFramework
                        )),
                        Some("cross.build_only")
                    );

                    run_config(2);
                    run_config(3);

                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert!(state().with_untracked(|s| s.job.is_none()));
                    assert!(super::super::run_output::tabs().is_empty());
                    assert!(super::super::debug_sessions::tabs().is_empty());
                    assert!(error().is_none());

                    choose(2);
                    assert!(!super::super::arkui_x::allows_run());
                    choose(1);
                    assert!(super::super::arkui_x::allows_run());
                }))
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ArkUiXRunGuard>(),
        ))
        .unwrap();
        app.wait_for("Verify Run Guard")?;
        app.press("Verify Run Guard")
    }

    #[test]
    fn active_config_edit_and_delete_fallback_respect_empty_last_busy_and_cancel()
    -> Result<(), String> {
        #[component]
        fn ActiveConfigActionsGuard() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            view().flex_col().child(crate::controls::primary_button(
                "Verify Active Actions",
                || {
                    let root = std::env::temp_dir().join("open-deveco-test-active-actions");
                    let project = ProjectInfo {
                        arkui_x: None,
                        name: "active-actions".into(),
                        root: root.clone(),
                        bundle_name: Some("com.example.active".into()),
                        modules: vec![ModuleInfo {
                            name: "entry".into(),
                            kind: ModuleKind::Entry,
                            root: root.join("entry"),
                            targets: Vec::new(),
                            abilities: vec!["EntryAbility".into()],
                            device_types: Vec::new(),
                        }],
                        products: Vec::new(),
                        build_modes: Vec::new(),
                    };

                    // Empty configurations disable both Edit and Delete cleanly.
                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: Vec::new(),
                            active: 0,
                        },
                    );
                    assert!(!has_active());
                    assert!(!can_edit_active());
                    assert!(!can_delete_active());
                    assert_eq!(active_name(), "");
                    edit_active();
                    assert!(!is_open());
                    request_delete_active();
                    assert!(!delete_confirm_open());

                    // Three configurations: active=1 ("Middle") opens on 1 and cancels cleanly.
                    seed_profiles_for_test(
                        project,
                        RunConfigurations {
                            items: vec![
                                RunConfiguration {
                                    name: "First".into(),
                                    module_name: "entry".into(),
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "Middle".into(),
                                    module_name: "entry".into(),
                                    ..Default::default()
                                },
                                RunConfiguration {
                                    name: "Last".into(),
                                    module_name: "entry".into(),
                                    ..Default::default()
                                },
                            ],
                            active: 1,
                        },
                    );
                    assert!(has_active());
                    assert_eq!(active_name(), "Middle");
                    assert!(can_edit_active());
                    assert!(can_delete_active());

                    edit_active();
                    assert!(is_open());
                    assert_eq!(
                        rows(),
                        (1, vec!["First".into(), "Middle".into(), "Last".into()])
                    );
                    close();
                    assert_eq!(active_name(), "Middle");

                    // Busy state disables delete with explicit reason while allowing Edit.
                    super::super::simulate(Some(super::super::Activity::Run), None);
                    assert!(can_edit_active());
                    assert!(!can_delete_active());
                    assert_eq!(delete_disabled_reason(), Some("run_config.delete_busy"));
                    request_delete_active();
                    assert!(!delete_confirm_open());
                    super::super::simulate(None, None);
                    assert!(can_delete_active());
                    assert_eq!(delete_disabled_reason(), None);

                    // Cancel delete preserves items and active selection.
                    request_delete_active();
                    assert!(delete_confirm_open());
                    assert_eq!(delete_confirm_name(), "Middle");
                    cancel_delete();
                    assert!(!delete_confirm_open());
                    assert_eq!(active_name(), "Middle");
                    assert_eq!(summaries().len(), 3);

                    // Confirm deleting Middle (index 1) falls back cleanly to Last (index 1).
                    request_delete_active();
                    confirm_delete();
                    assert!(!delete_confirm_open());
                    assert_eq!(
                        summaries().into_iter().map(|s| s.name).collect::<Vec<_>>(),
                        vec!["First", "Last"]
                    );
                    assert_eq!(state().with_untracked(|s| s.profiles.active), 1);
                    assert_eq!(active_name(), "Last");

                    // Confirm deleting trailing Last (index 1) falls back cleanly to First (index 0).
                    request_delete_active();
                    confirm_delete();
                    assert_eq!(
                        summaries().into_iter().map(|s| s.name).collect::<Vec<_>>(),
                        vec!["First"]
                    );
                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert_eq!(active_name(), "First");

                    // Single remaining configuration keeps Edit enabled and disables Delete.
                    assert!(can_edit_active());
                    assert!(!can_delete_active());
                    assert_eq!(delete_disabled_reason(), Some("run_config.delete_last"));
                    request_delete_active();
                    assert!(!delete_confirm_open());
                },
            ))
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ActiveConfigActionsGuard>(),
        ))
        .unwrap();
        app.wait_for("Verify Active Actions")?;
        app.press("Verify Active Actions")
    }

    #[test]
    fn row_target_edit_and_delete_preserve_active_and_handle_reindexing() -> Result<(), String> {
        #[component]
        fn RowTargetActionsGuard() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-test-row-target-actions");
            let project = ProjectInfo {
                arkui_x: None,
                name: "row-target-actions".into(),
                root: root.clone(),
                bundle_name: Some("com.example.rowtarget".into()),
                modules: vec![ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: Vec::new(),
                    abilities: vec!["EntryAbility".into()],
                    device_types: Vec::new(),
                }],
                products: Vec::new(),
                build_modes: Vec::new(),
            };
            let named = |name: &str| RunConfiguration {
                name: name.into(),
                module_name: "entry".into(),
                ability_name: "EntryAbility".into(),
                ..Default::default()
            };
            view().child(crate::controls::primary_button(
                "Verify Row Target Actions",
                move || {
                    crate::store::open_here(vec![root.clone()]);
                    crate::store::simulate(None, None);

                    // 3 configs [First, Middle, Last], active = 0 (First).
                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: vec![named("First"), named("Middle"), named("Last")],
                            active: 0,
                        },
                    );
                    assert!(can_delete_config(1, "Middle"));
                    assert_eq!(config_delete_disabled_reason(1, "Middle"), None);

                    // Editing inactive Middle (1) keeps active on First (0) and selects row 1.
                    edit_config_named(1, "Middle");
                    assert_eq!(active_name(), "First");
                    let selected = state().with_untracked(|s| {
                        s.profile_editor
                            .as_ref()
                            .map(|e| (e.selected, e.rows[e.selected].config.name.clone()))
                    });
                    assert_eq!(selected, Some((1, "Middle".into())));
                    close();

                    // Deleting inactive Middle (1) preserves First (0) active.
                    request_delete_config(1, "Middle");
                    assert!(delete_confirm_open());
                    assert_eq!(delete_confirm_name(), "Middle");
                    confirm_delete();
                    assert_eq!(
                        summaries().into_iter().map(|s| s.name).collect::<Vec<_>>(),
                        vec!["First", "Last"]
                    );
                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert_eq!(active_name(), "First");

                    // Stale target check: Middle is now gone and Last sits at index 1.
                    edit_config_named(1, "Middle");
                    assert!(state().with_untracked(|s| s.profile_editor.is_none()));
                    request_delete_config(1, "Middle");
                    assert!(!delete_confirm_open());
                    assert!(!can_delete_config(1, "Middle"));
                    assert_eq!(config_delete_disabled_reason(1, "Middle"), None);

                    // Reindexing protection: snapshot Middle at index 1 while First is removed
                    // externally (so Middle slides to 0 and Last slides into index 1). Confirming
                    // removes Middle by name and leaves Last intact & active at index 0.
                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: vec![named("First"), named("Middle"), named("Last")],
                            active: 2,
                        },
                    );
                    request_delete_config(1, "Middle");
                    assert_eq!(delete_confirm_name(), "Middle");
                    state().update(|s| {
                        s.profiles.items.remove(0);
                        s.profiles.active = 1;
                    });
                    confirm_delete();
                    assert_eq!(
                        summaries().into_iter().map(|s| s.name).collect::<Vec<_>>(),
                        vec!["Last"]
                    );
                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert_eq!(active_name(), "Last");
                    assert!(!can_delete_config(0, "Last"));
                    assert_eq!(
                        config_delete_disabled_reason(0, "Last"),
                        Some("run_config.delete_last")
                    );

                    // Active running execution disables row deletion with busy reason.
                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: vec![named("First"), named("Last")],
                            active: 0,
                        },
                    );
                    crate::store::simulate(Some(crate::store::Activity::Run), None);
                    assert!(!can_delete_config(1, "Last"));
                    assert_eq!(
                        config_delete_disabled_reason(1, "Last"),
                        Some("run_config.delete_busy")
                    );
                    request_delete_config(1, "Last");
                    assert!(!delete_confirm_open());
                    crate::store::simulate(None, None);
                },
            ))
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<RowTargetActionsGuard>(),
        ))
        .unwrap();
        app.wait_for("Verify Row Target Actions")?;
        app.press("Verify Row Target Actions")
    }

    #[test]
    fn toggle_pin_preserves_active_resolves_snapshot_and_keeps_neighbors_unpinned()
    -> Result<(), String> {
        #[component]
        fn RowPinActionsGuard() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-test-row-pin-actions");
            let project = ProjectInfo {
                arkui_x: None,
                name: "row-pin-actions".into(),
                root: root.clone(),
                bundle_name: Some("com.example.rowpin".into()),
                modules: vec![ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: Vec::new(),
                    abilities: vec!["EntryAbility".into()],
                    device_types: Vec::new(),
                }],
                products: Vec::new(),
                build_modes: Vec::new(),
            };
            let cfg = |name: &str, pinned: bool| RunConfiguration {
                name: name.into(),
                module_name: "entry".into(),
                ability_name: "EntryAbility".into(),
                pinned,
                ..Default::default()
            };
            view().child(crate::controls::primary_button(
                "Verify Row Pin Actions",
                move || {
                    crate::store::open_here(vec![root.clone()]);
                    crate::store::simulate(None, None);

                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: vec![
                                cfg("First", false),
                                cfg("Middle", false),
                                cfg("Last", false),
                            ],
                            active: 0,
                        },
                    );

                    // Pinning inactive Middle leaves First active and persists pinned flag.
                    toggle_pin_config(1, "Middle");
                    assert_eq!(active_name(), "First");
                    assert_eq!(state().with_untracked(|s| s.profiles.active), 0);
                    assert_eq!(
                        summaries()
                            .into_iter()
                            .map(|s| (s.name, s.pinned))
                            .collect::<Vec<_>>(),
                        vec![
                            ("First".into(), false),
                            ("Middle".into(), true),
                            ("Last".into(), false),
                        ]
                    );

                    // Stale name snapshot does nothing and never leaks onto Last at index 1.
                    toggle_pin_config(1, "Missing");
                    assert_eq!(
                        summaries()
                            .into_iter()
                            .map(|s| (s.name, s.pinned))
                            .collect::<Vec<_>>(),
                        vec![
                            ("First".into(), false),
                            ("Middle".into(), true),
                            ("Last".into(), false),
                        ]
                    );

                    // Reindexing snapshot: First removed externally before toggle unpins Middle cleanly.
                    state().update(|s| {
                        s.profiles.items.remove(0);
                        s.profiles.active = 1;
                    });
                    toggle_pin_config(1, "Middle");
                    assert_eq!(active_name(), "Last");
                    assert_eq!(
                        summaries()
                            .into_iter()
                            .map(|s| (s.name, s.pinned))
                            .collect::<Vec<_>>(),
                        vec![("Middle".into(), false), ("Last".into(), false)]
                    );

                    // Deleting pinned First keeps unpinned Middle unpinned and pinned Last intact.
                    seed_profiles_for_test(
                        project.clone(),
                        RunConfigurations {
                            items: vec![
                                cfg("First", true),
                                cfg("Middle", false),
                                cfg("Last", true),
                            ],
                            active: 2,
                        },
                    );
                    request_delete_config(0, "First");
                    confirm_delete();
                    assert_eq!(active_name(), "Last");
                    assert_eq!(
                        summaries()
                            .into_iter()
                            .map(|s| (s.name, s.pinned))
                            .collect::<Vec<_>>(),
                        vec![("Middle".into(), false), ("Last".into(), true)]
                    );

                    // Duplicating a pinned configuration starts the copy unpinned.
                    edit_config_named(1, "Last");
                    add(true);
                    let rows = state().with_untracked(|s| {
                        s.profile_editor
                            .as_ref()
                            .unwrap()
                            .rows
                            .iter()
                            .map(|d| (d.config.name.clone(), d.config.pinned))
                            .collect::<Vec<_>>()
                    });
                    assert_eq!(
                        rows,
                        vec![
                            ("Middle".into(), false),
                            ("Last".into(), true),
                            ("Last (2)".into(), false),
                        ]
                    );
                    close();
                },
            ))
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<RowPinActionsGuard>(),
        ))
        .unwrap();
        app.wait_for("Verify Row Pin Actions")?;
        app.press("Verify Row Pin Actions")
    }

    #[test]
    fn match_and_add_runnable_creates_and_deduplicates_plugin_config() {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_RUN_CONFIGURATION_TYPE, PluginInfo, PluginService,
        };
        struct RunnablePlugins(Catalog);
        impl PluginService for RunnablePlugins {
            fn catalog(&self) -> std::sync::Arc<Catalog> {
                std::sync::Arc::new(self.0.clone())
            }
        }
        #[component]
        fn Harness() -> impl IntoElement {
            untracked(|| {
                let prev = app_services();
                let cat = Catalog {
                    generation: 1,
                    plugins: vec![PluginInfo {
                        id: "cj.tools".into(),
                        enabled: true,
                        permissions: vec!["extension.run.configurationType".into()],
                        ..Default::default()
                    }],
                    extensions: vec![Extension {
                        id: "cj.tools.run".into(),
                        plugin_id: "cj.tools".into(),
                        point: POINT_RUN_CONFIGURATION_TYPE.into(),
                        version: 1,
                        executable: true,
                        config: serde_json::json!({
                            "title": "Cangjie Script",
                            "runnable_kinds": ["cj.run"]
                        }),
                    }],
                    ..Default::default()
                };
                crate::services::set_app_services(open_deveco_core::AppServices {
                    plugins: std::sync::Arc::new(RunnablePlugins(cat)),
                    ..prev
                });
                seed_profiles_for_test(
                    ProjectInfo {
                        arkui_x: None,
                        name: "Demo".into(),
                        root: std::path::PathBuf::from("demo"),
                        bundle_name: None,
                        modules: Vec::new(),
                        products: Vec::new(),
                        build_modes: Vec::new(),
                    },
                    RunConfigurations {
                        items: vec![RunConfiguration::default()],
                        active: 0,
                    },
                );
            });
            crate::controls::button()
                .on_press(|| {
                    let first = match_and_add_runnable(
                        "cj.run",
                        "Run Main",
                        Some(std::path::Path::new("src/main.cj")),
                    )
                    .expect("runnable matched");
                    let second = match_and_add_runnable(
                        "cj.run",
                        "Run Main",
                        Some(std::path::Path::new("src/main.cj")),
                    )
                    .expect("runnable deduplicated");
                    assert_eq!(first, second);
                    assert_eq!(active_name(), "Run Main");
                    assert!(!can_debug_config(first));
                })
                .child(text("Verify Runnable Match"))
        }
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<Harness>(),
        ))
        .unwrap();
        app.wait_for("Verify Runnable Match").unwrap();
        app.press("Verify Runnable Match").unwrap();
    }
    fn before_launch_reference(name: &str) -> open_deveco_core::BeforeLaunchStep {
        open_deveco_core::BeforeLaunchStep::RunConfiguration { name: name.into() }
    }

    fn before_launch_item(
        name: &str,
        kind: open_deveco_core::RunConfigurationKind,
        before_launch: Vec<open_deveco_core::BeforeLaunchStep>,
    ) -> RunConfiguration {
        RunConfiguration {
            name: name.into(),
            kind,
            before_launch,
            plugin_type: if kind == open_deveco_core::RunConfigurationKind::Plugin {
                "demo.type".into()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }

    fn collected_before_launch_error(
        items: Vec<RunConfiguration>,
    ) -> (ValidationField, &'static str) {
        let error = validate_before_launch_references(&items).unwrap_err();
        (error.field, error.key)
    }

    #[test]
    fn before_launch_references_validate_targets_and_supported_kinds() {
        use open_deveco_core::RunConfigurationKind::{App, Attach, HvigorTask, Plugin};
        assert_eq!(
            collected_before_launch_error(vec![before_launch_item(
                "A",
                App,
                vec![before_launch_reference("Missing")]
            )]),
            (
                ValidationField::BeforeLaunch,
                "run_config.invalid_before_launch_missing"
            )
        );
        assert_eq!(
            collected_before_launch_error(vec![before_launch_item(
                "A",
                App,
                vec![before_launch_reference("A")]
            )]),
            (
                ValidationField::BeforeLaunch,
                "run_config.invalid_before_launch_cycle"
            )
        );
        assert_eq!(
            collected_before_launch_error(vec![
                before_launch_item("A", App, vec![before_launch_reference("B")]),
                before_launch_item("B", Attach, Vec::new()),
            ]),
            (
                ValidationField::BeforeLaunch,
                "run_config.invalid_before_launch_unsupported"
            )
        );
        assert_eq!(
            collected_before_launch_error(vec![
                before_launch_item("A", App, vec![before_launch_reference("B")]),
                before_launch_item("B", App, vec![before_launch_reference("A")]),
            ]),
            (
                ValidationField::BeforeLaunch,
                "run_config.invalid_before_launch_cycle"
            )
        );

        let valid = vec![
            before_launch_item("A", App, vec![before_launch_reference("B")]),
            before_launch_item("B", HvigorTask, vec![before_launch_reference("C")]),
            before_launch_item("C", Plugin, Vec::new()),
        ];
        validate_before_launch_references(&valid).expect("supported references");
        assert!(before_launch_target_supported(App));
        assert!(before_launch_target_supported(HvigorTask));
        assert!(before_launch_target_supported(Plugin));
        assert!(!before_launch_target_supported(Attach));
    }

    #[test]
    fn apply_rejects_existing_invalid_before_launch_reference() -> Result<(), String> {
        #[component]
        fn InvalidReferenceHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            view().child(
                crate::controls::primary_button("Check", || {
                    let project = ProjectInfo {
                        arkui_x: None,
                        name: "Demo".into(),
                        root: "demo".into(),
                        bundle_name: None,
                        modules: Vec::new(),
                        products: Vec::new(),
                        build_modes: Vec::new(),
                    };
                    seed_profiles_for_test(
                        project,
                        RunConfigurations {
                            items: vec![
                                before_launch_item(
                                    "A",
                                    open_deveco_core::RunConfigurationKind::App,
                                    vec![before_launch_reference("Attach")],
                                ),
                                before_launch_item(
                                    "Attach",
                                    open_deveco_core::RunConfigurationKind::Attach,
                                    Vec::new(),
                                ),
                            ],
                            active: 0,
                        },
                    );
                    open();
                    assert!(!apply(false));
                    assert_eq!(
                        error().as_deref(),
                        Some(nsh_core::t!("run_config.invalid_before_launch_unsupported").as_ref())
                    );
                    assert_eq!(state().with_untracked(|s| s.profiles.items.len()), 2);
                })
                .test_id("check-invalid-before-launch"),
            )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<InvalidReferenceHarness>(),
        ))
        .unwrap();
        app.wait_for("id:check-invalid-before-launch")?;
        app.press("id:check-invalid-before-launch")
    }
}
