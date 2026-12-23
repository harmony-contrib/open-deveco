//! Modeless editor popovers and right-hand navigation tools.
use crate::{
    controls::{
        icon_button, modal_shell, primary_button, scope_chip, secondary_button, state_checkbox,
        text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::source::{
        self,
        navigation::{self, tree},
        reference::{self, form},
    },
};
mod refactor;
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::source::{DocFormat, Hierarchy::*};

fn popup(width: f32) -> View {
    modal_shell(width)
        .absolute()
        .top(px(78.))
        .right(px(50.))
        .z_index(104)
        .max_w(relative(0.88))
        .max_h(relative(0.8))
        .gap_2()
}
fn section(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.))
        .text_color(|| theme().foreground)
}
fn row() -> View {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .w_full()
        .min_w(px(0.))
}
fn working() -> impl IntoElement {
    text(tr("refactor.pending"))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn source_input(options: Signal<Option<bool>>) -> impl IntoElement {
    use crate::controls::{item_background, popup_key};
    use source::draft;
    let field = element_ref();
    let edit_signature = draft()
        .with_untracked(|d| d.action == Some(open_deveco_core::source::ArkAction::ChangeSignature));
    let move_symbol = draft()
        .with_untracked(|d| d.action == Some(open_deveco_core::source::ArkAction::MoveSymbol));
    if edit_signature || move_symbol || draft().with_untracked(|d| d.to_directory) {
        let first = signal(true);
        field.on_focus_in(move || {
            if first.get_untracked() {
                first.set(false);
                draft().with_untracked(|d| {
                    let end = d.parameter.encode_utf16().count() as u32;
                    let last = std::path::Path::new(&d.parameter)
                        .file_name()
                        .and_then(|p| p.to_str())
                        .map_or(0, |p| p.encode_utf16().count() as u32);
                    if edit_signature {
                        field.set_selection(0, end);
                    } else if move_symbol {
                        let start = end.saturating_sub(last);
                        let stem = std::path::Path::new(&d.parameter)
                            .file_stem()
                            .and_then(|v| v.to_str())
                            .map_or(last, |v| v.encode_utf16().count() as u32);
                        field.set_selection(start, start + stem);
                    } else {
                        field.set_selection(end.saturating_sub(last), end);
                    }
                });
            }
        });
    }
    let selected = signal(0usize);
    let candidates = computed(move || {
        options
            .get()
            .map(source::directory_options)
            .unwrap_or_default()
    });
    let choose = move |index: usize| {
        if let Some(path) = candidates.with_untracked(|items| items.get(index).cloned()) {
            source::edit(path.to_string_lossy().into_owned());
        }
        options.set(None);
        nsh_core::element::after_render(move || field.focus());
    };
    let show = move |browse| {
        selected.set(0);
        options.set(Some(browse));
    };
    view()
        .w_full()
        .flex_col()
        .child(
            row()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .element_ref(&field)
                        .h(px(30.))
                        .test_id("source.name")
                        .auto_focus(true)
                        .value(|| draft().with(|d| d.parameter.clone()))
                        .on_change(move |v: &str| {
                            source::edit(v.to_owned());
                            if options.get_untracked().is_some() {
                                show(false);
                            }
                        })
                        .placeholder(tr_string("refactor.parameter"))
                        .on_submit(move |_: &str| {
                            if options.get_untracked().is_some() {
                                choose(selected.get_untracked())
                            } else {
                                source::submit()
                            }
                        }),
                )
                .child(when(
                    || draft().with(|d| d.to_directory),
                    move || {
                        popup_key("ctrl+space", move || show(false));
                        popup_key("shift+enter", move || {
                            options.set(None);
                            source::select_directory();
                        });
                        icon_button(
                            Lucide::ChevronDown,
                            tr("project_details.completion"),
                            move || options.get().is_some(),
                            move || {
                                if options.get_untracked().is_some() {
                                    options.set(None)
                                } else {
                                    show(true)
                                }
                            },
                        )
                        .test_id("source.directories")
                    },
                )),
        )
        .child(when(
            move || options.get().is_some(),
            move || {
                for (key, step) in [("up", -1isize), ("down", 1)] {
                    popup_key(key, move || {
                        let n = candidates.with_untracked(Vec::len);
                        if n > 0 {
                            selected.update(|index| {
                                *index = (*index as isize + step).rem_euclid(n as isize) as usize
                            });
                        }
                    });
                }
                dynamic(move || {
                    let items = candidates.get();
                    let start = selected.get() / 6 * 6;
                    let mut rows = view().w_full().flex_col().bg(|| theme().popover);
                    if items.is_empty() {
                        rows = rows.child(text(tr("source.nothing_here")).text_size(px(12.)));
                    }
                    for (i, dir) in items.iter().enumerate().skip(start).take(6) {
                        let path = dir.display().to_string();
                        rows = rows.child(
                            crate::controls::button()
                                .w_full()
                                .px_2()
                                .h(px(24.))
                                .items_center()
                                .justify_start()
                                .test_id(&format!("source.directory.{i}"))
                                .bg(move || item_background(selected.get() == i, false))
                                .hover(|s| s.bg(|| theme().accent))
                                .on_press(move || choose(i))
                                .child(text(path).truncate().text_size(px(12.))),
                        );
                    }
                    rows
                })
            },
        ))
}

pub(crate) fn editor_popup() -> impl IntoElement {
    use source::draft;
    crate::store::clear_hover_tooltip();
    let options = signal(None::<bool>);
    crate::modals::dismiss_on_escape(move || {
        if options.get_untracked().is_some() {
            options.set(None);
        } else {
            source::dismiss();
        }
    });
    let empty = draft().with_untracked(|s| matches!(s.picker, Some(source::Picker::Empty(_))));
    popup(480.)
        .w(move || {
            px(if empty {
                240.
            } else if draft()
                .with(|d| d.action == Some(open_deveco_core::source::ArkAction::Override))
            {
                750.
            } else {
                480.
            })
        })
        .test_id("source.popup")
        .child(
            row()
                .child(
                    text(|| draft().with(|d| tr(d.title)()))
                        .flex_1()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(icon_button(
                    Lucide::X,
                    tr("modals.cancel"),
                    || false,
                    source::dismiss,
                )),
        )
        .child(when(
            || draft().with(|d| d.picker.is_some()),
            || {
                dynamic(|| {
                    let picker = draft().with(|s| s.picker);
                    if let Some(source::Picker::Empty(_)) = picker {
                        let empty = element_ref();
                        nsh_core::element::after_render(move || empty.focus());
                        return view()
                            .test_id("source.empty")
                            .element_ref(&empty)
                            .focusable(true)
                            .w_full()
                            .py_1()
                            .child(
                                text(tr("source.nothing_here"))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .into_element();
                    }
                    let generate = matches!(picker, Some(source::Picker::Generate));
                    let mut list = view().flex_col().gap_1().w_full();
                    let mut entries = Vec::new();
                    for &(op, key, _) in if generate {
                        source::GENERATE
                    } else {
                        source::REFACTOR
                    } {
                        let field = element_ref();
                        entries.push(field);
                        list = list.child(
                            secondary_button(tr(key), move || source::start(op))
                                .element_ref(&field),
                        );
                    }
                    if !generate {
                        let field = element_ref();
                        entries.push(field);
                        list = list.child(
                            secondary_button(tr("source.move"), source::move_active)
                                .element_ref(&field),
                        );
                    }
                    // Leave the source editor's key scope before the first
                    // Escape and keep keyboard selection inside this list.
                    if let Some(&first) = entries.first() {
                        crate::projects::after_render(move || first.focus());
                    }
                    crate::controls::popup_list_keys(entries);
                    scroll().w_full().max_h(px(390.)).child(list).into_element()
                })
            },
        ))
        .child(when(refactor::choosing, refactor::chooser))
        .child(when(
            || draft().with(|d| d.to_directory),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        text(source::move_label)
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(text(tr("project_details.to_directory")).text_size(px(12.)))
            },
        ))
        .child(when(
            || draft().with(|d| d.needs_input),
            move || source_input(options),
        ))
        .child(when(
            || draft().with(|d| d.action == Some(open_deveco_core::source::ArkAction::Resource)),
            || {
                let qualifiers = {
                    let mut list = vec!["base".to_owned()];
                    let root = crate::store::current_project_root();
                    match crate::services::app_services()
                        .project
                        .resource_catalog(&root)
                    {
                        Ok(catalog) => {
                            for qualifier in catalog.qualifiers {
                                if !list.contains(&qualifier) {
                                    list.push(qualifier);
                                }
                            }
                        }
                        Err(_) => {
                            for qualifier in source::RESOURCE_QUALIFIERS {
                                if !list.iter().any(|item| item.as_str() == qualifier) {
                                    list.push(qualifier.to_owned());
                                }
                            }
                        }
                    }
                    list
                };
                view()
                    .w_full()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        text(tr("source.resource_type"))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(view().flex_row().items_center().gap_1().children(
                        source::RESOURCE_KINDS.into_iter().map(|kind| {
                            let label = match kind {
                                "string" => "source.resource_string",
                                "color" => "source.resource_color",
                                _ => "source.resource_float",
                            };
                            crate::controls::scope_chip(
                                tr(label),
                                move || draft().with(|d| d.resource_kind == kind),
                                move || source::set_resource_kind(kind),
                            )
                            .test_id(&format!("source.kind.{kind}"))
                        }),
                    ))
                    .child(
                        text(tr("source.resource_qualifier"))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(view().flex_row().flex_wrap().gap_1().children(
                        qualifiers.into_iter().map(|qualifier| {
                            let key = qualifier.clone();
                            crate::controls::scope_chip(
                                SharedString::from(qualifier.clone()),
                                move || draft().with(|d| d.resource_qualifier == key),
                                {
                                    let qualifier = qualifier.clone();
                                    move || source::set_resource_qualifier(&qualifier)
                                },
                            )
                            .test_id(&format!("source.qualifier.{qualifier}"))
                        }),
                    ))
            },
        ))
        .child(when(
            || draft().with(|d| d.to_directory),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        text(tr("project_details.completion"))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(crate::controls::option_checkbox(
                        "project_details.references",
                        || draft().with(|d| d.search_references),
                        source::update_references,
                    ))
                    .child(crate::controls::option_checkbox(
                        "project_details.open_after",
                        || draft().with(|d| d.open_after),
                        |v| draft().update(|d| d.open_after = v),
                    ))
                    .child(when(
                        || draft().with(|d| !d.search_references),
                        || {
                            text(tr("project_details.no_references"))
                                .whitespace_normal()
                                .text_color(|| theme().destructive)
                        },
                    ))
            },
        ))
        .child(when(|| draft().with(|d| d.busy), working))
        .child(when(
            || draft().with(|d| d.preview.is_some()),
            || {
                scroll().w_full().max_h(px(320.)).child(
                    text(|| draft().with(|d| d.preview.clone().unwrap_or_default()))
                        .text_size(px(12.))
                        .w_full(),
                )
            },
        ))
        .child(when(
            || draft().with(|d| d.error.is_some()),
            || {
                text(|| draft().with(|d| d.error.clone().unwrap_or_default()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(when(
            || {
                draft().with(|d| {
                    d.picker.is_none()
                        && (!matches!(
                            d.action,
                            Some(
                                open_deveco_core::source::ArkAction::Surround
                                    | open_deveco_core::source::ArkAction::WrapWith
                            )
                        ) || d.preview.is_some()
                            || d.error.is_some())
                })
            },
            || {
                row()
                    .justify_end()
                    .child(secondary_button(tr("modals.cancel"), source::dismiss))
                    .child(
                        primary_button(
                            || {
                                if draft().with(|d| d.preview.is_some()) {
                                    if draft().with(|d| d.to_directory) {
                                        tr("menu.refactor")()
                                    } else {
                                        tr("modals.plugin_rename_apply")()
                                    }
                                } else {
                                    if refactor::choosing() {
                                        tr("refactor_tools.ok")()
                                    } else {
                                        tr("modals.plugin_rename_preview")()
                                    }
                                }
                            },
                            source::submit,
                        )
                        .disabled(|| draft().with(source::submit_disabled)),
                    )
            },
        ))
}
pub(crate) fn hierarchy() -> impl IntoElement {
    view()
        .test_id("source.hierarchy")
        .flex_col()
        .child(dynamic(|| {
            let state = tree().get();
            let mut header = view().w_full().flex_col().gap_1();
            if let Some(pinned) = state
                .pinned
                .and_then(|p| p.rows.first().map(|r| r.site.label.clone()))
            {
                header = header.child(secondary_button(
                    SharedString::from(pinned),
                    navigation::restore_pin,
                ));
            }
            if let Some(root) = state.rows.first()
                && let Some(direction) = state.direction
            {
                let key = match direction {
                    Callers => "source.callers",
                    Callees => "source.callees",
                    Supertypes => "source.supers",
                    Subtypes => "source.subs",
                };
                header = header.child(
                    text(format!("{} · {}", tr(key)(), root.site.label))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.)),
                );
            }
            header.into_element()
        }))
        .w_full()
        .gap_1()
        .child(dynamic(|| {
            let Some(direction) = tree().with(|t| t.direction) else {
                return view().into_element();
            };
            let modes = if matches!(direction, Callers | Callees) {
                [(Callers, "source.callers"), (Callees, "source.callees")]
            } else {
                [(Supertypes, "source.supers"), (Subtypes, "source.subs")]
            };
            let mut bar = row().flex_wrap();
            for ((dir, key), icon) in modes.into_iter().zip([Lucide::ArrowUp, Lucide::ArrowDown]) {
                bar = bar.child(icon_button(
                    icon,
                    tr(key),
                    move || direction == dir,
                    move || navigation::refresh(dir),
                ));
            }
            bar.child(icon_button(
                Lucide::ListOrdered,
                tr("source.sort"),
                || tree().with(|t| t.sort),
                move || {
                    tree().update(|t| t.sort = !t.sort);
                    navigation::refresh(direction);
                },
            ))
            .child(icon_button(
                Lucide::RefreshCw,
                tr("source.refresh"),
                || false,
                move || navigation::refresh(direction),
            ))
            .child(icon_button(
                Lucide::ArrowRight,
                tr("source.single"),
                || tree().with(|t| t.single),
                || tree().update(|t| t.single = !t.single),
            ))
            .child(icon_button(
                Lucide::ChevronsUpDown,
                tr("source.expand_all"),
                || false,
                navigation::expand_all,
            ))
            .child(icon_button(
                Lucide::Pin,
                tr("source.pin"),
                || tree().with(|s| s.pinned.is_some()),
                navigation::pin,
            ))
            .child(
                icon_button(
                    Lucide::Download,
                    tr("source.export_text"),
                    || false,
                    navigation::export_text,
                )
                .disabled(navigation::cannot_export)
                .test_id("hierarchy.export"),
            )
            .child(icon_button(
                Lucide::ChevronsDownUp,
                tr("source.collapse"),
                || false,
                navigation::collapse_all,
            ))
            .into_element()
        }))
        .child(when(|| tree().with(|t| t.busy), working))
        .child(dynamic(|| {
            let state = tree().get();
            let mut list = view().flex_col().w_full();
            if let Some(err) = state.error {
                list = list.child(
                    text(err)
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            } else if state.rows.is_empty() && !state.busy {
                list = list.child(
                    text(tr("source.empty"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            }
            for (index, r) in state.rows.into_iter().enumerate() {
                let label = r.site.label.clone();
                let mut line = row()
                    .pl(px((r.depth * 14) as f32))
                    .h(px(26.))
                    .hover(|s| s.bg(|| theme().accent));
                if r.leaf {
                    line = line.child(view().w(px(26.)));
                } else {
                    line = line.child(icon_button(
                        if r.open {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        },
                        tr("source.expand"),
                        || false,
                        move || navigation::toggle(index),
                    ));
                }
                list = list.child(
                    line.child(
                        view()
                            .role(AccessibilityRole::Button)
                            .focusable(true)
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .flex_1()
                            .min_w(px(0.))
                            .on_press(move |event: &PressEvent| {
                                if event.clicks != 1
                                    || tree().with_untracked(|s| s.single)
                                    || r.leaf
                                {
                                    navigation::jump(&r.site);
                                } else {
                                    navigation::toggle(index);
                                }
                            })
                            .child(
                                text(label)
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(|| theme().foreground),
                            ),
                    ),
                );
            }
            list.into_element()
        }))
}
mod api;
pub(crate) use api::{api, api_window};

pub(crate) fn doc_popup() -> impl IntoElement {
    crate::modals::dismiss_on_escape(reference::close);
    let output = element_ref();
    crate::controls::viewport::reveal_field(output);
    nsh_core::element::after_render(move || output.focus());
    popup(526.)
        .test_id("source.docs")
        .child(
            row().justify_between().child(section("source.docs")).child(
                icon_button(Lucide::X, tr("modals.close"), || false, reference::close)
                    .test_id("source.docs.close"),
            ),
        )
        .child(scroll().w_full().min_h(px(0.)).child(doc_options(output)))
        .child(when(exporting, working))
        .child(when(
            || form().with(|f| f.error.is_some()),
            || {
                text(|| form().with(|f| f.error.clone().unwrap_or_default()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            row()
                .justify_end()
                .child(secondary_button(tr("modals.cancel"), reference::close))
                .child(
                    primary_button(tr("source.run"), reference::generate)
                        .disabled(|| exporting() || form().with(|f| f.output.trim().is_empty())),
                ),
        )
}
fn exporting() -> bool {
    form().with(|f| f.cancel.is_some())
}
fn doc_options(output: ElementRef) -> impl IntoElement {
    view()
        .flex_col()
        .gap_2()
        .w_full()
        .child(section("source.scope"))
        .child(dynamic(|| {
            let data = form().get_untracked();
            let mut scopes = row().flex_wrap().child(
                scope_chip(
                    tr("source.project"),
                    || form().with(|f| f.scope.as_os_str().is_empty()),
                    || form().update(|f| f.scope.clear()),
                )
                .disabled(exporting),
            );
            for (label, path) in data.modules {
                let current = path.clone();
                scopes = scopes.child(
                    scope_chip(
                        SharedString::from(label),
                        move || form().with(|f| f.scope == current),
                        move || form().update(|f| f.scope = path.clone()),
                    )
                    .disabled(exporting),
                );
            }
            if let Some(path) = data.current {
                let current = path.clone();
                scopes = scopes.child(
                    scope_chip(
                        tr("source.file"),
                        move || form().with(|f| f.scope == current),
                        move || form().update(|f| f.scope = path.clone()),
                    )
                    .disabled(exporting),
                );
            }
            scopes.into_element()
        }))
        .child(section("source.options"))
        .child(
            row()
                .flex_wrap()
                .child(
                    scope_chip(
                        "ArkTSDoc",
                        || form().with(|f| f.format.is_none()),
                        || form().update(|f| f.format = None),
                    )
                    .disabled(exporting),
                )
                .child(
                    scope_chip(
                        "Markdown",
                        || form().with(|f| f.format == Some(DocFormat::Markdown)),
                        || form().update(|f| f.format = Some(DocFormat::Markdown)),
                    )
                    .disabled(exporting),
                )
                .child(
                    scope_chip(
                        "HTML",
                        || form().with(|f| f.format == Some(DocFormat::Html)),
                        || form().update(|f| f.format = Some(DocFormat::Html)),
                    )
                    .disabled(exporting),
                ),
        )
        .child(
            text_field()
                .disabled(exporting)
                .w_full()
                .h(px(30.))
                .placeholder(tr_string("source.excludes"))
                .value(|| form().with(|f| f.excludes.clone()))
                .on_change(|s: &str| form().update(|f| f.excludes = s.to_owned())),
        )
        .child(section("source.output"))
        .child(
            row()
                .child(
                    text_field()
                        .disabled(exporting)
                        .h(px(30.))
                        .flex_1()
                        .element_ref(&output)
                        .test_id("source.docs.output")
                        .min_w(px(0.))
                        .value(|| form().with(|f| f.output.clone()))
                        .on_change(|s: &str| form().update(|f| f.output = s.to_owned())),
                )
                .child(
                    secondary_button(tr("source.browse"), reference::browse).disabled(exporting),
                ),
        )
        .child(state_checkbox(
            tr("source.show"),
            || {
                if form().with(|f| f.show_result) {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }
            },
            exporting,
            |v| form().update(|f| f.show_result = v),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::source::reference::browser;
    use nsh_testing::Headless;
    use std::time::Duration;
    #[component]
    fn Screen() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        view()
            .size_full()
            .relative()
            .flex_col()
            .child(crate::modals::tests::shortcut_probe())
            .child(secondary_button("Inspect", || {
                crate::store::request_pane_hover(
                    false,
                    0,
                    0,
                    &["Provisional tooltip".into()],
                    70.,
                    300.,
                )
            }))
            .child(when(
                || crate::store::hover_tooltip().is_some(),
                crate::workspace::hover_tooltip_popup,
            ))
            .child(secondary_button("Refactor", || source::picker(false)))
            .child(secondary_button("Fixture", || {
                use open_deveco_core::source::{ArkAction, RefactorOption};
                source::draft().update(|d| {
                    d.action = Some(ArkAction::Override);
                    d.title = "refactor_tools.members";
                    d.parameter = "Base.name".into();
                    d.choices = ["name", "create", "destroy"]
                        .iter()
                        .enumerate()
                        .map(|(i, id)| RefactorOption {
                            key: format!("Base.{id}"),
                            group: "Base".into(),
                            label: id.to_string(),
                            field: i == 0,
                        })
                        .collect();
                });
            }))
            .child(text(|| {
                source::draft().with(|d| format!("Members {}", d.parameter.replace('\n', ",")))
            }))
            .child(secondary_button("Export docs", reference::open_export))
            .child(when(source::visible, editor_popup))
            .child(when(|| form().with(|s| s.visible), doc_popup))
            .child(text(|| {
                format!("Active format {:?}", form().with(|s| s.format))
            }))
    }
    #[test]
    fn picking_extract_and_export_preserves_the_editor_until_apply() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Screen>());
        config.viewport = nsh_engine::Size::new(px(1000.), px(820.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Refactor")?;
        ui.press("Inspect")?;
        ui.wait_for("id:editor-hover")?;
        ui.press("Refactor")?;
        ui.wait_for("Extract @Component…")?;
        ui.wait_for_gone("id:editor-hover", Duration::from_secs(1))?;
        crate::modals::tests::check_blocked(&mut ui)?;
        ui.press_key("down")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:source.popup", Duration::from_secs(1))?;
        ui.wait_for("Guard false hits 0")?;
        ui.press("Refactor")?;
        ui.wait_for("Extract @Builder…")?;
        ui.press("Extract @Builder…")?;
        ui.wait_for("id:source.name")?;
        crate::modals::tests::check_blocked(&mut ui)?;
        ui.press("Cancel")?;
        ui.wait_for_gone("id:source.name", Duration::from_secs(2))?;
        ui.wait_for("Export docs")?;
        ui.press("Export docs")?;
        ui.wait_for("Current file")?;
        ui.press("Current file")?;
        ui.press("Markdown")?;
        ui.wait_for("Active format Some(Markdown)")?;
        crate::modals::tests::check_blocked(&mut ui)?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:source.docs", Duration::from_secs(2))?;
        ui.wait_for("Guard false hits 0")?;
        ui.press("Export docs")?;
        ui.wait_for("id:source.docs.close")?;
        ui.press("id:source.docs.close")?;
        ui.wait_for_gone("id:source.docs", Duration::from_secs(2))?;
        crate::modals::tests::check_released(&mut ui)
    }
    #[test]
    fn override_selection_and_visibility_stay_in_sync() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Screen>());
        config.viewport = nsh_engine::Size::new(px(1000.), px(820.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Fixture")?;
        ui.press("Fixture")?;
        ui.wait_for("id:override.row.0")?;
        let header = |ui: &Headless| -> Result<(), String> {
            let row = ui
                .screen()
                .layout("id:override.group.Base")?
                .unwrap()
                .bounds;
            let label = ui
                .screen()
                .layout("id:override.label.Base")?
                .unwrap()
                .bounds;
            assert!(label.origin.y >= row.origin.y && label.bottom() <= row.bottom());
            assert!(label.origin.x > row.origin.x && label.origin.x < row.origin.x + px(70.));
            Ok(())
        };
        header(&ui)?;
        ui.wait_for("Members Base.name")?;
        ui.press_key("shift+down")?;
        ui.wait_for("Members Base.name,Base.create")?;
        ui.press("id:override.fields")?;
        ui.wait_for_gone("id:override.row.0", Duration::from_secs(2))?;
        ui.wait_for("Members Base.create")?;
        ui.press("id:override.collapse")?;
        ui.wait_for_gone("id:override.row.1", Duration::from_secs(2))?;
        header(&ui)?;
        ui.press("id:override.expand")?;
        ui.wait_for("id:override.row.2")?;
        ui.press_key("end")?;
        ui.wait_for("Members Base.destroy")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:source.popup", Duration::from_secs(2))?;
        crate::modals::tests::check_released(&mut ui)
    }

    #[component]
    fn ReferencePanel() -> impl IntoElement {
        use open_deveco_core::{
            LocationLink,
            source::{ApiEntry, SymbolSite},
        };
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let entries = (0..40)
            .map(|i| ApiEntry {
                site: SymbolSite {
                    label: format!("Item {i}"),
                    location: LocationLink {
                        file: "source.ets".into(),
                        range: Default::default(),
                    },
                },
                module: "widgets".into(),
                signature: format!("Declaration {i}"),
                summary: "Description ".repeat(40),
                since: String::new(),
                permission: String::new(),
                syscap: String::new(),
                atomicservice: false,
                form: false,
                crossplatform: false,
                deprecated: String::new(),
                parameters: Vec::new(),
                example: String::new(),
            })
            .collect::<Vec<_>>();
        let entries: std::sync::Arc<Vec<_>> = entries.into();
        browser().update(|s| s.items = entries.clone());
        // Deliver results separately from Enter without changing keyboard focus.
        nsh_core::element::on_key_with("f8", Default::default(), move |_| {
            browser().update(|s| {
                s.items = entries.clone();
                s.busy = false;
            })
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Loading", || {
                browser().update(|s| {
                    s.items = Default::default();
                    s.busy = true
                })
            }))
            .child(api::body(false))
    }

    #[test]
    fn api_submit_waits_for_results_and_does_not_steal_focus_after_editing() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferencePanel>());
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Declaration 0")?;
        ui.press("Loading")?;
        ui.type_text("id:source.query", "It")?;
        ui.press_key("enter")?;
        ui.press_key("f8")?;
        ui.wait_for("id:source.api.item.0")?;
        ui.press_key("down")?;
        ui.press_key("enter")?;
        ui.wait_for("Declaration 1")?;

        ui.press("Loading")?;
        ui.type_text("id:source.query", "e")?;
        ui.press_key("enter")?;
        ui.press_key("m")?;
        ui.press_key("f8")?;
        ui.wait_for("id:source.api.item.0")?;
        ui.press_key("s")?;
        assert_eq!(ui.screen().input_text("id:source.query")?, Some("Items"));
        Ok(())
    }

    #[test]
    fn api_selection_keeps_scrolled_rows_and_loading_suppresses_empty_text() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferencePanel>());
        config.viewport = nsh_engine::Size::new(px(310.), px(440.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Declaration 0")?;
        ui.scroll("id:source.api.results", px(400.))?;
        let item = "id:source.api.item.18";
        let before = ui.screen().layout(item)?.unwrap().bounds.origin.y;
        ui.press(item)?;
        ui.wait_for("Declaration 18")?;
        assert_eq!(before, ui.screen().layout(item)?.unwrap().bounds.origin.y);
        ui.press("id:source.api.navigation.back")?;
        ui.wait_for("Declaration 0")?;
        ui.press("id:source.api.navigation.forward")?;
        ui.wait_for("Declaration 18")?;
        ui.press("Loading")?;
        ui.wait_for_gone("Declaration 18", Duration::from_secs(1))?;
        assert!(!ui.screen().matches("No results")?);
        Ok(())
    }
}
