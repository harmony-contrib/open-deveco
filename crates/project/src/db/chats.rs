//! Per-project assistant history. Each save is an immutable transcript snapshot.
//! Worker completion order must not cause a partial reply to replace the final answer.
use super::*;
use open_deveco_core::ai::ChatRecord;

fn project_key(root: &Path) -> CoreResult<String> {
    if root.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput("Missing chat project".into()));
    }
    normalize_workspace_path(root)
        .into_os_string()
        .into_string()
        .map_err(|_| CoreError::InvalidInput("Invalid chat project path".into()))
}

fn failed(error: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("AI history: {error}"))
}

impl ProjectDb {
    pub(crate) fn save_ai_chat(&self, root: &Path, chat: &ChatRecord) -> CoreResult<()> {
        let key = project_key(root)?;
        let title = chat.title.trim();
        if title.is_empty()
            || title.chars().count() > 160
            || title.chars().any(char::is_control)
            || chat.id <= 0
            || chat.revision < chat.id
            || chat.exchanges.is_empty()
        {
            return Err(CoreError::InvalidInput("Invalid chat transcript".into()));
        }
        let exchanges = serde_json::to_string(&chat.exchanges).map_err(failed)?;
        self.open_conn()?
            .execute(
                "INSERT INTO ai_chats (workspace_root,id,revision,title,exchanges)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(workspace_root,id) DO UPDATE SET
                 revision = excluded.revision,
                 title = excluded.title,
                 exchanges = excluded.exchanges
             WHERE excluded.revision > ai_chats.revision",
                params![key, chat.id, chat.revision, title, exchanges],
            )
            .map_err(failed)?;
        Ok(())
    }

    pub(crate) fn list_ai_chats(&self, root: &Path) -> CoreResult<Vec<ChatRecord>> {
        let key = project_key(root)?;
        let conn = self.open_conn()?;
        let mut statement = conn
            .prepare(
                "SELECT id,revision,title,exchanges FROM ai_chats
             WHERE workspace_root = ?1 ORDER BY revision DESC,id DESC",
            )
            .map_err(failed)?;
        let mut rows = statement.query([key]).map_err(failed)?;
        let mut chats = Vec::new();
        while let Some(row) = rows.next().map_err(failed)? {
            let exchanges: String = row.get(3).map_err(failed)?;
            chats.push(ChatRecord {
                id: row.get(0).map_err(failed)?,
                revision: row.get(1).map_err(failed)?,
                title: row.get(2).map_err(failed)?,
                exchanges: serde_json::from_str(&exchanges).map_err(failed)?,
            });
        }
        Ok(chats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::ai::ChatExchange;

    #[test]
    fn chat_restart_rename_and_stale_save_are_isolated_by_project() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let open = || ProjectDb::new(temp.path().join("history.db"));
        let db = open();
        let mut chat = ChatRecord {
            id: 10,
            revision: 10,
            title: "计划".into(),
            exchanges: vec![ChatExchange {
                prompt: "你好".into(),
                ..Default::default()
            }],
        };
        db.save_ai_chat(&a, &chat).unwrap();
        db.save_ai_chat(&b, &chat).unwrap();
        chat.title = "Renamed".into();
        chat.revision = 12;
        chat.exchanges[0].reply = "Ответ".into();
        chat.exchanges[0].complete = true;
        db.save_ai_chat(&a, &chat).unwrap();
        chat.revision = 11;
        chat.title = "Late partial".into();
        db.save_ai_chat(&a, &chat).unwrap();
        drop(db);
        let db = open();
        let restored = db.list_ai_chats(&a).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].title, "Renamed");
        assert_eq!(restored[0].exchanges[0].reply, "Ответ");
        assert!(restored[0].exchanges[0].complete);
        assert_eq!(db.list_ai_chats(&b).unwrap()[0].title, "计划");
        chat.title = "  ".into();
        assert!(db.save_ai_chat(&a, &chat).is_err());
        assert!(db.list_ai_chats(Path::new("")).is_err());
    }

    #[test]
    fn chat_rename_failure_preserves_previous_title_and_allows_same_title_retry() {
        let temp = tempfile::tempdir().unwrap();
        let ws = temp.path().join("ws");
        fs::create_dir(&ws).unwrap();
        let db_path = temp.path().join("history.db");
        let db = ProjectDb::new(db_path.clone());

        let initial = ChatRecord {
            id: 10,
            revision: 10,
            title: "Alpha".into(),
            exchanges: vec![ChatExchange {
                prompt: "Hello".into(),
                reply: "World".into(),
                complete: true,
            }],
        };
        db.save_ai_chat(&ws, &initial).unwrap();

        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER abort_rename_beta BEFORE UPDATE ON ai_chats
             WHEN NEW.title = 'Beta'
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

        let mut rename_b = ChatRecord {
            revision: 11,
            title: "Beta".into(),
            ..initial.clone()
        };
        assert!(db.save_ai_chat(&ws, &rename_b).is_err());

        conn.execute_batch("DROP TRIGGER IF EXISTS abort_rename_beta;")
            .unwrap();
        drop(conn);

        assert_eq!(db.list_ai_chats(&ws).unwrap()[0].title, "Alpha");

        rename_b.revision = 12;
        db.save_ai_chat(&ws, &rename_b).unwrap();

        let stale = ChatRecord {
            revision: 11,
            title: "Stale".into(),
            ..initial
        };
        db.save_ai_chat(&ws, &stale).unwrap();

        let reopened = ProjectDb::new(db_path).list_ai_chats(&ws).unwrap();
        assert_eq!(reopened.len(), 1);
        assert_eq!(reopened[0].title, "Beta");
        assert_eq!(reopened[0].revision, 12);
    }
}
