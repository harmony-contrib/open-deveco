//! End-cloud project layout. Scaffold templates are generated here without an SDK.
use crate::ProjectManager;
use open_deveco_core::{ArchivedRelease, CoreError, CoreResult, cloud::*};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn invalid(msg: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(msg.to_string())
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "con"
                | "aux"
                | "nul"
                | "prn"
                | "class"
                | "constructor"
                | "export"
                | "import"
                | "default"
                | "new"
                | "interface"
                | "function"
                | "return"
                | "this"
                | "throw"
        )
}
fn regular(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
        && path.canonicalize().as_deref().ok() == Some(path)
}
fn entries(folder: &Path) -> CoreResult<Vec<PathBuf>> {
    if !folder.try_exists().map_err(invalid)? {
        return Ok(vec![]);
    }
    if folder.canonicalize().map_err(invalid)? != folder {
        return Err(invalid("Cloud paths must not follow links"));
    }
    let mut files = Vec::new();
    for item in fs::read_dir(folder).map_err(invalid)? {
        let item = item.map_err(invalid)?;
        if !item.file_type().map_err(invalid)?.is_symlink()
            && !item.file_name().to_string_lossy().starts_with('.')
        {
            files.push(item.path())
        }
        if files.len() > 4096 {
            return Err(invalid("Too many cloud resources"));
        }
    }
    files.sort();
    Ok(files)
}

/// Locate unstripped native debug symbols archived beside a release mapping.
pub(crate) fn release_symbol_dir(directory: &Path) -> Option<PathBuf> {
    let mut candidates = vec![directory.join("symbols")];
    if let Some(parent) = directory.parent() {
        candidates.push(parent.join("symbols"));
    }
    candidates.into_iter().find(|path| {
        path.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
    })
}

/// Release mapping sets under `build/releases`, newest first. Each entry binds
/// the module mapping files and the product-level native symbol directory.
pub(crate) fn archived_releases(root: &Path) -> CoreResult<Vec<ArchivedRelease>> {
    use std::time::UNIX_EPOCH;
    let root = root.canonicalize().map_err(invalid)?;
    let base = root.join("build/releases");
    if !base.try_exists().map_err(invalid)? {
        return Ok(Vec::new());
    }
    if base.canonicalize().map_err(invalid)? != base {
        return Err(invalid("Release paths must not follow links"));
    }
    let mut releases = Vec::new();
    'batches: for batch in entries(&base)?.into_iter().filter(|p| p.is_dir()) {
        for product in entries(&batch)?.into_iter().filter(|p| p.is_dir()) {
            for module in entries(&product)?.into_iter().filter(|p| p.is_dir()) {
                let map = module.join("sourceMaps.map");
                let cache = module.join("nameCache.json");
                let source_map = regular(&map).then(|| map.clone());
                let name_cache = regular(&cache).then(|| cache.clone());
                if source_map.is_none() && name_cache.is_none() {
                    continue;
                }
                if releases.len() >= 256 {
                    break 'batches;
                }
                let modified = module
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                releases.push(ArchivedRelease {
                    batch: batch
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    product: product
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    module: module
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    symbols: release_symbol_dir(&module),
                    directory: module,
                    source_map,
                    name_cache,
                    modified,
                });
            }
        }
    }
    releases.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.batch.cmp(&a.batch))
            .then_with(|| a.product.cmp(&b.product))
            .then_with(|| a.module.cmp(&b.module))
    });
    releases.truncate(256);
    Ok(releases)
}

fn layout(root: &Path) -> CoreResult<Inventory> {
    let root = root.canonicalize().map_err(invalid)?;
    let cloud = root.join("CloudProgram");
    let mut result = Inventory::default();
    if cloud.is_dir() {
        if cloud.canonicalize().map_err(invalid)? != cloud {
            return Err(invalid("Invalid CloudProgram path"));
        }
        result.resources.push(Resource {
            kind: Kind::Program,
            name: "CloudProgram".into(),
            path: cloud.clone(),
        });
        for (dir, kind) in [
            ("cloudfunctions", Kind::Function),
            ("clouddb/objecttypes", Kind::ObjectType),
            ("clouddb/data", Kind::DataEntry),
            ("arkdata/utd", Kind::ArkDataUtd),
        ] {
            for path in entries(&cloud.join(dir))? {
                let name = if kind == Kind::Function && regular(&path.join("index.js")) {
                    path.file_name()
                } else if kind != Kind::Function
                    && regular(&path)
                    && path.extension().is_some_and(|s| s == "json")
                {
                    path.file_stem()
                } else {
                    continue;
                };
                if let Some(n) = name.and_then(|n| n.to_str()) {
                    result.resources.push(Resource {
                        kind,
                        name: n.into(),
                        path,
                    })
                }
            }
        }
    }
    for batch in entries(&root.join("build/releases"))?
        .into_iter()
        .filter(|p| p.is_dir())
    {
        for product in entries(&batch)?.into_iter().filter(|p| p.is_dir()) {
            for file in entries(&product)? {
                if file.is_dir() && regular(&file.join("sourceMaps.map")) {
                    result.archives.push(file)
                } else if regular(&file) && file.extension().is_some_and(|e| e == "app") {
                    result.packages.push(file)
                }
            }
        }
    }
    for dir in entries(&root.join("build/outputs"))?
        .into_iter()
        .filter(|d| d.is_dir())
    {
        result.packages.extend(
            entries(&dir)?
                .into_iter()
                .filter(|f| f.extension().is_some_and(|e| e == "app") && regular(f)),
        );
    }
    result
        .packages
        .sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    result
        .archives
        .sort_by_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    Ok(result)
}

fn field_type(value: &Value) -> Option<&'static str> {
    match value.as_str() {
        Some("string") => Some("string"),
        Some("number") => Some("number"),
        Some("boolean") => Some("boolean"),
        _ => None,
    }
}

/// ObjectType definitions may use the original field map or the schema
/// designer's object with a `fields` array. Both describe the same columns.
fn columns(definition: &Value) -> CoreResult<Vec<(String, String)>> {
    let mut columns = Vec::new();
    if let Some(items) = definition.get("fields").and_then(Value::as_array) {
        if items.is_empty() || items.len() > 128 {
            return Err(invalid("Specify between 1 and 128 schema fields"));
        }
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("Each schema field needs a name"))?;
            let ty = field_type(item.get("type").unwrap_or(&Value::Null))
                .ok_or_else(|| invalid("Fields must be string, boolean or number"))?;
            if !identifier(name) {
                return Err(invalid("Invalid field name"));
            }
            if columns.iter().any(|(existing, _)| existing == name) {
                return Err(invalid("Field names must be unique"));
            }
            columns.push((name.to_owned(), ty.to_owned()));
        }
        return Ok(columns);
    }
    let fields = match definition.get("fields") {
        Some(Value::Object(map)) if !map.is_empty() => map,
        _ => definition
            .as_object()
            .filter(|o| !o.is_empty() && o.len() <= 128)
            .ok_or_else(|| invalid("Specify a JSON object of field names and field types"))?,
    };
    if fields.len() > 128 {
        return Err(invalid("Specify between 1 and 128 schema fields"));
    }
    for (field, ty) in fields {
        if !identifier(field) {
            return Err(invalid("Invalid field name"));
        }
        let ty =
            field_type(ty).ok_or_else(|| invalid("Fields must be string, boolean or number"))?;
        columns.push((field.clone(), ty.to_owned()));
    }
    Ok(columns)
}

fn model(name: &str, columns: &[(String, String)]) -> CoreResult<String> {
    let mut result = format!("export class {name} {{\n");
    for (field, ty) in columns {
        let value = match ty.as_str() {
            "string" => "\"\"",
            "number" => "0",
            "boolean" => "false",
            _ => return Err(invalid("Fields must be string, boolean or number")),
        };
        result.push_str(&format!("  {field}: {ty} = {value};\n"));
    }
    result.push_str("}\n");
    Ok(result)
}

fn schema_document(name: &str, definition: &Value) -> CoreResult<Value> {
    if definition.get("fields").and_then(Value::as_array).is_some() {
        let mut doc = definition
            .as_object()
            .cloned()
            .ok_or_else(|| invalid("Specify a JSON schema object"))?;
        doc.insert("name".into(), Value::String(name.into()));
        Ok(Value::Object(doc))
    } else {
        Ok(json!({ "name": name, "fields": definition }))
    }
}

fn plan(root: &Path, req: &Scaffold) -> CoreResult<Vec<(PathBuf, String)>> {
    let cloud = root.join("CloudProgram");
    let name = &req.name;
    if req.kind == Kind::Program {
        return Ok(vec![(
            cloud.join("cloudconfig.json"),
            json!({"version":1,"functions":"cloudfunctions","database":"clouddb"}).to_string(),
        )]);
    }
    if !identifier(name) {
        return Err(invalid("Use a valid cloud identifier"));
    }
    let fields = || serde_json::from_str::<Value>(&req.definition).map_err(invalid);
    let client = || -> CoreResult<PathBuf> {
        let project = crate::scanner::detect_project(root)?;
        let module = project
            .modules
            .iter()
            .find(|m| m.name == req.module)
            .ok_or_else(|| invalid("Select an entry module"))?;
        // The scanner uses workspace paths, while cloud inventory and writes
        // use native canonical paths (verbatim drive paths on Windows).
        let relative = module.root.strip_prefix(&project.root).map_err(invalid)?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid("Invalid client module"));
        }
        let directory = root.join(relative);
        if directory.canonicalize().map_err(invalid)? != directory {
            return Err(invalid("Invalid client module"));
        }
        Ok(directory.join("src/main/ets/cloud"))
    };
    let function = cloud.join("cloudfunctions").join(name);
    let db = cloud.join("clouddb");
    Ok(match req.kind {
        Kind::Function => {
            if function.try_exists().map_err(invalid)? {
                return Err(invalid("Cloud function already exists"));
            }
            vec![(function.join("index.js"), "exports.handler = async (event, context) => {\n  return { message: 'Hello', event };\n};\n".into()),
                (function.join("package.json"),json!({"name":name.to_ascii_lowercase(),"version":"1.0.0","private":true,"main":"index.js"}).to_string())]
        }
        Kind::InvokeInterface => {
            if !regular(&function.join("index.js")) {
                return Err(invalid("Create the cloud function first"));
            }
            vec![(
                client()?.join(format!("{name}.ets")),
                format!(
                    "export type CloudInvoker = (name: string, body: string) => Promise<string>;\n\nexport function {name}(invoke: CloudInvoker, body: string): Promise<string> {{\n  return invoke('{name}', body);\n}}\n"
                ),
            )]
        }
        Kind::ObjectType => {
            let definition = fields()?;
            let cols = columns(&definition)?;
            let model = model(name, &cols)?;
            let document = schema_document(name, &definition)?;
            vec![
                (
                    db.join("objecttypes").join(format!("{name}.json")),
                    document.to_string(),
                ),
                (db.join("models").join(format!("{name}.ts")), model.clone()),
                (client()?.join(format!("{name}.ets")), model),
            ]
        }
        Kind::DataEntry => {
            let schema = db.join("objecttypes").join(format!("{name}.json"));
            if !regular(&schema) || schema.metadata().map_err(invalid)?.len() > 65536 {
                return Err(invalid("Select an existing object type"));
            }
            let doc: Value =
                serde_json::from_slice(&fs::read(schema).map_err(invalid)?).map_err(invalid)?;
            let cols = columns(&doc).map_err(|_| invalid("Invalid object type"))?;
            let rows = fields()?;
            for row in rows
                .as_array()
                .filter(|a| !a.is_empty())
                .ok_or_else(|| invalid("Enter a JSON array of data entries"))?
            {
                if row.as_object().is_none_or(|o| o.len() != cols.len())
                    || !cols.iter().all(|(k, ty)| match ty.as_str() {
                        "number" => row[k].is_number(),
                        "boolean" => row[k].is_boolean(),
                        "string" => row[k].is_string(),
                        _ => false,
                    })
                {
                    return Err(invalid("Data entry does not match the object type"));
                }
            }
            vec![(
                db.join("data").join(format!("{name}.json")),
                rows.to_string(),
            )]
        }
        Kind::ArkDataUtd => {
            let def = fields()?;
            if !def.is_object() {
                return Err(invalid("Enter a JSON UTD definition"));
            }
            vec![(
                cloud.join("arkdata/utd").join(format!("{name}.json")),
                def.to_string(),
            )]
        }
        Kind::Program => unreachable!(),
    })
}

fn client_directory(root: &Path, module: &str) -> CoreResult<PathBuf> {
    let project = crate::scanner::detect_project(root)?;
    let module = project
        .modules
        .iter()
        .find(|m| m.name == module)
        .ok_or_else(|| invalid("Select an entry module"))?;
    let relative = module.root.strip_prefix(&project.root).map_err(invalid)?;
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(invalid("Invalid client module"));
    }
    let directory = root.join(relative);
    if directory.canonicalize().map_err(invalid)? != directory {
        return Err(invalid("Invalid client module"));
    }
    Ok(directory.join("src/main/ets/cloud"))
}

fn write_model(path: &Path, content: &str) -> CoreResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Missing model directory"))?;
    if !parent.try_exists().map_err(invalid)? {
        std::fs::create_dir_all(parent).map_err(invalid)?;
    }
    if parent.canonicalize().map_err(invalid)? != parent {
        return Err(invalid("Model path must not follow links"));
    }
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(invalid)?;
    file.write_all(content.as_bytes()).map_err(invalid)?;
    file.persist(path).map_err(|e| invalid(e.error))?;
    Ok(())
}

fn generate_models(root: &Path, module: &str) -> CoreResult<Vec<PathBuf>> {
    let root = root.canonicalize().map_err(invalid)?;
    let cloud = root.join("CloudProgram");
    let object_dir = cloud.join("clouddb/objecttypes");
    if !object_dir.try_exists().map_err(invalid)? {
        return Err(invalid("No Cloud DB object types found"));
    }
    if cloud.join("clouddb").canonicalize().map_err(invalid)? != cloud.join("clouddb") {
        return Err(invalid("Cloud DB path must not follow links"));
    }
    let client = client_directory(&root, module)?;
    let mut outputs = Vec::new();
    let mut pending = Vec::new();
    for path in entries(&object_dir)? {
        if !regular(&path) || path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| identifier(name))
            .ok_or_else(|| invalid("Invalid object type name"))?;
        if path.metadata().map_err(invalid)?.len() > 65536 {
            return Err(invalid("Object type definition is too large"));
        }
        let doc: Value =
            serde_json::from_slice(&std::fs::read(&path).map_err(invalid)?).map_err(invalid)?;
        let columns = columns(&doc)?;
        let model = model(name, &columns)?;
        let server = cloud.join("clouddb/models").join(format!("{name}.ts"));
        let client_file = client.join(format!("{name}.ets"));
        pending.push((server, model.clone()));
        pending.push((client_file, model));
    }
    if pending.is_empty() {
        return Err(invalid("No Cloud DB object types found"));
    }
    for (path, content) in pending {
        write_model(&path, &content)?;
        outputs.push(path);
    }
    Ok(outputs)
}

impl CloudProject for ProjectManager {
    fn inventory(&self, root: &Path) -> CoreResult<Inventory> {
        layout(root)
    }
    fn create(&self, root: &Path, request: &Scaffold) -> CoreResult<Vec<PathBuf>> {
        create(root, request)
    }
    fn generate_models(&self, root: &Path, module: &str) -> CoreResult<Vec<PathBuf>> {
        generate_models(root, module)
    }
}

pub(crate) fn starter(root: &Path, module: &str) -> CoreResult<()> {
    for kind in [Kind::Program, Kind::Function, Kind::InvokeInterface] {
        create(
            root,
            &Scaffold {
                kind,
                name: "hello".into(),
                module: module.into(),
                definition: String::new(),
            },
        )?;
    }
    Ok(())
}

fn create(root: &Path, request: &Scaffold) -> CoreResult<Vec<PathBuf>> {
    let root = root.canonicalize().map_err(invalid)?;
    if request.definition.len() > 256 * 1024 {
        return Err(invalid("Cloud definition too large"));
    }
    let files = plan(&root, request)?;
    let mut pending = Vec::new();
    for (path, text) in files {
        let parent = path.parent().ok_or_else(|| invalid("Missing parent"))?;
        let mut dir = root.clone();
        for name in parent.strip_prefix(&root).map_err(invalid)?.components() {
            if !matches!(name, std::path::Component::Normal(_)) {
                return Err(invalid("Invalid directory"));
            }
            dir.push(name);
            match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        && dir.symlink_metadata().is_ok_and(|m| m.is_dir()) => {}
                Err(e) => return Err(invalid(e)),
            }
        }
        if path.symlink_metadata().is_ok() {
            return Err(invalid(format!("Already exists: {}", path.display())));
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(invalid)?;
        temp.write_all(text.as_bytes()).map_err(invalid)?;
        pending.push((path, temp));
    }
    let mut published = Vec::new();
    for (path, temp) in pending {
        temp.persist_noclobber(&path).map_err(invalid)?;
        published.push(path);
    }
    Ok(published)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn workspace() -> (tempfile::TempDir, ProjectManager, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let service = ProjectManager::with_db_path(root.join("workspace.db"));
        fs::create_dir_all(root.join("entry/src/main")).unwrap();
        fs::write(
            root.join("build-profile.json5"),
            "{modules:[{ name:'entry',srcPath:'./entry' }]}",
        )
        .unwrap();
        fs::write(
            root.join("entry/src/main/module.json5"),
            "{module:{name:'entry',type:'entry'}}",
        )
        .unwrap();
        (temp, service, root)
    }
    fn scaffold(kind: Kind, name: &str, json: &str) -> Scaffold {
        Scaffold {
            kind,
            name: name.into(),
            module: "entry".into(),
            definition: json.into(),
        }
    }
    #[test]
    fn generates_models_data_and_invocation_without_overwriting() {
        let (_temp, project, root) = workspace();
        assert_eq!(project.inventory(&root).unwrap(), Inventory::default());
        for create in [
            scaffold(Kind::Program, "", ""),
            scaffold(Kind::Function, "hello", ""),
            scaffold(Kind::InvokeInterface, "hello", ""),
            scaffold(
                Kind::ObjectType,
                "Book",
                r#"{"id":"number","title":"string","out":"boolean"}"#,
            ),
            scaffold(
                Kind::DataEntry,
                "Book",
                r#"[{"id":1,"title":"Cloud","out":false}]"#,
            ),
            scaffold(
                Kind::ArkDataUtd,
                "Document",
                r#"{"description":"Documents"}"#,
            ),
        ] {
            let files = project.create(&root, &create).unwrap();
            assert!(files.iter().all(|p| p.is_file() && p.starts_with(&root)));
            assert!(project.create(&root, &create).is_err());
        }
        let client = root.join("entry/src/main/ets/cloud");
        assert!(
            fs::read_to_string(client.join("hello.ets"))
                .unwrap()
                .contains("invoke('hello'")
        );
        assert_eq!(
            fs::read(client.join("Book.ets")).unwrap(),
            fs::read(root.join("CloudProgram/clouddb/models/Book.ts")).unwrap()
        );
        let release = root.join("build/releases/2026/product");
        fs::create_dir_all(release.join("entry")).unwrap();
        fs::write(release.join("entry/sourceMaps.map"), "{}").unwrap();
        fs::write(release.join("signed.app"), "").unwrap();
        let files = project.inventory(&root).unwrap();
        assert_eq!(files.archives, [release.join("entry")]);
        assert_eq!(files.packages, [release.join("signed.app")]);
        assert_eq!(
            files.resources.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [
                Kind::Program,
                Kind::Function,
                Kind::ObjectType,
                Kind::DataEntry,
                Kind::ArkDataUtd
            ]
        );
    }
    #[test]
    fn rejects_malformed_resources_and_partial_models() {
        let (_temp, project, root) = workspace();
        let object = scaffold(Kind::ObjectType, "User", r#"{"id":"number"}"#);
        project.create(&root, &object).unwrap();
        for req in [
            scaffold(Kind::DataEntry, "User", r#"[{"id":"1"}]"#),
            scaffold(Kind::Function, "../bad", ""),
            scaffold(
                Kind::ObjectType,
                "Foo",
                r#"{"n":"string; export class Foo"}"#,
            ),
            scaffold(Kind::ObjectType, "Foo", r#"{"../bad":"string"}"#),
            scaffold(Kind::InvokeInterface, "missing", ""),
        ] {
            assert!(project.create(&root, &req).is_err())
        }
        fs::write(root.join("entry/src/main/ets/cloud/Keep.ets"), "existing").unwrap();
        assert!(
            project
                .create(
                    &root,
                    &scaffold(Kind::ObjectType, "Keep", r#"{"id":"number"}"#)
                )
                .is_err()
        );
        assert!(
            !root
                .join("CloudProgram/clouddb/objecttypes/Keep.json")
                .exists()
        );
        assert!(!root.join("CloudProgram/clouddb/models/Keep.ts").exists());
    }
    #[test]
    fn accepts_schema_designer_object_types_and_data_entries() {
        let (_temp, project, root) = workspace();
        let schema = r#"{"fields":[{"name":"id","type":"number","primaryKey":true,"notNull":true,"encrypted":false,"indexed":true},{"name":"title","type":"string","primaryKey":false,"notNull":false,"encrypted":true,"indexed":false}],"indexes":[{"name":"idx_title","fields":["title"],"unique":false}],"permissions":[{"role":"owner","read":true,"write":true,"create":true,"delete":true}]}"#;
        project
            .create(&root, &scaffold(Kind::ObjectType, "Book", schema))
            .unwrap();
        let stored: Value = serde_json::from_slice(
            &fs::read(root.join("CloudProgram/clouddb/objecttypes/Book.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(stored["name"], "Book");
        assert_eq!(stored["fields"][1]["encrypted"], true);
        assert_eq!(stored["indexes"][0]["name"], "idx_title");
        let model = fs::read_to_string(root.join("CloudProgram/clouddb/models/Book.ts")).unwrap();
        assert!(model.contains("title: string = \"\";"));
        project
            .create(
                &root,
                &scaffold(Kind::DataEntry, "Book", r#"[{"id":1,"title":"Cloud"}]"#),
            )
            .unwrap();
        let rows: Value = serde_json::from_slice(
            &fs::read(root.join("CloudProgram/clouddb/data/Book.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(rows[0]["title"], "Cloud");
    }

    #[test]
    fn regenerates_client_and_server_models_from_existing_object_types() {
        let (_temp, project, root) = workspace();
        project
            .create(
                &root,
                &scaffold(
                    Kind::ObjectType,
                    "Book",
                    r#"{"id":"number","title":"string"}"#,
                ),
            )
            .unwrap();
        fs::write(root.join("CloudProgram/clouddb/models/Book.ts"), "stale").unwrap();
        fs::write(root.join("entry/src/main/ets/cloud/Book.ets"), "stale").unwrap();
        let files = project.generate_models(&root, "entry").unwrap();
        assert_eq!(files.len(), 2);
        let server = fs::read_to_string(root.join("CloudProgram/clouddb/models/Book.ts")).unwrap();
        let client = fs::read_to_string(root.join("entry/src/main/ets/cloud/Book.ets")).unwrap();
        assert_eq!(server, client);
        assert!(server.contains("export class Book"));
        assert!(server.contains("title: string"));
        assert!(project.generate_models(&root, "missing").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_client_module() {
        let (_temp, project, root) = workspace();
        let outside = tempfile::tempdir().unwrap();
        fs::rename(root.join("entry"), outside.path().join("entry")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("entry"), root.join("entry")).unwrap();
        let request = scaffold(Kind::ObjectType, "Book", r#"{"id":"number"}"#);
        assert!(project.create(&root, &request).is_err());
        assert!(!outside.path().join("entry/src/main/ets/cloud").exists());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_linked_cloud_root() {
        let (_temp, project, root) = workspace();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("CloudProgram")).unwrap();
        assert!(
            project
                .create(&root, &scaffold(Kind::Function, "hello", ""))
                .is_err()
        );
        assert!(project.inventory(&root).is_err());
        assert!(!outside.path().join("cloudfunctions").exists());
    }
    #[test]
    fn archived_releases_bind_mapping_files_and_native_symbols() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let product = root.join("build/releases/batch/default");
        let module = product.join("entry");
        fs::create_dir_all(&module).unwrap();
        fs::write(module.join("sourceMaps.map"), "{}").unwrap();
        fs::write(module.join("nameCache.json"), "{}").unwrap();
        let symbols = product.join("symbols/entry");
        fs::create_dir_all(&symbols).unwrap();
        fs::write(symbols.join("libentry.so"), "debug").unwrap();
        fs::create_dir_all(product.join("empty")).unwrap();
        let releases = archived_releases(&root).unwrap();
        assert_eq!(releases.len(), 1);
        let release = &releases[0];
        assert_eq!(release.batch, "batch");
        assert_eq!(release.product, "default");
        assert_eq!(release.module, "entry");
        let map = module.join("sourceMaps.map");
        let cache = module.join("nameCache.json");
        let symbol_dir = product.join("symbols");
        assert_eq!(release.source_map.as_deref(), Some(map.as_path()));
        assert_eq!(release.name_cache.as_deref(), Some(cache.as_path()));
        assert_eq!(release.symbols.as_deref(), Some(symbol_dir.as_path()));
        assert_eq!(release_symbol_dir(&module), Some(symbol_dir.clone()));
        assert_eq!(release_symbol_dir(&product), Some(symbol_dir));
    }
}
