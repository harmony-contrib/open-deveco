use super::*;

fn verify() {
    state().update(|s| s.report = None);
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

fn disabled() -> bool {
    !available()
        || state().with(|s| {
            s.report.as_ref().is_none_or(|r| r.debug)
                || !s.field("signing.package").ends_with(".app")
                || s.field("signing.team").trim().is_empty()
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
    run(
        move |p| {
            let current = p.verify(&path)?;
            if current.debug || Some(current) != report {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "APP changed".into(),
                ));
            }
            p.remote()
                .ok_or(open_deveco_core::CoreError::NotImplemented(
                    "AGC RemoteSigner",
                ))?
                .distribute(&team, &path)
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
                                .child(secondary_button(tr("signing.verify"), verify)),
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
                                .disabled(disabled)
                                .style_when(disabled, |s| s.opacity(0.45)),
                        )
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
                        .child(when(|| !available(), || label("signing.agc"))),
                ),
        )
        .child(footer().child(status()).child(cancel()))
        .into_element()
}
