//! A settings archive contains one bounded, typed JSON document. No archive
//! path is extracted, and plugin packages and host tool paths are never read.
use open_deveco_core::{CoreError, CoreResult, PortableIdeSettings};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const DOCUMENT: &str = "open-deveco/settings.json";
const LIMIT: u64 = 128 * 1024;

fn invalid(reason: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("Invalid IDE settings: {reason}"))
}

fn validate(settings: &PortableIdeSettings) -> CoreResult<()> {
    if settings.version != 1
        || (settings.editor.is_none()
            && settings.appearance.is_none()
            && settings.workspace.is_none())
    {
        return Err(invalid("unknown format or empty selection"));
    }
    let font = |name: &str| {
        name.len() <= 256 && !name.contains(['/', '\\']) && !name.chars().any(char::is_control)
    };
    if settings.appearance.as_ref().is_some_and(|p| {
        !(80..=200).contains(&p.zoom_percent)
            || !(8..=72).contains(&p.font_size)
            || !font(&p.font_family)
    }) {
        return Err(invalid("unsupported interface dimensions or font"));
    }
    if settings.editor.as_ref().is_some_and(|p| {
        !(6..=96).contains(&p.font_size)
            || !(80..=300).contains(&p.line_height_percent)
            || !(100..=900).contains(&p.font_weight)
            || !(100..=900).contains(&p.bold_font_weight)
            || !(1..=16).contains(&p.tab_width)
            || p.editor_options
                .as_ref()
                .is_some_and(|options| !options.valid())
            || !font(&p.font)
            || !font(&p.fallback_font)
    }) {
        return Err(invalid("unsupported editor dimensions or font"));
    }
    Ok(())
}

fn zip_file(path: &Path) -> CoreResult<bool> {
    match path.extension().and_then(|s| s.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("zip") => Ok(true),
        Some(ext) if ext.eq_ignore_ascii_case("json") => Ok(false),
        _ => Err(invalid("expected .json or .zip")),
    }
}

pub(super) fn read(path: &Path) -> CoreResult<PortableIdeSettings> {
    let meta = fs::symlink_metadata(path).map_err(invalid)?;
    if !meta.is_file() || meta.len() > LIMIT * 2 {
        return Err(invalid("not a regular settings document or too large"));
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(invalid)?
        .take(LIMIT * 2 + 1)
        .read_to_end(&mut data)
        .map_err(invalid)?;
    if data.len() as u64 > LIMIT * 2 {
        return Err(invalid("archive too large"));
    }
    if zip_file(path)? {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(invalid)?;
        if zip.len() != 1 {
            return Err(invalid("unexpected archive entries"));
        }
        let file = zip.by_index(0).map_err(invalid)?;
        if file.name() != DOCUMENT || !file.is_file() || file.is_symlink() || file.size() > LIMIT {
            return Err(invalid("unsupported settings entry"));
        }
        data = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(invalid)?;
    }
    if data.len() as u64 > LIMIT {
        return Err(invalid("document too large"));
    }
    let settings: PortableIdeSettings = serde_json::from_slice(&data).map_err(invalid)?;
    // Local preference deserialization deliberately accepts absent options.
    // An imported document must never turn a partial page into a silent reset.
    if let Some(options) = settings
        .editor
        .as_ref()
        .and_then(|editor| editor.editor_options.as_ref())
    {
        let original: serde_json::Value = serde_json::from_slice(&data).map_err(invalid)?;
        if original["editor"]["editor_options"] != serde_json::to_value(options).map_err(invalid)? {
            return Err(invalid("incomplete or unknown editor options"));
        }
    }
    validate(&settings)?;
    Ok(settings)
}

pub(super) fn write(path: &Path, settings: &PortableIdeSettings) -> CoreResult<()> {
    validate(settings)?;
    let archive = zip_file(path)?;
    let data = serde_json::to_vec_pretty(settings).map_err(invalid)?;
    if data.len() as u64 > LIMIT {
        return Err(invalid("document too large"));
    }
    let mut output =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| invalid("destination"))?)
            .map_err(invalid)?;
    if archive {
        let mut zip = zip::ZipWriter::new(output.as_file_mut());
        zip.start_file(
            DOCUMENT,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .map_err(invalid)?;
        zip.write_all(&data).map_err(invalid)?;
        zip.finish().map_err(invalid)?;
    } else {
        output.write_all(&data).map_err(invalid)?;
    }
    output.flush().map_err(invalid)?;
    // A stale save dialog or a symlink must not overwrite an unrelated file.
    output
        .persist_noclobber(path)
        .map_err(|e| CoreError::ProcessFailed(e.error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::IdePreferences;

    #[test]
    fn only_explicit_portable_groups_round_trip_and_no_file_is_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let original = IdePreferences {
            editor_font: "Mono".into(),
            fallback_font: "PingFang SC".into(),
            inspection_profiles: [(
                "/private/project".into(),
                open_deveco_core::model::InspectionProfiles {
                    active: open_deveco_core::model::InspectionProfile::Named("Locked".into()),
                    project_disable_new: true,
                    ..Default::default()
                },
            )]
            .into(),
            ide_inspection_profiles: open_deveco_core::model::IdeInspectionProfiles {
                named: [("Shared".into(), Default::default())].into(),
                ..Default::default()
            },
            new_project_inspection_profiles: open_deveco_core::model::InspectionProfiles {
                active: open_deveco_core::model::InspectionProfile::Named("Template".into()),
                ..Default::default()
            },
            new_project_inspection_scopes: vec![open_deveco_core::model::InspectionScope {
                name: "TemplateScope".into(),
                patterns: vec!["src/**".into()],
            }],
            git: "/private/git".into(),
            http_proxy: "http://secret@example.com".into(),
            terminal_env: [("TOKEN".into(), "secret".into())].into(),
            terminal_shell: "/private/shell".into(),
            agc_cli: "/private/agc".into(),
            ..Default::default()
        };
        let mut settings = PortableIdeSettings::from(&original);
        settings.workspace = None;
        settings.appearance = None;
        for filename in ["prefs.json", "prefs.zip"] {
            let path = dir.path().join(filename);
            write(&path, &settings).unwrap();
            let data = fs::read(&path).unwrap();
            if filename.ends_with("json") {
                let raw = std::str::from_utf8(&data).unwrap();
                for key in [
                    "private",
                    "secret",
                    "agc_cli",
                    "inspection_profiles",
                    "ide_inspection_profiles",
                    "new_project_inspection",
                    "Template",
                    "Shared",
                    "project_disable_new",
                    "named_disable_new",
                    "disable_new",
                    "terminal",
                    "workspace",
                    "appearance",
                ] {
                    assert!(!raw.contains(key));
                }
            }
            let transfer = read(&path).unwrap();
            assert_eq!(transfer, settings);
            let mut local = IdePreferences {
                git: "/local/git".into(),
                inspection_profiles: [("/local/project".into(), Default::default())].into(),
                ide_inspection_profiles: open_deveco_core::model::IdeInspectionProfiles {
                    named: [("Local".into(), Default::default())].into(),
                    ..Default::default()
                },
                new_project_inspection_profiles: open_deveco_core::model::InspectionProfiles {
                    active: open_deveco_core::model::InspectionProfile::Named("Local".into()),
                    ..Default::default()
                },
                new_project_inspection_scopes: vec![open_deveco_core::model::InspectionScope {
                    name: "LocalScope".into(),
                    patterns: vec!["tests/**".into()],
                }],
                ..Default::default()
            };
            transfer.apply_to(&mut local);
            assert_eq!(local.editor_font, "Mono");
            assert_eq!(local.fallback_font, "PingFang SC");
            assert_eq!(local.git, "/local/git");
            assert!(
                local
                    .inspection_profiles
                    .contains_key(Path::new("/local/project"))
            );
            assert!(local.ide_inspection_profiles.named.contains_key("Local"));
            assert_eq!(
                local.new_project_inspection_profiles.active,
                open_deveco_core::model::InspectionProfile::Named("Local".into())
            );
            assert_eq!(local.new_project_inspection_scopes.len(), 1);
            PortableIdeSettings::from(&IdePreferences::default()).apply_to(&mut local);
            assert!(
                local
                    .inspection_profiles
                    .contains_key(Path::new("/local/project"))
            );
            assert!(local.ide_inspection_profiles.named.contains_key("Local"));
            assert_eq!(
                local.new_project_inspection_profiles.active,
                open_deveco_core::model::InspectionProfile::Named("Local".into())
            );
            assert_eq!(local.new_project_inspection_scopes[0].name, "LocalScope");
            assert!(local.terminal_env.is_empty());
            assert!(
                write(
                    &path,
                    &PortableIdeSettings::from(&IdePreferences::default())
                )
                .is_err()
            );
            assert_eq!(fs::read(path).unwrap(), data);
        }
    }

    #[test]
    fn editor_options_round_trip_and_legacy_settings_keep_local_overrides() {
        use open_deveco_core::model::{LanguageStyle, TabsLayout};
        let dir = tempfile::tempdir().unwrap();
        let mut source = IdePreferences::default();
        source.editor_options.auto_import.arkts = true;
        source.editor_options.editor_tabs.layout = TabsLayout::MultipleRows;
        source.editor_options.code_style.typescript = Some(LanguageStyle {
            tab_width: 7,
            indent_width: 3,
            ..Default::default()
        });
        let mut settings = PortableIdeSettings::from(&source);
        let path = dir.path().join("prefs.json");
        write(&path, &settings).unwrap();
        let mut local = IdePreferences::default();
        read(&path).unwrap().apply_to(&mut local);
        assert_eq!(local.editor_options, source.editor_options);
        settings.editor.as_mut().unwrap().editor_options = None;
        settings.apply_to(&mut local);
        assert_eq!(local.editor_options, source.editor_options);
        source.editor_options.editor_tabs.limit = 0;
        assert!(validate(&PortableIdeSettings::from(&source)).is_err());
        source.editor_options.editor_tabs.limit = 30;
        source
            .editor_options
            .code_style
            .typescript
            .as_mut()
            .unwrap()
            .line_width = 0;
        assert!(validate(&PortableIdeSettings::from(&source)).is_err());
        source
            .editor_options
            .code_style
            .typescript
            .as_mut()
            .unwrap()
            .line_width = 100;
        source
            .editor_options
            .code_style
            .typescript
            .as_mut()
            .unwrap()
            .indent_width = 0;
        assert!(validate(&PortableIdeSettings::from(&source)).is_err());
    }

    #[test]
    fn unsafe_fallback_fonts_are_rejected_by_portable_validation() {
        let mut source = IdePreferences::default();
        for invalid in ["/private/font", "bad\\font", "line\nbreak"] {
            source.fallback_font = invalid.into();
            assert!(
                validate(&PortableIdeSettings::from(&source)).is_err(),
                "{invalid}"
            );
        }
        source.fallback_font = "PingFang SC".into();
        assert!(validate(&PortableIdeSettings::from(&source)).is_ok());
    }

    #[test]
    fn malformed_or_unsafe_imports_never_apply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        for data in [
            r#"{"version":1,"git":"/bin/example","appearance":{}}"#,
            r#"{"version":1,"appearance":{"font_family":"/private/font","font_size":14,"zoom_percent":100,"red_green":false}}"#,
            r#"{"version":1,"appearance":{"font_family":"","font_size":14,"zoom_percent":0,"red_green":false}}"#,
            r#"{"version":1,"appearance":{"font_family":"","font_size":14,"zoom_percent":100,"red_green":false,"git":"/bin/example"}}"#,
            r#"{"version":2,"appearance":{}}"#,
            r#"{"version":1}"#,
        ] {
            fs::write(&path, data).unwrap();
            assert!(read(&path).is_err());
        }
        let path = dir.path().join("prefs.zip");
        for (name, size) in [("../other", 32), (DOCUMENT, LIMIT as usize + 1)] {
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&vec![b' '; size]).unwrap();
            zip.finish().unwrap();
            assert!(read(&path).is_err());
        }
    }
}

#[cfg(test)]
mod compatibility {
    use super::*;
    use open_deveco_core::IdePreferences;

    #[test]
    fn incomplete_editor_pages_and_unrecognized_fields_cannot_be_applied() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("partial.json");
        let full =
            serde_json::to_value(PortableIdeSettings::from(&IdePreferences::default())).unwrap();
        for bad in [
            serde_json::json!({}),
            serde_json::json!({"archive_path":"/outside"}),
        ] {
            let mut data = full.clone();
            data["editor"]["editor_options"]["editor_tabs"] = bad;
            fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
            assert!(read(&file).is_err());
        }
        let mut data = full;
        data["editor"]["editor_options"]["general"]["unknown"] = true.into();
        fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(read(&file).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn linked_settings_are_never_followed_or_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("settings.json");
        let alias = folder.path().join("alias.json");
        let settings = PortableIdeSettings::from(&IdePreferences::default());
        write(&file, &settings).unwrap();
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        assert!(read(&alias).is_err());
        assert!(write(&alias, &settings).is_err());
        assert!(alias.is_symlink());
        assert_eq!(read(&file).unwrap(), settings);
    }
}
