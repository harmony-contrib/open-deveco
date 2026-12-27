//! Host-owned, typed inputs shared by persistent plugin settings and transient tool panels.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use nsh_base::theme;
use nsh_core::{file_dialog::OpenDialog, prelude::*};
use open_deveco_core::plugin::{PluginInfo, Setting, SettingFormat, SettingType};
use serde_json::Value;

use crate::{
    controls::{scope_chip, secondary_icon_button, text_field},
    i18n::tr,
    icons::Lucide,
};

use super::manager::{heading, note};

pub(super) type Values = BTreeMap<String, Value>;
const MAX_BYTES: usize = 4096;

#[derive(Clone)]
enum ListItem {
    Text,
    Integer { min: Option<f64>, max: Option<f64> },
    Float { min: Option<f64>, max: Option<f64> },
    Boolean,
}

#[derive(Clone)]
enum InputKind {
    Text,
    Password,
    Path { folder: bool },
    Integer { min: Option<f64>, max: Option<f64> },
    Float { min: Option<f64>, max: Option<f64> },
    Boolean,
    Choice(Vec<String>),
    MultiChoice(Vec<String>),
    List { item: ListItem, min: u32, max: u32 },
}

fn bound(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn range_error(min: Option<f64>, max: Option<f64>, raw: &str) -> Option<String> {
    let n = raw.trim().parse::<f64>().ok()?;
    if let Some(min) = min
        && n < min
    {
        return Some(format!(
            "{} {}",
            nsh_core::t!("plugins.minimum"),
            bound(min)
        ));
    }
    if let Some(max) = max
        && n > max
    {
        return Some(format!(
            "{} {}",
            nsh_core::t!("plugins.maximum"),
            bound(max)
        ));
    }
    None
}

impl InputKind {
    fn parse(&self, raw: &str) -> Result<Value, String> {
        if raw.len() > MAX_BYTES {
            return Err(nsh_core::t!("plugins.too_long"));
        }
        match self {
            Self::Text | Self::Password | Self::Path { .. } => Ok(raw.into()),
            Self::Boolean => match raw {
                "true" => Ok(true.into()),
                "false" => Ok(false.into()),
                _ => Err(nsh_core::t!("plugins.boolean")),
            },
            Self::Choice(choices) if choices.iter().any(|v| v == raw) => Ok(raw.into()),
            Self::Choice(_) => Err(nsh_core::t!("plugins.select_value")),
            Self::Integer { min, max } => {
                let n = raw
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| nsh_core::t!("plugins.integer"))?;
                if let Some(lo) = min
                    && (n as f64) < *lo
                {
                    return Err(format!(
                        "{} {}",
                        nsh_core::t!("plugins.minimum"),
                        bound(*lo)
                    ));
                }
                if let Some(hi) = max
                    && (n as f64) > *hi
                {
                    return Err(format!(
                        "{} {}",
                        nsh_core::t!("plugins.maximum"),
                        bound(*hi)
                    ));
                }
                Ok(n.into())
            }
            Self::Float { min, max } => {
                let n = raw
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| nsh_core::t!("plugins.number"))?;
                if let Some(lo) = min
                    && n < *lo
                {
                    return Err(format!(
                        "{} {}",
                        nsh_core::t!("plugins.minimum"),
                        bound(*lo)
                    ));
                }
                if let Some(hi) = max
                    && n > *hi
                {
                    return Err(format!(
                        "{} {}",
                        nsh_core::t!("plugins.maximum"),
                        bound(*hi)
                    ));
                }
                Ok(serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| nsh_core::t!("plugins.number"))?)
            }
            Self::MultiChoice(_) => Err("expected a selection".into()),
            Self::List { .. } => Err("expected a list".into()),
        }
    }
}

impl ListItem {
    fn parse(&self, raw: &str) -> Result<Value, String> {
        if raw.len() > MAX_BYTES {
            return Err(nsh_core::t!("plugins.too_long"));
        }
        match self {
            Self::Text => Ok(raw.into()),
            Self::Boolean => match raw {
                "true" => Ok(true.into()),
                "false" => Ok(false.into()),
                _ => Err(nsh_core::t!("plugins.boolean")),
            },
            Self::Integer { min, max } => {
                let n = raw
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| nsh_core::t!("plugins.integer"))?;
                if let Some(message) = range_error(*min, *max, raw) {
                    return Err(message);
                }
                Ok(n.into())
            }
            Self::Float { min, max } => {
                let n = raw
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| nsh_core::t!("plugins.number"))?;
                if let Some(message) = range_error(*min, *max, raw) {
                    return Err(message);
                }
                Ok(serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| nsh_core::t!("plugins.number"))?)
            }
        }
    }
}

fn setting_kind(schema: &Setting) -> InputKind {
    let kind = schema.value_type().unwrap_or(SettingType::String);
    let min = schema.min;
    let max = schema.max;
    if kind == SettingType::Array {
        let item = match schema.items.or_else(|| {
            schema
                .default
                .as_array()
                .and_then(|values| values.first())
                .map(|first| match first {
                    Value::Bool(_) => SettingType::Boolean,
                    Value::Number(n) if n.is_i64() || n.is_u64() => SettingType::Integer,
                    Value::Number(_) => SettingType::Float,
                    _ => SettingType::String,
                })
        }) {
            Some(SettingType::Boolean) => ListItem::Boolean,
            Some(SettingType::Integer) => ListItem::Integer { min, max },
            Some(SettingType::Float) => ListItem::Float { min, max },
            _ => ListItem::Text,
        };
        if !schema.choices.is_empty() {
            return InputKind::MultiChoice(schema.choices.clone());
        }
        return InputKind::List {
            item,
            min: schema.min_items.unwrap_or(0),
            max: schema.max_items.unwrap_or(64),
        };
    }
    if !schema.choices.is_empty() {
        return InputKind::Choice(schema.choices.clone());
    }
    match kind {
        SettingType::Boolean => InputKind::Boolean,
        SettingType::Integer => InputKind::Integer { min, max },
        SettingType::Float => InputKind::Float { min, max },
        SettingType::String => match schema.format {
            SettingFormat::Password => InputKind::Password,
            SettingFormat::File => InputKind::Path { folder: false },
            SettingFormat::Folder | SettingFormat::Path => InputKind::Path { folder: true },
            SettingFormat::Text => InputKind::Text,
        },
        SettingType::Array => InputKind::Text,
    }
}

fn scalar_text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

#[derive(Clone)]
enum FieldValue {
    Scalar(Signal<String>),
    Multi(Signal<Vec<String>>),
    List {
        owner: Owner,
        items: Rc<RefCell<Vec<Signal<String>>>>,
        revision: Signal<usize>,
    },
}

impl FieldValue {
    fn new(owner: Owner, kind: &InputKind, value: &Value) -> Self {
        owner.run(|| match kind {
            InputKind::MultiChoice(_) => {
                let selected = value
                    .as_array()
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                Self::Multi(signal(selected))
            }
            InputKind::List { .. } => {
                let items = value
                    .as_array()
                    .map(|values| {
                        values
                            .iter()
                            .map(|item| {
                                signal(match item {
                                    Value::String(s) => s.clone(),
                                    other => other.to_string(),
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                Self::List {
                    owner,
                    items: Rc::new(RefCell::new(items)),
                    revision: signal(0),
                }
            }
            _ => Self::Scalar(signal(scalar_text(value))),
        })
    }

    fn parse(&self, kind: &InputKind) -> Result<Value, String> {
        match (self, kind) {
            (Self::Scalar(value), _) => kind.parse(&value.get()),
            (Self::Multi(selected), InputKind::MultiChoice(options)) => {
                let chosen = selected.get();
                let mut result = Vec::new();
                for option in options {
                    if chosen.iter().any(|value| value == option) {
                        result.push(Value::String(option.clone()));
                    }
                }
                Ok(Value::Array(result))
            }
            (
                Self::List {
                    items, revision, ..
                },
                InputKind::List { item, min, max },
            ) => {
                let _ = revision.get();
                let input = items.borrow();
                if input.len() < *min as usize || input.len() > *max as usize {
                    return Err(format!(
                        "{} {}–{}",
                        nsh_core::t!("plugins.array_length"),
                        min,
                        max
                    ));
                }
                input
                    .iter()
                    .map(|value| item.parse(&value.get()))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array)
            }
            _ => Err(nsh_core::t!("plugins.invalid_value")),
        }
    }

    fn error(&self, kind: &InputKind) -> Option<String> {
        if matches!(self, Self::Scalar(_))
            && matches!(kind, InputKind::MultiChoice(_) | InputKind::List { .. })
        {
            return None;
        }
        self.parse(kind).err()
    }
}

type DirtyHook = Option<Rc<dyn Fn()>>;

fn invoke_dirty(dirty: &DirtyHook) {
    if let Some(mark) = dirty {
        mark();
    }
}

struct Field {
    key: String,
    title: String,
    description: String,
    kind: InputKind,
    value: FieldValue,
    dirty: DirtyHook,
}

impl Field {
    fn render(&self, namespace: &str, busy: fn() -> bool) -> AnyElement {
        let mut field = view()
            .w_full()
            .min_w(px(0.0))
            .flex_col()
            .gap_1p5()
            .child(heading(SharedString::from(self.title.clone())));
        if !self.description.is_empty() {
            field = field.child(note(SharedString::from(self.description.clone())));
        }
        let input_id = format!("plugin-field-{namespace}-{}", self.key);
        let mark = self.dirty.clone();
        match (&self.kind, &self.value) {
            (InputKind::Boolean, FieldValue::Scalar(value)) => {
                let value = *value;
                let mark_on = mark.clone();
                let mark_off = mark.clone();
                field = field.child(
                    view()
                        .flex_row()
                        .gap_1p5()
                        .child(
                            scope_chip(
                                tr("plugins.value_on"),
                                move || value.get() == "true",
                                move || {
                                    value.set("true".to_owned());
                                    invoke_dirty(&mark_on);
                                },
                            )
                            .disabled(busy),
                        )
                        .child(
                            scope_chip(
                                tr("plugins.value_off"),
                                move || value.get() == "false",
                                move || {
                                    value.set("false".to_owned());
                                    invoke_dirty(&mark_off);
                                },
                            )
                            .disabled(busy),
                        ),
                );
            }
            (InputKind::Choice(options), FieldValue::Scalar(value)) => {
                let value = *value;
                let mut choices = view().flex_row().flex_wrap().gap_1p5();
                for option in options {
                    let choice = option.clone();
                    let selected = choice.clone();
                    let mark = mark.clone();
                    choices = choices.child(
                        scope_chip(
                            SharedString::from(choice.clone()),
                            move || value.with(|s| s == &selected),
                            move || {
                                value.set(choice.clone());
                                invoke_dirty(&mark);
                            },
                        )
                        .disabled(busy),
                    );
                }
                field = field.child(choices);
            }
            (InputKind::MultiChoice(options), FieldValue::Multi(selected)) => {
                let selected = *selected;
                let mut choices = view().flex_row().flex_wrap().gap_1p5();
                for option in options {
                    let choice = option.clone();
                    let active_choice = choice.clone();
                    let mark = mark.clone();
                    choices = choices.child(
                        scope_chip(
                            SharedString::from(choice.clone()),
                            move || selected.with(|list| list.contains(&active_choice)),
                            move || {
                                selected.update(|list| {
                                    if let Some(index) =
                                        list.iter().position(|value| value == &choice)
                                    {
                                        list.remove(index);
                                    } else {
                                        list.push(choice.clone());
                                    }
                                });
                                invoke_dirty(&mark);
                            },
                        )
                        .disabled(busy),
                    );
                }
                field = field.child(choices);
            }
            (
                InputKind::List { item, max, .. },
                FieldValue::List {
                    owner,
                    items,
                    revision,
                },
            ) => {
                let items = items.clone();
                let row_items = items.clone();
                let revision = *revision;
                let owner = *owner;
                let item = item.clone();
                let max = *max;
                let title = self.title.clone();
                let row_prefix = input_id.clone();
                let add_id = format!("{input_id}-add");
                let mut rows = view().w_full().flex_col().gap_1p5();
                let mark_rows = mark.clone();
                let mark_add = mark;
                rows = rows.child(dynamic(move || {
                    let _ = revision.get();
                    let current = row_items.borrow();
                    let mut result = Vec::new();
                    for (index, value) in current.iter().enumerate() {
                        let value = *value;
                        let items_remove = row_items.clone();
                        let revision_remove = revision;
                        let mark_change = mark_rows.clone();
                        let mark_remove = mark_rows.clone();
                        result.push(
                            view()
                                .w_full()
                                .flex_row()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    text_field()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .test_id(&format!("{row_prefix}-{index}"))
                                        .label(SharedString::from(title.clone()))
                                        .disabled(busy)
                                        .max_length(MAX_BYTES as u32)
                                        .value(move || value.get())
                                        .on_change(move |input: &str| {
                                            if !busy() {
                                                value.set(input.to_owned());
                                                invoke_dirty(&mark_change);
                                            }
                                        }),
                                )
                                .child(
                                    secondary_icon_button(
                                        Lucide::Trash,
                                        tr("plugins.remove_item"),
                                        move || {
                                            items_remove.borrow_mut().remove(index);
                                            revision_remove.set(revision_remove.get() + 1);
                                            invoke_dirty(&mark_remove);
                                        },
                                    )
                                    .test_id(&format!("{row_prefix}-remove-{index}"))
                                    .disabled(busy),
                                )
                                .into_element(),
                        );
                    }
                    result
                }));
                rows = rows.child(
                    secondary_icon_button(Lucide::Plus, tr("plugins.add_item"), move || {
                        let count = items.borrow().len();
                        if count < max as usize {
                            let initial = match &item {
                                ListItem::Boolean => "false".to_owned(),
                                _ => String::new(),
                            };
                            let next = owner.run(|| signal(initial));
                            items.borrow_mut().push(next);
                            revision.set(revision.get() + 1);
                            invoke_dirty(&mark_add);
                        }
                    })
                    .test_id(&add_id)
                    .disabled(busy),
                );
                field = field.child(rows);
            }
            (InputKind::Path { folder }, FieldValue::Scalar(value)) => {
                let value = *value;
                let folder = *folder;
                let title = self.title.clone();
                let mark_change = mark.clone();
                let mark_pick = mark;
                field = field.child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            text_field()
                                .flex_1()
                                .min_w(px(0.0))
                                .test_id(&input_id)
                                .label(SharedString::from(self.title.clone()))
                                .disabled(busy)
                                .max_length(MAX_BYTES as u32)
                                .value(move || value.get())
                                .on_change(move |input: &str| {
                                    if !busy() {
                                        value.set(input.to_owned());
                                        invoke_dirty(&mark_change);
                                    }
                                }),
                        )
                        .child(
                            secondary_icon_button(
                                Lucide::FolderOpen,
                                tr("plugins.browse"),
                                move || {
                                    let title = title.clone();
                                    let mark_pick = mark_pick.clone();
                                    spawn(async move {
                                        let dialog = if folder {
                                            OpenDialog::folders()
                                        } else {
                                            OpenDialog::files()
                                        };
                                        if let Ok(Some(paths)) =
                                            pick_paths(dialog.title(title)).await
                                            && let Some(path) = paths.first()
                                            && !busy()
                                        {
                                            value.set(path.display().to_string());
                                            invoke_dirty(&mark_pick);
                                        }
                                    });
                                },
                            )
                            .disabled(busy),
                        ),
                );
            }
            (InputKind::Password, FieldValue::Scalar(value)) => {
                let value = *value;
                field = field.child(
                    text_field()
                        .w_full()
                        .test_id(&input_id)
                        .label(SharedString::from(self.title.clone()))
                        .masked(true)
                        .disabled(busy)
                        .max_length(MAX_BYTES as u32)
                        .value(move || value.get())
                        .on_change(move |input: &str| {
                            if !busy() {
                                value.set(input.to_owned());
                                invoke_dirty(&mark);
                            }
                        }),
                );
            }
            (_, FieldValue::Scalar(value)) => {
                let value = *value;
                field = field.child(
                    text_field()
                        .w_full()
                        .test_id(&input_id)
                        .label(SharedString::from(self.title.clone()))
                        .disabled(busy)
                        .max_length(MAX_BYTES as u32)
                        .value(move || value.get())
                        .on_change(move |input: &str| {
                            if !busy() {
                                value.set(input.to_owned());
                                invoke_dirty(&mark);
                            }
                        }),
                );
            }
            _ => {}
        }
        let kind = self.kind.clone();
        let state = self.value.clone();
        field
            .child(dynamic(move || {
                state
                    .error(&kind)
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
    inputs: Vec<FieldValue>,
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
            let base_id = id.split("::").next().unwrap_or(id);
            plugins.iter().any(|plugin| {
                plugin.id == base_id
                    && draft.version == plugin.version
                    && draft.schema == plugin.settings
                    && (draft.saved == plugin.values || draft.saved == plugin.global_values)
            })
        });
    }

    pub(super) fn settings(&self, plugin: &PluginInfo, locale: &str) -> Form {
        let saved = if plugin.global_values.is_empty() {
            &plugin.values
        } else {
            &plugin.global_values
        };
        self.settings_with(plugin, &plugin.id, saved, locale)
    }

    pub(super) fn settings_with(
        &self,
        plugin: &PluginInfo,
        key: &str,
        saved: &Values,
        locale: &str,
    ) -> Form {
        let mut drafts = self.plugins.borrow_mut();
        let recreate = drafts.get(key).is_none_or(|draft| {
            draft.version != plugin.version
                || draft.schema != plugin.settings
                || &draft.saved != saved
        });
        if recreate {
            drafts.remove(key);
            drafts.insert(
                key.to_owned(),
                Draft {
                    version: plugin.version.clone(),
                    schema: plugin.settings.clone(),
                    saved: saved.clone(),
                    inputs: plugin
                        .settings
                        .iter()
                        .map(|schema| {
                            let current = saved.get(&schema.key).unwrap_or(&schema.default);
                            let kind = setting_kind(schema);
                            FieldValue::new(self.owner, &kind, current)
                        })
                        .collect(),
                },
            );
        }
        let draft = drafts.get(key).expect("draft inserted above");
        Form(Rc::new(
            plugin
                .settings
                .iter()
                .zip(&draft.inputs)
                .map(|(schema, value)| Field {
                    key: schema.key.clone(),
                    title: schema.localized_title(locale).to_owned(),
                    description: schema.description.clone(),
                    kind: setting_kind(schema),
                    value: value.clone(),
                    dirty: None,
                })
                .collect(),
        ))
    }
}

impl Form {
    /// Reject malformed or duplicate fields instead of submitting ambiguous data.
    pub(super) fn panel(content: &Value, dirty: DirtyHook) -> Option<Self> {
        let Some(fields) = content.get("fields") else {
            return Some(Self(Rc::default()));
        };
        let fields = fields.as_array()?;
        if fields.len() > 16 {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut inputs = Vec::new();
        let owner = Owner::current();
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
                "password" => (
                    InputKind::Password,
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
            let value = owner.run(|| signal(raw.clone()));
            inputs.push(Field {
                key: id.to_owned(),
                title: title.to_owned(),
                description: String::new(),
                kind,
                value: FieldValue::Scalar(value),
                dirty: dirty.clone(),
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
            .map(|f| Some((f.key.clone(), f.value.parse(&f.kind).ok()?)))
            .collect()
    }
}
