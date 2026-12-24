#[cfg(all(feature = "engine3d", target_os = "linux", not(target_arch = "wasm32")))]
use std::ffi::CStr;

#[cfg(all(feature = "engine3d", target_os = "linux", not(target_arch = "wasm32")))]
const NGX_DEVICE_EXTENSIONS: &[&CStr] = &[
    c"VK_NVX_binary_import",
    c"VK_NVX_image_view_handle",
    c"VK_KHR_buffer_device_address",
    c"VK_KHR_push_descriptor",
];

#[cfg(all(feature = "engine3d", target_os = "linux", not(target_arch = "wasm32")))]
fn try_open_vulkan_with_ngx(
    adapter: &wgpu::Adapter,
    desc: &wgpu::DeviceDescriptor<'_>,
) -> Option<Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError>> {
    let info = adapter.get_info();
    if info.backend != wgpu::Backend::Vulkan || info.vendor != 0x10de {
        return None;
    }
    let hal_open = unsafe {
        let hal_adapter = adapter.as_hal::<wgpu::hal::api::Vulkan>()?;
        let caps = hal_adapter.physical_device_capabilities();
        let mut to_add: Vec<&'static CStr> = Vec::new();
        for &ext in NGX_DEVICE_EXTENSIONS {
            if caps.supports_extension(ext) {
                to_add.push(ext);
            }
        }
        if to_add.is_empty() {
            return None;
        }
        hal_adapter.open_with_callback(
            desc.required_features,
            &desc.memory_hints,
            Some(Box::new(move |args| {
                for ext in &to_add {
                    if !args.extensions.contains(ext) {
                        args.extensions.push(*ext);
                    }
                }
            })),
        )
    };
    let open_dev = match hal_open {
        Ok(d) => d,
        Err(e) => {
            log::warn!("gpu: open_with_callback (NGX extensions) failed: {e}; fallback to standard request_device");
            return None;
        }
    };
    Some(unsafe { adapter.create_device_from_hal::<wgpu::hal::api::Vulkan>(open_dev, desc) })
}

pub async fn request_device_for_adapter(
    adapter: &wgpu::Adapter,
    desc: &wgpu::DeviceDescriptor<'_>,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    #[cfg(all(feature = "engine3d", target_os = "linux", not(target_arch = "wasm32")))]
    if let Some(Ok(pair)) = try_open_vulkan_with_ngx(adapter, desc) {
        return Ok(pair);
    }
    adapter.request_device(desc).await
}
