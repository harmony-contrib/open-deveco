//! A single project-scoped SDK browser for menus, editor actions and the tool window.
use super::{row, section, working};
use crate::{
    controls::{
        field_frame, hint_tooltip, icon_button, inline_input, lucide_icon, rows::Rows,
        secondary_button, viewport,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self,
        dock::Tool,
        source::reference::{self, browser},
    },
};
use nsh_base::theme;
use nsh_core::{
    desktop::WindowKind,
    element::desktop::{Window, current_window},
    prelude::*,
};
use open_deveco_core::source::ApiEntry;
use std::sync::Arc;

pub(crate) fn api_window(tool: Tool) -> Window {
    crate::windows::tool_window(
        tool.key(),
        WindowKind::Normal,
        (1117., 837.),
        tr_string(tool.key()),
        reference::window_open,
        |open| {
            if !open {
                reference::dismiss_window();
            }
        },
        move || {
            crate::windows::track_tool_focus(tool.key());
            crate::modals::dismiss_on_escape(reference::dismiss_window);
            reference::watch();
            view()
                .size_full()
                .min_h(px(0.))
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(
                    viewport::title_bar(34.)
                        .child(viewport::centered_title().child(section("source.api"))),
                )
                .child(
                    row()
                        .h(px(38.))
                        .px_3()
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(|| theme().border)
                        .child(section("source.api")),
                )
                .child(body(true))
        },
    )
}

pub(crate) fn api() -> impl IntoElement {
    reference::watch();
    body(false)
}

pub(super) fn body(windowed: bool) -> View {
    let narrow = signal(false);
    // Keep a visible declaration in place when selection moves to it.
    let rows = Rows::with_alignment(nsh_core::ScrollAlignment::Nearest);
    let input = element_ref();
    // Enter may arrive before the debounced search has mounted its rows.
    // A new query or leaving the input cancels that focus transfer.
    let submitted = signal(None::<String>);
    input.on_focus_out(move || submitted.set(None));
    effect(move || {
        let Some(query) = submitted.get() else { return };
        let (current, busy, empty) =
            browser().with(|s| (s.query == query, s.busy, s.items.is_empty()));
        if !current || !busy {
            submitted.set(None);
            if current && !empty {
                rows.restore_after_render(0);
            }
        }
    });
    if windowed {
        let window = current_window();
        let focus = computed(|| browser().with(|s| s.focus));
        effect(move || {
            if focus.get() > 0 {
                window.focus();
                nsh_core::element::after_render(move || input.focus());
            }
        });
    }

    view()
        .test_id("source.api")
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .w_full()
        .flex_row()
        .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width.0 < 500.))
        .style_when(move || narrow.get(), |s| s.flex_col())
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(
            view()
                .w(px(275.))
                .max_w(relative(0.44))
                .min_h(px(0.))
                .flex_shrink_0()
                .flex_col()
                .border_r_1()
                .border_color(|| theme().border)
                .style_when(
                    move || narrow.get(),
                    |s| {
                        s.w_full()
                            .max_w(relative(1.))
                            .h(relative(0.46))
                            .border_b_1()
                    },
                )
                .child(
                    view().w_full().px_4().py_3().flex_shrink_0().child(
                        field_frame()
                            .h(px(32.))
                            .w_full()
                            .bg(|| theme().sidebar)
                            .child(lucide_icon(Lucide::Search, 15., || {
                                color(theme().muted_foreground)
                            }))
                            .child(
                                inline_input()
                                    .element_ref(&input)
                                    .test_id("source.query")
                                    .label(tr("source.search"))
                                    .placeholder(tr_string("source.api_search"))
                                    .flex_1()
                                    .h_full()
                                    .text_size(px(14.))
                                    .value(|| browser().with(|s| s.query.clone()))
                                    .on_change(|v: &str| {
                                        browser().update(|s| s.query = v.to_owned())
                                    })
                                    .submit_behavior(SubmitBehavior::Submit)
                                    .on_submit(move |v: &str| submitted.set(Some(v.to_owned()))),
                            ),
                    ),
                )
                .child(results(rows)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .flex_col()
                .child(breadcrumbs())
                .child(dynamic(details)),
        )
}

fn results(rows: Rows) -> impl IntoElement {
    // Selecting a declaration must not recreate the list or lose its scroll position.
    let items = computed(|| browser().with(|s| s.items.clone()));
    let busy = computed(|| browser().with(|s| s.busy));
    scroll()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .test_id("source.api.results")
        .child(dynamic(move || {
            let mut list = view().flex_col().w_full().px_4().pb_3();
            if busy.get() {
                return list.child(working());
            }
            let items = items.get();
            let grouped = browser().with_untracked(|s| s.query.trim().is_empty())
                && items
                    .windows(2)
                    .any(|pair| pair[0].module != pair[1].module);
            if !grouped {
                return list.children((0..items.len()).map(|i| entry(rows, &items, i, i, false)));
            }
            // The SDK index groups declarations by module on an empty search.
            let mut start = 0;
            for group in items.chunk_by(|a, b| a.module == b.module) {
                let end = start + group.len();
                list = list.child(module(rows, items.clone(), start, end));
                start = end;
            }
            list
        }))
}

// The full kit path stays in the breadcrumb and tooltip. Its shared
// prefix would hide the distinguishing name in the narrow sidebar.
fn module_label(path: &str) -> String {
    let module = path.rsplit_once(" / ").map_or(path, |(_, name)| name);
    module
        .rsplit_once('.')
        .map_or(module, |(_, name)| name)
        .to_owned()
}

fn module(rows: Rows, items: Arc<Vec<ApiEntry>>, start: usize, end: usize) -> View {
    let label = items[start].module.clone();
    let expanded = signal(start == 0);
    let toggle = move || expanded.update(|open| *open = !*open);
    let anchor = element_ref();
    view()
        .w_full()
        .flex_col()
        .child(
            rows.node(
                move || start * 2,
                0,
                anchor,
                move || Some(expanded.get()),
                toggle,
            )
            .test_id(&format!("source.api.module.{start}"))
            .on_press(toggle)
            .cursor_pointer()
            .w_full()
            .h(px(25.))
            .flex_row()
            .items_center()
            .gap_1()
            .hover(|s| s.bg(|| theme().accent))
            .tooltip(hint_tooltip(SharedString::from(label.clone())))
            .child(lucide_icon(
                move || {
                    if expanded.get() {
                        Lucide::ChevronDown
                    } else {
                        Lucide::ChevronRight
                    }
                },
                14.,
                || color(theme().muted_foreground),
            ))
            .child(
                text(module_label(&label))
                    .text_size(px(14.))
                    .flex_1()
                    .truncate(),
            ),
        )
        .child(when(
            move || expanded.get(),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .children((start..end).map(|i| entry(rows, &items, i, i * 2 + 1, true)))
            },
        ))
}

fn entry(
    rows: Rows,
    items: &[ApiEntry],
    index: usize,
    rank: usize,
    nested: bool,
) -> nsh_base::ButtonElement {
    let item = &items[index];
    let label = item.site.label.clone();
    let module = item.module.clone();
    let selected = move || browser().with(|s| s.selection == index);
    rows.leaf(move || rank, usize::from(nested))
        .test_id(&format!("source.api.item.{index}"))
        .selected(selected)
        .on_press(move || browser().update(|s| s.select(index)))
        .tooltip(hint_tooltip(SharedString::from(format!(
            "{module} > {label}"
        ))))
        .w_full()
        .h(px(25.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .cursor_pointer()
        .px_1()
        .gap_1()
        .hover(|s| s.bg(|| theme().accent))
        .style_when(selected, |s| s.bg(|| theme().sidebar_primary))
        .when(nested, |b| b.pl_5())
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(14.)),
        )
        .when(!nested, |b| {
            b.child(
                text(module_label(&module))
                    .max_w(relative(0.42))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            )
        })
}

fn breadcrumbs() -> View {
    let mut bar = row()
        .h(px(42.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border)
        .pl_4()
        .pr_2()
        .child(
            text(|| {
                browser().with(|s| {
                    if s.busy {
                        return String::new();
                    }
                    s.items
                        .get(s.selection)
                        .map(|item| format!("{} > {}", item.module, item.site.label))
                        .unwrap_or_default()
                })
            })
            .flex_1()
            .min_w(px(0.))
            .text_size(px(16.))
            .truncate(),
        );
    for (back, icon, key) in [
        (true, Lucide::ChevronLeft, "navigation.back"),
        (false, Lucide::ChevronRight, "navigation.forward"),
    ] {
        bar = bar.child(
            icon_button(
                icon,
                tr(key),
                || false,
                move || {
                    browser().update(|s| s.navigate(back));
                },
            )
            .test_id(&format!("source.api.{key}"))
            .disabled(move || {
                browser().with(|s| {
                    s.busy
                        || if back {
                            s.back.is_empty()
                        } else {
                            s.forward.is_empty()
                        }
                })
            })
            .disabled_style(|s| s.opacity(0.45)),
        );
    }
    bar
}

fn details() -> impl IntoElement {
    let state = browser().get();
    let mut content = view().w_full().flex_col().gap_4().p_3();
    if let Some(item) = state.items.get(state.selection).filter(|_| !state.busy) {
        content = declaration(content, item);
    } else if state.unavailable || state.error.is_some() {
        let message = state.error.unwrap_or_else(|| match state.api {
            Some(api) => nsh_core::t!("source.sdk_version_missing", api = api),
            None => nsh_core::t!("learn.api_setup"),
        });
        content = content
            .items_start()
            .child(text(message).w_full().text_size(px(14.)))
            .child(
                secondary_button(tr("health.sdk_manager"), store::open_sdk_manager)
                    .test_id("source.api.sdk"),
            );
    } else if !state.busy {
        content = content.child(text(tr("source.empty")).text_size(px(14.)));
    }
    scroll()
        .test_id("source.api.detail")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(content)
}

fn description(value: &str) -> String {
    // SDK comments mix ArkTSDoc references and Markdown links. This
    // offline pane shows their labels without opening external targets.
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\[([^\]\n]+)\]\{@link\s+[^}\n]+\}").unwrap()
    });
    if !value.contains('[') {
        return value.to_owned();
    }
    let markdown = LINK.replace_all(value, "$1");
    nsh_base::text_view::Parser::new()
        .markdown(&markdown)
        .plain_text()
}

fn declaration(mut content: View, item: &ApiEntry) -> View {
    content = content
        .child(
            text(item.site.label.clone())
                .w_full()
                .text_size(px(28.))
                .font_weight(FontWeight::BOLD)
                .py_3(),
        )
        .child(
            text(item.signature.clone())
                .w_full()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD),
        );
    if !item.summary.is_empty() {
        content = content
            .child(section("source.description"))
            .child(text(description(&item.summary)).w_full().text_size(px(14.)));
    }
    for (tag, value) in [
        ("@since", &item.since),
        ("@syscap", &item.syscap),
        ("@permission", &item.permission),
    ] {
        if !value.is_empty() {
            content = content.child(text(format!("{tag} {value}")).w_full().text_size(px(14.)));
        }
    }
    if !item.parameters.is_empty() {
        content = content.child(section("source.parameters"));
        for (name, detail) in &item.parameters {
            content = content.child(
                row()
                    .child(
                        text(name.clone())
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text(description(detail)).flex_1().text_size(px(14.))),
            );
        }
    }
    if !item.example.is_empty() {
        content = content
            .child(section("source.example"))
            .child(text(item.example.clone()).w_full().text_size(px(14.)));
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_labels_distinguish_modules_and_render_sdk_references() {
        assert_eq!(
            module_label("@kit.AbilityKit / @ohos.app.ability.Ability"),
            "Ability"
        );
        assert_eq!(
            module_label("@kit.AbilityKit / @ohos.app.ability.UIAbility"),
            "UIAbility"
        );
        assert_eq!(module_label("widgets"), "widgets");
        assert_eq!(
            description("See [UIAbility]{@link app.UIAbility} and [the guide](docroot://guide)."),
            "See UIAbility and the guide."
        );
    }
}
