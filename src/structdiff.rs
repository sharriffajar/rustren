//! Structural (scene-graph) diff behind `rustren diff --structural`.

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Default, Clone, Serialize)]
pub struct StructuralDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

impl StructuralDiff {
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }

    pub fn total(&self) -> usize {
        self.added.len() + self.removed.len() + self.changed.len()
    }
}

pub fn load(path: &Path) -> Result<Value> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read scene: {}", path.display()))?;
    serde_json::from_str(&content).map_err(|e| {
        anyhow::anyhow!(
            "{} is not JSON (line {}, column {}): {e}; --structural compares JSON scenes only",
            path.display(),
            e.line(),
            e.column()
        )
    })
}

pub fn compare(a: &Value, b: &Value) -> StructuralDiff {
    let mut out = StructuralDiff::default();
    walk("", a, b, 0, &mut out);
    out
}

fn child(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

const MAX_DEPTH: usize = 128;

fn walk(path: &str, a: &Value, b: &Value, depth: usize, out: &mut StructuralDiff) {
    if depth > MAX_DEPTH {
        if a != b && !same_number(a, b) {
            out.changed
                .push(format!("{path}: nesting deeper than {MAX_DEPTH}"));
        }
        return;
    }
    match (a, b) {
        (Value::Object(oa), Value::Object(ob)) => {
            for (key, va) in oa {
                let p = child(path, key);
                match ob.get(key) {
                    Some(vb) => walk(&p, va, vb, depth + 1, out),
                    None => out.removed.push(p),
                }
            }
            for key in ob.keys() {
                if !oa.contains_key(key) {
                    out.added.push(child(path, key));
                }
            }
        }
        (Value::Array(aa), Value::Array(ab)) => {
            let common = aa.len().min(ab.len());
            for i in 0..common {
                walk(&format!("{path}[{i}]"), &aa[i], &ab[i], depth + 1, out);
            }
            out.removed
                .extend((common..aa.len()).map(|i| format!("{path}[{i}]")));
            out.added
                .extend((common..ab.len()).map(|i| format!("{path}[{i}]")));
        }
        _ if a != b && !same_number(a, b) => {
            out.changed
                .push(format!("{path}: {} -> {}", short(a), short(b)));
        }
        _ => {}
    }
}

fn same_number(a: &Value, b: &Value) -> bool {
    let (Value::Number(x), Value::Number(y)) = (a, b) else {
        return false;
    };
    if x == y {
        return true;
    }
    if let (Some(xi), Some(yi)) = (x.as_i64(), y.as_i64()) {
        return xi == yi;
    }
    if let (Some(xu), Some(yu)) = (x.as_u64(), y.as_u64()) {
        return xu == yu;
    }
    x.as_f64().zip(y.as_f64()).is_some_and(|(a, b)| a == b)
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 70 {
        format!("{}...", text.chars().take(67).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reports_leaf_changes_by_path() {
        let a = json!({"layers": [{"type": "rect", "x": 0, "color": "#FF0000"}], "canvas": {"fps": 30}});
        let b = json!({"layers": [{"type": "rect", "x": 10, "color": "#FF0000"}], "canvas": {"fps": 30}});
        let diff = compare(&a, &b);
        assert_eq!(diff.changed, vec!["layers[0].x: 0 -> 10"]);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
    }

    #[test]
    fn reports_added_and_removed_nodes() {
        let a = json!({"layers": [{"type": "rect"}, {"type": "text"}]});
        let b = json!({"layers": [{"type": "rect"}]});
        let diff = compare(&a, &b);
        assert_eq!(diff.removed, vec!["layers[1]"]);
        assert!(diff.changed.is_empty() && diff.added.is_empty());
    }

    #[test]
    fn ignores_key_order_and_number_spelling() {
        let a: Value = serde_json::from_str(r#"{"x": 1.0, "y": 2}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"y": 2, "x": 1}"#).unwrap();
        assert!(compare(&a, &b).is_empty());
    }

    #[test]
    fn keeps_integer_precision_beyond_f64_range() {
        let a: Value = serde_json::from_str(r#"{"n": 9007199254740993}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"n": 9007199254740992}"#).unwrap();
        let diff = compare(&a, &b);
        assert_eq!(
            diff.changed,
            vec!["n: 9007199254740993 -> 9007199254740992"]
        );
    }

    #[test]
    fn summarises_instead_of_overflowing_on_deep_nesting() {
        let (mut a, mut b) = (json!(1), json!(2));
        for _ in 0..(MAX_DEPTH + 10) {
            a = json!([a]);
            b = json!([b]);
        }
        let diff = compare(&a, &b);
        assert_eq!(diff.changed.len(), 1);
        assert!(diff.changed[0].contains("nesting deeper than"));
    }
}
