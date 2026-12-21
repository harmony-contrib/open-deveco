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
                    Ok(rows) => replace_items(s, rows),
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
fn replace_items(s: &mut Browser, items: Vec<Sample>) {
    s.items = Arc::new(items);
    // A refresh may reorder rows or change their tags. Preserve the project
    // identity and expose its new page as long as it still matches the filter.
    if let Some(current) = &s.selected
        && let Some((index, row)) = matches(s)
            .into_iter()
            .enumerate()
            .find(|(_, row)| row.repository == current.repository && row.path == current.path)
    {
        s.extra = s.extra.max(index / PAGE * PAGE);
        s.selected = Some(row);
    } else {
        select_first(s);
    }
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
                if !s.reading
                    || !s.selected.as_ref().is_some_and(|row| {
                        row.repository == target.repository && row.path == target.path
                    })
                {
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
    if state().with_untracked(|s| !s.location || s.token.is_some()) {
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
    if state().with_untracked(|s| s.selected.is_none() || s.loading || s.location) {
        return;
    }
    state().update(|s| {
        s.open = true;
        s.location = true;
        s.reading = false;
        s.error.clear();
    });
}
fn picker(in_dialog: bool) -> impl IntoElement {
    let rows = computed(|| state().with(matches));
    let selected = computed(|| state().with(|s| s.selected.clone()));
    let search = text_field()
        .test_id("samples.search")
        .w_full()
        .placeholder(tr_string("samples.search"))
        .value(|| state().with(|s| s.query.clone()))
        .on_change(|query: &str| {
            state().update(|s| {
                s.query = query.into();
                select_first(s)
            })
        });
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
        .child(if in_dialog {
            search.auto_focus(true).on_submit(|_: &str| next())
        } else {
            search
        })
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
                                    move || {
                                        rows.get().is_empty()
                                            && state().with(|s| !s.loading && s.error.is_empty())
                                    },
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
                                            .cursor_pointer()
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
                                        .child((!in_dialog).then(|| {
                                            primary_button(tr("samples.clone"), next)
                                                .test_id("samples.clone")
                                                .disabled(|| state().with(|s| s.loading))
                                        })),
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
    .test_id("samples.status")
    .number_of_lines(3u32)
    .text_size(px(12.))
    .text_color(|| {
        if state().with(|s| !s.loading && s.token.is_none() && !s.error.is_empty()) {
            theme().destructive
        } else {
            theme().muted_foreground
        }
    })
}

pub(super) fn learn() -> impl IntoElement {
    load(false);
    when(|| !visible(), || picker(false))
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
                        .child(when(|| !state().with(|s| s.location), || picker(true)))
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
                                                .test_id("samples.destination")
                                                .disabled(busy)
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
    fn sample(id: usize) -> Sample {
        Sample {
            name: format!("Demo {id}"),
            repository: "examples".into(),
            category: "ui".into(),
            path: format!("examples/{id}"),
            tags: vec!["demo".into()],
        }
    }

    #[test]
    fn refresh_preserves_matching_sample_across_pages_and_falls_back_if_removed() {
        let mut browser = Browser {
            selected: Some(sample(PAGE)),
            readme: Arc::new("Read me".to_owned()),
            ..Browser::default()
        };
        let mut rows = (0..=PAGE).map(sample).collect::<Vec<_>>();
        rows[PAGE].name = "Renamed".into();
        replace_items(&mut browser, rows);
        assert_eq!(browser.selected.as_ref().unwrap().name, "Renamed");
        assert_eq!(browser.extra, PAGE);
        assert_eq!(browser.readme.as_str(), "Read me");
        replace_items(&mut browser, vec![sample(1)]);
        assert_eq!(browser.selected, Some(sample(1)));
        assert_eq!(browser.extra, 0);
        assert!(browser.readme.is_empty());
    }

    #[component]
    fn SamplesFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        state().update(|s| s.loading = true);
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Populate", || {
                state().update(|s| {
                    s.loading = false;
                    replace_items(s, vec![sample(1), sample(2)]);
                });
            }))
            .child(learn())
            .child(window())
    }

    #[test]
    fn embedded_search_does_not_launch_the_wizard_and_back_uses_a_single_picker()
    -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1050.), px(760.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SamplesFixture>())
        })
        .expect("Samples");
        app.wait_for("Loading…")?;
        assert!(!app.shows("No samples found"));
        app.press("Populate")?;
        app.wait_for("id:samples.clone")?;
        app.type_text("id:samples.search", "demo 2\n")?;
        assert!(!app.shows("id:samples.destination"));
        app.press("id:samples.clone")?;
        app.wait_for("id:samples.destination")?;
        assert!(!app.shows("id:learn.samples.list"));
        app.press("Previous")?;
        app.wait_for("id:learn.samples.list")?;
        assert_eq!(app.screen().count("id:learn.samples.list")?, 1);
        assert_eq!(
            app.screen().input_text("id:samples.search")?,
            Some("demo 2")
        );
        app.type_text("id:samples.search", "\n")?;
        app.wait_for("id:samples.destination")?;
        app.press("Cancel")?;
        app.wait_for("id:samples.clone")?;
        assert_eq!(
            app.screen().input_text("id:samples.search")?,
            Some("demo 2")
        );
        Ok(())
    }

    #[component]
    fn CloningFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        state().update(|s| {
            replace_items(s, vec![sample(1)]);
            s.location = true;
            s.open = true;
            s.parent = "/test".into();
            s.token = Some(Arc::new(AtomicBool::new(false)));
        });
        view().size_full().child(window())
    }

    #[test]
    fn clone_locks_the_destination_and_navigation_but_can_be_cancelled() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<CloningFixture>(),
        ))
        .expect("Cloning");
        app.wait_for("Cloning sample…")?;
        for control in ["id:samples.destination", "Previous", "Finish"] {
            assert!(!app.screen().enabled(control)?, "{control}");
        }
        app.press("Cancel")?;
        app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(1))
    }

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
