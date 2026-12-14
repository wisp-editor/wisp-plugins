//! Shared Istanbul JSON conversion for JS test reporters.
use serde_json::Value;
use std::collections::BTreeMap;

/// Coverage of one file: hits by 0-based line, and branches by line.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Coverage {
    pub lines: BTreeMap<u32, u32>,
    pub branches: Vec<(u32, bool)>,
}

/// Lines and branches from one file's istanbul coverage, as istanbul
/// counts lines: each statement counts on the line it starts on, and a
/// line takes the most hits of its statements.
pub fn coverage(file: &Value) -> Coverage {
    let file = file.get("data").unwrap_or(file);
    let mut out = Coverage::default();
    let start_line = |loc: &Value| loc.get("start")?.get("line")?.as_u64().map(|l| l as u32);
    if let (Some(map), Some(hits)) = (
        file.get("statementMap").and_then(Value::as_object),
        file.get("s"),
    ) {
        for (key, loc) in map {
            let (Some(line), Some(count)) =
                (start_line(loc), hits.get(key).and_then(Value::as_u64))
            else {
                continue;
            };
            let line = line.saturating_sub(1);
            let entry = out.lines.entry(line).or_insert(0);
            *entry = (*entry).max(count as u32);
        }
    }
    if let (Some(map), Some(taken)) = (
        file.get("branchMap").and_then(Value::as_object),
        file.get("b"),
    ) {
        for (key, branch) in map {
            let Some(counts) = taken.get(key).and_then(Value::as_array) else {
                continue;
            };
            let fallback = branch.get("line").and_then(Value::as_u64).map(|l| l as u32);
            let locations = branch.get("locations").and_then(Value::as_array);
            for (index, count) in counts.iter().enumerate() {
                let line = locations
                    .and_then(|l| l.get(index))
                    .and_then(start_line)
                    .or(fallback);
                if let Some(line) = line {
                    out.branches
                        .push((line.saturating_sub(1), count.as_u64().unwrap_or(0) > 0));
                }
            }
        }
    }
    out.branches.sort();
    out
}
