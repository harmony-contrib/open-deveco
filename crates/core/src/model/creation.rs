//! Project creation settings shared by the wizard, template catalog and scaffolder.
use super::ProjectTemplateKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectModel {
    #[default]
    Stage,
    Fa,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectDevice {
    Phone,
    Tablet,
    TwoInOne,
    Car,
    Wearable,
    Tv,
}

impl ProjectDevice {
    pub const ALL: [Self; 6] = [
        Self::Phone,
        Self::Tablet,
        Self::TwoInOne,
        Self::Car,
        Self::Wearable,
        Self::Tv,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Tablet => "tablet",
            Self::TwoInOne => "2in1",
            Self::Car => "car",
            Self::Wearable => "wearable",
            Self::Tv => "tv",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOptions {
    pub arkui_x: Option<crate::arkui_x::ArkUiXPlatforms>,
    /// Optional final path component for a custom save location.
    pub directory_name: Option<String>,
    pub module_name: String,
    /// Hvigor product runtime (HarmonyOS or OpenHarmony).
    pub runtime_os: String,
    pub model_version: String,
    pub hypium_version: String,
    pub compile_sdk: String,
    pub compatible_sdk: String,
    pub model: ProjectModel,
    pub device_types: Vec<ProjectDevice>,
    pub cpp_std: u8,
    pub node_version: Option<String>,
    pub cangjie_version: String,
    /// A catalog preset can customize the welcome text, never source code.
    pub greeting: Option<String>,
}

impl Default for ProjectOptions {
    fn default() -> Self {
        Self {
            arkui_x: None,
            directory_name: None,
            module_name: "entry".into(),
            runtime_os: "HarmonyOS".into(),
            model_version: "5.0.0".into(),
            hypium_version: "1.0.19".into(),
            compile_sdk: "5.0.0(12)".into(),
            compatible_sdk: "5.0.0(12)".into(),
            model: ProjectModel::Stage,
            device_types: vec![ProjectDevice::Phone],
            cpp_std: 17,
            node_version: None,
            cangjie_version: "0.53.13".into(),
            greeting: None,
        }
    }
}

/// Catalog entries select a trusted generator and supply declarative defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTemplateMeta {
    pub id: String,
    pub name: String,
    pub description: String,
    pub template: ProjectTemplateKind,
    pub devices: Vec<ProjectDevice>,
    pub source: String,
    pub greeting: Option<String>,
}

impl ProjectTemplateMeta {
    pub fn atomic(&self) -> bool {
        self.template == ProjectTemplateKind::AtomicService
    }
    pub fn icon_id(&self) -> &'static str {
        self.template.id()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectInputError {
    Name,
    Bundle,
    Location,
    Occupied,
    Module,
    Sdk,
    Devices,
    Model,
    Version,
}

/// A build-profile value supported by the SDK, with its underlying API level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSdkVersion {
    pub api: u32,
    pub version: String,
    pub installed: bool,
}

impl ProjectSdkVersion {
    pub fn valid_version(text: &str) -> bool {
        text.len() <= 32
            && text
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }

    /// Parse a numeric API, a release such as 6.1.1(24), or a unified 26+ version.
    pub fn parse_api(text: &str) -> Option<u32> {
        let n = if let Some((release, suffix)) = text.split_once('(') {
            if !Self::valid_version(release) {
                return None;
            }
            suffix.strip_suffix(')')?
        } else if text.contains('.') && Self::valid_version(text) {
            let major = text.split('.').next()?.parse::<u32>().ok()?;
            return (26..1000).contains(&major).then_some(major);
        } else {
            text
        };
        if n.len() > 3 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok()
    }
}
