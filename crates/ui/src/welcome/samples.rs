//! Sample selection and import. All access to upstream sources goes through ProjectService.
use super::*;
use crate::controls::button;
use crate::controls::{primary_button, scope_chip, secondary_button, text_field};
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::SampleProject as Sample;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const CATEGORIES: [&str; 9] = [
    "all",
    "ui",
    "media",
    "distributed",
    "atomic",
    "native",
    "rust",
    "cangjie",
    "other",
];
const PAGE: usize = 24;
#[derive(Clone, Default)]
struct Browser {
    open: bool,
    location: bool,
    loading: bool,
    reading: bool,
    query: String,
    category: usize,
    extra: usize,
    items: Arc<Vec<Sample>>,
    selected: Option<Sample>,
    parent: String,
    readme: Arc<String>,
    error: String,
    token: Option<Arc<AtomicBool>>,
}
fn state() -> Signal<Browser> {
    crate::projects::local()
}
pub(crate) fn visible() -> bool {
    state().with(|s| s.open)
}
fn busy() -> bool {
    state().with(|s| s.token.is_some())
}
pub(crate) fn open() {
    state().update(|s| s.open = true)
}
fn close() {
    state().update(|s| {
        if let Some(token) = s.token.take() {
            token.store(true, Ordering::Release);
        }
        s.open = false;
        s.location = false;
        s.error.clear();
    });
}
fn load(refresh: bool) {
    if state().with_untracked(|s| s.loading || (!refresh && !s.items.is_empty())) {
        return;
    }
    state().update(|s| {
        s.loading = true;
        s.error.clear()
    });
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| project.samples(refresh).map_err(|e| e.to_string()),
        |result| {
            state().update(|s| {
                s.loading = false;
                match result {
                    Ok(rows) => {
                        s.items = Arc::new(rows);
                        select_first(s)
                    }
                    Err(e) => s.error = e,
                }
            })
        },
    );
}
fn matches(s: &Browser) -> Vec<Sample> {
    let cat = CATEGORIES[s.category];
    let query = s.query.trim().to_lowercase();
    s.items
        .iter()
        .filter(|r| {
            (s.category == 0 || r.category == cat)
                && (query.is_empty()
                    || [&r.name, &r.path, &r.repository, &r.category]
                        .into_iter()
                        .chain(r.tags.iter())
                        .any(|v| v.to_lowercase().contains(&query)))
        })
        .cloned()
        .collect()
}
fn select_first(s: &mut Browser) {
    s.extra = 0;
    s.selected = matches(s).into_iter().next();
    s.readme = Arc::default();
    s.reading = false;
}
fn read() {
    let Some(sample) = state().with_untracked(|s| s.selected.clone()) else {
        return;
    };
    let project = app_services().project;
    let target = sample.clone();
    state().update(|s| {
        s.reading = true;
        s.error.clear()
    });
    crate::plugins::background_task(
        move |_| project.sample_readme(&sample).map_err(|e| e.to_string()),
        move |result| {
            state().update(|s| {
                if s.selected.as_ref() != Some(&target) {
                    return;
                }
                s.reading = false;
                match result {
                    Ok(text) => s.readme = Arc::new(text),
                    Err(e) => s.error = e,
                }
            })
        },
    );
}
fn browse() {
    if let Some(home) = app_services().project.project_directory() {
        crate::modals::folders::choose(home.to_owned(), Some(|p| state().update(|s| s.parent = p)));
        return;
    }
    spawn(async move {
        match pick_paths(OpenDialog::folders().title(nsh_core::t!("samples.choose"))).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.first() {
                    state().update(|s| s.parent = path.to_string_lossy().into_owned())
                }
            }
            Ok(None) => {}
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
fn finish() {
    if busy() {
        return;
    }
    let (Some(sample), dir) =
        state().with_untracked(|s| (s.selected.clone(), s.parent.trim().to_owned()))
    else {
        return;
    };
    if dir.is_empty() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state().update(|s| {
        s.token = Some(cancel.clone());
        s.error.clear();
    });
    let job = cancel.clone();
    let invalid = nsh_core::t!("samples.invalid");
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| {
            project
                .clone_sample(&sample, &PathBuf::from(dir), &job)
                .map_err(|e| match e {
                    open_deveco_core::CoreError::InvalidInput(_) => invalid,
                    error => error.to_string(),
                })
        },
        move |result| {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            state().update(|s| s.token = None);
            match result {
                Ok(path) => {
                    close();
                    crate::projects::local::<HelpPage>().set(HelpPage::Closed);
                    store::import_and_open_project(path);
                }
                Err(e) => state().update(|s| s.error = e),
            }
        },
    );
}
fn next() {
    if state().with_untracked(|s| s.selected.is_none()) {
        return;
    }
    state().update(|s| {
        s.open = true;
        s.location = true;
        s.error.clear();
    });
}
fn picker() -> impl IntoElement {
    let rows = computed(|| state().with(matches));
    let selected = computed(|| state().with(|s| s.selected.clone()));
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .items_center()
                .child(
                    text(tr("samples.select"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .flex_1(),
                )
                .child(
                    secondary_button(tr("samples.update"), || load(true))
                        .disabled(|| state().with(|s| s.loading)),
                ),
        )
        .child(
            text_field()
                .w_full()
                .placeholder(tr_string("samples.search"))
                .on_submit(|_: &str| next())
                .value(|| state().with(|s| s.query.clone()))
                .on_change(|query: &str| {
                    state().update(|s| {
                        s.query = query.into();
                        select_first(s)
                    })
                }),
        )
        .child(view().w_full().flex_row().flex_wrap().gap_1().children(
            CATEGORIES.into_iter().enumerate().map(|(i, key)| {
                let label = match key {
                    "all" => "samples.all",
                    "ui" => "samples.ui",
                    "media" => "samples.media",
                    "distributed" => "samples.distributed",
                    "atomic" => "samples.atomic",
                    "native" => "samples.native",
                    "rust" => "samples.rust",
                    "cangjie" => "samples.cangjie",
                    _ => "samples.other",
                };
                scope_chip(
                    tr(label),
                    move || state().with(|s| s.category == i),
                    move || {
                        state().update(|s| {
                            s.category = i;
                            select_first(s);
                        })
                    },
                )
            }),
        ))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .border_1()
                .border_color(|| theme().border)
                .child(
                    scroll()
                        .test_id("learn.samples.list")
                        .w(relative(0.42))
                        .h_full()
                        .child(
                            view()
                                .w_full()
                                .flex_col()
                                .p_1()
                                .child(when(
                                    move || rows.get().is_empty(),
                                    || text(tr("samples.empty")).p_3(),
                                ))
                                .child(each(
                                    move || {
                                        let mut list = rows.get();
                                        list.truncate(PAGE + state().with(|s| s.extra));
                                        list
                                    },
                                    |r| (r.repository.clone(), r.path.clone()),
                                    move |row, _| {
                                        let chosen =
                                            move || selected.get().as_ref() == Some(&row.get());
                                        button()
                                            .w_full()
                                            .flex_col()
                                            .items_start()
                                            .px_3()
                                            .py_2()
                                            .gap_1()
                                            .rounded(px(4.))
                                            .selected(chosen)
                                            .bg(move || {
                                                if chosen() {
                                                    theme().accent
                                                } else {
                                                    theme().background
                                                }
                                            })
                                            .hover(|s| s.bg(|| theme().muted))
                                            .on_press(move || {
                                                state().update(|s| {
                                                    s.selected = Some(row.get());
                                                    s.readme = Arc::default();
                                                    s.reading = false;
                                                    s.error.clear()
                                                })
                                            })
                                            .child(
                                                text(move || row.get().name)
                                                    .number_of_lines(1u32)
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(
                                                text(move || row.get().tags.join(" · "))
                                                    .number_of_lines(1u32)
                                                    .text_size(px(11.5))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                    },
                                ))
                                .child(when(
                                    move || rows.get().len() > state().with(|s| s.extra) + PAGE,
                                    || {
                                        secondary_button(tr("samples.more"), || {
                                            state().update(|s| s.extra += PAGE)
                                        })
                                    },
                                )),
                        ),
                )
                .child(
                    scroll()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .border_l_1()
                        .border_color(|| theme().border)
                        .child(dynamic(move || {
                            let Some(row) = selected.get() else {
                                return view().into_element();
                            };
                            let repo = if row.category == "rust" {
                                format!(
                                    "{} · {}",
                                    nsh_core::t!("samples.community"),
                                    row.repository
                                )
                            } else {
                                row.repository
                            };
                            view()
                                .w_full()
                                .p_4()
                                .flex_col()
                                .gap_2()
                                .child(
                                    text(row.name)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(px(16.)),
                                )
                                .child(
                                    text(repo)
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(text(row.path).text_size(px(12.)))
                                .child(
                                    text(row.tags.join(" · "))
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            secondary_button(tr("samples.readme"), read)
                                                .disabled(|| state().with(|s| s.reading)),
                                        )
                                        .child(when(
                                            || !visible(),
                                            || primary_button(tr("samples.clone"), next),
                                        )),
                                )
                                .child(
                                    nsh_base::text_view()
                                        .markdown(|| -> Option<SharedString> {
                                            Some(
                                                (state().with(|s| {
                                                    if s.reading {
                                                        nsh_core::t!("samples.busy")
                                                    } else {
                                                        s.readme.as_ref().clone()
                                                    }
                                                }))
                                                .into(),
                                            )
                                        })
                                        .selectable(true)
                                        .render_image(
                                            |ctx: &nsh_core::element::InContext<
                                                nsh_base::text_view::Image,
                                                nsh_base::text_view::TextViewImageContext,
                                            >| {
                                                text(ctx.0.alt.clone())
                                            },
                                        ),
                                )
                                .into_element()
                        })),
                ),
        )
        .child(status())
}
fn status() -> impl IntoElement {
    text(|| {
        state().with(|s| {
            if s.loading {
                nsh_core::t!("samples.busy")
            } else if s.token.is_some() {
                nsh_core::t!("samples.cloning")
            } else {
                s.error.clone()
            }
        })
    })
    .number_of_lines(3u32)
    .text_size(px(12.))
}

pub(super) fn learn() -> impl IntoElement {
    load(false);
    picker()
}
pub(crate) fn window() -> impl IntoElement {
    crate::windows::tool_window(
        "import-sample",
        nsh_core::desktop::WindowKind::Dialog,
        (920., 655.),
        tr_string("samples.title"),
        visible,
        |v| {
            if !v {
                close()
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            load(false);
            let location = || state().with(|s| s.location);
            view()
                .size_full()
                .flex_col()
                .bg(|| theme().background)
                .child(crate::windows::window_title_bar(
                    Lucide::BookOpen,
                    tr("samples.title"),
                    None,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .flex_col()
                        .p_5()
                        .gap_3()
                        .child(when(|| !state().with(|s| s.location), picker))
                        .child(when(location, || {
                            view()
                                .flex_1()
                                .flex_col()
                                .gap_3()
                                .child(
                                    text(|| {
                                        state().with(|s| {
                                            s.selected
                                                .as_ref()
                                                .map_or(String::new(), |v| v.name.clone())
                                        })
                                    })
                                    .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(text(tr("samples.destination")))
                                .child(
                                    view()
                                        .w_full()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            text_field()
                                                .flex_1()
                                                .placeholder(tr_string("samples.choose"))
                                                .auto_focus(true)
                                                .on_submit(|_: &str| finish())
                                                .value(|| state().with(|s| s.parent.clone()))
                                                .on_change(|v: &str| {
                                                    state().update(|s| s.parent = v.into())
                                                }),
                                        )
                                        .child(
                                            secondary_button(tr("modals.browse"), browse)
                                                .disabled(busy),
                                        ),
                                )
                                .child(
                                    text(tr("samples.notice"))
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(when(
                                    || state().with(|s| s.parent.trim().is_empty()),
                                    || {
                                        text(tr("samples.hint_dir_required"))
                                            .test_id("samples-disabled-reason")
                                            .text_size(px(12.))
                                            .text_color(crate::theme::warning)
                                    },
                                ))
                                .child(status())
                        }))
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .items_center()
                                .gap_2()
                                .child(secondary_button(tr("projects.cancel"), close))
                                .child(
                                    secondary_button(tr("samples.previous"), || {
                                        state().update(|s| {
                                            s.location = false;
                                            s.error.clear()
                                        })
                                    })
                                    .disabled(move || !location() || busy()),
                                )
                                .child(secondary_button(tr("samples.next"), next).disabled(
                                    move || {
                                        location()
                                            || state().with(|s| s.selected.is_none() || s.loading)
                                    },
                                ))
                                .child(primary_button(tr("samples.finish"), finish).disabled(
                                    move || {
                                        !location()
                                            || busy()
                                            || state().with(|s| s.parent.trim().is_empty())
                                    },
                                )),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_matches_tags_only_in_the_selected_category_and_resets_details() {
        let mut browser = Browser {
            query: "Camera".into(),
            category: 2,
            extra: PAGE,
            readme: Arc::new("old".into()),
            items: Arc::new(
                ["media", "ui"]
                    .into_iter()
                    .map(|category| Sample {
                        name: "Capture".into(),
                        category: category.into(),
                        repository: "examples".into(),
                        path: "code/Record".into(),
                        tags: vec!["camera".into()],
                    })
                    .collect(),
            ),
            ..Default::default()
        };
        assert_eq!(matches(&browser).len(), 1);
        select_first(&mut browser);
        assert_eq!(browser.selected.as_ref().unwrap().category, "media");
        assert!(browser.readme.is_empty());
        assert_eq!(browser.extra, 0);
        browser.query = "unmatched".into();
        select_first(&mut browser);
        assert!(browser.selected.is_none());
    }
}
