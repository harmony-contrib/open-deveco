//! Local HarmonyOS SDK knowledge index controls.
use super::*;
use crate::store::ai::knowledge;

pub(super) fn panel() -> impl IntoElement {
    let status = computed(|| {
        let state = knowledge::snapshot();
        if state.busy {
            tr("ai.knowledge_updating")()
        } else if !state.error.is_empty() {
            SharedString::from(state.error.clone())
        } else if state.ready {
            SharedString::from(format!(
                "{} · {}",
                nsh_core::t!("ai.knowledge_ready"),
                state.entries.len()
            ))
        } else {
            tr("ai.knowledge_hint")()
        }
    });
    let entries = computed(|| knowledge::snapshot().entries);
    col()
        .p_3()
        .gap_2()
        .child(label(tr("ai.knowledge")))
        .child(muted(tr("ai.knowledge_notice")))
        .child(
            row()
                .child(
                    primary_button(tr("ai.knowledge_update"), knowledge::refresh)
                        .test_id("knowledge-update")
                        .disabled(|| knowledge::snapshot().busy),
                )
                .child(
                    text(status)
                        .test_id("knowledge-status")
                        .text_size(px(12.))
                        .text_color(|| {
                            if knowledge::snapshot().error.is_empty() {
                                theme().muted_foreground
                            } else {
                                theme().destructive
                            }
                        }),
                ),
        )
        .child(scroll().w_full().max_h(px(360.)).child(dynamic(move || {
            let items = entries.get();
            let mut list = col().gap_1();
            for entry in items.into_iter().take(60) {
                list = list.child(
                    col()
                        .gap_0p5()
                        .rounded(px(4.))
                        .bg(|| theme().card)
                        .p_1p5()
                        .child(
                            text(SharedString::from(format!(
                                "{} · {}",
                                entry.module, entry.name
                            )))
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                        )
                        .child(
                            text(SharedString::from(entry.signature))
                                .text_size(px(11.))
                                .truncate()
                                .text_color(|| theme().muted_foreground),
                        ),
                );
            }
            list.into_element()
        })))
}
