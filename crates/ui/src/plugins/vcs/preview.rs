//! Read-only previews are scoped to the tool window. Never replace a pending
//! index review or activate an editor tab when the selection moves.
use super::*;
use crate::{controls::icon_button, icons::Lucide};
use nsh_base::theme;

#[derive(Default, Clone)]
struct Pane<const LOG: bool> {
    enabled: bool,
    ticket: u64,
    path: Option<String>,
    patch: Option<Result<Arc<str>, String>>,
}

pub(super) fn clear<const LOG: bool>(reset: bool) {
    crate::projects::local::<Pane<LOG>>().update(|p| {
        *p = Pane {
            enabled: !reset && p.enabled,
            ticket: p.ticket.wrapping_add(1),
            ..Default::default()
        };
    });
}

pub(super) fn visible<const LOG: bool>() -> bool {
    crate::projects::local::<Pane<LOG>>().with_untracked(|p| p.enabled)
}

pub(super) fn load<const LOG: bool>(root: PathBuf, op: Operation) {
    if !visible::<LOG>() {
        return;
    }
    let pane = crate::projects::local::<Pane<LOG>>();
    let ticket = pane.with_untracked(|p| p.ticket.wrapping_add(1));
    pane.update(|p| {
        p.ticket = ticket;
        p.path = op.path().map(str::to_owned);
        p.patch = None;
    });
    graph::read(root, op, move |result| {
        if pane.with_untracked(|p| p.ticket == ticket) {
            let patch = match result {
                Ok(Response::Diff { patch }) => Ok(Arc::from(patch)),
                Err(message) => Err(message),
                _ => Err(nsh_core::t!("failures.git_expired")),
            };
            pane.update(|p| p.patch = Some(patch));
        }
    });
}

pub(super) fn change(c: &VcsChange) {
    if let Some(root) = store::git::selected() {
        load::<false>(
            root,
            Operation::Diff {
                path: c.path.clone(),
                staged: c.staged,
            },
        );
    }
}

pub(super) fn toggle<const LOG: bool>() -> impl IntoElement {
    let pane = crate::projects::local::<Pane<LOG>>();
    icon_button(
        Lucide::Eye,
        tr(if LOG {
            "vcs.show_preview"
        } else {
            "vcs.preview_diff"
        }),
        move || pane.with(|p| p.enabled),
        move || {
            if visible::<LOG>() {
                clear::<LOG>(true);
                return;
            }
            pane.update(|p| p.enabled = true);
            if LOG {
                graph::preview_first();
            } else if let Some(first) =
                crate::projects::local::<Window>().with_untracked(|w| w.changes.first().cloned())
            {
                change(&first);
            }
        },
    )
    .test_id(if LOG {
        "git.log.preview"
    } else {
        "git.commit.preview"
    })
}

pub(super) fn pane<const LOG: bool>() -> impl IntoElement {
    let pane = crate::projects::local::<Pane<LOG>>();
    when(
        move || pane.with(|p| p.enabled),
        move || {
            view()
                .flex_col()
                .flex_1()
                .w_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .border_t_1()
                .border_color(|| theme().border)
                .child(dynamic(move || {
                    let state = pane.get();
                    let mut content = view().size_full().min_h(px(0.)).flex_col();
                    if let Some(path) = &state.path {
                        content = content.child(
                            text(path.clone())
                                .truncate()
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                    let body = match state.patch {
                        Some(Ok(patch)) => panel::diff(&patch),
                        Some(Err(error)) => text(error)
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                            .into_element(),
                        None => text(tr(if state.path.is_some() {
                            "vcs.busy"
                        } else {
                            "vcs.no_diff"
                        }))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                    };
                    content.child(view().flex_1().min_h(px(0.)).w_full().child(body))
                }))
        },
    )
}
