//! Live ArkUI frames and source navigation. The preview service owns the SDK session.
mod console;
mod inspect;
#[cfg(test)]
mod interactions;
mod profiles;
use super::error_banner;
use crate::controls::{
    button, config_menu, icon_button, icon_menu, lucide_icon, menu_action, text_field,
    version_badge,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::services::app_services;
use crate::store;
use nsh_base::theme;
use nsh_core::prelude::*;
use nsh_core::{KeyEvent, LineHeight, TouchEvent, TouchPhase, WheelEvent, element::ImageSrc};
use open_deveco_core::{
    PreviewDevice, PreviewDeviceProfile, PreviewFailure, PreviewFrame, PreviewInputEvent,
    PreviewNode, PreviewPreset, PreviewRegion, PreviewReload, PreviewRequest, PreviewSnapshot,
    PreviewState, PreviewTarget, PreviewUpdate, PreviewVariant, ToolchainSettings, UiInspectorNode,
};
use std::{path::PathBuf, time::Duration};

const MAX_PREVIEW_RENDER_DEPTH: usize = 16;
const DEVICES: [(PreviewDevice, &str); 10] = [
    (PreviewDevice::Phone, "panels.preview_device_phone"),
    (PreviewDevice::Folded, "panels.preview_device_fold"),
    (PreviewDevice::HalfFolded, "panels.preview_device_half"),
    (PreviewDevice::Unfolded, "panels.preview_device_open"),
    (PreviewDevice::Tablet, "panels.preview_device_tablet"),
    (PreviewDevice::TwoInOne, "panels.preview_device_pc"),
    (PreviewDevice::Wearable, "panels.preview_device_watch"),
    (
        PreviewDevice::SquareWearable,
        "panels.preview_device_square_watch",
    ),
    (PreviewDevice::Tv, "panels.preview_device_tv"),
    (PreviewDevice::Car, "panels.preview_device_car"),
];

#[derive(Clone, PartialEq, Eq)]
struct Source {
    variant: PreviewVariant,
    root: PathBuf,
    entry: PathBuf,
    toolchain: ToolchainSettings,
    revision: u64,
    content: Option<SharedString>,
}

#[derive(Clone, Copy)]
struct Viewport {
    components: Signal<Vec<UiInspectorNode>>,
    selected: Signal<Option<usize>>,
    bitmap: Signal<Option<PreviewFrame>>,
    target: Signal<PreviewTarget>,
    frame: Signal<Option<ImageSrc>>,
    screen: Signal<(u32, u32)>,
    regions: Signal<Vec<PreviewRegion>>,
    status: Signal<PreviewState>,
    error: Signal<SharedString>,
    fit: Signal<f32>,
    available: Signal<f32>,
    name: Signal<Option<String>>,
    radius: Signal<Option<u32>>,
    hovered: Signal<Option<PreviewRegion>>,
}
impl Viewport {
    fn new() -> Self {
        Self {
            components: signal(Vec::new()),
            selected: signal(None),
            bitmap: signal_with(None, SignalEquals::Never),
            target: signal(PreviewTarget::default()),
            frame: signal(None),
            screen: signal((1, 1)),
            regions: signal(Vec::new()),
            status: signal(PreviewState::Stopped),
            error: signal(SharedString::default()),
            fit: signal(1.),
            available: signal(300.),
            name: signal(None),
            radius: signal(None),
            hovered: signal(None),
        }
    }
}

#[derive(Clone, Copy)]
struct Panel {
    index: usize,
    views: [Viewport; 4],
    active: Signal<usize>,
    count: Signal<usize>,
    manager: Signal<bool>,
    manager_button: ElementRef,
    draft: Signal<Option<profiles::Draft>>,
    custom: Signal<Vec<PreviewPreset>>,
    multi: Signal<bool>,

    source: Signal<Option<Source>>,
    snapshot: Signal<Option<PreviewSnapshot>>,
    target: Signal<PreviewTarget>,
    frame: Signal<Option<ImageSrc>>,
    screen: Signal<(u32, u32)>,
    regions: Signal<Vec<PreviewRegion>>,
    hovered: Signal<Option<PreviewRegion>>,
    inspect: Signal<bool>,
    debugging: Signal<bool>,
    status: Signal<PreviewState>,
    error: Signal<SharedString>,
    paused: Signal<bool>,
    zoom: Signal<f32>,
    fit: Signal<f32>,
    available: Signal<f32>,
    live: Signal<bool>,
    settings: Signal<bool>,
    mask: Signal<bool>,
    tree: Signal<bool>,
    sync_input: Signal<bool>,
}

impl Panel {
    fn new() -> Self {
        let views = std::array::from_fn(|_| Viewport::new());
        let first = views[0];
        Self {
            index: 0,
            views,
            active: signal(0),
            count: signal(1),
            manager: signal(false),
            manager_button: element_ref(),
            draft: signal(None),
            custom: signal(Vec::new()),
            multi: signal(false),
            source: signal(None),
            snapshot: signal(None),
            target: first.target,
            frame: first.frame,
            screen: first.screen,
            regions: first.regions,
            hovered: first.hovered,
            inspect: signal(false),
            status: first.status,
            error: first.error,
            debugging: signal(false),
            paused: signal(false),
            zoom: signal(0.),
            fit: first.fit,
            available: first.available,
            live: signal(true),
            settings: signal(false),
            mask: signal(true),
            tree: signal(false),
            sync_input: signal(false),
        }
    }

    fn ready(self) -> bool {
        self.source.with(Option::is_some)
            && self.snapshot.with(Option::is_some)
            && self.status.get() != PreviewState::Starting
            && !self.debugging.get()
            && !store::build_busy()
    }

    fn can_debug(self) -> bool {
        self.ready()
            && !store::debug_active()
            && !self.lite()
            && !self.target.with(|t| t.card)
            && self
                .snapshot
                .with(|s| s.as_ref().is_some_and(|s| s.rich_previewer_path.is_some()))
    }

    fn select_target(self, target: PreviewTarget) {
        self.views[0].name.set(None);
        self.views[0].radius.set(None);
        self.main().target.set(target);
        self.launch(true);
    }

    fn slot(self, index: usize) -> Self {
        let v = self.views[index];
        Self {
            index,
            target: v.target,
            screen: v.screen,
            frame: v.frame,
            regions: v.regions,
            hovered: v.hovered,
            status: v.status,
            error: v.error,
            fit: v.fit,
            available: v.available,
            ..self
        }
    }
    fn main(self) -> Self {
        self.slot(0)
    }
    fn lite(self) -> bool {
        self.source.with(|s| {
            s.as_ref().is_some_and(|source| {
                matches!(
                    source.entry.extension().and_then(|ext| ext.to_str()),
                    Some("js" | "hml")
                )
            })
        })
    }

    fn stop(self) {
        self.debugging.set(false);
        if let Some(target) = app_services().preview.preview_debug_target() {
            store::forget_preview_session(target);
        }
        if let Err(err) = app_services().preview.stop_preview() {
            log::warn!("Previewer: {err}");
        }
        for i in 0..self.count.get_untracked() {
            let slot = self.slot(i);
            slot.clear();
            slot.status.set(PreviewState::Stopped);
        }
    }

    fn clear(self) {
        self.frame.set(None);
        self.regions.set(Vec::new());
        self.views[self.index].components.set(Vec::new());
        self.views[self.index].selected.set(None);
        self.views[self.index].bitmap.set(None);
        self.hovered.set(None);
        self.error.set(SharedString::default());
    }

    fn primary_only(self) {
        self.count.set(1);
        self.active.set(0);
        self.multi.set(false);
        self.settings.set(false);
        self.manager.set(false);
        for i in 1..self.views.len() {
            self.slot(i).clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync(
        self,
        root: PathBuf,
        revision: u64,
        toolchain: ToolchainSettings,
        active: Option<(PathBuf, SharedString)>,
        variant: PreviewVariant,
        source_request: Option<(PathBuf, Option<SharedString>)>,
        target_request: Option<store::preview::TargetRequest>,
    ) {
        let forced = source_request.is_some();
        let active = source_request.or_else(|| active.map(|(path, content)| (path, Some(content))));
        let previous = self.source.get_untracked().filter(|s| s.root == root);
        // Stack navigation must not replace a paused Previewer with the selected source.
        if !forced
            && self.debugging.get_untracked()
            && let Some(source) = previous.as_ref()
        {
            if source.revision != revision
                && source.variant == variant
                && source.toolchain == toolchain
                && self.live.get_untracked()
                && self.status.get_untracked() == PreviewState::Running
            {
                self.source.update(|s| {
                    if let Some(s) = s {
                        s.revision = revision;
                    }
                });
                self.launch_mode(PreviewReload::Live);
            }
            return;
        }
        let active_problem = active.as_ref().and_then(|(path, _)| {
            app_services()
                .preview
                .preview_entry_problem(path)
                .map(|problem| (path.clone(), problem))
        });
        if let Some((path, problem)) = active_problem.clone()
            && (forced || previous.is_none())
        {
            self.source.set(None);
            self.snapshot.set(None);
            self.stop();
            self.clear();
            let failure = store::preview::record_entry_failure(&path, problem);
            let message = store::preview::failure_reason(&failure);
            self.error.set(message);
            return;
        }
        let usable = active_problem.is_none();
        let Some((entry, content)) = active.and_then(|(path, content)| {
            let inspecting = (self.inspect.get_untracked() || self.tree.get_untracked())
                && self.views.iter().take(self.count.get_untracked()).any(|v| {
                    v.regions
                        .with_untracked(|rs| rs.iter().any(|r| r.file == path))
                });
            if usable && (!inspecting || forced) {
                Some((path, content))
            } else {
                previous.as_ref().map(|s| (s.entry.clone(), None))
            }
        }) else {
            if self.source.get_untracked().is_some() {
                self.source.set(None);
                self.snapshot.set(None);
                self.stop();
                self.clear();
            }
            return;
        };
        let source = Source {
            variant,
            root,
            entry,
            toolchain,
            revision,
            content,
        };
        if previous.as_ref() == Some(&source) {
            if let Some(request) = target_request
                .as_ref()
                .filter(|request| request.path == source.entry)
                && let Some(snapshot) = self.snapshot.get_untracked()
                && let Some(target) =
                    store::preview::matching_target(&snapshot.targets, request).cloned()
            {
                store::preview::consume(request.nonce);
                self.select_target(target);
                return;
            }
            if !forced {
                return;
            }
        }
        let new_file = forced
            || previous
                .as_ref()
                .is_none_or(|old| old.entry != source.entry);
        let reload = forced
            || new_file
            || previous.as_ref().is_some_and(|old| {
                old.revision != revision
                    || old.toolchain != source.toolchain
                    || old.variant != source.variant
            });
        // The SDK compiles saved files. Keep the active target and its frame in
        // sync until the next save, even while typing a new decorator.
        if !reload
            && self
                .snapshot
                .with_untracked(|s| s.as_ref().is_some_and(|s| s.rich_previewer_path.is_some()))
        {
            return;
        }
        if previous.is_none() {
            match app_services().project.preview_presets(&source.root) {
                Ok(items) => self.custom.set(items),
                Err(e) => store::preview::append(0, e.to_string()),
            }
            self.multi.set(false);
            self.count.set(1);
            self.active.set(0);
        }
        self.source.set(Some(source.clone()));
        let snapshot = match app_services().preview.render_snapshot(
            &source.entry,
            source.content.as_deref(),
            &source.toolchain,
        ) {
            Ok(s) => s,
            Err(e) => {
                self.stop();
                self.snapshot.set(None);
                let message = e.to_string();
                store::preview::append(0, message.clone());
                store::preview::record_failure(PreviewFailure::from_output(
                    &message,
                    Some(source.entry.clone()),
                    &[],
                ));
                self.error.set(message.into());
                return;
            }
        };
        if let Some((nonce, target)) = target_request
            .as_ref()
            .filter(|request| request.path == source.entry)
            .and_then(|request| {
                store::preview::matching_target(&snapshot.targets, request)
                    .cloned()
                    .map(|target| (request.nonce, target))
            })
        {
            store::preview::consume(nonce);
            if new_file {
                self.inspect.set(false);
                self.tree.set(false);
                self.zoom.set(0.);
            }
            self.snapshot.set(Some(snapshot));
            self.select_target(target);
            return;
        }
        if new_file {
            self.inspect.set(false);
            self.tree.set(false);
            self.zoom.set(0.);
        }
        if new_file
            || self
                .snapshot
                .with_untracked(|s| s.as_ref().is_none_or(|s| s.targets != snapshot.targets))
        {
            let mut next = snapshot.targets.first().cloned().unwrap_or_default();
            if self.lite() {
                self.primary_only();
            }
            if self.multi.get_untracked() && !self.lite() {
                next.profile = self.target.get_untracked().profile;
            } else {
                self.views[0].name.set(None);
                self.views[0].radius.set(None);
            }
            self.target.set(next);
        }
        self.snapshot.set(Some(snapshot));
        if reload && (self.live.get_untracked() || new_file) && !self.paused.get_untracked() {
            if new_file {
                self.launch(true)
            } else {
                self.launch_mode(PreviewReload::Live)
            }
        }
    }

    fn launch(self, clear: bool) {
        if clear {
            for i in 0..self.count.get_untracked() {
                self.slot(i).clear();
            }
        }
        self.launch_mode(PreviewReload::Build);
    }
    fn launch_mode(self, mode: PreviewReload) {
        self.launch_as(mode, false)
    }
    fn launch_as(self, mode: PreviewReload, debug: bool) {
        let Some(source) = self.source.get_untracked() else {
            return;
        };
        if self.paused.get_untracked() && mode == PreviewReload::Profiles {
            return;
        }
        self.paused.set(false);
        store::preview::clear_failure();
        let mut profiles = vec![];
        for index in 0..self.count.get_untracked() {
            let slot = self.slot(index);
            slot.error.set(SharedString::default());
            profiles.push(slot.target.get_untracked().profile);
        }
        let entry_file = source.entry.clone();
        let request = PreviewRequest {
            variant: source.variant,
            entry_file: source.entry,
            root: source.root,
            toolchain: source.toolchain,
            target: self.main().target.get_untracked(),
        };
        let service = app_services().preview;
        let continue_debug = self.debugging.get_untracked() && mode == PreviewReload::Live;
        if !continue_debug && let Some(target) = service.preview_debug_target() {
            store::forget_preview_session(target);
        }
        let result = if debug {
            store::start_preview_debug(request)
        } else {
            service.reload_profiles(request, &profiles, mode)
        };
        self.debugging.set(debug || continue_debug);
        if let Err(err) = result {
            self.stop();
            let message = err.to_string();
            store::preview::append(0, message.clone());
            let failure = PreviewFailure::from_output(&message, Some(entry_file), &[]);
            let reason = store::preview::failure_reason(&failure);
            store::preview::record_failure(failure);
            self.main().error.set(reason);
        } else {
            self.main().status.set(service.state());
        }
    }
    fn profile(self, edit: impl FnOnce(&mut PreviewDeviceProfile)) {
        self.target.update(|t| edit(&mut t.profile));
        self.launch_mode(PreviewReload::Profiles);
    }
    fn poll(self) {
        let service = app_services().preview;
        let (status, update) = service.poll_profile(self.index);
        self.status.set(status);
        if self.index == 0 && self.debugging.get_untracked() {
            if let Some(target) = service.preview_debug_target()
                && !store::debug_active()
            {
                store::show_preview_session(target);
            }
            if service.state() == PreviewState::Stopped {
                self.debugging.set(false);
            }
        }
        let PreviewUpdate {
            components,
            frame,
            original_frame,
            regions,
            logs,
            error,
            failure,
        } = update;
        for line in &logs {
            store::preview::append(self.index, line.clone());
        }
        if let Some(components) = components {
            inspect::install(self.views[self.index], components);
        }
        if let Some(frame) = frame {
            self.views[self.index]
                .bitmap
                .set(Some(original_frame.unwrap_or_else(|| frame.clone())));
            self.screen.set((frame.screen_width, frame.screen_height));
            self.frame
                .set(Some(ImageSrc::rgba(frame.width, frame.height, frame.rgba)));
        }
        if let Some(regions) = regions {
            self.regions.set(regions);
        }
        let error = error.filter(|error| !error.is_empty());
        if error.is_some() || failure.is_some() {
            if status == PreviewState::Stopped {
                self.clear();
            }
            let entry = self.source.get_untracked().map(|source| source.entry);
            store::preview::record_update_failure(entry, error.clone(), failure, &logs);
            if let Some(failure) = store::preview::failure() {
                self.error.set(store::preview::failure_reason(&failure));
            } else if let Some(error) = error {
                self.error.set(error.into());
            }
        }
    }
}

pub fn previewer_body() -> impl IntoElement {
    let panel = Panel::new();
    let target_request = store::preview::target_request();
    effect(move || {
        let root = store::current_project_root();
        let revision = store::preview_revision();
        let toolchain = store::current_toolchain();
        let active = store::active_file_snapshot();
        let variant = PreviewVariant {
            product: store::active_product(),
            targets: store::configurations::module_variants()
                .into_iter()
                .map(|(module, selected, _)| (module, selected))
                .collect(),
        };
        let source_request = store::preview::take_request();
        let target_request = target_request.get();
        untracked(|| {
            panel.sync(
                root,
                revision,
                toolchain,
                active,
                variant,
                source_request,
                target_request,
            )
        });
    });
    let viewport = computed(store::emulator::controls::screen);
    effect(move || {
        if let Some((width, height)) = viewport.get() {
            untracked(|| {
                if !panel.lite() && panel.snapshot.with_untracked(Option::is_some) {
                    panel.slot(panel.active.get_untracked()).profile(|profile| {
                        profile.width = width;
                        profile.height = height;
                        profile.landscape = width > height;
                    });
                }
            });
        }
    });
    let _poll = set_interval(Duration::from_millis(33), move || {
        for i in 0..panel.count.get_untracked() {
            panel.slot(i).poll();
        }
    });
    let service = app_services().preview;
    nsh_core::element::desktop::on_app_quit(|| async {
        if let Err(e) = app_services().preview.stop_preview() {
            log::warn!("Previewer: {e}");
        }
    });
    cleanup(move || {
        if let Some(target) = service.preview_debug_target() {
            store::forget_preview_session(target);
        }
        if let Err(e) = service.stop_preview() {
            log::warn!("Previewer: {e}");
        }
    });
    panel_body(panel)
}

pub fn previewer_log_panel() -> impl IntoElement {
    console::panel()
}

fn panel_body(panel: Panel) -> impl IntoElement {
    let room = signal(300f32);
    let height = signal(520f32);
    let width = signal(300f32);
    let state = move || panel.status.get();
    let structural = move || {
        panel
            .snapshot
            .with(|s| s.as_ref().is_some_and(|s| s.rich_previewer_path.is_none()))
    };
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .overflow_hidden()
        .on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0))
        .child(titlebar(panel))
        .child(actions(panel, room))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex_row()
                .bg(|| color(crate::theme::role("preview-surface")))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .flex_col()
                        .style_when(
                            move || panel.settings.get() && room.get() < 460.,
                            |s| s.hidden(),
                        )
                        .child(when(
                            move || !panel.error.get().is_empty(),
                            move || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_1()
                                    .child(error_banner(move || panel.error.get()))
                                    .child(
                                        view().px_2().flex_row().justify_end().child(
                                            crate::controls::secondary_icon_button(
                                                Lucide::Terminal,
                                                tr("panels.preview_open_logs"),
                                                store::preview::open_tool,
                                            )
                                            .test_id("preview.open-logs"),
                                        ),
                                    )
                            },
                        ))
                        .child(when(
                            move || structural() && !panel.paused.get(),
                            move || {
                                view()
                                    .test_id("preview.sdk-banner")
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .gap_2()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .bg(|| theme().muted)
                                    .border_b_1()
                                    .border_color(|| theme().border)
                                    .child(lucide_icon(
                                        Lucide::TriangleExclamationPoint,
                                        14.,
                                        || color(crate::theme::warning()),
                                    ))
                                    .child(
                                        text(tr("panels.preview_sdk_missing"))
                                            .flex_1()
                                            .min_w(px(140.))
                                            .text_size(px(11.5))
                                            .text_color(|| theme().foreground),
                                    )
                                    .child(
                                        crate::controls::secondary_button(
                                            tr("panels.preview_configure_sdk"),
                                            store::open_sdk_settings,
                                        )
                                        .test_id("preview.configure-sdk"),
                                    )
                            },
                        ))
                        .child(when(
                            move || panel.snapshot.with(Option::is_none),
                            || {
                                text(tr("panels.preview_empty_hint"))
                                    .m_3()
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground)
                            },
                        ))
                        .child(when(
                            move || {
                                panel.snapshot.with(Option::is_some)
                                    && state() == PreviewState::Starting
                            },
                            move || view().w_full().h(px(2.)).bg(|| theme().primary),
                        ))
                        .child(when(
                            move || panel.paused.get(),
                            move || {
                                view().flex_1().items_center().justify_center().child(
                                    crate::controls::secondary_icon_button(
                                        Lucide::Play,
                                        tr("panels.start_preview"),
                                        move || panel.launch(true),
                                    )
                                    .disabled(move || !panel.ready()),
                                )
                            },
                        ))
                        .child(when(
                            move || {
                                !panel.paused.get()
                                    && (structural()
                                        || (!panel.error.get().is_empty()
                                            && panel.frame.with(Option::is_none)))
                            },
                            move || {
                                scroll()
                                    .w_full()
                                    .flex_1()
                                    .child(view().w_full().p_3().child(outline(panel)))
                            },
                        ))
                        .child(when(
                            move || {
                                !structural()
                                    && !panel.paused.get()
                                    && panel.snapshot.with(Option::is_some)
                                    && (panel.error.get().is_empty()
                                        || panel.frame.with(Option::is_some))
                            },
                            move || {
                                let show = move || {
                                    (panel.tree.get() || panel.inspect.get())
                                        && panel.frame.with(Option::is_some)
                                };
                                view()
                                    .w_full()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .flex_col()
                                    .style_when(move || room.get() >= 530., |s| s.flex_row())
                                    .child(
                                        view()
                                            .min_w(px(0.))
                                            .min_h(px(0.))
                                            .flex_1()
                                            .flex_col()
                                            .on_layout(move |b: &Bounds<Points>| {
                                                height.set(b.size.height.0);
                                                width.set(b.size.width.0);
                                            })
                                            .child(profiles::grid(panel, width, height)),
                                    )
                                    .child(when(show, move || {
                                        view()
                                            .w_full()
                                            .h(relative(0.46))
                                            .min_h(px(0.))
                                            .flex_shrink_0()
                                            .style_when(
                                                move || room.get() >= 530.,
                                                |s| s.w(px(246.)).h_full(),
                                            )
                                            .bg(|| theme().sidebar)
                                            .child(dynamic(move || {
                                                inspect::pane(panel.slot(panel.active.get()))
                                                    .into_element()
                                            }))
                                    }))
                            },
                        )),
                )
                .child(when(
                    move || panel.settings.get(),
                    move || dynamic(move || settings_panel(panel.slot(panel.active.get()), room)),
                )),
        )
        .child(when(
            move || panel.manager.get(),
            move || profiles::manager(panel, room),
        ))
}

fn titlebar(panel: Panel) -> impl IntoElement {
    view()
        .w_full()
        .h(px(40.))
        .flex_shrink_0()
        .px_2()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("tabs.previewer"))
                .tooltip(crate::controls::hint_tooltip(move || {
                    let _ = panel.status.get();
                    store::preview_state_label()
                }))
                .pl_1()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(dynamic(move || {
            if panel.status.get() == PreviewState::Stopped {
                icon_button(
                    Lucide::Play,
                    tr("panels.start_preview"),
                    || false,
                    move || panel.launch(true),
                )
                .test_id("preview.play")
                .disabled(move || !panel.ready())
                .into_element()
            } else {
                let label = tr("panels.preview_stop");
                button()
                    .accessibility_label(label)
                    .cursor_pointer()
                    .tooltip(crate::controls::hint_tooltip(label))
                    .w(px(26.))
                    .h(px(26.))
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || {
                        panel.paused.set(true);
                        panel.stop();
                    })
                    .child(lucide_icon(Lucide::Square, 15., || {
                        color(crate::theme::role("error"))
                    }))
                    .into_element()
            }
        }))
        .child(when(
            move || !panel.lite() && !panel.target.with(|t| t.card),
            move || {
                icon_button(
                    Lucide::Bug,
                    tr("debugger.preview"),
                    move || panel.debugging.get(),
                    move || {
                        if panel.debugging.get_untracked() {
                            panel.stop()
                        } else if !store::debug_active() && !store::build_busy() {
                            // Only the primary canvas owns the debug transport.
                            // Leave outline and selection mode before sending input.
                            panel.inspect.set(false);
                            panel.tree.set(false);
                            panel.primary_only();
                            panel.main().clear();
                            panel.launch_as(PreviewReload::Build, true);
                        }
                    },
                )
                .test_id("debugger.preview")
                .disabled(move || !panel.debugging.get() && !panel.can_debug())
            },
        ))
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("panels.preview_refresh"),
                || false,
                move || {
                    panel.paused.set(false);
                    panel.launch(false);
                },
            )
            .test_id("preview.refresh")
            .disabled(move || !panel.ready()),
        )
        .child(
            icon_button(
                Lucide::Plug,
                move || {
                    if panel.live.get() {
                        tr("panels.preview_live_off")()
                    } else {
                        tr("panels.preview_live_on")()
                    }
                },
                move || panel.live.get(),
                move || {
                    panel.live.update(|v| *v = !*v);
                    if panel.live.get_untracked() && !panel.paused.get_untracked() && panel.ready()
                    {
                        panel.launch(false);
                    }
                },
            )
            .test_id("preview.live"),
        )
        .child(
            view()
                .flex_row()
                .child(when(
                    move || panel.views[panel.active.get()].frame.with(Option::is_some),
                    move || {
                        icon_button(
                            Lucide::Camera,
                            tr("panels.preview_screenshot"),
                            || false,
                            move || screenshot(panel),
                        )
                        .test_id("preview.screenshot")
                    },
                ))
                .child(
                    icon_button(
                        Lucide::Terminal,
                        tr("panels.preview_open_logs"),
                        || store::BottomTab::PreviewerLog.visible(),
                        store::preview::open_tool,
                    )
                    .test_id("preview.logs"),
                ),
        )
        .child(
            icon_menu(Lucide::EllipsisVertical, "panels.preview_options", 26.)
                .child(menu_action(tr("panels.preview_settings"), move || {
                    panel.settings.update(|v| *v = !*v)
                }))
                .child(menu_action(
                    tr("panels.preview_logs"),
                    store::preview::open_tool,
                ))
                .child(
                    menu_action(tr("profiles.mocks"), move || profiles::create_mocks(panel))
                        .test_id("preview.mocks")
                        .disabled(move || panel.lite() || !panel.ready()),
                ),
        )
        .child(icon_button(
            Lucide::Minus,
            tr("explorer.hide_right_panel"),
            || false,
            store::toggle_right_panel,
        ))
}

fn page_label(panel: Panel) -> SharedString {
    panel.source.with(|source| {
        let Some(s) = source else {
            return SharedString::default();
        };
        let entry = s.entry.with_extension("");
        let path = open_deveco_core::path::to_posix_rel_path(&s.root, &entry)
            .unwrap_or_else(|| open_deveco_core::path::display_path(&entry));
        if let Some((module, route)) = path.split_once("/src/main/ets/") {
            let name = module.rsplit('/').next().unwrap_or(module);
            let target = panel.target.get();
            if target.component.is_some() {
                format!("{name} : {}", target.title).into()
            } else {
                format!("{name} : /{route}").into()
            }
        } else {
            path.into()
        }
    })
}

// Sizes are display presets in physical pixels at 2x. HarmonyOS names
// dimensions by row count first, then column count.
fn widget_viewport(dimension: &str) -> (u32, u32) {
    match dimension {
        "1*2" => (328, 152),
        "2*4" => (696, 328),
        "4*4" => (696, 696),
        "6*4" => (696, 1064),
        _ => (328, 328),
    }
}

fn actions(panel: Panel, room: Signal<f32>) -> impl IntoElement {
    let zoom = move |factor: f32| {
        let fit = panel.fit.get_untracked();
        let current = panel.zoom.get_untracked();
        panel
            .zoom
            .set((if current == 0. { fit } else { current } * factor).clamp(0.02, 2.));
    };
    view()
        .w_full()
        .min_w(px(0.))
        .h(px(32.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .px_1()
        .gap_0p5()
        .bg(|| theme().muted)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .min_w(px(0.))
                .flex_1()
                .overflow_hidden()
                .child(dynamic(move || {
                    let targets = panel
                        .snapshot
                        .with(|s| s.as_ref().map(|s| s.targets.clone()).unwrap_or_default());
                    if targets.len() <= 1 {
                        text(move || page_label(panel))
                            .pl_2()
                            .text_size(px(13.))
                            .truncate()
                            .text_color(|| theme().foreground)
                            .tooltip(crate::controls::hint_tooltip(move || page_label(panel)))
                            .into_element()
                    } else {
                        config_menu(
                            Lucide::Layers,
                            move || page_label(panel),
                            move || {
                                px((room.get() - if room.get() < 348. { 150. } else { 258. })
                                    .max(60.))
                            },
                            targets
                                .into_iter()
                                .map(|t| {
                                    menu_action(SharedString::from(t.title.clone()), move || {
                                        panel.select_target(t.clone());
                                    })
                                    .into_element()
                                })
                                .collect(),
                        )
                        .into_element()
                    }
                })),
        )
        .child(when(
            move || !panel.lite(),
            move || {
                view()
                    .flex_row()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .child(icon_button(
                        Lucide::ScanEye,
                        tr("panels.preview_view"),
                        move || !panel.tree.get() && !panel.inspect.get(),
                        move || {
                            panel.tree.set(false);
                            panel.inspect.set(false);
                        },
                    ))
                    .child(icon_button(
                        Lucide::Layers,
                        tr("panels.preview_outline"),
                        move || panel.tree.get(),
                        move || {
                            panel.tree.set(true);
                            panel.inspect.set(false);
                        },
                    ))
                    .child(icon_button(
                        Lucide::Eye,
                        tr("panels.preview_pick"),
                        move || panel.inspect.get(),
                        move || {
                            panel.tree.set(false);
                            panel.inspect.set(true);
                        },
                    ))
            },
        ))
        .child(when(
            move || !panel.lite(),
            move || {
                view()
                    .flex_row()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .child(
                        icon_button(
                            Lucide::LayoutGrid,
                            tr("panels.preview_devices"),
                            move || panel.manager.get(),
                            move || {
                                panel.settings.set(false);
                                panel.draft.set(None);
                                panel.manager.update(|v| *v = !*v);
                            },
                        )
                        .test_id("preview.devices")
                        .element_ref(&panel.manager_button),
                    )
            },
        ))
        .child(when(
            move || panel.count.get() > 1,
            move || {
                icon_button(
                    Lucide::Link,
                    tr("panels.preview_sync_input"),
                    move || panel.sync_input.get(),
                    move || panel.sync_input.update(|v| *v = !*v),
                )
                .test_id("preview.sync-input")
            },
        ))
        .child(when(
            move || room.get() >= 348.,
            move || {
                icon_button(
                    Lucide::SquareDashed,
                    tr("panels.preview_mask"),
                    move || panel.mask.get(),
                    move || panel.mask.update(|v| *v = !*v),
                )
            },
        ))
        .child(
            when(
                move || room.get() < 348.,
                move || {
                    icon_menu(Lucide::ZoomIn, "panels.preview_plus", 26.)
                        .child(menu_action(tr("panels.preview_plus"), move || zoom(1.25)))
                        .child(menu_action(tr("panels.preview_minus"), move || zoom(0.8)))
                        .child(menu_action(tr("panels.preview_fit"), move || {
                            panel.zoom.set(0.)
                        }))
                        .child(menu_action(tr("panels.preview_actual"), move || {
                            panel.zoom.set(1. / pixel_ratio())
                        }))
                        .child(menu_action(tr("panels.preview_mask"), move || {
                            panel.mask.update(|v| *v = !*v)
                        }))
                },
            )
            .otherwise(move || {
                view()
                    .flex_row()
                    .gap_0p5()
                    .child(icon_button(
                        Lucide::ZoomOut,
                        tr("panels.preview_minus"),
                        || false,
                        move || zoom(0.8),
                    ))
                    .child(icon_button(
                        Lucide::ZoomIn,
                        tr("panels.preview_plus"),
                        || false,
                        move || zoom(1.25),
                    ))
                    .child(icon_button(
                        Lucide::Scan,
                        tr("panels.preview_fit"),
                        move || panel.zoom.get() == 0.,
                        move || panel.zoom.set(0.),
                    ))
                    .child(
                        button()
                            .test_id("preview.zoom-percent")
                            .accessibility_label(tr("panels.preview_fit"))
                            .tooltip(crate::controls::hint_tooltip(tr("panels.preview_fit")))
                            .h(px(26.))
                            .px_1()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .on_press(move || panel.zoom.set(0.))
                            .child(
                                text(move || {
                                    SharedString::from(format!(
                                        "{}%",
                                        effective_zoom_percent(panel.zoom.get(), panel.fit.get())
                                    ))
                                })
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                            ),
                    )
                    .child(
                        button()
                            .accessibility_label(tr("panels.preview_actual"))
                            .tooltip(crate::controls::hint_tooltip(tr("panels.preview_actual")))
                            .h(px(26.))
                            .w(px(26.))
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .on_press(move || panel.zoom.set(1. / pixel_ratio()))
                            .child(
                                text("1:1")
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    )
            }),
        )
}

fn device_label(panel: Panel) -> SharedString {
    if let Some(name) = panel.views[panel.index].name.get() {
        return name.into();
    }
    panel.target.with(|t| {
        if let Some(size) = open_deveco_core::NewWidgetConfig::DIMENSIONS
            .into_iter()
            .find(|d| widget_viewport(d) == (t.profile.width, t.profile.height))
        {
            return format!("{} · {size}", tr("widget.title")()).into();
        }
        tr(DEVICES
            .iter()
            .find(|(d, _)| *d == t.profile.device)
            .unwrap()
            .1)()
    })
}

fn settings_panel(panel: Panel, room: Signal<f32>) -> impl IntoElement {
    let query = signal(String::new());
    let matches = move |key| {
        tr(key)()
            .to_lowercase()
            .contains(&query.get().to_lowercase())
    };
    let label = |key| {
        text(tr(key))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
    };
    let locales = move || {
        [
            "zh-CN", "en-US", "zh-TW", "ru-RU", "de-DE", "es-ES", "fr-FR", "ja-JP", "ko-KR",
            "ar-EG", "he-IL", "fa-IR",
        ]
        .into_iter()
        .map(move |locale| {
            let label = if matches!(locale, "ar-EG" | "he-IL" | "fa-IR") {
                format!("{locale} (RTL)")
            } else {
                locale.to_owned()
            };
            menu_action(SharedString::from(label), move || {
                panel.profile(|p| p.locale = locale.replace('-', "_"))
            })
            .into_element()
        })
        .collect()
    };
    let sizes = move || {
        [85, 100, 115, 130, 150, 175, 200]
            .into_iter()
            .map(move |n| {
                menu_action(SharedString::from(format!("{n}%")), move || {
                    panel.profile(|p| p.font_scale = n)
                })
                .into_element()
            })
            .collect()
    };
    view()
        .test_id("preview.settings")
        .w(move || px(if room.get() < 460. { room.get() } else { 230. }))
        .h_full()
        .flex_shrink_0()
        .border_l_1()
        .border_color(|| theme().border)
        .bg(|| theme().muted)
        .flex_col()
        .child(
            view()
                .h(px(32.))
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || device_label(panel))
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_size(px(14.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::X,
                        tr("tab_menu.close"),
                        || false,
                        move || panel.settings.set(false),
                    )
                    .test_id("preview.settings-close"),
                ),
        )
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .p_3()
                    .gap_3()
                    .flex_col()
                    .child(
                        text_field()
                            .w_full()
                            .h(px(28.))
                            .placeholder(crate::i18n::tr_string("panels.preview_search"))
                            .value(move || query.get())
                            .on_change(move |s: &str| query.set(s.to_owned())),
                    )
                    .child(
                        text(tr("panels.preview_settings"))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        view()
                            .w_full()
                            .p_2()
                            .gap_2()
                            .flex_col()
                            .bg(|| theme().sidebar)
                            .child(when(
                                move || matches("panels.preview_locale"),
                                move || {
                                    view()
                                        .flex_col()
                                        .child(label("panels.preview_locale"))
                                        .child(config_menu(
                                            Lucide::Languages,
                                            move || {
                                                panel.target.with(|t| {
                                                    t.profile.locale.replace('_', "-").into()
                                                })
                                            },
                                            move || px((room.get() - 44.).clamp(60., 180.)),
                                            locales(),
                                        ))
                                },
                            ))
                            .child(when(
                                move || !panel.lite() && matches("panels.preview_font"),
                                move || {
                                    view()
                                        .flex_col()
                                        .child(label("panels.preview_font"))
                                        .child(config_menu(
                                            Lucide::Type,
                                            move || {
                                                panel.target.with(|t| {
                                                    format!("{}%", t.profile.font_scale).into()
                                                })
                                            },
                                            move || px((room.get() - 44.).clamp(60., 180.)),
                                            sizes(),
                                        ))
                                        .child(profiles::font_slider(panel))
                                },
                            ))
                            .child(when(
                                move || !panel.lite() && matches("panels.preview_dark"),
                                move || {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(label("panels.preview_dark"))
                                        .child(icon_button(
                                            Lucide::Moon,
                                            tr("panels.preview_dark"),
                                            move || panel.target.with(|t| t.profile.dark),
                                            move || panel.profile(|p| p.dark = !p.dark),
                                        ))
                                },
                            ))
                            .child(when(
                                move || matches("panels.preview_mask"),
                                move || {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(label("panels.preview_mask"))
                                        .child(icon_button(
                                            Lucide::Smartphone,
                                            tr("panels.preview_mask"),
                                            move || panel.mask.get(),
                                            move || panel.mask.update(|v| *v = !*v),
                                        ))
                                },
                            ))
                            .child(
                                text(move || {
                                    panel.target.with(|t| {
                                        SharedString::from(format!(
                                            "{} × {} · {} dpi",
                                            t.profile.width, t.profile.height, t.profile.dpi
                                        ))
                                    })
                                })
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                            ),
                    ),
            ),
        )
}

fn device_view(panel: Panel, height: Signal<f32>) -> impl IntoElement {
    // Fit the full physical screen with room for the device controls and bezel.
    effect(move || {
        let (w, h) = panel.screen.get();
        let reserved = if panel.count.get() > 1 { 94. } else { 152. };
        let fit =
            ((panel.available.get() - 40.) / w as f32).min((height.get() - reserved) / h as f32);
        panel.fit.set(fit.clamp(0.02, 1.));
    });
    let width = move || {
        let scale = panel.zoom.get();
        panel.screen.get().0 as f32 * if scale == 0. { panel.fit.get() } else { scale }
    };
    let radius = move || {
        let d = panel.target.with(|t| t.profile.device);
        if !panel.mask.get() {
            0.
        } else if let Some(radius) = panel.views[panel.index].radius.get() {
            width() * radius as f32 / panel.screen.get().0.max(1) as f32
        } else if d == PreviewDevice::Wearable {
            width() / 2.
        } else {
            (width() * 0.09).min(30.)
        }
    };
    let content_width = move || (width() + 24.).max(panel.available.get());
    let controls = move || {
        view()
            .w_full()
            .min_w(px(0.))
            .flex_shrink_0()
            .px_1()
            .h(px(30.))
            .flex_row()
            .items_center()
            .child(
                text(move || device_label(panel))
                    .min_w(px(0.))
                    .truncate()
                    .max_w(move || px((panel.available.get() - 102.).clamp(10., 145.)))
                    .tooltip(crate::controls::hint_tooltip(move || device_label(panel)))
                    .text_color(|| theme().foreground)
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                text(move || {
                    panel.target.with(|t| {
                        let size = |px: u32| {
                            tr(match px * 160 / t.profile.dpi {
                                0..600 => "panels.preview_small",
                                600..720 => "panels.preview_medium",
                                _ => "panels.preview_large",
                            })()
                        };
                        format!(
                            " ({}: {}, {}: {})",
                            tr("panels.preview_width")(),
                            size(t.profile.width),
                            tr("panels.preview_height")(),
                            size(t.profile.height)
                        )
                    })
                })
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
            )
            .child(when(
                move || !panel.lite(),
                move || {
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("panels.preview_back"),
                        || false,
                        move || {
                            send(
                                panel,
                                PreviewInputEvent::Key {
                                    key: "Escape".into(),
                                    down: true,
                                },
                            )
                        },
                    )
                },
            ))
            .child(when(
                move || !panel.lite(),
                move || {
                    icon_button(
                        Lucide::RotateCw,
                        tr("panels.preview_rotate"),
                        || false,
                        move || {
                            panel.profile(|p| {
                                std::mem::swap(&mut p.width, &mut p.height);
                                p.landscape = !p.landscape;
                            })
                        },
                    )
                },
            ))
            .child(
                icon_button(
                    Lucide::EllipsisVertical,
                    tr("panels.preview_settings"),
                    move || panel.settings.get() && panel.active.get() == panel.index,
                    move || {
                        let same = panel.active.get_untracked() == panel.index;
                        panel.active.set(panel.index);
                        panel.settings.update(|v| *v = !same || !*v)
                    },
                )
                .test_id(&format!("preview.device-settings-{}", panel.index)),
            )
    };
    let v_scroll = element_ref();
    let h_scroll = element_ref();
    let scroll_pos = signal((0f32, 0f32));
    let frame = view()
        .flex_shrink_0()
        .p(move || px(if panel.mask.get() { 4. } else { 0. }))
        .rounded(move || px(radius() + if panel.mask.get() { 7. } else { 0. }))
        .border_color(|| color(crate::theme::role("preview-frame")))
        .border(move || px(if panel.mask.get() { 1. } else { 0. }))
        .bg(move || {
            if panel.mask.get() {
                color(crate::theme::role("preview-shell"))
            } else {
                transparent_black()
            }
        })
        .child(
            view()
                .rounded(move || px(radius()))
                .overflow_hidden()
                .bg(|| color(crate::theme::role("preview-surface")))
                .child(canvas_view(panel, width, v_scroll, h_scroll, scroll_pos)),
        );
    view()
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(controls())
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .element_ref(&v_scroll)
                .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
                    scroll_pos.update(|p| p.1 = e.offset.y.0);
                })
                .child(
                    scroll()
                        .horizontal()
                        .w_full()
                        .element_ref(&h_scroll)
                        .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
                            scroll_pos.update(|p| p.0 = e.offset.x.0);
                        })
                        .h(move || {
                            let (w, h) = panel.screen.get();
                            px((width() * h as f32 / w as f32 + 42.).max(height.get() - 30.))
                        })
                        .child(
                            view()
                                .w(move || px(content_width()))
                                .h_full()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .pb_5()
                                .child(frame),
                        ),
                ),
        )
}

fn project_point(position: Point<Points>, size: (f32, f32), screen: (u32, u32)) -> (u32, u32) {
    let axis = |point: f32, length: f32, pixels: u32| {
        ((point / length.max(1.) * pixels as f32).floor() as u32).min(pixels.saturating_sub(1))
    };
    (
        axis(position.x.0, size.0, screen.0),
        axis(position.y.0, size.1, screen.1),
    )
}

fn effective_zoom_percent(zoom: f32, fit: f32) -> u32 {
    let scale = if zoom <= 0. { fit } else { zoom };
    (scale.clamp(0.02, 2.) * 100.).round() as u32
}

fn zoom_scale_for_wheel(current: f32, fit: f32, delta_y: f32) -> f32 {
    let base = if current <= 0. { fit } else { current };
    let factor = if delta_y < 0. { 1.12 } else { 1. / 1.12 };
    (base * factor).clamp(0.02, 2.)
}

/// Match a cursor line to the active component region.
/// Falls back to the nearest enclosing/preceding component in the same file
/// so placing the cursor on a chained modifier (e.g. `.fontSize(20)`) keeps
/// its component highlighted on the preview canvas.
fn find_region_for_cursor<'a>(
    regions: &'a [PreviewRegion],
    file: Option<&std::path::Path>,
    line: u32,
) -> Option<&'a PreviewRegion> {
    let file = file?;
    if let Some(exact) = regions
        .iter()
        .rev()
        .find(|r| r.line == line && r.file == file)
    {
        return Some(exact);
    }
    regions
        .iter()
        .rev()
        .filter(|r| r.file == file && r.line <= line)
        .max_by_key(|r| r.line)
}

fn hit(regions: &[PreviewRegion], x: u32, y: u32) -> Option<&PreviewRegion> {
    let (x, y) = (x as f32, y as f32);
    regions.iter().rev().find(|r| {
        let [left, top, w, h] = r.bounds;
        x >= left && x < left + w && y >= top && y < top + h
    })
}

fn screenshot(panel: Panel) {
    let index = panel.active.get_untracked();
    let Some(frame) = panel.views[index].bitmap.get_untracked() else {
        return;
    };
    let service = app_services().preview;
    spawn(async move {
        let dialog = nsh_core::file_dialog::SaveDialog::new()
            .title(nsh_core::t!("panels.preview_screenshot"))
            .file_name("Previewer.png");
        let error = match pick_save_path(dialog).await {
            Ok(Some(mut path)) => {
                if path.extension().is_none() {
                    path.set_extension("png");
                }
                match blocking(move || service.save_preview_frame(&path, &frame)).await {
                    Ok(Ok(())) => {
                        store::set_status_custom(nsh_core::t!("panels.preview_saved"));
                        return;
                    }
                    Ok(Err(err)) => err.to_string(),
                    Err(err) => err.to_string(),
                }
            }
            Ok(None) => return,
            Err(err) => err.to_string(),
        };
        store::preview::append(index, error);
    });
}

fn remap(event: &PreviewInputEvent, from: (u32, u32), to: (u32, u32)) -> PreviewInputEvent {
    use PreviewInputEvent::*;
    let scale = |v: u32, a: u32, b: u32| {
        ((u64::from(v) * u64::from(b)) / u64::from(a.max(1))).min(u64::from(b.saturating_sub(1)))
            as u32
    };
    let sx = |x| scale(x, from.0, to.0);
    let sy = |y| scale(y, from.1, to.1);
    match *event {
        Press(x, y) => Press(sx(x), sy(y)),
        Move(x, y) => Move(sx(x), sy(y)),
        Release(x, y) => Release(sx(x), sy(y)),
        Scroll { x, y, delta } => Scroll {
            x: sx(x),
            y: sy(y),
            delta: (f64::from(delta) * f64::from(to.1) / f64::from(from.1.max(1))).round() as i32,
        },
        _ => event.clone(),
    }
}

fn send(panel: Panel, event: PreviewInputEvent) {
    let service = app_services().preview;
    let sync = panel.sync_input.get_untracked() && !matches!(event, PreviewInputEvent::Viewport(_));
    for index in 0..panel.count.get_untracked() {
        let target = panel.views[index];
        let next = if index == panel.index {
            event.clone()
        } else if sync && target.status.get_untracked() == PreviewState::Running {
            remap(
                &event,
                panel.screen.get_untracked(),
                target.screen.get_untracked(),
            )
        } else {
            continue;
        };
        if let Err(e) = service.send_profile_input(index, next) {
            log::warn!("Preview input: {e}");
        }
    }
}

fn keyboard(panel: Panel, e: &KeyEvent, down: bool) {
    if (e.modifiers.cmd || e.modifiers.ctrl) && !e.modifiers.alt_graph {
        return;
    }
    if e.key.chars().count() == 1 {
        if down {
            send(panel, PreviewInputEvent::Text(e.key.to_string()));
        }
    } else {
        send(
            panel,
            PreviewInputEvent::Key {
                key: e.key.to_string(),
                down,
            },
        );
    }
}

fn canvas_view(
    panel: Panel,
    scaled: impl Fn() -> f32 + Copy + 'static,
    v_scroll: ElementRef,
    h_scroll: ElementRef,
    scroll_pos: Signal<(f32, f32)>,
) -> impl IntoElement {
    let size = signal((1., 1.));
    let focus = element_ref();
    let space_down = signal(false);
    let pan_anchor = signal(None::<((f32, f32), (f32, f32))>);
    effect(move || {
        let w = (size.get().0 * pixel_ratio()).round() as u32;
        if w > 1 && panel.status.get() == PreviewState::Running {
            send(panel, PreviewInputEvent::Viewport(w));
        }
    });
    focus.on_focus_out(move || {
        space_down.set(false);
        pan_anchor.set(None);
    });
    let project = move |pos| project_point(pos, size.get_untracked(), panel.screen.get_untracked());
    view()
        .relative()
        .flex_shrink_0()
        .w(move || px(scaled()))
        .aspect_ratio(move || {
            let (w, h) = panel.screen.get();
            w as f32 / h as f32
        })
        .on_layout(move |b: &Bounds<Points>| size.set((b.size.width.0, b.size.height.0)))
        .child(crate::controls::bitmap_stream(
            move || panel.frame.get(),
            false,
        ))
        .child(dynamic(move || {
            if !panel.inspect.get() && !panel.tree.get() {
                return view().into_element();
            }
            let (w, h) = panel.screen.get();
            let (line, _) = store::editor_cursor_pos();
            let file = store::active_file_snapshot().map(|(file, _)| file);
            let cursor_bounds = panel
                .regions
                .with(|rs| find_region_for_cursor(rs, file.as_deref(), line).map(|r| r.bounds));
            let hovered = panel.hovered.get();
            let mut layer = view()
                .absolute()
                .inset_0()
                .pointer_events(nsh_core::PointerEvents::None);
            let viewport = panel.views[panel.index];
            let selected = viewport
                .selected
                .get()
                .and_then(|i| viewport.components.with(|nodes| nodes.get(i)?.rect));
            if let Some(rect) = selected {
                layer = layer.child(crate::panels::inspector::overlay_box(rect, w, h, true));
            } else if let Some([x, y, rw, rh]) = cursor_bounds {
                layer = layer.child(
                    view()
                        .absolute()
                        .left(relative(x / w.max(1) as f32))
                        .top(relative(y / h.max(1) as f32))
                        .w(relative(rw / w.max(1) as f32))
                        .h(relative(rh / h.max(1) as f32))
                        .border_2()
                        .border_color(|| theme().primary)
                        .bg(|| theme().primary.opacity(0.12)),
                );
            }
            if let Some(region) = hovered {
                let [x, y, rw, rh] = region.bounds;
                let badge_top = if y > 24. {
                    relative((y - 22.) / h.max(1) as f32)
                } else {
                    relative((y + 2.) / h.max(1) as f32)
                };
                layer = layer
                    .child(
                        view()
                            .absolute()
                            .left(relative(x / w.max(1) as f32))
                            .top(relative(y / h.max(1) as f32))
                            .w(relative(rw / w.max(1) as f32))
                            .h(relative(rh / h.max(1) as f32))
                            .border_1()
                            .border_dashed()
                            .border_color(crate::theme::warning)
                            .bg(|| crate::theme::warning().opacity(0.12)),
                    )
                    .child(
                        view()
                            .absolute()
                            .left(relative((x / w.max(1) as f32).clamp(0., 0.72)))
                            .top(badge_top)
                            .px_1()
                            .rounded(px(3.))
                            .bg(|| theme().popover)
                            .border_1()
                            .border_color(|| theme().border)
                            .child(
                                text(format!(
                                    "{}×{} · L{}",
                                    rw.round() as u32,
                                    rh.round() as u32,
                                    region.line
                                ))
                                .text_size(px(10.))
                                .text_color(|| theme().popover_foreground),
                            ),
                    );
            }
            layer.into_element()
        }))
        .child(
            view()
                .absolute()
                .inset_0()
                .focusable(true)
                .element_ref(&focus)
                .test_id(&format!("preview.canvas-{}", panel.index))
                .on_mouse_move(move |e: &nsh_core::MouseEvent| {
                    if let Some(((start_x, start_y), (orig_h, orig_v))) = pan_anchor.get_untracked()
                    {
                        if e.pressed_button == Some(nsh_core::MouseButton::Middle)
                            || (space_down.get_untracked()
                                && e.pressed_button == Some(nsh_core::MouseButton::Left))
                        {
                            let next_h = (orig_h - (e.page_position.x.0 - start_x)).max(0.);
                            let next_v = (orig_v - (e.page_position.y.0 - start_y)).max(0.);
                            h_scroll.scroll_to(point(px(next_h), px(0.)), false);
                            v_scroll.scroll_to(point(px(0.), px(next_v)), false);
                            scroll_pos.set((next_h, next_v));
                            return;
                        }
                        pan_anchor.set(None);
                    } else if e.pressed_button == Some(nsh_core::MouseButton::Middle)
                        || (space_down.get_untracked()
                            && e.pressed_button == Some(nsh_core::MouseButton::Left))
                    {
                        pan_anchor.set(Some((
                            (e.page_position.x.0, e.page_position.y.0),
                            scroll_pos.get_untracked(),
                        )));
                        return;
                    }
                    if panel.inspect.get_untracked() {
                        let (x, y) = project(e.position);
                        let found = panel.regions.with_untracked(|rs| hit(rs, x, y).cloned());
                        panel.hovered.set(found);
                    }
                })
                .on_mouse_up(move |_: &nsh_core::MouseEvent| {
                    pan_anchor.set(None);
                })
                .on_mouse_leave(move |_: &nsh_core::MouseEvent| {
                    pan_anchor.set(None);
                    if panel.hovered.with_untracked(Option::is_some) {
                        panel.hovered.set(None);
                    }
                })
                .on_touch(move |e: &TouchEvent| {
                    if space_down.get_untracked() {
                        return;
                    }
                    let Some(touch) = e.points.iter().find(|p| p.changed) else {
                        return;
                    };
                    let (x, y) = project(touch.location);
                    if panel.inspect.get_untracked() {
                        if e.phase == TouchPhase::Start {
                            let picked =
                                panel.views[panel.index].components.with_untracked(|nodes| {
                                    open_deveco_core::hit_test_ui_nodes(nodes, x as i32, y as i32)
                                });
                            if let Some(index) = picked {
                                inspect::select(panel, index);
                            } else if let Some(r) =
                                panel.regions.with_untracked(|rs| hit(rs, x, y).cloned())
                            {
                                store::open_diagnostic_location(r.file, r.line, r.column);
                            }
                        }
                        return;
                    }
                    send(
                        panel,
                        match e.phase {
                            TouchPhase::Start => {
                                focus.focus();
                                PreviewInputEvent::Press(x, y)
                            }
                            TouchPhase::Move => PreviewInputEvent::Move(x, y),
                            TouchPhase::End | TouchPhase::Cancel => {
                                PreviewInputEvent::Release(x, y)
                            }
                        },
                    );
                })
                .on_wheel(move |e: &WheelEvent| {
                    let delta_y = e.delta.points(px(32.)).y.0;
                    if e.modifiers.ctrl || e.modifiers.cmd {
                        if delta_y != 0. {
                            let next = zoom_scale_for_wheel(
                                panel.zoom.get_untracked(),
                                panel.fit.get_untracked(),
                                delta_y,
                            );
                            panel.zoom.set(next);
                        }
                        return;
                    }
                    let (x, y) = project(e.position);
                    let delta = delta_y * panel.screen.get_untracked().1 as f32
                        / size.get_untracked().1.max(1.);
                    if delta != 0. {
                        send(
                            panel,
                            PreviewInputEvent::Scroll {
                                x,
                                y,
                                delta: delta.round() as i32,
                            },
                        );
                    }
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), " " | "Space") {
                        space_down.set(true);
                        return;
                    }
                    keyboard(panel, e, true);
                })
                .on_key_up(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), " " | "Space") {
                        space_down.set(false);
                        pan_anchor.set(None);
                        return;
                    }
                    keyboard(panel, e, false);
                }),
        )
}

fn outline(panel: Panel) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(
            text(tr("panels.preview_outline"))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(dynamic(move || {
            // Re-render the structural tree when the application theme changes.
            let _theme = theme();
            let snapshot = panel.snapshot.get().unwrap_or_default();
            let target = panel.target.get();
            let (_, state_vars, nodes) = snapshot.component_for(&target);
            let tree = build_preview_tree(nodes);
            let state_vars = state_vars.to_vec();
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(
                    view()
                        .w_full()
                        .min_h(px(180.))
                        .rounded(px(8.))
                        .p_2()
                        .bg(|| color(crate::theme::role("preview-surface")))
                        .overflow_hidden()
                        .flex_col()
                        .gap_1()
                        .children(
                            tree.into_iter()
                                .map(|node| render_preview_tree_node(node, false, 0)),
                        ),
                )
                .when(!state_vars.is_empty(), |v| {
                    v.child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .child(text(tr("panels.preview_state_vars")).text_size(px(11.)))
                            .children(state_vars.into_iter().map(|(key, value)| {
                                version_badge(SharedString::from(format!("@{key} = {value}")))
                            })),
                    )
                })
        }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewTreeNode {
    node: PreviewNode,
    children: Vec<PreviewTreeNode>,
}

fn build_preview_tree(nodes: &[PreviewNode]) -> Vec<PreviewTreeNode> {
    let mut roots: Vec<PreviewTreeNode> = Vec::new();
    let mut stack: Vec<(usize, PreviewTreeNode)> = Vec::new();

    for node in nodes {
        while let Some((top_depth, _)) = stack.last() {
            if *top_depth >= node.depth {
                let (_, completed) = stack.pop().expect("non-empty stack");
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(completed);
                } else {
                    roots.push(completed);
                }
            } else {
                break;
            }
        }
        stack.push((
            node.depth,
            PreviewTreeNode {
                node: node.clone(),
                children: Vec::new(),
            },
        ));
    }

    while let Some((_, completed)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(completed);
        } else {
            roots.push(completed);
        }
    }

    roots
}

fn render_preview_tree_node(tree: PreviewTreeNode, in_row: bool, depth: usize) -> AnyElement {
    if depth >= MAX_PREVIEW_RENDER_DEPTH {
        return view()
            .px_1p5()
            .py_0p5()
            .rounded(px(4.0))
            .bg(color(crate::theme::role("preview-placeholder")))
            .child(lucide_icon(Lucide::Ellipsis, 14.0, || {
                color(crate::theme::role("preview-muted"))
            }))
            .into_element();
    }

    let node = tree.node;
    let children = tree.children;
    let kind = node.kind.as_str();

    let bg_color = prop_color(&node.props, &["backgroundColor"]);
    let font_color = prop_color(&node.props, &["fontColor", "color"]);
    let font_size = prop_f32(&node.props, "fontSize");
    let font_weight = prop_font_weight(&node.props);
    let border_radius = prop_f32(&node.props, "borderRadius");
    let padding = prop_f32(&node.props, "padding");
    let full_width = prop_is_full(&node.props, "width");

    match kind {
        "Text" | "Span" => {
            let content = if node.label.trim().is_empty() {
                "Text".to_owned()
            } else {
                node.label
            };
            let size_pt = font_size
                .map(|s| (s * 0.68).clamp(10.0, 21.0))
                .unwrap_or(12.5);
            let fg = font_color.unwrap_or_else(|| match bg_color {
                Some(bg) if bg.luminance() < 0.18 => white(),
                Some(_) => black(),
                None => color(crate::theme::role("preview-content")),
            });
            let txt = text(content)
                .text_size(px(size_pt))
                .line_height(LineHeight::Normal)
                .font_weight(font_weight.unwrap_or(FontWeight::NORMAL))
                .text_color(fg)
                .when(!in_row || full_width, |t| t.w_full().min_w(px(0.0)));

            if bg_color.is_some() || border_radius.is_some() {
                view()
                    .px_2()
                    .py_1()
                    .rounded(px(border_radius.unwrap_or(6.0).clamp(0.0, 18.0)))
                    .when_some(bg_color, |v, c| v.bg(c))
                    .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                    .child(txt)
                    .into_element()
            } else {
                txt.into_element()
            }
        }
        "Button" => {
            let bg = bg_color.unwrap_or_else(|| color(crate::theme::role("preview-button")));
            let fg = font_color.unwrap_or_else(|| {
                if bg_color.is_none() {
                    color(crate::theme::role("preview-on-button"))
                } else if bg.luminance() > 0.18 {
                    black()
                } else {
                    white()
                }
            });
            let radius = border_radius.unwrap_or(14.0).clamp(2.0, 20.0);
            let label = if node.label.trim().is_empty() {
                "Button".to_owned()
            } else {
                node.label
            };
            let mut btn = view()
                .px_3()
                .py_1p5()
                .rounded(px(radius))
                .bg(bg)
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .shadow_2xs()
                .when(full_width, |v| v.w_full().min_w(px(0.0)));
            if children.is_empty() {
                btn = btn.child(
                    text(label)
                        .text_size(px(font_size
                            .map(|s| (s * 0.72).clamp(10.5, 16.0))
                            .unwrap_or(12.0)))
                        .line_height(LineHeight::Normal)
                        .font_weight(font_weight.unwrap_or(FontWeight::MEDIUM))
                        .text_color(fg),
                );
            } else {
                btn = btn.children(
                    children
                        .into_iter()
                        .map(|c| render_preview_tree_node(c, true, depth + 1)),
                );
            }
            btn.into_element()
        }
        "TextInput" | "TextArea" | "Search" => {
            let placeholder = extract_object_prop(&node.label, "placeholder")
                .or_else(|| extract_object_prop(&node.label, "text"))
                .unwrap_or_else(|| {
                    let trimmed = node.label.trim();
                    if trimmed.is_empty() || trimmed.starts_with('{') {
                        node.kind.clone()
                    } else {
                        trimmed.to_owned()
                    }
                });
            let is_textarea = kind == "TextArea";
            let is_search = kind == "Search";
            view()
                .test_id(&format!("preview.node-{kind}"))
                .w_full()
                .min_w(px(0.0))
                .when(is_textarea, |v| v.min_h(px(46.0)).items_start())
                .when(!is_textarea, |v| v.min_h(px(28.0)).items_center())
                .px_2()
                .py_1()
                .rounded(px(border_radius.unwrap_or(8.0).clamp(2.0, 18.0)))
                .bg(bg_color.unwrap_or_else(|| color(crate::theme::role("preview-placeholder"))))
                .border_1()
                .border_color(color(crate::theme::role("preview-divider")))
                .flex_row()
                .gap_1p5()
                .when(is_search, |v| {
                    v.child(lucide_icon(Lucide::Search, 11.5, || {
                        color(crate::theme::role("preview-muted"))
                    }))
                })
                .child(
                    text(placeholder)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(color(crate::theme::role("preview-muted"))),
                )
                .into_element()
        }
        "Divider" => view()
            .w_full()
            .h(px(1.0))
            .my_0p5()
            .bg(bg_color.unwrap_or_else(|| color(crate::theme::role("preview-track"))))
            .into_element(),
        "Progress" | "LoadingProgress" => {
            let pct =
                extract_progress_percent(&node.label).unwrap_or(if kind == "LoadingProgress" {
                    38.0
                } else {
                    55.0
                });
            let bar_fg = bg_color.unwrap_or_else(|| color(crate::theme::role("preview-button")));
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_0p5()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(node.kind.clone())
                                .text_size(px(9.5))
                                .line_height(LineHeight::Normal)
                                .text_color(color(crate::theme::role("preview-muted"))),
                        )
                        .child(
                            text(format!("{pct:.0}%"))
                                .text_size(px(9.5))
                                .line_height(LineHeight::Normal)
                                .text_color(color(crate::theme::role("preview-muted"))),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .h(px(6.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(color(crate::theme::role("preview-track")))
                        .child(
                            view()
                                .h_full()
                                .w(relative((pct / 100.0).clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(bar_fg),
                        ),
                )
                .into_element()
        }
        "Slider" => {
            let pct = extract_progress_percent(&node.label).unwrap_or(45.0);
            let active_color =
                bg_color.unwrap_or_else(|| color(crate::theme::role("preview-button")));
            view()
                .w_full()
                .min_w(px(0.0))
                .py_1()
                .flex_row()
                .items_center()
                .child(
                    view()
                        .relative()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(color(crate::theme::role("preview-track")))
                        .child(
                            view()
                                .h_full()
                                .w(relative((pct / 100.0).clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(active_color),
                        ),
                )
                .into_element()
        }
        "Toggle" | "Checkbox" | "Radio" => {
            let is_on = extract_bool_prop(&node.label, "isOn")
                .or_else(|| extract_bool_prop(&node.label, "select"))
                .unwrap_or(true);
            let is_switch = kind == "Toggle" && !node.label.contains("Checkbox");
            let mark = if is_on {
                if let Some(bg) = bg_color {
                    if bg.luminance() < 0.18 {
                        white()
                    } else {
                        black()
                    }
                } else {
                    color(crate::theme::role("preview-on-button"))
                }
            } else {
                color(crate::theme::role("preview-content"))
            };
            let active_bg = if is_on {
                bg_color.unwrap_or_else(|| color(crate::theme::role("preview-button")))
            } else {
                color(crate::theme::role("preview-track"))
            };
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(if is_switch {
                    view()
                        .w(px(28.0))
                        .h(px(16.0))
                        .p(px(2.0))
                        .rounded_full()
                        .bg(active_bg)
                        .flex_row()
                        .items_center()
                        .when(is_on, |v| v.justify_end())
                        .when(!is_on, |v| v.justify_start())
                        .child(view().w(px(12.0)).h(px(12.0)).rounded_full().bg(mark))
                        .into_element()
                } else {
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .rounded(px(if kind == "Radio" { 99.0 } else { 4.0 }))
                        .bg(active_bg)
                        .items_center()
                        .justify_center()
                        .when(is_on, |v| {
                            v.child(lucide_icon(Lucide::Check, 10.0, move || mark))
                        })
                        .into_element()
                })
                .child(
                    text(node.kind.clone())
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .text_color(color(crate::theme::role("preview-muted"))),
                )
                .into_element()
        }
        "Image" | "SymbolGlyph" => {
            let src_label = if node.label.trim().is_empty() {
                node.kind.clone()
            } else {
                node.label
            };
            view()
                .px_2()
                .py_1p5()
                .rounded(px(border_radius.unwrap_or(8.0).clamp(2.0, 18.0)))
                .bg(bg_color.unwrap_or_else(|| color(crate::theme::role("preview-placeholder"))))
                .border_1()
                .border_color(color(crate::theme::role("preview-divider")))
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(lucide_icon(Lucide::Sparkles, 12.0, || {
                    color(crate::theme::role("preview-focus"))
                }))
                .child(
                    text(src_label)
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .text_color(color(crate::theme::role("preview-content"))),
                )
                .into_element()
        }
        "Blank" => view().h(px(6.0)).flex_1().into_element(),
        "Column" | "Row" | "Stack" | "Flex" | "List" | "ListItem" | "Scroll" | "Grid"
        | "GridItem" | "Tabs" | "TabContent" | "Navigation" | "NavDestination" | "Refresh"
        | "RelativeContainer" | "WaterFlow" | "FlowItem" | "Swiper" | "Badge" => {
            let is_horizontal = matches!(kind, "Row" | "Flex");
            let pad = padding.map(|p| (p * 0.45).clamp(4.0, 10.0)).unwrap_or(6.0);
            let container_bg = bg_color.unwrap_or_else(|| match kind {
                "Stack" | "List" | "ListItem" | "Scroll" | "Grid" | "GridItem" => {
                    color(crate::theme::role("preview-placeholder"))
                }
                _ => color(crate::theme::role("preview-surface")),
            });
            let tag_text = if !node.label.is_empty() && node.label.len() <= 22 {
                format!("{} {}", node.kind, node.label)
            } else {
                node.kind.clone()
            };

            let body = if children.is_empty() {
                view()
                    .w_full()
                    .min_h(px(14.0))
                    .items_center()
                    .justify_center()
                    .child(
                        text(node.kind.clone())
                            .text_size(px(9.5))
                            .line_height(LineHeight::Normal)
                            .text_color(color(crate::theme::role("preview-muted"))),
                    )
                    .into_element()
            } else {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .when(is_horizontal, |v| {
                        v.flex_row().flex_wrap().items_center().gap_1p5()
                    })
                    .when(!is_horizontal, |v| v.flex_col().gap_1p5())
                    .children(
                        children
                            .into_iter()
                            .map(|c| render_preview_tree_node(c, is_horizontal, depth + 1)),
                    )
                    .into_element()
            };

            view()
                .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                .p(px(pad))
                .rounded(px(border_radius.unwrap_or(6.0).clamp(2.0, 18.0)))
                .bg(container_bg)
                .test_id(&format!("preview.node-{kind}"))
                .border_1()
                .border_dashed()
                .border_color(color(crate::theme::role("preview-divider")))
                .flex_col()
                .gap_1()
                .child(
                    view().flex_row().items_center().gap_1().child(
                        text(tag_text)
                            .truncate()
                            .text_size(px(9.5))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color(crate::theme::role("preview-muted"))),
                    ),
                )
                .child(body)
                .into_element()
        }
        _ => {
            let summary = if node.label.is_empty() {
                node.kind.clone()
            } else {
                format!("{} ({})", node.kind, node.label)
            };
            view()
                .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                .px_2()
                .py_1()
                .rounded(px(border_radius.unwrap_or(6.0).clamp(2.0, 16.0)))
                .bg(bg_color.unwrap_or_else(|| color(crate::theme::role("preview-placeholder"))))
                .border_1()
                .border_color(color(crate::theme::role("preview-divider")))
                .flex_col()
                .gap_1()
                .child(
                    text(summary)
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(
                            font_color
                                .unwrap_or_else(|| color(crate::theme::role("preview-content"))),
                        ),
                )
                .when(!children.is_empty(), |v| {
                    v.children(
                        children
                            .into_iter()
                            .map(|c| render_preview_tree_node(c, false, depth + 1)),
                    )
                })
                .into_element()
        }
    }
}

fn prop_val<'a>(props: &'a [(String, String)], name: &str) -> Option<&'a str> {
    props
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn prop_f32(props: &[(String, String)], name: &str) -> Option<f32> {
    let raw = prop_val(props, name)?.trim().trim_matches(['\'', '"']);
    let num_end = raw
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(raw.len());
    raw[..num_end].parse::<f32>().ok()
}

fn prop_is_full(props: &[(String, String)], name: &str) -> bool {
    prop_val(props, name)
        .map(str::trim)
        .is_some_and(|v| v == "100%")
}

fn prop_font_weight(props: &[(String, String)]) -> Option<FontWeight> {
    let raw = prop_val(props, "fontWeight")?.to_ascii_lowercase();
    if raw.contains("bold") || raw.contains("700") || raw.contains("800") || raw.contains("900") {
        Some(FontWeight::BOLD)
    } else if raw.contains("medium") || raw.contains("500") || raw.contains("600") {
        Some(FontWeight::MEDIUM)
    } else if raw.contains("light") || raw.contains("300") {
        Some(FontWeight::LIGHT)
    } else {
        None
    }
}

fn prop_color(props: &[(String, String)], names: &[&str]) -> Option<Hsla> {
    for name in names {
        if let Some(raw) = prop_val(props, name)
            && let Some(c) = parse_arkui_color(raw)
        {
            return Some(c);
        }
    }
    None
}

fn parse_arkui_color(raw: &str) -> Option<Hsla> {
    let trimmed = raw.trim().trim_matches(['\'', '"']);
    if trimmed.is_empty() {
        return None;
    }
    match trimmed {
        "Color.White" => return Some(white()),
        "Color.Black" => return Some(black()),
        "Color.Red" => return Hsla::parse_hex("#eb1e1e").ok(),
        "Color.Blue" => return Hsla::parse_hex("#1661f3").ok(),
        "Color.Green" => return Hsla::parse_hex("#1eb849").ok(),
        "Color.Gray" | "Color.Grey" => return Hsla::parse_hex("#808080").ok(),
        "Color.Orange" => return Hsla::parse_hex("#f38016").ok(),
        "Color.Yellow" => return Hsla::parse_hex("#f5df14").ok(),
        "Color.Pink" => return Hsla::parse_hex("#ed5ea3").ok(),
        "Color.Transparent" => return Some(transparent_black()),
        _ => {}
    }
    // ArkUI `#AARRGGBB` 8-digit hex
    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.len() == 8
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && let (Ok(a), Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&hex[0..2], 16),
            u8::from_str_radix(&hex[2..4], 16),
            u8::from_str_radix(&hex[4..6], 16),
            u8::from_str_radix(&hex[6..8], 16),
        )
    {
        return Some(
            Rgba {
                r: r as f32 / 255.0,
                g: g as f32 / 255.0,
                b: b as f32 / 255.0,
                a: a as f32 / 255.0,
            }
            .to_hsla(),
        );
    }
    trimmed.parse::<Hsla>().ok()
}

fn extract_object_prop(label: &str, key: &str) -> Option<String> {
    let idx = label.find(key)?;
    let after = &label[idx + key.len()..];
    let after_colon = after.trim_start().strip_prefix(':')?.trim_start();
    if let Some(q) = after_colon
        .chars()
        .next()
        .filter(|c| *c == '\'' || *c == '"')
    {
        let rest = &after_colon[q.len_utf8()..];
        let end = rest.find(q)?;
        return Some(rest[..end].to_owned());
    }
    let end = after_colon.find([',', '}']).unwrap_or(after_colon.len());
    let val = after_colon[..end].trim();
    (!val.is_empty()).then(|| val.to_owned())
}

fn extract_bool_prop(label: &str, key: &str) -> Option<bool> {
    match extract_object_prop(label, key)?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn extract_progress_percent(label: &str) -> Option<f32> {
    let val = extract_object_prop(label, "value")?.parse::<f32>().ok()?;
    let total = extract_object_prop(label, "total")
        .and_then(|t| t.parse::<f32>().ok())
        .unwrap_or(100.0);
    if total <= 0.0 {
        Some(val.clamp(0.0, 100.0))
    } else {
        Some(((val / total) * 100.0).clamp(0.0, 100.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronized_gestures_use_the_destinations_physical_dimensions() {
        use PreviewInputEvent::*;
        let remap = |e| super::remap(&e, (400, 800), (600, 400));
        assert_eq!(remap(Press(200, 400)), Press(300, 200));
        assert_eq!(remap(Move(400, 800)), Move(599, 399));
        assert_eq!(
            remap(Scroll {
                x: 20,
                y: 80,
                delta: -10
            }),
            Scroll {
                x: 30,
                y: 40,
                delta: -5
            }
        );
        assert_eq!(remap(Text("字".into())), Text("字".into()));
    }

    #[test]
    fn maps_zoomed_pixels_and_picks_the_innermost_visible_node() {
        let project = |x, y| project_point(point(px(x), px(y)), (180., 390.), (1080, 2340));
        assert_eq!(project(90., 195.), (540, 1170));
        assert_eq!(project(-1., 500.), (0, 2339));
        let region = |line, bounds| PreviewRegion {
            file: "page.ets".into(),
            line,
            column: 1,
            bounds,
        };
        let nodes = [
            region(1, [0., 0., 1080., 2340.]),
            region(2, [500., 1150., 80., 40.]),
        ];
        assert_eq!(hit(&nodes, 540, 1170).unwrap().line, 2);
        assert_eq!(hit(&nodes, 580, 1170).unwrap().line, 1);
        assert!(hit(&nodes, 1080, 150).is_none());
    }

    #[test]
    fn cursor_region_lookup_matches_chained_modifier_lines_and_zoom_helpers() {
        let region = |file: &str, line, bounds| PreviewRegion {
            file: file.into(),
            line,
            column: 1,
            bounds,
        };
        let regions = [
            region("page.ets", 10, [0., 0., 1080., 2340.]),
            region("page.ets", 14, [40., 200., 300., 60.]),
            region("other.ets", 15, [0., 0., 100., 100.]),
        ];
        let page = std::path::Path::new("page.ets");
        assert_eq!(
            find_region_for_cursor(&regions, Some(page), 14)
                .unwrap()
                .line,
            14
        );
        assert_eq!(
            find_region_for_cursor(&regions, Some(page), 16)
                .unwrap()
                .line,
            14
        );
        assert_eq!(
            find_region_for_cursor(&regions, Some(page), 12)
                .unwrap()
                .line,
            10
        );
        assert!(find_region_for_cursor(&regions, Some(page), 5).is_none());

        assert_eq!(effective_zoom_percent(0., 0.5), 50);
        assert_eq!(effective_zoom_percent(1.25, 0.5), 125);
        assert!(zoom_scale_for_wheel(1., 0.5, -10.) > 1.);
        assert!(zoom_scale_for_wheel(1., 0.5, 10.) < 1.);
        assert_eq!(zoom_scale_for_wheel(2., 0.5, -10.), 2.);
        assert_eq!(zoom_scale_for_wheel(0.02, 0.5, 10.), 0.02);
    }

    #[test]
    fn reconstructs_nested_preview_tree_from_flat_depth_nodes() {
        let flat = vec![
            PreviewNode {
                kind: "Column".to_owned(),
                label: "{ space: 12 }".to_owned(),
                depth: 0,
                props: vec![("width".to_owned(), "100%".to_owned())],
            },
            PreviewNode {
                kind: "Text".to_owned(),
                label: "Title".to_owned(),
                depth: 1,
                props: vec![("fontSize".to_owned(), "24".to_owned())],
            },
            PreviewNode {
                kind: "Row".to_owned(),
                label: String::new(),
                depth: 1,
                props: Vec::new(),
            },
            PreviewNode {
                kind: "Button".to_owned(),
                label: "Save".to_owned(),
                depth: 2,
                props: Vec::new(),
            },
            PreviewNode {
                kind: "Divider".to_owned(),
                label: String::new(),
                depth: 1,
                props: Vec::new(),
            },
        ];

        let tree = build_preview_tree(&flat);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].node.kind, "Column");
        assert_eq!(tree[0].children.len(), 3);
        assert_eq!(tree[0].children[0].node.kind, "Text");
        assert_eq!(tree[0].children[1].node.kind, "Row");
        assert_eq!(tree[0].children[1].children.len(), 1);
        assert_eq!(tree[0].children[1].children[0].node.kind, "Button");
        assert_eq!(tree[0].children[2].node.kind, "Divider");
    }

    #[test]
    fn parses_arkui_colors_and_object_properties() {
        assert!(parse_arkui_color("#0A59F7").is_some());
        assert!(parse_arkui_color("#80182431").is_some());
        assert!(parse_arkui_color("Color.Blue").is_some());
        assert_eq!(
            extract_object_prop("{ placeholder: 'Enter name' }", "placeholder").as_deref(),
            Some("Enter name")
        );
        assert_eq!(
            extract_progress_percent("{ value: 30, total: 60 }"),
            Some(50.0)
        );
        assert_eq!(
            extract_bool_prop("{ type: ToggleType.Switch, isOn: false }", "isOn"),
            Some(false)
        );
    }
}
