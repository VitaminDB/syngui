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
    let idx = gid.y * w + gid.x;
    let center_c = src_rad[idx];

    if u_dn.dims.w == 0u {
        dst_rad[idx] = center_c;
        return;
    }

    let center_n = aov_normal_depth[idx].xyz;
    let center_d = aov_normal_depth[idx].w;
    let center_a = aov_albedo[idx].xyz;
    let center_l = luma(center_c.xyz);

    let phi_c = max(u_dn.params.x / sqrt(max(center_c.w, 1.0)), 0.05);
    let phi_n = max(u_dn.params.y, 1.0);
    let phi_d = max(u_dn.params.z, 0.02);

    let kernel = array<f32, 3>(1.0, 2.0 / 3.0, 1.0 / 6.0);
    var sum = vec3<f32>(0.0);
    var w_sum = 0.0;

    for (var dy = -2; dy <= 2; dy += 1) {
        for (var dx = -2; dx <= 2; dx += 1) {
            let sx = clamp(i32(gid.x) + dx * step_size, 0, i32(w) - 1);
            let sy = clamp(i32(gid.y) + dy * step_size, 0, i32(h) - 1);
            let s_idx = u32(sy) * w + u32(sx);

            let sc = src_rad[s_idx].xyz;
            let snd = aov_normal_depth[s_idx];
            let sa = aov_albedo[s_idx].xyz;

            let kw = kernel[abs(dx)] * kernel[abs(dy)];
            let wn = pow(max(dot(center_n, snd.xyz), 0.0), phi_n);
            let dz = abs(center_d - snd.w) / max(center_d * phi_d, 1e-3);
            let wd = exp(-dz * dz);
            let da = length(center_a - sa);
            let wa = exp(-da * da * 18.0);
            let dl = abs(center_l - luma(sc)) / max(phi_c * (center_l + 0.15), 1e-4);
            let wc = exp(-dl * dl);

            let wt = kw * wn * wd * wa * wc;
            sum += sc * wt;
            w_sum += wt;
        }
    }

    let out_rgb = select(center_c.xyz, sum / w_sum, w_sum > 1e-5);
    dst_rad[idx] = vec4<f32>(out_rgb, center_c.w);
}
"#;
