//! SDK settings share the toolchain draft. Only explicit setup approval
//! runs an install, and bundled HarmonyOS SDKs remain read-only.
mod setup;

use super::*;
use crate::controls::{button, option_checkbox, state_checkbox, tab_item};
use open_deveco_core::{
    SdkComponentKind as Kind, SdkInstalledVersion as Installed, SdkPackageInfo as Package,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq)]
enum Dialog {
    Archive,
    Review(store::SdkPlan),
    Remove(Installed),
}

#[derive(Clone, Copy)]
struct Screen {
    harmony: Signal<bool>,
    tools: Signal<bool>,
    details: Signal<bool>,
    collapsed: Signal<BTreeSet<(bool, String)>>,
    dialog: Signal<Option<Dialog>>,
}

pub(super) fn sdk_manager(query: Signal<String>) -> impl IntoElement {
    let screen = Screen {
        harmony: signal(false),
        tools: signal(false),
        details: signal(true),
        collapsed: signal(BTreeSet::new()),
        dialog: signal(None),
    };
    if crate::companion::supported() {
        return view().w_full().flex_col().p_3().child(
            text(tr("companion.desktop"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        );
    }
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(tab_item(
                    "OpenHarmony SDK",
                    move || !screen.harmony.get(),
                    move || screen.harmony.set(false),
                ))
                .child(tab_item(
                    "HarmonyOS SDK",
                    move || screen.harmony.get(),
                    move || screen.harmony.set(true),
                )),
        )
        .child(
            when(
                move || screen.harmony.get(),
                move || {
                    view()
                        .w_full()
                        .flex_col()
                        .gap_2()
                        .child(
                            text(tr("settings.sdk_harmony_hint"))
                                .text_size(px(13.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(installed_group(screen))
                },
            )
            .otherwise(move || {
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_3()
                    .child(sdk_source_group(query, screen))
                    .child(when(
                        || store::sdk_busy() || store::sdk_message().is_some(),
                        sdk_progress_banner,
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(tab_item(
                                tr("settings.sdk_platforms"),
                                move || !screen.tools.get(),
                                move || screen.tools.set(false),
                            ))
                            .child(tab_item(
                                tr("settings.sdk_tools"),
                                move || screen.tools.get(),
                                move || screen.tools.set(true),
                            ))
                            .child(option_checkbox(
                                "settings.sdk_details",
                                move || screen.details.get(),
                                move |v| screen.details.set(v),
                            )),
                    )
                    .child(installed_group(screen))
                    .child(package_group(screen))
                    .child(
                        text(tr("settings.sdk_manager_desc"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
            }),
        )
        .child(dynamic(move || {
            screen
                .dialog
                .get()
                .map(|dialog| setup::dialog(screen, dialog))
        }))
}

fn location() -> View {
    let editing = signal(false);
    let label = || {
        let root = store::sdk_root();
        if root.as_os_str() == "." {
            tr("settings.not_configured")()
        } else {
            root.display().to_string().into()
        }
    };
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr("settings.sdk_root")).text_size(px(12.)))
        .child(
            when(
                move || editing.get(),
                move || {
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            text_field()
                                .test_id("sdk-location-input")
                                .auto_focus(true)
                                .flex_1()
                                .min_w(px(0.))
                                .disabled(store::sdk_busy)
                                .value(move || {
                                    if store::sdk_root().as_os_str() == "." {
                                        String::new()
                                    } else {
                                        store::sdk_root().display().to_string()
                                    }
                                })
                                .placeholder(tr_string("settings.sdk_placeholder"))
                                .on_submit(move |_: &str| editing.set(false))
                                .on_change(|raw: &str| store::set_draft_sdk_path(raw.to_owned())),
                        )
                        .child(
                            icon_button(
                                Lucide::FolderOpen,
                                tr("modals.browse"),
                                || false,
                                || {
                                    open_field_picker(
                                        PathPickerKind::Folder,
                                        nsh_core::t!("settings.sdk_root"),
                                        store::sdk_root().display().to_string(),
                                        store::set_draft_sdk_path,
                                    )
                                },
                            )
                            .disabled(store::sdk_busy),
                        )
                        .child(
                            icon_button(
                                Lucide::Check,
                                tr("modals.ok"),
                                || false,
                                move || editing.set(false),
                            )
                            .test_id("sdk-location-done"),
                        )
                },
            )
            .otherwise(move || {
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(
                        text(label)
                            .test_id("sdk-location")
                            .text_size(px(13.))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .tooltip(hint_tooltip(label)),
                    )
                    .child(
                        button()
                            .test_id("sdk-location-edit")
                            .disabled(store::sdk_busy)
                            .on_press(move || editing.set(true))
                            .child(
                                text(tr("cross.edit"))
                                    .text_size(px(13.))
                                    .text_color(crate::theme::success),
                            ),
                    )
            }),
        )
}

fn sdk_source_group(query: Signal<String>, screen: Screen) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_3p5()
        .flex_col()
        .gap_3()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .child(section_header(
            tr("settings.sdk_source_title"),
            None::<AnyElement>,
        ))
        .child(options::highlight(query, "settings.sdk_root", location()))
        .child(options::highlight(
            query,
            "settings.sdk_mirror",
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(
                    text(tr("settings.sdk_mirror"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text_field()
                        .test_id("sdk-mirror-input")
                        .disabled(store::sdk_busy)
                        .w_full()
                        .value(store::sdk_mirror_url)
                        .on_change(move |val: &str| store::set_sdk_mirror_url(val.to_owned()))
                        .placeholder(tr_string("settings.sdk_mirror_placeholder")),
                ),
        ))
        .child(options::highlight(
            query,
            "settings.sdk_proxy",
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_1p5()
                .child(
                    text(tr("settings.sdk_proxy"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text_field()
                        .test_id("sdk-proxy-input")
                        .disabled(store::sdk_busy)
                        .w_full()
                        .value(store::sdk_proxy_url)
                        .on_change(move |val: &str| store::set_sdk_proxy_url(val.to_owned()))
                        .placeholder(tr_string("settings.sdk_proxy_placeholder")),
                ),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    secondary_icon_button(
                        Lucide::RefreshCw,
                        tr("settings.sdk_refresh_installed"),
                        store::rescan_sdk_installed,
                    )
                    .disabled(store::sdk_busy),
                )
                .child(
                    secondary_icon_button(
                        Lucide::CloudDownload,
                        tr("settings.sdk_fetch"),
                        store::fetch_sdk_packages,
                    )
                    .disabled(store::sdk_busy),
                )
                .child(
                    secondary_icon_button(
                        Lucide::FolderOpen,
                        tr("settings.sdk_offline"),
                        move || screen.dialog.set(Some(Dialog::Archive)),
                    )
                    .test_id("sdk-offline")
                    .disabled(|| store::sdk_busy() || !store::sdk_root_ready()),
                ),
        )
        .child(
            text(tr("settings.sdk_import_hint"))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(when(
            || !store::sdk_root_ready(),
            || {
                text(tr("settings.sdk_location_required"))
                    .text_color(|| theme().muted_foreground)
                    .text_size(px(12.))
            },
        ))
}

fn sdk_size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.;
    for unit in ["KB", "MB", "GB"] {
        if value < 1000. {
            return format!("{value:.1} {unit}");
        }
        value /= 1000.;
    }
    format!("{value:.1} TB")
}

fn sdk_progress_label() -> SharedString {
    use open_deveco_core::SdkDownloadStage as Stage;
    if store::sdk_cancelling() {
        return tr("modals.sdk_cancelling")();
    }
    let Some(progress) = store::sdk_progress() else {
        return if store::sdk_installing() {
            tr("modals.sdk_busy")()
        } else {
            tr("settings.sdk_fetching")()
        };
    };
    let stage = tr(match progress.stage {
        Stage::Queued => "settings.sdk_stage_queued",
        Stage::Downloading => "settings.sdk_stage_downloading",
        Stage::Verifying => "settings.sdk_stage_verifying",
        Stage::Extracting => "settings.sdk_stage_extracting",
        Stage::Completed => "settings.sdk_stage_completed",
        Stage::Failed => "settings.sdk_stage_failed",
        Stage::Cancelled => "settings.sdk_stage_cancelled",
    })();
    let mut size = sdk_size(progress.downloaded_bytes);
    if progress.total_bytes > 0 {
        size.push_str(" / ");
        size.push_str(&sdk_size(progress.total_bytes));
    }
    format!("{} · {stage} · {size}", progress.package_name).into()
}

fn is_active_api(api: &str) -> bool {
    store::sdk_active_version().is_some_and(|v| v.eq_ignore_ascii_case(api))
}

fn sdk_progress_banner() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(when(
            || store::sdk_message().is_some(),
            || {
                let is_error = || store::sdk_message().is_some_and(|(_, error)| error);
                let tone = move || {
                    if is_error() {
                        theme().destructive
                    } else {
                        crate::theme::success()
                    }
                };
                view()
                    .test_id("sdk-message-banner")
                    .w_full()
                    .min_w(px(0.))
                    .px_2p5()
                    .py_1p5()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .rounded(move || theme().radius)
                    .border_1()
                    .border_color(move || tone().opacity(0.35))
                    .bg(move || tone().opacity(0.10))
                    .child(lucide_icon(
                        move || {
                            if is_error() {
                                Lucide::CircleX
                            } else {
                                Lucide::CircleCheck
                            }
                        },
                        14.0,
                        move || color(tone()),
                    ))
                    .child(
                        text(|| {
                            store::sdk_message()
                                .map(|(message, _)| message)
                                .unwrap_or_default()
                        })
                        .test_id("sdk-message")
                        .flex_1()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("editor.banner.dismiss"),
                            || false,
                            store::clear_sdk_message,
                        )
                        .tooltip(hint_tooltip(tr("editor.banner.dismiss")))
                        .test_id("sdk-message-dismiss")
                        .disabled(store::sdk_busy),
                    )
            },
        ))
        .child(when(store::sdk_busy, || {
            view()
                .test_id("sdk-progress-banner")
                .w_full()
                .min_w(px(0.))
                .p_3()
                .flex_col()
                .gap_2()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(sdk_progress_label)
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.)),
                        )
                        .child(when(store::sdk_installing, || {
                            secondary_button(tr("settings.sdk_cancel"), store::cancel_sdk_task)
                                .disabled(store::sdk_cancelling)
                        })),
                )
                .child(when(
                    || store::sdk_progress().is_some_and(|p| p.total_bytes > 0),
                    || {
                        view()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(|| theme().muted)
                            .child(
                                view()
                                    .test_id("sdk-progress-fill")
                                    .h_full()
                                    .w(|| {
                                        let ratio = store::sdk_progress()
                                            .filter(|p| p.total_bytes > 0)
                                            .map(|p| {
                                                (p.downloaded_bytes as f32 / p.total_bytes as f32)
                                                    .clamp(0., 1.)
                                            })
                                            .unwrap_or_default();
                                        relative(ratio)
                                    })
                                    .rounded_full()
                                    .bg(|| theme().primary),
                            )
                    },
                ))
        }))
}

fn installed_group(screen: Screen) -> impl IntoElement {
    let versions = computed(move || {
        let harmony = screen.harmony.get();
        let tools = screen.tools.get();
        store::sdk_installed()
            .into_iter()
            .filter(|v| store::sdk_harmony(v) == harmony)
            .filter_map(|mut v| {
                if !harmony
                    && tools
                    && !v
                        .components
                        .iter()
                        .any(|kind| matches!(kind, Kind::Toolchains | Kind::Previewer))
                {
                    return None;
                }
                if !harmony && tools {
                    v.components
                        .retain(|kind| matches!(kind, Kind::Toolchains | Kind::Previewer));
                }
                Some(v)
            })
            .collect::<Vec<_>>()
    });
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("settings.sdk_installed_title"),
            version_badge(move || versions.with(|list| list.len().to_string())),
        ))
        .child(dynamic(move || {
            let harmony = screen.harmony.get();
            let details = screen.details.get() && !harmony;
            let mut list = view().w_full().min_w(px(0.)).flex_col().gap_1();
            let versions = versions.get();
            if versions.is_empty() {
                return list.child(
                    text(tr(if harmony {
                        "settings.sdk_harmony_empty"
                    } else {
                        "settings.sdk_installed_empty"
                    }))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                );
            }
            for version in versions {
                let api = version.api_version.clone();
                let root = version.root.display().to_string();
                let path = root.clone();
                let border_api = api.clone();
                let bg_api = api.clone();
                let active_api = api.clone();
                let active_id = format!("sdk-active-{api}");
                let activate_id = format!("sdk-activate-{api}");
                let uninstall_id = format!("sdk-uninstall-{api}");
                let mut row = view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .px_2p5()
                    .py_1p5()
                    .rounded(move || theme().radius)
                    .border_1()
                    .border_color(move || {
                        if !harmony && is_active_api(&border_api) {
                            crate::theme::success().opacity(0.45)
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if !harmony && is_active_api(&bg_api) {
                            crate::theme::success().opacity(0.06)
                        } else {
                            theme().card
                        }
                    })
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(126.))
                            .flex_col()
                            .child(
                                text(if harmony {
                                    format!("HarmonyOS {api}")
                                } else {
                                    api.clone()
                                })
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(root)
                                    .text_size(px(11.5))
                                    .w_full()
                                    .truncate()
                                    .tooltip(hint_tooltip(path))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    );
                if harmony {
                    row = row.child(
                        text(tr("settings.sdk_installed"))
                            .text_color(crate::theme::success)
                            .text_size(px(12.)),
                    );
                } else {
                    row = row.child(text(sdk_size(version.disk_size_bytes)).text_size(px(12.)));
                    if !screen.tools.get() {
                        let selected = version.clone();
                        row = row.child(
                            when(
                                move || is_active_api(&active_api),
                                move || {
                                    view()
                                        .test_id(&active_id)
                                        .px_2()
                                        .py(px(2.))
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(|| crate::theme::success().opacity(0.35))
                                        .bg(|| crate::theme::success().opacity(0.12))
                                        .child(lucide_icon(Lucide::CircleCheck, 12.0, || {
                                            color(crate::theme::success())
                                        }))
                                        .child(
                                            text(tr("settings.sdk_active"))
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(crate::theme::success),
                                        )
                                },
                            )
                            .otherwise(move || {
                                let selected = selected.clone();
                                secondary_icon_button(
                                    Lucide::Check,
                                    tr("settings.sdk_set_active"),
                                    move || store::set_active_sdk_version(selected.clone()),
                                )
                                .test_id(&activate_id)
                                .tooltip(hint_tooltip(tr("settings.sdk_set_active")))
                                .disabled(store::sdk_busy)
                            }),
                        );
                        if store::sdk_managed(&version) {
                            let target = version.clone();
                            row = row.child(
                                secondary_icon_button(
                                    Lucide::Trash,
                                    tr("settings.sdk_uninstall"),
                                    move || screen.dialog.set(Some(Dialog::Remove(target.clone()))),
                                )
                                .test_id(&uninstall_id)
                                .tooltip(hint_tooltip(tr("settings.sdk_uninstall")))
                                .disabled(store::sdk_busy),
                            );
                        }
                    }
                }
                list = list.child(row);
                if details {
                    for component in version.components {
                        list = list.child(
                            text(component.label())
                                .pl(px(24.))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                }
            }
            list
        }))
}

fn package_group(screen: Screen) -> impl IntoElement {
    let visible = computed(move || {
        let tools = screen.tools.get();
        store::sdk_packages()
            .into_iter()
            .filter(|p| store::sdk_tools(p) == tools)
            .collect::<Vec<_>>()
    });
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(section_header(
            tr("settings.sdk_packages_title"),
            version_badge(move || {
                visible.with(|rows| {
                    format!(
                        "{}/{}",
                        rows.iter().filter(|p| p.installed).count(),
                        rows.len()
                    )
                })
            }),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    text(tr("settings.sdk_packages_hint"))
                        .flex_1()
                        .min_w(px(164.))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    primary_icon_button(
                        Lucide::CloudDownload,
                        tr("settings.sdk_install_selected"),
                        move || {
                            if let Some(plan) =
                                store::sdk_install_plan(screen.tools.get_untracked())
                            {
                                screen.dialog.set(Some(Dialog::Review(plan)));
                            }
                        },
                    )
                    .test_id("sdk-review")
                    .disabled(move || store::sdk_install_plan(screen.tools.get()).is_none()),
                ),
        )
        .child(when(
            move || visible.with(Vec::is_empty),
            || {
                text(|| {
                    tr(if store::sdk_packages().is_empty() {
                        "settings.sdk_packages_empty"
                    } else {
                        "settings.sdk_no_components"
                    })()
                })
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
            },
        ))
        .child(dynamic(move || {
            let mut rows = BTreeMap::<u32, Vec<Package>>::new();
            for pkg in visible.get() {
                let level = pkg
                    .api_version
                    .trim_start_matches("API")
                    .parse()
                    .unwrap_or(0);
                rows.entry(level).or_default().push(pkg);
            }
            let mut list = view()
                .test_id("sdk-packages-list")
                .w_full()
                .min_w(px(0.))
                .flex_col()
                .border_1()
                .border_color(|| theme().border);
            if !rows.is_empty() {
                list = list.child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .p_2()
                        .gap_2()
                        .bg(|| theme().sidebar)
                        .child(
                            text(tr("maintenance.name"))
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.)),
                        )
                        .child(
                            text(tr("maintenance.version"))
                                .w(px(88.))
                                .truncate()
                                .text_size(px(12.)),
                        )
                        .child(
                            text(tr("cross.status"))
                                .w(px(100.))
                                .truncate()
                                .text_size(px(12.)),
                        ),
                );
            }
            for (_, packages) in rows.into_iter().rev() {
                list = list.child(api_group(screen, packages));
            }
            list
        }))
}

fn api_group(screen: Screen, packages: Vec<Package>) -> View {
    let api = packages[0].api_version.clone();
    let key = (screen.tools.get_untracked(), api.clone());
    let collapse_key = key.clone();
    let expanded =
        move || screen.details.get() && !screen.collapsed.with(|items| items.contains(&key));
    let open = computed(expanded);
    let heading = api.clone();
    let group = stored(packages);
    let defaults = group.with(|entries| stored(store::sdk_defaults(entries)));
    let inactive = move || defaults.with(|items| items.is_empty());
    let mut header = view()
        .w_full()
        .flex_row()
        .items_center()
        .px_1()
        .h(px(30.))
        .gap_1()
        .bg(|| theme().muted);
    let name = api.clone();
    header = header.child(when(
        move || screen.details.get(),
        move || {
            let id = collapse_key.clone();
            let label = name.clone();
            button()
                .test_id(&format!("sdk-toggle-{name}"))
                .accessibility_label(label)
                .expanded(move || Some(open.get()))
                .size(px(22.))
                .items_center()
                .justify_center()
                .on_press(move || {
                    screen.collapsed.update(|items| {
                        if !items.remove(&id) {
                            items.insert(id.clone());
                        }
                    })
                })
                .child(lucide_icon(
                    move || {
                        if open.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    13.,
                    || color(theme().foreground),
                ))
        },
    ));
    header = header.child(state_checkbox(
        move || heading.clone().into(),
        move || {
            if inactive() {
                return if group.with(|entries| entries.iter().all(|p| p.installed)) {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                };
            }
            if defaults.with(|items| items.iter().all(store::sdk_is_selected)) {
                nsh_core::Checked::True
            } else if group.with(|items| items.iter().any(store::sdk_is_selected)) {
                nsh_core::Checked::Mixed
            } else {
                nsh_core::Checked::False
            }
        },
        move || store::sdk_busy() || inactive(),
        move |on| {
            // Selection notifies the checkbox and package rows synchronously.
            // Release the shared row data before those readers run.
            let rows = if on { defaults } else { group };
            let packages = rows.with(|items| items.clone());
            store::select_sdk_packages(&packages, on);
        },
    ));
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .child(header)
        .child(when(
            move || open.get(),
            move || {
                group.with(|items| {
                    let mut body = view().w_full().min_w(px(0.)).flex_col();
                    for package in items {
                        body = body.child(package_row(package.clone()));
                    }
                    body
                })
            },
        ))
}

fn package_row(package: Package) -> impl IntoElement {
    let id = format!("sdk-pkg:{}", package.name);
    let label = package.name.clone();
    let kind = if package.component == Kind::Bundle {
        nsh_core::t!("settings.sdk_bundle")
    } else {
        package.component.label().into()
    };
    let info = format!(
        "{} · {} · {}",
        kind,
        package.platform,
        sdk_size(package.size_bytes)
    );
    let version = package
        .installed_version
        .as_ref()
        .filter(|_| package.update_available)
        .map(|previous| format!("{previous} → {}", package.version))
        .unwrap_or_else(|| package.version.clone());
    let status = if package.update_available {
        "settings.sdk_updatable"
    } else if package.installed {
        "settings.sdk_installed"
    } else {
        "settings.sdk_not_installed"
    };
    let installed = package.installed && !package.update_available;
    let unavailable = !store::sdk_installable(&package);
    let package = stored(package);
    let selected = move || installed || package.with(|item| store::sdk_is_selected(item));
    button()
        .test_id(&id)
        .selected(selected)
        .on_press(move || {
            let on = !selected();
            let item = package.with(|p| p.clone());
            store::select_sdk_packages(&[item], on);
        })
        .disabled(move || unavailable || store::sdk_busy())
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
        .pl(px(24.))
        .pr_2()
        .py_1()
        .bg(move || {
            if selected() && !installed {
                theme().accent
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(lucide_icon(
            move || {
                if selected() {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                }
            },
            15.,
            || color(theme().ring),
        ))
        .child(
            view()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .child(
                    text(label.clone())
                        .w_full()
                        .truncate()
                        .text_size(px(12.5))
                        .tooltip(hint_tooltip(label)),
                )
                .child(
                    text(info.clone())
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground)
                        .tooltip(hint_tooltip(info)),
                ),
        )
        .child(
            text(version.clone())
                .w(px(88.))
                .truncate()
                .text_size(px(12.))
                .tooltip(hint_tooltip(version)),
        )
        .child(
            text(tr(status))
                .w(px(100.))
                .truncate()
                .text_size(px(12.))
                .text_color(move || {
                    if installed {
                        crate::theme::success()
                    } else {
                        theme().foreground
                    }
                })
                .tooltip(hint_tooltip(tr(status))),
        )
}

#[cfg(test)]
mod tests {
    use super::sdk_size;
    use nsh_core::prelude::*;
    #[test]
    fn setup_uses_decimal_sizes_for_downloads_and_archives() {
        assert_eq!(sdk_size(100), "100 B");
        assert_eq!(sdk_size(1_230_000), "1.2 MB");
        assert_eq!(sdk_size(2_000_000_000), "2.0 GB");
    }

    #[test]
    fn sdk_activation_failure_rollback_and_banner_hold_in_light_and_dark_themes()
    -> Result<(), String> {
        use open_deveco_core::{
            AppServices, CoreError, CoreResult, DeviceInfo, DeviceService, Diagnostic, LanguageId,
            LogRecordLevel, LspService, OutlineSymbol, ProjectInfo, ProjectService,
            ProjectTreeItem, RecentProjectRecord, ResourceEntry, SdkComponentKind,
            SdkDownloadProgress, SdkInstalledVersion, SdkManagerConfig, SdkPackageInfo, SdkService,
            ToolchainSettings,
        };
        use std::path::{Path, PathBuf};
        use std::sync::{Arc, Mutex};

        type ConfigHook = Mutex<Option<String>>;
        type DeviceCalls = Mutex<Vec<ToolchainSettings>>;
        type LspCalls = Mutex<Vec<(PathBuf, ToolchainSettings)>>;

        struct MockSdkUiServices {
            fallback: Arc<dyn ProjectService>,
            installed: Vec<SdkInstalledVersion>,
            persisted_toolchain: Mutex<ToolchainSettings>,
            config: Mutex<SdkManagerConfig>,
            fail_save_config: ConfigHook,
            device_calls: DeviceCalls,
            lsp_calls: LspCalls,
        }

        impl ProjectService for MockSdkUiServices {
            fn name(&self) -> &'static str {
                "mock-ui-sdk-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                self.fallback.detect_project(root)
            }
            fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
                self.fallback.list_recent_projects()
            }
            fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
                self.fallback.save_recent_project(project)
            }
            fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                self.fallback.list_project_files(root)
            }
            fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
                self.fallback.read_project_file(file_path)
            }
            fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
                self.fallback.write_project_file(file_path, content)
            }
            fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
                self.fallback.rename_project_file(old_path, new_path)
            }
            fn create_project_entry(
                &self,
                workspace_root: &Path,
                relative_path: &Path,
                is_dir: bool,
            ) -> CoreResult<()> {
                self.fallback
                    .create_project_entry(workspace_root, relative_path, is_dir)
            }
            fn delete_project_entry(
                &self,
                workspace_root: &Path,
                relative_path: &Path,
            ) -> CoreResult<()> {
                self.fallback
                    .delete_project_entry(workspace_root, relative_path)
            }
            fn index_resources(&self, root: &Path) -> CoreResult<Vec<ResourceEntry>> {
                self.fallback.index_resources(root)
            }
            fn extract_outline(
                &self,
                file_path: &Path,
                content: &str,
            ) -> CoreResult<Vec<OutlineSymbol>> {
                self.fallback.extract_outline(file_path, content)
            }
            fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(self.persisted_toolchain.lock().unwrap().clone())
            }
            fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
                *self.persisted_toolchain.lock().unwrap() = settings.clone();
                Ok(())
            }
            fn load_ui_locale(&self) -> CoreResult<Option<String>> {
                self.fallback.load_ui_locale()
            }
            fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
                self.fallback.save_ui_locale(locale)
            }
            fn load_log_level(&self) -> CoreResult<Option<String>> {
                self.fallback.load_log_level()
            }
            fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
                self.fallback.save_log_level(level)
            }
            fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(ToolchainSettings::default())
            }
            fn watch_workspace(&self, root: &Path) -> CoreResult<()> {
                self.fallback.watch_workspace(root)
            }
            fn take_workspace_changed(&self) -> bool {
                self.fallback.take_workspace_changed()
            }
            fn resolve_resource(
                &self,
                workspace_root: &Path,
                resource_expr: &str,
            ) -> CoreResult<Option<String>> {
                self.fallback
                    .resolve_resource(workspace_root, resource_expr)
            }
            fn sdk_version_paths(
                &self,
                tools: &mut ToolchainSettings,
                root: &Path,
                version: &SdkInstalledVersion,
            ) {
                tools.sdk_path = Some(root.display().to_string());
                tools.hdc_path = Some(
                    root.join(&version.api_version)
                        .join("toolchains")
                        .join("hdc")
                        .display()
                        .to_string(),
                );
            }
        }

        impl SdkService for MockSdkUiServices {
            fn name(&self) -> &'static str {
                "mock-ui-sdk"
            }
            fn scan_installed_versions(
                &self,
                _sdk_root: &Path,
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                Ok(self.installed.clone())
            }
            fn list_sdk_packages(
                &self,
                _sdk_root: &Path,
                _mirror_url: Option<&str>,
                _proxy_url: Option<&str>,
            ) -> CoreResult<Vec<SdkPackageInfo>> {
                Ok(Vec::new())
            }
            fn install_sdk_packages(
                &self,
                _sdk_root: &Path,
                _packages: &[SdkPackageInfo],
                _mirror_url: Option<&str>,
                _proxy_url: Option<&str>,
                _progress: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
                _cancelled: &(dyn Fn() -> bool + Send + Sync),
            ) -> CoreResult<Vec<SdkInstalledVersion>> {
                Ok(self.installed.clone())
            }
            fn uninstall_sdk_package(
                &self,
                _sdk_root: &Path,
                _api_version: &str,
                _component: Option<&str>,
            ) -> CoreResult<()> {
                Ok(())
            }
            fn load_sdk_manager_config(&self) -> CoreResult<SdkManagerConfig> {
                Ok(self.config.lock().unwrap().clone())
            }
            fn save_sdk_manager_config(&self, config: &SdkManagerConfig) -> CoreResult<()> {
                if let Some(msg) = self.fail_save_config.lock().unwrap().clone() {
                    return Err(CoreError::Internal(msg));
                }
                *self.config.lock().unwrap() = config.clone();
                Ok(())
            }
        }

        impl DeviceService for MockSdkUiServices {
            fn name(&self) -> &'static str {
                "mock-ui-device"
            }
            fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
                Ok(Vec::new())
            }
            fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn configure_toolchain(&self, toolchain: &ToolchainSettings) {
                self.device_calls.lock().unwrap().push(toolchain.clone());
            }
        }

        impl LspService for MockSdkUiServices {
            fn name(&self) -> &'static str {
                "mock-ui-lsp"
            }
            fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
                Ok(content.to_string())
            }
            fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
                Ok(Vec::new())
            }
            fn configure_workspace(&self, workspace_root: &Path, toolchain: &ToolchainSettings) {
                self.lsp_calls
                    .lock()
                    .unwrap()
                    .push((workspace_root.to_path_buf(), toolchain.clone()));
            }
        }

        struct RestoreServices(AppServices);
        impl Drop for RestoreServices {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }

        let mut err_bgs = Vec::new();
        let mut err_fgs = Vec::new();
        let mut ok_bgs = Vec::new();
        let mut ok_fgs = Vec::new();

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let sdk_root = std::env::temp_dir().join("ui-sdk-root");
            let api14_hdc = sdk_root
                .join("API14")
                .join("toolchains")
                .join("hdc")
                .display()
                .to_string();
            let api15_hdc = sdk_root
                .join("API15")
                .join("toolchains")
                .join("hdc")
                .display()
                .to_string();
            let api14_persisted = ToolchainSettings {
                sdk_path: Some(sdk_root.display().to_string()),
                hdc_path: Some(api14_hdc.clone()),
                ..Default::default()
            };
            let base = crate::services::test_services();
            let mock = Arc::new(MockSdkUiServices {
                fallback: base.project.clone(),
                installed: vec![
                    SdkInstalledVersion {
                        api_version: "API14".into(),
                        root: sdk_root.join("API14"),
                        components: vec![SdkComponentKind::Ets, SdkComponentKind::Toolchains],
                        disk_size_bytes: 120,
                    },
                    SdkInstalledVersion {
                        api_version: "API15".into(),
                        root: sdk_root.join("API15"),
                        components: vec![SdkComponentKind::Ets, SdkComponentKind::Toolchains],
                        disk_size_bytes: 150,
                    },
                ],
                persisted_toolchain: Mutex::new(api14_persisted.clone()),
                config: Mutex::new(SdkManagerConfig {
                    install_dir: Some(sdk_root.display().to_string()),
                    active_version: Some("API14".into()),
                    ..Default::default()
                }),
                fail_save_config: Mutex::new(Some("disk full".into())),
                device_calls: Mutex::new(Vec::new()),
                lsp_calls: Mutex::new(Vec::new()),
            });

            let previous = crate::services::default_services();
            let _restore = RestoreServices(previous);
            crate::services::set_app_services(AppServices {
                project: mock.clone(),
                sdk: mock.clone(),
                device: mock.clone(),
                lsp: mock.clone(),
                ..base
            });

            #[super::component]
            fn SdkActivationUiHarness() -> impl super::IntoElement {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                super::store::open_sdk_manager();
                let root = std::env::temp_dir().join("ui-sdk-root");
                let persisted = ToolchainSettings {
                    sdk_path: Some(root.display().to_string()),
                    hdc_path: Some(
                        root.join("API14")
                            .join("toolchains")
                            .join("hdc")
                            .display()
                            .to_string(),
                    ),
                    ..Default::default()
                };
                super::store::sync_test_sdk_toolchain(persisted);
                super::scroll().size_full().child(
                    super::view()
                        .w_full()
                        .flex_col()
                        .p_4()
                        .child(super::sdk_manager(super::signal(String::new()))),
                )
            }

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                SdkActivationUiHarness,
            >());
            config.environment.color_scheme = scheme;
            config.viewport = nsh_core::geometry::Size::new(
                nsh_core::geometry::Points(1000.0),
                nsh_core::geometry::Points(900.0),
            );
            let mut app = nsh_testing::Headless::start(config).expect("sdk ui harness");
            app.wait_for("id:sdk-active-API14")?;
            app.wait_for("id:sdk-activate-API15")?;
            assert_eq!(app.screen().count("id:sdk-message-banner")?, 0);
            mock.device_calls.lock().unwrap().clear();
            mock.lsp_calls.lock().unwrap().clear();

            // Activation fails on config persistence -> UI stays on API14, banner explains error.
            app.press("id:sdk-activate-API15")?;
            app.wait_for("id:sdk-message-banner")?;
            app.wait_for("id:sdk-message")?;
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|t| t.contains("SDK configuration failed") && t.contains("disk full"))
            );
            assert_eq!(app.screen().count("id:sdk-active-API14")?, 1);
            assert_eq!(app.screen().count("id:sdk-activate-API15")?, 1);
            assert_eq!(app.screen().count("id:sdk-active-API15")?, 0);
            assert_eq!(*mock.persisted_toolchain.lock().unwrap(), api14_persisted);
            assert_eq!(
                mock.config.lock().unwrap().active_version.as_deref(),
                Some("API14")
            );
            assert!(mock.device_calls.lock().unwrap().is_empty());
            assert!(mock.lsp_calls.lock().unwrap().is_empty());

            let err_layout = app.screen().layout("id:sdk-message-banner")?.unwrap();
            assert!(
                !err_layout.hidden
                    && !err_layout.clipped
                    && err_layout.bounds.size.height > super::px(0.)
            );
            let err_bg = app
                .screen()
                .view_style("id:sdk-message-banner")?
                .unwrap()
                .background_color;
            assert!(err_bg.is_some());
            err_bgs.push(err_bg);
            err_fgs.push(
                app.screen()
                    .span_style("id:sdk-message-banner >> text:/.+/")?
                    .color,
            );

            app.press("id:sdk-message-dismiss")?;
            app.wait_for_gone("id:sdk-message-banner", std::time::Duration::from_secs(1))?;

            // Clean retry activates API15 and updates Device/LSP and banner.
            *mock.fail_save_config.lock().unwrap() = None;
            app.press("id:sdk-activate-API15")?;
            app.wait_for("id:sdk-active-API15")?;
            app.wait_for("id:sdk-message-banner")?;
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|t| t.contains("Active SDK version switched to: API15"))
            );
            assert_eq!(app.screen().count("id:sdk-activate-API14")?, 1);
            assert_eq!(app.screen().count("id:sdk-active-API14")?, 0);
            assert_eq!(
                mock.config.lock().unwrap().active_version.as_deref(),
                Some("API15")
            );
            assert_eq!(
                mock.persisted_toolchain.lock().unwrap().hdc_path.as_deref(),
                Some(api15_hdc.as_str())
            );
            assert_eq!(mock.device_calls.lock().unwrap().len(), 1);
            assert_eq!(mock.lsp_calls.lock().unwrap().len(), 1);

            let ok_bg = app
                .screen()
                .view_style("id:sdk-message-banner")?
                .unwrap()
                .background_color;
            assert!(ok_bg.is_some());
            ok_bgs.push(ok_bg);
            ok_fgs.push(
                app.screen()
                    .span_style("id:sdk-message-banner >> text:/.+/")?
                    .color,
            );

            app.press("id:sdk-message-dismiss")?;
            app.wait_for_gone("id:sdk-message-banner", std::time::Duration::from_secs(1))?;
        }

        assert_ne!(err_bgs[0], err_bgs[1]);
        assert_ne!(err_fgs[0], err_fgs[1]);
        assert_ne!(ok_bgs[0], ok_bgs[1]);
        assert_ne!(ok_fgs[0], ok_fgs[1]);
        Ok(())
    }
}
