//! IDE-level preferences and explicit, bounded local palette exchange.
use crate::ProjectManager;
use open_deveco_core::{
    CoreError, CoreResult, ProjectService, ThemeDocument, ThemeMode, ThemeSettings, ThemeUpdate,
};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::SystemTime,
};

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
    if doc.name.chars().any(char::is_control)
        || doc.name.len() > 128
        || !matches!(doc.ansi.len(), 0 | 16 | 256)
        || doc.ansi.iter().any(|color| !hex(color))
        || (doc.ansi.is_empty() && palettes.iter().all(|colors| colors.is_empty()))
    {
        return Err(invalid(
            "Expected theme colors and a palette of 16 or 256 RGB entries",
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
}
