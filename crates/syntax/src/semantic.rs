//! Open token protocol for third-party Rust parsers compiled into a Wasm guest.
use open_deveco_core::{
    CoreError, CoreResult, PluginHighlight, TextPosition, TextRange, plugin::Request,
};
use serde_json::{Value, json};

use super::{SyntaxManager, inactive};
const DOCUMENT_URI: &str = "open-deveco:current";

const MAX_TOKENS: usize = 32_768;
const TOKEN_TYPES: &[&str] = &[
    "namespace",
    "type",
    "class",
    "enum",
    "interface",
    "struct",
    "typeParameter",
    "parameter",
    "variable",
    "property",
    "enumMember",
    "event",
    "function",
    "method",
    "macro",
    "keyword",
    "modifier",
    "comment",
    "string",
    "number",
    "regexp",
    "operator",
    "decorator",
];
const MODIFIERS: &[&str] = &[
    "declaration",
    "definition",
    "readonly",
    "static",
    "deprecated",
    "abstract",
    "async",
    "modification",
    "documentation",
    "defaultLibrary",
];

impl SyntaxManager {
    pub(super) fn semantic_tokens(
        &self,
        generation: u64,
        id: &str,
        language: &str,
        text: &str,
    ) -> CoreResult<Vec<PluginHighlight>> {
        let service = self.plugins.as_ref();
        let result = service
            .invoke(Request {
                generation,
                kind: "semanticTokens".into(),
                language: id.into(),
                text: text.into(),
                data: json!({
                    "language":language,
                    "textDocument": { "uri": DOCUMENT_URI },
                    "legend": { "tokenTypes": TOKEN_TYPES, "tokenModifiers": MODIFIERS },
                }),
                ..Default::default()
            })
            .map_err(CoreError::ProcessFailed)?;
        if service.catalog().generation != generation {
            return Err(inactive());
        }
        decode(text, &result.data)
    }
}

fn invalid() -> CoreError {
    CoreError::InvalidInput("invalid semantic token sequence".into())
}

fn number(value: &Value) -> CoreResult<u32> {
    value
        .as_u64()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(invalid)
}

fn decode(text: &str, result: &Value) -> CoreResult<Vec<PluginHighlight>> {
    if result.is_null() {
        return Ok(Vec::new());
    }
    if let Some(tokens) = result.as_array() {
        // Native Rust parser byte spans. Check bounds before they reach rope indexing.
        if tokens.len() > MAX_TOKENS {
            return Err(invalid());
        }
        let mut output = Vec::with_capacity(tokens.len());
        let mut previous = 0;
        for token in tokens {
            let start = number(&token["start"])? as usize;
            let end = number(&token["end"])? as usize;
            let scope = token["scope"].as_str().ok_or_else(invalid)?;
            if start < previous
                || end <= start
                || text.get(start..end).is_none()
                || scope.is_empty()
                || scope.len() > 128
                || scope.chars().any(char::is_control)
            {
                return Err(invalid());
            }
            output.push(PluginHighlight {
                range: start..end,
                scope: scope.to_owned(),
            });
            previous = end;
        }
        return Ok(output);
    }

    // LSP SemanticTokens uses a relative UTF-16 start, length, legend index
    // and a modifier bitset. No overlapping or multiline capability advertised.
    let data = result["data"].as_array().ok_or_else(invalid)?;
    let (tokens, remainder) = data.as_chunks::<5>();
    if !remainder.is_empty() || tokens.len() > MAX_TOKENS {
        return Err(invalid());
    }
    let mut start = TextPosition::default();
    let mut scopes = Vec::with_capacity(tokens.len());
    let mut positions = Vec::with_capacity(tokens.len());
    for [lines, columns, length, index, modifiers] in tokens {
        let lines = number(lines)?;
        let columns = number(columns)?;
        let length = number(length)?;
        let index = number(index)? as usize;
        let modifiers = number(modifiers)?;
        if length == 0 || modifiers >> MODIFIERS.len() != 0 {
            return Err(invalid());
        }
        start.line = start.line.checked_add(lines).ok_or_else(invalid)?;
        start.column = if lines > 0 {
            columns
        } else {
            start.column.checked_add(columns).ok_or_else(invalid)?
        };
        let end = TextPosition {
            line: start.line,
            column: start.column.checked_add(length).ok_or_else(invalid)?,
        };
        positions.push(TextRange { start, end });
        scopes.push(*TOKEN_TYPES.get(index).ok_or_else(invalid)?);
    }
    Ok(TextRange::byte_ranges(text, positions)?
        .into_iter()
        .zip(scopes)
        .map(|(range, scope)| PluginHighlight {
            range,
            scope: scope.to_owned(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_byte_spans_and_lsp_relative_tokens_agree() {
        let source = "💡if x\r\n  true";
        let bytes = json!([
            {"start":4,"end":6,"scope":"keyword"},
            {"start":7,"end":8,"scope":"variable"},
            {"start":12,"end":16,"scope":"keyword"}
        ]);
        let lsp = json!({"data":[0,2,2,15,0, 0,3,1,8,1, 1,2,4,15,0]});
        let spans = decode(source, &bytes).unwrap();
        assert_eq!(spans, decode(source, &lsp).unwrap());
        assert_eq!(&source[spans[2].range.clone()], "true");
    }

    #[test]
    fn reject_invalid_sequences_before_rope_indexing() {
        for data in [
            json!([{"start":1,"end":4,"scope":"keyword"}]),
            json!([{"start":0,"end":4,"scope":"keyword"},{"start":0,"end":5,"scope":"type"}]),
            json!({"data":[0,1,1,0,0]}),
            json!({"data":[1,2]}),
            json!({"data":[0,0,2,1000,0]}),
            json!({"data":[0,0,2,0,4096]}),
            json!({"data":[0,2,4294967295u32,0,0]}),
        ] {
            assert!(decode("💡if", &data).is_err());
        }
    }
}
