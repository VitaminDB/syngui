pub mod bsdf;
pub mod denoise;
pub mod intersect;
pub mod post;
pub mod sky_vol;
pub mod trace;

pub fn build_pathtrace_shader(hw_rt: bool, hw_tmu: bool) -> String {
    let mut s = String::with_capacity(36864);
    if hw_rt {
        s.push_str(intersect::WGSL_HW_RT_PREAMBLE);
    }
    s.push_str(intersect::WGSL_TYPES_AND_BVH);
    s.push('\n');
    if hw_rt {
        s.push_str(intersect::WGSL_HW_RT_BINDING);
        s.push_str(intersect::WGSL_HW_RT_TRACE);
        s.push_str(intersect::WGSL_TRACE_DISPATCH_HW);
    } else {
        s.push_str(intersect::WGSL_TRACE_DISPATCH_SW);
    }
    s.push('\n');
    if hw_tmu {
        s.push_str(intersect::WGSL_HW_TMU_SAMPLERS);
    } else {
        s.push_str(intersect::WGSL_SW_TMU_SAMPLERS);
    }
    s.push('\n');
    s.push_str(sky_vol::WGSL_SKY_AND_VOLUME);
    s.push('\n');
    s.push_str(bsdf::WGSL_OPENPBR_BSDF);
    s.push('\n');
    s.push_str(trace::WGSL_PATHTRACE_MAIN);
    s
}

pub fn build_denoise_shader() -> &'static str {
    denoise::WGSL_DENOISE
}

pub fn build_post_shader() -> &'static str {
    post::WGSL_POST
}

pub fn build_post_tex_shader() -> &'static str {
    post::WGSL_POST_TEX
}
