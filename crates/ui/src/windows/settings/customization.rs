//! Editor pages share the outer Settings draft. A child dialog edits its own
//! copy first, so cancelling it cannot mutate a pending change on another page.
use super::*;
use crate::controls::{button, icon_menu_radio_action, option_checkbox};
use open_deveco_core::model::{
    CustomizationPreferences, EVERYWHERE_CONTEXT, EditorTint, ExpansionKey, FileTemplate,
    FileTemplateInclude, FileTemplates, LiveTemplate, LiveTemplateGroup, TemplateFile, TodoFilter,
    TodoIcon, TodoRule, TodoRules, file_template_include_diagnostics,
    valid_file_template_scheme_name, valid_include_name, valid_template_variables,
};
use std::collections::HashSet;
mod colors;
mod templates;
mod todo;

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    match page {
        SettingsPage::ColorScheme => &[
            "appearance.scheme",
            "customization.foreground",
            "customization.background",
            "customization.keyword",
            "customization.preview",
        ],
        SettingsPage::LiveTemplates => &[
            "customization.abbreviation",
            "customization.expand",
            "customization.reformat_style",
            "customization.context",
            "customization.group",
            "customization.live_template",
            "customization.template_group",
            "customization.template_text",
        ],
        SettingsPage::FileTemplates => &[
            "customization.scheme",
            "customization.includes",
            "customization.header",
            "customization.create_child",
            "customization.extension",
            "customization.reformat",
            "customization.template_text",
        ],
        SettingsPage::Todo => &[
            "customization.patterns",
            "customization.filters",
            "customization.case_sensitive",
            "customization.multiline",
        ],
        _ => &[],
    }
}

pub(super) fn page(page: SettingsPage) -> AnyElement {
    match page {
        SettingsPage::ColorScheme => colors::page().into_element(),
        SettingsPage::LiveTemplates => templates::live().into_element(),
        SettingsPage::FileTemplates => templates::files().into_element(),
        SettingsPage::Todo => todo::page().into_element(),
        _ => view().into_element(),
    }
}

fn valid_hex(value: &str) -> bool {
    matches!(value.len(), 7 | 9)
        && value.starts_with('#')
        && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}
fn valid_bg(value: &str) -> bool {
    value.is_empty() || valid_hex(value)
}
fn contexts_overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.iter().any(|c| c == EVERYWHERE_CONTEXT) || b.iter().any(|c| c == EVERYWHERE_CONTEXT) {
        return true;
    }
    a.iter().any(|c| b.contains(c))
}

pub(super) fn validate(value: &CustomizationPreferences) -> Result<(), String> {
    let mut colors = HashSet::new();
    if value.colors.iter().any(|t| {
        !valid_hex(&t.color)
            || !valid_bg(&t.background)
            || !valid_bg(&t.stripe)
            || !colors.insert((&t.language, &t.role))
    }) {
        return Err(nsh_core::t!("customization.bad_color"));
    }
    let mut groups = HashSet::new();
    for group in &value.live_templates.groups {
        let name = group.name.trim();
        if name.is_empty() || !groups.insert(name.to_owned()) {
            return Err(nsh_core::t!("customization.bad_group"));
        }
    }
    let mut abbreviations: Vec<(&str, &[String])> = Vec::new();
    for item in &value.live_templates.items {
        if !valid_template_variables(&item.variables) {
            return Err(nsh_core::t!("customization.bad_variable"));
        }
        if item.abbreviation.is_empty()
            || item.abbreviation.chars().any(char::is_whitespace)
            || item.text.trim().is_empty()
            || !groups.contains(item.group.trim())
            || abbreviations.iter().any(|(abbreviation, contexts)| {
                *abbreviation == item.abbreviation && contexts_overlap(contexts, &item.contexts)
            })
        {
            return Err(nsh_core::t!("customization.bad_live"));
        }
        abbreviations.push((&item.abbreviation, &item.contexts));
    }
    let templates = &value.file_templates;
    validate_file_template_set(&templates.items, &templates.includes)?;
    let mut scheme_names = HashSet::new();
    for scheme in &templates.schemes {
        if !valid_file_template_scheme_name(&scheme.name)
            || !scheme_names.insert(scheme.name.to_lowercase())
        {
            return Err(nsh_core::t!("customization.bad_scheme"));
        }
        validate_file_template_set(&scheme.items, &scheme.includes)?;
    }
    if !templates.active_scheme.is_empty()
        && !templates
            .schemes
            .iter()
            .any(|scheme| scheme.name == templates.active_scheme)
    {
        return Err(nsh_core::t!("customization.bad_scheme"));
    }
    if let Some(todo) = &value.todo {
        todo::validate(todo)?;
    }
    Ok(())
}

fn validate_file_template_items(items: &[FileTemplate]) -> Result<(), String> {
    let mut names = HashSet::new();
    for item in items {
        let mut extensions = HashSet::new();
        if item.name.trim().is_empty()
            || !names.insert(item.name.trim().to_lowercase())
            || item.children.len() >= 32
            || std::iter::once(&item.file)
                .chain(&item.children)
                .any(|file| {
                    !store::valid_extension(&file.extension)
                        || !extensions.insert(file.extension.to_lowercase())
                })
        {
            return Err(nsh_core::t!("customization.bad_file"));
        }
    }
    Ok(())
}

fn validate_includes(includes: &[FileTemplateInclude]) -> Result<(), String> {
    let mut names = HashSet::new();
    for include in includes {
        if !valid_include_name(&include.name) || !names.insert(include.name.to_lowercase()) {
            return Err(nsh_core::t!("customization.bad_include"));
        }
    }
    Ok(())
}

fn validate_file_template_set(
    items: &[FileTemplate],
    includes: &[FileTemplateInclude],
) -> Result<(), String> {
    validate_file_template_items(items)?;
    validate_includes(includes)?;
    if let Some(diagnostic) = file_template_include_diagnostics(items, includes)
        .into_iter()
        .next()
    {
        let message = crate::i18n::include_error_message(&diagnostic.error);
        return Err(nsh_core::t!(
            "customization.include_diagnostic",
            source = diagnostic.source,
            message = message
        ));
    }
    Ok(())
}

fn draft<T>(read: impl FnOnce(&CustomizationPreferences) -> T) -> T {
    store::draft_pref(|p| read(&p.customization))
}
fn edit(f: impl FnOnce(&mut CustomizationPreferences)) {
    store::edit_pref(|p| f(&mut p.customization));
}
fn column() -> View {
    view().w_full().min_w(px(0.)).flex_col().gap_2()
}
fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
}
fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn field_with_ref(
    key: &'static str,
    element: ElementRef,
    value: impl Fn() -> String + 'static,
    set: impl Fn(String) + 'static,
) -> View {
    row()
        .child(text(tr(key)).w(px(150.)).text_size(px(13.)))
        .child(
            text_field()
                .test_id(key)
                .element_ref(&element)
                .flex_1()
                .min_w(px(120.))
                .value(value)
                .on_change(move |v: &str| set(v.to_owned())),
        )
}
fn field(
    key: &'static str,
    value: impl Fn() -> String + 'static,
    set: impl Fn(String) + 'static,
) -> View {
    field_with_ref(key, element_ref(), value, set)
}
fn area(
    key: &'static str,
    value: impl Fn() -> String + 'static,
    set: impl Fn(String) + 'static,
) -> View {
    column().child(text(tr(key)).text_size(px(13.))).child(
        text_field()
            .multiline(true)
            .test_id(key)
            .w_full()
            .h(px(108.))
            .max_length(131072)
            .value(value)
            .on_change(move |v: &str| set(v.to_owned())),
    )
}
fn choices<T: Copy + PartialEq + 'static>(
    key: &'static str,
    values: impl IntoIterator<Item = T>,
    label: impl Fn(T) -> SharedString + Copy + 'static,
    get: impl Fn() -> T + Copy + 'static,
    set: impl Fn(T) + Copy + 'static,
) -> impl IntoElement {
    crate::theme::combo(key, move || label(get())).children(values.into_iter().map(move |value| {
        icon_menu_radio_action(
            move || get() == value,
            move || label(value),
            move || set(value),
        )
    }))
}
fn languages() -> Vec<&'static str> {
    let mut langs = app_services().syntax.languages().to_vec();
    for lang in [
        "arkts",
        "typescript",
        "javascript",
        "cpp",
        "json5",
        "css",
        "hml",
        "rust",
    ] {
        if !langs.contains(&lang) {
            langs.push(lang);
        }
    }
    langs
}
fn language(id: &str) -> SharedString {
    match id {
        "" | EVERYWHERE_CONTEXT => tr("customization.everywhere")(),
        "arkts" => "ArkTS".into(),
        "typescript" => "TypeScript".into(),
        "javascript" => "JavaScript".into(),
        "cpp" => "C++".into(),
        "rust" => "Rust".into(),
        "cangjie" => "Cangjie".into(),
        name => name.to_ascii_uppercase().into(),
    }
}

fn item(
    test_id: impl AsRef<str>,
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(test_id.as_ref())
        .w_full()
        .min_w(px(0.))
        .h(px(26.))
        .px_2()
        .flex_row()
        .items_center()
        .cursor_pointer()
        .rounded(px(3.))
        .bg(move || {
            if active() {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .on_press(press)
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(move || {
                    if active() {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}
fn table(content: impl IntoElement, height: f32) -> impl IntoElement {
    scroll()
        .w_full()
        .h(px(height))
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_col()
                .p_1()
                .child(content),
        )
}
fn error(message: impl Fn() -> Option<String> + Copy + 'static) -> impl IntoElement {
    when(
        move || message().is_some(),
        move || {
            text(move || message().unwrap_or_default())
                .text_size(px(12.))
                .text_color(|| theme().destructive)
        },
    )
}

#[cfg(test)]
mod tests;
