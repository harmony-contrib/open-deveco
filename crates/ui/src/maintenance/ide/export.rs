//! The chooser changes only the destination. OK commits the reviewed groups.
use super::*;
use crate::controls::{icon_button, text_field};

fn browse() {
    if action() != Some(Action::Export) || busy() {
        return;
    }
    let (generation, path) = dialog().with_untracked(|s| {
        (
            s.generation,
            s.plan.as_ref().and_then(|plan| plan.path.clone()),
        )
    });
    let mut picker = SaveDialog::new()
        .title(nsh_core::t!("ide_maintenance.export_title"))
        .filter(FileFilter::new("ZIP / JSON", ["zip", "json"]));
    if let Some(path) = path {
        if let Some(directory) = path.parent().filter(|path| path.is_absolute()) {
            picker = picker.directory(directory);
        }
        if let Some(filename) = path.file_name().and_then(|name| name.to_str()) {
            picker = picker.file_name(filename);
        }
    }
    edit(|p| p.busy = true);
    spawn(async move {
        let target = pick_save_path(picker).await;
        if !current(generation) {
            return;
        }
        match target {
            Ok(target) => edit(|plan| {
                plan.busy = false;
                if let Some(path) = target {
                    plan.path = Some(path);
                    plan.error = None;
                }
            }),
            Err(error) => fail(error),
        }
    });
}

pub(super) fn target() -> impl IntoElement {
    nsh_core::element::on_key_with(
        "shift+enter",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        },
        |_| browse(),
    );
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr("ide_maintenance.destination")).text_size(px(12.)))
        .child(
            text_field()
                .test_id("ide-export-target")
                .auto_focus(true)
                .flex_1()
                .disabled(busy)
                .value(|| {
                    dialog().with(|s| {
                        s.plan
                            .as_ref()
                            .and_then(|p| p.path.as_ref())
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    })
                })
                .on_change(|value: &str| {
                    edit(|plan| {
                        plan.path = Some(value.into());
                        plan.error = None;
                    })
                })
                .on_submit(|_: &str| apply()),
        )
        .child(
            icon_button(
                Lucide::FolderOpen,
                tr("ide_maintenance.browse"),
                || false,
                browse,
            )
            .disabled(busy)
            .test_id("ide-export-browse"),
        )
}

pub(super) fn selection() -> impl IntoElement {
    view().flex_row().items_center().gap_1().children(
        [
            ("menu.select_all", Some(true)),
            ("ide_maintenance.select_none", Some(false)),
            ("ide_maintenance.invert", None),
        ]
        .map(|(key, set)| {
            secondary_button(tr(key), move || {
                edit(|p| {
                    let available = p.available();
                    for (i, selected) in p.selected.iter_mut().enumerate() {
                        *selected = available[i] && set.unwrap_or(!*selected);
                    }
                });
            })
            .px_2()
            .disabled(busy)
        }),
    )
}

pub(super) fn write(path: Option<PathBuf>, settings: PortableIdeSettings) {
    let Some(path) = path.filter(|p| p.is_absolute()) else {
        fail(nsh_core::t!("ide_maintenance.absolute"));
        return;
    };
    edit(|p| {
        p.busy = true;
        p.error = None;
    });
    let generation = dialog().with_untracked(|s| s.generation);
    let project = app_services().project;
    let file = path.clone();
    plugins::background_task(
        move |_| {
            project
                .write_ide_settings(&file, &settings)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if !current(generation) {
                return;
            }
            match result {
                Ok(()) => {
                    close();
                    show(Notice::Message(
                        "ide_maintenance.export_title",
                        nsh_core::t!("ide_maintenance.exported", path = path.display()),
                    ));
                }
                Err(e) => fail(e),
            }
        },
    );
}
