//! 独立 OHPM 包管理窗口（双栏宽屏布局，参考 `dove-ohos/ohpm_dashboard`）。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::store` / `open-deveco-core` 抽象与后端交互，不直接调用 `ohpm` CLI；
//! - 顶部：模块快速切换条、`oh-package.json5` 打开入口、`ohpm-core install` 执行按钮与 Scope 作用域选择器；
//! - 左侧：在线仓库关键词检索、快捷热门包标签、自定义私服地址、富信息包卡片与上下分页；
//! - 右侧：手动添加依赖表单、已安装依赖实时过滤与按 `OhpmDepScope` 分组管理。

mod detail;
mod graph;
mod tools;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::prelude::*;
use open_deveco_core::{OhpmDepScope, OhpmModuleDeps, OhpmRegistryPackage};

use crate::controls::{
    badge_pill, button, context_menu_action, context_submenu, empty_state_card, field_frame,
    hint_tooltip, icon_button, inline_input, lucide_icon, menu_divider, popup, popup_menu,
    primary_button, primary_icon_button, scope_chip, secondary_button, secondary_icon_button,
    section_header, state_checkbox, text_field, version_badge,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store;
use crate::store::dock::{Mode, Slot, Tool};

use super::{tool_window, track_tool_focus};

const QUICK_SEARCH_PACKAGES: [&str; 4] =
    ["@ohos/axios", "@ohos/lottie", "dayjs", "@ohos/crypto-js"];

#[derive(Clone, Default)]
struct OhpmWindowLocalState {
    graph: bool,
    selected_scope: OhpmDepScope,
    manual_pkg: String,
    manual_ver: String,
    installed_filter: String,
    categories_open: bool,
    expanded_categories: BTreeSet<String>,
}

fn local_state() -> Signal<OhpmWindowLocalState> {
    crate::projects::local::<OhpmWindowLocalState>()
}

pub(crate) fn reset_workspace() {
    local_state().set(Default::default());
    pending_removal().set(None);
    store::reset_ohpm_search_error();
    graph::reset_workspace();
    detail::reset();
    store::ohpm_tools::reset();
}

#[derive(Clone)]
struct Removal {
    anchor: ElementRef,
    root: PathBuf,
    manifest: PathBuf,
    module: String,
    scope: OhpmDepScope,
    name: String,
    version: String,
}

fn pending_removal() -> Signal<Option<Removal>> {
    crate::projects::local::<Option<Removal>>()
}

fn cancel_removal() {
    let pending = pending_removal().get_untracked();
    pending_removal().set(None);
    if let Some(p) = pending {
        crate::projects::after_render(move || p.anchor.focus());
    }
}

fn confirm_removal() {
    let Some(pending) = pending_removal().get_untracked() else {
        return;
    };
    pending_removal().set(None);
    if !package_actions_disabled()
        && pending.root == store::current_project_root()
        && store::ohpm_active_module().is_some_and(|module| {
            module.oh_package_path == pending.manifest
                && module_deps_for_scope(&module, pending.scope)
                    .iter()
                    .any(|(name, version)| name == &pending.name && version == &pending.version)
        })
    {
        store::ohpm_remove_dependency_scoped(pending.scope, pending.name);
    }
}

fn removal_button(name: String, scope: OhpmDepScope, source: &str) -> impl IntoElement {
    let anchor = element_ref();
    let id = format!("ohpm.remove.{source}.{}.{name}", scope.short_label());
    secondary_icon_button(Lucide::Trash, tr("panels.ohpm_remove"), move || {
        if !package_actions_disabled()
            && let Some(module) = store::ohpm_active_module()
            && let Some(version) = installed_version_in_scope(&name, scope)
        {
            pending_removal().set(Some(Removal {
                anchor,
                root: store::current_project_root(),
                manifest: module.oh_package_path,
                module: module.module_name,
                scope,
                name: name.clone(),
                version,
            }));
        }
    })
    .element_ref(&anchor)
    .test_id(&id)
    .disabled(package_actions_disabled)
}

fn confirmation(pending: Removal) -> impl IntoElement {
    let owner = crate::plugins::app_owner();
    let prompt = nsh_core::t!(
        "panels.ohpm_remove_confirm",
        package = pending.name,
        module = pending.module,
        scope = tr(scope_i18n_key(pending.scope))()
    );
    crate::controls::modal_backdrop(
        tr("modals.delete_title"),
        crate::controls::modal_shell(420.)
            .child(text(tr("modals.delete_title")).font_weight(FontWeight::SEMIBOLD))
            .child(text(prompt).w_full().text_size(px(13.)))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        crate::controls::secondary_button(tr("modals.cancel"), move || {
                            owner.run(cancel_removal)
                        })
                        .test_id("ohpm.cancel-remove"),
                    )
                    .child(
                        primary_button(tr("panels.ohpm_remove"), move || {
                            owner.run(confirm_removal)
                        })
                        .test_id("ohpm.confirm-remove")
                        .disabled(|| store::build_busy() || store::ohpm_busy()),
                    ),
            ),
    )
}

fn selected_scope() -> OhpmDepScope {
    local_state().with(|st| st.selected_scope)
}

#[cfg(test)]
pub(crate) fn selected_scope_for_test() -> OhpmDepScope {
    selected_scope()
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
    module.dependencies.len() + module.dev_dependencies.len() + module.dynamic_dependencies.len()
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
    // Only a single full version has a meaningful lower bound here.
    // Composite ranges, aliases, local paths and dist-tags have no unambiguous upgrade.
    fn parse(raw: &str) -> Option<semver::Version> {
        let raw = raw.trim();
        semver::Version::parse(raw.strip_prefix('v').unwrap_or(raw)).ok()
    }
    let installed = installed.trim();
    let installed = installed.strip_prefix(['^', '~', '=']).unwrap_or(installed);
    match (parse(installed), parse(latest)) {
        (Some(installed), Some(latest)) => latest.cmp_precedence(&installed).is_gt(),
        _ => false,
    }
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
    if let Some(rel_str) = open_deveco_core::path::to_posix_rel_path(&root, path) {
        if rel_str.is_empty() {
            "oh-package.json5".to_owned()
        } else {
            rel_str
        }
    } else {
        path.display().to_string()
    }
}

fn open_active_manifest() {
    if let Some(module) = store::ohpm_active_module() {
        store::open_tab_by_path(&module.oh_package_path);
    }
}

fn package_job_busy() -> bool {
    store::activity() == Some(store::Activity::Packages)
}

fn package_actions_disabled() -> bool {
    store::ohpm_busy()
        || store::build_busy()
        || store::ohpm_active_module().is_none()
        || pending_removal().with(Option::is_some)
        || store::pending_registry().is_some()
}

fn package_source_action_hint(hint_key: &'static str, source: &str) -> SharedString {
    if store::ohpm_active_module().is_none() {
        tr("panels.ohpm_no_modules")()
    } else if store::ohpm_busy() || store::build_busy() {
        tr("panels.ohpm_task_busy")()
    } else {
        nsh_core::t!(hint_key, source = source).into()
    }
}

fn manual_add_hint() -> SharedString {
    let source = store::ohpm_active_registry_source();
    package_source_action_hint("panels.ohpm_manual_add_source_hint", &source)
}

fn manual_version_hint_text() -> SharedString {
    let (pkg, ver) = local_state().with(|st| (st.manual_pkg.clone(), st.manual_ver.clone()));
    let pkg_trimmed = pkg.trim();
    if pkg_trimmed.is_empty() {
        return tr("panels.ohpm_manual_ver_hint")();
    }
    let ver_trimmed = ver.trim();
    let effective = if ver_trimmed.is_empty() {
        "latest"
    } else {
        ver_trimmed
    };
    let spec = format!("{pkg_trimmed}@{effective}");
    nsh_core::t!("panels.ohpm_manual_spec_preview", spec = spec).into()
}

fn registry_confirmation_modal(pending: store::PendingRegistry) -> impl IntoElement {
    crate::modals::dismiss_on_escape(|| store::confirm_registry(false));
    let custom = !store::is_default_registry(&pending.source);
    let has_pkg = !pending.package.trim().is_empty();
    crate::controls::modal_backdrop(
        tr("errors.registry"),
        crate::controls::modal_shell(460.)
            .test_id("ohpm.registry-confirm")
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(
                        if custom {
                            Lucide::Server
                        } else {
                            Lucide::Globe
                        },
                        15.,
                        move || color(theme().ring),
                    ))
                    .child(
                        text(tr("errors.registry"))
                            .flex_1()
                            .min_w(px(0.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(move || theme().foreground),
                    ),
            )
            .child(
                text(tr("kit.registry"))
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(13.))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().foreground),
            )
            .child(
                view()
                    .w_full()
                    .p_2p5()
                    .rounded(move || theme().radius)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .gap_1p5()
                    .when(has_pkg, |v| {
                        let pkg = pending.package.clone();
                        let scope = pending.scope;
                        v.child(
                            view()
                                .test_id("ohpm.registry-confirm-package")
                                .w_full()
                                .min_w(px(0.))
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(lucide_icon(Lucide::Package, 12.5, move || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(pkg)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .when_some(scope, |row, sc| {
                                    row.child(version_badge(sc.short_label()))
                                }),
                        )
                    })
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.))
                            .flex_row()
                            .items_start()
                            .gap_1p5()
                            .child(lucide_icon(
                                if custom {
                                    Lucide::Server
                                } else {
                                    Lucide::Globe
                                },
                                12.5,
                                move || color(theme().ring),
                            ))
                            .child(
                                text(SharedString::from(pending.source))
                                    .test_id("ohpm.registry-confirm-source")
                                    .flex_1()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(12.))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().foreground),
                            ),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        crate::controls::secondary_button(tr("kit.cancel"), || {
                            store::confirm_registry(false)
                        })
                        .test_id("ohpm.registry-confirm-cancel"),
                    )
                    .child(
                        primary_button(tr("kit.add_registry"), || store::confirm_registry(true))
                            .test_id("ohpm.registry-confirm-approve")
                            .disabled(|| store::ohpm_busy() || store::build_busy()),
                    ),
            ),
    )
}

fn submit_manual_add() {
    if package_actions_disabled() {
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
    store::ohpm_install_or_update_scoped(scope, pkg_trimmed, ver);
    if store::activity() == Some(store::Activity::Packages) {
        local_state().update(|st| {
            st.manual_pkg.clear();
            st.manual_ver.clear();
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeEmptyKind {
    Unconfigured,
    NoFilterMatches,
}

fn scope_total_count(scope: OhpmDepScope) -> usize {
    store::ohpm_active_module()
        .map(|m| module_deps_for_scope(&m, scope).len())
        .unwrap_or(0)
}

fn scope_count_label(filtered: usize, total: usize) -> SharedString {
    if filtered != total {
        format!("{filtered}/{total}").into()
    } else {
        total.to_string().into()
    }
}

fn scope_empty_state(filtered: usize, total: usize) -> Option<ScopeEmptyKind> {
    if filtered > 0 {
        return None;
    }
    if total == 0 {
        Some(ScopeEmptyKind::Unconfigured)
    } else {
        Some(ScopeEmptyKind::NoFilterMatches)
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

const TOOL_MODES: [(Mode, &str); 5] = [
    (Mode::Dock, "dock.pinned"),
    (Mode::DockUnpinned, "dock.unpinned"),
    (Mode::Undock, "dock.undock"),
    (Mode::Float, "dock.float"),
    (Mode::Window, "dock.window"),
];
const TOOL_SLOTS: [(Slot, &str); 6] = [
    (Slot::LeftTop, "dock.left_top"),
    (Slot::LeftBottom, "dock.left_bottom"),
    (Slot::BottomLeft, "dock.bottom_left"),
    (Slot::BottomRight, "dock.bottom_right"),
    (Slot::RightBottom, "dock.right_bottom"),
    (Slot::RightTop, "dock.right_top"),
];

fn panel_focus() -> (ElementRef, Signal<bool>) {
    let root = element_ref();
    let focused = signal(false);
    root.on_focus_in(move || focused.set(true));
    root.on_focus_out(move || focused.set(false));
    (root, focused)
}

fn focus_editor() {
    if let Some((_, editor)) = crate::editor::editing::target().api() {
        editor.focus();
    }
}

fn dismiss() {
    if pending_removal().with_untracked(Option::is_some) {
        cancel_removal();
    } else if store::pending_registry().is_some() {
        store::confirm_registry(false);
    } else if tools::visible() {
        tools::escape();
    } else {
        let docked = Tool::Ohpm.mode().is_docked();
        store::set_ohpm_window_open(false);
        if docked {
            focus_editor();
        }
    }
}

fn hide_button() -> impl IntoElement {
    icon_button(
        Lucide::Minus,
        tr("ohpm_index.hide"),
        || false,
        store::hide_ohpm_window,
    )
    .test_id("ohpm.hide")
}

fn dock_button() -> impl IntoElement {
    icon_button(
        Lucide::PanelBottom,
        tr("ohpm_index.dock"),
        move || Tool::Ohpm.mode().is_docked(),
        store::dock_ohpm_index,
    )
    .test_id("ohpm.dock")
}

fn options_menu() -> impl IntoElement {
    let tool = Tool::Ohpm;
    let label = tr("ohpm_index.options");
    let pin = if store::stripe_tool_pinned(tool.key()) {
        tr("stripe.unpin")
    } else {
        tr("stripe.pin")
    };
    let mut menu = popup_menu().trigger(
        view()
            .test_id("ohpm.options")
            .w(px(26.))
            .h(px(26.))
            .flex_shrink_0()
            .accessible(true)
            .label(label)
            .focusable(true)
            .cursor_pointer()
            .items_center()
            .justify_center()
            .rounded(move || theme().radius)
            .hover(|s| s.bg(move || theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(move || theme().ring))
            .tooltip(hint_tooltip(label))
            .child(lucide_icon(Lucide::EllipsisVertical, 15., move || {
                color(theme().sidebar_foreground)
            })),
    );
    menu = menu.child(context_menu_action(
        Some(Lucide::PanelBottom),
        tr("ohpm_index.dock"),
        None,
        move || tool.mode() == Mode::Dock,
        move || tool.set_mode(Mode::Dock),
    ));
    menu = menu.child(context_submenu(
        None,
        tr("stripe.view_mode"),
        TOOL_MODES.map(|(mode, key)| {
            context_menu_action(
                None,
                tr(key),
                None,
                move || tool.mode() == mode,
                move || tool.set_mode(mode),
            )
            .into_element()
        }),
    ));
    menu = menu.child(context_submenu(
        None,
        tr("stripe.move_to"),
        TOOL_SLOTS.map(|(slot, key)| {
            context_menu_action(
                None,
                tr(key),
                None,
                move || tool.slot() == slot,
                move || tool.move_to(slot),
            )
            .into_element()
        }),
    ));
    menu = menu
        .child(crate::panels::maximize_context_menu_item(tool))
        .child(menu_divider())
        .child(context_menu_action(
            Some(Lucide::Pin),
            pin,
            None,
            || false,
            move || store::toggle_stripe_pin(tool.key()),
        ))
        .child(menu_divider())
        .child(context_menu_action(
            Some(Lucide::Minus),
            tr("ohpm_index.hide"),
            None,
            || false,
            store::hide_ohpm_window,
        ));
    menu
}

fn docked_header() -> impl IntoElement {
    crate::panels::on_header_double_click(
        view()
            .test_id("ohpm.tool-header")
            .w_full()
            .min_w(px(0.))
            .h(move || px(crate::theme::display::dock_header_height()))
            .flex_shrink_0()
            .px_2()
            .flex_row()
            .items_center()
            .gap_1()
            .bg(|| theme().sidebar)
            .border_b_1()
            .border_color(|| theme().border),
    )
    .child(crate::controls::tool_title(Lucide::Package, tr("tabs.ohpm")).flex_1())
    .child(options_menu())
    .child(hide_button())
}

fn window_header(dockable: bool) -> impl IntoElement {
    crate::controls::viewport::title_bar(34.)
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .test_id("ohpm.window-title")
                .w_full()
                .h_full()
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .on_press(move |event: &PressEvent| {
                    if dockable && event.clicks == 2 {
                        crate::store::dock::toggle_maximize_tool(Tool::Ohpm);
                    }
                })
                .focusable(false)
                .child(crate::controls::tool_title(Lucide::Package, tr("tabs.ohpm")).flex_1())
                .children(dockable.then(dock_button))
                .children(dockable.then(options_menu))
                .child(hide_button()),
        )
}

/// Docked OHPM Index tool: the standalone window's contents inside a dock slot.
pub(crate) fn panel() -> impl IntoElement {
    view()
        .test_id("ohpm.tool")
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(docked_header())
        .child(ohpm_window_content())
}

fn standalone_body(dockable: bool) -> impl IntoElement {
    track_tool_focus("tabs.ohpm");
    crate::controls::isolate_floating_menus();
    view()
        .test_id("ohpm.window")
        .relative()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(window_header(dockable))
        .child(ohpm_window_content())
        .child(crate::controls::floating_context_menu_layer())
}

/// Desktop detached OHPM Index window (floating panel or separate window).
pub(crate) fn detached_window(mode: Mode) -> nsh_core::element::desktop::Window {
    let tool = Tool::Ohpm;
    let kind = if matches!(mode, Mode::Float | Mode::Undock) {
        WindowKind::Panel
    } else {
        WindowKind::Normal
    };
    tool_window(
        tool.key(),
        kind,
        (1024.0, 684.0),
        tr_string("tabs.ohpm"),
        move || tool.visible() && tool.mode() == mode,
        move |open| {
            if !open && tool.mode() == mode && tool.visible() {
                tool.set_mode(Mode::Dock);
            }
        },
        move || standalone_body(true),
    )
}

/// Standalone or inline OHPM Index host used on the Welcome screen and embedded hosts.
pub fn ohpm_window() -> impl IntoElement {
    tool_window(
        "open-deveco-ohpm",
        WindowKind::Normal,
        (1024.0, 684.0),
        tr_string("tabs.ohpm"),
        move || Tool::Ohpm.visible(),
        move |open| {
            if !open {
                store::set_ohpm_window_open(false);
            }
        },
        move || standalone_body(false),
    )
}

fn ohpm_window_content() -> impl IntoElement {
    let pending = pending_removal();
    cleanup(move || pending.set(None));
    let (root, focused) = panel_focus();
    let inline = super::inline_host();
    effect(move || {
        // The embedded host itself counts as an inline tool in modals::is_open;
        // it still owns Escape while the OHPM layer is on top.
        let covered = store::ohpm_detail::visible()
            || store::pending_registry().is_some()
            || local_state().with(|s| s.categories_open)
            || (!inline && crate::modals::is_open());
        let active = inline
            || focused.get()
            || super::tool_focused("tabs.ohpm")
            || pending_removal().with(Option::is_some)
            || store::pending_registry().is_some()
            || tools::visible();
        if !covered && active {
            crate::modals::dismiss_on_escape(dismiss);
        }
    });
    untracked(store::ohpm_ensure_initial_search);

    view()
        .element_ref(&root)
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            view()
                .w_full()
                .flex_row()
                .px_3()
                .py_1()
                .gap_2()
                .child(scope_chip(
                    tr("ohgraph.packages"),
                    || !graph::visible() && !tools::visible(),
                    || {
                        tools::hide();
                        graph::show(false)
                    },
                ))
                .child(scope_chip(
                    tr("ohgraph.title"),
                    || graph::visible() && !tools::visible(),
                    || {
                        tools::hide();
                        graph::show(true)
                    },
                ))
                .child(
                    scope_chip(tr("ohpm_tools.title"), tools::visible, tools::show)
                        .test_id("ohpm.tools"),
                ),
        )
        .child(when(
            || !graph::visible() && !tools::visible(),
            ohpm_top_toolbar,
        ))
        .child(status_notice_banner())
        .child(crate::controls::viewport::horizontal(
            660.,
            when(tools::visible, tools::body)
                .otherwise(|| when(graph::visible, graph::body).otherwise(package_columns)),
        ))
        .child(dynamic(move || pending.get().map(confirmation)))
        .child(when(store::ohpm_detail::visible, detail::modal))
        .child(dynamic(|| {
            store::pending_registry_details()
                .map(|pending| registry_confirmation_modal(pending).into_element())
        }))
}

fn package_columns() -> impl IntoElement {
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
                        .size(px(390.0))
                        .size_range(px(280.0)..px(560.0))
                        .child(ohpm_installed_column()),
                ),
        )
}

fn compact_toolbar_button(
    test_id: &'static str,
    icon: Lucide,
    label_key: &'static str,
    primary: bool,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let action = if primary {
        primary_icon_button(icon, tr(label_key), on_press)
    } else {
        secondary_icon_button(icon, tr(label_key), on_press)
    };
    action
        .test_id(test_id)
        .accessibility_label(tr(label_key))
        .tooltip(hint_tooltip(tr(label_key)))
        .disabled(disabled)
        .h(px(26.0))
        .gap_1()
        .style_when(disabled, |s| s.opacity(0.45))
}

fn ohpm_top_toolbar() -> impl IntoElement {
    let narrow = signal(false);
    view()
        .w_full()
        .min_w(px(0.0))
        .px_3()
        .py_2()
        .flex_col()
        .gap_1p5()
        .flex_shrink_0()
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        // 第一行：模块切换条 + 打开清单 + 执行 ohpm-core install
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
                                    .child(lucide_icon(Lucide::PackageX, 13.5, move || {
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
                                scroll().horizontal().flex_1().min_w(px(0.0)).child(
                                    view().flex_row().items_center().gap_1().child(each(
                                        move || {
                                            store::ohpm_modules()
                                                .into_iter()
                                                .enumerate()
                                                .collect::<Vec<_>>()
                                        },
                                        |(idx, m)| {
                                            format!("{}:{}", idx, m.oh_package_path.display())
                                        },
                                        |item, _| {
                                            let (idx, mod_info) = item.get_untracked();
                                            let pkg_path = mod_info.oh_package_path.clone();
                                            view().flex_shrink_0().child(
                                                scope_chip(
                                                    move || -> SharedString {
                                                        let (_, m) = item.get();
                                                        let total = module_total_deps(&m);
                                                        format!("{} ({total})", m.module_name)
                                                            .into()
                                                    },
                                                    move || {
                                                        store::ohpm_active_module().is_some_and(
                                                            |active| {
                                                                active.oh_package_path == pkg_path
                                                            },
                                                        )
                                                    },
                                                    move || store::ohpm_select_module(idx),
                                                )
                                                .test_id(&format!("ohpm.module.{idx}")),
                                            )
                                        },
                                    )),
                                )
                            },
                        ))
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("panels.ohpm_refresh"),
                                || false,
                                store::refresh_ohpm_modules,
                            )
                            .test_id("ohpm.refresh-modules")
                            .disabled(store::ohpm_busy),
                        ),
                )
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(compact_toolbar_button(
                            "ohpm.open-manifest",
                            Lucide::FileText,
                            "panels.ohpm_open_manifest",
                            false,
                            || store::ohpm_active_module().is_none(),
                            open_active_manifest,
                        ))
                        .child(compact_toolbar_button(
                            "ohpm.run-install",
                            Lucide::Download,
                            "panels.ohpm_run_install",
                            true,
                            package_actions_disabled,
                            store::ohpm_run_install_active,
                        ))
                        .child(compact_toolbar_button(
                            "ohpm.update-module",
                            Lucide::RefreshCw,
                            "panels.ohpm_update_module",
                            false,
                            package_actions_disabled,
                            store::ohpm_update_active,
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
                .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 780.))
                .child(
                    when(
                        move || narrow.get(),
                        || {
                            crate::controls::compact_select(
                                "ohpm-scope",
                                "inline.scope",
                                196.,
                                OhpmDepScope::ALL.map(|s| (s, scope_i18n_key(s))),
                                selected_scope,
                                set_selected_scope,
                            )
                        },
                    )
                    .otherwise(scope_selector_bar),
                )
                .child(when(
                    move || store::ohpm_active_module().is_some(),
                    || {
                        view()
                            .flex_shrink_0()
                            .max_w(px(320.0))
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .tooltip(hint_tooltip(move || -> SharedString {
                                store::ohpm_active_module()
                                    .map(|m| m.oh_package_path.display().to_string())
                                    .unwrap_or_default()
                                    .into()
                            }))
                            .child(crate::controls::semantic_icon(
                                crate::icons::file_icon_for_path("oh-package.json5", None),
                                14.,
                            ))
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
    let mut chips = view().flex_row().flex_wrap().items_center().gap_1();

    for scope in OhpmDepScope::ALL {
        chips = chips.child(
            scope_chip(
                tr(scope_i18n_key(scope)),
                move || selected_scope() == scope,
                move || set_selected_scope(scope),
            )
            .test_id(&format!("ohpm.scope.{}", scope.short_label())),
        );
    }
    chips
}

fn status_notice_banner() -> impl IntoElement {
    view()
        .flex_shrink_0()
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
                        .child(crate::controls::spinner_icon(13.0, move || {
                            color(theme().ring)
                        }))
                        .child(
                            text(move || -> SharedString {
                                if store::activity() == Some(store::Activity::Packages)
                                    && store::cancelling()
                                {
                                    return store::progress_label();
                                }
                                store::ohpm_notice()
                                    .unwrap_or_else(|| nsh_core::t!("status.ohpm_searching").into())
                            })
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground),
                        )
                        .child(when(
                            || store::activity() == Some(store::Activity::Packages),
                            || {
                                secondary_icon_button(
                                    Lucide::Square,
                                    tr("panels.build_cancel"),
                                    store::cancel_active_build,
                                )
                                .disabled(store::cancelling)
                            },
                        )),
                )
        }))
        .child(when(
            move || !store::ohpm_busy() && store::ohpm_search_error().is_some(),
            || {
                view()
                    .test_id("ohpm.error")
                    .w_full()
                    .min_w(px(0.0))
                    .px_3()
                    .py_1p5()
                    .bg(move || theme().destructive.opacity(0.08))
                    .border_b_1()
                    .border_color(move || theme().destructive.opacity(0.45))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(
                        Lucide::CircleExclamationPoint,
                        12.5,
                        move || color(theme().destructive),
                    ))
                    .child(
                        text(move || store::ohpm_search_error().unwrap_or_default())
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive),
                    )
                    .child(
                        secondary_button(tr("panels.ohpm_retry"), || store::ohpm_search(false))
                            .test_id("ohpm.retry"),
                    )
            },
        ))
        .child(when(
            move || {
                !store::ohpm_busy()
                    && store::ohpm_notice().is_some()
                    && store::ohpm_search_error().is_none()
            },
            || {
                view()
                    .test_id("ohpm.notice")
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
                    .child(lucide_icon(Lucide::Info, 12.5, move || {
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

fn prefer_english_category_labels() -> bool {
    !nsh_core::element::locale()
        .language()
        .to_ascii_lowercase()
        .starts_with("zh")
}

fn category_label(name: &str, name_en: Option<&str>, english: bool) -> SharedString {
    if english {
        name_en
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(name)
            .to_owned()
            .into()
    } else {
        name.to_owned().into()
    }
}

fn category_expanded(key: &str) -> bool {
    local_state().with(|state| state.expanded_categories.contains(key))
}

fn toggle_category_expanded(key: String) {
    local_state().update(|state| {
        if !state.expanded_categories.insert(key.clone()) {
            state.expanded_categories.remove(&key);
        }
    });
}

fn set_categories_open(open: bool) {
    if open {
        store::ohpm_ensure_categories();
    }
    local_state().update(|state| state.categories_open = open);
}

fn category_summary() -> SharedString {
    let selected = store::ohpm_category_selected_count();
    let total = store::ohpm_category_total_count();
    if selected > 0 && total > 0 {
        format!("{selected}/{total}").into()
    } else {
        SharedString::default()
    }
}

fn category_row(
    category: open_deveco_core::OhpmCategory,
    parent_key: String,
    path: String,
    depth: usize,
    english: bool,
) -> View {
    let key = store::ohpm_category_key(&parent_key, &category.name);
    let label = category_label(&category.name, category.name_en.as_deref(), english);
    let has_children = !category.children.is_empty();
    let indent = 8. + depth as f32 * 14.;
    let mut header = view()
        .w_full()
        .min_w(px(0.0))
        .pl(px(indent))
        .pr(px(4.0))
        .flex_row()
        .items_center()
        .gap_1();
    if has_children {
        let toggle_key = key.clone();
        let arrow_key = key.clone();
        let label_key = key.clone();
        let label_text = label.clone();
        let expand_path = path.clone();
        header = header.child(
            button()
                .test_id(&format!("ohpm.category.expand.{expand_path}"))
                .cursor_pointer()
                .accessibility_label(move || {
                    let action = if category_expanded(&label_key) {
                        tr("panels.ohpm_categories_collapse")()
                    } else {
                        tr("panels.ohpm_categories_expand")()
                    };
                    SharedString::from(format!("{action}: {label_text}"))
                })
                .disabled(store::ohpm_busy)
                .disabled_style(|s| s.opacity(0.45))
                .on_press(move || toggle_category_expanded(toggle_key.clone()))
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .hover(|s| s.bg(move || theme().accent))
                .child(lucide_icon(
                    move || {
                        if category_expanded(&arrow_key) {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    12.,
                    move || color(theme().muted_foreground),
                )),
        );
    } else {
        header = header.child(view().w(px(18.0)).h(px(18.0)).flex_shrink_0());
    }
    let toggle_key = key.clone();
    let status_key = key.clone();
    let checkbox_label = label;
    header = header.child(
        state_checkbox(
            move || checkbox_label.clone(),
            move || store::ohpm_category_status(&status_key),
            store::ohpm_busy,
            move |on| store::set_ohpm_category(toggle_key.clone(), on),
        )
        .test_id(&format!("ohpm.category.{path}")),
    );
    let mut container = view().w_full().min_w(px(0.0)).flex_col().child(header);
    if has_children {
        let children = category.children;
        let child_parent = key.clone();
        let expanded_key = key;
        let child_path = path;
        container = container.child(when(
            move || category_expanded(&expanded_key),
            move || {
                let mut list = view().w_full().flex_col().gap_0p5();
                for (index, child) in children.iter().enumerate() {
                    list = list.child(category_row(
                        child.clone(),
                        child_parent.clone(),
                        format!("{child_path}.{index}"),
                        depth + 1,
                        english,
                    ));
                }
                list
            },
        ));
    }
    container
}

fn category_loading_view() -> View {
    view()
        .test_id("ohpm.categories.menu")
        .w(px(280.))
        .p_3()
        .flex_row()
        .items_center()
        .gap_2()
        .child(crate::controls::spinner_icon(13., move || {
            color(theme().ring)
        }))
        .child(
            text(tr("panels.ohpm_categories_loading"))
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

fn category_unavailable_view(error: Option<String>, retry_ref: ElementRef) -> View {
    let mut panel = view()
        .test_id("ohpm.categories.menu")
        .w(px(280.))
        .p_3()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_start()
                .gap_2()
                .child(lucide_icon(Lucide::Info, 13., move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("panels.ohpm_categories_unavailable"))
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                ),
        );
    if let Some(error) = error {
        panel = panel.child(
            text(SharedString::from(error))
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(11.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        );
    }
    panel.child(
        secondary_button(
            tr("panels.ohpm_categories_retry"),
            store::ohpm_retry_categories,
        )
        .test_id("ohpm.categories.retry")
        .element_ref(&retry_ref),
    )
}

fn category_ready_menu(first: ElementRef) -> View {
    let store::OhpmCategoryView::Ready(catalog) = store::ohpm_category_view() else {
        return category_loading_view();
    };
    let english = prefer_english_category_labels();
    let mut tree = view().w_full().min_w(px(0.0)).flex_col().gap_0p5();
    tree = tree.child(
        state_checkbox(
            tr("panels.ohpm_categories_all"),
            store::ohpm_category_all_status,
            store::ohpm_busy,
            store::set_all_ohpm_categories,
        )
        .test_id("ohpm.categories.all")
        .element_ref(&first),
    );
    for (index, category) in catalog.categories.iter().enumerate() {
        tree = tree.child(category_row(
            category.clone(),
            String::new(),
            index.to_string(),
            0,
            english,
        ));
    }
    view()
        .test_id("ohpm.categories.menu")
        .w(px(300.))
        .flex_col()
        .child(
            scroll()
                .w_full()
                .max_h(px(300.))
                .child(view().w_full().p_1p5().flex_col().child(tree)),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .px_2()
                .py_1p5()
                .border_t_1()
                .border_color(|| theme().border)
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(move || -> SharedString {
                        let selected = store::ohpm_category_selected_count();
                        let total = store::ohpm_category_total_count();
                        if total == 0 {
                            SharedString::default()
                        } else {
                            SharedString::from(nsh_core::t!(
                                "panels.ohpm_categories_selected",
                                selected = selected,
                                total = total
                            ))
                        }
                    })
                    .truncate()
                    .text_size(px(11.))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    secondary_button(
                        tr("panels.ohpm_categories_clear"),
                        store::clear_ohpm_categories,
                    )
                    .test_id("ohpm.categories.clear")
                    .disabled(move || {
                        store::ohpm_busy() || store::ohpm_category_selected_count() == 0
                    }),
                ),
        )
}

fn category_filter() -> impl IntoElement {
    let trigger_ref = element_ref();
    let first = element_ref();
    let retry_ref = element_ref();
    let trigger_focused = signal(false);
    trigger_ref.on_focus_in(move || trigger_focused.set(true));
    trigger_ref.on_focus_out(move || trigger_focused.set(false));
    effect(move || {
        if trigger_focused.get() {
            nsh_core::element::on_key_with(
                "down",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| set_categories_open(true),
            );
        }
    });
    let open = computed(move || local_state().with(|state| state.categories_open));
    let ready = computed(store::ohpm_categories_ready);
    let unavailable = computed(store::ohpm_categories_unavailable);
    effect(move || {
        if !open.get() {
            return;
        }
        if ready.get() {
            crate::projects::after_render(move || first.focus());
        } else if unavailable.get() {
            crate::projects::after_render(move || retry_ref.focus());
        }
    });
    let active = computed(store::ohpm_category_filter_active);
    let trigger = button()
        .element_ref(&trigger_ref)
        .test_id("ohpm.categories")
        .cursor_pointer()
        .tooltip(hint_tooltip(tr("panels.ohpm_categories")))
        .role(AccessibilityRole::Button)
        .accessibility_label(move || {
            let label = tr("panels.ohpm_categories")();
            let summary = category_summary();
            if summary.is_empty() {
                label
            } else {
                SharedString::from(format!("{label} {summary}"))
            }
        })
        .selected(move || active.get())
        .focusable(true)
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .disabled(store::ohpm_busy)
        .disabled_style(|s| s.opacity(0.45))
        .h(px(24.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(move || theme().radius)
        .bg(move || {
            if active.get() {
                theme().sidebar_primary
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || {
            if active.get() {
                theme().ring
            } else {
                theme().border
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(lucide_icon(Lucide::FolderTree, 12., move || {
            color(if active.get() {
                theme().ring
            } else {
                theme().muted_foreground
            })
        }))
        .child(
            text(tr("panels.ohpm_categories"))
                .max_w(px(96.))
                .truncate()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(when(
            move || !category_summary().is_empty(),
            || {
                text(category_summary)
                    .text_size(px(10.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().ring)
            },
        ))
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }));
    popup(Placement::Bottom)
        .align(Align::Start)
        .open(move || Some(open.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(value, reason) = event {
                set_categories_open(*value);
                if !*value && *reason == nsh_base::OpenChangeReason::Cancel {
                    crate::projects::after_render(move || trigger_ref.focus());
                }
            }
        })
        .on_open(store::ohpm_ensure_categories)
        .trigger(trigger)
        .child(when(
            move || open.get() && !ready.get() && !unavailable.get(),
            category_loading_view,
        ))
        .child(when(
            move || open.get() && unavailable.get(),
            move || category_unavailable_view(store::ohpm_category_error(), retry_ref),
        ))
        .child(when(
            move || open.get() && ready.get(),
            move || category_ready_menu(first),
        ))
}

fn ohpm_online_column() -> impl IntoElement {
    // Resolve the first row against the new layout. The page controls stay
    // outside the scroll view so focused buttons cannot pull the list back.
    let first = element_ref();
    let displayed = computed(store::ohpm_displayed_page);
    effect(move || {
        displayed.with(|_| ());
        nsh_core::element::after_render(move || first.reveal(Default::default()));
    });
    let mut quick_tags = view()
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    for pkg in QUICK_SEARCH_PACKAGES {
        quick_tags = quick_tags.child(
            scope_chip(
                pkg,
                move || store::ohpm_search_query().trim() == pkg,
                move || {
                    store::set_ohpm_search_query(pkg.to_owned());
                    store::ohpm_search(false);
                },
            )
            .test_id(&format!("ohpm.quick.{pkg}"))
            .disabled(store::ohpm_busy),
        );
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
                .px_3()
                .py_2()
                .flex_col()
                .gap_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().sidebar)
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
                            field_frame()
                                .flex_1()
                                .style_when(package_job_busy, |s| s.opacity(0.55))
                                .child(lucide_icon(Lucide::Search, 12.5, move || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    inline_input()
                                        .flex_1()
                                        .h(px(24.0))
                                        .test_id("ohpm.query")
                                        .disabled(package_job_busy)
                                        .value(store::ohpm_search_query)
                                        .on_change(move |val: &str| {
                                            store::set_ohpm_search_query(val.to_owned())
                                        })
                                        .on_submit(move |val: &str| {
                                            store::set_ohpm_search_query(val.to_owned());
                                            store::ohpm_search(false);
                                        })
                                        .auto_focus(true)
                                        .placeholder(tr_string("panels.ohpm_search_placeholder")),
                                )
                                .child(when(
                                    move || !store::ohpm_search_query().is_empty(),
                                    || {
                                        button()
                                            .accessibility_label(tr("panels.ohpm_clear_search"))
                                            .tooltip(hint_tooltip(tr("panels.ohpm_clear_search")))
                                            .test_id("ohpm.clear-query")
                                            .cursor_pointer()
                                            .disabled(store::ohpm_busy)
                                            .disabled_style(|s| s.opacity(0.45))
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
                                            .child(lucide_icon(Lucide::X, 11.0, move || {
                                                color(theme().muted_foreground)
                                            }))
                                    },
                                )),
                        )
                        .child(
                            primary_button(tr("panels.ohpm_search_btn"), move || {
                                store::ohpm_search(false);
                            })
                            .test_id("ohpm.search")
                            .disabled(store::ohpm_busy),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(category_filter()),
                )
                .child(quick_tags)
                .child(custom_host_section()),
        )
        .child(when(
            move || !store::ohpm_results_match_active_registry(),
            || {
                view()
                    .test_id("ohpm.stale-source")
                    .w_full()
                    .min_w(px(0.0))
                    .px_3()
                    .py_1p5()
                    .bg(move || crate::theme::role("warning").opacity(0.10))
                    .border_b_1()
                    .border_color(move || crate::theme::role("warning").opacity(0.45))
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(
                        Lucide::TriangleExclamationPoint,
                        12.5,
                        move || color(crate::theme::role("warning")),
                    ))
                    .child(
                        text(move || -> SharedString {
                            let source = store::ohpm_stale_result_source()
                                .unwrap_or_else(|| store::DEFAULT_OHPM_REGISTRY.to_owned());
                            nsh_core::t!("panels.ohpm_stale_source", source = source).into()
                        })
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                    )
                    .child(
                        secondary_button(
                            tr("panels.ohpm_clear_results"),
                            store::clear_ohpm_results,
                        )
                        .test_id("ohpm.clear-results")
                        .disabled(store::ohpm_busy),
                    )
            },
        ))
        .child(
            scroll()
                .test_id("ohpm.results")
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .px_3()
                        .pb_3()
                        .flex_col()
                        .gap_2()
                        .child(
                            view()
                                .element_ref(&first)
                                .test_id("ohpm.page-start")
                                .w_full()
                                .h(px(4.)),
                        )
                        .child(when(
                            move || store::ohpm_results().is_empty() && store::ohpm_busy(),
                            || {
                                empty_state_card(
                                    Lucide::LoaderCircle,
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
                            move || {
                                store::ohpm_results().is_empty()
                                    && !store::ohpm_busy()
                                    && !store::ohpm_category_filter_active()
                                    && store::ohpm_search_error().is_some()
                            },
                            || {
                                view()
                                    .test_id("ohpm.empty-error")
                                    .w_full()
                                    .min_w(px(0.0))
                                    .child(empty_state_card(
                                        Lucide::CircleExclamationPoint,
                                        tr("panels.ohpm_search_failed"),
                                        move || store::ohpm_search_error().unwrap_or_default(),
                                    ))
                            },
                        ))
                        .child(when(
                            move || {
                                store::ohpm_results().is_empty()
                                    && !store::ohpm_busy()
                                    && !store::ohpm_category_filter_active()
                                    && store::ohpm_search_error().is_none()
                            },
                            || {
                                empty_state_card(
                                    Lucide::PackageSearch,
                                    tr("panels.ohpm_empty_results"),
                                    tr("panels.ohpm_search_placeholder"),
                                )
                            },
                        ))
                        .child(when(
                            move || {
                                store::ohpm_results().is_empty()
                                    && !store::ohpm_busy()
                                    && store::ohpm_category_filter_active()
                            },
                            || {
                                empty_state_card(
                                    Lucide::FolderTree,
                                    tr("panels.ohpm_categories_no_match"),
                                    tr("panels.ohpm_categories_no_match_hint"),
                                )
                            },
                        ))
                        .child(each(
                            store::ohpm_result_entries,
                            |entry| {
                                format!(
                                    "{}@{}#{}@{}@{}",
                                    entry.package.name,
                                    entry.package.latest_version,
                                    entry.package.popularity,
                                    entry.package.id.as_deref().unwrap_or(""),
                                    entry.resolved_source
                                )
                            },
                            |item, _| ohpm_package_card(item.get_untracked()),
                        )),
                ),
        )
        .child(when(
            || !store::ohpm_results().is_empty(),
            || {
                view()
                    .flex_shrink_0()
                    .w_full()
                    .px_3()
                    .pb_2()
                    .border_t_1()
                    .border_color(|| theme().border)
                    .child(ohpm_pagination_bar())
            },
        ))
}

fn custom_host_section() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_1p5()
        .child(
            button()
                .test_id("ohpm.custom-host-toggle")
                .role(AccessibilityRole::Checkbox)
                .accessibility_label(tr("panels.ohpm_custom_host"))
                .accessibility_state(|| AccessibilityState {
                    checked: Some(if store::ohpm_use_custom_host() {
                        nsh_core::Checked::True
                    } else {
                        nsh_core::Checked::False
                    }),
                    ..Default::default()
                })
                .tooltip(hint_tooltip(tr("panels.ohpm_custom_host")))
                .cursor_pointer()
                .selected(store::ohpm_use_custom_host)
                .disabled(store::ohpm_busy)
                .disabled_style(|s| s.opacity(0.45))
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
                        theme().sidebar_primary
                    } else {
                        theme().background
                    }
                })
                .border_1()
                .border_color(move || {
                    if store::ohpm_use_custom_host() {
                        theme().ring
                    } else {
                        theme().border
                    }
                })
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
                            lucide_icon(Lucide::Check, 10.0, move || {
                                color(theme().primary_foreground)
                            })
                        })),
                )
                .child(lucide_icon(Lucide::Server, 12.0, move || {
                    color(if store::ohpm_use_custom_host() {
                        theme().ring
                    } else {
                        theme().muted_foreground
                    })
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
            text_field()
                .test_id("ohpm.custom-host-input")
                .label(tr("panels.ohpm_custom_host"))
                .tooltip(hint_tooltip(tr("panels.ohpm_host_placeholder")))
                .w_full()
                .h(px(28.0))
                .disabled_style(|s| s.opacity(0.55))
                .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
                .value(store::ohpm_custom_host_draft)
                .disabled(store::ohpm_busy)
                .on_change(move |val: &str| store::set_ohpm_custom_host(val.to_owned()))
                .on_submit(move |val: &str| store::submit_ohpm_custom_host(val.to_owned()))
                .placeholder(tr_string("panels.ohpm_host_placeholder"))
        }))
        .child(
            view()
                .test_id("ohpm.custom-host-effective")
                .w_full()
                .min_w(px(0.0))
                .px_1()
                .flex_row()
                .items_start()
                .gap_1()
                .child(lucide_icon(
                    move || {
                        if store::is_default_registry(&store::ohpm_active_registry_source()) {
                            Lucide::Globe
                        } else {
                            Lucide::Server
                        }
                    },
                    10.5,
                    move || color(theme().muted_foreground),
                ))
                .child(
                    text(move || -> SharedString {
                        let source = store::ohpm_active_registry_source();
                        nsh_core::t!("panels.ohpm_custom_host_effective", source = source).into()
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .whitespace_normal()
                    .text_size(px(10.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(when(
            || store::ohpm_custom_host_error().is_some(),
            || {
                view()
                    .test_id("ohpm.custom-host-error")
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().destructive.opacity(0.08))
                    .border_1()
                    .border_color(move || theme().destructive.opacity(0.45))
                    .flex_col()
                    .gap_1p5()
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .flex_row()
                            .items_start()
                            .gap_1p5()
                            .child(lucide_icon(
                                Lucide::CircleExclamationPoint,
                                12.0,
                                move || color(theme().destructive),
                            ))
                            .child(
                                text(move || -> SharedString {
                                    let error = store::ohpm_custom_host_error().unwrap_or_default();
                                    nsh_core::t!(
                                        "panels.ohpm_custom_host_save_failed",
                                        error = error
                                    )
                                    .into()
                                })
                                .test_id("ohpm.custom-host-error-text")
                                .flex_1()
                                .min_w(px(0.0))
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().destructive),
                            ),
                    )
                    .child(when(
                        || store::ohpm_custom_host_pending().is_some(),
                        || {
                            text(move || -> SharedString {
                                match store::ohpm_custom_host_pending() {
                                    Some(store::PendingCustomHost::Toggle {
                                        enabled: false,
                                        ..
                                    }) => nsh_core::t!(
                                        "panels.ohpm_custom_host_pending_default",
                                        source = store::DEFAULT_OHPM_REGISTRY
                                    )
                                    .into(),
                                    Some(
                                        store::PendingCustomHost::Toggle {
                                            enabled: true,
                                            host,
                                        }
                                        | store::PendingCustomHost::Host(host),
                                    ) => {
                                        let trimmed = host.trim();
                                        if trimmed.is_empty() {
                                            nsh_core::t!(
                                                "panels.ohpm_custom_host_pending_default",
                                                source = store::DEFAULT_OHPM_REGISTRY
                                            )
                                            .into()
                                        } else {
                                            nsh_core::t!(
                                                "panels.ohpm_custom_host_pending_url",
                                                source = trimmed
                                            )
                                            .into()
                                        }
                                    }
                                    None => SharedString::default(),
                                }
                            })
                            .test_id("ohpm.custom-host-pending")
                            .w_full()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(10.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground)
                        },
                    ))
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(
                                secondary_button(
                                    tr("panels.ohpm_retry"),
                                    store::retry_ohpm_custom_host,
                                )
                                .test_id("ohpm.custom-host-retry")
                                .disabled(store::ohpm_busy),
                            )
                            .child(
                                secondary_button(
                                    tr("panels.ohpm_custom_host_discard"),
                                    store::discard_ohpm_custom_host_changes,
                                )
                                .test_id("ohpm.custom-host-discard")
                                .disabled(store::ohpm_busy),
                            ),
                    )
            },
        ))
}

fn ohpm_package_card(entry: store::OhpmResultEntry) -> impl IntoElement {
    let pkg = entry.package.clone();
    let pkg_name = pkg.name.clone();
    let pkg_ver = pkg.latest_version.clone();
    let requested_source = entry.requested_source.clone();
    let resolved_source = entry.resolved_source.clone();
    let source_label = store::compact_registry_label(&resolved_source);
    let source_custom = !store::is_default_registry(&resolved_source);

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

    let entry_for_view = entry.clone();
    let entry_for_card = entry.clone();
    let row_anchor = element_ref();
    let view_test_id = format!("ohpm.result.view.{}", pkg_name);
    let source_test_id = format!("ohpm.result.source.{}", pkg_name);
    let selected_name = pkg_name.clone();
    let selected =
        computed(move || store::ohpm_selected_result().is_some_and(|name| name == selected_name));
    let name_for_install = pkg_name.clone();
    let ver_for_install = pkg_ver.clone();
    let req_for_install = requested_source.clone();
    let res_for_install = resolved_source.clone();
    let tip_for_install = resolved_source.clone();
    let install_test_id = format!("ohpm.result.install.{}", pkg_name);
    let name_for_update = pkg_name.clone();
    let ver_for_update = pkg_ver.clone();
    let req_for_update = requested_source;
    let res_for_update = resolved_source.clone();
    let tip_for_update = resolved_source.clone();
    let update_test_id = format!("ohpm.result.update.{}", pkg_name);
    let name_for_remove = pkg_name.clone();
    let source_for_stale = resolved_source.clone();
    let source_for_badge_tip = resolved_source.clone();
    let source_for_view_tip = resolved_source.clone();
    let source_stale =
        computed(move || !store::ohpm_source_matches_active_registry(&source_for_stale));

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
        .element_ref(&row_anchor)
        .test_id(&format!("ohpm.result.{}", pkg_name))
        .role(AccessibilityRole::Button)
        .label(SharedString::from(pkg_name.clone()))
        .accessibility_state(move || AccessibilityState {
            selected: selected.get(),
            ..Default::default()
        })
        .focusable(true)
        .cursor_pointer()
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(move |_: &PressEvent| {
            detail::open_entry(&entry_for_card, Some(row_anchor));
        })
        .w_full()
        .min_w(px(0.0))
        .p_2p5()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .hover(move |s| {
            s.bg(move || {
                if selected.get() {
                    theme().sidebar_primary
                } else {
                    theme().accent
                }
            })
        })
        .style_when(
            move || selected.get(),
            |s| {
                s.bg(move || theme().sidebar_primary)
                    .border_color(move || theme().ring)
            },
        )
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
                            move || {
                                if installed_version_in_scope(&name_icon, selected_scope())
                                    .is_some()
                                {
                                    Lucide::PackageCheck
                                } else {
                                    Lucide::Package
                                }
                            },
                            13.5,
                            move || color(theme().ring),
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
                                            crate::theme::success,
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
                                            move || theme().ring,
                                        ))
                                        .child(version_badge(move || -> SharedString {
                                            let inst =
                                                installed_version_in_scope(&n2, selected_scope())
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
                        .child(lucide_icon(Lucide::Heart, 11.0, || {
                            color(crate::theme::role("error"))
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
                        .child(lucide_icon(Lucide::Star, 11.0, || {
                            color(crate::theme::role("warning"))
                        }))
                        .child(
                            text(popularity_str)
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .when(has_author, |v| {
                    v.child(version_badge(pkg.author_name.clone()))
                })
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
                        .child(lucide_icon(Lucide::Tag, 9.5, move || {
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
        .child(
            view()
                .test_id(&source_test_id)
                .w_full()
                .min_w(px(0.0))
                .tooltip(hint_tooltip(move || -> SharedString {
                    if !store::ohpm_source_matches_active_registry(&source_for_badge_tip) {
                        nsh_core::t!(
                            "panels.ohpm_source_stale_tip",
                            source = source_for_badge_tip
                        )
                        .into()
                    } else {
                        nsh_core::t!("panels.ohpm_source_active", source = source_for_badge_tip)
                            .into()
                    }
                }))
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(
                    if source_custom {
                        Lucide::Server
                    } else {
                        Lucide::Globe
                    },
                    10.5,
                    move || {
                        color(if source_stale.get() {
                            crate::theme::role("warning")
                        } else {
                            theme().muted_foreground
                        })
                    },
                ))
                .child(
                    text(source_label)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || {
                            if source_stale.get() {
                                crate::theme::role("warning")
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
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
                        if let Some((other_scope, ver)) = installed_version_other_scope(&n2, scope)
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
                .child(
                    secondary_icon_button(
                        Lucide::ExternalLink,
                        tr("panels.ohpm_view"),
                        move || {
                            detail::open_entry(&entry_for_view, Some(row_anchor));
                        },
                    )
                    .test_id(&view_test_id)
                    .tooltip(hint_tooltip(move || -> SharedString {
                        nsh_core::t!("panels.ohpm_view_source_hint", source = source_for_view_tip)
                            .into()
                    })),
                )
                .child(when(
                    move || {
                        installed_version_in_scope(&check_not_installed, selected_scope()).is_none()
                    },
                    {
                        let n = name_for_install.clone();
                        let v = ver_for_install.clone();
                        let req = req_for_install.clone();
                        let res = res_for_install.clone();
                        let tip_src = tip_for_install.clone();
                        let id = install_test_id.clone();
                        move || {
                            let n2 = n.clone();
                            let v2 = v.clone();
                            let req2 = req.clone();
                            let res2 = res.clone();
                            let tip_src2 = tip_src.clone();
                            primary_icon_button(
                                Lucide::PackagePlus,
                                tr("panels.ohpm_install"),
                                move || {
                                    store::ohpm_install_result(
                                        selected_scope(),
                                        n2.clone(),
                                        v2.clone(),
                                        req2.clone(),
                                        Some(res2.clone()),
                                    );
                                },
                            )
                            .test_id(&id)
                            .tooltip(hint_tooltip(move || {
                                package_source_action_hint(
                                    "panels.ohpm_install_source_hint",
                                    &tip_src2,
                                )
                            }))
                            .disabled(package_actions_disabled)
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
                        let req = req_for_update.clone();
                        let res = res_for_update.clone();
                        let tip_src = tip_for_update.clone();
                        let id = update_test_id.clone();
                        move || {
                            let n2 = n.clone();
                            let v2 = v.clone();
                            let req2 = req.clone();
                            let res2 = res.clone();
                            let tip_src2 = tip_src.clone();
                            primary_icon_button(
                                Lucide::ArrowUp,
                                tr("panels.ohpm_update"),
                                move || {
                                    store::ohpm_install_result(
                                        selected_scope(),
                                        n2.clone(),
                                        v2.clone(),
                                        req2.clone(),
                                        Some(res2.clone()),
                                    );
                                },
                            )
                            .test_id(&id)
                            .tooltip(hint_tooltip(move || {
                                package_source_action_hint(
                                    "panels.ohpm_update_source_hint",
                                    &tip_src2,
                                )
                            }))
                            .disabled(package_actions_disabled)
                        }
                    },
                ))
                .child(dynamic(move || {
                    let scope = selected_scope();
                    installed_version_in_scope(&check_is_installed, scope)
                        .map(|_| removal_button(name_for_remove.clone(), scope, "online"))
                })),
        )
}

fn ohpm_page_button(
    test_id: &'static str,
    label_key: &'static str,
    icon: Lucide,
    icon_first: bool,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let icon_el = lucide_icon(icon, 12.5, move || color(theme().secondary_foreground));
    let label_el = text(tr(label_key))
        .text_size(px(11.5))
        .line_height(LineHeight::Normal)
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || theme().secondary_foreground);
    let mut btn = button()
        .accessibility_label(tr(label_key))
        .tooltip(hint_tooltip(move || -> SharedString {
            if store::ohpm_pagination_stale() {
                nsh_core::t!("panels.ohpm_pagination_stale_hint").into()
            } else {
                nsh_core::t!(label_key).into()
            }
        }))
        .test_id(test_id)
        .cursor_pointer()
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(on_press)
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
        .active(|s| s.opacity(0.82));
    if icon_first {
        btn = btn.child(icon_el).child(label_el);
    } else {
        btn = btn.child(label_el).child(icon_el);
    }
    btn
}

fn ohpm_pagination_bar() -> impl IntoElement {
    let prev_disabled = || !store::ohpm_can_prev_page();
    let next_disabled = || !store::ohpm_can_next_page();

    view()
        .w_full()
        .min_w(px(0.0))
        .pt_1()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1p5()
        .child(ohpm_page_button(
            "ohpm.previous",
            "panels.ohpm_prev_page",
            Lucide::ChevronLeft,
            true,
            prev_disabled,
            store::ohpm_prev_page,
        ))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .child(when(store::ohpm_busy, || {
                    crate::controls::spinner_icon(11.5, move || color(theme().ring))
                }))
                .child(
                    text(store::ohpm_page_summary)
                        .truncate()
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(ohpm_page_button(
            "ohpm.next",
            "panels.ohpm_next_page",
            Lucide::ChevronRight,
            false,
            next_disabled,
            || store::ohpm_search(true),
        ))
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
                    when(
                        move || store::ohpm_active_module().is_some(),
                        || {
                            view()
                                .w_full()
                                .min_w(px(0.0))
                                .tooltip(hint_tooltip(move || -> SharedString {
                                    store::ohpm_active_module()
                                        .map(|m| m.oh_package_path.display().to_string())
                                        .unwrap_or_default()
                                        .into()
                                }))
                                .child(
                                    text(move || -> SharedString {
                                        store::ohpm_active_module()
                                            .map(|m| display_manifest_path(&m.oh_package_path))
                                            .unwrap_or_default()
                                            .into()
                                    })
                                    .w_full()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                                )
                        },
                    )
                    .otherwise(|| {
                        text(tr("panels.ohpm_no_modules"))
                            .w_full()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(11.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    }),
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
                                    Lucide::PackageX,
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
                                                && local_state().with(|st| {
                                                    st.installed_filter.trim().is_empty()
                                                })
                                        },
                                        || {
                                            empty_state_card(
                                                Lucide::Package,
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
                    text_field()
                        .flex_1()
                        .h(px(28.0))
                        .test_id("ohpm.manual-name")
                        .label(tr("panels.ohpm_manual_pkg_placeholder"))
                        .disabled(store::ohpm_busy)
                        .disabled_style(|s| s.opacity(0.55))
                        .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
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
                        .placeholder(tr_string("panels.ohpm_manual_pkg_placeholder")),
                )
                .child(
                    text_field()
                        .w(px(92.0))
                        .flex_shrink_0()
                        .h(px(28.0))
                        .test_id("ohpm.manual-version")
                        .label(tr("panels.ohpm_manual_ver_placeholder"))
                        .tooltip(hint_tooltip(tr("panels.ohpm_manual_ver_hint")))
                        .disabled(store::ohpm_busy)
                        .disabled_style(|s| s.opacity(0.55))
                        .hover(|s| s.border_color(move || theme().ring.opacity(0.65)))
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
                        .placeholder(tr_string("panels.ohpm_manual_ver_placeholder")),
                )
                .child(
                    primary_icon_button(Lucide::Plus, tr("panels.ohpm_add_btn"), submit_manual_add)
                        .test_id("ohpm.manual-add")
                        .tooltip(hint_tooltip(manual_add_hint))
                        .disabled(|| {
                            package_actions_disabled()
                                || local_state().with(|s| s.manual_pkg.trim().is_empty())
                        }),
                ),
        )
        .child(
            text(manual_version_hint_text)
                .test_id("ohpm.manual-version-hint")
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(10.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .test_id("ohpm.manual-source")
                .w_full()
                .min_w(px(0.0))
                .tooltip(hint_tooltip(move || -> SharedString {
                    let source = store::ohpm_active_registry_source();
                    nsh_core::t!("panels.ohpm_manual_source", source = source).into()
                }))
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(
                    move || {
                        if store::is_default_registry(&store::ohpm_active_registry_source()) {
                            Lucide::Globe
                        } else {
                            Lucide::Server
                        }
                    },
                    10.5,
                    move || color(theme().muted_foreground),
                ))
                .child(
                    text(move || -> SharedString {
                        let source = store::ohpm_active_registry_source();
                        let label = store::compact_registry_label(&source);
                        nsh_core::t!("panels.ohpm_manual_source", source = label).into()
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(10.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
                ),
        )
}

fn installed_filter_bar() -> impl IntoElement {
    field_frame()
        .w_full()
        .child(lucide_icon(Lucide::ListFilter, 12.5, move || {
            color(theme().muted_foreground)
        }))
        .child(
            inline_input()
                .test_id("ohpm.filter-installed")
                .flex_1()
                .h(px(24.0))
                .value(move || local_state().with(|st| st.installed_filter.clone()))
                .on_change(move |val: &str| {
                    if local_state().with_untracked(|st| st.installed_filter != val) {
                        let next = val.to_owned();
                        local_state().update(|st| st.installed_filter = next);
                    }
                })
                .placeholder(tr_string("panels.ohpm_filter_installed")),
        )
        .child(when(
            move || !local_state().with(|st| st.installed_filter.is_empty()),
            || {
                button()
                    .accessibility_label(tr("panels.ohpm_clear_search"))
                    .tooltip(hint_tooltip(tr("panels.ohpm_clear_search")))
                    .test_id("ohpm.clear-installed")
                    .cursor_pointer()
                    .disabled(store::ohpm_busy)
                    .disabled_style(|s| s.opacity(0.45))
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
                    .child(lucide_icon(Lucide::X, 11.0, move || {
                        color(theme().muted_foreground)
                    }))
            },
        ))
}

fn scope_deps_card(scope: OhpmDepScope) -> impl IntoElement {
    view()
        .test_id(&format!("ohpm.scope-{}", scope.short_label()))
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
                        .cursor_pointer()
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
                        .child(badge_pill(scope.short_label(), move || {
                            if selected_scope() == scope {
                                theme().ring
                            } else {
                                theme().muted_foreground
                            }
                        }))
                        .child(version_badge(move || -> SharedString {
                            let filtered = filtered_scope_deps(scope).len();
                            let total = scope_total_count(scope);
                            scope_count_label(filtered, total)
                        })),
                )
                .child(icon_button(
                    Lucide::FileBraces,
                    tr("panels.ohpm_open_manifest"),
                    || false,
                    open_active_manifest,
                )),
        )
        .child(when(
            move || {
                let filtered = filtered_scope_deps(scope).len();
                let total = scope_total_count(scope);
                scope_empty_state(filtered, total) == Some(ScopeEmptyKind::Unconfigured)
            },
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
        .child(when(
            move || {
                let filtered = filtered_scope_deps(scope).len();
                let total = scope_total_count(scope);
                scope_empty_state(filtered, total) == Some(ScopeEmptyKind::NoFilterMatches)
            },
            move || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("panels.ohpm_scope_no_match"))
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        button()
                            .test_id(&format!("ohpm.clear-filter-{}", scope.short_label()))
                            .accessibility_label(tr("panels.ohpm_clear_filter"))
                            .cursor_pointer()
                            .focusable(true)
                            .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                            .disabled(store::ohpm_busy)
                            .disabled_style(|s| s.opacity(0.45))
                            .h(px(20.0))
                            .px_1p5()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .active(|s| s.opacity(0.8))
                            .on_press(|| {
                                local_state().update(|st| st.installed_filter.clear());
                            })
                            .child(
                                text(tr("panels.ohpm_clear_filter"))
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(crate::theme::link),
                            ),
                    )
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
                    .child(removal_button(name_for_remove, scope, "installed"))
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

        for (installed, latest) in [
            ("3.0.0", "2.9.9"),
            ("^2.11.0", "2.2.0"),
            ("~2.3.0", "2.2.4"),
            ("1.2.0", "1.2.0-rc.1"),
            ("v1.2.0+old", "1.2.0+new"),
            ("1.x", "2.0.0"),
            (">=1.0.0 <3.0.0", "2.0.0"),
            ("workspace:*", "2.0.0"),
            ("1.0.0", "latest"),
            ("1.0.0 || 2.0.0", "3.0.0"),
        ] {
            assert!(
                !is_version_updatable(installed, latest),
                "{installed} -> {latest}"
            );
        }
        assert!(is_version_updatable("~2.2.1", "2.10.0"));
        assert!(is_version_updatable("1.0.0-beta.4", "1.0.0-beta.10"));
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
            local_dependency_roots: Vec::new(),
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
    fn PackageActions() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(true);
        });
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Finish search", || {
                store::seed_ohpm_window(false)
            }))
            .child(ohpm_window_content())
    }

    #[component]
    fn ReviewedTools() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
        });
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Fixture review", || {
                use open_deveco_core::ohpm::{Plan, Tool, ToolRequest};
                store::ohpm_tools::select(Tool::Pack);
                store::ohpm_tools::draft().update(|d| {
                    d.plan = Some(Plan {
                        request: ToolRequest {
                            workspace: "/different-project".into(),
                            module: "/different-project/module".into(),
                            tool: Tool::Pack,
                            file: None,
                            registry: None,
                            tag: "latest".into(),
                            cli: None,
                            proxy: None,
                        },
                        target: "/different-project/module/demo.har".into(),
                        details: vec!["demo@1.0.0".into()],
                        fingerprint: [0; 32],
                    })
                });
            }))
            .child(ohpm_window_content())
    }
    #[test]
    fn reviewed_plan_is_cancelled_by_escape_and_cannot_apply_to_a_different_project()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ReviewedTools>());
        config.viewport = Size::new(px(850.), px(570.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Fixture review")?;
        app.press("Fixture review")?;
        app.wait_for("id:ohpm.tools.confirm")?;
        app.wait_for("/different-project/module/demo.har")?;
        app.press_key("escape")?;
        app.wait_for("id:ohpm.tools.review")?;
        assert!(!app.screen().matches("id:ohpm.tools.confirm")?);
        app.press("Fixture review")?;
        app.wait_for("id:ohpm.tools.confirm")?;
        app.press("id:ohpm.tools.confirm")?;
        app.wait_for("Review cancelled or inputs changed. Review the operation again.")?;
        assert!(!app.screen().matches("id:ohpm.tools.confirm")?);
        Ok(())
    }

    #[test]
    fn package_tools_require_explicit_inputs_and_escape_never_submits() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PackageActions>());
        config.viewport = Size::new(px(850.), px(570.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.tools")?;
        app.press("Finish search")?;
        app.press("id:ohpm.tools")?;
        let review = "id:ohpm.tools.review";
        app.wait_for(review)?;
        assert!(app.screen().enabled(review)?);
        app.press("id:ohpm.tools.publish")?;
        assert!(!app.screen().enabled(review)?);
        app.type_text("id:ohpm.tools.path", "/test/demo.har")?;
        assert!(!app.screen().enabled(review)?);
        app.type_text("id:ohpm.tools.registry", "https://example.test/")?;
        assert!(app.screen().enabled(review)?);
        app.press("id:ohpm.tools.audit")?;
        assert!(!app.screen().enabled(review)?);
        assert!(!app.screen().matches("id:ohpm.tools.registry")?);
        app.press("id:ohpm.tools.frozen")?;
        assert!(!app.screen().matches("id:ohpm.tools.path")?);
        app.press("id:ohpm.tools.cache")?;
        assert!(!app.screen().matches("id:ohpm.tools.confirm")?);
        app.press_key("escape")?;
        app.wait_for("id:ohpm.search")?;
        assert!(!app.screen().matches(review)?);
        Ok(())
    }

    #[test]
    fn busy_search_disables_mutation_and_both_remove_actions_require_confirmation()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PackageActions>());
        config.viewport = Size::new(px(1160.), px(900.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        let installed = "id:ohpm.remove.installed.dependencies.demo";
        let online = "id:ohpm.remove.online.dependencies.demo";
        let add = "id:ohpm.manual-add";
        let confirm = "id:ohpm.confirm-remove";
        app.wait_for(installed)?;
        app.wait_for(online)?;
        for id in [
            "id:ohpm.quick.dayjs",
            "id:ohpm.clear-query",
            "id:ohpm.search",
            "id:ohpm.previous",
            "id:ohpm.next",
            add,
            installed,
            online,
        ] {
            assert!(!app.screen().enabled(id)?, "{id}");
        }
        app.press("Finish search")?;
        for id in [
            "id:ohpm.quick.dayjs",
            "id:ohpm.clear-query",
            "id:ohpm.search",
            "id:ohpm.previous",
            "id:ohpm.next",
            installed,
            online,
        ] {
            assert!(app.screen().enabled(id)?, "{id}");
        }
        assert!(!app.screen().enabled(add)?);
        app.type_text("id:ohpm.manual-name", "   ")?;
        assert!(!app.screen().enabled(add)?);
        app.type_text("id:ohpm.manual-name", "demo")?;
        assert!(app.screen().enabled(add)?);
        for id in [installed, online] {
            app.press(id)?;
            app.wait_for(confirm)?;
            app.wait_for("Remove demo from entry (dependencies)?")?;
            app.press_key("escape")?;
            assert!(!app.screen().matches(confirm)?);
            assert!(app.screen().enabled(id)?);
        }
        app.press(installed)?;
        app.wait_for(confirm)?;
        app.press(confirm)?;
        app.wait_for(
            "This package occurs in multiple scopes. Remove the intended entry in the manifest.",
        )?;
        assert!(!app.screen().matches(confirm)?);
        // This fixture controls inbox polling. Dispatching Previous must
        // lock navigation but leave the successful page and its cards intact.
        app.press("id:ohpm.previous")?;
        assert!(!app.screen().enabled("id:ohpm.previous")?);
        assert!(!app.screen().enabled("id:ohpm.next")?);
        app.wait_for("25 · 2/3")?;
        app.wait_for(online)?;
        Ok(())
    }

    fn detail_fixture() -> OhpmRegistryPackage {
        OhpmRegistryPackage {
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
        }
    }

    fn readme_fixture() -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: Some("101".to_owned()),
            name: "@ohos/axios".to_owned(),
            description: String::new(),
            org: None,
            author_name: String::new(),
            latest_version: "2.2.4".to_owned(),
            license: String::new(),
            keywords: Vec::new(),
            likes: 0,
            popularity: 0,
        }
    }

    #[component]
    fn DetailHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
        });
        let repo = "https://git.example.test/ohos/axios.git";
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Seed valid", move || {
                store::ohpm_detail::seed(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(Some(repo.to_owned())),
                )
            }))
            .child(primary_button("Seed missing", || {
                store::ohpm_detail::seed(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Other,
                    store::ohpm_detail::RepositoryState::Ready(None),
                )
            }))
            .child(primary_button("Seed invalid", || {
                store::ohpm_detail::seed(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Other,
                    store::ohpm_detail::RepositoryState::Ready(Some(
                        "javascript:alert(1)".to_owned(),
                    )),
                )
            }))
            .child(primary_button("Seed changelog ready", || {
                store::ohpm_detail::seed_changelog(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Changelog,
                    store::ohpm_detail::RepositoryState::Ready(Some(repo.to_owned())),
                    vec!["2.2.4".to_owned(), "2.2.3".to_owned()],
                    Some("2.2.4".to_owned()),
                    store::ohpm_detail::ChangelogState::Ready(
                        "## v2.2.4\n\n- Unique changelog detail".to_owned(),
                    ),
                )
            }))
            .child(primary_button("Seed changelog loading", || {
                store::ohpm_detail::seed_changelog(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Changelog,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    vec!["2.2.4".to_owned()],
                    Some("2.2.4".to_owned()),
                    store::ohpm_detail::ChangelogState::Loading,
                )
            }))
            .child(primary_button("Seed changelog empty", || {
                store::ohpm_detail::seed_changelog(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Changelog,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    vec!["2.2.4".to_owned()],
                    Some("2.2.4".to_owned()),
                    store::ohpm_detail::ChangelogState::Empty,
                )
            }))
            .child(primary_button("Seed changelog unavailable", || {
                store::ohpm_detail::seed_changelog(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Changelog,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    vec!["2.2.4".to_owned()],
                    Some("2.2.4".to_owned()),
                    store::ohpm_detail::ChangelogState::Unavailable,
                )
            }))
            .child(primary_button("Seed changelog failed", || {
                store::ohpm_detail::seed_changelog(
                    detail_fixture(),
                    store::ohpm_detail::DetailTab::Changelog,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    vec!["2.2.4".to_owned()],
                    Some("2.2.4".to_owned()),
                    store::ohpm_detail::ChangelogState::Failed("network down".to_owned()),
                )
            }))
            .child(primary_button("Seed readme ready", || {
                store::ohpm_detail::seed_readme(
                    readme_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    store::ohpm_detail::ReadmeState::Ready {
                        content: "# Axios README\n\n[Safe guide](https://docs.example.test/guide) [Unsafe](javascript:alert(1)) [Relative](docs/guide.md)\n\n```ts\nconst answer = 42;\n```\n\n![Remote logo](https://cdn.other.test/logo.png)\n".to_owned(),
                        source_url: Some("https://content.example.test/readme.md".to_owned()),
                    },
                )
            }))
            .child(primary_button("Seed readme loading", || {
                store::ohpm_detail::seed_readme(
                    readme_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    store::ohpm_detail::ReadmeState::Loading,
                )
            }))
            .child(primary_button("Seed readme empty", || {
                store::ohpm_detail::seed_readme(
                    readme_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    store::ohpm_detail::ReadmeState::Empty,
                )
            }))
            .child(primary_button("Seed readme unavailable", || {
                store::ohpm_detail::seed_readme(
                    readme_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    store::ohpm_detail::ReadmeState::Unavailable,
                )
            }))
            .child(primary_button("Seed readme failed", || {
                store::ohpm_detail::seed_readme(
                    readme_fixture(),
                    store::ohpm_detail::DetailTab::Basic,
                    store::ohpm_detail::RepositoryState::Ready(None),
                    store::ohpm_detail::ReadmeState::Failed("network down".to_owned()),
                )
            }))
            .child(ohpm_window_content())
    }

    fn detail_app() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DetailHarness>());
        config.viewport = Size::new(Points(1100.), Points(760.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        Headless::start(config).unwrap()
    }

    #[test]
    fn package_detail_other_tab_copies_and_opens_declared_repository() -> Result<(), String> {
        let mut app = detail_app();
        app.wait_for("Seed valid")?;
        app.wait_for("Online Registry")?;
        app.press("Seed valid")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("Basic information")?;
        app.wait_for("Promise based HTTP client for OpenHarmony")?;
        assert!(app.screen().opened_urls().is_empty());

        app.press("id:ohpm.detail.tab.other")?;
        let url = "https://git.example.test/ohos/axios.git";
        app.wait_for("id:ohpm.detail.repository")?;
        assert!(app.screen().texts().contains(&url));
        app.press("id:ohpm.detail.repository.copy")?;
        assert_eq!(app.screen().clipboard(), Some(url));
        assert!(app.screen().opened_urls().is_empty());
        app.press("id:ohpm.detail.repository.open")?;
        assert_eq!(app.screen().opened_urls(), [url]);

        app.press("id:ohpm.detail.tab.basic")?;
        app.wait_for("Promise based HTTP client for OpenHarmony")?;
        assert!(!app.screen().matches("id:ohpm.detail.repository")?);
        // Switching tabs keeps the same package and does not open the registry page.
        assert_eq!(app.screen().opened_urls(), [url]);
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        app.wait_for("Online Registry")?;
        Ok(())
    }

    #[test]
    fn package_detail_missing_or_invalid_repository_never_opens_the_registry() -> Result<(), String>
    {
        for (button, message) in [
            (
                "Seed missing",
                "No repository URL is provided by this package.",
            ),
            (
                "Seed invalid",
                "The repository URL in package metadata is not a valid web URL.",
            ),
        ] {
            let mut app = detail_app();
            app.wait_for(button)?;
            app.wait_for("Online Registry")?;
            app.press(button)?;
            app.wait_for("id:ohpm.detail")?;
            app.wait_for(message)?;
            assert!(!app.screen().enabled("id:ohpm.detail.repository.copy")?);
            assert!(!app.screen().enabled("id:ohpm.detail.repository.open")?);
            assert!(app.screen().opened_urls().is_empty());
            assert!(app.screen().clipboard().is_none());
            app.press_key("escape")?;
            app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn package_detail_tabs_work_from_the_keyboard_and_escape_returns() -> Result<(), String> {
        let mut app = detail_app();
        app.wait_for("Seed valid")?;
        app.wait_for("Online Registry")?;
        app.press("Seed valid")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("Basic information")?;
        // The modal owns focus: its first tab is focused, Tab moves to Changelog.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("No changelog is provided for this package version.")?;
        app.wait_for("id:ohpm.detail.changelog.version")?;
        assert!(!app.screen().matches("id:ohpm.detail.repository")?);
        // Tab moves from the Changelog tab to Other.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.detail.repository")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        app.wait_for("Online Registry")?;
        Ok(())
    }

    #[test]
    fn package_detail_changelog_tab_shows_loading_content_and_empty_states() -> Result<(), String> {
        for (button, id, message) in [
            (
                "Seed changelog loading",
                "id:ohpm.detail.changelog.loading",
                "Loading changelog...",
            ),
            (
                "Seed changelog ready",
                "id:ohpm.detail.changelog",
                "Unique changelog detail",
            ),
            (
                "Seed changelog empty",
                "id:ohpm.detail.changelog.empty",
                "The changelog is empty.",
            ),
            (
                "Seed changelog unavailable",
                "id:ohpm.detail.changelog.unavailable",
                "No changelog is provided for this package version.",
            ),
            (
                "Seed changelog failed",
                "id:ohpm.detail.changelog.failed",
                "Could not load the changelog.",
            ),
        ] {
            let mut app = detail_app();
            app.wait_for(button)?;
            app.wait_for("Online Registry")?;
            app.press(button)?;
            app.wait_for("id:ohpm.detail")?;
            app.wait_for("id:ohpm.detail.changelog.version")?;
            app.wait_for(id)?;
            app.wait_for(message)?;
            assert!(app.screen().opened_urls().is_empty());
            app.press_key("escape")?;
            app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
            app.wait_for("Online Registry")?;
        }
        Ok(())
    }

    #[test]
    fn package_card_view_opens_details_without_opening_the_registry_page() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PackageActions>());
        config.viewport = Size::new(Points(1160.), Points(900.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("View")?;
        app.press("View")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("Basic information")?;
        assert!(app.screen().opened_urls().is_empty());
        app.press("id:ohpm.detail.tab.other")?;
        app.wait_for("Could not load package metadata.")?;
        assert!(!app.screen().enabled("id:ohpm.detail.repository.open")?);
        assert!(app.screen().opened_urls().is_empty());
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn package_detail_close_button_returns_to_the_package_list() -> Result<(), String> {
        let mut app = detail_app();
        app.wait_for("Seed valid")?;
        app.wait_for("Online Registry")?;
        app.press("Seed valid")?;
        app.wait_for("id:ohpm.detail")?;
        app.press("id:ohpm.detail.close")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn package_detail_basic_tab_renders_readme_code_links_and_restricted_images()
    -> Result<(), String> {
        let mut app = detail_app();
        app.wait_for("Seed readme ready")?;
        app.wait_for("Online Registry")?;
        app.press("Seed readme ready")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.readme")?;
        app.wait_for("Axios README")?;
        app.wait_for("id:ohpm.detail.readme.notice")?;
        app.wait_for("id:ohpm.detail.readme.image.restricted")?;
        app.wait_for("text:/Image hidden/")?;

        app.press("label:Copy code >> nth=0")?;
        assert!(
            app.screen()
                .clipboard()
                .is_some_and(|text| text.contains("const answer = 42;")),
            "copy code should write the code block"
        );

        app.press("Safe guide")?;
        assert_eq!(
            app.screen().opened_urls(),
            ["https://docs.example.test/guide"]
        );
        app.press("Unsafe")?;
        app.press("Relative")?;
        assert_eq!(
            app.screen().opened_urls(),
            ["https://docs.example.test/guide"]
        );

        app.press("id:ohpm.detail.readme.notice.dismiss")?;
        app.wait_for_gone(
            "id:ohpm.detail.readme.notice",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:ohpm.detail.readme.image.restricted")?;

        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn package_detail_readme_shows_loading_empty_unavailable_and_failed_states()
    -> Result<(), String> {
        for (button, id, message) in [
            (
                "Seed readme loading",
                "id:ohpm.detail.readme.loading",
                "Loading README...",
            ),
            (
                "Seed readme empty",
                "id:ohpm.detail.readme.empty",
                "The README is empty.",
            ),
            (
                "Seed readme unavailable",
                "id:ohpm.detail.readme.unavailable",
                "No README is provided for this package version.",
            ),
            (
                "Seed readme failed",
                "id:ohpm.detail.readme.failed",
                "Could not load the README.",
            ),
        ] {
            let mut app = detail_app();
            app.wait_for(button)?;
            app.wait_for("Online Registry")?;
            app.press(button)?;
            app.wait_for("id:ohpm.detail")?;
            app.wait_for(id)?;
            app.wait_for(message)?;
            assert!(app.screen().opened_urls().is_empty());
            app.press_key("escape")?;
            app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
            app.wait_for("Online Registry")?;
        }
        Ok(())
    }

    type ChangelogCalls = Vec<(String, Option<String>, Option<String>)>;
    type ReadmeCalls = Vec<(String, Option<String>, Option<String>)>;
    type SourceCalls = Vec<(String, Option<String>)>;
    type SearchCallLog = Vec<(String, u32, Option<String>)>;
    type SearchHandler = std::sync::Arc<
        dyn Fn(
                &str,
                u32,
                Option<&str>,
            ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmSearchResult>
            + Send
            + Sync,
    >;

    #[derive(Default)]
    struct DetailStubState {
        changelog_calls: std::sync::Mutex<ChangelogCalls>,
        readme_calls: std::sync::Mutex<ReadmeCalls>,
        detail_sources: std::sync::Mutex<SourceCalls>,
        changelog_sources: std::sync::Mutex<SourceCalls>,
        readme_sources: std::sync::Mutex<SourceCalls>,
        updates: std::sync::atomic::AtomicUsize,
        modules: std::sync::Mutex<Vec<OhpmModuleDeps>>,
        enrolled_registries: std::sync::Mutex<Vec<String>>,
        repository_calls: std::sync::Mutex<Vec<(String, bool)>>,
        search_calls: std::sync::Mutex<SearchCallLog>,
        search_handler: std::sync::Mutex<Option<SearchHandler>>,
        persisted_custom_host: std::sync::Mutex<Option<String>>,
        custom_host_save_error: std::sync::Mutex<Option<String>>,
    }

    #[derive(Clone, Default)]
    struct DetailStub(std::sync::Arc<DetailStubState>);

    impl open_deveco_core::ProjectService for DetailStub {
        fn name(&self) -> &'static str {
            "ohpm-detail-stub"
        }
        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "OHPM Detail".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            Ok(std::fs::read_to_string(path).unwrap_or_default())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn search_ohpm_registry_in(
            &self,
            _: &Path,
            custom_host: Option<&str>,
            keywords: &str,
            page: u32,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmSearchResult> {
            let host = custom_host
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .map(ToOwned::to_owned);
            self.0
                .search_calls
                .lock()
                .unwrap()
                .push((keywords.to_owned(), page, host.clone()));
            if let Some(handler) = self.0.search_handler.lock().unwrap().clone() {
                return handler(keywords, page, host.as_deref());
            }
            let (registry, id) = match host.as_deref() {
                Some("https://repo-a.example.test/ohpm/") => (
                    "https://repo-a.example.test/ohpm/".to_owned(),
                    "custom-a-42".to_owned(),
                ),
                Some("https://repo-b.example.test/ohpm/") => (
                    "https://repo-b.example.test/ohpm/".to_owned(),
                    "custom-b-99".to_owned(),
                ),
                Some(other) => (other.to_owned(), "custom-other".to_owned()),
                None => (
                    store::DEFAULT_OHPM_REGISTRY.to_owned(),
                    "default-id-1".to_owned(),
                ),
            };
            Ok(open_deveco_core::OhpmSearchResult {
                registry: Some(registry),
                total: 1,
                page,
                pages: 1,
                rows: vec![OhpmRegistryPackage {
                    id: Some(id),
                    name: "shared-pkg".to_owned(),
                    description: "Shared package fixture".to_owned(),
                    org: Some("openharmony-sig".to_owned()),
                    author_name: "openharmony-sig".to_owned(),
                    latest_version: "1.0.0".to_owned(),
                    license: "MIT".to_owned(),
                    keywords: vec!["http".to_owned()],
                    likes: 0,
                    popularity: 0,
                }],
            })
        }
        fn fetch_ohpm_package_detail(
            &self,
            _: &Path,
            custom_host: Option<&str>,
            package_name: &str,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmPackageDetail> {
            self.0
                .detail_sources
                .lock()
                .unwrap()
                .push((package_name.to_owned(), custom_host.map(ToOwned::to_owned)));
            Ok(open_deveco_core::OhpmPackageDetail {
                name: package_name.to_owned(),
                version: "2.2.4".to_owned(),
                repository: Some("https://git.example.test/ohos/axios.git".to_owned()),
                versions: vec!["2.2.4".to_owned(), "2.2.3".to_owned()],
            })
        }
        fn fetch_ohpm_package_changelog(
            &self,
            _: &Path,
            custom_host: Option<&str>,
            package_name: &str,
            version: Option<&str>,
            language: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmPackageChangelog> {
            self.0
                .changelog_sources
                .lock()
                .unwrap()
                .push((package_name.to_owned(), custom_host.map(ToOwned::to_owned)));
            let version = version.unwrap_or("2.2.4").to_owned();
            self.0.changelog_calls.lock().unwrap().push((
                package_name.to_owned(),
                Some(version.clone()),
                language.map(ToOwned::to_owned),
            ));
            let content = match version.as_str() {
                "2.2.4" => Some("## v2.2.4\n\n- Newest changelog entry".to_owned()),
                "2.2.3" => Some("## v2.2.3\n\n- Older changelog entry".to_owned()),
                _ => None,
            };
            Ok(open_deveco_core::OhpmPackageChangelog {
                name: package_name.to_owned(),
                version,
                content,
            })
        }
        fn fetch_ohpm_package_readme(
            &self,
            _: &Path,
            custom_host: Option<&str>,
            package_name: &str,
            version: Option<&str>,
            language: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::OhpmPackageReadme> {
            self.0
                .readme_sources
                .lock()
                .unwrap()
                .push((package_name.to_owned(), custom_host.map(ToOwned::to_owned)));
            let version = version.unwrap_or("2.2.4").to_owned();
            self.0.readme_calls.lock().unwrap().push((
                package_name.to_owned(),
                Some(version.clone()),
                language.map(ToOwned::to_owned),
            ));
            let content = match (package_name, version.as_str()) {
                ("@ohos/axios", "2.2.4") => Some("# Axios README\n\nLatest docs"),
                ("@ohos/axios", "2.2.3") => Some("# Older README\n\nOlder docs"),
                ("@ohos/other", _) => Some("# Other README\n\nOther docs"),
                _ => None,
            };
            Ok(open_deveco_core::OhpmPackageReadme {
                name: package_name.to_owned(),
                version,
                content: content.map(ToOwned::to_owned),
                source_url: Some("https://content.example.test/README.md".to_owned()),
            })
        }
        fn update_ohpm_dependency_scoped(
            &self,
            _: &Path,
            _: OhpmDepScope,
            _: &str,
            _: Option<&str>,
        ) -> open_deveco_core::CoreResult<PathBuf> {
            self.0
                .updates
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(PathBuf::new())
        }
        fn ohpm_repository(
            &self,
            _: &Path,
            registry: &str,
            confirm: bool,
        ) -> open_deveco_core::CoreResult<bool> {
            self.0
                .repository_calls
                .lock()
                .unwrap()
                .push((registry.to_owned(), confirm));
            let mut enrolled = self.0.enrolled_registries.lock().unwrap();
            if enrolled
                .iter()
                .any(|existing| store::same_registry(existing, registry))
            {
                return Ok(true);
            }
            if confirm {
                enrolled.push(registry.to_owned());
                return Ok(true);
            }
            Ok(false)
        }
        fn list_ohpm_modules(&self, _: &Path) -> open_deveco_core::CoreResult<Vec<OhpmModuleDeps>> {
            Ok(self.0.modules.lock().unwrap().clone())
        }
        fn load_ohpm_custom_host(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(self.0.persisted_custom_host.lock().unwrap().clone())
        }
        fn save_ohpm_custom_host(&self, host: Option<&str>) -> open_deveco_core::CoreResult<()> {
            if let Some(err) = self.0.custom_host_save_error.lock().unwrap().clone() {
                return Err(open_deveco_core::CoreError::Internal(err));
            }
            *self.0.persisted_custom_host.lock().unwrap() = host
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(ToOwned::to_owned);
            Ok(())
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn LiveDetailHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
        });
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Open live detail", || {
                store::ohpm_detail::open(detail_fixture(), None);
            }))
            .child(primary_button("Open other live detail", || {
                store::ohpm_detail::open(
                    OhpmRegistryPackage {
                        name: "@ohos/other".to_owned(),
                        latest_version: "1.0.0".to_owned(),
                        ..detail_fixture()
                    },
                    None,
                );
            }))
            .child(ohpm_window_content())
    }

    #[test]
    fn package_detail_changelog_switches_versions_and_never_updates_the_package()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        let stub = DetailStub::default();
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(stub.clone()),
            ..original
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<LiveDetailHarness>());
        config.viewport = Size::new(Points(1100.), Points(760.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Open live detail")?;
        app.press("Open live detail")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("Basic information")?;
        // Wait for package metadata (and its version list) before switching.
        app.press("id:ohpm.detail.tab.other")?;
        app.wait_for("id:ohpm.detail.repository")?;
        app.press("id:ohpm.detail.tab.changelog")?;
        app.wait_for("Newest changelog entry")?;
        app.wait_for("id:ohpm.detail.changelog.version")?;
        {
            let calls = stub.0.changelog_calls.lock().unwrap();
            assert!(calls.iter().any(|(name, version, _)| {
                name == "@ohos/axios" && version.as_deref() == Some("2.2.4")
            }));
        }

        app.press("id:ohpm.detail.changelog.version")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Older changelog entry")?;
        assert!(!app.screen().matches("Newest changelog entry")?);
        {
            let calls = stub.0.changelog_calls.lock().unwrap();
            assert!(calls.iter().any(|(name, version, _)| {
                name == "@ohos/axios" && version.as_deref() == Some("2.2.3")
            }));
        }
        assert_eq!(stub.0.updates.load(std::sync::atomic::Ordering::SeqCst), 0);
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn package_detail_readme_tracks_package_and_version_switches() -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        let stub = DetailStub::default();
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(stub.clone()),
            ..original
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<LiveDetailHarness>());
        config.viewport = Size::new(Points(1100.), Points(760.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Open live detail")?;
        app.press("Open live detail")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.readme")?;
        app.wait_for("Latest docs")?;

        app.press("id:ohpm.detail.tab.changelog")?;
        app.wait_for("Newest changelog entry")?;
        app.press("id:ohpm.detail.changelog.version")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Older changelog entry")?;
        app.press("id:ohpm.detail.tab.basic")?;
        app.wait_for("Older docs")?;
        assert!(!app.screen().matches("Latest docs")?);

        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        app.press("Open other live detail")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.readme")?;
        app.wait_for("Other docs")?;
        assert!(!app.screen().matches("Older docs")?);

        let calls = stub.0.readme_calls.lock().unwrap();
        assert!(calls.iter().any(|(name, version, _)| {
            name == "@ohos/axios" && version.as_deref() == Some("2.2.4")
        }));
        assert!(calls.iter().any(|(name, version, _)| {
            name == "@ohos/axios" && version.as_deref() == Some("2.2.3")
        }));
        assert!(calls.iter().any(|(name, version, _)| {
            name == "@ohos/other" && version.as_deref() == Some("1.0.0")
        }));
        drop(calls);
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[component]
    fn PagedResults() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::seed_ohpm_results(1);
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Second", || store::seed_ohpm_results(2)))
            .child(primary_button("First", || store::seed_ohpm_results(1)))
            .child(view().flex_1().min_h(px(0.)).child(ohpm_online_column()))
    }

    #[test]
    fn flipping_between_unequal_pages_returns_to_the_first_row() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(620.), Points(620.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<PagedResults>())
        })
        .unwrap();
        let list = "id:ohpm.results";
        let marker = "id:ohpm.page-start";
        app.wait_for(marker)?;
        for (page, first) in [("Second", "sample-2-1"), ("First", "sample-1-1")] {
            let top = app.screen().layout(list)?.unwrap().bounds.top();
            app.scroll(list, px(5000.))?;
            assert!(app.screen().layout(marker)?.unwrap().bounds.top() < top);
            app.press(page)?;
            app.wait_for(first)?;
            assert_eq!(app.screen().layout(marker)?.unwrap().bounds.top(), top);
        }
        Ok(())
    }

    fn selection_fixture(name: &str, version: &str, description: &str) -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: Some(format!("{name}-id")),
            name: name.to_owned(),
            description: description.to_owned(),
            org: Some("openharmony-sig".to_owned()),
            author_name: "openharmony-sig".to_owned(),
            latest_version: version.to_owned(),
            license: "MIT".to_owned(),
            keywords: vec!["http".to_owned()],
            likes: 12,
            popularity: 34,
        }
    }

    #[component]
    fn SelectionHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::seed_ohpm_page(
                "demo",
                Some("https://registry.example.test/ohpm/"),
                1,
                2,
                vec![
                    selection_fixture("alpha", "1.2.3", "First package"),
                    selection_fixture("beta", "4.5.6", "Second package"),
                ],
            );
        });
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(ohpm_online_column()))
            .child(when(store::ohpm_detail::visible, detail::modal))
    }

    #[component]
    fn ResultRowHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::seed_ohpm_page(
                "demo",
                Some("https://registry.example.test/ohpm/"),
                1,
                2,
                vec![selection_fixture("alpha", "1.2.3", "First package")],
            );
        });
        view()
            .size_full()
            .p_3()
            .child(ohpm_package_card(store::OhpmResultEntry::new(
                selection_fixture("alpha", "1.2.3", "First package"),
                Some("https://registry.example.test/ohpm/".to_owned()),
                Some("https://registry.example.test/ohpm/".to_owned()),
            )))
            .child(when(store::ohpm_detail::visible, detail::modal))
    }

    #[test]
    fn selecting_a_result_highlights_it_and_updates_detail_fields() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SelectionHarness>());
        config.viewport = Size::new(Points(1100.), Points(760.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.result.alpha")?;
        app.wait_for("id:ohpm.result.beta")?;
        assert!(!app.screen().selected("id:ohpm.result.alpha")?);
        assert!(!app.screen().selected("id:ohpm.result.beta")?);

        app.press("id:ohpm.result.alpha")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.name")?;
        app.wait_for("1.2.3")?;
        app.wait_for("text:https://registry.example.test/ohpm/")?;
        app.wait_for("id:ohpm.detail.install")?;
        assert!(app.screen().enabled("id:ohpm.detail.install")?);
        assert!(app.screen().texts().iter().any(|text| {
            text.contains("entry/oh-package.json5") && text.contains("dependencies")
        }));
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        assert!(app.screen().selected("id:ohpm.result.alpha")?);
        assert!(!app.screen().selected("id:ohpm.result.beta")?);

        app.press("id:ohpm.result.beta")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("4.5.6")?;
        assert!(!app.screen().matches("text:1.2.3")?);
        assert!(app.screen().texts().iter().any(|text| {
            text.contains("entry/oh-package.json5") && text.contains("dependencies")
        }));
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        assert!(app.screen().selected("id:ohpm.result.beta")?);
        assert!(!app.screen().selected("id:ohpm.result.alpha")?);
        Ok(())
    }

    #[test]
    fn keyboard_activation_opens_detail_and_escape_returns_focus_to_the_row() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ResultRowHarness>());
        config.viewport = Size::new(Points(640.), Points(640.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.result.alpha")?;
        app.wait_for("id:ohpm.result.view.alpha")?;

        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("1.2.3")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        assert!(app.screen().selected("id:ohpm.result.alpha")?);

        // Escape returns focus to the selected row, so Enter opens it again.
        app.press_key("return")?;
        app.wait_for("id:ohpm.detail")?;
        Ok(())
    }

    #[test]
    fn narrow_window_returns_from_package_detail_to_the_result_list() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SelectionHarness>());
        config.viewport = Size::new(Points(360.), Points(620.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.result.alpha")?;
        app.press("id:ohpm.result.alpha")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.close")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;
        app.wait_for("id:ohpm.result.alpha")?;
        assert!(app.screen().selected("id:ohpm.result.alpha")?);
        Ok(())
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
                    .child(ohpm_package_card(store::OhpmResultEntry::new(
                        pkg, None, None,
                    )))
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

        app.press("依赖树与冲突")?;
        app.wait_for("仅看冲突")?;
        app.press("软件包")?;
        app.wait_for("在线仓库")?;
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
    fn checked(app: &Headless, id: &str) -> Result<Option<nsh_core::Checked>, String> {
        Ok(app.screen().accessibility_state(id)?.checked)
    }

    fn category_package(name: &str, keywords: &[&str]) -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: None,
            name: name.to_owned(),
            description: format!("{name} package"),
            org: None,
            author_name: "Demo".to_owned(),
            latest_version: "1.0.0".to_owned(),
            license: "MIT".to_owned(),
            keywords: keywords.iter().map(|item| (*item).to_owned()).collect(),
            likes: 1,
            popularity: 2,
        }
    }

    fn category_catalog_fixture() -> open_deveco_core::OhpmCategoryCatalog {
        use open_deveco_core::{OhpmCategory, OhpmCategoryCatalog};
        OhpmCategoryCatalog {
            registry: None,
            available: true,
            categories: vec![
                OhpmCategory {
                    name: "AI".into(),
                    name_en: Some("AI".into()),
                    packages: Vec::new(),
                    children: vec![OhpmCategory {
                        name: "Chat".into(),
                        name_en: Some("Chat".into()),
                        packages: vec!["ai-demo".into(), "demo".into()],
                        children: Vec::new(),
                    }],
                },
                OhpmCategory {
                    name: "UI".into(),
                    name_en: Some("UI".into()),
                    packages: vec!["demo-ui".into(), "demo-widget".into()],
                    children: Vec::new(),
                },
                OhpmCategory {
                    name: "构建".into(),
                    name_en: Some("Build".into()),
                    packages: vec!["builder".into()],
                    children: Vec::new(),
                },
            ],
            packages: vec![
                category_package("ai-demo", &["ai"]),
                category_package("demo", &["http"]),
                category_package("demo-ui", &["ui"]),
                category_package("demo-widget", &["ui"]),
                category_package("builder", &["build"]),
            ],
        }
    }

    #[component]
    fn CategoryKeyboardHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::seed_ohpm_categories(category_catalog_fixture());
        });
        view()
            .size_full()
            .flex_col()
            .child(
                text_field()
                    .auto_focus(true)
                    .test_id("ohpm.categories.before"),
            )
            .child(category_filter())
            .child(
                text(move || format!("rows {}", store::ohpm_results().len()))
                    .test_id("ohpm.categories.row-count"),
            )
            .child(text(store::ohpm_page_summary))
            .child(text(move || {
                store::ohpm_results()
                    .into_iter()
                    .map(|package| package.name)
                    .collect::<Vec<_>>()
                    .join(",")
            }))
    }

    #[test]
    fn category_tree_keyboard_open_select_cancel_and_escape_returns_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CategoryKeyboardHarness>());
        config.viewport = Size::new(px(900.), px(600.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("rows 1")?;
        app.wait_for("25 · 2/3")?;
        assert_eq!(app.screen().count("id:ohpm.categories.menu")?, 0);

        // Tab from the preceding field reaches the category trigger; Return opens it.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.categories.menu")?;
        app.wait_for("id:ohpm.categories.all")?;
        assert_eq!(
            checked(&app, "id:ohpm.categories.all")?,
            Some(nsh_core::Checked::False)
        );
        app.wait_for("id:ohpm.category.0")?;
        app.wait_for("id:ohpm.category.1")?;
        app.wait_for("id:ohpm.category.2")?;
        assert_eq!(app.screen().count("id:ohpm.category.0.0")?, 0);

        // Expand AI, select its subtree, and combine with the current "demo" keyword.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.category.0.0")?;
        app.press_key("tab")?;
        app.press_key("space")?;
        app.wait_for("rows 2")?;
        app.wait_for("2 · 1/1")?;
        assert_eq!(
            checked(&app, "id:ohpm.categories.all")?,
            Some(nsh_core::Checked::Mixed)
        );
        assert_eq!(
            checked(&app, "id:ohpm.category.0")?,
            Some(nsh_core::Checked::True)
        );

        // Adding UI keeps the partial state; All selects the remaining categories.
        app.press("id:ohpm.category.1")?;
        app.wait_for("rows 4")?;
        assert_eq!(
            checked(&app, "id:ohpm.categories.all")?,
            Some(nsh_core::Checked::Mixed)
        );
        app.press("id:ohpm.categories.all")?;
        assert_eq!(
            checked(&app, "id:ohpm.categories.all")?,
            Some(nsh_core::Checked::True)
        );
        app.wait_for("rows 4")?;

        // Escape closes the popup and returns focus to the trigger.
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.categories.menu", std::time::Duration::from_secs(1))?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.categories.menu")?;
        app.wait_for("id:ohpm.categories.all")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.categories.menu", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[component]
    fn CategoryUnavailableHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::seed_ohpm_categories_unavailable(None);
        });
        view()
            .size_full()
            .flex_col()
            .child(
                text_field()
                    .auto_focus(true)
                    .test_id("ohpm.categories.before"),
            )
            .child(category_filter())
            .child(text(store::ohpm_page_summary))
            .child(text(move || {
                store::ohpm_results()
                    .into_iter()
                    .map(|package| package.name)
                    .collect::<Vec<_>>()
                    .join(",")
            }))
            .child(
                text(move || {
                    format!(
                        "deps {}",
                        store::ohpm_active_module()
                            .map(|module| module.dependencies.len())
                            .unwrap_or(0)
                    )
                })
                .test_id("ohpm.categories.deps"),
            )
    }

    #[test]
    fn category_unavailable_hint_keeps_search_results_and_local_dependencies() -> Result<(), String>
    {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<CategoryUnavailableHarness>());
        config.viewport = Size::new(px(900.), px(500.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("25 · 2/3")?;
        app.wait_for("demo")?;
        app.wait_for("deps 1")?;

        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.categories.menu")?;
        app.wait_for("This registry does not provide category metadata.")?;
        app.wait_for("id:ohpm.categories.retry")?;
        assert_eq!(app.screen().count("id:ohpm.categories.all")?, 0);
        // Missing metadata does not turn the existing keyword search into an empty result.
        app.wait_for("25 · 2/3")?;
        app.wait_for("demo")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.categories.menu", std::time::Duration::from_secs(1))?;
        app.wait_for("25 · 2/3")?;
        Ok(())
    }

    #[component]
    fn SourceSwitchHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::clear_ohpm_results();
            if store::ohpm_use_custom_host() {
                store::toggle_ohpm_custom_host();
            }
            store::set_ohpm_custom_host(String::new());
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(ohpm_online_column()))
            .child(when(store::ohpm_detail::visible, detail::modal))
    }

    #[test]
    fn switching_registries_keeps_result_source_and_opens_original_detail_across_default_and_custom_hosts()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        let stub = DetailStub::default();
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(stub.clone()),
            ..original
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SourceSwitchHarness>());
        config.viewport = Size::new(Points(720.), Points(760.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.search")?;
        assert_eq!(
            checked(&app, "id:ohpm.custom-host-toggle")?,
            Some(nsh_core::Checked::False)
        );

        // 1. Search Default registry, then switch to Custom B without re-searching.
        app.press("id:ohpm.search")?;
        app.wait_for("id:ohpm.result.view.shared-pkg")?;
        app.wait_for("id:ohpm.result.source.shared-pkg")?;
        app.wait_for("ohpm.openharmony.cn/ohpm")?;
        assert_eq!(app.screen().count("id:ohpm.stale-source")?, 0);

        app.press("id:ohpm.custom-host-toggle")?;
        app.wait_for("id:ohpm.custom-host-input")?;
        assert_eq!(
            checked(&app, "id:ohpm.custom-host-toggle")?,
            Some(nsh_core::Checked::True)
        );
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-b.example.test/ohpm/",
        )?;
        app.wait_for("id:ohpm.stale-source")?;
        app.wait_for("id:ohpm.clear-results")?;

        app.press("id:ohpm.result.view.shared-pkg")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("id:ohpm.detail.source")?;
        app.wait_for("text:https://ohpm.openharmony.cn/ohpm/")?;
        assert!(
            !app.screen()
                .texts()
                .contains(&"https://repo-b.example.test/ohpm/")
        );
        assert_eq!(
            stub.0.detail_sources.lock().unwrap().last().cloned(),
            Some((
                "shared-pkg".to_owned(),
                Some("https://ohpm.openharmony.cn/ohpm/".to_owned()),
            ))
        );
        assert_eq!(
            stub.0.changelog_sources.lock().unwrap().last().cloned(),
            Some((
                "shared-pkg".to_owned(),
                Some("https://ohpm.openharmony.cn/ohpm/".to_owned()),
            ))
        );
        assert_eq!(
            stub.0.readme_sources.lock().unwrap().last().cloned(),
            Some((
                "shared-pkg".to_owned(),
                Some("https://ohpm.openharmony.cn/ohpm/".to_owned()),
            ))
        );
        app.press("id:ohpm.detail.registry")?;
        assert_eq!(
            app.screen().opened_urls(),
            ["https://ohpm.openharmony.cn/#/cn/detail/shared-pkg"]
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;

        // 2. Search Custom A (same name/version/popularity as Default), edit to Custom B without re-searching.
        app.clear("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-a.example.test/ohpm/",
        )?;
        app.press("id:ohpm.search")?;
        app.wait_for("repo-a.example.test/ohpm")?;
        app.wait_for_gone("id:ohpm.stale-source", std::time::Duration::from_secs(1))?;

        app.clear("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-b.example.test/ohpm/",
        )?;
        app.wait_for("id:ohpm.stale-source")?;
        app.press("id:ohpm.result.view.shared-pkg")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("text:https://repo-a.example.test/ohpm/")?;
        assert!(
            !app.screen()
                .texts()
                .contains(&"https://repo-b.example.test/ohpm/")
        );
        assert_eq!(
            stub.0.detail_sources.lock().unwrap().last().cloned(),
            Some((
                "shared-pkg".to_owned(),
                Some("https://repo-a.example.test/ohpm/".to_owned()),
            ))
        );
        app.press("id:ohpm.detail.registry")?;
        assert_eq!(
            app.screen().opened_urls().last().map(String::as_str),
            Some("https://repo-a.example.test/ohpm/#/cn/detail/shared-pkg?id=custom-a-42")
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;

        // 3. Re-align to Custom A, then toggle custom host OFF (back to Default) without re-searching.
        app.clear("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-a.example.test/ohpm/",
        )?;
        app.wait_for_gone("id:ohpm.stale-source", std::time::Duration::from_secs(1))?;

        app.press("id:ohpm.custom-host-toggle")?;
        assert_eq!(
            checked(&app, "id:ohpm.custom-host-toggle")?,
            Some(nsh_core::Checked::False)
        );
        app.wait_for("id:ohpm.stale-source")?;
        app.press("id:ohpm.result.view.shared-pkg")?;
        app.wait_for("id:ohpm.detail")?;
        app.wait_for("text:https://repo-a.example.test/ohpm/")?;
        assert_eq!(
            stub.0.detail_sources.lock().unwrap().last().cloned(),
            Some((
                "shared-pkg".to_owned(),
                Some("https://repo-a.example.test/ohpm/".to_owned()),
            ))
        );
        app.press("id:ohpm.detail.registry")?;
        assert_eq!(
            app.screen().opened_urls().last().map(String::as_str),
            Some("https://repo-a.example.test/ohpm/#/cn/detail/shared-pkg?id=custom-a-42")
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;

        // Clearing stale results removes old cards and clears the stale banner cleanly.
        app.press("id:ohpm.clear-results")?;
        app.wait_for_gone(
            "id:ohpm.result.shared-pkg",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone("id:ohpm.stale-source", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    type OhpmRunCalls = Vec<(open_deveco_core::OhpmOperation, Option<String>)>;

    #[derive(Clone, Default)]
    struct InstallBuildStub(
        std::sync::Arc<std::sync::Mutex<OhpmRunCalls>>,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    );

    impl open_deveco_core::BuildService for InstallBuildStub {
        fn name(&self) -> &'static str {
            "ohpm-install-build-stub"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn run_ohpm_with_proxy(
            &self,
            _: &Path,
            operation: &open_deveco_core::OhpmOperation,
            registry: Option<&str>,
            _: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            self.0
                .lock()
                .unwrap()
                .push((operation.clone(), registry.map(ToOwned::to_owned)));
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(open_deveco_core::BuildReport::default())
        }
    }

    static MANUAL_VS_RESULT_RUNS: std::sync::OnceLock<
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    > = std::sync::OnceLock::new();

    #[component]
    fn ManualVsResultInstallHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::clear_ohpm_results();
            if store::ohpm_use_custom_host() {
                store::toggle_ohpm_custom_host();
            }
            store::set_ohpm_custom_host(String::new());
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        let run_count = MANUAL_VS_RESULT_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                let busy = store::ohpm_busy();
                let notice = store::ohpm_notice().is_some();
                format!(
                    "ohpm-runs={} busy={busy} notice={notice}",
                    run_count.load(std::sync::atomic::Ordering::SeqCst)
                )
            }))
            .child(ohpm_window_content())
    }

    #[test]
    fn manual_add_uses_active_repository_while_search_card_uses_origin_and_confirmation_matches()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        let stub = DetailStub::default();
        *stub.0.modules.lock().unwrap() = vec![OhpmModuleDeps {
            module_name: "entry".into(),
            oh_package_path: PathBuf::from("entry/oh-package.json5"),
            package_dir: PathBuf::from("entry"),
            dependencies: vec![("demo".into(), "1.0.0".into())],
            ..Default::default()
        }];
        let runs = MANUAL_VS_RESULT_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        let builds = InstallBuildStub(Default::default(), runs);
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(stub.clone()),
            build: std::sync::Arc::new(builds.clone()),
            ..original
        });
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ManualVsResultInstallHarness>());
        config.viewport = Size::new(Points(1160.), Points(900.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.search")?;
        app.wait_for("id:ohpm.manual-source")?;
        app.wait_for("Active registry: ohpm.openharmony.cn/ohpm")?;

        // 1. Search Source A (Custom A) so shared-pkg card is bound to repo-a.
        app.press("id:ohpm.custom-host-toggle")?;
        app.wait_for("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-a.example.test/ohpm/",
        )?;
        app.press("id:ohpm.search")?;
        app.wait_for("id:ohpm.result.install.shared-pkg")?;
        app.wait_for("repo-a.example.test/ohpm")?;
        app.wait_for("Active registry: repo-a.example.test/ohpm")?;

        // 2. Switch active repository to Source B while keeping stale Source A card.
        app.clear("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-b.example.test/ohpm/",
        )?;
        app.wait_for("id:ohpm.stale-source")?;
        app.wait_for("Active registry: repo-b.example.test/ohpm")?;
        app.wait_for("id:ohpm.result.source.shared-pkg")?;
        assert!(app.screen().matches("repo-a.example.test/ohpm")?);

        // 3. Manual add of same-named shared-pkg must confirm & install from Source B, never Source A.
        app.type_text("id:ohpm.manual-name", "shared-pkg")?;
        app.type_text("id:ohpm.manual-version", "1.0.0")?;
        app.press("id:ohpm.manual-add")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        app.wait_for("id:ohpm.registry-confirm-package")?;
        app.wait_for("id:ohpm.registry-confirm-source")?;
        assert!(
            app.screen()
                .texts()
                .contains(&"https://repo-b.example.test/ohpm/")
        );
        assert!(
            !app.screen()
                .texts()
                .contains(&"https://repo-a.example.test/ohpm/")
        );

        // Escape cancels pending registry confirmation without installing or losing manual inputs.
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;
        assert!(builds.0.lock().unwrap().is_empty());

        app.press("id:ohpm.manual-add")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        app.press("id:ohpm.registry-confirm-approve")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("ohpm-runs=1 busy=false notice=true")?;

        // Manual add of a package absent from search results also targets Source B (already enrolled).
        app.clear("id:ohpm.manual-name")?;
        app.clear("id:ohpm.manual-version")?;
        app.type_text("id:ohpm.manual-name", "manual-only")?;
        app.type_text("id:ohpm.manual-version", "2.0.0")?;
        app.press("id:ohpm.manual-add")?;
        app.wait_for("ohpm-runs=2 busy=false notice=true")?;

        // 4. Stale search card install still confirms & installs from Source A while active is Source B.
        app.press("id:ohpm.result.install.shared-pkg")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        assert!(
            app.screen()
                .texts()
                .contains(&"https://repo-a.example.test/ohpm/")
        );
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;

        // Installing from the package detail modal raises registry confirmation on top of detail.
        app.press("id:ohpm.result.view.shared-pkg")?;
        app.wait_for("id:ohpm.detail")?;
        app.press("id:ohpm.detail.install")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        assert!(
            app.screen()
                .texts()
                .contains(&"https://repo-a.example.test/ohpm/")
        );
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:ohpm.detail")?;

        app.press("id:ohpm.detail.install")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        app.press("id:ohpm.registry-confirm-approve")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("ohpm-runs=3 busy=false notice=true")?;
        app.press("id:ohpm.detail.close")?;
        app.wait_for_gone("id:ohpm.detail", std::time::Duration::from_secs(1))?;

        // 5. Default-origin card install stays on Default even after switching to Custom B,
        // and manual add after switching back to Default ignores Custom A stale results.
        app.press("id:ohpm.custom-host-toggle")?;
        app.press("id:ohpm.search")?;
        app.wait_for("ohpm.openharmony.cn/ohpm")?;
        app.wait_for_gone("id:ohpm.stale-source", std::time::Duration::from_secs(1))?;

        app.press("id:ohpm.custom-host-toggle")?;
        app.wait_for("id:ohpm.stale-source")?;
        app.wait_for("Active registry: repo-b.example.test/ohpm")?;
        app.press("id:ohpm.result.install.shared-pkg")?;
        app.wait_for("id:ohpm.registry-confirm")?;
        assert!(app.screen().texts().contains(&store::DEFAULT_OHPM_REGISTRY));
        app.press("id:ohpm.registry-confirm-approve")?;
        app.wait_for_gone(
            "id:ohpm.registry-confirm",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("ohpm-runs=4 busy=false notice=true")?;

        // Search Custom A, then toggle back to Default without re-searching -> manual add uses Default.
        app.clear("id:ohpm.custom-host-input")?;
        app.type_text(
            "id:ohpm.custom-host-input",
            "https://repo-a.example.test/ohpm/",
        )?;
        app.press("id:ohpm.search")?;
        app.wait_for("repo-a.example.test/ohpm")?;
        app.wait_for_gone("id:ohpm.stale-source", std::time::Duration::from_secs(1))?;
        app.press("id:ohpm.custom-host-toggle")?;
        app.wait_for("id:ohpm.stale-source")?;
        app.wait_for("Active registry: ohpm.openharmony.cn/ohpm")?;
        app.type_text("id:ohpm.manual-name", "shared-pkg")?;
        app.type_text("id:ohpm.manual-version", "3.0.0")?;
        app.press("id:ohpm.manual-add")?;
        app.wait_for("ohpm-runs=5 busy=false notice=true")?;

        assert_eq!(
            builds.0.lock().unwrap().clone(),
            vec![
                (
                    open_deveco_core::OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "shared-pkg".into(),
                        version: "1.0.0".into(),
                    },
                    Some("https://repo-b.example.test/ohpm/".into()),
                ),
                (
                    open_deveco_core::OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "manual-only".into(),
                        version: "2.0.0".into(),
                    },
                    Some("https://repo-b.example.test/ohpm/".into()),
                ),
                (
                    open_deveco_core::OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "shared-pkg".into(),
                        version: "1.0.0".into(),
                    },
                    Some("https://repo-a.example.test/ohpm/".into()),
                ),
                (
                    open_deveco_core::OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "shared-pkg".into(),
                        version: "1.0.0".into(),
                    },
                    Some(store::DEFAULT_OHPM_REGISTRY.into()),
                ),
                (
                    open_deveco_core::OhpmOperation::Add {
                        scope: OhpmDepScope::Dependencies,
                        name: "shared-pkg".into(),
                        version: "3.0.0".into(),
                    },
                    Some(store::DEFAULT_OHPM_REGISTRY.into()),
                ),
            ]
        );
        assert_eq!(
            stub.0.repository_calls.lock().unwrap().clone(),
            vec![
                ("https://repo-b.example.test/ohpm/".into(), false),
                ("https://repo-b.example.test/ohpm/".into(), false),
                ("https://repo-b.example.test/ohpm/".into(), true),
                ("https://repo-b.example.test/ohpm/".into(), false),
                ("https://repo-a.example.test/ohpm/".into(), false),
                ("https://repo-a.example.test/ohpm/".into(), false),
                ("https://repo-a.example.test/ohpm/".into(), false),
                ("https://repo-a.example.test/ohpm/".into(), true),
                (store::DEFAULT_OHPM_REGISTRY.into(), false),
                (store::DEFAULT_OHPM_REGISTRY.into(), true),
                (store::DEFAULT_OHPM_REGISTRY.into(), false),
            ]
        );
        Ok(())
    }

    type SearchGate = std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;

    #[component]
    fn PaginationHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::set_ohpm_search_query(String::new());
            store::clear_ohpm_results();
            if store::ohpm_use_custom_host() {
                store::toggle_ohpm_custom_host();
            }
            store::set_ohpm_custom_host(String::new());
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(ohpm_online_column()))
    }

    fn wait_flag(flag: &SearchGate) {
        let (lock, cvar) = &**flag;
        let mut ready = lock.lock().unwrap();
        while !*ready {
            ready = cvar.wait(ready).unwrap();
        }
    }

    fn signal_flag(flag: &SearchGate) {
        let (lock, cvar) = &**flag;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }

    #[test]
    fn query_edit_locks_old_pagination_ignores_stale_responses_and_resets_submit_to_page_one()
    -> Result<(), String> {
        let wait_timeout = std::time::Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let original = crate::services::app_services();
            let _restore = RestoreServices(original.clone());
            let gate_entered: SearchGate =
                std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let gate_release: SearchGate =
                std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let gate_finished: SearchGate =
                std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let gate_armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

            let entered = gate_entered.clone();
            let release = gate_release.clone();
            let finished = gate_finished.clone();
            let armed = gate_armed.clone();

            let stub = DetailStub::default();
            *stub.0.search_handler.lock().unwrap() =
                Some(std::sync::Arc::new(move |keywords, page, host| {
                    if keywords == "alpha"
                        && page == 2
                        && armed.swap(false, std::sync::atomic::Ordering::SeqCst)
                    {
                        signal_flag(&entered);
                        wait_flag(&release);
                        signal_flag(&finished);
                    }
                    let (total, prefix) = match keywords {
                        "alpha" => (12, "alpha"),
                        "beta" => (8, "beta"),
                        "gamma" => (4, "gamma"),
                        other => (1, other),
                    };
                    let host_name = host.map(ToOwned::to_owned);
                    let row = |suffix: &str| {
                        let mut pkg = selection_fixture(
                            &format!("{prefix}-p{page}-{suffix}"),
                            "1.0.0",
                            &format!("{prefix} result page {page}"),
                        );
                        pkg.id = host_name.clone();
                        pkg
                    };
                    Ok(open_deveco_core::OhpmSearchResult {
                        registry: host_name.clone(),
                        total,
                        page,
                        pages: 2,
                        rows: vec![row("a"), row("b")],
                    })
                }));
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(stub.clone()),
                ..original
            });
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<PaginationHarness>());
            config.viewport = Size::new(Points(760.), Points(760.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();
            app.wait_for("id:ohpm.query")?;
            app.wait_for("id:ohpm.search")?;

            // 1. Search A ("alpha") with 2 pages.
            app.type_text("id:ohpm.query", "alpha")?;
            app.press("id:ohpm.search")?;
            app.wait_for("alpha-p1-a")?;
            app.wait_for("12 · 1/2")?;
            assert!(!app.screen().enabled("id:ohpm.previous")?);
            assert!(app.screen().enabled("id:ohpm.next")?);

            // 2. Edit query A -> B without Enter: old pagination locks so B cannot request page 2.
            app.clear("id:ohpm.query")?;
            app.type_text("id:ohpm.query", "beta")?;
            app.wait_until("stale query locks next button", wait_timeout, |screen| {
                screen.enabled("id:ohpm.next") == Ok(false)
            })?;
            assert!(!app.screen().enabled("id:ohpm.previous")?);
            assert!(app.screen().matches("alpha-p1-a")?);
            assert!(app.screen().matches("12 · 1/2")?);
            assert!(app.press("id:ohpm.next").is_err());
            assert_eq!(
                stub.0.search_calls.lock().unwrap().as_slice(),
                &[("alpha".to_owned(), 1, None)]
            );

            // 3. Submit B with Enter -> resets cleanly to page 1 of B with zero A rows, then pages to 2.
            app.press_key("return")?;
            app.wait_for("beta-p1-a")?;
            app.wait_for("8 · 1/2")?;
            assert!(!app.screen().matches("alpha-p1-a")?);
            assert!(!app.screen().enabled("id:ohpm.previous")?);
            assert!(app.screen().enabled("id:ohpm.next")?);
            assert!(
                stub.0
                    .search_calls
                    .lock()
                    .unwrap()
                    .contains(&("beta".to_owned(), 1, None))
            );
            assert!(
                !stub
                    .0
                    .search_calls
                    .lock()
                    .unwrap()
                    .contains(&("beta".to_owned(), 2, None))
            );

            app.press("id:ohpm.next")?;
            app.wait_for("beta-p2-a")?;
            app.wait_for("8 · 2/2")?;
            assert!(!app.screen().matches("beta-p1-a")?);
            assert!(app.screen().enabled("id:ohpm.previous")?);
            assert!(!app.screen().enabled("id:ohpm.next")?);

            // 4. Stale in-flight page-2 request returning after editing to C ("gamma") cannot overwrite state.
            app.clear("id:ohpm.query")?;
            app.type_text("id:ohpm.query", "alpha")?;
            app.press("id:ohpm.search")?;
            app.wait_for("alpha-p1-a")?;
            app.wait_for("12 · 1/2")?;

            gate_armed.store(true, std::sync::atomic::Ordering::SeqCst);
            app.press("id:ohpm.next")?;
            wait_flag(&gate_entered);
            assert!(!app.screen().enabled("id:ohpm.search")?);
            assert!(!app.screen().enabled("id:ohpm.next")?);
            assert!(app.screen().enabled("id:ohpm.query")?);

            app.clear("id:ohpm.query")?;
            app.type_text("id:ohpm.query", "gamma")?;
            app.wait_until("search re-enabled on draft edit", wait_timeout, |screen| {
                screen.enabled("id:ohpm.search") == Ok(true)
            })?;
            assert!(!app.screen().enabled("id:ohpm.next")?);

            signal_flag(&gate_release);
            wait_flag(&gate_finished);
            std::thread::sleep(std::time::Duration::from_millis(50));
            app.wait_for("alpha-p1-a")?;
            app.wait_for("12 · 1/2")?;
            assert!(!app.screen().matches("alpha-p2-a")?);
            assert!(!app.screen().matches("12 · 2/2")?);

            app.press("id:ohpm.search")?;
            app.wait_for("gamma-p1-a")?;
            app.wait_for("4 · 1/2")?;
            assert!(!app.screen().matches("alpha-p1-a")?);
            assert!(!app.screen().matches("alpha-p2-a")?);
            assert!(app.screen().enabled("id:ohpm.next")?);

            // 5. Editing the active registry host also locks stale pagination in both Light & Dark themes.
            app.press("id:ohpm.custom-host-toggle")?;
            app.wait_for("id:ohpm.custom-host-input")?;
            app.type_text(
                "id:ohpm.custom-host-input",
                "https://repo-b.example.test/ohpm/",
            )?;
            app.wait_for("id:ohpm.stale-source")?;
            assert!(!app.screen().enabled("id:ohpm.previous")?);
            assert!(!app.screen().enabled("id:ohpm.next")?);
        }
        Ok(())
    }

    static MANUAL_VERSION_UI_RUNS: std::sync::OnceLock<
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    > = std::sync::OnceLock::new();

    #[component]
    fn ManualVersionHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::set_ohpm_search_query(String::new());
            store::clear_ohpm_results();
            if store::ohpm_use_custom_host() {
                store::toggle_ohpm_custom_host();
            }
            store::set_ohpm_custom_host(String::new());
            reset_workspace();
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        let run_count = MANUAL_VERSION_UI_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!(
                    "ver-ui-runs={} busy={}",
                    run_count.load(std::sync::atomic::Ordering::SeqCst),
                    store::ohpm_busy()
                )
            }))
            .child(ohpm_window_content())
    }

    #[test]
    fn manual_add_preserves_exact_range_and_empty_versions_across_themes() -> Result<(), String> {
        let dir = std::env::temp_dir()
            .join("open-deveco-manual-version-ui")
            .join("entry");
        let runs = MANUAL_VERSION_UI_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let original = crate::services::app_services();
            let _restore = RestoreServices(original.clone());
            let stub = DetailStub::default();
            *stub.0.modules.lock().unwrap() = vec![OhpmModuleDeps {
                module_name: "entry".into(),
                oh_package_path: dir.join("oh-package.json5"),
                package_dir: dir.clone(),
                ..Default::default()
            }];
            stub.0
                .enrolled_registries
                .lock()
                .unwrap()
                .push(store::DEFAULT_OHPM_REGISTRY.to_owned());
            runs.store(0, std::sync::atomic::Ordering::SeqCst);
            let builds = InstallBuildStub(Default::default(), runs.clone());
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(stub.clone()),
                build: std::sync::Arc::new(builds.clone()),
                ..original
            });
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ManualVersionHarness>());
            config.viewport = Size::new(Points(1160.), Points(900.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();
            app.wait_for("id:ohpm.manual-name")?;
            app.wait_for("id:ohpm.manual-version")?;
            app.wait_for("id:ohpm.manual-version-hint")?;
            app.wait_for("Exact (1.2.3), range (^1.2.3, ~1.2.3), or blank for latest.")?;

            // 1. Exact version "1.2.3" displays verbatim preview and submits verbatim.
            app.type_text("id:ohpm.manual-name", "demo-exact")?;
            app.type_text("id:ohpm.manual-version", "1.2.3")?;
            app.wait_for("Target dependency: demo-exact@1.2.3")?;
            app.press("id:ohpm.manual-add")?;
            app.wait_for("ver-ui-runs=1 busy=false")?;

            // 2. Caret range "^1.2.3" submitted via Enter inside version field.
            app.type_text("id:ohpm.manual-name", "demo-caret")?;
            app.type_text("id:ohpm.manual-version", "^1.2.3")?;
            app.wait_for("Target dependency: demo-caret@^1.2.3")?;
            app.press_key("return")?;
            app.wait_for("ver-ui-runs=2 busy=false")?;

            // 3. Tilde range "~1.2.3".
            app.type_text("id:ohpm.manual-name", "demo-tilde")?;
            app.type_text("id:ohpm.manual-version", "~1.2.3")?;
            app.wait_for("Target dependency: demo-tilde@~1.2.3")?;
            app.press("id:ohpm.manual-add")?;
            app.wait_for("ver-ui-runs=3 busy=false")?;

            // 4. Comparator range ">=1.2.0 <2.0.0".
            app.type_text("id:ohpm.manual-name", "demo-range")?;
            app.type_text("id:ohpm.manual-version", ">=1.2.0 <2.0.0")?;
            app.wait_for("Target dependency: demo-range@>=1.2.0 <2.0.0")?;
            app.press("id:ohpm.manual-add")?;
            app.wait_for("ver-ui-runs=4 busy=false")?;

            // 5. Empty version shows latest preview and submits empty version spec.
            app.type_text("id:ohpm.manual-name", "demo-latest")?;
            app.wait_for("Target dependency: demo-latest@latest")?;
            app.press("id:ohpm.manual-add")?;
            app.wait_for("ver-ui-runs=5 busy=false")?;
            assert!(
                app.screen()
                    .layout("id:ohpm.manual-version-hint")?
                    .is_some()
            );

            assert_eq!(
                builds.0.lock().unwrap().clone(),
                vec![
                    (
                        open_deveco_core::OhpmOperation::Add {
                            scope: OhpmDepScope::Dependencies,
                            name: "demo-exact".into(),
                            version: "1.2.3".into(),
                        },
                        Some(store::DEFAULT_OHPM_REGISTRY.into()),
                    ),
                    (
                        open_deveco_core::OhpmOperation::Add {
                            scope: OhpmDepScope::Dependencies,
                            name: "demo-caret".into(),
                            version: "^1.2.3".into(),
                        },
                        Some(store::DEFAULT_OHPM_REGISTRY.into()),
                    ),
                    (
                        open_deveco_core::OhpmOperation::Add {
                            scope: OhpmDepScope::Dependencies,
                            name: "demo-tilde".into(),
                            version: "~1.2.3".into(),
                        },
                        Some(store::DEFAULT_OHPM_REGISTRY.into()),
                    ),
                    (
                        open_deveco_core::OhpmOperation::Add {
                            scope: OhpmDepScope::Dependencies,
                            name: "demo-range".into(),
                            version: ">=1.2.0 <2.0.0".into(),
                        },
                        Some(store::DEFAULT_OHPM_REGISTRY.into()),
                    ),
                    (
                        open_deveco_core::OhpmOperation::Add {
                            scope: OhpmDepScope::Dependencies,
                            name: "demo-latest".into(),
                            version: String::new(),
                        },
                        Some(store::DEFAULT_OHPM_REGISTRY.into()),
                    ),
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn scope_empty_state_separates_unconfigured_groups_from_empty_filter_results() {
        assert_eq!(scope_empty_state(0, 0), Some(ScopeEmptyKind::Unconfigured));
        assert_eq!(
            scope_empty_state(0, 2),
            Some(ScopeEmptyKind::NoFilterMatches)
        );
        assert_eq!(scope_empty_state(1, 2), None);
        assert_eq!(scope_empty_state(2, 2), None);
        assert_eq!(scope_count_label(0, 0), SharedString::from("0"));
        assert_eq!(scope_count_label(0, 2), SharedString::from("0/2"));
        assert_eq!(scope_count_label(1, 2), SharedString::from("1/2"));
        assert_eq!(scope_count_label(2, 2), SharedString::from("2"));

        for lang in [
            crate::i18n::LanguageOption::En,
            crate::i18n::LanguageOption::ZhCn,
            crate::i18n::LanguageOption::ZhTw,
            crate::i18n::LanguageOption::Ru,
        ] {
            let empty = crate::i18n::startup_message(lang, "panels.ohpm_scope_empty");
            let no_match = crate::i18n::startup_message(lang, "panels.ohpm_scope_no_match");
            let clear = crate::i18n::startup_message(lang, "panels.ohpm_clear_filter");
            assert!(!empty.is_empty());
            assert!(!no_match.is_empty());
            assert!(!clear.is_empty());
            assert_ne!(empty, no_match);
        }
    }

    #[component]
    fn InstalledFilterHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::refresh_ohpm_modules();
            store::set_ohpm_search_query(String::new());
            store::clear_ohpm_results();
            reset_workspace();
        });
        view().size_full().flex_col().child(ohpm_window_content())
    }

    #[test]
    fn installed_filter_distinguishes_empty_scopes_zero_matches_partial_hits_and_clear()
    -> Result<(), String> {
        let dir = std::env::temp_dir()
            .join("open-deveco-ohpm-installed-filter")
            .join("entry");
        let empty_dir = std::env::temp_dir()
            .join("open-deveco-ohpm-installed-filter")
            .join("empty_mod");
        let gone = std::time::Duration::from_secs(1);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let original = crate::services::app_services();
            let _restore = RestoreServices(original.clone());
            let stub = DetailStub::default();
            *stub.0.modules.lock().unwrap() = vec![
                OhpmModuleDeps {
                    module_name: "entry".into(),
                    oh_package_path: dir.join("oh-package.json5"),
                    package_dir: dir.clone(),
                    dependencies: vec![
                        ("@ohos/crypto".into(), "^1.0.0".into()),
                        ("@ohos/zlib".into(), "^2.0.0".into()),
                    ],
                    dev_dependencies: vec![
                        ("@ohos/hypium".into(), "^1.0.15".into()),
                        ("@ohos/axios-mock".into(), "^0.2.0".into()),
                    ],
                    dynamic_dependencies: Vec::new(),
                    ..Default::default()
                },
                OhpmModuleDeps {
                    module_name: "empty_mod".into(),
                    oh_package_path: empty_dir.join("oh-package.json5"),
                    package_dir: empty_dir.clone(),
                    ..Default::default()
                },
            ];
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(stub),
                ..original
            });
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<InstalledFilterHarness>());
            config.viewport = Size::new(Points(1160.), Points(900.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:ohpm.filter-installed")?;
            app.wait_for("id:ohpm.scope-dependencies >> @ohos/crypto")?;
            app.wait_for("id:ohpm.scope-devDependencies >> @ohos/hypium")?;
            app.wait_for("id:ohpm.scope-dynamicDependencies >> 0")?;
            app.wait_for("id:ohpm.scope-dynamicDependencies >> No dependencies in this scope")?;

            // 1. Active filter matching zero packages: configured scopes show 0/N + filter empty
            // message (never "No dependencies in this scope"), while genuinely empty scope keeps 0.
            app.type_text("id:ohpm.filter-installed", "nonexistent-pkg")?;
            app.wait_for("id:ohpm.scope-dependencies >> 0/2")?;
            app.wait_for(
                "id:ohpm.scope-dependencies >> No configured dependencies match this filter",
            )?;
            app.wait_for("id:ohpm.clear-filter-dependencies")?;
            app.wait_for("id:ohpm.scope-devDependencies >> 0/2")?;
            app.wait_for(
                "id:ohpm.scope-devDependencies >> No configured dependencies match this filter",
            )?;
            app.wait_for("id:ohpm.scope-dynamicDependencies >> 0")?;
            app.wait_for("id:ohpm.scope-dynamicDependencies >> No dependencies in this scope")?;
            app.wait_for_gone(
                "id:ohpm.scope-dependencies >> No dependencies in this scope",
                gone,
            )?;
            app.wait_for_gone(
                "id:ohpm.scope-dynamicDependencies >> No configured dependencies match this filter",
                gone,
            )?;

            // 2. Partial match: matching scope shows 1/2 + match; non-matching configured shows 0/2.
            app.clear("id:ohpm.filter-installed")?;
            app.type_text("id:ohpm.filter-installed", "mock")?;
            app.wait_for("id:ohpm.scope-dependencies >> 0/2")?;
            app.wait_for(
                "id:ohpm.scope-dependencies >> No configured dependencies match this filter",
            )?;
            app.wait_for("id:ohpm.scope-devDependencies >> 1/2")?;
            app.wait_for("id:ohpm.scope-devDependencies >> @ohos/axios-mock")?;
            app.wait_for_gone("id:ohpm.scope-devDependencies >> @ohos/hypium", gone)?;

            // 3. Clearing filter via inline "Clear filter" button restores all configured rows immediately.
            app.press("id:ohpm.clear-filter-dependencies")?;
            app.wait_for("id:ohpm.scope-dependencies >> 2")?;
            app.wait_for("id:ohpm.scope-dependencies >> @ohos/crypto")?;
            app.wait_for("id:ohpm.scope-dependencies >> @ohos/zlib")?;
            app.wait_for("id:ohpm.scope-devDependencies >> 2")?;
            app.wait_for("id:ohpm.scope-devDependencies >> @ohos/hypium")?;
            app.wait_for("id:ohpm.scope-devDependencies >> @ohos/axios-mock")?;

            // 4. Module with genuinely zero dependencies keeps unconfigured state even when filtered.
            app.wait_for("id:ohpm.module.1")?;
            app.press("id:ohpm.module.1")?;
            app.wait_for("id:ohpm.scope-dependencies >> 0")?;
            app.wait_for("No dependencies in selected oh-package.json5")?;
            app.type_text("id:ohpm.filter-installed", "axios")?;
            app.wait_for("id:ohpm.scope-dependencies >> No dependencies in this scope")?;
            app.wait_for_gone("id:ohpm.clear-filter-dependencies", gone)?;
        }
        Ok(())
    }

    #[derive(Clone, Default)]
    struct LockNoticeBuildStub {
        runs: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl open_deveco_core::BuildService for LockNoticeBuildStub {
        fn name(&self) -> &'static str {
            "ohpm-ui-lock-notice-build"
        }
        fn sync_project(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn run_ohpm_with_proxy(
            &self,
            project_root: &Path,
            _: &open_deveco_core::OhpmOperation,
            _: Option<&str>,
            _: Option<&str>,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            let n = self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let _ = std::fs::write(
                project_root.join("oh-package-lock.json5"),
                format!("lock-refreshed-{n}"),
            );
            Ok(open_deveco_core::BuildReport {
                success: true,
                ..Default::default()
            })
        }
    }

    static UI_LOCK_RUNS: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicUsize>> =
        std::sync::OnceLock::new();

    #[component]
    fn LockfileNoticeUiHarness() -> impl IntoElement {
        let root = std::env::temp_dir().join("open-deveco-ohpm-lockfile-ui-test");
        let entry_dir = root.join("entry");
        let lib_dir = root.join("lib");
        let entry_lock = entry_dir.join("oh-package-lock.json5");
        let lib_lock = lib_dir.join("oh-package-lock.json5");
        let init_root = root.clone();
        let init_entry_dir = entry_dir.clone();
        let init_lib_dir = lib_dir.clone();
        let init_entry_lock = entry_lock.clone();
        let init_lib_lock = lib_lock.clone();

        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            reset_workspace();
            let modules = vec![
                OhpmModuleDeps {
                    module_name: "entry".into(),
                    oh_package_path: init_entry_dir.join("oh-package.json5"),
                    package_dir: init_entry_dir,
                    ..Default::default()
                },
                OhpmModuleDeps {
                    module_name: "lib".into(),
                    oh_package_path: init_lib_dir.join("oh-package.json5"),
                    package_dir: init_lib_dir,
                    ..Default::default()
                },
            ];
            store::seed_project_and_open_files_for_test(
                init_root,
                modules,
                0,
                vec![
                    (init_entry_lock, "entry-unsaved", true),
                    (init_lib_lock, "lib-unsaved", true),
                ],
            );
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        let runs = UI_LOCK_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();
        let save_entry_lock = entry_lock.clone();

        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || {
                        format!(
                            "ui-runs={} busy={}",
                            runs.load(std::sync::atomic::Ordering::SeqCst),
                            store::ohpm_busy()
                        )
                    }))
                    .child(text(move || {
                        let lock_state = store::open_file_snapshot_for_test(&entry_lock)
                            .map(|(d, c)| format!("{d}:{}", c.unwrap_or_default()))
                            .unwrap_or_default();
                        format!("lock={lock_state}")
                    }))
                    .child(secondary_button("Save Lockfile", move || {
                        store::set_open_file_dirty_for_test(
                            &save_entry_lock,
                            false,
                            Some("entry-clean"),
                        );
                    })),
            )
            .child(view().flex_1().min_h(px(0.0)).child(ohpm_window_content()))
    }

    #[test]
    fn dirty_lockfile_notice_and_module_isolation_render_across_themes() -> Result<(), String> {
        let root = std::env::temp_dir().join("open-deveco-ohpm-lockfile-ui-test");
        let _ = std::fs::remove_dir_all(&root);
        let entry_dir = root.join("entry");
        let lib_dir = root.join("lib");
        std::fs::create_dir_all(&entry_dir).unwrap();
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(entry_dir.join("oh-package.json5"), r#"{"name":"entry"}"#).unwrap();
        std::fs::write(entry_dir.join("oh-package-lock.json5"), "entry-clean").unwrap();
        std::fs::write(lib_dir.join("oh-package.json5"), r#"{"name":"lib"}"#).unwrap();
        std::fs::write(lib_dir.join("oh-package-lock.json5"), "lib-clean").unwrap();

        let runs = UI_LOCK_RUNS
            .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)))
            .clone();

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            runs.store(0, std::sync::atomic::Ordering::SeqCst);
            let _ = std::fs::write(entry_dir.join("oh-package-lock.json5"), "entry-clean");

            let original = crate::services::app_services();
            let _restore = RestoreServices(original.clone());
            let stub = DetailStub::default();
            *stub.0.modules.lock().unwrap() = vec![
                OhpmModuleDeps {
                    module_name: "entry".into(),
                    oh_package_path: entry_dir.join("oh-package.json5"),
                    package_dir: entry_dir.clone(),
                    ..Default::default()
                },
                OhpmModuleDeps {
                    module_name: "lib".into(),
                    oh_package_path: lib_dir.join("oh-package.json5"),
                    package_dir: lib_dir.clone(),
                    ..Default::default()
                },
            ];
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(stub),
                build: std::sync::Arc::new(LockNoticeBuildStub { runs: runs.clone() }),
                ..original
            });

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<LockfileNoticeUiHarness>());
            config.viewport = Size::new(Points(1160.), Points(900.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();

            app.wait_for("text:ui-runs=0 busy=false")?;
            app.wait_for("text:lock=true:entry-unsaved")?;
            app.wait_for("id:ohpm.run-install")?;
            app.wait_for("id:ohpm.update-module")?;

            // Dirty lockfile blocks both Install and Update All and shows file-level notice.
            app.press("id:ohpm.run-install")?;
            app.wait_for("id:ohpm.notice >> Save oh-package-lock.json5 first.")?;
            let notice = app.screen().layout("id:ohpm.notice")?.unwrap();
            assert!(!notice.clipped, "notice must not clip in {scheme:?}");
            assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 0);

            app.press("id:ohpm.update-module")?;
            app.wait_for("id:ohpm.notice >> Save oh-package-lock.json5 first.")?;
            assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 0);

            // Saving `entry/oh-package-lock.json5` lets Update All run even while `lib/oh-package-lock.json5` is dirty.
            app.press("Save Lockfile")?;
            app.wait_for("text:lock=false:entry-clean")?;
            app.press("id:ohpm.update-module")?;
            app.wait_for("text:ui-runs=1 busy=false")?;
            app.wait_for("text:lock=false:lock-refreshed-1")?;
            app.wait_for("id:ohpm.notice >> ohpm-core completed entry")?;
            app.wait_for_gone(
                "id:ohpm.notice >> Save oh-package-lock.json5 first.",
                std::time::Duration::from_secs(2),
            )?;
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[component]
    fn CustomHostFailUiHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            store::seed_ohpm_window(false);
            store::clear_ohpm_results();
            store::reload_ohpm_custom_host();
        });
        let _poll = set_interval(
            std::time::Duration::from_millis(15),
            store::poll_runtime_streams,
        );
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(text(move || {
                        format!(
                            "probe eff={} draft={}",
                            store::ohpm_active_registry_source(),
                            store::ohpm_custom_host_draft()
                        )
                    }))
                    .child(secondary_button(
                        "Reload From Storage",
                        store::reload_ohpm_custom_host,
                    ))
                    .child(secondary_button(
                        "Clear Search Results",
                        store::clear_ohpm_results,
                    )),
            )
            .child(view().flex_1().min_h(px(0.)).child(ohpm_window_content()))
    }

    #[test]
    fn custom_host_save_failure_preserves_effective_registry_and_retries_across_themes()
    -> Result<(), String> {
        const HOST_A: &str = "https://repo-a.example.test/ohpm/";
        const HOST_B: &str = "https://repo-b.example.test/ohpm/";
        const HOST_C: &str = "https://repo-c.example.test/ohpm/";
        let gone = std::time::Duration::from_secs(2);

        let original = crate::services::app_services();
        let _restore = RestoreServices(original.clone());
        let stub = DetailStub::default();
        *stub.0.modules.lock().unwrap() = vec![OhpmModuleDeps {
            module_name: "entry".into(),
            oh_package_path: PathBuf::from("entry/oh-package.json5"),
            package_dir: PathBuf::from("entry"),
            ..Default::default()
        }];

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            *stub.0.persisted_custom_host.lock().unwrap() = Some(HOST_A.to_owned());
            *stub.0.custom_host_save_error.lock().unwrap() = None;
            stub.0.search_calls.lock().unwrap().clear();

            crate::services::set_app_services(open_deveco_core::AppServices {
                project: std::sync::Arc::new(stub.clone()),
                ..original.clone()
            });

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<CustomHostFailUiHarness>());
            config.viewport = Size::new(Points(1180.), Points(900.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:ohpm.search")?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {HOST_A}"
            ))?;
            app.wait_for("Active registry: repo-a.example.test/ohpm")?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::True)
            );

            // 1. Failing save on input edit + submit to B keeps effective A and shows error/draft.
            *stub.0.custom_host_save_error.lock().unwrap() = Some("disk read-only".to_owned());
            app.clear("id:ohpm.custom-host-input")?;
            app.type_text("id:ohpm.custom-host-input", HOST_B)?;
            app.press_key("enter")?;

            app.wait_for(
                "id:ohpm.custom-host-error >> text:Could not save custom OHPM registry: internal error: disk read-only",
            )?;
            let err_box = app.screen().layout("id:ohpm.custom-host-error")?.unwrap();
            assert!(
                !err_box.clipped,
                "custom host error must not clip in {scheme:?}"
            );
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {HOST_A}"
            ))?;
            app.wait_for("id:ohpm.custom-host-pending")?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-error >> text:Unsaved draft: {HOST_B}"
            ))?;
            app.wait_for(&format!("text:probe eff={HOST_A} draft={HOST_B}"))?;
            app.wait_for("Active registry: repo-a.example.test/ohpm")?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::True)
            );
            assert_eq!(
                stub.0.persisted_custom_host.lock().unwrap().as_deref(),
                Some(HOST_A)
            );

            // Searching while error is visible must still query effective persisted registry A.
            app.press("id:ohpm.search")?;
            app.wait_for("id:ohpm.result.source.shared-pkg >> repo-a.example.test/ohpm")?;
            assert_eq!(
                stub.0
                    .search_calls
                    .lock()
                    .unwrap()
                    .last()
                    .and_then(|c| c.2.as_deref()),
                Some(HOST_A)
            );

            // 2. Retrying once persistence works commits draft B, clears error, and survives reload.
            *stub.0.custom_host_save_error.lock().unwrap() = None;
            app.press("id:ohpm.custom-host-retry")?;
            app.wait_for_gone("id:ohpm.custom-host-error", gone)?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {HOST_B}"
            ))?;
            app.wait_for("Active registry: repo-b.example.test/ohpm")?;
            app.wait_for("id:ohpm.stale-source")?;
            assert_eq!(
                stub.0.persisted_custom_host.lock().unwrap().as_deref(),
                Some(HOST_B)
            );

            app.press("id:ohpm.search")?;
            app.wait_for("id:ohpm.result.source.shared-pkg >> repo-b.example.test/ohpm")?;
            app.wait_for_gone("id:ohpm.stale-source", gone)?;
            assert_eq!(
                stub.0
                    .search_calls
                    .lock()
                    .unwrap()
                    .last()
                    .and_then(|c| c.2.as_deref()),
                Some(HOST_B)
            );

            app.press("Reload From Storage")?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {HOST_B}"
            ))?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::True)
            );

            // 3. Discarding a failed edit clears the error and reverts the unsaved draft back to B.
            *stub.0.custom_host_save_error.lock().unwrap() = Some("permission denied".to_owned());
            app.clear("id:ohpm.custom-host-input")?;
            app.type_text("id:ohpm.custom-host-input", HOST_C)?;
            app.wait_for(
                "id:ohpm.custom-host-error >> text:Could not save custom OHPM registry: internal error: permission denied",
            )?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-error >> text:Unsaved draft: {HOST_C}"
            ))?;
            app.press("id:ohpm.custom-host-discard")?;
            app.wait_for_gone("id:ohpm.custom-host-error", gone)?;
            app.wait_for(&format!("text:probe eff={HOST_B} draft={HOST_B}"))?;

            // 4. Failing toggle-off preserves toggle ON & effective B, surfaces error, and recovers on retry.
            *stub.0.custom_host_save_error.lock().unwrap() = Some("database locked".to_owned());
            app.press("id:ohpm.custom-host-toggle")?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::True)
            );
            app.wait_for(
                "id:ohpm.custom-host-error >> text:Could not save custom OHPM registry: internal error: database locked",
            )?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {HOST_B}"
            ))?;
            app.wait_for("id:ohpm.custom-host-pending")?;
            app.wait_for(&format!(
                "id:ohpm.custom-host-error >> text:Unsaved switch: Default OHPM registry ({})",
                store::DEFAULT_OHPM_REGISTRY
            ))?;
            app.wait_for("Active registry: repo-b.example.test/ohpm")?;
            assert_eq!(
                stub.0.persisted_custom_host.lock().unwrap().as_deref(),
                Some(HOST_B)
            );

            app.press("Clear Search Results")?;
            app.wait_for_gone("id:ohpm.result.shared-pkg", gone)?;
            app.press("id:ohpm.search")?;
            app.wait_for("id:ohpm.result.source.shared-pkg >> repo-b.example.test/ohpm")?;
            assert_eq!(
                stub.0
                    .search_calls
                    .lock()
                    .unwrap()
                    .last()
                    .and_then(|c| c.2.as_deref()),
                Some(HOST_B)
            );

            *stub.0.custom_host_save_error.lock().unwrap() = None;
            app.press("id:ohpm.custom-host-retry")?;
            app.wait_for_gone("id:ohpm.custom-host-error", gone)?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::False)
            );
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {}",
                store::DEFAULT_OHPM_REGISTRY
            ))?;
            app.wait_for("Active registry: ohpm.openharmony.cn/ohpm")?;
            assert_eq!(*stub.0.persisted_custom_host.lock().unwrap(), None);

            app.press("id:ohpm.search")?;
            app.wait_for("id:ohpm.result.source.shared-pkg >> ohpm.openharmony.cn/ohpm")?;
            app.wait_for_gone("id:ohpm.stale-source", gone)?;
            assert_eq!(
                stub.0
                    .search_calls
                    .lock()
                    .unwrap()
                    .last()
                    .and_then(|c| c.2.clone()),
                None
            );

            app.press("Reload From Storage")?;
            assert_eq!(
                checked(&app, "id:ohpm.custom-host-toggle")?,
                Some(nsh_core::Checked::False)
            );
            app.wait_for(&format!(
                "id:ohpm.custom-host-effective >> text:Effective (saved): {}",
                store::DEFAULT_OHPM_REGISTRY
            ))?;
        }
        Ok(())
    }
}
