pub const WGSL_BC_COMPRESS: &str = r#"
struct DownsampleParams {
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    is_normal: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

@group(0) @binding(0) var<uniform> ds_params: DownsampleParams;
@group(0) @binding(1) var<storage, read> ds_src: array<u32>;
@group(0) @binding(2) var<storage, read_write> ds_dst: array<u32>;

fn unpack_u8x4(p: u32) -> vec4<u32> {
    return vec4<u32>(p & 255u, (p >> 8u) & 255u, (p >> 16u) & 255u, (p >> 24u) & 255u);
}

fn pack_u8x4(v: vec4<u32>) -> u32 {
    return (v.x & 255u) | ((v.y & 255u) << 8u) | ((v.z & 255u) << 16u) | ((v.w & 255u) << 24u);
}

@compute @workgroup_size(8, 8, 1)
fn downsample_mip(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= ds_params.dst_w || gid.y >= ds_params.dst_h {
        return;
    }
    let sx0 = min(gid.x * 2u, ds_params.src_w - 1u);
    let sx1 = min(sx0 + 1u, ds_params.src_w - 1u);
    let sy0 = min(gid.y * 2u, ds_params.src_h - 1u);
    let sy1 = min(sy0 + 1u, ds_params.src_h - 1u);
    let p00 = unpack_u8x4(ds_src[sy0 * ds_params.src_w + sx0]);
    let p10 = unpack_u8x4(ds_src[sy0 * ds_params.src_w + sx1]);
    let p01 = unpack_u8x4(ds_src[sy1 * ds_params.src_w + sx0]);
    let p11 = unpack_u8x4(ds_src[sy1 * ds_params.src_w + sx1]);

    if ds_params.is_normal != 0u {
        let n00 = (vec3<f32>(p00.xyz) / 255.0) * 2.0 - vec3<f32>(1.0);
        let n10 = (vec3<f32>(p10.xyz) / 255.0) * 2.0 - vec3<f32>(1.0);
        let n01 = (vec3<f32>(p01.xyz) / 255.0) * 2.0 - vec3<f32>(1.0);
        let n11 = (vec3<f32>(p11.xyz) / 255.0) * 2.0 - vec3<f32>(1.0);
        var avg = n00 + n10 + n01 + n11;
        let len = length(avg);
        if len > 1e-4 {
            avg = avg / len;
        } else {
            avg = vec3<f32>(0.0, 0.0, 1.0);
        }
        avg.z = max(avg.z, 0.05);
        avg = normalize(avg);
        let enc = vec3<u32>(clamp(round((avg * 0.5 + vec3<f32>(0.5)) * 255.0), vec3<f32>(0.0), vec3<f32>(255.0)));
        ds_dst[gid.y * ds_params.dst_w + gid.x] = pack_u8x4(vec4<u32>(enc, 255u));
    } else {
        let avg = (p00 + p10 + p01 + p11 + vec4<u32>(2u)) >> vec4<u32>(2u);
        ds_dst[gid.y * ds_params.dst_w + gid.x] = pack_u8x4(avg);
    }
}

struct BcEncodeParams {
    width: u32,
    height: u32,
    blocks_x: u32,
    blocks_y: u32,
}

@group(0) @binding(0) var<uniform> bc_params: BcEncodeParams;
@group(0) @binding(1) var<storage, read> bc_src: array<u32>;
@group(0) @binding(2) var<storage, read_write> bc_out: array<vec4<u32>>;

fn encode_bc4_channel(vals: array<u32, 16>) -> vec2<u32> {
    var vmin = 255u;
    var vmax = 0u;
    for (var i = 0u; i < 16u; i = i + 1u) {
        vmin = min(vmin, vals[i]);
        vmax = max(vmax, vals[i]);
    }
    if vmax == vmin {
        return vec2<u32>(vmax | (vmin << 8u), 0u);
    }
    var w0 = vmax | (vmin << 8u);
    var w1 = 0u;
    let span = f32(vmax - vmin);
    let inv_span = 7.0 / span;
    for (var i = 0u; i < 16u; i = i + 1u) {
        let t = u32(clamp(round(f32(vmax - vals[i]) * inv_span), 0.0, 7.0));
        var idx = 0u;
        if t == 0u {
            idx = 0u;
        } else if t == 7u {
            idx = 1u;
        } else {
            idx = t + 1u;
        }
        let bit_pos = 16u + i * 3u;
        if bit_pos < 32u {
            w0 = w0 | (idx << bit_pos);
            if bit_pos + 3u > 32u {
                w1 = w1 | (idx >> (32u - bit_pos));
            }
        } else {
            w1 = w1 | (idx << (bit_pos - 32u));
        }
    }
    return vec2<u32>(w0, w1);
}

@compute @workgroup_size(8, 8, 1)
fn encode_bc5(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= bc_params.blocks_x || gid.y >= bc_params.blocks_y {
        return;
    }
    var rs: array<u32, 16>;
    var gs: array<u32, 16>;
    let bx = gid.x * 4u;
    let by = gid.y * 4u;
    for (var ty = 0u; ty < 4u; ty = ty + 1u) {
        let py = min(by + ty, bc_params.height - 1u);
        for (var tx = 0u; tx < 4u; tx = tx + 1u) {
            let px = min(bx + tx, bc_params.width - 1u);
            let p = bc_src[py * bc_params.width + px];
            let i = ty * 4u + tx;
            rs[i] = p & 255u;
            gs[i] = (p >> 8u) & 255u;
        }
    }
    let br = encode_bc4_channel(rs);
    let bg = encode_bc4_channel(gs);
    bc_out[gid.y * bc_params.blocks_x + gid.x] = vec4<u32>(br.x, br.y, bg.x, bg.y);
}

const BC7_W4: array<f32, 16> = array<f32, 16>(
    0.0, 4.0, 9.0, 13.0, 17.0, 21.0, 26.0, 30.0,
    34.0, 38.0, 43.0, 47.0, 51.0, 55.0, 60.0, 64.0
);

const BC7_W4_U: array<u32, 16> = array<u32, 16>(
    0u, 4u, 9u, 13u, 17u, 21u, 26u, 30u,
    34u, 38u, 43u, 47u, 51u, 55u, 60u, 64u
);

fn bc7_put_bits(blk: ptr<function, array<u32, 4>>, bit_pos: u32, val: u32, nbits: u32) {
    let w = bit_pos >> 5u;
    let s = bit_pos & 31u;
    (*blk)[w] = (*blk)[w] | (val << s);
    if s + nbits > 32u {
        (*blk)[w + 1u] = (*blk)[w + 1u] | (val >> (32u - s));
    }
}

@compute @workgroup_size(8, 8, 1)
fn encode_bc7(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= bc_params.blocks_x || gid.y >= bc_params.blocks_y {
        return;
    }
    var texels: array<vec4<f32>, 16>;
    var mean = vec4<f32>(0.0);
    var bmin = vec4<f32>(255.0);
    var bmax = vec4<f32>(0.0);
    let bx = gid.x * 4u;
    let by = gid.y * 4u;
    for (var ty = 0u; ty < 4u; ty = ty + 1u) {
        let py = min(by + ty, bc_params.height - 1u);
        for (var tx = 0u; tx < 4u; tx = tx + 1u) {
            let px = min(bx + tx, bc_params.width - 1u);
            let p = unpack_u8x4(bc_src[py * bc_params.width + px]);
            let c = vec4<f32>(p);
            let i = ty * 4u + tx;
            texels[i] = c;
            mean = mean + c;
            bmin = min(bmin, c);
            bmax = max(bmax, c);
        }
    }
    mean = mean * 0.0625;

    var c0 = vec4<f32>(0.0);
    var c1 = vec4<f32>(0.0);
    var c2 = vec4<f32>(0.0);
    var c3 = vec4<f32>(0.0);
    for (var i = 0u; i < 16u; i = i + 1u) {
        let d = texels[i] - mean;
        c0 = c0 + d * d.x;
        c1 = c1 + d * d.y;
        c2 = c2 + d * d.z;
        c3 = c3 + d * d.w;
    }
    var axis = bmax - bmin;
    if dot(axis, axis) < 1e-4 {
        axis = vec4<f32>(1.0, 1.0, 1.0, 0.0);
    } else {
        axis = normalize(axis);
    }
    for (var it = 0u; it < 4u; it = it + 1u) {
        let nxt = vec4<f32>(dot(c0, axis), dot(c1, axis), dot(c2, axis), dot(c3, axis));
        let l = length(nxt);
        if l > 1e-5 {
            axis = nxt / l;
        }
    }

    var tmin = 1e9;
    var tmax = -1e9;
    for (var i = 0u; i < 16u; i = i + 1u) {
        let t = dot(texels[i] - mean, axis);
        tmin = min(tmin, t);
        tmax = max(tmax, t);
    }
    var e0 = clamp(mean + axis * tmin, vec4<f32>(0.0), vec4<f32>(255.0));
    var e1 = clamp(mean + axis * tmax, vec4<f32>(0.0), vec4<f32>(255.0));

    for (var it = 0u; it < 2u; it = it + 1u) {
        let dir = e1 - e0;
        let len2 = dot(dir, dir);
        if len2 < 1e-3 {
            break;
        }
        let inv_len2 = 1.0 / len2;
        var aa = 0.0;
        var ab = 0.0;
        var bb = 0.0;
        var ra = vec4<f32>(0.0);
        var rb = vec4<f32>(0.0);
        for (var i = 0u; i < 16u; i = i + 1u) {
            let t = clamp(dot(texels[i] - e0, dir) * inv_len2, 0.0, 1.0);
            let qi = u32(clamp(round(t * 15.0), 0.0, 15.0));
            let w = BC7_W4[qi] * (1.0 / 64.0);
            let iw = 1.0 - w;
            aa = aa + iw * iw;
            ab = ab + iw * w;
            bb = bb + w * w;
            ra = ra + texels[i] * iw;
            rb = rb + texels[i] * w;
        }
        let det = aa * bb - ab * ab;
        if det > 1e-4 {
            let inv_det = 1.0 / det;
            e0 = clamp((ra * bb - rb * ab) * inv_det, vec4<f32>(0.0), vec4<f32>(255.0));
            e1 = clamp((rb * aa - ra * ab) * inv_det, vec4<f32>(0.0), vec4<f32>(255.0));
        }
    }

    var best_err = 1e30;
    var best_q0 = vec4<u32>(0u);
    var best_q1 = vec4<u32>(0u);
    var best_p0 = 0u;
    var best_p1 = 0u;
    var best_idx: array<u32, 16>;
    for (var i = 0u; i < 16u; i = i + 1u) {
        best_idx[i] = 0u;
    }

    for (var p0 = 0u; p0 < 2u; p0 = p0 + 1u) {
        let q0 = vec4<u32>(clamp(round((e0 - vec4<f32>(f32(p0))) * 0.5), vec4<f32>(0.0), vec4<f32>(127.0)));
        let r0 = q0 * 2u + vec4<u32>(p0);
        let r0f = vec4<f32>(r0);
        for (var p1 = 0u; p1 < 2u; p1 = p1 + 1u) {
            let q1 = vec4<u32>(clamp(round((e1 - vec4<f32>(f32(p1))) * 0.5), vec4<f32>(0.0), vec4<f32>(127.0)));
            let r1 = q1 * 2u + vec4<u32>(p1);
            let r1f = vec4<f32>(r1);
            let dir = r1f - r0f;
            let len2 = dot(dir, dir);
            let inv_len2 = select(0.0, 1.0 / len2, len2 > 1e-4);

            var cur_err = 0.0;
            var cur_idx: array<u32, 16>;
            for (var i = 0u; i < 16u; i = i + 1u) {
                let c = texels[i];
                let t = clamp(dot(c - r0f, dir) * inv_len2, 0.0, 1.0);
                let base_k = i32(clamp(round(t * 15.0), 0.0, 15.0));
                var bk = u32(base_k);
                var be = 1e30;
                let k_lo = max(base_k - 1, 0);
                let k_hi = min(base_k + 1, 15);
                for (var k = k_lo; k <= k_hi; k = k + 1) {
                    let w = BC7_W4_U[u32(k)];
                    let iw = 64u - w;
                    let interp = vec4<f32>((r0 * iw + r1 * w + vec4<u32>(32u)) >> vec4<u32>(6u));
                    let diff = c - interp;
                    let e = dot(diff, diff);
                    if e < be {
                        be = e;
                        bk = u32(k);
                    }
                }
                cur_err = cur_err + be;
                cur_idx[i] = bk;
            }
            if cur_err < best_err {
                best_err = cur_err;
                best_q0 = q0;
                best_q1 = q1;
                best_p0 = p0;
                best_p1 = p1;
                best_idx = cur_idx;
            }
        }
    }

    if best_idx[0] >= 8u {
        let tq = best_q0;
        best_q0 = best_q1;
        best_q1 = tq;
        let tp = best_p0;
        best_p0 = best_p1;
        best_p1 = tp;
        for (var i = 0u; i < 16u; i = i + 1u) {
            best_idx[i] = 15u - best_idx[i];
        }
    }

    var blk = array<u32, 4>(0u, 0u, 0u, 0u);
    bc7_put_bits(&blk, 0u, 64u, 7u);
    bc7_put_bits(&blk, 7u, best_q0.x, 7u);
    bc7_put_bits(&blk, 14u, best_q1.x, 7u);
    bc7_put_bits(&blk, 21u, best_q0.y, 7u);
    bc7_put_bits(&blk, 28u, best_q1.y, 7u);
    bc7_put_bits(&blk, 35u, best_q0.z, 7u);
    bc7_put_bits(&blk, 42u, best_q1.z, 7u);
    bc7_put_bits(&blk, 49u, best_q0.w, 7u);
    bc7_put_bits(&blk, 56u, best_q1.w, 7u);
    bc7_put_bits(&blk, 63u, best_p0, 1u);
    bc7_put_bits(&blk, 64u, best_p1, 1u);
    bc7_put_bits(&blk, 65u, best_idx[0] & 7u, 3u);
    for (var i = 1u; i < 16u; i = i + 1u) {
        bc7_put_bits(&blk, 68u + (i - 1u) * 4u, best_idx[i] & 15u, 4u);
    }
    bc_out[gid.y * bc_params.blocks_x + gid.x] = vec4<u32>(blk[0], blk[1], blk[2], blk[3]);
}
"#;
