pub const WGSL_DENOISE: &str = r#"
struct DenoiseUniform {
    dims: vec4<u32>,
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_dn: DenoiseUniform;
@group(0) @binding(1) var<storage, read> src_rad: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read> aov_albedo: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read> aov_normal_depth: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> dst_rad: array<vec2<u32>>;
@group(0) @binding(5) var<storage, read> aov_motion_var: array<vec2<u32>>;

fn pack_f16x4(v: vec4<f32>) -> vec2<u32> {
    return vec2<u32>(pack2x16float(v.xy), pack2x16float(v.zw));
}

fn unpack_f16x4(p: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(p.x), unpack2x16float(p.y));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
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
    let center_c = unpack_f16x4(src_rad[idx]);
    let center_a = unpack_f16x4(aov_albedo[idx]);

    if mode == 0u {
        dst_rad[idx] = pack_f16x4(center_c);
        return;
    }

    let center_nd = aov_normal_depth[idx];
    let center_n = center_nd.xyz;
    let center_d = center_nd.w;

    if center_d > 5e4 {
        let sky_rgb = select(center_c.xyz, center_c.xyz * center_a.xyz, mode == 2u);
        dst_rad[idx] = pack_f16x4(vec4<f32>(sky_rgb, center_c.w));
        return;
    }

    let is_svgf = u_dn.params.w > 0.5;
    let kernel = array<f32, 2>(1.0, 0.5);
    var center_rgb = center_c.xyz;

    if is_svgf && step_size <= 1 {
        var nb_c: array<vec3<f32>, 9>;
        var nb_nd: array<vec4<f32>, 9>;
        var nb_min = vec3<f32>(1e6);
        var nb_max = vec3<f32>(-1e6);
        var nb_sum = vec3<f32>(0.0);
        var nb_cnt = 0.0;
        let d_tol = select(max(center_d * 0.035, 0.035), max(center_d * 0.025, 0.025), center_c.w < 4.0);
        let n_tol = select(0.76, 0.42, center_c.w < 4.0);
        var sp_l1 = 0.0;
        var sp_l2 = 0.0;

        var k_i = 0u;
        for (var oy = -1; oy <= 1; oy += 1) {
            for (var ox = -1; ox <= 1; ox += 1) {
                let nx = clamp(i32(gid.x) + ox, 0, i32(w) - 1);
                let ny = clamp(i32(gid.y) + oy, 0, i32(h) - 1);
                let n_idx = u32(ny) * w + u32(nx);
                let nc = select(unpack_f16x4(src_rad[n_idx]).xyz, center_rgb, ox == 0 && oy == 0);
                let n_nd = select(aov_normal_depth[n_idx], center_nd, ox == 0 && oy == 0);
                nb_c[k_i] = nc;
                nb_nd[k_i] = n_nd;
                if (ox == 0 || oy == 0) {
                    let nl = luma(nc);
                    sp_l1 += nl;
                    sp_l2 += nl * nl;
                }
                if !(ox == 0 && oy == 0) && dot(center_n, n_nd.xyz) > n_tol && abs(center_d - n_nd.w) < d_tol {
                    nb_min = min(nb_min, nc);
                    nb_max = max(nb_max, nc);
                    nb_sum += nc;
                    nb_cnt += 1.0;
                }
                k_i += 1u;
            }
        }
        if nb_cnt >= 2.0 {
            let nb_mean = nb_sum / nb_cnt;
            let c_l = luma(center_rgb);
            let max_l = luma(nb_max);
            let min_l = luma(nb_min);
            if c_l > max_l * 1.25 + 0.08 || c_l < min_l * 0.55 - 0.03 {
                let clipped = clamp(center_rgb, nb_min, nb_max);
                let blend_mean = select(0.25, 0.65, center_c.w < 3.0);
                center_rgb = mix(clipped, nb_mean, blend_mean);
            } else {
                center_rgb = clamp(center_rgb, nb_min * 0.85, nb_max * 1.15 + vec3<f32>(0.05));
            }
        }
        nb_c[4] = center_rgb;
        let center_l = luma(center_rgb);
        let mv = unpack_f16x4(aov_motion_var[idx]);
        let temp_var = max(mv.w - mv.z * mv.z, 0.0);
        let sp_mean = sp_l1 * 0.2;
        let sp_var = max(sp_l2 * 0.2 - sp_mean * sp_mean, 0.0);
        let var_est = select(max(sp_var, temp_var), temp_var, center_c.w >= 4.0);
        let disocc_boost = mix(1.9, 1.0, clamp((center_c.w - 1.0) / 3.0, 0.0, 1.0));
        let phi_c = max(u_dn.params.x * sqrt(var_est + 0.018), 0.38) * disocc_boost;
        let phi_d = max(u_dn.params.z, 0.02);
        let relax_n = center_c.w < 4.0;
        let d_denom = max(center_d * phi_d, 0.06);

        var sum = vec3<f32>(0.0);
        var w_sum = 0.0;
        var j_i = 0u;
        for (var dy = -1; dy <= 1; dy += 1) {
            for (var dx = -1; dx <= 1; dx += 1) {
                let sc_raw = nb_c[j_i];
                let snd = nb_nd[j_i];
                let kw = kernel[abs(dx)] * kernel[abs(dy)];
                let nd = max(dot(center_n, snd.xyz), 0.0);
                let nd2 = nd * nd;
                let nd4 = nd2 * nd2;
                let nd8 = nd4 * nd4;
                let nd16 = nd8 * nd8;
                let wn = select(nd16, select(nd8, nd4, center_c.w < 2.5), relax_n);
                let dz = abs(center_d - snd.w) / d_denom;
                let wd = exp(-dz * dz);
                let sc_raw_l = luma(sc_raw);
                let sc = select(
                    sc_raw,
                    min(sc_raw, center_rgb * 2.0 + vec3<f32>(0.22)),
                    sc_raw_l > center_l * 2.2 + 0.25,
                );
                let dl = abs(center_l - luma(sc)) / max(phi_c, 1e-4);
                let wc = exp(-min(dl * dl, 30.0));
                let wt = kw * wn * wd * wc;
                sum += sc * wt;
                w_sum += wt;
                j_i += 1u;
            }
        }
        var out_rgb = select(center_rgb, sum / w_sum, w_sum > 1e-5);
        if mode == 2u {
            out_rgb *= center_a.xyz;
        }
        dst_rad[idx] = pack_f16x4(vec4<f32>(out_rgb, center_c.w));
        return;
    }

    let center_l = luma(center_rgb);
    var var_est = 0.0;
    if is_svgf {
        let mv = unpack_f16x4(aov_motion_var[idx]);
        var_est = max(mv.w - mv.z * mv.z, 0.0);
    }
    let disocc_boost = mix(1.9, 1.0, clamp((center_c.w - 1.0) / 3.0, 0.0, 1.0));
    let phi_floor = select(0.28, 0.38, step_size <= 2);
    let phi_c = select(
        max(u_dn.params.x / sqrt(max(center_c.w, 1.0)), 0.05),
        max(u_dn.params.x * sqrt(var_est + 0.018), phi_floor) * disocc_boost,
        is_svgf,
    );
    let phi_n = max(u_dn.params.y, 1.0);
    let phi_d = max(u_dn.params.z, 0.02);

    var sum = vec3<f32>(0.0);
    var w_sum = 0.0;
    let relax_n = is_svgf && center_c.w < 4.0;

    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            let sx = clamp(i32(gid.x) + dx * step_size, 0, i32(w) - 1);
            let sy = clamp(i32(gid.y) + dy * step_size, 0, i32(h) - 1);
            let s_idx = u32(sy) * w + u32(sx);

            let sc_raw = select(unpack_f16x4(src_rad[s_idx]).xyz, center_rgb, dx == 0 && dy == 0);
            let snd = aov_normal_depth[s_idx];

            let kw = kernel[abs(dx)] * kernel[abs(dy)];
            let nd = max(dot(center_n, snd.xyz), 0.0);
            let nd2 = nd * nd;
            let nd4 = nd2 * nd2;
            let nd8 = nd4 * nd4;
            let nd16 = nd8 * nd8;
            let wn = select(nd16, select(nd8, nd4, center_c.w < 2.5), relax_n);
            let d_denom = max(center_d * phi_d * f32(step_size), 0.06 * f32(step_size));
            let dz = abs(center_d - snd.w) / d_denom;
            let wd = exp(-dz * dz);
            var wa = 1.0;
            if !is_svgf {
                let da = length(center_a.xyz - unpack_f16x4(aov_albedo[s_idx]).xyz);
                wa = exp(-da * da * 18.0);
            }
            let sc_raw_l = luma(sc_raw);
            let sc = select(
                sc_raw,
                min(sc_raw, center_rgb * 2.0 + vec3<f32>(0.22)),
                is_svgf && step_size <= 1 && sc_raw_l > center_l * 2.2 + 0.25,
            );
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

    var out_rgb = select(center_rgb, sum / w_sum, w_sum > 1e-5);
    if mode == 2u {
        out_rgb *= center_a.xyz;
    }
    dst_rad[idx] = pack_f16x4(vec4<f32>(out_rgb, center_c.w));
}
"#;
