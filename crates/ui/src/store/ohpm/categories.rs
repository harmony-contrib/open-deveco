//! OHPM Index category tree state and pure multi-select filtering helpers.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use nsh_core::Checked;
use open_deveco_core::{OhpmCategory, OhpmCategoryCatalog, OhpmSearchResult};

pub(crate) const CATEGORY_PAGE_SIZE: usize = 10;
const KEY_SEPARATOR: char = '\u{1f}';

/// Identity of the registry metadata a category catalog was loaded for.
/// A stale response for another project, module or registry is ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CategoryKey {
    pub(crate) root: PathBuf,
    pub(crate) dir: PathBuf,
    pub(crate) source: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum CategoryCatalogState {
    #[default]
    Idle,
    Loading,
    Ready,
    /// `None` means the registry does not publish category metadata;
    /// `Some(message)` carries a read/parse failure for the hint tooltip.
    Unavailable(Option<String>),
}

pub(crate) fn category_key(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}{KEY_SEPARATOR}{name}")
    }
}

fn visit(categories: &[OhpmCategory], parent: &str, f: &mut dyn FnMut(&OhpmCategory, &str)) {
    for category in categories {
        let key = category_key(parent, &category.name);
        f(category, &key);
        visit(&category.children, &key, f);
    }
}

fn find<'a>(
    categories: &'a [OhpmCategory],
    parent: &str,
    key: &str,
) -> Option<(&'a OhpmCategory, String)> {
    for category in categories {
        let current = category_key(parent, &category.name);
        if current == key {
            return Some((category, current));
        }
        if let Some(found) = find(&category.children, &current, key) {
            return Some(found);
        }
    }
    None
}

fn insert_subtree(node: &OhpmCategory, key: &str, selected: &mut BTreeSet<String>) {
    selected.insert(key.to_owned());
    for child in &node.children {
        let child_key = category_key(key, &child.name);
        insert_subtree(child, &child_key, selected);
    }
}

fn remove_subtree(node: &OhpmCategory, key: &str, selected: &mut BTreeSet<String>) {
    selected.remove(key);
    for child in &node.children {
        let child_key = category_key(key, &child.name);
        remove_subtree(child, &child_key, selected);
    }
}

fn collect_subtree_keys(node: &OhpmCategory, key: &str, out: &mut BTreeSet<String>) {
    out.insert(key.to_owned());
    for child in &node.children {
        let child_key = category_key(key, &child.name);
        collect_subtree_keys(child, &child_key, out);
    }
}

fn collect_subtree_packages(node: &OhpmCategory, out: &mut BTreeSet<String>) {
    out.extend(node.packages.iter().cloned());
    for child in &node.children {
        collect_subtree_packages(child, out);
    }
}

fn all_keys_inner(categories: &[OhpmCategory], parent: &str, out: &mut BTreeSet<String>) {
    for category in categories {
        let key = category_key(parent, &category.name);
        out.insert(key.clone());
        all_keys_inner(&category.children, &key, out);
    }
}

/// Every selectable category key in tree order.
pub(crate) fn all_keys(categories: &[OhpmCategory]) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    all_keys_inner(categories, "", &mut keys);
    keys
}

pub(crate) fn key_count(categories: &[OhpmCategory]) -> usize {
    let mut count = 0;
    visit(categories, "", &mut |_, _| count += 1);
    count
}

/// Drop keys missing from the current catalog, expand checked parents to new
/// children, and keep parent keys in sync with their descendants.
pub(crate) fn normalize_selection(
    categories: &[OhpmCategory],
    selected: &mut BTreeSet<String>,
) -> bool {
    let before = selected.clone();
    let valid = all_keys(categories);
    selected.retain(|key| valid.contains(key));

    let mut expanded = Vec::new();
    for key in selected.iter() {
        if let Some((node, current)) = find(categories, "", key) {
            let mut subtree = BTreeSet::new();
            insert_subtree(node, &current, &mut subtree);
            expanded.extend(subtree);
        }
    }
    selected.extend(expanded);

    fn normalize_node(node: &OhpmCategory, parent: &str, selected: &mut BTreeSet<String>) -> bool {
        let key = category_key(parent, &node.name);
        if node.children.is_empty() {
            return selected.contains(&key);
        }
        let mut all = true;
        for child in &node.children {
            all &= normalize_node(child, &key, selected);
        }
        if !all {
            selected.remove(&key);
        }
        selected.contains(&key)
    }

    for category in categories {
        normalize_node(category, "", selected);
    }
    *selected != before
}

fn node_status(node: &OhpmCategory, key: &str, selected: &BTreeSet<String>) -> Checked {
    let mut keys = BTreeSet::new();
    collect_subtree_keys(node, key, &mut keys);
    let count = keys.iter().filter(|key| selected.contains(*key)).count();
    if count == 0 {
        Checked::False
    } else if count == keys.len() {
        Checked::True
    } else {
        Checked::Mixed
    }
}

pub(crate) fn category_status(
    categories: &[OhpmCategory],
    selected: &BTreeSet<String>,
    key: &str,
) -> Checked {
    find(categories, "", key)
        .map(|(node, current)| node_status(node, &current, selected))
        .unwrap_or(Checked::False)
}

pub(crate) fn all_status(categories: &[OhpmCategory], selected: &BTreeSet<String>) -> Checked {
    let keys = all_keys(categories);
    if keys.is_empty() {
        return Checked::False;
    }
    let count = keys.iter().filter(|key| selected.contains(*key)).count();
    if count == 0 {
        Checked::False
    } else if count == keys.len() {
        Checked::True
    } else {
        Checked::Mixed
    }
}

pub(crate) fn toggle_category(
    categories: &[OhpmCategory],
    selected: &BTreeSet<String>,
    key: &str,
    on: bool,
) -> BTreeSet<String> {
    let mut next = selected.clone();
    if let Some((node, current)) = find(categories, "", key) {
        if on {
            insert_subtree(node, &current, &mut next);
        } else {
            remove_subtree(node, &current, &mut next);
        }
    }
    normalize_selection(categories, &mut next);
    next
}

pub(crate) fn select_all(categories: &[OhpmCategory], on: bool) -> BTreeSet<String> {
    if on {
        all_keys(categories)
    } else {
        BTreeSet::new()
    }
}

pub(crate) fn selected_package_names(
    categories: &[OhpmCategory],
    selected: &BTreeSet<String>,
) -> BTreeSet<String> {
    fn collect(
        categories: &[OhpmCategory],
        parent: &str,
        selected: &BTreeSet<String>,
        out: &mut BTreeSet<String>,
    ) {
        for category in categories {
            let key = category_key(parent, &category.name);
            if selected.contains(&key) {
                collect_subtree_packages(category, out);
            } else {
                collect(&category.children, &key, selected, out);
            }
        }
    }
    let effective = if selected.is_empty() {
        all_keys(categories)
    } else {
        selected.clone()
    };
    let mut out = BTreeSet::new();
    collect(categories, "", &effective, &mut out);
    out
}

fn collect_ordered_subtree(
    node: &OhpmCategory,
    key: &str,
    names: &BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) {
    for package in &node.packages {
        if names.contains(package) && seen.insert(package.clone()) {
            order.push(package.clone());
        }
    }
    for child in &node.children {
        let child_key = category_key(key, &child.name);
        collect_ordered_subtree(child, &child_key, names, seen, order);
    }
}

fn collect_ordered(
    categories: &[OhpmCategory],
    parent: &str,
    selected: &BTreeSet<String>,
    names: &BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) {
    for category in categories {
        let key = category_key(parent, &category.name);
        if selected.contains(&key) {
            collect_ordered_subtree(category, &key, names, seen, order);
        } else {
            collect_ordered(&category.children, &key, selected, names, seen, order);
        }
    }
}

fn package_matches(package: &open_deveco_core::OhpmRegistryPackage, query: &str) -> bool {
    package.name.to_lowercase().contains(query)
        || package.description.to_lowercase().contains(query)
        || package
            .keywords
            .iter()
            .any(|keyword| keyword.to_lowercase().contains(query))
}

/// Filter the registry's categorized package feed by selected categories and
/// keyword, then return the requested 10-row page. `page` is one-based and
/// clamped into the available pages.
pub(crate) fn category_page(
    catalog: &OhpmCategoryCatalog,
    selected: &BTreeSet<String>,
    query: &str,
    page: u32,
) -> OhpmSearchResult {
    let names = selected_package_names(&catalog.categories, selected);
    let effective = if selected.is_empty() {
        all_keys(&catalog.categories)
    } else {
        selected.clone()
    };
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    collect_ordered(
        &catalog.categories,
        "",
        &effective,
        &names,
        &mut seen,
        &mut order,
    );
    let by_name: HashMap<&str, &open_deveco_core::OhpmRegistryPackage> = catalog
        .packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    for name in order {
        let Some(package) = by_name.get(name.as_str()).copied() else {
            continue;
        };
        if query.is_empty() || package_matches(package, &query) {
            rows.push(package.clone());
        }
    }
    let total = rows.len();
    let pages = total.div_ceil(CATEGORY_PAGE_SIZE).max(1);
    let page = page.clamp(1, pages as u32);
    let start = (page as usize - 1) * CATEGORY_PAGE_SIZE;
    let end = (start + CATEGORY_PAGE_SIZE).min(total);
    OhpmSearchResult {
        registry: catalog.registry.clone(),
        total,
        page,
        pages,
        rows: rows[start..end].to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{OhpmCategory, OhpmCategoryCatalog, OhpmRegistryPackage};

    fn package(name: &str, keyword: &str) -> OhpmRegistryPackage {
        OhpmRegistryPackage {
            id: None,
            name: name.to_owned(),
            description: String::new(),
            org: None,
            author_name: String::new(),
            latest_version: "1.0.0".into(),
            license: "MIT".into(),
            keywords: vec![keyword.to_owned()],
            likes: 0,
            popularity: 0,
        }
    }

    fn catalog() -> OhpmCategoryCatalog {
        let ai_packages: Vec<String> = (0..12).map(|i| format!("ai-{i:02}")).collect();
        let mut rows: Vec<OhpmRegistryPackage> =
            ai_packages.iter().map(|name| package(name, "ai")).collect();
        rows.push(package("ui-button", "ui"));
        rows.push(package("tool-cli", "tool"));
        OhpmCategoryCatalog {
            registry: Some("https://registry.example.test/ohpm/".into()),
            available: true,
            categories: vec![
                OhpmCategory {
                    name: "AI".into(),
                    name_en: Some("AI".into()),
                    packages: Vec::new(),
                    children: vec![OhpmCategory {
                        name: "模型".into(),
                        name_en: Some("Model".into()),
                        packages: ai_packages,
                        children: Vec::new(),
                    }],
                },
                OhpmCategory {
                    name: "UI".into(),
                    name_en: Some("UI".into()),
                    packages: vec!["ui-button".into()],
                    children: Vec::new(),
                },
                OhpmCategory {
                    name: "构建".into(),
                    name_en: Some("Build".into()),
                    packages: vec!["tool-cli".into()],
                    children: Vec::new(),
                },
            ],
            packages: rows,
        }
    }

    #[test]
    fn multi_select_tracks_parent_child_and_stale_keys() {
        let catalog = catalog();
        let mut selected = BTreeSet::new();
        assert_eq!(all_status(&catalog.categories, &selected), Checked::False);
        let chat = category_key("AI", "模型");
        selected = toggle_category(&catalog.categories, &selected, &chat, true);
        assert_eq!(all_status(&catalog.categories, &selected), Checked::Mixed);
        assert_eq!(
            category_status(&catalog.categories, &selected, "AI"),
            Checked::Mixed
        );
        assert_eq!(
            category_status(&catalog.categories, &selected, &chat),
            Checked::True
        );
        // Selecting the parent selects the whole subtree.
        selected = toggle_category(&catalog.categories, &selected, "AI", true);
        assert_eq!(
            category_status(&catalog.categories, &selected, &chat),
            Checked::True
        );
        assert_eq!(selected.len(), 2);

        // Reloading a catalog that dropped AI removes stale keys and clamps
        // the remaining selection to valid categories.
        let ui = category_key("", "UI");
        selected.insert(ui.clone());
        let mut replaced = catalog.clone();
        replaced.categories.retain(|category| category.name != "AI");
        replaced.categories.push(OhpmCategory {
            name: "测试".into(),
            name_en: Some("Test".into()),
            packages: vec!["tool-cli".into()],
            children: Vec::new(),
        });
        let changed = normalize_selection(&replaced.categories, &mut selected);
        assert!(changed);
        assert_eq!(selected, BTreeSet::from([ui]));
        assert!(!normalize_selection(&replaced.categories, &mut selected));
    }

    #[test]
    fn category_filter_combines_keyword_multi_select_and_pagination() {
        let catalog = catalog();
        let ai = category_key("AI", "模型");
        let ui = category_key("", "UI");
        let selected = BTreeSet::from([ai.clone(), ui.clone()]);

        let first = category_page(&catalog, &selected, "", 1);
        assert_eq!(first.total, 13);
        assert_eq!(first.pages, 2);
        assert_eq!(first.page, 1);
        assert_eq!(first.rows.len(), 10);
        assert_eq!(first.rows[0].name, "ai-00");

        let second = category_page(&catalog, &selected, "", 2);
        assert_eq!(second.page, 2);
        assert_eq!(second.rows.len(), 3);
        assert_eq!(second.rows[2].name, "ui-button");
        // Out-of-range pages clamp to the last page.
        assert_eq!(category_page(&catalog, &selected, "", 99).page, 2);

        let keyword = category_page(&catalog, &BTreeSet::from([ai.clone()]), "AI-11", 1);
        assert_eq!(keyword.total, 1);
        assert_eq!(keyword.rows[0].name, "ai-11");
        let combined = category_page(&catalog, &BTreeSet::from([ui]), "ui", 1);
        assert_eq!(combined.total, 1);
        assert_eq!(combined.rows[0].name, "ui-button");
        // Selecting a different subset resets to the first page and never
        // leaks packages from unselected categories.
        let none = category_page(&catalog, &BTreeSet::new(), "tool", 1);
        assert_eq!(none.total, 1);
        assert_eq!(none.rows[0].name, "tool-cli");
    }
}
