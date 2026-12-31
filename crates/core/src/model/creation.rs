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
    /// C++ standard for Native C++ projects; zero selects the toolchain default.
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
            cpp_std: Self::CPP_STANDARD_DEFAULT,
            node_version: None,
            cangjie_version: "0.53.13".into(),
            greeting: None,
        }
    }
}

impl ProjectOptions {
    /// Toolchain default C++ standard: generation omits forced standard flags.
    pub const CPP_STANDARD_DEFAULT: u8 = 0;
    /// Standards offered by the Native C++ wizard, starting with the toolchain default.
    pub const CPP_STANDARD_CHOICES: [u8; 6] = [Self::CPP_STANDARD_DEFAULT, 11, 14, 17, 20, 23];

    /// Whether `standard` is the toolchain default or an explicit supported standard.
    pub const fn is_supported_cpp_standard(standard: u8) -> bool {
        matches!(standard, 0 | 11 | 14 | 17 | 20 | 23)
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

/// Device share of one API level in a trusted distribution snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiVersionShare {
    pub api: u32,
    /// Percentage of devices running this API level, from `0.0` to `100.0`.
    pub share_percent: f64,
}

/// Optional device distribution snapshot supplied by a trusted source.
///
/// Open-DevEco never invents shares: hosts may return a cached snapshot with
/// explicit provenance, otherwise the wizard shows the minimum requirement only.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiVersionDistribution {
    pub runtime_os: String,
    pub source: String,
    pub updated_at: String,
    pub shares: Vec<ApiVersionShare>,
}

impl ApiVersionDistribution {
    /// A snapshot is usable only when provenance, update time and shares are
    /// complete and internally consistent for the requested runtime.
    pub fn is_trusted_for(&self, runtime_os: &str) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        self.runtime_os.eq_ignore_ascii_case(runtime_os)
            && !self.source.trim().is_empty()
            && !self.updated_at.trim().is_empty()
            && !self.shares.is_empty()
            && self.shares.iter().all(|share| {
                share.api >= 4
                    && share.share_percent.is_finite()
                    && (0.0..=100.0).contains(&share.share_percent)
                    && seen.insert(share.api)
            })
            && self
                .shares
                .iter()
                .map(|share| share.share_percent)
                .sum::<f64>()
                <= 100.5
    }

    /// Percentage of devices running the selected minimum API level or newer.
    pub fn coverage_percent(&self, min_api: u32) -> f64 {
        self.shares
            .iter()
            .filter(|share| share.api >= min_api)
            .map(|share| share.share_percent)
            .sum::<f64>()
            .clamp(0.0, 100.0)
    }
}

/// ArkTS keywords and framework base identifiers reserved by Stage scaffolding.
pub const RESERVED_SCAFFOLD_IDENTIFIERS: &[&str] = &[
    "default",
    "class",
    "struct",
    "import",
    "export",
    "function",
    "new",
    "return",
    "var",
    "let",
    "const",
    "this",
    "extends",
    "enum",
    "interface",
    "static",
    "super",
    "null",
    "true",
    "false",
    "AbilityStage",
    "NavDestination",
    "UIAbility",
    "FormExtensionAbility",
    "Component",
    "Entry",
];

/// Scaffold target category for identifier and template-symbol conflict checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaffoldIdentifierKind {
    Standard,
    NavigationPage,
    StartupTask,
    ExtensionAbility(super::ExtensionAbilityTemplateKind),
}

/// Failure reason returned when validating a scaffold identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaffoldIdentifierError {
    InvalidFormat,
    ReservedKeyword,
}

/// Validate a Stage scaffold identifier against format rules and reserved ArkTS/template symbols.
pub fn validate_scaffold_identifier(name: &str) -> Result<(), ScaffoldIdentifierError> {
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(ScaffoldIdentifierError::InvalidFormat);
    }
    if RESERVED_SCAFFOLD_IDENTIFIERS.contains(&name) {
        return Err(ScaffoldIdentifierError::ReservedKeyword);
    }
    Ok(())
}

/// Validate a scaffold identifier including template-specific imported symbol conflicts.
pub fn validate_scaffold_identifier_for(
    name: &str,
    kind: ScaffoldIdentifierKind,
) -> Result<(), ScaffoldIdentifierError> {
    validate_scaffold_identifier(name)?;
    match kind {
        ScaffoldIdentifierKind::Standard => Ok(()),
        ScaffoldIdentifierKind::NavigationPage => {
            if matches!(name, "Builder" | "Object" | "Text") {
                return Err(ScaffoldIdentifierError::ReservedKeyword);
            }
            Ok(())
        }
        ScaffoldIdentifierKind::StartupTask => {
            if name.len() < 2 {
                return Err(ScaffoldIdentifierError::InvalidFormat);
            }
            if matches!(
                name,
                "StartupTask"
                    | "StartupConfigEntry"
                    | "AppStartupConfig"
                    | "common"
                    | "Promise"
                    | "Object"
            ) {
                return Err(ScaffoldIdentifierError::ReservedKeyword);
            }
            Ok(())
        }
        ScaffoldIdentifierKind::ExtensionAbility(extension) => {
            if name == extension.class_name()
                || matches!(
                    name,
                    "Want"
                        | "UIExtensionContentSession"
                        | "workScheduler"
                        | "LocalStorage"
                        | "common"
                )
            {
                return Err(ScaffoldIdentifierError::ReservedKeyword);
            }
            Ok(())
        }
    }
}

/// Hvigor target name reserved for on-device instrumented test builds.
pub const RESERVED_MODULE_TARGET: &str = "ohosTest";

/// Failure reason returned when validating a Stage module build target name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleTargetError {
    Empty,
    InvalidFormat,
    ReservedOhosTest,
}

/// Failure reason returned when validating a Stage scaffold relative directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaffoldDirectoryError {
    NonRelative,
    HiddenSegment,
    Whitespace,
    DisallowedCharacters,
    InvalidFormat,
}

fn validate_directory_segment(segment: &str) -> Result<(), ScaffoldDirectoryError> {
    if segment.starts_with('.') {
        return Err(ScaffoldDirectoryError::HiddenSegment);
    }
    if segment.trim() != segment {
        return Err(ScaffoldDirectoryError::Whitespace);
    }
    if segment.contains(['\\', ':', '\n', '\r', '\'', '"']) {
        return Err(ScaffoldDirectoryError::DisallowedCharacters);
    }
    Ok(())
}

/// Validate a Stage scaffold directory `Path` against relative and segment rules.
pub fn validate_scaffold_directory_path(
    dir: &std::path::Path,
) -> Result<String, ScaffoldDirectoryError> {
    let mut parts = Vec::new();
    for component in dir.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(ScaffoldDirectoryError::NonRelative);
        };
        let segment = name.to_str().ok_or(ScaffoldDirectoryError::InvalidFormat)?;
        validate_directory_segment(segment)?;
        parts.push(segment);
    }
    Ok(parts.join("/"))
}

/// Validate a user-entered Stage scaffold relative directory string before submit.
pub fn validate_scaffold_directory(raw: &str) -> Result<String, ScaffoldDirectoryError> {
    if raw.trim() != raw {
        return Err(ScaffoldDirectoryError::Whitespace);
    }
    if raw.contains(['\\', ':', '\n', '\r', '\'', '"']) {
        return Err(ScaffoldDirectoryError::DisallowedCharacters);
    }
    if raw.split('/').any(|segment| matches!(segment, "." | "..")) {
        return Err(ScaffoldDirectoryError::NonRelative);
    }
    validate_scaffold_directory_path(std::path::Path::new(raw))
}

/// Validate a Stage module business target name against allowed characters and reserved `ohosTest`.
pub fn validate_module_target(target: &str) -> Result<(), ModuleTargetError> {
    if target.is_empty() {
        return Err(ModuleTargetError::Empty);
    }
    if target == RESERVED_MODULE_TARGET {
        return Err(ModuleTargetError::ReservedOhosTest);
    }
    if !target
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(ModuleTargetError::InvalidFormat);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_cpp_standard_defaults_to_the_toolchain_and_accepts_explicit_choices() {
        let options = ProjectOptions::default();
        assert_eq!(options.cpp_std, ProjectOptions::CPP_STANDARD_DEFAULT);
        assert_eq!(
            ProjectOptions::CPP_STANDARD_CHOICES,
            [0, 11, 14, 17, 20, 23]
        );
        for standard in ProjectOptions::CPP_STANDARD_CHOICES {
            assert!(ProjectOptions::is_supported_cpp_standard(standard));
        }
        for rejected in [1, 10, 15, 18, 24, 99, u8::MAX] {
            assert!(!ProjectOptions::is_supported_cpp_standard(rejected));
        }
    }

    #[test]
    fn scaffold_identifier_rules_reject_invalid_formats_and_reserved_symbols() {
        assert_eq!(validate_scaffold_identifier("HomePage"), Ok(()),);
        assert_eq!(validate_scaffold_identifier("User_1"), Ok(()),);
        assert_eq!(
            validate_scaffold_identifier(""),
            Err(ScaffoldIdentifierError::InvalidFormat)
        );
        assert_eq!(
            validate_scaffold_identifier("1Page"),
            Err(ScaffoldIdentifierError::InvalidFormat)
        );
        assert_eq!(
            validate_scaffold_identifier("_Page"),
            Err(ScaffoldIdentifierError::InvalidFormat)
        );
        assert_eq!(
            validate_scaffold_identifier("my-page"),
            Err(ScaffoldIdentifierError::InvalidFormat)
        );
        for reserved in ["class", "Component", "Entry", "default", "UIAbility"] {
            assert_eq!(
                validate_scaffold_identifier(reserved),
                Err(ScaffoldIdentifierError::ReservedKeyword),
                "expected reserved rejection for {reserved}"
            );
        }
    }

    #[test]
    fn api_distribution_requires_trusted_provenance_and_consistent_shares() {
        let mut snapshot = ApiVersionDistribution {
            runtime_os: "HarmonyOS".into(),
            source: "Huawei Device Analytics".into(),
            updated_at: "2026-01-15".into(),
            shares: vec![
                ApiVersionShare {
                    api: 10,
                    share_percent: 45.0,
                },
                ApiVersionShare {
                    api: 12,
                    share_percent: 40.0,
                },
                ApiVersionShare {
                    api: 9,
                    share_percent: 10.0,
                },
            ],
        };
        assert!(snapshot.is_trusted_for("HarmonyOS"));
        assert!(!snapshot.is_trusted_for("OpenHarmony"));
        assert_eq!(snapshot.coverage_percent(10), 85.0);
        assert_eq!(snapshot.coverage_percent(12), 40.0);
        assert_eq!(snapshot.coverage_percent(9), 95.0);

        let mut untrusted = snapshot.clone();
        untrusted.source = "  ".into();
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        let mut untrusted = snapshot.clone();
        untrusted.updated_at.clear();
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        let mut untrusted = snapshot.clone();
        untrusted.shares.clear();
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        let mut untrusted = snapshot.clone();
        untrusted.shares.push(ApiVersionShare {
            api: 10,
            share_percent: 5.0,
        });
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        let mut untrusted = snapshot.clone();
        untrusted.shares[0].share_percent = f64::NAN;
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        let mut untrusted = snapshot.clone();
        untrusted.shares.push(ApiVersionShare {
            api: 11,
            share_percent: 20.0,
        });
        assert!(!untrusted.is_trusted_for("HarmonyOS"));
        snapshot.runtime_os = "openharmony".into();
        assert!(snapshot.is_trusted_for("OpenHarmony"));
        assert!(!snapshot.is_trusted_for("HarmonyOS"));
    }

    #[test]
    fn scaffold_identifier_kind_enforces_template_specific_conflicts() {
        assert_eq!(
            validate_scaffold_identifier_for("Builder", ScaffoldIdentifierKind::Standard),
            Ok(())
        );
        assert_eq!(
            validate_scaffold_identifier_for("Builder", ScaffoldIdentifierKind::NavigationPage),
            Err(ScaffoldIdentifierError::ReservedKeyword)
        );
        assert_eq!(
            validate_scaffold_identifier_for("A", ScaffoldIdentifierKind::StartupTask),
            Err(ScaffoldIdentifierError::InvalidFormat)
        );
        assert_eq!(
            validate_scaffold_identifier_for("Promise", ScaffoldIdentifierKind::StartupTask),
            Err(ScaffoldIdentifierError::ReservedKeyword)
        );
        assert_eq!(
            validate_scaffold_identifier_for(
                "Want",
                ScaffoldIdentifierKind::ExtensionAbility(
                    super::super::ExtensionAbilityTemplateKind::EmbeddedUi
                )
            ),
            Err(ScaffoldIdentifierError::ReservedKeyword)
        );
        assert_eq!(
            validate_scaffold_identifier_for(
                "BackupExtensionAbility",
                ScaffoldIdentifierKind::ExtensionAbility(
                    super::super::ExtensionAbilityTemplateKind::Backup
                )
            ),
            Err(ScaffoldIdentifierError::ReservedKeyword)
        );
    }

    #[test]
    fn module_target_validation_rejects_empty_invalid_and_reserved_ohos_test() {
        assert_eq!(validate_module_target("default"), Ok(()));
        assert_eq!(validate_module_target("lite-1_2"), Ok(()));
        assert_eq!(validate_module_target(""), Err(ModuleTargetError::Empty));
        assert_eq!(
            validate_module_target("ohosTest"),
            Err(ModuleTargetError::ReservedOhosTest)
        );
        assert_eq!(
            validate_module_target("ohosTest "),
            Err(ModuleTargetError::InvalidFormat)
        );
        assert_eq!(
            validate_module_target("bad target"),
            Err(ModuleTargetError::InvalidFormat)
        );
    }

    #[test]
    fn scaffold_directory_validation_rejects_hidden_whitespace_quotes_and_non_relative() {
        assert_eq!(validate_scaffold_directory(""), Ok(String::new()));
        assert_eq!(validate_scaffold_directory("pages"), Ok("pages".into()));
        assert_eq!(
            validate_scaffold_directory("pages/shop/v1.0"),
            Ok("pages/shop/v1.0".into())
        );

        for hidden in [".private", "pages/.tmp", ".git/sub", "..hidden"] {
            assert_eq!(
                validate_scaffold_directory(hidden),
                Err(ScaffoldDirectoryError::HiddenSegment),
                "expected hidden segment rejection for {hidden:?}"
            );
        }
        for spaced in [
            " pages",
            "pages ",
            "   ",
            "pages /sub",
            "pages/ ",
            "pages\t",
        ] {
            assert_eq!(
                validate_scaffold_directory(spaced),
                Err(ScaffoldDirectoryError::Whitespace),
                "expected whitespace rejection for {spaced:?}"
            );
        }
        for bad_chars in [
            "\"pages\"",
            "'pages'",
            "pages'sub",
            "pages:sub",
            "pages\\sub",
            "pages\nsub",
        ] {
            assert_eq!(
                validate_scaffold_directory(bad_chars),
                Err(ScaffoldDirectoryError::DisallowedCharacters),
                "expected disallowed character rejection for {bad_chars:?}"
            );
        }
        for non_rel in [".", "./pages", "pages/.", "pages/..", "../outside", "/tmp"] {
            assert_eq!(
                validate_scaffold_directory(non_rel),
                Err(ScaffoldDirectoryError::NonRelative),
                "expected non-relative rejection for {non_rel:?}"
            );
        }
    }
}
