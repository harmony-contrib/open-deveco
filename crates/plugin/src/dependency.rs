//! Resolve only against the current installed snapshot. Dependency discovery
//! never writes approval flags, installs code or executes a plugin.
use crate::api::{Dependency, DependencyState, PluginInfo};
use semver::{Version, VersionReq};
use std::collections::BTreeMap;

pub(super) fn resolve(plugins: &mut [PluginInfo]) {
    if plugins.iter().all(|p| p.dependencies.is_empty()) {
        return;
    }
    let index: BTreeMap<_, _> = plugins
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    let versions: Vec<_> = plugins
        .iter()
        .map(|p| Version::parse(&p.version).ok())
        .collect();
    let mut graph = vec![Vec::new(); plugins.len()];
    for (i, plugin) in plugins.iter_mut().enumerate() {
        for dep in &mut plugin.dependencies {
            let Some(&target) = index.get(&dep.id) else {
                continue;
            };
            let Some(version) = &versions[target] else {
                dep.state = DependencyState::Blocked;
                continue;
            };
            dep.installed_version = Some(version.to_string());
            if !VersionReq::parse(&dep.version)
                .expect("validated requirement")
                .matches(version)
            {
                dep.state = DependencyState::Incompatible;
            } else if !dep.optional {
                graph[i].push(target);
            }
        }
    }

    // Strongly connected components distinguish actual cycles from plugins
    // that merely depend on a cycle. Optional edges cannot block activation.
    let (order, component) = components(&graph);
    for &i in &order {
        let mut dependencies = std::mem::take(&mut plugins[i].dependencies);
        for dep in dependencies.iter_mut().filter(|d| !d.optional) {
            if let Some(&target) = index.get(&dep.id) {
                dep.state = status(dep, &plugins[target], component[i] == component[target]);
            }
        }
        if let Some(dep) = dependencies
            .iter()
            .find(|d| !d.optional && d.state != DependencyState::Active)
        {
            plugins[i].enabled = false;
            plugins[i].error.get_or_insert_with(|| {
                format!(
                    "Required plugin {} {}: {:?} (installed: {})",
                    dep.id,
                    dep.version,
                    dep.state,
                    dep.installed_version.as_deref().unwrap_or("none")
                )
            });
        }
        plugins[i].dependencies = dependencies;
    }
    // Resolve optional dependencies only after all required edges settle.
    for i in 0..plugins.len() {
        let mut dependencies = std::mem::take(&mut plugins[i].dependencies);
        for dep in dependencies.iter_mut().filter(|d| d.optional) {
            if let Some(&target) = index.get(&dep.id) {
                dep.state = status(dep, &plugins[target], false);
            }
        }
        plugins[i].dependencies = dependencies;
    }
}

fn status(dep: &Dependency, target: &PluginInfo, cycle: bool) -> DependencyState {
    use DependencyState::*;
    if dep.state == Incompatible {
        Incompatible
    } else if cycle {
        Cycle
    } else if target.enabled {
        Active
    } else if target.authorized || target.error.is_some() {
        Blocked
    } else {
        Disabled
    }
}

// Iterative Kosaraju. An arbitrarily long chain cannot exhaust the host stack.
fn components(graph: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let mut incoming = vec![Vec::new(); graph.len()];
    let mut seen = vec![false; graph.len()];
    let mut order = Vec::with_capacity(graph.len());
    for root in 0..graph.len() {
        let mut stack = vec![(root, false)];
        while let Some((node, exiting)) = stack.pop() {
            if exiting {
                order.push(node);
            } else if !seen[node] {
                seen[node] = true;
                stack.push((node, true));
                for &child in &graph[node] {
                    incoming[child].push(node);
                    stack.push((child, false));
                }
            }
        }
    }
    let mut component = vec![usize::MAX; graph.len()];
    for &root in order.iter().rev() {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if component[node] == usize::MAX {
                component[node] = root;
                stack.extend_from_slice(&incoming[node]);
            }
        }
    }
    (order, component)
}
