//! Samples are repository-relative projects. Neither the cached index nor a caller can
//! substitute a clone URL, a revision or git options.
use crate::{db::ProjectDb, git};
use open_deveco_core::{CoreError, CoreResult, SampleProject as Sample};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const APPS: &str = "openharmony/applications_app_samples";
const CJ: &str = "openharmony/arkcompiler_cangjie_ark_interop";
const RUST: &str = "harmony-contrib/openharmony-ability";
const CACHE: &str = "welcome.samples.v1";
const LIMIT: u64 = 1024 * 1024;
const BUILTIN: &[&str] = &[
    "code/UI/CitySearch",
    "code/UI/CalendarViewSwitch",
    "code/UI/PullToRefresh",
    "code/BasicFeature/Media/AVRecorder",
    "code/SuperFeature/DistributedAppDev/ArkTSDistributedCalc",
    "code/SystemFeature/Widget/FormExtAbility",
    "code/SuperFeature/Widget/ArkTSCard/Calculator",
    "code/BasicFeature/Native/ArkTSXComponent",
    "code/BasicFeature/Native/NdkDrawing",
];
fn invalid(msg: impl ToString) -> CoreError {
    CoreError::InvalidInput(msg.to_string())
}
fn failed(msg: impl ToString) -> CoreError {
    CoreError::ProcessFailed(msg.to_string())
}

fn entry(repository: &str, path: &str) -> Option<Sample> {
    if path.len() > 240
        || path.split('/').any(|p| {
            p.is_empty()
                || p.starts_with(['.', '-'])
                || p.ends_with('.')
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
    {
        return None;
    }
    let category = match repository {
        RUST if path == "demo" => "rust",
        CJ if path == "test/CJInteropsTest" => "cangjie",
        APPS if path.starts_with("code/") => {
            if path.starts_with("code/UI/") {
                "ui"
            } else if path.contains("/Media/") {
                "media"
            } else if path.contains("/DistributedAppDev/") {
                "distributed"
            } else if path.contains("/Widget/") || path.contains("/AtomicService/") {
                "atomic"
            } else if path.contains("/Native/") {
                "native"
            } else {
                "other"
            }
        }
        _ => return None,
    };
    let leaf = path.rsplit('/').next()?;
    let name = match repository {
        RUST => "OpenHarmony Ability",
        _ => leaf,
    };
    let mut tags = vec![];
    if let Some(tag) = path
        .split('/')
        .rev()
        .nth(1)
        .filter(|t| *t != "test" && *t != "code")
    {
        tags.push(tag.into())
    }
    if let Some(language) = match category {
        "rust" => Some("Rust"),
        "cangjie" => Some("Cangjie"),
        "native" => Some("C++"),
        _ if path.starts_with("code/UI/") || path.contains("ArkTS") => Some("ArkTS"),
        _ => None,
    } {
        tags.push(language.into());
    }
    Some(Sample {
        name: name.into(),
        repository: repository.into(),
        category: category.into(),
        path: path.into(),
        tags,
    })
}

fn checked(sample: &Sample) -> CoreResult<Sample> {
    entry(&sample.repository, &sample.path).ok_or_else(|| failed("Unknown sample source"))
}

fn download(repository: &str, path: &str) -> CoreResult<Option<String>> {
    let branch = if repository == RUST { "main" } else { "master" };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(format!(
            "https://raw.githubusercontent.com/{repository}/{branch}/{path}"
        ))
        .call()
        .map_err(failed)?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(failed(format!(
            "Sample request returned HTTP {}",
            response.status()
        )));
    }
    let mut text = String::new();
    response
        .body_mut()
        .as_reader()
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(failed)?;
    if text.len() as u64 > LIMIT {
        return Err(invalid("Sample document exceeds 1 MiB"));
    }
    Ok(Some(text))
}

fn parse(index: &str) -> BTreeMap<String, Sample> {
    let mut entries = BTreeMap::new();
    for link in index.split("href=\"").skip(1) {
        let Some((path, rest)) = link.split_once('"') else {
            continue;
        };
        let path = path.trim_start_matches("./").trim_end_matches('/');
        if path.ends_with(".md") || path.matches('/').count() < 2 {
            continue;
        }
        if let Some(mut sample) = entry(APPS, path) {
            if let Some(label) = rest
                .split_once('>')
                .and_then(|(_, s)| s.split_once('<'))
                .map(|(label, _)| label.trim())
                .filter(|s| !s.is_empty() && s.len() < 150 && !s.contains(char::is_control))
            {
                sample.tags.push(label.into());
            }
            entries.insert(path.to_owned(), sample);
        }
    }
    entries
}

pub(super) fn catalog(db: &ProjectDb, refresh: bool) -> CoreResult<Vec<Sample>> {
    let mut all = if refresh {
        let raw = download(APPS, "README_zh.md")?
            .ok_or_else(|| failed("Missing OpenHarmony sample index"))?;
        let entries = parse(&raw);
        if entries.is_empty() {
            return Err(invalid("Empty OpenHarmony sample index"));
        }
        db.save_setting_pub(CACHE, Some(&raw))?;
        entries
    } else {
        db.load_setting_pub(CACHE)?
            .as_deref()
            .map(parse)
            .unwrap_or_default()
    };
    let mut result = Vec::new();
    for path in BUILTIN {
        if let Some(sample) = all.remove(*path).or_else(|| entry(APPS, path)) {
            result.push(sample)
        }
    }
    result.push(entry(CJ, "test/CJInteropsTest").unwrap());
    result.push(entry(RUST, "demo").unwrap());
    result.extend(all.into_values());
    Ok(result)
}

pub(super) fn readme(sample: &Sample) -> CoreResult<String> {
    let sample = checked(sample)?;
    for path in [
        format!("{}/README.md", sample.path),
        format!("{}/README_zh.md", sample.path),
        String::from("README.md"),
    ] {
        if let Some(text) = download(&sample.repository, &path)? {
            return Ok(text);
        }
    }
    Err(failed("README.md unavailable"))
}

pub(super) fn import(sample: &Sample, parent: &Path, cancel: &AtomicBool) -> CoreResult<PathBuf> {
    import_with(sample, parent, cancel, git::clone_sample)
}

fn import_with(
    sample: &Sample,
    parent: &Path,
    cancel: &AtomicBool,
    clone: impl FnOnce(&str, &str, &Path, &AtomicBool) -> CoreResult<()>,
) -> CoreResult<PathBuf> {
    let sample = checked(sample)?;
    if !parent.is_absolute() || !parent.is_dir() {
        return Err(invalid(parent.display()));
    }
    let parent = parent.canonicalize().map_err(failed)?;
    let name = if sample.repository == RUST {
        "OpenHarmonyAbility"
    } else {
        &sample.name
    };
    let target = parent.join(name);
    if target.try_exists().map_err(failed)? {
        return Err(invalid(format!("{} already exists", target.display())));
    }
    let staging = tempfile::tempdir_in(&parent).map_err(failed)?;
    let repo = staging.path().join("checkout");
    let relative = if sample.repository == RUST {
        ""
    } else {
        sample.path.as_str()
    };
    clone(&sample.repository, relative, &repo, cancel)?;
    let repo_root = repo.canonicalize().map_err(failed)?;
    let project = repo.join(&sample.path);
    for file in ["build-profile.json5", "AppScope/app.json5"] {
        let path = project.join(file);
        if !path.is_file() || !path.canonicalize().map_err(failed)?.starts_with(&repo_root) {
            return Err(failed(format!("Missing sample manifest: {file}")));
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err(failed("Import cancelled"));
    }
    // Reserve the destination exclusively. Only rename into this newly created directory.
    fs::create_dir(&target).map_err(failed)?;
    let checkout = target.join("source");
    if let Err(e) = fs::rename(&repo, &checkout) {
        if let Err(cleanup) = fs::remove_dir(&target) {
            log::warn!("Failed to remove sample directory: {cleanup}");
        }
        return Err(failed(e));
    }
    Ok(checkout.join(sample.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_links_cannot_change_source_or_leave_repository() {
        let root = tempfile::tempdir().unwrap();
        let db = ProjectDb::new(root.path().join("samples.db"));
        let raw = r#"<a href="code/UI/CitySearch">City</a><a href="code/BasicFeature/Media/Player">Player</a><a href="code/../private">bad</a><a href="https://example.org/sample">bad</a>"#;
        db.save_setting_pub(CACHE, Some(raw)).unwrap();
        let rows = catalog(&db, false).unwrap();
        assert_eq!(rows.len(), BUILTIN.len() + 3);
        assert!(rows[0].tags.iter().any(|s| s == "City"));
        assert_eq!(rows.last().unwrap().category, "media");
        assert!(checked(&rows[0]).is_ok());
        let mut attack = rows[0].clone();
        attack.repository = "example.org".into();
        assert!(checked(&attack).is_err());
        for path in [
            "code/UI/../x",
            "-u",
            "code/UI/.git",
            "code/UI/a\\b",
            "code/UI/x?x",
            "code//x",
        ] {
            assert!(entry(APPS, path).is_none())
        }
    }
    #[test]
    fn import_respects_existing_directory_and_preflight_cancellation() {
        let root = tempfile::tempdir().unwrap();
        let row = entry(APPS, BUILTIN[0]).unwrap();
        let target = root.path().join(&row.name);
        fs::create_dir(&target).unwrap();
        assert!(import(&row, root.path(), &AtomicBool::new(false)).is_err());
        fs::remove_dir(&target).unwrap();
        assert!(import(&row, root.path(), &AtomicBool::new(true)).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn import_with_distinguishes_missing_manifest_from_invalid_parent_and_collision_without_leftovers()
     {
        let root = tempfile::tempdir().unwrap();
        let row = entry(APPS, BUILTIN[0]).unwrap();
        let cancel = AtomicBool::new(false);

        // Invalid parent folder (relative and non-existent) returns InvalidInput without cloning.
        let mut cloned = false;
        let rel_err = import_with(&row, Path::new("relative/parent"), &cancel, |_, _, _, _| {
            cloned = true;
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(rel_err, CoreError::InvalidInput(_)));
        assert!(!cloned);

        let missing_parent = root.path().join("does-not-exist");
        let missing_parent_err =
            import_with(&row, &missing_parent, &cancel, |_, _, _, _| Ok(())).unwrap_err();
        assert!(matches!(missing_parent_err, CoreError::InvalidInput(_)));
        assert!(!missing_parent.exists());

        // Existing target directory returns InvalidInput and leaves collision untouched.
        let collide_parent = root.path().join("collide");
        let collide_target = collide_parent.join(&row.name);
        fs::create_dir_all(&collide_target).unwrap();
        let marker = collide_target.join("keep.txt");
        fs::write(&marker, "keep").unwrap();
        let collide_err = import_with(&row, &collide_parent, &cancel, |_, _, _, _| {
            panic!("collision must fail before cloning")
        })
        .unwrap_err();
        assert!(matches!(collide_err, CoreError::InvalidInput(_)));
        assert!(marker.is_file());
        assert_eq!(fs::read_dir(&collide_parent).unwrap().count(), 1);

        // Missing AppScope/app.json5 returns ProcessFailed and leaves zero files in parent.
        let valid_parent = root.path().join("valid-missing-app-json");
        fs::create_dir_all(&valid_parent).unwrap();
        let err = import_with(&row, &valid_parent, &cancel, |_, rel, repo, _| {
            let dir = repo.join(rel);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("build-profile.json5"), "{}").unwrap();
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(
            err,
            CoreError::ProcessFailed(ref msg) if msg == "Missing sample manifest: AppScope/app.json5"
        ));
        assert_eq!(fs::read_dir(&valid_parent).unwrap().count(), 0);

        // Missing build-profile.json5 also fails with ProcessFailed and leaves zero files.
        let err = import_with(&row, &valid_parent, &cancel, |_, rel, repo, _| {
            let dir = repo.join(rel).join("AppScope");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("app.json5"), "{}").unwrap();
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(
            err,
            CoreError::ProcessFailed(ref msg) if msg == "Missing sample manifest: build-profile.json5"
        ));
        assert_eq!(fs::read_dir(&valid_parent).unwrap().count(), 0);

        // Complete fixture imports cleanly and removes staging directory.
        let imported = import_with(&row, &valid_parent, &cancel, |_, rel, repo, _| {
            let dir = repo.join(rel);
            fs::create_dir_all(dir.join("AppScope")).unwrap();
            fs::write(dir.join("build-profile.json5"), "{}").unwrap();
            fs::write(dir.join("AppScope/app.json5"), "{}").unwrap();
            Ok(())
        })
        .unwrap();
        assert!(imported.join("AppScope/app.json5").is_file());
        assert_eq!(fs::read_dir(&valid_parent).unwrap().count(), 1);
    }
}

#[cfg(test)]
mod persistence {
    use crate::ProjectManager;
    use open_deveco_core::{ProjectOpening, ProjectService, WelcomeSettings};
    #[test]
    fn welcome_choices_are_shared_by_two_project_services() {
        let dir = tempfile::tempdir().unwrap();
        let open = || ProjectManager::with_db_path(dir.path().join("welcome.db"));
        let mut settings = WelcomeSettings {
            opening: ProjectOpening::New,
            dark: Some(true),
            ..Default::default()
        };
        settings.pinned.insert("alpha".into());
        settings.groups.insert("beta".into(), "Studio".into());
        settings.group_names.insert("Unassigned".into());
        settings.collapsed.insert("Studio".into());
        open().save_welcome(&settings).unwrap();
        assert_eq!(open().load_welcome().unwrap(), settings);
    }
}
