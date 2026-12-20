//! V8 and Ark heap snapshots. Field positions come from the snapshot itself.
use open_deveco_core::{
    CoreError, CoreResult, HeapClass, HeapDominator, HeapEdges, HeapSnapshotReport,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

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
    let id = meta.node_fields.iter().position(|f| f == "id");
    let native = meta.node_fields.iter().position(|f| f == "native_size");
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
    let mut graph = Graph::new(count)?;
    let mut cursor = edges.chunks_exact(edge_stride);
    for (i, node) in nodes.chunks_exact(stride).enumerate() {
        let label = strings
            .get(node[name] as usize)
            .ok_or_else(|| invalid("string index"))?;
        let class = graph.class(label);
        graph.object(
            class,
            id.map_or(i as u64, |j| node[j]),
            node[size],
            native.map_or(0, |j| node[j]),
        )?;
        for _ in 0..node[refs] {
            let edge = cursor.next().ok_or_else(|| invalid("missing edge"))?;
            let idx = usize::try_from(edge[dest]).map_err(|_| invalid("edge offset"))?;
            if idx >= nodes.len() || !idx.is_multiple_of(stride) {
                return Err(invalid("unaligned edge"));
            }
            if Some(edge[ty]) != weak {
                graph.edge(i, idx / stride);
            }
        }
    }
    if cursor.next().is_some() {
        return Err(invalid("excess edges"));
    }
    drop(edges);
    drop(nodes);
    graph.report()
}

/// The JSON and rawheap readers feed the same arena. Edges are strong references
/// in snapshot order, which also breaks ties for equally short retaining paths.
pub(super) struct Graph {
    class_ids: HashMap<String, usize>,
    owner: Vec<usize>,
    ids: Vec<u64>,
    native: Vec<u64>,
    total_native: u64,
    weights: Vec<u64>,
    outgoing: Vec<Vec<usize>>,
    total: u64,
}

impl Graph {
    pub(super) fn new(count: usize) -> CoreResult<Self> {
        let mut graph = Self {
            class_ids: HashMap::new(),
            owner: Vec::new(),
            ids: Vec::new(),
            native: Vec::new(),
            total_native: 0,
            weights: Vec::new(),
            outgoing: Vec::new(),
            total: 0,
        };
        for result in [
            graph.owner.try_reserve_exact(count),
            graph.ids.try_reserve_exact(count),
            graph.native.try_reserve_exact(count),
            graph.weights.try_reserve_exact(count),
            graph.outgoing.try_reserve_exact(count),
        ] {
            result.map_err(|_| invalid("graph exceeds available memory"))?;
        }
        graph.outgoing.resize_with(count, Vec::new);
        Ok(graph)
    }

    pub(super) fn class(&mut self, name: &str) -> usize {
        if let Some(&id) = self.class_ids.get(name) {
            return id;
        }
        let id = self.class_ids.len();
        self.class_ids.insert(name.to_owned(), id);
        id
    }

    pub(super) fn object(
        &mut self,
        class: usize,
        id: u64,
        size: u64,
        native: u64,
    ) -> CoreResult<()> {
        self.total = self
            .total
            .checked_add(size)
            .filter(|s| *s <= i64::MAX as u64)
            .ok_or_else(|| invalid("size overflow"))?;
        self.total_native = self
            .total_native
            .checked_add(native)
            .ok_or_else(|| invalid("native size overflow"))?;
        self.owner.push(class);
        self.ids.push(id);
        self.native.push(native);
        self.weights.push(size);
        Ok(())
    }

    pub(super) fn edge(&mut self, source: usize, target: usize) {
        self.outgoing[source].push(target);
    }

    pub(super) fn report(self) -> CoreResult<HeapSnapshotReport> {
        let Self {
            class_ids,
            owner,
            mut weights,
            ids,
            mut native,
            total_native,
            outgoing,
            total,
        } = self;
        let count = owner.len();
        if count == 0 || count != outgoing.len() {
            return Err(invalid("incomplete graph"));
        }
        let mut classes = vec![HeapClass::default(); class_ids.len()];
        for (name, id) in class_ids {
            classes[id].name = name;
        }
        let (fields, references) = adjacency(outgoing)?;
        let paths = shortest_paths(&fields, count);
        for i in 0..count {
            let class = &mut classes[owner[i]];
            class.count += 1;
            class.shallow_bytes += weights[i];
            class.native_bytes += native[i];
            if let Some(d) = paths[i].distance {
                class.distance = Some(d.min(class.distance.unwrap_or(u32::MAX)));
            }
        }
        let (order, dom) = dominators(&fields, &references, count);
        // Aggregate subtrees bottom-up. For a class, count only disjoint topmost
        // subtrees so that nested instances of one class don't count bytes twice.
        let mut outgoing = vec![Vec::new(); count];
        for &i in order.iter().rev().take(order.len() - 1) {
            let parent = dom[i];
            weights[parent] += weights[i];
            native[parent] += native[i];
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
                classes[k].retained_native_bytes += native[i];
            }
            nested[k] += 1;
            stack.push((i, true));
            stack.extend(outgoing[i].iter().map(|&child| (child, false)));
        }
        let labels: Vec<std::sync::Arc<str>> =
            classes.iter().map(|c| c.name.as_str().into()).collect();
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
                    object_id: ids[i],
                    distance: paths[i].distance,
                    dominator: (i != 0 && dom[i] != usize::MAX).then_some(dom[i]),
                    native_bytes: native[i] - children.iter().map(|&j| native[j]).sum::<u64>(),
                    retained_native_bytes: native[i],
                    retainer: paths[i].parent,
                    children,
                }
            })
            .collect();
        classes.sort_by_key(|c| std::cmp::Reverse(c.shallow_bytes));
        Ok(HeapSnapshotReport {
            fields: fields.into(),
            references: references.into(),
            dominators,
            objects: count as u64,
            shallow_bytes: total,
            native_bytes: total_native,
            classes,
            compared: false,
        })
    }
}

// Keep the original edges for both algorithms and the inspector. Compact
// each direction into a flat u32 array instead of retaining per-node vectors.
fn adjacency(rows: Vec<Vec<usize>>) -> CoreResult<(HeapEdges, HeapEdges)> {
    let count = rows.len();
    let edges = rows.iter().map(Vec::len).sum::<usize>();
    if count > u32::MAX as usize || edges > u32::MAX as usize {
        return Err(invalid("reference graph exceeds index limit"));
    }
    let mut fields = HeapEdges {
        offsets: Vec::with_capacity(count + 1),
        objects: Vec::with_capacity(edges),
    };
    let mut references = HeapEdges {
        offsets: vec![0; count + 1],
        objects: Vec::new(),
    };
    fields.offsets.push(0);
    for row in rows {
        for i in row {
            fields.objects.push(i as u32);
            references.offsets[i] += 1;
        }
        fields.offsets.push(fields.objects.len() as u32);
    }
    // Start with cumulative ends. Filling backwards leaves the range starts
    // in place and preserves snapshot order without a second cursor array.
    let mut end = 0;
    for cursor in &mut references.offsets {
        end += *cursor;
        *cursor = end;
    }
    references.objects.resize(edges, 0);
    for i in (0..count).rev() {
        for &child in fields.get(i).iter().rev() {
            let cursor = &mut references.offsets[child as usize];
            *cursor -= 1;
            references.objects[*cursor as usize] = i as u32;
        }
    }
    Ok((fields, references))
}

// Dominator parents need not be direct referrers. Record one predecessor
// per object on the original graph before reusing it for the dominator tree.
#[derive(Clone, Default)]
struct Path {
    parent: Option<usize>,
    distance: Option<u32>,
}

fn shortest_paths(outgoing: &HeapEdges, count: usize) -> Vec<Path> {
    let mut paths = vec![Path::default(); count];
    paths[0].distance = Some(0);
    let mut queue = VecDeque::from([0usize]);
    while let Some(i) = queue.pop_front() {
        for &child in outgoing.get(i) {
            let child = child as usize;
            if paths[child].distance.is_none() {
                paths[child].parent = Some(i);
                paths[child].distance = paths[i].distance.map(|d| d + 1);
                queue.push_back(child);
            }
        }
    }
    paths
}

// Cooper-Harvey-Kennedy immediate dominators. RPO and the explicit DFS stack
// keep a long retaining path off the native call stack.
fn dominators(outgoing: &HeapEdges, incoming: &HeapEdges, n: usize) -> (Vec<usize>, Vec<usize>) {
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    while let Some((i, next)) = stack.pop() {
        if let Some(&child) = outgoing.get(i).get(next) {
            let child = child as usize;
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
            let mut preds = incoming
                .get(i)
                .iter()
                .map(|&i| i as usize)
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
        assert_eq!(r.fields.get(3), &[4]);
        assert_eq!(r.references.get(4), &[2, 3]);
        assert_eq!(r.references.get(2), &[1]);
        assert!(r.fields.get(usize::MAX).is_empty());
        assert_eq!(r.retainers(4), [4, 3, 0]);
        assert_eq!(r.retainers(2), [2, 1, 0]);
        assert_eq!(r.retainers(0), [0]);
        assert!(r.retainers(5).is_empty());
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
    fn native_sizes_and_ids_remain_distinct_from_shallow_weights_and_ordinals() {
        let mut graph = Graph::new(4).unwrap();
        let root = graph.class("root");
        let class = graph.class("Cache");
        graph.object(root, 1, 0, 0).unwrap();
        graph.object(class, 73, 10, 8).unwrap();
        graph.object(class, 93, 20, 32).unwrap();
        graph.object(class, 101, 1, 7).unwrap();
        graph.edge(0, 1);
        graph.edge(1, 2);
        let report = graph.report().unwrap();
        let child = &report.dominators[2];
        assert_eq!(
            (child.object_id, child.distance, child.dominator),
            (93, Some(2), Some(1))
        );
        assert_eq!(report.dominators[1].retained_native_bytes, 40);
        assert_eq!(report.dominators[3].distance, None);
        assert_eq!(report.classes[0].retained_native_bytes, 40);
        assert_eq!(report.classes[0].distance, Some(1));
        assert_eq!((report.shallow_bytes, report.native_bytes), (31, 47));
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
