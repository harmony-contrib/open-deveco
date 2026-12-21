use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};

const PAGE: usize = 8;

pub(super) fn choose(file: Option<PathBuf>) {
    if busy() {
        return;
    }
    let Some((root, directory, q, id)) = state().with_untracked(|m| {
        Some((
            m.root.clone()?,
            m.catalog.directories.get(m.directory)?.clone(),
            target(m),
            m.generation,
        ))
    }) else {
        return;
    };
    let service = app_services().project;
    let current = move |root: &Path| {
        store::current_project_root() == root && state().with_untracked(|m| m.generation == id)
    };
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let selected = if let Some(asset) = file.as_ref() {
                let name = asset
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                pick_save_path(
                    SaveDialog::new()
                        .file_name(name)
                        .title(nsh_core::t!("resource_tools.export")),
                )
                .await
            } else {
                pick_paths(
                    OpenDialog::files()
                        .title(nsh_core::t!("resource_tools.import"))
                        .filter(FileFilter::new(
                            "PNG / JPEG / GIF / WebP / SVG",
                            ["png", "jpeg", "jpg", "gif", "webp", "svg"],
                        )),
                )
                .await
                .map(|paths| paths.and_then(|p| p.into_iter().next()))
            };
            if !current(&root) {
                return;
            }
            let path = match selected {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => {
                    state().update(|m| m.message = e.to_string());
                    return;
                }
            };
            if store::has_dirty_path(|p| p == path || file.as_deref() == Some(p)) {
                state().update(|m| m.message = nsh_core::t!("lookup.dirty"));
                return;
            }
            let dir = root.clone();
            state().update(|m| {
                m.busy = true;
                m.message.clear()
            });
            crate::plugins::background_task(
                move |_| match file {
                    Some(asset) => service
                        .export_resource_media(&dir, &asset, &path)
                        .map(|()| None)
                        .map_err(|e| e.to_string()),
                    None => service
                        .import_resource_media(&dir, &directory, &q, &path)
                        .map(Some)
                        .map_err(|e| e.to_string()),
                },
                move |result| {
                    if !current(&root) {
                        return;
                    }
                    match result {
                        Ok(Some(imported)) => {
                            store::files_written(std::slice::from_ref(&imported));
                            state().update(|m| {
                                m.page = 0;
                                m.filter.clear();
                                m.unused = false;
                            });
                            load()
                        }
                        Ok(None) => {
                            state().update(|m| m.busy = false);
                            store::set_status_custom(nsh_core::t!("resource_tools.exported"));
                        }
                        Err(error) => state().update(|m| {
                            m.busy = false;
                            m.message = error
                        }),
                    }
                },
            );
        });
    });
}

fn target(m: &Manager) -> String {
    if m.target.is_empty() {
        "base".into()
    } else {
        m.target.clone()
    }
}

pub(super) fn grid(m: &Manager, images: &[(ResourceEntry, usize)]) -> View {
    let choices = m
        .catalog
        .qualifiers
        .iter()
        .map(|q| {
            let name = q.clone();
            menu_action(q.clone(), move || {
                state().update(|m| m.target = name.clone())
            })
            .disabled(busy)
            .into_element()
        })
        .collect();
    let mut body = view().w_full().flex_col().gap_1().child(
        row()
            .flex_wrap()
            .child(config_menu(
                Lucide::Folder,
                || state().with(|m| target(m).into()),
                || px(100.),
                choices,
            ))
            .child(
                secondary_button(tr("resource_tools.import"), || choose(None))
                    .test_id("resource.import")
                    .disabled(|| busy() || state().with(|m| m.catalog.directories.is_empty())),
            ),
    );
    let pages = images.len().div_ceil(PAGE);
    if pages == 0 {
        return body.child(note(tr("explorer.no_resources")));
    }
    let page = m.page.min(pages - 1);
    if pages > 1 {
        body = body.child(
            row()
                .child(
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("resource_tools.prev"),
                        || false,
                        move || state().update(|m| m.page = page.saturating_sub(1)),
                    )
                    .test_id("resource.media.previous")
                    .disabled(move || page == 0),
                )
                .child(note(format!("{} / {pages}", page + 1)))
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("resource_tools.next"),
                        || false,
                        move || state().update(|m| m.page = page + 1),
                    )
                    .test_id("resource.media.next")
                    .disabled(move || page + 1 == pages),
                ),
        );
    }
    let mut grid = row().flex_wrap().test_id("resource.media.grid");
    let mut batch = Vec::new();
    for (sample, count) in images.iter().skip(page * PAGE).take(PAGE) {
        let src = signal(None::<ImageSrc>);
        let failed = signal(false);
        let name = sample.name.clone();
        batch.push((sample.file_path.clone(), src, failed));
        grid = grid.child(
            button()
                .test_id(&format!("resource.tile:{name}"))
                .accessibility_label(SharedString::from(name.clone()))
                .w(px(88.))
                .flex_col()
                .gap_1()
                .items_center()
                .p_1()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().sidebar_accent))
                .on_press(move || {
                    state().update(|m| m.selection = Some(("media".into(), name.clone())))
                })
                .child(
                    view()
                        .w(px(80.))
                        .h(px(60.))
                        .items_center()
                        .justify_center()
                        .bg(|| theme().muted)
                        .child(dynamic(move || match src.get() {
                            Some(i) => image(i)
                                .w(px(80.))
                                .h(px(60.))
                                .object_fit(nsh_core::ResizeMode::Contain)
                                .into_element(),
                            None if failed.get() => {
                                crate::controls::lucide_icon(Lucide::FileCode, 20., || {
                                    color(theme().muted_foreground)
                                })
                                .into_element()
                            }
                            _ => note("…").into_element(),
                        })),
                )
                .child(text(sample.name.clone()).w_full().truncate())
                .child(note(format!("{} · {count}", sample.qualifier))),
        );
    }
    // This job belongs to the visible page. Changing pages drops the owner and
    // stops the loop, so there is at most one in-flight decode per mounted grid.
    let service = app_services().project;
    let root = store::current_project_root();
    spawn(async move {
        for (path, src, failed) in batch {
            let service = service.clone();
            let root = root.clone();
            match blocking(move || service.resource_thumbnail(&root, &path)).await {
                Ok(Ok(t)) => src.set(Some(ImageSrc::rgba(t.width, t.height, t.rgba))),
                _ => failed.set(true),
            }
        }
    });
    body.child(grid)
}
