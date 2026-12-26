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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Off,
    Http,
    Stdio,
}

#[derive(Default)]
struct Saving(bool);

fn transport_of(config: &AiSettings) -> Transport {
    if !config.mcp_command.is_empty() {
        Transport::Stdio
    } else if !config.mcp_endpoint.is_empty() {
        Transport::Http
    } else {
        Transport::Off
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HttpEndpointError {
    MissingUrl,
}

fn http_endpoint_value(transport: Transport, raw: &str) -> Result<String, HttpEndpointError> {
    if transport != Transport::Http {
        return Ok(String::new());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HttpEndpointError::MissingUrl);
    }
    Ok(trimmed.to_owned())
}

fn rounds_text(config: &AiSettings) -> String {
    if config.max_turns == 0 {
        8
    } else {
        config.max_turns
    }
    .to_string()
}

fn signal_eq(field: Signal<String>, expected: &str) -> bool {
    field.with_untracked(|value| value == expected)
}

#[derive(Clone, Copy)]
struct FormSignals {
    rules_only: bool,
    saved: Signal<AiSettings>,
    credentials: Signal<CredentialState>,
    base_rev: Signal<u64>,
    synced_rev: Signal<u64>,
    conflict: Signal<bool>,
    enabled: Signal<bool>,
    inline: Signal<bool>,
    inline_saved: Signal<bool>,
    provider: Signal<Provider>,
    endpoint: Signal<String>,
    model: Signal<String>,
    completion: Signal<String>,
    imports: Signal<bool>,
    rounds: Signal<String>,
    environment: Signal<String>,
    servers: Signal<Vec<usize>>,
    slots: [Signal<String>; 8],
    key: Signal<String>,
    rules: Signal<String>,
    transport: Signal<Transport>,
    mcp: Signal<String>,
    header: Signal<String>,
    mcp_key: Signal<String>,
    command: Signal<String>,
    arguments: Signal<String>,
    status: Signal<String>,
}

impl FormSignals {
    fn new(rules_only: bool, config: &AiSettings, creds: CredentialState, rev: u64) -> Self {
        let inline_now = chat().with_untracked(|c| c.inline) && config.enabled;
        Self {
            rules_only,
            saved: signal(config.clone()),
            credentials: signal(creds),
            base_rev: signal(rev),
            synced_rev: signal(rev),
            conflict: signal(false),
            enabled: signal(config.enabled),
            inline: signal(inline_now),
            inline_saved: signal(inline_now),
            provider: signal(config.provider),
            endpoint: signal(config.endpoint.clone()),
            model: signal(config.model.clone()),
            completion: signal(config.completion_model.clone()),
            imports: signal(config.completion_imports),
            rounds: signal(rounds_text(config)),
            environment: signal(serde_json::Value::from(config.mcp_env.clone()).to_string()),
            servers: signal((0..config.mcp_servers.len().min(8)).collect()),
            slots: std::array::from_fn(|i| {
                signal(
                    config
                        .mcp_servers
                        .get(i)
                        .map(|s| serde_json::json!(s).to_string())
                        .unwrap_or_default(),
                )
            }),
            key: signal(String::new()),
            rules: signal(config.instructions.clone()),
            transport: signal(transport_of(config)),
            mcp: signal(config.mcp_endpoint.clone()),
            header: signal(config.mcp_header.clone()),
            mcp_key: signal(String::new()),
            command: signal(config.mcp_command.clone()),
            arguments: signal(serde_json::Value::from(config.mcp_args.clone()).to_string()),
            status: signal(String::new()),
        }
    }

    fn matches_saved(&self) -> bool {
        if self.rules_only {
            return self
                .saved
                .with_untracked(|s| signal_eq(self.rules, &s.instructions));
        }
        if !self.key.get_untracked().is_empty()
            || !self.mcp_key.get_untracked().is_empty()
            || self.inline.get_untracked() != self.inline_saved.get_untracked()
        {
            return false;
        }
        self.saved.with_untracked(|s| {
            let count = s.mcp_servers.len().min(8);
            let active = self.servers.get_untracked();
            let servers_match = active.len() == count
                && active.iter().enumerate().all(|(idx, &slot_idx)| {
                    signal_eq(
                        self.slots[slot_idx],
                        &serde_json::json!(s.mcp_servers[idx]).to_string(),
                    )
                });
            servers_match
                && self.enabled.get_untracked() == s.enabled
                && self.provider.get_untracked() == s.provider
                && signal_eq(self.endpoint, &s.endpoint)
                && signal_eq(self.model, &s.model)
                && signal_eq(self.completion, &s.completion_model)
                && self.imports.get_untracked() == s.completion_imports
                && signal_eq(self.rounds, &rounds_text(s))
                && signal_eq(self.rules, &s.instructions)
                && self.transport.get_untracked() == transport_of(s)
                && signal_eq(self.mcp, &s.mcp_endpoint)
                && signal_eq(self.header, &s.mcp_header)
                && signal_eq(self.command, &s.mcp_command)
                && signal_eq(
                    self.arguments,
                    &serde_json::Value::from(s.mcp_args.clone()).to_string(),
                )
                && signal_eq(
                    self.environment,
                    &serde_json::Value::from(s.mcp_env.clone()).to_string(),
                )
        })
    }

    fn sync_config_fields(&self, config: &AiSettings) {
        self.enabled.set(config.enabled);
        self.provider.set(config.provider);
        self.endpoint.set(config.endpoint.clone());
        self.model.set(config.model.clone());
        self.completion.set(config.completion_model.clone());
        self.imports.set(config.completion_imports);
        self.rounds.set(rounds_text(config));
        self.environment
            .set(serde_json::Value::from(config.mcp_env.clone()).to_string());
        self.servers
            .set((0..config.mcp_servers.len().min(8)).collect());
        for (i, slot) in self.slots.iter().enumerate() {
            slot.set(
                config
                    .mcp_servers
                    .get(i)
                    .map(|s| serde_json::json!(s).to_string())
                    .unwrap_or_default(),
            );
        }
        self.key.set(String::new());
        self.rules.set(config.instructions.clone());
        self.transport.set(transport_of(config));
        self.mcp.set(config.mcp_endpoint.clone());
        self.header.set(config.mcp_header.clone());
        self.mcp_key.set(String::new());
        self.command.set(config.mcp_command.clone());
        self.arguments
            .set(serde_json::Value::from(config.mcp_args.clone()).to_string());
    }

    fn apply_remote(&self, config: &AiSettings, creds: CredentialState, rev: u64) {
        self.saved.set(config.clone());
        self.credentials.set(creds);
        self.base_rev.set(rev);
        self.synced_rev.set(rev);
        self.conflict.set(false);
        let inline_now = chat().with_untracked(|c| c.inline) && config.enabled;
        self.inline.set(inline_now);
        self.inline_saved.set(inline_now);
        self.sync_config_fields(config);
        self.status.set(String::new());
    }

    fn reload_latest(&self) {
        let Some(service) = app_services().ai else {
            self.status.set(nsh_core::t!("ai.unavailable"));
            return;
        };
        let rev = service.revision();
        let config = service.settings();
        let creds = service.credential_state();
        self.apply_remote(&config, creds, rev);
    }
}

enum SaveOutcome {
    Saved {
        revision: u64,
        credentials: CredentialState,
        config: AiSettings,
    },
    Conflict {
        revision: u64,
        credentials: CredentialState,
        config: AiSettings,
    },
}

pub(super) fn form(rules_only: bool) -> impl IntoElement {
    let owner = Owner::current();
    let initial_service = app_services().ai;
    let config = initial_service
        .as_ref()
        .map(|s| s.settings())
        .unwrap_or_default();
    let initial_creds = initial_service
        .as_ref()
        .map(|s| s.credential_state())
        .unwrap_or_default();
    let initial_rev = initial_service.as_ref().map_or(0, |s| s.revision());
    let signals = FormSignals::new(rules_only, &config, initial_creds, initial_rev);
    let saved = signals.saved;
    let credentials = signals.credentials;
    let conflict = signals.conflict;
    let enabled = signals.enabled;
    let inline = signals.inline;
    let provider = signals.provider;
    let endpoint = signals.endpoint;
    let model = signals.model;
    let completion = signals.completion;
    let imports = signals.imports;
    let rounds = signals.rounds;
    let environment = signals.environment;
    let servers = signals.servers;
    let slots = signals.slots;
    let key = signals.key;
    let rules = signals.rules;
    let transport = signals.transport;
    let mcp = signals.mcp;
    let header = signals.header;
    let mcp_key = signals.mcp_key;
    let command = signals.command;
    let arguments = signals.arguments;
    let status = signals.status;
    let busy = crate::projects::local::<Saving>();
    effect(move || {
        let _ = ai::settings_revision();
        let Some(svc) = app_services().ai else {
            return;
        };
        let latest_rev = svc.revision();
        if latest_rev == signals.synced_rev.get_untracked() {
            return;
        }
        let latest_cfg = svc.settings();
        let latest_creds = svc.credential_state();
        if signals.matches_saved() {
            signals.apply_remote(&latest_cfg, latest_creds, latest_rev);
        } else if signals.rules_only {
            signals.saved.set(latest_cfg);
            signals.credentials.set(latest_creds);
            signals.base_rev.set(latest_rev);
            signals.synced_rev.set(latest_rev);
        } else {
            signals.saved.set(latest_cfg);
            signals.credentials.set(latest_creds);
            signals.synced_rev.set(latest_rev);
            signals.conflict.set(true);
        }
    });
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
    let form = col().gap_2().p_3().child(when(
        move || !rules_only && conflict.get(),
        move || {
            row()
                .test_id("assistant-config-conflict")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .bg(|| theme().card)
                .border_1()
                .border_color(crate::theme::warning)
                .child(lucide_icon(Lucide::TriangleExclamationPoint, 13.0, || {
                    color(crate::theme::warning())
                }))
                .child(
                    text(tr("ai.config_conflict"))
                        .flex_1()
                        .min_w(px(160.))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    secondary_button(tr("ai.config_reload"), move || signals.reload_latest())
                        .test_id("assistant-conflict-reload"),
                )
        },
    ));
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
                            .child(
                                scope_chip(
                                    tr("ai.mcp_off"),
                                    move || transport.get() == Transport::Off,
                                    move || {
                                        transport.set(Transport::Off);
                                        mcp_key.set(String::new());
                                    },
                                )
                                .test_id("assistant-mcp-off"),
                            )
                            .child(
                                scope_chip(
                                    tr("ai.mcp_http"),
                                    move || transport.get() == Transport::Http,
                                    move || transport.set(Transport::Http),
                                )
                                .test_id("assistant-mcp-http"),
                            )
                            .child(
                                scope_chip(
                                    tr("ai.mcp_stdio"),
                                    move || transport.get() == Transport::Stdio,
                                    move || {
                                        transport.set(Transport::Stdio);
                                        mcp_key.set(String::new());
                                    },
                                )
                                .test_id("assistant-mcp-stdio"),
                            ),
                    )
                    .child(dynamic(move || match transport.get() {
                        Transport::Off => col(),
                        Transport::Http => col()
                            .gap_2()
                            .child(field("ai.mcp_url", mcp))
                            .child(muted(tr("ai.mcp_url_hint")))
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
                    let Some(service) = app_services().ai else {
                        status.set(nsh_core::t!("ai.unavailable"));
                        return;
                    };
                    let previous = saved.get_untracked();
                    if rules_only {
                        let instructions = rules.get_untracked();
                        let suggestions = chat().with_untracked(|c| c.inline);
                        status.set(String::new());
                        busy.set(Saving(true));
                        crate::plugins::background_task(
                            move |_| {
                                service
                                    .configure_rules(instructions)
                                    .map(|()| SaveOutcome::Saved {
                                        revision: service.revision(),
                                        credentials: service.credential_state(),
                                        config: service.settings(),
                                    })
                                    .map_err(|e| e.to_string())
                            },
                            move |result| {
                                busy.set(Saving(false));
                                let message = match result {
                                    Ok(SaveOutcome::Saved {
                                        revision,
                                        credentials: state,
                                        config,
                                    }) => {
                                        let effective_inline = config.enabled && suggestions;
                                        if owner.is_live() {
                                            signals.saved.set(config.clone());
                                            signals.credentials.set(state);
                                            signals.base_rev.set(revision);
                                            signals.synced_rev.set(revision);
                                            signals.enabled.set(config.enabled);
                                            signals.provider.set(config.provider);
                                            signals.endpoint.set(config.endpoint.clone());
                                            signals.model.set(config.model.clone());
                                            signals.inline_saved.set(effective_inline);
                                        }
                                        ai::configured(false, effective_inline);
                                        let warning = credential_notice(state);
                                        if let Some(message) = &warning {
                                            store::set_status_custom(message.clone());
                                            ai::error(message);
                                        }
                                        warning.unwrap_or_else(|| nsh_core::t!("ai.saved"))
                                    }
                                    Ok(SaveOutcome::Conflict { .. }) => {
                                        nsh_core::t!("ai.config_conflict")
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
                        return;
                    }
                    let mode = transport.get_untracked();
                    let http = mode == Transport::Http;
                    let stdio = mode == Transport::Stdio;
                    let mcp_endpoint = match http_endpoint_value(mode, &mcp.get_untracked()) {
                        Ok(value) => value,
                        Err(HttpEndpointError::MissingUrl) => {
                            status.set(nsh_core::t!("ai.mcp_url_required"));
                            return;
                        }
                    };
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
                    let settings = AiSettings {
                        max_turns,
                        completion_model: completion.get_untracked(),
                        completion_imports: imports.get_untracked(),
                        mcp_servers,
                        mcp_env,
                        enabled: enabled.get_untracked(),
                        provider: provider.get_untracked(),
                        endpoint: endpoint.get_untracked(),
                        model: model.get_untracked(),
                        mcp_endpoint,
                        mcp_header: if http {
                            header.get_untracked().trim().to_owned()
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
                    };
                    let secret = key.get_untracked();
                    let mcp_secret = if http {
                        mcp_key.get_untracked()
                    } else {
                        String::new()
                    };
                    let suggestions = settings.enabled && inline.get_untracked();
                    let expected_rev = signals.base_rev.get_untracked();
                    status.set(String::new());
                    busy.set(Saving(true));
                    // A credential prompt can outlive the current form. Always
                    // publish the configuration in the owning project's scope.
                    crate::plugins::background_task(
                        move |_| {
                            let saved_ok = service
                                .configure_checked(expected_rev, settings, secret, mcp_secret)
                                .map_err(|e| e.to_string())?;
                            let revision = service.revision();
                            let credentials = service.credential_state();
                            let config = service.settings();
                            Ok(if saved_ok {
                                SaveOutcome::Saved {
                                    revision,
                                    credentials,
                                    config,
                                }
                            } else {
                                SaveOutcome::Conflict {
                                    revision,
                                    credentials,
                                    config,
                                }
                            })
                        },
                        move |result| {
                            busy.set(Saving(false));
                            let message = match result {
                                Ok(SaveOutcome::Saved {
                                    revision,
                                    credentials: state,
                                    config,
                                }) => {
                                    let reset = (previous.enabled && !config.enabled)
                                        || previous.provider != config.provider
                                        || previous.endpoint.trim_end_matches('/')
                                            != config.endpoint.trim().trim_end_matches('/');
                                    let effective_inline = config.enabled && suggestions;
                                    if owner.is_live() {
                                        signals.sync_config_fields(&config);
                                        signals.saved.set(config);
                                        signals.credentials.set(state);
                                        signals.base_rev.set(revision);
                                        signals.synced_rev.set(revision);
                                        signals.conflict.set(false);
                                        signals.inline_saved.set(effective_inline);
                                    }
                                    if reset {
                                        ai::history::save();
                                    }
                                    ai::configured(reset, effective_inline);
                                    let warning = credential_notice(state);
                                    if let Some(message) = &warning {
                                        store::set_status_custom(message.clone());
                                        ai::error(message);
                                    }
                                    warning.unwrap_or_else(|| nsh_core::t!("ai.saved"))
                                }
                                Ok(SaveOutcome::Conflict {
                                    revision,
                                    credentials: state,
                                    config,
                                }) => {
                                    if owner.is_live() {
                                        signals.saved.set(config);
                                        signals.credentials.set(state);
                                        signals.synced_rev.set(revision);
                                        signals.conflict.set(true);
                                    }
                                    ai::sync_settings_revision();
                                    nsh_core::t!("ai.config_conflict")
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
        .child(
            view()
                .test_id("assistant-status")
                .child(label(move || status.get())),
        )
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

const MAX_UI_ERROR_CHARS: usize = 280;
const MAX_UI_ERROR_SCAN_BYTES: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum McpErrorCategory {
    ToolExecution,
    ServerRpc,
    Protocol,
    Transport,
}

impl McpErrorCategory {
    const fn title_key(self) -> &'static str {
        match self {
            Self::ToolExecution => "ai.mcp_error_tool",
            Self::ServerRpc => "ai.mcp_error_rpc",
            Self::Protocol => "ai.mcp_error_protocol",
            Self::Transport => "ai.mcp_error_transport",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct McpToolError {
    category: McpErrorCategory,
    detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ToolStatus {
    #[default]
    None,
    Notice(&'static str),
    Error(McpToolError),
}

fn strip_ansi_and_normalize_ws(input: &str) -> String {
    let bounded = match input
        .char_indices()
        .find(|&(idx, _)| idx >= MAX_UI_ERROR_SCAN_BYTES)
    {
        Some((idx, _)) => &input[..idx],
        None => input,
    };
    let mut stripped = String::with_capacity(bounded.len().min(512));
    let mut chars = bounded.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(next) if next.is_control() => {
                    chars.next();
                }
                _ => {}
            }
            stripped.push(' ');
            continue;
        }
        if ch.is_control() {
            stripped.push(' ');
        } else {
            stripped.push(ch);
        }
    }
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn redact_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(scheme_pos) = rest.find("://") {
        let auth_start = scheme_pos + 3;
        out.push_str(&rest[..auth_start]);
        let after_scheme = &rest[auth_start..];
        let auth_end = after_scheme
            .find(['/', '?', '#', ' '])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..auth_end];
        if let Some(at_pos) = authority.rfind('@') {
            if at_pos > 0 {
                out.push_str("•••");
            }
            out.push_str(&authority[at_pos..]);
        } else {
            out.push_str(authority);
        }
        rest = &after_scheme[auth_end..];
    }
    out.push_str(rest);
    out
}

fn scan_unquoted_token_end(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b.is_ascii_whitespace()
            || matches!(b, b',' | b';' | b'&' | b'"' | b'\'' | b')' | b']' | b'}')
        {
            break;
        }
        idx += 1;
    }
    idx
}

fn match_scheme_secret(input: &str, start: usize, out: &mut String) -> Option<usize> {
    let bytes = input.as_bytes();
    if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        return None;
    }
    let kw = ["bearer ", "basic "].into_iter().find(|kw| {
        bytes
            .get(start..start + kw.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(kw.as_bytes()))
    })?;
    let mut val_start = start + kw.len();
    while bytes.get(val_start) == Some(&b' ') {
        val_start += 1;
    }
    let val_end = scan_unquoted_token_end(bytes, val_start);
    if val_end == val_start {
        return None;
    }
    out.push_str(&input[start..val_start]);
    out.push_str("•••");
    Some(val_end)
}

fn match_keyed_secret(input: &str, start: usize, out: &mut String) -> Option<usize> {
    const KEYS: &[&str] = &[
        "client_secret",
        "refresh_token",
        "access_token",
        "authorization",
        "x-api-key",
        "x_api_key",
        "password",
        "mcp_key",
        "api_key",
        "apikey",
        "id_token",
        "passwd",
        "secret",
        "token",
    ];
    let bytes = input.as_bytes();
    if start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || bytes[start - 1] == b'_'
            || bytes[start - 1] == b'-')
    {
        return None;
    }
    let open_quote = bytes
        .get(start)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''));
    let key_start = start + usize::from(open_quote.is_some());
    let key = KEYS.iter().copied().find(|k| {
        bytes
            .get(key_start..key_start + k.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(k.as_bytes()))
    })?;
    let mut pos = key_start + key.len();
    if let Some(q) = open_quote {
        if bytes.get(pos).copied() != Some(q) {
            return None;
        }
        pos += 1;
    } else if bytes
        .get(pos)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        return None;
    }
    while bytes.get(pos) == Some(&b' ') {
        pos += 1;
    }
    let sep = *bytes.get(pos)?;
    let colon_header =
        open_quote == Some(b'"') || matches!(key, "authorization" | "x-api-key" | "x_api_key");
    if sep != b'=' && !(sep == b':' && colon_header) {
        return None;
    }
    pos += 1;
    while bytes.get(pos) == Some(&b' ') {
        pos += 1;
    }
    if sep == b':'
        && key == "authorization"
        && (bytes
            .get(pos..pos + 7)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"bearer "))
            || bytes
                .get(pos..pos + 6)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"basic ")))
    {
        return None;
    }
    let val_quote = bytes
        .get(pos)
        .copied()
        .filter(|b| matches!(b, b'"' | b'\''));
    if let Some(q) = val_quote {
        let val_inner_start = pos + 1;
        let mut val_end = val_inner_start;
        let mut escaped = false;
        while val_end < bytes.len() {
            let b = bytes[val_end];
            if escaped {
                escaped = false;
                val_end += 1;
                continue;
            }
            if b == b'\\' {
                escaped = true;
                val_end += 1;
                continue;
            }
            if b == q {
                break;
            }
            val_end += 1;
        }
        if val_end == val_inner_start {
            return None;
        }
        out.push_str(&input[start..val_inner_start]);
        out.push_str("•••");
        if bytes.get(val_end).copied() == Some(q) {
            out.push(q as char);
            Some(val_end + 1)
        } else {
            Some(val_end)
        }
    } else {
        let val_end = scan_unquoted_token_end(bytes, pos);
        if val_end == pos {
            return None;
        }
        let raw_val = &input[pos..val_end];
        if sep == b':'
            && matches!(
                raw_val.to_ascii_lowercase().as_str(),
                "null" | "true" | "false"
            )
        {
            return None;
        }
        out.push_str(&input[start..pos]);
        out.push_str("•••");
        Some(val_end)
    }
}

fn redact_credential_patterns(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if let Some(next) = match_scheme_secret(input, i, &mut out) {
            i = next;
            continue;
        }
        if let Some(next) = match_keyed_secret(input, i, &mut out) {
            i = next;
            continue;
        }
        let ch = input[i..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn cap_error_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let cutoff = text
        .char_indices()
        .nth(max_chars.saturating_sub(1))
        .map_or(text.len(), |(idx, _)| idx);
    let mut clipped = text[..cutoff].trim_end().to_owned();
    clipped.push('…');
    clipped
}

fn sanitize_ui_error_text(raw: &str) -> String {
    let normalized = strip_ansi_and_normalize_ws(raw);
    if normalized.is_empty() {
        return normalized;
    }
    let scrubbed = redact_credential_patterns(&redact_url_userinfo(&normalized));
    cap_error_text(&scrubbed, MAX_UI_ERROR_CHARS)
}

fn is_mcp_protocol_error_message(raw: &str) -> bool {
    [
        "Invalid MCP protocol response",
        "Unsupported MCP protocol version",
        "Unexpected MCP response ID",
        "No matching MCP response",
        "Missing tool list",
        "Missing MCP tool result",
        "Reserved MCP tool name",
        "Invalid or duplicate MCP tool",
        "Too many MCP tool",
    ]
    .iter()
    .any(|prefix| raw.starts_with(prefix))
}

fn classify_tool_error(error: &open_deveco_core::CoreError) -> ToolStatus {
    use open_deveco_core::CoreError;
    if matches!(error, CoreError::ProcessFailed(msg) if msg == "Cancelled") {
        return ToolStatus::Notice("agent.cancelled");
    }
    let (is_invalid_input, raw) = match error {
        CoreError::InvalidInput(msg) => (true, msg.as_str()),
        CoreError::ProcessFailed(msg) | CoreError::Internal(msg) => (false, msg.as_str()),
        _ => (false, ""),
    };
    if let Some(detail) = raw.strip_prefix("MCP tool error:") {
        let clean = sanitize_ui_error_text(detail);
        let detail = if clean == "Tool execution failed" {
            String::new()
        } else {
            clean
        };
        return ToolStatus::Error(McpToolError {
            category: McpErrorCategory::ToolExecution,
            detail,
        });
    }
    if let Some(detail) = raw.strip_prefix("MCP server error ") {
        return ToolStatus::Error(McpToolError {
            category: McpErrorCategory::ServerRpc,
            detail: sanitize_ui_error_text(detail),
        });
    }
    if is_invalid_input && is_mcp_protocol_error_message(raw) {
        let stripped = raw
            .strip_prefix("Invalid MCP protocol response:")
            .unwrap_or(raw);
        return ToolStatus::Error(McpToolError {
            category: McpErrorCategory::Protocol,
            detail: sanitize_ui_error_text(stripped),
        });
    }
    let fallback = if raw.is_empty() {
        error.to_string()
    } else {
        raw.to_owned()
    };
    ToolStatus::Error(McpToolError {
        category: McpErrorCategory::Transport,
        detail: sanitize_ui_error_text(&fallback),
    })
}

fn classify_blocking_error(error: &impl std::fmt::Display) -> McpToolError {
    McpToolError {
        category: McpErrorCategory::Transport,
        detail: sanitize_ui_error_text(&error.to_string()),
    }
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
    let tool_status = signal(ToolStatus::None);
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
                        let Some(service) = app_services()
                            .ai
                            .and_then(|s| s.provider().ok().filter(|_| s.settings().enabled))
                        else {
                            tool_status.set(ToolStatus::Notice("ai.unavailable"));
                            return;
                        };
                        tool_status.set(ToolStatus::None);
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
                                    tool_status.set(ToolStatus::Notice("ai.mcp_empty"))
                                }
                                Ok(Ok(list)) => tools.set(list),
                                Ok(Err(e)) => {
                                    bound_result.set(None);
                                    tool_status.set(classify_tool_error(&e));
                                }
                                Err(e) => {
                                    bound_result.set(None);
                                    tool_status.set(ToolStatus::Error(classify_blocking_error(&e)));
                                }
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
                            tool_status.set(ToolStatus::Notice("agent.cancelled"));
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
                        tool_status.set(ToolStatus::None);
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
                            let Some(service) = app_services()
                                .ai
                                .and_then(|s| s.provider().ok().filter(|_| s.settings().enabled))
                            else {
                                tool_status.set(ToolStatus::Notice("ai.unavailable"));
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
                            tool_status.set(ToolStatus::None);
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
                                    Ok(Err(e)) => {
                                        bound_result.set(None);
                                        tool_status.set(classify_tool_error(&e));
                                    }
                                    Err(e) => {
                                        bound_result.set(None);
                                        tool_status
                                            .set(ToolStatus::Error(classify_blocking_error(&e)));
                                    }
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
            move || tool_status.with(|s| matches!(s, ToolStatus::Error(_))),
            move || {
                view()
                    .test_id("assistant-tool-error")
                    .accessible(true)
                    .label(move || match tool_status.get() {
                        ToolStatus::Error(err) => {
                            let detail = if err.detail.is_empty() {
                                nsh_core::t!("ai.mcp_error_empty_tool_detail")
                            } else {
                                err.detail
                            };
                            format!("{}: {}", nsh_core::t!(err.category.title_key()), detail)
                        }
                        _ => String::new(),
                    })
                    .w_full()
                    .min_w(px(0.0))
                    .px_2p5()
                    .py_2()
                    .rounded(move || theme().radius)
                    .bg(|| theme().destructive.opacity(0.10))
                    .border_1()
                    .border_color(|| theme().destructive.opacity(0.35))
                    .flex_col()
                    .gap_1()
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap_1p5()
                            .child(lucide_icon(Lucide::CircleX, 13.5, || {
                                color(theme().destructive)
                            }))
                            .child(
                                text(move || match tool_status.get() {
                                    ToolStatus::Error(err) => {
                                        nsh_core::t!(err.category.title_key())
                                    }
                                    _ => String::new(),
                                })
                                .test_id("assistant-tool-error-title")
                                .flex_1()
                                .min_w(px(0.0))
                                .whitespace_normal()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().destructive),
                            ),
                    )
                    .child(
                        text(move || match tool_status.get() {
                            ToolStatus::Error(err) if err.detail.is_empty() => {
                                nsh_core::t!("ai.mcp_error_empty_tool_detail")
                            }
                            ToolStatus::Error(err) => err.detail,
                            _ => String::new(),
                        })
                        .test_id("assistant-tool-error-detail")
                        .w_full()
                        .min_w(px(0.0))
                        .whitespace_normal()
                        .text_size(px(12.0))
                        .line_height(nsh_core::LineHeight::Normal)
                        .text_color(|| theme().foreground),
                    )
            },
        ))
        .child(when(
            move || tool_status.with(|s| matches!(s, ToolStatus::Notice(_))),
            move || {
                text(move || match tool_status.get() {
                    ToolStatus::Notice(key) => nsh_core::t!(key),
                    _ => String::new(),
                })
                .test_id("assistant-tool-notice")
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground)
            },
        ))
        .child(when(
            move || bound_result.with(Option::is_some),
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
                        ai::attach_tool_result(output);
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
        tools_error: Mutex<Option<open_deveco_core::CoreError>>,
        call_error: Mutex<Option<open_deveco_core::CoreError>>,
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
            if let Some(err) = self.tools_error.lock().unwrap().take() {
                return Err(err);
            }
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
            } else if let Some(err) = self.call_error.lock().unwrap().take() {
                return Err(err);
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

    struct StoredDiskProfile {
        settings: AiSettings,
        stored_key: Option<String>,
        stored_mcp_key: Option<String>,
    }

    impl StoredDiskProfile {
        fn encode(&self) -> Vec<u8> {
            let mut value = serde_json::to_value(&self.settings).unwrap();
            value["_credential_refs"] = serde_json::json!([self.stored_key, self.stored_mcp_key]);
            serde_json::to_vec_pretty(&value).unwrap()
        }

        fn decode(bytes: &[u8]) -> Self {
            let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let refs = value
                .get_mut("_credential_refs")
                .map(serde_json::Value::take)
                .and_then(|v| serde_json::from_value::<[Option<String>; 2]>(v).ok())
                .unwrap_or([None, None]);
            let settings: AiSettings = serde_json::from_value(value).unwrap();
            Self {
                settings,
                stored_key: refs[0].clone(),
                stored_mcp_key: refs[1].clone(),
            }
        }
    }

    struct SharedFileStore {
        dir: std::path::PathBuf,
        path: std::path::PathBuf,
        lock: Mutex<()>,
        revision: std::sync::atomic::AtomicU64,
        vault: Mutex<(Option<String>, Option<String>)>,
        requests: Mutex<Vec<String>>,
    }

    impl Drop for SharedFileStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl SharedFileStore {
        fn new(initial: AiSettings, api_key: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let dir = std::env::temp_dir().join(format!(
                "open-deveco-ai-win-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("assistant.json");
            let stored = StoredDiskProfile {
                settings: initial,
                stored_key: Some("ref-1".into()),
                stored_mcp_key: None,
            };
            std::fs::write(&path, stored.encode()).unwrap();
            Self {
                dir,
                path,
                lock: Mutex::new(()),
                revision: std::sync::atomic::AtomicU64::new(1),
                vault: Mutex::new((Some(api_key.to_owned()), None)),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn read_profile(&self) -> StoredDiskProfile {
            let bytes = std::fs::read(&self.path).unwrap();
            StoredDiskProfile::decode(&bytes)
        }

        fn write_profile(&self, settings: AiSettings, api_key: String, mcp_key: String) {
            let prev = self.read_profile();
            let mut vault = self.vault.lock().unwrap();
            let same_api = prev.settings.enabled
                && settings.enabled
                && prev.settings.provider == settings.provider
                && prev.settings.endpoint == settings.endpoint;
            let same_mcp = prev.settings.enabled
                && settings.enabled
                && prev.settings.mcp_endpoint == settings.mcp_endpoint
                && prev.settings.mcp_header == settings.mcp_header;
            let next_api = if !settings.enabled {
                None
            } else if !api_key.is_empty() {
                Some(api_key)
            } else if same_api {
                vault.0.clone()
            } else {
                None
            };
            let next_mcp = if !settings.enabled || settings.mcp_endpoint.is_empty() {
                None
            } else if !mcp_key.is_empty() {
                Some(mcp_key)
            } else if same_mcp {
                vault.1.clone()
            } else {
                None
            };
            *vault = (next_api.clone(), next_mcp.clone());
            let next = StoredDiskProfile {
                settings,
                stored_key: next_api.map(|_| "ref-api".to_owned()),
                stored_mcp_key: next_mcp.map(|_| "ref-mcp".to_owned()),
            };
            std::fs::write(&self.path, next.encode()).unwrap();
            self.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    struct CapturingAiProvider {
        store: Arc<SharedFileStore>,
        model: String,
        key: String,
    }

    impl AiProvider for CapturingAiProvider {
        fn stream(
            &self,
            request: &AiRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(&str),
        ) -> CoreResult<()> {
            self.store
                .requests
                .lock()
                .unwrap()
                .push(request.prompt.clone());
            emit(&format!(
                "Reply[{}/{}]: {}",
                self.model, self.key, request.prompt
            ));
            Ok(())
        }

        fn agent_with_usage(
            &self,
            request: &AiRequest,
            cancel: &AtomicBool,
            tools: &[McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
            _: &mut dyn FnMut(open_deveco_core::ai::AiUsage),
        ) -> CoreResult<()> {
            if let Some(tool) = tools.first() {
                let _ = call(&tool.name, "{}")?;
            }
            self.stream(request, cancel, emit)
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(Vec::new())
        }

        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            Ok(String::new())
        }
    }

    struct SharedFileAiService {
        store: Arc<SharedFileStore>,
    }

    impl AiService for SharedFileAiService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            let profile = self.store.read_profile();
            if !profile.settings.enabled {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "Assistant is disabled".into(),
                ));
            }
            let key = self
                .store
                .vault
                .lock()
                .unwrap()
                .0
                .clone()
                .unwrap_or_default();
            Ok(Arc::new(CapturingAiProvider {
                store: self.store.clone(),
                model: profile.settings.model,
                key,
            }))
        }

        fn settings(&self) -> AiSettings {
            self.store.read_profile().settings
        }

        fn revision(&self) -> u64 {
            self.store.revision.load(Ordering::Acquire)
        }

        fn credential_state(&self) -> CredentialState {
            let profile = self.store.read_profile();
            let vault = self.store.vault.lock().unwrap();
            let api = if profile.stored_key.is_some() && vault.0.is_some() {
                CredentialStatus::Stored
            } else {
                CredentialStatus::Empty
            };
            let mcp = if profile.stored_mcp_key.is_some() && vault.1.is_some() {
                CredentialStatus::Stored
            } else {
                CredentialStatus::Empty
            };
            CredentialState {
                api,
                mcp,
                cleanup_failed: false,
            }
        }

        fn configure(&self, settings: AiSettings, key: String) -> CoreResult<()> {
            self.configure_with_mcp(settings, key, String::new())
        }

        fn configure_with_mcp(
            &self,
            settings: AiSettings,
            key: String,
            mcp_key: String,
        ) -> CoreResult<()> {
            let _guard = self.store.lock.lock().unwrap();
            self.store.write_profile(settings, key, mcp_key);
            Ok(())
        }

        fn configure_rules(&self, instructions: String) -> CoreResult<()> {
            let _guard = self.store.lock.lock().unwrap();
            let mut profile = self.store.read_profile().settings;
            profile.instructions = instructions;
            self.store
                .write_profile(profile, String::new(), String::new());
            Ok(())
        }

        fn configure_prompt_templates(
            &self,
            templates: Vec<open_deveco_core::ai::PromptTemplate>,
        ) -> CoreResult<()> {
            let _guard = self.store.lock.lock().unwrap();
            let mut profile = self.store.read_profile().settings;
            profile.prompt_templates = templates;
            self.store
                .write_profile(profile, String::new(), String::new());
            Ok(())
        }

        fn configure_checked(
            &self,
            expected_revision: u64,
            settings: AiSettings,
            key: String,
            mcp_key: String,
        ) -> CoreResult<bool> {
            let _guard = self.store.lock.lock().unwrap();
            if self.store.revision.load(Ordering::Acquire) != expected_revision {
                return Ok(false);
            }
            self.store.write_profile(settings, key, mcp_key);
            Ok(true)
        }
    }

    struct TestAgentSession {
        root: std::path::PathBuf,
        pending: Mutex<Option<open_deveco_core::mcp::Approval>>,
        decision: Mutex<Option<(u64, bool)>>,
    }

    impl open_deveco_core::mcp::AgentSession for TestAgentSession {
        fn tools(&self) -> Vec<McpTool> {
            vec![McpTool {
                name: "workspace_edit".into(),
                description: "Workspace edit".into(),
                input_schema: "{}".into(),
            }]
        }

        fn call(&self, _: &str, _: &str, cancel: &AtomicBool) -> CoreResult<String> {
            *self.pending.lock().unwrap() = Some(open_deveco_core::mcp::Approval {
                id: 77,
                tool: "workspace_edit",
                details: format!("Confirm for {}", self.root.display()),
            });
            let deadline = Instant::now() + Duration::from_secs(3);
            while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                if let Some((77, allow)) = self.decision.lock().unwrap().take() {
                    return if allow {
                        Ok("Applied".into())
                    } else {
                        Err(open_deveco_core::CoreError::ProcessFailed("Denied".into()))
                    };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(open_deveco_core::CoreError::ProcessFailed(
                "Cancelled".into(),
            ))
        }

        fn poll(
            &self,
            _: &mut dyn FnMut() -> open_deveco_core::mcp::View,
        ) -> Option<open_deveco_core::mcp::Approval> {
            self.pending.lock().unwrap().take()
        }

        fn decide(&self, id: u64, permit: bool) {
            *self.decision.lock().unwrap() = Some((id, permit));
        }

        fn stop(&self) {}
    }

    struct TestMcpService;

    impl open_deveco_core::mcp::Service for TestMcpService {
        fn agent(
            &self,
            project: open_deveco_core::ProjectInfo,
            _: std::collections::BTreeSet<String>,
        ) -> CoreResult<Arc<dyn open_deveco_core::mcp::AgentSession>> {
            Ok(Arc::new(TestAgentSession {
                root: project.root,
                pending: Mutex::new(None),
                decision: Mutex::new(None),
            }))
        }

        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }

        fn tools(&self) -> Vec<open_deveco_core::mcp::Tool> {
            Vec::new()
        }

        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: open_deveco_core::mcp::Settings,
        ) -> CoreResult<Arc<dyn open_deveco_core::mcp::Session>> {
            Err(open_deveco_core::CoreError::NotImplemented("test"))
        }
    }

    #[derive(Clone)]
    struct MultiWindowFixture {
        store: Arc<SharedFileStore>,
        services_a: AppServices,
        services_b: AppServices,
        appearance: crate::Appearance,
    }

    static MULTI_FIXTURE: Mutex<Option<MultiWindowFixture>> = Mutex::new(None);

    struct MultiFixtureGuard(crate::store::mcp::test_support::TestServiceGuard);
    impl Drop for MultiFixtureGuard {
        fn drop(&mut self) {
            *MULTI_FIXTURE.lock().unwrap() = None;
        }
    }

    #[component]
    fn TwoAssistantWindows() -> impl IntoElement {
        let fixture = MULTI_FIXTURE
            .lock()
            .unwrap()
            .clone()
            .expect("multi fixture");
        let root_a = fixture.store.dir.join("proj-a");
        let root_b = fixture.store.dir.join("proj-b");
        let svc_a = fixture.services_a;
        let svc_b = fixture.services_b;
        let appearance = fixture.appearance;
        view()
            .child(
                crate::desktop_window()
                    .id("win-a".to_owned())
                    .title(|| "Window A".to_owned())
                    .default_size(size(px(760.), px(1160.)))
                    .content(move || {
                        let _poll = set_interval(Duration::from_millis(10), ai::poll);
                        crate::projects::mount_test_panel(
                            10,
                            "win-a",
                            root_a.clone(),
                            svc_a.clone(),
                            appearance,
                            panel,
                        )
                    }),
            )
            .child(
                crate::desktop_window()
                    .id("win-b".to_owned())
                    .title(|| "Window B".to_owned())
                    .default_size(size(px(760.), px(1160.)))
                    .content(move || {
                        let _poll = set_interval(Duration::from_millis(10), ai::poll);
                        crate::projects::mount_test_panel(
                            11,
                            "win-b",
                            root_b.clone(),
                            svc_b.clone(),
                            appearance,
                            panel,
                        )
                    }),
            )
    }

    fn run_cross_window_assistant_suite(appearance: crate::Appearance) -> Result<(), String> {
        let initial = AiSettings {
            enabled: true,
            provider: Provider::OpenAi,
            endpoint: "https://api.example/v1".into(),
            model: "model-alpha".into(),
            instructions: "initial rules".into(),
            ..Default::default()
        };
        let store = Arc::new(SharedFileStore::new(initial, "key-alpha"));
        let old = crate::services::default_services();
        let services_a = AppServices {
            ai: Some(Arc::new(SharedFileAiService {
                store: store.clone(),
            })),
            ..old.clone()
        };
        let services_b = AppServices {
            ai: Some(Arc::new(SharedFileAiService {
                store: store.clone(),
            })),
            ..old
        };
        let mcp_guard =
            crate::store::mcp::test_support::install_test_service(Arc::new(TestMcpService));
        *MULTI_FIXTURE.lock().unwrap() = Some(MultiWindowFixture {
            store: store.clone(),
            services_a,
            services_b,
            appearance,
        });
        let _guard = MultiFixtureGuard(mcp_guard);

        let mut cfg = nsh_engine::EngineConfig::new(nsh_engine::Root::of::<TwoAssistantWindows>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        let timeout = Duration::from_secs(3);
        ui.wait_for("id:win-a >> id:assistant-prompt")?;
        ui.wait_for("id:win-b >> id:assistant-prompt")?;
        let ids = ui.window_ids()?;
        assert!(
            ids.contains(&"win-a".to_owned()) && ids.contains(&"win-b".to_owned()),
            "{ids:?}"
        );

        // 1. Conversations and one-time tool authorization stay strictly isolated per window.
        ui.press("id:win-a >> id:assistant-agent")?;
        ui.type_text("id:win-a >> id:assistant-prompt", "Use local tool")?;
        ui.press("id:win-a >> id:assistant-send")?;
        ui.wait_for("id:win-a >> id:agent-consent")?;
        ui.wait_for("id:win-a >> id:agent-allow")?;
        assert_eq!(ui.screen().count("id:win-b >> id:agent-consent")?, 0);
        ui.press("id:win-a >> id:agent-allow")?;
        ui.wait_for("id:win-a >> text:Reply[model-alpha/key-alpha]: Use local tool")?;
        ui.press("id:win-a >> id:assistant-agent")?;

        ui.type_text("id:win-b >> id:assistant-prompt", "Private B question")?;
        ui.press("id:win-b >> id:assistant-send")?;
        ui.wait_for("id:win-b >> text:Reply[model-alpha/key-alpha]: Private B question")?;
        assert_eq!(ui.screen().count("id:win-b >> text:Use local tool")?, 0);
        assert_eq!(ui.screen().count("id:win-a >> text:Private B question")?, 0);

        // 2. Switching model and credentials in A updates B's open Model page, credential state, and chat badge.
        ui.press("id:win-b >> Model")?;
        ui.wait_for("id:win-b >> id:ai.model")?;
        assert_eq!(
            ui.screen().input_text("id:win-b >> id:ai.model")?,
            Some("model-alpha")
        );
        ui.wait_for(
            "id:win-b >> text:Saved in the system credential store. Leave blank to keep the key for the same service.",
        )?;

        ui.press("id:win-a >> Model")?;
        ui.wait_for("id:win-a >> id:ai.model")?;
        ui.clear("id:win-a >> id:ai.model")?;
        ui.type_text("id:win-a >> id:ai.model", "model-beta")?;
        ui.type_text("id:win-a >> id:ai.key", "key-beta")?;
        ui.press("id:win-a >> id:assistant-save")?;
        ui.wait_for("id:win-a >> text:Settings saved")?;

        ui.wait_until("window B model synced", timeout, |s| {
            s.input_text("id:win-b >> id:ai.model").ok().flatten() == Some("model-beta")
        })?;
        ui.wait_for(
            "id:win-b >> text:Saved in the system credential store. Leave blank to keep the key for the same service.",
        )?;

        ui.press("id:win-b >> id:assistant-close")?;
        ui.wait_for("id:win-b >> text:model-beta")?;
        ui.type_text("id:win-b >> id:assistant-prompt", "After switch")?;
        ui.press("id:win-b >> id:assistant-send")?;
        ui.wait_for("id:win-b >> text:Reply[model-beta/key-beta]: After switch")?;

        // 3. Disabling Assistant in A immediately disables B and blocks any new send attempts.
        ui.press("id:win-a >> id:assistant-enable")?;
        ui.press("id:win-a >> id:assistant-save")?;
        ui.wait_for("id:win-a >> text:Settings saved")?;
        ui.wait_for(
            "id:win-b >> text:Disabled. Connect a local model or configure a provider to get started.",
        )?;

        let count_before_blocked = store.requests.lock().unwrap().len();
        ui.type_text("id:win-b >> id:assistant-prompt", "Blocked send")?;
        ui.press("id:win-b >> id:assistant-send")?;
        ui.wait_for("id:win-b >> id:assistant-error")?;
        ui.wait_until("disabled error shown in chat", timeout, |s| {
            s.count(
                "id:win-b >> text:Disabled. Connect a local model or configure a provider to get started.",
            )
            .ok()
                == Some(2)
        })?;
        assert_eq!(store.requests.lock().unwrap().len(), count_before_blocked);

        // 4. Saving Rules only in B preserves A's disabled status and switched model.
        ui.press("id:win-b >> id:assistant-disabled-configure")?;
        ui.wait_for("id:win-b >> Rules")?;
        ui.press("id:win-b >> Rules")?;
        ui.wait_for("id:win-b >> id:ai.rules")?;
        ui.clear("id:win-b >> id:ai.rules")?;
        ui.type_text("id:win-b >> id:ai.rules", "Rules from B only")?;
        ui.press("id:win-b >> id:assistant-save")?;
        ui.wait_for("id:win-b >> text:Settings saved")?;
        let disk = store.read_profile().settings;
        assert!(!disk.enabled);
        assert_eq!(disk.model, "model-beta");
        assert_eq!(disk.instructions, "Rules from B only");

        ui.press("id:win-b >> id:assistant-close")?;
        ui.wait_for(
            "id:win-b >> text:Disabled. Connect a local model or configure a provider to get started.",
        )?;

        // 5. Dirty stale Model draft in B detects conflict, refuses stale overwrite, and reloads cleanly.
        ui.press("id:win-a >> id:assistant-enable")?;
        ui.clear("id:win-a >> id:ai.model")?;
        ui.type_text("id:win-a >> id:ai.model", "model-gamma")?;
        ui.press("id:win-a >> id:assistant-save")?;
        ui.wait_for("id:win-a >> text:Settings saved")?;

        ui.wait_for("id:win-b >> text:model-gamma")?;
        ui.press("id:win-b >> id:assistant-model-button")?;
        ui.wait_until("window B loaded model-gamma", timeout, |s| {
            s.input_text("id:win-b >> id:ai.model").ok().flatten() == Some("model-gamma")
        })?;
        ui.clear("id:win-b >> id:ai.model")?;
        ui.type_text("id:win-b >> id:ai.model", "stale-draft-b")?;

        ui.press("id:win-a >> id:assistant-enable")?;
        ui.press("id:win-a >> id:assistant-save")?;
        ui.wait_for("id:win-a >> text:Settings saved")?;

        ui.wait_for("id:win-b >> id:assistant-config-conflict")?;
        assert_eq!(
            ui.screen().input_text("id:win-b >> id:ai.model")?,
            Some("stale-draft-b")
        );
        ui.press("id:win-b >> id:assistant-save")?;
        ui.wait_until("conflict save status shown", timeout, |s| {
            s.count(
                "id:win-b >> text:Assistant settings changed in another window. Reload latest settings before saving.",
            )
            .ok()
                == Some(2)
        })?;
        let disk = store.read_profile().settings;
        assert!(!disk.enabled);
        assert_eq!(disk.model, "model-gamma");

        ui.press("id:win-b >> id:assistant-conflict-reload")?;
        ui.wait_for_gone("id:win-b >> id:assistant-config-conflict", timeout)?;
        assert_eq!(
            ui.screen().input_text("id:win-b >> id:ai.model")?,
            Some("model-gamma")
        );
        assert!(!ui.screen().selected("id:win-b >> id:assistant-enable")?);
        Ok(())
    }

    #[test]
    fn two_windows_sync_ai_settings_reject_stale_draft_preserve_rules_and_isolate_chats_across_themes()
    -> Result<(), String> {
        run_cross_window_assistant_suite(crate::Appearance::Light)?;
        run_cross_window_assistant_suite(crate::Appearance::Dark)
    }

    #[test]
    fn http_transport_endpoint_validation_and_transport_inference() {
        assert_eq!(
            http_endpoint_value(Transport::Http, ""),
            Err(HttpEndpointError::MissingUrl)
        );
        assert_eq!(
            http_endpoint_value(Transport::Http, "   \t\n  "),
            Err(HttpEndpointError::MissingUrl)
        );
        assert_eq!(
            http_endpoint_value(Transport::Http, "  http://127.0.0.1:8080/mcp  "),
            Ok("http://127.0.0.1:8080/mcp".into())
        );
        assert_eq!(http_endpoint_value(Transport::Off, "  "), Ok(String::new()));
        assert_eq!(http_endpoint_value(Transport::Stdio, ""), Ok(String::new()));

        assert_eq!(transport_of(&AiSettings::default()), Transport::Off);
        assert_eq!(
            transport_of(&AiSettings {
                mcp_endpoint: "http://127.0.0.1:8080/mcp".into(),
                ..Default::default()
            }),
            Transport::Http
        );
        assert_eq!(
            transport_of(&AiSettings {
                mcp_command: "/usr/local/bin/mcp".into(),
                ..Default::default()
            }),
            Transport::Stdio
        );
    }

    #[test]
    fn http_transport_validation_persistence_and_off_reset_across_themes() -> Result<(), String> {
        struct StrictHttpMcpService {
            store: Arc<SharedFileStore>,
            save_calls: std::sync::atomic::AtomicUsize,
        }

        fn validate_http_url(url: &str) -> CoreResult<()> {
            let trimmed = url.trim();
            if trimmed.is_empty() {
                return Ok(());
            }
            let Some((scheme, rest)) = trimmed.split_once("://") else {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "Invalid endpoint URL".into(),
                ));
            };
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            if authority.is_empty() || authority.contains('@') || trimmed.contains(['?', '#', '\\'])
            {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "Invalid endpoint URL".into(),
                ));
            }
            let host = authority
                .strip_prefix('[')
                .and_then(|s| s.split(']').next())
                .unwrap_or_else(|| authority.split(':').next().unwrap_or_default());
            let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
            if scheme != "https" && !(scheme == "http" && loopback) {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    "Use HTTPS or a loopback endpoint".into(),
                ));
            }
            Ok(())
        }

        impl AiService for StrictHttpMcpService {
            fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
                SharedFileAiService {
                    store: self.store.clone(),
                }
                .provider()
            }

            fn settings(&self) -> AiSettings {
                self.store.read_profile().settings
            }

            fn revision(&self) -> u64 {
                self.store.revision.load(Ordering::Acquire)
            }

            fn credential_state(&self) -> CredentialState {
                SharedFileAiService {
                    store: self.store.clone(),
                }
                .credential_state()
            }

            fn configure(&self, settings: AiSettings, key: String) -> CoreResult<()> {
                self.configure_with_mcp(settings, key, String::new())
            }

            fn configure_with_mcp(
                &self,
                settings: AiSettings,
                key: String,
                mcp_key: String,
            ) -> CoreResult<()> {
                self.save_calls.fetch_add(1, Ordering::AcqRel);
                validate_http_url(&settings.mcp_endpoint)?;
                let _guard = self.store.lock.lock().unwrap();
                self.store.write_profile(settings, key, mcp_key);
                Ok(())
            }
        }

        fn run_suite(appearance: crate::Appearance) -> Result<(), String> {
            let old = crate::services::default_services();
            let _restore = Restore(old.clone());
            let initial = AiSettings {
                enabled: true,
                provider: Provider::Ollama,
                endpoint: "http://127.0.0.1:11434".into(),
                model: "qwen2.5-coder".into(),
                ..Default::default()
            };
            let store = Arc::new(SharedFileStore::new(initial, "api-key-1"));
            let service = Arc::new(StrictHttpMcpService {
                store: store.clone(),
                save_calls: std::sync::atomic::AtomicUsize::new(0),
            });
            crate::services::set_app_services(AppServices {
                ai: Some(service.clone()),
                ..old
            });
            let dark = matches!(appearance, crate::Appearance::Dark);

            fn render_http_harness(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::theme::preview(
                    open_deveco_core::ThemeSettings {
                        mode,
                        ..Default::default()
                    },
                    None,
                );
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                panel()
            }

            #[component]
            fn LightHarness() -> impl IntoElement {
                render_http_harness(open_deveco_core::ThemeMode::Light)
            }

            #[component]
            fn DarkHarness() -> impl IntoElement {
                render_http_harness(open_deveco_core::ThemeMode::Dark)
            }

            let root = if dark {
                nsh_testing::windowed_root::<DarkHarness>()
            } else {
                nsh_testing::windowed_root::<LightHarness>()
            };
            let mut cfg = nsh_engine::EngineConfig::new(root);
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.viewport = nsh_engine::Size::new(px(660.), px(1160.));
            let mut ui = nsh_testing::Headless::start(cfg).unwrap();
            let timeout = Duration::from_secs(2);

            ui.wait_for("id:assistant-model-button")?;
            ui.press("id:assistant-model-button")?;
            ui.wait_for("id:assistant-mcp-http")?;
            assert!(ui.screen().selected("id:assistant-mcp-off")?);

            // Switch to HTTP mode: URL label drops `(optional)` and shows required hint.
            ui.press("id:assistant-mcp-http")?;
            ui.wait_for("id:ai.mcp_url")?;
            ui.wait_for("Required in HTTP mode. Use HTTPS or a loopback HTTP URL.")?;
            assert_eq!(ui.screen().count("text:MCP endpoint (optional)")?, 0);

            // Edit draft fields, keep endpoint blank, and verify Save blocks cleanly.
            ui.clear("id:ai.model")?;
            ui.type_text("id:ai.model", "draft-model")?;
            ui.type_text("id:ai.mcp_header", "X-Draft")?;
            ui.type_text("id:ai.mcp_key", "secret-draft")?;
            ui.press("id:assistant-save")?;
            ui.wait_for("id:assistant-status >> text:Enter an MCP HTTP endpoint URL.")?;
            assert_eq!(service.save_calls.load(Ordering::Acquire), 0);
            assert!(store.read_profile().settings.mcp_endpoint.is_empty());
            assert!(ui.screen().selected("id:assistant-mcp-http")?);
            assert_eq!(ui.screen().input_text("id:ai.mcp_header")?, Some("X-Draft"));
            assert_eq!(ui.screen().input_text("id:ai.model")?, Some("draft-model"));

            // Whitespace-only endpoint must also be blocked before touching persistence.
            ui.type_text("id:ai.mcp_url", "   ")?;
            ui.press("id:assistant-save")?;
            ui.wait_for("id:assistant-status >> text:Enter an MCP HTTP endpoint URL.")?;
            assert_eq!(service.save_calls.load(Ordering::Acquire), 0);
            assert!(ui.screen().selected("id:assistant-mcp-http")?);

            // Malformed URL rejected cleanly by service validator while preserving drafts.
            ui.clear("id:ai.mcp_url")?;
            ui.type_text("id:ai.mcp_url", "not a url")?;
            ui.press("id:assistant-save")?;
            ui.wait_for("id:assistant-status >> text:invalid input: Invalid endpoint URL")?;
            assert!(store.read_profile().settings.mcp_endpoint.is_empty());
            assert!(ui.screen().selected("id:assistant-mcp-http")?);
            assert_eq!(ui.screen().input_text("id:ai.mcp_header")?, Some("X-Draft"));

            // Non-loopback HTTP URL rejected while preserving drafts.
            ui.clear("id:ai.mcp_url")?;
            ui.type_text("id:ai.mcp_url", "http://example.com/mcp")?;
            ui.press("id:assistant-save")?;
            ui.wait_for(
                "id:assistant-status >> text:invalid input: Use HTTPS or a loopback endpoint",
            )?;
            assert!(store.read_profile().settings.mcp_endpoint.is_empty());
            assert!(ui.screen().selected("id:assistant-mcp-http")?);

            // Acceptable loopback HTTP URL with outer whitespace trims, saves, and restores on reopen.
            ui.clear("id:ai.mcp_url")?;
            ui.type_text("id:ai.mcp_url", "  http://127.0.0.1:8080/mcp  ")?;
            ui.clear("id:ai.mcp_header")?;
            ui.type_text("id:ai.mcp_header", "  X-Mcp-Auth  ")?;
            ui.press("id:assistant-save")?;
            ui.wait_for("id:assistant-status >> text:Settings saved")?;
            let saved = store.read_profile();
            assert_eq!(saved.settings.mcp_endpoint, "http://127.0.0.1:8080/mcp");
            assert_eq!(saved.settings.mcp_header, "X-Mcp-Auth");
            assert_eq!(saved.settings.model, "draft-model");
            assert_eq!(
                store.vault.lock().unwrap().1.as_deref(),
                Some("secret-draft")
            );

            ui.press("id:assistant-close")?;
            ui.wait_for("id:assistant-model-button")?;
            ui.press("id:assistant-model-button")?;
            ui.wait_for("id:ai.mcp_url")?;
            assert!(ui.screen().selected("id:assistant-mcp-http")?);
            assert_eq!(
                ui.screen().input_text("id:ai.mcp_url")?,
                Some("http://127.0.0.1:8080/mcp")
            );
            assert_eq!(
                ui.screen().input_text("id:ai.mcp_header")?,
                Some("X-Mcp-Auth")
            );

            // Explicit switch to Off clears persisted MCP transport and restores Off on reopen.
            ui.press("id:assistant-mcp-off")?;
            ui.wait_for_gone("id:ai.mcp_url", timeout)?;
            ui.press("id:assistant-save")?;
            ui.wait_for("id:assistant-status >> text:Settings saved")?;
            let off = store.read_profile();
            assert!(off.settings.mcp_endpoint.is_empty());
            assert!(off.settings.mcp_header.is_empty());
            assert!(off.settings.mcp_command.is_empty());
            assert_eq!(store.vault.lock().unwrap().1, None);

            ui.press("id:assistant-close")?;
            ui.wait_for("id:assistant-model-button")?;
            ui.press("id:assistant-model-button")?;
            ui.wait_for("id:assistant-mcp-off")?;
            assert!(ui.screen().selected("id:assistant-mcp-off")?);
            assert!(!ui.screen().selected("id:assistant-mcp-http")?);
            assert_eq!(ui.screen().count("id:ai.mcp_url")?, 0);
            Ok(())
        }

        run_suite(crate::Appearance::Light)?;
        run_suite(crate::Appearance::Dark)
    }

    #[test]
    fn mcp_error_classifier_sanitizes_redacts_and_categorizes_all_branches() {
        use open_deveco_core::CoreError;

        let tool_err = classify_tool_error(&CoreError::ProcessFailed(
            "MCP tool error: Denied Bearer sk-secret-123".into(),
        ));
        assert_eq!(
            tool_err,
            ToolStatus::Error(McpToolError {
                category: McpErrorCategory::ToolExecution,
                detail: "Denied Bearer •••".into(),
            })
        );

        let empty_tool_err = classify_tool_error(&CoreError::ProcessFailed(
            "MCP tool error: Tool execution failed".into(),
        ));
        assert_eq!(
            empty_tool_err,
            ToolStatus::Error(McpToolError {
                category: McpErrorCategory::ToolExecution,
                detail: String::new(),
            })
        );

        let rpc_err = classify_tool_error(&CoreError::ProcessFailed(
            "MCP server error (-32602): Missing arg with https://alice:pass@127.0.0.1/mcp?token=tok1".into(),
        ));
        assert_eq!(
            rpc_err,
            ToolStatus::Error(McpToolError {
                category: McpErrorCategory::ServerRpc,
                detail: "(-32602): Missing arg with https://•••@127.0.0.1/mcp?token=•••".into(),
            })
        );

        let proto_err = classify_tool_error(&CoreError::InvalidInput(
            "Invalid MCP protocol response: mismatched response id".into(),
        ));
        assert_eq!(
            proto_err,
            ToolStatus::Error(McpToolError {
                category: McpErrorCategory::Protocol,
                detail: "mismatched response id".into(),
            })
        );

        let transport_err = classify_tool_error(&CoreError::ProcessFailed(format!(
            "\x1b[31mConnection reset\n\tapi_key=leak99 {}",
            "X".repeat(400)
        )));
        let ToolStatus::Error(transport) = transport_err else {
            panic!("expected transport error");
        };
        assert_eq!(transport.category, McpErrorCategory::Transport);
        assert!(!transport.detail.contains("leak99"));
        assert!(!transport.detail.contains('\n'));
        assert!(!transport.detail.contains('\x1b'));
        assert!(transport.detail.ends_with('…'));
        assert!(transport.detail.chars().count() <= MAX_UI_ERROR_CHARS);

        assert_eq!(
            classify_tool_error(&CoreError::ProcessFailed("Cancelled".into())),
            ToolStatus::Notice("agent.cancelled")
        );
    }

    #[test]
    fn mcp_tool_failures_render_categorized_errors_and_never_enable_attach() -> Result<(), String> {
        use open_deveco_core::CoreError;

        fn run_suite(appearance: crate::Appearance) -> Result<(), String> {
            let old = crate::services::default_services();
            let _restore = Restore(old.clone());
            let service = Arc::new(MockService {
                provider: Arc::new(MockProvider {
                    listed: AtomicBool::new(true),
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
            let dark = matches!(appearance, crate::Appearance::Dark);

            fn render_tools_harness(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::theme::preview(
                    open_deveco_core::ThemeSettings {
                        mode,
                        ..Default::default()
                    },
                    None,
                );
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                panel()
            }

            #[component]
            fn LightToolsHarness() -> impl IntoElement {
                render_tools_harness(open_deveco_core::ThemeMode::Light)
            }

            #[component]
            fn DarkToolsHarness() -> impl IntoElement {
                render_tools_harness(open_deveco_core::ThemeMode::Dark)
            }

            let root = if dark {
                nsh_testing::windowed_root::<DarkToolsHarness>()
            } else {
                nsh_testing::windowed_root::<LightToolsHarness>()
            };
            let mut cfg = nsh_engine::EngineConfig::new(root);
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.viewport = nsh_engine::Size::new(px(660.), px(1160.));
            let mut ui = nsh_testing::Headless::start(cfg).unwrap();
            let timeout = Duration::from_secs(2);

            ui.wait_for("id:assistant-prompt")?;
            ui.press("MCP")?;
            ui.wait_for("text:https://example.invalid")?;
            ui.press("List tools")?;
            ui.wait_for("Mock tool")?;
            ui.press("Mock tool")?;
            ui.wait_for("id:ai.args")?;

            // 1. A prior successful run enables Attach.
            ui.press("id:assistant-tool-call")?;
            ui.wait_for("text:Mock tool: {}")?;
            ui.wait_for("id:assistant-tool-attach")?;
            assert!(ui.screen().enabled("id:assistant-tool-attach")?);

            // 2. Subsequent isError:true failure clears prior bound result, hides Attach, and shows sanitized Tool execution error.
            *service.provider.call_error.lock().unwrap() = Some(CoreError::ProcessFailed(
                "MCP tool error: Workspace read failed for Bearer ui-secret-999".into(),
            ));
            ui.press("id:assistant-tool-call")?;
            ui.wait_for("id:assistant-tool-error")?;
            ui.wait_for("id:assistant-tool-error >> text:Tool execution error")?;
            ui.wait_for("id:assistant-tool-error >> text:Workspace read failed for Bearer •••")?;
            assert!(!ui.screen().matches("text:ui-secret-999")?);
            assert!(!ui.screen().matches("text:Mock tool: {}")?);
            ui.wait_for_gone("id:assistant-tool-attach", timeout)?;

            // 2b. Empty tool error falls back to localized explanation without exposing Attach.
            *service.provider.call_error.lock().unwrap() = Some(CoreError::ProcessFailed(
                "MCP tool error: Tool execution failed".into(),
            ));
            ui.press("id:assistant-tool-call")?;
            ui.wait_for(
                "id:assistant-tool-error >> text:Tool reported an execution error without details.",
            )?;
            assert_eq!(ui.screen().count("id:assistant-tool-attach")?, 0);

            // 3. JSON-RPC server error renders MCP server error with code and masked URL credentials.
            *service.provider.call_error.lock().unwrap() = Some(CoreError::ProcessFailed(
                "MCP server error (-32602): Missing 'path' from https://u:pass@127.0.0.1/mcp?token=abc".into(),
            ));
            ui.press("id:assistant-tool-call")?;
            ui.wait_for("id:assistant-tool-error >> text:MCP server error")?;
            ui.wait_for(
                "id:assistant-tool-error >> text:(-32602): Missing 'path' from https://•••@127.0.0.1/mcp?token=•••",
            )?;
            assert!(!ui.screen().matches("text:u:pass")?);
            assert_eq!(ui.screen().count("id:assistant-tool-attach")?, 0);

            // 4. Invalid MCP protocol response renders Invalid MCP protocol response (never generic "MCP request failed").
            *service.provider.call_error.lock().unwrap() = Some(CoreError::InvalidInput(
                "Invalid MCP protocol response: mismatched response id".into(),
            ));
            ui.press("id:assistant-tool-call")?;
            ui.wait_for("id:assistant-tool-error >> text:Invalid MCP protocol response")?;
            ui.wait_for("id:assistant-tool-error >> text:mismatched response id")?;
            assert!(!ui.screen().matches("text:MCP request failed")?);
            assert_eq!(ui.screen().count("id:assistant-tool-attach")?, 0);

            // 5. Transport / connection dump is normalized, redacted, capped, and displays transport heading.
            let raw_dump = format!(
                "\x1b[31mConnection closed\napi_key=dumpsecret {}",
                "Q".repeat(360)
            );
            let expected_transport = sanitize_ui_error_text(&raw_dump);
            assert!(expected_transport.starts_with("Connection closed api_key=•••"));
            assert!(!expected_transport.contains("dumpsecret"));
            assert!(expected_transport.ends_with('…'));
            *service.provider.call_error.lock().unwrap() = Some(CoreError::ProcessFailed(raw_dump));
            ui.press("id:assistant-tool-call")?;
            ui.wait_for("id:assistant-tool-error >> text:MCP request failed")?;
            ui.wait_for(&format!(
                "id:assistant-tool-error >> text:{expected_transport}"
            ))?;
            assert!(ui.screen().shows(&expected_transport));
            assert!(!ui.screen().matches("text:dumpsecret")?);
            assert_eq!(ui.screen().count("id:assistant-tool-attach")?, 0);

            // 6. List tools failure shows categorized protocol error without exposing Attach.
            *service.provider.tools_error.lock().unwrap() = Some(CoreError::InvalidInput(
                "Invalid MCP protocol response: missing tool list".into(),
            ));
            ui.press("List tools")?;
            ui.wait_for("id:assistant-tool-error >> text:Invalid MCP protocol response")?;
            ui.wait_for("id:assistant-tool-error >> text:missing tool list")?;
            assert_eq!(ui.screen().count("id:assistant-tool-attach")?, 0);

            Ok(())
        }

        run_suite(crate::Appearance::Light)?;
        run_suite(crate::Appearance::Dark)
    }
}
