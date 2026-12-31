//! Shared state for the template gallery and project configuration page.
use super::*;
use crate::controls::{config_menu, menu_action, primary_button};
use open_deveco_core::{
    ApiVersionDistribution, ProjectDevice, ProjectInputError, ProjectModel, ProjectOptions,
    ProjectSdkVersion, ProjectTemplateMeta, TaskContext,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod cross;
mod gallery;
mod settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum GalleryCategory {
    #[default]
    Application,
    AtomicService,
    Ability,
    ServiceWidget,
    CloudDev,
    ArkUiX,
}

impl GalleryCategory {
    pub(super) const ALL: [Self; 6] = [
        Self::Application,
        Self::AtomicService,
        Self::Ability,
        Self::ServiceWidget,
        Self::CloudDev,
        Self::ArkUiX,
    ];

    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::Application => "modals.application",
            Self::AtomicService => "modals.atomic",
            Self::Ability => "modals.category_ability",
            Self::ServiceWidget => "modals.category_service_widget",
            Self::CloudDev => "modals.category_clouddev",
            Self::ArkUiX => "modals.category_arkui_x",
        }
    }

    pub(super) fn hint_key(self) -> &'static str {
        match self {
            Self::Application => "wizard.app_hint",
            Self::AtomicService => "wizard.service_hint",
            Self::Ability => "wizard.ability_hint",
            Self::ServiceWidget => "wizard.widget_hint",
            Self::CloudDev => "wizard.cloud_hint",
            Self::ArkUiX => "wizard.cross_hint",
        }
    }

    pub(super) fn slug(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::AtomicService => "atomic",
            Self::Ability => "ability",
            Self::ServiceWidget => "widget",
            Self::CloudDev => "clouddev",
            Self::ArkUiX => "arkui-x",
        }
    }

    pub(super) fn of(meta: &ProjectTemplateMeta) -> Self {
        if cross::is_cross(meta) {
            Self::ArkUiX
        } else {
            match meta.template {
                ProjectTemplateKind::AtomicService => Self::AtomicService,
                ProjectTemplateKind::WebAbility => Self::Ability,
                ProjectTemplateKind::ServiceWidget => Self::ServiceWidget,
                ProjectTemplateKind::CloudProgram => Self::CloudDev,
                _ => Self::Application,
            }
        }
    }

    fn default_template(self) -> ProjectTemplateMeta {
        match self {
            Self::AtomicService => builtin(ProjectTemplateKind::AtomicService),
            Self::Ability => builtin(ProjectTemplateKind::WebAbility),
            Self::ServiceWidget => builtin(ProjectTemplateKind::ServiceWidget),
            Self::CloudDev => builtin(ProjectTemplateKind::CloudProgram),
            Self::ArkUiX => cross::templates()
                .next()
                .unwrap_or_else(|| builtin(ProjectTemplateKind::EmptyAbility)),
            Self::Application => builtin(ProjectTemplateKind::EmptyAbility),
        }
    }
}

#[derive(Clone)]
pub(super) struct Draft {
    config: NewProjectConfig,
    selected: ProjectTemplateMeta,
    additional: Vec<ProjectTemplateMeta>,
    template_values: BTreeMap<String, String>,
    category: GalleryCategory,
    device_filter: Vec<ProjectDevice>,
    search_origin: Option<ProjectTemplateMeta>,
    sdk: Vec<ProjectSdkVersion>,
    api_distributions: Vec<ApiVersionDistribution>,
    missing: Vec<&'static str>,
    error: Option<String>,
    location: Option<String>,
    sdk_open: bool,
    distribution_open: bool,
    runtime_override: bool,
    bundle_linked: bool,
    original: Option<(String, Vec<ProjectDevice>)>,
    cancel: Arc<AtomicBool>,
    task: TaskContext,
    creating: bool,
}

fn builtin(kind: ProjectTemplateKind) -> ProjectTemplateMeta {
    use ProjectTemplateKind::*;
    let (title, details) = match kind {
        EmptyAbility => ("modals.tpl_empty", "wizard.empty"),
        AtomicService => ("modals.tpl_atomic", "wizard.atomic"),
        NativeCpp => ("modals.tpl_cpp", "wizard.cpp"),
        RustNative => ("modals.tpl_rust", "wizard.rust"),
        CangjieInterop => ("modals.tpl_cj", "wizard.cj"),
        WebAbility => ("wizard.tpl_web", "wizard.web"),
        CloudProgram => ("cloud.template", "cloud.intro"),
        ServiceWidget => ("wizard.tpl_widget", "wizard.widget"),
    };
    ProjectTemplateMeta {
        id: kind.id().into(),
        name: nsh_core::t!(title),
        description: nsh_core::t!(details),
        template: kind,
        devices: ProjectDevice::ALL.to_vec(),
        source: String::new(),
        greeting: None,
    }
}

// User catalogs always identify an absolute file path or HTTPS URL. Installed
// plugin templates use the contributing plugin's own namespace.
const PLUGIN_SOURCE: &str = "plugin:";

fn plugin_preset(ext: &open_deveco_core::plugin::Extension) -> Option<ProjectTemplateMeta> {
    if let Some(template) = ext.project_template() {
        return Some(ProjectTemplateMeta {
            id: ext.id.clone(),
            name: template.title,
            source: format!("{PLUGIN_SOURCE}{}", ext.plugin_id),
            ..builtin(ProjectTemplateKind::EmptyAbility)
        });
    }
    let template = ext
        .project_template_v2()
        .filter(|template| template.kind == open_deveco_core::plugin::TemplateKind::Project)?;
    Some(ProjectTemplateMeta {
        id: ext.id.clone(),
        name: template.title,
        description: template.description,
        source: format!("{PLUGIN_SOURCE}{}", ext.plugin_id),
        ..builtin(ProjectTemplateKind::EmptyAbility)
    })
}

pub(super) fn selected_template(state: &Draft) -> Option<crate::plugins::templates::TemplateView> {
    let provider = state.selected.source.strip_prefix(PLUGIN_SOURCE)?;
    crate::plugins::templates::find_project_template(provider, &state.selected.id)
}

fn supports_fa(preset: &ProjectTemplateMeta) -> bool {
    preset.template == ProjectTemplateKind::EmptyAbility
        && !preset.source.starts_with(PLUGIN_SOURCE)
        && !cross::is_cross(preset)
}

impl Default for Draft {
    fn default() -> Self {
        let kind = ProjectTemplateKind::EmptyAbility;
        Self {
            config: NewProjectConfig {
                project_name: "MyApplication".into(),
                bundle_name: "com.example.myapplication".into(),
                parent_dir: default_projects_dir().into(),
                template: kind,
                options: ProjectOptions::default(),
            },
            selected: builtin(kind),
            additional: vec![],
            template_values: BTreeMap::new(),
            category: GalleryCategory::Application,
            device_filter: Vec::new(),
            search_origin: None,
            sdk: vec![],
            api_distributions: vec![],
            missing: vec![],
            error: None,
            location: None,
            sdk_open: false,
            distribution_open: false,
            runtime_override: false,
            bundle_linked: true,
            original: None,
            cancel: Arc::default(),
            task: TaskContext::default(),
            creating: false,
        }
    }
}

impl Draft {
    fn api_distribution(&self) -> Option<&ApiVersionDistribution> {
        let runtime = self.config.options.runtime_os.as_str();
        self.api_distributions
            .iter()
            .find(|distribution| distribution.is_trusted_for(runtime))
    }

    fn align_model_version(&mut self) {
        let opts = &mut self.config.options;
        if opts.runtime_os == "OpenHarmony"
            && api_level(&self.sdk, &opts.compile_sdk) >= 26
            && opts
                .model_version
                .split('.')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|major| major < 6)
        {
            opts.model_version = "6.0.0".into();
        }
    }

    fn initialize() -> Self {
        let mut d = Self::default();
        let service = app_services().project;
        d.api_distributions = ["HarmonyOS", "OpenHarmony"]
            .into_iter()
            .filter_map(|runtime| service.api_version_distribution(runtime))
            .filter(|distribution| distribution.is_trusted_for(&distribution.runtime_os))
            .collect();
        let tools = store::current_toolchain();
        let detected = service.detect_toolchain_settings().unwrap_or_default();
        if let Some(path) = tools.sdk_path.or(detected.sdk_path) {
            d.sdk = service.project_sdk_versions(Path::new(&path));
        }
        for v in store::sdk_installed() {
            // Installing only a native component should not silently move
            // an ArkTS project's SDK to a newer, non-compiling target.
            if !v.components.iter().any(|c| {
                matches!(
                    c,
                    open_deveco_core::SdkComponentKind::Ets
                        | open_deveco_core::SdkComponentKind::Js
                        | open_deveco_core::SdkComponentKind::Bundle
                )
            }) {
                continue;
            }
            let raw = v.api_version.to_ascii_lowercase();
            if let Ok(api) = raw.trim_start_matches("api").parse::<u32>()
                && (4..1000).contains(&api)
            {
                if let Some(current) = d.sdk.iter_mut().find(|v| v.api == api) {
                    current.installed = true;
                } else {
                    d.sdk.push(ProjectSdkVersion {
                        api,
                        installed: true,
                        version: api.to_string(),
                    });
                }
            }
        }
        d.sdk.sort_unstable_by_key(|v| std::cmp::Reverse(v.api));
        if !d.select_default_sdks() {
            d.missing.push("SDK");
            d.sdk.push(ProjectSdkVersion {
                api: 12,
                version: d.config.options.compile_sdk.clone(),
                installed: false,
            });
        }
        if tools.node_path.or(detected.node_path).is_none() {
            d.missing.push("Node.js");
        }
        if tools.ohpm_path.or(detected.ohpm_path).is_none() {
            d.missing.push("ohpm-rs");
        }
        d.align_model_version();
        d
    }

    /// Pick the default compile and compatible SDKs from sorted SDK versions.
    ///
    /// DevEco Studio starts a new project with the compatible SDK equal to the
    /// selected compile SDK. Installed older SDKs only expand the choices; they
    /// must not change the default support range.
    fn select_default_sdks(&mut self) -> bool {
        let Some(compile) = self
            .sdk
            .iter()
            .find(|v| v.installed)
            .map(|v| v.version.clone())
        else {
            return false;
        };
        if self
            .sdk
            .iter()
            .all(|v| v.version.bytes().all(|b| b.is_ascii_digit()))
        {
            self.config.options.runtime_os = "OpenHarmony".into();
        }
        self.config.options.compile_sdk = compile.clone();
        self.config.options.compatible_sdk = compile;
        true
    }

    fn refresh_sdk_choices(&mut self, fresh: Self) {
        self.sdk = fresh.sdk;
        self.api_distributions = fresh.api_distributions;
        self.missing = fresh.missing;
        let options = &mut self.config.options;
        if !self.runtime_override && !self.missing.contains(&"SDK") {
            options.runtime_os = fresh.config.options.runtime_os;
        }
        let installed = self
            .sdk
            .iter()
            .any(|v| v.installed && v.version == options.compile_sdk);
        if !installed {
            options.compile_sdk = fresh.config.options.compile_sdk;
        }
        let target = api_level(&self.sdk, &options.compile_sdk);
        if options.model == ProjectModel::Fa {
            let api = api_level(&self.sdk, &options.compatible_sdk);
            options.compatible_sdk = api.min(target).min(9).to_string();
        } else if !self.sdk.iter().any(|v| {
            v.version == options.compatible_sdk
                && v.api <= target
                && (options.arkui_x.is_none() || v.api >= 10)
        }) {
            options.compatible_sdk = options.compile_sdk.clone();
        }
        self.align_model_version();
    }

    fn select(&mut self, preset: ProjectTemplateMeta) {
        cross::select(self, &preset);
        self.config.template = preset.template;
        let options = &mut self.config.options;
        if !supports_fa(&preset) {
            if options.model == ProjectModel::Fa {
                options.compatible_sdk = options.compile_sdk.clone();
            }
            options.model = ProjectModel::Stage;
        }
        options.greeting = preset.greeting.clone();
        options.device_types.retain(|d| preset.devices.contains(d));
        if options.device_types.is_empty() {
            options.device_types.push(preset.devices[0]);
        }
        self.template_values.clear();
        self.selected = preset;
        if let Some(view) = selected_template(self) {
            for field in &view.template.fields {
                self.template_values
                    .insert(field.key.clone(), field.default.clone());
            }
        }
        self.error = None;
    }

    fn switch_category(&mut self, category: GalleryCategory) {
        self.category = category;
        if GalleryCategory::of(&self.selected) != category {
            self.select(category.default_template());
        }
    }
    fn toggle_device(&mut self, device: ProjectDevice) {
        if let Some(index) = self.device_filter.iter().position(|d| *d == device) {
            self.device_filter.remove(index);
        } else {
            self.device_filter.push(device);
        }
    }

    fn choose_template(&mut self, preset: ProjectTemplateMeta) {
        if self.search_origin.is_some() {
            self.search_origin = Some(preset.clone());
        }
        self.select(preset);
    }

    /// Track the template selected before a search so clearing the query can
    /// restore it even if intermediate matches were auto-selected while typing.
    fn apply_search(&mut self, searching: bool, filtered: &[ProjectTemplateMeta]) {
        if searching {
            if self.search_origin.is_none() {
                self.search_origin = Some(self.selected.clone());
            }
            if let Some(first) = filtered.first()
                && !filtered.contains(&self.selected)
            {
                self.select(first.clone());
            }
            return;
        }
        let Some(origin) = self.search_origin.take() else {
            return;
        };
        if filtered.contains(&origin) {
            if self.selected != origin {
                self.select(origin);
            }
        } else if let Some(first) = filtered.first()
            && !filtered.contains(&self.selected)
        {
            self.select(first.clone());
        }
    }

    fn issue(&self) -> Option<&'static str> {
        use ProjectInputError::*;
        let issue = app_services().project.project_input_error(&self.config)?;
        let cross = self.config.options.arkui_x;
        let ace_template = cross
            .is_some_and(|p| p.library || self.config.template == ProjectTemplateKind::NativeCpp);
        Some(match issue {
            Name if ace_template => "scaffold.invalid_name",
            Bundle if ace_template => "cross_wizard.invalid_bundle",
            Sdk if cross.is_some() => "cross_wizard.invalid_sdk",
            Name => "wizard.invalid_name",
            Bundle => "wizard.invalid_bundle",
            Location => "wizard.invalid_location",
            Occupied => "wizard.occupied",
            Module => "wizard.invalid_module",
            Sdk => "wizard.invalid_sdk",
            Devices => "wizard.invalid_devices",
            Model => "wizard.invalid_model",
            Version => "wizard.invalid_version",
        })
    }
}

fn template_matches(
    meta: &ProjectTemplateMeta,
    category: GalleryCategory,
    device_filter: &[ProjectDevice],
    term: &str,
) -> bool {
    (!device_filter.is_empty() || !term.trim().is_empty() || GalleryCategory::of(meta) == category)
        && (device_filter.is_empty() || meta.devices.iter().any(|d| device_filter.contains(d)))
        && (term.is_empty()
            || meta.name.to_lowercase().contains(term)
            || meta.id.to_lowercase().contains(term))
}

/// Templates available to the gallery for the draft's category, device filter
/// and a lower-cased search term. Kept separate so headless gallery tests use
/// the same catalog assembly as the wizard.
fn gallery_templates(state: &Draft, term: &str) -> Vec<ProjectTemplateMeta> {
    let wearable = ProjectTemplateMeta {
        id: "wearable_watch_face".into(),
        name: nsh_core::t!("wizard.tpl_watch"),
        description: nsh_core::t!("wizard.watch"),
        template: ProjectTemplateKind::ServiceWidget,
        devices: vec![ProjectDevice::Wearable],
        source: "builtin:wearable".into(),
        greeting: None,
    };
    ProjectTemplateKind::ALL
        .into_iter()
        .map(builtin)
        .chain(std::iter::once(wearable))
        .chain(cross::templates())
        .chain(
            crate::plugins::catalog()
                .extensions
                .iter()
                .filter_map(plugin_preset),
        )
        .chain(state.additional.iter().cloned())
        .filter(|meta| template_matches(meta, state.category, &state.device_filter, term))
        .collect()
}

fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}

fn api_level(versions: &[ProjectSdkVersion], version: &str) -> u32 {
    versions
        .iter()
        .find(|v| v.version == version)
        .map(|v| v.api)
        .or_else(|| ProjectSdkVersion::parse_api(version.trim()))
        .unwrap_or(12)
}

fn edit(f: impl FnOnce(&mut NewProjectConfig)) {
    draft().update(|s| {
        s.error = None;
        f(&mut s.config);
    });
}

fn set_directory(dir: String) {
    draft().update(|s| {
        s.error = None;
        s.config.parent_dir = PathBuf::from(dir);
        s.location = None;
        s.config.options.directory_name = None;
    });
}

fn set_location(raw: &str) {
    draft().update(|s| {
        let path = open_deveco_core::path::expand_user_input_path(raw);
        s.error = None;
        s.location = Some(raw.to_owned());
        s.config.parent_dir = path
            .parent()
            .filter(|p| p.is_absolute())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        s.config.options.directory_name = Some(
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        );
    });
}

fn cancel_wizard() {
    if draft().with_untracked(|s| s.distribution_open) {
        draft().update(|s| s.distribution_open = false);
        return;
    }
    if !store::show_settings_modal() {
        draft().with_untracked(|s| {
            s.cancel.store(true, Ordering::Release);
            s.task.cancel();
        });
        store::close_new_project_modal();
    }
}

fn first_generated_file(project: &open_deveco_core::ProjectInfo) -> Option<PathBuf> {
    let service = app_services().project;
    for module in &project.modules {
        for relative in [
            "src/main/ets/entryability/EntryAbility.ets",
            "src/main/ets/pages/Index.ets",
            "src/main/ets/pages/index/index.hml",
            "Index.ets",
            "src/main/ets/components/Hello.ets",
        ] {
            let path = module.root.join(relative);
            if service.read_project_file(&path).is_ok() {
                return Some(path);
            }
        }
    }
    None
}

fn submit() {
    let d = draft().get_untracked();
    if d.creating
        || d.sdk_open
        || store::show_settings_modal()
        || cross::requires_sdk()
        || d.issue().is_some()
    {
        return;
    }
    if d.config.options.arkui_x.is_some() {
        return cross::create(d);
    }
    let services = app_services();
    enum PluginSource {
        Entry(String),
        Files(Vec<(String, String)>),
    }
    let plugin_source = if let Some(owner) = d.selected.source.strip_prefix(PLUGIN_SOURCE) {
        // Recheck availability after settings changes or plugin revocation.
        let catalog = services.plugins.catalog();
        let extension = catalog
            .extensions
            .iter()
            .find(|ext| ext.plugin_id == owner && ext.id == d.selected.id);
        if let Some(template) = extension.and_then(|ext| ext.project_template()) {
            Some(PluginSource::Entry(template.index))
        } else if let Some(template) = extension
            .and_then(|ext| ext.project_template_v2())
            .filter(|template| template.kind == open_deveco_core::plugin::TemplateKind::Project)
        {
            let mut values = d.template_values.clone();
            values.insert("project".into(), d.config.project_name.clone());
            values.insert("projectName".into(), d.config.project_name.clone());
            values.insert("module".into(), d.config.options.module_name.clone());
            values.insert("bundle".into(), d.config.bundle_name.clone());
            match template.render(&values) {
                Ok(files) => Some(PluginSource::Files(files.into_iter().collect())),
                Err(error) => {
                    draft().update(|s| s.error = Some(error));
                    return;
                }
            }
        } else {
            draft().update(|s| s.error = Some(nsh_core::t!("modals.template_unavailable")));
            return;
        }
    } else {
        None
    };
    let native_cpp = d.config.template == ProjectTemplateKind::NativeCpp;
    let config = d.config.clone();
    let cancel = d.cancel.clone();
    let task = d.task.clone();
    let state = draft();
    state.update(|s| {
        s.creating = true;
        s.error = None;
    });
    spawn(async move {
        let worker = task.clone();
        let result = blocking(move || match plugin_source {
            Some(PluginSource::Entry(source)) => services
                .project
                .create_project_with_entry_with_progress(&config, &source, &worker),
            Some(PluginSource::Files(files)) => services
                .project
                .create_project_with_files_with_progress(&config, None, &files, &worker),
            None => services
                .project
                .create_project_with_progress(&config, &worker),
        })
        .await;
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match result {
            Ok(Ok(info)) => {
                let root = info.root.clone();
                store::close_new_project_modal();
                // The user initiated this exact project creation.
                if let Err(error) = store::trust::trust_folders(std::slice::from_ref(&root)) {
                    log::warn!("Could not record created project trust: {error}");
                }
                if let Err(error) = store::quality_settings::apply_new_project_defaults(&root) {
                    log::warn!("Could not apply new-project inspection defaults: {error}");
                }
                store::import_and_open_project(root.clone());
                if store::current_screen() == store::AppScreen::Workspace
                    && store::current_project_root() == root
                {
                    if let Some(file) = first_generated_file(&info) {
                        store::open_diagnostic_location(file, 1, 1);
                    }
                    store::scaffold::sync_after_create(&root, native_cpp);
                }
            }
            Ok(Err(error)) => state.update(|s| {
                s.creating = false;
                s.error = Some(error.to_string());
            }),
            Err(error) => state.update(|s| {
                s.creating = false;
                s.error = Some(error.to_string());
            }),
        }
    });
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(cancel_wizard);
    let state = draft();
    let initial = Draft::initialize();
    let cancel = initial.cancel.clone();
    let task = initial.task.clone();
    cleanup(move || {
        cancel.store(true, Ordering::Release);
        task.cancel();
    });
    state.set(initial);
    let settings_were_open = std::cell::Cell::new(false);
    effect(move || {
        let visible = store::show_settings_modal();
        if settings_were_open.replace(visible) && !visible {
            let fresh = untracked(Draft::initialize);
            state.update(|s| s.refresh_sdk_choices(fresh));
        }
    });
    store::arkui_x::probe();
    let configure = signal(false);
    let help = signal(false);
    let query = signal(String::new());
    let matches = computed(move || {
        let term = query.get().trim().to_lowercase();
        state.with(|s| gallery_templates(s, &term))
    });
    let creating = move || state.with(|s| s.creating);
    let invalid =
        move || creating() || cross::requires_sdk() || state.with(|s| s.issue().is_some());
    let previous_disabled = move || !configure.get() || creating();
    let dialog = dialog_surface(Lucide::FolderPlus, "modals.new_project_title")
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .px(px(32.))
                .py_4()
                .flex_col()
                .gap_3()
                .child(
                    text(move || {
                        if configure.get() {
                            tr("modals.configure_project")()
                        } else {
                            tr("modals.choose_template")()
                        }
                    })
                    .text_size(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(|| theme().foreground),
                )
                .child(when(
                    move || help.get(),
                    || {
                        text(tr("wizard.help"))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(
                    when(
                        move || configure.get(),
                        move || when(creating, cross::progress).otherwise(settings::form),
                    )
                    .otherwise(move || {
                        crate::controls::viewport::horizontal(
                            584.,
                            gallery::gallery(query, matches),
                        )
                    }),
                ),
        )
        .child(
            dialog_footer()
                .child(icon_button(
                    Lucide::Info,
                    tr("wizard.help_title"),
                    move || help.get(),
                    move || help.update(|v| *v = !*v),
                ))
                .child(view().flex_1())
                .child(secondary_button(tr("modals.cancel"), cancel_wizard).min_w(px(80.)))
                .child(
                    secondary_button(tr("modals.previous"), move || configure.set(false))
                        .test_id("wizard-previous")
                        .min_w(px(80.))
                        .disabled(previous_disabled)
                        .style_when(previous_disabled, |s| s.opacity(0.48)),
                )
                .child(
                    when(
                        move || configure.get(),
                        move || {
                            primary_button(tr("wizard.finish"), submit)
                                .test_id("wizard-finish")
                                .min_w(px(80.))
                                .disabled(invalid)
                                .style_when(invalid, |s| s.opacity(0.48))
                        },
                    )
                    .otherwise(move || {
                        primary_button(tr("modals.next"), move || configure.set(true))
                            .test_id("wizard-next")
                            .min_w(px(80.))
                            .disabled(move || matches.with(Vec::is_empty))
                            .style_when(move || matches.with(Vec::is_empty), |s| s.opacity(0.48))
                    }),
                ),
        );
    crate::windows::modal_background(store::show_settings_modal)
        .child(dialog)
        .child(when(
            move || state.with(|s| s.distribution_open),
            settings::distribution_dialog,
        ))
}

pub fn new_project_modal() -> impl IntoElement {
    crate::windows::tool_window(
        "open-deveco-new-project",
        nsh_core::desktop::WindowKind::Dialog,
        (996., 663.),
        tr_string("modals.new_project_title"),
        store::show_new_project_modal,
        |open| {
            if !open {
                cancel_wizard()
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sdk(api: u32, version: &str, installed: bool) -> ProjectSdkVersion {
        ProjectSdkVersion {
            api,
            version: version.into(),
            installed,
        }
    }

    #[component]
    fn DefaultSdkChoices() -> impl IntoElement {
        let mut only_latest = Draft {
            sdk: vec![
                sdk(26, "26.0.0", true),
                sdk(24, "6.1.1(24)", false),
                sdk(23, "6.1.0(23)", false),
            ],
            ..Default::default()
        };
        assert!(only_latest.select_default_sdks());
        assert_eq!(only_latest.config.options.compile_sdk, "26.0.0");
        assert_eq!(only_latest.config.options.compatible_sdk, "26.0.0");
        assert_eq!(only_latest.config.options.runtime_os, "HarmonyOS");

        let mut both = Draft {
            sdk: vec![
                sdk(26, "26.0.0", true),
                sdk(24, "6.1.1(24)", true),
                sdk(23, "6.1.0(23)", true),
            ],
            ..Default::default()
        };
        assert!(both.select_default_sdks());
        assert_eq!(both.config.options.compile_sdk, "26.0.0");
        assert_eq!(both.config.options.compatible_sdk, "26.0.0");

        let mut open_harmony = Draft {
            sdk: vec![sdk(26, "26", true), sdk(24, "24", true)],
            ..Default::default()
        };
        assert!(open_harmony.select_default_sdks());
        assert_eq!(open_harmony.config.options.runtime_os, "OpenHarmony");
        assert_eq!(open_harmony.config.options.compile_sdk, "26");
        assert_eq!(open_harmony.config.options.compatible_sdk, "26");
        text("default sdks follow compile")
    }

    #[test]
    fn default_sdks_follow_compile_regardless_of_installed_older_versions() -> Result<(), String> {
        let mut app =
            nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_engine::Root::of::<
                DefaultSdkChoices,
            >()))
            .unwrap();
        app.wait_for("default sdks follow compile")
    }

    #[component]
    fn ManualSdkChoice() -> impl IntoElement {
        let versions = vec![
            sdk(26, "26.0.0", true),
            sdk(24, "6.1.1(24)", false),
            sdk(23, "6.1.0(23)", false),
        ];
        let mut editing = Draft {
            sdk: versions.clone(),
            ..Default::default()
        };
        editing.config.options.runtime_os = "HarmonyOS".into();
        editing.config.options.compile_sdk = "26.0.0".into();
        editing.config.options.compatible_sdk = "6.1.1(24)".into();
        let mut fresh = Draft {
            sdk: versions,
            ..Default::default()
        };
        fresh.config.options.runtime_os = "HarmonyOS".into();
        fresh.config.options.compile_sdk = "26.0.0".into();
        fresh.config.options.compatible_sdk = "26.0.0".into();
        editing.refresh_sdk_choices(fresh);
        assert_eq!(editing.config.options.compile_sdk, "26.0.0");
        assert_eq!(editing.config.options.compatible_sdk, "6.1.1(24)");
        text("manual compatible choice preserved")
    }

    #[test]
    fn refreshing_stage_sdks_preserves_a_manual_compatible_choice() -> Result<(), String> {
        let mut app =
            nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_engine::Root::of::<
                ManualSdkChoice,
            >()))
            .unwrap();
        app.wait_for("manual compatible choice preserved")
    }

    #[component]
    fn NativeCppStandardRefresh() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let mut editing = Draft {
            sdk: vec![sdk(26, "26.0.0", true), sdk(24, "6.1.1(24)", true)],
            ..Default::default()
        };
        editing.config.template = ProjectTemplateKind::NativeCpp;
        editing.config.options.cpp_std = 14;
        editing.config.options.compile_sdk = "26.0.0".into();
        editing.config.options.compatible_sdk = "26.0.0".into();
        let mut fresh = Draft {
            sdk: vec![sdk(26, "26.0.0", true), sdk(24, "6.1.1(24)", true)],
            ..Default::default()
        };
        fresh.config.options.compile_sdk = "26.0.0".into();
        fresh.config.options.compatible_sdk = "26.0.0".into();
        editing.refresh_sdk_choices(fresh);
        assert_eq!(editing.config.options.cpp_std, 14);
        editing.select(builtin(ProjectTemplateKind::NativeCpp));
        assert_eq!(editing.config.options.cpp_std, 14);
        text("native cpp standard preserved")
    }

    #[test]
    fn sdk_refresh_preserves_native_cpp_standard() -> Result<(), String> {
        let mut app =
            nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_engine::Root::of::<
                NativeCppStandardRefresh,
            >()))
            .unwrap();
        app.wait_for("native cpp standard preserved")
    }

    #[component]
    fn RefreshSdk() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        assert_eq!(api_level(&[], "4.0.0(8)"), 8);
        assert_eq!(api_level(&[], " 5.0.0(12) "), 12);
        let mut editing = Draft::default();
        editing.config.project_name = "LocalApp".into();
        editing.config.options.model = ProjectModel::Fa;
        editing.config.options.compatible_sdk = "4.0.0(8)".into();
        editing.missing.push("SDK");
        let mut installed = Draft::default();
        installed.config.options.compile_sdk = "6.0.0(20)".into();
        installed.sdk.push(ProjectSdkVersion {
            api: 20,
            version: installed.config.options.compile_sdk.clone(),
            installed: true,
        });
        editing.refresh_sdk_choices(installed);
        assert!(editing.missing.is_empty());
        assert_eq!(editing.config.project_name, "LocalApp");
        assert_eq!(editing.config.options.compile_sdk, "6.0.0(20)");
        assert_eq!(editing.config.options.compatible_sdk, "8");
        let mut standalone = Draft::default();
        standalone.config.options.runtime_os = "OpenHarmony".into();
        standalone.config.options.compile_sdk = "12".into();
        standalone.sdk.push(ProjectSdkVersion {
            api: 12,
            version: "12".into(),
            installed: true,
        });
        editing.refresh_sdk_choices(standalone.clone());
        assert_eq!(editing.config.options.runtime_os, "OpenHarmony");
        editing.config.options.runtime_os = "HarmonyOS".into();
        editing.runtime_override = true;
        editing.refresh_sdk_choices(standalone);
        assert_eq!(editing.config.options.runtime_os, "HarmonyOS");
        assert_eq!(api_level(&[], "26.0.0"), 26);
        text("compatibility retained")
    }

    #[test]
    fn refreshing_sdks_keeps_the_project_draft_and_legacy_compatibility() -> Result<(), String> {
        let mut app =
            nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_engine::Root::of::<
                RefreshSdk,
            >()))
            .unwrap();
        app.wait_for("compatibility retained")
    }
}

#[cfg(test)]
mod gallery_filter_tests {
    use super::*;

    fn meta(
        id: &str,
        template: ProjectTemplateKind,
        devices: Vec<ProjectDevice>,
    ) -> ProjectTemplateMeta {
        ProjectTemplateMeta {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            template,
            devices,
            source: String::new(),
            greeting: None,
        }
    }

    #[test]
    fn device_pills_reveal_watch_face_and_categories_group_templates() {
        let watch = meta(
            "weareable_watch_face",
            ProjectTemplateKind::ServiceWidget,
            vec![ProjectDevice::Wearable],
        );
        assert_eq!(GalleryCategory::of(&watch), GalleryCategory::ServiceWidget);
        assert!(template_matches(
            &watch,
            GalleryCategory::Application,
            &[ProjectDevice::Wearable],
            ""
        ));
        assert!(!template_matches(
            &watch,
            GalleryCategory::Application,
            &[ProjectDevice::Phone],
            ""
        ));
        assert!(template_matches(
            &watch,
            GalleryCategory::ServiceWidget,
            &[],
            ""
        ));
        assert!(!template_matches(
            &watch,
            GalleryCategory::Application,
            &[],
            ""
        ));
        let cross = meta(
            "arkui-x-empty",
            ProjectTemplateKind::EmptyAbility,
            vec![ProjectDevice::Phone],
        );
        assert!(template_matches(
            &cross,
            GalleryCategory::Application,
            &[],
            "arkui-x"
        ));
        let cloud = meta(
            "cloud_program",
            ProjectTemplateKind::CloudProgram,
            ProjectDevice::ALL.to_vec(),
        );
        assert_eq!(GalleryCategory::of(&cloud), GalleryCategory::CloudDev);
    }
}
