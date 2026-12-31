//! The tree retains the chosen template until the current New File edit ends.
use super::*;
use crate::editor::templates::render;
use open_deveco_core::model::{FileTemplate, FileTemplateInclude, expand_file_template_includes};

#[derive(Clone)]
struct Choice {
    header: String,
    template: FileTemplate,
    includes: Vec<FileTemplateInclude>,
}

fn choice() -> Signal<Option<Choice>> {
    crate::projects::local()
}

pub(super) fn clear() {
    choice().set(None);
}

pub(crate) fn begin_plugin_template(parent: String, template: FileTemplate) {
    if tree_view::external(&parent) {
        return;
    }
    let (header, includes) = editor_pref(|p| {
        let templates = &p.customization.file_templates;
        (templates.header().to_owned(), templates.includes().to_vec())
    });
    begin_new_entry(parent, false);
    choice().set(Some(Choice {
        header,
        template,
        includes,
    }));
}

pub(crate) fn begin_template(parent: String, name: &str) {
    let Some(plan) = editor_pref(|p| {
        let templates = &p.customization.file_templates;
        templates
            .items()
            .iter()
            .find(|template| template.name == name)
            .cloned()
            .map(|template| Choice {
                header: templates.header().to_owned(),
                includes: templates.includes().to_vec(),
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

pub(crate) fn arkts_templates() -> Vec<FileTemplate> {
    editor_pref(|p| arkts_choices(p.customization.file_templates.items()))
}

pub(crate) fn file_templates(extension: &str) -> Vec<FileTemplate> {
    editor_pref(|p| file_choices(p.customization.file_templates.items(), extension))
}

fn file_choices(all: &[FileTemplate], extension: &str) -> Vec<FileTemplate> {
    let mut items = all
        .iter()
        .filter(|t| t.file.extension == extension)
        .cloned()
        .collect::<Vec<_>>();
    if items.is_empty() {
        let name = match extension {
            "js" => "JavaScript File",
            "hml" => "HML File",
            "css" => "CSS File",
            "ets" => "ArkTS File",
            _ => "File",
        };
        items.push(FileTemplate {
            name: name.into(),
            file: open_deveco_core::model::TemplateFile {
                extension: extension.into(),
                text: String::new(),
            },
            ..Default::default()
        });
    }
    items
}

fn arkts_choices(all: &[FileTemplate]) -> Vec<FileTemplate> {
    let mut items = all
        .iter()
        .filter(|t| t.file.extension == "ets")
        .cloned()
        .collect::<Vec<_>>();
    if let Some(index) = items.iter().position(|t| t.name == "ArkTS File") {
        items.swap(0, index);
    } else {
        items.insert(
            0,
            FileTemplate {
                name: "ArkTS File".into(),
                file: open_deveco_core::model::TemplateFile {
                    extension: "ets".into(),
                    text: String::new(),
                },
                ..Default::default()
            },
        );
    }
    items
}

pub(crate) fn create_arkts(
    root: &Path,
    name: &Path,
    template: FileTemplate,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let Some(paths) = paths(name, &template) else {
        done(Err(nsh_core::t!("customization.bad_file")));
        return;
    };
    let (header, includes) = editor_pref(|p| {
        let templates = &p.customization.file_templates;
        (templates.header().to_owned(), templates.includes().to_vec())
    });
    create_plan(
        root,
        paths,
        Choice {
            header,
            template,
            includes,
        },
        done,
    );
}

pub(super) fn create(root: &Path, name: &Path) -> bool {
    let Some(plan) = choice().get_untracked() else {
        return false;
    };
    let Some(paths) = paths(name, &plan.template) else {
        state().update(|s| s.new_entry_error = Some(nsh_core::t!("customization.bad_file").into()));
        return true;
    };
    cancel_new_entry();
    create_plan(root, paths, plan, |result| {
        if let Err(error) = result {
            set_status_custom(error.clone());
            notices::post(notices::Level::Error, error, None);
        }
    });
    true
}

fn render_template_body(
    header: &str,
    body: &str,
    path: &Path,
    project: &str,
    live: bool,
) -> (String, Option<usize>) {
    let prefix = if header.is_empty() {
        String::new()
    } else {
        format!("{}\n", header.trim_end())
    };
    render(&format!("{prefix}{body}"), path, project, live)
}

#[cfg(test)]
fn render_generated_file(
    header: &str,
    file: &open_deveco_core::model::TemplateFile,
    includes: &[FileTemplateInclude],
    path: &Path,
    project: &str,
    live: bool,
) -> Result<(String, Option<usize>), open_deveco_core::model::IncludeError> {
    let body = expand_file_template_includes(&file.text, includes)?;
    Ok(render_template_body(header, &body, path, project, live))
}

fn create_plan(
    root: &Path,
    paths: Vec<PathBuf>,
    plan: Choice,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let root = root.to_path_buf();
    let target = root.join(&paths[0]);
    let current = current_project_root();
    let services = app_services();
    let project = project_name().to_string();
    let styles = paths
        .iter()
        .map(|path| plan.template.reformat.then(|| formatting_style(path)))
        .collect::<Vec<_>>();
    let bodies = match std::iter::once(&plan.template.file)
        .chain(&plan.template.children)
        .map(|file| {
            expand_file_template_includes(&file.text, &plan.includes)
                .map_err(|error| crate::i18n::include_error_message(&error))
        })
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(bodies) => bodies,
        Err(error) => {
            done(Err(error));
            return;
        }
    };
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
            for ((path, options), body) in paths.into_iter().zip(styles).zip(bodies) {
                let (mut text, caret) =
                    render_template_body(&plan.header, &body, &path, &project, plan.template.live);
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
                done(Ok(()));
                return;
            }
            match result {
                Ok(position) => {
                    refresh_workspace_tree_inner(&format!(
                        "[fs] {}",
                        nsh_core::t!("activity.created")
                    ));
                    open_diagnostic_location(target, position.line + 1, position.column + 1);
                    done(Ok(()));
                }
                Err(error) => done(Err(format!(
                    "{}: {error}",
                    nsh_core::t!("status.err_create_failed")
                ))),
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::model::{IncludeError, TemplateFile};
    #[test]
    fn arkts_picker_uses_configured_defaults_once_and_always_offers_an_empty_fallback() {
        let mut settings = open_deveco_core::model::FileTemplates::default();
        settings.items[0].file.text = "custom body".into();
        let items = arkts_choices(&settings.items);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].file.text, "custom body");
        settings.items[0].name = "Feature".into();
        let items = arkts_choices(&settings.items);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "ArkTS File");
        assert!(items[0].file.text.is_empty());
        assert_eq!(items[1].name, "Feature");
        let fallback = arkts_choices(&[]);
        assert_eq!(
            paths(Path::new("src/One.ets"), &fallback[0]).unwrap(),
            [PathBuf::from("src/One.ets")]
        );
    }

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

    #[test]
    fn generated_files_expand_includes_in_order_and_report_missing_or_cycles() {
        let includes = vec![
            FileTemplateInclude {
                name: "Banner".into(),
                text: "// ${NAME}\n".into(),
            },
            FileTemplateInclude {
                name: "Body".into(),
                text: "class ${NAME} {}".into(),
            },
            FileTemplateInclude {
                name: "Both".into(),
                text: "#parse(\"Banner\")#parse(\"Body\")".into(),
            },
        ];
        let file = TemplateFile {
            extension: "ets".into(),
            text: "#parse(\"Both\")#parse(\"Body\")".into(),
        };
        let (text, caret) = render_generated_file(
            "// header",
            &file,
            &includes,
            Path::new("entry/One.ets"),
            "Demo",
            false,
        )
        .unwrap();
        assert_eq!(text, "// header\n// One\nclass One {}class One {}");
        assert_eq!(caret, None);

        assert_eq!(
            render_generated_file("", &file, &[], Path::new("entry/One.ets"), "Demo", false,),
            Err(IncludeError::Missing {
                include: "Both".into(),
            })
        );
        let cyclic = vec![
            FileTemplateInclude {
                name: "A".into(),
                text: "#parse(\"B\")".into(),
            },
            FileTemplateInclude {
                name: "B".into(),
                text: "#parse(\"A\")".into(),
            },
        ];
        let cyclic_file = TemplateFile {
            extension: "ets".into(),
            text: "#parse(\"A\")".into(),
        };
        assert_eq!(
            render_generated_file(
                "",
                &cyclic_file,
                &cyclic,
                Path::new("entry/One.ets"),
                "Demo",
                false,
            ),
            Err(IncludeError::Cyclic {
                path: vec!["A".into(), "B".into(), "A".into()],
            })
        );
    }
}
