//! Inspection profiles have their own picker and name dialog within Settings.
use super::*;
use crate::controls::{icon_menu, icon_menu_radio_action, menu_divider};
use open_deveco_core::model::InspectionProfile;
use quality::profiles as model;

mod transfer;

type Rules = Signal<quality::Draft<Vec<open_deveco_core::LintRuleInfo>>>;

pub(super) fn reset_transfer() {
    transfer::reset();
}

fn name(id: &InspectionProfile) -> SharedString {
    match id {
        InspectionProfile::Project => tr("editor_options.project")(),
        InspectionProfile::Default => tr("editor_options.default")(),
        InspectionProfile::Named(name) => name.clone().into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Copy,
    Rename,
    Delete,
    Export,
    Import,
}
impl Action {
    fn key(self) -> &'static str {
        match self {
            Self::Copy => "editor_options.copy_profile",
            Self::Rename => "editor_options.rename_profile",
            Self::Delete => "editor_options.delete_profile",
            Self::Export => "editor_options.export_profile",
            Self::Import => "editor_options.import_profile",
        }
    }
}

pub(super) fn bar(rules: Rules) -> View {
    let profiles = computed(model::current);
    let disabled = move || profiles.with(|p| !matches!(p.active, InspectionProfile::Named(_)));
    let open = signal(None::<Action>);
    let label = move || profiles.with(|p| name(&p.active));
    let selector = dynamic(move || {
        let snapshot = profiles.get();
        let choices = [InspectionProfile::Project, InspectionProfile::Default]
            .into_iter()
            .chain(snapshot.named.into_keys().map(InspectionProfile::Named))
            .map(|id| {
                let selected = id == snapshot.active;
                icon_menu_radio_action(
                    move || selected,
                    name(&id),
                    move || model::select(rules, id.clone()),
                )
                .into_element()
            })
            .collect();
        config_menu(Lucide::List, label, || px(280.), choices)
    });
    let mut menu = icon_menu(Lucide::Settings, "editor_options.manage_profiles", 26.);
    for action in [Action::Copy, Action::Rename, Action::Delete] {
        menu = menu.child(
            menu_action(tr(action.key()), move || open.set(Some(action)))
                .disabled(move || action != Action::Copy && disabled()),
        );
    }
    menu = menu
        .child(menu_divider())
        .child(menu_action(tr(Action::Export.key()), move || {
            transfer::export(rules)
        }))
        .child(menu_action(tr(Action::Import.key()), move || {
            transfer::open_import(rules)
        }));
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr("editor_options.profile")).text_size(px(13.)))
        .child(view().min_w(px(0.)).child(selector))
        .child(menu)
        .child(transfer::dialog(rules))
        .child(tool_window(
            "settings-inspection-profile",
            WindowKind::Dialog,
            (360., 188.),
            move || tr_string(open.get().unwrap_or(Action::Copy).key())(),
            move || open.get().is_some(),
            move |v| {
                if !v {
                    open.set(None)
                }
            },
            move || dialog(rules, open),
        ))
}

pub(super) fn policy(rules: Rules) -> View {
    let profiles = computed(model::current);
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .pt_3()
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            crate::controls::option_checkbox(
                "settings.inspections_disable_new",
                move || profiles.with(|p| p.disable_new_rules(&p.active)),
                move |checked| model::set_disable_new(rules, checked),
            )
            .test_id("inspections.disable-new"),
        )
        .child(
            text(tr("settings.inspections_disable_new_hint"))
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        )
}

fn dialog(rules: Rules, open: Signal<Option<Action>>) -> View {
    let action = open.get_untracked().unwrap_or(Action::Copy);
    let close = move || open.set(None);
    crate::modals::dismiss_on_escape(close);
    let original = name(&model::current().active);
    let input = signal(if action == Action::Rename {
        original.to_string()
    } else {
        String::new()
    });
    let invalid = move || action != Action::Delete && model::name_issue(&input.get()).is_some();
    let confirm = move || {
        if invalid() {
            return;
        }
        if action == Action::Delete {
            model::delete(rules);
        } else {
            model::create(rules, &input.get_untracked(), action == Action::Rename);
        }
        close();
    };
    let mut body = view()
        .w_full()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .gap_1()
        .child(text(tr("editor_options.profile_name")).text_size(px(13.)));
    if action == Action::Delete {
        body = body.child(text(original).text_size(px(13.)).whitespace_normal());
    } else {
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
        body = body
            .child(
                text_field()
                    .test_id("inspection.profile.name")
                    .element_ref(&field)
                    .w_full()
                    .auto_focus(true)
                    .label(tr("editor_options.profile_name"))
                    .value(move || input.get())
                    .on_change(move |s: &str| input.set(s.to_owned()))
                    .on_submit(move |_: &str| confirm()),
            )
            .child(when(
                move || !input.get().trim().is_empty() && invalid(),
                move || {
                    text(move || {
                        input
                            .with(|value| model::name_issue(value).map(|key| tr(key)()))
                            .unwrap_or_default()
                    })
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
                    .whitespace_normal()
                },
            ));
    }
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(window_title_bar(Lucide::Settings, tr(action.key()), None))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .p_3()
                .flex_col()
                .gap_1()
                .child(body)
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), close).min_w(px(72.)))
                        .child(
                            primary_button(tr("modals.ok"), confirm)
                                .test_id("inspection.profile.confirm")
                                .disabled(invalid)
                                .min_w(px(72.)),
                        ),
                ),
        )
}
