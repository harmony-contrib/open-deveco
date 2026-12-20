use super::*;
use ai::agent::decide;

pub(super) fn calls(index: usize) -> impl IntoElement {
    let cards = computed(move || {
        chat().with(|s| {
            s.turns
                .get(index)
                .map(|t| t.calls.clone())
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        cards
            .get()
            .into_iter()
            .map(|item| {
                row()
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .bg(|| theme().muted)
                    .child(lucide_icon(Lucide::Wrench, 13., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(item.name)
                            .text_size(px(12.))
                            .text_color(|| theme().foreground)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate(),
                    )
                    .child(muted(tr(item.status)))
                    .into_element()
            })
            .collect::<Vec<_>>()
    })
}

pub(super) fn consent() -> impl IntoElement {
    let pending = computed(|| chat().with(|s| s.consent.as_ref().map(|item| item.id)));
    dynamic(move || {
        let Some(id) = pending.get() else {
            return vec![];
        };
        let Some(item) = chat().with_untracked(|s| s.consent.clone()) else {
            return vec![];
        };
        vec![
            col()
                .test_id("agent-consent")
                .p_2()
                .gap_1()
                .rounded(px(6.))
                .bg(|| theme().background)
                .border_1()
                .border_color(|| theme().ring)
                .child(
                    text(tr("agent.confirm"))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(item.name))
                .child(
                    scroll().w_full().max_h(px(142.)).child(
                        text(item.details)
                            .text_size(px(12.))
                            .text_color(|| theme().foreground)
                            .w_full(),
                    ),
                )
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .child(
                            secondary_button(tr("mcp.deny"), move || decide(id, false))
                                .test_id("agent-deny"),
                        )
                        .child(
                            primary_button(tr("mcp.allow"), move || decide(id, true))
                                .test_id("agent-allow"),
                        ),
                )
                .into_element(),
        ]
    })
}
