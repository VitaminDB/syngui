use ash::vk;
use std::ffi::{c_char, c_int, c_uint, c_ulonglong, c_void, CString};
use std::path::PathBuf;

pub const NVSDK_NGX_VERSION_API: u32 = 0x0000_0015;
pub const NVSDK_NGX_RESULT_SUCCESS: u32 = 0x1;

pub const NVSDK_NGX_FEATURE_SUPER_SAMPLING: u32 = 1;
pub const NVSDK_NGX_FEATURE_RAY_RECONSTRUCTION: u32 = 13;

pub const NVSDK_NGX_ENGINE_TYPE_CUSTOM: u32 = 0;

pub const NVSDK_NGX_PERF_QUALITY_MAX_PERF: i32 = 0;
pub const NVSDK_NGX_PERF_QUALITY_BALANCED: i32 = 1;
pub const NVSDK_NGX_PERF_QUALITY_MAX_QUALITY: i32 = 2;
pub const NVSDK_NGX_PERF_QUALITY_ULTRA_PERFORMANCE: i32 = 3;
pub const NVSDK_NGX_PERF_QUALITY_DLAA: i32 = 5;

pub const NVSDK_NGX_DLSS_FLAG_IS_HDR: i32 = 1 << 0;
pub const NVSDK_NGX_DLSS_FLAG_MV_LOW_RES: i32 = 1 << 1;
pub const NVSDK_NGX_DLSS_FLAG_AUTO_EXPOSURE: i32 = 1 << 6;

pub const NVSDK_NGX_DLSS_DENOISE_MODE_DL_UNIFIED: i32 = 1;
pub const NVSDK_NGX_DLSS_ROUGHNESS_MODE_PACKED: i32 = 1;
pub const NVSDK_NGX_DLSS_DEPTH_TYPE_HARDWARE: i32 = 1;

pub const NVSDK_NGX_RESOURCE_VK_TYPE_IMAGEVIEW: u32 = 0;

pub fn ngx_succeeded(res: u32) -> bool {
    (res & 0xFFF0_0000) != 0xBAD0_0000
}

#[repr(C)]
pub struct NgxHandle {
    _private: [u8; 0],
}

#[repr(C)]
pub struct NgxParameterVtable {
    pub set_ull: unsafe extern "C" fn(*mut NgxParameter, *const c_char, c_ulonglong),
    pub set_f: unsafe extern "C" fn(*mut NgxParameter, *const c_char, f32),
    pub set_d: unsafe extern "C" fn(*mut NgxParameter, *const c_char, f64),
    pub set_ui: unsafe extern "C" fn(*mut NgxParameter, *const c_char, c_uint),
    pub set_i: unsafe extern "C" fn(*mut NgxParameter, *const c_char, c_int),
    pub set_d3d11: unsafe extern "C" fn(*mut NgxParameter, *const c_char, *mut c_void),
    pub set_d3d12: unsafe extern "C" fn(*mut NgxParameter, *const c_char, *mut c_void),
    pub set_void_ptr: unsafe extern "C" fn(*mut NgxParameter, *const c_char, *mut c_void),
    pub get_ull: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut c_ulonglong) -> u32,
    pub get_f: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut f32) -> u32,
    pub get_d: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut f64) -> u32,
    pub get_ui: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut c_uint) -> u32,
    pub get_i: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut c_int) -> u32,
    pub get_d3d11: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut *mut c_void) -> u32,
    pub get_d3d12: unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut *mut c_void) -> u32,
    pub get_void_ptr:
        unsafe extern "C" fn(*const NgxParameter, *const c_char, *mut *mut c_void) -> u32,
    pub reset: unsafe extern "C" fn(*mut NgxParameter),
}

#[repr(C)]
pub struct NgxParameter {
    pub vtable: *const NgxParameterVtable,
}

impl NgxParameter {
    pub unsafe fn set_ui(&mut self, key: &std::ffi::CStr, val: u32) {
        ((*self.vtable).set_ui)(self, key.as_ptr(), val);
    }

    pub unsafe fn set_i(&mut self, key: &std::ffi::CStr, val: i32) {
        ((*self.vtable).set_i)(self, key.as_ptr(), val);
    }

    pub unsafe fn set_f(&mut self, key: &std::ffi::CStr, val: f32) {
        ((*self.vtable).set_f)(self, key.as_ptr(), val);
    }

    pub unsafe fn set_ptr(&mut self, key: &std::ffi::CStr, val: *mut c_void) {
        ((*self.vtable).set_void_ptr)(self, key.as_ptr(), val);
    }

    pub unsafe fn get_i(&self, key: &std::ffi::CStr) -> Option<i32> {
        let mut v = 0i32;
        let r = ((*self.vtable).get_i)(self, key.as_ptr(), &mut v);
        ngx_succeeded(r).then_some(v)
    }

    pub unsafe fn reset(&mut self) {
        ((*self.vtable).reset)(self);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NgxImageViewInfoVk {
    pub image_view: vk::ImageView,
    pub image: vk::Image,
    pub subresource_range: vk::ImageSubresourceRange,
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NgxBufferInfoVk {
    pub buffer: vk::Buffer,
    pub size_in_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union NgxResourceUnionVk {
    pub image_view_info: NgxImageViewInfoVk,
    pub buffer_info: NgxBufferInfoVk,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NgxResourceVk {
    pub resource: NgxResourceUnionVk,
    pub resource_type: u32,
    pub read_write: bool,
}

impl NgxResourceVk {
    pub fn image_view(
        image_view: vk::ImageView,
        image: vk::Image,
        format: vk::Format,
        width: u32,
        height: u32,
        read_write: bool,
    ) -> Self {
        Self {
            resource: NgxResourceUnionVk {
                image_view_info: NgxImageViewInfoVk {
                    image_view,
                    image,
                    subresource_range: vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    format,
                    width,
                    height,
                },
            },
            resource_type: NVSDK_NGX_RESOURCE_VK_TYPE_IMAGEVIEW,
            read_write,
        }
    }
}

#[repr(C)]
pub struct NgxPathListInfo {
    pub path: *const *const u32,
    pub length: u32,
}

#[repr(C)]
pub struct NgxLoggingInfo {
    pub logging_callback: Option<unsafe extern "C" fn(*const c_char, u32, u32)>,
    pub minimum_logging_level: u32,
    pub disable_other_logging_sinks: bool,
}

#[repr(C)]
pub struct NgxFeatureCommonInfo {
    pub path_list_info: NgxPathListInfo,
    pub internal_data: *mut c_void,
    pub logging_info: NgxLoggingInfo,
}

pub type PfnInitProjectIdExt = unsafe extern "C" fn(
    project_id: *const c_char,
    engine_type: u32,
    engine_version: *const c_char,
    app_data_path: *const u32,
    instance: vk::Instance,
    physical_device: vk::PhysicalDevice,
    device: vk::Device,
    gipa: *const c_void,
    gdpa: *const c_void,
    sdk_version: u32,
    feature_info: *const NgxFeatureCommonInfo,
) -> u32;

pub type PfnShutdown1 = unsafe extern "C" fn(vk::Device, *mut u32) -> u32;
pub type PfnAllocateParameters = unsafe extern "C" fn(*mut *mut NgxParameter) -> u32;
pub type PfnGetCapabilityParameters = unsafe extern "C" fn(*mut *mut NgxParameter) -> u32;
pub type PfnDestroyParameters = unsafe extern "C" fn(*mut NgxParameter) -> u32;
pub type PfnCreateFeature1 = unsafe extern "C" fn(
    vk::Device,
    vk::CommandBuffer,
    u32,
    *mut NgxParameter,
    *mut *mut NgxHandle,
) -> u32;
pub type PfnReleaseFeature = unsafe extern "C" fn(*mut NgxHandle) -> u32;
pub type PfnEvaluateFeature = unsafe extern "C" fn(
    vk::CommandBuffer,
    *const NgxHandle,
    *const NgxParameter,
    *const c_void,
) -> u32;

use std::sync::OnceLock;

pub struct NgxLibrary {
    pub init_project_id_ext: PfnInitProjectIdExt,
    pub shutdown1: PfnShutdown1,
    pub allocate_parameters: PfnAllocateParameters,
    pub get_capability_parameters: PfnGetCapabilityParameters,
    pub destroy_parameters: PfnDestroyParameters,
    pub create_feature1: PfnCreateFeature1,
    pub release_feature: PfnReleaseFeature,
    pub evaluate_feature: PfnEvaluateFeature,
}

unsafe impl Send for NgxLibrary {}
unsafe impl Sync for NgxLibrary {}

static NGX_LIB: OnceLock<Option<NgxLibrary>> = OnceLock::new();

impl NgxLibrary {
    pub fn global() -> Option<&'static Self> {
        NGX_LIB.get_or_init(Self::load).as_ref()
    }

    fn load() -> Option<Self> {
        let candidates = [
            "/usr/lib/libnvidia-ngx.so.1",
            "/usr/lib64/libnvidia-ngx.so.1",
            "libnvidia-ngx.so.1",
            "libnvidia-ngx.so",
        ];
        let mut handle = std::ptr::null_mut();
        for path in candidates {
            let Ok(c_path) = CString::new(path) else {
                continue;
            };
            let h = unsafe {
                libc::dlopen(
                    c_path.as_ptr(),
                    libc::RTLD_NOW | libc::RTLD_LOCAL | libc::RTLD_NODELETE,
                )
            };
            if !h.is_null() {
                handle = h;
                break;
            }
        }
        if handle.is_null() {
            return None;
        }
        unsafe {
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    let ptr = libc::dlsym(handle, $name.as_ptr() as *const c_char);
                    if ptr.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, $ty>(ptr)
                }};
            }
            Some(Self {
                init_project_id_ext: load_sym!(
                    b"NVSDK_NGX_VULKAN_Init_ProjectID_Ext\0",
                    PfnInitProjectIdExt
                ),
                shutdown1: load_sym!(b"NVSDK_NGX_VULKAN_Shutdown1\0", PfnShutdown1),
                allocate_parameters: load_sym!(
                    b"NVSDK_NGX_VULKAN_AllocateParameters\0",
                    PfnAllocateParameters
                ),
                get_capability_parameters: load_sym!(
                    b"NVSDK_NGX_VULKAN_GetCapabilityParameters\0",
                    PfnGetCapabilityParameters
                ),
                destroy_parameters: load_sym!(
                    b"NVSDK_NGX_VULKAN_DestroyParameters\0",
                    PfnDestroyParameters
                ),
                create_feature1: load_sym!(
                    b"NVSDK_NGX_VULKAN_CreateFeature1\0",
                    PfnCreateFeature1
                ),
                release_feature: load_sym!(b"NVSDK_NGX_VULKAN_ReleaseFeature\0", PfnReleaseFeature),
                evaluate_feature: load_sym!(
                    b"NVSDK_NGX_VULKAN_EvaluateFeature\0",
                    PfnEvaluateFeature
                ),
            })
        }
    }
}

pub fn to_utf32_nul(s: &str) -> Vec<u32> {
    let mut out: Vec<u32> = s.chars().map(|c| c as u32).collect();
    out.push(0);
    out
}

pub fn discover_ngx_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push_existing = |p: PathBuf| {
        if p.is_dir() && !dirs.iter().any(|d| d == &p) {
            dirs.push(p);
        }
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            push_existing(parent.to_path_buf());
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        push_existing(h.join(".local/share/dlssnr/binaries"));
        push_existing(h.join(".local/share/syngui/ngx"));
    }
    push_existing(PathBuf::from("/usr/lib"));
    push_existing(PathBuf::from("/usr/lib64"));
    push_existing(PathBuf::from("/usr/local/lib"));
    push_existing(PathBuf::from(
        "/opt/nsight-graphics/latest/host/linux-desktop-nomad-x64",
    ));
    if let Ok(entries) = std::fs::read_dir("/opt/nsight-graphics") {
        for entry in entries.flatten() {
            let p = entry.path().join("host/linux-desktop-nomad-x64");
            push_existing(p);
        }
    }
    dirs
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache"))
        })
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("syngui").join("ngx");
    let _ = std::fs::create_dir_all(&dir);
    dir
}
