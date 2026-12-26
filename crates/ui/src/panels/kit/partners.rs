use super::*;
use crate::controls::{TabListState, menu_action, tab_list, top_menu};
use crate::windows::{tool_window, window_title_bar};
use nsh_core::desktop::WindowKind;

pub(crate) fn partners_window() -> impl IntoElement {
    tool_window(
        "open-deveco-partner-sdk",
        WindowKind::Normal,
        (1150., 705.),
        tr_string("kit.partner"),
        kit::partners,
        kit::set_partners,
        body,
    )
}

fn dependencies() -> BTreeSet<String> {
    let Some(module) = store::ohpm_active_module() else {
        return BTreeSet::new();
    };
    module
        .dependencies
        .into_iter()
        .chain(module.dev_dependencies)
        .chain(module.dynamic_dependencies)
        .map(|(package, _)| package)
        .collect()
}

fn refresh() {
    store::refresh_ohpm_modules();
    kit::load();
}

fn module_picker() -> impl IntoElement {
    let items = store::ohpm_modules()
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            menu_action(SharedString::from(m.module_name), move || {
                store::ohpm_select_module(i)
            })
            .into_element()
        })
        .collect();
    top_menu(
        || {
            SharedString::from(format!(
                "{} ▾",
                store::ohpm_active_module()
                    .map(|m| m.module_name)
                    .unwrap_or_else(|| nsh_core::t!("panels.ohpm_no_modules"))
            ))
        },
        items,
    )
}

fn details(
    item: &PartnerSdk,
    tab: Signal<usize>,
    focus: Signal<TabListState>,
    installed: bool,
) -> AnyElement {
    let tabs = [
        "kit.details",
        "kit.privacy",
        "kit.compatibility",
        "kit.guide",
        "kit.api_doc",
        "kit.versions",
    ];
    let mut strip = tab_list(move || focus.get(), move |state| focus.set(state));
    for (i, label) in tabs.into_iter().enumerate() {
        strip = strip.tab(tr(label), move || tab.get() == i, move || tab.set(i));
    }
    let strip = strip
        .into_element()
        .test_id("partner-detail-tabs")
        .w_full()
        .flex_wrap()
        .gap_1();
    let copy = item.clone();
    let content_item = item.clone();
    let content = dynamic(move || {
        let content = match tab.get() {
            1 => content_item.permissions.join("\n"),
            2 => content_item.compatibility.clone(),
            3 => content_item.guide.clone(),
            4 => content_item.api.clone(),
            5 => format!("{} · {}", content_item.package, content_item.version),
            _ => content_item.description.clone(),
        };
        vec![
            text(SharedString::from(if content.is_empty() {
                nsh_core::t!("kit.no_data")
            } else {
                content
            }))
            .text_size(px(13.))
            .into_element(),
        ]
    });
    view()
        .w_full()
        .min_w(px(0.))
        .p_4()
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(title(SharedString::from(item.name.clone())))
                .child(view().flex_1())
                .child(
                    primary_button(
                        tr(if installed {
                            "kit.added"
                        } else {
                            "kit.add_project"
                        }),
                        move || {
                            let root = store::current_project_root();
                            let manifest = store::ohpm_active_module().map(|m| m.oh_package_path);
                            store::add_partner_to(&copy, root, manifest);
                        },
                    )
                    .disabled(move || {
                        installed
                            || store::build_busy()
                            || store::ohpm_busy()
                            || store::ohpm_active_module().is_none()
                    }),
                ),
        )
        .child(note(SharedString::from(format!(
            "{}  {} · {}",
            item.package, item.version, item.publisher
        ))))
        .child(note(SharedString::from(
            item.registry
                .clone()
                .unwrap_or_else(|| "https://ohpm.openharmony.cn/ohpm/".into()),
        )))
        .child(strip)
        .child(content)
        .into_element()
}

pub(crate) fn body() -> impl IntoElement {
    let query = signal(String::new());
    let category = signal(String::new());
    let installed = signal(false);
    let selection = signal(String::new());
    let tab = signal(0usize);
    let top_focus = signal(TabListState::default());
    let detail_focus = signal(TabListState::default());
    kit::watch_catalog(move || {
        category.set(String::new());
        selection.set(String::new());
        tab.set(0);
        top_focus.set(TabListState::default());
        detail_focus.set(TabListState::default());
        store::refresh_ohpm_modules();
    });
    let catalog = computed(kit::catalog);
    let packages = computed(dependencies);
    let matches = computed(move || {
        let term = query.get().trim().to_lowercase();
        let category = category.get();
        let installed = installed.get();
        catalog.with(|data| {
            data.partners
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    (category.is_empty() || category == p.category)
                        && (!installed || packages.with(|deps| deps.contains(&p.package)))
                        && [&p.name, &p.package, &p.publisher, &p.description]
                            .iter()
                            .any(|v| v.to_lowercase().contains(&term))
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        })
    });
    let active = computed(move || {
        let selection = selection.get();
        catalog.with(|data| {
            matches.with(|items| {
                items
                    .iter()
                    .copied()
                    .find(|&index| data.partners[index].package == selection)
                    .or_else(|| items.first().copied())
            })
        })
    });
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(Lucide::Package, tr("kit.partner"), None))
        .child(
            view()
                .w_full()
                .p_2()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    tab_list(move || top_focus.get(), move |state| top_focus.set(state))
                        .tab(
                            tr("kit.partner"),
                            move || !installed.get(),
                            move || installed.set(false),
                        )
                        .tab(
                            tr("kit.added"),
                            move || installed.get(),
                            move || installed.set(true),
                        )
                        .into_element()
                        .test_id("partner-tabs"),
                )
                .child(view().flex_1())
                .child(dynamic(|| vec![module_picker().into_element()]))
                .child(
                    icon_button(Lucide::RefreshCw, tr("kit.refresh"), || false, refresh)
                        .test_id("partner-refresh"),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .child(
                    view()
                        .w(relative(0.21))
                        .h_full()
                        .flex_col()
                        .p_2()
                        .gap_2()
                        .child(
                            text_field()
                                .w_full()
                                .placeholder(tr_string("kit.search"))
                                .test_id("partner-search")
                                .value(move || query.get())
                                .on_change(move |s: &str| query.set(s.into())),
                        )
                        .child(scroll().w_full().flex_1().min_h(px(0.)).child(dynamic(
                            move || {
                                let cats = catalog
                                    .get()
                                    .partners
                                    .iter()
                                    .map(|p| p.category.clone())
                                    .collect::<BTreeSet<_>>();
                                let mut rows = view().flex_col().w_full().child(row(
                                    nsh_core::t!("kit.all"),
                                    Lucide::Folder,
                                    category.get().is_empty(),
                                    move || category.set(String::new()),
                                ));
                                for name in cats {
                                    rows = rows.child(row(
                                        name.clone(),
                                        Lucide::ChevronRight,
                                        category.get() == name,
                                        move || category.set(name.clone()),
                                    ));
                                }
                                vec![rows.into_element()]
                            },
                        ))),
                )
                // Keep both scroll views mounted. Detail tabs never rebuild the
                // list, and selection only changes the highlight of each row.
                .child(
                    scroll()
                        .test_id("partner-list")
                        .w(relative(0.285))
                        .h_full()
                        .child(dynamic(move || {
                            let data = catalog.get();
                            let mut rows = view().w_full().flex_col();
                            for index in matches.get() {
                                let p = &data.partners[index];
                                let name = p.package.clone();
                                let selected = move || active.get() == Some(index);
                                rows = rows.child(
                                    button()
                                        .test_id(&format!("partner-item-{index}"))
                                        .w_full()
                                        .flex_col()
                                        .gap_1()
                                        .p_3()
                                        .selected(selected)
                                        .bg(move || {
                                            if selected() {
                                                theme().sidebar_primary
                                            } else {
                                                theme().card
                                            }
                                        })
                                        .hover(|s| s.bg(|| theme().accent))
                                        .on_press(move || {
                                            if !selected() {
                                                selection.set(name.clone());
                                                tab.set(0);
                                            }
                                        })
                                        .child(title(SharedString::from(p.name.clone())))
                                        .child(note(SharedString::from(format!(
                                            "{} · {}",
                                            p.version, p.publisher
                                        ))))
                                        .child(
                                            text(SharedString::from(p.description.clone()))
                                                .text_size(px(12.))
                                                .truncate(),
                                        ),
                                );
                            }
                            vec![rows.into_element()]
                        })),
                )
                .child(
                    scroll()
                        .test_id("partner-details")
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .child(dynamic(move || {
                            let data = catalog.get();
                            if let Some(item) = active.get().and_then(|i| data.partners.get(i)) {
                                return vec![details(
                                    item,
                                    tab,
                                    detail_focus,
                                    packages.with(|deps| deps.contains(&item.package)),
                                )];
                            }
                            let msg = kit::catalog_notice().unwrap_or_else(|| {
                                nsh_core::t!(if kit::loading() {
                                    "kit.loading"
                                } else if data.partners.is_empty() {
                                    "kit.index"
                                } else {
                                    "kit.no_match"
                                })
                            });
                            vec![
                                view()
                                    .p_4()
                                    .child(note(SharedString::from(msg)))
                                    .into_element(),
                            ]
                        })),
                ),
        )
}
