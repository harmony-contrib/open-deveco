use super::*;
use crate::controls::{option_checkbox, text_field};
use crate::i18n::tr_string;

fn field(key: &'static str, id: &'static str, field: Signal<String>) -> impl IntoElement {
    view()
        .flex_col()
        .w_full()
        .gap_1()
        .child(note(tr(key)))
        .child(
            text_field()
                .test_id(id)
                .w_full()
                .placeholder(tr_string(key))
                .value(move || field.get())
                .on_change(move |s: &str| field.set(s.to_owned())),
        )
}

pub(super) fn editor(page: Signal<Page>) -> impl IntoElement {
    let id = signal(String::new());
    let url = signal(String::new());
    let key = signal(String::new());
    let trust = signal(false);
    let empty = move || {
        [&id, &url, &key]
            .iter()
            .any(|field| field.with(|text| text.trim().is_empty()))
    };
    let list = dynamic(move || {
        let sources = settings().sources;
        if sources.is_empty() {
            return vec![note(tr("marketplace.empty")).into_element()];
        }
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
            .collect()
    });
    scroll().flex_1().w_full().min_h(px(0.)).child(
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
            .child(option_checkbox(
                "marketplace.auto",
                || settings().automatic,
                |flag| {
                    let mut s = settings();
                    s.automatic = flag;
                    configure(s)
                },
            ))
            .child(option_checkbox(
                "marketplace.offline",
                || settings().offline,
                |flag| {
                    let mut s = settings();
                    s.offline = flag;
                    configure(s)
                },
            ))
            .child(list)
            .child(field("marketplace.id", "market-repo-id", id))
            .child(field("marketplace.url", "market-repo-url", url))
            .child(field("marketplace.key", "market-repo-key", key))
            .child(option_checkbox(
                "marketplace.trust",
                move || trust.get(),
                move |v| trust.set(v),
            ))
            .child(
                view().flex_row().child(
                    primary_button(tr("marketplace.add"), move || {
                        let mut options = settings();
                        options.sources.push(MarketplaceSource {
                            id: id.get().trim().into(),
                            index_url: url.get().trim().into(),
                            public_key: key.get().trim().to_lowercase(),
                        });
                        configure(options);
                        trust.set(false);
                    })
                    .disabled(move || busy() || empty() || !trust.get()),
                ),
            ),
    )
}
