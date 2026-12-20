//! Project Structure edits a snapshot. Signing owns its own material and
//! refreshes the shared build profile after a successful write.
use super::*;
use crate::controls::button;
use crate::controls::{config_menu, item_background, labeled_checkbox};
use nsh_base::{h_resizable, resizable_panel};
use open_deveco_core::{
    ModuleTargetInfo, ProductInfo, ProjectStructureSnapshot as Snapshot, StructureModule,
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Basic,
    Products,
    Modes,
    Dependencies,
    Signing,
    Module,
    ModuleDependencies,
}
use Tab::*;

impl Tab {
    fn modules(self) -> bool {
        matches!(self, Module | ModuleDependencies)
    }
    fn label(self) -> &'static str {
        match self {
            Basic | Module => "structure.basic",
            Products => "structure.products",
            Modes => "structure.modes",
            Dependencies | ModuleDependencies => "structure.deps",
            Signing => "signing.configs",
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Editor {
    tab: Tab,
    scope: usize,
    versions: Vec<String>,
    module: usize,
    product: usize,
    draft: Snapshot,
    original: Snapshot,
}

fn get<T>(f: impl FnOnce(&Editor) -> T) -> T {
    state().with(|s| f(&s.structure))
}
fn edit(f: impl FnOnce(&mut Editor)) {
    state().update(|s| {
        if !s.busy {
            s.message.clear();
            f(&mut s.structure);
        }
    });
}
fn tab() -> Tab {
    get(|s| s.tab)
}
fn changed() -> bool {
    get(|s| s.draft != s.original)
}
fn dirty() -> bool {
    changed() || configs::changed()
}
fn select(next: Tab) {
    edit(|s| s.tab = next)
}

impl Editor {
    fn reset(&mut self, draft: Snapshot) {
        self.module = self.module.min(draft.modules.len().saturating_sub(1));
        self.product = self.product.min(draft.products.len().saturating_sub(1));
        self.original = draft.clone();
        self.draft = draft;
    }
    fn product(&self) -> Option<&ProductInfo> {
        self.draft.products.get(self.product)
    }
    fn module(&self) -> Option<&StructureModule> {
        self.draft.modules.get(self.module)
    }
    fn rename_product(&mut self, name: String) {
        let previous = std::mem::replace(&mut self.draft.products[self.product].name, name.clone());
        for t in self.draft.modules.iter_mut().flat_map(|m| &mut m.targets) {
            for p in &mut t.apply_to_products {
                if *p == previous {
                    p.clone_from(&name);
                }
            }
        }
    }
    fn rename_module(&mut self, name: String) {
        let previous = std::mem::replace(&mut self.draft.modules[self.module].name, name.clone());
        for m in &mut self.draft.modules {
            for dep in &mut m.dependencies {
                if *dep == previous {
                    dep.clone_from(&name);
                }
            }
        }
    }
    fn remove_module(&mut self) {
        let m = self.draft.modules.remove(self.module);
        self.module = self.module.saturating_sub(1);
        for other in &mut self.draft.modules {
            other.dependencies.retain(|n| *n != m.name);
        }
    }
}

pub(super) fn load(root: &std::path::Path) {
    match app_services().project.project_structure(root) {
        Ok(d) => {
            let active = store::active_product();
            let versions = store::current_toolchain()
                .sdk_path
                .map(|path| {
                    app_services()
                        .project
                        .project_sdk_versions(std::path::Path::new(&path))
                        .into_iter()
                        .map(|v| v.version)
                        .collect()
                })
                .unwrap_or_default();
            edit(|s| {
                s.versions = versions;
                s.product = d
                    .products
                    .iter()
                    .position(|p| p.name == active)
                    .unwrap_or(0);
                s.reset(d);
            });
        }
        Err(e) => error(e.to_string()),
    }
}

fn save(exit: bool) {
    if busy() {
        return;
    }
    if !dirty() {
        if exit {
            close();
        }
        return;
    }
    if store::dirty_structure_files() {
        error(nsh_core::t!("structure.dirty"));
        return;
    }
    if !changed() && configs::changed() {
        configs::save(exit);
        return;
    }
    let save_signing_after = configs::changed();
    let (id, root, draft) =
        state().with_untracked(|s| (s.id, s.root.clone(), s.structure.draft.clone()));
    let project = app_services().project;
    state().update(|s| {
        s.busy = true;
        s.message.clear()
    });
    crate::plugins::background_task(
        move |_| {
            let saved = project
                .save_project_structure(&root, &draft)
                .map_err(|e| e.to_string())?;
            let detected = project.detect_project(&root).map_err(|e| e.to_string());
            Ok((root, saved, detected))
        },
        move |result| {
            let current = state().with_untracked(|s| s.id == id);
            if current {
                state().update(|s| s.busy = false);
            }
            match result {
                Ok((root, saved, detected)) => {
                    if root != store::current_project_root() {
                        return;
                    }
                    if let Ok(project) = detected.as_ref() {
                        store::refresh_structure(project.clone());
                    }
                    if !current {
                        return;
                    }
                    edit(|s| s.reset(saved));
                    if save_signing_after {
                        let (prev_configs, prev_products, prev_selected) =
                            state().with_untracked(|s| {
                                (
                                    s.draft.configs.clone(),
                                    s.draft.products.clone(),
                                    s.draft.selected_product.clone(),
                                )
                            });
                        load_signing(&root);
                        state().update(|s| {
                            s.draft.configs = prev_configs;
                            if s.draft.products.iter().any(|p| p.name == prev_selected) {
                                s.draft.selected_product = prev_selected;
                            }
                            for p in &mut s.draft.products {
                                if let Some(old) = prev_products.iter().find(|o| o.name == p.name) {
                                    p.config = old.config.clone();
                                    p.sign_on_build = old.sign_on_build;
                                }
                            }
                        });
                        configs::save(exit);
                        return;
                    }
                    load_signing(&root);
                    let settings = state().with_untracked(|s| s.original.clone());
                    store::apply_signing(&settings);
                    if let Err(e) = detected {
                        error(e);
                    } else if exit {
                        close();
                    }
                }
                Err(e) if current => error(e),
                Err(e) => log::error!("Project Structure: {e}"),
            }
        },
    );
}

fn input(
    key: &'static str,
    getter: impl Fn(&Editor) -> String + 'static,
    set: impl Fn(&mut Editor, String) + Copy + 'static,
) -> View {
    field(
        key,
        "",
        false,
        move || get(&getter),
        move |v| edit(|s| set(s, v)),
    )
}
fn section(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(13.5))
        .mt_2()
}
fn column() -> View {
    view().w_full().flex_col().gap_3()
}
fn basic() -> View {
    column()
        .child(form_row(
            "structure.bundle",
            160.,
            input(
                "structure.bundle",
                |s| s.draft.bundle_name.clone(),
                |s, v| s.draft.bundle_name = v,
            ),
        ))
        .child(when(
            || get(|s| s.product().is_some()),
            || {
                let mut options = get(|s| s.versions.clone());
                let current = || {
                    get(|s| {
                        s.product()
                            .and_then(|p| p.compatible_sdk_version.clone())
                            .unwrap_or_default()
                    })
                };
                if options.is_empty() {
                    return optional(
                        "structure.compatible",
                        |p| &p.compatible_sdk_version,
                        |p, v| p.compatible_sdk_version = v,
                    );
                }
                if !current().is_empty() && !options.contains(&current()) {
                    options.insert(0, current());
                }
                let mut popup = popup_menu().trigger(
                    select_trigger()
                        .w_full()
                        .h(px(32.))
                        .child(text(current).flex_1().text_size(px(13.)))
                        .child(lucide_icon(Lucide::ChevronDown, 14., || {
                            color(theme().muted_foreground)
                        })),
                );
                for v in options {
                    popup = popup.child(menu_action(v.clone(), move || {
                        edit(|s| {
                            s.draft.products[s.product].compatible_sdk_version = Some(v.clone())
                        })
                    }));
                }
                form_row("structure.compatible", 160., popup)
            },
        ))
}
fn product_picker() -> View {
    let names = get(|s| {
        s.draft
            .products
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    });
    form_row(
        "structure.product",
        160.,
        config_menu(
            Lucide::Package,
            || {
                get(|s| {
                    s.product()
                        .map(|p| p.name.clone())
                        .unwrap_or_default()
                        .into()
                })
            },
            || px(300.),
            names
                .into_iter()
                .enumerate()
                .map(|(i, n)| menu_action(n, move || edit(|s| s.product = i)).into_element())
                .collect(),
        ),
    )
}
fn optional(
    key: &'static str,
    getter: fn(&ProductInfo) -> &Option<String>,
    set: fn(&mut ProductInfo, Option<String>),
) -> View {
    form_row(
        key,
        160.,
        input(
            key,
            move |s| {
                s.product()
                    .and_then(|p| getter(p).clone())
                    .unwrap_or_default()
            },
            move |s, v| {
                set(
                    &mut s.draft.products[s.product],
                    (!v.is_empty()).then_some(v),
                )
            },
        ),
    )
}
fn sdk_fields() -> View {
    column()
        .child(optional(
            "structure.compile",
            |p| &p.compile_sdk_version,
            |p, v| p.compile_sdk_version = v,
        ))
        .child(optional(
            "structure.compatible",
            |p| &p.compatible_sdk_version,
            |p, v| p.compatible_sdk_version = v,
        ))
        .child(optional(
            "structure.runtime",
            |p| &p.runtime_os,
            |p, v| p.runtime_os = v,
        ))
}
fn products() -> View {
    let mut configs = vec![
        menu_action(tr("structure.none"), || {
            edit(|s| s.draft.products[s.product].signing_config = None)
        })
        .into_element(),
    ];
    for name in get(|s| s.draft.signing_configs.clone()) {
        configs.push(
            menu_action(name.clone(), move || {
                edit(|s| s.draft.products[s.product].signing_config = Some(name.clone()))
            })
            .into_element(),
        );
    }
    column()
        .child(
            row()
                .child(secondary_button(tr("structure.add_product"), || {
                    edit(|s| {
                        let mut p = s.product().cloned().unwrap_or_default();
                        p.name.clear();
                        s.product = s.draft.products.len();
                        s.draft.products.push(p);
                    })
                }))
                .child(
                    secondary_button(tr("structure.remove_product"), || {
                        edit(|s| {
                            let p = s.draft.products.remove(s.product);
                            s.product = s.product.saturating_sub(1);
                            for t in s.draft.modules.iter_mut().flat_map(|m| &mut m.targets) {
                                t.apply_to_products.retain(|n| *n != p.name);
                            }
                        })
                    })
                    .disabled(|| get(|s| s.draft.products.len() <= 1)),
                ),
        )
        .child(each(
            || {
                vec![get(|s| {
                    s.draft
                        .products
                        .iter()
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                })]
            },
            |n| n.clone(),
            |_, _| product_picker(),
        ))
        .child(when(
            || get(|s| s.product().is_some()),
            move || {
                column()
                    .child(form_row(
                        "prefs.name",
                        160.,
                        input(
                            "structure.product_name",
                            |s| s.product().map(|p| p.name.clone()).unwrap_or_default(),
                            Editor::rename_product,
                        ),
                    ))
                    .child(optional(
                        "structure.bundle",
                        |p| &p.bundle_name,
                        |p, v| p.bundle_name = v,
                    ))
                    .child(sdk_fields())
            },
        ))
        .child(form_row(
            "signing.configs",
            160.,
            config_menu(
                Lucide::Settings,
                || {
                    get(|s| {
                        s.product()
                            .and_then(|p| p.signing_config.clone())
                            .unwrap_or_else(|| nsh_core::t!("structure.none"))
                            .into()
                    })
                },
                || px(260.),
                configs,
            ),
        ))
}

fn modes() -> View {
    column()
        .child(section("structure.modes"))
        .child(each(
            || get(|s| (0..s.draft.build_modes.len()).collect::<Vec<_>>()),
            |i| *i,
            |i, _| {
                let i = i.get_untracked();
                row()
                    .w_full()
                    .child(view().flex_1().child(input(
                        "structure.mode",
                        move |s| s.draft.build_modes.get(i).cloned().unwrap_or_default(),
                        move |s, v| s.draft.build_modes[i] = v,
                    )))
                    .child(icon_button(
                        Lucide::Minus,
                        tr("structure.remove_mode"),
                        || false,
                        move || {
                            edit(|s| {
                                s.draft.build_modes.remove(i);
                            })
                        },
                    ))
            },
        ))
        .child(secondary_button(tr("structure.add_mode"), || {
            edit(|s| s.draft.build_modes.push(String::new()))
        }))
}
fn detail(label: &'static str, read: fn(&StructureModule) -> &String) -> View {
    form_row(
        label,
        108.,
        field_frame().h(px(32.)).w_full().child(
            text(move || {
                get(|s| {
                    s.module()
                        .map(read)
                        .cloned()
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| "—".into())
                })
            })
            .text_size(px(13.)),
        ),
    )
}
fn module() -> View {
    column().child(
        when(
            || get(|s| s.module().is_some()),
            || {
                column()
                    .child(detail("structure.language", |m| &m.language))
                    .child(detail("structure.api", |m| &m.api_type))
                    .child(detail("structure.type", |m| &m.kind))
                    .child(form_row(
                        "structure.module",
                        108.,
                        input(
                            "structure.module",
                            |s| s.module().map(|m| m.name.clone()).unwrap_or_default(),
                            Editor::rename_module,
                        ),
                    ))
                    .child(form_row(
                        "structure.src",
                        108.,
                        input(
                            "structure.src",
                            |s| s.module().map(|m| m.source.clone()).unwrap_or_default(),
                            |s, v| s.draft.modules[s.module].source = v,
                        ),
                    ))
                    .child(section("structure.targets"))
                    .child(each(
                        || {
                            get(|s| {
                                (0..s.module().map_or(0, |m| m.targets.len()))
                                    .map(|i| (s.module, i))
                                    .collect::<Vec<_>>()
                            })
                        },
                        |v| *v,
                        |index, _| {
                            let (m, i) = index.get_untracked();
                            target(m, i)
                        },
                    ))
                    .child(secondary_button(tr("structure.add_target"), || {
                        edit(|s| {
                            s.draft.modules[s.module].targets.push(ModuleTargetInfo {
                                name: String::new(),
                                apply_to_products: Vec::new(),
                            })
                        })
                    }))
                    .child(
                        text(tr("structure.all"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
            },
        )
        .otherwise(|| label("structure.empty")),
    )
}
fn target(m: usize, i: usize) -> View {
    let read = move |s: &Editor| {
        s.draft
            .modules
            .get(m)
            .and_then(|v| v.targets.get(i))
            .cloned()
    };
    let names = get(|s| {
        s.draft
            .products
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    });
    let mut body = column().child(
        row()
            .w_full()
            .child(view().flex_1().child(input(
                "structure.target",
                move |s| read(s).map(|v| v.name).unwrap_or_default(),
                move |s, v| s.draft.modules[m].targets[i].name = v,
            )))
            .child(icon_button(
                Lucide::Minus,
                tr("structure.remove_target"),
                || false,
                move || {
                    edit(|s| {
                        s.draft.modules[m].targets.remove(i);
                    })
                },
            )),
    );
    for name in names {
        let n = name.clone();
        let title = n.clone();
        body = body.child(labeled_checkbox(
            move || title.clone().into(),
            move || get(|s| read(s).is_some_and(|v| v.apply_to_products.contains(&n))),
            move |checked| {
                edit(|s| {
                    toggle(
                        &mut s.draft.modules[m].targets[i].apply_to_products,
                        &name,
                        checked,
                    )
                })
            },
        ));
    }
    body
}

fn toggle(entries: &mut Vec<String>, name: &str, checked: bool) {
    entries.retain(|n| n != name);
    if checked {
        entries.push(name.to_owned());
    }
}
const SCOPES: [(&str, &str); 3] = [
    ("dependencies", "Dependencies"),
    ("devDependencies", "DevDependencies"),
    ("dynamicDependencies", "DynamicDependencies"),
];
fn packages() -> View {
    let mut tabs = row().w_full().border_b_1().border_color(|| theme().border);
    for (i, (_, name)) in SCOPES.iter().enumerate() {
        tabs = tabs.child(
            button()
                .px_3()
                .h(px(33.))
                .justify_center()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || edit(|s| s.scope = i))
                .border_b(px(2.))
                .border_color(move || {
                    if get(|s| s.scope == i) {
                        theme().ring
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(text(*name).text_size(px(13.))),
        );
    }
    let empty = || {
        get(|s| {
            s.draft
                .packages
                .get(SCOPES[s.scope].0)
                .is_none_or(|rows| rows.is_empty())
        })
    };
    column()
        .child(tabs)
        .child(
            row()
                .w_full()
                .child(text(tr("structure.package")).flex_1())
                .child(text(tr("structure.version")).flex_1())
                .child(icon_button(
                    Lucide::Plus,
                    tr("structure.add_package"),
                    || false,
                    || {
                        edit(|s| {
                            s.draft
                                .packages
                                .entry(SCOPES[s.scope].0.into())
                                .or_default()
                                .push(Default::default())
                        })
                    },
                )),
        )
        .child(when(empty, || {
            view()
                .w_full()
                .items_center()
                .p_4()
                .child(label("structure.no_data"))
        }))
        .child(each(
            || {
                get(|s| {
                    let key = SCOPES[s.scope].0;
                    (0..s.draft.packages.get(key).map_or(0, Vec::len))
                        .map(|i| (key, i))
                        .collect::<Vec<_>>()
                })
            },
            |k| *k,
            |k, _| {
                let (key, i) = k.get_untracked();
                let set = move |s: &mut Editor, v: String, name: bool| {
                    if let Some(e) = s
                        .draft
                        .packages
                        .get_mut(key)
                        .and_then(|rows| rows.get_mut(i))
                    {
                        if name {
                            e.0 = v;
                        } else {
                            e.1 = v;
                        }
                    }
                };
                row()
                    .w_full()
                    .child(view().flex_1().child(input(
                        "structure.package",
                        move |s| {
                            s.draft.packages[key]
                                .get(i)
                                .map(|p| p.0.clone())
                                .unwrap_or_default()
                        },
                        move |s, v| set(s, v, true),
                    )))
                    .child(view().flex_1().child(input(
                        "structure.version",
                        move |s| {
                            s.draft.packages[key]
                                .get(i)
                                .map(|p| p.1.clone())
                                .unwrap_or_default()
                        },
                        move |s, v| set(s, v, false),
                    )))
                    .child(icon_button(
                        Lucide::Minus,
                        tr("structure.remove_package"),
                        || false,
                        move || {
                            edit(|s| {
                                s.draft.packages.get_mut(key).unwrap().remove(i);
                            })
                        },
                    ))
            },
        ))
}

fn dependencies() -> View {
    let body = column().child(section("structure.deps"));
    body.child(when(
        || get(|s| s.draft.modules.len() < 2),
        || label("structure.no_deps"),
    ))
    .child(each(
        || {
            get(|s| {
                s.draft
                    .modules
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != s.module)
                    .map(|(_, m)| (s.module, m.name.clone(), m.kind.clone()))
                    .collect::<Vec<_>>()
            })
        },
        |v| v.clone(),
        |v, _| {
            let (idx, n, kind) = v.get_untracked();
            let name = n.clone();
            let title = n.clone();
            let desc = format!("@module:{n}");
            row()
                .w_full()
                .py_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(view().flex_1().min_w(px(0.)).child(labeled_checkbox(
                    move || title.clone().into(),
                    move || {
                        get(|s| {
                            s.draft
                                .modules
                                .get(idx)
                                .is_some_and(|m| m.dependencies.contains(&name))
                        })
                    },
                    move |checked| {
                        edit(|s| toggle(&mut s.draft.modules[idx].dependencies, &n, checked))
                    },
                )))
                .child(text(kind).w(px(72.)).text_size(px(12.)))
                .child(
                    text(desc)
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
        },
    ))
}

fn choice(
    label: impl Fn() -> SharedString + Copy + 'static,
    selected: impl Fn() -> bool + Copy + 'static,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .w_full()
        .h(px(32.))
        .items_center()
        .px_3()
        .justify_center()
        .rounded_md()
        .selected(selected)
        .accessibility_label(label)
        .on_press(action)
        .bg(move || {
            if selected() {
                theme().primary
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| {
            s.bg(move || {
                if selected() {
                    theme().primary
                } else {
                    item_background(false, true)
                }
            })
        })
        .child(
            text(label)
                .text_size(px(14.))
                .text_color(move || {
                    if selected() {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                })
                .truncate(),
        )
}
fn list() -> View {
    view()
        .w(px(168.))
        .h_full()
        .border_r_1()
        .border_color(|| theme().border)
        .flex_col()
        .child(
            row()
                .w_full()
                .h(px(36.))
                .px_2()
                .border_b_1()
                .border_color(|| theme().border)
                .child(icon_button(
                    Lucide::Plus,
                    tr("structure.add_module"),
                    || false,
                    || {
                        edit(|s| {
                            s.tab = Module;
                            s.module = s.draft.modules.len();
                            s.draft.modules.push(StructureModule::default());
                        })
                    },
                ))
                .child(icon_button(
                    Lucide::Minus,
                    tr("structure.remove_module"),
                    || false,
                    || {
                        edit(|s| {
                            if s.module().is_some() {
                                s.remove_module();
                            }
                        })
                    },
                )),
        )
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(
            view().flex_col().p_1().w_full().child(each(
                || get(|s| (0..s.draft.modules.len()).collect::<Vec<_>>()),
                |i| *i,
                |i, _| {
                    let i = i.get_untracked();
                    choice(
                        move || {
                            get(|s| {
                                s.draft
                                    .modules
                                    .get(i)
                                    .map(|m| m.name.clone())
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or_else(|| nsh_core::t!("structure.new"))
                                    .into()
                            })
                        },
                        move || get(|s| s.module == i),
                        move || edit(|s| s.module = i),
                    )
                },
            )),
        ))
}
fn tabs(pages: &[Tab]) -> View {
    let mut bar = row()
        .w_full()
        .h(px(36.))
        .px_3()
        .border_b_1()
        .border_color(|| theme().border);
    for &t in pages {
        let selected = move || tab() == t;
        bar = bar.child(
            button()
                .h_full()
                .px_2()
                .justify_center()
                .selected(selected)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .accessibility_label(tr(t.label()))
                .on_press(move || select(t))
                .border_b(px(2.))
                .border_color(move || {
                    if selected() {
                        theme().ring
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .child(label(t.label())),
        );
    }
    bar
}

pub(super) fn body() -> AnyElement {
    let mut panel = view()
        .flex_1()
        .h_full()
        .min_w(px(0.))
        .flex_col()
        .child(
            when(|| tab().modules(), || tabs(&[Module, ModuleDependencies]))
                .otherwise(|| tabs(&[Basic, Dependencies, Signing, Products, Modes])),
        )
        .child(when(|| tab() == Signing, configs::pane));
    for (t, f) in [
        (Basic, basic as fn() -> View),
        (Module, module),
        (Products, products),
        (Modes, modes),
        (Dependencies, packages),
        (ModuleDependencies, dependencies),
    ] {
        panel = panel.child(when(
            move || tab() == t,
            move || {
                scroll()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(view().w_full().p_5().child(f()))
            },
        ));
    }
    let adding = || state().with(|s| s.adding);
    // Keep the dialog accessible while its covered tabs and footer are inert.
    let background = crate::windows::modal_background(adding)
        .flex_col()
        .child(
            view().flex_1().w_full().min_h(px(0.)).child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .fixed(true)
                            .size(px(168.))
                            .size_range(px(122.)..px(310.))
                            .child(
                                view()
                                    .w_full()
                                    .h_full()
                                    .p_2()
                                    .flex_col()
                                    .child(choice(
                                        tr("signing.project"),
                                        || !tab().modules(),
                                        || select(Basic),
                                    ))
                                    .child(choice(
                                        tr("structure.modules"),
                                        || tab().modules(),
                                        || select(Module),
                                    )),
                            ),
                    )
                    .child(
                        resizable_panel().min_size(px(480.)).child(
                            view()
                                .flex_row()
                                .w_full()
                                .h_full()
                                .min_w(px(0.))
                                .child(when(|| tab().modules(), list))
                                .child(panel),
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
                        .disabled(|| !dirty() || busy())
                        .style_when(|| !dirty() || busy(), |s| s.opacity(0.45)),
                )
                .child(
                    primary_button(tr("prefs.ok"), || save(true))
                        .min_w(px(82.))
                        .disabled(busy),
                ),
        );
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .relative()
        .child(background)
        .child(when(adding, configs::modal))
        .into_element()
}
pub(super) fn signing_tab() {
    select(Signing)
}
