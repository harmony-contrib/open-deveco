use super::*;
use crate::controls::{
    icon_menu, icon_menu_check_action, icon_menu_radio_action, modal_layer, rows::Rows,
};
use crate::editor::CodeViewTypography;
use nsh_core::element::list;

pub(super) fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
}

fn caption(entry: &Revision) -> String {
    if let Some(label) = &entry.label {
        match label.as_str() {
            "Before save" => nsh_core::t!("history_tools.before_save"),
            "Before rolling back local history" | "Before restoring local history" => {
                nsh_core::t!("history_tools.before_revert")
            }
            _ => label.clone(),
        }
    } else if entry.deletion {
        nsh_core::t!("history_tools.deleted")
    } else {
        entry.path.clone()
    }
}

fn parent_name(path: &str) -> String {
    path.rsplit_once('/').map_or("", |pair| pair.0).to_owned()
}

fn change_tools(h: History) -> impl IntoElement {
    let toggle = move || h.group.update(|value| *value = !*value);
    row()
        .px_1()
        .gap_1()
        .h(px(30.))
        .child(
            text(tr("history_tools.changes"))
                .text_size(px(12.))
                .flex_1()
                .truncate(),
        )
        .child(
            icon_menu(Lucide::Folder, "history_tools.group", 24.).child(icon_menu_check_action(
                move || h.group.get(),
                tr("history_tools.directory"),
                toggle,
            )),
        )
        .child(
            icon_button(
                Lucide::ChevronsUpDown,
                tr("explorer.expand_all"),
                || false,
                move || h.collapsed.set(BTreeSet::new()),
            )
            .test_id("history-expand")
            .disabled(move || !h.group.get()),
        )
        .child(
            icon_button(
                Lucide::ChevronsDownUp,
                tr("explorer.collapse_all"),
                || false,
                move || {
                    h.collapsed.set(h.rows.with_untracked(|rows| {
                        rows.iter().map(|r| parent_name(&r.path)).collect()
                    }));
                },
            )
            .test_id("history-collapse")
            .disabled(move || !h.group.get()),
        )
}

// Group by operation, not timestamp. A single directory deletion can include
// tens of thousands of entries; only visible rows mount buttons.
fn revisions(h: History, changes: bool) -> impl IntoElement {
    let indexes = computed(move || {
        h.rows.with(|rows| {
            let mut groups = BTreeMap::<String, Vec<usize>>::new();
            let mut visible = Vec::new();
            if changes {
                let selected = h.selected.get();
                let group = rows
                    .iter()
                    .find(|r| Some(r.id) == selected)
                    .map(|r| r.change_id);
                for (index, row) in rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| Some(r.change_id) == group)
                {
                    if h.group.get() {
                        groups
                            .entry(parent_name(&row.path))
                            .or_default()
                            .push(index);
                    } else {
                        visible.push((index, None));
                    }
                }
                for (path, children) in groups {
                    let folded = h.collapsed.with(|set| set.contains(&path));
                    visible.push((children[0], Some((path, children.len(), folded))));
                    if !folded {
                        visible.extend(children.into_iter().map(|index| (index, None)));
                    }
                }
            } else {
                let mut last = None;
                visible.extend(rows.iter().enumerate().filter_map(|(index, r)| {
                    (last.replace(r.change_id) != Some(r.change_id)).then_some((index, None))
                }));
            }
            visible
        })
    });
    let focus = Rows::new();
    let current_group = computed(move || {
        let selected = h.selected.get();
        h.rows.with(|rows| {
            rows.iter()
                .find(|r| Some(r.id) == selected)
                .map(|r| r.change_id)
        })
    });
    list(
        move || indexes.with(Vec::len),
        move |position| {
            let entry = computed(move || {
                let (index, group) =
                    indexes.with(|indexes| indexes.get(position.index()).cloned())?;
                h.rows
                    .with(|rows| rows.get(index).cloned().map(|r| (r, group)))
            });
            dynamic(move || {
                entry.get().map(|(r, header)| {
                    if let Some((directory, count, folded)) = header {
                        let name = if directory.is_empty() {
                            h.target.with(|t| {
                                t.root
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned()
                            })
                        } else {
                            directory.clone()
                        };
                        return focus
                            .group(position.index(), !folded, move || {
                                h.collapsed.update(|set| {
                                    if !set.remove(&directory) {
                                        set.insert(directory.clone());
                                    }
                                })
                            })
                            .w_full()
                            .h(px(30.))
                            .px_1()
                            .flex_row()
                            .justify_start()
                            .items_center()
                            .child(lucide_icon(
                                if folded {
                                    Lucide::ChevronRight
                                } else {
                                    Lucide::ChevronDown
                                },
                                13.,
                                || color(theme().muted_foreground),
                            ))
                            .child(
                                text(SharedString::from(name))
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.)),
                            )
                            .child(text(count.to_string()).text_size(px(11.)))
                            .into_element();
                    }
                    let id = r.id;
                    let group = r.change_id;
                    let active = move || {
                        if changes {
                            h.selected.get() == Some(id)
                        } else {
                            current_group.get() == Some(group)
                        }
                    };
                    let title = if changes && h.group.get() {
                        r.path.rsplit('/').next().unwrap_or(&r.path).to_owned()
                    } else if changes {
                        r.path.clone()
                    } else {
                        caption(&r)
                    };
                    let sub = if changes {
                        match r.kind {
                            Kind::Directory => nsh_core::t!("history_tools.directory"),
                            _ => format_byte_size(r.byte_len),
                        }
                    } else {
                        format_timestamp_ms(r.timestamp_ms)
                    };
                    let anchor = element_ref();
                    anchor.on_focus_in(move || {
                        if h.dialog.get_untracked() == Dialog::Browse && !active() {
                            h.select(id);
                        }
                    });
                    let key = if changes { "change" } else { "revision" };
                    let icon = if changes {
                        if r.kind == Kind::Directory {
                            Lucide::Folder
                        } else {
                            Lucide::FileCode
                        }
                    } else if r.label.is_some() {
                        Lucide::Tag
                    } else if r.deletion {
                        Lucide::Trash
                    } else {
                        Lucide::RotateCcwClock
                    };
                    focus
                        .node(
                            move || position.index(),
                            usize::from(changes && h.group.get()),
                            anchor,
                            || None,
                            || {},
                        )
                        .test_id(&format!("history-{key}-{id}"))
                        .accessibility_label(SharedString::from(format!("{title} {sub}")))
                        .selected(active)
                        .w_full()
                        .h(px(44.))
                        .flex_row()
                        .justify_start()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .rounded(px(3.))
                        .bg(move || crate::controls::item_background(active(), false))
                        .hover(move |s| {
                            s.bg(move || crate::controls::item_background(active(), true))
                        })
                        .on_press(move || h.select(id))
                        .child(lucide_icon(icon, 15., move || {
                            color(if active() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().muted_foreground
                            })
                        }))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .flex_col()
                                .child(
                                    text(SharedString::from(title))
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(move || {
                                            if active() {
                                                theme().sidebar_primary_foreground
                                            } else {
                                                theme().foreground
                                            }
                                        }),
                                )
                                .child(
                                    text(SharedString::from(sub))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(move || {
                                            if active() {
                                                theme().sidebar_primary_foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                ),
                        )
                        .into_element()
                })
            })
        },
    )
    .keys(move || {
        indexes.with(|indexes| {
            h.rows.with(|rows| {
                indexes
                    .iter()
                    .filter_map(|(i, header)| {
                        rows.get(*i)
                            .map(|r| SharedString::from(format!("{}-{}", header.is_some(), r.id)))
                    })
                    .collect::<Vec<_>>()
            })
        })
    })
    .estimated_item_size(px(44.))
    .w_full()
    .flex_1()
    .min_h(px(0.))
}

pub(super) fn message(h: History) -> impl IntoElement {
    text(move || SharedString::from(h.error.get()))
        .test_id("history-error")
        .text_size(px(12.))
        .text_color(|| theme().destructive)
        .w_full()
}

fn preview(h: History) -> impl IntoElement {
    view()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(diff_layout_toggle_bar(
            move || {
                h.preview.with(|v| {
                    v.as_ref()
                        .map(|p| {
                            if p.exists {
                                p.revision.path.clone()
                            } else {
                                format!(
                                    "{} · {}",
                                    p.revision.path,
                                    nsh_core::t!("history_tools.missing")
                                )
                            }
                        })
                        .unwrap_or_default()
                        .into()
                })
            },
            move || h.layout.get(),
            move |mode| h.layout.set(mode),
        ))
        .child(when(
            move || h.loading.get(),
            || crate::controls::spinner_icon(16., || color(theme().ring)),
        ))
        .child(dynamic(move || {
            h.preview.get().map(|p| {
                if let Some(body) = p.text.as_ref() {
                    let path = h.target.with(|t| t.root.join(&p.revision.path));
                    let content = store::history_buffer(&path)
                        .or_else(|| p.current.clone())
                        .unwrap_or_default();
                    differences(h, &path, body.clone(), content, false).into_element()
                } else {
                    let key = if p.revision.kind == Kind::Directory {
                        "history_tools.directory"
                    } else {
                        "history_tools.binary"
                    };
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(text(tr(key)).text_color(|| theme().muted_foreground))
                        .into_element()
                }
            })
        }))
}

fn main_panel(h: History) -> impl IntoElement {
    let directory = h.target.get().directory;
    let title = h.target.with(|t| {
        t.root
            .join(&t.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let search_key = if directory {
        "history_tools.search_file"
    } else {
        "history_tools.search_content"
    };
    let enabled = move || {
        h.preview
            .with(|p| p.as_ref().is_some_and(|v| !v.exists || v.text.is_some()))
    };
    let panel = modal_shell(990.)
        .h(px(618.))
        .p_0()
        .gap_0()
        .overflow_hidden()
        .child(
            row()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(lucide_icon(Lucide::RotateCcwClock, 16., || {
                    color(theme().foreground)
                }))
                .child(
                    text(SharedString::from(format!(
                        "{}: {title}",
                        nsh_core::t!("modals.history_title")
                    )))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.)),
                )
                .child(view().flex_1())
                .child(
                    icon_button(Lucide::X, tr("modals.close"), || false, move || h.cancel())
                        .disabled(move || h.writing.get()),
                ),
        )
        .child(
            row()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    icon_button(
                        Lucide::RotateCcw,
                        tr("modals.history_restore"),
                        || false,
                        move || h.prompt(Dialog::Revert(false)),
                    )
                    .test_id("history-revert")
                    .disabled(move || !enabled() || h.loading.get()),
                )
                .child(
                    icon_button(
                        Lucide::RotateCcwClock,
                        tr("history_tools.rollback"),
                        || false,
                        move || h.review(ReviewMode::Rollback),
                    )
                    .test_id("history-rollback")
                    .disabled(move || h.loading.get() || h.preview.with(Option::is_none)),
                )
                .child(
                    icon_button(
                        Lucide::Download,
                        tr("history_tools.patch"),
                        || false,
                        move || h.review(ReviewMode::Patch),
                    )
                    .test_id("history-patch")
                    .disabled(move || h.loading.get() || h.preview.with(Option::is_none)),
                )
                .child(
                    icon_button(
                        Lucide::Tag,
                        tr("modals.history_save_label"),
                        || false,
                        move || h.prompt(Dialog::Label),
                    )
                    .test_id("history-label")
                    .disabled(move || h.writing.get()),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("history_tools.refresh"),
                        || false,
                        move || h.load(),
                    )
                    .disabled(move || h.loading.get()),
                )
                .child(
                    text_field()
                        .label(tr(search_key))
                        .placeholder(tr_string(search_key))
                        .test_id("history-search")
                        .h(px(27.))
                        .flex_1()
                        .min_w(px(0.))
                        .value(move || h.query.get())
                        .on_change(move |value: &str| h.query.set(value.to_owned()))
                        .disabled(move || h.writing.get()),
                )
                .child(
                    icon_button(
                        Lucide::FileCode,
                        tr("history_tools.jump"),
                        || false,
                        move || {
                            if let Some(p) = h.preview.get_untracked() {
                                let path = h.target.with(|t| t.root.join(&p.revision.path));
                                h.cancel();
                                store::open_diagnostic_location(path, 1, 1);
                            }
                        },
                    )
                    .disabled(move || {
                        h.preview.with(|p| {
                            p.as_ref()
                                .is_none_or(|p| !p.exists || p.revision.kind != Kind::Text)
                        })
                    }),
                )
                .child(
                    secondary_icon_button(
                        Lucide::Settings,
                        tr("history_tools.retention"),
                        move || h.prompt(Dialog::Retention),
                    )
                    .test_id("history-retention")
                    .disabled(move || h.loading.get()),
                ),
        )
        .child(
            when(
                move || h.rows.with(|rows| rows.is_empty()),
                move || {
                    view().flex_1().items_center().justify_center().child(
                        when(
                            move || h.loading.get(),
                            || crate::controls::spinner_icon(16., || color(theme().ring)),
                        )
                        .otherwise(|| {
                            empty_state_card(Lucide::RotateCcwClock, tr("history_tools.empty"), "")
                        }),
                    )
                },
            )
            .otherwise(move || {
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_row()
                    .child(
                        view()
                            .flex_col()
                            .w(px(238.))
                            .max_w(relative(0.36))
                            .min_h(px(0.))
                            .border_r_1()
                            .border_color(|| theme().border)
                            .p_1()
                            .child(revisions(h, false)),
                    )
                    .when(directory, move |v| {
                        v.child(
                            view()
                                .flex_col()
                                .w(px(244.))
                                .max_w(relative(0.30))
                                .min_h(px(0.))
                                .min_w(px(0.))
                                .border_r_1()
                                .border_color(|| theme().border)
                                .p_1()
                                .child(change_tools(h))
                                .child(revisions(h, true)),
                        )
                    })
                    .child(preview(h))
            }),
        )
        .child(when(
            move || !h.error.get().is_empty(),
            move || view().w_full().px_4().child(message(h)),
        ))
        .child(
            dialog_footer()
                .when(directory, move |v| {
                    v.child(
                        secondary_button(tr("history_tools.recover_change"), move || {
                            h.prompt(Dialog::Revert(true))
                        })
                        .test_id("history-revert-change")
                        .disabled(move || {
                            h.loading.get()
                                || h.preview.with(|p| {
                                    p.as_ref().is_none_or(|p| p.exists || !p.revision.deletion)
                                })
                        }),
                    )
                })
                .child(
                    secondary_button(tr("modals.close"), move || h.cancel())
                        .disabled(move || h.writing.get()),
                )
                .child(
                    primary_button(tr("modals.history_restore"), move || {
                        h.prompt(Dialog::Revert(false))
                    })
                    .test_id("history-revert-version")
                    .disabled(move || !enabled() || h.loading.get()),
                ),
        );
    modal_backdrop(tr("modals.history_title"), panel)
}

fn prompt(h: History, dialog: Dialog) -> impl IntoElement {
    let (title, submit) = match dialog {
        Dialog::Label => ("modals.history_save_label", "modals.ok"),
        Dialog::Retention => ("history_tools.retention", "modals.ok"),
        Dialog::Revert(_) => ("history_tools.confirm", "history_tools.revert"),
        Dialog::Browse | Dialog::Review => unreachable!(),
    };
    let active = move || match dialog {
        Dialog::Label => !h.draft.with(|s| s.trim().is_empty()),
        Dialog::Retention => h.retention().is_some(),
        _ => true,
    };
    let go = move || {
        if h.writing.get_untracked() || !active() {
            return;
        }
        match dialog {
            Dialog::Label => h.save_label(),
            Dialog::Retention => h.set_days(),
            Dialog::Revert(all) => h.revert(all),
            Dialog::Browse | Dialog::Review => {}
        }
    };
    let mut panel = modal_shell(476.).child(
        text(tr(title))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(15.)),
    );
    match dialog {
        Dialog::Label | Dialog::Retention => {
            let label = dialog == Dialog::Label;
            let key = if label {
                "modals.history_label_placeholder"
            } else {
                "history_tools.days"
            };
            if label {
                panel = panel.child(text(tr("history_tools.label_name")).text_size(px(13.)));
            } else {
                panel = panel.child(text(tr("history_tools.pruning")).text_size(px(13.)));
            }
            panel = panel.child(
                styled_modal_input(
                    move || h.draft.get(),
                    move |s| h.draft.set(s.to_owned()),
                    move |_| go(),
                    key,
                )
                .test_id("history-input")
                .label(tr(key))
                .auto_focus(true)
                .disabled(move || h.writing.get()),
            );
        }
        Dialog::Revert(all) => {
            let entries = Rc::new(h.entries(all));
            let existing = h
                .preview
                .with_untracked(|p| p.as_ref().is_some_and(|v| v.exists));
            let key = if existing {
                "history_tools.overwrite"
            } else {
                "history_tools.recover"
            };
            let count = entries.len();
            panel = panel.child(text(tr(key)).text_size(px(13.))).child(
                list(
                    move || count,
                    move |pos| {
                        let rows = entries.clone();
                        text(move || {
                            rows.get(pos.index())
                                .map(|r| SharedString::from(r.path.clone()))
                                .unwrap_or_default()
                        })
                        .truncate()
                        .text_size(px(12.))
                    },
                )
                .estimated_item_size(px(22.))
                .h(px(22. * count.min(6) as f32))
                .w_full(),
            );
        }
        _ => {}
    }
    modal_layer(
        tr(title),
        135,
        panel
            .child(when(move || !h.error.get().is_empty(), move || message(h)))
            .child(
                row()
                    .justify_end()
                    .child(
                        secondary_button(tr("modals.cancel"), move || h.cancel())
                            .test_id("history-cancel")
                            .disabled(move || h.writing.get()),
                    )
                    .child(
                        primary_button(tr(submit), go)
                            .test_id("history-confirm")
                            .disabled(move || !active() || h.writing.get()),
                    ),
            ),
    )
}

pub(super) fn surface(h: History, label: bool) -> impl IntoElement {
    view()
        .absolute()
        .when(!label, move |v| v.child(main_panel(h)))
        .child(dynamic(move || {
            let dialog = h.dialog.get();
            match dialog {
                Dialog::Browse => None,
                Dialog::Review => h
                    .plan
                    .get_untracked()
                    .map(|plan| review::panel(h, plan).into_element()),
                _ => Some(prompt(h, dialog).into_element()),
            }
        }))
}

pub(super) fn differences(
    h: History,
    path: &Path,
    old: String,
    new: String,
    review: bool,
) -> impl IntoElement {
    use nsh_base::{DiffInline, DiffView, DiffViewApi};
    let lang = open_deveco_core::LanguageId::from_path(path, &app_services().plugins.catalog());
    let name = crate::highlighter::editor_language_name(path, lang);
    let dv = component_ref::<DiffView>();
    let count = signal(0u32);
    let index = signal(0u32);
    let line_numbers = signal(true);
    let wrap = signal(false);
    let collapse = signal(true);
    let highlight = signal(DiffInline::Word);
    let mut controls = row().h(px(28.)).gap_1().px_1();
    for backward in [true, false] {
        let icon = if backward {
            Lucide::ChevronUp
        } else {
            Lucide::ChevronDown
        };
        let key = if backward {
            "history_tools.previous"
        } else {
            "history_tools.next"
        };
        controls = controls.child(
            icon_button(
                icon,
                tr(key),
                || false,
                move || {
                    if let Some(api) = dv.api::<DiffViewApi>() {
                        let i = index.get_untracked();
                        let target = if backward { i.saturating_sub(1) } else { i + 1 };
                        if target < count.get_untracked() {
                            api.go_to_hunk(target);
                            index.set(target);
                        }
                    }
                },
            )
            .test_id(match (review, backward) {
                (false, true) => "history-previous",
                (false, false) => "history-next",
                (true, true) => "history-review-previous",
                (true, false) => "history-review-next",
            })
            .disabled(move || {
                count.get() < 2
                    || if backward {
                        index.get() == 0
                    } else {
                        index.get() + 1 >= count.get()
                    }
            }),
        );
    }
    let mut options = icon_menu(Lucide::Settings, "history_tools.options", 26.);
    for (key, toggle) in [
        ("history_tools.line_numbers", line_numbers),
        ("history_tools.wrap", wrap),
        ("history_tools.collapse", collapse),
    ] {
        options = options.child(icon_menu_check_action(
            move || toggle.get(),
            tr(key),
            move || toggle.update(|v| *v = !*v),
        ));
    }
    for (key, mode) in [
        ("history_tools.line", DiffInline::None),
        ("history_tools.word", DiffInline::Word),
        ("history_tools.split", DiffInline::WordAlt),
        ("history_tools.char", DiffInline::Char),
    ] {
        options = options.child(icon_menu_radio_action(
            move || highlight.get() == mode,
            tr(key),
            move || highlight.set(mode),
        ));
    }
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .w_full()
        .child(
            controls
                .child(
                    text(move || {
                        if count.get() == 0 {
                            SharedString::from(nsh_core::t!("history_tools.equal"))
                        } else {
                            SharedString::from(format!("{} / {}", index.get() + 1, count.get()))
                        }
                    })
                    .text_size(px(12.))
                    .flex_1()
                    .truncate(),
                )
                .child(options),
        )
        .child(
            diff_view()
                .classes(crate::theme::diff_classes())
                .component_ref(&dv)
                .test_id(if review {
                    "history-review-diff"
                } else {
                    "history-diff"
                })
                .flex_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .w_full()
                .layout(move || h.layout.get())
                .inline(move || highlight.get())
                .line_numbers(move || line_numbers.get())
                .soft_wrap(move || wrap.get())
                .fixed_code_typography(13., 20.)
                .expand_all(move || !collapse.get())
                .language(Some(SharedString::from(name.to_owned())))
                .old_value(Some(SharedString::from(old)))
                .new_value(Some(SharedString::from(new)))
                .on_stats_change(move |stats: &nsh_base::DiffStats| {
                    if stats.hunks != count.get_untracked() {
                        count.set(stats.hunks);
                        index.set(0);
                    }
                }),
        )
}
