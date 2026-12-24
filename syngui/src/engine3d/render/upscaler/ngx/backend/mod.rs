use ash::vk;
use super::ffi::{
    app_data_dir, discover_ngx_search_dirs, ngx_succeeded, to_utf32_nul, NgxFeatureCommonInfo,
    NgxHandle, NgxLibrary, NgxLoggingInfo, NgxParameter, NgxPathListInfo, NgxResourceVk,
    NVSDK_NGX_DLSS_DENOISE_MODE_DL_UNIFIED, NVSDK_NGX_DLSS_DEPTH_TYPE_HARDWARE,
    NVSDK_NGX_DLSS_FLAG_AUTO_EXPOSURE, NVSDK_NGX_DLSS_FLAG_IS_HDR,
    NVSDK_NGX_DLSS_FLAG_MV_LOW_RES, NVSDK_NGX_DLSS_ROUGHNESS_MODE_PACKED,
    NVSDK_NGX_ENGINE_TYPE_CUSTOM, NVSDK_NGX_FEATURE_RAY_RECONSTRUCTION,
    NVSDK_NGX_FEATURE_SUPER_SAMPLING, NVSDK_NGX_PERF_QUALITY_BALANCED,
    NVSDK_NGX_PERF_QUALITY_DLAA, NVSDK_NGX_PERF_QUALITY_MAX_PERF,
    NVSDK_NGX_PERF_QUALITY_MAX_QUALITY, NVSDK_NGX_PERF_QUALITY_ULTRA_PERFORMANCE,
    NVSDK_NGX_VERSION_API,
};
use std::ffi::c_void;
use std::sync::OnceLock;

const SYNGUI_PROJECT_ID: &std::ffi::CStr = c"7b5f3d1e-9a42-4c88-b610-3e9c5a2d8f04";
const SYNGUI_ENGINE_VERSION: &std::ffi::CStr = c"0.1.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NgxFeatureKind {
    SuperResolution,
    RayReconstruction,
}

struct ActiveFeature {
    kind: NgxFeatureKind,
    render_dims: (u32, u32),
    display_dims: (u32, u32),
    perf_quality: i32,
    handle: *mut NgxHandle,
}

unsafe impl Send for ActiveFeature {}

pub struct NgxEvalResources<'a> {
    pub color: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub depth: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub motion: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub diffuse_albedo: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub specular_albedo: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub normals_roughness: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub output: (&'a wgpu::Texture, &'a wgpu::TextureView, vk::Format),
    pub render_dims: (u32, u32),
    pub display_dims: (u32, u32),
    pub jitter_px: [f32; 2],
    pub reset: bool,
    pub frame_delta_ms: f32,
    pub world_to_view: [f32; 16],
    pub view_to_clip: [f32; 16],
}

pub struct NgxBackend {
    lib: &'static NgxLibrary,
    ash_device: ash::Device,
    raw_device: vk::Device,
    params: *mut NgxParameter,
    sr_supported: bool,
    rr_supported: bool,
    feature: Option<ActiveFeature>,
}

unsafe impl Send for NgxBackend {}

static NGX_PROBED_LOG: OnceLock<()> = OnceLock::new();

fn perf_quality_for_ratio(render_w: u32, display_w: u32) -> i32 {
    let ratio = render_w as f32 / display_w.max(1) as f32;
    if ratio >= 0.99 {
        NVSDK_NGX_PERF_QUALITY_DLAA
    } else if ratio >= 0.64 {
        NVSDK_NGX_PERF_QUALITY_MAX_QUALITY
    } else if ratio >= 0.56 {
        NVSDK_NGX_PERF_QUALITY_BALANCED
    } else if ratio >= 0.45 {
        NVSDK_NGX_PERF_QUALITY_MAX_PERF
    } else {
        NVSDK_NGX_PERF_QUALITY_ULTRA_PERFORMANCE
    }
}

fn vk_handles_from_texture(
    tex: &wgpu::Texture,
    view: &wgpu::TextureView,
    format: vk::Format,
    width: u32,
    height: u32,
    read_write: bool,
) -> Option<NgxResourceVk> {
    let raw_image = unsafe { tex.as_hal::<wgpu::hal::api::Vulkan>()?.raw_handle() };
    let raw_view = unsafe { view.as_hal::<wgpu::hal::api::Vulkan>()?.raw_handle() };
    Some(NgxResourceVk::image_view(
        raw_view,
        raw_image,
        format,
        width,
        height,
        read_write,
    ))
}

impl NgxBackend {
    pub fn try_init(device: &wgpu::Device) -> Option<Self> {
        let lib = NgxLibrary::global()?;
        let (raw_instance, raw_pd, ash_device, raw_device, gipa, gdpa) = unsafe {
            let hal = device.as_hal::<wgpu::hal::api::Vulkan>()?;
            let exts = hal.enabled_device_extensions();
            let has_nvx = exts.contains(&c"VK_NVX_binary_import")
                && exts.contains(&c"VK_NVX_image_view_handle");
            if !has_nvx {
                log::info!("engine3d: NGX skipped (VK_NVX_binary_import/image_view_handle absent)");
                return None;
            }
            let shared = hal.shared_instance();
            let entry = shared.entry();
            let raw_inst = shared.raw_instance().handle();
            let raw_pd = hal.raw_physical_device();
            let ash_dev = hal.raw_device().clone();
            let raw_dev = ash_dev.handle();
            let gipa = entry.static_fn().get_instance_proc_addr as *const c_void;
            let gdpa = shared.raw_instance().fp_v1_0().get_device_proc_addr as *const c_void;
            (raw_inst, raw_pd, ash_dev, raw_dev, gipa, gdpa)
        };

        let app_dir = app_data_dir();
        let app_dir_w = to_utf32_nul(&app_dir.to_string_lossy());
        let search_dirs = discover_ngx_search_dirs();
        let search_w: Vec<Vec<u32>> = search_dirs
            .iter()
            .map(|p| to_utf32_nul(&p.to_string_lossy()))
            .collect();
        let search_ptrs: Vec<*const u32> = search_w.iter().map(|v| v.as_ptr()).collect();

        let common_info = NgxFeatureCommonInfo {
            path_list_info: NgxPathListInfo {
                path: if search_ptrs.is_empty() {
                    std::ptr::null()
                } else {
                    search_ptrs.as_ptr()
                },
                length: search_ptrs.len() as u32,
            },
            internal_data: std::ptr::null_mut(),
            logging_info: NgxLoggingInfo {
                logging_callback: None,
                minimum_logging_level: 0,
                disable_other_logging_sinks: false,
            },
        };

        let init_res = unsafe {
            (lib.init_project_id_ext)(
                SYNGUI_PROJECT_ID.as_ptr(),
                NVSDK_NGX_ENGINE_TYPE_CUSTOM,
                SYNGUI_ENGINE_VERSION.as_ptr(),
                app_dir_w.as_ptr(),
                raw_instance,
                raw_pd,
                raw_device,
                gipa,
                gdpa,
                NVSDK_NGX_VERSION_API,
                &common_info,
            )
        };
        if !ngx_succeeded(init_res) {
            log::warn!("engine3d: NGX Init_ProjectID_Ext failed: 0x{init_res:08x}");
            return None;
        }

        let mut cap_params: *mut NgxParameter = std::ptr::null_mut();
        let cap_res = unsafe { (lib.get_capability_parameters)(&mut cap_params) };
        let mut sr_supported = false;
        let mut rr_supported = false;
        if ngx_succeeded(cap_res) && !cap_params.is_null() {
            unsafe {
                let p = &*cap_params;
                sr_supported = p.get_i(c"SuperSampling.Available").unwrap_or(0) != 0;
                rr_supported = p
                    .get_i(c"SuperSamplingDenoising.Available")
                    .or_else(|| p.get_i(c"RayReconstruction.Available"))
                    .unwrap_or(1)
                    != 0;
                (lib.destroy_parameters)(cap_params);
            }
        }

        let mut params: *mut NgxParameter = std::ptr::null_mut();
        let alloc_res = unsafe { (lib.allocate_parameters)(&mut params) };
        if !ngx_succeeded(alloc_res) || params.is_null() {
            unsafe {
                let mut ref_cnt = 0u32;
                (lib.shutdown1)(raw_device, &mut ref_cnt);
            }
            return None;
        }

        NGX_PROBED_LOG.get_or_init(|| {
            log::info!(
                "engine3d: native NVIDIA NGX Vulkan initialized (DLSS SR={}, DLSS RR probe={})",
                sr_supported,
                rr_supported
            );
        });

        Some(Self {
            lib,
            ash_device,
            raw_device,
            params,
            sr_supported,
            rr_supported,
            feature: None,
        })
    }

    pub fn sr_supported(&self) -> bool {
        self.sr_supported
    }

    pub fn rr_supported(&self) -> bool {
        self.rr_supported
    }

    pub fn active_kind(&self) -> Option<NgxFeatureKind> {
        self.feature.as_ref().map(|f| f.kind)
    }

    fn release_current(&mut self, device: &wgpu::Device) {
        if let Some(f) = self.feature.take() {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            unsafe {
                (self.lib.release_feature)(f.handle);
            }
        }
    }

    pub fn ensure_feature(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        kind: NgxFeatureKind,
        render_dims: (u32, u32),
        display_dims: (u32, u32),
    ) -> bool {
        let perf_quality = perf_quality_for_ratio(render_dims.0, display_dims.0);
        if let Some(cur) = &self.feature {
            if cur.kind == kind
                && cur.render_dims == render_dims
                && cur.display_dims == display_dims
                && cur.perf_quality == perf_quality
            {
                return true;
            }
        }
        self.release_current(device);

        let flags = NVSDK_NGX_DLSS_FLAG_IS_HDR
            | NVSDK_NGX_DLSS_FLAG_MV_LOW_RES
            | NVSDK_NGX_DLSS_FLAG_AUTO_EXPOSURE;

        unsafe {
            let p = &mut *self.params;
            p.reset();
            p.set_ui(c"CreationNodeMask", 1);
            p.set_ui(c"VisibilityNodeMask", 1);
            p.set_ui(c"Width", render_dims.0);
            p.set_ui(c"Height", render_dims.1);
            p.set_ui(c"OutWidth", display_dims.0);
            p.set_ui(c"OutHeight", display_dims.1);
            p.set_i(c"PerfQualityValue", perf_quality);
            p.set_i(c"DLSS.Feature.Create.Flags", flags);
            p.set_i(c"DLSS.Enable.Output.Subrects", 0);
            if kind == NgxFeatureKind::RayReconstruction {
                p.set_i(c"DLSS.Denoise.Mode", NVSDK_NGX_DLSS_DENOISE_MODE_DL_UNIFIED);
                p.set_i(
                    c"DLSS.Roughness.Mode",
                    NVSDK_NGX_DLSS_ROUGHNESS_MODE_PACKED,
                );
                p.set_i(c"DLSS.Use.HW.Depth", NVSDK_NGX_DLSS_DEPTH_TYPE_HARDWARE);
            }
        }

        let feature_id = match kind {
            NgxFeatureKind::SuperResolution => NVSDK_NGX_FEATURE_SUPER_SAMPLING,
            NgxFeatureKind::RayReconstruction => NVSDK_NGX_FEATURE_RAY_RECONSTRUCTION,
        };

        let mut init_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("e3d_ngx_create"),
        });
        let mut handle: *mut NgxHandle = std::ptr::null_mut();
        let create_res = unsafe {
            init_enc.as_hal_mut::<wgpu::hal::api::Vulkan, _, _>(|opt_enc| {
                let Some(hal_enc) = opt_enc else {
                    return 0xBAD0_0002u32;
                };
                (self.lib.create_feature1)(
                    self.raw_device,
                    hal_enc.raw_handle(),
                    feature_id,
                    self.params,
                    &mut handle,
                )
            })
        };

        if !ngx_succeeded(create_res) || handle.is_null() {
            log::warn!(
                "engine3d: NGX CreateFeature1({kind:?}, {}x{} -> {}x{}) failed: 0x{create_res:08x}",
                render_dims.0,
                render_dims.1,
                display_dims.0,
                display_dims.1
            );
            match kind {
                NgxFeatureKind::SuperResolution => self.sr_supported = false,
                NgxFeatureKind::RayReconstruction => self.rr_supported = false,
            }
            return false;
        }

        queue.submit(std::iter::once(init_enc.finish()));
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        log::info!(
            "engine3d: NGX feature active: {:?} ({}x{} -> {}x{}, pq={})",
            kind,
            render_dims.0,
            render_dims.1,
            display_dims.0,
            display_dims.1,
            perf_quality
        );

        self.feature = Some(ActiveFeature {
            kind,
            render_dims,
            display_dims,
            perf_quality,
            handle,
        });
        true
    }

    pub fn evaluate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        res: &NgxEvalResources<'_>,
    ) -> bool {
        let Some(active) = &self.feature else {
            return false;
        };
        let (rw, rh) = res.render_dims;
        let (dw, dh) = res.display_dims;

        let Some(mut r_color) =
            vk_handles_from_texture(res.color.0, res.color.1, res.color.2, rw, rh, false)
        else {
            return false;
        };
        let Some(mut r_depth) =
            vk_handles_from_texture(res.depth.0, res.depth.1, res.depth.2, rw, rh, false)
        else {
            return false;
        };
        let Some(mut r_mv) =
            vk_handles_from_texture(res.motion.0, res.motion.1, res.motion.2, rw, rh, false)
        else {
            return false;
        };
        let Some(mut r_out) =
            vk_handles_from_texture(res.output.0, res.output.1, res.output.2, dw, dh, true)
        else {
            return false;
        };
        let Some(mut r_diff) = vk_handles_from_texture(
            res.diffuse_albedo.0,
            res.diffuse_albedo.1,
            res.diffuse_albedo.2,
            rw,
            rh,
            false,
        ) else {
            return false;
        };
        let Some(mut r_spec) = vk_handles_from_texture(
            res.specular_albedo.0,
            res.specular_albedo.1,
            res.specular_albedo.2,
            rw,
            rh,
            false,
        ) else {
            return false;
        };
        let Some(mut r_norm) = vk_handles_from_texture(
            res.normals_roughness.0,
            res.normals_roughness.1,
            res.normals_roughness.2,
            rw,
            rh,
            false,
        ) else {
            return false;
        };

        let mut world_to_view = res.world_to_view;
        let mut view_to_clip = res.view_to_clip;

        let tex_transitions = [
            wgpu::TextureTransition {
                texture: res.color.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.depth.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.motion.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.diffuse_albedo.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.specular_albedo.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.normals_roughness.0,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: res.output.0,
                selector: None,
                state: wgpu::TextureUses::STORAGE_READ_WRITE,
            },
        ];
        encoder.transition_resources(std::iter::empty(), tex_transitions.into_iter());

        unsafe {
            let p = &mut *self.params;
            p.reset();
            p.set_ptr(c"Color", (&mut r_color as *mut NgxResourceVk).cast());
            p.set_ptr(c"Output", (&mut r_out as *mut NgxResourceVk).cast());
            p.set_ptr(c"Depth", (&mut r_depth as *mut NgxResourceVk).cast());
            p.set_ptr(c"MotionVectors", (&mut r_mv as *mut NgxResourceVk).cast());
            p.set_f(c"Jitter.Offset.X", res.jitter_px[0]);
            p.set_f(c"Jitter.Offset.Y", res.jitter_px[1]);
            p.set_f(c"MV.Scale.X", 1.0);
            p.set_f(c"MV.Scale.Y", 1.0);
            p.set_i(c"Reset", if res.reset { 1 } else { 0 });
            p.set_ui(c"DLSS.Render.Subrect.Dimensions.Width", rw);
            p.set_ui(c"DLSS.Render.Subrect.Dimensions.Height", rh);
            p.set_f(c"DLSS.Pre.Exposure", 1.0);
            p.set_f(c"DLSS.Exposure.Scale", 1.0);
            p.set_f(c"FrameTimeDeltaInMsec", res.frame_delta_ms.max(0.5));
            p.set_ui(c"DLSS.Input.Color.Subrect.Base.X", 0);
            p.set_ui(c"DLSS.Input.Color.Subrect.Base.Y", 0);
            p.set_ui(c"DLSS.Input.Depth.Subrect.Base.X", 0);
            p.set_ui(c"DLSS.Input.Depth.Subrect.Base.Y", 0);
            p.set_ui(c"DLSS.Input.MV.Subrect.Base.X", 0);
            p.set_ui(c"DLSS.Input.MV.Subrect.Base.Y", 0);
            p.set_ui(c"DLSS.Output.Subrect.Base.X", 0);
            p.set_ui(c"DLSS.Output.Subrect.Base.Y", 0);

            if active.kind == NgxFeatureKind::RayReconstruction {
                p.set_ptr(
                    c"DLSS.Input.DiffuseAlbedo",
                    (&mut r_diff as *mut NgxResourceVk).cast(),
                );
                p.set_ptr(
                    c"DLSS.Input.SpecularAlbedo",
                    (&mut r_spec as *mut NgxResourceVk).cast(),
                );
                p.set_ptr(
                    c"GBuffer.Normals",
                    (&mut r_norm as *mut NgxResourceVk).cast(),
                );
                p.set_ptr(
                    c"WorldToViewMatrix",
                    world_to_view.as_mut_ptr().cast::<c_void>(),
                );
                p.set_ptr(
                    c"ViewToClipMatrix",
                    view_to_clip.as_mut_ptr().cast::<c_void>(),
                );
                p.set_ui(c"DLSS.Input.DiffuseAlbedo.Subrect.Base.X", 0);
                p.set_ui(c"DLSS.Input.DiffuseAlbedo.Subrect.Base.Y", 0);
                p.set_ui(c"DLSS.Input.SpecularAlbedo.Subrect.Base.X", 0);
                p.set_ui(c"DLSS.Input.SpecularAlbedo.Subrect.Base.Y", 0);
                p.set_ui(c"DLSS.Input.Normals.Subrect.Base.X", 0);
                p.set_ui(c"DLSS.Input.Normals.Subrect.Base.Y", 0);
            }
        }

        let pre_enc = std::mem::replace(
            encoder,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("e3d_post_ngx"),
            }),
        );
        let mut ngx_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("e3d_ngx_eval"),
        });

        let eval_res = unsafe {
            ngx_enc.as_hal_mut::<wgpu::hal::api::Vulkan, _, _>(|opt_enc| {
                let Some(hal_enc) = opt_enc else {
                    return 0xBAD0_0002u32;
                };
                let cmd = hal_enc.raw_handle();
                let r = (self.lib.evaluate_feature)(
                    cmd,
                    active.handle,
                    self.params,
                    std::ptr::null(),
                );
                if ngx_succeeded(r) {
                    let barrier = vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
                        )
                        .old_layout(vk::ImageLayout::GENERAL)
                        .new_layout(vk::ImageLayout::GENERAL)
                        .image(r_out.resource.image_view_info.image)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        });
                    self.ash_device.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::DependencyFlags::empty(),
                        &[],
                        &[],
                        &[barrier],
                    );
                }
                r
            })
        };

        if !ngx_succeeded(eval_res) {
            queue.submit(std::iter::once(pre_enc.finish()));
            log::warn!("engine3d: NGX EvaluateFeature failed: 0x{eval_res:08x}");
            return false;
        }
        queue.submit([pre_enc.finish(), ngx_enc.finish()]);
        true
    }
}

impl Drop for NgxBackend {
    fn drop(&mut self) {
        unsafe {
            let _ = self.ash_device.device_wait_idle();
            if let Some(f) = self.feature.take() {
                (self.lib.release_feature)(f.handle);
            }
            if !self.params.is_null() {
                (self.lib.destroy_parameters)(self.params);
            }
            let mut ref_cnt = 0u32;
            (self.lib.shutdown1)(self.raw_device, &mut ref_cnt);
        }
    }
}
