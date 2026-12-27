use super::*;
use crate::controls::{state_checkbox, text_field};

fn field(
    key: &'static str,
    id: &'static str,
    example: &'static str,
    field: Signal<String>,
    trust: Signal<bool>,
) -> impl IntoElement {
    view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(note(tr(key)))
        .child(
            text_field()
                .test_id(id)
                .label(tr(key))
                .disabled(busy)
                .w_full()
                .placeholder(example)
                .value(move || field.get())
                .on_change(move |s: &str| {
                    trust.set(false);
                    field.set(s.to_owned());
                }),
        )
}

pub(super) fn add_form() -> impl IntoElement {
    let id = signal(String::new());
    let url = signal(String::new());
    let key = signal(String::new());
    let trust = signal(false);
    let source = move || MarketplaceSource {
        id: id.with(|s| s.trim().to_owned()),
        index_url: url.with(|s| s.trim().to_owned()),
        public_key: key.with(|s| s.trim().to_ascii_lowercase()),
    };
    let error = computed(move || {
        let _ = (busy(), catalog());
        service().validate_marketplace_source(&source()).err()
    });
    let prompt = computed(move || {
        use MarketplaceSourceError::*;
        let message = match error.get()? {
            InvalidId if id.with(String::is_empty) => return None,
            InvalidUrl if url.with(String::is_empty) => return None,
            InvalidKey if key.with(String::is_empty) => return None,
            InvalidId => "market_setup.invalid_id",
            DuplicateId => "market_setup.duplicate",
            InvalidUrl => "market_setup.invalid_url",
            InvalidKey => "market_setup.invalid_key",
            Full => "market_setup.full",
            Pinned => "market_setup.pinned",
            Unavailable => "market_setup.unavailable",
        };
        Some(message)
    });
    let invalid = move || busy() || error.get().is_some();
    let submitted = signal(None::<MarketplaceSource>);
    effect(move || {
        if let Some(saved) = submitted.get()
            && !busy()
        {
            submitted.set(None);
            if source() == saved && settings().sources.contains(&saved) {
                id.set(String::new());
                url.set(String::new());
                key.set(String::new());
            }
        }
    });

    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .child(note(tr("market_setup.verify")))
        .child(field(
            "marketplace.id",
            "market-repo-id",
            "team.plugins",
            id,
            trust,
        ))
        .child(field(
            "marketplace.url",
            "market-repo-url",
            "https://plugins.example.org/index.json",
            url,
            trust,
        ))
        .child(field(
            "marketplace.key",
            "market-repo-key",
            "Ed25519",
            key,
            trust,
        ))
        .child(dynamic(move || {
            prompt
                .get()
                .map(|key| {
                    text(tr(key))
                        .text_size(px(12.5))
                        .text_color(|| theme().destructive)
                        .into_element()
                })
                .into_iter()
                .collect::<Vec<_>>()
        }))
        .child(state_checkbox(
            tr("marketplace.trust"),
            move || {
                if trust.get() {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }
            },
            invalid,
            move |v| trust.set(v),
        ))
        .child(
            view().flex_row().child(
                primary_button(tr("marketplace.add"), move || {
                    let source = source();
                    let mut options = settings();
                    options.sources.push(source.clone());
                    trust.set(false);
                    configure(options);
                    submitted.set(Some(source));
                })
                .test_id("market-repo-add")
                .disabled(move || invalid() || !trust.get()),
            ),
        )
}

pub(super) fn editor(page: Signal<Page>) -> AnyElement {
    let zed_list = dynamic(move || {
        let registries = settings().zed_registries;
        if registries.is_empty() {
            return vec![
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb_2()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(note(SharedString::from(ZED_OFFICIAL_REGISTRY_URL)))
                    .child(
                        secondary_button(tr("marketplace.connect_zed"), connect_official_zed)
                            .test_id("market-repo-connect-zed")
                            .disabled(busy),
                    )
                    .into_element(),
            ];
        }
        registries
            .into_iter()
            .map(move |reg| {
                let id = reg.id.clone();
                let enabled = reg.enabled;
                let badge_key = if enabled {
                    "marketplace.enabled_badge"
                } else {
                    "marketplace.disabled_badge"
                };
                let btn_key = if enabled {
                    "marketplace.disable_action"
                } else {
                    "marketplace.enable_action"
                };
                let test_id = format!("market-zed-toggle-{id}");
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_1()
                    .pb_2()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(heading(SharedString::from(reg.id.clone())))
                            .child(crate::controls::badge_pill(tr(badge_key), move || {
                                if enabled {
                                    crate::theme::success()
                                } else {
                                    theme().muted_foreground
                                }
                            }))
                            .child(view().flex_1())
                            .child(
                                secondary_button(tr(btn_key), move || {
                                    let mut options = settings();
                                    if let Some(entry) =
                                        options.zed_registries.iter_mut().find(|z| z.id == id)
                                    {
                                        entry.enabled = !enabled;
                                        configure(options);
                                    }
                                })
                                .test_id(&test_id)
                                .disabled(busy),
                            ),
                    )
                    .child(note(SharedString::from(reg.api_url)))
                    .into_element()
            })
            .collect::<Vec<_>>()
    });
    let list = dynamic(move || {
        let sources = settings().sources;
        sources
            .into_iter()
            .map(move |src| {
                let mut row = view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(heading(SharedString::from(src.id.clone())))
                    .child(view().flex_1());
                if src.id != "official" {
                    row = row.child(
                        secondary_button(tr("marketplace.remove"), move || {
                            let mut options = settings();
                            options.sources.retain(|s| s.id != src.id);
                            configure(options);
                        })
                        .disabled(busy),
                    );
                }
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_1()
                    .pb_2()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .child(row)
                    .child(note(SharedString::from(src.index_url)))
                    .child(note(SharedString::from(format!(
                        "Ed25519 · {}",
                        src.public_key
                    ))))
                    .into_element()
            })
            .collect::<Vec<_>>()
    });
    scroll()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_3()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(heading(tr("marketplace.repositories")))
                        .child(secondary_button(tr("plugins.done"), move || {
                            page.set(Page::Market)
                        })),
                )
                .child(state_checkbox(
                    tr("marketplace.auto"),
                    || {
                        if settings().automatic {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }
                    },
                    busy,
                    |flag| {
                        let mut s = settings();
                        s.automatic = flag;
                        configure(s)
                    },
                ))
                .child(state_checkbox(
                    tr("marketplace.offline"),
                    || {
                        if settings().offline {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }
                    },
                    busy,
                    |flag| {
                        let mut s = settings();
                        s.offline = flag;
                        configure(s)
                    },
                ))
                .child(heading(tr("marketplace.zed_registries")))
                .child(zed_list)
                .child(heading(tr("market_setup.source")))
                .child(list)
                .child(add_form()),
        )
        .into_element()
}
