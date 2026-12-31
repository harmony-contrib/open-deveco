mod filters;
mod profiles;
mod scopes;
use super::*;
use crate::controls::rows::Rows;
use crate::controls::{
    config_menu, config_menu_labelled, config_menu_with_state, config_menu_with_test_id,
    icon_menu_radio_action_detail, menu_action, option_checkbox, select_trigger_flex,
    state_checkbox,
};
use crate::editor::typography::{
    STANDARD_FONT_WEIGHTS, fallback_font_available, font_family_stack, font_weight_key,
    font_weight_label, font_weight_support, resolve_font_weight, weight_is_supported,
};
use crate::store::quality_settings as quality;
use crate::theme::display::InterfaceScale;
use nsh_base::{SelectEntry, SelectItem, select};
use open_deveco_core::model::InspectionScope;
use open_deveco_core::{IdePreferences, LintRuleInfo, LintRuleScope, PullStrategy};

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    use SettingsPage::*;
    match page {
        Appearance => &[
            "plugins.colors",
            "appearance.icon_theme",
            "customize.zoom",
            "customize.font_family",
            "customize.font_size",
            "customize.red_green",
            "welcome.language_title",
        ],
        Logging => &[
            "welcome.log_level_title",
            "maintenance.recent",
            "maintenance.export",
            "maintenance.logs",
        ],
        System => &["maintenance.memory", "maintenance.threshold"],
        Updates => &[
            "maintenance.check",
            "maintenance.automatic",
            "maintenance.stable",
            "maintenance.preview",
        ],
        Editor => &[
            "prefs.tab",
            "prefs.spaces",
            "prefs.wrap",
            "navigation.bar",
            "menu.nav_members",
            "prefs.format",
            "prefs.hints",
            "prefs.inline_debug_values",
            "copyright.title",
            "copyright.enabled",
            "copyright.author",
            "copyright.template",
            "copyright.scope",
            "spell.title",
            "spell.enabled",
            "spell.dictionary",
            "spell.accepted",
        ],
        Font => &[
            "prefs.family",
            "prefs.size",
            "prefs.height",
            "prefs.ligatures",
            "prefs.show_typography",
            "prefs.hide_typography",
            "prefs.main_weight",
            "prefs.bold_weight",
            "prefs.fallback_font",
            "prefs.fallback_hint",
        ],
        EditorGeneral | AutoImport | Folding | SmartKeys | EditorTabs | CodeStyle => {
            super::editor_options::labels(page)
        }
        ColorScheme | LiveTemplates | FileTemplates | Todo => super::customization::labels(page),
        FileTypes | FileEncodings | InlayHints | HotReload | Clangd | MemorySettings => {
            super::advanced::labels(page)
        }
        Debugger | Ohpm | ExternalTools | GraphicsProfiler | Hvigor | AutoSync => {
            super::developer_tools::labels(page)
        }
        Inspections => &[
            "settings.inspections",
            "settings.inspections_filter",
            "settings.inspections_filter_menu",
            "settings.inspections_filter_language",
            "settings.inspections_filter_weak_warning",
            "settings.inspections_filter_unknown_language",
            "settings.inspections_filter_clear",
            "settings.inspections_disable_new",
            "settings.inspections_disable_new_hint",
            "settings.inspections_global_scope_title",
            "settings.inspections_new_project_scope_title",
            "settings.inspections_current_project_scope_title",
            "settings.inspections_new_project_hint",
            "settings.inspections_expand_all",
            "settings.inspections_collapse_all",
            "settings.inspection_scope_all",
            "settings.inspection_scope_edit",
            "settings.inspection_scope_remove",
            "settings.inspection_scopes_title",
            "editor_options.profile",
            "editor_options.manage_profiles",
            "editor_options.copy_to_ide",
            "editor_options.copy_profile",
            "editor_options.project_scope",
            "editor_options.ide_scope",
            "editor_options.project_scope_hint",
            "editor_options.ide_scope_hint",
            "editor_options.rename_profile",
            "editor_options.delete_profile",
            "editor_options.export_profile",
            "editor_options.import_profile",
            "editor_options.restore_profile_defaults",
        ],
        Mcp => &["mcp.enable", "mcp.exposed", "mcp.port", "mcp.audit"],
        ArkUiX => &[
            "cross.location",
            "cross.ace",
            "cross.android_sdk",
            "cross.adb",
            "cross.xcode",
            "cross.xcrun",
        ],
        Assistant => &[
            "ai.enable",
            "ai.inline",
            "ai.endpoint",
            "ai.model",
            "ai.key",
            "ai.mcp_url",
            "ai.rules",
        ],
        ActionsOnSave => &[
            "vision.reformat",
            "vision.optimize_save",
            "vision.cleanup",
            "vision.changed",
        ],
        Tools => &[],
        Terminal => &["prefs.shell", "prefs.external_terminal", "prefs.env"],
        Git => &["prefs.git_path", "prefs.pull"],
        Languages => &[
            "prefs.cj",
            "prefs.cargo",
            "prefs.cmake",
            "prefs.clangd",
            "prefs.ndk",
        ],
        Network => &["prefs.proxy"],
        Build => &[
            "agc.path",
            "agc.group",
            "hvigor.backend",
            "run_config.cache",
            "run_config.jobs",
        ],
        Toolchains => &[
            "settings.sdk_root",
            "settings.arkdown_label",
            "settings.hdc_label",
            "settings.node_label",
            "settings.java_label",
            "settings.rust_build_label",
            "settings.stage_preview_label",
        ],
        Sdk => &[
            "settings.sdk_mirror",
            "settings.sdk_proxy",
            "settings.sdk_fetch",
        ],
        _ => &[],
    }
}

pub(super) fn highlight(query: Signal<String>, key: &'static str, body: impl IntoElement) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .border_1()
        .rounded_md()
        .p_1()
        .border_color(move || {
            let q = query.get().trim().to_lowercase();
            if !q.is_empty()
                && (nsh_core::t!(key).to_lowercase().contains(&q)
                    || key.trim_start_matches("prefs.").contains(&q)
                    || (key == "prefs.family" && q == "font"))
            {
                crate::theme::warning()
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .child(body)
}

fn decorated_row(
    query: Signal<String>,
    key: &'static str,
    modified: impl Fn() -> bool + Copy + 'static,
    on_reset: impl Fn() + Copy + 'static,
    body: impl IntoElement,
) -> View {
    highlight(
        query,
        key,
        view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .items_center()
            .gap_1p5()
            .pl_1()
            .border_l(px(2.))
            .border_color(move || {
                if modified() {
                    theme().primary
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            })
            .child(view().flex_1().min_w(px(0.)).child(body))
            .child(when(modified, move || {
                icon_button(
                    Lucide::RotateCcw,
                    tr("settings.reset_item"),
                    || false,
                    on_reset,
                )
                .test_id(&format!("reset-{key}"))
            })),
    )
}

fn field(
    query: Signal<String>,
    key: &'static str,
    get: fn(&IdePreferences) -> String,
    set: fn(&mut IdePreferences, String),
) -> impl IntoElement {
    let modified = move || store::draft_pref(get) != get(&store::preferences());
    decorated_row(
        query,
        key,
        modified,
        move || {
            let saved = get(&store::preferences());
            store::edit_pref(|p| set(p, saved));
        },
        settings_row(
            key,
            text_field()
                .w_full()
                .test_id(key)
                .placeholder(if key == "prefs.family" {
                    "monospace"
                } else {
                    ""
                })
                .value(move || store::draft_pref(get))
                .on_change(move |v: &str| store::edit_pref(|p| set(p, v.to_owned()))),
        ),
    )
}

fn check(
    query: Signal<String>,
    key: &'static str,
    get: fn(&IdePreferences) -> bool,
    set: fn(&mut IdePreferences, bool),
) -> impl IntoElement {
    let modified = move || store::draft_pref(get) != get(&store::preferences());
    decorated_row(
        query,
        key,
        modified,
        move || {
            let saved = get(&store::preferences());
            store::edit_pref(|p| set(p, saved));
        },
        option_checkbox(
            key,
            move || store::draft_pref(get),
            move |v| store::edit_pref(|p| set(p, v)),
        ),
    )
}

fn settings_row(key: &'static str, input: impl IntoElement) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .items_start()
        .gap_1()
        .child(
            text(tr(key))
                .w_full()
                .flex_shrink_0()
                .text_size(px(13.5))
                .text_color(|| theme().foreground),
        )
        .child(view().w_full().min_w(px(0.)).child(input))
}

fn number(
    query: Signal<String>,
    key: &'static str,
    options: &[u16],
    get: fn(&IdePreferences) -> u16,
    set: fn(&mut IdePreferences, u16),
) -> impl IntoElement {
    let modified = move || store::draft_pref(get) != get(&store::preferences());
    decorated_row(
        query,
        key,
        modified,
        move || {
            let saved = get(&store::preferences());
            store::edit_pref(|p| set(p, saved));
        },
        settings_row(
            key,
            config_menu_with_test_id(
                Lucide::Settings,
                move || store::draft_pref(get).to_string().into(),
                || px(145.),
                Some(key),
                options
                    .iter()
                    .copied()
                    .map(|n| {
                        menu_action(n.to_string(), move || store::edit_pref(|p| set(p, n)))
                            .into_element()
                    })
                    .collect(),
            ),
        ),
    )
}

fn navigation_position(query: Signal<String>) -> impl IntoElement {
    use crate::store::breadcrumbs::Position;
    let options = [
        (Position::Top, "menu.nav_top"),
        (Position::Bottom, "menu.nav_bottom"),
        (Position::Hidden, "menu.nav_hidden"),
    ];
    decorated_row(
        query,
        "navigation.bar",
        || store::draft_pref(|p| p.breadcrumbs) != store::preferences().breadcrumbs,
        || {
            let saved = store::preferences().breadcrumbs;
            store::edit_pref(|p| p.breadcrumbs = saved);
        },
        settings_row(
            "navigation.bar",
            config_menu(
                Lucide::Settings,
                move || {
                    let current = store::draft_pref(|p| p.breadcrumbs);
                    tr(options.into_iter().find(|(p, _)| *p == current).unwrap().1)()
                },
                || px(145.),
                options
                    .into_iter()
                    .map(|(value, key)| {
                        menu_action(tr(key), move || store::edit_pref(|p| p.breadcrumbs = value))
                            .into_element()
                    })
                    .collect(),
            ),
        ),
    )
}

fn editor(query: Signal<String>) -> View {
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(number(
            query,
            "prefs.tab",
            &[1, 2, 3, 4, 6, 8, 12, 16],
            |p| p.tab_width.into(),
            |p, v| p.tab_width = v as u8,
        ))
        .child(check(
            query,
            "prefs.spaces",
            |p| p.spaces,
            |p, v| p.spaces = v,
        ))
        .child(check(query, "prefs.wrap", |p| p.wrap, |p, v| p.wrap = v))
        .child(navigation_position(query))
        .child(check(
            query,
            "menu.nav_members",
            |p| p.breadcrumb_members,
            |p, v| p.breadcrumb_members = v,
        ))
        .child(check(
            query,
            "prefs.format",
            |p| p.format_on_save,
            |p, v| p.format_on_save = v,
        ))
        .child(check(
            query,
            "prefs.hints",
            |p| p.inlay_hints,
            |p, v| p.inlay_hints = v,
        ))
        .child(check(
            query,
            "prefs.inline_debug_values",
            |p| p.inline_debug_values,
            |p, v| p.inline_debug_values = v,
        ))
        .child(editor_ecosystem_section(query))
}

fn editor_ecosystem_section(query: Signal<String>) -> View {
    let heading = |key| {
        text(tr(key))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().foreground)
    };
    let panel = view()
        .w_full()
        .flex_col()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(|| theme().border)
        .child(heading("spell.title"))
        .child(check(
            query,
            "spell.enabled",
            |p| p.spell_enabled,
            |p, value| p.spell_enabled = value,
        ));
    if store::current_screen() != store::AppScreen::Workspace {
        return panel.child(project_required());
    }
    let draft = quality::editor();
    if let Some(error) = draft.with_untracked(|d| d.error.clone()) {
        return panel.child(text(error).text_color(|| theme().destructive));
    }
    let notice = signal(None::<Result<usize, String>>);
    let refresh_years = move || {
        let root = store::current_project_root();
        let settings = draft.with_untracked(|d| d.value.header());
        let year = chrono::Datelike::year(&chrono::Local::now()) as u32;
        let result = app_services()
            .project
            .update_copyright_headers(&root, &settings, year)
            .map(|report| {
                store::files_written(&report.updated);
                report.updated.len()
            })
            .map_err(|e| e.to_string());
        notice.set(Some(result));
    };
    let field = |key: &'static str,
                 placeholder: &'static str,
                 get: fn(&quality::Editor) -> &String,
                 set: fn(&mut quality::Editor, String)| {
        highlight(
            query,
            key,
            settings_row(
                key,
                text_field()
                    .test_id(key)
                    .label(tr(key))
                    .w_full()
                    .placeholder(placeholder)
                    .value(move || draft.with(|d| get(&d.value).clone()))
                    .on_change(move |v: &str| draft.update(|d| set(&mut d.value, v.into()))),
            ),
        )
    };
    panel
        .child(field(
            "spell.dictionary",
            "arkui, hvigor, ohpm",
            |v| &v.words,
            |v, w| v.words = w,
        ))
        .child(highlight(query, "spell.accepted", accepted_words(draft)))
        .child(heading("copyright.title"))
        .child(highlight(
            query,
            "copyright.enabled",
            option_checkbox(
                "copyright.enabled",
                move || draft.with(|d| d.value.copyright.enabled),
                move |v| draft.update(|d| d.value.copyright.enabled = v),
            ),
        ))
        .child(field(
            "copyright.author",
            "",
            |v| &v.copyright.author,
            |v, w| v.copyright.author = w,
        ))
        .child(field(
            "copyright.template",
            "",
            |v| &v.copyright.template,
            |v, w| v.copyright.template = w,
        ))
        .child(field(
            "copyright.scope",
            "**/*.ets, **/*.rs",
            |v| &v.scope,
            |v, w| v.scope = w,
        ))
        .child(
            view().flex_row().child(
                secondary_button(tr("copyright.update_years"), refresh_years)
                    .disabled(move || draft.with(|d| d.changed())),
            ),
        )
        .child(dynamic(move || {
            notice.get().map(|result| match result {
                Ok(count) => {
                    text(move || format!("{} · {count}", nsh_core::t!("copyright.updated")))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                }
                Err(error) => text(error)
                    .text_size(px(12.))
                    .text_color(|| theme().destructive),
            })
        }))
}

fn accepted_words(draft: Signal<quality::Draft<quality::Editor>>) -> View {
    let words = computed(move || draft.with(|d| d.value.accepted()));
    let selected = signal(None::<String>);
    let adding = signal(false);
    let can_remove =
        move || selected.with(|s| s.as_ref().is_some_and(|word| words.get().contains(word)));
    let remove = move || {
        let Some(word) = selected.get_untracked() else {
            return;
        };
        let mut entries = words.get();
        entries.retain(|v| v != &word);
        draft.update(|d| d.value.words = entries.join(", "));
        selected.set(None);
    };
    let list = each(
        move || words.get(),
        |word| word.clone(),
        move |item, _| {
            let active = move || selected.with(|s| s.as_ref() == Some(&item.get()));
            crate::controls::button()
                .w_full()
                .h(px(24.))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .cursor_pointer()
                .selected(active)
                .bg(move || {
                    if active() {
                        theme().accent
                    } else {
                        theme().background
                    }
                })
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || selected.set(Some(item.get())))
                .child(text(move || item.get()).text_size(px(13.)).truncate())
        },
    );
    view()
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(tr("spell.accepted"))
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.)),
                )
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("spell.add_word"),
                        || false,
                        move || adding.set(true),
                    )
                    .test_id("spell.add-word"),
                )
                .child(
                    icon_button(Lucide::Minus, tr("workbench.remove"), || false, remove)
                        .test_id("spell.remove-word")
                        .disabled(move || !can_remove())
                        .disabled_style(|s| s.opacity(0.4)),
                ),
        )
        .child(
            scroll()
                .test_id("spell.accepted")
                .w_full()
                .h(px(76.))
                .border_1()
                .border_color(|| theme().border)
                .child(view().w_full().flex_col().child(list)),
        )
        .child(tool_window(
            "settings-add-word",
            WindowKind::Dialog,
            (340., 172.),
            tr_string("spell.add_word"),
            move || adding.get(),
            move |open| adding.set(open),
            move || {
                let close = move || adding.set(false);
                crate::modals::dismiss_on_escape(close);
                let input = signal(String::new());
                // The input attaches before the nested dialog becomes the
                // key window. Direct the first keystroke to the child.
                let dialog = nsh_core::element::desktop::current_window();
                let field = element_ref();
                let opened = std::cell::Cell::new(false);
                effect(move || {
                    if let Some(state) = dialog.state()
                        && state.visible
                        && !opened.replace(true)
                    {
                        if !state.focused {
                            dialog.focus();
                        }
                        nsh_core::element::after_render(move || field.focus());
                    }
                });
                let duplicate = computed(move || {
                    let candidate = input.get();
                    words
                        .get()
                        .iter()
                        .any(|w| w.eq_ignore_ascii_case(candidate.trim()))
                });
                let invalid = move || {
                    duplicate.get() || input.with(|s| s.trim().is_empty() || s.contains(','))
                };
                let add = move || {
                    if invalid() {
                        return;
                    }
                    let word = input.get_untracked().trim().to_owned();
                    let mut entries = words.get();
                    entries.push(word.clone());
                    draft.update(|d| d.value.words = entries.join(", "));
                    selected.set(Some(word));
                    close();
                };
                view()
                    .size_full()
                    .flex_col()
                    .bg(|| theme().background)
                    .child(window_title_bar(
                        Lucide::BookOpen,
                        tr("spell.add_word"),
                        None,
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .p_3()
                            .flex_col()
                            .gap_1()
                            .child(text(tr("spell.enter_word")).text_size(px(13.)))
                            .child(
                                text_field()
                                    .test_id("spell.word")
                                    .element_ref(&field)
                                    .w_full()
                                    .auto_focus(true)
                                    .label(tr("spell.enter_word"))
                                    .value(move || input.get())
                                    .on_change(move |v: &str| input.set(v.into()))
                                    .on_submit(move |_: &str| add()),
                            )
                            .child(view().flex_1().child(when(
                                move || duplicate.get(),
                                || {
                                    text(tr("spell.duplicate"))
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive)
                                },
                            )))
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        secondary_button(tr("modals.cancel"), close).min_w(px(72.)),
                                    )
                                    .child(
                                        primary_button(tr("modals.ok"), add)
                                            .test_id("spell.confirm")
                                            .disabled(invalid)
                                            .min_w(px(72.)),
                                    ),
                            ),
                    )
            },
        ))
}

fn project_required() -> impl IntoElement {
    text(tr("settings.quality_project"))
        .text_color(|| theme().muted_foreground)
        .text_size(px(12.5))
}

fn save_options() -> open_deveco_core::SaveActions {
    let root = store::current_project_root();
    store::draft_pref(|prefs| prefs.actions_for(&root))
}

fn update_save(f: impl FnOnce(&mut open_deveco_core::SaveActions)) {
    let root = store::current_project_root();
    store::edit_pref(|p| {
        let mut draft = p.actions_for(&root);
        f(&mut draft);
        p.save_actions.insert(root, draft);
    });
}

fn actions_on_save(query: Signal<String>) -> View {
    use open_deveco_core::SaveActions;
    // Below this width the trailing columns move under their checkbox and
    // wrap independently; English and Russian labels both fit at 600pt.
    const WIDE_MIN_WIDTH: f32 = 600.;
    let compact = signal(false);
    let row = |key: &'static str, get: fn(SaveActions) -> bool, set: fn(&mut SaveActions, bool)| {
        let (row_id, checkbox_id, controls_id, detail_id, trigger_id) = match key {
            "vision.reformat" => (
                "save.reformat",
                "save.reformat-checkbox",
                "save.reformat-controls",
                "save.reformat-filetype",
                "save.reformat-trigger",
            ),
            "vision.optimize_save" => (
                "save.optimize",
                "save.optimize-checkbox",
                "save.optimize-controls",
                "save.optimize-filetype",
                "save.optimize-trigger",
            ),
            _ => (
                "save.cleanup",
                "save.cleanup-checkbox",
                "save.cleanup-controls",
                "save.cleanup-filetype",
                "save.cleanup-trigger",
            ),
        };
        let has_scope = key == "vision.reformat";
        let checkbox = option_checkbox(
            key,
            move || get(save_options()),
            move |v| update_save(|a| set(a, v)),
        )
        .test_id(checkbox_id)
        .style_when(compact, |s| s.w_full());
        let mut controls = view()
            .min_w(px(0.))
            .flex_row()
            .flex_wrap()
            .items_center()
            .test_id(controls_id)
            .style_with(move |s| {
                if compact.get() {
                    let s = s.w_full().pl(px(24.)).gap_x(px(8.)).gap_y(px(2.));
                    if has_scope {
                        s.justify_between()
                    } else {
                        s.justify_end()
                    }
                } else {
                    s.gap_x(px(12.)).gap_y(px(2.))
                }
            });
        if has_scope {
            let inactive = || !save_options().reformat;
            controls = controls.child(
                view()
                    .test_id("save.reformat-scope")
                    .disabled(inactive)
                    .style_when(inactive, |s| s.opacity(0.45))
                    .child(config_menu(
                        Lucide::Code,
                        || {
                            tr(if save_options().changed_lines_only {
                                "vision.changed"
                            } else {
                                "vision.whole"
                            })()
                        },
                        || px(220.),
                        [("vision.whole", false), ("vision.changed", true)]
                            .into_iter()
                            .map(|(key, val)| {
                                menu_action(tr(key), move || {
                                    if save_options().reformat {
                                        update_save(|p| p.changed_lines_only = val);
                                    }
                                })
                                .into_element()
                            })
                            .collect(),
                    )),
            );
        }
        let detail = if key == "vision.cleanup" {
            "vision.profile"
        } else {
            "vision.types"
        };
        let fields = view()
            .min_w(px(0.))
            .flex_row()
            .flex_wrap()
            .items_center()
            .style_with(move |s| {
                if compact.get() {
                    s.gap_x(px(8.)).gap_y(px(2.))
                } else {
                    s.gap_x(px(12.)).gap_y(px(2.))
                }
            })
            .child(
                text(tr(detail))
                    .test_id(detail_id)
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(tr("vision.any"))
                    .test_id(trigger_id)
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        highlight(
            query,
            key,
            view()
                .test_id(row_id)
                .w_full()
                .min_w(px(0.))
                .min_h(px(38.))
                .px_2()
                .style_with(move |s| {
                    if compact.get() {
                        s.flex_col().items_start().justify_start().gap_1().py_1()
                    } else {
                        s.flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_3()
                    }
                })
                .child(checkbox)
                .child(controls.child(fields)),
        )
    };
    view()
        .test_id("save.actions")
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .on_layout(move |bounds: &Bounds<Points>| {
            let next = bounds.size.width.0 < WIDE_MIN_WIDTH * crate::controls::text_scale();
            if compact.get_untracked() != next {
                compact.set(next);
            }
        })
        .child(
            text(tr("vision.project"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(row(
            "vision.reformat",
            |s| s.reformat,
            |s, v| s.reformat = v,
        ))
        .child(row(
            "vision.optimize_save",
            |s| s.optimize_imports,
            |s, v| s.optimize_imports = v,
        ))
        .child(row("vision.cleanup", |s| s.cleanup, |s, v| s.cleanup = v))
}

fn weight_selector(
    query: Signal<String>,
    key: &'static str,
    get: fn(&IdePreferences) -> u16,
    set: fn(&mut IdePreferences, u16),
) -> impl IntoElement {
    let modified = move || store::draft_pref(get) != get(&store::preferences());
    decorated_row(
        query,
        key,
        modified,
        move || {
            let saved = get(&store::preferences());
            store::edit_pref(|p| set(p, saved));
        },
        settings_row(
            key,
            config_menu_with_state(
                Lucide::Settings,
                move || {
                    let effective =
                        store::draft_pref(|p| resolve_font_weight(&p.editor_font, get(p)));
                    font_weight_label(effective)
                },
                || px(190.),
                Some(key),
                move || store::draft_pref(|p| font_weight_support(&p.editor_font).len() <= 1),
                STANDARD_FONT_WEIGHTS
                    .into_iter()
                    .map(|weight| {
                        let supported = move || {
                            store::draft_pref(|p| weight_is_supported(&p.editor_font, weight))
                        };
                        let selected = move || {
                            store::draft_pref(|p| {
                                resolve_font_weight(&p.editor_font, get(p)) == weight
                            })
                        };
                        let unsupported = move || !supported();
                        icon_menu_radio_action_detail(
                            selected,
                            tr(font_weight_key(weight)),
                            move || -> SharedString {
                                if supported() {
                                    weight.to_string().into()
                                } else {
                                    format!("{} · {}", weight, tr("prefs.unavailable")()).into()
                                }
                            },
                            move || store::edit_pref(|p| set(p, weight)),
                        )
                        .disabled(unsupported)
                        .style_when(unsupported, |s| s.opacity(0.45))
                        .into_element()
                    })
                    .collect(),
            ),
        ),
    )
}

fn weight_note() -> impl IntoElement {
    let note = move || -> String {
        let (family, main, bold) =
            store::draft_pref(|p| (p.editor_font.clone(), p.font_weight, p.bold_font_weight));
        if font_weight_support(&family).len() <= 1 {
            return tr("prefs.weight_single")().to_string();
        }
        let main_effective = resolve_font_weight(&family, main);
        if main_effective != main {
            return nsh_core::t!(
                "prefs.weight_fallback",
                requested = font_weight_label(main),
                fallback = font_weight_label(main_effective)
            );
        }
        let bold_effective = resolve_font_weight(&family, bold);
        if bold_effective != bold {
            return nsh_core::t!(
                "prefs.weight_fallback",
                requested = font_weight_label(bold),
                fallback = font_weight_label(bold_effective)
            );
        }
        String::new()
    };
    when(
        move || !note().is_empty(),
        move || {
            view().w_full().test_id("prefs.weight_note").child(
                text(note)
                    .w_full()
                    .text_size(px(12.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            )
        },
    )
}

fn fallback_font_options(current: &str) -> Vec<SelectItem> {
    let mut items = vec![SelectItem::new("", tr("prefs.fallback_none")())];
    let host = nsh_core::element::engine_context::<InterfaceScale>();
    let fonts = host.as_deref().map_or(&[][..], InterfaceScale::fonts);
    if fonts.is_empty() {
        items.extend(
            ["monospace", "serif", "sans-serif"]
                .into_iter()
                .map(|name| SelectItem::new(name, name)),
        );
    } else {
        items.extend(
            fonts
                .iter()
                .map(|name| SelectItem::new(name.clone(), name.clone())),
        );
    }
    let current = current.trim();
    if !current.is_empty()
        && !items
            .iter()
            .any(|item| item.value.eq_ignore_ascii_case(current))
    {
        items.push(SelectItem::new(current.to_owned(), current.to_owned()));
    }
    items
}

fn fallback_font_selector() -> impl IntoElement {
    select()
        .test_id("prefs.fallback_font")
        .accessibility_label(tr("prefs.fallback_font"))
        .searchable(true)
        .search_placeholder(tr("customize.font_search"))
        .search_accessibility_label(tr("customize.font_search"))
        .w(px(240.))
        .style_when(
            move || crate::controls::text_scale() > 1.0,
            |s| s.w(relative(1.0)),
        )
        .cover(false)
        .items(move || fallback_font_options(&store::draft_pref(|p| p.fallback_font.clone())))
        .value(move || {
            Some(SharedString::from(store::draft_pref(|p| {
                p.fallback_font.clone()
            })))
        })
        .trigger(
            select_trigger_flex(27.)
                .child(
                    text(move || {
                        let name = store::draft_pref(|p| p.fallback_font.clone());
                        if name.trim().is_empty() {
                            tr("prefs.fallback_none")()
                        } else {
                            name.into()
                        }
                    })
                    .truncate()
                    .flex_1()
                    .text_size(px(13.5))
                    .line_height(LineHeight::Normal),
                )
                .child(lucide_icon(Lucide::ChevronDown, 13., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(240.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .list_style(|s| s.max_h(px(256.)))
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &SelectEntry| text(e.title.clone()).text_size(px(13.)).px_2().py_1())
        .on_change(move |value: &Option<SharedString>| {
            if let Some(value) = value {
                store::edit_pref(|p| p.fallback_font = value.to_string());
            }
        })
}

fn fallback_note_text() -> String {
    let fallback = store::draft_pref(|p| p.fallback_font.clone());
    let fallback = fallback.trim();
    if fallback.is_empty() {
        return String::new();
    }
    let host = nsh_core::element::engine_context::<InterfaceScale>();
    let installed = host.as_deref().map_or(&[][..], InterfaceScale::fonts);
    if fallback_font_available(fallback, installed) {
        String::new()
    } else {
        nsh_core::t!("prefs.fallback_unavailable", font = fallback)
    }
}

fn fallback_note() -> impl IntoElement {
    when(
        move || !fallback_note_text().is_empty(),
        move || {
            view().w_full().test_id("prefs.fallback_note").child(
                text(fallback_note_text)
                    .w_full()
                    .text_size(px(12.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            )
        },
    )
}

fn fallback_font_row(query: Signal<String>) -> impl IntoElement {
    let modified = move || {
        store::draft_pref(|p| p.fallback_font.clone()) != store::preferences().fallback_font
    };
    decorated_row(
        query,
        "prefs.fallback_font",
        modified,
        || {
            let saved = store::preferences().fallback_font;
            store::edit_pref(|p| p.fallback_font = saved);
        },
        view()
            .w_full()
            .min_w(px(0.))
            .flex_col()
            .items_start()
            .gap_1()
            .child(
                text(tr("prefs.fallback_font"))
                    .w_full()
                    .flex_shrink_0()
                    .text_size(px(13.5))
                    .text_color(|| theme().foreground),
            )
            .child(fallback_font_selector())
            .child(
                text(tr("prefs.fallback_hint"))
                    .w_full()
                    .text_size(px(12.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            )
            .child(fallback_note()),
    )
}

fn font(query: Signal<String>) -> View {
    let sample = signal(String::new());
    let preview = move || {
        let (family, fallback, size, height, ligatures, main, bold) = store::draft_pref(|p| {
            (
                p.editor_font.clone(),
                p.fallback_font.clone(),
                p.font_size,
                p.line_height_percent,
                p.ligatures,
                p.font_weight,
                p.bold_font_weight,
            )
        });
        let main_weight = resolve_font_weight(&family, main);
        let bold_weight = resolve_font_weight(&family, bold);
        let family = font_family_stack(&family, &fallback);
        let demo = move |weight: u16, id: &'static str| {
            view().test_id(id).child(
                text(move || {
                    let value = sample.get();
                    if value.is_empty() {
                        "abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n0123456789  =>  !=  ===  ++\n中文 世界 符号 ∑ ≠ → ✓ Hello".to_owned()
                    } else {
                        value
                    }
                })
                .font_weight(FontWeight(weight)),
            )
        };
        view()
            .w_full()
            .p_3()
            .flex_col()
            .gap_4()
            .font_family(family)
            .font_feature_settings(crate::editor::pane::font_features(ligatures))
            // This sample previews the code editor, not UI chrome: compensate
            // the interface font-size multiplier while staying reactive to it.
            .text_size(move || px(store::code_view_points(f32::from(size))))
            .line_height(move || {
                px(store::code_view_points(
                    f32::from(size) * f32::from(height) / 100.,
                ))
            })
            .child(
                view().test_id("font-preview-code").child(
                    text("const message = 'Hello 世界';\nfunction sum(x: number, y: number) {\n  return x + y; // ∑ → ✓\n}")
                        .font_weight(FontWeight(main_weight)),
                ),
            )
            .child(
                view().test_id("font-preview-mixed").child(
                    text(move || "中文 符号 123 ABC ∑ ≠ → ✓ Hello 世界".to_owned())
                        .font_weight(FontWeight(main_weight)),
                ),
            )
            .child(demo(main_weight, "font-preview-main"))
            .child(demo(bold_weight, "font-preview-bold"))
    };
    let narrow = signal(false);
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .gap_2()
        .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width.0 < 570.))
        .style_when(move || narrow.get(), |s| s.flex_col())
        .child(
            view()
                .w(px(323.))
                .flex_col()
                .gap_2()
                .child(field(
                    query,
                    "prefs.family",
                    |p| p.editor_font.clone(),
                    |p, v| p.editor_font = v,
                ))
                .child(number(
                    query,
                    "prefs.size",
                    &[
                        8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24, 28, 32, 36, 48,
                    ],
                    |p| p.font_size,
                    |p, v| p.font_size = v,
                ))
                .child(number(
                    query,
                    "prefs.height",
                    &[100, 110, 120, 130, 140, 150, 160, 175, 180, 200, 250],
                    |p| p.line_height_percent,
                    |p, v| p.line_height_percent = v,
                ))
                .child(check(
                    query,
                    "prefs.ligatures",
                    |p| p.ligatures,
                    |p, v| p.ligatures = v,
                ))
                .child(
                    secondary_button(
                        tr("prefs.show_typography"),
                        store::toggle_font_typography_expanded,
                    )
                    .accessibility_label(move || {
                        if store::font_typography_expanded() {
                            tr("prefs.hide_typography")()
                        } else {
                            tr("prefs.show_typography")()
                        }
                    })
                    .test_id("prefs.typography.toggle")
                    .expanded(move || Some(store::font_typography_expanded())),
                )
                .child(when(store::font_typography_expanded, move || {
                    view()
                        .w_full()
                        .flex_col()
                        .gap_2()
                        .child(weight_selector(
                            query,
                            "prefs.main_weight",
                            |p| p.font_weight,
                            |p, v| p.font_weight = v,
                        ))
                        .child(weight_selector(
                            query,
                            "prefs.bold_weight",
                            |p| p.bold_font_weight,
                            |p, v| p.bold_font_weight = v,
                        ))
                        .child(weight_note())
                        .child(fallback_font_row(query))
                }))
                .child(secondary_button(tr("prefs.restore"), || {
                    store::edit_pref(|p| {
                        let defaults = IdePreferences::default();
                        p.editor_font.clear();
                        p.fallback_font.clear();
                        p.font_size = defaults.font_size;
                        p.line_height_percent = defaults.line_height_percent;
                        p.font_weight = defaults.font_weight;
                        p.bold_font_weight = defaults.bold_font_weight;
                        p.ligatures = defaults.ligatures;
                    })
                })),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(360.))
                .flex_col()
                .border_l_1()
                .border_color(|| theme().border)
                .child(each(
                    || {
                        vec![store::draft_pref(|p| {
                            (
                                p.editor_font.clone(),
                                p.fallback_font.clone(),
                                p.font_size,
                                p.line_height_percent,
                                p.ligatures,
                                p.font_weight,
                                p.bold_font_weight,
                            )
                        })]
                    },
                    |x| x.clone(),
                    move |_, _| preview(),
                ))
                .child(
                    text_field()
                        .w_full()
                        .test_id("font-preview")
                        .placeholder(tr_string("prefs.preview"))
                        .value(move || sample.get())
                        .on_change(move |v: &str| sample.set(v.into())),
                ),
        )
}

fn git(query: Signal<String>) -> View {
    let label = |s| match s {
        PullStrategy::Configured => "prefs.configured",
        PullStrategy::Merge => "prefs.merge",
        PullStrategy::Rebase => "prefs.rebase",
        PullStrategy::FastForward => "prefs.ff",
    };
    let choices = [
        PullStrategy::Configured,
        PullStrategy::FastForward,
        PullStrategy::Merge,
        PullStrategy::Rebase,
    ];
    let git_mod = move || store::draft_pref(|p| p.git.clone()) != store::preferences().git;
    let pull_mod = move || store::draft_pref(|p| p.pull) != store::preferences().pull;
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(decorated_row(
            query,
            "prefs.git_path",
            git_mod,
            || {
                let saved = store::preferences().git;
                store::edit_pref(|p| p.git = saved);
            },
            field_row(
                Lucide::GitBranch,
                "prefs.git_path",
                "git".to_owned(),
                PathPickerKind::File,
                || store::draft_pref(|p| p.git.clone()),
                |v| store::edit_pref(|p| p.git = v),
            ),
        ))
        .child(decorated_row(
            query,
            "prefs.pull",
            pull_mod,
            || {
                let saved = store::preferences().pull;
                store::edit_pref(|p| p.pull = saved);
            },
            settings_row(
                "prefs.pull",
                config_menu(
                    Lucide::GitBranch,
                    move || tr(label(store::draft_pref(|p| p.pull)))(),
                    || px(320.),
                    choices
                        .into_iter()
                        .map(|s| {
                            menu_action(tr(label(s)), move || store::edit_pref(|p| p.pull = s))
                                .into_element()
                        })
                        .collect(),
                ),
            ),
        ))
}

fn terminal(query: Signal<String>) -> View {
    let draft = quality::environment();
    let invalid = move || draft.with(|d| !d.valid());
    let show_invalid = move || {
        draft.with(|d| {
            (!d.key.is_empty() || !d.value.is_empty() || d.original.is_some()) && !d.valid()
        })
    };
    let shell_mod = move || {
        store::draft_pref(|p| p.terminal_shell.clone()) != store::preferences().terminal_shell
    };
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(decorated_row(
            query,
            "prefs.shell",
            shell_mod,
            || {
                let saved = store::preferences().terminal_shell;
                store::edit_pref(|p| p.terminal_shell = saved);
            },
            field_row(
                Lucide::Terminal,
                "prefs.shell",
                String::new(),
                PathPickerKind::File,
                || store::draft_pref(|p| p.terminal_shell.clone()),
                |v| store::edit_pref(|p| p.terminal_shell = v),
            ),
        ))
        .child(decorated_row(
            query,
            "prefs.external_terminal",
            || {
                store::draft_pref(|p| p.external_terminal.clone())
                    != store::preferences().external_terminal
            },
            || {
                let saved = store::preferences().external_terminal;
                store::edit_pref(|p| p.external_terminal = saved);
            },
            field_row(
                Lucide::Terminal,
                "prefs.external_terminal",
                String::new(),
                PathPickerKind::File,
                || store::draft_pref(|p| p.external_terminal.clone()),
                |value| store::edit_pref(|p| p.external_terminal = value),
            ),
        ))
        .child(highlight(
            query,
            "prefs.env",
            text(tr("prefs.env")).font_weight(FontWeight::MEDIUM),
        ))
        .child(
            text(tr("prefs.env_hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(each(
            || store::draft_pref(|p| p.terminal_env.keys().cloned().collect::<Vec<_>>()),
            |v| v.clone(),
            move |k, _| {
                let name = k.get_untracked();
                let edit = name.clone();
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(text(name.clone()).flex_1().min_w(px(0.)).truncate())
                    .child(
                        text(move || {
                            store::draft_pref(|p| {
                                p.terminal_env.get(&k.get()).cloned().unwrap_or_default()
                            })
                        })
                        .flex_1()
                        .min_w(px(0.))
                        .truncate(),
                    )
                    .child(secondary_button(tr("prefs.edit"), move || {
                        let value = store::draft_pref(|p| {
                            p.terminal_env.get(&edit).cloned().unwrap_or_default()
                        });
                        draft.set(quality::Environment {
                            key: edit.clone(),
                            original: Some((edit.clone(), value.clone())),
                            value,
                        });
                    }))
                    .child(secondary_button(tr("modals.delete"), move || {
                        if draft.with_untracked(|d| {
                            d.original.as_ref().is_some_and(|(k, _)| k == &name)
                        }) {
                            draft.set(Default::default());
                        }
                        store::edit_pref(|p| {
                            p.terminal_env.remove(&name);
                        })
                    }))
            },
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .test_id("prefs-env-name")
                        .placeholder(tr_string("prefs.name"))
                        .value(move || draft.with(|d| d.key.clone()))
                        .on_submit(|_: &str| quality::stage_terminal())
                        .on_change(move |v: &str| draft.update(|d| d.key = v.into())),
                )
                .child(
                    text_field()
                        .flex_1()
                        .test_id("prefs-env-value")
                        .placeholder(tr_string("prefs.value"))
                        .value(move || draft.with(|d| d.value.clone()))
                        .on_submit(|_: &str| quality::stage_terminal())
                        .on_change(move |v: &str| draft.update(|d| d.value = v.into())),
                )
                .child(
                    secondary_button(tr("prefs.add"), quality::stage_terminal)
                        .test_id("prefs-env-add")
                        .disabled(invalid)
                        .style_when(invalid, |s| s.opacity(0.45)),
                ),
        )
        .child(when(show_invalid, || {
            text(tr("prefs.env_invalid"))
                .test_id("prefs-env-invalid")
                .text_size(px(12.))
                .text_color(|| theme().destructive)
        }))
}

fn languages(query: Signal<String>) -> View {
    use PathPickerKind::*;
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(highlight(
            query,
            "prefs.cj",
            field_row(
                Lucide::Folder,
                "prefs.cj",
                String::new(),
                Folder,
                store::draft_cangjie_home,
                store::set_draft_cangjie_home,
            ),
        ))
        .child(highlight(
            query,
            "prefs.cargo",
            field_row(
                Lucide::Folder,
                "prefs.cargo",
                String::new(),
                Folder,
                store::draft_cargo_home,
                store::set_draft_cargo_home,
            ),
        ))
        .child(highlight(
            query,
            "prefs.ndk",
            field_row(
                Lucide::Folder,
                "prefs.ndk",
                String::new(),
                Folder,
                store::draft_ndk_path,
                store::set_draft_ndk_path,
            ),
        ))
        .child(highlight(
            query,
            "prefs.cmake",
            field_row(
                Lucide::Code,
                "prefs.cmake",
                String::new(),
                File,
                store::draft_cmake,
                store::set_draft_cmake,
            ),
        ))
        .child(highlight(
            query,
            "prefs.clangd",
            field_row(
                Lucide::Code,
                "prefs.clangd",
                String::new(),
                File,
                store::draft_clangd,
                store::set_draft_clangd,
            ),
        ))
        .child(
            view()
                .w_full()
                .pt_2()
                .flex_row()
                .items_center()
                .gap_2()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("settings.ohpm_moved_hint"))
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(secondary_button(tr("welcome.toolchain_title"), || {
                    store::select_settings_page(SettingsPage::Toolchains)
                })),
        )
}

fn agc_controls(query: Signal<String>) -> impl IntoElement {
    let get = || store::draft_pref(|p| p.agc_cli.clone());
    let set = |path: String| store::set_draft_agc(path, false);
    let field = decorated_row(
        query,
        "agc.path",
        store::agc_changed,
        move || set(store::preferences().agc_cli),
        settings_row(
            "agc.path",
            view()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w(px(0.))
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .test_id("agc.path")
                        .placeholder(tr_string("agc.fallback"))
                        .value(get)
                        .on_change(move |v: &str| set(v.to_owned())),
                )
                .child(
                    secondary_button(tr("interaction.browse_label"), move || {
                        open_field_picker(
                            PathPickerKind::File,
                            nsh_core::t!("agc.path"),
                            get(),
                            |path| store::set_draft_agc(path, true),
                        )
                    })
                    .test_id("agc.browse"),
                ),
        ),
    );
    let status = || {
        let services = app_services();
        let Some(adapter) = services.build.agc_adapter() else {
            return nsh_core::t!("agc.desktop");
        };
        let value = store::draft_pref(|p| p.agc_cli.clone());
        if store::agc_changed() {
            return if value.is_empty() {
                nsh_core::t!("agc.reset")
            } else if adapter
                .validate(&value, &store::current_project_root())
                .is_ok()
            {
                nsh_core::t!("agc.valid")
            } else {
                nsh_core::t!("agc.invalid")
            };
        }
        if let Some(path) = adapter.active_path() {
            format!("{} {}", nsh_core::t!("agc.active"), path.display())
        } else if value.is_empty() {
            nsh_core::t!("agc.hint")
        } else {
            nsh_core::t!("agc.invalid")
        }
    };
    group(
        "agc.group",
        view().w_full().flex_col().gap_1().child(field).child(
            text(status)
                .test_id("agc.status")
                .text_size(px(12.))
                .w_full()
                .text_color(|| theme().muted_foreground),
        ),
    )
}

fn build_page(query: Signal<String>) -> View {
    view()
        .w_full()
        .flex_col()
        .gap_4()
        .child(when(
            || app_services().build.agc_adapter().is_some(),
            move || agc_controls(query),
        ))
        .child(highlight(
            query,
            "hvigor.backend",
            group(
                "hvigor.backend",
                view().flex_row().gap_2().children(
                    [
                        (open_deveco_core::BuildBackend::Arkdown, "Arkdown"),
                        (open_deveco_core::BuildBackend::Hvigor, "Hvigor (hvigorw)"),
                    ]
                    .map(|(backend, label)| {
                        crate::controls::scope_chip(
                            label,
                            move || store::draft_backend() == backend,
                            move || store::set_draft_backend(backend),
                        )
                        .into_element()
                    }),
                ),
            ),
        ))
        .child(highlight(
            query,
            "hvigor.daemon",
            crate::controls::option_checkbox(
                "hvigor.daemon",
                store::hvigor_daemon_enabled,
                store::set_hvigor_daemon_enabled,
            ),
        ))
        .child(highlight(
            query,
            "run_config.cache",
            option_checkbox(
                "run_config.cache",
                store::build_cache,
                store::set_build_cache,
            ),
        ))
        .child(highlight(
            query,
            "run_config.jobs",
            settings_row(
                "run_config.jobs",
                config_menu(
                    Lucide::Cpu,
                    store::build_jobs,
                    || px(164.),
                    [0, 1, 2, 4, 6, 8, 12, 16, 24, 32]
                        .map(|n| {
                            menu_action(
                                move || -> SharedString {
                                    if n == 0 {
                                        nsh_core::t!("run_config.auto")
                                    } else {
                                        n.to_string()
                                    }
                                    .into()
                                },
                                move || store::set_build_jobs(n),
                            )
                            .into_element()
                        })
                        .into_iter()
                        .collect(),
                ),
            ),
        ))
        .child(
            view()
                .w_full()
                .pt_2()
                .flex_row()
                .items_center()
                .gap_2()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("settings.sdk_moved_hint"))
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(secondary_button(tr("welcome.toolchain_title"), || {
                    store::select_settings_page(SettingsPage::Toolchains)
                })),
        )
}

fn inspection_scope_legend() -> View {
    let project_open = quality::has_project();
    let line = |title: &'static str, desc: &'static str, active: bool| {
        view()
            .w_full()
            .flex_row()
            .items_start()
            .gap_2()
            .child(
                view()
                    .w(px(6.))
                    .h(px(6.))
                    .mt(px(5.))
                    .rounded(px(3.))
                    .bg(move || {
                        if active {
                            theme().primary
                        } else {
                            theme().border
                        }
                    }),
            )
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .flex_col()
                    .gap_1()
                    .child(
                        text(tr(title))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || {
                                if active {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
                    .child(
                        text(tr(desc))
                            .w_full()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground)
                            .whitespace_normal(),
                    ),
            )
    };
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .test_id("inspections.scope-legend")
        .child(line(
            "settings.inspections_global_scope_title",
            "settings.inspections_global_scope_desc",
            false,
        ))
        .child(line(
            "settings.inspections_new_project_scope_title",
            "settings.inspections_new_project_scope_desc",
            !project_open,
        ))
        .child(line(
            "settings.inspections_current_project_scope_title",
            if project_open {
                "settings.inspections_current_project_scope_desc"
            } else {
                "settings.inspections_current_project_scope_none"
            },
            project_open,
        ))
}

fn inspections() -> View {
    profiles::reset_transfer();
    let rules = quality::inspections();
    let docs = quality::rule_docs::docs();
    let selection = quality::rule_docs::selection();
    let rows = Rows::with_alignment(nsh_core::ScrollAlignment::Nearest);
    let narrow = signal(false);
    let scopes_open: Signal<bool> = signal(false);
    let panel = view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("settings.inspections_desc"))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(inspection_scope_legend())
        .child(
            text(tr("settings.inspections_scope_desc"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    if let Some(error) = rules.with_untracked(|d| d.error.clone()) {
        return panel.child(
            text(error)
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        );
    }
    // Global search selects a settings page. Only the page's own text query
    // and view-only filters narrow its rules. Keep each row mounted while its
    // values change.
    let query = signal(String::new());
    let filter = signal(filters::FilterState::default());
    // Groups start expanded. Search uses a separate collapsed set so clearing
    // the filter restores the expansion state from before the search.
    let collapsed = signal(std::collections::BTreeSet::<String>::new());
    let search_collapsed = signal(std::collections::BTreeSet::<String>::new());
    register_local_search(
        move || {
            filter.with_untracked(|state| state.is_active())
                || query.with_untracked(|value| !value.is_empty())
        },
        move || {
            filter.set(filters::FilterState::default());
            query.set(String::new());
        },
    );
    let expand_all = move || {
        if query.with_untracked(|value| !value.trim().is_empty()) {
            search_collapsed.set(std::collections::BTreeSet::new());
        } else {
            collapsed.set(std::collections::BTreeSet::new());
        }
    };
    let collapse_all = move || {
        let groups = rules.with_untracked(|draft| {
            draft
                .value
                .iter()
                .map(|rule| rule.group.clone())
                .collect::<std::collections::BTreeSet<_>>()
        });
        if query.with_untracked(|value| !value.trim().is_empty()) {
            search_collapsed.set(groups);
        } else {
            collapsed.set(groups);
        }
    };
    let rule_entries = rules.with_untracked(|d| {
        d.value
            .iter()
            .map(|rule| {
                (
                    rule.group.clone(),
                    rule.code.clone(),
                    filters::language_of(rule),
                )
            })
            .collect::<Vec<_>>()
    });
    let languages = rule_entries
        .iter()
        .map(|(_, _, language)| *language)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let list = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .style_when(move || !narrow.get(), |s| s.flex_1())
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pl_1()
                .child(view().flex_1())
                .child(
                    text(tr("interaction.severity"))
                        .w(px(140.))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("settings.inspection_highlighting"))
                        .w(px(155.))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            scroll()
                .test_id("inspections-list")
                .w_full()
                .min_w(px(0.))
                .max_h(px(440.))
                .child(dynamic(move || {
                    let scope_defs = quality::scopes::current();
                    let row_ctx = InspectionRowContext {
                        rules,
                        scope_defs: &scope_defs,
                        rows,
                        narrow,
                        selection,
                    };
                    let state = filter.get();
                    let needle = query.get().trim().to_lowercase();
                    let searching = !needle.is_empty();
                    let severities = state.has_severity_filter().then(|| {
                        rules.with(|d| d.value.iter().map(|rule| rule.severity).collect::<Vec<_>>())
                    });
                    let mut groups = std::collections::BTreeMap::<&str, Vec<(usize, &str)>>::new();
                    for (index, (group, code, language)) in rule_entries.iter().enumerate() {
                        if !state.accepts_language(*language) {
                            continue;
                        }
                        if let Some(severities) = &severities {
                            let Some(severity) = severities.get(index).copied() else {
                                continue;
                            };
                            if !state.accepts_severity(severity) {
                                continue;
                            }
                        }
                        if needle.is_empty()
                            || code.to_lowercase().contains(&needle)
                            || group.to_lowercase().contains(&needle)
                        {
                            groups
                                .entry(group.as_str())
                                .or_default()
                                .push((index, code.as_str()));
                        }
                    }
                    if groups.is_empty() {
                        return text(tr(if rule_entries.is_empty() {
                            "settings.inspections_unavailable"
                        } else {
                            "settings.inspections_empty"
                        }))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .into_element();
                    }
                    let mut container = view().w_full().flex_col().gap_3();
                    let mut rank = 0usize;
                    for (group_name, entries) in groups {
                        let open = if searching {
                            !search_collapsed.with(|items| items.contains(group_name))
                        } else {
                            !collapsed.with(|items| items.contains(group_name))
                        };
                        let group_key = group_name.to_owned();
                        let toggle_key = group_key.clone();
                        let toggle_state = if searching {
                            search_collapsed
                        } else {
                            collapsed
                        };
                        let disclosure: SharedString = format!(
                            "{} {}",
                            if open {
                                tr("settings.inspection_group_collapse")()
                            } else {
                                tr("settings.inspection_group_expand")()
                            },
                            group_name
                        )
                        .into();
                        let label_group = group_key.clone();
                        let state_group = group_key.clone();
                        let set_group = group_key.clone();
                        let header = view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                crate::controls::button()
                                    .test_id(&format!("inspection.group.toggle.{group_key}"))
                                    .size(px(22.))
                                    .rounded(px(4.))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(|| theme().accent))
                                    .accessibility_label(disclosure)
                                    .expanded(move || Some(open))
                                    .on_press(move || {
                                        toggle_state.update(|items| {
                                            if !items.remove(&toggle_key) {
                                                items.insert(toggle_key.clone());
                                            }
                                        });
                                    })
                                    .child(lucide_icon(
                                        if open {
                                            Lucide::ChevronDown
                                        } else {
                                            Lucide::ChevronRight
                                        },
                                        13.,
                                        || color(theme().muted_foreground),
                                    )),
                            )
                            .child(
                                state_checkbox(
                                    move || SharedString::from(label_group.clone()),
                                    move || {
                                        rules
                                            .with(|draft| group_checked(&draft.value, &state_group))
                                    },
                                    || false,
                                    move |checked| {
                                        let current = rules.with_untracked(|draft| {
                                            group_checked(&draft.value, &set_group)
                                        });
                                        let enabled = if current == nsh_core::Checked::Mixed {
                                            true
                                        } else {
                                            checked
                                        };
                                        rules.update(|draft| {
                                            for rule in &mut draft.value {
                                                if rule.group == set_group {
                                                    rule.enabled = enabled;
                                                }
                                            }
                                        });
                                    },
                                )
                                .test_id(&format!("inspection.group.checkbox.{group_key}")),
                            );
                        let mut card = view()
                            .w_full()
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .rounded(move || theme().radius)
                            .bg(move || theme().card)
                            .border_1()
                            .border_color(move || theme().border)
                            .child(header);
                        if open {
                            for (idx, code) in entries {
                                card = card.child(inspection_rule(
                                    row_ctx,
                                    idx,
                                    code,
                                    scopes_open,
                                    rank,
                                ));
                                rank += 1;
                            }
                        }
                        container = container.child(card);
                    }
                    container.into_element()
                })),
        );
    let details = view()
        .w_full()
        .min_w(px(0.))
        .style_when(move || !narrow.get(), |s| s.w(px(300.)).flex_shrink_0())
        .child(
            scroll()
                .test_id("inspections.details")
                .w_full()
                .min_w(px(0.))
                .max_h(px(440.))
                .child(dynamic(move || rule_details(docs, selection))),
        );
    let panel = panel
        .child(profiles::bar(rules))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(filters::menu(filter, query, &languages))
                .child(
                    view().flex_1().min_w(px(0.)).child(
                        text_field()
                            .w_full()
                            .test_id("inspections-filter")
                            .placeholder(tr_string("settings.inspections_filter"))
                            .value(move || query.get())
                            .on_change(move |v: &str| {
                                query.set(v.to_owned());
                                search_collapsed.set(std::collections::BTreeSet::new());
                            }),
                    ),
                )
                .child(
                    secondary_button(tr("settings.inspections_expand_all"), expand_all)
                        .test_id("inspections.expand-all"),
                )
                .child(
                    secondary_button(tr("settings.inspections_collapse_all"), collapse_all)
                        .test_id("inspections.collapse-all"),
                ),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_start()
                .gap_3()
                .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width.0 < 600.))
                .style_when(move || narrow.get(), |s| s.flex_col())
                .child(list)
                .child(details),
        )
        .child(profiles::policy(rules))
        .child(scopes::dialog(scopes_open));
    if quality::has_project() {
        panel
    } else {
        panel.child(
            view()
                .w_full()
                .pt_3()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("settings.inspections_new_project_hint"))
                        .w_full()
                        .test_id("inspections.new-project-hint")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .whitespace_normal(),
                ),
        )
    }
}

fn rule_details(
    docs: Signal<quality::rule_docs::RuleDocs>,
    selection: Signal<quality::rule_docs::RuleSelection>,
) -> AnyElement {
    let docs_state = docs.get();
    let selected = selection.with(|s| s.0.clone());
    let mut body = view()
        .w_full()
        .min_w(px(0.))
        .p_3()
        .flex_col()
        .gap_2()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(
            text(tr("settings.inspections_details_title"))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
    let Some(code) = selected else {
        return body
            .child(
                text(tr("settings.inspections_details_hint"))
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .whitespace_normal(),
            )
            .into_element();
    };
    if let Some(doc) = docs_state
        .items
        .iter()
        .find(|doc| doc.matches_code(&code))
        .cloned()
    {
        return body
            .child(crate::controls::rule_docs::rule_documentation(
                doc,
                "inspections.details",
            ))
            .into_element();
    }
    body = body
        .child(
            text(SharedString::from(code))
                .w_full()
                .font_family("monospace")
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .whitespace_normal(),
        )
        .child(
            text(tr("code_linter.docs_unavailable"))
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    if let Some(error) = docs_state.error.clone() {
        body = body.child(
            text(error)
                .w_full()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    }
    body.into_element()
}

fn group_checked(rules: &[LintRuleInfo], group: &str) -> nsh_core::Checked {
    use nsh_core::Checked;
    let (mut total, mut enabled) = (0usize, 0usize);
    for rule in rules.iter().filter(|rule| rule.group == group) {
        total += 1;
        if rule.enabled {
            enabled += 1;
        }
    }
    if enabled == 0 {
        Checked::False
    } else if enabled == total {
        Checked::True
    } else {
        Checked::Mixed
    }
}

fn highlight_label(style: open_deveco_core::EditorHighlightStyle) -> SharedString {
    use open_deveco_core::EditorHighlightStyle::*;
    tr(match style {
        Default => "settings.inspection_highlight_default",
        Error => "interaction.error",
        Warning => "interaction.warning",
        Information => "interaction.info",
        Hint => "settings.inspection_hint",
        None => "settings.inspection_highlight_none",
    })()
}

fn selected_rule_severity(
    rules: Signal<quality::Draft<Vec<LintRuleInfo>>>,
    index: usize,
) -> Option<open_deveco_core::DiagnosticSeverity> {
    let selection = quality::scopes::selected(index);
    rules.with(|d| {
        let rule = d.value.get(index)?;
        match selection {
            quality::scopes::RuleScopeSelection::All => Some(rule.severity),
            quality::scopes::RuleScopeSelection::Patterns(files) => Some(
                rule.scopes
                    .iter()
                    .find(|scope| scope.files == files)
                    .map(|scope| {
                        if scope.enabled {
                            scope.severity
                        } else {
                            rule.severity
                        }
                    })
                    .unwrap_or(rule.severity),
            ),
        }
    })
}

fn rule_scope_label(index: usize) -> SharedString {
    match quality::scopes::selected(index) {
        quality::scopes::RuleScopeSelection::All => tr("settings.inspection_scope_all")(),
        quality::scopes::RuleScopeSelection::Patterns(files) => {
            scopes::scope_menu_label(&quality::scopes::current(), &files)
        }
    }
}

#[derive(Clone, Copy)]
struct InspectionRowContext<'a> {
    rules: Signal<quality::Draft<Vec<LintRuleInfo>>>,
    scope_defs: &'a [InspectionScope],
    rows: Rows,
    narrow: Signal<bool>,
    selection: Signal<quality::rule_docs::RuleSelection>,
}

fn inspection_rule(
    ctx: InspectionRowContext<'_>,
    index: usize,
    code: &str,
    scopes_open: Signal<bool>,
    rank: usize,
) -> View {
    let InspectionRowContext {
        rules,
        scope_defs,
        rows,
        narrow,
        selection,
    } = ctx;
    use open_deveco_core::DiagnosticSeverity::*;
    use open_deveco_core::EditorHighlightStyle;
    let levels = [
        (Error, "interaction.error"),
        (Warning, "interaction.warning"),
        (Information, "interaction.info"),
        (Hint, "settings.inspection_hint"),
    ];
    let rule_code: SharedString = code.to_owned().into();
    let checkbox_code = rule_code.clone();
    let severity_code = rule_code.clone();
    let highlight_code = rule_code.clone();
    let highlight = computed(move || quality::highlight_style(&highlight_code));
    let active = {
        let code = code.to_owned();
        computed(move || selection.with(|s| s.0.as_deref() == Some(code.as_str())))
    };
    let anchor = element_ref();
    let focused = signal(false);
    let focus_code = code.to_owned();
    anchor.on_focus_in(move || {
        focused.set(true);
        quality::rule_docs::select(&focus_code);
    });
    anchor.on_focus_out(move || focused.set(false));
    rows.bind(move || rank, 1, anchor, || None, || {});
    let key_code = code.to_owned();
    effect(move || {
        if !focused.get() {
            return;
        }
        for key in ["enter", "space"] {
            let select_code = key_code.clone();
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    for_focus: true,
                    ..Default::default()
                },
                move |_| quality::rule_docs::select(&select_code),
            );
        }
    });
    let press_code = code.to_owned();
    let option_code = code.to_owned();
    let rule_scopes = rules.with_untracked(|d| {
        d.value
            .get(index)
            .map(|rule| rule.scopes.clone())
            .unwrap_or_default()
    });
    let choices = scopes::scope_choices(scope_defs, &rule_scopes);
    let mut scope_items: Vec<AnyElement> = Vec::new();
    scope_items.push(
        crate::controls::icon_menu_radio_action(
            move || quality::scopes::selected(index) == quality::scopes::RuleScopeSelection::All,
            tr("settings.inspection_scope_all"),
            move || quality::scopes::select(index, quality::scopes::RuleScopeSelection::All),
        )
        .into_element(),
    );
    for (files, label) in choices {
        let checked_files = files.clone();
        scope_items.push(
            crate::controls::icon_menu_radio_action(
                move || {
                    quality::scopes::selected(index)
                        == quality::scopes::RuleScopeSelection::Patterns(checked_files.clone())
                },
                move || label.clone(),
                move || {
                    quality::scopes::select(
                        index,
                        quality::scopes::RuleScopeSelection::Patterns(files.clone()),
                    )
                },
            )
            .into_element(),
        );
    }
    scope_items.push(crate::controls::menu_divider().into_element());
    scope_items.push(
        crate::controls::menu_action(tr("settings.inspection_scope_edit"), move || {
            scopes::open_dialog(scopes_open);
        })
        .into_element(),
    );
    scope_items.push(
        crate::controls::menu_action(tr("settings.inspection_scope_manage"), move || {
            scopes::open_dialog(scopes_open);
        })
        .into_element(),
    );
    scope_items.push(
        crate::controls::menu_action(tr("settings.inspection_scope_remove"), move || {
            let quality::scopes::RuleScopeSelection::Patterns(files) =
                quality::scopes::selected(index)
            else {
                return;
            };
            rules.update(|d| {
                if let Some(rule) = d.value.get_mut(index) {
                    rule.scopes.retain(|scope| scope.files != files);
                }
            });
        })
        .disabled(move || {
            let quality::scopes::RuleScopeSelection::Patterns(files) =
                quality::scopes::selected(index)
            else {
                return true;
            };
            rules.with(|d| {
                d.value
                    .get(index)
                    .is_none_or(|rule| !rule.scopes.iter().any(|scope| scope.files == files))
            })
        })
        .into_element(),
    );
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
        .pl_1()
        .rounded(px(4.))
        .style_when(move || narrow.get(), |s| s.flex_wrap())
        .style_when(move || active.get(), |s| s.bg(|| theme().sidebar_accent))
        .border_l(px(2.))
        .border_color(move || {
            if highlight.get() != EditorHighlightStyle::Default
                || rules.with(|d| {
                    d.value.get(index).is_some_and(|r| {
                        r.enabled != r.default_enabled
                            || r.severity != r.default_severity
                            || !r.scopes.is_empty()
                    })
                })
            {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_1()
                .min_w(px(180.))
                .child(
                    crate::controls::indicator_checkbox(
                        move || checkbox_code.clone(),
                        move || rules.with(|d| d.value.get(index).is_some_and(|r| r.enabled)),
                        move |checked| {
                            rules.update(|d| {
                                if let Some(rule) = d.value.get_mut(index) {
                                    rule.enabled = checked;
                                }
                            })
                        },
                    )
                    .test_id("inspection.enable"),
                )
                .child(
                    view()
                        .element_ref(&anchor)
                        .test_id("inspection.rule")
                        .role(AccessibilityRole::Option)
                        .accessible(true)
                        .label(SharedString::from(option_code))
                        .accessibility_state(move || AccessibilityState {
                            selected: active.get(),
                            ..Default::default()
                        })
                        .focusable(true)
                        .cursor_pointer()
                        .flex_1()
                        .min_w(px(100.))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .py_1()
                        .rounded(px(4.))
                        .hover(|s| s.bg(|| theme().accent.opacity(0.65)))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press_down(move || anchor.focus())
                        .on_press(move || quality::rule_docs::select(&press_code))
                        .child(
                            text(rule_code.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .font_family("monospace")
                                .text_size(px(12.5))
                                .text_color(|| theme().foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_col()
                .items_start()
                .child(
                    text(tr("settings.inspection_scope_label"))
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(config_menu_with_test_id(
                    Lucide::ListFilter,
                    move || rule_scope_label(index),
                    || px(150.),
                    Some("inspection.scope"),
                    scope_items,
                )),
        )
        .child(
            view()
                .flex_col()
                .items_start()
                .child(
                    text(tr("settings.inspection_severity_label"))
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(config_menu_with_test_id(
                    Lucide::TriangleExclamationPoint,
                    move || {
                        let severity = selected_rule_severity(rules, index);
                        levels
                            .into_iter()
                            .find(|(level, _)| Some(*level) == severity)
                            .map(|(_, key)| tr(key)())
                            .unwrap_or_default()
                    },
                    || px(155.),
                    Some("inspection.severity"),
                    levels
                        .into_iter()
                        .map(move |(level, key)| {
                            let severity_code = severity_code.clone();
                            crate::controls::icon_menu_radio_action(
                                move || selected_rule_severity(rules, index) == Some(level),
                                tr(key),
                                move || {
                                    let selection = quality::scopes::selected(index);
                                    let definitions = quality::scopes::current();
                                    rules.update(|d| {
                                        if let Some(rule) = d.value.get_mut(index) {
                                            match selection {
                                                quality::scopes::RuleScopeSelection::All => {
                                                    rule.severity = level;
                                                    rule.enabled = true;
                                                }
                                                quality::scopes::RuleScopeSelection::Patterns(
                                                    files,
                                                ) => {
                                                    if let Some(scope) = rule
                                                        .scopes
                                                        .iter_mut()
                                                        .find(|s| s.files == files)
                                                    {
                                                        scope.severity = level;
                                                        scope.enabled = true;
                                                    } else {
                                                        rule.scopes.push(LintRuleScope {
                                                            files,
                                                            enabled: true,
                                                            severity: level,
                                                        });
                                                    }
                                                    quality::scopes::sort_rule_scopes(
                                                        rule,
                                                        &definitions,
                                                    );
                                                }
                                            }
                                        }
                                    });
                                    // Changing severity returns editor rendering to
                                    // follow the rule's new diagnostic level.
                                    quality::set_highlight_style(
                                        &severity_code,
                                        EditorHighlightStyle::Default,
                                    );
                                },
                            )
                            .into_element()
                        })
                        .collect(),
                )),
        )
        .child(config_menu_labelled(
            Lucide::Highlighter,
            move || highlight_label(highlight.get()),
            || tr("settings.inspection_highlighting")(),
            || px(170.),
            EditorHighlightStyle::ALL
                .into_iter()
                .map(move |style| {
                    let code = rule_code.clone();
                    crate::controls::icon_menu_radio_action(
                        move || highlight.get() == style,
                        highlight_label(style),
                        move || quality::set_highlight_style(&code, style),
                    )
                    .into_element()
                })
                .collect(),
        ))
}

pub(super) fn controls(p: SettingsPage, query: Signal<String>) -> View {
    use SettingsPage::*;
    match p {
        Editor => editor(query),
        ActionsOnSave => actions_on_save(query),
        Font => font(query),
        Inspections => inspections(),
        Git => git(query),
        Terminal => terminal(query),
        Languages => languages(query),
        Network => view().w_full().flex_col().gap_2().child(field(
            query,
            "prefs.proxy",
            |p| p.http_proxy.clone(),
            |p, v| p.http_proxy = v,
        )),
        Build => build_page(query),
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, DiagnosticSeverity, LanguageId, LintRuleDocumentation,
        LintRuleExample, LintRuleInfo, LspService,
    };
    use std::{
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    #[component]
    fn QualityFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::select_settings_page(SettingsPage::Editor);
        let query = signal("inspections".to_owned());
        let active = computed(store::settings_page);
        let mut tabs = view().w_full().flex_row();
        for (label, page) in [
            ("View editor", SettingsPage::Editor),
            ("View inspections", SettingsPage::Inspections),
            ("View terminal", SettingsPage::Terminal),
            ("View actions", SettingsPage::ActionsOnSave),
        ] {
            tabs = tabs.child(secondary_button(label, move || {
                store::select_settings_page(page)
            }));
        }
        view()
            .size_full()
            .flex_col()
            .child(tabs)
            .child(
                view()
                    .flex_row()
                    .child(secondary_button(
                        "Discard edits",
                        store::close_settings_modal,
                    ))
                    .child(secondary_button(
                        "Apply edits",
                        store::apply_toolchain_draft,
                    ))
                    .child(text(|| {
                        if store::settings_changed() {
                            "Unsaved"
                        } else {
                            "Saved"
                        }
                    }))
                    .child(text(|| {
                        format!("Spelling {}", store::preferences().spell_enabled)
                    }))
                    .child(text(profile_probe)),
            )
            .child(when(store::show_settings_modal, move || {
                dynamic(move || {
                    let page = active.get();
                    untracked(move || {
                        if page == SettingsPage::Inspections {
                            let draft = quality::inspections();
                            if draft.with_untracked(|d| d.error.is_some()) {
                                draft.update(|d| {
                                    d.error = None;
                                    d.value = vec![LintRuleInfo {
                                        code: "arkts-no-var".into(),
                                        group: "ArkTS".into(),
                                        enabled: true,
                                        severity: DiagnosticSeverity::Warning,
                                        default_enabled: true,
                                        default_severity: DiagnosticSeverity::Warning,
                                        scopes: Vec::new(),
                                    }];
                                });
                            }
                        }
                        controls(page, query)
                    })
                })
            }))
    }

    fn profile_probe() -> String {
        let root = store::current_project_root();
        let draft = store::draft_pref(|prefs| prefs.inspection_profiles.get(&root).cloned())
            .unwrap_or_default();
        let saved = store::preferences()
            .inspection_profiles
            .get(&root)
            .cloned()
            .unwrap_or_default();
        if draft.named.is_empty() && saved.named.is_empty() {
            return String::new();
        }
        let mobile = draft.named.get("Mobile");
        let rule = mobile
            .and_then(|rules| rules.get("arkts-no-var"))
            .map(|over| (over.enabled, over.severity));
        format!(
            "profile-probe mobile={} tablet={} active_mobile={} policy={} rule={:?} saved_mobile={} saved_tablet={}",
            draft.named.contains_key("Mobile"),
            draft.named.contains_key("Tablet"),
            draft.active == open_deveco_core::model::InspectionProfile::Named("Mobile".into()),
            draft.disable_new_rules(&draft.active),
            rule,
            saved.named.contains_key("Mobile"),
            saved.named.contains_key("Tablet"),
        )
    }

    fn fixture_at(width: f32, height: f32) -> Headless {
        Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(width), px(height)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<QualityFixture>())
        })
        .expect("Quality settings")
    }

    fn fixture() -> Headless {
        fixture_at(920., 1200.)
    }

    #[test]
    fn editor_drafts_survive_navigation_and_obey_apply_and_cancel() -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("id:spell.dictionary")?;
        ui.type_text("id:spell.dictionary", "ArkUI, DevEco")?;
        ui.type_text("id:copyright.author", "Studio")?;
        ui.press("Check spelling in comments and Markdown")?;
        ui.wait_for("Unsaved")?;
        ui.wait_for("Spelling true")?;
        ui.press("View terminal")?;
        ui.press("View editor")?;
        assert_eq!(
            ui.screen().input_text("id:spell.dictionary")?,
            Some("ArkUI, DevEco")
        );
        assert_eq!(
            ui.screen().input_text("id:copyright.author")?,
            Some("Studio")
        );
        ui.press("Discard edits")?;
        ui.press("View editor")?;
        ui.wait_for("Saved")?;
        assert_eq!(ui.screen().input_text("id:copyright.author")?, Some(""));
        assert_eq!(ui.screen().input_text("id:spell.dictionary")?, Some(""));
        ui.type_text("id:spell.dictionary", "ArkUI")?;
        ui.press("Check spelling in comments and Markdown")?;
        ui.press("Apply edits")?;
        ui.wait_for("Spelling false")?;
        ui.wait_for("Saved")?;
        ui.press("View terminal")?;
        ui.press("View editor")?;
        assert_eq!(
            ui.screen().input_text("id:spell.dictionary")?,
            Some("ArkUI")
        );
        Ok(())
    }

    #[test]
    fn accepted_word_modal_supports_enter_duplicates_escape_and_remove() -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("id:spell.add-word")?;
        assert!(!ui.screen().enabled("id:spell.remove-word")?);
        ui.press("id:spell.add-word")?;
        ui.wait_for("id:spell.word")?;
        assert!(!ui.screen().enabled("id:spell.confirm")?);
        ui.type_text("id:spell.word", "ArkUI\n")?;
        ui.wait_for_gone("id:spell.word", std::time::Duration::from_secs(1))?;
        assert_eq!(
            ui.screen().input_text("id:spell.dictionary")?,
            Some("ArkUI")
        );
        ui.press("id:spell.add-word")?;
        ui.type_text("id:spell.word", "arkui")?;
        ui.wait_for("This word is already in the dictionary.")?;
        assert!(!ui.screen().enabled("id:spell.confirm")?);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:spell.word", std::time::Duration::from_secs(1))?;
        ui.press("id:spell.remove-word")?;
        ui.wait_for("Saved")?;
        assert_eq!(ui.screen().input_text("id:spell.dictionary")?, Some(""));
        Ok(())
    }

    #[test]
    fn inspection_profile_picker_retains_edits_per_profile_and_escape_discards_the_child()
    -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")?;
        ui.press("Warning")?;
        ui.press("Information")?;
        ui.press("Project Default")?;
        ui.press("Default")?;
        ui.wait_for("Warning")?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Duplicate…")?;
        ui.wait_for("id:inspection.profile.name")?;
        ui.type_text("id:inspection.profile.name", "Default")?;
        ui.wait_for("Use a unique name of up to 100 characters.")?;
        ui.press_key("enter")?;
        ui.wait_for("id:inspection.profile.name")?;
        ui.press_key("escape")?;
        ui.wait_for_gone(
            "id:inspection.profile.name",
            std::time::Duration::from_secs(1),
        )?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Duplicate…")?;
        ui.wait_for("id:inspection.profile.name")?;
        ui.type_text("id:inspection.profile.name", "Mobile\n")?;
        ui.wait_for("Mobile")?;
        ui.press("Mobile")?;
        ui.press("Project Default")?;
        ui.wait_for("Information")?;
        ui.press("Discard edits")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")?;
        ui.wait_for("Warning")
    }

    #[test]
    fn copy_to_ide_dialog_explains_scope_prefills_name_and_cancels() -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Copy to IDE…")?;
        ui.wait_for("id:inspection.profile.name")?;
        ui.wait_for(
            "Saved in IDE settings and shared by all projects. The current project profile stays unchanged.",
        )?;
        assert_eq!(
            ui.screen().input_text("id:inspection.profile.name")?,
            Some("Project Default copy")
        );
        ui.clear("id:inspection.profile.name")?;
        ui.type_text("id:inspection.profile.name", "Default")?;
        ui.wait_for("Use a unique name of up to 100 characters.")?;
        ui.clear("id:inspection.profile.name")?;
        ui.type_text("id:inspection.profile.name", "Shared\n")?;
        ui.wait_for("Shared")?;
        ui.wait_for("Unsaved")?;
        ui.press("Shared")?;
        ui.wait_for("IDE")?;
        ui.wait_for("Project")?;
        ui.press("Project Default")?;
        ui.wait_for("Project Default")?;
        ui.press("Discard edits")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")
    }

    #[test]
    fn inspection_profile_restore_defaults_confirms_and_cancels_in_the_draft() -> Result<(), String>
    {
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("arkts-no-var")?;
        ui.press("Warning")?;
        ui.press("Error")?;
        ui.wait_for("Error")?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Restore Defaults")?;
        ui.wait_for("id:inspection.profile.confirm")?;
        ui.press_key("escape")?;
        ui.wait_for_gone(
            "id:inspection.profile.confirm",
            std::time::Duration::from_secs(1),
        )?;
        ui.wait_for("Error")?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Restore Defaults")?;
        ui.wait_for("id:inspection.profile.confirm")?;
        ui.press("id:inspection.profile.confirm")?;
        ui.wait_for_gone(
            "id:inspection.profile.confirm",
            std::time::Duration::from_secs(1),
        )?;
        ui.wait_for("Warning")?;
        ui.press("Discard edits")?;
        ui.wait_for("Saved")?;
        ui.press("View inspections")?;
        ui.wait_for("Warning")
    }

    #[test]
    fn inspections_policy_checkbox_is_per_profile_and_discards_with_cancel() -> Result<(), String> {
        let checked = |ui: &Headless| -> Result<bool, String> {
            Ok(ui
                .screen()
                .accessibility_state("id:inspections.disable-new")?
                .checked
                == Some(nsh_core::Checked::True))
        };
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections.disable-new")?;
        assert!(!checked(&ui)?);
        ui.press("id:inspections.disable-new")?;
        assert!(checked(&ui)?);
        ui.wait_for("Unsaved")?;
        ui.press("Project Default")?;
        ui.press("Default")?;
        ui.wait_for("Default")?;
        assert!(!checked(&ui)?);
        ui.press("id:inspections.disable-new")?;
        assert!(checked(&ui)?);
        ui.press("Default")?;
        ui.press("Project Default")?;
        ui.wait_for("Project Default")?;
        assert!(checked(&ui)?);
        ui.press("Discard edits")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")?;
        ui.wait_for("id:inspections.disable-new")?;
        assert!(!checked(&ui)?);
        ui.press("Project Default")?;
        ui.press("Default")?;
        ui.wait_for("Default")?;
        assert!(!checked(&ui)?);
        Ok(())
    }

    #[test]
    fn inspection_profile_import_previews_conflicts_unknown_rules_errors_and_cancels()
    -> Result<(), String> {
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        let source = folder.path().join("mobile.json");
        let mut overrides = open_deveco_core::model::InspectionOverrides::new();
        overrides.insert(
            "arkts-no-var".into(),
            open_deveco_core::model::InspectionRuleOverride {
                enabled: false,
                severity: DiagnosticSeverity::Error,
                scopes: Vec::new(),
            },
        );
        overrides.insert(
            "arkts-future".into(),
            open_deveco_core::model::InspectionRuleOverride {
                enabled: true,
                severity: DiagnosticSeverity::Warning,
                scopes: Vec::new(),
            },
        );
        let document =
            open_deveco_core::InspectionProfileDocument::from_overrides("Mobile", true, &overrides);
        std::fs::write(
            &source,
            document.to_json().map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let invalid = folder.path().join("broken.json");
        std::fs::write(
            &invalid,
            r#"{"format":"open-deveco-inspection-profile","version":1,"name":"Broken","rules":[]}"#,
        )
        .map_err(|error| error.to_string())?;

        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections.disable-new")?;

        // A valid file opens a preview with source, rules, unknown rules and policy.
        ui.on_pick_paths(vec![source.clone()])?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Import Profile…")?;
        ui.wait_for("id:inspection.profile.import.name")?;
        ui.wait_for("Unknown rules (1)")?;
        ui.wait_for("arkts-future")?;
        ui.wait_for("2 rule override(s)")?;
        ui.wait_for("New rules start disabled in this profile.")?;
        assert_eq!(
            ui.screen()
                .input_text("id:inspection.profile.import.name")?,
            Some("Mobile")
        );
        ui.press("id:inspection.profile.import.confirm")?;
        ui.wait_for_gone(
            "id:inspection.profile.import.name",
            std::time::Duration::from_secs(2),
        )?;
        ui.wait_for("Unsaved")?;
        let imported = "profile-probe mobile=true tablet=false active_mobile=true policy=true rule=Some((false, Error)) saved_mobile=false saved_tablet=false";
        ui.wait_until(
            "imported profile draft",
            std::time::Duration::from_secs(2),
            |screen| screen.texts().iter().any(|text| text.contains(imported)),
        )?;

        // Importing the same name reports the conflict and cannot overwrite it.
        ui.on_pick_paths(vec![source.clone()])?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Import Profile…")?;
        ui.wait_for("id:inspection.profile.import.name")?;
        ui.wait_for("A profile with this name already exists in this project.")?;
        assert!(
            !ui.screen()
                .enabled("id:inspection.profile.import.confirm")?
        );
        ui.clear("id:inspection.profile.import.name")?;
        ui.type_text("id:inspection.profile.import.name", "Tablet")?;
        ui.wait_for_gone(
            "A profile with this name already exists in this project.",
            std::time::Duration::from_secs(1),
        )?;
        assert!(
            ui.screen()
                .enabled("id:inspection.profile.import.confirm")?
        );
        ui.press("id:inspection.profile.import.cancel")?;
        ui.wait_for_gone(
            "id:inspection.profile.import.name",
            std::time::Duration::from_secs(1),
        )?;
        let after_cancel = "profile-probe mobile=true tablet=false active_mobile=true policy=true rule=Some((false, Error)) saved_mobile=false saved_tablet=false";
        assert!(
            ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains(after_cancel))
        );

        // Format errors stay in a dismissible dialog and leave profiles untouched.
        ui.on_pick_paths(vec![invalid])?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Import Profile…")?;
        ui.wait_for("id:inspection.profile.import.error")?;
        ui.wait_for("Cannot import this inspection profile.")?;
        ui.press("id:inspection.profile.import.close")?;
        ui.wait_for_gone(
            "id:inspection.profile.import.error",
            std::time::Duration::from_secs(1),
        )?;
        assert!(
            ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains(after_cancel))
        );

        // Cancelling Settings discards the imported profile and its policy.
        ui.press("Discard edits")?;
        ui.wait_for("Saved")?;
        ui.press("View inspections")?;
        ui.wait_for("Project Default")?;
        ui.wait_until(
            "imported profile discarded",
            std::time::Duration::from_secs(2),
            |screen| {
                !screen
                    .texts()
                    .iter()
                    .any(|text| text.contains("mobile=true"))
            },
        )?;
        Ok(())
    }

    #[test]
    fn inspection_profile_export_writes_the_active_profile() -> Result<(), String> {
        let folder = tempfile::tempdir().map_err(|error| error.to_string())?;
        let target = folder.path().join("Project Default.json");
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections.disable-new")?;
        // The policy includes every known rule in the exported document.
        ui.press("id:inspections.disable-new")?;
        ui.wait_for("Unsaved")?;

        ui.on_pick_save_path(Some(target.clone()))?;
        ui.press("Manage Inspection Profiles")?;
        ui.press("Export Profile…")?;
        let path = target.clone();
        ui.wait_until(
            "inspection profile export",
            std::time::Duration::from_secs(2),
            move |_| path.exists(),
        )?;
        let exported = open_deveco_core::InspectionProfileDocument::parse_json(
            &std::fs::read_to_string(&target).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(exported.name, "Project Default");
        assert!(exported.disable_new_rules);
        assert_eq!(exported.rules.len(), 1);
        assert!(exported.rules["arkts-no-var"].enabled);
        assert_eq!(
            exported.rules["arkts-no-var"].severity,
            DiagnosticSeverity::Warning
        );
        Ok(())
    }

    #[test]
    fn inspections_search_uses_local_filter_and_keeps_both_extra_levels() -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("arkts-no-var")?;
        ui.type_text("id:inspections-filter", "missing")?;
        ui.wait_for("No matching inspection rules")?;
        ui.clear("id:inspections-filter")?;
        ui.wait_for("Warning")?;
        ui.press("Warning")?;
        ui.press("Information")?;
        ui.wait_for_gone("Hint", std::time::Duration::from_secs(2))?;
        ui.press("View terminal")?;
        ui.press("View inspections")?;
        ui.press("Information")?;
        ui.press("Hint")?;
        ui.wait_for_gone("Information", std::time::Duration::from_secs(2))?;
        ui.press("View editor")?;
        ui.press("View inspections")?;
        ui.wait_for("Hint")
    }

    #[test]
    fn inspection_filters_combine_with_query_clear_and_keep_settings_clean() -> Result<(), String> {
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let initial = vec![
            LintRuleInfo {
                code: "arkts-no-var".into(),
                group: "ArkTS".into(),
                enabled: true,
                severity: DiagnosticSeverity::Error,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Error,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "arkts-no-any".into(),
                group: "ArkTS".into(),
                enabled: true,
                severity: DiagnosticSeverity::Warning,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Warning,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "@hw-stylistic/component-name".into(),
                group: "Stylistic".into(),
                enabled: true,
                severity: DiagnosticSeverity::Information,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Information,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "arkts-hint-rule".into(),
                group: "ArkTS".into(),
                enabled: true,
                severity: DiagnosticSeverity::Hint,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Hint,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "@cppaudit/close-handle-scope".into(),
                group: "C/C++ Native".into(),
                enabled: true,
                severity: DiagnosticSeverity::Error,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Error,
                scopes: Vec::new(),
            },
            LintRuleInfo {
                code: "plugin-custom-rule".into(),
                group: "Plugin (demo)".into(),
                enabled: true,
                severity: DiagnosticSeverity::Warning,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Warning,
                scopes: Vec::new(),
            },
        ];
        let state = Arc::new(Mutex::new(initial));
        set_app_services(AppServices {
            lsp: Arc::new(RecordingPolicy(state)),
            ..old
        });
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("plugin-custom-rule")?;
        ui.wait_for("Saved")?;

        // Severity checkboxes narrow through an allow-list without touching
        // the rule draft; Weak Warning covers Information and Hint together.
        ui.press("id:inspections.filter")?;
        ui.wait_for("id:inspections.filter.error")?;
        ui.press("id:inspections.filter.error")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("@cppaudit/close-handle-scope")?;
        ui.wait_for_gone("arkts-no-any", std::time::Duration::from_secs(2))?;
        ui.wait_for_gone("arkts-hint-rule", std::time::Duration::from_secs(2))?;
        ui.wait_for_gone(
            "@hw-stylistic/component-name",
            std::time::Duration::from_secs(2),
        )?;

        ui.press("id:inspections.filter")?;
        ui.wait_for("id:inspections.filter.warning")?;
        ui.press("id:inspections.filter.warning")?;
        ui.wait_for("arkts-no-any")?;
        ui.wait_for("plugin-custom-rule")?;
        ui.wait_for_gone(
            "@hw-stylistic/component-name",
            std::time::Duration::from_secs(2),
        )?;

        // Language selection combines with the severity allow-list and names
        // the unknown-language bucket explicitly.
        ui.press("id:inspections.filter")?;
        ui.wait_for("id:inspections.filter.language")?;
        ui.press("id:inspections.filter.language")?;
        ui.wait_for("id:inspections.filter.language.arkts")?;
        ui.wait_for("id:inspections.filter.language.cpp")?;
        ui.wait_for("id:inspections.filter.language.unknown")?;
        ui.press("id:inspections.filter.language.arkts")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("arkts-no-any")?;
        ui.wait_for_gone(
            "@cppaudit/close-handle-scope",
            std::time::Duration::from_secs(2),
        )?;
        ui.wait_for_gone("plugin-custom-rule", std::time::Duration::from_secs(2))?;
        ui.wait_for("Saved")?;

        // The text query is applied on top of the severity and language filters.
        ui.type_text("id:inspections-filter", "no-any")?;
        ui.wait_for("arkts-no-any")?;
        ui.wait_for_gone("arkts-no-var", std::time::Duration::from_secs(2))?;
        ui.wait_for("Saved")?;

        // Clear restores every rule and clears the query without dirtying settings.
        ui.press("id:inspections.filter")?;
        ui.wait_for("id:inspections.filter.clear")?;
        ui.press("id:inspections.filter.clear")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("arkts-no-any")?;
        ui.wait_for("arkts-hint-rule")?;
        ui.wait_for("@hw-stylistic/component-name")?;
        ui.wait_for("@cppaudit/close-handle-scope")?;
        ui.wait_for("plugin-custom-rule")?;
        assert_eq!(ui.screen().input_text("id:inspections-filter")?, Some(""));
        ui.wait_for("Saved")?;
        Ok(())
    }

    #[test]
    fn inspection_highlighting_is_independent_from_severity_and_resets() -> Result<(), String> {
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("Highlighting in editor")?;
        // The default style follows severity; choosing Hint changes only the
        // editor rendering, leaving the Warning severity control untouched.
        ui.press("Default")?;
        ui.press("Hint")?;
        ui.wait_for("Hint")?;
        ui.wait_for("Warning")?;
        // Selecting a new severity restores the default highlight style.
        ui.press("Warning")?;
        ui.press("Error")?;
        ui.wait_for("Default")?;
        // Explicitly resetting the highlight style follows severity again.
        ui.press("Default")?;
        ui.press("Information")?;
        ui.wait_for("Information")?;
        ui.press("label:Highlighting in editor")?;
        ui.press("Default")?;
        ui.wait_for("Default")?;
        // Cancelling discards unsaved highlight changes.
        ui.press("label:Highlighting in editor")?;
        ui.press("Hint")?;
        ui.wait_for("Unsaved")?;
        ui.press("Discard edits")?;
        ui.wait_for("Saved")?;
        ui.press("View inspections")?;
        ui.wait_for("Warning")?;
        ui.wait_for("Default")
    }

    #[test]
    fn terminal_rejects_invalid_names_and_preserves_values_on_enter_and_apply() -> Result<(), String>
    {
        let mut ui = fixture();
        ui.wait_for("View terminal")?;
        ui.press("View terminal")?;
        ui.type_text("id:prefs-env-name", "1NAME\n")?;
        ui.wait_for("id:prefs-env-invalid")?;
        assert!(!ui.screen().enabled("id:prefs-env-add")?);
        ui.press("Apply edits")?;
        ui.wait_for("Unsaved")?;
        ui.clear("id:prefs-env-name")?;
        ui.type_text("id:prefs-env-name", "SDK_DIR")?;
        ui.type_text("id:prefs-env-value", "/path with spaces\n")?;
        ui.wait_for("SDK_DIR")?;
        ui.wait_for("/path with spaces")?;
        ui.press("Edit")?;
        ui.clear("id:prefs-env-value")?;
        ui.type_text("id:prefs-env-value", "/other dir")?;
        ui.press("Apply edits")?;
        ui.wait_for("Saved")?;
        ui.wait_for("/other dir")?;
        assert_eq!(ui.screen().input_text("id:prefs-env-value")?, Some(""));
        Ok(())
    }

    #[test]
    fn navigation_can_be_reset_and_reformat_scope_is_disabled_when_unchecked() -> Result<(), String>
    {
        let mut ui = fixture();
        ui.wait_for("Top")?;
        ui.press("Top")?;
        ui.press("Bottom")?;
        ui.wait_for_gone("Top", std::time::Duration::from_secs(1))?;
        ui.press("id:reset-navigation.bar")?;
        ui.wait_for("Top")?;
        ui.press("View actions")?;
        let scope = "id:save.reformat-scope";
        ui.wait_for(scope)?;
        assert!(!ui.screen().enabled(scope)?);
        ui.press("Reformat code")?;
        assert!(ui.screen().enabled(scope)?);
        ui.press("Whole file")?;
        ui.press("Changed lines")?;
        ui.wait_for_gone("Whole file", std::time::Duration::from_secs(2))?;
        ui.press("Reformat code")?;
        assert!(!ui.screen().enabled(scope)?);
        Ok(())
    }

    struct RecordingPolicy(Arc<Mutex<Vec<LintRuleInfo>>>);

    impl LspService for RecordingPolicy {
        fn name(&self) -> &'static str {
            "inspection scope fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn load_lint_rules(&self, _: &Path) -> CoreResult<Vec<LintRuleInfo>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save_lint_rules(&self, root: &Path, rules: &[LintRuleInfo]) -> CoreResult<PathBuf> {
            *self.0.lock().unwrap() = rules.to_vec();
            Ok(root.join("code-linter.json5"))
        }
    }

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[test]
    fn inspection_scope_override_apply_remove_and_cancel_follow_the_draft() -> Result<(), String> {
        let old = app_services();
        let _restore = RestoreServices(old.clone());
        let initial = vec![LintRuleInfo {
            code: "arkts-no-var".into(),
            group: "ArkTS".into(),
            enabled: true,
            severity: DiagnosticSeverity::Warning,
            default_enabled: true,
            default_severity: DiagnosticSeverity::Warning,
            scopes: Vec::new(),
        }];
        let state = Arc::new(Mutex::new(initial));
        set_app_services(AppServices {
            lsp: Arc::new(RecordingPolicy(state.clone())),
            ..old
        });
        let mut ui = fixture_at(920., 1800.);
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("In All Scopes")?;

        ui.press("In All Scopes")?;
        ui.press("Edit Scopes Order…")?;
        ui.wait_for("Scopes Order")?;
        ui.press("Add Scope")?;
        ui.wait_for("id:inspection.scope.name.0")?;
        ui.type_text("id:inspection.scope.name.0", "Tests")?;
        ui.type_text("id:inspection.scope.pattern.0", "tests/**")?;
        ui.press("id:inspection.scope.confirm")?;
        ui.wait_for_gone(
            "id:inspection.scope.name.0",
            std::time::Duration::from_secs(2),
        )?;

        ui.press("In All Scopes")?;
        ui.press("Tests")?;
        ui.wait_for("Warning")?;
        ui.press("Warning")?;
        ui.press("Error")?;
        ui.wait_for("Error")?;
        ui.press("Apply edits")?;
        ui.wait_for("Saved")?;
        let saved = state.lock().unwrap().clone();
        assert_eq!(saved[0].scopes.len(), 1);
        assert_eq!(saved[0].scopes[0].files, ["tests/**"]);
        assert_eq!(saved[0].scopes[0].severity, DiagnosticSeverity::Error);

        ui.press("Tests")?;
        ui.press("Remove Scope Override")?;
        ui.wait_for("Warning")?;
        ui.press("Apply edits")?;
        ui.wait_for("Saved")?;
        let removed = state.lock().unwrap().clone();
        assert!(removed[0].scopes.is_empty());
        assert_eq!(removed[0].severity, DiagnosticSeverity::Warning);

        ui.press("Warning")?;
        ui.press("Error")?;
        ui.wait_for("Error")?;
        ui.press("Discard edits")?;
        ui.wait_for("Saved")?;
        let cancelled = state.lock().unwrap().clone();
        assert!(cancelled[0].scopes.is_empty());
        Ok(())
    }
    struct DocServices {
        rules: Vec<LintRuleInfo>,
        docs: Vec<LintRuleDocumentation>,
    }

    impl LspService for DocServices {
        fn name(&self) -> &'static str {
            "inspection docs fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn load_lint_rules(&self, _: &Path) -> CoreResult<Vec<LintRuleInfo>> {
            Ok(self.rules.clone())
        }
        fn lint_rule_docs(&self) -> CoreResult<Vec<LintRuleDocumentation>> {
            Ok(self.docs.clone())
        }
    }

    fn doc_rule(code: &str, group: &str, enabled: bool) -> LintRuleInfo {
        LintRuleInfo {
            code: code.into(),
            group: group.into(),
            enabled,
            severity: DiagnosticSeverity::Warning,
            default_enabled: true,
            default_severity: DiagnosticSeverity::Warning,
            scopes: Vec::new(),
        }
    }

    fn rule_doc(
        code: &str,
        title: &str,
        description: &str,
        guidance: &str,
    ) -> LintRuleDocumentation {
        LintRuleDocumentation {
            code: code.into(),
            title: title.into(),
            group: "ArkTS".into(),
            default_severity: DiagnosticSeverity::Warning,
            description: description.into(),
            guidance: guidance.into(),
            configuration: format!("rules: {{\n  '{code}': 'warn',\n}}"),
            aliases: Vec::new(),
            documentation_url: Some("https://example.invalid/rule".into()),
            examples: vec![
                LintRuleExample {
                    compliant: false,
                    code: format!("bad({code})"),
                },
                LintRuleExample {
                    compliant: true,
                    code: format!("good({code})"),
                },
            ],
            fixable: true,
        }
    }

    fn install_docs_services(
        rules: Vec<LintRuleInfo>,
        docs: Vec<LintRuleDocumentation>,
    ) -> RestoreServices {
        let old = app_services();
        set_app_services(AppServices {
            lsp: Arc::new(DocServices { rules, docs }),
            ..old.clone()
        });
        RestoreServices(old)
    }

    #[test]
    fn inspections_select_row_by_keyboard_and_mouse_updating_docs_without_toggling_enable()
    -> Result<(), String> {
        let _restore = install_docs_services(
            vec![
                doc_rule("arkts-no-var", "ArkTS", true),
                doc_rule("@performance/prefer-array-literal", "Performance", true),
            ],
            vec![
                rule_doc(
                    "arkts-no-var",
                    "No var declarations",
                    "var declarations are function scoped.",
                    "Use let or const instead.",
                ),
                rule_doc(
                    "@performance/prefer-array-literal",
                    "Prefer array literal",
                    "new Array is less clear than a literal.",
                    "Use an array literal.",
                ),
            ],
        );
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections-list")?;
        ui.wait_for("Select a rule to see its description, fix guidance and examples.")?;
        assert_eq!(
            ui.screen()
                .accessibility_state("id:inspection.enable >> nth=0")?
                .checked,
            Some(nsh_core::Checked::True)
        );

        // Mouse selection focuses the row and updates the linked documentation.
        ui.press("id:inspection.rule >> nth=0")?;
        ui.wait_for("No var declarations")?;
        ui.wait_for("var declarations are function scoped.")?;
        ui.wait_for("Use let or const instead.")?;
        ui.wait_for("id:inspections.details.example.noncompliant")?;
        assert!(ui.screen().selected("id:inspection.rule >> nth=0")?);
        assert_eq!(
            ui.screen()
                .accessibility_state("id:inspection.enable >> nth=0")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        let list = ui
            .screen()
            .layout("id:inspections-list")?
            .ok_or_else(|| "missing inspections list".to_owned())?;
        let details = ui
            .screen()
            .layout("id:inspections.details")?
            .ok_or_else(|| "missing inspections details".to_owned())?;
        assert!(
            details.bounds.left() >= list.bounds.right() - px(0.5),
            "wide layout should place details beside the list: {:?} {:?}",
            list.bounds,
            details.bounds
        );

        // Keyboard activation confirms the focused row without toggling it.
        ui.press_key("space")?;
        ui.wait_for("No var declarations")?;
        assert!(ui.screen().selected("id:inspection.rule >> nth=0")?);
        assert_eq!(
            ui.screen()
                .accessibility_state("id:inspection.enable >> nth=0")?
                .checked,
            Some(nsh_core::Checked::True)
        );

        // Arrow navigation selects the next row without touching its checkbox.
        ui.press_key("down")?;
        ui.wait_for("Prefer array literal")?;
        ui.wait_for("new Array is less clear than a literal.")?;
        ui.wait_for("Use an array literal.")?;
        ui.wait_for_gone("No var declarations", std::time::Duration::from_secs(1))?;
        assert!(ui.screen().selected("id:inspection.rule >> nth=1")?);
        assert!(!ui.screen().selected("id:inspection.rule >> nth=0")?);
        assert_eq!(
            ui.screen()
                .accessibility_state("id:inspection.enable >> nth=0")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            ui.screen()
                .accessibility_state("id:inspection.enable >> nth=1")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        Ok(())
    }

    #[test]
    fn inspections_selection_preserves_list_scroll_position() -> Result<(), String> {
        let rules: Vec<_> = (0..26)
            .map(|index| doc_rule(&format!("arkts-rule-{index:02}"), "ArkTS", true))
            .collect();
        let docs: Vec<_> = (0..26)
            .map(|index| {
                rule_doc(
                    &format!("arkts-rule-{index:02}"),
                    &format!("Rule {index:02}"),
                    &format!("Description for rule {index:02}."),
                    &format!("Guidance for rule {index:02}."),
                )
            })
            .collect();
        let _restore = install_docs_services(rules, docs);
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections-list")?;
        ui.wait_for("arkts-rule-25")?;
        let initial = ui
            .screen()
            .layout("id:inspection.rule >> nth=8")?
            .ok_or_else(|| "missing eighth rule".to_owned())?;
        ui.scroll("id:inspections-list", px(120.))?;
        let scrolled = ui
            .screen()
            .layout("id:inspection.rule >> nth=8")?
            .ok_or_else(|| "missing scrolled rule".to_owned())?;
        assert!(
            scrolled.bounds.top() < initial.bounds.top() - px(1.),
            "list should scroll before selection: {:?} -> {:?}",
            initial.bounds,
            scrolled.bounds
        );
        ui.press("id:inspection.rule >> nth=8")?;
        ui.wait_for("Description for rule 08.")?;
        let after_mouse = ui
            .screen()
            .layout("id:inspection.rule >> nth=8")?
            .ok_or_else(|| "missing selected rule".to_owned())?;
        assert!(
            (after_mouse.bounds.top().0 - scrolled.bounds.top().0).abs() <= 1.0,
            "mouse selection moved the list: {:?} -> {:?}",
            scrolled.bounds,
            after_mouse.bounds
        );
        ui.press_key("down")?;
        ui.wait_for("Description for rule 09.")?;
        let after_key = ui
            .screen()
            .layout("id:inspection.rule >> nth=8")?
            .ok_or_else(|| "missing scrolled rule after key".to_owned())?;
        assert!(
            (after_key.bounds.top().0 - scrolled.bounds.top().0).abs() <= 1.0,
            "keyboard selection moved the list: {:?} -> {:?}",
            scrolled.bounds,
            after_key.bounds
        );
        Ok(())
    }

    #[test]
    fn inspections_details_fall_back_when_rule_documentation_is_absent() -> Result<(), String> {
        let _restore =
            install_docs_services(vec![doc_rule("arkts-no-var", "ArkTS", true)], Vec::new());
        let mut ui = fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections-list")?;
        ui.press("id:inspection.rule")?;
        ui.wait_for("Rule documentation is unavailable for this rule.")?;
        ui.wait_for("id:inspections.details >> text:arkts-no-var")?;
        assert_eq!(ui.screen().count("id:inspections.details.open_docs")?, 0);
        Ok(())
    }

    #[test]
    fn inspections_details_stack_below_rows_in_narrow_windows() -> Result<(), String> {
        let _restore = install_docs_services(
            vec![doc_rule("arkts-no-var", "ArkTS", true)],
            vec![rule_doc(
                "arkts-no-var",
                "No var declarations",
                "var declarations are function scoped.",
                "Use let or const instead.",
            )],
        );
        let mut ui = fixture_at(560., 900.);
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        ui.wait_for("id:inspections-list")?;
        ui.press("id:inspection.rule")?;
        ui.wait_for("var declarations are function scoped.")?;
        ui.wait_for("Use let or const instead.")?;
        let list = ui
            .screen()
            .layout("id:inspections-list")?
            .ok_or_else(|| "missing narrow inspections list".to_owned())?;
        let details = ui
            .screen()
            .layout("id:inspections.details")?
            .ok_or_else(|| "missing narrow inspections details".to_owned())?;
        assert!(
            details.bounds.top() >= list.bounds.bottom() - px(0.5),
            "narrow layout should stack details below the list: {:?} {:?}",
            list.bounds,
            details.bounds
        );
        assert!(!details.clipped);
        assert!(
            details.bounds.right() <= px(560.5),
            "details overflow the narrow viewport: {:?}",
            details.bounds
        );
        assert!(
            details.bounds.size.width.0 > 400.,
            "details should keep a readable full width: {:?}",
            details.bounds
        );
        Ok(())
    }
    struct WelcomeRulesService {
        rules: Mutex<Vec<LintRuleInfo>>,
        docs: Vec<open_deveco_core::LintRuleDocumentation>,
        saves: Mutex<usize>,
    }

    impl LspService for WelcomeRulesService {
        fn name(&self) -> &'static str {
            "welcome inspections fixture"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn load_lint_rules(&self, _: &Path) -> CoreResult<Vec<LintRuleInfo>> {
            Ok(self.rules.lock().unwrap().clone())
        }
        fn save_lint_rules(&self, root: &Path, _: &[LintRuleInfo]) -> CoreResult<PathBuf> {
            *self.saves.lock().unwrap() += 1;
            Ok(root.join("code-linter.json5"))
        }
        fn lint_rule_docs(&self) -> CoreResult<Vec<open_deveco_core::LintRuleDocumentation>> {
            Ok(self.docs.clone())
        }
    }

    fn welcome_rules() -> Vec<LintRuleInfo> {
        [("arkts-no-var", "ArkTS"), ("arkts-no-unused-vars", "ArkTS")]
            .into_iter()
            .map(|(code, group)| LintRuleInfo {
                code: code.into(),
                group: group.into(),
                enabled: true,
                severity: DiagnosticSeverity::Warning,
                default_enabled: true,
                default_severity: DiagnosticSeverity::Warning,
                scopes: Vec::new(),
            })
            .collect()
    }

    fn welcome_docs() -> Vec<open_deveco_core::LintRuleDocumentation> {
        vec![open_deveco_core::LintRuleDocumentation {
            code: "arkts-no-var".into(),
            title: "Avoid var declarations".into(),
            group: "ArkTS".into(),
            default_severity: DiagnosticSeverity::Warning,
            description: "Use let or const for block-scoped declarations.".into(),
            guidance: "Replace var with let or const.".into(),
            configuration: "rules: { 'arkts-no-var': 'warn' }".into(),
            aliases: Vec::new(),
            documentation_url: None,
            examples: Vec::new(),
            fixable: true,
        }]
    }

    #[component]
    fn WelcomeInspectionsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_welcome_inspections_state(vec![store::RecentProject {
            name: "Recent Sample".into(),
            path: "/recent/sample".into(),
        }]);
        store::select_settings_page(SettingsPage::Inspections);
        let query = signal("inspections".to_owned());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .child(secondary_button(
                        "Apply edits",
                        store::apply_toolchain_draft,
                    ))
                    .child(secondary_button(
                        "Discard edits",
                        store::close_settings_modal,
                    ))
                    .child(secondary_button("Reopen settings", || {
                        store::close_settings_modal();
                        store::select_settings_page(SettingsPage::Inspections);
                    }))
                    .child(text(|| {
                        if store::settings_changed() {
                            "Unsaved"
                        } else {
                            "Saved"
                        }
                    })),
            )
            .child(when(store::show_settings_modal, move || {
                controls(SettingsPage::Inspections, query)
            }))
            .child(text(|| format!("PREFS {:?}", store::preferences())))
            .child(text(|| {
                format!(
                    "RULES {:?}",
                    quality::inspections().with(|d| d
                        .value
                        .iter()
                        .map(|r| format!("{}:{:?}", r.code, r.severity))
                        .collect::<Vec<_>>())
                )
            }))
            .child(text(|| {
                format!("RECENT {:?}", store::filtered_recent_projects())
            }))
            .child(text(|| {
                let prefs = store::preferences();
                let rule = prefs
                    .new_project_inspection_profiles
                    .overrides(&open_deveco_core::model::InspectionProfile::Project)
                    .and_then(|rules| rules.get("arkts-no-var"))
                    .map(|rule| format!("{} {:?}", rule.enabled, rule.severity))
                    .unwrap_or_default();
                format!(
                    "NEWPROJECT {rule} previous={}",
                    prefs
                        .inspection_profiles
                        .contains_key(Path::new("/previous/project"))
                )
            }))
    }

    fn probe(ui: &Headless, prefix: &str) -> String {
        ui.screen()
            .texts()
            .into_iter()
            .find_map(|text| text.strip_prefix(prefix).map(str::to_owned))
            .unwrap_or_default()
    }

    fn start_welcome(service: Arc<WelcomeRulesService>) -> (Headless, RestoreServices) {
        let old = app_services();
        set_app_services(AppServices {
            lsp: service,
            ..old.clone()
        });
        let ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(940.), px(1400.)),
            ..nsh_engine::EngineConfig::new(
                nsh_testing::windowed_root::<WelcomeInspectionsFixture>(),
            )
        })
        .expect("welcome inspections");
        (ui, RestoreServices(old))
    }

    #[test]
    fn welcome_inspections_browse_search_details_and_cancel_preserve_defaults() -> Result<(), String>
    {
        let service = Arc::new(WelcomeRulesService {
            rules: Mutex::new(welcome_rules()),
            docs: welcome_docs(),
            saves: Mutex::new(0),
        });
        let (mut ui, _restore) = start_welcome(service.clone());
        ui.wait_for("Global defaults")?;
        ui.wait_for("New project defaults")?;
        ui.wait_for("Current project")?;
        ui.wait_for("No project is open; current-project settings are not changed.")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("Project-level settings will be applied to new projects.")?;
        let before_prefs = probe(&ui, "PREFS ");
        let before_recent = probe(&ui, "RECENT ");

        // The picker treats project-level profiles as new-project defaults.
        ui.press("Project Default")?;
        ui.wait_for("New Project Defaults")?;
        ui.press("Default")?;
        ui.wait_for("Default")?;

        // Filtering is local to this page and keeps only matching rules.
        ui.type_text("id:inspections-filter", "unused")?;
        ui.wait_for("arkts-no-unused-vars")?;
        ui.wait_for_gone("arkts-no-var", std::time::Duration::from_secs(2))?;
        ui.clear("id:inspections-filter")?;
        ui.wait_for("arkts-no-var")?;

        // Selecting a rule updates the linked details pane with catalog docs.
        ui.press("id:inspection.rule >> nth=0")?;
        ui.wait_for("Rule details")?;
        ui.wait_for("Avoid var declarations")?;
        ui.wait_for("Use let or const for block-scoped declarations.")?;

        // Editing the draft marks the page dirty; Cancel restores defaults and
        // leaves both new-project settings and recent projects untouched.
        ui.press("id:inspection.severity >> nth=0")?;
        ui.press("Error")?;
        ui.wait_for("Unsaved")?;
        ui.press("Discard edits")?;
        ui.wait_for("Saved")?;
        assert_eq!(probe(&ui, "PREFS "), before_prefs);
        assert_eq!(probe(&ui, "RECENT "), before_recent);
        assert_eq!(*service.saves.lock().unwrap(), 0);
        assert!(
            probe(&ui, "NEWPROJECT ").starts_with(" previous=false"),
            "new-project defaults should stay unchanged: {:?}",
            probe(&ui, "NEWPROJECT ")
        );
        ui.press("Reopen settings")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("Warning")?;
        Ok(())
    }

    #[test]
    fn welcome_inspections_apply_saves_new_project_defaults_without_project_files()
    -> Result<(), String> {
        let service = Arc::new(WelcomeRulesService {
            rules: Mutex::new(welcome_rules()),
            docs: welcome_docs(),
            saves: Mutex::new(0),
        });
        let (mut ui, _restore) = start_welcome(service.clone());
        ui.wait_for("arkts-no-var")?;
        let before_recent = probe(&ui, "RECENT ");

        ui.press("id:inspection.severity >> nth=0")?;
        ui.press("Error")?;
        ui.wait_for("Error")?;
        ui.press("Apply edits")?;
        ui.wait_for("Saved")?;

        assert_eq!(probe(&ui, "NEWPROJECT "), "true Error previous=false");
        assert_eq!(probe(&ui, "RECENT "), before_recent);
        assert_eq!(*service.saves.lock().unwrap(), 0);

        // Reopening without a project restores the saved new-project default.
        ui.press("Reopen settings")?;
        ui.wait_for("arkts-no-var")?;
        ui.wait_for("Error")?;
        Ok(())
    }
    fn grouped_inspection_rules() -> Vec<LintRuleInfo> {
        [
            ("arkts-no-any", "ArkTS"),
            ("arkts-no-var", "ArkTS"),
            ("typescript-no-any", "TypeScript"),
        ]
        .into_iter()
        .map(|(code, group)| LintRuleInfo {
            code: code.into(),
            group: group.into(),
            enabled: true,
            severity: DiagnosticSeverity::Warning,
            default_enabled: true,
            default_severity: DiagnosticSeverity::Warning,
            scopes: Vec::new(),
        })
        .collect()
    }

    fn grouped_fixture() -> (Headless, RestoreServices) {
        let old = app_services();
        let state = Arc::new(Mutex::new(grouped_inspection_rules()));
        set_app_services(AppServices {
            lsp: Arc::new(RecordingPolicy(state)),
            ..old.clone()
        });
        let restore = RestoreServices(old);
        (fixture(), restore)
    }

    fn checked_state(ui: &Headless, selector: &str) -> Result<Option<nsh_core::Checked>, String> {
        Ok(ui.screen().accessibility_state(selector)?.checked)
    }

    #[test]
    fn inspection_group_checkbox_shows_all_mixed_none_and_toggles_its_rules() -> Result<(), String>
    {
        let (mut ui, _restore) = grouped_fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        let group = "id:inspection.group.checkbox.ArkTS";
        let other_group = "id:inspection.group.checkbox.TypeScript";
        let first = "id:inspection.enable >> nth=0";
        let second = "id:inspection.enable >> nth=1";
        for selector in [group, other_group] {
            ui.wait_for(selector)?;
        }
        ui.wait_for("arkts-no-any")?;
        ui.wait_for("arkts-no-var")?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::True));

        ui.press(first)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::Mixed));
        assert_eq!(checked_state(&ui, first)?, Some(nsh_core::Checked::False));
        assert_eq!(checked_state(&ui, second)?, Some(nsh_core::Checked::True));

        ui.press(second)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::False));
        ui.press(group)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::True));
        assert_eq!(checked_state(&ui, first)?, Some(nsh_core::Checked::True));
        assert_eq!(checked_state(&ui, second)?, Some(nsh_core::Checked::True));

        ui.press(first)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::Mixed));
        ui.press(group)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::True));
        assert_eq!(checked_state(&ui, first)?, Some(nsh_core::Checked::True));

        ui.press(group)?;
        assert_eq!(checked_state(&ui, group)?, Some(nsh_core::Checked::False));
        assert_eq!(checked_state(&ui, first)?, Some(nsh_core::Checked::False));
        assert_eq!(checked_state(&ui, second)?, Some(nsh_core::Checked::False));
        assert_eq!(
            checked_state(&ui, other_group)?,
            Some(nsh_core::Checked::True)
        );
        Ok(())
    }

    #[test]
    fn inspection_groups_expand_collapse_and_restore_expansion_after_search() -> Result<(), String>
    {
        let timeout = std::time::Duration::from_secs(2);
        let (mut ui, _restore) = grouped_fixture();
        ui.wait_for("View inspections")?;
        ui.press("View inspections")?;
        let arkts_toggle = "id:inspection.group.toggle.ArkTS";
        let ts_toggle = "id:inspection.group.toggle.TypeScript";
        let arkts_first = "arkts-no-any";
        let arkts_second = "arkts-no-var";
        let ts_rule = "typescript-no-any";
        for selector in [arkts_toggle, ts_toggle, arkts_first, arkts_second, ts_rule] {
            ui.wait_for(selector)?;
        }
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(true)
        );
        assert_eq!(
            ui.screen().accessibility_state(ts_toggle)?.expanded,
            Some(true)
        );

        // Collapsing one group leaves the other group's rules visible.
        ui.press(arkts_toggle)?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.wait_for_gone(arkts_second, timeout)?;
        ui.wait_for(ts_rule)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(false)
        );
        assert_eq!(
            ui.screen().accessibility_state(ts_toggle)?.expanded,
            Some(true)
        );

        // Search opens the collapsed group just enough to show matching paths.
        ui.type_text("id:inspections-filter", "arkts-no-var")?;
        ui.wait_for(arkts_second)?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.wait_for_gone(ts_rule, timeout)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(true)
        );

        // Clearing the search restores the expansion state from before it.
        ui.clear("id:inspections-filter")?;
        ui.wait_for_gone(arkts_second, timeout)?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.wait_for(ts_rule)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(false)
        );

        ui.press("id:inspections.expand-all")?;
        ui.wait_for(arkts_first)?;
        ui.wait_for(arkts_second)?;
        ui.wait_for(ts_rule)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(true)
        );
        assert_eq!(
            ui.screen().accessibility_state(ts_toggle)?.expanded,
            Some(true)
        );

        ui.press("id:inspections.collapse-all")?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.wait_for_gone(arkts_second, timeout)?;
        ui.wait_for_gone(ts_rule, timeout)?;
        ui.wait_for(arkts_toggle)?;
        ui.wait_for(ts_toggle)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(false)
        );
        assert_eq!(
            ui.screen().accessibility_state(ts_toggle)?.expanded,
            Some(false)
        );

        // Expand only TypeScript, then search for an ArkTS rule and clear.
        ui.press(ts_toggle)?;
        ui.wait_for(ts_rule)?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.type_text("id:inspections-filter", "arkts-no-any")?;
        ui.wait_for(arkts_first)?;
        ui.wait_for_gone(arkts_second, timeout)?;
        ui.wait_for_gone(ts_rule, timeout)?;
        ui.clear("id:inspections-filter")?;
        ui.wait_for_gone(arkts_first, timeout)?;
        ui.wait_for_gone(arkts_second, timeout)?;
        ui.wait_for(ts_rule)?;
        assert_eq!(
            ui.screen().accessibility_state(arkts_toggle)?.expanded,
            Some(false)
        );
        assert_eq!(
            ui.screen().accessibility_state(ts_toggle)?.expanded,
            Some(true)
        );
        Ok(())
    }
}
