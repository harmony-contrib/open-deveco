//! Local HarmonyOS SDK documentation index used as explicit RAG context.
//! Only reads declarations from the user's configured SDK; nothing is uploaded
//! while updating the index.
use super::*;
use crate::services::app_services;
use std::collections::HashSet;

/// Topics queried from the local SDK index. Each query is local and bounded.
const TOPICS: [&str; 12] = [
    "LazyForEach",
    "ForEach",
    "List",
    "Text",
    "Button",
    "Column",
    "Row",
    "AppStorage",
    "PersistentStorage",
    "State",
    "Builder",
    "ohos",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    pub module: String,
    pub signature: String,
    pub summary: String,
}

#[derive(Clone, Default)]
pub(crate) struct Knowledge {
    pub entries: Vec<Entry>,
    pub busy: bool,
    pub ready: bool,
    pub error: String,
}

fn state() -> Signal<Knowledge> {
    crate::projects::local::<Knowledge>()
}

pub(crate) fn snapshot() -> Knowledge {
    state().with(|s| s.clone())
}

pub(crate) fn refresh() {
    if state().with_untracked(|s| s.busy) {
        return;
    }
    let (sdk, api) = crate::store::sdk::reference_sdk();
    if sdk.is_none() {
        state().update(|s| {
            s.busy = false;
            s.ready = false;
            s.entries.clear();
            s.error = nsh_core::t!("ai.knowledge_no_sdk");
        });
        return;
    }
    state().update(|s| {
        s.busy = true;
        s.error.clear();
    });
    let lsp = app_services().lsp;
    crate::plugins::background_task(
        move |_| {
            let mut entries = Vec::new();
            let mut seen = HashSet::new();
            let mut available = false;
            for topic in TOPICS {
                let Some(found) = lsp
                    .api_reference_for(topic, sdk.as_deref(), api)
                    .map_err(|error| error.to_string())?
                else {
                    break;
                };
                available = true;
                for item in found {
                    let key = format!("{}::{}", item.module, item.signature);
                    if !seen.insert(key) {
                        continue;
                    }
                    entries.push(Entry {
                        name: item.site.label,
                        module: item.module,
                        signature: item.signature,
                        summary: item.summary,
                    });
                    if entries.len() >= 160 {
                        break;
                    }
                }
                if entries.len() >= 160 {
                    break;
                }
            }
            if !available {
                return Err(nsh_core::t!("ai.knowledge_no_sdk"));
            }
            Ok(entries)
        },
        |result| {
            state().update(|s| {
                s.busy = false;
                match result {
                    Ok(entries) => {
                        s.ready = true;
                        s.entries = entries;
                        s.error.clear();
                    }
                    Err(error) => {
                        s.ready = false;
                        s.entries.clear();
                        s.error = error;
                    }
                }
            });
        },
    );
}

fn matching<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| word.len() >= 3)
        .map(|word| word.to_lowercase())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    entries
        .iter()
        .filter(|entry| {
            let haystack = format!(
                "{} {} {} {}",
                entry.name, entry.module, entry.signature, entry.summary
            )
            .to_lowercase();
            tokens.iter().any(|token| haystack.contains(token))
        })
        .take(8)
        .collect()
}

/// Build explicit local context for an outgoing user-submitted request.
pub(crate) fn retrieve(query: &str) -> String {
    let entries = state().with_untracked(|s| {
        if !s.ready {
            return Vec::new();
        }
        s.entries.clone()
    });
    matching(&entries, query)
        .into_iter()
        .map(|entry| {
            let summary: String = entry.summary.chars().take(240).collect();
            format!(
                "{} · {}\n{}\n{}",
                entry.module, entry.name, entry.signature, summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrieval_ranks_matching_declarations_and_ignores_short_words() {
        let entries = vec![
            Entry {
                name: "LazyForEach".into(),
                module: "ArkUI".into(),
                signature: "LazyForEach(dataSource, itemGenerator)".into(),
                summary: "Renders list items on demand".into(),
            },
            Entry {
                name: "Text".into(),
                module: "ArkUI".into(),
                signature: "Text(content)".into(),
                summary: "Displays text".into(),
            },
        ];
        let found = matching(&entries, "change to lazyforeach a");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "LazyForEach");
        assert!(matching(&entries, "a to").is_empty());
    }
}
