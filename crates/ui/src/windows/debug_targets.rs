//! Confirm deployment targets and open offline debugger inputs without touching live devices.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{labeled_checkbox, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, file_dialog::OpenDialog, prelude::*};
use open_deveco_core::{DeviceInfo, DeviceState};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Devices,
    Core,
}
#[derive(Clone, Default)]
struct Draft {
    mode: Option<Kind>,
    selected: BTreeSet<String>,
    dump: String,
    symbols: String,
    error: String,
}
fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn is_open() -> bool {
    draft().with(|d| d.mode.is_some())
}
fn close() {
    draft().set(Draft::default());
}
pub(crate) fn devices() {
    // Mount the picker only once the initial inventory is marked pending.
    // An empty cache must not erase saved choices before discovery returns.
    store::refresh_devices();
    draft().set(Draft {
        mode: Some(Kind::Devices),
        selected: store::run_targets().into_iter().collect(),
        ..Default::default()
    });
}
pub(crate) fn core() {
    if store::build_busy() || store::debug_active() {
        return;
    }
    draft().set(Draft {
        mode: Some(Kind::Core),
        ..Default::default()
    });
}
fn online_devices() -> Vec<DeviceInfo> {
    store::devices()
        .into_iter()
        .filter(|v| v.state == DeviceState::Online)
        .collect()
}
fn selected_devices(d: &Draft, online: &[DeviceInfo]) -> BTreeSet<String> {
    online
        .iter()
        .filter(|v| d.selected.contains(&v.id))
        .map(|v| v.id.clone())
        .collect()
}
fn core_paths(d: &Draft) -> (PathBuf, Option<PathBuf>) {
    let symbols = d.symbols.trim();
    (
        d.dump.trim().into(),
        (!symbols.is_empty()).then(|| symbols.into()),
    )
}
fn disabled() -> bool {
    draft().with(|d| match d.mode {
        Some(Kind::Core) => {
            d.dump.trim().is_empty() || store::debug_active() || store::build_busy()
        }
        Some(Kind::Devices) => {
            store::devices_refreshing()
                || !online_devices().iter().any(|v| d.selected.contains(&v.id))
        }
        None => true,
    })
}
fn accept() {
    if disabled() {
        return;
    }
    let d = draft().get_untracked();
    close();
    match d.mode {
        Some(Kind::Core) => {
            let (dump, symbols) = core_paths(&d);
            store::open_dump(dump, symbols)
        }
        Some(Kind::Devices) => store::set_run_targets(
            selected_devices(&d, &online_devices())
                .into_iter()
                .collect(),
        ),
        None => {}
    }
}
fn browse(folder: bool) {
    spawn(async move {
        let dialog = if folder {
            OpenDialog::folders()
        } else {
            OpenDialog::files()
        };
        let result = pick_paths(dialog).await;
        draft().update(|d| {
            if d.mode != Some(Kind::Core) {
                return;
            }
            match result {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.first() {
                        d.error.clear();
                        let value = path.to_string_lossy().into_owned();
                        if folder {
                            d.symbols = value
                        } else {
                            d.dump = value
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => d.error = e.to_string(),
            }
        })
    });
}
fn field(key: &'static str, folder: bool) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr(key)).w(px(128.)).text_size(px(13.)))
        .child(
            text_field()
                .flex_1()
                .min_w(px(0.))
                .test_id(key)
                .auto_focus(!folder)
                .value(move || {
                    draft().with(|d| {
                        if folder {
                            d.symbols.clone()
                        } else {
                            d.dump.clone()
                        }
                    })
                })
                .on_change(move |v: &str| {
                    draft().update(|d| {
                        d.error.clear();
                        if folder {
                            d.symbols = v.into()
                        } else {
                            d.dump = v.into()
                        }
                    })
                })
                .on_submit(|_: &str| accept()),
        )
        .child(secondary_button(tr("modals.browse"), move || {
            browse(folder)
        }))
}
fn targets() -> View {
    let online = computed(online_devices);
    effect(move || {
        if store::devices_refreshing() {
            return;
        }
        let inventory = online_devices();
        let selected = draft().with_untracked(|d| selected_devices(d, &inventory));
        if draft().with_untracked(|d| d.mode == Some(Kind::Devices) && d.selected != selected) {
            draft().update(|d| d.selected = selected);
        }
    });
    view()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .child(
                    view()
                        .w_full()
                        .p_2()
                        .flex_col()
                        .gap_2()
                        .child(dynamic(move || {
                            let mut items = vec![];
                            for v in online.get() {
                                let label = store::device_label(&v.name, &v.id);
                                let id = v.id;
                                let check = id.clone();
                                items.push(
                                    labeled_checkbox(
                                        move || label.clone(),
                                        move || draft().with(|d| d.selected.contains(&check)),
                                        move |on| {
                                            draft().update(|d| {
                                                if on {
                                                    d.selected.insert(id.clone());
                                                } else {
                                                    d.selected.remove(&id);
                                                }
                                            })
                                        },
                                    )
                                    .into_element(),
                                );
                            }
                            if items.is_empty() {
                                items.push(text(tr("status.no_device")).into_element());
                            }
                            items
                        })),
                ),
        )
        .child(
            secondary_button(tr("panels.refresh_devices"), store::refresh_devices)
                .test_id("debug.refresh-devices")
                .disabled(store::devices_refreshing),
        )
}
fn dialog(kind: Kind, title: &'static str) -> impl IntoElement {
    let core = kind == Kind::Core;
    tool_window(
        if core { "debug-core" } else { "debug-targets" },
        WindowKind::Dialog,
        if core { (640., 268.) } else { (510., 368.) },
        tr_string(title),
        move || draft().with(|d| d.mode == Some(kind)),
        |show| {
            if !show {
                close()
            }
        },
        move || {
            crate::modals::dismiss_on_escape(close);
            let form = if core {
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_col()
                    .gap_2()
                    .child(field("debugger.dump_file", false))
                    .child(field("debugger.symbols", true))
                    .child(when(
                        || draft().with(|d| !d.error.is_empty()),
                        || {
                            scroll()
                                .w_full()
                                .h(px(42.))
                                .flex_shrink(1.)
                                .min_h(px(0.))
                                .child(
                                    text(|| draft().with(|d| d.error.clone()))
                                        .test_id("debug.core-error")
                                        .w_full()
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive),
                                )
                        },
                    ))
            } else {
                targets()
            };
            view()
                .size_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(window_title_bar(
                    if core {
                        Lucide::Bug
                    } else {
                        Lucide::Smartphone
                    },
                    tr(title),
                    None,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .p_3()
                        .gap_2()
                        .flex_col()
                        .child(form)
                        .child(
                            view()
                                .w_full()
                                .flex_shrink_0()
                                .flex_row()
                                .gap_2()
                                .justify_end()
                                .child(secondary_button(tr("modals.cancel"), close))
                                .child(
                                    primary_button(tr("modals.ok"), accept)
                                        .test_id(if core {
                                            "debug.open-core"
                                        } else {
                                            "debug.select-devices"
                                        })
                                        .disabled(disabled),
                                ),
                        ),
                )
        },
    )
}
pub(crate) fn windows() -> impl IntoElement {
    view()
        .child(dialog(Kind::Core, "debugger.dump"))
        .child(dialog(Kind::Devices, "debugger.multiple"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use open_deveco_core::{AppServices, CoreResult, DeviceService};
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    struct Devices(AtomicUsize);
    impl DeviceService for Devices {
        fn name(&self) -> &'static str {
            "targets"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            let call = self.0.fetch_add(1, Ordering::Relaxed);
            Ok(["first", "second"]
                .into_iter()
                .map(|id| DeviceInfo {
                    id: id.into(),
                    name: id.into(),
                    is_emulator: false,
                    state: if id == "first" && call == 1 {
                        DeviceState::Offline
                    } else {
                        DeviceState::Online
                    },
                })
                .collect())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            panic!("Selecting devices must not deploy packages")
        }
    }
    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }
    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        view()
            .child(primary_button("Choose", || {
                store::set_run_targets(vec!["first".into(), "second".into()]);
                devices();
            }))
            .child(primary_button("Dump", || {
                core();
                draft().update(|d| d.error = "Long failure message\n".repeat(50));
            }))
            .child(text(|| {
                format!("Selected {}", store::run_targets().join(","))
            }))
            .child(windows())
    }
    #[test]
    fn device_refresh_prunes_offline_selections_even_after_reconnection() -> Result<(), String> {
        let mut services = app_services();
        let _restore = Restore(services.clone());
        services.device = Arc::new(Devices(AtomicUsize::new(0)));
        set_app_services(services);
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(800.), px(600.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Choose")?;
        app.press("Choose")?;
        app.wait_for("first")?;
        assert!(
            app.screen().enabled("id:debug.select-devices")?,
            "both targets should be preselected"
        );
        app.press("id:debug.refresh-devices")?;
        app.wait_for_gone("first", Duration::from_secs(1))?;
        assert!(app.screen().enabled("id:debug.select-devices")?);
        app.press("id:debug.refresh-devices")?;
        app.wait_for("first")?;
        app.press("id:debug.select-devices")?;
        app.wait_for_gone("id:debug.select-devices", Duration::from_secs(1))?;
        app.wait_for("Selected second")?;
        Ok(())
    }
    #[test]
    fn dump_paths_are_trimmed_and_long_errors_leave_footer_reachable() -> Result<(), String> {
        let mut d = Draft {
            dump: "  /tmp/my core \t".into(),
            symbols: "  ".into(),
            ..Default::default()
        };
        assert_eq!(core_paths(&d), (PathBuf::from("/tmp/my core"), None));
        d.symbols = " /tmp/symbols ".into();
        assert_eq!(core_paths(&d).1, Some(PathBuf::from("/tmp/symbols")));
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(800.), px(600.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Dump")?;
        app.press("Dump")?;
        app.wait_for("id:debug.open-core")?;
        app.wait_for("id:debug.core-error")?;
        assert!(!app.screen().layout("id:debug.open-core")?.unwrap().clipped);
        app.type_text("id:debugger.dump_file", "   ")?;
        assert!(!app.screen().enabled("id:debug.open-core")?);
        app.type_text("id:debugger.dump_file", "core")?;
        assert!(app.screen().enabled("id:debug.open-core")?);
        Ok(())
    }
}
