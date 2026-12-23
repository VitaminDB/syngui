pub const WGSL_DENOISE: &str = r#"
struct DenoiseUniform {
    dims: vec4<u32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_dn: DenoiseUniform;
@group(0) @binding(1) var<storage, read> src_rad: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> aov_albedo: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> aov_normal_depth: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> dst_rad: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read> aov_motion_var: array<vec4<f32>>;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn estimate_filtered_variance(gid: vec2<u32>, w: u32, h: u32, hist_len: f32) -> f32 {
    let idx = gid.y * w + gid.x;
    let mv = aov_motion_var[idx];
    let temp_var = max(mv.w - mv.z * mv.z, 0.0);
    if hist_len >= 4.0 {
        var v_sum = 0.0;
        var w_sum = 0.0;
        for (var dy = -1; dy <= 1; dy += 1) {
            for (var dx = -1; dx <= 1; dx += 1) {
                let sx = u32(clamp(i32(gid.x) + dx, 0, i32(w) - 1));
                let sy = u32(clamp(i32(gid.y) + dy, 0, i32(h) - 1));
                let k = select(0.5, 1.0, dx == 0 && dy == 0);
                let smv = aov_motion_var[sy * w + sx];
                let sv = max(smv.w - smv.z * smv.z, 0.0);
                v_sum += sv * k;
                w_sum += k;
            }
        }
        return v_sum / max(w_sum, 1e-4);
    }
    var m1 = 0.0;
    var m2 = 0.0;
    var cnt = 0.0;
    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let sx = u32(clamp(i32(gid.x) + dx, 0, i32(w) - 1));
            let sy = u32(clamp(i32(gid.y) + dy, 0, i32(h) - 1));
            let l = luma(src_rad[sy * w + sx].xyz);
            m1 += l;
            m2 += l * l;
            cnt += 1.0;
        }
    }
    let sp_mean = m1 / max(cnt, 1.0);
    let sp_var = max(m2 / max(cnt, 1.0) - sp_mean * sp_mean, 0.0);
    return max(sp_var, temp_var);
}

@compute @workgroup_size(8, 8, 1)
fn cs_atrous(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_dn.dims.x;
    let h = u_dn.dims.y;
    if gid.x >= w || gid.y >= h {
        return;
    }
    let step_size = i32(u_dn.dims.z);
    let mode = u_dn.dims.w;
    let idx = gid.y * w + gid.x;
    let center_c = src_rad[idx];
    let center_a = aov_albedo[idx];

    if mode == 0u {
        dst_rad[idx] = center_c;
        return;
    }

    let center_nd = aov_normal_depth[idx];
    let center_n = center_nd.xyz;
    let center_d = center_nd.w;

    if center_d > 5e4 {
        let sky_rgb = select(center_c.xyz, center_c.xyz * center_a.xyz, mode == 2u);
        dst_rad[idx] = vec4<f32>(sky_rgb, center_c.w);
        return;
    }

    let center_l = luma(center_c.xyz);
    let is_svgf = u_dn.params.w > 0.5;
    var var_est = 0.0;
    if is_svgf {
        if step_size <= 1 {
            var_est = estimate_filtered_variance(gid.xy, w, h, center_c.w);
        } else {
            let mv = aov_motion_var[idx];
            var_est = max(mv.w - mv.z * mv.z, 0.0);
        }
    }
    let phi_c = select(
        max(u_dn.params.x / sqrt(max(center_c.w, 1.0)), 0.05),
        max(u_dn.params.x * sqrt(var_est + 0.015), 0.22),
        is_svgf,
    );
    let phi_n = max(u_dn.params.y, 1.0);
    let phi_d = max(u_dn.params.z, 0.02);

    let kernel = array<f32, 2>(1.0, 0.5);
    var sum = vec3<f32>(0.0);
    var w_sum = 0.0;

    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let sx = clamp(i32(gid.x) + dx * step_size, 0, i32(w) - 1);
            let sy = clamp(i32(gid.y) + dy * step_size, 0, i32(h) - 1);
            let s_idx = u32(sy) * w + u32(sx);

            let sc = src_rad[s_idx].xyz;
            let snd = aov_normal_depth[s_idx];

            let kw = kernel[abs(dx)] * kernel[abs(dy)];
            let wn = pow(max(dot(center_n, snd.xyz), 0.0), phi_n);
            let d_denom = max(center_d * phi_d * f32(step_size), 0.06 * f32(step_size));
            let dz = abs(center_d - snd.w) / d_denom;
            let wd = exp(-dz * dz);
            var wa = 1.0;
            if !is_svgf {
                let da = length(center_a.xyz - aov_albedo[s_idx].xyz);
                wa = exp(-da * da * 18.0);
            }
            let sc_l = luma(sc);
            let dl = select(
                abs(center_l - sc_l) / max(phi_c * (center_l + 0.12), 1e-4),
                abs(center_l - sc_l) / max(phi_c, 1e-4),
                is_svgf,
            );
            let wc = exp(-min(dl * dl, 30.0));

            let wt = kw * wn * wd * wa * wc;
            sum += sc * wt;
            w_sum += wt;
        }
    }

    var out_rgb = select(center_c.xyz, sum / w_sum, w_sum > 1e-5);
    if mode == 2u {
        out_rgb *= center_a.xyz;
    }
    dst_rad[idx] = vec4<f32>(out_rgb, center_c.w);
}
"#;
