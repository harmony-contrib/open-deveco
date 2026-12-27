//! A single project-scoped SDK browser for menus, editor actions and the tool window.
use super::{row, section, working};
use crate::{
    controls::{
        badge_pill, button, code, field_frame, hint_tooltip, icon_button, inline_input,
        lucide_icon, menu_action, rows::Rows, secondary_button, top_menu, version_badge, viewport,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self,
        dock::Tool,
        source::reference::{self, CompareView, browser},
    },
};
use nsh_base::theme;
use nsh_core::{
    desktop::WindowKind,
    element::desktop::{Window, current_window},
    prelude::*,
};
use open_deveco_core::source::ApiEntry;
use regex::Regex;
use std::sync::{Arc, LazyLock};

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
    let panel = element_ref();
    let panel_focused = reference::panel_focused();
    panel.on_focus_in(move || panel_focused.set(reference::PanelFocused(true)));
    panel.on_focus_out(move || panel_focused.set(reference::PanelFocused(false)));
    cleanup(move || panel_focused.set(reference::PanelFocused(false)));
    if !windowed {
        effect(move || {
            if panel_focused.get().0
                && !crate::modals::is_open()
                && store::current_screen() == store::AppScreen::Workspace
            {
                nsh_core::element::on_key_with(
                    "escape",
                    nsh_core::element::KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| reference::return_focus_to_editor(),
                );
            }
        });
    }
    let focus_window = windowed.then(current_window);
    let focus = reference::focus_request();
    effect(move || {
        if focus.get().0 {
            focus.set(reference::FocusRequest(false));
            if let Some(window) = &focus_window {
                window.focus();
            }
            nsh_core::element::after_render(move || input.focus());
        }
    });

    view()
        .element_ref(&panel)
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
                                    .on_change(|v: &str| reference::set_query(v.to_owned()))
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
                .child(dynamic(api_toolbar))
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
        .on_press(move || reference::select(index))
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
            icon_button(icon, tr(key), || false, move || reference::navigate(back))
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

fn api_toolbar() -> View {
    let api_label = move || -> SharedString {
        browser().with(|s| {
            let current = s.api_override.or(s.api);
            current.map_or_else(
                || tr("source.api_default")(),
                |api| nsh_core::t!("source.api_level", api = api).into(),
            )
        })
    };
    let compare_label = move || -> SharedString {
        browser().with(|s| {
            s.compare_api.map_or_else(
                || tr("source.compare")(),
                |api| nsh_core::t!("source.compare_with", api = api).into(),
            )
        })
    };
    let mut api_items = Vec::new();
    for (level, name) in browser().with(|s| s.levels.clone()) {
        let label = if name.trim().is_empty() {
            format!("API {level}")
        } else {
            name
        };
        api_items.push(
            menu_action(SharedString::from(label), move || {
                reference::set_api(Some(level))
            })
            .test_id(&format!("source.api.level.{level}"))
            .into_element(),
        );
    }
    let mut compare_items = vec![
        menu_action(tr("source.compare_off"), || {
            reference::set_compare_api(None)
        })
        .test_id("source.api.compare.off")
        .into_element(),
    ];
    let current_api = browser().with(|s| s.api_override.or(s.api));
    for (level, _) in browser().with(|s| s.levels.clone()) {
        if current_api == Some(level) {
            continue;
        }
        compare_items.push(
            menu_action(SharedString::from(format!("API {level}")), move || {
                reference::set_compare_api(Some(level))
            })
            .test_id(&format!("source.api.compare.level.{level}"))
            .into_element(),
        );
    }
    row()
        .flex_shrink_0()
        .px_4()
        .py_1()
        .flex_wrap()
        .gap_2()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .test_id("source.api.level")
                .child(top_menu(api_label, api_items)),
        )
        .child(
            view()
                .test_id("source.api.compare")
                .child(top_menu(compare_label, compare_items)),
        )
        .child(view().flex_1())
        .child(
            icon_button(
                Lucide::ExternalLink,
                tr("source.official_docs"),
                || false,
                reference::open_official_docs,
            )
            .test_id("source.api.official")
            .disabled(|| browser().with(|s| s.busy || s.items.is_empty())),
        )
        .test_id("source.api.toolbar")
}

fn details() -> impl IntoElement {
    let state = browser().get();
    let mut content = view().w_full().flex_col().gap_3().p_3();
    if let Some(item) = state.items.get(state.selection).filter(|_| !state.busy) {
        content = declaration(content, item, &state);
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
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\{@link\s+[^}\n]+\}").unwrap());
    if !value.contains('[') {
        return value.to_owned();
    }
    let markdown = LINK.replace_all(value, "$1");
    nsh_base::text_view::Parser::new()
        .markdown(&markdown)
        .plain_text()
}

fn markdown_source(value: &str) -> String {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\{@link\s+[^}\n]+\}").unwrap());
    LINK.replace_all(value, "$1").into_owned()
}

fn type_candidates(item: &ApiEntry) -> Vec<String> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{@link\s+([^}\s]+)(?:\s+([^}]+))?\}").unwrap());
    static TICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
    static CAP: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b([A-Z][A-Za-z0-9_]{2,})\b").unwrap());
    static IDENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap());
    let skip = |name: &str| {
        matches!(
            name,
            "API"
                | "ArkTS"
                | "SDK"
                | "JSON"
                | "HTTP"
                | "HTTPS"
                | "URL"
                | "URI"
                | "README"
                | "Markdown"
                | "HTML"
                | "Promise"
                | "Array"
                | "Record"
                | "Map"
                | "Set"
                | "String"
                | "Number"
                | "Boolean"
                | "Object"
                | "Void"
                | "Any"
                | "Unknown"
                | "Never"
        ) || name.eq_ignore_ascii_case(&item.site.label)
    };
    let clean = |raw: &str| -> Option<String> {
        let raw = raw.trim().trim_matches(['\'', '"', ',', ';']);
        let raw = raw
            .split(['<', '(', '[', ' '])
            .next()
            .unwrap_or(raw)
            .rsplit('.')
            .next()
            .unwrap_or(raw)
            .trim_start_matches("this.");
        (IDENT.is_match(raw) && !skip(raw)).then(|| raw.to_owned())
    };
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        if let Some(name) = clean(raw)
            && !out.iter().any(|existing| existing == &name)
            && out.len() < 12
        {
            out.push(name);
        }
    };
    for text in [
        item.summary.as_str(),
        item.signature.as_str(),
        item.example.as_str(),
    ] {
        for captures in LINK.captures_iter(text) {
            push(&captures[1]);
        }
        for captures in TICK.captures_iter(text) {
            push(&captures[1]);
        }
        for captures in CAP.captures_iter(text) {
            push(&captures[1]);
        }
    }
    for (_, detail) in &item.parameters {
        for captures in LINK.captures_iter(detail) {
            push(&captures[1]);
        }
        for captures in TICK.captures_iter(detail) {
            push(&captures[1]);
        }
        for captures in CAP.captures_iter(detail) {
            push(&captures[1]);
        }
    }
    out
}

fn badges(item: &ApiEntry) -> View {
    let mut row = view().w_full().flex_row().flex_wrap().gap_1();
    for (tag, value, tint) in [
        ("@since", item.since.as_str(), theme().ring),
        ("@syscap", item.syscap.as_str(), crate::theme::success()),
        (
            "@permission",
            item.permission.as_str(),
            crate::theme::warning(),
        ),
    ] {
        if value.trim().is_empty() {
            continue;
        }
        row = row.child(
            view()
                .test_id(&format!("source.api.badge.{tag}"))
                .child(badge_pill(
                    SharedString::from(format!("{tag} {value}")),
                    move || tint,
                )),
        );
    }
    for (tag, enabled, tint) in [
        ("@atomicservice", item.atomicservice, theme().ring),
        ("@form", item.form, theme().ring),
        ("@crossplatform", item.crossplatform, theme().ring),
    ] {
        if !enabled {
            continue;
        }
        row = row.child(
            view()
                .test_id(&format!("source.api.badge.{tag}"))
                .child(badge_pill(SharedString::from(tag), move || tint)),
        );
    }
    if !item.deprecated.trim().is_empty() {
        let value = item.deprecated.trim();
        let label = if value == "deprecated" || value == "true" {
            "@deprecated".to_owned()
        } else {
            format!("@deprecated {value}")
        };
        row = row.child(
            view()
                .test_id("source.api.badge.@deprecated")
                .child(badge_pill(SharedString::from(label), || {
                    theme().destructive
                })),
        );
    }
    row
}

fn declaration(mut content: View, item: &ApiEntry, state: &reference::Reference) -> View {
    let types = type_candidates(item);
    content = content
        .child(
            text(item.site.label.clone())
                .w_full()
                .text_size(px(26.))
                .font_weight(FontWeight::BOLD)
                .py_2(),
        )
        .child(
            text(SharedString::from(item.module.clone()))
                .w_full()
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(badges(item))
        .child(
            view()
                .w_full()
                .accessible(true)
                .label(SharedString::from(item.signature.clone()))
                .child(code::code_block(
                    "source-api-signature",
                    item.signature.clone(),
                    "arkts",
                    10,
                )),
        );
    if !item.summary.is_empty() {
        let markdown = markdown_source(&item.summary);
        content = content.child(section("source.description")).child(
            view().w_full().child(
                nsh_base::text_view()
                    .test_id("source-api-summary")
                    .markdown(move || Some(SharedString::from(markdown.clone())))
                    .selectable(true),
            ),
        );
    }
    if !types.is_empty() {
        let mut links = row().flex_wrap().gap_1();
        for (index, name) in types.into_iter().enumerate() {
            let target = name.clone();
            links = links.child(
                button()
                    .test_id(&format!("source.api.type.{index}"))
                    .on_press(move || reference::jump_to(target.clone()))
                    .h(px(22.))
                    .px_1p5()
                    .rounded(px(3.))
                    .bg(|| theme().muted)
                    .hover(|s| s.bg(|| theme().accent))
                    .child(
                        text(SharedString::from(name))
                            .text_size(px(12.))
                            .text_color(crate::theme::link),
                    ),
            );
        }
        content = content.child(section("source.type_links")).child(links);
    }
    if !item.parameters.is_empty() {
        content = content.child(section("source.parameters"));
        for (name, detail) in &item.parameters {
            content = content.child(
                row()
                    .items_start()
                    .gap_2()
                    .child(
                        text(name.clone())
                            .text_size(px(13.5))
                            .font_family("monospace")
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(description(detail))
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.5)),
                    ),
            );
        }
    }
    if !item.example.is_empty() {
        content = content
            .child(section("source.example"))
            .child(code::code_block(
                "source-api-example",
                item.example.clone(),
                "arkts",
                18,
            ));
    }
    if state.compare_api.is_some() {
        content = content.child(section("source.compare_label"));
        match &state.compare {
            Some(CompareView::Loading { .. }) => {
                content = content.child(working());
            }
            Some(CompareView::Error { message, .. }) => {
                content = content.child(
                    text(SharedString::from(message.clone()))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive),
                );
            }
            Some(CompareView::Ready { api, entry, .. }) => {
                let api = *api;
                match entry.as_deref() {
                    Some(other) => {
                        let mut header = row()
                            .gap_1()
                            .child(version_badge(SharedString::from(format!("API {api}"))));
                        if other.signature == item.signature {
                            header = header.child(
                                text(SharedString::from(nsh_core::t!(
                                    "source.api_compare_same",
                                    api = api
                                )))
                                .text_size(px(12.))
                                .text_color(crate::theme::success),
                            );
                        }
                        content = content.child(header);
                        if other.signature != item.signature {
                            content = content.child(
                                view().w_full().test_id("source.api.compare.body").child(
                                    code::diff_preview(
                                        "source-api-compare",
                                        other.signature.clone(),
                                        item.signature.clone(),
                                        true,
                                        130.,
                                    ),
                                ),
                            );
                        }
                        if !other.since.is_empty() {
                            content = content.child(
                                text(SharedString::from(format!("@since {}", other.since)))
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            );
                        }
                    }
                    None => {
                        content = content.child(
                            text(SharedString::from(nsh_core::t!(
                                "source.api_compare_missing",
                                api = api
                            )))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                        );
                    }
                }
            }
            None => {}
        }
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, LanguageId, LspService, ToolchainSettings,
        source::SymbolSite,
    };
    use std::sync::atomic::AtomicBool;

    fn sample(label: &str, signature: &str, summary: &str) -> ApiEntry {
        ApiEntry {
            site: SymbolSite {
                label: label.into(),
                location: open_deveco_core::LocationLink {
                    file: "source.ets".into(),
                    range: Default::default(),
                },
            },
            module: "kit".into(),
            signature: signature.into(),
            summary: summary.into(),
            since: "12".into(),
            permission: "ohos.permission.CAMERA".into(),
            syscap: "SystemCapability.Photo.Camera".into(),
            atomicservice: false,
            form: false,
            crossplatform: false,
            deprecated: String::new(),
            parameters: vec![("config".into(), "`UIAbility` configuration".into())],
            example: "capture({});".into(),
        }
    }

    struct ReferenceLsp;
    impl LspService for ReferenceLsp {
        fn configure_workspace(&self, _: &std::path::Path, _: &ToolchainSettings) {}
        fn name(&self) -> &'static str {
            "API reference stub"
        }
        fn open_document(&self, _: &std::path::Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &std::path::Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &std::path::Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(vec![])
        }
        fn api_versions(&self) -> Vec<(u32, String)> {
            vec![(12, "API 12".into()), (26, "API 26".into())]
        }
        fn api_reference_for(
            &self,
            query: &str,
            _: Option<&std::path::Path>,
            api: Option<u32>,
        ) -> CoreResult<Option<Vec<ApiEntry>>> {
            let query = query.trim();
            if query.eq_ignore_ascii_case("UIAbility") {
                return Ok(Some(vec![sample(
                    "UIAbility",
                    "interface UIAbility {}",
                    "Ability entry.",
                )]));
            }
            if query.is_empty() || query.eq_ignore_ascii_case("capture") {
                let signature = if api == Some(12) {
                    "capture(config: UIAbility): void; // API 12"
                } else {
                    "capture(config: UIAbility): void"
                };
                return Ok(Some(vec![sample(
                    "capture",
                    signature,
                    "See {@link app.UIAbility}.",
                )]));
            }
            Ok(Some(vec![]))
        }
        fn api_migration(
            &self,
            _: &open_deveco_core::ApiMigrationRequest,
            _: &AtomicBool,
        ) -> CoreResult<open_deveco_core::ApiMigrationReport> {
            Ok(Default::default())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ReferenceHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        reference::watch();
        view().size_full().flex_col().child(body(false))
    }

    #[test]
    fn api_reference_jumps_types_navigates_back_compares_levels_and_opens_docs()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: Arc::new(ReferenceLsp),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReferenceHarness>());
        config.viewport = nsh_engine::Size::new(px(980.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("capture(config: UIAbility): void")?;
        app.wait_for("@since 12")?;
        app.wait_for("id:source.api.type.0")?;
        app.press("id:source.api.type.0")?;
        app.wait_for("interface UIAbility {}")?;
        app.press("id:source.api.navigation.back")?;
        app.wait_for("capture(config: UIAbility): void")?;
        app.press("Compare")?;
        app.wait_for("API 12")?;
        app.press("API 12")?;
        app.wait_for("id:source.api.compare.body")?;
        app.press("id:source.api.official")?;
        assert!(
            app.screen()
                .opened_urls()
                .iter()
                .any(|url| url.contains("harmonyos-references"))
        );
        Ok(())
    }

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

    #[test]
    fn internal_type_candidates_prefer_linked_and_code_types() {
        let item = ApiEntry {
            site: SymbolSite {
                label: "capture".into(),
                location: open_deveco_core::LocationLink {
                    file: "source.ets".into(),
                    range: Default::default(),
                },
            },
            module: "@kit.CameraKit / @ohos.camera".into(),
            signature: "capture(options: CameraConfig): Promise<CaptureResult>".into(),
            summary: "See [CameraConfig]{@link camera.CameraConfig} and `PhotoMode`.".into(),
            since: "12".into(),
            permission: "ohos.permission.CAMERA".into(),
            syscap: "SystemCapability.Photo.Camera".into(),
            atomicservice: false,
            form: false,
            crossplatform: false,
            deprecated: String::new(),
            parameters: vec![("options".into(), "`CameraConfig` options".into())],
            example: String::new(),
        };
        let types = type_candidates(&item);
        assert!(types.iter().any(|name| name == "CameraConfig"));
        assert!(types.iter().any(|name| name == "PhotoMode"));
        assert!(types.iter().any(|name| name == "CaptureResult"));
        assert!(!types.iter().any(|name| name == "capture"));
        assert!(item.official_docs_url().contains("harmonyos-references"));
    }
}
