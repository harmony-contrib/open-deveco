//! Tools → MCP Server → Exposed Tools.
use super::*;
use crate::controls::button;
use crate::{
    controls::{hint_tooltip, labeled_checkbox, option_checkbox, state_checkbox},
    store::mcp::{self as model, CopyState, CopyTarget},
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
        .whitespace_normal()
        .text_color(|| theme().muted_foreground)
}
fn enabled() -> bool {
    model::draft(|s| s.enabled)
}
fn copy_button(
    key: &'static str,
    client: &'static str,
    mode: Transport,
    target: CopyTarget,
) -> nsh_base::ButtonElement {
    let copy_disabled = || model::active_port().is_none() || model::changed();
    secondary_button(tr(key), move || {
        let _ = model::copy(client, mode, target);
    })
    .tooltip(hint_tooltip(move || {
        if copy_disabled() {
            SharedString::from(nsh_core::t!("mcp.apply_hint"))
        } else {
            SharedString::from(nsh_core::t!(key))
        }
    }))
    .disabled(copy_disabled)
}

fn copy_status(status: impl Fn() -> CopyState + Copy + 'static) -> impl IntoElement {
    when(
        move || status() != CopyState::None,
        move || {
            text(move || match status() {
                CopyState::Current => SharedString::from(nsh_core::t!("mcp.copied")),
                CopyState::Stale => SharedString::from(nsh_core::t!("mcp.recopy")),
                CopyState::None => SharedString::default(),
            })
            .text_size(px(12.5))
            .text_color(move || match status() {
                CopyState::Stale => crate::theme::warning(),
                CopyState::Current | CopyState::None => theme()
                    .color("accessible-success")
                    .unwrap_or_else(crate::theme::success),
            })
            .flex_shrink_0()
        },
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
                        .child(
                            text(client)
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(13.))
                                .text_color(|| theme().foreground),
                        )
                        .child(copy_status(move || {
                            model::copy_state_for(CopyTarget::Client(client))
                        }))
                        .child(
                            copy_button("mcp.copy", client, format, CopyTarget::Client(client))
                                .test_id(&format!("mcp-copy-client-{client}")),
                        ),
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
            let port_error = || model::port_invalid() || model::error().is_some();
            col()
                .gap_3()
                .child(
                    col()
                        .gap_1()
                        .child(
                            row()
                                .child(
                                    text(tr("mcp.port"))
                                        .text_size(px(13.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text_field()
                                        .w(px(92.))
                                        .value(model::port)
                                        .on_change(model::set_port)
                                        .style_when(port_error, |s| {
                                            s.border_color(|| theme().destructive)
                                        })
                                        .hover(move |s| {
                                            s.border_color(move || {
                                                if port_error() {
                                                    theme().destructive
                                                } else {
                                                    theme().ring.opacity(0.65)
                                                }
                                            })
                                        })
                                        .test_id("mcp-port"),
                                )
                                .child(view().flex_1().min_w(px(0.)).child(note(|| {
                                    model::active_port().map_or_else(
                                        || nsh_core::t!("mcp.apply_hint"),
                                        |port| format!("http://127.0.0.1:{port}/mcp"),
                                    )
                                }))),
                        )
                        .child(when(port_error, || {
                            text(|| {
                                if model::port_invalid() {
                                    nsh_core::t!("mcp.port_error").into()
                                } else {
                                    model::error().unwrap_or_default()
                                }
                            })
                            .test_id("mcp-error")
                            .text_size(px(12.))
                            .whitespace_normal()
                            .text_color(|| theme().destructive)
                        })),
                )
                .child(group("mcp.clients", detected))
                .child(group(
                    "mcp.manual",
                    col()
                        .child(note(tr("mcp.copy_hint")))
                        .child(
                            row()
                                .flex_wrap()
                                .child(
                                    copy_button(
                                        "mcp.stdio",
                                        "",
                                        Transport::Stdio,
                                        CopyTarget::Stdio,
                                    )
                                    .test_id("mcp-copy-stdio"),
                                )
                                .child(
                                    copy_button("mcp.http", "", Transport::Http, CopyTarget::Http)
                                        .test_id("mcp-copy-http"),
                                )
                                .child(copy_status(model::manual_copy_state)),
                        )
                        .child(when(
                            || model::active_port().is_some() && model::changed(),
                            || {
                                view()
                                    .test_id("mcp-apply-hint")
                                    .child(note(tr("mcp.apply_hint")))
                            },
                        )),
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
    let mut table = col().gap_1().child(
        row()
            .child(
                text(tr("mcp.name"))
                    .w(px(260.))
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(tr("mcp.description"))
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
            ),
    );
    for tools in list.chunk_by(|a, b| a.group == b.group) {
        let group = tools[0].group;
        let checked = tools.to_vec();
        let selected = checked.clone();
        let expanded = signal(true);
        let heading = row()
            .min_h(px(27.))
            .py_0p5()
            .px_1()
            .rounded(px(4.))
            .bg(|| theme().muted)
            .child(
                button()
                    .size(px(18.))
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .cursor_pointer()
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
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .style_when(|| !enabled(), |s| s.opacity(0.56))
                                    .child(note(move || {
                                        nsh_core::t!(format!("mcp.tool_{name}").as_str())
                                    })),
                            ),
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
                                        .text_size(px(15.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(note(store::current_project_root().display().to_string()))
                                .child(note(tr("mcp.warning"))),
                        )
                        .child(
                            scroll().w_full().flex_1().min_h(px(0.)).child(
                                text(details)
                                    .px_4()
                                    .text_size(px(13.))
                                    .whitespace_normal()
                                    .text_color(|| theme().foreground),
                            ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;

    #[component]
    fn McpSettingsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        model::test_support::prepare_test_workspace(std::path::PathBuf::from("/samples/Mercury"));
        store::open_preferences();
        store::select_settings_page(SettingsPage::Mcp);
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .child(
                        secondary_button("Reopen MCP", || {
                            store::open_preferences();
                            store::select_settings_page(SettingsPage::Mcp);
                        })
                        .test_id("reopen-mcp"),
                    )
                    .child(
                        secondary_button("Open Exposed", || {
                            store::open_preferences();
                            store::select_settings_page(SettingsPage::Exposed);
                        })
                        .test_id("open-exposed"),
                    )
                    .child(
                        secondary_button("Stop MCP", || {
                            model::test_support::stop_server();
                        })
                        .test_id("stop-mcp"),
                    )
                    .child(text(|| {
                        format!(
                            "modal={} enabled={} port={} active={:?}",
                            store::show_settings_modal(),
                            model::draft(|s| s.enabled),
                            model::port(),
                            model::active_port()
                        )
                    })),
            )
            .child(view().flex_1().min_h(px(0.0)).w_full().child(when(
                store::show_settings_modal,
                super::settings_window_content,
            )))
    }

    #[test]
    fn occupied_port_failure_and_cancel_preserve_working_server_in_settings_ui()
    -> Result<(), String> {
        let blocker = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let occupied = blocker.local_addr().unwrap().port();
        let p1 = model::test_support::free_loopback_port();
        let mut p2 = model::test_support::free_loopback_port();
        while p2 == p1 || p2 == occupied {
            p2 = model::test_support::free_loopback_port();
        }

        let _guard = model::test_support::install_test_service(Arc::new(
            model::test_support::MockLoopbackService::default(),
        ));
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<McpSettingsFixture>());
        config.viewport = Size::new(px(1080.), px(760.));
        let mut app = Headless::start(config).expect("mcp settings fixture");

        app.wait_for("Enable MCP Server")?;
        app.press("Enable MCP Server")?;
        app.wait_for("id:mcp-port")?;
        app.wait_for("Apply changes before copying a configuration.")?;
        assert!(!app.screen().enabled("id:mcp-copy-http")?);

        app.clear("id:mcp-port")?;
        app.type_text("id:mcp-port", &p1.to_string())?;
        app.press("id:settings-apply")?;
        app.wait_for(&format!("text:http://127.0.0.1:{p1}/mcp"))?;
        app.wait_for(&format!(
            "modal=true enabled=true port={p1} active=Some({p1})"
        ))?;
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, p1)).is_ok());
        assert!(app.screen().enabled("id:mcp-copy-http")?);

        // Copy config on the active session.
        app.press("id:mcp-copy-http")?;
        app.wait_for("Copied")?;

        // Switching to an occupied port fails without stopping the active listener.
        app.clear("id:mcp-port")?;
        app.type_text("id:mcp-port", &occupied.to_string())?;
        app.wait_for_gone("Copied", Duration::from_secs(1))?;
        assert!(!app.screen().enabled("id:mcp-copy-http")?);
        app.wait_for(&format!("text:http://127.0.0.1:{p1}/mcp"))?;

        app.press("id:settings-apply")?;
        app.wait_for("id:mcp-error")?;
        app.wait_for(&format!("text:http://127.0.0.1:{p1}/mcp"))?;
        app.wait_for(&format!(
            "modal=true enabled=true port={occupied} active=Some({p1})"
        ))?;
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, p1)).is_ok(),
            "old MCP server must remain reachable when Apply fails on an occupied port"
        );

        // Cancel restores saved enabled state and real port, keeping old server alive.
        app.press("id:settings-cancel")?;
        app.wait_for_gone("id:mcp-port", Duration::from_secs(1))?;
        app.wait_for(&format!(
            "modal=false enabled=true port={p1} active=Some({p1})"
        ))?;
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, p1)).is_ok());

        app.press("id:reopen-mcp")?;
        app.wait_for(&format!("text:http://127.0.0.1:{p1}/mcp"))?;
        let p1_text = p1.to_string();
        assert_eq!(
            app.screen().input_text("id:mcp-port")?,
            Some(p1_text.as_str())
        );
        assert_eq!(app.screen().count("id:mcp-error")?, 0);
        assert!(app.screen().enabled("id:mcp-copy-http")?);

        // Copy again, validate invalid port feedback, then cleanly switch to free port p2.
        app.press("id:mcp-copy-http")?;
        app.wait_for("Copied")?;
        app.clear("id:mcp-port")?;
        app.type_text("id:mcp-port", "0")?;
        app.wait_for("Enter a port from 1 to 65535.")?;

        app.clear("id:mcp-port")?;
        app.type_text("id:mcp-port", &p2.to_string())?;
        app.wait_for_gone("id:mcp-error", Duration::from_secs(1))?;
        app.press("id:settings-apply")?;
        app.wait_for(&format!("text:http://127.0.0.1:{p2}/mcp"))?;
        app.wait_for(&format!(
            "modal=true enabled=true port={p2} active=Some({p2})"
        ))?;
        assert!(
            app.screen().texts().iter().all(|t| *t != "Copied"),
            "stale Copied status must not reappear after restarting on a new port"
        );
        app.wait_for("Server restarted — copy updated configuration.")?;
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, p2)).is_ok());
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, p1)).is_err());

        app.press("id:mcp-copy-http")?;
        app.wait_for("Copied")?;
        app.wait_for_gone(
            "Server restarted — copy updated configuration.",
            Duration::from_secs(1),
        )?;

        app.press("id:stop-mcp")?;
        drop(blocker);
        Ok(())
    }

    #[test]
    fn copy_indicator_clears_and_prompts_recopy_across_restarts_and_page_switches()
    -> Result<(), String> {
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let p1 = model::test_support::free_loopback_port();
            let mut p2 = model::test_support::free_loopback_port();
            while p2 == p1 {
                p2 = model::test_support::free_loopback_port();
            }

            let _guard = model::test_support::install_test_service(Arc::new(
                model::test_support::MockLoopbackService::default(),
            ));
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<McpSettingsFixture>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1080.), px(760.));
            let mut app = Headless::start(config).expect("mcp copy parity fixture");

            app.wait_for("Enable MCP Server")?;
            app.press("Enable MCP Server")?;
            app.wait_for("id:mcp-port")?;

            // Port input shows distinct hover border feedback across Light/Dark themes.
            let port_idle_border = app
                .screen()
                .view_style("id:mcp-port")?
                .unwrap()
                .border_colors;
            app.hover("id:mcp-port")?;
            let port_hover_border = app
                .screen()
                .view_style("id:mcp-port")?
                .unwrap()
                .border_colors;
            assert_ne!(port_idle_border, port_hover_border);

            app.clear("id:mcp-port")?;
            app.type_text("id:mcp-port", &p1.to_string())?;
            app.press("id:settings-apply")?;
            app.wait_for(&format!("text:http://127.0.0.1:{p1}/mcp"))?;

            // Copy HTTP config on session 1, then apply a same-port permission restart.
            app.press("id:mcp-copy-http")?;
            app.wait_for("Copied")?;
            app.press("build_project")?;
            app.wait_for_gone("Copied", Duration::from_secs(1))?;
            app.wait_for("id:mcp-apply-hint")?;
            assert!(!app.screen().enabled("id:mcp-copy-http")?);

            app.press("id:settings-apply")?;
            app.wait_for_gone("id:mcp-apply-hint", Duration::from_secs(1))?;
            assert!(app.screen().enabled("id:mcp-copy-http")?);
            assert!(app.screen().texts().iter().all(|t| *t != "Copied"));
            app.wait_for("Server restarted — copy updated configuration.")?;

            // Re-copying on the restarted session restores Copied.
            app.press("id:mcp-copy-http")?;
            app.wait_for("Copied")?;
            app.wait_for_gone(
                "Server restarted — copy updated configuration.",
                Duration::from_secs(1),
            )?;

            // Copy detected client config, switch to Exposed Tools, change visibility & apply, then return.
            app.press("id:mcp-copy-client-VSCode")?;
            app.wait_for("Copied")?;
            app.press("id:open-exposed")?;
            app.wait_for("Exposed Tools")?;
            app.press("build_project")?;
            app.press("id:settings-apply")?;
            app.press("id:reopen-mcp")?;
            app.wait_for("id:mcp-port")?;
            assert!(app.screen().texts().iter().all(|t| *t != "Copied"));
            app.wait_for("Server restarted — copy updated configuration.")?;

            // Switch port p1 -> p2, apply, confirm recopy prompt, then verify Esc dismisses preferences.
            app.clear("id:mcp-port")?;
            app.type_text("id:mcp-port", &p2.to_string())?;
            app.press("id:settings-apply")?;
            app.wait_for(&format!("text:http://127.0.0.1:{p2}/mcp"))?;
            assert!(app.screen().texts().iter().all(|t| *t != "Copied"));
            app.wait_for("Server restarted — copy updated configuration.")?;

            app.press("id:mcp-copy-http")?;
            app.wait_for("Copied")?;

            app.press_key("escape")?;
            app.wait_for_gone("id:mcp-port", Duration::from_secs(1))?;
            app.press("id:stop-mcp")?;
        }
        Ok(())
    }
}
