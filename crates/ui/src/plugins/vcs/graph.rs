//! Full-width Git tool window. The branch list, commit graph and revision
//! files share a selection but never own the editor or the Commit tool window.
mod filters;
mod pages;
mod references;
use super::*;
use crate::{
    controls::{icon_button, item_background, lucide_icon, text_field},
    i18n::tr_string,
    icons::Lucide,
};
use nsh_base::{button, h_resizable, resizable_panel, theme};
use nsh_core::element::ImageSrc;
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

fn read(root: PathBuf, op: Operation, complete: impl FnOnce(Result<Response, String>) + 'static) {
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
    let from = state.compare.filter(|s| same && s != &id);
    signal.update(|s| {
        s.request = request;
        s.files = Arc::default();
        s.selected_root = root.clone();
        if !same {
            s.compare = None;
        }
        s.selected = Some(id.clone());
        s.error = None;
    });
    read(root, Operation::CommitFiles { id, from }, move |result| {
        signal.update(|s| {
            if s.request != request {
                return;
            }
            match result {
                Ok(Response::CommitFiles { files }) => s.files = Arc::new(files),
                Err(e) => s.error = Some(e),
                _ => log::warn!("Unexpected Git file result"),
            }
        });
    });
}

fn show_patch(root: PathBuf, id: String, base: Option<String>, path: Option<String>) {
    let op = match base.filter(|b| b != &id) {
        Some(from) => Operation::CompareCommits { from, to: id, path },
        None => Operation::CommitDiff { id, path },
    };
    if store::git::select(root) {
        begin(Provider::git(), op);
    }
}

fn branch_action(icon: Lucide, key: &'static str, op: Operation) -> AnyElement {
    icon_button(
        icon,
        tr(key),
        || false,
        move || begin(Provider::git(), op.clone()),
    )
    .into_element()
}

// A lane holds the next expected parent. At a merge new parent lanes fork
// from the node. At a common ancestor duplicate paths converge and close.
#[derive(Default)]
struct Lanes(Vec<String>);

impl Lanes {
    fn row(&mut self, row: &GraphRow, scope: usize) -> (String, f32) {
        let key = |id: &str| {
            if scope == 0 {
                id.to_owned()
            } else {
                format!("{scope}/{id}")
            }
        };
        let head = key(&row.commit.id);
        let parents = row.parents.iter().map(|id| key(id)).collect::<Vec<_>>();
        const COLORS: [&str; 6] = [
            "#568dff", "#20b782", "#e39736", "#a67bfa", "#e36182", "#2db0cc",
        ];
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
                COLORS[color % COLORS.len()]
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
        let tint = COLORS[index % COLORS.len()];
        let fill = if row.parents.len() > 1 { "white" } else { tint };
        let _ = write!(
            svg,
            r#"<circle cx="{}" cy="14" r="3.7" fill="{fill}" stroke="{tint}" stroke-width="2"/></svg>"#,
            x(index)
        );
        (svg, width)
    }
}

fn commits() -> AnyElement {
    let state = crate::projects::local::<Log>().get();
    let search = state.filter.search.text.trim();
    let multi = store::git::roots().repos.len() > 1;
    let mut list = view().w_full().min_w(px(0.)).flex_col();
    let failed = state.error.is_some() || !state.root_errors.is_empty();
    for message in state.root_errors.into_iter().chain(state.error) {
        list = list.child(
            text(SharedString::from(message))
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        );
    }
    let mut lanes = Lanes::default();
    let mut shown = 0;
    for row in state.rows.iter() {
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
        shown += 1;
        // Text search omits arbitrary rows, so adjacent hits may be unrelated.
        let marker = if search.is_empty() {
            let (art, width) = lanes.row(&row.graph, row.scope);
            svg(ImageSrc::svg_markup(&art))
                .w(px(width))
                .h(px(28.))
                .flex_shrink_0()
                .into_element()
        } else {
            let icon = if row.parents.len() > 1 {
                Lucide::GitMerge
            } else {
                Lucide::GitCommitHorizontal
            };
            lucide_icon(icon, 14., || color(theme().ring)).into_element()
        };
        let id = c.id.clone();
        let root = row.root.clone();
        let active = state.selected_root == root && state.selected.as_ref() == Some(&id);
        let mut line = button()
            .w_full()
            .min_w(px(0.))
            .h(px(28.))
            .flex_shrink_0()
            .pr_2()
            .flex_row()
            .items_center()
            .gap_1p5()
            .on_press(move || select(root.clone(), id.clone()))
            .tooltip(crate::controls::hint_tooltip(SharedString::from(caption)))
            .bg(move || item_background(active, false))
            .hover(move |s| s.bg(move || item_background(active, true)))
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
                .max_w(px(84.))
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
        if !row.refs.is_empty() {
            line = line.child(
                text(SharedString::from(row.refs.clone()))
                    .max_w(px(128.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(crate::theme::success),
            );
        }
        line = line
            .child(
                text(SharedString::from(c.message.clone()))
                    .flex_1()
                    .min_w(px(0.))
                    .text_left()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(SharedString::from(c.author.clone()))
                    .w(px(94.))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(SharedString::from(
                    c.date.chars().take(10).collect::<String>(),
                ))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
            )
            .child(
                text(SharedString::from(c.id.chars().take(8).collect::<String>()))
                    .w(px(64.))
                    .text_size(px(11.5))
                    .text_color(|| theme().ring),
            );
        list = list.child(crate::controls::with_context_menu(
            line,
            workflows::log_menu(&row.root, &row.commit.id),
        ));
    }
    if shown == 0 && !state.busy && !failed {
        list = list.child(super::super::manager::note(tr("vcs.no_history")));
    }
    if state.more {
        list = list.child(secondary_button(tr("vcs.more"), || load(true)).disabled(state.busy));
    }
    scroll().size_full().child(list).into_element()
}

fn files() -> AnyElement {
    let s = crate::projects::local::<Log>().get();
    let Some(id) = s.selected else {
        return view().into_element();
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
    let current = compare.as_ref() == Some(&id);
    let mut list = view().w_full().flex_col().p_1().gap_1().child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_1()
            .child(
                text(SharedString::from(row.commit.message.clone()))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(icon_button(
                Lucide::GitCompare,
                tr("vcs.diff"),
                || false,
                move || show_patch(root.clone(), source.clone(), compare.clone(), None),
            ))
            .child(icon_button(
                Lucide::Pin,
                tr("vcs.compare_base"),
                move || current,
                move || {
                    crate::projects::local::<Log>()
                        .update(|s| s.compare = if current { None } else { s.selected.clone() });
                    if let Some(id) =
                        crate::projects::local::<Log>().with_untracked(|s| s.selected.clone())
                    {
                        select(
                            crate::projects::local::<Log>()
                                .with_untracked(|s| s.selected_root.clone()),
                            id,
                        );
                    }
                },
            )),
    );
    if let Some(from) = &s.compare {
        list = list.child(
            text(SharedString::from(format!("{} → {}", &from[..8], &id[..8])))
                .text_size(px(11.))
                .text_color(|| theme().ring),
        );
    }
    list = list.child(
        text(SharedString::from(format!(
            "{} · {} · {}",
            &id[..8],
            row.commit.author,
            row.commit.date.get(..10).unwrap_or_default()
        )))
        .text_size(px(11.))
        .text_color(|| theme().muted_foreground),
    );
    for f in s.files.iter() {
        let origin = s.selected_root.clone();
        let target = s.selected_root.clone();
        let id = id.clone();
        let from = s.compare.clone();
        let path = f.path.clone();
        let kind = f.status;
        let compare_file = Operation::Compare {
            path: path.clone(),
            id: Some(id.clone()),
        };
        list = list.child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .child(
                    button()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(24.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .hover(|s| s.bg(|| theme().accent))
                        .tooltip(crate::controls::hint_tooltip(SharedString::from(
                            path.clone(),
                        )))
                        .on_press(move || {
                            show_patch(origin.clone(), id.clone(), from.clone(), Some(path.clone()))
                        })
                        .child(crate::controls::semantic_icon(
                            crate::icons::file_icon_for_path(&f.path, None),
                            14.,
                        ))
                        .child(
                            text(SharedString::from(
                                f.path.rsplit('/').next().unwrap_or_default().to_owned(),
                            ))
                            .flex_1()
                            .text_left()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(move || change_color(kind)),
                        ),
                )
                .child(icon_button(
                    Lucide::GitCompare,
                    tr("modals.git_compare_ws"),
                    || false,
                    move || {
                        if store::git::select(target.clone()) {
                            begin(Provider::git(), compare_file.clone());
                        }
                    },
                )),
        );
    }
    scroll().size_full().child(list).into_element()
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

fn workbench() -> AnyElement {
    let filter = crate::projects::local::<Log>();
    let creating = signal(false);
    let bar = crate::panels::tool_header()
        .child(crate::panels::panel_title(store::BottomTab::Git).pr_2())
        .h(px(40.))
        .gap_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w(px(212.))
                .flex_row()
                .gap_1()
                .items_center()
                .child(
                    when(move || creating.get(), || super::panel::branch_form(true))
                        .otherwise(references::search),
                )
                .child(icon_button(
                    Lucide::Plus,
                    tr("vcs.create"),
                    move || creating.get(),
                    move || creating.set(!creating.get_untracked()),
                )),
        )
        .child(
            text_field()
                .flex_1()
                .min_w(px(0.))
                .h(px(26.))
                .placeholder(tr_string("vcs.search"))
                .value(move || filter.with(|f| f.filter.search.text.clone()))
                .on_change(|s: &str| {
                    edit_search(
                        |f| {
                            f.text = s.into();
                            f.jump = false;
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
        .child(icon_button(
            Lucide::Search,
            tr("vcs.jump"),
            move || filter.with(|f| f.filter.search.jump),
            || edit_search(|f| f.jump = !f.jump, true),
        ))
        .child(dynamic(filters::controls))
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
        ))
        .child(crate::panels::hide_tool());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .border_t_1()
        .border_color(|| theme().border)
        .child(when(repositories::multiple, || {
            view()
                .w_full()
                .h(px(28.))
                .px_2()
                .gap_1()
                .flex_row()
                .items_center()
                .child(lucide_icon(Lucide::GitBranch, 13., || color(theme().ring)))
                .child(
                    text(tr("vcs.active_repo"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(dynamic(repositories::picker))
        }))
        .child(bar)
        .child(dynamic(filters::entry))
        .child(
            view().w_full().flex_1().min_h(px(0.)).child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary")
                    .child(
                        resizable_panel()
                            .fixed(true)
                            .size(px(230.))
                            .min_size(px(160.))
                            .child(dynamic(references::branches)),
                    )
                    .child(resizable_panel().min_size(px(310.)).child(dynamic(commits)))
                    .child(
                        resizable_panel()
                            .fixed(true)
                            .size(px(236.))
                            .min_size(px(150.))
                            .child(dynamic(files)),
                    ),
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
        let (art, _) = lanes.row(&row, 0);
        assert_eq!(lanes.0, expected);
        assert!(art.contains("<circle"));
    }
}
