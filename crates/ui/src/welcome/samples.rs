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
fn resolved_parent(raw: &str) -> PathBuf {
    open_deveco_core::path::expand_user_input_path(raw)
}
fn parent_missing(raw: &str) -> bool {
    resolved_parent(raw).as_os_str().is_empty()
}
fn finish_hint() -> SharedString {
    if busy() {
        tr("samples.cloning")()
    } else if state().with(|s| parent_missing(&s.parent)) {
        tr("samples.hint_dir_required")()
    } else {
        tr("samples.finish")()
    }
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
        crate::modals::folders::choose(
            home.to_owned(),
            Some(|p| {
                state().update(|s| {
                    s.parent = p;
                    s.error.clear();
                })
            }),
        );
        return;
    }
    spawn(async move {
        match pick_paths(OpenDialog::folders().title(nsh_core::t!("samples.choose"))).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.first() {
                    state().update(|s| {
                        s.parent = path.to_string_lossy().into_owned();
                        s.error.clear();
                    })
                }
            }
            Ok(None) => {}
            Err(e) => state().update(|s| s.error = e.to_string()),
        }
    });
}
fn import_error(
    error: open_deveco_core::CoreError,
    invalid: String,
    missing_manifest: String,
) -> String {
    match error {
        open_deveco_core::CoreError::InvalidInput(_) => invalid,
        open_deveco_core::CoreError::ProcessFailed(msg)
            if msg.starts_with("Missing sample manifest") =>
        {
            missing_manifest
        }
        other => other.to_string(),
    }
}
fn finish() {
    if state().with_untracked(|s| !s.location || s.token.is_some()) {
        return;
    }
    let (Some(sample), raw_dir) =
        state().with_untracked(|s| (s.selected.clone(), s.parent.clone()))
    else {
        return;
    };
    let dir = resolved_parent(&raw_dir);
    if dir.as_os_str().is_empty() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    state().update(|s| {
        s.token = Some(cancel.clone());
        s.error.clear();
    });
    let job = cancel.clone();
    let invalid = nsh_core::t!("samples.invalid");
    let missing_manifest = nsh_core::t!("samples.missing_manifest");
    let project = app_services().project;
    crate::plugins::background_task(
        move |_| {
            project
                .clone_sample(&sample, &dir, &job)
                .map_err(|e| import_error(e, invalid, missing_manifest))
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
                        .text_color(|| theme().foreground)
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
                                    || {
                                        text(tr("samples.empty"))
                                            .p_3()
                                            .text_color(|| theme().muted_foreground)
                                    },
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
                                            .test_id(&row.with_untracked(|r| {
                                                format!("samples.item.{}", r.path)
                                            }))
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
                                            .hover(|s| {
                                                s.bg(move || {
                                                    if chosen() {
                                                        theme().accent
                                                    } else {
                                                        theme().muted
                                                    }
                                                })
                                            })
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
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(|| theme().foreground),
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
                                        .text_size(px(16.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(repo)
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    text(row.path)
                                        .text_size(px(12.))
                                        .text_color(|| theme().foreground),
                                )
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(tr("samples.destination"))
                                        .text_color(|| theme().foreground),
                                )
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
                                                    state().update(|s| {
                                                        s.parent = v.into();
                                                        s.error.clear();
                                                    })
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
                                    || state().with(|s| parent_missing(&s.parent)),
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
                                .child(
                                    primary_button(tr("samples.finish"), finish)
                                        .test_id("samples.finish")
                                        .tooltip(crate::controls::hint_tooltip(finish_hint))
                                        .accessibility_description(finish_hint)
                                        .disabled(move || {
                                            !location()
                                                || busy()
                                                || state().with(|s| parent_missing(&s.parent))
                                        }),
                                ),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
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

    #[test]
    fn parent_expansion_handles_tilde_quotes_spaces_and_empty_inputs() {
        for empty in ["", "   ", "\t", "\"\"", "''"] {
            assert!(
                parent_missing(empty),
                "input {empty:?} should be treated as missing"
            );
        }
        assert_eq!(resolved_parent("Samples"), PathBuf::from("Samples"));
        assert_eq!(resolved_parent("\"Samples\""), PathBuf::from("Samples"));
        assert_eq!(
            resolved_parent("  \"/tmp/My Samples/Dir\"  "),
            PathBuf::from("/tmp/My Samples/Dir")
        );
        assert_eq!(
            resolved_parent("'/tmp/My Samples/Dir'"),
            PathBuf::from("/tmp/My Samples/Dir")
        );

        let home = resolved_parent("~");
        if home_available(&home) {
            assert_eq!(resolved_parent("~"), home);
            assert_eq!(resolved_parent("~/"), home);
            assert_eq!(resolved_parent("  \"~\" "), home);
            assert_eq!(resolved_parent("~/Samples"), home.join("Samples"));
            assert_eq!(
                resolved_parent("  \"~/Sub Dir/My Samples\"  "),
                home.join("Sub Dir/My Samples")
            );
            assert_eq!(resolved_parent("'~/My Samples'"), home.join("My Samples"));
            if cfg!(windows) {
                assert_eq!(resolved_parent(r"~\My Samples"), home.join("My Samples"));
            }
        }
    }

    fn home_available(home: &Path) -> bool {
        home != Path::new("~") && home.is_absolute()
    }

    struct ServiceRestore(open_deveco_core::AppServices);
    impl Drop for ServiceRestore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockSampleProject {
        rows: Vec<Sample>,
        parents: std::sync::Mutex<Vec<PathBuf>>,
        missing_manifest_samples: Vec<String>,
    }

    impl open_deveco_core::ProjectService for MockSampleProject {
        fn name(&self) -> &'static str {
            "mock-samples-project"
        }
        fn detect_project(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "detect_project",
            ))
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &Path) -> open_deveco_core::CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn samples(&self, _: bool) -> open_deveco_core::CoreResult<Vec<Sample>> {
            Ok(self.rows.clone())
        }
        fn clone_sample(
            &self,
            sample: &Sample,
            parent: &Path,
            _: &AtomicBool,
        ) -> open_deveco_core::CoreResult<PathBuf> {
            self.parents.lock().unwrap().push(parent.to_path_buf());
            if !parent.is_absolute() || !parent.is_dir() {
                return Err(open_deveco_core::CoreError::InvalidInput(
                    parent.display().to_string(),
                ));
            }
            let target = parent.join(&sample.name);
            if target.exists() {
                return Err(open_deveco_core::CoreError::InvalidInput(format!(
                    "{} already exists",
                    target.display()
                )));
            }
            if self.missing_manifest_samples.contains(&sample.name) {
                return Err(open_deveco_core::CoreError::ProcessFailed(
                    "Missing sample manifest: AppScope/app.json5".into(),
                ));
            }
            Ok(target)
        }
    }

    #[component]
    fn ImportDialogFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        state().update(|s| {
            *s = Browser::default();
            s.open = true;
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("ReopenSampleWizard", open))
            .child(window())
    }

    fn set_destination(app: &mut nsh_testing::Headless, value: &str) -> Result<(), String> {
        app.type_text("id:samples.destination", "")?;
        app.press_key("mod+a")?;
        app.press_key("backspace")?;
        if !value.is_empty() {
            app.type_text("id:samples.destination", value)?;
        }
        assert_eq!(
            app.screen().input_text("id:samples.destination")?,
            Some(value)
        );
        Ok(())
    }

    #[test]
    fn destination_expands_tilde_quotes_spaces_and_preserves_validation() -> Result<(), String> {
        let invalid_msg =
            "Check the parent folder and whether a sample with this name already exists.";
        let required_msg = "Choose a parent directory to enable Finish.";
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let spaced = temp.path().join("My Samples Dir");
        let collision = temp.path().join("Collision Dir");
        std::fs::create_dir_all(&spaced).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(collision.join("Demo 1")).map_err(|e| e.to_string())?;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let original = app_services();
            let _restore = ServiceRestore(original.clone());
            let project = Arc::new(MockSampleProject {
                rows: vec![sample(1), sample(2)],
                parents: std::sync::Mutex::new(Vec::new()),
                missing_manifest_samples: Vec::new(),
            });
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: project.clone(),
                ..original
            });

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ImportDialogFixture>());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1050.), px(760.));
            let mut app = nsh_testing::Headless::start(cfg).expect("ImportSample");

            app.wait_for("Demo 2")?;
            let idle_row_bg = app
                .screen()
                .view_style("id:samples.item.examples/2")?
                .unwrap()
                .background_color;
            app.hover("id:samples.item.examples/2")?;
            let hover_row_bg = app
                .screen()
                .view_style("id:samples.item.examples/2")?
                .unwrap()
                .background_color;
            assert_ne!(idle_row_bg, hover_row_bg);

            app.press("Next")?;
            app.wait_for("id:samples.destination")?;

            // Empty and quote-only inputs disable Finish with an accessible reason.
            for empty in ["", "\"\"", "''"] {
                set_destination(&mut app, empty)?;
                assert!(!app.screen().enabled("id:samples.finish")?);
                app.wait_for("id:samples-disabled-reason")?;
                app.wait_for(required_msg)?;
                assert_eq!(
                    app.screen()
                        .accessibility_description("id:samples.finish")?
                        .as_deref(),
                    Some(required_msg)
                );
            }

            // Relative paths, missing folders, and name collisions remain rejected.
            for invalid_input in [
                "Samples".to_owned(),
                "\"./Samples\"".to_owned(),
                temp.path().join("missing samples").display().to_string(),
                format!("\"{}\"", collision.display()),
            ] {
                set_destination(&mut app, &invalid_input)?;
                assert!(app.screen().enabled("Finish")?);
                let count_before = project.parents.lock().unwrap().len();
                app.press("Finish")?;
                app.wait_for(invalid_msg)?;
                assert_eq!(project.parents.lock().unwrap().len(), count_before + 1);
                set_destination(&mut app, "")?;
                app.wait_for_gone(invalid_msg, std::time::Duration::from_secs(1))?;
            }

            // Double-quoted and single-quoted paths with spaces expand and succeed.
            let double_quoted = format!("  \"{}\"  ", spaced.display());
            set_destination(&mut app, &double_quoted)?;
            app.press("Finish")?;
            app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(2))?;
            assert_eq!(
                project.parents.lock().unwrap().last().map(PathBuf::as_path),
                Some(spaced.as_path())
            );

            app.press("ReopenSampleWizard")?;
            app.wait_for("Demo 1")?;
            app.press("Next")?;
            app.wait_for("id:samples.destination")?;
            let single_quoted = format!("'{}'", spaced.display());
            set_destination(&mut app, &single_quoted)?;
            app.type_text("id:samples.destination", "\n")?;
            app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(2))?;
            assert_eq!(
                project.parents.lock().unwrap().last().map(PathBuf::as_path),
                Some(spaced.as_path())
            );

            // Home directory shorthand (~ and ~/sub dir) expands identically to Clone Repository.
            let home = resolved_parent("~");
            if home_available(&home) && home.is_dir() {
                app.press("ReopenSampleWizard")?;
                app.wait_for("Demo 1")?;
                app.press("Next")?;
                app.wait_for("id:samples.destination")?;

                set_destination(&mut app, "  \"~/open-deveco-nonexistent-sub/My Samples\"  ")?;
                app.press("Finish")?;
                app.wait_for(invalid_msg)?;
                assert_eq!(
                    project.parents.lock().unwrap().last().map(PathBuf::as_path),
                    Some(
                        home.join("open-deveco-nonexistent-sub/My Samples")
                            .as_path()
                    )
                );

                if !home.join("Demo 1").exists() {
                    set_destination(&mut app, "~")?;
                    app.press("Finish")?;
                    app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(2))?;
                    assert_eq!(
                        project.parents.lock().unwrap().last().map(PathBuf::as_path),
                        Some(home.as_path())
                    );
                } else {
                    app.press_key("escape")?;
                    app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(1))?;
                }

                if let Ok(home_sub) = tempfile::Builder::new()
                    .prefix("open deveco sample ")
                    .tempdir_in(&home)
                {
                    let name = home_sub.path().file_name().unwrap().to_string_lossy();
                    app.press("ReopenSampleWizard")?;
                    app.wait_for("Demo 1")?;
                    app.press("Next")?;
                    app.wait_for("id:samples.destination")?;
                    set_destination(&mut app, &format!("'~/{name}'"))?;
                    app.press("Finish")?;
                    app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(2))?;
                    assert_eq!(
                        project.parents.lock().unwrap().last().map(PathBuf::as_path),
                        Some(home_sub.path())
                    );
                }
            }

            // Escape closes the wizard cleanly.
            app.press("ReopenSampleWizard")?;
            app.wait_for("Demo 1")?;
            app.press("Next")?;
            app.wait_for("id:samples.destination")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn missing_manifest_shows_source_error_without_blaming_parent_or_leaving_dir()
    -> Result<(), String> {
        let invalid_msg =
            "Check the parent folder and whether a sample with this name already exists.";
        let missing_msg = "This sample is missing required project files (build-profile.json5 or AppScope/app.json5).";
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let valid_parent = temp.path().join("ValidParent");
        let missing_parent = temp.path().join("MissingParent");
        let collision_parent = temp.path().join("CollisionParent");
        std::fs::create_dir_all(&valid_parent).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(collision_parent.join("Demo 2")).map_err(|e| e.to_string())?;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let original = app_services();
            let _restore = ServiceRestore(original.clone());
            let project = Arc::new(MockSampleProject {
                rows: vec![sample(1), sample(2)],
                parents: std::sync::Mutex::new(Vec::new()),
                missing_manifest_samples: vec!["Demo 1".into()],
            });
            crate::services::set_app_services(open_deveco_core::AppServices {
                project: project.clone(),
                ..original
            });

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ImportDialogFixture>());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1050.), px(760.));
            let mut app = nsh_testing::Headless::start(cfg).expect("ImportManifestError");

            // Missing AppScope/app.json5 reports a source manifest error rather than telling
            // the user to pick another local directory, and leaves zero directories behind.
            app.wait_for("Demo 1")?;
            app.press("Next")?;
            app.wait_for("id:samples.destination")?;
            set_destination(&mut app, &valid_parent.display().to_string())?;
            app.press("Finish")?;
            app.wait_for(missing_msg)?;
            assert_eq!(app.screen().count(invalid_msg)?, 0);
            assert_eq!(std::fs::read_dir(&valid_parent).unwrap().count(), 0);
            assert!(app.screen().enabled("Previous")?);

            // Going back clears the stale error and allows selecting a valid sample.
            app.press("Previous")?;
            app.wait_for("id:samples.item.examples/2")?;
            assert_eq!(app.screen().count(missing_msg)?, 0);
            app.press("id:samples.item.examples/2")?;
            app.press("Next")?;
            app.wait_for("id:samples.destination")?;

            // Local parent errors and collisions remain clearly surfaced with samples.invalid.
            set_destination(&mut app, &missing_parent.display().to_string())?;
            app.press("Finish")?;
            app.wait_for(invalid_msg)?;
            assert_eq!(app.screen().count(missing_msg)?, 0);

            set_destination(&mut app, &collision_parent.display().to_string())?;
            app.press("Finish")?;
            app.wait_for(invalid_msg)?;
            assert_eq!(app.screen().count(missing_msg)?, 0);

            set_destination(&mut app, &valid_parent.display().to_string())?;
            app.press("Finish")?;
            app.wait_for_gone("id:samples.destination", std::time::Duration::from_secs(2))?;
        }
        Ok(())
    }
}
