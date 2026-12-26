//! V8 / ArkCompiler CPU profiles, including CDP response envelopes.
use open_deveco_core::{
    CoreError, CoreResult, FlameNode, ProfileHotspot, ProfileReport, ProfileSampleKind,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidInput(msg.into())
}
fn id(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
fn coordinate(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok()?.checked_add(1)
}

pub fn parse_cpuprofile_json(raw_json: &str) -> CoreResult<ProfileReport> {
    let root: Value =
        serde_json::from_str(raw_json).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let profile = root
        .get("profile")
        .or_else(|| root.pointer("/result/profile"))
        .unwrap_or(&root);
    let input = profile["nodes"]
        .as_array()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| invalid("Missing CPU nodes"))?;
    let mut nodes = Vec::with_capacity(input.len());
    let mut ids = HashMap::with_capacity(input.len());
    let mut parents = HashMap::new();
    let mut hits = Vec::new();
    for n in input {
        let nid = id(&n["id"]).ok_or_else(|| invalid("Missing CPU node ID"))?;
        if ids.insert(nid, nodes.len()).is_some() {
            return Err(invalid("Duplicate CPU node ID"));
        }
        let frame = n.get("callFrame").unwrap_or(n);
        let symbol = frame["functionName"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("(anonymous)");
        let url = frame["url"].as_str().unwrap_or_default().trim();
        let name = if url.is_empty() && symbol.starts_with('(') && symbol.ends_with(')') {
            "runtime"
        } else {
            url.strip_prefix("file://").unwrap_or(url)
        };
        nodes.push(FlameNode {
            symbol: symbol.into(),
            module_name: name.into(),
            line: coordinate(&frame["lineNumber"]),
            column: coordinate(&frame["columnNumber"]),
            ..Default::default()
        });
        hits.push(n["hitCount"].as_u64().unwrap_or_default());
        if let Some(p) = id(&n["parent"]) {
            parents.entry(nid).or_insert(p);
        }
        if let Some(children) = n["children"].as_array() {
            for c in children.iter().filter_map(id) {
                if let Some(previous) = parents.insert(c, nid)
                    && previous != nid
                {
                    return Err(invalid("Ambiguous CPU call tree"));
                }
            }
        }
    }
    let mut roots = Vec::new();
    for (&nid, &i) in &ids {
        match parents.get(&nid).and_then(|p| ids.get(p)) {
            Some(&p) => {
                nodes[p].children.push(i);
                nodes[i].parent = Some(p);
            }
            None => roots.push(i),
        }
    }
    roots.sort_unstable();
    for n in &mut nodes {
        n.children.sort_unstable()
    }
    let span = (profile["endTime"].as_f64().unwrap_or_default()
        - profile["startTime"].as_f64().unwrap_or_default())
    .max(0.0);
    let samples = match profile.get("samples") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(_) => return Err(invalid("Invalid CPU samples field")),
    };
    let deltas = profile["timeDeltas"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut count = 0u64;
    if samples.is_empty() {
        for h in &hits {
            count = count
                .checked_add(*h)
                .ok_or_else(|| invalid("CPU count overflow"))?;
        }
        let step = if span > 0.0 && count > 0 {
            span / count as f64 / 1000.0
        } else {
            1.0
        };
        for (node, h) in nodes.iter_mut().zip(hits) {
            node.self_ms = h as f64 * step;
        }
    } else {
        let step = if span > 0.0 {
            span / samples.len() as f64 / 1000.0
        } else {
            1.0
        };
        let have_time = deltas.iter().any(|v| v.as_f64().is_some_and(|v| v > 0.));
        let mut invalid_samples = 0usize;
        let mut first_invalid: Option<String> = None;
        for (i, sample) in samples.iter().enumerate() {
            let Some(&index) = id(sample).and_then(|n| ids.get(&n)) else {
                invalid_samples += 1;
                if first_invalid.is_none() {
                    first_invalid = Some(sample.to_string());
                }
                continue;
            };
            count += 1;
            let dt = if have_time {
                deltas
                    .get(i)
                    .and_then(Value::as_f64)
                    .map(|us| us.max(0.0) / 1000.0)
                    .unwrap_or(step)
            } else {
                step
            };
            nodes[index].self_ms += dt;
        }
        if invalid_samples > 0 {
            return Err(invalid(&format!(
                "Invalid CPU sample reference: {invalid_samples} of {} sample(s) reference missing node ID (first: {})",
                samples.len(),
                first_invalid.unwrap_or_default()
            )));
        }
    }
    aggregate(nodes, roots, span / 1000.0, count, ProfileSampleKind::Cpu)
}

// Aggregate a node once per callsite rather than walking its ancestors for every
// sample. Recursive functions contribute inclusive time only at their outermost call.
pub(super) fn aggregate(
    mut nodes: Vec<FlameNode>,
    roots: Vec<usize>,
    span: f64,
    count: u64,
    kind: ProfileSampleKind,
) -> CoreResult<ProfileReport> {
    let mut times: HashMap<(String, String), (f64, f64)> = HashMap::new();
    let mut active = HashSet::new();
    let mut stack: Vec<_> = roots.iter().map(|&i| (i, None)).collect();
    let mut seen = 0;
    let sampled = nodes.iter().map(|n| n.self_ms).sum::<f64>();
    if !sampled.is_finite() || !span.is_finite() {
        return Err(invalid("CPU duration overflow"));
    }
    while let Some((i, exit)) = stack.pop() {
        let n = &nodes[i];
        let key = (n.symbol.clone(), n.module_name.clone());
        if let Some(outermost) = exit {
            let total = n.self_ms + n.children.iter().map(|&c| nodes[c].total_ms).sum::<f64>();
            let entry = times.entry(key.clone()).or_default();
            entry.0 += n.self_ms;
            if outermost {
                entry.1 += total;
                active.remove(&key);
            }
            nodes[i].total_ms = total;
        } else {
            seen += 1;
            stack.push((i, Some(active.insert(key))));
            stack.extend(n.children.iter().map(|&c| (c, None)));
        }
    }
    if seen != nodes.len() {
        return Err(invalid("Cyclic CPU call tree"));
    }
    let mut hotspots: Vec<_> = times
        .into_iter()
        .filter(|((name, _), (own, total))| *total > 0.0 && (name != "(root)" || *own > 0.0))
        .map(
            |((symbol, module_name), (self_ms, total_ms))| ProfileHotspot {
                symbol,
                module_name,
                self_ms,
                total_ms,
                percent: (self_ms * 100.0 / sampled) as f32,
            },
        )
        .collect();
    hotspots.sort_by(|a, b| {
        b.self_ms
            .total_cmp(&a.self_ms)
            .then_with(|| b.total_ms.total_cmp(&a.total_ms))
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.module_name.cmp(&b.module_name))
    });
    let duration = if span > 0.0 { span } else { sampled };
    let duration_ms = if duration > 0.0 {
        duration.round().max(1.0) as u64
    } else {
        0
    };
    Ok(ProfileReport {
        kind: Some(kind),
        duration_ms,
        summary: format!(
            "Parsed {} CPU hotspot(s) from {count} sample(s) ({duration_ms} ms)",
            hotspots.len()
        ),
        hotspots,
        flame_nodes: nodes,
        flame_roots: roots,
        ..Default::default()
    })
}

/// HiPerf calendar time is not a per-thread metric. Normalize event weights
/// by the requested sample frequency to show estimated on-CPU milliseconds.
pub(super) fn native(raw: &str) -> CoreResult<ProfileReport> {
    let data: Value =
        serde_json::from_str(raw).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let mut nodes: Vec<FlameNode> = vec![];
    let mut roots = vec![];
    let mut count = 0u64;
    for config in data["recordSampleInfo"].as_array().into_iter().flatten() {
        for process in config["processes"].as_array().into_iter().flatten() {
            for thread in process["threads"].as_array().into_iter().flatten() {
                let events = thread["eventCount"].as_f64().unwrap_or_default();
                let samples = thread["sampleCount"].as_u64().unwrap_or_default();
                if events <= 0.0 || samples == 0 {
                    continue;
                }
                count = count.saturating_add(samples);
                let mut stack = vec![(&thread["CallOrder"], None::<usize>)];
                while let Some((item, parent)) = stack.pop() {
                    let function = &data["SymbolMap"][item["symbol"].to_string()];
                    let name = function["symbol"]
                        .as_str()
                        .or_else(|| item["funcName"].as_str())
                        .unwrap_or("(unknown)");
                    let module = function["file"]
                        .as_u64()
                        .and_then(|i| data["symbolsFileList"][i as usize].as_str())
                        .unwrap_or_default();
                    let idx = nodes.len();
                    if let Some(p) = parent {
                        nodes[p].children.push(idx)
                    } else {
                        roots.push(idx)
                    }
                    nodes.push(FlameNode {
                        parent,
                        virtual_address: function
                            .get("vaddr")
                            .or_else(|| item.get("vaddr"))
                            .and_then(|v| {
                                v.as_u64().or_else(|| {
                                    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16)
                                        .ok()
                                })
                            }),
                        symbol: if parent.is_none() {
                            format!("TID {}", thread["tid"])
                        } else {
                            name.to_owned()
                        },
                        module_name: module.to_owned(),
                        self_ms: item["selfEvents"].as_f64().unwrap_or_default()
                            * samples as f64
                            * 10.0
                            / events,
                        ..Default::default()
                    });
                    for child in item["callStack"].as_array().into_iter().flatten() {
                        stack.push((child, Some(idx)));
                    }
                }
            }
        }
    }
    if nodes.iter().all(|n| n.self_ms == 0.0) {
        return Err(invalid("No HiPerf call stacks"));
    }
    aggregate(nodes, roots, 0.0, count, ProfileSampleKind::NativeCpu)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captures_call_sites_and_rejects_cycles() {
        let r=parse_cpuprofile_json(r#"{"nodes":[{"id":1,"children":[3]},{"id":3,"callFrame":{"lineNumber":0,"columnNumber":5,"functionName":"foo"}}],"samples":[3,1],"timeDeltas":[1250,250]}"#).unwrap();
        assert_eq!(r.flame_roots, [0]);
        assert_eq!(r.flame_nodes[0].children, [1]);
        assert_eq!(r.flame_nodes[0].total_ms, 1.5);
        assert_eq!(r.flame_nodes[1].self_ms, 1.25);
        assert_eq!(r.flame_nodes[1].line, Some(1));
        assert!(parse_cpuprofile_json(r#"{"nodes":[{"id":1,"children":[1]}]}"#).is_err());
    }
    #[test]
    fn all_sample_costs_match_a_per_sample_stack_walk() {
        let nodes:Vec<_>=(1..=255usize).map(|i|serde_json::json!({"id":i,"parent":i/2,"callFrame":{"functionName":format!("render{i}")}})).collect();
        let samples: Vec<_> = (0..100000).map(|i| 128 + i % 128).collect();
        let mut own = [0u32; 256];
        let mut total = [0u32; 256];
        for &leaf in &samples {
            own[leaf] += 1;
            let mut node = leaf;
            while node > 0 {
                total[node] += 1;
                node /= 2;
            }
        }
        let raw =
            serde_json::json!({"nodes":nodes,"samples":samples,"timeDeltas":vec![1000;100000]})
                .to_string();
        let r = parse_cpuprofile_json(&raw).unwrap();
        assert_eq!(r.duration_ms, 100000);
        assert_eq!(r.hotspots.len(), 255);
        for h in r.hotspots {
            let i: usize = h.symbol.strip_prefix("render").unwrap().parse().unwrap();
            assert_eq!(h.self_ms, f64::from(own[i]));
            assert_eq!(h.total_ms, f64::from(total[i]));
            assert_eq!(r.flame_nodes[i - 1].total_ms, h.total_ms);
        }
    }

    #[test]
    fn native_maps_sample_weights_to_symbols() {
        let r=native(r#"{"SymbolMap":{"7":{"symbol":"foo","file":0}},"symbolsFileList":["lib.so"],"recordSampleInfo":[{"processes":[{"threads":[{"eventCount":55,"sampleCount":2,"tid":4,"CallOrder":{"callStack":[{"symbol":7,"selfEvents":55}]}}]}]}]}"#).unwrap();
        assert_eq!(r.hotspots[0].symbol, "foo");
        assert_eq!(r.hotspots[0].self_ms, 20.);
    }

    #[test]
    fn rejects_invalid_sample_references_while_keeping_empty_and_hit_count_valid() {
        // All samples invalid -> rejected with explicit error.
        let all_invalid = parse_cpuprofile_json(
            r#"{"nodes":[{"id":1,"callFrame":{"functionName":"only"}}],"samples":[999]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(all_invalid.contains("1 of 1"), "{all_invalid}");
        assert!(all_invalid.contains("999"), "{all_invalid}");

        // Partially invalid samples -> rejected rather than silently skewed.
        let partial_invalid = parse_cpuprofile_json(
            r#"{"nodes":[{"id":1,"callFrame":{"functionName":"only"}}],"samples":[1,999,1]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(partial_invalid.contains("1 of 3"), "{partial_invalid}");
        assert!(partial_invalid.contains("999"), "{partial_invalid}");

        // Non-array samples field -> rejected.
        assert!(
            parse_cpuprofile_json(
                r#"{"nodes":[{"id":1,"callFrame":{"functionName":"only"}}],"samples":"bad"}"#
            )
            .is_err()
        );

        // Legitimate hitCount-only report without samples -> accepted.
        let hit_only = parse_cpuprofile_json(
            r#"{"nodes":[{"id":1,"hitCount":4,"callFrame":{"functionName":"busy"}}],"startTime":0,"endTime":4000}"#,
        )
        .unwrap();
        assert_eq!(hit_only.hotspots.len(), 1);
        assert_eq!(hit_only.hotspots[0].symbol, "busy");
        assert_eq!(hit_only.hotspots[0].self_ms, 4.0);

        // Legitimate empty sample report (no samples, zero hitCount) -> accepted.
        let empty = parse_cpuprofile_json(
            r#"{"nodes":[{"id":1,"callFrame":{"functionName":"idle"}}],"samples":[]}"#,
        )
        .unwrap();
        assert!(empty.hotspots.is_empty());
        assert_eq!(empty.duration_ms, 0);
    }
}
