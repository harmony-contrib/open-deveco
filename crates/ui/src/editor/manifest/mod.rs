//! A form edits a snapshot of the current text. Applying it is a single NSH
//! edit, so ordinary Save, Undo, diagnostics and external changes still work.
mod fields;

use crate::{
    controls::{primary_button, scope_chip, secondary_button},
    i18n::tr,
    plugins::EditorTarget,
    services::app_services,
    store,
};
use nsh_base::{
    editor::{EditorEdit, EditorPosition, EditorRange},
    theme,
};
use nsh_core::prelude::*;
use open_deveco_core::{ManifestCatalog, ManifestKind as Kind};
use serde_json::Value;
use std::{path::PathBuf, rc::Rc};

#[derive(Clone)]
struct Form {
    file: PathBuf,
    source: SharedString,
    kind: Kind,
    data: Value,
    catalog: Rc<ManifestCatalog>,
    section: usize,
    revision: u64,
    search: String,
}
#[derive(Default, Clone)]
struct State {
    form: Option<Form>,
    error: String,
}
fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn cancel() {
    state().set(State::default());
}
fn error(message: String) {
    state().update(|s| s.error = message);
}
fn snapshot() -> Option<(PathBuf, SharedString)> {
    let file = store::plugin_file(EditorTarget::Primary.index()?)?;
    Some((file.full_path, file.content?))
}
fn supported_file(file: &std::path::Path) -> Option<Kind> {
    let kind = Kind::for_path(file)?;
    if kind == Kind::BuildOption
        && store::workspace_folders()
            .iter()
            .any(|root| file.parent() == Some(root.as_path()))
    {
        return None;
    }
    Some(kind)
}
fn kind() -> Option<Kind> {
    snapshot().and_then(|(file, _)| supported_file(&file))
}
pub(crate) fn opened() -> bool {
    state().with(|s| {
        s.form
            .as_ref()
            .is_some_and(|f| snapshot().is_some_and(|(p, _)| p == f.file))
    })
}
fn edit(structural: bool, change: impl FnOnce(&mut Form)) {
    state().update(|s| {
        if let Some(f) = s.form.as_mut() {
            change(f);
            s.error.clear();
            if structural {
                f.revision += 1;
            }
        }
    });
}
fn open() {
    EditorTarget::Primary.focused();
    if opened() || EditorTarget::Primary.locked() {
        return;
    }
    let Some((file, source)) = snapshot() else {
        return;
    };
    let Some(kind) = supported_file(&file) else {
        return;
    };
    let project = app_services().project;
    let source = store::format::display(source);
    let data = match project.read_manifest(kind, &source) {
        Ok(data) => data,
        Err(e) => {
            error(e.to_string());
            return;
        }
    };
    state().set(State {
        form: Some(Form {
            file: file.clone(),
            source,
            kind,
            data,
            catalog: Default::default(),
            section: 0,
            revision: 0,
            search: String::new(),
        }),
        error: String::new(),
    });
    if !matches!(kind, Kind::Module | Kind::SysCap) {
        return;
    }
    let sdk = store::current_toolchain()
        .sdk_path
        .map(PathBuf::from)
        .unwrap_or_default();
    spawn(async move {
        let path = file.clone();
        let result = blocking(move || project.manifest_catalog(&path, &sdk)).await;
        if state().with_untracked(|s| s.form.as_ref().is_some_and(|f| f.file == file)) {
            match result {
                Ok(Ok(catalog)) => edit(true, |f| f.catalog = Rc::new(catalog)),
                Ok(Err(e)) => error(e.to_string()),
                Err(e) => error(e.to_string()),
            }
        }
    });
}

fn apply(form: &Form) -> Result<(), String> {
    let stale = || nsh_core::t!("manifest.stale");
    let (file, source) = snapshot().ok_or_else(stale)?;
    let source = store::format::display(source);
    if file != form.file || source != form.source || EditorTarget::Primary.locked() {
        return Err(stale());
    }
    let next = app_services()
        .project
        .patch_manifest(form.kind, &source, &form.data)
        .map_err(|e| e.to_string())?;
    let next = store::format::display(next.into());
    if next == source {
        return Ok(());
    }
    let (_, api) = EditorTarget::Primary.api().ok_or_else(stale)?;
    let actual = api.value();
    if actual != source.as_str() {
        return Err(stale());
    }
    let end = EditorPosition::new(
        actual.matches('\n').count() as u32,
        actual
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count() as u32,
    );
    api.edit(vec![EditorEdit::new(
        EditorRange::new(EditorPosition::new(0, 0), end),
        next.to_string(),
    )]);
    // The editor reports its change on the next frame. Save may run in this
    // very event, so keep the store in sync before handing control back.
    store::update_active_content(next);
    Ok(())
}
fn apply_primary() {
    EditorTarget::Primary.focused();
    apply_if_open();
}

pub(crate) fn apply_if_open() -> bool {
    if !store::focused_group().is_primary() {
        return true;
    }
    let Some(form) = state().with_untracked(|s| s.form.clone()) else {
        return true;
    };
    if !opened() {
        return true;
    }
    if let Err(message) = apply(&form) {
        error(message);
        return false;
    }
    cancel();
    true
}

pub(super) fn workspace(source: impl IntoElement) -> impl IntoElement {
    let host = element_ref();
    host.on_focus_in(|| EditorTarget::Primary.focused());
    let supported = computed(kind);
    let visible = computed(opened);
    let error = computed(|| state().with(|s| s.error.clone()));
    let section =
        computed(|| state().with(|s| s.form.as_ref().map(|f| (f.file.clone(), f.revision))));
    effect(move || {
        let file = snapshot().map(|(path, _)| path);
        if state().with_untracked(|s| {
            s.form
                .as_ref()
                .is_some_and(|f| Some(&f.file) != file.as_ref())
        }) {
            cancel();
        }
    });
    view()
        .element_ref(&host)
        .flex_col()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .child(when(
            move || supported.get().is_some(),
            move || {
                view()
                    .flex_col()
                    .w_full()
                    .flex_shrink_0()
                    .child(
                        view()
                            .w_full()
                            .h(px(35.))
                            .px_2()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .bg(|| theme().card)
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(
                                scope_chip(
                                    tr("manifest.text"),
                                    move || !visible.get(),
                                    apply_primary,
                                )
                                .test_id("manifest-text"),
                            )
                            .child(
                                scope_chip(tr("manifest.form"), move || visible.get(), open)
                                    .test_id("manifest-form")
                                    .disabled(|| EditorTarget::Primary.locked()),
                            )
                            .child(view().flex_1())
                            .child(when(
                                move || visible.get(),
                                || {
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .child(
                                            secondary_button(tr("modals.cancel"), cancel)
                                                .test_id("manifest-cancel"),
                                        )
                                        .child(
                                            primary_button(tr("settings.apply"), apply_primary)
                                                .test_id("manifest-apply")
                                                .disabled(|| EditorTarget::Primary.locked()),
                                        )
                                },
                            )),
                    )
                    .child(when(
                        move || !error.get().is_empty(),
                        move || {
                            text(move || error.get())
                                .px_3()
                                .py_1()
                                .text_size(px(12.))
                                .text_color(|| theme().destructive)
                        },
                    ))
            },
        ))
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .style_when(move || visible.get(), |s| s.hidden())
                .child(source),
        )
        .child(when(
            move || visible.get(),
            move || {
                dynamic(move || {
                    section.get();
                    state().with_untracked(|s| s.form.clone()).map(fields::body)
                })
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let mut catalog = ManifestCatalog::default();
        catalog
            .permissions
            .insert("ohos.permission.CAMERA".into(), "user_grant".into());
        catalog
            .permissions
            .insert("ohos.permission.INTERNET".into(), "system_grant".into());
        catalog.reasons = vec!["$string:camera_reason".into(), "$string:alt_reason".into()];
        state().set(State {
            form: Some(Form {
                file: "module.json5".into(),
                source: "".into(),
                kind: Kind::Module,
                data: serde_json::json!({"module":{"name":"entry","abilities":[{"name":"Main"}]}}),
                catalog: Rc::new(catalog),
                section: 1,
                revision: 0,
                search: String::new(),
            }),
            error: String::new(),
        });
        let revision = computed(|| state().with(|s| s.form.as_ref().unwrap().revision));
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    state().with(|s| {
                        let data = &s.form.as_ref().unwrap().data;
                        format!(
                            "draft reason={} when={}",
                            data.pointer("/module/requestPermissions/0/reason")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or(""),
                            data.pointer("/module/requestPermissions/0/usedScene/when")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or(""),
                        )
                    })
                })
                .test_id("manifest-draft-probe"),
            )
            .child(dynamic(move || {
                revision.get();
                fields::body(state().with_untracked(|s| s.form.clone().unwrap()))
            }))
    }

    #[test]
    fn filtered_permissions_keep_the_query_and_nested_skills_survive_navigation()
    -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(980.), px(850.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:manifest-search")?;
        app.type_text("id:manifest-search", "CAMERA")?;
        app.wait_for_gone(
            "ohos.permission.INTERNET · system_grant",
            Duration::from_secs(1),
        )?;
        app.press("ohos.permission.CAMERA · user_grant")?;
        app.wait_for("id:manifest/module/requestPermissions/0/name")?;
        app.press("id:manifest-abilities")?;
        app.press("id:add/module/abilities/0/skills")?;
        app.press("id:add/module/abilities/0/skills/0/uris")?;
        app.wait_for("id:manifest/module/abilities/0/skills/0/uris/0/scheme")?;
        app.press("id:manifest-requestPermissions")?;
        app.wait_for("id:manifest/module/requestPermissions/0/name")?;
        app.wait_for_gone(
            "ohos.permission.INTERNET · system_grant",
            Duration::from_secs(1),
        )?;
        app.press("id:manifest-abilities")?;
        app.wait_for("id:manifest/module/abilities/0/skills/0/uris/0/scheme")?;
        Ok(())
    }

    #[test]
    fn renaming_a_permission_rebinds_its_checkbox_to_the_new_index() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(980.), px(900.));
        let mut app = Headless::start(config).unwrap();
        let camera = "ohos.permission.CAMERA · user_grant";
        app.wait_for(camera)?;
        app.press(camera)?;
        app.wait_for("id:manifest/module/requestPermissions/0/name")?;
        app.type_text("id:manifest/module/requestPermissions/0/name", "_EDITED")?;
        app.press(camera)?;
        app.wait_for("id:manifest/module/requestPermissions/1/name")?;
        app.press(camera)?;
        app.wait_for_gone(
            "id:manifest/module/requestPermissions/1/name",
            Duration::from_secs(1),
        )?;
        app.wait_for("id:manifest/module/requestPermissions/0/name")
    }

    #[component]
    fn Syscap() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let form = Form {
            file: "syscap.json".into(),
            source: "{}".into(),
            kind: Kind::SysCap,
            data: serde_json::json!({"development":{"addedSysCaps":[]}}),
            catalog: Rc::new(ManifestCatalog {
                devices: vec!["phone".into()],
                ..Default::default()
            }),
            section: 0,
            revision: 0,
            search: String::new(),
        };
        state().set(State {
            form: Some(form.clone()),
            error: String::new(),
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| {
                    let data = &s.form.as_ref().unwrap().data;
                    format!(
                        "Devices {} caps {}",
                        data["devices"]["general"], data["development"]["addedSysCaps"]
                    )
                })
            }))
            .child(fields::body(form))
    }

    #[test]
    fn a_missing_devices_object_and_list_backspaces_update_the_draft() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Syscap>());
        config.viewport = nsh_engine::Size::new(px(980.), px(780.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("phone")?;
        app.press("phone")?;
        app.wait_for(r#"Devices ["phone"] caps []"#)?;
        app.type_text("id:manifest/development/addedSysCaps", "a, b")?;
        app.wait_for(r#"Devices ["phone"] caps ["a","b"]"#)?;
        app.press_key("backspace")?;
        app.wait_for(r#"Devices ["phone"] caps ["a"]"#)?;
        app.press_key("backspace")?;
        app.press_key("backspace")?;
        app.press_key("x")?;
        app.wait_for(r#"Devices ["phone"] caps ["ax"]"#)?;
        app.press("phone")?;
        app.wait_for(r#"Devices [] caps ["ax"]"#)
    }

    #[test]
    fn permission_reason_and_when_pickers_open_and_update_draft() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(980.), px(900.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:manifest-search")?;
        app.press("ohos.permission.CAMERA · user_grant")?;
        app.wait_for("id:manifest-picker-/module/requestPermissions/0/reason")?;
        app.press("id:manifest-picker-/module/requestPermissions/0/reason")?;
        app.wait_for("$string:camera_reason")?;
        app.press("$string:camera_reason")?;
        app.wait_for("draft reason=$string:camera_reason when=")?;
        app.press("id:add/module/requestPermissions/0/usedScene")?;
        app.wait_for("id:manifest-picker-/module/requestPermissions/0/usedScene/when")?;
        app.press("id:manifest-picker-/module/requestPermissions/0/usedScene/when")?;
        app.wait_for("always")?;
        app.press("always")?;
        app.wait_for("draft reason=$string:camera_reason when=always")
    }
}
