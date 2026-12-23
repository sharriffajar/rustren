"""Rebuild the embedded Vulkan kernels with slangc. No shader compiler is needed by users.

Compiles all shared post/denoiser/SR/RR kernels and Tier 2 Software-BVH ray kernels to
zero-extension SPIR-V 1.3 (`OpCapability Shader` only — compatible with Vulkan 1.1+ GPUs
including Intel UHD 620/Iris Xe, AMD Vega iGPU, GTX 10xx/16xx, and Kaggle P100), plus
Tier 1 Hardware-RT ray-query kernels to SPIR-V 1.5 (`RayQueryKHR`).
"""
from pathlib import Path
import argparse
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
MSL = HERE.parent / "src/shaders.metal"
ENTRY = re.compile(r"kernel void (\w+)\((.*?)\n\) \{(.*?)^}", re.S | re.M)
ARG = re.compile(r"(.*?)\s+(\w+)\s+\[\[buffer\((\d+)\)\]\]")

# All storage buffers that hold packed IEEE-754 half4 values (8 bytes = uint2).
HALF4_BUFFERS = (
    "shadow_vis_out",
    "direct_unocc_out",
    "shadow_in",
    "shadow_out",
    "direct_unocc",
    "shadow_raw",
    "rr_diff_out",
    "rr_spec_out",
    "rr_diff_alb",
    "rr_spec_alb",
    "rr_emit_out",
    "prev_hist",
    "out_ctrl0",
    "out_ctrl1",
    "out_ycc_m1",
    "out_ycc_sig",
    "ctrl0_buf",
    "ctrl1_buf",
    "ycc_m1_buf",
    "ycc_sig_buf",
    "out_hist",
    "src_sr",
    "world_hash",
    "in_diff",
    "in_spec",
    "out_diff",
    "out_spec",
    "in_irrad",
    "out_irrad",
    "diff_irrad",
    "spec_irrad",
    "diff_alb",
    "spec_alb",
    "emit_buf",
)

HALF4_BUF_RE = re.compile(r"\b(" + "|".join(HALF4_BUFFERS) + r")\[([^\[\];]+)\]")


def lower_half4_and_uchar(code: str) -> str:
    """Lower Metal half4/uchar storage & literals to pure FP32/uint32 + GLSL.std.450 UnpackHalf2x16.

    Eliminates Float16, Int16, Int8, 16BitStorage, and 8BitStorage SPIR-V capabilities while
    preserving bit-exact buffer layouts and IEEE-754 binary16 storage values.
    """
    # Unused legacy CPU struct containing `uchar` arrays.
    code = code.replace(
        "    uchar octant_perm[8];\n    uchar _pad[8];",
        "    uint4 _unused_pad;",
    )

    # Texel fetch: 4-byte aligned RGBA8 texture heap read as one uint32 instead of 4 uint8 loads.
    code = code.replace(
        "    float4 c = float4(pixels[o], pixels[o + 1u], pixels[o + 2u], pixels[o + 3u]) * (1.0f / 255.0f);",
        "    uint px = pixels[o >> 2u];\n"
        "    float4 c = float4(float(px & 255u), float((px >> 8u) & 255u), float((px >> 16u) & 255u), float(px >> 24u)) * (1.0f / 255.0f);",
    )

    # RGBA8 output stores: pack 4 channels into a single uint32.
    code = code.replace(
        "uchar4(uchar(q.x), uchar(q.y), uchar(q.z), uchar(q.w))",
        "pack_u8x4(uint(q.x), uint(q.y), uint(q.z), uint(q.w))",
    )
    code = code.replace(
        "uchar4(uchar(q.x), uchar(q.y), uchar(q.z), 255u)",
        "pack_u8x4(uint(q.x), uint(q.y), uint(q.z), 255u)",
    )

    # Weight struct fields keep exact 8-byte binary16 layout using `uint2`.
    for struct_name in ("SRControllerWeights", "KPCNWeights"):
        code = re.sub(
            rf"(struct {struct_name} \{{)(.*?)(\n\}};)",
            lambda m: m.group(1) + re.sub(r"\bhalf4\b", "uint2", m.group(2)) + m.group(3),
            code,
            flags=re.S,
        )

    # Unpack weight fields when read in MLP dot products / biases.
    code = re.sub(r"\bW\.(W1|W2)\[([^\]]+)\]\[([^\]]+)\]", r"h4_load(W.\1[\2][\3])", code)
    code = re.sub(r"\bW\.(B1|B2)\[([^\]]+)\]", r"h4_load(W.\1[\2])", code)
    code = re.sub(r"\bW\.B2\b(?!\[)", "h4_load(W.B2)", code)

    # Helper `sample_h4_bilinear` reads `buf[...]` as `uint2`.
    code = re.sub(
        r"float4\(buf\[([^\]]+)\]\)",
        r"h4_load(buf[\1])",
        code,
    )

    # Lower all named half4 buffer writes (`buf[idx] = expr;`) and reads (`buf[idx]`).
    out_lines = []
    for line in code.splitlines():
        m_assign = re.match(
            r"^(\s*(?:if \([^)]+\)\s+)?)"
            r"(" + "|".join(HALF4_BUFFERS) + r")\[([^\[\];]+)\]\s*=\s*(.+);(\s*(?://.*)?)$",
            line,
        )
        if m_assign:
            prefix, name, idx_expr, rhs, suffix = m_assign.groups()
            rhs = HALF4_BUF_RE.sub(r"h4_load(\1[\2])", rhs)
            out_lines.append(f"{prefix}{name}[{idx_expr}] = h4_store({rhs});{suffix}")
        else:
            out_lines.append(HALF4_BUF_RE.sub(r"h4_load(\1[\2])", line))
    code = "\n".join(out_lines) + "\n"

    # Lower storage pointer declarations before turning remaining local `half` types into `float`.
    code = re.sub(r"device const half4\*", "StructuredBuffer<uint2>", code)
    code = re.sub(r"device half4\*", "RWStructuredBuffer<uint2>", code)
    code = re.sub(r"device const uchar\*", "StructuredBuffer<uint>", code)
    code = re.sub(r"device uchar4\*", "RWStructuredBuffer<uint>", code)

    # Remaining half locals/literals/constructors run in full-speed core FP32.
    code = re.sub(r"\b(\d+\.\d+)h\b", r"\1f", code)
    code = re.sub(r"\bhalf4\b", "float4", code)
    code = re.sub(r"\bhalf3\b", "float3", code)
    code = re.sub(r"\bhalf\b", "float", code)
    return code


def slang_types(code: str) -> str:
    # Lower Metal address spaces to Slang buffer types. Render math stays in the shared source.
    code = re.sub(r"(?:device|thread|constant) const (\w+)&", r"\1", code)
    code = re.sub(r"constant (\w+)&", r"\1", code)
    code = re.sub(r"thread (\w+)&", r"inout \1", code)
    code = code.replace("thread float outF[", "out float outF[")
    code = re.sub(r"(?:device const|constant) (\w+)\*", r"StructuredBuffer<\1>", code)
    code = re.sub(r"device (\w+)\*", r"RWStructuredBuffer<\1>", code)
    code = re.sub(r"as_type<(uint|float)>", r"as\1", code)
    code = re.sub(r"\*(fp_ptr|pp_ptr|env_hdr)\b", r"\1[0]", code)
    return code.replace("env_hdr->", "env_hdr[0].")


BASE_PRELUDE = """
#define constant static const
#define ushort uint
#define reverse_bits reversebits
#define mix lerp
#define fract frac
#define select(a,b,c) ((c) ? (b) : (a))

inline uint pack_u8x4(uint r, uint g, uint b, uint a) {
    return (r & 255u) | ((g & 255u) << 8u) | ((b & 255u) << 16u) | ((a & 255u) << 24u);
}

inline float4 h4_load(uint2 p) { return float4(unpackHalf2x16ToFloat(p.x), unpackHalf2x16ToFloat(p.y)); }
inline uint2 h4_store(float4 v) { return uint2(packHalf2x16(v.xy), packHalf2x16(v.zw)); }
"""

TIER1_PRELUDE = BASE_PRELUDE + """
#define primitive_acceleration_structure RaytracingAccelerationStructure
#define instance_acceleration_structure RaytracingAccelerationStructure
"""

TIER2_PRELUDE = BASE_PRELUDE + """
#define primitive_acceleration_structure StructuredBuffer<uint>
#define instance_acceleration_structure StructuredBuffer<uint>
"""


def compile_kernel(compiler, tmp: Path, out_name: str, params: str, body: str,
                   prelude: str, constants: str, common: str, profile: str,
                   sw_bvh: bool):
    globals_ = []
    locals_ = []
    for line in params.splitlines():
        line = line.split("//")[0].strip().rstrip(",")
        if not line or "thread_position_in_grid" in line:
            continue
        ty, param, binding = ARG.fullmatch(line).groups()
        if int(binding) != len(globals_):
            raise ValueError(f"{out_name} has nonconsecutive binding {binding}")
        if ty.startswith("constant ") and ty.endswith("&"):
            ty = "StructuredBuffer<" + ty.split()[1][:-1] + ">"
            locals_.append(f"let {param} = arg_{param}[0];")
        else:
            if sw_bvh and "acceleration_structure" in ty:
                ty = "StructuredBuffer<uint>"
            else:
                ty = slang_types(lower_half4_and_uchar(ty))
            locals_.append(f"let {param} = arg_{param};")
        globals_.append(f"[[vk::binding({binding}, 0)]] {ty} arg_{param};")

    shader = tmp / f"{out_name}.slang"
    lowered_body = slang_types(lower_half4_and_uchar(body))
    shader.write_text(
        "\n".join([
            prelude,
            constants,
            common,
            *globals_,
            "[shader(\"compute\")] [numthreads(8,8,1)] void main(uint3 tid : SV_DispatchThreadID) {",
            "uint2 gid = tid.xy;",
            *locals_,
            lowered_body,
            "}",
        ]),
        encoding="utf-8",
    )
    subprocess.run(
        [
            compiler,
            str(shader),
            "-target",
            "spirv",
            "-profile",
            profile,
            "-O2",
            "-g0",
            "-entry",
            "main",
            "-matrix-layout-row-major",
            "-o",
            str(tmp / f"{out_name}.spv"),
        ],
        check=True,
    )
    return len(globals_)


def compile_all(compiler, output: Path):
    constants = subprocess.check_output(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(HERE.parent / "Cargo.toml"),
            "--example",
            "shader_preamble",
        ],
        text=True,
        encoding="utf-8",
    )
    raw_source = MSL.read_text(encoding="utf-8")
    ray_query = (HERE / "ray_query.slang").read_text(encoding="utf-8")
    sw_bvh = (HERE / "sw_bvh.slang").read_text(encoding="utf-8")

    fingerprint = 0xCBF29CE484222325
    for text in (
        raw_source,
        ray_query,
        sw_bvh,
        Path(__file__).read_text(encoding="utf-8"),
        constants,
    ):
        for byte in text.encode("utf-8"):
            fingerprint = ((fingerprint ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF

    trimmed = raw_source[raw_source.index("constant float PI"):]
    begin = trimmed.index("inline bool hw_closest(")
    end = trimmed.index("// ── Environment Evaluation", begin)

    source_hw = trimmed[:begin] + ray_query + trimmed[end:]
    source_sw = trimmed[:begin] + sw_bvh + trimmed[end:]

    common_hw = slang_types(lower_half4_and_uchar(ENTRY.sub("", source_hw)))
    common_sw = slang_types(lower_half4_and_uchar(ENTRY.sub("", source_sw)))

    manifest = [
        "// Generated by vulkan/compile.py.",
        "#[rustfmt::skip]",
        "pub(super) fn lookup(name: &str) -> Option<(&'static [u8], usize, bool)> {",
        "    match name {",
    ]

    with tempfile.TemporaryDirectory() as tmp_dir:
        tmp = Path(tmp_dir)
        for match in ENTRY.finditer(trimmed):
            name, params, body = match.groups()
            uses_rays = "acceleration_structure" in params
            if uses_rays:
                # Tier 1: Hardware ray-query (Vulkan 1.2 / SPIR-V 1.5)
                cnt = compile_kernel(
                    compiler, tmp, name, params, body,
                    TIER1_PRELUDE, constants, common_hw, "spirv_1_5", sw_bvh=False,
                )
                manifest.append(
                    f'        "{name}" => Some((include_bytes!("{name}.spv"), {cnt}, true)),'
                )
                # Tier 2: Pure compute Software-BVH (Vulkan 1.1 / SPIR-V 1.3, zero extensions)
                sw_name = f"{name}_swbvh"
                cnt_sw = compile_kernel(
                    compiler, tmp, sw_name, params, body,
                    TIER2_PRELUDE, constants, common_sw, "spirv_1_3", sw_bvh=True,
                )
                manifest.append(
                    f'        "{sw_name}" => Some((include_bytes!("{sw_name}.spv"), {cnt_sw}, false)),'
                )
            else:
                # Shared post/denoise/SR/RR kernel (Vulkan 1.1 / SPIR-V 1.3, zero extensions)
                cnt = compile_kernel(
                    compiler, tmp, name, params, body,
                    TIER2_PRELUDE, constants, common_sw, "spirv_1_3", sw_bvh=True,
                )
                manifest.append(
                    f'        "{name}" => Some((include_bytes!("{name}.spv"), {cnt}, false)),'
                )

        manifest += ["        _ => None,", "    }", "}", ""]
        (tmp / "kernels.rs").write_text("\n".join(manifest), encoding="utf-8")
        (tmp / "inputs.fnv").write_text(f"{fingerprint:016x}\n", encoding="utf-8")
        for artifact in [*tmp.glob("*.spv"), tmp / "kernels.rs", tmp / "inputs.fnv"]:
            shutil.copyfile(artifact, output / artifact.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--slangc", default="slangc")
    parser.add_argument("--output", type=Path, default=HERE / "spv")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    compile_all(args.slangc, args.output)
