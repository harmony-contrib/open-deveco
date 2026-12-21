//! A single physical destination drives both File > New and the tree menu.
use super::*;
use crate::controls::text_field;
use open_deveco_core::model::FileTemplate;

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
            Kind::Page | Kind::Navigation | Kind::Component => self.ets,
            _ => kind.can_use(module),
        }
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

type FileAction = (bool, &'static str, fn(Option<&str>));
pub(super) fn actions(context: &NewContext) -> [FileAction; 3] {
    [
        (context.arkts(), "project_wizard.arkts", new_arkts),
        (
            context.resources(),
            "project_wizard.resource_file",
            new_resource,
        ),
        (
            context.resources(),
            "project_wizard.resource_directory",
            new_resource_dir,
        ),
    ]
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Arkts,
    Resource,
    Directory,
}
impl Mode {
    fn key(self) -> &'static str {
        match self {
            Self::Arkts => "project_wizard.new_arkts",
            Self::Resource => "project_wizard.new_resource",
            Self::Directory => "project_wizard.new_resource_dir",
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
    error: String,
    busy: bool,
}
impl FileDraft {
    fn target(&self) -> Option<PathBuf> {
        let name = self.name.trim();
        let (dir, ext) = match self.mode {
            Mode::Arkts => (&self.directory, ".ets"),
            Mode::Resource => (
                if RESOURCES.get(self.selected)?.1 == "profile" {
                    &self.profile
                } else {
                    &self.directory
                },
                ".json",
            ),
            Mode::Directory => (&self.directory, ""),
        };
        let stem = name.strip_suffix(ext).unwrap_or(name);
        if stem.is_empty()
            || stem.starts_with('.')
            || stem.ends_with(['.', ' '])
            || stem.contains(['/', '\\', ':', '?', '*', '"', '<', '>', '|'])
            || stem.chars().any(char::is_control)
            || stem.eq_ignore_ascii_case("oh_modules")
            || self.mode == Mode::Resource
                && (!stem.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        {
            return None;
        }
        Some(dir.join(format!("{stem}{ext}")))
    }
    fn len(&self) -> usize {
        match self.mode {
            Mode::Arkts => self.templates.len(),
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
        Mode::Resource if dest.resources() => {
            d.directory = dest.resource_dir(Some("element")).unwrap();
            d.profile = dest.resource_dir(Some("profile")).unwrap();
            if dest.directory == d.profile {
                d.selected = 3;
            }
        }
        Mode::Directory if dest.resources() => d.directory = dest.resource_dir(None).unwrap(),
        _ => return,
    }
    state().set(Some(d));
}
pub(crate) fn new_arkts(dir: Option<&str>) {
    open(Mode::Arkts, dir)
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
    if d.mode == Mode::Arkts {
        store::create_arkts(&d.root, &path, d.templates[d.selected].clone(), complete);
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
        let name = if d.mode == Mode::Arkts {
            match d.templates[i].name.as_str() {
                "ArkTS File" => tr_string("project_wizard.arkts")(),
                s => s.into(),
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
                    .placeholder(tr_string("run_config.name"))
                    .value(|| {
                        state().with(|s| s.as_ref().map(|d| d.name.clone()).unwrap_or_default())
                    })
                    .on_change(|v: &str| edit(|d| d.name = v.to_owned()))
                    .on_submit(|_: &str| submit()),
            )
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
        (390., 265.),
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
