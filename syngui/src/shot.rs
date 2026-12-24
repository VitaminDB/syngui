//! Снимок интерфейса без окна: дерево раскладывается и рисуется в текстуру
//! wgpu, текстура читается в PNG. Для проверки вёрстки без графического
//! сеанса и в CI (`программа --screenshot out.png`).
//!
//! ```ignore
//! syngui::shot::render_png(|| Box::new(root()), &mss, (420, 860), 2.0, "out.png")?;
//! ```
//! Контекст (`provide_context`) и сигналы программа готовит до вызова — в том
//! же потоке; `build` строит корень уже после инициализации.

use std::sync::Arc;
use std::time::Duration;

use crate::core::{Color, Point, Rect, Size};
use crate::gpu::{GpuShared, Renderer};
use crate::layout::Constraints;
use crate::mss::{cascade, parse_stylesheet_str, StyleEngine};
use crate::render::DisplayList;
use crate::widget::context::TextMeasure;
use crate::widget::{ElementTree, Widget};

/// Нарисовать список в `view` целиком. Картинки уходят в GPU по бюджету байт
/// на кадр (`UPLOAD_BYTES_PER_FRAME`), поэтому двух проходов мало, когда
/// картинок много (галерея миниатюр): проходы повторяются, пока очередь
/// загрузки не опустеет, последний рисует всё. Для своих снимков программ.
pub fn render_all(
    renderer: &mut Renderer,
    gpu: &GpuShared,
    view: &wgpu::TextureView,
    size: (u32, u32),
    list: &DisplayList,
    bg: Color,
) {
    renderer.render_to_view(gpu, view, size, list, bg);
    for _ in 0..500 {
        let pending = renderer
            .image_store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .has_pending_uploads();
        if !pending {
            break;
        }
        renderer.render_to_view(gpu, view, size, list, bg);
    }
    renderer.render_to_view(gpu, view, size, list, bg);
}

/// Дополнительные условия снимка.
pub struct ShotOptions {
    /// Сколько крутить кадры перед снимком как минимум: время на асинхронную
    /// загрузку (данные, тайлы карты). Ноль — обычные ~20 кадров.
    pub wait: Duration,
    /// Состояние окна для MSS-псевдоклассов (`:window-maximized`,
    /// `:window-focused`) — биты [`crate::mss::window_flags`].
    pub window_flags: u8,
    /// Готовность программы (вошла, загрузила данные): кадры крутятся, пока
    /// не вернёт `true`, затем ещё [`settle`](Self::settle). Вызывается на
    /// главном потоке, можно читать сигналы.
    pub ready: Option<Box<dyn Fn() -> bool>>,
    /// Пауза после готовности — догрузка того, что запрашивается следом.
    pub settle: Duration,
    /// Предел ожидания готовности: снимок делается и без неё.
    pub timeout: Duration,
    /// Серия кадров (анимация, запись GIF): больше 1 — после готовности
    /// снимается столько кадров через [`interval`](Self::interval) живого
    /// времени, а в имени файла `{n}` заменяется номером кадра (`0000`…).
    pub frames: u32,
    /// Промежуток между кадрами серии.
    pub interval: Duration,
    /// События указателя, проигрываемые после готовности перед снимком
    /// (наведение — подсказки, перетаскивание, колесо), с парой кадров после
    /// каждого. Пусто — берутся из `SYNGUI_SHOT_EVENTS` (см. [`parse_events`]).
    pub events: Vec<crate::input::Event>,
}

impl Default for ShotOptions {
    fn default() -> Self {
        Self {
            wait: Duration::ZERO,
            window_flags: 0,
            ready: None,
            settle: Duration::ZERO,
            timeout: Duration::from_secs(120),
            frames: 1,
            interval: Duration::from_millis(100),
            events: Vec::new(),
        }
    }
}

/// События для снимка из строки вида
/// `move 500 400; down 500 400; move 620 400; up 620 400; wheel 500 400 0 -120`:
/// координаты логические, `wheel x y dy dx`. Ещё: `click x y` (левая: нажать+отпустить),
/// `rclick x y` (правая: контекстное меню), `rdown`/`rup`, `dclick x y` (двойной щелчок),
/// `type ТЕКСТ` (символы в поле с фокусом).
/// Нераспознанное пропускается.
pub fn parse_events(spec: &str) -> Vec<crate::input::Event> {
    use crate::input::{Event, MouseButton};
    spec.split(';')
        .filter_map(|part| {
            // `type ТЕКСТ` — ввод символов в поле с фокусом.
            if let Some(text) = part.trim_start().strip_prefix("type ") {
                return Some(text.chars().map(Event::CharInput).collect());
            }
            let mut it = part.split_whitespace();
            let kind = it.next()?;
            let nums: Vec<f32> = it.filter_map(|n| n.parse().ok()).collect();
            let pos = Point::new(*nums.first()?, *nums.get(1)?);
            let press = |button, down: bool| if down { Event::MouseDown { button, position: pos } } else { Event::MouseUp { button, position: pos } };
            Some(match kind {
                "move" => vec![Event::MouseMove(pos)],
                "down" => vec![press(MouseButton::Left, true)],
                "up" => vec![press(MouseButton::Left, false)],
                "rdown" => vec![press(MouseButton::Right, true)],
                "rup" => vec![press(MouseButton::Right, false)],
                "click" => vec![Event::MouseMove(pos), press(MouseButton::Left, true), press(MouseButton::Left, false)],
                "rclick" => vec![Event::MouseMove(pos), press(MouseButton::Right, true), press(MouseButton::Right, false)],
                "dclick" => vec![
                    Event::MouseMove(pos),
                    press(MouseButton::Left, true),
                    press(MouseButton::Left, false),
                    Event::DoubleClick { button: MouseButton::Left, position: pos },
                    press(MouseButton::Left, false),
                ],
                "wheel" => vec![Event::MouseWheel {
                    delta: nums.get(2).copied().unwrap_or(0.0),
                    delta_x: nums.get(3).copied().unwrap_or(0.0),
                    position: pos,
                }],
                _ => return None,
            })
        })
        .flatten()
        .collect()
}

/// Нарисовать `build()` размером `size` (логические px) с масштабом `scale` в
/// PNG `out`; возвращает размер картинки в пикселях. Несколько кадров —
/// эффекты, пересборки, загрузка картинок; анимации проматываются.
pub fn render_png(
    build: impl FnOnce() -> Box<dyn Widget>,
    mss: &str,
    size: (u32, u32),
    scale: f64,
    out: &str,
) -> Result<(u32, u32), String> {
    render_png_with(build, mss, size, scale, out, ShotOptions::default())
}

/// [`render_png`] с ожиданием загрузки и состоянием окна из `opts`.
pub fn render_png_with(
    build: impl FnOnce() -> Box<dyn Widget>,
    mss: &str,
    size: (u32, u32),
    scale: f64,
    out: &str,
    opts: ShotOptions,
) -> Result<(u32, u32), String> {
    crate::signal::init_main_thread();
    crate::signal::allow_signal_reads_on_this_thread();
    let (gpu, mut renderer, format, pw, ph) = gpu_renderer(size, scale, false)?;
    let (lw, lh) = size;
    let mut tree = ElementTree::new();
    tree.text_measure = Some(renderer.font_atlas.clone() as Arc<dyn TextMeasure>);
    tree.image_store = Some(renderer.image_store.clone());
    let sheet = parse_stylesheet_str(mss).map_err(|e| format!("MSS: {e}"))?;
    // Признак тёмной темы для запасных цветов виджетов (кнопки, поля без своих правил) — как у окна:
    // `--bg` таблицы стилей, иначе системное оформление. Без него снимок тёмной программы получал
    // светлые запасные цвета: бледный текст кнопок, белые сегменты.
    let theme_bg = sheet.get_variable("--bg").and_then(|v| {
        v.as_color()
            .or_else(|| v.as_string().and_then(crate::mss::MssColor::parse))
    });
    let dark = match theme_bg {
        Some(c) => crate::theme_fallback::color_is_dark(Color::from_srgb(
            c.r,
            c.g,
            c.b,
            c.a as f32 / 255.0,
        )),
        None => crate::appearance::read_system_appearance().is_dark(),
    };
    crate::theme_fallback::set_dark_theme(dark);
    let engine = StyleEngine::new(sheet);
    crate::viewport::viewport_size().set(Size::new(lw as f32, lh as f32));
    tree.set_window_flags(opts.window_flags);
    #[cfg(feature = "map")]
    {
        renderer.ensure_tile_atlas(&gpu);
        tree.tile_atlas = renderer.tile_atlas.clone();
    }

    let widget = build();
    let element = widget.create_element();
    let root = tree.insert_with_type_id(element, None, widget.as_any().type_id());
    widget.mount(&mut tree, root);
    tree.set_root(root);

    let logical = Size::new(lw as f32, lh as f32);
    // Один кадр: пересборка, стили, эффекты, раскладка, анимация на `dt`, список рисования.
    let step = |tree: &mut ElementTree, dt: Duration| -> DisplayList {
        if let Some(store) = tree.image_store.as_ref() {
            store.lock().unwrap_or_else(|e| e.into_inner()).poll_bg();
        }
        for _ in 0..8 {
            if !tree.rebuild_if_needed(root) {
                break;
            }
            cascade::apply_styles_dirty(tree, &engine);
        }
        cascade::apply_styles_dirty(tree, &engine);
        crate::signal::drain_and_run_effects();
        crate::async_runtime::drain_main_thread_callbacks();
        tree.viewport_size = logical;
        tree.set_pixel_snap_scale(0.0);
        let constraints = Constraints::new(0.0, lw as f32, 0.0, lh as f32);
        tree.layout(root, constraints);
        if tree.rebuild_if_needed(root) {
            cascade::apply_styles_dirty(tree, &engine);
            tree.layout(root, constraints);
        }
        tree.animate(root, dt);
        let mut list = DisplayList::new();
        list.set_surface_size(logical);
        list.set_scale_factor(scale as f32);
        tree.build_display_list(root, &mut list, Rect::new(Point::zero(), logical));
        list
    };
    let mut list = DisplayList::new();
    let started = std::time::Instant::now();
    let mut ready_at: Option<std::time::Instant> = None;
    for frame in 0.. {
        list = step(&mut tree, Duration::from_millis(400));
        if ready_at.is_none() && opts.ready.as_ref().map_or(true, |r| r()) {
            ready_at = Some(std::time::Instant::now());
        }
        let settled = match ready_at {
            Some(t) => t.elapsed() >= opts.settle && started.elapsed() >= opts.wait,
            None => started.elapsed() >= opts.timeout,
        };
        // Предел: без условия готовности — прежние ~20 кадров после `wait`.
        let limit = if opts.ready.is_none() {
            opts.wait
        } else {
            opts.timeout
        };
        if frame >= 19 && started.elapsed() >= limit {
            break;
        }
        if frame >= 3 && settled {
            let loading = tree
                .image_store
                .as_ref()
                .map(|s| s.lock().unwrap_or_else(|e| e.into_inner()).has_loading())
                .unwrap_or(false);
            if !loading {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    let events = if opts.events.is_empty() {
        std::env::var("SYNGUI_SHOT_EVENTS")
            .map(|s| parse_events(&s))
            .unwrap_or_default()
    } else {
        opts.events
    };
    // SYNGUI_SHOT_EVENT_WAIT=мс — ждать после каждого события дольше (фоновая работа приложения, которую
    // событие запустило: анализ, сборка); кадры идут всё это время
    let extra = std::env::var("SYNGUI_SHOT_EVENT_WAIT").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    for event in &events {
        let _ = tree.handle_event(root, event);
        for _ in 0..3 {
            list = step(&mut tree, Duration::from_millis(400));
            std::thread::sleep(Duration::from_millis(60));
        }
        let until = std::time::Instant::now() + Duration::from_millis(extra);
        while std::time::Instant::now() < until {
            list = step(&mut tree, Duration::from_millis(100));
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    let bg = tree
        .get(root)
        .and_then(|e| e.mss())
        .and_then(|m| m.background_color)
        .unwrap_or(Color::from_srgb(0x16, 0x18, 0x1d, 1.0));
    let mut save = |list: &DisplayList, out: &str| -> Result<(), String> {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot"),
            size: wgpu::Extent3d {
                width: pw,
                height: ph,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        render_all(&mut renderer, &gpu, &view, (pw, ph), list, bg);

        let row = (pw * 4).div_ceil(256) * 256;
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * ph) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(ph),
                },
            },
            wgpu::Extent3d {
                width: pw,
                height: ph,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range();
        let mut rgba = Vec::with_capacity((pw * ph * 4) as usize);
        for y in 0..ph {
            let start = (y * row) as usize;
            rgba.extend_from_slice(&data[start..start + (pw * 4) as usize]);
        }
        drop(data);
        buf.unmap();
        image::save_buffer(out, &rgba, pw, ph, image::ExtendedColorType::Rgba8)
            .map_err(|e| format!("{out}: {e}"))
    };
    if opts.frames <= 1 {
        save(&list, out)?;
        return Ok((pw, ph));
    }
    // Серия: кадры через `interval` живого времени (потоки программы тикают сами).
    for n in 0..opts.frames {
        if n > 0 {
            std::thread::sleep(opts.interval);
            list = step(&mut tree, opts.interval);
        }
        save(&list, &out.replace("{n}", &format!("{n:04}")))?;
    }
    Ok((pw, ph))
}

#[cfg(test)]
mod events_tests {
    use super::parse_events;
    use crate::input::Event;

    #[test]
    fn shot_events_parse() {
        let ev = parse_events("move 10 20; down 10 20;up 30 20 ; wheel 5 6 0 -120; bogus 1 2; move x");
        assert_eq!(ev.len(), 4);
        assert!(matches!(ev[0], Event::MouseMove(p) if p.x == 10.0 && p.y == 20.0));
        assert!(matches!(ev[3], Event::MouseWheel { delta_x, .. } if delta_x == -120.0));
        let ev = parse_events("rclick 5 6; click 1 2");
        assert_eq!(ev.len(), 6);
        assert!(matches!(ev[1], Event::MouseDown { button: crate::input::MouseButton::Right, .. }));
        assert!(matches!(ev[5], Event::MouseUp { button: crate::input::MouseButton::Left, .. }));
    }
}

/// GPU без окна и рендерер в текстуру `size × scale` (снимки, [`crate::offscreen`]):
/// устройство, формат (как у окна: смешение альфы в sRGB), шрифты значков.
pub fn enumerate_adapters() -> Vec<(String, String, bool)> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
        ..Default::default()
    });
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for a in pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL)) {
        let info = a.get_info();
        if matches!(info.device_type, wgpu::DeviceType::Cpu) {
            continue;
        }
        let low = info.name.to_lowercase();
        let id = if low.contains("nvidia") || info.vendor == 0x10de {
            "nvidia".to_string()
        } else if low.contains("intel") || info.vendor == 0x8086 {
            "intel".to_string()
        } else if low.contains("amd") || low.contains("radeon") || info.vendor == 0x1002 {
            "amd".to_string()
        } else {
            info.name.clone()
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let discrete = matches!(info.device_type, wgpu::DeviceType::DiscreteGpu);
        out.push((id, info.name, discrete));
    }
    out
}

pub(crate) fn gpu_renderer(size: (u32, u32), scale: f64, high_performance: bool) -> Result<(GpuShared, Renderer, wgpu::TextureFormat, u32, u32), String> {
    gpu_renderer_with(size, scale, high_performance, None)
}

pub(crate) fn gpu_renderer_with(size: (u32, u32), scale: f64, high_performance: bool, adapter_hint: Option<&str>) -> Result<(GpuShared, Renderer, wgpu::TextureFormat, u32, u32), String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
        ..Default::default()
    });
    let hint = adapter_hint.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
    let matched = hint.and_then(|h| {
        let hl = h.to_lowercase();
        pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL))
            .into_iter()
            .find(|a| {
                let info = a.get_info();
                if matches!(info.device_type, wgpu::DeviceType::Cpu) {
                    return false;
                }
                let nl = info.name.to_lowercase();
                nl.contains(&hl)
                    || (hl == "nvidia" && info.vendor == 0x10de)
                    || (hl == "intel" && info.vendor == 0x8086)
                    || (hl == "amd" && info.vendor == 0x1002)
            })
    });
    let adapter = match matched {
        Some(a) => a,
        None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: if high_performance {
                wgpu::PowerPreference::HighPerformance
            } else {
                wgpu::PowerPreference::LowPower
            },
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .map_err(|e| format!("нет GPU-адаптера: {e}"))?,
    };
    #[cfg(feature = "engine3d")]
    let required_features = adapter.features()
        & (wgpu::Features::SHADER_F16
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
            | wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::EXPERIMENTAL_RAY_QUERY);
    #[cfg(not(feature = "engine3d"))]
    let required_features = wgpu::Features::empty();
    #[cfg(feature = "engine3d")]
    let required_limits = adapter.limits();
    #[cfg(not(feature = "engine3d"))]
    let required_limits = wgpu::Limits::default();
    let exp_features = if required_features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        unsafe { wgpu::ExperimentalFeatures::enabled() }
    } else {
        wgpu::ExperimentalFeatures::disabled()
    };
    let (device, queue) = pollster::block_on(crate::gpu::vk_device::request_device_for_adapter(
        &adapter,
        &wgpu::DeviceDescriptor {
            label: Some("syngui offscreen"),
            required_features,
            required_limits,
            experimental_features: exp_features,
            ..Default::default()
        },
    ))
    .map_err(|e| format!("не создать устройство: {e}"))?;
    // ошибки GPU (нехватка видеопамяти под нейросетями и т. п.) — в журнал, не
    // паника: Offscreen ставит свой обработчик и возвращает их ошибкой кадра
    device.on_uncaptured_error(std::sync::Arc::new(|e: wgpu::Error| log::warn!("offscreen GPU: {e}")));
    let gpu = GpuShared {
        instance,
        adapter,
        device,
        queue,
    };
    let (lw, lh) = size;
    let pw = (lw as f64 * scale).round() as u32;
    let ph = (lh as f64 * scale).round() as u32;
    let format = if std::env::var("SYNGUI_LINEAR_BLEND").is_ok_and(|v| v != "0") {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let renderer = Renderer::new(&gpu, format, pw, ph, lw, lh, None);
    {
        let mut atlas = renderer
            .font_atlas
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        #[cfg(feature = "material-icons")]
        atlas.set_icon_font_data(crate::text::icon_fonts::material::FONT_DATA.to_vec());
        #[cfg(feature = "font-awesome")]
        {
            use crate::text::icon_fonts::awesome as fa;
            atlas.set_awesome_font_data(
                fa::SOLID_FONT_DATA.to_vec(),
                fa::REGULAR_FONT_DATA.to_vec(),
                fa::BRANDS_FONT_DATA.to_vec(),
            );
        }
        atlas.set_scale_factor(scale as f32);
    }
    Ok((gpu, renderer, format, pw, ph))
}
