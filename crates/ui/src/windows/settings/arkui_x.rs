//! ArkUI-X has its own SDK location. Only Apply or OK persists the draft.
use super::*;
use store::arkui_x as cross;

type Getter = fn() -> String;
type Setter = fn(String);
fn tool(
    edit: Option<Signal<bool>>,
    key: &'static str,
    kind: PathPickerKind,
    get: Getter,
    set: Setter,
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(
            text(tr(key))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(
            view()
                .w_full()
                .items_center()
                .gap_2()
                .flex_row()
                .child(
                    text_field()
                        .test_id(key)
                        .placeholder(tr_string(key))
                        .flex_1()
                        .min_w(px(0.))
                        .style_when(
                            move || field_invalid(key, &get()),
                            |s| s.border_color(|| theme().destructive),
                        )
                        .hover(move |s| {
                            s.border_color(move || {
                                if field_invalid(key, &get()) {
                                    theme().destructive
                                } else {
                                    theme().ring.opacity(0.65)
                                }
                            })
                        })
                        .focus(move |s| {
                            s.border_color(move || {
                                if field_invalid(key, &get()) {
                                    theme().destructive
                                } else {
                                    theme().ring
                                }
                            })
                        })
                        .value(get)
                        .on_change(move |v: &str| set(v.to_owned())),
                )
                .child(
                    secondary_button(
                        tr(if key == "cross.location" {
                            "cross.edit"
                        } else {
                            "interaction.browse_label"
                        }),
                        move || {
                            if let Some(show) = edit {
                                show.set(true)
                            } else {
                                open_field_picker(kind, nsh_core::t!(key), get(), set)
                            }
                        },
                    )
                    .accessibility_label(move || -> SharedString {
                        format!(
                            "{} · {}",
                            nsh_core::t!(key),
                            nsh_core::t!(if edit.is_some() {
                                "cross.edit"
                            } else {
                                "interaction.browse_label"
                            })
                        )
                        .into()
                    }),
                ),
        )
}

fn field_invalid(key: &'static str, value: &str) -> bool {
    if value.trim().is_empty() || cross::probing() {
        return false;
    }
    if !cross::failure().is_empty() {
        return key == "cross.location";
    }
    let Some(h) = cross::health() else {
        return false;
    };
    match key {
        "cross.location" => !h.sdk,
        "cross.ace" => !h.ace,
        "cross.android_sdk" => !h.android_sdk,
        "cross.adb" => !h.adb,
        "cross.xcode" => !h.xcode,
        _ => false,
    }
}

macro_rules! path_field {
    ($key:literal,$kind:ident,$field:ident) => {
        tool(
            None,
            $key,
            PathPickerKind::$kind,
            || cross::draft().$field.unwrap_or_default(),
            |value| cross::edit(|t| t.$field = (!value.is_empty()).then_some(value)),
        )
    };
}

fn version_row(columns: [String; 4], header: bool) -> impl IntoElement {
    view()
        .w_full()
        .min_h(px(28.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .bg(move || {
            if header {
                theme().muted
            } else {
                theme().background
            }
        })
        .children(columns.map(|v| {
            text(v)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .into_element()
        }))
}

pub(super) fn content(setup: Signal<bool>) -> impl IntoElement {
    cross::probe_tools(cross::draft());
    let status = computed(cross::health);
    let sdk = computed(cross::sdk_health);
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(tool(
            Some(setup),
            "cross.location",
            PathPickerKind::Folder,
            || cross::draft().sdk_path.unwrap_or_default(),
            |value| cross::edit(|d| d.sdk_path = (!value.is_empty()).then_some(value)),
        ))
        .child(when(
            move || !cross::probing() && !sdk.with(|v| v.as_ref().is_some_and(|s| s.sdk)),
            || {
                text(tr("cross.specify"))
                    .text_size(px(13.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            text(tr("cross.about"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .border_1()
                .border_color(|| theme().border)
                .child(version_row(
                    ["cross.name", "cross.version", "cross.stage", "cross.status"]
                        .map(|key| nsh_core::t!(key)),
                    true,
                ))
                .child(dynamic(move || {
                    let mut rows = Vec::new();
                    if let Some(health) = sdk.get() {
                        for version in health.versions {
                            rows.push(
                                version_row(
                                    [
                                        version.name,
                                        version.version,
                                        version.stage,
                                        nsh_core::t!("cross.installed"),
                                    ],
                                    false,
                                )
                                .into_element(),
                            )
                        }
                    }
                    if rows.is_empty() {
                        rows.push(
                            text(tr(if cross::probing() {
                                "cross.checking"
                            } else {
                                "cross.no_versions"
                            }))
                            .p_2()
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground)
                            .into_element(),
                        )
                    }
                    rows
                })),
        )
        .child(path_field!("cross.ace", File, ace_path))
        .child(path_field!("cross.android_sdk", Folder, android_sdk_path))
        .child(path_field!("cross.adb", File, adb_path))
        .child(when(
            || cfg!(target_os = "macos"),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_3()
                    .child(path_field!("cross.xcode", Folder, xcode_path))
                    .child(path_field!("cross.xcrun", File, xcrun_path))
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    secondary_button(tr("cross.detect"), || cross::probe_tools(cross::draft()))
                        .disabled(cross::probing)
                        .style_when(cross::probing, |s| s.opacity(0.48))
                        .tooltip(crate::controls::hint_tooltip(tr("cross.detect")))
                        .test_id("arkui-probe"),
                )
                .child(
                    secondary_button(tr("cross.use_paths"), move || {
                        if let Some(result) = status.get_untracked() {
                            cross::edit(|draft| *draft = result.tools);
                            cross::probe_tools(cross::draft());
                        }
                    })
                    .test_id("arkui-use-paths")
                    .disabled(move || cross::probing() || status.with(Option::is_none))
                    .style_when(
                        move || cross::probing() || status.with(Option::is_none),
                        |s| s.opacity(0.48),
                    )
                    .tooltip(crate::controls::hint_tooltip(tr("cross.use_paths"))),
                ),
        )
        .child(
            text(move || {
                if cross::probing() {
                    return nsh_core::t!("cross.checking");
                }
                if let Some(h) = status.get() {
                    let mut checks = vec![
                        ("cross.title", h.sdk),
                        ("cross.ace", h.ace),
                        ("cross.android_sdk", h.android_sdk),
                        ("cross.adb", h.adb),
                    ];
                    if cfg!(target_os = "macos") {
                        checks.extend([("cross.xcode", h.xcode), ("cross.simctl", h.simctl)]);
                    }
                    let mut lines = checks
                        .into_iter()
                        .map(|(key, ok)| {
                            format!(
                                "{} · {}",
                                nsh_core::t!(key),
                                nsh_core::t!(if ok { "cross.ready" } else { "cross.missing" })
                            )
                        })
                        .collect::<Vec<_>>();
                    lines.extend(h.details);
                    lines.join("\n")
                } else {
                    cross::failure()
                }
            })
            .test_id("arkui-probe-status")
            .text_size(px(13.))
            .text_color(move || {
                if !cross::probing() && status.with(Option::is_none) && !cross::failure().is_empty()
                {
                    theme().destructive
                } else if cross::probing() {
                    theme().muted_foreground
                } else {
                    theme().foreground
                }
            }),
        )
}

pub(super) fn setup(open: Signal<bool>) -> impl IntoElement {
    let path = signal(cross::draft().sdk_path.unwrap_or_default());
    let review = signal(false);
    let candidate = move || {
        let mut settings = cross::draft();
        settings.sdk_path = Some(path.get().trim().to_owned());
        settings
    };
    let health = computed(move || cross::health_for(&candidate()));
    let close = move || {
        open.set(false);
        cross::probe_tools(cross::draft());
    };
    crate::controls::modal_backdrop(
        tr("cross.setup"),
        crate::controls::modal_shell(610.)
            .test_id("cross.setup")
            .child(
                text(tr("cross.setup"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.)),
            )
            .child(
                view()
                    .flex_row()
                    .w_full()
                    .min_h(px(154.))
                    .gap_3()
                    .child(
                        view()
                            .flex_col()
                            .gap_3()
                            .p_2()
                            .rounded(px(5.))
                            .bg(|| theme().sidebar)
                            .w(px(146.))
                            .children([(false, "cross.location"), (true, "cross.review")].map(
                                |(step, key)| {
                                    text(tr(key))
                                        .text_size(px(13.))
                                        .text_color(move || {
                                            if step == review.get() {
                                                theme().primary
                                            } else {
                                                theme().muted_foreground
                                            }
                                        })
                                        .into_element()
                                },
                            )),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .flex_col()
                            .gap_3()
                            .child(when(
                                move || !review.get(),
                                move || {
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_2()
                                        .child(text(tr("cross.specify")).text_size(px(13.)))
                                        .child(
                                            text_field()
                                                .test_id("cross.setup.path")
                                                .auto_focus(true)
                                                .w_full()
                                                .hover(|s| {
                                                    s.border_color(|| theme().ring.opacity(0.65))
                                                })
                                                .value(move || path.get())
                                                .on_change(move |v: &str| path.set(v.into())),
                                        )
                                        .child(secondary_button(
                                            tr("interaction.browse_label"),
                                            move || {
                                                open_field_picker(
                                                    PathPickerKind::Folder,
                                                    nsh_core::t!("cross.location"),
                                                    path.get_untracked(),
                                                    move |v| path.set(v),
                                                )
                                            },
                                        ))
                                },
                            ))
                            .child(when(
                                move || review.get(),
                                move || {
                                    view()
                                        .w_full()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            text(move || path.get()).truncate().text_size(px(13.)),
                                        )
                                        .child(
                                            text(move || {
                                                if cross::probing() {
                                                    return nsh_core::t!("cross.checking");
                                                }
                                                let Some(h) = health.get() else {
                                                    return cross::failure();
                                                };
                                                let status = if h.sdk {
                                                    nsh_core::t!("cross.ready")
                                                } else {
                                                    nsh_core::t!("cross.missing")
                                                };
                                                let versions = h
                                                    .versions
                                                    .iter()
                                                    .map(|v| format!("{} {}", v.name, v.version))
                                                    .collect::<Vec<_>>();
                                                format!(
                                                    "{} · {status}\n{}",
                                                    nsh_core::t!("cross.title"),
                                                    versions.join(", ")
                                                )
                                            })
                                            .text_size(px(13.)),
                                        )
                                },
                            )),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(tr("modals.cancel"), close).test_id("cross.setup.cancel"),
                    )
                    .child(when(
                        move || review.get(),
                        move || secondary_button(tr("modals.previous"), move || review.set(false)),
                    ))
                    .child(when(
                        move || !review.get(),
                        move || {
                            primary_button(tr("modals.next"), move || {
                                review.set(true);
                                cross::probe_tools(candidate())
                            })
                            .test_id("cross.setup.next")
                            .disabled(move || path.get().trim().is_empty())
                            .style_when(move || path.get().trim().is_empty(), |s| s.opacity(0.48))
                        },
                    ))
                    .child(when(
                        move || review.get(),
                        move || {
                            primary_button(tr("wizard.finish"), move || {
                                if health.get_untracked().is_some_and(|h| h.sdk) {
                                    cross::edit(|t| t.sdk_path = candidate().sdk_path);
                                    open.set(false);
                                }
                            })
                            .test_id("cross.setup.finish")
                            .disabled(move || !health.get().is_some_and(|h| h.sdk))
                            .style_when(
                                move || !health.get().is_some_and(|h| h.sdk),
                                |s| s.opacity(0.48),
                            )
                        },
                    )),
            ),
    )
}
