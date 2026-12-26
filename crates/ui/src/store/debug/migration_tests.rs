use super::*;
use crate::services::{app_services, set_app_services};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

static MIGRATION_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct SavedBreakpointProject {
    saved: Mutex<HashMap<PathBuf, DebugBreakpoints>>,
}

impl ProjectService for SavedBreakpointProject {
    fn name(&self) -> &'static str {
        "saved-breakpoint-project"
    }

    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            root: root.to_path_buf(),
            name: root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("proj")
                .into(),
            bundle_name: Some("com.example.demo".into()),
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        })
    }

    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        Ok(Vec::new())
    }

    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }

    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        Ok(Vec::new())
    }

    fn read_project_file(&self, path: &Path) -> CoreResult<String> {
        std::fs::read_to_string(path).map_err(|e| CoreError::Internal(e.to_string()))
    }

    fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
        std::fs::write(path, content).map_err(|e| CoreError::Internal(e.to_string()))
    }

    fn rename_project_file(&self, old: &Path, new: &Path) -> CoreResult<()> {
        std::fs::rename(old, new).map_err(|e| CoreError::Internal(e.to_string()))
    }

    fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
        Ok(())
    }

    fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
        Ok(())
    }

    fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
        Ok(Vec::new())
    }

    fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
        Ok(Vec::new())
    }

    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(Default::default())
    }

    fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
        Ok(())
    }

    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }

    fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
        Ok(())
    }

    fn load_log_level(&self) -> CoreResult<Option<String>> {
        Ok(None)
    }

    fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
        Ok(())
    }

    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(Default::default())
    }

    fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }

    fn take_workspace_changed(&self) -> bool {
        false
    }

    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }

    fn load_breakpoints(&self, root: &Path) -> CoreResult<DebugBreakpoints> {
        let key = open_deveco_core::path::normalize_workspace_path(root);
        Ok(self
            .saved
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .unwrap_or_default())
    }

    fn save_breakpoints(&self, root: &Path, state: &DebugBreakpoints) -> CoreResult<()> {
        let key = open_deveco_core::path::normalize_workspace_path(root);
        self.saved.lock().unwrap().insert(key, state.clone());
        Ok(())
    }
}

struct ServiceGuard(AppServices);
impl Drop for ServiceGuard {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

fn setup_local_state(files: Vec<(PathBuf, &str)>, points: Vec<SourceBreakpoint>) -> IdeState {
    let dir = std::env::temp_dir().join("open-deveco-issue-259-store");
    let _ = std::fs::create_dir_all(&dir);
    let root = open_deveco_core::path::normalize_workspace_path(&dir);
    let entries: Vec<FileEntry> = files
        .into_iter()
        .map(|(path, content)| FileEntry {
            path: path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned()
                .into(),
            display_name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file.ets")
                .to_owned()
                .into(),
            full_path: path,
            content: Some(content.to_owned().into()),
            language: LanguageId::ArkTs,
            dirty: false,
            pinned: false,
        })
        .collect();
    let mut s = IdeState {
        screen: AppScreen::Workspace,
        open_tabs: (0..entries.len()).collect(),
        active_file_index: (!entries.is_empty()).then_some(0),
        files: entries,
        breakpoints: points,
        ..Default::default()
    };
    s.project.root = root;
    s
}

fn apply_edit(
    s: &mut IdeState,
    idx: usize,
    next: &str,
    allow_tombstones: bool,
) -> Option<BreakpointEditSync> {
    let path = s.files[idx].full_path.clone();
    let old = s.files[idx].content.clone().unwrap_or_default();
    s.files[idx].content = Some(next.to_owned().into());
    s.files[idx].dirty = true;
    let sync = migrate_breakpoints_on_edit(s, &path, &old, next, allow_tombstones);
    apply_breakpoint_edit_sync(sync.clone());
    sync
}

#[test]
fn insert_and_delete_above_migrates_breakpoints_metadata_dependencies_and_initial_config() {
    let _lock = MIGRATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let orig = app_services();
    let _guard = ServiceGuard(orig.clone());
    let project_svc = Arc::new(SavedBreakpointProject::default());
    set_app_services(AppServices {
        project: project_svc.clone(),
        ..orig
    });

    let root = open_deveco_core::path::normalize_workspace_path(
        &std::env::temp_dir().join("open-deveco-issue-259-store"),
    );
    let entry_path = root.join("src").join("Index.ets");
    let other_path = root.join("src").join("Other.ets");
    let initial_points = vec![
        SourceBreakpoint {
            file: entry_path.clone(),
            line: 1,
            enabled: true,
            verified: true,
            ..Default::default()
        },
        SourceBreakpoint {
            file: entry_path.clone(),
            line: 3,
            condition: Some("count > 0".into()),
            hit_condition: Some("2".into()),
            log_message: Some("x={count}".into()),
            enabled: false,
            suspend: Some(false),
            temporary: true,
            verified: true,
            ..Default::default()
        },
        SourceBreakpoint {
            file: other_path.clone(),
            line: 2,
            after: Some((entry_path.clone(), 3)),
            enabled: true,
            verified: true,
            ..Default::default()
        },
    ];
    let mut s = setup_local_state(
        vec![
            (entry_path.clone(), "line1\nline2\nlet target = 1;\nline4\n"),
            (other_path.clone(), "other1\nother2\n"),
        ],
        initial_points,
    );

    // Insert 2 lines above the entire file: both Index.ets lines move by +2,
    // Other.ets line stays at 2 while its `after` dependency shifts to 5.
    assert!(
        apply_edit(
            &mut s,
            0,
            "new1\nnew2\nline1\nline2\nlet target = 1;\nline4\n",
            true,
        )
        .is_some()
    );
    assert_eq!(s.breakpoints[0].line, 3);
    assert!(!s.breakpoints[0].verified);
    assert_eq!(s.breakpoints[1].line, 5);
    assert!(!s.breakpoints[1].verified);
    assert_eq!(s.breakpoints[1].condition.as_deref(), Some("count > 0"));
    assert_eq!(s.breakpoints[1].hit_condition.as_deref(), Some("2"));
    assert_eq!(s.breakpoints[1].log_message.as_deref(), Some("x={count}"));
    assert!(!s.breakpoints[1].enabled);
    assert_eq!(s.breakpoints[1].suspend, Some(false));
    assert!(s.breakpoints[1].temporary);
    assert_eq!(s.breakpoints[2].line, 2);
    assert!(s.breakpoints[2].verified);
    assert_eq!(s.breakpoints[2].after, Some((entry_path.clone(), 5)));

    // Insert line below all breakpoints in Index.ets: nothing shifts.
    assert!(
        apply_edit(
            &mut s,
            0,
            "new1\nnew2\nline1\nline2\nlet target = 1;\nline4\nbelow\n",
            true,
        )
        .is_none()
    );
    assert_eq!(s.breakpoints[0].line, 3);
    assert_eq!(s.breakpoints[1].line, 5);
    assert_eq!(s.breakpoints[2].line, 2);
    assert_eq!(s.breakpoints[2].after, Some((entry_path.clone(), 5)));

    // Delete 1 line between line 3 (`line1`) and line 5 (`let target = 1;`).
    assert!(
        apply_edit(
            &mut s,
            0,
            "new1\nnew2\nline1\nlet target = 1;\nline4\nbelow\n",
            true,
        )
        .is_some()
    );
    assert_eq!(s.breakpoints[0].line, 3);
    assert_eq!(s.breakpoints[1].line, 4);
    assert_eq!(s.breakpoints[2].line, 2);
    assert_eq!(s.breakpoints[2].after, Some((entry_path.clone(), 4)));

    let saved = project_svc.load_breakpoints(&root).unwrap();
    assert_eq!(saved.breakpoints, s.breakpoints);
}

#[test]
fn multi_hunk_replace_and_reformat_preserve_surviving_lines_and_drop_deleted_hunk_lines() {
    let _lock = MIGRATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let orig = app_services();
    let _guard = ServiceGuard(orig.clone());
    set_app_services(AppServices {
        project: Arc::new(SavedBreakpointProject::default()),
        ..orig
    });

    let root = open_deveco_core::path::normalize_workspace_path(
        &std::env::temp_dir().join("open-deveco-issue-259-store"),
    );
    let file_path = root.join("Format.ets");
    let before = "fn f() {\n  // header\n  let a=1;\n  // mid\n  let b = 2;\n}\n";
    let points = vec![
        SourceBreakpoint {
            file: file_path.clone(),
            line: 2,
            ..Default::default()
        },
        SourceBreakpoint {
            file: file_path.clone(),
            line: 3,
            condition: Some("a == 1".into()),
            ..Default::default()
        },
        SourceBreakpoint {
            file: file_path.clone(),
            line: 5,
            log_message: Some("b={b}".into()),
            ..Default::default()
        },
    ];
    let mut s = setup_local_state(vec![(file_path.clone(), before)], points);

    // Multi-hunk edit: prepend import, replace (`// header`, `let a=1;`) with `let a = 1;`,
    // and insert blank line before `let b = 2;`.
    let after = "import x from './x';\nfn f() {\n  let a = 1;\n\n  // mid\n  let b = 2;\n}\n";
    apply_edit(&mut s, 0, after, true);

    assert_eq!(s.breakpoints.len(), 2);
    assert_eq!(s.breakpoints[0].line, 3);
    assert_eq!(s.breakpoints[0].condition.as_deref(), Some("a == 1"));
    assert_eq!(s.breakpoints[1].line, 6);
    assert_eq!(s.breakpoints[1].log_message.as_deref(), Some("b={b}"));
}

#[test]
fn deleting_target_line_removes_breakpoint_clears_dangling_after_and_undo_restores() {
    let _lock = MIGRATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let orig = app_services();
    let _guard = ServiceGuard(orig.clone());
    let project_svc = Arc::new(SavedBreakpointProject::default());
    set_app_services(AppServices {
        project: project_svc.clone(),
        ..orig
    });

    let root = open_deveco_core::path::normalize_workspace_path(
        &std::env::temp_dir().join("open-deveco-issue-259-store"),
    );
    let file_path = root.join("Index.ets");
    let before = "l1\nlet target = 1;\nl3\n";
    let points = vec![
        SourceBreakpoint {
            file: file_path.clone(),
            line: 2,
            condition: Some("x == 1".into()),
            ..Default::default()
        },
        SourceBreakpoint {
            file: file_path.clone(),
            line: 3,
            after: Some((file_path.clone(), 2)),
            ..Default::default()
        },
    ];
    let mut s = setup_local_state(vec![(file_path.clone(), before)], points);

    // Delete line 2 (`let target = 1;`): breakpoint on line 2 is removed,
    // line 3 shifts up to line 2 with `after` cleared, and notification is logged.
    let sync = apply_edit(&mut s, 0, "l1\nl3\n", true).unwrap();
    assert_eq!(
        sync.removed_notice.as_deref(),
        Some("Removed 1 breakpoint(s) on deleted line(s) in Index.ets")
    );
    assert_eq!(s.breakpoints.len(), 1);
    assert_eq!(s.breakpoints[0].line, 2);
    assert!(s.breakpoints[0].after.is_none());
    assert!(
        s.debug_console_logs
            .iter()
            .any(|l| l.contains("Removed 1 breakpoint(s) on deleted line(s) in Index.ets"))
    );
    assert_eq!(
        project_svc
            .load_breakpoints(&root)
            .unwrap()
            .breakpoints
            .len(),
        1
    );

    // Undo returning to exact pre-delete content restores deleted line breakpoint.
    apply_edit(&mut s, 0, before, true);
    assert_eq!(s.breakpoints.len(), 2);
    assert!(s.breakpoints.iter().any(|p| p.line == 3));
    let restored_target = s.breakpoints.iter().find(|p| p.line == 2).unwrap();
    assert_eq!(restored_target.condition.as_deref(), Some("x == 1"));
}

#[test]
fn non_tombstone_reload_does_not_resurrect_and_normalized_path_lookup_matches() {
    let _lock = MIGRATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let orig = app_services();
    let _guard = ServiceGuard(orig.clone());
    set_app_services(AppServices {
        project: Arc::new(SavedBreakpointProject::default()),
        ..orig
    });

    let root = open_deveco_core::path::normalize_workspace_path(
        &std::env::temp_dir().join("open-deveco-issue-259-store"),
    );
    let canonical = root.join("pages").join("Main.ets");
    let dotted = root.join("pages").join(".").join("Main.ets");
    let mut s = setup_local_state(
        vec![(canonical.clone(), "a\nb\nc\n")],
        vec![SourceBreakpoint {
            file: dotted.clone(),
            line: 2,
            ..Default::default()
        }],
    );

    assert!(same_source_path(&dotted, &canonical));
    assert!(source_file_exists_in(&s.files, &dotted));

    // Delete line 2 via editor (captures tombstone), then simulate disk reload (`allow_tombstones = false`)
    // returning the old file contents: disk reload clears tombstones so the deleted breakpoint must stay gone.
    apply_edit(&mut s, 0, "a\nc\n", true);
    assert!(s.breakpoints.is_empty());
    let disk_sync = apply_edit(&mut s, 0, "a\nb\nc\n", false);
    assert!(disk_sync.is_none());
    assert!(s.breakpoints.is_empty());
}
