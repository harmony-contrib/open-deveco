use super::*;
use Hierarchy::*;
use open_deveco_core::{
    LspService,
    source::{Hierarchy, SymbolSite},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Navigate {
    Implementation,
    Type,
    Super,
    Calls,
    Types,
}
pub(crate) const NAVIGATION: &[(&str, Navigate)] = &[
    ("source.implementation", Navigate::Implementation),
    ("source.type", Navigate::Type),
    ("source.super", Navigate::Super),
    ("source.calls", Navigate::Calls),
    ("source.types", Navigate::Types),
];
#[derive(Clone)]
pub(crate) struct Row {
    pub site: SymbolSite,
    pub depth: usize,
    pub open: bool,
    pub leaf: bool,
}
#[derive(Clone, Default)]
pub(crate) struct Tree {
    pub direction: Option<Hierarchy>,
    pub rows: Vec<Row>,
    pub busy: bool,
    pub error: Option<String>,
    pub single: bool,
    pub sort: bool,
    pub pinned: Option<Box<Tree>>,
}
pub(crate) fn tree() -> Signal<Tree> {
    crate::projects::local::<Tree>()
}
pub(super) fn reset() {
    Query::Hierarchy.cancel();
    Query::JumpToSymbol.cancel();
    tree().set(Tree::default());
}
pub(super) fn show(tab: RightPanelTab) {
    state().update(|s| s.open_tool(tab));
}
pub(crate) fn jump(site: &SymbolSite) {
    let p = site.location.range.start;
    open_diagnostic_location(site.location.file.clone(), p.line + 1, p.column + 1);
}
pub(crate) fn go(action: Navigate) {
    let Some((path, text)) = active_file_snapshot() else {
        return;
    };
    let pos = selection().start;
    let direction = match action {
        Navigate::Calls => Some(Callers),
        Navigate::Types => Some(Supertypes),
        _ => None,
    };
    // A single-target navigation should leave even an in-flight hierarchy intact.
    let lane = if direction.is_some() {
        Query::JumpToSymbol.cancel();
        show(RightPanelTab::Hierarchy);
        tree().update(|s| {
            s.busy = true;
            s.error = None;
            s.rows.clear();
            s.direction = direction;
        });
        Query::Hierarchy
    } else {
        Query::JumpToSymbol
    };
    let lsp = app_services().lsp;
    lane.schedule(
        move |_, _| {
            match action {
                Navigate::Implementation => lsp.goto_implementation(&path, &text, pos),
                Navigate::Type => lsp.goto_type_definition(&path, &text, pos),
                Navigate::Types => lsp.prepare_type_hierarchy(&path, &text, pos),
                Navigate::Super => lsp.goto_super_method(&path, &text, pos),
                Navigate::Calls => lsp.prepare_call_hierarchy(&path, &text, pos),
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            let report = |message| {
                if direction.is_some() {
                    notice(message);
                } else {
                    set_status_custom(message);
                }
            };
            match result {
                Ok(sites) if sites.is_empty() => report(nsh_core::t!("source.empty").to_string()),
                Ok(sites) if sites.len() == 1 && direction.is_none() => jump(&sites[0]),
                Ok(sites) => {
                    if direction.is_none() {
                        Query::Hierarchy.cancel();
                    }
                    show(RightPanelTab::Hierarchy);
                    tree().update(|s| {
                        s.busy = false;
                        s.direction = direction;
                        s.error = None;
                        s.rows = sites
                            .into_iter()
                            .map(|site| Row {
                                site,
                                depth: 0,
                                open: false,
                                leaf: direction.is_none(),
                            })
                            .collect();
                    });
                    if direction.is_some() {
                        toggle(0);
                    }
                }
                Err(err) => report(err),
            }
        },
    );
}
fn notice(err: String) {
    set_status_custom(err.clone());
    tree().update(|s| {
        s.busy = false;
        s.error = Some(err);
    });
}
fn children(
    lsp: &dyn LspService,
    site: &SymbolSite,
    direction: Hierarchy,
) -> Result<Vec<SymbolSite>, String> {
    match direction {
        Callers => lsp.incoming_calls(site),
        Callees => lsp.outgoing_calls(site),
        Supertypes | Subtypes => lsp.type_hierarchy(site, direction == Supertypes),
    }
    .map_err(|err| err.to_string())
}
fn collapse(rows: &mut Vec<Row>, index: usize) {
    let depth = rows[index].depth;
    let count = rows[index + 1..]
        .iter()
        .take_while(|r| r.depth > depth)
        .count();
    rows.drain(index + 1..index + 1 + count);
    rows[index].open = false;
}
pub(crate) fn toggle(index: usize) {
    let Some((direction, row)) =
        tree().with_untracked(|s| (!s.busy).then_some((s.direction?, s.rows.get(index)?.clone())))
    else {
        return;
    };
    if row.leaf {
        return;
    }
    if row.open {
        tree().update(|s| collapse(&mut s.rows, index));
        return;
    }
    tree().update(|s| {
        s.busy = true;
        s.error = None;
    });
    let lsp = app_services().lsp;
    Query::Hierarchy.schedule(
        move |_, _| children(lsp.as_ref(), &row.site, direction),
        move |result| match result {
            Err(err) => notice(err),
            Ok(sites) => tree().update(|s| {
                s.busy = false;
                expand(s, index, sites);
            }),
        },
    );
}
pub(crate) fn refresh(direction: Hierarchy) {
    Query::Hierarchy.cancel();
    tree().update(|s| {
        s.direction = Some(direction);
        s.busy = false;
        s.error = None;
        s.rows.retain(|r| r.depth == 0);
        for r in &mut s.rows {
            r.open = false;
            r.leaf = false;
        }
    });
    toggle(0);
}
pub(crate) fn collapse_all() {
    Query::Hierarchy.cancel();
    tree().update(|s| {
        s.busy = false;
        s.rows.retain(|r| r.depth == 0);
        for row in &mut s.rows {
            row.open = false;
        }
    });
}

fn expand(s: &mut Tree, index: usize, mut sites: Vec<SymbolSite>) {
    if s.sort {
        sites.sort_by(|a, b| a.label.cmp(&b.label));
    }
    let depth = s.rows[index].depth;
    s.rows[index].leaf = sites.is_empty();
    s.rows[index].open = !sites.is_empty();
    let mut ancestors = vec![];
    let mut parent_depth = depth + 1;
    for row in s.rows[..=index].iter().rev() {
        if row.depth < parent_depth {
            ancestors.push(row.site.location.clone());
            parent_depth = row.depth;
        }
    }
    s.rows.splice(
        index + 1..index + 1,
        sites.into_iter().map(|site| Row {
            leaf: ancestors.contains(&site.location),
            site,
            depth: depth + 1,
            open: false,
        }),
    );
}
pub(crate) fn expand_all() {
    let mut snapshot = tree().get_untracked();
    let Some(direction) = snapshot.direction else {
        return;
    };
    if snapshot.busy {
        return;
    }
    snapshot.pinned = None;
    let lsp = app_services().lsp;
    tree().update(|s| s.busy = true);
    Query::Hierarchy.schedule(
        move |_, ticket| {
            let mut i = 0;
            let mut seen = std::collections::HashSet::new();
            while i < snapshot.rows.len() && !ticket.cancelled() {
                let row = &snapshot.rows[i];
                let loc = &row.site.location;
                if !row.open && !row.leaf && seen.insert((loc.file.clone(), loc.range)) {
                    let sites = children(lsp.as_ref(), &row.site, direction)?;
                    expand(&mut snapshot, i, sites);
                }
                i += 1;
            }
            Ok(snapshot.rows)
        },
        |result| match result {
            Ok(rows) => tree().update(|s| {
                s.rows = rows;
                s.busy = false;
                s.error = None;
            }),
            Err(err) => notice(err),
        },
    );
}
pub(crate) fn pin() {
    tree().update(|s| {
        if s.pinned.is_some() {
            s.pinned = None;
        } else if !s.rows.is_empty() && !s.busy {
            s.pinned = Some(Box::new(s.clone()));
        }
    });
}
pub(crate) fn restore_pin() {
    Query::Hierarchy.cancel();
    tree().update(|s| {
        if let Some(mut saved) = s.pinned.take() {
            std::mem::swap(&mut *saved, s);
            saved.busy = false;
            if !saved.rows.is_empty() {
                s.pinned = Some(saved);
            }
        }
    });
}
pub(crate) fn cannot_export() -> bool {
    tree().with(|s| s.busy || s.rows.is_empty())
}
pub(crate) fn export_text() {
    if cannot_export() {
        return;
    }
    use nsh_core::file_dialog::SaveDialog;
    let project = app_services().project;
    let mut out = String::new();
    tree().with_untracked(|s| {
        for row in &s.rows {
            let location = &row.site.location;
            writeln!(
                out,
                "{}{}    {}:{}",
                "  ".repeat(row.depth),
                row.site.label,
                location.file.display(),
                location.range.start.line + 1
            )
            .unwrap();
        }
    });
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            match pick_save_path(
                SaveDialog::new()
                    .file_name("hierarchy.txt")
                    .title(nsh_core::t!("source.export_text")),
            )
            .await
            {
                Ok(Some(file)) => match project.write_project_file(&file, &out) {
                    Ok(()) => set_status_custom(file.display().to_string()),
                    Err(err) => set_status_custom(err.to_string()),
                },
                Ok(None) => {}
                Err(err) => set_status_custom(err),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn Hierarchies() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        cpp::show_graph(
            open_deveco_core::cpp::IncludeHierarchyNode {
                path: "Widget.h".into(),
                line: 0,
                cycle: false,
                children: vec![],
            },
            true,
        );
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::primary_button("Callers", || {
                tree().update(|t| {
                    t.direction = Some(Callers);
                    t.rows = vec![Row {
                        site: SymbolSite {
                            label: "renderWidget".into(),
                            location: LocationLink {
                                file: "widget.ets".into(),
                                range: Default::default(),
                            },
                        },
                        depth: 0,
                        open: false,
                        leaf: true,
                    }];
                });
                show(RightPanelTab::Hierarchy);
            }))
            .child(crate::controls::primary_button("Includes", || {
                show(RightPanelTab::IncludeHierarchy)
            }))
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn switching_hierarchies_preserves_both_results() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Hierarchies>());
        cfg.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:cpp.hierarchy")?;
        app.press("Callers")?;
        app.wait_for("text:renderWidget")?;
        assert!(!app.screen().matches("id:cpp.hierarchy")?);
        app.press("Includes")?;
        app.wait_for("text:Widget.h")?;
        assert!(!app.screen().matches("id:source.hierarchy")?);
        Ok(())
    }

    #[test]
    fn folding_one_branch_preserves_siblings() {
        let mut rows = [0, 1, 2, 3, 1, 0]
            .into_iter()
            .map(|depth| Row {
                site: SymbolSite {
                    label: "f".into(),
                    location: LocationLink {
                        file: "test.ets".into(),
                        range: Default::default(),
                    },
                },
                depth,
                open: true,
                leaf: false,
            })
            .collect();
        collapse(&mut rows, 1);
        assert_eq!(
            rows.iter().map(|r| r.depth).collect::<Vec<_>>(),
            [0, 1, 1, 0]
        );
        assert!(!rows[1].open);
    }
}
