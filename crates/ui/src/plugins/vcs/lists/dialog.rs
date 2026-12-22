//! Native Commit-window changelist and move dialogs. Keep the fields alive
//! while a background metadata check is pending or a validation error is shown.
use super::*;
use crate::controls::{
    menu_action, modal_backdrop, modal_shell, selected_input, state_checkbox, text_field, top_menu,
};
use nsh_base::theme;

#[derive(Clone, Default)]
struct Fields {
    name: String,
    comment: String,
    activate: bool,
}

fn fields() -> Signal<Fields> {
    crate::projects::local::<Fields>()
}

pub(in crate::plugins::vcs) fn new_list() {
    open(Page::New);
}

pub(super) fn movable(path: &str) -> bool {
    !writing()
        && crate::projects::local::<Window>().with_untracked(|w| {
            current(w)
                && w.directory.is_none()
                && w.provider.as_ref().is_some_and(|p| p.id.is_empty())
                && w.changes
                    .iter()
                    .any(|c| c.path == path && c.status != ChangeKind::Conflicted)
        })
}

pub(in crate::plugins::vcs) fn move_to(path: String) {
    if !movable(&path) {
        return;
    }
    let root = store::git::selected();
    let state = model();
    if !state.with_untracked(|m| m.busy) {
        if let Some(list) = state.with_untracked(|m| {
            m.data
                .files
                .get(&path)
                .filter(|_| m.root == root)
                .map(|owner| owner.list)
        }) {
            open(Page::Move(Item { path, block: None }, list));
            return;
        }
        submit(ListRequest::Refresh);
    }
    // The regular Changes tree is interactive before list metadata arrives.
    if state.with_untracked(|m| m.refreshing && m.root == root) {
        state.update(|m| m.page = Some(Page::LoadingMove(path)));
    } else {
        error(nsh_core::t!("failures.git_expired"));
    }
}

pub(super) fn open(page: Page) {
    let id = match &page {
        Page::Edit(id) | Page::Move(_, id) => Some(*id),
        _ => None,
    };
    let data = snapshot();
    let list = data.lists.iter().find(|l| Some(l.id) == id);
    fields().set(Fields {
        name: list
            .map(title)
            .unwrap_or_else(|| nsh_core::t!("change_lists.initial")),
        comment: list.map(|l| l.comment.clone()).unwrap_or_default(),
        activate: matches!(page,Page::Edit(id) if id==data.active),
    });
    show(page)
}

fn busy() -> bool {
    model().with(|m| m.busy) || writing()
}

fn footer(
    key: &'static str,
    disabled: impl Fn() -> bool + 'static,
    action: impl Fn() + 'static,
) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(view().flex_1())
        .child(secondary_button(tr("modals.cancel"), close))
        .child(
            primary_button(tr(key), action)
                .disabled(disabled)
                .test_id("list-submit"),
        )
}

fn label(key: &'static str) -> AnyElement {
    text(tr(key))
        .w(px(70.))
        .text_size(px(13.))
        .text_color(|| theme().foreground)
        .into_element()
}

fn existing(name: &str) -> Option<u64> {
    snapshot()
        .lists
        .iter()
        .find(|l| title(l).eq_ignore_ascii_case(name.trim()))
        .map(|l| l.id)
}

fn invalid_form() -> bool {
    if busy() {
        return true;
    }
    fields().with(|f| {
        let name = f.name.trim();
        if name.is_empty() || name.len() > 240 || f.comment.len() > 8192 {
            return true;
        }
        let id = existing(name);
        model().with(|m| match &m.page {
            Some(Page::New) => id.is_some(),
            Some(Page::Edit(current)) => id.is_some_and(|id| id != *current),
            Some(Page::Move(_, _)) => false,
            _ => true,
        })
    })
}

fn save() {
    if invalid_form() {
        return;
    }
    let Fields {
        name,
        comment,
        activate,
    } = fields().get_untracked();
    let page = model().with_untracked(|m| m.page.clone());
    let request = match page {
        Some(Page::Edit(list)) => ListRequest::Edit {
            list,
            name,
            comment,
            activate,
        },
        Some(Page::Move(item, _)) => match existing(&name) {
            Some(list) => ListRequest::Move {
                item,
                list,
                activate,
            },
            None => ListRequest::Create {
                name,
                comment,
                activate,
                item: Some(item),
            },
        },
        Some(Page::New) => ListRequest::Create {
            name,
            comment,
            activate,
            item: None,
        },
        _ => return,
    };
    submit(request)
}

fn edit(shell: View, moving: bool, already_active: bool) -> View {
    let draft = fields();
    let initial = draft.with_untracked(|f| f.name.clone());
    let end = initial.encode_utf16().count() as u32;
    let (_, input) = selected_input(initial, end);
    let mut name = view()
        .w_full()
        .flex_row()
        .items_center()
        .child(label("change_lists.name"))
        .child(
            input
                .test_id("list-name")
                .flex_1()
                .h(px(28.))
                .min_w(px(0.))
                .value(move || draft.with(|f| f.name.clone()))
                .on_change(move |s: &str| draft.update(|f| f.name = s.to_owned()))
                .on_submit(|_: &str| save()),
        );
    if moving {
        let choices = snapshot()
            .lists
            .iter()
            .map(|l| {
                let caption = title(l);
                let note = l.comment.clone();
                menu_action(SharedString::from(caption.clone()), move || {
                    draft.update(|f| {
                        f.name = caption.clone();
                        f.comment = note.clone();
                    })
                })
                .test_id(&format!("list-choice:{}", l.id))
                .into_element()
            })
            .collect();
        name = name.child(top_menu(tr("change_lists.choose"), choices));
    }
    shell
        .child(name)
        .child(when(
            move || {
                draft.with(|f| {
                    let id = existing(&f.name);
                    model().with(|m| match &m.page {
                        Some(Page::New) => id.is_some(),
                        Some(Page::Edit(current)) => id.is_some_and(|id| id != *current),
                        _ => false,
                    })
                })
            },
            || {
                text(tr("change_lists.duplicate"))
                    .test_id("list-duplicate")
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .child(label("change_lists.comment"))
                .child(
                    text_field()
                        .test_id("list-comment")
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(66.))
                        .multiline(true)
                        .value(move || draft.with(|f| f.comment.clone()))
                        .disabled(move || moving && draft.with(|f| existing(&f.name).is_some()))
                        .on_change(move |s: &str| draft.update(|f| f.comment = s.to_owned())),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .pl(px(70.))
                .child(state_checkbox(
                    tr("change_lists.set_active"),
                    move || {
                        if draft.with(|f| f.activate) {
                            nsh_core::Checked::True
                        } else {
                            nsh_core::Checked::False
                        }
                    },
                    move || already_active,
                    move |v| draft.update(|f| f.activate = v),
                )),
        )
        .child(footer("modals.ok", invalid_form, save))
}

fn blocks(shell: View, path: String, data: &Snapshot) -> View {
    let mut rows = view().w_full().flex_col().gap_2();
    for block in &data.blocks {
        let item = Item {
            path: path.clone(),
            block: Some(block.id.clone()),
        };
        let id = block.list;
        let owner = data
            .lists
            .iter()
            .find(|l| l.id == id)
            .map(title)
            .unwrap_or_default();
        rows = rows.child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .items_center()
                .child(
                    view()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            text(SharedString::from(format!("{owner} · {}", block.header)))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(|| theme().ring),
                        )
                        .child(
                            text(SharedString::from(block.preview.clone()))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(secondary_button(tr("change_lists.move"), move || {
                    open(Page::Move(item.clone(), id))
                })),
        );
    }
    shell
        .child(
            text(SharedString::from(path))
                .truncate()
                .text_color(|| theme().muted_foreground),
        )
        .child(scroll().w_full().max_h(px(380.)).child(rows))
        .child(
            view()
                .w_full()
                .flex_row()
                .child(view().flex_1())
                .child(secondary_button(tr("modals.cancel"), close)),
        )
}

pub(in crate::plugins::vcs) fn dialog() -> AnyElement {
    let Some(page) = model().with(|m| m.page.clone()) else {
        return view().into_element();
    };
    let data = snapshot();
    let (key, width) = match &page {
        Page::New => ("change_lists.new", 500.),
        Page::Edit(_) => ("change_lists.edit", 500.),
        Page::LoadingMove(_) | Page::Move(..) => ("change_lists.move", 500.),
        Page::Delete(_) => ("change_lists.delete", 500.),
        Page::Blocks(_) => ("change_lists.blocks", 710.),
        Page::Review
            if data
                .review
                .as_ref()
                .is_some_and(|r| matches!(r.action, Action::Shelve)) =>
        {
            ("change_lists.shelve", 820.)
        }
        Page::Review => ("change_lists.commit", 820.),
    };
    let shell = modal_shell(width).child(
        text(tr(key))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().foreground),
    );
    let list_name = |id: u64| {
        data.lists
            .iter()
            .find(|l| l.id == id)
            .map(title)
            .unwrap_or_default()
    };
    let content = match page {
        Page::New => edit(shell, false, false),
        Page::LoadingMove(_) => shell
            .child(text(tr("vcs.busy")))
            .child(secondary_button(tr("modals.cancel"), close)),
        Page::Move(..) => edit(shell, true, false),
        Page::Edit(id) => edit(shell, false, id == data.active),
        Page::Delete(id) => shell
            .child(
                text(SharedString::from(list_name(id)))
                    .truncate()
                    .text_color(|| theme().foreground),
            )
            .child(
                text(tr("change_lists.remove_hint"))
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(footer("modals.delete", busy, move || {
                submit(ListRequest::Delete(id))
            })),
        Page::Blocks(path) => blocks(shell, path, &data),
        Page::Review => {
            let Some(review) = data.review.clone() else {
                return view().into_element();
            };
            let mut line = list_name(review.list);
            if let Action::CommitWithOptions { options, .. } = &review.action {
                let flags = [
                    (options.amend, "--amend"),
                    (options.sign_off, "--signoff"),
                    (options.no_verify, "--no-verify"),
                ];
                for (enabled, flag) in flags {
                    if enabled {
                        line.push_str(&format!(" {flag}"));
                    }
                }
                if !options.author.is_empty() {
                    line.push_str(&format!(" · {}", options.author));
                }
            }
            let warnings = model().with(|m| m.warnings.clone());
            let confirm = if warnings.is_empty() {
                "vcs.confirm"
            } else {
                "vcs.commit_anyway"
            };
            if let Action::Commit { message } | Action::CommitWithOptions { message, .. } =
                &review.action
            {
                line.push_str(&format!(" · {message}"))
            }
            shell
                .child(
                    text(SharedString::from(line))
                        .w_full()
                        .text_color(|| theme().foreground),
                )
                .child((!warnings.is_empty()).then(|| {
                    scroll().w_full().max_h(px(110.)).child(
                        text(warnings.join("\n"))
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive),
                    )
                }))
                .child(
                    view()
                        .w_full()
                        .min_h(px(0.))
                        .h(px(410.))
                        .child(panel::diff(&review.patch)),
                )
                .child(footer(confirm, busy, move || {
                    submit(ListRequest::Apply(review.clone()))
                }))
        }
    };
    modal_backdrop(tr(key), content).into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_testing::Headless;
    use open_deveco_core::change_lists::Assignment;

    #[component]
    fn ListsHarness() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = PathBuf::from("/test/lists");
        crate::projects::local::<store::git::Roots>().set(store::git::Roots {
            selected: root.clone(),
            repos: vec![root.clone()],
            ready: true,
            ..Default::default()
        });
        let path = String::from("page.ets");
        let changes = [false, true]
            .into_iter()
            .map(|staged| VcsChange {
                path: path.clone(),
                status: ChangeKind::Modified,
                staged,
                previous: None,
                message: String::new(),
            })
            .collect();
        crate::projects::local::<Window>().set(Window {
            root: Some(root.clone()),
            provider: Some(Provider::git()),
            generation: catalog().generation,
            operation: Some(Operation::Status),
            changes: Arc::new(changes),
            ..Window::default()
        });
        model().set(Model {
            root: Some(root),
            checked: Some(0),
            data: Arc::new(Snapshot {
                lists: vec![
                    List::default(),
                    List {
                        id: 1,
                        name: "Fix".into(),
                        comment: "note".into(),
                    },
                ],
                files: [(
                    path,
                    Assignment {
                        list: 0,
                        blocks: [("first".into(), 1), ("second".into(), 1)].into(),
                    },
                )]
                .into(),
                ..Snapshot::default()
            }),
            ..Model::default()
        });
        view()
            .size_full()
            .child(
                view()
                    .size_full()
                    .flex_col()
                    .child(text(|| {
                        SharedString::from(format!("Target {:?}", checked()))
                    }))
                    .child(secondary_button("Move page", || move_to("page.ets".into())))
                    .child(sidebar()),
            )
            .child(when(visible, || {
                crate::modals::dismiss_on_escape(close);
                dynamic(dialog)
            }))
    }

    #[test]
    fn narrow_list_commits_retain_history_options_and_shelve() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(218.), px(725.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ListsHarness>())
        })
        .unwrap();
        app.wait_for("id:list-commit")?;
        for id in [
            "id:list-commit",
            "id:list-shelve",
            "id:git.commit.history",
            "id:git.commit.options",
        ] {
            let bounds = app.screen().layout(id)?.unwrap().bounds;
            assert!(
                bounds.origin.x >= px(0.) && bounds.right() <= px(218.),
                "{id}: {bounds:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn switch_submission_and_open_move_or_new_without_writing_the_index() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(850.), px(690.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ListsHarness>())
        })
        .expect("lists");
        app.wait_for("Target Some(0)")?;
        app.wait_for("id:commit-row:list:0/page.ets")?;
        app.wait_for("id:commit-row:list:1/page.ets")?;
        app.press("id:commit-check:list:1")?;
        app.wait_for("Target Some(1)")?;
        app.press("id:list-new")?;
        app.wait_for("New Changelist")?;
        app.type_text("id:list-name", "fix")?;
        app.wait_for("id:list-duplicate")?;
        assert!(!app.screen().enabled("id:list-submit")?);
        app.clear("id:list-name")?;
        app.type_text("id:list-name", "Feature")?;
        assert!(!app.screen().matches("id:list-duplicate")?);
        assert!(app.screen().enabled("id:list-submit")?);
        app.type_text("id:list-comment", "Keep separate")?;
        app.press_key("escape")?;
        app.press("Move page")?;
        app.wait_for("Move to Another Changelist")?;
        app.press("Choose Changelist")?;
        app.press("id:list-choice:1")?;
        assert_eq!(app.screen().input_text("id:list-name")?, Some("Fix"));
        app.press("Cancel")?;
        app.wait_for("Target Some(1)")
    }
}
