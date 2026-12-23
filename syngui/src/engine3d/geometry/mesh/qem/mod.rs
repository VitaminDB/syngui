pub mod clean;
pub mod collapse;
pub mod math;

use crate::engine3d::geometry::mesh::{Mesh3D, Vertex3D};
use crate::engine3d::math::{Vec2, Vec3};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct DecimateOptions {
    pub weld_vertices: bool,
    pub weld_dist_frac: f32,
    pub protect_uv_seams: bool,
    pub allow_seam_collapse: bool,
    pub preserve_sharp_edges: bool,
    pub clean_non_manifold: bool,
    pub fill_small_holes: bool,
    pub max_hole_edges: usize,
    pub keep_largest_component: bool,
    pub remove_small_components: bool,
    pub min_component_ratio: f32,
    pub remove_contact_shadow_plate: bool,
    pub shadow_skirt_height_frac: f32,
    pub shadow_skirt_width_ratio: f32,
}

impl Default for DecimateOptions {
    fn default() -> Self {
        Self {
            weld_vertices: true,
            weld_dist_frac: 1e-5,
            protect_uv_seams: true,
            allow_seam_collapse: true,
            preserve_sharp_edges: true,
            clean_non_manifold: true,
            fill_small_holes: true,
            max_hole_edges: 64,
            keep_largest_component: true,
            remove_small_components: false,
            min_component_ratio: 0.015,
            remove_contact_shadow_plate: false,
            shadow_skirt_height_frac: 0.028,
            shadow_skirt_width_ratio: 1.15,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DecimateStageStats {
    pub vertices: usize,
    pub triangles: usize,
    pub connected_components: usize,
    pub open_edges: usize,
    pub non_manifold_edges: usize,
    pub smsh_bytes: usize,
    pub vram_geo_blas_bytes: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DecimateReport {
    pub before: DecimateStageStats,
    pub after: DecimateStageStats,
    pub elapsed_ms: f64,
    pub cancelled: bool,
}

pub fn decimate_watertight(mesh: &Mesh3D, target_tris: usize) -> Mesh3D {
    let opts = DecimateOptions {
        weld_vertices: true,
        weld_dist_frac: 1e-5,
        protect_uv_seams: true,
        allow_seam_collapse: true,
        preserve_sharp_edges: false,
        clean_non_manifold: true,
        fill_small_holes: true,
        max_hole_edges: 64,
        keep_largest_component: false,
        remove_small_components: false,
        min_component_ratio: 0.0,
        remove_contact_shadow_plate: false,
        shadow_skirt_height_frac: 0.028,
        shadow_skirt_width_ratio: 1.15,
    };
    decimate_with_options(mesh, target_tris, &opts, None, None)
}

pub fn decimate_with_options(
    mesh: &Mesh3D,
    target_tris: usize,
    opts: &DecimateOptions,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> Mesh3D {
    decimate_with_report(mesh, target_tris, opts, cancel, progress).0
}

pub fn decimate_with_report(
    mesh: &Mesh3D,
    target_tris: usize,
    opts: &DecimateOptions,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(f32)>,
) -> (Mesh3D, DecimateReport) {
    let t0 = Instant::now();
    let in_tris = mesh.indices.len() / 3;
    if mesh.vertices.is_empty() || in_tris == 0 {
        let stats = clean::compute_stage_stats(mesh);
        return (
            mesh.clone(),
            DecimateReport {
                before: stats,
                after: stats,
                elapsed_ms: 0.0,
                cancelled: false,
            },
        );
    }

    if let Some(cb) = progress {
        cb(0.02);
    }
    let before = if in_tris <= 600_000 {
        clean::compute_stage_stats(mesh)
    } else {
        DecimateStageStats {
            vertices: mesh.vertices.len(),
            triangles: in_tris,
            connected_components: 0,
            open_edges: 0,
            non_manifold_edges: 0,
            smsh_bytes: 24
                + mesh.vertices.len() * std::mem::size_of::<Vertex3D>()
                + mesh.indices.len() * 4,
            vram_geo_blas_bytes: mesh.vertices.len() * std::mem::size_of::<Vertex3D>()
                + mesh.indices.len() * 4
                + in_tris * 240,
        }
    };

    let initial_weld = if opts.weld_vertices {
        if target_tris == usize::MAX {
            opts.weld_dist_frac.max(1e-5)
        } else {
            1e-5
        }
    } else {
        0.0
    };

    let (mut v_pos, mut tris, ext) = clean::weld_positions_per_loop_uv(mesh, initial_weld);
    if let Some(cb) = progress {
        cb(0.08);
    }

    if opts.clean_non_manifold {
        clean::clean_non_manifold_edges(&mut v_pos, &mut tris, 2);
    }
    if opts.remove_contact_shadow_plate {
        clean::strip_bottom_shadow_skirt(
            &v_pos,
            &mut tris,
            opts.shadow_skirt_height_frac,
            opts.shadow_skirt_width_ratio,
        );
    }
    if opts.keep_largest_component || opts.remove_small_components {
        clean::filter_components(
            &v_pos,
            &mut tris,
            opts.keep_largest_component,
            opts.min_component_ratio,
        );
    }
    if opts.fill_small_holes && opts.max_hole_edges >= 3 {
        clean::fill_small_boundary_holes(&mut v_pos, &mut tris, opts.max_hole_edges);
    }
    if let Some(cb) = progress {
        cb(0.16);
    }

    let (mut v_pos, mut tris) = clean::compact_alive_mesh(v_pos, tris);

    if target_tris < usize::MAX {
        let max_pre_frac = opts.weld_dist_frac.clamp(0.002, 0.008);
        if collapse::run_fast_manifold_precollapse(
            &mut v_pos,
            &mut tris,
            target_tris,
            ext,
            max_pre_frac,
            opts.protect_uv_seams,
            opts.allow_seam_collapse,
            cancel,
            progress,
        ) {
            return (
                mesh.clone(),
                DecimateReport {
                    before,
                    after: before,
                    elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                    cancelled: true,
                },
            );
        }

        let (mut v_pos_c, mut tris_c) = clean::compact_alive_mesh(v_pos, tris);
        if opts.clean_non_manifold {
            clean::clean_non_manifold_edges(&mut v_pos_c, &mut tris_c, 1);
        }
        if opts.fill_small_holes && opts.max_hole_edges >= 3 {
            clean::fill_small_boundary_holes(&mut v_pos_c, &mut tris_c, opts.max_hole_edges);
        }

        if collapse::run_qem_collapse(
            &mut v_pos_c,
            &mut tris_c,
            target_tris,
            ext,
            opts,
            cancel,
            progress,
        ) {
            return (
                mesh.clone(),
                DecimateReport {
                    before,
                    after: before,
                    elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
                    cancelled: true,
                },
            );
        }

        v_pos = v_pos_c;
        tris = tris_c;

        if opts.clean_non_manifold {
            clean::clean_non_manifold_edges(&mut v_pos, &mut tris, 2);
        }
        if opts.keep_largest_component || opts.remove_small_components {
            clean::filter_components(&v_pos, &mut tris, false, 0.005);
        }
        if opts.fill_small_holes && opts.max_hole_edges >= 3 {
            let max_h = opts.max_hole_edges.max(128);
            clean::fill_small_boundary_holes(&mut v_pos, &mut tris, max_h);
            clean::fill_small_boundary_holes(&mut v_pos, &mut tris, max_h);
        }
        if opts.clean_non_manifold {
            clean::clean_non_manifold_edges(&mut v_pos, &mut tris, 2);
        }
    }

    let alive_est = tris.iter().filter(|t| t.alive).count();
    let mut out_verts: Vec<Vertex3D> = Vec::with_capacity(alive_est);
    let mut out_indices: Vec<u32> = Vec::with_capacity(alive_est * 3);
    let mut out_dedup: HashMap<(u32, i32, i32), u32> = HashMap::with_capacity(alive_est);

    for t in &tris {
        if !t.alive {
            continue;
        }
        let mut tri_idx = [0u32; 3];
        for k in 0..3 {
            let vid = t.v[k];
            let uv = t.uv[k];
            let key = (
                vid,
                (uv[0] * 16384.0).round() as i32,
                (uv[1] * 16384.0).round() as i32,
            );
            let idx = *out_dedup.entry(key).or_insert_with(|| {
                let id = out_verts.len() as u32;
                let p = v_pos[vid as usize];
                out_verts.push(Vertex3D::new(
                    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32),
                    Vec3::Y,
                    Vec2::new(uv[0], uv[1]),
                ));
                id
            });
            tri_idx[k] = idx;
        }
        if tri_idx[0] != tri_idx[1] && tri_idx[1] != tri_idx[2] && tri_idx[0] != tri_idx[2] {
            out_indices.extend_from_slice(&tri_idx);
        }
    }

    let mut out = Mesh3D::from_raw(out_verts, out_indices);
    out.recompute_normals();
    out.recompute_tangents();
    let after = clean::compute_stage_stats(&out);
    if let Some(cb) = progress {
        cb(1.0);
    }
    let report = DecimateReport {
        before,
        after,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        cancelled: false,
    };
    (out, report)
}
