//! Tools → MCP Server → Exposed Tools.
use super::*;
use crate::controls::button;
use crate::{
    controls::{labeled_checkbox, option_checkbox, state_checkbox},
    store::mcp as model,
};
use nsh_core::Checked;
use open_deveco_core::mcp::{Outcome, Tool, Transport};

fn col() -> nsh_core::prelude::View {
    view().w_full().min_w(px(0.)).flex_col().gap_2()
}
fn row() -> nsh_core::prelude::View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
}
fn note(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(12.5))
        .text_color(|| theme().muted_foreground)
}
fn enabled() -> bool {
    model::draft(|s| s.enabled)
}
fn copy_button(
    key: &'static str,
    client: &'static str,
    mode: Transport,
    copied: Signal<bool>,
) -> impl IntoElement {
    secondary_button(tr(key), move || copied.set(model::copy(client, mode)))
        .disabled(|| model::active_port().is_none() || model::changed())
        .style_when(
            || model::active_port().is_none() || model::changed(),
            |s| s.opacity(0.5),
        )
}

pub(super) fn tools() -> impl IntoElement {
    col()
        .child(secondary_button(tr("vision.save"), || {
            store::select_settings_page(SettingsPage::ActionsOnSave)
        }))
        .child(secondary_button(tr("mcp.title"), || {
            store::select_settings_page(SettingsPage::Mcp)
        }))
}

pub(super) fn settings() -> impl IntoElement {
    let copied = signal(false);
    let clients = model::service().map(|s| s.clients()).unwrap_or_default();
    let list = clients
        .iter()
        .map(|c| format!("• {c}"))
        .collect::<Vec<_>>()
        .join("\n");
    let available =
        store::current_screen() == store::AppScreen::Workspace && model::service().is_some();
    let mut body = col().gap_3();
    if available {
        body = body.child(option_checkbox("mcp.enable", enabled, |v| {
            model::edit(|s| s.enabled = v)
        }));
    } else {
        body = body.child(note(tr("mcp.project")));
    }
    body.child(note(tr("mcp.about")))
        .child(when(
            || !enabled(),
            move || {
                let mut info = col();
                if !list.is_empty() {
                    info = info
                        .child(note(tr("mcp.detected")))
                        .child(note(list.clone()));
                }
                info
            },
        ))
        .child(when(enabled, move || {
            let mut detected = col();
            for &client in &clients {
                let format = if client == "Claude App" {
                    Transport::Stdio
                } else {
                    Transport::Http
                };
                detected = detected.child(
                    row()
                        .child(text(client).flex_1().text_size(px(13.)))
                        .child(copy_button("mcp.copy", client, format, copied)),
                );
            }
            if clients.is_empty() {
                detected = detected.child(note(tr("mcp.no_clients")));
            }
            let mut permissions = col().child(note(tr("mcp.confirm_hint")));
            if let Some(service) = model::service() {
                for tool in service.tools().into_iter().filter(|t| t.requires_approval) {
                    permissions = permissions.child(when(
                        move || model::draft(|s| !s.hidden.contains(tool.name)),
                        move || {
                            labeled_checkbox(
                                move || tool.name.into(),
                                move || model::draft(|s| s.allow.contains(tool.name)),
                                move |v| {
                                    model::edit(|s| {
                                        if v {
                                            s.allow.insert(tool.name.into());
                                        } else {
                                            s.allow.remove(tool.name);
                                        }
                                    })
                                },
                            )
                        },
                    ));
                }
            }
            col()
                .gap_3()
                .child(
                    row()
                        .child(text(tr("mcp.port")).text_size(px(13.)))
                        .child(
                            text_field()
                                .w(px(92.))
                                .value(model::port)
                                .on_change(model::set_port)
                                .test_id("mcp-port"),
                        )
                        .child(note(|| {
                            model::active_port().map_or_else(
                                || nsh_core::t!("mcp.apply_hint"),
                                |port| format!("http://127.0.0.1:{port}/mcp"),
                            )
                        })),
                )
                .child(group("mcp.clients", detected))
                .child(group(
                    "mcp.manual",
                    col().child(note(tr("mcp.copy_hint"))).child(
                        row()
                            .flex_wrap()
                            .child(copy_button("mcp.stdio", "", Transport::Stdio, copied))
                            .child(copy_button("mcp.http", "", Transport::Http, copied))
                            .child(when(
                                move || copied.get() && !model::changed(),
                                || note(tr("mcp.copied")),
                            )),
                    ),
                ))
                .child(group("mcp.confirm", permissions))
        }))
        .child(group(
            "mcp.audit",
            note(|| {
                let events = model::audit();
                if events.is_empty() {
                    return nsh_core::t!("mcp.empty");
                }
                events
                    .into_iter()
                    .rev()
                    .map(|a| {
                        let result = nsh_core::t!(match a.outcome {
                            Outcome::Succeeded => "mcp.ok",
                            Outcome::Failed => "mcp.failed",
                            Outcome::Denied => "mcp.denied",
                        });
                        format!(
                            "{}({})   ·   {} ms   ·   {result}",
                            a.tool, a.arguments, a.elapsed_ms
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }),
        ))
}

fn exposure(tools: &[Tool], settings: &open_deveco_core::mcp::Settings) -> Checked {
    match tools
        .iter()
        .filter(|t| !settings.hidden.contains(t.name))
        .count()
    {
        0 => Checked::False,
        n if n == tools.len() => Checked::True,
        _ => Checked::Mixed,
    }
}

fn toggle(tools: &[Tool], expose: bool) {
    if !enabled() {
        return;
    }
    model::edit(|s| {
        for tool in tools {
            if expose {
                s.hidden.remove(tool.name);
            } else {
                s.hidden.insert(tool.name.into());
                s.allow.remove(tool.name);
            }
        }
    })
}

pub(super) fn exposed() -> impl IntoElement {
    let list = model::service().map(|h| h.tools()).unwrap_or_default();
    let mut table = col()
        .gap_1()
        .style_when(|| !enabled(), |s| s.opacity(0.56))
        .child(
            row()
                .child(text(tr("mcp.name")).w(px(260.)).text_size(px(13.)))
                .child(text(tr("mcp.description")).text_size(px(13.))),
        );
    for tools in list.chunk_by(|a, b| a.group == b.group) {
        let group = tools[0].group;
        let checked = tools.to_vec();
        let selected = checked.clone();
        let expanded = signal(true);
        let heading = row()
            .h(px(27.))
            .bg(|| theme().sidebar)
            .child(
                button()
                    .size(px(18.))
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .accessibility_label(crate::controls::disclosure_label(group))
                    .expanded(move || Some(expanded.get()))
                    .on_press(move || expanded.update(|v| *v = !*v))
                    .child(lucide_icon(
                        move || {
                            if expanded.get() {
                                Lucide::ChevronDown
                            } else {
                                Lucide::ChevronRight
                            }
                        },
                        14.,
                        || color(theme().muted_foreground),
                    )),
            )
            .child(state_checkbox(
                move || group.into(),
                move || model::draft(|s| exposure(&checked, s)),
                || !enabled(),
                move |v| toggle(&selected, v),
            ));
        let members = tools.to_vec();
        table = table.child(heading).child(when(
            move || expanded.get(),
            move || {
                let mut body = col().gap_1();
                for &tool in &members {
                    let name = tool.name;
                    body = body.child(
                        row()
                            .min_h(px(23.))
                            .child(view().w(px(260.)).pl(px(42.)).child(state_checkbox(
                                move || name.into(),
                                move || model::draft(|s| exposure(&[tool], s)),
                                || !enabled(),
                                move |v| toggle(&[tool], v),
                            )))
                            .child(view().flex_1().min_w(px(0.)).child(note(move || {
                                nsh_core::t!(format!("mcp.tool_{name}").as_str())
                            }))),
                    );
                }
                body
            },
        ));
    }
    table
}

pub(crate) fn approval_open() -> bool {
    model::approval().is_some()
}

pub(crate) fn approval_window() -> impl IntoElement {
    tool_window(
        "mcp-approval",
        WindowKind::Dialog,
        (640., 380.),
        tr_string("mcp.approval"),
        || model::approval().is_some(),
        |open| {
            if !open && let Some(p) = model::approval() {
                model::decide(p.id, false)
            }
        },
        || {
            crate::modals::dismiss_on_escape(|| {
                if let Some(p) = model::approval() {
                    model::decide(p.id, false)
                }
            });
            each(
                || model::approval().into_iter().collect::<Vec<_>>(),
                |request| request.id,
                |request, _| {
                    let request = request.get_untracked();
                    let id = request.id;
                    let title = request.tool;
                    let details = request.details;
                    col()
                        .h_full()
                        .bg(|| theme().background)
                        .child(window_title_bar(
                            Lucide::ShieldCheck,
                            tr("mcp.approval"),
                            None,
                        ))
                        .child(
                            col()
                                .px_4()
                                .child(
                                    text(title)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(15.)),
                                )
                                .child(note(store::current_project_root().display().to_string()))
                                .child(note(tr("mcp.warning"))),
                        )
                        .child(
                            scroll()
                                .w_full()
                                .flex_1()
                                .min_h(px(0.))
                                .child(text(details).px_4().text_size(px(13.))),
                        )
                        .child(
                            row()
                                .justify_end()
                                .p_3()
                                .child(
                                    secondary_button(tr("mcp.allow"), move || {
                                        model::decide(id, true)
                                    })
                                    .test_id("mcp-allow"),
                                )
                                .child(
                                    primary_button(tr("mcp.deny"), move || {
                                        model::decide(id, false)
                                    })
                                    .test_id("mcp-deny"),
                                ),
                        )
                },
            )
        },
    )
}

#[test]
fn mcp_toolset_distinguishes_partial_visibility_from_hidden() {
    let tools = ["search_text", "search_regex"].map(|name| Tool {
        group: "SearchToolset",
        name,
        requires_approval: false,
    });
    let mut settings = open_deveco_core::mcp::Settings::default();
    assert_eq!(exposure(&tools, &settings), Checked::True);
    settings.hidden.insert(tools[0].name.into());
    assert_eq!(exposure(&tools, &settings), Checked::Mixed);
    settings.hidden.insert(tools[1].name.into());
    assert_eq!(exposure(&tools, &settings), Checked::False);
}
