//! Native EditorBlock views scroll, wrap and virtualize with the source.
use super::*;
use crate::editor::CodeViewTypography;
use crate::{
    controls::{
        hint_tooltip, icon_button, lucide_icon, primary_button, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::GroupId,
};
use nsh_base::{editor::EditorBlock, theme};

const PROMPT_LIMIT: u32 = 8000;

pub(crate) fn blocks(
    split: impl Into<GroupId>,
    source: Memo<SharedString>,
    path: Memo<Option<PathBuf>>,
) -> Vec<EditorBlock> {
    let split = split.into();
    session().with(|s| {
        let Some(snapshot) = s.snapshot.as_ref() else {
            return Vec::new();
        };
        if snapshot.split() != split || path.get().as_ref() != Some(&snapshot.path) {
            return Vec::new();
        }
        let current = store::format::display(source.get());
        if s.hunks.is_empty() {
            let line = if current == snapshot.original {
                snapshot.anchor_line
            } else {
                let offset = Alignment::new(&snapshot.original, &current)
                    .locate(&s.target)
                    .map_or(s.target.start.min(current.len()), |r| r.start);
                Document::new(&current)
                    .position(current.floor_char_boundary(offset))
                    .line
            };
            return vec![EditorBlock::above(
                format!("ai:{}:prompt", s.id),
                line,
                px(76.),
            )];
        }
        let alignment = Alignment::new(&snapshot.original, &current);
        let doc = Document::new(&current);
        let located: Vec<_> = s
            .hunks
            .iter()
            .map(|hunk| alignment.locate(&hunk.range))
            .collect();
        let conflicting: Vec<usize> = located
            .iter()
            .enumerate()
            .filter_map(|(i, range)| range.is_none().then_some(i))
            .collect();
        let conflict_mask = conflicting
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let any_conflict = !conflicting.is_empty();
        let hunk_count = s.hunks.len();
        s.hunks
            .iter()
            .enumerate()
            .map(|(index, hunk)| {
                let located_range = located[index].as_ref();
                let byte = located_range.map_or(hunk.range.start.min(current.len()), |r| r.start);
                let line = doc.position(current.floor_char_boundary(byte)).line;
                let affected = snapshot.original[hunk.range.clone()].lines().count()
                    + hunk.text.lines().count();
                let parts = parts_of(&snapshot.original, hunk).len().max(1);
                let further = if index == 0 { 34. } else { 0. };
                let conflict = located_range.is_none();
                let has_error = !s.error.is_empty() && s.error_hunk.is_none_or(|err| err == index);
                let status = if !conflict && !has_error && any_conflict && hunk_count > 1 {
                    32.
                } else if conflict || has_error {
                    20.
                } else {
                    0.
                };
                let height =
                    62. + affected.clamp(2, 8) as f32 * 20. + parts as f32 * 30. + further + status;
                let selected = s.selected == index;
                EditorBlock::above(
                    format!("ai:{}:{index}:{conflict}:{selected}:{conflict_mask}", s.id),
                    line,
                    px(height.min(520.)),
                )
            })
            .collect()
    })
}

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
}

fn frame() -> View {
    view()
        .size_full()
        .min_w(px(0.))
        .flex_col()
        .rounded(px(5.))
        .border_1()
        .border_color(|| theme().ring)
        .bg(|| theme().popover)
        .px_2()
        .py_1()
        .gap_1()
}

fn prompt(id: u64) -> View {
    let field = element_ref();
    let focused = signal(false);
    let group = element_ref();
    group.on_focus_in(move || focused.set(true));
    group.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            crate::bind_main_shortcut("escape", move || close(id));
        }
    });
    nsh_core::element::after_render(move || field.focus());
    let pending = computed(|| session().with(|s| s.pending.is_some()));
    frame()
        .element_ref(&group)
        .test_id("ai-inline")
        .child(
            row()
                .child(lucide_icon(Lucide::Sparkles, 16., || color(theme().ring)))
                .child(
                    text_field()
                        .element_ref(&field)
                        .test_id("ai-instruction")
                        .label(tr("editing.inline_ai"))
                        .placeholder(tr_string("ai.inline_hint"))
                        .max_length(PROMPT_LIMIT)
                        .min_w(px(0.))
                        .flex_1()
                        .readonly(move || pending.get())
                        .value(|| session().with(|s| s.prompt.clone()))
                        .on_change(move |value: &str| {
                            session().update(|s| {
                                if s.id == id && s.pending.is_none() {
                                    s.prompt = value.to_owned();
                                    s.clear_error();
                                }
                            })
                        })
                        .on_submit(move |_: &str| submit(id)),
                )
                .child(
                    text(|| {
                        session().with(|s| format!("{}/{PROMPT_LIMIT}", s.prompt.chars().count()))
                    })
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(when(
                    move || !pending.get(),
                    move || {
                        primary_button(tr("ai.submit"), move || submit(id))
                            .test_id("ai-submit")
                            .disabled(|| session().with(|s| s.prompt.trim().is_empty()))
                    },
                ))
                .child(when(
                    move || pending.get(),
                    move || {
                        icon_button(
                            Lucide::Square,
                            tr("ai.stop"),
                            || false,
                            move || {
                                session().update(|s| {
                                    if s.id == id {
                                        s.pending = None;
                                    }
                                });
                                field.focus();
                            },
                        )
                        .test_id("ai-stop")
                    },
                ))
                .child(
                    icon_button(
                        Lucide::X,
                        tr("ai.close_inline"),
                        || false,
                        move || close(id),
                    )
                    .test_id("ai-close"),
                ),
        )
        .child(
            text(|| {
                session().with(|s| {
                    if s.error.is_empty() {
                        tr("ai.inline_notice")()
                    } else {
                        SharedString::from(s.error.clone())
                    }
                })
            })
            .w_full()
            .text_size(px(11.))
            .text_color(|| {
                if session().with(|s| s.error.is_empty()) {
                    theme().muted_foreground
                } else {
                    theme().destructive
                }
            }),
        )
}

fn further_row(id: u64, index: usize, conflict: bool) -> View {
    let field = element_ref();
    let pending = computed(|| session().with(|s| s.pending.is_some()));
    let group = element_ref();
    let focused = signal(false);
    group.on_focus_in(move || focused.set(true));
    group.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            crate::bind_main_shortcut("escape", move || close(id));
        }
    });
    row()
        .element_ref(&group)
        .child(
            text_field()
                .element_ref(&field)
                .test_id("ai-further-input")
                .min_w(px(0.))
                .flex_1()
                .placeholder(tr_string("ai.further_edit_hint"))
                .value(|| session().with(|s| s.further.clone()))
                .readonly(move || pending.get())
                .on_change(move |value: &str| {
                    session().update(|s| {
                        if s.id == id && s.pending.is_none() {
                            s.further = value.to_owned();
                            s.clear_error();
                        }
                    })
                })
                .on_submit(move |_: &str| further_submit(id)),
        )
        .child(
            primary_button(tr("ai.further_edit"), move || further_submit(id))
                .test_id(&format!("ai-further-{index}"))
                .disabled(move || {
                    conflict || pending.get() || session().with(|s| s.further.trim().is_empty())
                }),
        )
        .child(when(
            move || pending.get(),
            move || {
                icon_button(
                    Lucide::Square,
                    tr("ai.stop"),
                    || false,
                    move || {
                        session().update(|s| {
                            if s.id == id {
                                s.pending = None;
                            }
                        });
                        field.focus();
                    },
                )
                .test_id("ai-further-stop")
            },
        ))
}

struct ReviewState {
    index: usize,
    conflict: bool,
    selected: bool,
    conflicting: Vec<usize>,
}

fn conflict_hunks_label(conflicting: &[usize]) -> String {
    conflicting
        .iter()
        .map(|i| format!("#{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ")
}

fn review(id: u64, state: ReviewState) -> AnyElement {
    let ReviewState {
        index,
        conflict,
        selected,
        conflicting,
    } = state;
    let Some((old, new, count, split, original, hunks, pending)) = session().with_untracked(|s| {
        let snapshot = s.snapshot.as_ref()?;
        let change = s.hunks.get(index)?;
        let old = SharedString::from(snapshot.original[change.range.clone()].to_owned());
        Some((
            old,
            change.text.clone(),
            s.hunks.len(),
            snapshot.split(),
            snapshot.original.clone(),
            s.hunks.clone(),
            s.pending.is_some(),
        ))
    }) else {
        return view().into_element();
    };
    let parts = hunks
        .get(index)
        .map(|hunk| parts_of(&original, hunk))
        .unwrap_or_default();
    let any_conflict = !conflicting.is_empty();
    let conflict_hint = any_conflict.then(|| {
        let hunks_text = conflict_hunks_label(&conflicting);
        nsh_core::t!("ai.accept_all_conflict_hint", hunks = hunks_text.as_str())
    });
    let buttons = row()
        .child(text(format!("{} / {count}", index + 1)).text_size(px(11.)))
        .child(
            primary_button(tr("ai.accept"), move || decide(id, Some(index), true))
                .test_id(&format!("ai-accept-{index}"))
                .disabled(conflict || pending),
        )
        .child(
            secondary_button(tr("ai.reject"), move || decide(id, Some(index), false))
                .test_id(&format!("ai-reject-{index}"))
                .disabled(pending),
        )
        .child(view().flex_1())
        .when(count > 1, |row| {
            let mut accept_all =
                secondary_button(tr("ai.accept_all"), move || decide(id, None, true))
                    .test_id(&format!("ai-accept-all-{index}"))
                    .disabled(any_conflict || pending);
            if let Some(hint) = conflict_hint.clone() {
                accept_all = accept_all.tooltip(hint_tooltip(SharedString::from(hint)));
            }
            row.child(accept_all).child(
                secondary_button(tr("ai.reject_all"), move || decide(id, None, false))
                    .test_id(&format!("ai-reject-all-{index}"))
                    .disabled(pending),
            )
        })
        .child(when(
            move || session().with(|s| s.pending.is_some()),
            move || {
                icon_button(
                    Lucide::Square,
                    tr("ai.stop"),
                    || false,
                    move || {
                        session().update(|s| {
                            if s.id == id {
                                s.pending = None;
                            }
                        })
                    },
                )
                .test_id("ai-review-stop")
            },
        ));
    let mut frame = frame()
        .test_id(&format!("ai-review-{index}"))
        .style_when(selected, |s| s.border_color(|| theme().primary))
        .child(
            scroll()
                .horizontal()
                .w_full()
                .h(px(29.))
                .flex_shrink_0()
                .child(buttons),
        );
    if parts.len() > 1 {
        let mut list = view().flex_col().w_full().min_w(px(0.));
        for (part_index, part) in parts.iter().enumerate() {
            let old_line = original
                .get(part.old.clone())
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            let new_line = part
                .text
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned();
            let preview: SharedString =
                format!("{}: {old_line} -> {new_line}", part_index + 1).into();
            list = list.child(
                row()
                    .child(
                        text(preview)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(tr("ai.accept_part"), move || {
                            decide_part(id, index, part_index, true)
                        })
                        .test_id(&format!("ai-accept-part-{index}-{part_index}"))
                        .disabled(conflict || pending),
                    )
                    .child(
                        secondary_button(tr("ai.refuse_part"), move || {
                            decide_part(id, index, part_index, false)
                        })
                        .test_id(&format!("ai-refuse-part-{index}-{part_index}"))
                        .disabled(pending),
                    ),
            );
        }
        frame = frame.child(scroll().w_full().max_h(px(92.)).child(list));
    } else if let Some(part) = parts.first() {
        frame = frame.child(
            row()
                .test_id(&format!("ai-part-row-{index}"))
                .child(
                    text(SharedString::from(
                        part.text.lines().next().unwrap_or_default().to_owned(),
                    ))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(
                    secondary_button(tr("ai.accept_part"), move || {
                        decide_part(id, index, 0, true)
                    })
                    .test_id(&format!("ai-accept-part-{index}-0"))
                    .disabled(conflict || pending),
                )
                .child(
                    secondary_button(tr("ai.refuse_part"), move || {
                        decide_part(id, index, 0, false)
                    })
                    .test_id(&format!("ai-refuse-part-{index}-0"))
                    .disabled(pending),
                ),
        );
    }
    if index == 0 {
        frame = frame.child(further_row(id, index, conflict));
    }
    let show_error = move || {
        conflict
            || session().with(|s| {
                !s.error.is_empty() && s.error_hunk.is_none_or(|err_idx| err_idx == index)
            })
    };
    frame = frame.child(when(show_error, move || {
        text(move || {
            if conflict {
                tr("ai.stale")()
            } else {
                session().with(|s| SharedString::from(s.error.clone()))
            }
        })
        .text_color(|| theme().destructive)
        .text_size(px(11.))
        .truncate()
    }));
    if let (Some(hint), Some(&first_conflict)) = (conflict_hint, conflicting.first())
        && !conflict
        && count > 1
    {
        frame = frame.child(when(
            move || !show_error(),
            move || {
                row()
                    .test_id(&format!("ai-conflict-hint-{index}"))
                    .child(
                        text(SharedString::from(hint.clone()))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(tr("ai.locate_conflict"), move || {
                            focus_hunk(id, first_conflict)
                        })
                        .test_id(&format!("ai-locate-conflict-{index}")),
                    )
            },
        ));
    }
    frame
        .child(
            nsh_base::diff_view()
                .classes(crate::theme::diff_classes())
                .layout(nsh_base::DiffLayout::Unified)
                .line_numbers(false)
                .fixed_code_typography(12., 20.)
                .language(Some(store::pane_language(split)))
                .old_value(Some(old))
                .new_value(Some(new))
                .w_full()
                .min_w(px(0.))
                .flex_1()
                .min_h(px(0.)),
        )
        .into_element()
}

pub(crate) fn render(block: &EditorBlock) -> AnyElement {
    let id = session().with_untracked(|s| s.id);
    let Some(key) = block.id.strip_prefix(&format!("ai:{id}:")) else {
        return view().into_element();
    };
    if key == "prompt" {
        return prompt(id).into_element();
    }
    let mut parts = key.rsplitn(4, ':');
    let Some(mask) = parts.next() else {
        return view().into_element();
    };
    let Some(selected) = parts.next() else {
        return view().into_element();
    };
    let Some(conflict) = parts.next() else {
        return view().into_element();
    };
    let Some(index) = parts.next() else {
        return view().into_element();
    };
    if let Ok(index) = index.parse() {
        let conflicting = mask
            .split(',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        return review(
            id,
            ReviewState {
                index,
                conflict: conflict == "true",
                selected: selected == "true",
                conflicting,
            },
        );
    }
    view().into_element()
}
