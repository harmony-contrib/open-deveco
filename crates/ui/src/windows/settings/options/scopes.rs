//! Scope order editor shared by inspection rule overrides.
use super::*;
use crate::controls::{icon_button, secondary_button, text_field};
use open_deveco_core::model::InspectionScope;

#[derive(Clone, Default, PartialEq, Eq)]
struct Row {
    name: String,
    pattern: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Draft {
    rows: Vec<Row>,
    error: String,
}

fn draft() -> Signal<Draft> {
    crate::projects::local()
}

fn parse_patterns(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn pattern_text(patterns: &[String]) -> String {
    patterns.join(", ")
}

pub(super) fn open_dialog(open: Signal<bool>) {
    let rows = quality::scopes::current()
        .into_iter()
        .map(|scope| Row {
            name: scope.name,
            pattern: pattern_text(&scope.patterns),
        })
        .collect();
    draft().set(Draft {
        rows,
        error: String::new(),
    });
    open.set(true);
}

fn validate(rows: &[Row]) -> Result<Vec<InspectionScope>, &'static str> {
    let mut seen = std::collections::BTreeSet::new();
    let mut scopes = Vec::with_capacity(rows.len());
    for row in rows {
        let name = row.name.trim();
        if name.is_empty()
            || name.chars().any(char::is_control)
            || !seen.insert(name.to_lowercase())
        {
            return Err("settings.inspection_scopes_invalid_name");
        }
        let patterns = parse_patterns(&row.pattern);
        if patterns.is_empty()
            || patterns
                .iter()
                .any(|pattern| pattern.chars().any(char::is_control))
        {
            return Err("settings.inspection_scopes_invalid_pattern");
        }
        scopes.push(InspectionScope {
            name: name.to_owned(),
            patterns,
        });
    }
    Ok(scopes)
}

pub(super) fn dialog(open: Signal<bool>) -> impl IntoElement {
    let close = move || open.set(false);
    tool_window(
        "settings-inspection-scopes",
        WindowKind::Dialog,
        (680., 500.),
        tr_string("settings.inspection_scopes_title"),
        move || open.get(),
        move |visible| {
            if !visible {
                open.set(false);
            }
        },
        move || body(close),
    )
}

fn body(close: impl Fn() + Copy + 'static) -> View {
    crate::modals::dismiss_on_escape(close);
    let confirm = move || {
        let snapshot = draft().get_untracked();
        match validate(&snapshot.rows) {
            Ok(scopes) => {
                quality::scopes::save(scopes);
                close();
            }
            Err(key) => draft().update(|d| d.error = tr(key)().to_string()),
        }
    };
    let count = computed(|| draft().with(|d| d.rows.len()));
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(window_title_bar(
            Lucide::ListFilter,
            tr("settings.inspection_scopes_title"),
            None,
        ))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .p_3()
                .flex_col()
                .gap_2()
                .child(
                    text(tr("settings.inspection_scopes_help"))
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .whitespace_normal(),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(tr("settings.inspection_scopes_name"))
                                .w(px(150.))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text(tr("settings.inspection_scopes_pattern"))
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            secondary_button(tr("settings.inspection_scopes_add"), move || {
                                draft().update(|d| {
                                    d.rows.push(Row::default());
                                    d.error.clear();
                                })
                            })
                            .test_id("inspection.scope.add"),
                        ),
                )
                .child(
                    scroll()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .child(dynamic(move || {
                            let total = count.get();
                            let mut list = view().w_full().flex_col().gap_2();
                            if total == 0 {
                                return list
                                    .child(
                                        text(tr("settings.inspection_scopes_empty"))
                                            .text_size(px(12.))
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .into_element();
                            }
                            for i in 0..total {
                                list = list.child(scope_row(i));
                            }
                            list.into_element()
                        })),
                )
                .child(
                    text(|| draft().with(|d| d.error.clone()))
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                        .whitespace_normal(),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button(tr("modals.cancel"), close)
                                .test_id("inspection.scope.cancel")
                                .min_w(px(72.)),
                        )
                        .child(
                            primary_button(tr("modals.ok"), confirm)
                                .test_id("inspection.scope.confirm")
                                .min_w(px(72.)),
                        ),
                ),
        )
}

fn scope_row(index: usize) -> impl IntoElement {
    let up_disabled = move || index == 0;
    let down_disabled = move || draft().with(|d| index + 1 >= d.rows.len());
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            text_field()
                .test_id(&format!("inspection.scope.name.{index}"))
                .w(px(150.))
                .placeholder(tr_string("settings.inspection_scopes_name"))
                .value(move || {
                    draft().with(|d| {
                        d.rows
                            .get(index)
                            .map(|row| row.name.clone())
                            .unwrap_or_default()
                    })
                })
                .on_change(move |value: &str| {
                    draft().update(|d| {
                        if let Some(row) = d.rows.get_mut(index) {
                            row.name = value.to_owned();
                            d.error.clear();
                        }
                    })
                }),
        )
        .child(
            text_field()
                .test_id(&format!("inspection.scope.pattern.{index}"))
                .flex_1()
                .min_w(px(0.))
                .placeholder(tr_string("settings.inspection_scopes_pattern"))
                .value(move || {
                    draft().with(|d| {
                        d.rows
                            .get(index)
                            .map(|row| row.pattern.clone())
                            .unwrap_or_default()
                    })
                })
                .on_change(move |value: &str| {
                    draft().update(|d| {
                        if let Some(row) = d.rows.get_mut(index) {
                            row.pattern = value.to_owned();
                            d.error.clear();
                        }
                    })
                }),
        )
        .child(
            icon_button(
                Lucide::ArrowUp,
                tr("settings.inspection_scopes_up"),
                || false,
                move || {
                    draft().update(|d| {
                        if index > 0 && index < d.rows.len() {
                            d.rows.swap(index - 1, index);
                            d.error.clear();
                        }
                    })
                },
            )
            .disabled(up_disabled),
        )
        .child(
            icon_button(
                Lucide::ArrowDown,
                tr("settings.inspection_scopes_down"),
                || false,
                move || {
                    draft().update(|d| {
                        if index + 1 < d.rows.len() {
                            d.rows.swap(index, index + 1);
                            d.error.clear();
                        }
                    })
                },
            )
            .disabled(down_disabled),
        )
        .child(
            icon_button(
                Lucide::Trash,
                tr("settings.inspection_scopes_remove"),
                || false,
                move || {
                    draft().update(|d| {
                        if index < d.rows.len() {
                            d.rows.remove(index);
                            d.error.clear();
                        }
                    })
                },
            )
            .test_id(&format!("inspection.scope.remove.{index}")),
        )
}

pub(super) fn scope_menu_label(scopes: &[InspectionScope], files: &[String]) -> SharedString {
    scopes
        .iter()
        .find(|scope| scope.patterns == files)
        .map(|scope| SharedString::from(scope.name.clone()))
        .unwrap_or_else(|| SharedString::from(files.join(", ")))
}

pub(super) fn scope_choices(
    scopes: &[InspectionScope],
    rule_scopes: &[open_deveco_core::LintRuleScope],
) -> Vec<(Vec<String>, SharedString)> {
    let mut choices: Vec<(Vec<String>, SharedString)> = Vec::new();
    for scope in scopes {
        if !choices.iter().any(|(files, _)| *files == scope.patterns) {
            choices.push((scope.patterns.clone(), scope.name.clone().into()));
        }
    }
    for entry in rule_scopes {
        if !choices.iter().any(|(files, _)| *files == entry.files) {
            choices.push((entry.files.clone(), entry.files.join(", ").into()));
        }
    }
    choices
}
