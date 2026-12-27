//! Customize Main Toolbar state, persistence, and editor dialog.
use crate::{
    controls::{icon_button, lucide_icon, primary_button, secondary_button},
    i18n::tr,
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) struct ToolbarCatalogItem {
    pub(super) id: &'static str,
    pub(super) icon: Lucide,
    pub(super) label_key: &'static str,
    pub(super) run: fn(),
}

pub(super) const DEFAULT_TOOLBAR_IDS: &[&str] = &["signing.structure", "workbench.everywhere"];

pub(super) const CATALOG: &[ToolbarCatalogItem] = &[
    ToolbarCatalogItem {
        id: "signing.structure",
        icon: Lucide::FolderCog,
        label_key: "signing.structure",
        run: crate::windows::signing::open_structure,
    },
    ToolbarCatalogItem {
        id: "workbench.everywhere",
        icon: Lucide::Search,
        label_key: "workbench.everywhere",
        run: crate::plugins::open_everywhere,
    },
    ToolbarCatalogItem {
        id: "navigation.back",
        icon: Lucide::ArrowLeft,
        label_key: "navigation.back",
        run: store::navigation::back,
    },
    ToolbarCatalogItem {
        id: "navigation.forward",
        icon: Lucide::ArrowRight,
        label_key: "navigation.forward",
        run: store::navigation::forward,
    },
    ToolbarCatalogItem {
        id: "vcs.commit",
        icon: Lucide::GitCommitHorizontal,
        label_key: "vcs.commit",
        run: || store::select_bottom_stripe_tab(store::BottomTab::Git),
    },
    ToolbarCatalogItem {
        id: "menu.save",
        icon: Lucide::Save,
        label_key: "menu.save",
        run: store::save_active_file,
    },
];

pub(super) fn lookup(id: &str) -> Option<&'static ToolbarCatalogItem> {
    CATALOG.iter().find(|item| item.id == id)
}

fn default_ids() -> Vec<String> {
    DEFAULT_TOOLBAR_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect()
}

fn sanitize(ids: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        if lookup(&id).is_some() && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

fn config_path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        #[cfg(target_os = "windows")]
        let base = std::env::var_os("APPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let base = std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
        });
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        base.map(|dir| dir.join("open-deveco").join("toolbar.json"))
    }
}

fn load_saved() -> Vec<String> {
    if let Some(path) = config_path()
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(parsed) = serde_json::from_str::<Vec<String>>(&text)
    {
        return sanitize(parsed);
    }
    default_ids()
}

fn write_saved(items: &[String]) {
    if let Some(path) = config_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(items) {
            let _ = std::fs::write(path, json);
        }
    }
}

#[derive(Clone, Debug)]
struct ToolbarCustomizeState {
    saved: Vec<String>,
    draft: Vec<String>,
    open: bool,
}

impl Default for ToolbarCustomizeState {
    fn default() -> Self {
        let saved = load_saved();
        Self {
            draft: saved.clone(),
            saved,
            open: false,
        }
    }
}

fn state() -> Signal<ToolbarCustomizeState> {
    global::<ToolbarCustomizeState>()
}

pub(super) fn active_items() -> Vec<&'static ToolbarCatalogItem> {
    state().with(|s| {
        s.saved
            .iter()
            .filter_map(|id| lookup(id))
            .collect::<Vec<_>>()
    })
}

pub(super) fn open_dialog() {
    state().update(|s| {
        s.draft = s.saved.clone();
        s.open = true;
    });
}

pub(super) fn cancel_dialog() {
    state().update(|s| {
        s.draft = s.saved.clone();
        s.open = false;
    });
}

pub(super) fn save_dialog() {
    state().update(|s| {
        let cleaned = sanitize(s.draft.clone());
        s.saved = cleaned.clone();
        s.draft = cleaned.clone();
        s.open = false;
        write_saved(&cleaned);
    });
}

fn reset_draft() {
    state().update(|s| {
        s.draft = DEFAULT_TOOLBAR_IDS
            .iter()
            .map(|id| (*id).to_owned())
            .collect();
    });
}

fn move_draft(index: usize, delta: isize) {
    state().update(|s| {
        let target = index as isize + delta;
        if target >= 0 && (target as usize) < s.draft.len() {
            s.draft.swap(index, target as usize);
        }
    });
}

fn remove_draft(index: usize) {
    state().update(|s| {
        if index < s.draft.len() {
            s.draft.remove(index);
        }
    });
}

fn add_draft(id: &'static str) {
    state().update(|s| {
        if lookup(id).is_some() && !s.draft.iter().any(|existing| existing == id) {
            s.draft.push(id.to_owned());
        }
    });
}

#[cfg(test)]
pub(super) fn save_to_json(items: &[String]) -> String {
    serde_json::to_string(&sanitize(items.to_vec())).unwrap()
}

#[cfg(test)]
pub(super) fn load_from_json(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json)
        .map(sanitize)
        .unwrap_or_else(|_| default_ids())
}

#[cfg(test)]
pub(super) fn saved_ids() -> Vec<String> {
    state().with(|s| s.saved.clone())
}

#[cfg(test)]
pub(super) fn reset_saved_for_test() {
    let defaults: Vec<String> = DEFAULT_TOOLBAR_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    state().set(ToolbarCustomizeState {
        saved: defaults.clone(),
        draft: defaults,
        open: false,
    });
}

pub(super) fn dialog() -> impl IntoElement {
    when(
        || state().with(|s| s.open),
        || {
            view()
                .test_id("toolbar.customize.modal")
                .absolute()
                .inset_0()
                .z_index(80)
                .items_center()
                .justify_center()
                .bg(|| color(theme().background).opacity(0.65))
                .on_key_down(|ev: &KeyEvent| {
                    if ev.key.eq_ignore_ascii_case("escape") {
                        cancel_dialog();
                    }
                })
                .child(
                    view()
                        .w(px(460.))
                        .max_w(relative(0.92))
                        .p_4()
                        .gap_3()
                        .flex_col()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().popover)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(tr("toolbar.customize_title"))
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex_1(),
                                )
                                .child(
                                    secondary_button(tr("toolbar.customize_reset"), reset_draft)
                                        .test_id("toolbar.customize.reset"),
                                ),
                        )
                        // Live preview strip.
                        .child(
                            view()
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(tr("toolbar.customize_preview"))
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    view()
                                        .test_id("toolbar.customize.preview")
                                        .w_full()
                                        .min_h(px(34.))
                                        .px_2()
                                        .py_1()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(|| theme().border)
                                        .bg(|| theme().background)
                                        .child(each(
                                            || state().with(|s| s.draft.clone()),
                                            |id| id.clone(),
                                            |item, _| {
                                                let id = item.get_untracked();
                                                let spec = lookup(&id);
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(3.))
                                                    .bg(|| theme().accent)
                                                    .child(when(
                                                        move || spec.is_some(),
                                                        move || {
                                                            lucide_icon(
                                                                spec.unwrap().icon,
                                                                12.,
                                                                || color(theme().foreground),
                                                            )
                                                        },
                                                    ))
                                                    .child(
                                                        text(move || {
                                                            spec.map(|s| tr(s.label_key)())
                                                                .unwrap_or_default()
                                                        })
                                                        .text_size(px(11.5)),
                                                    )
                                            },
                                        )),
                                ),
                        )
                        // Ordered list with reorder and remove controls.
                        .child(
                            view()
                                .test_id("toolbar.customize.list")
                                .flex_col()
                                .gap_1()
                                .child(each(
                                    || {
                                        state().with(|s| {
                                            s.draft.iter().cloned().enumerate().collect::<Vec<_>>()
                                        })
                                    },
                                    |(_, id)| id.clone(),
                                    |entry, _| {
                                        let (idx, id) = entry.get_untracked();
                                        let spec = lookup(&id);
                                        let len = state().with_untracked(|s| s.draft.len());
                                        let up_id = format!("toolbar.customize.up.{id}");
                                        let down_id = format!("toolbar.customize.down.{id}");
                                        let remove_id = format!("toolbar.customize.remove.{id}");
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_1()
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(|| theme().border)
                                            .child(
                                                text(move || {
                                                    spec.map(|s| tr(s.label_key)())
                                                        .unwrap_or_default()
                                                })
                                                .text_size(px(12.5))
                                                .flex_1(),
                                            )
                                            .child(
                                                icon_button(
                                                    Lucide::ArrowUp,
                                                    tr("toolbar.customize_move_up"),
                                                    || false,
                                                    move || move_draft(idx, -1),
                                                )
                                                .disabled(move || idx == 0)
                                                .test_id(&up_id),
                                            )
                                            .child(
                                                icon_button(
                                                    Lucide::ArrowDown,
                                                    tr("toolbar.customize_move_down"),
                                                    || false,
                                                    move || move_draft(idx, 1),
                                                )
                                                .disabled(move || idx + 1 >= len)
                                                .test_id(&down_id),
                                            )
                                            .child(
                                                icon_button(
                                                    Lucide::Trash,
                                                    tr("toolbar.customize_remove"),
                                                    || false,
                                                    move || remove_draft(idx),
                                                )
                                                .test_id(&remove_id),
                                            )
                                    },
                                )),
                        )
                        // Available actions to add (deduplicated).
                        .child(
                            view()
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(tr("toolbar.customize_add"))
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(view().flex_row().flex_wrap().gap_1().children(
                                    CATALOG.iter().map(|spec| {
                                        let id = spec.id;
                                        let add_id = format!("toolbar.customize.add.{id}");
                                        when(
                                            move || {
                                                state().with(|s| {
                                                    !s.draft.iter().any(|existing| existing == id)
                                                })
                                            },
                                            move || {
                                                secondary_button(tr(spec.label_key), move || {
                                                    add_draft(id)
                                                })
                                                .test_id(&add_id)
                                            },
                                        )
                                    }),
                                )),
                        )
                        // Footer buttons.
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .gap_2()
                                .child(
                                    secondary_button(tr("toolbar.customize_cancel"), cancel_dialog)
                                        .test_id("toolbar.customize.cancel"),
                                )
                                .child(
                                    primary_button(tr("toolbar.customize_save"), save_dialog)
                                        .test_id("toolbar.customize.save"),
                                ),
                        ),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageOption;

    #[test]
    fn customize_main_toolbar_reorders_cancels_resets_and_persists() -> Result<(), String> {
        #[component]
        fn CustomizeHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                reset_saved_for_test();
            });
            view()
                .size_full()
                .flex_col()
                .child(text(|| format!("saved={}", saved_ids().join(","))))
                .child(
                    nsh_base::button()
                        .test_id("open-customize")
                        .on_press(open_dialog)
                        .child(text("Open Customize")),
                )
                .child(dialog())
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<CustomizeHarness>(),
        ))
        .unwrap();
        let gone = std::time::Duration::from_secs(2);
        app.wait_for("text:saved=signing.structure,workbench.everywhere")?;

        // Open, add navigation.back, then Cancel -> saved layout unchanged.
        app.press("id:open-customize")?;
        app.wait_for("id:toolbar.customize.modal")?;
        app.press("id:toolbar.customize.add.navigation.back")?;
        app.press("id:toolbar.customize.cancel")?;
        app.wait_for_gone("id:toolbar.customize.modal", gone)?;
        app.wait_for("text:saved=signing.structure,workbench.everywhere")?;

        // Open, add navigation.back, reorder, and Save -> saved layout updated.
        app.press("id:open-customize")?;
        app.wait_for("id:toolbar.customize.modal")?;
        app.press("id:toolbar.customize.add.navigation.back")?;
        app.press("id:toolbar.customize.up.navigation.back")?;
        app.press("id:toolbar.customize.save")?;
        app.wait_for_gone("id:toolbar.customize.modal", gone)?;
        app.wait_for("text:saved=signing.structure,navigation.back,workbench.everywhere")?;

        // Verify JSON persistence round-trip deduplicates and preserves order.
        let json = save_to_json(&[
            "signing.structure".into(),
            "navigation.back".into(),
            "navigation.back".into(),
            "workbench.everywhere".into(),
        ]);
        assert_eq!(
            load_from_json(&json),
            vec![
                "signing.structure".to_owned(),
                "navigation.back".to_owned(),
                "workbench.everywhere".to_owned(),
            ]
        );

        // Reset to defaults and Save -> restores default sequence.
        app.press("id:open-customize")?;
        app.wait_for("id:toolbar.customize.modal")?;
        app.press("id:toolbar.customize.reset")?;
        app.press("id:toolbar.customize.save")?;
        app.wait_for_gone("id:toolbar.customize.modal", gone)?;
        app.wait_for("text:saved=signing.structure,workbench.everywhere")?;
        Ok(())
    }
}
