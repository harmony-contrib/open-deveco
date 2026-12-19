use super::*;
use std::io::{BufRead, BufReader};

pub(super) fn read(
    reader: impl Read,
    provider: Provider,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(&str),
) -> CoreResult<()> {
    let mut reader = BufReader::new(reader.take(MAX_REPLY + 1));
    let mut line = String::new();
    let mut event = String::new();
    let mut received = 0;
    let mut text = false;
    loop {
        check(cancel)?;
        line.clear();
        let count = reader.read_line(&mut line).map_err(failed)?;
        received += count;
        if received as u64 > MAX_REPLY {
            return Err(failed("Assistant response exceeds 4 MiB"));
        }
        check(cancel)?;
        let s = line.trim_end_matches(['\r', '\n']);
        let raw = match provider {
            Provider::OpenAi => {
                if let Some(data) = s.strip_prefix("data:") {
                    event.push_str(data.trim_start());
                    event.push('\n');
                    continue;
                }
                if !s.is_empty() {
                    continue;
                }
                if event.is_empty() && count != 0 {
                    continue;
                }
                std::mem::take(&mut event)
            }
            Provider::Ollama => s.to_owned(),
        };
        if count == 0 && raw.is_empty() {
            return Err(failed("Incomplete assistant response"));
        }
        if raw.trim() == "[DONE]" {
            break;
        }
        if raw.trim().is_empty() {
            continue;
        }
        let chunk: Value = serde_json::from_str(&raw).map_err(invalid)?;
        if !chunk["error"].is_null() {
            return Err(failed("Provider reported an error"));
        }
        let (content, done) = match provider {
            Provider::OpenAi => {
                let choice = &chunk["choices"][0];
                if !choice["finish_reason"].is_null() && choice["finish_reason"] != "stop" {
                    return Err(failed("Incomplete assistant response"));
                }
                (
                    &choice["delta"]["content"],
                    choice["finish_reason"] == "stop",
                )
            }
            Provider::Ollama => {
                if chunk["done_reason"] == "length" {
                    return Err(failed("Incomplete assistant response"));
                }
                (&chunk["message"]["content"], chunk["done"] == true)
            }
        };
        if let Some(delta) = content.as_str().filter(|s| !s.is_empty()) {
            text = true;
            emit(delta)
        }
        check(cancel)?;
        if done {
            break;
        }
    }
    if !text {
        return Err(failed("Empty assistant response"));
    }
    Ok(())
}
