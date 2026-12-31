//! Embedded Settings pages. The settings host owns navigation, padding and scrolling.
use nsh_base::{theme, theme_overrides};
use nsh_core::{file_dialog::OpenDialog, prelude::*};
use open_deveco_core::plugin::{
    Catalog, DependencyState, IconTheme, PluginInfo, Setting, SettingScope, Theme,
};

use crate::{
    controls::{
        badge_pill, button, empty_state_card, lucide_icon, primary_button, primary_icon_button,
        scope_chip, secondary_button, secondary_icon_button, text_field, version_badge,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
};

use super::{
    controller::{catalog, management_error, mutate, ui_state},
    form::Drafts,
    manager::{heading, note},
};

pub(super) fn busy() -> bool {
    ui_state().with(|state| state.busy)
}

pub(super) fn install() {
    if !super::controller::source_status().available {
        return;
    }
    let title = nsh_core::t!("plugins.install");
    spawn(async move {
        match pick_paths(OpenDialog::folders().title(title)).await {
            Ok(Some(paths)) => {
                if let Some(dir) = paths.into_iter().next() {
                    mutate(move |service| service.install(&dir).map(|_| ()));
                }
            }
            Ok(None) => {}
            Err(error) => management_error(error.to_string()),
        }
    });
}

pub(super) fn permission_label(permission: &str) -> String {
    let key = match permission {
        "editor.read-selection" => "plugins.read_selection",
        "editor.read-document" => "plugins.read_document",
        "editor.replace-selection" => "plugins.replace_selection",
        "editor.edit-document" => "plugins.edit_document",
        "process.language-server" => "plugins.language_server",
        "storage.private" => "plugin_tools.storage",
        "editor.index-workspace" => "plugin_tools.index_workspace",
        "extension.ide.events" => "plugin_tools.events",
        "syntax.read" => "plugins.syntax_read",
        "syntax.write" => "refactor.write",
        "vcs.write" => "refactor.vcs_write",
        "vcs.read" => "refactor.vcs_read",
        "extension.vcs.provider" => "refactor.vcs_provider",
        "project.read" => "plugins.project_read",
        "workspace.read" => "plugins.workspace_read",
        "workspace.write" => "plugins.workspace_write",
        "network.https" => "plugins.network_https",
        "host.events" => "plugins.host_events",
        "host.progress" => "plugins.host_progress",
        "host.notifications" => "plugins.host_notifications",
        "host.context" => "plugins.host_context",
        "storage.secrets" => "plugins.storage_secrets",
        "extension.ui.projectViewDecorator" => "plugins.project_view_decorator",
        "extension.ui.treeProvider" => "plugins.tree_provider",
        "extension.ui.searchEverywhere" => "plugins.search_everywhere",
        "extension.plugin.events" => "plugins.plugin_events",
        _ if permission.starts_with("service.call.") => {
            return format!(
                "{} · {}",
                nsh_core::t!("plugins.service_call"),
                permission.trim_start_matches("service.call.")
            );
        }
        "editor.read-workspace" => "plugin_tools.read_workspace",
        "editor.edit-workspace" => "plugin_tools.edit_workspace",
        "extension.debug.adapter" => "plugin_tools.adapter",
        "extension.mcp.server" => "plugin_tools.mcp",
        "extension.run.task" | "extension.vcs.action" | "extension.test.runner" => {
            "plugin_tools.command"
        }
        _ => return permission.to_owned(),
    };
    nsh_core::t!(key)
}

fn preferences(
    plugin: &PluginInfo,
    generation: u64,
    expanded: Signal<Option<String>>,
    drafts: Drafts,
    locale: &str,
) -> impl IntoElement {
    let provider = plugin.id.clone();
    let checked = provider.clone();
    let open = computed(move || expanded.with(|id| id.as_ref() == Some(&checked)));
    let id = provider.clone();
    let form = drafts.settings(plugin, locale);
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(|| theme().border)
        .child(view().flex_row().child(secondary_icon_button(
            Lucide::Settings,
            tr("plugins.configure"),
            move || {
                expanded.set((!open.get()).then(|| id.clone()));
            },
        )))
        .child(when(
            move || open.get(),
            move || {
                let mut body = view().w_full().min_w(px(0.0)).flex_col().gap_3();
                for input in form.render(&provider, busy) {
                    body = body.child(input);
                }
                let save = {
                    let id = provider.clone();
                    let drafts = drafts.clone();
                    move |values| {
                        let id = id.clone();
                        let saved = id.clone();
                        let drafts = drafts.clone();
                        super::controller::mutate_then(
                            move |host| host.set_settings(&id, generation, values),
                            move || drafts.discard(&saved),
                        );
                    }
                };
                let reset = save.clone();
                let draft = form.clone();
                let valid = form.clone();
                body.child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            primary_button(tr("plugins.save_settings"), move || {
                                let Some(values) = draft.values() else { return };
                                save(values);
                            })
                            .disabled(move || busy() || valid.values().is_none()),
                        )
                        .child(
                            secondary_button(tr("plugins.reset_settings"), move || {
                                reset(Default::default());
                            })
                            .disabled(busy),
                        ),
                )
            },
        ))
}

fn uninstall_action(id: String, name: SharedString, generation: u64) -> impl IntoElement {
    let confirming = signal(false);
    view()
        .flex_row()
        .child(
            secondary_icon_button(Lucide::Trash, tr("plugins.uninstall"), move || {
                confirming.set(true)
            })
            .test_id("plugin-uninstall")
            .disabled(busy),
        )
        .child(when(
            move || confirming.get(),
            move || {
                let dismiss = move || confirming.set(false);
                crate::modals::dismiss_on_escape(dismiss);
                let id = id.clone();
                let cancel = element_ref();
                nsh_core::element::after_render(move || cancel.focus());
                crate::controls::modal_backdrop(
                    tr("plugins.uninstall"),
                    crate::controls::modal_shell(398.)
                        .test_id("plugin-uninstall-dialog")
                        .child(heading(tr("plugins.confirm_uninstall")))
                        .child(
                            text(name.clone())
                                .w_full()
                                .text_size(px(13.))
                                .text_color(|| theme().foreground),
                        )
                        .child(note(SharedString::from(id.clone())))
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .justify_end()
                                .child(
                                    secondary_button(tr("modals.cancel"), dismiss)
                                        .element_ref(&cancel)
                                        .test_id("plugin-uninstall-cancel"),
                                )
                                .child(
                                    primary_icon_button(
                                        Lucide::Trash,
                                        tr("plugins.uninstall"),
                                        move || {
                                            if busy() {
                                                return;
                                            }
                                            let id = id.clone();
                                            let stale = nsh_core::t!("plugins.stale");
                                            dismiss();
                                            mutate(move |host| {
                                                if host.catalog().generation != generation {
                                                    return Err(stale);
                                                }
                                                host.uninstall(&id)
                                            })
                                        },
                                    )
                                    .test_id("plugin-uninstall-confirm")
                                    .disabled(busy),
                                ),
                        ),
                )
            },
        ))
}

fn localized_count(key: &'static str, count: usize) -> SharedString {
    SharedString::from(tr_string(key)().replace("%{count}", &count.to_string()))
}

fn disable_project_action(id: String, generation: u64) -> impl IntoElement {
    secondary_button(tr("plugins.disable_project"), move || {
        let id = id.clone();
        mutate(move |host| host.disable_in_workspace(&id, generation));
    })
    .test_id("plugin-disable-project")
    .disabled(busy)
}

fn disable_all_action(
    id: String,
    name: SharedString,
    generation: u64,
    global: bool,
    grants: usize,
    withdrawn: bool,
) -> impl IntoElement {
    let confirming = signal(false);
    view()
        .flex_row()
        .child(
            secondary_icon_button(Lucide::Ban, tr("plugins.disable_global"), move || {
                confirming.set(true)
            })
            .test_id("plugin-disable-all")
            .disabled(move || busy() || withdrawn),
        )
        .child(when(
            move || confirming.get(),
            move || {
                let dismiss = move || confirming.set(false);
                crate::modals::dismiss_on_escape(dismiss);
                let cancel = element_ref();
                nsh_core::element::after_render(move || cancel.focus());
                let id = id.clone();
                let name = name.clone();
                let count = (!global && grants > 1)
                    .then(|| localized_count("plugins.scope_projects", grants));
                let mut shell = crate::controls::modal_shell(398.)
                    .test_id("plugin-disable-all-dialog")
                    .child(heading(tr("plugins.confirm_disable_global")))
                    .child(
                        text(name)
                            .w_full()
                            .text_size(px(13.))
                            .text_color(|| theme().foreground),
                    )
                    .child(note(tr("plugins.disable_all_hint")));
                if let Some(count) = count {
                    shell = shell.child(note(count));
                }
                crate::controls::modal_backdrop(
                    tr("plugins.disable_global"),
                    shell.child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .gap_2()
                            .justify_end()
                            .child(
                                secondary_button(tr("modals.cancel"), dismiss)
                                    .element_ref(&cancel)
                                    .test_id("plugin-disable-all-cancel"),
                            )
                            .child(
                                primary_icon_button(
                                    Lucide::Ban,
                                    tr("plugins.disable"),
                                    move || {
                                        if busy() {
                                            return;
                                        }
                                        let id = id.clone();
                                        let stale = nsh_core::t!("plugins.stale");
                                        dismiss();
                                        mutate(move |host| {
                                            if host.catalog().generation != generation {
                                                return Err(stale);
                                            }
                                            host.set_enabled(&id, false)
                                        });
                                    },
                                )
                                .test_id("plugin-disable-all-confirm")
                                .disabled(busy),
                            ),
                    ),
                )
            },
        ))
}

fn plugin_card(
    plugin: &PluginInfo,
    snapshot: &Catalog,
    expanded: Signal<Option<String>>,
    drafts: Drafts,
    locale: &str,
) -> impl IntoElement {
    let enabled = plugin.enabled;
    let authorized = plugin.authorized || enabled;
    let global_authorized = plugin.global_authorized;
    let workspace_authorized = plugin.workspace_authorized;
    let workspace_grants = plugin.workspace_grants;
    let builtin = plugin.builtin;
    let release = super::controller::service().marketplace_installation(&plugin.id);
    let withdrawn = release.as_ref().is_some_and(|item| item.yanked);
    let offer_workspace = !withdrawn && !builtin && !authorized && snapshot.workspace_active;
    let show_disable_project = !builtin && authorized && workspace_authorized && !global_authorized;
    let show_disable_all = !withdrawn
        && (global_authorized
            || (workspace_authorized && workspace_grants > 1)
            || (!authorized && workspace_grants > 0));
    let generation = snapshot.generation;
    let scoped = plugin.id.clone();
    let disable_project = plugin.id.clone();
    let disable_all = plugin.id.clone();
    let enable_all = plugin.id.clone();
    let reload = plugin.id.clone();
    let uninstall = plugin.id.clone();
    let display = SharedString::from(format!(
        "{} · {}",
        plugin.localized_name(locale),
        plugin.version
    ));
    let badge_label = if enabled && global_authorized {
        "plugins.global_enabled"
    } else if enabled && workspace_authorized {
        if workspace_grants <= 1 {
            "plugins.scoped"
        } else {
            "plugins.scoped_many"
        }
    } else if enabled {
        "plugins.enabled"
    } else if authorized {
        "plugins.blocked"
    } else {
        "plugins.disabled"
    };
    let scope_note = if builtin {
        None
    } else if global_authorized {
        (!enabled).then(|| SharedString::from(nsh_core::t!("plugins.scope_global")))
    } else if workspace_authorized {
        if workspace_grants > 1 {
            Some(localized_count("plugins.scope_projects", workspace_grants))
        } else if !enabled {
            Some(SharedString::from(nsh_core::t!("plugins.scope_current")))
        } else {
            None
        }
    } else if workspace_grants > 0 {
        Some(localized_count(
            "plugins.scope_other",
            plugin.other_workspace_grants(),
        ))
    } else {
        None
    };
    let mut card = view()
        .w_full()
        .min_w(px(0.0))
        .p_4()
        .rounded(|| theme().radius)
        .bg(|| theme().card)
        .border_1()
        .border_color(|| theme().border)
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(lucide_icon(Lucide::Puzzle, 16.0, || color(theme().ring)))
                .child(heading(SharedString::from(
                    plugin.localized_name(locale).to_owned(),
                )))
                .child(version_badge(SharedString::from(plugin.version.clone())))
                .child(view().flex_1())
                .child(badge_pill(tr(badge_label), move || {
                    if enabled {
                        crate::theme::success()
                    } else {
                        theme().muted_foreground
                    }
                })),
        )
        .child(note(SharedString::from(plugin.id.clone())));
    if let Some(label) = scope_note {
        card = card.child(note(label));
    }
    if builtin {
        card = card.child(note(tr("plugins.builtin_plugin")));
    }
    if let Some(item) = release.as_ref() {
        let mut source_row = view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(note(SharedString::from(item.source.clone())));
        if item.trust_tier
            != open_deveco_core::plugin::marketplace::MarketplaceTrustTier::OfficialSigned
        {
            source_row =
                source_row.child(super::marketplace::browser::trust_badge(item.trust_tier));
        }
        card = card.child(source_row);
        if withdrawn {
            card = card.child(text(tr("marketplace.withdrawn")).text_color(|| theme().destructive));
        }
    }
    if plugin.signed {
        card = card.child(note(tr("plugin_tools.verified")));
    }
    let description = plugin.localized_description(locale);
    if !description.is_empty() {
        card = card.child(note(SharedString::from(description.to_owned())));
    }
    if !plugin.dependencies.is_empty() {
        card = card.child(heading(tr("plugins.dependencies")));
        for dependency in &plugin.dependencies {
            let state = match dependency.state {
                DependencyState::Active => "plugins.enabled",
                DependencyState::Disabled => "plugins.disabled",
                DependencyState::Missing => "plugins.missing",
                DependencyState::Incompatible => "plugins.incompatible",
                DependencyState::Blocked => "plugins.blocked",
                DependencyState::Cycle => "plugins.cycle",
            };
            let key = if dependency.optional {
                "plugins.optional"
            } else {
                "plugins.required"
            };
            let version = dependency
                .installed_version
                .as_ref()
                .map(|v| format!(" ({v})"))
                .unwrap_or_default();
            let label = format!("{} {}", dependency.id, dependency.version);
            card = card.child(note(move || {
                SharedString::from(format!(
                    "{label} · {} · {}{version}",
                    nsh_core::t!(key),
                    nsh_core::t!(state)
                ))
            }));
        }
    }
    if let Some(reason) = &plugin.error {
        card = card.child(
            text(SharedString::from(reason.clone()))
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        );
    }
    if plugin.host.persistent {
        card = card.child(note(tr("plugins.persistent_guest")));
    }
    if !plugin.permissions.is_empty() {
        card = card.child(
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(lucide_icon(Lucide::ShieldCheck, 13.0, || {
                    color(theme().ring)
                }))
                .child(note(tr("plugins.permissions"))),
        );
        for permission in &plugin.permissions {
            let scopes = match permission.as_str() {
                "workspace.read" => Some(&plugin.host.read),
                "workspace.write" => Some(&plugin.host.write),
                "network.https" => Some(&plugin.host.hosts),
                _ => None,
            };
            let permission = permission.clone();
            card = card.child(note(move || {
                SharedString::from(permission_label(&permission))
            }));
            for scope in scopes.into_iter().flatten() {
                card = card.child(view().pl_4().child(note(SharedString::from(scope.clone()))));
            }
        }
    }
    let enable_all_label = if offer_workspace {
        "plugins.global"
    } else if plugin.permissions.is_empty() {
        "plugins.enable"
    } else {
        "plugins.allow_enable"
    };
    let disable_all_display = display.clone();
    let uninstall_display = display.clone();
    let mut card = card.child(
        view()
            .pt_1()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(when(
                move || offer_workspace,
                move || {
                    let id = scoped.clone();
                    primary_icon_button(Lucide::Check, tr("plugins.workspace"), move || {
                        let id = id.clone();
                        mutate(move |host| host.enable_in_workspace(&id, generation));
                    })
                    .test_id("plugin-enable-project")
                    .disabled(busy)
                },
            ))
            .child(when(
                move || show_disable_project,
                move || disable_project_action(disable_project.clone(), generation),
            ))
            .child(when(
                move || show_disable_all,
                move || {
                    disable_all_action(
                        disable_all.clone(),
                        disable_all_display.clone(),
                        generation,
                        global_authorized,
                        workspace_grants,
                        withdrawn,
                    )
                },
            ))
            .child(when(
                move || !authorized,
                move || {
                    let id = enable_all.clone();
                    let toggle = move || {
                        let id = id.clone();
                        mutate(move |host| host.set_enabled(&id, true));
                    };
                    let button = if offer_workspace {
                        secondary_button(tr(enable_all_label), toggle)
                    } else {
                        primary_icon_button(Lucide::Check, tr(enable_all_label), toggle)
                    };
                    button
                        .test_id("plugin-enable-all")
                        .disabled(move || busy() || withdrawn)
                },
            ))
            .child(when(
                move || !builtin,
                move || {
                    let reload = reload.clone();
                    let uninstall = uninstall.clone();
                    let mut actions = view().flex_row().flex_wrap().gap_2();
                    if let Some(item) = &release {
                        if let Some(version) = &item.rollback {
                            let installed = item.version.clone();
                            let label =
                                format!("{} · {version}", nsh_core::t!("marketplace.rollback"));
                            actions = actions.child(
                                secondary_button(SharedString::from(label), move || {
                                    let (id, version) = (reload.clone(), installed.clone());
                                    mutate(move |host| host.rollback_marketplace(&id, &version));
                                })
                                .disabled(busy),
                            );
                        }
                    } else {
                        actions = actions.child(
                            secondary_icon_button(
                                Lucide::RefreshCw,
                                tr("plugins.reload"),
                                move || {
                                    let id = reload.clone();
                                    mutate(move |host| host.reload(&id));
                                },
                            )
                            .disabled(busy),
                        );
                    }
                    actions.child(uninstall_action(
                        uninstall,
                        uninstall_display.clone(),
                        generation,
                    ))
                },
            )),
    );
    if !plugin.settings.is_empty() {
        card = card.child(preferences(plugin, generation, expanded, drafts, locale));
    }
    card
}

/// One plugin node in the Settings tree. Sections come from the manifest's
/// Configurable `section`/`subsection` metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingsNode {
    pub plugin_id: String,
    pub title: String,
    pub sections: Vec<(String, String)>,
}

pub(crate) fn settings_tree() -> Vec<SettingsNode> {
    let locale = crate::store::ui_language().tag();
    let snapshot = catalog();
    snapshot
        .plugins
        .iter()
        .filter(|plugin| !plugin.settings.is_empty())
        .map(|plugin| {
            let mut ordered: Vec<&Setting> = plugin.settings.iter().collect();
            ordered.sort_by_key(|setting| setting.order);
            let mut sections: Vec<(String, String)> = Vec::new();
            for setting in ordered {
                if setting.section.is_empty()
                    || sections.iter().any(|(id, _)| id == &setting.section)
                {
                    continue;
                }
                sections.push((
                    setting.section.clone(),
                    setting.localized_section(locale).to_owned(),
                ));
            }
            SettingsNode {
                plugin_id: plugin.id.clone(),
                title: plugin.localized_name(locale).to_owned(),
                sections,
            }
        })
        .collect()
}

fn global_layer(plugin: &PluginInfo) -> std::collections::BTreeMap<String, serde_json::Value> {
    if plugin.global_values.is_empty() && !plugin.values.is_empty() {
        plugin.values.clone()
    } else {
        plugin.global_values.clone()
    }
}

fn plugin_index(catalog: &Catalog, locale: &str) -> Vec<AnyElement> {
    let mut elements = vec![
        heading(tr("plugins.settings_page")).into_element(),
        note(tr("plugins.settings_page_hint")).into_element(),
    ];
    for plugin in catalog
        .plugins
        .iter()
        .filter(|plugin| !plugin.settings.is_empty())
    {
        let id = plugin.id.clone();
        let label = SharedString::from(format!(
            "{} · {}",
            plugin.localized_name(locale),
            plugin.version
        ));
        elements.push(
            button()
                .test_id(&format!("plugin-settings-open-{}", plugin.id))
                .w_full()
                .px_3()
                .py_2()
                .rounded(|| theme().radius)
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .hover(|s| s.bg(|| theme().accent))
                .flex_row()
                .items_center()
                .gap_2()
                .on_press(move || crate::store::select_plugin_settings(id.clone(), None))
                .child(lucide_icon(Lucide::Settings, 15., || color(theme().ring)))
                .child(heading(label))
                .into_element(),
        );
    }
    elements
}

fn plugin_form_page(
    plugin: &PluginInfo,
    snapshot: &Catalog,
    drafts: Drafts,
    scope: Signal<SettingScope>,
    section: Option<String>,
    locale: &str,
) -> Vec<AnyElement> {
    let effective_scope = if scope.get() == SettingScope::Workspace && !snapshot.workspace_active {
        SettingScope::Global
    } else {
        scope.get()
    };
    let workspace_mode = effective_scope == SettingScope::Workspace;
    let saved = if workspace_mode {
        plugin.values.clone()
    } else {
        global_layer(plugin)
    };
    let key = match effective_scope {
        SettingScope::Global => format!("{}::global", plugin.id),
        SettingScope::Workspace => format!("{}::workspace", plugin.id),
    };
    let form = drafts.settings_with(plugin, &key, &saved, locale);
    let rendered = form.render(&plugin.id, busy);
    let mut fields: Vec<(&Setting, AnyElement)> = plugin.settings.iter().zip(rendered).collect();
    fields.sort_by_key(|(setting, _)| setting.order);
    if let Some(section) = &section {
        fields.retain(|(setting, _)| &setting.section == section);
    }
    let mut body = view().w_full().min_w(px(0.0)).flex_col().gap_4();
    body = body.child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(lucide_icon(Lucide::Puzzle, 16., || color(theme().ring)))
            .child(heading(SharedString::from(
                plugin.localized_name(locale).to_owned(),
            )))
            .child(version_badge(SharedString::from(plugin.version.clone())))
            .child(view().flex_1()),
    );
    if snapshot.workspace_active {
        let current = effective_scope;
        body = body.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    scope_chip(
                        tr("plugins.global_scope"),
                        move || current == SettingScope::Global,
                        move || scope.set(SettingScope::Global),
                    )
                    .test_id("plugin-scope-global")
                    .disabled(busy),
                )
                .child(
                    scope_chip(
                        tr("plugins.workspace_scope"),
                        move || current == SettingScope::Workspace,
                        move || scope.set(SettingScope::Workspace),
                    )
                    .test_id("plugin-scope-workspace")
                    .disabled(busy),
                ),
        );
    }
    if workspace_mode {
        body = body.child(note(tr("plugins.workspace_hint")));
    }
    let mut current_section = String::new();
    let mut current_subsection = String::new();
    let mut section_view = view().w_full().min_w(px(0.0)).flex_col().gap_3();
    for (setting, element) in fields {
        let section_label = setting.localized_section(locale);
        if setting.section != current_section {
            current_section.clone_from(&setting.section);
            current_subsection.clear();
            if !section_label.is_empty() {
                section_view =
                    section_view.child(heading(SharedString::from(section_label.to_owned())));
            }
        }
        let subsection_label = setting.localized_subsection(locale);
        if setting.subsection != current_subsection {
            current_subsection.clone_from(&setting.subsection);
            if !subsection_label.is_empty() {
                section_view = section_view.child(
                    text(SharedString::from(subsection_label.to_owned()))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                );
            }
        }
        section_view = section_view.child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3()
                .rounded(|| theme().radius)
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(element),
        );
    }
    body = body.child(section_view);
    let generation = snapshot.generation;
    let save_plugin = plugin.id.clone();
    let reset_plugin = plugin.id.clone();
    let drafts_save = drafts.clone();
    let drafts_reset = drafts.clone();
    let save_key = key.clone();
    let reset_key = key.clone();
    let save_scope = effective_scope;
    let save_form = form.clone();
    let valid_form = form.clone();
    let global_for_reset = global_layer(plugin);
    body = body.child(
        view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(
                primary_button(tr("plugins.save_settings"), move || {
                    let Some(values) = save_form.values() else {
                        return;
                    };
                    let id = save_plugin.clone();
                    let committed = drafts_save.clone();
                    let key = save_key.clone();
                    super::controller::mutate_then(
                        move |host| match save_scope {
                            SettingScope::Global => host.set_settings(&id, generation, values),
                            SettingScope::Workspace => {
                                host.set_workspace_settings(&id, generation, values)
                            }
                        },
                        move || committed.discard(&key),
                    );
                })
                .disabled(move || busy() || valid_form.values().is_none()),
            )
            .child(
                secondary_button(
                    tr(if workspace_mode {
                        "plugins.reset_workspace"
                    } else {
                        "plugins.reset_settings"
                    }),
                    move || {
                        let id = reset_plugin.clone();
                        let committed = drafts_reset.clone();
                        let key = reset_key.clone();
                        let values = if workspace_mode {
                            global_for_reset.clone()
                        } else {
                            Default::default()
                        };
                        super::controller::mutate_then(
                            move |host| match save_scope {
                                SettingScope::Global => host.set_settings(&id, generation, values),
                                SettingScope::Workspace => {
                                    host.set_workspace_settings(&id, generation, values)
                                }
                            },
                            move || committed.discard(&key),
                        );
                    },
                )
                .disabled(busy),
            ),
    );
    vec![body.into_element()]
}

pub(crate) fn settings_page() -> impl IntoElement {
    let drafts = Drafts::new();
    let scope = signal(SettingScope::Global);
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_3()
        .child(operation_status())
        .child(dynamic(move || {
            let snapshot = catalog();
            let locale = crate::store::ui_language().tag();
            let (selected, section) = crate::store::plugin_settings_target();
            let snapshot = snapshot.as_ref();
            let Some(selected) = selected else {
                return plugin_index(snapshot, locale);
            };
            let Some(plugin) = snapshot.plugins.iter().find(|p| p.id == selected) else {
                return vec![note(tr("plugins.settings_page_missing")).into_element()];
            };
            if plugin.settings.is_empty() {
                return vec![
                    empty_state_card(
                        Lucide::Settings,
                        tr("plugins.settings_page_empty"),
                        tr("plugins.settings_page_hint"),
                    )
                    .into_element(),
                ];
            }
            plugin_form_page(plugin, snapshot, drafts.clone(), scope, section, locale)
        }))
}

pub(super) fn operation_status() -> impl IntoElement {
    dynamic(|| {
        ui_state().with(|state| {
            if state.busy {
                return vec![note(tr("plugins.busy")).into_element()];
            }
            let Some(message) = &state.error else {
                return Vec::new();
            };
            vec![
                text(SharedString::from(message.clone()))
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive)
                    .into_element(),
            ]
        })
    })
}

/// Actionable diagnostics for invalid entries in `plugin-sources.toml`.
pub(super) fn source_diagnostics() -> impl IntoElement {
    dynamic(move || {
        let status = super::controller::source_status();
        if !status.available || !status.has_errors() {
            return Vec::new();
        }
        let path = status
            .config_path
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "plugin-sources.toml".into());
        let mut card = view()
            .w_full()
            .min_w(px(0.))
            .test_id("plugin-source-diagnostics")
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .rounded(|| theme().radius)
            .border_1()
            .border_color(|| crate::theme::warning().opacity(0.45))
            .bg(|| crate::theme::warning().opacity(0.08))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(lucide_icon(Lucide::TriangleExclamationPoint, 15., || {
                        color(crate::theme::warning())
                    }))
                    .child(
                        text(tr("plugin_sources.title"))
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    ),
            )
            .child(note(SharedString::from(nsh_core::t!(
                "plugin_sources.path",
                path = path.as_str()
            ))));
        if let Some(error) = &status.file_error {
            card = card.child(
                text(SharedString::from(error.clone()))
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
            );
        }
        for issue in &status.issues {
            let line = match &issue.source {
                Some(source) => nsh_core::t!(
                    "plugin_sources.source_issue",
                    source = source.as_str(),
                    message = issue.message.as_str()
                ),
                None => nsh_core::t!(
                    "plugin_sources.entry_issue",
                    entry = issue.entry,
                    message = issue.message.as_str()
                ),
            };
            card = card.child(
                text(SharedString::from(line))
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        if status.valid_sources == 0 {
            card = card.child(note(tr("plugin_sources.none")));
        }
        card = card.child(note(SharedString::from(nsh_core::t!(
            "plugin_sources.fix",
            path = path.as_str()
        ))));
        vec![card.into_element()]
    })
}

pub(crate) fn settings_plugins() -> impl IntoElement {
    super::marketplace::tabs()
}

pub(super) fn installed(drafts: Drafts) -> AnyElement {
    let query = signal(String::new());
    crate::windows::settings::register_local_search(
        move || query.with_untracked(|value| !value.is_empty()),
        move || query.set(String::new()),
    );
    let expanded = signal(None::<String>);
    let selected = signal(String::new());
    let locale = computed(crate::store::ui_language);
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.0))
                        .test_id("plugin-search")
                        .placeholder(tr_string("plugins.search"))
                        .value(move || query.get())
                        .on_change(move |value: &str| query.set(value.to_owned())),
                )
                .child(
                    secondary_icon_button(
                        Lucide::RefreshCw,
                        tr("plugin_tools.sources"),
                        scan_sources,
                    )
                    .disabled(busy),
                )
                .child(
                    primary_icon_button(Lucide::FolderPlus, tr("plugins.install"), install)
                        .disabled(busy),
                ),
        )
        .child(secondary_button(
            tr("maintenance.plugins"),
            super::show_diagnosis,
        ))
        .child(releases(query))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(heading(tr("plugins.installed")))
                .child(version_badge(|| {
                    SharedString::from(catalog().plugins.len().to_string())
                })),
        )
        .child(dynamic(move || {
            let snapshot = catalog();
            drafts.reconcile(&snapshot.plugins);
            if snapshot.plugins.is_empty() {
                return vec![
                    empty_state_card(Lucide::Puzzle, tr("plugins.empty"), tr("plugins.trust"))
                        .into_element(),
                ];
            }
            let search = query.get().trim().to_lowercase();
            let locale = locale.get();
            let mut matches = snapshot
                .plugins
                .iter()
                .filter(|plugin| {
                    [
                        plugin.localized_name(locale.tag()),
                        plugin.localized_description(locale.tag()),
                        &plugin.name,
                        &plugin.id,
                        &plugin.description,
                    ]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&search))
                })
                .collect::<Vec<_>>();
            matches.sort_by_key(|p| p.builtin);
            if matches.is_empty() {
                return vec![note(tr("plugins.no_results")).into_element()];
            }
            let mut cards = vec![note(tr("plugins.trust")).into_element()];
            let chosen = selected.get();
            let active = matches
                .iter()
                .find(|p| p.id == chosen)
                .copied()
                .unwrap_or(matches[0]);
            let details = plugin_card(active, &snapshot, expanded, drafts.clone(), locale.tag());
            if snapshot.plugins.len() == 1 {
                cards.push(details.into_element());
            } else {
                let mut rows = view().w_full().flex_col();
                for plugin in matches {
                    let id = plugin.id.clone();
                    let marked = plugin.id == active.id;
                    let icon = if plugin.enabled {
                        Lucide::Check
                    } else {
                        Lucide::Puzzle
                    };
                    rows = rows.child(
                        button()
                            .w_full()
                            .px_2()
                            .py_2()
                            .gap_2()
                            .flex_row()
                            .items_center()
                            .selected(marked)
                            .on_press(move || selected.set(id.clone()))
                            .bg(move || {
                                if marked {
                                    theme().sidebar_primary
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .hover(|s| s.bg(|| theme().accent))
                            .child(lucide_icon(icon, 15., || color(theme().ring)))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex_col()
                                    .gap_1()
                                    .child(heading(SharedString::from(
                                        plugin.localized_name(locale.tag()).to_owned(),
                                    )))
                                    .child(note(SharedString::from(plugin.version.clone()))),
                            ),
                    );
                }
                cards.push(
                    view()
                        .w_full()
                        .flex_row()
                        .gap_2()
                        .child(view().w(relative(0.38)).child(rows))
                        .child(view().flex_1().min_w(px(0.)).child(details))
                        .into_element(),
                );
            }
            cards
        }))
        .into_element()
}

/// A tiny editor swatch uses the actual theme tokens. Missing colors inherit
/// the IDE defaults, never the currently selected plugin's palette.
fn theme_swatch(candidate: Option<&Theme>, base: &Tokens) -> impl IntoElement {
    let appearance = candidate.and_then(|t| t.appearance);
    let swatch = |key: &str| {
        candidate
            .and_then(|t| t.colors.get(key))
            .and_then(|color| Hsla::parse_hex(color).ok())
            .map(|ink| AdaptiveColor::new(ink, ink))
            .or_else(|| {
                base.color(key).map(|pair| match appearance {
                    Some(open_deveco_core::plugin::ThemeAppearance::Light) => {
                        AdaptiveColor::new(pair.light, pair.light)
                    }
                    Some(open_deveco_core::plugin::ThemeAppearance::Dark) => {
                        AdaptiveColor::new(pair.dark, pair.dark)
                    }
                    None => pair,
                })
            })
            .expect("built-in theme requires colors for the swatch")
    };
    let line = |width, tint: AdaptiveColor| view().w(px(width)).h(px(3.0)).rounded_full().bg(tint);
    view()
        .w(px(64.0))
        .h(px(40.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(|| theme().border)
        .overflow_hidden()
        .flex_row()
        .bg(swatch("background"))
        .child(view().w(px(12.0)).h_full().bg(swatch("sidebar")))
        .child(
            view()
                .pl_1p5()
                .h_full()
                .flex_col()
                .justify_center()
                .gap_1()
                .child(line(26.0, swatch("primary")))
                .child(line(37.0, swatch("foreground")))
                .child(line(18.0, swatch("ring"))),
        )
}

fn theme_choice(candidate: Option<&Theme>, active: bool, base: &Tokens) -> impl IntoElement {
    let id = candidate.map(|t| t.id.clone());
    let (title, hint) = match candidate {
        Some(t) => (t.name.clone(), t.plugin_id.clone()),
        None => (
            nsh_core::t!("plugins.builtin"),
            nsh_core::t!("plugins.builtin_hint"),
        ),
    };
    button()
        .test_id(&id.clone().map_or_else(
            || "appearance.builtin".to_owned(),
            |id| format!("appearance.theme.{id}"),
        ))
        .accessibility_label(title.clone())
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .w_full()
        .min_w(px(0.))
        .p_3()
        .flex_row()
        .items_center()
        .gap_3()
        .rounded(|| theme().radius)
        .border_1()
        .border_color(move || if active { theme().ring } else { theme().border })
        .bg(move || {
            if active {
                theme().sidebar_primary
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .selected(active)
        .disabled(busy)
        .on_press(move || {
            if !active {
                crate::store::choose_theme(id.clone());
            }
        })
        .child(theme_swatch(candidate, base))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .gap_1()
                .child(heading(SharedString::from(title)))
                .child(note(SharedString::from(hint))),
        )
        .child(when(
            move || active,
            || lucide_icon(Lucide::Check, 17.0, || color(theme().ring)),
        ))
}

fn icon_theme_choice(candidate: Option<&IconTheme>, active: bool) -> impl IntoElement {
    let id = candidate.map(|t| t.id.clone());
    let (title, hint) = match candidate {
        Some(t) => (t.name.clone(), t.plugin_id.clone()),
        None => (
            nsh_core::t!("appearance.icon_theme_default"),
            nsh_core::t!("plugins.builtin_hint"),
        ),
    };
    let preview_src = candidate.and_then(|t| {
        let path = t
            .resolve_file("Cargo.toml")
            .or_else(|| t.resolve_file("main.rs"))
            .or_else(|| t.resolve_directory("src", false))
            .or_else(|| t.file_icons.values().next().map(|v| v.path.as_str()))?;
        let raw = t.asset(path)?;
        crate::icons::svg::cached_icon(&t.id, path, raw, 32, "#888888")
    });
    button()
        .test_id(&id.clone().map_or_else(
            || "appearance.icon_theme.builtin".to_owned(),
            |id| format!("appearance.icon_theme.{id}"),
        ))
        .accessibility_label(title.clone())
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .w_full()
        .min_w(px(0.))
        .p_3()
        .flex_row()
        .items_center()
        .gap_3()
        .rounded(|| theme().radius)
        .border_1()
        .border_color(move || if active { theme().ring } else { theme().border })
        .bg(move || {
            if active {
                theme().sidebar_primary
            } else {
                theme().card
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .selected(active)
        .disabled(busy)
        .on_press(move || {
            if !active {
                crate::theme::choose_icon_theme(true, id.clone());
            }
        })
        .child(match preview_src {
            Some(src) => image(src)
                .w(px(18.0))
                .h(px(18.0))
                .object_fit(nsh_core::ResizeMode::Contain)
                .into_element(),
            None => {
                lucide_icon(Lucide::Folder, 18.0, || color(theme().muted_foreground)).into_element()
            }
        })
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .gap_1()
                .child(heading(SharedString::from(title)))
                .child(note(SharedString::from(hint))),
        )
        .child(when(
            move || active,
            || lucide_icon(Lucide::Check, 17.0, || color(theme().ring)),
        ))
}

pub(crate) fn settings_themes() -> impl IntoElement {
    let base = theme_overrides(crate::theme::DEVECO_THEME_JSON).expect("invalid IDE theme");
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(heading(tr("plugins.colors")))
        .child(operation_status())
        .child(dynamic(move || {
            let snapshot = catalog();
            let staged = crate::store::draft_theme();
            let active = staged.as_ref();
            let builtin_or_plugin = crate::store::draft_appearance().custom.is_none();
            std::iter::once(None)
                .chain(snapshot.themes.iter().map(Some))
                .map(|theme| {
                    theme_choice(
                        theme,
                        builtin_or_plugin && theme.map(|t| &t.id) == active,
                        &base,
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
        .child(when(
            || !catalog().icon_themes.is_empty(),
            move || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .pt_3()
                    .flex_col()
                    .gap_2()
                    .child(heading(tr("appearance.icon_theme")))
                    .child(dynamic(move || {
                        let snapshot = catalog();
                        let active = crate::store::draft_appearance().icon_theme;
                        let active_known = active
                            .as_deref()
                            .is_some_and(|id| snapshot.icon_themes.iter().any(|t| t.id == id));
                        std::iter::once(None)
                            .chain(snapshot.icon_themes.iter().map(Some))
                            .map(|theme| {
                                let selected = match theme {
                                    Some(t) => active.as_deref() == Some(t.id.as_str()),
                                    None => !active_known,
                                };
                                icon_theme_choice(theme, selected).into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
            },
        ))
}

/// Only read user-configured sources on explicit request. This task outlives
/// the tab if the user navigates elsewhere before verification completes.
fn scan_sources() {
    if busy() || !super::controller::source_status().available {
        return;
    }
    let generation = catalog().generation;
    ui_state().update(|s| {
        s.busy = true;
        s.error = None;
        s.releases = None;
    });
    super::background_task(
        |service| service.available_updates(),
        move |result| {
            let current = catalog().generation == generation;
            ui_state().update(|s| {
                s.busy = false;
                if current {
                    match result {
                        Ok(releases) => s.releases = Some(releases),
                        Err(err) => s.error = Some(err),
                    }
                }
            });
        },
    );
}

fn releases(query: Signal<String>) -> impl IntoElement {
    dynamic(move || {
        let Some(candidates) = ui_state().with(|s| s.releases.clone()) else {
            return Vec::new();
        };
        let search = query.get().trim().to_lowercase();
        let mut cards = vec![
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .child(heading(tr("plugin_tools.candidates")))
                .child(secondary_button(tr("plugins.done"), || {
                    ui_state().update(|s| s.releases = None)
                }))
                .into_element(),
        ];
        if candidates.is_empty() {
            let status = super::controller::source_status();
            let key = if status.valid_sources == 0 && status.has_errors() {
                "plugin_tools.no_valid_sources"
            } else {
                "plugin_tools.no_updates"
            };
            cards.push(note(tr(key)).into_element());
            return cards;
        }
        for release in candidates {
            if ![&release.id, &release.name, &release.description]
                .iter()
                .any(|field| field.to_lowercase().contains(&search))
            {
                continue;
            }
            let button = if release.installed_version.is_some() {
                "plugin_tools.upgrade"
            } else {
                "plugin_tools.install"
            };
            let mut card = view()
                .w_full()
                .p_3()
                .flex_col()
                .gap_2()
                .rounded(|| theme().radius)
                .border_1()
                .border_color(|| theme().ring)
                .child(heading(SharedString::from(format!(
                    "{}  {}",
                    release.name, release.version
                ))))
                .child(note(SharedString::from(release.id.clone())))
                .child(note(tr("plugin_tools.verified")));
            if !release.description.is_empty() {
                card = card.child(note(SharedString::from(release.description.clone())));
            }
            for perm in &release.permissions {
                let perm = perm.clone();
                card = card.child(note(move || SharedString::from(permission_label(&perm))));
            }
            cards.push(
                card.child(
                    view().flex_row().child(
                        primary_button(tr(button), move || {
                            let selected = release.clone();
                            mutate(move |service| service.install_release(&selected));
                        })
                        .disabled(busy),
                    ),
                )
                .into_element(),
            );
        }
        if cards.len() == 1 {
            cards.push(note(tr("plugins.no_results")).into_element());
        }
        cards
    })
}
