//! Settings > Plugins. Only owned data crosses the background task boundary.
//! The host retains the verified indexes, installed copies and trust decisions.
pub(super) mod browser;
mod repositories;

use nsh_base::theme;
use nsh_core::{file_dialog::OpenDialog, prelude::*};
use open_deveco_core::plugin::marketplace::*;
use std::time::Duration;

use super::{
    controller::{catalog, management_error, mutate, service, ui_state},
    manager::{heading, note},
    settings::{self, busy},
};
use crate::{
    controls::{
        button, icon_menu_check_action, icon_menu_radio_action, icon_menu_with_state, lucide_icon,
        menu_action, menu_divider, modal_backdrop, modal_shell, primary_button,
        primary_icon_button, secondary_button, state_checkbox, text_field,
    },
    i18n::tr,
    icons::Lucide,
    store,
};
use std::path::PathBuf;

fn settings() -> MarketplaceSettings {
    // The host publishes the new settings when an operation completes.
    let _ = busy();
    service().marketplace_settings()
}

pub(super) fn has_active_sources(options: &MarketplaceSettings) -> bool {
    !options.sources.is_empty() || options.zed_registries.iter().any(|z| z.enabled)
}

pub(super) fn connect_official_zed() {
    let mut options = settings();
    if let Some(existing) = options
        .zed_registries
        .iter_mut()
        .find(|z| z.id == ZED_OFFICIAL_REGISTRY_ID)
    {
        existing.enabled = true;
    } else {
        options.zed_registries.push(ZedRegistrySource::official());
    }
    options.offline = false;
    configure(options);
}

pub(super) fn pick_dev_extension(pending_dev_dir: Signal<Option<PathBuf>>) {
    if !service().source_status().available {
        return;
    }
    let title = nsh_core::t!("marketplace.install_dev");
    spawn(async move {
        match pick_paths(OpenDialog::folders().title(title)).await {
            Ok(Some(paths)) => {
                if let Some(dir) = paths.into_iter().next() {
                    pending_dev_dir.set(Some(dir));
                }
            }
            Ok(None) => {}
            Err(error) => management_error(error.to_string()),
        }
    });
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
        let refresh = !options.offline && has_active_sources(&options);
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
        || !has_active_sources(&options)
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

fn options(
    page: Signal<Page>,
    github_open: Signal<bool>,
    dev_dir: Signal<Option<PathBuf>>,
) -> impl IntoElement {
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
        .child(menu_action(tr("marketplace.install_dev"), move || {
            pick_dev_extension(dev_dir);
        }))
        .child(menu_action(tr("marketplace.install_github"), move || {
            github_open.set(true)
        }))
        .child(menu_action(tr("marketplace.disk"), settings::install))
}

fn dev_install_modal(pending: Signal<Option<PathBuf>>) -> impl IntoElement {
    let build_wasm = signal(false);
    when(
        move || pending.with(Option::is_some),
        move || {
            let Some(dir) = pending.get() else {
                return view().into_element();
            };
            let dismiss = move || {
                build_wasm.set(false);
                pending.set(None);
            };
            crate::modals::dismiss_on_escape(dismiss);
            let dir_display = SharedString::from(dir.display().to_string());
            let confirm_dir = dir;
            modal_backdrop(
                tr("marketplace.dev_title"),
                modal_shell(460.)
                    .test_id("market-dev-dialog")
                    .child(heading(tr("marketplace.dev_title")))
                    .child(note(tr("marketplace.dev_hint")))
                    .child(note(dir_display))
                    .child(state_checkbox(
                        tr("marketplace.dev_build_wasm"),
                        move || {
                            if build_wasm.get() {
                                nsh_core::Checked::True
                            } else {
                                nsh_core::Checked::False
                            }
                        },
                        busy,
                        move |checked| build_wasm.set(checked),
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                secondary_button(tr("modals.cancel"), dismiss)
                                    .test_id("market-dev-cancel"),
                            )
                            .child(
                                primary_icon_button(
                                    Lucide::FolderPlus,
                                    tr("marketplace.dev_install"),
                                    move || {
                                        if busy() {
                                            return;
                                        }
                                        let dir = confirm_dir.clone();
                                        let opt_in_build = build_wasm.get_untracked();
                                        dismiss();
                                        mutate(move |host| {
                                            host.install_dev_extension(&dir, opt_in_build)
                                        });
                                    },
                                )
                                .test_id("market-dev-confirm")
                                .disabled(busy),
                            ),
                    ),
            )
            .into_element()
        },
    )
}

const GITHUB_URL_PLACEHOLDER: &str = "https://github.com/owner/zed-extension";

fn github_install_modal(open: Signal<bool>) -> impl IntoElement {
    let url = signal(String::new());
    when(
        move || open.get(),
        move || {
            let dismiss = move || {
                url.set(String::new());
                open.set(false);
            };
            crate::modals::dismiss_on_escape(dismiss);
            let input_ref = element_ref();
            nsh_core::element::after_render(move || input_ref.focus());
            let valid_input = move || {
                let trimmed = url.with(|s| s.trim().to_owned());
                trimmed.starts_with("https://github.com/")
                    || trimmed.starts_with("https://objects.githubusercontent.com/")
                    || trimmed.starts_with("https://release-assets.githubusercontent.com/")
                    || trimmed.starts_with("https://codeload.github.com/")
                    || trimmed.starts_with("http://127.0.0.1")
            };
            modal_backdrop(
                tr("marketplace.github_title"),
                modal_shell(460.)
                    .test_id("market-github-dialog")
                    .child(heading(tr("marketplace.github_title")))
                    .child(note(tr("marketplace.github_hint")))
                    .child(
                        text_field()
                            .element_ref(&input_ref)
                            .test_id("market-github-url")
                            .w_full()
                            .placeholder(GITHUB_URL_PLACEHOLDER)
                            .disabled(busy)
                            .value(move || url.get())
                            .on_change(move |s: &str| url.set(s.to_owned())),
                    )
                    .child(
                        view()
                            .w_full()
                            .p_2()
                            .rounded(|| theme().radius)
                            .bg(|| crate::theme::warning().opacity(0.12))
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(lucide_icon(Lucide::TriangleExclamationPoint, 15., || {
                                color(crate::theme::warning())
                            }))
                            .child(
                                text(tr("marketplace.github_warning"))
                                    .flex_1()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            ),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .child(
                                secondary_button(tr("modals.cancel"), dismiss)
                                    .test_id("market-github-cancel"),
                            )
                            .child(
                                primary_icon_button(
                                    Lucide::GitBranch,
                                    tr("marketplace.github_install"),
                                    move || {
                                        if busy() || !valid_input() {
                                            return;
                                        }
                                        let raw_url = url.with(|s| s.trim().to_owned());
                                        let proxy = proxy();
                                        let entry = MarketplaceEntry {
                                            source: GITHUB_SOURCE_ID.into(),
                                            source_kind: MarketplaceSourceKind::GitHubArchive,
                                            trust_tier: MarketplaceTrustTier::GitHubArchive,
                                            release: MarketplaceRelease {
                                                url: raw_url,
                                                ..Default::default()
                                            },
                                            ..Default::default()
                                        };
                                        dismiss();
                                        mutate(move |host| {
                                            host.install_marketplace(&entry, Some(&proxy))
                                        });
                                    },
                                )
                                .test_id("market-github-install")
                                .disabled(move || busy() || !valid_input()),
                            ),
                    ),
            )
        },
    )
}

pub(super) fn tabs() -> impl IntoElement {
    let drafts = super::form::Drafts::new();
    let initial = service().marketplace_settings();
    let use_market = !initial.offline && has_active_sources(&initial);
    let page = signal(if use_market {
        Page::Market
    } else {
        Page::Installed
    });
    let github_open = signal(false);
    let dev_dir = signal(None::<PathBuf>);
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
                        .child(options(page, github_open, dev_dir)),
                ),
        )
        .child(settings::operation_status())
        .child(settings::source_diagnostics())
        .child(when(
            move || page.get() == Page::Market,
            move || browser::browse(page, github_open, dev_dir),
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
        .child(github_install_modal(github_open))
        .child(dev_install_modal(dev_dir))
}
