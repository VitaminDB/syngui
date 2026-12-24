use crate::engine3d::geometry::{Blas, GpuTriangle, MeshLibrary};
use crate::engine3d::math::Aabb;

struct HwMeshBlas {
    blas: wgpu::Blas,
    size_desc: wgpu::BlasTriangleGeometrySizeDescriptor,
    first_vertex: u32,
    tri_count: u32,
    dirty: bool,
}

pub struct HwRtScene {
    pub enabled: bool,
    pub rt_pos_buf: wgpu::Buffer,
    blases: Vec<Option<HwMeshBlas>>,
    pub tlas: Option<wgpu::Tlas>,
    tlas_cap: u32,
    pub tlas_dirty: bool,
}

fn create_rt_pos_buf(device: &wgpu::Device, min_bytes: u64, hw_rt: bool) -> wgpu::Buffer {
    let lim = device.limits();
    let max_bind = (lim.max_storage_buffer_binding_size as u64).min(lim.max_buffer_size) & !15;
    let aligned = ((min_bytes.max(256) + 255) & !255).min(max_bind);
    let cap = if aligned >= 4 * 1024 * 1024 {
        ((aligned.saturating_add(aligned / 8) + 65535) & !65535).min(max_bind) & !15
    } else {
        aligned.next_power_of_two().min(max_bind) & !15
    };
    let mut usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    if hw_rt {
        usage |= wgpu::BufferUsages::BLAS_INPUT;
    }
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("e3d_hw_rt_pos"),
        size: cap.max(256),
        usage,
        mapped_at_creation: false,
    })
}

fn mat4_to_row_major_3x4(cols: [[f32; 4]; 4]) -> [f32; 12] {
    [
        cols[0][0], cols[1][0], cols[2][0], cols[3][0],
        cols[0][1], cols[1][1], cols[2][1], cols[3][1],
        cols[0][2], cols[1][2], cols[2][2], cols[3][2],
    ]
}

fn create_tlas(device: &wgpu::Device, max_instances: u32) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("e3d_hw_tlas"),
        max_instances: max_instances.max(16),
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

impl HwRtScene {
    pub fn new(device: &wgpu::Device) -> Self {
        let enabled = device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        let rt_pos_buf = create_rt_pos_buf(device, 4096, enabled);
        let tlas_cap = if enabled { 1024 } else { 0 };
        let tlas = if enabled {
            Some(create_tlas(device, tlas_cap))
        } else {
            None
        };
        Self {
            enabled,
            rt_pos_buf,
            blases: Vec::new(),
            tlas,
            tlas_cap,
            tlas_dirty: enabled,
        }
    }

    pub fn invalidate(&mut self) {
        self.blases.clear();
        if let Some(tlas) = &mut self.tlas {
            let n = tlas.get().len();
            if let Some(slice) = tlas.get_mut_slice(0..n) {
                for slot in slice.iter_mut() {
                    *slot = None;
                }
            }
            self.tlas_dirty = true;
        }
    }

    pub fn mark_blas_dirty(&mut self, mesh_idx: usize) {
        if !self.enabled {
            return;
        }
        if let Some(Some(b)) = self.blases.get_mut(mesh_idx) {
            b.dirty = true;
            self.tlas_dirty = true;
        }
    }

    pub fn sync_partial_mesh(
        &mut self,
        queue: &wgpu::Queue,
        mesh_idx: usize,
        tri_offset: u32,
        triangles: &[GpuTriangle],
    ) {
        if !self.enabled || triangles.is_empty() {
            return;
        }
        let mut verts: Vec<[f32; 4]> = Vec::with_capacity(triangles.len() * 3);
        for t in triangles {
            verts.push([t.v0[0], t.v0[1], t.v0[2], 1.0]);
            verts.push([t.v1[0], t.v1[1], t.v1[2], 1.0]);
            verts.push([t.v2[0], t.v2[1], t.v2[2], 1.0]);
        }
        let byte_off = (tri_offset as u64) * 3 * 16;
        if byte_off + (verts.len() as u64 * 16) <= self.rt_pos_buf.size() {
            queue.write_buffer(&self.rt_pos_buf, byte_off, bytemuck::cast_slice(&verts));
            self.mark_blas_dirty(mesh_idx);
        }
    }

    pub fn sync_meshes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &MeshLibrary,
        blas_cache: &[(u64, Blas)],
        blas_offsets: &[(u32, u32, Aabb)],
        all_tris: &[GpuTriangle],
        alpha_meshes: &[bool],
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let mut verts: Vec<[f32; 4]> = Vec::with_capacity(all_tris.len().max(1) * 3);
        for t in all_tris {
            verts.push([t.v0[0], t.v0[1], t.v0[2], 1.0]);
            verts.push([t.v1[0], t.v1[1], t.v1[2], 1.0]);
            verts.push([t.v2[0], t.v2[1], t.v2[2], 1.0]);
        }
        if verts.is_empty() {
            verts.push([0.0; 4]);
        }
        let bytes = bytemuck::cast_slice(&verts);
        let needed = bytes.len() as u64;
        let max_bind = (device.limits().max_storage_buffer_binding_size as u64) & !15;
        let clamped = needed.min(max_bind);
        let mut rebind = false;
        if self.rt_pos_buf.size() < clamped {
            self.rt_pos_buf = create_rt_pos_buf(device, clamped, true);
            rebind = true;
        }
        queue.write_buffer(&self.rt_pos_buf, 0, &bytes[..clamped as usize]);

        self.blases.clear();
        self.blases.reserve(meshes.meshes.len());
        for (i, mesh) in meshes.meshes.iter().enumerate() {
            let tri_count = blas_cache
                .get(i)
                .map(|(_, b)| b.triangles.len() as u32)
                .unwrap_or(0);
            let tri_off = blas_offsets.get(i).map(|o| o.1).unwrap_or(0);
            if tri_count == 0 {
                self.blases.push(None);
                continue;
            }
            let is_cutout = alpha_meshes.get(i).copied().unwrap_or(false);
            let geom_flags = if is_cutout {
                wgpu::AccelerationStructureGeometryFlags::empty()
            } else {
                wgpu::AccelerationStructureGeometryFlags::OPAQUE
            };
            let size_desc = wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count: tri_count * 3,
                index_format: None,
                index_count: None,
                flags: geom_flags,
            };
            let is_skinned = mesh.skin.is_some();
            let flags = if is_skinned {
                wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD
            } else {
                wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
            };
            let blas = device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("e3d_hw_blas"),
                    flags,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size_desc.clone()],
                },
            );
            self.blases.push(Some(HwMeshBlas {
                blas,
                size_desc,
                first_vertex: tri_off * 3,
                tri_count,
                dirty: true,
            }));
        }
        self.tlas_dirty = true;
        rebind
    }

    pub fn sync_instances(
        &mut self,
        device: &wgpu::Device,
        inst_specs: &[(usize, [[f32; 4]; 4], u32, u8)],
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let mut rebind = false;
        let needed = inst_specs.len() as u32;
        if needed > self.tlas_cap || self.tlas.is_none() {
            self.tlas_cap = needed.max(256).next_power_of_two();
            self.tlas = Some(create_tlas(device, self.tlas_cap));
            rebind = true;
        }
        let Some(tlas) = &mut self.tlas else {
            return rebind;
        };
        let cap = tlas.get().len();
        if let Some(slice) = tlas.get_mut_slice(0..cap) {
            for (slot_idx, slot) in slice.iter_mut().enumerate() {
                if let Some(&(mesh_idx, model_cols, custom_id, mask)) = inst_specs.get(slot_idx) {
                    if let Some(Some(mb)) = self.blases.get(mesh_idx) {
                        *slot = Some(wgpu::TlasInstance::new(
                            &mb.blas,
                            mat4_to_row_major_3x4(model_cols),
                            custom_id & 0x00FF_FFFF,
                            mask,
                        ));
                    } else {
                        *slot = None;
                    }
                } else {
                    *slot = None;
                }
            }
        }
        self.tlas_dirty = true;
        rebind
    }

    pub fn encode_builds(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.enabled {
            return;
        }
        let mut entries: Vec<wgpu::BlasBuildEntry<'_>> = Vec::new();
        for mb in self.blases.iter().flatten() {
            if mb.dirty && mb.tri_count > 0 {
                entries.push(wgpu::BlasBuildEntry {
                    blas: &mb.blas,
                    geometry: wgpu::BlasGeometries::TriangleGeometries(vec![
                        wgpu::BlasTriangleGeometry {
                            size: &mb.size_desc,
                            vertex_buffer: &self.rt_pos_buf,
                            first_vertex: mb.first_vertex,
                            vertex_stride: 16,
                            index_buffer: None,
                            first_index: None,
                            transform_buffer: None,
                            transform_buffer_offset: None,
                        },
                    ]),
                });
            }
        }
        let build_tlas = self.tlas_dirty || !entries.is_empty();
        if entries.is_empty() && !build_tlas {
            return;
        }
        if let Some(tlas) = &self.tlas {
            let tlas_iter = if build_tlas { Some(tlas) } else { None };
            encoder.build_acceleration_structures(entries.iter(), tlas_iter);
        }
        for mb in self.blases.iter_mut().flatten() {
            mb.dirty = false;
        }
        self.tlas_dirty = false;
    }
}
