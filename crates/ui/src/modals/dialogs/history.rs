//! File and directory timelines share the metadata list. A new selection
//! invalidates any preview still in flight, including on window close.
use super::*;
use crate::controls::primary_button;
use open_deveco_core::{
    CoreResult, ProjectService,
    history::{Kind, Preview, Review, ReviewMode, Revision},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
    sync::Arc,
};
mod review;
mod timeline;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Dialog {
    #[default]
    Browse,
    Label,
    Retention,
    Revert(bool),
    Review,
}

#[derive(Clone, Copy)]
struct History {
    target: Stored<store::HistoryTarget>,
    owner: Owner,
    rows: Signal<Rc<Vec<Revision>>>,
    selected: Signal<Option<i64>>,
    preview: Signal<Option<Rc<Preview>>>,
    plan: Signal<Option<Arc<Review>>>,
    layout: Signal<DiffLayout>,
    query: Signal<String>,
    group: Signal<bool>,
    collapsed: Signal<BTreeSet<String>>,
    dialog: Signal<Dialog>,
    draft: Signal<String>,
    days: Signal<u16>,
    job: Signal<u64>,
    loading: Signal<bool>,
    writing: Signal<bool>,
    error: Signal<String>,
}

impl History {
    fn new(target: store::HistoryTarget) -> Self {
        Self {
            target: stored(target),
            owner: Owner::current(),
            rows: signal(Rc::new(Vec::new())),
            selected: signal(None),
            preview: signal(None),
            plan: signal(None),
            layout: signal(DiffLayout::Split),
            query: signal(String::new()),
            group: signal(true),
            collapsed: signal(BTreeSet::new()),
            dialog: signal(Dialog::Browse),
            draft: signal(String::new()),
            days: signal(5),
            job: signal(0),
            loading: signal(false),
            writing: signal(false),
            error: signal(String::new()),
        }
    }

    fn request<T: Send + 'static>(
        self,
        writing: bool,
        work: impl FnOnce(&dyn ProjectService, &store::HistoryTarget) -> CoreResult<T> + Send + 'static,
        done: impl FnOnce(T) + 'static,
    ) {
        if self.writing.get_untracked() {
            return;
        }
        let target = self.target.get();
        if !store::workspace_folders().contains(&target.root) {
            self.error.set(nsh_core::t!("failures.workspace_root"));
            return;
        }
        self.job.update(|n| *n += 1);
        let job = self.job.get_untracked();
        self.error.set(String::new());
        self.loading.set(true);
        self.writing.set(writing);
        let project = app_services().project;
        self.owner.run(|| {
            spawn(async move {
                let result = blocking(move || work(project.as_ref(), &target)).await;
                if !self.owner.is_live()
                    || self.job.get_untracked() != job
                    || store::local_history_modal().as_ref() != Some(&self.target.get())
                {
                    return;
                }
                self.loading.set(false);
                self.writing.set(false);
                match result {
                    Ok(Ok(value)) => done(value),
                    Ok(Err(e)) => self.error.set(e.to_string()),
                    Err(e) => self.error.set(e.to_string()),
                }
            })
        });
    }

    fn load(self) {
        self.preview.set(None);
        let query = self.query.get_untracked();
        self.request(
            false,
            move |project, target| {
                project.local_history_timeline(&target.root, &target.path, target.directory, &query)
            },
            move |timeline| {
                self.days.set(timeline.days);
                let id = timeline.revisions.first().map(|r| r.id);
                self.rows.set(Rc::new(timeline.revisions));
                self.selected.set(None);
                if let Some(id) = id {
                    self.select(id);
                }
            },
        );
    }

    fn select(self, id: i64) {
        if self.writing.get_untracked()
            || (self.selected.get_untracked() == Some(id) && self.error.get_untracked().is_empty())
        {
            return;
        }
        self.selected.set(Some(id));
        self.preview.set(None);
        self.request(
            false,
            move |p, t| p.preview_local_history(&t.root, id),
            move |preview| {
                let same = self
                    .rows
                    .with_untracked(|entries| entries.contains(&preview.revision));
                if !same || id != preview.revision.id {
                    self.error.set(nsh_core::t!("failures.file_info"));
                    return;
                }
                self.preview.set(Some(Rc::new(preview)));
            },
        );
    }
    fn cancel(self) {
        if self.writing.get_untracked() {
            return;
        }
        if self.dialog.get_untracked() == Dialog::Browse || self.target.get().put_label {
            self.job.update(|n| *n += 1);
            store::close_local_history_modal();
        } else {
            self.error.set(String::new());
            self.dialog.set(Dialog::Browse);
            self.plan.set(None);
        }
    }
    fn prompt(self, dialog: Dialog) {
        if self.writing.get_untracked() {
            return;
        }
        self.error.set(String::new());
        self.draft.set(if dialog == Dialog::Retention {
            self.days.get_untracked().to_string()
        } else {
            String::new()
        });
        self.dialog.set(dialog);
    }
    fn save_label(self) {
        let label = self.draft.get_untracked().trim().to_owned();
        if label.is_empty() {
            return;
        }
        let t = self.target.get();
        let path = t.root.join(&t.path);
        let buffer = store::history_buffer(&path);
        if t.directory && store::has_dirty_path(|p| p.starts_with(&path)) {
            self.error.set(nsh_core::t!("history_tools.unsaved"));
            return;
        }
        self.request(
            true,
            move |p, t| {
                if let Some(text) = buffer {
                    p.save_local_history(&t.root, &t.path, &text, Some(&label))
                } else {
                    p.label_local_history_entry(&t.root, &t.path, &label)
                }
            },
            move |()| {
                if t.put_label {
                    self.cancel();
                } else {
                    self.dialog.set(Dialog::Browse);
                    self.load();
                }
            },
        );
    }
    fn retention(self) -> Option<u16> {
        self.draft
            .with(|value| value.trim().parse().ok().filter(|n| (1..=3650).contains(n)))
    }
    fn set_days(self) {
        let Some(days) = self.retention() else {
            return;
        };
        self.request(
            true,
            move |p, _| p.set_local_history_days(days),
            move |()| {
                self.dialog.set(Dialog::Browse);
                self.load();
            },
        );
    }

    fn entries(self, all: bool) -> Vec<Revision> {
        let Some(preview) = self.preview.get_untracked() else {
            return vec![];
        };
        if all || preview.revision.kind == Kind::Directory {
            self.rows.with_untracked(|rows| {
                rows.iter()
                    .filter(|row| {
                        row.change_id == preview.revision.change_id
                            && (all || Path::new(&row.path).starts_with(&preview.revision.path))
                    })
                    .cloned()
                    .collect()
            })
        } else {
            vec![preview.revision.clone()]
        }
    }

    fn revert(self, all: bool) {
        let Some(preview) = self.preview.get_untracked() else {
            return;
        };
        let selected = self.entries(all);
        let t = self.target.get();
        let target = t.root.join(&preview.revision.path);
        // Directory timelines may deliberately restore deleted entries.
        // A file timeline must still describe the exact file we opened.
        if !t.directory
            && (!preview.exists
                || selected.len() != 1
                || selected[0].path != t.path
                || !store::history_file_is_current(&t, &target))
        {
            self.error.set(nsh_core::t!("failures.workspace_changed"));
            return;
        }
        let ids = selected.iter().map(|row| row.id).collect::<Vec<_>>();
        let encodings = selected
            .iter()
            .map(|row| {
                let encoding = if row.id == preview.revision.id {
                    preview.revision.encoding
                } else {
                    row.encoding
                };
                (t.root.join(&row.path), encoding)
            })
            .collect::<Vec<_>>();
        let targets = selected
            .iter()
            .map(|row| t.root.join(&row.path))
            .collect::<std::collections::HashSet<_>>();
        if let Err(message) = store::check_history_targets(&targets, !all && preview.exists) {
            self.error.set(message);
            return;
        }
        let current = if all { None } else { preview.current.clone() };
        let dirty = store::history_buffer(&target);
        let save = dirty.clone();
        let name = preview.revision.path.clone();
        let label = nsh_core::t!("modals.history_before_restore");
        self.request(
            true,
            move |p, t| {
                if let Some(content) = save {
                    p.save_local_history(&t.root, &name, &content, Some(&label))?;
                }
                p.restore_local_history(&t.root, &ids, current.as_deref())
            },
            move |paths| {
                store::history_restored_encoded(&paths, dirty.as_deref(), &encodings);
                store::close_local_history_modal();
            },
        );
    }
}

pub fn local_history_modal() -> impl IntoElement {
    when(
        || store::local_history_modal().is_some(),
        || {
            let target = store::local_history_modal().expect("active history");
            let label = target.put_label;
            let state = History::new(target);
            crate::modals::dismiss_on_escape(move || state.cancel());
            if label {
                state.prompt(Dialog::Label);
            } else {
                state.load();
                if state.target.get().directory {
                    nsh_core::element::on_key_with(
                        "ctrl+p",
                        nsh_core::element::KeyOptions::default(),
                        move |_| {
                            if state.dialog.get_untracked() == Dialog::Browse {
                                state.group.update(|v| *v = !*v);
                            }
                        },
                    );
                }
                let initialized = stored(false);
                effect(move || {
                    let _ = state.query.get();
                    if initialized.replace(true) {
                        state.preview.set(None);
                        state.job.update(|n| *n += 1);
                        let timer = set_timeout(Duration::from_millis(180), move || state.load());
                        cleanup(move || {
                            timer.cancel();
                        });
                    }
                });
            }
            timeline::surface(state, label)
        },
    )
}
