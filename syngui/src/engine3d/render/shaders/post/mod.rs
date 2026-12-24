pub const WGSL_POST: &str = r#"
struct PostUniform {
    dims: vec4<u32>,
    params0: vec4<f32>,
    params1: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_post: PostUniform;
@group(0) @binding(1) var<storage, read> hdr_in: array<vec2<u32>>;
@group(0) @binding(2) var out_tex: texture_storage_2d<rgba16float, write>;

fn unpack_hdr(p: vec2<u32>) -> vec3<f32> {
    return vec3<f32>(unpack2x16float(p.x), unpack2x16float(p.y).x);
}

fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

fn tonemap_agx(val: vec3<f32>) -> vec3<f32> {
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    var v = agx_mat * max(val, vec3<f32>(1e-6));
    v = clamp((log2(v) - (-12.47393)) / (4.026069 - (-12.47393)), vec3<f32>(0.0), vec3<f32>(1.0));
    v = agx_default_contrast_approx(v);
    v = agx_mat_inv * v;
    v = clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
    v = pow(v, vec3<f32>(1.28));
    let luma_p = dot(v, vec3<f32>(0.2126, 0.7152, 0.0722));
    v = clamp(mix(vec3<f32>(luma_p), v, 1.32), vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(v, vec3<f32>(2.2));
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_hdr_clamped(ix: i32, iy: i32, w: i32, h: i32) -> vec3<f32> {
    let cx = clamp(ix, 0, w - 1);
    let cy = clamp(iy, 0, h - 1);
    return unpack_hdr(hdr_in[u32(cy) * u32(w) + u32(cx)]);
}

fn hash_noise(p: vec2<u32>, frame: u32) -> f32 {
    var n = p.x * 374761393u + p.y * 668265263u + frame * 1274126177u;
    n = (n ^ (n >> 13u)) * 1274126177u;
    return f32((n ^ (n >> 16u)) & 0x00FFFFFFu) / 16777216.0 - 0.5;
}

@compute @workgroup_size(8, 8, 1)
fn cs_post(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_post.dims.x;
    let h = u_post.dims.y;
    if gid.x >= w || gid.y >= h {
        return;
    }
    let iw = i32(w);
    let ih = i32(h);
    let exposure = u_post.params0.x;
    let bloom_strength = u_post.params0.y;
    let ca_strength = u_post.params0.z;
    let vignette = u_post.params0.w;
    let noise_amt = u_post.params1.x;
    let tonemap_mode = u_post.dims.z;
    let frame = u_post.dims.w;

    let uv = (vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5)) / vec2<f32>(f32(w), f32(h));
    let from_center = uv - vec2<f32>(0.5);
    let r2 = dot(from_center, from_center);

    var col: vec3<f32>;
    if ca_strength > 1e-5 {
        let shift = from_center * ca_strength * vec2<f32>(f32(w), f32(h));
        let cr = sample_hdr_clamped(i32(f32(gid.x) + shift.x), i32(f32(gid.y) + shift.y), iw, ih).x;
        let cg = sample_hdr_clamped(i32(gid.x), i32(gid.y), iw, ih).y;
        let cb = sample_hdr_clamped(i32(f32(gid.x) - shift.x), i32(f32(gid.y) - shift.y), iw, ih).z;
        col = vec3<f32>(cr, cg, cb);
    } else {
        col = unpack_hdr(hdr_in[gid.y * w + gid.x]);
    }

    if bloom_strength > 1e-4 {
        let r0 = 4;
        let r1 = 10;
        let b0 = (
            sample_hdr_clamped(i32(gid.x) + r0, i32(gid.y), iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r0, i32(gid.y), iw, ih)
            + sample_hdr_clamped(i32(gid.x), i32(gid.y) + r0, iw, ih)
            + sample_hdr_clamped(i32(gid.x), i32(gid.y) - r0, iw, ih)
        ) * 0.25;
        let b1 = (
            sample_hdr_clamped(i32(gid.x) + r1, i32(gid.y) + r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r1, i32(gid.y) + r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) + r1, i32(gid.y) - r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r1, i32(gid.y) - r1, iw, ih)
        ) * 0.25;
        let bloom = max(b0 - vec3<f32>(0.78), vec3<f32>(0.0)) * 0.58
            + max(b1 - vec3<f32>(0.78), vec3<f32>(0.0)) * 0.42;
        col += bloom * bloom_strength * vec3<f32>(1.05, 0.99, 0.93);
    }

    let n_l = sample_hdr_clamped(i32(gid.x) - 1, i32(gid.y), iw, ih);
    let n_r = sample_hdr_clamped(i32(gid.x) + 1, i32(gid.y), iw, ih);
    let n_u = sample_hdr_clamped(i32(gid.x), i32(gid.y) - 1, iw, ih);
    let n_d = sample_hdr_clamped(i32(gid.x), i32(gid.y) + 1, iw, ih);
    let mn = min(col, min(min(n_l, n_r), min(n_u, n_d)));
    let mx = max(col, max(max(n_l, n_r), max(n_u, n_d)));
    let avg4 = (n_l + n_r + n_u + n_d) * 0.25;
    let sharp = clamp(col + (col - avg4) * 0.12, mn, mx);
    col = mix(col, sharp, 0.40);

    let eff_exposure = select(exposure, exposure * 1.36, tonemap_mode != 2u);
    col *= eff_exposure;

    if vignette > 1e-4 {
        let cos_t = 1.0 / sqrt(1.0 + r2 * 2.2 * vignette);
        let c2 = cos_t * cos_t;
        col *= c2 * c2;
    }

    if noise_amt > 1e-5 {
        let shot = sqrt(max(col, vec3<f32>(0.001))) * noise_amt;
        col += shot * hash_noise(gid.xy, frame);
    }

    var out_rgb: vec3<f32>;
    if tonemap_mode == 2u {
        out_rgb = max(col, vec3<f32>(0.0));
    } else if tonemap_mode == 1u {
        out_rgb = tonemap_aces(col);
    } else {
        out_rgb = tonemap_agx(col);
    }

    if u_post.params1.y > 0.0 {
        let split_px = i32(u_post.params1.y * f32(w));
        let dx_s = abs(i32(gid.x) - split_px);
        if dx_s <= 1 {
            out_rgb = vec3<f32>(0.32, 0.80, 1.0);
        }
    }

    textureStore(out_tex, vec2<i32>(gid.xy), vec4<f32>(out_rgb, 1.0));
}
"#;

pub const WGSL_POST_TEX: &str = r#"
struct PostUniform {
    dims: vec4<u32>,
    params0: vec4<f32>,
    params1: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u_post: PostUniform;
@group(0) @binding(1) var hdr_tex: texture_2d<f32>;
@group(0) @binding(2) var out_tex: texture_storage_2d<rgba16float, write>;

fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

fn tonemap_agx(val: vec3<f32>) -> vec3<f32> {
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    var v = agx_mat * max(val, vec3<f32>(1e-6));
    v = clamp((log2(v) - (-12.47393)) / (4.026069 - (-12.47393)), vec3<f32>(0.0), vec3<f32>(1.0));
    v = agx_default_contrast_approx(v);
    v = agx_mat_inv * v;
    v = clamp(v, vec3<f32>(0.0), vec3<f32>(1.0));
    v = pow(v, vec3<f32>(1.28));
    let luma_p = dot(v, vec3<f32>(0.2126, 0.7152, 0.0722));
    v = clamp(mix(vec3<f32>(luma_p), v, 1.32), vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(v, vec3<f32>(2.2));
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_hdr_clamped(ix: i32, iy: i32, w: i32, h: i32) -> vec3<f32> {
    let cx = clamp(ix, 0, w - 1);
    let cy = clamp(iy, 0, h - 1);
    return max(textureLoad(hdr_tex, vec2<i32>(cx, cy), 0).rgb, vec3<f32>(0.0));
}

fn hash_noise(p: vec2<u32>, frame: u32) -> f32 {
    var n = p.x * 374761393u + p.y * 668265263u + frame * 1274126177u;
    n = (n ^ (n >> 13u)) * 1274126177u;
    return f32((n ^ (n >> 16u)) & 0x00FFFFFFu) / 16777216.0 - 0.5;
}

@compute @workgroup_size(8, 8, 1)
fn cs_post_tex(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u_post.dims.x;
    let h = u_post.dims.y;
    if gid.x >= w || gid.y >= h {
        return;
    }
    let iw = i32(w);
    let ih = i32(h);
    let exposure = u_post.params0.x;
    let bloom_strength = u_post.params0.y;
    let ca_strength = u_post.params0.z;
    let vignette = u_post.params0.w;
    let noise_amt = u_post.params1.x;
    let tonemap_mode = u_post.dims.z;
    let frame = u_post.dims.w;

    let uv = (vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5)) / vec2<f32>(f32(w), f32(h));
    let from_center = uv - vec2<f32>(0.5);
    let r2 = dot(from_center, from_center);

    var col: vec3<f32>;
    if ca_strength > 1e-5 {
        let shift = from_center * ca_strength * vec2<f32>(f32(w), f32(h));
        let cr = sample_hdr_clamped(i32(f32(gid.x) + shift.x), i32(f32(gid.y) + shift.y), iw, ih).x;
        let cg = sample_hdr_clamped(i32(gid.x), i32(gid.y), iw, ih).y;
        let cb = sample_hdr_clamped(i32(f32(gid.x) - shift.x), i32(f32(gid.y) - shift.y), iw, ih).z;
        col = vec3<f32>(cr, cg, cb);
    } else {
        col = sample_hdr_clamped(i32(gid.x), i32(gid.y), iw, ih);
    }

    if bloom_strength > 1e-4 {
        let r0 = 5;
        let r1 = 12;
        let b0 = (
            sample_hdr_clamped(i32(gid.x) + r0, i32(gid.y), iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r0, i32(gid.y), iw, ih)
            + sample_hdr_clamped(i32(gid.x), i32(gid.y) + r0, iw, ih)
            + sample_hdr_clamped(i32(gid.x), i32(gid.y) - r0, iw, ih)
        ) * 0.25;
        let b1 = (
            sample_hdr_clamped(i32(gid.x) + r1, i32(gid.y) + r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r1, i32(gid.y) + r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) + r1, i32(gid.y) - r1, iw, ih)
            + sample_hdr_clamped(i32(gid.x) - r1, i32(gid.y) - r1, iw, ih)
        ) * 0.25;
        let bloom = max(b0 - vec3<f32>(0.78), vec3<f32>(0.0)) * 0.58
            + max(b1 - vec3<f32>(0.78), vec3<f32>(0.0)) * 0.42;
        col += bloom * bloom_strength * vec3<f32>(1.05, 0.99, 0.93);
    }

    let eff_exposure = select(exposure, exposure * 1.36, tonemap_mode != 2u);
    col *= eff_exposure;

    if vignette > 1e-4 {
        let cos_t = 1.0 / sqrt(1.0 + r2 * 2.2 * vignette);
        let c2 = cos_t * cos_t;
        col *= c2 * c2;
    }

    if noise_amt > 1e-5 {
        let shot = sqrt(max(col, vec3<f32>(0.001))) * noise_amt;
        col += shot * hash_noise(gid.xy, frame);
    }

    var out_rgb: vec3<f32>;
    if tonemap_mode == 2u {
        out_rgb = max(col, vec3<f32>(0.0));
    } else if tonemap_mode == 1u {
        out_rgb = tonemap_aces(col);
    } else {
        out_rgb = tonemap_agx(col);
    }

    if u_post.params1.y > 0.0 {
        let split_px = i32(u_post.params1.y * f32(w));
        let dx_s = abs(i32(gid.x) - split_px);
        if dx_s <= 1 {
            out_rgb = vec3<f32>(0.32, 0.80, 1.0);
        }
    }

    textureStore(out_tex, vec2<i32>(gid.xy), vec4<f32>(out_rgb, 1.0));
}
"#;
