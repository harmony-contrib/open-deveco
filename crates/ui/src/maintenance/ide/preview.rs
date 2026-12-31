use super::*;

fn yes(value: bool) -> &'static str {
    if value { "✓" } else { "–" }
}

fn font(name: &str) -> String {
    if name.is_empty() {
        nsh_core::t!("navigation.default")
    } else {
        name.to_owned()
    }
}

fn summary(value: &PortableIdeSettings, index: usize) -> Option<String> {
    match index {
        0 => value.appearance.as_ref().map(|v| {
            nsh_core::t!(
                "ide_maintenance.appearance_values",
                zoom = v.zoom_percent,
                font = font(&v.font_family),
                size = v.font_size,
                contrast = yes(v.red_green)
            )
        }),
        1 => value.editor.as_ref().map(|v| {
            nsh_core::t!(
                "ide_maintenance.editor_values",
                font = font(&v.font),
                fallback = font(&v.fallback_font),
                size = v.font_size,
                height = v.line_height_percent,
                weight = crate::editor::typography::font_weight_label(v.font_weight),
                bold = crate::editor::typography::font_weight_label(v.bold_font_weight),
                width = v.tab_width,
                spaces = yes(v.spaces),
                wrap = yes(v.wrap),
                ligatures = yes(v.ligatures),
                spell = yes(v.spell_enabled),
                hints = yes(v.inlay_hints),
                debug = yes(v.inline_debug_values)
            )
        }),
        _ => value.workspace.as_ref().map(|v| {
            use open_deveco_core::BreadcrumbPosition;
            let position = nsh_core::t!(match v.breadcrumbs {
                BreadcrumbPosition::Top => "ide_maintenance.top",
                BreadcrumbPosition::Bottom => "ide_maintenance.bottom",
                BreadcrumbPosition::Hidden => "ide_maintenance.hidden",
            });
            nsh_core::t!(
                "ide_maintenance.workspace_values",
                position = position,
                members = yes(v.breadcrumb_members)
            )
        }),
    }
}

// Editor options are a nested, optional section. Only announce pages that
// will be replaced, and surface a changed tab limit before confirmation.
fn changes(plan: &Plan, index: usize) -> String {
    let next = summary(&plan.incoming, index).unwrap_or_default();
    let old = summary(&plan.original, index).unwrap_or_default();
    let mut preview = if plan.action == Action::Export || next == old {
        next
    } else {
        format!("{old}\n→ {next}")
    };
    if index != 1 {
        return preview;
    }
    let Some(options) = plan
        .incoming
        .editor
        .as_ref()
        .and_then(|v| v.editor_options.as_ref())
    else {
        return preview;
    };
    let old = plan
        .original
        .editor
        .as_ref()
        .and_then(|v| v.editor_options.as_ref());
    let mut pages = Vec::new();
    macro_rules! page {
        ($field:ident,$label:literal) => {
            if plan.action == Action::Export || old.is_none_or(|v| v.$field != options.$field) {
                pages.push(nsh_core::t!($label));
            }
        };
    }
    page!(general, "settings_categories.general");
    page!(auto_import, "settings_categories.auto_import");
    page!(folding, "settings_categories.folding");
    page!(smart_keys, "settings_categories.smart_keys");
    page!(editor_tabs, "settings_categories.editor_tabs");
    page!(code_style, "settings.code_style");
    if !pages.is_empty() {
        preview.push('\n');
        preview.push_str(&pages.join(" · "));
    }
    if let Some(old) = old
        && old.editor_tabs.limit != options.editor_tabs.limit
    {
        preview.push_str(&format!(
            "\n{}  {} → {}",
            nsh_core::t!("editor_options.limit"),
            old.editor_tabs.limit,
            options.editor_tabs.limit
        ));
    }
    preview
}

pub(super) fn body() -> impl IntoElement {
    view()
        .flex_col()
        .min_h(px(0.))
        .flex_1()
        .gap_2()
        .child(
            text(|| {
                tr(match action() {
                    Some(Action::Restore) => "ide_maintenance.restore_hint",
                    Some(Action::Export) => "ide_maintenance.export_hint",
                    _ => "ide_maintenance.import_hint",
                })()
            })
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD),
        )
        .child(when(
            || action() == Some(Action::Import),
            || {
                text(|| {
                    dialog().with(|s| {
                        s.plan
                            .as_ref()
                            .and_then(|p| p.path.as_ref())
                            .map(|path| path.display().to_string())
                            .unwrap_or_default()
                    })
                })
                .truncate()
                .text_size(px(12.))
            },
        ))
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .flex_col()
                    .gap_2()
                    .w_full()
                    .bg(|| theme().background)
                    .p_2()
                    .children(
                        [
                            "ide_maintenance.appearance",
                            "ide_maintenance.editor",
                            "ide_maintenance.workspace",
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, key)| {
                            when(
                                move || {
                                    dialog().with(|s| {
                                        s.plan.as_ref().is_some_and(|p| p.available()[index])
                                    })
                                },
                                move || {
                                    let values = move || {
                                        dialog().with(|s| {
                                            let Some(plan) = &s.plan else {
                                                return String::new();
                                            };
                                            changes(plan, index)
                                        })
                                    };
                                    let row =
                                        view().w_full().flex_col().gap_1().child(option_checkbox(
                                            key,
                                            move || {
                                                dialog().with(|s| {
                                                    s.plan
                                                        .as_ref()
                                                        .is_some_and(|p| p.selected[index])
                                                })
                                            },
                                            move |checked| {
                                                edit(|p| {
                                                    if !p.busy {
                                                        p.selected[index] = checked;
                                                    }
                                                })
                                            },
                                        ));
                                    if action() == Some(Action::Export) {
                                        row.tooltip(hint_tooltip(move || {
                                            SharedString::from(values())
                                        }))
                                    } else {
                                        row.child(
                                            text(values)
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                    }
                                },
                            )
                        }),
                    ),
            ),
        )
        .child(when(|| action() == Some(Action::Export), export::target))
        .child(
            text(tr("ide_maintenance.excludes"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
}
