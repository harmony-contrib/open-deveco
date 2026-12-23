//! Bookmarks tool window: grouped bookmarks and breakpoints with a live
//! syntax-highlighted source preview and bookmark description editing.
use crate::controls::{button, code, icon_button, lucide_icon, text_field};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store;
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use open_deveco_core::{Bookmark, SourceBreakpoint};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    None,
    Bookmark(PathBuf, u32),
    Breakpoint(PathBuf, u32),
}

#[derive(Clone, Default)]
struct PanelState {
    selected: Selection,
    collapsed: std::collections::BTreeSet<String>,
}

fn state() -> Signal<PanelState> {
    crate::projects::local::<PanelState>()
}

fn toggle_group(key: &str) {
    state().update(|s| {
        if !s.collapsed.remove(key) {
            s.collapsed.insert(key.to_owned());
        }
    });
}

fn collapsed(key: &str) -> bool {
    state().with(|s| s.collapsed.contains(key))
}

fn select_bookmark(bookmark: Bookmark) {
    state().update(|s| {
        s.selected = Selection::Bookmark(bookmark.path.clone(), bookmark.line);
    });
    store::open_diagnostic_location(bookmark.path, bookmark.line, bookmark.column);
}

fn select_breakpoint(point: SourceBreakpoint) {
    state().update(|s| {
        s.selected = Selection::Breakpoint(point.file.clone(), point.line);
    });
    store::open_diagnostic_location(point.file, point.line, point.column.unwrap_or(1));
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned()
}

fn bookmark_row(index: usize, bookmark: Bookmark, selected: bool) -> impl IntoElement {
    let location = format!("{}:{}", file_name(&bookmark.path), bookmark.line);
    let description = bookmark.description.clone();
    let mnemonic = bookmark.mnemonic;
    let click = bookmark.clone();
    view()
        .test_id(&format!("bookmarks.item-{index}"))
        .role(AccessibilityRole::Option)
        .accessibility_state(move || AccessibilityState {
            selected,
            ..Default::default()
        })
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_1()
        .rounded(px(3.))
        .style_when(
            move || selected,
            |s| {
                s.bg(move || {
                    if selected {
                        theme().sidebar_primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
            },
        )
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || select_bookmark(click.clone()))
        .when(mnemonic.is_some(), |row| {
            row.child(
                text(mnemonic.map(|key| key.to_string()).unwrap_or_default())
                    .px_1()
                    .py_0p5()
                    .rounded(px(3.))
                    .bg(|| theme().sidebar_primary)
                    .font_family("monospace")
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(10.5))
                    .text_color(|| theme().foreground),
            )
        })
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(location)
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .when(!description.is_empty(), {
                    let description = description.clone();
                    move |row| {
                        row.child(
                            text(description.clone())
                                .truncate()
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                    }
                }),
        )
}

fn breakpoint_row(index: usize, point: SourceBreakpoint, selected: bool) -> impl IntoElement {
    let location = format!("{}:{}", file_name(&point.file), point.line);
    let enabled = point.enabled;
    let detail = point
        .condition
        .clone()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            point
                .log_message
                .clone()
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_default();
    let click = point;
    view()
        .test_id(&format!("bookmarks.breakpoint-{index}"))
        .role(AccessibilityRole::Option)
        .accessibility_state(move || AccessibilityState {
            selected,
            ..Default::default()
        })
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_1()
        .rounded(px(3.))
        .style_when(
            move || selected,
            |s| {
                s.bg(move || {
                    if selected {
                        theme().sidebar_primary
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
            },
        )
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || select_breakpoint(click.clone()))
        .child(
            view()
                .w(px(8.))
                .h(px(8.))
                .flex_shrink_0()
                .rounded(px(4.))
                .bg(move || {
                    if enabled {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(location)
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .when(!detail.is_empty(), {
                    let detail = detail.clone();
                    move |row| {
                        row.child(
                            text(detail.clone())
                                .truncate()
                                .font_family("monospace")
                                .text_size(px(10.5))
                                .text_color(|| theme().muted_foreground),
                        )
                    }
                }),
        )
}

fn group_header(
    test_id: String,
    label: SharedString,
    count: usize,
    collapse_key: String,
) -> impl IntoElement {
    let click_key = collapse_key.clone();
    button()
        .test_id(&test_id)
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .py_1()
        .justify_start()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || toggle_group(&click_key))
        .child(lucide_icon(
            move || {
                if collapsed(&collapse_key) {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                }
            },
            12.,
            || color(theme().muted_foreground),
        ))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_left()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(11.5))
                .text_color(|| theme().foreground),
        )
        .child(
            text(count.to_string())
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        )
}

fn list_entries() -> impl IntoElement {
    dynamic(move || {
        let groups = store::navigation::bookmark_groups();
        let project = store::project_name();
        let all = store::navigation::bookmarks_all();
        let points = store::all_breakpoints();
        let selected = state().with(|s| s.selected.clone());
        let mut body = view().w_full().flex_col().gap_0p5();
        for (group_index, (key, bookmarks)) in groups.into_iter().enumerate() {
            let label: SharedString = if key.is_empty() {
                if project.is_empty() {
                    tr("tabs.bookmarks")()
                } else {
                    project.clone()
                }
            } else {
                key.clone().into()
            };
            let collapse_key = format!("list:{key}");
            let expanded = !collapsed(&collapse_key);
            body = body.child(group_header(
                format!("bookmarks.list-{group_index}"),
                label,
                bookmarks.len(),
                collapse_key.clone(),
            ));
            if expanded {
                if bookmarks.is_empty() && key.is_empty() {
                    body = body.child(
                        text(tr("navigation.bookmarks_empty"))
                            .test_id("bookmarks.empty")
                            .px_2()
                            .py_1()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                for bookmark in bookmarks {
                    let index = all
                        .iter()
                        .position(|item| item.path == bookmark.path && item.line == bookmark.line)
                        .unwrap_or(0);
                    let is_selected =
                        selected == Selection::Bookmark(bookmark.path.clone(), bookmark.line);
                    body = body.child(bookmark_row(index, bookmark, is_selected));
                }
            }
        }
        let breakpoints_key = "breakpoints".to_owned();
        body = body.child(group_header(
            "bookmarks.breakpoints-group".to_owned(),
            tr("navigation.breakpoints_group")(),
            points.len(),
            breakpoints_key.clone(),
        ));
        if !collapsed(&breakpoints_key) {
            for (index, point) in points.into_iter().enumerate() {
                let is_selected = selected == Selection::Breakpoint(point.file.clone(), point.line);
                body = body.child(breakpoint_row(index, point, is_selected));
            }
        }
        body.into_element()
    })
}

enum Resolved {
    Bookmark(Bookmark),
    Breakpoint(SourceBreakpoint),
}

fn resolve(
    selection: &Selection,
    bookmarks: &[Bookmark],
    points: &[SourceBreakpoint],
) -> Option<Resolved> {
    match selection {
        Selection::Bookmark(path, line) => bookmarks
            .iter()
            .find(|bookmark| bookmark.same_location(path, *line))
            .cloned()
            .map(Resolved::Bookmark)
            .or_else(|| fallback(bookmarks, points)),
        Selection::Breakpoint(file, line) => points
            .iter()
            .find(|point| point.file == *file && point.line == *line)
            .cloned()
            .map(Resolved::Breakpoint)
            .or_else(|| fallback(bookmarks, points)),
        Selection::None => fallback(bookmarks, points),
    }
}

fn fallback(bookmarks: &[Bookmark], points: &[SourceBreakpoint]) -> Option<Resolved> {
    bookmarks
        .first()
        .cloned()
        .map(Resolved::Bookmark)
        .or_else(|| points.first().cloned().map(Resolved::Breakpoint))
}

#[derive(Clone, Default, PartialEq)]
struct PreviewCache {
    path: Option<PathBuf>,
    result: Option<Result<SharedString, String>>,
}

#[derive(Clone, Default, PartialEq)]
struct DescriptionDraft {
    key: Option<(PathBuf, u32)>,
    text: String,
}

fn preview(owner: Owner, draft: Signal<DescriptionDraft>) -> impl IntoElement {
    let cache = signal(PreviewCache::default());
    dynamic(move || {
        let selection = state().with(|s| s.selected.clone());
        let bookmarks = store::navigation::bookmarks_all();
        let points = store::all_breakpoints();
        let Some(resolved) = resolve(&selection, &bookmarks, &points) else {
            return view()
                .test_id("bookmarks.preview-empty")
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .p_3()
                .child(
                    text(tr("navigation.preview_empty"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        };
        let (path, line, column, bookmark) = match &resolved {
            Resolved::Bookmark(bookmark) => (
                bookmark.path.clone(),
                bookmark.line,
                bookmark.column,
                Some(bookmark.clone()),
            ),
            Resolved::Breakpoint(point) => (
                point.file.clone(),
                point.line,
                point.column.unwrap_or(1),
                None,
            ),
        };
        let name = file_name(&path);
        let mut header = view().w_full().flex_row().items_center().gap_1p5().child(
            text(format!("{name}:{line}:{column}"))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        );
        if let Some(bookmark) = &bookmark {
            if let Some(mnemonic) = bookmark.mnemonic {
                header = header.child(
                    text(mnemonic.to_string())
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().sidebar_primary)
                        .font_family("monospace")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(10.5))
                        .text_color(|| theme().foreground),
                );
            }
            let remove_path = bookmark.path.clone();
            let remove_line = bookmark.line;
            header = header.child(
                icon_button(
                    Lucide::X,
                    tr("navigation.remove_bookmark"),
                    || false,
                    move || {
                        store::navigation::remove_bookmark(&remove_path, remove_line);
                    },
                )
                .test_id("bookmarks.remove"),
            );
        } else {
            let jump_path = path.clone();
            header = header.child(
                icon_button(
                    Lucide::ExternalLink,
                    tr("navigation.preview_reveal"),
                    || false,
                    move || {
                        store::open_diagnostic_location(jump_path.clone(), line, column);
                    },
                )
                .test_id("bookmarks.reveal"),
            );
        }
        let mut body = view()
            .w_full()
            .h_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex_col()
            .gap_2()
            .p_2()
            .child(header)
            .child(
                text(path.display().to_string())
                    .w_full()
                    .truncate()
                    .text_size(px(10.5))
                    .text_color(|| theme().muted_foreground),
            );
        if let Some(bookmark) = &bookmark {
            let key = (bookmark.path.clone(), bookmark.line);
            if draft.with_untracked(|current| current.key.as_ref() != Some(&key)) {
                draft.set(DescriptionDraft {
                    key: Some(key.clone()),
                    text: bookmark.description.clone(),
                });
            }
            let submit_key = key.clone();
            let blur_key = key;
            body = body.child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        text(tr("navigation.description"))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text_field()
                            .test_id("bookmarks.description")
                            .w_full()
                            .value(move || draft.with(|current| current.text.clone()))
                            .placeholder(tr_string("navigation.description_placeholder"))
                            .on_change(move |value: &str| {
                                draft.update(|current| current.text = value.to_owned());
                            })
                            .on_submit(move |value: &str| {
                                store::navigation::set_bookmark_description(
                                    &submit_key.0,
                                    submit_key.1,
                                    value,
                                );
                            })
                            .on_blur(move || {
                                let value = draft.with_untracked(|current| current.text.clone());
                                store::navigation::set_bookmark_description(
                                    &blur_key.0,
                                    blur_key.1,
                                    &value,
                                );
                            }),
                    ),
            );
        } else if let Resolved::Breakpoint(point) = &resolved {
            let detail = point
                .condition
                .as_ref()
                .map(|condition| format!("condition: {condition}"))
                .or_else(|| point.log_message.clone());
            if let Some(detail) = detail {
                body = body.child(
                    text(detail)
                        .w_full()
                        .font_family("monospace")
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                );
            }
        }
        body = body.child(
            text(tr("navigation.preview_title"))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        );
        let buffer = store::source_text_for_path(&path);
        if buffer.is_none() && cache.with_untracked(|c| c.path.as_ref() != Some(&path)) {
            cache.set(PreviewCache {
                path: Some(path.clone()),
                result: None,
            });
            let project = crate::services::app_services().project;
            let file = path.clone();
            owner.run(|| {
                spawn(async move {
                    let request = file.clone();
                    let result = blocking(move || project.read_project_file(&request))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|result| {
                            result
                                .map(SharedString::from)
                                .map_err(|error| error.to_string())
                        });
                    cache.update(|c| {
                        if c.path.as_ref() == Some(&file) {
                            c.result = Some(result);
                        }
                    });
                });
            });
        }
        let content = if !store::format::is_text(&path) {
            Ok(None)
        } else if let Some(text) = buffer {
            Ok(Some(text))
        } else {
            match cache.with(|c| {
                (c.path.as_ref() == Some(&path))
                    .then(|| c.result.clone())
                    .flatten()
            }) {
                Some(result) => result.map(|text| Some(text.to_string())),
                None => Err(String::new()),
            }
        };
        let preview = match content {
            Ok(Some(text)) => {
                let (lines, target) = code::excerpt(text.as_str(), line, 4);
                code::snippet("bookmarks.preview", &lines, target, &path, 12).into_element()
            }
            Ok(None) => text(tr("navigation.preview_unavailable"))
                .test_id("bookmarks.preview-unavailable")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground)
                .into_element(),
            Err(message) if message.is_empty() => text(tr("navigation.preview_loading"))
                .test_id("bookmarks.preview-loading")
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground)
                .into_element(),
            Err(message) => text(message)
                .test_id("bookmarks.preview-error")
                .text_size(px(11.5))
                .text_color(|| theme().destructive)
                .into_element(),
        };
        body.child(scroll().flex_1().w_full().min_h(px(0.)).child(preview))
            .into_element()
    })
}

pub(crate) fn panel() -> View {
    let owner = Owner::current();
    let draft = signal(DescriptionDraft::default());
    view()
        .test_id("bookmarks.panel")
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(|| theme().sidebar_border)
                .child(
                    text(tr("tabs.bookmarks"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    icon_button(
                        Lucide::BookmarkPlus,
                        tr("navigation.mark"),
                        || false,
                        store::navigation::toggle_bookmark,
                    )
                    .test_id("bookmarks.add"),
                ),
        )
        .child(
            view().flex_1().w_full().min_h(px(0.)).child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .size(px(176.))
                            .size_range(px(112.)..px(260.))
                            .child(scroll().w_full().h_full().p_1p5().child(list_entries())),
                    )
                    .child(
                        resizable_panel().min_size(px(128.)).child(
                            view()
                                .w_full()
                                .h_full()
                                .min_w(px(0.))
                                .bg(|| theme().background)
                                .child(preview(owner, draft)),
                        ),
                    ),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(1);

    #[component]
    fn BookmarksHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(PathBuf::from("/samples/bookmarks-panel-486"));
        store::seed_plugin_editor_arkts("l1\nl2\nl3\nl4\nl5\nl6");
        store::set_editor_cursor_pos(3, 1);
        store::navigation::toggle_bookmark_with_mnemonic('1', "Entry point");
        store::update_breakpoints(
            vec![open_deveco_core::SourceBreakpoint {
                file: PathBuf::from("active.ets"),
                line: 5,
                ..Default::default()
            }],
            None,
        );
        view()
            .size_full()
            .flex_row()
            .child(view().w(px(560.)).h_full().child(panel()))
            .child(view().w(px(220.)).flex_col().child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!(
                    "Cursor {line}:{column} Description {:?}",
                    store::navigation::bookmark_description(Path::new("active.ets"), 3)
                )
            })))
    }

    fn start() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BookmarksHarness>());
        config.viewport = nsh_engine::Size::new(px(820.), px(560.));
        config.environment.os = nsh_core::platform::Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn bookmarks_panel_groups_previews_edits_description_and_jumps() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:bookmarks.panel")?;
        app.wait_for("id:bookmarks.item-0")?;
        app.wait_for("id:bookmarks.breakpoints-group")?;
        app.wait_for("id:bookmarks.breakpoint-0")?;
        app.wait_for("id:bookmarks.preview")?;
        app.wait_for("id:bookmarks.description")?;
        app.wait_for("Cursor 3:1 Description Some(\"Entry point\")")?;
        app.clear("id:bookmarks.description")?;
        app.type_text("id:bookmarks.description", "Renamed")?;
        app.press_key("enter")?;
        app.wait_for("Cursor 3:1 Description Some(\"Renamed\")")?;
        app.press("id:bookmarks.breakpoint-0")?;
        app.wait_for("Cursor 5:1 Description Some(\"Renamed\")")?;
        app.wait_for("active.ets:5:1")?;
        app.press("id:bookmarks.item-0")?;
        app.wait_for("Cursor 3:1 Description Some(\"Renamed\")")?;
        app.press("id:bookmarks.breakpoints-group")?;
        app.wait_for_gone("id:bookmarks.breakpoint-0", TIMEOUT)
    }
}
