//! Refactoring is its own entry point. A generic extension call must never
//! receive a workspace snapshot or choose the package of another language.
use crate::{
    api::{
        Catalog, Extension, Language, Request,
        refactor::{DOCUMENT_LIMIT, Input, POINT, Provider},
    },
    package::valid_id,
};

fn spec(ext: &Extension) -> Result<Provider, String> {
    serde_json::from_value(ext.config.clone())
        .map_err(|e| format!("Invalid refactoring provider: {e}"))
}

fn label(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
}

fn provides(language: &Language, id: &str) -> bool {
    language.id == id && language.providers.iter().any(|m| m == "refactor")
}

pub(super) fn validate(ext: &Extension, languages: &[Language]) -> Result<(), String> {
    let p = spec(ext)?;
    if ext.point != POINT
        || ext.version != 1
        || !ext.executable
        || !valid_id(&p.kind)
        || !valid_id(&p.language)
        || !languages.iter().any(|l| provides(l, &p.language))
    {
        return Err(
            "Refactoring requires an executable v1 provider, kind and matching language".into(),
        );
    }
    if !label(&p.title)
        || p.titles
            .iter()
            .any(|(locale, title)| !label(locale) || !label(title))
    {
        return Err("Invalid refactoring title or locale".into());
    }
    if !p.default.is_empty() && (!p.parameter || !label(&p.default)) {
        return Err("A refactoring default requires a parameter and a single nonblank line".into());
    }
    Ok(())
}

fn syntax_id(syntax: &str, language: &Language) -> bool {
    match syntax.strip_prefix("plugin:") {
        // A supplemental provider can target a different plugin language.
        Some(id) => valid_id(id) && (id == language.id || language.targets.iter().any(|s| s == id)),
        None => valid_id(syntax),
    }
}

fn check_input(p: &Provider, lang: &Language, text: &str, input: &Input) -> Result<(), String> {
    let selection = &input.selection;
    let splits_crlf = |i: usize| {
        i > 0
            && text.as_bytes().get(i - 1) == Some(&b'\r')
            && text.as_bytes().get(i) == Some(&b'\n')
    };
    if text.len() > DOCUMENT_LIMIT || !syntax_id(&input.syntax, lang) {
        return Err("Invalid refactoring syntax or document exceeds 512 KiB".into());
    }
    if text.get(selection.clone()).is_none()
        || p.selection && selection.is_empty()
        || splits_crlf(selection.start)
        || splits_crlf(selection.end)
    {
        return Err("Invalid refactoring selection".into());
    }
    if p.parameter {
        if !label(&input.parameter) {
            return Err(
                "Refactoring requires a nonblank single-line parameter up to 256 bytes".into(),
            );
        }
    } else if !input.parameter.is_empty() {
        return Err("This refactoring does not accept a parameter".into());
    }
    if input.documents.len() >= 64 {
        return Err("Refactoring exceeds 64 documents".into());
    }
    let mut bytes = text.len();
    for (i, doc) in input.documents.iter().enumerate() {
        if doc.uri != format!("open-deveco:document-{i}") || !syntax_id(&doc.syntax, lang) {
            return Err("Invalid refactoring document URI or syntax".into());
        }
        if doc.text.len() > DOCUMENT_LIMIT {
            return Err("Refactoring document exceeds 512 KiB".into());
        }
        bytes += doc.text.len();
        if bytes > 1024 * 1024 {
            return Err("Refactoring documents exceed 1 MiB".into());
        }
    }
    Ok(())
}

pub(super) fn authorize(catalog: &Catalog, request: &mut Request) -> Result<String, String> {
    let ext = catalog
        .contributions(POINT, 1)
        .find(|e| request.kind == "refactor" && e.executable && e.id == request.command)
        .ok_or("Unknown refactoring")?;
    let p = spec(ext)?;
    let lang = catalog
        .languages
        .iter()
        .find(|l| {
            l.plugin_id == ext.plugin_id && l.id == request.language && provides(l, &p.language)
        })
        .ok_or("Invalid refactoring language")?;
    let allowed = |permission| catalog.has_permission(&ext.plugin_id, permission);
    if !catalog.workspace_active
        || !allowed("syntax.write")
        || !allowed("editor.edit-document")
        || !allowed("editor.read-document")
        || !allowed("syntax.read")
    {
        return Err("Refactoring is not authorized in this workspace".into());
    }
    let input: Input = serde_json::from_value(request.data.take()).map_err(|e| e.to_string())?;
    if !input.documents.is_empty()
        && (!lang.workspace
            || !allowed("editor.read-workspace")
            || !allowed("editor.edit-workspace"))
    {
        return Err("Refactoring is not authorized for additional workspace documents".into());
    }
    check_input(&p, lang, &request.text, &input)?;
    request.target.clear();
    request.selection.clear();
    request.data = serde_json::to_value(input).map_err(|e| e.to_string())?;
    Ok(ext.plugin_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::PluginInfo;
    use serde_json::{Value, json};

    const DOCUMENT_GRANTS: [&str; 4] = [
        "syntax.read",
        "syntax.write",
        "editor.read-document",
        "editor.edit-document",
    ];
    const WORKSPACE_GRANTS: [&str; 2] = ["editor.read-workspace", "editor.edit-workspace"];

    fn fixture() -> (Catalog, Request) {
        let ext = Extension {
            plugin_id: "sample".into(),
            id: "sample.extract".into(),
            point: POINT.into(),
            version: 1,
            executable: true,
            config: json!({"language":"demo.shared", "title":"Extract", "kind":"extract.variable",
                "titles":{"zh-CN":"提取"}, "parameter":true,"default":"value","selection":true}),
        };
        let language = Language {
            plugin_id: ext.plugin_id.clone(),
            id: "demo.shared".into(),
            providers: vec!["refactor".into()],
            targets: vec!["demo".into()],
            workspace: true,
            ..Default::default()
        };
        let request = Request {
            kind: "refactor".into(),
            command: ext.id.clone(),
            language: language.id.clone(),
            text: "文\r\nabc".into(),
            target: "private.demo".into(),
            selection: "forged".into(),
            data: json!({"syntax":"plugin:demo","selection":{"start":0,"end":3},"parameter":"result"}),
            ..Default::default()
        };
        let catalog = Catalog {
            workspace_active: true,
            plugins: vec![PluginInfo {
                id: ext.plugin_id.clone(),
                enabled: true,
                permissions: DOCUMENT_GRANTS
                    .into_iter()
                    .chain(WORKSPACE_GRANTS)
                    .map(String::from)
                    .collect(),
                ..Default::default()
            }],
            extensions: vec![ext],
            languages: vec![language],
            ..Default::default()
        };
        (catalog, request)
    }

    fn document(i: usize) -> Value {
        json!({"uri":format!("open-deveco:document-{i}"),"text":"other","syntax":"plugin:demo"})
    }

    #[test]
    fn manifest_requires_a_matching_executable_and_consistent_parameters() {
        let (catalog, _) = fixture();
        let languages = &catalog.languages;
        let ext = &catalog.extensions[0];
        validate(ext, languages).unwrap();
        for (key, value) in [
            ("title", json!(" ")),
            ("titles", json!({"en":"two\nlines"})),
            ("kind", json!("bad/type")),
            ("language", json!("other")),
            ("parameter", json!(false)),
            ("default", json!("   ")),
            ("default", json!("x".repeat(257))),
            ("unexpected", json!(true)),
        ] {
            let mut invalid = ext.clone();
            invalid.config[key] = value;
            assert!(validate(&invalid, languages).is_err(), "{key}");
        }
        let mut no_provider = languages.clone();
        no_provider[0].providers.clear();
        assert!(validate(ext, &no_provider).is_err());
        for bad in [
            Extension {
                executable: false,
                ..ext.clone()
            },
            Extension {
                version: 2,
                ..ext.clone()
            },
            Extension {
                point: "other.provider".into(),
                ..ext.clone()
            },
        ] {
            assert!(validate(&bad, languages).is_err());
        }
    }

    #[test]
    fn request_requires_all_document_grants_and_exact_provider_ownership() {
        let (catalog, mut req) = fixture();
        for grant in DOCUMENT_GRANTS {
            let mut c = catalog.clone();
            c.plugins[0].permissions.retain(|p| p != grant);
            assert!(authorize(&c, &mut req.clone()).is_err(), "{grant}");
        }
        let denied = |c: &Catalog| assert!(authorize(c, &mut req.clone()).is_err());
        let mut c = catalog.clone();
        c.workspace_active = false;
        denied(&c);
        c = catalog.clone();
        c.plugins[0].enabled = false;
        denied(&c);
        c = catalog.clone();
        c.languages[0].plugin_id = "other".into();
        denied(&c);
        c = catalog.clone();
        c.languages[0].providers.clear();
        denied(&c);
        c = catalog.clone();
        c.extensions[0].executable = false;
        denied(&c);
        assert!(
            authorize(
                &catalog,
                &mut Request {
                    kind: "extension".into(),
                    ..req.clone()
                }
            )
            .is_err()
        );
        assert!(
            authorize(
                &catalog,
                &mut Request {
                    language: "demo".into(),
                    ..req.clone()
                }
            )
            .is_err()
        );
        assert_eq!(authorize(&catalog, &mut req).unwrap(), "sample");
        assert!(req.target.is_empty() && req.selection.is_empty());
        assert_eq!(req.data["selection"], json!({"start":0,"end":3}));
    }

    #[test]
    fn rejects_invalid_byte_ranges_wrong_syntax_and_undeclared_parameters() {
        let (mut c, mut req) = fixture();
        for (start, end) in [(0, 1), (3, 0), (0, 9), (3, 3), (0, 4)] {
            let mut invalid = req.clone();
            invalid.data["selection"] = json!({"start":start,"end":end});
            assert!(authorize(&c, &mut invalid).is_err());
        }
        for (key, value) in [
            ("parameter", "  "),
            ("parameter", "a\nb"),
            ("syntax", "../path"),
            ("syntax", "plugin:other"),
            ("extra", "hidden"),
        ] {
            let mut invalid = req.clone();
            invalid.data[key] = json!(value);
            assert!(authorize(&c, &mut invalid).is_err(), "{key}");
        }
        let config = &mut c.extensions[0].config;
        config["parameter"] = false.into();
        config["selection"] = false.into();
        config["default"] = "".into();
        validate(&c.extensions[0], &c.languages).unwrap();
        req.data["selection"] = json!({"start":3,"end":3});
        for unexpected in ["  ", "　", "name"] {
            req.data["parameter"] = unexpected.into();
            assert!(authorize(&c, &mut req.clone()).is_err(), "{unexpected:?}");
        }
        req.data["parameter"] = "".into();
        authorize(&c, &mut req).unwrap();
    }

    #[test]
    fn workspace_documents_require_both_grants_opt_in_and_opaque_uris() {
        let (catalog, mut req) = fixture();
        req.data["documents"] = json!([document(0)]);
        authorize(&catalog, &mut req.clone()).unwrap();
        for grant in WORKSPACE_GRANTS {
            let mut c = catalog.clone();
            c.plugins[0].permissions.retain(|p| p != grant);
            assert!(authorize(&c, &mut req.clone()).is_err(), "{grant}");
        }
        let mut c = catalog.clone();
        c.languages[0].workspace = false;
        assert!(authorize(&c, &mut req.clone()).is_err());
        for docs in [
            json!([document(1)]),
            json!([document(0), document(0)]),
            json!([{"uri":"file:///private","text":"","syntax":"plugin:demo"}]),
            json!([{"uri":"open-deveco:document-0","text":"","syntax":"plugin:unknown"}]),
            json!((0..64).map(document).collect::<Vec<_>>()),
        ] {
            req.data["documents"] = docs;
            assert!(authorize(&catalog, &mut req.clone()).is_err());
        }
        req.data["documents"] = json!((0..63).map(document).collect::<Vec<_>>());
        authorize(&catalog, &mut req).unwrap();
    }

    #[test]
    fn bounds_apply_to_primary_secondary_and_total_bytes() {
        let (catalog, mut req) = fixture();
        req.text = "a".repeat(DOCUMENT_LIMIT + 1);
        assert!(authorize(&catalog, &mut req.clone()).is_err());
        req.text.pop();
        let mut doc = document(0);
        doc["text"] = json!("a".repeat(DOCUMENT_LIMIT));
        req.data["documents"] = json!([doc]);
        authorize(&catalog, &mut req.clone()).unwrap();
        req.data["documents"] = json!([doc, document(1)]);
        assert!(authorize(&catalog, &mut req.clone()).is_err());
        req.text = "abc".into();
        doc["text"] = json!("a".repeat(DOCUMENT_LIMIT + 1));
        req.data["documents"] = json!([doc]);
        assert!(authorize(&catalog, &mut req).is_err());
    }
}
