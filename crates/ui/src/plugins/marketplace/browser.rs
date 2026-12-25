use super::*;
use crate::{
    controls::{
        lucide_icon, option_checkbox, scope_chip, secondary_icon_button, text_field, top_menu,
        version_badge,
    },
    i18n::tr_string,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::element::ImageSrc;
use std::sync::Arc;

type Selection = (String, String);

fn filters(query: Signal<MarketplaceQuery>, data: &[String], category: bool) -> AnyElement {
    let all = if category {
        "marketplace.categories"
    } else {
        "marketplace.all_sources"
    };
    let items = std::iter::once(String::new())
        .chain(data.iter().cloned())
        .map(move |value| {
            let label = if value.is_empty() {
                nsh_core::t!(all)
            } else {
                value.clone()
            };
            let selected = value.clone();
            icon_menu_radio_action(
                move || {
                    query.with(|q| {
                        if category {
                            q.category == selected
                        } else {
                            q.source == selected
                        }
                    })
                },
                SharedString::from(label),
                move || {
                    query.update(|q| {
                        if category {
                            q.category = value.clone();
                        } else {
                            q.source = value.clone();
                        }
                    })
                },
            )
            .into_element()
        })
        .collect();
    top_menu(
        move || {
            query.with(|q| {
                let filter = if category { &q.category } else { &q.source };
                let value = if filter.is_empty() {
                    nsh_core::t!(all)
                } else {
                    filter.clone()
                };
                SharedString::from(format!("{value} ▾"))
            })
        },
        items,
    )
    .into_element()
}

fn sort(query: Signal<MarketplaceQuery>) -> impl IntoElement {
    let items = [
        (MarketplaceSort::Name, "marketplace.name"),
        (MarketplaceSort::Publisher, "marketplace.publisher"),
        (MarketplaceSort::Updated, "marketplace.updated"),
    ];
    top_menu(
        move || {
            let key = items
                .iter()
                .find(|(sort, _)| *sort == query.with(|q| q.sort))
                .unwrap()
                .1;
            SharedString::from(format!("{} ▾", nsh_core::t!(key)))
        },
        items
            .into_iter()
            .map(move |(sort, key)| {
                icon_menu_radio_action(
                    move || query.with(|q| q.sort == sort),
                    tr(key),
                    move || query.update(|q| q.sort = sort),
                )
                .into_element()
            })
            .collect(),
    )
}

fn row(entry: &MarketplaceEntry, current: Signal<Option<Selection>>) -> AnyElement {
    let r = &entry.release;
    let key = (entry.source.clone(), r.id.clone());
    let checked = key.clone();
    let active = move || current.with(|s| s.as_ref() == Some(&checked));
    let title = if entry.conflict || !entry.compatible || r.yanked {
        format!("{} · {}", r.name, entry.source)
    } else {
        r.name.clone()
    };
    let action = if entry.conflicting_source.is_some() {
        "marketplace.id_conflict"
    } else if r.yanked {
        "marketplace.withdrawn_short"
    } else if !entry.compatible {
        "plugins.incompatible"
    } else if entry.installable && entry.installed.is_some() {
        "plugin_tools.upgrade"
    } else if entry.installable {
        "plugin_tools.install"
    } else if entry.installed.is_some() {
        "marketplace.installed"
    } else {
        "plugins.blocked"
    };
    let installable = entry.installable;
    button()
        .w_full()
        .min_w(px(0.))
        .px_2p5()
        .py_3()
        .flex_row()
        .items_center()
        .gap_2()
        .selected(active.clone())
        .bg(move || {
            if active() {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || current.set(Some(key.clone())))
        .child(lucide_icon(Lucide::Puzzle, 22., || color(theme().ring)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_1()
                .child(heading(SharedString::from(title)))
                .child(
                    text(SharedString::from(r.publisher.clone()))
                        .truncate()
                        .text_color(|| theme().muted_foreground)
                        .text_size(px(12.)),
                ),
        )
        .child(text(tr(action)).text_size(px(12.)).text_color(move || {
            if installable {
                crate::theme::success()
            } else {
                theme().muted_foreground
            }
        }))
        .into_element()
}

fn screenshot(entry: Arc<MarketplaceEntry>) -> impl IntoElement {
    let uri = signal(None::<ImageSrc>);
    let selected = signal(None::<usize>);
    let loading = signal(None::<usize>);
    let error = signal(None::<String>);
    let mut actions = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(note(tr("marketplace.screenshots")));
    for i in 0..entry.release.screenshots.len() {
        let preview = entry.clone();
        actions = actions.child(
            scope_chip(
                SharedString::from((i + 1).to_string()),
                move || loading.get().or(selected.get()) == Some(i),
                move || {
                    if selected.get_untracked() == Some(i) {
                        error.set(None);
                        return;
                    }
                    let item = preview.clone();
                    let proxy = proxy();
                    let host = service();
                    error.set(None);
                    loading.set(Some(i));
                    // Bound the image response to the preview that requested it.
                    spawn(async move {
                        let result = blocking(move || {
                            let png = host.marketplace_image(&item, i, Some(&proxy))?;
                            Ok::<String, String>(format!(
                                "data:image/png;base64,{}",
                                STANDARD.encode(png)
                            ))
                        })
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r);
                        loading.set(None);
                        match result {
                            Ok(data) => {
                                selected.set(Some(i));
                                uri.set(Some(ImageSrc::from(data)));
                            }
                            Err(e) => error.set(Some(e)),
                        }
                    });
                },
            )
            .test_id(&format!("market-screenshot-{i}"))
            .disabled(move || busy() || loading.get().is_some()),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(actions)
        .child(when(
            move || loading.get().is_some(),
            || {
                view()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(crate::controls::spinner_icon(14., || color(theme().ring)))
                    .child(note(tr("marketplace.loading_screenshot")))
            },
        ))
        .child(when(
            move || error.with(Option::is_some),
            move || {
                text(move || error.get().unwrap_or_default())
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(dynamic(move || {
            uri.get()
                .filter(|_| loading.get().is_none())
                .map(|src| {
                    image(src)
                        .test_id("market-screenshot-preview")
                        .w_full()
                        .h(px(210.))
                        .object_fit(ResizeMode::Contain)
                        .into_element()
                })
                .into_iter()
                .collect::<Vec<_>>()
        }))
}

fn notice(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.5))
        .text_color(|| theme().destructive)
}

fn detail(item: &MarketplaceEntry, needs_approval: bool) -> AnyElement {
    let r = &item.release;
    let entry = Arc::new(item.clone());
    let mut body = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .p_3()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(heading(SharedString::from(r.name.clone())))
                .child(version_badge(SharedString::from(r.version.clone()))),
        )
        .child(note(SharedString::from(format!(
            "{} · {} · {}",
            r.publisher, r.category, item.source
        ))))
        .child(note(SharedString::from(r.id.clone())));
    if let Some(source) = &item.conflicting_source {
        let source = source.clone();
        body = body.child(
            text(move || nsh_core::t!("marketplace.installed_elsewhere", source = source.as_str()))
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        );
    }
    if item.conflict {
        body = body.child(notice("marketplace.conflict"));
    }
    if !item.compatible {
        body = body.child(notice("plugins.incompatible"));
    }
    if r.yanked {
        body = body.child(notice("marketplace.withdrawn"));
    }
    if needs_approval {
        body = body.child(notice("marketplace.reauthorize"));
    }
    if item.installable {
        let install = entry.clone();
        let action = if item.installed.is_some() {
            "plugin_tools.upgrade"
        } else {
            "plugin_tools.install"
        };
        body = body.child(
            view().flex_row().child(
                primary_button(tr(action), move || {
                    let selected = install.clone();
                    let proxy = proxy();
                    mutate(move |host| host.install_marketplace(&selected, Some(&proxy)));
                })
                .test_id("market-install-selected")
                .disabled(busy),
            ),
        );
    }
    if let Some(current) = &item.installed {
        body = body.child(note(SharedString::from(format!(
            "{} · {current}",
            nsh_core::t!("marketplace.installed")
        ))));
        if !item.installable && *current == r.version {
            body = body.child(note(tr("marketplace.enable")));
        }
    }
    body = body
        .child(text(SharedString::from(r.description.clone())).text_size(px(13.)))
        .child(note(SharedString::from(format!(
            "API {} · IDE {}",
            r.api_version,
            r.ide_version.as_deref().unwrap_or("*")
        ))));
    let license = match r.license.as_str() {
        "MIT" | "ISC" | "Apache-2.0" | "BSD-2-Clause" | "BSD-3-Clause" | "GPL-3.0-only"
        | "GPL-3.0-or-later" => "marketplace.gpl",
        _ => "marketplace.review_license",
    };
    body = body
        .child(note(SharedString::from(format!(
            "{} · {}",
            r.license,
            nsh_core::t!(license)
        ))))
        .child(heading(tr("plugins.permissions")));
    if r.permissions.is_empty() {
        body = body.child(note(tr("marketplace.none")));
    }
    for permission in &r.permissions {
        body = body.child(note(SharedString::from(settings::permission_label(
            permission,
        ))));
        let scopes = match permission.as_str() {
            "workspace.read" => Some(&r.host.read),
            "workspace.write" => Some(&r.host.write),
            "network.https" => Some(&r.host.hosts),
            _ => None,
        };
        for scope in scopes.into_iter().flatten() {
            body = body.child(view().pl_3().child(note(SharedString::from(scope.clone()))));
        }
    }
    if r.host.persistent {
        body = body.child(note(tr("plugins.persistent_guest")));
    }
    if !r.screenshots.is_empty() {
        body = body.child(screenshot(entry));
    }
    body = body.child(heading(tr("marketplace.history")));
    for row in &item.history {
        let state = if row.yanked {
            nsh_core::t!("marketplace.withdrawn_short")
        } else {
            String::new()
        };
        body = body.child(note(SharedString::from(format!(
            "{}  {}  {}",
            row.version, state, row.notes
        ))));
    }
    body.into_element()
}

fn content(
    results: Arc<MarketplaceCatalog>,
    current: Signal<Option<Selection>>,
    page: Signal<Page>,
) -> AnyElement {
    if !results.available {
        if busy() {
            return view().flex_1().into_element();
        }
        let (title, reason) = if settings().offline {
            ("marketplace.offline", "market_setup.offline")
        } else {
            ("marketplace.unavailable", "marketplace.empty")
        };
        return view()
            .flex_1()
            .w_full()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(lucide_icon(Lucide::Puzzle, 32., || {
                color(theme().muted_foreground)
            }))
            .child(heading(tr(title)))
            .child(note(tr(reason)))
            .child(secondary_button(
                tr("marketplace.repositories"),
                move || page.set(Page::Repositories),
            ))
            .into_element();
    }
    let mut rows = view().w_full().flex_col();
    if results.entries.is_empty() {
        rows = rows.child(view().p_3().child(note(tr("plugins.no_results"))));
    }
    for entry in &results.entries {
        rows = rows.child(row(entry, current));
    }
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_row()
        .border_1()
        .border_color(|| theme().border)
        .child(scroll().w(relative(0.44)).h_full().child(rows))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .border_l_1()
                .border_color(|| theme().border)
                .child(scroll().w_full().h_full().child(dynamic(move || {
                    let key = current.get();
                    if let Some(e) = results.entries.iter().find(|e| {
                        key.as_ref()
                            .is_some_and(|k| k.0 == e.source && k.1 == e.release.id)
                    }) {
                        let approval = results
                            .updates
                            .iter()
                            .any(|u| u.needs_approval && u.applies_to(e));
                        vec![detail(e, approval)]
                    } else {
                        vec![
                            view()
                                .w_full()
                                .p_4()
                                .justify_center()
                                .child(note(tr("marketplace.select")))
                                .into_element(),
                        ]
                    }
                }))),
        )
        .into_element()
}

fn setup() -> impl IntoElement {
    let intro = view()
        .w_full()
        .flex_col()
        .items_start()
        .p_3()
        .gap_3()
        .child(lucide_icon(Lucide::Puzzle, 24., || {
            color(theme().muted_foreground)
        }))
        .child(heading(tr("market_setup.title")))
        .child(note(tr("market_setup.intro")))
        .child(when(
            || settings().offline,
            || note(tr("market_setup.offline")),
        ))
        .child(
            secondary_button(tr("marketplace.disk"), settings::install)
                .test_id("market-setup-disk")
                .disabled(busy),
        );
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_row()
        .border_1()
        .border_color(|| theme().border)
        .child(scroll().w(relative(0.45)).h_full().child(intro))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .border_l_1()
                .border_color(|| theme().border)
                .child(
                    scroll().w_full().h_full().child(
                        view()
                            .w_full()
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .child(heading(tr("market_setup.source")))
                            .child(repositories::add_form()),
                    ),
                ),
        )
}

pub(super) fn browse(page: Signal<Page>) -> AnyElement {
    let needs_source = computed(|| {
        let _ = catalog();
        settings().sources.is_empty() && !service().marketplace(&Default::default()).available
    });
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .child(when(move || needs_source.get(), setup))
        .child(when(
            move || !needs_source.get(),
            move || search(page, false),
        ))
        .into_element()
}

pub(super) fn search(page: Signal<Page>, updates_only: bool) -> AnyElement {
    let query = signal(MarketplaceQuery {
        compatible_only: true,
        ..Default::default()
    });
    let current = signal(None::<Selection>);
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .test_id("market-search")
                        .placeholder(tr_string("marketplace.search"))
                        .value(move || query.with(|q| q.text.clone()))
                        .on_change(move |s: &str| query.update(|q| q.text = s.into())),
                )
                .child(
                    secondary_icon_button(Lucide::RefreshCw, tr("marketplace.refresh"), refresh)
                        .disabled(|| busy() || settings().offline || settings().sources.is_empty()),
                ),
        )
        .child(dynamic(move || {
            let options = settings();
            let _ = catalog();
            let mut results = service().marketplace(&query.get());
            if updates_only {
                // The host reports all updates independently of query filters.
                // Keep the filtered order and only select an actual upgrade.
                results
                    .entries
                    .retain(|entry| results.updates.iter().any(|u| u.applies_to(entry)));
                if let Some(first) = results.entries.first()
                    && !current.with_untracked(|key| {
                        key.as_ref().is_some_and(|k| {
                            results
                                .entries
                                .iter()
                                .any(|e| e.source == k.0 && e.release.id == k.1)
                        })
                    })
                {
                    current.set(Some((first.source.clone(), first.release.id.clone())));
                }
            }
            let results = Arc::new(results);
            let sources = options
                .sources
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            let mut parts = vec![
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(filters(query, &results.categories, true))
                    .child(filters(query, &sources, false))
                    .child(sort(query))
                    .child(if updates_only {
                        option_checkbox(
                            "marketplace.update_available",
                            || true,
                            move |_| page.set(Page::Installed),
                        )
                        .into_element()
                    } else {
                        option_checkbox(
                            "marketplace.compatible",
                            move || query.with(|q| q.compatible_only),
                            move |value| query.update(|q| q.compatible_only = value),
                        )
                        .into_element()
                    })
                    .into_element(),
            ];
            for issue in &results.issues {
                parts.push(note(SharedString::from(issue.clone())).into_element());
            }
            if updates_only && results.available && results.updates.is_empty() {
                parts.push(note(tr("marketplace.no_updates")).into_element());
            } else {
                parts.push(content(results, current, page));
            }
            parts
        }))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    #[component]
    fn ForeignInstallation() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let entry = MarketplaceEntry {
            source: "community".into(),
            conflicting_source: Some("studio".into()),
            conflict: true,
            compatible: true,
            release: MarketplaceRelease {
                id: "demo.theme".into(),
                name: "Theme".into(),
                version: "1.0.0".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let current = signal(Some((entry.source.clone(), entry.release.id.clone())));
        let update = UpdateAvailable {
            source: "studio".into(),
            id: entry.release.id.clone(),
            version: entry.release.version.clone(),
            installed: "0.9.0".into(),
            needs_approval: true,
        };
        let results = MarketplaceCatalog {
            available: true,
            entries: vec![entry],
            updates: vec![update],
            ..Default::default()
        };
        view().size_full().flex_col().child(content(
            Arc::new(results),
            current,
            signal(Page::Market),
        ))
    }

    #[test]
    fn a_foreign_id_names_the_owner_without_advertising_management() -> Result<(), String> {
        let mut ui = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ForeignInstallation,
        >()))
        .expect("plugin detail");
        ui.wait_for("ID conflict")?;
        ui.wait_for("This plugin ID is already installed from studio.")?;
        assert!(
            !ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains("Manage access")
                    || text.contains("Installed ·")
                    || text.contains("New access requested"))
        );
        Ok(())
    }
}
