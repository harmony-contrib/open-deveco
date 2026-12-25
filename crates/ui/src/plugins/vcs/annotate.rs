//! Shared Git annotation actions and presentation. The editor gutter,
//! historical annotate view and blame panel reuse these DevEco-compatible
//! menus, hover cards, date formats and revision navigation.
use super::*;
use crate::controls::{
    context_menu_action, context_menu_check_action, context_menu_radio_action, context_submenu,
    modal_backdrop, modal_shell, secondary_button,
};
use crate::icons::Lucide;
use nsh_base::theme;
use open_deveco_core::plugin::vcs::{
    AnnotateMovement, AnnotateOptions, BlameLine, Query, Snapshot,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefs {
    pub ignore_whitespace: bool,
    pub movement: AnnotateMovement,
    pub commit_timestamp: bool,
    pub relative_dates: bool,
}

impl Prefs {
    pub(crate) fn backend(&self) -> AnnotateOptions {
        AnnotateOptions {
            ignore_whitespace: self.ignore_whitespace,
            movement: self.movement,
        }
    }
}

pub(crate) fn prefs() -> Prefs {
    crate::projects::local::<Prefs>().get()
}

pub(crate) fn update_prefs(change: impl FnOnce(&mut Prefs)) {
    crate::projects::local::<Prefs>().update(change);
    crate::editor::annotate::refresh_active();
}

fn toggle_ignore_whitespace() {
    update_prefs(|prefs| prefs.ignore_whitespace = !prefs.ignore_whitespace);
}

fn toggle_within_file() {
    update_prefs(|prefs| {
        prefs.movement = if prefs.movement == AnnotateMovement::WithinFile {
            AnnotateMovement::None
        } else {
            AnnotateMovement::WithinFile
        };
    });
}

fn toggle_across_files() {
    update_prefs(|prefs| {
        prefs.movement = if prefs.movement == AnnotateMovement::AcrossFiles {
            AnnotateMovement::None
        } else {
            AnnotateMovement::AcrossFiles
        };
    });
}

fn toggle_commit_timestamp() {
    update_prefs(|prefs| prefs.commit_timestamp = !prefs.commit_timestamp);
}

fn toggle_relative_dates() {
    update_prefs(|prefs| prefs.relative_dates = !prefs.relative_dates);
}

pub(crate) fn is_uncommitted(commit: &str) -> bool {
    commit.is_empty() || commit.bytes().all(|byte| byte == b'0')
}

fn short(commit: &str) -> String {
    commit.chars().take(10).collect()
}

pub(crate) fn line_date(line: &BlameLine) -> String {
    let settings = prefs();
    let timestamp = if settings.commit_timestamp {
        line.commit_timestamp
    } else {
        line.timestamp
    };
    if timestamp <= 0 {
        return String::new();
    }
    let Some(time) = chrono::DateTime::from_timestamp(timestamp, 0) else {
        return String::new();
    };
    if settings.relative_dates {
        let now = chrono::Utc::now().timestamp();
        let diff = now.saturating_sub(timestamp).max(0);
        if diff < 60 {
            nsh_core::t!("vcs.just_now").to_string()
        } else if diff < 3600 {
            nsh_core::t!("vcs.minutes_ago", count = diff / 60).to_string()
        } else if diff < 86_400 {
            nsh_core::t!("vcs.hours_ago", count = diff / 3600).to_string()
        } else if diff < 86_400 * 30 {
            nsh_core::t!("vcs.days_ago", count = diff / 86_400).to_string()
        } else {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        }
    } else {
        time.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }
}

pub(crate) fn contribution(line: &BlameLine) -> String {
    let author = if line.author.is_empty() {
        nsh_core::t!("vcs.unknown_author").to_string()
    } else {
        line.author.clone()
    };
    let date = line_date(line);
    if is_uncommitted(&line.commit) {
        return format!("{author}  {}", nsh_core::t!("vcs.uncommitted"));
    }
    if date.is_empty() {
        author
    } else {
        format!("{author}  {date}")
    }
}

pub(crate) fn band_color(fraction: f32) -> AdaptiveColor {
    let fraction = fraction.clamp(0.0, 1.0);
    let hue = 0.62 - 0.42 * fraction;
    AdaptiveColor::new(
        Hsla {
            h: hue,
            s: 0.55,
            l: 0.88,
            a: 1.0,
        },
        Hsla {
            h: hue,
            s: 0.42,
            l: 0.24,
            a: 1.0,
        },
    )
}

pub(crate) fn open_diff(root: PathBuf, path: String, commit: String) {
    if is_uncommitted(&commit) {
        return;
    }
    super::diff_tabs::history_detail(
        root,
        Operation::CommitDiff {
            id: commit,
            path: (!path.is_empty()).then_some(path),
        },
        false,
    );
}

pub(crate) fn copy_revision(commit: &str) {
    if is_uncommitted(commit) {
        return;
    }
    store::copy_text_to_clipboard(&nsh_core::t!("vcs.copy_revision"), commit.to_owned());
}

pub(crate) fn open_in_log(root: PathBuf, commit: String) {
    if is_uncommitted(&commit) {
        return;
    }
    graph::open_commit(root, commit);
}

fn check_item(checked: bool, key: &'static str, action: fn()) -> AnyElement {
    context_menu_check_action(move || checked, tr(key), None, || false, action).into_element()
}

fn radio_item(checked: bool, key: &'static str, action: fn()) -> AnyElement {
    context_menu_radio_action(move || checked, tr(key), None, || false, action).into_element()
}

pub(crate) fn menu_items(
    root: PathBuf,
    path: String,
    line: BlameLine,
    previous: impl Fn() + 'static,
) -> Vec<AnyElement> {
    let blank = is_uncommitted(&line.commit);
    let commit_path = if line.filename.is_empty() {
        path
    } else {
        line.filename.clone()
    };
    let mut items = Vec::new();

    let affected_root = root.clone();
    let affected_path = commit_path.clone();
    let affected_commit = line.commit.clone();
    items.push(
        context_menu_action(
            Some(Lucide::List),
            tr("vcs.show_affected_files"),
            None,
            move || blank,
            move || {
                show_affected_files(
                    affected_root.clone(),
                    affected_path.clone(),
                    affected_commit.clone(),
                )
            },
        )
        .into_element(),
    );

    let diff_root = root.clone();
    let diff_path = commit_path.clone();
    let diff_commit = line.commit.clone();
    items.push(
        context_menu_action(
            Some(Lucide::GitCompare),
            tr("vcs.show_diff"),
            None,
            move || blank,
            move || open_diff(diff_root.clone(), diff_path.clone(), diff_commit.clone()),
        )
        .into_element(),
    );

    let copy_commit = line.commit.clone();
    items.push(
        context_menu_action(
            Some(Lucide::Copy),
            tr("vcs.copy_revision"),
            None,
            move || blank,
            move || copy_revision(&copy_commit),
        )
        .into_element(),
    );

    items.push(crate::controls::menu_divider().into_element());

    let can_previous = line.previous.is_some() && !blank;
    let previous = std::rc::Rc::new(previous);
    let previous_call = previous.clone();
    items.push(
        context_menu_action(
            Some(Lucide::Clock),
            tr("vcs.annotate_previous_revision"),
            None,
            move || !can_previous,
            move || (*previous_call)(),
        )
        .into_element(),
    );

    let log_root = root;
    let log_commit = line.commit.clone();
    items.push(
        context_menu_action(
            Some(Lucide::GitGraph),
            tr("vcs.open_in_git_log"),
            None,
            move || blank,
            move || open_in_log(log_root.clone(), log_commit.clone()),
        )
        .into_element(),
    );

    items.push(crate::controls::menu_divider().into_element());

    let settings = prefs();
    let options = vec![
        check_item(
            settings.ignore_whitespace,
            "vcs.ignore_whitespace",
            toggle_ignore_whitespace,
        ),
        radio_item(
            settings.movement == AnnotateMovement::WithinFile,
            "vcs.detect_movements_within_file",
            toggle_within_file,
        ),
        radio_item(
            settings.movement == AnnotateMovement::AcrossFiles,
            "vcs.detect_movements_across_files",
            toggle_across_files,
        ),
        check_item(
            settings.commit_timestamp,
            "vcs.show_commit_timestamp",
            toggle_commit_timestamp,
        ),
        check_item(
            settings.relative_dates,
            "vcs.show_relative_dates",
            toggle_relative_dates,
        ),
    ];
    items.push(
        context_submenu(
            Some(Lucide::SlidersHorizontal),
            tr("vcs.view_options"),
            options,
        )
        .into_element(),
    );
    items
}

#[derive(Clone, Default, PartialEq)]
enum DetailState {
    #[default]
    Loading,
    Ready(String),
    Failed,
}

#[derive(Clone, Default)]
struct Details(BTreeMap<(PathBuf, String), DetailState>);

static MESSAGE_PENDING: LazyLock<Mutex<BTreeSet<(PathBuf, String)>>> =
    LazyLock::new(|| Mutex::new(BTreeSet::new()));

fn request_message(root: &Path, commit: &str) {
    if is_uncommitted(commit) {
        return;
    }
    let cache = crate::projects::local::<Details>();
    let key = (root.to_owned(), commit.to_owned());
    if cache.with_untracked(|details| details.0.contains_key(&key)) {
        return;
    }
    if !MESSAGE_PENDING
        .lock()
        .map(|mut pending| pending.insert(key.clone()))
        .unwrap_or(false)
    {
        return;
    }
    let project = app_services().project;
    let source = root.to_owned();
    let id = commit.to_owned();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let answer = blocking(move || {
                project
                    .git_vcs(
                        &source,
                        &Request {
                            provider: String::new(),
                            generation: 0,
                            operation: Operation::Query(Query::Details { id }),
                            git: None,
                            confirmation: None,
                        },
                    )
                    .map_err(|error| error.to_string())
            })
            .await;
            let state = match answer {
                Ok(Ok(Response::Snapshot(Snapshot::Details { message, .. }))) => {
                    DetailState::Ready(message)
                }
                _ => DetailState::Failed,
            };
            cache.update(|details| {
                details.0.insert(key.clone(), state);
            });
            if let Ok(mut pending) = MESSAGE_PENDING.lock() {
                pending.remove(&key);
            }
        });
    });
}

fn cached_message(root: &Path, commit: &str, fallback: &str) -> String {
    let cache = crate::projects::local::<Details>();
    let key = (root.to_owned(), commit.to_owned());
    cache.with(|details| match details.0.get(&key) {
        Some(DetailState::Ready(message)) if !message.trim().is_empty() => message.clone(),
        _ => fallback.to_owned(),
    })
}

pub(crate) fn tooltip(root: PathBuf, line: BlameLine) -> nsh_base::TooltipElement {
    request_message(&root, &line.commit);
    let commit = line.commit.clone();
    let message_fallback = line.summary.clone();
    let fallback_root = root.clone();
    let fallback_commit = commit.clone();
    let time = line_date(&line);
    let author = if line.author.is_empty() {
        nsh_core::t!("vcs.unknown_author").to_string()
    } else {
        line.author.clone()
    };
    let mut card = view().w(px(340.)).flex_col().gap_1().child(
        text(SharedString::from(format!(
            "{}  ·  {}",
            short(&commit),
            author
        )))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| {
            theme()
                .color("tooltip-foreground")
                .unwrap_or_else(|| theme().popover_foreground)
        }),
    );
    if !time.is_empty() {
        card = card.child(
            text(SharedString::from(time))
                .text_size(px(11.))
                .text_color(|| {
                    theme()
                        .color("tooltip-muted")
                        .unwrap_or_else(|| theme().muted_foreground)
                }),
        );
    }
    if !is_uncommitted(&commit) {
        card = card.child(
            text(SharedString::from(commit.clone()))
                .font_family("monospace")
                .text_size(px(10.5))
                .text_color(|| {
                    theme()
                        .color("tooltip-muted")
                        .unwrap_or_else(|| theme().muted_foreground)
                }),
        );
    }
    card = card.child(
        text(move || {
            SharedString::from(cached_message(
                &fallback_root,
                &fallback_commit,
                &message_fallback,
            ))
        })
        .text_size(px(12.))
        .text_color(|| {
            theme()
                .color("tooltip-foreground")
                .unwrap_or_else(|| theme().popover_foreground)
        }),
    );
    nsh_base::tooltip().child(
        view()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(|| theme().color("tooltip").unwrap_or_else(|| theme().popover))
            .border_1()
            .border_color(|| {
                theme()
                    .color("tooltip-border")
                    .unwrap_or_else(|| theme().border)
            })
            .shadow_md()
            .child(card),
    )
}

#[derive(Clone)]
struct Affected {
    root: PathBuf,
    commit: String,
    files: Option<Result<Vec<VcsChange>, String>>,
}

#[derive(Clone, Default)]
struct AffectedState(Option<Affected>);

pub(crate) fn show_affected_files(root: PathBuf, _path: String, commit: String) {
    if is_uncommitted(&commit) {
        return;
    }
    let state = crate::projects::local::<AffectedState>();
    state.set(AffectedState(Some(Affected {
        root: root.clone(),
        commit: commit.clone(),
        files: None,
    })));
    let project = app_services().project;
    let source = root.clone();
    let id = commit.clone();
    let guard = commit.clone();
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let answer = blocking(move || {
                project
                    .git_vcs(
                        &source,
                        &Request {
                            provider: String::new(),
                            generation: 0,
                            operation: Operation::CommitFiles { id, from: None },
                            git: None,
                            confirmation: None,
                        },
                    )
                    .map_err(|error| error.to_string())
            })
            .await;
            let files = match answer {
                Ok(Ok(Response::CommitFiles { files })) => Ok(files),
                Ok(Ok(_)) => Err(nsh_core::t!("failures.git_expired").to_string()),
                Ok(Err(error)) => Err(error),
                Err(error) => Err(error.to_string()),
            };
            state.update(|current| {
                if let Some(active) = current.0.as_mut()
                    && active.root == root
                    && active.commit == guard
                {
                    active.files = Some(files);
                }
            });
        });
    });
}

pub(crate) fn affected_open() -> bool {
    crate::projects::local::<AffectedState>().with(|state| state.0.is_some())
}

pub(crate) fn close_affected() {
    crate::projects::local::<AffectedState>().set(AffectedState(None));
}

pub(crate) fn affected_dialog() -> AnyElement {
    let state = crate::projects::local::<AffectedState>();
    let current = state.get();
    let Some(active) = current.0 else {
        return view().into_element();
    };
    crate::modals::dismiss_on_escape(close_affected);
    let title = nsh_core::t!("vcs.affected_files_title", commit = short(&active.commit));
    let mut list = view().w_full().flex_col().gap_1();
    match &active.files {
        None => {
            list = list.child(
                text(tr("vcs.busy"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        Some(Err(error)) => {
            list = list.child(
                text(SharedString::from(error.clone()))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive),
            );
        }
        Some(Ok(files)) if files.is_empty() => {
            list = list.child(
                text(tr("vcs.no_diff"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        Some(Ok(files)) => {
            for (index, file) in files.iter().enumerate() {
                let path = file.path.clone();
                let root = active.root.clone();
                let commit = active.commit.clone();
                let status = match file.status {
                    ChangeKind::Added => "plugin_tools.added",
                    ChangeKind::Deleted => "plugin_tools.deleted",
                    ChangeKind::Renamed => "plugin_tools.renamed",
                    ChangeKind::Copied => "plugin_tools.copied",
                    ChangeKind::Untracked => "plugin_tools.untracked",
                    ChangeKind::Conflicted => "plugin_tools.conflicted",
                    ChangeKind::Modified => "plugin_tools.modified",
                    ChangeKind::Ignored => "plugin_tools.ignored",
                };
                list = list.child(
                    crate::controls::button()
                        .test_id(&format!("affected-file-{index}"))
                        .w_full()
                        .h(px(26.))
                        .px_1()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .rounded(px(4.))
                        .hover(|style| style.bg(|| theme().accent))
                        .on_press(move || {
                            close_affected();
                            open_diff(root.clone(), path.clone(), commit.clone());
                        })
                        .child(
                            text(tr(status))
                                .w(px(78.))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            text(SharedString::from(file.path.clone()))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                );
            }
        }
    }
    modal_backdrop(
        SharedString::from(title.clone()),
        modal_shell(560.)
            .text_color(|| theme().foreground)
            .child(
                text(SharedString::from(title))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                scroll()
                    .w_full()
                    .max_h(px(360.))
                    .child(view().w_full().p_1().child(list)),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .child(secondary_button(tr("modals.close"), close_affected)),
            ),
    )
    .into_element()
}
