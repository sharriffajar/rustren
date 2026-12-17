use glam::{Mat4, Vec3};
use crate::renderer::wgpu3d::qa::{QaStatus, evaluate_object_qa};
use crate::renderer::wgpu3d::probe_adapter;
use crate::renderer::wgpu3d::renderer::RustrenWgpuRenderer;
use crate::renderer::wgpu3d::scene::{
    CameraSpec, FloorSpec, ObjectSpec, PostSpec, SceneSpec, SpringConfig, interpolate_clamped,
    spring,
};

#[test]
fn test_spring_and_interpolate_determinism() {
    let cfg = SpringConfig::default();
    assert_eq!(spring(0.0, cfg), 0.0);
    let mid_a = spring(0.35, cfg);
    let mid_b = spring(0.35, cfg);
    assert_eq!(mid_a, mid_b, "spring() must be bit-exact deterministic");
    let end = spring(2.5, cfg);
    assert!(
        (end - 1.0).abs() < 0.01,
        "spring() should converge to 1.0, got {}",
        end
    );

    assert_eq!(interpolate_clamped(-5.0, 0.0, 10.0, 100.0, 200.0), 100.0);
    assert_eq!(interpolate_clamped(5.0, 0.0, 10.0, 100.0, 200.0), 150.0);
    assert_eq!(interpolate_clamped(99.0, 0.0, 10.0, 100.0, 200.0), 200.0);
}

#[test]
fn test_layout_qa_detects_out_of_bounds_and_safe() {
    let cam = Vec3::new(0.0, 1.5, 5.0);
    let view = Mat4::look_at_rh(cam, Vec3::new(0.0, 1.0, 0.0), Vec3::Y);
    let proj = Mat4::perspective_rh(40.0_f32.to_radians(), 16.0 / 9.0, 0.1, 100.0);
    let vp = proj * view;

    let ok = evaluate_object_qa(
        "center_box",
        0,
        0.0,
        Vec3::new(-0.5, 0.0, -0.5),
        Vec3::new(0.5, 1.5, 0.5),
        Mat4::IDENTITY,
        vp,
        1280,
        720,
    );
    assert_eq!(ok.status, QaStatus::Safe);
    assert!(ok.anchor_px[0] > 500.0 && ok.anchor_px[0] < 780.0);

    let oob = evaluate_object_qa(
        "clipped_box",
        0,
        0.0,
        Vec3::new(-0.5, 0.0, -0.5),
        Vec3::new(0.5, 1.5, 0.5),
        Mat4::from_translation(Vec3::new(-6.0, 0.0, 0.0)),
        vp,
        1280,
        720,
    );
    assert_eq!(oob.status, QaStatus::OutOfBounds);

    let behind = evaluate_object_qa(
        "behind_box",
        0,
        0.0,
        Vec3::new(-0.5, 0.0, -0.5),
        Vec3::new(0.5, 1.5, 0.5),
        Mat4::from_translation(Vec3::new(0.0, 0.0, 12.0)),
        vp,
        1280,
        720,
    );
    assert_eq!(behind.status, QaStatus::BehindCamera);
}

#[test]
fn test_scene_validation_rejects_bad_configs() {
    let mut spec = SceneSpec {
        width: 32,
        height: 720,
        fps: 30,
        duration: 2.0,
        msaa: 4,
        alpha: false,
        background: [0.0, 0.0, 0.0, 1.0],
        cull_backface: true,
        floor: FloorSpec::default(),
        camera: CameraSpec::default(),
        post: PostSpec::default(),
        objects: vec![],
    };
    assert!(spec.validate().is_err());
    spec.width = 640;
    spec.msaa = 2;
    assert!(spec.validate().is_err());
    spec.msaa = 4;
    assert!(spec.validate().is_err());
}

#[test]
fn test_mesh3d_layer_uses_gpu_path_for_glb() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let model = root.join("assets/mesh_cube.glb");
    if !model.exists() || probe_adapter().is_err() {
        return;
    }
    crate::renderer::clear_extra_render_caches();
    let model_src = model.display().to_string().replace('\\', "/");
    let html = format!(
        r##"<scene width="320" height="320" fps="30" duration="1.0" background="#070B14">
            <mesh3d x="40" y="40" width="240" height="240" src="{model_src}"
                    color="#FFFFFF" rotate-x="20" rotate-y="30" />
        </scene>"##
    );
    let scene = crate::compilers::html::parse_html_scene(&html).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &root.join(".rustren_cache"))
        .expect("AssetStore must preload the GLB model");
    assert!(assets.mesh3d.contains_key(&model_src));
    let frame = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let mut opaque = 0usize;
    for px in frame.chunks_exact(4) {
        if px[3] > 0 {
            opaque += 1;
        }
    }
    assert!(opaque > 1000, "GPU mesh3d layer produced too few pixels: {opaque}");
}

fn build_textured_glb() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();

    let mut bin: Vec<u8> = Vec::new();
    for p in [
        [-1.0f32, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ] {
        for c in p {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    for uv in [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
        for c in uv {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    for idx in [0u16, 1, 2, 2, 3, 0] {
        bin.extend_from_slice(&idx.to_le_bytes());
    }
    let png_offset = bin.len();
    bin.extend_from_slice(&png);

    let json = serde_json::json!({
        "asset": { "version": "2.0", "generator": "rustren-test" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{
            "primitives": [{
                "attributes": { "POSITION": 0, "TEXCOORD_0": 1 },
                "indices": 2,
                "material": 0,
                "mode": 4
            }]
        }],
        "materials": [{
            "pbrMetallicRoughness": {
                "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
                "baseColorTexture": { "index": 0 }
            }
        }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 3, "mimeType": "image/png" }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 48, "target": 34962 },
            { "buffer": 0, "byteOffset": 48, "byteLength": 32, "target": 34962 },
            { "buffer": 0, "byteOffset": 80, "byteLength": 12, "target": 34963 },
            { "buffer": 0, "byteOffset": png_offset, "byteLength": png.len() }
        ],
        "accessors": [
            {
                "bufferView": 0, "componentType": 5126, "count": 4,
                "type": "VEC3", "min": [-1.0, -1.0, 0.0], "max": [1.0, 1.0, 0.0]
            },
            { "bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC2" },
            { "bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR" }
        ]
    });
    let json_bytes = serde_json::to_vec(&json).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    out.extend_from_slice(&(total_len as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

#[test]
fn test_gpu_mesh3d_layer_loads_embedded_texture() {
    if probe_adapter().is_err() {
        return;
    }
    crate::renderer::clear_extra_render_caches();
    let glb = build_textured_glb();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!(
        "rustren_gpu3d_embedded_{}_{}.glb",
        std::process::id(),
        stamp
    ));
    std::fs::write(&tmp, &glb).unwrap();
    let mut mesh = crate::renderer::mesh3d::Mesh::from_gltf_bytes(&glb).unwrap();
    mesh.source_path = Some(tmp.clone());
    let src = tmp.to_str().unwrap().to_string();

    let mut pixmap = tiny_skia::Pixmap::new(160, 160).unwrap();
    let params = crate::renderer::wgpu3d::layer::GpuMeshLayerParams {
        src: &src,
        texture: None,
        x: 0.0,
        y: 0.0,
        width: 160.0,
        height: 160.0,
        fov: 45.0,
        color: "#FFFFFF",
        opacity: 1.0,
        rotate_x: 0.0,
        rotate_y: 0.0,
        rotate_z: 0.0,
        cel_blend: 0.0,
        ink_outline: false,
        ink_threshold: 0.018,
        ink_color: "#080A14",
        bloom: false,
        bloom_threshold: 0.72,
        bloom_strength: 0.55,
        wireframe: false,
    };
    let handled = crate::renderer::wgpu3d::layer::try_render_mesh3d(&mut pixmap, &mesh, &params);
    let _ = std::fs::remove_file(&tmp);
    assert!(handled, "GPU embedded-texture layer should be handled");
    let red_dominant = pixmap
        .data()
        .chunks_exact(4)
        .filter(|p| p[3] > 200 && p[0] > p[1].saturating_add(40) && p[0] > p[2].saturating_add(40))
        .count();
    assert!(
        red_dominant > 500,
        "embedded red GLB texture should be visible, got {red_dominant} red pixels"
    );
}

#[test]
fn test_gpu_mesh3d_layer_updates_rotation_per_frame() {
    if probe_adapter().is_err() {
        return;
    }
    crate::renderer::clear_extra_render_caches();
    let mesh = crate::renderer::mesh3d::Mesh::cube();
    let params = |rotate_y: f32| crate::renderer::wgpu3d::layer::GpuMeshLayerParams {
        src: "primitive:cube",
        texture: None,
        x: 0.0,
        y: 0.0,
        width: 160.0,
        height: 160.0,
        fov: 45.0,
        color: "#38BDF8",
        opacity: 1.0,
        rotate_x: 15.0,
        rotate_y,
        rotate_z: 0.0,
        cel_blend: 1.0,
        ink_outline: true,
        ink_threshold: 0.018,
        ink_color: "#05070D",
        bloom: false,
        bloom_threshold: 0.72,
        bloom_strength: 0.55,
        wireframe: false,
    };
    let mut a = tiny_skia::Pixmap::new(160, 160).unwrap();
    let mut b = tiny_skia::Pixmap::new(160, 160).unwrap();
    assert!(crate::renderer::wgpu3d::layer::try_render_mesh3d(
        &mut a, &mesh, &params(0.0)
    ));
    assert!(crate::renderer::wgpu3d::layer::try_render_mesh3d(
        &mut b, &mesh, &params(75.0)
    ));
    assert!(
        a.data() != b.data(),
        "cached GPU layer renderer must apply updated per-frame rotation"
    );
}

#[test]
fn test_gpu_mesh3d_wireframe_layer() {
    if probe_adapter().is_err() {
        return;
    }
    crate::renderer::clear_extra_render_caches();
    let mesh = crate::renderer::mesh3d::Mesh::cube();
    let mut pixmap = tiny_skia::Pixmap::new(160, 160).unwrap();
    let params = crate::renderer::wgpu3d::layer::GpuMeshLayerParams {
        src: "primitive:cube",
        texture: None,
        x: 0.0,
        y: 0.0,
        width: 160.0,
        height: 160.0,
        fov: 45.0,
        color: "#38BDF8",
        opacity: 1.0,
        rotate_x: 20.0,
        rotate_y: 30.0,
        rotate_z: 0.0,
        cel_blend: 0.0,
        ink_outline: false,
        ink_threshold: 0.018,
        ink_color: "#080A14",
        bloom: false,
        bloom_threshold: 0.72,
        bloom_strength: 0.55,
        wireframe: true,
    };
    let handled = crate::renderer::wgpu3d::layer::try_render_mesh3d(&mut pixmap, &mesh, &params);
    assert!(handled, "GPU wireframe layer should be handled");
    let nonzero = pixmap
        .data()
        .chunks_exact(4)
        .filter(|c| c[3] > 0)
        .count();
    assert!(nonzero > 0, "GPU wireframe layer should draw pixels");
}

#[test]
fn test_gpu_renderer_resize_reuses_pipeline() {
    let glb = format!("{}/assets/mesh_cube.glb", env!("CARGO_MANIFEST_DIR"));
    if !std::path::Path::new(&glb).exists() || probe_adapter().is_err() {
        return;
    }
    let spec = SceneSpec {
        width: 96,
        height: 64,
        fps: 30,
        duration: 0.1,
        msaa: 1,
        alpha: true,
        background: [0.0, 0.0, 0.0, 0.0],
        cull_backface: true,
        floor: FloorSpec::default(),
        camera: CameraSpec {
            target: [0.0, 1.0, 0.0],
            height: 1.5,
            distance: 6.0,
            orbit_deg: 0.0,
            ..Default::default()
        },
        post: PostSpec {
            ink_outline: false,
            bloom: false,
            ..Default::default()
        },
        objects: vec![ObjectSpec {
            name: "cube".into(),
            glb,
            pos: [0.0; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
            auto_normalize: true,
            tint: [1.0; 4],
            explode_offset: [0.0; 3],
            explode_start_s: 0.0,
            spin_y_deg_per_s: 0.0,
            hop_amp: 0.0,
            hop_freq: 4.2,
            instances: 1,
            instance_spacing: 2.4,
            wireframe: false,
        }],
    };
    let mut renderer = RustrenWgpuRenderer::new(spec, None).expect("wgpu init failed");
    let a = renderer.render_frame_rgba(0.0);
    assert_eq!(a.len(), 96 * 64 * 4);
    renderer.resize(128, 96).expect("resize failed");
    let b = renderer.render_frame_rgba(0.0);
    assert_eq!(b.len(), 128 * 96 * 4);
    assert!(b.chunks_exact(4).any(|p| p[3] > 0));
    renderer.resize(96, 64).expect("resize back failed");
    let c = renderer.render_frame_rgba(0.0);
    assert_eq!(c.len(), a.len());
    assert!(c.chunks_exact(4).any(|p| p[3] > 0));
}

#[test]
fn test_webm_alpha_preserves_transparency() {
    let glb = format!("{}/assets/mesh_cube.glb", env!("CARGO_MANIFEST_DIR"));
    if !std::path::Path::new(&glb).exists() || probe_adapter().is_err() {
        return;
    }
    let ffmpeg_ok = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ffmpeg_ok {
        return;
    }

    let spec = SceneSpec {
        width: 64,
        height: 64,
        fps: 30,
        duration: 0.1,
        msaa: 1,
        alpha: true,
        background: [0.0, 0.0, 0.0, 0.0],
        cull_backface: true,
        floor: FloorSpec::default(),
        camera: CameraSpec {
            fov_deg: 40.0,
            target: [0.0, 1.0, 0.0],
            distance: 6.0,
            height: 1.5,
            start_angle_deg: 0.0,
            orbit_deg: 0.0,
            use_spring_intro: false,
        },
        post: PostSpec {
            ink_outline: false,
            bloom: false,
            ..Default::default()
        },
        objects: vec![ObjectSpec {
            name: "cube".into(),
            glb,
            pos: [0.0, 0.0, 0.0],
            rot_deg: [0.0, 0.0, 0.0],
            scale: 1.0,
            auto_normalize: true,
            tint: [1.0, 1.0, 1.0, 1.0],
            explode_offset: [0.0, 0.0, 0.0],
            explode_start_s: 0.0,
            spin_y_deg_per_s: 0.0,
            hop_amp: 0.0,
            hop_freq: 4.2,
            instances: 1,
            instance_spacing: 2.4,
            wireframe: false,
        }],
    };

    let mut renderer = RustrenWgpuRenderer::new(spec, None).expect("wgpu init failed");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!(
        "rustren_gpu3d_alpha_{}_{}.webm",
        std::process::id(),
        stamp
    ));
    let (frames, _) = renderer
        .render_to_video(&tmp, 28, "fast")
        .expect("webm alpha render failed");
    assert_eq!(frames, 3);

    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-c:v", "libvpx-vp9", "-i"])
        .arg(&tmp)
        .args([
            "-vf",
            "alphaextract",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-",
        ])
        .output()
        .expect("ffmpeg alphaextract failed to run");
    let _ = std::fs::remove_file(&tmp);
    assert!(
        out.status.success(),
        "ffmpeg alphaextract failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout.len(), 64 * 64);
    assert!(
        out.stdout.contains(&0),
        "WebM alpha channel lost transparent pixels"
    );
    assert!(
        out.stdout.iter().any(|&v| v > 200),
        "WebM alpha channel lost opaque pixels"
    );
}

#[test]
fn test_headless_wgpu_alpha_cel_ink_and_bloom() {
    let glb = format!("{}/assets/mesh_cube.glb", env!("CARGO_MANIFEST_DIR"));
    if !std::path::Path::new(&glb).exists() {
        return;
    }
    if probe_adapter().is_err() {
        eprintln!("skipping GPU test: no compatible wgpu adapter");
        return;
    }

    let spec = SceneSpec {
        width: 320,
        height: 180,
        fps: 30,
        duration: 2.0,
        msaa: 4,
        alpha: true,
        background: [0.0, 0.0, 0.0, 0.0],
        cull_backface: true,
        floor: FloorSpec {
            enabled: false,
            ..Default::default()
        },
        camera: CameraSpec {
            fov_deg: 40.0,
            target: [0.0, 1.0, 0.0],
            distance: 4.5,
            height: 1.5,
            start_angle_deg: 0.0,
            orbit_deg: 180.0,
            use_spring_intro: false,
        },
        post: PostSpec {
            cel_blend: 1.0,
            cel_morph_window: None,
            ink_outline: true,
            ink_threshold: 0.018,
            ink_color: [0.02, 0.03, 0.06],
            bloom: true,
            bloom_threshold: 0.70,
            bloom_strength: 0.55,
            aces_tonemap: true,
        },
        objects: vec![ObjectSpec {
            name: "cube".into(),
            glb,
            pos: [0.0, 0.0, 0.0],
            rot_deg: [0.0, 180.0, 0.0],
            scale: 1.0,
            auto_normalize: true,
            tint: [1.0, 1.0, 1.0, 1.0],
            explode_offset: [0.0, 0.0, 0.0],
            explode_start_s: 0.0,
            spin_y_deg_per_s: 0.0,
            hop_amp: 0.0,
            hop_freq: 4.0,
            instances: 1,
            instance_spacing: 2.0,
            wireframe: false,
        }],
    };

    let mut renderer = RustrenWgpuRenderer::new(spec, None).expect("wgpu init failed");
    let qa = renderer.run_layout_qa(&[0, 30, 59]);
    assert!(qa.passed, "Layout QA failed: {:?}", qa.issues);

    let rgba = renderer.render_frame_rgba(0.2);
    assert_eq!(rgba.len(), 320 * 180 * 4);
    assert_eq!(rgba[3], 0, "Expected transparent corner pixel in alpha mode");

    let mut opaque = 0usize;
    let mut ink_px = 0usize;
    for px in rgba.chunks_exact(4) {
        if px[3] > 200 {
            opaque += 1;
            if px[0] < 45 && px[1] < 45 && px[2] < 55 {
                ink_px += 1;
            }
        }
    }
    assert!(opaque > 1500, "Expected visible 3D mesh pixels, got {}", opaque);
    assert!(ink_px > 60, "Expected GPU depth ink outline pixels, got {}", ink_px);
}
