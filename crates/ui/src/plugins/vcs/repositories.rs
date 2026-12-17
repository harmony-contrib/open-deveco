//! The selected repository is shared by Commit and Log. Initialization
//! always names an explicit open folder and requires a second click.
use super::*;
use crate::{
    controls::{lucide_icon, menu_action, primary_button},
    icons::Lucide,
};
use nsh_base::{menu, theme};

pub(super) fn multiple() -> bool {
    let r = store::git::roots();
    r.repos.len() + r.plain.len() > 1 || r.selected != store::current_project_root()
}

pub(super) fn picker() -> AnyElement {
    let r = store::git::roots();
    let folder = r.selected.clone();
    let labels = r.repos.iter().chain(&r.plain).collect::<Vec<_>>();
    let name = folder.file_name().unwrap_or_default();
    let label = if labels
        .iter()
        .filter(|p| p.file_name() == Some(name))
        .count()
        > 1
    {
        folder.display().to_string()
    } else {
        name.to_string_lossy().into_owned()
    };
    let mut popup = menu()
        .offset(px(4.))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(220.))
                .rounded(px(5.))
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(26.))
                .max_w(px(196.))
                .px_2()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .tooltip(nsh_base::tooltip().child(panel::hint(SharedString::from(
                    folder.display().to_string(),
                ))))
                .child(lucide_icon(Lucide::Folder, 13., || color(theme().ring)))
                .child(
                    text(SharedString::from(label))
                        .truncate()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        );
    for path in labels {
        let root = path.clone();
        let label = if r.plain.contains(path) {
            format!("{} · {}", path.display(), nsh_core::t!("vcs.no_repo"))
        } else {
            path.display().to_string()
        };
        popup = popup.child(menu_action(SharedString::from(label), move || {
            store::git::select(root.clone());
        }));
    }
    popup
        .child(crate::controls::menu_divider())
        .child(menu_action(tr("vcs.attach"), store::attach_folders))
        .into_element()
}

pub(super) fn empty() -> AnyElement {
    dynamic(|| {
        let roots = store::git::roots();
        let mut area = view()
            .size_full()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_2();
        if !roots.ready {
            return area.child(text(tr("vcs.busy"))).into_element();
        }
        if let Some(error) = roots.error {
            return area
                .child(
                    text(SharedString::from(error))
                        .text_color(|| theme().destructive)
                        .text_size(px(12.)),
                )
                .child(secondary_button(tr("explorer.refresh"), store::git::rescan))
                .into_element();
        }
        if multiple() {
            area = area.child(picker());
        }
        let root = roots.selected;
        let confirm = signal(false);
        let busy = signal(false);
        let error = signal(String::new());
        let path = SharedString::from(root.display().to_string());
        let init = root.clone();
        area.child(
            text(tr("vcs.no_repo"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(move || {
                if confirm.get() {
                    nsh_core::t!("vcs.init_prompt")
                } else {
                    nsh_core::t!("vcs.init_info")
                }
            })
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
        .child(
            text(path)
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(when(
            move || !error.get().is_empty(),
            move || {
                text(move || error.get())
                    .text_color(|| theme().destructive)
                    .text_size(px(11.))
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    primary_button(
                        move || {
                            nsh_core::t!(if confirm.get() {
                                "vcs.confirm"
                            } else {
                                "vcs.init"
                            })
                        },
                        move || {
                            if !confirm.get_untracked() {
                                confirm.set(true);
                                return;
                            }
                            let current = store::git::roots();
                            if init != current.selected
                                || !current.plain.contains(&init)
                                || busy.get_untracked()
                            {
                                return;
                            }
                            busy.set(true);
                            let project = app_services().project;
                            let folder = init.clone();
                            let target = init.clone();
                            background_task(
                                move |_| project.git_init(&folder).map_err(|e| e.to_string()),
                                move |result| {
                                    if store::git::roots().selected != target {
                                        return;
                                    }
                                    busy.set(false);
                                    match result {
                                        Ok(()) => store::git::rescan(),
                                        Err(e) => error.set(e),
                                    }
                                },
                            );
                        },
                    )
                    .disabled(move || busy.get()),
                )
                .child(
                    secondary_button(
                        move || {
                            nsh_core::t!(if confirm.get() {
                                "modals.cancel"
                            } else {
                                "explorer.refresh"
                            })
                        },
                        move || {
                            if confirm.get_untracked() {
                                confirm.set(false)
                            } else {
                                store::git::rescan()
                            }
                        },
                    )
                    .disabled(move || busy.get()),
                ),
        )
        .into_element()
    })
    .into_element()
}
