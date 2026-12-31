//! Find and Replace in Files. The project service owns all matching and writes.
use crate::{
    controls::{
        context_menu_action, context_submenu, hint_tooltip, icon_button, icon_menu_radio_action,
        lucide_icon, menu_divider, popup_menu, primary_button, secondary_button, text_field,
        with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{
    SearchLexicalScope, WorkspaceReplacePreview, WorkspaceReplaceRequest, WorkspaceSearchMatch,
    WorkspaceSearchOptions,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

mod dialog;
pub(crate) use dialog::{pinned, show_window, window};
mod scopes;
pub(crate) use scopes::{Scope, scope_selector, scope_window};

const PAGE: usize = 1000;
#[derive(Default, Clone)]
struct Search {
    scope: Scope,
    mode: dialog::Mode,
    has_more: bool,
    shallow: bool,
    root: Option<PathBuf>,
    options: WorkspaceSearchOptions,
    include: String,
    exclude: String,
    show_filters: bool,
    replacing: bool,
    directory: Option<PathBuf>,
    hits: Vec<WorkspaceSearchMatch>,
    folded: BTreeSet<String>,
    preview: Option<(WorkspaceReplaceRequest, WorkspaceReplacePreview)>,
    job: u64,
    busy: bool,
    writing: bool,
    searched: bool,
    error: String,
    changed: Option<usize>,
    focus: u64,
}
// Focus tracking stays isolated from Search so focusing controls does not rebuild results.
#[derive(Default, PartialEq, Eq)]
struct PanelFocused(bool);

fn panel_focused() -> Signal<PanelFocused> {
    crate::projects::local::<PanelFocused>()
}

// The result tree does not depend on replacement text until a preview is requested.
#[derive(Default)]
struct Replacement(String);

fn replacement() -> Signal<Replacement> {
    crate::projects::local::<Replacement>()
}

fn state() -> Signal<Search> {
    crate::projects::local::<Search>()
}
pub(crate) fn reset_workspace() {
    let job = state().with_untracked(|s| s.job.wrapping_add(1));
    state().set(Search {
        job,
        ..Default::default()
    });
    replacement().set(Replacement::default());
    panel_focused().set(PanelFocused(false));
    dialog::reset_workspace();
    scopes::reset_workspace();
}
fn reset(root: PathBuf) {
    let mut reset_extras = false;
    state().update(|s| {
        if s.root.as_ref() != Some(&root) {
            reset_extras = true;
            *s = Search {
                root: Some(root),
                job: s.job + 1,
                ..Default::default()
            };
        }
    });
    if reset_extras {
        replacement().set(Replacement::default());
        panel_focused().set(PanelFocused(false));
    }
}
pub(crate) fn open_directory(directory: PathBuf) {
    crate::workspace::open_search(false, Some(directory));
}

pub(crate) fn focus_panel() {
    state().update(|s| s.focus += 1);
}

pub(crate) fn toggle_or_focus_panel() {
    let visible = store::LeftToolTab::Search.visible();
    let focused = visible && panel_focused().with_untracked(|f| f.0);
    if !visible {
        store::select_left_stripe_tab(store::LeftToolTab::Search);
        focus_panel();
    } else if !focused {
        store::dock::ensure_tool(store::LeftToolTab::Search);
        focus_panel();
    } else {
        store::select_left_stripe_tab(store::LeftToolTab::Search);
        crate::projects::after_render(|| {
            crate::plugins::EditorTarget::active().focus_source();
        });
    }
}

// A search directory restricts the file set. History and replacement
// transactions always belong to its containing workspace folder.
fn search_root() -> PathBuf {
    state()
        .with_untracked(|s| {
            s.directory.as_ref().and_then(|d| {
                store::workspace_folders()
                    .into_iter()
                    .filter(|root| d.starts_with(root))
                    .max_by_key(|p| p.components().count())
            })
        })
        .unwrap_or_else(store::current_project_root)
}
fn options() -> WorkspaceSearchOptions {
    let root = search_root();
    state().with_untracked(|s| {
        let mut opts = s.options.clone();
        opts.direct_children = s.mode == dialog::Mode::Directory && s.shallow;
        opts.scope = if let Some(dir) = &s.directory {
            Some(
                dir.strip_prefix(&root)
                    .ok()
                    .map(|p| p.to_path_buf())
                    .into_iter()
                    .collect(),
            )
        } else {
            s.scope.files(&root)
        };
        opts
    })
}

pub(crate) fn open(replacing: bool, directory: Option<PathBuf>) {
    reset(store::current_project_root());
    if state().with_untracked(|s| s.directory != directory) {
        edit(|s| {
            s.mode = if directory.is_some() {
                dialog::Mode::Directory
            } else {
                dialog::Mode::Project
            };
            s.directory = directory;
            s.scope = Scope::All
        });
    }
    state().update(|s| {
        if s.writing {
            return;
        }
        s.job += 1;
        s.busy = false;
        s.replacing = replacing;
        if s.directory.is_some() {
            s.mode = dialog::Mode::Directory;
        }
        s.focus += 1;
        s.preview = None;
    });
}
fn edit(change: impl FnOnce(&mut Search)) {
    state().update(|s| {
        if s.writing {
            return;
        }
        change(s);
        s.job += 1;
        s.busy = false;
        s.preview = None;
        s.error.clear();
        s.hits.clear();
        s.has_more = false;
        s.options.limit = PAGE + 1;
        s.searched = false;
        s.changed = None;
        s.folded.clear();
    });
    dialog::schedule();
}
fn masks(text: &str) -> Vec<String> {
    let mut depth = 0usize;
    text.split(|c| {
        match c {
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && matches!(c, ',' | ';')
    })
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_owned)
    .collect()
}

fn job<T: Send + 'static>(
    writing: bool,
    task: impl FnOnce(
        &dyn open_deveco_core::ProjectService,
        &std::path::Path,
    ) -> open_deveco_core::CoreResult<T>
    + Send
    + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let root = store::current_project_root();
    if state().with_untracked(|s| s.busy) {
        return;
    }
    state().update(|s| {
        s.busy = true;
        s.writing = writing;
        s.job += 1;
        s.error.clear();
        s.changed = None;
    });
    let id = state().with_untracked(|s| s.job);
    let project = app_services().project;
    let dir = search_root();
    if dir != root
        && !store::workspace_folders()
            .iter()
            .any(|base| dir.starts_with(base))
    {
        state().update(|s| {
            s.busy = false;
            s.writing = false;
            s.preview = None;
            s.error = nsh_core::t!("failures.workspace_root");
        });
        return;
    }
    crate::plugins::background_task(
        move |_| task(project.as_ref(), &dir).map_err(|e| e.to_string()),
        move |result| {
            if store::current_project_root() != root || state().with_untracked(|s| s.job != id) {
                return;
            }
            state().update(|s| {
                s.busy = false;
                s.writing = false;
            });
            match result {
                Ok(value) => done(value),
                Err(message) => state().update(|s| {
                    s.preview = None;
                    s.error = message;
                }),
            }
        },
    );
}
fn search() {
    let options = options();
    if options.query.is_empty() {
        return;
    }
    let buffers = store::search_buffers(&search_root());
    let next = state().with_untracked(|s| {
        if s.has_more && options.limit > s.hits.len() + 1 {
            s.hits.len()
        } else {
            0
        }
    });
    job(
        false,
        move |p, root| p.search_workspace_buffers(root, &options, &buffers),
        move |mut hits| {
            state().update(|s| {
                s.has_more = hits.len() >= s.options.limit;
                if s.has_more {
                    hits.truncate(s.options.limit - 1);
                }
                s.hits = hits;
                s.preview = None;
                s.folded.clear();
                s.searched = true;
            });
            dialog::found(next);
        },
    );
}
fn copy_line(hit: WorkspaceSearchMatch) {
    let root = search_root();
    let ticket = state().with_untracked(|s| s.job);
    let options = state().with_untracked(|s| s.options.clone());
    let project = app_services().project;
    let buffer = store::dirty_search_content(&hit.full_path);
    let path = hit.full_path.clone();
    let original = buffer.clone();
    let folder = root.clone();
    crate::plugins::background_task(
        move |_| {
            project
                .workspace_search_line(&folder, &options, &hit, buffer.as_deref())
                .map_err(|e| e.to_string())
        },
        move |result| {
            if search_root() != root || state().with_untracked(|s| s.job != ticket) {
                return;
            }
            if let Ok(Some(line)) = result
                && store::dirty_search_content(&path) == original
            {
                state().update(|s| s.error.clear());
                store::copy_text_to_clipboard(&nsh_core::t!("context.copy_line"), line);
            } else {
                state().update(|s| s.error = nsh_core::t!("lookup.stale_line"));
            }
        },
    );
}

fn preview(selection: Option<WorkspaceSearchMatch>) {
    if blocked() {
        return;
    }
    let request = WorkspaceReplaceRequest {
        options: options(),
        replacement: replacement().with_untracked(|v| v.0.clone()),
        selection,
    };
    let original = request.clone();
    job(
        false,
        move |p, root| p.preview_workspace_replace(root, &request),
        move |preview| {
            state().update(|s| {
                if preview.files.is_empty() {
                    s.error = nsh_core::t!("lookup.no_change");
                } else {
                    s.preview = Some((original, preview));
                }
            })
        },
    );
}
fn confirm() {
    let Some((request, preview)) = state().with_untracked(|s| s.preview.clone()) else {
        return;
    };
    let root = search_root();
    let targets = preview
        .files
        .iter()
        .map(|f| root.join(&f.relative_path))
        .collect::<BTreeSet<_>>();
    if store::has_dirty_path(|path| targets.contains(path)) {
        state().update(|s| s.error = nsh_core::t!("lookup.dirty"));
        return;
    }
    if dialog::visible() {
        dialog::remember();
    }
    job(
        true,
        move |p, root| p.replace_workspace_text(root, &request, &preview),
        move |report| {
            let paths = report
                .changed_files
                .iter()
                .map(|f| root.join(f))
                .collect::<Vec<_>>();
            store::files_written(&paths);
            state().update(|s| {
                s.preview = None;
                s.hits.clear();
                s.searched = false;
            });
            search();
            state().update(|s| s.changed = Some(report.replacements));
        },
    );
}

fn row() -> View {
    view()
        .flex_row()
        .items_center()
        .w_full()
        .min_w(px(0.))
        .gap_1()
}
fn busy() -> bool {
    state().with(|s| s.busy)
}
fn locked() -> bool {
    state().with(|s| s.writing)
}
fn replacing() -> bool {
    state().with(|s| s.replacing)
}
fn filters() -> bool {
    state().with(|s| s.show_filters)
}
fn blocked() -> bool {
    busy() || state().with(|s| s.options.query.is_empty())
}
fn scope_key(scope: SearchLexicalScope) -> &'static str {
    match scope {
        SearchLexicalScope::Anywhere => "lookup.scope_anywhere",
        SearchLexicalScope::InComments => "lookup.scope_comments",
        SearchLexicalScope::InStringLiterals => "lookup.scope_strings",
        SearchLexicalScope::ExceptComments => "lookup.scope_except_comments",
        SearchLexicalScope::ExceptStringLiterals => "lookup.scope_except_strings",
        SearchLexicalScope::ExceptCommentsAndStringLiterals => "lookup.scope_except_both",
    }
}
fn scope_menu() -> impl IntoElement {
    let label = move || {
        let scope = state().with(|s| s.options.lexical_scope);
        SharedString::from(format!(
            "{}: {}",
            nsh_core::t!("lookup.scope"),
            nsh_core::t!(scope_key(scope))
        ))
    };
    let mut menu = popup_menu().trigger(
        view()
            .test_id("search.lexical_scope")
            .w(px(26.))
            .h(px(26.))
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(|| theme().radius)
            .cursor_pointer()
            .focusable(true)
            .accessible(true)
            .label(label)
            .tooltip(hint_tooltip(label))
            .bg(move || {
                if state().with(|s| s.options.lexical_scope.requires_lexical_ranges()) {
                    theme().sidebar_primary
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            })
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(lucide_icon(Lucide::Funnel, 14.5, || {
                color(theme().sidebar_foreground)
            })),
    );
    for scope in SearchLexicalScope::ALL {
        menu = menu.child(icon_menu_radio_action(
            move || state().with(|s| s.options.lexical_scope == scope),
            tr(scope_key(scope)),
            move || edit(|s| s.options.lexical_scope = scope),
        ));
    }
    menu
}
fn header() -> View {
    let field = element_ref();
    let directory = computed(|| state().with(|s| s.directory.clone()));
    crate::controls::viewport::reveal_field(field);
    let serial = computed(|| state().with(|s| s.focus));
    effect(move || {
        if serial.get() > 0 {
            nsh_core::element::after_render(move || {
                field.focus();
            });
        }
    });
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .p_2()
        .border_b_1()
        .border_color(|| theme().sidebar_border)
        .child(
            row()
                .child(
                    crate::controls::command_button(
                        Lucide::Replace,
                        "lookup.files",
                        replacing,
                        || {
                            state().update(|s| {
                                s.job += 1;
                                s.busy = false;
                                s.replacing = !s.replacing;
                                s.preview = None
                            })
                        },
                    )
                    .disabled(locked)
                    .test_id("search.mode"),
                )
                .child(when(dialog::visible, dialog::history_button))
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(28.))
                        .element_ref(&field)
                        .auto_focus(true)
                        .test_id("search.query")
                        .value(|| state().with(|s| s.options.query.clone()))
                        .placeholder(tr_string("panels.search_placeholder"))
                        .disabled(locked)
                        .on_change(|v: &str| edit(|s| s.options.query = v.into()))
                        .on_submit(|_: &str| {
                            if dialog::visible() {
                                dialog::remember();
                            }
                            search();
                        }),
                )
                .child(
                    icon_button(Lucide::ListFilter, tr("lookup.filter"), filters, || {
                        state().update(|s| s.show_filters = !s.show_filters)
                    })
                    .test_id("search.filters"),
                ),
        )
        .child(when(
            move || directory.get().is_some(),
            move || {
                row()
                    .child(lucide_icon(Lucide::Folder, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(move || {
                            SharedString::from(
                                directory.get().unwrap_or_default().display().to_string(),
                            )
                        })
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .test_id("search.directory"),
                    )
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("modals.close"),
                            || false,
                            || {
                                edit(|s| {
                                    s.directory = None;
                                    s.mode = dialog::Mode::Project;
                                    s.scope = Scope::All;
                                })
                            },
                        )
                        .disabled(locked)
                        .test_id("search.clear_directory"),
                    )
            },
        ))
        .child(when(replacing, || {
            row()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(28.))
                        .test_id("search.value")
                        .value(|| replacement().with(|s| s.0.clone()))
                        .placeholder(tr_string("lookup.replace"))
                        .disabled(locked)
                        .on_change(|v: &str| {
                            if state().with_untracked(|s| s.writing) {
                                return;
                            }
                            replacement().set(Replacement(v.into()));
                            if state().with_untracked(|s| {
                                !s.busy
                                    && s.preview.is_none()
                                    && s.changed.is_none()
                                    && s.error.is_empty()
                            }) {
                                return;
                            }
                            state().update(|s| {
                                s.job += 1;
                                s.busy = false;
                                s.preview = None;
                                s.changed = None;
                                s.error.clear();
                            })
                        })
                        .on_submit(|_: &str| preview(None)),
                )
                .child(
                    icon_button(
                        Lucide::ReplaceAll,
                        tr("lookup.all"),
                        || false,
                        || preview(None),
                    )
                    .test_id("search.all")
                    .disabled(blocked),
                )
        }))
        .child(
            row()
                .child(
                    icon_button(
                        Lucide::CaseSensitive,
                        tr("panels.search_case"),
                        || state().with(|s| s.options.case_sensitive),
                        || edit(|s| s.options.case_sensitive = !s.options.case_sensitive),
                    )
                    .disabled(locked),
                )
                .child(
                    icon_button(
                        Lucide::WholeWord,
                        tr("lookup.word"),
                        || state().with(|s| s.options.whole_word),
                        || edit(|s| s.options.whole_word = !s.options.whole_word),
                    )
                    .disabled(locked)
                    .test_id("search.word"),
                )
                .child(
                    icon_button(
                        Lucide::Regex,
                        tr("lookup.regex"),
                        || state().with(|s| s.options.use_regex),
                        || edit(|s| s.options.use_regex = !s.options.use_regex),
                    )
                    .disabled(locked)
                    .test_id("search.regex"),
                )
                .child(scope_menu())
                .child(view().flex_1())
                .child(
                    primary_button(tr("panels.search_btn"), search)
                        .test_id("search.go")
                        .h(px(26.))
                        .disabled(blocked),
                ),
        )
        .child(when(
            || state().with(|s| s.options.lexical_scope.requires_lexical_ranges()),
            || {
                view()
                    .flex_col()
                    .gap_1()
                    .w_full()
                    .child(
                        text(move || {
                            SharedString::from(format!(
                                "{}: {}",
                                nsh_core::t!("lookup.scope"),
                                nsh_core::t!(scope_key(
                                    state().with(|s| { s.options.lexical_scope })
                                ))
                            ))
                        })
                        .test_id("search.lexical_scope.active")
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(tr("lookup.scope_support"))
                            .test_id("search.lexical_scope.hint")
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        ))
        .child(when(filters, || {
            view()
                .flex_col()
                .gap_1()
                .w_full()
                .child(
                    text_field()
                        .test_id("search.include")
                        .w_full()
                        .placeholder(tr_string("lookup.include"))
                        .value(|| state().with(|s| s.include.clone()))
                        .disabled(locked)
                        .on_change(|v: &str| {
                            edit(|s| {
                                s.include = v.into();
                                s.options.include_globs = masks(v)
                            })
                        })
                        .on_submit(|_: &str| search()),
                )
                .child(
                    text_field()
                        .test_id("search.exclude")
                        .w_full()
                        .placeholder(tr_string("lookup.exclude"))
                        .value(|| state().with(|s| s.exclude.clone()))
                        .disabled(locked)
                        .on_change(|v: &str| {
                            edit(|s| {
                                s.exclude = v.into();
                                s.options.exclude_globs = masks(v)
                            })
                        })
                        .on_submit(|_: &str| search()),
                )
                .child(crate::controls::state_checkbox(
                    tr("lookup.ignore"),
                    || {
                        if state().with(|s| s.options.respect_gitignore) {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }
                    },
                    locked,
                    |checked| edit(|s| s.options.respect_gitignore = checked),
                ))
        }))
}

fn summary(matches: usize, files: usize) -> SharedString {
    format!(
        "{} {matches}   ·   {} {files}",
        nsh_core::t!("lookup.matches"),
        nsh_core::t!("lookup.count")
    )
    .into()
}
fn results(s: &Search, rows: crate::controls::rows::Rows) -> View {
    let mut list = view().w_full().min_w(px(0.)).flex_col().gap_1().p_2();
    if let Some(n) = s.changed {
        list = list.child(
            text(SharedString::from(format!(
                "{} {n}",
                nsh_core::t!("lookup.changed")
            )))
            .text_color(crate::theme::success)
            .text_size(px(12.)),
        );
    }
    if !s.error.is_empty() {
        list = list.child(
            text(SharedString::from(s.error.clone()))
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        );
    }
    if s.busy {
        return list.child(crate::controls::spinner_icon(16., || color(theme().ring)));
    }
    if let Some((_, p)) = &s.preview {
        list = list
            .child(
                text(tr("lookup.preview"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.)),
            )
            .child(text(summary(p.occurrences, p.files.len())).text_size(px(12.)))
            .child(
                row()
                    .child(primary_button(tr("lookup.confirm"), confirm).test_id("search.confirm"))
                    .child(
                        secondary_button(tr("modals.cancel"), || {
                            state().update(|s| {
                                s.preview = None;
                                s.error.clear()
                            })
                        })
                        .test_id("search.cancel"),
                    ),
            );
        for file in &p.files {
            list = list
                .child(
                    text(SharedString::from(format!(
                        "{}  ({})",
                        file.relative_path, file.occurrences
                    )))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    text(SharedString::from(format!("− {}", file.before)))
                        .text_color(|| theme().destructive)
                        .text_size(px(12.)),
                )
                .child(
                    text(SharedString::from(format!("+ {}", file.after)))
                        .text_color(crate::theme::success)
                        .text_size(px(12.)),
                );
        }
        return list;
    }
    if s.hits.is_empty() {
        return list.child(
            text(tr(if s.searched {
                "panels.search_no_matches"
            } else {
                "panels.search_empty"
            }))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    }
    let mut groups = BTreeMap::<&str, Vec<&WorkspaceSearchMatch>>::new();
    for hit in &s.hits {
        groups.entry(&hit.relative_path).or_default().push(hit);
    }
    list = list.child(
        text(summary(s.hits.len(), groups.len()))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
    );
    if s.has_more {
        list = list.child(secondary_button(tr("find_window.more"), dialog::more).disabled(busy));
    }
    let mut rank = 0;
    for (path, hits) in groups {
        let folded = s.folded.contains(path);
        let id = path.to_owned();
        let group_file = hits.first().map(|h| h.full_path.clone());
        let header = rows
            .group(rank, !folded, move || {
                state().update(|s| {
                    if !s.folded.remove(&id) {
                        s.folded.insert(id.clone());
                    }
                })
            })
            .w_full()
            .min_w(px(0.))
            .h(px(26.))
            .flex_row()
            .items_center()
            .gap_1()
            .rounded(px(4.))
            .hover(|v| v.bg(|| theme().sidebar_accent))
            .child(lucide_icon(
                if folded {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                },
                13.,
                || color(theme().muted_foreground),
            ))
            .child(
                text(SharedString::from(path.to_owned()))
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .flex_1(),
            )
            .child(
                text(hits.len().to_string())
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            );
        let mut group_menu = Vec::new();
        if let Some(group_path) = group_file {
            let abs = group_path.clone();
            let rel = group_path.clone();
            let name = group_path;
            group_menu.push(
                context_submenu(
                    Some(Lucide::Copy),
                    tr("tab_menu.copy_path"),
                    [
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_abs"),
                            None,
                            || false,
                            move || store::copy_path(&abs, store::CopyPathKind::Absolute),
                        )
                        .into_element(),
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_rel"),
                            None,
                            || false,
                            move || store::copy_path(&rel, store::CopyPathKind::Relative),
                        )
                        .into_element(),
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_name"),
                            None,
                            || false,
                            move || store::copy_path(&name, store::CopyPathKind::FileName),
                        )
                        .into_element(),
                    ],
                )
                .into_element(),
            );
            group_menu.push(menu_divider().into_element());
        }
        group_menu.push(
            context_menu_action(
                Some(Lucide::ChevronsUpDown),
                tr("explorer.expand_all"),
                None,
                || false,
                || state().update(|s| s.folded.clear()),
            )
            .into_element(),
        );
        group_menu.push(
            context_menu_action(
                Some(Lucide::ChevronsDownUp),
                tr("explorer.collapse_all"),
                None,
                || false,
                || {
                    state().update(|s| {
                        let keys: Vec<_> = s.hits.iter().map(|h| h.relative_path.clone()).collect();
                        s.folded.extend(keys);
                    })
                },
            )
            .into_element(),
        );
        list = list.child(with_context_menu(header, group_menu));
        rank += 1;
        if folded {
            continue;
        }
        for hit in hits {
            let file = hit.full_path.clone();
            let open_file = hit.full_path.clone();
            let abs_file = hit.full_path.clone();
            let rel_file = hit.full_path.clone();
            let name_file = hit.full_path.clone();
            let line_copy = hit.clone();
            let (line, col) = (hit.line, hit.column);
            let loc = format!("{path}:{line}:{col}");
            let at = rank;
            rank += 1;
            let mut item = row().pl_3().child(
                rows.leaf(move || at, 1)
                    .accessibility_label(SharedString::from(loc))
                    .flex_1()
                    .min_w(px(0.))
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .h(px(25.))
                    .rounded(px(3.))
                    .hover(|v| v.bg(|| theme().sidebar_accent))
                    .on_press(move || store::open_diagnostic_location(file.clone(), line, col))
                    .child(
                        text(SharedString::from(format!("{line}:{col}")))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(SharedString::from(hit.preview.clone()))
                            .truncate()
                            .flex_1()
                            .text_size(px(12.)),
                    ),
            );
            if s.replacing {
                let choice = hit.clone();
                item = item.child(crate::controls::command_button(
                    Lucide::Replace,
                    "lookup.replace",
                    || false,
                    move || preview(Some(choice.clone())),
                ));
            }
            let match_menu = vec![
                context_menu_action(
                    Some(Lucide::FileCode),
                    tr("context.open"),
                    None,
                    || false,
                    move || store::open_diagnostic_location(open_file.clone(), line, col),
                )
                .into_element(),
                context_menu_action(
                    Some(Lucide::Copy),
                    tr("context.copy_line"),
                    None,
                    || false,
                    move || copy_line(line_copy.clone()),
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::Copy),
                    tr("tab_menu.copy_path"),
                    [
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_abs"),
                            None,
                            || false,
                            move || store::copy_path(&abs_file, store::CopyPathKind::Absolute),
                        )
                        .into_element(),
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_rel"),
                            None,
                            || false,
                            move || store::copy_path(&rel_file, store::CopyPathKind::Relative),
                        )
                        .into_element(),
                        context_menu_action(
                            None,
                            tr("tab_menu.copy_name"),
                            None,
                            || false,
                            move || store::copy_path(&name_file, store::CopyPathKind::FileName),
                        )
                        .into_element(),
                    ],
                )
                .into_element(),
            ];
            list = list.child(with_context_menu(item, match_menu));
        }
    }
    list
}

pub fn search_panel_body() -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    let panel = element_ref();
    panel.on_focus_in(|| panel_focused().set(PanelFocused(true)));
    panel.on_focus_out(|| panel_focused().set(PanelFocused(false)));
    nsh_core::element::cleanup(|| panel_focused().set(PanelFocused(false)));
    effect(move || {
        if panel_focused().with(|f| f.0) {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if !crate::modals::is_open() && !dialog::visible() {
                        let has_preview = state().with_untracked(|s| s.preview.is_some());
                        if has_preview {
                            state().update(|s| {
                                s.preview = None;
                                s.error.clear();
                            });
                        } else {
                            crate::plugins::EditorTarget::active().focus_source();
                        }
                    }
                },
            );
        }
    });
    effect(|| {
        let root = store::current_project_root();
        if state().with_untracked(|s| s.root.as_ref() != Some(&root)) {
            reset(root);
        }
    });
    view()
        .test_id("search.panel")
        .element_ref(&panel)
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .text_color(|| theme().sidebar_foreground)
        .child(header())
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || state().with(|s| results(s, rows)))),
        )
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, Diagnostic, LanguageId,
        LanguageToolchainReport, LanguageToolchainService, LogRecordLevel, LogService, LspService,
        OutlineSymbol, PreviewService, PreviewState, ProfileSampleKind, ProfilerService,
        ProjectInfo, ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry,
        SdkDownloadProgress, SdkInstalledVersion, SdkPackageInfo, SdkService, TerminalService,
        ToolchainSettings,
    };

    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;

    static SEARCH_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct SearchMockProject {
        roots: Arc<Mutex<Vec<PathBuf>>>,
        calls: Arc<Mutex<Vec<(String, bool, usize)>>>,
        writes: Arc<Mutex<Vec<WorkspaceReplaceRequest>>>,
        matches: Vec<WorkspaceSearchMatch>,
    }

    impl LspService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-lsp"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, c: &str) -> CoreResult<String> {
            Ok(c.to_owned())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl ProjectService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-search-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "SearchTest".to_owned(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn save_preferences(&self, _: &open_deveco_core::IdePreferences) -> CoreResult<()> {
            Ok(())
        }
        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok("Text('Hello Harmony')".into())
        }
        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn preview_workspace_replace(
            &self,
            _: &Path,
            req: &WorkspaceReplaceRequest,
        ) -> CoreResult<WorkspaceReplacePreview> {
            assert!(!req.options.query.is_empty());
            Ok(WorkspaceReplacePreview {
                occurrences: 1,
                files: vec![open_deveco_core::WorkspaceFilePreview {
                    relative_path: self.matches[0].relative_path.clone(),
                    occurrences: 1,
                    before: self.matches[0].preview.clone(),
                    after: req.replacement.clone(),
                    fingerprint: [0; 32],
                }],
            })
        }
        fn replace_workspace_text(
            &self,
            _: &Path,
            req: &WorkspaceReplaceRequest,
            _: &WorkspaceReplacePreview,
        ) -> CoreResult<open_deveco_core::WorkspaceReplaceReport> {
            self.writes.lock().unwrap().push(req.clone());
            Ok(open_deveco_core::WorkspaceReplaceReport {
                replacements: 1,
                changed_files: vec![self.matches[0].relative_path.clone()],
            })
        }
        fn workspace_search_line(
            &self,
            _: &Path,
            _: &WorkspaceSearchOptions,
            hit: &WorkspaceSearchMatch,
            _: Option<&str>,
        ) -> CoreResult<Option<String>> {
            assert_eq!(hit, &self.matches[0]);
            Ok(Some(format!("\t{}  ", hit.preview)))
        }
        fn search_workspace_buffers(
            &self,
            root: &Path,
            opts: &WorkspaceSearchOptions,
            buffers: &std::collections::BTreeMap<PathBuf, String>,
        ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
            let mut hits = self.search_workspace(root, opts)?;
            for (path, content) in buffers {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                hits.retain(|m| m.relative_path != relative);
                for (line, text) in content.lines().enumerate() {
                    if let Some(at) = text.find(&opts.query) {
                        hits.push(WorkspaceSearchMatch {
                            full_path: path.clone(),
                            relative_path: relative.clone(),
                            line: line as u32 + 1,
                            column: text[..at].encode_utf16().count() as u32 + 1,
                            preview: text.to_owned(),
                        });
                    }
                }
            }
            Ok(hits)
        }
        fn search_workspace(
            &self,
            root: &Path,
            opts: &WorkspaceSearchOptions,
        ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
            if let Some(scope) = &opts.scope {
                assert_eq!(scope, &BTreeSet::from([PathBuf::from("entry")]));
            }
            self.search_workspace_text(root, &opts.query, opts.case_sensitive, opts.limit)
        }
        fn search_workspace_text(
            &self,
            root: &Path,
            query: &str,
            case_sensitive: bool,
            limit: usize,
        ) -> CoreResult<Vec<WorkspaceSearchMatch>> {
            self.roots.lock().unwrap().push(root.to_owned());
            self.calls
                .lock()
                .unwrap()
                .push((query.to_owned(), case_sensitive, limit));
            Ok(self
                .matches
                .iter()
                .filter(|m| {
                    if case_sensitive {
                        m.preview.contains(query)
                    } else {
                        m.preview.to_lowercase().contains(&query.to_lowercase())
                    }
                })
                .take(limit)
                .cloned()
                .collect())
        }
    }

    impl SdkService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-sdk"
        }
        fn scan_installed_versions(&self, _: &Path) -> CoreResult<Vec<SdkInstalledVersion>> {
            Ok(Vec::new())
        }
        fn list_sdk_packages(
            &self,
            _: &Path,
            _: Option<&str>,
            _: Option<&str>,
        ) -> CoreResult<Vec<SdkPackageInfo>> {
            Ok(Vec::new())
        }
        fn install_sdk_packages(
            &self,
            root: &Path,
            _: &[SdkPackageInfo],
            _: Option<&str>,
            _: Option<&str>,
            _: &(dyn Fn(SdkDownloadProgress) + Send + Sync),
            _: &(dyn Fn() -> bool + Send + Sync),
        ) -> CoreResult<Vec<SdkInstalledVersion>> {
            self.scan_installed_versions(root)
        }
        fn uninstall_sdk_package(&self, _: &Path, _: &str, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
    }

    impl BuildService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-build"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            Err(CoreError::NotImplemented("build"))
        }
    }
    impl DeviceService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            Ok(())
        }
    }
    impl DapService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            Err(CoreError::NotImplemented("dap"))
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            Ok(())
        }
    }
    impl PreviewService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-preview"
        }
        fn state(&self) -> PreviewState {
            PreviewState::Stopped
        }
        fn start_preview(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn stop_preview(&self) -> CoreResult<()> {
            Ok(())
        }
    }
    impl ProfilerService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
    }
    impl TerminalService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-terminal"
        }
        fn open_session(&self, _: &Path, _: Option<&Path>, _: u16, _: u16) -> CoreResult<u64> {
            Err(CoreError::NotImplemented("terminal"))
        }
        fn write_input(&self, _: u64, _: &[u8]) -> CoreResult<()> {
            Ok(())
        }
        fn resize_session(&self, _: u64, _: u16, _: u16) -> CoreResult<()> {
            Ok(())
        }
        fn drain_output(&self, _: u64) -> CoreResult<Option<Vec<u8>>> {
            Ok(None)
        }
        fn close_session(&self, _: u64) -> CoreResult<()> {
            Ok(())
        }
    }
    impl LogService for SearchMockProject {
        fn name(&self) -> &'static str {
            "mock-log"
        }
        fn level(&self) -> LogRecordLevel {
            LogRecordLevel::Error
        }
        fn set_level(&self, _: LogRecordLevel) {}
        fn log_dir(&self) -> PathBuf {
            PathBuf::from("logs")
        }
        fn current_log_file(&self) -> PathBuf {
            PathBuf::from("logs/test.log")
        }
        fn write(&self, _: LogRecordLevel, _: &str, _: &str) -> CoreResult<bool> {
            Ok(false)
        }
        fn recent_lines(&self, _: usize) -> CoreResult<Vec<String>> {
            Ok(Vec::new())
        }
    }
    struct MockLang(LanguageId, &'static str);
    impl LanguageToolchainService for MockLang {
        fn name(&self) -> &'static str {
            self.1
        }
        fn language(&self) -> LanguageId {
            self.0
        }
        fn detect_toolchain(
            &self,
            _: Option<&Path>,
            _: &ToolchainSettings,
        ) -> LanguageToolchainReport {
            LanguageToolchainReport {
                language: self.0,
                backend_name: self.1.to_owned(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: Vec::new(),
                notes: String::new(),
            }
        }
        fn build_command_preview(
            &self,
            _: &Path,
            _: &ToolchainSettings,
        ) -> CoreResult<Vec<String>> {
            Err(CoreError::NotImplemented(self.1))
        }
    }

    #[test]
    fn glob_list_keeps_brace_alternatives() {
        assert_eq!(
            masks("*.{ets,ts}, *.js;foo/[a,b]"),
            ["*.{ets,ts}", "*.js", "foo/[a,b]"]
        );
    }
    fn install_search_mock(mock: Arc<SearchMockProject>) {
        set_app_services(AppServices {
            ai: None,
            tests: app_services().tests,
            plugins: Arc::new(open_deveco_core::plugin::NoPlugins),
            plugin_tools: Arc::new(open_deveco_core::plugin::NoTools),
            syntax: Arc::new(open_deveco_core::NoSyntax),
            lsp: mock.clone(),
            project: mock.clone(),
            sdk: mock.clone(),
            build: mock.clone(),
            device: mock.clone(),
            dap: mock.clone(),
            preview: mock.clone(),
            profiler: mock.clone(),
            terminal: mock.clone(),
            log: mock,
            cj: Arc::new(MockLang(LanguageId::Cangjie, "mock-cj")),
            rs: Arc::new(MockLang(LanguageId::Rust, "mock-rs")),
            cpp: Arc::new(MockLang(LanguageId::Cpp, "mock-cpp")),
        });
    }

    #[component]
    fn SearchWindowHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Find files", || {
                crate::workspace::open_search(false, None)
            }))
            .child(window())
            .child(scope_window())
            .child(when(store::show_bottom_panel, pinned))
    }

    #[test]
    fn live_find_opens_a_source_preview_and_keeps_distinct_tabs() -> Result<(), String> {
        let _lock = SEARCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreServices(app_services());
        let calls = Arc::new(Mutex::new(Vec::new()));
        install_search_mock(Arc::new(SearchMockProject {
            roots: Default::default(),
            writes: Default::default(),
            calls: calls.clone(),
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/Index.ets".into(),
                full_path: PathBuf::from("/tmp/Index.ets"),
                line: 1,
                column: 1,
                preview: "Text('Hello Harmony')".into(),
            }],
        }));
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SearchWindowHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = Size::new(px(1160.), px(840.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Find files")?;
        app.press("Find files")?;
        app.wait_for("id:search.query")?;
        app.type_text("id:search.query", "Hello")?;
        app.wait_for("id:find.match.0")?;
        app.wait_for("id:search.preview")?;
        app.press("id:search.pin")?;
        app.wait_for("id:find.tab.0")?;
        app.wait_for("id:find.preview")?;
        app.press("Find files")?;
        app.wait_for("id:search.query")?;
        app.clear("id:search.query")?;
        app.type_text("id:search.query", "Harmony")?;
        app.press("Open results in new tab")?;
        app.wait_for("id:search.preview")?;
        app.press("id:search.pin")?;
        app.wait_for("id:find.tab.1")?;
        app.press("id:find.tab.0")?;
        app.press("id:find.rerun")?;
        app.wait_for("id:find.preview")?;
        app.press("id:find.close.1")?;
        app.wait_for_gone("id:find.tab.1", std::time::Duration::from_secs(1))?;
        app.wait_for("id:find.tab.0")?;
        assert!(calls.lock().unwrap().iter().any(|v| v.0 == "Harmony"));
        Ok(())
    }

    #[component]
    fn SearchPanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::plugins::initialize();

        view()
            .w(px(252.0))
            .h(px(480.0))
            .flex_col()
            .bg(move || theme().sidebar)
            .child(search_panel_body())
            .child(secondary_button("In Directory", || {
                open_directory(store::current_project_root().join("entry"))
            }))
            .child(secondary_button("Unsaved", || {
                store::seed_dirty_project_file("entry/src/main/ets/pages/Index.ets")
            }))
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn search_panel_runs_async_search_toggles_case_and_renders_matches() -> Result<(), String> {
        let _lock = SEARCH_TEST_LOCK.lock().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let prev = app_services();
        let _restore = RestoreServices(prev);
        let writes = Arc::new(Mutex::new(Vec::new()));
        let roots = Arc::new(Mutex::new(Vec::new()));
        let mock = Arc::new(SearchMockProject {
            roots: roots.clone(),
            writes: writes.clone(),
            calls: calls.clone(),
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                full_path: PathBuf::from("/tmp/Index.ets"),
                line: 12,
                column: 5,
                preview: "Text('Hello Harmony')".to_owned(),
            }],
        });
        install_search_mock(mock);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SearchPanelHarness>());
        config.viewport = Size::new(Points(400.0), Points(520.0));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("headless search panel should start");

        app.wait_for("输入关键词在当前工作区源码与配置文件中全文检索。")?;
        app.press("id:search.mode")?;
        app.type_text("id:search.value", "value")?;
        app.press_key("enter")?;
        app.clear("id:search.value")?;
        assert!(!app.screen().enabled("id:search.all")?);
        assert!(!app.screen().matches("id:search.confirm")?);
        app.press("id:search.mode")?;
        app.press("区分大小写")?;
        app.type_text("在工作区中搜索文本...", "Harmony")?;
        app.press("搜索")?;

        app.wait_for("entry/src/main/ets/pages/Index.ets:12:5")?;
        app.wait_for("Text('Hello Harmony')")?;
        {
            let recorded = calls.lock().unwrap();
            assert_eq!(
                recorded.as_slice(),
                &[("Harmony".to_owned(), true, PAGE + 1)]
            );
        }

        app.right_click("Text('Hello Harmony')")?;
        app.press("复制当前行")?;
        app.wait_until(
            "copy the complete source line",
            std::time::Duration::from_secs(2),
            |screen| screen.clipboard() == Some("\tText('Hello Harmony')  "),
        )?;
        let path = "entry/src/main/ets/pages/Index.ets";
        app.press(path)?;
        app.wait_for_gone("Text('Hello Harmony')", std::time::Duration::from_secs(1))?;
        app.press_key("right")?;
        app.wait_for("Text('Hello Harmony')")?;
        app.press_key("down")?;
        app.press_key("left")?;
        app.press_key("left")?;
        app.wait_for_gone("Text('Hello Harmony')", std::time::Duration::from_secs(1))?;
        app.press(path)?;
        app.wait_for("Text('Hello Harmony')")?;

        app.press("id:search.mode")?;
        app.type_text("id:search.value", "World")?;
        app.press("id:search.all")?;
        app.wait_for("+ World")?;
        app.press("id:search.cancel")?;
        assert!(writes.lock().unwrap().is_empty());
        app.press("id:search.all")?;
        app.wait_for("id:search.confirm")?;
        app.press("id:search.confirm")?;
        app.wait_for("Text('Hello Harmony')")?;
        {
            let written = writes.lock().unwrap();
            assert_eq!(written.len(), 1);
            assert!(written[0].selection.is_none());
            assert_eq!(written[0].replacement, "World");
        }
        app.press("Unsaved")?;
        app.press("id:search.all")?;
        app.wait_for("id:search.confirm")?;
        app.press("id:search.confirm")?;
        app.wait_for("请先保存受影响文件的修改。")?;
        assert_eq!(writes.lock().unwrap().len(), 1);
        app.press("id:search.cancel")?;
        app.press("id:search.mode")?;
        // Case-sensitive mismatch shows no-matches card
        app.clear("Harmony")?;
        app.type_text("在工作区中搜索文本...", "harmony")?;
        app.press("搜索")?;
        app.wait_for("未找到匹配结果。")?;
        app.press("In Directory")?;
        app.wait_for("id:search.clear_directory")?;
        app.press("搜索")?;
        app.wait_for("未找到匹配结果。")?;
        {
            let recorded = roots.lock().unwrap();
            assert_eq!(recorded.last(), recorded.first());
        }
        app.press("id:search.clear_directory")?;
        app.wait_for_gone("id:search.directory", std::time::Duration::from_secs(1))?;
        app.press("搜索")?;
        app.wait_for("未找到匹配结果。")?;
        app.clear("harmony")?;
        app.type_text("在工作区中搜索文本...", "abc")?;
        app.press("搜索")?;
        app.wait_for("entry/src/main/ets/pages/Index.ets:1:1")?;
        let recorded = roots.lock().unwrap();
        assert_eq!(recorded.last(), recorded.first());
        Ok(())
    }

    #[component]
    fn SearchCopyHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();

        view()
            .w(px(320.0))
            .h(px(480.0))
            .flex_col()
            .bg(move || theme().sidebar)
            .child(search_panel_body())
            .child(text(|| format!("status={}", store::status_message())))
            .child(text(|| {
                let lines: Vec<_> = store::build_output::lines(store::build_output::Page::Build)
                    .into_iter()
                    .map(|l| l.to_string())
                    .collect();
                format!("build={}|{}", lines.len(), lines.join("\n"))
            }))
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn search_scope_menu_filters_preview_and_replace_requests() -> Result<(), String> {
        let _lock = SEARCH_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = app_services();
        let _restore = RestoreServices(prev);
        let writes = Arc::new(Mutex::new(Vec::new()));
        let mock = Arc::new(SearchMockProject {
            roots: Arc::new(Mutex::new(Vec::new())),
            writes: writes.clone(),
            calls: Arc::new(Mutex::new(Vec::new())),
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/src/main/ets/pages/Index.ets".to_owned(),
                full_path: PathBuf::from("/tmp/Index.ets"),
                line: 12,
                column: 5,
                preview: "Text('Hello Harmony')".to_owned(),
            }],
        });
        install_search_mock(mock);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SearchPanelHarness>());
        config.viewport = Size::new(Points(400.0), Points(520.0));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("headless search panel should start");

        app.wait_for("id:search.lexical_scope")?;
        app.press("id:search.lexical_scope")?;
        app.wait_for("注释")?;
        assert!(app.screen().shows("任何地方"));
        assert!(app.screen().shows("在字符串字面量中"));
        assert!(app.screen().shows("排除注释"));
        assert!(app.screen().shows("字符串字面量除外"));
        assert!(app.screen().shows("注释和字符串字面量除外"));
        app.press("注释")?;
        app.wait_for("id:search.lexical_scope.active")?;
        app.wait_for("id:search.lexical_scope.hint")?;
        assert!(app.screen().shows("搜索范围: 注释"));
        assert!(
            app.screen()
                .shows("范围过滤仅适用于有语法支持的文件；其余文件按代码处理。")
        );

        app.press("id:search.mode")?;
        app.type_text("在工作区中搜索文本...", "Hello")?;
        app.press("搜索")?;
        app.wait_for("Text('Hello Harmony')")?;
        app.type_text("id:search.value", "World")?;
        app.press("id:search.all")?;
        app.wait_for("id:search.confirm")?;
        app.press("id:search.confirm")?;
        app.wait_for("Text('Hello Harmony')")?;
        app.wait_until(
            "scoped replace request",
            std::time::Duration::from_secs(2),
            |_| writes.lock().unwrap().len() == 1,
        )?;
        {
            let written = writes.lock().unwrap();
            assert_eq!(
                written[0].options.lexical_scope,
                SearchLexicalScope::InComments
            );
            assert_eq!(written[0].replacement, "World");
        }
        Ok(())
    }

    #[test]
    fn search_copy_line_keeps_snippet_out_of_status_and_build_output() -> Result<(), String> {
        let _lock = SEARCH_TEST_LOCK.lock().unwrap();
        let prev = app_services();
        let _restore = RestoreServices(prev);
        let marker = "const token = 'UNIQUE_SEARCH_COPY_MARKER_323';";
        let mock = Arc::new(SearchMockProject {
            roots: Arc::new(Mutex::new(Vec::new())),
            writes: Arc::new(Mutex::new(Vec::new())),
            calls: Arc::new(Mutex::new(Vec::new())),
            matches: vec![WorkspaceSearchMatch {
                relative_path: "entry/src/main/ets/pages/Secret.ets".to_owned(),
                full_path: PathBuf::from("/tmp/Secret.ets"),
                line: 4,
                column: 15,
                preview: marker.to_owned(),
            }],
        });
        install_search_mock(mock);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SearchCopyHarness>());
        config.viewport = Size::new(Points(420.0), Points(540.0));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).expect("headless search copy harness");

        app.wait_for("Enter keywords to search across workspace source and config files.")?;
        app.type_text(
            "Search text in workspace...",
            "UNIQUE_SEARCH_COPY_MARKER_323",
        )?;
        app.press("id:search.go")?;
        app.wait_for(marker)?;

        app.right_click(marker)?;
        app.wait_for("Copy Line")?;
        app.press("Copy Line")?;
        app.wait_for("status=Copy requested")?;
        assert_eq!(
            app.screen().clipboard(),
            Some("\tconst token = 'UNIQUE_SEARCH_COPY_MARKER_323';  ")
        );
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|t| t.starts_with("status=") && t.contains("UNIQUE_SEARCH_COPY_MARKER_323"))
        );
        assert!(app.screen().shows("build=0|"));
        Ok(())
    }
}
