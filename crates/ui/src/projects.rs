//! Each project owns its NSH signals, services, callbacks and child window IDs.
//! Application settings and the window registry deliberately use the surface globals.
mod launch;
use crate::{
    controls::{option_checkbox, primary_button, secondary_button},
    i18n::tr,
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    services::{app_services, default_services},
    store::{self, AppScreen},
};
pub use launch::set_desktop_requests;
use nsh_core::{
    element::desktop::{WindowRef, current_window},
    prelude::*,
};
use open_deveco_core::{AppServices, CoreResult, ProjectOpening, WelcomeSettings};
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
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
    detached: bool,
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
        detached: false,
    }));
}

/// Mark the test scope as the focused window for active-project work.
#[cfg(test)]
pub(crate) fn test_focus_scope() {
    global::<Focused>().set(Focused(WorkspaceId(8)));
}

#[cfg(test)]
pub(crate) fn mount_test_panel<E: IntoElement>(
    window_id: u64,
    name: &str,
    root: PathBuf,
    services: AppServices,
    appearance: crate::Appearance,
    content: impl FnOnce() -> E + 'static,
) -> impl IntoElement {
    let owner = Owner::current();
    let ws_id = WorkspaceId(window_id);
    provide_context(Rc::new(Scope {
        id: ws_id,
        owner,
        signals: RefCell::new(HashMap::new()),
        services,
        detached: false,
    }));
    let window = current_window();
    global::<Mounted>().update(|m| {
        m.0.insert(ws_id, (owner, window.clone()));
    });
    global::<Focused>().set(Focused(ws_id));
    window.on_focus_change(move |focused| {
        if focused {
            global::<Focused>().set(Focused(ws_id));
        }
    });
    cleanup(move || {
        global::<Mounted>().update(|m| {
            m.0.remove(&ws_id);
        });
    });
    crate::theme::apply_ide_theme();
    nsh_core::element::set_color_scheme(appearance);
    crate::i18n::init_i18n(crate::LanguageOption::En);
    store::mcp::test_support::prepare_test_workspace(root);
    view().test_id(name).size_full().child(content())
}

pub(crate) fn scope() -> Option<Rc<Scope>> {
    use_context::<Rc<Scope>>()
}

/// Commands from transient controls may destroy their originating row or
/// dialog as they execute. Keep their state and service reads on the host.
pub(crate) fn on_project(action: impl FnOnce()) {
    match scope().map(|s| s.owner) {
        Some(owner) if owner.is_live() => owner.run(action),
        Some(_) => {}
        None => action(),
    }
}

/// NSH runs after-render callbacks detached from their component owner.
/// Keep document lookups in the initiating project even if another window
/// takes focus, and ignore work for projects which have since closed.
pub(crate) fn owner() -> Option<Owner> {
    scope().map(|scope| scope.owner)
}

pub(crate) fn after_render_owner(owner: Option<Owner>, action: impl FnOnce() + 'static) {
    // Model unit tests call store operations outside a reactive runtime.
    if try_global::<()>().is_none() {
        return;
    }
    nsh_core::element::after_render(move || match owner {
        Some(owner) if owner.is_live() => owner.run(action),
        Some(_) => {}
        None => action(),
    });
}

pub(crate) fn after_render(action: impl FnOnce() + 'static) {
    after_render_owner(owner(), action);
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

/// Whether the current project scope belongs to a detached editor window.
pub(crate) fn is_detached_window() -> bool {
    scope().is_some_and(|scope| scope.detached)
}

#[derive(Clone, PartialEq)]
struct DetachedFrom {
    origin: u64,
    line: u32,
    group: usize,
}

#[derive(Clone, PartialEq)]
struct ProjectWindow {
    id: WorkspaceId,
    files: Vec<(PathBuf, u32)>,
    folders: Vec<PathBuf>,
    detached_from: Option<DetachedFrom>,
    open: Option<store::OpenOptions>,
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
                files: Vec::new(),
                folders: vec![],
                detached_from: None,
                open: None,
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
    launch::remember();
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
    add_window(folders, Vec::new())
}

fn add_window(folders: Vec<PathBuf>, files: Vec<(PathBuf, u32)>) {
    add_window_with(folders, files, None, None);
}

fn add_window_with(
    folders: Vec<PathBuf>,
    files: Vec<(PathBuf, u32)>,
    detached_from: Option<DetachedFrom>,
    open: Option<store::OpenOptions>,
) {
    global::<Windows>().update(|s| {
        let id = WorkspaceId(s.next);
        s.next += 1;
        s.windows.push(ProjectWindow {
            id,
            folders,
            files,
            detached_from,
            open,
        });
    });
}

/// Open a detached editor window containing the dragged/requested document.
/// The new window owns an independent workspace store, like a second project
/// window, and remembers which window it came from so it can merge back.
pub(crate) fn detach_tab(path: PathBuf, line: u32) -> bool {
    detach_tab_in_group(path, line, 0)
}

pub(crate) fn detach_tab_in_group(path: PathBuf, line: u32, group: usize) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    let origin = id().0;
    let mut folders: Vec<PathBuf> = store::workspace_folders()
        .into_iter()
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    if folders.is_empty() {
        let root = store::current_project_root();
        let root = if root.as_os_str().is_empty() {
            path.parent()
                .map(Path::to_path_buf)
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            root
        };
        folders.push(root);
    }
    add_window_with(
        folders,
        vec![(path, line.max(1))],
        Some(DetachedFrom {
            origin,
            line: line.max(1),
            group,
        }),
        Some(store::OpenOptions {
            safe_mode: store::safe_mode_active(),
            initial_sync: false,
        }),
    );
    true
}

/// Origin details when the current window was opened by detaching a tab.
pub(crate) fn detached_origin() -> Option<(PathBuf, u32)> {
    let current = id();
    global::<Windows>().with_untracked(|s| {
        let window = s.windows.iter().find(|w| w.id == current)?;
        let source = window.detached_from.as_ref()?;
        let path = window.files.first().map(|(path, _)| path.clone())?;
        Some((path, source.line))
    })
}

pub(crate) fn window_count() -> usize {
    global::<Windows>().with(|s| s.windows.len())
}

pub(crate) fn focus_adjacent_window(forward: bool) {
    let current = global::<Focused>().get_untracked().0;
    let target = global::<Windows>().with_untracked(|s| {
        if s.windows.len() <= 1 {
            return None;
        }
        let pos = s.windows.iter().position(|w| w.id == current).unwrap_or(0);
        let len = s.windows.len();
        let next = if forward {
            (pos + 1) % len
        } else {
            (pos + len - 1) % len
        };
        Some(s.windows[next].id)
    });
    if let Some(target_id) = target {
        visit(|window_id, window| {
            if window_id == target_id {
                window.focus();
            }
        });
    }
}

/// Return the detached tab to its originating window and close this one.
pub(crate) fn merge_detached_back() -> bool {
    let current = id();
    let Some((origin, group, path, line)) = global::<Windows>().with_untracked(|s| {
        let window = s.windows.iter().find(|w| w.id == current)?;
        let source = window.detached_from.as_ref()?;
        let (path, line) = window.files.first().cloned()?;
        Some((source.origin, source.group, path, line))
    }) else {
        return false;
    };
    let origin_id = WorkspaceId(origin);
    let mut merged = false;
    visit(|window_id, window| {
        if window_id == origin_id {
            store::focus_group(store::GroupId(group));
            store::reload_clean_path(&path);
            store::open_diagnostic_location(path.clone(), line, 1);
            window.focus();
            merged = true;
        }
    });
    if merged {
        let current_window = global::<Mounted>()
            .with_untracked(|m| m.0.get(&current).map(|(_, window)| window.clone()));
        global::<Windows>().update(|s| s.windows.retain(|w| w.id != current));
        if let Some(window) = current_window {
            window.close();
        }
    }
    merged
}

static HOST_WINDOW_VISIBLE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static CONFIRM_EXIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Enables the "Exit Open-DevEco?" confirmation prompt on main window close.
/// Enabled by the desktop host; headless tests leave it off so existing
/// close-lifecycle tests keep closing immediately.
pub fn set_confirm_exit(enabled: bool) {
    CONFIRM_EXIT.store(enabled, std::sync::atomic::Ordering::Release);
}

pub(crate) fn confirm_exit_enabled() -> bool {
    CONFIRM_EXIT.load(std::sync::atomic::Ordering::Acquire)
}

#[derive(Clone, Default)]
struct ExitConfirm(bool);

pub(crate) fn request_exit_confirm() {
    let target = global::<Focused>().get_untracked().0;
    let owner = global::<Mounted>().with_untracked(|m| {
        m.0.get(&target)
            .or_else(|| m.0.get(&WorkspaceId(0)))
            .or_else(|| m.0.values().next())
            .map(|(owner, _)| *owner)
    });
    if let Some(owner) = owner {
        owner.run(|| local::<ExitConfirm>().set(ExitConfirm(true)));
    } else {
        nsh_core::element::desktop::quit();
    }
}

fn dismiss_exit_confirm() {
    local::<ExitConfirm>().set(ExitConfirm(false));
    nsh_core::element::desktop::cancel_quit_request();
}

/// Tells the UI shell whether the platform host root window is always visible
/// at launch (for example GPUI on Linux, where `SHOWN_AS_OPENED` is true).
/// Headless tests leave this false so `WorkspaceId(0)` uses `desktop_window("main")`.
pub fn set_host_window_visible(visible: bool) {
    HOST_WINDOW_VISIBLE.store(visible, std::sync::atomic::Ordering::Release);
}

pub(crate) fn host_window_visible() -> bool {
    HOST_WINDOW_VISIBLE.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn desktop() -> impl IntoElement {
    launch::install();
    let inline_main = host_window_visible();
    let host = view().size_full();
    let host = if inline_main {
        host.child(when(
            || global::<Windows>().with(|s| s.windows.iter().any(|w| w.id.0 == 0)),
            || {
                let ProjectWindow {
                    id,
                    folders,
                    files,
                    detached_from,
                    open,
                } = global::<Windows>()
                    .with_untracked(|s| s.windows.iter().find(|w| w.id.0 == 0).cloned())
                    .expect("initial workspace window");
                let title = signal(String::from("Open-DevEco"));
                mount(id, folders, files, title, detached_from.is_some(), open)
            },
        ))
    } else {
        host
    };
    host.child(each(
        move || {
            global::<Windows>().with(|s| {
                if inline_main {
                    s.windows
                        .iter()
                        .filter(|w| w.id.0 != 0)
                        .cloned()
                        .collect::<Vec<_>>()
                } else {
                    s.windows.clone()
                }
            })
        },
        |item| item.id,
        |item, _| {
            let ProjectWindow {
                id,
                folders,
                files,
                detached_from,
                open,
            } = item.get_untracked();
            let detached = detached_from.is_some();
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
                .content(move || mount(id, folders.clone(), files.clone(), title, detached, open))
        },
    ))
}

fn mount(
    id: WorkspaceId,
    folders: Vec<PathBuf>,
    files: Vec<(PathBuf, u32)>,
    title: Signal<String>,
    detached: bool,
    open: Option<store::OpenOptions>,
) -> impl IntoElement {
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
        detached,
    }));
    let window = current_window();
    let load_token = store::project_load_token();
    global::<Mounted>().update(|m| {
        m.0.insert(id, (owner, window.clone()));
    });
    global::<Focused>().set(Focused(id));
    window.on_focus_change(move |focused| {
        if focused {
            global::<Focused>().set(Focused(id));
        }
    });
    let on_close_window = window.clone();
    let close_token = load_token.clone();
    window.on_close_press(move |_| {
        if confirm_exit_enabled()
            && (id.0 == 0 || global::<Windows>().with_untracked(|s| s.windows.len() == 1))
        {
            local::<ExitConfirm>().set(ExitConfirm(true));
            return;
        }
        close_token.invalidate();
        finish_close(id, &on_close_window);
    });
    cleanup(move || {
        load_token.invalidate();
        global::<TrustPrompts>().update(|m| {
            m.0.remove(&id);
        });
        global::<Mounted>().update(|m| {
            m.0.remove(&id);
        });
    });
    crate::initialize_ui();
    if !folders.is_empty() {
        match open {
            Some(options) => {
                store::open_project_async_with(folders, options);
                launch::documents(files);
            }
            None if store::trust::folders_trusted(&folders) => {
                store::open_project_async_with(folders, store::OpenOptions::default());
                launch::documents(files);
            }
            None => {
                let paths = folders
                    .iter()
                    .map(|path| store::trust::normalized(path))
                    .collect();
                global::<TrustPrompts>().update(|prompts| {
                    prompts.0.insert(
                        id,
                        TrustPending {
                            folders,
                            files,
                            paths,
                            action: TrustAction::CurrentAsync,
                            close_on_cancel: id.0 != 0,
                            ..Default::default()
                        },
                    );
                });
            }
        }
    }
    effect(move || title.set(store::window_title()));
    let close_win = window.clone();
    view()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .relative()
        .child(crate::root_content())
        .child(exit_confirm_overlay(id, close_win))
}

fn finish_close(id: WorkspaceId, window: &WindowRef) {
    let is_last = global::<Windows>().with_untracked(|s| s.windows.len() == 1);
    if is_last {
        launch::remember();
    }
    crate::theme::restore();
    store::session::save();
    if store::build_busy() {
        store::cancel_active_build();
    }
    store::debug_sessions::reset();
    store::run_output::reset();
    if host_window_visible() && id.0 == 0 {
        nsh_core::element::desktop::quit();
    } else if !is_last || !host_window_visible() {
        global::<Windows>().update(|s| s.windows.retain(|w| w.id != id));
        window.close();
    }
}

fn exit_confirm_overlay(id: WorkspaceId, window: WindowRef) -> impl IntoElement {
    when(
        || local::<ExitConfirm>().with(|s| s.0),
        move || {
            let confirm_window = window.clone();
            crate::modals::dismiss_on_escape(dismiss_exit_confirm);
            view()
                .test_id("exit-confirm-dialog")
                .absolute()
                .inset_0()
                .z_index(200)
                .items_center()
                .justify_center()
                .bg(|| nsh_base::theme().background.opacity(0.65))
                .child(
                    view()
                        .w(px(400.))
                        .max_w(relative(0.9))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(|| nsh_base::theme().border)
                        .bg(|| nsh_base::theme().popover)
                        .shadow_lg()
                        .overflow_hidden()
                        .child(
                            crate::modals::dialogs::dialog_surface(
                                crate::icons::Lucide::Info,
                                "maintenance.exit_confirm_title",
                            )
                            .child(
                                view().w_full().p_4().child(
                                    text(crate::i18n::tr("maintenance.exit_confirm_message"))
                                        .text_size(px(13.))
                                        .whitespace_normal()
                                        .text_color(|| nsh_base::theme().popover_foreground),
                                ),
                            )
                            .child(
                                crate::modals::dialogs::dialog_footer()
                                    .child(
                                        crate::controls::secondary_button(
                                            crate::i18n::tr("modals.cancel"),
                                            dismiss_exit_confirm,
                                        )
                                        .test_id("exit-confirm-cancel"),
                                    )
                                    .child(
                                        crate::controls::primary_button(
                                            crate::i18n::tr("maintenance.exit"),
                                            move || {
                                                local::<ExitConfirm>().set(ExitConfirm(false));
                                                finish_close(id, &confirm_window);
                                                nsh_core::element::desktop::quit();
                                            },
                                        )
                                        .test_id("exit-confirm-ok"),
                                    ),
                            ),
                        ),
                )
        },
    )
}

#[derive(Clone, Default)]
struct Pending {
    folders: Vec<PathBuf>,
    remember: bool,
    error: Option<String>,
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
fn try_edit_settings(change: impl FnOnce(&mut WelcomeSettings)) -> CoreResult<()> {
    let mut next = settings();
    change(&mut next);
    app_services().project.save_welcome(&next)?;
    global::<Welcome>().set(Welcome(next));
    Ok(())
}

pub(crate) fn edit_settings(change: impl FnOnce(&mut WelcomeSettings)) -> bool {
    if let Err(e) = try_edit_settings(change) {
        store::welcome_error(e.to_string());
        return false;
    }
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
        open_folders_in_current_window(folders, false);
        return;
    }
    local::<Pending>().set(Pending {
        folders,
        ..Default::default()
    });
    match settings().opening {
        ProjectOpening::Ask => {}
        choice => choose(choice),
    }
}

fn cancel() {
    local::<Pending>().set(Pending::default())
}

fn in_use() -> bool {
    store::build_busy()
        || store::ohpm_busy()
        || store::can_stop_debugging()
        || store::debug_sessions::any_live()
        || store::has_dirty_path(|_| true)
}

fn choose(choice: ProjectOpening) {
    let (folders, remember) =
        local::<Pending>().with_untracked(|s| (s.folders.clone(), s.remember));
    if folders.is_empty() {
        return;
    }
    if choice == ProjectOpening::Current && in_use() {
        return;
    }
    if remember && let Err(error) = try_edit_settings(|s| s.opening = choice) {
        local::<Pending>().update(|s| s.error = Some(error.to_string()));
        return;
    }
    let owner = Owner::current();
    let owner = scope().map_or(owner, |s| s.owner);
    cancel();
    owner.run(|| match choice {
        ProjectOpening::New => new_window(folders),
        ProjectOpening::Current => open_folders_in_current_window(folders, true),
        ProjectOpening::Ask => {}
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TrustAction {
    #[default]
    CurrentAsync,
    WelcomeSync,
}

#[derive(Clone, Default)]
struct TrustPending {
    folders: Vec<PathBuf>,
    files: Vec<(PathBuf, u32)>,
    paths: Vec<PathBuf>,
    action: TrustAction,
    save_session: bool,
    close_on_cancel: bool,
    error: Option<String>,
}

#[derive(Clone, Default)]
struct TrustPrompts(HashMap<WorkspaceId, TrustPending>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrustChoice {
    Preview,
    Trust,
}

fn host_id() -> WorkspaceId {
    scope()
        .map(|s| s.id)
        .unwrap_or_else(|| global::<Focused>().get_untracked().0)
}

fn open_folders_in_current_window(folders: Vec<PathBuf>, save_session: bool) {
    if store::trust::folders_trusted(&folders) {
        if save_session {
            store::session::save();
        }
        store::open_project_async_with(folders, store::OpenOptions::default());
        return;
    }
    let paths = folders
        .iter()
        .map(|path| store::trust::normalized(path))
        .collect();
    let id = host_id();
    global::<TrustPrompts>().update(|prompts| {
        prompts.0.insert(
            id,
            TrustPending {
                folders,
                paths,
                action: TrustAction::CurrentAsync,
                save_session,
                ..Default::default()
            },
        );
    });
}

/// Forwarded files targeting an open Welcome window use the synchronous
/// loader after the trust decision, matching the previous delivery path.
fn deliver_welcome(id: WorkspaceId, root: PathBuf, files: Vec<(PathBuf, u32)>) {
    if store::trust::folders_trusted(std::slice::from_ref(&root)) {
        store::open_here_with_options(vec![root], store::OpenOptions::default());
        launch::documents(files);
        return;
    }
    let paths = vec![store::trust::normalized(&root)];
    global::<TrustPrompts>().update(|prompts| {
        prompts.0.insert(
            id,
            TrustPending {
                folders: vec![root],
                files,
                paths,
                action: TrustAction::WelcomeSync,
                ..Default::default()
            },
        );
    });
}

fn trust_asking(id: WorkspaceId) -> bool {
    global::<TrustPrompts>().with(|prompts| prompts.0.contains_key(&id))
}

fn trust_pending_for(id: WorkspaceId) -> bool {
    global::<TrustPrompts>().with_untracked(|prompts| prompts.0.contains_key(&id))
}

fn close_empty_window(id: WorkspaceId) {
    if id.0 == 0 || global::<Windows>().with_untracked(|s| s.windows.len() <= 1) {
        return;
    }
    let window = global::<Mounted>().with_untracked(|m| m.0.get(&id).map(|(_, w)| w.clone()));
    global::<Windows>().update(|s| s.windows.retain(|w| w.id != id));
    if let Some(window) = window {
        window.close();
    }
}

fn cancel_trust_for(id: WorkspaceId) {
    let mut pending = None;
    global::<TrustPrompts>().update(|prompts| {
        pending = prompts.0.remove(&id);
    });
    if pending.is_some_and(|pending| pending.close_on_cancel) {
        close_empty_window(id);
    }
}

fn resolve_trust(id: WorkspaceId, choice: TrustChoice) {
    let Some(pending) =
        global::<TrustPrompts>().with_untracked(|prompts| prompts.0.get(&id).cloned())
    else {
        return;
    };
    if pending.folders.is_empty() {
        return;
    }
    if choice == TrustChoice::Trust
        && let Err(error) = store::trust::trust_folders(&pending.folders)
    {
        global::<TrustPrompts>().update(|prompts| {
            if let Some(pending) = prompts.0.get_mut(&id) {
                pending.error = Some(error.to_string());
            }
        });
        return;
    }
    global::<TrustPrompts>().update(|prompts| {
        prompts.0.remove(&id);
    });
    let owner = scope()
        .map(|s| s.owner)
        .or_else(|| global::<Mounted>().with_untracked(|m| m.0.get(&id).map(|(owner, _)| *owner)))
        .unwrap_or_else(Owner::current);
    let options = store::OpenOptions {
        safe_mode: choice == TrustChoice::Preview,
        initial_sync: choice == TrustChoice::Trust,
    };
    owner.run(|| match pending.action {
        TrustAction::CurrentAsync => {
            if pending.save_session {
                store::session::save();
            }
            store::open_project_async_with(pending.folders, options);
            launch::documents(pending.files);
        }
        TrustAction::WelcomeSync => {
            store::open_here_with_options(pending.folders, options);
            launch::documents(pending.files);
        }
    });
}

pub(crate) fn trust_prompt() -> impl IntoElement {
    let host = host_id();
    crate::windows::tool_window(
        "trust-project",
        nsh_core::desktop::WindowKind::Dialog,
        (560., 340.),
        crate::i18n::tr_string("trust.title"),
        move || trust_asking(host),
        move |v| {
            if !v {
                cancel_trust_for(host)
            }
        },
        move || {
            crate::modals::dismiss_on_escape(move || cancel_trust_for(host));
            on_key("enter", move |_| resolve_trust(host, TrustChoice::Preview));
            let preview_ref = element_ref();
            nsh_core::element::after_render(move || preview_ref.focus());
            let path_text = move || {
                global::<TrustPrompts>().with(|prompts| {
                    prompts
                        .0
                        .get(&host)
                        .map(|pending| {
                            pending
                                .paths
                                .iter()
                                .map(|path| path.display().to_string())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default()
                })
            };
            let error_text = move || {
                global::<TrustPrompts>().with(|prompts| {
                    prompts
                        .0
                        .get(&host)
                        .and_then(|pending| pending.error.clone())
                        .unwrap_or_default()
                })
            };
            let body = view()
                .w_full()
                .flex_col()
                .gap_2()
                .px_5()
                .py_3()
                .child(
                    text(tr("trust.message"))
                        .w_full()
                        .whitespace_normal()
                        .line_height(nsh_core::LineHeight::Normal)
                        .text_size(px(13.)),
                )
                .child(
                    text(tr("trust.path_label"))
                        .w_full()
                        .text_size(px(11.5))
                        .text_color(|| nsh_base::theme().muted_foreground),
                )
                .child(
                    text(path_text)
                        .test_id("trust-path")
                        .w_full()
                        .whitespace_normal()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(12.5))
                        .line_height(nsh_core::LineHeight::Normal),
                )
                .child(
                    text(tr("trust.preview_hint"))
                        .w_full()
                        .whitespace_normal()
                        .line_height(nsh_core::LineHeight::Normal)
                        .text_size(px(12.))
                        .text_color(|| nsh_base::theme().muted_foreground),
                )
                .child(when(
                    move || !error_text().is_empty(),
                    move || {
                        text(move || {
                            format!("{}: {}", nsh_core::t!("status.save_failed"), error_text())
                        })
                        .test_id("trust-error")
                        .w_full()
                        .whitespace_normal()
                        .text_size(px(12.))
                        .text_color(|| nsh_base::theme().destructive)
                    },
                ));
            dialog_surface(Lucide::Shield, "trust.title")
                .test_id("trust-prompt")
                .child(scroll().flex_1().min_h(px(0.)).w_full().child(body))
                .child(
                    dialog_footer()
                        .flex_wrap()
                        .child(
                            secondary_button(tr("trust.cancel"), move || cancel_trust_for(host))
                                .test_id("trust-cancel"),
                        )
                        .child(
                            secondary_button(tr("trust.preview_safe_mode"), move || {
                                resolve_trust(host, TrustChoice::Preview)
                            })
                            .element_ref(&preview_ref)
                            .test_id("trust-preview"),
                        )
                        .child(
                            primary_button(tr("trust.trust_project"), move || {
                                resolve_trust(host, TrustChoice::Trust)
                            })
                            .test_id("trust-project"),
                        ),
                )
        },
    )
}

pub(crate) fn open_prompt() -> impl IntoElement {
    crate::windows::tool_window(
        "open-project",
        nsh_core::desktop::WindowKind::Dialog,
        (454., 240.),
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
            let pending = local::<Pending>();
            let body = view()
                .w_full()
                .flex_col()
                .px_5()
                .py_3()
                .gap_2()
                .child(
                    text(move || {
                        pending.with(|s| {
                            let name = s
                                .folders
                                .first()
                                .and_then(|f| f.file_name())
                                .unwrap_or_default();
                            nsh_core::t!("projects.where")
                                .replace("{name}", &name.to_string_lossy())
                        })
                    })
                    .w_full(),
                )
                .child(option_checkbox(
                    "projects.remember",
                    move || pending.with(|s| s.remember),
                    move |b| {
                        pending.update(|s| {
                            s.remember = b;
                            s.error = None;
                        })
                    },
                ))
                .child(when(in_use, || {
                    text(tr("projects.in_use")).w_full().text_size(px(12.))
                }))
                .child(when(
                    move || pending.with(|s| s.error.is_some()),
                    move || {
                        text(move || {
                            pending.with(|s| {
                                format!(
                                    "{}: {}",
                                    nsh_core::t!("status.save_failed"),
                                    s.error.as_deref().unwrap_or_default()
                                )
                            })
                        })
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| nsh_base::theme().destructive)
                        .test_id("projects.save-error")
                    },
                ));
            dialog_surface(Lucide::Info, "projects.open")
                .child(scroll().flex_1().min_h(px(0.)).w_full().child(body))
                .child(
                    dialog_footer()
                        .flex_wrap()
                        .child(secondary_button(tr("projects.cancel"), cancel))
                        .child(secondary_button(tr("projects.new"), || {
                            choose(ProjectOpening::New)
                        }))
                        .child(
                            primary_button(tr("projects.current"), || {
                                choose(ProjectOpening::Current)
                            })
                            .disabled(in_use),
                        ),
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
                        detached: false,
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
    fn OpenPromptHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        global::<Focused>().set(Focused::default());
        provide_context(Rc::new(Scope {
            id: WorkspaceId(0),
            owner: Owner::current(),
            signals: RefCell::new(HashMap::new()),
            services: crate::services::test_services(),
            detached: false,
        }));
        crate::store::trust::trust_for_test(std::path::Path::new("next"));
        store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Dirty", || {
                store::seed_dirty_project_file("main.ets");
                request(vec!["next".into()]);
            }))
            .child(secondary_button("Busy", || {
                store::simulate(Some(store::Activity::Sync), None);
                request(vec!["next".into()]);
            }))
            .child(secondary_button("Clean", || request(vec!["next".into()])))
            .child(text(|| {
                let count = global::<Windows>().with(|s| s.windows.len());
                format!("{count} windows, {:?}", settings().opening)
            }))
            .child(open_prompt())
    }

    fn prompt_app() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OpenPromptHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        Headless::start(config).unwrap()
    }

    #[test]
    fn busy_and_dirty_windows_can_only_open_the_project_separately() -> Result<(), String> {
        for trigger in ["Dirty", "Busy"] {
            let mut app = prompt_app();
            app.wait_for(trigger)?;
            app.press(trigger)?;
            app.wait_for("Save changes and stop tasks before replacing this window.")?;
            let current = "role:button[This Window]";
            assert!(app.screen().accessibility(Some(current))?.unwrap().disabled);
            app.press_key("enter")?;
            app.wait_for(current)?;
            app.press("New Window")?;
            app.wait_for_gone(current, Duration::from_secs(1))?;
            app.wait_for("2 windows, Ask")?;
        }
        Ok(())
    }

    #[test]
    fn failed_opening_preference_stays_in_the_prompt_and_can_be_cleared() -> Result<(), String> {
        let mut app = prompt_app();
        app.wait_for("Clean")?;
        app.press("Clean")?;
        app.wait_for("role:checkbox")?;
        app.press("role:checkbox")?;
        // The test project service rejects writes to the welcome settings.
        app.press("New Window")?;
        app.wait_for("id:projects.save-error")?;
        app.press("role:checkbox")?;
        app.wait_for_gone("id:projects.save-error", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for("1 windows, Ask")?;
        app.press("Clean")?;
        app.wait_for("This Window")?;
        app.press("New Window")?;
        app.wait_for("2 windows, Ask")
    }

    #[component]
    fn MultipleFolders() -> impl IntoElement {
        for root in ["primary", "extra", "extra/child"] {
            crate::store::trust::trust_for_test(std::path::Path::new(root));
        }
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
        crate::store::trust::trust_for_test(std::path::Path::new("focused"));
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
    fn ReferenceWindow() -> impl IntoElement {
        new_window(Vec::new());
        let done = signal(false);
        effect(move || {
            if global::<Mounted>().with(|m| m.0.len()) == 2 && !done.get_untracked() {
                done.set(true);
                untracked(|| {
                    visit(|id, _| {
                        if id.0 == 0 {
                            store::seed_plugin_editor();
                            store::source::reference::open();
                        }
                    })
                });
            }
        });
        desktop()
    }

    #[test]
    fn closing_the_project_disposes_its_open_api_reference_window() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<ReferenceWindow>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:source.api")?;
        app.press_window_close("main")?;
        app.wait_for_gone("id:source.api", Duration::from_secs(2))?;
        assert_eq!(app.window_ids()?, ["workspace-1"]);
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

    #[component]
    fn SyncErrorWindows() -> impl IntoElement {
        new_window(Vec::new());
        let done = signal(false);
        effect(move || {
            if global::<Mounted>().with(|m| m.0.len()) == 2 && !done.get_untracked() {
                done.set(true);
                untracked(|| {
                    store::check_sync_error_isolation(|check| visit(|id, _| check(id.0)));
                });
            }
        });
        desktop()
    }

    #[test]
    fn desktop_scopes_sync_failure_banner_to_its_project_window() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<SyncErrorWindows>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("暂无项目")?;
        app.wait(Duration::from_millis(20))?;
        assert_eq!(app.window_ids()?.len(), 2);
        Ok(())
    }

    const TRUST_PREVIEW_ROOT: &str = "/trust-953-preview";
    const TRUST_RETRY_ROOT: &str = "/trust-953-retry";
    const TRUST_CURRENT_A: &str = "/trust-953-current-a";
    const TRUST_CURRENT_B: &str = "/trust-953-current-b";

    #[derive(Clone)]
    struct CountingBuild {
        syncs: Arc<std::sync::atomic::AtomicUsize>,
        fail: Arc<std::sync::atomic::AtomicBool>,
        block: Arc<std::sync::atomic::AtomicBool>,
    }

    impl open_deveco_core::BuildService for CountingBuild {
        fn name(&self) -> &'static str {
            "trust-counting-build"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "trust sync_project",
            ))
        }
        fn run_sync_for(
            &self,
            _: &open_deveco_core::BuildRequest,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            use std::sync::atomic::Ordering;
            self.syncs.fetch_add(1, Ordering::SeqCst);
            while self.block.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            if self.fail.load(Ordering::SeqCst) {
                Err(open_deveco_core::CoreError::Internal(
                    "trust test sync failure".into(),
                ))
            } else {
                Ok(open_deveco_core::BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("trust build"))
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn install_counting_build(
        syncs: Arc<std::sync::atomic::AtomicUsize>,
        fail: Arc<std::sync::atomic::AtomicBool>,
        block: Arc<std::sync::atomic::AtomicBool>,
    ) -> RestoreServices {
        let previous = crate::services::default_services();
        crate::services::set_app_services(open_deveco_core::AppServices {
            build: Arc::new(CountingBuild { syncs, fail, block }),
            ..crate::services::test_services()
        });
        RestoreServices(previous)
    }

    fn install_test_scope() {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        global::<Focused>().set(Focused(WorkspaceId(0)));
        provide_context(Rc::new(Scope {
            id: WorkspaceId(0),
            owner: Owner::current(),
            signals: RefCell::new(HashMap::new()),
            services: crate::services::default_services(),
            detached: false,
        }));
    }

    fn trust_app<H: Component>() -> Headless
    where
        H::Props: Default,
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<H>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        Headless::start(config).unwrap()
    }

    #[component]
    fn TrustPreviewHarness() -> impl IntoElement {
        install_test_scope();
        view()
            .size_full()
            .flex_col()
            .child(
                view().flex_row().gap_2().p_1().child(
                    secondary_button("Open Preview", || {
                        request(vec![PathBuf::from(TRUST_PREVIEW_ROOT)])
                    })
                    .test_id("trust-test-open"),
                ),
            )
            .child(crate::root_content())
    }

    #[test]
    fn preview_blocks_project_scripts_and_trust_runs_one_initial_sync() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let syncs = Arc::new(AtomicUsize::new(0));
        let fail = Arc::new(AtomicBool::new(false));
        let block = Arc::new(AtomicBool::new(false));
        let _restore = install_counting_build(syncs.clone(), fail, block);
        let mut app = trust_app::<TrustPreviewHarness>();
        app.wait_for("id:trust-test-open")?;
        app.press("id:trust-test-open")?;
        app.wait_for("Trust and Open Project")?;
        app.wait_for(TRUST_PREVIEW_ROOT)?;
        app.press_key("enter")?;
        app.wait_for("id:safe-mode-banner")?;
        assert_eq!(syncs.load(Ordering::SeqCst), 0);
        app.wait(Duration::from_millis(120))?;
        assert_eq!(syncs.load(Ordering::SeqCst), 0);

        app.press("id:safe-mode-trust")?;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while syncs.load(Ordering::SeqCst) < 1 && std::time::Instant::now() < deadline {
            app.wait(Duration::from_millis(20))?;
        }
        assert_eq!(syncs.load(Ordering::SeqCst), 1);
        app.wait_for_gone("id:safe-mode-banner", Duration::from_secs(2))?;
        app.wait(Duration::from_millis(150))?;
        assert_eq!(syncs.load(Ordering::SeqCst), 1);
        Ok(())
    }

    #[component]
    fn TrustRetryHarness() -> impl IntoElement {
        install_test_scope();
        view()
            .size_full()
            .flex_col()
            .child(
                view().flex_row().gap_2().p_1().child(
                    secondary_button("Open Retry", || {
                        request(vec![PathBuf::from(TRUST_RETRY_ROOT)])
                    })
                    .test_id("trust-test-retry"),
                ),
            )
            .child(crate::root_content())
    }

    #[test]
    fn trusted_open_shows_initial_sync_progress_error_and_retry() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let syncs = Arc::new(AtomicUsize::new(0));
        let fail = Arc::new(AtomicBool::new(true));
        let block = Arc::new(AtomicBool::new(true));
        let _restore = install_counting_build(syncs.clone(), fail.clone(), block.clone());
        let mut app = trust_app::<TrustRetryHarness>();
        app.wait_for("id:trust-test-retry")?;
        app.press("id:trust-test-retry")?;
        app.wait_for("Trust and Open Project")?;
        app.wait_for(TRUST_RETRY_ROOT)?;
        app.press("id:trust-project")?;
        app.wait_for("id:initial-sync-progress")?;
        assert_eq!(syncs.load(Ordering::SeqCst), 1);
        block.store(false, Ordering::SeqCst);
        app.wait_for("id:initial-sync-error")?;
        app.wait_for("id:initial-sync-retry")?;
        assert_eq!(syncs.load(Ordering::SeqCst), 1);

        fail.store(false, Ordering::SeqCst);
        app.press("id:initial-sync-retry")?;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while syncs.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
            app.wait(Duration::from_millis(20))?;
        }
        assert_eq!(syncs.load(Ordering::SeqCst), 2);
        app.wait_for_gone("id:initial-sync-banner", Duration::from_secs(2))?;
        app.wait_for_gone("id:safe-mode-banner", Duration::from_secs(1))?;
        Ok(())
    }

    static CANCEL_HARNESS_READY: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);

    #[component]
    fn TrustCancelHarness() -> impl IntoElement {
        use std::sync::atomic::Ordering;
        install_test_scope();
        if !CANCEL_HARNESS_READY.swap(true, Ordering::SeqCst) {
            crate::store::trust::trust_for_test(Path::new(TRUST_CURRENT_A));
            global::<super::Welcome>().set(super::Welcome(open_deveco_core::WelcomeSettings {
                opening: open_deveco_core::ProjectOpening::Current,
                ..Default::default()
            }));
        }
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .p_1()
                    .child(
                        secondary_button("Open A", || {
                            crate::store::open_here(vec![PathBuf::from(TRUST_CURRENT_A)])
                        })
                        .test_id("trust-open-a"),
                    )
                    .child(
                        secondary_button("Open B", || {
                            request(vec![PathBuf::from(TRUST_CURRENT_B)])
                        })
                        .test_id("trust-open-b"),
                    )
                    .child(
                        secondary_button("Revoke", crate::store::revoke_current_project_trust)
                            .test_id("trust-revoke"),
                    )
                    .child(text(move || {
                        format!("root={}", store::current_project_root().display())
                    })),
            )
            .child(crate::root_content())
    }

    #[test]
    fn cancelling_trust_keeps_current_project_and_revoke_enters_safe_mode() -> Result<(), String> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        CANCEL_HARNESS_READY.store(false, Ordering::SeqCst);
        let syncs = Arc::new(AtomicUsize::new(0));
        let fail = Arc::new(AtomicBool::new(false));
        let block = Arc::new(AtomicBool::new(false));
        let _restore = install_counting_build(syncs, fail, block);
        let mut app = trust_app::<TrustCancelHarness>();
        app.wait_for("id:trust-open-a")?;
        app.press("id:trust-open-a")?;
        app.wait_for("root=/trust-953-current-a")?;
        app.press("id:trust-revoke")?;
        app.wait_for("id:safe-mode-banner")?;

        app.press("id:trust-open-b")?;
        app.wait_for("Trust and Open Project")?;
        app.wait_for(TRUST_CURRENT_B)?;
        app.press("id:trust-cancel")?;
        app.wait_for_gone("id:trust-prompt", Duration::from_secs(2))?;
        app.wait_for("root=/trust-953-current-a")?;
        app.wait_for("id:safe-mode-banner")?;
        Ok(())
    }
}
