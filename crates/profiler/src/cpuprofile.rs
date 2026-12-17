//! V8 / ArkCompiler `.cpuprofile` JSON 解析与热点函数聚合统计。

use std::collections::{HashMap, HashSet};

use open_deveco_core::{CoreError, CoreResult, ProfileHotspot, ProfileReport, ProfileSampleKind};
use serde_json::Value;

#[derive(Debug, Clone)]
struct CpuNode {
    id: u64,
    symbol: String,
    module_name: String,
    hit_count: u64,
    children: Vec<u64>,
    parent: Option<u64>,
}

#[derive(Debug, Default)]
struct FuncTiming {
    self_us: f64,
    total_us: f64,
}

/// 解析标准 V8 / ArkCompiler `.cpuprofile` JSON（亦兼容 CDP `Profiler.stop` 返回的 `{ "profile": ... }` 包装）。
pub fn parse_cpuprofile_json(raw_json: &str) -> CoreResult<ProfileReport> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "cpuprofile JSON cannot be empty".to_owned(),
        ));
    }

    let root: Value = serde_json::from_str(trimmed)
        .map_err(|err| CoreError::InvalidInput(format!("invalid .cpuprofile JSON: {err}")))?;

    let profile_obj = root
        .get("profile")
        .or_else(|| root.get("result").and_then(|r| r.get("profile")))
        .unwrap_or(&root);

    let nodes_val = profile_obj
        .get("nodes")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            CoreError::InvalidInput("cpuprofile JSON missing 'nodes' array".to_owned())
        })?;

    let mut nodes_by_id: HashMap<u64, CpuNode> = HashMap::with_capacity(nodes_val.len());
    let mut parent_of: HashMap<u64, u64> = HashMap::new();

    for node_val in nodes_val {
        let Some(node) = parse_cpu_node(node_val) else {
            continue;
        };
        for &child_id in &node.children {
            parent_of.insert(child_id, node.id);
        }
        if let Some(pid) = node.parent {
            parent_of.entry(node.id).or_insert(pid);
        }
        nodes_by_id.insert(node.id, node);
    }

    let start_us = profile_obj
        .get("startTime")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let end_us = profile_obj
        .get("endTime")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let span_us = if end_us > start_us {
        end_us - start_us
    } else {
        0.0
    };

    let samples: Vec<u64> = profile_obj
        .get("samples")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(as_node_id).collect())
        .unwrap_or_default();

    let time_deltas: Vec<f64> = profile_obj
        .get("timeDeltas")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_f64().unwrap_or(0.0).max(0.0))
                .collect()
        })
        .unwrap_or_default();

    let mut timings: HashMap<(String, String), FuncTiming> = HashMap::new();
    let mut total_sampled_us = 0.0f64;
    let mut sample_count = 0usize;

    if !samples.is_empty() {
        let mut sample_us: Vec<f64> = if time_deltas.is_empty() {
            let per_sample = if span_us > 0.0 {
                span_us / samples.len() as f64
            } else {
                1000.0
            };
            vec![per_sample; samples.len()]
        } else {
            (0..samples.len())
                .map(|i| time_deltas.get(i).copied().unwrap_or(0.0).max(0.0))
                .collect()
        };

        if sample_us.iter().sum::<f64>() <= 0.0 && span_us > 0.0 {
            let per_sample = span_us / samples.len() as f64;
            sample_us.fill(per_sample);
        }

        let mut visited_nodes = HashSet::new();
        let mut credited_funcs: HashSet<(String, String)> = HashSet::new();

        for (idx, &nid) in samples.iter().enumerate() {
            let Some(node) = nodes_by_id.get(&nid) else {
                continue;
            };
            let dt = sample_us[idx];
            sample_count += 1;
            total_sampled_us += dt;

            let self_key = (node.symbol.clone(), node.module_name.clone());
            timings.entry(self_key).or_default().self_us += dt;

            visited_nodes.clear();
            credited_funcs.clear();
            let mut cursor = Some(nid);
            while let Some(cur_id) = cursor {
                if !visited_nodes.insert(cur_id) {
                    break;
                }
                if let Some(anc) = nodes_by_id.get(&cur_id) {
                    let key = (anc.symbol.clone(), anc.module_name.clone());
                    if credited_funcs.insert(key.clone()) {
                        timings.entry(key).or_default().total_us += dt;
                    }
                }
                cursor = parent_of.get(&cur_id).copied();
            }
        }
    } else {
        // 回退模式：若仅提供 `hitCount` 而缺少 `samples` 数组
        let total_hits: u64 = nodes_by_id.values().map(|n| n.hit_count).sum();
        if total_hits > 0 {
            let us_per_hit = if span_us > 0.0 {
                span_us / total_hits as f64
            } else {
                1000.0
            };
            let mut visited_nodes = HashSet::new();
            let mut credited_funcs: HashSet<(String, String)> = HashSet::new();
            for node in nodes_by_id.values() {
                if node.hit_count == 0 {
                    continue;
                }
                let dt = node.hit_count as f64 * us_per_hit;
                sample_count += node.hit_count as usize;
                total_sampled_us += dt;

                let self_key = (node.symbol.clone(), node.module_name.clone());
                timings.entry(self_key).or_default().self_us += dt;

                visited_nodes.clear();
                credited_funcs.clear();
                let mut cursor = Some(node.id);
                while let Some(cur_id) = cursor {
                    if !visited_nodes.insert(cur_id) {
                        break;
                    }
                    if let Some(anc) = nodes_by_id.get(&cur_id) {
                        let key = (anc.symbol.clone(), anc.module_name.clone());
                        if credited_funcs.insert(key.clone()) {
                            timings.entry(key).or_default().total_us += dt;
                        }
                    }
                    cursor = parent_of.get(&cur_id).copied();
                }
            }
        }
    }

    let mut hotspots: Vec<ProfileHotspot> = timings
        .into_iter()
        .filter(|((sym, _), t)| {
            if sym == "(root)" && t.self_us <= 0.0 {
                return false;
            }
            t.self_us > 0.0 || t.total_us > 0.0
        })
        .map(|((symbol, module_name), t)| {
            let self_ms = t.self_us / 1000.0;
            let total_ms = t.total_us / 1000.0;
            let percent = if total_sampled_us > 0.0 {
                ((t.self_us / total_sampled_us) * 100.0) as f32
            } else {
                0.0
            };
            ProfileHotspot {
                symbol,
                module_name,
                self_ms,
                total_ms,
                percent,
            }
        })
        .collect();

    hotspots.sort_by(|a, b| {
        b.self_ms
            .total_cmp(&a.self_ms)
            .then_with(|| b.total_ms.total_cmp(&a.total_ms))
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.module_name.cmp(&b.module_name))
    });

    let duration_us = if span_us > 0.0 {
        span_us
    } else {
        total_sampled_us
    };
    let duration_ms = if duration_us > 0.0 {
        (duration_us / 1000.0).round().max(1.0) as u64
    } else {
        0
    };

    let summary = format!(
        "Parsed {} CPU hotspot(s) from {} sample(s) ({} ms)",
        hotspots.len(),
        sample_count,
        duration_ms
    );

    Ok(ProfileReport {
        kind: Some(ProfileSampleKind::Cpu),
        device_id: String::new(),
        duration_ms,
        memory_mb: 0.0,
        hotspots,
        summary,
    })
}

fn parse_cpu_node(val: &Value) -> Option<CpuNode> {
    let id = val.get("id").and_then(as_node_id)?;
    let frame = val.get("callFrame").unwrap_or(val);

    let raw_name = frame
        .get("functionName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let symbol = if raw_name.is_empty() {
        "(anonymous)".to_owned()
    } else {
        raw_name.to_owned()
    };

    let raw_url = frame
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let module_name = normalize_module_name(raw_url, &symbol);

    let hit_count = val
        .get("hitCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let children = val
        .get("children")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(as_node_id).collect())
        .unwrap_or_default();

    let parent = val.get("parent").and_then(as_node_id);

    Some(CpuNode {
        id,
        symbol,
        module_name,
        hit_count,
        children,
        parent,
    })
}

fn as_node_id(val: &Value) -> Option<u64> {
    val.as_u64()
        .or_else(|| val.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn normalize_module_name(raw_url: &str, symbol: &str) -> String {
    let cleaned = raw_url.strip_prefix("file://").unwrap_or(raw_url).trim();
    if !cleaned.is_empty() {
        return cleaned.to_owned();
    }
    if symbol.starts_with('(') && symbol.ends_with(')') {
        "runtime".to_owned()
    } else {
        String::new()
    }
}
