use super::*;
use open_deveco_core::{FileEncoding, ProjectService, history::ReviewMode};

fn fixture() -> (tempfile::TempDir, ProjectManager, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir(&root).unwrap();
    let project = ProjectManager::with_db_path(tmp.path().join("history.db"));
    (tmp, project, root.canonicalize().unwrap())
}

#[test]
fn deleted_tree_is_one_change_with_empty_dirs_and_non_text_bytes() {
    let (tmp, p, root) = fixture();
    fs::create_dir_all(root.join("src/components/empty")).unwrap();
    fs::write(root.join("src/components/Icon.png"), [0xff, 0, 0x01]).unwrap();
    fs::write(root.join("src/Index.ets"), "示例").unwrap();
    p.delete_project_entry(&root, Path::new("src")).unwrap();
    assert!(!root.join("src").exists());
    let rows = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions;
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .all(|item| item.deletion && item.change_id == rows[0].change_id)
    );
    let ids: Vec<_> = rows.iter().map(|e| e.id).collect();
    let text = rows.iter().find(|e| e.kind == Kind::Text).unwrap();
    assert_eq!(text.byte_len, 6);
    assert_eq!(
        p.local_history_timeline(&root, "", true, "Index")
            .unwrap()
            .revisions
            .len(),
        1
    );
    assert_eq!(
        p.local_history_timeline(&root, "src/Index.ets", false, "示例")
            .unwrap()
            .revisions
            .len(),
        1
    );
    assert!(
        p.local_history_timeline(&root, "src/Index.ets", false, "Absent")
            .unwrap()
            .revisions
            .is_empty()
    );
    let preview = p.preview_local_history(&root, text.id).unwrap();
    assert_eq!(preview.text.as_deref(), Some("示例"));
    assert!(!preview.exists);
    let binary = rows.iter().find(|e| e.kind == Kind::Binary).unwrap();
    assert!(
        p.preview_local_history(&root, binary.id)
            .unwrap()
            .text
            .is_none()
    );
    assert!(
        p.list_local_history(&root, &binary.path)
            .unwrap()
            .is_empty()
    );
    assert!(p.restore_local_history(tmp.path(), &ids, None).is_err());
    assert!(p.preview_local_history(tmp.path(), text.id).is_err());
    p.restore_local_history(&root, &ids, None).unwrap();
    assert_eq!(
        fs::read(root.join("src/components/Icon.png")).unwrap(),
        [0xff, 0, 1]
    );
    assert!(root.join("src/components/empty").is_dir());
    assert_eq!(
        fs::read_to_string(root.join("src/Index.ets")).unwrap(),
        "示例"
    );
}

#[test]
fn mixed_selections_changed_files_and_recreated_targets_are_protected() {
    let (_tmp, p, root) = fixture();
    fs::write(root.join("a"), "first").unwrap();
    fs::write(root.join("b"), "second").unwrap();
    p.delete_project_entries(&root, &["a".into(), "b".into()])
        .unwrap();
    let rows = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions;
    let first = rows.iter().find(|row| row.path == "a").unwrap().id;
    let second = rows.iter().find(|row| row.path == "b").unwrap().id;
    fs::write(root.join("b"), "recreated").unwrap();
    assert!(
        p.restore_local_history(&root, &[first, second], None)
            .is_err()
    );
    assert!(!root.join("a").exists());
    assert!(
        p.restore_local_history(&root, &[second], Some("stale"))
            .is_err()
    );
    assert_eq!(fs::read_to_string(root.join("b")).unwrap(), "recreated");
    p.restore_local_history(&root, &[second], Some("recreated"))
        .unwrap();
    assert_eq!(fs::read_to_string(root.join("b")).unwrap(), "second");
    let checkpoint = p.list_local_history(&root, "b").unwrap().remove(0);
    assert_eq!(checkpoint.content, "recreated");
    assert!(
        p.restore_local_history(&root, &[checkpoint.id, first], None)
            .is_err()
    );
}

#[test]
fn backup_error_preserves_every_original_entry() {
    let (tmp, _, root) = fixture();
    let p = ProjectManager::with_db_path(tmp.path().to_owned());
    fs::write(root.join("a"), "A").unwrap();
    fs::create_dir(root.join("b")).unwrap();
    assert!(
        p.delete_project_entries(&root, &["a".into(), "b".into()])
            .is_err()
    );
    assert!(root.join("b").is_dir());
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "A");
}

#[test]
fn directory_filter_is_literal_and_retention_prunes_by_age() {
    let (_tmp, p, root) = fixture();
    for name in ["a_%/entry.ets", "a_edit/entry.ets", "a_%more/other"] {
        p.save_local_history(&root, name, "body", None).unwrap();
    }
    let rows = p
        .local_history_timeline(&root, "a_%", true, "")
        .unwrap()
        .revisions;
    assert_eq!(rows.len(), 1);
    let id = rows[0].id;
    assert!(p.set_local_history_days(0).is_err());
    let conn = rusqlite::Connection::open(p.db_path()).unwrap();
    conn.execute(
        "UPDATE local_history SET timestamp_ms=timestamp_ms-2*86400000 WHERE id=?1",
        [id],
    )
    .unwrap();
    assert!(p.preview_local_history(&root, id).is_ok());
    p.set_local_history_days(1).unwrap();
    let reopened = ProjectManager::with_db_path(p.db_path().to_owned());
    assert!(reopened.preview_local_history(&root, id).is_err());
    let timeline = reopened
        .local_history_timeline(&root, "", true, "")
        .unwrap();
    assert_eq!(timeline.days, 1);
    assert_eq!(timeline.revisions.len(), 2);
    assert!(
        reopened
            .local_history_timeline(&root, "../outside", true, "")
            .is_err()
    );
}

#[test]
fn watched_tree_captures_external_deletion_and_respects_ignored_entries() {
    let (_tmp, p, root) = fixture();
    fs::create_dir_all(root.join("entry/build")).unwrap();
    fs::write(root.join("entry/Index.ets"), "initial").unwrap();
    fs::write(root.join("entry/.env"), "excluded").unwrap();
    fs::write(root.join("entry/build/cache"), "ignored").unwrap();
    p.watch_workspace(&root).unwrap();
    assert!(
        p.local_history_timeline(&root, "", true, "")
            .unwrap()
            .revisions
            .is_empty()
    );
    fs::write(root.join("entry/Index.ets"), "changed").unwrap();
    p.history.changed(&[root.join("entry/Index.ets")]);
    p.history.flush(&root).unwrap();
    fs::remove_dir_all(root.join("entry")).unwrap();
    let rows = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions;
    assert_eq!(rows.len(), 2);
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    p.restore_local_history(&root, &ids, None).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("entry/Index.ets")).unwrap(),
        "changed"
    );
    assert!(!root.join("entry/.env").exists());
    assert!(!root.join("entry/build").exists());
}

#[cfg(unix)]
#[test]
fn restore_rejects_symlink_components_and_outside_paths() {
    let (tmp, p, root) = fixture();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a"), "a").unwrap();
    p.label_local_history_entry(&root, "src", "Saved").unwrap();
    let snap = p
        .local_history_timeline(&root, "src/a", false, "")
        .unwrap()
        .revisions
        .remove(0);
    assert_eq!(snap.label.as_deref(), Some("Saved"));
    fs::remove_dir_all(root.join("src")).unwrap();
    std::os::unix::fs::symlink(tmp.path(), root.join("src")).unwrap();
    assert!(p.preview_local_history(&root, snap.id).is_err());
    assert!(p.restore_local_history(&root, &[snap.id], None).is_err());
    assert!(!tmp.path().join("a").exists());
}

#[test]
fn range_review_combines_earliest_preimages_and_deletions_in_scope_only() {
    use open_deveco_core::history::ReviewMode;
    let (_tmp, p, root) = fixture();
    fs::create_dir_all(root.join("src/old")).unwrap();
    fs::write(root.join("src/old/b.ets"), "recover").unwrap();
    fs::write(root.join("src/a.ets"), "first").unwrap();
    fs::write(root.join("outside"), "stay").unwrap();
    let a = Path::new("src/a.ets");
    p.write_history_document(&root, a, "second").unwrap();
    let selected = p
        .local_history_timeline(&root, "src", true, "")
        .unwrap()
        .revisions[0]
        .id;
    p.write_history_document(&root, a, "third").unwrap();
    p.delete_project_entry(&root, Path::new("src/old")).unwrap();
    p.write_history_document(&root, Path::new("outside"), "untouched")
        .unwrap();
    let review = p
        .review_local_history(&root, "src", true, selected, ReviewMode::Rollback)
        .unwrap();
    assert_eq!(review.changes.len(), 3);
    assert_eq!(review.files.len(), 3);
    assert_eq!(review.files[0].text.as_deref(), Some("first"));
    assert_eq!(review.files[0].current.as_deref(), Some("third"));
    assert!(!root.join("src/old").exists());
    assert_eq!(fs::read_to_string(root.join(a)).unwrap(), "third");
    let mut tampered = review.clone();
    tampered.files[0].text = Some("unexpected".into());
    assert!(p.apply_history_review(&root, &tampered).is_err());
    fs::write(root.join(a), "external").unwrap();
    assert!(p.apply_history_review(&root, &review).is_err());
    assert!(!root.join("src/old").exists());
    fs::write(root.join(a), "third").unwrap();
    assert_eq!(p.apply_history_review(&root, &review).unwrap().len(), 3);
    assert_eq!(fs::read_to_string(root.join(a)).unwrap(), "first");
    assert_eq!(
        fs::read_to_string(root.join("src/old/b.ets")).unwrap(),
        "recover"
    );
    assert_eq!(
        fs::read_to_string(root.join("outside")).unwrap(),
        "untouched"
    );
    assert!(p.apply_history_review(&root, &review).is_err());
}

#[test]
fn history_patch_preserves_line_endings_and_never_overwrites_or_changes_project() {
    use open_deveco_core::history::ReviewMode;
    let (tmp, p, root) = fixture();
    let a = "a b.ets";
    fs::write(root.join(a), "first\r\nold").unwrap();
    p.write_history_document(&root, Path::new(a), "first\r\nnew\r\n")
        .unwrap();
    let selected = p
        .local_history_timeline(&root, a, false, "")
        .unwrap()
        .revisions[0]
        .id;
    let plan = p
        .review_local_history(&root, a, false, selected, ReviewMode::Patch)
        .unwrap();
    assert!(p.apply_history_review(&root, &plan).is_err());
    let export = |path: &Path, reverse| p.export_history_patch(&root, &plan, path, reverse);
    assert!(export(&root.join("inside.patch"), false).is_err());
    assert!(export(&tmp.path().join("outside.txt"), false).is_err());
    let path = tmp.path().join("outside.patch");
    export(&path, false).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("--- a/a b.ets\t\n+++ b/a b.ets\t\n"));
    assert!(
        text.contains("@@ -1,2 +1,2 @@\n first\r\n-old\n\\ No newline at end of file\n+new\r\n")
    );
    assert!(export(&path, true).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(
        fs::read_to_string(root.join(a)).unwrap(),
        "first\r\nnew\r\n"
    );
    fs::write(root.join(a), "changed").unwrap();
    assert!(export(&tmp.path().join("stale.patch"), true).is_err());
    p.delete_project_entry(&root, Path::new(a)).unwrap();
    let selected = p
        .local_history_timeline(&root, a, false, "")
        .unwrap()
        .revisions[0]
        .id;
    let deleted = p
        .review_local_history(&root, a, false, selected, ReviewMode::Patch)
        .unwrap();
    let reverse = tmp.path().join("reverse.diff");
    p.export_history_patch(&root, &deleted, &reverse, true)
        .unwrap();
    assert!(
        fs::read_to_string(reverse)
            .unwrap()
            .contains("--- /dev/null\t\n+++ b/a b.ets\t\n@@ -0,0 +1,1 @@\n+changed\n")
    );
    assert!(!root.join(a).exists());
}

#[test]
fn reviewed_deletions_refuse_recreated_paths_and_can_restore_missing_binary() {
    use open_deveco_core::history::ReviewMode;
    let (_tmp, p, root) = fixture();
    fs::write(root.join("a"), "deleted").unwrap();
    p.delete_project_entry(&root, Path::new("a")).unwrap();
    let selected = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions[0]
        .id;
    fs::write(root.join("a"), "different").unwrap();
    assert!(
        p.review_local_history(&root, "", true, selected, ReviewMode::Rollback)
            .is_err()
    );
    fs::write(root.join("icon"), [0xff, 0]).unwrap();
    p.delete_project_entry(&root, Path::new("icon")).unwrap();
    let id = p
        .local_history_timeline(&root, "icon", false, "")
        .unwrap()
        .revisions[0]
        .id;
    assert!(
        p.review_local_history(&root, "icon", false, id, ReviewMode::Patch)
            .is_err()
    );
    let restore = p
        .review_local_history(&root, "icon", false, id, ReviewMode::Rollback)
        .unwrap();
    p.apply_history_review(&root, &restore).unwrap();
    assert_eq!(fs::read(root.join("icon")).unwrap(), [0xff, 0]);
}

#[test]
fn directory_label_skips_unchanged_assets_and_aborts_on_newer_history() {
    use open_deveco_core::history::ReviewMode;
    let (_tmp, p, root) = fixture();
    fs::write(root.join("source"), "old").unwrap();
    fs::write(root.join("media"), [0xff, 0]).unwrap();
    p.label_local_history_entry(&root, "", "before").unwrap();
    let selected = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions[0]
        .id;
    fs::write(root.join("source"), "now").unwrap();
    let plan = p
        .review_local_history(&root, "", true, selected, ReviewMode::Rollback)
        .unwrap();
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].revision.path, "source");
    p.label_local_history_entry(&root, "", "after").unwrap();
    assert!(p.apply_history_review(&root, &plan).is_err());
    assert_eq!(fs::read_to_string(root.join("source")).unwrap(), "now");
    fs::write(root.join("media"), [0xfe, 0]).unwrap();
    assert!(
        p.review_local_history(&root, "", true, selected, ReviewMode::Patch)
            .is_err()
    );
}

#[test]
fn mixed_restore_removes_newly_created_files_when_existing_writes_fail() {
    let (_tmp, p, root) = fixture();
    fs::create_dir_all(root.join("lost")).unwrap();
    fs::write(root.join("lost/file"), "sample").unwrap();
    p.delete_project_entry(&root, Path::new("lost")).unwrap();
    let ids = p
        .local_history_timeline(&root, "", true, "")
        .unwrap()
        .revisions
        .into_iter()
        .map(|r| r.id)
        .collect::<Vec<_>>();
    let records = p.db.history_records(&root, &ids, false).unwrap();
    let result = publish_missing(&root, &records, || {
        assert_eq!(
            fs::read_to_string(root.join("lost/file")).unwrap(),
            "sample"
        );
        Err(invalid("Existing file changed"))
    });
    assert!(result.is_err());
    assert!(!root.join("lost").exists());
}

#[test]
fn write_project_file_bytes_preserves_utf8_bom_without_duplicating() {
    let (_tmp, p, root) = fixture();
    let path = root.join("src/Active.ets");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice(b"alpha\n");
    p.write_project_file_bytes(&path, &bom).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bom);
    assert_eq!(p.read_project_file_bytes(&path).unwrap(), bom);
    assert_eq!(p.read_project_file(&path).unwrap(), "\u{feff}alpha\n");
    p.write_project_file_bytes(&path, &bom).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bom);
    p.write_project_file_bytes(&path, b"alpha\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"alpha\n");
    assert_eq!(p.read_project_file(&path).unwrap(), "alpha\n");
}

#[test]
fn history_review_preserves_utf8_bom_content_and_restores_marker() {
    use open_deveco_core::history::ReviewMode;
    let (_tmp, p, root) = fixture();
    let rel = "src/Active.ets";
    fs::create_dir_all(root.join("src")).unwrap();
    let path = root.join(rel);
    fs::write(&path, "alpha\n").unwrap();
    let bom = "\u{feff}alpha\n";
    let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
    bom_bytes.extend_from_slice(b"alpha\n");

    // First save adds UTF-8 BOM bytes and records the unbommed original.
    p.write_history_document(&root, Path::new(rel), bom)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), bom_bytes);
    let timeline = p.local_history_timeline(&root, rel, false, "").unwrap();
    assert_eq!(timeline.revisions.len(), 1);
    let preview = p
        .preview_local_history(&root, timeline.revisions[0].id)
        .unwrap();
    assert_eq!(preview.text.as_deref(), Some("alpha\n"));
    assert_eq!(preview.current.as_deref(), Some(bom));

    // Repeating the same canonical save neither duplicates bytes nor history.
    p.write_history_document(&root, Path::new(rel), bom)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), bom_bytes);
    assert_eq!(
        p.local_history_timeline(&root, rel, false, "")
            .unwrap()
            .revisions
            .len(),
        1
    );

    // Clearing back to UTF-8 records the BOM original and removes BOM bytes.
    p.write_history_document(&root, Path::new(rel), "beta\n")
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"beta\n");
    let timeline = p.local_history_timeline(&root, rel, false, "").unwrap();
    assert_eq!(timeline.revisions.len(), 2);
    let clear_id = timeline.revisions[0].id;
    let preview = p.preview_local_history(&root, clear_id).unwrap();
    assert_eq!(preview.text.as_deref(), Some(bom));
    assert_eq!(preview.current.as_deref(), Some("beta\n"));

    // Rolling the review back restores the BOM-marked bytes verbatim.
    let review = p
        .review_local_history(&root, rel, false, clear_id, ReviewMode::Rollback)
        .unwrap();
    assert_eq!(review.files[0].text.as_deref(), Some(bom));
    assert_eq!(review.files[0].current.as_deref(), Some("beta\n"));
    p.apply_history_review(&root, &review).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bom_bytes);
}

fn utf16le_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn gbk_bytes(text: &str) -> Vec<u8> {
    let (bytes, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors, "test text must encode as GBK");
    bytes.into_owned()
}

#[test]
fn encoded_saves_record_pre_save_bytes_and_local_history_restore_preserves_encoding() {
    let (_tmp, p, root) = fixture();
    fs::create_dir_all(root.join("src")).unwrap();
    let cases = [
        (
            "src/utf8.ets",
            "旧版本\n".as_bytes().to_vec(),
            "新版本\n".as_bytes().to_vec(),
            "旧版本\n",
            "新版本\n",
            FileEncoding::Utf8,
            None,
        ),
        (
            "src/gbk.ets",
            gbk_bytes("中文\n"),
            gbk_bytes("新中文\n"),
            "中文\n",
            "新中文\n",
            FileEncoding::Gbk,
            Some(FileEncoding::Gbk),
        ),
        (
            "src/utf16.ets",
            utf16le_bom("中文\n"),
            utf16le_bom("新中文\n"),
            "中文\n",
            "新中文\n",
            FileEncoding::Utf16Le,
            None,
        ),
    ];
    for (index, (rel, original, saved, original_text, saved_text, encoding, hint)) in
        cases.into_iter().enumerate()
    {
        let path = root.join(rel);
        fs::write(&path, &original).unwrap();
        match hint {
            Some(hint) => p
                .write_history_encoded_document(&root, Path::new(rel), &saved, hint)
                .unwrap(),
            None => p
                .write_history_bytes_document(&root, Path::new(rel), &saved)
                .unwrap(),
        }
        assert_eq!(fs::read(&path).unwrap(), saved);
        let timeline = p.local_history_timeline(&root, rel, false, "").unwrap();
        assert_eq!(timeline.revisions.len(), 1, "{rel}");
        let revision = &timeline.revisions[0];
        assert_eq!(revision.kind, Kind::Text, "{rel}");
        assert_eq!(revision.encoding, Some(encoding), "{rel}");
        let preview = p.preview_local_history(&root, revision.id).unwrap();
        assert_eq!(preview.text.as_deref(), Some(original_text), "{rel}");
        assert_eq!(preview.current.as_deref(), Some(saved_text), "{rel}");

        if index % 2 == 0 {
            let plan = p
                .review_local_history(&root, rel, false, revision.id, ReviewMode::Rollback)
                .unwrap();
            assert_eq!(plan.files.len(), 1, "{rel}");
            assert_eq!(plan.files[0].text.as_deref(), Some(original_text), "{rel}");
            assert_eq!(plan.files[0].current.as_deref(), Some(saved_text), "{rel}");
            p.apply_history_review(&root, &plan).unwrap();
        } else {
            let expected = preview.current.as_deref().unwrap();
            p.restore_local_history(&root, &[revision.id], Some(expected))
                .unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), original, "{rel}");
    }
}

#[test]
fn iso_8859_1_history_preview_and_restore_keep_latin1_bytes() {
    let (_tmp, p, root) = fixture();
    let rel = "notes.txt";
    let path = root.join(rel);
    let original = b"caf\xE9\n".to_vec();
    let saved = b"caf\xE9 r\xE9sum\xE9\n".to_vec();
    fs::write(&path, &original).unwrap();
    p.write_history_encoded_document(&root, Path::new(rel), &saved, FileEncoding::Iso88591)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), saved);
    let revision = p
        .local_history_timeline(&root, rel, false, "")
        .unwrap()
        .revisions
        .remove(0);
    assert_eq!(revision.encoding, Some(FileEncoding::Iso88591));
    let preview = p.preview_local_history(&root, revision.id).unwrap();
    assert_eq!(preview.text.as_deref(), Some("café\n"));
    assert_eq!(preview.current.as_deref(), Some("café résumé\n"));
    p.restore_local_history(&root, &[revision.id], preview.current.as_deref())
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
}
