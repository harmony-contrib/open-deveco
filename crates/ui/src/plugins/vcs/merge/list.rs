//! Native conflict table. Only the selected entry needs a stage preview.
use super::*;
use crate::controls::{item_background, item_color, lucide_icon, option_checkbox};

fn status(pair: &str, i: usize) -> &'static str {
    match pair.as_bytes().get(i) {
        Some(b'A') => "merge_view.added",
        Some(b'D') => "merge_view.deleted",
        Some(b'U') if pair.contains('A') => "vcs.absent",
        Some(b'U') => "merge_view.modified",
        _ => "vcs.absent",
    }
}

fn summary(b: &vcs::BinaryConflict) -> View {
    let mut row = view().flex_row().w_full().h(px(64.)).items_center().gap_3();
    for (label, side) in [
        ("merge_view.yours", &b.ours),
        ("merge_view.theirs", &b.theirs),
    ] {
        let mut part = view()
            .flex_1()
            .min_w(px(0.))
            .flex_row()
            .items_center()
            .gap_2();
        if let Some(img) = side.as_ref().and_then(|v| v.image.as_ref()) {
            let scale = 56.0 / img.width.max(img.height) as f32;
            part = part.child(
                image(nsh_core::element::ImageSrc::rgba(
                    img.preview_width,
                    img.preview_height,
                    img.rgba.clone(),
                ))
                .w(px(scale * img.width as f32))
                .h(px(scale * img.height as f32)),
            );
        }
        let detail = side
            .as_ref()
            .map(binary::detail)
            .unwrap_or_else(|| nsh_core::t!("vcs.absent"));
        row = row.child(
            part.child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_col()
                    .child(
                        text(tr(label))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(detail)
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    ),
            ),
        );
    }
    row
}

fn note(value: SharedString, error: bool) -> AnyElement {
    text(value)
        .w_full()
        .px_2()
        .py_1()
        .text_size(px(12.))
        .text_color(move || {
            if error {
                theme().destructive
            } else {
                theme().muted_foreground
            }
        })
        .into_element()
}

type Preview = Signal<Option<Result<Arc<MergeDocument>, String>>>;

fn preview(
    root: PathBuf,
    generation: u64,
    files: Arc<Vec<VcsChange>>,
    selected: Signal<usize>,
    preview: Preview,
) -> AnyElement {
    let i = selected.get();
    let path = files[i].path.clone();
    let project = app_services().project;
    // The selection owns this task. Changing rows or dismissing the modal
    // prevents a late response from replacing the currently displayed data.
    spawn(async move {
        let result = blocking(move || {
            project.git_vcs(
                &root,
                &Request {
                    generation,
                    provider: String::new(),
                    git: None,
                    confirmation: None,
                    operation: Operation::MergeEditor { path },
                },
            )
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|answer| answer.map_err(|e| e.to_string()))
        .and_then(|answer| {
            if let Response::MergeEditor(doc) = answer {
                Ok(doc)
            } else {
                Err(nsh_core::t!("failures.git_expired"))
            }
        });
        if selected.get_untracked() == i {
            preview.set(Some(result));
        }
    });
    dynamic(move || {
        preview.with(|result| match result {
            Some(Err(e)) => note(SharedString::from(e.clone()), true),
            Some(Ok(doc)) => doc
                .binary
                .as_ref()
                .map(|b| summary(b).into_element())
                .unwrap_or_else(|| view().into_element()),
            None => note(tr("vcs.busy")(), false),
        })
    })
    .into_element()
}

fn path_parts(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn cell(label: impl IntoReactive<SharedString>) -> View {
    view()
        .w(px(144.))
        .min_w(px(0.))
        .px_2()
        .child(text(label).text_size(px(12.)).truncate())
}

pub(crate) fn conflicts() -> AnyElement {
    let visible = crate::projects::local::<List>();
    let close = move || visible.set(List(false));
    crate::modals::dismiss_on_escape(close);
    // Status updates may reorder the paths while the dialog is open.
    let path = signal(None::<String>);
    let grouped = signal(false);
    let closed = signal(std::collections::BTreeSet::<String>::new());
    dynamic(move || table(path, grouped, closed, close)).into_element()
}

fn table(
    path: Signal<Option<String>>,
    grouped: Signal<bool>,
    closed: Signal<std::collections::BTreeSet<String>>,
    close: impl Fn() + Copy + 'static,
) -> AnyElement {
    let window = crate::projects::local::<Window>().get();
    let files = Arc::new(
        window
            .changes
            .iter()
            .filter(|c| c.status == ChangeKind::Conflicted)
            .cloned()
            .collect::<Vec<_>>(),
    );
    let initial = path
        .with_untracked(|p| files.iter().position(|f| Some(&f.path) == p.as_ref()))
        .unwrap_or(0);
    let selected = signal(initial);
    let source = stored(files.clone());
    if let Some(file) = files.get(initial) {
        path.set(Some(file.path.clone()));
    }
    let order = computed(move || {
        source.with(|files| {
            let mut indices: Vec<_> = (0..files.len()).collect();
            if grouped.get() {
                indices.sort_by_key(|&i| path_parts(&files[i].path));
            }
            indices
        })
    });
    let shown = computed(move || {
        order.with(|order| {
            source.with(|files| {
                order
                    .iter()
                    .copied()
                    .filter(|&i| {
                        !grouped.get()
                            || !closed.with(|set| set.contains(path_parts(&files[i].path).0))
                    })
                    .collect::<Vec<_>>()
            })
        })
    });
    let anchor = element_ref();
    let result: Preview = signal(None);
    let disabled = window.busy || files.is_empty();
    let pick = move |i: usize| {
        if selected.get_untracked() != i {
            result.set(None);
            path.set(source.with(|files| files.get(i).map(|f| f.path.clone())));
            selected.set(i);
        }
    };
    let unavailable = move || disabled || writing() || shown.with(Vec::is_empty);
    effect(move || {
        let indices = shown.get();
        if !indices.contains(&selected.get_untracked())
            && let Some(&first) = indices.first()
        {
            pick(first);
        }
    });
    let open = {
        let files = files.clone();
        move || {
            if unavailable() {
                return;
            }
            let Some(c) = files.get(selected.get_untracked()) else {
                return;
            };
            run(Operation::MergeEditor {
                path: c.path.clone(),
            });
            close();
        }
    };
    let mut table = view().w_full().flex_col();
    if window.busy {
        table = table.child(note(tr("vcs.busy")(), false));
    } else if let Some(error) = window.error {
        table = table.child(note(SharedString::from(error), true));
    } else if files.is_empty() {
        table = table.child(note(tr("vcs.no_conflicts")(), false));
    }
    if !disabled {
        let files = files.clone();
        let open = open.clone();
        table = table.child(dynamic(move || {
            let mut rows = view().w_full().flex_col();
            let group = grouped.get();
            let mut last = None;
            for i in order.get() {
                let c = &files[i];
                let (dir, file) = path_parts(&c.path);
                if group && last != Some(dir) && !dir.is_empty() {
                    let folder = dir.to_owned();
                    let expanded = !closed.with(|set| set.contains(dir));
                    rows = rows.child(
                        crate::controls::button()
                            .h(px(24.))
                            .px_2()
                            .w_full()
                            .flex_row()
                            .gap_1()
                            .items_center()
                            .test_id(&format!("merge-folder-{dir}"))
                            .expanded(Some(expanded))
                            .hover(|s| s.bg(|| theme().accent))
                            .on_press(move || {
                                closed.update(|set| {
                                    if !set.remove(&folder) {
                                        set.insert(folder.clone());
                                    }
                                })
                            })
                            .child(lucide_icon(
                                if expanded {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                },
                                12.,
                                || color(theme().muted_foreground),
                            ))
                            .child(
                                text(dir.to_owned())
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    );
                    last = Some(dir);
                }
                if group && closed.with(|set| set.contains(dir)) {
                    continue;
                }
                let active = move || selected.get() == i;
                let row = element_ref();
                effect(move || {
                    if active() {
                        row.reveal(Default::default());
                    }
                });
                let icon = crate::icons::file_icon_for_path(file, None);
                let show = open.clone();
                rows = rows.child(
                    view()
                        .test_id(&format!("merge-file-{i}"))
                        .element_ref(&row)
                        .focusable(false)
                        .role(AccessibilityRole::TreeItem)
                        .accessibility_state(move || AccessibilityState {
                            selected: active(),
                            ..Default::default()
                        })
                        .w_full()
                        .h(px(24.))
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .bg(move || item_background(active(), false))
                        .hover(move |s| s.bg(move || item_background(active(), true)))
                        .text_color(move || {
                            if active() {
                                item_color(true)
                            } else {
                                theme().foreground
                            }
                        })
                        .on_press(move |event: &PressEvent| {
                            anchor.focus();
                            pick(i);
                            if event.clicks > 1 {
                                show();
                            }
                        })
                        .child(
                            view()
                                .flex_row()
                                .flex_1()
                                .min_w(px(0.))
                                .pl(px(if group { 22. } else { 8. }))
                                .gap_1()
                                .items_center()
                                .child(lucide_icon(icon.glyph, 14., move || {
                                    color(icon.tone.color())
                                }))
                                .child(text(file.to_owned()).text_size(px(12.)).truncate())
                                .child(
                                    text(if group { String::new() } else { dir.to_owned() })
                                        .text_size(px(11.))
                                        .text_color(move || item_color(active()))
                                        .truncate(),
                                ),
                        )
                        .child(cell(tr(status(&c.message, 0))))
                        .child(cell(tr(status(&c.message, 1)))),
                );
            }
            rows.into_element()
        }));
    }
    let accept = |label, side: FileSide| {
        let files = files.clone();
        let owner = crate::plugins::app_owner();
        secondary_button(tr(label), move || {
            owner.run(|| {
                if unavailable() {
                    return;
                }
                let Some(c) = files.get(selected.get_untracked()) else {
                    return;
                };
                // Bind to the displayed versions. SaveResolution rechecks both
                // the index stages and the working file before applying.
                if let Some(Ok(doc)) = result.get_untracked() {
                    load(&doc);
                    review_resolution(side.resolution(c.path.clone(), doc));
                } else {
                    submit(
                        Operation::MergeEditor {
                            path: c.path.clone(),
                        },
                        Intent::Accept(side),
                    );
                }
                close();
            })
        })
        .w_full()
        .disabled(unavailable)
    };
    let branch = match window.sidebar.as_deref() {
        Some(Response::Status { branch, .. }) => branch.clone(),
        _ => store::git_branch().unwrap_or_default(),
    };
    let mut ours = nsh_core::t!("merge_view.yours");
    if !branch.is_empty() {
        ours.push_str(&format!(" ({branch})"));
    }
    let head = view()
        .h(px(25.))
        .w_full()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar)
        .child(
            text(tr("merge_view.name"))
                .px_2()
                .text_size(px(12.))
                .flex_1(),
        )
        .child(cell(ours))
        .child(cell(tr("merge_view.theirs")));
    let mut left = view().flex_1().min_w(px(0.)).flex_col().gap_2().child(
        view()
            .h(px(326.))
            .w_full()
            .flex_col()
            .border_1()
            .border_color(|| theme().border)
            .child(head)
            .child(scroll().flex_1().min_h(px(0.)).w_full().child(table))
            .element_ref(&anchor)
            .focusable(true),
    );
    if !disabled
        && let Some(root) = window.root
        && window.provider.as_ref().is_some_and(|p| p.id.is_empty())
    {
        let files = files.clone();
        left = left.child(dynamic(move || {
            preview(
                root.clone(),
                window.generation,
                files.clone(),
                selected,
                result,
            )
        }));
    }
    let open_key = open.clone();
    panel::list_keys(anchor, move |key| {
        if unavailable() {
            return;
        }
        if key == "enter" {
            open_key();
            return;
        }
        let indices = shown.get_untracked();
        let current = indices
            .iter()
            .position(|&i| i == selected.get_untracked())
            .unwrap_or(0);
        if let Some(next) = panel::destination(key, current, indices.len()) {
            pick(indices[next]);
        }
    });
    left = left.child(option_checkbox(
        "merge_view.group",
        move || grouped.get(),
        move |v| grouped.set(v),
    ));
    left = left.child(
        secondary_button(tr("merge_view.apply_non_conflicting"), move || {
            if unavailable() {
                return;
            }
            close();
            store::git::show();
            run(Operation::Workflow(vcs::Workflow::ResolveNonConflicting));
        })
        .test_id("merge-apply-non-conflicting")
        .w_full()
        .disabled(unavailable),
    );
    crate::controls::modal_backdrop(
        tr("merge_view.conflicts"),
        crate::controls::modal_shell(785.)
            .text_color(|| theme().foreground)
            .child(
                text(tr("merge_view.conflicts"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                view()
                    .flex_row()
                    .w_full()
                    .gap_3()
                    .min_h(px(0.))
                    .child(left)
                    .child(
                        view()
                            .w(px(137.))
                            .flex_col()
                            .gap_2()
                            .child(accept("vcs.accept_yours", FileSide::Yours))
                            .child(accept("vcs.accept_theirs", FileSide::Theirs))
                            .child(
                                primary_button(tr("vcs.manual"), open)
                                    .w_full()
                                    .disabled(unavailable),
                            ),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .w_full()
                    .justify_end()
                    .child(secondary_button(tr("modals.close"), close)),
            ),
    )
    .into_element()
}

#[test]
fn porcelain_pairs_label_each_side_independently() {
    assert_eq!(status("DU", 0), "merge_view.deleted");
    assert_eq!(status("DU", 1), "merge_view.modified");
    assert_eq!(status("AU", 0), "merge_view.added");
    assert_eq!(status("AU", 1), "vcs.absent");
    assert_eq!(status("AA", 1), "merge_view.added");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn ConflictListHarness() -> impl IntoElement {
        untracked(|| {
            crate::projects::test_scope();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::theme::apply_ide_theme();
            crate::plugins::initialize();
        });
        let changes = ["z/c.ets", "a/b.ets", "a/a.ets"].map(|path| VcsChange {
            path: path.into(),
            status: ChangeKind::Conflicted,
            previous: None,
            staged: false,
            message: "UU".into(),
        });
        let window = crate::projects::local::<Window>();
        nsh_core::element::on_key_with("f5", Default::default(), move |_| {
            window.update(|w| Arc::make_mut(&mut w.changes).reverse());
        });
        // As in the workspace, status arrives after the root has mounted.
        // Never write the Window from the same root render that reads it.
        view()
            .size_full()
            .child(secondary_button("Show conflicts", move || {
                window.update(|w| w.changes = Arc::new(changes.clone().into()));
                show_conflicts();
            }))
            .child(when(listing, super::conflicts))
    }

    #[test]
    fn grouped_navigation_follows_visible_paths_across_status_refresh() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConflictListHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(1100.), px(760.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Show conflicts")?;
        app.press("Show conflicts")?;
        app.wait_for("id:merge-file-0")?;
        app.press("Group files by directory")?;
        app.press("id:merge-file-2")?;
        app.press_key("down")?;
        assert!(app.screen().selected("id:merge-file-1")?);
        app.press_key("down")?;
        assert!(app.screen().selected("id:merge-file-0")?);
        app.press("id:merge-folder-a")?;
        assert!(!app.screen().matches("id:merge-file-2")?);
        app.press_key("f5")?;
        app.wait_for("id:merge-file-2")?;
        assert!(app.screen().selected("id:merge-file-2")?);
        assert!(!app.screen().matches("id:merge-file-0")?);
        app.press("id:merge-folder-a")?;
        app.wait_for("id:merge-file-0")
    }
}
