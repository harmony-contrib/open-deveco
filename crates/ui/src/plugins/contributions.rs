//! Host-owned extension points backed by declarative v1 contributions.
use std::{collections::BTreeMap, path::Path, sync::Arc};

use nsh_base::theme;
use nsh_core::{ResizeMode, element::ImageSrc, prelude::*};
use open_deveco_core::{
    LanguageId, ProjectDirectoryRole,
    plugin::{Catalog, Extension, IconTheme, ThemeAppearance},
};
use serde_json::Value;

use crate::{
    app_menu::{Item, command},
    icons::{Lucide, PathIcon, Tone, dir_icon_for_name, dir_icon_for_role, file_icon_for_path},
};

use super::{
    catalog,
    controller::{Page, show, workbench},
};

/// A deliberately small Lucide vocabulary keeps the rest of the catalog
/// out of the application and prevents a plugin from injecting SVG markup.
pub(crate) fn icon(name: &str) -> Option<Lucide> {
    Some(match name {
        "Folder" | "folder" => Lucide::Folder,
        "FolderOpen" | "folder-open" => Lucide::FolderOpen,
        "FileCode" | "file-code" => Lucide::FileCode,
        "FileCodeCorner" | "file-code-corner" => Lucide::FileCodeCorner,
        "FileBraces" | "file-braces" => Lucide::FileBraces,
        "FileText" | "file-text" => Lucide::FileText,
        "FileImage" | "file-image" => Lucide::FileImage,
        "FileCog" | "file-cog" => Lucide::FileCog,
        "FileType" | "file-type" => Lucide::FileType,
        "FileTerminal" | "file-terminal" => Lucide::FileTerminal,
        "Braces" | "braces" => Lucide::Braces,
        "Database" | "database" => Lucide::Database,
        "Package" | "package" => Lucide::Package,
        "Puzzle" | "puzzle" => Lucide::Puzzle,
        "Palette" | "palette" => Lucide::Palette,
        "CodeXml" | "code-xml" => Lucide::CodeXml,
        "Activity" | "activity" => Lucide::Activity,
        "Bug" | "bug" => Lucide::Bug,
        "Sparkles" | "sparkles" => Lucide::Sparkles,
        "Bookmark" | "bookmark" => Lucide::Bookmark,
        "Info" | "info" => Lucide::Info,
        "Play" | "play" => Lucide::Play,
        "RefreshCw" | "refresh-cw" => Lucide::RefreshCw,
        "Check" | "check" => Lucide::Check,
        "CircleCheck" | "circle-check" => Lucide::CircleCheck,
        "CircleExclamationPoint" | "circle-alert" | "alert-circle" => {
            Lucide::CircleExclamationPoint
        }
        "TriangleExclamationPoint" | "triangle-alert" | "alert-triangle" => {
            Lucide::TriangleExclamationPoint
        }
        "Search" | "search" => Lucide::Search,
        "Terminal" | "terminal" => Lucide::Terminal,
        "Layers" | "layers" => Lucide::Layers,
        "Cpu" | "cpu" => Lucide::Cpu,
        "Gauge" | "gauge" => Lucide::Gauge,
        "Eye" | "eye" => Lucide::Eye,
        "Shield" | "shield" => Lucide::Shield,
        "ShieldCheck" | "shield-check" => Lucide::ShieldCheck,
        "Rocket" | "rocket" => Lucide::Rocket,
        "Wrench" | "wrench" => Lucide::Wrench,
        "Tag" | "tag" => Lucide::Tag,
        "Lightbulb" | "lightbulb" => Lucide::Lightbulb,
        "Blocks" | "blocks" => Lucide::Blocks,
        "Clock" | "clock" => Lucide::Clock,
        "Compass" | "compass" => Lucide::Compass,
        "Zap" | "zap" => Lucide::Zap,
        "Bot" | "bot" => Lucide::Bot,
        "Plug" | "plug" => Lucide::Plug,
        _ => return None,
    })
}

#[derive(Clone)]
enum Glyph {
    Named(Lucide),
    Custom(Arc<PathIcon>),
}

#[derive(Clone)]
struct Rule {
    glyph: Glyph,
    tint: Option<AdaptiveColor>,
}

impl Rule {
    fn parse(config: &Value, folded: Option<&Self>) -> Option<Self> {
        let (name, path, color) = if folded.is_some() {
            ("expandedIcon", "expandedPath", "expandedColor")
        } else {
            ("icon", "path", "color")
        };
        let glyph = match (config.get(name), config.get(path)) {
            (Some(key), None) => Glyph::Named(icon(key.as_str()?)?),
            (None, Some(value)) => Glyph::Custom(Arc::new(PathIcon::parse(value.as_str()?)?)),
            (None, None) => folded?.glyph.clone(),
            (Some(_), Some(_)) => return None,
        };
        let tint = config[color]
            .as_str()
            .and_then(|s| s.strip_prefix('#'))
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(|rgb| AdaptiveColor::rgb(rgb, rgb))
            .or_else(|| folded.and_then(|icon| icon.tint));
        Some(Self { glyph, tint })
    }

    fn image(&self) -> (ImageSrc, Tone) {
        let source = match &self.glyph {
            Glyph::Named(name) => name.source(),
            Glyph::Custom(icon) => icon.source(),
        };
        let tint = match self.tint {
            Some(value) => Tone::Custom(value),
            None if matches!(self.glyph, Glyph::Named(Lucide::Braces)) => Tone::Data,
            None => Tone::Neutral,
        };
        (source, tint)
    }
}

#[derive(Default)]
struct FileIcons {
    names: BTreeMap<String, Rule>,
    extensions: BTreeMap<String, Rule>,
    folders: BTreeMap<String, [Rule; 2]>,
}

impl FileIcons {
    fn insert(&mut self, entry: &Extension) {
        let config = &entry.config;
        let Some(rule) = Rule::parse(config, None) else {
            log::warn!("Invalid file icon in {}", entry.id);
            return;
        };
        if let Some(names) = config["filenames"].as_array() {
            for name in names.iter().filter_map(Value::as_str) {
                self.names
                    .entry(name.to_owned())
                    .or_insert_with(|| rule.clone());
            }
        }
        if let Some(suffixes) = config["extensions"].as_array() {
            for suffix in suffixes.iter().filter_map(Value::as_str) {
                self.extensions
                    .entry(suffix.to_ascii_lowercase())
                    .or_insert_with(|| rule.clone());
            }
        }
    }

    fn insert_folder(&mut self, entry: &Extension) {
        let config = &entry.config;
        let Some(names) = config["folders"].as_array() else {
            return;
        };
        let Some(folded) = Rule::parse(config, None) else {
            log::warn!("Invalid folder icon in {}", entry.id);
            return;
        };
        let Some(expanded) = Rule::parse(config, Some(&folded)) else {
            log::warn!("Invalid expanded folder icon in {}", entry.id);
            return;
        };
        for name in names.iter().filter_map(Value::as_str) {
            self.folders
                .entry(name.to_owned())
                .or_insert_with(|| [folded.clone(), expanded.clone()]);
        }
    }

    fn lookup(&self, name: &str) -> Option<&Rule> {
        self.names.get(name).or_else(|| {
            if self.extensions.is_empty() {
                return None;
            }
            let ext = Path::new(name).extension()?.to_str()?;
            self.extensions.get(&ext.to_ascii_lowercase())
        })
    }

    fn resolve_vector(
        &self,
        name: &str,
        language: Option<LanguageId>,
        expanded: Option<bool>,
        role: Option<ProjectDirectoryRole>,
    ) -> (ImageSrc, Tone) {
        let fallback = if let Some(open) = expanded {
            if let Some(pair) = self.folders.get(name).or_else(|| self.folders.get("*")) {
                return pair[usize::from(open)].image();
            }
            if let Some(dir_role) = role {
                dir_icon_for_role(dir_role, !open)
            } else {
                dir_icon_for_name(name, !open)
            }
        } else {
            if let Some(rule) = self.lookup(name) {
                return rule.image();
            }
            file_icon_for_path(name, language)
        };
        (fallback.glyph.source(), fallback.tone)
    }

    #[cfg(test)]
    fn resolve(
        &self,
        name: &str,
        language: Option<LanguageId>,
        expanded: Option<bool>,
    ) -> (ImageSrc, Tone) {
        self.resolve_vector(name, language, expanded, None)
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum ResolvedIcon {
    Vector { source: ImageSrc, tint: Tone },
    Raster { source: ImageSrc, key: String },
}

fn current_appearance() -> ThemeAppearance {
    if nsh_core::element::dark() {
        ThemeAppearance::Dark
    } else {
        ThemeAppearance::Light
    }
}

fn active_zed_icon_theme(snapshot: &Catalog) -> Option<&IconTheme> {
    let selected = crate::theme::active_icon_theme();
    snapshot.resolve_icon_theme(selected.as_deref(), current_appearance())
}

fn rasterize_theme_asset(
    theme: &IconTheme,
    asset_path: &str,
    pixel_size: u32,
    tint_hex: &str,
) -> Option<ResolvedIcon> {
    let raw = theme.asset(asset_path)?;
    let source = crate::icons::svg::cached_icon(&theme.id, asset_path, raw, pixel_size, tint_hex)?;
    Some(ResolvedIcon::Raster {
        source,
        key: asset_path.to_owned(),
    })
}

fn resolve_zed_icon_theme_asset(
    icon_theme: &IconTheme,
    name: &str,
    expanded: Option<bool>,
    pixel_size: u32,
    tint_hex: &str,
) -> Option<ResolvedIcon> {
    match expanded {
        Some(open) => {
            let asset_path = icon_theme.resolve_directory(name, open)?;
            rasterize_theme_asset(icon_theme, asset_path, pixel_size, tint_hex)
        }
        None => {
            let asset_path = icon_theme.resolve_file(name)?;
            if let Some(resolved) =
                rasterize_theme_asset(icon_theme, asset_path, pixel_size, tint_hex)
            {
                return Some(resolved);
            }
            let default_entry = icon_theme.file_icons.get("default")?;
            (default_entry.path != asset_path)
                .then(|| {
                    rasterize_theme_asset(icon_theme, &default_entry.path, pixel_size, tint_hex)
                })
                .flatten()
        }
    }
}

fn resolve_icon(
    snapshot: &Catalog,
    legacy: &FileIcons,
    name: &str,
    language: Option<LanguageId>,
    expanded: Option<bool>,
    role: Option<ProjectDirectoryRole>,
    pixel_size: u32,
) -> ResolvedIcon {
    let tint_hex = color(theme().foreground).to_hex();
    if let Some(icon_theme) = active_zed_icon_theme(snapshot)
        && let Some(resolved) =
            resolve_zed_icon_theme_asset(icon_theme, name, expanded, pixel_size, &tint_hex)
    {
        return resolved;
    }
    let (source, tint) = legacy.resolve_vector(name, language, expanded, role);
    ResolvedIcon::Vector { source, tint }
}

fn render_resolved_icon(binding: Memo<ResolvedIcon>, size: f32) -> impl IntoElement {
    dynamic(move || match binding.get() {
        ResolvedIcon::Vector { source, tint } => vec![
            svg(source)
                .w(px(size))
                .h(px(size))
                .flex_shrink_0()
                .text_color(move || color(tint.color()))
                .into_element(),
        ],
        ResolvedIcon::Raster { source, key } => vec![
            image(source)
                .test_id(&format!("zed-icon:{key}"))
                .w(px(size))
                .h(px(size))
                .flex_shrink_0()
                .object_fit(ResizeMode::Contain)
                .into_element(),
        ],
    })
}

/// One reactive binding for tabs, Git changes and the tree. Active Zed Icon Themes
/// and v1 plugin rules take precedence over built-in filename and extension mappings.
pub(crate) fn file_icon(
    name: impl Fn() -> SharedString + 'static,
    language: Option<LanguageId>,
    expanded: Option<Memo<bool>>,
) -> impl IntoElement {
    file_icon_sized(name, language, expanded, 15.)
}

pub(crate) fn file_icon_sized(
    name: impl Fn() -> SharedString + 'static,
    language: Option<LanguageId>,
    expanded: Option<Memo<bool>>,
    size: f32,
) -> impl IntoElement {
    let binding = resolved_icon_binding(name, language, expanded, None, size);
    render_resolved_icon(binding, size)
}

pub(crate) fn project_tree_icon(
    name: impl Fn() -> SharedString + 'static,
    language: Option<LanguageId>,
    expanded: Option<Memo<bool>>,
    role: Option<ProjectDirectoryRole>,
) -> impl IntoElement {
    let binding = resolved_icon_binding(name, language, expanded, role, 15.);
    render_resolved_icon(binding, 15.)
}

/// Tree disclosure chevron honoring `chevron_icons` from the active Zed Icon Theme
/// when present, otherwise falling back to the rotating Lucide chevron.
pub(crate) fn tree_chevron(collapsed: impl Fn() -> bool + 'static) -> impl IntoElement {
    let collapsed = Arc::new(collapsed);
    let collapsed_open = Arc::clone(&collapsed);
    let custom = computed(move || {
        let open = !collapsed_open();
        let snapshot = catalog();
        let icon_theme = active_zed_icon_theme(&snapshot)?;
        let asset_path = icon_theme.resolve_chevron(open)?;
        let tint_hex = color(theme().muted_foreground).to_hex();
        let raw = icon_theme.asset(asset_path)?;
        let source =
            crate::icons::svg::cached_icon(&icon_theme.id, asset_path, raw, 24, &tint_hex)?;
        Some((source, asset_path.to_owned()))
    });
    dynamic(move || match custom.get() {
        Some((source, key)) => vec![
            view()
                .w(px(14.0))
                .h(px(14.0))
                .items_center()
                .justify_center()
                .child(
                    image(source)
                        .test_id(&format!("zed-icon:{key}"))
                        .w(px(12.0))
                        .h(px(12.0))
                        .object_fit(ResizeMode::Contain),
                )
                .into_element(),
        ],
        None => {
            let collapsed = Arc::clone(&collapsed);
            vec![
                view()
                    .w(px(14.0))
                    .h(px(14.0))
                    .items_center()
                    .justify_center()
                    .rotate(move || if collapsed() { deg(0.0) } else { deg(90.0) })
                    .child(crate::controls::lucide_icon(
                        Lucide::ChevronRight,
                        12.0,
                        move || color(theme().muted_foreground),
                    ))
                    .into_element(),
            ]
        }
    })
}

fn resolved_icon_binding(
    name: impl Fn() -> SharedString + 'static,
    language: Option<LanguageId>,
    expanded: Option<Memo<bool>>,
    role: Option<ProjectDirectoryRole>,
    size: f32,
) -> Memo<ResolvedIcon> {
    let name = computed(name);
    let pixel_size = ((size * 2.0).round() as u32).clamp(16, 128);
    computed(move || {
        let snapshot = catalog();
        let wb = workbench();
        resolve_icon(
            &snapshot,
            &wb.icons,
            &name.get(),
            language,
            expanded.map(|open| open.get()),
            role,
            pixel_size,
        )
    })
}

#[cfg(test)]
fn icon_binding(
    index: impl Fn() -> Arc<Workbench> + 'static,
    name: impl Fn() -> SharedString + 'static,
    language: Option<LanguageId>,
    expanded: Option<Memo<bool>>,
) -> Memo<(ImageSrc, Tone)> {
    let name = computed(name);
    computed(move || {
        index()
            .icons
            .resolve(&name.get(), language, expanded.map(|open| open.get()))
    })
}

/// A contribution can only populate workbench slots through a host-registered
/// handler. Unrecognized points and future versions are left for other hosts.
struct Handler {
    point: &'static str,
    version: u32,
    mount: fn(&mut Workbench, &Extension),
}

const HANDLERS: &[Handler] = &[
    Handler {
        point: "ui.editor",
        version: 1,
        mount: |index, entry| {
            if let Some(editor) = super::custom_editor::Descriptor::parse(entry) {
                index.editors.push(editor);
            }
        },
    },
    Handler {
        point: "ui.fileIcon",
        version: 1,
        mount: |index, entry| index.icons.insert(entry),
    },
    Handler {
        point: "ui.folderIcon",
        version: 1,
        mount: |index, entry| index.icons.insert_folder(entry),
    },
    Handler {
        point: "ui.toolWindow",
        version: 1,
        mount: |index, entry| {
            index.add_window(
                entry,
                Page::Panel {
                    provider: entry.plugin_id.clone(),
                    id: entry.id.clone(),
                    content: entry.config.clone(),
                },
            )
        },
    },
    Handler {
        point: "ui.quickPick",
        version: 1,
        mount: |index, entry| {
            let Some(actions) = entry.config["actions"].as_array() else {
                return;
            };
            index.add_window(
                entry,
                Page::Picker {
                    provider: entry.plugin_id.clone(),
                    title: entry.config["title"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(128)
                        .collect(),
                    commands: actions
                        .iter()
                        .take(128)
                        .filter_map(|id| id.as_str().map(str::to_owned))
                        .collect(),
                },
            )
        },
    },
];

#[derive(Default)]
pub(super) struct Workbench {
    pub(super) editors: Vec<super::custom_editor::Descriptor>,
    icons: FileIcons,
    windows: Vec<(String, Page)>,
}

impl Workbench {
    pub(super) fn collect(snapshot: &Catalog) -> Self {
        let mut index = Self::default();
        for entry in &snapshot.extensions {
            if let Some(slot) = HANDLERS
                .iter()
                .find(|slot| slot.point == entry.point && slot.version == entry.version)
            {
                (slot.mount)(&mut index, entry);
            }
        }
        index
    }

    fn add_window(&mut self, entry: &Extension, page: Page) {
        let Some(title) = entry.config["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let label = format!(
            "{} · {}",
            title.chars().take(64).collect::<String>(),
            entry.plugin_id
        );
        self.windows.push((label, page));
    }
}

pub(crate) fn tool_windows() -> Vec<Item> {
    workbench()
        .windows
        .iter()
        .map(|(label, page)| {
            let page = page.clone();
            command(label.clone(), true, move || show(Some(page.clone())))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::plugin::Extension;
    use serde_json::json;

    fn sample() -> Workbench {
        let mut snapshot = Catalog::default();
        for (point, config) in [
            (
                "ui.fileIcon",
                json!({"filenames":["special.ets"],"path":"<svg />"}),
            ),
            (
                "ui.fileIcon",
                json!({"extensions":["ets"],"filenames":["Arkfile"],"path":"M3 3H21V21H3Z","color":"#118877"}),
            ),
            (
                "ui.folderIcon",
                json!({"folders":["*"],"icon":"Folder","expandedIcon":"FolderOpen"}),
            ),
            (
                "ui.folderIcon",
                json!({"folders":["src"],"path":"M3 6H9L12 9H21V19H3Z","expandedPath":"M2 20L5 10H22L19 20Z","color":"#118877","expandedColor":"#2244aa"}),
            ),
        ] {
            snapshot.extensions.push(Extension {
                point: point.into(),
                version: 1,
                config,
                ..Default::default()
            });
        }
        Workbench::collect(&snapshot)
    }

    #[test]
    fn a_rule_is_shared_across_filenames_and_folders_do_not_override_files() {
        let icons = sample().icons;
        let Glyph::Custom(file) = &icons.lookup("special.ets").unwrap().glyph else {
            panic!("expected extension fallback");
        };
        let Glyph::Custom(named) = &icons.lookup("Arkfile").unwrap().glyph else {
            panic!("expected named rule");
        };
        assert!(Arc::ptr_eq(file, named));
        assert_eq!(
            icons.resolve("src", Some(LanguageId::ArkTs), None).0,
            Lucide::FileCodeCorner.source()
        );
        assert_eq!(
            icons.resolve("other.ets", None, Some(true)).0,
            Lucide::FolderOpen.source()
        );
        let folded = icons.resolve("src", None, Some(false));
        let expanded = icons.resolve("src", None, Some(true));
        assert_ne!(folded.0, expanded.0);
        assert_eq!(
            folded.1,
            Tone::Custom(AdaptiveColor::rgb(0x118877, 0x118877))
        );
        assert_eq!(
            expanded.1,
            Tone::Custom(AdaptiveColor::rgb(0x2244aa, 0x2244aa))
        );
    }

    #[component]
    fn IconBindings() -> impl IntoElement {
        let enabled = signal(true);
        let opened = signal(false);
        let plugin = Arc::new(sample());
        let empty = Arc::new(Workbench::default());
        let index = move || {
            if enabled.get() {
                plugin.clone()
            } else {
                empty.clone()
            }
        };
        let file = icon_binding(index.clone(), || "main.ets".into(), None, None);
        let folder = icon_binding(
            index,
            || "src".into(),
            None,
            Some(computed(move || opened.get())),
        );
        view()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(move || opened.set(true))
                    .child(text("Expand")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || enabled.set(false))
                    .child(text("Disable icons")),
            )
            .child(svg(move || file.get().0).w(px(16.0)).h(px(16.0)))
            .child(svg(move || folder.get().0).w(px(16.0)).h(px(16.0)))
            .child(text(move || {
                let (glyph, tint) = folder.get();
                if file.get().0 == Lucide::FileCodeCorner.source()
                    && glyph == Lucide::FolderOpen.source()
                {
                    "Built-in icons"
                } else if tint == Tone::Custom(AdaptiveColor::rgb(0x2244aa, 0x2244aa)) {
                    "Custom expanded"
                } else {
                    "Custom folded"
                }
            }))
    }

    #[test]
    fn existing_rows_react_to_expansion_and_catalog_removal() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<IconBindings>(),
        ))
        .expect("start icons");
        app.wait_for("Custom folded")?;
        app.press("Expand")?;
        app.wait_for("Custom expanded")?;
        app.press("Disable icons")?;
        app.wait_for("Built-in icons")
    }

    #[test]
    fn file_icons_prioritize_exact_names_and_ignore_unrecognized_versions() {
        let mut catalog = Catalog::default();
        for (version, config) in [
            (
                2,
                serde_json::json!({"icon":"FileText","extensions":["demo"]}),
            ),
            (
                1,
                serde_json::json!({"icon":"CodeXml","extensions":["demo"],"color":"#aa7700"}),
            ),
            (
                1,
                serde_json::json!({"icon":"Palette","filenames":["theme.demo"]}),
            ),
        ] {
            catalog.extensions.push(Extension {
                point: "ui.fileIcon".into(),
                version,
                config,
                ..Default::default()
            });
        }
        let icons = Workbench::collect(&catalog).icons;
        assert_eq!(
            icons.lookup("theme.demo").unwrap().image().0,
            Lucide::Palette.source()
        );
        assert_eq!(
            icons.lookup("sample.DEMO").unwrap().image().0,
            Lucide::CodeXml.source()
        );
        assert!(icons.lookup("sample.demo").unwrap().tint.is_some());
        assert!(icons.lookup("sample.ets").is_none());
    }

    fn zed_icon_catalog() -> Catalog {
        use open_deveco_core::plugin::{DirectoryIconSet, FileIconEntry};

        let ok_svg: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#2288ff"/></svg>"##
                .as_slice(),
        );
        let dark_svg: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="#ffcc44"/></svg>"##
                .as_slice(),
        );
        let evil_svg: Arc<[u8]> = Arc::from(
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><script>alert(1)</script></svg>"#
                .as_slice(),
        );

        let light = IconTheme {
            id: "zed.demo.light".into(),
            plugin_id: "demo-icons".into(),
            family: "Demo Icons".into(),
            name: "Demo Light".into(),
            appearance: Some(ThemeAppearance::Light),
            directory_icons: DirectoryIconSet {
                collapsed: Some("icons/folder-closed.svg".into()),
                expanded: Some("icons/folder-open.svg".into()),
            },
            named_directory_icons: BTreeMap::from([(
                "src".into(),
                DirectoryIconSet {
                    collapsed: Some("icons/folder-src.svg".into()),
                    expanded: Some("icons/folder-src-open.svg".into()),
                },
            )]),
            chevron_icons: DirectoryIconSet {
                collapsed: Some("icons/chevron-right.svg".into()),
                expanded: Some("icons/chevron-down.svg".into()),
            },
            file_stems: BTreeMap::from([("Cargo.toml".into(), "cargo".into())]),
            file_suffixes: BTreeMap::from([
                ("ts".into(), "ts".into()),
                ("d.ts".into(), "dts".into()),
                ("xss".into(), "evil".into()),
            ]),
            file_icons: BTreeMap::from([
                (
                    "default".into(),
                    FileIconEntry {
                        path: "icons/default.svg".into(),
                    },
                ),
                (
                    "cargo".into(),
                    FileIconEntry {
                        path: "icons/cargo.svg".into(),
                    },
                ),
                (
                    "ts".into(),
                    FileIconEntry {
                        path: "icons/ts.svg".into(),
                    },
                ),
                (
                    "dts".into(),
                    FileIconEntry {
                        path: "icons/dts.svg".into(),
                    },
                ),
                (
                    "evil".into(),
                    FileIconEntry {
                        path: "icons/evil.svg".into(),
                    },
                ),
            ]),
            assets: BTreeMap::from([
                ("icons/folder-closed.svg".into(), ok_svg.clone()),
                ("icons/folder-open.svg".into(), ok_svg.clone()),
                ("icons/folder-src.svg".into(), ok_svg.clone()),
                ("icons/folder-src-open.svg".into(), ok_svg.clone()),
                ("icons/chevron-right.svg".into(), ok_svg.clone()),
                ("icons/chevron-down.svg".into(), ok_svg.clone()),
                ("icons/default.svg".into(), ok_svg.clone()),
                ("icons/cargo.svg".into(), ok_svg.clone()),
                ("icons/ts.svg".into(), ok_svg.clone()),
                ("icons/dts.svg".into(), ok_svg),
                ("icons/evil.svg".into(), evil_svg),
            ]),
        };

        let dark = IconTheme {
            id: "zed.demo.dark".into(),
            plugin_id: "demo-icons".into(),
            family: "Demo Icons".into(),
            name: "Demo Dark".into(),
            appearance: Some(ThemeAppearance::Dark),
            directory_icons: DirectoryIconSet {
                collapsed: Some("icons/dark-folder.svg".into()),
                expanded: Some("icons/dark-folder-open.svg".into()),
            },
            named_directory_icons: BTreeMap::from([(
                "src".into(),
                DirectoryIconSet {
                    collapsed: Some("icons/dark-src.svg".into()),
                    expanded: Some("icons/dark-src-open.svg".into()),
                },
            )]),
            chevron_icons: DirectoryIconSet {
                collapsed: Some("icons/dark-chevron-right.svg".into()),
                expanded: Some("icons/dark-chevron-down.svg".into()),
            },
            file_stems: BTreeMap::from([("Cargo.toml".into(), "cargo".into())]),
            file_suffixes: BTreeMap::from([
                ("ts".into(), "ts".into()),
                ("d.ts".into(), "dts".into()),
            ]),
            file_icons: BTreeMap::from([
                (
                    "default".into(),
                    FileIconEntry {
                        path: "icons/dark-default.svg".into(),
                    },
                ),
                (
                    "cargo".into(),
                    FileIconEntry {
                        path: "icons/dark-cargo.svg".into(),
                    },
                ),
                (
                    "ts".into(),
                    FileIconEntry {
                        path: "icons/dark-ts.svg".into(),
                    },
                ),
                (
                    "dts".into(),
                    FileIconEntry {
                        path: "icons/dark-dts.svg".into(),
                    },
                ),
            ]),
            assets: BTreeMap::from([
                ("icons/dark-folder.svg".into(), dark_svg.clone()),
                ("icons/dark-folder-open.svg".into(), dark_svg.clone()),
                ("icons/dark-src.svg".into(), dark_svg.clone()),
                ("icons/dark-src-open.svg".into(), dark_svg.clone()),
                ("icons/dark-chevron-right.svg".into(), dark_svg.clone()),
                ("icons/dark-chevron-down.svg".into(), dark_svg.clone()),
                ("icons/dark-default.svg".into(), dark_svg.clone()),
                ("icons/dark-cargo.svg".into(), dark_svg.clone()),
                ("icons/dark-ts.svg".into(), dark_svg.clone()),
                ("icons/dark-dts.svg".into(), dark_svg),
            ]),
        };

        Catalog {
            generation: 1,
            icon_themes: vec![light, dark],
            ..Default::default()
        }
    }

    struct MockIconPlugins(Arc<Catalog>);

    impl open_deveco_core::plugin::PluginService for MockIconPlugins {
        fn catalog(&self) -> Arc<Catalog> {
            self.0.clone()
        }
    }

    struct RestoreIconEnv(open_deveco_core::AppServices);

    impl Drop for RestoreIconEnv {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[test]
    fn zed_icon_theme_resolution_precedence_light_dark_and_malicious_svg_fallback() {
        let catalog = zed_icon_catalog();
        let light = catalog
            .resolve_icon_theme(Some("zed.demo.light"), ThemeAppearance::Light)
            .expect("light icon theme");
        let dark = catalog
            .resolve_icon_theme(Some("zed.demo.light"), ThemeAppearance::Dark)
            .expect("dark icon theme pairing");
        assert_eq!(dark.id, "zed.demo.dark");

        let resolve_key = |theme: &IconTheme, name, expanded| match resolve_zed_icon_theme_asset(
            theme, name, expanded, 24, "#222222",
        ) {
            Some(ResolvedIcon::Raster { key, .. }) => key,
            _ => panic!("expected raster icon for {name}"),
        };

        assert_eq!(
            resolve_key(light, "src", Some(false)),
            "icons/folder-src.svg"
        );
        assert_eq!(
            resolve_key(light, "SRC", Some(true)),
            "icons/folder-src-open.svg"
        );
        assert_eq!(
            resolve_key(light, "other", Some(false)),
            "icons/folder-closed.svg"
        );
        assert_eq!(resolve_key(light, "Cargo.toml", None), "icons/cargo.svg");
        assert_eq!(resolve_key(light, "types.d.ts", None), "icons/dts.svg");
        assert_eq!(resolve_key(light, "index.ts", None), "icons/ts.svg");
        assert_eq!(
            resolve_key(light, "README.unknown", None),
            "icons/default.svg"
        );
        // Malicious script-only SVG fails sanitization and falls back to safe theme default icon.
        assert_eq!(resolve_key(light, "exploit.xss", None), "icons/default.svg");
        assert_eq!(
            resolve_key(dark, "Cargo.toml", None),
            "icons/dark-cargo.svg"
        );
        assert_eq!(
            resolve_key(dark, "other", Some(false)),
            "icons/dark-folder.svg"
        );
    }

    #[component]
    fn ZedIconsView() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::theme::choose_icon_theme(false, Some("zed.demo.light".into()));
        let expanded = signal(false);
        let dir_open = computed(move || expanded.get());
        view()
            .flex_col()
            .gap_2()
            .child(
                nsh_base::button()
                    .test_id("toggle-dir")
                    .on_press(move || expanded.update(|open| *open = !*open))
                    .child(text("Toggle Dir")),
            )
            .child(tree_chevron(move || !expanded.get()))
            .child(project_tree_icon(
                || "src".into(),
                None,
                Some(dir_open),
                Some(ProjectDirectoryRole::Source),
            ))
            .child(project_tree_icon(
                || "other".into(),
                None,
                Some(dir_open),
                None,
            ))
            .child(file_icon(|| "Cargo.toml".into(), None, None))
            .child(file_icon(|| "api.d.ts".into(), None, None))
            .child(file_icon(|| "bad.xss".into(), None, None))
    }

    #[test]
    fn zed_icon_theme_renders_across_light_and_dark_tree_tabs_and_chevron() -> Result<(), String> {
        let old = crate::services::app_services();
        let _restore = RestoreIconEnv(old.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: Arc::new(MockIconPlugins(Arc::new(zed_icon_catalog()))),
            ..old
        });

        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<ZedIconsView>());
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        let mut app = Headless::start(cfg).expect("start zed icon view");

        for expected in [
            "id:zed-icon:icons/chevron-right.svg",
            "id:zed-icon:icons/folder-src.svg",
            "id:zed-icon:icons/folder-closed.svg",
            "id:zed-icon:icons/cargo.svg",
            "id:zed-icon:icons/dts.svg",
            "id:zed-icon:icons/default.svg",
        ] {
            app.wait_for(expected)?;
        }

        app.press("id:toggle-dir")?;
        app.wait_for("id:zed-icon:icons/chevron-down.svg")?;
        app.wait_for("id:zed-icon:icons/folder-src-open.svg")?;
        app.wait_for("id:zed-icon:icons/folder-open.svg")?;

        app.set_environment("dark", |env| {
            env.color_scheme = nsh_core::platform::ColorScheme::Dark;
        })?;
        for expected in [
            "id:zed-icon:icons/dark-chevron-down.svg",
            "id:zed-icon:icons/dark-src-open.svg",
            "id:zed-icon:icons/dark-folder-open.svg",
            "id:zed-icon:icons/dark-cargo.svg",
            "id:zed-icon:icons/dark-dts.svg",
        ] {
            app.wait_for(expected)?;
        }
        Ok(())
    }
}
