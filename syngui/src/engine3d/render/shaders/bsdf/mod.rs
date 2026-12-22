pub const WGSL_OPENPBR_BSDF: &str = r#"
fn fresnel_dielectric(cos_theta_i: f32, eta_i: f32, eta_t: f32) -> f32 {
    let ci = clamp(cos_theta_i, -1.0, 1.0);
    let sin2_i = max(0.0, 1.0 - ci * ci);
    let eta = eta_i / eta_t;
    let sin2_t = eta * eta * sin2_i;
    if sin2_t >= 1.0 {
        return 1.0;
    }
    let ct = sqrt(max(0.0, 1.0 - sin2_t));
    let r_par = ((eta_t * abs(ci)) - (eta_i * ct)) / max((eta_t * abs(ci)) + (eta_i * ct), 1e-6);
    let r_perp = ((eta_i * abs(ci)) - (eta_t * ct)) / max((eta_i * abs(ci)) + (eta_t * ct), 1e-6);
    return 0.5 * (r_par * r_par + r_perp * r_perp);
}

fn fresnel_conductor(cos_t: f32, eta: vec3<f32>, k: vec3<f32>) -> vec3<f32> {
    let c = clamp(cos_t, 0.0, 1.0);
    let c2 = c * c;
    let s2 = 1.0 - c2;
    let eta2 = eta * eta;
    let k2 = k * k;
    let t0 = eta2 - k2 - vec3<f32>(s2);
    let a2_plus_b2 = sqrt(max(t0 * t0 + 4.0 * eta2 * k2, vec3<f32>(1e-8)));
    let a = sqrt(max(0.5 * (a2_plus_b2 + t0), vec3<f32>(0.0)));
    let t1 = a2_plus_b2 + vec3<f32>(c2);
    let t2 = 2.0 * a * c;
    let rs = (t1 - t2) / max(t1 + t2, vec3<f32>(1e-6));
    let t3 = c2 * a2_plus_b2 + vec3<f32>(s2 * s2);
    let t4 = t2 * s2;
    let rp = rs * (t3 - t4) / max(t3 + t4, vec3<f32>(1e-6));
    return 0.5 * (rp + rs);
}

fn thin_film_iridescence(cos_theta: f32, thickness_nm: f32, film_ior: f32) -> vec3<f32> {
    let sin2_t = max(0.0, 1.0 - cos_theta * cos_theta) / max(film_ior * film_ior, 1.0);
    let cos_film = sqrt(max(0.0, 1.0 - sin2_t));
    let opd = 2.0 * film_ior * thickness_nm * cos_film;
    let wl = vec3<f32>(630.0, 532.0, 467.0);
    let phase = TAU * opd / wl + vec3<f32>(PI);
    return 0.5 + 0.5 * cos(phase);
}

fn ggx_d(ndoth: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = ndoth * ndoth * (a2 - 1.0) + 1.0;
    return a2 / max(PI * d * d, 1e-7);
}

fn ggx_g1(ndotv: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let denom = ndotv + sqrt(a2 + (1.0 - a2) * ndotv * ndotv);
    return (2.0 * ndotv) / max(denom, 1e-6);
}

fn ggx_multiscatter_comp(f0: vec3<f32>, alpha: f32) -> vec3<f32> {
    let ess = clamp(1.0 - 0.28 * alpha + 0.06 * alpha * alpha, 0.55, 1.0);
    return vec3<f32>(1.0) + f0 * ((1.0 / ess) - 1.0);
}

fn sample_ggx_vndf(ve: vec3<f32>, alpha: f32, u: vec2<f32>) -> vec3<f32> {
    let vh = normalize(vec3<f32>(alpha * ve.x, alpha * ve.y, ve.z));
    let lensq = vh.x * vh.x + vh.y * vh.y;
    let t1 = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-vh.y, vh.x, 0.0) / sqrt(lensq), lensq > 1e-7);
    let t2 = cross(vh, t1);
    let r = sqrt(clamp(u.x, 0.0, 0.99999));
    let phi = TAU * u.y;
    let t1_p = r * cos(phi);
    var t2_p = r * sin(phi);
    let s = 0.5 * (1.0 + vh.z);
    t2_p = (1.0 - s) * sqrt(max(0.0, 1.0 - t1_p * t1_p)) + s * t2_p;
    let nh = t1_p * t1 + t2_p * t2 + sqrt(max(0.0, 1.0 - t1_p * t1_p - t2_p * t2_p)) * vh;
    return normalize(vec3<f32>(alpha * nh.x, alpha * nh.y, max(0.0, nh.z)));
}

fn sample_cosine_hemisphere(u: vec2<f32>) -> vec3<f32> {
    let r = sqrt(clamp(u.x, 0.0, 0.99999));
    let phi = TAU * u.y;
    return vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(0.0, 1.0 - u.x)));
}

fn cauchy_ior(base_ior: f32, abbe: f32, channel: u32) -> f32 {
    if abbe <= 1.0 {
        return base_ior;
    }
    let dn = (base_ior - 1.0) / abbe;
    if channel == 0u {
        return max(1.01, base_ior - dn * 0.65);
    } else if channel == 2u {
        return base_ior + dn * 1.05;
    }
    return base_ior;
}

fn eval_openpbr_bsdf(
    mat: Material,
    n: vec3<f32>,
    wo: vec3<f32>,
    wi: vec3<f32>,
) -> vec3<f32> {
    let ndotv = dot(n, wo);
    let ndotl = dot(n, wi);
    if ndotv <= 1e-4 || ndotl <= 1e-4 {
        return vec3<f32>(0.0);
    }
    let h = normalize(wo + wi);
    let ndoth = max(dot(n, h), 1e-5);
    let vdoth = max(dot(wo, h), 1e-5);

    let base_col = mat.base_color_metallic.xyz;
    let metallic = mat.base_color_metallic.w;
    let rough = max(mat.roughness_ior_trans_abbe.x, 0.008);
    let alpha = rough * rough;
    let ior = mat.roughness_ior_trans_abbe.y;
    let trans = mat.roughness_ior_trans_abbe.z;

    let f0_diel = pow((ior - 1.0) / (ior + 1.0), 2.0);
    var f_spec: vec3<f32>;
    if metallic > 0.5 && mat.conductor_eta_flag.w > 0.5 {
        f_spec = fresnel_conductor(vdoth, mat.conductor_eta_flag.xyz, mat.conductor_k_aniso.xyz);
    } else {
        let f0 = mix(vec3<f32>(f0_diel), base_col, metallic);
        f_spec = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdoth, 5.0);
    }

    if mat.thin_film_params.x > 0.01 {
        let iri = thin_film_iridescence(vdoth, mat.thin_film_params.y, mat.thin_film_params.z);
        f_spec = mix(f_spec, f_spec * (0.5 + iri), mat.thin_film_params.x);
    }

    let d = ggx_d(ndoth, alpha);
    let g = ggx_g1(ndotv, alpha) * ggx_g1(ndotl, alpha);
    let ms = ggx_multiscatter_comp(f_spec, alpha);
    let spec = (d * g * f_spec * ms) / max(4.0 * ndotv * ndotl, 1e-5);

    let kd = (vec3<f32>(1.0) - f_spec) * (1.0 - metallic) * (1.0 - trans);
    var diff = kd * base_col * INV_PI;

    let sheen_w = mat.sheen_color_weight.w;
    if sheen_w > 0.01 {
        let sr = max(mat.clearcoat_params.w, 0.05);
        let inv_r = 1.0 / sr;
        let sin_h = sqrt(max(0.0, 1.0 - ndoth * ndoth));
        let d_charlie = (2.0 + inv_r) * pow(sin_h, inv_r) / TAU;
        diff += mat.sheen_color_weight.xyz * sheen_w * d_charlie * 0.25;
    }

    var total = diff + spec;
    let cc_w = mat.clearcoat_params.x;
    if cc_w > 0.01 {
        let cc_alpha = max(mat.clearcoat_params.y * mat.clearcoat_params.y, 0.001);
        let cc_f = fresnel_dielectric(vdoth, 1.0, mat.clearcoat_params.z);
        let cc_d = ggx_d(ndoth, cc_alpha);
        let cc_g = ggx_g1(ndotv, cc_alpha) * ggx_g1(ndotl, cc_alpha);
        let cc_spec = (cc_d * cc_g * cc_f) / max(4.0 * ndotv * ndotl, 1e-5);
        total = total * (1.0 - cc_w * cc_f) + vec3<f32>(cc_w * cc_spec);
    }

    return total;
}

struct BsdfSample {
    wi: vec3<f32>,
    weight: vec3<f32>,
    pdf: f32,
    is_delta: bool,
    entered_medium: bool,
};

fn sample_openpbr_bsdf(
    mat: Material,
    n: vec3<f32>,
    wo: vec3<f32>,
    front_face: bool,
    hero_channel: u32,
    seed: ptr<function, u32>,
) -> BsdfSample {
    var out: BsdfSample;
    out.wi = n;
    out.weight = vec3<f32>(0.0);
    out.pdf = 1.0;
    out.is_delta = false;
    out.entered_medium = false;

    let base_col = mat.base_color_metallic.xyz;
    let metallic = mat.base_color_metallic.w;
    let rough = max(mat.roughness_ior_trans_abbe.x, 0.005);
    let alpha = rough * rough;
    let base_ior = mat.roughness_ior_trans_abbe.y;
    let trans = mat.roughness_ior_trans_abbe.z;
    let abbe = mat.roughness_ior_trans_abbe.w;
    let cc_w = mat.clearcoat_params.x;
    let sss_w = mat.subsurface_radius_weight.w;

    let onb = make_onb(n);
    let wo_local = vec3<f32>(dot(wo, onb[0]), dot(wo, onb[1]), max(dot(wo, onb[2]), 1e-4));

    if cc_w > 0.01 {
        let cc_f = fresnel_dielectric(wo_local.z, 1.0, mat.clearcoat_params.z) * cc_w;
        if rand_f32(seed) < cc_f {
            let cc_alpha = max(mat.clearcoat_params.y * mat.clearcoat_params.y, 0.001);
            let h_l = sample_ggx_vndf(wo_local, cc_alpha, vec2<f32>(rand_f32(seed), rand_f32(seed)));
            let wi_l = reflect(-wo_local, h_l);
            if wi_l.z > 1e-4 {
                out.wi = normalize(onb * wi_l);
                out.weight = vec3<f32>(ggx_g1(wi_l.z, cc_alpha));
                out.pdf = 1.0;
                out.is_delta = cc_alpha < 0.01;
                return out;
            }
        }
    }

    if trans > 0.01 && metallic < 0.5 {
        let ior = cauchy_ior(base_ior, abbe, hero_channel);
        let eta_i = select(ior, 1.0, front_face);
        let eta_t = select(1.0, ior, front_face);
        let h_l = select(
            sample_ggx_vndf(wo_local, alpha, vec2<f32>(rand_f32(seed), rand_f32(seed))),
            vec3<f32>(0.0, 0.0, 1.0),
            rough < 0.015,
        );
        let h = normalize(onb * h_l);
        let cos_i = max(dot(wo, h), 0.0);
        var f = fresnel_dielectric(cos_i, eta_i, eta_t);
        var tint = vec3<f32>(1.0);
        if mat.thin_film_params.x > 0.01 {
            let iri = thin_film_iridescence(cos_i, mat.thin_film_params.y, mat.thin_film_params.z);
            tint = mix(vec3<f32>(1.0), 0.45 + iri, mat.thin_film_params.x);
        }
        if rand_f32(seed) < f {
            let wi = reflect(-wo, h);
            out.wi = normalize(wi);
            out.weight = tint;
            out.is_delta = rough < 0.03;
            return out;
        } else {
            let eta = eta_i / eta_t;
            let wi = refract(-wo, h, eta);
            if length(wi) < 1e-4 {
                out.wi = normalize(reflect(-wo, h));
                out.weight = tint;
                out.is_delta = true;
                return out;
            }
            out.wi = normalize(wi);
            out.weight = mix(vec3<f32>(1.0), base_col, 0.15) * tint;
            out.is_delta = rough < 0.03;
            out.entered_medium = front_face;
            return out;
        }
    }

    let f0_diel = pow((base_ior - 1.0) / (base_ior + 1.0), 2.0);
    let f0 = mix(vec3<f32>(f0_diel), base_col, metallic);
    let p_spec = clamp(mix(f0_diel + 0.15, 1.0, metallic), 0.1, 1.0);

    if rand_f32(seed) < p_spec {
        let h_l = sample_ggx_vndf(wo_local, alpha, vec2<f32>(rand_f32(seed), rand_f32(seed)));
        let wi_l = reflect(-wo_local, h_l);
        if wi_l.z <= 1e-4 {
            return out;
        }
        let vdoth = max(dot(wo_local, h_l), 1e-5);
        var f_val: vec3<f32>;
        if metallic > 0.5 && mat.conductor_eta_flag.w > 0.5 {
            f_val = fresnel_conductor(vdoth, mat.conductor_eta_flag.xyz, mat.conductor_k_aniso.xyz);
        } else {
            f_val = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdoth, 5.0);
        }
        if mat.thin_film_params.x > 0.01 {
            let iri = thin_film_iridescence(vdoth, mat.thin_film_params.y, mat.thin_film_params.z);
            f_val = mix(f_val, f_val * (0.5 + iri), mat.thin_film_params.x);
        }
        let g1_l = ggx_g1(wi_l.z, alpha);
        let ms = ggx_multiscatter_comp(f_val, alpha);
        out.wi = normalize(onb * wi_l);
        out.weight = (f_val * g1_l * ms) / p_spec;
        out.pdf = p_spec;
        out.is_delta = rough < 0.025;
        return out;
    }

    if sss_w > 0.01 && rand_f32(seed) < sss_w {
        let u1 = rand_f32(seed);
        let u2 = rand_f32(seed);
        let dir_l = sample_cosine_hemisphere(vec2<f32>(u1, u2));
        out.wi = normalize(onb * vec3<f32>(dir_l.x, dir_l.y, -dir_l.z));
        out.weight = base_col / max(1.0 - p_spec, 0.05);
        out.entered_medium = true;
        return out;
    }

    let u = vec2<f32>(rand_f32(seed), rand_f32(seed));
    let wi_l = sample_cosine_hemisphere(u);
    out.wi = normalize(onb * wi_l);
    let kd = (vec3<f32>(1.0) - f0) * (1.0 - metallic);
    out.weight = (kd * base_col) / max(1.0 - p_spec, 0.05);
    out.pdf = (1.0 - p_spec) * wi_l.z * INV_PI;
    return out;
}
"#;
