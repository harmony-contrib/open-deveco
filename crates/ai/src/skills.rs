//! Read-only discovery of project and global assistant skill folders.
//!
//! A skill is a directory containing `SKILL.md` with YAML frontmatter
//! (`name`, `description`, and optionally `enabled`) and instruction text.
//! Scanning only reads bounded local files; it never starts a task, contacts a
//! provider or changes tool authorization.
use open_deveco_core::ai::{AssistantSkill, SkillAvailability, SkillSource};
use std::{fs, io::Read, path::Path};

const SKILL_FILE: &str = "SKILL.md";
const PROJECT_SKILL_DIR: &str = ".codegenie/skills";
const GLOBAL_SKILL_DIR: &str = "codegenie/skills";
const MAX_SKILLS: usize = 256;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_INSTRUCTIONS_CHARS: usize = 32768;

pub(super) fn catalog(
    project_root: Option<&Path>,
    config_dir: Option<&Path>,
) -> Vec<AssistantSkill> {
    let mut skills = Vec::new();
    if let Some(root) = project_root {
        scan(
            &root.join(PROJECT_SKILL_DIR),
            PROJECT_SKILL_DIR,
            SkillSource::Project,
            &mut skills,
        );
    }
    if let Some(config) = config_dir {
        scan(
            &config.join(GLOBAL_SKILL_DIR),
            GLOBAL_SKILL_DIR,
            SkillSource::Global,
            &mut skills,
        );
    }
    skills
}

fn scan(root: &Path, display_root: &str, source: SkillSource, out: &mut Vec<AssistantSkill>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if out.len() >= MAX_SKILLS {
            break;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') {
            continue;
        }
        out.push(read_skill(&entry.path(), &folder, display_root, source));
    }
}

fn read_skill(dir: &Path, folder: &str, display_root: &str, source: SkillSource) -> AssistantSkill {
    let location = format!("{display_root}/{folder}/{SKILL_FILE}");
    let unavailable =
        |availability: SkillAvailability, description: String, enabled: bool| AssistantSkill {
            name: folder.to_owned(),
            description,
            source,
            location: location.clone(),
            enabled,
            availability,
        };
    let path = dir.join(SKILL_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return unavailable(SkillAvailability::MissingFile, String::new(), true);
        }
        Err(_) => return unavailable(SkillAvailability::Unreadable, String::new(), true),
    };
    if !metadata.file_type().is_file() || metadata.len() > MAX_FILE_BYTES {
        return unavailable(SkillAvailability::Invalid, String::new(), true);
    }
    let text = match read_limited(&path) {
        Ok(Some(text)) => text,
        Ok(None) => return unavailable(SkillAvailability::Invalid, String::new(), true),
        Err(_) => return unavailable(SkillAvailability::Unreadable, String::new(), true),
    };
    let Some(parsed) = parse(&text) else {
        return unavailable(SkillAvailability::Invalid, String::new(), true);
    };
    AssistantSkill {
        name: if parsed.name.is_empty() {
            folder.to_owned()
        } else {
            parsed.name
        },
        description: parsed.description,
        source,
        location,
        enabled: parsed.enabled,
        availability: if parsed.valid {
            SkillAvailability::Available
        } else {
            SkillAvailability::Invalid
        },
    }
}

fn read_limited(path: &Path) -> std::io::Result<Option<String>> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

struct Parsed {
    name: String,
    description: String,
    enabled: bool,
    valid: bool,
}

fn parse(text: &str) -> Option<Parsed> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut header = Vec::new();
    let mut body = Vec::new();
    let mut closed = false;
    for line in lines {
        if !closed && line.trim() == "---" {
            closed = true;
        } else if closed {
            body.push(line);
        } else {
            header.push(line);
        }
    }
    if !closed {
        return None;
    }
    let mut fields = std::collections::BTreeMap::<String, String>::new();
    let mut index = 0;
    while index < header.len() {
        let line = header[index];
        let trimmed = line.trim();
        index += 1;
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((key, raw)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_owned();
        let raw = raw.trim();
        if matches!(raw, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            let fold = raw.starts_with('>');
            let mut parts = Vec::new();
            while index < header.len() {
                let next = header[index];
                if !next.trim().is_empty() && !next.starts_with(' ') && !next.starts_with('\t') {
                    break;
                }
                let content = next.trim();
                if !content.is_empty() {
                    parts.push(content.to_owned());
                }
                index += 1;
            }
            let value = if fold {
                parts.join(" ")
            } else {
                parts.join("\n")
            };
            fields.insert(key, value);
        } else {
            fields.insert(key, unquote(raw));
        }
    }
    let name = fields.remove("name").unwrap_or_default().trim().to_owned();
    let description = fields
        .remove("description")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let instructions = body.join("\n");
    let instructions = instructions.trim();
    let enabled = fields
        .get("enabled")
        .map(|value| parse_bool(value, true))
        .unwrap_or(true);
    let valid = valid_name(&name)
        && valid_description(&description)
        && !instructions.is_empty()
        && instructions.chars().count() <= MAX_INSTRUCTIONS_CHARS;
    Some(Parsed {
        name,
        description,
        enabled,
        valid,
    })
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control)
}

fn valid_description(description: &str) -> bool {
    !description.is_empty() && description.chars().count() <= MAX_DESCRIPTION_CHARS
}

fn parse_bool(value: &str, default: bool) -> bool {
    match unquote(value).to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => true,
        "false" | "no" | "off" | "0" => false,
        _ => default,
    }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 {
        let inner = &value[1..value.len() - 1];
        if value.starts_with('"') && value.ends_with('"') {
            return inner
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
        }
        if value.starts_with('\'') && value.ends_with('\'') {
            return inner.replace("''", "'");
        }
    }
    value.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_skill(root: &Path, folder: &str, content: &str) {
        let dir = root.join(PROJECT_SKILL_DIR).join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(SKILL_FILE), content).unwrap();
    }

    #[test]
    fn lists_project_and_global_skill_status_without_running_anything() {
        let project = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        write_skill(
            project.path(),
            "demo",
            "---\nname: demo\ndescription: Demo skill\n---\nFollow these steps.\n",
        );
        write_skill(
            project.path(),
            "off",
            "---\nname: off\ndescription: Disabled\nenabled: false\n---\nDisabled instructions.\n",
        );
        fs::create_dir_all(project.path().join(PROJECT_SKILL_DIR).join("broken")).unwrap();
        let global = config.path().join(GLOBAL_SKILL_DIR).join("shared");
        fs::create_dir_all(&global).unwrap();
        fs::write(
            global.join(SKILL_FILE),
            "---\nname: shared\ndescription: >\n  Shared folded\n  description\n---\nGlobal instructions.\n",
        )
        .unwrap();

        let skills = catalog(Some(project.path()), Some(config.path()));
        let names: Vec<_> = skills.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, vec!["broken", "demo", "off", "shared"]);
        let demo = skills.iter().find(|skill| skill.name == "demo").unwrap();
        assert_eq!(demo.source, SkillSource::Project);
        assert_eq!(demo.availability, SkillAvailability::Available);
        assert!(demo.enabled);
        assert_eq!(demo.location, ".codegenie/skills/demo/SKILL.md");
        let off = skills.iter().find(|skill| skill.name == "off").unwrap();
        assert!(!off.enabled);
        let broken = skills.iter().find(|skill| skill.name == "broken").unwrap();
        assert_eq!(broken.availability, SkillAvailability::MissingFile);
        let shared = skills.iter().find(|skill| skill.name == "shared").unwrap();
        assert_eq!(shared.source, SkillSource::Global);
        assert_eq!(shared.description, "Shared folded description");
        assert_eq!(shared.location, "codegenie/skills/shared/SKILL.md");
    }

    #[test]
    fn rejects_missing_frontmatter_and_oversized_or_unreadable_skill_files() {
        let project = tempfile::tempdir().unwrap();
        write_skill(project.path(), "no-header", "Instructions only\n");
        write_skill(
            project.path(),
            "too-long",
            &format!(
                "---\nname: too-long\ndescription: Long\n---\n{}\n",
                "x".repeat(MAX_INSTRUCTIONS_CHARS + 1)
            ),
        );
        let skills = catalog(Some(project.path()), None);
        assert_eq!(skills.len(), 2);
        assert!(
            skills
                .iter()
                .all(|skill| skill.availability == SkillAvailability::Invalid)
        );
    }
}
