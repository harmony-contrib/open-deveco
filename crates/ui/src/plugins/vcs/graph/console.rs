//! Project-local history. Opening or refreshing Console never runs Git.
use super::*;

#[derive(Clone, Default)]
struct Console {
    ticket: u64,
    events: Arc<Vec<vcs::ConsoleEntry>>,
    error: Option<String>,
}

pub(super) fn reset() {
    crate::projects::local::<Console>().update(|c| {
        *c = Console {
            ticket: c.ticket.wrapping_add(1),
            ..Default::default()
        }
    });
}

pub(super) fn refresh() {
    let Some(root) = store::git::selected() else {
        return;
    };
    let console = crate::projects::local::<Console>();
    let ticket = console.with_untracked(|c| c.ticket.wrapping_add(1));
    console.update(|c| c.ticket = ticket);
    read(root, Operation::Query(vcs::Query::Console), move |result| {
        if console.with_untracked(|c| c.ticket == ticket) {
            console.update(|c| match result {
                Ok(Response::Snapshot(vcs::Snapshot::Console(events))) => {
                    c.events = Arc::new(events);
                    c.error = None;
                }
                Err(message) => c.error = Some(message),
                _ => c.error = Some(nsh_core::t!("failures.git_expired")),
            });
        }
    });
}

pub(super) fn content() -> impl IntoElement {
    let page = signal(0usize);
    dynamic(move || {
        let data = crate::projects::local::<Console>().get();
        let count = data.events.len();
        let current = page.get().min(count.saturating_sub(1) / panel::PAGE);
        let end = count.saturating_sub(current * panel::PAGE);
        let mut list = view().w_full().flex_col().p_2().gap_1();
        if let Some(error) = data.error {
            list = list.child(text(error).text_color(|| theme().destructive));
        } else if count == 0 {
            list = list.child(text(tr("vcs.empty")).text_size(px(12.)));
        }
        for entry in &data.events[end.saturating_sub(panel::PAGE)..end] {
            let failed = entry.exit_code != Some(0);
            list = list.child(
                text(entry.command.clone())
                    .w_full()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || {
                        if failed {
                            theme().destructive
                        } else {
                            theme().ring
                        }
                    }),
            );
            for (error, output) in [(false, &entry.stdout), (true, &entry.stderr)] {
                if !output.is_empty() {
                    list = list.child(
                        text(output.trim_end().to_owned())
                            .w_full()
                            .text_size(px(12.))
                            .text_color(move || {
                                if error && failed {
                                    theme().destructive
                                } else {
                                    theme().foreground
                                }
                            }),
                    );
                }
            }
        }
        view()
            .size_full()
            .flex_col()
            .min_h(px(0.))
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .child(icon_button(
                        Lucide::RefreshCw,
                        tr("explorer.refresh"),
                        || false,
                        move || {
                            page.set(0);
                            refresh();
                        },
                    ))
                    .child(
                        secondary_button(tr("vcs.previous"), move || page.update(|p| *p += 1))
                            .disabled(move || end <= panel::PAGE),
                    )
                    .child(
                        secondary_button(tr("vcs.next"), move || {
                            page.update(|p| *p = p.saturating_sub(1))
                        })
                        .disabled(move || current == 0),
                    ),
            )
            .child(scroll().w_full().flex_1().min_h(px(0.)).child(list))
    })
}
