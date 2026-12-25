//! Persist only visible questions and replies, never editor snapshots or tool results.
//! Restoring a record never restores editor authority or pending tool approvals.
use super::*;
use crate::plugins::background_task;
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use open_deveco_core::ai::{ChatExchange, ChatRecord};
use std::{
    sync::atomic::AtomicI64,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FailedSave {
    pub id: i64,
    pub revision: i64,
    pub title: String,
}

#[derive(Default, Clone)]
pub(crate) struct History {
    pub(super) active: Option<i64>,
    root: Option<PathBuf>,
    loaded: bool,
    pub loading: bool,
    pub error: String,
    pub failed_rename: Option<FailedSave>,
    // Cloning the chat signal on each streamed delta must not copy the archive.
    records: Arc<Vec<Arc<ChatRecord>>>,
    persisted: std::collections::HashMap<i64, Arc<ChatRecord>>,
    latest_attempt: std::collections::HashMap<i64, i64>,
    #[cfg(test)]
    pub completed_saves: usize,
}

fn revision(after: i64) -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as i64;
    LAST.fetch_max(now.max(after.saturating_add(1)), Ordering::Relaxed);
    LAST.fetch_add(1, Ordering::Relaxed)
}

impl History {
    fn get(&self, id: i64) -> Option<&Arc<ChatRecord>> {
        self.records.iter().find(|r| r.id == id)
    }

    pub(super) fn restore(&mut self, id: Option<i64>) -> Vec<Turn> {
        self.active = id.filter(|id| self.get(*id).is_some());
        self.active
            .and_then(|i| self.get(i))
            .map(|record| {
                record
                    .exchanges
                    .iter()
                    .map(|item| Turn {
                        prompt: item.prompt.clone(),
                        reply: item.reply.clone(),
                        complete: item.complete,
                        ..Default::default()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn search(&self, query: &str) -> Vec<(i64, String)> {
        let query = query.trim().to_lowercase();
        let matches = |s: &str| s.to_lowercase().contains(&query);
        self.records
            .iter()
            .filter(|r| {
                query.is_empty()
                    || matches(&r.title)
                    || r.exchanges
                        .iter()
                        .any(|t| matches(&t.prompt) || matches(&t.reply))
            })
            .map(|r| (r.id, r.title.clone()))
            .collect()
    }

    fn merge(&mut self, records: Vec<ChatRecord>) {
        let mut merged: std::collections::HashMap<_, _> =
            self.records.iter().map(|r| (r.id, r.clone())).collect();
        for record in records {
            let record = Arc::new(record);
            if self
                .persisted
                .get(&record.id)
                .is_none_or(|p| p.revision < record.revision)
            {
                self.persisted.insert(record.id, record.clone());
            }
            if merged
                .get(&record.id)
                .is_none_or(|v| v.revision < record.revision)
            {
                merged.insert(record.id, record);
            }
        }
        let mut entries: Vec<_> = merged.into_values().collect();
        entries.sort_unstable_by_key(|r| std::cmp::Reverse((r.revision, r.id)));
        self.records = Arc::new(entries);
    }

    fn insert_or_replace(&mut self, record: Arc<ChatRecord>) {
        if self
            .get(record.id)
            .is_some_and(|existing| existing.revision > record.revision)
        {
            return;
        }
        let entries = Arc::make_mut(&mut self.records);
        entries.retain(|r| r.id != record.id);
        entries.insert(0, record);
    }

    #[cfg(test)]
    fn update(&mut self, record: Arc<ChatRecord>) {
        if self
            .persisted
            .get(&record.id)
            .is_none_or(|p| p.revision <= record.revision)
        {
            self.persisted.insert(record.id, record.clone());
        }
        self.insert_or_replace(record);
    }

    fn stage_save(&mut self, record: Arc<ChatRecord>) {
        self.latest_attempt
            .entry(record.id)
            .and_modify(|rev| *rev = (*rev).max(record.revision))
            .or_insert(record.revision);
        self.insert_or_replace(record);
    }

    fn confirm_save(&mut self, record: Arc<ChatRecord>) {
        if self
            .persisted
            .get(&record.id)
            .is_none_or(|p| p.revision < record.revision)
        {
            self.persisted.insert(record.id, record.clone());
        }
        if self
            .get(record.id)
            .is_none_or(|current| current.revision < record.revision)
        {
            self.insert_or_replace(record.clone());
        }
        if self
            .failed_rename
            .as_ref()
            .is_some_and(|failed| failed.id == record.id && record.revision >= failed.revision)
        {
            self.failed_rename = None;
        }
        if self.failed_rename.is_none() {
            self.error.clear();
        }
    }

    fn abort_save(
        &mut self,
        id: i64,
        attempt_revision: i64,
        attempted_title: String,
        kind: SaveKind,
        err: &str,
    ) -> Option<String> {
        let latest_staged = self.latest_attempt.get(&id).copied().unwrap_or(0);
        let latest_persisted = self.persisted.get(&id).map_or(0, |r| r.revision);
        if attempt_revision < latest_staged || attempt_revision < latest_persisted {
            return None;
        }
        self.latest_attempt.insert(id, latest_persisted);
        if let Some(saved) = self.persisted.get(&id).cloned() {
            let entries = Arc::make_mut(&mut self.records);
            if let Some(pos) = entries.iter().position(|r| r.id == id) {
                entries[pos] = saved;
            }
            entries.sort_unstable_by_key(|r| std::cmp::Reverse((r.revision, r.id)));
        }
        let message = format!("{} · {err}", nsh_core::t!("ai.history_error"));
        self.error = message.clone();
        if kind == SaveKind::Rename {
            self.failed_rename = Some(FailedSave {
                id,
                revision: attempt_revision,
                title: attempted_title,
            });
        }
        Some(message)
    }
}

fn root() -> PathBuf {
    state().with_untracked(|s| s.project.root.clone())
}

pub(crate) fn load() {
    if chat().with_untracked(|c| c.history.loading || c.history.loaded) {
        return;
    }
    let root = root();
    chat().update(|c| {
        c.history.root = Some(root.clone());
        c.history.loading = true;
        c.history.error.clear();
    });
    let project = app_services().project;
    let path = root.clone();
    background_task(
        move |_| project.list_ai_chats(&path).map_err(|e| e.to_string()),
        move |result| {
            chat().update(|c| {
                let history = &mut c.history;
                if history.root.as_ref() != Some(&root) {
                    return;
                }
                history.loading = false;
                match result {
                    Ok(records) => {
                        history.merge(records);
                        history.loaded = true;
                    }
                    Err(e) => history.error = e,
                }
            });
        },
    );
}

fn sanitize(mut record: ChatRecord, redact: impl FnOnce(&mut ChatRecord)) -> ChatRecord {
    redact(&mut record);
    // Generate only after masking so a long token cannot be truncated into an unrecognizable prefix.
    if record.title.is_empty() {
        let seed = &record.exchanges[0].prompt;
        record.title = seed
            .split_whitespace()
            .take(80)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        if record.title.trim().is_empty() {
            record.title = nsh_core::t!("ai.new");
        }
    }
    record.title = record.title.chars().take(160).collect();
    record
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveKind {
    Transcript,
    Rename,
}

fn persist(record: ChatRecord, kind: SaveKind) {
    let root = root();
    if chat().with_untracked(|c| c.history.root.as_ref().is_some_and(|p| p != &root)) {
        return;
    }
    let ai = app_services().ai;
    let record = Arc::new(sanitize(record, |record| {
        if let Some(ai) = &ai {
            ai.redact_chat(record);
        }
    }));
    let attempt_revision = record.revision;
    let id = record.id;
    let attempted_title = record.title.clone();
    chat().update(|c| {
        c.history.root = Some(root.clone());
        c.history.stage_save(record.clone());
    });
    let project = app_services().project;
    let path = root.clone();
    let to_save = record.clone();
    background_task(
        move |_| {
            project
                .save_ai_chat(&path, &to_save)
                .map_err(|e| e.to_string())
        },
        move |result| {
            let mut failed_status = None;
            chat().update(|c| {
                let history = &mut c.history;
                if history.root.as_ref() != Some(&root) {
                    return;
                }
                #[cfg(test)]
                {
                    history.completed_saves = history.completed_saves.saturating_add(1);
                }
                match result {
                    Ok(()) => history.confirm_save(record.clone()),
                    Err(e) => {
                        failed_status = history.abort_save(
                            id,
                            attempt_revision,
                            attempted_title.clone(),
                            kind,
                            &e,
                        );
                    }
                }
            });
            if let Some(error) = failed_status {
                set_status_custom(error);
            }
        },
    )
}

fn transcript(turns: &[Turn], previous: Option<&ChatRecord>) -> Option<ChatRecord> {
    let last = turns.last()?;
    let existing = previous.map_or(&[][..], |record| record.exchanges.as_slice());
    if existing.len() == turns.len()
        && existing.last().is_some_and(|saved| {
            saved.complete || (saved.reply == last.reply && saved.complete == last.complete)
        })
    {
        return None;
    }
    let revision = revision(previous.map_or(0, |v| v.revision));
    Some(ChatRecord {
        id: previous.map_or(revision, |v| v.id),
        revision,
        title: previous.map(|v| v.title.clone()).unwrap_or_default(),
        exchanges: turns
            .iter()
            .enumerate()
            .map(|(i, t)| {
                // Retain the already redacted text of older turns across credential changes.
                if let Some(old) = existing.get(i) {
                    if i + 1 < turns.len() || old.complete {
                        return old.clone();
                    }
                    return ChatExchange {
                        prompt: old.prompt.clone(),
                        reply: t.reply.clone(),
                        complete: t.complete,
                    };
                }
                ChatExchange {
                    prompt: t.prompt.clone(),
                    reply: t.reply.clone(),
                    complete: t.complete,
                }
            })
            .collect(),
    })
}

pub(crate) fn save() {
    let record = chat().with_untracked(|c| {
        let previous = c
            .history
            .active
            .and_then(|id| c.history.get(id))
            .map(Arc::as_ref);
        let mut record = transcript(&c.turns, previous)?;
        if let Some(attempted) = c.history.latest_attempt.get(&record.id).copied()
            && record.revision <= attempted
        {
            record.revision = revision(attempted);
        }
        Some(record)
    });
    if let Some(record) = record {
        chat().update(|c| c.history.active = Some(record.id));
        persist(record, SaveKind::Transcript);
    }
}

pub(crate) fn valid_title(title: &str) -> bool {
    !title.trim().is_empty()
        && title.trim().chars().count() <= 160
        && !title.trim().chars().any(char::is_control)
}

pub(crate) fn rename(id: i64, title: &str) {
    if !valid_title(title) {
        return;
    }
    let next_title = title.trim().to_owned();
    let Some((record, min_rev)) = chat().with_untracked(|c| {
        c.history.get(id).cloned().map(|record| {
            let min_rev = c
                .history
                .latest_attempt
                .get(&id)
                .copied()
                .unwrap_or(0)
                .max(record.revision);
            (record, min_rev)
        })
    }) else {
        return;
    };
    if next_title != record.title {
        persist(
            ChatRecord {
                title: next_title,
                revision: revision(min_rev),
                ..(*record).clone()
            },
            SaveKind::Rename,
        );
    }
}

pub(crate) fn retry_failed() {
    let failed = chat().with_untracked(|c| c.history.failed_rename.clone());
    if let Some(failed) = failed {
        rename(failed.id, &failed.title);
    }
}

pub(crate) fn clear_error() {
    chat().update(|c| {
        c.history.error.clear();
        c.history.failed_rename = None;
    });
}

fn markdown(record: &ChatRecord, user: &str, assistant: &str) -> String {
    use std::fmt::Write;
    let mut output = format!("# {}\n", record.title);
    for exchange in &record.exchanges {
        let _ = writeln!(
            output,
            "\n## {user}\n\n{}\n\n## {assistant}\n\n{}",
            exchange.prompt, exchange.reply
        );
    }
    output
}

pub(crate) fn export(id: i64) {
    let Some(record) = chat().with_untracked(|c| c.history.get(id).cloned()) else {
        return;
    };
    let services = app_services();
    let project = services.project;
    let ai = services.ai;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = SaveDialog::new()
                .file_name("chat.md")
                .title(nsh_core::t!("ai.export_chat"))
                .filter(FileFilter::new("Markdown", ["md"]));
            match pick_save_path(dialog).await {
                Ok(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("md");
                    }
                    let user = nsh_core::t!("ai.chat_user");
                    let assistant = nsh_core::t!("ai.title");
                    background_task(
                        move |_| {
                            let mut record = record;
                            if let Some(ai) = ai {
                                ai.redact_chat(Arc::make_mut(&mut record));
                            }
                            let content = markdown(&record, &user, &assistant);
                            project
                                .write_project_file(&path, &content)
                                .map_err(|e| e.to_string())?;
                            Ok(path)
                        },
                        |result| match result {
                            Ok(path) => set_status_custom(format!(
                                "{} · {}",
                                nsh_core::t!("ai.export_chat"),
                                path.display()
                            )),
                            Err(e) => set_status_custom(e),
                        },
                    );
                }
                Ok(None) => {}
                Err(e) => set_status_custom(e),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::*;
    use std::path::Path;
    #[component]
    fn HistoryPanel() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        chat().update(|c| {
            c.page = Page::History;
            c.history.update(Arc::new(ChatRecord {
                id: 7,
                title: "First chat".into(),
                ..Default::default()
            }));
            c.history.active = Some(7);
        });
        crate::panels::assistant::panel()
    }

    #[test]
    fn active_chat_rename_takes_focus_and_escape_keeps_the_title() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HistoryPanel>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("First chat")?;
        assert!(ui.screen().selected("id:assistant-history-7")?);
        ui.press("Rename chat")?;
        ui.wait_for("id:assistant-history-title")?;
        ui.press_key("escape")?;
        ui.wait_for("First chat")?;
        ui.press("Rename chat")?;
        ui.clear("id:assistant-history-title")?;
        ui.wait_for("Enter a single-line title of 1 to 160 characters.")?;
        assert!(!ui.screen().enabled("Rename chat")?);
        ui.press_key("escape")?;
        ui.wait_for("First chat")
    }

    #[test]
    fn redaction_precedes_title_truncation_persistence_and_export() {
        let secret = "secret-key-".repeat(20);
        let turn = Turn {
            prompt: format!("Question {secret}"),
            reply: secret.clone(),
            complete: true,
            ..Default::default()
        };
        let record = sanitize(transcript(&[turn], None).unwrap(), |record| {
            let item = &mut record.exchanges[0];
            item.prompt = item.prompt.replace(&secret, "•••");
            item.reply = item.reply.replace(&secret, "•••");
        });
        assert_eq!(record.title, "Question •••");
        assert!(
            !serde_json::to_string(&record.exchanges)
                .unwrap()
                .contains("secret-key")
        );
        assert!(!markdown(&record, "You", "Assistant").contains("secret-key"));
    }
    #[test]
    fn search_restore_and_export_keep_only_visible_text() {
        let mut original = Turn {
            prompt: "  项目\nBuild  ".into(),
            whole: true,
            ..Default::default()
        };
        let first = sanitize(
            transcript(std::slice::from_ref(&original), None).unwrap(),
            |_| {},
        );
        assert_eq!(first.title, "项目 Build");
        original.complete = true;
        original.reply = "Ответ\n```ts\nconst n = 3\n```".into();
        let mut updated = transcript(&[original], Some(&first)).unwrap();
        updated.title = "Updated".into();
        let mut history = History::default();
        history.update(Arc::new(updated.clone()));
        history.merge(vec![first]);
        assert_eq!(history.search("оТвЕТ").len(), 1);
        assert_eq!(history.search(" 项目 ")[0].1, "Updated");
        assert!(history.search("absent").is_empty());
        let restored = history.restore(Some(updated.id));
        assert!(!restored[0].whole && restored[0].snapshot.is_none());
        assert!(transcript(&restored, Some(&updated)).is_none());
        assert!(
            markdown(&updated, "You", "Assistant")
                .contains("## Assistant\n\nОтвет\n```ts\nconst n = 3\n```")
        );
        assert!(
            !valid_title(" \n ") && !valid_title("line\nbreak") && !valid_title(&"a".repeat(161))
        );
        assert!(history.restore(None).is_empty());
        assert!(history.active.is_none());
    }

    type ChatDbMap = std::sync::Mutex<std::collections::HashMap<i64, ChatRecord>>;
    type SaveErrorHook = std::sync::Mutex<Option<String>>;

    struct SlowSaveGate {
        title: String,
        entered: std::sync::Mutex<bool>,
        entered_cv: std::sync::Condvar,
        released: std::sync::Mutex<bool>,
        released_cv: std::sync::Condvar,
    }

    impl SlowSaveGate {
        fn new(title: &str) -> Arc<Self> {
            Arc::new(Self {
                title: title.to_owned(),
                entered: std::sync::Mutex::new(false),
                entered_cv: std::sync::Condvar::new(),
                released: std::sync::Mutex::new(false),
                released_cv: std::sync::Condvar::new(),
            })
        }

        fn wait_entered(&self) {
            let guard = self.entered.lock().unwrap();
            let (_guard, timeout) = self
                .entered_cv
                .wait_timeout_while(guard, std::time::Duration::from_secs(5), |ok| !*ok)
                .unwrap();
            assert!(!timeout.timed_out(), "timed out waiting for slow save");
        }

        fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.released_cv.notify_all();
        }
    }

    struct MockChatProject {
        fallback: Arc<dyn open_deveco_core::ProjectService>,
        db: ChatDbMap,
        fail_save: SaveErrorHook,
        slow_gate: Option<Arc<SlowSaveGate>>,
    }

    impl MockChatProject {
        fn new(
            initial: ChatRecord,
            fail: Option<&str>,
            slow_gate: Option<Arc<SlowSaveGate>>,
        ) -> Self {
            let mut db = std::collections::HashMap::new();
            db.insert(initial.id, initial);
            Self {
                fallback: crate::services::test_services().project,
                db: std::sync::Mutex::new(db),
                fail_save: std::sync::Mutex::new(fail.map(str::to_owned)),
                slow_gate,
            }
        }
    }

    impl open_deveco_core::ProjectService for MockChatProject {
        fn name(&self) -> &'static str {
            "mock-chat-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            self.fallback.detect_project(root)
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            self.fallback.list_recent_projects()
        }
        fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
            self.fallback.save_recent_project(project)
        }
        fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            self.fallback.list_project_files(root)
        }
        fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
            self.fallback.read_project_file(file_path)
        }
        fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
            self.fallback.write_project_file(file_path, content)
        }
        fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
            self.fallback.rename_project_file(old_path, new_path)
        }
        fn create_project_entry(
            &self,
            workspace_root: &Path,
            relative_path: &Path,
            is_dir: bool,
        ) -> CoreResult<()> {
            self.fallback
                .create_project_entry(workspace_root, relative_path, is_dir)
        }
        fn delete_project_entry(
            &self,
            workspace_root: &Path,
            relative_path: &Path,
        ) -> CoreResult<()> {
            self.fallback
                .delete_project_entry(workspace_root, relative_path)
        }
        fn index_resources(&self, root: &Path) -> CoreResult<Vec<ResourceEntry>> {
            self.fallback.index_resources(root)
        }
        fn extract_outline(
            &self,
            file_path: &Path,
            content: &str,
        ) -> CoreResult<Vec<OutlineSymbol>> {
            self.fallback.extract_outline(file_path, content)
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            self.fallback.load_toolchain_settings()
        }
        fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
            self.fallback.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            self.fallback.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
            self.fallback.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            self.fallback.load_log_level()
        }
        fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
            self.fallback.save_log_level(level)
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            self.fallback.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &Path) -> CoreResult<()> {
            self.fallback.watch_workspace(root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.fallback.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            workspace_root: &Path,
            resource_expr: &str,
        ) -> CoreResult<Option<String>> {
            self.fallback
                .resolve_resource(workspace_root, resource_expr)
        }
        fn list_ai_chats(&self, _root: &Path) -> CoreResult<Vec<ChatRecord>> {
            let mut chats: Vec<_> = self.db.lock().unwrap().values().cloned().collect();
            chats.sort_unstable_by_key(|r| std::cmp::Reverse((r.revision, r.id)));
            Ok(chats)
        }
        fn save_ai_chat(&self, _root: &Path, chat: &ChatRecord) -> CoreResult<()> {
            if let Some(gate) = &self.slow_gate
                && chat.title == gate.title
            {
                *gate.entered.lock().unwrap() = true;
                gate.entered_cv.notify_all();
                let released = gate.released.lock().unwrap();
                let _guard = gate
                    .released_cv
                    .wait_timeout_while(released, std::time::Duration::from_secs(5), |ok| !*ok)
                    .unwrap();
                return Err(CoreError::Internal("slow disk timeout".into()));
            }
            if let Some(msg) = self.fail_save.lock().unwrap().clone() {
                return Err(CoreError::Internal(msg));
            }
            let mut db = self.db.lock().unwrap();
            if db
                .get(&chat.id)
                .is_none_or(|existing| chat.revision > existing.revision)
            {
                db.insert(chat.id, chat.clone());
            }
            Ok(())
        }
    }

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[test]
    fn rename_failure_rolls_back_and_allows_same_title_retry_in_light_and_dark_themes()
    -> Result<(), String> {
        let mut err_bgs = Vec::new();
        let mut err_fgs = Vec::new();

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let initial = ChatRecord {
                id: 7,
                revision: 7,
                title: "Alpha".into(),
                exchanges: vec![ChatExchange {
                    prompt: "Hi".into(),
                    reply: "Hello".into(),
                    complete: true,
                }],
            };
            let mock = Arc::new(MockChatProject::new(initial, Some("disk full"), None));
            let previous = crate::services::default_services();
            let _restore = RestoreServices(previous);
            let mut base = crate::services::test_services();
            base.project = mock.clone();
            crate::services::set_app_services(base);

            #[component]
            fn RetryRenamePanel() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                state().update(|s| s.project.root = PathBuf::from("/tmp/ai-history-ui"));
                chat().update(|c| c.page = Page::History);
                load();
                crate::panels::assistant::panel()
            }

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RetryRenamePanel>());
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
            let mut ui = nsh_testing::Headless::start(cfg).unwrap();
            ui.wait_for("Alpha")?;

            // 1. Fail A -> B: row reverts cleanly to A and banner surfaces retry.
            ui.press("id:assistant-history-rename-7")?;
            ui.wait_for("id:assistant-history-title")?;
            ui.clear("id:assistant-history-title")?;
            ui.type_text("id:assistant-history-title", "Beta")?;
            ui.press("id:assistant-history-save")?;
            ui.wait_for("id:assistant-history-error")?;
            ui.wait_for("id:assistant-history-retry")?;
            ui.wait_for("Alpha")?;
            assert!(
                ui.screen()
                    .span_style("id:assistant-history-7 >> text:Alpha")
                    .is_ok()
            );
            assert!(
                ui.screen()
                    .texts()
                    .iter()
                    .any(|t| t.contains("Could not save chat history") && t.contains("disk full"))
            );
            assert_eq!(mock.db.lock().unwrap().get(&7).unwrap().title, "Alpha");

            let err_layout = ui.screen().layout("id:assistant-history-error")?.unwrap();
            assert!(
                !err_layout.hidden && !err_layout.clipped && err_layout.bounds.size.height > px(0.)
            );
            let err_bg = ui
                .screen()
                .view_style("id:assistant-history-error")?
                .unwrap()
                .background_color;
            assert!(err_bg.is_some());
            err_bgs.push(err_bg);
            err_fgs.push(
                ui.screen()
                    .span_style("id:assistant-history-error >> text:/Could not save/")?
                    .color,
            );

            // 2. Retry exact same title B via Retry action once storage recovers.
            *mock.fail_save.lock().unwrap() = None;
            ui.press("id:assistant-history-retry")?;
            ui.wait_for("Beta")?;
            ui.wait_for_gone(
                "id:assistant-history-error",
                std::time::Duration::from_secs(2),
            )?;
            assert_eq!(mock.db.lock().unwrap().get(&7).unwrap().title, "Beta");

            // 3. Failed rename B -> C dismissed, then re-submitted with identical C succeeds.
            *mock.fail_save.lock().unwrap() = Some("write error".into());
            ui.press("id:assistant-history-rename-7")?;
            ui.wait_for("id:assistant-history-title")?;
            ui.clear("id:assistant-history-title")?;
            ui.type_text("id:assistant-history-title", "Gamma")?;
            ui.press("id:assistant-history-save")?;
            ui.wait_for("id:assistant-history-error")?;
            ui.wait_for("Beta")?;
            ui.press("id:assistant-history-error-dismiss")?;
            ui.wait_for_gone(
                "id:assistant-history-error",
                std::time::Duration::from_secs(2),
            )?;

            *mock.fail_save.lock().unwrap() = None;
            ui.press("id:assistant-history-rename-7")?;
            ui.wait_for("id:assistant-history-title")?;
            ui.clear("id:assistant-history-title")?;
            ui.type_text("id:assistant-history-title", "Gamma")?;
            ui.press("id:assistant-history-save")?;
            ui.wait_for("Gamma")?;
            assert_eq!(mock.db.lock().unwrap().get(&7).unwrap().title, "Gamma");

            drop(ui);

            // 4. Reloaded session reads Gamma from persisted database.
            let mut reload_cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RetryRenamePanel>());
            reload_cfg.environment.color_scheme = scheme;
            reload_cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
            let mut reloaded = nsh_testing::Headless::start(reload_cfg).unwrap();
            reloaded.wait_for("Gamma")?;
            assert_eq!(reloaded.screen().count("id:assistant-history-error")?, 0);
        }

        assert_ne!(err_bgs[0], err_bgs[1]);
        assert_ne!(err_fgs[0], err_fgs[1]);
        Ok(())
    }

    #[test]
    fn stale_older_rename_failure_never_rolls_back_newer_succeeded_revision() -> Result<(), String>
    {
        let initial = ChatRecord {
            id: 7,
            revision: 7,
            title: "Alpha".into(),
            exchanges: vec![ChatExchange {
                prompt: "Hi".into(),
                reply: "Hello".into(),
                complete: true,
            }],
        };
        let gate = SlowSaveGate::new("SlowFail");
        let mock = Arc::new(MockChatProject::new(initial, None, Some(gate.clone())));
        let previous = crate::services::default_services();
        let _restore = RestoreServices(previous);
        let mut base = crate::services::test_services();
        base.project = mock.clone();
        crate::services::set_app_services(base);

        #[component]
        fn ConcurrentRenamePanel() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            state().update(|s| s.project.root = PathBuf::from("/tmp/ai-history-concurrent"));
            chat().update(|c| c.page = Page::History);
            load();
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    chat().with(|c| {
                        format!(
                            "SAVES={} TITLE={} FAILED={}",
                            c.history.completed_saves,
                            c.history
                                .search("")
                                .first()
                                .map(|(_, title)| title.as_str())
                                .unwrap_or(""),
                            c.history.failed_rename.is_some()
                        )
                    })
                }))
                .child(crate::panels::assistant::panel())
        }

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConcurrentRenamePanel>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(820.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("SAVES=0 TITLE=Alpha FAILED=false")?;

        // Start slow rename A -> SlowFail and block inside save_ai_chat.
        ui.press("id:assistant-history-rename-7")?;
        ui.wait_for("id:assistant-history-title")?;
        ui.clear("id:assistant-history-title")?;
        ui.type_text("id:assistant-history-title", "SlowFail")?;
        ui.press("id:assistant-history-save")?;
        gate.wait_entered();

        // While SlowFail is still in flight, issue and complete newer rename -> FreshWin.
        ui.press("id:assistant-history-rename-7")?;
        ui.wait_for("id:assistant-history-title")?;
        ui.clear("id:assistant-history-title")?;
        ui.type_text("id:assistant-history-title", "FreshWin")?;
        ui.press("id:assistant-history-save")?;
        ui.wait_for("SAVES=1 TITLE=FreshWin FAILED=false")?;
        assert_eq!(mock.db.lock().unwrap().get(&7).unwrap().title, "FreshWin");

        // Now let the older SlowFail request finish with an error: must keep FreshWin.
        gate.release();
        ui.wait_for("SAVES=2 TITLE=FreshWin FAILED=false")?;
        assert_eq!(ui.screen().count("id:assistant-history-error")?, 0);
        assert_eq!(mock.db.lock().unwrap().get(&7).unwrap().title, "FreshWin");
        Ok(())
    }
}
