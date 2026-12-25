//! The docked ObfuscationHelper edits one release rule file at a time.
use super::*;
use crate::controls::rows::Rows;
use open_deveco_core::Obfuscation;

const PROPERTY: &str = "-enable-property-obfuscation";
const STRING_PROPERTY: &str = "-enable-string-property-obfuscation";
const FLAGS: [(&str, &str); 7] = [
    ("release.property", PROPERTY),
    ("release.string_access", STRING_PROPERTY),
    ("release.bytecode", "-enable-bytecode-obfuscation"),
    ("release.top", "-enable-toplevel-obfuscation"),
    ("release.filename", "-enable-filename-obfuscation"),
    ("release.export", "-enable-export-obfuscation"),
    ("release.compact", "-compact"),
];

#[derive(Default, Clone)]
struct Rules {
    root: PathBuf,
    saved: Obfuscation,
    draft: Obfuscation,
    history: Vec<Obfuscation>,
    message: String,
    failed: bool,
}

fn editor() -> Signal<Rules> {
    crate::projects::local::<Rules>()
}
pub(super) fn dirty() -> bool {
    editor().with(|s| s.draft != s.saved)
}
fn flag(line: &str) -> &str {
    line.split('#').next().unwrap_or("").trim()
}
fn has(text: &str, option: &str) -> bool {
    text.lines().any(|l| flag(l) == option)
}
fn set(text: &mut String, option: &str, on: bool) {
    if on == has(text, option) {
        return;
    }
    if on {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !text.is_empty() && !text.ends_with('\n') {
            text.push_str(newline)
        }
        text.push_str(option);
        text.push_str(newline)
    } else {
        *text = text
            .split_inclusive('\n')
            .map(|line| {
                if flag(line) == option {
                    line.find('#').map_or("", |n| &line[n..])
                } else {
                    line
                }
            })
            .collect()
    }
}
fn fail(msg: String) {
    editor().update(|s| {
        s.message = msg;
        s.failed = true
    })
}
pub(super) fn selected_mode() -> String {
    let mode = editor().with(|s| s.draft.build_mode.clone());
    if release::modes().contains(&mode) {
        mode
    } else {
        release::initial_mode()
    }
}

pub(super) fn open_mode(mode: String) {
    crate::plugins::app_owner().run(move || {
        let module = editor().with_untracked(|s| s.draft.module.clone());
        reveal();
        if let Some(name) = modules()
            .into_iter()
            .find(|name| name == &module)
            .or_else(|| modules().into_iter().next())
        {
            select_mode(name, 0, &mode);
        }
    })
}

fn select(module: String, index: usize) {
    select_mode(module, index, &selected_mode())
}

fn select_mode(module: String, index: usize, mode: &str) {
    if dirty() {
        fail(nsh_core::t!("release.pending"));
        return;
    }
    let root = store::current_project_root();
    if module.is_empty() {
        editor().update(|s| {
            s.root = root;
            s.saved.build_mode = mode.to_owned();
            s.draft.build_mode = mode.to_owned();
        });
        return;
    }
    match app_services()
        .project
        .obfuscation_for_mode(&root, &module, index, mode)
    {
        Ok(draft) => editor().update(|s| {
            s.root = root;
            s.saved = draft.clone();
            s.draft = draft;
            s.message.clear();
            s.failed = false;
        }),
        Err(e) => fail(e.to_string()),
    }
}
fn reset() {
    let (name, index) = editor().with_untracked(|s| (s.saved.module.clone(), s.saved.selected));
    editor().update(|s| s.draft = s.saved.clone());
    select(name, index)
}
pub(super) fn reload_after_write(root: &std::path::Path, mode: &str) {
    if root != store::current_project_root() || dirty() {
        return;
    }
    let (module, index) = editor().with_untracked(|s| (s.saved.module.clone(), s.saved.selected));
    if module.is_empty() {
        return;
    }
    let root = store::current_project_root();
    if let Ok(draft) = app_services()
        .project
        .obfuscation_for_mode(&root, &module, index, mode)
    {
        editor().update(|s| {
            s.root = root;
            s.saved = draft.clone();
            s.draft = draft;
            s.message.clear();
            s.failed = false;
        });
    }
}
fn selected_file(draft: &Obfuscation) -> Option<&str> {
    draft
        .files
        .iter()
        .chain(&draft.consumer_files)
        .nth(draft.selected)
        .map(String::as_str)
        .filter(|file| !file.trim().is_empty())
}
fn target_files(module: &open_deveco_core::ModuleInfo, selected: &str) -> [PathBuf; 2] {
    [
        module.root.join("build-profile.json5"),
        module.root.join(selected),
    ]
}

fn matching_dirty_targets_from(targets: &[PathBuf], dirty_candidates: &[PathBuf]) -> Vec<PathBuf> {
    let normalized: Vec<PathBuf> = targets
        .iter()
        .map(|path| open_deveco_core::path::normalize_workspace_path(path))
        .collect();
    let mut matches = Vec::new();
    for candidate in dirty_candidates {
        let norm = open_deveco_core::path::normalize_workspace_path(candidate);
        if normalized.iter().any(|target| target == &norm) {
            matches.push(candidate.clone());
        }
    }
    matches.sort();
    matches.dedup();
    matches
}

fn collect_written_targets(targets: &[PathBuf], candidates: &[PathBuf]) -> Vec<PathBuf> {
    let normalized: Vec<PathBuf> = targets
        .iter()
        .map(|path| open_deveco_core::path::normalize_workspace_path(path))
        .collect();
    let mut out = targets.to_vec();
    for norm in &normalized {
        if !out.contains(norm) {
            out.push(norm.clone());
        }
    }
    for candidate in candidates {
        let norm = open_deveco_core::path::normalize_workspace_path(candidate);
        if normalized.iter().any(|target| target == &norm) && !out.contains(candidate) {
            out.push(candidate.clone());
        }
    }
    out
}

fn format_dirty_targets(paths: &[PathBuf], root: &std::path::Path) -> String {
    let norm_root = open_deveco_core::path::normalize_workspace_path(root);
    paths
        .iter()
        .map(|path| {
            let norm = open_deveco_core::path::normalize_workspace_path(path);
            let rel = norm
                .strip_prefix(&norm_root)
                .ok()
                .or_else(|| path.strip_prefix(root).ok());
            rel.map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| {
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string())
                })
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn apply() {
    let (root, draft) = editor().with_untracked(|s| (s.root.clone(), s.draft.clone()));
    if root != store::current_project_root() || store::build_busy() {
        return;
    }
    let Some(module) = store::release_modules()
        .into_iter()
        .find(|m| m.name == draft.module)
    else {
        return;
    };
    let Some(selected) = selected_file(&draft) else {
        return fail(nsh_core::t!("release.choose_rules"));
    };
    let files = target_files(&module, selected);
    let dirty_candidates: Vec<PathBuf> = store::search_candidates()
        .into_iter()
        .filter(|path| store::has_dirty_path(|p| p == path))
        .collect();
    let dirty = matching_dirty_targets_from(&files, &dirty_candidates);
    if !dirty.is_empty() {
        let names = format_dirty_targets(&dirty, &root);
        fail(nsh_core::t!("release.dirty_targets", files = names));
        return;
    }
    match app_services().project.save_obfuscation(&root, &draft) {
        Err(e) => fail(e.to_string()),
        Ok(saved) => {
            editor().update(|s| {
                s.history.insert(0, s.saved.clone());
                s.history.truncate(12);
                s.saved = saved.clone();
                s.draft = saved;
                s.message = nsh_core::t!("release.saved");
                s.failed = false;
            });
            let written = collect_written_targets(&files, &store::search_candidates());
            store::files_written(&written)
        }
    }
}

#[derive(Default, Clone, Copy)]
struct RulesFocus(bool);

pub(crate) fn open_rules() {
    crate::plugins::app_owner().run(reveal)
}
fn reveal() {
    if is_open() {
        close()
    }
    let tab = store::RightPanelTab::Obfuscation;
    if !tab.visible() {
        store::select_right_stripe_tab(tab)
    }
    crate::projects::local::<RulesFocus>().set(RulesFocus(true));
}
fn hide_panel() {
    let tab = store::RightPanelTab::Obfuscation;
    if tab.visible() {
        store::select_right_stripe_tab(tab);
        if let Some((_, editor)) = crate::editor::editing::target().api() {
            editor.focus();
        }
    }
}

fn all() -> bool {
    editor().with(|s| FLAGS.iter().all(|(_, f)| has(&s.draft.rules, f)))
}
fn no_module() -> bool {
    editor().with(|s| s.draft.module.is_empty())
}
fn scenario(rows: Rows, index: usize, expanded: Signal<bool>) -> View {
    let (key, flag) = FLAGS[index];
    let property = flag == PROPERTY;
    let child = flag == STRING_PROPERTY;
    let checked = move || editor().with(|s| has(&s.draft.rules, flag));
    let toggle = move || expanded.update(|v| *v = !*v);
    let mut line = row().gap_1();
    if property {
        line = line.child(
            button()
                .test_id("rules.property.expand")
                .accessibility_label(crate::controls::disclosure_label(tr(key)))
                .expanded(move || Some(expanded.get()))
                .w(px(18.))
                .h(px(24.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(1.5)).outline_color(|| theme().ring))
                .on_press(toggle)
                .child(lucide_icon(
                    move || {
                        if expanded.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    13.,
                    || color(theme().muted_foreground),
                )),
        );
    } else {
        line = line.pl(px(if child { 36. } else { 22. }));
    }
    if child {
        line = line.child(
            view()
                .tooltip(crate::controls::hint_tooltip(tr("release.string_help")))
                .child(lucide_icon(Lucide::CircleQuestionMark, 14., || {
                    color(theme().muted_foreground)
                })),
        );
    }
    line.child(
        rows.node(
            move || index,
            usize::from(child),
            element_ref(),
            move || property.then(|| expanded.get()),
            toggle,
        )
        .test_id(key)
        .accessibility_label(tr(key))
        .h(px(24.))
        .flex_row()
        .items_center()
        .flex_1()
        .min_w(px(0.))
        .gap_1p5()
        .cursor_pointer()
        .style_when(no_module, |s| s.opacity(0.55))
        .hover(|s| s.bg(|| theme().accent))
        .focus(|s| s.bg(|| theme().accent))
        .selected(checked)
        .tooltip(crate::controls::hint_tooltip(flag))
        .on_press(move || {
            if no_module() {
                return;
            }
            let on = !checked();
            editor().update(|s| {
                if child && on {
                    set(&mut s.draft.rules, PROPERTY, true);
                }
                set(&mut s.draft.rules, flag, on);
                if property && !on {
                    set(&mut s.draft.rules, STRING_PROPERTY, false);
                }
            })
        })
        .child(lucide_icon(
            move || {
                if checked() {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                }
            },
            15.,
            move || {
                color(if checked() {
                    theme().ring
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(
            text(tr(key))
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        ),
    )
}

fn scenarios() -> View {
    let rows = Rows::new();
    let expanded = signal(true);
    let mut content = view()
        .w_full()
        .flex_col()
        .gap_0p5()
        .child(check("release.all", all, || {
            if no_module() {
                return;
            }
            let on = !all();
            editor().update(|s| {
                for (_, f) in FLAGS {
                    set(&mut s.draft.rules, f, on)
                }
            })
        }));
    for (i, (_, flag)) in FLAGS.into_iter().enumerate() {
        content = if flag == STRING_PROPERTY {
            content.child(when(
                move || expanded.get(),
                move || scenario(rows, i, expanded),
            ))
        } else {
            content.child(scenario(rows, i, expanded))
        };
    }
    view()
        .w_full()
        .h(px(220.))
        .p_1()
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border)
        .child(scroll().size_full().child(content))
}

fn modules() -> Vec<String> {
    store::release_modules()
        .into_iter()
        .map(|m| m.name)
        .collect()
}
fn history(s: &Rules) -> impl Iterator<Item = &Obfuscation> {
    s.history.iter().filter(|v| {
        v.module == s.draft.module
            && v.build_mode == s.draft.build_mode
            && v.files == s.draft.files
            && v.consumer_files == s.draft.consumer_files
            && v.selected == s.draft.selected
    })
}
fn history_label(v: &Obfuscation) -> String {
    format!(
        "{} · {}",
        v.module,
        v.revision.chars().take(8).collect::<String>()
    )
}

fn rule_names(draft: &Obfuscation) -> Vec<String> {
    draft
        .files
        .iter()
        .cloned()
        .chain(
            draft
                .consumer_files
                .iter()
                .map(|path| format!("{} · {path}", nsh_core::t!("release.consumer"))),
        )
        .collect()
}

pub(crate) fn rules_panel() -> impl IntoElement {
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    effect(|| {
        let root = store::current_project_root();
        if editor().with_untracked(|s| s.root != root) {
            editor().set(Rules {
                root,
                ..Default::default()
            });
        }
    });
    effect(move || {
        if focused.get() && !crate::modals::is_open() {
            crate::modals::dismiss_on_escape(hide_panel);
        }
    });
    let request = crate::projects::local::<RulesFocus>();
    effect(move || {
        if request.get().0 {
            request.set(RulesFocus(false));
            nsh_core::element::after_render(move || panel.focus());
        }
    });
    let content = view()
        .p_3()
        .w_full()
        .flex_col()
        .gap_2()
        .child(form_row(
            "release.modules",
            74.,
            values(
                "release.modules",
                modules,
                || {
                    if no_module() {
                        nsh_core::t!("release.choose")
                    } else {
                        editor().with(|s| s.draft.module.clone())
                    }
                },
                |m| select(m, 0),
            ),
        ))
        .child(when(
            || modules().is_empty(),
            || {
                text(tr("release.no_modules"))
                    .test_id("release.no_modules")
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(form_row(
            "release.mode",
            74.,
            values("release.mode", release::modes, selected_mode, |mode| {
                select_mode(
                    editor().with_untracked(|s| s.draft.module.clone()),
                    0,
                    &mode,
                )
            }),
        ))
        .child(form_row(
            "release.history",
            74.,
            values(
                "release.history",
                || editor().with(|s| history(s).map(history_label).collect()),
                || nsh_core::t!("release.choose"),
                |v| {
                    editor().update(|s| {
                        let old = history(s).find(|h| history_label(h) == v).cloned();
                        if let Some(item) = old {
                            s.draft.rules = item.rules;
                            s.draft.enabled = item.enabled;
                        }
                    })
                },
            ),
        ))
        .child(check(
            "release.enabled",
            || editor().with(|s| s.draft.enabled),
            || {
                if !no_module() {
                    editor().update(|s| s.draft.enabled = !s.draft.enabled)
                }
            },
        ))
        .child(
            row()
                .w_full()
                .items_center()
                .child(label("release.scenarios"))
                .child(view().flex_1())
                .child(
                    secondary_button(tr("whitescan.scan"), super::whitescan::open)
                        .disabled(no_module)
                        .test_id("release.whitescan"),
                ),
        )
        .child(scenarios())
        .child(values(
            "release.rules",
            || editor().with(|s| rule_names(&s.draft)),
            || {
                editor().with(|s| {
                    rule_names(&s.draft)
                        .get(s.draft.selected)
                        .cloned()
                        .unwrap_or_else(|| nsh_core::t!("release.choose"))
                })
            },
            |name| {
                let draft = editor().with_untracked(|s| s.draft.clone());
                if let Some(i) = rule_names(&draft).iter().position(|f| *f == name) {
                    select(draft.module, i)
                }
            },
        ))
        .child(
            crate::controls::text_field()
                .test_id("release.editor")
                .multiline(true)
                .readonly(no_module)
                .style_when(no_module, |s| s.opacity(0.6))
                .max_length(4 * 1024 * 1024)
                .w_full()
                .h(px(154.))
                .placeholder(tr_string("release.hint"))
                .value(|| editor().with(|s| s.draft.rules.clone()))
                .on_change(|v: &str| editor().update(|s| s.draft.rules = v.into())),
        )
        .child(
            text(tr("release.hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    view()
        .test_id("rules-panel")
        .element_ref(&panel)
        .focusable(true)
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(content))
        .child(
            text(|| {
                editor().with(|s| {
                    SharedString::from(if !s.failed && s.draft != s.saved {
                        String::new()
                    } else {
                        s.message.clone()
                    })
                })
            })
            .test_id("release.message")
            .px_3()
            .text_size(px(12.))
            .whitespace_normal()
            .text_color(|| {
                if editor().with(|s| s.failed) {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            }),
        )
        .child(
            row()
                .w_full()
                .p_2()
                .flex_shrink_0()
                .border_t_1()
                .border_color(|| theme().border)
                .child(link("release.title", || {
                    if dirty() {
                        fail(nsh_core::t!("release.pending"))
                    } else {
                        super::open_release()
                    }
                }))
                .child(view().flex_1())
                .child(
                    secondary_button(tr("release.reset"), reset)
                        .test_id("release.reset")
                        .tooltip(crate::controls::hint_tooltip(tr("release.reset")))
                        .disabled(|| no_module() || store::build_busy()),
                )
                .child(
                    primary_button(tr("release.apply"), apply)
                        .test_id("release.apply")
                        .tooltip(crate::controls::hint_tooltip(|| {
                            if store::build_busy() {
                                SharedString::from(nsh_core::t!("release.save_first"))
                            } else if editor().with(|s| selected_file(&s.draft).is_none()) {
                                SharedString::from(nsh_core::t!("release.choose_rules"))
                            } else {
                                SharedString::from(nsh_core::t!("release.apply"))
                            }
                        }))
                        .disabled(|| {
                            !dirty()
                                || store::build_busy()
                                || editor().with(|s| selected_file(&s.draft).is_none())
                        }),
                ),
        )
        .child(when(super::whitescan::is_open, super::whitescan::modal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[component]
    fn EmptyRules() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view().size_full().flex_col().child(rules_panel())
    }

    #[test]
    fn scenarios_expand_before_selection_but_cannot_create_an_unowned_draft() -> Result<(), String>
    {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EmptyRules>());
        cfg.viewport = nsh_engine::Size::new(px(550.), px(850.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("No module in this project supports ArkGuard obfuscation rules.")?;
        app.wait_for("id:release.property")?;
        for id in ["id:release.property", "id:release.string_access"] {
            app.press(id)?;
            assert!(!app.screen().accessibility(Some(id))?.unwrap().selected);
        }
        app.press("id:rules.property.expand")?;
        app.wait_for_gone(
            "id:release.string_access",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:rules.property.expand")?;
        app.wait_for("id:release.string_access")
    }

    #[component]
    fn WorkspaceRulesHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::update_active_content("unsaved".into());
        let draft = Obfuscation {
            module: "entry".into(),
            build_mode: "release".into(),
            files: vec!["obfuscation-rules.txt".into()],
            revision: "rev-preserved".into(),
            ..Default::default()
        };
        editor().set(Rules {
            root: store::current_project_root(),
            saved: draft.clone(),
            draft,
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Open rules", open_rules).test_id("workspace.open-rules"))
            .child(
                text(|| editor().with(|s| s.draft.revision.clone()))
                    .test_id("rules-draft-revision"),
            )
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn opening_reuses_the_panel_preserves_the_draft_and_escape_returns() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkspaceRulesHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:workspace.open-rules")?;
        app.wait_for("rev-preserved")?;
        app.press("id:workspace.open-rules")?;
        app.wait_for("id:rules-panel")?;
        app.wait_for("rev-preserved")?;
        assert_eq!(app.screen().count("id:rules-panel")?, 1);
        app.press("id:workspace.open-rules")?;
        app.wait_for("id:rules-panel")?;
        app.wait_for("rev-preserved")?;
        assert_eq!(app.screen().count("id:rules-panel")?, 1);
        app.press_key("escape")?;
        app.wait_for_gone("id:rules-panel", std::time::Duration::from_secs(1))
    }

    #[component]
    fn RuleHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let draft = Obfuscation {
            module: "library".into(),
            build_mode: "release".into(),
            files: vec!["local.txt".into()],
            consumer_files: vec!["api.txt".into()],
            revision: "0123456789".into(),
            ..Default::default()
        };
        editor().set(Rules {
            root: store::current_project_root(),
            saved: draft.clone(),
            draft,
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(rules_panel())
            .child(text(|| editor().with(|s| s.draft.rules.trim().to_owned())))
    }

    #[test]
    fn collapsing_properties_keeps_both_directives_until_the_parent_is_cleared()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RuleHarness>());
        cfg.viewport = nsh_engine::Size::new(px(640.), px(880.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:release.string_access")?;
        app.press("id:release.string_access")?;
        app.press("id:rules.property.expand")?;
        app.wait_for_gone(
            "id:release.string_access",
            std::time::Duration::from_secs(1),
        )?;
        assert!(
            app.screen()
                .accessibility(Some("id:release.property"))?
                .unwrap()
                .selected
        );
        app.press("id:rules.property.expand")?;
        app.wait_for("id:release.string_access")?;
        assert!(
            app.screen()
                .accessibility(Some("id:release.string_access"))?
                .unwrap()
                .selected
        );
        app.press("id:release.property")?;
        assert!(
            !app.screen()
                .accessibility(Some("id:release.string_access"))?
                .unwrap()
                .selected
        );
        app.press_key("left")?;
        app.wait_for_gone(
            "id:release.string_access",
            std::time::Duration::from_secs(1),
        )?;
        app.press_key("right")?;
        app.wait_for("id:release.string_access")
    }
    #[test]
    fn bytecode_switch_preserves_the_draft_on_consumer_file_selection() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RuleHarness>());
        cfg.viewport = nsh_engine::Size::new(px(720.), px(870.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Bytecode obfuscation")?;
        app.press("Bytecode obfuscation")?;
        app.wait_for("-enable-bytecode-obfuscation")?;
        app.press("local.txt")?;
        app.wait_for("Consumer rules · api.txt")?;
        app.press("Consumer rules · api.txt")?;
        app.wait_for("Apply or reset your rule edits first.")?;
        app.wait_for("-enable-bytecode-obfuscation")?;
        app.press("Bytecode obfuscation")?;
        app.wait_for_gone(
            "-enable-bytecode-obfuscation",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }

    #[test]
    fn history_is_scoped_to_the_mode_and_file_kind() {
        let draft = Obfuscation {
            module: "widgets".into(),
            build_mode: "staging".into(),
            files: vec!["local.txt".into()],
            consumer_files: vec!["consumer.txt".into()],
            selected: 1,
            ..Default::default()
        };
        let mut other = draft.clone();
        other.build_mode = "release".into();
        let mut local = draft.clone();
        local.selected = 0;
        let state = Rules {
            draft: draft.clone(),
            history: vec![other, draft.clone(), local],
            ..Default::default()
        };
        assert_eq!(history(&state).collect::<Vec<_>>(), vec![&draft]);
    }
    #[test]
    fn history_and_apply_handle_partial_rule_metadata() {
        let mut draft = Obfuscation {
            module: "entry".into(),
            revision: "短".into(),
            files: vec!["rules.txt".into(), "  ".into()],
            ..Default::default()
        };
        assert_eq!(history_label(&draft), "entry · 短");
        draft.revision = "编译历史一二三四五".into();
        assert_eq!(history_label(&draft), "entry · 编译历史一二三四");
        assert_eq!(selected_file(&draft), Some("rules.txt"));
        draft.selected = 1;
        assert!(selected_file(&draft).is_none());
        draft.consumer_files = vec!["api.txt".into()];
        draft.selected = 2;
        assert_eq!(selected_file(&draft), Some("api.txt"));
        draft.selected = usize::MAX;
        assert!(selected_file(&draft).is_none());
    }

    struct MockWhiteScanLsp;

    impl open_deveco_core::LspService for MockWhiteScanLsp {
        fn name(&self) -> &'static str {
            "mock-whitescan"
        }
        fn open_document(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn format_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<String> {
            Err(open_deveco_core::CoreError::UnsupportedFormatting(
                open_deveco_core::LanguageId::PlainText,
            ))
        }
        fn lint_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
        fn whitescan_available(&self) -> bool {
            true
        }
        fn scan_whitescan(
            &self,
            _: &open_deveco_core::WhiteScanRequest,
            _: &std::sync::atomic::AtomicBool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::WhiteScanReport> {
            use open_deveco_core::{
                WhiteScanCategory, WhiteScanDirective, WhiteScanEntry, WhiteScanReport,
            };
            let entry = |category, directive, value: &str| WhiteScanEntry {
                category,
                directive,
                value: value.into(),
                module: "library".into(),
                file: Some(std::path::PathBuf::from("/tmp/library/Index.ets")),
                line: 2,
                reason: "test entry".into(),
                sample: "const value = 'x'".into(),
            };
            Ok(WhiteScanReport {
                root: std::path::PathBuf::new(),
                engine: "mock".into(),
                duration_ms: 4,
                scanned_files: 1,
                entries: vec![
                    entry(
                        WhiteScanCategory::StringAccess,
                        WhiteScanDirective::KeepPropertyName,
                        "userId",
                    ),
                    entry(
                        WhiteScanCategory::JsonModel,
                        WhiteScanDirective::KeepPropertyName,
                        "nickName",
                    ),
                ],
                manual: Vec::new(),
                modules: Vec::new(),
                warnings: Vec::new(),
            })
        }
    }

    type RecordedWhitescan =
        Arc<std::sync::Mutex<Vec<(String, String, Vec<open_deveco_core::WhiteScanEntry>)>>>;

    struct MockWhiteScanBuild(RecordedWhitescan);

    impl open_deveco_core::BuildService for MockWhiteScanBuild {
        fn name(&self) -> &'static str {
            "mock-whitescan-build"
        }
        fn sync_project(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn apply_whitescan_rules(
            &self,
            _: &std::path::Path,
            module: &str,
            mode: &str,
            entries: &[open_deveco_core::WhiteScanEntry],
        ) -> open_deveco_core::CoreResult<std::path::PathBuf> {
            self.0
                .lock()
                .unwrap()
                .push((module.into(), mode.into(), entries.to_vec()));
            Ok(std::path::PathBuf::from(
                "/tmp/library/obfuscation-rules.txt",
            ))
        }
    }

    #[component]
    fn WhiteScanHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-whitescan"));
        let draft = Obfuscation {
            module: "library".into(),
            build_mode: "release".into(),
            files: vec!["obfuscation-rules.txt".into()],
            revision: "rev".into(),
            ..Default::default()
        };
        editor().set(Rules {
            root: store::current_project_root(),
            saved: draft.clone(),
            draft,
            ..Default::default()
        });
        view().size_full().flex_col().child(rules_panel())
    }

    #[test]
    fn whitescan_scans_previews_and_merges_selected_entries() -> Result<(), String> {
        struct Restore(open_deveco_core::AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }
        let _restore = Restore(crate::services::app_services());
        let applied = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut services = crate::services::test_services();
        services.lsp = Arc::new(MockWhiteScanLsp);
        services.build = Arc::new(MockWhiteScanBuild(applied.clone()));
        crate::services::set_app_services(services);
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WhiteScanHarness>());
        cfg.viewport = nsh_engine::Size::new(px(760.), px(900.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:release.whitescan")?;
        app.press("id:release.whitescan")?;
        app.wait_for("id:whitescan.dialog")?;
        app.wait_for("id:whitescan.entry.0")?;
        app.wait_for("id:whitescan.entry.1")?;
        app.press("id:whitescan.merge")?;
        app.wait_for("id:whitescan.message")?;
        let applied = applied.lock().unwrap();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].0, "library");
        assert_eq!(applied[0].1, "release");
        assert_eq!(applied[0].2.len(), 2);
        drop(applied);
        app.press("id:whitescan.close")?;
        app.wait_for_gone("id:whitescan.dialog", std::time::Duration::from_secs(1))
    }

    #[test]
    fn switches_preserve_comments_and_keep_lists() {
        let mut value = "# -compact\r\n-keep\r\n./src/**\r\n-compact # note\r\n".to_owned();
        set(&mut value, "-compact", false);
        assert_eq!(value, "# -compact\r\n-keep\r\n./src/**\r\n# note\r\n");
        set(&mut value, "-compact", true);
        set(&mut value, "-compact", true);
        assert!(value.ends_with("# note\r\n-compact\r\n"));
    }

    #[test]
    fn dirty_rules_check_targets_only_selected_module_files_by_normalized_path() {
        let root = PathBuf::from("/proj/obf-251");
        let entry_module = open_deveco_core::ModuleInfo {
            name: "entry".into(),
            kind: open_deveco_core::ModuleKind::Entry,
            root: root.join("entry"),
            targets: Vec::new(),
            abilities: Vec::new(),
            device_types: Vec::new(),
        };
        let targets = target_files(&entry_module, "./obfuscation-rules.txt");

        let library_rules = root.join("library/obfuscation-rules.txt");
        let library_profile = root.join("library/build-profile.json5");
        assert!(
            matching_dirty_targets_from(&targets, &[library_rules.clone(), library_profile])
                .is_empty(),
            "dirty same-named files in library module must not block entry module"
        );

        let entry_rules_nested = root.join("entry/./sub/../obfuscation-rules.txt");
        let dirty =
            matching_dirty_targets_from(&targets, &[library_rules, entry_rules_nested.clone()]);
        assert_eq!(dirty, vec![entry_rules_nested.clone()]);
        assert_eq!(
            format_dirty_targets(&dirty, &root),
            "entry/obfuscation-rules.txt"
        );

        let entry_profile = root.join("entry/build-profile.json5");
        let dirty_profile =
            matching_dirty_targets_from(&targets, std::slice::from_ref(&entry_profile));
        assert_eq!(dirty_profile, vec![entry_profile]);
        assert_eq!(
            format_dirty_targets(&dirty_profile, &root),
            "entry/build-profile.json5"
        );

        let written = collect_written_targets(
            &targets,
            &[
                root.join("entry/obfuscation-rules.txt"),
                root.join("library/obfuscation-rules.txt"),
            ],
        );
        assert!(written.contains(&root.join("entry/obfuscation-rules.txt")));
        assert!(!written.contains(&root.join("library/obfuscation-rules.txt")));
    }

    static RULES_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct MockObfuscationServices {
        files: Arc<std::sync::Mutex<std::collections::BTreeMap<PathBuf, String>>>,
        saved: Arc<std::sync::Mutex<Vec<Obfuscation>>>,
        lsp_changes: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    }

    impl open_deveco_core::LspService for MockObfuscationServices {
        fn name(&self) -> &'static str {
            "mock-obf-lsp"
        }
        fn open_document(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn change_document(
            &self,
            path: &std::path::Path,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.lsp_changes.lock().unwrap().push(path.to_path_buf());
            Ok(())
        }
        fn format_document(
            &self,
            _: &std::path::Path,
            c: &str,
        ) -> open_deveco_core::CoreResult<String> {
            Ok(c.to_owned())
        }
        fn lint_document(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
    }

    impl open_deveco_core::ProjectService for MockObfuscationServices {
        fn name(&self) -> &'static str {
            "mock-obf-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                name: "ObfTest".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: vec![
                    open_deveco_core::ModuleInfo {
                        name: "entry".into(),
                        kind: open_deveco_core::ModuleKind::Entry,
                        root: root.join("entry"),
                        targets: Vec::new(),
                        abilities: Vec::new(),
                        device_types: Vec::new(),
                    },
                    open_deveco_core::ModuleInfo {
                        name: "library".into(),
                        kind: open_deveco_core::ModuleKind::Har,
                        root: root.join("library"),
                        targets: Vec::new(),
                        abilities: Vec::new(),
                        device_types: Vec::new(),
                    },
                ],
                products: Vec::new(),
                build_modes: vec!["release".into()],
                arkui_x: None,
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            let files = self.files.lock().unwrap();
            let mut items = Vec::new();
            for path in files.keys() {
                if let Ok(rel) = path.strip_prefix(root) {
                    let relative_path = rel.to_string_lossy().replace('\\', "/");
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let parent_relative_path = rel
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| p.to_string_lossy().replace('\\', "/"));
                    let depth = relative_path.matches('/').count();
                    items.push(open_deveco_core::ProjectTreeItem {
                        relative_path,
                        name,
                        parent_relative_path,
                        depth,
                        is_dir: false,
                        language: None,
                        directory_role: None,
                        module_kind: None,
                        modified_ms: None,
                    });
                }
            }
            Ok(items)
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            let norm = open_deveco_core::path::normalize_workspace_path(path);
            let files = self.files.lock().unwrap();
            Ok(files
                .iter()
                .find(|(k, _)| {
                    *k == path || open_deveco_core::path::normalize_workspace_path(k) == norm
                })
                .map(|(_, v)| v.clone())
                .unwrap_or_default())
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.files
                .lock()
                .unwrap()
                .insert(path.to_path_buf(), content.to_owned());
            Ok(())
        }
        fn rename_project_file(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn obfuscation(
            &self,
            _root: &std::path::Path,
            module: &str,
            file: usize,
        ) -> open_deveco_core::CoreResult<Obfuscation> {
            Ok(Obfuscation {
                module: module.into(),
                build_mode: "release".into(),
                files: vec!["./obfuscation-rules.txt".into()],
                selected: file,
                rules: "-keep ./src/main/ets/Api.ets\n".into(),
                revision: format!("rev-{module}"),
                ..Default::default()
            })
        }
        fn save_obfuscation(
            &self,
            root: &std::path::Path,
            draft: &Obfuscation,
        ) -> open_deveco_core::CoreResult<Obfuscation> {
            self.saved.lock().unwrap().push(draft.clone());
            self.files.lock().unwrap().insert(
                root.join(&draft.module).join("obfuscation-rules.txt"),
                draft.rules.clone(),
            );
            Ok(Obfuscation {
                revision: "rev-saved".into(),
                ..draft.clone()
            })
        }
    }

    #[component]
    fn CrossModuleDirtyHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let root = PathBuf::from("/proj/obf-251");
        store::seed_project_context(
            root.clone(),
            "ObfTest",
            vec![
                open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
                open_deveco_core::ModuleInfo {
                    name: "library".into(),
                    kind: open_deveco_core::ModuleKind::Har,
                    root: root.join("library"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
            ],
        );
        store::refresh_workspace_tree();
        let initial = Obfuscation {
            module: "entry".into(),
            build_mode: "release".into(),
            files: vec!["./obfuscation-rules.txt".into()],
            rules: "-keep ./src/main/ets/Api.ets\n".into(),
            revision: "rev-entry".into(),
            ..Default::default()
        };
        editor().set(Rules {
            root,
            saved: initial.clone(),
            draft: initial,
            ..Default::default()
        });
        view()
            .w(px(760.))
            .h(px(900.))
            .flex_col()
            .child(
                row()
                    .child(
                        secondary_button("Dirty Library", || {
                            store::open_diagnostic_location(
                                PathBuf::from("/proj/obf-251/library/obfuscation-rules.txt"),
                                1,
                                1,
                            );
                            store::update_active_content("# dirty library rules\n".into());
                            store::open_diagnostic_location(
                                PathBuf::from("/proj/obf-251/library/build-profile.json5"),
                                1,
                                1,
                            );
                            store::update_active_content("{/* dirty library profile */}".into());
                            store::open_diagnostic_location(
                                PathBuf::from("/proj/obf-251/entry/obfuscation-rules.txt"),
                                1,
                                1,
                            );
                        })
                        .test_id("obf.dirty-library"),
                    )
                    .child(
                        secondary_button("Dirty Entry Rules", || {
                            store::open_diagnostic_location(
                                PathBuf::from("/proj/obf-251/entry/obfuscation-rules.txt"),
                                1,
                                1,
                            );
                            store::update_active_content("# unsaved entry rules\n".into());
                        })
                        .test_id("obf.dirty-entry-rules"),
                    )
                    .child(
                        secondary_button("Save Entry Rules", || {
                            let _ = store::save_compare_path(
                                std::path::Path::new("/proj/obf-251/entry/obfuscation-rules.txt"),
                                "# unsaved entry rules\n",
                            );
                        })
                        .test_id("obf.save-entry-rules"),
                    )
                    .child(
                        secondary_button("Dirty Entry Profile", || {
                            store::open_diagnostic_location(
                                PathBuf::from("/proj/obf-251/entry/build-profile.json5"),
                                1,
                                1,
                            );
                            store::update_active_content("{/* dirty entry profile */}".into());
                        })
                        .test_id("obf.dirty-entry-profile"),
                    )
                    .child(
                        secondary_button("Save Entry Profile", || {
                            let _ = store::save_compare_path(
                                std::path::Path::new("/proj/obf-251/entry/build-profile.json5"),
                                "{/* dirty entry profile */}",
                            );
                        })
                        .test_id("obf.save-entry-profile"),
                    )
                    .child(
                        secondary_button("Check State", || {
                            let entry_rules =
                                std::path::Path::new("/proj/obf-251/entry/obfuscation-rules.txt");
                            let lib_rules =
                                std::path::Path::new("/proj/obf-251/library/obfuscation-rules.txt");
                            let lib_profile =
                                std::path::Path::new("/proj/obf-251/library/build-profile.json5");
                            assert!(!store::has_dirty_path(|p| p == entry_rules));
                            assert!(store::has_dirty_path(|p| p == lib_rules));
                            assert!(store::has_dirty_path(|p| p == lib_profile));
                            assert_eq!(
                                store::dirty_search_content(lib_rules).as_deref(),
                                Some("# dirty library rules\n")
                            );
                            let synced = store::search_content(entry_rules).unwrap_or_default();
                            assert!(
                                synced.contains("-compact"),
                                "expected synced entry rules, got {synced}"
                            );
                        })
                        .test_id("obf.check-state"),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(rules_panel()))
    }

    #[test]
    fn applying_entry_rules_ignores_dirty_library_same_name_file_and_blocks_dirty_entry_files()
    -> Result<(), String> {
        let _lock = RULES_TEST_LOCK.lock().unwrap();
        struct Restore(open_deveco_core::AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }
        let _restore = Restore(crate::services::app_services());
        let root = PathBuf::from("/proj/obf-251");
        let initial_files = std::collections::BTreeMap::from([
            (
                root.join("entry/build-profile.json5"),
                "{buildOptionSet:[{name:'release'}]}".into(),
            ),
            (
                root.join("entry/obfuscation-rules.txt"),
                "-keep ./src/main/ets/Api.ets\n".into(),
            ),
            (
                root.join("library/build-profile.json5"),
                "{buildOptionSet:[{name:'release'}]}".into(),
            ),
            (
                root.join("library/obfuscation-rules.txt"),
                "-keep ./src/main/ets/Lib.ets\n".into(),
            ),
        ]);
        let files = Arc::new(std::sync::Mutex::new(initial_files.clone()));
        let saved = Arc::new(std::sync::Mutex::new(Vec::new()));
        let lsp_changes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock = Arc::new(MockObfuscationServices {
            files: files.clone(),
            saved: saved.clone(),
            lsp_changes: lsp_changes.clone(),
        });
        let mut services = crate::services::test_services();
        services.project = mock.clone();
        services.lsp = mock;
        crate::services::set_app_services(services);

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            *files.lock().unwrap() = initial_files.clone();
            saved.lock().unwrap().clear();
            lsp_changes.lock().unwrap().clear();
            let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                CrossModuleDirtyHarness,
            >());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(760.), px(900.));
            let mut app = nsh_testing::Headless::start(cfg).unwrap();

            app.wait_for("id:obf.dirty-library")?;
            app.wait_for("id:release.apply")?;
            assert!(!app.screen().enabled("id:release.apply")?);

            app.press("id:obf.dirty-library")?;
            lsp_changes.lock().unwrap().clear();
            app.press("id:release.compact")?;
            assert!(app.screen().enabled("id:release.apply")?);
            app.press("id:release.apply")?;
            app.wait_for("Release rules saved")?;
            assert_eq!(saved.lock().unwrap().len(), 1);
            assert_eq!(saved.lock().unwrap()[0].module, "entry");

            app.press("id:obf.check-state")?;
            assert!(
                lsp_changes
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.ends_with("entry/obfuscation-rules.txt")),
                "expected clean entry rules buffer LSP sync"
            );
            assert!(
                !lsp_changes
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.ends_with("library/obfuscation-rules.txt")),
                "dirty library rules buffer must not be overwritten"
            );

            // Dirty entry obfuscation-rules.txt must block applying entry edits.
            app.press("id:obf.dirty-entry-rules")?;
            app.press("id:release.filename")?;
            app.press("id:release.apply")?;
            app.wait_for(
                "Save unsaved changes in entry/obfuscation-rules.txt before applying obfuscation rules.",
            )?;
            assert_eq!(saved.lock().unwrap().len(), 1);

            // Saving entry rules unblocks, while dirty entry/build-profile.json5 still blocks.
            app.press("id:obf.save-entry-rules")?;
            app.press("id:obf.dirty-entry-profile")?;
            app.press("id:release.apply")?;
            app.wait_for(
                "Save unsaved changes in entry/build-profile.json5 before applying obfuscation rules.",
            )?;
            assert_eq!(saved.lock().unwrap().len(), 1);

            // Saving entry/build-profile.json5 lets Apply succeed while library remains dirty.
            app.press("id:obf.save-entry-profile")?;
            app.press("id:release.apply")?;
            app.wait_for("Release rules saved")?;
            assert_eq!(saved.lock().unwrap().len(), 2);
            app.press("id:obf.check-state")?;
        }
        Ok(())
    }
}
