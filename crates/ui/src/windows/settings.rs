//! 独立 SDK 与 HarmonyOS / OpenHarmony 工具链设置窗口（持久化到 SQLite settings 表）。

use std::path::{Path, PathBuf};

use nsh_base::{button, input, theme};
use nsh_core::LineHeight;
use nsh_core::desktop::WindowKind;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;

use crate::controls::{
    badge_pill, lucide_icon, primary_icon_button, secondary_button, secondary_icon_button,
    section_header, version_badge,
};
use crate::i18n::{LanguageOption, tr, tr_string};
use crate::icons;
use crate::store;

use super::{tool_window, window_title_bar};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathPickerKind {
    Folder,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathValidation {
    Empty,
    Ready,
    PathCommand,
    Missing,
}

fn validate_path(kind: PathPickerKind, raw: &str) -> PathValidation {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return PathValidation::Empty;
    }
    let path = Path::new(trimmed);
    let exists_ok = match kind {
        PathPickerKind::Folder => path.is_dir(),
        PathPickerKind::File => path.is_file() || (path.exists() && !path.is_dir()),
    };
    if exists_ok {
        return PathValidation::Ready;
    }
    if kind == PathPickerKind::File && !trimmed.contains('/') && !trimmed.contains('\\') {
        return PathValidation::PathCommand;
    }
    PathValidation::Missing
}

fn resolve_initial_directory(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if path.is_dir() {
        Some(path)
    } else {
        path.parent()
            .filter(|parent| parent.is_dir())
            .map(Path::to_path_buf)
    }
}

fn open_field_picker(
    kind: PathPickerKind,
    title_text: String,
    initial_value: String,
    set_val: fn(String),
) {
    let confirm_label = pick_confirm_label();
    spawn(async move {
        let mut dialog = match kind {
            PathPickerKind::Folder => OpenDialog::folders(),
            PathPickerKind::File => OpenDialog::files(),
        }
        .title(title_text)
        .button_label(confirm_label);

        if let Some(start_dir) = resolve_initial_directory(&initial_value) {
            dialog = dialog.directory(start_dir);
        }

        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                if let Some(path) = paths.into_iter().next() {
                    set_val(path.display().to_string());
                }
            }
            Ok(None) => {}
            Err(err) => {
                log::warn!("Toolchain path picker dialog unavailable: {err}");
            }
        }
    });
}

fn browse_label() -> SharedString {
    match store::ui_language() {
        LanguageOption::ZhCn => "浏览…",
        LanguageOption::ZhTw => "瀏覽…",
        LanguageOption::En => "Browse…",
        LanguageOption::Ru => "Обзор…",
    }
    .into()
}

fn pick_confirm_label() -> &'static str {
    match store::ui_language() {
        LanguageOption::ZhCn => "选择",
        LanguageOption::ZhTw => "選擇",
        LanguageOption::En => "Select",
        LanguageOption::Ru => "Выбрать",
    }
}

fn kind_badge_label(kind: PathPickerKind) -> SharedString {
    match (store::ui_language(), kind) {
        (LanguageOption::ZhCn, PathPickerKind::Folder) => "目录",
        (LanguageOption::ZhCn, PathPickerKind::File) => "可执行文件",
        (LanguageOption::ZhTw, PathPickerKind::Folder) => "目錄",
        (LanguageOption::ZhTw, PathPickerKind::File) => "可執行檔",
        (LanguageOption::En, PathPickerKind::Folder) => "Folder",
        (LanguageOption::En, PathPickerKind::File) => "Binary",
        (LanguageOption::Ru, PathPickerKind::Folder) => "Каталог",
        (LanguageOption::Ru, PathPickerKind::File) => "Файл",
    }
    .into()
}

fn sdk_group_title() -> SharedString {
    match store::ui_language() {
        LanguageOption::ZhCn => "SDK 与构建工具链",
        LanguageOption::ZhTw => "SDK 與建置工具鏈",
        LanguageOption::En => "SDK & Build Toolchain",
        LanguageOption::Ru => "SDK и инструменты сборки",
    }
    .into()
}

fn runtime_group_title() -> SharedString {
    match store::ui_language() {
        LanguageOption::ZhCn => "设备通信与运行时环境",
        LanguageOption::ZhTw => "裝置通訊與執行階段環境",
        LanguageOption::En => "Device & Runtime Environment",
        LanguageOption::Ru => "Устройства и среда выполнения",
    }
    .into()
}

fn footer_hint_text() -> SharedString {
    match store::ui_language() {
        LanguageOption::ZhCn => "支持自动探测环境变量与本地常见安装目录，保存后立即同步 HDC 与 LSP",
        LanguageOption::ZhTw => "支援自動偵測環境變數與本機常見安裝目錄，儲存後立即同步 HDC 與 LSP",
        LanguageOption::En => "Auto-detect scans environment & standard locations; saving syncs HDC and LSP",
        LanguageOption::Ru => "Автопоиск проверяет окружение и типовые пути; сохранение обновит HDC и LSP",
    }
    .into()
}

fn configured_counts() -> (usize, usize) {
    let entries = [
        (PathPickerKind::Folder, store::draft_sdk_path()),
        (PathPickerKind::File, store::draft_ohpm_path()),
        (PathPickerKind::File, store::draft_hvigorw_path()),
        (PathPickerKind::File, store::draft_hdc_path()),
        (PathPickerKind::File, store::draft_node_path()),
        (PathPickerKind::Folder, store::draft_java_home()),
    ];
    let configured = entries
        .iter()
        .filter(|(_, val)| !val.trim().is_empty())
        .count();
    let ready = entries
        .iter()
        .filter(|(kind, val)| {
            matches!(
                validate_path(*kind, val),
                PathValidation::Ready | PathValidation::PathCommand
            )
        })
        .count();
    (configured, ready)
}

fn sdk_group_badge() -> SharedString {
    let ready = [
        (PathPickerKind::Folder, store::draft_sdk_path()),
        (PathPickerKind::File, store::draft_ohpm_path()),
        (PathPickerKind::File, store::draft_hvigorw_path()),
    ]
    .into_iter()
    .filter(|(kind, val)| !val.trim().is_empty() && validate_path(*kind, val) != PathValidation::Missing)
    .count();
    format!("{ready}/3").into()
}

fn runtime_group_badge() -> SharedString {
    let ready = [
        (PathPickerKind::File, store::draft_hdc_path()),
        (PathPickerKind::File, store::draft_node_path()),
        (PathPickerKind::Folder, store::draft_java_home()),
    ]
    .into_iter()
    .filter(|(kind, val)| !val.trim().is_empty() && validate_path(*kind, val) != PathValidation::Missing)
    .count();
    format!("{ready}/3").into()
}

fn detection_banner_text() -> SharedString {
    let (configured, ready) = configured_counts();
    match store::ui_language() {
        LanguageOption::ZhCn => {
            if configured == 0 {
                "尚未填写工具链路径，可点击右上角「自动探测」或逐项「浏览…」选择".to_owned()
            } else {
                format!("已配置 {configured}/6 项工具链路径，其中 {ready} 项本机可用")
            }
        }
        LanguageOption::ZhTw => {
            if configured == 0 {
                "尚未填寫工具鏈路徑，可點擊右上角「自動偵測」或逐項「瀏覽…」選取".to_owned()
            } else {
                format!("已設定 {configured}/6 項工具鏈路徑，其中 {ready} 項本機可用")
            }
        }
        LanguageOption::En => {
            if configured == 0 {
                "No paths configured yet. Click Auto Detect or Browse… for each tool.".to_owned()
            } else {
                format!("{configured}/6 toolchain paths configured ({ready} verified on disk)")
            }
        }
        LanguageOption::Ru => {
            if configured == 0 {
                "Пути не заданы. Нажмите «Автопоиск» или «Обзор…» для выбора.".to_owned()
            } else {
                format!("Настроено {configured}/6 путей (доступно локально: {ready})")
            }
        }
    }
    .into()
}

fn validation_label(kind: PathPickerKind, val: &str) -> SharedString {
    match validate_path(kind, val) {
        PathValidation::Empty => match kind {
            PathPickerKind::Folder => nsh_core::t!("settings.not_configured").into(),
            PathPickerKind::File => nsh_core::t!("settings.not_detected").into(),
        },
        PathValidation::Ready => match store::ui_language() {
            LanguageOption::ZhCn => "已就绪",
            LanguageOption::ZhTw => "已就緒",
            LanguageOption::En => "Ready",
            LanguageOption::Ru => "Готово",
        }
        .into(),
        PathValidation::PathCommand => "PATH".into(),
        PathValidation::Missing => match store::ui_language() {
            LanguageOption::ZhCn => "路径无效",
            LanguageOption::ZhTw => "路徑無效",
            LanguageOption::En => "Not Found",
            LanguageOption::Ru => "Не найден",
        }
        .into(),
    }
}

pub fn settings_window() -> impl IntoElement {
    tool_window(
        "open-deveco-settings",
        WindowKind::Dialog,
        (620.0, 560.0),
        tr_string("settings.title"),
        store::show_settings_modal,
        store::set_settings_window_open,
        settings_window_content,
    )
}

fn settings_window_content() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(window_title_bar(icons::SETTINGS, tr("settings.title"), None))
        .child(settings_header())
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .px_5()
                        .py_4()
                        .flex_col()
                        .gap_4()
                        .child(sdk_toolchain_group())
                        .child(runtime_toolchain_group()),
                ),
        )
        .child(settings_footer())
}

fn settings_header() -> impl IntoElement {
    view()
        .w_full()
        .px_5()
        .pt_3()
        .pb_3()
        .flex_col()
        .gap_2p5()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_2p5()
                        .child(
                            view()
                                .w(px(28.0))
                                .h(px(28.0))
                                .flex_shrink_0()
                                .rounded(move || theme().radius)
                                .bg(move || theme().muted)
                                .border_1()
                                .border_color(move || theme().border)
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(icons::WRENCH, 14.0, move || {
                                    color(theme().primary)
                                })),
                        )
                        .child(
                            text(tr("settings.subtitle"))
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(secondary_icon_button(
                    icons::SPARKLES,
                    tr("settings.auto_detect"),
                    store::detect_toolchain_draft,
                )),
        )
        .child(
            view()
                .w_full()
                .px_3()
                .py_2()
                .rounded(move || theme().radius)
                .bg(move || theme().muted)
                .border_1()
                .border_color(move || theme().border)
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(lucide_icon(
                            move || -> SharedString {
                                if configured_counts().1 > 0 {
                                    icons::CHECK_CIRCLE.into()
                                } else {
                                    icons::INFO.into()
                                }
                            },
                            13.5,
                            move || {
                                if configured_counts().1 > 0 {
                                    hsla(0.38, 0.62, 0.56, 1.0)
                                } else {
                                    color(theme().muted_foreground)
                                }
                            },
                        ))
                        .child(
                            text(detection_banner_text)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(badge_pill(
                    move || -> SharedString {
                        let (configured, _) = configured_counts();
                        format!("{configured} / 6").into()
                    },
                    move || {
                        let (configured, ready) = configured_counts();
                        if configured > 0 && ready == configured {
                            hsla(0.38, 0.52, 0.34, 1.0).into()
                        } else if configured > 0 {
                            theme().primary
                        } else {
                            theme().secondary
                        }
                    },
                )),
        )
}

fn sdk_toolchain_group() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            sdk_group_title,
            Some(version_badge(sdk_group_badge).into_element()),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3p5()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(field_row(
                    icons::FOLDER,
                    "settings.sdk_root",
                    tr_string("settings.sdk_placeholder"),
                    PathPickerKind::Folder,
                    store::draft_sdk_path,
                    store::set_draft_sdk_path,
                ))
                .child(field_row(
                    icons::PACKAGE,
                    "settings.ohpm_label",
                    tr_string("settings.ohpm_placeholder"),
                    PathPickerKind::File,
                    store::draft_ohpm_path,
                    store::set_draft_ohpm_path,
                ))
                .child(field_row(
                    icons::HAMMER,
                    "settings.hvigorw_label",
                    tr_string("settings.hvigorw_placeholder"),
                    PathPickerKind::File,
                    store::draft_hvigorw_path,
                    store::set_draft_hvigorw_path,
                )),
        )
}

fn runtime_toolchain_group() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .child(section_header(
            runtime_group_title,
            Some(version_badge(runtime_group_badge).into_element()),
        ))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_3p5()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().card)
                .border_1()
                .border_color(move || theme().border)
                .child(field_row(
                    icons::SMARTPHONE,
                    "settings.hdc_label",
                    tr_string("settings.hdc_placeholder"),
                    PathPickerKind::File,
                    store::draft_hdc_path,
                    store::set_draft_hdc_path,
                ))
                .child(field_row(
                    icons::CODE,
                    "settings.node_label",
                    tr_string("settings.node_placeholder"),
                    PathPickerKind::File,
                    store::draft_node_path,
                    store::set_draft_node_path,
                ))
                .child(field_row(
                    icons::CPU,
                    "settings.java_label",
                    tr_string("settings.java_placeholder"),
                    PathPickerKind::Folder,
                    store::draft_java_home,
                    store::set_draft_java_home,
                )),
        )
}

fn settings_footer() -> impl IntoElement {
    view()
        .w_full()
        .px_5()
        .py_3()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .border_t_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(lucide_icon(icons::INFO, 12.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(footer_hint_text)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap_2()
                .child(secondary_button(
                    tr("modals.cancel"),
                    store::close_settings_modal,
                ))
                .child(primary_icon_button(
                    icons::CHECK,
                    tr("settings.save"),
                    store::save_toolchain_modal,
                )),
        )
}

fn field_row(
    glyph: &'static str,
    label_key: &'static str,
    placeholder_text: impl IntoReactive<String>,
    picker_kind: PathPickerKind,
    get_val: fn() -> String,
    set_val: fn(String),
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(glyph, 12.5, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(tr(label_key))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(version_badge(move || kind_badge_label(picker_kind))),
                )
                .child(field_status_pill(picker_kind, get_val)),
        )
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    input()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(30.0))
                        .px_2p5()
                        .rounded(move || theme().radius)
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(get_val)
                        .on_change(move |val: &str| set_val(val.to_owned()))
                        .placeholder(placeholder_text)
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(12.5))
                        .text_color(move || theme().foreground),
                )
                .child(
                    button()
                        .accessibility_label(move || {
                            SharedString::from(format!(
                                "{} - {}",
                                nsh_core::t!(label_key),
                                browse_label()
                            ))
                        })
                        .on_press(move || {
                            open_field_picker(
                                picker_kind,
                                nsh_core::t!(label_key),
                                get_val(),
                                set_val,
                            );
                        })
                        .h(px(30.0))
                        .px_2p5()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1p5()
                        .rounded(move || theme().radius)
                        .bg(move || theme().secondary)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.82))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .child(lucide_icon(icons::FOLDER_OPEN, 12.5, move || {
                            color(theme().secondary_foreground)
                        }))
                        .child(
                            text(browse_label)
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().secondary_foreground),
                        ),
                ),
        )
}

fn field_status_pill(kind: PathPickerKind, get_val: fn() -> String) -> impl IntoElement {
    view()
        .h(px(20.0))
        .px_2()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded_full()
        .bg(move || {
            let val = get_val();
            match validate_path(kind, &val) {
                PathValidation::Empty => theme().muted,
                PathValidation::Ready => hsla(0.38, 0.50, 0.28, 1.0).into(),
                PathValidation::PathCommand => theme().primary,
                PathValidation::Missing => hsla(0.10, 0.58, 0.30, 1.0).into(),
            }
        })
        .border_1()
        .border_color(move || {
            let val = get_val();
            match validate_path(kind, &val) {
                PathValidation::Empty => theme().border,
                PathValidation::Ready => hsla(0.38, 0.55, 0.42, 1.0).into(),
                PathValidation::PathCommand => theme().primary,
                PathValidation::Missing => hsla(0.10, 0.65, 0.48, 1.0).into(),
            }
        })
        .child(lucide_icon(
            move || -> SharedString {
                let val = get_val();
                match validate_path(kind, &val) {
                    PathValidation::Empty => icons::CIRCLE_DOT.into(),
                    PathValidation::Ready | PathValidation::PathCommand => icons::CHECK.into(),
                    PathValidation::Missing => icons::ALERT_TRIANGLE.into(),
                }
            },
            10.5,
            move || {
                let val = get_val();
                match validate_path(kind, &val) {
                    PathValidation::Empty => color(theme().muted_foreground),
                    PathValidation::Ready | PathValidation::PathCommand => {
                        color(theme().primary_foreground)
                    }
                    PathValidation::Missing => hsla(0.11, 0.85, 0.72, 1.0),
                }
            },
        ))
        .child(
            text(move || {
                let val = get_val();
                validation_label(kind, &val)
            })
            .text_size(px(11.0))
            .line_height(LineHeight::Normal)
            .font_weight(FontWeight::MEDIUM)
            .text_color(move || {
                let val = get_val();
                match validate_path(kind, &val) {
                    PathValidation::Empty => theme().muted_foreground,
                    PathValidation::Ready | PathValidation::PathCommand => {
                        theme().primary_foreground
                    }
                    PathValidation::Missing => hsla(0.11, 0.85, 0.80, 1.0).into(),
                }
            }),
        )
}

#[cfg(test)]
mod tests {
    use nsh_core::file_dialog::{FileRequest, OpenDialogKind};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    #[test]
    fn settings_window_renders_all_fields_browse_buttons_and_scrolls_on_small_viewport()
    -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(840.0), Points(560.0)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("headless app should start");

        app.wait_for("Open-DevEco")?;
        app.press("自定义")?;
        app.wait_for("SDK 与工具链")?;
        app.press("SDK 与工具链")?;

        app.wait_for("SDK 与工具链设置")?;
        app.wait_for("SDK 与构建工具链")?;
        app.wait_for("设备通信与运行时环境")?;
        app.wait_for("SDK 根目录")?;
        app.wait_for("ohpm")?;
        app.wait_for("hvigorw")?;
        app.wait_for("hdc")?;
        app.wait_for("Node.js")?;
        app.wait_for("JAVA_HOME")?;
        app.wait_for("浏览…")?;
        app.wait_for("自动探测")?;
        app.wait_for("保存设置")?;

        // Verify the scrollable body and window controls fit cleanly inside 840x560.
        let save_btn = app
            .screen()
            .layout("保存设置")?
            .ok_or_else(|| "保存设置 button should have layout".to_owned())?;
        assert!(
            save_btn.bounds.origin.y + save_btn.bounds.size.height <= Points(560.0),
            "footer Save button should not overflow 560pt viewport: {:?}",
            save_btn.bounds
        );

        let title = app
            .screen()
            .layout("SDK 与工具链设置")?
            .ok_or_else(|| "window title should have layout".to_owned())?;
        assert!(
            title.bounds.origin.y >= Points(0.0),
            "window header should not overflow top of 560pt viewport: {:?}",
            title.bounds
        );

        // Verify all 6 Browse buttons exist with non-zero layout bounds.
        for field in [
            "SDK 根目录 - 浏览…",
            "ohpm - 浏览…",
            "hvigorw - 浏览…",
            "hdc - 浏览…",
            "Node.js - 浏览…",
            "JAVA_HOME - 浏览…",
        ] {
            let layout = app
                .screen()
                .layout(field)?
                .ok_or_else(|| format!("browse button '{field}' should exist"))?;
            assert!(
                layout.bounds.size.width > Points(0.0) && layout.bounds.size.height > Points(0.0),
                "browse button '{field}' should have non-zero bounds: {:?}",
                layout.bounds
            );
        }

        // Verify scroll container has bounded height inside 840x560 viewport (prevents overflow).
        let modal_scroll = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.scroll.is_some() && n.bounds.size.width >= Points(500.0))
            .ok_or_else(|| "settings window should contain a scrollable body".to_owned())?;
        assert!(
            modal_scroll.bounds.size.height > Points(120.0)
                && modal_scroll.bounds.origin.y + modal_scroll.bounds.size.height <= Points(560.0),
            "settings scroll body should stay bounded inside 560pt height: {:?}",
            modal_scroll.bounds
        );

        // Verify folder picker updates draft SDK path and status badge.
        let temp_dir = std::env::temp_dir().join("open_deveco_settings_test_sdk");
        let _ = std::fs::create_dir_all(&temp_dir);
        let dummy_ohpm = temp_dir.join("ohpm");
        let _ = std::fs::write(&dummy_ohpm, b"#!/bin/sh\n");

        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("SDK 根目录 - 浏览…")?;
        app.wait_for("已就绪")?;
        assert!(
            app.screen().file_requests().iter().any(|req| {
                matches!(
                    req,
                    FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Folders
                )
            }),
            "SDK browse should open folder picker: {:?}",
            app.screen().file_requests()
        );

        // Verify file picker updates draft ohpm path with OpenDialog::files().
        app.on_pick_paths(vec![dummy_ohpm.clone()])?;
        app.press("ohpm - 浏览…")?;
        app.wait_for("2/3")?;
        assert!(
            app.screen().file_requests().iter().any(|req| {
                matches!(
                    req,
                    FileRequest::OpenDialog(d) if d.kind == OpenDialogKind::Files
                )
            }),
            "ohpm browse should open file picker: {:?}",
            app.screen().file_requests()
        );

        // Scroll down inside window and verify JAVA_HOME folder picker works as well.
        let _ = app.scroll("JAVA_HOME - 浏览…", Points(260.0));
        let before_count = app.screen().file_requests().len();
        app.on_pick_paths(vec![temp_dir.clone()])?;
        app.press("JAVA_HOME - 浏览…")?;
        app.wait_for("1/3")?;
        let after_reqs = app.screen().file_requests();
        assert!(
            after_reqs.len() > before_count
                && matches!(
                    after_reqs.last(),
                    Some(FileRequest::OpenDialog(d)) if d.kind == OpenDialogKind::Folders
                ),
            "JAVA_HOME browse should open folder picker: {:?}",
            after_reqs
        );

        // Verify Auto Detect button runs cleanly.
        app.press("自动探测")?;

        let _ = std::fs::remove_dir_all(&temp_dir);

        // Verify path validation helper semantics.
        let existing_dir = std::env::temp_dir();
        assert_eq!(
            validate_path(PathPickerKind::Folder, &existing_dir.display().to_string()),
            PathValidation::Ready
        );
        assert_eq!(
            validate_path(PathPickerKind::Folder, "/definitely/nonexistent/sdk/path"),
            PathValidation::Missing
        );
        assert_eq!(
            validate_path(PathPickerKind::File, "hdc"),
            PathValidation::PathCommand
        );
        assert_eq!(
            validate_path(PathPickerKind::File, ""),
            PathValidation::Empty
        );

        app.press("取消")?;
        Ok(())
    }
}
