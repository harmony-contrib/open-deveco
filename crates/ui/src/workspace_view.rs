//! 基于 GPUI 的 Open-DevEco 主工作区视图实现。

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use open_deveco_core::{AppServices, LanguageId};

use crate::state::{BottomTab, RightPanelTab, WorkspaceViewState};
use crate::theme::IdeTheme;

/// Open-DevEco 桌面 IDE 主视图（由 `gpui::Entity<IdeWorkspaceView>` 持有）。
pub struct IdeWorkspaceView {
    state: WorkspaceViewState,
}

impl IdeWorkspaceView {
    pub fn new(services: AppServices) -> Self {
        Self {
            state: WorkspaceViewState::new(services),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(42.0))
            .w_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(IdeTheme::BG_PANEL))
            .border_b_1()
            .border_color(rgb(IdeTheme::BORDER))
            .child(self.render_toolbar_left(cx))
            .child(self.render_toolbar_actions(cx))
            .into_any_element()
    }

    fn render_toolbar_left(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(IdeTheme::ACCENT_BLUE))
                    .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                    .text_size(px(12.0))
                    .child("Open-DevEco"),
            )
            .child(
                div()
                    .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                    .text_size(px(13.0))
                    .child(self.state.project.name.clone()),
            )
            .child(self.render_toggle_chip(
                "Explorer",
                self.state.show_left_sidebar,
                cx.listener(|this, _, _, cx| {
                    this.state.show_left_sidebar = !this.state.show_left_sidebar;
                    cx.notify();
                }),
            ))
            .child(self.render_toggle_chip(
                "Right Panel",
                self.state.show_right_panel,
                cx.listener(|this, _, _, cx| {
                    this.state.show_right_panel = !this.state.show_right_panel;
                    cx.notify();
                }),
            ))
            .child(self.render_toggle_chip(
                "Bottom Dock",
                self.state.show_bottom_panel,
                cx.listener(|this, _, _, cx| {
                    this.state.show_bottom_panel = !this.state.show_bottom_panel;
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    fn render_toolbar_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(IdeTheme::BG_ELEVATED))
                    .border_1()
                    .border_color(rgb(IdeTheme::BORDER))
                    .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                    .text_size(px(12.0))
                    .child(format!("Target: {:?}", self.state.selected_target)),
            )
            .child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(IdeTheme::BG_ELEVATED))
                    .border_1()
                    .border_color(rgb(IdeTheme::BORDER))
                    .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                    .text_size(px(12.0))
                    .child(self.state.device_summary.clone()),
            )
            .child(self.render_action_button(
                "Sync",
                IdeTheme::BG_ACTIVE,
                cx.listener(|this, _, _, cx| {
                    this.state.trigger_sync();
                    cx.notify();
                }),
            ))
            .child(self.render_action_button(
                "Lint",
                IdeTheme::BG_ACTIVE,
                cx.listener(|this, _, _, cx| {
                    this.state.trigger_lint();
                    cx.notify();
                }),
            ))
            .child(self.render_action_button(
                "Build HAP",
                IdeTheme::ACCENT_BLUE,
                cx.listener(|this, _, _, cx| {
                    this.state.trigger_build();
                    cx.notify();
                }),
            ))
            .child(self.render_action_button(
                "Debug",
                IdeTheme::ACCENT_GREEN,
                cx.listener(|this, _, _, cx| {
                    this.state.trigger_debug();
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap(px(2.0)).p(px(8.0));
        for (idx, file) in self.state.files.iter().enumerate() {
            let active = idx == self.state.active_file_index;
            let indent = px((file.depth * 12) as f32 + 8.0);
            let bg = if active {
                IdeTheme::BG_ACTIVE
            } else {
                IdeTheme::BG_PANEL
            };
            let text_color = if active {
                IdeTheme::TEXT_PRIMARY
            } else {
                IdeTheme::TEXT_SECONDARY
            };
            let badge = match file.language {
                LanguageId::ArkTs => "ETS",
                LanguageId::Json5 => "J5",
                LanguageId::TypeScript => "TS",
                LanguageId::Cpp => "C++",
                LanguageId::Cangjie => "CJ",
            };

            list = list.child(
                div()
                    .id(("explorer-item", idx))
                    .w_full()
                    .pl(indent)
                    .pr(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .bg(rgb(bg))
                    .hover(|s| s.bg(rgb(IdeTheme::BG_HOVER)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.0))
                    .text_color(rgb(text_color))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_file(idx);
                        cx.notify();
                    }))
                    .child(file.display_name.clone())
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(IdeTheme::TEXT_MUTED))
                            .child(badge),
                    ),
            );
        }

        div()
            .w(px(250.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(IdeTheme::BG_PANEL))
            .border_r_1()
            .border_color(rgb(IdeTheme::BORDER))
            .child(
                div()
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(rgb(IdeTheme::BORDER))
                    .text_size(px(11.0))
                    .text_color(rgb(IdeTheme::TEXT_MUTED))
                    .child("PROJECT EXPLORER"),
            )
            .child(list)
            .into_any_element()
    }

    fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs = div()
            .h(px(34.0))
            .w_full()
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .bg(rgb(IdeTheme::BG_PANEL))
            .border_b_1()
            .border_color(rgb(IdeTheme::BORDER));

        for (idx, file) in self.state.files.iter().enumerate() {
            let active = idx == self.state.active_file_index;
            let bg = if active {
                IdeTheme::BG_BASE
            } else {
                IdeTheme::BG_PANEL
            };
            let color = if active {
                IdeTheme::TEXT_PRIMARY
            } else {
                IdeTheme::TEXT_MUTED
            };
            tabs = tabs.child(
                div()
                    .id(("editor-tab", idx))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded_t(px(4.0))
                    .bg(rgb(bg))
                    .hover(|s| s.bg(rgb(IdeTheme::BG_HOVER)))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(rgb(color))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_file(idx);
                        cx.notify();
                    }))
                    .child(file.display_name.clone()),
            );
        }

        let mut code_lines = div()
            .flex_1()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .bg(rgb(IdeTheme::BG_BASE));

        if let Some(file) = self.state.active_file() {
            code_lines = code_lines.child(
                div()
                    .pb(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(IdeTheme::TEXT_MUTED))
                    .child(file.path.clone()),
            );

            for (idx, line) in file.content.lines().enumerate() {
                let line_no = format!("{:>3}", idx + 1);
                let line_text = if line.is_empty() {
                    " ".to_string()
                } else {
                    line.to_string()
                };
                code_lines = code_lines.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .text_size(px(13.0))
                        .child(
                            div()
                                .w(px(28.0))
                                .text_color(rgb(IdeTheme::TEXT_MUTED))
                                .child(line_no),
                        )
                        .child(
                            div()
                                .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                                .child(line_text),
                        ),
                );
            }
        }

        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(IdeTheme::BG_BASE))
            .child(tabs)
            .child(code_lines)
            .into_any_element()
    }

    fn render_right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut tab_bar = div()
            .h(px(32.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .border_b_1()
            .border_color(rgb(IdeTheme::BORDER));

        for tab in RightPanelTab::ALL {
            let active = tab == self.state.active_right_tab;
            tab_bar = tab_bar.child(
                div()
                    .id(SharedString::from(format!("right-tab-{}", tab.label())))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(if active {
                        IdeTheme::BG_ACTIVE
                    } else {
                        IdeTheme::BG_PANEL
                    }))
                    .text_size(px(11.0))
                    .text_color(rgb(if active {
                        IdeTheme::TEXT_PRIMARY
                    } else {
                        IdeTheme::TEXT_MUTED
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.active_right_tab = tab;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let body = match self.state.active_right_tab {
            RightPanelTab::Previewer => div()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                        .child("ArkUI Previewer (Placeholder)"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                        .child(format!("State: {:?}", self.state.preview_state())),
                )
                .child(
                    div()
                        .h(px(260.0))
                        .w_full()
                        .rounded(px(12.0))
                        .border_1()
                        .border_color(rgb(IdeTheme::BORDER))
                        .bg(rgb(IdeTheme::BG_BASE))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                                .child("Hello Open-DevEco"),
                        )
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(12.0))
                                .bg(rgb(IdeTheme::ACCENT_BLUE))
                                .text_size(px(11.0))
                                .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                                .child("Preview Canvas Stub"),
                        ),
                )
                .child(self.render_action_button(
                    "Start Preview",
                    IdeTheme::BG_ACTIVE,
                    cx.listener(|this, _, _, cx| {
                        this.state.trigger_preview();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
            RightPanelTab::Inspector => div()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                .child("ArkUI Layout Inspector (PLACEHOLDER-07)")
                .child("Pending uitest dumpLayout / Tree View integration.")
                .into_any_element(),
            RightPanelTab::Profiler => div()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(IdeTheme::TEXT_PRIMARY))
                        .child("Profiler (PLACEHOLDER-07)"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                        .child("CPU / Heap / HiTrace pipeline adapter ready."),
                )
                .child(self.render_action_button(
                    "Capture CPU",
                    IdeTheme::ACCENT_PURPLE,
                    cx.listener(|this, _, _, cx| {
                        this.state.trigger_profiler();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        };

        div()
            .w(px(300.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(IdeTheme::BG_PANEL))
            .border_l_1()
            .border_color(rgb(IdeTheme::BORDER))
            .child(tab_bar)
            .child(body)
            .into_any_element()
    }

    fn render_bottom_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs = div()
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .border_b_1()
            .border_color(rgb(IdeTheme::BORDER));

        for tab in BottomTab::ALL {
            let active = tab == self.state.active_bottom_tab;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("bottom-tab-{}", tab.label())))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(rgb(if active {
                        IdeTheme::BG_ACTIVE
                    } else {
                        IdeTheme::BG_PANEL
                    }))
                    .text_size(px(11.0))
                    .text_color(rgb(if active {
                        IdeTheme::TEXT_PRIMARY
                    } else {
                        IdeTheme::TEXT_MUTED
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.active_bottom_tab = tab;
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let content = match self.state.active_bottom_tab {
            BottomTab::BuildOutput => {
                let mut col = div().p(px(10.0)).flex().flex_col().gap(px(4.0));
                for line in self.state.output_logs.iter().rev().take(7).rev() {
                    col = col.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                            .child(line.clone()),
                    );
                }
                col.into_any_element()
            }
            BottomTab::Problems => {
                let mut col = div().p(px(10.0)).flex().flex_col().gap(px(4.0));
                if self.state.diagnostics.is_empty() {
                    col = col.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(IdeTheme::ACCENT_GREEN))
                            .child("No problems detected in active workspace."),
                    );
                } else {
                    for diag in &self.state.diagnostics {
                        col = col.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(IdeTheme::ACCENT_AMBER))
                                .child(format!(
                                    "{}:{}:{} {}",
                                    diag.file.display(),
                                    diag.line,
                                    diag.column,
                                    diag.message
                                )),
                        );
                    }
                }
                col.into_any_element()
            }
            BottomTab::HiLog => div()
                .p(px(10.0))
                .text_size(px(12.0))
                .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                .child("HiLog stream waiting for connected HarmonyOS / OpenHarmony device...")
                .into_any_element(),
            BottomTab::Terminal => div()
                .p(px(10.0))
                .text_size(px(12.0))
                .text_color(rgb(IdeTheme::TEXT_SECONDARY))
                .child("$ open-deveco terminal ready (portable-pty + alacritty_terminal target)")
                .into_any_element(),
        };

        div()
            .h(px(190.0))
            .w_full()
            .flex()
            .flex_col()
            .bg(rgb(IdeTheme::BG_PANEL))
            .border_t_1()
            .border_color(rgb(IdeTheme::BORDER))
            .child(tabs)
            .child(content)
            .into_any_element()
    }

    fn render_status_bar(&self) -> AnyElement {
        let active_lang = self
            .state
            .active_file()
            .map(|f| format!("{:?}", f.language))
            .unwrap_or_else(|| "None".into());

        div()
            .h(px(26.0))
            .w_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(IdeTheme::BG_ELEVATED))
            .border_t_1()
            .border_color(rgb(IdeTheme::BORDER))
            .text_size(px(11.0))
            .text_color(rgb(IdeTheme::TEXT_SECONDARY))
            .child(self.state.status_message.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(format!("Lang: {active_lang}"))
                    .child("UI: GPUI")
                    .child("GPL-3.0"),
            )
            .into_any_element()
    }

    fn render_action_button(
        &self,
        label: &'static str,
        bg: u32,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("btn-{label}")))
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .bg(rgb(bg))
            .hover(|s| s.opacity(0.88))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(rgb(IdeTheme::TEXT_PRIMARY))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }

    fn render_toggle_chip(
        &self,
        label: &'static str,
        active: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("toggle-{label}")))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(4.0))
            .bg(rgb(if active {
                IdeTheme::BG_ACTIVE
            } else {
                IdeTheme::BG_ELEVATED
            }))
            .border_1()
            .border_color(rgb(IdeTheme::BORDER))
            .hover(|s| s.bg(rgb(IdeTheme::BG_HOVER)))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(rgb(if active {
                IdeTheme::TEXT_PRIMARY
            } else {
                IdeTheme::TEXT_MUTED
            }))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }
}

impl Render for IdeWorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut middle_row = div().flex_1().w_full().flex().min_h(px(0.0));
        if self.state.show_left_sidebar {
            middle_row = middle_row.child(self.render_left_sidebar(cx));
        }
        middle_row = middle_row.child(self.render_editor_area(cx));
        if self.state.show_right_panel {
            middle_row = middle_row.child(self.render_right_panel(cx));
        }

        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(IdeTheme::BG_BASE))
            .text_color(rgb(IdeTheme::TEXT_PRIMARY))
            .child(self.render_toolbar(cx))
            .child(middle_row);

        if self.state.show_bottom_panel {
            root = root.child(self.render_bottom_panel(cx));
        }

        root.child(self.render_status_bar())
    }
}
