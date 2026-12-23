//! Visual CloudDB ObjectType / DataEntry / ArkDataUtd schema designer.
//! The table models round-trip through the same JSON string the project
//! scaffolder consumes.
use super::{col, row};
use crate::{
    controls::{button, config_menu, icon_button, lucide_icon, menu_action, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store::cloud::{edit, get},
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::cloud::Kind;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldType {
    String,
    Number,
    Boolean,
}

impl FieldType {
    pub(crate) fn parse(raw: &str) -> Self {
        match raw {
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            _ => Self::String,
        }
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Number => "number",
            Self::Boolean => "boolean",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::String => "cloud.type_string",
            Self::Number => "cloud.type_number",
            Self::Boolean => "cloud.type_boolean",
        }
    }
    const ALL: [Self; 3] = [Self::String, Self::Number, Self::Boolean];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObjectField {
    pub name: String,
    pub ty: FieldType,
    pub primary_key: bool,
    pub not_null: bool,
    pub encrypted: bool,
    pub indexed: bool,
}

impl ObjectField {
    fn new(name: &str, ty: FieldType) -> Self {
        Self {
            name: name.into(),
            ty,
            primary_key: false,
            not_null: false,
            encrypted: false,
            indexed: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ObjectIndex {
    pub name: String,
    pub fields: String,
    pub unique: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RolePermission {
    pub role: String,
    pub read: bool,
    pub write: bool,
    pub create: bool,
    pub delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObjectSchema {
    pub fields: Vec<ObjectField>,
    pub indexes: Vec<ObjectIndex>,
    pub permissions: Vec<RolePermission>,
}

impl Default for ObjectSchema {
    fn default() -> Self {
        let mut id = ObjectField::new("id", FieldType::Number);
        id.primary_key = true;
        id.not_null = true;
        id.indexed = true;
        Self {
            fields: vec![id, ObjectField::new("name", FieldType::String)],
            indexes: Vec::new(),
            permissions: vec![
                RolePermission {
                    role: "owner".into(),
                    read: true,
                    write: true,
                    create: true,
                    delete: true,
                },
                RolePermission {
                    role: "authenticated".into(),
                    read: true,
                    write: true,
                    create: false,
                    delete: false,
                },
                RolePermission {
                    role: "everyone".into(),
                    read: true,
                    write: false,
                    create: false,
                    delete: false,
                },
            ],
        }
    }
}

impl ObjectSchema {
    pub(crate) fn parse(raw: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        if let Some(items) = value.get("fields").and_then(Value::as_array) {
            let fields: Vec<ObjectField> = items
                .iter()
                .filter_map(|item| {
                    let name = item.get("name").and_then(Value::as_str)?;
                    let ty = item
                        .get("type")
                        .and_then(Value::as_str)
                        .map(FieldType::parse)
                        .unwrap_or(FieldType::String);
                    Some(ObjectField {
                        name: name.to_owned(),
                        ty,
                        primary_key: item
                            .get("primaryKey")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        not_null: item
                            .get("notNull")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        encrypted: item
                            .get("encrypted")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        indexed: item
                            .get("indexed")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect();
            if fields.is_empty() {
                return Self::default();
            }
            let indexes = value
                .get("indexes")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let name = item.get("name").and_then(Value::as_str)?.to_owned();
                            let fields = match item.get("fields") {
                                Some(Value::Array(list)) => list
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                Some(Value::String(list)) => list.clone(),
                                _ => String::new(),
                            };
                            Some(ObjectIndex {
                                name,
                                fields,
                                unique: item
                                    .get("unique")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let permissions = value
                .get("permissions")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let role = item.get("role").and_then(Value::as_str)?.to_owned();
                            let flag =
                                |key: &str| item.get(key).and_then(Value::as_bool).unwrap_or(false);
                            Some(RolePermission {
                                role,
                                read: flag("read"),
                                write: flag("write"),
                                create: flag("create"),
                                delete: flag("delete"),
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|list| !list.is_empty())
                .unwrap_or_else(|| Self::default().permissions);
            return Self {
                fields,
                indexes,
                permissions,
            };
        }
        // Legacy map definition: {"id":"number","name":"string"}.
        let Some(map) = value.as_object() else {
            return Self::default();
        };
        let mut fields: Vec<ObjectField> = map
            .iter()
            .filter_map(|(name, ty)| {
                let ty = ty.as_str()?;
                let mut field = ObjectField::new(name, FieldType::parse(ty));
                if name == "id" {
                    field.primary_key = true;
                    field.not_null = true;
                    field.indexed = true;
                }
                Some(field)
            })
            .collect();
        fields.sort_by_key(|field| field.name != "id");
        if fields.is_empty() {
            return Self::default();
        }
        Self {
            fields,
            ..Self::default()
        }
    }

    pub(crate) fn to_json(&self) -> String {
        let fields: Vec<Value> = self
            .fields
            .iter()
            .map(|field| {
                json!({
                    "name": field.name,
                    "type": field.ty.as_str(),
                    "primaryKey": field.primary_key,
                    "notNull": field.not_null,
                    "encrypted": field.encrypted,
                    "indexed": field.indexed,
                })
            })
            .collect();
        let indexes: Vec<Value> = self
            .indexes
            .iter()
            .map(|index| {
                let columns: Vec<&str> = index
                    .fields
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .collect();
                json!({
                    "name": index.name,
                    "fields": columns,
                    "unique": index.unique,
                })
            })
            .collect();
        let permissions: Vec<Value> = self
            .permissions
            .iter()
            .map(|p| {
                json!({
                    "role": p.role,
                    "read": p.read,
                    "write": p.write,
                    "create": p.create,
                    "delete": p.delete,
                })
            })
            .collect();
        serde_json::to_string_pretty(&json!({
            "fields": fields,
            "indexes": indexes,
            "permissions": permissions,
        }))
        .unwrap_or_else(|_| "{}".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CellType {
    String,
    Number,
    Boolean,
}

impl CellType {
    fn parse_value(value: &Value) -> Self {
        if value.is_number() {
            Self::Number
        } else if value.is_boolean() {
            Self::Boolean
        } else {
            Self::String
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::String => "cloud.type_string",
            Self::Number => "cloud.type_number",
            Self::Boolean => "cloud.type_boolean",
        }
    }
    fn to_value(self, raw: &str) -> Value {
        match self {
            Self::String => Value::String(raw.to_owned()),
            Self::Number => raw
                .trim()
                .parse::<i64>()
                .ok()
                .map(|value| Value::Number(value.into()))
                .or_else(|| {
                    raw.trim()
                        .parse::<u64>()
                        .ok()
                        .map(|value| Value::Number(value.into()))
                })
                .or_else(|| {
                    raw.trim()
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                })
                .unwrap_or(Value::Number(0.into())),
            Self::Boolean => Value::Bool(matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            )),
        }
    }
    fn from_value(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        }
    }
    const ALL: [Self; 3] = [Self::String, Self::Number, Self::Boolean];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DataColumn {
    pub name: String,
    pub ty: CellType,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DataRow {
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DataSchema {
    pub columns: Vec<DataColumn>,
    pub rows: Vec<DataRow>,
}

impl Default for DataSchema {
    fn default() -> Self {
        Self {
            columns: vec![
                DataColumn {
                    name: "id".into(),
                    ty: CellType::Number,
                },
                DataColumn {
                    name: "name".into(),
                    ty: CellType::String,
                },
            ],
            rows: vec![DataRow {
                values: vec!["1".into(), "Alice".into()],
            }],
        }
    }
}

impl DataSchema {
    pub(crate) fn parse(raw: &str) -> Self {
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let mut columns: Vec<DataColumn> = Vec::new();
        for item in &items {
            if let Some(map) = item.as_object() {
                for (name, value) in map {
                    if !columns.iter().any(|c| c.name == *name) {
                        columns.push(DataColumn {
                            name: name.clone(),
                            ty: CellType::parse_value(value),
                        });
                    }
                }
            }
        }
        if columns.is_empty() {
            return Self::default();
        }
        let rows = items
            .iter()
            .filter_map(Value::as_object)
            .map(|map| DataRow {
                values: columns
                    .iter()
                    .map(|c| {
                        map.get(&c.name)
                            .map(CellType::from_value)
                            .unwrap_or_default()
                    })
                    .collect(),
            })
            .collect();
        Self { columns, rows }
    }

    pub(crate) fn to_json(&self) -> String {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|row| {
                let mut map = Map::new();
                for (i, col) in self.columns.iter().enumerate() {
                    let raw = row.values.get(i).map(String::as_str).unwrap_or("");
                    map.insert(col.name.clone(), col.ty.to_value(raw));
                }
                Value::Object(map)
            })
            .collect();
        serde_json::to_string_pretty(&Value::Array(rows)).unwrap_or_else(|_| "[]".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UtdType {
    String,
    Number,
    Boolean,
    StringList,
}

impl UtdType {
    fn from_value(value: &Value) -> Self {
        match value {
            Value::Number(_) => Self::Number,
            Value::Bool(_) => Self::Boolean,
            Value::Array(_) => Self::StringList,
            _ => Self::String,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::String => "cloud.type_string",
            Self::Number => "cloud.type_number",
            Self::Boolean => "cloud.type_boolean",
            Self::StringList => "cloud.type_string_list",
        }
    }
    const ALL: [Self; 4] = [Self::String, Self::Number, Self::Boolean, Self::StringList];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UtdEntry {
    pub name: String,
    pub ty: UtdType,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UtdSchema {
    pub entries: Vec<UtdEntry>,
}

impl Default for UtdSchema {
    fn default() -> Self {
        Self {
            entries: vec![
                UtdEntry {
                    name: "description".into(),
                    ty: UtdType::String,
                    value: String::new(),
                },
                UtdEntry {
                    name: "filenameExtensions".into(),
                    ty: UtdType::StringList,
                    value: String::new(),
                },
            ],
        }
    }
}

impl UtdSchema {
    pub(crate) fn parse(raw: &str) -> Self {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let entries: Vec<UtdEntry> = map
            .into_iter()
            .map(|(name, value)| {
                let ty = UtdType::from_value(&value);
                let text = match &value {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    other => CellType::from_value(other),
                };
                UtdEntry {
                    name,
                    ty,
                    value: text,
                }
            })
            .collect();
        if entries.is_empty() {
            return Self::default();
        }
        Self { entries }
    }

    pub(crate) fn to_json(&self) -> String {
        let mut map = Map::new();
        for entry in &self.entries {
            let value = match entry.ty {
                UtdType::String => Value::String(entry.value.clone()),
                UtdType::Number => CellType::Number.to_value(&entry.value),
                UtdType::Boolean => CellType::Boolean.to_value(&entry.value),
                UtdType::StringList => Value::Array(
                    entry
                        .value
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| Value::String(s.to_owned()))
                        .collect(),
                ),
            };
            map.insert(entry.name.clone(), value);
        }
        serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_else(|_| "{}".into())
    }
}

#[derive(Default, Clone)]
struct DesignerState {
    object: Option<ObjectSchema>,
    data: Option<DataSchema>,
    utd: Option<UtdSchema>,
}

fn designer() -> Signal<DesignerState> {
    crate::projects::local::<DesignerState>()
}

#[derive(Default, Clone)]
struct Revision(u64);

fn revision() -> Signal<Revision> {
    crate::projects::local::<Revision>()
}

fn bump() {
    revision().update(|r| r.0 = r.0.wrapping_add(1));
}

/// Load the modal's working copy from the draft definition.
pub(crate) fn open(kind: Kind, definition: &str) {
    let next = match kind {
        Kind::ObjectType => DesignerState {
            object: Some(ObjectSchema::parse(definition)),
            ..Default::default()
        },
        Kind::DataEntry => DesignerState {
            data: Some(DataSchema::parse(definition)),
            ..Default::default()
        },
        Kind::ArkDataUtd => DesignerState {
            utd: Some(UtdSchema::parse(definition)),
            ..Default::default()
        },
        _ => DesignerState::default(),
    };
    designer().set(next);
    bump();
}

fn write_object(f: impl FnOnce(&mut ObjectSchema)) {
    let mut next = None;
    designer().update(|s| {
        if let Some(schema) = &mut s.object {
            f(schema);
            next = Some(schema.to_json());
        }
    });
    if let Some(json) = next {
        edit(|s| s.definition = json);
    }
}

fn write_data(f: impl FnOnce(&mut DataSchema)) {
    let mut next = None;
    designer().update(|s| {
        if let Some(schema) = &mut s.data {
            f(schema);
            next = Some(schema.to_json());
        }
    });
    if let Some(json) = next {
        edit(|s| s.definition = json);
    }
}

fn write_utd(f: impl FnOnce(&mut UtdSchema)) {
    let mut next = None;
    designer().update(|s| {
        if let Some(schema) = &mut s.utd {
            f(schema);
            next = Some(schema.to_json());
        }
    });
    if let Some(json) = next {
        edit(|s| s.definition = json);
    }
}

fn toggle(
    id: String,
    label: impl IntoReactive<SharedString>,
    checked: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let active = computed(checked.clone());
    let label = label.into_reactive();
    button()
        .test_id(&id)
        .selected(move || active.get())
        .accessibility_label(move || Some(label.get()))
        .w(px(24.))
        .h(px(24.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(move || {
            if active.get() {
                theme().primary
            } else {
                theme().input
            }
        })
        .bg(move || {
            if active.get() {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || set(!checked()))
        .child(when(
            move || active.get(),
            || lucide_icon(Lucide::Check, 12., || color(theme().primary_foreground)),
        ))
}

fn header(keys: &[&'static str], widths: &[f32]) -> View {
    let mut row = super::row()
        .w_full()
        .px_1()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border);
    for (key, width) in keys.iter().zip(widths.iter()) {
        row = row.child(
            view().w(px(*width)).flex_shrink_0().child(
                text(tr(key))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }
    row
}

fn type_menu(id: String, ty: FieldType, set: impl Fn(FieldType) + Copy + 'static) -> View {
    view().test_id(&id).child(config_menu(
        Lucide::ChevronDown,
        move || tr(ty.label())(),
        || px(92.),
        FieldType::ALL
            .into_iter()
            .map(|choice| menu_action(tr(choice.label()), move || set(choice)).into_element())
            .collect(),
    ))
}

fn cell_type_menu(id: String, ty: CellType, set: impl Fn(CellType) + Copy + 'static) -> View {
    view().test_id(&id).child(config_menu(
        Lucide::ChevronDown,
        move || tr(ty.label())(),
        || px(88.),
        CellType::ALL
            .into_iter()
            .map(|choice| menu_action(tr(choice.label()), move || set(choice)).into_element())
            .collect(),
    ))
}

fn utd_type_menu(id: String, ty: UtdType, set: impl Fn(UtdType) + Copy + 'static) -> View {
    view().test_id(&id).child(config_menu(
        Lucide::ChevronDown,
        move || tr(ty.label())(),
        || px(88.),
        UtdType::ALL
            .into_iter()
            .map(|choice| menu_action(tr(choice.label()), move || set(choice)).into_element())
            .collect(),
    ))
}

fn role_label(role: &str) -> SharedString {
    match role {
        "owner" => tr("cloud.role_owner")(),
        "authenticated" => tr("cloud.role_authenticated")(),
        "everyone" => tr("cloud.role_everyone")(),
        other => other.to_owned().into(),
    }
}

fn object_designer() -> View {
    let mut body = col().w_full().gap_2();
    body = body.child(
        row()
            .w_full()
            .justify_between()
            .child(
                text(tr("cloud.schema_fields"))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                crate::controls::secondary_button(tr("cloud.add_field"), move || {
                    write_object(|schema| {
                        let index = schema.fields.len() + 1;
                        schema.fields.push(ObjectField::new(
                            &format!("field{index}"),
                            FieldType::String,
                        ));
                    });
                    bump();
                })
                .test_id("cloud.field-add"),
            ),
    );
    body = body.child(
        col()
            .w_full()
            .gap_1()
            .child(header(
                &[
                    "cloud.field_name",
                    "cloud.field_type",
                    "cloud.primary_key",
                    "cloud.not_null",
                    "cloud.encrypted_label",
                    "cloud.indexed",
                ],
                &[132., 96., 54., 54., 54., 54.],
            ))
            .child(dynamic(move || {
                let _ = revision().get();
                let fields = designer().with_untracked(|s| {
                    s.object
                        .as_ref()
                        .map(|schema| schema.fields.clone())
                        .unwrap_or_default()
                });
                fields
                    .into_iter()
                    .enumerate()
                    .map(|(i, field)| {
                        let ty = field.ty;
                        row()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .child(
                                text_field()
                                    .test_id(&format!("cloud.field-name-{i}"))
                                    .w(px(132.))
                                    .value(move || {
                                        designer().with(|s| {
                                            s.object
                                                .as_ref()
                                                .and_then(|schema| schema.fields.get(i))
                                                .map(|f| f.name.clone())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .on_change(move |value: &str| {
                                        write_object(|schema| {
                                            if let Some(field) = schema.fields.get_mut(i) {
                                                field.name = value.to_owned();
                                            }
                                        })
                                    }),
                            )
                            .child(type_menu(
                                format!("cloud.field-type-{i}"),
                                ty,
                                move |next| {
                                    write_object(|schema| {
                                        if let Some(field) = schema.fields.get_mut(i) {
                                            field.ty = next;
                                        }
                                    })
                                },
                            ))
                            .child(toggle(
                                format!("cloud.field-primary-{i}"),
                                tr("cloud.primary_key"),
                                move || {
                                    designer().with(|s| {
                                        s.object
                                            .as_ref()
                                            .and_then(|schema| schema.fields.get(i))
                                            .is_some_and(|f| f.primary_key)
                                    })
                                },
                                move |on| {
                                    write_object(|schema| {
                                        for (index, field) in schema.fields.iter_mut().enumerate() {
                                            field.primary_key = on && index == i;
                                            if on && index == i {
                                                field.not_null = true;
                                            }
                                        }
                                    })
                                },
                            ))
                            .child(toggle(
                                format!("cloud.field-not-null-{i}"),
                                tr("cloud.not_null"),
                                move || {
                                    designer().with(|s| {
                                        s.object
                                            .as_ref()
                                            .and_then(|schema| schema.fields.get(i))
                                            .is_some_and(|f| f.not_null)
                                    })
                                },
                                move |on| {
                                    write_object(|schema| {
                                        if let Some(field) = schema.fields.get_mut(i) {
                                            field.not_null = on;
                                        }
                                    })
                                },
                            ))
                            .child(toggle(
                                format!("cloud.field-encrypted-{i}"),
                                tr("cloud.encrypted_label"),
                                move || {
                                    designer().with(|s| {
                                        s.object
                                            .as_ref()
                                            .and_then(|schema| schema.fields.get(i))
                                            .is_some_and(|f| f.encrypted)
                                    })
                                },
                                move |on| {
                                    write_object(|schema| {
                                        if let Some(field) = schema.fields.get_mut(i) {
                                            field.encrypted = on;
                                        }
                                    })
                                },
                            ))
                            .child(toggle(
                                format!("cloud.field-indexed-{i}"),
                                tr("cloud.indexed"),
                                move || {
                                    designer().with(|s| {
                                        s.object
                                            .as_ref()
                                            .and_then(|schema| schema.fields.get(i))
                                            .is_some_and(|f| f.indexed)
                                    })
                                },
                                move |on| {
                                    write_object(|schema| {
                                        if let Some(field) = schema.fields.get_mut(i) {
                                            field.indexed = on;
                                        }
                                    })
                                },
                            ))
                            .child(
                                icon_button(
                                    Lucide::Trash,
                                    tr("modals.delete"),
                                    || false,
                                    move || {
                                        write_object(|schema| {
                                            if i < schema.fields.len() {
                                                schema.fields.remove(i);
                                            }
                                        });
                                        bump();
                                    },
                                )
                                .test_id(&format!("cloud.field-remove-{i}")),
                            )
                            .into_element()
                    })
                    .collect::<Vec<_>>()
            })),
    );
    // Indexes
    body = body.child(
        row()
            .w_full()
            .justify_between()
            .child(
                text(tr("cloud.schema_indexes"))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                crate::controls::secondary_button(tr("cloud.add_index"), move || {
                    write_object(|schema| {
                        let index = schema.indexes.len() + 1;
                        schema.indexes.push(ObjectIndex {
                            name: format!("index{index}"),
                            fields: String::new(),
                            unique: false,
                        });
                    });
                    bump();
                })
                .test_id("cloud.index-add"),
            ),
    );
    body = body.child(dynamic(move || {
        let _ = revision().get();
        let indexes = designer().with_untracked(|s| {
            s.object
                .as_ref()
                .map(|schema| schema.indexes.clone())
                .unwrap_or_default()
        });
        if indexes.is_empty() {
            return vec![
                text(tr("cloud.no_indexes"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .into_element(),
            ];
        }
        indexes
            .into_iter()
            .enumerate()
            .map(|(i, _)| {
                row()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .child(
                        text_field()
                            .test_id(&format!("cloud.index-name-{i}"))
                            .w(px(132.))
                            .value(move || {
                                designer().with(|s| {
                                    s.object
                                        .as_ref()
                                        .and_then(|schema| schema.indexes.get(i))
                                        .map(|idx| idx.name.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .on_change(move |value: &str| {
                                write_object(|schema| {
                                    if let Some(index) = schema.indexes.get_mut(i) {
                                        index.name = value.to_owned();
                                    }
                                })
                            }),
                    )
                    .child(
                        text_field()
                            .test_id(&format!("cloud.index-fields-{i}"))
                            .flex_1()
                            .placeholder(tr_string("cloud.index_fields_hint"))
                            .value(move || {
                                designer().with(|s| {
                                    s.object
                                        .as_ref()
                                        .and_then(|schema| schema.indexes.get(i))
                                        .map(|idx| idx.fields.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .on_change(move |value: &str| {
                                write_object(|schema| {
                                    if let Some(index) = schema.indexes.get_mut(i) {
                                        index.fields = value.to_owned();
                                    }
                                })
                            }),
                    )
                    .child(toggle(
                        format!("cloud.index-unique-{i}"),
                        tr("cloud.unique"),
                        move || {
                            designer().with(|s| {
                                s.object
                                    .as_ref()
                                    .and_then(|schema| schema.indexes.get(i))
                                    .is_some_and(|idx| idx.unique)
                            })
                        },
                        move |on| {
                            write_object(|schema| {
                                if let Some(index) = schema.indexes.get_mut(i) {
                                    index.unique = on;
                                }
                            })
                        },
                    ))
                    .child(
                        icon_button(
                            Lucide::Trash,
                            tr("modals.delete"),
                            || false,
                            move || {
                                write_object(|schema| {
                                    if i < schema.indexes.len() {
                                        schema.indexes.remove(i);
                                    }
                                });
                                bump();
                            },
                        )
                        .test_id(&format!("cloud.index-remove-{i}")),
                    )
                    .into_element()
            })
            .collect()
    }));
    // Role / permission matrix
    body = body.child(
        text(tr("cloud.schema_permissions"))
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().foreground),
    );
    body = body.child(
        col()
            .w_full()
            .gap_1()
            .child(header(
                &[
                    "cloud.role",
                    "cloud.read",
                    "cloud.write",
                    "cloud.create",
                    "cloud.delete",
                ],
                &[150., 70., 70., 70., 70.],
            ))
            .child(dynamic(move || {
                let _ = revision().get();
                let roles = designer().with_untracked(|s| {
                    s.object
                        .as_ref()
                        .map(|schema| schema.permissions.clone())
                        .unwrap_or_default()
                });
                roles
                    .into_iter()
                    .map(|permission| {
                        let role = permission.role.clone();
                        let mut line = row().w_full().items_center().gap_1().child(
                            text(role_label(&role))
                                .w(px(150.))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        );
                        let role_key = role.clone();
                        for key in ["read", "write", "create", "delete"] {
                            let id = format!("cloud.perm-{role_key}-{key}");
                            let label = tr(match key {
                                "read" => "cloud.read",
                                "write" => "cloud.write",
                                "create" => "cloud.create",
                                _ => "cloud.delete",
                            });
                            let role_id = role.clone();
                            let set_role = role.clone();
                            let field = key;
                            line = line.child(toggle(
                                id,
                                label,
                                move || {
                                    designer().with(|s| {
                                        s.object
                                            .as_ref()
                                            .and_then(|schema| {
                                                schema
                                                    .permissions
                                                    .iter()
                                                    .find(|p| p.role == role_id)
                                            })
                                            .map(|p| match field {
                                                "read" => p.read,
                                                "write" => p.write,
                                                "create" => p.create,
                                                _ => p.delete,
                                            })
                                            .unwrap_or(false)
                                    })
                                },
                                move |on| {
                                    let role_id = set_role.clone();
                                    write_object(|schema| {
                                        if let Some(permission) = schema
                                            .permissions
                                            .iter_mut()
                                            .find(|p| p.role == role_id)
                                        {
                                            match field {
                                                "read" => permission.read = on,
                                                "write" => permission.write = on,
                                                "create" => permission.create = on,
                                                _ => permission.delete = on,
                                            }
                                        }
                                    })
                                },
                            ));
                        }
                        line.into_element()
                    })
                    .collect::<Vec<AnyElement>>()
            })),
    );
    body
}

fn data_designer() -> View {
    let mut body = col().w_full().gap_2();
    body = body.child(
        row()
            .w_full()
            .justify_between()
            .child(
                text(tr("cloud.schema_columns"))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                row()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button(tr("cloud.add_column"), move || {
                            write_data(|schema| {
                                let name = format!("column{}", schema.columns.len() + 1);
                                schema.columns.push(DataColumn {
                                    name,
                                    ty: CellType::String,
                                });
                                for row in &mut schema.rows {
                                    row.values.push(String::new());
                                }
                            });
                            bump();
                        })
                        .test_id("cloud.data-column-add"),
                    )
                    .child(
                        crate::controls::secondary_button(tr("cloud.add_row"), move || {
                            write_data(|schema| {
                                let values = vec![String::new(); schema.columns.len()];
                                schema.rows.push(DataRow { values });
                            });
                            bump();
                        })
                        .test_id("cloud.data-row-add"),
                    ),
            ),
    );
    body = body.child(dynamic(move || {
        let _ = revision().get();
        let (columns, rows) = designer().with_untracked(|s| {
            s.data
                .as_ref()
                .map(|schema| (schema.columns.clone(), schema.rows.clone()))
                .unwrap_or_default()
        });
        if columns.is_empty() {
            return vec![
                text(tr("cloud.no_columns"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .into_element(),
            ];
        }
        let mut out = Vec::new();
        let mut column_row = row().w_full().gap_1();
        column_row = column_row.child(view().w(px(32.)).flex_shrink_0());
        for (c, column) in columns.iter().enumerate() {
            let ty = column.ty;
            column_row = column_row.child(
                row()
                    .gap_1()
                    .child(
                        text_field()
                            .test_id(&format!("cloud.data-column-{c}"))
                            .w(px(120.))
                            .value(move || {
                                designer().with(|s| {
                                    s.data
                                        .as_ref()
                                        .and_then(|schema| schema.columns.get(c))
                                        .map(|col| col.name.clone())
                                        .unwrap_or_default()
                                })
                            })
                            .on_change(move |value: &str| {
                                write_data(|schema| {
                                    if let Some(column) = schema.columns.get_mut(c) {
                                        column.name = value.to_owned();
                                    }
                                })
                            }),
                    )
                    .child(cell_type_menu(
                        format!("cloud.data-column-type-{c}"),
                        ty,
                        move |next| {
                            write_data(|schema| {
                                if let Some(column) = schema.columns.get_mut(c) {
                                    column.ty = next;
                                }
                            })
                        },
                    ))
                    .child(
                        icon_button(
                            Lucide::X,
                            tr("modals.delete"),
                            || false,
                            move || {
                                write_data(|schema| {
                                    if c < schema.columns.len() {
                                        schema.columns.remove(c);
                                        for row in &mut schema.rows {
                                            if c < row.values.len() {
                                                row.values.remove(c);
                                            }
                                        }
                                    }
                                });
                                bump();
                            },
                        )
                        .test_id(&format!("cloud.data-column-remove-{c}")),
                    ),
            );
        }
        out.push(column_row.into_element());
        for (r, _) in rows.into_iter().enumerate() {
            let mut line = row().w_full().gap_1().items_center().child(
                text(format!("{}", r + 1))
                    .w(px(32.))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            );
            for c in 0..columns.len() {
                line = line.child(
                    text_field()
                        .test_id(&format!("cloud.data-cell-{r}-{c}"))
                        .w(px(120.))
                        .value(move || {
                            designer().with(|s| {
                                s.data
                                    .as_ref()
                                    .and_then(|schema| schema.rows.get(r))
                                    .and_then(|row| row.values.get(c))
                                    .cloned()
                                    .unwrap_or_default()
                            })
                        })
                        .on_change(move |value: &str| {
                            write_data(|schema| {
                                if let Some(row) = schema.rows.get_mut(r) {
                                    if row.values.len() < schema.columns.len() {
                                        row.values.resize(schema.columns.len(), String::new());
                                    }
                                    if let Some(cell) = row.values.get_mut(c) {
                                        *cell = value.to_owned();
                                    }
                                }
                            })
                        }),
                );
            }
            line = line.child(
                icon_button(
                    Lucide::Trash,
                    tr("modals.delete"),
                    || false,
                    move || {
                        write_data(|schema| {
                            if r < schema.rows.len() {
                                schema.rows.remove(r);
                            }
                        });
                        bump();
                    },
                )
                .test_id(&format!("cloud.data-row-remove-{r}")),
            );
            out.push(line.into_element());
        }
        out
    }));
    body
}

fn utd_designer() -> View {
    let mut body = col().w_full().gap_2();
    body = body.child(
        row()
            .w_full()
            .justify_between()
            .child(
                text(tr("cloud.schema_properties"))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            )
            .child(
                crate::controls::secondary_button(tr("cloud.add_property"), move || {
                    write_utd(|schema| {
                        let name = format!("property{}", schema.entries.len() + 1);
                        schema.entries.push(UtdEntry {
                            name,
                            ty: UtdType::String,
                            value: String::new(),
                        });
                    });
                    bump();
                })
                .test_id("cloud.utd-add"),
            ),
    );
    body = body.child(
        col()
            .w_full()
            .gap_1()
            .child(header(
                &["cloud.property_name", "cloud.field_type", "cloud.value"],
                &[150., 96., 220.],
            ))
            .child(dynamic(move || {
                let _ = revision().get();
                let entries = designer().with_untracked(|s| {
                    s.utd
                        .as_ref()
                        .map(|schema| schema.entries.clone())
                        .unwrap_or_default()
                });
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(i, entry)| {
                        let ty = entry.ty;
                        row()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .child(
                                text_field()
                                    .test_id(&format!("cloud.utd-name-{i}"))
                                    .w(px(150.))
                                    .value(move || {
                                        designer().with(|s| {
                                            s.utd
                                                .as_ref()
                                                .and_then(|schema| schema.entries.get(i))
                                                .map(|e| e.name.clone())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .on_change(move |value: &str| {
                                        write_utd(|schema| {
                                            if let Some(entry) = schema.entries.get_mut(i) {
                                                entry.name = value.to_owned();
                                            }
                                        })
                                    }),
                            )
                            .child(utd_type_menu(
                                format!("cloud.utd-type-{i}"),
                                ty,
                                move |next| {
                                    write_utd(|schema| {
                                        if let Some(entry) = schema.entries.get_mut(i) {
                                            entry.ty = next;
                                        }
                                    })
                                },
                            ))
                            .child(
                                text_field()
                                    .test_id(&format!("cloud.utd-value-{i}"))
                                    .flex_1()
                                    .placeholder(tr_string(if ty == UtdType::StringList {
                                        "cloud.value_list_hint"
                                    } else {
                                        "cloud.value_hint"
                                    }))
                                    .value(move || {
                                        designer().with(|s| {
                                            s.utd
                                                .as_ref()
                                                .and_then(|schema| schema.entries.get(i))
                                                .map(|e| e.value.clone())
                                                .unwrap_or_default()
                                        })
                                    })
                                    .on_change(move |value: &str| {
                                        write_utd(|schema| {
                                            if let Some(entry) = schema.entries.get_mut(i) {
                                                entry.value = value.to_owned();
                                            }
                                        })
                                    }),
                            )
                            .child(
                                icon_button(
                                    Lucide::Trash,
                                    tr("modals.delete"),
                                    || false,
                                    move || {
                                        write_utd(|schema| {
                                            if i < schema.entries.len() {
                                                schema.entries.remove(i);
                                            }
                                        });
                                        bump();
                                    },
                                )
                                .test_id(&format!("cloud.utd-remove-{i}")),
                            )
                            .into_element()
                    })
                    .collect::<Vec<AnyElement>>()
            })),
    );
    body
}

/// The designer replaces the old raw JSON-only field. Keep a read-only schema
/// JSON preview below it so edits are visible immediately.
pub(crate) fn designer_view(kind: Kind) -> View {
    let table = match kind {
        Kind::ObjectType => object_designer(),
        Kind::DataEntry => data_designer(),
        Kind::ArkDataUtd => utd_designer(),
        _ => col(),
    };
    col()
        .w_full()
        .gap_2()
        .test_id("cloud.schema-designer")
        .child(
            scroll()
                .w_full()
                .max_h(px(300.))
                .child(table.test_id("cloud.schema-table")),
        )
        .child(
            col()
                .w_full()
                .gap_1()
                .child(
                    text(tr("cloud.schema_json"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text_field()
                        .test_id("cloud.json")
                        .multiline(true)
                        .font_family("monospace")
                        .readonly(true)
                        .w_full()
                        .h(px(96.))
                        .value(|| get(|s| s.definition.clone())),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_schema_round_trips_fields_indexes_and_permissions() {
        let legacy = ObjectSchema::parse(r#"{"id":"number","name":"string","active":"boolean"}"#);
        assert_eq!(legacy.fields.len(), 3);
        assert_eq!(legacy.fields[0].name, "id");
        assert!(legacy.fields[0].primary_key);
        let name = legacy.fields.iter().position(|f| f.name == "name").unwrap();
        assert_eq!(legacy.fields[name].ty, FieldType::String);
        let mut edited = legacy.clone();
        edited.fields[name].encrypted = true;
        edited.fields[name].indexed = true;
        edited.indexes.push(ObjectIndex {
            name: "idx_name".into(),
            fields: "name, active".into(),
            unique: true,
        });
        edited.permissions[1].delete = true;
        let json = edited.to_json();
        assert!(json.contains("\"primaryKey\": true"));
        assert!(json.contains("\"idx_name\""));
        assert!(json.contains("\"delete\": true"));
        assert_eq!(ObjectSchema::parse(&json), edited);
    }

    #[test]
    fn data_and_utd_schemas_round_trip() {
        let data = DataSchema::parse(r#"[{"id":1,"name":"Alice","vip":true}]"#);
        assert_eq!(data.columns.len(), 3);
        assert_eq!(data.columns[0].ty, CellType::Number);
        assert_eq!(data.rows[0].values[2], "true");
        let json = data.to_json();
        assert_eq!(DataSchema::parse(&json), data);
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value[0]["id"], 1);
        assert_eq!(value[0]["vip"], true);

        let utd = UtdSchema::parse(
            r#"{"description":"Doc","filenameExtensions":["txt","md"],"version":2}"#,
        );
        let json = utd.to_json();
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["description"], "Doc");
        assert_eq!(value["filenameExtensions"], json!(["txt", "md"]));
        assert_eq!(value["version"], 2);
        assert_eq!(UtdSchema::parse(&json), utd);
    }

    #[test]
    fn malformed_definitions_fall_back_to_editable_defaults() {
        assert_eq!(ObjectSchema::parse("not json"), ObjectSchema::default());
        assert_eq!(DataSchema::parse("{}"), DataSchema::default());
        assert_eq!(UtdSchema::parse("[]"), UtdSchema::default());
        let object = ObjectSchema::default();
        let parsed: Value = serde_json::from_str(&object.to_json()).unwrap();
        assert_eq!(parsed["fields"][0]["name"], "id");
        assert_eq!(parsed["fields"][0]["primaryKey"], true);
    }

    #[component]
    fn SchemaFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        edit(|s| {
            s.draft = Some(Kind::ObjectType);
            s.name = "Book".into();
            s.definition = ObjectSchema::default().to_json();
        });
        open(Kind::ObjectType, &get(|s| s.definition.clone()));
        col()
            .size_full()
            .p_2()
            .child(designer_view(Kind::ObjectType))
            .child(
                text_field()
                    .test_id("schema.probe")
                    .value(|| get(|s| s.definition.clone())),
            )
    }

    #[test]
    fn designer_edits_update_schema_json() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SchemaFixture>());
        config.viewport = nsh_engine::Size::new(px(900.), px(700.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:cloud.schema-designer")?;
        app.wait_for("id:cloud.json")?;
        app.press("id:cloud.field-add")?;
        app.wait_for("id:cloud.field-name-2")?;
        app.clear("id:cloud.field-name-2")?;
        app.type_text("id:cloud.field-name-2", "isbn")?;
        app.press("id:cloud.field-encrypted-2")?;
        app.press("id:cloud.index-add")?;
        app.wait_for("id:cloud.index-name-0")?;
        app.clear("id:cloud.index-name-0")?;
        app.type_text("id:cloud.index-name-0", "idx_isbn")?;
        app.type_text("id:cloud.index-fields-0", "isbn")?;
        app.press("id:cloud.perm-everyone-write")?;
        let definition = app
            .screen()
            .input_text("id:cloud.json")?
            .ok_or("missing schema JSON")?;
        let value: Value = serde_json::from_str(definition).unwrap();
        assert_eq!(value["fields"][2]["name"], "isbn");
        assert_eq!(value["fields"][2]["encrypted"], true);
        assert_eq!(value["indexes"][0]["name"], "idx_isbn");
        assert_eq!(value["indexes"][0]["fields"][0], "isbn");
        let everyone = value["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["role"] == "everyone")
            .unwrap();
        assert_eq!(everyone["write"], true);
        Ok(())
    }
}
