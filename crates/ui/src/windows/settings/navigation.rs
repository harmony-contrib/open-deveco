//! The filter and disclosure state belong to this settings window.
use crate::controls::{
    field_frame_flex, icon_button, inline_input, item_background, lucide_icon,
    secondary_icon_button,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, SettingsPage};
use SettingsPage::*;
use nsh_base::{button, theme};
use nsh_core::prelude::*;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum SettingsSearchTarget {
    Page(SettingsPage),
    Plugin {
        plugin_id: String,
        section: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SettingsSearchEntry {
    pub(crate) target: SettingsSearchTarget,
    pub(crate) title: String,
    pub(crate) breadcrumb: String,
    pub(crate) keywords: Vec<String>,
}

const PAGES: [SettingsPage; 44] = [
    Appearance,
    System,
    Updates,
    Network,
    Logging,
    Sdk,
    Keymap,
    Editor,
    EditorGeneral,
    AutoImport,
    Folding,
    SmartKeys,
    EditorTabs,
    Font,
    ColorScheme,
    CodeStyle,
    FileTypes,
    FileEncodings,
    InlayHints,
    Inspections,
    LiveTemplates,
    FileTemplates,
    Todo,
    Plugins,
    ArkUiX,
    Assistant,
    Git,
    Build,
    HotReload,
    MemorySettings,
    Debugger,
    Ohpm,
    Hvigor,
    AutoSync,
    Toolchains,
    Languages,
    Clangd,
    Tools,
    Terminal,
    ExternalTools,
    GraphicsProfiler,
    ActionsOnSave,
    Mcp,
    Exposed,
];

fn label(page: SettingsPage) -> &'static str {
    match page {
        PluginConfig => "plugins.settings_page",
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
        EditorGeneral => "settings_categories.general",
        AutoImport => "settings_categories.auto_import",
        Folding => "settings_categories.folding",
        SmartKeys => "settings_categories.smart_keys",
        EditorTabs => "settings_categories.editor_tabs",
        ColorScheme => "settings_categories.colors",
        LiveTemplates => "settings_categories.live_templates",
        FileTemplates => "settings_categories.file_templates",
        Todo => "settings_categories.todo",
        Debugger => "settings_categories.debugger",
        Ohpm => "settings_categories.ohpm",
        ExternalTools => "settings_categories.external_tools",
        GraphicsProfiler => "settings_categories.graphics_profiler",
        Hvigor => "settings_categories.hvigor",
        AutoSync => "settings_categories.auto_sync",

        Font => "prefs.font",
        CodeStyle => "settings.code_style",
        FileTypes => "settings.file_types",
        FileEncodings => "settings.file_encodings",
        InlayHints => "settings.inlay_hints",
        HotReload => "settings.hot_reload",
        Clangd => "settings.clangd",
        MemorySettings => "settings.memory_settings",
        Inspections => "settings.inspections",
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
        Font | CodeStyle | FileTypes | FileEncodings | InlayHints | Inspections | ColorScheme
        | EditorGeneral | LiveTemplates | FileTemplates | Todo => Some(Editor),
        AutoImport | Folding | SmartKeys | EditorTabs => Some(EditorGeneral),
        Debugger | Ohpm | Hvigor | AutoSync | HotReload | MemorySettings => Some(Build),
        Clangd => Some(Languages),
        Terminal | ExternalTools | GraphicsProfiler => Some(Tools),
        Toolchains => Some(Build),
        Exposed => Some(Mcp),
        Mcp => Some(Tools),
        PluginConfig => Some(Plugins),
        ActionsOnSave => Some(Tools),
        _ => None,
    }
}

fn parents(page: SettingsPage) -> impl Iterator<Item = SettingsPage> {
    std::iter::successors(parent(page), |p| parent(*p))
}
fn tags(page: SettingsPage) -> &'static str {
    match page {
        EditorGeneral => {
            "general ruler print margin sticky lines whitespace indent guides line numbers active line scroll beyond ligatures 标尺 打印边距 粘性行 空白字符 缩进参考线 行号 当前行 末行 连字 列印邊界 黏性行 空白字元 縮排參考線 行號 字型連字 линейка отступы пробелы закреплённые строки номера строк"
        }
        AutoImport => "auto import 自动导入 自動匯入 автоимпорт",
        Folding => "folding code folding 代码折叠 程式碼摺疊 сворачивание кода",
        SmartKeys => "smart keys 智能键 智慧按鍵 умные клавиши",
        EditorTabs => "editor tabs 编辑器标签页 編輯器分頁 вкладки редактора",
        ColorScheme => "colors color scheme 配色方案 配色方案 цветовая схема",
        LiveTemplates => "live templates 实时模板 即時範本 живые шаблоны",
        FileTemplates => "file templates 文件和代码模板 檔案與程式碼範本 шаблоны файлов",
        Todo => "todo 待办事项 待辦事項",
        Debugger => "debugger 调试器 偵錯工具 отладчик",
        Ohpm => "ohpm package manager registry proxy",
        ExternalTools => "external tools 外部工具 внешние инструменты",
        GraphicsProfiler => {
            "graphics profiler gpu render capture frame texture shader framebuffer 图形 渲染 抓帧 纹理 着色器 缓冲"
        }
        Hvigor => "hvigor daemon build wrapper",
        AutoSync => {
            "auto sync trust safe mode 自动同步 信任 安全模式 自動同步 信任 安全模式 автосинхронизация доверие безопасный режим"
        }
        Mcp => "mcp server clients approval audit 服务 客户端",
        Exposed => "mcp server exposed tools filter 暴露 工具",
        Appearance => {
            "appearance theme language color zoom ide ui font family ui font size accessibility color blind 外观 主题 语言 配色 語言 顏色 тема язык"
        }
        ArkUiX => "arkui-x ace cross platform android ios xcode adb simctl xcrun",
        Network => "network http proxy https 网络 代理 網路 прокси",
        System => "memory usage warning threshold 内存 警告 記憶體 память",
        Updates => "updates channel stable preview beta release 更新 稳定 预览 通道 обновления",
        Logging => "log error warning info diagnostics 日志 错误 警告 诊断 日誌 記錄 журнал",
        Sdk => {
            "sdk manager api download mirror install proxy 镜像 代理 下载 安装 鏡像 下載 зеркало"
        }
        Keymap => "keymap keyboard shortcuts vscode 快捷键 快速鍵 клавиши",
        Editor => {
            "editor tab spaces indent wrap format on save inlay hints inline debug values 编辑器 缩进 空格 换行 内联 編輯器 縮排"
        }
        Font => {
            "editor font size line height ligatures typography main weight bold weight fallback font 字体 字号 行高 连字 排版 字重 回退字体 字體 字號 行高 連字 排版 字重 備援字型 шрифт типографика начертание жирный резервный"
        }
        CodeStyle => {
            "code style indent indent size tab width spaces empty lines wrap wrapping arrays objects variable declarations es6 import export union intersection align preview format editorconfig braces sort 代码样式 缩进量 制表符宽度 空格 空行 换行 数组 对象 变量声明 导入 导出 联合 相交 类型 对齐 预览 格式化 程式碼樣式 縮排量 陣列 物件 變數 宣告 匯入 匯出 聯集 交集 對齊 стиль кода отступ перенос массив объекты переменные импорт экспорт объединение пересечение выравнивание"
        }
        FileTypes => {
            "file types extension associations language syntax 文件类型 扩展名 关联 檔案類型 副檔名 расширения файлов"
        }
        FileEncodings => {
            "file encodings directory path utf-8 gbk bom 文件编码 目录 编码 檔案編碼 кодировка файлов"
        }
        InlayHints => {
            "inlay hints types parameters return language tree 内联提示 类型 参数 內嵌提示 подсказки"
        }
        HotReload => {
            "hot reload swap on save manual apply changes 热重载 热更新 熱重載 горячая перезагрузка"
        }
        Clangd => "clangd index mode background open files disabled c/c++ 索引 模式 索引模式",
        MemorySettings => "memory settings heap xmx xms hvigor daemon ide 内存 堆 記憶體 память",
        Inspections => {
            "inspections linter rules scope scopes file scope overrides code-linter arkts c++ i18n security performance 代码检查 检查 规则 作用域 范围 程式碼檢查 檢查 規則 作用域 инспекции проверки область"
        }
        Plugins => "plugins wasm install permissions 插件 权限 權限 外掛程式 плагины",
        PluginConfig => {
            "plugin settings configure configurable section workspace global 插件设置 插件設定 配置 工作区 全局 外掛程式 настройки плагинов"
        }
        Assistant => "ai assistant codegenie mcp openai ollama anthropic stdio 助手 智能 ассистент",
        Git => "git version control pull merge rebase 版本控制 拉取 合并 变基 гит",
        Build => {
            "build execution deployment jobs cache agc clouddev appgallery connect 构建 并发 缓存 構建 併發 快取 сборка"
        }
        Toolchains => {
            "sdk node.js arkdown java_home hdc toolchain hvigorw stage previewbuild ohpm 自动探测 工具链 自動探測 工具鏈 инструменты"
        }
        Languages => {
            "cangjie_home cjc cjpm cargo_home rust ohpm-rs clangd cmake ndk c++ 仓颉 語言 言語 языки"
        }
        Tools => "tools 工具 инструменты",
        ActionsOnSave => {
            "actions on save reformat changed lines optimize imports cleanup linter 保存时操作 保存时动作 格式化 优化导入 儲存時操作 儲存時動作 最佳化匯入 действия при сохранении"
        }
        Terminal => "terminal shell environment variables 终端 环境变量 終端 環境變數 терминал",
    }
}

fn matches_page(page: SettingsPage, q: &str) -> bool {
    if q.is_empty() || nsh_core::t!(label(page)).to_lowercase().contains(q) {
        return true;
    }
    tags(page).contains(q)
        || super::options::labels(page)
            .iter()
            .any(|k| nsh_core::t!(*k).to_lowercase().contains(q))
}

/// Whether the active search query and modified-only filter hide every
/// settings page. The content area shows a dedicated empty state instead of
/// an unrelated editable page when this is true.
pub(super) fn no_results(query: &str, modified_only: bool) -> bool {
    let term = query.trim().to_lowercase();
    !PAGES.into_iter().any(|page| {
        (!modified_only || store::settings_page_modified(page)) && matches_page(page, &term)
    })
}

fn page_breadcrumb(page: SettingsPage) -> String {
    let mut chain: Vec<String> = parents(page).map(|p| nsh_core::t!(label(p))).collect();
    chain.reverse();
    let mut segments = vec![nsh_core::t!("settings.title")];
    segments.extend(chain);
    segments.join(" › ")
}

/// Build Search Everywhere settings entries from the live Settings tree and
/// any plugin-contributed configurable sections using the active locale.
pub(crate) fn search_entries() -> Vec<SettingsSearchEntry> {
    let mut entries = Vec::with_capacity(PAGES.len());
    let settings_root = nsh_core::t!("settings.title");
    let plugins_label = nsh_core::t!("plugins.title");
    for page in PAGES {
        let mut keywords = vec![label(page).to_owned()];
        let page_tags = tags(page);
        if !page_tags.is_empty() {
            keywords.push(page_tags.to_owned());
        }
        for key in super::options::labels(page) {
            keywords.push(nsh_core::t!(*key));
        }
        entries.push(SettingsSearchEntry {
            target: SettingsSearchTarget::Page(page),
            title: nsh_core::t!(label(page)),
            breadcrumb: page_breadcrumb(page),
            keywords,
        });
    }
    let mut plugin_nodes = crate::plugins::settings_tree();
    plugin_nodes.sort_by_key(|a| a.title.to_lowercase());
    for node in plugin_nodes {
        let plugin_title = node.title.clone();
        entries.push(SettingsSearchEntry {
            target: SettingsSearchTarget::Plugin {
                plugin_id: node.plugin_id.clone(),
                section: None,
            },
            title: plugin_title.clone(),
            breadcrumb: format!("{settings_root} › {plugins_label}"),
            keywords: vec![node.plugin_id.clone(), tags(PluginConfig).to_owned()],
        });
        for (section_id, section_label) in node.sections {
            entries.push(SettingsSearchEntry {
                target: SettingsSearchTarget::Plugin {
                    plugin_id: node.plugin_id.clone(),
                    section: Some(section_id.clone()),
                },
                title: section_label,
                breadcrumb: format!("{settings_root} › {plugins_label} › {plugin_title}"),
                keywords: vec![node.plugin_id.clone(), section_id],
            });
        }
    }
    entries
}

// An exact page name (e.g. "hvigor", case-insensitive and in the active
// locale) wins over an exact option label in another page (e.g. the Hvigor
// heap control in Memory Settings). An exact option label or alias (e.g.
// "font size") then wins over a substring in another page's controls (e.g.
// "UI font size"). Every matching page stays in the tree in PAGES order.
fn first_match(term: &str, modified_only: bool) -> Option<SettingsPage> {
    let term = term.trim().to_lowercase();
    let eligible = |page: &SettingsPage| {
        (!modified_only || store::settings_page_modified(*page)) && matches_page(*page, &term)
    };
    if !term.is_empty() {
        if let Some(page) = PAGES
            .into_iter()
            .find(|page| nsh_core::t!(label(*page)).to_lowercase() == term && eligible(page))
        {
            return Some(page);
        }
        if let Some(page) = PAGES.into_iter().find(|page| {
            super::options::labels(*page).iter().any(|key| {
                nsh_core::t!(*key).to_lowercase() == term
                    || (*key == "prefs.size" && term == "font size")
            }) && eligible(page)
        }) {
            return Some(page);
        }
    }
    PAGES.into_iter().find(eligible)
}

fn item(
    page: SettingsPage,
    expanded: Signal<Vec<SettingsPage>>,
    query: Signal<String>,
) -> impl IntoElement {
    let selected = move || store::settings_page() == page;
    let has_children = PAGES.iter().any(|p| parent(*p) == Some(page));
    let expanded_here = move || {
        expanded.with(|v| v.contains(&page))
            || query.with(|s| !s.is_empty())
            || store::settings_modified_only()
    };
    let mut line = view()
        .pl(px(16. * parents(page).count() as f32))
        .w_full()
        .min_h(px(28.))
        .py_1()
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
            .child(
                text(tr(label(page)))
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(if parent(page).is_some() {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_color(|| theme().sidebar_foreground),
            )
            .child(when(
                move || store::settings_page_modified(page),
                move || {
                    view()
                        .test_id(&format!("modified-{}", label(page)))
                        .w(px(6.))
                        .h(px(6.))
                        .mr_2()
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(|| theme().primary)
                },
            )),
    )
}

fn plugin_nodes(
    query: Signal<String>,
    pages: Signal<Vec<SettingsPage>>,
    expanded: Signal<Vec<String>>,
) -> Vec<AnyElement> {
    let term = query.get().trim().to_lowercase();
    if term.is_empty() && !pages.with(|open| open.contains(&Plugins)) {
        return Vec::new();
    }
    let page = store::settings_page();
    let (target_plugin, target_section) = store::plugin_settings_target();
    let mut nodes = crate::plugins::settings_tree();
    nodes.sort_by_key(|a| a.title.to_lowercase());
    let mut rows = Vec::new();
    for node in nodes {
        let title_matches = node.title.to_lowercase().contains(&term);
        let section_matches = node
            .sections
            .iter()
            .any(|(_, label)| label.to_lowercase().contains(&term) || title_matches);
        if !term.is_empty() && !section_matches {
            continue;
        }
        let plugin_selected = page == SettingsPage::PluginConfig
            && target_plugin.as_deref() == Some(node.plugin_id.as_str())
            && target_section.is_none();
        let expanded_here = expanded.with(|v| v.contains(&node.plugin_id));
        let show_sections = expanded_here
            || !term.is_empty()
            || target_plugin.as_deref() == Some(node.plugin_id.as_str());
        let title = SharedString::from(node.title.clone());
        let test_id = format!("plugin-settings-node-{}", node.plugin_id);
        let mut row = view()
            .pl(px(16.))
            .w_full()
            .min_h(px(28.))
            .py_1()
            .items_center()
            .flex_row()
            .bg(move || item_background(plugin_selected, false))
            .hover(|s| s.bg(move || item_background(plugin_selected, true)));
        if !node.sections.is_empty() {
            let toggle_id = node.plugin_id.clone();
            let icon_id = node.plugin_id.clone();
            let toggle_selected = node.plugin_id.clone();
            row = row.child(
                button()
                    .w(px(29.))
                    .h_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|s| s.bg(|| theme().accent))
                    .accessibility_label(crate::controls::disclosure_label(title.clone()))
                    .expanded(move || Some(expanded.with(|v| v.contains(&toggle_selected))))
                    .on_press(move || {
                        let id = toggle_id.clone();
                        expanded.update(|v| {
                            if v.contains(&id) {
                                v.retain(|item| item != &id);
                            } else {
                                v.push(id);
                            }
                        });
                    })
                    .child(lucide_icon(
                        move || {
                            if expanded.with(|v| v.contains(&icon_id)) {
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
            row = row.child(view().w(px(29.)));
        }
        let select_id = node.plugin_id.clone();
        row = row.child(
            button()
                .test_id(&test_id)
                .selected(plugin_selected)
                .on_press(move || {
                    store::select_plugin_settings(select_id.clone(), None);
                    expanded.update(|v| {
                        if !v.contains(&select_id) {
                            v.push(select_id.clone());
                        }
                    });
                })
                .h_full()
                .min_w(px(0.))
                .flex_1()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .child(lucide_icon(Lucide::Settings, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(title)
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(|| theme().sidebar_foreground),
                ),
        );
        rows.push(row.into_element());
        if show_sections {
            for (section, label) in &node.sections {
                let selected = page == SettingsPage::PluginConfig
                    && target_plugin.as_deref() == Some(node.plugin_id.as_str())
                    && target_section.as_deref() == Some(section.as_str());
                let section_plugin = node.plugin_id.clone();
                let section_id = section.clone();
                let test_id = format!("plugin-settings-section-{}-{section}", node.plugin_id);
                rows.push(
                    view()
                        .pl(px(32.))
                        .w_full()
                        .min_h(px(28.))
                        .py_1()
                        .bg(move || item_background(selected, false))
                        .hover(|s| s.bg(move || item_background(selected, true)))
                        .child(
                            button()
                                .test_id(&test_id)
                                .selected(selected)
                                .on_press(move || {
                                    store::select_plugin_settings(
                                        section_plugin.clone(),
                                        Some(section_id.clone()),
                                    );
                                })
                                .w_full()
                                .h_full()
                                .justify_start()
                                .pl(px(29.))
                                .child(
                                    text(SharedString::from(label.clone()))
                                        .min_w(px(0.))
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(|| theme().sidebar_foreground),
                                ),
                        )
                        .into_element(),
                );
            }
        }
    }
    rows
}

pub(super) fn sidebar(query: Signal<String>) -> impl IntoElement {
    let expanded = signal(Vec::<SettingsPage>::new());
    // Links inside pages, back/forward and native menus bypass item clicks.
    // Subscribe only to the selected page so a manual collapse stays collapsed.
    let active = computed(store::settings_page);
    effect(move || {
        let page = active.get();
        expanded.update(|open| {
            for p in parents(page) {
                if !open.contains(&p) {
                    open.push(p);
                }
            }
        });
    });
    let term = move || query.get().trim().to_lowercase();
    let visible_match = move |page: SettingsPage, q: &str| {
        let mod_ok = !store::settings_modified_only() || store::settings_page_modified(page);
        mod_ok && matches_page(page, q)
    };
    let plugin_expanded = signal(Vec::<String>::new());
    let mut tree = view().w_full().flex_col();
    for page in PAGES {
        tree = tree.child(when(
            move || {
                let q = term();
                if q.is_empty() && !store::settings_modified_only() {
                    parents(page).all(|p| expanded.with(|v| v.contains(&p)))
                } else {
                    visible_match(page, &q)
                        || PAGES
                            .iter()
                            .any(|p| parents(*p).any(|p| p == page) && visible_match(*p, &q))
                }
            },
            move || item(page, expanded, query),
        ));
        if page == Plugins {
            tree = tree.child(dynamic(move || {
                plugin_nodes(query, expanded, plugin_expanded)
            }));
        }
    }
    tree = tree.child(when(
        move || no_results(&term(), store::settings_modified_only()),
        || {
            text(tr("settings.no_results"))
                .test_id("settings-sidebar-no-results")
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
            view()
                .p_2()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    field_frame_flex(27.)
                        .flex_1()
                        .min_w(px(0.))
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
                                    let next = v.to_owned();
                                    query.set(next.clone());
                                    store::set_settings_query(next);
                                    let q = term();
                                    if !q.is_empty()
                                        && let Some(page) =
                                            first_match(&q, store::settings_modified_only())
                                    {
                                        store::select_settings_search_page(page);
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
                                        store::set_settings_query(String::new());
                                    },
                                )
                            },
                        )),
                )
                .child(
                    icon_button(
                        Lucide::ListFilter,
                        tr("settings.modified_only"),
                        store::settings_modified_only,
                        move || {
                            let only = !store::settings_modified_only();
                            store::set_settings_modified_only(only);
                            let q = term();
                            if !visible_match(store::settings_page(), &q)
                                && let Some(page) = first_match(&q, only)
                            {
                                store::select_settings_search_page(page);
                            }
                        },
                    )
                    .test_id("settings-modified-filter"),
                ),
        )
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(tree))
}

fn page_visible_for_query(page: SettingsPage, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    if page == PluginConfig {
        let (plugin, _) = store::plugin_settings_target();
        let Some(plugin) = plugin else {
            return false;
        };
        return crate::plugins::settings_tree().iter().any(|node| {
            node.plugin_id == plugin
                && (node.title.to_lowercase().contains(q)
                    || node
                        .sections
                        .iter()
                        .any(|(_, label)| label.to_lowercase().contains(q)))
        });
    }
    matches_page(page, q)
        || PAGES
            .iter()
            .any(|child| parents(*child).any(|p| p == page) && matches_page(*child, q))
}

fn restore_history_query(query: Signal<String>) {
    let restored = store::settings_query();
    query.set(restored.clone());
    let term = restored.trim().to_lowercase();
    if !term.is_empty()
        && store::settings_current_location_is_manual()
        && !page_visible_for_query(store::settings_page(), &term)
    {
        query.set(String::new());
        store::set_settings_query(String::new());
    }
    if store::settings_modified_only() && !store::settings_page_modified(store::settings_page()) {
        store::clear_settings_modified_filter();
    }
}

pub(super) fn heading(query: Signal<String>) -> impl IntoElement {
    let filtered_out = move || no_results(&query.get(), store::settings_modified_only());
    view()
        .w_full()
        .min_h(px(44.))
        .py_1()
        .flex_shrink_0()
        .px_4()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            text(move || {
                if filtered_out() {
                    return nsh_core::t!("settings.title").to_string();
                }
                let page = store::settings_page();
                let mut trail = std::iter::once(page)
                    .chain(parents(page))
                    .map(|p| nsh_core::t!(label(p)))
                    .collect::<Vec<_>>();
                trail.reverse();
                trail.join("  ›  ")
            })
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(
                    move || {
                        !filtered_out() && store::settings_page_modified(store::settings_page())
                    },
                    || {
                        secondary_icon_button(
                            Lucide::RotateCcw,
                            tr("settings.revert"),
                            store::revert_current_settings_page,
                        )
                        .test_id("settings-revert")
                    },
                ))
                .child(when(
                    move || !filtered_out() && store::settings_page() == Toolchains,
                    || {
                        secondary_icon_button(
                            Lucide::Sparkles,
                            tr("settings.auto_detect"),
                            store::detect_toolchain_draft,
                        )
                    },
                ))
                .child(
                    icon_button(
                        Lucide::ArrowLeft,
                        tr("settings.back"),
                        || false,
                        move || {
                            store::settings_back();
                            restore_history_query(query);
                        },
                    )
                    .test_id("settings-back")
                    .disabled(|| !store::settings_can_back())
                    .style_when(|| !store::settings_can_back(), |s| s.opacity(0.4)),
                )
                .child(
                    icon_button(
                        Lucide::ArrowRight,
                        tr("settings.forward"),
                        || false,
                        move || {
                            store::settings_forward();
                            restore_history_query(query);
                        },
                    )
                    .test_id("settings-forward")
                    .disabled(|| !store::settings_can_forward())
                    .style_when(|| !store::settings_can_forward(), |s| s.opacity(0.4)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn SidebarHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::open_preferences();
        let query = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .on_press(|| store::select_settings_page(Logging))
                    .child(text("Log link")),
            )
            .child(
                button()
                    .on_press(|| {
                        store::edit_pref(|p| p.interface.red_green = !p.interface.red_green);
                    })
                    .child(text("Modify appearance")),
            )
            .child(view().flex_1().min_h(px(0.)).w_full().child(sidebar(query)))
    }

    #[test]
    fn links_expand_ancestors_and_filters_exclude_unmodified_pages() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SidebarHarness>());
        config.viewport = nsh_engine::Size::new(px(450.), px(900.));
        let mut ui = nsh_testing::Headless::start(config).unwrap();
        ui.wait_for("Log link")?;
        ui.press("Log link")?;
        ui.wait_for("id:settings.logging")?;
        assert!(ui.screen().selected("id:settings.logging")?);
        ui.press("Modify appearance")?;
        ui.press("id:settings-modified-filter")?;
        ui.wait_for("id:settings.appearance")?;
        assert!(ui.screen().selected("id:settings.appearance")?);
        ui.type_text("id:settings-search", "logging")?;
        ui.wait_for_gone("id:settings.logging", std::time::Duration::from_secs(1))?;
        ui.press("id:settings-modified-filter")?;
        ui.wait_for("id:settings.logging")?;
        assert!(ui.screen().selected("id:settings.logging")?);
        ui.clear("id:settings-search")?;
        ui.wait_for("id:settings.logging")?;
        assert!(ui.screen().selected("id:settings.logging")?);
        Ok(())
    }

    fn search_sidebar() -> Result<nsh_testing::Headless, String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SidebarHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(450.), px(900.));
        nsh_testing::Headless::start(config).map_err(|error| error.to_string())
    }

    fn wait_selected(ui: &mut nsh_testing::Headless, selector: &str) -> Result<(), String> {
        ui.wait_until(
            &format!("`{selector}` selected"),
            std::time::Duration::from_secs(2),
            |screen| screen.selected(selector).is_ok_and(|selected| selected),
        )
    }

    fn sidebar_top(ui: &nsh_testing::Headless, selector: &str) -> Result<f32, String> {
        ui.screen()
            .layout(selector)?
            .map(|layout| layout.bounds.origin.y.0)
            .ok_or_else(|| format!("missing layout for {selector}"))
    }

    #[test]
    fn search_prefers_exact_page_names_over_other_page_matches() -> Result<(), String> {
        let mut ui = search_sidebar()?;
        ui.wait_for("id:settings-search")?;
        for query in ["hvigor", "Hvigor", "HVIGOR"] {
            ui.clear("id:settings-search")?;
            ui.type_text("id:settings-search", query)?;
            ui.wait_for("id:settings.memory_settings")?;
            ui.wait_for("id:settings_categories.hvigor")?;
            ui.wait_for("id:welcome.toolchain_title")?;
            wait_selected(&mut ui, "id:settings_categories.hvigor")?;
            assert!(!ui.screen().selected("id:settings.memory_settings")?);
            let memory = sidebar_top(&ui, "id:settings.memory_settings")?;
            let hvigor = sidebar_top(&ui, "id:settings_categories.hvigor")?;
            let toolchains = sidebar_top(&ui, "id:welcome.toolchain_title")?;
            assert!(
                memory < hvigor && hvigor < toolchains,
                "matching pages should keep tree order for {query:?}: {memory}, {hvigor}, {toolchains}"
            );
        }
        Ok(())
    }

    #[test]
    fn search_falls_back_to_tree_order_within_the_same_priority() -> Result<(), String> {
        let mut ui = search_sidebar()?;
        ui.wait_for("id:settings-search")?;
        ui.type_text("id:settings-search", "hvig")?;
        ui.wait_for("id:settings.memory_settings")?;
        ui.wait_for("id:settings_categories.hvigor")?;
        wait_selected(&mut ui, "id:settings.memory_settings")?;
        Ok(())
    }

    #[test]
    fn search_preserves_exact_option_label_priority() -> Result<(), String> {
        let mut ui = search_sidebar()?;
        ui.wait_for("id:settings-search")?;
        ui.type_text("id:settings-search", "font size")?;
        ui.wait_for("id:settings.appearance")?;
        ui.wait_for("id:prefs.font")?;
        wait_selected(&mut ui, "id:prefs.font")?;
        assert!(!ui.screen().selected("id:settings.appearance")?);

        ui.clear("id:settings-search")?;
        ui.type_text("id:settings-search", "Zoom IDE")?;
        wait_selected(&mut ui, "id:settings.appearance")?;
        Ok(())
    }

    #[test]
    fn search_keyboard_navigation_cycles_filtered_candidates() -> Result<(), String> {
        let mut ui = search_sidebar()?;
        ui.wait_for("id:settings-search")?;
        ui.type_text("id:settings-search", "hvigor")?;
        ui.wait_for("id:settings.memory_settings")?;
        wait_selected(&mut ui, "id:settings_categories.hvigor")?;

        // Tab order after the focused search field: clear, modified filter,
        // Build disclosure and page, then the matching candidate pages.
        for _ in 0..5 {
            ui.press_key("tab")?;
        }
        ui.press_key("return")?;
        wait_selected(&mut ui, "id:settings.memory_settings")?;

        ui.press_key("tab")?;
        ui.press_key("return")?;
        wait_selected(&mut ui, "id:settings_categories.hvigor")?;

        ui.press_key("tab")?;
        ui.press_key("return")?;
        wait_selected(&mut ui, "id:welcome.toolchain_title")?;
        Ok(())
    }

    fn locale_button(
        id: &'static str,
        label: &'static str,
        lang: crate::i18n::LanguageOption,
    ) -> impl IntoElement {
        button()
            .test_id(id)
            .on_press(move || crate::i18n::apply_locale(lang))
            .child(text(label))
    }

    #[component]
    fn LocalizedSidebarHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::open_preferences();
        let query = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(locale_button(
                        "locale.en",
                        "English",
                        crate::i18n::LanguageOption::En,
                    ))
                    .child(locale_button(
                        "locale.zh-cn",
                        "zh-CN",
                        crate::i18n::LanguageOption::ZhCn,
                    ))
                    .child(locale_button(
                        "locale.zh-tw",
                        "zh-TW",
                        crate::i18n::LanguageOption::ZhTw,
                    ))
                    .child(locale_button(
                        "locale.ru",
                        "ru",
                        crate::i18n::LanguageOption::Ru,
                    )),
            )
            .child(view().flex_1().min_h(px(0.)).w_full().child(sidebar(query)))
    }

    #[test]
    fn search_matches_localized_exact_page_names() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LocalizedSidebarHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(450.), px(900.));
        let mut ui = nsh_testing::Headless::start(config).map_err(|error| error.to_string())?;
        ui.wait_for("id:settings-search")?;
        for (locale_id, appearance_label, query) in [
            ("locale.zh-cn", "外观与行为", "字体"),
            ("locale.zh-tw", "外觀與行為", "字型"),
            ("locale.ru", "Внешний вид", "шрифт"),
        ] {
            ui.clear("id:settings-search")?;
            ui.press(&format!("id:{locale_id}"))?;
            ui.wait_for(appearance_label)?;
            ui.type_text("id:settings-search", query)?;
            ui.wait_for("id:settings.appearance")?;
            ui.wait_for("id:prefs.font")?;
            wait_selected(&mut ui, "id:prefs.font")?;
            assert!(!ui.screen().selected("id:settings.appearance")?);
            let appearance = sidebar_top(&ui, "id:settings.appearance")?;
            let font = sidebar_top(&ui, "id:prefs.font")?;
            assert!(
                appearance < font,
                "Font should still follow Appearance in tree order for {locale_id}"
            );
        }
        ui.press("id:locale.en")?;
        ui.clear("id:settings-search")?;
        ui.wait_for("Appearance & Behavior")?;
        Ok(())
    }
}
