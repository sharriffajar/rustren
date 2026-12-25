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

fn png_dimensions(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap();
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{} is not a PNG",
        path.display()
    );
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (width, height)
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
        r##"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"patch_scene","arguments":{"operations":[{"op":"add","path":"/layers/-","value":{"name":"dot","type":"rect","x":176,"y":66,"width":48,"height":48,"color":"#38BDF8"}},{"op":"replace","path":"/canvas/background","value":"#0F172A"}]}}}"##.to_string(),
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
    assert_eq!(tools.len(), 19);
    for idx in [2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15] {
        assert!(
            responses[idx].get("error").is_none(),
            "req[{idx}] failed: {:?}",
            responses[idx]
        );
    }
    // Req 10 (unknown field `colour`) MUST be rejected!
    assert!(
        responses[10].get("error").is_some(),
        "expected unknown-field rejection: {:?}",
        responses[10]
    );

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
        responses[8]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(details["data"]["name"], "dot");
    assert_eq!(details["data"]["type"], "rect");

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
    assert_eq!(
        snap_content.len(),
        2,
        "snapshot_scene must return text + MCP image block"
    );
    assert_eq!(snap_content[1]["type"], "image");
    assert_eq!(snap_content[1]["mimeType"], "image/png");
    assert!(!snap_content[1]["data"].as_str().unwrap().is_empty());
    assert!(out_png.exists());

    // render_preview MUST produce real draft MP4 with fps <= 12!
    let preview_payload: serde_json::Value = serde_json::from_str(
        responses[14]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(preview_payload["ok"], true);
    assert_eq!(preview_payload["draft"], true);
    assert_eq!(preview_payload["fps"], 12);
    assert!(out_preview.exists());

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
    assert!(
        doc_json["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "ffmpeg" && c["status"] == "ok")
    );
    let gpu_check = doc_json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "gpu_3d")
        .expect("doctor must report gpu_3d tier diagnostic");
    assert_eq!(gpu_check["status"], "ok");
    let gpu_detail = gpu_check["detail"].as_str().unwrap_or("");
    assert!(
        gpu_detail.contains("tier1_rt")
            || gpu_detail.contains("tier2_compute_bvh")
            || gpu_detail.contains("tier3_cpu"),
        "gpu_3d detail must identify tier, got: {gpu_detail}"
    );

    // Zero-clone template (`2d`) scaffolds a valid scene that passes `rustren validate`!
    {
        let (tpl, entry) = ("2d", "scene.json");
        let proj = dir.join(format!("proj_{tpl}"));
        let init_out = run(&["init", proj.to_str().unwrap(), "--template", tpl]);
        assert_eq!(
            exit_code(&init_out),
            0,
            "init {tpl} failed: {}",
            stderr(&init_out)
        );
        let entry_path = proj.join(entry);
        assert!(
            entry_path.is_file(),
            "init {tpl} missing {}",
            entry_path.display()
        );
        let val_out = run(&["validate", entry_path.to_str().unwrap()]);
        assert_eq!(
            exit_code(&val_out),
            0,
            "init {tpl} produced invalid scene: {}",
            stderr(&val_out)
        );
    }

    // Re-running `init` without `--force` refuses to clobber existing project
    let clobber = run(&[
        "init",
        dir.join("proj_2d").to_str().unwrap(),
        "--template",
        "2d",
    ]);
    assert_ne!(
        exit_code(&clobber),
        0,
        "init without --force must refuse overwriting"
    );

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

#[test]
fn snapshot_and_gate_draft_apply_render_draft_downgrade() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "rustren_cli_draft_snapshot_gate_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("scene.json");
    std::fs::write(
        &scene,
        r##"{
            "schema_version": "1.2",
            "canvas": { "width": 1920, "height": 1080, "fps": 30, "duration_secs": 1.0, "background": "#130904" },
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

    let snapshot_png = dir.join("draft.png");
    let snap = run(&[
        "snapshot",
        scene.to_str().unwrap(),
        "-t",
        "0.0",
        "-o",
        snapshot_png.to_str().unwrap(),
        "--draft",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&snap), 0, "{} {}", stdout(&snap), stderr(&snap));
    let snap_payload: serde_json::Value = serde_json::from_str(&stdout(&snap)).unwrap();
    assert_eq!(snap_payload["ok"], true, "{snap_payload}");
    assert_eq!(
        png_dimensions(&snapshot_png),
        (854, 480),
        "snapshot --draft must render a 480p-max frame"
    );

    let gate_png = dir.join("gate_draft.png");
    let gate = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--draft",
        "--t",
        "0.0",
        "--save-snapshots",
        gate_png.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&gate), 0, "{} {}", stdout(&gate), stderr(&gate));
    let gate_payload: serde_json::Value = serde_json::from_str(&stdout(&gate)).unwrap();
    assert_eq!(gate_payload["ok"], true, "{gate_payload}");
    assert_eq!(gate_payload["verdict"], "PASS", "{gate_payload}");
    let schema_detail = gate_payload["stages"][0]["detail"]
        .as_str()
        .expect("schema stage detail");
    assert!(
        schema_detail.contains("854x480 @ 12fps"),
        "gate --draft must downgrade canvas/fps, got: {schema_detail}"
    );
    assert_eq!(
        png_dimensions(&gate_png),
        (854, 480),
        "gate --draft saved snapshot must be 480p-max"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gate_draft_does_not_emit_false_positive_font_size_warnings() {
    let dir = unique_gate_dir("draft_font_lint");
    let scene = write_gate_scene(
        &dir,
        "scene.json",
        r##"{
            "schema_version": "1.2",
            "canvas": { "width": 1280, "height": 720, "fps": 24, "duration_secs": 1.0, "background": "#0F172A" },
            "layers": [
                { "type": "rect", "x": 40, "y": 40, "width": 400, "height": 120, "color": "#1E293B" },
                { "type": "text", "content": "16px stays valid in draft", "x": 60, "y": 80, "max_width": 360, "font_size": 16, "color": "#FFFFFF" }
            ]
        }"##,
    );
    let gate_png = dir.join("draft.png");
    let gate = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--draft",
        "--t",
        "0.0",
        "--save-snapshots",
        gate_png.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&gate), 0, "{} {}", stdout(&gate), stderr(&gate));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&gate)).unwrap();
    assert_eq!(payload["ok"], true, "{payload}");
    assert_eq!(payload["verdict"], "PASS", "{payload}");
    assert_eq!(payload["warnings"].as_array().unwrap().len(), 0, "{payload}");
    assert_eq!(png_dimensions(&gate_png), (854, 480));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layout_supports_multi_timestamps_samples_and_issues_only() {
    let dir = std::env::temp_dir().join(format!("rustren_cli_layout_times_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("scene.json");
    std::fs::write(
        &scene,
        r##"{
          "schema_version": "1.2",
          "canvas": { "width": 200, "height": 100, "fps": 30, "duration_secs": 10.0, "background": "#000000" },
          "layers": [{
            "type": "text", "name": "drifter", "content": "Drifts",
            "x": 10, "y": 30, "font_size": 20, "color": "#FFFFFF", "max_width": 140,
            "animations": [{ "property": "x", "from": 10, "to": 400, "start_sec": 0.0, "end_sec": 10.0 }]
          }]
        }"##,
    )
    .unwrap();
    let scene = scene.to_str().unwrap();

    let multi = run(&[
        "layout",
        scene,
        "--t",
        "0.2,9.5",
        "--diagnose",
        "--issues-only",
    ]);
    assert_eq!(exit_code(&multi), 0, "{}", stderr(&multi));
    assert!(stderr(&multi).is_empty(), "{}", stderr(&multi));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&multi)).unwrap();
    assert_eq!(payload["timestamps_checked"].as_array().unwrap().len(), 2);
    assert_eq!(
        payload["issues_by_time"].as_array().unwrap().len(),
        1,
        "{payload}"
    );
    assert_eq!(payload["issues_by_time"][0]["t"], 9.5);
    assert!(payload["total_issues"].as_u64().unwrap() >= 1);
    assert_eq!(
        payload["issues_by_time"][0]["diagnostics"][0]["kind"],
        "canvas_out_of_bounds"
    );

    let sampled = run(&[
        "layout",
        scene,
        "--samples",
        "5",
        "--diagnose",
        "--issues-only",
    ]);
    assert_eq!(exit_code(&sampled), 0, "{}", stderr(&sampled));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&sampled)).unwrap();
    let checked = payload["timestamps_checked"].as_array().unwrap();
    assert_eq!(checked.len(), 5, "{payload}");
    assert!((checked[0].as_f64().unwrap() - 0.5).abs() < 1e-4);
    assert!((checked[4].as_f64().unwrap() - 9.5).abs() < 1e-4);
    assert!(payload["total_issues"].as_u64().unwrap() >= 1);

    // Backward compatibility: one timestamp + --diagnose still returns the full layout tree.
    let legacy = run(&["layout", scene, "--t", "0.2", "--diagnose"]);
    assert_eq!(exit_code(&legacy), 0, "{}", stderr(&legacy));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&legacy)).unwrap();
    assert!(payload["layout"].is_array(), "{payload}");
    assert!(payload["diagnostics"].is_array(), "{payload}");
    assert!(stderr(&legacy).contains("layout diagnostics:"));

    let layouts = run(&["layout", scene, "--t", "0.2,9.5"]);
    assert_eq!(exit_code(&layouts), 0, "{}", stderr(&layouts));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&layouts)).unwrap();
    assert_eq!(
        payload["timestamps_checked"].as_array().unwrap().len(),
        2,
        "{payload}"
    );
    assert_eq!(payload["layouts"].as_array().unwrap().len(), 2, "{payload}");

    let missing_diagnose = run(&["layout", scene, "--issues-only"]);
    assert_ne!(
        exit_code(&missing_diagnose),
        0,
        "--issues-only must require --diagnose"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layout_diagnose_excludes_vector2d_and_scene3d_backdrops() {
    let dir = std::env::temp_dir().join(format!(
        "rustren_cli_layout_backdrop_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cube = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/mesh_cube.glb")
        .display()
        .to_string()
        .replace('\\', "/");
    let scene = dir.join("scene.json");
    std::fs::write(
        &scene,
        serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 400, "height": 200, "fps": 30, "duration_secs": 1.0, "background": "#09111D" },
            "layers": [
                {
                    "type": "container", "name": "card", "x": 20, "y": 20, "width": 180, "height": 160,
                    "children": [
                        {
                            "type": "vector2d", "position": "absolute", "name": "card_bg",
                            "x": 0, "y": 0, "width": 180, "height": 160, "transparent": true,
                            "script": "artboard(w=180,h=160,bg=\"none\");"
                        },
                        {
                            "type": "text", "position": "absolute", "name": "card_title",
                            "x": 16, "y": 16, "content": "CARD TITLE", "font_size": 20,
                            "color": "#FFFFFF", "max_width": 140
                        }
                    ]
                },
                {
                    "type": "vector2d", "name": "card_art_root", "x": 210, "y": 20, "width": 180, "height": 160,
                    "transparent": true, "script": "artboard(w=180,h=160,bg=\"none\");"
                },
                {
                    "type": "scene3d", "name": "full_bg", "x": 0, "y": 0, "width": 400, "height": 200,
                    "src": cube, "engine": "fast", "spp": 1, "strict": false, "transparent": true
                },
                {
                    "type": "text", "name": "overlay", "x": 260, "y": 130,
                    "content": "Overlay", "font_size": 20, "color": "#FFFFFF", "max_width": 120
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let out = run(&[
        "layout",
        scene.to_str().unwrap(),
        "--t",
        "0.5",
        "--diagnose",
        "--issues-only",
    ]);
    assert_eq!(exit_code(&out), 0, "{}", stderr(&out));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        payload["total_issues"], 0,
        "backdrops must not cause overlap issues: {payload}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layout_and_gate_report_scene3d_subject_overlap() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("rustren_cli_subject_overlap_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cube = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/mesh_cube.glb")
        .display()
        .to_string()
        .replace('\\', "/");
    let scene = dir.join("scene.json");
    std::fs::write(
        &scene,
        serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#09111D" },
            "layers": [
                {
                    "type": "scene3d", "name": "hero", "x": 40, "y": 30, "width": 240, "height": 180,
                    "src": cube, "engine": "fast", "spp": 1, "strict": false, "transparent": true
                },
                {
                    "type": "text", "name": "headline", "x": 120, "y": 100,
                    "content": "OVERLAP", "font_size": 24, "color": "#FFFFFF", "max_width": 120
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let layout = run(&[
        "layout",
        scene.to_str().unwrap(),
        "--t",
        "0.5",
        "--diagnose",
        "--issues-only",
    ]);
    assert_eq!(exit_code(&layout), 0, "{}", stderr(&layout));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&layout)).unwrap();
    let diagnostics = payload["issues_by_time"][0]["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert!(
        diagnostics
            .iter()
            .any(|d| d["kind"] == "scene3d_subject_overlap"),
        "expected scene3d_subject_overlap: {payload}"
    );

    let gate = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--allow-warnings",
        "--t",
        "0.5",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&gate), 0, "{} {}", stdout(&gate), stderr(&gate));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&gate)).unwrap();
    assert!(
        payload["layout_issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| issue["kind"] == "scene3d_subject_overlap"),
        "expected gate layout_issues to report subject overlap: {payload}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn unique_gate_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rustren_gate_test_{}_{}_{}",
        label,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_gate_scene(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

const GATE_SCENE: &str = r##"{
  "schema_version": "1.2",
  "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "background": "#0B1220" },
  "fonts": [],
  "audio": [],
  "layers": [
    { "type": "rect", "name": "card", "x": 8, "y": 8, "width": 24, "height": 24, "color": "#22D3EE" }
  ]
}"##;

#[test]
fn gate_json_payload_and_snapshot_modes() {
    let dir = unique_gate_dir("payload");
    let scene = write_gate_scene(&dir, "scene.json", GATE_SCENE);

    // Single timestamp + .PNG extension (case-insensitive) writes directly to the file.
    let single = dir.join("nested").join("one.PNG");
    let out = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--allow-warnings",
        "--t",
        "0.25",
        "--save-snapshots",
        single.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 0, "{} {}", stdout(&out), stderr(&out));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("gate stdout must be JSON");
    for key in [
        "ok",
        "verdict",
        "elapsed_secs",
        "stages",
        "fixes",
        "warnings",
        "scene3d",
        "layout_issues",
        "snapshots",
    ] {
        assert!(payload.get(key).is_some(), "missing gate JSON key {key}: {payload}");
    }
    assert!(payload["fixes"].is_array());
    assert!(payload["warnings"].is_array());
    assert!(payload["scene3d"].is_array());
    assert!(payload["layout_issues"].is_array());
    assert_eq!(
        payload["snapshots"],
        serde_json::json!([single.to_string_lossy().to_string()])
    );
    assert!(single.is_file());
    let bytes = std::fs::read(&single).unwrap();
    assert!(bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));

    // Directory mode: 0.251 and 0.254 both format to 0.25s but must not collide.
    let snap_dir = dir.join("preview");
    let out = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--allow-warnings",
        "--t",
        "0.251,0.254",
        "--save-snapshots",
        snap_dir.to_str().unwrap(),
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 0, "{} {}", stdout(&out), stderr(&out));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("gate stdout must be JSON");
    let snapshots = payload["snapshots"].as_array().unwrap();
    assert_eq!(snapshots.len(), 2, "{payload}");
    assert_eq!(
        snap_dir.join("frame_00_0.25s.png").to_string_lossy(),
        snapshots[0].as_str().unwrap()
    );
    assert_eq!(
        snap_dir.join("frame_01_0.25s.png").to_string_lossy(),
        snapshots[1].as_str().unwrap()
    );
    for name in ["frame_00_0.25s.png", "frame_01_0.25s.png"] {
        let bytes = std::fs::read(snap_dir.join(name)).unwrap();
        assert!(bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gate_rejects_out_of_range_timestamps() {
    let dir = unique_gate_dir("times");
    let scene = write_gate_scene(&dir, "scene.json", GATE_SCENE);
    for bad in ["-1", "NaN", "1.5"] {
        let out = run(&[
            "gate",
            scene.to_str().unwrap(),
            "--allow-warnings",
            "--error-format",
            "json",
            "--t",
            bad,
        ]);
        assert_eq!(exit_code(&out), 2, "bad t={bad}: {} {}", stdout(&out), stderr(&out));
        let payload: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
        assert_eq!(payload["error"]["code"], "invalid_scene", "bad t={bad}: {payload}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gate_fix_rewrites_layer_ids_and_handles_invalid_json() {
    let dir = unique_gate_dir("fix");
    let scene = write_gate_scene(
        &dir,
        "scene.json",
        r##"{
          "schema_version": "1.2",
          "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "background": "#0B1220" },
          "fonts": [], "audio": [],
          "layers": [
            { "id": "card", "type": "rect", "x": 8, "y": 8, "width": 24, "height": 24, "color": "#22D3EE" }
          ]
        }"##,
    );
    let out = run(&[
        "gate",
        scene.to_str().unwrap(),
        "--fix",
        "--allow-warnings",
        "--t",
        "0.25",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 0, "{} {}", stdout(&out), stderr(&out));
    let payload: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(payload["fixes"].as_array().unwrap().len(), 1, "{payload}");
    assert_eq!(payload["fixes"][0]["field"], "id");
    let fixed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&scene).unwrap()).unwrap();
    assert_eq!(fixed["layers"][0]["name"], "card");
    assert!(fixed["layers"][0].get("id").is_none());

    let broken = write_gate_scene(&dir, "broken.json", "{ not json");
    let out = run(&[
        "gate",
        broken.to_str().unwrap(),
        "--fix",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 2);
    let payload: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(payload["error"]["code"], "invalid_scene");

    let yaml = write_gate_scene(&dir, "scene.yaml", "not: json\n");
    let out = run(&[
        "gate",
        yaml.to_str().unwrap(),
        "--fix",
        "--error-format",
        "json",
    ]);
    assert_eq!(exit_code(&out), 2);
    let payload: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(payload["error"]["code"], "unsupported_format");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inspect_glb_cli_reports_nodes_and_bounds() {
    let gyro = std::path::Path::new("examples/showreel/assets/showreel_gyro.glb");
    if !gyro.exists() {
        return;
    }
    let out = run(&["inspect-glb", gyro.to_str().unwrap(), "--json"]);
    assert_eq!(exit_code(&out), 0, "{} {}", stdout(&out), stderr(&out));
    let payload: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("inspect-glb --json stdout must be JSON");
    assert_eq!(payload["ok"], true);
    assert!(payload["total_triangles"].as_u64().unwrap_or(0) > 0);
    let nodes = payload["nodes"].as_array().expect("nodes array");
    let names: Vec<&str> = nodes
        .iter()
        .filter_map(|n| n.get("name").and_then(|v| v.as_str()))
        .collect();
    for expected in ["outer_ring", "mid_ring", "inner_rotor", "energy_core"] {
        assert!(
            names.contains(&expected),
            "inspect-glb missing node '{expected}' in {names:?}"
        );
    }
}
