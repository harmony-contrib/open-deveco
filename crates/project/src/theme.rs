//! IDE-level preferences and explicit, bounded local palette exchange.
use crate::ProjectManager;
use open_deveco_core::{
    CoreError, CoreResult, ProjectService, THEME_BASE_JSON, THEME_SURFACE_ROLES, ThemeDocument,
    ThemeMode, ThemeSettings, ThemeUpdate,
};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::Path,
    sync::LazyLock,
    time::SystemTime,
};

static BASE_ROLES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let document: serde_json::Value =
        serde_json::from_str(THEME_BASE_JSON).expect("built-in theme palette");
    let vars = &document["cssVars"];
    ["light", "dark"]
        .into_iter()
        .flat_map(|mode| {
            vars[mode]
                .as_object()
                .into_iter()
                .flat_map(|colors| colors.keys().cloned())
        })
        .collect()
});

fn known_color_role(key: &str) -> bool {
    BASE_ROLES.contains(key)
        || key
            .strip_prefix("editor-")
            .or_else(|| key.strip_prefix("terminal-"))
            .is_some_and(|role| THEME_SURFACE_ROLES.contains(&role))
}

// Simple capture names understood by the editor scheme plus the capture
// families that TextMate/tree-sitter scopes start with.
const SYNTAX_SCOPES: &[&str] = &[
    "attribute",
    "attr",
    "title",
    "type",
    "builtin",
    "operator",
    "keyword",
    "comment",
    "string",
    "number",
    "invalid",
    "error",
    "ERROR",
    "class",
    "struct",
    "enum",
    "interface",
    "typeParameter",
    "macro",
    "decorator",
    "annotation",
    "enumMember",
    "event",
    "member",
    "variable",
    "modifier",
    "preproc",
    "directive",
    "conditional",
    "regex",
    "characterLiteral",
    "literal",
    "integer",
    "numeric",
    "character",
    "escape",
    "regexp",
    "parameter",
    "property",
    "field",
    "label",
    "key",
    "float",
    "boolean",
    "constant",
    "function",
    "method",
    "constructor",
    "module",
    "namespace",
    "tag",
    "storage",
    "repeat",
    "include",
    "exception",
    "entity",
    "support",
    "markup",
    "diff",
];

fn known_syntax_scope(scope: &str) -> bool {
    scope
        .trim_start_matches('@')
        .split('.')
        .any(|part| SYNTAX_SCOPES.contains(&part))
}

fn summary(names: &BTreeSet<&str>) -> String {
    let total = names.len();
    let listed = names.iter().take(8).copied().collect::<Vec<_>>().join(", ");
    if total > 8 {
        format!("{listed} (+{} more)", total - 8)
    } else {
        listed
    }
}

const KEY: &str = "ide.appearance";
const LIMIT: u64 = 256 * 1024;
fn invalid(error: impl ToString) -> CoreError {
    CoreError::InvalidInput(error.to_string())
}
impl ProjectManager {
    pub(super) fn appearance(&self) -> CoreResult<ThemeSettings> {
        if let Some(data) = self.db.load_setting_pub(KEY)? {
            return serde_json::from_str(&data).map_err(invalid);
        }
        Ok(ThemeSettings {
            mode: match self.load_welcome()?.dark {
                Some(true) => ThemeMode::Dark,
                Some(false) => ThemeMode::Light,
                None => ThemeMode::System,
            },
            ..Default::default()
        })
    }

    pub(super) fn save_appearance(&self, value: &ThemeSettings) -> CoreResult<()> {
        if let Some(path) = &value.custom {
            validate_path(path)?;
        }
        self.db
            .save_setting_pub(KEY, Some(&serde_json::to_string(value).map_err(invalid)?))
    }
}

fn validate_path(file: &Path) -> CoreResult<()> {
    if !file.is_absolute()
        || !file
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
    {
        return Err(invalid("Select a local JSON theme file"));
    }
    Ok(())
}
fn validate(doc: &ThemeDocument) -> CoreResult<()> {
    let palettes = [&doc.colors.light, &doc.colors.dark, &doc.syntax];
    let hex = |s: &str| {
        s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
    };
    if doc.name.chars().any(char::is_control) || doc.name.len() > 128 {
        return Err(invalid(
            "Theme name must be at most 128 characters without control characters",
        ));
    }
    if !matches!(doc.ansi.len(), 0 | 16 | 256) || doc.ansi.iter().any(|color| !hex(color)) {
        return Err(invalid(
            "Theme ANSI palette must contain 16 or 256 #RRGGBB entries",
        ));
    }
    for colors in palettes {
        if colors.len() > 512
            || colors.iter().any(|(k, v)| {
                k.is_empty()
                    || k.len() > 96
                    || !k
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'))
                    || !hex(v)
            })
        {
            return Err(invalid("Expected named theme colors in #RRGGBB notation"));
        }
    }
    let mut recognized = !doc.ansi.is_empty();
    let mut unknown = BTreeSet::new();
    for colors in [&doc.colors.light, &doc.colors.dark] {
        for key in colors.keys() {
            if known_color_role(key) {
                recognized = true;
            } else {
                unknown.insert(key.as_str());
            }
        }
    }
    let mut unknown_syntax = BTreeSet::new();
    for scope in doc.syntax.keys() {
        if known_syntax_scope(scope) {
            recognized = true;
        } else {
            unknown_syntax.insert(scope.as_str());
        }
    }
    if !recognized {
        let mut detail =
            String::from("Theme contains no recognized color roles, syntax rules, or ANSI colors");
        if !unknown.is_empty() {
            detail.push_str(&format!("; unknown color roles: {}", summary(&unknown)));
        }
        if !unknown_syntax.is_empty() {
            detail.push_str(&format!(
                "; unknown syntax scopes: {}",
                summary(&unknown_syntax)
            ));
        }
        if unknown.is_empty() && unknown_syntax.is_empty() {
            detail = "Theme must define at least one recognized color role, syntax rule, or ANSI palette"
                .to_owned();
        }
        return Err(invalid(detail));
    }
    Ok(())
}

pub(super) fn read(
    path: &Path,
    known: Option<(SystemTime, u64)>,
) -> CoreResult<Option<ThemeUpdate>> {
    validate_path(path)?;
    let info = fs::symlink_metadata(path).map_err(invalid)?;
    if !info.is_file() || info.len() > LIMIT {
        return Err(invalid("Theme must be a regular file up to 256 KiB"));
    }
    let revision = (info.modified().map_err(invalid)?, info.len());
    if known == Some(revision) {
        return Ok(None);
    }
    let mut source = String::new();
    fs::File::open(path)
        .map_err(invalid)?
        .take(LIMIT + 1)
        .read_to_string(&mut source)
        .map_err(invalid)?;
    if source.len() as u64 != info.len() {
        return Err(invalid("Theme changed while reading"));
    }
    let document: ThemeDocument = serde_json::from_str(&source).map_err(invalid)?;
    validate(&document)?;
    Ok(Some(ThemeUpdate { revision, document }))
}

pub(super) fn export(path: &Path, doc: &ThemeDocument) -> CoreResult<()> {
    validate_path(path)?;
    validate(doc)?;
    let bytes = serde_json::to_vec_pretty(doc).map_err(invalid)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("Theme exceeds 256 KiB"));
    }
    if path.is_symlink() {
        return Err(invalid("Choose a regular theme file"));
    }
    let dir = path
        .parent()
        .ok_or_else(|| invalid("Missing theme directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(invalid)?;
    temp.write_all(&bytes).map_err(invalid)?;
    temp.flush().map_err(invalid)?;
    temp.persist(path).map_err(invalid)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{ColorScheme, WelcomeSettings};
    #[test]
    fn migrate_light_and_dark_then_keep_the_new_global_choices() {
        let folder = tempfile::tempdir().unwrap();
        let open = || ProjectManager::with_db_path(folder.path().join("ide.sqlite"));
        assert_eq!(open().load_theme().unwrap().mode, ThemeMode::System);
        for (dark, expected) in [(true, ThemeMode::Dark), (false, ThemeMode::Light)] {
            open()
                .save_welcome(&WelcomeSettings {
                    dark: Some(dark),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(open().load_theme().unwrap().mode, expected);
        }
        let prefs = ThemeSettings {
            mode: ThemeMode::HighContrast,
            editor: ColorScheme::Dark,
            terminal: ColorScheme::Light,
            contrast_at_night: true,
            custom: Some(folder.path().join("Sea.json")),
            icon_theme: Some("demo.icons.dark".into()),
        };
        open().save_theme(&prefs).unwrap();
        assert_eq!(open().load_theme().unwrap(), prefs);
    }
    #[test]
    fn reload_changed_json_and_reject_incomplete_color_tables() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("editor.json");
        let mut doc = ThemeDocument {
            name: "Forest".into(),
            ansi: vec!["#007733".into(); 16],
            ..Default::default()
        };
        doc.syntax.insert("keyword".into(), "#110022".into());
        export(&path, &doc).unwrap();
        let update = read(&path, None).unwrap().unwrap();
        assert_eq!(update.document, doc);
        assert!(read(&path, Some(update.revision)).unwrap().is_none());
        doc.ansi.resize(256, "#aa4455".into());
        export(&path, &doc).unwrap();
        assert_eq!(
            read(&path, Some(update.revision))
                .unwrap()
                .unwrap()
                .document,
            doc
        );
        doc.ansi.pop();
        assert!(export(&path, &doc).is_err());
        assert!(read(Path::new("theme.json"), None).is_err());
        for data in [r##"{"syntax":{"string":"#123"}} "##, r#"{"ansi":[]}"#, "{"] {
            fs::write(&path, data).unwrap();
            assert!(read(&path, None).is_err());
        }
        fs::write(&path, vec![b' '; LIMIT as usize + 1]).unwrap();
        assert!(read(&path, None).is_err());
        #[cfg(unix)]
        {
            let link = folder.path().join("link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(read(&link, None).is_err());
            assert!(export(&link, &update.document).is_err());
        }
    }
    #[test]
    fn rejects_only_unknown_roles_but_accepts_mixed_partial_and_ansi_themes() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("theme.json");
        let read_source = |source: &str| {
            fs::write(&path, source).unwrap();
            read(&path, None)
        };

        let error = read_source(r##"{"name":"Typo","cssVars":{"light":{"backgroud":"#112233"}}}"##)
            .unwrap_err()
            .to_string();
        assert!(error.contains("backgroud"), "{error}");
        assert!(error.contains("unknown color roles"), "{error}");
        assert!(error.contains("recognized"), "{error}");

        let mixed = read_source(
            r##"{"name":"Mixed","cssVars":{"light":{"backgroud":"#112233","editor-background":"#AABBCC"},"dark":{"terminal-foreground":"#DDEEFF"}}}"##,
        )
        .unwrap()
        .unwrap()
        .document;
        assert_eq!(
            mixed
                .colors
                .light
                .get("editor-background")
                .map(String::as_str),
            Some("#AABBCC")
        );
        assert_eq!(
            mixed
                .colors
                .dark
                .get("terminal-foreground")
                .map(String::as_str),
            Some("#DDEEFF")
        );
        assert_eq!(
            mixed.colors.light.get("backgroud").map(String::as_str),
            Some("#112233")
        );

        let dark_only =
            read_source(r##"{"name":"Night","cssVars":{"dark":{"background":"#133A55"}}}"##)
                .unwrap()
                .unwrap()
                .document;
        assert_eq!(
            dark_only.colors.dark.get("background").map(String::as_str),
            Some("#133A55")
        );
        assert!(dark_only.colors.light.is_empty());

        let ansi_only = ThemeDocument {
            name: "Console".into(),
            ansi: vec!["#112233".into(); 16],
            ..Default::default()
        };
        let serialized = serde_json::to_string(&ansi_only).unwrap();
        assert_eq!(
            read_source(&serialized).unwrap().unwrap().document,
            ansi_only
        );
        let syntax_only = read_source(
            r##"{"name":"Syntax","syntax":{"keyword":"#223344","function.method":"#445566"}}"##,
        )
        .unwrap()
        .unwrap()
        .document;
        assert_eq!(
            syntax_only.syntax.get("keyword").map(String::as_str),
            Some("#223344")
        );
        assert_eq!(
            syntax_only
                .syntax
                .get("function.method")
                .map(String::as_str),
            Some("#445566")
        );
        let syntax_error = read_source(
            r##"{"name":"Syntax","cssVars":{"light":{"backgroud":"#112233"}},"syntax":{"bogus":"#223344"}}"##,
        )
        .unwrap_err()
        .to_string();
        assert!(syntax_error.contains("bogus"), "{syntax_error}");
        assert!(
            syntax_error.contains("unknown syntax scopes"),
            "{syntax_error}"
        );
        let mixed_unknown_ansi = read_source(
            r##"{"name":"Mixed","cssVars":{"light":{"backgroud":"#112233"}},"ansi":["#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233","#112233"]}"##,
        )
        .unwrap()
        .unwrap()
        .document;
        assert_eq!(mixed_unknown_ansi.ansi.len(), 16);

        assert!(read_source(r##"{"name":"Empty"}"##).is_err());
        assert!(
            read_source(r##"{"name":"Mixed","cssVars":{"light":{"background":"#112233","unknown-role":"#112233"}}}"##)
                .is_ok()
        );

        let mut unknown_only = ThemeDocument {
            name: "Typo".into(),
            ..Default::default()
        };
        unknown_only
            .colors
            .light
            .insert("backgroud".into(), "#112233".into());
        assert!(export(&path, &unknown_only).is_err());
    }
}
