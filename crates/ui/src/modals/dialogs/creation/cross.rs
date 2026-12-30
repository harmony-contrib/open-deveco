//! ArkUI-X templates reuse the Stage wizard. A catalog or plugin template
//! cannot opt into invoking the cross-platform tools by sharing a display name.
use super::*;
use open_deveco_core::arkui_x::ArkUiXPlatforms;

const SOURCE: &str = "builtin:arkui-x";
const LIBRARY: &str = "arkui-x-library";

pub(super) fn templates() -> impl Iterator<Item = ProjectTemplateMeta> {
    [
        (
            "arkui-x-empty",
            "cross_wizard.empty",
            "cross_wizard.empty_hint",
            ProjectTemplateKind::EmptyAbility,
        ),
        (
            LIBRARY,
            "cross_wizard.library",
            "cross_wizard.library_hint",
            ProjectTemplateKind::EmptyAbility,
        ),
        (
            "arkui-x-cpp",
            "cross_wizard.cpp",
            "cross_wizard.cpp_hint",
            ProjectTemplateKind::NativeCpp,
        ),
    ]
    .into_iter()
    .map(|(id, title, hint, template)| ProjectTemplateMeta {
        id: id.into(),
        name: nsh_core::t!(title),
        description: nsh_core::t!(hint),
        template,
        devices: vec![ProjectDevice::Phone],
        source: SOURCE.into(),
        greeting: None,
    })
}

pub(super) fn is_cross(item: &ProjectTemplateMeta) -> bool {
    item.source == SOURCE
}

pub(super) fn select(draft: &mut Draft, item: &ProjectTemplateMeta) {
    let options = &mut draft.config.options;
    if is_cross(item) {
        if options.arkui_x.is_none() {
            draft.original = Some((options.module_name.clone(), options.device_types.clone()));
        }
        if draft
            .sdk
            .iter()
            .any(|v| v.version == options.compatible_sdk && v.api < 10)
        {
            options.compatible_sdk.clone_from(&options.compile_sdk);
        }
        options.device_types = vec![ProjectDevice::Phone];
        options.arkui_x = Some(ArkUiXPlatforms {
            library: item.id == LIBRARY,
            ..options.arkui_x.unwrap_or_default()
        });
    } else {
        options.arkui_x = None;
        if let Some((module, devices)) = draft.original.take() {
            options.module_name = module;
            options.device_types = devices;
        }
    }
}

fn platform(android: bool) -> impl IntoElement {
    crate::controls::state_checkbox(
        move || {
            if android {
                "Android".into()
            } else {
                "iOS".into()
            }
        },
        move || {
            if draft().with(|s| {
                s.config
                    .options
                    .arkui_x
                    .is_some_and(|p| if android { p.android } else { p.ios })
            }) {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        move || {
            draft().with(|s| {
                s.config
                    .options
                    .arkui_x
                    .is_none_or(|p| if android { !p.ios } else { !p.android })
            })
        },
        move |on| {
            edit(|c| {
                if let Some(p) = &mut c.options.arkui_x {
                    if android {
                        p.android = on || !p.ios;
                    } else {
                        p.ios = on || !p.android;
                    }
                }
            })
        },
    )
}

pub(super) fn platforms() -> impl IntoElement {
    form_row(
        "cross_wizard.platforms",
        view()
            .w_full()
            .flex_row()
            .gap_4()
            .child(platform(true))
            .child(platform(false)),
    )
}

pub(super) fn requires_sdk() -> bool {
    draft().with(|s| s.config.options.arkui_x.is_some()) && !store::arkui_x::ready()
}

pub(super) fn sdk_hint() -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            view()
                .w(px(16.))
                .h(px(16.))
                .rounded_full()
                .items_center()
                .justify_center()
                .bg(|| theme().destructive)
                .child(
                    text("!")
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(|| theme().primary_foreground),
                ),
        )
        .child(text(tr("cross_wizard.missing")).text_size(px(13.)))
        .child(
            button()
                .test_id("wizard-arkui-x-sdk")
                .on_press(store::arkui_x::open_settings)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(
                    text(tr("cross_wizard.configure"))
                        .text_size(px(13.))
                        .text_color(crate::theme::link),
                ),
        )
}

pub(super) fn progress() -> impl IntoElement {
    view()
        .test_id("wizard-creating")
        .flex_1()
        .w_full()
        .flex_row()
        .gap_2()
        .items_center()
        .justify_center()
        .child(lucide_icon(Lucide::LoaderCircle, 18., || {
            color(theme().muted_foreground)
        }))
        .child(text(tr("cross_wizard.creating")).text_size(px(13.)))
}

pub(super) fn create(d: Draft) {
    let project = app_services().project;
    let tools = store::current_toolchain().arkui_x;
    let cancel = d.cancel;
    let state = draft();
    state.update(|s| {
        s.creating = true;
        s.error = None;
    });
    spawn(async move {
        let token = cancel.clone();
        let result = blocking(move || project.create_arkui_x(&d.config, &tools, &token)).await;
        // Closing and reopening creates a new wizard with its own cancellation
        // token. A late response must not dismiss that wizard or open a project.
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let message = match result {
            Ok(Ok(info)) => {
                store::close_new_project_modal();
                if let Err(error) = store::trust::trust_folders(std::slice::from_ref(&info.root)) {
                    log::warn!("Could not record created project trust: {error}");
                }
                store::import_and_open_project(info.root);
                return;
            }
            Ok(Err(e)) => e.to_string(),
            Err(e) => e.to_string(),
        };
        state.update(|s| {
            s.creating = false;
            s.error = Some(message);
        });
    });
}
