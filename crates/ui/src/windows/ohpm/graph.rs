use super::{local_state, store};
use crate::{
    controls::{
        button, hint_tooltip, lucide_icon, primary_button, scope_chip, secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{OhpmAnalysis, OhpmDependencyNode as Node, OhpmVersionConflict as Conflict};
use std::{collections::HashSet, sync::Arc};

#[derive(Default, Clone)]
struct State {
    generation: u64,
    busy: bool,
    data: Arc<OhpmAnalysis>,
    query: String,
    only_conflicts: bool,
    collapsed: HashSet<Vec<usize>>,
    pending: Option<(Conflict, String)>,
    error: String,
}
fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn busy() -> bool {
    state().with(|s| s.busy) || store::ohpm_busy() || store::build_busy()
}
pub(super) fn visible() -> bool {
    local_state().with(|s| s.graph)
}
pub(super) fn show(active: bool) {
    local_state().update(|s| s.graph = active);
}

pub(super) fn reset_workspace() {
    state().update(|s| {
        *s = State {
            generation: s.generation + 1,
            ..Default::default()
        };
    });
}

fn refresh() {
    let project = app_services().project;
    let root = store::current_project_root();
    state().update(|s| {
        s.generation += 1;
        s.busy = true;
        s.error.clear();
        s.pending = None;
        s.collapsed.clear();
    });
    let generation = state().with_untracked(|s| s.generation);
    crate::plugins::background_task(
        move |_| project.analyze_ohpm(&root).map_err(|e| e.to_string()),
        move |result| {
            state().update(|s| {
                if s.generation != generation {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(report) => s.data = Arc::new(report),
                    Err(error) => {
                        s.error = error;
                        s.data = Arc::default();
                    }
                }
            });
        },
    );
}

fn header() -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(
            text_field()
                .min_w(px(180.))
                .flex_1()
                .placeholder(tr_string("ohgraph.filter"))
                .value(|| state().with(|s| s.query.clone()))
                .on_change(|text: &str| {
                    state().update(|s| {
                        if s.query != text {
                            s.query = text.to_owned();
                            s.collapsed.clear();
                        }
                    })
                }),
        )
        .child(scope_chip(
            tr("ohgraph.only"),
            || state().with(|s| s.only_conflicts),
            || {
                state().update(|s| {
                    s.only_conflicts = !s.only_conflicts;
                    s.collapsed.clear();
                })
            },
        ))
        .child(secondary_button(tr("ohgraph.reload"), refresh).disabled(busy))
}

fn conflict_card(c: &Conflict) -> View {
    let mut card = view()
        .w_full()
        .flex_col()
        .border_b_1()
        .border_color(|| theme().border)
        .gap_2()
        .p_2()
        .child(
            text(c.name.clone())
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(c.name.clone()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.))
                .text_color(|| theme().destructive),
        )
        .child(
            text(c.modules.join(", "))
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(c.modules.join(", ")))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    if let Some(v) = &c.current_override {
        let value = format!("overrides  ·  {v}");
        card = card.child(
            text(value.clone())
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(value))
                .text_size(px(12.)),
        );
    }
    card = card.child(
        text(tr(if c.can_override {
            "ohgraph.choose"
        } else {
            "ohgraph.local"
        }))
        .text_size(px(12.)),
    );
    let mut choices = view().w_full().flex_row().flex_wrap().gap_1();
    for version in &c.versions {
        let version = version.clone();
        let cp = c.clone();
        let selected = (cp.name.clone(), version.clone());
        let editable = c.can_override;
        let label = version.clone();
        choices = choices.child(
            scope_chip(
                version.clone(),
                move || {
                    state().with(|s| {
                        s.pending
                            .as_ref()
                            .is_some_and(|(c, v)| c.name == selected.0 && *v == selected.1)
                    })
                },
                move || state().update(|s| s.pending = Some((cp.clone(), version.clone()))),
            )
            .min_w(px(0.))
            .max_w(relative(1.))
            .overflow_hidden()
            .tooltip(hint_tooltip(label))
            .disabled(move || !editable || busy()),
        );
    }
    card.child(choices)
}

fn conflicts() -> impl IntoElement {
    view()
        .w(relative(0.36))
        .min_w(px(240.))
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .border_l_1()
        .border_color(|| theme().border)
        .child(
            text(|| {
                format!(
                    "{}  ({})",
                    tr("ohgraph.conflicts")(),
                    state().with(|s| s.data.conflicts.len())
                )
            })
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .p_2(),
        )
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(dynamic(|| {
            let data = state().with(|s| s.data.clone());
            let mut list = view().w_full().flex_col();
            if data.conflicts.is_empty() {
                list = list.child(text(tr("ohgraph.none")).text_size(px(12.)).p_2());
            }
            for c in &data.conflicts {
                list = list.child(conflict_card(c));
            }
            list
        })))
        .child(when(
            || state().with(|s| s.pending.is_some()),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .p_2()
                    .gap_1()
                    .bg(|| theme().muted)
                    .child(
                        text(|| {
                            state().with(|s| {
                                s.pending
                                    .as_ref()
                                    .map(|(c, v)| format!("{} → {v}", c.name))
                                    .unwrap_or_default()
                            })
                        })
                        .w_full()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.)),
                    )
                    .child(text(tr("ohgraph.notice")).text_size(px(12.)))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                primary_button(tr("ohgraph.pin"), || {
                                    if let Some((conflict, version)) =
                                        state().with_untracked(|s| s.pending.clone())
                                    {
                                        store::pin_ohpm_version(conflict, version);
                                        state().update(|s| s.pending = None);
                                    }
                                })
                                .disabled(busy),
                            )
                            .child(secondary_button(tr("ohgraph.cancel"), || {
                                state().update(|s| s.pending = None)
                            })),
                    )
            },
        ))
}

fn branch(
    path: Vec<usize>,
    label: String,
    expanded: bool,
    leaf: bool,
    conflict: bool,
) -> impl IntoElement {
    let icon = if leaf {
        Lucide::Package
    } else if expanded {
        Lucide::ChevronDown
    } else {
        Lucide::ChevronRight
    };
    let pad = 6. + (path.len() - 1).min(12) as f32 * 15.;
    button()
        .w_full()
        .min_h(px(26.))
        .pl(px(pad))
        .pr_1()
        .flex_row()
        .items_center()
        .gap_1()
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            if !leaf {
                state().update(|s| {
                    if !s.collapsed.remove(&path) {
                        s.collapsed.insert(path.clone());
                    }
                })
            }
        })
        .child(lucide_icon(icon, 14., move || {
            color(if conflict {
                theme().destructive
            } else {
                theme().muted_foreground
            })
        }))
        .child(
            text(label.clone())
                .text_size(px(12.))
                .truncate()
                .flex_1()
                .min_w(px(0.))
                .text_color(move || {
                    if conflict {
                        theme().destructive
                    } else {
                        theme().foreground
                    }
                }),
        )
        .tooltip(hint_tooltip(label))
}

struct Tree<'a> {
    state: &'a State,
    conflicts: HashSet<&'a str>,
    query: String,
}
impl Tree<'_> {
    fn matches(&self, node: &Node) -> bool {
        let matching = !self.state.only_conflicts || self.conflicts.contains(node.name.as_str());
        (matching
            && (self.query.is_empty()
                || node.name.to_lowercase().contains(&self.query)
                || node.requested.to_lowercase().contains(&self.query)
                || node
                    .resolved
                    .as_ref()
                    .is_some_and(|v| v.to_lowercase().contains(&self.query))))
            || node.children.iter().any(|c| self.matches(c))
    }
    fn append(&self, mut out: View, parent: &[usize], nodes: &[Node]) -> View {
        for (i, n) in nodes.iter().enumerate() {
            if !self.matches(n) {
                continue;
            }
            let mut path = parent.to_vec();
            path.push(i);
            let version = n
                .resolved
                .clone()
                .unwrap_or_else(tr_string("ohgraph.missing"));
            let mut label = format!("{}  {} → {}", n.name, n.requested, version);
            if n.cycle {
                label.push_str(&format!("  ·  {}", tr("ohgraph.cycle")()));
            }
            let open = !self.state.collapsed.contains(&path);
            out = out.child(branch(
                path.clone(),
                label,
                open,
                n.children.is_empty(),
                self.conflicts.contains(n.name.as_str()),
            ));
            if open {
                out = self.append(out, &path, &n.children)
            }
        }
        out
    }
}
fn tree() -> View {
    let s = state().get();
    let mut out = view().flex_col().w_full().min_w(px(0.));
    if s.busy {
        return out.child(text(tr("ohgraph.reading")).text_size(px(13.)));
    }
    if !s.error.is_empty() {
        return out.child(
            text(s.error)
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        );
    }
    if s.data.trees.is_empty() {
        return out.child(text(tr("ohgraph.empty")).text_size(px(13.)));
    }
    let tree = Tree {
        state: &s,
        query: s.query.trim().to_lowercase(),
        conflicts: s.data.conflicts.iter().map(|c| c.name.as_str()).collect(),
    };
    for (i, m) in s.data.trees.iter().enumerate() {
        let path = vec![i];
        let open = !s.collapsed.contains(&path);
        let file = m.lockfile.clone();
        out = out.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .bg(|| theme().muted)
                .child(view().flex_1().min_w(px(0.)).child(branch(
                    path.clone(),
                    m.module.clone(),
                    open,
                    false,
                    false,
                )))
                .child(crate::controls::icon_button(
                    Lucide::FolderOpen,
                    tr("ohgraph.open"),
                    || false,
                    move || store::open_diagnostic_location(file.clone(), 1, 1),
                )),
        );
        if open {
            out = tree.append(out, &path, &m.dependencies)
        }
    }
    out
}

pub(super) fn body() -> impl IntoElement {
    let target = computed(|| (store::current_project_root(), store::ohpm_busy()));
    effect(move || {
        let (_, running) = target.get();
        if !running {
            untracked(refresh)
        }
    });
    cleanup(reset_workspace);
    view()
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .p_3()
        .gap_2()
        .child(header())
        .child(
            view()
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .flex_row()
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.))
                        .flex_col()
                        .child(
                            text(tr("ohgraph.tree"))
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .p_2(),
                        )
                        .child(
                            scroll()
                                .flex_1()
                                .min_h(px(0.))
                                .w_full()
                                .child(dynamic(tree)),
                        ),
                )
                .child(conflicts()),
        )
}

#[test]
fn filtering_on_conflicts_keeps_each_parent_visible() {
    let state = State {
        only_conflicts: true,
        query: "2.1".into(),
        ..Default::default()
    };
    let tree = Tree {
        state: &state,
        conflicts: HashSet::from(["@test/pkg"]),
        query: state.query.clone(),
    };
    let child = Node {
        name: "@test/pkg".into(),
        requested: "^2".into(),
        resolved: Some("2.1".into()),
        cycle: false,
        children: vec![],
    };
    let mut parent = Node {
        name: "entry".into(),
        requested: "1".into(),
        resolved: Some("1.0".into()),
        cycle: false,
        children: vec![child],
    };
    assert!(tree.matches(&parent));
    parent.children[0].resolved = Some("2.1.0-RC.2".into());
    parent.children[0].requested = "^2.1.0-Beta".into();
    let mut tree = tree;
    tree.query = "rc.2".into();
    assert!(tree.matches(&parent));
    tree.query = "beta".into();
    assert!(tree.matches(&parent));
    parent.children[0].name = "other".into();
    assert!(!tree.matches(&parent));
}
