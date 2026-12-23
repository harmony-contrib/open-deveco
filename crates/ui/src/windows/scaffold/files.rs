//! A single physical destination drives both File > New and the tree menu.
use super::*;
use crate::controls::{menu_action, popup_menu, select_trigger, text_field};
use open_deveco_core::model::FileTemplate;
use open_deveco_core::{
    ResourceColorMode, ResourceDensity, ResourceDevice, ResourceOrientation, ResourceQualifier,
};

#[derive(Default)]
pub(crate) struct NewContext {
    root: PathBuf,
    directory: PathBuf,
    resource: Option<PathBuf>,
    module: Option<ModuleKind>,
    ets: bool,
    valid: bool,
}

impl NewContext {
    pub(crate) fn at(dir: Option<&str>) -> Self {
        let Ok((project, path, _)) = scaffold::context(dir) else {
            return Self::default();
        };
        Self::resolve(&project, &path)
    }

    fn resolve(project: &ProjectInfo, path: &Path) -> Self {
        let Ok(relative) = path.strip_prefix(&project.root) else {
            return Self::default();
        };
        if relative.components().any(|c| match c {
            std::path::Component::Normal(name) => {
                name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("oh_modules")
            }
            _ => true,
        }) {
            return Self::default();
        }
        let mut dest = Self {
            root: project.root.clone(),
            directory: relative.into(),
            valid: true,
            ..Default::default()
        };
        if relative.starts_with("AppScope/resources") {
            dest.resource = Some("AppScope/resources".into());
        }
        if let Some(module) = project
            .modules
            .iter()
            .filter(|m| path.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count())
            && let Ok(base) = module.root.strip_prefix(&project.root)
        {
            let sub = relative.strip_prefix(base).expect("module ancestor");
            // Page generators register the route in src/main/module.json5.
            // A plain .ets file can use a test folder without redirecting it
            // into production or editing the production route profile.
            dest.ets = sub.starts_with("src/main/ets");
            let cpp = sub.starts_with("src/main/cpp") || sub.starts_with("cpp");
            if !cpp {
                dest.module = Some(module.kind);
                dest.resource = Some(base.join("src/main/resources"));
            }
        }
        dest
    }

    pub(crate) fn allows(&self, kind: Kind) -> bool {
        if kind == Kind::Module {
            return self.valid;
        }
        let Some(module) = self.module else {
            return false;
        };
        match kind {
            Kind::Page
            | Kind::Navigation
            | Kind::Component
            | Kind::SharedPage
            | Kind::PagePackage
            | Kind::MapPage
            | Kind::PaymentPage
            | Kind::IapPage => self.ets && kind.can_use(module),
            _ => kind.can_use(module),
        }
    }
    pub(crate) fn valid(&self) -> bool {
        self.valid
    }
    pub(crate) fn module_kind(&self) -> Option<ModuleKind> {
        self.module
    }
    pub(crate) fn arkts(&self) -> bool {
        self.module.is_some()
    }
    pub(crate) fn resources(&self) -> bool {
        self.resource.is_some()
    }
    pub(crate) fn cpp(&self) -> bool {
        self.valid
    }

    /// Absolute path of the `media` directory where an Image Asset is created.
    pub(crate) fn media_dir(&self) -> Option<PathBuf> {
        let base = self.resource.as_ref()?;
        if self.root.as_os_str().is_empty() {
            return None;
        }
        let qualifier = self
            .directory
            .strip_prefix(base)
            .ok()
            .and_then(|rel| rel.components().next())
            .and_then(|part| part.as_os_str().to_str())
            .filter(|part| {
                *part != "base"
                    && ResourceQualifier::from_folder(part).is_some()
                    && *part != "rawfile"
            })
            .unwrap_or("base");
        Some(self.root.join(base).join(qualifier).join("media"))
    }

    fn resource_base(&self) -> Option<PathBuf> {
        self.resource.clone()
    }

    fn resource_dir(&self, folder: Option<&str>) -> Option<PathBuf> {
        let base = self.resource.as_ref()?;
        if let Some(folder) = folder {
            let qualifier = self
                .directory
                .strip_prefix(base)
                .ok()
                .and_then(|rel| rel.iter().next())
                .filter(|s| *s != "rawfile" && *s != "resfile")
                .unwrap_or_else(|| std::ffi::OsStr::new("base"));
            Some(base.join(qualifier).join(folder))
        } else if self.directory.starts_with(base) {
            Some(self.directory.clone())
        } else {
            Some(base.clone())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScriptKind {
    Js,
    Hml,
    Css,
}

impl ScriptKind {
    pub(crate) const fn default_name(self) -> &'static str {
        match self {
            Self::Js => "index.js",
            Self::Hml => "index.hml",
            Self::Css => "index.css",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Arkts,
    Js,
    Hml,
    Css,
    Resource,
    Directory,
}
impl Mode {
    fn key(self) -> &'static str {
        match self {
            Self::Arkts => "project_wizard.new_arkts",
            Self::Js => "new_menu.new_js",
            Self::Hml => "new_menu.new_hml",
            Self::Css => "new_menu.new_css",
            Self::Resource => "project_wizard.new_resource",
            Self::Directory => "project_wizard.new_resource_dir",
        }
    }
    fn extension(self) -> &'static str {
        match self {
            Self::Arkts => "ets",
            Self::Js => "js",
            Self::Hml => "hml",
            Self::Css => "css",
            Self::Resource => "json",
            Self::Directory => "",
        }
    }
}

const RESOURCES: [(&str, &str); 11] = [
    ("string", "element"),
    ("color", "element"),
    ("float", "element"),
    ("profile", "profile"),
    ("boolean", "element"),
    ("intarray", "element"),
    ("integer", "element"),
    ("plural", "element"),
    ("strarray", "element"),
    ("pattern", "element"),
    ("symbol", "element"),
];

#[derive(Clone, Default)]
struct FileDraft {
    mode: Mode,
    root: PathBuf,
    directory: PathBuf,
    profile: PathBuf,
    templates: Vec<FileTemplate>,
    selected: usize,
    name: String,
    qualifier: ResourceQualifier,
    error: String,
    busy: bool,
}
impl FileDraft {
    fn target(&self) -> Option<PathBuf> {
        let name = self.name.trim();
        let ext = self.mode.extension();
        let dir = match self.mode {
            Mode::Arkts | Mode::Js | Mode::Hml | Mode::Css => &self.directory,
            Mode::Resource => {
                if RESOURCES.get(self.selected)?.1 == "profile" {
                    &self.profile
                } else {
                    &self.directory
                }
            }
            Mode::Directory => &self.directory,
        };
        let stem = if self.mode == Mode::Directory || ext.is_empty() {
            name
        } else {
            name.strip_suffix(&format!(".{ext}")).unwrap_or(name)
        };
        if stem.is_empty()
            || stem.starts_with('.')
            || stem.ends_with(['.', ' '])
            || stem.contains(['/', '\\', ':', '?', '*', '"', '<', '>', '|'])
            || stem.chars().any(char::is_control)
            || stem.eq_ignore_ascii_case("oh_modules")
            || self.mode == Mode::Resource
                && (!stem.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            || self.mode == Mode::Directory && ResourceQualifier::from_folder(stem).is_none()
        {
            return None;
        }
        let file = if ext.is_empty() {
            stem.to_owned()
        } else {
            format!("{stem}.{ext}")
        };
        Some(dir.join(file))
    }
    fn len(&self) -> usize {
        match self.mode {
            Mode::Arkts | Mode::Js | Mode::Hml | Mode::Css => self.templates.len(),
            Mode::Resource => RESOURCES.len(),
            Mode::Directory => 0,
        }
    }
}

fn state() -> Signal<Option<FileDraft>> {
    crate::projects::local()
}
pub(super) fn is_open() -> bool {
    state().with(Option::is_some)
}
fn edit(f: impl FnOnce(&mut FileDraft)) {
    state().update(|draft| {
        if let Some(d) = draft
            && !d.busy
        {
            d.error.clear();
            f(d);
        }
    })
}
fn open(mode: Mode, dir: Option<&str>) {
    if super::is_open() {
        return;
    }
    let dest = NewContext::at(dir);
    let mut d = FileDraft {
        mode,
        root: dest.root.clone(),
        ..Default::default()
    };
    match mode {
        Mode::Arkts if dest.arkts() => {
            d.directory = dest.directory;
            d.templates = store::arkts_templates();
        }
        Mode::Js | Mode::Hml | Mode::Css if dest.arkts() => {
            d.directory = dest.directory;
            let ext = mode.extension();
            d.templates = store::file_templates(ext);
            d.name = match mode {
                Mode::Js => ScriptKind::Js.default_name(),
                Mode::Hml => ScriptKind::Hml.default_name(),
                Mode::Css => ScriptKind::Css.default_name(),
                _ => "",
            }
            .into();
        }
        Mode::Resource if dest.resources() => {
            d.directory = dest.resource_dir(Some("element")).unwrap();
            d.profile = dest.resource_dir(Some("profile")).unwrap();
            if dest.directory == d.profile {
                d.selected = 3;
            }
        }
        Mode::Directory if dest.resources() => {
            d.directory = dest
                .resource_base()
                .or_else(|| dest.resource_dir(None))
                .unwrap();
        }
        _ => return,
    }
    state().set(Some(d));
}
pub(crate) fn new_arkts(dir: Option<&str>) {
    open(Mode::Arkts, dir)
}
pub(crate) fn new_script(dir: Option<&str>, kind: ScriptKind) {
    let mode = match kind {
        ScriptKind::Js => Mode::Js,
        ScriptKind::Hml => Mode::Hml,
        ScriptKind::Css => Mode::Css,
    };
    open(mode, dir)
}
pub(crate) fn new_image_asset(dir: Option<&str>) {
    if super::is_open() {
        return;
    }
    let context = NewContext::at(dir);
    let media_dir = context.media_dir().filter(|dir| dir.is_dir());
    store::open_layered_icon(media_dir);
}
pub(crate) fn new_resource(dir: Option<&str>) {
    open(Mode::Resource, dir)
}
pub(crate) fn new_resource_dir(dir: Option<&str>) {
    open(Mode::Directory, dir)
}
fn dismiss() {
    if !state().with_untracked(|s| s.as_ref().is_some_and(|d| d.busy)) {
        state().set(None);
    }
}
fn complete(result: Result<(), String>) {
    match result {
        Ok(()) => state().set(None),
        Err(error) => state().update(|s| {
            if let Some(d) = s {
                d.busy = false;
                d.error = error;
            }
        }),
    }
}
fn submit() {
    let Some(d) = state().get_untracked() else {
        return;
    };
    if d.busy {
        return;
    }
    let Some(path) = d.target() else {
        edit(|d| d.error = nsh_core::t!("inline.invalid_name"));
        return;
    };
    if !store::workspace_folders().contains(&d.root) {
        dismiss();
        return;
    }
    edit(|d| d.busy = true);
    if matches!(d.mode, Mode::Arkts | Mode::Js | Mode::Hml | Mode::Css) {
        let template = d
            .templates
            .get(d.selected)
            .cloned()
            .unwrap_or(FileTemplate {
                name: d.mode.extension().to_uppercase(),
                file: open_deveco_core::model::TemplateFile {
                    extension: d.mode.extension().into(),
                    text: String::new(),
                },
                ..Default::default()
            });
        store::create_arkts(&d.root, &path, template, complete);
        return;
    }
    let project = crate::services::app_services().project;
    let folder = d.mode == Mode::Directory;
    let current = store::current_project_root();
    let dest = d.root.join(&path);
    crate::plugins::background_task(
        move |_| {
            if folder {
                project.create_project_entry(&d.root, &path, true)
            } else {
                let (kind, group) = RESOURCES[d.selected];
                let body = if group == "profile" {
                    "{}\n".into()
                } else {
                    format!("{{\n  \"{kind}\": []\n}}\n")
                };
                project.create_resource_file(&d.root, &path, &body)
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            if store::current_project_root() != current
                || store::current_screen() != store::AppScreen::Workspace
            {
                state().set(None);
                return;
            }
            if result.is_ok() {
                store::refresh_workspace_tree();
                if !folder {
                    store::open_diagnostic_location(dest, 1, 1);
                }
            }
            complete(result);
        },
    );
}
fn qualifier_picker() -> impl IntoElement {
    let choices = |label: &'static str,
                   value: Option<String>,
                   options: Vec<(String, String)>,
                   clear: bool,
                   set: fn(&mut FileDraft, Option<String>)| {
        let current = value.unwrap_or_else(|| tr_string("resource_qualifier.none")());
        let mut menu = popup_menu().trigger(
            select_trigger()
                .w_full()
                .h(px(28.))
                .test_id(label)
                .child(text(current).flex_1().truncate().text_size(px(12.5)))
                .child(crate::controls::lucide_icon(
                    Lucide::ChevronDown,
                    13.,
                    || color(theme().muted_foreground),
                )),
        );
        if clear {
            let label = tr_string("resource_qualifier.none")();
            menu = menu.child(menu_action(label, move || {
                edit(|d| {
                    set(d, None);
                    d.name = d.qualifier.build().unwrap_or_default();
                })
            }));
        }
        for (key, name) in options {
            let target = key.clone();
            menu = menu.child(menu_action(name, move || {
                edit(|d| {
                    set(d, Some(target.clone()));
                    d.name = d.qualifier.build().unwrap_or_default();
                })
            }));
        }
        menu
    };
    let orientation = choices(
        "qualifier-orientation",
        state()
            .with(|s| s.as_ref().and_then(|d| d.qualifier.orientation))
            .map(|v| {
                tr_string(if v == ResourceOrientation::Vertical {
                    "resource_qualifier.opt_vertical"
                } else {
                    "resource_qualifier.opt_horizontal"
                })()
            }),
        ResourceOrientation::ALL
            .into_iter()
            .map(|v| {
                (
                    v.id().to_owned(),
                    tr_string(if v == ResourceOrientation::Vertical {
                        "resource_qualifier.opt_vertical"
                    } else {
                        "resource_qualifier.opt_horizontal"
                    })(),
                )
            })
            .collect(),
        true,
        |d, value| {
            d.qualifier.orientation = value.as_deref().and_then(ResourceOrientation::from_id);
        },
    );
    let device = choices(
        "qualifier-device",
        state()
            .with(|s| s.as_ref().and_then(|d| d.qualifier.device))
            .map(|v| v.id().to_owned()),
        ResourceDevice::ALL
            .into_iter()
            .map(|v| (v.id().to_owned(), v.id().to_owned()))
            .collect(),
        true,
        |d, value| d.qualifier.device = value.as_deref().and_then(ResourceDevice::from_id),
    );
    let color = choices(
        "qualifier-color",
        state()
            .with(|s| s.as_ref().and_then(|d| d.qualifier.color_mode))
            .map(|v| {
                tr_string(if v == ResourceColorMode::Light {
                    "resource_qualifier.opt_light"
                } else {
                    "resource_qualifier.opt_dark"
                })()
            }),
        ResourceColorMode::ALL
            .into_iter()
            .map(|v| {
                (
                    v.id().to_owned(),
                    tr_string(if v == ResourceColorMode::Light {
                        "resource_qualifier.opt_light"
                    } else {
                        "resource_qualifier.opt_dark"
                    })(),
                )
            })
            .collect(),
        true,
        |d, value| d.qualifier.color_mode = value.as_deref().and_then(ResourceColorMode::from_id),
    );
    let density = choices(
        "qualifier-density",
        state()
            .with(|s| s.as_ref().and_then(|d| d.qualifier.density))
            .map(|v| v.id().to_owned()),
        ResourceDensity::ALL
            .into_iter()
            .map(|v| (v.id().to_owned(), v.id().to_owned()))
            .collect(),
        true,
        |d, value| d.qualifier.density = value.as_deref().and_then(ResourceDensity::from_id),
    );
    let field = |id: &'static str,
                 key: &'static str,
                 get: fn(&FileDraft) -> Option<&str>,
                 set: fn(&mut FileDraft, Option<String>)| {
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                text(tr(key))
                    .w(px(108.))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text_field()
                    .test_id(id)
                    .flex_1()
                    .h(px(28.))
                    .value(move || {
                        state().with(|s| s.as_ref().and_then(get).unwrap_or_default().to_owned())
                    })
                    .on_change(move |v: &str| {
                        let value = v.trim();
                        edit(|d| {
                            set(
                                d,
                                if value.is_empty() {
                                    None
                                } else {
                                    Some(value.to_owned())
                                },
                            );
                            d.name = d.qualifier.build().unwrap_or_default();
                        })
                    }),
            )
    };
    view()
        .w_full()
        .flex_col()
        .gap_1p5()
        .child(field(
            "qualifier-mcc",
            "resource_qualifier.mcc",
            |d| d.qualifier.mcc.as_deref(),
            |d, value| d.qualifier.mcc = value,
        ))
        .child(field(
            "qualifier-mnc",
            "resource_qualifier.mnc",
            |d| d.qualifier.mnc.as_deref(),
            |d, value| d.qualifier.mnc = value,
        ))
        .child(field(
            "qualifier-language",
            "resource_qualifier.language",
            |d| d.qualifier.language.as_deref(),
            |d, value| d.qualifier.language = value,
        ))
        .child(field(
            "qualifier-script",
            "resource_qualifier.script",
            |d| d.qualifier.script.as_deref(),
            |d, value| d.qualifier.script = value,
        ))
        .child(field(
            "qualifier-region",
            "resource_qualifier.region",
            |d| d.qualifier.region.as_deref(),
            |d, value| d.qualifier.region = value,
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .child(orientation)
                .child(device),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .child(color)
                .child(density),
        )
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss);
    let d = state().get_untracked().unwrap_or_default();
    if d.len() > 1 {
        for (key, up) in [("up", true), ("down", false)] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    repeat: true,
                    ..Default::default()
                },
                move |_| {
                    edit(|d| {
                        d.selected = if up {
                            (d.selected + d.len() - 1) % d.len()
                        } else {
                            (d.selected + 1) % d.len()
                        }
                    })
                },
            );
        }
    }
    let input = element_ref();
    let mut list = view().w_full().flex_col().gap_1();
    for i in 0..d.len() {
        let name = if matches!(d.mode, Mode::Arkts | Mode::Js | Mode::Hml | Mode::Css) {
            match d.templates[i].name.as_str() {
                "ArkTS File" => tr_string("project_wizard.arkts")(),
                s => s.to_owned(),
            }
        } else {
            RESOURCES[i].0.to_owned()
        };
        let selected = move || state().with(|d| d.as_ref().is_some_and(|d| d.selected == i));
        list = list.child(
            nsh_base::button()
                .test_id(&format!("new-template-{i}"))
                .w_full()
                .h(px(28.))
                .rounded(px(4.))
                .px_2()
                .items_center()
                .selected(selected)
                .style_when(selected, |s| s.bg(|| theme().accent))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    edit(|d| d.selected = i);
                    nsh_core::element::after_render(move || input.focus());
                })
                .child(text(name).text_size(px(13.))),
        );
    }
    dialog_surface(Lucide::FileCode, d.mode.key()).child(
        view()
            .flex_1()
            .w_full()
            .flex_col()
            .p_3()
            .gap_2()
            .disabled(|| state().with(|s| s.as_ref().is_some_and(|d| d.busy)))
            .child(
                text_field()
                    .test_id("new-template-name")
                    .element_ref(&input)
                    .auto_focus(true)
                    .w_full()
                    .h(px(30.))
                    .placeholder(tr_string(if d.mode == Mode::Directory {
                        "new_menu.qualifier_placeholder"
                    } else {
                        "run_config.name"
                    }))
                    .value(|| {
                        state().with(|s| s.as_ref().map(|d| d.name.clone()).unwrap_or_default())
                    })
                    .on_change(|v: &str| {
                        edit(|d| {
                            d.name = v.to_owned();
                            if d.mode == Mode::Directory
                                && let Some(parsed) = ResourceQualifier::from_folder(v.trim())
                            {
                                d.qualifier = parsed;
                            }
                        })
                    })
                    .on_submit(|_: &str| submit()),
            )
            .child((d.mode == Mode::Directory).then(qualifier_picker))
            .child((d.len() > 0).then(|| {
                text(tr("project_wizard.templates"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            }))
            .child(scroll().flex_1().w_full().min_h(px(0.)).child(list))
            .child(
                text(|| state().with(|s| s.as_ref().map(|d| d.error.clone()).unwrap_or_default()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive),
            ),
    )
}
pub(crate) fn file_window() -> impl IntoElement {
    super::super::tool_window(
        "open-deveco-new-template",
        WindowKind::Dialog,
        (440., 480.),
        || state().with(|d| tr_string(d.as_ref().map(|d| d.mode).unwrap_or_default().key())()),
        is_open,
        |visible| {
            if !visible {
                dismiss()
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::scaffold::NewMenuEntry;
    use open_deveco_core::ModuleInfo;
    use std::time::Duration;

    fn sample() -> ProjectInfo {
        let root = PathBuf::from("/project");
        ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: root.clone(),
            bundle_name: None,
            products: vec![],
            build_modes: vec![],
            modules: vec![ModuleInfo {
                root: root.join("entry"),
                name: "entry".into(),
                kind: ModuleKind::Entry,
                targets: vec![],
                abilities: vec![],
                device_types: vec![],
            }],
        }
    }
    #[test]
    fn menu_context_respects_module_and_resource_boundaries() {
        let project = sample();
        let at = |dir: &str| NewContext::resolve(&project, &project.root.join(dir));
        for path in [
            "",
            "AppScope",
            "entry/src/main/cpp",
            "entry/src/main/cpp/types",
            "entry2/src/main/ets",
        ] {
            let c = at(path);
            assert!(c.cpp() && c.allows(Kind::Module));
            assert!(
                !c.arkts() && !c.resources() && !c.allows(Kind::Page) && !c.allows(Kind::Ability)
            );
        }
        for path in [
            "entry",
            "entry/src/main/resources",
            "entry/src/main/resources/en_US/element",
        ] {
            let c = at(path);
            assert!(c.arkts() && c.resources() && c.allows(Kind::Ability));
            assert!(!c.allows(Kind::Page));
        }
        let test = at("entry/src/ohosTest/ets/pages");
        assert!(test.arkts() && !test.allows(Kind::Navigation) && !test.allows(Kind::Page));
        let c = at("entry/src/main/ets/pages");
        assert!(c.allows(Kind::Page) && c.allows(Kind::Navigation));
        let locale = at("entry/src/main/resources/en_US/element");
        assert_eq!(
            locale.resource_dir(Some("profile")).unwrap(),
            Path::new("entry/src/main/resources/en_US/profile")
        );
        let app = at("AppScope/resources");
        assert!(app.resources() && !app.arkts());
        for path in ["entry/../outside", "entry/oh_modules/pkg", "entry/.git"] {
            let c = at(path);
            assert!(!c.cpp() && !c.arkts() && !c.resources());
        }
    }

    #[test]
    fn file_names_are_leaf_names_and_extensions_are_not_duplicated() {
        let mut d = FileDraft {
            directory: "entry/src/main/ets".into(),
            ..Default::default()
        };
        for name in [
            "",
            " ",
            ".",
            "..",
            ".git",
            "../escape",
            "a/b",
            r"C:\file",
            "x:stream",
            "bad\0",
        ] {
            d.name = name.into();
            assert!(d.target().is_none(), "{name}");
        }
        for name in ["Hello", "Hello.ets"] {
            d.name = name.into();
            assert_eq!(
                d.target().unwrap(),
                Path::new("entry/src/main/ets/Hello.ets")
            );
        }
        d.mode = Mode::Resource;
        d.name = "Colors.json".into();
        d.directory = "entry/src/main/resources/base/element".into();
        assert_eq!(
            d.target().unwrap(),
            Path::new("entry/src/main/resources/base/element/Colors.json")
        );
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .child(primary_button("Create", || {
                state().set(Some(FileDraft {
                    templates: vec![
                        FileTemplate {
                            name: "ArkTS File".into(),
                            ..Default::default()
                        },
                        FileTemplate {
                            name: "View Model".into(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }))
            }))
            .child(file_window())
    }

    #[test]
    fn directory_wizard_builds_canonical_qualifiers_and_rejects_invalid_combinations() {
        let mut d = FileDraft {
            mode: Mode::Directory,
            directory: "entry/src/main/resources".into(),
            ..Default::default()
        };
        d.qualifier = ResourceQualifier {
            mcc: Some("460".into()),
            mnc: Some("0".into()),
            language: Some("zh".into()),
            script: Some("Hans".into()),
            region: Some("CN".into()),
            orientation: Some(ResourceOrientation::Horizontal),
            device: Some(ResourceDevice::Car),
            color_mode: Some(ResourceColorMode::Dark),
            density: Some(ResourceDensity::Xxxldpi),
        };
        d.name = d.qualifier.build().unwrap();
        assert_eq!(
            d.name,
            "mcc460_mnc00-zh_Hans_CN-horizontal-car-dark-xxxldpi"
        );
        assert_eq!(
            d.target().unwrap(),
            Path::new(
                "entry/src/main/resources/mcc460_mnc00-zh_Hans_CN-horizontal-car-dark-xxxldpi"
            )
        );
        d.qualifier.mcc = None;
        assert!(d.qualifier.build().is_none());
        d.qualifier.mcc = Some("46".into());
        assert!(d.qualifier.build().is_none());
        d.qualifier.mcc = Some("460".into());
        d.qualifier.language = Some("zh".into());
        d.qualifier.script = Some("hans".into());
        assert!(d.qualifier.build().is_none());
        assert!(ResourceQualifier::from_folder("zh_CN-land-dark-xxhdpi").is_some());
        let mut file = FileDraft {
            mode: Mode::Js,
            directory: "entry/src/main/ets".into(),
            ..Default::default()
        };
        file.name = "index.js".into();
        assert_eq!(
            file.target().unwrap(),
            Path::new("entry/src/main/ets/index.js")
        );
        file.mode = Mode::Resource;
        file.directory = "entry/src/main/resources/base/element".into();
        file.name = "Colors.json".into();
        assert_eq!(
            file.target().unwrap(),
            Path::new("entry/src/main/resources/base/element/Colors.json")
        );
    }

    fn modules_project() -> ProjectInfo {
        let root = PathBuf::from("/project");
        let module = |name: &str, kind: ModuleKind| ModuleInfo {
            root: root.join(name),
            name: name.into(),
            kind,
            targets: vec![],
            abilities: vec![],
            device_types: vec![],
        };
        ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: root.clone(),
            bundle_name: None,
            products: vec![],
            build_modes: vec![],
            modules: vec![
                module("entry", ModuleKind::Entry),
                module("book", ModuleKind::Har),
                module("shared", ModuleKind::Hsp),
            ],
        }
    }

    fn find_submenu<'a>(entries: &'a [NewMenuEntry], key: &str) -> &'a NewMenuEntry {
        entries
            .iter()
            .find(|entry| entry.key == key)
            .unwrap_or_else(|| panic!("missing submenu {key}"))
    }

    fn child_keys(entry: &NewMenuEntry) -> Vec<&'static str> {
        entry.children.iter().map(|child| child.key).collect()
    }

    #[test]
    fn new_menu_matches_deveco_hierarchy_and_library_allowances() {
        let project = modules_project();
        let at = |dir: &str| NewContext::resolve(&project, &project.root.join(dir));

        let har = at("book/src/main/ets/pages");
        let entries = super::super::new_menu_entries(&har);
        let page = find_submenu(&entries, "new_menu.page");
        let pages = child_keys(page);
        assert!(pages.contains(&"new_menu.page_package"));
        assert!(!pages.contains(&"new_menu.shared_page"));
        let extensions = find_submenu(&entries, "new_menu.extension_ability");
        assert_eq!(
            child_keys(extensions),
            ["new_menu.ext_embedded_ui", "new_menu.ext_work_scheduler"]
        );
        assert!(
            find_submenu(&entries, "new_menu.script_files")
                .children
                .len()
                == 3
        );
        assert!(entries.iter().any(|entry| entry.key == "new_menu.napi"));
        assert!(
            entries
                .iter()
                .any(|entry| entry.key == "new_menu.image_asset")
        );
        assert!(entries.iter().any(|entry| entry.key == "new_menu.arkdata"));
        assert!(
            entries
                .iter()
                .any(|entry| entry.key == "new_menu.cloud_function")
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.key == "new_menu.cloud_object")
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.key == "new_menu.cloud_data")
        );
        assert!(
            find_submenu(&entries, "new_menu.kit")
                .children
                .iter()
                .any(|c| c.key == "new_menu.avsession")
        );

        let hsp = at("shared/src/main/ets/pages");
        let entries = super::super::new_menu_entries(&hsp);
        assert!(
            child_keys(find_submenu(&entries, "new_menu.page")).contains(&"new_menu.shared_page")
        );
        assert_eq!(
            child_keys(find_submenu(&entries, "new_menu.extension_ability")),
            ["new_menu.ext_embedded_ui", "new_menu.ext_work_scheduler"]
        );

        let entry = at("entry/src/main/ets/pages");
        let entries = super::super::new_menu_entries(&entry);
        let pages = child_keys(find_submenu(&entries, "new_menu.page"));
        for key in [
            "new_menu.empty_page",
            "new_menu.map_page",
            "new_menu.payment_page",
            "new_menu.iap_page",
        ] {
            assert!(pages.contains(&key), "{key}");
        }
        let extensions = child_keys(find_submenu(&entries, "new_menu.extension_ability"));
        assert!(extensions.contains(&"new_menu.ext_agent"));
        assert!(extensions.contains(&"new_menu.ext_agent_ui"));
        assert!(extensions.contains(&"new_menu.ext_embedded_ui"));
        assert!(extensions.contains(&"new_menu.ext_work_scheduler"));
        assert!(extensions.contains(&"scaffold.form"));
        assert!(
            child_keys(find_submenu(&entries, "new_menu.service_widget"))
                .contains(&"widget.standalone_dynamic")
        );
    }

    #[test]
    fn name_popup_keeps_invalid_input_and_escape_dismisses_only_the_dialog() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(800.), px(500.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Create")?;
        app.press("Create")?;
        app.wait_for("id:new-template-name")?;
        app.wait_for("id:new-template-0")?;
        app.press("id:new-template-1")?;
        app.type_text("id:new-template-name", "../oops")?;
        app.press_key("enter")?;
        assert_eq!(
            app.screen().input_text("id:new-template-name")?,
            Some("../oops")
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:new-template-name", Duration::from_secs(1))
    }
}
