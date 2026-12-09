use super::eval::eval_scalar;
use super::*;

#[test]
fn test_render_lottie_animated_circle_moves_pixels() {
    let lottie_json = r#"{
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200,
        "layers": [{
            "ty": 4, "ind": 1, "ip": 0, "op": 60,
            "ks": {
                "o": { "a": 0, "k": 100 },
                "r": { "a": 0, "k": 0 },
                "p": {
                    "a": 1,
                    "k": [
                        { "t": 0, "s": [40, 100], "e": [160, 100] },
                        { "t": 30, "s": [160, 100] }
                    ]
                },
                "a": { "a": 0, "k": [0, 0] },
                "s": { "a": 0, "k": [100, 100] }
            },
            "shapes": [{
                "ty": "gr",
                "it": [
                    { "ty": "el", "p": { "a": 0, "k": [0, 0] }, "s": { "a": 0, "k": [50, 50] } },
                    { "ty": "fl", "c": { "a": 0, "k": [0.97, 0.45, 0.08, 1] }, "o": { "a": 0, "k": 100 } }
                ]
            }]
        }]
    }"#;

    let mut pm0 = Pixmap::new(200, 200).unwrap();
    assert!(render_lottie_json(
        &mut pm0,
        lottie_json.as_bytes(),
        0.0,
        true,
        1.0,
        0.0,
        0.0,
        200.0,
        200.0,
        0.0,
        1.0
    ));
    let mut pm1 = Pixmap::new(200, 200).unwrap();
    assert!(render_lottie_json(
        &mut pm1,
        lottie_json.as_bytes(),
        1.0,
        true,
        1.0,
        0.0,
        0.0,
        200.0,
        200.0,
        0.0,
        1.0
    ));

    // Pixel at (40, 100) should be orange at t=0 and transparent at t=1
    assert!(pm0.pixel(40, 100).unwrap().alpha() > 200);
    assert_eq!(pm1.pixel(40, 100).unwrap().alpha(), 0);
    // Pixel at (160, 100) should be orange at t=1
    assert!(pm1.pixel(160, 100).unwrap().alpha() > 200);
}

#[test]
fn test_eval_vec_n_bodymovin_legacy_and_hold_boundary() {
    let prop = serde_json::json!({
        "k": [
            {"t": 0, "s": [10.0], "e": [50.0]},
            {"t": 20}
        ]
    });
    assert!((eval_scalar(&prop, 0.0, 0.0) - 10.0).abs() < 0.01);
    assert!((eval_scalar(&prop, 25.0, 0.0) - 50.0).abs() < 0.01);

    let hold = serde_json::json!({
        "a": 1,
        "k": [
            {"t": 0, "s": [1.0], "h": 1},
            {"t": 10, "s": [2.0], "h": 1},
            {"t": 20, "s": [3.0]}
        ]
    });
    assert!((eval_scalar(&hold, 0.0, 0.0) - 1.0).abs() < 0.01);
    assert!((eval_scalar(&hold, 10.0, 0.0) - 2.0).abs() < 0.01);
    assert!((eval_scalar(&hold, 20.0, 0.0) - 3.0).abs() < 0.01);
}

#[test]
fn test_render_lottie_embedded_base64_image_layer() {
    let png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
    let lottie_json = serde_json::json!({
        "v": "5.7.7",
        "fr": 30,
        "ip": 0,
        "op": 30,
        "w": 100,
        "h": 100,
        "assets": [{
            "id": "image_0",
            "w": 50,
            "h": 50,
            "u": "",
            "p": png_b64,
            "e": 1
        }],
        "layers": [{
            "ty": 2,
            "ind": 1,
            "refId": "image_0",
            "ip": 0,
            "op": 30,
            "ks": {
                "o": { "a": 0, "k": 100 },
                "r": { "a": 0, "k": 0 },
                "p": { "a": 0, "k": [25, 25] },
                "a": { "a": 0, "k": [0, 0] },
                "s": { "a": 0, "k": [100, 100] }
            }
        }]
    })
    .to_string();

    let mut pm = Pixmap::new(100, 100).unwrap();
    assert!(render_lottie_json(
        &mut pm,
        lottie_json.as_bytes(),
        0.0,
        true,
        1.0,
        0.0,
        0.0,
        100.0,
        100.0,
        0.0,
        1.0
    ));
    let inside = pm.pixel(50, 50).unwrap();
    assert!(inside.red() > 240 && inside.green() < 10 && inside.alpha() > 240);
    assert_eq!(pm.pixel(10, 10).unwrap().alpha(), 0);
}

#[test]
fn test_render_lottie_gradient_fill_and_track_matte_tp() {
    let lottie_json = serde_json::json!({
        "v": "5.7.0", "fr": 30, "ip": 0, "op": 30, "w": 100, "h": 100,
        "layers": [
            {
                "ty": 4, "ind": 10, "td": 1, "ip": 0, "op": 30,
                "ks": { "o": {"a":0,"k":100}, "p": {"a":0,"k":[50,50]}, "a": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[100,100]}, "r": {"a":0,"k":0} },
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        { "ty": "rc", "p": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[40,40]}, "r": {"a":0,"k":0} },
                        { "ty": "fl", "c": {"a":0,"k":[1,1,1,1]}, "o": {"a":0,"k":100} }
                    ]
                }]
            },
            {
                "ty": 4, "ind": 20, "tt": 1, "tp": 10, "ip": 0, "op": 30,
                "ks": { "o": {"a":0,"k":100}, "p": {"a":0,"k":[50,50]}, "a": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[100,100]}, "r": {"a":0,"k":0} },
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        { "ty": "rc", "p": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[100,100]}, "r": {"a":0,"k":0} },
                        {
                            "ty": "gf", "t": 1, "r": 1,
                            "s": {"a":0,"k":[-50,0]}, "e": {"a":0,"k":[50,0]},
                            "o": {"a":0,"k":100},
                            "g": {"p": 2, "k": {"a":0,"k":[0, 1, 0, 0, 1, 0, 0, 1]}}
                        }
                    ]
                }]
            }
        ]
    }).to_string();

    let mut pm = Pixmap::new(100, 100).unwrap();
    assert!(render_lottie_json(
        &mut pm,
        lottie_json.as_bytes(),
        0.0,
        false,
        1.0,
        0.0,
        0.0,
        100.0,
        100.0,
        0.0,
        1.0
    ));
    // Inside matte [30..70, 30..70] should be visible purple-ish gradient
    let center = pm.pixel(50, 50).unwrap();
    assert!(center.alpha() > 240 && center.red() > 80 && center.blue() > 80);
    // Outside matte (10, 10) must be clipped to transparent
    assert_eq!(pm.pixel(10, 10).unwrap().alpha(), 0);
}

#[test]
fn test_lottie_progress_and_color_overrides() {
    let doc = serde_json::json!({
        "v": "5.7.0", "fr": 30, "ip": 0, "op": 30, "w": 100, "h": 100,
        "layers": [{
            "ty": 4, "ind": 1, "ip": 0, "op": 30,
            "ks": {
                "o": {"a":0,"k":100},
                "p": {"a":1,"k":[
                    {"t":0,"s":[20,50],"e":[80,50]},
                    {"t":30,"s":[80,50]}
                ]},
                "a": {"a":0,"k":[0,0]},
                "s": {"a":0,"k":[100,100]},
                "r": {"a":0,"k":0}
            },
            "shapes": [{
                "ty": "gr",
                "it": [
                    { "ty": "rc", "p": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[20,20]}, "r": {"a":0,"k":0} },
                    { "ty": "fl", "nm": "AccentFill", "c": {"a":0,"k":[1,0,0,1], "sid":"accent_slot"}, "o": {"a":0,"k":100} }
                ]
            }]
        }]
    });

    let mut overrides = HashMap::new();
    overrides.insert("accent_slot".to_string(), "#00FF00".to_string());

    let mut pm = Pixmap::new(100, 100).unwrap();
    // Scrubbing progress=1.0 overrides time_sec=0.0, moving rect to x=80 and coloring it green via sid
    assert!(render_lottie_doc_ex(
        &mut pm,
        &doc,
        0.0,
        false,
        1.0,
        Some(1.0),
        Some(&overrides),
        100.0,
        100.0,
        Transform::identity(),
        1.0,
    ));
    let px = pm.pixel(80, 50).unwrap();
    assert!(px.alpha() > 240 && px.green() > 240 && px.red() < 15);
    assert_eq!(pm.pixel(20, 50).unwrap().alpha(), 0);

    // Test fallback matching via `nm`
    let mut nm_overrides = HashMap::new();
    nm_overrides.insert("AccentFill".to_string(), "#0000FF".to_string());
    let mut pm_nm = Pixmap::new(100, 100).unwrap();
    assert!(render_lottie_doc_ex(
        &mut pm_nm,
        &doc,
        0.0,
        false,
        1.0,
        Some(0.0),
        Some(&nm_overrides),
        100.0,
        100.0,
        Transform::identity(),
        1.0,
    ));
    let px_nm = pm_nm.pixel(20, 50).unwrap();
    assert!(px_nm.alpha() > 240 && px_nm.blue() > 240 && px_nm.red() < 15);

    // Test fallback matching via 3-digit hex key `#F00` (expanded to `#ff0000`)
    let mut hex3_overrides = HashMap::new();
    hex3_overrides.insert("#F00".to_string(), "#00FFFF".to_string());
    let mut pm_hex3 = Pixmap::new(100, 100).unwrap();
    assert!(render_lottie_doc_ex(
        &mut pm_hex3,
        &doc,
        0.0,
        false,
        1.0,
        Some(0.0),
        Some(&hex3_overrides),
        100.0,
        100.0,
        Transform::identity(),
        1.0,
    ));
    let px_h3 = pm_hex3.pixel(20, 50).unwrap();
    assert!(
        px_h3.alpha() > 240 && px_h3.green() > 240 && px_h3.blue() > 240 && px_h3.red() < 15
    );

    // Test non-identity parent_transform (90deg rotation around canvas center (50, 50))
    let rot_tf = Transform::from_rotate_at(90.0, 50.0, 50.0);
    let mut pm_rot = Pixmap::new(100, 100).unwrap();
    assert!(render_lottie_doc_ex(
        &mut pm_rot,
        &doc,
        0.0,
        false,
        1.0,
        Some(0.0),
        None,
        100.0,
        100.0,
        rot_tf,
        1.0,
    ));
    // Point (20, 50) rotated 90deg clockwise around (50, 50) lands at (50, 20)
    let px_rot = pm_rot.pixel(50, 20).unwrap();
    assert!(px_rot.alpha() > 240 && px_rot.red() > 240);
    assert_eq!(pm_rot.pixel(20, 50).unwrap().alpha(), 0);
}
