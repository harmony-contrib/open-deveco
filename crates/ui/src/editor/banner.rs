//! Editor-pane notification banners. Provider selection is a pure function of
//! the active document and workspace state; the UI renders compact single-line
//! rows with semantic theme colors and session/persistent dismissal.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use nsh_base::{button, theme};
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity};

use crate::controls::{hint_tooltip, icon_button, lucide_icon};
use crate::i18n::tr;
use crate::icons::Lucide;

pub(crate) const LARGE_FILE_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_STACKED: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BannerLevel {
    Info,
    Warning,
    Error,
}

impl BannerLevel {
    pub(crate) fn role(self) -> &'static str {
        match self {
            Self::Info => "hilog-info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    fn background_opacity(self) -> f32 {
        match self {
            Self::Info => 0.08,
            Self::Warning | Self::Error => 0.10,
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Info => Lucide::Info,
            Self::Warning => Lucide::TriangleExclamationPoint,
            Self::Error => Lucide::CircleX,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BannerProvider {
    DiskConflict,
    SyncFailed,
    CompileError,
    ConfigFileChanged,
    PackageLockChanged,
    CmakeChanged,
    Plugin,
    ParseFailed,
    CppAttachSources,
    ClangTidy,
    LargeFile,
    ResourceEditor,
    SdkFile,
    OhModulesReadonly,
    GeneratedFile,
    LockedFile,
    ReadonlyFile,
}

impl BannerProvider {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::DiskConflict => "disk-conflict",
            Self::SyncFailed => "sync-failed",
            Self::CompileError => "compile-error",
            Self::ConfigFileChanged => "config-file-changed",
            Self::PackageLockChanged => "package-lock-changed",
            Self::CmakeChanged => "cmake-changed",
            Self::Plugin => "plugin",
            Self::ParseFailed => "parse-failed",
            Self::CppAttachSources => "cpp-attach-sources",
            Self::ClangTidy => "clang-tidy",
            Self::LargeFile => "large-file",
            Self::ResourceEditor => "resource-editor",
            Self::SdkFile => "sdk-file",
            Self::OhModulesReadonly => "oh-modules",
            Self::GeneratedFile => "generated-file",
            Self::LockedFile => "locked-file",
            Self::ReadonlyFile => "readonly-file",
        }
    }

    fn priority(self) -> u8 {
        match self {
            Self::DiskConflict => 5,
            Self::SyncFailed => 8,
            Self::CompileError => 10,
            Self::CppAttachSources => 15,
            Self::ConfigFileChanged => 20,
            Self::PackageLockChanged => 25,
            Self::CmakeChanged => 30,
            Self::Plugin => 35,
            Self::ParseFailed => 40,
            Self::LargeFile => 50,
            Self::ResourceEditor => 55,
            Self::ClangTidy => 60,
            Self::SdkFile => 65,
            Self::OhModulesReadonly => 66,
            Self::GeneratedFile => 67,
            Self::LockedFile => 68,
            Self::ReadonlyFile => 69,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ResourceKind {
    String,
    Color,
}

impl ResourceKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Color => "color",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResourceTarget {
    pub directory: PathBuf,
    pub kind: ResourceKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BannerActionKind {
    SyncNow,
    OpenLogs,
    OpenProjectStructure,
    IgnoreConfigChanges(PathBuf),
    ReloadCmake(PathBuf),
    OpenResourceMatrix(ResourceTarget),
    OpenTranslationsEditor(PathBuf),
    NavigateToSource(PathBuf),
    ToggleSimpleHighlighting(PathBuf),
    AiFix(Diagnostic),
    OpenProblems,
    OpenClangdSettings,
    AttachSources(String),
    UnlockFile(PathBuf),
    Plugin { plugin_id: String, command: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BannerAction {
    pub id: String,
    pub label_key: &'static str,
    pub label_literal: Option<String>,
    pub kind: BannerActionKind,
}

impl BannerAction {
    fn new(id: &'static str, label_key: &'static str, kind: BannerActionKind) -> Self {
        Self {
            id: id.to_owned(),
            label_key,
            label_literal: None,
            kind,
        }
    }

    pub(crate) fn plugin(id: String, label: String, plugin_id: String, command: String) -> Self {
        Self {
            id,
            label_key: "",
            label_literal: Some(label),
            kind: BannerActionKind::Plugin { plugin_id, command },
        }
    }

    fn label(&self) -> SharedString {
        if let Some(literal) = &self.label_literal {
            SharedString::from(literal.clone())
        } else {
            SharedString::from(nsh_core::t!(self.label_key).to_string())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BannerMessage {
    pub key: &'static str,
    pub arg: Option<String>,
    pub literal: Option<String>,
}

impl BannerMessage {
    fn new(key: &'static str, arg: Option<String>) -> Self {
        Self {
            key,
            arg,
            literal: None,
        }
    }

    fn from_literal(text: String) -> Self {
        Self {
            key: "",
            arg: None,
            literal: Some(text),
        }
    }

    pub(crate) fn resolve(&self) -> SharedString {
        if let Some(literal) = &self.literal {
            return SharedString::from(literal.clone());
        }
        let text = nsh_core::t!(self.key).to_string();
        match &self.arg {
            Some(arg) => text.replace("%{arg}", arg).into(),
            None => text.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Banner {
    pub id: String,
    pub provider: BannerProvider,
    pub level: BannerLevel,
    pub message: BannerMessage,
    pub actions: Vec<BannerAction>,
    pub persistent_dismiss: bool,
    pub dismissible: bool,
}

impl Banner {
    fn new(
        provider: BannerProvider,
        path: Option<&Path>,
        level: BannerLevel,
        key: &'static str,
        arg: Option<String>,
        actions: Vec<BannerAction>,
        persistent_dismiss: bool,
    ) -> Self {
        let id = match path {
            Some(path) => format!("{}:{}", provider.id(), path.display()),
            None => provider.id().to_owned(),
        };
        Self {
            id,
            provider,
            level,
            message: BannerMessage::new(key, arg),
            actions,
            persistent_dismiss,
            dismissible: true,
        }
    }

    pub(crate) fn from_plugin(
        id: String,
        level: BannerLevel,
        message: String,
        actions: Vec<BannerAction>,
        dismissible: bool,
        persistent_dismiss: bool,
    ) -> Self {
        Self {
            id,
            provider: BannerProvider::Plugin,
            level,
            message: BannerMessage::from_literal(message),
            actions,
            persistent_dismiss,
            dismissible,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BannerStack {
    pub banners: Vec<Banner>,
    pub hidden: usize,
}

impl BannerStack {
    pub(crate) fn from_banners(mut banners: Vec<Banner>) -> Self {
        banners.sort_by(|a, b| {
            a.provider
                .priority()
                .cmp(&b.provider.priority())
                .then_with(|| a.id.cmp(&b.id))
        });
        let hidden = banners.len().saturating_sub(MAX_STACKED);
        banners.truncate(MAX_STACKED);
        Self { banners, hidden }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ProviderContext {
    pub path: Option<PathBuf>,
    pub project_root: PathBuf,
    pub content_len: usize,
    pub readonly: bool,
    pub locked: bool,
    pub sdk_roots: Vec<PathBuf>,
    pub libraries: Vec<(String, PathBuf)>,
    pub sdk_version: String,
    pub config_changes: Vec<PathBuf>,
    pub sync_error: Option<String>,
    pub cmake_changes: Vec<PathBuf>,
    pub cmake_root: Option<PathBuf>,
    pub diagnostics: Vec<Diagnostic>,
    pub cpp_attach_source: Option<String>,
    pub parse_failure: bool,
    pub simplified: bool,
    pub dismissed_session: HashSet<String>,
    pub dismissed_persistent: HashSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadonlyKind {
    Locked,
    Sdk,
    OhModules(String),
    Generated,
    Readonly,
}

fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|name| name.to_str())
}

pub(crate) fn is_config_file(path: &Path) -> bool {
    matches!(
        file_name(path),
        Some(
            "build-profile.json5"
                | "oh-package.json5"
                | "hvigorfile.ts"
                | "hvigorfile.js"
                | "hvigor-config.json5"
                | "module.json5"
                | "app.json5"
                | "config.json"
                | "syscap.json"
                | "arkui-x-config.json5"
                | "oh-package-lock.json5"
        )
    )
}

pub(crate) fn is_package_lock(path: &Path) -> bool {
    file_name(path) == Some("oh-package-lock.json5")
}

pub(crate) fn is_cmake_file(path: &Path) -> bool {
    file_name(path) == Some("CMakeLists.txt")
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmake"))
}

pub(crate) fn is_cpp_path(path: &Path) -> bool {
    file_name(path) != Some("CMakeLists.txt")
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "c" | "cc" | "cpp" | "cxx" | "c++" | "h" | "hh" | "hpp" | "hxx" | "h++" | "inl"
                )
            })
}

/// Element JSON resources that can open the Resource Matrix.
pub(crate) fn resource_target(path: &Path) -> Option<ResourceTarget> {
    if path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("oh_modules") || name == "node_modules")
    }) {
        return None;
    }
    let kind = match file_name(path)? {
        "string.json" | "string.json5" => ResourceKind::String,
        "color.json" => ResourceKind::Color,
        _ => return None,
    };
    let element = path.parent()?;
    if file_name(element)? != "element" {
        return None;
    }
    let qualifier = element.parent()?;
    if matches!(file_name(qualifier), Some("rawfile" | "resfile")) {
        return None;
    }
    let resources = qualifier.parent()?;
    if !resources.ends_with("resources") {
        return None;
    }
    let app_scope = resources.ends_with("AppScope/resources");
    let source_set = resources
        .ancestors()
        .nth(2)
        .and_then(file_name)
        .is_some_and(|name| name == "src");
    (app_scope || source_set).then(|| ResourceTarget {
        directory: resources.to_owned(),
        kind,
    })
}

fn is_generated_path(path: &Path) -> bool {
    path.components().any(|component| {
        component.as_os_str().to_str().is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "build"
                    | ".hvigor"
                    | "intermediates"
                    | "generated"
                    | "gen"
                    | ".cxx"
                    | ".preview"
                    | "ohos_build"
            )
        })
    })
}

fn oh_modules_package(path: &Path) -> Option<String> {
    let components: Vec<_> = path.components().collect();
    for (index, component) in components.iter().enumerate() {
        let Some(name) = component.as_os_str().to_str() else {
            continue;
        };
        if name.eq_ignore_ascii_case("oh_modules") || name.eq_ignore_ascii_case("node_modules") {
            return Some(
                components
                    .get(index + 1)
                    .and_then(|next| next.as_os_str().to_str())
                    .filter(|next| !next.is_empty())
                    .unwrap_or(name)
                    .to_owned(),
            );
        }
    }
    None
}

pub(crate) fn readonly_kind(ctx: &ProviderContext, path: &Path) -> Option<ReadonlyKind> {
    if ctx.locked {
        return Some(ReadonlyKind::Locked);
    }
    let in_sdk = ctx
        .sdk_roots
        .iter()
        .any(|root| !root.as_os_str().is_empty() && path.starts_with(root))
        || ctx.libraries.iter().any(|(name, root)| {
            name.to_ascii_lowercase().contains("sdk") && path.starts_with(root)
        });
    if in_sdk {
        return Some(ReadonlyKind::Sdk);
    }
    if let Some(package) = oh_modules_package(path) {
        return Some(ReadonlyKind::OhModules(package));
    }
    if let Some((name, root)) = ctx.libraries.iter().find(|(name, root)| {
        name.to_ascii_lowercase().contains("oh_modules") && path.starts_with(root)
    }) {
        let package = path
            .strip_prefix(root)
            .ok()
            .and_then(|relative| relative.components().next())
            .and_then(|component| component.as_os_str().to_str())
            .filter(|component| !component.is_empty())
            .unwrap_or(name.as_str());
        return Some(ReadonlyKind::OhModules(package.to_owned()));
    }
    if is_generated_path(path) {
        return Some(ReadonlyKind::Generated);
    }
    ctx.readonly.then_some(ReadonlyKind::Readonly)
}

pub(crate) fn is_parse_failure_diag(diagnostic: &Diagnostic) -> bool {
    let code = diagnostic
        .code
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if code == "json5-syntax"
        || code == "oxc-parse"
        || code.ends_with(".syntax")
        || code.ends_with(".parser")
        || code.contains("syntax-error")
        || code.contains("parse-error")
        || code.contains("syntax_error")
        || code.contains("parse_error")
    {
        return true;
    }
    if diagnostic.severity != DiagnosticSeverity::Error {
        return false;
    }
    let message = diagnostic.message.to_ascii_lowercase();
    [
        "syntax error",
        "parse error",
        "failed to parse",
        "unexpected token",
        "unexpected eof",
        "expected expression",
        "expected statement",
        "missing `}`",
        "missing `)`",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

pub(crate) fn is_clang_tidy_diag(diagnostic: &Diagnostic) -> bool {
    let code = diagnostic
        .code
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let message = diagnostic.message.to_ascii_lowercase();
    code.contains("clang-tidy")
        || code.contains("clang_tidy")
        || code.contains("clangtidy")
        || message.contains("clang-tidy")
        || message.contains("clang tidy")
}

pub(crate) fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    let value = bytes as f64;
    if value >= MIB {
        format!("{:.1} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn config_banner(path: &Path) -> Banner {
    Banner::new(
        BannerProvider::ConfigFileChanged,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.config_changed",
        None,
        vec![
            BannerAction::new(
                "sync-now",
                "editor.banner.sync_now",
                BannerActionKind::SyncNow,
            ),
            BannerAction::new(
                "open-project-structure",
                "editor.banner.open_project_structure",
                BannerActionKind::OpenProjectStructure,
            ),
            BannerAction::new(
                "ignore",
                "editor.banner.ignore",
                BannerActionKind::IgnoreConfigChanges(path.to_path_buf()),
            ),
        ],
        false,
    )
}

fn package_lock_banner(path: &Path) -> Banner {
    Banner::new(
        BannerProvider::PackageLockChanged,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.package_lock_changed",
        None,
        Vec::new(),
        true,
    )
}

fn cmake_banner(path: &Path, root: Option<&Path>) -> Banner {
    let root = root
        .map(Path::to_path_buf)
        .or_else(|| path.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    Banner::new(
        BannerProvider::CmakeChanged,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.cmake_changed",
        None,
        vec![BannerAction::new(
            "reload-cmake",
            "editor.banner.reload_cmake",
            BannerActionKind::ReloadCmake(root),
        )],
        false,
    )
}

fn resource_banner(path: &Path, target: ResourceTarget) -> Banner {
    let mut actions = vec![BannerAction::new(
        "open-resource-matrix",
        "editor.banner.open_resource_matrix",
        BannerActionKind::OpenResourceMatrix(target.clone()),
    )];
    let (key, level) = match target.kind {
        ResourceKind::String => {
            actions.push(BannerAction::new(
                "open-translations-editor",
                "editor.banner.open_translations_editor",
                BannerActionKind::OpenTranslationsEditor(target.directory.clone()),
            ));
            ("editor.banner.string_resource", BannerLevel::Info)
        }
        ResourceKind::Color => ("editor.banner.color_resource", BannerLevel::Info),
    };
    Banner::new(
        BannerProvider::ResourceEditor,
        Some(path),
        level,
        key,
        None,
        actions,
        true,
    )
}

fn sdk_banner(path: &Path, version: &str) -> Banner {
    let version = if version.trim().is_empty() {
        "?".to_owned()
    } else {
        version.trim().to_owned()
    };
    Banner::new(
        BannerProvider::SdkFile,
        Some(path),
        BannerLevel::Info,
        "editor.banner.sdk_file",
        Some(version),
        vec![navigate_action(path)],
        true,
    )
}

fn oh_modules_banner(path: &Path, package: &str) -> Banner {
    Banner::new(
        BannerProvider::OhModulesReadonly,
        Some(path),
        BannerLevel::Info,
        "editor.banner.oh_modules",
        Some(package.to_owned()),
        vec![navigate_action(path)],
        true,
    )
}

fn generated_banner(path: &Path) -> Banner {
    Banner::new(
        BannerProvider::GeneratedFile,
        Some(path),
        BannerLevel::Info,
        "editor.banner.generated_file",
        None,
        vec![navigate_action(path)],
        true,
    )
}

fn locked_banner(path: &Path) -> Banner {
    Banner::new(
        BannerProvider::LockedFile,
        Some(path),
        BannerLevel::Info,
        "editor.banner.locked_file",
        None,
        vec![BannerAction::new(
            "unlock-file",
            "editor.banner.unlock_file",
            BannerActionKind::UnlockFile(path.to_path_buf()),
        )],
        false,
    )
}

fn readonly_banner(path: &Path) -> Banner {
    Banner::new(
        BannerProvider::ReadonlyFile,
        Some(path),
        BannerLevel::Info,
        "editor.banner.readonly_file",
        None,
        vec![navigate_action(path)],
        true,
    )
}

fn navigate_action(path: &Path) -> BannerAction {
    BannerAction::new(
        "navigate-to-source",
        "editor.banner.navigate_to_source",
        BannerActionKind::NavigateToSource(path.to_path_buf()),
    )
}

fn simplify_action(path: &Path, simplified: bool) -> BannerAction {
    BannerAction::new(
        "simplify-highlighting",
        if simplified {
            "editor.banner.restore_highlighting"
        } else {
            "editor.banner.simplify_highlighting"
        },
        BannerActionKind::ToggleSimpleHighlighting(path.to_path_buf()),
    )
}

fn large_banner(path: &Path, bytes: usize, simplified: bool) -> Banner {
    Banner::new(
        BannerProvider::LargeFile,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.large_file",
        Some(format_size(bytes)),
        vec![simplify_action(path, simplified)],
        true,
    )
}

fn parse_failure_banner(path: &Path, simplified: bool) -> Banner {
    Banner::new(
        BannerProvider::ParseFailed,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.parse_failed",
        None,
        vec![simplify_action(path, simplified)],
        true,
    )
}

fn compile_error_banner(path: &Path, diagnostic: Diagnostic) -> Banner {
    let message = if diagnostic.message.trim().is_empty() {
        "error".to_owned()
    } else {
        diagnostic.message.trim().to_owned()
    };
    Banner::new(
        BannerProvider::CompileError,
        Some(path),
        BannerLevel::Error,
        "editor.banner.compile_error",
        Some(message),
        vec![
            BannerAction::new(
                "ai-fix",
                "ai.fix_action",
                BannerActionKind::AiFix(diagnostic),
            ),
            BannerAction::new(
                "open-problems",
                "editor.banner.open_problems",
                BannerActionKind::OpenProblems,
            ),
        ],
        false,
    )
}

fn clang_tidy_banner(path: &Path, count: usize) -> Banner {
    Banner::new(
        BannerProvider::ClangTidy,
        Some(path),
        BannerLevel::Warning,
        "editor.banner.clang_tidy",
        Some(count.to_string()),
        vec![
            BannerAction::new(
                "open-problems",
                "editor.banner.open_problems",
                BannerActionKind::OpenProblems,
            ),
            BannerAction::new(
                "open-clangd-settings",
                "editor.banner.open_clangd_settings",
                BannerActionKind::OpenClangdSettings,
            ),
        ],
        true,
    )
}

fn cpp_attach_banner(path: &Path, name: String) -> Banner {
    Banner::new(
        BannerProvider::CppAttachSources,
        Some(path),
        BannerLevel::Info,
        "editor.banner.cpp_attach_sources",
        Some(name.clone()),
        vec![BannerAction::new(
            "select-source-file",
            "editor.banner.select_source_file",
            BannerActionKind::AttachSources(name),
        )],
        false,
    )
}

/// Evaluate every built-in provider, then apply dismissal and stacking limits.
pub(crate) fn evaluate(ctx: &ProviderContext) -> BannerStack {
    let mut banners = Vec::new();
    let path = ctx.path.as_deref();
    let is_cpp = path.is_some_and(is_cpp_path);
    let parse_failure = ctx.parse_failure || ctx.diagnostics.iter().any(is_parse_failure_diag);

    if let Some(detail) = ctx.sync_error.as_deref() {
        let message = if detail.trim().is_empty() {
            BannerMessage::new("status.sync_failed", None)
        } else {
            BannerMessage::from_literal(format!(
                "{}: {}",
                nsh_core::t!("status.sync_failed"),
                detail.trim()
            ))
        };
        banners.push(Banner {
            id: BannerProvider::SyncFailed.id().to_owned(),
            provider: BannerProvider::SyncFailed,
            level: BannerLevel::Error,
            message,
            actions: vec![
                BannerAction::new(
                    "sync-retry",
                    "editor.banner.sync_now",
                    BannerActionKind::SyncNow,
                ),
                BannerAction::new("sync-logs", "maintenance.logs", BannerActionKind::OpenLogs),
            ],
            persistent_dismiss: false,
            dismissible: true,
        });
    }
    if let Some(path) = path {
        if is_config_file(path) {
            let changed = |filter: fn(&Path) -> bool| ctx.config_changes.iter().any(|p| filter(p));
            if is_package_lock(path) {
                if changed(is_package_lock) {
                    banners.push(package_lock_banner(path));
                }
            } else if ctx.config_changes.iter().any(|changed| {
                is_config_file(changed)
                    && !is_package_lock(changed)
                    && (ctx.project_root.as_os_str().is_empty()
                        || changed.starts_with(&ctx.project_root))
            }) {
                banners.push(config_banner(path));
            }
        }
        if is_cmake_file(path)
            && ctx.cmake_changes.iter().any(|changed| {
                changed == path || path.ends_with(changed) || changed.ends_with(path)
            })
        {
            banners.push(cmake_banner(path, ctx.cmake_root.as_deref()));
        }
        if let Some(target) = resource_target(path) {
            banners.push(resource_banner(path, target));
        }
        if is_cpp && let Some(name) = &ctx.cpp_attach_source {
            banners.push(cpp_attach_banner(path, name.clone()));
        }
        if parse_failure {
            banners.push(parse_failure_banner(path, ctx.simplified));
        }
        if let Some(error) = ctx.diagnostics.iter().find(|diagnostic| {
            diagnostic.severity == DiagnosticSeverity::Error && !is_parse_failure_diag(diagnostic)
        }) {
            banners.push(compile_error_banner(path, error.clone()));
        }
        if is_cpp {
            let tidy = ctx
                .diagnostics
                .iter()
                .filter(|diagnostic| is_clang_tidy_diag(diagnostic))
                .count();
            if tidy > 0 {
                banners.push(clang_tidy_banner(path, tidy));
            }
        }
        if ctx.content_len > LARGE_FILE_BYTES {
            banners.push(large_banner(path, ctx.content_len, ctx.simplified));
        }
        match readonly_kind(ctx, path) {
            Some(ReadonlyKind::Locked) => banners.push(locked_banner(path)),
            Some(ReadonlyKind::Sdk) => banners.push(sdk_banner(path, &ctx.sdk_version)),
            Some(ReadonlyKind::OhModules(package)) => {
                banners.push(oh_modules_banner(path, &package))
            }
            Some(ReadonlyKind::Generated) => banners.push(generated_banner(path)),
            Some(ReadonlyKind::Readonly) => banners.push(readonly_banner(path)),
            None => {}
        }
    } else if let Some(name) = &ctx.cpp_attach_source {
        banners.push(cpp_attach_banner(Path::new(&name), name.clone()));
    }

    banners.retain(|banner| {
        !ctx.dismissed_session.contains(&banner.id)
            && !ctx.dismissed_persistent.contains(&banner.id)
    });
    BannerStack::from_banners(banners)
}

pub(crate) fn slot(split: impl Into<crate::store::GroupId>) -> impl IntoElement {
    let split = split.into();
    let stack = computed(move || crate::store::banners::for_pane(split));
    let conflict = computed(move || crate::store::pane_disk_conflict(split));
    dynamic(move || {
        let active_conflict = conflict.get();
        let mut current = stack.get();
        let has_conflict = active_conflict.is_some();
        if !has_conflict && current.banners.is_empty() {
            return view().hidden().into_element();
        }
        let mut hidden = current.hidden;
        if has_conflict && current.banners.len() >= MAX_STACKED {
            hidden += current.banners.len() + 1 - MAX_STACKED;
            current.banners.truncate(MAX_STACKED - 1);
        }
        let len = current.banners.len() + usize::from(has_conflict);
        let mut container = view()
            .test_id(if split.is_primary() {
                "editor-banners"
            } else {
                "editor-banners.split"
            })
            .w_full()
            .min_w(px(0.))
            .flex_col()
            .flex_shrink_0();
        if let Some((path, _)) = active_conflict {
            container = container.child(disk_conflict_row(path, hidden, len == 1 && hidden > 0));
        }
        container
            .children(
                current
                    .banners
                    .into_iter()
                    .enumerate()
                    .map(move |(index, banner)| {
                        let slot_idx = index + usize::from(has_conflict);
                        row(
                            split,
                            banner,
                            hidden,
                            len > 0 && slot_idx + 1 == len && hidden > 0,
                        )
                    }),
            )
            .into_element()
    })
}

fn disk_conflict_row(path: PathBuf, hidden: usize, show_more: bool) -> View {
    let reload_path = path.clone();
    let compare_path = path.clone();
    let keep_path = path.clone();
    let dismiss_path = path;
    render_banner_row(
        BannerProvider::DiskConflict.id(),
        BannerLevel::Warning,
        move || SharedString::from(nsh_core::t!("editor.banner.disk_conflict").to_string()),
        vec![
            (
                "editor-banner.disk-conflict.reload".to_owned(),
                tr("editor.banner.reload_disk")(),
                std::rc::Rc::new(move || crate::store::resolve_disk_conflict_reload(&reload_path)),
            ),
            (
                "editor-banner.disk-conflict.compare".to_owned(),
                tr("editor.banner.compare_disk")(),
                std::rc::Rc::new(move || crate::store::open_disk_conflict_compare(&compare_path)),
            ),
            (
                "editor-banner.disk-conflict.keep-memory".to_owned(),
                tr("editor.banner.keep_memory")(),
                std::rc::Rc::new(move || crate::store::resolve_disk_conflict_overwrite(&keep_path)),
            ),
        ],
        true,
        std::rc::Rc::new(move || crate::store::dismiss_disk_conflict_banner(&dismiss_path)),
        None,
        hidden,
        show_more,
    )
}

fn row(split: crate::store::GroupId, banner: Banner, hidden: usize, show_more: bool) -> View {
    let provider = banner.provider.id();
    let message = banner.message;
    let dismiss_id = banner.id.clone();
    let persistent_id = banner.id;
    let actions = banner
        .actions
        .into_iter()
        .map(|action| {
            let action_id = format!("editor-banner.{provider}.{}", action.id);
            let label = action.label();
            let kind = action.kind;
            let on_press: std::rc::Rc<dyn Fn()> =
                std::rc::Rc::new(move || crate::store::banners::perform(split, kind.clone()));
            (action_id, label, on_press)
        })
        .collect();
    let on_persist: Option<std::rc::Rc<dyn Fn()>> = banner.persistent_dismiss.then(|| {
        let on: std::rc::Rc<dyn Fn()> =
            std::rc::Rc::new(move || crate::store::banners::dismiss_persistent(&persistent_id));
        on
    });
    render_banner_row(
        provider,
        banner.level,
        move || message.resolve(),
        actions,
        banner.dismissible,
        std::rc::Rc::new(move || crate::store::banners::dismiss_session(&dismiss_id)),
        on_persist,
        hidden,
        show_more,
    )
}

type BannerButton = (String, SharedString, std::rc::Rc<dyn Fn()>);

#[allow(clippy::too_many_arguments)]
fn render_banner_row(
    provider: &'static str,
    level: BannerLevel,
    message: impl Fn() -> SharedString + Clone + 'static,
    actions: Vec<BannerButton>,
    dismissible: bool,
    on_dismiss: std::rc::Rc<dyn Fn()>,
    on_persist: Option<std::rc::Rc<dyn Fn()>>,
    hidden: usize,
    show_more: bool,
) -> View {
    let mut actions_row = view().flex_row().items_center().gap_1().flex_shrink_0();
    if show_more {
        let tooltip = move || {
            SharedString::from(
                nsh_core::t!("editor.banner.more_hidden")
                    .to_string()
                    .replace("%{arg}", &hidden.to_string()),
            )
        };
        actions_row = actions_row.child(
            text(move || SharedString::from(format!("+{hidden}")))
                .flex_shrink_0()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground)
                .tooltip(hint_tooltip(tooltip)),
        );
    }
    for (action_id, label, on_press) in actions {
        actions_row = actions_row.child(
            button()
                .test_id(&action_id)
                .cursor_pointer()
                .h(px(22.))
                .px_1p5()
                .rounded(px(4.))
                .flex_shrink_0()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || on_press())
                .child(
                    text(label)
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(crate::theme::link),
                ),
        );
    }
    if dismissible {
        actions_row = actions_row.child(
            icon_button(
                Lucide::X,
                tr("editor.banner.dismiss"),
                || false,
                move || on_dismiss(),
            )
            .test_id(&format!("editor-banner.{provider}.dismiss")),
        );
    }
    if let Some(persist) = on_persist {
        actions_row = actions_row.child(
            icon_button(
                Lucide::Ban,
                tr("editor.banner.dont_show_again"),
                || false,
                move || persist(),
            )
            .test_id(&format!("editor-banner.{provider}.persist")),
        );
    }
    let message_hint = message.clone();
    view()
        .test_id(&format!("editor-banner.{provider}"))
        .w_full()
        .min_w(px(0.))
        .h(px(28.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .border_b_1()
        .border_color(move || crate::theme::role(level.role()).opacity(0.35))
        .bg(move || crate::theme::role(level.role()).opacity(level.background_opacity()))
        .child(lucide_icon(level.icon(), 14., move || {
            color(crate::theme::role(level.role()))
        }))
        .child(
            text(message)
                .min_w(px(0.))
                .flex_1()
                .truncate()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground)
                .tooltip(hint_tooltip(message_hint)),
        )
        .child(actions_row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{TextPosition, TextRange};

    fn context(path: &str) -> ProviderContext {
        ProviderContext {
            path: Some(PathBuf::from(path)),
            project_root: PathBuf::from("/proj"),
            ..Default::default()
        }
    }

    fn diagnostic(
        path: &str,
        severity: DiagnosticSeverity,
        code: Option<&str>,
        message: &str,
    ) -> Diagnostic {
        Diagnostic {
            file: PathBuf::from(path),
            line: 1,
            column: 1,
            severity,
            code: code.map(str::to_owned),
            message: message.to_owned(),
            range: Some(TextRange {
                start: TextPosition { line: 0, column: 0 },
                end: TextPosition { line: 0, column: 1 },
            }),
        }
    }

    #[test]
    fn config_and_cmake_changes_expose_sync_reload_and_ignore_actions() {
        let mut config = context("/proj/entry/oh-package.json5");
        config.config_changes = vec![PathBuf::from("/proj/entry/oh-package.json5")];
        let stack = evaluate(&config);
        assert_eq!(stack.banners.len(), 1);
        let banner = &stack.banners[0];
        assert_eq!(banner.provider, BannerProvider::ConfigFileChanged);
        assert_eq!(banner.level, BannerLevel::Warning);
        assert_eq!(
            banner
                .actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            ["sync-now", "open-project-structure", "ignore"]
        );
        assert!(matches!(banner.actions[0].kind, BannerActionKind::SyncNow));
        assert!(matches!(
            banner.actions[1].kind,
            BannerActionKind::OpenProjectStructure
        ));
        assert!(matches!(
            &banner.actions[2].kind,
            BannerActionKind::IgnoreConfigChanges(path)
                if path == Path::new("/proj/entry/oh-package.json5")
        ));

        // Opening another configuration file still offers sync for the project.
        let mut profile = context("/proj/build-profile.json5");
        profile.config_changes = vec![PathBuf::from("/proj/oh-package.json5")];
        assert_eq!(
            evaluate(&profile).banners[0].provider,
            BannerProvider::ConfigFileChanged
        );

        let mut lock = context("/proj/oh-package-lock.json5");
        lock.config_changes = vec![PathBuf::from("/proj/oh-package-lock.json5")];
        let stack = evaluate(&lock);
        assert_eq!(
            stack.banners[0].provider,
            BannerProvider::PackageLockChanged
        );
        assert!(stack.banners[0].actions.is_empty());

        let cmake = "/proj/entry/src/main/cpp/CMakeLists.txt";
        let mut cmake_ctx = context(cmake);
        cmake_ctx.cmake_changes = vec![PathBuf::from(cmake)];
        cmake_ctx.cmake_root = Some(PathBuf::from("/proj/entry/src/main/cpp"));
        let stack = evaluate(&cmake_ctx);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [BannerProvider::CmakeChanged]
        );
        let cmake_banner = &stack.banners[0];
        assert!(matches!(
            &cmake_banner.actions[0].kind,
            BannerActionKind::ReloadCmake(root) if root == Path::new("/proj/entry/src/main/cpp")
        ));
    }

    #[test]
    fn resource_banners_offer_matrix_and_translations_actions() {
        let string = Path::new("/proj/entry/src/main/resources/base/element/string.json");
        let target = resource_target(string).expect("string target");
        assert_eq!(target.kind, ResourceKind::String);
        assert_eq!(
            target.directory,
            Path::new("/proj/entry/src/main/resources")
        );
        let mut ctx = context(string.to_str().unwrap());
        ctx.path = Some(string.to_path_buf());
        let stack = evaluate(&ctx);
        assert_eq!(stack.banners[0].provider, BannerProvider::ResourceEditor);
        assert!(matches!(
            &stack.banners[0].actions[0].kind,
            BannerActionKind::OpenResourceMatrix(ResourceTarget {
                kind: ResourceKind::String,
                ..
            })
        ));
        assert!(matches!(
            &stack.banners[0].actions[1].kind,
            BannerActionKind::OpenTranslationsEditor(directory)
                if directory == Path::new("/proj/entry/src/main/resources")
        ));

        let color = Path::new("/proj/entry/src/main/resources/zh_CN/element/color.json");
        assert_eq!(resource_target(color).unwrap().kind, ResourceKind::Color);
        let mut color_ctx = context(color.to_str().unwrap());
        color_ctx.path = Some(color.to_path_buf());
        let stack = evaluate(&color_ctx);
        assert_eq!(stack.banners[0].level, BannerLevel::Info);
        assert_eq!(stack.banners[0].actions.len(), 1);
        assert!(matches!(
            &stack.banners[0].actions[0].kind,
            BannerActionKind::OpenResourceMatrix(ResourceTarget {
                kind: ResourceKind::Color,
                ..
            })
        ));

        for excluded in [
            "/proj/entry/src/main/resources/rawfile/element/string.json",
            "/proj/entry/src/main/resources/resfile/element/color.json",
            "/proj/entry/src/main/element/string.json",
            "/proj/entry/oh_modules/pkg/src/main/resources/base/element/string.json",
            "/proj/entry/src/main/resources/base/element/other.json",
        ] {
            assert!(resource_target(Path::new(excluded)).is_none(), "{excluded}");
        }
    }

    #[test]
    fn readonly_variants_explain_their_source_and_offer_recovery_actions() {
        let mut sdk = context("/Sdk/ets/api/Test.d.ets");
        sdk.path = Some(PathBuf::from("/Sdk/ets/api/Test.d.ets"));
        sdk.readonly = true;
        sdk.sdk_roots = vec![PathBuf::from("/Sdk/ets")];
        sdk.sdk_version = "18".into();
        let stack = evaluate(&sdk);
        let banner = &stack.banners[0];
        assert_eq!(banner.provider, BannerProvider::SdkFile);
        assert_eq!(banner.message.arg.as_deref(), Some("18"));
        assert_eq!(banner.message.key, "editor.banner.sdk_file");
        assert!(matches!(
            &banner.actions[0].kind,
            BannerActionKind::NavigateToSource(path) if path == Path::new("/Sdk/ets/api/Test.d.ets")
        ));

        let mut modules = context("/proj/entry/oh_modules/demo/Index.d.ets");
        modules.path = Some(PathBuf::from("/proj/entry/oh_modules/demo/Index.d.ets"));
        modules.readonly = true;
        let stack = evaluate(&modules);
        assert_eq!(stack.banners[0].provider, BannerProvider::OhModulesReadonly);
        assert_eq!(stack.banners[0].message.arg.as_deref(), Some("demo"));

        let generated = context("/proj/entry/build/default/intermediates/Index.ets");
        let stack = evaluate(&generated);
        assert_eq!(stack.banners[0].provider, BannerProvider::GeneratedFile);

        let mut locked = context("/proj/entry/src/main/ets/Index.ets");
        locked.locked = true;
        locked.readonly = true;
        let stack = evaluate(&locked);
        assert_eq!(stack.banners[0].provider, BannerProvider::LockedFile);
        assert!(matches!(
            &stack.banners[0].actions[0].kind,
            BannerActionKind::UnlockFile(path) if path == Path::new("/proj/entry/src/main/ets/Index.ets")
        ));

        let mut readonly = context("/tmp/external/Index.ets");
        readonly.path = Some(PathBuf::from("/tmp/external/Index.ets"));
        readonly.readonly = true;
        let stack = evaluate(&readonly);
        assert_eq!(stack.banners[0].provider, BannerProvider::ReadonlyFile);
        assert!(stack.banners[0].persistent_dismiss);
    }

    #[test]
    fn large_parse_compile_tidy_and_attach_sources_banners_stay_compact() {
        let mut large = context("/proj/entry/src/main/ets/Index.ets");
        large.content_len = LARGE_FILE_BYTES + 1;
        let stack = evaluate(&large);
        assert_eq!(stack.banners[0].provider, BannerProvider::LargeFile);
        assert_eq!(stack.banners[0].level, BannerLevel::Warning);
        assert_eq!(stack.banners[0].message.arg.as_deref(), Some("2.0 MB"));
        assert!(stack.banners[0].persistent_dismiss);
        assert!(matches!(
            &stack.banners[0].actions[0].kind,
            BannerActionKind::ToggleSimpleHighlighting(path) if path == Path::new("/proj/entry/src/main/ets/Index.ets")
        ));

        let mut parse = context("/proj/entry/src/main/resources/base/element/string.json");
        parse.path = Some(PathBuf::from(
            "/proj/entry/src/main/resources/base/element/string.json",
        ));
        parse.diagnostics = vec![diagnostic(
            "/proj/entry/src/main/resources/base/element/string.json",
            DiagnosticSeverity::Error,
            Some("json5-syntax"),
            "expected `}`",
        )];
        let stack = evaluate(&parse);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [BannerProvider::ParseFailed, BannerProvider::ResourceEditor]
        );
        assert_eq!(
            stack.banners[0].actions[0].label_key,
            "editor.banner.simplify_highlighting"
        );
        parse.simplified = true;
        let stack = evaluate(&parse);
        assert_eq!(
            stack.banners[0].actions[0].label_key,
            "editor.banner.restore_highlighting"
        );

        let cpp_path = "/proj/entry/src/main/cpp/napi_init.cpp";
        let mut cpp = context(cpp_path);
        cpp.path = Some(PathBuf::from(cpp_path));
        cpp.diagnostics = vec![
            diagnostic(
                cpp_path,
                DiagnosticSeverity::Error,
                None,
                "use of undeclared identifier 'foo'",
            ),
            diagnostic(
                cpp_path,
                DiagnosticSeverity::Warning,
                Some("clang-tidy"),
                "clang-tidy: redundant expression",
            ),
        ];
        cpp.cpp_attach_source = Some("native.cpp".into());
        let stack = evaluate(&cpp);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [
                BannerProvider::CompileError,
                BannerProvider::CppAttachSources,
                BannerProvider::ClangTidy
            ]
        );
        let error = &stack.banners[0];
        assert_eq!(error.level, BannerLevel::Error);
        assert_eq!(
            error.message.arg.as_deref(),
            Some("use of undeclared identifier 'foo'")
        );
        assert!(matches!(&error.actions[0].kind, BannerActionKind::AiFix(_)));
        assert_eq!(error.actions[0].label_key, "ai.fix_action");
        assert!(matches!(
            &error.actions[1].kind,
            BannerActionKind::OpenProblems
        ));
        assert_eq!(stack.banners[2].message.arg.as_deref(), Some("1"));
    }

    #[test]
    fn stack_sorting_truncation_and_dismissal_scope_are_deterministic() {
        let path = "/proj/entry/build/default/cpp/native.cpp";
        let mut ctx = context(path);
        ctx.path = Some(PathBuf::from(path));
        ctx.content_len = LARGE_FILE_BYTES + 10;
        ctx.diagnostics = vec![
            diagnostic(path, DiagnosticSeverity::Error, None, "compile failed"),
            diagnostic(
                path,
                DiagnosticSeverity::Warning,
                Some("clang-tidy"),
                "clang-tidy note",
            ),
        ];
        ctx.cpp_attach_source = Some("native.cpp".into());
        let stack = evaluate(&ctx);
        assert_eq!(stack.banners.len(), MAX_STACKED);
        assert_eq!(stack.hidden, 2);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [
                BannerProvider::CompileError,
                BannerProvider::CppAttachSources,
                BannerProvider::LargeFile
            ]
        );

        let error_id = stack.banners[0].id.clone();
        ctx.dismissed_session.insert(error_id.clone());
        let stack = evaluate(&ctx);
        assert_eq!(stack.banners.len(), MAX_STACKED);
        assert_eq!(stack.hidden, 1);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [
                BannerProvider::CppAttachSources,
                BannerProvider::LargeFile,
                BannerProvider::ClangTidy
            ]
        );

        let large_id = stack.banners[1].id.clone();
        ctx.dismissed_persistent.insert(large_id);
        let stack = evaluate(&ctx);
        assert_eq!(
            stack
                .banners
                .iter()
                .map(|banner| banner.provider)
                .collect::<Vec<_>>(),
            [
                BannerProvider::CppAttachSources,
                BannerProvider::ClangTidy,
                BannerProvider::GeneratedFile
            ]
        );
        assert!(!stack.banners.iter().any(|banner| banner.id == error_id));
    }

    #[test]
    fn path_helpers_match_project_configuration_files() {
        for path in [
            "/proj/build-profile.json5",
            "/proj/entry/oh-package.json5",
            "/proj/hvigorfile.ts",
            "/proj/oh-package-lock.json5",
            "/proj/entry/src/main/module.json5",
        ] {
            assert!(is_config_file(Path::new(path)), "{path}");
        }
        assert!(!is_config_file(Path::new("/proj/src/Index.ets")));
        assert!(is_package_lock(Path::new("/proj/oh-package-lock.json5")));
        assert!(is_cmake_file(Path::new("/proj/CMakeLists.txt")));
        assert!(is_cmake_file(Path::new("/proj/cmake/toolchain.cmake")));
        assert!(is_cpp_path(Path::new("/proj/entry/src/main/cpp/foo.cpp")));
        assert!(!is_cpp_path(Path::new("/proj/CMakeLists.txt")));
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(LARGE_FILE_BYTES), "2.0 MB");
    }

    #[cfg(test)]
    mod ui_tests {
        use super::*;
        use crate::controls::secondary_button;
        use crate::store;
        use nsh_testing::Headless;
        use open_deveco_core::{Diagnostic, DiagnosticSeverity};
        use std::path::PathBuf;
        use std::time::Duration;

        #[component]
        fn BannerHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_project_root(PathBuf::from("/proj"));
            store::banners::seed_editor_document("/proj/entry/oh-package.json5", "{}");
            crate::workbench::bind(false);
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .p_1()
                        .child(secondary_button("Edit config", || {
                            let next = SharedString::from(format!(
                                "{{\"name\":\"demo{}\"}}",
                                store::active_content().len()
                            ));
                            store::update_file_content(0, next);
                        }))
                        .child(secondary_button("Open resource", || {
                            store::banners::seed_editor_document(
                                "/proj/entry/src/main/resources/base/element/string.json",
                                "{}",
                            );
                        }))
                        .child(secondary_button("Open sdk", || {
                            store::banners::seed_sdk("/Sdk/ets", "18");
                            store::banners::seed_editor_document(
                                "/Sdk/ets/api/Test.d.ets",
                                "export declare class Test {}",
                            );
                        }))
                        .child(secondary_button("Seed error", || {
                            store::banners::seed_sdk("/Sdk/ets", "18");
                            store::banners::seed_editor_document(
                                "/proj/entry/src/main/ets/Index.ets",
                                "let x = ;",
                            );
                            store::banners::seed_pane_diagnostics(vec![Diagnostic {
                                file: "/proj/entry/src/main/ets/Index.ets".into(),
                                line: 1,
                                column: 1,
                                severity: DiagnosticSeverity::Error,
                                code: None,
                                message: "Cannot find name 'x'".into(),
                                range: None,
                            }]);
                        })),
                )
                .child(text(|| {
                    SharedString::from(if store::BottomTab::Problems.visible() {
                        "Problems visible"
                    } else {
                        "Problems hidden"
                    })
                }))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .child(crate::editor::editor_pane()),
                )
        }

        fn app() -> Headless {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BannerHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.viewport = nsh_engine::Size::new(px(980.), px(640.));
            Headless::start(config).unwrap()
        }

        #[test]
        fn config_banner_supports_sync_ignore_and_session_dismissal() -> Result<(), String> {
            let mut app = app();
            app.wait_for("id:workspace-editor")?;
            assert!(app.screen().layout("id:editor-banners")?.is_none());
            app.press("Edit config")?;
            app.wait_for("id:editor-banner.config-file-changed")?;
            app.wait_for("Sync Now")?;
            app.wait_for("Open Project Structure")?;
            app.press("id:editor-banner.config-file-changed.dismiss")?;
            app.wait_for_gone("id:editor-banners", Duration::from_secs(1))?;
            app.press("Edit config")?;
            app.wait_for("id:editor-banner.config-file-changed")?;
            app.press("id:editor-banner.config-file-changed.ignore")?;
            app.wait_for_gone("id:editor-banners", Duration::from_secs(1))?;
            app.press("Edit config")?;
            app.wait_for("id:editor-banner.config-file-changed.sync-now")?;
            app.press("id:editor-banner.config-file-changed.sync-now")?;
            app.wait_for_gone("id:editor-banners", Duration::from_secs(2))
        }

        #[test]
        fn resource_sdk_and_compile_error_banners_render_actions() -> Result<(), String> {
            let mut app = app();
            app.wait_for("id:workspace-editor")?;
            app.press("Open resource")?;
            app.wait_for("id:editor-banner.resource-editor")?;
            app.wait_for("Open Resource Matrix")?;
            app.wait_for("Translations Editor")?;
            app.press("id:editor-banner.resource-editor.persist")?;
            app.wait_for_gone("id:editor-banners", Duration::from_secs(1))?;
            app.press("Open sdk")?;
            app.wait_for("id:editor-banner.sdk-file")?;
            app.wait_for("This file is part of the HarmonyOS SDK (API 18) and is read-only.")?;
            app.wait_for("Navigate to Source")?;
            app.press("id:editor-banner.sdk-file.persist")?;
            app.wait_for_gone("id:editor-banners", Duration::from_secs(1))?;
            app.press("Seed error")?;
            app.wait_for("id:editor-banner.compile-error")?;
            app.wait_for("AI Fix")?;
            app.wait_for("Open Problems")?;
            app.press("id:editor-banner.compile-error.open-problems")?;
            app.wait_for("Problems visible")?;
            Ok(())
        }
    }
}
