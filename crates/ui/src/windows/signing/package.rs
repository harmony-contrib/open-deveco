use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

#[derive(Clone, Default)]
pub(super) struct Transfer {
    progress: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
    interruptible: bool,
}
pub(super) fn cancel_upload() {
    let info = state().with_untracked(|s| {
        s.transfer.as_ref().map(|t| {
            t.cancel.store(true, Ordering::Release);
            t.interruptible
        })
    });
    if info == Some(false) {
        let msg = nsh_core::t!("signing.upload_non_interruptible");
        store::notices::post(store::notices::Level::Warning, msg.clone(), None);
        state().update(|s| {
            s.message = msg;
            s.failed = true;
        });
    }
}
pub(super) fn working_overlay() -> AnyElement {
    let interrupting = signal(false);
    let _poll = set_interval(std::time::Duration::from_millis(80), move || {
        let requested = state().with_untracked(|s| {
            s.transfer
                .as_ref()
                .is_some_and(|t| t.cancel.load(Ordering::Acquire))
        });
        if interrupting.get_untracked() != requested {
            interrupting.set(requested);
        }
    });
    let interruptible =
        state().with_untracked(|s| s.transfer.as_ref().is_some_and(|t| t.interruptible));
    crate::modals::dismiss_on_escape(move || {
        if interruptible {
            cancel_upload();
        } else {
            cancel_upload();
            close();
        }
    });
    modal_backdrop(
        tr("signing.working"),
        modal_shell(420.)
            .test_id("cloud.upload-overlay")
            .child(
                text(move || {
                    tr(if interruptible && interrupting.get() {
                        "signing.cancelling"
                    } else {
                        "signing.working"
                    })()
                })
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .text_color(|| theme().foreground),
            )
            .child(progress())
            .child(when(
                move || !interruptible,
                || {
                    text(tr("signing.upload_non_interruptible"))
                        .test_id("cloud.upload-non-interruptible")
                        .text_size(px(12.))
                        .text_color(crate::theme::warning)
                },
            ))
            .child(row().justify_end().child(if interruptible {
                secondary_button(
                    move || {
                        tr(if interrupting.get() {
                            "signing.cancelling"
                        } else {
                            "modals.cancel"
                        })()
                    },
                    cancel_upload,
                )
                .test_id("cloud.cancel-upload")
                .disabled(move || interrupting.get())
            } else {
                secondary_button(tr("modals.close"), move || {
                    cancel_upload();
                    close();
                })
                .test_id("cloud.close-upload")
            })),
    )
    .into_element()
}
fn progress() -> impl IntoElement {
    let percent = signal(0u8);
    let _poll = set_interval(std::time::Duration::from_millis(120), move || {
        let value = state().with_untracked(|s| {
            s.transfer
                .as_ref()
                .map_or(0, |t| t.progress.load(Ordering::Acquire))
        });
        if percent.get_untracked() != value {
            percent.set(value)
        }
    });
    when(
        || state().with(|s| s.transfer.is_some() && !s.failed),
        move || {
            text(move || format!("{}  {}%", tr("signing.upload")(), percent.get()))
                .text_size(px(12.))
                .text_color(|| theme().foreground)
        },
    )
}

fn package_path(s: &Session) -> PathBuf {
    open_deveco_core::path::expand_user_input_path(&s.field("signing.package"))
}
fn app_package(s: &Session) -> bool {
    package_path(s)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
}
fn verify() {
    let path = state().with_untracked(package_path);
    if busy() || path.as_os_str().is_empty() {
        return;
    }
    state().update(|s| {
        s.report = None;
        s.transfer = None
    });
    let selected = path.clone();
    run(
        move |p| p.verify(&path),
        move |report| {
            state().update(|s| {
                if selected == package_path(s) {
                    s.report = Some(report)
                }
            })
        },
    );
}

fn can_distribute() -> bool {
    let build = app_services().build;
    build.signing_provider().is_some()
        && (available() || build.cloud_runtime().and_then(|r| r.provider()).is_some())
}
fn disabled() -> bool {
    busy()
        || !can_distribute()
        || state().with(|s| {
            s.report.as_ref().is_none_or(|r| r.debug)
                || !app_package(s)
                || s.field("signing.team").trim().is_empty()
        })
}
fn disabled_reason() -> Option<&'static str> {
    if busy() {
        return None;
    }
    if !can_distribute() {
        return Some("signing.agc");
    }
    state().with(|s| {
        if s.field("signing.team").trim().is_empty() {
            Some("signing.hint_team")
        } else if !app_package(s) {
            Some("signing.hint_app_only")
        } else if s.report.is_none() {
            Some("signing.hint_verify_first")
        } else if s.report.as_ref().is_some_and(|r| r.debug) {
            Some("signing.debug_only")
        } else {
            None
        }
    })
}
fn upload() {
    if disabled() {
        return;
    }
    let (path, team, report) =
        state().with_untracked(|s| (package_path(s), s.field("signing.team"), s.report.clone()));
    let service = app_services().build;
    let changed = nsh_core::t!("failures.package_changed");
    let cancelled = nsh_core::t!("failures.upload_cancelled");
    let non_interruptible = nsh_core::t!("signing.upload_non_interruptible");
    let interruptible = service.cloud_runtime().and_then(|r| r.provider()).is_some();
    let transfer = Transfer {
        interruptible,
        ..Transfer::default()
    };
    state().update(|s| s.transfer = Some(transfer.clone()));
    run(
        move |p| {
            let current = p.verify(&path)?;
            if current.debug || Some(current) != report {
                return Err(open_deveco_core::CoreError::InvalidInput(changed));
            }
            if transfer.cancel.load(Ordering::Acquire) {
                return Err(open_deveco_core::CoreError::ProcessFailed(
                    if interruptible {
                        cancelled
                    } else {
                        non_interruptible
                    },
                ));
            }
            if let Some(provider) = service.cloud_runtime().and_then(|r| r.provider()) {
                provider.upload(&team, &path, &transfer.cancel, &mut |n| {
                    transfer.progress.store(n.min(99), Ordering::Release)
                })?;
                if transfer.cancel.load(Ordering::Acquire) {
                    return Err(open_deveco_core::CoreError::ProcessFailed(cancelled));
                }
            } else {
                p.remote()
                    .ok_or(open_deveco_core::CoreError::NotImplemented(
                        "AGC RemoteSigner",
                    ))?
                    .distribute(&team, &path)?;
                if transfer.cancel.load(Ordering::Acquire) {
                    return Err(open_deveco_core::CoreError::ProcessFailed(
                        non_interruptible,
                    ));
                }
            }
            transfer.progress.store(100, Ordering::Release);
            Ok(())
        },
        |()| note("signing.sent"),
    );
}

pub(super) fn body() -> AnyElement {
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .child(
                    view()
                        .w(px(168.))
                        .border_r_1()
                        .border_color(|| theme().border)
                        .p_3()
                        .gap_2()
                        .flex_col()
                        .child(label("signing.team"))
                        .child(input("signing.team", "", false)),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_col()
                        .child(
                            row()
                                .p_3()
                                .child(view().flex_1().child(input(
                                    "signing.package",
                                    "hap|hsp|app",
                                    false,
                                )))
                                .child(
                                    secondary_button(tr("signing.verify"), verify)
                                        .disabled(|| {
                                            busy()
                                                || state().with(|s| {
                                                    package_path(s).as_os_str().is_empty()
                                                })
                                        })
                                        .test_id("cloud.verify"),
                                ),
                        )
                        .child(
                            row()
                                .px_4()
                                .h(px(32.))
                                .justify_between()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .child(label("signing.filename"))
                                .child(label("signing.version")),
                        )
                        .child(dynamic(|| {
                            state().with(|s| {
                                if let Some(r) = &s.report {
                                    row()
                                        .p_4()
                                        .justify_between()
                                        .child(
                                            text(
                                                package_path(s)
                                                    .file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                                    .into_owned(),
                                            )
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_color(|| theme().foreground)
                                            .text_size(px(13.)),
                                        )
                                        .child(
                                            text(format!("V{} · {}", r.block_version, r.algorithm))
                                                .text_size(px(13.))
                                                .text_color(|| theme().foreground),
                                        )
                                        .into_element()
                                } else {
                                    view()
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .child(lucide_icon(Lucide::FileBox, 42., || {
                                            color(theme().muted_foreground)
                                        }))
                                        .child(label("signing.none"))
                                        .into_element()
                                }
                            })
                        })),
                )
                .child(
                    scroll()
                        .w(px(275.))
                        .flex_shrink_0()
                        .h_full()
                        .border_l_1()
                        .border_color(|| theme().border)
                        .child(
                            view()
                                .w_full()
                                .min_w(px(0.))
                                .p_4()
                                .flex_col()
                                .gap_4()
                                .child(
                                    primary_button(tr("signing.distribute"), upload)
                                        .test_id("cloud.upload")
                                        .disabled(disabled)
                                        .style_when(disabled, |s| s.opacity(0.45)),
                                )
                                .child(when(
                                    || disabled_reason().is_some(),
                                    || {
                                        text(|| {
                                            disabled_reason()
                                                .map(|key| tr(key)())
                                                .unwrap_or_default()
                                        })
                                        .test_id("cloud.disabled-reason")
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground)
                                    },
                                ))
                                .child(progress())
                                .child(label("signing.detail"))
                                .child(dynamic(|| {
                                    state().with(|s| s.report.clone()).map(|r| {
                                        view()
                                            .flex_col()
                                            .gap_2()
                                            .child(label(if r.debug {
                                                "signing.debug_only"
                                            } else {
                                                "signing.release"
                                            }))
                                            .child(certificate_details(r.certificate))
                                    })
                                })),
                        ),
                ),
        )
        .child(footer().child(status()).child(cancel()))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn PackageFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Upload Product", open_upload))
            .child(super::super::upload())
    }

    #[test]
    fn verification_waits_for_a_path_and_distribution_accepts_quoted_app_paths()
    -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(760.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PackageFixture>())
        })
        .unwrap();
        ui.wait_for("Upload Product")?;
        ui.press("Upload Product")?;
        ui.wait_for("id:signing.package")?;
        ui.wait_for("id:cloud.verify")?;
        assert_eq!(ui.screen().count("Configure a trusted AGC adapter in Build, Execution, Deployment to connect to AppGallery Connect.")?, 1);
        assert!(
            ui.screen()
                .accessibility(Some("id:cloud.verify"))?
                .unwrap()
                .disabled
        );
        let path = "  '~/Packages/Release.APP'  ";
        ui.type_text("id:signing.package", path)?;
        assert!(
            !ui.screen()
                .accessibility(Some("id:cloud.verify"))?
                .unwrap()
                .disabled
        );
        let mut s = Session::default();
        s.fields.insert("signing.package", path.into());
        assert_eq!(
            package_path(&s),
            open_deveco_core::path::expand_user_input_path("~/Packages/Release.APP")
        );
        assert!(app_package(&s));
        s.fields.insert("signing.package", "release.hap".into());
        assert!(!app_package(&s));
        Ok(())
    }

    #[component]
    fn InterruptibleFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let poll_flag = cancel_flag.clone();
        let start_flag = cancel_flag.clone();
        let observed = signal(String::from("cancel=false"));
        let _poll = set_interval(std::time::Duration::from_millis(50), move || {
            let next = format!("cancel={}", poll_flag.load(Ordering::Acquire));
            if observed.get_untracked() != next {
                observed.set(next);
            }
        });
        let start = move || {
            start_flag.store(false, Ordering::Release);
            let flag = start_flag.clone();
            state().update(|s| {
                s.busy = true;
                s.failed = false;
                s.transfer = Some(Transfer {
                    progress: Arc::new(AtomicU8::new(42)),
                    cancel: flag,
                    interruptible: true,
                });
            });
            open_upload();
        };
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Start Interruptible", start))
            .child(text(move || SharedString::from(observed.get())))
            .child(super::super::upload())
    }

    #[component]
    fn NonInterruptibleFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let poll_flag = cancel_flag.clone();
        let start_flag = cancel_flag.clone();
        let observed = signal(String::from("cancel=false"));
        let _poll = set_interval(std::time::Duration::from_millis(50), move || {
            let next = format!("cancel={}", poll_flag.load(Ordering::Acquire));
            if observed.get_untracked() != next {
                observed.set(next);
            }
        });
        let start = move || {
            start_flag.store(false, Ordering::Release);
            let flag = start_flag.clone();
            state().update(|s| {
                s.busy = true;
                s.failed = false;
                s.transfer = Some(Transfer {
                    progress: Arc::new(AtomicU8::new(10)),
                    cancel: flag,
                    interruptible: false,
                });
            });
            open_upload();
        };
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Start Non-Interruptible", start))
            .child(text(move || SharedString::from(observed.get())))
            .child(super::super::upload())
    }

    #[test]
    fn interruptible_upload_overlay_cancels_above_backdrop() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(760.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<InterruptibleFixture>())
        })
        .unwrap();
        ui.wait_for("Start Interruptible")?;
        ui.press("Start Interruptible")?;
        ui.wait_for("id:cloud.upload-overlay")?;
        ui.wait_for("id:cloud.cancel-upload")?;
        ui.wait_for("Upload Product  42%")?;
        assert!(ui.screen().enabled("id:cloud.cancel-upload")?);
        ui.press("id:cloud.cancel-upload")?;
        ui.wait_for("Cancelling…")?;
        ui.wait_for("cancel=true")?;
        assert!(!ui.screen().matches("sent to AppGallery Connect")?);
        Ok(())
    }

    #[test]
    fn non_interruptible_upload_discloses_closing_does_not_retract() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1120.), px(760.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NonInterruptibleFixture>())
        })
        .unwrap();
        ui.wait_for("Start Non-Interruptible")?;
        ui.press("Start Non-Interruptible")?;
        ui.wait_for("id:cloud.upload-non-interruptible")?;
        ui.wait_for("id:cloud.close-upload")?;
        ui.press("id:cloud.close-upload")?;
        ui.wait_for_gone("id:cloud.upload-overlay", std::time::Duration::from_secs(1))?;
        ui.wait_for("cancel=true")?;
        assert!(!ui.screen().matches("sent to AppGallery Connect")?);
        Ok(())
    }
}
