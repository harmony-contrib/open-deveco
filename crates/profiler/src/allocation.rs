//! Allocation-site aggregation, keeping byte weights separate from CPU time.
use open_deveco_core::{
    AllocationSite, CoreError, CoreResult, ProfileReport, ProfileSampleKind as Kind,
};
use serde_json::Value;

pub(super) fn ark(raw: &str) -> CoreResult<ProfileReport> {
    let root: Value =
        serde_json::from_str(raw).map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let profile = root
        .get("profile")
        .or_else(|| root.pointer("/result/profile"))
        .unwrap_or(&root);
    let mut samples = std::collections::HashMap::<u64, u64>::new();
    for sample in profile["samples"].as_array().into_iter().flatten() {
        if let Some(id) = sample["nodeId"].as_u64() {
            *samples.entry(id).or_default() += 1;
        }
    }
    let mut pending = vec![(&profile["head"], vec![])];
    let mut allocations = vec![];
    while let Some((node, mut stack)) = pending.pop() {
        let frame = &node["callFrame"];
        if let Some(name) = frame["functionName"].as_str() {
            stack.push(format!(
                "{} · {}:{}",
                name,
                frame["url"].as_str().unwrap_or_default(),
                frame["lineNumber"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_add(1)
            ));
        }
        if let Some(bytes) = node["selfSize"].as_u64().filter(|b| *b > 0) {
            let count = node["id"]
                .as_u64()
                .and_then(|i| samples.get(&i))
                .copied()
                .unwrap_or_default();
            allocations.push(AllocationSite {
                bytes,
                count,
                stack: stack.clone(),
            });
        }
        for child in node["children"].as_array().into_iter().flatten() {
            pending.push((child, stack.clone()));
        }
        if pending.len() + allocations.len() > 100_000 {
            return Err(CoreError::InvalidInput("Too many allocation sites".into()));
        }
    }
    if allocations.is_empty() {
        return Err(CoreError::InvalidInput(
            "No sampled ArkTS allocations".into(),
        ));
    }
    allocations.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    Ok(ProfileReport {
        kind: Some(Kind::Allocation),
        allocations,
        ..Default::default()
    })
}

#[test]
fn sampled_sizes_keep_their_callers() {
    let r=ark(r#"{"profile":{"head":{"id":1,"callFrame":{"functionName":"root"},"children":[{"id":2,"callFrame":{"functionName":"allocate"},"selfSize":8192}]},"samples":[{"nodeId":2}]}}"#).unwrap();
    let a = &r.allocations[0];
    assert_eq!((a.count, a.bytes, a.stack.len()), (1, 8192, 2));
}
