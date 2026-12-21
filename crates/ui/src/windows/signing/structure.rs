//! Project Structure edits a snapshot. Signing owns its own material and
//! refreshes the shared build profile after a successful write.
use super::*;
use crate::controls::button;
use crate::controls::{config_menu, item_background, labeled_checkbox};
use nsh_base::{h_resizable, resizable_panel};
use open_deveco_core::{
    ModuleTargetInfo, ProductInfo, ProductSigning, ProjectStructureSnapshot as Snapshot,
    StructureModule,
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
    loaded: bool,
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
            s.sync_products();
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
        self.loaded = true;
        self.module = self.module.min(draft.modules.len().saturating_sub(1));
        self.product = self.product.min(draft.products.len().saturating_sub(1));
        self.original = draft.clone();
        self.draft = draft;
    }
    fn product(&self) -> Option<&ProductInfo> {
        self.draft.products.get(self.product)
    }
    pub(super) fn select_product(&mut self, name: &str) {
        if let Some(index) = self.draft.products.iter().position(|p| p.name == name) {
            self.product = index;
        }
    }
    pub(super) fn bind(&mut self, product: &ProductSigning) {
        if let Some(p) = self
            .draft
            .products
            .iter_mut()
            .find(|p| p.name == product.name)
        {
            p.signing_config.clone_from(&product.config);
        }
    }
    fn set_signing(&mut self, config: Option<String>) {
        if let Some(p) = self.draft.products.get_mut(self.product) {
            p.signing_config = config;
        }
    }
    fn module(&self) -> Option<&StructureModule> {
        self.draft.modules.get(self.module)
    }
    fn rename_product(&mut self, name: String) {
        let Some(product) = self.draft.products.get_mut(self.product) else {
            return;
        };
        let previous = std::mem::replace(&mut product.name, name.clone());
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

impl Session {
    fn sync_products(&mut self) {
        if !self.structure.loaded || !self.signing_loaded {
            return;
        }
        let snapshot = &self.structure.draft;
        let bundle = |p: &ProductInfo| {
            p.bundle_name
                .clone()
                .unwrap_or_else(|| snapshot.bundle_name.clone())
        };
        let old = &self.draft.products;
        // Renaming a product changes its name but not its position. Adding
        // and deleting products shift positions but leave existing names intact.
        let same_len = old.len() == snapshot.products.len();
        let mut updated = Vec::with_capacity(snapshot.products.len());
        for (i, product) in snapshot.products.iter().enumerate() {
            let previous = if same_len {
                old.get(i)
            } else {
                old.iter().find(|p| p.name == product.name)
            };
            updated.push(ProductSigning {
                name: product.name.clone(),
                bundle: bundle(product),
                config: product.signing_config.clone(),
                sign_on_build: product.signing_config.is_some()
                    && previous.is_some_and(|p| p.sign_on_build),
            });
        }
        let active = self.structure.product;
        let changed =
            old.iter().find(|p| p.name == self.draft.selected_product) != updated.get(active);
        self.draft.products = updated;
        if changed && let Some(p) = self.draft.products.get(active) {
            self.draft.selected_product.clone_from(&p.name);
            let index = self
                .draft
                .configs
                .iter()
                .position(|c| p.config.as_ref() == Some(&c.name))
                .unwrap_or_default();
            self.change_config(index);
        }
    }

    // The project service accepts only signing names already present on disk.
    // New material and its bindings must be written together by the signing provider.
    fn structure_write(&self) -> Snapshot {
        let mut write = self.structure.draft.clone();
        if self.signing_loaded {
            for product in &mut write.products {
                if product
                    .signing_config
                    .as_ref()
                    .is_some_and(|v| !write.signing_configs.contains(v))
                {
                    product.signing_config = self
                        .structure
                        .original
                        .products
                        .iter()
                        .find(|p| p.name == product.name)
                        .and_then(|p| p.signing_config.clone());
                }
            }
        }
        write
    }

    fn accept_structure(&mut self, saved: Snapshot) {
        self.structure.reset(saved);
        for product in &self.draft.products {
            self.structure.bind(product);
        }
    }

    fn rebase_signing(&mut self, current: SigningSettings) -> bool {
        // The structure writer never changes signing material. Do not adopt
        // another writer's revision as the base of our pending local edits.
        if current.configs != self.original.configs
            || !current
                .products
                .iter()
                .map(|p| (&p.name, p.config.as_deref()))
                .eq(self.structure.original.products.iter().map(|p| {
                    (
                        &p.name,
                        p.signing_config.as_deref().filter(|v| !v.is_empty()),
                    )
                }))
        {
            return false;
        }
        self.draft.revision.clone_from(&current.revision);
        self.original = current;
        true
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
            state().update(|session| {
                let s = &mut session.structure;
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
    let save_signing_after = configs::changed();
    let (id, root, draft, revision) = state().with_untracked(|s| {
        (
            s.id,
            s.root.clone(),
            s.structure_write(),
            s.original.revision.clone(),
        )
    });
    if save_signing_after && state().with_untracked(|s| draft == s.structure.original) {
        configs::save(exit);
        return;
    }
    let services = app_services();
    let project = services.project;
    let stale = nsh_core::t!("signing.settings_changed");
    let unavailable = nsh_core::t!("signing.unavailable");
    state().update(|s| {
        s.busy = true;
        s.message.clear()
    });
    crate::plugins::background_task(
        move |_| {
            let settings = || {
                services
                    .build
                    .signing_provider()
                    .ok_or_else(|| unavailable.clone())?
                    .settings(&root)
                    .map_err(|e| e.to_string())
            };
            if save_signing_after && settings()?.revision != revision {
                return Err(stale);
            }
            let saved = project
                .save_project_structure(&root, &draft)
                .map_err(|e| e.to_string())?;
            let detected = project.detect_project(&root).map_err(|e| e.to_string());
            let signing = save_signing_after.then(settings);
            Ok((root, saved, detected, signing))
        },
        move |result| {
            let current = state().with_untracked(|s| s.id == id);
            if current {
                state().update(|s| s.busy = false);
            }
            match result {
                Ok((root, saved, detected, signing)) => {
                    if root != store::current_project_root() {
                        return;
                    }
                    if let Ok(project) = detected.as_ref() {
                        store::refresh_structure(project.clone());
                    }
                    if !current {
                        return;
                    }
                    state().update(|s| s.accept_structure(saved));
                    if let Some(fresh) = signing {
                        match fresh {
                            Ok(settings) => {
                                let mut accepted = false;
                                state().update(|s| accepted = s.rebase_signing(settings));
                                if !accepted {
                                    return error(nsh_core::t!("signing.settings_changed"));
                                }
                            }
                            Err(e) => return error(e),
                        }
                        if configs::changed() {
                            configs::save(exit);
                            return;
                        }
                    } else if !load_signing(&root) {
                        return;
                    }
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
        .child(form_row(
            "project_details.vendor",
            160.,
            input(
                "project_details.vendor",
                |s| s.draft.vendor.clone().unwrap_or_default(),
                |s, v| s.draft.vendor = (!v.is_empty()).then_some(v),
            ),
        ))
        .child(form_row(
            "project_details.version_name",
            160.,
            input(
                "project_details.version_name",
                |s| s.draft.version_name.clone().unwrap_or_default(),
                |s, v| s.draft.version_name = (!v.is_empty()).then_some(v),
            ),
        ))
        .child(form_row(
            "project_details.version_code",
            160.,
            input(
                "project_details.version_code",
                |s| s.draft.version_code.clone().unwrap_or_default(),
                |s, v| s.draft.version_code = (!v.is_empty()).then_some(v),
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
                            if let Some(product) = s.draft.products.get_mut(s.product) {
                                product.compatible_sdk_version = Some(v.clone());
                            }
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
    if names.is_empty() {
        return form_row(
            "structure.product",
            160.,
            empty_choice("structure.product", "structure.empty-product"),
        );
    }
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
                if let Some(product) = s.draft.products.get_mut(s.product) {
                    set(product, (!v.is_empty()).then_some(v));
                }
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
            "project_details.target_sdk",
            |p| &p.target_sdk_version,
            |p, v| p.target_sdk_version = v,
        ))
        .child(form_row(
            "structure.runtime",
            160.,
            config_menu(
                Lucide::Settings,
                || {
                    get(|s| {
                        s.product()
                            .and_then(|p| p.runtime_os.clone())
                            .unwrap_or_else(|| nsh_core::t!("project_details.inherit"))
                            .into()
                    })
                },
                || px(192.),
                [None, Some("HarmonyOS"), Some("OpenHarmony")]
                    .into_iter()
                    .map(|runtime| {
                        menu_action(
                            runtime
                                .map(str::to_owned)
                                .unwrap_or_else(|| nsh_core::t!("project_details.inherit")),
                            move || {
                                edit(|s| {
                                    if let Some(p) = s.draft.products.get_mut(s.product) {
                                        p.runtime_os = runtime.map(str::to_owned);
                                        if runtime == Some("OpenHarmony") {
                                            for value in [
                                                &mut p.compatible_sdk_version,
                                                &mut p.target_sdk_version,
                                                &mut p.compile_sdk_version,
                                            ] {
                                                if let Some(n) = value.as_deref().and_then(
                                                    open_deveco_core::ProjectSdkVersion::parse_api,
                                                ) {
                                                    *value = Some(n.to_string());
                                                }
                                            }
                                        }
                                    }
                                })
                            },
                        )
                        .into_element()
                    })
                    .collect(),
            ),
        ))
}
fn products() -> View {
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
                            if s.draft.products.len() <= 1 || s.product().is_none() {
                                return;
                            }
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
        .child(when(
            || get(|s| s.product().is_some()),
            || signing_picker().test_id("structure.signing-binding"),
        ))
}

fn signing_picker() -> View {
    let mut configs =
        vec![menu_action(tr("structure.none"), || edit(|s| s.set_signing(None))).into_element()];
    let names = state().with_untracked(|s| {
        if s.signing_loaded {
            s.draft.configs.iter().map(|c| c.name.clone()).collect()
        } else {
            s.structure.draft.signing_configs.clone()
        }
    });
    for name in names {
        configs.push(
            menu_action(name.clone(), move || {
                edit(|s| s.set_signing(Some(name.clone())))
            })
            .into_element(),
        );
    }
    form_row(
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
    )
}

fn variants() -> View {
    let names = get(|s| {
        s.draft
            .products
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    });
    let mut list = column().child(section("project_details.matrix"));
    let modules = get(|s| s.draft.modules.clone());
    for (m, module) in modules.iter().enumerate() {
        for (i, t) in module.targets.iter().enumerate() {
            let mut cells = row().w_full().flex_wrap().gap_2().child(
                text(format!("{} / {}", module.name, t.name))
                    .w(px(155.))
                    .truncate(),
            );
            for name in &names {
                let name = name.clone();
                let label = name.clone();
                let product = name.clone();
                cells = cells.child(labeled_checkbox(
                    move || label.clone().into(),
                    move || {
                        get(|s| {
                            s.draft
                                .modules
                                .get(m)
                                .and_then(|v| v.targets.get(i))
                                .is_some_and(|v| v.applies_to(&product))
                        })
                    },
                    move |checked| edit(|s| s.set_mapping(m, i, &name, checked)),
                ));
            }
            list = list.child(cells);
        }
    }
    list.child(
        text(tr("project_details.mapping_hint"))
            .whitespace_normal()
            .text_color(|| theme().muted_foreground),
    )
    .child(
        secondary_button(tr("project_details.rules"), || {
            if !dirty() {
                rules::open_rules()
            }
        })
        .disabled(dirty),
    )
    .child(when(dirty, || {
        text(tr("project_details.save_first"))
            .whitespace_normal()
            .text_color(|| theme().muted_foreground)
    }))
}

impl Editor {
    fn set_mapping(&mut self, module: usize, index: usize, name: &str, selected: bool) {
        let Some(target) = self
            .draft
            .modules
            .get_mut(module)
            .and_then(|m| m.targets.get_mut(index))
        else {
            return;
        };
        let names: Vec<_> = self.draft.products.iter().map(|p| p.name.clone()).collect();
        if !names.iter().any(|n| n == name) {
            return;
        }
        let mut enabled = if target.apply_to_products.is_empty() {
            names.clone()
        } else {
            target.apply_to_products.clone()
        };
        toggle(&mut enabled, name, selected);
        // An empty mapping in Hvigor applies to every product. Do not silently
        // turn a request to disable the last product into "enable everything".
        if enabled.is_empty() {
            return;
        }
        target.apply_to_products = if names.iter().all(|n| enabled.contains(n)) {
            Vec::new()
        } else {
            enabled
        };
    }
}

fn modes() -> View {
    column()
        .child(section("structure.modes"))
        .child(variants())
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
            move || get(|s| read(s).is_some_and(|v| v.applies_to(&n))),
            move |checked| edit(|s| s.set_mapping(m, i, &name, checked)),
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
type Packages = BTreeMap<String, Vec<(String, String)>>;
impl Editor {
    fn packages(&self) -> Option<&Packages> {
        match self.tab {
            ModuleDependencies => self.module().map(|module| &module.packages),
            Dependencies => Some(&self.draft.packages),
            _ => None,
        }
    }

    fn packages_mut(&mut self) -> Option<&mut Packages> {
        match self.tab {
            ModuleDependencies => self
                .draft
                .modules
                .get_mut(self.module)
                .map(|module| &mut module.packages),
            Dependencies => Some(&mut self.draft.packages),
            _ => None,
        }
    }
}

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
            s.packages()
                .and_then(|p| p.get(SCOPES[s.scope].0))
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
                            let key = SCOPES[s.scope].0;
                            if let Some(packages) = s.packages_mut() {
                                packages
                                    .entry(key.into())
                                    .or_default()
                                    .push(Default::default())
                            }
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
                    (0..s.packages().and_then(|p| p.get(key)).map_or(0, Vec::len))
                        .map(|i| (key, i, s.module))
                        .collect::<Vec<_>>()
                })
            },
            |k| *k,
            |k, _| {
                let (key, i, _) = k.get_untracked();
                let set = move |s: &mut Editor, v: String, name: bool| {
                    if let Some(e) = s
                        .packages_mut()
                        .and_then(|p| p.get_mut(key))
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
                            s.packages()
                                .and_then(|p| p.get(key))
                                .and_then(|r| r.get(i))
                                .map(|p| p.0.clone())
                                .unwrap_or_default()
                        },
                        move |s, v| set(s, v, true),
                    )))
                    .child(view().flex_1().child(input(
                        "structure.version",
                        move |s| {
                            s.packages()
                                .and_then(|p| p.get(key))
                                .and_then(|r| r.get(i))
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
                                if let Some(rows) = s.packages_mut().and_then(|p| p.get_mut(key))
                                    && i < rows.len()
                                {
                                    rows.remove(i);
                                }
                            })
                        },
                    ))
            },
        ))
}

fn dependencies() -> View {
    let body = column().child(section("project_details.links"));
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
    .child(when(
        || get(|s| s.module().is_some()),
        || {
            column()
                .child(section("project_details.libraries"))
                .child(packages())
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
                .test_id(&format!("structure-tab-{}", t.label()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_matrix_and_scoped_packages_keep_their_own_selection() {
        let mut e = Editor::default();
        e.reset(Snapshot {
            modules: vec![StructureModule {
                name: "entry".into(),
                targets: vec![ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                }],
                ..Default::default()
            }],
            products: ["phone", "tablet"]
                .map(|name| ProductInfo {
                    name: name.into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        });
        e.set_mapping(0, 0, "tablet", false);
        e.set_mapping(0, 0, "phone", false);
        assert_eq!(e.draft.modules[0].targets[0].apply_to_products, ["phone"]);
        e.set_mapping(0, 0, "tablet", true);
        assert!(e.draft.modules[0].targets[0].apply_to_products.is_empty());
        e.tab = ModuleDependencies;
        e.packages_mut()
            .unwrap()
            .insert("dependencies".into(), vec![("package".into(), "1".into())]);
        e.tab = Dependencies;
        assert!(e.packages().unwrap().is_empty());
        e.tab = ModuleDependencies;
        assert_eq!(e.packages().unwrap()["dependencies"][0].0, "package");
        e.draft.modules.clear();
        assert!(e.packages_mut().is_none());
    }

    #[test]
    fn product_and_signing_edits_survive_rename_structure_save_and_rebase() {
        let mut session = Session {
            signing_loaded: true,
            ..Default::default()
        };
        session.structure.reset(Snapshot {
            bundle_name: "org.example.app".into(),
            products: vec![ProductInfo {
                name: "old".into(),
                signing_config: Some("debug".into()),
                ..Default::default()
            }],
            signing_configs: vec!["debug".into()],
            ..Default::default()
        });
        session.sync_products();
        session.draft.products[0].sign_on_build = true;
        session.structure.rename_product("renamed".into());
        session.sync_products();
        assert_eq!(session.draft.selected_product, "renamed");
        assert!(session.product().unwrap().sign_on_build);
        session.draft.configs.push(SigningConfig {
            name: "pending".into(),
            ..Default::default()
        });
        session.bind(Some("pending".into()));
        assert_eq!(
            session
                .structure
                .product()
                .unwrap()
                .signing_config
                .as_deref(),
            Some("pending")
        );
        session.structure.draft.products.push(ProductInfo {
            name: "second".into(),
            ..Default::default()
        });
        session.structure.product = 1;
        session.structure.set_signing(Some("debug".into()));
        session.sync_products();
        assert_eq!(session.draft.selected_product, "second");
        assert_eq!(session.product().unwrap().config.as_deref(), Some("debug"));
        assert_eq!(session.bundle(), "org.example.app");
        let write = session.structure_write();
        assert!(write.products[0].signing_config.is_none());
        session.accept_structure(write);
        assert!(session.rebase_signing(SigningSettings {
            revision: "new".into(),
            products: vec![
                ProductSigning {
                    name: "renamed".into(),
                    ..Default::default()
                },
                ProductSigning {
                    name: "second".into(),
                    config: Some("debug".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }));
        assert_eq!(session.draft.revision, "new");
        let mut external = session.original.clone();
        external.revision = "external".into();
        external.configs.push(SigningConfig {
            name: "unrelated".into(),
            ..Default::default()
        });
        assert!(!session.rebase_signing(external));
        assert_eq!(session.draft.revision, "new");
        assert_eq!(session.draft.configs[0].name, "pending");
        assert_eq!(session.draft.products[0].config.as_deref(), Some("pending"));
        assert_eq!(
            session.structure.draft.products[0]
                .signing_config
                .as_deref(),
            Some("pending")
        );
        assert!(session.draft.products[0].sign_on_build);
        session.structure.draft.products.remove(0);
        session.structure.product = 0;
        session.sync_products();
        assert!(!session.product().unwrap().sign_on_build);
        session.structure.draft.products.clear();
        session.structure.set_signing(None);
        session.structure.rename_product("stale".into());
        assert!(session.structure.product().is_none());
    }

    #[component]
    fn ProductsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let mut s = Session {
            page: Page::Structure,
            signing_loaded: true,
            ..Default::default()
        };
        s.structure.reset(Snapshot {
            signing_configs: vec!["sample".into()],
            ..Default::default()
        });
        s.structure.tab = Products;
        s.draft.configs.push(SigningConfig {
            name: "sample".into(),
            sign_alg: Some("SHA384withECDSA".into()),
            ..Default::default()
        });
        s.original = s.draft.clone();
        state().set(s);
        body()
    }

    #[test]
    fn empty_products_hide_bindings_and_new_entries_share_the_updated_bundle() -> Result<(), String>
    {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1100.), px(715.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ProductsFixture>())
        })
        .unwrap();
        ui.wait_for("Add product")?;
        assert!(
            ui.screen()
                .accessibility(Some("id:structure.empty-product"))?
                .unwrap()
                .disabled
        );
        assert!(!ui.screen().matches("id:structure.signing-binding")?);
        ui.press("Signing Configs")?;
        ui.wait_for("SHA384withECDSA")?;
        ui.press("Add Signing Config")?;
        ui.wait_for("id:signing.add-error")?;
        assert!(
            ui.screen()
                .accessibility(Some("id:signing.empty-bundle"))?
                .unwrap()
                .disabled
        );
        assert!(
            ui.screen()
                .accessibility(Some("id:confirm-signing-config"))?
                .unwrap()
                .disabled
        );
        ui.press_key("escape")?;
        ui.press("id:structure-tab-structure.products")?;
        ui.press("Add product")?;
        ui.type_text("id:structure.product_name", "stage")?;
        ui.type_text("id:structure.bundle", "org.example.stage")?;
        ui.press("id:structure-tab-signing.configs")?;
        ui.press("Add Signing Config")?;
        ui.wait_for("org.example.stage")?;
        ui.type_text("id:signing.name", "created")?;
        ui.press("id:confirm-signing-config")?;
        ui.press("id:structure-tab-structure.products")?;
        ui.wait_for("id:structure.signing-binding")?;
        ui.wait_for("created")
    }
}
