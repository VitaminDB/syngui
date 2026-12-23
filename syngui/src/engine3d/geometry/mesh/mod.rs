pub mod qem;

pub use qem::{
    decimate_watertight, decimate_with_options, decimate_with_report, DecimateOptions,
    DecimateReport, DecimateStageStats,
};

use crate::engine3d::animation::SkinWeight;
use crate::engine3d::math::{Aabb, DVec3, Mat4, Vec2, Vec3, Vec4};
use crate::engine3d::scene::graph::MeshHandle;

#[derive(Clone, Debug)]
pub struct MeshSkinData {
    pub weights: Vec<SkinWeight>,
    pub bone_matrices: Vec<Mat4>,
    pub revision: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex3D {
    pub position: [f32; 3],
    pub pad0: f32,
    pub normal: [f32; 3],
    pub pad1: f32,
    pub tangent: [f32; 4],
    pub uv: [f32; 2],
    pub pad2: [f32; 2],
}

impl Vertex3D {
    pub fn new(pos: Vec3, normal: Vec3, uv: Vec2) -> Self {
        let (t, _) = normal.orthonormal_basis();
        Self {
            position: pos.to_array(),
            pad0: 0.0,
            normal: normal.to_array(),
            pad1: 0.0,
            tangent: [t.x, t.y, t.z, 1.0],
            uv: uv.to_array(),
            pad2: [0.0, 0.0],
        }
    }

    #[inline]
    pub fn pos(&self) -> Vec3 {
        Vec3::from_array(self.position)
    }

    #[inline]
    pub fn norm(&self) -> Vec3 {
        Vec3::from_array(self.normal)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Mesh3D {
    pub vertices: Vec<Vertex3D>,
    pub indices: Vec<u32>,
    pub bounds: Aabb,
    pub revision: u64,
    pub skin: Option<MeshSkinData>,
}

impl Mesh3D {
    pub fn from_raw(vertices: Vec<Vertex3D>, indices: Vec<u32>) -> Self {
        let mut m = Self {
            vertices,
            indices,
            bounds: Aabb::EMPTY,
            revision: 1,
            skin: None,
        };
        m.recompute_bounds();
        m.recompute_tangents();
        m
    }

    pub fn attach_skin(&mut self, weights: Vec<SkinWeight>, bone_count: usize) {
        self.skin = Some(MeshSkinData {
            weights,
            bone_matrices: vec![Mat4::IDENTITY; bone_count.max(1)],
            revision: 1,
        });
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn recompute_bounds(&mut self) {
        let mut b = Aabb::EMPTY;
        for v in &self.vertices {
            b.grow_point(v.pos());
        }
        self.bounds = b;
    }

    pub fn recompute_normals(&mut self) {
        for v in &mut self.vertices {
            v.normal = [0.0, 0.0, 0.0];
        }
        for tri in self.indices.chunks_exact(3) {
            let i0 = tri[0] as usize;
            let i1 = tri[1] as usize;
            let i2 = tri[2] as usize;
            if i0 >= self.vertices.len() || i1 >= self.vertices.len() || i2 >= self.vertices.len() {
                continue;
            }
            let p0 = self.vertices[i0].pos();
            let p1 = self.vertices[i1].pos();
            let p2 = self.vertices[i2].pos();
            let n = (p1 - p0).cross(p2 - p0);
            for idx in [i0, i1, i2] {
                let cur = self.vertices[idx].norm() + n;
                self.vertices[idx].normal = cur.to_array();
            }
        }
        for v in &mut self.vertices {
            v.normal = v.norm().normalize_or(Vec3::Y).to_array();
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn recompute_tangents(&mut self) {
        let n = self.vertices.len();
        let mut tan1 = vec![Vec3::ZERO; n];
        let mut tan2 = vec![Vec3::ZERO; n];

        for tri in self.indices.chunks_exact(3) {
            let i0 = tri[0] as usize;
            let i1 = tri[1] as usize;
            let i2 = tri[2] as usize;
            if i0 >= n || i1 >= n || i2 >= n {
                continue;
            }
            let p0 = self.vertices[i0].pos();
            let p1 = self.vertices[i1].pos();
            let p2 = self.vertices[i2].pos();
            let uv0 = self.vertices[i0].uv;
            let uv1 = self.vertices[i1].uv;
            let uv2 = self.vertices[i2].uv;
            let e1 = p1 - p0;
            let e2 = p2 - p0;
            let area = e1.cross(e2).length();
            if area < 1e-10 {
                continue;
            }
            let du1 = uv1[0] - uv0[0];
            let dv1 = uv1[1] - uv0[1];
            let du2 = uv2[0] - uv0[0];
            let dv2 = uv2[1] - uv0[1];
            let denom = du1 * dv2 - du2 * dv1;
            if denom.abs() < 1e-9 {
                continue;
            }
            let r = 1.0 / denom;
            let sdir = (e1 * dv2 - e2 * dv1) * r;
            let tdir = (e2 * du1 - e1 * du2) * r;
            let s_norm = sdir.normalize_or(Vec3::X);
            let t_norm = tdir.normalize_or(Vec3::Z);
            let a0 = (p1 - p0).normalize_or(Vec3::X).dot((p2 - p0).normalize_or(Vec3::Z)).clamp(-1.0, 1.0).acos();
            let a1 = (p2 - p1).normalize_or(Vec3::X).dot((p0 - p1).normalize_or(Vec3::Z)).clamp(-1.0, 1.0).acos();
            let a2 = (p0 - p2).normalize_or(Vec3::X).dot((p1 - p2).normalize_or(Vec3::Z)).clamp(-1.0, 1.0).acos();
            let weights = [(i0, a0 * area), (i1, a1 * area), (i2, a2 * area)];
            for (idx, wt) in weights {
                tan1[idx] += s_norm * wt;
                tan2[idx] += t_norm * wt;
            }
        }

        for i in 0..n {
            let norm = self.vertices[i].norm().normalize_or(Vec3::Y);
            let t = tan1[i];
            if t.length_sq() > 1e-12 {
                let ortho = (t - norm * norm.dot(t)).normalize_or(norm.any_orthogonal());
                let w = if norm.cross(ortho).dot(tan2[i]) < 0.0 {
                    -1.0
                } else {
                    1.0
                };
                self.vertices[i].tangent = Vec4::new(ortho.x, ortho.y, ortho.z, w).to_array();
            } else {
                let (o, _) = norm.orthonormal_basis();
                self.vertices[i].tangent = [o.x, o.y, o.z, 1.0];
            }
        }
    }

    pub fn dvec3_vertices(&self) -> Vec<DVec3> {
        self.vertices.iter().map(|v| v.pos().as_dvec3()).collect()
    }

    pub fn tri_indices(&self) -> Vec<[u32; 3]> {
        self.indices
            .chunks_exact(3)
            .map(|c| [c[0], c[1], c[2]])
            .collect()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn decimate_watertight(&self, target_tris: usize) -> Mesh3D {
        qem::decimate_watertight(self, target_tris)
    }

    pub fn decimate_with_options(
        &self,
        target_tris: usize,
        opts: &DecimateOptions,
    ) -> Mesh3D {
        qem::decimate_with_options(self, target_tris, opts, None, None)
    }

    pub fn decimate_with_report(
        &self,
        target_tris: usize,
        opts: &DecimateOptions,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        progress: Option<&dyn Fn(f32)>,
    ) -> (Mesh3D, DecimateReport) {
        qem::decimate_with_report(self, target_tris, opts, cancel, progress)
    }
}

#[derive(Default)]
pub struct MeshLibrary {
    pub meshes: Vec<Mesh3D>,
    pub vertex_colors: Vec<Option<Vec<[u8; 4]>>>,
    pub revision: u64,
    pub skin_revision: u64,
}

impl MeshLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, mesh: Mesh3D) -> MeshHandle {
        let id = self.meshes.len() as u32;
        if mesh.skin.is_some() {
            self.skin_revision = self.skin_revision.wrapping_add(1);
        }
        self.meshes.push(mesh);
        self.vertex_colors.push(None);
        self.revision = self.revision.wrapping_add(1);
        MeshHandle(id)
    }

    pub fn set_vertex_colors(&mut self, handle: MeshHandle, colors: Option<Vec<[u8; 4]>>) {
        let idx = handle.0 as usize;
        if idx >= self.meshes.len() {
            return;
        }
        if self.vertex_colors.len() < self.meshes.len() {
            self.vertex_colors.resize_with(self.meshes.len(), || None);
        }
        self.vertex_colors[idx] = colors;
        self.meshes[idx].revision = self.meshes[idx].revision.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn set_skin_matrices(&mut self, handle: MeshHandle, matrices: &[Mat4]) {
        if let Some(m) = self.meshes.get_mut(handle.0 as usize) {
            if let Some(sk) = &mut m.skin {
                sk.bone_matrices.clear();
                sk.bone_matrices.extend_from_slice(matrices);
                sk.revision = sk.revision.wrapping_add(1);
                self.skin_revision = self.skin_revision.wrapping_add(1);
            }
        }
    }

    pub fn get(&self, handle: MeshHandle) -> Option<&Mesh3D> {
        self.meshes.get(handle.0 as usize)
    }

    pub fn get_mut(&mut self, handle: MeshHandle) -> Option<&mut Mesh3D> {
        self.revision = self.revision.wrapping_add(1);
        self.meshes.get_mut(handle.0 as usize)
    }
}
