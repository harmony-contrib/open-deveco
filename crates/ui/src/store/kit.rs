//! Current-window catalog, preview and approval. All SDK, declaration and
//! project parsing stays in the corresponding core services.
use super::*;
use open_deveco_core::{TextEdit, TextPosition, kit::*};
use std::sync::Arc;

#[derive(Default, Clone)]
pub(super) struct State {
    pub catalog: Arc<KitCatalog>,
    pub catalog_notice: Option<String>,
    pub preview_notice: Option<String>,
    pub pending: Option<Arc<Preview>>,
    preview_busy: bool,
    loading: bool,
    source: Option<CatalogSource>,
    pub partners: bool,
    pub(super) revision: u64,
    pub(super) preview_revision: u64,
    pub(super) reset_generation: u64,
}

impl State {
    pub(super) fn reset(&mut self) {
        let next_catalog = self.revision + 1;
        let next_preview = self.preview_revision + 1;
        let next_reset = self.reset_generation + 1;
        *self = Self::default();
        self.revision = next_catalog;
        self.preview_revision = next_preview;
        self.reset_generation = next_reset;
    }
}

pub(crate) struct Preview {
    pub plan: KitPlan,
    pub name: String,
    pub files: Vec<(String, String)>,
    target: KitTarget,
    generation: u64,
}

pub(crate) fn catalog() -> Arc<KitCatalog> {
    state().with(|s| s.kit.catalog.clone())
}
pub(crate) fn notice() -> Option<String> {
    state().with(|s| {
        s.kit
            .preview_notice
            .clone()
            .or_else(|| s.kit.catalog_notice.clone())
    })
}
pub(crate) fn catalog_notice() -> Option<String> {
    state().with(|s| s.kit.catalog_notice.clone())
}
pub(crate) fn preview() -> Option<Arc<Preview>> {
    state().with(|s| s.kit.pending.clone())
}
pub(crate) fn busy() -> bool {
    state().with(|s| s.kit.loading || s.kit.preview_busy)
}
pub(crate) fn loading() -> bool {
    state().with(|s| s.kit.loading)
}
pub(crate) fn partners() -> bool {
    state().with(|s| s.kit.partners)
}
pub(crate) fn set_partners(active: bool) {
    state().update(|s| s.kit.partners = active);
}
pub(crate) fn open_partners() {
    set_partners(true);
}
pub(crate) fn toggle_partners() {
    set_partners(!partners());
}

#[derive(Default, Clone, PartialEq)]
struct PartnerQuery(String);

#[derive(Default, Clone, PartialEq)]
struct PartnerCategory(String);

#[derive(Default, Clone, PartialEq)]
struct PartnerInstalled(bool);

#[derive(Default, Clone, PartialEq)]
struct PartnerSelection(String);

#[derive(Default, Clone, PartialEq)]
struct PartnerDetailTab(usize);

#[derive(Default, Clone, PartialEq)]
struct PartnerCatalogKey(Option<(u64, CatalogSource)>);

fn partner_field<T: Clone + Default + 'static>() -> T {
    crate::projects::local::<T>().with(Clone::clone)
}

fn set_partner_field<T: Clone + Default + PartialEq + 'static>(next: T) {
    let slot = crate::projects::local::<T>();
    if slot.with_untracked(|current| current != &next) {
        slot.set(next);
    }
}

pub(crate) fn partner_query() -> String {
    partner_field::<PartnerQuery>().0
}
pub(crate) fn set_partner_query(query: &str) {
    set_partner_field(PartnerQuery(query.to_owned()));
}
pub(crate) fn partner_category() -> String {
    partner_field::<PartnerCategory>().0
}
pub(crate) fn set_partner_category(category: &str) {
    set_partner_field(PartnerCategory(category.to_owned()));
}
pub(crate) fn partner_installed() -> bool {
    partner_field::<PartnerInstalled>().0
}
pub(crate) fn set_partner_installed(installed: bool) {
    set_partner_field(PartnerInstalled(installed));
}
pub(crate) fn partner_selection() -> String {
    partner_field::<PartnerSelection>().0
}
pub(crate) fn set_partner_selection(package: &str) {
    set_partner_field(PartnerSelection(package.to_owned()));
}
pub(crate) fn partner_detail_tab() -> usize {
    partner_field::<PartnerDetailTab>().0
}
pub(crate) fn set_partner_detail_tab(tab: usize) {
    set_partner_field(PartnerDetailTab(tab));
}

fn begin_catalog(source: &CatalogSource) -> u64 {
    state().update(|s| {
        s.kit.revision += 1;
        s.kit.catalog_notice = None;
        s.kit.loading = true;
        if s.kit.source.as_ref() != Some(source) {
            s.kit.catalog = Arc::default();
            s.kit.source = Some(source.clone());
            s.kit.preview_revision += 1;
            s.kit.pending = None;
            s.kit.preview_notice = None;
            s.kit.preview_busy = false;
        }
    });
    state().with_untracked(|s| s.kit.revision)
}

fn begin_preview() -> u64 {
    state().update(|s| {
        s.kit.preview_revision += 1;
        s.kit.pending = None;
        s.kit.preview_notice = None;
        s.kit.preview_busy = true;
    });
    state().with_untracked(|s| s.kit.preview_revision)
}

pub(crate) fn dismiss() {
    state().update(|s| {
        s.kit.pending = None;
        s.kit.preview_notice = None;
        s.kit.preview_busy = false;
        s.kit.preview_revision += 1;
    });
}

#[derive(Clone, PartialEq)]
struct CatalogSource {
    root: PathBuf,
    sdk: PathBuf,
    version: Option<String>,
    product: String,
    open_harmony: bool,
}

fn catalog_source() -> CatalogSource {
    state().with(|s| {
        let product = configurations::active(s).product_name.clone();
        let open_harmony = s
            .project
            .products
            .iter()
            .find(|p| p.name == product)
            .or_else(|| s.project.products.first())
            .and_then(|p| p.runtime_os.as_deref())
            .is_some_and(|v| v.eq_ignore_ascii_case("OpenHarmony"));
        CatalogSource {
            root: s.project.root.clone(),
            sdk: s
                .toolchain
                .sdk_path
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_default(),
            version: s.sdk_active_version.clone(),
            product,
            open_harmony,
        }
    })
}

/// The dock and the partner window can be open at the same time. Observe
/// their shared inputs without issuing a second request for the same change.
pub(crate) fn watch_catalog(reset: impl Fn() + 'static) {
    let source = computed(catalog_source);
    effect(move || {
        let current = source.get();
        untracked(|| {
            reset();
            if state().with_untracked(|s| s.kit.source.as_ref() != Some(&current)) {
                crate::plugins::app_owner().run(|| load_catalog(current));
            }
        })
    });
}

/// Observe catalog inputs for the Partner SDK browser. Unfinished filters,
/// selection and active tabs persist across close/reopen while the source is
/// unchanged, and reload/reset only when the project or catalog source changes.
pub(crate) fn watch_partner_catalog(on_source_change: impl Fn() + 'static) {
    let source = computed(|| {
        let reset_gen = state().with(|s| s.kit.reset_generation);
        (reset_gen, catalog_source())
    });
    effect(move || {
        let (reset_gen, current) = source.get();
        untracked(|| {
            let prev = crate::projects::local::<PartnerCatalogKey>().get_untracked();
            let same_source = prev
                .0
                .as_ref()
                .is_some_and(|(generation, src)| *generation == reset_gen && src == &current);
            if !same_source {
                if prev
                    .0
                    .as_ref()
                    .is_some_and(|(generation, _)| *generation != reset_gen)
                {
                    set_partner_query("");
                    set_partner_installed(false);
                }
                set_partner_category("");
                set_partner_selection("");
                set_partner_detail_tab(0);
                on_source_change();
                crate::projects::local::<PartnerCatalogKey>()
                    .set(PartnerCatalogKey(Some((reset_gen, current.clone()))));
                super::refresh_ohpm_modules();
            }
            if state().with_untracked(|s| s.kit.source.as_ref() != Some(&current)) {
                crate::plugins::app_owner().run(|| load_catalog(current));
            }
        })
    });
}

pub(crate) fn load() {
    crate::plugins::app_owner().run(|| load_catalog(catalog_source()))
}

fn load_catalog(source: CatalogSource) {
    let sdk = source.sdk.clone();
    let open_harmony = source.open_harmony;
    let revision = begin_catalog(&source);
    let services = app_services();
    crate::plugins::background_task(
        move |plugins| {
            let mut items = services
                .project
                .kit_catalog(&sdk)
                .map_err(|e| e.to_string())?;
            if open_harmony {
                items.groups.retain(|g| !g.hms);
            }
            services.lsp.kit_metadata(&mut items);
            let catalog = plugins.catalog();
            for lang in &catalog.languages {
                for (label, code) in &lang.snippets {
                    let Some((kit, name)) =
                        label.strip_prefix("@kit.").and_then(|l| l.split_once('/'))
                    else {
                        continue;
                    };
                    if let Some(group) = items.groups.iter_mut().find(|g| g.name == kit)
                        && !name.trim().is_empty()
                        && !code.trim().is_empty()
                    {
                        group.snippets.push(KitSnippet {
                            kit: kit.into(),
                            name: name.into(),
                            provider: lang.id.clone(),
                            code: code.clone(),
                            component: true,
                            since: 12,
                            ..Default::default()
                        });
                    }
                }
            }
            Ok(Arc::new(items))
        },
        move |result| {
            state().update(|s| {
                if s.kit.revision != revision {
                    return;
                }
                s.kit.loading = false;
                match result {
                    Ok(items) => s.kit.catalog = items,
                    Err(e) => {
                        s.kit.catalog = Arc::default();
                        s.kit.catalog_notice = Some(e);
                    }
                }
            });
        },
    );
}

fn target(reason: String) -> Option<KitTarget> {
    let product = active_product();
    state().with_untracked(|s| {
        let file = s.files.get(s.active_file_index?)?.full_path.clone();
        let open = s
            .open_tabs
            .iter()
            .filter_map(|idx| {
                let item = s.files.get(*idx)?;
                if item.full_path != file
                    && !item
                        .full_path
                        .parent()
                        .is_some_and(|p| p.ends_with("resources/base/profile"))
                    && !matches!(
                        item.full_path.file_name()?.to_str()?,
                        "module.json5" | "string.json" | "syscap.json" | "app.json5"
                    )
                {
                    return None;
                }
                Some((item.full_path.clone(), item.content.as_ref()?.to_string()))
            })
            .collect();
        Some(KitTarget {
            project: s.project.clone(),
            product,
            file,
            open,
            cursor: TextPosition {
                line: s.cursor_line,
                column: s.cursor_column,
            },
            reason,
        })
    })
}

pub(crate) fn prepare(snippet: KitSnippet, reason: String) {
    // Setting busy rebuilds the snippet row synchronously. Keep the request
    // and its completion attached to the project that owned that row.
    crate::plugins::app_owner().run(|| prepare_preview(snippet, reason, false))
}

/// Prepare the validated multi-file edit and insert it immediately when safe.
pub(crate) fn prepare_and_insert(snippet: KitSnippet, reason: String) {
    crate::plugins::app_owner().run(|| prepare_preview(snippet, reason, true))
}

#[derive(Clone)]
pub(crate) struct DraggedSnippet {
    pub snippet: KitSnippet,
    pub reason: String,
}

pub(crate) struct PreviewFile {
    pub name: String,
    pub before: String,
    pub after: String,
    pub patch: String,
    pub added: usize,
    pub removed: usize,
}

/// Full before/after previews for every file in a prepared snippet plan.
pub(crate) fn preview_files(p: &Preview) -> Vec<PreviewFile> {
    let project = app_services().project;
    p.plan
        .edit
        .file_edits
        .iter()
        .enumerate()
        .filter_map(|(index, edit)| {
            let name = edit
                .file
                .strip_prefix(&p.target.project.root)
                .ok()?
                .to_string_lossy()
                .into_owned();
            let before = p.plan.originals.get(&edit.file)?.clone();
            let after = p.files.get(index)?.1.clone();
            let patch = project.unified_diff(&name, &before, &name, &after);
            let added = patch
                .lines()
                .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
                .count();
            let removed = patch
                .lines()
                .filter(|line| line.starts_with('-') && !line.starts_with("---"))
                .count();
            Some(PreviewFile {
                name,
                before,
                after,
                patch,
                added,
                removed,
            })
        })
        .collect()
}

fn prepare_preview(snippet: KitSnippet, reason: String, auto_apply: bool) {
    let Some(target) = target(reason) else {
        state().update(|s| s.kit.preview_notice = Some(nsh_core::t!("kit.arkui")));
        return;
    };
    let revision = begin_preview();
    let services = app_services();
    let catalog = services.plugins.catalog();
    let generation = catalog.generation;
    if !snippet.provider.is_empty() {
        let label = format!("@kit.{}/{}", snippet.kit, snippet.name);
        if !catalog.languages.iter().any(|lang| {
            lang.id == snippet.provider
                && lang
                    .snippets
                    .iter()
                    .any(|(key, value)| key == &label && value == &snippet.code)
        }) {
            dismiss();
            state().update(|s| s.kit.preview_notice = Some(nsh_core::t!("kit.changed")));
            return;
        }
    }
    let missing = nsh_core::t!("failures.preview_snapshot");
    crate::plugins::background_task(
        move |_| {
            let mut plan = services
                .project
                .kit_plan(&target, &snippet)
                .map_err(|e| e.to_string())?;
            services
                .lsp
                .kit_code(&target, &snippet, &mut plan)
                .map_err(|e| e.to_string())?;
            let mut files = Vec::new();
            for item in &plan.edit.file_edits {
                let rel = item
                    .file
                    .strip_prefix(&target.project.root)
                    .map_err(|e| e.to_string())?;
                let source = plan
                    .originals
                    .get(&item.file)
                    .ok_or_else(|| missing.clone())?;
                let next = TextEdit::apply_all(source, &item.edits).map_err(|e| e.to_string())?;
                files.push((rel.to_string_lossy().into_owned(), next));
            }
            Ok(Arc::new(Preview {
                plan,
                name: snippet.name,
                files,
                target,
                generation,
            }))
        },
        move |result| {
            let mut apply_now = false;
            state().update(|s| {
                if s.kit.preview_revision != revision {
                    return;
                }
                s.kit.preview_busy = false;
                match result {
                    Ok(preview) if preview.target.project.root == s.project.root => {
                        apply_now = auto_apply && preview.plan.issues.is_empty();
                        s.kit.pending = Some(preview)
                    }
                    Ok(_) => s.kit.preview_notice = Some(nsh_core::t!("kit.changed")),
                    Err(e) => s.kit.preview_notice = Some(e),
                }
            });
            if apply_now {
                apply_preview();
            }
        },
    );
}

fn locked_targets(s: &IdeState, p: &Preview) -> Vec<String> {
    p.plan
        .edit
        .file_edits
        .iter()
        .filter_map(|item| {
            let is_locked = s
                .files
                .iter()
                .find(|f| f.full_path == item.file)
                .map_or_else(
                    || super::tree_view::readonly(s, &item.file),
                    |f| super::format::read_only(s, f),
                );
            if !is_locked {
                return None;
            }
            let rel = item
                .file
                .strip_prefix(&p.target.project.root)
                .unwrap_or(&item.file);
            Some(rel.to_string_lossy().into_owned())
        })
        .collect()
}

pub(crate) fn locked_files(p: &Preview) -> Vec<String> {
    state().with(|s| locked_targets(s, p))
}

fn buffers(s: &IdeState, p: &Preview) -> Option<Vec<super::lsp::PluginBuffer>> {
    if p.plan.edit.is_empty()
        || !p.plan.issues.is_empty()
        || s.project != p.target.project
        || s.files.get(s.active_file_index?)?.full_path != p.target.file
    {
        return None;
    }
    let services = app_services();
    if p.generation != services.plugins.catalog().generation {
        return None;
    }
    let mut changes = Vec::new();
    for (path, original) in &p.plan.originals {
        let (index, file) = s
            .files
            .iter()
            .enumerate()
            .find(|(_, f)| f.full_path == *path)?;
        if super::format::read_only(s, file) {
            return None;
        }
        let was_open = s.open_tabs.contains(&index);
        let before = if was_open {
            file.content.as_ref()?.clone()
        } else {
            if file.dirty || services.project.read_project_file(path).ok()?.as_str() != original {
                return None;
            }
            file.content
                .clone()
                .unwrap_or_else(|| original.clone().into())
        };
        if before.as_str() != original {
            return None;
        }
        let Some(i) = p
            .plan
            .edit
            .file_edits
            .iter()
            .position(|edit| edit.file == *path)
        else {
            continue;
        };
        changes.push(super::lsp::PluginBuffer {
            index,
            path: path.clone(),
            before,
            after: p.files.get(i)?.1.clone().into(),
            was_dirty: file.dirty,
            after_dirty: true,
            was_open,
            disk: false,
        });
    }
    (changes.len() == p.files.len()).then_some(changes)
}

pub(crate) fn apply() {
    crate::plugins::app_owner().run(apply_preview)
}

fn apply_preview() {
    let Some(p) = preview() else {
        return;
    };
    let locked = state().with_untracked(|s| locked_targets(s, &p));
    if !locked.is_empty() {
        state().update(|s| {
            s.kit.preview_notice = Some(format!(
                "{}: {}",
                nsh_core::t!("kit.readonly"),
                locked.join(", ")
            ));
        });
        return;
    }
    let ok = active_product() == p.target.product
        && state()
            .with_untracked(|s| buffers(s, &p))
            .is_some_and(super::lsp::apply_kit);
    dismiss();
    if !ok {
        state().update(|s| s.kit.preview_notice = Some(nsh_core::t!("kit.changed")));
    }
}

#[cfg(test)]
pub(crate) fn seed_catalog(catalog: KitCatalog) {
    let source = catalog_source();
    state().update(|s| {
        s.kit.reset();
        s.kit.source = Some(source);
        s.kit.catalog = std::sync::Arc::new(catalog);
    });
}

#[cfg(test)]
mod tests;
