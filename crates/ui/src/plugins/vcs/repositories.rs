//! The selected repository is shared by Commit and Log. Initialization
//! always names an explicit open folder and requires a second click.
use super::*;
use crate::{
    controls::{lucide_icon, menu_action, primary_button},
    icons::Lucide,
};
use nsh_base::{menu, theme};

// The opt-in is scoped to the exact roots visible at selection time.
// Attaching another folder cannot silently expand a pending operation.
#[derive(Clone, Default)]
struct Synchronized(Vec<PathBuf>);

pub(super) fn reset_sync() {
    crate::projects::local::<Synchronized>().set(Synchronized::default());
}

pub(super) fn multi_roots() -> bool {
    store::git::roots().repos.len() > 1
}

pub(super) fn enabled() -> bool {
    let roots = store::git::roots().repos;
    roots.len() > 1 && crate::projects::local::<Synchronized>().with(|s| s.0 == roots)
}

fn set_sync(value: bool) {
    if writing() {
        return;
    }
    if value && multi_roots() {
        crate::projects::local::<Synchronized>().set(Synchronized(store::git::roots().repos));
    } else {
        reset_sync();
    }
}

pub(super) fn has_staged() -> bool {
    enabled()
        && store::git::repository_status()
            .values()
            .any(|(_, count)| *count > 0)
}

fn alignment(
    roots: &[PathBuf],
    status: &std::collections::BTreeMap<PathBuf, (String, usize)>,
) -> &'static str {
    if roots.is_empty() || roots.iter().any(|r| !status.contains_key(r)) {
        return "sync_repos.unknown";
    }
    let first = &status[&roots[0]].0;
    if first.starts_with("HEAD (") || roots.iter().any(|r| status[r].0 != *first) {
        "sync_repos.diverged"
    } else {
        "sync_repos.aligned"
    }
}

pub(super) fn controls(folder: ElementRef, sync: ElementRef) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .w_full()
        .px_1()
        .child(
            view()
                .flex_row()
                .w_full()
                .items_center()
                .gap_1()
                .child(dynamic(move || picker_with_anchor(folder)))
                .child(dynamic(|| {
                    let roots = store::git::roots().repos;
                    let state = alignment(&roots, &store::git::repository_status());
                    text(SharedString::from(format!(
                        "{} · {}",
                        roots.len(),
                        nsh_core::t!(state)
                    )))
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(move || {
                        if state == "sync_repos.aligned" {
                            theme().muted_foreground
                        } else {
                            crate::theme::warning()
                        }
                    })
                })),
        )
        .child(
            nsh_base::checkbox()
                .element_ref(&sync)
                .test_id("sync-repositories")
                .checked(enabled)
                .accessibility_label(tr("sync_repos.all"))
                .disabled(|| crate::projects::local::<Window>().with(|w| w.busy) || index_busy())
                .on_change(|value: &bool| set_sync(*value))
                .h(px(23.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_2()
                .rounded(px(4.))
                .cursor_pointer()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .hover(|s| s.bg(|| theme().accent))
                .indicator(lucide_icon(
                    || {
                        if enabled() {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        }
                    },
                    15.,
                    || {
                        color(if enabled() {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    },
                ))
                .child(
                    text(tr("sync_repos.all"))
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                ),
        )
}

pub(super) fn multiple() -> bool {
    let r = store::git::roots();
    r.repos.len() + r.plain.len() > 1 || r.selected != store::current_project_root()
}

pub(super) fn picker() -> AnyElement {
    picker_with_anchor(element_ref())
}

fn picker_with_anchor(anchor: ElementRef) -> AnyElement {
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
    let status = store::git::repository_status();
    let sync = enabled();
    let label = if sync {
        format!("{} · {label}", nsh_core::t!("sync_repos.active"))
    } else {
        label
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
                .element_ref(&anchor)
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .label(SharedString::from(folder.display().to_string()))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(26.))
                .max_w(px(196.))
                .px_2()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    folder.display().to_string(),
                )))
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
        } else if let Some((branch, staged)) = status.get(path) {
            format!(
                "{} · {branch} · {} {staged}",
                path.display(),
                nsh_core::t!("sync_repos.staged")
            )
        } else {
            path.display().to_string()
        };
        let label = if *path == folder {
            format!("✓  {label}")
        } else {
            label
        };
        popup = popup.child(menu_action(SharedString::from(label), move || {
            store::git::select(root.clone());
        }));
    }
    if r.repos.len() > 1 {
        let toggle = format!(
            "{}{}",
            if sync { "✓  " } else { "" },
            nsh_core::t!("sync_repos.all")
        );
        popup = popup
            .child(crate::controls::menu_divider())
            .child(menu_action(SharedString::from(toggle), move || {
                set_sync(!sync)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alignment_distinguishes_detached_and_missing_branches() {
        let roots = vec![PathBuf::from("one"), PathBuf::from("two")];
        let mut status = std::collections::BTreeMap::new();
        status.insert(roots[0].clone(), ("main".into(), 1));
        assert_eq!(alignment(&roots, &status), "sync_repos.unknown");
        status.insert(roots[1].clone(), ("main".into(), 0));
        assert_eq!(alignment(&roots, &status), "sync_repos.aligned");
        status.insert(roots[1].clone(), ("dev".into(), 0));
        assert_eq!(alignment(&roots, &status), "sync_repos.diverged");
        for root in &roots {
            status.insert(root.clone(), ("HEAD (1234567)".into(), 0));
        }
        assert_eq!(alignment(&roots, &status), "sync_repos.diverged");
    }

    #[component]
    fn BranchScope() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: "/work/a".into(),
            repos: vec!["/work/a".into(), "/work/b".into()],
            ready: true,
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(controls(element_ref(), element_ref()))
            .child(text(|| if enabled() { "Linked" } else { "Single" }))
            .child(secondary_button("Attach repository", || {
                crate::projects::local::<store::git::Roots>()
                    .update(|r| r.repos.push("/work/c".into()));
            }))
    }

    #[test]
    fn attaching_a_repository_does_not_expand_sync_permissions() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<BranchScope>(),
        ))
        .unwrap();
        app.wait_for("Single")?;
        app.press("id:sync-repositories")?;
        app.wait_for("Linked")?;
        app.press("Attach repository")?;
        app.wait_for("Single")?;
        Ok(())
    }
}
