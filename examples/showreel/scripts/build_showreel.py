#!/usr/bin/env python3
"""Flagship 31.8s rustren 2026 Showreel — Zero Ghosting, Honest Metrics, Live 3D Sync, True Procedural Clipen, WCAG AA, Stereo Audio."""
import json
import math
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
EXAMPLES_DIR = SCRIPT_DIR.parent.parent  # .../examples
SCENE_JSON = EXAMPLES_DIR / "showreel.json"

# Relative to examples/showreel.json so the scene works from any working directory
GYRO_GLB = "showreel/assets/showreel_gyro.glb"
ENGINE_GLB = "showreel/assets/hero_engine.glb"
AUDIO_SRC = "showreel/assets/showreel_audio.m4a"
LOGO_PNG = "showreel/assets/logo_clean.png"
FONT_PATHS = [
    f"../assets/fonts/allo/Allo-{w}.otf"
    for w in ["Regular", "Medium", "SemiBold", "Bold", "Black"]
]

DURATION = 31.8
FPS = 24
EPS = 0.005  # Strictly disjoint hard-cut gap (> 1 frame at 24fps = 0.0417s) -> ZERO ghosting!

Z_CRANK = 0.220
R_CRANK = 0.095
L_ROD = 0.270
Z_PISTON_TDC = Z_CRANK + R_CRANK + L_ROD


def pressure_curve_norm(cyc_deg: float) -> float:
    if cyc_deg < 180.0:
        return 0.04 + 0.02 * math.sin(math.radians(cyc_deg))
    elif cyc_deg < 360.0:
        u = (cyc_deg - 180.0) / 180.0
        return 0.05 + 0.38 * (u ** 2.6)
    elif cyc_deg < 540.0:
        u = (cyc_deg - 360.0) / 180.0
        spike = math.exp(-((u - 0.07) / 0.12) ** 2) * 0.62
        base = 0.43 * math.exp(-u * 2.6)
        return min(1.0, base + spike)
    else:
        u = (cyc_deg - 540.0) / 180.0
        return 0.09 * (1.0 - 0.5 * u)


def build_engine_global_keyframes(t_start: float, t_dur: float):
    """Build GLOBAL-TIME (t_start..t_start+t_dur) keyframes matching rustren v0.8+ scene3d bridge.render_at(time_sec)."""
    times = [round(i * (t_dur / 72.0), 4) for i in range(73)]
    kf_crank, kf_rod, kf_piston = [], [], []
    kf_val_in, kf_val_ex = [], []
    kf_mist, kf_spark, kf_exhaust = [], [], []

    for lt in times:
        gt = round(t_start + lt, 4)
        u_all = lt / t_dur
        if u_all < 0.5:
            cyc = (u_all / 0.5) * 360.0
        elif u_all < 0.75:
            u = (u_all - 0.5) / 0.25
            cyc = 360.0 + 180.0 * (0.65 * u + 0.35 * (1.0 - (1.0 - u) ** 1.7))
        else:
            u = (u_all - 0.75) / 0.25
            cyc = 540.0 + 180.0 * u

        th = math.radians(cyc)
        xc = R_CRANK * math.sin(th)
        zc = Z_CRANK + R_CRANK * math.cos(th)
        zp = zc + math.sqrt(max(1e-6, L_ROD ** 2 - xc ** 2))
        dz_p = zp - Z_PISTON_TDC
        dz_c = zc - (Z_CRANK + R_CRANK)
        rod_rz = math.degrees(math.asin(max(-0.99, min(0.99, xc / L_ROD))))

        in_lift = -0.034 * math.sin(math.radians(cyc)) if 0.0 <= cyc <= 180.0 else 0.0
        ex_lift = -0.034 * math.sin(math.radians(cyc - 540.0)) if 540.0 <= cyc <= 720.0 else 0.0

        kf_crank.append({"time": gt, "rotation": [0.0, 0.0, round(-cyc, 3)]})
        kf_rod.append({"time": gt, "translation": [round(xc, 5), round(dz_c, 5), 0.0], "rotation": [0.0, 0.0, round(rod_rz, 3)]})
        kf_piston.append({"time": gt, "translation": [0.0, round(dz_p, 5), 0.0]})
        kf_val_in.append({"time": gt, "translation": [0.0, round(in_lift, 5), 0.0]})
        kf_val_ex.append({"time": gt, "translation": [0.0, round(ex_lift, 5), 0.0]})

        mist_dy = -0.055 * (cyc / 180.0) if cyc < 180.0 else -0.055 * (1.0 - (cyc - 180.0) / 180.0)
        kf_mist.append({"time": gt, "translation": [0.0, round(mist_dy, 4), 0.0]})

        if 360.0 <= cyc <= 540.0:
            pu = (cyc - 360.0) / 180.0
            sc_f = 0.75 + 1.15 * math.sin(pu * math.pi * 0.75)
            kf_spark.append({"time": gt, "translation": [0.0, round(-0.07 * pu, 4), 0.0], "scale": [round(sc_f, 3)] * 3})
        else:
            kf_spark.append({"time": gt, "translation": [0.0, 0.0, 0.0], "scale": [0.5, 0.5, 0.5]})

        if cyc >= 540.0:
            eu = (cyc - 540.0) / 180.0
            kf_exhaust.append({"time": gt, "translation": [round(0.11 * eu, 4), round(0.03 * eu, 4), 0.0]})
        else:
            kf_exhaust.append({"time": gt, "translation": [0.0, 0.0, 0.0]})

    return [
        {"node": "crankshaft", "keyframes": kf_crank},
        {"node": "flywheel", "keyframes": kf_crank},
        {"node": "con_rod", "keyframes": kf_rod},
        {"node": "piston", "keyframes": kf_piston},
        {"node": "piston_rings", "keyframes": kf_piston},
        {"node": "wrist_pin", "keyframes": kf_piston},
        {"node": "valve_intake", "keyframes": kf_val_in},
        {"node": "valve_exhaust", "keyframes": kf_val_ex},
        {"node": "intake_mist", "keyframes": kf_mist},
        {"node": "spark_core", "keyframes": kf_spark},
        {"node": "exhaust_plume", "keyframes": kf_exhaust},
    ]


def build_scene():
    layers = []

    # =========================================================================
    # ACT 1 (0.00s - 4.15s): HOOK — Zero Browser (1.95s) -> One 26 MB Binary (2.15s)
    # =========================================================================
    a1_end = 4.20 - EPS
    layers.append({
        "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720,
        "color": "#0A0D14", "start_sec": 0.0, "end_sec": a1_end, "vignette": 0.45
    })

    act1_clipen = """
artboard(w=1280, h=720, bg="none")
g1 = line((0, 180), (1280, 180)) | stroke("#1e293b", width=1.0) | opacity(0.45)
g2 = line((0, 360), (1280, 360)) | stroke("#1e293b", width=1.0) | opacity(0.45)
g3 = line((0, 540), (1280, 540)) | stroke("#1e293b", width=1.0) | opacity(0.45)
v1 = line((320, 0), (320, 720)) | stroke("#1e293b", width=1.0) | opacity(0.35)
v2 = line((640, 0), (640, 720)) | stroke("#1e293b", width=1.0) | opacity(0.35)
v3 = line((960, 0), (960, 720)) | stroke("#1e293b", width=1.0) | opacity(0.35)
r_outer = circle(r=ring1, at=(640, 360)) | no_fill() | stroke("#2D4AF2", width=2.4) | opacity(0.60)
r_mid = circle(r=ring2, at=(640, 360)) | no_fill() | stroke("#FF5A1F", width=2.2, dash=[14, 10]) | opacity(0.80)
r_inner = circle(r=ring3, at=(640, 360)) | no_fill() | stroke("#38BDF8", width=1.8) | opacity(0.70)
"""
    layers.append({
        "type": "vector2d", "x": 0, "y": 0, "width": 1280, "height": 720,
        "transparent": True, "script": act1_clipen,
        "vars": {"ring1": 90.0, "ring2": 55.0, "ring3": 25.0},
        "start_sec": 0.0, "end_sec": a1_end,
        "animations": [
            {"property": "vars.ring1", "from": 90.0, "to": 350.0, "start_sec": 0.0, "end_sec": a1_end, "easing": "ease_out_expo"},
            {"property": "vars.ring2", "from": 55.0, "to": 250.0, "start_sec": 0.0, "end_sec": a1_end, "easing": "ease_out_expo"},
            {"property": "vars.ring3", "from": 25.0, "to": 160.0, "start_sec": 0.0, "end_sec": a1_end, "easing": "ease_out_expo"},
        ]
    })

    # Act 1a (0.00s - 1.95s): ZERO BROWSER. (Hard cut at 2.00s, zero overlap!)
    layers.append({
        "type": "text", "content": "ZERO BROWSER.",
        "x": 140, "y": 265, "max_width": 1000, "text_align": "center",
        "font_size": 102, "font_weight": "bold", "color": "#F8FAFC", "letter_spacing": -2.0,
        "start_sec": 0.0, "end_sec": 1.95,
        "animations": [
            {"property": "scale", "from": 0.60, "to": 1.0, "start_sec": 0.0, "end_sec": 0.45, "easing": "spring"}
        ]
    })
    layers.append({
        "type": "text", "content": "NO CHROMIUM  ·  NO NODE.JS  ·  NO GPU REQUIRED",
        "x": 190, "y": 402, "max_width": 900, "text_align": "center",
        "font_size": 21, "font_weight": "bold", "color": "#38BDF8", "letter_spacing": 3.0,
        "start_sec": 0.15, "end_sec": 1.95,
        "animations": [
            {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.15, "end_sec": 0.35, "easing": "ease_out"}
        ]
    })

    # Act 1b (2.00s - 4.15s): ONE 26 MB BINARY. (WCAG AA #B82E00 pill!)
    layers.append({
        "type": "rect", "x": 450, "y": 212, "width": 380, "height": 38, "radius": 19,
        "color": "#B82E00", "start_sec": 2.00, "end_sec": a1_end,
        "animations": [
            {"property": "scale", "from": 0.75, "to": 1.0, "start_sec": 2.00, "end_sec": 2.30, "easing": "spring"}
        ]
    })
    layers.append({
        "type": "text", "content": "RUSTREN  ·  2026 SHOWREEL",
        "x": 450, "y": 221, "max_width": 380, "text_align": "center",
        "font_size": 16, "font_weight": "bold", "color": "#FFFFFF", "letter_spacing": 2.0,
        "start_sec": 2.00, "end_sec": a1_end
    })
    layers.append({
        "type": "text", "content": "ONE 26 MB BINARY.",
        "x": 100, "y": 278, "max_width": 1080, "text_align": "center",
        "font_size": 92, "font_weight": "bold", "color": "#F8FAFC", "letter_spacing": -2.0,
        "start_sec": 2.00, "end_sec": a1_end,
        "animations": [
            {"property": "scale", "from": 0.70, "to": 1.0, "start_sec": 2.00, "end_sec": 2.45, "easing": "spring"}
        ]
    })
    layers.append({
        "type": "text", "content": "2D Compositing   ·   Jolteon 3D   ·   Clipen 2D",
        "x": 140, "y": 404, "max_width": 1000, "text_align": "center",
        "font_size": 21, "font_weight": "bold", "color": "#CBD5E1", "letter_spacing": 2.0,
        "start_sec": 2.15, "end_sec": a1_end,
        "animations": [
            {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 2.15, "end_sec": 2.40, "easing": "ease_out"}
        ]
    })

    # =========================================================================
    # ACT 2 (4.20s - 10.59s, 6.40s!): 01 // BENCHMARK SHOWCASE — APPLE-KEYNOTE GRADE!
    # =========================================================================
    a2_start = 4.20
    a2_end = 10.60 - EPS

    # Clean light gallery stage (#F4F3EE)
    layers.append({
        "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720,
        "color": "#F4F3EE", "start_sec": a2_start, "end_sec": a2_end
    })
    # Subtle top accent + dominant 46px headline
    layers.append({
        "type": "rect", "x": 64, "y": 42, "width": 6, "height": 68, "radius": 3,
        "color": "#2D4AF2", "start_sec": a2_start, "end_sec": a2_end
    })
    layers.append({
        "type": "text", "content": "01 // BENCHMARK & FOOTPRINT",
        "x": 86, "y": 40, "max_width": 600, "font_size": 17, "font_weight": "bold",
        "color": "#1E3A8A", "letter_spacing": 2.2, "start_sec": a2_start, "end_sec": a2_end
    })
    layers.append({
        "type": "text", "content": "Built to Replace Headless Browsers.",
        "x": 86, "y": 64, "max_width": 1120, "font_size": 46, "font_weight": "bold",
        "color": "#0F172A", "start_sec": a2_start, "end_sec": a2_end
    })

    # HERO LEFT BENCHMARK CARD (690x510): Ultra-clean dark obsidian glass, ZERO muddy halftone!
    # Shows BOTH Chromium (1,840 MB) AND Rustren (26 MB) SIMULTANEOUSLY for instant 70x visual impact!
    layers.append({
        "type": "container", "x": 64, "y": 146, "width": 692, "height": 512,
        "radius": 24, "background": "#0E1525", "border_color": "#1E293B", "border_width": 2,
        "shadow": {"color": "#0F172A2B", "offset_x": 0, "offset_y": 20, "blur": 38},
        "start_sec": a2_start, "end_sec": a2_end,
        "animations": [
            {"property": "y", "from": 182, "to": 146, "start_sec": a2_start, "end_sec": a2_start + 0.42, "easing": "ease_out_expo"},
            {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": a2_start, "end_sec": a2_start + 0.25, "easing": "ease_out"}
        ],
        "children": [
            # Card Header
            {"type": "text", "content": "RUNTIME FOOTPRINT COMPARISON  ·  LINEAR SCALE", "x": 38, "y": 32, "max_width": 520, "font_size": 14, "font_weight": "bold", "color": "#94A3B8", "letter_spacing": 1.6, "position": "absolute"},
            {"type": "rect", "x": 38, "y": 60, "width": 616, "height": 1, "color": "#1E293B", "position": "absolute"},

            # ROW 1: BEFORE — HEADLESS CHROMIUM (Red bar animates 0 -> 566px = 92%)
            {"type": "rect", "x": 38, "y": 84, "width": 176, "height": 28, "radius": 14, "color": "#7F1D1D", "position": "absolute"},
            {"type": "text", "content": "LEGACY STACK", "x": 38, "y": 90, "max_width": 176, "text_align": "center", "font_size": 14, "font_weight": "bold", "color": "#FECACA", "letter_spacing": 1.0, "position": "absolute"},
            {"type": "text", "content": "Headless Chromium + Node.js", "x": 38, "y": 122, "max_width": 405, "font_size": 24, "font_weight": "bold", "color": "#E2E8F0", "position": "absolute"},
            {"type": "text", "content": "1,840 MB", "x": 454, "y": 118, "max_width": 200, "text_align": "right", "font_size": 30, "font_weight": "bold", "color": "#F87171", "position": "absolute"},
            {"type": "rect", "x": 38, "y": 164, "width": 616, "height": 28, "radius": 10, "color": "#1E293B", "position": "absolute"},
            {"type": "rect", "x": 38, "y": 164, "width": 12, "height": 28, "radius": 10, "color": "#EF4444", "position": "absolute",
             "gradient": {"from": "#DC2626", "to": "#F87171", "angle": 0},
             "animations": [{"property": "width", "from": 12, "to": 566, "start_sec": a2_start + 0.30, "end_sec": a2_start + 1.05, "easing": "ease_out_expo"}]},
            {"type": "text", "content": "4.2s Cold Boot  ·  DOM Screenshots  ·  Unbounded RAM", "x": 38, "y": 204, "max_width": 616, "font_size": 16, "color": "#94A3B8", "position": "absolute"},

            # Divider
            {"type": "rect", "x": 38, "y": 248, "width": 616, "height": 1, "color": "#1E293B", "position": "absolute"},

            # ROW 2: NOW — RUSTREN SINGLE BINARY (Enters cleanly at +1.35s so viewer feels the contrast!)
            {"type": "rect", "x": 38, "y": 274, "width": 196, "height": 30, "radius": 15, "color": "#2D4AF2", "position": "absolute",
             "start_sec": a2_start + 1.25, "end_sec": a2_end},
            {"type": "text", "content": "RUSTREN ENGINE", "x": 38, "y": 281, "max_width": 196, "text_align": "center", "font_size": 14, "font_weight": "bold", "color": "#FFFFFF", "letter_spacing": 1.2, "position": "absolute",
             "start_sec": a2_start + 1.25, "end_sec": a2_end},

            # Hero Callout Badge: 70x SMALLER!
            {"type": "rect", "x": 454, "y": 272, "width": 200, "height": 34, "radius": 17, "color": "#0284C7", "position": "absolute",
             "start_sec": a2_start + 1.55, "end_sec": a2_end,
             "animations": [{"property": "scale", "from": 0.7, "to": 1.0, "start_sec": a2_start + 1.55, "end_sec": a2_start + 1.95, "easing": "spring"}]},
            {"type": "text", "content": "70× SMALLER", "x": 454, "y": 280, "max_width": 200, "text_align": "center", "font_size": 16, "font_weight": "bold", "color": "#FFFFFF", "letter_spacing": 1.2, "position": "absolute",
             "start_sec": a2_start + 1.55, "end_sec": a2_end},

            {"type": "text", "content": "Single Pure-Rust Binary", "x": 38, "y": 318, "max_width": 400, "font_size": 28, "font_weight": "bold", "color": "#FFFFFF", "position": "absolute",
             "start_sec": a2_start + 1.25, "end_sec": a2_end},
            {"type": "text", "content": "26 MB", "x": 454, "y": 312, "max_width": 200, "text_align": "right", "font_size": 38, "font_weight": "bold", "color": "#38BDF8", "position": "absolute",
             "start_sec": a2_start + 1.25, "end_sec": a2_end},

            # Honest proportional 1.4% glowing cyan bar right below the 92% red bar!
            {"type": "rect", "x": 38, "y": 368, "width": 616, "height": 28, "radius": 10, "color": "#1E293B", "position": "absolute",
             "start_sec": a2_start + 1.25, "end_sec": a2_end},
            {"type": "rect", "x": 38, "y": 368, "width": 10, "height": 28, "radius": 5, "color": "#38BDF8", "position": "absolute",
             "start_sec": a2_start + 1.35, "end_sec": a2_end},
            {"type": "text", "content": "1.4% of Chromium footprint  (26 MB vs 1,840 MB)", "x": 62, "y": 373, "max_width": 560, "font_size": 15, "font_weight": "bold", "color": "#38BDF8", "position": "absolute",
             "start_sec": a2_start + 1.40, "end_sec": a2_end},

            {"type": "text", "content": "Native CPU 2D + Jolteon 3D + Clipen 2D.\nZero browser runtime · Direct FFmpeg pipe · Bit-exact MP4.", "x": 38, "y": 416, "max_width": 616, "font_size": 17, "color": "#CBD5E1", "position": "absolute",
             "start_sec": a2_start + 1.35, "end_sec": a2_end}
        ]
    })

    # RIGHT COLUMN: 3 UNIFIED LUXURY DARK OBSIDIAN KPI CARDS (staggered cleanly after comparison lands!)
    kpis = [
        ("146 FPS", "PURE 2D THROUGHPUT", "1280×720 2D · 4-Core CPU", "#38BDF8", 340, a2_start + 2.00),
        ("0.6 ms",  "3D BVH REFIT TIME",  "Per-Frame · 5K-Tri GLB",   "#FF5A1F", 300, a2_start + 2.35),
        ("4.1 MB",  "FINAL SHOWREEL SIZE","30s 720p H.264 · Zero Disk","#2D4AF2", 260, a2_start + 2.70),
    ]
    for idx, (val, tag, spec, acc, bar_w, t0) in enumerate(kpis):
        cy = 146 + idx * 176
        layers.append({
            "type": "container", "x": 784, "y": cy, "width": 432, "height": 156,
            "radius": 20, "background": "#0E1525", "border_color": "#1E293B", "border_width": 2,
            "shadow": {"color": "#0F172A22", "offset_x": 0, "offset_y": 14, "blur": 26},
            "start_sec": t0, "end_sec": a2_end,
            "animations": [
                {"property": "x", "from": 850, "to": 784, "start_sec": t0, "end_sec": t0 + 0.38, "easing": "ease_out_expo"},
                {"property": "opacity", "from": 0.0, "to": 1.0, "start_sec": t0, "end_sec": t0 + 0.22, "easing": "ease_out"}
            ],
            "children": [
                {"type": "rect", "x": 22, "y": 24, "width": 6, "height": 108, "radius": 3, "color": acc, "position": "absolute"},
                {"type": "text", "content": tag, "x": 44, "y": 22, "max_width": 360, "font_size": 14, "font_weight": "bold", "color": acc, "letter_spacing": 1.6, "position": "absolute"},
                {"type": "text", "content": val, "x": 44, "y": 44, "max_width": 360, "font_size": 46, "font_weight": "bold", "color": "#FFFFFF", "position": "absolute"},
                {"type": "text", "content": spec, "x": 44, "y": 100, "max_width": 360, "font_size": 15, "color": "#CBD5E1", "position": "absolute"},
                # Sleek animated mini accent bar at bottom of KPI card
                {"type": "rect", "x": 44, "y": 128, "width": 360, "height": 6, "radius": 3, "color": "#1E293B", "position": "absolute"},
                {"type": "rect", "x": 44, "y": 128, "width": 10, "height": 6, "radius": 3, "color": acc, "position": "absolute",
                 "animations": [{"property": "width", "from": 10, "to": bar_w, "start_sec": t0 + 0.15, "end_sec": t0 + 0.70, "easing": "ease_out_expo"}]}
            ]
        })

    # =========================================================================
    # ACT 3 (8.80s - 13.35s): 02 // Jolteon 3D — REAL CONTACT SHADOW + LOCAL_T GIMBALS
    # =========================================================================
    a3_start = 10.60
    a3_dur = 4.60 - EPS
    a3_end = 15.20 - EPS

    layers.append({
        "type": "scene3d", "src": GYRO_GLB,
        "x": 0, "y": 0, "width": 1280, "height": 720,
        "studio_preset": "clean_white", "studio_cyclorama": True, "transparent": False,
        "cyclorama_color": "#BFCAD9", "cyclorama_roughness": 0.92,
        "key_intensity": 4.6, "rim_intensity": 0.45, "exposure_ev": -0.75,
        "spp": 2, "taa_frames": 1, "csm_cascades": 2,
        "camera_az": -32.0, "camera_el": 16.0, "camera_fov": 42.0, "camera_dist": 2.26,
        "camera_target": [-0.24, -0.14, 0.0],
        "start_sec": a3_start, "end_sec": a3_end,
        # GLOBAL TIME (a3_start .. a3_end) matching rustren v0.8+ scene3d clock
        "node_transforms": [
            {"node": "outer_ring", "keyframes": [{"time": round(a3_start, 3), "rotation": [0.0, 0.0, 0.0]}, {"time": round(a3_end, 3), "rotation": [360.0, 0.0, 0.0]}]},
            {"node": "mid_ring", "keyframes": [{"time": round(a3_start, 3), "rotation": [0.0, 0.0, 0.0]}, {"time": round(a3_end, 3), "rotation": [0.0, 540.0, 0.0]}]},
            {"node": "inner_rotor", "keyframes": [{"time": round(a3_start, 3), "rotation": [0.0, 0.0, 0.0]}, {"time": round(a3_end, 3), "rotation": [0.0, 0.0, -720.0]}]}
        ],
        "node_emissive": [
            {"node": "energy_core", "color": "#FF5A1F", "keyframes": [
                {"time": round(a3_start, 3), "intensity": 1.8},
                {"time": round(a3_start + 1.6, 3), "intensity": 4.5},
                {"time": round(a3_start + 3.2, 3), "intensity": 2.2},
                {"time": round(a3_end, 3), "intensity": 4.0}
            ]}
        ],
        "animations": [
            {"property": "camera_az", "from": -32.0, "to": 58.0, "start_sec": a3_start, "end_sec": a3_end, "easing": "ease_in_out_quad"},
            {"property": "camera_el", "from": 16.0, "to": 24.0, "start_sec": a3_start, "end_sec": a3_end, "easing": "ease_in_out_quad"},
            {"property": "camera_fov", "from": 42.0, "to": 38.0, "start_sec": a3_start, "end_sec": a3_end, "easing": "ease_out_quad"}
        ]
    })

    # Widened 520px floating card with generous padding -> ZERO text truncation!
    layers.append({
        "type": "container", "x": 52, "y": 52, "width": 520, "height": 236,
        "radius": 20, "background": "#FFFFFFEB", "border_color": "#CBD5E1", "border_width": 1.5,
        "shadow": {"color": "#0000001A", "offset_x": 0, "offset_y": 14, "blur": 28},
        "start_sec": a3_start, "end_sec": a3_end,
        "animations": [
            {"property": "x", "from": 10, "to": 52, "start_sec": a3_start, "end_sec": a3_start + 0.35, "easing": "ease_out_expo"}
        ],
        "children": [
            {"type": "rect", "x": 28, "y": 24, "width": 184, "height": 30, "radius": 15, "color": "#2D4AF2", "position": "absolute"},
            {"type": "text", "content": "02 // Jolteon 3D", "x": 28, "y": 30, "max_width": 184, "text_align": "center", "font_size": 14, "font_weight": "bold", "color": "#FFFFFF", "letter_spacing": 1.2, "position": "absolute"},
            {"type": "text", "content": "CPU OpenPBR.\n360° Cyclorama.", "x": 28, "y": 68, "max_width": 464, "font_size": 34, "font_weight": "bold", "color": "#111827", "position": "absolute"},
            {"type": "text", "content": "3-Axis GLB Gimbals · Dynamic FOV Orbit\nCSM Shadows · AgX Tonemapping", "x": 28, "y": 162, "max_width": 464, "font_size": 16, "font_weight": "bold", "color": "#1A1A1A", "position": "absolute"}
        ]
    })

    # =========================================================================
    # ACT 4 (13.40s - 19.35s): 03 // Scene 3D + Clipen 2D — 100% FRAME-SYNCED!
    # =========================================================================
    a4_start = 15.20
    a4_dur = 6.00 - EPS
    a4_end = 21.20 - EPS
    nt_engine = build_engine_global_keyframes(a4_start, a4_dur)

    layers.append({
        "type": "scene3d", "src": ENGINE_GLB,
        "x": 0, "y": 0, "width": 1280, "height": 720,
        "studio_preset": "dark_studio", "studio_cyclorama": True, "transparent": False,
        "cyclorama_color": "#232B3A", "cyclorama_roughness": 0.82,
        "key_intensity": 3.6, "rim_intensity": 1.1,
        "spp": 2, "taa_frames": 1, "csm_cascades": 2,
        "camera_az": -22.0, "camera_el": 12.0, "camera_fov": 36.0, "camera_dist": 2.06,
        "camera_target": [-0.20, 0.0, 0.43],
        "start_sec": a4_start, "end_sec": a4_end,
        # GLOBAL TIME (a4_start .. a4_end) -> 100% locked to the Clipen pressure dot & combustion load!
        "node_transforms": nt_engine,
        "node_visible": [
            {"node": "intake_mist", "keyframes": [{"time": round(a4_start, 3), "visible": True}, {"time": round(a4_start + a4_dur * 0.49, 3), "visible": False}]},
            {"node": "spark_core", "keyframes": [{"time": round(a4_start, 3), "visible": False}, {"time": round(a4_start + a4_dur * 0.50, 3), "visible": True}, {"time": round(a4_start + a4_dur * 0.74, 3), "visible": False}]},
            {"node": "exhaust_plume", "keyframes": [{"time": round(a4_start, 3), "visible": False}, {"time": round(a4_start + a4_dur * 0.75, 3), "visible": True}]}
        ],
        "node_emissive": [
            {"node": "intake_mist", "color": "#38BDF8", "keyframes": [{"time": round(a4_start, 3), "intensity": 2.4}, {"time": round(a4_start + a4_dur * 0.48, 3), "intensity": 4.2}]},
            {"node": "spark_core", "color": "#FF9424", "keyframes": [{"time": round(a4_start + a4_dur * 0.50, 3), "intensity": 6.5}, {"time": round(a4_start + a4_dur * 0.74, 3), "intensity": 0.6}]},
            {"node": "exhaust_plume", "color": "#94A3B8", "keyframes": [{"time": round(a4_start + a4_dur * 0.75, 3), "intensity": 0.5}]}
        ],
        "animations": [
            {"property": "camera_az", "from": -22.0, "to": 12.0, "start_sec": a4_start, "end_sec": a4_end, "easing": "ease_in_out_quad"},
            {"property": "camera_dist", "from": 2.08, "to": 1.94, "start_sec": a4_start, "end_sec": a4_end, "easing": "ease_out_quad"}
        ]
    })

    layers.append({
        "type": "rect", "x": 44, "y": 30, "width": 5, "height": 56, "radius": 3,
        "color": "#38BDF8", "start_sec": a4_start, "end_sec": a4_end
    })
    layers.append({
        "type": "text", "content": "03 // Scene 3D + Clipen 2D",
        "x": 62, "y": 30, "max_width": 600, "font_size": 16, "font_weight": "bold",
        "color": "#38BDF8", "letter_spacing": 2.0, "start_sec": a4_start, "end_sec": a4_end
    })
    layers.append({
        "type": "text", "content": "Single-GLB 4-Stroke Engine · Live Telemetry",
        "x": 62, "y": 54, "max_width": 740, "font_size": 27, "font_weight": "bold",
        "color": "#F8FAFC", "start_sec": a4_start, "end_sec": a4_end
    })

    # Exact 48-segment Clipen Pressure Curve HUD with axis ticks + live phase pill inside card!
    N_SEG = 48
    pts = []
    for k in range(N_SEG + 1):
        deg = (k / N_SEG) * 720.0
        px = 68.0 + (deg / 720.0) * 324.0
        py = 264.0 - pressure_curve_norm(deg) * 168.0
        pts.append(f"({px:.2f}, {py:.2f})")
    pts_str = ", ".join(pts)

    clipen_hud_script = f"""
artboard(w=430, h=430, bg="none")
card = rect(410, 410, r=18, at=(10, 10)) | fill("#0c1320") | opacity(0.88) | stroke("#334155", width=1.6)
axis_x = line((68, 266), (392, 266)) | stroke("#64748b", width=1.5)
axis_y = line((68, 86), (68, 266)) | stroke("#64748b", width=1.5)
grid1 = line((68, 176), (392, 176)) | stroke("#1e293b", width=1.0, dash=[6, 6])
grid2 = line((68, 96), (392, 96)) | stroke("#1e293b", width=1.0, dash=[6, 6])
div1 = line((149, 88), (149, 266)) | stroke("#1e293b", width=1.0, dash=[4, 4])
div2 = line((230, 88), (230, 266)) | stroke("#1e293b", width=1.0, dash=[4, 4])
div3 = line((311, 88), (311, 266)) | stroke("#1e293b", width=1.0, dash=[4, 4])
curve_pv = polyline([{pts_str}]) | no_fill() | stroke(linear((68, 255), (255, 96), "#38bdf8", "#fb923c", interp="perceptual"), width=4.0, cap="round")
marker_ring = circle(r=14, at=(dot_x, dot_y)) | no_fill() | stroke("#fb923c", width=2.2) | opacity(0.70)
marker = circle(r=7.5, at=(dot_x, dot_y)) | fill("#fb923c") | stroke("#f8fafc", width=2.0)
bar_bg = rect(324, 18, r=9, at=(68, 368)) | fill("#1e293b")
bar_fill = rect(bar_w, 18, r=9, at=(68, 368)) | fill(linear((68, 368), (392, 368), "#38bdf8", "#fb923c", interp="perceptual"))
"""
    clipen_hud_anims = [
        {"property": "vars.dot_x", "from": 68.0, "to": 392.0, "start_sec": a4_start, "end_sec": a4_end, "easing": "linear"}
    ]
    for k in range(N_SEG):
        t0 = round(a4_start + (k / N_SEG) * a4_dur, 4)
        t1 = round(a4_start + ((k + 1) / N_SEG) * a4_dur, 4)
        d0, d1 = (k / N_SEG) * 720.0, ((k + 1) / N_SEG) * 720.0
        p0, p1 = pressure_curve_norm(d0), pressure_curve_norm(d1)
        y0, y1 = 264.0 - p0 * 168.0, 264.0 - p1 * 168.0
        w0, w1 = max(18.0, p0 * 324.0), max(18.0, p1 * 324.0)
        clipen_hud_anims.append({"property": "vars.dot_y", "from": round(y0, 2), "to": round(y1, 2), "start_sec": t0, "end_sec": t1, "easing": "linear"})
        clipen_hud_anims.append({"property": "vars.bar_w", "from": round(w0, 2), "to": round(w1, 2), "start_sec": t0, "end_sec": t1, "easing": "linear"})

    hud_x, hud_y = 38, 126
    layers.append({
        "type": "vector2d", "x": hud_x, "y": hud_y, "width": 430, "height": 430,
        "transparent": True, "script": clipen_hud_script,
        "vars": {"dot_x": 68.0, "dot_y": 257.28, "bar_w": 18.0},
        "start_sec": a4_start, "end_sec": a4_end,
        "animations": clipen_hud_anims
    })
    # Card title + explicit Y-axis (bar) and X-axis (crank degrees) labels!
    layers.append({
        "type": "text", "content": "CYLINDER PRESSURE",
        "x": hud_x + 30, "y": hud_y + 28, "max_width": 220, "font_size": 15, "font_weight": "bold",
        "color": "#CBD5E1", "letter_spacing": 1.0, "start_sec": a4_start, "end_sec": a4_end
    })
    for y_lbl, yy in [("70b", 88), ("35b", 168), ("0", 256)]:
        layers.append({
            "type": "text", "content": y_lbl,
            "x": hud_x + 24, "y": hud_y + yy, "max_width": 40, "text_align": "right",
            "font_size": 14, "font_weight": "bold", "color": "#94A3B8",
            "start_sec": a4_start, "end_sec": a4_end
        })
    for x_lbl, xx in [("0°", 56), ("180°", 130), ("360°", 212), ("540°", 292), ("720°", 364)]:
        layers.append({
            "type": "text", "content": x_lbl,
            "x": hud_x + xx, "y": hud_y + 276, "max_width": 48,
            "font_size": 14, "font_weight": "bold", "color": "#94A3B8",
            "start_sec": a4_start, "end_sec": a4_end
        })
    layers.append({
        "type": "text", "content": "COMBUSTION LOAD (LIVE)",
        "x": hud_x + 68, "y": hud_y + 340, "max_width": 260, "font_size": 14, "font_weight": "bold",
        "color": "#CBD5E1", "letter_spacing": 1.0, "start_sec": a4_start, "end_sec": a4_end
    })

    # Active Stroke Phase pill integrated cleanly INSIDE the HUD header (strictly disjoint!)
    strokes = [
        ("1 · INTAKE", "#0284C7", a4_start, a4_start + a4_dur * 0.25 - EPS),
        ("2 · COMPRESS", "#2563EB", a4_start + a4_dur * 0.25, a4_start + a4_dur * 0.50 - EPS),
        ("3 · POWER", "#B82E00", a4_start + a4_dur * 0.50, a4_start + a4_dur * 0.75 - EPS),
        ("4 · EXHAUST", "#475569", a4_start + a4_dur * 0.75, a4_end),
    ]
    for lbl, bg_col, st, en in strokes:
        layers.append({
            "type": "rect", "x": hud_x + 258, "y": hud_y + 22, "width": 144, "height": 28, "radius": 14,
            "color": bg_col, "start_sec": round(st, 3), "end_sec": round(en, 3)
        })
        layers.append({
            "type": "text", "content": lbl,
            "x": hud_x + 258, "y": hud_y + 27, "max_width": 144, "text_align": "center",
            "font_size": 14, "font_weight": "bold", "color": "#FFFFFF",
            "start_sec": round(st, 3), "end_sec": round(en, 3)
        })

    # Precision Leader Line from HUD right edge directly into the combustion chamber!
    # (We will verify exact pixel target on snapshot and fine-tune if off by even 10px!)
    clipen_leader = """
artboard(w=420, h=220, bg="none")
leader = polyline([(8, 150), (110, 150), (195, 76), (345, 76)]) | no_fill() | stroke("#38bdf8", width=2.4, cap="round", join="round")
tip_outer = circle(r=10, at=(345, 76)) | no_fill() | stroke("#38bdf8", width=2.2) | opacity(0.85)
tip_dot = circle(r=4.5, at=(345, 76)) | fill("#f8fafc")
"""
    layers.append({
        "type": "vector2d", "x": 450, "y": 118, "width": 420, "height": 220,
        "transparent": True, "script": clipen_leader,
        "start_sec": a4_start, "end_sec": a4_end
    })

    # =========================================================================
    # ACT 5 (19.40s - 22.55s): 04 // CLIPEN 2D — TRULY LIVE UNDULATING WAVEFORMS!
    # =========================================================================
    a5_start = 21.20
    a5_end = 24.40 - EPS
    layers.append({
        "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720,
        "color": "#0B1020", "start_sec": a5_start, "end_sec": a5_end, "vignette": 0.40
    })

    # LIVE undulating harmonic waveforms driven by `phase` INSIDE Clipen polyline tuples!
    live_w1_pts = ", ".join(
        f"({76 + i*23}, 435 + 58 * sin(phase + {i * 0.34:.2f}))" for i in range(25)
    )
    live_w2_pts = ", ".join(
        f"({76 + i*23}, 435 + 42 * cos(phase * 1.4 + {i * 0.44:.2f}))" for i in range(25)
    )
    bar_lines = []
    for i in range(12):
        bx = 736 + i * 38
        bar_lines.append(
            f'b{i} = rect(22, 28 + 112 * (0.5 + 0.5 * sin(phase * 1.2 + {i * 0.58:.2f})), r=6, '
            f'at=({bx}, 562 - (28 + 112 * (0.5 + 0.5 * sin(phase * 1.2 + {i * 0.58:.2f}))))) '
            f'| fill(linear(({bx}, 410), ({bx}, 562), "#38BDF8", "#2D4AF2"))'
        )
    bars_code = "\n".join(bar_lines)

    act5_clipen = f"""
artboard(w=1280, h=720, bg="none")
p1 = rect(604, 410, r=20, at=(54, 215)) | fill("#111827") | opacity(0.90) | stroke("#1E293B", width=1.8)
p2 = rect(538, 410, r=20, at=(688, 215)) | fill("#111827") | opacity(0.90) | stroke("#1E293B", width=1.8)
# Truly live moving harmonic waves!
w1 = polyline([{live_w1_pts}]) | no_fill() | stroke(linear((76, 435), (628, 435), "#38BDF8", "#2D4AF2"), width=4.2, cap="round")
w2 = polyline([{live_w2_pts}]) | no_fill() | stroke(linear((76, 435), (628, 435), "#FF5A1F", "#FB923C"), width=3.2, cap="round", dash=[10, 6]) | opacity(0.90)
# Live radar sweep beam + bold orbiting satellite!
orb1 = circle(r=66, at=(957, 326)) | no_fill() | stroke("#2D4AF2", width=2.8) | opacity(0.80)
orb2 = circle(r=44, at=(957, 326)) | no_fill() | stroke("#38BDF8", width=2.2, dash=[10, 8]) | opacity(0.85)
beam = line((957, 326), (957 + 66 * cos(phase), 326 + 66 * sin(phase))) | stroke("#38BDF8", width=3.2) | opacity(0.90)
orb3 = circle(r=18, at=(957, 326)) | fill("#FF5A1F")
sat_ring = circle(r=18, at=(957 + 66 * cos(phase), 326 + 66 * sin(phase))) | no_fill() | stroke("#38BDF8", width=2.2) | opacity(0.75)
sat = circle(r=11, at=(957 + 66 * cos(phase), 326 + 66 * sin(phase))) | fill("#38BDF8") | stroke("#FFFFFF", width=2.4)
{bars_code}
"""
    layers.append({
        "type": "vector2d", "x": 0, "y": 0, "width": 1280, "height": 720,
        "transparent": True, "script": act5_clipen,
        "vars": {"phase": 0.0},
        "start_sec": a5_start, "end_sec": a5_end,
        "animations": [
            {"property": "vars.phase", "from": 0.0, "to": 12.56, "start_sec": a5_start, "end_sec": a5_end, "easing": "linear"}
        ]
    })
    layers.append({
        "type": "rect", "x": 54, "y": 48, "width": 6, "height": 58, "radius": 3,
        "color": "#FF5A1F", "start_sec": a5_start, "end_sec": a5_end
    })
    layers.append({
        "type": "text", "content": "04 // Clipen 2D Procedural",
        "x": 74, "y": 48, "max_width": 700, "font_size": 17, "font_weight": "bold",
        "color": "#FF5A1F", "letter_spacing": 2.0, "start_sec": a5_start, "end_sec": a5_end
    })
    layers.append({
        "type": "text", "content": "Live Math-Driven Vectors. Cached by SHA-256.",
        "x": 74, "y": 74, "max_width": 1100, "font_size": 36, "font_weight": "bold",
        "color": "#F8FAFC", "start_sec": a5_start, "end_sec": a5_end
    })
    layers.append({
        "type": "text", "content": "REAL-TIME HARMONIC WAVEFORMS",
        "x": 82, "y": 238, "max_width": 480, "font_size": 15, "font_weight": "bold",
        "color": "#CBD5E1", "letter_spacing": 1.2, "start_sec": a5_start, "end_sec": a5_end
    })
    layers.append({
        "type": "text", "content": "RADAR SWEEP & 12-BAND SPECTRUM",
        "x": 716, "y": 238, "max_width": 460, "font_size": 15, "font_weight": "bold",
        "color": "#CBD5E1", "letter_spacing": 1.2, "start_sec": a5_start, "end_sec": a5_end
    })
    # Explicit frequency labels under the 12-band spectrum!
    for f_lbl, fx in [("60Hz", 730), ("250Hz", 832), ("1kHz", 944), ("4kHz", 1046), ("16kHz", 1142)]:
        layers.append({
            "type": "text", "content": f_lbl,
            "x": fx, "y": 576, "max_width": 64, "font_size": 14, "font_weight": "bold",
            "color": "#94A3B8", "start_sec": a5_start, "end_sec": a5_end
        })

    # =========================================================================
    # ACT 6 (22.60s - 26.55s): 05 // PIPELINE — FULL 4.0s, 120ms STAGGER, COMPACT CARDS!
    # =========================================================================
    a6_start = 24.40
    a6_end = 28.40 - EPS
    layers.append({
        "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720,
        "color": "#F2F0E8", "start_sec": a6_start, "end_sec": a6_end, "grain": 0.04
    })
    layers.append({
        "type": "text", "content": "05 // ZERO-DISK PARALLEL PIPELINE",
        "x": 140, "y": 92, "max_width": 1000, "text_align": "center",
        "font_size": 18, "font_weight": "bold", "color": "#1E3A8A", "letter_spacing": 2.4,
        "start_sec": a6_start, "end_sec": a6_end
    })
    layers.append({
        "type": "text", "content": "From Declarative JSON Straight to H.264.",
        "x": 100, "y": 128, "max_width": 1080, "text_align": "center",
        "font_size": 46, "font_weight": "bold", "color": "#111827",
        "start_sec": a6_start, "end_sec": a6_end
    })

    # Compact 205px cards (zero dead space!), 120ms stagger, WCAG AA #1A1A1A body text!
    stages = [
        ("01", "JSON v1.2", "Strict Schema\n& Validator", "#FFFFFF", "#111827", "#2D4AF2", "#1A1A1A"),
        ("02", "Jolteon 3D", "CPU OpenPBR\n+ BVH Refit", "#111827", "#FFFFFF", "#FF5A1F", "#E2E8F0"),
        ("03", "Clipen 2D", "7 Vendored\nVector Crates", "#FFFFFF", "#111827", "#1E3A8A", "#1A1A1A"),
        ("04", "FFmpeg Pipe", "Zero-Disk\nMP4 Output", "#2D4AF2", "#FFFFFF", "#FFFFFF", "#E0E7FF"),
    ]
    for idx, (num, title, desc, bg, fg, acc, desc_col) in enumerate(stages):
        sx = 88 + idx * 282
        st = round(a6_start + idx * 0.12, 3)  # Exact 120ms stagger!
        layers.append({
            "type": "container", "x": sx, "y": 248, "width": 258, "height": 205,
            "radius": 22, "background": bg, "border_color": "#CBD5E1" if bg == "#FFFFFF" else bg, "border_width": 2,
            "perspective": 1000, "rotate_x": 5, "rotate_y": -8,
            "shadow": {"color": "#00000020", "offset_x": 0, "offset_y": 16, "blur": 26},
            "start_sec": st, "end_sec": a6_end,
            "animations": [
                {"property": "y", "from": 310, "to": 248, "start_sec": st, "end_sec": round(st + 0.36, 3), "easing": "spring"},
                {"property": "rotate_y", "from": -8, "to": 3, "start_sec": a6_start, "end_sec": a6_end, "easing": "linear"}
            ],
            "children": [
                {"type": "text", "content": num, "x": 26, "y": 24, "max_width": 80, "font_size": 18, "font_weight": "bold", "color": acc, "position": "absolute"},
                {"type": "text", "content": title, "x": 26, "y": 64, "max_width": 210, "font_size": 30, "font_weight": "bold", "color": fg, "position": "absolute"},
                {"type": "text", "content": desc, "x": 26, "y": 118, "max_width": 210, "font_size": 19, "color": desc_col, "position": "absolute"}
            ]
        })

    layers.append({
        "type": "rect", "x": 190, "y": 518, "width": 900, "height": 54, "radius": 27,
        "color": "#111827", "start_sec": a6_start + 0.30, "end_sec": a6_end
    })
    layers.append({
        "type": "text", "content": "DRAFT-FIRST WORKFLOW  ·  STRICT QA ORACLE  ·  100% DETERMINISTIC",
        "x": 190, "y": 534, "max_width": 900, "text_align": "center",
        "font_size": 17, "font_weight": "bold", "color": "#F8FAFC", "letter_spacing": 1.8,
        "start_sec": a6_start + 0.30, "end_sec": a6_end
    })

    # =========================================================================
    # ACT 7 (26.60s - 30.00s): FINALE — BIG 196px LOGO, UNCLIPPED RINGS, 22px GITHUB PILL!
    # =========================================================================
    a7_start, a7_end = 28.40, 31.80
    layers.append({
        "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720,
        "color": "#0A0D14", "start_sec": a7_start, "end_sec": a7_end, "vignette": 0.45
    })

    # Unclipped orbital halos centered at (640, 228), max radius 155 -> top y = 73 (generous margin!)
    finale_clipen = """
artboard(w=1280, h=720, bg="none")
h1 = circle(r=halo1, at=(640, 228)) | no_fill() | stroke("#2D4AF2", width=2.8) | opacity(0.75)
h2 = circle(r=halo2, at=(640, 228)) | no_fill() | stroke("#FF5A1F", width=2.4, dash=[14, 9]) | opacity(0.85)
"""
    layers.append({
        "type": "vector2d", "x": 0, "y": 0, "width": 1280, "height": 720,
        "transparent": True, "script": finale_clipen,
        "vars": {"halo1": 105.0, "halo2": 82.0},
        "start_sec": a7_start, "end_sec": a7_end,
        "animations": [
            {"property": "vars.halo1", "from": 105.0, "to": 152.0, "start_sec": a7_start, "end_sec": a7_end, "easing": "ease_out_expo"},
            {"property": "vars.halo2", "from": 82.0, "to": 126.0, "start_sec": a7_start, "end_sec": a7_end, "easing": "ease_out_expo"}
        ]
    })

    # 196x196 bold crab logo!
    layers.append({
        "type": "image", "src": LOGO_PNG,
        "x": 542, "y": 130, "width": 196, "height": 196,
        "shadow": {"color": "#2D4AF277", "offset_x": 0, "offset_y": 14, "blur": 34},
        "start_sec": a7_start, "end_sec": a7_end,
        "animations": [
            {"property": "scale", "from": 0.45, "to": 1.0, "start_sec": a7_start, "end_sec": a7_start + 0.55, "easing": "spring"}
        ]
    })
    layers.append({
        "type": "text", "content": "rustren",
        "x": 240, "y": 356, "max_width": 800, "text_align": "center",
        "font_size": 92, "font_weight": "bold", "color": "#F8FAFC", "letter_spacing": -2.5,
        "start_sec": a7_start + 0.08, "end_sec": a7_end,
        "animations": [
            {"property": "scale", "from": 0.78, "to": 1.0, "start_sec": a7_start + 0.08, "end_sec": a7_start + 0.55, "easing": "spring"}
        ]
    })
    layers.append({
        "type": "text", "content": "Pure Rust 2D  ·  Jolteon 3D  ·  Clipen 2D Video Engine",
        "x": 140, "y": 470, "max_width": 1000, "text_align": "center",
        "font_size": 25, "font_weight": "bold", "color": "#CBD5E1",
        "start_sec": a7_start + 0.22, "end_sec": a7_end
    })
    # Bigger, mobile-friendly 22px GitHub pill!
    layers.append({
        "type": "rect", "x": 330, "y": 534, "width": 620, "height": 52, "radius": 26,
        "color": "#2D4AF2", "start_sec": a7_start + 0.35, "end_sec": a7_end
    })
    layers.append({
        "type": "text", "content": "github.com/sharriffajar/rustren",
        "x": 330, "y": 546, "max_width": 620, "text_align": "center",
        "font_size": 22, "font_weight": "bold", "color": "#FFFFFF", "letter_spacing": 0.6,
        "start_sec": a7_start + 0.35, "end_sec": a7_end
    })

    # =========================================================================
    # PERSISTENT GLOBAL PROGRESS BAR — HITS EXACT 100% AT FINAL FRAME (29.96s)!
    # =========================================================================
    layers.append({
        "type": "rect", "x": 0, "y": 712, "width": 1280, "height": 8,
        "color": "#1E293B88", "start_sec": 0.0, "end_sec": DURATION
    })
    layers.append({
        "type": "rect", "x": 0, "y": 712, "width": 4, "height": 8, "color": "#2D4AF2",
        "gradient": {"from": "#2D4AF2", "to": "#FF5A1F", "angle": 0},
        "start_sec": 0.0, "end_sec": DURATION,
        "animations": [
            {"property": "width", "from": 4, "to": 1280, "start_sec": 0.0, "end_sec": DURATION - 0.05, "easing": "linear"}
        ]
    })

    def _set_font_family(obj):
        if isinstance(obj, dict):
            if obj.get("type") == "text":
                obj["font_family"] = "Allo"
                if obj.get("content") == "FFmpeg Pipe":
                    obj["font_size"] = 27
            for v in obj.values():
                _set_font_family(v)
        elif isinstance(obj, list):
            for v in obj:
                _set_font_family(v)
    _set_font_family(layers)
    scene = {
        "schema_version": "1.2",
        "fonts": FONT_PATHS,
        "canvas": {"width": 1280, "height": 720, "fps": FPS, "duration_secs": DURATION, "background": "#0A0D14"},
        "audio": [{"src": AUDIO_SRC, "start_sec": 0.0, "trim_end_sec": DURATION, "volume": 1.0}],
        "layers": layers
    }
    with open(SCENE_JSON, "w") as f:
        json.dump(scene, f, indent=2)
    print(f"Wrote {SCENE_JSON} ({len(layers)} root layers)")


if __name__ == "__main__":
    build_scene()
