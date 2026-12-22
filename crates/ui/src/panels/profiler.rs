//! 底部工具窗口，性能采集和故障日志共用当前设备。
mod analysis;

use super::{error_banner, faultlog};
use crate::{i18n::tr, icons::Lucide, store};
use nsh_base::theme;
use nsh_core::prelude::*;

pub fn profiler_body() -> impl IntoElement {
    let profiling = signal(true);
    let help = signal(false);
    let mut tabs = view().flex_row().items_center().h_full();
    for (assistant, key) in [
        (false, "panels.profiler_session"),
        (true, "panels.profiler_assistant"),
    ] {
        tabs = tabs.child(super::tool_tab(
            key,
            move || profiling.get() && help.get() == assistant,
            move || {
                help.set(assistant);
                profiling.set(true);
            },
        ));
    }
    view()
        .test_id("profiler-dock")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::panel_title(store::BottomTab::Profiler))
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(32.))
                        .child(tabs.child(faultlog::tabs(profiling))),
                )
                .child(dynamic(|| {
                    let (icon, label) = if store::bottom_panel_maximized() {
                        (Lucide::Minimize, "terminal.restore")
                    } else {
                        (Lucide::Maximize, "terminal.maximize")
                    };
                    crate::controls::icon_button(
                        icon,
                        tr(label),
                        || false,
                        store::toggle_bottom_maximize,
                    )
                    .tooltip(crate::controls::hint_tooltip(tr(label)))
                    .into_element()
                }))
                .child(super::hide_tool()),
        )
        .child(
            when(move || profiling.get(), move || analysis::body(help)).otherwise(faultlog::panes),
        )
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;

    use super::*;
    use crate::i18n::LanguageOption;

    #[component]
    fn ProfilerPanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!("active={:?}", analysis::profiler_kind())
            }))
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .child(profiler_body()),
            )
    }

    #[test]
    fn profiler_panel_renders_and_switches_sample_kinds_in_headless() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(640.0)),
            ..EngineConfig::new(nsh_testing::windowed_root::<ProfilerPanelHarness>())
        })
        .expect("headless profiler panel should start");

        app.wait_for("id:profiler.create")?;
        app.wait_for("打开文件")?;
        assert!(!app.screen().matches("id:fault.filter")?);
        let width = |app: &Headless| -> Result<Points, String> {
            Ok(app
                .screen()
                .layout("id:profiler-session")?
                .unwrap()
                .bounds
                .size
                .width)
        };
        app.wait_for("role:adjustable")?;
        let initial = width(&app)?;
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(45.), px(0.)),
            Default::default(),
        )?;
        assert!(width(&app)? > initial);
        app.press("id:fault.records")?;
        app.wait_for("id:fault.filter")?;
        assert!(!app.screen().matches("id:profiler-report")?);
        app.press("会话")?;
        app.wait_for("id:profiler-report")?;
        assert!(!app.screen().matches("id:fault.filter")?);
        app.wait_for("active=Frame")?;

        app.press("id:profiler.realtime")?;
        app.wait_for("active=Realtime")?;
        app.press("id:profile_view.allocation")?;
        app.wait_for("active=Allocation")?;
        app.press("id:profile_view.snapshot")?;
        app.wait_for("active=Heap")?;
        app.wait_for("id:profiler.pull")?;
        app.press("id:panels.profiler_memory")?;
        app.wait_for("active=Memory")?;
        app.press("id:panels.profiler_frame")?;
        app.wait_for("active=Frame")?;
        app.press("id:panels.profiler_launch")?;
        app.wait_for("active=Launch")?;
        app.press("id:energy_view.title")?;
        app.wait_for("active=Energy")?;
        app.press("id:panels.profiler_network")?;
        app.wait_for("active=Network")?;
        app.wait_for("录制请求")?;

        app.press("id:panels.profiler_trace")?;
        app.wait_for("active=Trace")?;
        app.press("id:panels.profiler_cpu")?;
        app.wait_for("active=Cpu")?;
        app.press("id:panels.profiler_native")?;
        app.wait_for("active=NativeCpu")?;
        app.press("id:panels.profiler_cpu")?;
        app.wait_for("active=Cpu")?;
        app.set_viewport(Size::new(px(360.), px(640.)))?;
        let session = app.screen().layout("id:profiler-session")?.unwrap().bounds;
        let report = app.screen().layout("id:profiler-report")?.unwrap().bounds;
        assert!(report.origin.y > session.origin.y);
        assert_eq!(session.size.width, report.size.width);
        Ok(())
    }
}
