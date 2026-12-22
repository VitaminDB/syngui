pub const WGSL_PATHTRACE_MAIN: &str = r#"
fn srgb_to_lin_ch(c: f32) -> f32 {
    if c <= 0.04045 {
        return c * (1.0 / 12.92);
    }
    return pow((c + 0.055) * (1.0 / 1.055), 2.4);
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

fn sample_tex_bilinear_mode(tex_idx: i32, uv: vec2<f32>, is_srgb: bool) -> vec3<f32> {
    if tex_idx < 0 {
        return vec3<f32>(1.0);
    }
    let tinfo = tex_meta[u32(tex_idx)];
    if tinfo.width == 0u || tinfo.height == 0u {
        return vec3<f32>(1.0);
    }
    let repeat = (tinfo.flags & 1u) != 0u;
    let w = tinfo.width;
    let h = tinfo.height;
    let off = tinfo.offset;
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
        let u = clamp(uv.x, 0.0, 1.0) * f32(w - 1u);
        let v = clamp(uv.y, 0.0, 1.0) * f32(h - 1u);
        x0 = u32(floor(u));
        y0 = u32(floor(v));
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

fn resolve_material(mat_in: Material, uv: vec2<f32>) -> Material {
    var m = mat_in;
    if m.tex_indices.x >= 0 {
        let c = sample_tex_bilinear_mode(m.tex_indices.x, uv, true);
        m.base_color_metallic = vec4<f32>(m.base_color_metallic.xyz * c, m.base_color_metallic.w);
    }
    if m.tex_indices.z >= 0 {
        let rm = sample_tex_bilinear_mode(m.tex_indices.z, uv, false);
        m.roughness_ior_trans_abbe = vec4<f32>(
            max(rm.x, 0.02),
            m.roughness_ior_trans_abbe.y,
            m.roughness_ior_trans_abbe.z,
            m.roughness_ior_trans_abbe.w,
        );
        m.base_color_metallic = vec4<f32>(m.base_color_metallic.xyz, rm.y);
        m.clearcoat_params = vec4<f32>(
            rm.z,
            m.clearcoat_params.y,
            m.clearcoat_params.z,
            m.clearcoat_params.w,
        );
    }
    if m.tex_indices.w >= 0 && m.emission_strength.w > 1e-4 {
        let e = sample_tex_bilinear_mode(m.tex_indices.w, uv, true);
        m.emission_strength = vec4<f32>(m.emission_strength.xyz * e, m.emission_strength.w);
    }
    return m;
}

fn apply_surface_normal(hit: HitInfo, mat: Material) -> vec3<f32> {
    var n = hit.normal;
    if mat.tex_indices.y >= 0 {
        let nm = sample_tex_bilinear_mode(mat.tex_indices.y, hit.uv, false) * 2.0 - vec3<f32>(1.0);
        let up_ref = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.92);
        let t = normalize(cross(up_ref, n));
        let b = normalize(cross(n, t));
        n = normalize(t * nm.x + b * nm.y + n * max(nm.z, 0.15));
    } else if hit.t < 90.0 && abs(n.y) > 0.75 && mat.roughness_ior_trans_abbe.z < 0.1 {
        let fade = clamp(1.0 - hit.t / 90.0, 0.0, 1.0);
        let p = hit.pos.xz * 3.5;
        let gx = sin(p.x * 1.7 + cos(p.y * 2.3)) * cos(p.y * 1.9);
        let gz = cos(p.y * 1.8 + sin(p.x * 2.1)) * sin(p.x * 1.6);
        n = normalize(n + vec3<f32>(gx, 0.0, gz) * (0.09 * fade));
    }
    return n;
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
    let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
    let sun_zen = max(sun_dir.y, 0.015);
    let airmass = 1.0 / (sun_zen + 0.15 * pow(max(sun_zen * 57.2958 + 3.885, 0.5), -1.253));
    let beta_r = vec3<f32>(5.802e-6, 13.558e-6, 33.1e-6);
    let beta_m = vec3<f32>(3.996e-6) * u_cam.sky_params.y;
    let beta_o = vec3<f32>(0.650e-6, 1.881e-6, 0.085e-6) * u_cam.sky_params.z;
    let trans = exp(-(beta_r * 8000.0 + beta_m * 1200.0 + beta_o * 15000.0) * airmass);
    return trans * u_cam.sky_sun_dir.w * u_cam.sky_ground.w;
}

fn eval_water_caustic(p_in: vec2<f32>, wn: vec3<f32>, t_sec: f32) -> f32 {
    let p = p_in * 7.6 + wn.xz * 0.85;
    let a = sin(p.x * 1.7 + t_sec * 1.15 + cos(p.y * 1.4 - t_sec * 0.85));
    let b = cos(p.y * 1.9 - t_sec * 0.95 + sin(p.x * 1.5 + t_sec * 1.05));
    let c = sin((p.x + p.y) * 1.45 - t_sec * 1.25 + cos((p.x - p.y) * 1.6 + t_sec * 0.7));
    let d = cos((p.x - p.y) * 2.1 + t_sec * 0.9 + sin((p.x + p.y) * 1.8 - t_sec * 1.1));
    let ridge1 = 1.0 - abs(a + b) * 0.5;
    let ridge2 = 1.0 - abs(c + d) * 0.5;
    let net = pow(max(ridge1, 0.0), 5.0) * 0.55 + pow(max(ridge2, 0.0), 6.0) * 0.75;
    let wave_focus = 1.0 + clamp((1.0 - abs(wn.y)) * 1.8, 0.0, 0.35);
    return (0.84 + net * 1.05) * wave_focus;
}

fn perturb_water_capillary(pos: vec3<f32>, n: vec3<f32>, t_sec: f32) -> vec3<f32> {
    let p = pos.xz;
    let w1 = cos(dot(p, vec2<f32>(12.5, 5.2)) - t_sec * 2.2);
    let w2 = cos(dot(p, vec2<f32>(-8.8, 11.4)) - t_sec * 1.9);
    let w3 = cos(dot(p, vec2<f32>(17.0, -14.5)) + t_sec * 2.6);
    let w4 = cos(dot(p, vec2<f32>(-15.2, -9.4)) - t_sec * 2.3);
    let dx = (12.5 * w1 - 8.8 * w2 + 17.0 * w3 - 15.2 * w4) * 0.00042;
    let dz = (5.2 * w1 + 11.4 * w2 - 14.5 * w3 - 9.4 * w4) * 0.00042;
    return normalize(n + vec3<f32>(dx, 0.0, dz));
}

fn trace_shadow_transmittance(ro_init: vec3<f32>, rd: vec3<f32>, t_max: f32) -> vec3<f32> {
    var ro = ro_init;
    var rem = t_max;
    var tr = vec3<f32>(1.0);
    let t_sec = f32(u_cam.render_dims.z) * 0.007;
    for (var step = 0; step < 8; step += 1) {
        let hit = trace_scene(ro, rd, rem, 1.0, false);
        if hit.inst_idx == 0xFFFFFFFFu {
            return tr;
        }
        let mat = materials[hit.mat_id];
        let trans = mat.roughness_ior_trans_abbe.z;
        if trans < 0.15 {
            return vec3<f32>(0.0);
        }
        let ior = mat.roughness_ior_trans_abbe.y;
        let is_water = ior > 1.25 && ior < 1.42 && trans > 0.5;
        let ndotl = abs(dot(hit.normal, rd));
        let f = fresnel_dielectric(ndotl, 1.0, ior);
        let pass_t = max(1.0 - f * 0.65, 0.65) * trans;
        if !hit.front_face {
            let atten = exp(-mat.absorption_phase.xyz * min(hit.t, 2.2));
            if is_water && abs(hit.normal.y) > 0.35 {
                let caust = eval_water_caustic(hit.pos.xz, hit.normal, t_sec);
                let caust_tint = vec3<f32>(0.92, 1.04, 1.08);
                tr *= atten * pass_t * caust * caust_tint;
            } else {
                tr *= atten * pass_t;
            }
        } else {
            tr *= mix(pass_t, 0.96, select(0.7, 0.2, is_water));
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

fn eval_direct_deterministic(hit: HitInfo, mat: Material, wo: vec3<f32>) -> vec3<f32> {
    var direct = vec3<f32>(0.0);
    let origin = hit.pos + hit.geo_normal * 1.5e-3;

    if u_cam.sky_params.w > 0.5 && u_cam.sky_sun_dir.y > -0.05 {
        let wi = normalize(u_cam.sky_sun_dir.xyz);
        let ndotl = dot(hit.normal, wi);
        if ndotl > 0.0 {
            let vis = trace_shadow_transmittance(origin, wi, 1e6);
            if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
                let bsdf = eval_openpbr_bsdf(mat, hit.normal, wo, wi);
                direct += bsdf * eval_sun_radiance() * vis * ndotl;
            }
        }
    }

    let light_count = min(u_cam.render_flags.w, 8u);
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
            let to_l = l.pos_type.xyz - hit.pos;
            dist = length(to_l);
            wi = to_l / max(dist, 1e-5);
            let l_cos = max(dot(normalize(l.dir_radius.xyz), -wi), 0.0);
            let area = max(l.area_params.x * l.area_params.y, 1e-4);
            rad = l.color_intensity.xyz * l.color_intensity.w * area * l_cos / max(dist * dist, 0.05);
        } else {
            let to_l = l.pos_type.xyz - hit.pos;
            dist = length(to_l);
            wi = to_l / max(dist, 1e-5);
            rad = l.color_intensity.xyz * l.color_intensity.w / max(dist * dist, 0.05);
        }

        let ndotl = max(dot(hit.normal, wi), 0.0);
        if ndotl <= 0.0 {
            continue;
        }
        let vis = trace_shadow_transmittance(origin, wi, dist - 2e-3);
        if max(vis.x, max(vis.y, vis.z)) > 1e-4 {
            direct += eval_openpbr_bsdf(mat, hit.normal, wo, wi) * rad * vis * ndotl;
        }
    }

    if u_cam.vol_dims.w != 0u {
        let fire_pos = vec3<f32>(
            0.5 * (u_cam.vol_min.x + u_cam.vol_max.x),
            u_cam.vol_min.y + 0.45,
            0.5 * (u_cam.vol_min.z + u_cam.vol_max.z),
        );
        let to_f = fire_pos - hit.pos;
        let d2 = max(dot(to_f, to_f), 0.25);
        let wi = normalize(to_f);
        let ndotl = max(dot(hit.normal, wi), 0.0);
        if ndotl > 0.0 {
            let fire_rad = vec3<f32>(1.0, 0.42, 0.10) * (14.0 / d2);
            direct += eval_openpbr_bsdf(mat, hit.normal, wo, wi) * fire_rad * ndotl;
        }
    }

    return direct;
}

fn eval_ambient_ibl(hit: HitInfo, mat: Material, wo: vec3<f32>) -> vec3<f32> {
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
    var col = kd * base_col * irr;

    let sss_w = mat.subsurface_radius_weight.w;
    if sss_w > 0.01 {
        let wrap_sun = max((dot(hit.normal, normalize(u_cam.sky_sun_dir.xyz)) + 0.5) / 1.5, 0.0);
        col += base_col * mat.subsurface_radius_weight.xyz * 8.0 * sss_w * wrap_sun * eval_sun_radiance() * 0.08;
    }

    let r_dir = reflect(-wo, hit.normal);
    let env_spec = eval_sky_prefiltered(r_dir, rough);
    col += f_val * env_spec * (1.0 - rough * 0.45);
    return col;
}

fn trace_realtime_hybrid(
    ro_init: vec3<f32>,
    rd_init: vec3<f32>,
    first_albedo: ptr<function, vec3<f32>>,
    first_normal: ptr<function, vec3<f32>>,
    first_depth: ptr<function, f32>,
    first_motion: ptr<function, vec2<f32>>,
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
    var med0_sigma = vec3<f32>(0.0);
    var med1_sigma = vec3<f32>(0.0);
    var med_depth = 0;
    let t_sec = f32(u_cam.render_dims.z) * 0.007;

    let max_depth = max(u_cam.render_flags.x, 14u);
    for (var depth = 0u; depth < max_depth; depth += 1u) {
        let hit = trace_scene(ro, rd, 1e6, 1.0, false);

        if depth < 2u && u_cam.vol_dims.w != 0u {
            var vol_tr = 1.0;
            let vol_rad = raymarch_volume_smooth(ro, rd, hit.t, &vol_tr);
            radiance += throughput * vol_rad;
            throughput *= vol_tr;
        }

        if hit.inst_idx == 0xFFFFFFFFu {
            let sky = eval_physical_sky(rd, depth == 0u);
            radiance += throughput * sky;
            if depth == 0u {
                *first_albedo = sky;
                *first_normal = -rd;
                *first_depth = 1e5;
            }
            break;
        }

        let cur_sigma = select(vec3<f32>(0.0), select(med0_sigma, med1_sigma, med_depth >= 2), med_depth >= 1);
        if any(cur_sigma > vec3<f32>(1e-4)) {
            let seg_t = min(hit.t, 4.0);
            let atten = exp(-cur_sigma * seg_t);
            if cur_sigma.x > cur_sigma.z * 2.5 && seg_t > 0.04 {
                let scatter_amt = (1.0 - exp(-seg_t * 0.14)) * 0.22;
                let water_glow = vec3<f32>(0.05, 0.26, 0.34) * eval_sky_irradiance(vec3<f32>(0.0, 1.0, 0.0));
                radiance += throughput * water_glow * scatter_amt;
            }
            throughput *= atten;
        }

        var hit_s = hit;
        let mat = resolve_material(materials[hit.mat_id], hit.uv);
        hit_s.normal = apply_surface_normal(hit, mat);
        let wo = -rd;

        if depth == 0u {
            *first_albedo = mat.base_color_metallic.xyz;
            *first_normal = hit.normal;
            *first_depth = hit.t;
            let prev_rel = hit.prev_pos - u_cam.prev_cam_pos.xyz;
            let pz = dot(prev_rel, u_cam.prev_cam_forward.xyz);
            if pz > 0.05 {
                let px_ndc = dot(prev_rel, u_cam.prev_cam_right.xyz) / (pz * half_w);
                let py_ndc = dot(prev_rel, u_cam.prev_cam_up.xyz) / (pz * half_h);
                let prev_uv = vec2<f32>(px_ndc * 0.5 + 0.5, 0.5 - py_ndc * 0.5);
                let cur_uv = (vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5)) / vec2<f32>(f32(width), f32(height));
                *first_motion = cur_uv - prev_uv;
            }
        }

        if mat.emission_strength.w > 1e-4 {
            radiance += throughput * mat.emission_strength.xyz * mat.emission_strength.w;
        }

        let base_col = mat.base_color_metallic.xyz;
        let metallic = mat.base_color_metallic.w;
        let rough = max(mat.roughness_ior_trans_abbe.x, 0.005);
        let ior = mat.roughness_ior_trans_abbe.y;
        let trans = mat.roughness_ior_trans_abbe.z;
        let cc_w = mat.clearcoat_params.x;

        if trans > 0.15 && metallic < 0.5 {
            let is_water = ior > 1.25 && ior < 1.42 && trans > 0.5;
            var n_use = hit.normal;
            if is_water && abs(hit.normal.y) > 0.55 {
                n_use = perturb_water_capillary(hit.pos, hit.normal, t_sec);
                if dot(n_use, wo) < 0.02 {
                    n_use = hit.normal;
                }
            }
            let ndotv_d = max(dot(n_use, wo), 1e-4);
            let eta_i = select(ior, 1.0, hit.front_face);
            let eta_t = select(1.0, ior, hit.front_face);
            let f_diel = fresnel_dielectric(ndotv_d, eta_i, eta_t);
            let r_dir = normalize(reflect(-wo, n_use));
            let refr = refract(-wo, n_use, eta_i / eta_t);
            let env_r = eval_sky_prefiltered(r_dir, rough);

            if length(refr) < 1e-4 {
                if depth + 2u >= max_depth {
                    radiance += throughput * env_r;
                    break;
                }
                rd = r_dir;
                ro = hit.pos + hit.geo_normal * 1.8e-3;
                continue;
            }

            if hit.front_face {
                let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
                let h_sun = normalize(wo + sun_dir);
                let spec_a = max(rough * rough, select(0.0016, 0.0009, is_water));
                let sun_spec = ggx_d(max(dot(n_use, h_sun), 0.0), spec_a) * f_diel * select(0.16, 0.28, is_water);
                let sun_vis = trace_shadow_transmittance(hit.pos + hit.geo_normal * 2e-3, sun_dir, 1e6);
                radiance += throughput * eval_sun_radiance() * sun_vis * min(sun_spec, 16.0);
                radiance += throughput * f_diel * env_r;
            }

            let t_keep = select(1.0 - f_diel * 0.45, 1.0 - f_diel, hit.front_face);
            throughput *= t_keep * mix(vec3<f32>(1.0), base_col, 0.04);
            rd = normalize(refr);
            ro = hit.pos - hit.geo_normal * 1.8e-3;
            if hit.front_face {
                if med_depth == 0 {
                    med0_sigma = mat.absorption_phase.xyz;
                } else {
                    med1_sigma = mat.absorption_phase.xyz;
                }
                med_depth = min(med_depth + 1, 2);
            } else {
                med_depth = max(med_depth - 1, 0);
            }
            continue;
        }

        let ndotv = max(dot(hit_s.normal, wo), 1e-4);

        let direct = eval_direct_deterministic(hit_s, mat, wo);
        let amb = eval_ambient_ibl(hit_s, mat, wo);

        let is_reflective = (metallic > 0.35 && rough < 0.45) || (cc_w > 0.25);
        if is_reflective && depth + 1u < max_depth {
            let f0_diel = pow((ior - 1.0) / (ior + 1.0), 2.0);
            var f_refl: vec3<f32>;
            if metallic > 0.5 && mat.conductor_eta_flag.w > 0.5 {
                f_refl = fresnel_conductor(ndotv, mat.conductor_eta_flag.xyz, mat.conductor_k_aniso.xyz);
            } else if cc_w > 0.25 && metallic < 0.5 {
                let cc_f = fresnel_dielectric(ndotv, 1.0, mat.clearcoat_params.z) * cc_w;
                f_refl = vec3<f32>(cc_f);
            } else {
                let f0 = mix(vec3<f32>(f0_diel), base_col, metallic);
                f_refl = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - ndotv, 5.0);
            }
            let refl_weight = f_refl * (1.0 - rough * 0.55);
            let diffuse_part = (vec3<f32>(1.0) - refl_weight) * (1.0 - metallic);
            radiance += throughput * (direct + diffuse_part * base_col * eval_sky_irradiance(hit_s.normal));
            throughput *= refl_weight;
            rd = normalize(reflect(-wo, hit_s.normal));
            ro = hit_s.pos + hit_s.geo_normal * 1.5e-3;
            continue;
        }

        var surface_col = direct + amb;
        if depth == 0u && hit_s.t > 450.0 && u_cam.sky_params.w > 0.5 {
            let haze = 1.0 - exp(-max(hit_s.t - 450.0, 0.0) * 0.00014);
            let horiz_col = eval_physical_sky(normalize(vec3<f32>(rd.x, max(rd.y, 0.04), rd.z)), false);
            surface_col = mix(surface_col, horiz_col, clamp(haze, 0.0, 0.65));
        }
        radiance += throughput * surface_col;
        break;
    }
    return radiance;
}

fn eval_direct_lights(
    hit: HitInfo,
    mat: Material,
    wo: vec3<f32>,
    shutter_t: f32,
    seed: ptr<function, u32>,
) -> vec3<f32> {
    var direct = vec3<f32>(0.0);
    let origin = hit.pos + hit.geo_normal * 1e-3;

    if u_cam.sky_params.w > 0.5 && u_cam.sky_sun_dir.y > -0.05 {
        let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
        let ang_r = u_cam.sky_params.x;
        let onb = make_onb(sun_dir);
        let r = sqrt(rand_f32(seed)) * tan(ang_r);
        let a = TAU * rand_f32(seed);
        let wi = normalize(onb * vec3<f32>(r * cos(a), r * sin(a), 1.0));
        let ndotl = dot(hit.normal, wi);
        if ndotl > 0.0 {
            let shadow = trace_scene(origin, wi, 1e6, shutter_t, true);
            if shadow.inst_idx == 0xFFFFFFFFu {
                let bsdf = eval_openpbr_bsdf(mat, hit.normal, wo, wi);
                direct += bsdf * eval_sun_radiance() * ndotl;
            }
        }
    }

    let light_count = u_cam.render_flags.w;
    if light_count == 0u {
        return direct;
    }

    let candidates = min(light_count, 4u);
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
        if ndotl <= 0.0 {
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
        let shadow = trace_scene(origin, chosen_wi, chosen_dist - 2e-3, shutter_t, true);
        if shadow.inst_idx == 0xFFFFFFFFu {
            direct += chosen_contrib * (w_sum / chosen_p);
        }
    }
    return direct;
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

    let prev_mv = aov_motion_var[px];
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

    var first_albedo = vec3<f32>(0.0);
    var first_normal = vec3<f32>(0.0, 1.0, 0.0);
    var first_depth = 1e6;
    var first_motion = vec2<f32>(0.0);

    if accum_count == 0u {
        let temporal_alpha = u_cam.vol_max.w;
        var jx = 0.5;
        var jy = 0.5;
        if temporal_alpha > 0.001 {
            let halton_x = array<f32, 4>(0.25, 0.75, 0.375, 0.875);
            let halton_y = array<f32, 4>(0.333, 0.667, 0.167, 0.833);
            let hi = frame_idx & 3u;
            jx = halton_x[hi];
            jy = halton_y[hi];
        }
        let ndc_x = ((f32(gid.x) + jx) / f32(width)) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((f32(gid.y) + jy) / f32(height)) * 2.0;
        let rd = normalize(u_cam.cam_forward.xyz + u_cam.cam_right.xyz * (ndc_x * half_w) + u_cam.cam_up.xyz * (ndc_y * half_h));
        let rad = trace_realtime_hybrid(
            u_cam.cam_pos.xyz,
            rd,
            &first_albedo,
            &first_normal,
            &first_depth,
            &first_motion,
            gid.xy,
            width,
            height,
            half_w,
            half_h,
        );
        let safe_rad = min(max(rad, vec3<f32>(0.0)), vec3<f32>(40.0));
        var out_rad = vec4<f32>(safe_rad, 1.0);
        if temporal_alpha > 0.001 && frame_idx > 1u {
            let cur_uv = (vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5)) / vec2<f32>(f32(width), f32(height));
            let prev_uv = cur_uv - first_motion;
            if prev_uv.x >= 0.0 && prev_uv.x < 1.0 && prev_uv.y >= 0.0 && prev_uv.y < 1.0 {
                let p_x = min(u32(prev_uv.x * f32(width)), width - 1u);
                let p_y = min(u32(prev_uv.y * f32(height)), height - 1u);
                let p_idx = p_y * width + p_x;
                let prev_c = prev_accum_radiance[p_idx];
                let prev_nd = prev_aov_normal_depth[p_idx];
                let norm_ok = dot(prev_nd.xyz, first_normal) > 0.9;
                let depth_diff = abs(prev_nd.w - first_depth) / max(first_depth, 0.25);
                let depth_ok = (first_depth > 5e4 && prev_nd.w > 5e4) || depth_diff < 0.08;
                if norm_ok && depth_ok && prev_c.w > 0.5 {
                    out_rad = vec4<f32>(mix(prev_c.xyz, safe_rad, 0.35), 4.0);
                }
            }
        }
        accum_radiance[px] = out_rad;
        aov_albedo[px] = vec4<f32>(first_albedo, 1.0);
        aov_normal_depth[px] = vec4<f32>(first_normal, first_depth);
        aov_motion_var[px] = vec4<f32>(first_motion.x, first_motion.y, 0.0, 0.0);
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

        for (var bounce = 0u; bounce < max_bounces; bounce += 1u) {
            let hit = trace_scene(ro, rd, 1e6, shutter_t, false);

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
            let mat = resolve_material(materials[hit.mat_id], hit.uv);
            hit_p.normal = apply_surface_normal(hit, mat);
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
                radiance += throughput * eval_direct_lights(hit_p, mat, wo, shutter_t, &seed);
            }

            if !dispersed && accum_count > 2u && mat.roughness_ior_trans_abbe.z > 0.05 && mat.roughness_ior_trans_abbe.w > 1.0 {
                dispersed = true;
                spectral_mask = vec3<f32>(0.0);
                spectral_mask[hero_ch] = 3.0;
                throughput *= spectral_mask;
            }

            let bs = sample_openpbr_bsdf(mat, hit_p.normal, wo, hit_p.front_face, hero_ch, &seed);
            throughput *= bs.weight;
            prev_was_delta = bs.is_delta;

            if bs.entered_medium {
                ro = hit.pos - hit.geo_normal * 1e-3;
                if mat.subsurface_radius_weight.w > 0.01 && mat.roughness_ior_trans_abbe.z < 0.1 {
                    in_sss = true;
                    sss_radius = mat.subsurface_radius_weight.xyz;
                } else {
                    in_medium_sigma = mat.absorption_phase.xyz;
                }
            } else {
                let side = select(-1.0, 1.0, dot(bs.wi, hit.geo_normal) > 0.0);
                ro = hit.pos + hit.geo_normal * (1e-3 * side);
                if !hit.front_face && dot(bs.wi, hit.geo_normal) > 0.0 {
                    in_medium_sigma = vec3<f32>(0.0);
                }
            }
            rd = bs.wi;

            if bounce >= 2u {
                let p_survive = clamp(max(throughput.x, max(throughput.y, throughput.z)), 0.05, 0.95);
                if rand_f32(&seed) > p_survive {
                    break;
                }
                throughput /= p_survive;
            }
        }

        let clamped = min(radiance, vec3<f32>(40.0));
        if all(clamped == clamped) {
            sum_rad += clamped;
        }
    }

    let sample_rad = sum_rad / f32(spp_per_dispatch);
    let lum = dot(sample_rad, vec3<f32>(0.2126, 0.7152, 0.0722));
    var out_rad: vec4<f32>;
    var out_var = 1.0;

    if accum_count <= 1u {
        out_rad = vec4<f32>(sample_rad, 1.0);
    } else {
        let prev = accum_radiance[px];
        let n = prev.w + 1.0;
        let mean_rgb = prev.xyz + (sample_rad - prev.xyz) / n;
        let prev_lum = dot(prev.xyz, vec3<f32>(0.2126, 0.7152, 0.0722));
        let delta = abs(lum - prev_lum);
        out_var = mix(prev_mv.w, delta / max(prev_lum + 0.1, 0.1), 0.15);
        out_rad = vec4<f32>(mean_rgb, n);
    }

    accum_radiance[px] = out_rad;
    aov_albedo[px] = vec4<f32>(first_albedo, 1.0);
    aov_normal_depth[px] = vec4<f32>(first_normal, first_depth);
    aov_motion_var[px] = vec4<f32>(first_motion.x, first_motion.y, lum, out_var);
}
"#;
