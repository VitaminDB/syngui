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

    let flags = select(
        RAY_FLAG_FORCE_OPAQUE,
        RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_TERMINATE_ON_FIRST_HIT,
        any_hit,
    );
    let mask = select(0xFFu, side_mask, side_mask != 0u);
    var rq: ray_query;
    rayQueryInitialize(&rq, hw_tlas, RayDesc(flags, mask, EPS, t_max, ro, rd));
    rayQueryProceed(&rq);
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

@group(1) @binding(0) var<storage, read_write> accum_radiance: array<vec4<f32>>;
@group(1) @binding(1) var<storage, read_write> aov_albedo: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read_write> aov_normal_depth: array<vec4<f32>>;
@group(1) @binding(3) var<storage, read_write> aov_motion_var: array<vec4<f32>>;
@group(1) @binding(4) var<storage, read> prev_accum_radiance: array<vec4<f32>>;
@group(1) @binding(5) var<storage, read> prev_aov_normal_depth: array<vec4<f32>>;
@group(1) @binding(6) var<storage, read> prev_aov_motion_var: array<vec4<f32>>;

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
        let le0 = length(tri.v1.xyz - tri.v2.xyz);
        let le1 = length(tri.v2.xyz - tri.v0.xyz);
        let le2 = length(tri.v0.xyz - tri.v1.xyz);
        let area2 = length(cross(tri.v1.xyz - tri.v0.xyz, tri.v2.xyz - tri.v0.xyz));
        let h0 = area2 / max(le0, 1e-7);
        let h1 = area2 / max(le1, 1e-7);
        let h2 = area2 / max(le2, 1e-7);
        hit.edge_dist = min(w * h0, min(hit.u * h1, hit.v * h2)) * avg_scale;
        hit.has_vcol = tri.uv2_mat.w > 0.5;
        if hit.has_vcol {
            let vc0 = unpack_rgba8_f32(tri.n0.w);
            let vc1 = unpack_rgba8_f32(tri.n1.w);
            let vc2 = unpack_rgba8_f32(tri.n2.w);
            hit.vertex_color = vc0 * w + vc1 * hit.u + vc2 * hit.v;
        }
    }
    return hit;
}
"#;

pub const WGSL_TRACE_DISPATCH_SW: &str = r#"
fn trace_scene(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    let h = trace_scene_sw(ro, rd, t_max, shutter_t, any_hit, side_mask);
    if any_hit {
        return h;
    }
    return finalize_hit(h, ro, rd);
}
"#;

pub const WGSL_TRACE_DISPATCH_HW: &str = r#"
fn trace_scene(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, shutter_t: f32, any_hit: bool, side_mask: u32) -> HitInfo {
    let h = trace_scene_raw(ro, rd, t_max, shutter_t, any_hit, side_mask);
    if any_hit {
        return h;
    }
    return finalize_hit(h, ro, rd);
}
"#;
