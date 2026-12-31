//! Single inspection profile exchange. Files are bounded regular JSON
//! documents and writes replace the destination atomically.
use open_deveco_core::{CoreError, CoreResult, InspectionProfileDocument};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 256 * 1024;

fn invalid(error: impl ToString) -> CoreError {
    CoreError::InvalidInput(error.to_string())
}

fn validate_path(file: &Path) -> CoreResult<()> {
    if !file.is_absolute()
        || !file
            .extension()
            .is_some_and(|value| value.eq_ignore_ascii_case("json"))
    {
        return Err(invalid("Select an absolute .json inspection profile file"));
    }
    Ok(())
}

pub(super) fn read(path: &Path) -> CoreResult<InspectionProfileDocument> {
    validate_path(path)?;
    let info = fs::symlink_metadata(path).map_err(invalid)?;
    if !info.is_file() || info.len() > LIMIT {
        return Err(invalid(
            "Inspection profile must be a regular file up to 256 KiB",
        ));
    }
    let mut source = String::new();
    fs::File::open(path)
        .map_err(invalid)?
        .take(LIMIT + 1)
        .read_to_string(&mut source)
        .map_err(invalid)?;
    if source.len() as u64 != info.len() {
        return Err(invalid(
            "Inspection profile changed while reading or exceeds 256 KiB",
        ));
    }
    InspectionProfileDocument::parse_json(&source)
}

pub(super) fn write(path: &Path, document: &InspectionProfileDocument) -> CoreResult<()> {
    validate_path(path)?;
    let json = document.to_json()?;
    if json.len() as u64 > LIMIT {
        return Err(invalid("Inspection profile exceeds 256 KiB"));
    }
    if path.is_symlink() {
        return Err(invalid("Choose a regular inspection profile file"));
    }
    let dir = path
        .parent()
        .ok_or_else(|| invalid("Missing inspection profile directory"))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(invalid)?;
    temp.write_all(json.as_bytes()).map_err(invalid)?;
    temp.flush().map_err(invalid)?;
    temp.persist(path).map_err(invalid)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::model::{InspectionRuleOverride, LintRuleScope};

    fn document() -> InspectionProfileDocument {
        let mut overrides = open_deveco_core::model::InspectionOverrides::new();
        overrides.insert(
            "arkts-no-var".into(),
            InspectionRuleOverride {
                enabled: true,
                severity: open_deveco_core::DiagnosticSeverity::Error,
                scopes: vec![LintRuleScope {
                    files: vec!["tests/**".into()],
                    enabled: false,
                    severity: open_deveco_core::DiagnosticSeverity::Hint,
                }],
            },
        );
        InspectionProfileDocument::from_overrides("Mobile", true, &overrides)
    }

    #[test]
    fn profile_files_round_trip_with_bounded_atomic_io() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Mobile.json");
        let expected = document();
        write(&path, &expected).unwrap();
        assert_eq!(read(&path).unwrap(), expected);
        // A later export replaces the destination file chosen in the save dialog.
        let mut changed = expected.clone();
        changed.name = "Tablet".into();
        write(&path, &changed).unwrap();
        assert_eq!(read(&path).unwrap(), changed);

        assert!(read(Path::new("Mobile.json")).is_err());
        assert!(write(Path::new("Mobile.json"), &expected).is_err());
        let wrong_extension = folder.path().join("Mobile.txt");
        assert!(write(&wrong_extension, &expected).is_err());
        assert!(read(folder.path()).is_err());
        let missing = folder.path().join("missing.json");
        assert!(read(&missing).is_err());
    }

    #[test]
    fn profile_reads_reject_invalid_formats_oversize_and_symlinks() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("profile.json");
        for source in [
            "{",
            "{}",
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Mobile","rules":[]}"#,
        ] {
            fs::write(&path, source).unwrap();
            assert!(read(&path).is_err(), "should reject {source}");
        }
        fs::write(&path, vec![b' '; LIMIT as usize + 1]).unwrap();
        assert!(read(&path).is_err());

        fs::write(&path, document().to_json().unwrap()).unwrap();
        #[cfg(unix)]
        {
            let link = folder.path().join("link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(read(&link).is_err());
            assert!(write(&link, &document()).is_err());
        }

        let oversized = folder.path().join("oversized.json");
        let mut document = document();
        for index in 0..2000 {
            document.rules.insert(
                format!("rule-with-a-long-name-{index:04}"),
                open_deveco_core::model::InspectionProfileRule {
                    enabled: true,
                    severity: open_deveco_core::DiagnosticSeverity::Warning,
                    scopes: vec![LintRuleScope {
                        files: vec!["**/generated/**".into()],
                        enabled: true,
                        severity: open_deveco_core::DiagnosticSeverity::Warning,
                    }],
                },
            );
        }
        assert!(write(&oversized, &document).is_err());
    }
}
