pub const WGSL_HW_RT_PREAMBLE: &str = "enable wgpu_ray_query;\n";

pub const WGSL_HW_RT_BINDING: &str = "@group(0) @binding(11) var hw_tlas: acceleration_structure;\n";

pub const WGSL_HW_RT_TRACE: &str = r#"
fn trace_scene_raw(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    var hit: HitInfo;
    hit.t = t_max;
    hit.inst_idx = 0xFFFFFFFFu;
    hit.tri_idx = 0u;
    hit.mat_id = 0u;
    hit.entity_id = 0u;
    hit.front_face = true;
    hit.tangent = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    hit.uv_scale = 1.0;
    hit.edge_dist = 1e6;
    hit.vertex_color = vec4<f32>(1.0);
    hit.has_vcol = false;

    if u_cam.render_flags.z == 0u {
        return hit;
    }

    let flags = select(0u, RAY_FLAG_TERMINATE_ON_FIRST_HIT, any_hit);
    let mask = select(0xFFu, side_mask, side_mask != 0u);
    var rq: ray_query;
    rayQueryInitialize(&rq, hw_tlas, RayDesc(flags, mask, EPS, t_max, ro, rd));
    while rayQueryProceed(&rq) {
        let cand = rayQueryGetCandidateIntersection(&rq);
        if cand.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            let cii = cand.instance_custom_data;
            let cinst = instances[cii];
            let cmat = materials[cinst.material_id];
            let cutoff = cmat.extra_params.y;
            if cutoff <= 0.0
                || sample_cutout_alpha(
                    cmat.tex_indices.x,
                    cinst.blas_tri_offset + cand.primitive_index,
                    cand.barycentrics.x,
                    cand.barycentrics.y,
                ) >= cutoff
            {
                rayQueryConfirmIntersection(&rq);
                if any_hit {
                    rayQueryTerminate(&rq);
                }
            }
        }
    }
    let isect = rayQueryGetCommittedIntersection(&rq);
    if isect.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
        let ii = isect.instance_custom_data;
        let inst = instances[ii];
        hit.t = isect.t;
        hit.u = isect.barycentrics.x;
        hit.v = isect.barycentrics.y;
        hit.inst_idx = ii;
        hit.tri_idx = inst.blas_tri_offset + isect.primitive_index;
        hit.mat_id = inst.material_id;
        hit.entity_id = inst.entity_id & 0x3FFFFFFFu;
    }
    return hit;
}

fn trace_shadow_any(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, side_mask: u32) -> bool {
    if u_cam.render_flags.z == 0u {
        return false;
    }
    let mask = select(0xFFu, side_mask, side_mask != 0u);
    var rq: ray_query;
    rayQueryInitialize(
        &rq,
        hw_tlas,
        RayDesc(
            RAY_FLAG_TERMINATE_ON_FIRST_HIT,
            mask,
            EPS,
            t_max,
            ro,
            rd,
        ),
    );
    while rayQueryProceed(&rq) {
        let cand = rayQueryGetCandidateIntersection(&rq);
        if cand.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            let cii = cand.instance_custom_data;
            let cinst = instances[cii];
            let cmat = materials[cinst.material_id];
            let cutoff = cmat.extra_params.y;
            if cutoff <= 0.0
                || sample_cutout_alpha(
                    cmat.tex_indices.x,
                    cinst.blas_tri_offset + cand.primitive_index,
                    cand.barycentrics.x,
                    cand.barycentrics.y,
                ) >= cutoff
            {
                rayQueryConfirmIntersection(&rq);
                rayQueryTerminate(&rq);
            }
        }
    }
    return rayQueryGetCommittedIntersection(&rq).kind != RAY_QUERY_INTERSECTION_NONE;
}
"#;

pub const WGSL_TYPES_AND_BVH: &str = r#"
const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;
const INV_PI: f32 = 0.31830988618;
const EPS: f32 = 1e-4;

struct CameraUniform {
    cam_pos: vec4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    prev_cam_pos: vec4<f32>,
    prev_cam_right: vec4<f32>,
    prev_cam_up: vec4<f32>,
    prev_cam_forward: vec4<f32>,
    lens_params: vec4<f32>,
    shutter_params: vec4<f32>,
    sky_sun_dir: vec4<f32>,
    sky_params: vec4<f32>,
    sky_ground: vec4<f32>,
    ambient_color: vec4<f32>,
    render_dims: vec4<u32>,
    render_flags: vec4<u32>,
    vol_min: vec4<f32>,
    vol_max: vec4<f32>,
    vol_dims: vec4<u32>,
    scene_extra: vec4<u32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    sun_rad: vec4<f32>,
};

struct BvhNode {
    aabb_min: vec3<f32>,
    left_or_first: u32,
    aabb_max: vec3<f32>,
    prim_count: u32,
};

struct Triangle {
    v0: vec4<f32>,
    v1: vec4<f32>,
    v2: vec4<f32>,
    n0: vec4<f32>,
    n1: vec4<f32>,
    n2: vec4<f32>,
    t0: vec4<f32>,
    t1: vec4<f32>,
    t2: vec4<f32>,
    uv0_uv1: vec4<f32>,
    uv2_mat: vec4<f32>,
};

struct Instance {
    inv_model: mat4x4<f32>,
    model: mat4x4<f32>,
    prev_model: mat4x4<f32>,
    blas_node_offset: u32,
    blas_tri_offset: u32,
    material_id: u32,
    entity_id: u32,
};

struct Material {
    base_color_metallic: vec4<f32>,
    roughness_ior_trans_abbe: vec4<f32>,
    conductor_eta_flag: vec4<f32>,
    conductor_k_aniso: vec4<f32>,
    absorption_phase: vec4<f32>,
    subsurface_radius_weight: vec4<f32>,
    clearcoat_params: vec4<f32>,
    sheen_color_weight: vec4<f32>,
    thin_film_params: vec4<f32>,
    emission_strength: vec4<f32>,
    tex_indices: vec4<i32>,
    tex_indices2: vec4<i32>,
    extra_params: vec4<f32>,
};

struct Light {
    pos_type: vec4<f32>,
    dir_radius: vec4<f32>,
    color_intensity: vec4<f32>,
    area_params: vec4<f32>,
};

struct TextureMeta {
    width: u32,
    height: u32,
    offset: u32,
    flags: u32,
};

struct Decal {
    inv_model: mat4x4<f32>,
    pos_radius: vec4<f32>,
    normal_opacity: vec4<f32>,
    color_kind: vec4<f32>,
    pbr_params: vec4<f32>,
};

struct HitInfo {
    t: f32,
    u: f32,
    v: f32,
    inst_idx: u32,
    tri_idx: u32,
    mat_id: u32,
    entity_id: u32,
    front_face: bool,
    pos: vec3<f32>,
    normal: vec3<f32>,
    geo_normal: vec3<f32>,
    tangent: vec4<f32>,
    uv: vec2<f32>,
    uv_scale: f32,
    prev_pos: vec3<f32>,
    edge_dist: f32,
    vertex_color: vec4<f32>,
    has_vcol: bool,
};

@group(0) @binding(0) var<uniform> u_cam: CameraUniform;
@group(0) @binding(1) var<storage, read> tlas_nodes: array<BvhNode>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read> blas_nodes: array<BvhNode>;
@group(0) @binding(4) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(5) var<storage, read> materials: array<Material>;
@group(0) @binding(6) var<storage, read> lights: array<Light>;
@group(0) @binding(7) var<storage, read> vol_grid: array<vec2<f32>>;
@group(0) @binding(8) var<storage, read> tex_meta: array<TextureMeta>;
@group(0) @binding(9) var<storage, read> tex_data: array<u32>;
@group(0) @binding(10) var<storage, read> decals: array<Decal>;

@group(1) @binding(0) var<storage, read_write> accum_radiance: array<vec2<u32>>;
@group(1) @binding(1) var<storage, read_write> aov_albedo: array<vec2<u32>>;
@group(1) @binding(2) var<storage, read_write> aov_normal_depth: array<vec4<f32>>;
@group(1) @binding(3) var<storage, read_write> aov_motion_var: array<vec2<u32>>;
@group(1) @binding(4) var<storage, read> prev_accum_radiance: array<vec2<u32>>;
@group(1) @binding(5) var<storage, read> prev_aov_normal_depth: array<vec4<f32>>;
@group(1) @binding(6) var<storage, read> prev_aov_motion_var: array<vec2<u32>>;
@group(1) @binding(7) var vis_tex: texture_2d<u32>;

fn pack_f16x4(v: vec4<f32>) -> vec2<u32> {
    return vec2<u32>(pack2x16float(v.xy), pack2x16float(v.zw));
}

fn unpack_f16x4(p: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(p.x), unpack2x16float(p.y));
}

fn pcg_hash(input: u32) -> u32 {
    let state = input * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rand_f32(seed: ptr<function, u32>) -> f32 {
    *seed = pcg_hash(*seed);
    return f32(*seed) * (1.0 / 4294967296.0);
}

fn make_onb(n: vec3<f32>) -> mat3x3<f32> {
    let sign = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    let t = vec3<f32>(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x);
    let bt = vec3<f32>(b, sign + n.y * n.y * a, -n.y);
    return mat3x3<f32>(t, bt, n);
}

fn intersect_aabb(ro: vec3<f32>, inv_rd: vec3<f32>, bmin: vec3<f32>, bmax: vec3<f32>, t_max: f32) -> f32 {
    let t0 = (bmin - ro) * inv_rd;
    let t1 = (bmax - ro) * inv_rd;
    let tmin = max(max(min(t0.x, t1.x), min(t0.y, t1.y)), min(t0.z, t1.z));
    let tmax = min(min(max(t0.x, t1.x), max(t0.y, t1.y)), max(t0.z, t1.z));
    if tmax >= max(tmin, 0.0) && tmin < t_max {
        return max(tmin, 0.0);
    }
    return 1e30;
}

fn safe_inv(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        1.0 / select(v.x, 1e-12, abs(v.x) < 1e-12),
        1.0 / select(v.y, 1e-12, abs(v.y) < 1e-12),
        1.0 / select(v.z, 1e-12, abs(v.z) < 1e-12),
    );
}

fn intersect_blas(
    ro_local: vec3<f32>,
    rd_local: vec3<f32>,
    node_offset: u32,
    tri_offset: u32,
    t_best: ptr<function, f32>,
    hit_tri: ptr<function, u32>,
    hit_uv: ptr<function, vec2<f32>>,
    any_hit: bool,
) -> bool {
    let inv_rd = safe_inv(rd_local);
    var stack: array<u32, 32>;
    var sp: i32 = 0;
    stack[0] = 0u;
    var found = false;

    while sp >= 0 {
        let idx = stack[sp];
        sp -= 1;
        let node = blas_nodes[node_offset + idx];
        if node.prim_count > 0u {
            let start = tri_offset + node.left_or_first;
            let end = start + node.prim_count;
            for (var ti = start; ti < end; ti += 1u) {
                let tri = triangles[ti];
                let e1 = tri.v1.xyz - tri.v0.xyz;
                let e2 = tri.v2.xyz - tri.v0.xyz;
                let p = cross(rd_local, e2);
                let det = dot(e1, p);
                if abs(det) < 1e-10 {
                    continue;
                }
                let inv_det = 1.0 / det;
                let tv = ro_local - tri.v0.xyz;
                let u = dot(tv, p) * inv_det;
                if u < 0.0 || u > 1.0 {
                    continue;
                }
                let q = cross(tv, e1);
                let v = dot(rd_local, q) * inv_det;
                if v < 0.0 || u + v > 1.0 {
                    continue;
                }
                let t = dot(e2, q) * inv_det;
                if t > EPS && t < *t_best {
                    *t_best = t;
                    *hit_tri = ti;
                    *hit_uv = vec2<f32>(u, v);
                    found = true;
                    if any_hit {
                        return true;
                    }
                }
            }
        } else {
            let l = node.left_or_first;
            let r = l + 1u;
            let dl = intersect_aabb(ro_local, inv_rd, blas_nodes[node_offset + l].aabb_min, blas_nodes[node_offset + l].aabb_max, *t_best);
            let dr = intersect_aabb(ro_local, inv_rd, blas_nodes[node_offset + r].aabb_min, blas_nodes[node_offset + r].aabb_max, *t_best);
            if dl < dr {
                if dr < *t_best && sp + 1 < 32 {
                    sp += 1;
                    stack[sp] = r;
                }
                if dl < *t_best && sp + 1 < 32 {
                    sp += 1;
                    stack[sp] = l;
                }
            } else {
                if dl < *t_best && sp + 1 < 32 {
                    sp += 1;
                    stack[sp] = l;
                }
                if dr < *t_best && sp + 1 < 32 {
                    sp += 1;
                    stack[sp] = r;
                }
            }
        }
    }
    return found;
}

fn unpack_rgba8_f32(f: f32) -> vec4<f32> {
    let u = bitcast<u32>(f);
    return vec4<f32>(
        f32(u & 255u) * (1.0 / 255.0),
        f32((u >> 8u) & 255u) * (1.0 / 255.0),
        f32((u >> 16u) & 255u) * (1.0 / 255.0),
        f32((u >> 24u) & 255u) * (1.0 / 255.0),
    );
}

fn trace_scene_sw(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    var hit: HitInfo;
    hit.t = t_max;
    hit.inst_idx = 0xFFFFFFFFu;
    hit.tri_idx = 0u;
    hit.mat_id = 0u;
    hit.entity_id = 0u;
    hit.front_face = true;
    hit.tangent = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    hit.uv_scale = 1.0;
    hit.edge_dist = 1e6;
    hit.vertex_color = vec4<f32>(1.0);
    hit.has_vcol = false;

    let tlas_count = u_cam.render_flags.z;
    if tlas_count == 0u {
        return hit;
    }

    let inv_rd = safe_inv(rd);
    var stack: array<u32, 28>;
    var sp: i32 = 0;
    stack[0] = 0u;

    while sp >= 0 {
        let idx = stack[sp];
        sp -= 1;
        let node = tlas_nodes[idx];
        if node.prim_count > 0u {
            let start = node.left_or_first;
            let end = start + node.prim_count;
            for (var ii = start; ii < end; ii += 1u) {
                let inst = instances[ii];
                let inst_side = (inst.entity_id >> 30u) & 3u;
                if side_mask != 0u && inst_side != 0u && inst_side != side_mask {
                    continue;
                }
                var ro_use = ro;
                if u_cam.shutter_params.z > 0.5 && shutter_t > 0.0 {
                    let delta = (inst.model[3].xyz - inst.prev_model[3].xyz) * (1.0 - shutter_t);
                    ro_use = ro + delta;
                }
                let ro_l = (inst.inv_model * vec4<f32>(ro_use, 1.0)).xyz;
                let rd_l = (inst.inv_model * vec4<f32>(rd, 0.0)).xyz;
                var t_best = hit.t;
                var tri_i = 0u;
                var buv = vec2<f32>(0.0);
                if intersect_blas(
                    ro_l,
                    rd_l,
                    inst.blas_node_offset,
                    inst.blas_tri_offset,
                    &t_best,
                    &tri_i,
                    &buv,
                    any_hit,
                ) {
                    hit.t = t_best;
                    hit.u = buv.x;
                    hit.v = buv.y;
                    hit.inst_idx = ii;
                    hit.tri_idx = tri_i;
                    hit.mat_id = inst.material_id;
                    hit.entity_id = inst.entity_id & 0x3FFFFFFFu;
                    if any_hit {
                        return hit;
                    }
                }
            }
        } else {
            let l = node.left_or_first;
            let r = l + 1u;
            let dl = intersect_aabb(ro, inv_rd, tlas_nodes[l].aabb_min, tlas_nodes[l].aabb_max, hit.t);
            let dr = intersect_aabb(ro, inv_rd, tlas_nodes[r].aabb_min, tlas_nodes[r].aabb_max, hit.t);
            if dl < dr {
                if dr < hit.t && sp + 1 < 28 {
                    sp += 1;
                    stack[sp] = r;
                }
                if dl < hit.t && sp + 1 < 28 {
                    sp += 1;
                    stack[sp] = l;
                }
            } else {
                if dl < hit.t && sp + 1 < 28 {
                    sp += 1;
                    stack[sp] = l;
                }
                if dr < hit.t && sp + 1 < 28 {
                    sp += 1;
                    stack[sp] = r;
                }
            }
        }
    }
    return hit;
}

fn finalize_hit(hit_in: HitInfo, ro: vec3<f32>, rd: vec3<f32>) -> HitInfo {
    var hit = hit_in;
    if hit.inst_idx != 0xFFFFFFFFu {
        let inst = instances[hit.inst_idx];
        let tri = triangles[hit.tri_idx];
        let w = 1.0 - hit.u - hit.v;
        let local_p = tri.v0.xyz * w + tri.v1.xyz * hit.u + tri.v2.xyz * hit.v;
        let local_n = normalize(tri.n0.xyz * w + tri.n1.xyz * hit.u + tri.n2.xyz * hit.v);
        let local_gn = normalize(cross(tri.v1.xyz - tri.v0.xyz, tri.v2.xyz - tri.v0.xyz));
        let local_t = tri.t0.xyz * w + tri.t1.xyz * hit.u + tri.t2.xyz * hit.v;
        let handedness = select(1.0, -1.0, (tri.t0.w * w + tri.t1.w * hit.u + tri.t2.w * hit.v) < 0.0);
        let n_mat = transpose(mat3x3<f32>(
            inst.inv_model[0].xyz,
            inst.inv_model[1].xyz,
            inst.inv_model[2].xyz,
        ));
        var wn = normalize(n_mat * local_n);
        var wgn = normalize(n_mat * local_gn);
        let m3 = mat3x3<f32>(inst.model[0].xyz, inst.model[1].xyz, inst.model[2].xyz);
        var wt = m3 * local_t;
        hit.front_face = dot(rd, wgn) < 0.0;
        var sign_w = handedness;
        if !hit.front_face {
            wn = -wn;
            wgn = -wgn;
            sign_w = -sign_w;
        }
        let ortho_t = wt - wn * dot(wn, wt);
        let t_len = length(ortho_t);
        if t_len > 1e-5 {
            wt = ortho_t / t_len;
        } else {
            let onb = make_onb(wn);
            wt = onb[0];
        }
        let sx = length(inst.model[0].xyz);
        let sy = length(inst.model[1].xyz);
        let sz = length(inst.model[2].xyz);
        let avg_scale = max((sx + sy + sz) * 0.333333, 1e-4);
        hit.pos = ro + rd * hit.t;
        hit.prev_pos = (inst.prev_model * vec4<f32>(local_p, 1.0)).xyz;
        hit.normal = wn;
        hit.geo_normal = wgn;
        hit.tangent = vec4<f32>(wt, sign_w);
        hit.uv = tri.uv0_uv1.xy * w + tri.uv0_uv1.zw * hit.u + tri.uv2_mat.xy * hit.v;
        hit.uv_scale = tri.uv2_mat.z / avg_scale;
        let smode = u_cam.scene_extra.z & 0xFFFFu;
        if smode == 2u || smode == 3u || smode == 7u {
            let le0 = length(tri.v1.xyz - tri.v2.xyz);
            let le1 = length(tri.v2.xyz - tri.v0.xyz);
            let le2 = length(tri.v0.xyz - tri.v1.xyz);
            let area2 = length(cross(tri.v1.xyz - tri.v0.xyz, tri.v2.xyz - tri.v0.xyz));
            let h0 = area2 / max(le0, 1e-7);
            let h1 = area2 / max(le1, 1e-7);
            let h2 = area2 / max(le2, 1e-7);
            var d0 = w * h0;
            var d1 = hit.u * h1;
            var d2 = hit.v * h2;
            if (u_cam.scene_extra.z & 0x10000u) != 0u {
                let emask = bitcast<u32>(tri.v0.w);
                if (emask & 1u) != 0u {
                    d0 = 1e6;
                }
                if (emask & 2u) != 0u {
                    d1 = 1e6;
                }
                if (emask & 4u) != 0u {
                    d2 = 1e6;
                }
            }
            hit.edge_dist = min(d0, min(d1, d2)) * avg_scale;
            if smode == 7u {
                hit.has_vcol = tri.uv2_mat.w > 0.5;
                if hit.has_vcol {
                    let vc0 = unpack_rgba8_f32(tri.n0.w);
                    let vc1 = unpack_rgba8_f32(tri.n1.w);
                    let vc2 = unpack_rgba8_f32(tri.n2.w);
                    hit.vertex_color = vc0 * w + vc1 * hit.u + vc2 * hit.v;
                }
            }
        }
    }
    return hit;
}

fn finalize_hit_secondary(hit_in: HitInfo, ro: vec3<f32>, rd: vec3<f32>) -> HitInfo {
    var hit = hit_in;
    if hit.inst_idx != 0xFFFFFFFFu {
        let inst = instances[hit.inst_idx];
        let tri = triangles[hit.tri_idx];
        let w = 1.0 - hit.u - hit.v;
        let local_n = normalize(tri.n0.xyz * w + tri.n1.xyz * hit.u + tri.n2.xyz * hit.v);
        let local_gn = normalize(cross(tri.v1.xyz - tri.v0.xyz, tri.v2.xyz - tri.v0.xyz));
        let n_mat = transpose(mat3x3<f32>(
            inst.inv_model[0].xyz,
            inst.inv_model[1].xyz,
            inst.inv_model[2].xyz,
        ));
        var wn = normalize(n_mat * local_n);
        var wgn = normalize(n_mat * local_gn);
        hit.front_face = dot(rd, wgn) < 0.0;
        if !hit.front_face {
            wn = -wn;
            wgn = -wgn;
        }
        hit.pos = ro + rd * hit.t;
        hit.normal = wn;
        hit.geo_normal = wgn;
        hit.uv = tri.uv0_uv1.xy * w + tri.uv0_uv1.zw * hit.u + tri.uv2_mat.xy * hit.v;
    }
    return hit;
}
"#;

pub const WGSL_TRACE_DISPATCH_SW: &str = r#"
fn trace_shadow_any(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, side_mask: u32) -> bool {
    return trace_scene_sw(ro, rd, t_max, 1.0, true, side_mask).inst_idx != 0xFFFFFFFFu;
}

fn trace_scene_secondary(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, side_mask: u32) -> HitInfo {
    let h = trace_scene_sw(ro, rd, t_max, 1.0, false, side_mask);
    return finalize_hit_secondary(h, ro, rd);
}

fn trace_scene(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    let h = trace_scene_sw(ro, rd, t_max, shutter_t, any_hit, side_mask);
    if any_hit {
        return h;
    }
    return finalize_hit(h, ro, rd);
}
"#;

pub const WGSL_TRACE_DISPATCH_HW: &str = r#"
fn trace_scene_secondary(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, side_mask: u32) -> HitInfo {
    let h = trace_scene_raw(ro, rd, t_max, 1.0, false, side_mask);
    return finalize_hit_secondary(h, ro, rd);
}

fn trace_scene(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    let h = trace_scene_raw(ro, rd, t_max, shutter_t, any_hit, side_mask);
    if any_hit {
        return h;
    }
    return finalize_hit(h, ro, rd);
}
"#;

pub const WGSL_SW_TMU_SAMPLERS: &str = r#"
fn resolve_vis_hit(gid: vec2<u32>, ro: vec3<f32>, rd: vec3<f32>) -> HitInfo {
    var hit: HitInfo;
    hit.t = 1e6;
    hit.inst_idx = 0xFFFFFFFFu;
    hit.tri_idx = 0u;
    hit.mat_id = 0u;
    hit.entity_id = 0u;
    hit.front_face = true;
    hit.tangent = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    hit.uv_scale = 1.0;
    hit.edge_dist = 1e6;
    hit.vertex_color = vec4<f32>(1.0);
    hit.has_vcol = false;
    let v = textureLoad(vis_tex, vec2<i32>(gid), 0);
    if v.x == 0xFFFFFFFFu {
        return hit;
    }
    let inst = instances[v.x];
    let tri = triangles[v.y];
    let bu = bitcast<f32>(v.z);
    let bv = bitcast<f32>(v.w);
    let bw = max(1.0 - bu - bv, 0.0);
    let local_p = tri.v0.xyz * bw + tri.v1.xyz * bu + tri.v2.xyz * bv;
    let world_p = (inst.model * vec4<f32>(local_p, 1.0)).xyz;
    hit.t = max(dot(world_p - ro, rd), EPS);
    hit.u = bu;
    hit.v = bv;
    hit.inst_idx = v.x;
    hit.tri_idx = v.y;
    hit.mat_id = inst.material_id;
    hit.entity_id = inst.entity_id & 0x3FFFFFFFu;
    return finalize_hit(hit, ro, rd);
}

fn srgb_to_lin_ch(c: f32) -> f32 {
    return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878);
}

fn srgb_to_lin_rgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(srgb_to_lin_ch(c.x), srgb_to_lin_ch(c.y), srgb_to_lin_ch(c.z));
}

fn unpack_srgb_rgb(p: u32) -> vec3<f32> {
    let r = f32(p & 255u) * (1.0 / 255.0);
    let g = f32((p >> 8u) & 255u) * (1.0 / 255.0);
    let b = f32((p >> 16u) & 255u) * (1.0 / 255.0);
    return vec3<f32>(srgb_to_lin_ch(r), srgb_to_lin_ch(g), srgb_to_lin_ch(b));
}

fn unpack_linear_rgb(p: u32) -> vec3<f32> {
    let r = f32(p & 255u) * (1.0 / 255.0);
    let g = f32((p >> 8u) & 255u) * (1.0 / 255.0);
    let b = f32((p >> 16u) & 255u) * (1.0 / 255.0);
    return vec3<f32>(r, g, b);
}

fn sample_tex_level_sw(tinfo: TextureMeta, uv: vec2<f32>, level: u32, is_srgb: bool) -> vec3<f32> {
    let repeat = (tinfo.flags & 1u) != 0u;
    var w = tinfo.width;
    var h = tinfo.height;
    var off = tinfo.offset;
    for (var l = 0u; l < level; l += 1u) {
        off += w * h;
        w = max(w >> 1u, 1u);
        h = max(h >> 1u, 1u);
    }
    var x0: u32;
    var y0: u32;
    var x1: u32;
    var y1: u32;
    var fx: f32;
    var fy: f32;
    if repeat {
        let u = fract(uv.x) * f32(w);
        let v = fract(uv.y) * f32(h);
        x0 = u32(floor(u)) % w;
        y0 = u32(floor(v)) % h;
        x1 = (x0 + 1u) % w;
        y1 = (y0 + 1u) % h;
        fx = u - floor(u);
        fy = v - floor(v);
    } else {
        let u = clamp(uv.x, 0.0, 1.0) * f32(max(w, 1u) - 1u);
        let v = clamp(uv.y, 0.0, 1.0) * f32(max(h, 1u) - 1u);
        x0 = min(u32(floor(u)), w - 1u);
        y0 = min(u32(floor(v)), h - 1u);
        x1 = min(x0 + 1u, w - 1u);
        y1 = min(y0 + 1u, h - 1u);
        fx = u - f32(x0);
        fy = v - f32(y0);
    }
    let p00 = tex_data[off + y0 * w + x0];
    let p10 = tex_data[off + y0 * w + x1];
    let p01 = tex_data[off + y1 * w + x0];
    let p11 = tex_data[off + y1 * w + x1];
    if is_srgb {
        let c00 = unpack_srgb_rgb(p00);
        let c10 = unpack_srgb_rgb(p10);
        let c01 = unpack_srgb_rgb(p01);
        let c11 = unpack_srgb_rgb(p11);
        return mix(mix(c00, c10, fx), mix(c01, c11, fx), fy);
    }
    let c00 = unpack_linear_rgb(p00);
    let c10 = unpack_linear_rgb(p10);
    let c01 = unpack_linear_rgb(p01);
    let c11 = unpack_linear_rgb(p11);
    return mix(mix(c00, c10, fx), mix(c01, c11, fx), fy);
}

fn sample_cutout_alpha(tex_idx: i32, tri_idx: u32, bu: f32, bv: f32) -> f32 {
    if tex_idx < 0 {
        return 1.0;
    }
    let tinfo = tex_meta[u32(tex_idx)];
    if tinfo.width == 0u || tinfo.height == 0u {
        return 1.0;
    }
    let tri = triangles[tri_idx];
    let bw = max(1.0 - bu - bv, 0.0);
    let uv = tri.uv0_uv1.xy * bw + tri.uv0_uv1.zw * bu + tri.uv2_mat.xy * bv;
    let repeat = (tinfo.flags & 1u) != 0u;
    let w = tinfo.width;
    let h = tinfo.height;
    var x0: u32;
    var y0: u32;
    if repeat {
        x0 = u32(floor(fract(uv.x) * f32(w))) % w;
        y0 = u32(floor(fract(uv.y) * f32(h))) % h;
    } else {
        x0 = min(u32(floor(clamp(uv.x, 0.0, 1.0) * f32(max(w, 1u) - 1u))), w - 1u);
        y0 = min(u32(floor(clamp(uv.y, 0.0, 1.0) * f32(max(h, 1u) - 1u))), h - 1u);
    }
    let p = tex_data[tinfo.offset + y0 * w + x0];
    return f32((p >> 24u) & 255u) * (1.0 / 255.0);
}

fn sample_tex_trilinear(tex_idx: i32, uv: vec2<f32>, lod_in: f32, is_srgb: bool) -> vec3<f32> {
    if tex_idx < 0 {
        return vec3<f32>(1.0);
    }
    let tinfo = tex_meta[u32(tex_idx)];
    if tinfo.width == 0u || tinfo.height == 0u {
        return vec3<f32>(1.0);
    }
    let mip_count = max((tinfo.flags >> 8u) & 0xFFu, 1u);
    let lod = clamp(lod_in, 0.0, f32(mip_count - 1u));
    let l0 = u32(floor(lod));
    let l1 = min(l0 + 1u, mip_count - 1u);
    let frac = lod - f32(l0);
    let c0 = sample_tex_level_sw(tinfo, uv, l0, is_srgb);
    if l0 == l1 || frac < 0.01 {
        return c0;
    }
    return mix(c0, sample_tex_level_sw(tinfo, uv, l1, is_srgb), frac);
}

fn sample_tex_aniso(
    tex_idx: i32,
    uv: vec2<f32>,
    hit: HitInfo,
    rd: vec3<f32>,
    cone_rad: f32,
    is_srgb: bool,
) -> vec3<f32> {
    if tex_idx < 0 {
        return vec3<f32>(1.0);
    }
    let tinfo = tex_meta[u32(tex_idx)];
    if tinfo.width == 0u || tinfo.height == 0u {
        return vec3<f32>(1.0);
    }
    let dim = f32(max(tinfo.width, tinfo.height));
    let ndotv = max(abs(dot(hit.geo_normal, -rd)), 0.10);
    let minor_w = hit.t * cone_rad * max(hit.uv_scale, 1e-4);
    let major_w = minor_w / ndotv;
    let base_lod = max(log2(max(minor_w * dim, 1.0)), 0.0);
    if major_w / max(minor_w, 1e-6) < 1.55 {
        return sample_tex_trilinear(tex_idx, uv, base_lod, is_srgb);
    }
    let t = hit.tangent.xyz;
    let b = cross(hit.normal, t) * hit.tangent.w;
    let view_proj = rd - hit.geo_normal * dot(rd, hit.geo_normal);
    let vp_len = length(view_proj);
    let aniso_uv = select(
        vec2<f32>(1.0, 0.0),
        vec2<f32>(dot(view_proj, t), dot(view_proj, b)) / max(vp_len, 1e-5),
        vp_len > 1e-5,
    );
    let step_uv = aniso_uv * (major_w * 0.32);
    let c0 = sample_tex_trilinear(tex_idx, uv - step_uv, base_lod, is_srgb);
    let c1 = sample_tex_trilinear(tex_idx, uv + step_uv, base_lod, is_srgb);
    return (c0 + c1) * 0.5;
}
"#;

pub const WGSL_HW_TMU_SAMPLERS: &str = r#"
@group(2) @binding(0) var tmu_textures: binding_array<texture_2d<f32>, 256>;
@group(2) @binding(1) var tmu_sampler_repeat: sampler;
@group(2) @binding(2) var tmu_sampler_clamp: sampler;

fn resolve_vis_hit(gid: vec2<u32>, ro: vec3<f32>, rd: vec3<f32>) -> HitInfo {
    var hit: HitInfo;
    hit.t = 1e6;
    hit.inst_idx = 0xFFFFFFFFu;
    hit.tri_idx = 0u;
    hit.mat_id = 0u;
    hit.entity_id = 0u;
    hit.front_face = true;
    hit.tangent = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    hit.uv_scale = 1.0;
    hit.edge_dist = 1e6;
    hit.vertex_color = vec4<f32>(1.0);
    hit.has_vcol = false;
    let v = textureLoad(vis_tex, vec2<i32>(gid), 0);
    if v.x == 0xFFFFFFFFu {
        return hit;
    }
    let inst = instances[v.x];
    let tri = triangles[v.y];
    let bu = bitcast<f32>(v.z);
    let bv = bitcast<f32>(v.w);
    let bw = max(1.0 - bu - bv, 0.0);
    let local_p = tri.v0.xyz * bw + tri.v1.xyz * bu + tri.v2.xyz * bv;
    let world_p = (inst.model * vec4<f32>(local_p, 1.0)).xyz;
    hit.t = max(dot(world_p - ro, rd), EPS);
    hit.u = bu;
    hit.v = bv;
    hit.inst_idx = v.x;
    hit.tri_idx = v.y;
    hit.mat_id = inst.material_id;
    hit.entity_id = inst.entity_id & 0x3FFFFFFFu;
    return finalize_hit(hit, ro, rd);
}

fn srgb_to_lin_ch(c: f32) -> f32 {
    return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878);
}

fn sample_cutout_alpha(tex_idx: i32, tri_idx: u32, bu: f32, bv: f32) -> f32 {
    if tex_idx < 0 {
        return 1.0;
    }
    let idx = u32(tex_idx);
    if idx >= 256u {
        return 1.0;
    }
    let tinfo = tex_meta[idx];
    if tinfo.width == 0u || tinfo.height == 0u {
        return 1.0;
    }
    let tri = triangles[tri_idx];
    let bw = max(1.0 - bu - bv, 0.0);
    let uv = tri.uv0_uv1.xy * bw + tri.uv0_uv1.zw * bu + tri.uv2_mat.xy * bv;
    let repeat = (tinfo.flags & 1u) != 0u;
    if repeat {
        return textureSampleLevel(tmu_textures[idx], tmu_sampler_repeat, uv, 0.0).w;
    }
    return textureSampleLevel(tmu_textures[idx], tmu_sampler_clamp, uv, 0.0).w;
}

fn srgb_to_lin_rgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(srgb_to_lin_ch(c.x), srgb_to_lin_ch(c.y), srgb_to_lin_ch(c.z));
}

fn sample_tex_trilinear(tex_idx: i32, uv: vec2<f32>, lod_in: f32, is_srgb: bool) -> vec3<f32> {
    if tex_idx < 0 {
        return vec3<f32>(1.0);
    }
    let idx = u32(tex_idx);
    let tinfo = tex_meta[idx];
    if tinfo.width == 0u || tinfo.height == 0u {
        return vec3<f32>(1.0);
    }
    let mip_count = max((tinfo.flags >> 8u) & 0xFFu, 1u);
    let lod = clamp(lod_in, 0.0, f32(mip_count - 1u));
    let repeat = (tinfo.flags & 1u) != 0u;
    var rgb: vec3<f32>;
    if idx < 256u {
        if repeat {
            rgb = textureSampleLevel(tmu_textures[idx], tmu_sampler_repeat, uv, lod).xyz;
        } else {
            rgb = textureSampleLevel(tmu_textures[idx], tmu_sampler_clamp, uv, lod).xyz;
        }
    } else {
        rgb = vec3<f32>(1.0);
    }
    return select(rgb, srgb_to_lin_rgb(rgb), is_srgb);
}

fn sample_tex_aniso(
    tex_idx: i32,
    uv: vec2<f32>,
    hit: HitInfo,
    rd: vec3<f32>,
    cone_rad: f32,
    is_srgb: bool,
) -> vec3<f32> {
    if tex_idx < 0 {
        return vec3<f32>(1.0);
    }
    let idx = u32(tex_idx);
    let tinfo = tex_meta[idx];
    if tinfo.width == 0u || tinfo.height == 0u {
        return vec3<f32>(1.0);
    }
    let ndotv = max(abs(dot(hit.geo_normal, -rd)), 0.16);
    let minor_w = max(hit.t * cone_rad * max(hit.uv_scale, 1e-4) * 0.72, 1e-5);
    let major_w = min(minor_w / ndotv, minor_w * 4.0);
    let t = hit.tangent.xyz;
    let b = cross(hit.normal, t) * hit.tangent.w;
    let view_proj = rd - hit.geo_normal * dot(rd, hit.geo_normal);
    let vp_len = length(view_proj);
    let aniso_uv = select(
        vec2<f32>(1.0, 0.0),
        vec2<f32>(dot(view_proj, t), dot(view_proj, b)) / max(vp_len, 1e-5),
        vp_len > 1e-5,
    );
    let ddx = aniso_uv * major_w;
    let ddy = vec2<f32>(-aniso_uv.y, aniso_uv.x) * minor_w;
    let repeat = (tinfo.flags & 1u) != 0u;
    var rgb: vec3<f32>;
    if idx < 256u {
        if repeat {
            rgb = textureSampleGrad(tmu_textures[idx], tmu_sampler_repeat, uv, ddx, ddy).xyz;
        } else {
            rgb = textureSampleGrad(tmu_textures[idx], tmu_sampler_clamp, uv, ddx, ddy).xyz;
        }
    } else {
        rgb = vec3<f32>(1.0);
    }
    return select(rgb, srgb_to_lin_rgb(rgb), is_srgb);
}
"#;
