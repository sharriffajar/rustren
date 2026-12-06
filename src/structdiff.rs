//! Structural (scene-graph) diff behind `rustren diff --structural`.
//!
//! Compares two scene JSON documents as trees: formatting, key order and number
//! spelling are ignored, while every added, removed or changed node is reported
//! by its JSON path (`layers[12].animations[0].to`). Nothing is rasterized, so a
//! comparison costs milliseconds and answers "what changed in the file?"
//! instead of "what changed on screen?".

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
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn total(&self) -> usize {
        self.added.len() + self.removed.len() + self.changed.len()
    }
}

/// Parse a scene file as a JSON tree. HTML input is rejected on purpose: it has
/// to be compiled first, and `--structural` compares files, not rendered output.
pub fn load(path: &Path) -> Result<Value> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read scene: {}", path.display()))?;
    serde_json::from_str(&content).map_err(|e| {
        anyhow::anyhow!(
            "{} is not JSON (line {}, column {}): {}; --structural compares JSON scenes only",
            path.display(),
            e.line(),
            e.column(),
            e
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

/// Deeper documents are summarized instead of recursed so a hostile or
/// accidental deep nesting cannot overflow the stack.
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
            for i in common..aa.len() {
                out.removed.push(format!("{path}[{i}]"));
            }
            for i in common..ab.len() {
                out.added.push(format!("{path}[{i}]"));
            }
        }
        _ => {
            if a != b && !same_number(a, b) {
                out.changed
                    .push(format!("{path}: {} -> {}", short(a), short(b)));
            }
        }
    }
}

/// `1` and `1.0` are the same number written two ways; do not report them.
/// Integers are compared as integers so values beyond f64's 2^53 exact range
/// are not collapsed into a false match.
fn same_number(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if x == y {
                return true;
            }
            if let (Some(xi), Some(yi)) = (x.as_i64(), y.as_i64()) {
                return xi == yi;
            }
            if let (Some(xu), Some(yu)) = (x.as_u64(), y.as_u64()) {
                return xu == yu;
            }
            match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            }
        }
        _ => false,
    }
}

fn short(value: &Value) -> String {
    let mut text = value.to_string();
    if text.chars().count() > 70 {
        text = text.chars().take(67).collect::<String>() + "...";
    }
    text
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
        let mut a = json!(1);
        let mut b = json!(2);
        for _ in 0..(MAX_DEPTH + 10) {
            a = json!([a]);
            b = json!([b]);
        }
        let diff = compare(&a, &b);
        assert_eq!(diff.changed.len(), 1);
        assert!(diff.changed[0].contains("nesting deeper than"));
    }
}
