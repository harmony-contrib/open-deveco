//! IDE diagnostics. The device profiler has a separate target and lifecycle.
use super::SERVICE;
use crate::{
    controls::{primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    plugins, projects,
    windows::tool_window,
};
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::MemorySnapshot;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default, Clone)]
enum Step {
    #[default]
    Closed,
    Unsupported,
    Confirm(&'static dyn MemorySnapshot),
    Running(Arc<AtomicBool>),
    Saved(PathBuf),
    Failed(String),
}

fn state() -> Signal<Step> {
    projects::local()
}

pub(super) fn is_open() -> bool {
    state().with(|s| !matches!(s, Step::Closed))
}

pub(crate) fn show_snapshot() {
    if !is_open() {
        let host = SERVICE.get().and_then(|s| s.memory_snapshot());
        state().set(host.map_or(Step::Unsupported, Step::Confirm));
    }
}

fn close() {
    if let Step::Running(cancel) = state().get_untracked() {
        cancel.store(true, Ordering::Release);
    }
    state().set(Step::Closed);
}

fn capture() {
    let dialog = state();
    let Step::Confirm(host) = dialog.get_untracked() else {
        return;
    };
    let cancel = Arc::new(AtomicBool::new(false));
    dialog.set(Step::Running(cancel.clone()));
    let worker = cancel.clone();
    plugins::background_task(
        move |_| host.capture(&worker).map_err(|e| e.to_string()),
        move |result| {
            // A native close can be followed by another request in this window.
            if !matches!(dialog.get_untracked(), Step::Running(current) if Arc::ptr_eq(&current, &cancel))
            {
                return;
            }
            dialog.set(match result {
                Ok(Some(path)) => Step::Saved(path),
                Ok(None) => Step::Closed,
                Err(error) => Step::Failed(error),
            });
        },
    );
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    dialog_surface(Lucide::Activity, "maintenance.snapshot").child(dynamic(|| {
        let step = state().get();
        let message = match &step {
            Step::Closed => return view(),
            Step::Unsupported => nsh_core::t!("maintenance.snapshot_unsupported"),
            Step::Confirm(_) => nsh_core::t!("maintenance.snapshot_warning"),
            Step::Running(_) => nsh_core::t!("maintenance.snapshot_progress"),
            Step::Saved(path) => format!(
                "{}\n\n{}",
                nsh_core::t!("maintenance.snapshot_saved"),
                path.display()
            ),
            Step::Failed(error) => {
                format!("{}\n\n{error}", nsh_core::t!("maintenance.snapshot_failed"))
            }
        };
        let focus = element_ref();
        nsh_core::element::after_render(move || focus.focus());
        let label = if matches!(step, Step::Confirm(_) | Step::Running(_)) {
            "modals.cancel"
        } else {
            "modals.close"
        };
        let mut footer = dialog_footer().child(
            secondary_button(tr(label), close)
                .element_ref(&focus)
                .min_w(px(80.)),
        );
        match step {
            Step::Confirm(_) => {
                footer = footer.child(
                    primary_button(tr("maintenance.snapshot_capture"), capture)
                        .test_id("snapshot.capture")
                        .min_w(px(80.)),
                );
            }
            Step::Saved(path) => {
                footer = footer.child(primary_button(tr("maintenance.snapshot_show"), move || {
                    drop(nsh_core::element::reveal_path(&path));
                }));
            }
            _ => {}
        }
        view()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex_col()
            .child(
                scroll().w_full().min_h(px(0.)).flex_1().child(
                    view()
                        .w_full()
                        .p_5()
                        .child(text(message).w_full().text_size(px(13.))),
                ),
            )
            .child(footer)
    }))
}

pub(crate) fn snapshot_window() -> impl IntoElement {
    tool_window(
        "ide-memory-snapshot",
        WindowKind::Dialog,
        (480., 218.),
        tr_string("maintenance.snapshot"),
        is_open,
        |open| {
            if !open {
                close();
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{CoreError, CoreResult};
    use std::{sync::atomic::AtomicUsize, time::Duration};

    struct Host(AtomicUsize);
    static HOST: Host = Host(AtomicUsize::new(0));
    impl MemorySnapshot for Host {
        fn capture(&self, _: &AtomicBool) -> CoreResult<Option<PathBuf>> {
            match self.0.fetch_add(1, Ordering::Relaxed) {
                0 => Ok(Some(PathBuf::from("sample.memgraph"))),
                _ => Err(CoreError::ProcessFailed("Disk full".into())),
            }
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Host", || {
                state().set(Step::Confirm(&HOST))
            }))
            .child(secondary_button(
                "Unsupported",
                crate::workbench::action("maintenance.snapshot").run,
            ))
            .child(snapshot_window())
    }

    #[test]
    fn capture_requires_explicit_consent_and_reports_local_outcomes() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Unsupported")?;
        ui.press("Unsupported")?;
        ui.wait_for("text:/requires .*leaks/")?;
        assert_eq!(ui.screen().count("id:snapshot.capture")?, 0);
        ui.press_key("escape")?;
        ui.wait_for_gone("text:/requires .*leaks/", Duration::from_secs(1))?;
        for action in ["escape", "enter", "native", "Cancel"] {
            ui.press("Host")?;
            ui.wait_for("text:/sensitive information/")?;
            match action {
                "native" => ui.press_window_close("ide-memory-snapshot-8")?,
                "Cancel" => ui.press(action)?,
                _ => ui.press_key(action)?,
            }
            ui.wait_for_gone("id:snapshot.capture", Duration::from_secs(1))?;
        }
        assert_eq!(HOST.0.load(Ordering::Relaxed), 0);
        ui.press("Host")?;
        ui.wait_for("id:snapshot.capture")?;
        ui.press_key("tab")?;
        ui.press_key("enter")?;
        ui.wait_for("Show in Finder")?;
        ui.wait_for("text:/sample.memgraph/")?;
        ui.press("Close")?;
        ui.wait_for_gone("Show in Finder", Duration::from_secs(1))?;
        ui.press("Host")?;
        ui.wait_for("id:snapshot.capture")?;
        ui.press("id:snapshot.capture")?;
        ui.wait_for("text:/Disk full/")?;
        assert_eq!(HOST.0.load(Ordering::Relaxed), 2);
        assert_eq!(ui.screen().count("Show in Finder")?, 0);
        Ok(())
    }
}
