//! Kit Assistant tree and the editable, multi-file preview. These views
//! consume declarations from the configured SDK through the core services.
mod partners;
#[cfg(test)]
pub(crate) use partners::body as partner_body;
pub(crate) use partners::partners_window;

use crate::{
    controls::{
        button, code, icon_button, lucide_icon, primary_button, scope_chip, secondary_button,
        text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{self, kit},
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::prelude::*;
use open_deveco_core::kit::*;
use std::collections::BTreeSet;

fn title(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().foreground)
}

fn note(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn row(label: String, icon: Lucide, active: bool, press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .py_1p5()
        .px_1()
        .items_center()
        .gap_1()
        .bg(move || {
            if active {
                theme().sidebar_primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .selected(active)
        .on_press(press)
        .child(lucide_icon(icon, 14., || color(theme().sidebar_foreground)))
        .child(
            text(SharedString::from(label))
                .text_size(px(12.5))
                .truncate()
                .min_w(px(0.)),
        )
}

fn reason(item: &KitApplicability) -> String {
    use KitApplicability::*;
    match item {
        OpenHarmony => nsh_core::t!("kit.open_harmony"),
        FaModel => nsh_core::t!("kit.fa"),
        Widget => nsh_core::t!("kit.widget"),
        Atomic => nsh_core::t!("kit.atomic"),
        Device(names) => format!("{} · {names}", nsh_core::t!("kit.devices")),
        Api(min, max) => format!(
            "{} · {min}–{}",
            nsh_core::t!("kit.api"),
            max.map(|v| v.to_string()).unwrap_or_else(|| "∞".into())
        ),
        Capability(cap) => format!("{} · {cap}", nsh_core::t!("kit.capability")),
        ArkUi => nsh_core::t!("kit.arkui"),
        AlreadyPresent => nsh_core::t!("kit.duplicate"),
        ImportConflict(name) => format!("{} · {name}", nsh_core::t!("kit.conflict")),
    }
}

fn preview(p: std::sync::Arc<kit::Preview>, unified: Signal<bool>) -> AnyElement {
    let locked = {
        let p = p.clone();
        computed(move || kit::locked_files(&p))
    };
    let has_issues = !p.plan.issues.is_empty();
    let mut panel = view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_2()
        .test_id("kit-preview")
        .child(title(SharedString::from(p.name.clone())))
        .child(note(move || -> SharedString {
            nsh_core::t!(if has_issues || !locked.with(Vec::is_empty) {
                "kit.unavailable"
            } else {
                "kit.review"
            })
            .into()
        }));
    if !has_issues {
        panel = panel.child(
            primary_button(tr("kit.insert"), kit::apply)
                .test_id("kit-insert")
                .disabled(move || !locked.with(Vec::is_empty)),
        );
    }
    panel = panel.child(secondary_button(tr("kit.back"), kit::dismiss));
    for issue in &p.plan.issues {
        panel = panel.child(
            text(SharedString::from(reason(issue)))
                .text_color(|| theme().destructive)
                .text_size(px(12.)),
        );
    }
    panel = panel.child(dynamic(move || {
        locked
            .get()
            .into_iter()
            .map(|file| {
                text(SharedString::from(format!(
                    "{}: {file}",
                    nsh_core::t!("kit.readonly")
                )))
                .text_color(|| theme().destructive)
                .text_size(px(12.))
                .into_element()
            })
            .collect::<Vec<_>>()
    }));
    let files = kit::preview_files(&p);
    if files.is_empty() {
        for (name, next) in &p.files {
            panel = panel
                .child(title(SharedString::from(name.clone())))
                .child(note(SharedString::from(next.clone())));
        }
    } else {
        panel = panel.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(tr("kit.diff_layout"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .flex_1()
                        .min_w(px(0.)),
                )
                .child(
                    scope_chip(
                        tr("compare.split"),
                        move || !unified.get(),
                        move || unified.set(false),
                    )
                    .test_id("kit-diff-split"),
                )
                .child(
                    scope_chip(
                        tr("compare.unified"),
                        move || unified.get(),
                        move || unified.set(true),
                    )
                    .test_id("kit-diff-unified"),
                ),
        );
        for (index, file) in files.into_iter().enumerate() {
            let mut heading = view().w_full().flex_row().items_center().gap_1p5().child(
                text(SharedString::from(file.name.clone()))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            );
            heading = heading.child(
                text(SharedString::from(format!("+{}", file.added)))
                    .text_size(px(11.5))
                    .text_color(crate::theme::success),
            );
            heading = heading.child(
                text(SharedString::from(format!("-{}", file.removed)))
                    .text_size(px(11.5))
                    .text_color(|| theme().destructive),
            );
            heading = heading.tooltip(crate::controls::hint_tooltip(SharedString::from(
                file.patch.clone(),
            )));
            let height = (file.after.lines().count().clamp(3, 18) as f32 * 19. + 28.).max(120.);
            panel = panel.child(heading).child(
                view()
                    .w_full()
                    .test_id(&format!("kit-preview-file.{index}"))
                    .child(code::diff_preview(
                        "kit-diff",
                        file.before,
                        file.after,
                        unified.get(),
                        height,
                    )),
            );
        }
    }
    panel.into_element()
}

type Purpose = Signal<Option<(KitSnippet, String)>>;

fn permission_reason(item: &KitSnippet, purpose: Purpose) -> String {
    purpose.with(|draft| {
        if let Some((owner, reason)) = draft
            && owner == item
        {
            return reason.clone();
        }
        if item.permissions == ["ohos.permission.APPROXIMATELY_LOCATION"] {
            return nsh_core::t!("kit.location_reason");
        }
        String::new()
    })
}

fn detail(item: &KitSnippet, purpose: Purpose) -> AnyElement {
    let example = item.clone();
    let owner = item.clone();
    let reason_text = computed(move || permission_reason(&owner, purpose));
    let mut body = view()
        .w_full()
        .min_w(px(0.))
        .p_2()
        .flex_col()
        .gap_2()
        .child(title(SharedString::from(item.name.clone())))
        .child(note(SharedString::from(format!("@kit.{}", item.kit))))
        .child(note(tr(if item.component {
            "kit.component"
        } else {
            "kit.member"
        })));
    if !item.provider.is_empty() {
        body = body.child(note(SharedString::from(item.provider.clone())));
    }
    body = body.child(note(SharedString::from(reason(&KitApplicability::Api(
        item.since,
        item.max_api,
    )))));
    if !item.devices.is_empty() {
        body = body.child(note(SharedString::from(reason(&KitApplicability::Device(
            item.devices.join(", "),
        )))));
    }
    if !item.syscap.is_empty() {
        body = body.child(note(SharedString::from(item.syscap.clone())));
    }
    for name in &item.documented_permissions {
        if !item.permissions.contains(name) {
            body = body.child(note(SharedString::from(format!("@permission {name}"))));
        }
    }
    if !item.permissions.is_empty() {
        let owner = item.clone();
        body = body.child(title(tr("kit.permissions")));
        for name in &item.permissions {
            body = body.child(note(SharedString::from(name.clone())));
        }
        body = body.child(note(tr("kit.reason"))).child(
            text_field()
                .w_full()
                .test_id("kit-reason")
                .value(move || reason_text.get())
                .on_change(move |s: &str| purpose.set(Some((owner.clone(), s.into())))),
        );
    }
    let required = !item.permissions.is_empty();
    let copied = item.code.clone();
    let drag_snippet = item.clone();
    let draft_reason = item.clone();
    body.child(
        view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                primary_button(tr("kit.preview"), move || {
                    kit::prepare(example.clone(), reason_text.get())
                })
                .test_id("kit-preview")
                .disabled(move || {
                    kit::busy() || required && reason_text.with(|s| s.trim().is_empty())
                }),
            )
            .child(
                secondary_button(tr("kit.insert_now"), move || {
                    kit::prepare_and_insert(draft_reason.clone(), reason_text.get())
                })
                .test_id("kit-insert-now")
                .disabled(move || {
                    kit::busy() || required && reason_text.with(|s| s.trim().is_empty())
                }),
            )
            .child(
                secondary_button(tr("context.copy"), move || {
                    store::copy_text_to_clipboard("Snippet", copied.clone());
                })
                .test_id("kit-copy"),
            ),
    )
    .child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_1()
            .child(
                text(tr("kit.snippet"))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground)
                    .flex_1(),
            )
            .child(note(tr("kit.drag_to_editor"))),
    )
    .child(
        view()
            .w_full()
            .drag_value(move || {
                DragValue::new(store::kit::DraggedSnippet {
                    snippet: drag_snippet.clone(),
                    reason: reason_text.get(),
                })
            })
            .child(code::code_block(
                "kit-snippet-code",
                item.code.clone(),
                "arkts",
                24,
            )),
    )
    .into_element()
}

type Selected = Signal<Option<(usize, Option<usize>)>>;

fn tree(
    query: Signal<String>,
    expanded: Signal<BTreeSet<usize>>,
    selected: Selected,
) -> AnyElement {
    let data = kit::catalog();
    let search = query.get().trim().to_lowercase();
    let mut tree = view().w_full().flex_col().gap_1();
    let mut any = false;
    let active = selected.get();
    let open = expanded.get();
    for (i, group) in data.groups.iter().enumerate() {
        let whole = search.is_empty() || group.name.to_lowercase().contains(&search);
        let matched = |s: &str| s.to_lowercase().contains(&search);
        let snippets = group
            .snippets
            .iter()
            .enumerate()
            .filter(|(_, s)| whole || matched(&s.name) || matched(&s.symbol))
            .collect::<Vec<_>>();
        if !whole && snippets.is_empty() && !group.exports.iter().any(|e| matched(e)) {
            continue;
        }
        any = true;
        let visible = open.contains(&i) || !search.is_empty();
        let icon = if group.snippets.is_empty() {
            Lucide::Folder
        } else if visible {
            Lucide::ChevronDown
        } else {
            Lucide::ChevronRight
        };
        tree = tree.child(row(
            group.name.clone(),
            icon,
            active == Some((i, None)),
            move || {
                kit::dismiss();
                expanded.update(|s| {
                    if !s.remove(&i) {
                        s.insert(i);
                    }
                });
                selected.set(Some((i, None)));
            },
        ));
        if visible {
            for (j, s) in snippets {
                tree = tree.child(view().pl_2().w_full().child(row(
                    s.name.clone(),
                    Lucide::Code,
                    active == Some((i, Some(j))),
                    move || {
                        kit::dismiss();
                        selected.set(Some((i, Some(j))));
                    },
                )));
            }
        }
    }
    if !any && !kit::loading() {
        tree = tree.child(note(tr(if data.groups.is_empty() {
            "kit.sdk"
        } else {
            "kit.no_match"
        })));
    }
    tree.into_element()
}

pub(crate) fn undo_button() -> impl IntoElement {
    when(store::can_undo_kit, || {
        icon_button(
            Lucide::Undo2,
            tr("inspection.undo"),
            || false,
            || {
                if store::can_undo_kit() {
                    crate::plugins::app_owner().run(store::undo_plugin_workspace_edit);
                }
            },
        )
        .test_id("kit-undo")
    })
}

fn split(navigation: impl IntoElement, details: impl IntoElement) -> View {
    let initial_width = signal(None::<Points>);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .on_layout(move |bounds: &Bounds<Points>| {
            // Seed the initial ratio once. A later change to the dock width
            // should leave the user's tree width alone.
            if initial_width.get_untracked().is_none() && bounds.size.width > px(0.) {
                initial_width.set(Some(px(bounds.size.width.0 * 0.34)));
            }
        })
        .child(
            h_resizable()
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .size(move || initial_width.get())
                        .min_size(px(106.))
                        .child(navigation),
                )
                .child(resizable_panel().min_size(px(156.)).child(details)),
        )
}

pub(crate) fn panel() -> impl IntoElement {
    let query = signal(String::new());
    let expanded = signal(BTreeSet::<usize>::new());
    let selected = signal(None::<(usize, Option<usize>)>);
    let purpose = signal(None);
    let unified = signal(false);
    let reset = move || {
        selected.set(None);
        expanded.set(BTreeSet::new());
        purpose.set(None);
    };
    kit::watch_catalog(reset);
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            view()
                .h(px(36.))
                .w_full()
                .px_2()
                .flex_row()
                .items_center()
                .child(tool_title(Lucide::Puzzle, tr("kit.title")).flex_1())
                .child(undo_button())
                .child(icon_button(
                    Lucide::ChevronsUpDown,
                    tr("kit.expand"),
                    || false,
                    move || expanded.set((0..kit::catalog().groups.len()).collect()),
                ))
                .child(icon_button(
                    Lucide::ChevronsDownUp,
                    tr("kit.collapse"),
                    || false,
                    move || expanded.set(BTreeSet::new()),
                ))
                .child(icon_button(
                    Lucide::RefreshCw,
                    tr("kit.refresh"),
                    || false,
                    move || {
                        reset();
                        kit::dismiss();
                        kit::load();
                    },
                ))
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(dynamic(|| {
            let msg = if kit::busy() {
                Some(nsh_core::t!("kit.loading"))
            } else {
                kit::notice()
            };
            msg.map(|s| note(SharedString::from(s)).into_element())
                .into_iter()
                .collect::<Vec<_>>()
        }))
        .child(split(
            view()
                .test_id("kit-navigation")
                .size_full()
                .flex_col()
                .gap_1()
                .px_1()
                .child(
                    text_field()
                        .w_full()
                        .test_id("kit-search")
                        .placeholder(tr_string("kit.search"))
                        .value(move || query.get())
                        .on_change(move |s: &str| {
                            query.set(s.into());
                            selected.set(None);
                            kit::dismiss();
                        }),
                )
                .child(
                    scroll()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .child(dynamic(move || vec![tree(query, expanded, selected)])),
                ),
            scroll()
                .test_id("kit-details")
                .size_full()
                .child(dynamic(move || {
                    if let Some(p) = kit::preview() {
                        return vec![preview(p, unified)];
                    }
                    let data = kit::catalog();
                    let choice = selected.get().or_else(|| {
                        let search = query.get().to_lowercase();
                        data.groups.iter().enumerate().find_map(|(i, g)| {
                            g.snippets
                                .iter()
                                .position(|s| {
                                    s.name.to_lowercase().contains(&search)
                                        || g.name.to_lowercase().contains(&search)
                                })
                                .map(|j| (i, Some(j)))
                        })
                    });
                    if let Some((i, j)) = choice
                        && let Some(group) = data.groups.get(i)
                    {
                        if let Some(item) = j.and_then(|j| group.snippets.get(j)) {
                            return vec![detail(item, purpose)];
                        }
                        return vec![
                            view()
                                .w_full()
                                .p_2()
                                .flex_col()
                                .gap_2()
                                .child(title(SharedString::from(group.name.clone())))
                                .child(note(tr("kit.exports")))
                                .child(note(SharedString::from(group.exports.join("\n"))))
                                .into_element(),
                        ];
                    }
                    vec![view().p_2().child(note(tr("kit.select"))).into_element()]
                })),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::point;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        panel()
    }

    #[test]
    fn kit_tree_keeps_its_dragged_width_when_the_dock_grows() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(560.), px(410.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("role:adjustable")?;
        let width = |app: &Headless| -> Result<Points, String> {
            Ok(app
                .screen()
                .layout("id:kit-navigation")?
                .unwrap()
                .bounds
                .size
                .width)
        };
        let before = width(&app)?;
        app.drag(
            "role:adjustable",
            point(px(46.), px(0.)),
            Default::default(),
        )?;
        let after = width(&app)?;
        assert!(after > before);
        app.set_viewport(Size::new(px(780.), px(410.)))?;
        assert_eq!(width(&app)?, after);
        assert!(!app.screen().layout("id:kit-details")?.unwrap().clipped);
        Ok(())
    }
}
