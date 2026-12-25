//! APM reports and mapped stack traces share the device FaultLog frame control.
use super::*;
use cloud::{Report, Trace};
use std::collections::BTreeSet;

const REPORTS: [&str; 5] = [
    "cloud.crash",
    "cloud.oom",
    "cloud.freeze",
    "cloud.leak",
    "cloud.metrics",
];
const RANGES: [&str; 3] = ["cloud.today", "cloud.week", "cloud.month"];
const FILTERS: [&str; 5] = [
    "cloud.versions",
    "cloud.systems",
    "cloud.models",
    "cloud.phones",
    "cloud.releases",
];

fn side() -> View {
    let mut items = col()
        .w_full()
        .gap_1()
        .p_2()
        .child(label(tr("cloud.analyzer")))
        .child(apps())
        .child(caption("cloud.reports"));
    for (i, key) in REPORTS.into_iter().enumerate() {
        items = items.child(
            button()
                .h(px(26.))
                .w_full()
                .flex_row()
                .items_center()
                .px_2()
                .rounded(px(4.))
                .cursor_pointer()
                .selected(move || get(|s| s.category == i))
                .test_id(key)
                .bg(move || item_background(get(|s| s.category == i), false))
                .hover(move |v| v.bg(move || item_background(get(|s| s.category == i), true)))
                .on_press(move || {
                    edit(|s| {
                        s.category = i;
                        s.select_first_fault()
                    });
                })
                .child(
                    text(tr(key))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(move || {
                            if get(|s| s.category == i) {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        }),
                ),
        );
    }
    col()
        .test_id("cloud.categories")
        .size_full()
        .bg(|| theme().sidebar)
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .child(items.child(account()).child(status())),
        )
}
fn range() -> impl IntoElement {
    let mut menu = popup_menu().trigger(
        trigger(|| get(|s| tr(RANGES[s.range()])()))
            .test_id("cloud.days")
            .role(AccessibilityRole::Combobox)
            .tooltip(hint_tooltip(tr("cloud.time_range"))),
    );
    for (i, key) in RANGES.into_iter().enumerate() {
        menu = menu.child(icon_menu_radio_action(
            move || get(|s| s.range() == i),
            tr(key),
            move || {
                edit(|s| s.set_range(i));
            },
        ));
    }
    menu
}
fn filter(i: usize, key: &'static str) -> impl IntoElement {
    dynamic(move || {
        let mut menu = popup_menu().trigger(
            trigger(move || {
                get(|s| {
                    if s.filters[i].is_empty() {
                        tr(key)()
                    } else {
                        s.filters[i].clone().into()
                    }
                })
            })
            .role(AccessibilityRole::Combobox)
            .max_w(px(180.))
            .tooltip(hint_tooltip(tr(key)))
            .disabled(move || {
                get(|s| s.app.is_none() || (s.faults.rows().is_empty() && s.filters[i].is_empty()))
            }),
        );
        menu = menu.child(icon_menu_radio_action(
            move || get(|s| s.filters[i].is_empty()),
            tr(key),
            move || {
                edit(|s| {
                    s.filters[i].clear();
                    s.select_first_fault()
                })
            },
        ));
        let values = get(|s| {
            s.faults
                .rows()
                .iter()
                .map(|f| cloud::properties(f)[i])
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        });
        for v in values {
            let expected = v.clone();
            menu = menu.child(icon_menu_radio_action(
                move || get(|s| s.filters[i] == expected),
                v.clone(),
                move || {
                    edit(|s| {
                        s.filters[i].clone_from(&v);
                        s.select_first_fault()
                    })
                },
            ));
        }
        menu
    })
}
fn selectors() -> View {
    let mut strip = row().flex_wrap();
    for (i, key) in FILTERS.into_iter().enumerate() {
        strip = strip.child(filter(i, key));
    }
    strip
}
fn filters() -> View {
    row()
        .min_h(px(42.))
        .px_2()
        .py_1()
        .flex_wrap()
        .border_b_1()
        .border_color(|| theme().border)
        .child(range())
        .child(when(|| get(|s| !s.showing_metrics()), selectors))
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("cloud.refresh"),
                || false,
                cloud::reports,
            )
            .disabled(no_app)
            .test_id("cloud.refresh"),
        )
}
fn report_message<T>(report: &Report<T>, has_app: bool) -> View {
    let pane = col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .p_3()
        .gap_2()
        .items_center()
        .justify_center();
    match report {
        Report::Unrequested if !has_app => pane.child(caption("cloud.select_app")),
        Report::Unrequested | Report::Loading => pane
            .test_id("cloud.report-loading")
            .child(crate::controls::spinner_icon(16., || color(theme().ring))),
        Report::Failed(message) => {
            let message = message.clone();
            pane.test_id("cloud.report-error")
                .child(super::super::error_banner(move || {
                    SharedString::from(message.clone())
                }))
                .child(
                    secondary_button(tr("cloud.retry"), cloud::reports)
                        .test_id("cloud.retry")
                        .disabled(no_app),
                )
        }
        Report::Ready(_) => pane.child(caption("cloud.empty")),
    }
}
fn fault_fields(fields: &[&str]) -> String {
    fields
        .iter()
        .map(|field| field.trim())
        .filter(|field| !field.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn faults() -> View {
    let items = get(|s| {
        let category = tr_string(REPORTS[s.category])();
        s.faults
            .rows()
            .iter()
            .enumerate()
            .filter(|(_, f)| s.matches(f))
            .map(|(i, f)| {
                let title = if f.title.trim().is_empty() {
                    fault_fields(&[&category, &f.fingerprint])
                } else {
                    f.title.clone()
                };
                (i, title, f.timestamp.clone(), s.selected_fault == Some(i))
            })
            .collect::<Vec<_>>()
    });
    if items.is_empty() {
        return get(|s| report_message(&s.faults, s.app.is_some()));
    }
    let mut list = col().w_full().p_3();
    for (index, title, time, selected) in items {
        let tooltip = SharedString::from(title.clone());
        let mut item = button()
            .test_id(&format!("cloud.report.{index}"))
            .w_full()
            .h(px(58.))
            .flex_shrink_0()
            .px_2()
            .pt_1()
            .pb_2()
            .border_b_1()
            .border_color(|| theme().border)
            .rounded(px(if selected { 8. } else { 0. }))
            .cursor_pointer()
            .selected(move || selected)
            .tooltip(hint_tooltip(tooltip))
            .flex_col()
            .justify_between()
            .bg(move || item_background(selected, false))
            .hover(move |s| {
                s.bg(move || item_background(selected, true))
                    .rounded(px(8.))
            })
            .on_press(move || cloud::inspect(index))
            .child(
                text(title)
                    .text_size(px(13.))
                    .w_full()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(move || {
                        if selected {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
            );
        if !time.trim().is_empty() {
            item = item.child(text(time).text_size(px(12.)).text_color(move || {
                if selected {
                    theme().sidebar_primary_foreground.opacity(0.85)
                } else {
                    theme().muted_foreground
                }
            }));
        }
        list = list.child(item);
    }
    col()
        .flex_1()
        .child(scroll().flex_1().min_h(px(0.)).child(list))
}
fn detail() -> View {
    let Some((fault, trace, category)) = get(|s| {
        s.selected_fault
            .and_then(|i| s.faults.rows().get(i).cloned())
            .map(|f| (f, s.trace.clone(), s.category))
    }) else {
        return get(|s| match &s.faults {
            Report::Ready(rows) if rows.iter().any(|f| s.matches(f)) => col().flex_1(),
            Report::Failed(_) => col().flex_1(),
            _ => report_message(&s.faults, s.app.is_some()),
        });
    };
    let title = if fault.title.trim().is_empty() {
        tr_string(REPORTS[category])()
    } else {
        fault.title
    };
    let fields = fault_fields(&[&fault.fingerprint, &fault.timestamp, &fault.app_version]);
    let mut info = col().p_2().gap_1().w_full().min_w(px(0.)).child(
        text(title)
            .w_full()
            .min_w(px(0.))
            .text_size(px(12.5))
            .text_color(|| theme().foreground),
    );
    if !fields.is_empty() {
        info = info.child(
            text(fields)
                .w_full()
                .min_w(px(0.))
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        );
    }
    let (symbolicated, has_map) = get(|s| (s.symbolicated, s.mapping.is_some()));
    let mut modes = row().flex_wrap().gap_1();
    for (key, mapped) in [("cloud.raw", false), ("cloud.symbolicated", true)] {
        modes = modes.child(crate::controls::tab_item(
            tr(key),
            move || get(|s| s.symbolicated == mapped),
            move || edit(|s| s.show_stack(mapped)),
        ));
    }
    if symbolicated && has_map {
        modes = modes.child(mappings());
    }
    info = info.child(modes);
    if symbolicated && !has_map {
        info = info.child(caption("cloud.no_mapping"));
    }
    let mut show_raw = true;
    match trace {
        Trace::Idle => {}
        Trace::Loading(_) => {
            info = info.child(
                row()
                    .justify_center()
                    .gap_2()
                    .child(crate::controls::spinner_icon(16., || color(theme().ring)))
                    .child(
                        secondary_button(tr("modals.cancel"), cloud::cancel_trace)
                            .test_id("cloud.trace-cancel"),
                    ),
            );
        }
        Trace::Failed(message) => {
            info = info.child(
                view()
                    .w_full()
                    .min_w(px(0.))
                    .child(super::super::error_banner(move || {
                        SharedString::from(message.clone())
                    })),
            )
        }
        Trace::Ready(trace) => {
            show_raw = trace.frames.is_empty();
            for warning in trace.warnings {
                info = info.child(label(warning))
            }
            for (i, frame) in trace.frames.into_iter().enumerate() {
                info = info.child(super::super::faultlog::frame_row(frame, i));
            }
        }
    }
    if show_raw && !fault.stack.trim().is_empty() {
        info = info.child(super::code_output("cloud.stack", move || {
            fault.stack.clone()
        }));
    }
    col()
        .flex_1()
        .child(scroll().flex_1().min_h(px(0.)).child(info))
}
fn reports() -> View {
    let list = col()
        .size_full()
        .test_id("cloud.report-list")
        .child(
            view().w_full().p_2().child(
                text_field()
                    .w_full()
                    .test_id("cloud.fingerprint")
                    .placeholder(tr_string("cloud.fingerprint"))
                    .value(|| get(|s| s.search.clone()))
                    .on_change(|v: &str| {
                        edit(|s| {
                            s.search = v.into();
                            s.select_first_fault()
                        })
                    }),
            ),
        )
        .child(dynamic(faults));
    let dashboard = dynamic(|| {
        let rows = get(|s| {
            s.faults
                .rows()
                .iter()
                .filter(|f| s.matches(f))
                .cloned()
                .collect::<Vec<_>>()
        });
        let days = get(|s| [1, 7, 30][s.range()]);
        if rows.is_empty() {
            return col().into_element();
        }
        super::charts::faults_dashboard(&rows, days).into_element()
    });
    col()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .child(
            scroll()
                .w_full()
                .max_h(px(250.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| theme().border)
                .child(dashboard),
        )
        .child(
            view().flex_1().min_h(px(0.)).w_full().child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .size(Some(px(250.)))
                            .min_size(px(134.))
                            .child(list),
                    )
                    .child(
                        resizable_panel()
                            .min_size(px(190.))
                            .child(col().size_full().child(dynamic(detail))),
                    ),
            ),
        )
}
fn metrics() -> View {
    let data = get(|s| s.metrics.rows().to_vec());
    if data.is_empty() {
        return get(|s| report_message(&s.metrics, s.app.is_some()));
    }
    let dashboard = dynamic(move || {
        let rows = get(|s| s.metrics.rows().to_vec());
        let days = get(|s| [1, 7, 30][s.range()]);
        super::charts::metrics_dashboard(&rows, days).into_element()
    });
    let mut list = col().w_full().p_2().gap_1().test_id("cloud.metric-list");
    for m in data {
        list = list.child(
            row()
                .min_h(px(28.))
                .justify_between()
                .gap_2()
                .px_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    text(m.name)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                )
                .child(label(format!("{} {}", m.value, m.unit)))
                .child(label(m.timestamp)),
        );
    }
    col()
        .flex_1()
        .min_h(px(0.))
        .child(
            scroll()
                .w_full()
                .max_h(px(280.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(|| theme().border)
                .child(dashboard),
        )
        .child(scroll().flex_1().min_h(px(0.)).child(list))
}
pub(crate) fn analyzer() -> View {
    col()
        .size_full()
        .test_id("cloud.analyzer")
        .child(
            super::super::tool_header()
                .justify_between()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::super::panel_title(BottomTab::Operation))
                .child(super::super::hide_tool()),
        )
        .child(when(cloud::configured, analysis_panels).otherwise(|| {
            col()
                .size_full()
                .flex_1()
                .items_center()
                .justify_center()
                .child(col().w_full().max_w(px(360.)).p_3().child(setup()))
        }))
}

fn analysis_panels() -> View {
    col().flex_1().w_full().bg(|| theme().background).child(
        h_resizable()
            .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
            .child(
                resizable_panel()
                    .size(Some(px(250.)))
                    .min_size(px(150.))
                    .child(side()),
            )
            .child(
                resizable_panel().min_size(px(324.)).child(
                    col()
                        .size_full()
                        .child(filters())
                        .child(when(|| get(|s| !s.showing_metrics()), reports))
                        .child(when(|| get(|s| s.showing_metrics()), || dynamic(metrics))),
                ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::point;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn Operation() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        col().size_full().child(analysis_panels())
    }

    #[component]
    fn UntitledReport() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        edit(|s| {
            s.category = 2;
            s.faults = Report::Ready(vec![Fault {
                kind: "ANR".into(),
                fingerprint: "abcd".into(),
                app_version: "1".into(),
                ..Default::default()
            }]);
            s.selected_fault = Some(0);
        });
        col().size_full().child(reports())
    }

    #[test]
    fn untitled_fault_shows_category_and_fingerprint_without_empty_fields() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UntitledReport>());
        config.viewport = Size::new(px(800.), px(360.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("APP Freeze · abcd")?;
        app.wait_for("APP Freeze")?;
        app.wait_for("abcd · 1")
    }

    #[component]
    fn Unconfigured() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        col()
            .size_full()
            .child(view().w_full().h(px(280.)).child(analyzer()))
            .child(super::super::sidebar())
    }

    #[test]
    fn unconfigured_panels_keep_local_tools_and_hide_remote_actions() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Unconfigured>());
        config.viewport = Size::new(px(900.), px(740.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:cloud.explorer")?;
        assert_eq!(app.screen().count("id:agc.guidance")?, 2);
        for id in [
            "cloud.categories",
            "cloud.apps",
            "cloud.deploy",
            "cloud.connect",
            "cloud.fingerprint",
        ] {
            assert_eq!(app.screen().count(&format!("id:{id}"))?, 0);
        }
        Ok(())
    }

    #[component]
    fn Requestor() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        super::super::requestor()
    }

    fn width(app: &Headless, selector: &str) -> Result<Points, String> {
        Ok(app.screen().layout(selector)?.unwrap().bounds.size.width)
    }

    #[test]
    fn reports_resize_independently_and_metrics_has_one_divider() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Operation>());
        config.viewport = Size::new(px(1120.), px(440.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable >> nth=1")?;
        let side = width(&app, "id:cloud.categories")?;
        let reports = width(&app, "id:cloud.report-list")?;
        for index in 0..2 {
            app.drag(
                &format!("role:adjustable >> nth={index}"),
                point(px(-45.), px(0.)),
                Default::default(),
            )?;
        }
        assert!(width(&app, "id:cloud.categories")? < side);
        assert!(width(&app, "id:cloud.report-list")? < reports);
        app.press("id:cloud.metrics")?;
        assert_eq!(app.screen().count("role:adjustable")?, 1);
        app.press("id:cloud.crash")?;
        app.wait_for("id:cloud.fingerprint")
    }

    #[test]
    fn request_and_response_share_the_available_width() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Requestor>());
        config.viewport = Size::new(px(820.), px(320.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable")?;
        let before = width(&app, "id:cloud.response-pane")?;
        app.drag(
            "role:adjustable",
            point(px(50.), px(0.)),
            Default::default(),
        )?;
        assert!(width(&app, "id:cloud.response-pane")? < before);
        app.wait_for("id:cloud.body")
    }
}
