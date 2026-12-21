use super::*;
use crate::controls::{scope_chip, state_checkbox};
use linter::setup;

fn group_name(group: &str) -> SharedString {
    let key = match group {
        "ArkTS Recommended" => "code_linter.recommended",
        "ArkTS Strict" => "code_linter.strict",
        "Performance" => "code_linter.performance",
        "Security" => "code_linter.security",
        "Correctness" => "code_linter.correctness",
        "Cross-Device" => "code_linter.cross_device",
        "Stylistic" => "code_linter.style",
        "C/C++ Native" => "code_linter.native",
        "I18N" => "code_linter.i18n",
        "Previewer" => "code_linter.previewer",
        "Compatibility" => "code_linter.compatibility",
        other => return other.to_owned().into(),
    };
    tr(key)()
}

fn target(key: &'static str, value: Option<PathBuf>) -> impl IntoElement {
    let current = value.clone();
    scope_chip(
        tr(key),
        move || setup().with(|d| d.under == current),
        move || setup().update(|d| d.under = value.clone()),
    )
    .test_id(key)
}

fn rules() -> View {
    let mut body = row().w_full().gap_3().flex_wrap();
    let groups = setup().with_untracked(|draft| draft.groups.clone());
    if groups.is_empty() {
        return body.child(
            text(tr("code_linter.enabled"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    body = body.child(state_checkbox(
        tr("code_linter.enabled"),
        || {
            setup().with(|d| {
                if d.selected.is_empty() {
                    nsh_core::Checked::False
                } else if d.selected.len() == d.groups.len() {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::Mixed
                }
            })
        },
        || false,
        |on| {
            setup().update(|d| {
                d.selected.clear();
                if on {
                    d.selected.extend(d.groups.iter().cloned());
                }
            })
        },
    ));
    for group in groups {
        let title = group.clone();
        let check = group.clone();
        body = body.child(labeled_checkbox(
            move || group_name(&title),
            move || setup().with(|d| d.selected.contains(&check)),
            move |on| {
                setup().update(|d| {
                    if on {
                        d.selected.insert(group.clone());
                    } else {
                        d.selected.remove(&group);
                    }
                })
            },
        ));
    }
    body
}

pub(super) fn view_setup() -> impl IntoElement {
    let focus = element_ref();
    bind_escape(focus, linter::cancel);
    nsh_core::element::after_render(move || focus.focus());
    let draft = setup().get_untracked();
    let mut targets = row()
        .w_full()
        .gap_2()
        .flex_wrap()
        .child(target("code_linter.workspace", None));
    if let Some(file) = draft.active {
        if let Some(dir) = file.parent() {
            targets = targets.child(target("code_linter.directory", Some(dir.to_owned())));
        }
        targets = targets.child(target("code_linter.current", Some(file)));
    }
    let title = if draft.scope == Scope::Incremental {
        "inspection.incremental"
    } else {
        "inspection.full"
    };
    let loaded = computed(|| setup().with(|d| !d.loading && d.error.is_none()));
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .element_ref(&focus)
        .focusable(true)
        .test_id("linter.setup")
        // Commands stay visible even when the bottom dock is shorter than
        // the list of rule sets. Only the selectors below them may scroll.
        .child(
            row()
                .w_full()
                .flex_shrink_0()
                .py_1()
                .px_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    primary_button(tr("code_linter.run"), linter::start)
                        .disabled(|| !setup().with(|draft| draft.runnable()))
                        .test_id("linter.run"),
                )
                .child(
                    secondary_button(tr("code_linter.cancel"), linter::cancel)
                        .test_id("linter.cancel"),
                )
                .child(
                    text(tr(title))
                        .truncate()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(|| {
                        setup().with(|d| {
                            d.under
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default()
                        })
                    })
                    .truncate()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.)).child(
                view()
                    .flex_col()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .child(targets)
                    .child(
                        text(tr("code_linter.groups"))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(when(move || loaded.get(), rules))
                    .child(when(
                        || setup().with(|d| d.loading),
                        || text(tr("code_linter.loading")).text_size(px(12.)),
                    ))
                    .child(when(
                        || setup().with(|d| d.error.is_some()),
                        || {
                            text(|| setup().with(|d| d.error.clone().unwrap_or_default()))
                                .text_color(|| theme().destructive)
                                .text_size(px(12.))
                        },
                    )),
            ),
        )
}
