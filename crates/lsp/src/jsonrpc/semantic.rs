//! Full semantic tokens, in the exact legend order negotiated by this
//! connection. Delta offsets are relative to the previous *start* in UTF-16.
use super::*;
use open_deveco_core::SemanticToken;

pub(super) fn capabilities() -> Value {
    json!({
        "requests":{"full":true},
        "formats":["relative"],
        "overlappingTokenSupport":false,
        "multilineTokenSupport":false,
        "augmentsSyntaxTokens":true,
        "tokenTypes":[
            "namespace","type","class","enum","interface","struct","typeParameter","parameter",
            "variable","property","enumMember","event","function","method","macro","keyword",
            "modifier","comment","string","number","regexp","operator","decorator",
            "label","lifetime","builtinType","inactiveCode","unresolvedReference"
        ],
        "tokenModifiers":[
            "declaration","definition","readonly","static","deprecated","abstract","async",
            "modification","documentation","defaultLibrary","mutable","unused","inactive",
            "inactiveCode","usedAsMutableReference","usedAsMutablePointer","unsafe","unresolvedReference"
        ]
    })
}

pub(super) struct Legend {
    types: Vec<String>,
    modifiers: Vec<String>,
}

impl Legend {
    pub(super) fn parse(provider: &Value) -> Option<Self> {
        if provider["full"] != true && !provider["full"].is_object() {
            return None;
        }
        let names = |k: &str| {
            provider["legend"][k]
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        };
        let types = names("tokenTypes")?;
        let modifiers = names("tokenModifiers")?;
        (!types.is_empty()).then_some(Self { types, modifiers })
    }

    fn decode(
        &self,
        response: &Value,
        text: &str,
        clangd: bool,
        cancel: &AtomicBool,
    ) -> CoreResult<Vec<SemanticToken>> {
        let invalid = || CoreError::InvalidInput("Malformed LSP semantic tokens".into());
        let number = |v: &Value| {
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(invalid)
        };
        let data = response["data"].as_array().ok_or_else(invalid)?;
        // Every non-overlapping token occupies at least one UTF-16 unit.
        if !data.len().is_multiple_of(5) || data.len() / 5 > text.len() {
            return Err(invalid());
        }
        let mut tokens = Vec::with_capacity(data.len() / 5);
        let mut start = TextPosition::default();
        for row in data.as_chunks::<5>().0 {
            if cancel.load(Ordering::Acquire) {
                return Ok(Vec::new());
            }
            let lines = number(&row[0])?;
            let column = number(&row[1])?;
            start.line = start.line.checked_add(lines).ok_or_else(invalid)?;
            start.column = if lines == 0 {
                start.column.checked_add(column).ok_or_else(invalid)?
            } else {
                column
            };
            let length = number(&row[2])?;
            let kind = self
                .types
                .get(number(&row[3])? as usize)
                .ok_or_else(invalid)?;
            let mut mask = number(&row[4])?;
            let mut modifiers = Vec::new();
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                modifiers.push(self.modifiers.get(index).ok_or_else(invalid)?.clone());
                mask &= mask - 1;
            }
            if length == 0 {
                continue;
            }
            let end = TextPosition {
                line: start.line,
                column: start.column.checked_add(length).ok_or_else(invalid)?,
            };
            // clangd maps skipped preprocessor regions to comment tokens.
            // Keep the actual wire type and expose the extra styling hint.
            if clangd && kind == "comment" && !modifiers.iter().any(|m| m == "inactiveCode") {
                modifiers.push("inactiveCode".into());
            }
            tokens.push(SemanticToken {
                range: TextRange { start, end },
                token_type: kind.clone(),
                modifiers,
            });
        }
        TextRange::byte_ranges(text, tokens.iter().map(|t| t.range))?;
        Ok(tokens)
    }
}

impl LspClient {
    pub fn semantic_tokens(
        &self,
        path: &Path,
        text: &str,
        cancel: &AtomicBool,
    ) -> CoreResult<Vec<SemanticToken>> {
        let Some(legend) = &self.semantic else {
            return Ok(Vec::new());
        };
        let stamp = self.stamp(path);
        if stamp.is_none() || cancel.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        let response = self.request_inner(
            "textDocument/semanticTokens/full",
            json!({"textDocument":{"uri":path_to_uri(path)}}),
            Duration::from_millis(1500),
            Some(cancel),
        )?;
        if response.is_null() || cancel.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        self.require_stamp(path, stamp)?;
        let mut tokens = legend.decode(&response, text, self.name == "clangd", cancel)?;
        // Some servers only flag unnecessary/deprecated symbols on the
        // diagnostic. Restrict enrichment to an exact matching token.
        if let Some(report) = self.published(path) {
            for diagnostic in report.iter() {
                let Some(tags) = diagnostic["tags"].as_array() else {
                    continue;
                };
                let Some(range) = parse_range_value(&diagnostic["range"]) else {
                    continue;
                };
                let Ok(index) = tokens
                    .binary_search_by_key(&(range.start.line, range.start.column), |t| {
                        (t.range.start.line, t.range.start.column)
                    })
                else {
                    continue;
                };
                let token = &mut tokens[index];
                if token.range != range {
                    continue;
                }
                for (id, name) in [(1, "unused"), (2, "deprecated")] {
                    if tags.iter().any(|v| v.as_u64() == Some(id))
                        && !token.modifiers.iter().any(|m| m == name)
                    {
                        token.modifiers.push(name.to_owned());
                    }
                }
            }
        }
        self.require_stamp(path, stamp)?;
        Ok(tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn provider() -> Value {
        json!({"full":{"delta":true},"legend":{"tokenTypes":["comment","variable","class"],"tokenModifiers":["mutable","deprecated","readonly"]}})
    }

    #[test]
    fn multiline_delta_columns_use_utf16_and_server_legend() {
        let legend = Legend::parse(&provider()).unwrap();
        let text = "🌻x Foo\r\n #if 0\n f();";
        let response = json!({"data":[0,2,1,1,5, 0,2,3,2,2, 2,1,4,0,0]});
        let tokens = legend
            .decode(&response, text, true, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(tokens[0].modifiers, ["mutable", "readonly"]);
        assert_eq!(tokens[1].token_type, "class");
        assert_eq!(tokens[1].range.start.column, 4);
        assert_eq!(tokens[2].range.start, TextPosition { line: 2, column: 1 });
        assert_eq!(tokens[2].modifiers, ["inactiveCode"]);
        assert!(
            legend
                .decode(&response, text, false, &AtomicBool::new(true))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn partial_out_of_bounds_overlapping_and_unknown_token_data_are_not_painted() {
        let mut partial = provider();
        partial["full"] = json!(false);
        assert!(Legend::parse(&partial).is_none());
        let legend = Legend::parse(&provider()).unwrap();
        for data in [
            json!([0, 1, 1, 0]),
            json!([0, 1, 1, 0, 0]),
            json!([0, 2, 4, 0, 0]),
            json!([0, 2, 1, 5, 0]),
            json!([0, 2, 1, 1, 8]),
            json!([0, 0, 3, 1, 0, 0, 2, 1, 1, 0]),
            json!([0, u32::MAX, 2, 1, 0]),
        ] {
            assert!(
                legend
                    .decode(&json!({"data":data}), "🌻a", false, &AtomicBool::new(false))
                    .is_err()
            );
        }
    }
}
