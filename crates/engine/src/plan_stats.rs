use serde_json::{Value, json};

fn rows(node: &Value) -> u64 {
    node["extra_info"]["Estimated Cardinality"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

pub(crate) fn scan_bytes(plan: &Value, width: u64) -> u64 {
    fn visit(node: &Value) -> u64 {
        let own = if node["name"]
            .as_str()
            .is_some_and(|n| matches!(n.trim(), "SEQ_SCAN" | "TABLE_SCAN"))
        {
            rows(node)
        } else {
            0
        };
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .fold(own, |sum, child| sum.saturating_add(visit(child)))
    }
    plan.as_array()
        .into_iter()
        .flatten()
        .fold(0u64, |sum, node| sum.saturating_add(visit(node)))
        .saturating_mul(width)
}

pub(crate) fn estimate(plan: &Value, width: u64, start_ms: u128, end_ms: u128) -> Value {
    fn visit(
        node: &Value,
        stages: &mut Vec<Value>,
        width: u64,
        start: u128,
        end: u128,
    ) -> Option<usize> {
        let inputs: Vec<_> = node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|child| visit(child, stages, width, start, end))
            .collect();
        let name = node["name"].as_str()?.trim();
        if name.is_empty()
            || name.len() > 80
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return None;
        }
        let size = rows(node).saturating_mul(width);
        let id = stages.len();
        stages.push(json!({"id":id.to_string(),"name":name,"startMs":start.to_string(),"endMs":end.to_string(),"inputStages":inputs,"parallelInputs":"1","completedParallelInputs":"1","shuffleOutputBytes":size.to_string(),"status":"COMPLETE"}));
        Some(id)
    }
    let mut stages = Vec::new();
    for node in plan.as_array().into_iter().flatten() {
        visit(node, &mut stages, width, start_ms, end_ms);
    }
    json!({"bytes":scan_bytes(plan, width).to_string(),"queryPlan":stages})
}
