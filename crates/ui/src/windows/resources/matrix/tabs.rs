//! One string table per module and editor group. Its signals must outlive
//! the selected tab's view, but not a project switch or the tab itself.
use super::*;
use crate::{
    controls::hint_tooltip,
    plugins::{EditorTarget, vcs::diff_tabs},
};
use nsh_core::element::create_root;
use open_deveco_core::plugin::PluginService;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Session {
    pub(super) owner: Owner,
    pub(super) state: Signal<MatrixState>,
    pub(super) edit: Signal<Option<EditCell>>,
    pub(super) delete: Signal<Option<PendingDelete>>,
    pub(super) create: Signal<Option<tools::Creation>>,
    pub(super) selected: Signal<strings::Selected>,
    pub(super) name: Signal<strings::NameDraft>,
}

pub(super) fn session() -> Option<Session> {
    use_context::<Session>()
}

pub(super) fn owner() -> Owner {
    session()
        .map(|s| s.owner)
        .unwrap_or_else(crate::plugins::app_owner)
}

pub(super) fn background<T: Send + 'static>(
    task: impl FnOnce(&dyn PluginService) -> Result<T, String> + Send + 'static,
    finish: impl FnOnce(Result<T, String>) + 'static,
) {
    let target = owner();
    crate::plugins::background_task(task, move |res| {
        if target.is_live() {
            target.run(|| finish(res));
        }
    });
}

fn slot<T: Default + 'static>() -> Signal<T> {
    signal_with(T::default(), SignalEquals::Never)
}

#[derive(Clone, Default)]
struct Group {
    pages: Vec<(PathBuf, Session)>,
    active: Option<Owner>,
}

#[derive(Clone, Default)]
struct Tabs([Group; 2]);

fn tabs() -> Signal<Tabs> {
    crate::projects::local()
}

fn create(directory: PathBuf) -> Session {
    crate::plugins::app_owner().run(|| {
        let (root, session) = create_root(|| {
            let session = Session {
                owner: Owner::current(),
                state: slot(),
                edit: slot(),
                delete: slot(),
                create: slot(),
                selected: slot(),
                name: slot(),
            };
            provide_context(session);
            open_mode(Some(directory), "string", true);
            session
        });
        cleanup(move || {
            if root.is_live() {
                root.dispose()
            }
        });
        session
    })
}

pub(crate) fn open(split: bool, directory: PathBuf) {
    let module = strings::module(&directory).to_owned();
    let existing = tabs().with_untracked(|t| {
        t.0[split as usize]
            .pages
            .iter()
            .find(|(p, _)| *p == module)
            .map(|(_, s)| *s)
    });
    let page = existing.unwrap_or_else(|| create(directory));
    if existing.is_none() {
        tabs().update(|t| t.0[split as usize].pages.push((module, page)));
    }
    activate(split, page);
}

fn activate(split: bool, page: Session) {
    store::focus_group(split);
    diff_tabs::source(split);
    crate::editor::compare::source(split);
    tabs().update(|t| t.0[split as usize].active = Some(page.owner));
}

pub(crate) fn source(split: bool) {
    if let Some(state) = crate::projects::try_local::<Tabs>()
        && active(split)
    {
        state.update(|t| t.0[split as usize].active = None);
    }
}

pub(crate) fn active(split: bool) -> bool {
    tabs().with(|t| t.0[split as usize].active.is_some())
}

pub(crate) fn has_tabs(split: bool) -> bool {
    tabs().with(|t| !t.0[split as usize].pages.is_empty())
}

fn selected(split: bool) -> Option<Session> {
    if !has_tabs(split) || diff_tabs::visible(split) || crate::editor::compare::visible(split) {
        return None;
    }
    let active = tabs().with(|t| {
        let group = &t.0[split as usize];
        group
            .pages
            .iter()
            .find(|(_, page)| Some(page.owner) == group.active)
            .map(|(_, s)| *s)
    });
    active.or_else(|| {
        if store::pane_file_index(split).is_some() {
            return None;
        }
        tabs().with(|t| t.0[split as usize].pages.last().map(|(_, s)| *s))
    })
}

pub(crate) fn visible(split: bool) -> bool {
    selected(split).is_some()
}

pub(in crate::windows::resources) fn dialog() -> bool {
    [false, true].into_iter().any(|split| {
        selected(split).is_some_and(|page| {
            page.create.with(Option::is_some) || page.delete.with(Option::is_some)
        })
    })
}

fn retire(page: Session) {
    page.owner.run(reset_workspace);
    // The old view may still read its bindings during this render.
    crate::projects::after_render(move || {
        if page.owner.is_live() {
            page.owner.dispose()
        }
    });
}

pub(crate) fn close_group(split: bool) {
    if !has_tabs(split) {
        return;
    }
    let mut old = Group::default();
    tabs().update(|t| old = std::mem::take(&mut t.0[split as usize]));
    for (_, page) in old.pages {
        retire(page);
    }
}

pub(in crate::windows::resources) fn reset() {
    close_group(false);
    close_group(true);
}

fn has_draft(page: Session) -> bool {
    page.edit.with_untracked(Option::is_some)
        || page.create.with_untracked(Option::is_some)
        || page.delete.with_untracked(Option::is_some)
}

pub(crate) fn close_clean(split: bool) {
    let pages = tabs().with_untracked(|t| t.0[split as usize].pages.clone());
    for (_, page) in pages {
        if !has_draft(page) {
            close(split, page);
        }
    }
}

fn close(split: bool, page: Session) {
    // A draft has an explicit Save/Cancel pair. Bring it into view rather
    // than silently dropping the value, including on a background tab.
    if has_draft(page) {
        activate(split, page);
        return;
    }
    let shown = selected(split) == Some(page);
    tabs().update(|t| {
        let group = &mut t.0[split as usize];
        group.pages.retain(|(_, p)| *p != page);
        if group.active == Some(page.owner) {
            group.active = None;
        }
    });
    retire(page);
    if shown && split == store::split_focused() {
        crate::projects::after_render(|| EditorTarget::active().focus_source());
    }
}

pub(crate) fn close_active(split: bool) -> bool {
    let Some(page) = selected(split) else {
        return false;
    };
    close(split, page);
    true
}

fn label(module: &std::path::Path) -> String {
    let name = module.file_name().unwrap_or_default().to_string_lossy();
    format!("{}({name})", nsh_core::t!("string_editor.title"))
}

fn tab(split: bool, module: PathBuf, page: Session) -> impl IntoElement {
    let current = computed(move || selected(split) == Some(page));
    let anchor = element_ref();
    effect(move || {
        if current.get() {
            anchor.reveal(Default::default())
        }
    });
    let title = label(&module);
    let id = if split {
        "split-string-editor.tab"
    } else {
        "string-editor.tab"
    };
    view()
        .element_ref(&anchor)
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .h(move || px(crate::theme::display::editor_tab_height()))
        .pr_1()
        .border_b(px(2.))
        .border_color(move || {
            if current.get() {
                theme().ring
            } else {
                theme().sidebar
            }
        })
        .bg(move || {
            if current.get() {
                theme().background
            } else {
                theme().sidebar
            }
        })
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .on_mouse_up(move |e: &nsh_core::MouseEvent| {
            if e.button == Some(nsh_core::MouseButton::Middle) {
                close(split, page)
            }
        })
        .child(
            view()
                .test_id(id)
                .role(AccessibilityRole::Tab)
                .accessible(true)
                .label(title.clone())
                .accessibility_state(move || AccessibilityState {
                    selected: current.get(),
                    ..Default::default()
                })
                .tooltip(hint_tooltip(SharedString::from(
                    module.display().to_string(),
                )))
                .focusable(true)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .h_full()
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .on_press(move |_: &PressEvent| activate(split, page))
                .child(crate::controls::reactive_lucide_icon(
                    Lucide::Languages,
                    crate::theme::display::editor_tab_icon_size,
                    || color(theme().ring),
                ))
                .child(
                    text(title).truncate().max_w(px(255.)).text_size(move || {
                        px(crate::theme::display::editor_tab_overlay_label_size())
                    }),
                ),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("tab_menu.close"),
                || false,
                move || close(split, page),
            )
            .test_id(&format!("{id}.close")),
        )
}

pub(crate) fn strip(split: bool) -> impl IntoElement {
    let pages = computed(move || tabs().with(|t| t.0[split as usize].pages.clone()));
    dynamic(move || {
        view().flex_row().items_center().flex_shrink_0().children(
            pages
                .get()
                .into_iter()
                .map(move |(module, page)| tab(split, module, page)),
        )
    })
}

pub(crate) fn pane(split: bool) -> impl IntoElement {
    let shown = computed(move || selected(split));
    dynamic(move || {
        shown.get().map(move |page| {
            provide_context(page);
            let table = element_ref();
            let focus = signal(false);
            table.on_focus_in(move || {
                store::focus_group(split);
                focus.set(true)
            });
            table.on_focus_out(move || focus.set(false));
            effect(move || {
                if focus.get() && page.edit.with(Option::is_some) {
                    on_key_with(
                        "escape",
                        KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            for_focus: true,
                            ..Default::default()
                        },
                        move |_| {
                            if !page.state.with_untracked(|s| s.busy) {
                                page.owner.run(super::cancel_edit);
                                crate::projects::after_render(move || table.focus());
                            }
                        },
                    );
                }
            });
            if !page.edit.with_untracked(Option::is_some) {
                crate::projects::after_render(move || table.focus());
            }
            view()
                .test_id("string-editor.page")
                .element_ref(&table)
                .focusable(true)
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .min_w(px(0.))
                .flex_col()
                .child(content())
        })
    })
}
