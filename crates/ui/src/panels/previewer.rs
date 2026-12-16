//! 右侧辅助栏：ArkUI Previewer 实时预览面板。
//!
//! 严格遵守 `AGENTS.md` 模块边界约定：
//! - 仅通过 `crate::services::app_services().preview` 与 `crate::store` 调度预览快照，不直接调用外部 CLI；
//! - 支持 `.ets` 编辑保存实时刷新、多机型（Phone / Foldable / Tablet）边框预览与 `@State` 状态变量展示。

use std::path::{Path, PathBuf};

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{LanguageId, PreviewNode, PreviewSnapshot};

use crate::controls::{
    badge_pill, lucide_icon, primary_icon_button, scope_chip, secondary_icon_button,
    section_header, version_badge,
};
use crate::i18n::tr;
use crate::icons;
use crate::services::app_services;
use crate::store;

use super::{error_banner, hash_str};

const MAX_PREVIEW_RENDER_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewDeviceProfile {
    #[default]
    Phone,
    Foldable,
    Tablet,
}

impl PreviewDeviceProfile {
    fn label_key(self) -> &'static str {
        match self {
            Self::Phone => "panels.preview_device_phone",
            Self::Foldable => "panels.preview_device_fold",
            Self::Tablet => "panels.preview_device_tablet",
        }
    }

    fn width_pt(self) -> f32 {
        match self {
            Self::Phone => 232.0,
            Self::Foldable => 282.0,
            Self::Tablet => 298.0,
        }
    }

    fn height_pt(self) -> f32 {
        match self {
            Self::Phone => 448.0,
            Self::Foldable => 348.0,
            Self::Tablet => 232.0,
        }
    }

    fn bezel_radius_pt(self) -> f32 {
        match self {
            Self::Phone => 24.0,
            Self::Foldable => 18.0,
            Self::Tablet => 14.0,
        }
    }

    fn screen_radius_pt(self) -> f32 {
        match self {
            Self::Phone => 17.0,
            Self::Foldable => 12.0,
            Self::Tablet => 9.0,
        }
    }

    fn badge_label(self) -> &'static str {
        match self {
            Self::Phone => "Phone",
            Self::Foldable => "Foldable",
            Self::Tablet => "Tablet",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct PreviewRenderKey {
    entry_file: PathBuf,
    revision: u64,
    content_hash: u64,
    sdk_path: Option<String>,
}

#[derive(Clone, Default)]
struct PreviewerPanelState {
    preview_device: PreviewDeviceProfile,
    preview_snapshot: Option<PreviewSnapshot>,
    preview_error: Option<SharedString>,
    preview_last_key: Option<PreviewRenderKey>,
}

fn preview_state() -> Signal<PreviewerPanelState> {
    global::<PreviewerPanelState>()
}

fn preview_device() -> PreviewDeviceProfile {
    preview_state().with(|s| s.preview_device)
}

fn set_preview_device(profile: PreviewDeviceProfile) {
    preview_state().update(|s| s.preview_device = profile);
}

fn preview_snapshot() -> Option<PreviewSnapshot> {
    preview_state().with(|s| s.preview_snapshot.clone())
}

fn preview_error() -> Option<SharedString> {
    preview_state().with(|s| s.preview_error.clone())
}

fn is_ets_file(path: &Path, lang: LanguageId) -> bool {
    lang == LanguageId::ArkTs
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ets"))
}

fn refresh_preview_now() {
    let toolchain = store::current_toolchain();
    let target = store::active_file_info().map(|(_, p, _, _, c)| (p, Some(c)));
    let (entry_file, source_opt) = match target {
        Some((p, c)) => (p, c),
        None => (
            store::current_project_root().join("entry/src/main/ets/pages/Index.ets"),
            None,
        ),
    };
    store::bump_preview_revision();
    let rev = store::preview_revision();

    match app_services()
        .preview
        .render_snapshot(&entry_file, source_opt.as_deref(), &toolchain)
    {
        Ok(snap) => {
            let hash = source_opt.as_deref().map(hash_str).unwrap_or(0);
            let note = snap.notes.clone();
            preview_state().update(|s| {
                s.preview_last_key = Some(PreviewRenderKey {
                    entry_file,
                    revision: rev,
                    content_hash: hash,
                    sdk_path: toolchain.sdk_path.clone(),
                });
                s.preview_snapshot = Some(snap);
                s.preview_error = None;
            });
            store::push_workspace_log(format!("[preview] {note}"));
        }
        Err(err) => {
            let msg = err.to_string();
            preview_state().update(|s| {
                s.preview_error = Some(msg.clone().into());
            });
            store::push_workspace_log(format!("[preview] Snapshot failed: {msg}"));
        }
    }
}

fn start_preview_and_render() {
    store::trigger_preview();
    refresh_preview_now();
}

/// 渲染右侧辅助栏「Previewer」面板（支持 `.ets` 编辑保存实时刷新与多机型边框预览）。
pub fn previewer_body() -> impl IntoElement {
    effect(move || {
        let file_info = store::active_file_info();
        let revision = store::preview_revision();
        let toolchain = store::current_toolchain();

        let Some((_, full_path, _, lang, content)) = file_info else {
            return;
        };
        if !is_ets_file(&full_path, lang) {
            return;
        }
        let next_key = PreviewRenderKey {
            entry_file: full_path.clone(),
            revision,
            content_hash: hash_str(&content),
            sdk_path: toolchain.sdk_path.clone(),
        };
        let already_rendered =
            preview_state().with_untracked(|s| s.preview_last_key.as_ref() == Some(&next_key));
        if already_rendered {
            return;
        }
        match app_services()
            .preview
            .render_snapshot(&full_path, Some(&content), &toolchain)
        {
            Ok(snap) => {
                preview_state().update(|s| {
                    s.preview_last_key = Some(next_key);
                    s.preview_snapshot = Some(snap);
                    s.preview_error = None;
                });
            }
            Err(err) => {
                preview_state().update(|s| {
                    s.preview_last_key = Some(next_key);
                    s.preview_error = Some(err.to_string().into());
                });
            }
        }
    });

    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_2p5()
        .child(section_header(
            tr("panels.preview_title"),
            Some(version_badge(store::preview_state_label).into_element()),
        ))
        // 组件名与 rich_previewer 检测徽章
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(badge_pill(
                    move || -> SharedString {
                        preview_snapshot()
                            .map(|s| {
                                if s.component_name.trim().is_empty() {
                                    "ArkUI".to_owned()
                                } else {
                                    s.component_name
                                }
                            })
                            .unwrap_or_else(|| "ArkUI".to_owned())
                            .into()
                    },
                    move || theme().ring,
                ))
                .child(badge_pill(
                    move || -> SharedString {
                        match preview_snapshot().and_then(|s| s.rich_previewer_path) {
                            Some(path) => path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(|name| format!("rich_previewer ({name})"))
                                .unwrap_or_else(|| "rich_previewer".to_owned())
                                .into(),
                            None => "AST Preview".into(),
                        }
                    },
                    move || {
                        if preview_snapshot().is_some_and(|s| s.rich_previewer_path.is_some()) {
                            crate::theme::SUCCESS
                        } else {
                            theme().muted_foreground
                        }
                    },
                )),
        )
        // 机型切换胶囊（Phone / Foldable / Tablet）
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(scope_chip(
                    tr(PreviewDeviceProfile::Phone.label_key()),
                    move || preview_device() == PreviewDeviceProfile::Phone,
                    || set_preview_device(PreviewDeviceProfile::Phone),
                ))
                .child(scope_chip(
                    tr(PreviewDeviceProfile::Foldable.label_key()),
                    move || preview_device() == PreviewDeviceProfile::Foldable,
                    || set_preview_device(PreviewDeviceProfile::Foldable),
                ))
                .child(scope_chip(
                    tr(PreviewDeviceProfile::Tablet.label_key()),
                    move || preview_device() == PreviewDeviceProfile::Tablet,
                    || set_preview_device(PreviewDeviceProfile::Tablet),
                )),
        )
        // 启动预览 / 刷新预览按钮
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(secondary_icon_button(
                    icons::PLAY,
                    tr("panels.start_preview"),
                    start_preview_and_render,
                ))
                .child(primary_icon_button(
                    icons::REFRESH_CW,
                    tr("panels.preview_refresh"),
                    refresh_preview_now,
                )),
        )
        .child(when(
            move || preview_error().is_some(),
            || error_banner(move || preview_error().unwrap_or_default()),
        ))
        // @State / @Prop / @Link 状态变量胶囊行
        .child(when(
            move || preview_snapshot().is_some_and(|s| !s.state_vars.is_empty()),
            || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .rounded(move || theme().radius)
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .gap_1p5()
                    .child(
                        text(tr("panels.preview_state_vars"))
                            .text_size(px(11.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .w_full()
                            .min_w(px(0.0))
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .child(each(
                                move || {
                                    preview_snapshot()
                                        .map(|s| {
                                            s.state_vars.into_iter().enumerate().collect::<Vec<_>>()
                                        })
                                        .unwrap_or_default()
                                },
                                |(idx, (name, val))| format!("{idx}:{name}:{val}"),
                                |item, _| {
                                    let (_, (name, val)) = item.get_untracked();
                                    let label: SharedString = if val.is_empty() {
                                        format!("@{name}").into()
                                    } else {
                                        format!("@{name} = {val}").into()
                                    };
                                    version_badge(label)
                                },
                            )),
                    )
            },
        ))
        // 按机型匹配比例的圆角设备边框画布
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .items_center()
                .justify_center()
                .child(preview_device_frame()),
        )
        // 底部解析诊断说明
        .child(when(
            move || preview_snapshot().is_some_and(|s| !s.notes.is_empty()),
            || {
                text(move || {
                    preview_snapshot()
                        .map(|s| s.notes)
                        .unwrap_or_default()
                })
                .w_full()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground)
            },
        ))
}

fn preview_device_frame() -> impl IntoElement {
    view()
        .w(move || px(preview_device().width_pt()))
        .max_w(relative(1.0))
        .aspect_ratio(move || preview_device().width_pt() / preview_device().height_pt())
        .p_2()
        .rounded(move || px(preview_device().bezel_radius_pt()))
        .bg(hsla(0.62, 0.14, 0.12, 1.0))
        .border_2()
        .border_color(move || theme().border)
        .shadow_md()
        .flex_col()
        .overflow_hidden()
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .rounded(move || px(preview_device().screen_radius_pt()))
                .bg(hsla(0.60, 0.16, 0.97, 1.0))
                .overflow_hidden()
                .flex_col()
                // 模拟设备顶部状态栏
                .child(
                    view()
                        .h(px(22.0))
                        .w_full()
                        .px_2p5()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .bg(hsla(0.60, 0.14, 0.92, 1.0))
                        .border_b_1()
                        .border_color(hsla(0.60, 0.12, 0.84, 1.0))
                        .child(
                            text("14:50")
                                .text_size(px(10.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(0.58, 0.30, 0.22, 1.0)),
                        )
                        .child(when(
                            move || preview_device() == PreviewDeviceProfile::Phone,
                            || {
                                view()
                                    .w(px(48.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(hsla(0.62, 0.16, 0.16, 1.0))
                            },
                        ))
                        .child(
                            text(move || preview_device().badge_label())
                                .text_size(px(10.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(0.58, 0.22, 0.36, 1.0)),
                        ),
                )
                // 可滚动的结构化 ArkUI 组件画布
                .child(
                    scroll()
                        .flex_1()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(dynamic(move || {
                            let snap = preview_snapshot();
                            match snap {
                                Some(s) if !s.nodes.is_empty() => {
                                    let roots = build_preview_tree(&s.nodes);
                                    view()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .p_2()
                                        .flex_col()
                                        .gap_1p5()
                                        .children(
                                            roots
                                                .into_iter()
                                                .map(|n| render_preview_tree_node(n, false, 0)),
                                        )
                                        .into_element()
                                }
                                _ => view()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .p_4()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .child(lucide_icon(icons::SMARTPHONE, 26.0, || {
                                        hsla(0.60, 0.15, 0.55, 1.0)
                                    }))
                                    .child(
                                        text(tr("panels.preview_stub_subtitle"))
                                            .w_full()
                                            .text_center()
                                            .text_size(px(13.0))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(hsla(0.58, 0.30, 0.20, 1.0)),
                                    )
                                    .child(
                                        text(tr("panels.preview_empty_hint"))
                                            .w_full()
                                            .text_center()
                                            .text_size(px(11.0))
                                            .line_height(LineHeight::Normal)
                                            .text_color(hsla(0.58, 0.16, 0.42, 1.0)),
                                    )
                                    .into_element(),
                            }
                        })),
                )
                // 底部导航手势条
                .child(
                    view()
                        .h(px(12.0))
                        .w_full()
                        .items_center()
                        .justify_center()
                        .child(
                            view()
                                .w(px(64.0))
                                .h(px(3.0))
                                .rounded_full()
                                .bg(hsla(0.60, 0.15, 0.45, 0.40)),
                        ),
                ),
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewTreeNode {
    node: PreviewNode,
    children: Vec<PreviewTreeNode>,
}

fn build_preview_tree(nodes: &[PreviewNode]) -> Vec<PreviewTreeNode> {
    let mut roots: Vec<PreviewTreeNode> = Vec::new();
    let mut stack: Vec<(usize, PreviewTreeNode)> = Vec::new();

    for node in nodes {
        while let Some((top_depth, _)) = stack.last() {
            if *top_depth >= node.depth {
                let (_, completed) = stack.pop().expect("non-empty stack");
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(completed);
                } else {
                    roots.push(completed);
                }
            } else {
                break;
            }
        }
        stack.push((
            node.depth,
            PreviewTreeNode {
                node: node.clone(),
                children: Vec::new(),
            },
        ));
    }

    while let Some((_, completed)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(completed);
        } else {
            roots.push(completed);
        }
    }

    roots
}

fn render_preview_tree_node(tree: PreviewTreeNode, in_row: bool, depth: usize) -> AnyElement {
    if depth >= MAX_PREVIEW_RENDER_DEPTH {
        return view()
            .px_1p5()
            .py_0p5()
            .rounded(px(4.0))
            .bg(hsla(0.60, 0.12, 0.90, 1.0))
            .child(
                text("...")
                    .text_size(px(10.0))
                    .line_height(LineHeight::Normal)
                    .text_color(hsla(0.58, 0.20, 0.40, 1.0)),
            )
            .into_element();
    }

    let node = tree.node;
    let children = tree.children;
    let kind = node.kind.as_str();

    let bg_color = prop_color(&node.props, &["backgroundColor"]);
    let font_color = prop_color(&node.props, &["fontColor", "color"]);
    let font_size = prop_f32(&node.props, "fontSize");
    let font_weight = prop_font_weight(&node.props);
    let border_radius = prop_f32(&node.props, "borderRadius");
    let padding = prop_f32(&node.props, "padding");
    let full_width = prop_is_full(&node.props, "width");

    match kind {
        "Text" | "Span" => {
            let content = if node.label.trim().is_empty() {
                "Text".to_owned()
            } else {
                node.label
            };
            let size_pt = font_size.map(|s| (s * 0.68).clamp(10.0, 21.0)).unwrap_or(12.5);
            let fg = font_color.unwrap_or_else(|| match bg_color {
                Some(bg) if bg.luminance() < 0.35 => white(),
                _ => hsla(0.58, 0.34, 0.14, 1.0),
            });
            let txt = text(content)
                .text_size(px(size_pt))
                .line_height(LineHeight::Normal)
                .font_weight(font_weight.unwrap_or(FontWeight::NORMAL))
                .text_color(fg)
                .when(!in_row || full_width, |t| t.w_full().min_w(px(0.0)));

            if bg_color.is_some() || border_radius.is_some() {
                view()
                    .px_2()
                    .py_1()
                    .rounded(px(border_radius.unwrap_or(6.0).clamp(0.0, 18.0)))
                    .when_some(bg_color, |v, c| v.bg(c))
                    .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                    .child(txt)
                    .into_element()
            } else {
                txt.into_element()
            }
        }
        "Button" => {
            let bg = bg_color.unwrap_or_else(|| hsla(0.61, 0.92, 0.50, 1.0));
            let fg = font_color.unwrap_or_else(|| {
                if bg.luminance() > 0.65 {
                    hsla(0.58, 0.34, 0.14, 1.0)
                } else {
                    white()
                }
            });
            let radius = border_radius.unwrap_or(14.0).clamp(2.0, 20.0);
            let label = if node.label.trim().is_empty() {
                "Button".to_owned()
            } else {
                node.label
            };
            let mut btn = view()
                .px_3()
                .py_1p5()
                .rounded(px(radius))
                .bg(bg)
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .shadow_2xs()
                .when(full_width, |v| v.w_full().min_w(px(0.0)));
            if children.is_empty() {
                btn = btn.child(
                    text(label)
                        .text_size(px(font_size.map(|s| (s * 0.72).clamp(10.5, 16.0)).unwrap_or(12.0)))
                        .line_height(LineHeight::Normal)
                        .font_weight(font_weight.unwrap_or(FontWeight::MEDIUM))
                        .text_color(fg),
                );
            } else {
                btn = btn.children(
                    children
                        .into_iter()
                        .map(|c| render_preview_tree_node(c, true, depth + 1)),
                );
            }
            btn.into_element()
        }
        "TextInput" | "TextArea" | "Search" => {
            let placeholder = extract_object_prop(&node.label, "placeholder")
                .or_else(|| extract_object_prop(&node.label, "text"))
                .unwrap_or_else(|| {
                    let trimmed = node.label.trim();
                    if trimmed.is_empty() || trimmed.starts_with('{') {
                        node.kind.clone()
                    } else {
                        trimmed.to_owned()
                    }
                });
            let is_textarea = kind == "TextArea";
            let is_search = kind == "Search";
            view()
                .w_full()
                .min_w(px(0.0))
                .when(is_textarea, |v| v.min_h(px(46.0)).items_start())
                .when(!is_textarea, |v| v.min_h(px(28.0)).items_center())
                .px_2()
                .py_1()
                .rounded(px(border_radius.unwrap_or(8.0).clamp(2.0, 18.0)))
                .bg(bg_color.unwrap_or_else(white))
                .border_1()
                .border_color(hsla(0.58, 0.16, 0.78, 1.0))
                .flex_row()
                .gap_1p5()
                .when(is_search, |v| {
                    v.child(lucide_icon(icons::SEARCH, 11.5, || {
                        hsla(0.58, 0.16, 0.48, 1.0)
                    }))
                })
                .child(
                    text(placeholder)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(hsla(0.58, 0.14, 0.50, 1.0)),
                )
                .into_element()
        }
        "Divider" => view()
            .w_full()
            .h(px(1.0))
            .my_0p5()
            .bg(bg_color.unwrap_or_else(|| hsla(0.58, 0.14, 0.82, 1.0)))
            .into_element(),
        "Progress" | "LoadingProgress" => {
            let pct = extract_progress_percent(&node.label)
                .unwrap_or(if kind == "LoadingProgress" { 38.0 } else { 55.0 });
            let bar_fg = bg_color.unwrap_or_else(|| hsla(0.61, 0.92, 0.50, 1.0));
            view()
                .w_full()
                .min_w(px(0.0))
                .flex_col()
                .gap_0p5()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(node.kind.clone())
                                .text_size(px(9.5))
                                .line_height(LineHeight::Normal)
                                .text_color(hsla(0.58, 0.16, 0.45, 1.0)),
                        )
                        .child(
                            text(format!("{pct:.0}%"))
                                .text_size(px(9.5))
                                .line_height(LineHeight::Normal)
                                .text_color(hsla(0.58, 0.16, 0.45, 1.0)),
                        ),
                )
                .child(
                    view()
                        .w_full()
                        .h(px(6.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(hsla(0.58, 0.14, 0.86, 1.0))
                        .child(
                            view()
                                .h_full()
                                .w(relative((pct / 100.0).clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(bar_fg),
                        ),
                )
                .into_element()
        }
        "Slider" => {
            let pct = extract_progress_percent(&node.label).unwrap_or(45.0);
            let active_color = bg_color.unwrap_or_else(|| hsla(0.61, 0.92, 0.50, 1.0));
            view()
                .w_full()
                .min_w(px(0.0))
                .py_1()
                .flex_row()
                .items_center()
                .child(
                    view()
                        .relative()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(hsla(0.58, 0.14, 0.84, 1.0))
                        .child(
                            view()
                                .h_full()
                                .w(relative((pct / 100.0).clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(active_color),
                        ),
                )
                .into_element()
        }
        "Toggle" | "Checkbox" | "Radio" => {
            let is_on = extract_bool_prop(&node.label, "isOn")
                .or_else(|| extract_bool_prop(&node.label, "select"))
                .unwrap_or(true);
            let is_switch = kind == "Toggle" && !node.label.contains("Checkbox");
            let active_bg = if is_on {
                bg_color.unwrap_or_else(|| hsla(0.61, 0.92, 0.50, 1.0))
            } else {
                hsla(0.58, 0.10, 0.78, 1.0)
            };
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(if is_switch {
                    view()
                        .w(px(28.0))
                        .h(px(16.0))
                        .p(px(2.0))
                        .rounded_full()
                        .bg(active_bg)
                        .flex_row()
                        .items_center()
                        .when(is_on, |v| v.justify_end())
                        .when(!is_on, |v| v.justify_start())
                        .child(view().w(px(12.0)).h(px(12.0)).rounded_full().bg(white()))
                        .into_element()
                } else {
                    view()
                        .w(px(15.0))
                        .h(px(15.0))
                        .rounded(px(if kind == "Radio" { 99.0 } else { 4.0 }))
                        .bg(active_bg)
                        .items_center()
                        .justify_center()
                        .when(is_on, |v| {
                            v.child(lucide_icon(icons::CHECK, 10.0, white))
                        })
                        .into_element()
                })
                .child(
                    text(node.kind.clone())
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .text_color(hsla(0.58, 0.20, 0.34, 1.0)),
                )
                .into_element()
        }
        "Image" | "SymbolGlyph" => {
            let src_label = if node.label.trim().is_empty() {
                node.kind.clone()
            } else {
                node.label
            };
            view()
                .px_2()
                .py_1p5()
                .rounded(px(border_radius.unwrap_or(8.0).clamp(2.0, 18.0)))
                .bg(bg_color.unwrap_or_else(|| hsla(0.60, 0.24, 0.92, 1.0)))
                .border_1()
                .border_color(hsla(0.60, 0.24, 0.80, 1.0))
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(lucide_icon(icons::SPARKLES, 12.0, || {
                    hsla(0.61, 0.72, 0.45, 1.0)
                }))
                .child(
                    text(src_label)
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .text_color(hsla(0.58, 0.24, 0.28, 1.0)),
                )
                .into_element()
        }
        "Blank" => view().h(px(6.0)).flex_1().into_element(),
        "Column" | "Row" | "Stack" | "Flex" | "List" | "ListItem" | "Scroll" | "Grid"
        | "GridItem" | "Tabs" | "TabContent" | "Navigation" | "NavDestination" | "Refresh"
        | "RelativeContainer" | "WaterFlow" | "FlowItem" | "Swiper" | "Badge" => {
            let is_horizontal = matches!(kind, "Row" | "Flex");
            let pad = padding.map(|p| (p * 0.45).clamp(4.0, 10.0)).unwrap_or(6.0);
            let container_bg = bg_color.unwrap_or_else(|| match kind {
                "Stack" => hsla(0.72, 0.20, 0.95, 0.85),
                "List" | "Scroll" | "Grid" => hsla(0.58, 0.16, 0.95, 0.85),
                "ListItem" | "GridItem" => white(),
                _ => hsla(0.60, 0.12, 0.96, 0.55),
            });
            let tag_text = if !node.label.is_empty() && node.label.len() <= 22 {
                format!("{} {}", node.kind, node.label)
            } else {
                node.kind.clone()
            };

            let body = if children.is_empty() {
                view()
                    .w_full()
                    .min_h(px(14.0))
                    .items_center()
                    .justify_center()
                    .child(
                        text(node.kind.clone())
                            .text_size(px(9.5))
                            .line_height(LineHeight::Normal)
                            .text_color(hsla(0.58, 0.16, 0.55, 1.0)),
                    )
                    .into_element()
            } else {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .when(is_horizontal, |v| {
                        v.flex_row().flex_wrap().items_center().gap_1p5()
                    })
                    .when(!is_horizontal, |v| v.flex_col().gap_1p5())
                    .children(
                        children
                            .into_iter()
                            .map(|c| render_preview_tree_node(c, is_horizontal, depth + 1)),
                    )
                    .into_element()
            };

            view()
                .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                .p(px(pad))
                .rounded(px(border_radius.unwrap_or(6.0).clamp(2.0, 18.0)))
                .bg(container_bg)
                .border_1()
                .border_dashed()
                .border_color(hsla(0.60, 0.28, 0.76, 0.9))
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            text(tag_text)
                                .truncate()
                                .text_size(px(9.5))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(0.60, 0.34, 0.42, 1.0)),
                        ),
                )
                .child(body)
                .into_element()
        }
        _ => {
            let summary = if node.label.is_empty() {
                node.kind.clone()
            } else {
                format!("{} ({})", node.kind, node.label)
            };
            view()
                .when(!in_row || full_width, |v| v.w_full().min_w(px(0.0)))
                .px_2()
                .py_1()
                .rounded(px(border_radius.unwrap_or(6.0).clamp(2.0, 16.0)))
                .bg(bg_color.unwrap_or_else(|| hsla(0.60, 0.14, 0.93, 1.0)))
                .border_1()
                .border_color(hsla(0.60, 0.20, 0.80, 1.0))
                .flex_col()
                .gap_1()
                .child(
                    text(summary)
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(font_color.unwrap_or_else(|| hsla(0.58, 0.28, 0.24, 1.0))),
                )
                .when(!children.is_empty(), |v| {
                    v.children(
                        children
                            .into_iter()
                            .map(|c| render_preview_tree_node(c, false, depth + 1)),
                    )
                })
                .into_element()
        }
    }
}

fn prop_val<'a>(props: &'a [(String, String)], name: &str) -> Option<&'a str> {
    props
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn prop_f32(props: &[(String, String)], name: &str) -> Option<f32> {
    let raw = prop_val(props, name)?.trim().trim_matches(['\'', '"']);
    let num_end = raw
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(raw.len());
    raw[..num_end].parse::<f32>().ok()
}

fn prop_is_full(props: &[(String, String)], name: &str) -> bool {
    prop_val(props, name)
        .map(str::trim)
        .is_some_and(|v| v == "100%")
}

fn prop_font_weight(props: &[(String, String)]) -> Option<FontWeight> {
    let raw = prop_val(props, "fontWeight")?.to_ascii_lowercase();
    if raw.contains("bold") || raw.contains("700") || raw.contains("800") || raw.contains("900") {
        Some(FontWeight::BOLD)
    } else if raw.contains("medium") || raw.contains("500") || raw.contains("600") {
        Some(FontWeight::MEDIUM)
    } else if raw.contains("light") || raw.contains("300") {
        Some(FontWeight::LIGHT)
    } else {
        None
    }
}

fn prop_color(props: &[(String, String)], names: &[&str]) -> Option<Hsla> {
    for name in names {
        if let Some(raw) = prop_val(props, name) {
            if let Some(c) = parse_arkui_color(raw) {
                return Some(c);
            }
        }
    }
    None
}

fn parse_arkui_color(raw: &str) -> Option<Hsla> {
    let trimmed = raw.trim().trim_matches(['\'', '"']);
    if trimmed.is_empty() {
        return None;
    }
    match trimmed {
        "Color.White" => return Some(white()),
        "Color.Black" => return Some(black()),
        "Color.Red" => return Some(hsla(0.0, 0.84, 0.52, 1.0)),
        "Color.Blue" => return Some(hsla(0.61, 0.90, 0.52, 1.0)),
        "Color.Green" => return Some(hsla(0.38, 0.72, 0.42, 1.0)),
        "Color.Gray" | "Color.Grey" => return Some(hsla(0.0, 0.0, 0.50, 1.0)),
        "Color.Orange" => return Some(hsla(0.08, 0.90, 0.52, 1.0)),
        "Color.Yellow" => return Some(hsla(0.15, 0.92, 0.52, 1.0)),
        "Color.Pink" => return Some(hsla(0.92, 0.80, 0.65, 1.0)),
        "Color.Transparent" => return Some(transparent_black()),
        _ => {}
    }
    // ArkUI `#AARRGGBB` 8-digit hex
    if let Some(hex) = trimmed.strip_prefix('#') {
        if hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let (Ok(a), Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
                u8::from_str_radix(&hex[6..8], 16),
            ) {
                return Some(
                    Rgba {
                        r: r as f32 / 255.0,
                        g: g as f32 / 255.0,
                        b: b as f32 / 255.0,
                        a: a as f32 / 255.0,
                    }
                    .to_hsla(),
                );
            }
        }
    }
    trimmed.parse::<Hsla>().ok()
}

fn extract_object_prop(label: &str, key: &str) -> Option<String> {
    let idx = label.find(key)?;
    let after = &label[idx + key.len()..];
    let after_colon = after.trim_start().strip_prefix(':')?.trim_start();
    if let Some(q) = after_colon.chars().next().filter(|c| *c == '\'' || *c == '"') {
        let rest = &after_colon[q.len_utf8()..];
        let end = rest.find(q)?;
        return Some(rest[..end].to_owned());
    }
    let end = after_colon
        .find(|c: char| c == ',' || c == '}')
        .unwrap_or(after_colon.len());
    let val = after_colon[..end].trim();
    (!val.is_empty()).then(|| val.to_owned())
}

fn extract_bool_prop(label: &str, key: &str) -> Option<bool> {
    match extract_object_prop(label, key)?.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn extract_progress_percent(label: &str) -> Option<f32> {
    let val = extract_object_prop(label, "value")?.parse::<f32>().ok()?;
    let total = extract_object_prop(label, "total")
        .and_then(|t| t.parse::<f32>().ok())
        .unwrap_or(100.0);
    if total <= 0.0 {
        Some(val.clamp(0.0, 100.0))
    } else {
        Some(((val / total) * 100.0).clamp(0.0, 100.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_nested_preview_tree_from_flat_depth_nodes() {
        let flat = vec![
            PreviewNode {
                kind: "Column".to_owned(),
                label: "{ space: 12 }".to_owned(),
                depth: 0,
                props: vec![("width".to_owned(), "100%".to_owned())],
            },
            PreviewNode {
                kind: "Text".to_owned(),
                label: "Title".to_owned(),
                depth: 1,
                props: vec![("fontSize".to_owned(), "24".to_owned())],
            },
            PreviewNode {
                kind: "Row".to_owned(),
                label: String::new(),
                depth: 1,
                props: Vec::new(),
            },
            PreviewNode {
                kind: "Button".to_owned(),
                label: "Save".to_owned(),
                depth: 2,
                props: Vec::new(),
            },
            PreviewNode {
                kind: "Divider".to_owned(),
                label: String::new(),
                depth: 1,
                props: Vec::new(),
            },
        ];

        let tree = build_preview_tree(&flat);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].node.kind, "Column");
        assert_eq!(tree[0].children.len(), 3);
        assert_eq!(tree[0].children[0].node.kind, "Text");
        assert_eq!(tree[0].children[1].node.kind, "Row");
        assert_eq!(tree[0].children[1].children.len(), 1);
        assert_eq!(tree[0].children[1].children[0].node.kind, "Button");
        assert_eq!(tree[0].children[2].node.kind, "Divider");
    }

    #[test]
    fn parses_arkui_colors_and_object_properties() {
        assert!(parse_arkui_color("#0A59F7").is_some());
        assert!(parse_arkui_color("#80182431").is_some());
        assert!(parse_arkui_color("Color.Blue").is_some());
        assert_eq!(
            extract_object_prop("{ placeholder: 'Enter name' }", "placeholder").as_deref(),
            Some("Enter name")
        );
        assert_eq!(
            extract_progress_percent("{ value: 30, total: 60 }"),
            Some(50.0)
        );
        assert_eq!(
            extract_bool_prop("{ type: ToggleType.Switch, isOn: false }", "isOn"),
            Some(false)
        );
    }
}
