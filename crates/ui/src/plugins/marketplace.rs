//! Settings > Plugins. Only owned data crosses the background task boundary.
//! The host retains the verified indexes, installed copies and trust decisions.
mod browser;
mod repositories;

use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::plugin::marketplace::*;
use std::time::Duration;

use super::{
    controller::{catalog, mutate, service, ui_state},
    manager::{heading, note},
    settings::{self, busy},
};
use crate::{
    controls::{icon_menu, menu_action, menu_divider, primary_button, secondary_button},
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
    if options.offline || options.sources.is_empty() || ui_state().with_untracked(|s| s.busy) {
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
    // Another window may have received a withdrawal or replaced the package.
    let _peers = set_interval(Duration::from_secs(1), || {
        if catalog().generation != service().catalog().generation {
            super::refresh_catalog();
            store::refresh_plugin_languages();
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Market,
    Installed,
    Diagnostics,
    Repositories,
}

fn tab(page: Signal<Page>, target: Page, label: &'static str) -> impl IntoElement {
    button()
        .selected(move || page.get() == target)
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
            if page.get() == target {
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

fn check_label(enabled: bool, key: &'static str) -> SharedString {
    let label = nsh_core::t!(key);
    if enabled {
        format!("✓  {label}").into()
    } else {
        label.into()
    }
}

fn options(page: Signal<Page>) -> impl IntoElement {
    icon_menu(Lucide::Settings, "marketplace.options", 28.)
        .child(menu_action(
            || check_label(settings().automatic, "marketplace.auto"),
            || {
                let mut s = settings();
                s.automatic = !s.automatic;
                configure(s);
            },
        ))
        .child(menu_action(
            || check_label(settings().offline, "marketplace.offline"),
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

fn diagnostics() -> impl IntoElement {
    store::maintenance::refresh_diagnostics();
    let entries = store::maintenance::plugin_diagnostics();
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(note(tr("maintenance.plugin_diagnostics_desc")))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(secondary_button(
                    tr("maintenance.plugin_diagnostics_refresh"),
                    || {
                        store::maintenance::refresh_diagnostics();
                    },
                ))
                .child(
                    text(SharedString::from(format!(
                        "{} {}",
                        nsh_core::t!("maintenance.plugin_diagnostics_count"),
                        entries.len()
                    )))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let list = store::maintenance::plugin_diagnostics();
            if list.is_empty() {
                return vec![note(tr("maintenance.plugin_diagnostics_empty")).into_element()];
            }
            list.into_iter()
                .map(|entry| {
                    let latency = entry
                        .load_ms
                        .map(|ms| format!("{ms} ms"))
                        .unwrap_or_else(|| "—".to_owned());
                    let mut card = view()
                        .w_full()
                        .min_w(px(0.))
                        .p_3()
                        .rounded(|| theme().radius)
                        .bg(|| theme().card)
                        .border_1()
                        .border_color(|| theme().border)
                        .flex_col()
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(heading(SharedString::from(entry.name.clone())))
                                .child(note(SharedString::from(entry.version.clone())))
                                .child(note(SharedString::from(entry.id.clone())))
                                .child(view().flex_1())
                                .child(note(SharedString::from(if entry.enabled {
                                    nsh_core::t!("plugins.enabled")
                                } else {
                                    nsh_core::t!("plugins.disabled")
                                }))),
                        )
                        .child(note(SharedString::from(format!(
                            "{} {latency} · {} {} · {} {}",
                            nsh_core::t!("maintenance.plugin_load"),
                            nsh_core::t!("maintenance.plugin_timeouts"),
                            entry.timeouts,
                            nsh_core::t!("maintenance.plugin_traps"),
                            entry.traps
                        ))));
                    if let Some(error) = &entry.last_error {
                        card = card.child(
                            text(SharedString::from(error.clone()))
                                .text_size(px(12.))
                                .text_color(|| theme().destructive),
                        );
                    }
                    let id = entry.id.clone();
                    let enabled = entry.enabled;
                    card = card.child(
                        view().flex_row().gap_2().child(
                            secondary_button(
                                tr(if enabled {
                                    "maintenance.plugin_disable"
                                } else {
                                    "maintenance.plugin_enable"
                                }),
                                move || {
                                    let id = id.clone();
                                    mutate(move |host| host.set_enabled(&id, !enabled));
                                },
                            )
                            .disabled(busy),
                        ),
                    );
                    card.into_element()
                })
                .collect::<Vec<_>>()
        }))
}

pub(super) fn tabs() -> impl IntoElement {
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
                .child(view().flex_1().child(heading(tr("plugins.title"))))
                .child(tab(page, Page::Market, "marketplace.title"))
                .child(tab(page, Page::Installed, "marketplace.installed"))
                .child(tab(
                    page,
                    Page::Diagnostics,
                    "maintenance.plugin_diagnostics",
                ))
                .child(view().flex_1().justify_end().child(options(page))),
        )
        .child(settings::operation_status())
        .child(when(
            move || page.get() == Page::Market,
            move || browser::browse(page),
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
                                        move || page.set(Page::Market),
                                    ))
                                    .into_element(),
                            ]
                        }))
                        .child(settings::installed()),
                )
            },
        ))
        .child(when(
            move || page.get() == Page::Diagnostics,
            || {
                scroll()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(diagnostics())
            },
        ))
        .child(when(
            move || page.get() == Page::Repositories,
            move || repositories::editor(page),
        ))
}
