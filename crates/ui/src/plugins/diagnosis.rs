//! Diagnostics describe the active window's plugin host and installation generation.
use super::controller::{background_task, catalog, mutate, ui_state};
use crate::{
    controls::{primary_button, secondary_button, secondary_icon_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    windows::{tool_window, window_title_bar},
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::plugin::PluginDiagnostic;

#[derive(Clone, Default)]
struct Diagnosis {
    open: bool,
    loading: bool,
    data: Vec<PluginDiagnostic>,
    error: Option<String>,
    request: u64,
    revision: u64,
}
fn state() -> Signal<Diagnosis> {
    crate::projects::local()
}
fn close() {
    state().update(|s| {
        s.open = false;
        s.loading = false;
    })
}
pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}
fn loading() -> bool {
    state().with(|s| s.loading)
}
pub(crate) fn show() {
    if loading() {
        return;
    }
    state().update(|s| {
        s.open = true;
        s.loading = true;
        s.request += 1;
        s.error = None;
    });
    let id = state().with_untracked(|s| s.request);
    background_task(
        |host| Ok(host.diagnostics()),
        move |result| {
            state().update(|s| {
                if s.open && id == s.request {
                    s.loading = false;
                    match result {
                        Ok(data) => {
                            s.revision += 1;
                            s.data = data;
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
            });
        },
    );
}

fn frame(width: f32) -> View {
    let mut c = view()
        .h_full()
        .min_w(px(0.))
        .px_2()
        .justify_center()
        .border_r_1()
        .border_color(|| theme().border);
    if width == 0. {
        c = c.flex_1()
    } else {
        c = c.w(px(width)).flex_shrink_0()
    }
    c
}

fn cell(value: String, width: f32) -> View {
    frame(width)
        .when(!value.trim().is_empty(), |c| {
            c.tooltip(crate::controls::hint_tooltip_with_max_width(
                SharedString::from(value.clone()),
                480.,
            ))
        })
        .child(text(value).truncate().text_size(px(12.5)))
}

fn header(key: &'static str, width: f32) -> View {
    frame(width)
        .tooltip(crate::controls::hint_tooltip(tr(key)))
        .child(text(tr(key)).truncate().text_size(px(12.5)))
}

fn row() -> View {
    view()
        .w_full()
        .h(px(36.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(|| theme().border)
}

#[derive(Clone, PartialEq)]
struct PluginRow {
    name: String,
    id: String,
    version: String,
    error: Option<String>,
    authorized: bool,
    workspace_grants: usize,
    workspace_only: bool,
    generation: u64,
}

fn plugin_row(p: PluginRow, d: Option<PluginDiagnostic>) -> View {
    let label = p.name;
    let id = p.id;
    let stat = |f: fn(&PluginDiagnostic) -> String| d.as_ref().map(f).unwrap_or_else(|| "—".into());
    let error = d
        .as_ref()
        .and_then(|s| s.recent_error.clone())
        .or(p.error)
        .unwrap_or_default();
    let generation = p.generation;
    let action = if p.workspace_only {
        let test_id = format!("plugin-diagnosis-disable-project-{id}");
        secondary_button(tr("plugins.disable_project"), move || {
            let id = id.clone();
            mutate(move |host| host.disable_in_workspace(&id, generation));
        })
        .test_id(&test_id)
        .disabled(|| loading() || super::settings::busy())
        .into_element()
    } else if p.authorized || p.workspace_grants > 0 {
        // Revoking globally (or clearing grants held by other projects) is
        // always labelled with its full scope.
        let test_id = format!("plugin-diagnosis-disable-all-{id}");
        secondary_button(tr("plugins.disable_global"), move || {
            let id = id.clone();
            mutate(move |host| host.set_enabled(&id, false));
        })
        .test_id(&test_id)
        .disabled(|| loading() || super::settings::busy())
        .into_element()
    } else {
        text(tr("plugins.disabled"))
            .text_color(|| theme().muted_foreground)
            .text_size(px(12.))
            .into_element()
    };
    row()
        .child(cell(label, 160.))
        .child(cell(p.version, 90.))
        .child(cell(
            stat(|d| format!("{:.2} ms", d.load_micros as f64 / 1000.)),
            108.,
        ))
        .child(cell(stat(|d| d.timeouts.to_string()), 88.))
        .child(cell(stat(|d| d.traps.to_string()), 76.))
        .child(cell(error, 0.))
        .child(
            view()
                .w(px(190.))
                .items_center()
                .justify_center()
                .child(action),
        )
}

fn table_body() -> impl IntoElement {
    when(
        || catalog().plugins.is_empty(),
        || {
            view()
                .test_id("plugin-diagnosis-empty")
                .w_full()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(|| theme().muted_foreground)
                .child(text(move || {
                    tr(if loading() {
                        "plugins.diagnosis_loading"
                    } else {
                        "maintenance.empty"
                    })()
                }))
        },
    )
    .otherwise(|| {
        scroll()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .child(view().w_full().flex_col().child(each(
                || {
                    let c = catalog();
                    state().with(|s| {
                        c.plugins
                            .iter()
                            .map(|p| {
                                (
                                    (c.generation, s.revision),
                                    PluginRow {
                                        name: p.name.clone(),
                                        id: p.id.clone(),
                                        version: p.version.clone(),
                                        error: p.error.clone(),
                                        authorized: p.authorized,
                                        workspace_grants: p.workspace_grants,
                                        workspace_only: p.workspace_only,
                                        generation: c.generation,
                                    },
                                    s.data.iter().find(|d| d.id == p.id).cloned(),
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                },
                |(generation, p, _)| (*generation, p.id.clone()),
                |item, _| {
                    let (_, p, d) = item.get_untracked();
                    plugin_row(p, d)
                },
            )))
    })
}

fn content() -> View {
    crate::modals::dismiss_on_escape(close);
    let ok = element_ref();
    nsh_core::element::after_render(move || ok.focus());
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Bug,
            tr("maintenance.plugins"),
            None,
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .px(px(22.))
                .pt(px(13.))
                .pb(px(14.))
                .gap(px(16.))
                .child(
                    scroll().horizontal().flex_1().min_h(px(0.)).w_full().child(
                        view()
                            .test_id("plugin-diagnosis-table")
                            .h_full()
                            .min_w(px(852.))
                            .flex_shrink_0()
                            .w_full()
                            .flex_col()
                            .border_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().background)
                            .child(
                                row()
                                    .h(px(25.))
                                    .bg(|| theme().sidebar)
                                    .child(header("maintenance.name", 160.))
                                    .child(header("maintenance.version", 90.))
                                    .child(header("maintenance.load", 108.))
                                    .child(header("maintenance.timeouts", 88.))
                                    .child(header("maintenance.traps", 76.))
                                    .child(header("maintenance.error", 0.))
                                    .child(header("maintenance.operation", 190.)),
                            )
                            .child(table_body()),
                    ),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(|| {
                                state()
                                    .with(|s| s.error.clone())
                                    .or_else(|| ui_state().with(|s| s.error.clone()))
                                    .unwrap_or_default()
                            })
                            .flex_1()
                            .truncate()
                            .text_color(|| theme().destructive),
                        )
                        .child(
                            secondary_icon_button(
                                || {
                                    if loading() {
                                        Lucide::LoaderCircle
                                    } else {
                                        Lucide::RefreshCw
                                    }
                                },
                                tr("maintenance.refresh"),
                                show,
                            )
                            .test_id("plugin-diagnosis-refresh")
                            .disabled(|| loading() || super::settings::busy()),
                        )
                        .child(
                            primary_button(tr("prefs.ok"), close)
                                .min_w(px(72.))
                                .element_ref(&ok)
                                .test_id("plugin-diagnosis-ok"),
                        ),
                ),
        )
}

pub(crate) fn plugin_window() -> impl IntoElement {
    tool_window(
        "plugin-diagnosis",
        WindowKind::Dialog,
        (1000., 500.),
        tr_string("maintenance.plugins"),
        || state().with(|s| s.open),
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Diagnostics() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::button()
                    .test_id("refresh-in-progress")
                    .on_press(|| {
                        state().update(|s| s.loading = true);
                        crate::i18n::apply_locale(crate::i18n::LanguageOption::ZhCn);
                    })
                    .child(text("refresh")),
            )
            .child(view().w_full().flex_1().min_h(px(0.)).child(content()))
    }

    #[test]
    fn empty_diagnosis_uses_the_table_body_and_reacts_to_refresh_and_language() -> Result<(), String>
    {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1000.), px(500.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Diagnostics>())
        })
        .unwrap();
        ui.wait_for("Plugin name")?;
        ui.wait_for("Nothing to show")?;
        let height = |id: &str| -> Result<f32, String> {
            Ok(ui.screen().layout(id)?.unwrap().bounds.size.height.0)
        };
        let header = height("id:plugin-diagnosis-table")? - height("id:plugin-diagnosis-empty")?;
        assert!((24.0..=29.0).contains(&header));
        ui.press("id:refresh-in-progress")?;
        ui.wait_for("插件名称")?;
        ui.wait_for("正在加载插件诊断信息…")?;
        assert!(
            ui.screen()
                .accessibility(Some("id:plugin-diagnosis-refresh"))?
                .unwrap()
                .disabled
        );
        Ok(())
    }
}
