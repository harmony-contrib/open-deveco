//! 独立 OHPM 包管理窗口（双栏宽屏布局，参考 `dove-ohos/ohpm_dashboard`）。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::store` / `open-deveco-core` 抽象与后端交互，不直接调用 `ohpm` CLI；
//! - 顶部：模块快速切换条、`oh-package.json5` 打开入口、`ohpm install` 执行按钮与 Scope 作用域选择器；
//! - 左侧：在线仓库关键词检索、快捷热门包标签、自定义私服地址、富信息包卡片与上下分页；
//! - 右侧：手动添加依赖表单、已安装依赖实时过滤与按 `OhpmDepScope` 分组管理。

use std::path::Path;

use nsh_base::{button, h_resizable, input, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;
use open_deveco_core::{OhpmDepScope, OhpmModuleDeps, OhpmRegistryPackage};

use crate::controls::{
    badge_pill, empty_state_card, icon_button, lucide_icon, primary_button, primary_icon_button,
    progress_bar, scope_chip, secondary_icon_button, section_header, version_badge,
};
use crate::i18n::{tr, tr_string};
use crate::icons;
use crate::store;

use super::{tool_window, window_title_bar};

const QUICK_SEARCH_PACKAGES: [&str; 4] = [
    "@ohos/axios",
    "@ohos/lottie",
    "dayjs",
    "@ohos/crypto-js",
];

#[derive(Clone, Default)]
struct OhpmWindowLocalState {
    selected_scope: OhpmDepScope,
    manual_pkg: String,
    manual_ver: String,
    installed_filter: String,
}

fn local_state() -> Signal<OhpmWindowLocalState> {
    global::<OhpmWindowLocalState>()
}

fn selected_scope() -> OhpmDepScope {
    local_state().with(|st| st.selected_scope)
}

fn set_selected_scope(scope: OhpmDepScope) {
    local_state().update(|st| st.selected_scope = scope);
}

fn scope_i18n_key(scope: OhpmDepScope) -> &'static str {
    match scope {
        OhpmDepScope::Dependencies => "panels.ohpm_scope_deps",
        OhpmDepScope::DevDependencies => "panels.ohpm_scope_dev",
        OhpmDepScope::DynamicDependencies => "panels.ohpm_scope_dyn",
    }
}

fn module_total_deps(module: &OhpmModuleDeps) -> usize {
    module.dependencies.len()
        + module.dev_dependencies.len()
        + module.dynamic_dependencies.len()
}

fn module_deps_for_scope(module: &OhpmModuleDeps, scope: OhpmDepScope) -> &[(String, String)] {
    match scope {
        OhpmDepScope::Dependencies => &module.dependencies,
        OhpmDepScope::DevDependencies => &module.dev_dependencies,
        OhpmDepScope::DynamicDependencies => &module.dynamic_dependencies,
    }
}

fn installed_version_in_scope(pkg_name: &str, scope: OhpmDepScope) -> Option<String> {
    let module = store::ohpm_active_module()?;
    module_deps_for_scope(&module, scope)
        .iter()
        .find(|(name, _)| name == pkg_name)
        .map(|(_, ver)| ver.clone())
}

fn installed_version_other_scope(
    pkg_name: &str,
    excluded_scope: OhpmDepScope,
) -> Option<(OhpmDepScope, String)> {
    let module = store::ohpm_active_module()?;
    for scope in OhpmDepScope::ALL {
        if scope == excluded_scope {
            continue;
        }
        if let Some((_, ver)) = module_deps_for_scope(&module, scope)
            .iter()
            .find(|(name, _)| name == pkg_name)
        {
            return Some((scope, ver.clone()));
        }
    }
    None
}

fn is_version_updatable(installed: &str, latest: &str) -> bool {
    let inst_trim = installed.trim();
    if inst_trim.is_empty()
        || inst_trim == "latest"
        || inst_trim.starts_with("file:")
        || inst_trim.starts_with("http:")
        || inst_trim.starts_with("https:")
    {
        return false;
    }
    let clean_inst = inst_trim.trim_start_matches(|c: char| {
        matches!(c, '^' | '~' | '=' | '>' | '<' | 'v' | ' ')
    });
    let clean_latest = latest
        .trim()
        .trim_start_matches(|c: char| matches!(c, '^' | '~' | '=' | 'v' | ' '));
    !clean_latest.is_empty() && clean_inst != clean_latest
}

fn format_metric(value: i64) -> String {
    let v = value.max(0);
    if v >= 10_000 {
        format!("{:.1}k", v as f64 / 1000.0)
    } else {
        v.to_string()
    }
}

fn display_manifest_path(path: &Path) -> String {
    let root = store::current_project_root();
    if let Ok(rel) = path.strip_prefix(&root) {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            "oh-package.json5".to_owned()
        } else {
            rel_str
        }
    } else {
        path.display().to_string()
    }
}

fn parse_page_from_summary(summary: &str) -> u32 {
    summary
        .split('·')
        .nth(1)
        .and_then(|part| part.trim().split('/').next())
        .and_then(|p| p.trim().parse::<u32>().ok())
        .unwrap_or(1)
}

fn can_prev_page() -> bool {
    !store::ohpm_busy() && parse_page_from_summary(store::ohpm_page_summary().as_str()) > 1
}

fn open_active_manifest() {
    if let Some(module) = store::ohpm_active_module() {
        store::open_tab_by_path(&module.oh_package_path);
    }
}

fn submit_manual_add() {
    if store::ohpm_busy() {
        return;
    }
    let (scope, pkg, ver) = local_state().with_untracked(|st| {
        (
            st.selected_scope,
            st.manual_pkg.clone(),
            st.manual_ver.clone(),
        )
    });
    let pkg_trimmed = pkg.trim().to_owned();
    if pkg_trimmed.is_empty() {
        return;
    }
    let has_module = store::ohpm_active_module().is_some();
    store::ohpm_install_or_update_scoped(scope, pkg_trimmed, ver);
    if has_module {
        local_state().update(|st| {
            st.manual_pkg.clear();
            st.manual_ver.clear();
        });
    }
}

fn filtered_scope_deps(scope: OhpmDepScope) -> Vec<(String, String)> {
    let Some(module) = store::ohpm_active_module() else {
        return Vec::new();
    };
    let filter = local_state().with(|st| st.installed_filter.trim().to_ascii_lowercase());
    let deps = module_deps_for_scope(&module, scope);
    if filter.is_empty() {
        deps.to_vec()
    } else {
        deps.iter()
            .filter(|(name, ver)| {
                name.to_ascii_lowercase().contains(&filter)
                    || ver.to_ascii_lowercase().contains(&filter)
            })
            .cloned()
            .collect()
    }
}

/// 独立 OHPM 包管理 OS 窗口入口。
pub fn ohpm_window() -> impl IntoElement {
    tool_window(
        "open-deveco-ohpm",
        WindowKind::Normal,
        (920.0, 640.0),
        tr_string("tabs.ohpm"),
        store::show_ohpm_window,
        store::set_ohpm_window_open,
        ohpm_window_content,
    )
}

fn ohpm_window_content() -> impl IntoElement {
    if store::ohpm_results().is_empty() {
        store::ohpm_ensure_initial_search();
    }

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
        .child(ohpm_top_toolbar())
        .child(status_notice_banner())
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
                                .min_size(px(360.0))
                                .child(ohpm_online_column()),
                        )
                        .child(
                            resizable_panel()
                                .fixed(true)
                                .size(px(360.0))
                                .size_range(px(280.0)..px(560.0))
                                .child(ohpm_installed_column()),
                        ),
                ),
        )
}

fn compact_toolbar_button(
    glyph: &'static str,
    label_key: &'static str,
    primary: bool,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(tr(label_key))
        .disabled(disabled)
        .on_press(on_press)
        .h(px(26.0))
        .px_2p5()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded(move || theme().radius)
        .bg(move || {
            if primary {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .border_1()
        .border_color(move || {
            if primary {
                theme().primary
            } else {
                theme().border
            }
        })
        .hover(move |s| {
            s.bg(move || {
                if primary {
                    theme().primary
                } else {
                    theme().accent
                }
            })
            .opacity(if primary { 0.9 } else { 1.0 })
        })
        .active(|s| s.opacity(0.82))
        .style_when(disabled, |s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(lucide_icon(glyph, 12.0, move || {
            if primary {
                color(theme().primary_foreground)
            } else {
                color(theme().secondary_foreground)
            }
        }))
        .child(
            text(tr(label_key))
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if primary {
                        theme().primary_foreground
                    } else {
                        theme().secondary_foreground
                    }
                }),
        )
}

fn ohpm_top_toolbar() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .px_3()
        .py_2()
        .flex_col()
        .gap_2()
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        // 第一行：模块切换条 + 打开清单 + 执行 ohpm install
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(when(
                            move || store::ohpm_modules().is_empty(),
                            || {
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(lucide_icon(icons::PACKAGE_X, 13.5, move || {
                                        color(theme().muted_foreground)
                                    }))
                                    .child(
                                        text(tr("panels.ohpm_no_modules"))
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(12.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground),
                                    )
                            },
                        ))
                        .child(when(
                            move || !store::ohpm_modules().is_empty(),
                            || {
                                scroll()
                                    .horizontal()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .child(each(
                                                move || {
                                                    store::ohpm_modules()
                                                        .into_iter()
                                                        .enumerate()
                                                        .collect::<Vec<_>>()
                                                },
                                                |(idx, m)| {
                                                    format!(
                                                        "{}:{}",
                                                        idx,
                                                        m.oh_package_path.display()
                                                    )
                                                },
                                                |item, _| {
                                                    let (idx, mod_info) = item.get_untracked();
                                                    let pkg_path = mod_info.oh_package_path.clone();
                                                    view().flex_shrink_0().child(scope_chip(
                                                        move || -> SharedString {
                                                            let (_, m) = item.get();
                                                            let total = module_total_deps(&m);
                                                            format!("{} ({total})", m.module_name)
                                                                .into()
                                                        },
                                                        move || {
                                                            store::ohpm_active_module().is_some_and(
                                                                |active| {
                                                                    active.oh_package_path
                                                                        == pkg_path
                                                                },
                                                            )
                                                        },
                                                        move || store::ohpm_select_module(idx),
                                                    ))
                                                },
                                            )),
                                    )
                            },
                        ))
                        .child(icon_button(
                            icons::REFRESH_CW,
                            tr("panels.ohpm_refresh"),
                            || false,
                            store::refresh_ohpm_modules,
                        )),
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(compact_toolbar_button(
                            icons::FILE_TEXT,
                            "panels.ohpm_open_manifest",
                            false,
                            || store::ohpm_active_module().is_none(),
                            open_active_manifest,
                        ))
                        .child(compact_toolbar_button(
                            icons::DOWNLOAD,
                            "panels.ohpm_run_install",
                            true,
                            || store::ohpm_busy() || store::ohpm_active_module().is_none(),
                            store::ohpm_run_install_active,
                        )),
                ),
        )
        // 第二行：OhpmDepScope 作用域切换胶囊 + 当前 manifest 路径
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(scope_selector_bar())
                .child(when(
                    move || store::ohpm_active_module().is_some(),
                    || {
                        view()
                            .flex_shrink_0()
                            .max_w(px(320.0))
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(lucide_icon(icons::FILE_CODE, 12.0, move || {
                                color(theme().muted_foreground)
                            }))
                            .child(
                                text(move || -> SharedString {
                                    store::ohpm_active_module()
                                        .map(|m| display_manifest_path(&m.oh_package_path))
                                        .unwrap_or_default()
                                        .into()
                                })
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                            )
                    },
                )),
        )
}

fn scope_selector_bar() -> impl IntoElement {
    let mut chips = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();

    for scope in OhpmDepScope::ALL {
        chips = chips.child(scope_chip(
            tr(scope_i18n_key(scope)),
            move || selected_scope() == scope,
            move || set_selected_scope(scope),
        ));
    }
    chips
}

fn status_notice_banner() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .child(when(store::ohpm_busy, || {
            view()
                .w_full()
                .min_w(px(0.0))
                .px_3()
                .py_1p5()
                .bg(move || theme().muted)
                .border_b_1()
                .border_color(move || theme().primary)
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(icons::LOADER_2, 13.0, move || {
                            color(theme().primary)
                        }))
                        .child(
                            text(move || -> SharedString {
                                store::ohpm_notice()
                                    .unwrap_or_else(|| nsh_core::t!("status.ohpm_searching").into())
                            })
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground),
                        ),
                )
                .child(progress_bar(|| 100.0, move || theme().primary))
        }))
        .child(when(
            move || !store::ohpm_busy() && store::ohpm_notice().is_some(),
            || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .px_3()
                    .py_1p5()
                    .bg(move || theme().muted)
                    .border_b_1()
                    .border_color(move || theme().border)
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .child(lucide_icon(icons::INFO, 12.5, move || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(move || store::ohpm_notice().unwrap_or_default())
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground),
                    )
            },
        ))
}

fn ohpm_online_column() -> impl IntoElement {
    let mut quick_tags = view()
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    for pkg in QUICK_SEARCH_PACKAGES {
        quick_tags = quick_tags.child(scope_chip(
            pkg,
            move || store::ohpm_search_query().trim() == pkg,
            move || {
                store::set_ohpm_search_query(pkg.to_owned());
                store::ohpm_search(false);
            },
        ));
    }

    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3()
                .flex_col()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
                .child(section_header(
                    tr("panels.ohpm_online"),
                    Some(
                        version_badge(move || -> SharedString {
                            selected_scope().short_label().into()
                        })
                        .into_element(),
                    ),
                ))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(28.0))
                                .px_2()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .rounded(move || theme().radius)
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(lucide_icon(icons::SEARCH, 12.5, move || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    input()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .h(px(24.0))
                                        .value(store::ohpm_search_query)
                                        .on_change(move |val: &str| {
                                            store::set_ohpm_search_query(val.to_owned())
                                        })
                                        .on_submit(move |val: &str| {
                                            store::set_ohpm_search_query(val.to_owned());
                                            store::ohpm_search(false);
                                        })
                                        .placeholder(tr_string("panels.ohpm_search_placeholder"))
                                        .placeholder_color(|| color(theme().muted_foreground))
                                        .caret_color(|| color(theme().primary))
                                        .text_size(px(12.0))
                                        .text_color(move || theme().foreground),
                                )
                                .child(when(
                                    move || !store::ohpm_search_query().is_empty(),
                                    || {
                                        button()
                                            .accessibility_label(tr("panels.ohpm_clear_search"))
                                            .on_press(|| {
                                                store::set_ohpm_search_query(String::new());
                                                store::ohpm_search(false);
                                            })
                                            .w(px(18.0))
                                            .h(px(18.0))
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(3.0))
                                            .hover(|s| s.bg(move || theme().accent))
                                            .active(|s| s.opacity(0.8))
                                            .child(lucide_icon(icons::X, 11.0, move || {
                                                color(theme().muted_foreground)
                                            }))
                                    },
                                )),
                        )
                        .child(primary_button(tr("panels.ohpm_search_btn"), move || {
                            store::ohpm_search(false);
                        })),
                )
                .child(quick_tags)
                .child(custom_host_section()),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .p_3()
                        .flex_col()
                        .gap_2()
                        .child(when(
                            move || store::ohpm_results().is_empty() && store::ohpm_busy(),
                            || {
                                empty_state_card(
                                    icons::LOADER_2,
                                    tr("status.ohpm_searching"),
                                    move || {
                                        store::ohpm_notice().unwrap_or_else(|| {
                                            nsh_core::t!("panels.ohpm_empty_results").into()
                                        })
                                    },
                                )
                            },
                        ))
                        .child(when(
                            move || store::ohpm_results().is_empty() && !store::ohpm_busy(),
                            || {
                                empty_state_card(
                                    icons::PACKAGE_SEARCH,
                                    tr("panels.ohpm_empty_results"),
                                    tr("panels.ohpm_search_placeholder"),
                                )
                            },
                        ))
                        .child(each(
                            store::ohpm_results,
                            |p| format!("{}@{}#{}", p.name, p.latest_version, p.popularity),
                            |item, _| ohpm_package_card(item.get_untracked()),
                        ))
                        .child(when(
                            move || !store::ohpm_results().is_empty(),
                            ohpm_pagination_bar,
                        )),
                ),
        )
}

fn custom_host_section() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_1p5()
        .child(
            button()
                .selected(store::ohpm_use_custom_host)
                .on_press(store::toggle_ohpm_custom_host)
                .w_full()
                .h(px(26.0))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .rounded(move || theme().radius)
                .bg(move || {
                    if store::ohpm_use_custom_host() {
                        theme().accent
                    } else {
                        theme().background
                    }
                })
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.84))
                .child(
                    view()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .items_center()
                        .justify_center()
                        .bg(move || {
                            if store::ohpm_use_custom_host() {
                                theme().primary
                            } else {
                                theme().muted
                            }
                        })
                        .border_1()
                        .border_color(move || {
                            if store::ohpm_use_custom_host() {
                                theme().primary
                            } else {
                                theme().border
                            }
                        })
                        .child(when(store::ohpm_use_custom_host, || {
                            lucide_icon(icons::CHECK, 10.0, move || {
                                color(theme().primary_foreground)
                            })
                        })),
                )
                .child(lucide_icon(icons::SERVER, 12.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("panels.ohpm_custom_host"))
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(when(store::ohpm_use_custom_host, || {
            input()
                .w_full()
                .min_w(px(0.0))
                .h(px(28.0))
                .px_2()
                .rounded(move || theme().radius)
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().border)
                .value(store::ohpm_custom_host)
                .on_change(move |val: &str| store::set_ohpm_custom_host(val.to_owned()))
                .on_submit(move |val: &str| {
                    store::set_ohpm_custom_host(val.to_owned());
                    store::ohpm_search(false);
                })
                .placeholder(tr_string("panels.ohpm_host_placeholder"))
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .text_size(px(12.0))
                .text_color(move || theme().foreground)
        }))
}

fn ohpm_package_card(pkg: OhpmRegistryPackage) -> impl IntoElement {
    let pkg_name = pkg.name.clone();
    let pkg_ver = pkg.latest_version.clone();
    let pkg_id = pkg.id.clone();

    let name_icon = pkg_name.clone();
    let name_not_inst = pkg_name.clone();
    let name_inst_cur = pkg_name.clone();
    let ver_inst_cur = pkg_ver.clone();
    let name_inst_cur_badge = pkg_name.clone();
    let name_inst_upd = pkg_name.clone();
    let ver_inst_upd = pkg_ver.clone();
    let name_inst_upd_badge = pkg_name.clone();
    let ver_inst_upd_badge = pkg_ver.clone();

    let name_other_scope_check = pkg_name.clone();
    let name_other_scope_label = pkg_name.clone();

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

    let has_author = !pkg.author_name.trim().is_empty();
    let org_badge = pkg
        .org
        .clone()
        .filter(|o| !o.trim().is_empty() && o.trim() != pkg.author_name.trim());
    let has_license = !pkg.license.trim().is_empty();
    let has_desc = !pkg.description.trim().is_empty();
    let keywords: Vec<String> = pkg
        .keywords
        .iter()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .take(6)
        .collect();
    let has_keywords = !keywords.is_empty();

    let likes_str = format_metric(pkg.likes);
    let popularity_str = format_metric(pkg.popularity);

    view()
        .w_full()
        .min_w(px(0.0))
        .p_2p5()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(
                            move || -> SharedString {
                                if installed_version_in_scope(&name_icon, selected_scope())
                                    .is_some()
                                {
                                    icons::PACKAGE_CHECK.into()
                                } else {
                                    icons::PACKAGE.into()
                                }
                            },
                            13.5,
                            move || color(theme().primary),
                        ))
                        .child(
                            text(pkg_name.clone())
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(when(
                            move || {
                                installed_version_in_scope(&name_not_inst, selected_scope())
                                    .is_none()
                            },
                            {
                                let ver = pkg_ver.clone();
                                move || version_badge(format!("v{ver}"))
                            },
                        ))
                        .child(when(
                            move || {
                                installed_version_in_scope(&name_inst_cur, selected_scope())
                                    .is_some_and(|v| !is_version_updatable(&v, &ver_inst_cur))
                            },
                            {
                                let n = name_inst_cur_badge.clone();
                                move || {
                                    let n2 = n.clone();
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(badge_pill(
                                            tr("panels.ohpm_installed_badge"),
                                            move || AdaptiveColor::from(hsla(0.38, 0.52, 0.34, 1.0)),
                                        ))
                                        .child(version_badge(move || -> SharedString {
                                            installed_version_in_scope(&n2, selected_scope())
                                                .unwrap_or_default()
                                                .into()
                                        }))
                                }
                            },
                        ))
                        .child(when(
                            move || {
                                installed_version_in_scope(&name_inst_upd, selected_scope())
                                    .is_some_and(|v| is_version_updatable(&v, &ver_inst_upd))
                            },
                            {
                                let n = name_inst_upd_badge.clone();
                                let v = ver_inst_upd_badge.clone();
                                move || {
                                    let n2 = n.clone();
                                    let v2 = v.clone();
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(badge_pill(
                                            tr("panels.ohpm_updatable_badge"),
                                            move || theme().primary,
                                        ))
                                        .child(version_badge(move || -> SharedString {
                                            let inst = installed_version_in_scope(
                                                &n2,
                                                selected_scope(),
                                            )
                                            .unwrap_or_default();
                                            format!("{inst} -> {v2}").into()
                                        }))
                                }
                            },
                        )),
                ),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(lucide_icon(icons::HEART, 11.0, || {
                            hsla(0.96, 0.72, 0.64, 1.0)
                        }))
                        .child(
                            text(likes_str)
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(lucide_icon(icons::STAR, 11.0, || {
                            hsla(0.11, 0.78, 0.60, 1.0)
                        }))
                        .child(
                            text(popularity_str)
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .when(has_author, |v| v.child(version_badge(pkg.author_name.clone())))
                .when_some(org_badge, |v, org| v.child(version_badge(org)))
                .when(has_license, |v| v.child(version_badge(pkg.license.clone()))),
        )
        .when(has_desc, |v| {
            v.child(
                text(pkg.description.clone())
                    .w_full()
                    .min_w(px(0.0))
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().foreground),
            )
        })
        .when(has_keywords, |v| {
            let mut kw_row = view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1();
            for kw in keywords {
                kw_row = kw_row.child(
                    view()
                        .h(px(18.0))
                        .px_1p5()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(3.0))
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(lucide_icon(icons::TAG, 9.5, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(kw)
                                .text_size(px(10.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                );
            }
            v.child(kw_row)
        })
        .child(when(
            move || {
                let scope = selected_scope();
                installed_version_in_scope(&name_other_scope_check, scope).is_none()
                    && installed_version_other_scope(&name_other_scope_check, scope).is_some()
            },
            {
                let n = name_other_scope_label.clone();
                move || {
                    let n2 = n.clone();
                    text(move || -> SharedString {
                        let scope = selected_scope();
                        if let Some((other_scope, ver)) =
                            installed_version_other_scope(&n2, scope)
                        {
                            format!("{}: {ver}", other_scope.short_label()).into()
                        } else {
                            SharedString::default()
                        }
                    })
                    .w_full()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(10.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
                }
            },
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .pt_0p5()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(secondary_icon_button(
                    icons::EXTERNAL_LINK,
                    tr("panels.ohpm_view"),
                    move || {
                        store::ohpm_open_detail_url(name_for_view.clone(), pkg_id.clone());
                    },
                ))
                .child(when(
                    move || {
                        installed_version_in_scope(&check_not_installed, selected_scope()).is_none()
                    },
                    {
                        let n = name_for_install.clone();
                        let v = ver_for_install.clone();
                        move || {
                            let n2 = n.clone();
                            let v2 = v.clone();
                            primary_icon_button(
                                icons::PACKAGE_PLUS,
                                tr("panels.ohpm_install"),
                                move || {
                                    store::ohpm_install_or_update_scoped(
                                        selected_scope(),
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
                        installed_version_in_scope(&check_needs_update, selected_scope())
                            .is_some_and(|v| is_version_updatable(&v, &ver_needs_update))
                    },
                    {
                        let n = name_for_update.clone();
                        let v = ver_for_update.clone();
                        move || {
                            let n2 = n.clone();
                            let v2 = v.clone();
                            primary_icon_button(
                                icons::ARROW_UP,
                                tr("panels.ohpm_update"),
                                move || {
                                    store::ohpm_install_or_update_scoped(
                                        selected_scope(),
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
                        installed_version_in_scope(&check_is_installed, selected_scope()).is_some()
                    },
                    {
                        let n = name_for_remove.clone();
                        move || {
                            let n2 = n.clone();
                            secondary_icon_button(
                                icons::TRASH_2,
                                tr("panels.ohpm_remove"),
                                move || {
                                    store::ohpm_remove_dependency_scoped(
                                        selected_scope(),
                                        n2.clone(),
                                    );
                                },
                            )
                        }
                    },
                )),
        )
}

fn ohpm_pagination_bar() -> impl IntoElement {
    let prev_disabled = || !can_prev_page();
    let next_disabled = || !store::ohpm_can_next_page();

    view()
        .w_full()
        .min_w(px(0.0))
        .pt_1()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1p5()
        .child(
            button()
                .accessibility_label(tr("panels.ohpm_prev_page"))
                .disabled(prev_disabled)
                .on_press(store::ohpm_prev_page)
                .h(px(26.0))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.82))
                .style_when(prev_disabled, |s| s.opacity(0.45))
                .child(lucide_icon(icons::CHEVRON_LEFT, 12.5, move || {
                    color(theme().secondary_foreground)
                }))
                .child(
                    text(tr("panels.ohpm_prev_page"))
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().secondary_foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .child(when(store::ohpm_busy, || {
                    lucide_icon(icons::LOADER_2, 11.5, move || color(theme().primary))
                }))
                .child(
                    text(store::ohpm_page_summary)
                        .truncate()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            button()
                .accessibility_label(tr("panels.ohpm_next_page"))
                .disabled(next_disabled)
                .on_press(|| store::ohpm_search(true))
                .h(px(26.0))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(move || theme().radius)
                .bg(move || theme().secondary)
                .border_1()
                .border_color(move || theme().border)
                .hover(|s| s.bg(move || theme().accent))
                .active(|s| s.opacity(0.82))
                .style_when(next_disabled, |s| s.opacity(0.45))
                .child(
                    text(tr("panels.ohpm_next_page"))
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().secondary_foreground),
                )
                .child(lucide_icon(icons::CHEVRON_RIGHT, 12.5, move || {
                    color(theme().secondary_foreground)
                })),
        )
}

fn ohpm_installed_column() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3()
                .flex_col()
                .gap_1()
                .border_b_1()
                .border_color(move || theme().border)
                .child(section_header(
                    tr("panels.ohpm_installed"),
                    Some(
                        version_badge(move || -> SharedString {
                            let count = store::ohpm_active_module()
                                .map(|m| module_total_deps(&m))
                                .unwrap_or(0);
                            count.to_string().into()
                        })
                        .into_element(),
                    ),
                ))
                .child(
                    text(move || -> SharedString {
                        store::ohpm_active_module()
                            .map(|m| display_manifest_path(&m.oh_package_path))
                            .unwrap_or_else(|| nsh_core::t!("panels.ohpm_no_modules"))
                            .into()
                    })
                    .w_full()
                    .min_w(px(0.0))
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
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .p_3()
                        .flex_col()
                        .gap_2()
                        .child(when(
                            move || store::ohpm_active_module().is_none(),
                            || {
                                empty_state_card(
                                    icons::PACKAGE_X,
                                    tr("panels.ohpm_no_modules"),
                                    tr("panels.ohpm_refresh"),
                                )
                            },
                        ))
                        .child(when(
                            move || store::ohpm_active_module().is_some(),
                            || {
                                view()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .flex_col()
                                    .gap_2()
                                    .child(manual_add_form())
                                    .child(installed_filter_bar())
                                    .child(when(
                                        move || {
                                            store::ohpm_active_module()
                                                .is_some_and(|m| module_total_deps(&m) == 0)
                                                && local_state()
                                                    .with(|st| st.installed_filter.trim().is_empty())
                                        },
                                        || {
                                            empty_state_card(
                                                icons::PACKAGE,
                                                tr("panels.ohpm_no_deps"),
                                                tr("panels.ohpm_manual_pkg_placeholder"),
                                            )
                                        },
                                    ))
                                    .child(scope_deps_card(OhpmDepScope::Dependencies))
                                    .child(scope_deps_card(OhpmDepScope::DevDependencies))
                                    .child(scope_deps_card(OhpmDepScope::DynamicDependencies))
                            },
                        )),
                ),
        )
}

fn manual_add_form() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_2()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .gap_1p5()
        .child(section_header(
            move || -> SharedString { selected_scope().short_label().into() },
            Some(
                version_badge(move || -> SharedString {
                    store::ohpm_active_module()
                        .map(|m| m.module_name)
                        .unwrap_or_default()
                        .into()
                })
                .into_element(),
            ),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    input()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(28.0))
                        .px_2()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(move || local_state().with(|st| st.manual_pkg.clone()))
                        .on_change(move |val: &str| {
                            if local_state().with_untracked(|st| st.manual_pkg != val) {
                                let next = val.to_owned();
                                local_state().update(|st| st.manual_pkg = next);
                            }
                        })
                        .on_submit(move |val: &str| {
                            let next = val.to_owned();
                            local_state().update(|st| st.manual_pkg = next);
                            submit_manual_add();
                        })
                        .placeholder(tr_string("panels.ohpm_manual_pkg_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(12.0))
                        .text_color(move || theme().foreground),
                )
                .child(
                    input()
                        .w(px(76.0))
                        .flex_shrink_0()
                        .h(px(28.0))
                        .px_2()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(move || local_state().with(|st| st.manual_ver.clone()))
                        .on_change(move |val: &str| {
                            if local_state().with_untracked(|st| st.manual_ver != val) {
                                let next = val.to_owned();
                                local_state().update(|st| st.manual_ver = next);
                            }
                        })
                        .on_submit(move |val: &str| {
                            let next = val.to_owned();
                            local_state().update(|st| st.manual_ver = next);
                            submit_manual_add();
                        })
                        .placeholder(tr_string("panels.ohpm_manual_ver_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(12.0))
                        .text_color(move || theme().foreground),
                )
                .child(primary_icon_button(
                    icons::PLUS,
                    tr("panels.ohpm_add_btn"),
                    submit_manual_add,
                )),
        )
}

fn installed_filter_bar() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .h(px(28.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || theme().border)
        .child(lucide_icon(icons::LIST_FILTER, 12.5, move || {
            color(theme().muted_foreground)
        }))
        .child(
            input()
                .flex_1()
                .min_w(px(0.0))
                .h(px(24.0))
                .value(move || local_state().with(|st| st.installed_filter.clone()))
                .on_change(move |val: &str| {
                    if local_state().with_untracked(|st| st.installed_filter != val) {
                        let next = val.to_owned();
                        local_state().update(|st| st.installed_filter = next);
                    }
                })
                .placeholder(tr_string("panels.ohpm_filter_installed"))
                .placeholder_color(|| color(theme().muted_foreground))
                .caret_color(|| color(theme().primary))
                .text_size(px(12.0))
                .text_color(move || theme().foreground),
        )
        .child(when(
            move || !local_state().with(|st| st.installed_filter.is_empty()),
            || {
                button()
                    .accessibility_label(tr("panels.ohpm_clear_search"))
                    .on_press(|| {
                        local_state().update(|st| st.installed_filter.clear());
                    })
                    .w(px(18.0))
                    .h(px(18.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .active(|s| s.opacity(0.8))
                    .child(lucide_icon(icons::X, 11.0, move || {
                        color(theme().muted_foreground)
                    }))
            },
        ))
}

fn scope_deps_card(scope: OhpmDepScope) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_2()
        .rounded(move || theme().radius)
        .bg(move || theme().background)
        .border_1()
        .border_color(move || {
            if selected_scope() == scope {
                theme().primary
            } else {
                theme().border
            }
        })
        .flex_col()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    button()
                        .selected(move || selected_scope() == scope)
                        .on_press(move || set_selected_scope(scope))
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .justify_start()
                        .gap_1p5()
                        .rounded(px(4.0))
                        .py_0p5()
                        .hover(|s| s.opacity(0.9))
                        .child(badge_pill(
                            scope.short_label(),
                            move || {
                                if selected_scope() == scope {
                                    theme().primary
                                } else {
                                    theme().secondary
                                }
                            },
                        ))
                        .child(version_badge(move || -> SharedString {
                            let filtered = filtered_scope_deps(scope).len();
                            let total = store::ohpm_active_module()
                                .map(|m| module_deps_for_scope(&m, scope).len())
                                .unwrap_or(0);
                            if filtered != total {
                                format!("{filtered}/{total}").into()
                            } else {
                                total.to_string().into()
                            }
                        })),
                )
                .child(icon_button(
                    icons::FILE_CODE,
                    tr("panels.ohpm_open_manifest"),
                    || false,
                    open_active_manifest,
                )),
        )
        .child(when(
            move || filtered_scope_deps(scope).is_empty(),
            || {
                text(tr("panels.ohpm_scope_empty"))
                    .w_full()
                    .min_w(px(0.0))
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(each(
            move || filtered_scope_deps(scope),
            move |(name, ver)| format!("{}:{name}@{ver}", scope.short_label()),
            move |item, _| {
                let (dep_name, dep_ver) = item.get_untracked();
                let name_for_remove = dep_name.clone();
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().card)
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
                            .gap_1()
                            .child(
                                text(dep_name.clone())
                                    .w_full()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.0))
                                    .line_height(LineHeight::Normal)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .child(version_badge(dep_ver.clone()))
                                    .child(version_badge(scope.short_label())),
                            ),
                    )
                    .child(secondary_icon_button(
                        icons::TRASH_2,
                        tr("panels.ohpm_remove"),
                        move || {
                            store::ohpm_remove_dependency_scoped(scope, name_for_remove.clone());
                        },
                    ))
            },
        ))
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    #[test]
    fn version_comparison_and_metric_helpers_behave_accurately() {
        assert!(!is_version_updatable("^2.2.4", "2.2.4"));
        assert!(!is_version_updatable("~2.2.4", "2.2.4"));
        assert!(!is_version_updatable("2.2.4", "2.2.4"));
        assert!(!is_version_updatable("latest", "2.2.4"));
        assert!(!is_version_updatable("file:../shared", "1.0.0"));
        assert!(is_version_updatable("^2.1.0", "2.2.4"));
        assert!(is_version_updatable("1.0.0", "1.2.0"));

        assert_eq!(format_metric(-3), "0");
        assert_eq!(format_metric(120), "120");
        assert_eq!(format_metric(9999), "9999");
        assert_eq!(format_metric(12_500), "12.5k");

        assert_eq!(parse_page_from_summary(""), 1);
        assert_eq!(parse_page_from_summary("25 · 1/3"), 1);
        assert_eq!(parse_page_from_summary("25 · 2/3"), 2);
        let sample_pkg = OhpmRegistryPackage {
            id: Some("101".to_owned()),
            name: "@ohos/axios".to_owned(),
            description: "HTTP client".to_owned(),
            org: Some("openharmony-sig".to_owned()),
            author_name: "openharmony-sig".to_owned(),
            latest_version: "2.2.4".to_owned(),
            license: "MIT".to_owned(),
            keywords: vec!["http".to_owned()],
            likes: 120,
            popularity: 9999,
        };
        assert_eq!(sample_pkg.name, "@ohos/axios");

        let sample_mod = OhpmModuleDeps {
            module_name: "entry".to_owned(),
            oh_package_path: Path::new("/tmp/app/entry/oh-package.json5").to_path_buf(),
            package_dir: Path::new("/tmp/app/entry").to_path_buf(),
            dependencies: vec![("@ohos/axios".to_owned(), "^2.2.4".to_owned())],
            dev_dependencies: vec![("@ohos/hypium".to_owned(), "1.0.19".to_owned())],
            dynamic_dependencies: vec![],
        };
        assert_eq!(module_total_deps(&sample_mod), 2);
        assert_eq!(
            module_deps_for_scope(&sample_mod, OhpmDepScope::DevDependencies).len(),
            1
        );
    }

    #[component]
    fn OhpmWindowHost() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        let _poll = set_interval(
            std::time::Duration::from_millis(20),
            store::poll_runtime_streams,
        );
        view()
            .w(px(900.0))
            .h(px(620.0))
            .flex_col()
            .child(text(move || format!("scope={:?}", selected_scope())).text_size(px(10.0)))
            .child(ohpm_window_content())
    }

    #[component]
    fn OhpmCardShowcaseHost() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        let pkg = OhpmRegistryPackage {
            id: Some("101".to_owned()),
            name: "@ohos/axios".to_owned(),
            description: "Promise based HTTP client for OpenHarmony".to_owned(),
            org: Some("openharmony-sig".to_owned()),
            author_name: "openharmony-sig".to_owned(),
            latest_version: "2.2.4".to_owned(),
            license: "MIT".to_owned(),
            keywords: vec!["http".to_owned(), "axios".to_owned()],
            likes: 120,
            popularity: 9999,
        };
        scroll()
            .w(px(330.0))
            .h_full()
            .bg(move || theme().card)
            .child(
                view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .gap_2()
                    .child(ohpm_package_card(pkg))
                    .child(ohpm_pagination_bar()),
            )
    }

    #[test]
    fn ohpm_window_renders_two_columns_and_switches_scopes_in_headless() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(640.0)),
            ..EngineConfig::new(Root::of::<OhpmWindowHost>())
        })
        .expect("headless ohpm window should start");

        app.wait_for("在线仓库")?;
        app.wait_for("已安装依赖")?;
        app.wait_for("@ohos/axios")?;
        app.wait_for("@ohos/lottie")?;
        app.wait_for("dayjs")?;
        app.wait_for("@ohos/crypto-js")?;
        app.wait_for("工作区内未检测到 oh-package.json5 模块")?;

        // Verify quick search chip stays inside the online left column.
        let axios_chip = app
            .screen()
            .layout("@ohos/axios")?
            .ok_or_else(|| "@ohos/axios chip should have layout".to_owned())?;
        assert!(
            axios_chip.bounds.origin.x + axios_chip.bounds.size.width <= Points(560.0),
            "quick chip should fit inside online column: {:?}",
            axios_chip.bounds
        );

        // Verify scope switching & custom host toggle work cleanly.
        app.wait_for("scope=Dependencies")?;
        app.press("devDependencies")?;
        app.wait_for("scope=DevDependencies")?;
        app.press("dynamicDependencies")?;
        app.wait_for("scope=DynamicDependencies")?;
        app.press("dependencies")?;
        app.wait_for("scope=Dependencies")?;

        app.press("使用自定义私有仓库地址")?;
        app.press("@ohos/axios")?;
        app.wait_for("@ohos/axios")?;
        Ok(())
    }

    #[test]
    fn ohpm_package_card_and_pagination_render_metrics_and_actions() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(400.0), Points(680.0)),
            ..EngineConfig::new(Root::of::<OhpmCardShowcaseHost>())
        })
        .expect("headless ohpm card showcase should start");

        app.wait_for("@ohos/axios")?;
        app.wait_for("v2.2.4")?;
        app.wait_for("120")?;
        app.wait_for("9999")?;
        app.wait_for("openharmony-sig")?;
        app.wait_for("MIT")?;
        app.wait_for("http")?;
        app.wait_for("Promise based HTTP client for OpenHarmony")?;
        app.wait_for("查看")?;
        app.wait_for("安装")?;
        app.wait_for("下一页")?;

        let card_btn = app
            .screen()
            .layout("安装")?
            .ok_or_else(|| "Install button should have layout".to_owned())?;
        assert!(
            card_btn.bounds.origin.x + card_btn.bounds.size.width <= Points(330.0),
            "card action button should not overflow 330pt panel width: {:?}",
            card_btn.bounds
        );
        Ok(())
    }
}
