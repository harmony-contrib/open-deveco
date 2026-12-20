use super::*;
use crate::controls::{config_menu, menu_action, option_checkbox};
use crate::modals::dialogs::form_row;
use open_deveco_core::{IdePreferences, PullStrategy};

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    use SettingsPage::*;
    match page {
        Appearance => &[
            "plugins.colors",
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
        ],
        Font => &[
            "prefs.family",
            "prefs.size",
            "prefs.height",
            "prefs.ligatures",
        ],
        CodeStyle => &[
            "prefs.tab",
            "prefs.spaces",
            "prefs.wrap",
            "settings.code_style",
        ],
        Inspections => &["settings.inspections"],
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
        Terminal => &["prefs.shell", "prefs.env"],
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
        form_row(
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
        form_row(
            key,
            config_menu(
                Lucide::Settings,
                move || store::draft_pref(get).to_string().into(),
                || px(145.),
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
    highlight(
        query,
        "navigation.bar",
        form_row(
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
        .child(editor_ecosystem_section())
}

fn editor_ecosystem_section() -> View {
    let root = store::current_project_root();
    let project = crate::services::app_services().project;
    let initial_copyright = project.load_copyright_settings(&root).unwrap_or_default();
    let initial_words = project
        .load_spell_dictionary(&root)
        .unwrap_or_default()
        .join(", ");
    let cp_enabled = signal(initial_copyright.enabled);
    let cp_author = signal(initial_copyright.author);
    let cp_template = signal(initial_copyright.template);
    let cp_scope = signal(initial_copyright.scope.join(", "));
    let spell_enabled = signal(true);
    let spell_words = signal(initial_words);
    let notice = signal(String::new());

    let save_cp = move || {
        let root = store::current_project_root();
        let settings = open_deveco_core::CopyrightSettings {
            enabled: cp_enabled.get_untracked(),
            author: cp_author.get_untracked(),
            template: cp_template.get_untracked(),
            scope: cp_scope
                .get_untracked()
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
        };
        match crate::services::app_services()
            .project
            .save_copyright_settings(&root, &settings)
        {
            Ok(()) => notice.set(nsh_core::t!("copyright.saved")),
            Err(e) => notice.set(e.to_string()),
        }
    };
    let refresh_years = move || {
        let root = store::current_project_root();
        let settings = open_deveco_core::CopyrightSettings {
            enabled: cp_enabled.get_untracked(),
            author: cp_author.get_untracked(),
            template: cp_template.get_untracked(),
            scope: cp_scope
                .get_untracked()
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
        };
        let year = chrono::Datelike::year(&chrono::Local::now()) as u32;
        match crate::services::app_services()
            .project
            .update_copyright_headers(&root, &settings, year)
        {
            Ok(report) => notice.set(format!(
                "{}: {}",
                nsh_core::t!("copyright.updated"),
                report.updated.len()
            )),
            Err(e) => notice.set(e.to_string()),
        }
    };
    let save_dict = move || {
        let root = store::current_project_root();
        let words: Vec<String> = spell_words
            .get_untracked()
            .split(',')
            .map(|w| w.trim().to_owned())
            .filter(|w| !w.is_empty())
            .collect();
        match crate::services::app_services()
            .project
            .save_spell_dictionary(&root, &words)
        {
            Ok(()) => notice.set(nsh_core::t!("spell.saved")),
            Err(e) => notice.set(e.to_string()),
        }
    };

    view()
        .w_full()
        .flex_col()
        .gap_2()
        .pt_3()
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            text(tr("copyright.title"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(option_checkbox(
            "copyright.enabled",
            move || cp_enabled.get(),
            move |v| cp_enabled.set(v),
        ))
        .child(form_row(
            "copyright.author",
            text_field()
                .w_full()
                .value(move || cp_author.get())
                .on_change(move |v: &str| cp_author.set(v.to_owned())),
        ))
        .child(form_row(
            "copyright.template",
            text_field()
                .w_full()
                .value(move || cp_template.get())
                .on_change(move |v: &str| cp_template.set(v.to_owned())),
        ))
        .child(form_row(
            "copyright.scope",
            text_field()
                .w_full()
                .placeholder("**/*.ets, **/*.rs")
                .value(move || cp_scope.get())
                .on_change(move |v: &str| cp_scope.set(v.to_owned())),
        ))
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(crate::controls::secondary_button(
                    tr("copyright.save"),
                    save_cp,
                ))
                .child(crate::controls::secondary_button(
                    tr("copyright.update_years"),
                    refresh_years,
                )),
        )
        .child(
            text(tr("spell.title"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(option_checkbox(
            "spell.enabled",
            move || spell_enabled.get(),
            move |v| spell_enabled.set(v),
        ))
        .child(form_row(
            "spell.dictionary",
            text_field()
                .w_full()
                .placeholder("arkui, hvigor, ohpm")
                .value(move || spell_words.get())
                .on_change(move |v: &str| spell_words.set(v.to_owned())),
        ))
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(crate::controls::secondary_button(
                    tr("spell.save"),
                    save_dict,
                )),
        )
        .child(when(
            move || !notice.with(String::is_empty),
            move || {
                text(move || notice.get())
                    .text_size(px(11.5))
                    .text_color(crate::theme::link)
            },
        ))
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
    let row = |key: &'static str, get: fn(SaveActions) -> bool, set: fn(&mut SaveActions, bool)| {
        let mut line = view()
            .flex_row()
            .w_full()
            .gap_3()
            .items_center()
            .h(px(38.))
            .px_2()
            .child(option_checkbox(
                key,
                move || get(save_options()),
                move |v| update_save(|a| set(a, v)),
            ))
            .child(view().flex_1());
        if key == "vision.reformat" {
            line = line.child(config_menu(
                Lucide::Code,
                || {
                    tr(if save_options().changed_lines_only {
                        "vision.changed"
                    } else {
                        "vision.whole"
                    })()
                },
                || px(172.),
                [("vision.whole", false), ("vision.changed", true)]
                    .into_iter()
                    .map(|(key, val)| {
                        menu_action(tr(key), move || update_save(|p| p.changed_lines_only = val))
                            .into_element()
                    })
                    .collect(),
            ));
        }
        let detail = if key == "vision.cleanup" {
            "vision.profile"
        } else {
            "vision.types"
        };
        highlight(
            query,
            key,
            line.child(
                text(tr(detail))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(tr("vision.any"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            ),
        )
    };
    view()
        .w_full()
        .flex_col()
        .gap_1()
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

fn font(query: Signal<String>) -> View {
    let sample = signal(String::new());
    let preview = move || {
        let (family, size, height, ligatures) = store::draft_pref(|p| {
            (
                p.editor_font.clone(),
                p.font_size,
                p.line_height_percent,
                p.ligatures,
            )
        });
        let family = if family.is_empty() {
            "monospace".to_owned()
        } else {
            family
        };
        let demo = move |weight: FontWeight| {
            text(move||{
            let value=sample.get();
            if value.is_empty(){"abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n0123456789  =>  !=  ===  ++".to_owned()}else{value}
        }).font_weight(weight)
        };
        view().w_full().p_3().flex_col().gap_4()
            .font_family(family)
            .font_feature_settings(crate::editor::pane::font_features(ligatures))
            .text_size(px(f32::from(size))).line_height(px(f32::from(size)*f32::from(height)/100.))
            .child(text("const message = 'Hello World';\nfunction sum(x: number, y: number) {\n  return x + y;\n}"))
            .child(demo(FontWeight::NORMAL)).child(demo(FontWeight::BOLD))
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
                .child(secondary_button(tr("prefs.restore"), || {
                    store::edit_pref(|p| {
                        let defaults = IdePreferences::default();
                        p.editor_font.clear();
                        p.font_size = defaults.font_size;
                        p.line_height_percent = defaults.line_height_percent;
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
                                p.font_size,
                                p.line_height_percent,
                                p.ligatures,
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
            form_row(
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
    let key = signal(String::new());
    let value = signal(String::new());
    let invalid = move || {
        key.with(|s| {
            s.is_empty()
                || s.starts_with(|c: char| c.is_ascii_digit())
                || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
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
                    .child(text(name.clone()).flex_1().truncate())
                    .child(secondary_button(tr("prefs.edit"), move || {
                        key.set(edit.clone());
                        value.set(store::draft_pref(|p| {
                            p.terminal_env.get(&edit).cloned().unwrap_or_default()
                        }));
                    }))
                    .child(secondary_button(tr("modals.delete"), move || {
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
                        .value(move || key.get())
                        .on_change(move |v: &str| key.set(v.into())),
                )
                .child(
                    text_field()
                        .flex_1()
                        .test_id("prefs-env-value")
                        .placeholder(tr_string("prefs.value"))
                        .value(move || value.get())
                        .on_change(move |v: &str| value.set(v.into())),
                )
                .child(
                    secondary_button(tr("prefs.add"), move || {
                        store::edit_pref(|p| {
                            p.terminal_env
                                .insert(key.get_untracked(), value.get_untracked());
                        });
                        key.set(String::new());
                        value.set(String::new());
                    })
                    .disabled(invalid)
                    .style_when(invalid, |s| s.opacity(0.45)),
                ),
        )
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
    let set = |path: String| store::edit_pref(|p| p.agc_cli = path);
    let field = decorated_row(
        query,
        "agc.path",
        move || get() != store::preferences().agc_cli,
        move || set(store::preferences().agc_cli),
        form_row(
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
                            set,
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
        if value != store::preferences().agc_cli {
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
            form_row(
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

fn code_style(query: Signal<String>) -> View {
    let preview_code = move || {
        let (tab_width, spaces, wrap) =
            store::draft_pref(|p| (p.tab_width as usize, p.spaces, p.wrap));
        let indent = if spaces {
            " ".repeat(tab_width.max(1))
        } else {
            "\t".to_owned()
        };
        let long_line = if wrap {
            format!("{indent}const note = \"Long lines wrap\";\n{indent}// wrap=true")
        } else {
            format!(
                "{indent}const note = \"Long lines stay on one horizontal row in the editor viewport\";"
            )
        };
        format!(
            "@Entry\n@Component\nstruct Index {{\n{indent}@State count: number = 0;\n\n{indent}build() {{\n{indent}{indent}Column() {{\n{indent}{indent}{indent}Text(`Count: ${{this.count}}`)\n{indent}{indent}{indent}{long_line}\n{indent}{indent}}}\n{indent}}}\n}}"
        )
    };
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
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(
                    text(tr("settings.code_style_preview"))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            text(preview_code)
                                .test_id("code-style-preview")
                                .font_family("monospace")
                                .text_size(px(12.5))
                                .text_color(move || theme().foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .child(secondary_button(tr("prefs.restore"), || {
                    let defaults = IdePreferences::default();
                    store::edit_pref(|p| {
                        p.tab_width = defaults.tab_width;
                        p.spaces = defaults.spaces;
                        p.wrap = defaults.wrap;
                    });
                })),
        )
}

fn inspections(query: Signal<String>) -> View {
    use open_deveco_core::{DiagnosticSeverity, LintRuleInfo};
    let root = store::current_project_root();
    let initial = crate::services::app_services()
        .lsp
        .load_lint_rules(&root)
        .unwrap_or_default();
    let rules: Signal<Vec<LintRuleInfo>> = signal(initial);
    let notice = signal(String::new());
    let local_filter = signal(String::new());

    let save_rules = move || {
        let root = store::current_project_root();
        let snapshot = rules.get_untracked();
        match crate::services::app_services()
            .lsp
            .save_lint_rules(&root, &snapshot)
        {
            Ok(path) => {
                store::files_written(&[path]);
                notice.set(nsh_core::t!("settings.inspections_saved"));
            }
            Err(err) => notice.set(err.to_string()),
        }
    };

    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("settings.inspections_desc"))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .test_id("inspections-filter")
                        .placeholder(tr_string("settings.inspections_filter"))
                        .value(move || local_filter.get())
                        .on_change(move |v: &str| local_filter.set(v.to_owned())),
                )
                .child(
                    primary_button(tr("settings.inspections_save"), save_rules)
                        .test_id("inspections-save"),
                ),
        )
        .child(when(
            move || !notice.with(String::is_empty),
            move || {
                text(move || notice.get())
                    .text_size(px(12.))
                    .text_color(|| theme().primary)
            },
        ))
        .child(dynamic(move || {
            let filter = {
                let lf = local_filter.get().trim().to_lowercase();
                if !lf.is_empty() {
                    lf
                } else {
                    query.get().trim().to_lowercase()
                }
            };
            let list = rules.get();
            if list.is_empty() {
                return text(tr("settings.inspections_unavailable"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            }
            let mut groups: std::collections::BTreeMap<String, Vec<(usize, LintRuleInfo)>> =
                std::collections::BTreeMap::new();
            for (idx, rule) in list.into_iter().enumerate() {
                if !filter.is_empty()
                    && !rule.code.to_lowercase().contains(&filter)
                    && !rule.group.to_lowercase().contains(&filter)
                {
                    continue;
                }
                groups
                    .entry(rule.group.clone())
                    .or_default()
                    .push((idx, rule));
            }
            let mut container = view().w_full().flex_col().gap_3();
            for (group_name, entries) in groups {
                let mut card = view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .gap_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(SharedString::from(group_name))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    );
                for (idx, rule) in entries {
                    let severity_label = match rule.severity {
                        DiagnosticSeverity::Error => "Error",
                        DiagnosticSeverity::Warning => "Warning",
                        DiagnosticSeverity::Information => "Info",
                        DiagnosticSeverity::Hint => "Hint",
                    };
                    let enabled = rule.enabled;
                    let code = rule.code.clone();
                    let modified = rule.enabled != rule.default_enabled
                        || rule.severity != rule.default_severity;
                    card = card.child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .pl_1()
                            .border_l(px(2.))
                            .border_color(move || {
                                if modified {
                                    theme().primary
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .child(view().flex_1().min_w(px(0.)).child(
                                crate::controls::labeled_checkbox(
                                    move || SharedString::from(code.clone()),
                                    move || enabled,
                                    move |checked| {
                                        rules.update(|items| {
                                            if let Some(item) = items.get_mut(idx) {
                                                item.enabled = checked;
                                            }
                                        });
                                    },
                                ),
                            ))
                            .child(config_menu(
                                Lucide::TriangleExclamationPoint,
                                move || SharedString::from(severity_label),
                                || px(108.),
                                vec![
                                    menu_action("Error", move || {
                                        rules.update(|items| {
                                            if let Some(item) = items.get_mut(idx) {
                                                item.severity = DiagnosticSeverity::Error;
                                                item.enabled = true;
                                            }
                                        });
                                    })
                                    .into_element(),
                                    menu_action("Warning", move || {
                                        rules.update(|items| {
                                            if let Some(item) = items.get_mut(idx) {
                                                item.severity = DiagnosticSeverity::Warning;
                                                item.enabled = true;
                                            }
                                        });
                                    })
                                    .into_element(),
                                ],
                            )),
                    );
                }
                container = container.child(card);
            }
            container.into_element()
        }))
}

pub(super) fn controls(p: SettingsPage, query: Signal<String>) -> View {
    use SettingsPage::*;
    match p {
        Editor => editor(query),
        ActionsOnSave => actions_on_save(query),
        Font => font(query),
        CodeStyle => code_style(query),
        Inspections => inspections(query),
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
