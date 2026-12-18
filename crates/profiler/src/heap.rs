//! V8 and Ark heap snapshots. Field positions come from the snapshot itself.
use open_deveco_core::{CoreError, CoreResult, HeapClass, HeapDominator, HeapSnapshotReport};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Deserialize)]
struct Dump {
    snapshot: Header,
    nodes: Vec<u64>,
    edges: Vec<u64>,
    strings: Vec<String>,
}
#[derive(Deserialize)]
struct Header {
    meta: Meta,
    node_count: Option<usize>,
    edge_count: Option<usize>,
}
#[derive(Deserialize)]
struct Meta {
    node_fields: Vec<String>,
    edge_fields: Vec<String>,
    #[serde(default)]
    edge_types: Vec<Value>,
}
fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidInput(format!("Heap snapshot: {msg}"))
}
fn field(names: &[String], key: &str) -> CoreResult<usize> {
    names
        .iter()
        .position(|f| f == key)
        .ok_or_else(|| invalid(key))
}

pub(super) fn parse(raw: &str) -> CoreResult<HeapSnapshotReport> {
    let Dump {
        snapshot,
        nodes,
        edges,
        strings,
    } = serde_json::from_str(raw).map_err(|e| invalid(&e.to_string()))?;
    let meta = snapshot.meta;
    let name = field(&meta.node_fields, "name")?;
    let size = field(&meta.node_fields, "self_size")?;
    let refs = field(&meta.node_fields, "edge_count")?;
    let dest = field(&meta.edge_fields, "to_node")?;
    let ty = field(&meta.edge_fields, "type")?;
    let weak = meta
        .edge_types
        .get(ty)
        .and_then(Value::as_array)
        .and_then(|a| a.iter().position(|s| s == "weak"))
        .map(|i| i as u64);
    let stride = meta.node_fields.len();
    let edge_stride = meta.edge_fields.len();
    let count = nodes.len() / stride;
    let edge_count = edges.len() / edge_stride;
    if count == 0
        || !nodes.len().is_multiple_of(stride)
        || !edges.len().is_multiple_of(edge_stride)
        || snapshot.node_count.is_some_and(|n| n != count)
        || snapshot.edge_count.is_some_and(|n| n != edge_count)
    {
        return Err(invalid("inconsistent record count"));
    }
    let mut classes = Vec::<HeapClass>::new();
    let mut class_ids = HashMap::<&str, usize>::new();
    let mut owner = Vec::with_capacity(count);
    let mut total = 0u64;
    let mut weights = Vec::with_capacity(count);
    let mut outgoing = vec![Vec::new(); count];
    let mut incoming = vec![Vec::new(); count];
    let mut cursor = edges.chunks_exact(edge_stride);
    for (i, node) in nodes.chunks_exact(stride).enumerate() {
        let label = strings
            .get(node[name] as usize)
            .ok_or_else(|| invalid("string index"))?;
        let class_id = *class_ids.entry(label.as_str()).or_insert_with(|| {
            let index = classes.len();
            classes.push(HeapClass {
                name: label.clone(),
                ..Default::default()
            });
            index
        });
        owner.push(class_id);
        total = total
            .checked_add(node[size])
            .filter(|s| *s <= i64::MAX as u64)
            .ok_or_else(|| invalid("size overflow"))?;
        classes[class_id].count += 1;
        classes[class_id].shallow_bytes += node[size];
        weights.push(node[size]);
        for _ in 0..node[refs] {
            let edge = cursor.next().ok_or_else(|| invalid("missing edge"))?;
            let idx = usize::try_from(edge[dest]).map_err(|_| invalid("edge offset"))?;
            if idx >= nodes.len() || !idx.is_multiple_of(stride) {
                return Err(invalid("unaligned edge"));
            }
            if Some(edge[ty]) != weak {
                outgoing[i].push(idx / stride);
                incoming[idx / stride].push(i);
            }
        }
    }
    if cursor.next().is_some() {
        return Err(invalid("excess edges"));
    }
    drop(edges);
    drop(nodes);
    let (order, dom) = dominators(&outgoing, &incoming);
    drop(incoming);
    // Aggregate subtrees bottom-up. For a class, count only disjoint topmost
    // subtrees so that nested instances of one class don't count bytes twice.
    for children in &mut outgoing {
        children.clear();
    }
    for &i in order.iter().rev().take(order.len() - 1) {
        let parent = dom[i];
        weights[parent] += weights[i];
        outgoing[parent].push(i);
    }
    let mut nested = vec![0; classes.len()];
    let mut stack = vec![(0, false)];
    while let Some((i, exit)) = stack.pop() {
        let k = owner[i];
        if exit {
            nested[k] -= 1;
            continue;
        }
        if nested[k] == 0 {
            classes[k].retained_bytes += weights[i];
        }
        nested[k] += 1;
        stack.push((i, true));
        stack.extend(outgoing[i].iter().map(|&child| (child, false)));
    }
    let labels: Vec<std::sync::Arc<str>> = classes.iter().map(|c| c.name.as_str().into()).collect();
    let dominators = outgoing
        .into_iter()
        .enumerate()
        .map(|(i, mut children)| {
            children.sort_unstable_by_key(|&j| std::cmp::Reverse(weights[j]));
            let shallow_bytes = weights[i] - children.iter().map(|&j| weights[j]).sum::<u64>();
            HeapDominator {
                class_name: labels[owner[i]].clone(),
                shallow_bytes,
                retained_bytes: weights[i],
                children,
            }
        })
        .collect();
    classes.sort_by_key(|c| std::cmp::Reverse(c.shallow_bytes));
    Ok(HeapSnapshotReport {
        dominators,
        objects: count as u64,
        shallow_bytes: total,
        classes,
        compared: false,
    })
}

// Cooper-Harvey-Kennedy immediate dominators. RPO and the explicit DFS stack
// keep a long retaining path off the native call stack.
fn dominators(outgoing: &[Vec<usize>], incoming: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let n = outgoing.len();
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    while let Some((i, next)) = stack.pop() {
        if let Some(&child) = outgoing[i].get(next) {
            stack.push((i, next + 1));
            if !std::mem::replace(&mut seen[child], true) {
                stack.push((child, 0));
            }
        } else {
            order.push(i);
        }
    }
    order.reverse();
    let mut rank = vec![0; n];
    for (i, &node) in order.iter().enumerate() {
        rank[node] = i;
    }
    let mut parent = vec![usize::MAX; n];
    parent[0] = 0;
    loop {
        let mut changed = false;
        for &i in &order[1..] {
            let mut preds = incoming[i]
                .iter()
                .copied()
                .filter(|&p| parent[p] != usize::MAX);
            let mut common = preds.next().expect("DFS parent comes before child");
            for mut p in preds {
                while p != common {
                    if rank[p] > rank[common] {
                        p = parent[p]
                    } else {
                        common = parent[common]
                    }
                }
            }
            if common != parent[i] {
                parent[i] = common;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    (order, parent)
}

pub(super) fn compare(
    before: &HeapSnapshotReport,
    after: &HeapSnapshotReport,
) -> HeapSnapshotReport {
    let mut old: HashMap<_, _> = before
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let mut result = after.clone();
    result.compared = true;
    let empty = HeapClass::default();
    for c in &mut result.classes {
        let prev = old.remove(c.name.as_str()).unwrap_or(&empty);
        c.count_delta = c.count as i64 - prev.count as i64;
        c.shallow_delta = c.shallow_bytes as i64 - prev.shallow_bytes as i64;
        c.retained_delta = c.retained_bytes as i64 - prev.retained_bytes as i64;
    }
    for old in old.into_values() {
        result.classes.push(HeapClass {
            name: old.name.clone(),
            count_delta: -(old.count as i64),
            shallow_delta: -(old.shallow_bytes as i64),
            retained_delta: -(old.retained_bytes as i64),
            ..Default::default()
        });
    }
    result.classes.sort_by(|a, b| {
        b.shallow_delta
            .cmp(&a.shallow_delta)
            .then_with(|| a.name.cmp(&b.name))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    // root -> A -> A -> shared, root -> B -> shared, B -(weak)-> A.
    const HEAP: &str = r#"{"snapshot":{"meta":{"node_fields":["name","edge_count","self_size"],"edge_fields":["to_node","type"],"edge_types":["node",["property","weak"]]}},"nodes":[0,2,0,1,1,30,1,1,20,2,2,10,3,0,1],"strings":["root","A","B","shared"],"edges":[3,0,9,0,6,0,12,0,12,0,6,1]}"#;
    #[test]
    fn retained_uses_dominators_and_excludes_weak_edges() {
        let r = parse(HEAP).unwrap();
        assert_eq!(r.dominators[0].children, [1, 3, 4]);
        assert_eq!(r.dominators[1].children, [2]);
        assert_eq!(r.dominators[1].shallow_bytes, 30);
        let a = &r.classes[0];
        assert_eq!(
            (a.name.as_str(), a.count, a.shallow_bytes, a.retained_bytes),
            ("A", 2, 50, 50)
        );
        assert_eq!(
            r.classes
                .iter()
                .find(|c| c.name == "root")
                .unwrap()
                .retained_bytes,
            61
        );
        assert!(parse(&HEAP.replace("12,0", "11,0")).is_err());
    }
    #[test]
    fn comparison_tracks_added_and_freed_classes() {
        let first = parse(HEAP).unwrap();
        let second = parse(&HEAP.replace("\"A\"", "\"C\"")).unwrap();
        let delta = compare(&first, &second);
        assert_eq!(delta.classes[0].shallow_delta, 50);
        assert_eq!(delta.classes.last().unwrap().retained_delta, -50);
    }
}
