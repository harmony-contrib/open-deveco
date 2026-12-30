use super::*;

pub(super) fn changed() -> bool {
    state().with(|s| s.draft != s.original)
}

pub(super) fn save(exit: bool) {
    if !changed() {
        if exit {
            close()
        }
        return;
    }
    let (root, draft) = state().with_untracked(|s| (s.root.clone(), s.draft.clone()));
    run(
        move |p| p.save(&root, &draft),
        move |saved| {
            let root = state().with_untracked(|s| s.root.clone());
            store::files_written(&[root.join("build-profile.json5")]);
            if let Ok(project) = app_services().project.detect_project(&root) {
                store::refresh_structure(project);
            }
            store::apply_signing(&saved);
            if exit {
                close()
            } else {
                state().update(|s| {
                    s.original = saved.clone();
                    s.draft = saved
                });
                structure::load(&store::current_project_root());
            }
        },
    );
}

fn product_for_bundle(draft: &SigningSettings, bundle: &str) -> String {
    // Several products can share one bundle. Keep the active product when
    // possible, then prefer an unassigned one over replacing a binding.
    draft
        .products
        .iter()
        .filter(|p| !p.name.trim().is_empty() && !p.bundle.trim().is_empty() && p.bundle == bundle)
        .min_by_key(|p| (p.name != draft.selected_product, p.config.is_some()))
        .map(|p| p.name.clone())
        .unwrap_or_default()
}

fn add(s: &mut Session, product: String, name: String) {
    s.select(product);
    s.draft.configs.push(SigningConfig {
        name: name.clone(),
        sign_alg: Some("SHA256withECDSA".into()),
        material_type: Some("HarmonyOS".into()),
        ..Default::default()
    });
    s.change_config(s.draft.configs.len() - 1);
    s.bind(Some(name));
    s.adding = false;
}

fn remove() {
    state().update(|s| {
        if s.config >= s.draft.configs.len() {
            return;
        }
        let old = s.draft.configs.remove(s.config);
        for p in &mut s.draft.products {
            if p.config.as_ref() == Some(&old.name) {
                p.config = None;
                p.sign_on_build = false;
                s.structure.bind(p);
            }
        }
        s.change_config(s.config.min(s.draft.configs.len().saturating_sub(1)));
    });
}

fn bind_new(c: SigningConfig) {
    state().update(|s| {
        let name = c.name.clone();
        if let Some(index) = s.draft.configs.iter().position(|old| old.name == name) {
            s.config = index;
            s.draft.configs[index] = c;
        } else {
            s.config = s.draft.configs.len();
            s.draft.configs.push(c);
        }
        s.bind(Some(name));
        s.change_config(s.config);
    });
    inspect();
}

// Fill a new draft, but never replace a populated signing identity. Other
// products may still depend on it, particularly when adding debug signing.
fn debug_name(s: &Session) -> String {
    if let Some(c) = s.draft.configs.get(s.config)
        && c.store_file.is_none()
        && c.certpath.is_none()
        && c.profile.is_none()
    {
        return c.name.clone();
    }
    let product = &s.draft.selected_product;
    let mut name = product.clone();
    let mut suffix = 0;
    while s.draft.configs.iter().any(|c| c.name == name) {
        suffix += 1;
        name = if suffix == 1 {
            format!("{product}-debug")
        } else {
            format!("{product}-debug-{suffix}")
        };
    }
    name
}

fn generate() {
    let (name, bundle) = state().with_untracked(|s| (debug_name(s), s.bundle()));
    run(move |p| p.generate_debug(&name, &bundle), bind_new);
}

fn inspect() {
    let path = state().with_untracked(|s| {
        s.draft
            .configs
            .get(s.config)
            .and_then(|c| c.certpath.clone())
    });
    if let Some(path) = path {
        run(
            move |p| p.certificate(&path),
            |cert| state().update(|s| s.cert = Some(cert)),
        );
    } else {
        error(nsh_core::t!("signing.choose_cert"))
    }
}

fn products() -> Vec<String> {
    state().with(|s| s.draft.products.iter().map(|p| p.name.clone()).collect())
}

fn bundle_options() -> Vec<String> {
    state().with(|s| {
        let mut bundles = Vec::new();
        for product in &s.draft.products {
            if !product.bundle.trim().is_empty() && !bundles.contains(&product.bundle) {
                bundles.push(product.bundle.clone());
            }
        }
        bundles
    })
}

fn config_row(key: &'static str, required: bool, content: impl IntoElement) -> View {
    row()
        .w_full()
        .h(px(30.))
        .child(
            row()
                .w(relative(0.42))
                .gap_1()
                .child(
                    text(if required { "*" } else { "" })
                        .w(px(8.))
                        .text_color(|| theme().destructive),
                )
                .child(label(key)),
        )
        .child(view().flex_1().min_w(px(0.)).child(content))
}

pub(super) fn modal() -> impl IntoElement {
    // Keep input, selection and validation local until OK. Cancelling must
    // leave the parent editor's selection, bindings and messages untouched.
    let name = signal(String::new());
    let invalid = signal(false);
    let bundle = signal(state().with_untracked(Session::bundle));
    let product = computed(move || state().with(|s| product_for_bundle(&s.draft, &bundle.get())));
    let dismiss = || state().update(|s| s.adding = false);
    let confirm = move || {
        let name = name.get().trim().to_owned();
        if name.is_empty()
            || state().with_untracked(|s| s.draft.configs.iter().any(|c| c.name == name))
        {
            invalid.set(true);
            return;
        }
        let product = product.get();
        if !product.is_empty() {
            state().update(|s| add(s, product, name));
        }
    };
    // A bundle menu gets Escape first, then this form, then Project Structure.
    crate::modals::dismiss_on_escape(dismiss);
    let header = row()
        .w_full()
        .px_2()
        .h(px(30.))
        .border_b_1()
        .border_color(|| theme().border)
        .child(lucide_icon(Lucide::ShieldCheck, 16., || {
            color(theme().ring)
        }))
        .child(
            text(tr("signing.add"))
                .flex_1()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(icon_button(
            Lucide::X,
            tr("modals.cancel"),
            || false,
            dismiss,
        ));
    let fields = view()
        .w_full()
        .flex_1()
        .flex_col()
        .justify_center()
        .px_5()
        .gap_3()
        .child(config_row(
            "signing.name",
            true,
            field(
                "signing.name",
                "",
                false,
                move || name.get(),
                move |v| {
                    name.set(v);
                    invalid.set(false);
                },
            ),
        ))
        .child(config_row(
            "signing.bundle",
            true,
            when(
                || bundle_options().is_empty(),
                || empty_choice("signing.bundle", "signing.empty-bundle"),
            )
            .otherwise(move || {
                values(
                    "signing.bundle",
                    bundle_options,
                    move || bundle.get(),
                    move |v| bundle.set(v),
                )
            }),
        ))
        .child(config_row(
            "signing.products",
            false,
            text(move || SharedString::from(product.get()))
                .test_id("signing.product")
                .pl_2()
                .truncate()
                .text_color(|| theme().foreground)
                .text_size(px(13.)),
        ));
    let actions = row()
        .w_full()
        .px_4()
        .pb_3()
        .child(view().flex_1().min_w(px(0.)).child(when(
            move || invalid.get() || product.get().is_empty(),
            move || {
                text(move || {
                    tr(if product.get().is_empty() {
                        "signing.bundle_required"
                    } else {
                        "signing.unique"
                    })()
                })
                .test_id("signing.add-error")
                .text_size(px(12.))
                .text_color(|| theme().destructive)
            },
        )))
        .child(secondary_button(tr("modals.cancel"), dismiss).min_w(px(84.)))
        .child(
            primary_button(tr("modals.ok"), confirm)
                .test_id("confirm-signing-config")
                .min_w(px(84.))
                .disabled(move || product.get().is_empty()),
        );
    // A sibling backdrop receives only presses outside the form.
    let form = crate::controls::modal_surface(120)
        .top(px(34.))
        .pb(px(54.))
        .child(
            view()
                .absolute()
                .inset_0()
                .test_id("signing.backdrop")
                .label(tr("modals.cancel"))
                .on_press(dismiss),
        )
        .child(
            modal_shell(692.)
                .h(px(260.))
                .p_0()
                .gap_0()
                .rounded(px(10.))
                .child(header)
                .child(fields)
                .child(actions),
        );
    nsh_base::dialog()
        .label(tr("signing.add"))
        .close_on_escape(false)
        .on_cancel(dismiss)
        .child(form)
}

fn entry(name: String, index: Option<usize>) -> impl IntoElement {
    let selected = move || index.is_none_or(|i| state().with(|s| s.config == i));
    button()
        .h(px(30.))
        .w_full()
        .items_center()
        .flex_row()
        .px_3()
        .rounded(px(4.))
        .selected(selected)
        .on_press(move || {
            if let Some(i) = index {
                state().update(|s| s.change_config(i))
            }
        })
        .style_when(selected, |b| b.bg(|| theme().primary))
        .hover(move |s| {
            s.bg(move || {
                if selected() {
                    theme().primary
                } else {
                    item_background(false, true)
                }
            })
        })
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(name)
                .truncate()
                .text_size(px(14.))
                .text_color(move || {
                    if selected() {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

fn list() -> View {
    let names = computed(|| {
        state().with(|s| {
            s.draft
                .configs
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
    });
    view()
        .w(px(168.))
        .flex_shrink_0()
        .flex_col()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            row()
                .h(px(34.))
                .px_2()
                .gap_1()
                .child(icon_button(
                    Lucide::Plus,
                    tr("signing.add"),
                    || false,
                    || state().update(|s| s.adding = true),
                ))
                .child(
                    icon_button(Lucide::Minus, tr("signing.remove"), || false, remove)
                        .disabled(move || names.get().is_empty()),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .child(view().w_full().px_2().flex_col().child(dynamic(move || {
                    names
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(i, n)| entry(n, Some(i)).into_element())
                        .collect::<Vec<_>>()
                }))),
        )
}

fn material(
    key: &'static str,
    ext: &'static str,
    secret: bool,
    get: fn(&SigningConfig) -> Option<String>,
    set: fn(&mut SigningConfig, Option<String>),
) -> View {
    form_row(
        key,
        137.,
        field(
            key,
            ext,
            secret,
            move || {
                state().with(|s| {
                    s.draft
                        .configs
                        .get(s.config)
                        .and_then(get)
                        .unwrap_or_default()
                })
            },
            move |v| {
                state().update(|s| {
                    if let Some(c) = s.draft.configs.get_mut(s.config) {
                        set(c, (!v.is_empty()).then_some(v));
                    }
                    s.cert = None;
                    s.message.clear();
                })
            },
        ),
    )
}
fn manual() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(material(
            "signing.store",
            "p12",
            false,
            |c| c.store_file.as_ref().map(|p| p.display().to_string()),
            |c, v| c.store_file = v.map(Into::into),
        ))
        .child(material(
            "signing.password",
            "",
            true,
            |c| c.store_password.clone(),
            |c, v| c.store_password = v,
        ))
        .child(material(
            "signing.alias",
            "",
            false,
            |c| c.key_alias.clone(),
            |c, v| c.key_alias = v,
        ))
        .child(material(
            "signing.key_password",
            "",
            true,
            |c| c.key_password.clone(),
            |c, v| c.key_password = v,
        ))
        .child(form_row(
            "signing.alg",
            137.,
            field_frame().child(
                text(|| {
                    state().with(|s| {
                        s.draft
                            .configs
                            .get(s.config)
                            .and_then(|c| c.sign_alg.clone())
                            .unwrap_or_else(|| "—".into())
                    })
                })
                .test_id("signing.algorithm")
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
            ),
        ))
        .child(material(
            "signing.profile",
            "p7b",
            false,
            |c| c.profile.as_ref().map(|p| p.display().to_string()),
            |c, v| c.profile = v.map(Into::into),
        ))
        .child(material(
            "signing.cert",
            "cer",
            false,
            |c| c.certpath.as_ref().map(|p| p.display().to_string()),
            |c, v| c.certpath = v.map(Into::into),
        ))
        .child(
            row()
                .gap_4()
                .child(link("signing.debug", generate))
                .child(link("signing.wizard", open_wizard))
                .child(link("signing.inspect", inspect)),
        )
        .child(dynamic(|| {
            state().with(|s| s.cert.clone()).map(certificate_details)
        }))
}

fn load_remote_teams() {
    if !available() {
        return;
    }
    let Some(id) = state().with(|s| (s.automatic && !s.teams_loaded).then_some(s.id)) else {
        return;
    };
    state().update(|s| s.teams_loaded = true);
    let service = app_services().build;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                service
                    .signing_provider()
                    .and_then(|p| p.remote())
                    .map(|r| r.list_teams())
                    .transpose()
                    .map(|opt| opt.unwrap_or_default())
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            match result {
                Ok(teams) => {
                    if state().with_untracked(|s| s.id == id) {
                        let first_id = teams.first().map(|t| t.id.clone());
                        state().update(|s| {
                            if let Some(first) = first_id
                                && s.field("signing.team").trim().is_empty()
                            {
                                s.fields.insert("signing.team", first);
                            }
                            s.teams = teams;
                        });
                    }
                }
                Err(err) => log::debug!("AGC team directory unavailable: {err}"),
            }
        });
    });
}

fn load_remote_apps() {
    if !available() {
        return;
    }
    let Some((id, team, bundles)) = state().with(|s| {
        if !s.automatic || !s.link_app {
            return None;
        }
        let team = s.field("signing.team");
        let team = team.trim().to_owned();
        if team.is_empty() || s.apps_team == team {
            return None;
        }
        let bundles = s
            .draft
            .products
            .iter()
            .map(|p| p.bundle.trim().to_owned())
            .filter(|b| !b.is_empty())
            .collect::<Vec<_>>();
        Some((s.id, team, bundles))
    }) else {
        return;
    };
    let req_team = team.clone();
    state().update(|s| s.apps_team = req_team.clone());
    let service = app_services().build;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                service
                    .signing_provider()
                    .and_then(|p| p.remote())
                    .map(|r| r.list_apps(&team, &bundles))
                    .transpose()
                    .map(|opt| opt.unwrap_or_default())
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            match result {
                Ok(apps) => {
                    if state().with_untracked(|s| s.id == id && s.apps_team == req_team) {
                        state().update(|s| s.registered_apps = apps);
                    }
                }
                Err(err) => log::debug!("AGC app lookup unavailable: {err}"),
            }
        });
    });
}

fn help_badge(hint_key: &'static str) -> View {
    view()
        .w(px(16.))
        .h(px(16.))
        .rounded_full()
        .border_1()
        .border_color(|| theme().border)
        .items_center()
        .justify_center()
        .label(tr(hint_key))
        .on_press(move || {
            let message = nsh_core::t!(hint_key);
            state().update(|s| {
                s.message = message;
                s.failed = false;
            });
        })
        .child(
            text("?")
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        )
}

fn readonly_material_row(key: &'static str, value: impl Fn() -> String + 'static) -> View {
    form_row(
        key,
        137.,
        field_frame().opacity(0.65).child(
            text(move || SharedString::from(value()))
                .truncate()
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        ),
    )
}

fn readonly_materials() -> View {
    let masked = |get: fn(&SigningConfig) -> Option<String>| {
        move || {
            state().with(|s| {
                s.draft
                    .configs
                    .get(s.config)
                    .and_then(get)
                    .filter(|v| !v.is_empty())
                    .map(|_| "••••••••••".to_owned())
                    .unwrap_or_default()
            })
        }
    };
    let text_val = |get: fn(&SigningConfig) -> Option<String>| {
        move || {
            state().with(|s| {
                s.draft
                    .configs
                    .get(s.config)
                    .and_then(get)
                    .unwrap_or_default()
            })
        }
    };
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .pt_1()
        .child(
            row()
                .child(label("signing.sign"))
                .child(view().h(px(1.)).flex_1().bg(|| theme().border)),
        )
        .child(readonly_material_row(
            "signing.store",
            text_val(|c| c.store_file.as_ref().map(|p| p.display().to_string())),
        ))
        .child(readonly_material_row(
            "signing.password",
            masked(|c| c.store_password.clone()),
        ))
        .child(readonly_material_row(
            "signing.alias",
            text_val(|c| c.key_alias.clone()),
        ))
        .child(readonly_material_row(
            "signing.key_password",
            masked(|c| c.key_password.clone()),
        ))
        .child(readonly_material_row(
            "signing.alg",
            text_val(|c| c.sign_alg.clone()),
        ))
        .child(readonly_material_row(
            "signing.profile",
            text_val(|c| c.profile.as_ref().map(|p| p.display().to_string())),
        ))
        .child(readonly_material_row(
            "signing.cert",
            text_val(|c| c.certpath.as_ref().map(|p| p.display().to_string())),
        ))
}

fn agc() -> View {
    view()
        .flex_col()
        .gap_3()
        .child(form_row(
            "signing.team",
            137.,
            when(
                || state().with(|s| !s.teams.is_empty()),
                || {
                    values(
                        "signing.team",
                        || state().with(|s| s.teams.iter().map(|t| t.name.clone()).collect()),
                        || {
                            state().with(|s| {
                                let current = s.field("signing.team");
                                s.teams
                                    .iter()
                                    .find(|t| t.id == current || t.name == current)
                                    .map(|t| t.name.clone())
                                    .unwrap_or(current)
                            })
                        },
                        |selected_name| {
                            state().update(|s| {
                                let id = s
                                    .teams
                                    .iter()
                                    .find(|t| t.name == selected_name)
                                    .map(|t| t.id.clone())
                                    .unwrap_or(selected_name);
                                s.fields.insert("signing.team", id);
                                s.apps_team.clear();
                                s.registered_apps.clear();
                            });
                        },
                    )
                },
            )
            .otherwise(|| input("signing.team", "", false)),
        ))
        .child(form_row(
            "signing.bundle",
            137.,
            view()
                .flex_col()
                .gap_1()
                .child(
                    when(
                        || state().with(|s| s.link_app && !s.registered_apps.is_empty()),
                        || {
                            values(
                                "signing.bundle",
                                || {
                                    state().with(|s| {
                                        s.registered_apps.iter().map(|a| a.bundle.clone()).collect()
                                    })
                                },
                                || state().with(Session::bundle),
                                |bundle| {
                                    state().update(|s| {
                                        let product = product_for_bundle(&s.draft, &bundle);
                                        if !product.is_empty() {
                                            s.select(product);
                                        }
                                    });
                                },
                            )
                        },
                    )
                    .otherwise(|| {
                        text(|| state().with(|s| SharedString::from(s.bundle())))
                            .text_size(px(13.))
                            .text_color(|| theme().foreground)
                    }),
                )
                .child(when(
                    || {
                        state().with(|s| {
                            s.link_app
                                && !s.apps_team.is_empty()
                                && !s.registered_apps.is_empty()
                                && !s.registered_apps.iter().any(|a| a.bundle == s.bundle())
                        })
                    },
                    || {
                        text(tr("signing.unregistered_hint"))
                            .text_size(px(11.5))
                            .text_color(|| theme().destructive)
                    },
                )),
        ))
        .child(
            row()
                .gap_2()
                .items_center()
                .child(label("signing.managed"))
                .child(help_badge("signing.managed_hint")),
        )
        .child(when(
            || {
                state().with(|s| {
                    s.draft
                        .configs
                        .get(s.config)
                        .is_some_and(is_auto_debug_signing)
                })
            },
            || label("signing.auto_debug_source"),
        ))
        .child(when(
            || state().with(|s| !s.link_app),
            || {
                text(tr("signing.link_app_required"))
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
        .child(when(available, || {
            view()
                .flex_col()
                .gap_1()
                .child(
                    text(store::device_summary)
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
                .child(label("hvigor.device_consent"))
        }))
        .child(when(|| !available(), || label("signing.agc")))
        .child(
            secondary_button(tr("signing.request"), || {
                let Some(device) = store::selected_device_id() else {
                    error(nsh_core::t!("status.no_device"));
                    return;
                };
                let (team, bundle, name, cancelled, product) = state().with_untracked(|s| {
                    (
                        s.field("signing.team"),
                        s.bundle(),
                        debug_name(s),
                        s.cancelled.clone(),
                        s.draft.selected_product.clone(),
                    )
                });
                let devices = app_services().device;
                run(
                    move |provider| {
                        let udid = devices.signing_udid(&device)?;
                        provider
                            .remote()
                            .ok_or(open_deveco_core::CoreError::NotImplemented(
                                "AGC RemoteSigner",
                            ))?
                            .provision_debug(&team, &bundle, &name, &udid, &cancelled)
                    },
                    move |config| {
                        if state().with_untracked(|s| s.draft.selected_product == product) {
                            bind_new(config);
                        } else {
                            error(nsh_core::t!("hvigor.changed"))
                        }
                    },
                );
            })
            .disabled(|| {
                !available()
                    || store::selected_device_id().is_none()
                    || state().with(|s| {
                        !s.link_app
                            || s.field("signing.team").trim().is_empty()
                            || s.bundle().trim().is_empty()
                    })
            })
            .style_when(
                || {
                    !available()
                        || store::selected_device_id().is_none()
                        || state().with(|s| !s.link_app)
                },
                |s| s.opacity(0.45),
            ),
        )
        .child(readonly_materials())
}

fn certificate_key(path: &std::path::Path) -> String {
    path.display().to_string()
}
fn load_selected_certificate() {
    let Some((id, path)) = state().with(|s| {
        let path = s.draft.configs.get(s.config)?.certpath.clone()?;
        let key = certificate_key(&path);
        if s.certs.contains_key(&key) {
            return None;
        }
        Some((s.id, path))
    }) else {
        return;
    };
    let key = certificate_key(&path);
    let service = app_services().build;
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let result = blocking(move || {
                service
                    .signing_provider()
                    .map(|provider| provider.certificate(&path))
                    .transpose()
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if let Ok(Some(cert)) = result
                && state().with_untracked(|s| s.id == id)
            {
                state().update(|s| {
                    s.certs.insert(key, cert);
                });
            }
        });
    });
}
fn certificate_cards() -> View {
    let cards = state().with(|s| {
        s.draft
            .configs
            .iter()
            .filter_map(|config| {
                let path = config.certpath.as_ref()?;
                let cert = s.certs.get(&certificate_key(path))?.clone();
                Some((config.name.clone(), cert))
            })
            .collect::<Vec<_>>()
    });
    if cards.is_empty() {
        return view();
    }
    let mut list = view().w_full().flex_col().gap_2().pt_2();
    for (name, cert) in cards {
        let valid = cert.valid_now;
        let card_id = format!("signing.cert-card.{name}");
        let status_id = format!("signing.cert-status.{name}");
        let fingerprint_id = format!("signing.cert-fingerprint.{name}");
        let subject = cert.subject.clone();
        let fingerprint = cert.sha256.replace(':', ":\u{200b}");
        let until = format!("{}   {}", nsh_core::t!("signing.until"), cert.valid_until);
        list = list.child(
            view()
                .test_id(&card_id)
                .w_full()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(move || {
                    if valid {
                        theme().border
                    } else {
                        theme().destructive
                    }
                })
                .bg(|| theme().background)
                .child(
                    row()
                        .w_full()
                        .gap_1p5()
                        .child(lucide_icon(Lucide::ShieldCheck, 15., move || {
                            color(if valid {
                                crate::theme::success()
                            } else {
                                theme().destructive
                            })
                        }))
                        .child(
                            text(name)
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(move || {
                                tr(if valid {
                                    "signing.cert_valid"
                                } else {
                                    "signing.cert_invalid"
                                })()
                            })
                            .test_id(&status_id)
                            .text_size(px(11.))
                            .text_color(move || {
                                if valid {
                                    crate::theme::success()
                                } else {
                                    theme().destructive
                                }
                            }),
                        ),
                )
                .child(
                    text(subject)
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(fingerprint)
                        .test_id(&fingerprint_id)
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(text(until).text_size(px(11.5)).text_color(move || {
                    if valid {
                        theme().muted_foreground
                    } else {
                        theme().destructive
                    }
                })),
        );
    }
    list
}
fn bound() -> bool {
    state().with(|s| {
        s.draft
            .configs
            .get(s.config)
            .is_some_and(|c| s.product().and_then(|p| p.config.as_ref()) == Some(&c.name))
    })
}

fn editor() -> View {
    view()
        .flex_col()
        .w_full()
        .gap_3()
        .child(
            row()
                .gap_4()
                .items_center()
                .child(check(
                    "signing.auto",
                    || state().with(|s| s.automatic),
                    || {
                        state().update(|s| {
                            s.automatic = !s.automatic;
                            if s.automatic {
                                s.link_app = true;
                            }
                        });
                    },
                ))
                .child(when(
                    || state().with(|s| s.automatic),
                    || {
                        row()
                            .gap_1p5()
                            .items_center()
                            .child(check(
                                "signing.link_app",
                                || state().with(|s| s.link_app),
                                || state().update(|s| s.link_app = !s.link_app),
                            ))
                            .child(help_badge("signing.link_app_hint"))
                    },
                ))
                .child(check(
                    "signing.on_build",
                    || bound() && state().with(|s| s.product().is_some_and(|p| p.sign_on_build)),
                    || {
                        state().update(|s| {
                            let Some(name) = s.draft.configs.get(s.config).map(|c| c.name.clone())
                            else {
                                return;
                            };
                            if let Some(p) = s
                                .draft
                                .products
                                .iter_mut()
                                .find(|p| p.name == s.draft.selected_product)
                            {
                                p.sign_on_build =
                                    p.config.as_ref() != Some(&name) || !p.sign_on_build;
                                p.config = Some(name);
                                s.structure.bind(p);
                            }
                        })
                    },
                )),
        )
        .child(
            row()
                .child(label("signing.products"))
                .child(view().flex_1().child(values(
                    "signing.products",
                    products,
                    || state().with(|s| s.draft.selected_product.clone()),
                    |name| state().update(|s| s.select(name)),
                )))
                .child(check("signing.assign", bound, || {
                    let assigned = bound();
                    state().update(|s| {
                        if let Some(c) = s.draft.configs.get(s.config) {
                            s.bind((!assigned).then(|| c.name.clone()))
                        }
                    });
                })),
        )
        .child(
            row()
                .child(label("signing.sign"))
                .child(view().h(px(1.)).flex_1().bg(|| theme().border)),
        )
        .child(when(
            || state().with(|s| s.draft.configs.get(s.config).is_some_and(is_remote_signing)),
            || label("signing.remote_source"),
        ))
        .child(when(|| state().with(|s| s.automatic), agc).otherwise(manual))
}

pub(super) fn pane() -> View {
    effect(load_selected_certificate);
    effect(load_remote_teams);
    effect(load_remote_apps);
    view()
        .flex_1()
        .min_h(px(0.))
        .flex_row()
        .child(list())
        .child(
            scroll().flex_1().min_h(px(0.)).min_w(px(0.)).child(
                view()
                    .flex_col()
                    .w_full()
                    .px_5()
                    .py_3()
                    .child(
                        when(|| state().with(|s| !s.draft.configs.is_empty()), editor).otherwise(
                            || {
                                view()
                                    .flex_col()
                                    .items_center()
                                    .py_5()
                                    .gap_4()
                                    .child(label("signing.empty"))
                                    .child(
                                        row()
                                            .gap_3()
                                            .child(secondary_button(tr("signing.debug"), generate))
                                            .child(secondary_button(
                                                tr("signing.wizard"),
                                                open_wizard,
                                            )),
                                    )
                            },
                        ),
                    )
                    .child(certificate_cards()),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_bundle_only_binds_the_active_product() {
        use open_deveco_core::ProductSigning;

        let mut session = Session::default();
        session.draft.selected_product = "dev".into();
        let bundle = "org.example.shared";
        let release = ProductSigning {
            name: "release".into(),
            bundle: bundle.into(),
            config: Some("distribution".into()),
            sign_on_build: true,
        };
        session.draft.products = vec![
            release.clone(),
            ProductSigning {
                name: "dev".into(),
                bundle: bundle.into(),
                ..Default::default()
            },
        ];
        let product = product_for_bundle(&session.draft, bundle);
        assert_eq!(product, "dev");
        add(&mut session, product, "debug".into());
        assert_eq!(session.draft.products[0], release);
        assert_eq!(session.draft.products[1].config.as_deref(), Some("debug"));
        session.draft.selected_product = "release".into();
        assert_eq!(product_for_bundle(&session.draft, bundle), "release");
    }

    #[test]
    fn debug_generation_preserves_existing_release_material() {
        let mut session = Session::default();
        session.draft.selected_product = "prod".into();
        assert_eq!(debug_name(&session), "prod");
        let release = SigningConfig {
            name: "prod".into(),
            store_file: Some("release.p12".into()),
            ..Default::default()
        };
        session.draft.configs.push(release);
        assert_eq!(debug_name(&session), "prod-debug");
    }
}
