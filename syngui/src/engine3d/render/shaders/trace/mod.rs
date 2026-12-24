pub const WGSL_PATHTRACE_MAIN: &str = r#"
fn compute_ray_lod(hit: HitInfo, rd: vec3<f32>, tex_idx: i32, cone_rad: f32) -> f32 {
    if tex_idx < 0 {
        return 0.0;
    }
    let tinfo = tex_meta[u32(tex_idx)];
    let dim = f32(max(tinfo.width, tinfo.height));
    let ndotv = max(abs(dot(hit.geo_normal, -rd)), 0.12);
    let footprint_world = hit.t * cone_rad / sqrt(ndotv);
    let texel_footprint = footprint_world * max(hit.uv_scale, 1e-4) * dim;
    return max(log2(max(texel_footprint, 1.0)), 0.0);
}

fn world_hash3(p: vec3<i32>) -> f32 {
    let h = pcg_hash(bitcast<u32>(p.x * 374761393 + p.y * 668265263 + p.z * 2147483647));
    return f32(h & 1023u) * (1.0 / 1023.0);
}

fn world_noise3(p: vec3<f32>) -> f32 {
    let fi = floor(p);
    let ip = vec3<i32>(fi);
    let f = p - fi;
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let n000 = world_hash3(ip);
    let n100 = world_hash3(ip + vec3<i32>(1, 0, 0));
    let n010 = world_hash3(ip + vec3<i32>(0, 1, 0));
    let n110 = world_hash3(ip + vec3<i32>(1, 1, 0));
    let n001 = world_hash3(ip + vec3<i32>(0, 0, 1));
    let n101 = world_hash3(ip + vec3<i32>(1, 0, 1));
    let n011 = world_hash3(ip + vec3<i32>(0, 1, 1));
    let n111 = world_hash3(ip + vec3<i32>(1, 1, 1));
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

fn apply_world_macro_detail(hit: HitInfo, mat_in: Material) -> Material {
    var m = mat_in;
    if m.tex_indices.x < 0 {
        return m;
    }
    let tinfo = tex_meta[u32(m.tex_indices.x)];
    if (tinfo.flags & 1u) == 0u {
        return m;
    }
    let n_lo = world_noise3(hit.pos * 0.16);
    let n_hi = 0.5 + 0.35 * sin(hit.pos.x * 1.85 + hit.pos.z * 1.37) * cos(hit.pos.y * 2.11 - hit.pos.z * 1.63);
    let macro_v = n_lo * 0.70 + n_hi * 0.30;
    let tint = mix(vec3<f32>(0.90, 0.89, 0.87), vec3<f32>(1.10, 1.07, 1.03), macro_v);
    let is_wall = abs(hit.geo_normal.y) < 0.45;
    let base_grime = select(1.0, mix(0.76, 1.0, smoothstep(0.0, 0.85, hit.pos.y)), is_wall);
    m.base_color_metallic = vec4<f32>(
        m.base_color_metallic.xyz * tint * base_grime,
        m.base_color_metallic.w,
    );
    var r = m.roughness_ior_trans_abbe.x;
    let is_floor = hit.geo_normal.y > 0.75;
    if is_floor && r < 0.48 {
        let puddle = smoothstep(0.56, 0.74, n_lo);
        r = mix(r, 0.045, puddle * 0.85);
        m.base_color_metallic = vec4<f32>(
            m.base_color_metallic.xyz * mix(1.0, 0.62, puddle),
            m.base_color_metallic.w,
        );
    } else {
        r = clamp(r + (macro_v - 0.5) * 0.22, 0.05, 0.98);
    }
    m.roughness_ior_trans_abbe = vec4<f32>(
        r,
        m.roughness_ior_trans_abbe.y,
        m.roughness_ior_trans_abbe.z,
        m.roughness_ior_trans_abbe.w,
    );
    return m;
}

fn parallax_uv(hit: HitInfo, mat: Material, wo: vec3<f32>, lod: f32) -> vec2<f32> {
    let h_tex = mat.tex_indices2.y;
    let h_scale = mat.extra_params.x;
    if h_tex < 0 || h_scale <= 1e-5 || hit.t > 35.0 {
        return hit.uv;
    }
    let tinfo = tex_meta[u32(h_tex)];
    if (tinfo.flags & 1u) == 0u {
        return hit.uv;
    }
    let t = hit.tangent.xyz;
    let b = cross(hit.normal, t) * hit.tangent.w;
    let ndotv = clamp(dot(wo, hit.normal), 0.0, 1.0);
    let v_ts = vec3<f32>(dot(wo, t), dot(wo, b), ndotv + 0.42);
    let h_val = sample_tex_trilinear(h_tex, hit.uv, lod, false).x - 0.5;
    let fade = clamp(1.0 - hit.t / 35.0, 0.0, 1.0) * smoothstep(0.05, 0.35, ndotv);
    let delta = (v_ts.xy / v_ts.z) * (h_val * h_scale * fade);
    return hit.uv - delta;
}

fn resolve_material(
    mat_in: Material,
    hit: HitInfo,
    rd: vec3<f32>,
    cone_rad: f32,
    is_primary: bool,
    out_uv: ptr<function, vec2<f32>>,
    out_ao: ptr<function, f32>,
) -> Material {
    var m = mat_in;
    let base_lod = select(5.0, compute_ray_lod(hit, rd, m.tex_indices.x, cone_rad), is_primary);
    let uv = select(hit.uv, parallax_uv(hit, m, -rd, base_lod), is_primary);
    *out_uv = uv;
    *out_ao = 1.0;

    if m.tex_indices.x >= 0 {
        let c = select(
            sample_tex_trilinear(m.tex_indices.x, uv, 5.0, true),
            sample_tex_aniso(m.tex_indices.x, uv, hit, rd, cone_rad, true),
            is_primary,
        );
        m.base_color_metallic = vec4<f32>(m.base_color_metallic.xyz * c, m.base_color_metallic.w);
    }
    if is_primary && m.tex_indices.z >= 0 {
        let rm = sample_tex_trilinear(m.tex_indices.z, uv, base_lod, false);
        *out_ao = min(*out_ao, clamp(rm.x, 0.08, 1.0));
        m.roughness_ior_trans_abbe = vec4<f32>(
            clamp(rm.y, 0.02, 1.0),
            m.roughness_ior_trans_abbe.y,
            m.roughness_ior_trans_abbe.z,
            m.roughness_ior_trans_abbe.w,
        );
        m.base_color_metallic = vec4<f32>(m.base_color_metallic.xyz, clamp(rm.z, 0.0, 1.0));
    }
    if is_primary && m.tex_indices2.x >= 0 {
        *out_ao = clamp(sample_tex_trilinear(m.tex_indices2.x, uv, base_lod, false).x, 0.08, 1.0);
    }
    if m.tex_indices.w >= 0 && m.emission_strength.w > 1e-4 {
        let e = select(
            sample_tex_trilinear(m.tex_indices.w, uv, base_lod + 1.0, true),
            sample_tex_aniso(m.tex_indices.w, uv, hit, rd, cone_rad, true),
            is_primary,
        );
        m.emission_strength = vec4<f32>(m.emission_strength.xyz * e, m.emission_strength.w);
    }
    if is_primary {
        m = apply_world_macro_detail(hit, m);
    }
    return m;
}

fn apply_surface_normal(hit: HitInfo, mat: Material, uv: vec2<f32>, rd: vec3<f32>, cone_rad: f32) -> vec3<f32> {
    var n = hit.normal;
    let t = hit.tangent.xyz;
    let b = normalize(cross(n, t)) * hit.tangent.w;
    if mat.tex_indices.y >= 0 {
        let nm_raw = sample_tex_aniso(mat.tex_indices.y, uv, hit, rd, cone_rad, false) * 2.0 - vec3<f32>(1.0);
        let is_bc5 = (tex_meta[u32(mat.tex_indices.y)].flags & 4u) != 0u;
        let nx = nm_raw.x;
        let ny = nm_raw.y;
        let nz = select(max(nm_raw.z, 0.15), sqrt(max(1.0 - nx * nx - ny * ny, 0.02)), is_bc5);
        let nm = vec3<f32>(nx, ny, nz);
        n = normalize(t * nm.x + b * nm.y + n * nm.z);
    } else if mat.tex_indices2.y >= 0 && mat.extra_params.x > 1e-5 && hit.t < 45.0 {
        let h_tex = mat.tex_indices2.y;
        let lod = compute_ray_lod(hit, rd, h_tex, cone_rad);
        let tinfo = tex_meta[u32(h_tex)];
        let eps = 1.0 / max(f32(max(tinfo.width, tinfo.height)), 64.0);
        let h_l = sample_tex_trilinear(h_tex, uv - vec2<f32>(eps, 0.0), lod, false).x;
        let h_r = sample_tex_trilinear(h_tex, uv + vec2<f32>(eps, 0.0), lod, false).x;
        let h_d = sample_tex_trilinear(h_tex, uv - vec2<f32>(0.0, eps), lod, false).x;
        let h_u = sample_tex_trilinear(h_tex, uv + vec2<f32>(0.0, eps), lod, false).x;
        let bump = mat.extra_params.x * 16.0;
        n = normalize(n + t * ((h_l - h_r) * bump) + b * ((h_d - h_u) * bump));
    }
    if dot(n, hit.geo_normal) < 0.05 {
        n = normalize(mix(hit.geo_normal, n, 0.35));
    }
    return n;
}

fn apply_decals(hit: ptr<function, HitInfo>, mat: ptr<function, Material>) {
    let decal_count = u_cam.scene_extra.x;
    if decal_count == 0u || (*hit).t > 80.0 {
        return;
    }
    let limit = min(decal_count, 512u);
    for (var i = 0u; i < limit; i += 1u) {
        let d = decals[i];
        let diff = (*hit).pos - d.pos_radius.xyz;
        if dot(diff, diff) > d.pos_radius.w {
            continue;
        }
        let proj_n = d.normal_opacity.xyz;
        if dot((*hit).geo_normal, proj_n) < 0.35 {
            continue;
        }
        let lp = (d.inv_model * vec4<f32>((*hit).pos, 1.0)).xyz;
        if abs(lp.x) > 1.0 || abs(lp.y) > 1.0 || abs(lp.z) > 1.0 {
            continue;
        }
        let r = length(lp.xy);
        if r >= 1.0 {
            continue;
        }
        let kind = u32(d.color_kind.w + 0.5);
        let d_seed = fract(sin(dot(d.pos_radius.xyz, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.5453) * 62.8318;
        let angle = atan2(lp.y, lp.x);
        let jag = 0.08 * sin(angle * 7.0 + d_seed) + 0.05 * cos(angle * 13.0 - d_seed * 1.37);
        let rj = r + jag * smoothstep(0.15, 0.8, r);
        var alpha = 0.0;
        var col = d.color_kind.xyz;
        var n_push = 0.0;
        if kind == 0u {
            let core = 1.0 - smoothstep(0.28, 0.42, rj);
            let rim = (1.0 - smoothstep(0.42, 0.92, rj)) * 0.55;
            alpha = clamp((core + rim) * d.normal_opacity.w, 0.0, 1.0);
            col = mix(d.color_kind.xyz * 2.2, vec3<f32>(0.015, 0.014, 0.013), core);
            n_push = (smoothstep(0.22, 0.45, rj) - smoothstep(0.45, 0.72, rj)) * d.pbr_params.z;
        } else if kind == 1u {
            alpha = (1.0 - smoothstep(0.55, 0.96, rj)) * d.normal_opacity.w;
            n_push = (1.0 - smoothstep(0.2, 0.85, rj)) * d.pbr_params.z;
        } else if kind == 2u {
            alpha = pow(max(1.0 - rj, 0.0), 1.6) * d.normal_opacity.w;
            n_push = 0.0;
        } else {
            let splat_n = 0.16 * sin(angle * 5.0 + d_seed)
                + 0.11 * cos(angle * 9.0 - d_seed * 0.73)
                + 0.07 * sin(angle * 15.0 + d_seed * 0.41);
            let rs = r + splat_n * smoothstep(0.12, 0.85, r);
            let body = 1.0 - smoothstep(0.46, 0.78, rs);
            let drop_ang = fract((angle + 3.14159) * 0.9549 + fract(d_seed * 0.15915));
            let drop_r = abs(r - 0.86);
            let drops = (1.0 - smoothstep(0.03, 0.08, drop_r)) * smoothstep(0.72, 0.92, drop_ang) * 0.75;
            alpha = clamp((body + drops) * d.normal_opacity.w, 0.0, 1.0);
            col = mix(d.color_kind.xyz * 0.65, d.color_kind.xyz * 1.18, smoothstep(0.0, 0.55, rs));
            n_push = (smoothstep(0.35, 0.68, rs) - smoothstep(0.68, 0.85, rs)) * d.pbr_params.z * 0.35;
        }
        if alpha > 0.01 {
            (*mat).base_color_metallic = vec4<f32>(
                mix((*mat).base_color_metallic.xyz, col, alpha),
                mix((*mat).base_color_metallic.w, d.pbr_params.y, alpha),
            );
            (*mat).roughness_ior_trans_abbe = vec4<f32>(
                mix((*mat).roughness_ior_trans_abbe.x, d.pbr_params.x, alpha),
                (*mat).roughness_ior_trans_abbe.y,
                (*mat).roughness_ior_trans_abbe.z,
                (*mat).roughness_ior_trans_abbe.w,
            );
            if n_push > 0.01 && r > 0.02 {
                let rad_dir = normalize(vec3<f32>(lp.x, lp.y, 0.0));
                let onb = make_onb((*hit).normal);
                let world_rad = normalize(onb[0] * rad_dir.x + onb[1] * rad_dir.y);
                (*hit).normal = normalize((*hit).normal - world_rad * (n_push * 0.65));
            }
        }
    }
}

fn sample_polygon_aperture(u: vec2<f32>, blades: u32) -> vec2<f32> {
    if blades < 3u {
        let r = sqrt(u.x);
        let a = TAU * u.y;
        return vec2<f32>(r * cos(a), r * sin(a));
    }
    let n = f32(blades);
    let seg = floor(u.y * n);
    let frac = fract(u.y * n);
    let a0 = (seg / n) * TAU;
    let a1 = ((seg + 1.0) / n) * TAU;
    let r = sqrt(u.x);
    let p0 = vec2<f32>(cos(a0), sin(a0));
    let p1 = vec2<f32>(cos(a1), sin(a1));
    return mix(p0, p1, frac) * r;
}

fn eval_sun_radiance() -> vec3<f32> {
    return u_cam.sun_rad.xyz;
}

fn trace_shadow_transmittance(ro_init: vec3<f32>, rd: vec3<f32>, t_max: f32, side_mask: u32) -> vec3<f32> {
    if (u_cam.scene_extra.w & 0x80000000u) != 0u {
        return select(vec3<f32>(1.0), vec3<f32>(0.0), trace_shadow_any(ro_init, rd, t_max, side_mask));
    }
    var ro = ro_init;
    var rem = t_max;
    var tr = vec3<f32>(1.0);
    for (var step = 0; step < 3; step += 1) {
        let hit = trace_scene(ro, rd, rem, 1.0, false, side_mask);
        if hit.inst_idx == 0xFFFFFFFFu {
            return tr;
        }
        let mat = materials[hit.mat_id];
        let trans = mat.roughness_ior_trans_abbe.z;
        if trans < 0.15 {
            return vec3<f32>(0.0);
        }
        let ior = mat.roughness_ior_trans_abbe.y;
        let ndotl = abs(dot(hit.normal, rd));
        let f = fresnel_dielectric(ndotl, 1.0, ior);
        let pass_t = max(1.0 - f * 0.65, 0.65) * trans;
        if !hit.front_face {
            let atten = exp(-mat.absorption_phase.xyz * min(hit.t, 2.2));
            tr *= atten * pass_t;
        } else {
            tr *= mix(pass_t, 0.96, 0.5);
        }
        if max(tr.x, max(tr.y, tr.z)) < 0.01 {
            return vec3<f32>(0.0);
        }
        ro = hit.pos + rd * 2e-3;
        rem -= hit.t + 2e-3;
        if rem <= 2e-3 {
            break;
        }
    }
    return tr;
}

fn r2_blue_noise(gid: vec2<u32>, frame: u32, salt: f32) -> vec2<f32> {
    let f = f32(frame & 1023u);
    let salt_u = u32(salt * 4096.0);
    let h0 = pcg_hash(gid.x * 374761393u ^ gid.y * 668265263u ^ (salt_u * 2246822519u));
    let h1 = pcg_hash(h0 ^ 0x9E3779B9u);
    let n0 = f32(h0 & 0x00FFFFFFu) * (1.0 / 16777216.0);
    let n1 = f32(h1 & 0x00FFFFFFu) * (1.0 / 16777216.0);
    return vec2<f32>(
        fract(n0 + f * 0.7548776662),
        fract(n1 + f * 0.5698402909),
    );
}

fn eval_direct_lights(
    hit: HitInfo,
    mat: Material,
    wo: vec3<f32>,
    shutter_t: f32,
    side_mask: u32,
    include_local: bool,
    realtime_qmc: bool,
    gid: vec2<u32>,
    seed: ptr<function, u32>,
) -> vec3<f32> {
    var direct = vec3<f32>(0.0);
    let origin = hit.pos + hit.geo_normal * 1.5e-3;
    let seed_frame = select(u_cam.render_dims.z, 1u, u_cam.ambient_color.w > 0.5);

    if u_cam.sky_params.w > 0.5 && u_cam.sky_sun_dir.y > -0.05 {
        let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
        let ang_r = max(u_cam.sky_params.x, 0.00465);
        let onb = make_onb(sun_dir);
        let su = select(
            vec2<f32>(rand_f32(seed), rand_f32(seed)),
            r2_blue_noise(gid, seed_frame, 0.13),
            realtime_qmc,
        );
        let r = sqrt(su.x) * tan(ang_r);
        let a = TAU * su.y;
        let wi = normalize(onb * vec3<f32>(r * cos(a), r * sin(a), 1.0));
        let ndotl = dot(hit.normal, wi);
        if ndotl > 0.0 {
            let vis = trace_shadow_transmittance(origin, wi, 1e6, side_mask);
            if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
                let bsdf = eval_openpbr_bsdf(mat, hit.normal, wo, wi);
                direct += bsdf * eval_sun_radiance() * vis * ndotl;
            }
        } else if mat.subsurface_radius_weight.w > 0.08 {
            let back_orig = hit.pos - hit.geo_normal * 2.5e-3;
            let vis = trace_shadow_transmittance(back_orig, wi, 1e6, side_mask);
            if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
                let sss_tint = mat.base_color_metallic.xyz * vec3<f32>(1.18, 1.24, 0.72);
                direct += sss_tint * INV_PI * eval_sun_radiance() * vis * (-ndotl) * mat.subsurface_radius_weight.w * 0.55;
            }
        }
    }

    let light_count = u_cam.render_flags.w;
    if !include_local || light_count == 0u {
        return direct;
    }

    if realtime_qmc && light_count <= 8u {
        var best_wi = vec3<f32>(0.0, 1.0, 0.0);
        var best_dist = 1e6;
        var best_rad = vec3<f32>(0.0);
        var best_ndotl = 0.0;
        var best_p = 1.0;
        var w_total = 0.0;
        var u_pick = r2_blue_noise(gid, seed_frame, 0.37).x;

        for (var li = 0u; li < light_count; li += 1u) {
            let l = lights[li];
            let ltype = u32(l.pos_type.w + 0.5);
            var wi: vec3<f32>;
            var dist: f32;
            var rad: vec3<f32>;

            if ltype == 0u {
                wi = normalize(-l.dir_radius.xyz);
                dist = 1e6;
                rad = l.color_intensity.xyz * l.color_intensity.w;
            } else if ltype == 2u {
                let l_onb = make_onb(normalize(l.dir_radius.xyz));
                let lu = r2_blue_noise(gid, seed_frame, 0.31 + f32(li) * 0.17) - vec2<f32>(0.5);
                let lp = l.pos_type.xyz + l_onb[0] * (lu.x * l.area_params.x) + l_onb[1] * (lu.y * l.area_params.y);
                let to_l = lp - hit.pos;
                dist = length(to_l);
                wi = to_l / max(dist, 1e-5);
                let l_cos = max(dot(normalize(l.dir_radius.xyz), -wi), 0.0);
                let area = max(l.area_params.x * l.area_params.y, 1e-4);
                rad = l.color_intensity.xyz * l.color_intensity.w * area * l_cos / max(dist * dist, 1e-3);
            } else {
                let to_l = l.pos_type.xyz - hit.pos;
                dist = length(to_l);
                wi = to_l / max(dist, 1e-5);
                rad = l.color_intensity.xyz * l.color_intensity.w / max(dist * dist, 1e-3);
            }

            let ndotl = max(dot(hit.normal, wi), 0.0);
            let p_hat = dot(rad, vec3<f32>(0.2126, 0.7152, 0.0722)) * ndotl;
            if ndotl <= 0.0 || p_hat < 0.06 {
                continue;
            }
            w_total += p_hat;
            let prob = p_hat / w_total;
            if u_pick < prob {
                u_pick = u_pick / max(prob, 1e-6);
                best_wi = wi;
                best_dist = dist;
                best_rad = rad;
                best_ndotl = ndotl;
                best_p = p_hat;
            } else {
                u_pick = (u_pick - prob) / max(1.0 - prob, 1e-6);
            }
        }
        if w_total > 0.0 {
            let vis = trace_shadow_transmittance(origin, best_wi, best_dist - 2e-3, side_mask);
            if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
                direct += eval_openpbr_bsdf(mat, hit.normal, wo, best_wi) * best_rad * vis * best_ndotl * (w_total / max(best_p, 1e-6));
            }
        }
        return direct;
    }

    let candidates = min(light_count, 6u);
    var chosen_wi = vec3<f32>(0.0, 1.0, 0.0);
    var chosen_dist = 1e6;
    var chosen_contrib = vec3<f32>(0.0);
    var w_sum = 0.0;
    var chosen_p = 1.0;

    for (var c = 0u; c < candidates; c += 1u) {
        let li = min(u32(rand_f32(seed) * f32(light_count)), light_count - 1u);
        let l = lights[li];
        let ltype = u32(l.pos_type.w + 0.5);
        var wi: vec3<f32>;
        var dist: f32;
        var rad: vec3<f32>;

        if ltype == 0u {
            wi = normalize(-l.dir_radius.xyz);
            dist = 1e6;
            rad = l.color_intensity.xyz * l.color_intensity.w;
        } else if ltype == 2u {
            let l_onb = make_onb(normalize(l.dir_radius.xyz));
            let ux = (rand_f32(seed) - 0.5) * l.area_params.x;
            let uy = (rand_f32(seed) - 0.5) * l.area_params.y;
            let lp = l.pos_type.xyz + l_onb[0] * ux + l_onb[1] * uy;
            let to_l = lp - hit.pos;
            dist = length(to_l);
            wi = to_l / max(dist, 1e-5);
            let l_cos = max(dot(normalize(l.dir_radius.xyz), -wi), 0.0);
            let area = max(l.area_params.x * l.area_params.y, 1e-4);
            rad = l.color_intensity.xyz * l.color_intensity.w * area * l_cos / max(dist * dist, 1e-3);
        } else {
            let rad_s = max(l.dir_radius.w, 0.02);
            let u = vec2<f32>(rand_f32(seed), rand_f32(seed));
            let z = 1.0 - 2.0 * u.x;
            let r = sqrt(max(0.0, 1.0 - z * z));
            let phi = TAU * u.y;
            let lp = l.pos_type.xyz + vec3<f32>(r * cos(phi), r * sin(phi), z) * rad_s;
            let to_l = lp - hit.pos;
            dist = length(to_l);
            wi = to_l / max(dist, 1e-5);
            rad = l.color_intensity.xyz * l.color_intensity.w / max(dist * dist, 1e-3);
        }

        let ndotl = max(dot(hit.normal, wi), 0.0);
        if ndotl <= 0.0 || max(rad.x, max(rad.y, rad.z)) < 0.012 {
            continue;
        }
        let contrib = eval_openpbr_bsdf(mat, hit.normal, wo, wi) * rad * ndotl;
        let p_hat = dot(contrib, vec3<f32>(0.2126, 0.7152, 0.0722));
        let w = p_hat * (f32(light_count) / f32(candidates));
        w_sum += w;
        if rand_f32(seed) * w_sum < w {
            chosen_wi = wi;
            chosen_dist = dist;
            chosen_contrib = contrib;
            chosen_p = max(p_hat, 1e-6);
        }
    }

    if w_sum > 0.0 {
        let vis = trace_shadow_transmittance(origin, chosen_wi, chosen_dist - 2e-3, side_mask);
        if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
            direct += chosen_contrib * vis * (w_sum / chosen_p);
        }
    }
    return direct;
}

fn eval_ambient_ibl(hit: HitInfo, mat: Material, wo: vec3<f32>, ao: f32) -> vec3<f32> {
    let base_col = mat.base_color_metallic.xyz;
    let metallic = mat.base_color_metallic.w;
    let rough = max(mat.roughness_ior_trans_abbe.x, 0.02);
    let ior = mat.roughness_ior_trans_abbe.y;
    let trans = mat.roughness_ior_trans_abbe.z;
    let ndotv = max(dot(hit.normal, wo), 1e-4);

    let f0_diel = pow((ior - 1.0) / (ior + 1.0), 2.0);
    var f_val: vec3<f32>;
    if metallic > 0.5 && mat.conductor_eta_flag.w > 0.5 {
        f_val = fresnel_conductor(ndotv, mat.conductor_eta_flag.xyz, mat.conductor_k_aniso.xyz);
    } else {
        let f0 = mix(vec3<f32>(f0_diel), base_col, metallic);
        f_val = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - ndotv, 5.0);
    }

    let irr = eval_sky_irradiance(hit.normal);
    let kd = (vec3<f32>(1.0) - f_val) * (1.0 - metallic) * (1.0 - trans);
    var col = kd * base_col * irr * ao;
    let r_dir = reflect(-wo, hit.normal);
    let env_spec = eval_sky_prefiltered(r_dir, rough);
    col += f_val * env_spec * (1.0 - rough * 0.45) * mix(0.45, 1.0, ao);
    return col;
}

fn eval_diagnostic_shade(hit: HitInfo, rd: vec3<f32>, cone_rad: f32, mode: u32) -> vec3<f32> {
    let key_dir = normalize(vec3<f32>(0.45, 0.80, 0.40));
    let fill_dir = normalize(vec3<f32>(-0.65, 0.35, -0.55));
    let ndl = max(dot(hit.normal, key_dir), 0.0) * 0.72 + max(dot(hit.normal, fill_dir), 0.0) * 0.25 + 0.22;
    let px_d = hit.edge_dist / max(hit.t * cone_rad, 1e-5);
    let wire = 1.0 - smoothstep(0.65, 1.55, px_d);
    if mode == 2u {
        let line_col = select(vec3<f32>(1.0, 0.26, 0.22), vec3<f32>(0.34, 0.80, 1.0), hit.front_face);
        let fill_col = vec3<f32>(0.08, 0.10, 0.14) * ndl;
        return mix(fill_col, line_col, wire);
    }
    if mode == 4u {
        var col = hit.normal * 0.5 + vec3<f32>(0.5);
        if !hit.front_face {
            let hatch = step(0.5, fract((hit.pos.x + hit.pos.y + hit.pos.z) * 18.0));
            col = mix(vec3<f32>(0.95, 0.10, 0.08), vec3<f32>(0.25, 0.02, 0.02), hatch * 0.45);
        }
        return col;
    }
    if mode == 5u {
        var col = hit.tangent.xyz * 0.5 + vec3<f32>(0.5);
        if hit.tangent.w < 0.0 {
            col = mix(col, vec3<f32>(0.95, 0.25, 0.85), 0.28);
        }
        return col;
    }
    if mode == 6u {
        let u = hit.uv.x;
        let v = hit.uv.y;
        let gx = floor(u * 16.0);
        let gy = floor(v * 16.0);
        let chk = (i32(gx) + i32(gy)) & 1;
        let cell_f = fract(hit.uv * 16.0);
        let grid = step(cell_f.x, 0.05) + step(cell_f.y, 0.05);
        let quad = vec3<f32>(clamp(fract(u), 0.0, 1.0), clamp(fract(v), 0.0, 1.0), 0.45);
        var base = select(quad * 0.35 + vec3<f32>(0.12), quad * 0.65 + vec3<f32>(0.30), chk == 0);
        if grid > 0.5 {
            base = vec3<f32>(0.05, 0.06, 0.08);
        }
        if u < 0.0 || u > 1.0 || v < 0.0 || v > 1.0 {
            base = mix(base, vec3<f32>(1.0, 0.35, 0.10), 0.45);
        }
        return base * clamp(ndl, 0.35, 1.15);
    }
    var vc = select(vec3<f32>(0.56, 0.58, 0.62), hit.vertex_color.rgb, hit.has_vcol);
    vc = vc * clamp(ndl, 0.32, 1.15);
    return mix(vc, vec3<f32>(0.08, 0.10, 0.14), wire * 0.25);
}

fn override_clay_material(m_in: Material) -> Material {
    var m = m_in;
    m.base_color_metallic = vec4<f32>(0.58, 0.56, 0.54, 0.0);
    m.roughness_ior_trans_abbe = vec4<f32>(0.68, 1.45, 0.0, 0.0);
    m.clearcoat_params = vec4<f32>(0.0);
    m.sheen_color_weight = vec4<f32>(0.0);
    m.thin_film_params = vec4<f32>(0.0);
    m.tex_indices = vec4<i32>(-1, -1, -1, -1);
    m.tex_indices2 = vec4<i32>(-1, -1, -1, -1);
    return m;
}

fn trace_realtime_pathtrace(
    ro_init: vec3<f32>,
    rd_init: vec3<f32>,
    cone_rad: f32,
    shading_mode: u32,
    side_mask: u32,
    seed: ptr<function, u32>,
    first_albedo: ptr<function, vec3<f32>>,
    first_normal: ptr<function, vec3<f32>>,
    first_depth: ptr<function, f32>,
    first_prev_depth: ptr<function, f32>,
    first_motion: ptr<function, vec2<f32>>,
    first_roughness: ptr<function, f32>,
    first_metallic: ptr<function, f32>,
    gid: vec2<u32>,
    width: u32,
    height: u32,
    half_w: f32,
    half_h: f32,
) -> vec3<f32> {
    var ro = ro_init;
    var rd = rd_init;
    var throughput = vec3<f32>(1.0);
    var radiance = vec3<f32>(0.0);
    var cur_cone = cone_rad;
    let max_bounces = clamp(u_cam.render_flags.x, 1u, 6u);
    var prev_was_delta = true;
    var primary_wire = 0.0;

    let use_vis = (u_cam.scene_extra.w & 0x40000000u) != 0u;
    var primary_ibl_base = vec3<f32>(0.0);
    var has_primary_ibl = false;
    for (var bounce = 0u; bounce < max_bounces; bounce += 1u) {
        var hit: HitInfo;
        if bounce == 0u && use_vis {
            hit = resolve_vis_hit(gid, ro, rd);
        } else if bounce == 0u {
            hit = trace_scene(ro, rd, 1e6, 1.0, false, side_mask);
        } else {
            hit = trace_scene_secondary(ro, rd, 1e6, side_mask);
        }
        if bounce == 1u && has_primary_ibl {
            let gi_ao = select(smoothstep(0.08, 2.25, hit.t), 1.0, hit.inst_idx == 0xFFFFFFFFu);
            radiance += primary_ibl_base * mix(0.16, 1.0, gi_ao);
            has_primary_ibl = false;
        }

        if bounce < 2u && u_cam.vol_dims.w != 0u {
            var vol_tr = 1.0;
            let vol_rad = raymarch_volume_smooth(ro, rd, hit.t, &vol_tr);
            radiance += throughput * vol_rad;
            throughput *= vol_tr;
        }

        if hit.inst_idx == 0xFFFFFFFFu {
            let sky_raw = eval_physical_sky(rd, bounce == 0u);
            let sky = select(min(sky_raw, vec3<f32>(2.6)), sky_raw, bounce == 0u);
            radiance += throughput * sky;
            if bounce == 0u {
                *first_albedo = vec3<f32>(1.0);
                *first_normal = -rd;
                *first_depth = 1e5;
            }
            break;
        }

        var hit_s = hit;
        var resolved_uv = hit.uv;
        var ao = 1.0;
        let is_primary = bounce == 0u;
        var raw_mat = materials[hit.mat_id];
        if shading_mode == 1u {
            raw_mat = override_clay_material(raw_mat);
        }
        var mat = resolve_material(raw_mat, hit, rd, cur_cone, is_primary, &resolved_uv, &ao);
        if is_primary {
            hit_s.normal = apply_surface_normal(hit, mat, resolved_uv, rd, cur_cone);
            apply_decals(&hit_s, &mat);
            if shading_mode == 3u {
                let px_d = hit.edge_dist / max(hit.t * cur_cone, 1e-5);
                primary_wire = 1.0 - smoothstep(0.55, 1.35, px_d);
            }
        }
        let wo = -rd;

        let base_col = mat.base_color_metallic.xyz;
        let metallic = mat.base_color_metallic.w;
        let rough = max(mat.roughness_ior_trans_abbe.x, 0.008);
        let trans = mat.roughness_ior_trans_abbe.z;

        if bounce == 0u {
            let raw_hdr_out = u_cam.sun_rad.w > 0.5;
            let is_demod_surface = trans < 0.2;
            *first_albedo = select(
                vec3<f32>(1.0),
                max(base_col, vec3<f32>(0.06)),
                is_demod_surface,
            );
            *first_normal = select(hit.normal, hit_s.normal, raw_hdr_out);
            *first_depth = hit_s.t;
            *first_roughness = rough;
            *first_metallic = metallic;
            let prev_rel = hit.prev_pos - u_cam.prev_cam_pos.xyz;
            *first_prev_depth = length(prev_rel);
            let pz = dot(prev_rel, u_cam.prev_cam_forward.xyz);
            if pz > 0.05 {
                let p_half_h = select(half_h, u_cam.prev_cam_up.w, u_cam.prev_cam_up.w > 1e-4);
                let aspect_p = f32(width) / max(f32(height), 1.0);
                let p_squeeze = select(u_cam.lens_params.w, u_cam.prev_cam_right.w, u_cam.prev_cam_right.w > 1e-4);
                let p_half_w = p_half_h * aspect_p * p_squeeze;
                let px_ndc = dot(prev_rel, u_cam.prev_cam_right.xyz) / (pz * p_half_w);
                let py_ndc = dot(prev_rel, u_cam.prev_cam_up.xyz) / (pz * p_half_h);
                let prev_uv = vec2<f32>(px_ndc * 0.5 + 0.5, 0.5 - py_ndc * 0.5);
                let cur_uv = (vec2<f32>(
                    f32(gid.x) + 0.5 + u_cam.sky_zenith.w,
                    f32(gid.y) + 0.5 + u_cam.sky_horizon.w,
                )) / vec2<f32>(f32(width), f32(height));
                *first_motion = cur_uv - prev_uv;
            } else {
                *first_motion = vec2<f32>(2.0, 2.0);
            }
        }

        if mat.emission_strength.w > 1e-4 {
            radiance += throughput * mat.emission_strength.xyz * mat.emission_strength.w;
        }

        let spec_smooth = clamp(
            max(metallic, mat.clearcoat_params.x) * 0.75 + (1.0 - rough) * 0.25,
            0.0,
            0.75,
        );
        let satin_metal = clamp(spec_smooth * smoothstep(0.08, 0.22, rough), 0.0, 1.0);
        let will_stop_after_0 = (bounce + 1u >= max_bounces) || (bounce == 0u && trans < 0.3 && satin_metal > 0.52);

        if trans < 0.9 {
            if bounce == 0u {
                let direct_raw = eval_direct_lights(hit_s, mat, wo, 1.0, side_mask, true, true, gid, seed);
                let direct = min(direct_raw, vec3<f32>(12.0));
                radiance += throughput * direct * mix(0.76, 1.0, ao);
                if trans < 0.3 {
                    let ibl_w = mix(0.26, 0.86, satin_metal);
                    if will_stop_after_0 {
                        let onb_ao = make_onb(hit_s.normal);
                        let ao_orig = hit_s.pos + hit_s.geo_normal * 2.5e-3;
                        let seed_frame = select(u_cam.render_dims.z, 1u, u_cam.ambient_color.w > 0.5);
                        let ao_u = r2_blue_noise(gid, seed_frame, 0.71);
                        let r_ao = sqrt(0.18 + ao_u.x * 0.64);
                        let phi_ao = ao_u.y * TAU;
                        let ao_dir = normalize(
                            onb_ao
                                * vec3<f32>(
                                    r_ao * cos(phi_ao),
                                    r_ao * sin(phi_ao),
                                    sqrt(max(1.0 - r_ao * r_ao, 0.0)),
                                ),
                        );
                        let rt_sky_vis = select(1.0, 0.18, trace_shadow_any(ao_orig, ao_dir, 1.85, side_mask));
                        radiance += throughput * eval_ambient_ibl(hit_s, mat, wo, ao * rt_sky_vis) * ibl_w;
                    } else {
                        primary_ibl_base = throughput * eval_ambient_ibl(hit_s, mat, wo, ao) * ibl_w;
                        has_primary_ibl = true;
                    }
                }
            } else {
                if u_cam.sky_params.w > 0.5 && u_cam.sky_sun_dir.y > -0.05 {
                    let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
                    let ndotl = dot(hit_s.normal, sun_dir);
                    if ndotl > 0.0 && max(throughput.x, max(throughput.y, throughput.z)) > 0.06 {
                        let origin_b = hit_s.pos + hit_s.geo_normal * 2.0e-3;
                        let vis_b = trace_shadow_transmittance(origin_b, sun_dir, 1e6, side_mask);
                        let direct_b = base_col * INV_PI * (1.0 - metallic) * eval_sun_radiance() * vis_b * ndotl;
                        radiance += throughput * min(direct_b, vec3<f32>(3.0)) * mix(0.76, 1.0, ao);
                    }
                }
            }
        }

        if bounce + 1u >= max_bounces {
            if trans < 0.5 {
                radiance += throughput * min(eval_ambient_ibl(hit_s, mat, wo, ao), vec3<f32>(2.4)) * 0.82;
            }
            break;
        }

        let satin_skip = satin_metal;
        if bounce == 0u && trans < 0.3 && satin_skip > 0.52 {
            break;
        }

        var bs: BsdfSample;
        if bounce == 0u
            && trans < 0.2
            && metallic < 0.2
            && rough > 0.35
            && mat.clearcoat_params.x < 0.05
            && mat.subsurface_radius_weight.w < 0.01
        {
            let seed_frame = select(u_cam.render_dims.z, 1u, u_cam.ambient_color.w > 0.5);
            let gi_u = r2_blue_noise(gid, seed_frame, 0.59);
            let onb_gi = make_onb(hit_s.normal);
            let wi_l = sample_cosine_hemisphere(gi_u);
            let f0_d = pow((mat.roughness_ior_trans_abbe.y - 1.0) / (mat.roughness_ior_trans_abbe.y + 1.0), 2.0);
            bs.wi = normalize(onb_gi * wi_l);
            bs.weight = (1.0 - f0_d) * (1.0 - metallic) * base_col;
            bs.pdf = wi_l.z * INV_PI;
            bs.is_delta = false;
            bs.entered_medium = false;
        } else {
            let hero_ch = min(u32(rand_f32(seed) * 3.0), 2u);
            bs = sample_openpbr_bsdf(mat, hit_s.normal, wo, hit_s.front_face, hero_ch, seed);
        }
        if max(bs.weight.x, max(bs.weight.y, bs.weight.z)) < 1e-4 {
            if has_primary_ibl {
                radiance += primary_ibl_base;
                has_primary_ibl = false;
            }
            break;
        }
        let w_cap = select(1.05, 1.25, bounce == 0u);
        let bounce_damp = select(1.0, mix(0.68, 0.08, satin_skip), bounce == 0u && trans < 0.3);
        let clamped_w = min(bs.weight, vec3<f32>(w_cap)) * bounce_damp;
        throughput *= clamped_w * mix(0.55, 1.0, ao);
        prev_was_delta = bs.is_delta;
        cur_cone = max(cur_cone * 2.0, rough * 0.25);

        if bs.entered_medium {
            ro = hit_s.pos - hit_s.geo_normal * 1.5e-3;
        } else {
            ro = hit_s.pos + hit_s.geo_normal * 1.5e-3;
        }
        rd = bs.wi;

        if bounce >= 1u {
            let p_survive = clamp(max(throughput.x, max(throughput.y, throughput.z)), 0.1, 0.95);
            if rand_f32(seed) > p_survive {
                break;
            }
            throughput /= p_survive;
        }
    }
    if u_cam.sky_params.w > 0.5 && u_cam.sky_sun_dir.y > 0.03 {
        let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
        let cos_t = dot(rd_init, sun_dir);
        let max_vol_d = min(*first_depth, 34.0);
        if max_vol_d > 1.2 && cos_t > 0.42 {
            let step_len = max_vol_d - 0.8;
            let phase = hg_phase(cos_t, 0.72) * 0.72 + hg_phase(cos_t, 0.25) * 0.28;
            let seed_frame_v = select(u_cam.render_dims.z, 1u, u_cam.ambient_color.w > 0.5);
            let jitter = r2_blue_noise(gid, seed_frame_v, 0.83).x;
            let ts = 0.8 + jitter * step_len;
            let sp = ro_init + rd_init * ts;
            if sp.y < 14.0 {
                let h_dens = exp(-max(sp.y - 0.5, 0.0) * 0.16);
                if !trace_shadow_any(sp, sun_dir, 1e6, side_mask) {
                    let shaft_col = eval_sun_radiance() * (h_dens * step_len * phase * 0.00075);
                    radiance += min(shaft_col, vec3<f32>(0.11));
                }
            }
        }
    }
    if *first_depth < 5e4 && *first_depth > 28.0 && u_cam.sky_params.w > 0.5 {
        let fog_d = max(*first_depth - 28.0, 0.0);
        let fog_f = (1.0 - exp(-fog_d * 0.00065)) * 0.22;
        let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
        let sun_mie = pow(max(dot(rd_init, sun_dir), 0.0), 8.0);
        let fog_col = u_cam.sky_horizon.xyz * 0.55
            + eval_sun_radiance() * (sun_mie * 0.014);
        radiance = mix(radiance, fog_col, fog_f);
    }
    if primary_wire > 0.01 {
        let luma = dot(radiance, vec3<f32>(0.2126, 0.7152, 0.0722));
        let wire_col = select(vec3<f32>(0.35, 0.78, 1.0), vec3<f32>(0.03, 0.06, 0.12), luma > 0.35);
        radiance = mix(radiance, wire_col, primary_wire * 0.88);
    }
    return radiance;
}

@compute @workgroup_size(8, 8, 1)
fn cs_pathtrace_realtime(@builtin(global_invocation_id) gid: vec3<u32>) {
    let width = u_cam.render_dims.x;
    let height = u_cam.render_dims.y;
    if gid.x >= width || gid.y >= height {
        return;
    }
    let px = gid.y * width + gid.x;
    let frame_idx = u_cam.render_dims.z;
    let spp_per_dispatch = max(u_cam.render_flags.y, 1u);

    let lock_seed = u_cam.ambient_color.w > 0.5;
    let seed_frame = select(frame_idx, 1u, lock_seed);
    var seed = pcg_hash(px ^ pcg_hash(seed_frame * 1664525u + 1013904223u));

    let aspect = f32(width) / max(f32(height), 1.0);
    let half_h = u_cam.lens_params.x;
    let half_w = half_h * aspect * u_cam.lens_params.w;
    let pixel_cone = (2.0 * half_h) / max(f32(height), 1.0);

    let shading_mode = u_cam.scene_extra.z & 0xFFFFu;
    let split_fp = u_cam.scene_extra.w & 0x3FFFFFFFu;
    var side_mask = 0u;
    if split_fp > 0u {
        let split_px = (width * split_fp) / 10000u;
        side_mask = select(2u, 1u, gid.x < split_px);
    }

    var first_albedo = vec3<f32>(1.0);
    var first_normal = vec3<f32>(0.0, 1.0, 0.0);
    var first_depth = 1e6;
    var first_prev_depth = 1e6;
    var first_motion = vec2<f32>(0.0);
    var first_roughness = 0.5;
    var first_metallic = 0.0;

    let cam_jx = u_cam.sky_zenith.w;
    let cam_jy = u_cam.sky_horizon.w;
    let raw_hdr_out = u_cam.sun_rad.w > 0.5;
    let temporal_alpha = u_cam.vol_max.w;
    var sum_rad = vec3<f32>(0.0);
    for (var s = 0u; s < spp_per_dispatch; s += 1u) {
        var jx = 0.5 + cam_jx;
        var jy = 0.5 + cam_jy;
        if spp_per_dispatch > 1u {
            let halton_x = array<f32, 8>(0.5, 0.25, 0.75, 0.125, 0.625, 0.375, 0.875, 0.0625);
            let halton_y = array<f32, 8>(0.333, 0.667, 0.111, 0.444, 0.778, 0.222, 0.556, 0.889);
            let hi = (frame_idx + s) & 7u;
            jx = halton_x[hi];
            jy = halton_y[hi];
        }
        let ndc_x = ((f32(gid.x) + jx) / f32(width)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((f32(gid.y) + jy) / f32(height)) * 2.0;
        let rd = normalize(
            u_cam.cam_forward.xyz
                + u_cam.cam_right.xyz * (ndc_x * half_w)
                + u_cam.cam_up.xyz * (ndc_y * half_h)
        );
        var sa = vec3<f32>(1.0);
        var sn = vec3<f32>(0.0, 1.0, 0.0);
        var sd = 1e6;
        var spd = 1e6;
        var sm = vec2<f32>(0.0);
        var sr = 0.5;
        var smet = 0.0;
        let rad = trace_realtime_pathtrace(
            u_cam.cam_pos.xyz,
            rd,
            pixel_cone,
            shading_mode,
            side_mask,
            &seed,
            &sa,
            &sn,
            &sd,
            &spd,
            &sm,
            &sr,
            &smet,
            gid.xy,
            width,
            height,
            half_w,
            half_h,
        );
        if s == 0u {
            first_albedo = sa;
            first_normal = sn;
            first_depth = sd;
            first_prev_depth = spd;
            first_motion = sm;
            first_roughness = sr;
            first_metallic = smet;
        }
        sum_rad += min(max(rad, vec3<f32>(0.0)), vec3<f32>(32.0));
    }
    let raw_rad = sum_rad / f32(spp_per_dispatch);
    if raw_hdr_out {
        accum_radiance[px] = pack_f16x4(vec4<f32>(raw_rad, 1.0));
        aov_albedo[px] = pack_f16x4(vec4<f32>(first_albedo, first_roughness));
        aov_normal_depth[px] = vec4<f32>(first_normal, first_depth);
        aov_motion_var[px] = pack_f16x4(vec4<f32>(first_motion.x, first_motion.y, first_metallic, 0.0));
        return;
    }
    let demod_rad = min(raw_rad / max(first_albedo, vec3<f32>(0.06)), vec3<f32>(8.0));
    let cur_luma = dot(demod_rad, vec3<f32>(0.2126, 0.7152, 0.0722));

    var out_rad = demod_rad;
    var hist_len = 1.0;
    var out_m1 = cur_luma;
    var out_m2 = cur_luma * cur_luma;

    if temporal_alpha > 0.001 && frame_idx > 1u && first_depth < 5e4 {
        let cur_uv = (vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5)) / vec2<f32>(f32(width), f32(height));
        let prev_uv = cur_uv - first_motion;
        if prev_uv.x >= 0.0 && prev_uv.x < 1.0 && prev_uv.y >= 0.0 && prev_uv.y < 1.0 {
            let pf = prev_uv * vec2<f32>(f32(width), f32(height)) - vec2<f32>(0.5);
            let x0 = i32(floor(pf.x));
            let y0 = i32(floor(pf.y));
            let fx = fract(pf.x);
            let fy = fract(pf.y);
            let bws = array<f32, 4>(
                (1.0 - fx) * (1.0 - fy),
                fx * (1.0 - fy),
                (1.0 - fx) * fy,
                fx * fy,
            );
            let offs = array<vec2<i32>, 4>(
                vec2<i32>(0, 0),
                vec2<i32>(1, 0),
                vec2<i32>(0, 1),
                vec2<i32>(1, 1),
            );
            var prev_sum = vec3<f32>(0.0);
            var prev_h = 0.0;
            var prev_m1 = 0.0;
            var prev_m2 = 0.0;
            var w_acc = 0.0;

            for (var ti = 0; ti < 4; ti += 1) {
                let tx = clamp(x0 + offs[ti].x, 0, i32(width) - 1);
                let ty = clamp(y0 + offs[ti].y, 0, i32(height) - 1);
                let pidx = u32(ty) * width + u32(tx);
                let pnd = prev_aov_normal_depth[pidx];
                let norm_thr = select(0.90, 0.80, first_depth < 1.2);
                let norm_ok = dot(pnd.xyz, first_normal) > norm_thr;
                let depth_diff = abs(pnd.w - first_prev_depth) / max(first_prev_depth, 0.25);
                let depth_ok = depth_diff < 0.020;
                let pc = unpack_f16x4(prev_accum_radiance[pidx]);
                if norm_ok && depth_ok && pc.w > 0.5 {
                    let w = bws[ti];
                    let pmv = unpack_f16x4(prev_aov_motion_var[pidx]);
                    prev_sum += pc.xyz * w;
                    prev_h += pc.w * w;
                    prev_m1 += pmv.z * w;
                    prev_m2 += pmv.w * w;
                    w_acc += w;
                }
            }

            if w_acc > 0.05 {
                let p_rad = prev_sum / w_acc;
                let p_len = min(prev_h / w_acc, 64.0);
                let p_m1 = prev_m1 / w_acc;
                let p_m2 = prev_m2 / w_acc;
                let motion_px = length(first_motion * vec2<f32>(f32(width), f32(height)));
                let reactive = clamp(smoothstep(2.5, 22.0, motion_px) * 0.42, 0.0, 0.42);
                hist_len = min(p_len * (1.0 - reactive * 0.5) + 1.0, 64.0);
                let min_alpha = mix(0.018, temporal_alpha, smoothstep(0.15, 2.5, motion_px));
                let alpha = clamp(max(max(1.0 / hist_len, min_alpha), reactive), 0.018, 0.65);
                let cur_safe = select(
                    demod_rad,
                    min(demod_rad, p_rad * 2.0 + vec3<f32>(0.55)),
                    p_len >= 6.0,
                );
                out_rad = mix(p_rad, cur_safe, alpha);
                let cur_safe_luma = dot(cur_safe, vec3<f32>(0.2126, 0.7152, 0.0722));
                let alpha_m = max(1.0 / hist_len, max(0.06, reactive));
                out_m1 = mix(p_m1, cur_safe_luma, alpha_m);
                out_m2 = mix(p_m2, cur_safe_luma * cur_safe_luma, alpha_m);
            }
        }
    }

    accum_radiance[px] = pack_f16x4(vec4<f32>(out_rad, hist_len));
    aov_albedo[px] = pack_f16x4(vec4<f32>(first_albedo, first_roughness));
    aov_normal_depth[px] = vec4<f32>(first_normal, first_depth);
    aov_motion_var[px] = pack_f16x4(vec4<f32>(first_motion.x, first_motion.y, out_m1, out_m2));
}

@compute @workgroup_size(8, 8, 1)
fn cs_pathtrace(@builtin(global_invocation_id) gid: vec3<u32>) {
    let width = u_cam.render_dims.x;
    let height = u_cam.render_dims.y;
    if gid.x >= width || gid.y >= height {
        return;
    }
    let px = gid.y * width + gid.x;
    let frame_idx = u_cam.render_dims.z;
    let accum_count = u_cam.render_dims.w;
    let max_bounces = u_cam.render_flags.x;
    let spp_per_dispatch = max(u_cam.render_flags.y, 1u);

    let prev_mv = unpack_f16x4(aov_motion_var[px]);
    if accum_count > 16u && u_cam.shutter_params.w > 0.0 && prev_mv.w > 0.0 && prev_mv.w < u_cam.shutter_params.w {
        return;
    }

    let lock_seed = u_cam.ambient_color.w > 0.5;
    let seed_frame = select(frame_idx, 1u, lock_seed);
    var seed = pcg_hash(px ^ pcg_hash(seed_frame * 1664525u + 1013904223u));

    let aspect = f32(width) / max(f32(height), 1.0);
    let half_h = u_cam.lens_params.x;
    let half_w = half_h * aspect * u_cam.lens_params.w;
    let aperture_r = u_cam.lens_params.y;
    let focus_dist = u_cam.lens_params.z;
    let blades = u32(u_cam.shutter_params.y + 0.5);
    let pixel_cone = (2.0 * half_h) / max(f32(height), 1.0);

    var first_albedo = vec3<f32>(1.0);
    var first_normal = vec3<f32>(0.0, 1.0, 0.0);
    var first_depth = 1e6;
    var first_prev_depth = 1e6;
    var first_motion = vec2<f32>(0.0);

    let shading_mode = u_cam.scene_extra.z & 0xFFFFu;
    let split_fp = u_cam.scene_extra.w & 0x3FFFFFFFu;
    var side_mask = 0u;
    if split_fp > 0u {
        let split_px = (width * split_fp) / 10000u;
        side_mask = select(2u, 1u, gid.x < split_px);
    }

    if shading_mode == 2u || shading_mode == 4u || shading_mode == 5u || shading_mode == 6u || shading_mode == 7u {
        let ndc_x = ((f32(gid.x) + 0.5) / f32(width)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((f32(gid.y) + 0.5) / f32(height)) * 2.0;
        let rd = normalize(
            u_cam.cam_forward.xyz
                + u_cam.cam_right.xyz * (ndc_x * half_w)
                + u_cam.cam_up.xyz * (ndc_y * half_h)
        );
        let hit = trace_scene(u_cam.cam_pos.xyz, rd, 1e6, 1.0, false, side_mask);
        var col = vec3<f32>(0.06, 0.075, 0.10) * (1.0 - 0.25 * abs(ndc_y));
        if hit.inst_idx != 0xFFFFFFFFu {
            col = eval_diagnostic_shade(hit, rd, pixel_cone, shading_mode);
        }
        accum_radiance[px] = pack_f16x4(vec4<f32>(col, 1.0));
        aov_albedo[px] = pack_f16x4(vec4<f32>(1.0));
        aov_normal_depth[px] = vec4<f32>(select(-rd, hit.normal, hit.inst_idx != 0xFFFFFFFFu), select(1e5, hit.t, hit.inst_idx != 0xFFFFFFFFu));
        aov_motion_var[px] = pack_f16x4(vec4<f32>(0.0));
        return;
    }

    var sum_rad = vec3<f32>(0.0);
    for (var s = 0u; s < spp_per_dispatch; s += 1u) {
        let shutter_t = select(1.0, rand_f32(&seed), u_cam.shutter_params.z > 0.5);
        let c_pos = mix(u_cam.prev_cam_pos.xyz, u_cam.cam_pos.xyz, shutter_t);
        let c_right = normalize(mix(u_cam.prev_cam_right.xyz, u_cam.cam_right.xyz, shutter_t));
        let c_up = normalize(mix(u_cam.prev_cam_up.xyz, u_cam.cam_up.xyz, shutter_t));
        let c_fwd = normalize(mix(u_cam.prev_cam_forward.xyz, u_cam.cam_forward.xyz, shutter_t));

        let jx = rand_f32(&seed);
        let jy = rand_f32(&seed);
        let ndc_x = ((f32(gid.x) + jx) / f32(width)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((f32(gid.y) + jy) / f32(height)) * 2.0;

        var rd = normalize(c_fwd + c_right * (ndc_x * half_w) + c_up * (ndc_y * half_h));
        let rd_init = rd;
        var ro = c_pos;

        if aperture_r > 1e-5 {
            let focus_p = ro + rd * (focus_dist / max(dot(rd, c_fwd), 0.1));
            let disk = sample_polygon_aperture(vec2<f32>(rand_f32(&seed), rand_f32(&seed)), blades) * aperture_r;
            ro = ro + c_right * disk.x + c_up * disk.y;
            rd = normalize(focus_p - ro);
        }

        let hero_ch = min(u32(rand_f32(&seed) * 3.0), 2u);
        var spectral_mask = vec3<f32>(1.0);
        var dispersed = false;

        var throughput = vec3<f32>(1.0);
        var radiance = vec3<f32>(0.0);
        var in_medium_sigma = vec3<f32>(0.0);
        var in_sss = false;
        var sss_radius = vec3<f32>(0.01);
        var prev_was_delta = true;
        var cur_cone = pixel_cone;

        var primary_wire = 0.0;
        for (var bounce = 0u; bounce < max_bounces; bounce += 1u) {
            let hit = trace_scene(ro, rd, 1e6, shutter_t, false, side_mask);

            if bounce < 2u && u_cam.vol_dims.w != 0u {
                var vol_tr = 1.0;
                let vol_rad = raymarch_volume_smooth(ro, rd, hit.t, &vol_tr);
                radiance += throughput * vol_rad;
                throughput *= vol_tr;
            }

            if hit.inst_idx == 0xFFFFFFFFu {
                radiance += throughput * eval_physical_sky(rd, prev_was_delta);
                if bounce == 0u && s == 0u {
                    first_albedo = eval_physical_sky(rd, false);
                    first_normal = -rd;
                    first_depth = 1e5;
                }
                break;
            }

            if any(in_medium_sigma > vec3<f32>(1e-4)) {
                throughput *= exp(-in_medium_sigma * hit.t);
            }

            if in_sss {
                let mean_r = max((sss_radius.x + sss_radius.y + sss_radius.z) * 0.333, 0.002);
                let step_d = -log(max(rand_f32(&seed), 1e-5)) * mean_r;
                if step_d < hit.t {
                    ro = ro + rd * step_d;
                    let u = vec2<f32>(rand_f32(&seed), rand_f32(&seed));
                    let z = 1.0 - 2.0 * u.x;
                    let r_s = sqrt(max(0.0, 1.0 - z * z));
                    let phi = TAU * u.y;
                    rd = vec3<f32>(r_s * cos(phi), r_s * sin(phi), z);
                    throughput *= exp(-vec3<f32>(step_d) / max(sss_radius * 4.0, vec3<f32>(0.004)));
                    continue;
                } else {
                    in_sss = false;
                }
            }

            var hit_p = hit;
            var resolved_uv = hit.uv;
            var ao = 1.0;
            let is_primary = bounce == 0u;
            var raw_mat = materials[hit.mat_id];
            if shading_mode == 1u {
                raw_mat = override_clay_material(raw_mat);
            }
            var mat = resolve_material(raw_mat, hit, rd, cur_cone, is_primary, &resolved_uv, &ao);
            if is_primary {
                hit_p.normal = apply_surface_normal(hit, mat, resolved_uv, rd, cur_cone);
                apply_decals(&hit_p, &mat);
                if shading_mode == 3u {
                    let px_d = hit.edge_dist / max(hit.t * cur_cone, 1e-5);
                    primary_wire = 1.0 - smoothstep(0.65, 1.55, px_d);
                }
            }
            let wo = -rd;

            if bounce == 0u && s == 0u {
                first_albedo = mat.base_color_metallic.xyz;
                first_normal = hit_p.normal;
                first_depth = hit_p.t;
            }

            if mat.emission_strength.w > 1e-4 {
                radiance += throughput * mat.emission_strength.xyz * mat.emission_strength.w;
            }

            if mat.roughness_ior_trans_abbe.z < 0.9 {
                radiance += throughput * eval_direct_lights(hit_p, mat, wo, shutter_t, side_mask, true, false, gid.xy, &seed) * mix(0.65, 1.0, ao);
            }

            if !dispersed && accum_count > 2u && mat.roughness_ior_trans_abbe.z > 0.05 && mat.roughness_ior_trans_abbe.w > 1.0 {
                dispersed = true;
                spectral_mask = vec3<f32>(0.0);
                spectral_mask[hero_ch] = 3.0;
                throughput *= spectral_mask;
            }

            let bs = sample_openpbr_bsdf(mat, hit_p.normal, wo, hit_p.front_face, hero_ch, &seed);
            throughput *= bs.weight * mix(0.55, 1.0, ao);
            prev_was_delta = bs.is_delta;
            cur_cone = max(cur_cone * 2.0, mat.roughness_ior_trans_abbe.x * 0.25);

            if bs.entered_medium {
                ro = hit_p.pos - hit_p.geo_normal * 1e-3;
                if mat.subsurface_radius_weight.w > 0.01 && mat.roughness_ior_trans_abbe.z < 0.1 {
                    in_sss = true;
                    sss_radius = mat.subsurface_radius_weight.xyz;
                } else {
                    in_medium_sigma = mat.absorption_phase.xyz;
                }
            } else {
                ro = hit_p.pos + hit_p.geo_normal * 1e-3;
                if !hit_p.front_face {
                    in_medium_sigma = vec3<f32>(0.0);
                    in_sss = false;
                }
            }
            rd = bs.wi;

            let max_c = max(throughput.x, max(throughput.y, throughput.z));
            if max_c < 1e-4 {
                break;
            }
            if bounce >= 2u {
                let p_rr = clamp(max_c, 0.08, 0.95);
                if rand_f32(&seed) > p_rr {
                    break;
                }
                throughput /= p_rr;
            }
        }

        if primary_wire > 0.01 {
            let luma = dot(radiance, vec3<f32>(0.2126, 0.7152, 0.0722));
            let wire_col = select(vec3<f32>(0.35, 0.78, 1.0), vec3<f32>(0.03, 0.06, 0.12), luma > 0.35);
            radiance = mix(radiance, wire_col, primary_wire * 0.88);
        }
        let clamped = min(max(radiance, vec3<f32>(0.0)), vec3<f32>(32.0));
        sum_rad += clamped;
    }

    let sample_avg = sum_rad / f32(spp_per_dispatch);
    if accum_count <= 1u {
        accum_radiance[px] = pack_f16x4(vec4<f32>(sample_avg, f32(spp_per_dispatch)));
        aov_albedo[px] = pack_f16x4(vec4<f32>(first_albedo, 1.0));
        aov_normal_depth[px] = vec4<f32>(first_normal, first_depth);
        let l = dot(sample_avg, vec3<f32>(0.2126, 0.7152, 0.0722));
        aov_motion_var[px] = pack_f16x4(vec4<f32>(0.0, 0.0, l, 1.0));
    } else {
        let prev = unpack_f16x4(accum_radiance[px]);
        let new_n = prev.w + f32(spp_per_dispatch);
        let blended = (prev.xyz * prev.w + sum_rad) / max(new_n, 1.0);
        accum_radiance[px] = pack_f16x4(vec4<f32>(blended, new_n));
        let l = dot(sample_avg, vec3<f32>(0.2126, 0.7152, 0.0722));
        let mean_l = prev_mv.z + (l - prev_mv.z) / max(new_n, 1.0);
        let var_l = mix(prev_mv.w, abs(l - mean_l) / max(mean_l + 0.05, 0.05), 0.15);
        aov_motion_var[px] = pack_f16x4(vec4<f32>(0.0, 0.0, mean_l, var_l));
    }
}
"#;
