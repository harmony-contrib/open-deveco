use super::*;
use open_deveco_core::transfer::TransferChoice;

fn choose(index: usize, choice: TransferChoice) {
    draft().update(|d| {
        if !d.busy
            && let Some(slot) = d.choices.get_mut(index)
        {
            *slot = Some(choice);
        }
    });
}

pub(super) fn details() -> impl IntoElement {
    dynamic(|| {
        draft().with(|d| {
            let Some(plan) = &d.review else {
                return view().into_element();
            };
            let index = d.selected;
            let Some(conflict) = plan.conflicts.get(index) else {
                return file_list().into_element();
            };
            let root = &d.context.as_ref().unwrap().root;
            let path =
                |p: &std::path::Path| p.strip_prefix(root).unwrap_or(p).display().to_string();
            let menu = popup_menu()
                .trigger(
                    select_trigger()
                        .w_full()
                        .child(
                            text(format!("{}   {}", path(&conflict.file), conflict.key))
                                .flex_1()
                                .truncate(),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 14., || {
                            color(theme().muted_foreground)
                        })),
                )
                .children(plan.conflicts.iter().enumerate().map(|(i, c)| {
                    let mark = if d.choices[i].is_some() { "✓" } else { "•" };
                    menu_action(
                        format!("{mark}  {}   {}", path(&c.file), c.key),
                        move || draft().update(|d| d.selected = i),
                    )
                    .into_element()
                }));
            let resolved = match d.choices[index] {
                Some(TransferChoice::Incoming) => conflict.incoming.clone(),
                Some(TransferChoice::Current) => conflict.current.clone(),
                None => String::new(),
            };
            let parts = [
                ("vcs.ours", conflict.current.clone()),
                ("vcs.result", resolved),
                ("vcs.theirs", conflict.incoming.clone()),
            ];
            view()
                .flex_col()
                .gap_2()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(title("transfer.conflicts"))
                .child(menu)
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .w_full()
                        .border_1()
                        .border_color(|| theme().border)
                        .min_h(px(0.))
                        .children(
                            parts
                                .into_iter()
                                .enumerate()
                                .map(move |(id, (key, value))| {
                                    let value = SharedString::from(value);
                                    crate::controls::merge::column(
                                        id,
                                        tr_string(key)(),
                                        move || {
                                            choose(
                                                index,
                                                if id == 0 {
                                                    TransferChoice::Current
                                                } else {
                                                    TransferChoice::Incoming
                                                },
                                            )
                                        },
                                        || draft().with(|d| d.busy),
                                    )
                                    .child(
                                        nsh_base::editor()
                                            .w_full()
                                            .flex_1()
                                            .min_h(px(0.))
                                            .read_only(true)
                                            .language(Some(SharedString::from("json")))
                                            .line_numbers(true)
                                            .folding(false)
                                            .font_size(px(12.5))
                                            .line_height(px(20.))
                                            .value(move || Some(value.clone())),
                                    )
                                    .into_element()
                                }),
                        ),
                )
                .into_element()
        })
    })
}
