//! Assemble one model turn before the caller is allowed to execute any tool.
//! OpenAI fragments are keyed by call index, Ollama emits JSON objects, and
//! Anthropic tool input is streamed alongside signed content blocks.
use super::*;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
};

pub(super) const MAX_ARGUMENTS: usize = 512 * 1024;
pub(super) const MAX_CALLS: usize = 24;

#[derive(Default)]
struct Pending {
    id: String,
    name: String,
    input: Option<Value>,
    fragments: String,
}

pub(super) struct Call {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Default)]
pub(super) struct Turn {
    pub text: String,
    pub calls: Vec<Call>,
    pub blocks: Vec<Value>,
    pub bytes: u64,
    pub usage: AiUsage,
}

#[derive(Default)]
struct Parser {
    result: Turn,
    pending: BTreeMap<usize, Pending>,
}

fn index(value: &Value, fallback: usize) -> CoreResult<usize> {
    if value.is_null() {
        return Ok(fallback);
    }
    value
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| invalid("Invalid tool call index"))
}

impl Parser {
    fn pending(&mut self, index: usize) -> CoreResult<&mut Pending> {
        if self.pending.len() >= MAX_CALLS && !self.pending.contains_key(&index) {
            return Err(invalid("Too many tool calls"));
        }
        Ok(self.pending.entry(index).or_default())
    }

    fn function_calls(&mut self, json: &Value, ollama: bool) -> CoreResult<()> {
        if json.is_null() {
            return Ok(());
        }
        let calls = json
            .as_array()
            .ok_or_else(|| invalid("Invalid tool calls"))?;
        let start = if ollama { self.pending.len() } else { 0 };
        for (n, call) in calls.iter().enumerate() {
            if !call["type"].is_null() && call["type"] != "function" {
                return Err(invalid("Unsupported tool call type"));
            }
            let function = &call["function"];
            let pos = index(&call["index"], index(&function["index"], start + n)?)?;
            let pending = self.pending(pos)?;
            if let Some(id) = call["id"].as_str().filter(|s| !s.is_empty()) {
                if !pending.id.is_empty() && pending.id != id {
                    return Err(invalid("Inconsistent tool call ID"));
                }
                pending.id = id.into();
            }
            if let Some(name) = function["name"].as_str() {
                pending.name.push_str(name);
            }
            match &function["arguments"] {
                Value::Null => {}
                Value::String(part) => pending.fragments.push_str(part),
                args @ Value::Object(_) if ollama && pending.input.is_none() => {
                    pending.input = Some(args.clone());
                }
                _ => return Err(invalid("Invalid tool arguments")),
            }
            if pending.fragments.len() > MAX_ARGUMENTS {
                return Err(invalid("Tool arguments exceed 512 KiB"));
            }
        }
        Ok(())
    }

    fn anthropic<'a>(&mut self, chunk: &'a Value) -> CoreResult<(Option<&'a str>, bool)> {
        let pos = index(&chunk["index"], 0)?;
        let kind = chunk["type"].as_str().unwrap_or_default();
        match kind {
            "content_block_start" => {
                let block = &chunk["content_block"];
                if pos != self.result.blocks.len() || pos >= 1024 || !block.is_object() {
                    return Err(invalid("Invalid content block"));
                }
                self.result.blocks.push(block.clone());
                if block["type"] == "tool_use" {
                    let pending = self.pending(pos)?;
                    pending.name = block["name"].as_str().unwrap_or_default().into();
                    pending.id = block["id"].as_str().unwrap_or_default().into();
                    pending.input = Some(block["input"].clone());
                }
                return Ok((block["text"].as_str(), false));
            }
            "content_block_delta" => {
                let delta = &chunk["delta"];
                if delta["type"] == "input_json_delta" {
                    let pending = self
                        .pending
                        .get_mut(&pos)
                        .ok_or_else(|| invalid("Unknown tool block"))?;
                    pending.fragments.push_str(
                        delta["partial_json"]
                            .as_str()
                            .ok_or_else(|| invalid("Invalid JSON fragment"))?,
                    );
                    if pending.fragments.len() > MAX_ARGUMENTS {
                        return Err(invalid("Tool arguments exceed 512 KiB"));
                    }
                } else {
                    let key = match delta["type"].as_str() {
                        Some("text_delta") => "text",
                        Some("thinking_delta") => "thinking",
                        Some("signature_delta") => "signature",
                        _ => return Ok((None, false)),
                    };
                    let block = self
                        .result
                        .blocks
                        .get_mut(pos)
                        .ok_or_else(|| invalid("Unknown content block"))?;
                    let part = delta[key]
                        .as_str()
                        .ok_or_else(|| invalid("Invalid block delta"))?;
                    if block[key].is_null() {
                        block[key] = Value::String(String::new());
                    }
                    if let Value::String(existing) = &mut block[key] {
                        existing.push_str(part);
                    }
                    return Ok(((key == "text").then_some(part), false));
                }
            }
            "message_delta" => match chunk["delta"]["stop_reason"].as_str() {
                None => {}
                Some("end_turn" | "stop_sequence") if self.pending.is_empty() => {}
                Some("tool_use") if !self.pending.is_empty() => {}
                _ => return Err(failed("Incomplete assistant response")),
            },
            "message_stop" => return Ok((None, true)),
            _ => {}
        }
        Ok((None, false))
    }

    fn finish(mut self, provider: Provider) -> CoreResult<Turn> {
        for (pos, call) in self.pending {
            let arguments = if call.fragments.is_empty() {
                call.input.unwrap_or(Value::Null)
            } else {
                serde_json::from_str(&call.fragments).map_err(invalid)?
            };
            if !arguments.is_object()
                || arguments.to_string().len() > MAX_ARGUMENTS
                || call.name.is_empty()
                || call.name.len() > 128
                || (provider != Provider::Ollama && call.id.is_empty())
                || call.id.len() > 256
                || (!call.id.is_empty() && self.result.calls.iter().any(|c| c.id == call.id))
            {
                return Err(invalid("Invalid or incomplete tool call"));
            }
            if provider == Provider::Anthropic {
                self.result.blocks[pos]["input"] = arguments.clone();
            }
            self.result.calls.push(Call {
                id: call.id,
                name: call.name,
                arguments,
            });
        }
        if self.result.text.is_empty() && self.result.calls.is_empty() {
            return Err(failed("Empty assistant response"));
        }
        Ok(self.result)
    }
}

pub(super) fn read(
    reader: impl Read,
    provider: Provider,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&str),
) -> CoreResult<Turn> {
    let mut reader = BufReader::new(reader.take(MAX_REPLY + 1));
    let mut line = String::new();
    let mut event = String::new();
    let mut state = Parser::default();
    let mut finished = false;
    loop {
        check(cancel)?;
        line.clear();
        let count = reader.read_line(&mut line).map_err(failed)?;
        state.result.bytes += count as u64;
        if state.result.bytes > MAX_REPLY {
            return Err(failed("Assistant response exceeds 4 MiB"));
        }
        check(cancel)?;
        let s = line.trim_end_matches(['\r', '\n']);
        let raw = match provider {
            Provider::OpenAi | Provider::Anthropic => {
                if let Some(data) = s.strip_prefix("data:") {
                    event.push_str(data.trim_start());
                    event.push('\n');
                    continue;
                }
                if !s.is_empty() || (event.is_empty() && count != 0) {
                    continue;
                }
                std::mem::take(&mut event)
            }
            Provider::Ollama => s.to_owned(),
        };
        if count == 0 && raw.is_empty() {
            if finished {
                break;
            }
            return Err(failed("Incomplete assistant response"));
        }
        if raw.trim() == "[DONE]" && provider == Provider::OpenAi {
            break;
        }
        if raw.trim().is_empty() {
            continue;
        }
        let chunk: Value = serde_json::from_str(&raw).map_err(invalid)?;
        if !chunk["error"].is_null() {
            return Err(failed("Provider reported an error"));
        }
        let usage = &mut state.result.usage;
        let (input, output, summary) = match provider {
            Provider::OpenAi => (
                &chunk["usage"]["prompt_tokens"],
                &chunk["usage"]["completion_tokens"],
                &chunk["choices"][0]["delta"]["reasoning_summary"],
            ),
            Provider::Ollama => (
                &chunk["prompt_eval_count"],
                &chunk["eval_count"],
                &chunk["message"]["thinking_summary"],
            ),
            Provider::Anthropic => (
                &chunk["message"]["usage"]["input_tokens"],
                &chunk["usage"]["output_tokens"],
                &chunk["delta"]["thinking_summary"],
            ),
        };
        usage.input = input.as_u64().or(usage.input);
        usage.output = output.as_u64().or(usage.output);
        // Never surface internal reasoning_content, thinking or signed blocks.
        if let Some(text) = summary.as_str() {
            let room = 1024usize
                .saturating_sub(usage.summary.len())
                .min(text.len());
            usage
                .summary
                .push_str(&text[..text.floor_char_boundary(room)]);
        }
        if finished {
            if chunk["choices"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
            {
                return Err(invalid("Unexpected content after completion"));
            }
            continue;
        }
        let (content, done) = match provider {
            Provider::OpenAi => {
                let choice = &chunk["choices"][0];
                let delta = &choice["delta"];
                state.function_calls(&delta["tool_calls"], false)?;
                let reason = choice["finish_reason"].as_str();
                match reason {
                    None => {}
                    Some("stop") if state.pending.is_empty() => {}
                    Some("tool_calls") if !state.pending.is_empty() => {}
                    _ => return Err(failed("Incomplete assistant response")),
                }
                finished = reason.is_some();
                (
                    delta["content"]
                        .as_str()
                        .or_else(|| choice["text"].as_str()),
                    false,
                )
            }
            Provider::Ollama => {
                if chunk["done_reason"]
                    .as_str()
                    .is_some_and(|reason| !matches!(reason, "stop" | "tool_calls"))
                {
                    return Err(failed("Incomplete assistant response"));
                }
                state.function_calls(&chunk["message"]["tool_calls"], true)?;
                (
                    chunk["message"]["content"]
                        .as_str()
                        .or_else(|| chunk["response"].as_str()),
                    chunk["done"] == true,
                )
            }
            Provider::Anthropic => state.anthropic(&chunk)?,
        };
        if let Some(delta) = content.filter(|s| !s.is_empty()) {
            state.result.text.push_str(delta);
            emit(delta)
        }
        check(cancel)?;
        if done {
            break;
        }
    }
    state.finish(provider)
}
