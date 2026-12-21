//! Resolve literal JSON5 references within the owning module and workspace.
use super::{
    locate::{Segment, scan_objects},
    parse_resource_ref,
};
use crate::{
    LspManager,
    text::{offset_at, range_of},
};
use open_deveco_core::{LocationLink, TextPosition};
use std::path::{Component, Path, PathBuf};

fn source_set(path: &Path) -> Option<&Path> {
    path.ancestors()
        .skip(1)
        .find(|d| d.parent().is_some_and(|p| p.ends_with("src")))
}
fn literal(text: &str) -> Option<String> {
    if !text.starts_with(['\'', '"']) {
        return None;
    }
    json5::from_str(text).ok()
}

impl LspManager {
    fn config_target(&self, root: &Path, file: &Path) -> Option<String> {
        if !file.starts_with(root) || file.components().any(|p| matches!(p, Component::ParentDir)) {
            return None;
        }
        if let Some(doc) = self.docs.read().ok()?.get(file) {
            return Some(doc.content.clone());
        }
        let canonical = file.canonicalize().ok()?;
        if !canonical.starts_with(root.canonicalize().ok()?) {
            return None;
        }
        let meta = canonical.metadata().ok()?;
        if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
            return None;
        }
        std::fs::read_to_string(canonical).ok()
    }

    pub(crate) fn json_definition(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
    ) -> Option<LocationLink> {
        let at = offset_at(text, pos);
        let item = scan_objects(text)
            .into_iter()
            .filter(|v| v.value.contains(&at))
            .min_by_key(|v| v.value.len())?;
        let value = literal(&text[item.value])?;
        let root = self.workspace_root_snapshot()?;
        if !path.starts_with(&root) {
            return None;
        }
        let base = source_set(path)?;
        let module = base.parent()?.parent()?;
        let key = item.path.iter().rev().find_map(|s| match s {
            Segment::Key(k) => Some(k.as_str()),
            _ => None,
        });
        if let Some((kind, name)) = parse_resource_ref(&value) {
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_-.".contains(c))
            {
                return None;
            }
            let mut entries = self.resources_snapshot();
            entries.retain(|entry| {
                entry.kind == kind
                    && entry.name == name
                    && (entry.file_path.starts_with(module)
                        || entry.file_path.starts_with(root.join("AppScope")))
            });
            entries.sort_by_key(|e| {
                (
                    !e.file_path.starts_with(base),
                    !e.file_path.starts_with(module),
                    e.qualifier != "base",
                )
            });
            for e in entries {
                let file = e.file_path;
                if matches!(kind, "media" | "rawfile") {
                    if file
                        .canonicalize()
                        .ok()?
                        .starts_with(root.canonicalize().ok()?)
                        && file.is_file()
                    {
                        return Some(LocationLink {
                            file,
                            range: Default::default(),
                        });
                    }
                    continue;
                }
                let Some(target) = self.config_target(&root, &file) else {
                    continue;
                };
                if kind == "profile" {
                    return Some(LocationLink {
                        file,
                        range: Default::default(),
                    });
                }
                if let Some(row)=scan_objects(&target).into_iter().find(|row| {
                    matches!(row.path.as_slice(),[Segment::Key(t),Segment::Index(_),Segment::Key(k)] if t==kind && k=="name")
                        && literal(&target[row.value.clone()]).as_deref()==Some(name)
                }) {
                    let ident = row.key?;
                    return Some(LocationLink{file,range:range_of(&target,&ident)});
                }
            }
            if kind == "profile" {
                let file = base
                    .join("resources/base/profile")
                    .join(format!("{name}.json"));
                self.config_target(&root, &file)?;
                return Some(LocationLink {
                    file,
                    range: Default::default(),
                });
            }
            return None;
        }
        let value: PathBuf = Path::new(&value)
            .components()
            .filter(|c| *c != Component::CurDir)
            .collect();
        if value.as_os_str().is_empty()
            || value
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return None;
        }
        let file = match key? {
            "srcEntry" | "srcEntrance" => base.join(&value),
            "src"
                if path.ends_with("main_pages.json")
                    || path.parent().is_some_and(|p| p.ends_with("profile")) =>
            {
                base.join("ets").join(&value)
            }
            "pageSourceFile" if path.parent().is_some_and(|p| p.ends_with("profile")) => {
                if value.starts_with("src") {
                    module.join(&value)
                } else {
                    base.join(&value)
                }
            }
            "source" if path.ends_with("mock-config.json5") => module.join(&value),
            _ => return None,
        };
        let file = if file.extension().is_none() {
            file.with_extension("ets")
        } else {
            file
        };
        if !file
            .extension()
            .is_some_and(|ext| matches!(ext.to_str(), Some("ets" | "ts" | "js" | "hml")))
        {
            return None;
        }
        let target = self.config_target(&root, &file)?;
        let stem = file.file_stem()?.to_str()?;
        let range = crate::selection::structure::symbols(&file, &target)
            .ok()?
            .into_iter()
            .find(|s| s.symbol.name == stem)
            .map(|s| open_deveco_core::TextRange {
                start: s.selection,
                end: TextPosition {
                    column: s.selection.column + stem.encode_utf16().count() as u32,
                    ..s.selection
                },
            })
            .unwrap_or_default();
        Some(LocationLink { file, range })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::position_at;
    use open_deveco_core::{LspService, ResourceEntry};
    use std::fs;
    #[test]
    fn follows_real_modules_resources_profiles_and_page_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let lsp = LspManager::in_process();
        let root = tmp.path();
        lsp.configure_workspace(root, &Default::default());
        let base = root.join("entry/src/main");
        let pages = base.join("resources/base/profile/main_pages.json");
        let strings = base.join("resources/base/element/string.json");
        let source = base.join("ets/pages/Index.ets");
        let route = base.join("resources/base/profile/router_map.json");
        let ability = base.join("ets").join("EntryAbility.ets");
        for dir in [
            pages.parent().unwrap(),
            strings.parent().unwrap(),
            source.parent().unwrap(),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(&strings, "{string:[{name:'title',value:'Demo'}]}").unwrap();
        fs::write(&source, "@Component\nstruct Index {}").unwrap();
        fs::write(&ability, "// header\nexport default class EntryAbility {}").unwrap();
        fs::write(&pages, "{src:['pages/Index']}").unwrap();
        lsp.update_resource_index(vec![ResourceEntry {
            module_name: "entry".into(),
            kind: "string".into(),
            name: "title".into(),
            qualifier: "base".into(),
            file_path: strings.clone(),
            line: 1,
            value: "Demo".into(),
            resource_expr: "app.string.title".into(),
        }]);
        let manifest = base.join("module.json5");
        let goto = |path: &Path, text: &str, token: &str| {
            lsp.goto_definition(path, text, position_at(text, text.find(token).unwrap() + 1))
                .unwrap()
        };
        let json = "{module:{label:'$string:title',pages:'$profile:main_pages',srcEntry:'./ets/EntryAbility.ets'}}";
        let link = goto(&manifest, json, "title").unwrap();
        assert_eq!(link.file, strings);
        assert_eq!(link.range.start.column, 10);
        fs::write(
            &strings,
            r#"{"string":[{
      "name": "title",
      "value": "Demo"
    }]}"#,
        )
        .unwrap();
        let name = goto(&manifest, json, "title").unwrap();
        assert_eq!(name.range.start, TextPosition { line: 1, column: 6 });
        assert_eq!(
            goto(&manifest, json, "EntryAbility")
                .unwrap()
                .file
                .as_os_str(),
            ability.as_os_str()
        );
        assert_eq!(goto(&manifest, json, "main_pages").unwrap().file, pages);
        assert_eq!(
            goto(&manifest, json, "EntryAbility")
                .unwrap()
                .range
                .start
                .line,
            1
        );
        assert_eq!(
            goto(&pages, "{src:['pages/Index']}", "Index").unwrap().file,
            source
        );
        assert_eq!(
            goto(
                &route,
                "{routerMap:[{pageSourceFile:'src/main/ets/pages/Index.ets'}]}",
                "Index"
            )
            .map(|l| l.file),
            Some(source)
        );
        assert!(goto(&manifest, "{srcEntry:'../../../other.ets'}", "other").is_none());
    }
}
#[cfg(test)]
mod schema_tests {
    use super::*;
    use crate::json5_validator::{format_json5, lint_json5};
    #[test]
    fn project_metadata_has_typed_schemas_and_lossless_comments() {
        let source = "// options\r\n{ url:'https://demo', /* local */ enabled:true, // keep\r\n }";
        let formatted = format_json5(source).unwrap();
        for comment in ["// options", "/* local */", "// keep", "'https://demo'"] {
            assert!(formatted.contains(comment));
        }
        assert_eq!(format_json5(&formatted).unwrap(), formatted);
        for (file, code, good, bad) in [
            (
                "mock-config.json5",
                "ohos-mock-schema",
                "{'lib':{source:'src/mock/lib.ets'}}",
                "{'lib':{source:12}}",
            ),
            (
                "oh-package-lock.json5",
                "ohos-ohpm-lock-schema",
                "{lockfileVersion:'3',packages:{}}",
                "{packages:{lib:{resolved:false}}}",
            ),
        ] {
            let check = |data| {
                lint_json5(Path::new(file), data)
                    .into_iter()
                    .any(|d| d.code.as_deref() == Some(code))
            };
            assert!(!check(good), "{file}");
            assert!(check(bad), "{file}");
        }
    }
}
