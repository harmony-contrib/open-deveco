//! Settings > Plugins. Only owned data crosses the background task boundary.
//! The host retains the verified indexes, installed copies and trust decisions.
mod browser;
mod repositories;

use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::plugin::marketplace::*;
use std::time::Duration;

use super::{
    controller::{catalog, mutate, service, ui_state},
    manager::{heading, note},
    settings::{self, busy},
};
use crate::{
    controls::{
        button, icon_menu_check_action, icon_menu_radio_action, icon_menu_with_state, menu_action,
        menu_divider, primary_button, secondary_button,
    },
    i18n::tr,
    icons::Lucide,
    store,
};

fn settings() -> MarketplaceSettings {
    // The host publishes the new settings when an operation completes.
    let _ = busy();
    service().marketplace_settings()
}

fn proxy() -> String {
    store::preferences().http_proxy.trim().to_owned()
}

fn configure(options: MarketplaceSettings) {
    if !service().source_status().available {
        return;
    }
    let proxy = proxy();
    mutate(move |host| {
        let refresh = !options.offline && !options.sources.is_empty();
        host.configure_marketplace(options)?;
        if refresh {
            host.refresh_marketplace(Some(&proxy))?;
        }
        Ok(())
    });
}

fn refresh() {
    let options = service().marketplace_settings();
    if !service().source_status().available
        || options.offline
        || options.sources.is_empty()
        || ui_state().with_untracked(|s| s.busy)
    {
        return;
    }
    let proxy = proxy();
    ui_state().update(|s| {
        s.busy = true;
        s.error = None;
    });
    super::background_task(
        move |host| host.refresh_marketplace(Some(&proxy)),
        |result| {
            let generation = catalog().generation;
            if super::refresh_catalog().generation != generation {
                store::refresh_plugin_languages();
            }
            ui_state().update(|s| s.busy = false);
            if let Err(message) = result {
                super::controller::management_error(message);
            } else {
                let n = service()
                    .marketplace(&MarketplaceQuery::default())
                    .updates
                    .len();
                if n > 0 {
                    store::set_status_custom(format!(
                        "{} · {n}",
                        nsh_core::t!("marketplace.updates")
                    ));
                }
            }
        },
    );
}

pub(super) fn start() {
    let check = || {
        if service().marketplace_settings().automatic {
            refresh();
        }
    };
    check();
    let _timer = set_interval(Duration::from_secs(6 * 3600), check);
    // Cross-window and dev-extension reloads arrive as host change events
    // drained by `poll_host_events`; no periodic catalog polling is needed.
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Market,
    Installed,
    Updates,
    Repositories,
}

fn tab(page: Signal<Page>, target: Page, label: &'static str) -> impl IntoElement {
    let selected =
        move || page.get() == target || (page.get() == Page::Updates && target == Page::Installed);
    button()
        .selected(selected)
        .on_press(move || {
            page.set(target);
            if target == Page::Market && !service().marketplace(&Default::default()).available {
                refresh();
            }
        })
        .h(px(32.))
        .px_2p5()
        .items_center()
        .justify_center()
        .border_b(px(2.))
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(tr(label))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

fn options(page: Signal<Page>) -> impl IntoElement {
    icon_menu_with_state(Lucide::Settings, "marketplace.options", 28., busy)
        .child(icon_menu_check_action(
            || settings().automatic,
            tr("marketplace.auto"),
            || {
                let mut s = settings();
                s.automatic = !s.automatic;
                configure(s);
            },
        ))
        .child(icon_menu_check_action(
            || settings().offline,
            tr("marketplace.offline"),
            || {
                let mut s = settings();
                s.offline = !s.offline;
                configure(s);
            },
        ))
        .child(menu_divider())
        .child(menu_action(tr("marketplace.repositories"), move || {
            page.set(Page::Repositories)
        }))
        .child(menu_action(tr("marketplace.proxy"), || {
            store::select_settings_page(store::SettingsPage::Network)
        }))
        .child(menu_divider())
        .child(menu_action(tr("marketplace.disk"), settings::install))
}

pub(super) fn tabs() -> impl IntoElement {
    let drafts = super::form::Drafts::new();
    let initial = service().marketplace_settings();
    let use_market = !initial.offline && !initial.sources.is_empty();
    let page = signal(if use_market {
        Page::Market
    } else {
        Page::Installed
    });
    if use_market && !service().marketplace(&Default::default()).available {
        spawn(async {
            refresh();
        });
    }
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .px_3()
        .pb_3()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .child(heading(tr("plugins.title"))),
                )
                .child(tab(page, Page::Market, "marketplace.title"))
                .child(tab(page, Page::Installed, "marketplace.installed"))
                .child(
                    view()
                        .test_id("market-options")
                        .flex_1()
                        .min_w(px(28.))
                        .flex_row()
                        .justify_end()
                        .child(options(page)),
                ),
        )
        .child(settings::operation_status())
        .child(settings::source_diagnostics())
        .child(when(
            move || page.get() == Page::Market,
            move || browser::browse(page),
        ))
        .child(when(
            move || page.get() == Page::Updates,
            move || browser::search(page, true),
        ))
        .child(when(
            move || page.get() == Page::Installed,
            move || {
                scroll().w_full().flex_1().min_h(px(0.)).child(
                    view()
                        .flex_col()
                        .w_full()
                        .gap_2()
                        .child(dynamic(move || {
                            let _ = busy();
                            let _ = catalog();
                            let n = service().marketplace(&Default::default()).updates.len();
                            if n == 0 {
                                return vec![];
                            }
                            vec![
                                view()
                                    .flex_row()
                                    .child(secondary_button(
                                        SharedString::from(format!(
                                            "{} · {n}",
                                            nsh_core::t!("marketplace.updates")
                                        )),
                                        move || page.set(Page::Updates),
                                    ))
                                    .into_element(),
                            ]
                        }))
                        .child(settings::installed(drafts.clone())),
                )
            },
        ))
        .child(when(
            move || page.get() == Page::Repositories,
            move || repositories::editor(page),
        ))
}
