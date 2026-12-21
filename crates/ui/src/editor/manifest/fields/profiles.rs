//! Structured editing for Stage routing, startup, intents and build profiles.
use super::*;

pub(super) fn pages(f: &Form) -> View {
    rows(f, "/src", "src", json!(""), |path, _| {
        group().child(view_row("page", entry(path.to_owned(), false, false)))
    })
}

pub(super) fn startup(f: &Form) -> View {
    fields(group(),"",&["configEntry"]).child(rows(f,"/startupTasks","startupTasks",
        json!({"name":"","srcEntry":"","dependencies":[],"runOnThread":"mainThread","waitOnMainThread":true,"excludeFromAutoStart":false}),
        |path,_|fields(group(),path,&["name","srcEntry","dependencies"])
            .child(view_row("runOnThread",picker(format!("{path}/runOnThread"),vec!["mainThread".into(),"taskPool".into()])))
            .child(fields(group(),path,&["waitOnMainThread","excludeFromAutoStart"]))
    ))
}

pub(super) fn intents(f: &Form) -> View {
    rows(
        f,
        "/insightIntents",
        "insightIntents",
        json!({"intentName":"","intentVersion":"1.0.0","domain":"app","srcEntry":"","uiAbility":{"ability":"","executeMode":["foreground"]},"inputParams":[],"outputParams":[]}),
        |path, item| {
            let mut body = fields(
                group(),
                path,
                &["intentName", "intentVersion", "domain", "srcEntry"],
            );
            for key in ["uiAbility", "uiExtension", "serviceExtension"] {
                let dest = format!("{path}/{key}");
                let update = dest.clone();
                body = body.child(view_row(
                    key,
                    labeled_checkbox(
                        || "".into(),
                        {
                            let read = dest.clone();
                            move || value_at(&read).is_object()
                        },
                        move |b| {
                            let value = if !b {
                                Value::Null
                            } else if key == "uiAbility" {
                                json!({"ability":"","executeMode":["foreground"]})
                            } else {
                                json!({"ability":""})
                            };
                            change(&update, value, true)
                        },
                    ),
                ));
                if item[key].is_object() {
                    body = body.child(fields(
                        group().pl_3(),
                        &dest,
                        if key == "uiAbility" {
                            &["ability", "executeMode"]
                        } else {
                            &["ability"]
                        },
                    ));
                }
            }
            for key in ["inputParams", "outputParams"] {
                body = body.child(rows(
                    f,
                    &format!("{path}/{key}"),
                    key,
                    json!({"name":"","type":"string"}),
                    |base, _| fields(group(), base, &["name", "type", "description", "required"]),
                ));
            }
            body
        },
    )
}

pub(super) fn hvigor(f: &Form) -> View {
    let mut body = fields(group(), "", &["modelVersion"])
        .child(header("execution"))
        .child(fields(
            group(),
            "/execution",
            &["daemon", "incremental", "parallel", "typeCheck"],
        ))
        .child(header("dependencies"));
    if let Some(deps) = f.data["dependencies"].as_object() {
        for key in deps.keys() {
            let read = key.clone();
            let update = key.clone();
            let remove = key.clone();
            body = body.child(
                view()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(text(key.clone()).flex_1().truncate().text_size(px(13.)))
                    .child(
                        text_field()
                            .w(px(180.))
                            .h(px(27.))
                            .test_id(&format!("manifest-dep-{key}"))
                            .value(move || {
                                value_at("/dependencies")[&read]
                                    .as_str()
                                    .unwrap_or_default()
                                    .to_owned()
                            })
                            .on_change(move |v: &str| {
                                let mut deps = value_at("/dependencies");
                                deps[&update] = json!(v);
                                change("/dependencies", deps, false);
                            }),
                    )
                    .child(secondary_button(tr("workbench.remove"), move || {
                        let mut deps = value_at("/dependencies");
                        if let Some(map) = deps.as_object_mut() {
                            map.remove(&remove);
                        }
                        change("/dependencies", deps, true);
                    })),
            );
        }
    }
    let name = signal(String::new());
    body.child(
        view()
            .flex_row()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                text_field()
                    .flex_1()
                    .h(px(27.))
                    .test_id("manifest-dependency-name")
                    .placeholder(crate::i18n::tr_string("project_wizard.dependency_name"))
                    .value(move || name.get())
                    .on_change(move |v: &str| name.set(v.to_owned())),
            )
            .child(
                secondary_button(tr("manifest.add"), move || {
                    let mut deps = value_at("/dependencies");
                    if deps.is_null() {
                        deps = json!({});
                    }
                    let key = name.get_untracked();
                    let key = key.trim();
                    if !deps.is_object() || key.is_empty() || deps.get(key).is_some() {
                        error(nsh_core::t!("project_wizard.invalid_dependency"));
                        return;
                    }
                    deps[key] = json!("");
                    change("/dependencies", deps, true);
                })
                .test_id("add/dependencies"),
            ),
    )
}

pub(super) fn build() -> View {
    fields(
        group().child(header("buildOption.sourceOption")),
        "/buildOption/sourceOption",
        &["workers"],
    )
    .child(header("buildOption.externalNativeOptions"))
    .child(fields(
        group(),
        "/buildOption/externalNativeOptions",
        &["path", "arguments", "cppFlags"],
    ))
    .child(header("buildOption.arkOptions.obfuscation"))
    .child(fields(
        group(),
        "/buildOption/arkOptions/obfuscation/ruleOptions",
        &["enable", "files"],
    ))
    .child(fields(
        group(),
        "/buildOption/arkOptions/obfuscation",
        &["consumerFiles"],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    fn show(kind: Kind, data: Value) {
        state().set(State {
            form: Some(Form {
                file: "profile.json".into(),
                source: "".into(),
                kind,
                data,
                catalog: Rc::new(ManifestCatalog::default()),
                section: 0,
                revision: 0,
                search: String::new(),
            }),
            error: String::new(),
        });
    }

    #[component]
    fn Profiles() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        show(Kind::MainPages, json!({"src":["pages/Index"]}));
        let revision = computed(|| {
            state().with(|s| {
                let f = s.form.as_ref().unwrap();
                (f.kind, f.revision)
            })
        });
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .child(secondary_button("Tasks", || {
                        show(Kind::Startup, json!({"startupTasks":[]}))
                    }))
                    .child(secondary_button("Build", || {
                        show(Kind::BuildOption, json!({}))
                    }))
                    .child(secondary_button("Hvigor", || {
                        show(Kind::Hvigor, json!({"modelVersion":"5.0.0"}))
                    }))
                    .child(secondary_button("Intents", || {
                        show(Kind::InsightIntent, json!({"insightIntents":[]}))
                    })),
            )
            .child(text(|| {
                state().with(|s| format!("draft {}", s.form.as_ref().unwrap().data))
            }))
            .child(dynamic(move || {
                revision.get();
                body(state().with_untracked(|s| s.form.clone().unwrap()))
            }))
    }

    #[test]
    fn profile_lists_thread_picker_and_nested_build_fields_edit_the_existing_draft()
    -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Profiles>());
        config.viewport = nsh_engine::Size::new(px(1100.), px(1100.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:add/src")?;
        app.press("id:add/src")?;
        app.type_text("id:manifest/src/1", "pages/Shop")?;
        app.wait_for(r#"draft {"src":["pages/Index","pages/Shop"]}"#)?;
        app.press("id:remove/src/0")?;
        app.wait_for(r#"draft {"src":["pages/Shop"]}"#)?;
        app.press("Tasks")?;
        app.press("id:add/startupTasks")?;
        app.press("id:manifest-picker-/startupTasks/0/runOnThread")?;
        app.press("taskPool")?;
        app.wait_for("taskPool")?;
        app.type_text("id:manifest/startupTasks/0/dependencies", "A, B")?;
        app.press("Build")?;
        app.type_text(
            "id:manifest/buildOption/sourceOption/workers",
            "./worker.ets",
        )?;
        app.wait_for(r#"draft {"buildOption":{"sourceOption":{"workers":["./worker.ets"]}}}"#)?;
        app.press("Hvigor")?;
        app.type_text("id:manifest-dependency-name", "@my/plugin")?;
        app.press("id:add/dependencies")?;
        app.type_text("id:manifest-dep-@my/plugin", "1.0.0")?;
        app.press("Intents")?;
        app.press("id:add/insightIntents")?;
        app.press("id:add/insightIntents/0/inputParams")?;
        app.type_text("id:manifest/insightIntents/0/inputParams/0/name", "query")?;
        app.wait_for("query")
    }
}
