use super::*;
use open_deveco_core::ai::{AiSettings, McpTool, Provider};
use std::sync::atomic::AtomicBool;

fn field(key: &'static str, value: Signal<String>) -> View {
    col().gap_1().child(label(tr(key))).child(
        text_field()
            .w_full()
            .test_id(key)
            .masked(key == "ai.key")
            .value(move || value.get())
            .on_change(move |v: &str| value.set(v.to_owned())),
    )
}

pub(crate) fn settings() -> impl IntoElement {
    form(false)
}

pub(super) fn form(rules_only: bool) -> impl IntoElement {
    let service = app_services().ai;
    let config = service.as_ref().map(|s| s.settings()).unwrap_or_default();
    let enabled = signal(config.enabled);
    let inline = signal(chat().with_untracked(|c| c.inline));
    let provider = signal(config.provider);
    let endpoint = signal(config.endpoint);
    let model = signal(config.model);
    let key = signal(String::new());
    let rules = signal(config.instructions);
    let mcp = signal(config.mcp_endpoint);
    let status = signal(String::new());
    let busy = signal(false);
    let mut providers = row().flex_wrap();
    for (id, name, default) in [
        (Provider::OpenAi, "OpenAI", "https://api.openai.com/v1"),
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
        form.child(
            row()
                .flex_wrap()
                .child(
                    scope_chip(
                        tr("ai.enable"),
                        move || enabled.get(),
                        move || enabled.update(|v| *v = !*v),
                    )
                    .test_id("assistant-enable"),
                )
                .child(scope_chip(
                    tr("ai.inline"),
                    move || inline.get(),
                    move || inline.update(|v| *v = !*v),
                )),
        )
        .child(muted(tr("ai.privacy")))
        .child(providers)
        .child(field("ai.endpoint", endpoint))
        .child(field("ai.model", model))
        .child(field("ai.key", key))
        .child(field("ai.mcp_url", mcp))
    };
    form.child(field("ai.rules", rules))
        .child(
            row().child(
                primary_button(tr("ai.save"), move || {
                    let Some(service) = service.clone() else {
                        status.set(nsh_core::t!("ai.unavailable"));
                        return;
                    };
                    let settings = AiSettings {
                        enabled: enabled.get_untracked(),
                        provider: provider.get_untracked(),
                        endpoint: endpoint.get_untracked(),
                        model: model.get_untracked(),
                        mcp_endpoint: mcp.get_untracked(),
                        instructions: rules.get_untracked(),
                    };
                    let secret = key.get_untracked();
                    let previous = service.settings();
                    let reset = !settings.enabled
                        || previous.provider != settings.provider
                        || previous.endpoint.trim_end_matches('/')
                            != settings.endpoint.trim().trim_end_matches('/');
                    let suggestions = settings.enabled && inline.get_untracked();
                    busy.set(true);
                    spawn(async move {
                        let result = blocking(move || service.configure(settings, secret)).await;
                        busy.set(false);
                        match result {
                            Ok(Ok(())) => {
                                ai::configured(reset, suggestions);
                                key.set(String::new());
                                status.set(nsh_core::t!("ai.saved"));
                            }
                            Ok(Err(e)) => status.set(e.to_string()),
                            Err(e) => status.set(e.to_string()),
                        }
                    });
                })
                .disabled(move || busy.get())
                .test_id("assistant-save"),
            ),
        )
        .child(label(move || status.get()))
}

pub(super) fn tools() -> impl IntoElement {
    let busy = signal(false);
    let result = signal(String::new());
    let succeeded = signal(false);
    let tools = signal(Vec::<McpTool>::new());
    let selected = signal(None::<McpTool>);
    let args = signal("{}".to_owned());
    let url = app_services()
        .ai
        .map(|s| s.settings().mcp_endpoint)
        .unwrap_or_default();
    col()
        .p_3()
        .gap_2()
        .child(label(tr("ai.mcp_url")))
        .child(muted(url))
        .child(
            row()
                .flex_wrap()
                .child(
                    secondary_button(tr("ai.list"), move || {
                        succeeded.set(false);
                        let Some(service) = app_services().ai.and_then(|s| s.provider().ok())
                        else {
                            result.set(nsh_core::t!("ai.unavailable"));
                            return;
                        };
                        busy.set(true);
                        selected.set(None);
                        result.set(String::new());
                        tools.set(vec![]);
                        spawn(async move {
                            let reply =
                                blocking(move || service.tools(&AtomicBool::new(false))).await;
                            busy.set(false);
                            match reply {
                                Ok(Ok(list)) => tools.set(list),
                                Ok(Err(e)) => result.set(e.to_string()),
                                Err(e) => result.set(e.to_string()),
                            }
                        });
                    })
                    .disabled(move || busy.get()),
                )
                .child(secondary_button(tr("ai.configure"), || {
                    ai::page(Page::Model)
                })),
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
                        selected.set(Some(tool.clone()));
                        succeeded.set(false);
                        result.set(String::new());
                        args.set("{}".into())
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
                    .child(field("ai.args", args))
                    .child(
                        secondary_button(tr("ai.call"), move || {
                            let Some(tool) = selected.get_untracked() else {
                                return;
                            };
                            succeeded.set(false);
                            let Some(service) = app_services().ai.and_then(|s| s.provider().ok())
                            else {
                                result.set(nsh_core::t!("ai.unavailable"));
                                return;
                            };
                            let params = args.get_untracked();
                            busy.set(true);
                            result.set(String::new());
                            spawn(async move {
                                let reply = blocking(move || {
                                    service.call_tool(&tool.name, &params, &AtomicBool::new(false))
                                })
                                .await;
                                busy.set(false);
                                match reply {
                                    Ok(Ok(text)) => {
                                        succeeded.set(true);
                                        result.set(text)
                                    }
                                    Ok(Err(e)) => result.set(e.to_string()),
                                    Err(e) => result.set(e.to_string()),
                                }
                            });
                        })
                        .disabled(move || busy.get()),
                    )
            },
        ))
        .child(label(move || result.get()))
        .child(when(
            move || succeeded.get() && result.with(|s| !s.is_empty()),
            move || {
                secondary_button(tr("ai.attach"), move || {
                    chat().update(|s| {
                        s.tool_result = result.get_untracked();
                        s.page = Page::Chat
                    })
                })
            },
        ))
}
