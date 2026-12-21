//! Extra OHPM actions remain inside the package manager. The confirmation
//! replaces the editable form so Enter in a path field cannot submit a change.
use super::*;
use crate::{
    controls::secondary_button,
    store::ohpm_tools::{self as model, draft},
};
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::ohpm::Tool;

pub(super) fn visible() -> bool {
    draft().with(|d| d.visible)
}
pub(super) fn show() {
    if !visible() {
        draft().update(|d| d.visible = true);
    }
}
pub(super) fn hide() {
    model::invalidate();
    draft().update(|d| d.visible = false);
}
pub(super) fn escape() {
    if reviewed() {
        model::invalidate()
    } else {
        hide()
    }
}
fn reviewed() -> bool {
    draft().with(|d| d.plan.is_some())
}
fn tool() -> Tool {
    draft().with(|d| d.tool())
}

fn action(tool: Tool) -> &'static str {
    match tool {
        Tool::Pack => "ohpm_tools.pack",
        Tool::Publish => "ohpm_tools.publish",
        Tool::Audit => "ohpm_tools.audit",
        Tool::CacheClean => "ohpm_tools.cache",
        Tool::Frozen => "ohpm_tools.frozen",
    }
}
fn instructions() -> &'static str {
    match tool() {
        Tool::Pack => "ohpm_tools.pack_hint",
        Tool::Publish => "ohpm_tools.publish_hint",
        Tool::Audit => "ohpm_tools.audit_hint",
        Tool::CacheClean => "ohpm_tools.cache_hint",
        Tool::Frozen => "ohpm_tools.frozen_hint",
    }
}
fn picker_label() -> &'static str {
    match tool() {
        Tool::Pack => "ohpm_tools.destination",
        Tool::Audit => "ohpm_tools.feed",
        _ => "ohpm_tools.har",
    }
}
fn pick() {
    let generation = draft().with_untracked(|d| d.generation);
    let dialog = if tool() == Tool::Pack {
        OpenDialog::folders()
    } else {
        OpenDialog::files()
    };
    let dialog = dialog.title(nsh_core::t!(picker_label()));
    spawn(async move {
        let result = pick_paths(dialog).await;
        if !draft().with_untracked(|d| d.visible && d.generation == generation && d.plan.is_none())
            || store::ohpm_busy()
        {
            return;
        }
        match result {
            Ok(Some(paths)) => {
                if let Some(path) = paths.first() {
                    draft().update(|d| d.file = path.display().to_string());
                }
            }
            Ok(None) => {}
            Err(err) => store::notices::picker_error(&err),
        }
    });
}
fn choice(op: Tool, id: &'static str) -> impl IntoElement {
    scope_chip(
        tr(action(op)),
        move || tool() == op,
        move || model::select(op),
    )
    .disabled(store::ohpm_busy)
    .test_id(id)
}
fn publish_field(registry: bool) -> impl IntoElement {
    let (key, id) = if registry {
        ("ohpm_tools.registry", "ohpm.tools.registry")
    } else {
        ("ohpm_tools.tag", "ohpm.tools.tag")
    };
    view()
        .w_full()
        .flex_row()
        .gap_2()
        .items_center()
        .child(text(tr(key)).w(px(144.)).text_size(px(13.)))
        .child(
            text_field()
                .test_id(id)
                .flex_1()
                .h(px(28.))
                .disabled(store::ohpm_busy)
                .value(move || {
                    draft().with(|d| {
                        if registry {
                            d.registry.clone()
                        } else {
                            d.tag.clone()
                        }
                    })
                })
                .on_change(move |s: &str| {
                    draft().update(|d| {
                        if registry {
                            d.registry = s.into()
                        } else {
                            d.tag = s.into()
                        }
                    })
                }),
        )
}
fn form() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(when(
            || tool() != Tool::CacheClean,
            || {
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(text(tr("ohpm_tools.module")).text_size(px(13.)).w(px(144.)))
                    .child(each(
                        || {
                            store::ohpm_modules()
                                .into_iter()
                                .enumerate()
                                .collect::<Vec<_>>()
                        },
                        |(i, m)| format!("{i}:{}", m.oh_package_path.display()),
                        |item, _| {
                            let (i, module) = item.get_untracked();
                            scope_chip(
                                SharedString::from(module.module_name),
                                move || {
                                    store::ohpm_active_module().is_some_and(|m| {
                                        m.oh_package_path == module.oh_package_path
                                    })
                                },
                                move || store::ohpm_select_module(i),
                            )
                            .disabled(store::ohpm_busy)
                        },
                    ))
            },
        ))
        .child(when(
            || matches!(tool(), Tool::Pack | Tool::Publish | Tool::Audit),
            || {
                view()
                    .w_full()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(
                        text(|| SharedString::from(nsh_core::t!(picker_label())))
                            .text_size(px(13.))
                            .w(px(144.)),
                    )
                    .child(
                        text_field()
                            .test_id("ohpm.tools.path")
                            .flex_1()
                            .h(px(28.))
                            .disabled(store::ohpm_busy)
                            .value(|| draft().with(|d| d.file.clone()))
                            .on_change(|s: &str| draft().update(|d| d.file = s.into())),
                    )
                    .child(
                        secondary_button(tr("ohpm_tools.browse"), pick)
                            .test_id("ohpm.tools.browse")
                            .disabled(store::ohpm_busy),
                    )
            },
        ))
        .child(when(
            || tool() == Tool::Publish,
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .child(publish_field(true))
                    .child(publish_field(false))
            },
        ))
        .child(
            view().flex_row().justify_end().child(
                primary_button(tr("ohpm_tools.review"), || model::submit(false))
                    .test_id("ohpm.tools.review")
                    .disabled(model::unavailable),
            ),
        )
}
fn confirmation() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(|| {
                draft().with(|d| {
                    SharedString::from(
                        d.plan
                            .as_ref()
                            .map_or_else(String::new, |p| p.target.display().to_string()),
                    )
                })
            })
            .whitespace_normal()
            .text_size(px(13.)),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .justify_end()
                .child(
                    secondary_button(tr("kit.cancel"), model::invalidate)
                        .test_id("ohpm.tools.cancel"),
                )
                .child(
                    primary_button(
                        || SharedString::from(nsh_core::t!(action(tool()))),
                        || model::submit(true),
                    )
                    .test_id("ohpm.tools.confirm")
                    .disabled(model::unavailable),
                ),
        )
}
pub(super) fn body() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .p_3()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(choice(Tool::Pack, "ohpm.tools.pack"))
                .child(choice(Tool::Publish, "ohpm.tools.publish"))
                .child(choice(Tool::Audit, "ohpm.tools.audit"))
                .child(choice(Tool::CacheClean, "ohpm.tools.cache"))
                .child(choice(Tool::Frozen, "ohpm.tools.frozen")),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .test_id("ohpm.tools.scroll")
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_3()
                        .p_2()
                        .child(
                            text(|| SharedString::from(nsh_core::t!(instructions())))
                                .text_size(px(13.))
                                .whitespace_normal()
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(when(reviewed, confirmation).otherwise(form))
                        .child(
                            text(|| {
                                draft().with(|d| {
                                    SharedString::from(
                                        d.plan
                                            .as_ref()
                                            .map(|p| &p.details)
                                            .unwrap_or(&d.output)
                                            .join("\n"),
                                    )
                                })
                            })
                            .test_id("ohpm.tools.output")
                            .text_size(px(12.))
                            .whitespace_normal(),
                        ),
                ),
        )
}
