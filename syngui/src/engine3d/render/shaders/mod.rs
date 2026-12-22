pub mod bsdf;
pub mod denoise;
pub mod intersect;
pub mod post;
pub mod sky_vol;
pub mod trace;

pub fn build_pathtrace_shader() -> String {
    let mut s = String::with_capacity(32768);
    s.push_str(intersect::WGSL_TYPES_AND_BVH);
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
