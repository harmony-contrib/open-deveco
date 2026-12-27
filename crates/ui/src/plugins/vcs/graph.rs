//! Full-width Git tool window. The branch list, commit graph and revision
//! files share a selection but never own the editor or the Commit tool window.
mod console;
mod details;
mod filters;
mod pages;
mod references;
use super::*;
use crate::{
    controls::{button, icon_button, item_background, lucide_icon, text_field},
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::element::{ImageSrc, KeyOptions, on_key_with};
use std::fmt::Write;
use vcs::GraphRow;

#[derive(Clone, Default)]
struct Log {
    root: PathBuf,
    rows: Arc<Vec<pages::Entry>>,
    excluded: std::collections::BTreeSet<PathBuf>,
    selected_root: PathBuf,
    serial: u64,
    request: u64,
    more: bool,
    busy: bool,
    branch: Option<vcs::GitRef>,
    filter: vcs::LogFilter,
    path: Option<String>,
    selected: Option<String>,
    compare: Option<String>,
    files: Arc<Vec<VcsChange>>,
    details: Option<Arc<vcs::Snapshot>>,
    loading_files: bool,
    error: Option<String>,
    root_errors: Vec<String>,
}

impl Log {
    // A pinned comparison may contain files absent from the selected commit.
    // Invalidate the file request even if both branches share the same tip.
    fn filter_by(&mut self, branch: Option<vcs::GitRef>) {
        if branch.is_some() {
            self.excluded.remove(&self.root);
        }
        self.branch = branch;
        self.request += 1;
        self.selected = None;
        self.compare = None;
        self.files = Arc::default();
        self.loading_files = false;
        self.rows = Arc::default();
        self.more = false;
    }
}

fn edit_search(change: impl FnOnce(&mut vcs::LogSearch), immediate: bool) {
    let state = crate::projects::local::<Log>();
    state.update(|s| {
        change(&mut s.filter.search);
        s.serial += 1;
        s.filter_by(s.branch.clone());
        s.busy = true;
    });
    if immediate {
        load(false);
        return;
    }
    let serial = state.with_untracked(|s| s.serial);
    crate::plugins::app_owner().run(move || {
        set_timeout(std::time::Duration::from_millis(180), move || {
            if state.with_untracked(|s| s.serial == serial) && visible() {
                load(false);
            }
        })
    });
}

pub(super) fn reset() {
    console::reset();
    preview::clear::<true>(true);
    crate::projects::local::<Log>().update(|s| {
        *s = Log {
            serial: s.serial + 1,
            request: s.request + 1,
            ..Log::default()
        }
    });
    filters::close();
    crate::projects::local::<references::Folders>().set(Default::default());
    crate::projects::local::<references::Search>().set(Default::default());
}

pub(crate) fn visible() -> bool {
    store::BottomTab::Git.visible()
}

pub(crate) fn toggle() {
    if visible() {
        store::select_bottom_stripe_tab(store::BottomTab::Git);
    } else {
        open(None);
    }
}

pub(crate) fn open(path: Option<String>) {
    let scoped = path.is_some();
    open_history(path, scoped);
}

pub(super) fn open_directory(relative: &str) {
    open_history((!relative.is_empty()).then(|| relative.to_owned()), true);
}

fn open_history(path: Option<String>, scoped: bool) {
    store::git::show_log();
    if store::git::selected().is_none() {
        return;
    }
    let state = crate::projects::local::<Log>();
    let old = state.get_untracked();
    if old.root != store::git::root() {
        crate::projects::local::<references::Folders>().set(Default::default());
        crate::projects::local::<references::Search>().set(Default::default());
    }
    state.set(Log {
        root: store::git::root(),
        serial: old.serial + 1,
        request: old.request + 1,
        excluded: if scoped {
            store::git::roots()
                .repos
                .into_iter()
                .filter(|r| r != &store::git::root())
                .collect()
        } else {
            Default::default()
        },
        path,
        ..Default::default()
    });
    preview::clear::<true>(false);
    filters::close();
    load(false);
}

/// Open the log scoped to one repository and jump directly to a commit.
pub(crate) fn open_commit(root: PathBuf, id: String) {
    store::git::show_log();
    if store::git::selected().as_ref() != Some(&root) && !store::git::select(root.clone()) {
        return;
    }
    let state = crate::projects::local::<Log>();
    let old = state.get_untracked();
    state.set(Log {
        root: root.clone(),
        serial: old.serial + 1,
        request: old.request + 1,
        excluded: store::git::roots()
            .repos
            .into_iter()
            .filter(|repo| repo != &root)
            .collect(),
        filter: vcs::LogFilter {
            search: vcs::LogSearch {
                text: id,
                jump: true,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    });
    preview::clear::<true>(false);
    filters::close();
    load(false);
}

pub(crate) fn refresh_if_open() {
    if visible() && store::git::selected().is_some() {
        if crate::projects::local::<Log>().with_untracked(|s| s.root != store::git::root()) {
            open(None);
        } else {
            let refs = store::git::references();
            if crate::projects::local::<Log>()
                .with_untracked(|s| s.branch.as_ref().is_some_and(|r| !refs.contains(r)))
            {
                crate::projects::local::<Log>().update(|s| s.filter_by(None));
            }
            load(false);
        }
    }
}

pub(super) fn read(
    root: PathBuf,
    op: Operation,
    complete: impl FnOnce(Result<Response, String>) + 'static,
) {
    let project = app_services().project;
    let source = root.clone();
    background_task(
        move |_| {
            project
                .git_vcs(
                    &source,
                    &Request {
                        provider: String::new(),
                        generation: 0,
                        operation: op,
                        git: None,
                        confirmation: None,
                    },
                )
                .map_err(|e| e.to_string())
        },
        move |result| {
            if store::git::roots().repos.contains(&root) {
                complete(result)
            }
        },
    );
}

fn load(append: bool) {
    let signal = crate::projects::local::<Log>();
    let state = signal.get_untracked();
    let serial = state.serial + 1;
    signal.update(|s| {
        s.serial = serial;
        s.busy = true;
        s.error = None;
    });
    pages::load(state, append, move |result| {
        if signal.with_untracked(|s| s.serial != serial) {
            return;
        }
        signal.update(|s| {
            s.busy = false;
            match result {
                Ok(page) => {
                    s.more = page.more;
                    s.root_errors = page.errors;
                    s.rows = Arc::new(page.rows);
                    if !s.rows.iter().any(|r| {
                        r.root == s.selected_root && Some(&r.commit.id) == s.selected.as_ref()
                    }) {
                        s.selected = None;
                        s.files = Arc::default();
                        s.loading_files = false;
                        s.request += 1;
                    }
                }
                Err(e) => s.error = Some(e),
            }
        });
        let ready = signal.get_untracked();
        if ready.selected.is_none()
            && let Some(first) = ready.rows.first()
        {
            select(first.root.clone(), first.commit.id.clone());
        }
    });
}

fn select(root: PathBuf, id: String) {
    let signal = crate::projects::local::<Log>();
    let state = signal.get_untracked();
    let request = state.request + 1;
    let same = state.selected_root == root;
    preview::clear::<true>(false);
    let from = state.compare.filter(|s| same && s != &id);
    signal.update(|s| {
        s.request = request;
        s.loading_files = true;
        s.details = None;
        s.files = Arc::default();
        s.selected_root = root.clone();
        if !same {
            s.compare = None;
        }
        s.selected = Some(id.clone());
        s.error = None;
    });
    read(
        root.clone(),
        Operation::Query(vcs::Query::Details { id: id.clone() }),
        move |result| {
            signal.update(|s| {
                if s.request != request {
                    return;
                }
                match result {
                    Ok(Response::Snapshot(data @ vcs::Snapshot::Details { .. })) => {
                        s.details = Some(Arc::new(data))
                    }
                    Err(e) => s.error = Some(e),
                    _ => log::warn!("Unexpected Git details result"),
                }
            });
        },
    );
    read(root, Operation::CommitFiles { id, from }, move |result| {
        signal.update(|s| {
            if s.request != request {
                return;
            }
            s.loading_files = false;
            match result {
                Ok(Response::CommitFiles { files }) => s.files = Arc::new(files),
                Err(e) => s.error = Some(e),
                _ => log::warn!("Unexpected Git file result"),
            }
        });
        if signal.with_untracked(|s| s.request == request) && preview::visible::<true>() {
            preview_first();
        }
    });
}

pub(super) fn preview_first() {
    let state = crate::projects::local::<Log>().get_untracked();
    if let Some(id) = state.selected
        && let Some(file) = state.files.first()
    {
        show_patch(
            state.selected_root,
            id,
            state.compare,
            Some(file.path.clone()),
            false,
        );
    }
}

fn show_patch(root: PathBuf, id: String, base: Option<String>, path: Option<String>, jump: bool) {
    let inline = !jump && path.is_some() && preview::visible::<true>();
    let op = match base.filter(|b| b != &id) {
        Some(from) => Operation::CompareCommits { from, to: id, path },
        None => Operation::CommitDiff { id, path },
    };
    if inline {
        preview::load::<true>(root, op);
    } else {
        super::diff_tabs::history_detail(root, op, jump);
    }
}

fn branch_action(icon: Lucide, key: &'static str, op: Operation) -> AnyElement {
    icon_button(
        icon,
        tr(key),
        || false,
        move || begin(Provider::git(), op.clone()),
    )
    .disabled(writing)
    .into_element()
}

// A lane holds the next expected parent. At a merge new parent lanes fork
// from the node. At a common ancestor duplicate paths converge and close.
#[derive(Default)]
struct Lanes(Vec<String>);

impl Lanes {
    fn row(
        &mut self,
        row: &GraphRow,
        scope: usize,
        colors: &[String; 6],
        background: &str,
    ) -> (String, f32) {
        let key = |id: &str| {
            if scope == 0 {
                id.to_owned()
            } else {
                format!("{scope}/{id}")
            }
        };
        let head = key(&row.commit.id);
        let parents = row.parents.iter().map(|id| key(id)).collect::<Vec<_>>();
        let index = self
            .0
            .iter()
            .position(|id| id == &head)
            .unwrap_or(self.0.len());
        let before = self.0.clone();
        if index < self.0.len() {
            self.0.remove(index);
        }
        let mut pos = index;
        for parent in &parents {
            if !self.0.contains(parent) {
                self.0.insert(pos, parent.clone());
                pos += 1;
            }
        }
        let width = (before.len().max(self.0.len()).max(index + 1) * 14 + 6) as f32;
        let x = |i: usize| 10 + i * 14;
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} 28" width="{width}" height="28">"#
        );
        let mut edge = |i: usize, j: usize, y1: u8, y2: u8, color: usize| {
            let a = x(i);
            let b = x(j);
            let mid = (y1 + y2) / 2;
            let _ = write!(
                svg,
                r#"<path d="M{a} {y1} C{a} {mid} {b} {mid} {b} {y2}" fill="none" stroke="{}" stroke-width="1.8"/>"#,
                colors[color % colors.len()]
            );
        };
        for (i, id) in before.iter().enumerate() {
            if index == i {
                edge(i, index, 0, 14, i);
            } else if let Some(j) = self.0.iter().position(|p| p == id) {
                edge(i, j, 0, 28, i);
            }
        }
        for parent in &parents {
            if let Some(j) = self.0.iter().position(|p| p == parent) {
                edge(index, j, 14, 28, j);
            }
        }
        let tint = colors[index % colors.len()].as_str();
        let fill = if row.parents.len() > 1 {
            background
        } else {
            tint
        };
        let _ = write!(
            svg,
            r#"<circle cx="{}" cy="14" r="3.7" fill="{fill}" stroke="{tint}" stroke-width="2"/></svg>"#,
            x(index)
        );
        (svg, width)
    }
}

fn commits() -> AnyElement {
    let log = crate::projects::local::<Log>();
    // File selection only changes the highlight. Keep the scroll offsets and
    // the lane artwork mounted while a revision's file list is loading.
    let snapshot = computed(move || {
        log.with(|s| {
            (
                s.rows.clone(),
                s.filter.search.text.trim().is_empty(),
                s.more,
                s.busy,
                s.error.clone(),
                s.root_errors.clone(),
            )
        })
    });
    dynamic(move || {
        let (rows, graph, more, busy, error, root_errors) = snapshot.get();
        let multi = store::git::roots().repos.len() > 1;
        let mut list = view()
            .test_id("git.log.rows")
            .w_full()
            .min_w(px(0.))
            .flex_col();
        let failed = error.is_some() || !root_errors.is_empty();
        for message in root_errors.into_iter().chain(error) {
            list = list.child(
                text(SharedString::from(message))
                    .text_color(|| theme().destructive)
                    .text_size(px(12.)),
            );
        }
        if busy && rows.is_empty() {
            list = list.child(super::super::manager::note(tr("vcs.busy")));
        }
        let navigation = crate::controls::rows::Rows::new();
        let mut lanes = Lanes::default();
        // Resolve once per snapshot and regenerate SVGs on an appearance change.
        let colors = crate::theme::GIT_LANES.map(|key| color(crate::theme::role(key)).to_hex());
        let background = color(theme().background).to_hex();
        const SUBJECT: f32 = 180.;
        const AUTHOR: f32 = 96.;
        const WHEN: f32 = 112.;
        const REFS: f32 = 108.;
        const REPO: f32 = 76.;
        const GAP: f32 = 6.;
        let mut minimum = 0_f32;
        for (index, row) in rows.iter().enumerate() {
            let c = &row.commit;
            let caption = format!(
                "{}  ·  {}  ·  {}  ·  {}  {}",
                c.message, c.author, c.date, c.id, row.refs
            );
            let caption = if multi {
                format!("{} · {caption}", row.root.display())
            } else {
                caption
            };
            // Text search omits arbitrary rows, so adjacent hits may be unrelated.
            let (marker, lane_width) = if graph {
                let (art, width) = lanes.row(&row.graph, row.scope, &colors, &background);
                (
                    svg(ImageSrc::svg_markup(&art))
                        .w(px(width))
                        .h(px(27.))
                        .flex_shrink_0()
                        .into_element(),
                    width,
                )
            } else {
                let icon = if row.parents.len() > 1 {
                    Lucide::GitMerge
                } else {
                    Lucide::GitCommitHorizontal
                };
                (
                    lucide_icon(icon, 14., || color(theme().ring)).into_element(),
                    14.,
                )
            };
            // One horizontal extent for all rows keeps the trailing columns aligned.
            let mut needed = lane_width + SUBJECT + AUTHOR + WHEN + 3. * GAP + 8.;
            if multi {
                needed += REPO + GAP;
            }
            if !row.refs.is_empty() {
                needed += REFS + GAP;
            }
            minimum = minimum.max(needed);
            let id = c.id.clone();
            let root = row.root.clone();
            let active_rows = rows.clone();
            let active = computed(move || {
                log.with(|s| {
                    let row = &active_rows[index];
                    s.selected_root == row.root && s.selected.as_ref() == Some(&row.commit.id)
                })
            });
            let anchor = element_ref();
            navigation.bind(move || index, 0, anchor, || None, || {});
            anchor.on_focus_in(move || {
                if !active.get_untracked() {
                    select(root.clone(), id.clone());
                }
            });
            let mut line = button()
                .test_id(&format!("git.log.row.{index}"))
                .element_ref(&anchor)
                .selected(move || active.get())
                .w_full()
                .min_w(px(needed))
                .h(px(27.))
                .flex_shrink_0()
                .pr(px(8.))
                .flex_row()
                .items_center()
                .gap(px(GAP))
                .on_press(move || anchor.focus())
                .tooltip(crate::controls::hint_tooltip(SharedString::from(caption)))
                .bg(move || item_background(active.get(), false))
                .hover(move |s| s.bg(move || item_background(active.get(), true)))
                .child(marker);
            if multi {
                let index = row.scope;
                line = line.child(
                    text(SharedString::from(
                        row.root
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    ))
                    .w(px(REPO))
                    .flex_shrink_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(move || {
                        if index % 2 == 0 {
                            theme().ring
                        } else {
                            crate::theme::success()
                        }
                    }),
                );
            }
            line = line.child(
                text(SharedString::from(c.message.clone()))
                    .test_id(&format!("git.subject.{index}"))
                    .flex_1()
                    .min_w(px(SUBJECT))
                    .text_left()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            );
            if !row.refs.is_empty() {
                line = line.child(
                    text(SharedString::from(row.refs.clone()))
                        .max_w(px(REFS))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(crate::theme::success),
                );
            }
            line = line
                .child(
                    text(SharedString::from(c.author.clone()))
                        .w(px(AUTHOR))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(
                        c.date
                            .chars()
                            .take(16)
                            .collect::<String>()
                            .replace('T', " "),
                    ))
                    .test_id(&format!("git.timestamp.{index}"))
                    .w(px(WHEN))
                    .flex_shrink_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
                );
            list = list.child(crate::controls::with_context_menu(
                view().w_full().flex_shrink_0().child(line),
                workflows::log_menu(&row.root, &row.commit.id),
            ));
        }
        if rows.is_empty() && !busy && !failed {
            list = list.child(super::super::manager::note(tr("vcs.no_history")));
        }
        if more {
            list = list.child(secondary_button(tr("vcs.more"), || load(true)).disabled(busy));
        }
        crate::controls::viewport::horizontal(minimum, scroll().size_full().child(list))
    })
}

fn history_file(
    rows: crate::controls::rows::Rows,
    index: usize,
    change: &VcsChange,
    open: impl Fn(bool) + 'static,
    compare: impl Fn() + 'static,
) -> AnyElement {
    let anchor = element_ref();
    let focused = signal(false);
    let open = stored(open);
    let request = move |jump| open.with(|open| open(jump));
    rows.bind(move || index, 0, anchor, || None, || {});
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            for (key, jump) in [("f4", true), ("mod+d", false)] {
                on_key_with(
                    key,
                    KeyOptions {
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| request(jump),
                );
            }
        }
    });
    let kind = change.status;
    let path = &change.path;
    let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
    let row = view()
        .role(AccessibilityRole::TreeItem)
        .test_id(&format!("git.history.file.{index}"))
        .element_ref(&anchor)
        .focusable(true)
        .label(SharedString::from(path.clone()))
        .w_full()
        .min_w(px(0.))
        .h(px(24.))
        .px_1()
        .gap_1()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .bg(move || item_background(focused.get(), false))
        .hover(move |s| s.bg(move || item_background(focused.get(), true)))
        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
        .tooltip(crate::controls::hint_tooltip(SharedString::from(
            path.clone(),
        )))
        .on_press(move |event: &PressEvent| {
            anchor.focus();
            request(event.clicks >= 2);
        })
        .child(crate::controls::semantic_icon(
            crate::icons::file_icon_for_path(path, None),
            14.,
        ))
        .child(
            text(name.to_owned())
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .text_color(move || change_color(kind)),
        )
        .child(
            text(directory.to_owned())
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    crate::controls::with_context_menu(
        row,
        [
            crate::controls::context_menu_action(
                Some(Lucide::GitCompare),
                tr("vcs.diff"),
                None,
                || false,
                move || request(false),
            )
            .into_element(),
            crate::controls::context_menu_action(
                Some(Lucide::FileCode),
                tr("vcs.jump_source"),
                Some("F4"),
                || false,
                move || request(true),
            )
            .into_element(),
            crate::controls::context_menu_action(
                Some(Lucide::GitCompare),
                tr("modals.git_compare_ws"),
                None,
                || false,
                compare,
            )
            .into_element(),
        ],
    )
    .into_element()
}

fn files() -> AnyElement {
    let s = crate::projects::local::<Log>().get();
    let Some(id) = s.selected.clone() else {
        return super::super::manager::note(tr(if s.busy {
            "vcs.busy"
        } else {
            "vcs.select_commits"
        }))
        .into_element();
    };
    let Some(row) = s
        .rows
        .iter()
        .find(|r| r.root == s.selected_root && r.commit.id == id)
    else {
        return view().into_element();
    };
    let root = s.selected_root.clone();
    let source = id.clone();
    let compare = s.compare.clone();
    let pinned = compare.is_some();
    let mut list = view().w_full().min_w(px(0.)).flex_col().p_1();
    if s.loading_files {
        list = list.child(super::super::manager::note(tr("vcs.busy")));
    } else if let Some(error) = &s.error {
        list = list.child(
            text(error.clone())
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        );
    } else if s.files.is_empty() {
        list = list.child(super::super::manager::note(tr("vcs.no_diff")));
    }
    let rows = crate::controls::rows::Rows::new();
    for (index, f) in s.files.iter().enumerate() {
        let origin = s.selected_root.clone();
        let target = origin.clone();
        let id = id.clone();
        let from = s.compare.clone();
        let path = f.path.clone();
        let compare_file = Operation::Compare {
            path: path.clone(),
            id: Some(id.clone()),
        };
        list = list.child(history_file(
            rows,
            index,
            f,
            move |jump| {
                show_patch(
                    origin.clone(),
                    id.clone(),
                    from.clone(),
                    Some(path.clone()),
                    jump,
                )
            },
            move || super::diff_tabs::history_detail(target.clone(), compare_file.clone(), false),
        ));
    }
    let author = format!(
        "{} · {}",
        row.commit.author,
        row.commit
            .date
            .chars()
            .take(16)
            .collect::<String>()
            .replace('T', " ")
    );
    let hashes = match &s.compare {
        Some(from) if *from != id => format!("{from:.8} → {id:.8}"),
        _ => format!("{id:.8}"),
    };
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(scroll().w_full().min_h(px(0.)).flex_1().child(list))
        .child(preview::pane::<true>())
        .child(
            view()
                .w_full()
                .flex_col()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .gap_1()
                        .items_center()
                        .child(
                            text(hashes)
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(|| theme().ring),
                        )
                        .child(icon_button(
                            Lucide::GitCompare,
                            tr("vcs.diff"),
                            || false,
                            move || {
                                show_patch(
                                    root.clone(),
                                    source.clone(),
                                    compare.clone(),
                                    None,
                                    false,
                                )
                            },
                        ))
                        .child(icon_button(
                            Lucide::Pin,
                            tr(if pinned {
                                "vcs.unpin_base"
                            } else {
                                "vcs.compare_base"
                            }),
                            move || pinned,
                            move || {
                                let log = crate::projects::local::<Log>();
                                log.update(|s| {
                                    s.compare = if pinned { None } else { s.selected.clone() }
                                });
                                let state = log.get_untracked();
                                if let Some(id) = state.selected {
                                    select(state.selected_root, id);
                                }
                            },
                        )),
                ),
        )
        .child(details::render(&s, &row.commit.message, author))
        .into_element()
}

pub(crate) fn panel() -> AnyElement {
    when(|| store::git::selected().is_some(), workbench)
        .otherwise(|| {
            view()
                .size_full()
                .flex_col()
                .child(
                    crate::panels::panel_toolbar()
                        .child(crate::controls::tool_title(
                            store::BottomTab::Git.icon(),
                            tr("vcs.open"),
                        ))
                        .child(crate::panels::hide_tool()),
                )
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(repositories::empty()),
                )
        })
        .into_element()
}

fn jump_picker() -> impl IntoElement {
    let anchor = element_ref();
    let shown = signal(false);
    let log = crate::projects::local::<Log>();
    view()
        .relative()
        .element_ref(&anchor)
        .child(
            icon_button(
                Lucide::Search,
                tr("vcs.jump"),
                move || shown.get() || log.with(|s| s.filter.search.jump),
                move || shown.set(true),
            )
            .test_id("git.log.jump"),
        )
        .child(when(
            move || shown.get(),
            move || {
                let initial = log.with_untracked(|s| s.filter.search.text.clone());
                let end = initial.encode_utf16().count() as u32;
                let (_, field) = crate::controls::selected_input(initial, end);
                crate::controls::popup(Placement::Bottom)
                    .default_open(true)
                    .anchor(anchor)
                    .on_close(move || shown.set(false))
                    .trigger(view().absolute().w(px(1.)).h(px(1.)))
                    .child(
                        view()
                            .w(px(256.))
                            .flex_col()
                            .p_2()
                            .gap_1()
                            .child(
                                text(tr("vcs.jump_prompt"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().popover_foreground),
                            )
                            .child(
                                field
                                    .test_id("git.log.jump_target")
                                    .w_full()
                                    .h(px(26.))
                                    .label(tr("vcs.jump_prompt"))
                                    .on_submit(move |value: &str| {
                                        shown.set(false);
                                        edit_search(
                                            |f| {
                                                f.text = value.trim().into();
                                                f.jump = !f.text.is_empty();
                                                if f.jump {
                                                    f.regex = false;
                                                    f.changes = false;
                                                }
                                            },
                                            true,
                                        );
                                    }),
                            ),
                    )
            },
        ))
}

fn log_filters() -> impl IntoElement {
    let filter = crate::projects::local::<Log>();
    let width = signal(px(0.));
    let controls = view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .h_full()
        .min_w(move || width.get())
        .child(
            text_field()
                .test_id("git.log.search")
                .flex_1()
                .min_w(px(102.))
                .h(px(26.))
                .placeholder(move || {
                    tr_string(if filter.with(|s| s.filter.search.jump) {
                        "vcs.jump"
                    } else {
                        "vcs.search"
                    })()
                })
                .value(move || filter.with(|f| f.filter.search.text.clone()))
                .on_change(|s: &str| {
                    edit_search(
                        |f| {
                            f.text = s.into();
                        },
                        false,
                    )
                })
                .on_submit(|_: &str| load(false)),
        )
        .child(icon_button(
            Lucide::Regex,
            tr("vcs.regex"),
            move || filter.with(|f| f.filter.search.regex),
            || {
                edit_search(
                    |f| {
                        f.regex = !f.regex;
                        f.jump = false;
                    },
                    true,
                )
            },
        ))
        .child(icon_button(
            Lucide::CaseSensitive,
            tr("vcs.match_case"),
            move || filter.with(|f| f.filter.search.match_case),
            || edit_search(|f| f.match_case = !f.match_case, true),
        ))
        .child(icon_button(
            Lucide::SearchCode,
            tr("vcs.pickaxe"),
            move || filter.with(|f| f.filter.search.changes),
            || {
                edit_search(
                    |f| {
                        f.changes = !f.changes;
                        f.jump = false;
                    },
                    true,
                )
            },
        ))
        .child(jump_picker())
        .child(dynamic(filters::controls));
    scroll()
        .horizontal()
        .test_id("git.log.filters")
        .w_full()
        .h(px(36.))
        .flex_shrink_0()
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width))
        .child(controls)
}

fn branch_tools(creating: Signal<bool>) -> impl IntoElement {
    let tools = view()
        .w_full()
        .flex_col()
        .py_1()
        .gap_1()
        .items_center()
        .child(icon_button(
            Lucide::Plus,
            tr("vcs.create"),
            move || creating.get(),
            move || {
                if !creating.get_untracked() {
                    crate::projects::local::<Draft>()
                        .update(|d| d.branch = store::git_branch().unwrap_or_default());
                }
                creating.set(!creating.get_untracked());
            },
        ))
        .child(branch_action(
            Lucide::CloudDownload,
            "vcs.fetch",
            Operation::Fetch,
        ))
        .child(branch_action(
            Lucide::ArrowDownToLine,
            "vcs.pull",
            Operation::Pull,
        ))
        .child(branch_action(
            Lucide::ArrowUpFromLine,
            "vcs.push",
            Operation::Push,
        ))
        .child(crate::controls::command_button(
            Lucide::RefreshCw,
            "explorer.refresh",
            || false,
            || {
                store::git::rescan();
                load(false)
            },
        ));
    scroll()
        .w(px(39.))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(|| theme().border)
        .child(tools)
}

fn workbench() -> AnyElement {
    let console_open = signal(false);
    let bar = crate::panels::tool_header()
        .child(crate::panels::panel_title(store::BottomTab::Git).pr_2())
        .h(move || px(crate::theme::display::dock_header_height()))
        .gap_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(crate::controls::tab_item(
            tr("vcs.log"),
            move || !console_open.get(),
            move || console_open.set(false),
        ))
        .child(crate::controls::tab_item(
            tr("vcs.console"),
            move || console_open.get(),
            move || {
                console_open.set(true);
                console::refresh();
            },
        ))
        .child(when(move || !console_open.get(), preview::toggle::<true>))
        .child(view().flex_1())
        .child(when(repositories::multiple, || {
            view()
                .flex_row()
                .items_center()
                .min_w(px(0.))
                .gap_1()
                .child(lucide_icon(Lucide::GitBranch, 13., || color(theme().ring)))
                .child(
                    text(tr("vcs.active_repo"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(dynamic(repositories::picker))
        }))
        .child(crate::panels::hide_tool());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .border_t_1()
        .border_color(|| theme().border)
        .child(bar)
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(when(move || console_open.get(), console::content).otherwise(log_content)),
        )
        .into_element()
}

fn log_content() -> AnyElement {
    let creating = signal(false);
    let branches = view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            view()
                .w_full()
                .h(px(36.))
                .px_2()
                .flex_row()
                .items_center()
                .child(
                    when(
                        move || creating.get(),
                        move || super::panel::branch_form(Some(creating)),
                    )
                    .otherwise(references::search),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(references::branches)),
        );
    let history = view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(log_filters())
        .child(dynamic(filters::entry))
        .child(view().w_full().flex_1().min_h(px(0.)).child(commits()));
    let columns = h_resizable()
        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
        .child(
            resizable_panel()
                .size(px(384.))
                .min_size(px(152.))
                .child(branches),
        )
        .child(
            resizable_panel()
                .size(px(627.))
                .min_size(px(248.))
                .child(history),
        )
        .child(
            resizable_panel()
                .size(px(269.))
                .min_size(px(148.))
                .child(dynamic(files)),
        );
    view()
        .size_full()
        .min_h(px(0.))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .child(branch_tools(creating))
                .child(
                    view()
                        .h_full()
                        .flex_1()
                        .min_w(px(0.))
                        .child(crate::controls::viewport::horizontal(550., columns)),
                ),
        )
        .into_element()
}

#[test]
fn branch_filter_invalidates_pending_comparisons_even_with_shared_history() {
    let mut log = Log {
        selected: Some("tip".into()),
        compare: Some("base".into()),
        request: 8,
        more: true,
        ..Default::default()
    };
    let reference = vcs::GitRef {
        kind: vcs::RefKind::Local,
        name: "feature/ui/commit".into(),
    };
    log.filter_by(Some(reference.clone()));
    assert_eq!(log.branch, Some(reference));
    assert_eq!(log.request, 9);
    assert!(log.selected.is_none() && log.compare.is_none() && !log.more);
}

#[test]
fn merge_lanes_rejoin_at_common_ancestor() {
    let mut lanes = Lanes::default();
    let colors = crate::theme::GIT_LANES.map(|key| crate::theme::role(key).dark.to_hex());
    let background = crate::theme::role("background").dark.to_hex();
    for (id, parents, expected) in [
        ("m", vec!["a", "b"], vec!["a", "b"]),
        ("a", vec!["base"], vec!["base", "b"]),
        ("b", vec!["base"], vec!["base"]),
        ("base", vec![], vec![]),
    ] {
        let row = GraphRow {
            timestamp: 0,
            parents: parents.into_iter().map(str::to_owned).collect(),
            refs: String::new(),
            commit: vcs::Commit {
                id: id.into(),
                author: String::new(),
                message: String::new(),
                date: String::new(),
            },
        };
        let (art, _) = lanes.row(&row, 0, &colors, &background);
        assert_eq!(lanes.0, expected);
        assert!(art.contains("<circle"));
        if row.parents.len() > 1 {
            assert!(art.contains(&format!(r#"fill="{background}""#)));
            assert!(art.contains(&format!(r#"stroke="{}""#, colors[1])));
        }
    }
}

#[cfg(test)]
mod tests;
