use super::*;
use crate::controls::hint_tooltip;
use open_deveco_core::ai::{AiSettings, CredentialState, CredentialStatus, McpTool, Provider};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn field_with_change(
    key: &'static str,
    value: Signal<String>,
    on_edit: impl Fn(&str) + 'static,
) -> View {
    col().gap_1().child(label(tr(key))).child(
        text_field()
            .w_full()
            .test_id(key)
            .masked(matches!(key, "ai.key" | "ai.mcp_key"))
            .value(move || value.get())
            .on_change(on_edit),
    )
}

fn field(key: &'static str, value: Signal<String>) -> View {
    field_with_change(key, value, move |v: &str| value.set(v.to_owned()))
}

pub(crate) fn settings() -> impl IntoElement {
    form(false)
}

fn credential_label(status: CredentialStatus) -> &'static str {
    match status {
        CredentialStatus::Empty => "ai.key_hint",
        CredentialStatus::Stored => "ai.key_stored",
        CredentialStatus::SessionOnly => "ai.key_session",
        CredentialStatus::Unavailable => "ai.key_unavailable",
    }
}

fn command_field(command: Signal<String>) -> View {
    use nsh_core::file_dialog::OpenDialog;
    row()
        .w_full()
        .child(field("ai.mcp_command", command).flex_1())
        .child(icon_button(
            Lucide::FolderOpen,
            tr("interaction.browse_label"),
            || false,
            move || {
                let initial = app_services()
                    .project
                    .picker_directory(&command.get_untracked());
                spawn(async move {
                    let mut dialog = OpenDialog::files().title(nsh_core::t!("ai.mcp_command"));
                    if let Some(path) = initial {
                        dialog = dialog.directory(path);
                    }
                    match pick_paths(dialog).await {
                        Ok(Some(paths)) => {
                            if let Some(path) = paths.first() {
                                command.set(path.to_string_lossy().into_owned());
                            }
                        }
                        Ok(None) => {}
                        Err(error) => store::notices::picker_error(error),
                    }
                });
            },
        ))
}

fn credential_notice(state: CredentialState) -> Option<String> {
    let mut warnings = Vec::new();
    for (name, status) in [("ai.key", state.api), ("ai.mcp_key", state.mcp)] {
        if matches!(
            status,
            CredentialStatus::SessionOnly | CredentialStatus::Unavailable
        ) {
            warnings.push(format!(
                "{} · {}",
                nsh_core::t!(name),
                nsh_core::t!(credential_label(status))
            ));
        }
    }
    if state.cleanup_failed {
        warnings.push(nsh_core::t!("ai.key_cleanup"));
    }
    (!warnings.is_empty()).then(|| warnings.join(" · "))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Off,
    Http,
    Stdio,
}

#[derive(Default)]
struct Saving(bool);

pub(super) fn form(rules_only: bool) -> impl IntoElement {
    let owner = Owner::current();
    let service = app_services().ai;
    let config = service.as_ref().map(|s| s.settings()).unwrap_or_default();
    let saved = signal(config.clone());
    let credentials = signal(
        service
            .as_ref()
            .map(|s| s.credential_state())
            .unwrap_or_default(),
    );
    let enabled = signal(config.enabled);
    let inline = signal(chat().with_untracked(|c| c.inline));
    let provider = signal(config.provider);
    let endpoint = signal(config.endpoint);
    let model = signal(config.model);
    let completion = signal(config.completion_model);
    let imports = signal(config.completion_imports);
    let rounds = signal(
        if config.max_turns == 0 {
            8
        } else {
            config.max_turns
        }
        .to_string(),
    );
    let environment = signal(serde_json::Value::from(config.mcp_env).to_string());
    let servers = signal((0..config.mcp_servers.len().min(8)).collect::<Vec<_>>());
    let slots: [Signal<String>; 8] = std::array::from_fn(|i| {
        signal(
            config
                .mcp_servers
                .get(i)
                .map(|s| serde_json::json!(s).to_string())
                .unwrap_or_default(),
        )
    });
    let key = signal(String::new());
    let rules = signal(config.instructions);
    let transport = signal(if !config.mcp_command.is_empty() {
        Transport::Stdio
    } else if !config.mcp_endpoint.is_empty() {
        Transport::Http
    } else {
        Transport::Off
    });
    let mcp = signal(config.mcp_endpoint);
    let header = signal(config.mcp_header);
    let mcp_key = signal(String::new());
    let command = signal(config.mcp_command);
    let arguments = signal(serde_json::Value::from(config.mcp_args).to_string());
    let status = signal(String::new());
    let busy = crate::projects::local::<Saving>();
    let mut providers = row().flex_wrap();
    for (id, name, default) in [
        (Provider::OpenAi, "OpenAI", "https://api.openai.com/v1"),
        (
            Provider::Anthropic,
            "Anthropic",
            "https://api.anthropic.com/v1",
        ),
        (Provider::Ollama, "Ollama", "http://127.0.0.1:11434"),
    ] {
        providers = providers.child(scope_chip(
            name,
            move || provider.get() == id,
            move || {
                if provider.get_untracked() != id || endpoint.get_untracked().is_empty() {
                    provider.set(id);
                    endpoint.set(default.into());
                    key.set(String::new());
                    model.set(String::new());
                }
            },
        ))
    }
    let form = col().gap_2().p_3();
    let form = if rules_only {
        form
    } else {
        let enable = scope_chip(
            tr("ai.enable"),
            move || enabled.get(),
            move || enabled.update(|v| *v = !*v),
        )
        .test_id("assistant-enable");
        let suggest = scope_chip(
            tr("ai.inline"),
            move || inline.get(),
            move || inline.update(|v| *v = !*v),
        );
        let form = form.child(row().flex_wrap().child(enable).child(suggest));
        form.child(muted(tr("ai.privacy")))
            .child(providers)
            .child(field("ai.endpoint", endpoint))
            .child(field("ai.model", model))
            .child(field("ai.completion_model", completion))
            .child(scope_chip(
                tr("ai.completion_imports"),
                move || imports.get(),
                move || imports.update(|v| *v = !*v),
            ))
            .child(field("ai.max_turns", rounds))
            .child(field("ai.key", key).child(muted(move || {
                let same = saved.with(|s| {
                    s.provider == provider.get()
                        && s.endpoint == endpoint.get().trim().trim_end_matches('/')
                });
                tr(credential_label(if same {
                    credentials.get().api
                } else {
                    CredentialStatus::Empty
                }))()
            })))
            .child(
                col()
                    .gap_1()
                    .child(label(tr("ai.mcp")))
                    .child(
                        row()
                            .flex_wrap()
                            .child(scope_chip(
                                tr("ai.mcp_off"),
                                move || transport.get() == Transport::Off,
                                move || {
                                    transport.set(Transport::Off);
                                    mcp_key.set(String::new());
                                },
                            ))
                            .child(scope_chip(
                                tr("ai.mcp_http"),
                                move || transport.get() == Transport::Http,
                                move || transport.set(Transport::Http),
                            ))
                            .child(scope_chip(
                                tr("ai.mcp_stdio"),
                                move || transport.get() == Transport::Stdio,
                                move || {
                                    transport.set(Transport::Stdio);
                                    mcp_key.set(String::new());
                                },
                            )),
                    )
                    .child(dynamic(move || match transport.get() {
                        Transport::Off => col(),
                        Transport::Http => col()
                            .gap_2()
                            .child(field("ai.mcp_url", mcp))
                            .child(field("ai.mcp_header", header))
                            .child(muted(tr("ai.mcp_header_hint")))
                            .child(field("ai.mcp_key", mcp_key))
                            .child(muted(move || {
                                let same = saved.with(|s| {
                                    s.mcp_endpoint == mcp.get().trim()
                                        && s.mcp_header == header.get().trim()
                                });
                                tr(credential_label(if same {
                                    credentials.get().mcp
                                } else {
                                    CredentialStatus::Empty
                                }))()
                            })),
                        Transport::Stdio => col()
                            .gap_2()
                            .child(muted(tr("ai.mcp_command_hint")))
                            .child(command_field(command))
                            .child(field("ai.mcp_args", arguments))
                            .child(field("ai.mcp_env", environment)),
                    })),
            )
            .child(
                row()
                    .justify_between()
                    .child(label(tr("ai.mcp_servers")))
                    .child(
                        secondary_button(tr("ai.server_add"), move || {
                            servers.update(|items| {
                                if let Some(i) = (0..slots.len()).find(|id| !items.contains(id)) {
                                    slots[i].set(String::new());
                                    items.push(i);
                                }
                            });
                        })
                        .disabled(move || servers.with(|items| items.len() >= 8)),
                    ),
            )
            .child(dynamic(move || {
                let mut list = col().gap_1();
                for i in servers.get() {
                    let entry = slots[i];
                    list = list.child(
                        row()
                            .gap_1()
                            .child(
                                view().flex_1().child(
                                    text_field()
                                        .w_full()
                                        .test_id(&format!("ai-server-{i}"))
                                        .value(move || entry.get())
                                        .on_change(move |s: &str| entry.set(s.to_owned())),
                                ),
                            )
                            .child(icon_button(
                                Lucide::X,
                                tr("ai.server_remove"),
                                || false,
                                move || servers.update(|items| items.retain(|id| *id != i)),
                            )),
                    );
                }
                list.into_element()
            }))
            .child(muted(tr("ai.mcp_servers_hint")))
    };
    form.child(field("ai.rules", rules))
        .child(
            row().child(
                primary_button(tr("ai.save"), move || {
                    let Some(service) = service.clone() else {
                        status.set(nsh_core::t!("ai.unavailable"));
                        return;
                    };
                    let previous = service.settings();
                    let http = !rules_only && transport.get_untracked() == Transport::Http;
                    let stdio = !rules_only && transport.get_untracked() == Transport::Stdio;
                    let mut mcp_args = Vec::new();
                    if stdio {
                        if command.get_untracked().trim().is_empty() {
                            status.set(nsh_core::t!("ai.mcp_command"));
                            return;
                        }
                        let raw = arguments.get_untracked();
                        if !raw.trim().is_empty() {
                            let Ok(args) = serde_json::from_str::<Vec<String>>(&raw) else {
                                status.set(nsh_core::t!("ai.mcp_args_invalid"));
                                return;
                            };
                            mcp_args = args;
                        }
                    }
                    // A Rules form can remain open while provider settings change elsewhere.
                    let settings = if rules_only {
                        AiSettings {
                            instructions: rules.get_untracked(),
                            ..previous.clone()
                        }
                    } else {
                        let Ok(max_turns @ 1..=32) = rounds.get_untracked().trim().parse::<usize>()
                        else {
                            status.set(nsh_core::t!("ai.max_turns"));
                            return;
                        };
                        let Ok(mcp_servers) = servers
                            .get_untracked()
                            .into_iter()
                            .map(|i| serde_json::from_str(&slots[i].get_untracked()))
                            .collect::<Result<Vec<_>, _>>()
                        else {
                            status.set(nsh_core::t!("ai.mcp_servers_hint"));
                            return;
                        };
                        let mcp_env = if stdio {
                            let Ok(env) = serde_json::from_str(&environment.get_untracked()) else {
                                status.set(nsh_core::t!("ai.mcp_env"));
                                return;
                            };
                            env
                        } else {
                            Vec::new()
                        };
                        AiSettings {
                            max_turns,
                            completion_model: completion.get_untracked(),
                            completion_imports: imports.get_untracked(),
                            mcp_servers,
                            mcp_env,
                            enabled: enabled.get_untracked(),
                            provider: provider.get_untracked(),
                            endpoint: endpoint.get_untracked(),
                            model: model.get_untracked(),
                            mcp_endpoint: if http {
                                mcp.get_untracked()
                            } else {
                                String::new()
                            },
                            mcp_header: if http {
                                header.get_untracked()
                            } else {
                                String::new()
                            },
                            mcp_command: if stdio {
                                command.get_untracked().trim().to_owned()
                            } else {
                                String::new()
                            },
                            mcp_args,
                            instructions: rules.get_untracked(),
                            prompt_templates: previous.prompt_templates.clone(),
                        }
                    };
                    let secret = key.get_untracked();
                    let mcp_secret = if http {
                        mcp_key.get_untracked()
                    } else {
                        String::new()
                    };
                    let reset = (previous.enabled && !settings.enabled)
                        || previous.provider != settings.provider
                        || previous.endpoint.trim_end_matches('/')
                            != settings.endpoint.trim().trim_end_matches('/');
                    let suggestions = settings.enabled
                        && if rules_only {
                            chat().with_untracked(|c| c.inline)
                        } else {
                            inline.get_untracked()
                        };
                    if reset {
                        ai::history::save();
                    }
                    status.set(String::new());
                    busy.set(Saving(true));
                    // A credential prompt can outlive the current form. Always
                    // publish the configuration in the owning project's scope.
                    crate::plugins::background_task(
                        move |_| {
                            service
                                .configure_with_mcp(settings, secret, mcp_secret)
                                .map(|()| (service.credential_state(), service.settings()))
                                .map_err(|e| e.to_string())
                        },
                        move |result| {
                            busy.set(Saving(false));
                            let message = match result {
                                Ok((state, config)) => {
                                    if owner.is_live() {
                                        saved.set(config);
                                        credentials.set(state);
                                        key.set(String::new());
                                        mcp_key.set(String::new());
                                    }
                                    ai::configured(reset, suggestions);
                                    let warning = credential_notice(state);
                                    if let Some(message) = &warning {
                                        store::set_status_custom(message.clone());
                                        ai::error(message);
                                    }
                                    warning.unwrap_or_else(|| nsh_core::t!("ai.saved"))
                                }
                                Err(error) => error,
                            };
                            if owner.is_live() {
                                status.set(message);
                            } else {
                                store::set_status_custom(message);
                            }
                        },
                    );
                })
                .disabled(move || busy.with(|b| b.0))
                .test_id("assistant-save"),
            ),
        )
        .child(label(move || status.get()))
}

pub(super) fn tools() -> impl IntoElement {
    let config = computed(ai::settings);
    dynamic(move || tools_for(config.get()))
}

// A request also ends when leaving the tab or replacing its provider.
struct ToolRequest(Arc<AtomicBool>);
impl Drop for ToolRequest {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ToolCallSnapshot {
    tool: String,
    args: String,
    call_id: u64,
    input_rev: u64,
}

#[derive(Clone, Copy)]
struct ToolInputState<'a> {
    tool: Option<&'a str>,
    args: &'a str,
    call_id: u64,
    input_rev: u64,
}

impl ToolCallSnapshot {
    fn matches(&self, current: ToolInputState<'_>) -> bool {
        current.tool == Some(self.tool.as_str())
            && self.args == current.args
            && self.call_id == current.call_id
            && self.input_rev == current.input_rev
    }
}

#[derive(Clone, PartialEq, Eq)]
struct BoundToolResult {
    snapshot: ToolCallSnapshot,
    output: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolStaleReason {
    AfterResult,
    InFlightChanged,
}

fn stale_message(reason: Option<ToolStaleReason>) -> String {
    match reason {
        Some(ToolStaleReason::InFlightChanged) => nsh_core::t!("ai.tool_stale_in_flight"),
        Some(ToolStaleReason::AfterResult) => nsh_core::t!("ai.tool_stale_after_run"),
        None => String::new(),
    }
}

fn matching_output(
    result: Option<&BoundToolResult>,
    current: ToolInputState<'_>,
) -> Option<String> {
    result.and_then(|bound| {
        if !bound.output.is_empty() && bound.snapshot.matches(current) {
            Some(bound.output.clone())
        } else {
            None
        }
    })
}

fn evaluate_stale_reason(
    active: Option<&ToolCallSnapshot>,
    bound: Option<&BoundToolResult>,
    discarded_stale: bool,
    current: ToolInputState<'_>,
) -> Option<ToolStaleReason> {
    if discarded_stale || active.is_some_and(|call| !call.matches(current)) {
        return Some(ToolStaleReason::InFlightChanged);
    }
    if bound.is_some_and(|res| !res.snapshot.matches(current)) {
        return Some(ToolStaleReason::AfterResult);
    }
    None
}

fn tools_for(settings: AiSettings) -> impl IntoElement {
    let owner = Owner::current();
    let busy = signal(false);
    let pending = stored(None::<ToolRequest>);
    let begin = move || {
        let token = Arc::new(AtomicBool::new(false));
        pending.replace(Some(ToolRequest(token.clone())));
        busy.set(true);
        token
    };
    let finish = move || {
        pending.replace(None);
        busy.set(false);
    };
    let bound_result = signal(None::<BoundToolResult>);
    let active_call = signal(None::<ToolCallSnapshot>);
    let status_message = signal(String::new());
    let discarded_stale = signal(false);
    let tools = signal(Vec::<McpTool>::new());
    let selected = signal(None::<McpTool>);
    let args = signal("{}".to_owned());
    let input_rev = signal(0_u64);
    let call_id = signal(0_u64);
    let bump_call = move || {
        let mut next = 0_u64;
        call_id.update(|id| {
            *id = id.wrapping_add(1);
            next = *id;
        });
        next
    };
    let set_args_and_bump = move |next: &str| {
        if args.with_untracked(|cur| cur != next) {
            args.set(next.to_owned());
            input_rev.update(|rev| *rev = rev.wrapping_add(1));
        }
    };
    let stale_reason = move || {
        let sel_name = selected.with(|sel| sel.as_ref().map(|t| t.name.clone()));
        let raw_args = args.get();
        let current = ToolInputState {
            tool: sel_name.as_deref(),
            args: &raw_args,
            call_id: call_id.get(),
            input_rev: input_rev.get(),
        };
        let active = active_call.get();
        let bound = bound_result.get();
        evaluate_stale_reason(
            active.as_ref(),
            bound.as_ref(),
            discarded_stale.get(),
            current,
        )
    };
    let current_matching_result = move || {
        let sel_name = selected.with(|sel| sel.as_ref().map(|t| t.name.clone()));
        let raw_args = args.get();
        let current = ToolInputState {
            tool: sel_name.as_deref(),
            args: &raw_args,
            call_id: call_id.get(),
            input_rev: input_rev.get(),
        };
        bound_result.with(|bound| matching_output(bound.as_ref(), current))
    };
    let current_matching_result_untracked = move || {
        let sel_name = selected.with_untracked(|sel| sel.as_ref().map(|t| t.name.clone()));
        let raw_args = args.get_untracked();
        let current = ToolInputState {
            tool: sel_name.as_deref(),
            args: &raw_args,
            call_id: call_id.get_untracked(),
            input_rev: input_rev.get_untracked(),
        };
        bound_result.with_untracked(|bound| matching_output(bound.as_ref(), current))
    };
    let (name, address) = if settings.mcp_command.is_empty() {
        ("ai.mcp_url", settings.mcp_endpoint)
    } else {
        ("ai.mcp_command", settings.mcp_command)
    };
    let configured = settings.enabled && (!address.is_empty() || !settings.mcp_servers.is_empty());
    let addresses = settings.mcp_servers.into_iter().map(|s| {
        let host = if s.command.is_empty() {
            s.endpoint
        } else {
            s.command
        };
        muted(format!("{} · {host}", s.name))
    });
    col()
        .p_3()
        .gap_2()
        .child(label(tr(name)))
        .child(muted(address))
        .children(addresses)
        .child(
            row()
                .flex_wrap()
                .child(
                    secondary_button(tr("ai.list"), move || {
                        let my_call_id = bump_call();
                        bound_result.set(None);
                        active_call.set(None);
                        discarded_stale.set(false);
                        selected.set(None);
                        tools.set(vec![]);
                        let Some(service) = app_services().ai.and_then(|s| s.provider().ok())
                        else {
                            status_message.set(nsh_core::t!("ai.unavailable"));
                            return;
                        };
                        status_message.set(String::new());
                        let token = begin();
                        let cancel = token.clone();
                        spawn(async move {
                            let reply = blocking(move || service.tools(&cancel)).await;
                            if !owner.is_live()
                                || token.load(Ordering::Acquire)
                                || call_id.get_untracked() != my_call_id
                            {
                                return;
                            }
                            finish();
                            match reply {
                                Ok(Ok(list)) if list.is_empty() => {
                                    status_message.set(nsh_core::t!("ai.mcp_empty"))
                                }
                                Ok(Ok(list)) => tools.set(list),
                                Ok(Err(e)) => status_message.set(e.to_string()),
                                Err(e) => status_message.set(e.to_string()),
                            }
                        });
                    })
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                    .disabled(move || !configured || busy.get()),
                )
                .child(when(
                    move || busy.get(),
                    move || {
                        secondary_button(tr("modals.cancel"), move || {
                            bump_call();
                            active_call.set(None);
                            bound_result.set(None);
                            discarded_stale.set(false);
                            finish();
                            status_message.set(nsh_core::t!("agent.cancelled"));
                        })
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                        .test_id("assistant-tool-cancel")
                    },
                ))
                .child(
                    secondary_button(tr("ai.configure"), || ai::page(Page::Model))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring)),
                ),
        )
        .child(dynamic(move || {
            let mut list = col().gap_1();
            for tool in tools.get() {
                let name = tool.name.clone();
                list = list.child(scope_chip(
                    tool.name.clone(),
                    move || selected.with(|v| v.as_ref().is_some_and(|t| t.name == name)),
                    move || {
                        if busy.get_untracked() {
                            return;
                        }
                        bump_call();
                        selected.set(Some(tool.clone()));
                        bound_result.set(None);
                        active_call.set(None);
                        discarded_stale.set(false);
                        status_message.set(String::new());
                        set_args_and_bump("{}");
                    },
                ));
            }
            list.into_element()
        }))
        .child(when(
            move || selected.with(Option::is_some),
            move || {
                col()
                    .gap_2()
                    .child(label(move || {
                        selected.with(|s| {
                            s.as_ref()
                                .map(|v| format!("{}\n{}", v.description, v.input_schema))
                                .unwrap_or_default()
                        })
                    }))
                    .child(field_with_change("ai.args", args, set_args_and_bump))
                    .child(
                        secondary_button(tr("ai.call"), move || {
                            let Some(tool) = selected.get_untracked() else {
                                return;
                            };
                            let my_call_id = bump_call();
                            bound_result.set(None);
                            active_call.set(None);
                            discarded_stale.set(false);
                            let Some(service) = app_services().ai.and_then(|s| s.provider().ok())
                            else {
                                status_message.set(nsh_core::t!("ai.unavailable"));
                                return;
                            };
                            let params = args.get_untracked();
                            let submit_rev = input_rev.get_untracked();
                            let snapshot = ToolCallSnapshot {
                                tool: tool.name.clone(),
                                args: params.clone(),
                                call_id: my_call_id,
                                input_rev: submit_rev,
                            };
                            active_call.set(Some(snapshot.clone()));
                            let token = begin();
                            let cancel = token.clone();
                            status_message.set(String::new());
                            spawn(async move {
                                let reply = blocking(move || {
                                    service.call_tool(&tool.name, &params, &cancel)
                                })
                                .await;
                                if !owner.is_live()
                                    || token.load(Ordering::Acquire)
                                    || call_id.get_untracked() != my_call_id
                                {
                                    return;
                                }
                                active_call.set(None);
                                finish();
                                let sel_name = selected
                                    .with_untracked(|sel| sel.as_ref().map(|t| t.name.clone()));
                                let raw_args = args.get_untracked();
                                let still_matches = snapshot.matches(ToolInputState {
                                    tool: sel_name.as_deref(),
                                    args: &raw_args,
                                    call_id: call_id.get_untracked(),
                                    input_rev: input_rev.get_untracked(),
                                });
                                if !still_matches {
                                    discarded_stale.set(true);
                                    return;
                                }
                                match reply {
                                    Ok(Ok(text)) if text.is_empty() => {}
                                    Ok(Ok(text)) => {
                                        bound_result.set(Some(BoundToolResult {
                                            snapshot,
                                            output: text,
                                        }));
                                    }
                                    Ok(Err(e)) => status_message.set(e.to_string()),
                                    Err(e) => status_message.set(e.to_string()),
                                }
                            });
                        })
                        .test_id("assistant-tool-call")
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                        .tooltip(hint_tooltip(tr("ai.call")))
                        .disabled(move || busy.get()),
                    )
            },
        ))
        .child(when(
            move || stale_reason().is_some(),
            move || {
                view()
                    .test_id("assistant-tool-stale")
                    .accessible(true)
                    .label(move || stale_message(stale_reason()))
                    .w_full()
                    .min_w(px(0.0))
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.0))
                    .bg(move || crate::theme::warning().opacity(0.10))
                    .border_1()
                    .border_color(move || crate::theme::warning().opacity(0.45))
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(lucide_icon(
                        Lucide::TriangleExclamationPoint,
                        12.5,
                        move || color(crate::theme::warning()),
                    ))
                    .child(
                        text(move || stale_message(stale_reason()))
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(nsh_core::LineHeight::Normal)
                            .text_color(|| theme().foreground),
                    )
            },
        ))
        .child(when(
            move || !status_message.with(String::is_empty) || bound_result.with(Option::is_some),
            move || {
                col()
                    .gap_1()
                    .child(when(
                        move || {
                            stale_reason() == Some(ToolStaleReason::AfterResult)
                                && bound_result.with(Option::is_some)
                        },
                        move || muted(tr("ai.tool_stale_output")),
                    ))
                    .child(
                        text(move || {
                            let status = status_message.get();
                            if !status.is_empty() {
                                return status;
                            }
                            bound_result.with(|bound| {
                                bound.as_ref().map(|r| r.output.clone()).unwrap_or_default()
                            })
                        })
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .text_color(move || {
                            if stale_reason() == Some(ToolStaleReason::AfterResult)
                                && bound_result.with(Option::is_some)
                            {
                                theme().muted_foreground
                            } else {
                                theme().foreground
                            }
                        }),
                    )
            },
        ))
        .child(when(
            move || bound_result.with(|bound| bound.as_ref().is_some_and(|r| !r.output.is_empty())),
            move || {
                secondary_button(tr("ai.attach"), move || {
                    if let Some(output) = current_matching_result_untracked() {
                        chat().update(|s| {
                            s.tool_result = output;
                            s.page = Page::Chat;
                        });
                    }
                })
                .test_id("assistant-tool-attach")
                .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(move || {
                    if current_matching_result().is_none() {
                        tr("ai.tool_attach_stale_tip")()
                    } else {
                        tr("ai.attach")()
                    }
                }))
                .disabled(move || current_matching_result().is_none())
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    use open_deveco_core::{
        AppServices, CoreResult,
        ai::{AiProvider, AiRequest, AiService},
    };
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    struct CallGate {
        pattern: String,
        reached: Arc<AtomicBool>,
        release: Arc<AtomicBool>,
    }

    #[derive(Default)]
    struct MockProvider {
        listed: AtomicBool,
        started: AtomicBool,
        multi_tools: AtomicBool,
        echo_params: AtomicBool,
        gate: Mutex<Option<CallGate>>,
        cancelled: Mutex<Option<std::sync::mpsc::Sender<bool>>>,
        prompt: Mutex<String>,
    }

    impl AiProvider for MockProvider {
        fn stream(
            &self,
            request: &AiRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> CoreResult<()> {
            *self.prompt.lock().unwrap() = request.prompt.clone();
            emit("Response");
            Ok(())
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            if !self.listed.swap(true, Ordering::Relaxed) {
                return Ok(vec![]);
            }
            let mut list = vec![McpTool {
                name: "Mock tool".into(),
                description: "A tool".into(),
                input_schema: "{}".into(),
            }];
            if self.multi_tools.load(Ordering::Acquire) {
                list.push(McpTool {
                    name: "Other tool".into(),
                    description: "Another tool".into(),
                    input_schema: "{}".into(),
                });
            }
            Ok(list)
        }

        fn call_tool(&self, tool: &str, params: &str, cancel: &AtomicBool) -> CoreResult<String> {
            self.started.store(true, Ordering::Release);
            let gate = self.gate.lock().unwrap().as_ref().and_then(|g| {
                if params.contains(&g.pattern) {
                    Some((g.reached.clone(), g.release.clone()))
                } else {
                    None
                }
            });
            if let Some((reached, release)) = gate {
                reached.store(true, Ordering::Release);
                let deadline = Instant::now() + Duration::from_secs(3);
                while !release.load(Ordering::Acquire)
                    && !cancel.load(Ordering::Acquire)
                    && Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
            } else if !self.echo_params.load(Ordering::Acquire) {
                let deadline = Instant::now() + Duration::from_secs(3);
                while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(2));
                }
                if let Some(tx) = self.cancelled.lock().unwrap().take() {
                    let _ = tx.send(cancel.load(Ordering::Acquire));
                }
            }
            if self.echo_params.load(Ordering::Acquire) {
                Ok(format!("{tool}: {params}"))
            } else {
                Ok("Late response".into())
            }
        }
    }

    #[derive(Default)]
    struct MockService {
        provider: Arc<MockProvider>,
        settings: Mutex<AiSettings>,
    }

    impl AiService for MockService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            Ok(self.provider.clone())
        }
        fn settings(&self) -> AiSettings {
            self.settings.lock().unwrap().clone()
        }
        fn configure(&self, settings: AiSettings, _: String) -> CoreResult<()> {
            *self.settings.lock().unwrap() = settings;
            Ok(())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn SettingsPanel() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        // Chat poll stays paused so a reply is in flight during the Rules save.
        panel()
    }

    #[test]
    fn settings_preserve_chat_and_tools_can_cancel_late_results() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let service = Arc::new(MockService::default());
        crate::services::set_app_services(AppServices {
            ai: Some(service.clone()),
            ..old
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SettingsPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(660.), px(1160.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let prompt = "id:assistant-prompt";
        ui.wait_for(prompt)?;
        ui.press("id:assistant-agent")?;
        ui.type_text(prompt, "@prob")?;
        ui.press_key("tab")?;
        ui.wait_for("@problems")?;
        ui.press("Model")?;
        ui.press("id:assistant-enable")?;
        ui.type_text("id:ai.model", "Test model")?;
        ui.press("HTTP")?;
        ui.type_text("id:ai.mcp_url", "https://example.invalid")?;
        ui.press("id:assistant-save")?;
        ui.wait_for("Settings saved")?;
        ui.press("Back to chat")?;
        ui.wait_for("Test model")?;
        assert!(ui.screen().selected("id:assistant-agent")?);
        ui.press("@problems")?;
        ui.press("id:assistant-agent")?;
        ui.type_text(prompt, "Hello")?;
        ui.press_key("enter")?;
        ui.wait_for("Stop generating")?;
        ui.press("Rules")?;
        ui.type_text("id:ai.rules", "Use plain text")?;
        ui.press("id:assistant-save")?;
        ui.wait_for("Settings saved")?;
        assert_eq!(service.settings().instructions, "Use plain text");
        assert_eq!(service.settings().model, "Test model");
        ui.press("Back to chat")?;
        ui.wait_for("Stop generating")?;
        ui.wait_until("prompt reached provider", Duration::from_secs(1), |_| {
            *service.provider.prompt.lock().unwrap() == "Hello"
        })?;
        ui.press("Stop generating")?;

        ui.press("MCP")?;
        ui.wait_for("text:https://example.invalid")?;
        ui.press("List tools")?;
        ui.wait_for("No tools available")?;
        ui.press("List tools")?;
        ui.wait_for("Mock tool")?;
        ui.press("Mock tool")?;
        let (tx, rx) = std::sync::mpsc::channel();
        *service.provider.cancelled.lock().unwrap() = Some(tx);
        ui.press("Run selected tool")?;
        ui.wait_for("id:assistant-tool-cancel")?;
        ui.wait_until("tool reached provider", Duration::from_secs(2), |_| {
            service.provider.started.load(Ordering::Acquire)
        })?;
        assert!(!ui.screen().enabled("List tools")?);
        ui.press("id:assistant-tool-cancel")?;
        // The provider runs on a real worker, independently of the virtual UI clock.
        assert!(
            rx.recv_timeout(Duration::from_secs(2))
                .expect("worker cancelled")
        );
        ui.wait_for("Request stopped")?;
        assert!(ui.screen().enabled("List tools")?);
        ui.wait_for_gone("Attach result to chat", Duration::from_secs(1))
    }

    #[component]
    fn ModelForm() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        form(false)
    }

    #[test]
    fn provider_and_transport_inputs_do_not_cross_or_run_tools() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModelForm>());
        cfg.viewport = nsh_engine::Size::new(px(650.), px(1140.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Anthropic")?;
        ui.press("Anthropic")?;
        assert_eq!(
            ui.screen().input_text("id:ai.endpoint")?,
            Some("https://api.anthropic.com/v1")
        );
        ui.press("HTTP")?;
        ui.wait_for("id:ai.mcp_key")?;
        ui.press("Standard I/O (stdio)")?;
        ui.wait_for("id:ai.mcp_command")?;
        ui.wait_for_gone("id:ai.mcp_key", std::time::Duration::from_secs(1))?;
        assert_eq!(ui.screen().input_text("id:ai.mcp_args")?, Some("[]"));
        ui.press("Off")?;
        ui.wait_for_gone("id:ai.mcp_command", std::time::Duration::from_secs(1))?;
        assert_eq!(
            credential_label(CredentialStatus::SessionOnly),
            "ai.key_session"
        );
        assert_eq!(
            credential_label(CredentialStatus::Unavailable),
            "ai.key_unavailable"
        );
        Ok(())
    }

    #[test]
    fn bound_tool_result_validates_tool_args_call_id_and_input_revision() {
        let snapshot = ToolCallSnapshot {
            tool: "Mock tool".into(),
            args: r#"{"q":"A"}"#.into(),
            call_id: 2,
            input_rev: 5,
        };
        let bound = BoundToolResult {
            snapshot: snapshot.clone(),
            output: "Result A".into(),
        };
        let exact = ToolInputState {
            tool: Some("Mock tool"),
            args: r#"{"q":"A"}"#,
            call_id: 2,
            input_rev: 5,
        };
        assert_eq!(
            matching_output(Some(&bound), exact),
            Some("Result A".to_owned())
        );
        assert_eq!(
            evaluate_stale_reason(None, Some(&bound), false, exact),
            None
        );

        let changed_args = ToolInputState {
            args: r#"{"q":"B"}"#,
            input_rev: 6,
            ..exact
        };
        assert_eq!(matching_output(Some(&bound), changed_args), None);
        assert_eq!(
            evaluate_stale_reason(None, Some(&bound), false, changed_args),
            Some(ToolStaleReason::AfterResult)
        );

        // Reverting text without re-running keeps the previous run stale via input_rev.
        let reverted_without_rerun = ToolInputState {
            input_rev: 7,
            ..exact
        };
        assert_eq!(matching_output(Some(&bound), reverted_without_rerun), None);
        assert_eq!(
            evaluate_stale_reason(None, Some(&bound), false, reverted_without_rerun),
            Some(ToolStaleReason::AfterResult)
        );

        let changed_tool = ToolInputState {
            tool: Some("Other tool"),
            ..exact
        };
        assert_eq!(matching_output(Some(&bound), changed_tool), None);
        assert_eq!(
            evaluate_stale_reason(None, Some(&bound), false, changed_tool),
            Some(ToolStaleReason::AfterResult)
        );

        let empty_bound = BoundToolResult {
            snapshot: snapshot.clone(),
            output: String::new(),
        };
        assert_eq!(matching_output(Some(&empty_bound), exact), None);

        assert_eq!(
            evaluate_stale_reason(Some(&snapshot), None, false, changed_args),
            Some(ToolStaleReason::InFlightChanged)
        );
        assert_eq!(
            evaluate_stale_reason(None, None, true, exact),
            Some(ToolStaleReason::InFlightChanged)
        );
    }

    #[test]
    fn mcp_tool_binding_invalidates_stale_args_and_blocks_late_attach() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let service = Arc::new(MockService {
            provider: Arc::new(MockProvider {
                listed: AtomicBool::new(true),
                multi_tools: AtomicBool::new(true),
                echo_params: AtomicBool::new(true),
                ..Default::default()
            }),
            settings: Mutex::new(AiSettings {
                enabled: true,
                mcp_endpoint: "https://example.invalid".into(),
                ..Default::default()
            }),
        });
        crate::services::set_app_services(AppServices {
            ai: Some(service.clone()),
            ..old
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SettingsPanel>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(660.), px(1160.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("id:assistant-prompt")?;

        ui.press("MCP")?;
        ui.wait_for("text:https://example.invalid")?;
        ui.press("List tools")?;
        ui.wait_for("Mock tool")?;
        ui.press("Mock tool")?;
        ui.wait_for("id:ai.args")?;

        // 1. Run with args A -> valid output A and enabled Attach.
        ui.clear("id:ai.args")?;
        ui.type_text("id:ai.args", r#"{"q":"A"}"#)?;
        ui.press("id:assistant-tool-call")?;
        ui.wait_for(r#"text:Mock tool: {"q":"A"}"#)?;
        ui.wait_for("id:assistant-tool-attach")?;
        assert!(ui.screen().enabled("id:assistant-tool-attach")?);
        assert_eq!(ui.screen().count("id:assistant-tool-stale")?, 0);

        // 2. Edit args A -> B without running: Attach becomes disabled and stale banner appears.
        ui.clear("id:ai.args")?;
        ui.type_text("id:ai.args", r#"{"q":"B"}"#)?;
        ui.wait_for("id:assistant-tool-stale")?;
        assert!(!ui.screen().enabled("id:assistant-tool-attach")?);

        // 3. Switching to another tool clears stale output, Attach, and resets args, then switch back.
        ui.press("Other tool")?;
        assert_eq!(ui.screen().input_text("id:ai.args")?, Some("{}"));
        ui.wait_for_gone("id:assistant-tool-attach", Duration::from_secs(1))?;
        assert_eq!(ui.screen().count("id:assistant-tool-stale")?, 0);
        ui.press("Mock tool")?;

        // 4. Start call A2, edit args to B while A2 is in flight, then let A2 complete late.
        let reached = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        *service.provider.gate.lock().unwrap() = Some(CallGate {
            pattern: r#""q":"A2""#.into(),
            reached: reached.clone(),
            release: release.clone(),
        });
        ui.clear("id:ai.args")?;
        ui.type_text("id:ai.args", r#"{"q":"A2"}"#)?;
        ui.press("id:assistant-tool-call")?;
        ui.wait_for("id:assistant-tool-cancel")?;
        ui.wait_until(
            "gated call entered provider",
            Duration::from_secs(2),
            |_| reached.load(Ordering::Acquire),
        )?;
        ui.clear("id:ai.args")?;
        ui.type_text("id:ai.args", r#"{"q":"B"}"#)?;
        ui.wait_for("id:assistant-tool-stale")?;
        release.store(true, Ordering::Release);
        ui.wait_for_gone("id:assistant-tool-cancel", Duration::from_secs(2))?;
        assert!(ui.screen().enabled("id:assistant-tool-call")?);
        ui.wait_for("id:assistant-tool-stale")?;
        ui.wait_for_gone("id:assistant-tool-attach", Duration::from_secs(1))?;
        assert!(!ui.screen().matches(r#"text:Mock tool: {"q":"A2"}"#)?);

        // 5. Re-running with current args B succeeds, clears stale notice, and attaches B.
        *service.provider.gate.lock().unwrap() = None;
        ui.press("id:assistant-tool-call")?;
        ui.wait_for(r#"text:Mock tool: {"q":"B"}"#)?;
        ui.wait_for_gone("id:assistant-tool-stale", Duration::from_secs(1))?;
        assert!(ui.screen().enabled("id:assistant-tool-attach")?);
        ui.press("id:assistant-tool-attach")?;
        ui.wait_for(r#"text:Mock tool: {"q":"B"}"#)?;
        assert!(!ui.screen().matches(r#"text:Mock tool: {"q":"A"}"#)?);
        assert!(!ui.screen().matches(r#"text:Mock tool: {"q":"A2"}"#)?);
        Ok(())
    }
}
