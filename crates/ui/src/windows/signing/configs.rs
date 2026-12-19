use super::*;

fn changed() -> bool {
    state().with(|s| s.draft != s.original)
}

fn save(exit: bool) {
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
            store::apply_signing(&saved);
            if exit {
                close()
            } else {
                state().update(|s| {
                    s.original = saved.clone();
                    s.draft = saved
                });
                note("signing.saved");
            }
        },
    );
}

fn add() {
    let name = state().with_untracked(|s| s.field("signing.name").trim().to_owned());
    if name.is_empty() || state().with_untracked(|s| s.draft.configs.iter().any(|c| c.name == name))
    {
        error(nsh_core::t!("signing.unique"));
        return;
    }
    state().update(|s| {
        let product = s.field("product");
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
    });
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
                p.sign_on_build = false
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

fn modal() -> View {
    let dismiss = || {
        state().update(|s| {
            s.adding = false;
            s.message.clear()
        })
    };
    modal_backdrop(
        modal_shell(692.)
            .p_5()
            .gap_4()
            .child(
                row()
                    .justify_between()
                    .child(label("signing.add"))
                    .child(icon_button(
                        Lucide::X,
                        tr("modals.cancel"),
                        || false,
                        dismiss,
                    )),
            )
            .child(form_row(
                "signing.name",
                168.,
                input("signing.name", "", false),
            ))
            .child(form_row(
                "signing.bundle",
                168.,
                field_frame().child(
                    text(|| {
                        state().with(|s| {
                            SharedString::from(
                                s.draft
                                    .products
                                    .iter()
                                    .find(|p| p.name == s.field("product"))
                                    .map(|p| p.bundle.clone())
                                    .unwrap_or_default(),
                            )
                        })
                    })
                    .text_color(|| theme().foreground)
                    .text_size(px(13.)),
                ),
            ))
            .child(form_row(
                "signing.products",
                168.,
                values(
                    "signing.products",
                    products,
                    || state().with(|s| s.field("product")),
                    |v| {
                        state().update(|s| {
                            s.fields.insert("product", v);
                        })
                    },
                ),
            ))
            .child(
                row()
                    .child(status())
                    .child(secondary_button(tr("modals.cancel"), dismiss).min_w(px(82.)))
                    .child(
                        primary_button(tr("modals.ok"), add)
                            .test_id("confirm-signing-config")
                            .min_w(px(82.)),
                    ),
            ),
    )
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
                    || {
                        state().update(|s| {
                            s.adding = true;
                            s.message.clear();
                            s.fields.insert("signing.name", "".into());
                            s.fields.insert("product", s.draft.selected_product.clone());
                        })
                    },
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
                text("SHA256withECDSA")
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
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
                .child(link("signing.inspect", inspect)),
        )
        .child(dynamic(|| {
            state().with(|s| s.cert.clone()).map(certificate_details)
        }))
}

fn agc() -> View {
    view()
        .flex_col()
        .gap_3()
        .child(form_row(
            "signing.team",
            137.,
            input("signing.team", "", false),
        ))
        .child(form_row(
            "signing.bundle",
            137.,
            text(|| state().with(|s| SharedString::from(s.bundle())))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        ))
        .child(label("signing.managed"))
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
                        s.field("signing.team").trim().is_empty() || s.bundle().trim().is_empty()
                    })
            })
            .style_when(
                || !available() || store::selected_device_id().is_none(),
                |s| s.opacity(0.45),
            ),
        )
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
                .child(check(
                    "signing.auto",
                    || state().with(|s| s.automatic),
                    || state().update(|s| s.automatic = !s.automatic),
                ))
                .child(check(
                    "signing.on_build",
                    || bound() && state().with(|s| s.product().is_some_and(|p| p.sign_on_build)),
                    || {
                        state().update(|s| {
                            let name = s.draft.configs[s.config].name.clone();
                            if let Some(p) = s
                                .draft
                                .products
                                .iter_mut()
                                .find(|p| p.name == s.draft.selected_product)
                            {
                                p.sign_on_build =
                                    p.config.as_ref() != Some(&name) || !p.sign_on_build;
                                p.config = Some(name);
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
                        s.bind((!assigned).then(|| s.draft.configs[s.config].name.clone()))
                    });
                })),
        )
        .child(
            row()
                .child(label("signing.sign"))
                .child(view().h(px(1.)).flex_1().bg(|| theme().border)),
        )
        .child(when(|| state().with(|s| s.automatic), agc).otherwise(manual))
}

pub(super) fn body() -> AnyElement {
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .relative()
        .flex_col()
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .flex_row()
                .child(
                    view()
                        .w(px(168.))
                        .p_2()
                        .border_r_1()
                        .border_color(|| theme().border)
                        .child(entry(nsh_core::t!("signing.project"), None)),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_col()
                        .child(
                            row()
                                .h(px(36.))
                                .pl_4()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .child(
                                    view()
                                        .h_full()
                                        .justify_center()
                                        .px_2()
                                        .border_b(px(2.))
                                        .border_color(|| theme().ring)
                                        .child(label("signing.configs")),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.))
                                .flex_row()
                                .child(list())
                                .child(
                                    scroll().flex_1().min_h(px(0.)).min_w(px(0.)).child(
                                        view().flex_col().w_full().px_5().py_3().child(
                                            when(
                                                || state().with(|s| !s.draft.configs.is_empty()),
                                                editor,
                                            )
                                            .otherwise(|| {
                                                view()
                                                    .flex_col()
                                                    .items_center()
                                                    .py_5()
                                                    .gap_4()
                                                    .child(label("signing.empty"))
                                                    .child(secondary_button(
                                                        tr("signing.debug"),
                                                        generate,
                                                    ))
                                            }),
                                        ),
                                    ),
                                ),
                        ),
                ),
        )
        .child(
            footer()
                .child(status())
                .child(cancel())
                .child(
                    secondary_button(tr("settings.apply"), || save(false))
                        .min_w(px(82.))
                        .disabled(|| !changed())
                        .style_when(|| !changed(), |s| s.opacity(0.45)),
                )
                .child(primary_button(tr("modals.ok"), || save(true)).min_w(px(82.))),
        )
        .child(when(|| state().with(|s| s.adding), modal))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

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
