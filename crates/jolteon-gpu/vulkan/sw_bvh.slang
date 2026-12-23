// Tier 2 pure-compute 2-level Software BVH (TLAS + per-mesh BLAS) packed in a single
// StructuredBuffer<uint>. Requires only core Vulkan 1.1 / SPIR-V 1.3 (OpCapability Shader).

float3 sw_safe_inv_dir(float3 d) {
    return float3(
        abs(d.x) > 1e-20f ? (1.0f / d.x) : ((d.x >= 0.0f) ? 1e20f : -1e20f),
        abs(d.y) > 1e-20f ? (1.0f / d.y) : ((d.y >= 0.0f) ? 1e20f : -1e20f),
        abs(d.z) > 1e-20f ? (1.0f / d.z) : ((d.z >= 0.0f) ? 1e20f : -1e20f)
    );
}

bool sw_aabb_hit(StructuredBuffer<uint> accel, uint node_word,
                 float3 o, float3 inv_d, float t_min, float t_max,
                 out float t_near) {
    float3 bmin = float3(
        asfloat(accel[node_word + 0u]),
        asfloat(accel[node_word + 1u]),
        asfloat(accel[node_word + 2u])
    );
    float3 bmax = float3(
        asfloat(accel[node_word + 4u]),
        asfloat(accel[node_word + 5u]),
        asfloat(accel[node_word + 6u])
    );
    float3 t0 = (bmin - o) * inv_d;
    float3 t1 = (bmax - o) * inv_d;
    float3 tmin_v = min(t0, t1);
    float3 tmax_v = max(t0, t1);
    // Conservative outward inflation avoids edge leaks on grazing rays (Woop 2013).
    tmax_v = tmax_v + abs(tmax_v) * 1e-6f + float3(1e-7f);
    float t_enter = max(max(tmin_v.x, tmin_v.y), max(tmin_v.z, t_min));
    float t_exit = min(min(tmax_v.x, tmax_v.y), min(tmax_v.z, t_max));
    t_near = t_enter;
    return t_enter <= t_exit;
}

bool sw_intersect_tri(float3 o, float3 d, float3 v0, float3 v1, float3 v2,
                      float t_min, float t_max,
                      out float t_hit, out float u_hit, out float v_hit) {
    float3 e1 = v1 - v0;
    float3 e2 = v2 - v0;
    float3 pvec = cross(d, e2);
    float det = dot(e1, pvec);
    if (abs(det) < 1e-20f) {
        t_hit = 0.0f; u_hit = 0.0f; v_hit = 0.0f;
        return false;
    }
    float inv_det = 1.0f / det;
    float3 tvec = o - v0;
    float u = dot(tvec, pvec) * inv_det;
    if (u < -1e-6f || u > 1.0f + 1e-6f) {
        t_hit = 0.0f; u_hit = 0.0f; v_hit = 0.0f;
        return false;
    }
    float3 qvec = cross(tvec, e1);
    float v = dot(d, qvec) * inv_det;
    if (v < -1e-6f || (u + v) > 1.0f + 1e-6f) {
        t_hit = 0.0f; u_hit = 0.0f; v_hit = 0.0f;
        return false;
    }
    float t = dot(e2, qvec) * inv_det;
    if (t < t_min || t > t_max) {
        t_hit = 0.0f; u_hit = 0.0f; v_hit = 0.0f;
        return false;
    }
    t_hit = t;
    u_hit = clamp(u, 0.0f, 1.0f);
    v_hit = clamp(v, 0.0f, 1.0f - u_hit);
    return true;
}

bool hw_closest(StructuredBuffer<uint> accel, bool has_alpha_mask,
                StructuredBuffer<GpuVertex> verts, StructuredBuffer<uint> tri_indices,
                StructuredBuffer<uint> tri_mats, StructuredBuffer<GpuInstance> instances,
                StructuredBuffer<GpuMaterial> mats,
                StructuredBuffer<GpuTexDesc> descs, StructuredBuffer<uint> pixels,
                float3 origin, float3 direction, float t_min, float t_max,
                out HitInfo best, bool shadow_ray = false, uint ray_mask = MASK_ALL_VISIBLE) {
    best = {};
    best.inst_id = INVALID_PRIM;
    best.prim_id = INVALID_PRIM;
    best.t = t_max;

    uint tlas_node_off = accel[0];
    uint tlas_node_cnt = accel[1];
    uint inst_data_off = accel[2];
    uint blas_node_off = accel[4];
    uint blas_tri_off = accel[5];
    if (tlas_node_cnt == 0u) return false;

    uint mask = shadow_ray ? (ray_mask & MASK_ALL_SHADOW) : ray_mask;
    if (mask == 0u) return false;

    float best_t = t_max;
    bool found = false;
    float3 inv_d_w = sw_safe_inv_dir(direction);

    float root_t = 0.0f;
    if (!sw_aabb_hit(accel, tlas_node_off, origin, inv_d_w, t_min, best_t, root_t)) {
        return false;
    }

    uint tlas_stack_n[32];
    float tlas_stack_t[32];
    uint tlas_sp = 0u;
    tlas_stack_n[0] = 0u;
    tlas_stack_t[0] = root_t;
    tlas_sp = 1u;

    uint blas_stack_n[48];
    float blas_stack_t[48];

    while (tlas_sp > 0u) {
        tlas_sp -= 1u;
        float node_t = tlas_stack_t[tlas_sp];
        if (node_t > best_t) continue;
        uint node_idx = tlas_stack_n[tlas_sp];
        uint node_w = tlas_node_off + node_idx * 8u;
        uint left_or_first = accel[node_w + 3u];
        uint right_or_count = accel[node_w + 7u];

        if ((right_or_count & 0x80000000u) == 0u) {
            float tl = 0.0f, tr = 0.0f;
            bool hl = sw_aabb_hit(accel, tlas_node_off + left_or_first * 8u, origin, inv_d_w, t_min, best_t, tl);
            bool hr = sw_aabb_hit(accel, tlas_node_off + right_or_count * 8u, origin, inv_d_w, t_min, best_t, tr);
            if (hl && hr) {
                uint first_c = (tl <= tr) ? left_or_first : right_or_count;
                float first_t = (tl <= tr) ? tl : tr;
                uint second_c = (tl <= tr) ? right_or_count : left_or_first;
                float second_t = (tl <= tr) ? tr : tl;
                if (tlas_sp + 2u <= 32u) {
                    tlas_stack_n[tlas_sp] = second_c;
                    tlas_stack_t[tlas_sp] = second_t;
                    tlas_sp += 1u;
                    tlas_stack_n[tlas_sp] = first_c;
                    tlas_stack_t[tlas_sp] = first_t;
                    tlas_sp += 1u;
                }
            } else if (hl) {
                if (tlas_sp < 32u) {
                    tlas_stack_n[tlas_sp] = left_or_first;
                    tlas_stack_t[tlas_sp] = tl;
                    tlas_sp += 1u;
                }
            } else if (hr) {
                if (tlas_sp < 32u) {
                    tlas_stack_n[tlas_sp] = right_or_count;
                    tlas_stack_t[tlas_sp] = tr;
                    tlas_sp += 1u;
                }
            }
            continue;
        }

        uint inst_cnt = right_or_count & 0x7FFFFFFFu;
        for (uint k = 0u; k < inst_cnt; ++k) {
            uint iw = inst_data_off + (left_or_first + k) * 16u;
            uint inst_mask = accel[iw + 13u];
            if ((inst_mask & mask) == 0u) continue;

            uint blas_root = accel[iw + 12u];
            uint inst_id = accel[iw + 14u];
            uint inst_flags = accel[iw + 15u];

            float4 r0 = float4(asfloat(accel[iw + 0u]), asfloat(accel[iw + 1u]), asfloat(accel[iw + 2u]), asfloat(accel[iw + 3u]));
            float4 r1 = float4(asfloat(accel[iw + 4u]), asfloat(accel[iw + 5u]), asfloat(accel[iw + 6u]), asfloat(accel[iw + 7u]));
            float4 r2 = float4(asfloat(accel[iw + 8u]), asfloat(accel[iw + 9u]), asfloat(accel[iw + 10u]), asfloat(accel[iw + 11u]));
            float3 o_l = float3(dot(r0.xyz, origin) + r0.w, dot(r1.xyz, origin) + r1.w, dot(r2.xyz, origin) + r2.w);
            float3 d_l = float3(dot(r0.xyz, direction), dot(r1.xyz, direction), dot(r2.xyz, direction));
            float3 inv_d_l = sw_safe_inv_dir(d_l);

            float br_t = 0.0f;
            if (!sw_aabb_hit(accel, blas_node_off + blas_root * 8u, o_l, inv_d_l, t_min, best_t, br_t)) {
                continue;
            }

            GpuInstance ginst = instances[inst_id];
            uint vert_off = asuint(ginst.nrm_r0.w);
            uint tri_off = asuint(ginst.nrm_r1.w);
            bool test_alpha = has_alpha_mask && ((inst_flags & 1u) == 0u);

            uint blas_sp = 1u;
            blas_stack_n[0] = blas_root;
            blas_stack_t[0] = br_t;

            while (blas_sp > 0u) {
                blas_sp -= 1u;
                float b_t = blas_stack_t[blas_sp];
                if (b_t > best_t) continue;
                uint bn_idx = blas_stack_n[blas_sp];
                uint bw = blas_node_off + bn_idx * 8u;
                uint b_lf = accel[bw + 3u];
                uint b_rc = accel[bw + 7u];

                if ((b_rc & 0x80000000u) == 0u) {
                    float tl = 0.0f, tr = 0.0f;
                    bool hl = sw_aabb_hit(accel, blas_node_off + b_lf * 8u, o_l, inv_d_l, t_min, best_t, tl);
                    bool hr = sw_aabb_hit(accel, blas_node_off + b_rc * 8u, o_l, inv_d_l, t_min, best_t, tr);
                    if (hl && hr) {
                        uint fc = (tl <= tr) ? b_lf : b_rc;
                        float ft = (tl <= tr) ? tl : tr;
                        uint sc = (tl <= tr) ? b_rc : b_lf;
                        float st = (tl <= tr) ? tr : tl;
                        if (blas_sp + 2u <= 48u) {
                            blas_stack_n[blas_sp] = sc;
                            blas_stack_t[blas_sp] = st;
                            blas_sp += 1u;
                            blas_stack_n[blas_sp] = fc;
                            blas_stack_t[blas_sp] = ft;
                            blas_sp += 1u;
                        }
                    } else if (hl) {
                        if (blas_sp < 48u) {
                            blas_stack_n[blas_sp] = b_lf;
                            blas_stack_t[blas_sp] = tl;
                            blas_sp += 1u;
                        }
                    } else if (hr) {
                        if (blas_sp < 48u) {
                            blas_stack_n[blas_sp] = b_rc;
                            blas_stack_t[blas_sp] = tr;
                            blas_sp += 1u;
                        }
                    }
                    continue;
                }

                uint tri_cnt = b_rc & 0x7FFFFFFFu;
                for (uint p = 0u; p < tri_cnt; ++p) {
                    uint prim_id = accel[blas_tri_off + b_lf + p];
                    uint idx_base = (tri_off + prim_id) * 3u;
                    float3 v0 = verts[vert_off + tri_indices[idx_base + 0u]].pos_u.xyz;
                    float3 v1 = verts[vert_off + tri_indices[idx_base + 1u]].pos_u.xyz;
                    float3 v2 = verts[vert_off + tri_indices[idx_base + 2u]].pos_u.xyz;
                    float t_hit, u_hit, v_hit;
                    if (sw_intersect_tri(o_l, d_l, v0, v1, v2, t_min, best_t, t_hit, u_hit, v_hit)) {
                        if (!test_alpha || tri_passes_alpha_mask(inst_id, prim_id, float2(u_hit, v_hit),
                                                                 verts, tri_indices, tri_mats, instances, mats, descs, pixels)) {
                            best_t = t_hit;
                            best.t = t_hit;
                            best.u = u_hit;
                            best.v = v_hit;
                            best.inst_id = inst_id;
                            best.prim_id = prim_id;
                            found = true;
                        }
                    }
                }
            }
        }
    }
    return found;
}

bool hw_occluded(StructuredBuffer<uint> accel, bool has_alpha_mask,
                 StructuredBuffer<GpuVertex> verts, StructuredBuffer<uint> tri_indices,
                 StructuredBuffer<uint> tri_mats, StructuredBuffer<GpuInstance> instances,
                 StructuredBuffer<GpuMaterial> mats,
                 StructuredBuffer<GpuTexDesc> descs, StructuredBuffer<uint> pixels,
                 float3 origin, float3 direction, float t_min, float t_max,
                 uint ray_mask = MASK_ALL_SHADOW) {
    uint tlas_node_off = accel[0];
    uint tlas_node_cnt = accel[1];
    uint inst_data_off = accel[2];
    uint blas_node_off = accel[4];
    uint blas_tri_off = accel[5];
    if (tlas_node_cnt == 0u || ray_mask == 0u) return false;

    float3 inv_d_w = sw_safe_inv_dir(direction);
    float root_t = 0.0f;
    if (!sw_aabb_hit(accel, tlas_node_off, origin, inv_d_w, t_min, t_max, root_t)) {
        return false;
    }

    uint tlas_stack_n[32];
    uint tlas_sp = 1u;
    tlas_stack_n[0] = 0u;

    uint blas_stack_n[48];

    while (tlas_sp > 0u) {
        tlas_sp -= 1u;
        uint node_idx = tlas_stack_n[tlas_sp];
        uint node_w = tlas_node_off + node_idx * 8u;
        uint left_or_first = accel[node_w + 3u];
        uint right_or_count = accel[node_w + 7u];

        if ((right_or_count & 0x80000000u) == 0u) {
            float tl = 0.0f, tr = 0.0f;
            bool hl = sw_aabb_hit(accel, tlas_node_off + left_or_first * 8u, origin, inv_d_w, t_min, t_max, tl);
            bool hr = sw_aabb_hit(accel, tlas_node_off + right_or_count * 8u, origin, inv_d_w, t_min, t_max, tr);
            if (hl && hr) {
                uint fc = (tl <= tr) ? left_or_first : right_or_count;
                uint sc = (tl <= tr) ? right_or_count : left_or_first;
                if (tlas_sp + 2u <= 32u) {
                    tlas_stack_n[tlas_sp] = sc;
                    tlas_sp += 1u;
                    tlas_stack_n[tlas_sp] = fc;
                    tlas_sp += 1u;
                }
            } else if (hl) {
                if (tlas_sp < 32u) {
                    tlas_stack_n[tlas_sp] = left_or_first;
                    tlas_sp += 1u;
                }
            } else if (hr) {
                if (tlas_sp < 32u) {
                    tlas_stack_n[tlas_sp] = right_or_count;
                    tlas_sp += 1u;
                }
            }
            continue;
        }

        uint inst_cnt = right_or_count & 0x7FFFFFFFu;
        for (uint k = 0u; k < inst_cnt; ++k) {
            uint iw = inst_data_off + (left_or_first + k) * 16u;
            uint inst_mask = accel[iw + 13u];
            if ((inst_mask & ray_mask) == 0u) continue;

            uint blas_root = accel[iw + 12u];
            uint inst_id = accel[iw + 14u];
            uint inst_flags = accel[iw + 15u];

            float4 r0 = float4(asfloat(accel[iw + 0u]), asfloat(accel[iw + 1u]), asfloat(accel[iw + 2u]), asfloat(accel[iw + 3u]));
            float4 r1 = float4(asfloat(accel[iw + 4u]), asfloat(accel[iw + 5u]), asfloat(accel[iw + 6u]), asfloat(accel[iw + 7u]));
            float4 r2 = float4(asfloat(accel[iw + 8u]), asfloat(accel[iw + 9u]), asfloat(accel[iw + 10u]), asfloat(accel[iw + 11u]));
            float3 o_l = float3(dot(r0.xyz, origin) + r0.w, dot(r1.xyz, origin) + r1.w, dot(r2.xyz, origin) + r2.w);
            float3 d_l = float3(dot(r0.xyz, direction), dot(r1.xyz, direction), dot(r2.xyz, direction));
            float3 inv_d_l = sw_safe_inv_dir(d_l);

            float br_t = 0.0f;
            if (!sw_aabb_hit(accel, blas_node_off + blas_root * 8u, o_l, inv_d_l, t_min, t_max, br_t)) {
                continue;
            }

            GpuInstance ginst = instances[inst_id];
            uint vert_off = asuint(ginst.nrm_r0.w);
            uint tri_off = asuint(ginst.nrm_r1.w);
            bool test_alpha = has_alpha_mask && ((inst_flags & 1u) == 0u);

            uint blas_sp = 1u;
            blas_stack_n[0] = blas_root;

            while (blas_sp > 0u) {
                blas_sp -= 1u;
                uint bn_idx = blas_stack_n[blas_sp];
                uint bw = blas_node_off + bn_idx * 8u;
                uint b_lf = accel[bw + 3u];
                uint b_rc = accel[bw + 7u];

                if ((b_rc & 0x80000000u) == 0u) {
                    float tl = 0.0f, tr = 0.0f;
                    bool hl = sw_aabb_hit(accel, blas_node_off + b_lf * 8u, o_l, inv_d_l, t_min, t_max, tl);
                    bool hr = sw_aabb_hit(accel, blas_node_off + b_rc * 8u, o_l, inv_d_l, t_min, t_max, tr);
                    if (hl && hr) {
                        uint fc = (tl <= tr) ? b_lf : b_rc;
                        uint sc = (tl <= tr) ? b_rc : b_lf;
                        if (blas_sp + 2u <= 48u) {
                            blas_stack_n[blas_sp] = sc;
                            blas_sp += 1u;
                            blas_stack_n[blas_sp] = fc;
                            blas_sp += 1u;
                        }
                    } else if (hl) {
                        if (blas_sp < 48u) {
                            blas_stack_n[blas_sp] = b_lf;
                            blas_sp += 1u;
                        }
                    } else if (hr) {
                        if (blas_sp < 48u) {
                            blas_stack_n[blas_sp] = b_rc;
                            blas_sp += 1u;
                        }
                    }
                    continue;
                }

                uint tri_cnt = b_rc & 0x7FFFFFFFu;
                for (uint p = 0u; p < tri_cnt; ++p) {
                    uint prim_id = accel[blas_tri_off + b_lf + p];
                    uint idx_base = (tri_off + prim_id) * 3u;
                    float3 v0 = verts[vert_off + tri_indices[idx_base + 0u]].pos_u.xyz;
                    float3 v1 = verts[vert_off + tri_indices[idx_base + 1u]].pos_u.xyz;
                    float3 v2 = verts[vert_off + tri_indices[idx_base + 2u]].pos_u.xyz;
                    float t_hit, u_hit, v_hit;
                    if (sw_intersect_tri(o_l, d_l, v0, v1, v2, t_min, t_max, t_hit, u_hit, v_hit)) {
                        if (!test_alpha || tri_passes_alpha_mask(inst_id, prim_id, float2(u_hit, v_hit),
                                                                 verts, tri_indices, tri_mats, instances, mats, descs, pixels)) {
                            return true;
                        }
                    }
                }
            }
        }
    }
    return false;
}
