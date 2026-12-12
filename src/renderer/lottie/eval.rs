use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;

thread_local! {
    /// Per-thread pre-parsed typed vector keyframe cache keyed by `prop as *const Value as usize`.
    static COMPILED_VEC_CACHE: RefCell<HashMap<usize, CompiledVecProp>> = RefCell::new(HashMap::new());
    /// Per-thread pre-parsed typed bezier shape keyframe cache keyed by `prop as *const Value as usize`.
    static COMPILED_SHAPE_CACHE: RefCell<HashMap<usize, CompiledShapeProp>> = RefCell::new(HashMap::new());
}

pub(super) fn clear_compiled_prop_caches() {
    COMPILED_VEC_CACHE.with(|c| c.borrow_mut().clear());
    COMPILED_SHAPE_CACHE.with(|c| c.borrow_mut().clear());
}

#[derive(Clone)]
struct TypedVecKf {
    t: f32,
    hold: bool,
    s: Vec<f32>,
    e: Option<Vec<f32>>,
    ox: f32,
    oy: f32,
    ix: f32,
    iy: f32,
}

#[derive(Clone)]
enum CompiledVecProp {
    Static(Vec<f32>),
    Animated(Vec<TypedVecKf>),
}

type ShapePts = (Vec<[f32; 2]>, Vec<[f32; 2]>, Vec<[f32; 2]>, bool);

#[derive(Clone)]
struct TypedShapeKf {
    t: f32,
    hold: bool,
    s: Option<ShapePts>,
    e: Option<ShapePts>,
    ox: f32,
    oy: f32,
    ix: f32,
    iy: f32,
}

#[derive(Clone)]
enum CompiledShapeProp {
    Static(Option<ShapePts>),
    Animated(Vec<TypedShapeKf>),
}

fn eval_bezier_params(ox: f32, oy: f32, ix: f32, iy: f32, t: f32) -> f32 {
    if (ox - oy).abs() < 1e-4 && (ix - iy).abs() < 1e-4 {
        return t;
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    let mut u = t;
    for _ in 0..8 {
        let inv = 1.0 - u;
        let x = 3.0 * inv * inv * u * ox + 3.0 * inv * u * u * ix + u * u * u;
        if (x - t).abs() < 1e-4 {
            break;
        }
        if x < t {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    let inv = 1.0 - u;
    3.0 * inv * inv * u * oy + 3.0 * inv * u * u * iy + u * u * u
}

fn extract_shape_points(
    shape_val: &Value,
) -> Option<(Vec<[f32; 2]>, Vec<[f32; 2]>, Vec<[f32; 2]>, bool)> {
    let v_arr = shape_val.get("v")?.as_array()?;
    let i_arr = shape_val.get("i")?.as_array()?;
    let o_arr = shape_val.get("o")?.as_array()?;
    let closed = shape_val
        .get("c")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let parse_arr = |arr: &[Value]| -> Vec<[f32; 2]> {
        arr.iter()
            .map(|entry| {
                let a = entry.as_array();
                [
                    a.and_then(|x| x.first())
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32,
                    a.and_then(|x| x.get(1))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0) as f32,
                ]
            })
            .collect()
    };
    Some((parse_arr(v_arr), parse_arr(i_arr), parse_arr(o_arr), closed))
}

fn lerp_pts(a: &[[f32; 2]], b: &[[f32; 2]], t: f32) -> Vec<[f32; 2]> {
    a.iter()
        .zip(b.iter())
        .map(|(p, q)| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
        .collect()
}

fn compile_shape_prop(prop: &Value) -> CompiledShapeProp {
    let Some(k) = prop.get("k") else {
        return CompiledShapeProp::Static(None);
    };
    let animated = prop.get("a").and_then(|v| v.as_i64()).unwrap_or(0) == 1
        || k.as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.get("t"))
            .is_some();
    if !animated {
        return CompiledShapeProp::Static(extract_shape_points(k));
    }
    let Some(kfs) = k.as_array() else {
        return CompiledShapeProp::Static(None);
    };
    let mut out = Vec::with_capacity(kfs.len());
    for kf in kfs {
        let t = kf.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let hold = kf.get("h").and_then(|v| v.as_i64()) == Some(1);
        let s = kf
            .get("s")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(extract_shape_points);
        let e = kf
            .get("e")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(extract_shape_points);
        let ox = kf.pointer("/o/x").and_then(first_f32).unwrap_or(0.0);
        let oy = kf.pointer("/o/y").and_then(first_f32).unwrap_or(0.0);
        let ix = kf.pointer("/i/x").and_then(first_f32).unwrap_or(1.0);
        let iy = kf.pointer("/i/y").and_then(first_f32).unwrap_or(1.0);
        out.push(TypedShapeKf {
            t,
            hold,
            s,
            e,
            ox,
            oy,
            ix,
            iy,
        });
    }
    CompiledShapeProp::Animated(out)
}

pub(super) fn eval_shape_points(prop: &Value, frame: f32) -> Option<ShapePts> {
    let key = prop as *const Value as usize;
    COMPILED_SHAPE_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() > 16384 {
            map.clear();
        }
        let compiled = map.entry(key).or_insert_with(|| compile_shape_prop(prop));
        match compiled {
            CompiledShapeProp::Static(pts) => pts.clone(),
            CompiledShapeProp::Animated(kfs) => {
                if kfs.is_empty() {
                    return None;
                }
                if frame <= kfs[0].t {
                    return kfs[0].s.clone();
                }
                let pos = kfs.partition_point(|kf| kf.t <= frame);
                let idx = pos.saturating_sub(1);
                if idx + 1 >= kfs.len() {
                    return kfs[idx].s.clone().or_else(|| {
                        if idx > 0 {
                            kfs[idx - 1].e.clone()
                        } else {
                            None
                        }
                    });
                }
                let cur = &kfs[idx];
                let next = &kfs[idx + 1];
                let s_pts = cur.s.as_ref()?;
                if cur.hold || next.t <= cur.t {
                    return Some(s_pts.clone());
                }
                if let Some(e_pts) = cur.e.as_ref().or(next.s.as_ref())
                    && s_pts.0.len() == e_pts.0.len()
                    && s_pts.1.len() == e_pts.1.len()
                    && s_pts.2.len() == e_pts.2.len()
                {
                    let raw_t = ((frame - cur.t) / (next.t - cur.t)).clamp(0.0, 1.0);
                    let eased = eval_bezier_params(cur.ox, cur.oy, cur.ix, cur.iy, raw_t);
                    return Some((
                        lerp_pts(&s_pts.0, &e_pts.0, eased),
                        lerp_pts(&s_pts.1, &e_pts.1, eased),
                        lerp_pts(&s_pts.2, &e_pts.2, eased),
                        s_pts.3,
                    ));
                }
                Some(s_pts.clone())
            }
        }
    })
}

pub(super) fn eval_scalar(prop: &Value, frame: f32, default: f32) -> f32 {
    eval_vec_n(prop, frame, &[default])[0]
}

pub(super) fn eval_vec2(prop: &Value, frame: f32, default: [f32; 2]) -> [f32; 2] {
    if prop.get("s").and_then(|v| v.as_bool()) == Some(true) {
        let x = prop
            .get("x")
            .map(|v| eval_scalar(v, frame, default[0]))
            .unwrap_or(default[0]);
        let y = prop
            .get("y")
            .map(|v| eval_scalar(v, frame, default[1]))
            .unwrap_or(default[1]);
        return [x, y];
    }
    let v = eval_vec_n(prop, frame, &default);
    [v[0], v.get(1).copied().unwrap_or(default[1])]
}

pub(super) fn eval_color(prop: &Value, frame: f32) -> [f32; 4] {
    let v = eval_vec_n(prop, frame, &[1.0, 1.0, 1.0, 1.0]);
    let mut r = v[0];
    let mut g = v.get(1).copied().unwrap_or(1.0);
    let mut b = v.get(2).copied().unwrap_or(1.0);
    let a = v.get(3).copied().unwrap_or(1.0);
    if r > 1.0 || g > 1.0 || b > 1.0 {
        r /= 255.0;
        g /= 255.0;
        b /= 255.0;
    }
    [
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        a.clamp(0.0, 1.0),
    ]
}

fn compile_vec_prop(prop: &Value) -> CompiledVecProp {
    let Some(k) = prop.get("k") else {
        return CompiledVecProp::Static(Vec::new());
    };
    let animated = prop.get("a").and_then(|v| v.as_i64()).unwrap_or(0) == 1
        || k.as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.get("t"))
            .is_some();
    if !animated {
        return CompiledVecProp::Static(value_to_floats(k, &[]));
    }
    let Some(kfs) = k.as_array() else {
        return CompiledVecProp::Static(Vec::new());
    };
    let mut out = Vec::with_capacity(kfs.len());
    for kf in kfs {
        let t = kf.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let hold = kf.get("h").and_then(|v| v.as_i64()) == Some(1);
        let s = kf
            .get("s")
            .map(|v| value_to_floats(v, &[]))
            .unwrap_or_default();
        let e = kf.get("e").map(|v| value_to_floats(v, &[]));
        let ox = kf.pointer("/o/x").and_then(first_f32).unwrap_or(0.0);
        let oy = kf.pointer("/o/y").and_then(first_f32).unwrap_or(0.0);
        let ix = kf.pointer("/i/x").and_then(first_f32).unwrap_or(1.0);
        let iy = kf.pointer("/i/y").and_then(first_f32).unwrap_or(1.0);
        out.push(TypedVecKf {
            t,
            hold,
            s,
            e,
            ox,
            oy,
            ix,
            iy,
        });
    }
    CompiledVecProp::Animated(out)
}

pub(super) fn eval_vec_n(prop: &Value, frame: f32, default: &[f32]) -> Vec<f32> {
    let key = prop as *const Value as usize;
    COMPILED_VEC_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() > 32768 {
            map.clear();
        }
        let compiled = map.entry(key).or_insert_with(|| compile_vec_prop(prop));
        match compiled {
            CompiledVecProp::Static(v) => {
                if v.is_empty() {
                    default.to_vec()
                } else {
                    v.clone()
                }
            }
            CompiledVecProp::Animated(kfs) => {
                if kfs.is_empty() {
                    return default.to_vec();
                }
                if frame <= kfs[0].t {
                    return if kfs[0].s.is_empty() {
                        default.to_vec()
                    } else {
                        kfs[0].s.clone()
                    };
                }
                let pos = kfs.partition_point(|kf| kf.t <= frame);
                let idx = pos.saturating_sub(1);
                if idx + 1 >= kfs.len() {
                    if !kfs[idx].s.is_empty() {
                        return kfs[idx].s.clone();
                    }
                    if idx > 0
                        && let Some(prev_e) = &kfs[idx - 1].e
                        && !prev_e.is_empty()
                    {
                        return prev_e.clone();
                    }
                    return default.to_vec();
                }
                let cur = &kfs[idx];
                let next = &kfs[idx + 1];
                let s_vals = if cur.s.is_empty() {
                    default
                } else {
                    cur.s.as_slice()
                };
                if cur.hold || next.t <= cur.t {
                    return s_vals.to_vec();
                }
                let e_vals = cur
                    .e
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .or_else(|| (!next.s.is_empty()).then_some(next.s.as_slice()))
                    .unwrap_or(s_vals);
                let raw_t = ((frame - cur.t) / (next.t - cur.t)).clamp(0.0, 1.0);
                let eased = eval_bezier_params(cur.ox, cur.oy, cur.ix, cur.iy, raw_t);
                let len = s_vals.len().max(e_vals.len());
                (0..len)
                    .map(|i| {
                        let a = s_vals.get(i).copied().unwrap_or(0.0);
                        let b = e_vals.get(i).copied().unwrap_or(a);
                        a + (b - a) * eased
                    })
                    .collect()
            }
        }
    })
}

fn value_to_floats(v: &Value, default: &[f32]) -> Vec<f32> {
    if let Some(n) = v.as_f64() {
        return vec![n as f32];
    }
    if let Some(arr) = v.as_array() {
        let out: Vec<f32> = arr
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        if !out.is_empty() {
            return out;
        }
    }
    default.to_vec()
}

fn first_f32(v: &Value) -> Option<f32> {
    v.as_f64()
        .map(|f| f as f32)
        .or_else(|| v.as_array()?.first()?.as_f64().map(|f| f as f32))
}

pub(super) fn parse_hex_rgb(hex: &str) -> Option<(f32, f32, f32)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 && h.is_ascii() {
        let r = u8::from_str_radix(&h[0..2], 16).ok()? as f32 / 255.0;
        let g = u8::from_str_radix(&h[2..4], 16).ok()? as f32 / 255.0;
        let b = u8::from_str_radix(&h[4..6], 16).ok()? as f32 / 255.0;
        return Some((r, g, b));
    }
    None
}
