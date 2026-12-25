//! OHPM 包详情：基本信息、版本更新日志（Changelog）与包元数据声明的源码仓库地址（Other 标签）。
//!
//! 仓库地址与更新日志只来自注册表详情元数据，缺少或无效时不会回退到包注册中心页面。
use super::*;
use crate::controls::{
    modal_backdrop, modal_shell, secondary_button, secondary_icon_button, select_trigger,
    spinner_icon,
};
use crate::store::ohpm_detail::{self, ChangelogState, DetailTab, RepositoryState, RepositoryUrl};

pub(super) fn open_entry(entry: &store::OhpmResultEntry, anchor: Option<ElementRef>) {
    ohpm_detail::open_entry(entry, anchor);
}

pub(super) fn reset() {
    ohpm_detail::reset();
}

fn info_row(label: &'static str, value: String) -> View {
    view()
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            text(tr(label))
                .w(px(112.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(value)
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(12.5))
                .text_color(move || theme().foreground),
        )
}

fn version_row(fallback: String) -> View {
    view()
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            text(tr("panels.ohpm_detail_version"))
                .w(px(112.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(move || -> SharedString {
                ohpm_detail::selected_version()
                    .unwrap_or_else(|| fallback.clone())
                    .into()
            })
            .test_id("ohpm.detail.version")
            .flex_1()
            .min_w(px(0.))
            .whitespace_normal()
            .text_size(px(12.5))
            .text_color(move || theme().foreground),
        )
}

fn install_target_row() -> View {
    view()
        .test_id("ohpm.detail.target")
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            text(tr("panels.ohpm_detail_target"))
                .w(px(112.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(move || -> SharedString {
                match store::ohpm_active_module() {
                    Some(module) => format!(
                        "{} · {}",
                        display_manifest_path(&module.oh_package_path),
                        tr(scope_i18n_key(selected_scope()))()
                    )
                    .into(),
                    None => tr("panels.ohpm_no_modules")(),
                }
            })
            .flex_1()
            .min_w(px(0.))
            .whitespace_normal()
            .text_size(px(12.5))
            .text_color(move || theme().foreground),
        )
}

fn install_actions(
    package: OhpmRegistryPackage,
    requested_source: Option<String>,
    resolved_source: Option<String>,
) -> View {
    let name = package.name;
    let version = package.latest_version;
    let install_tip =
        store::effective_result_source(requested_source.as_deref(), resolved_source.as_deref());
    let update_tip = install_tip.clone();
    let install_check = name.clone();
    let install_name = name.clone();
    let install_version = version.clone();
    let install_req = requested_source.clone();
    let install_res = resolved_source.clone();
    let update_check = name.clone();
    let update_version = version.clone();
    let update_name = name.clone();
    let update_target = version.clone();
    let update_req = requested_source;
    let update_res = resolved_source;
    let installed_check = name.clone();
    let installed_name = name;
    let installed_version = version;
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(when(
            move || installed_version_in_scope(&install_check, selected_scope()).is_none(),
            {
                let n = install_name;
                let v = install_version;
                let req = install_req;
                let res = install_res;
                let tip = install_tip;
                move || {
                    let n2 = n.clone();
                    let v2 = v.clone();
                    let req2 = req.clone();
                    let res2 = res.clone();
                    let tip2 = tip.clone();
                    primary_icon_button(Lucide::PackagePlus, tr("panels.ohpm_install"), move || {
                        store::ohpm_install_result(
                            selected_scope(),
                            n2.clone(),
                            v2.clone(),
                            req2.clone(),
                            res2.clone(),
                        );
                    })
                    .test_id("ohpm.detail.install")
                    .tooltip(hint_tooltip(move || {
                        package_source_action_hint("panels.ohpm_install_source_hint", &tip2)
                    }))
                    .disabled(package_actions_disabled)
                }
            },
        ))
        .child(when(
            move || {
                installed_version_in_scope(&update_check, selected_scope())
                    .is_some_and(|installed| is_version_updatable(&installed, &update_version))
            },
            {
                let n = update_name;
                let v = update_target;
                let req = update_req;
                let res = update_res;
                let tip = update_tip;
                move || {
                    let n2 = n.clone();
                    let v2 = v.clone();
                    let req2 = req.clone();
                    let res2 = res.clone();
                    let tip2 = tip.clone();
                    primary_icon_button(Lucide::ArrowUp, tr("panels.ohpm_update"), move || {
                        store::ohpm_install_result(
                            selected_scope(),
                            n2.clone(),
                            v2.clone(),
                            req2.clone(),
                            res2.clone(),
                        );
                    })
                    .test_id("ohpm.detail.update")
                    .tooltip(hint_tooltip(move || {
                        package_source_action_hint("panels.ohpm_update_source_hint", &tip2)
                    }))
                    .disabled(package_actions_disabled)
                }
            },
        ))
        .child(when(
            move || installed_version_in_scope(&installed_check, selected_scope()).is_some(),
            {
                let n = installed_name;
                move || {
                    let n2 = n.clone();
                    let fallback = installed_version.clone();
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
                                .unwrap_or(fallback.clone())
                                .into()
                        }))
                }
            },
        ))
}

fn header(package: OhpmRegistryPackage) -> View {
    let fallback_version = package.latest_version;
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(lucide_icon(Lucide::Package, 16., move || {
            color(theme().ring)
        }))
        .child(
            text(package.name)
                .test_id("ohpm.detail.name")
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .text_color(move || theme().foreground),
        )
        .child(version_badge(move || -> SharedString {
            ohpm_detail::selected_version()
                .unwrap_or_else(|| fallback_version.clone())
                .into()
        }))
}

fn tab_button(tab: DetailTab, key: &'static str, id: &'static str) -> impl IntoElement {
    let active = move || ohpm_detail::tab() == tab;
    button()
        .test_id(id)
        .selected(active)
        .h(px(30.))
        .px_3()
        .items_center()
        .justify_center()
        .border_b(px(2.))
        .border_color(move || {
            if active() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .on_press(move || ohpm_detail::select_tab(tab))
        .child(
            text(tr(key))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn tab_bar() -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .border_b_1()
        .border_color(move || theme().border)
        .child(tab_button(
            DetailTab::Basic,
            "panels.ohpm_detail_tab_basic",
            "ohpm.detail.tab.basic",
        ))
        .child(tab_button(
            DetailTab::Changelog,
            "panels.ohpm_detail_tab_changelog",
            "ohpm.detail.tab.changelog",
        ))
        .child(tab_button(
            DetailTab::Other,
            "panels.ohpm_detail_tab_other",
            "ohpm.detail.tab.other",
        ))
}

fn basic_tab(
    package: OhpmRegistryPackage,
    requested_source: Option<String>,
    source: Option<String>,
) -> View {
    let action_package = package.clone();
    let description = package.description.trim().to_owned();
    let author = package.author_name.trim().to_owned();
    let license = package.license.trim().to_owned();
    let org = package
        .org
        .clone()
        .map(|org| org.trim().to_owned())
        .filter(|org| !org.is_empty() && org != &author);
    let keywords = package
        .keywords
        .iter()
        .map(|keyword| keyword.trim())
        .filter(|keyword| !keyword.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let name = package.name;
    let id = package.id;
    let version = package.latest_version;
    let registry = source
        .clone()
        .unwrap_or_else(|| store::DEFAULT_OHPM_REGISTRY.to_owned());
    let detail_url = store::detail_url_for_source(&name, id.as_deref(), source.as_deref());
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .when(!description.is_empty(), |v| {
            v.child(
                text(description)
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().foreground),
            )
        })
        .child(version_row(version))
        .child(install_target_row())
        .child(info_row("panels.ohpm_detail_registry", registry).test_id("ohpm.detail.source"))
        .child(install_actions(
            action_package,
            requested_source,
            source.clone(),
        ))
        .when(!author.is_empty(), |v| {
            v.child(info_row("panels.ohpm_detail_author", author))
        })
        .when_some(org, |v, org| {
            v.child(info_row("panels.ohpm_detail_org", org))
        })
        .when(!license.is_empty(), |v| {
            v.child(info_row("panels.ohpm_detail_license", license))
        })
        .when(!keywords.is_empty(), |v| {
            v.child(info_row("panels.ohpm_detail_keywords", keywords))
        })
        .child(
            view().w_full().flex_row().items_center().gap_2().child(
                secondary_icon_button(
                    Lucide::ExternalLink,
                    tr("panels.ohpm_detail_registry_page"),
                    move || {
                        store::ohpm_open_detail_url(name.clone(), id.clone(), source.clone());
                    },
                )
                .test_id("ohpm.detail.registry")
                .tooltip(hint_tooltip(SharedString::from(detail_url))),
            ),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .pt_1()
                .child(
                    text(tr("panels.ohpm_readme_title"))
                        .test_id("ohpm.detail.readme.title")
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(dynamic(readme_section)),
        )
}

fn readme_section() -> AnyElement {
    crate::ohpm_readme::readme_panel(
        "ohpm.detail.readme",
        ohpm_detail::readme(),
        ohpm_detail::readme_notice_dismissed(),
        ohpm_detail::dismiss_readme_notice,
        Some(ohpm_detail::retry_readme),
    )
}

fn repository_actions(url: Option<String>) -> View {
    let enabled = url.is_some();
    let copy_url = url.clone();
    let open_url = url;
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            secondary_icon_button(Lucide::Copy, tr("panels.ohpm_repository_copy"), move || {
                if let Some(url) = copy_url.as_deref() {
                    ohpm_detail::copy_repository(url);
                }
            })
            .test_id("ohpm.detail.repository.copy")
            .disabled(move || !enabled),
        )
        .child(
            secondary_icon_button(
                Lucide::ExternalLink,
                tr("panels.ohpm_repository_open"),
                move || {
                    if let Some(url) = open_url.as_deref() {
                        ohpm_detail::open_repository(url);
                    }
                },
            )
            .test_id("ohpm.detail.repository.open")
            .disabled(move || !enabled),
        )
}

fn info_message(key: &'static str, id: &'static str) -> View {
    view()
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .test_id(id)
        .child(lucide_icon(Lucide::Info, 13., move || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr(key))
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

fn repository_panel() -> AnyElement {
    match ohpm_detail::repository() {
        RepositoryState::Loading => view()
            .w_full()
            .flex_col()
            .gap_2()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(spinner_icon(14., move || color(theme().ring)))
                    .child(
                        text(tr("panels.ohpm_repository_loading"))
                            .text_size(px(12.))
                            .text_color(move || theme().muted_foreground),
                    ),
            )
            .child(repository_actions(None))
            .into_element(),
        RepositoryState::Failed(error) => {
            log::debug!("OHPM package metadata request failed: {error}");
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(info_message(
                    "panels.ohpm_repository_load_failed",
                    "ohpm.detail.repository.failed",
                ))
                .child(repository_actions(None))
                .into_element()
        }
        RepositoryState::Ready(raw) => match ohpm_detail::classify_repository(raw.as_deref()) {
            RepositoryUrl::Valid(url) => view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(
                    view()
                        .w_full()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .p_2()
                        .child(
                            text(SharedString::from(url.clone()))
                                .test_id("ohpm.detail.repository")
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(repository_actions(Some(url)))
                .into_element(),
            RepositoryUrl::Missing => view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(info_message(
                    "panels.ohpm_repository_missing",
                    "ohpm.detail.repository.missing",
                ))
                .child(repository_actions(None))
                .into_element(),
            RepositoryUrl::Invalid => view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(info_message(
                    "panels.ohpm_repository_invalid",
                    "ohpm.detail.repository.invalid",
                ))
                .child(repository_actions(None))
                .into_element(),
        },
    }
}

fn other_tab() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(tr("panels.ohpm_repository_url"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(dynamic(repository_panel))
}

fn version_selector() -> impl IntoElement {
    let field = element_ref();
    nsh_base::select()
        .test_id("ohpm.detail.changelog.version")
        .w(px(190.))
        .max_w(relative(1.))
        .cover(false)
        .disabled(move || {
            ohpm_detail::versions().is_empty() && ohpm_detail::selected_version().is_none()
        })
        .accessibility_label(tr("panels.ohpm_detail_version"))
        .on_open(move || nsh_core::element::after_render(move || field.focus()))
        .items(move || {
            let mut versions = ohpm_detail::versions();
            if let Some(current) = ohpm_detail::selected_version()
                && !versions.contains(&current)
            {
                versions.insert(0, current);
            }
            versions
                .into_iter()
                .map(|version| nsh_base::SelectItem::new(version.clone(), version))
                .collect::<Vec<_>>()
        })
        .value(move || ohpm_detail::selected_version().map(SharedString::from))
        .trigger(
            select_trigger()
                .element_ref(&field)
                .h(px(26.))
                .max_w(relative(1.))
                .label(tr("panels.ohpm_detail_version"))
                .style_when(
                    move || {
                        ohpm_detail::versions().is_empty()
                            && ohpm_detail::selected_version().is_none()
                    },
                    |s| s.opacity(0.45),
                )
                .child(
                    text(move || ohpm_detail::selected_version().unwrap_or_default())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(190.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .list_style(|s| s.max_h(px(240.)))
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|entry: &nsh_base::SelectEntry| {
            text(entry.title.clone())
                .h(px(28.))
                .w_full()
                .px_2()
                .py_1()
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
        })
        .on_change(move |value: &Option<SharedString>| {
            if let Some(version) = value {
                ohpm_detail::select_version(version.to_string());
            }
        })
}

fn changelog_panel() -> AnyElement {
    match ohpm_detail::changelog() {
        ChangelogState::Loading => view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_2()
            .test_id("ohpm.detail.changelog.loading")
            .child(spinner_icon(14., move || color(theme().ring)))
            .child(
                text(tr("panels.ohpm_changelog_loading"))
                    .text_size(px(12.))
                    .text_color(move || theme().muted_foreground),
            )
            .into_element(),
        ChangelogState::Failed(error) => {
            log::debug!("OHPM package changelog request failed: {error}");
            info_message(
                "panels.ohpm_changelog_load_failed",
                "ohpm.detail.changelog.failed",
            )
            .into_element()
        }
        ChangelogState::Unavailable => info_message(
            "panels.ohpm_changelog_unavailable",
            "ohpm.detail.changelog.unavailable",
        )
        .into_element(),
        ChangelogState::Empty => {
            info_message("panels.ohpm_changelog_empty", "ohpm.detail.changelog.empty")
                .into_element()
        }
        ChangelogState::Ready(markdown) => view()
            .w_full()
            .rounded(move || theme().radius)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().card)
            .p_2()
            .child(
                nsh_base::text_view()
                    .test_id("ohpm.detail.changelog")
                    .markdown(move || Some(SharedString::from(markdown.clone())))
                    .selectable(true),
            )
            .into_element(),
    }
}

fn changelog_tab() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr("panels.ohpm_detail_version"))
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(move || theme().muted_foreground),
                )
                .child(version_selector()),
        )
        .child(dynamic(changelog_panel))
}

fn content(
    package: OhpmRegistryPackage,
    requested_source: Option<String>,
    source: Option<String>,
) -> View {
    view()
        .w_full()
        .flex_col()
        .child(dynamic(move || match ohpm_detail::tab() {
            DetailTab::Basic => {
                basic_tab(package.clone(), requested_source.clone(), source.clone()).into_element()
            }
            DetailTab::Changelog => changelog_tab().into_element(),
            DetailTab::Other => other_tab().into_element(),
        }))
}

fn modal_body(
    package: OhpmRegistryPackage,
    requested_source: Option<String>,
    source: Option<String>,
) -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(header(package.clone()))
        .child(tab_bar())
        .child(
            scroll()
                .test_id("ohpm.detail.body")
                .w_full()
                .max_h(px(340.))
                .child(
                    view()
                        .w_full()
                        .p(px(2.))
                        .child(content(package, requested_source, source)),
                ),
        )
        .child(
            view().w_full().flex_row().justify_end().child(
                secondary_button(tr("panels.ohpm_detail_close"), ohpm_detail::close)
                    .test_id("ohpm.detail.close"),
            ),
        )
}

pub(super) fn modal() -> View {
    crate::modals::dismiss_on_escape(|| {
        if store::pending_registry().is_none() {
            ohpm_detail::close();
        }
    });
    let identity = computed(ohpm_detail::current_package);
    modal_backdrop(
        tr("panels.ohpm_detail_title"),
        modal_shell(560.)
            .test_id("ohpm.detail")
            .child(dynamic(move || {
                let Some((_, package, requested_source, source)) = identity.get() else {
                    return view().into_element();
                };
                modal_body(package, requested_source, source).into_element()
            })),
    )
}
