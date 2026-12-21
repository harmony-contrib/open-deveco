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

#[derive(Default, Clone)]
pub(crate) struct History {
    pub(super) active: Option<i64>,
    root: Option<PathBuf>,
    loaded: bool,
    pub loading: bool,
    pub error: String,
    // Cloning the chat signal on each streamed delta must not copy the archive.
    records: Arc<Vec<Arc<ChatRecord>>>,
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
            if merged
                .get(&record.id)
                .is_none_or(|v| v.revision < record.revision)
            {
                merged.insert(record.id, Arc::new(record));
            }
        }
        let mut entries: Vec<_> = merged.into_values().collect();
        entries.sort_unstable_by_key(|r| std::cmp::Reverse((r.revision, r.id)));
        self.records = Arc::new(entries);
    }

    fn update(&mut self, record: Arc<ChatRecord>) {
        let entries = Arc::make_mut(&mut self.records);
        entries.retain(|r| r.id != record.id);
        entries.insert(0, record);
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

fn persist(record: ChatRecord) {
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
    chat().update(|c| {
        c.history.root = Some(root.clone());
        c.history.update(record.clone());
    });
    let project = app_services().project;
    let path = root.clone();
    background_task(
        move |_| {
            project
                .save_ai_chat(&path, &record)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if let Err(e) = result
                && chat().with_untracked(|c| c.history.root.as_ref() == Some(&root))
            {
                let error = format!("{} · {e}", nsh_core::t!("ai.history_error"));
                chat().update(|c| c.history.error = error.clone());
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
        transcript(&c.turns, previous)
    });
    if let Some(record) = record {
        chat().update(|c| c.history.active = Some(record.id));
        persist(record);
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
    let Some(record) = chat().with_untracked(|c| c.history.get(id).cloned()) else {
        return;
    };
    if title.trim() != record.title {
        persist(ChatRecord {
            title: title.trim().to_owned(),
            revision: revision(record.revision),
            ..(*record).clone()
        });
    }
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
}
