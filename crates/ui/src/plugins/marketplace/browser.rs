use super::*;
use crate::{
    controls::{
        badge_pill, lucide_icon, modal_backdrop, modal_shell, option_checkbox, primary_icon_button,
        scope_chip, secondary_icon_button, text_field, top_menu, version_badge,
    },
    i18n::tr_string,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::element::ImageSrc;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

type Selection = (String, String);

const MAX_ICON_CACHE: usize = 256;

fn icon_cache() -> &'static Mutex<BTreeMap<String, ImageSrc>> {
    static CACHE: OnceLock<Mutex<BTreeMap<String, ImageSrc>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn format_downloads(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

pub(crate) fn trust_badge(tier: MarketplaceTrustTier) -> impl IntoElement {
    let key = match tier {
        MarketplaceTrustTier::OfficialSigned => "marketplace.trust_official",
        MarketplaceTrustTier::ZedCommunityRegistry => "marketplace.trust_zed",
        MarketplaceTrustTier::GitHubArchive => "marketplace.trust_github",
        MarketplaceTrustTier::LocalDev => "marketplace.trust_local",
    };
    badge_pill(tr(key), move || match tier {
        MarketplaceTrustTier::OfficialSigned => crate::theme::success(),
        MarketplaceTrustTier::ZedCommunityRegistry => theme().ring,
        MarketplaceTrustTier::GitHubArchive => crate::theme::warning(),
        MarketplaceTrustTier::LocalDev => theme().muted_foreground,
    })
}

fn decode_extension_icon(
    key: &str,
    raw: &[u8],
    dark_mode: bool,
    pixel_size: u32,
) -> Option<ImageSrc> {
    let ext = if raw.trim_ascii_start().starts_with(b"<") {
        "svg"
    } else if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
        "webp"
    } else if raw.starts_with(b"\x00\x00\x01\x00") {
        "ico"
    } else {
        return None;
    };
    let theme_id = if dark_mode { "dark" } else { "light" };
    let path = format!("market/{key}.{ext}");
    crate::icons::svg::cached_icon(theme_id, &path, raw, pixel_size, "#888888")
}

fn extension_icon(entry: &MarketplaceEntry, size_px: f32) -> AnyElement {
    let Some(icon_url) = entry.icon_url.as_ref() else {
        return lucide_icon(Lucide::Puzzle, size_px, || color(theme().ring)).into_element();
    };
    let dark_mode = nsh_core::element::dark();
    let theme_tag = if dark_mode { "d" } else { "l" };
    let key = format!(
        "{theme_tag}\0{}\0{}\0{}\0{icon_url}",
        entry.source, entry.release.id, entry.release.version
    );
    let cached = icon_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned();
    let src = signal(cached);
    let requested = signal(false);
    if src.with_untracked(Option::is_none) && !requested.get_untracked() && !settings().offline {
        requested.set(true);
        let item = entry.clone();
        let proxy = proxy();
        let host = service();
        let pixel_size = (size_px.ceil() as u32).saturating_mul(2).max(32);
        let cache_key = key.clone();
        spawn(async move {
            let decoded = blocking(move || {
                let bytes = host.marketplace_icon(&item, Some(&proxy)).ok()?;
                decode_extension_icon(&cache_key, &bytes, dark_mode, pixel_size)
            })
            .await
            .ok()
            .flatten();
            if let Some(img) = decoded {
                let mut guard = icon_cache().lock().unwrap_or_else(|e| e.into_inner());
                if guard.len() >= MAX_ICON_CACHE {
                    guard.clear();
                }
                guard.insert(key, img.clone());
                src.set(Some(img));
            }
        });
    }
    view()
        .w(px(size_px))
        .h(px(size_px))
        .items_center()
        .justify_center()
        .child(dynamic(move || match src.get() {
            Some(img) => vec![
                image(img)
                    .w(px(size_px))
                    .h(px(size_px))
                    .rounded(px(4.))
                    .object_fit(ResizeMode::Contain)
                    .into_element(),
            ],
            None => {
                vec![lucide_icon(Lucide::Puzzle, size_px, || color(theme().ring)).into_element()]
            }
        }))
        .into_element()
}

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
        (MarketplaceSort::Downloads, "marketplace.downloads_sort"),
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
        .child(extension_icon(entry, 22.))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_1()
                .child(heading(SharedString::from(title)))
                .child(
                    view().w_full().flex_row().items_center().gap_1p5().child(
                        text(SharedString::from(match entry.downloads {
                            Some(count) => {
                                format!("{} · ↓ {}", r.publisher, format_downloads(count))
                            }
                            None => r.publisher.clone(),
                        }))
                        .truncate()
                        .text_color(|| theme().muted_foreground)
                        .text_size(px(12.)),
                    ),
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

fn installed_versions_map() -> BTreeMap<String, String> {
    catalog()
        .plugins
        .iter()
        .map(|plugin| (plugin.id.clone(), plugin.version.clone()))
        .collect()
}

fn dependency_version_matches(version: &str, requirement: &str) -> bool {
    let req = requirement.trim();
    if req.is_empty() || req == "*" {
        return true;
    }
    let Ok(parsed_req) = semver::VersionReq::parse(req) else {
        return version == req;
    };
    let Ok(parsed_ver) = semver::Version::parse(version.trim()) else {
        return false;
    };
    parsed_req.matches(&parsed_ver)
}

fn find_dependency_candidate<'a>(
    parent_source: &str,
    dep: &MarketplaceDependency,
    catalog_entries: &'a [MarketplaceEntry],
) -> Option<&'a MarketplaceEntry> {
    let eligible = |candidate: &&MarketplaceEntry| {
        candidate.release.id == dep.id
            && candidate.installable
            && dependency_version_matches(&candidate.release.version, &dep.version)
    };
    catalog_entries
        .iter()
        .filter(|candidate| candidate.source == parent_source)
        .find(eligible)
        .or_else(|| catalog_entries.iter().find(eligible))
}

fn collect_dependency_install_plan(
    target: &MarketplaceEntry,
    catalog_entries: &[MarketplaceEntry],
    installed: &BTreeMap<String, String>,
) -> (Vec<MarketplaceEntry>, Vec<MarketplaceDependency>) {
    let mut plan = Vec::new();
    let mut unresolved = Vec::new();
    let mut visiting = BTreeSet::new();
    let mut planned = BTreeSet::new();
    collect_recursive(
        target,
        catalog_entries,
        installed,
        &mut visiting,
        &mut planned,
        &mut plan,
        &mut unresolved,
    );
    (plan, unresolved)
}

fn collect_recursive(
    current: &MarketplaceEntry,
    catalog_entries: &[MarketplaceEntry],
    installed: &BTreeMap<String, String>,
    visiting: &mut BTreeSet<String>,
    planned: &mut BTreeSet<String>,
    plan: &mut Vec<MarketplaceEntry>,
    unresolved: &mut Vec<MarketplaceDependency>,
) {
    if !visiting.insert(current.release.id.clone()) {
        return;
    }
    for dep in &current.dependencies {
        if installed
            .get(&dep.id)
            .is_some_and(|v| dependency_version_matches(v, &dep.version))
            || planned.contains(&dep.id)
        {
            continue;
        }
        if let Some(found) = find_dependency_candidate(&current.source, dep, catalog_entries) {
            collect_recursive(
                found,
                catalog_entries,
                installed,
                visiting,
                planned,
                plan,
                unresolved,
            );
            if planned.insert(found.release.id.clone()) {
                plan.push(found.clone());
            }
        } else if !unresolved.iter().any(|u| u.id == dep.id) {
            unresolved.push(dep.clone());
        }
    }
    visiting.remove(&current.release.id);
}

fn detail(
    item: &MarketplaceEntry,
    all_entries: &[MarketplaceEntry],
    needs_approval: bool,
) -> AnyElement {
    let r = &item.release;
    let entry = Arc::new(item.clone());
    let installed_versions = installed_versions_map();
    let missing_deps: Vec<_> = item
        .dependencies
        .iter()
        .filter(|dep| {
            !installed_versions
                .get(&dep.id)
                .is_some_and(|v| dependency_version_matches(v, &dep.version))
        })
        .cloned()
        .collect();
    let (dep_plan, unresolved_deps) =
        collect_dependency_install_plan(item, all_entries, &installed_versions);
    let confirm_deps = signal(false);

    let mut header = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(extension_icon(item, 28.))
        .child(heading(SharedString::from(r.name.clone())))
        .child(version_badge(SharedString::from(r.version.clone())))
        .child(trust_badge(item.trust_tier));
    if let Some(repo_url) = item
        .repository_url
        .as_deref()
        .filter(|url| nsh_core::open_url::check_url(url).is_ok())
    {
        let repo_url = repo_url.to_owned();
        header = header.child(
            secondary_icon_button(
                Lucide::ExternalLink,
                tr("marketplace.repository"),
                move || {
                    drop(nsh_core::element::open_url(repo_url.clone()));
                },
            )
            .test_id("market-open-repository"),
        );
    }

    let mut body = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .p_3()
        .gap_2()
        .child(header)
        .child(note(SharedString::from(format!(
            "{} · {} · {}",
            r.publisher, r.category, item.source
        ))))
        .child(note(SharedString::from(r.id.clone())));
    if let Some(downloads) = item.downloads {
        let count_text = format_downloads(downloads);
        body = body.child(note(SharedString::from(nsh_core::t!(
            "marketplace.downloads",
            count = count_text.as_str()
        ))));
    }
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
        let has_missing_deps = !missing_deps.is_empty();
        let action = if item.installed.is_some() {
            "plugin_tools.upgrade"
        } else {
            "plugin_tools.install"
        };
        body = body.child(
            view().flex_row().child(
                primary_button(tr(action), move || {
                    if has_missing_deps {
                        confirm_deps.set(true);
                        return;
                    }
                    let selected = install.clone();
                    let proxy = proxy();
                    mutate(move |host| host.install_marketplace(&selected, Some(&proxy)));
                })
                .test_id("market-install-selected")
                .disabled(busy),
            ),
        );
        if has_missing_deps {
            let selected = entry.clone();
            let dep_plan = dep_plan.clone();
            let unresolved = unresolved_deps.clone();
            let missing_list = missing_deps.clone();
            body = body.child(when(
                move || confirm_deps.get(),
                move || {
                    let dismiss = move || confirm_deps.set(false);
                    crate::modals::dismiss_on_escape(dismiss);
                    let mut shell = modal_shell(420.)
                        .test_id("market-deps-dialog")
                        .child(heading(tr("marketplace.dependencies")))
                        .child(note(tr("marketplace.deps_prompt")));
                    for dep in &missing_list {
                        let label = if dep.version.is_empty() {
                            dep.id.clone()
                        } else {
                            format!("{} · {}", dep.id, dep.version)
                        };
                        shell = shell.child(note(SharedString::from(label)));
                    }
                    if !unresolved.is_empty() {
                        shell = shell.child(notice("marketplace.deps_missing"));
                    }
                    let can_install = unresolved.is_empty();
                    let deps_to_install = dep_plan.clone();
                    let target = selected.clone();
                    modal_backdrop(
                        tr("marketplace.dependencies"),
                        shell.child(
                            view()
                                .w_full()
                                .flex_row()
                                .justify_end()
                                .gap_2()
                                .child(
                                    secondary_button(tr("modals.cancel"), dismiss)
                                        .test_id("market-deps-cancel"),
                                )
                                .child(
                                    primary_icon_button(
                                        Lucide::Check,
                                        tr("marketplace.deps_confirm"),
                                        move || {
                                            if busy() || !can_install {
                                                return;
                                            }
                                            let plan = deps_to_install.clone();
                                            let item = target.clone();
                                            let proxy = proxy();
                                            dismiss();
                                            mutate(move |host| {
                                                for dep in &plan {
                                                    host.install_marketplace(dep, Some(&proxy))?;
                                                }
                                                host.install_marketplace(&item, Some(&proxy))
                                            });
                                        },
                                    )
                                    .test_id("market-deps-confirm")
                                    .disabled(move || busy() || !can_install),
                                ),
                        ),
                    )
                },
            ));
        }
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
    body = body.child(note(SharedString::from(format!(
        "{} · {}",
        r.license,
        nsh_core::t!(license)
    ))));
    if !item.dependencies.is_empty() {
        body = body.child(heading(tr("marketplace.dependencies")));
        for dep in &item.dependencies {
            let satisfied = installed_versions
                .get(&dep.id)
                .is_some_and(|v| dependency_version_matches(v, &dep.version));
            let status_key = if satisfied {
                "marketplace.installed"
            } else {
                "plugins.missing"
            };
            let dep_label = if dep.version.is_empty() {
                format!("{} · {}", dep.id, nsh_core::t!(status_key))
            } else {
                format!(
                    "{} ({}) · {}",
                    dep.id,
                    dep.version,
                    nsh_core::t!(status_key)
                )
            };
            body = body.child(note(SharedString::from(dep_label)));
        }
    }
    body = body.child(heading(tr("plugins.permissions")));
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
    if let Some(readme) = item.readme.as_deref().filter(|s| !s.trim().is_empty()) {
        body = body.child(heading(tr("marketplace.readme"))).child(
            crate::modals::documentation::markdown_body(
                "market-readme",
                readme.to_owned(),
                13,
                |url| {
                    if nsh_core::open_url::check_url(&url).is_ok() {
                        drop(nsh_core::element::open_url(url));
                    }
                },
            ),
        );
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
                        vec![detail(e, &results.entries, approval)]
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

fn setup(github_open: Signal<bool>, dev_dir: Signal<Option<PathBuf>>) -> AnyElement {
    let intro = view()
        .w_full()
        .flex_col()
        .items_start()
        .p_3()
        .gap_2()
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
            view()
                .w_full()
                .flex_col()
                .items_start()
                .gap_1p5()
                .child(
                    primary_icon_button(
                        Lucide::Globe,
                        tr("marketplace.connect_zed"),
                        connect_official_zed,
                    )
                    .test_id("market-setup-zed")
                    .disabled(busy),
                )
                .child(
                    secondary_icon_button(
                        Lucide::FolderPlus,
                        tr("marketplace.install_dev"),
                        move || pick_dev_extension(dev_dir),
                    )
                    .test_id("market-setup-dev")
                    .disabled(busy),
                )
                .child(
                    secondary_icon_button(
                        Lucide::GitBranch,
                        tr("marketplace.install_github"),
                        move || github_open.set(true),
                    )
                    .test_id("market-setup-github")
                    .disabled(busy),
                )
                .child(
                    secondary_button(tr("marketplace.disk"), settings::install)
                        .test_id("market-setup-disk")
                        .disabled(busy),
                ),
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
        .into_element()
}

pub(super) fn browse(
    page: Signal<Page>,
    github_open: Signal<bool>,
    dev_dir: Signal<Option<PathBuf>>,
) -> AnyElement {
    let needs_source = computed(|| {
        let _ = catalog();
        let options = settings();
        !has_active_sources(&options) && !service().marketplace(&Default::default()).available
    });
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .child(when(
            move || needs_source.get(),
            move || setup(github_open, dev_dir),
        ))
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
    crate::windows::settings::register_local_search(
        move || query.with_untracked(|value| !value.text.is_empty()),
        move || query.update(|value| value.text.clear()),
    );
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
                        .disabled(|| {
                            let s = settings();
                            busy() || s.offline || !has_active_sources(&s)
                        }),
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
            let mut sources = options
                .sources
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>();
            for z in options.zed_registries.iter().filter(|z| z.enabled) {
                sources.push(z.id.clone());
            }
            let updatable: Vec<MarketplaceEntry> = results
                .entries
                .iter()
                .filter(|entry| {
                    results
                        .updates
                        .iter()
                        .any(|u| !u.needs_approval && u.applies_to(entry))
                })
                .cloned()
                .collect();
            let mut toolbar = view()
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
                });
            if !updatable.is_empty() {
                let batch = updatable;
                toolbar = toolbar.child(
                    primary_icon_button(
                        Lucide::CloudDownload,
                        tr("marketplace.update_all"),
                        move || {
                            let entries = batch.clone();
                            let proxy = proxy();
                            mutate(move |host| {
                                for item in &entries {
                                    host.install_marketplace(item, Some(&proxy))?;
                                }
                                Ok(())
                            });
                        },
                    )
                    .test_id("market-update-all")
                    .disabled(busy),
                );
            }
            let mut parts = vec![toolbar.into_element()];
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

    struct RichMarketplaceMock {
        installed: Mutex<Vec<String>>,
    }

    impl open_deveco_core::plugin::PluginService for RichMarketplaceMock {
        fn source_status(&self) -> open_deveco_core::plugin::PluginSourceStatus {
            open_deveco_core::plugin::PluginSourceStatus {
                available: true,
                ..Default::default()
            }
        }

        fn catalog(&self) -> Arc<open_deveco_core::plugin::Catalog> {
            let done = self.installed.lock().unwrap();
            let plugins = done
                .iter()
                .map(|id| open_deveco_core::plugin::PluginInfo {
                    id: id.clone(),
                    name: id.clone(),
                    version: "2.0.0".into(),
                    ..Default::default()
                })
                .collect();
            Arc::new(open_deveco_core::plugin::Catalog {
                plugins,
                generation: done.len() as u64,
                ..Default::default()
            })
        }

        fn marketplace_settings(&self) -> MarketplaceSettings {
            MarketplaceSettings {
                zed_registries: vec![ZedRegistrySource::official()],
                ..Default::default()
            }
        }

        fn marketplace(&self, _: &MarketplaceQuery) -> MarketplaceCatalog {
            let done = self.installed.lock().unwrap();
            let dep_installed = done.iter().any(|id| id == "zed.helper");
            let dep_entry = MarketplaceEntry {
                source: ZED_OFFICIAL_REGISTRY_ID.into(),
                source_kind: MarketplaceSourceKind::ZedRegistry,
                trust_tier: MarketplaceTrustTier::ZedCommunityRegistry,
                archive_format: ArchiveFormat::TarGz,
                release: MarketplaceRelease {
                    id: "zed.helper".into(),
                    name: "Helper".into(),
                    version: "1.0.0".into(),
                    publisher: "Zed Community".into(),
                    category: "Tools".into(),
                    ..Default::default()
                },
                compatible: true,
                installable: !dep_installed,
                installed: dep_installed.then(|| "1.0.0".into()),
                ..Default::default()
            };
            let main_entry = MarketplaceEntry {
                source: ZED_OFFICIAL_REGISTRY_ID.into(),
                source_kind: MarketplaceSourceKind::ZedRegistry,
                trust_tier: MarketplaceTrustTier::ZedCommunityRegistry,
                archive_format: ArchiveFormat::TarGz,
                release: MarketplaceRelease {
                    id: "zed.rich".into(),
                    name: "Rich Theme".into(),
                    version: "2.0.0".into(),
                    publisher: "Zed Industries".into(),
                    category: "Themes".into(),
                    description: "A Zed community theme".into(),
                    ..Default::default()
                },
                compatible: true,
                installable: true,
                installed: Some("1.0.0".into()),
                icon_url: Some("https://cdn.zed.dev/rich.svg".into()),
                repository_url: Some("https://github.com/zed-extensions/rich".into()),
                readme: Some("# Rich Docs\nIncludes syntax styles.".into()),
                downloads: Some(42_500),
                dependencies: vec![MarketplaceDependency {
                    id: "zed.helper".into(),
                    version: "^1.0".into(),
                }],
                ..Default::default()
            };
            let updates = if !done.iter().any(|id| id == "zed.rich") {
                vec![UpdateAvailable {
                    source: ZED_OFFICIAL_REGISTRY_ID.into(),
                    id: "zed.rich".into(),
                    version: "2.0.0".into(),
                    installed: "1.0.0".into(),
                    needs_approval: false,
                }]
            } else {
                vec![]
            };
            MarketplaceCatalog {
                available: true,
                entries: vec![main_entry, dep_entry],
                updates,
                categories: vec!["Themes".into(), "Tools".into()],
                issues: Vec::new(),
            }
        }

        fn marketplace_icon(
            &self,
            _: &MarketplaceEntry,
            _: Option<&str>,
        ) -> Result<Vec<u8>, String> {
            Ok(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="#3b82f6"/></svg>"##.to_vec())
        }

        fn install_marketplace(
            &self,
            entry: &MarketplaceEntry,
            _: Option<&str>,
        ) -> Result<(), String> {
            self.installed
                .lock()
                .unwrap()
                .push(entry.release.id.clone());
            Ok(())
        }
    }

    static RICH_MOCK: std::sync::Mutex<Option<Arc<RichMarketplaceMock>>> = Mutex::new(None);

    #[component]
    fn RichMarketplaceHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        if let Some(mock) = RICH_MOCK.lock().unwrap().as_ref().cloned() {
            crate::plugins::controller::set_test_service(mock);
        }
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .gap_1()
                    .child(
                        secondary_button("zh-CN", || {
                            crate::i18n::apply_locale(crate::i18n::LanguageOption::ZhCn);
                        })
                        .test_id("locale-zh-cn"),
                    )
                    .child(
                        secondary_button("zh-TW", || {
                            crate::i18n::apply_locale(crate::i18n::LanguageOption::ZhTw);
                        })
                        .test_id("locale-zh-tw"),
                    )
                    .child(
                        secondary_button("ru", || {
                            crate::i18n::apply_locale(crate::i18n::LanguageOption::Ru);
                        })
                        .test_id("locale-ru"),
                    )
                    .child(
                        secondary_button("en", || {
                            crate::i18n::apply_locale(crate::i18n::LanguageOption::En);
                        })
                        .test_id("locale-en"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(super::super::tabs()))
    }

    #[test]
    fn rich_zed_marketplace_renders_badges_readme_dependencies_and_four_locales_in_light_and_dark()
    -> Result<(), String> {
        let mock = Arc::new(RichMarketplaceMock {
            installed: Mutex::new(Vec::new()),
        });
        *RICH_MOCK.lock().unwrap() = Some(mock.clone());

        for scheme in [
            nsh_engine::ColorScheme::Light,
            nsh_engine::ColorScheme::Dark,
        ] {
            let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<RichMarketplaceHarness>());
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(980.), px(720.));
            let mut ui = Headless::start(cfg).expect("marketplace light/dark");
            ui.wait_for("Rich Theme")?;
            ui.wait_for("id:market-update-all")?;
            ui.press("Rich Theme")?;
            ui.wait_for("Zed Registry")?;
            ui.wait_for("42.5k downloads")?;
            ui.wait_for("Rich Docs")?;
            ui.wait_for("id:market-open-repository")?;
        }

        // Verify dependency confirmation modal and all 4 locales cleanly in one window.
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<RichMarketplaceHarness>());
        cfg.viewport = nsh_engine::Size::new(px(980.), px(720.));
        let mut ui = Headless::start(cfg).expect("dependency modal and locales");
        ui.wait_for("Rich Theme")?;
        ui.press("Rich Theme")?;
        ui.wait_for("Zed Registry")?;
        for (btn, expected) in [
            ("id:locale-zh-cn", "Zed 注册表"),
            ("id:locale-zh-tw", "Zed 登錄檔"),
            ("id:locale-ru", "Реестр Zed"),
            ("id:locale-en", "Zed Registry"),
        ] {
            ui.press(btn)?;
            ui.wait_for(expected)?;
        }

        ui.wait_for("id:market-install-selected")?;
        ui.press("id:market-install-selected")?;
        ui.wait_for("id:market-deps-dialog")?;
        ui.wait_for("zed.helper · ^1.0")?;
        ui.press("id:market-deps-confirm")?;
        ui.wait_for("Rich Theme")?;
        for _ in 0..20 {
            if mock.installed.lock().unwrap().len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let installed = mock.installed.lock().unwrap().clone();
        assert_eq!(
            installed,
            vec!["zed.helper".to_owned(), "zed.rich".to_owned()]
        );

        // Verify Update All triggers upgrades across non-approval entries cleanly.
        mock.installed.lock().unwrap().clear();
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<RichMarketplaceHarness>());
        cfg.viewport = nsh_engine::Size::new(px(980.), px(720.));
        let mut ui = Headless::start(cfg).expect("update all");
        ui.wait_for("id:market-update-all")?;
        ui.press("id:market-update-all")?;
        for _ in 0..20 {
            if !mock.installed.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(mock.installed.lock().unwrap().as_slice(), ["zed.rich"]);

        assert!(dependency_version_matches("1.2.3", "^1.0"));
        assert!(!dependency_version_matches("0.9.0", "^1.0"));
        let dep_req = MarketplaceDependency {
            id: "zed.helper".into(),
            version: "^1.0".into(),
        };
        let wrong_ver = MarketplaceEntry {
            source: ZED_OFFICIAL_REGISTRY_ID.into(),
            installable: true,
            release: MarketplaceRelease {
                id: "zed.helper".into(),
                version: "0.5.0".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let foreign_ok = MarketplaceEntry {
            source: "community".into(),
            installable: true,
            release: MarketplaceRelease {
                id: "zed.helper".into(),
                version: "1.2.0".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let same_ok = MarketplaceEntry {
            source: ZED_OFFICIAL_REGISTRY_ID.into(),
            installable: true,
            release: MarketplaceRelease {
                id: "zed.helper".into(),
                version: "1.1.0".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let candidates = [wrong_ver, foreign_ok, same_ok];
        let picked =
            find_dependency_candidate(ZED_OFFICIAL_REGISTRY_ID, &dep_req, &candidates).unwrap();
        assert_eq!(picked.source, ZED_OFFICIAL_REGISTRY_ID);
        assert_eq!(picked.release.version, "1.1.0");

        Ok(())
    }
}
