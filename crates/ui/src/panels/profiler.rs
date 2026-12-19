//! 底部工具窗口，性能采集和故障日志共用当前设备。
mod analysis;

use super::{error_banner, faultlog};
use crate::controls::secondary_icon_button;
use crate::i18n::tr;
use crate::icons::Lucide;
use nsh_core::prelude::*;

pub fn profiler_body() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap_3()
        .child(analysis::body())
        .child(super::quality::graphics_button())
        .child(
            secondary_icon_button(
                || {
                    if faultlog::busy() {
                        Lucide::LoaderCircle
                    } else {
                        Lucide::Bug
                    }
                },
                tr("panels.profiler_faultlog"),
                faultlog::refresh,
            )
            .disabled(faultlog::busy),
        )
        .child(faultlog::section())
}

#[cfg(test)]
mod tests {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;
    use crate::i18n::LanguageOption;
    use nsh_base::theme;

    #[component]
    fn ProfilerPanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        scroll()
            .w(px(320.0))
            .h_full()
            .bg(move || theme().card)
            .child(
                view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .child(text(move || {
                        format!("active={:?}", analysis::profiler_kind())
                    }))
                    .child(profiler_body()),
            )
    }

    #[test]
    fn profiler_panel_renders_and_switches_sample_kinds_in_headless() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(360.0), Points(640.0)),
            ..EngineConfig::new(Root::of::<ProfilerPanelHarness>())
        })
        .expect("headless profiler panel should start");

        app.wait_for("采集 CPU")?;
        app.wait_for("导入文件…")?;
        app.wait_for("拉取 FaultLog")?;
        app.wait_for("active=Cpu")?;

        app.press("Heap")?;
        app.wait_for("active=Heap")?;
        app.wait_for("抓取快照")?;
        app.press("内存")?;
        app.wait_for("active=Memory")?;
        app.press("帧分析")?;
        app.wait_for("active=Frame")?;
        app.press("应用启动")?;
        app.wait_for("active=Launch")?;
        app.press("网络")?;
        app.wait_for("active=Network")?;
        app.wait_for("录制请求")?;
        app.press("原生 CPU")?;
        app.wait_for("active=NativeCpu")?;
        app.press("Trace")?;
        app.wait_for("active=Trace")?;
        app.press("CPU")?;
        app.wait_for("active=Cpu")?;
        Ok(())
    }
}
