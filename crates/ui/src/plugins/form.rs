//! Host-owned, typed inputs shared by persistent plugin settings and transient tool panels.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::plugin::{PluginInfo, Setting};
use serde_json::Value;

use crate::{
    controls::{scope_chip, text_field},
    i18n::tr,
};

use super::manager::{heading, note};

pub(super) type Values = BTreeMap<String, Value>;
const MAX_BYTES: usize = 4096;

#[derive(Clone)]
enum InputKind {
    Text,
    Integer { min: Option<i64>, max: Option<i64> },
    Boolean,
    Choice(Vec<String>),
}

impl InputKind {
    fn parse(&self, raw: &str) -> Result<Value, String> {
        if raw.len() > MAX_BYTES {
            return Err(nsh_core::t!("plugins.too_long"));
        }
        match self {
            Self::Text => Ok(raw.into()),
            Self::Boolean => Ok((raw == "true").into()),
            Self::Choice(choices) if choices.iter().any(|v| v == raw) => Ok(raw.into()),
            Self::Choice(_) => Err(nsh_core::t!("plugins.select_value")),
            Self::Integer { min, max } => {
                let n = raw
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| nsh_core::t!("plugins.integer"))?;
                if let Some(min) = min
                    && n < *min
                {
                    return Err(format!("{} {min}", nsh_core::t!("plugins.minimum")));
                }
                if let Some(max) = max
                    && n > *max
                {
                    return Err(format!("{} {max}", nsh_core::t!("plugins.maximum")));
                }
                Ok(n.into())
            }
        }
    }
}

struct Field {
    key: String,
    title: String,
    description: String,
    kind: InputKind,
    value: Signal<String>,
}

impl Field {
    fn render(&self, namespace: &str, busy: fn() -> bool) -> AnyElement {
        let value = self.value;
        let mut field = view()
            .w_full()
            .min_w(px(0.0))
            .flex_col()
            .gap_1p5()
            .child(heading(SharedString::from(self.title.clone())));
        if !self.description.is_empty() {
            field = field.child(note(SharedString::from(self.description.clone())));
        }
        match &self.kind {
            InputKind::Boolean => {
                field = field.child(
                    view()
                        .flex_row()
                        .gap_1p5()
                        .child(
                            scope_chip(
                                tr("plugins.value_on"),
                                move || value.get() == "true",
                                move || value.set("true".to_owned()),
                            )
                            .disabled(busy),
                        )
                        .child(
                            scope_chip(
                                tr("plugins.value_off"),
                                move || value.get() == "false",
                                move || value.set("false".to_owned()),
                            )
                            .disabled(busy),
                        ),
                );
            }
            InputKind::Choice(options) => {
                let mut choices = view().flex_row().flex_wrap().gap_1p5();
                for option in options {
                    let choice = option.clone();
                    let selected = choice.clone();
                    choices = choices.child(
                        scope_chip(
                            SharedString::from(choice.clone()),
                            move || value.with(|s| s == &selected),
                            move || value.set(choice.clone()),
                        )
                        .disabled(busy),
                    );
                }
                field = field.child(choices);
            }
            _ => {
                field = field.child(
                    text_field()
                        .w_full()
                        .test_id(&format!("plugin-field-{namespace}-{}", self.key))
                        .label(SharedString::from(self.title.clone()))
                        .disabled(busy)
                        .max_length(MAX_BYTES as u32)
                        .value(move || value.get())
                        .on_change(move |input: &str| {
                            if !busy() {
                                value.set(input.to_owned());
                            }
                        }),
                );
            }
        }
        let kind = self.kind.clone();
        field
            .child(dynamic(move || {
                kind.parse(&value.get())
                    .err()
                    .into_iter()
                    .map(|message| {
                        text(SharedString::from(message))
                            .text_size(px(12.0))
                            .text_color(|| theme().destructive)
                            .into_element()
                    })
                    .collect::<Vec<_>>()
            }))
            .into_element()
    }
}

#[derive(Clone)]
pub(super) struct Form(Rc<Vec<Field>>);

struct Draft {
    version: String,
    schema: Vec<Setting>,
    saved: Values,
    inputs: Vec<Signal<String>>,
}

/// The settings pane owns the inputs. Search results and detail cards can
/// be rebuilt freely without losing partial (including invalid) input.
#[derive(Clone)]
pub(super) struct Drafts {
    owner: Owner,
    plugins: Rc<RefCell<BTreeMap<String, Draft>>>,
}

impl Drafts {
    pub(super) fn new() -> Self {
        Self {
            owner: Owner::current(),
            plugins: Rc::default(),
        }
    }

    pub(super) fn discard(&self, id: &str) {
        self.plugins.borrow_mut().remove(id);
    }

    pub(super) fn reconcile(&self, plugins: &[PluginInfo]) {
        self.plugins.borrow_mut().retain(|id, draft| {
            plugins.iter().any(|plugin| {
                &plugin.id == id
                    && draft.version == plugin.version
                    && draft.schema == plugin.settings
                    && draft.saved == plugin.values
            })
        });
    }

    pub(super) fn settings(&self, plugin: &PluginInfo, locale: &str) -> Form {
        let mut drafts = self.plugins.borrow_mut();
        let draft = drafts.entry(plugin.id.clone()).or_insert_with(|| Draft {
            version: plugin.version.clone(),
            schema: plugin.settings.clone(),
            saved: plugin.values.clone(),
            inputs: self.owner.run(|| {
                plugin
                    .settings
                    .iter()
                    .map(|schema| {
                        let current = plugin.values.get(&schema.key).unwrap_or(&schema.default);
                        signal(
                            current
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| current.to_string()),
                        )
                    })
                    .collect()
            }),
        });
        Form(Rc::new(
            plugin
                .settings
                .iter()
                .zip(&draft.inputs)
                .map(|(schema, &value)| {
                    let kind = match &schema.default {
                        Value::Bool(_) => InputKind::Boolean,
                        Value::Number(_) => InputKind::Integer {
                            min: schema.min,
                            max: schema.max,
                        },
                        _ if !schema.choices.is_empty() => {
                            InputKind::Choice(schema.choices.clone())
                        }
                        _ => InputKind::Text,
                    };
                    Field {
                        key: schema.key.clone(),
                        title: schema.localized_title(locale).to_owned(),
                        description: schema.description.clone(),
                        kind,
                        value,
                    }
                })
                .collect(),
        ))
    }
}

impl Form {
    /// Reject malformed or duplicate fields instead of submitting ambiguous data.
    pub(super) fn panel(content: &Value) -> Option<Self> {
        let Some(fields) = content.get("fields") else {
            return Some(Self(Rc::default()));
        };
        let fields = fields.as_array()?;
        if fields.len() > 16 {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut inputs = Vec::new();
        for entry in fields {
            let id = entry["id"].as_str()?;
            if id.is_empty() || id.len() > 128 || !seen.insert(id) {
                return None;
            }
            let title = entry["label"].as_str().unwrap_or(id);
            if title.len() > MAX_BYTES {
                return None;
            }
            let (kind, raw) = match entry["kind"].as_str().unwrap_or("text") {
                "text" => (
                    InputKind::Text,
                    entry["value"].as_str().unwrap_or_default().to_owned(),
                ),
                "boolean" => (
                    InputKind::Boolean,
                    entry["value"].as_bool().unwrap_or_default().to_string(),
                ),
                "enum" => {
                    let options = entry["options"].as_array()?;
                    if options.is_empty() || options.len() > 32 {
                        return None;
                    }
                    let options: Vec<_> = options
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| !s.is_empty() && s.len() <= MAX_BYTES)
                                .map(str::to_owned)
                        })
                        .collect::<Option<_>>()?;
                    let raw = entry["value"].as_str().unwrap_or(&options[0]).to_owned();
                    (InputKind::Choice(options), raw)
                }
                _ => return None,
            };
            if raw.len() > MAX_BYTES {
                return None;
            }
            inputs.push(Field {
                key: id.to_owned(),
                title: title.to_owned(),
                description: String::new(),
                kind,
                value: signal(raw),
            });
        }
        Some(Self(Rc::new(inputs)))
    }

    pub(super) fn render(&self, namespace: &str, busy: fn() -> bool) -> Vec<AnyElement> {
        self.0.iter().map(|f| f.render(namespace, busy)).collect()
    }

    pub(super) fn values(&self) -> Option<Values> {
        self.0
            .iter()
            .map(|f| Some((f.key.clone(), f.kind.parse(&f.value.get()).ok()?)))
            .collect()
    }
}
