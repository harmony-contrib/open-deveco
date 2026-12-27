//! Quick-add action submenu for adding common grouped actions to the main toolbar.
use crate::{
    controls::{icon_menu_check_action_with_shortcut, lucide_icon},
    i18n::tr,
    icons::Lucide,
    store::{self, BottomTab},
};
use nsh_base::theme;
use nsh_core::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum QuickAddId {
    BackForward,
    UpdatePush,
    Commit,
    ShowHistory,
    Rollback,
    SaveAll,
}

pub(super) struct QuickAddSpec {
    pub(super) id: QuickAddId,
    pub(super) group: u8,
    pub(super) order: u8,
    pub(super) test_suffix: &'static str,
    pub(super) icon: Lucide,
    pub(super) label_key: &'static str,
    pub(super) enabled: fn() -> bool,
    pub(super) run: fn(),
}

fn has_repo() -> bool {
    store::git::selected().is_some()
}

fn has_active_file() -> bool {
    store::active_file_index().is_some()
}

fn can_navigate() -> bool {
    store::navigation::can_back() || store::navigation::can_forward()
}

fn run_back_or_forward() {
    if store::navigation::can_back() {
        store::navigation::back();
    } else if store::navigation::can_forward() {
        store::navigation::forward();
    }
}

fn open_git_panel() {
    if !has_repo() {
        return;
    }
    store::select_bottom_stripe_tab(BottomTab::Git);
}

fn save_all_if_active() {
    if !has_active_file() {
        return;
    }
    store::save_active_file();
}

pub(super) const QUICK_ADD_ITEMS: &[QuickAddSpec] = &[
    QuickAddSpec {
        id: QuickAddId::BackForward,
        group: 0,
        order: 0,
        test_suffix: "back_forward",
        icon: Lucide::ArrowLeftRight,
        label_key: "toolbar.quick_add_back_forward",
        enabled: can_navigate,
        run: run_back_or_forward,
    },
    QuickAddSpec {
        id: QuickAddId::UpdatePush,
        group: 1,
        order: 0,
        test_suffix: "update_push",
        icon: Lucide::ArrowUpDown,
        label_key: "toolbar.quick_add_update_push",
        enabled: has_repo,
        run: open_git_panel,
    },
    QuickAddSpec {
        id: QuickAddId::Commit,
        group: 1,
        order: 1,
        test_suffix: "commit",
        icon: Lucide::GitCommitHorizontal,
        label_key: "toolbar.quick_add_commit",
        enabled: has_repo,
        run: open_git_panel,
    },
    QuickAddSpec {
        id: QuickAddId::ShowHistory,
        group: 1,
        order: 2,
        test_suffix: "show_history",
        icon: Lucide::Clock,
        label_key: "toolbar.quick_add_history",
        enabled: has_repo,
        run: open_git_panel,
    },
    QuickAddSpec {
        id: QuickAddId::Rollback,
        group: 1,
        order: 3,
        test_suffix: "rollback",
        icon: Lucide::Undo2,
        label_key: "toolbar.quick_add_rollback",
        enabled: has_repo,
        run: open_git_panel,
    },
    QuickAddSpec {
        id: QuickAddId::SaveAll,
        group: 2,
        order: 0,
        test_suffix: "save_all",
        icon: Lucide::Save,
        label_key: "toolbar.quick_add_save_all",
        enabled: has_active_file,
        run: save_all_if_active,
    },
];

fn spec_for(id: QuickAddId) -> &'static QuickAddSpec {
    QUICK_ADD_ITEMS
        .iter()
        .find(|spec| spec.id == id)
        .expect("all QuickAddId variants exist in QUICK_ADD_ITEMS")
}

#[derive(Clone, Default)]
struct QuickAddState {
    added: Vec<QuickAddId>,
}

fn state() -> Signal<QuickAddState> {
    global::<QuickAddState>()
}

pub(super) fn is_added(id: QuickAddId) -> bool {
    state().with(|s| s.added.contains(&id))
}

pub(super) fn active_ids() -> Vec<QuickAddId> {
    state().with(|s| s.added.clone())
}

#[cfg(test)]
pub(super) fn active_specs() -> Vec<&'static QuickAddSpec> {
    state().with(|s| s.added.iter().copied().map(spec_for).collect())
}

#[cfg(test)]
pub(super) fn add_action(id: QuickAddId) {
    state().update(|s| {
        if !s.added.contains(&id) {
            s.added.push(id);
            s.added.sort_by_key(|item| {
                let spec = spec_for(*item);
                (spec.group, spec.order)
            });
        }
    });
}

pub(super) fn toggle_action(id: QuickAddId) {
    state().update(|s| {
        if let Some(pos) = s.added.iter().position(|item| *item == id) {
            s.added.remove(pos);
        } else {
            s.added.push(id);
            s.added.sort_by_key(|item| {
                let spec = spec_for(*item);
                (spec.group, spec.order)
            });
        }
    });
}

#[cfg(test)]
pub(super) fn reset_for_test() {
    state().set(QuickAddState::default());
}

pub(super) fn submenu_entries(prefix: &'static str) -> Vec<AnyElement> {
    QUICK_ADD_ITEMS
        .iter()
        .map(|spec| {
            let id = spec.id;
            let item_id = format!("{prefix}.{}", spec.test_suffix);
            icon_menu_check_action_with_shortcut(
                move || is_added(id),
                tr(spec.label_key),
                "",
                move || toggle_action(id),
            )
            .test_id(&item_id)
            .into_element()
        })
        .collect()
}

pub(super) fn toolbar_buttons() -> impl IntoElement {
    view().flex_row().items_center().gap_0p5().child(each(
        active_ids,
        |id| *id,
        |item, _| {
            let spec = spec_for(item.get_untracked());
            let btn_id = format!("toolbar.quick.{}", spec.test_suffix);
            nsh_base::button()
                .test_id(&btn_id)
                .focusable(true)
                .accessibility_label(tr(spec.label_key))
                .tooltip(crate::controls::hint_tooltip(tr(spec.label_key)))
                .disabled(move || !(spec.enabled)())
                .disabled_style(|s| s.opacity(0.45))
                .cursor_pointer()
                .w(px(28.))
                .h(px(28.))
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .on_press(spec.run)
                .child(lucide_icon(spec.icon, 15., || {
                    color(theme().sidebar_foreground)
                }))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageOption;

    #[test]
    fn quick_add_actions_deduplicate_and_keep_grouped_order() -> Result<(), String> {
        #[component]
        fn QuickAddHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                reset_for_test();
            });
            view()
                .size_full()
                .flex_col()
                .child(super::super::toolbar::settings_menu())
                .child(toolbar_buttons())
                .child(text(|| {
                    let ids = active_specs()
                        .into_iter()
                        .map(|s| s.test_suffix)
                        .collect::<Vec<_>>()
                        .join(",");
                    format!("added={ids}")
                }))
                .child(
                    nsh_base::button()
                        .test_id("seed-out-of-order")
                        .on_press(|| {
                            add_action(QuickAddId::SaveAll);
                            add_action(QuickAddId::Commit);
                            add_action(QuickAddId::Commit); // duplicate ignored
                            add_action(QuickAddId::BackForward);
                        })
                        .child(text("Seed")),
                )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<QuickAddHarness>(),
        ))
        .unwrap();
        let gone = std::time::Duration::from_secs(2);
        app.wait_for("id:menu.settings")?;
        app.wait_for("text:added=")?;

        // Open gear menu and cancel with Escape -> nothing added.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.add_action")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:toolbar.settings.add_action", gone)?;
        app.wait_for("text:added=")?;

        // Add Save All, Commit, Back/Forward out of order -> grouped order preserved.
        app.press("id:seed-out-of-order")?;
        app.wait_for("text:added=back_forward,commit,save_all")?;

        // Toggle via submenu removes Commit cleanly.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.add_action")?;
        app.press("id:toolbar.settings.add_action")?;
        app.wait_for("id:toolbar.settings.add_action.commit")?;
        app.press("id:toolbar.settings.add_action.commit")?;
        app.wait_for("text:added=back_forward,save_all")?;
        Ok(())
    }
}
