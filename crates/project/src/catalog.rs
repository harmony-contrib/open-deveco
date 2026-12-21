//! Opt-in declarative catalogs. Entries only select a built-in generator.
use std::{collections::HashSet, fs, io::Read, path::Path, time::Duration};

use open_deveco_core::{
    CoreError, CoreResult, ProjectDevice, ProjectTemplateKind, ProjectTemplateMeta,
};
use serde::Deserialize;

const MAX_SIZE: u64 = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    templates: Vec<Preset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    id: String,
    name: String,
    description: String,
    template: String,
    devices: Vec<String>,
    greeting: Option<String>,
}

fn read_catalog(reader: impl Read, task: &open_deveco_core::TaskContext) -> CoreResult<Catalog> {
    let mut bytes = Vec::new();
    let mut reader = reader.take(MAX_SIZE + 1);
    let mut chunk = [0; 8192];
    loop {
        task.check()?;
        let count = reader
            .read(&mut chunk)
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    task.check()?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(CoreError::InvalidInput(
            "Template catalog exceeds 1 MiB".into(),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| CoreError::InvalidInput(e.to_string()))
}

fn fetch(source: &str, task: &open_deveco_core::TaskContext) -> CoreResult<Catalog> {
    if source.starts_with("https://") {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(0)
            .build()
            .into();
        let mut response = agent
            .get(source)
            .header("Accept", "application/json")
            .call()
            .map_err(|e| CoreError::ProcessFailed(e.to_string()))?;
        if !response.status().is_success() {
            return Err(CoreError::ProcessFailed(format!(
                "HTTP {}",
                response.status()
            )));
        }
        return read_catalog(response.body_mut().as_reader(), task);
    }
    let mut path = Path::new(source).to_owned();
    if !path.is_absolute() {
        return Err(CoreError::InvalidInput(
            "Expected HTTPS or an absolute path".into(),
        ));
    }
    if path.is_dir() {
        path.push("templates.json");
    }
    if !path.is_file() {
        return Err(CoreError::InvalidInput("Missing template catalog".into()));
    }
    read_catalog(
        fs::File::open(path).map_err(|e| CoreError::ProcessFailed(e.to_string()))?,
        task,
    )
}

pub(super) fn load(source: &str) -> CoreResult<Vec<ProjectTemplateMeta>> {
    load_with_task(source, &Default::default())
}

pub(super) fn load_with_task(
    source: &str,
    task: &open_deveco_core::TaskContext,
) -> CoreResult<Vec<ProjectTemplateMeta>> {
    task.check()?;
    let source = source.trim();
    let catalog = fetch(source, task)?;
    let invalid = || CoreError::InvalidInput("Invalid project template preset".into());
    if !(1..=100).contains(&catalog.templates.len()) {
        return Err(invalid());
    }
    let mut ids = HashSet::new();
    catalog
        .templates
        .into_iter()
        .map(|preset| {
            task.check()?;
            let template = ProjectTemplateKind::ALL
                .into_iter()
                .find(|t| t.id() == preset.template)
                .ok_or_else(invalid)?;
            let mut devices = Vec::new();
            for name in preset.devices {
                let device = ProjectDevice::ALL
                    .into_iter()
                    .find(|d| d.id() == name)
                    .ok_or_else(invalid)?;
                if devices.contains(&device) {
                    return Err(invalid());
                }
                devices.push(device);
            }
            if devices.is_empty()
                || !(1..=64).contains(&preset.id.len())
                || !preset
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                || !ids.insert(preset.id.clone())
                || preset.name.trim().is_empty()
                || preset.name.len() > 128
                || preset.name.contains(char::is_control)
                || preset.description.len() > 1024
                || preset.description.trim().is_empty()
                || preset.greeting.as_ref().is_some_and(|text| {
                    template != ProjectTemplateKind::EmptyAbility || text.len() > 256
                })
            {
                return Err(invalid());
            }
            Ok(ProjectTemplateMeta {
                id: preset.id,
                name: preset.name,
                description: preset.description,
                template,
                devices,
                source: source.into(),
                greeting: preset.greeting,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_catalog_only_accepts_unique_declarative_presets() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("templates.json");
        let preset = serde_json::json!({"id":"watch","name":"Watch","description":"Wrist","devices":["wearable"],
            "template":"empty_ability","greeting":"Hello"});
        let source = root.path().to_str().unwrap();
        let write =
            |items| fs::write(&file, serde_json::json!({"templates":items}).to_string()).unwrap();
        write(vec![preset.clone()]);
        let cancelled = open_deveco_core::TaskContext::default();
        cancelled.cancel();
        assert!(matches!(load_with_task(source, &cancelled),
            Err(CoreError::ProcessFailed(reason)) if reason.contains("cancelled")));
        let item = load(source).unwrap().remove(0);
        assert_eq!(item.devices, [ProjectDevice::Wearable]);
        assert_eq!(item.greeting.as_deref(), Some("Hello"));
        write(vec![preset.clone(), preset.clone()]);
        assert!(load(source).is_err());
        for (field, value) in [
            ("devices", serde_json::json!(["bad"])),
            ("template", "shell".into()),
            ("command", "run".into()),
        ] {
            let mut invalid = preset.clone();
            invalid[field] = value;
            write(vec![invalid]);
            assert!(load(source).is_err());
        }
        fs::write(&file, vec![b' '; MAX_SIZE as usize + 1]).unwrap();
        assert!(load(source).is_err());
        assert!(load("http://example.org/catalog").is_err());
    }
}
