//! `open-deveco-project` 独立工程、SQLite 历史记录、配置持久化、资源索引与磁盘监听模块。

mod db;
mod scanner;
mod toolchain;
mod watcher;

use std::path::{Path, PathBuf};

use open_deveco_core::{
    CoreResult, OutlineSymbol, ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord,
    ResourceEntry, ToolchainSettings,
};

use db::{ProjectDb, default_db_path};
use watcher::WorkspaceWatcher;

/// 工程解析、SQLite 持久化、资源索引与文件监听管理器。
#[derive(Debug)]
pub struct ProjectManager {
    db: ProjectDb,
    watcher: WorkspaceWatcher,
}

impl Default for ProjectManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProjectManager {
    pub fn new() -> Self {
        Self {
            db: ProjectDb::new(default_db_path()),
            watcher: WorkspaceWatcher::new(),
        }
    }

    pub fn with_db_path(db_path: PathBuf) -> Self {
        Self {
            db: ProjectDb::new(db_path),
            watcher: WorkspaceWatcher::new(),
        }
    }

    pub fn db_path(&self) -> &Path {
        self.db.db_path()
    }
}

impl ProjectService for ProjectManager {
    fn name(&self) -> &'static str {
        "project-manager(sqlite+fs+watch)"
    }

    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo> {
        scanner::detect_project(workspace_root)
    }

    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        self.db.list_recent()
    }

    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        self.db.upsert_project(project)
    }

    fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        scanner::list_project_files(workspace_root)
    }

    fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
        scanner::read_project_file(file_path)
    }

    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
        scanner::write_project_file(file_path, content)
    }

    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
        scanner::rename_project_file(old_path, new_path)
    }

    fn create_project_entry(
        &self,
        workspace_root: &Path,
        relative_path: &Path,
        is_dir: bool,
    ) -> CoreResult<()> {
        scanner::create_project_entry(workspace_root, relative_path, is_dir)
    }

    fn delete_project_entry(&self, workspace_root: &Path, relative_path: &Path) -> CoreResult<()> {
        scanner::delete_project_entry(workspace_root, relative_path)
    }

    fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
        scanner::index_resources(workspace_root)
    }

    fn extract_outline(&self, file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
        scanner::extract_outline(file_path, content)
    }

    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.db.load_toolchain_settings()
    }

    fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        self.db.save_toolchain_settings(settings)
    }

    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        self.db.load_ui_locale()
    }

    fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        self.db.save_ui_locale(locale)
    }

    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(toolchain::detect_toolchain_settings())
    }

    fn watch_workspace(&self, workspace_root: &Path) -> CoreResult<()> {
        self.watcher.watch(workspace_root)
    }

    fn take_workspace_changed(&self) -> bool {
        self.watcher.take_changed()
    }

    fn resolve_resource(
        &self,
        workspace_root: &Path,
        resource_expr: &str,
    ) -> CoreResult<Option<String>> {
        scanner::resolve_resource(workspace_root, resource_expr)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use open_deveco_core::ModuleKind;

    use super::*;

    #[test]
    fn saves_recent_project_to_sqlite_and_scans_real_files() {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = std::env::temp_dir().join(format!("open_deveco_proj_test_{uniq}"));
        let project_dir = temp_root.join("MyHarmonyApp");
        let db_file = temp_root.join("db").join("history.db");

        fs::create_dir_all(project_dir.join("AppScope")).unwrap();
        fs::create_dir_all(project_dir.join("entry/src/main/ets/pages")).unwrap();
        fs::write(
            project_dir.join("oh-package.json5"),
            r#"{ "name": "my-harmony-app", "version": "1.0.0" }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("AppScope/app.json5"),
            r#"{ "app": { "bundleName": "com.example.myharmony" } }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("build-profile.json5"),
            r#"{ "modules": [{ "name": "entry", "srcPath": "./entry" }] }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("entry/src/main/module.json5"),
            r#"{ "module": { "name": "entry", "type": "entry" } }"#,
        )
        .unwrap();
        fs::write(
            project_dir.join("entry/src/main/ets/pages/Index.ets"),
            "struct Index {}",
        )
        .unwrap();

        let pm = ProjectManager::with_db_path(db_file);
        let info = pm.detect_project(&project_dir).unwrap();
        assert_eq!(info.name, "my-harmony-app");
        assert_eq!(info.bundle_name.as_deref(), Some("com.example.myharmony"));
        assert_eq!(info.modules.len(), 1);
        assert_eq!(info.modules[0].kind, ModuleKind::Entry);

        pm.save_recent_project(&info).unwrap();
        let recent = pm.list_recent_projects().unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].name, "my-harmony-app");

        let tree = pm.list_project_files(&project_dir).unwrap();
        assert!(tree.iter().any(|item| item.name == "Index.ets" && !item.is_dir));

        let content = pm
            .read_project_file(&project_dir.join("entry/src/main/ets/pages/Index.ets"))
            .unwrap();
        assert_eq!(content, "struct Index {}");

        let _ = fs::remove_dir_all(&temp_root);
    }
}
