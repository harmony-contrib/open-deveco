//! Declarative template contributions from plugins (project/module/file).
use open_deveco_core::model::FileTemplate;
use open_deveco_core::plugin::{
    ProjectFileTemplate, ProjectFileTemplateGroup, ProjectTemplateV2, TemplateKind,
};

use super::controller::catalog;

#[derive(Clone)]
pub(crate) struct FileTemplateGroupView {
    pub(crate) provider: String,
    pub(crate) extension_id: String,
    pub(crate) group: ProjectFileTemplateGroup,
}

#[derive(Clone)]
pub(crate) struct TemplateView {
    pub(crate) provider: String,
    pub(crate) extension_id: String,
    pub(crate) template: ProjectTemplateV2,
}

pub(crate) fn file_template_groups() -> Vec<FileTemplateGroupView> {
    catalog()
        .extensions
        .iter()
        .filter_map(|entry| {
            entry
                .file_template_group()
                .map(|group| FileTemplateGroupView {
                    provider: entry.plugin_id.clone(),
                    extension_id: entry.id.clone(),
                    group,
                })
        })
        .collect()
}

pub(crate) fn module_templates() -> Vec<TemplateView> {
    catalog()
        .extensions
        .iter()
        .filter_map(|entry| {
            entry
                .project_template_v2()
                .filter(|template| template.kind == TemplateKind::Module)
                .map(|template| TemplateView {
                    provider: entry.plugin_id.clone(),
                    extension_id: entry.id.clone(),
                    template,
                })
        })
        .collect()
}

pub(crate) fn find_project_template(provider: &str, id: &str) -> Option<TemplateView> {
    catalog()
        .extensions
        .iter()
        .find(|entry| entry.plugin_id == provider && entry.id == id)
        .and_then(|entry| entry.project_template_v2())
        .map(|template| TemplateView {
            provider: provider.to_owned(),
            extension_id: id.to_owned(),
            template,
        })
}

pub(crate) fn find_module_template(provider: &str, id: &str) -> Option<TemplateView> {
    find_project_template(provider, id).filter(|view| view.template.kind == TemplateKind::Module)
}

pub(crate) fn to_file_template(template: &ProjectFileTemplate) -> FileTemplate {
    FileTemplate {
        name: template.name.clone(),
        file: open_deveco_core::model::TemplateFile {
            extension: template.extension.clone(),
            text: template.text.clone(),
        },
        children: template
            .children
            .iter()
            .map(|child| open_deveco_core::model::TemplateFile {
                extension: child.extension.clone(),
                text: child.text.clone(),
            })
            .collect(),
        reformat: template.reformat,
        live: template.live,
    }
}

pub(crate) fn begin_file_template(parent: String, provider: &str, extension_id: &str, name: &str) {
    let template = catalog()
        .extensions
        .iter()
        .find(|entry| entry.plugin_id == provider && entry.id == extension_id)
        .and_then(|entry| entry.file_template_group())
        .and_then(|group| {
            group
                .templates
                .into_iter()
                .find(|template| template.name == name)
        });
    let Some(template) = template else {
        return;
    };
    crate::store::begin_plugin_template(parent, to_file_template(&template));
}

pub(crate) fn open_module_wizard(provider: &str, extension_id: &str) {
    super::template_wizard::open_module(provider, extension_id);
}
