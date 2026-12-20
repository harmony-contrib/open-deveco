//! The filter and disclosure state belong to this settings window.
use crate::controls::{field_frame, icon_button, inline_input, item_background, lucide_icon};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, SettingsPage};
use SettingsPage::*;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

const PAGES: [SettingsPage; 21] = [
    Appearance,
    System,
    Updates,
    Network,
    Logging,
    Sdk,
    Keymap,
    Editor,
    Font,
    Plugins,
    ArkUiX,
    Assistant,
    Git,
    Build,
    Toolchains,
    Languages,
    Terminal,
    Tools,
    ActionsOnSave,
    Mcp,
    Exposed,
];

fn label(page: SettingsPage) -> &'static str {
    match page {
        Tools => "mcp.tools",
        Mcp => "mcp.title",
        Exposed => "mcp.exposed",
        Appearance => "settings.appearance",
        Network => "prefs.proxy",
        System => "maintenance.system",
        Updates => "maintenance.updates",
        Logging => "settings.logging",
        Sdk => "settings.sdk_manager",
        Keymap => "workbench.keymap",
        Editor => "prefs.editor",
        Font => "prefs.font",
        Plugins => "plugins.title",
        ArkUiX => "cross.title",
        Assistant => "ai.title",
        Git => "prefs.git",
        Build => "prefs.build",
        Toolchains => "welcome.toolchain_title",
        Languages => "prefs.languages",
        ActionsOnSave => "vision.save",
        Terminal => "prefs.terminal",
    }
}

fn parent(page: SettingsPage) -> Option<SettingsPage> {
    match page {
        System | Network | Logging => Some(Appearance),
        Updates => Some(System),
        Font => Some(Editor),
        Toolchains => Some(Build),
        Exposed => Some(Mcp),
        Mcp => Some(Tools),
        ActionsOnSave => Some(Tools),
        _ => None,
    }
}

fn parents(page: SettingsPage) -> impl Iterator<Item = SettingsPage> {
    std::iter::successors(parent(page), |p| parent(*p))
}
fn matches_page(page: SettingsPage, q: &str) -> bool {
    if q.is_empty() || nsh_core::t!(label(page)).to_lowercase().contains(q) {
        return true;
    }
    let tags = match page {
        Mcp => "mcp server clients approval audit",
        Exposed => "mcp server exposed tools filter",
        Appearance => {
            "appearance theme language color zoom ide ui font family ui font size accessibility color blind"
        }
        Network => "network http proxy https",
        System => "memory usage warning threshold",
        Updates => "updates channel stable preview beta release",
        Logging => "log error warning info diagnostics",
        Sdk => "sdk manager api download mirror install",
        Keymap => "keymap keyboard shortcuts vscode 快捷键 快速鍵",
        Editor => "editor tab spaces indent wrap format on save inlay hints inline debug values",
        Font => "editor font size line height ligatures",
        Plugins => "plugins wasm install permissions",
        ArkUiX => "arkui-x ace cross platform android ios xcode adb simctl xcrun",
        Assistant => "ai assistant codegenie mcp openai ollama anthropic stdio",
        Git => "git version control pull merge rebase",
        Build => "build execution deployment jobs cache",
        Toolchains => "sdk node.js arkdown java_home hdc toolchain hvigorw stage previewbuild",
        Languages => "cangjie_home cjc cjpm cargo_home rust ohpm-rs clangd cmake ndk c++",
        Tools => "tools",
        ActionsOnSave => "actions on save reformat changed lines optimize imports cleanup linter",
        Terminal => "terminal shell environment variables",
    };
    tags.contains(q)
        || super::options::labels(page)
            .iter()
            .any(|k| nsh_core::t!(*k).to_lowercase().contains(q))
}

// An exact alias (e.g. "font size") wins over a substring in another
// page's controls (e.g. "UI font size"). Both remain in the results.
fn first_match(term: &str) -> Option<SettingsPage> {
    if !term.is_empty()
        && let Some(page) = PAGES.into_iter().find(|page| {
            super::options::labels(*page).iter().any(|key| {
                nsh_core::t!(*key).to_lowercase() == term
                    || (*key == "prefs.size" && term == "font size")
            }) && matches_page(*page, term)
        })
    {
        return Some(page);
    }
    PAGES.into_iter().find(|page| matches_page(*page, term))
}

fn item(
    page: SettingsPage,
    expanded: Signal<Vec<SettingsPage>>,
    query: Signal<String>,
) -> impl IntoElement {
    let selected = move || store::settings_page() == page;
    let has_children = PAGES.iter().any(|p| parent(*p) == Some(page));
    let expanded_here =
        move || expanded.with(|v| v.contains(&page)) || query.with(|s| !s.is_empty());
    let mut line = view()
        .pl(px(17. * parents(page).count() as f32))
        .w_full()
        .h(px(29.))
        .items_center()
        .flex_row()
        .bg(move || item_background(selected(), false))
        .hover(|s| s.bg(move || item_background(selected(), true)));
    if has_children {
        line = line.child(
            button()
                .w(px(29.))
                .h_full()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .test_id(&format!("expand-{}", label(page)))
                .accessibility_label(crate::controls::disclosure_label(tr(label(page))))
                .expanded(move || Some(expanded_here()))
                .on_press(move || {
                    expanded.update(|v| {
                        if v.contains(&page) {
                            v.retain(|p| *p != page)
                        } else {
                            v.push(page)
                        }
                    })
                })
                .child(lucide_icon(
                    move || {
                        if expanded_here() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    14.,
                    || color(theme().muted_foreground),
                )),
        );
    } else {
        line = line.child(view().w(px(29.)));
    }
    let top_icon = parent(page).is_none().then_some(match page {
        Appearance => Lucide::Palette,
        Sdk => Lucide::CloudDownload,
        Keymap => Lucide::SlidersHorizontal,
        Editor => Lucide::FileCode,
        Plugins => Lucide::Puzzle,
        ArkUiX => Lucide::Smartphone,
        Assistant => Lucide::Sparkles,
        Git => Lucide::GitBranch,
        Build => Lucide::Hammer,
        Languages => Lucide::CodeXml,
        Terminal => Lucide::SquareTerminal,
        _ => Lucide::Wrench,
    });
    line.child(
        button()
            .test_id(label(page))
            .selected(selected)
            .on_press(move || {
                if has_children && !expanded_here() {
                    expanded.update(|v| v.push(page));
                }
                store::select_settings_page(page)
            })
            .h_full()
            .min_w(px(0.))
            .flex_1()
            .flex_row()
            .items_center()
            .justify_start()
            .gap_1p5()
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .when_some(top_icon, |btn, icon| {
                btn.child(lucide_icon(icon, 14., || color(theme().muted_foreground)))
            })
            .child(
                text(tr(label(page)))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(if parent(page).is_some() {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_color(|| theme().sidebar_foreground),
            ),
    )
}

pub(super) fn sidebar(query: Signal<String>) -> impl IntoElement {
    let expanded = signal(parents(store::settings_page()).collect::<Vec<_>>());
    let term = move || query.get().trim().to_lowercase();
    let mut tree = view().w_full().flex_col();
    for page in PAGES {
        tree = tree.child(when(
            move || {
                let q = term();
                if q.is_empty() {
                    parents(page).all(|p| expanded.with(|v| v.contains(&p)))
                } else {
                    matches_page(page, &q)
                        || PAGES
                            .iter()
                            .any(|p| parents(*p).any(|p| p == page) && matches_page(*p, &q))
                }
            },
            move || item(page, expanded, query),
        ));
    }
    tree = tree.child(when(
        move || !PAGES.iter().any(|p| matches_page(*p, &term())),
        || {
            text(tr("settings.no_results"))
                .p_3()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
        },
    ));
    view()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .child(
            view().p_2().w_full().child(
                field_frame()
                    .w_full()
                    .h(px(27.))
                    .child(lucide_icon(Lucide::Search, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        inline_input()
                            .flex_1()
                            .test_id("settings-search")
                            .auto_focus(true)
                            .placeholder(tr_string("settings.search"))
                            .value(move || query.get())
                            .on_change(move |v: &str| {
                                query.set(v.to_owned());
                                let q = term();
                                if q.is_empty() {
                                    for p in parents(store::settings_page()) {
                                        expanded.update(|v| {
                                            if !v.contains(&p) {
                                                v.push(p)
                                            }
                                        });
                                    }
                                } else if let Some(p) = first_match(&q) {
                                    store::select_settings_page(p);
                                }
                            }),
                    )
                    .child(when(
                        move || query.with(|v| !v.is_empty()),
                        move || {
                            icon_button(
                                Lucide::X,
                                tr("wizard.clear"),
                                || false,
                                move || {
                                    query.set(String::new());
                                    for p in parents(store::settings_page()) {
                                        expanded.update(|v| {
                                            if !v.contains(&p) {
                                                v.push(p)
                                            }
                                        });
                                    }
                                },
                            )
                        },
                    )),
            ),
        )
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(tree))
}

pub(super) fn heading() -> impl IntoElement {
    view()
        .w_full()
        .h(px(46.))
        .flex_shrink_0()
        .px_5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            text(|| {
                let page = store::settings_page();
                let mut trail = std::iter::once(page)
                    .chain(parents(page))
                    .map(|p| nsh_core::t!(label(p)))
                    .collect::<Vec<_>>();
                trail.reverse();
                trail.join("  ›  ")
            })
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD),
        )
        .child(when(
            || store::settings_page() == Toolchains,
            || {
                crate::controls::secondary_icon_button(
                    Lucide::Sparkles,
                    tr("settings.auto_detect"),
                    store::detect_toolchain_draft,
                )
            },
        ))
}
