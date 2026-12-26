//! CloudDev project explorer and local Cloud Functions Requestor.
mod charts;
mod operation;
mod schema;
use super::console::selection::Selection;
use crate::{
    controls::{
        button, hint_tooltip, icon_button, icon_menu_action, icon_menu_radio_action,
        item_background, lucide_icon, menu_action, option_checkbox, popup_menu, primary_button,
        secondary_button, spinner_icon, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self, BottomTab,
        cloud::{self, Action, busy, edit, get},
    },
};
use nsh_base::{MenuElement, MenuEvent, h_resizable, resizable_panel, theme};
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::cloud::{Resource, *};
pub(crate) use operation::analyzer;
use std::path::Path;

fn row() -> View {
    view().flex_row().min_w(px(0.)).items_center().gap_1()
}
fn col() -> View {
    view().flex_col().min_h(px(0.)).min_w(px(0.))
}
fn label(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_size(px(12.5))
        .text_color(|| theme().foreground)
}
fn caption(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn code_output(id: &'static str, value: impl Fn() -> String + 'static) -> View {
    let content = computed(value);
    let selection = Selection::new();
    selection
        .area(col().w_full().min_w(px(0.)))
        .test_id(id)
        .on_context_menu(selection.menu("build_view.copy", move || content.get()))
        .child(
            text(move || content.get())
                .w_full()
                .min_w(px(0.))
                .font_family("monospace")
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
}
fn trigger(value: impl IntoReactive<SharedString>) -> View {
    row()
        .accessible(true)
        .cursor_pointer()
        .h(px(26.))
        .px_2()
        .rounded(px(4.))
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border)
        .hover(|s| {
            s.bg(|| theme().accent)
                .border_color(|| theme().ring.opacity(0.65))
        })
        .disabled_style(|s| {
            s.opacity(0.45)
                .bg(|| theme().muted)
                .border_color(|| theme().border)
        })
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(value)
                .min_w(px(0.))
                .flex_shrink(1.)
                .text_size(px(12.5))
                .truncate()
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }))
}
fn controlled_menu(disabled: impl Fn() -> bool + Copy + 'static) -> MenuElement {
    let open = signal(false);
    effect(move || {
        if disabled() && open.get() {
            open.set(false);
        }
    });
    popup_menu()
        .open(move || Some(open.get()))
        .on_open_change(move |event: &MenuEvent| {
            if let MenuEvent::OpenChange(value, _) = event {
                if *value && disabled() {
                    open.set(false);
                    return;
                }
                open.set(*value);
            }
        })
}
fn selector_menu(
    test_id: &'static str,
    value: impl IntoReactive<SharedString>,
    description: impl Fn() -> SharedString + Copy + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    max_w: Option<Points>,
    items: impl Fn() -> Vec<AnyElement> + 'static,
) -> MenuElement {
    let mut button = trigger(value)
        .test_id(test_id)
        .role(AccessibilityRole::Combobox)
        .focusable(move || !disabled())
        .disabled(disabled)
        .accessibility_description(description)
        .tooltip(hint_tooltip(description));
    if let Some(width) = max_w {
        button = button.max_w(width);
    }
    controlled_menu(disabled)
        .trigger(button)
        .child(dynamic(items))
}
fn entry(resource: Resource, selected: bool) -> impl IntoElement {
    let folder = matches!(resource.kind, Kind::Program | Kind::Function);
    let name = if folder {
        resource.name.clone()
    } else {
        resource
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| resource.name.clone())
    };
    let icon_name = SharedString::from(name.clone());
    let tooltip_name = icon_name.clone();
    let expanded = folder.then(|| computed(move || resource.kind == Kind::Program));
    let icon = crate::plugins::file_icon(move || icon_name.clone(), None, expanded);
    view()
        .role(AccessibilityRole::TreeItem)
        .focusable(true)
        .cursor_pointer()
        .accessibility_state(move || AccessibilityState {
            selected,
            ..Default::default()
        })
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip(tooltip_name))
        .test_id(&format!(
            "{}.{}",
            resource_key(resource.kind),
            resource.name
        ))
        .w_full()
        .h(px(24.))
        .flex_shrink_0()
        .px_2()
        .gap_1()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .bg(move || item_background(selected, false))
        .hover(move |s| s.bg(move || item_background(selected, true)))
        .on_press(move |event: &PressEvent| {
            cloud::open_resource(resource.clone(), event.clicks == 1)
        })
        .child(icon)
        .child(
            text(name)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(move || {
                    if selected {
                        theme().sidebar_primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}
fn status() -> impl IntoElement {
    col()
        .w_full()
        .min_w(px(0.))
        .gap_1()
        .child(when(busy, || {
            row()
                .flex_wrap()
                .child(spinner_icon(12., || color(theme().ring)))
                .child(caption("signing.working"))
                .child(secondary_button(tr("modals.cancel"), cloud::cancel))
        }))
        .child(when(
            || get(|s| !s.status.is_empty()),
            || {
                text(|| get(|s| SharedString::from(s.status.clone())))
                    .w_full()
                    .min_w(px(0.))
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground)
            },
        ))
}
fn setup() -> View {
    let mut body = col().w_full().gap_2().test_id("agc.guidance");
    if crate::services::app_services()
        .build
        .agc_adapter()
        .is_some()
    {
        body = body.child(caption("cloud.setup")).child(
            secondary_button(tr("agc.configure"), || {
                store::select_settings_page(store::SettingsPage::Build)
            })
            .test_id("agc.configure"),
        );
    } else {
        body = body.child(caption("agc.desktop"));
    }
    body
}

fn account() -> View {
    col()
        .gap_1()
        .child(when(
            || cloud::configured() && get(|s| s.account.is_none()),
            || {
                secondary_button(tr("cloud.connect"), cloud::connect)
                    .test_id("cloud.connect")
                    .disabled(busy)
            },
        ))
        .child(when(
            || get(|s| s.account.is_some()),
            || {
                row()
                    .child(
                        text(|| get(|s| s.account.clone().unwrap_or_default()))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                            .flex_1()
                            .truncate(),
                    )
                    .child(
                        icon_button(
                            Lucide::LogOut,
                            tr("cloud.disconnect"),
                            || false,
                            cloud::disconnect,
                        )
                        .disabled(busy),
                    )
            },
        ))
        .child(when(
            || get(|s| s.account_error.is_some()),
            || {
                text(|| get(|s| SharedString::from(s.account_error.clone().unwrap_or_default())))
                    .test_id("cloud.account-error")
                    .w_full()
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().destructive)
            },
        ))
}
fn apps_disabled() -> bool {
    get(|s| !s.can_choose_app())
}
fn app_hint() -> SharedString {
    if get(|s| !s.apps.is_empty() && !s.can_choose_app()) {
        tr("cloud.app_busy")()
    } else {
        tr("cloud.select_app")()
    }
}
fn apps() -> impl IntoElement {
    selector_menu(
        "cloud.apps",
        || {
            get(|s| {
                s.app
                    .as_ref()
                    .map(|a| SharedString::from(a.name.clone()))
                    .unwrap_or_else(tr("cloud.select_app"))
            })
        },
        app_hint,
        apps_disabled,
        None,
        || {
            get(|s| s.apps.clone())
                .into_iter()
                .map(|app| {
                    menu_action(format!("{} · {}", app.name, app.bundle), move || {
                        edit(|s| s.choose_app(&app))
                    })
                    .into_element()
                })
                .collect()
        },
    )
}
fn resource_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Program => "cloud.program",
        Kind::Function => "cloud.function",
        Kind::ObjectType => "cloud.object",
        Kind::DataEntry => "cloud.data",
        Kind::InvokeInterface => "cloud.interface",
        Kind::ArkDataUtd => "cloud.utd",
    }
}
fn draft(kind: Kind) {
    cloud::begin_draft(kind);
    let definition = get(|s| s.definition.clone());
    if matches!(kind, Kind::DataEntry | Kind::ObjectType | Kind::ArkDataUtd) {
        schema::open(kind, &definition);
    }
}
fn new_menu() -> impl IntoElement {
    let mut menu = popup_menu().trigger(
        trigger(tr("cloud.new"))
            .focusable(true)
            .test_id("cloud.new")
            .tooltip(hint_tooltip(tr("cloud.new"))),
    );
    for (kind, icon) in [
        (Kind::Program, Lucide::Folder),
        (Kind::Function, Lucide::Zap),
        (Kind::InvokeInterface, Lucide::Link),
        (Kind::ObjectType, Lucide::Table2),
        (Kind::DataEntry, Lucide::Database),
        (Kind::ArkDataUtd, Lucide::FileBraces),
    ] {
        menu = menu.child(icon_menu_action(
            Some(icon),
            tr(resource_key(kind)),
            None,
            move || draft(kind),
        ))
    }
    menu
}
fn form() -> View {
    crate::modals::dismiss_on_escape(cloud::cancel_draft);
    let kind = get(|s| s.draft.expect("the resource dialog requires a draft"));
    let (title, prompt, width) = match kind {
        Kind::Function => ("cloud.new_function", "cloud.function_name", 424.),
        Kind::ObjectType => ("cloud.new_object", "cloud.object_name", 700.),
        Kind::DataEntry | Kind::ArkDataUtd => (resource_key(kind), "cloud.name", 700.),
        _ => (resource_key(kind), "cloud.name", 424.),
    };
    let mut content = crate::controls::modal_shell(width)
        .p_3()
        .test_id("cloud.draft")
        .child(
            row().w_full().justify_center().child(
                text(tr(title))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            ),
        );
    if kind != Kind::Program {
        content = content.child(
            col().gap_2().child(label(tr(prompt))).child(
                text_field()
                    .test_id("cloud.name")
                    .w_full()
                    .auto_focus(true)
                    .readonly(cloud::creating)
                    .submit_behavior(SubmitBehavior::Submit)
                    .value(|| get(|s| s.name.clone()))
                    .on_change(|v: &str| edit(|s| s.name = v.into()))
                    .on_submit(|_: &str| cloud::create()),
            ),
        );
    }
    if matches!(kind, Kind::DataEntry | Kind::ObjectType | Kind::ArkDataUtd) {
        content = content.child(schema::designer_view(kind));
    }
    let content = content
        .child(when(
            || get(|s| !s.draft_error.is_empty()),
            || {
                text(|| get(|s| SharedString::from(s.draft_error.clone())))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(when(busy, || caption("signing.working")))
                .child(
                    secondary_button(tr("modals.cancel"), cloud::cancel_draft)
                        .min_w(px(72.))
                        .test_id("cloud.dismiss")
                        .disabled(cloud::creating),
                )
                .child(
                    primary_button(tr("modals.ok"), cloud::create)
                        .min_w(px(72.))
                        .test_id("cloud.create")
                        .disabled(|| !cloud::can_create()),
                ),
        );
    crate::controls::modal_backdrop(tr(title), content)
}
fn list() -> View {
    let (resources, selected) = get(|s| (s.files.resources.clone(), s.selected.clone()));
    let mut tree = col();
    if resources.is_empty() {
        return tree.child(secondary_button(tr("cloud.program"), || {
            draft(Kind::Program)
        }));
    }
    let mut group = None;
    for r in resources {
        if group != Some(r.kind) && r.kind != Kind::Program {
            group = Some(r.kind);
            tree = tree.child(caption(resource_key(r.kind)))
        }
        let active = selected.as_ref() == Some(&r);
        tree = tree.child(entry(r, active));
    }
    tree
}
fn mapping_name(path: &Path) -> String {
    path.components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("/")
}
fn mappings() -> impl IntoElement {
    selector_menu(
        "cloud.mapping-menu",
        || {
            get(|s| {
                s.mapping
                    .as_ref()
                    .map(|p| SharedString::from(mapping_name(p)))
                    .unwrap_or_else(tr("cloud.raw"))
            })
        },
        tr("cloud.mapping"),
        || false,
        None,
        || {
            let mut items = vec![
                menu_action(tr("cloud.raw"), || edit(|s| s.select_mapping(None))).into_element(),
            ];
            items.extend(get(|s| s.files.archives.clone()).into_iter().map(|path| {
                menu_action(mapping_name(&path), move || {
                    edit(|s| s.select_mapping(Some(path.clone())))
                })
                .into_element()
            }));
            items
        },
    )
}
fn confirm() -> View {
    col()
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .p_2()
        .gap_2()
        .bg(|| theme().background)
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            text(|| {
                get(|s| {
                    let name = s.app.as_ref().map_or("", |a| a.name.as_str());
                    let Some(action) = &s.pending else {
                        return SharedString::default();
                    };
                    let (key, target) = match action {
                        Action::Deploy(r) => ("cloud.deploy", r.name.clone()),
                        Action::Sync => ("cloud.sync", "CloudDB".into()),
                        Action::Mapping(p) => ("cloud.send", mapping_name(p)),
                    };
                    format!("{} · {target} → {name}", tr(key)()).into()
                })
            })
            .w_full()
            .min_w(px(0.))
            .text_size(px(12.5))
            .text_color(|| theme().foreground),
        )
        .child(caption("cloud.confirm"))
        .child(
            row()
                .flex_wrap()
                .child(
                    primary_button(tr("modals.ok"), cloud::confirm)
                        .test_id("cloud.confirm")
                        .disabled(busy),
                )
                .child(
                    secondary_button(tr("modals.cancel"), || edit(|s| s.pending = None))
                        .test_id("cloud.cancel-confirm")
                        .disabled(busy),
                ),
        )
}
fn no_app() -> bool {
    busy() || get(|s| s.app.is_none())
}
pub(crate) fn sidebar() -> View {
    let resources = scroll().test_id("cloud.sidebar-scroll");
    col()
        .flex_1()
        .w_full()
        .test_id("cloud.explorer")
        .child(when(|| get(|s| s.draft.is_some()), form))
        .child(
            row()
                .px_2()
                .py_1()
                .justify_between()
                .child(new_menu())
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("cloud.refresh"),
                        || false,
                        cloud::refresh,
                    )
                    .test_id("cloud.refresh-files")
                    .disabled(busy),
                ),
        )
        .child(
            resources.flex_1().min_h(px(0.)).child(
                col()
                    .w_full()
                    .p_2()
                    .gap_2()
                    .child(dynamic(list))
                    .child(
                        when(cloud::configured, || {
                            col()
                                .w_full()
                                .gap_2()
                                .child(account())
                                .child(apps())
                                .child(when(
                                    || get(|s| s.pending.is_none()),
                                    || {
                                        row()
                                            .flex_wrap()
                                            .child(
                                                secondary_button(tr("cloud.deploy"), || {
                                                    edit(|s| {
                                                        s.pending =
                                                            s.selected.clone().map(Action::Deploy)
                                                    })
                                                })
                                                .test_id("cloud.deploy")
                                                .disabled(|| {
                                                    no_app() || get(|s| s.selected.is_none())
                                                }),
                                            )
                                            .child(
                                                secondary_button(tr("cloud.sync"), || {
                                                    edit(|s| s.pending = Some(Action::Sync))
                                                })
                                                .disabled(no_app),
                                            )
                                    },
                                ))
                                .child(caption("cloud.mapping"))
                                .child(mappings())
                                .child(
                                    secondary_button(tr("cloud.send"), || {
                                        edit(|s| s.pending = s.mapping.clone().map(Action::Mapping))
                                    })
                                    .disabled(|| {
                                        no_app()
                                            || get(|s| s.mapping.is_none() || s.pending.is_some())
                                    }),
                                )
                                .child(when(
                                    || get(|s| s.app.is_some()),
                                    || {
                                        option_checkbox(
                                            "cloud.auto",
                                            || get(|s| s.auto_upload),
                                            cloud::allow_upload,
                                        )
                                    },
                                ))
                                .child(
                                    row()
                                        .flex_wrap()
                                        .child(secondary_button(
                                            tr("signing.upload"),
                                            crate::windows::signing::open_upload,
                                        ))
                                        .child(
                                            secondary_button(tr("cloud.review"), cloud::review)
                                                .disabled(no_app),
                                        ),
                                )
                        })
                        .otherwise(setup),
                    )
                    .child(status()),
            ),
        )
        .child(when(
            || cloud::configured() && get(|s| s.pending.is_some()),
            confirm,
        ))
}
fn functions_disabled() -> bool {
    busy() || get(|s| !s.has_functions())
}
fn function_hint() -> SharedString {
    if busy() {
        tr("cloud.function_busy")()
    } else if get(|s| !s.has_functions()) {
        tr("cloud.no_functions")()
    } else {
        tr("cloud.select_function")()
    }
}
fn functions() -> impl IntoElement {
    selector_menu(
        "cloud.functions",
        || {
            get(|s| {
                if s.function.is_empty() {
                    tr("cloud.function")()
                } else {
                    s.function.clone().into()
                }
            })
        },
        function_hint,
        functions_disabled,
        Some(px(240.)),
        || {
            get(|s| s.files.resources.clone())
                .into_iter()
                .filter(|r| r.kind == Kind::Function)
                .map(|resource| {
                    let name = resource.name.clone();
                    let selected = name.clone();
                    icon_menu_radio_action(
                        move || get(|s| s.function == selected),
                        name.clone(),
                        move || {
                            if !busy() {
                                cloud::request(name.clone())
                            }
                        },
                    )
                    .test_id(&format!("cloud.requestor.function.{}", resource.name))
                    .into_element()
                })
                .collect()
        },
    )
}
fn unavailable() -> bool {
    busy() || get(|s| s.function.is_empty())
}
fn requestor_notice_banner() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .p_2()
        .rounded(move || theme().radius)
        .bg(move || crate::theme::warning().opacity(0.12))
        .border_1()
        .border_color(crate::theme::warning)
        .flex_row()
        .items_start()
        .gap_1p5()
        .test_id("cloud.requestor-notice")
        .child(lucide_icon(Lucide::TriangleExclamationPoint, 13., || {
            color(crate::theme::warning())
        }))
        .child(
            text(|| {
                get(|s| {
                    s.requestor_notice
                        .as_ref()
                        .map(|n| SharedString::from(n.message()))
                        .unwrap_or_default()
                })
            })
            .flex_1()
            .min_w(px(0.))
            .text_size(px(12.))
            .line_height(LineHeight::Normal)
            .text_color(|| theme().foreground),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("modals.close"),
                || false,
                || edit(|s| s.requestor_notice = None),
            )
            .test_id("cloud.dismiss-requestor-notice")
            .w(px(20.))
            .h(px(20.)),
        )
}
pub(crate) fn requestor() -> View {
    col()
        .size_full()
        .test_id("cloud.requestor")
        .child(
            super::panel_toolbar()
                .child(super::panel_title(BottomTab::Requestor))
                .child(
                    row()
                        .child(functions())
                        .child(
                            icon_button(
                                Lucide::Play,
                                tr("toolbar.run"),
                                || false,
                                || cloud::invoke(false),
                            )
                            .test_id("cloud.run")
                            .disabled(unavailable),
                        )
                        .child(
                            icon_button(
                                Lucide::Bug,
                                tr("toolbar.debug"),
                                || false,
                                || cloud::invoke(true),
                            )
                            .test_id("cloud.debug")
                            .disabled(|| {
                                unavailable() || store::build_busy() || store::debug_active()
                            }),
                        ),
                )
                .child(super::hide_tool()),
        )
        .child(
            col()
                .flex_1()
                .w_full()
                .p_2()
                .bg(|| theme().background)
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel().min_size(px(140.)).child(
                                col()
                                    .size_full()
                                    .pr_1()
                                    .gap_1()
                                    .child(caption("cloud.body"))
                                    .child(
                                        text_field()
                                            .flex_1()
                                            .w_full()
                                            .multiline(true)
                                            .font_family("monospace")
                                            .placeholder("{}")
                                            .test_id("cloud.body")
                                            .value(|| get(|s| s.body.clone()))
                                            .on_change(|v: &str| edit(|s| s.body = v.into())),
                                    ),
                            ),
                        )
                        .child(
                            resizable_panel().min_size(px(140.)).child(
                                col()
                                    .size_full()
                                    .pl_1()
                                    .gap_1()
                                    .test_id("cloud.response-pane")
                                    .child(caption("cloud.response"))
                                    .child(when(
                                        || get(|s| s.requestor_notice.is_some()),
                                        requestor_notice_banner,
                                    ))
                                    .child(when(
                                        || get(|s| s.requestor_error.is_some()),
                                        || {
                                            view()
                                                .w_full()
                                                .min_w(px(0.))
                                                .test_id("cloud.requestor-error")
                                                .child(super::error_banner(|| {
                                                    get(|s| {
                                                        SharedString::from(
                                                            s.requestor_error
                                                                .clone()
                                                                .unwrap_or_default(),
                                                        )
                                                    })
                                                }))
                                        },
                                    ))
                                    .child(
                                        scroll().flex_1().min_h(px(0.)).child(
                                            col()
                                                .w_full()
                                                .min_w(px(0.))
                                                .gap_1()
                                                .child(when(
                                                    || {
                                                        get(|s| {
                                                            s.response.is_empty()
                                                                && s.requestor_error.is_none()
                                                                && s.requestor_notice.is_none()
                                                        }) && !busy()
                                                    },
                                                    || {
                                                        text(|| {
                                                            if get(|s| !s.has_functions()) {
                                                                tr("cloud.no_functions")()
                                                            } else {
                                                                tr("cloud.response_empty")()
                                                            }
                                                        })
                                                        .w_full()
                                                        .min_w(px(0.))
                                                        .text_size(px(12.))
                                                        .text_color(|| theme().muted_foreground)
                                                        .test_id("cloud.response-empty")
                                                    },
                                                ))
                                                .child(code_output("cloud.response", || {
                                                    get(|s| s.response.clone())
                                                })),
                                        ),
                                    )
                                    .child(status()),
                            ),
                        ),
                ),
        )
}
