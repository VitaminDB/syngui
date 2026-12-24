pub const WGSL_SKY_AND_VOLUME: &str = r#"
fn rayleigh_phase(cos_t: f32) -> f32 {
    return (3.0 / (16.0 * PI)) * (1.0 + cos_t * cos_t);
}

fn hg_phase(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let d = max(1.0 + g2 - 2.0 * g * cos_t, 1e-4);
    return (1.0 - g2) / (4.0 * PI * d * sqrt(d));
}

fn sample_hg(wo: vec3<f32>, g: f32, u: vec2<f32>) -> vec3<f32> {
    var cos_t: f32;
    if abs(g) < 1e-3 {
        cos_t = 1.0 - 2.0 * u.x;
    } else {
        let sq = (1.0 - g * g) / (1.0 - g + 2.0 * g * u.x);
        cos_t = (1.0 + g * g - sq * sq) / (2.0 * g);
    }
    let sin_t = sqrt(max(0.0, 1.0 - cos_t * cos_t));
    let phi = TAU * u.y;
    let onb = make_onb(-wo);
    return normalize(onb * vec3<f32>(sin_t * cos(phi), sin_t * sin(phi), cos_t));
}

fn cloud_val(ix: i32, iy: i32) -> f32 {
    let h = pcg_hash(bitcast<u32>(ix * 374761393 + iy * 668265263));
    return f32(h & 1023u) * (1.0 / 1023.0);
}

fn cloud_noise(p: vec2<f32>) -> f32 {
    let fi = floor(p);
    let ix = i32(fi.x);
    let iy = i32(fi.y);
    let f = p - fi;
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let n00 = cloud_val(ix, iy);
    let n10 = cloud_val(ix + 1, iy);
    let n01 = cloud_val(ix, iy + 1);
    let n11 = cloud_val(ix + 1, iy + 1);
    return mix(mix(n00, n10, u.x), mix(n01, n11, u.x), u.y);
}

fn cloud_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var v = 0.0;
    var a = 0.56;
    let rot = mat2x2<f32>(0.80, 0.60, -0.60, 0.80);
    for (var i = 0; i < 3; i += 1) {
        v += a * cloud_noise(p);
        p = rot * p * 2.12 + vec2<f32>(17.3, -11.7);
        a *= 0.46;
    }
    return v;
}

fn eval_physical_sky(rd: vec3<f32>, include_sun_disk: bool) -> vec3<f32> {
    if u_cam.sky_params.w < 0.5 {
        return u_cam.ambient_color.xyz;
    }
    let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
    let sun_intensity = u_cam.sky_sun_dir.w;
    let sun_ang_rad = u_cam.sky_params.x;
    let turbidity = u_cam.sky_params.y;
    let ozone = u_cam.sky_params.z;

    let cos_v = rd.y;
    let cos_s = sun_dir.y;
    let cos_vs = dot(rd, sun_dir);

    let beta_r = vec3<f32>(5.802e-6, 13.558e-6, 33.1e-6);
    let beta_m = vec3<f32>(3.996e-6) * turbidity;
    let beta_o = vec3<f32>(0.650e-6, 1.881e-6, 0.085e-6) * ozone;

    let sun_zenith = max(cos_s, -0.08);
    let sun_airmass = 1.0 / (max(sun_zenith, 0.015) + 0.15 * pow(max(sun_zenith * 57.2958 + 3.885, 0.5), -1.253));
    let sun_trans = exp(-(beta_r * 8000.0 + beta_m * 1200.0 + beta_o * 15000.0) * sun_airmass);

    if cos_v < 0.0 {
        let h_airmass = 1.0 / (0.025 + 0.15 * pow(0.025 * 57.2958 + 3.885, -1.253));
        let h_trans = exp(-(beta_r * 8000.0 + beta_m * 1200.0 + beta_o * 15000.0) * h_airmass);
        let h_in = beta_r * rayleigh_phase(cos_vs) + beta_m * hg_phase(cos_vs, 0.78);
        let h_ext = max(beta_r + beta_m * 1.11 + beta_o, vec3<f32>(1e-9));
        let h_single = (h_in / h_ext) * (vec3<f32>(1.0) - h_trans) * sun_trans * sun_intensity;
        let h_multi = vec3<f32>(0.24, 0.36, 0.62) * (1.0 - h_trans.b * 0.65) * max(cos_s + 0.18, 0.02) * sun_intensity * 0.085;
        let horizon_col = h_single + h_multi;
        let ground = u_cam.sky_ground.xyz * (sun_trans * max(cos_s, 0.0) * 1.4 + vec3<f32>(0.18, 0.22, 0.30));
        let fade = exp(cos_v * 18.0);
        return mix(ground, horizon_col, fade) * u_cam.sky_ground.w;
    }

    let view_airmass = 1.0 / (max(cos_v, 0.025) + 0.15 * pow(max(cos_v * 57.2958 + 3.885, 0.5), -1.253));
    let opt_r = beta_r * 8000.0 * view_airmass;
    let opt_m = beta_m * 1200.0 * view_airmass;
    let opt_o = beta_o * 15000.0 * view_airmass;
    let view_trans = exp(-(opt_r + opt_m + opt_o));

    let in_r = beta_r * rayleigh_phase(cos_vs);
    let in_m = beta_m * hg_phase(cos_vs, 0.78);
    let total_ext = max(beta_r + beta_m * 1.11 + beta_o, vec3<f32>(1e-9));
    let single_scatter = ((in_r + in_m) / total_ext) * (vec3<f32>(1.0) - view_trans) * sun_trans * sun_intensity;

    let multi_scatter = vec3<f32>(0.24, 0.36, 0.62) * (1.0 - view_trans.b * 0.65) * max(cos_s + 0.18, 0.02) * sun_intensity * 0.085;
    var sky = single_scatter + multi_scatter;

    if include_sun_disk && cos_v > 0.03 && cos_s > -0.05 {
        let wind = f32(u_cam.render_dims.z) * 0.00012;
        let dome_uv = rd.xz / max(cos_v + 0.22, 0.22) * 1.15 + vec2<f32>(wind, wind * 0.35);
        let n1 = cloud_fbm(dome_uv);
        let cov = smoothstep(0.52, 0.78, n1) * smoothstep(0.03, 0.24, cos_v);
        if cov > 0.005 {
            let n2 = cloud_noise(dome_uv + sun_dir.xz * 0.14);
            let shade = clamp(0.66 + (n1 - n2) * 1.8 + max(cos_vs, 0.0) * 0.40, 0.30, 1.38);
            let cloud_lit = (sun_trans * sun_intensity * 0.22 * shade + vec3<f32>(0.22, 0.28, 0.38) * max(cos_s, 0.08) * 0.45);
            sky = mix(sky, cloud_lit, cov * 0.82);
        }
    }

    if include_sun_disk && cos_vs > cos(sun_ang_rad) {
        let solid_angle = max(TAU * (1.0 - cos(sun_ang_rad)), 1e-6);
        let disk_rad = sun_trans * sun_intensity / solid_angle * 0.0025;
        sky += disk_rad;
    }

    return max(sky * u_cam.sky_ground.w, vec3<f32>(0.0));
}

fn blackbody_radiance(temp_k: f32) -> vec3<f32> {
    if temp_k < 650.0 {
        return vec3<f32>(0.0);
    }
    let t = clamp(temp_k, 650.0, 12000.0);
    let wavelengths = vec3<f32>(630e-9, 532e-9, 467e-9);
    let c1 = 1.19104297e-16;
    let c2 = 1.43877688e-2;
    var rad = vec3<f32>(0.0);
    for (var i = 0; i < 3; i += 1) {
        let lam = wavelengths[i];
        let lam5 = lam * lam * lam * lam * lam;
        let denom = exp(min(c2 / (lam * t), 80.0)) - 1.0;
        rad[i] = c1 / (lam5 * max(denom, 1e-6));
    }
    return rad * 6.5e-10;
}

fn sample_volume_grid(p: vec3<f32>) -> vec2<f32> {
    let dims = u_cam.vol_dims.xyz;
    if dims.x == 0u || dims.y == 0u || dims.z == 0u {
        return vec2<f32>(0.0);
    }
    let rel = (p - u_cam.vol_min.xyz) / max(u_cam.vol_max.xyz - u_cam.vol_min.xyz, vec3<f32>(1e-5));
    if any(rel < vec3<f32>(0.0)) || any(rel >= vec3<f32>(1.0)) {
        return vec2<f32>(0.0);
    }
    let coord = rel * vec3<f32>(dims) - vec3<f32>(0.5);
    let c0 = clamp(vec3<i32>(floor(coord)), vec3<i32>(0), vec3<i32>(dims) - vec3<i32>(1));
    let c1 = clamp(c0 + vec3<i32>(1), vec3<i32>(0), vec3<i32>(dims) - vec3<i32>(1));
    let f = clamp(coord - floor(coord), vec3<f32>(0.0), vec3<f32>(1.0));
    let stride_y = dims.x;
    let stride_z = dims.x * dims.y;

    let v000 = vol_grid[u32(c0.z) * stride_z + u32(c0.y) * stride_y + u32(c0.x)];
    let v100 = vol_grid[u32(c0.z) * stride_z + u32(c0.y) * stride_y + u32(c1.x)];
    let v010 = vol_grid[u32(c0.z) * stride_z + u32(c1.y) * stride_y + u32(c0.x)];
    let v110 = vol_grid[u32(c0.z) * stride_z + u32(c1.y) * stride_y + u32(c1.x)];
    let v001 = vol_grid[u32(c1.z) * stride_z + u32(c0.y) * stride_y + u32(c0.x)];
    let v101 = vol_grid[u32(c1.z) * stride_z + u32(c0.y) * stride_y + u32(c1.x)];
    let v011 = vol_grid[u32(c1.z) * stride_z + u32(c1.y) * stride_y + u32(c0.x)];
    let v111 = vol_grid[u32(c1.z) * stride_z + u32(c1.y) * stride_y + u32(c1.x)];

    let x00 = mix(v000, v100, f.x);
    let x10 = mix(v010, v110, f.x);
    let x01 = mix(v001, v101, f.x);
    let x11 = mix(v011, v111, f.x);
    let y0 = mix(x00, x10, f.y);
    let y1 = mix(x01, x11, f.y);
    return mix(y0, y1, f.z);
}

fn march_volume_segment(
    ro: vec3<f32>,
    rd: vec3<f32>,
    t_max: f32,
    seed: ptr<function, u32>,
    out_scattered: ptr<function, bool>,
    out_t: ptr<function, f32>,
    out_emission: ptr<function, vec3<f32>>,
) -> f32 {
    *out_scattered = false;
    *out_emission = vec3<f32>(0.0);
    if u_cam.vol_dims.w == 0u {
        return 1.0;
    }
    let inv_rd = safe_inv(rd);
    let t0v = (u_cam.vol_min.xyz - ro) * inv_rd;
    let t1v = (u_cam.vol_max.xyz - ro) * inv_rd;
    let t_enter = max(max(max(min(t0v.x, t1v.x), min(t0v.y, t1v.y)), min(t0v.z, t1v.z)), 0.0);
    let t_exit = min(min(min(max(t0v.x, t1v.x), max(t0v.y, t1v.y)), max(t0v.z, t1v.z)), t_max);
    if t_exit <= t_enter {
        return 1.0;
    }

    let sigma_maj = max(u_cam.vol_min.w, 0.5);
    var t = t_enter;
    var tr = 1.0;
    for (var step = 0; step < 24; step += 1) {
        let u = max(rand_f32(seed), 1e-6);
        let dt = -log(u) / sigma_maj;
        t += dt;
        if t >= t_exit {
            break;
        }
        let p = ro + rd * t;
        let sample = sample_volume_grid(p);
        let density = max(sample.x, 0.0);
        let temp_k = sample.y;
        if temp_k > 700.0 {
            *out_emission += blackbody_radiance(temp_k) * min(dt, 0.25) * 6.0;
        }
        let p_real = clamp(density / sigma_maj, 0.0, 1.0);
        if rand_f32(seed) < p_real {
            *out_scattered = true;
            *out_t = t;
            return tr;
        }
        tr *= 1.0 - p_real * 0.08;
    }
    return tr;
}

fn eval_sky_irradiance(n: vec3<f32>) -> vec3<f32> {
    if u_cam.sky_params.w < 0.5 {
        return u_cam.ambient_color.xyz;
    }
    let up_sky = u_cam.sky_zenith.xyz;
    let horiz = u_cam.sky_horizon.xyz;
    let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
    let ground = u_cam.sky_ground.xyz * (max(sun_dir.y, 0.08) * 1.10 + 0.22) * u_cam.sky_ground.w;
    let w_up = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    let sky_mix = mix(horiz, up_sky, clamp(n.y, 0.0, 1.0)) * vec3<f32>(0.86, 0.95, 1.14);
    return mix(ground, sky_mix, w_up * 0.76 + 0.24) * 0.68;
}

fn eval_sky_prefiltered(r: vec3<f32>, roughness: f32) -> vec3<f32> {
    let blur = eval_sky_irradiance(r);
    if roughness >= 0.45 || u_cam.sky_params.w < 0.5 {
        let up_s = mix(u_cam.sky_horizon.xyz, u_cam.sky_zenith.xyz, clamp(r.y, 0.0, 1.0));
        let gnd_s = u_cam.sky_ground.xyz * (max(u_cam.sky_sun_dir.y, 0.08) * 0.9 + 0.22) * u_cam.sky_ground.w;
        let approx = mix(gnd_s, up_s, smoothstep(-0.15, 0.20, r.y));
        return mix(approx, blur, clamp(roughness * roughness, 0.0, 1.0));
    }
    let sharp = eval_physical_sky(r, false);
    return mix(sharp, blur, clamp(roughness * roughness, 0.0, 1.0));
}

fn raymarch_volume_smooth(
    ro: vec3<f32>,
    rd: vec3<f32>,
    t_max: f32,
    out_tr: ptr<function, f32>,
) -> vec3<f32> {
    *out_tr = 1.0;
    if u_cam.vol_dims.w == 0u {
        return vec3<f32>(0.0);
    }
    let inv_rd = safe_inv(rd);
    let t0v = (u_cam.vol_min.xyz - ro) * inv_rd;
    let t1v = (u_cam.vol_max.xyz - ro) * inv_rd;
    let t_enter = max(max(max(min(t0v.x, t1v.x), min(t0v.y, t1v.y)), min(t0v.z, t1v.z)), 0.0);
    let t_exit = min(min(min(max(t0v.x, t1v.x), max(t0v.y, t1v.y)), max(t0v.z, t1v.z)), t_max);
    if t_exit <= t_enter {
        return vec3<f32>(0.0);
    }

    let steps = 32;
    let dt = (t_exit - t_enter) / f32(steps);
    let sun_dir = normalize(u_cam.sky_sun_dir.xyz);
    let sun_col = eval_physical_sky(sun_dir, false) * 0.35 + vec3<f32>(0.55, 0.52, 0.48);
    let phase = hg_phase(dot(rd, sun_dir), 0.35) * 2.5 + 0.25;

    var tr = 1.0;
    var accum = vec3<f32>(0.0);
    for (var s = 0; s < steps; s += 1) {
        let t = t_enter + (f32(s) + 0.5) * dt;
        let p = ro + rd * t;
        let smp = sample_volume_grid(p);
        let dens = max(smp.x, 0.0);
        let temp_k = smp.y;
        if dens > 1e-4 || temp_k > 650.0 {
            let sigma_t = dens * 0.45;
            let step_tr = exp(-sigma_t * dt);
            let em = blackbody_radiance(temp_k) * 26.0;
            let scatter = sun_col * (dens * 0.22 * phase);
            accum += tr * (em + scatter) * dt;
            tr *= step_tr;
            if tr < 0.01 {
                tr = 0.0;
                break;
            }
        }
    }
    *out_tr = tr;
    return accum;
}
"#;
