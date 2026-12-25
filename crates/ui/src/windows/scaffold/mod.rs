//! DevEco-style module and source creation dialogs.
mod files;
pub(crate) use files::{NewContext, ScriptKind, file_window};
mod form;
mod gallery;
mod menu;
mod widget;
pub(crate) use menu::{
    Entry as NewMenuEntry, entries as new_menu_entries, run as run_new_menu_entry,
};

use std::path::{Path, PathBuf};

use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{
    AbilityKind, ExtensionAbilityTemplateKind as Extension, InsightIntentMode as Mode, ModuleKind,
    ModuleTemplate, NewAbilityConfig, NewInsightIntentConfig, NewModuleConfig, NewPageConfig,
    NewStartupTaskConfig, NewWorkerConfig, PageKind, ProjectInfo, TaskContext,
};

use crate::controls::{context_menu_action, primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::modals::dialogs::{dialog_footer, dialog_surface};
use crate::store::{
    self,
    scaffold::{self, Request},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    #[default]
    Module,
    Page,
    Navigation,
    Component,
    Ability,
    AbilityStage,
    Form,
    Worker,
    Intent,
    Extension,
    Startup,
    StaticWidget,
    DynamicWidget,
    StandaloneStaticWidget,
    StandaloneDynamicWidget,
    SharedPage,
    PagePackage,
    MapPage,
    PaymentPage,
    IapPage,
    Napi,
    AvSession,
}

impl Kind {
    pub(crate) const WIDGETS: [Self; 2] = [Self::StaticWidget, Self::DynamicWidget];
    pub(crate) const STANDALONE_WIDGETS: [Self; 2] =
        [Self::StandaloneStaticWidget, Self::StandaloneDynamicWidget];
    pub(crate) fn is_widget(self) -> bool {
        Self::WIDGETS.contains(&self) || Self::STANDALONE_WIDGETS.contains(&self)
    }
    pub(crate) fn is_standalone_widget(self) -> bool {
        Self::STANDALONE_WIDGETS.contains(&self)
    }
    #[allow(dead_code)]
    pub(crate) const ALL: [Self; 11] = [
        Self::Module,
        Self::Page,
        Self::Navigation,
        Self::Component,
        Self::Ability,
        Self::AbilityStage,
        Self::Form,
        Self::Worker,
        Self::Intent,
        Self::Extension,
        Self::Startup,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Module => "scaffold.module",
            Self::Page => "new_menu.empty_page",
            Self::Navigation => "project_wizard.navigation",
            Self::Component => "scaffold.component",
            Self::Ability => "scaffold.ability",
            Self::AbilityStage => "project_wizard.ability_stage",
            Self::Form => "scaffold.form",
            Self::StaticWidget => "widget.static",
            Self::DynamicWidget => "widget.dynamic",
            Self::StandaloneStaticWidget => "widget.standalone_static",
            Self::StandaloneDynamicWidget => "widget.standalone_dynamic",
            Self::SharedPage => "new_menu.shared_page",
            Self::PagePackage => "new_menu.page_package",
            Self::MapPage => "new_menu.map_page",
            Self::PaymentPage => "new_menu.payment_page",
            Self::IapPage => "new_menu.iap_page",
            Self::Napi => "new_menu.napi",
            Self::AvSession => "new_menu.avsession",
            Self::Worker => "scaffold.worker",
            Self::Intent => "scaffold.intent",
            Self::Extension => "scaffold.extension",
            Self::Startup => "scaffold.startup",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Module => "scaffold.title",
            Self::Page => "new_menu.empty_page_title",
            Self::Navigation => "project_wizard.navigation_title",
            Self::Component => "scaffold.component_title",
            Self::Ability => "scaffold.ability_title",
            Self::AbilityStage => "project_wizard.ability_stage_title",
            Self::Form => "scaffold.form_title",
            Self::StaticWidget
            | Self::DynamicWidget
            | Self::StandaloneStaticWidget
            | Self::StandaloneDynamicWidget => "widget.title",
            Self::SharedPage => "new_menu.shared_page_title",
            Self::PagePackage => "new_menu.page_package_title",
            Self::MapPage => "new_menu.map_page_title",
            Self::PaymentPage => "new_menu.payment_page_title",
            Self::IapPage => "new_menu.iap_page_title",
            Self::Napi => "new_menu.napi_title",
            Self::AvSession => "new_menu.avsession_title",
            Self::Worker => "scaffold.worker_title",
            Self::Intent => "scaffold.intent_title",
            Self::Extension => "scaffold.extension_title",
            Self::Startup => "scaffold.startup_title",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Module => Lucide::PackagePlus,
            Self::Page | Self::Navigation | Self::SharedPage | Self::MapPage => Lucide::FileCode,
            Self::Component | Self::PagePackage => Lucide::Blocks,
            Self::Ability | Self::AbilityStage | Self::Extension => Lucide::AppWindow,
            Self::PaymentPage | Self::IapPage => Lucide::Package,
            Self::Napi => Lucide::CodeXml,
            Self::AvSession => Lucide::Volume2,
            Self::StaticWidget
            | Self::DynamicWidget
            | Self::StandaloneStaticWidget
            | Self::StandaloneDynamicWidget
            | Self::Form => Lucide::LayoutGrid,
            Self::Worker | Self::Startup => Lucide::FileCode,
            Self::Intent => Lucide::Blocks,
        }
    }

    fn stage(self) -> bool {
        matches!(
            self,
            Self::Worker
                | Self::Intent
                | Self::Extension
                | Self::Startup
                | Self::Napi
                | Self::AvSession
        )
    }

    pub(super) fn can_use(self, kind: ModuleKind) -> bool {
        match self {
            Self::Ability | Self::Extension => true,
            Self::SharedPage => kind == ModuleKind::Hsp,
            Self::PagePackage => kind == ModuleKind::Har,
            Self::Page | Self::Navigation | Self::MapPage | Self::PaymentPage | Self::IapPage => {
                matches!(kind, ModuleKind::Entry | ModuleKind::Feature)
            }
            Self::StaticWidget | Self::DynamicWidget => {
                matches!(kind, ModuleKind::Entry | ModuleKind::Feature)
            }
            Self::StandaloneStaticWidget | Self::StandaloneDynamicWidget => {
                matches!(
                    kind,
                    ModuleKind::Entry | ModuleKind::Feature | ModuleKind::Hsp
                )
            }
            Self::AbilityStage | Self::Form | Self::Intent | Self::Startup => {
                matches!(kind, ModuleKind::Entry | ModuleKind::Feature)
            }
            _ => true,
        }
    }

    pub(crate) fn open(self, tree_dir: Option<&str>) {
        self.open_with_extension(tree_dir, None)
    }

    pub(crate) fn open_extension(tree_dir: Option<&str>, extension: Extension) {
        Kind::Extension.open_with_extension(tree_dir, Some(extension))
    }

    fn open_with_extension(self, tree_dir: Option<&str>, extension: Option<Extension>) {
        if is_open() {
            return;
        }
        let context = if self == Kind::Module {
            scaffold::module_context(tree_dir)
        } else {
            scaffold::context(tree_dir)
        };
        match context {
            Ok((project, dir, active)) => {
                let mut d = Draft::start(self, project, &dir, &active, tree_dir.is_some());
                if let Some(extension) = extension {
                    d.select_extension(extension);
                }
                if matches!(
                    self,
                    Kind::Page
                        | Kind::Navigation
                        | Kind::SharedPage
                        | Kind::PagePackage
                        | Kind::MapPage
                        | Kind::PaymentPage
                        | Kind::IapPage
                ) {
                    d.existing_pages = scaffold::page_sources();
                }
                draft().set(d)
            }
            Err(e) => store::set_status_custom(e),
        }
    }
}

fn render_menu_entry(entry: NewMenuEntry, dir: Option<&str>) -> AnyElement {
    if entry.is_separator() {
        return crate::controls::menu_divider().into_element();
    }
    let icon = entry.icon;
    if entry.children.is_empty() {
        let target = dir.map(str::to_owned);
        return context_menu_action(
            Some(icon),
            entry.title(),
            None,
            || false,
            move || run_new_menu_entry(&entry, target.as_deref()),
        )
        .into_element();
    }
    crate::controls::context_submenu(
        Some(icon),
        entry.title(),
        entry
            .children
            .into_iter()
            .map(|child| render_menu_entry(child, dir)),
    )
    .into_element()
}

pub(crate) fn menu(dir: Option<String>) -> Vec<AnyElement> {
    let context = NewContext::at(dir.as_deref());
    let mut entries: Vec<_> = new_menu_entries(&context)
        .into_iter()
        .map(|entry| render_menu_entry(entry, dir.as_deref()))
        .collect();
    if context.cpp() {
        entries.extend(store::cpp::CREATE.map(|(key, kind)| {
            let dir = dir.clone();
            context_menu_action(
                Some(Lucide::FileCode),
                tr(key),
                None,
                || false,
                move || store::cpp::new_file(kind, dir.as_deref()),
            )
            .into_element()
        }));
    }
    entries
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Template,
    Module,
    Ability,
    Source,
}

#[derive(Clone, Default)]
struct Draft {
    project: Option<ProjectInfo>,
    kind: Kind,
    step: Step,
    template: gallery::Tile,
    widget: open_deveco_core::NewWidgetConfig,
    query: String,
    entry: bool,
    native: bool,
    cpp_std: u8,
    task_pool: bool,
    dependencies: String,
    existing_pages: Vec<PathBuf>,
    module: String,
    name: String,
    ability_name: String,
    directory: String,
    extension: Extension,
    mode: Mode,
    domain: String,
    version: String,
    inputs: String,
    outputs: String,
    wait: bool,
    exclude: bool,
    exported: bool,
    target: String,
    products: Vec<String>,
    devices: Vec<String>,
    error: String,
    busy: bool,
}

const DEVICE_TYPES: [(&str, &str); 6] = [
    ("phone", "Phone"),
    ("tablet", "Tablet"),
    ("2in1", "2in1"),
    ("car", "Car"),
    ("wearable", "Wearable"),
    ("tv", "TV"),
];

fn ability_name(name: &str) -> String {
    let mut pascal = name.to_owned();
    if let Some(first) = pascal.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    format!("{pascal}Ability")
}

impl Draft {
    fn start(kind: Kind, project: ProjectInfo, dir: &Path, active: &str, from_tree: bool) -> Self {
        let mut d = Self {
            kind,
            step: if kind == Kind::Module || kind.is_widget() {
                Step::Template
            } else {
                Step::Source
            },
            target: "default".into(),
            devices: vec!["phone".into()],
            products: project.products.iter().map(|p| p.name.clone()).collect(),
            entry: !project.modules.iter().any(|m| m.kind == ModuleKind::Entry),
            exported: !matches!(kind, Kind::Form | Kind::Extension | Kind::AbilityStage),
            ..Default::default()
        };
        let modules: Vec<_> = project
            .modules
            .iter()
            .filter(|m| kind.can_use(m.kind))
            .collect();
        let context = project
            .modules
            .iter()
            .filter(|m| dir.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count());
        let selected = if from_tree && context.is_some() {
            // Never silently redirect a context action in a library to an entry module.
            context.filter(|m| kind.can_use(m.kind))
        } else {
            context
                .filter(|m| kind.can_use(m.kind))
                .or_else(|| modules.iter().copied().find(|m| m.name == active))
                .or_else(|| modules.first().copied())
        };
        if let Some(m) = selected {
            d.module = m.name.clone();
        }
        d.directory = if kind == Kind::Module {
            if from_tree && !project.modules.iter().any(|m| dir.starts_with(&m.root)) {
                dir.strip_prefix(&project.root)
                    .unwrap_or(Path::new(""))
                    .to_string_lossy()
                    .into_owned()
            } else {
                String::new()
            }
        } else if let Some(relative) =
            selected.and_then(|m| dir.strip_prefix(m.root.join("src/main/ets")).ok())
        {
            relative.to_string_lossy().into_owned()
        } else {
            match kind {
                Kind::Page
                | Kind::Navigation
                | Kind::SharedPage
                | Kind::MapPage
                | Kind::PaymentPage
                | Kind::IapPage => "pages",
                Kind::AbilityStage => "myabilitystage",
                Kind::Component | Kind::PagePackage => "components",
                _ => "",
            }
            .into()
        };
        match kind {
            Kind::Navigation => d.name = "Destination".into(),
            Kind::AbilityStage => d.name = "MyAbilityStage".into(),
            Kind::Page => d.name = "Page".into(),
            Kind::SharedPage => d.name = "SharedPage".into(),
            Kind::PagePackage => d.name = "PagePackage".into(),
            Kind::MapPage => d.name = "Map".into(),
            Kind::PaymentPage => d.name = "Payment".into(),
            Kind::IapPage => d.name = "Iap".into(),
            Kind::Napi => {
                d.name = selected
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| "napi".into());
            }
            Kind::AvSession => d.name = "AvSessionKit".into(),
            Kind::Worker => {
                d.name = "Worker".into();
                d.directory = "workers".into();
            }
            Kind::Startup => {
                d.name = "AppStartupTask".into();
                d.directory = "startup".into();
                d.wait = true;
            }
            Kind::Intent => {
                d.name = "OpenPage".into();
                d.directory = "insightintent".into();
                d.domain = "app".into();
                d.version = "1.0.0".into();
                d.ability_name = selected
                    .and_then(|m| m.abilities.first())
                    .cloned()
                    .unwrap_or_default();
                d.inputs = "[]".into();
                d.outputs = "[]".into();
            }
            Kind::Extension => d.select_extension(Extension::EmbeddedUi),
            _ => (),
        }
        d.project = Some(project);
        if kind.is_widget() {
            d.init_widget(tr_string("widget.summary")());
        }
        if kind == Kind::Module {
            d.choose(gallery::Tile::Empty);
        }
        d
    }

    fn select_extension(&mut self, kind: Extension) {
        if self.name.is_empty() || self.name == format!("My{}", self.extension.class_name()) {
            self.name = format!("My{}", kind.class_name());
        }
        if self.directory.is_empty()
            || self.directory == self.extension.class_name().to_ascii_lowercase()
        {
            self.directory = kind.class_name().to_ascii_lowercase();
        }
        self.extension = kind;
    }

    fn directory_root(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        if self.kind == Kind::Module {
            return Some(project.root.clone());
        }
        project
            .modules
            .iter()
            .find(|m| m.name == self.module && self.kind.can_use(m.kind))
            .map(|m| m.root.join("src/main/ets"))
    }

    fn choose_directory(&mut self, base: &Path, path: &Path) {
        if self.directory_root().as_deref() != Some(base) {
            return;
        }
        // Leave an out-of-scope selection absolute so validation blocks
        // Finish. Never reinterpret it as a relative path in another module.
        self.directory = path
            .strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
    }

    fn select_module(&mut self, name: &str) {
        self.module = name.to_owned();
        if self.kind == Kind::Intent {
            self.ability_name = self
                .project
                .iter()
                .flat_map(|p| &p.modules)
                .find(|m| m.name == name)
                .and_then(|m| m.abilities.first())
                .cloned()
                .unwrap_or_default();
        }
    }

    fn choose(&mut self, tile: gallery::Tile) {
        use gallery::Tile::*;
        self.template = tile;
        self.native = false;
        self.cpp_std = 0;
        self.reset_devices();
        let base = match tile {
            Empty | Native => "application",
            Shared | Static => "library",
            Rust => "rustlib",
            Cangjie => "cangjielib",
            Atomic => "atomicservice",
            Widget => "widget",
        };
        self.name = base.into();
        let mut index = 1;
        while self.duplicate() {
            self.name = format!("{base}{index}");
            index += 1;
        }
        self.ability_name = if tile == Widget {
            "EntryFormAbility".into()
        } else {
            ability_name(&self.name)
        };
        self.exported = tile != Widget;
    }

    fn device_available(&self, device: &str) -> bool {
        if !self.entry || !matches!(self.template, gallery::Tile::Empty | gallery::Tile::Native) {
            return true;
        }
        !self.project.iter().flat_map(|p| &p.modules).any(|m| {
            m.kind == ModuleKind::Entry
                && m.device_types.iter().any(|v| v == device)
                && (m.targets.is_empty()
                    || self.products.is_empty()
                    || m.targets
                        .iter()
                        .any(|target| self.products.iter().any(|p| target.applies_to(p))))
        })
    }

    fn reset_devices(&mut self) {
        self.devices = DEVICE_TYPES
            .iter()
            .find(|(key, _)| self.device_available(key))
            .map(|(key, _)| vec![(*key).into()])
            .unwrap_or_default();
    }

    fn duplicate(&self) -> bool {
        self.project.as_ref().is_some_and(|p| {
            p.modules
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(&self.name))
        })
    }

    fn identifier_kind(&self) -> open_deveco_core::ScaffoldIdentifierKind {
        if self.step == Step::Ability {
            return open_deveco_core::ScaffoldIdentifierKind::Standard;
        }
        match self.kind {
            Kind::Navigation | Kind::MapPage | Kind::PaymentPage | Kind::IapPage => {
                open_deveco_core::ScaffoldIdentifierKind::NavigationPage
            }
            Kind::Startup => open_deveco_core::ScaffoldIdentifierKind::StartupTask,
            Kind::Extension => {
                open_deveco_core::ScaffoldIdentifierKind::ExtensionAbility(self.extension)
            }
            _ => open_deveco_core::ScaffoldIdentifierKind::Standard,
        }
    }

    fn field_invalid(&self, key: &'static str) -> bool {
        if matches!(key, "scaffold.directory" | "scaffold.parent")
            && open_deveco_core::validate_scaffold_directory(&self.directory).is_err()
        {
            return true;
        }
        let Some(err) = self.error_key() else {
            return false;
        };
        match err {
            "scaffold.invalid_name"
            | "scaffold.reserved_name"
            | "scaffold.duplicate"
            | "scaffold.invalid_worker"
            | "project_wizard.duplicate_page" => {
                if self.kind.is_widget() {
                    return match key {
                        "widget.name" => {
                            !self.name.is_empty()
                                && (self.name.len() > 127
                                    || open_deveco_core::validate_scaffold_identifier(&self.name)
                                        .is_err())
                        }
                        "scaffold.ability_name" => {
                            !self.ability_name.is_empty()
                                && open_deveco_core::validate_scaffold_identifier(
                                    &self.ability_name,
                                )
                                .is_err()
                        }
                        _ => false,
                    };
                }
                let active_name = if self.step == Step::Ability {
                    (!self.ability_name.is_empty()).then_some("scaffold.ability_name")
                } else if !self.name.is_empty() {
                    Some(match self.kind {
                        Kind::Module => "scaffold.module_name",
                        Kind::Worker => "scaffold.worker_name",
                        Kind::Startup => "scaffold.task_name",
                        Kind::Napi => "new_menu.napi_name",
                        Kind::AvSession => "new_menu.avsession_name",
                        Kind::Ability | Kind::Form | Kind::Extension => "scaffold.ability_name",
                        _ => "run_config.name",
                    })
                } else {
                    None
                };
                active_name == Some(key)
            }
            "scaffold.invalid_intent" => match key {
                "scaffold.intent_name" => {
                    !self.name.is_empty()
                        && (!self.name.starts_with(|c: char| c.is_ascii_uppercase())
                            || self.name.len() < 2
                            || !self.name.bytes().all(|b| b.is_ascii_alphanumeric()))
                }
                "scaffold.version" => {
                    self.version.split('.').count() != 3
                        || self
                            .version
                            .split('.')
                            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
                }
                _ => false,
            },
            "scaffold.invalid_dir"
            | "scaffold.invalid_dir_hidden"
            | "scaffold.invalid_dir_whitespace"
            | "scaffold.invalid_dir_chars" => {
                matches!(key, "scaffold.directory" | "scaffold.parent")
            }
            "project_wizard.invalid_dependencies" => key == "project_wizard.dependencies",
            "scaffold.invalid_params" => match key {
                "scaffold.inputs" => params(&self.inputs).is_none(),
                "scaffold.outputs" => params(&self.outputs).is_none(),
                _ => false,
            },
            "scaffold.reserved_target" => key == "run_config.target",
            "scaffold.required" => {
                key == "run_config.target"
                    && open_deveco_core::validate_module_target(self.target.trim()).is_err()
            }
            _ => false,
        }
    }

    fn error_key(&self) -> Option<&'static str> {
        if self.kind.is_widget() {
            return self.widget_error();
        }
        if self.step == Step::Template {
            return self.matches().is_empty().then_some("scaffold.no_matches");
        }
        if self.kind != Kind::Module && self.module.is_empty() {
            return Some("scaffold.no_module");
        }
        let name = if self.step == Step::Ability {
            &self.ability_name
        } else {
            &self.name
        };
        if self.kind == Kind::Worker {
            if !name.starts_with(|c: char| c.is_ascii_alphabetic())
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || name.len() > 31
            {
                return Some("scaffold.invalid_worker");
            }
        } else if self.kind != Kind::Intent
            && let Err(err) =
                open_deveco_core::validate_scaffold_identifier_for(name, self.identifier_kind())
        {
            return Some(identifier_error_key(err));
        }
        if self.kind == Kind::Intent {
            if !name.starts_with(|c: char| c.is_ascii_uppercase())
                || name.len() < 2
                || !name.bytes().all(|b| b.is_ascii_alphanumeric())
                || self.domain.trim().is_empty()
                || self.ability_name.trim().is_empty()
                || self.version.split('.').count() != 3
                || self
                    .version
                    .split('.')
                    .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
            {
                return Some("scaffold.invalid_intent");
            }
            if params(&self.inputs).is_none() || params(&self.outputs).is_none() {
                return Some("scaffold.invalid_params");
            }
        }
        if let Err(err) = open_deveco_core::validate_scaffold_directory(&self.directory) {
            return Some(directory_error_key(err));
        }
        if matches!(
            self.kind,
            Kind::Page
                | Kind::Navigation
                | Kind::SharedPage
                | Kind::MapPage
                | Kind::PaymentPage
                | Kind::IapPage
        ) && let Some(root) = self.directory_root()
        {
            let pages = root.join("pages");
            let dest = root.join(&self.directory);
            let file = dest.join(format!("{}.ets", self.name));
            if self.existing_pages.iter().any(|path| {
                *path == file
                    || (dest.starts_with(&pages)
                        && path.starts_with(&pages)
                        && path.file_name() == file.file_name())
            }) {
                return Some("project_wizard.duplicate_page");
            }
        }
        if self.kind == Kind::Navigation
            && let Some(project) = self.project.as_ref()
            && let Some(module) = project.modules.iter().find(|m| m.name == self.module)
            && !module.supports_navigation(&project.products)
        {
            return Some("project_wizard.navigation_api");
        }
        if self.kind == Kind::Startup && !self.dependencies.trim().is_empty() {
            let mut seen = std::collections::BTreeSet::new();
            if self
                .dependencies
                .split(',')
                .map(str::trim)
                .any(|d| d.is_empty() || d == name.as_str() || !seen.insert(d))
            {
                return Some("project_wizard.invalid_dependencies");
            }
        }
        if self.kind == Kind::Module && self.duplicate() {
            return Some("scaffold.duplicate");
        }
        if self.kind == Kind::Module {
            match open_deveco_core::validate_module_target(self.target.trim()) {
                Ok(()) => {}
                Err(open_deveco_core::ModuleTargetError::ReservedOhosTest) => {
                    return Some("scaffold.reserved_target");
                }
                Err(
                    open_deveco_core::ModuleTargetError::Empty
                    | open_deveco_core::ModuleTargetError::InvalidFormat,
                ) => {
                    return Some("scaffold.required");
                }
            }
            if self.devices.is_empty()
                || (self.products.is_empty()
                    && self
                        .project
                        .as_ref()
                        .is_some_and(|p| !p.products.is_empty()))
            {
                return Some("scaffold.required");
            }
        }
        None
    }

    fn needs_ability(&self) -> bool {
        matches!(
            self.template,
            gallery::Tile::Empty
                | gallery::Tile::Widget
                | gallery::Tile::Native
                | gallery::Tile::Atomic
        )
    }

    fn next(&self) -> Option<Step> {
        match self.step {
            Step::Template if self.kind.is_widget() => Some(Step::Source),
            Step::Template => Some(Step::Module),
            Step::Module if self.needs_ability() => Some(Step::Ability),
            _ => None,
        }
    }

    fn request(&self) -> Request {
        let directory = PathBuf::from(&self.directory);
        let name = self.name.clone();
        let module = self.module.clone();
        match self.kind {
            Kind::Module => Request::Module(NewModuleConfig {
                name,
                directory,
                target: self.target.trim().into(),
                products: self.products.clone(),
                device_types: self.devices.clone(),
                exported: self.exported,
                ability_name: self.ability_name.clone(),
                template: match self.template {
                    gallery::Tile::Empty if self.entry => ModuleTemplate::EmptyAbility,
                    gallery::Tile::Empty => ModuleTemplate::FeatureAbility,
                    gallery::Tile::Static if self.native => ModuleTemplate::NativeHar(self.cpp_std),
                    gallery::Tile::Shared if self.native => ModuleTemplate::NativeHsp(self.cpp_std),
                    gallery::Tile::Static => ModuleTemplate::StaticLibrary,
                    gallery::Tile::Shared => ModuleTemplate::SharedLibrary,
                    gallery::Tile::Native if self.entry => {
                        ModuleTemplate::NativeEntry(self.cpp_std)
                    }
                    gallery::Tile::Native => ModuleTemplate::NativeFeature(self.cpp_std),
                    gallery::Tile::Rust => ModuleTemplate::RustNative,
                    gallery::Tile::Cangjie => ModuleTemplate::CangjieInterop,
                    gallery::Tile::Atomic => ModuleTemplate::AtomicService,
                    gallery::Tile::Widget => ModuleTemplate::ArkUiWidget,
                },
            }),
            Kind::Component
            | Kind::Navigation
            | Kind::Page
            | Kind::SharedPage
            | Kind::PagePackage
            | Kind::MapPage
            | Kind::PaymentPage
            | Kind::IapPage => Request::Page(NewPageConfig {
                module,
                name,
                directory,
                kind: match self.kind {
                    Kind::Navigation => PageKind::Navigation,
                    Kind::Page => PageKind::Page,
                    Kind::SharedPage => PageKind::Shared,
                    Kind::PagePackage => PageKind::Package,
                    Kind::MapPage => PageKind::Map,
                    Kind::PaymentPage => PageKind::Payment,
                    Kind::IapPage => PageKind::Iap,
                    _ => PageKind::Component,
                },
            }),
            Kind::Napi => Request::Napi(open_deveco_core::NewNapiConfig { module, name }),
            Kind::AvSession => Request::Kit(open_deveco_core::NewKitConfig {
                module,
                name,
                template: open_deveco_core::KitTemplateKind::AvSession,
                directory,
            }),
            Kind::StaticWidget
            | Kind::DynamicWidget
            | Kind::StandaloneStaticWidget
            | Kind::StandaloneDynamicWidget => Request::Widget(open_deveco_core::NewWidgetConfig {
                module,
                name,
                ability: self.ability_name.clone(),
                standalone: self.kind.is_standalone_widget(),
                ..self.widget.clone()
            }),
            Kind::Worker => Request::Worker(NewWorkerConfig { module, name }),
            Kind::Startup => Request::Startup(NewStartupTaskConfig {
                module,
                name,
                run_on_task_pool: self.task_pool,
                dependencies: self
                    .dependencies
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                wait_on_main_thread: self.wait,
                exclude_from_auto_start: self.exclude,
            }),
            Kind::Intent => Request::Intent(NewInsightIntentConfig {
                module,
                name,
                domain: self.domain.trim().into(),
                version: self.version.clone(),
                ability: self.ability_name.trim().into(),
                mode: self.mode,
                input_params: params(&self.inputs).expect("validated input schema"),
                output_params: params(&self.outputs).expect("validated output schema"),
            }),
            Kind::Ability | Kind::AbilityStage | Kind::Form | Kind::Extension => {
                Request::Ability(NewAbilityConfig {
                    module,
                    name,
                    directory,
                    exported: self.exported,
                    kind: if self.kind == Kind::AbilityStage {
                        AbilityKind::Stage
                    } else if self.kind == Kind::Form {
                        AbilityKind::Form
                    } else if self.kind == Kind::Extension {
                        AbilityKind::Extension(self.extension)
                    } else {
                        AbilityKind::Ui
                    },
                })
            }
        }
    }
}

fn identifier_error_key(err: open_deveco_core::ScaffoldIdentifierError) -> &'static str {
    match err {
        open_deveco_core::ScaffoldIdentifierError::InvalidFormat => "scaffold.invalid_name",
        open_deveco_core::ScaffoldIdentifierError::ReservedKeyword => "scaffold.reserved_name",
    }
}

fn directory_error_key(err: open_deveco_core::ScaffoldDirectoryError) -> &'static str {
    match err {
        open_deveco_core::ScaffoldDirectoryError::NonRelative => "scaffold.invalid_dir",
        open_deveco_core::ScaffoldDirectoryError::HiddenSegment => "scaffold.invalid_dir_hidden",
        open_deveco_core::ScaffoldDirectoryError::Whitespace => "scaffold.invalid_dir_whitespace",
        open_deveco_core::ScaffoldDirectoryError::DisallowedCharacters
        | open_deveco_core::ScaffoldDirectoryError::InvalidFormat => "scaffold.invalid_dir_chars",
    }
}

fn params(source: &str) -> Option<Vec<serde_json::Value>> {
    serde_json::from_str::<Vec<serde_json::Value>>(source)
        .ok()
        .filter(|v| v.iter().all(serde_json::Value::is_object))
}

fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}

fn submission() -> Signal<Option<TaskContext>> {
    crate::projects::local::<Option<TaskContext>>()
}

fn change(f: impl FnOnce(&mut Draft)) {
    draft().update(|d| {
        if !d.busy {
            d.error.clear();
            f(d);
        }
    });
}

pub(crate) fn is_open() -> bool {
    files::is_open() || draft().with(|d| d.project.is_some())
}

fn close() {
    if let Some(task) = submission().get_untracked() {
        task.cancel();
    }
    submission().set(None);
    draft().set(Draft::default());
}

fn advance() {
    let d = draft().get_untracked();
    if d.busy || d.error_key().is_some() {
        return;
    }
    if let Some(step) = d.next() {
        change(|d| d.step = step);
        return;
    }
    let Some(project) = &d.project else {
        return;
    };
    change(|d| d.busy = true);
    let task = TaskContext::default();
    submission().set(Some(task.clone()));
    let worker = task.clone();
    scaffold::submit(project, d.request(), task, move |result| {
        if worker.cancelled() {
            return;
        }
        submission().set(None);
        match result {
            Ok(()) => draft().set(Draft::default()),
            Err(e) => draft().update(|d| {
                d.error = e;
                d.busy = false;
            }),
        }
    });
}

pub(crate) fn module_window() -> impl IntoElement {
    super::tool_window(
        "open-deveco-new-module",
        WindowKind::Dialog,
        (996., 664.),
        || draft().with(|d| tr_string(d.kind.title())()),
        || {
            draft().with(|d| {
                d.project.is_some()
                    && (d.kind == Kind::Module || d.kind.is_widget() || d.kind.stage())
            })
        },
        |open| {
            if !open {
                close()
            }
        },
        || content(draft().with_untracked(|d| d.kind)),
    )
}

pub(crate) fn source_window() -> impl IntoElement {
    super::tool_window(
        "open-deveco-new-source",
        WindowKind::Dialog,
        (590., 380.),
        || draft().with(|d| tr_string(d.kind.title())()),
        || {
            draft().with(|d| {
                d.project.is_some()
                    && d.kind != Kind::Module
                    && !d.kind.is_widget()
                    && !d.kind.stage()
            })
        },
        |open| {
            if !open {
                close()
            }
        },
        || content(draft().with_untracked(|d| d.kind)),
    )
}

fn content(kind: Kind) -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let step = computed(|| draft().with(|d| d.step));
    let error = computed(|| {
        draft().with(|d| {
            if !d.error.is_empty() {
                return d.error.clone();
            }
            if d.step == Step::Source
                && !d.kind.stage()
                && d.name.is_empty()
                && !d.module.is_empty()
            {
                return open_deveco_core::validate_scaffold_directory(&d.directory)
                    .err()
                    .map(directory_error_key)
                    .map(|key| tr_string(key)())
                    .unwrap_or_default();
            }
            d.error_key()
                .map(|key| tr_string(key)())
                .unwrap_or_default()
        })
    });
    let disabled = || draft().with(|d| d.busy || d.error_key().is_some());
    let previous_disabled = move || step.get() == Step::Template || draft().with(|d| d.busy);
    let module = kind == Kind::Module || kind.is_widget();
    dialog_surface(kind.icon(), kind.title())
        .child(
            view()
                .flex_col()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .px_6()
                .py_4()
                .gap_3()
                .child(module.then(|| {
                    text(move || {
                        tr(match step.get() {
                            Step::Template if kind.is_widget() => "widget.choose",
                            Step::Source if kind.is_widget() => "widget.configure",
                            Step::Template => "scaffold.choose",
                            Step::Module => "scaffold.configure",
                            _ => "scaffold.configure_ability",
                        })()
                    })
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(17.))
                }))
                .child(kind.stage().then(|| {
                    text(tr(match kind {
                        Kind::Worker => "scaffold.configure_worker",
                        Kind::Startup => "scaffold.configure_startup",
                        Kind::Extension => "scaffold.configure_extension",
                        Kind::Napi => "new_menu.configure_napi",
                        Kind::AvSession => "new_menu.configure_avsession",
                        _ => "scaffold.configure_intent",
                    }))
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(17.))
                }))
                .child(dynamic(move || match step.get() {
                    Step::Template if kind.is_widget() => widget::gallery().into_element(),
                    Step::Source if kind.is_widget() => widget::form().into_element(),
                    Step::Template => gallery::gallery().into_element(),
                    s => form::fields(s).into_element(),
                }))
                .child(when(
                    move || !error.get().is_empty(),
                    move || {
                        view()
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(view().flex_shrink_0().child(crate::controls::lucide_icon(
                                Lucide::CircleX,
                                16.,
                                || color(theme().destructive),
                            )))
                            .child(
                                text(move || error.get())
                                    .test_id("scaffold-error")
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                            )
                    },
                )),
        )
        .child(
            dialog_footer()
                .child(secondary_button(tr("modals.cancel"), close).min_w(px(76.)))
                .child(module.then(|| {
                    secondary_button(tr("modals.previous"), || {
                        change(|d| {
                            d.step = if d.step == Step::Ability {
                                Step::Module
                            } else {
                                Step::Template
                            }
                        })
                    })
                    .min_w(px(76.))
                    .disabled(previous_disabled)
                    .style_when(previous_disabled, |s| s.opacity(0.48))
                }))
                .child(
                    primary_button(
                        || {
                            draft().with(|d| {
                                tr(if d.next().is_some() {
                                    "modals.next"
                                } else {
                                    "scaffold.finish"
                                })()
                            })
                        },
                        advance,
                    )
                    .test_id("scaffold-advance")
                    .min_w(px(76.))
                    .disabled(disabled)
                    .style_when(disabled, |s| s.opacity(0.48)),
                ),
        )
}

#[cfg(test)]
mod tests;
