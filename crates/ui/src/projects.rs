//! Each project owns its NSH signals, services, callbacks and child window IDs.
//! Application settings and the window registry deliberately use the surface globals.
use crate::{
    controls::{option_checkbox, primary_button, secondary_button},
    i18n::tr,
    services::{app_services, default_services},
    store::{self, AppScreen},
};
use nsh_core::{
    element::desktop::{WindowRef, current_window},
    prelude::*,
};
use open_deveco_core::{AppServices, ProjectOpening, WelcomeSettings};
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, RwLock},
};

type Factory = Arc<dyn Fn() -> AppServices + Send + Sync>;
static FACTORY: RwLock<Option<Factory>> = RwLock::new(None);

/// Supply new service instances for each additional desktop project.
pub fn set_workspace_factory(make: impl Fn() -> AppServices + Send + Sync + 'static) {
    *FACTORY.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(make));
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
struct WorkspaceId(u64);

pub(crate) struct Scope {
    id: WorkspaceId,
    owner: Owner,
    signals: RefCell<HashMap<TypeId, Box<dyn Any>>>,
    services: AppServices,
}

// A non-focused project deliberately differs from both the surface globals
// and the focused window. Actions outliving a transient row must stay here.
#[cfg(test)]
pub(crate) fn test_scope() {
    provide_context(Rc::new(Scope {
        id: WorkspaceId(8),
        owner: Owner::current(),
        signals: RefCell::new(HashMap::new()),
        services: default_services(),
    }));
}

pub(crate) fn scope() -> Option<Rc<Scope>> {
    use_context::<Rc<Scope>>()
}

pub(crate) fn services() -> Option<AppServices> {
    try_global::<Focused>()?;
    scope().map(|s| s.services.clone())
}

/// Create the signal under the persistent window owner, even when the first
/// caller is a transient menu or editor tab. Unhosted components use NSH's scope.
pub(crate) fn local<T: Default + 'static>() -> Signal<T> {
    let Some(scope) = scope() else {
        return global::<T>();
    };
    let key = TypeId::of::<T>();
    if let Some(signal) = scope
        .signals
        .borrow()
        .get(&key)
        .and_then(|s| s.downcast_ref::<Signal<T>>())
    {
        return *signal;
    }
    let sig = scope
        .owner
        .run(|| signal_with(T::default(), SignalEquals::Never));
    scope.signals.borrow_mut().insert(key, Box::new(sig));
    sig
}
pub(crate) fn try_local<T: Default + 'static>() -> Option<Signal<T>> {
    try_global::<Focused>()?;
    Some(local())
}

fn id() -> WorkspaceId {
    scope().map(|s| s.id).unwrap_or_default()
}

pub(crate) fn child_id(name: &str) -> String {
    match id().0 {
        0 => name.to_owned(),
        n => format!("{name}-{n}"),
    }
}

#[derive(Clone, Default, PartialEq)]
struct Focused(WorkspaceId);
pub(crate) fn active() -> bool {
    global::<Focused>().get().0 == id()
}

#[derive(Clone, PartialEq)]
struct ProjectWindow {
    id: WorkspaceId,
    folders: Vec<PathBuf>,
}
#[derive(Clone)]
struct Windows {
    next: u64,
    windows: Vec<ProjectWindow>,
}
impl Default for Windows {
    fn default() -> Self {
        Self {
            next: 1,
            windows: vec![ProjectWindow {
                id: WorkspaceId(0),
                folders: vec![],
            }],
        }
    }
}
#[derive(Clone, Default)]
struct Mounted(HashMap<WorkspaceId, (Owner, WindowRef)>);

fn visit(mut f: impl FnMut(WorkspaceId, &WindowRef)) {
    let mounted = global::<Mounted>().with_untracked(|m| m.0.clone());
    for (id, (owner, window)) in mounted {
        if owner.is_live() {
            owner.run(|| f(id, &window));
        }
    }
}
pub(crate) fn other_windows(f: impl Fn()) {
    let current = id();
    visit(|id, _| {
        if id != current {
            f()
        }
    });
}

pub(crate) fn save_all() {
    visit(|_, _| {
        store::session::save();
        let services = app_services();
        // Stop producers while each project's device transport is still alive.
        services.profiler.cancel_capture();
        services.dap.shutdown_device_sessions();
        if let Some(service) = services.device.emulators() {
            service.shutdown();
        }
    })
}

fn new_window(folders: Vec<PathBuf>) {
    global::<Windows>().update(|s| {
        let id = WorkspaceId(s.next);
        s.next += 1;
        s.windows.push(ProjectWindow { id, folders });
    });
}

pub(crate) fn desktop() -> impl IntoElement {
    view().child(each(
        || global::<Windows>().with(|s| s.windows.clone()),
        |item| item.id,
        |item, _| {
            let ProjectWindow { id, folders } = item.get_untracked();
            let name = if id.0 == 0 {
                "main".to_owned()
            } else {
                format!("workspace-{}", id.0)
            };
            let title = signal(String::from("Open-DevEco"));
            crate::project_window(name, move || title.get())
                .on_open_change(move |event| {
                    if !event.open {
                        global::<Windows>().update(|s| s.windows.retain(|w| w.id != id));
                    }
                })
                .content(move || mount(id, folders.clone(), title))
        },
    ))
}

fn mount(id: WorkspaceId, folders: Vec<PathBuf>, title: Signal<String>) -> impl IntoElement {
    let owner = Owner::current();
    let services = if id.0 == 0 {
        default_services()
    } else {
        let factory = FACTORY.read().unwrap_or_else(|e| e.into_inner()).clone();
        factory.map_or_else(default_services, |make| make())
    };
    provide_context(Rc::new(Scope {
        id,
        owner,
        signals: RefCell::new(HashMap::new()),
        services,
    }));
    let window = current_window();
    global::<Mounted>().update(|m| {
        m.0.insert(id, (owner, window.clone()));
    });
    global::<Focused>().set(Focused(id));
    window.on_focus_change(move |focused| {
        if focused {
            global::<Focused>().set(Focused(id));
        }
    });
    window.on_close_press(|_| {
        crate::theme::restore();
        store::session::save();
        if store::build_busy() {
            store::cancel_active_build();
        }
        if store::can_stop_debugging() {
            store::stop_debugging();
        }
    });
    cleanup(move || {
        global::<Mounted>().update(|m| {
            m.0.remove(&id);
        });
    });
    crate::initialize_ui();
    if !folders.is_empty() {
        store::open_here(folders);
    }
    effect(move || title.set(store::window_title()));
    crate::root_content()
}

#[derive(Clone, Default)]
struct Pending {
    folders: Vec<PathBuf>,
    remember: bool,
}
pub(crate) fn asking() -> bool {
    local::<Pending>().with(|p| !p.folders.is_empty())
}

struct Welcome(WelcomeSettings);
impl Default for Welcome {
    fn default() -> Self {
        Self(
            app_services()
                .project
                .load_welcome()
                .unwrap_or_else(|error| {
                    log::warn!("Welcome settings: {error}");
                    WelcomeSettings::default()
                }),
        )
    }
}
pub(crate) fn settings() -> WelcomeSettings {
    global::<Welcome>().with(|s| s.0.clone())
}
pub(crate) fn edit_settings(change: impl FnOnce(&mut WelcomeSettings)) -> bool {
    let mut next = settings();
    change(&mut next);
    if let Err(e) = app_services().project.save_welcome(&next) {
        store::welcome_error(e.to_string());
        return false;
    }
    global::<Welcome>().set(Welcome(next));
    true
}

pub(crate) fn request(folders: Vec<PathBuf>) {
    // A picker or wizard may disappear during this action. Keep all reads,
    // the opening-policy prompt and the resulting services on its host.
    let host = scope().map(|s| s.owner).or_else(|| {
        // Application-level commands have no project context.
        let focused = global::<Focused>().get_untracked().0;
        global::<Mounted>().with_untracked(|m| m.0.get(&focused).map(|(owner, _)| *owner))
    });
    match host {
        Some(owner) if owner.is_live() => owner.run(|| request_here(folders)),
        Some(_) => {} // The originating project closed while the picker was open.
        None => request_here(folders),
    }
}

fn request_here(folders: Vec<PathBuf>) {
    let Some((first, rest)) = folders.split_first() else {
        return;
    };
    let mut existing = false;
    visit(|_, window| {
        if !existing
            && store::current_screen() == AppScreen::Workspace
            && store::current_project_root() == *first
        {
            existing = true;
            // The picker may also contain roots that are not in this window.
            // Attach them under its owner without reopening the primary project.
            if !rest.is_empty() {
                store::attach_paths(rest.to_vec());
            }
            window.focus();
        }
    });
    if existing {
        return;
    }
    if store::current_screen() == AppScreen::Welcome || scope().is_none() {
        store::open_here(folders);
        return;
    }
    local::<Pending>().set(Pending {
        folders,
        remember: false,
    });
    match settings().opening {
        ProjectOpening::Ask => {}
        choice => choose(choice),
    }
}

fn cancel() {
    local::<Pending>().set(Pending::default())
}

fn choose(choice: ProjectOpening) {
    let (folders, remember) =
        local::<Pending>().with_untracked(|s| (s.folders.clone(), s.remember));
    if folders.is_empty() {
        return;
    }
    if choice == ProjectOpening::Current
        && (store::has_dirty_path(|_| true)
            || store::build_busy()
            || store::ohpm_busy()
            || store::can_stop_debugging())
    {
        store::set_status_custom(nsh_core::t!("projects.in_use"));
        return;
    }
    if remember && !edit_settings(|s| s.opening = choice) {
        return;
    }
    let owner = Owner::current();
    let owner = scope().map_or(owner, |s| s.owner);
    cancel();
    owner.run(|| match choice {
        ProjectOpening::New => new_window(folders),
        ProjectOpening::Current => {
            store::session::save();
            store::open_here(folders);
        }
        ProjectOpening::Ask => {}
    })
}

pub(crate) fn open_prompt() -> impl IntoElement {
    crate::windows::tool_window(
        "open-project",
        nsh_core::desktop::WindowKind::Dialog,
        (454., 203.),
        crate::i18n::tr_string("projects.open"),
        asking,
        |v| {
            if !v {
                cancel()
            }
        },
        || {
            crate::modals::dismiss_on_escape(cancel);
            on_key("enter", |_| choose(ProjectOpening::Current));
            let name = local::<Pending>().with_untracked(|s| {
                s.folders
                    .first()
                    .and_then(|f| f.file_name())
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
            view()
                .size_full()
                .flex_col()
                .px_5()
                .pt_8()
                .pb_4()
                .gap_2()
                .bg(|| nsh_base::theme().background)
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(crate::controls::lucide_icon(
                            crate::icons::Lucide::Info,
                            18.,
                            || color(nsh_base::theme().ring),
                        ))
                        .child(text(tr("projects.open")).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(text(move || {
                    nsh_core::t!("projects.where").replace("{name}", &name)
                }))
                .child(option_checkbox(
                    "projects.remember",
                    || local::<Pending>().with(|s| s.remember),
                    |b| local::<Pending>().update(|s| s.remember = b),
                ))
                .child(when(
                    || {
                        store::has_dirty_path(|_| true)
                            || store::build_busy()
                            || store::ohpm_busy()
                            || store::can_stop_debugging()
                    },
                    || text(tr("projects.in_use")).text_size(px(12.)),
                ))
                .child(view().flex_1())
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("projects.cancel"), cancel))
                        .child(secondary_button(tr("projects.new"), || {
                            choose(ProjectOpening::New)
                        }))
                        .child(primary_button(tr("projects.current"), || {
                            choose(ProjectOpening::Current)
                        })),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[derive(Default)]
    struct WorkspaceCapture(std::sync::atomic::AtomicBool);

    impl open_deveco_core::ProfilerService for WorkspaceCapture {
        fn name(&self) -> &'static str {
            "test capture"
        }
        fn start_capture(
            &self,
            _: &str,
            _: open_deveco_core::ProfileSampleKind,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn cancel_capture(&self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[component]
    fn Shutdown() -> impl IntoElement {
        let workspaces = [
            Arc::new(WorkspaceCapture::default()),
            Arc::new(WorkspaceCapture::default()),
        ];
        let checks = workspaces.clone();
        let done = signal(false);
        view()
            .size_full()
            .child(each(
                || vec![0usize, 1],
                |i| *i,
                move |row, _| {
                    let i = row.get_untracked();
                    let owner = Owner::current();
                    let id = WorkspaceId(i as u64);
                    let mut services = default_services();
                    services.profiler = workspaces[i].clone();
                    provide_context(Rc::new(Scope {
                        id,
                        owner,
                        services,
                        signals: RefCell::new(HashMap::new()),
                    }));
                    global::<Mounted>().update(|m| {
                        m.0.insert(id, (owner, current_window()));
                    });
                    view()
                },
            ))
            .child(
                nsh_base::button()
                    .on_press(move || {
                        save_all();
                        done.set(
                            checks
                                .iter()
                                .all(|c| c.0.load(std::sync::atomic::Ordering::SeqCst)),
                        );
                    })
                    .child(text("Quit all")),
            )
            .child(when(move || done.get(), || text("Both stopped")))
    }

    #[test]
    fn quit_cancels_capture_in_every_project_scope() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<Shutdown>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Quit all")?;
        app.press("Quit all")?;
        app.wait_for("Both stopped")
    }

    #[component]
    fn MultipleFolders() -> impl IntoElement {
        new_window(vec!["primary".into()]);
        let done = signal(false);
        effect(move || {
            if global::<Mounted>().with(|m| m.0.len()) == 2 && !done.get_untracked() {
                done.set(true);
                untracked(|| {
                    visit(|id, _| {
                        if id.0 == 0 {
                            let original = store::workspace_folders();
                            request(vec![
                                "primary".into(),
                                "extra".into(),
                                "extra/child".into(),
                                "extra".into(),
                            ]);
                            assert_eq!(store::workspace_folders(), original);
                        }
                    });
                    visit(|id, _| {
                        if id.0 == 1 {
                            assert_eq!(
                                store::workspace_folders(),
                                [PathBuf::from("primary"), PathBuf::from("extra")]
                            );
                        }
                    });
                });
            }
        });
        desktop()
    }

    #[test]
    fn reopening_a_project_attaches_additional_roots_to_its_own_window() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<MultipleFolders>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:project-node:1")?;
        assert_eq!(app.window_ids()?.len(), 2);
        Ok(())
    }

    #[component]
    fn GlobalOpen() -> impl IntoElement {
        new_window(Vec::new());
        let done = signal(false);
        effect(move || {
            if global::<Mounted>().with(|m| m.0.len()) == 2 && !done.get_untracked() {
                done.set(true);
                untracked(|| {
                    // A native application command can originate outside both window trees.
                    assert!(scope().is_none());
                    global::<Focused>().set(Focused(WorkspaceId(1)));
                    request(vec!["focused".into()]);
                    visit(|id, _| {
                        if id.0 == 1 {
                            assert_eq!(store::current_project_root(), PathBuf::from("focused"));
                        } else {
                            assert_eq!(store::current_screen(), AppScreen::Welcome);
                        }
                    });
                });
            }
        });
        desktop()
    }

    #[test]
    fn unscoped_open_targets_only_the_focused_project() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<GlobalOpen>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-toolbar")?;
        app.wait_for("id:welcome.new_project")?;
        assert_eq!(app.window_ids()?.len(), 2);
        Ok(())
    }

    #[component]
    fn TwoWindows() -> impl IntoElement {
        new_window(Vec::new());
        let done = signal(false);
        effect(move || {
            if global::<Mounted>().with(|m| m.0.len()) == 2 && !done.get_untracked() {
                done.set(true);
                untracked(|| store::check_window_isolation(|check| visit(|id, _| check(id.0))));
            }
        });
        desktop()
    }

    #[test]
    fn desktop_keeps_project_buffers_jobs_and_receivers_independent() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<TwoWindows>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("暂无项目")?;
        let ids = app.window_ids()?;
        assert!(
            ids.contains(&"main".into()) && ids.contains(&"workspace-1".into()),
            "{ids:?}"
        );
        app.press_window_close("main")?;
        app.wait(Duration::from_millis(60))?;
        assert_eq!(app.window_ids()?, ["workspace-1"]);
        Ok(())
    }
}
