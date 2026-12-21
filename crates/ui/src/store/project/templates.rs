//! The tree retains the chosen template until the current New File edit ends.
use super::*;
use crate::editor::templates::render;
use open_deveco_core::model::FileTemplate;

#[derive(Clone)]
struct Choice {
    header: String,
    template: FileTemplate,
}

fn choice() -> Signal<Option<Choice>> {
    crate::projects::local()
}

pub(super) fn clear() {
    choice().set(None);
}

pub(crate) fn begin_template(parent: String, name: &str) {
    let Some(plan) = editor_pref(|p| {
        let templates = &p.customization.file_templates;
        templates
            .items
            .iter()
            .find(|template| template.name == name)
            .cloned()
            .map(|template| Choice {
                header: templates.header.clone(),
                template,
            })
    }) else {
        return;
    };
    if tree_view::external(&parent) {
        return;
    }
    begin_new_entry(parent, false);
    choice().set(Some(plan));
}

pub(crate) fn template_extension() -> Option<String> {
    choice().with(|choice| choice.as_ref().map(|c| c.template.file.extension.clone()))
}

fn paths(stem: &Path, template: &FileTemplate) -> Option<Vec<PathBuf>> {
    if template.children.len() >= 32
        || stem
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        || stem.to_str()?.contains(':')
    {
        return None;
    }
    let name = stem.file_name()?.to_str()?;
    let base = name
        .strip_suffix(&format!(".{}", template.file.extension))
        .unwrap_or(name);
    if name_error(base).is_some() || base.chars().any(char::is_control) {
        return None;
    }
    let mut names = std::collections::HashSet::new();
    std::iter::once(&template.file)
        .chain(&template.children)
        .map(|file| {
            let suffix = &file.extension;
            (valid_extension(suffix) && names.insert(suffix.to_ascii_lowercase()))
                .then(|| stem.with_file_name(format!("{base}.{suffix}")))
        })
        .collect()
}

pub(crate) fn valid_extension(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix.len() <= 64
        && suffix.split('.').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        })
}

pub(super) fn create(root: &Path, name: &Path) -> bool {
    let Some(plan) = choice().get_untracked() else {
        return false;
    };
    let Some(paths) = paths(name, &plan.template) else {
        state().update(|s| s.new_entry_error = Some(nsh_core::t!("customization.bad_file").into()));
        return true;
    };
    let root = root.to_path_buf();
    let target = root.join(&paths[0]);
    let current = current_project_root();
    let services = app_services();
    let project = project_name().to_string();
    let styles = paths
        .iter()
        .map(|path| plan.template.reformat.then(|| formatting_style(path)))
        .collect::<Vec<_>>();
    cancel_new_entry();
    crate::plugins::background_task(
        move |_| {
            let mut files = Vec::new();
            let mut position = nsh_base::editor::EditorPosition::default();
            if plan.template.reformat {
                services
                    .project
                    .validate_template_targets(&root, &paths)
                    .map_err(|e| e.to_string())?;
            }
            for ((path, options), file) in paths
                .into_iter()
                .zip(styles)
                .zip(std::iter::once(&plan.template.file).chain(&plan.template.children))
            {
                let header = if plan.header.is_empty() {
                    String::new()
                } else {
                    format!("{}\n", plan.header.trim_end())
                };
                let (mut text, caret) = render(
                    &format!("{header}{}", file.text),
                    &path,
                    &project,
                    plan.template.live,
                );
                if files.is_empty()
                    && let Some(index) = caret
                {
                    crate::editor::advance(&mut position, &text[..index]);
                }
                if let Some(style) = options
                    && !text.trim().is_empty()
                {
                    let absolute = root.join(&path);
                    let options = services.project.editorconfig_for_file(&root, &absolute);
                    text = services
                        .lsp
                        .format_with_style(&absolute, &text, &options, style, false)
                        .map_err(|e| e.to_string())?;
                }
                files.push((path, text));
            }
            services
                .project
                .create_template_files(&root, &files)
                .map_err(|e| e.to_string())?;
            Ok(position)
        },
        move |result| {
            if current_project_root() != current || current_screen() != AppScreen::Workspace {
                return;
            }
            match result {
                Ok(position) => {
                    refresh_workspace_tree_inner(&format!(
                        "[fs] {}",
                        nsh_core::t!("activity.created")
                    ));
                    open_diagnostic_location(target, position.line + 1, position.column + 1);
                }
                Err(error) => {
                    let message = format!("{}: {error}", nsh_core::t!("status.err_create_failed"));
                    set_status_custom(message.clone());
                    notices::post(notices::Level::Error, message, None);
                }
            }
        },
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::model::TemplateFile;
    #[test]
    fn child_extensions_share_the_stem_and_cannot_retarget_the_creation_directory() {
        let mut template = FileTemplate {
            file: TemplateFile {
                extension: "cpp".into(),
                ..Default::default()
            },
            children: vec![TemplateFile {
                extension: "test.cpp".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            paths(Path::new("entry/Thing.cpp"), &template).unwrap(),
            [
                PathBuf::from("entry/Thing.cpp"),
                PathBuf::from("entry/Thing.test.cpp")
            ]
        );
        for stem in [
            "../bad",
            "/root/path",
            "a/../../b",
            "C:/external/Thing",
            "name:stream",
        ] {
            assert!(paths(Path::new(stem), &template).is_none());
        }
        for extension in ["../bad", "a/b", "c:\\a", "..", "", "CPP"] {
            template.children[0].extension = extension.into();
            assert!(paths(Path::new("entry/Thing"), &template).is_none());
        }
    }
}
