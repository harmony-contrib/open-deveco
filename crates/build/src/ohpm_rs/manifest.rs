//! Stage an exact manifest edit. Never overwrite a concurrent editor save on rollback.
use open_deveco_core::{CoreError, CoreResult, OhpmDepScope, OhpmOperation};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn io(error: std::io::Error) -> CoreError {
    CoreError::ProcessFailed(error.to_string())
}
fn changed() -> CoreError {
    CoreError::InvalidInput("OHPM manifest changed on disk".into())
}

pub(super) struct Change {
    path: PathBuf,
    before: String,
    after: String,
}
impl Change {
    pub fn prepare(root: &Path, op: &OhpmOperation) -> CoreResult<Option<Self>> {
        let path = root.join("oh-package.json5");
        if !path.symlink_metadata().map_err(io)?.is_file() {
            return Err(changed());
        }
        let before = fs::read_to_string(&path).map_err(io)?;
        let (scope, name, version) = match op {
            OhpmOperation::Add {
                scope,
                name,
                version,
            } => (
                Some(*scope),
                name,
                Some(if version.is_empty() {
                    "latest"
                } else {
                    version.as_str()
                }),
            ),
            OhpmOperation::Remove { name } => (None, name, None),
            OhpmOperation::Install | OhpmOperation::Update => {
                return Ok(Some(Self {
                    path,
                    after: before.clone(),
                    before,
                }));
            }
            OhpmOperation::InstallAll => return Ok(None),
        };
        let document: serde_json::Value = json5::from_str(&before)
            .map_err(|_| CoreError::InvalidInput("Invalid oh-package.json5".into()))?;
        let mut target = scope;
        for group in OhpmDepScope::ALL {
            if document[group.json_key()].get(name).is_some() {
                if target.is_some_and(|s| s != group) {
                    return Err(CoreError::InvalidInput(
                        "Dependency already declared in another scope".into(),
                    ));
                }
                target = Some(group);
            }
        }
        let group = target.ok_or_else(changed)?;
        let after =
            open_deveco_json5_edit::patch_dependency(&before, group.json_key(), name, version)
                .map_err(|e| CoreError::InvalidInput(e.to_owned()))?;
        Ok(Some(Self {
            path,
            before,
            after,
        }))
    }
    fn write(&self, original: &str, next: &str) -> CoreResult<()> {
        let mut out =
            tempfile::NamedTempFile::new_in(self.path.parent().ok_or_else(changed)?).map_err(io)?;
        out.write_all(next.as_bytes()).map_err(io)?;
        let meta = self.path.symlink_metadata().map_err(io)?;
        if !meta.is_file() || fs::read_to_string(&self.path).map_err(io)? != original {
            return Err(changed());
        }
        out.as_file()
            .set_permissions(meta.permissions())
            .map_err(io)?;
        out.persist(&self.path).map_err(|e| io(e.error))?;
        Ok(())
    }
    pub fn apply(&self) -> CoreResult<()> {
        if self.after == self.before {
            return Ok(());
        }
        self.write(&self.before, &self.after)
    }
    pub fn rollback(&self) -> CoreResult<()> {
        if self.after == self.before {
            return Ok(());
        }
        self.write(&self.after, &self.before)
    }
    pub fn verify(&self) -> CoreResult<()> {
        if !self.path.symlink_metadata().map_err(io)?.is_file() {
            return Err(changed());
        }
        let actual = fs::read_to_string(&self.path).map_err(io)?;
        if actual == self.after {
            return Ok(());
        }
        let lost = find_changed_deps(&self.after, &actual);
        if lost.is_empty() {
            Err(changed())
        } else {
            Err(CoreError::InvalidInput(format!(
                "OHPM manifest changed on disk; affected dependencies: {}",
                lost.join(", ")
            )))
        }
    }
}

fn find_changed_deps(expected_raw: &str, actual_raw: &str) -> Vec<String> {
    let Ok(expected) = json5::from_str::<serde_json::Value>(expected_raw) else {
        return Vec::new();
    };
    let Ok(actual) = json5::from_str::<serde_json::Value>(actual_raw) else {
        return Vec::new();
    };
    let mut changed = Vec::new();
    for scope in OhpmDepScope::ALL {
        let key = scope.json_key();
        let Some(exp_map) = expected.get(key).and_then(|v| v.as_object()) else {
            continue;
        };
        let act_map = actual.get(key).and_then(|v| v.as_object());
        for (name, exp_val) in exp_map {
            if act_map.and_then(|m| m.get(name)) != Some(exp_val) {
                changed.push(format!("{key}:{name}"));
            }
        }
    }
    changed
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_other_dependencies_comments_and_concurrent_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oh-package.json5");
        let raw = "{\r\n // keep\r\n dependencies:{other:'1', demo:'0.2'},devDependencies:{tool:'2'}}\r\n";
        fs::write(&path, raw).unwrap();
        let op = OhpmOperation::Add {
            scope: OhpmDepScope::Dependencies,
            name: "demo".into(),
            version: "1.1".into(),
        };
        let change = Change::prepare(dir.path(), &op).unwrap().unwrap();
        change.apply().unwrap();
        let next = fs::read_to_string(&path).unwrap();
        assert!(
            next.contains("// keep\r\n dependencies:{other:'1'")
                && next.ends_with("devDependencies:{tool:'2'}}\r\n")
        );
        change.rollback().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        change.apply().unwrap();
        fs::write(&path, "{}").unwrap();
        assert!(change.rollback().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{}");
    }

    #[test]
    fn prepares_exact_range_and_empty_dependency_versions_in_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oh-package.json5");
        fs::write(&path, "{dependencies:{},devDependencies:{}}").unwrap();
        let cases = [
            ("exact-pkg", "1.2.3", "1.2.3"),
            ("caret-pkg", "^1.2.3", "^1.2.3"),
            ("tilde-pkg", "~1.2.3", "~1.2.3"),
            ("range-pkg", ">=1.2.0 <2.0.0", ">=1.2.0 <2.0.0"),
            ("empty-pkg", "", "latest"),
        ];
        for (name, input, expected) in cases {
            let op = OhpmOperation::Add {
                scope: OhpmDepScope::Dependencies,
                name: name.into(),
                version: input.into(),
            };
            let change = Change::prepare(dir.path(), &op).unwrap().unwrap();
            change.apply().unwrap();
            let doc: serde_json::Value =
                json5::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(doc["dependencies"][name].as_str(), Some(expected));
        }
    }

    #[test]
    fn verifies_noop_add_and_reports_lost_dependencies_across_scopes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oh-package.json5");
        let raw = r#"{
  dependencies: { "@ohos/axios": "^2.2.0" },
  devDependencies: { "@ohos/hypium": "1.0.19" },
  dynamicDependencies: { "dyn-mod": ">=1.0.0 <2.0.0" }
}"#;
        fs::write(&path, raw).unwrap();
        let noop_add = OhpmOperation::Add {
            scope: OhpmDepScope::Dependencies,
            name: "@ohos/axios".into(),
            version: "^2.2.0".into(),
        };
        let change = Change::prepare(dir.path(), &noop_add).unwrap().unwrap();
        change.apply().unwrap();
        change.verify().unwrap();

        // Simulate lossy rewrite that drops unrelated scopes.
        fs::write(&path, r#"{ dependencies: { "@ohos/axios": "^2.2.0" } }"#).unwrap();
        let err = change.verify().unwrap_err().to_string();
        assert!(err.contains("devDependencies:@ohos/hypium"), "{err}");
        assert!(err.contains("dynamicDependencies:dyn-mod"), "{err}");
    }
}
