use super::*;
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
struct Memory {
    values: Mutex<HashMap<String, String>>,
    unavailable: AtomicBool,
}
impl Vault for Memory {
    fn get(&self, id: &str) -> Option<String> {
        if self.unavailable.load(Ordering::SeqCst) {
            return None;
        }
        self.values.lock().unwrap().get(id).cloned()
    }
    fn set(&self, id: &str, key: &str) -> bool {
        if self.unavailable.load(Ordering::SeqCst) {
            return false;
        }
        self.values
            .lock()
            .unwrap()
            .insert(id.to_owned(), key.to_owned());
        true
    }
    fn delete(&self, id: &str) -> bool {
        if self.unavailable.load(Ordering::SeqCst) {
            return false;
        }
        self.values.lock().unwrap().remove(id);
        true
    }
}
fn settings() -> AiSettings {
    AiSettings {
        enabled: true,
        endpoint: "https://api.example/v1".into(),
        model: "test".into(),
        mcp_endpoint: "https://tools.example/mcp".into(),
        ..Default::default()
    }
}

#[test]
fn transcript_redaction_handles_repeated_keys_in_prompts_titles_and_replies() {
    let assistant = Assistant::default();
    assistant
        .configure_with_mcp(
            settings(),
            "synthetic-secret".into(),
            "Bearer synthetic-secret-2".into(),
        )
        .unwrap();
    let mut chat = ChatRecord {
        title: "Question synthetic-secret".into(),
        exchanges: vec![ChatExchange {
            prompt: "synthetic-secret-2 / synthetic-secret".into(),
            reply: "Bearer synthetic-secret-2".into(),
            complete: true,
        }],
        ..Default::default()
    };
    assistant.redact_chat(&mut chat);
    assert_eq!(chat.title, "Question •••");
    assert_eq!(chat.exchanges[0].prompt, "••• / •••");
    assert_eq!(chat.exchanges[0].reply, "•••");
    assert!(
        !serde_json::to_string(&chat.exchanges)
            .unwrap()
            .contains("synthetic-secret")
    );
}
#[test]
fn keys_stay_in_the_vault_and_cannot_move_to_a_new_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ai.json");
    let store = Arc::new(Memory::default());
    let open = || Assistant::with_vault(path.clone(), Some(store.clone())).unwrap();
    let first = open();
    first
        .configure_with_mcp(settings(), "api-secret".into(), "mcp-secret".into())
        .unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("secret"));
    let second = open();
    assert_eq!(second.credential_state().api, CredentialStatus::Stored);
    assert_eq!(second.credential_state().mcp, CredentialStatus::Stored);
    assert_eq!(second.session.read().unwrap().key, "api-secret");
    assert_eq!(second.session.read().unwrap().mcp_key, "mcp-secret");
    // Editing the profile must not re-route an existing key.
    fs::write(&path, raw.replace("api.example", "other.example")).unwrap();
    assert!(open().session.read().unwrap().key.is_empty());
    let mut changed = settings();
    changed.mcp_header = "X-MCP-Key".into();
    second.configure(changed.clone(), String::new()).unwrap();
    assert_eq!(open().session.read().unwrap().key, "api-secret");
    assert!(open().session.read().unwrap().mcp_key.is_empty());
    changed.provider = Provider::Ollama;
    second.configure(changed, String::new()).unwrap();
    assert!(open().session.read().unwrap().key.is_empty());
    assert!(store.values.lock().unwrap().is_empty());
}
#[test]
fn inaccessible_vault_is_visible_and_never_resurrects_an_old_key() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ai.json");
    let store = Arc::new(Memory::default());
    let open = || Assistant::with_vault(path.clone(), Some(store.clone())).unwrap();
    let assistant = open();
    assistant
        .configure(settings(), "first-secret".into())
        .unwrap();
    store.unavailable.store(true, Ordering::SeqCst);
    let second = open();
    assert_eq!(second.credential_state().api, CredentialStatus::Unavailable);
    store.unavailable.store(false, Ordering::SeqCst);
    second.configure(settings(), String::new()).unwrap();
    assert_eq!(second.credential_state().api, CredentialStatus::Stored);
    assert_eq!(second.session.read().unwrap().key, "first-secret");
    store.unavailable.store(true, Ordering::SeqCst);
    second.configure(settings(), "other-secret".into()).unwrap();
    assert_eq!(second.credential_state().api, CredentialStatus::SessionOnly);
    assert!(second.credential_state().cleanup_failed);
    assert_eq!(second.session.read().unwrap().key, "other-secret");
    assert!(!fs::read_to_string(&path).unwrap().contains("secret"));
    store.unavailable.store(false, Ordering::SeqCst);
    assert!(open().session.read().unwrap().key.is_empty());
    second.configure(settings(), String::new()).unwrap();
    assert_eq!(open().session.read().unwrap().key, "other-secret");
}
#[test]
fn failed_profile_write_preserves_previous_keys_and_disable_removes_them() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ai.json");
    let store = Arc::new(Memory::default());
    let assistant = Assistant::with_vault(path.clone(), Some(store.clone())).unwrap();
    assistant
        .configure(settings(), "old-secret".into())
        .unwrap();
    let mut changed = settings();
    changed.instructions = "x".repeat(MAX_SETTINGS);
    assert!(assistant.configure(changed, "new-secret".into()).is_err());
    assert_eq!(store.values.lock().unwrap().len(), 1);
    assert_eq!(assistant.session.read().unwrap().key, "old-secret");
    let mut argv = settings();
    argv.mcp_args = vec!["--token=old-secret".into()];
    let error = assistant.configure(argv, String::new()).unwrap_err();
    assert!(error.to_string().contains("public settings"));
    assert!(!error.to_string().contains("old-secret"));
    let mut leaked = settings();
    leaked.instructions = "use old-secret".into();
    assert!(assistant.configure(leaked, String::new()).is_err());
    assistant
        .configure(AiSettings::default(), String::new())
        .unwrap();
    assert!(store.values.lock().unwrap().is_empty());
    assert_eq!(assistant.credential_state().api, CredentialStatus::Empty);
}

#[test]
fn sandbox_ignores_imported_stdio_and_never_persists_session_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assistant.json");
    let mut profile = settings();
    profile.mcp_endpoint.clear();
    profile.mcp_command = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    profile.mcp_args = vec!["--version".into()];
    fs::write(&path, serde_json::to_vec(&profile).unwrap()).unwrap();
    let assistant = Assistant::open_sandboxed(path.clone()).unwrap();
    assert!(assistant.settings().mcp_command.is_empty());
    assert!(assistant.settings().mcp_args.is_empty());
    assert!(assistant.configure(profile, String::new()).is_err());
    assistant
        .configure(settings(), "session-secret".into())
        .unwrap();
    assert!(assistant.provider().is_ok());
    assert!(
        !fs::read_to_string(&path)
            .unwrap()
            .contains("session-secret")
    );
}
