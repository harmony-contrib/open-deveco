//! Form controls use JSON pointers into the draft. Parsing, grant-mode
//! discovery and validation stay behind ProjectService.
mod profiles;
use super::*;
use crate::controls::{
    labeled_checkbox, lucide_icon, menu_action, popup_menu, select_trigger, text_field,
};
use crate::icons::Lucide;
use serde_json::json;

fn group() -> View {
    view().w_full().flex_col().min_w(px(0.)).gap_2()
}
fn header(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(label)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(14.))
        .text_color(|| theme().foreground)
}
fn label(text_value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(text_value)
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn change(path: &str, value: Value, structure: bool) {
    if EditorTarget::Primary.locked() {
        return;
    }
    let mut invalid = false;
    edit(structure, |f| {
        let (parent, key) = path.rsplit_once('/').unwrap();
        if let Some(list) = f.data.pointer_mut(parent).and_then(Value::as_array_mut) {
            if let Some(item) = key
                .parse::<usize>()
                .ok()
                .and_then(|index| list.get_mut(index))
            {
                *item = value;
            } else {
                invalid = true;
            }
            return;
        }
        if parent == "/devices" || parent == "/execution" || parent.starts_with("/buildOption") {
            let mut node = &mut f.data;
            for segment in parent.split('/').skip(1) {
                let Some(map) = node.as_object_mut() else {
                    invalid = true;
                    return;
                };
                node = map.entry(segment).or_insert_with(|| json!({}));
            }
        }
        let Some(obj) = f.data.pointer_mut(parent).and_then(Value::as_object_mut) else {
            invalid = true;
            return;
        };
        if value.is_null() {
            obj.remove(key);
        } else {
            obj.insert(key.to_owned(), value);
        }
    });
    if invalid {
        error(nsh_core::t!("manifest.type_error"));
    }
}
fn value_at(path: &str) -> Value {
    state().with(|s| {
        s.form
            .as_ref()
            .and_then(|f| f.data.pointer(path))
            .cloned()
            .unwrap_or_default()
    })
}
fn entry(path: String, numeric: bool, list: bool) -> impl IntoElement {
    let read = path.clone();
    // Preserve the exact list spelling during editing. Rejoining after each
    // key would immediately put back a space the user just deleted.
    let typed = signal(None::<String>);
    text_field()
        .w_full()
        .h(px(27.))
        .test_id(&format!("manifest{path}"))
        .value(move || {
            typed.get().unwrap_or_else(|| match value_at(&read) {
                Value::String(v) => v,
                Value::Number(n) => n.to_string(),
                Value::Array(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => String::new(),
            })
        })
        .on_blur(move || typed.set(None))
        .on_change(move |v: &str| {
            if list {
                typed.set(Some(v.to_owned()));
            }
            let result = if v.is_empty() {
                Value::Null
            } else if numeric {
                v.parse::<u32>()
                    .map(Value::from)
                    .unwrap_or_else(|_| Value::String(v.into()))
            } else if list {
                Value::Array(
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| Value::String(s.into()))
                        .collect(),
                )
            } else {
                Value::String(v.into())
            };
            change(&path, result, false);
        })
}
fn fields(mut view: View, base: &str, keys: &[&'static str]) -> View {
    for &key in keys {
        let path = format!("{base}/{key}");
        let list = matches!(
            key,
            "actions"
                | "dependencies"
                | "executeMode"
                | "workers"
                | "files"
                | "consumerFiles"
                | "entities"
                | "abilities"
                | "deviceTypes"
                | "supportDimensions"
                | "general"
                | "addedSysCaps"
                | "removedSysCaps"
        );
        let input = entry(path.clone(), key == "versionCode", list);
        let row = if matches!(
            key,
            "exported"
                | "waitOnMainThread"
                | "excludeFromAutoStart"
                | "required"
                | "parallel"
                | "incremental"
                | "daemon"
                | "typeCheck"
                | "enable"
                | "isDefault"
                | "updateEnabled"
                | "isDynamic"
                | "deliveryWithInstall"
                | "installationFree"
        ) {
            let read = path.clone();
            view_row(
                key,
                labeled_checkbox(
                    || "".into(),
                    move || value_at(&read).as_bool().unwrap_or(false),
                    move |b| change(&path, Value::Bool(b), false),
                ),
            )
        } else {
            view_row(key, input)
        };
        view = view.child(row);
    }
    view
}
fn view_row(key: &'static str, input: impl IntoElement) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(key)
                .w(px(154.))
                .flex_shrink_0()
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(view().flex_1().min_w(px(0.)).child(input))
}
fn items<'a>(data: &'a Value, path: &str) -> &'a [Value] {
    data.pointer(path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
fn add(path: &str, value: Value) {
    let mut entries = value_at(path);
    if entries.is_null() {
        entries = json!([]);
    }
    if let Some(list) = entries.as_array_mut() {
        list.push(value);
        change(path, entries, true);
    } else {
        error(nsh_core::t!("manifest.type_error"));
    }
}
fn delete(path: &str, index: usize) {
    let mut entries = value_at(path);
    if let Some(list) = entries.as_array_mut()
        && index < list.len()
    {
        list.remove(index);
        change(path, entries, true);
    }
}
fn rows(
    f: &Form,
    path: &str,
    title: &'static str,
    initial: Value,
    render: impl Fn(&str, &Value) -> View,
) -> View {
    let list = items(&f.data, path);
    let dest = path.to_owned();
    let mut body = group().child(
        view()
            .w_full()
            .flex_row()
            .items_center()
            .justify_between()
            .child(header(title))
            .child(
                secondary_button(tr("manifest.add"), move || add(&dest, initial.clone()))
                    .test_id(&format!("add{path}")),
            ),
    );
    for (index, item) in list.iter().enumerate() {
        let key = format!("{path}/{index}");
        let dest = path.to_string();
        let name_path = format!("{key}/name");
        let name = move || -> SharedString {
            value_at(&name_path)
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("{title} {}", index + 1))
                .into()
        };
        body = body.child(
            group()
                .px_3()
                .py_2()
                .border_l_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .flex_row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(header(name))
                        .child(
                            secondary_button(tr("workbench.remove"), move || delete(&dest, index))
                                .test_id(&format!("remove{key}")),
                        ),
                )
                .child(render(&key, item)),
        );
    }
    body
}

fn abilities(f: &Form, extensions: bool) -> View {
    let key = if extensions {
        "extensionAbilities"
    } else {
        "abilities"
    };
    let mut initial = json!({"name":"","srcEntry":"./ets/","exported":false});
    if extensions {
        initial["type"] = json!("service");
    }
    rows(f, &format!("/module/{key}"), key, initial, |path, _| {
        let mut body = fields(
            group(),
            path,
            &["name", "srcEntry", "label", "description", "exported"],
        );
        if extensions {
            body = fields(body, path, &["type"]);
        }
        body.child(rows(
            f,
            &format!("{path}/skills"),
            "skills",
            json!({"actions":[]}),
            |path, _| {
                fields(group(), path, &["actions", "entities"]).child(rows(
                    f,
                    &format!("{path}/uris"),
                    "uris",
                    json!({"scheme":"https"}),
                    |p, _| {
                        fields(
                            group(),
                            p,
                            &[
                                "scheme",
                                "host",
                                "port",
                                "path",
                                "pathStartWith",
                                "pathRegex",
                                "type",
                            ],
                        )
                    },
                ))
            },
        ))
    })
}

fn picker(path: String, choices: Vec<String>) -> impl IntoElement {
    let read = path.clone();
    let label_path = path.clone();
    let test_id = format!("manifest-picker-{path}");
    popup_menu()
        .trigger(
            select_trigger()
                .test_id(&test_id)
                .h(px(27.))
                .role(AccessibilityRole::Button)
                .label(move || -> SharedString {
                    value_at(&label_path)
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("…")
                        .to_owned()
                        .into()
                })
                .child(
                    text(move || -> SharedString {
                        value_at(&read)
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("…")
                            .to_owned()
                            .into()
                    })
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12.0, || {
                    color(theme().muted_foreground)
                })),
        )
        .children(choices.into_iter().map(move |s| {
            let path = path.clone();
            menu_action(s.clone(), move || {
                change(&path, Value::String(s.clone()), false)
            })
            .into_element()
        }))
}
fn permissions(f: &Form) -> View {
    const PATH: &str = "/module/requestPermissions";
    let data = f.catalog.clone();
    let query = signal(f.search.clone());
    // A row can be renamed without rebuilding this list. Re-evaluate its
    // current array index on every click, including unnamed rows.
    let selected = |name: &str| {
        state().with(|s| {
            items(&s.form.as_ref()?.data, PATH)
                .iter()
                .position(|row| row["name"].as_str() == Some(name))
        })
    };
    let mut body = group()
        .child(header(tr("manifest.grants")))
        .child(label(tr("manifest.grant_hint")));
    if data.permissions.is_empty() {
        body = body.child(label(tr("manifest.no_sdk")));
    } else {
        body = body
            .child(search(query))
            .child(
                scroll()
                    .w_full()
                    .h(px(154.))
                    .child(group().child(dynamic(move || {
                        let q = query.get().trim().to_lowercase();
                        data.permissions
                            .iter()
                            .filter(|(n, _)| n.to_lowercase().contains(&q))
                            .map(|(name, mode)| {
                                let current = name.clone();
                                let label = format!("{name} · {mode}");
                                let name = name.clone();
                                labeled_checkbox(
                                    move || label.clone().into(),
                                    move || selected(&current).is_some(),
                                    move |checked| match (checked, selected(&name)) {
                                        (true, None) => add(PATH, json!({"name":name})),
                                        (false, Some(index)) => delete(PATH, index),
                                        _ => {}
                                    },
                                )
                                .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))),
            );
    }
    body.child(rows(
        f,
        PATH,
        "requestPermissions",
        json!({"name":""}),
        |path, item| {
            let mut group = fields(group(), path, &["name"]);
            let name = format!("{path}/name");
            let catalog = f.catalog.clone();
            group = group.child(dynamic(move || {
                value_at(&name)
                    .as_str()
                    .and_then(|n| catalog.permissions.get(n))
                    .map(|grant| view_row("grantMode", label(grant.clone())))
            }));
            let reason = format!("{path}/reason");
            group = group.child(view_row(
                "reason",
                view()
                    .w_full()
                    .flex_row()
                    .gap_2()
                    .child(view().flex_1().child(entry(reason.clone(), false, false)))
                    .child(
                        (!f.catalog.reasons.is_empty())
                            .then(|| picker(reason, f.catalog.reasons.clone())),
                    ),
            ));
            let scene = format!("{path}/usedScene");
            if item.get("usedScene").is_some() {
                let remove = scene.clone();
                group = group.child(view_row(
                    "when",
                    view()
                        .flex_row()
                        .gap_2()
                        .child(picker(
                            format!("{scene}/when"),
                            vec!["inuse".into(), "always".into()],
                        ))
                        .child(secondary_button(tr("workbench.remove"), move || {
                            change(&remove, Value::Null, true)
                        })),
                ));
                fields(group, &scene, &["abilities"])
            } else {
                let add_id = format!("add{scene}");
                group.child(view_row(
                    "usedScene",
                    secondary_button(tr("manifest.add"), move || {
                        change(&scene, json!({"when":"inuse"}), true)
                    })
                    .test_id(&add_id),
                ))
            }
        },
    ))
}

fn search(query: Signal<String>) -> impl IntoElement {
    text_field()
        .test_id("manifest-search")
        .w_full()
        .h(px(28.))
        .placeholder(crate::i18n::tr_string("manifest.search"))
        .value(move || query.get())
        .on_change(move |s: &str| {
            query.set(s.into());
            edit(false, |f| f.search = s.into());
        })
}

fn list_contains(path: &str, key: &str) -> bool {
    state().with(|s| {
        s.form
            .as_ref()
            .is_some_and(|f| items(&f.data, path).iter().any(|v| v == key))
    })
}
fn toggle_list(path: &str, key: &str, checked: bool) {
    let mut list = value_at(path);
    if list.is_null() {
        list = json!([]);
    }
    if let Some(items) = list.as_array_mut() {
        items.retain(|v| v != key);
        if checked {
            items.push(json!(key));
        }
        change(path, list, true);
    }
}

fn syscap(f: &Form) -> View {
    let query = signal(f.search.clone());
    let mut body = group()
        .child(header("devices.general"))
        .child(label(tr("manifest.device_hint")));
    let path = "/devices/general";
    let devices = if f.catalog.devices.is_empty() {
        fields(group(), "/devices", &["general"])
    } else {
        group().child(view().w_full().flex_row().gap_3().flex_wrap().children(
            f.catalog.devices.iter().map(|device| {
                let name = device.clone();
                let id = name.clone();
                let current = device.clone();
                labeled_checkbox(
                    move || name.clone().into(),
                    move || list_contains(path, &current),
                    move |b| toggle_list(path, &id, b),
                )
            }),
        ))
    };
    body = body.child(devices);
    for section in ["development", "production"] {
        let base = format!("/{section}");
        if f.data.get(section).is_none() {
            body = body.child(view_row(
                section,
                secondary_button(tr("manifest.add"), move || {
                    change(&base, json!({"addedSysCaps":[]}), true)
                }),
            ));
            continue;
        }
        let keys: &[&str] = if section == "development" {
            &["addedSysCaps"]
        } else {
            &["addedSysCaps", "removedSysCaps"]
        };
        body = fields(body.child(header(section)), &base, keys);
    }
    let catalog = f.catalog.clone();
    if !catalog.capabilities.is_empty() {
        body = body
            .child(search(query))
            .child(
                scroll()
                    .w_full()
                    .h(px(270.))
                    .child(group().child(dynamic(move || {
                        let q = query.get().trim().to_lowercase();
                        catalog
                            .capabilities
                            .iter()
                            .filter(|(name, _)| name.to_lowercase().contains(&q))
                            .map(|(name, devices)| {
                                let mut line = view().w_full().flex_row().gap_3().flex_wrap();
                                for (key, path) in [
                                    ("manifest.dev", "/development/addedSysCaps"),
                                    ("manifest.prod", "/production/addedSysCaps"),
                                    ("manifest.exclude", "/production/removedSysCaps"),
                                ] {
                                    let base = path.rsplit_once('/').unwrap().0;
                                    let current = name.clone();
                                    let cap = name.clone();
                                    line = line.child(labeled_checkbox(
                                        tr(key),
                                        move || list_contains(path, &current),
                                        move |b| {
                                            if value_at(base).is_null() {
                                                change(base, json!({}), false);
                                            }
                                            toggle_list(path, &cap, b);
                                        },
                                    ));
                                }
                                group()
                                    .child(header(name.clone()))
                                    .child(label(devices.join(", ")))
                                    .child(line)
                                    .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))),
            );
    } else {
        body = body.child(label(tr("manifest.no_sdk")));
    }
    body
}

pub(super) fn body(f: Form) -> impl IntoElement {
    let mut contents = group().gap_4().p_4().child(label(tr("manifest.hint")));
    let section = match f.kind {
        Kind::App => fields(
            group().child(header("app")),
            "/app",
            &[
                "bundleName",
                "vendor",
                "versionCode",
                "versionName",
                "icon",
                "label",
                "description",
            ],
        ),
        Kind::Module => {
            contents = contents.child(
                view().flex_row().flex_wrap().w_full().gap_2().children(
                    [
                        "module",
                        "requestPermissions",
                        "abilities",
                        "extensionAbilities",
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, key)| {
                        let selected = i == f.section;
                        scope_chip(key, move || selected, move || edit(true, |f| f.section = i))
                            .test_id(&format!("manifest-{key}"))
                    }),
                ),
            );
            match f.section {
                1 => permissions(&f),
                2 | 3 => abilities(&f, f.section == 3),
                _ => fields(
                    group(),
                    "/module",
                    &[
                        "name",
                        "type",
                        "description",
                        "mainElement",
                        "deviceTypes",
                        "deliveryWithInstall",
                        "installationFree",
                        "pages",
                        "routerMap",
                        "srcEntry",
                        "appStartup",
                    ],
                ),
            }
        }
        Kind::Form => rows(
            &f,
            "/forms",
            "forms",
            json!({"name":"","src":"","uiSyntax":"arkts","isDefault":false,"isDynamic":false,"updateEnabled":false,"supportDimensions":["2*2"],"defaultDimension":"2*2"}),
            |path, _| {
                fields(
                    group(),
                    path,
                    &[
                        "name",
                        "displayName",
                        "description",
                        "src",
                        "uiSyntax",
                        "isDefault",
                        "isDynamic",
                        "updateEnabled",
                        "supportDimensions",
                        "defaultDimension",
                    ],
                )
            },
        ),
        Kind::Router => rows(
            &f,
            "/routerMap",
            "routerMap",
            json!({"name":"","pageSourceFile":"","buildFunction":""}),
            |p, _| fields(group(), p, &["name", "pageSourceFile", "buildFunction"]),
        ),
        Kind::MainPages => profiles::pages(&f),
        Kind::Startup => profiles::startup(&f),
        Kind::InsightIntent => profiles::intents(&f),
        Kind::Hvigor => profiles::hvigor(&f),
        Kind::BuildOption => profiles::build(),
        Kind::SysCap => syscap(&f),
    };
    scroll().flex_1().w_full().min_h(px(0.)).child(
        contents
            .child(section)
            .disabled(|| EditorTarget::Primary.locked()),
    )
}
