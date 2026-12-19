//! The configured SDK is the authority for Kit availability. The IDE ships
//! only small declarative examples. Partner information comes from the user.
mod plan;
mod repository;
#[cfg(test)]
mod tests;

use open_deveco_core::{CoreError, CoreResult, kit::*};
pub(super) use plan::plan;
use regex::Regex;
pub(super) use repository::repository;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
    sync::LazyLock,
};

fn invalid(e: impl ToString) -> CoreError {
    CoreError::InvalidInput(e.to_string())
}

fn read(path: &Path) -> CoreResult<String> {
    const LIMIT: u64 = 4 << 20;
    let mut s = String::new();
    fs::File::open(path)
        .map_err(invalid)?
        .take(LIMIT + 1)
        .read_to_string(&mut s)
        .map_err(invalid)?;
    if s.len() as u64 > LIMIT {
        return Err(invalid("Kit input exceeds 4 MiB"));
    }
    Ok(s)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Examples {
    snippets: Vec<KitSnippet>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Partners {
    partners: Vec<PartnerSdk>,
}

fn partners(path: Option<&Path>) -> CoreResult<Vec<PartnerSdk>> {
    let Some(path) = path else { return Ok(vec![]) };
    if !path.try_exists().map_err(invalid)? {
        return Ok(vec![]);
    }
    let entries = toml::from_str::<Partners>(&read(path)?)
        .map_err(invalid)?
        .partners;
    let mut names = BTreeSet::new();
    for sdk in &entries {
        if !repository::valid_dependency(&sdk.package, &sdk.version)
            || sdk.name.trim().is_empty()
            || !names.insert(&sdk.package)
        {
            return Err(invalid("Invalid or duplicate Partner SDK package"));
        }
        if let Some(url) = &sdk.registry {
            repository::check_url(url)?;
        }
    }
    Ok(entries)
}

static EXPORTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\bexport\s+(?:type\s+)?\{([^}]*)\}").unwrap());
static IDENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z_$][a-zA-Z0-9_$]*$").unwrap());

fn exports(source: &str) -> Vec<String> {
    EXPORTS
        .captures_iter(source)
        .flat_map(|caps| caps.get(1).unwrap().as_str().split(','))
        .filter_map(|item| item.split_whitespace().next_back())
        .filter(|name| IDENT.is_match(name))
        .map(String::from)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn catalog(sdk: &Path, path: Option<&Path>) -> CoreResult<KitCatalog> {
    let mut groups = BTreeMap::new();
    let mut declaration_roots = vec![];
    let examples = toml::from_str::<Examples>(include_str!("snippets.toml")).map_err(invalid)?;
    // A workspace-relative path must never supply an SDK or a partner index.
    if sdk.is_absolute() {
        for root in crate::toolchain::sdk_version_roots(sdk).into_iter().chain([
            sdk.to_path_buf(),
            sdk.join("default"),
            sdk.join("default/openharmony"),
            sdk.join("default/hms"),
            sdk.join("openharmony"),
            sdk.join("hms"),
        ]) {
            let dir = root.join("ets/kits");
            if !dir.try_exists().map_err(invalid)? {
                continue;
            }
            if declaration_roots.contains(&root) {
                continue;
            }
            declaration_roots.push(root.clone());
            let hms = root.components().any(|c| c.as_os_str() == "hms");
            for entry in fs::read_dir(dir).map_err(invalid)? {
                let path = entry.map_err(invalid)?.path();
                let Some(kit) = path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .and_then(|s| s.strip_prefix("@kit."))
                    .and_then(|s| s.strip_suffix(".d.ts").or_else(|| s.strip_suffix(".d.ets")))
                    .filter(|s| IDENT.is_match(s))
                else {
                    continue;
                };
                if groups.contains_key(kit) {
                    continue;
                }
                let exports = exports(&read(&path)?);
                let snippets = examples
                    .snippets
                    .iter()
                    .filter(|s| {
                        s.kit == kit && (s.symbol.is_empty() || exports.contains(&s.symbol))
                    })
                    .cloned()
                    .collect();
                groups.insert(
                    kit.to_owned(),
                    KitGroup {
                        name: kit.into(),
                        hms,
                        exports,
                        snippets,
                    },
                );
            }
        }
    }
    Ok(KitCatalog {
        declaration_roots,
        groups: groups.into_values().collect(),
        partners: partners(path)?,
    })
}
