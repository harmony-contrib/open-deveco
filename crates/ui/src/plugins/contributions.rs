//! Host-owned extension points backed by declarative v1 contributions.
use std::{collections::BTreeMap, path::Path, sync::Arc};

use nsh_core::{element::ImageSrc, prelude::*};
use open_deveco_core::plugin::{Catalog, Extension};
use serde_json::Value;

use crate::{
    controls::menu_action,
    icons::{Lucide, PathIcon},
};

use super::controller::{Page, show, workbench};

/// A deliberately small Lucide vocabulary keeps the rest of the catalog
/// out of the application and prevents a plugin from injecting SVG markup.
fn icon(name: &str) -> Option<Lucide> {
    Some(match name {
        "Folder" => Lucide::Folder,
        "FolderOpen" => Lucide::FolderOpen,
        "FileCode" => Lucide::FileCode,
        "FileCodeCorner" => Lucide::FileCodeCorner,
        "FileBraces" => Lucide::FileBraces,
        "FileText" => Lucide::FileText,
        "FileImage" => Lucide::FileImage,
        "FileCog" => Lucide::FileCog,
        "FileType" => Lucide::FileType,
        "FileTerminal" => Lucide::FileTerminal,
        "Braces" => Lucide::Braces,
        "Database" => Lucide::Database,
        "Package" => Lucide::Package,
        "Puzzle" => Lucide::Puzzle,
        "Palette" => Lucide::Palette,
        "CodeXml" => Lucide::CodeXml,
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

    fn image(&self) -> (ImageSrc, Option<AdaptiveColor>) {
        let source = match &self.glyph {
            Glyph::Named(name) => name.source(),
            Glyph::Custom(icon) => icon.source(),
        };
        let tint = self.tint.or_else(|| {
            matches!(self.glyph, Glyph::Named(Lucide::Braces)).then_some(crate::theme::WARNING)
        });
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

    fn resolve(
        &self,
        name: &str,
        fallback: Lucide,
        expanded: Option<bool>,
    ) -> (ImageSrc, Option<AdaptiveColor>) {
        let (rule, default) = if let Some(open) = expanded {
            let pair = self.folders.get(name).or_else(|| self.folders.get("*"));
            (
                pair.map(|states| &states[usize::from(open)]),
                if open {
                    Lucide::FolderOpen
                } else {
                    Lucide::Folder
                },
            )
        } else {
            (self.lookup(name), fallback)
        };
        rule.map(Rule::image).unwrap_or_else(|| {
            Rule {
                glyph: Glyph::Named(default),
                tint: None,
            }
            .image()
        })
    }
}

/// Both editor tabs and the tree subscribe to the same generation-scoped
/// index. No file content is read and custom SVG is generated only on a hit.
pub(crate) fn file_icon(
    name: impl Fn() -> SharedString + 'static,
    fallback: Lucide,
    expanded: Option<Memo<bool>>,
    tint: impl Fn(Option<AdaptiveColor>) -> Hsla + 'static,
) -> impl IntoElement {
    let image = icon_binding(workbench, name, fallback, expanded);
    svg(move || image.get().0)
        .w(px(13.5))
        .h(px(13.5))
        .flex_shrink_0()
        .text_color(move || tint(image.with(|(_, tint)| *tint)))
}

fn icon_binding(
    index: impl Fn() -> Arc<Workbench> + 'static,
    name: impl Fn() -> SharedString + 'static,
    fallback: Lucide,
    expanded: Option<Memo<bool>>,
) -> Memo<(ImageSrc, Option<AdaptiveColor>)> {
    let name = computed(name);
    computed(move || {
        index()
            .icons
            .resolve(&name.get(), fallback, expanded.map(|open| open.get()))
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

pub(crate) fn tool_windows() -> AnyElement {
    dynamic(|| {
        workbench()
            .windows
            .iter()
            .map(|(label, page)| {
                let page = page.clone();
                menu_action(SharedString::from(label.clone()), move || {
                    show(Some(page.clone()))
                })
                .into_element()
            })
            .collect::<Vec<_>>()
    })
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
            icons.resolve("src", Lucide::FileCode, None).0,
            Lucide::FileCode.source()
        );
        assert_eq!(
            icons.resolve("other.ets", Lucide::FileCode, Some(true)).0,
            Lucide::FolderOpen.source()
        );
        let folded = icons.resolve("src", Lucide::FileCode, Some(false));
        let expanded = icons.resolve("src", Lucide::FileCode, Some(true));
        assert_ne!(folded.0, expanded.0);
        assert_eq!(folded.1, Some(AdaptiveColor::rgb(0x118877, 0x118877)));
        assert_eq!(expanded.1, Some(AdaptiveColor::rgb(0x2244aa, 0x2244aa)));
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
        let file = icon_binding(index.clone(), || "main.ets".into(), Lucide::FileCode, None);
        let folder = icon_binding(
            index,
            || "src".into(),
            Lucide::Folder,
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
                if file.get().0 == Lucide::FileCode.source() && glyph == Lucide::FolderOpen.source()
                {
                    "Built-in icons"
                } else if tint == Some(AdaptiveColor::rgb(0x2244aa, 0x2244aa)) {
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
}
