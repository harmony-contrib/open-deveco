//! The sample language has one flat namespace for functions. Reuse semantic
//! tokens so references never include strings, comments or identifier prefixes.
use super::DemoTools;
use open_deveco_plugin_sdk::{
    CURRENT_DOCUMENT, Extension, Location, Position, Range, Request, WorkspaceDocument,
};

pub struct Occurrence {
    pub definition: bool,
    pub location: Location,
}

pub fn find(
    request: Request,
    documents: Vec<WorkspaceDocument>,
) -> Result<Vec<Occurrence>, String> {
    let mut wanted = None;
    let mut found = Vec::new();
    let current = (CURRENT_DOCUMENT.to_owned(), request.text);
    for (uri, text) in
        std::iter::once(current).chain(documents.into_iter().map(|d| (d.uri, d.text)))
    {
        let tokens = DemoTools::semantic_tokens(Request {
            text: text.clone(),
            ..Default::default()
        })?;
        if tokens.len() >= 20_000 {
            return Err("Demo symbol limit exceeded".into());
        }
        let mut position = Position::default();
        let mut cursor = 0;
        let mut declaration = false;
        for token in tokens {
            let word = &text[token.start..token.end];
            if token.scope == "function" {
                for c in text[cursor..token.start].chars() {
                    if c == '\n' {
                        position.line += 1;
                        position.character = 0;
                    } else {
                        position.character += c.len_utf16() as u32;
                    }
                }
                cursor = token.start;
                let range = Range {
                    start: position,
                    end: Position {
                        line: position.line,
                        character: position.character + word.encode_utf16().count() as u32,
                    },
                };
                if uri == CURRENT_DOCUMENT
                    && position.line == request.line
                    && (position.character..range.end.character).contains(&request.column)
                {
                    wanted = Some(word.to_owned());
                }
                found.push((
                    word.to_owned(),
                    Occurrence {
                        definition: declaration,
                        location: Location {
                            uri: uri.clone(),
                            range,
                        },
                    },
                ));
            }
            declaration = word == "fn";
        }
        if wanted.is_none() {
            return Ok(Vec::new());
        }
    }
    Ok(found
        .into_iter()
        .filter_map(|(name, entry)| (Some(&name) == wanted.as_ref()).then_some(entry))
        .collect())
}
