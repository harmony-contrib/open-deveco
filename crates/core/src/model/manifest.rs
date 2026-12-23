//! Service widget scaffolds and the form editor for Stage project files.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WidgetTemplate {
    ControlButton,
    ControlSearch,
    #[default]
    HelloWorld,
    Image,
    Immersive,
    List,
    MusicControl,
}

#[derive(Clone, Debug, Default)]
pub struct NewWidgetConfig {
    pub module: String,
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub ability: String,
    pub dynamic: bool,
    pub javascript: bool,
    pub template: WidgetTemplate,
    pub dimensions: Vec<String>,
    pub default_dimension: String,
    /// Standalone widgets live in a shared library HSP module and are
    /// referenced by a host module through `formWidgetModule`.
    pub standalone: bool,
    /// Host entry/feature module for a standalone widget library.
    pub host_module: Option<String>,
}

impl NewWidgetConfig {
    pub const DIMENSIONS: [&'static str; 5] = ["1*2", "2*2", "2*4", "4*4", "6*4"];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestKind {
    App,
    Module,
    Form,
    Router,
    MainPages,
    Startup,
    InsightIntent,
    Hvigor,
    BuildOption,
    SysCap,
}
impl ManifestKind {
    pub fn for_path(path: &std::path::Path) -> Option<Self> {
        Some(match path.file_name()?.to_str()? {
            "app.json5" => Self::App,
            "module.json5" => Self::Module,
            "form_config.json" => Self::Form,
            "router_map.json" => Self::Router,
            "main_pages.json" => Self::MainPages,
            "startup_config.json" => Self::Startup,
            "insight_intent.json" => Self::InsightIntent,
            "hvigor-config.json5" => Self::Hvigor,
            "build-profile.json5" => Self::BuildOption,
            "syscap.json" => Self::SysCap,
            s if s.starts_with("form_config_") && s.ends_with(".json") => Self::Form,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ManifestCatalog {
    /// Permission name to SDK-defined grant mode. Applications cannot override it.
    pub permissions: BTreeMap<String, String>,
    pub reasons: Vec<String>,
    /// Capability to the device families declaring it.
    pub capabilities: BTreeMap<String, Vec<String>>,
    pub devices: Vec<String>,
}
