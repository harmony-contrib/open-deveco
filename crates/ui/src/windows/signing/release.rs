use super::*;
use open_deveco_core::{ModuleKind, ReleaseArchive};

#[derive(Default, Clone)]
pub(super) struct Editor {
    products: Vec<String>,
    mode: String,
    archives: Vec<ReleaseArchive>,
    pub(super) running: bool,
}

#[cfg(test)]
impl Editor {
    pub(super) fn fixture() -> Self {
        Self {
            products: vec!["dev".into()],
            mode: "release".into(),
            ..Default::default()
        }
    }
}
pub(super) fn modes() -> Vec<String> {
    let mut modes = store::hvigor::modes().1;
    modes.retain(|m| !m.is_empty() && !m.eq_ignore_ascii_case("debug"));
    if !modes.iter().any(|m| m == "release") {
        modes.insert(0, "release".into());
    }
    modes
}

pub(super) fn initial_mode() -> String {
    let current = store::hvigor::modes().0;
    if modes().contains(&current) {
        current
    } else {
        "release".into()
    }
}

pub(crate) fn open_release() {
    if store::build_busy() || is_open() {
        return;
    }
    open(Page::Release);
    load_signing(&store::current_project_root());
    let mode = rules::selected_mode();
    state().update(|s| {
        s.release.mode = mode;
        if let Some(p) = s.product() {
            s.release.products = vec![p.name.clone()]
        }
    });
}
pub(crate) fn release_window() -> impl IntoElement {
    window(
        Page::Release,
        "release-app",
        "release.title",
        (704., 540.),
        Lucide::Package,
        body,
    )
}
fn selected() -> String {
    state().with(|s| s.draft.selected_product.clone())
}
fn select(name: String) {
    state().update(|s| {
        if s.release.products == [s.draft.selected_product.clone()] {
            s.release.products.clear()
        }
        if !s.release.products.contains(&name) {
            s.release.products.push(name.clone())
        }
        s.select(name)
    })
}
fn build() {
    // Replacing the actions with progress disposes the button owner synchronously.
    crate::plugins::app_owner().run(start)
}

fn start() {
    if store::build_busy() || running() {
        return;
    }
    if rules::dirty() {
        error(nsh_core::t!("release.pending"));
        return;
    }
    let (id, batch, mode) =
        state().with_untracked(|s| (s.id, s.release.products.clone(), s.release.mode.clone()));
    if batch.is_empty() {
        return error(nsh_core::t!("release.select_product"));
    }
    state().update(|s| {
        s.release.running = true;
        s.failed = false;
        s.message.clear();
    });
    store::release_products(batch, mode, move |result| {
        if state().with_untracked(|s| s.id != id) {
            return;
        }
        state().update(|s| {
            s.release.running = false;
            match result {
                Ok(archives) => s.release.archives = archives,
                Err(message) => {
                    s.failed = true;
                    s.message = message;
                }
            }
        })
    })
}
fn configuration() {
    let product = selected();
    crate::plugins::app_owner().run(|| {
        close();
        open_structure();
        structure::signing_tab();
        state().update(|s| s.select(product));
    });
}
fn running() -> bool {
    state().with(|s| s.release.running)
}
fn finished() -> bool {
    state().with(|s| !s.release.archives.is_empty())
}
fn header(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}
fn muted(value: impl Into<SharedString>) -> impl IntoElement {
    text(value.into())
        .text_size(px(13.))
        .text_color(|| theme().muted_foreground)
}
fn result_value(value: String) -> impl IntoElement {
    text(value.clone())
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .text_size(px(13.))
        .text_color(|| theme().muted_foreground)
        .when(!value.is_empty(), |v| {
            v.tooltip(crate::controls::hint_tooltip_with_max_width(
                SharedString::from(value),
                500.,
            ))
        })
}
fn table() -> View {
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
}
fn targets() -> View {
    table()
        .child(
            row()
                .px_3()
                .h(px(29.))
                .border_b_1()
                .border_color(|| theme().border)
                .child(view().flex_1().child(header("release.module")))
                .child(view().flex_1().child(header("release.target"))),
        )
        .child(dynamic(|| {
            let product = selected();
            store::release_modules()
                .into_iter()
                .map(|module| {
                    let targets = module
                        .targets
                        .iter()
                        .filter(|t| t.applies_to(&product))
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    row()
                        .h(px(29.))
                        .px_3()
                        .child(view().flex_1().child(muted(match module.kind {
                            ModuleKind::Har => format!("{} · HAR", module.name),
                            ModuleKind::Hsp => format!("{} · HSP", module.name),
                            _ => module.name,
                        })))
                        .child(view().flex_1().child(muted(if targets.is_empty() {
                            nsh_core::t!("release.none")
                        } else {
                            targets
                        })))
                        .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn channels() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(header("release.batch"))
        .child(dynamic(|| {
            state()
                .with(|s| {
                    s.draft
                        .products
                        .iter()
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                })
                .into_iter()
                .map(|name| {
                    let label = name.clone();
                    let id = name.clone();
                    crate::controls::labeled_checkbox(
                        move || label.clone().into(),
                        move || state().with(|s| s.release.products.contains(&id)),
                        move |v| {
                            state().update(|s| {
                                s.release.products.retain(|p| p != &name);
                                if v {
                                    s.release.products.push(name.clone())
                                }
                            })
                        },
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn choices() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            row()
                .child(view().flex_1().child(form_row(
                    "release.product",
                    92.,
                    values(
                        "release.product",
                        || {
                            state()
                                .with(|s| s.draft.products.iter().map(|p| p.name.clone()).collect())
                        },
                        selected,
                        select,
                    ),
                )))
                .child(view().w(px(35.)))
                .child(header("release.mode"))
                .child(view().w(px(162.)).child(values(
                    "release.mode",
                    modes,
                    || state().with(|s| s.release.mode.clone()),
                    |mode| state().update(|s| s.release.mode = mode),
                ))),
        )
        .child(header("release.info"))
        .child(form_row(
            "signing.bundle",
            150.,
            text(|| state().with(|s| SharedString::from(s.bundle())))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        ))
        .child(form_row(
            "signing.configs",
            150.,
            row()
                .child(
                    text(|| {
                        state().with(|s| {
                            SharedString::from(
                                s.product()
                                    .and_then(|p| p.config.clone())
                                    .unwrap_or_else(|| nsh_core::t!("signing.none")),
                            )
                        })
                    })
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
                )
                .child(link("signing.structure", configuration)),
        ))
        .child(header("release.targets"))
        .child(targets())
        .child(channels())
        .child(
            text(tr("release.require"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            row()
                .child(link("release.helper", || {
                    rules::open_mode(state().with_untracked(|s| s.release.mode.clone()))
                }))
                .child(link("signing.wizard", || {
                    crate::plugins::app_owner().run(|| {
                        close();
                        open_wizard()
                    })
                })),
        )
}
fn results() -> View {
    view()
        .flex_col()
        .w_full()
        .gap_3()
        .child(header("release.success"))
        .child(dynamic(|| {
            state()
                .with(|s| s.release.archives.clone())
                .into_iter()
                .map(|archive| {
                    let dir = archive.directory.clone();
                    let mut panel = table()
                        .p_3()
                        .gap_2()
                        .child(
                            row()
                                .w_full()
                                .child(result_value(format!(
                                    "{} · {}",
                                    archive.product, archive.bundle
                                )))
                                .child(link("release.reveal", move || {
                                    drop(nsh_core::element::reveal_path(dir.clone()))
                                })),
                        )
                        .child(row().w_full().child(result_value(
                            archive.directory.to_string_lossy().into_owned(),
                        )))
                        .child(row().w_full().child(label("release.permissions")).child(
                            result_value(if archive.permissions.is_empty() {
                                "—".into()
                            } else {
                                archive.permissions.join(", ")
                            }),
                        ));
                    for module in archive.modules {
                        let path = archive.directory.join(&module);
                        let files = archive.mappings.get(&module);
                        let mut line = row().w_full().child(result_value(module));
                        if let Some(files) = files {
                            line = line.child(muted(files.join(" · ")));
                            if files.len() == 2 {
                                line = line.child(link("release.fault", move || {
                                    crate::plugins::app_owner().run(|| {
                                        close();
                                        crate::panels::faultlog::use_release(path.clone())
                                    })
                                }));
                            }
                        }
                        panel = panel.child(line);
                    }
                    panel.into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn body() -> AnyElement {
    view()
        .w_full()
        .flex_1()
        .flex_col()
        .min_h(px(0.))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(
                    view()
                        .w_full()
                        .p_5()
                        .flex_col()
                        .child(when(finished, results).otherwise(|| {
                            when(running, || {
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_3()
                                    .child(header("release.running"))
                                    .child(dynamic(|| {
                                        store::output_logs()
                                            .into_iter()
                                            .rev()
                                            .take(10)
                                            .collect::<Vec<_>>()
                                            .into_iter()
                                            .rev()
                                            .map(|line| muted(line).into_element())
                                            .collect::<Vec<_>>()
                                    }))
                            })
                            .otherwise(choices)
                        })),
                ),
        )
        .child(when(
            || {
                !running()
                    && !finished()
                    && state().with(|s| s.release.products.is_empty() && !s.failed)
            },
            || {
                text(tr("release.select_product"))
                    .test_id("release.select-product")
                    .px_5()
                    .text_size(px(13.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(when(
            || state().with(|s| s.failed),
            || {
                text(|| state().with(|s| SharedString::from(s.message.clone())))
                    .test_id("release.error")
                    .px_5()
                    .text_size(px(13.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(footer().child(view().flex_1()).child(
            when(finished, || primary_button(tr("signing.finish"), close)).otherwise(|| {
                when(running, || {
                    secondary_button(tr("modals.cancel"), store::cancel_active_build)
                        .disabled(store::cancelling)
                })
                .otherwise(|| {
                    row().child(cancel()).child(
                        primary_button(tr("release.build"), build)
                            .test_id("release.build")
                            .disabled(|| {
                                store::build_busy()
                                    || state().with(|s| s.release.products.is_empty())
                            }),
                    )
                })
            }),
        ))
        .into_element()
}
