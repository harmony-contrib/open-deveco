//! Keep native requests, document notifications and backend lifetime scoped
//! to the same package. No filesystem discovery on didChange.
use super::*;

#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct ServerKey {
    pub(super) route: Adapter,
    pub(super) root: PathBuf,
}

fn cangjie_root(workspace: &Path, document: &Path) -> Option<PathBuf> {
    let relative = document.strip_prefix(workspace).ok()?;
    let mut current = workspace.to_owned();
    let mut package = current.clone();
    let check = |dir: &Path| {
        let manifest = dir.join("cjpm.toml");
        manifest.is_file() && !manifest.is_symlink()
    };
    for part in relative.parent()?.components() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        current.push(name);
        if current.is_symlink() {
            return None;
        }
        if check(&current) {
            package = current.clone();
        }
    }
    (!document.is_symlink()).then_some(package)
}

impl Sidecars {
    pub(super) fn backend(&self, route: Adapter, path: &Path) -> Option<&Arc<Backend>> {
        let root = if matches!(route, Adapter::Clangd | Adapter::Cangjie) {
            self.affinity.get(path)?
        } else {
            self.root.as_ref()?
        };
        self.backends.get(&ServerKey {
            route,
            root: root.clone(),
        })
    }

    pub(super) fn route_key(
        &mut self,
        route: Adapter,
        document: Option<&Path>,
    ) -> Option<ServerKey> {
        let root = self.root.as_ref()?;
        if matches!(route, Adapter::Clangd | Adapter::Cangjie)
            && let Some(file) = document
        {
            if let Some(cached) = self.affinity.get(file) {
                return Some(ServerKey {
                    route,
                    root: cached.clone(),
                });
            }
            let module = if route == Adapter::Clangd {
                crate::cpp::server_root(root, file)
            } else {
                cangjie_root(root, file)?
            };
            if !module.starts_with(root) || !file.starts_with(&module) {
                return None;
            }
            self.affinity.insert(file.to_owned(), module.clone());
            return Some(ServerKey {
                route,
                root: module,
            });
        }
        Some(ServerKey {
            route,
            root: root.clone(),
        })
    }
}

impl LspManager {
    pub(crate) fn workspace_clients(&self, route: Adapter) -> Vec<Arc<LspClient>> {
        let all = self
            .sidecars
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .backends
            .iter()
            .filter(|(k, _)| k.route == route)
            .map(|(_, v)| v.clone())
            .collect::<Vec<_>>();
        // Bound waiting to a single initialize timeout even for large workspaces.
        all.iter()
            .enumerate()
            .filter_map(|(i, b)| if i == 0 { b.client() } else { b.active() })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cangjie_affinity_is_nearest_pinned_and_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mut servers = Sidecars {
            root: Some(root.to_owned()),
            ..Default::default()
        };
        for module in ["alpha", "alpha/nested", "beta"] {
            let path = root.join(module);
            std::fs::create_dir_all(path.join("src")).unwrap();
            std::fs::write(path.join("cjpm.toml"), "[package]").unwrap();
            let file = path.join("src/index.cj");
            let key = servers.route_key(Adapter::Cangjie, Some(&file)).unwrap();
            assert_eq!(key.root, path);
            servers
                .backends
                .insert(key.clone(), Arc::new(Backend::default()));
            assert!(Arc::ptr_eq(
                servers.backend(Adapter::Cangjie, &file).unwrap(),
                &servers.backends[&key]
            ));
        }
        assert_eq!(servers.backends.len(), 3);
        let file = root.join("alpha/nested/src/index.cj");
        std::fs::remove_file(root.join("alpha/nested/cjpm.toml")).unwrap();
        assert_eq!(
            servers
                .route_key(Adapter::Cangjie, Some(&file))
                .unwrap()
                .root,
            root.join("alpha/nested")
        );
        servers.close(&file, LanguageId::Cangjie);
        assert_eq!(
            servers
                .route_key(Adapter::Cangjie, Some(&file))
                .unwrap()
                .root,
            root.join("alpha")
        );
        assert!(cangjie_root(root, &root.join("../foreign/x.cj")).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("beta"), root.join("link")).unwrap();
            assert!(cangjie_root(root, &root.join("link/x.cj")).is_none());
        }
    }
}
