//! 独立 OHPM 包管理窗口（双栏宽屏布局，参考 `dove-ohos/ohpm_dashboard`）。
//!
//! 左侧：在线仓库关键词检索、自定义私服地址与分页包卡片列表；
//! 右侧：当前激活模块 `oh-package.json5` 已安装依赖列表与 `ohpm install` 执行入口。

use nsh_base::{h_resizable, input, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;

use crate::controls::{icon_button, primary_button, secondary_button};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::store;

use super::{tool_window, window_title_bar};

pub fn ohpm_window() -> impl IntoElement {
    tool_window(
        "open-deveco-ohpm",
        WindowKind::Normal,
        (880.0, 620.0),
        tr_string("tabs.ohpm"),
        store::show_ohpm_window,
        store::set_ohpm_window_open,
        ohpm_window_content,
    )
}

fn ohpm_window_content() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(window_title_bar(icons::PACKAGE, tr("tabs.ohpm"), None))
        .child(
            view()
                .w_full()
                .px_3()
                .py_2()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(when(
                            move || !store::ohpm_modules().is_empty(),
                            || {
                                secondary_button(
                                    move || -> SharedString {
                                        store::ohpm_active_module()
                                            .map(|m| {
                                                format!(
                                                    "{} ({})",
                                                    m.module_name,
                                                    m.dependencies.len()
                                                )
                                            })
                                            .unwrap_or_else(|| nsh_core::t!("panels.ohpm_no_modules"))
                                            .into()
                                    },
                                    store::cycle_ohpm_module,
                                )
                            },
                        ))
                        .child(when(
                            move || store::ohpm_modules().is_empty(),
                            || {
                                text(tr("panels.ohpm_no_modules"))
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(icon_button(
                            icons::REFRESH_CW,
                            tr("panels.ohpm_refresh"),
                            || false,
                            store::refresh_ohpm_modules,
                        )),
                )
                .child(when(
                    move || store::ohpm_active_module().is_some(),
                    || {
                        primary_button(
                            tr("panels.ohpm_run_install"),
                            store::ohpm_run_install_active,
                        )
                    },
                )),
        )
        .child(when(
            move || store::ohpm_notice().is_some(),
            || {
                view()
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .bg(move || theme().muted)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || store::ohpm_notice().unwrap_or_default())
                            .w_full()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground),
                    )
            },
        ))
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .min_size(px(320.0))
                                .child(ohpm_online_column()),
                        )
                        .child(
                            resizable_panel()
                                .fixed(true)
                                .size(px(330.0))
                                .size_range(px(240.0)..px(520.0))
                                .child(ohpm_installed_column()),
                        ),
                ),
        )
}

fn ohpm_online_column() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .w_full()
                .p_3()
                .flex_col()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .child(
                    text(tr("panels.ohpm_online"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            input()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(28.0))
                                .px_2p5()
                                .rounded(px(4.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(store::ohpm_search_query)
                                .on_change(move |val: &str| store::set_ohpm_search_query(val.to_owned()))
                                .placeholder(tr_string("panels.ohpm_search_placeholder")),
                        )
                        .child(primary_button(tr("panels.ohpm_search_btn"), move || {
                            store::ohpm_search(false);
                        })),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            nsh_base::button()
                                .selected(store::ohpm_use_custom_host)
                                .on_press(store::toggle_ohpm_custom_host)
                                .h(px(26.0))
                                .px_2()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .rounded(px(4.0))
                                .bg(move || {
                                    if store::ohpm_use_custom_host() {
                                        theme().accent
                                    } else {
                                        theme().background
                                    }
                                })
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    text(move || {
                                        let marker = if store::ohpm_use_custom_host() {
                                            "[x]"
                                        } else {
                                            "[ ]"
                                        };
                                        format!("{} {}", marker, nsh_core::t!("panels.ohpm_custom_host"))
                                    })
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .child(when(store::ohpm_use_custom_host, || {
                            input()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(26.0))
                                .px_2()
                                .rounded(px(4.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(store::ohpm_custom_host)
                                .on_change(move |val: &str| {
                                    store::set_ohpm_custom_host(val.to_owned())
                                })
                                .placeholder(tr_string("panels.ohpm_host_placeholder"))
                        })),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .gap_2()
                        .child(when(
                            move || store::ohpm_results().is_empty() && !store::ohpm_busy(),
                            || {
                                text(tr("panels.ohpm_empty_results"))
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(each(
                            store::ohpm_results,
                            |p| format!("{}@{}", p.name, p.latest_version),
                            |item, _| {
                                let pkg = item.get_untracked();
                                let pkg_name = pkg.name.clone();
                                let pkg_ver = pkg.latest_version.clone();
                                let pkg_id = pkg.id.clone();

                                let name_for_badge = pkg_name.clone();
                                let ver_for_badge = pkg_ver.clone();
                                let name_for_view = pkg_name.clone();
                                let name_for_install = pkg_name.clone();
                                let ver_for_install = pkg_ver.clone();
                                let name_for_update = pkg_name.clone();
                                let ver_for_update = pkg_ver.clone();
                                let name_for_remove = pkg_name.clone();

                                let check_not_installed = pkg_name.clone();
                                let check_needs_update = pkg_name.clone();
                                let ver_needs_update = pkg_ver.clone();
                                let check_is_installed = pkg_name.clone();

                                let meta = match (pkg.author_name.is_empty(), pkg.license.is_empty())
                                {
                                    (false, false) => format!("{} · {}", pkg.author_name, pkg.license),
                                    (false, true) => pkg.author_name.clone(),
                                    (true, false) => pkg.license.clone(),
                                    (true, true) => String::new(),
                                };
                                let keywords = if pkg.keywords.is_empty() {
                                    String::new()
                                } else {
                                    pkg.keywords.join(" · ")
                                };

                                view()
                                    .w_full()
                                    .p_2p5()
                                    .rounded(px(4.0))
                                    .bg(move || theme().card)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        view()
                                            .w_full()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                text(pkg_name.clone())
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(px(13.0))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                text(move || {
                                                    if let Some(inst) =
                                                        store::ohpm_installed_version_for(&name_for_badge)
                                                    {
                                                        format!("{} -> {}", inst, ver_for_badge)
                                                    } else {
                                                        format!("v{}", ver_for_badge)
                                                    }
                                                })
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(when(
                                        {
                                            let has_meta = !meta.is_empty();
                                            move || has_meta
                                        },
                                        {
                                            let meta_text = meta.clone();
                                            move || {
                                                text(meta_text.clone())
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().muted_foreground)
                                            }
                                        },
                                    ))
                                    .child(when(
                                        {
                                            let has_desc = !pkg.description.is_empty();
                                            move || has_desc
                                        },
                                        {
                                            let desc = pkg.description.clone();
                                            move || {
                                                text(desc.clone())
                                                    .w_full()
                                                    .text_size(px(12.0))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().foreground)
                                            }
                                        },
                                    ))
                                    .child(when(
                                        {
                                            let has_kw = !keywords.is_empty();
                                            move || has_kw
                                        },
                                        {
                                            let kw = keywords.clone();
                                            move || {
                                                text(kw.clone())
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(11.0))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().muted_foreground)
                                            }
                                        },
                                    ))
                                    .child(
                                        view()
                                            .pt_0p5()
                                            .w_full()
                                            .flex_row()
                                            .items_center()
                                            .gap_1p5()
                                            .child(secondary_button(
                                                tr("panels.ohpm_view"),
                                                move || {
                                                    store::ohpm_open_detail_url(
                                                        name_for_view.clone(),
                                                        pkg_id.clone(),
                                                    );
                                                },
                                            ))
                                            .child(when(
                                                move || {
                                                    store::ohpm_installed_version_for(
                                                        &check_not_installed,
                                                    )
                                                    .is_none()
                                                },
                                                {
                                                    let n = name_for_install.clone();
                                                    let v = ver_for_install.clone();
                                                    move || {
                                                        let n2 = n.clone();
                                                        let v2 = v.clone();
                                                        primary_button(
                                                            tr("panels.ohpm_install"),
                                                            move || {
                                                                store::ohpm_install_or_update(
                                                                    n2.clone(),
                                                                    v2.clone(),
                                                                );
                                                            },
                                                        )
                                                    }
                                                },
                                            ))
                                            .child(when(
                                                move || {
                                                    store::ohpm_installed_version_for(
                                                        &check_needs_update,
                                                    )
                                                    .is_some_and(|v| {
                                                        v.trim_start_matches('^') != ver_needs_update
                                                    })
                                                },
                                                {
                                                    let n = name_for_update.clone();
                                                    let v = ver_for_update.clone();
                                                    move || {
                                                        let n2 = n.clone();
                                                        let v2 = v.clone();
                                                        primary_button(
                                                            tr("panels.ohpm_update"),
                                                            move || {
                                                                store::ohpm_install_or_update(
                                                                    n2.clone(),
                                                                    v2.clone(),
                                                                );
                                                            },
                                                        )
                                                    }
                                                },
                                            ))
                                            .child(when(
                                                move || {
                                                    store::ohpm_installed_version_for(
                                                        &check_is_installed,
                                                    )
                                                    .is_some()
                                                },
                                                {
                                                    let n = name_for_remove.clone();
                                                    move || {
                                                        let n2 = n.clone();
                                                        secondary_button(
                                                            tr("panels.ohpm_remove"),
                                                            move || {
                                                                store::ohpm_remove_dependency(
                                                                    n2.clone(),
                                                                );
                                                            },
                                                        )
                                                    }
                                                },
                                            )),
                                    )
                            },
                        ))
                        .child(when(
                            move || !store::ohpm_results().is_empty(),
                            || {
                                view()
                                    .w_full()
                                    .pt_1()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        text(store::ohpm_page_summary)
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(when(store::ohpm_can_next_page, || {
                                        secondary_button(tr("panels.ohpm_next_page"), move || {
                                            store::ohpm_search(true);
                                        })
                                    }))
                            },
                        )),
                ),
        )
}

fn ohpm_installed_column() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .child(
            view()
                .w_full()
                .p_3()
                .flex_col()
                .gap_1()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(tr("panels.ohpm_installed"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(move || {
                        store::ohpm_active_module()
                            .map(|m| m.oh_package_path.display().to_string())
                            .unwrap_or_else(|| nsh_core::t!("panels.ohpm_no_modules"))
                    })
                        .w_full()
                        .truncate()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .gap_1p5()
                        .child(when(
                            move || {
                                store::ohpm_active_module()
                                    .map(|m| m.dependencies.is_empty())
                                    .unwrap_or(true)
                            },
                            || {
                                text(tr("panels.ohpm_no_deps"))
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(each(
                            move || {
                                store::ohpm_active_module()
                                    .map(|m| m.dependencies)
                                    .unwrap_or_default()
                            },
                            |(name, ver)| format!("{}@{}", name, ver),
                            |item, _| {
                                let (dep_name, dep_ver) = item.get_untracked();
                                let name_for_remove = dep_name.clone();
                                view()
                                    .w_full()
                                    .p_2()
                                    .rounded(px(4.0))
                                    .bg(move || theme().background)
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                text(dep_name.clone())
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(12.0))
                                                    .line_height(LineHeight::Normal)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                text(dep_ver.clone())
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(11.0))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(secondary_button(
                                        tr("panels.ohpm_remove"),
                                        move || {
                                            store::ohpm_remove_dependency(name_for_remove.clone());
                                        },
                                    ))
                            },
                        )),
                ),
        )
}
