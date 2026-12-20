use std::sync::{Mutex, RwLock};

use open_deveco_core::{
    CoreError, LspService, TextPosition,
    plugin::{PluginService, Request, Response},
};
use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct Host {
    catalog: RwLock<Arc<Catalog>>,
    calls: Mutex<Vec<(String, String)>>,
}

impl Host {
    fn set(&self, languages: Vec<Language>) {
        let mut slot = self.catalog.write().unwrap();
        *slot = Arc::new(Catalog {
            generation: slot.generation + 1,
            builtin_languages: true,
            languages,
            ..Default::default()
        });
    }
}

impl PluginService for Host {
    fn catalog(&self) -> Arc<Catalog> {
        self.catalog.read().unwrap().clone()
    }

    fn invoke(&self, req: Request) -> Result<Response, String> {
        assert_eq!(req.generation, self.catalog().generation);
        let id = &req.language;
        self.calls.lock().unwrap().push((
            id.clone(),
            req.data["languageId"].as_str().unwrap_or(id).to_owned(),
        ));
        let data = match req.kind.as_str() {
            _ if id == "empty" => Value::Null,
            _ if id == "stale" => {
                self.set(vec![]);
                json!([{"label":"discard me"}])
            }
            "completion" => json!([{"label":id},{"label":"duplicate","detail":id}]),
            "hover" => json!({"contents":id}),
            "format" => json!(id),
            "documentSymbol" => json!([{"name":id,"kind":12,"range":{
                "start":{"line":0,"character":0},"end":{"line":0,"character":1}
            }}]),
            _ => panic!("unexpected method"),
        };
        Ok(Response {
            data,
            ..Default::default()
        })
    }
}

fn guest(id: &str, target: &str, priority: i32, exclusive: bool) -> Language {
    Language {
        id: id.into(),
        plugin_id: format!("test.{id}"),
        providers: ["completion", "hover", "format", "documentSymbol"]
            .into_iter()
            .map(String::from)
            .collect(),
        targets: vec![target.into()],
        priority,
        exclusive,
        ..Default::default()
    }
}

#[test]
fn builtin_overlays_merge_in_priority_order_and_exclusive_stops_only_on_answer() {
    let host = Arc::new(Host::default());
    let manager = LspManager::with_plugins(host.clone());
    let path = Path::new("sample.ets");
    let mut first = guest("first", "arkts", 10, false);
    // Selecting both a family and a wire ID must not invoke a guest twice.
    first.targets.push("ets".into());
    host.set(vec![
        guest("low", "arkts", -10, false),
        guest("second", "ets", 5, true),
        guest("unrelated", "cpp", 70, true),
        first,
        guest("empty", "arkts", 20, true),
    ]);
    let pos = TextPosition::default();
    let result = manager.complete(path, "a", pos).unwrap();
    assert_eq!(
        result.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(),
        ["first", "duplicate", "second"]
    );
    assert_eq!(result[1].detail.as_deref(), Some("first"));
    assert_eq!(
        host.calls.lock().unwrap().as_slice(),
        &[
            ("empty".into(), "arkts".into()),
            ("first".into(), "arkts".into()),
            ("second".into(), "ets".into()),
        ]
    );
    assert_eq!(
        manager.hover(path, "a", pos).unwrap().unwrap().contents,
        "first"
    );
    assert_eq!(manager.format_document(path, "a").unwrap(), "first");
    host.set(vec![]);
    manager.refresh_plugins();
    assert!(manager.complete(path, "a", pos).unwrap().is_empty());
    assert!(
        manager
            .lint_document(path, "let error = ;")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        manager.format_document(path, "let a=1"),
        Err(CoreError::UnsupportedFormatting(LanguageId::ArkTs))
    );
}

#[test]
fn registering_a_language_does_not_imply_formatting_support() {
    let host = Arc::new(Host::default());
    let manager = LspManager::with_plugins(host.clone());
    let mut primary = guest("demo", "", 0, false);
    primary.targets.clear();
    primary.extensions.push("demo".into());
    primary.providers.clear();
    host.set(vec![primary]);
    assert_eq!(
        manager.format_document(Path::new("sample.demo"), "hello"),
        Err(CoreError::UnsupportedFormatting(LanguageId::Plugin))
    );
    assert!(host.calls.lock().unwrap().is_empty());
}

#[test]
fn primary_and_auxiliary_symbols_share_a_generation_checked_index() {
    let host = Arc::new(Host::default());
    let manager = LspManager::with_plugins(host.clone());
    let mut primary = guest("demo", "", 0, false);
    primary.targets.clear();
    primary.extensions.push("demo".into());
    host.set(vec![
        primary,
        guest("aux", "demo", 2, false),
        guest("third", "demo", -1, false),
    ]);
    let path = Path::new("sample.demo");
    manager
        .open_document(path, LanguageId::Plugin, "abc")
        .unwrap();
    let outline = manager.document_symbols(path, "abc").unwrap();
    assert_eq!(
        outline
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["aux", "demo", "third"]
    );
    assert_eq!(manager.workspace_symbols("").unwrap().len(), 3);
    host.set(vec![guest("stale", "javascript", 1, true)]);
    assert!(manager.workspace_symbols("").unwrap().is_empty());
    assert!(
        manager
            .complete(Path::new("a.js"), "a", TextPosition::default())
            .is_err()
    );
}

#[test]
fn only_authorized_overlays_can_read_builtin_files_for_indexing() {
    let host = Arc::new(Host::default());
    let manager = LspManager::with_plugins(host.clone());
    let mut reader = guest("reader", "javascript", 1, false);
    reader.workspace = true;
    reader.index_workspace = true;
    host.set(vec![reader, guest("other", "typescript", 10, true)]);
    let root = std::env::temp_dir().join(format!("ode-overlays-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let paths = ["a.js", "b.ts"].map(|file| root.join(file));
    for path in &paths {
        std::fs::write(path, "abc").unwrap();
    }
    manager.configure_workspace(&root, &Default::default());
    manager.set_workspace_files(&root, paths.to_vec());
    assert_eq!(manager.index_workspace().unwrap(), 1);
    assert_eq!(manager.workspace_symbols("").unwrap()[0].file, paths[0]);
    assert_eq!(
        host.calls.lock().unwrap().as_slice(),
        &[("reader".into(), "javascript".into())]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn adapter_ownership_and_enable_state_are_not_inferred_from_names() {
    let manager = LspManager::new();
    let path = Path::new("sample.ets");
    let native = manager.registry();
    assert_eq!(
        native.native(path, LanguageId::ArkTs),
        BTreeSet::from([Adapter::Arkts, Adapter::Formatter, Adapter::Linter])
    );
    assert!(
        native
            .chain(
                Path::new("app.json5"),
                LanguageId::Json5,
                Method::DocumentSymbol
            )
            .is_empty()
    );
    let host = Arc::new(Host::default());
    let mut fake = guest("fake", "arkts", 50, true);
    fake.adapter = "arkts-lsp".into();
    host.set(vec![fake]);
    let manager = LspManager::with_plugins(host.clone());
    assert!(
        manager
            .registry()
            .native(path, LanguageId::ArkTs)
            .is_empty()
    );
    host.set(SHIPPED.clone());
    assert_eq!(
        manager.registry().native(path, LanguageId::ArkTs),
        native.native(path, LanguageId::ArkTs)
    );
}
