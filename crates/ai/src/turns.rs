//! One provider snapshot per conversation turn. Tools are declarations only:
//! even a valid model reply cannot invoke a tool except through the caller.
use super::*;
use std::collections::HashSet;

const DEFAULT_TURNS: usize = 8;
pub(super) const MAX_REQUEST: usize = 2 * 1024 * 1024;
const MAX_RESULT: usize = 256 * 1024;
pub(super) const MAX_TOOLS: usize = 128;

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
}

fn declare(provider: Provider, tools: &[McpTool]) -> CoreResult<Vec<Value>> {
    if tools.len() > MAX_TOOLS {
        return Err(invalid("Too many tools"));
    }
    let mut names = HashSet::new();
    let mut bytes = 0;
    tools.iter().map(|tool| {
        let name = &tool.name;
        let description = &tool.description;
        bytes += tool.input_schema.len() + description.len() + name.len();
        if bytes > MAX_REQUEST || !valid_name(name) || !names.insert(name) {
            return Err(invalid("Invalid, duplicate or oversized tool declaration"));
        }
        let schema: Value = serde_json::from_str(&tool.input_schema).map_err(invalid)?;
        if !schema.is_object() || (schema.get("type").is_some() && schema["type"] != "object") {
            return Err(invalid("Expected an object schema"));
        }
        Ok(match provider {
            Provider::Anthropic => json!({"name":name, "description":description, "input_schema":schema}),
            _ => json!({"type":"function", "function":{"name":name,"description":description,"parameters":schema}}),
        })
    }).collect()
}

fn exchange(
    session: &Session,
    payload: String,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&str),
    remaining: u64,
    complete: bool,
) -> CoreResult<stream::Turn> {
    let provider = session.settings.provider;
    if session.credentials.state.api == CredentialStatus::Unavailable {
        return Err(invalid("Unlock the API credential or enter the key again"));
    }
    let base = &session.settings.endpoint;
    if !local(base)? && session.key.is_empty() {
        return Err(invalid("Enter an API key for the remote provider"));
    }
    let (base, suffix) = match (provider, complete) {
        (Provider::OpenAi, true) => (base.trim_end_matches("/chat/completions"), "/completions"),
        (Provider::Ollama, true) => (base.trim_end_matches("/api/chat"), "/api/generate"),
        (Provider::OpenAi, false) => (base.as_str(), "/chat/completions"),
        (Provider::Ollama, false) => (base.as_str(), "/api/chat"),
        (Provider::Anthropic, _) => (base.as_str(), "/messages"),
    };
    let url = if base.ends_with(suffix) {
        base.to_owned()
    } else {
        format!("{base}{suffix}")
    };
    let key = session.key.clone();
    transport::exchange(cancel, emit, move |stop, push| {
        use std::io::Read;
        let mut post = agent(&url)?
            .post(url)
            .header("Content-Type", "application/json");
        if provider == Provider::Anthropic {
            post = post.header("anthropic-version", "2023-06-01");
            if !key.is_empty() {
                post = post.header("x-api-key", key);
            }
        } else if !key.is_empty() {
            post = post.header("Authorization", format!("Bearer {key}"));
        }
        check(stop)?;
        let response = post.send(payload.as_bytes()).map_err(failed)?;
        if !response.status().is_success() {
            return Err(failed(response.status()));
        }
        stream::read(
            response.into_body().into_reader().take(remaining),
            provider,
            stop,
            push,
        )
    })
}

fn assistant(provider: Provider, turn: &stream::Turn) -> Value {
    if provider == Provider::Anthropic {
        return json!({"role":"assistant", "content":turn.blocks});
    }
    let calls: Vec<_> = turn.calls.iter().map(|call| {
        if provider == Provider::Ollama {
            json!({"function":{"name":call.name,"arguments":call.arguments}})
        } else {
            json!({"type":"function","id":call.id,"function":{"name":call.name,"arguments":call.arguments.to_string()}})
        }
    }).collect();
    json!({"role":"assistant","content":turn.text,"tool_calls":calls})
}

pub(super) fn run(
    session: &Session,
    request: &AiRequest,
    cancel: &AtomicBool,
    tools: &[McpTool],
    emit: &mut dyn FnMut(&str),
    call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
    usage: &mut dyn FnMut(AiUsage),
) -> CoreResult<()> {
    check(cancel)?;
    let provider = session.settings.provider;
    let mut body = messages(request, &session.settings)?;
    let complete = request.task == Task::Complete;
    if complete && !tools.is_empty() {
        return Err(invalid("Inline completion cannot use tools"));
    }
    if !tools.is_empty() {
        body["tools"] = Value::Array(declare(provider, tools)?);
    }
    let mut remaining = MAX_REPLY;
    let mut count = 0;
    let limit = match session.settings.max_turns {
        0 => DEFAULT_TURNS,
        n => n.min(32),
    };
    for round in 0..limit {
        let payload = body.to_string();
        if payload.len() > MAX_REQUEST {
            return Err(invalid("Agent request exceeds 2 MiB"));
        }
        let request_bytes = payload.len();
        let turn = exchange(session, payload, cancel, emit, remaining, complete)?;
        if turn.usage != AiUsage::default() {
            usage(turn.usage.clone());
        }
        remaining -= turn.bytes;
        check(cancel)?;
        if turn.calls.is_empty() {
            return Ok(());
        }
        count += turn.calls.len();
        if count > stream::MAX_CALLS.max(limit) || round + 1 == limit || remaining == 0 {
            return Err(failed("Agent tool call limit reached"));
        }
        // Reject the whole batch before authorizing any of it.
        if turn
            .calls
            .iter()
            .any(|c| !tools.iter().any(|t| c.name == t.name))
        {
            return Err(invalid("The provider requested an undeclared tool"));
        }
        let reply = assistant(provider, &turn);
        let mut bytes = request_bytes + reply.to_string().len() + 1;
        let messages = body["messages"]
            .as_array_mut()
            .expect("constructed message array");
        messages.push(reply);
        let mut results = Vec::new();
        for invocation in &turn.calls {
            check(cancel)?;
            if bytes > MAX_REQUEST {
                return Err(invalid("Agent request exceeds 2 MiB"));
            }
            let output = call(&invocation.name, &invocation.arguments.to_string())?;
            check(cancel)?;
            if output.len() > MAX_RESULT {
                return Err(invalid("Tool result exceeds 256 KiB"));
            }
            let result = match provider {
                Provider::OpenAi => {
                    json!({"role":"tool","tool_call_id":invocation.id,"content":output})
                }
                Provider::Ollama => {
                    json!({"role":"tool","tool_name":invocation.name,"content":output})
                }
                Provider::Anthropic => {
                    json!({"type":"tool_result","tool_use_id":invocation.id,"content":output})
                }
            };
            bytes += result.to_string().len() + 1;
            if provider == Provider::Anthropic {
                results.push(result);
            } else {
                messages.push(result);
            }
        }
        if !results.is_empty() {
            messages.push(json!({"role":"user","content":results}));
        }
    }
    Err(failed("Agent turn limit reached"))
}
