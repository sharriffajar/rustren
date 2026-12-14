//! End-to-end CLI diagnostics tests.
//!
//! These lock the *shape* of agent-facing output: exit codes, stream split
//! (warnings on stderr, payloads on stdout) and the `line`/`column` hints.
//! Diagnostics wording is user-visible contract here, so a change should
//! either update this test or be recognised as a breakage.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_rustren")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn run(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("failed to run rustren {args:?}: {e}"))
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn exit_code(out: &Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

#[test]
fn warnings_go_to_stderr_and_exit_zero() {
    let out = run(&["validate", fixture("html_bad_attr.html").to_str().unwrap()]);
    assert_eq!(exit_code(&out), 0, "warnings must not fail validate");
    let err = stderr(&out);
    assert!(
        err.contains("warning: line 2, column 12: numeric attribute x=\"100px\""),
        "{err}"
    );
    // The success summary belongs on stdout so stdout stays parseable.
    assert!(
        stdout(&out).contains("rustren: valid HTML"),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("warning:"), "{}", stdout(&out));
}

#[test]
fn unknown_field_error_exits_two() {
    let out = run(&[
        "validate",
        fixture("json_unknown_field.json").to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 2);
    assert!(
        stderr(&out).contains("Unknown field 'layers[0].bogus' on type 'rect'"),
        "{}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
}

#[test]
fn json_type_error_reports_field_path_and_position() {
    let out = run(&["validate", fixture("json_bad_type.json").to_str().unwrap()]);
    assert_eq!(exit_code(&out), 2);
    let err = stderr(&out);
    assert!(err.contains("`canvas.width`"), "{err}");
    assert!(err.contains("(line 2, column 24)"), "{err}");
    assert!(
        err.contains("invalid type: string \"640\", expected u32"),
        "{err}"
    );
}

#[test]
fn json_syntax_error_reports_single_position() {
    let out = run(&[
        "validate",
        fixture("json_bad_syntax.json").to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 2);
    let err = stderr(&out);
    assert!(err.contains("JSON syntax error"), "{err}");
    assert!(err.contains("(line 4, column 1)"), "{err}");
    // The position must appear once, not repeated by serde's Display.
    assert_eq!(err.matches("line 4, column 1").count(), 1, "{err}");
}

#[test]
fn html_error_points_at_include_tag() {
    let out = run(&[
        "validate",
        fixture("html_bad_include.html").to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 2);
    let err = stderr(&out);
    assert!(err.contains("line 2, column 3"), "{err}");
    assert!(
        err.contains("<include> is missing a `src` attribute"),
        "{err}"
    );
}

#[test]
fn json_error_format_emits_payload_without_stderr() {
    let out = run(&[
        "validate",
        fixture("json_unknown_field.json").to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 2);
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("stdout must be JSON");
    assert_eq!(payload["valid"], false);
    assert_eq!(payload["error"]["code"], "invalid_scene");
}

#[test]
fn json_warning_payload_exposes_fields_agents_use() {
    let out = run(&[
        "validate",
        fixture("html_bad_attr.html").to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 0);
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("stdout must be JSON");
    assert_eq!(payload["valid"], true);
    assert_eq!(payload["warning_count"], 1);
    let warning = &payload["warnings"][0];
    assert_eq!(warning["code"], "unparsed_attribute");
    assert_eq!(warning["path"], "rect[0].x");
    assert!(
        warning["message"]
            .as_str()
            .unwrap()
            .starts_with("line 2, column 12:")
    );
    assert!(warning["fix"].as_str().unwrap().contains("x=\"100\""));
    assert!(warning["affected_paths"].is_array());
}

#[test]
fn missing_asset_warns_in_validate_but_fails_render() {
    let validate = run(&[
        "validate",
        fixture("html_missing_asset.html").to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&validate), 0);
    assert!(
        stderr(&validate).contains("warning: image not found"),
        "{}",
        stderr(&validate)
    );

    let dir = std::env::temp_dir().join("rustren_cli_missing_asset");
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("out.png");
    let snapshot = run(&[
        "snapshot",
        fixture("html_missing_asset.html").to_str().unwrap(),
        "-t",
        "1",
        "-o",
        png.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&snapshot), 1, "{}", stderr(&snapshot));
    assert!(
        stderr(&snapshot).contains("nope.png"),
        "{}",
        stderr(&snapshot)
    );

    // render now catches the missing asset before spawning ffmpeg.
    let render = run(&[
        "render",
        fixture("html_missing_asset.html").to_str().unwrap(),
        "-o",
        "/tmp/rustren_cli_missing_asset.mp4",
    ]);
    assert_eq!(exit_code(&render), 1, "{}", stderr(&render));
    assert!(stderr(&render).contains("nope.png"), "{}", stderr(&render));
    assert!(!stderr(&render).contains("ffmpeg"), "{}", stderr(&render));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fix_prints_diagnostics_to_stderr_and_scene_to_stdout() {
    let out = run(&[
        "validate",
        fixture("html_bad_attr.html").to_str().unwrap(),
        "--fix",
    ]);
    assert_eq!(exit_code(&out), 0);
    let err = stderr(&out);
    assert!(err.contains("x 100px -> 100"), "{err}");
    assert!(err.contains("color red -> #FF0000"), "{err}");
    let fixed = stdout(&out);
    assert!(fixed.contains("x=\"100\""), "{fixed}");
    assert!(fixed.contains("color=\"#FF0000\""), "{fixed}");
    // Structure and indentation survive the rewrite.
    assert!(fixed.lines().count() >= 3, "{fixed}");
}

#[test]
fn render_gates_unknown_fields_like_validate() {
    // `render` used to ignore unknown fields that `validate` rejected, so an
    // agent could get a green validate and a silently wrong video.
    let out = run(&[
        "render",
        fixture("json_unknown_field.json").to_str().unwrap(),
        "-o",
        "/tmp/rustren_cli_gate.mp4",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 2, "{}", stderr(&out));
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("stdout must be JSON");
    assert_eq!(payload["valid"], false);
    assert_eq!(payload["error"]["code"], "invalid_scene");
    assert!(
        payload["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Unknown field 'layers[0].bogus'")
    );
}

#[test]
fn snapshot_and_layout_gate_unknown_fields() {
    let snapshot = run(&[
        "snapshot",
        fixture("json_unknown_field.json").to_str().unwrap(),
        "-t",
        "0",
        "-o",
        "/tmp/rustren_cli_gate.png",
    ]);
    assert_eq!(exit_code(&snapshot), 2, "{}", stderr(&snapshot));
    assert!(
        stderr(&snapshot).contains("Unknown field 'layers[0].bogus'"),
        "{}",
        stderr(&snapshot)
    );

    // `layout` prints JSON on stdout and has no -o.
    let layout = run(&[
        "layout",
        fixture("json_unknown_field.json").to_str().unwrap(),
        "-t",
        "0",
    ]);
    assert_eq!(exit_code(&layout), 2, "{}", stderr(&layout));
    assert!(
        stderr(&layout).contains("Unknown field 'layers[0].bogus'"),
        "{}",
        stderr(&layout)
    );
}

#[test]
fn missing_audio_names_the_track_instead_of_broken_pipe() {
    // A missing audio file used to surface as "Failed to write RGBA frame to
    // ffmpeg stdin / Broken pipe", pointing agents at the encoder.
    let out = run(&[
        "render",
        fixture("json_missing_audio.json").to_str().unwrap(),
        "-o",
        "/tmp/rustren_cli_audio.mp4",
    ]);
    assert_eq!(exit_code(&out), 1, "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("audio file not found"), "{err}");
    assert!(err.contains("nope.wav"), "{err}");
    assert!(!err.contains("Broken pipe"), "{err}");
}

#[test]
fn shorthand_hex_renders_and_fixes() {
    let scene = std::env::temp_dir().join("rustren_cli_shorthand_hex.json");
    std::fs::write(
        &scene,
        r##"{"canvas":{"width":32,"height":32,"fps":30,"duration_secs":1,"background":"#FFF"},
        "layers":[{"type":"rect","x":0,"y":0,"width":16,"height":16,"color":"#F00"}]}"##,
    )
    .unwrap();

    // schema.json allows #RGB, so rendering it must no longer fail.
    let render = run(&[
        "render",
        scene.to_str().unwrap(),
        "-o",
        "/tmp/rustren_cli_shorthand.mp4",
    ]);
    assert_eq!(exit_code(&render), 0, "{}", stderr(&render));

    let fix = run(&["validate", scene.to_str().unwrap(), "--fix"]);
    assert_eq!(exit_code(&fix), 0);
    assert!(stdout(&fix).contains("#FFFFFF"), "{}", stdout(&fix));
    assert!(stdout(&fix).contains("#FF0000"), "{}", stdout(&fix));
    let _ = std::fs::remove_file(&scene);
}

#[test]
fn json_commands_report_missing_input_as_json() {
    for (command, extra) in [
        ("validate", vec!["/tmp/rustren_cli_nope_scene.json"]),
        (
            "render",
            vec!["/tmp/rustren_cli_nope_scene.json", "-o", "/tmp/x.mp4"],
        ),
        (
            "snapshot",
            vec!["/tmp/rustren_cli_nope_scene.json", "-t", "0"],
        ),
        (
            "layout",
            vec!["/tmp/rustren_cli_nope_scene.json", "-t", "0"],
        ),
    ] {
        let mut args = vec![command];
        args.extend(extra);
        args.extend(["--error-format", "json"]);
        let out = run(&args);
        assert_eq!(exit_code(&out), 1, "{command}: {}", stderr(&out));
        assert!(stderr(&out).is_empty(), "{command}: {}", stderr(&out));
        let payload: serde_json::Value =
            serde_json::from_str(&stdout(&out)).expect("stdout must be JSON");
        assert_eq!(payload["error"]["code"], "input_error", "{command}");
    }
}

#[test]
fn diff_json_reports_verdict_without_stderr() {
    let dir = std::env::temp_dir().join("rustren_cli_diff_json");
    std::fs::create_dir_all(&dir).unwrap();
    let red = dir.join("red.json");
    let green = dir.join("green.json");
    std::fs::write(
        &red,
        r##"{"canvas":{"width":32,"height":32,"fps":30,"duration_secs":1},"layers":[{"type":"rect","x":0,"y":0,"width":32,"height":32,"color":"#FF0000"}]}"##,
    )
    .unwrap();
    std::fs::write(
        &green,
        r##"{"canvas":{"width":32,"height":32,"fps":30,"duration_secs":1},"layers":[{"type":"rect","x":0,"y":0,"width":32,"height":32,"color":"#00FF00"}]}"##,
    )
    .unwrap();

    let same = run(&[
        "diff",
        red.to_str().unwrap(),
        red.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&same), 0, "{}", stderr(&same));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&same)).expect("stdout must be JSON");
    assert_eq!(payload["ok"], true);

    let different = run(&[
        "diff",
        red.to_str().unwrap(),
        green.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    // One JSON verdict document on stdout, no second error payload.
    assert_eq!(exit_code(&different), 1, "{}", stderr(&different));
    assert!(stderr(&different).is_empty(), "{}", stderr(&different));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&different)).expect("stdout must be JSON");
    assert_eq!(payload["ok"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snake_case_html_attribute_warns_and_fixes() {
    let dir = std::env::temp_dir().join("rustren_cli_snake_case");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("snake.html");
    std::fs::write(
        &path,
        "<scene width=\"640\" height=\"360\" duration=\"2\">\n  <text x=\"10\" y=\"10\" font_size=\"32\" color=\"#FFFFFF\">Hi</text>\n</scene>\n",
    )
    .unwrap();

    let validate = run(&["validate", path.to_str().unwrap()]);
    assert_eq!(exit_code(&validate), 0, "{}", stderr(&validate));
    let err = stderr(&validate);
    assert!(
        err.contains("attribute font_size=\"32\" is ignored"),
        "{err}"
    );
    assert!(err.contains("font-size=\"32\""), "{err}");

    let fixed = run(&["validate", "--fix", path.to_str().unwrap()]);
    assert_eq!(exit_code(&fixed), 0);
    let out = stdout(&fixed);
    assert!(out.contains("font-size=\"32\""), "{out}");
    assert!(!out.contains("font_size="), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn composition_variables_resolve_at_compile_time() {
    // `data-composition-variables` used to be applied only by Studio, so the CLI
    // rendered `#{{glowColor}}` and failed with an invalid hex color.
    let validate = run(&["validate", "examples/cuboid_carousel.html"]);
    assert_eq!(exit_code(&validate), 0, "{}", stderr(&validate));
    assert!(
        !stderr(&validate).contains("glowColor"),
        "composition defaults were not substituted: {}",
        stderr(&validate)
    );

    let out = run(&[
        "snapshot",
        "examples/cuboid_carousel.html",
        "-t",
        "1.0",
        "-o",
        "/tmp/rustren_cli_carousel.png",
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(!stderr(&out).contains("glowColor"), "{}", stderr(&out));
    let _ = std::fs::remove_file("/tmp/rustren_cli_carousel.png");
}

#[test]
fn validate_assets_match_render_resolution() {
    // `showreel.json` lives in examples/ but references `assets/logo.png`
    // relative to the repo root. validate --check-assets and render must agree
    // that the asset exists.
    let out = run(&["validate", "--check-assets", "examples/showreel.json"]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    assert!(
        !stderr(&out).contains("logo.png"),
        "false missing-asset warning: {}",
        stderr(&out)
    );
}

#[test]
fn mcp_tools_persist_and_sense_end_to_end() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    let dir = std::env::temp_dir().join("rustren_cli_mcp");
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("scene.json");
    std::fs::write(
        &scene,
        r##"{
  "canvas": { "width": 320, "height": 180, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
  "layers": []
}"##,
    )
    .unwrap();

    let mut child = Command::new(binary())
        .args(["mcp", scene.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp server");

    let out_png = dir.join("snap.png");
    let out_preview = dir.join("preview.mp4");
    let requests = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize"}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_string(),
        r##"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add_layer","arguments":{"layer":{"name":"box1","type":"rect","x":10.0,"y":10.0,"width":50.0,"height":20.0,"color":"#22D3EE"}}}}"##.to_string(),
        r##"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"update_layer","arguments":{"name":"box1","patch":{"width":120.0,"color":"#F97316"}}}}"##.to_string(),
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"add_animation","arguments":{"name":"box1","animation":{"property":"opacity","from":0.2,"to":1.0,"start_sec":0.0,"end_sec":0.5}}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"update_animation","arguments":{"name":"box1","animation_index":0,"patch":{"end_sec":0.8}}}}"#.to_string(),
        r##"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"patch_scene","arguments":{"operations":[{"op":"add","path":"/layers/-","value":{"name":"dot","type":"circle","cx":200,"cy":90,"r":24,"color":"#38BDF8"}},{"op":"replace","path":"/canvas/background","value":"#0F172A"}]}}}"##.to_string(),
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"reorder_layers","arguments":{"name":"dot","to_index":0}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_layer_details","arguments":{"index":0}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"update_canvas","arguments":{"patch":{"fps":24}}}}"#.to_string(),
        // Adversarial mutation with typo MUST fail and keep scene intact!
        r##"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"add_layer","arguments":{"layer":{"type":"rect","x":0,"y":0,"width":10,"height":10,"colour":"#FFFFFF"}}}}"##.to_string(),
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"validate_scene","arguments":{}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"inspect_layout","arguments":{"t":0.5,"diagnose":true}}}"#.to_string(),
        serde_json::json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"snapshot_scene","arguments":{"t":0.5,"output":out_png}}}).to_string(),
        serde_json::json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"render_preview","arguments":{"output":out_preview,"max_short_side":180,"max_fps":12}}}).to_string(),
        serde_json::json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"qa_video","arguments":{"video_path":out_preview}}}).to_string(),
    ];
    {
        let stdin = child.stdin.as_mut().unwrap();
        for req in &requests {
            writeln!(stdin, "{req}").unwrap();
        }
    }
    let _ = child.stdin.take();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut responses = Vec::new();
    for line in BufReader::new(std::io::Cursor::new(output.stdout)).lines() {
        responses.push(serde_json::from_str::<serde_json::Value>(&line.unwrap()).unwrap());
    }
    assert_eq!(responses.len(), requests.len(), "{responses:#?}");

    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 20);
    for idx in [2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15] {
        assert!(responses[idx].get("error").is_none(), "req[{idx}] failed: {:?}", responses[idx]);
    }
    // Req 10 (unknown field `colour`) MUST be rejected!
    assert!(responses[10].get("error").is_some(), "expected unknown-field rejection: {:?}", responses[10]);

    // All valid edits must be persisted cleanly on disk (2 layers, dot reordered to 0, fps=24).
    let on_disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&scene).unwrap()).unwrap();
    assert_eq!(on_disk["layers"].as_array().unwrap().len(), 2);
    assert_eq!(on_disk["layers"][0]["name"], "dot");
    assert_eq!(on_disk["layers"][1]["width"], 120.0);
    assert_eq!(on_disk["layers"][1]["animations"][0]["end_sec"], 0.8);
    assert_eq!(on_disk["canvas"]["fps"], 24);

    // get_layer_details returned full layer object
    let details: serde_json::Value = serde_json::from_str(
        responses[8]["result"]["content"][0]["text"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(details["data"]["name"], "dot");
    assert_eq!(details["data"]["type"], "circle");

    let validate_payload: serde_json::Value = serde_json::from_str(
        responses[11]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(validate_payload["valid"], true);
    assert_eq!(validate_payload["root_layers"], 2);

    let layout_payload: serde_json::Value = serde_json::from_str(
        responses[12]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(layout_payload["layout"].is_array(), "{layout_payload}");

    // snapshot_scene MUST return [text, image/png] inline visual feedback!
    let snap_content = responses[13]["result"]["content"].as_array().unwrap();
    assert_eq!(snap_content.len(), 2, "snapshot_scene must return text + MCP image block");
    assert_eq!(snap_content[1]["type"], "image");
    assert_eq!(snap_content[1]["mimeType"], "image/png");
    assert!(!snap_content[1]["data"].as_str().unwrap().is_empty());
    assert!(out_png.exists());

    // render_preview MUST produce real draft MP4 with fps <= 12!
    let preview_payload: serde_json::Value = serde_json::from_str(
        responses[14]["result"]["content"][0]["text"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(preview_payload["ok"], true);
    assert_eq!(preview_payload["draft"], true);
    assert_eq!(preview_payload["fps"], 12);
    assert!(out_preview.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gate_matches_validate_on_html_source_and_determinism_warnings() {
    let dir = std::env::temp_dir().join(format!("rustren_gate_parity_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let html_path = dir.join("snake_attr.html");
    std::fs::write(
        &html_path,
        r##"<scene width="320" height="180" fps="24" duration="1.0" background="#0B1020">
  <rect x="20" y="20" width="120" height="80" border_width="4" color="#38BDF8" />
</scene>"##,
    )
    .unwrap();

    // `validate` flags `border_width` snake_case warning
    let val_out = run(&["validate", html_path.to_str().unwrap()]);
    assert_eq!(exit_code(&val_out), 0);
    assert!(
        stderr(&val_out).contains("border_width"),
        "validate should report border_width warning: {}",
        stderr(&val_out)
    );

    // `gate` MUST ALSO catch `border_width` (not false-PASS!) and exit 1 unless `--allow-warnings`
    let gate_fail = run(&[
        "gate",
        html_path.to_str().unwrap(),
        "--frames",
        "1",
        "--error-format",
        "json",
    ]);
    assert_eq!(
        exit_code(&gate_fail),
        1,
        "gate must fail on HTML source warnings without --allow-warnings: {}",
        stdout(&gate_fail)
    );
    let gate_json: serde_json::Value = serde_json::from_str(&stdout(&gate_fail)).unwrap();
    let lint_stage = gate_json["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "lint")
        .unwrap();
    assert_eq!(lint_stage["status"], "FAIL");
    assert!(
        lint_stage["detail"].as_str().unwrap().contains("border_width"),
        "gate lint stage should report HTML source warning: {lint_stage}"
    );

    // With `--allow-warnings`, gate downgrades lint to WARN and passes.
    let gate_warn = run(&[
        "gate",
        html_path.to_str().unwrap(),
        "--frames",
        "1",
        "--allow-warnings",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&gate_warn), 0, "{}", stdout(&gate_warn));

    // `--strict-determinism` on gate flags system font / remote warnings consistently with validate.
    let det_path = dir.join("det_text.json");
    std::fs::write(
        &det_path,
        r##"{
  "canvas": { "width": 320, "height": 180, "fps": 24, "duration_secs": 1.0, "background": "#0B1020" },
  "layers": [{ "type": "text", "x": 20, "y": 40, "content": "Hi", "font_size": 28, "color": "#FFFFFF" }]
}"##,
    )
    .unwrap();
    let gate_det = run(&[
        "gate",
        det_path.to_str().unwrap(),
        "--strict-determinism",
        "--frames",
        "1",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&gate_det), 1, "expected strict-determinism gate fail: {}", stdout(&gate_det));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_and_init_templates_work_zero_clone() {
    let dir = std::env::temp_dir().join(format!("rustren_init_doctor_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // `rustren doctor --json` runs cleanly and reports structured checks
    let doc = run(&["doctor", "--json"]);
    assert_eq!(exit_code(&doc), 0, "doctor failed: {}", stderr(&doc));
    let doc_json: serde_json::Value = serde_json::from_str(&stdout(&doc)).unwrap();
    assert_eq!(doc_json["ok"], true);
    assert!(doc_json["checks"].as_array().unwrap().iter().any(|c| c["name"] == "ffmpeg" && c["status"] == "ok"));

    // All 3 zero-clone templates (`2d`, `html`, `three`) scaffold valid scenes that pass `rustren validate`!
    for (tpl, entry) in [
        ("2d", "scene.json"),
        ("html", "scene.html"),
        ("three", "scene.json"),
    ] {
        let proj = dir.join(format!("proj_{tpl}"));
        let init_out = run(&["init", proj.to_str().unwrap(), "--template", tpl]);
        assert_eq!(exit_code(&init_out), 0, "init {tpl} failed: {}", stderr(&init_out));
        let entry_path = proj.join(entry);
        assert!(entry_path.is_file(), "init {tpl} missing {}", entry_path.display());
        let val_out = run(&["validate", entry_path.to_str().unwrap()]);
        assert_eq!(
            exit_code(&val_out),
            0,
            "init {tpl} produced invalid scene: {}",
            stderr(&val_out)
        );
    }

    // Re-running `init` without `--force` refuses to clobber existing project
    let clobber = run(&["init", dir.join("proj_2d").to_str().unwrap(), "--template", "2d"]);
    assert_ne!(exit_code(&clobber), 0, "init without --force must refuse overwriting");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_draft_emits_480p_12fps_json_and_respects_crf_preset_overrides() {
    let dir = std::env::temp_dir().join(format!("rustren_draft_cli_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene_path = dir.join("draft_test.json");
    let out_default = dir.join("draft_default.mp4");
    let out_override = dir.join("draft_override.mp4");
    std::fs::write(
        &scene_path,
        r##"{
            "schema_version": "1.2",
            "canvas": { "width": 1920, "height": 1080, "fps": 30, "duration_secs": 0.5, "background": "#130904" },
            "layers": [{
                "type": "rect", "x": 100, "y": 100, "width": 1720, "height": 880, "color": "#CF9B59",
                "gradient": {
                    "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.6,
                    "stops": [{ "offset": 0.0, "color": "#CF9B59" }, { "offset": 1.0, "color": "#130904" }]
                }
            }]
        }"##,
    )
    .unwrap();

    // 1. Default --draft with --error-format json -> 854x480 @ 12fps (6 frames)
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rustren"))
        .args([
            "render",
            scene_path.to_str().unwrap(),
            "-o",
            out_default.to_str().unwrap(),
            "--draft",
            "--error-format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "draft render failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["canvas"]["width"], 854);
    assert_eq!(payload["canvas"]["height"], 480);
    assert_eq!(payload["canvas"]["fps"], 12);
    assert_eq!(payload["frames"], 6);

    // 2. Explicit --draft --crf 18 --preset medium overrides draft defaults
    let out2 = std::process::Command::new(env!("CARGO_BIN_EXE_rustren"))
        .args([
            "render",
            scene_path.to_str().unwrap(),
            "-o",
            out_override.to_str().unwrap(),
            "--draft",
            "--crf",
            "18",
            "--preset",
            "medium",
        ])
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "draft override render failed: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let stdout2 = String::from_utf8_lossy(&out2.stdout);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        stdout2.contains("854x480 @ 12fps")
            && stdout2.contains("crf=18")
            && stdout2.contains("preset=medium"),
        "expected explicit crf=18 preset=medium override in stdout, got: {stdout2}"
    );
}
