//! NSH's desktop AppView owns the scale of its entire surface, including
//! project, dialog and tool windows. The native component only carries updates.
use nsh_platform_gpui::{
    AppOptions, AppView, NativeComponent,
    gpui::{App, Window},
};
use open_deveco_ui::InterfaceScale;
use std::rc::Rc;

pub(super) fn options(mut options: AppOptions) -> AppOptions {
    let scale = InterfaceScale::default();
    options.context = options.context.with(scale.clone());
    options.components.register(
        InterfaceScale::COMPONENT,
        Rc::new(move |_| Box::new(Zoom(scale.clone()))),
    );
    options
}

struct Zoom(InterfaceScale);
impl NativeComponent for Zoom {
    fn takes_pointer(&self) -> bool {
        false
    }

    fn set_prop(
        &mut self,
        name: &str,
        value: Option<&serde_json::Value>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(percent) = value.and_then(serde_json::Value::as_u64) else {
            return;
        };
        if name != "percent" {
            return;
        }
        #[cfg(feature = "perf-trace")]
        crate::perf_trace::install_from_app(window, cx);
        #[cfg(not(feature = "perf-trace"))]
        let _ = window;
        self.0.load_fonts(|| cx.text_system().all_font_names());
        // Prop delivery already borrows a GPUI window. Update the root
        // after that borrow ends, including when a child requested zoom.
        cx.defer(move |cx| {
            for window in cx.windows().iter().filter_map(|w| w.downcast::<AppView>()) {
                if let Err(error) = window.update(cx, |view, _, cx| {
                    view.set_ui_scale(percent as f32 / 100., cx)
                }) {
                    log::warn!("Could not update the IDE zoom: {error}");
                }
            }
        });
    }
}
