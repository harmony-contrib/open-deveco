//! OHPM 包详情：基本信息与包元数据声明的源码仓库地址（Other 标签）。
//!
//! 仓库地址只来自注册表详情元数据，缺少或无效时不会回退到包注册中心页面。
use super::*;
use crate::controls::{
    modal_backdrop, modal_shell, secondary_button, secondary_icon_button, spinner_icon,
};
use crate::store::ohpm_detail::{self, DetailTab, RepositoryState, RepositoryUrl};

pub(super) fn open(package: OhpmRegistryPackage, anchor: Option<ElementRef>) {
    ohpm_detail::open(package, anchor);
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

fn header(package: OhpmRegistryPackage) -> View {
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
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.))
                .text_color(move || theme().foreground),
        )
        .child(version_badge(package.latest_version))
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
            DetailTab::Other,
            "panels.ohpm_detail_tab_other",
            "ohpm.detail.tab.other",
        ))
}

fn basic_tab(package: OhpmRegistryPackage, source: Option<String>) -> View {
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
        .child(info_row(
            "panels.ohpm_detail_version",
            package.latest_version,
        ))
        .when_some(source, |v, source| {
            v.child(info_row("panels.ohpm_detail_registry", source))
        })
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
                        store::ohpm_open_detail_url(name.clone(), id.clone());
                    },
                )
                .test_id("ohpm.detail.registry"),
            ),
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

fn repository_message(key: &'static str) -> View {
    view()
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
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
                .child(repository_message("panels.ohpm_repository_load_failed"))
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
                .child(repository_message("panels.ohpm_repository_missing"))
                .child(repository_actions(None))
                .into_element(),
            RepositoryUrl::Invalid => view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(repository_message("panels.ohpm_repository_invalid"))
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

fn content(package: OhpmRegistryPackage, source: Option<String>) -> View {
    view()
        .w_full()
        .flex_col()
        .child(dynamic(move || match ohpm_detail::tab() {
            DetailTab::Basic => basic_tab(package.clone(), source.clone()).into_element(),
            DetailTab::Other => other_tab().into_element(),
        }))
}

pub(super) fn modal() -> View {
    crate::modals::dismiss_on_escape(ohpm_detail::close);
    let Some(detail_view) = ohpm_detail::view_untracked() else {
        return modal_backdrop(
            tr("panels.ohpm_detail_title"),
            modal_shell(560.).test_id("ohpm.detail"),
        );
    };
    modal_backdrop(
        tr("panels.ohpm_detail_title"),
        modal_shell(560.)
            .test_id("ohpm.detail")
            .child(header(detail_view.package.clone()))
            .child(tab_bar())
            .child(
                scroll().w_full().max_h(px(340.)).child(
                    view()
                        .w_full()
                        .p(px(2.))
                        .child(content(detail_view.package, detail_view.source)),
                ),
            )
            .child(
                view().w_full().flex_row().justify_end().child(
                    secondary_button(tr("panels.ohpm_detail_close"), ohpm_detail::close)
                        .test_id("ohpm.detail.close"),
                ),
            ),
    )
}
