//! Full-value viewer for debugger values that may be truncated in tree rows.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{primary_button, scope_chip, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::{LineHeight, desktop::WindowKind, prelude::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Text,
    Json,
    Hex,
}

fn initial_mode(value: &str) -> Mode {
    match serde_json::from_str::<serde_json::Value>(value.trim()) {
        Ok(serde_json::Value::Object(_) | serde_json::Value::Array(_)) => Mode::Json,
        _ => Mode::Text,
    }
}

fn json_block(value: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(value.trim()).ok()?;
    let pretty = serde_json::to_string_pretty(&parsed).ok()?;
    Some(format!("````json\n{pretty}\n````"))
}

pub(crate) fn is_open() -> bool {
    store::value_viewer().is_some()
}

fn close() {
    store::close_value_viewer();
}

fn raw_text(value: String, test_id: &'static str) -> AnyElement {
    view()
        .w_full()
        .test_id(test_id)
        .selectable(true)
        .child(
            text(value)
                .w_full()
                .font_family("monospace")
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        )
        .into_element()
}

fn content() -> AnyElement {
    let value = store::value_viewer().map(|v| v.value).unwrap_or_default();
    let mode = signal(initial_mode(&value));
    let last = stored(value);
    effect(move || {
        if let Some(current) = store::value_viewer().map(|v| v.value)
            && last.replace(current.clone()) != current
        {
            mode.set(initial_mode(&current));
        }
    });
    view()
        .size_full()
        .test_id("debugger.value_viewer")
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Eye,
            tr("debugger.value_viewer"),
            Some(Box::new(|| {
                store::value_viewer()
                    .map(|v| SharedString::from(v.name))
                    .unwrap_or_default()
            })),
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .child(
                    text(move || {
                        store::value_viewer()
                            .map(|v| {
                                let ty =
                                    v.var_type.map(|ty| format!(" : {ty}")).unwrap_or_default();
                                format!("{}{ty}", v.name)
                            })
                            .unwrap_or_default()
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(
                    scope_chip(
                        tr("debugger.view_mode_text"),
                        move || mode.get() == Mode::Text,
                        move || mode.set(Mode::Text),
                    )
                    .test_id("debugger.value_mode_text"),
                )
                .child(
                    scope_chip(
                        tr("debugger.view_mode_json"),
                        move || mode.get() == Mode::Json,
                        move || mode.set(Mode::Json),
                    )
                    .test_id("debugger.value_mode_json"),
                )
                .child(
                    scope_chip(
                        tr("debugger.view_mode_hex"),
                        move || mode.get() == Mode::Hex,
                        move || mode.set(Mode::Hex),
                    )
                    .test_id("debugger.value_mode_hex"),
                )
                .child(
                    secondary_button(tr("context.copy"), move || {
                        if let Some(viewer) = store::value_viewer() {
                            crate::store::copy_text_to_clipboard("Value", viewer.value);
                        }
                    })
                    .test_id("debugger.value_copy"),
                )
                .child(primary_button(tr("modals.close"), close).test_id("debugger.value_close")),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(view().w_full().p_3().child(dynamic(move || {
                    let Some(viewer) = store::value_viewer() else {
                        return view().into_element();
                    };
                    match mode.get() {
                        Mode::Text => raw_text(viewer.value, "debugger.value_text"),
                        Mode::Json => {
                            if let Some(block) = json_block(&viewer.value) {
                                view()
                                    .w_full()
                                    .test_id("debugger.value_json")
                                    .selectable(true)
                                    .child(
                                        nsh_base::text_view()
                                            .markdown(move || Some(block.clone().into()))
                                            .selectable(true),
                                    )
                                    .into_element()
                            } else {
                                raw_text(viewer.value, "debugger.value_text")
                            }
                        }
                        Mode::Hex => view()
                            .w_full()
                            .test_id("debugger.value_hex")
                            .selectable(true)
                            .child(
                                text(store::hex_dump(viewer.value.as_bytes()))
                                    .w_full()
                                    .font_family("monospace")
                                    .text_size(px(12.))
                                    .line_height(LineHeight::Normal)
                                    .text_color(|| theme().foreground),
                            )
                            .into_element(),
                    }
                }))),
        )
        .into_element()
}

pub(crate) fn dialog() -> impl IntoElement {
    tool_window(
        "debug-value-viewer",
        WindowKind::Dialog,
        (720., 520.),
        tr_string("debugger.value_viewer"),
        is_open,
        |show| {
            if !show {
                close();
            }
        },
        || {
            crate::modals::dismiss_on_escape(close);
            content()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_mode_formats_objects_and_hex_mode_renders_text_bytes() {
        assert!(
            json_block(r#"{"alpha":1}"#)
                .unwrap()
                .contains("\"alpha\": 1")
        );
        assert!(json_block("not json").is_none());
        assert!(store::hex_dump(b"Hi").starts_with("00000000  48 69"));
        assert_eq!(initial_mode("0x1000"), Mode::Text);
        assert_eq!(initial_mode("[1,2]"), Mode::Json);
    }
}
