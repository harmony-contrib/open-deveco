//! Project Structure edits a snapshot. Signing owns its own material and
//! refreshes the shared build profile after a successful write.
use super::*;
use crate::controls::button;
use crate::controls::{config_menu, item_background, labeled_checkbox};
use nsh_base::{h_resizable, resizable_panel};
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::{
    ModuleBuildOptions, ProductInfo, ProductSigning, ProjectStructureSnapshot as Snapshot,
    StructureModule, StructureTarget,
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
    ModuleBuildOptions,
    ModuleDependencies,
}
use Tab::*;

impl Tab {
    fn modules(self) -> bool {
        matches!(self, Module | ModuleBuildOptions | ModuleDependencies)
    }
    fn label(self) -> &'static str {
        match self {
            Basic | Module => "structure.basic",
            Products => "structure.products",
            Modes => "structure.modes",
            Dependencies | ModuleDependencies => "structure.deps",
            Signing => "signing.configs",
            ModuleBuildOptions => "structure.build_options",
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
    fn rename_mode(&mut self, index: usize, name: String) {
        let Some(slot) = self.draft.build_modes.get_mut(index) else {
            return;
        };
        let previous = std::mem::replace(slot, name.clone());
        if previous != name
            && let Some(options) = self.draft.build_mode_options.remove(&previous)
        {
            self.draft.build_mode_options.insert(name, options);
        }
    }
    fn remove_mode(&mut self, index: usize) {
        if index < self.draft.build_modes.len() {
            let name = self.draft.build_modes.remove(index);
            self.draft.build_mode_options.remove(&name);
        }
    }
    fn mode_option(&self, index: usize) -> ModuleBuildOptions {
        self.draft
            .build_modes
            .get(index)
            .and_then(|name| self.draft.build_mode_options.get(name))
            .cloned()
            .unwrap_or_default()
    }
    fn set_mode_option(&mut self, index: usize, options: ModuleBuildOptions) {
        if let Some(name) = self.draft.build_modes.get(index).cloned() {
            self.draft.build_mode_options.insert(name, options);
        }
    }
}

fn relative_module_source(
    root: &std::path::Path,
    picked: &std::path::Path,
) -> Option<(String, String)> {
    use std::path::Component;
    let root = root.canonicalize().ok()?;
    let picked = picked.canonicalize().ok()?;
    let rel = picked.strip_prefix(&root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    let name = picked.file_name()?.to_str()?.to_owned();
    if name.trim().is_empty() {
        return None;
    }
    let mut source = String::from("./");
    let mut first = true;
    for part in rel.components() {
        let Component::Normal(segment) = part else {
            return None;
        };
        if !first {
            source.push('/');
        }
        first = false;
        source.push_str(segment.to_str()?);
    }
    Some((name, source))
}
fn import_module() {
    let root = store::current_project_root();
    let id = state().with_untracked(|s| s.id);
    spawn(async move {
        let dialog = OpenDialog::folders().title(nsh_core::t!("structure.import_module"));
        match pick_paths(dialog).await {
            Ok(Some(paths)) => {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                if state().with_untracked(|s| s.id != id) || root != store::current_project_root() {
                    return;
                }
                let Some((name, source)) = relative_module_source(&root, &path) else {
                    return error(nsh_core::t!("structure.import_outside"));
                };
                if state().with_untracked(|s| {
                    s.structure
                        .draft
                        .modules
                        .iter()
                        .any(|m| m.source == source || m.name == name)
                }) {
                    return error(nsh_core::t!("structure.duplicate_module"));
                }
                edit(|s| {
                    s.tab = Module;
                    s.module = s.draft.modules.len();
                    s.draft.modules.push(StructureModule {
                        name,
                        source,
                        ..Default::default()
                    });
                });
            }
            Ok(None) => {}
            Err(e) => {
                if state().with_untracked(|s| s.id == id) {
                    error(e.to_string())
                }
            }
        }
    });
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
fn text_input_id(
    id: String,
    label_key: &'static str,
    get: impl Fn() -> String + 'static,
    set: impl Fn(String) + Copy + 'static,
) -> View {
    field_frame().w_full().child(
        inline_input()
            .flex_1()
            .h(px(27.))
            .text_size(px(13.))
            .test_id(&id)
            .label(tr(label_key))
            .disabled(busy)
            .value(get)
            .on_change(move |v: &str| set(v.into())),
    )
}
fn list_editor(
    prefix: String,
    label_key: &'static str,
    add_key: &'static str,
    get: impl Fn() -> Vec<String> + Copy + 'static,
    set: impl Fn(Vec<String>) + Copy + 'static,
) -> View {
    let add_id = format!("{prefix}.add");
    let mut body = view().w_full().flex_col().gap_1().child(
        row()
            .w_full()
            .child(
                text(tr(label_key))
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                secondary_button(tr(add_key), move || {
                    let mut values = get();
                    values.push(String::new());
                    set(values);
                })
                .test_id(&add_id),
            ),
    );
    body = body.child(each(
        move || {
            let prefix = prefix.clone();
            (0..get().len())
                .map(|i| (prefix.clone(), i))
                .collect::<Vec<_>>()
        },
        |value| format!("{}.{}", value.0, value.1),
        move |key, _| {
            let (prefix, i) = key.get_untracked();
            let id = format!("{prefix}.{i}");
            let remove_id = format!("{prefix}.remove.{i}");
            row()
                .w_full()
                .child(view().flex_1().min_w(px(0.)).child(text_input_id(
                    id,
                    label_key,
                    move || get().get(i).cloned().unwrap_or_default(),
                    move |value| {
                        let mut values = get();
                        if let Some(slot) = values.get_mut(i) {
                            *slot = value;
                        }
                        set(values);
                    },
                )))
                .child(
                    icon_button(
                        Lucide::X,
                        tr("structure.remove_value"),
                        || false,
                        move || {
                            let mut values = get();
                            if i < values.len() {
                                values.remove(i);
                            }
                            set(values);
                        },
                    )
                    .test_id(&remove_id),
                )
                .into_element()
        },
    ));
    body
}
fn check_row(
    label_key: &'static str,
    get: impl Fn() -> bool + Clone + 'static,
    set: impl Fn(bool) + 'static,
) -> View {
    form_row(
        label_key,
        180.,
        labeled_checkbox(move || tr(label_key)(), get, set),
    )
}
fn build_option_form(
    id: String,
    get: impl Fn() -> ModuleBuildOptions + Copy + 'static,
    set: impl Fn(ModuleBuildOptions) + Copy + 'static,
    debuggable: bool,
) -> View {
    let id = id.as_str();
    let mut form = column();
    if debuggable {
        form = form.child(check_row(
            "structure.debuggable",
            move || get().debuggable == Some(true),
            move |value| {
                let mut options = get();
                options.debuggable = Some(value);
                set(options);
            },
        ));
    }
    form = form
        .child(section("structure.native_options"))
        .child(form_row(
            "structure.native_path",
            180.,
            text_input_id(
                format!("{id}.native.path"),
                "structure.native_path",
                move || get().external_native.path.clone(),
                move |value| {
                    let mut options = get();
                    options.external_native.path = value;
                    set(options);
                },
            ),
        ))
        .child(list_editor(
            format!("{id}.abi"),
            "structure.abi_filters",
            "structure.add_value",
            move || get().external_native.abi_filters.clone(),
            move |value| {
                let mut options = get();
                options.external_native.abi_filters = value;
                set(options);
            },
        ))
        .child(form_row(
            "structure.cpp_flags",
            180.,
            text_input_id(
                format!("{id}.cpp.flags"),
                "structure.cpp_flags",
                move || get().external_native.cpp_flags.clone(),
                move |value| {
                    let mut options = get();
                    options.external_native.cpp_flags = value;
                    set(options);
                },
            ),
        ))
        .child(form_row(
            "structure.arguments",
            180.,
            text_input_id(
                format!("{id}.arguments"),
                "structure.arguments",
                move || get().external_native.arguments.clone(),
                move |value| {
                    let mut options = get();
                    options.external_native.arguments = value;
                    set(options);
                },
            ),
        ))
        .child(section("structure.res_options"))
        .child(check_row(
            "structure.res_compression",
            move || get().res_compression == Some(true),
            move |value| {
                let mut options = get();
                options.res_compression = Some(value);
                set(options);
            },
        ))
        .child(section("structure.ark_options"))
        .child(list_editor(
            format!("{id}.ark.types"),
            "structure.ark_types",
            "structure.add_value",
            move || get().ark.types.clone(),
            move |value| {
                let mut options = get();
                options.ark.types = value;
                set(options);
            },
        ))
        .child(check_row(
            "structure.branch_elimination",
            move || get().ark.branch_elimination == Some(true),
            move |value| {
                let mut options = get();
                options.ark.branch_elimination = Some(value);
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.ark.rules"),
            "structure.rule_files",
            "structure.add_value",
            move || get().ark.rule_files.clone(),
            move |value| {
                let mut options = get();
                options.ark.rule_files = value;
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.ark.consumers"),
            "structure.consumer_files",
            "structure.add_value",
            move || get().ark.consumer_files.clone(),
            move |value| {
                let mut options = get();
                options.ark.consumer_files = value;
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.runtime.sources"),
            "structure.runtime_only",
            "structure.add_value",
            move || get().ark.runtime_only_sources.clone(),
            move |value| {
                let mut options = get();
                options.ark.runtime_only_sources = value;
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.runtime.packages"),
            "structure.runtime_packages",
            "structure.add_value",
            move || get().ark.runtime_only_packages.clone(),
            move |value| {
                let mut options = get();
                options.ark.runtime_only_packages = value;
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.runtime.exclude"),
            "structure.runtime_exclude",
            "structure.add_value",
            move || get().ark.runtime_only_exclude_packages.clone(),
            move |value| {
                let mut options = get();
                options.ark.runtime_only_exclude_packages = value;
                set(options);
            },
        ))
        .child(section("structure.source_options"))
        .child(list_editor(
            format!("{id}.workers"),
            "structure.workers",
            "structure.add_value",
            move || get().workers.clone(),
            move |value| {
                let mut options = get();
                options.workers = value;
                set(options);
            },
        ))
        .child(section("structure.native_lib_options"))
        .child(list_editor(
            format!("{id}.nativelib.abi"),
            "structure.native_lib_abi",
            "structure.add_value",
            move || get().native_lib.abi_filters.clone(),
            move |value| {
                let mut options = get();
                options.native_lib.abi_filters = value;
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.nativelib.excludes"),
            "structure.native_lib_excludes",
            "structure.add_value",
            move || get().native_lib.excludes.clone(),
            move |value| {
                let mut options = get();
                options.native_lib.excludes = value;
                set(options);
            },
        ))
        .child(check_row(
            "structure.strip_symbols",
            move || get().native_lib.debug_symbol_strip == Some(true),
            move |value| {
                let mut options = get();
                options.native_lib.debug_symbol_strip = Some(value);
                set(options);
            },
        ))
        .child(list_editor(
            format!("{id}.nativelib.headers"),
            "structure.header_paths",
            "structure.add_value",
            move || get().native_lib.header_paths.clone(),
            move |value| {
                let mut options = get();
                options.native_lib.header_paths = value;
                set(options);
            },
        ));
    form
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
                column()
                    .w_full()
                    .gap_2()
                    .child(
                        row()
                            .w_full()
                            .child(view().flex_1().child(input(
                                "structure.mode",
                                move |s| s.draft.build_modes.get(i).cloned().unwrap_or_default(),
                                move |s, v| s.rename_mode(i, v),
                            )))
                            .child(icon_button(
                                Lucide::Minus,
                                tr("structure.remove_mode"),
                                || false,
                                move || {
                                    edit(|s| s.remove_mode(i));
                                },
                            )),
                    )
                    .child(
                        view()
                            .w_full()
                            .pl_3()
                            .border_l_1()
                            .border_color(|| theme().border)
                            .child(build_option_form(
                                format!("structure.mode.{i}"),
                                move || get(|s| s.mode_option(i)),
                                move |options| edit(|s| s.set_mode_option(i, options)),
                                true,
                            )),
                    )
                    .into_element()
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
fn build_options() -> View {
    column().child(
        when(
            || get(|s| s.module().is_some()),
            || {
                build_option_form(
                    "structure.module".into(),
                    || {
                        get(|s| {
                            s.module()
                                .map(|m| m.build_option.clone())
                                .unwrap_or_default()
                        })
                    },
                    |options| {
                        edit(|s| {
                            let index = s.module;
                            if let Some(module) = s.draft.modules.get_mut(index) {
                                module.build_option = options;
                            }
                        })
                    },
                    false,
                )
            },
        )
        .otherwise(|| label("structure.empty")),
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
                            s.draft.modules[s.module]
                                .targets
                                .push(StructureTarget::default())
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
fn read_target(s: &Editor, m: usize, i: usize) -> Option<StructureTarget> {
    s.draft
        .modules
        .get(m)
        .and_then(|v| v.targets.get(i))
        .cloned()
}
fn target(m: usize, i: usize) -> View {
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
                move |s| read_target(s, m, i).map(|v| v.name).unwrap_or_default(),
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
            move || get(|s| read_target(s, m, i).is_some_and(|v| v.applies_to(&n))),
            move |checked| edit(|s| s.set_mapping(m, i, &name, checked)),
        ));
    }
    let runtime = form_row(
        "structure.runtime",
        108.,
        config_menu(
            Lucide::Settings,
            move || {
                get(|s| {
                    read_target(s, m, i)
                        .and_then(|v| v.runtime_os)
                        .unwrap_or_else(|| nsh_core::t!("project_details.inherit"))
                        .into()
                })
            },
            || px(192.),
            [None, Some("HarmonyOS"), Some("OpenHarmony")]
                .into_iter()
                .map(|value| {
                    menu_action(
                        value
                            .map(str::to_owned)
                            .unwrap_or_else(|| nsh_core::t!("project_details.inherit")),
                        move || {
                            edit(|s| {
                                if let Some(target) = s
                                    .draft
                                    .modules
                                    .get_mut(m)
                                    .and_then(|v| v.targets.get_mut(i))
                                {
                                    target.runtime_os = value.map(str::to_owned);
                                }
                            })
                        },
                    )
                    .into_element()
                })
                .collect(),
        ),
    );
    body = body
        .child(runtime)
        .child(list_editor(
            format!("structure.target.{m}.{i}.pages"),
            "structure.pages",
            "structure.add_value",
            move || {
                get(|s| {
                    read_target(s, m, i)
                        .map(|v| v.source_pages)
                        .unwrap_or_default()
                })
            },
            move |value| {
                edit(|s| {
                    if let Some(target) = s
                        .draft
                        .modules
                        .get_mut(m)
                        .and_then(|v| v.targets.get_mut(i))
                    {
                        target.source_pages = value;
                    }
                });
            },
        ))
        .child(list_editor(
            format!("structure.target.{m}.{i}.abilities"),
            "structure.abilities",
            "structure.add_value",
            move || {
                get(|s| {
                    read_target(s, m, i)
                        .map(|v| v.source_abilities)
                        .unwrap_or_default()
                })
            },
            move |value| {
                edit(|s| {
                    if let Some(target) = s
                        .draft
                        .modules
                        .get_mut(m)
                        .and_then(|v| v.targets.get_mut(i))
                    {
                        target.source_abilities = value;
                    }
                });
            },
        ))
        .child(list_editor(
            format!("structure.target.{m}.{i}.resources"),
            "structure.resource_dirs",
            "structure.add_value",
            move || {
                get(|s| {
                    read_target(s, m, i)
                        .map(|v| v.resource_directories)
                        .unwrap_or_default()
                })
            },
            move |value| {
                edit(|s| {
                    if let Some(target) = s
                        .draft
                        .modules
                        .get_mut(m)
                        .and_then(|v| v.targets.get_mut(i))
                    {
                        target.resource_directories = value;
                    }
                });
            },
        ))
        .child(list_editor(
            format!("structure.target.{m}.{i}.devices"),
            "structure.device_types",
            "structure.add_value",
            move || {
                get(|s| {
                    read_target(s, m, i)
                        .map(|v| v.device_types)
                        .unwrap_or_default()
                })
            },
            move |value| {
                edit(|s| {
                    if let Some(target) = s
                        .draft
                        .modules
                        .get_mut(m)
                        .and_then(|v| v.targets.get_mut(i))
                    {
                        target.device_types = value;
                    }
                });
            },
        ));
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
                    Lucide::FolderPlus,
                    tr("structure.import_module"),
                    || false,
                    import_module,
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
            when(
                || tab().modules(),
                || tabs(&[Module, ModuleBuildOptions, ModuleDependencies]),
            )
            .otherwise(|| tabs(&[Basic, Dependencies, Signing, Products, Modes])),
        )
        .child(when(|| tab() == Signing, configs::pane));
    for (t, f) in [
        (Basic, basic as fn() -> View),
        (Module, module),
        (ModuleBuildOptions, build_options),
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
                targets: vec![StructureTarget {
                    name: "default".into(),
                    apply_to_products: vec![],
                    ..Default::default()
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
    #[test]
    fn mode_options_follow_rename_and_removal() {
        let mut e = Editor::default();
        e.reset(Snapshot {
            build_modes: vec!["debug".into(), "release".into()],
            build_mode_options: BTreeMap::from([(
                "release".into(),
                ModuleBuildOptions {
                    debuggable: Some(false),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        });
        e.rename_mode(1, "staging".into());
        assert_eq!(e.draft.build_modes, ["debug", "staging"]);
        assert_eq!(e.mode_option(1).debuggable, Some(false));
        assert!(!e.draft.build_mode_options.contains_key("release"));
        e.set_mode_option(
            1,
            ModuleBuildOptions {
                debuggable: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(e.mode_option(1).debuggable, Some(true));
        e.remove_mode(1);
        assert_eq!(e.draft.build_modes, ["debug"]);
        assert!(e.draft.build_mode_options.is_empty());
    }

    #[test]
    fn importing_a_module_requires_a_folder_inside_the_project() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("app");
        let inside = root.join("libs/widgets");
        let outside = temp.path().join("other");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        assert_eq!(
            relative_module_source(&root, &inside),
            Some(("widgets".into(), "./libs/widgets".into()))
        );
        assert_eq!(relative_module_source(&root, &outside), None);
        assert_eq!(relative_module_source(&root, &root), None);
    }

    #[component]
    fn ModuleOptionsFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let mut s = Session {
            page: Page::Structure,
            signing_loaded: true,
            ..Default::default()
        };
        s.structure.reset(Snapshot {
            modules: vec![StructureModule {
                name: "entry".into(),
                source: "./entry".into(),
                targets: vec![StructureTarget {
                    name: "default".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        s.structure.tab = ModuleBuildOptions;
        state().set(s);
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(body()))
            .child(text(move || {
                state().with(|s| {
                    let module = &s.structure.draft.modules[0];
                    format!(
                        "ABI {:?} PATH {} PAGES {:?}",
                        module.build_option.external_native.abi_filters,
                        module.build_option.external_native.path,
                        module.targets[0].source_pages,
                    )
                })
            }))
    }

    #[test]
    fn build_options_and_targets_edit_the_module_draft() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1100.), px(900.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModuleOptionsFixture>())
        })
        .unwrap();
        ui.wait_for("Build Options")?;
        ui.press("id:structure.module.abi.add")?;
        ui.type_text("id:structure.module.abi.0", "x86_64")?;
        ui.type_text(
            "id:structure.module.native.path",
            "./src/main/cpp/CMakeLists.txt",
        )?;
        ui.press("id:structure-tab-structure.basic")?;
        ui.wait_for("Targets")?;
        ui.press("id:structure.target.0.0.pages.add")?;
        ui.type_text("id:structure.target.0.0.pages.0", "pages/Detail")?;
        ui.wait_for(r#"ABI ["x86_64"] PATH ./src/main/cpp/CMakeLists.txt PAGES ["pages/Detail"]"#)?;
        Ok(())
    }

    #[component]
    fn ModesFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let mut s = Session {
            page: Page::Structure,
            signing_loaded: true,
            ..Default::default()
        };
        s.structure.reset(Snapshot::default());
        s.structure.tab = Modes;
        state().set(s);
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(body()))
            .child(text(move || {
                state().with(|s| {
                    let options = s.structure.mode_option(0);
                    format!(
                        "MODES {:?} ABI {:?} DEBUG {:?}",
                        s.structure.draft.build_modes,
                        options.external_native.abi_filters,
                        options.debuggable,
                    )
                })
            }))
    }

    #[test]
    fn build_modes_edit_structured_mode_options() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1100.), px(900.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModesFixture>())
        })
        .unwrap();
        ui.wait_for("Add build mode")?;
        ui.press("Add build mode")?;
        ui.type_text("id:structure.mode", "staging")?;
        ui.press("id:structure.mode.0.abi.add")?;
        ui.type_text("id:structure.mode.0.abi.0", "x86_64")?;
        ui.press("Debuggable")?;
        ui.wait_for(r#"MODES ["staging"] ABI ["x86_64"] DEBUG Some(true)"#)?;
        Ok(())
    }

    #[component]
    fn SigningCardFixture() -> impl IntoElement {
        use open_deveco_core::{CertificateInfo, SigningConfig, SigningSettings};
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let cert_path = std::path::PathBuf::from("/tmp/demo.cer");
        let mut s = Session {
            page: Page::Structure,
            signing_loaded: true,
            ..Default::default()
        };
        s.structure.reset(Snapshot {
            products: vec![ProductInfo {
                name: "dev".into(),
                signing_config: Some("release".into()),
                ..Default::default()
            }],
            signing_configs: vec!["release".into()],
            ..Default::default()
        });
        s.draft = SigningSettings {
            selected_product: "dev".into(),
            products: vec![ProductSigning {
                name: "dev".into(),
                bundle: "org.example.app".into(),
                config: Some("release".into()),
                sign_on_build: true,
            }],
            configs: vec![SigningConfig {
                name: "release".into(),
                certpath: Some(cert_path.clone()),
                ..Default::default()
            }],
            ..Default::default()
        };
        s.original = s.draft.clone();
        s.certs.insert(
            cert_path.display().to_string(),
            CertificateInfo {
                subject: "CN=Demo".into(),
                issuer: "CN=Issuer".into(),
                valid_from: "2026-01-01".into(),
                valid_until: "2027-12-31".into(),
                valid_now: true,
                sha256: "AA:BB:CC".into(),
            },
        );
        s.structure.tab = Signing;
        state().set(s);
        body()
    }

    #[test]
    fn signing_certificate_cards_show_fingerprint_and_validity() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1100.), px(900.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SigningCardFixture>())
        })
        .unwrap();
        ui.wait_for("id:signing.cert-card.release")?;
        ui.wait_for("id:signing.cert-status.release")?;
        ui.wait_for("id:signing.cert-fingerprint.release")?;
        assert!(ui.shows("CN=Demo"));
        assert!(ui.shows("Valid"));
        Ok(())
    }
}
