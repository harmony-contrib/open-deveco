//! Built-in fallbacks. Keep the role until paint so plugin themes can change live.
use std::path::Path;

use nsh_base::theme;
use nsh_core::prelude::AdaptiveColor;
use open_deveco_core::{
    CompletionKind, DiagnosticSeverity, LanguageId, ModuleKind, ProjectDirectoryRole,
    ProjectTemplateKind,
};

use super::Lucide;
use crate::store::{BottomTab, LeftToolTab, RightPanelTab};

pub(crate) const DEVICE_MANAGER_ICON: Lucide = Lucide::TabletSmartphone;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Custom(AdaptiveColor),
    Neutral,
    Accent,
    Code,
    Data,
    Success,
    Warning,
    Error,
}

impl Tone {
    pub(crate) fn color(self) -> AdaptiveColor {
        let key = match self {
            Self::Custom(value) => return value,
            Self::Neutral => return theme().muted_foreground,
            Self::Accent => return theme().ring,
            Self::Error => return theme().destructive,
            Self::Code => "icon-code",
            Self::Data => "icon-data",
            Self::Success => "icon-success",
            Self::Warning => "icon-warning",
        };
        theme().color(key).unwrap_or_else(|| theme().foreground)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IconSpec {
    pub glyph: Lucide,
    pub tone: Tone,
}

fn icon(glyph: Lucide, tone: Tone) -> IconSpec {
    IconSpec { glyph, tone }
}

pub(crate) fn file_icon_for_path(path: &str, lang: Option<LanguageId>) -> IconSpec {
    use Tone::*;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "oh-package.json5" | "oh-package-lock.json5" => return icon(Lucide::Package, Data),
        "module.json5" => return icon(Lucide::Blocks, Accent),
        "app.json5" => return icon(Lucide::AppWindow, Code),
        "build-profile.json5" => return icon(Lucide::FileSliders, Warning),
        "hvigorfile.ts" | "hvigorfile.js" | "hvigorw" | "hvigorw.bat" => {
            return icon(Lucide::Hammer, Success);
        }
        "cmakelists.txt" => return icon(Lucide::DraftingCompass, Accent),
        ".ohpmrc" => return icon(Lucide::FileCog, Data),
        "cargo.toml" | "cargo.lock" => return icon(Lucide::Package, Warning),
        "cjpm.toml" | "cjpm.lock" => return icon(Lucide::Package, Success),
        ".gitignore" | "gitignore" => return icon(Lucide::CircleSlash, Neutral),
        "readme.md" => return icon(Lucide::BookOpen, Accent),
        _ => {}
    }
    let path = Path::new(&lower);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    match ext {
        "idl" | "taihe" => icon(Lucide::Waypoints, Code),
        "cmake" => icon(Lucide::DraftingCompass, Accent),
        "p12" => icon(Lucide::KeyRound, Warning),
        "p7b" | "cer" | "csr" => icon(Lucide::Shield, Success),
        "xml" | "html" | "htm" => icon(Lucide::CodeXml, Data),
        "js" | "mjs" | "cjs" | "jsx" => icon(Lucide::FileCode, Warning),
        "h" | "hh" | "hpp" | "hxx" | "inl" => icon(Lucide::FileCodeCorner, Data),
        "yaml" | "yml" => icon(Lucide::ListTree, Success),
        "toml" | "properties" | "ini" => icon(Lucide::FileCog, Neutral),
        "hap" | "hsp" | "har" | "app" | "hqf" => icon(Lucide::Package, Data),
        "md" | "mdx" => icon(Lucide::FileText, Accent),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" => icon(Lucide::FileImage, Success),
        "svg" => icon(Lucide::PenTool, Data),
        "ttf" | "otf" | "woff" | "woff2" => icon(Lucide::FileType, Code),
        "sh" | "bat" | "ps1" => icon(Lucide::FileTerminal, Success),
        _ => match LanguageId::builtin(path).or(lang) {
            Some(LanguageId::ArkTs) => icon(Lucide::FileCodeCorner, Code),
            Some(LanguageId::Hml) => icon(Lucide::CodeXml, Warning),
            Some(LanguageId::Css) => icon(Lucide::Braces, Accent),
            Some(LanguageId::TypeScript) => icon(Lucide::FileCode, Accent),
            Some(LanguageId::Json5) => icon(Lucide::Braces, Data),
            Some(LanguageId::Cpp) => icon(Lucide::CodeXml, Accent),
            Some(LanguageId::Rust) => icon(Lucide::Cog, Warning),
            Some(LanguageId::Cangjie) => icon(Lucide::Diamond, Success),
            Some(LanguageId::Plugin) => icon(Lucide::FileCode, Neutral),
            _ => icon(Lucide::File, Neutral),
        },
    }
}

pub(crate) fn dir_icon_for_name(name: &str, collapsed: bool) -> IconSpec {
    use Tone::*;
    match name {
        "AppScope" => icon(Lucide::FolderRoot, Code),
        "entry" => icon(Lucide::FolderDot, Accent),
        "resources" | "rawfile" | "resfile" | "media" => icon(Lucide::FolderBookmark, Success),
        "oh_modules" | "node_modules" => icon(Lucide::FolderBox, Warning),
        "build" | "hvigor" | ".hvigor" => icon(Lucide::FolderCog, Warning),
        ".git" => icon(Lucide::FolderGit2, Neutral),
        "ets" => icon(Lucide::FolderCode, Code),
        "cpp" => icon(Lucide::FolderCode, Accent),
        "rust" => icon(Lucide::FolderCode, Warning),
        "ohosTest" => icon(Lucide::FolderDot, Success),
        "cangjie" => icon(Lucide::FolderCode, Success),
        _ if collapsed => icon(Lucide::Folder, Neutral),
        _ => icon(Lucide::FolderOpen, Neutral),
    }
}

/// Semantic module badge: Entry/Feature HAP, HSP, HAR and unloaded modules
/// each get a distinct glyph and tint.
pub(crate) fn module_icon(kind: ModuleKind, unloaded: bool) -> IconSpec {
    use Tone::*;
    if unloaded {
        return icon(Lucide::PackageX, Neutral);
    }
    match kind {
        ModuleKind::Entry => icon(Lucide::AppWindow, Accent),
        ModuleKind::Feature => icon(Lucide::Blocks, Data),
        ModuleKind::Hsp => icon(Lucide::Layers, Success),
        ModuleKind::Har => icon(Lucide::LibraryBig, Warning),
    }
}

/// Directory-root tinting: blue Source, green Test, resource, generated and
/// orange-brown Excluded roots.
pub(crate) fn dir_icon_for_role(role: ProjectDirectoryRole, _collapsed: bool) -> IconSpec {
    use Tone::*;
    match role {
        ProjectDirectoryRole::Source => icon(Lucide::FolderCode, Accent),
        ProjectDirectoryRole::Test => icon(Lucide::FolderDot, Success),
        ProjectDirectoryRole::Resources => icon(Lucide::FolderBookmark, Data),
        ProjectDirectoryRole::Generated => icon(Lucide::FolderCog, Warning),
        ProjectDirectoryRole::Excluded => icon(Lucide::FolderBox, Warning),
    }
}

pub(crate) fn project_icon(kind: Option<ProjectTemplateKind>) -> IconSpec {
    use ProjectTemplateKind::*;
    match kind {
        Some(WebAbility) => icon(Lucide::Globe, Tone::Code),
        Some(CloudProgram) => icon(Lucide::Cloud, Tone::Code),
        Some(ServiceWidget) => icon(Lucide::AppWindow, Tone::Data),
        Some(EmptyAbility) => icon(Lucide::AppWindow, Tone::Code),
        Some(AtomicService) => icon(Lucide::Orbit, Tone::Data),
        Some(NativeCpp) => icon(Lucide::CodeXml, Tone::Accent),
        Some(RustNative) => icon(Lucide::Cog, Tone::Warning),
        Some(CangjieInterop) => icon(Lucide::Diamond, Tone::Success),
        None => icon(Lucide::FolderCode, Tone::Accent),
    }
}

pub(crate) fn resource_icon(kind: &str) -> IconSpec {
    match kind {
        "color" => icon(Lucide::Palette, Tone::Data),
        "media" => icon(Lucide::FileImage, Tone::Success),
        "string" | "plural" => icon(Lucide::CaseSensitive, Tone::Code),
        "float" | "integer" => icon(Lucide::Hash, Tone::Warning),
        _ => icon(Lucide::FileBox, Tone::Accent),
    }
}

pub(crate) fn symbol_icon(kind: CompletionKind) -> IconSpec {
    use CompletionKind::*;
    use Tone::*;
    match kind {
        Class => icon(Lucide::Box, Warning),
        Struct => icon(Lucide::Cuboid, Code),
        Interface => icon(Lucide::Waypoints, Success),
        Function => icon(Lucide::SquareFunction, Data),
        Method => icon(Lucide::Tangent, Data),
        Property => icon(Lucide::Braces, Accent),
        Variable => icon(Lucide::Variable, Code),
        Keyword => icon(Lucide::KeyRound, Warning),
        Snippet => icon(Lucide::SquareCode, Success),
        Text => icon(Lucide::CaseSensitive, Neutral),
    }
}

pub(crate) fn outline_icon(kind: &str) -> IconSpec {
    use CompletionKind::*;
    // The scanner prefixes declarations with decorators, e.g. "@Entry @Component struct".
    let last = kind.split_whitespace().next_back().unwrap_or_default();
    symbol_icon(match last.to_ascii_lowercase().as_str() {
        "class" => Class,
        "struct" => Struct,
        "interface" | "trait" => Interface,
        "function" | "fn" => Function,
        "method" | "@builder" | "constructor" => Method,
        "constant" => return icon(Lucide::Hash, Tone::Code),
        "enummember" => return icon(Lucide::ListOrdered, Tone::Data),
        "type" => return icon(Lucide::Box, Tone::Code),
        "property" | "field" | "key" => Property,
        "variable" | "const" | "let" => Variable,
        "enum" => return icon(Lucide::ListOrdered, Tone::Warning),
        "module" | "namespace" => return icon(Lucide::Blocks, Tone::Accent),
        "component" | "container" => return icon(Lucide::LayoutGrid, Tone::Accent),
        _ if last.starts_with('@') => Property,
        _ => Text,
    })
}

pub(crate) fn diagnostic_icon(severity: DiagnosticSeverity) -> (IconSpec, &'static str) {
    use DiagnosticSeverity::*;
    match severity {
        Error => (icon(Lucide::CircleX, Tone::Error), "panels.sev_err"),
        Warning => (
            icon(Lucide::TriangleExclamationPoint, Tone::Warning),
            "panels.sev_warn",
        ),
        Information => (icon(Lucide::Info, Tone::Accent), "panels.sev_info"),
        Hint => (icon(Lucide::Lightbulb, Tone::Success), "panels.sev_hint"),
    }
}

impl LeftToolTab {
    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::Project => Lucide::FolderTree,
            Self::Bookmarks => Lucide::Bookmark,
            Self::Cloud => Lucide::Cloud,
            Self::Resource => Lucide::LayoutGrid,
            Self::Structure => Lucide::ListTree,
            Self::Search => Lucide::SearchCode,
            Self::Git => Lucide::GitCommitHorizontal,
            Self::ProgrammingAgent => Lucide::SquareCode,
            Self::OhpmIndex => Lucide::PackageSearch,
        }
    }
}

impl RightPanelTab {
    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::QuickStart => Lucide::LayoutGrid,
            Self::Kits => Lucide::Puzzle,
            Self::Notifications => Lucide::Bell,
            Self::Assistant => Lucide::Sparkles,
            Self::ApplicationAgent => Lucide::Bot,
            Self::DeviceFiles => Lucide::Smartphone,
            Self::Hierarchy => Lucide::GitBranch,
            Self::IncludeHierarchy => Lucide::FileCodeCorner,
            Self::ApiReference => Lucide::BookOpen,
            Self::Documentation => Lucide::FileText,
            Self::Previewer => Lucide::Eye,
            Self::GraphicsProfiler => Lucide::Clapperboard,
            Self::Simulator => Lucide::Gamepad2,
            Self::Database => Lucide::Database,
            Self::Hvigor => Lucide::Layers,
            Self::Inspector => Lucide::ScanEye,
            Self::AppAnalyzer => Lucide::Activity,
            Self::Obfuscation => Lucide::Braces,
        }
    }
}

impl BottomTab {
    pub(crate) fn icon(self) -> Lucide {
        match self {
            Self::BuildOutput => Lucide::Hammer,
            Self::Run => Lucide::Play,
            Self::Problems => Lucide::CircleExclamationPoint,
            Self::CodeLinter => Lucide::CodeXml,
            Self::CodeScanner => Lucide::ScanSearch,
            Self::ScreenMirroring => Lucide::MonitorSmartphone,
            Self::HiLog => Lucide::ScrollText,
            Self::PreviewerLog => Lucide::FileTerminal,
            Self::Inspector => Lucide::ScanEye,
            Self::UiGeneration => Lucide::WandSparkles,
            Self::Profiler => Lucide::Gauge,
            Self::SimulatorProfiler => Lucide::Cpu,
            Self::Operation => Lucide::ChartLine,
            Self::Requestor => Lucide::Send,
            Self::Debug => Lucide::Bug,
            Self::Terminal => Lucide::SquareTerminal,
            Self::References => Lucide::Link,
            Self::Git => Lucide::GitGraph,
            Self::ApiChange => Lucide::Scan,
            Self::MigrateAssistant => Lucide::Replace,
            Self::Reports => Lucide::ListChecks,
            Self::Tests => Lucide::FlaskConical,
            Self::Todo => Lucide::SquareCheck,
            Self::Find => Lucide::Search,
            Self::Services => Lucide::ServerCog,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_icon_for_path_prefers_manifests_and_handles_mixed_case() {
        for (path, glyph) in [
            ("entry/oh-package.json5", Lucide::Package),
            (r"entry\src\main\module.json5", Lucide::Blocks),
            ("AppScope/app.json5", Lucide::AppWindow),
            ("build-profile.json5", Lucide::FileSliders),
            ("hvigorfile.ts", Lucide::Hammer),
            ("CMakeLists.txt", Lucide::DraftingCompass),
            ("Cargo.toml", Lucide::Package),
            ("cjpm.toml", Lucide::Package),
            (".gitignore", Lucide::CircleSlash),
            ("readme.MD", Lucide::BookOpen),
        ] {
            assert_eq!(
                file_icon_for_path(path, Some(LanguageId::PlainText)).glyph,
                glyph,
                "{path}"
            );
        }
        assert_eq!(
            file_icon_for_path("untitled", Some(LanguageId::Rust)),
            file_icon_for_path("lib.rs", None)
        );
        let mut seen = Vec::new();
        for path in [
            "Page.ETS",
            "app.ts",
            "app.js",
            "init.cpp",
            "lib.H",
            "lib.rs",
            "lib.cj",
            "colors.json5",
            "data.yml",
            "guide.md",
            "logo.PNG",
            "logo.svg",
            "ui.woff2",
            "other",
        ] {
            let spec = file_icon_for_path(path, None);
            assert!(!seen.contains(&spec), "ambiguous file icon for {path}");
            seen.push(spec);
        }
    }

    #[test]
    fn dir_icon_for_name_distinguishes_ohos_folders_and_open_state() {
        assert_eq!(dir_icon_for_name("other", true).glyph, Lucide::Folder);
        assert_eq!(dir_icon_for_name("other", false).glyph, Lucide::FolderOpen);
        let mut seen = Vec::new();
        for name in [
            "AppScope",
            "entry",
            "resources",
            "oh_modules",
            "build",
            ".git",
            "ets",
            "cpp",
        ] {
            let spec = dir_icon_for_name(name, true);
            assert!(!seen.contains(&spec), "ambiguous folder icon for {name}");
            assert_ne!(spec.glyph, Lucide::Folder);
            seen.push(spec);
        }
    }

    #[test]
    fn harmony_toolchain_and_signing_files_use_semantic_roles() {
        for (path, expected) in [
            ("src/echo.idl", Lucide::Waypoints),
            ("api\\Hello.Taihe", Lucide::Waypoints),
            ("Build.cmake", Lucide::DraftingCompass),
            ("hvigorfile.js", Lucide::Hammer),
            ("hvigorw", Lucide::Hammer),
            ("cert.P12", Lucide::KeyRound),
            ("profile.p7b", Lucide::Shield),
            ("public.cer", Lucide::Shield),
            ("request.csr", Lucide::Shield),
            (".ohpmrc", Lucide::FileCog),
            ("manifest.xml", Lucide::CodeXml),
            ("index.html", Lucide::CodeXml),
            ("Cargo.lock", Lucide::Package),
            ("cjpm.lock", Lucide::Package),
        ] {
            assert_eq!(file_icon_for_path(path, None).glyph, expected, "{path}");
        }
        for dir in ["ohosTest", "rust", "resfile"] {
            assert_eq!(dir_icon_for_name(dir, true), dir_icon_for_name(dir, false));
        }
        for kind in ["constant", "constructor", "enumMember", "trait", "type"] {
            assert_ne!(outline_icon(kind), symbol_icon(CompletionKind::Text));
        }
    }

    #[test]
    fn symbol_icon_matches_decorated_outline_and_workspace_symbols() {
        for (name, kind) in [
            ("@Entry @Component struct", CompletionKind::Struct),
            ("class", CompletionKind::Class),
            ("interface", CompletionKind::Interface),
            ("@Builder method", CompletionKind::Method),
            ("@State", CompletionKind::Property),
            ("Function", CompletionKind::Function),
            ("variable", CompletionKind::Variable),
        ] {
            assert_eq!(outline_icon(name), symbol_icon(kind));
        }
        assert_ne!(outline_icon("enum"), outline_icon("module"));
        assert_ne!(outline_icon("method"), outline_icon("function"));
    }

    #[test]
    fn each_tool_has_a_distinct_glyph() {
        let mut seen = vec![
            crate::icons::DEVICE_MANAGER_ICON,
            Lucide::Package,
            Lucide::Blocks,
            Lucide::ShieldCheck,
        ];
        for glyph in BottomTab::ALL
            .map(BottomTab::icon)
            .into_iter()
            .chain(
                [
                    LeftToolTab::Project,
                    LeftToolTab::Resource,
                    LeftToolTab::Structure,
                    LeftToolTab::Search,
                    LeftToolTab::Git,
                    LeftToolTab::ProgrammingAgent,
                    LeftToolTab::OhpmIndex,
                ]
                .map(LeftToolTab::icon),
            )
            .chain(
                [
                    RightPanelTab::Hierarchy,
                    RightPanelTab::IncludeHierarchy,
                    RightPanelTab::Notifications,
                    RightPanelTab::Assistant,
                    RightPanelTab::ApplicationAgent,
                    RightPanelTab::Database,
                    RightPanelTab::Hvigor,
                    RightPanelTab::DeviceFiles,
                    RightPanelTab::Previewer,
                    RightPanelTab::GraphicsProfiler,
                    RightPanelTab::Simulator,
                    RightPanelTab::AppAnalyzer,
                    RightPanelTab::Obfuscation,
                ]
                .map(RightPanelTab::icon),
            )
        {
            assert!(!seen.contains(&glyph), "a tool reuses another tool's icon");
            seen.push(glyph);
        }
    }
    #[test]
    fn module_and_directory_roles_are_semantically_distinct() {
        let modules = [
            module_icon(ModuleKind::Entry, false),
            module_icon(ModuleKind::Feature, false),
            module_icon(ModuleKind::Hsp, false),
            module_icon(ModuleKind::Har, false),
            module_icon(ModuleKind::Entry, true),
        ];
        for (i, spec) in modules.iter().enumerate() {
            assert_ne!(spec.glyph, Lucide::Folder);
            for other in &modules[i + 1..] {
                assert_ne!(spec, other, "module icons must be distinguishable");
            }
        }
        let roles = [
            dir_icon_for_role(ProjectDirectoryRole::Source, true),
            dir_icon_for_role(ProjectDirectoryRole::Test, true),
            dir_icon_for_role(ProjectDirectoryRole::Resources, true),
            dir_icon_for_role(ProjectDirectoryRole::Generated, true),
            dir_icon_for_role(ProjectDirectoryRole::Excluded, true),
        ];
        for (i, spec) in roles.iter().enumerate() {
            assert_ne!(spec.tone, Tone::Neutral);
            for other in &roles[i + 1..] {
                assert_ne!(spec, other, "directory roles must be distinguishable");
            }
        }
        assert_eq!(ModuleKind::Feature.badge(), "Feature");
        assert_eq!(ModuleKind::Hsp.tree_label(), "Shared (HSP)");
    }
}
