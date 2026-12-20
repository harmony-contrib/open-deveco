use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

#[derive(Clone, Default)]
pub(super) struct Transfer {
    progress: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}
pub(super) fn cancel_upload() {
    state().with_untracked(|s| {
        if let Some(t) = &s.transfer {
            t.cancel.store(true, Ordering::Release)
        }
    });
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

fn verify() {
    state().update(|s| {
        s.report = None;
        s.transfer = None
    });
    let path = PathBuf::from(state().with_untracked(|s| s.field("signing.package")));
    let selected = path.clone();
    run(
        move |p| p.verify(&path),
        move |report| {
            state().update(|s| {
                if selected.as_os_str() == std::ffi::OsStr::new(&s.field("signing.package")) {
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
                || !s.field("signing.package").ends_with(".app")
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
        } else if !s.field("signing.package").ends_with(".app") {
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
    let (path, team, report) = state().with_untracked(|s| {
        (
            PathBuf::from(s.field("signing.package")),
            s.field("signing.team"),
            s.report.clone(),
        )
    });
    let service = app_services().build;
    let changed = nsh_core::t!("failures.package_changed");
    let cancelled = nsh_core::t!("failures.upload_cancelled");
    let transfer = Transfer::default();
    state().update(|s| s.transfer = Some(transfer.clone()));
    run(
        move |p| {
            let current = p.verify(&path)?;
            if current.debug || Some(current) != report {
                return Err(open_deveco_core::CoreError::InvalidInput(changed));
            }
            if transfer.cancel.load(Ordering::Acquire) {
                return Err(open_deveco_core::CoreError::ProcessFailed(cancelled));
            }
            if let Some(provider) = service.cloud_runtime().and_then(|r| r.provider()) {
                provider.upload(&team, &path, &transfer.cancel, &mut |n| {
                    transfer.progress.store(n.min(99), Ordering::Release)
                })?;
            } else {
                p.remote()
                    .ok_or(open_deveco_core::CoreError::NotImplemented(
                        "AGC RemoteSigner",
                    ))?
                    .distribute(&team, &path)?;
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
                        .child(input("signing.team", "", false))
                        .child(when(
                            || !store::cloud::configured() && !available(),
                            || label("cloud.setup"),
                        )),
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
                                        .disabled(busy)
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
                                                PathBuf::from(s.field("signing.package"))
                                                    .file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                                    .into_owned(),
                                            )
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
                    view()
                        .w(px(275.))
                        .flex_shrink_0()
                        .p_4()
                        .flex_col()
                        .gap_4()
                        .border_l_1()
                        .border_color(|| theme().border)
                        .child(
                            primary_button(tr("signing.distribute"), upload)
                                .test_id("cloud.upload")
                                .disabled(disabled)
                                .style_when(disabled, |s| s.opacity(0.45)),
                        )
                        .child(when(
                            || disabled_reason().is_some(),
                            || {
                                text(|| disabled_reason().map(|key| tr(key)()).unwrap_or_default())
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
                        }))
                        .child(when(|| !can_distribute(), || label("signing.agc"))),
                ),
        )
        .child(footer().child(status()).child(cancel()))
        .into_element()
}
