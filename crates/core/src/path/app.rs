use std::{
    env,
    path::{Path, PathBuf},
};

/// Writable application directories and the read-only bundle resource root.
/// Resolving these paths does not create any directories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub log_dir: PathBuf,
    pub default_projects_dir: PathBuf,
    pub resource_dir: PathBuf,
}

fn override_dir(key: &str) -> Option<PathBuf> {
    let value = env::var_os(key).filter(|v| !v.is_empty())?;
    std::path::absolute(value).ok()
}

impl AppPaths {
    /// Desktop layout. Preserve the existing database, signing and log locations.
    pub fn discover() -> Self {
        let resources = override_dir("OPEN_DEVECO_RESOURCES")
            .unwrap_or_else(|| resource_root(env::current_exe().ok().as_deref()));
        if let Some(root) = override_dir("OPEN_DEVECO_HOME") {
            return Self::portable(&root, resources);
        }
        let home = dirs::home_dir().unwrap_or_else(env::temp_dir);
        let app = |dir: Option<PathBuf>| dir.unwrap_or_else(|| home.clone()).join("open-deveco");
        let data_dir = app(dirs::data_local_dir());
        Self {
            config_dir: app(dirs::config_dir()),
            cache_dir: app(dirs::cache_dir()),
            log_dir: data_dir.join("logs"),
            data_dir,
            default_projects_dir: dirs::document_dir().unwrap_or(home).join("DevEcoProjects"),
            resource_dir: resources,
        }
    }

    /// Keep existing Ability databases and user projects in the filesDir layout.
    pub fn harmonyos(files: &Path) -> Self {
        let root = files.join("open-deveco");
        Self {
            config_dir: root.join("config"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
            data_dir: root,
            default_projects_dir: files.join("OpenDevEcoProjects"),
            resource_dir: files.join("resources"),
        }
    }

    /// A sandbox or portable profile keeps all mutable state inside one root.
    pub fn portable(root: &Path, resource_dir: PathBuf) -> Self {
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
            default_projects_dir: root.join("DevEcoProjects"),
            resource_dir,
        }
    }
}

fn resource_root(executable: Option<&Path>) -> PathBuf {
    if let Some(bin) = executable.and_then(Path::parent) {
        if let Some(contents) = bin.parent() {
            if bin.ends_with("MacOS") && contents.ends_with("Contents") {
                return contents.join("Resources");
            }
            for dir in [
                bin.to_owned(),
                bin.join("resources"),
                contents.join("share/open-deveco"),
            ] {
                if dir.join("locales").is_dir() {
                    return dir;
                }
            }
        }
        #[cfg(not(debug_assertions))]
        return bin.to_owned();
    }
    #[cfg(debug_assertions)]
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2)
        && root.join("locales").is_dir()
    {
        return root.to_owned();
    }
    executable
        .and_then(Path::parent)
        .map(Path::to_owned)
        .unwrap_or_else(env::temp_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_and_bundled_paths_keep_data_separate() {
        let base = env::temp_dir().join("portable profile");
        let exe = base.join("Studio.app/Contents/MacOS/studio");
        let paths = AppPaths::portable(&base, resource_root(Some(&exe)));
        assert_eq!(
            paths.resource_dir,
            base.join("Studio.app/Contents/Resources")
        );
        for dir in [
            paths.config_dir,
            paths.data_dir,
            paths.cache_dir,
            paths.log_dir,
            paths.default_projects_dir,
        ] {
            assert_eq!(dir.parent(), Some(base.as_path()));
        }
    }
}
