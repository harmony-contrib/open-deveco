use crate::{Response, json};
use serde::Serialize;

/// A structured tool panel. The host owns its rendering and window lifecycle.
///
/// ```
/// use open_deveco_plugin_sdk::{Panel, Response};
/// let result: Response = Panel::new("Report", "Current selection")
///     .row("Characters", "52")
///     .row("Lines", "2")
///     .into();
/// assert_eq!(result.data["panel"]["rows"][0]["value"], "52");
/// ```
#[derive(Debug, Serialize)]
pub struct Panel {
    title: String,
    text: String,
    rows: Vec<Row>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fields: Vec<Field>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    actions: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Row {
    label: String,
    value: String,
}

#[derive(Debug, Serialize)]
struct Field {
    id: String,
    label: String,
    kind: &'static str,
    value: crate::Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    options: Vec<String>,
}

impl Panel {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            rows: Vec::new(),
            fields: Vec::new(),
            actions: Vec::new(),
        }
    }

    /// Add an editable text field.
    pub fn input(mut self, id: &str, label: &str, value: &str) -> Self {
        self.fields.push(Field {
            id: id.into(),
            label: label.into(),
            kind: "text",
            value: value.into(),
            options: Vec::new(),
        });
        self
    }

    /// Add a boolean toggle.
    pub fn checkbox(mut self, id: &str, label: &str, value: bool) -> Self {
        self.fields.push(Field {
            id: id.into(),
            label: label.into(),
            kind: "boolean",
            value: value.into(),
            options: Vec::new(),
        });
        self
    }

    /// Add a choice from a list. `value` must be in `options`.
    pub fn select(mut self, id: &str, label: &str, value: &str, options: &[&str]) -> Self {
        self.fields.push(Field {
            id: id.into(),
            label: label.into(),
            kind: "enum",
            value: value.into(),
            options: options.iter().map(|s| (*s).to_string()).collect(),
        });
        self
    }

    /// Attach this plugin's own command. Values arrive in
    /// `request.data["panel"]["values"]` when the action runs.
    pub fn action(mut self, command: impl Into<String>) -> Self {
        self.actions.push(command.into());
        self
    }

    /// Return the updated editor view and a proposed full document replacement.
    /// Only accepted on an authorized, writable submit of this same editor.
    pub fn replace_document(self, text: impl Into<String>) -> Response {
        let mut response: Response = self.into();
        response.data["editor"] = json!({"text": text.into()});
        response
    }

    pub fn row(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.rows.push(Row {
            label: label.into(),
            value: value.into(),
        });
        self
    }
}

impl From<Panel> for Response {
    fn from(panel: Panel) -> Self {
        Self {
            data: json!({"panel": panel}),
            ..Self::default()
        }
    }
}

use open_deveco_core::plugin::ui::{
    EditorBannerOutput, PanelV2, RichAnnotation, StatusBarWidgetOutput, ToolWindowUpdate, UiPatch,
};

impl Panel {
    /// Wrap a declarative v2 [`PanelV2`] tree into a plugin [`Response`].
    pub fn v2(panel: PanelV2) -> Response {
        Response {
            data: json!({ "panel_v2": panel }),
            ..Response::default()
        }
    }

    /// Return an incremental [`UiPatch`] targeting stable node IDs.
    pub fn patch(patch: UiPatch) -> Response {
        Response {
            data: json!({ "panel_patch": patch }),
            ..Response::default()
        }
    }

    /// Return a live badge, title, or panel update targeting an open dockable tool window.
    pub fn tool_window(update: ToolWindowUpdate) -> Response {
        Response {
            data: json!({ "tool_window": update }),
            ..Response::default()
        }
    }

    /// Return a status bar widget payload from a command or provider response.
    pub fn status_bar_widget(output: StatusBarWidgetOutput) -> Response {
        Response {
            data: json!({ "status_bar_widget": output }),
            ..Response::default()
        }
    }

    /// Return editor top banners from a `ui.editorBanner` response.
    pub fn editor_banners(output: EditorBannerOutput) -> Response {
        Response {
            data: json!(output),
            ..Response::default()
        }
    }

    /// Return rich editor annotations from a `ui.editorAnnotations` response.
    pub fn rich_annotations(annotations: Vec<RichAnnotation>) -> Response {
        Response {
            data: json!({ "annotations": annotations }),
            ..Response::default()
        }
    }
}
