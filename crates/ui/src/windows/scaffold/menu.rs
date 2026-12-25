//! DevEco-style multi-level `New` menu shared by File > New and tree menus.
use super::*;
use open_deveco_core::cloud::Kind as CloudKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAction {
    Arkts,
    Js,
    Hml,
    Css,
    ResourceFile,
    ResourceDirectory,
    ImageAsset,
}

impl FileAction {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Arkts => "project_wizard.arkts",
            Self::Js => "new_menu.js_file",
            Self::Hml => "new_menu.hml_file",
            Self::Css => "new_menu.css_file",
            Self::ResourceFile => "project_wizard.resource_file",
            Self::ResourceDirectory => "project_wizard.resource_directory",
            Self::ImageAsset => "new_menu.image_asset",
        }
    }

    fn run(self, dir: Option<&str>) {
        match self {
            Self::Arkts => files::new_arkts(dir),
            Self::Js => files::new_script(dir, ScriptKind::Js),
            Self::Hml => files::new_script(dir, ScriptKind::Hml),
            Self::Css => files::new_script(dir, ScriptKind::Css),
            Self::ResourceFile => files::new_resource(dir),
            Self::ResourceDirectory => files::new_resource_dir(dir),
            Self::ImageAsset => files::new_image_asset(dir),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Kind(Kind),
    Extension(Extension),
    File(FileAction),
    Cloud(CloudKind),
}

impl Action {
    fn run(self, dir: Option<&str>) {
        match self {
            Self::Kind(kind) => kind.open(dir),
            Self::Extension(extension) => Kind::open_extension(dir, extension),
            Self::File(action) => action.run(dir),
            Self::Cloud(kind) => store::cloud::begin_draft(kind),
        }
    }
}

#[derive(Clone)]
pub(crate) enum PluginAction {
    ModuleTemplate {
        provider: String,
        extension_id: String,
    },
    FileTemplate {
        provider: String,
        extension_id: String,
        name: String,
    },
}

impl PluginAction {
    fn run(self, dir: Option<&str>) {
        match self {
            Self::ModuleTemplate {
                provider,
                extension_id,
            } => crate::plugins::templates::open_module_wizard(&provider, &extension_id),
            Self::FileTemplate {
                provider,
                extension_id,
                name,
            } => crate::plugins::templates::begin_file_template(
                dir.unwrap_or_default().to_owned(),
                &provider,
                &extension_id,
                &name,
            ),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) key: &'static str,
    pub(crate) icon: Lucide,
    pub(crate) label: Option<SharedString>,
    action: Option<Action>,
    plugin: Option<PluginAction>,
    pub(crate) children: Vec<Entry>,
}

impl Entry {
    fn action(key: &'static str, icon: Lucide, action: Action) -> Self {
        Self {
            key,
            icon,
            label: None,
            action: Some(action),
            plugin: None,
            children: Vec::new(),
        }
    }

    fn submenu(key: &'static str, icon: Lucide, children: Vec<Entry>) -> Option<Self> {
        (!children.is_empty()).then_some(Self {
            key,
            icon,
            label: None,
            action: None,
            plugin: None,
            children,
        })
    }

    fn plugin(label: SharedString, icon: Lucide, plugin: PluginAction) -> Self {
        Self {
            key: "",
            icon,
            label: Some(label),
            action: None,
            plugin: Some(plugin),
            children: Vec::new(),
        }
    }

    fn dynamic_submenu(label: SharedString, icon: Lucide, children: Vec<Entry>) -> Option<Self> {
        (!children.is_empty()).then_some(Self {
            key: "",
            icon,
            label: Some(label),
            action: None,
            plugin: None,
            children,
        })
    }

    pub(crate) fn title(&self) -> SharedString {
        self.label
            .clone()
            .unwrap_or_else(|| tr_string(self.key)().into())
    }

    pub(crate) fn is_separator(&self) -> bool {
        self.key.is_empty()
            && self.action.is_none()
            && self.plugin.is_none()
            && self.children.is_empty()
    }
}

fn extension_key(kind: Extension) -> &'static str {
    match kind {
        Extension::EmbeddedUi => "new_menu.ext_embedded_ui",
        Extension::Ui => "new_menu.ext_ui",
        Extension::Backup => "new_menu.ext_backup",
        Extension::WorkScheduler => "new_menu.ext_work_scheduler",
        Extension::Service => "new_menu.ext_service",
        Extension::DataShare => "new_menu.ext_data_share",
        Extension::Driver => "new_menu.ext_driver",
        Extension::RemoteNotification => "new_menu.ext_remote_notification",
        Extension::Agent => "new_menu.ext_agent",
        Extension::AgentUi => "new_menu.ext_agent_ui",
    }
}

pub(crate) fn extension_icon(kind: Extension) -> Lucide {
    match kind {
        Extension::EmbeddedUi | Extension::AgentUi | Extension::Ui => Lucide::AppWindow,
        Extension::Agent => Lucide::Blocks,
        Extension::WorkScheduler | Extension::Service => Lucide::Layers,
        Extension::Backup | Extension::DataShare => Lucide::Database,
        Extension::Driver => Lucide::Wrench,
        Extension::RemoteNotification => Lucide::Zap,
    }
}

fn page_entries(context: &NewContext) -> Vec<Entry> {
    let mut entries = Vec::new();
    if context.allows(Kind::Page) {
        entries.push(Entry::action(
            "new_menu.empty_page",
            Lucide::FileCode,
            Action::Kind(Kind::Page),
        ));
    }
    if context.allows(Kind::Navigation) {
        entries.push(Entry::action(
            "new_menu.navigation_page",
            Lucide::ListTree,
            Action::Kind(Kind::Navigation),
        ));
    }
    if context.allows(Kind::SharedPage) {
        entries.push(Entry::action(
            "new_menu.shared_page",
            Lucide::Share2,
            Action::Kind(Kind::SharedPage),
        ));
    }
    if context.allows(Kind::PagePackage) {
        entries.push(Entry::action(
            "new_menu.page_package",
            Lucide::PanelsLeftBottom,
            Action::Kind(Kind::PagePackage),
        ));
    }
    if context.allows(Kind::MapPage) {
        entries.push(Entry::action(
            "new_menu.map_page",
            Lucide::Smartphone,
            Action::Kind(Kind::MapPage),
        ));
    }
    if context.allows(Kind::PaymentPage) {
        entries.push(Entry::action(
            "new_menu.payment_page",
            Lucide::Package,
            Action::Kind(Kind::PaymentPage),
        ));
    }
    if context.allows(Kind::IapPage) {
        entries.push(Entry::action(
            "new_menu.iap_page",
            Lucide::PackageCheck,
            Action::Kind(Kind::IapPage),
        ));
    }
    entries
}

fn widget_entries(context: &NewContext) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (kind, key) in [
        (Kind::DynamicWidget, "widget.dynamic"),
        (Kind::StaticWidget, "widget.static"),
        (Kind::StandaloneDynamicWidget, "widget.standalone_dynamic"),
        (Kind::StandaloneStaticWidget, "widget.standalone_static"),
    ] {
        if context.allows(kind) {
            entries.push(Entry::action(key, Lucide::LayoutGrid, Action::Kind(kind)));
        }
    }
    entries
}

fn extension_entries(context: &NewContext) -> Vec<Entry> {
    let Some(module) = context.module_kind() else {
        return Vec::new();
    };
    Extension::for_module(module)
        .into_iter()
        .map(|kind| {
            Entry::action(
                extension_key(kind),
                extension_icon(kind),
                Action::Extension(kind),
            )
        })
        .collect()
}

pub(crate) fn entries(context: &NewContext) -> Vec<Entry> {
    let mut entries = Vec::new();
    if context.allows(Kind::Module) {
        entries.push(Entry::action(
            "scaffold.module",
            Lucide::PackagePlus,
            Action::Kind(Kind::Module),
        ));
    }
    if let Some(page) = Entry::submenu("new_menu.page", Lucide::FileCode, page_entries(context)) {
        entries.push(page);
    }
    if let Some(widget) = Entry::submenu(
        "new_menu.service_widget",
        Lucide::LayoutGrid,
        widget_entries(context),
    ) {
        entries.push(widget);
    }
    let mut extensions = extension_entries(context);
    if context.allows(Kind::Form) {
        extensions.push(Entry::action(
            "scaffold.form",
            Lucide::LayoutGrid,
            Action::Kind(Kind::Form),
        ));
    }
    if let Some(ext) = Entry::submenu("new_menu.extension_ability", Lucide::AppWindow, extensions) {
        entries.push(ext);
    }
    for kind in [
        Kind::Ability,
        Kind::AbilityStage,
        Kind::Worker,
        Kind::Intent,
        Kind::Startup,
    ] {
        if context.allows(kind) {
            entries.push(Entry::action(kind.key(), kind.icon(), Action::Kind(kind)));
        }
    }
    if context.allows(Kind::Napi) {
        entries.push(Entry::action(
            "new_menu.napi",
            Lucide::CodeXml,
            Action::Kind(Kind::Napi),
        ));
    }
    if context.arkts() {
        entries.push(Entry::action(
            FileAction::Arkts.key(),
            Lucide::FileCode,
            Action::File(FileAction::Arkts),
        ));
        if let Some(scripts) = Entry::submenu(
            "new_menu.script_files",
            Lucide::FileBraces,
            vec![
                Entry::action(
                    FileAction::Js.key(),
                    Lucide::FileCode,
                    Action::File(FileAction::Js),
                ),
                Entry::action(
                    FileAction::Hml.key(),
                    Lucide::FileCode,
                    Action::File(FileAction::Hml),
                ),
                Entry::action(
                    FileAction::Css.key(),
                    Lucide::Palette,
                    Action::File(FileAction::Css),
                ),
            ],
        ) {
            entries.push(scripts);
        }
    }
    if context.resources() {
        entries.push(Entry::action(
            FileAction::ResourceFile.key(),
            Lucide::FileText,
            Action::File(FileAction::ResourceFile),
        ));
        entries.push(Entry::action(
            FileAction::ResourceDirectory.key(),
            Lucide::FolderPlus,
            Action::File(FileAction::ResourceDirectory),
        ));
    }
    if context.valid() {
        entries.push(Entry::action(
            FileAction::ImageAsset.key(),
            Lucide::Layers,
            Action::File(FileAction::ImageAsset),
        ));
        if let Some(arkdata) = Entry::submenu(
            "new_menu.arkdata",
            Lucide::Database,
            vec![Entry::action(
                "new_menu.utd",
                Lucide::FileBraces,
                Action::Cloud(CloudKind::ArkDataUtd),
            )],
        ) {
            entries.push(arkdata);
        }
        entries.push(Entry::action(
            "new_menu.cloud_function",
            Lucide::Zap,
            Action::Cloud(CloudKind::Function),
        ));
        entries.push(Entry::action(
            "new_menu.cloud_object",
            Lucide::Table2,
            Action::Cloud(CloudKind::ObjectType),
        ));
        entries.push(Entry::action(
            "new_menu.cloud_data",
            Lucide::Database,
            Action::Cloud(CloudKind::DataEntry),
        ));
    }
    if context.allows(Kind::AvSession)
        && let Some(kit) = Entry::submenu(
            "new_menu.kit",
            Lucide::Puzzle,
            vec![Entry::action(
                "new_menu.avsession",
                Lucide::Volume2,
                Action::Kind(Kind::AvSession),
            )],
        )
    {
        entries.push(kit);
    }
    let locale = store::ui_language().tag().to_owned();
    for view in crate::plugins::templates::module_templates() {
        entries.push(Entry::plugin(
            view.template.title.clone().into(),
            Lucide::Puzzle,
            PluginAction::ModuleTemplate {
                provider: view.provider,
                extension_id: view.extension_id,
            },
        ));
    }
    for view in crate::plugins::templates::file_template_groups() {
        let title: SharedString = view.group.localized_title(&locale).to_owned().into();
        let children = view
            .group
            .templates
            .into_iter()
            .map(|template| {
                let name = template.name;
                Entry::plugin(
                    name.clone().into(),
                    Lucide::FileCode,
                    PluginAction::FileTemplate {
                        provider: view.provider.clone(),
                        extension_id: view.extension_id.clone(),
                        name,
                    },
                )
            })
            .collect();
        if let Some(group) = Entry::dynamic_submenu(title, Lucide::Puzzle, children) {
            entries.push(group);
        }
    }
    entries
}

pub(crate) fn run(entry: &Entry, dir: Option<&str>) {
    if let Some(plugin) = &entry.plugin {
        plugin.clone().run(dir);
    } else if let Some(action) = entry.action {
        action.run(dir);
    }
}
