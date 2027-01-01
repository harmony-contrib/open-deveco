//! Build and tool preferences share the Settings draft. The tool editor has
//! a nested draft so cancelling a tool does not discard other page edits.
use super::*;
use crate::{
    controls::{config_menu, config_menu_with_test_id, menu_action, option_checkbox},
    modals::dialogs::form_row,
};
use open_deveco_core::model::developer_tools::*;
use std::{collections::HashSet, path::Path};

pub(super) fn labels(page: SettingsPage) -> &'static [&'static str] {
    use SettingsPage::*;
    match page {
        Debugger => &[
            "developer.skip_sdk",
            "developer.smart_step",
            "developer.port",
            "developer.packets",
            "developer.swap",
        ],
        Ohpm => &[
            "developer.registry",
            "developer.proxy",
            "developer.ohpm_path",
        ],
        ExternalTools => &[
            "developer.add",
            "developer.program",
            "developer.arguments",
            "developer.directory",
            "tool_console.show",
            "tool_console.stdout",
            "tool_console.stderr",
        ],
        GraphicsProfiler => &[
            "graphics_profiler.executable",
            "graphics_profiler.count",
            "graphics_profiler.scope",
            "graphics_profiler.ref_all",
            "graphics_profiler.verify",
        ],
        Hvigor => &[
            "developer.wrapper",
            "developer.offline",
            "developer.log",
            "hvigor.daemon",
        ],
        AutoSync => &["developer.sync", "trust.section", "trust.hint"],
        _ => &[],
    }
}

fn valid_tool(tool: &ExternalTool) -> bool {
    !tool.name.trim().is_empty()
        && !tool.name.chars().any(char::is_control)
        && tool.workspace.is_absolute()
        && tool.approved_program().is_some()
        && tool.arguments.iter().all(|arg| !arg.contains('\0'))
        && (tool.directory.is_empty()
            || Path::new(&tool.directory).is_absolute()
            || tool.directory == "$ProjectFileDir$"
            || tool.directory.starts_with("$ProjectFileDir$/"))
}

fn valid_endpoint(raw: &str, allow_path: bool) -> bool {
    let raw = raw.trim();
    if raw.is_empty() {
        return true;
    }
    let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
    else {
        return false;
    };
    if rest.contains(['@', '?', '#', '\\'])
        || rest.contains(char::is_whitespace)
        || rest.contains(char::is_control)
    {
        return false;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !allow_path && !path.is_empty() {
        return false;
    }
    let valid_port = |port: &str| {
        port.parse::<u16>().is_ok_and(|n| n > 0) && port.bytes().all(|b| b.is_ascii_digit())
    };
    if let Some(ip) = authority.strip_prefix('[') {
        return ip.split_once(']').is_some_and(|(addr, rest)| {
            addr.parse::<std::net::Ipv6Addr>().is_ok()
                && (rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let host = if let Some((host, port)) = authority.split_once(':') {
        if !valid_port(port) {
            return false;
        }
        host
    } else {
        authority
    };
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

pub(super) fn validate(prefs: &DeveloperToolPreferences) -> Result<(), String> {
    if !valid_endpoint(&store::draft_ohpm_registry(), true) {
        return Err(nsh_core::t!("developer.bad_registry"));
    }
    if !valid_endpoint(&prefs.ohpm.proxy, false) {
        return Err(nsh_core::t!("developer.bad_proxy"));
    }
    if prefs.debugger.lldb_port == Some(0) {
        return Err(nsh_core::t!("run_config.invalid_port"));
    }
    if !prefs.memory.valid_applied() {
        return Err(nsh_core::t!("developer.invalid_memory"));
    }
    let mut names = HashSet::new();
    for t in &prefs.external_tools {
        if !valid_tool(t) || !names.insert((&t.workspace, &t.name)) {
            return Err(nsh_core::t!("developer.invalid"));
        }
    }
    if let Err(key) = prefs.graphics_profiler.validate() {
        return Err(nsh_core::t!(key));
    }
    Ok(())
}

fn read<T>(get: impl FnOnce(&DeveloperToolPreferences) -> T) -> T {
    store::draft_pref(|p| get(&p.developer_tools))
}
fn update(edit: impl FnOnce(&mut DeveloperToolPreferences)) {
    store::edit_pref(|p| edit(&mut p.developer_tools))
}
fn heading(key: &'static str) -> View {
    view()
        .w_full()
        .py_2()
        .child(text(tr(key)).font_weight(FontWeight::SEMIBOLD))
}
fn note(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .whitespace_normal()
        .text_color(|| theme().muted_foreground)
        .text_size(px(12.))
}
fn field(
    key: &'static str,
    get: impl Fn() -> String + 'static,
    set: impl Fn(String) + 'static,
) -> View {
    form_row(
        key,
        text_field()
            .test_id(key)
            .w_full()
            .value(get)
            .on_change(move |v: &str| set(v.to_owned())),
    )
}
fn path_field(
    key: &'static str,
    kind: PathPickerKind,
    get: impl Fn() -> String + Copy + 'static,
    set: impl Fn(String) + Copy + 'static,
) -> View {
    form_row(
        key,
        view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .gap_1()
            .items_center()
            .child(
                text_field()
                    .test_id(key)
                    .min_w(px(0.))
                    .flex_1()
                    .value(get)
                    .on_change(move |v: &str| set(v.to_owned())),
            )
            .child(icon_button(
                Lucide::FolderOpen,
                tr("interaction.browse_label"),
                || false,
                move || open_field_picker(kind, nsh_core::t!(key), get(), set),
            )),
    )
}

fn choice<T: Copy + Eq + 'static, const N: usize>(
    key: &'static str,
    choices: [(T, &'static str); N],
    get: impl Fn() -> T + Copy + 'static,
    set: impl Fn(T) + Copy + 'static,
) -> View {
    form_row(
        key,
        config_menu_with_test_id(
            Lucide::Settings,
            move || {
                let selected = get();
                tr(choices.iter().find(|(v, _)| *v == selected).unwrap().1)()
            },
            || px(285.),
            Some(key),
            choices
                .into_iter()
                .map(|(value, label)| menu_action(tr(label), move || set(value)).into_element())
                .collect(),
        ),
    )
}
fn form() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_3()
        .pt_3()
        .text_size(px(13.))
}

pub(super) fn page(page: SettingsPage) -> AnyElement {
    use SettingsPage::*;
    macro_rules! check {
        ($label:literal,$group:ident.$name:ident) => {
            option_checkbox(
                $label,
                || read(|p| p.$group.$name),
                |v| update(|p| p.$group.$name = v),
            )
        };
    }
    match page {
        Debugger => {
            let port = signal(read(|p| {
                p.debugger
                    .lldb_port
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            }));
            form()
                .child(heading("developer.stepping"))
                .child(check!("developer.smart_step", debugger.smart_step))
                .child(check!("developer.skip_sdk", debugger.skip_sdk))
                .child(heading("developer.native"))
                .child(field(
                    "developer.port",
                    move || port.get(),
                    move |s| {
                        let n = if s.is_empty() {
                            None
                        } else {
                            Some(s.parse().unwrap_or(0))
                        };
                        port.set(s);
                        update(|p| p.debugger.lldb_port = n);
                    },
                ))
                .child(when(
                    || read(|p| p.debugger.lldb_port == Some(0)),
                    || note("run_config.invalid_port"),
                ))
                .child(note("developer.port_hint"))
                .child(check!("developer.packets", debugger.log_packets))
                .child(heading("developer.hot_reload"))
                .child(choice(
                    "developer.swap",
                    [
                        (HotSwap::Configuration, "developer.profile"),
                        (HotSwap::OnSave, "developer.on_save"),
                        (HotSwap::Manual, "developer.manual"),
                    ],
                    || read(|p| p.debugger.hot_swap),
                    |v| update(|p| p.debugger.hot_swap = v),
                ))
                .into_element()
        }
        Ohpm => form()
            .child(path_field(
                "developer.ohpm_path",
                PathPickerKind::File,
                store::draft_ohpm_path,
                store::set_draft_ohpm_path,
            ))
            .child(field(
                "developer.registry",
                store::draft_ohpm_registry,
                store::set_draft_ohpm_registry,
            ))
            .child(field(
                "developer.proxy",
                || read(|p| p.ohpm.proxy.clone()),
                |v| update(|p| p.ohpm.proxy = v),
            ))
            .child(note("developer.registry_hint"))
            .into_element(),
        Hvigor => form()
            .child(heading("developer.general"))
            .child(path_field(
                "developer.wrapper",
                PathPickerKind::File,
                store::draft_hvigorw_path,
                store::set_draft_hvigorw_path,
            ))
            .child(choice(
                "developer.log",
                [
                    (None, "developer.default_log"),
                    (Some(HvigorLogLevel::Debug), "developer.debug"),
                    (Some(HvigorLogLevel::Info), "developer.info"),
                    (Some(HvigorLogLevel::Warn), "developer.warn"),
                    (Some(HvigorLogLevel::Error), "developer.error"),
                ],
                || read(|p| p.hvigor.log_level),
                |v| update(|p| p.hvigor.log_level = v),
            ))
            .child(option_checkbox(
                "hvigor.daemon",
                store::hvigor_daemon_enabled,
                store::set_hvigor_daemon_enabled,
            ))
            .child(check!("developer.offline", hvigor.offline))
            .into_element(),
        AutoSync => form()
            .child(option_checkbox(
                "developer.sync",
                || {
                    let root = store::current_project_root();
                    read(|p| p.auto_sync.contains(&root))
                },
                |on| {
                    let root = store::current_project_root();
                    update(|p| {
                        if on {
                            p.auto_sync.insert(root);
                        } else {
                            p.auto_sync.remove(&root);
                        }
                    });
                },
            ))
            .child(note("developer.sync_hint"))
            .child(option_checkbox(
                "developer.cmake_sync",
                || {
                    let root = store::current_project_root();
                    read(|p| p.cmake_sync.contains(&root))
                },
                |on| {
                    let root = store::current_project_root();
                    update(|p| {
                        if on {
                            p.cmake_sync.insert(root);
                        } else {
                            p.cmake_sync.remove(&root);
                        }
                    });
                },
            ))
            .child(note("developer.cmake_hint"))
            .child(heading("trust.section"))
            .child(note("trust.hint"))
            .child(
                when(store::project_trusted, || {
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(tr("trust.status_trusted"))
                                .flex_1()
                                .whitespace_normal()
                                .text_size(px(12.)),
                        )
                        .child(
                            secondary_button(
                                tr("trust.revoke"),
                                store::revoke_current_project_trust,
                            )
                            .test_id("trust-revoke"),
                        )
                })
                .otherwise(|| {
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(tr("trust.status_safe"))
                                .flex_1()
                                .whitespace_normal()
                                .text_size(px(12.)),
                        )
                        .child(
                            secondary_button(
                                tr("trust.trust_project"),
                                store::trust_current_project,
                            )
                            .test_id("trust-settings"),
                        )
                }),
            )
            .into_element(),
        ExternalTools => tools().into_element(),
        GraphicsProfiler => graphics_profiler().into_element(),
        _ => unreachable!(),
    }
}

fn graphics_profiler() -> View {
    use open_deveco_core::GraphicsCaptureScope;
    let count = signal(read(|p| p.graphics_profiler.capture_count.to_string()));
    form()
        .child(heading("graphics_profiler.title"))
        .child(path_field(
            "graphics_profiler.executable",
            PathPickerKind::File,
            move || read(|p| p.graphics_profiler.executable.clone()),
            move |v| update(|p| p.graphics_profiler.executable = v),
        ))
        .child(note("graphics_profiler.executable_hint"))
        .child(field(
            "graphics_profiler.count",
            move || count.get(),
            move |raw| {
                count.set(raw.clone());
                let parsed = raw.trim().parse::<u32>().unwrap_or(0);
                let bounded = parsed.clamp(1, 10) as u8;
                update(|p| p.graphics_profiler.capture_count = bounded);
            },
        ))
        .child(note("graphics_profiler.count_hint"))
        .child(choice(
            "graphics_profiler.scope",
            [
                (
                    GraphicsCaptureScope::NextPresent,
                    "graphics_profiler.scope_next",
                ),
                (
                    GraphicsCaptureScope::RelatedPresents,
                    "graphics_profiler.scope_related",
                ),
            ],
            || read(|p| p.graphics_profiler.scope),
            |v| update(|p| p.graphics_profiler.scope = v),
        ))
        .child(option_checkbox(
            "graphics_profiler.ref_all",
            || read(|p| p.graphics_profiler.ref_all_resources),
            |v| update(|p| p.graphics_profiler.ref_all_resources = v),
        ))
        .child(option_checkbox(
            "graphics_profiler.verify",
            || read(|p| p.graphics_profiler.verify_buffer_access),
            |v| update(|p| p.graphics_profiler.verify_buffer_access = v),
        ))
        .child(note("graphics_profiler.verify_hint"))
}

#[derive(Clone, PartialEq)]
struct Draft {
    original: Option<ExternalTool>,
    tool: ExternalTool,
    args: String,
}

fn tools() -> View {
    let dialog = signal(None::<Draft>);
    let selected = signal(String::new());
    let current = move || {
        let root = store::current_project_root();
        read(|p| {
            p.external_tools
                .iter()
                .find(|t| t.workspace == root && selected.with(|name| name == &t.name))
                .cloned()
        })
    };
    let inactive = move || current().is_none();
    let open = move |copy: bool| {
        if let Some(mut tool) = current() {
            let original = (!copy).then(|| tool.clone());
            if copy {
                tool.name.clear();
                tool.approved_project_program = None;
            }
            dialog.set(Some(Draft {
                original,
                args: shell_words::join(&tool.arguments),
                tool,
            }));
        }
    };
    form()
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_1()
                .items_center()
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("developer.add"),
                        || false,
                        move || {
                            dialog.set(Some(Draft {
                                original: None,
                                args: String::new(),
                                tool: ExternalTool {
                                    workspace: store::current_project_root(),
                                    group: nsh_core::t!("settings_categories.external_tools"),
                                    directory: "$ProjectFileDir$".into(),
                                    ..Default::default()
                                },
                            }))
                        },
                    )
                    .test_id("tool.add")
                    .disabled(|| !store::current_project_root().is_absolute()),
                )
                .child(
                    icon_button(
                        Lucide::Minus,
                        tr("developer.remove"),
                        || false,
                        move || {
                            if let Some(tool) = current() {
                                update(|p| p.external_tools.retain(|t| t != &tool));
                                selected.set(String::new());
                            }
                        },
                    )
                    .disabled(inactive),
                )
                .child(
                    icon_button(
                        Lucide::Pencil,
                        tr("developer.edit"),
                        || false,
                        move || open(false),
                    )
                    .disabled(inactive),
                )
                .child(
                    icon_button(
                        Lucide::Copy,
                        tr("developer.copy"),
                        || false,
                        move || open(true),
                    )
                    .disabled(inactive),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .border_1()
                .border_color(|| theme().border)
                .min_h(px(165.))
                .child(dynamic(move || {
                    let root = store::current_project_root();
                    let list = read(|p| {
                        p.external_tools
                            .iter()
                            .filter(|t| t.workspace == root)
                            .cloned()
                            .collect::<Vec<_>>()
                    });
                    if list.is_empty() {
                        return vec![view().p_3().child(note("developer.empty")).into_element()];
                    }
                    list.into_iter()
                        .map(|tool| {
                            let name = tool.name.clone();
                            let label = tool.name.clone();
                            let active = move || selected.with(|s| s == &name);
                            crate::controls::button()
                                .w_full()
                                .h(px(29.))
                                .px_2()
                                .flex_row()
                                .gap_2()
                                .items_center()
                                .bg(move || crate::controls::item_background(active(), false))
                                .hover(|s| s.bg(|| theme().accent))
                                .on_press(move || selected.set(tool.name.clone()))
                                .child(text(tool.group).text_color(|| theme().muted_foreground))
                                .child(text(label).font_weight(FontWeight::MEDIUM))
                                .child(text(tool.description).truncate())
                                .into_element()
                        })
                        .collect()
                })),
        )
        .child(note("tool_console.hint"))
        .child(tool_window(
            "external-tool",
            WindowKind::Dialog,
            (680., 620.),
            move || {
                tr_string(
                    if dialog.with(|d| d.as_ref().is_some_and(|d| d.original.is_some())) {
                        "developer.edit"
                    } else {
                        "developer.create"
                    },
                )()
            },
            move || dialog.with(Option::is_some),
            move |show| {
                if !show {
                    dialog.set(None)
                }
            },
            move || editor(dialog, selected),
        ))
}

#[derive(Clone, Copy, PartialEq)]
enum MacroTarget {
    Program,
    Arguments,
    Directory,
}

fn program_changed(draft: &mut Draft, value: String) {
    if draft.tool.program != value {
        draft.tool.approved_project_program = None;
        draft.tool.program = value;
    }
}

fn tool_option(
    dialog: Signal<Option<Draft>>,
    key: &'static str,
    get: fn(&ExternalTool) -> bool,
    set: fn(&mut ExternalTool, bool),
    stream: bool,
) -> impl IntoElement {
    crate::controls::state_checkbox(
        tr(key),
        move || {
            if dialog.with(|d| d.as_ref().is_some_and(|d| get(&d.tool))) {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        move || stream && !dialog.with(|d| d.as_ref().is_some_and(|d| d.tool.console.show_output)),
        move |value| {
            dialog.update(|d| {
                if let Some(d) = d {
                    set(&mut d.tool, value);
                }
            })
        },
    )
}

fn editor(dialog: Signal<Option<Draft>>, selected: Signal<String>) -> impl IntoElement {
    let dismiss = move || dialog.set(None);
    crate::modals::dismiss_on_escape(dismiss);
    let edit = move |f: fn(&mut Draft, String), value: String| {
        dialog.update(|d| {
            if let Some(d) = d {
                f(d, value)
            }
        })
    };
    let get = move |f: fn(&Draft) -> &String| {
        dialog.with(|d| d.as_ref().map(f).cloned().unwrap_or_default())
    };
    let candidate = move || {
        let mut d = dialog.get()?;
        d.tool.name = d.tool.name.trim().into();
        d.tool.arguments = shell_words::split(&d.args).ok()?;
        if !valid_tool(&d.tool)
            || read(|p| {
                p.external_tools.iter().any(|t| {
                    t.workspace == d.tool.workspace
                        && t.name == d.tool.name
                        && Some(t) != d.original.as_ref()
                })
            })
        {
            return None;
        }
        Some(d)
    };
    let ok = move || {
        let Some(d) = candidate() else { return };
        selected.set(d.tool.name.clone());
        update(|p| {
            if let Some(original) = d.original {
                if let Some(t) = p.external_tools.iter_mut().find(|t| **t == original) {
                    *t = d.tool;
                }
            } else {
                p.external_tools.push(d.tool);
            }
        });
        dismiss();
    };
    let advanced = signal(false);
    let macros = move |target: MacroTarget| {
        config_menu(
            Lucide::Plus,
            tr("developer.macros"),
            || px(174.),
            ["$ProjectFileDir$", "$ProjectName$"]
                .into_iter()
                .filter(move |name| target == MacroTarget::Arguments || *name == "$ProjectFileDir$")
                .map(|name| {
                    menu_action(name, move || {
                        dialog.update(|v| {
                            if let Some(d) = v {
                                match target {
                                    MacroTarget::Program => {
                                        let suffix = Path::new(&d.tool.program)
                                            .strip_prefix(&d.tool.workspace)
                                            .ok()
                                            .map(|s| s.to_string_lossy().replace('\\', "/"))
                                            .unwrap_or_default();
                                        program_changed(d, format!("{name}/{suffix}"));
                                    }
                                    MacroTarget::Directory => d.tool.directory = name.into(),
                                    MacroTarget::Arguments => {
                                        if !d.args.is_empty() {
                                            d.args.push(' ')
                                        }
                                        d.args.push_str(name);
                                    }
                                }
                            }
                        })
                    })
                    .into_element()
                })
                .collect(),
        )
    };
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Settings,
            tr("developer.tool_settings"),
            None,
        ))
        .child(super::page(
            form()
                .px_4()
                .child(field(
                    "developer.name",
                    move || get(|d| &d.tool.name),
                    move |v| edit(|d, v| d.tool.name = v, v),
                ))
                .child(field(
                    "developer.group",
                    move || get(|d| &d.tool.group),
                    move |v| edit(|d, v| d.tool.group = v, v),
                ))
                .child(field(
                    "developer.description",
                    move || get(|d| &d.tool.description),
                    move |v| edit(|d, v| d.tool.description = v, v),
                ))
                .child(heading("developer.tool_settings"))
                .child(path_field(
                    "developer.program",
                    PathPickerKind::File,
                    move || get(|d| &d.tool.program),
                    move |v| edit(program_changed, v),
                ))
                .child(macros(MacroTarget::Program))
                .child(when(
                    move || {
                        dialog.with(|d| {
                            d.as_ref()
                                .is_some_and(|d| d.tool.project_program_path().is_some())
                        })
                    },
                    move || {
                        view()
                            .w_full()
                            .flex_col()
                            .gap_1()
                            .child(
                                text(move || {
                                    dialog
                                        .with(|d| {
                                            d.as_ref().and_then(|d| d.tool.project_program_path())
                                        })
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default()
                                })
                                .whitespace_normal(),
                            )
                            .child(tool_option(
                                dialog,
                                "tool_console.approve",
                                |t| t.approved_project_program.is_some(),
                                |t, approve| {
                                    t.approved_project_program = if approve {
                                        t.project_program_path()
                                    } else {
                                        None
                                    }
                                },
                                false,
                            ))
                    },
                ))
                .child(field(
                    "developer.arguments",
                    move || get(|d| &d.args),
                    move |v| edit(|d, v| d.args = v, v),
                ))
                .child(macros(MacroTarget::Arguments))
                .child(path_field(
                    "developer.directory",
                    PathPickerKind::Folder,
                    move || get(|d| &d.tool.directory),
                    move |v| edit(|d, v| d.tool.directory = v, v),
                ))
                .child(macros(MacroTarget::Directory))
                .child(secondary_button(tr("developer.advanced"), move || {
                    advanced.update(|v| *v = !*v)
                }))
                .child(when(
                    move || advanced.get(),
                    move || {
                        view()
                            .w_full()
                            .flex_col()
                            .gap_2()
                            .child(tool_option(
                                dialog,
                                "developer.synchronize",
                                |t| t.synchronize,
                                |t, v| t.synchronize = v,
                                false,
                            ))
                            .child(tool_option(
                                dialog,
                                "tool_console.show",
                                |t| t.console.show_output,
                                |t, v| t.console.show_output = v,
                                false,
                            ))
                            .child(
                                view()
                                    .w_full()
                                    .pl_5()
                                    .flex_col()
                                    .gap_2()
                                    .child(tool_option(
                                        dialog,
                                        "tool_console.stdout",
                                        |t| t.console.activate_stdout,
                                        |t, v| t.console.activate_stdout = v,
                                        true,
                                    ))
                                    .child(tool_option(
                                        dialog,
                                        "tool_console.stderr",
                                        |t| t.console.activate_stderr,
                                        |t, v| t.console.activate_stderr = v,
                                        true,
                                    )),
                            )
                    },
                ))
                .child(when(
                    move || candidate().is_none(),
                    || note("developer.invalid"),
                )),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .justify_end()
                .p_3()
                .gap_2()
                .child(secondary_button(tr("modals.cancel"), dismiss))
                .child(primary_button(tr("modals.ok"), ok).disabled(move || candidate().is_none())),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_the_program_invalidates_even_a_previously_confirmed_macro() {
        let mut draft = Draft {
            original: None,
            args: String::new(),
            tool: ExternalTool {
                name: "Review".into(),
                workspace: std::env::temp_dir(),
                program: "$ProjectFileDir$/bin/review".into(),
                ..Default::default()
            },
        };
        assert!(!valid_tool(&draft.tool));
        draft.tool.approved_project_program = draft.tool.project_program_path();
        assert!(valid_tool(&draft.tool));
        let original = draft.tool.program.clone();
        program_changed(&mut draft, "$ProjectFileDir$/other".into());
        program_changed(&mut draft, original);
        assert!(!valid_tool(&draft.tool));
    }

    #[test]
    fn registry_and_proxy_validate_host_ports_and_credentials_before_saving() {
        for input in [
            "",
            "http://localhost:8080",
            "https://[::1]:443",
            "https://packages.example.org/",
        ] {
            assert!(valid_endpoint(input, false), "{input}");
        }
        assert!(valid_endpoint("https://packages.example.org/api", true));
        assert!(!valid_endpoint("https://packages.example.org/api", false));
        for input in [
            "http://:90",
            "http://x:65536",
            "https:///path",
            "http://user:pw@x",
            "https://a?b",
            "https://#fragment",
            "ftp://server",
            "https://x:0",
            "http://[::1",
            "https://a..b",
        ] {
            assert!(!valid_endpoint(input, true), "{input}");
        }
    }
}

#[cfg(test)]
mod dialog_tests {
    use super::*;
    #[component]
    fn ToolEditorFixture() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        store::select_settings_page(SettingsPage::ExternalTools);
        let selected = signal(String::new());
        let dialog = signal(None::<Draft>);
        view()
            .size_full()
            .flex_col()
            .child(when(
                move || dialog.with(Option::is_none),
                move || {
                    view()
                        .flex_col()
                        .child(secondary_button("New fixture", move || {
                            dialog.set(Some(Draft {
                                original: None,
                                args: String::new(),
                                tool: ExternalTool {
                                    workspace: std::env::temp_dir(),
                                    program: std::env::current_exe().unwrap().display().to_string(),
                                    ..Default::default()
                                },
                            }))
                        }))
                        .child(secondary_button(
                            "Discard work",
                            store::close_settings_modal,
                        ))
                        .child(text(|| {
                            format!("{} pending", read(|p| p.external_tools.len()))
                        }))
                        .child(text(|| {
                            format!(
                                "{} saved",
                                store::editor_pref(|p| p.developer_tools.external_tools.len())
                            )
                        }))
                },
            ))
            .child(when(
                move || dialog.with(Option::is_some),
                move || editor(dialog, selected),
            ))
    }

    #[test]
    fn cancelling_nested_external_tools_keeps_only_the_confirmed_draft() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(840.), px(980.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ToolEditorFixture>())
        })
        .expect("external tools");
        ui.wait_for("0 pending")?;
        ui.press("New fixture")?;
        ui.wait_for("id:developer.name")?;
        assert!(!ui.screen().enabled("OK")?);
        ui.type_text("id:developer.name", "Inspect")?;
        ui.type_text("id:developer.arguments", "\"one file\"")?;
        ui.press("Show Advanced Options")?;
        let stdout = "Activate console on message in stdout";
        let stderr = "Activate console on message in stderr";
        ui.wait_for(stdout)?;
        ui.press("Show output in console")?;
        assert!(!ui.screen().enabled(stdout)?);
        assert!(!ui.screen().enabled(stderr)?);
        ui.press("Show output in console")?;
        assert!(ui.screen().enabled(stdout)?);
        ui.press(stderr)?;
        ui.press("OK")?;
        ui.wait_for("1 pending")?;
        ui.wait_for("0 saved")?;
        ui.press("New fixture")?;
        ui.wait_for("id:developer.name")?;
        ui.type_text("id:developer.name", "Inspect")?;
        assert!(!ui.screen().enabled("OK")?);
        ui.press("Cancel")?;
        ui.wait_for("1 pending")?;
        ui.press("Discard work")?;
        ui.wait_for("0 pending")?;
        ui.wait_for("0 saved")
    }
}
