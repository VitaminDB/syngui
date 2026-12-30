use crate::core::sync::Mutex;
use hashbrown::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageHandle(pub u32);

#[derive(Clone)]
pub enum ImageSource {
    Path(String),
    Bytes {
        key: String,
        data: Arc<Vec<u8>>,
    },
    RawRgba {
        key: String,
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
    },
    Url(String),
}

impl ImageSource {
    fn key(&self) -> &str {
        match self {
            ImageSource::Path(path) => path,
            ImageSource::Bytes { key, .. } => key,
            ImageSource::RawRgba { key, .. } => key,
            ImageSource::Url(url) => url,
        }
    }
}

#[derive(Clone)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// Готовые mip-уровни 1..n (считаются в потоке декодирования, а не в
    /// кадре). Пусто у потоковых кадров (`single_level`) и у данных, для
    /// которых цепочку достроит загрузчик.
    pub mips: Vec<MipLevel>,
    /// Только нулевой уровень: видеокадры и прочие потоковые обновления
    /// не минифицируются, а строить им мипы каждый кадр — десятки мс CPU.
    pub single_level: bool,
    /// Естественный размер для раскладки, если растр крупнее (SVG
    /// растеризуется с запасом, чтобы оставаться чётким при увеличении).
    pub natural: Option<(u32, u32)>,
    /// Кадр видео в YUV (`rgba` пуст): цвет переводит шейдер, см. [`YuvFrame`].
    pub yuv: Option<Arc<YuvFrame>>,
    /// Потоковый кадр, у которого изменились только эти места (`[x, y, w, h]`):
    /// в текстуру заливаются они, а не кадр целиком. `None` — весь кадр.
    pub regions: Option<Vec<[u32; 4]>>,
    /// Анимация (GIF, WebP, APNG): `rgba` — первый кадр, остальные стор
    /// заливает в тот же handle по таймеру ([`ImageStore::advance_animations`]).
    pub anim: Option<Arc<Animation>>,
    /// Кадр в изображении Vulkan другого процесса (`rgba` пуст): GPU переписывает его в
    /// текстуру сам, см. [`crate::gpu::external`].
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    pub external: Option<Arc<crate::gpu::external::ExternalFrame>>,
}

/// Кадры анимированной картинки, уже сведённые на полный холст.
#[derive(Debug)]
pub struct Animation {
    pub frames: Vec<AnimFrame>,
}

#[derive(Debug)]
pub struct AnimFrame {
    pub rgba: Arc<[u8]>,
    pub delay: std::time::Duration,
}

/// Проигрывание анимации в сторе: текущий кадр и когда его сменить.
struct AnimState {
    anim: Arc<Animation>,
    width: u32,
    height: u32,
    idx: usize,
    due: web_time::Instant,
}

/// Раскладка плоскостей YUV 4:2:0 в [`YuvFrame::data`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvLayout {
    /// Y, затем UV через байт (аппаратные декодеры: V4L2, VAAPI, NVDEC).
    Nv12,
    /// Y, затем U, затем V (программные декодеры, `yuv420p`).
    I420,
    /// Как NV12, но по 16 бит на отсчёт, значение в старших битах (10-битное видео из
    /// аппаратного декодера, `p010le`). Нужны текстуры R16Unorm — [`yuv16_supported`].
    P010,
}

/// HDR-сигнал кадра: шейдер переводит его в свет и сводит к SDR (тонмаппинг BT.2390).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct YuvHdr {
    /// PQ (SMPTE ST 2084); иначе HLG.
    pub pq: bool,
    /// Пик ролика, нит (MaxCLL / мастеринг).
    pub peak_nits: f32,
}

static YUV16: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// GPU умеет фильтруемые 16-битные текстуры: 10-битные кадры ([`YuvLayout::P010`]) идут на GPU,
/// иначе их переводит процессор.
pub fn yuv16_supported() -> bool {
    YUV16.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_yuv16_supported(on: bool) {
    YUV16.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Матрица перевода YUV → RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YuvMatrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// Видеокадр 4:2:0, 8 бит, плоскости подряд без выравнивания строк:
/// Y — `width×height`, цветность — по [`YuvFrame::chroma_size`]. Перевод в
/// RGB (несколько мс на кадр 4K даже в несколько потоков) делает GPU.
#[derive(Clone, Debug)]
pub struct YuvFrame {
    pub layout: YuvLayout,
    pub matrix: YuvMatrix,
    /// Полный диапазон 0..255 (JPEG); иначе ТВ-диапазон 16..235/240.
    pub full_range: bool,
    /// HDR (PQ/HLG) — шейдер делает тонмаппинг; `None` — обычный SDR.
    pub hdr: Option<YuvHdr>,
    pub width: u32,
    pub height: u32,
    /// Плоскости в памяти. У кадра в dma-buf ([`Self::dmabuf`]) — пусто.
    pub data: Arc<[u8]>,
    /// Кадр NV12 прямо в буфере аппаратного декодера: GPU берёт плоскости из
    /// dma-buf без копии ([`crate::gpu::dmabuf`]).
    pub dmabuf: Option<Arc<YuvDmaBuf>>,
}

/// Буфер аппаратного декодера с кадром NV12 (dma-buf). Пока жив, декодер не
/// пишет в него новый кадр; освобождение возвращает буфер декодеру.
pub struct YuvDmaBuf {
    /// Свой у буфера декодера (не у кадра): GPU кэширует импорт по нему.
    pub id: u64,
    /// dma-buf есть только у unix-ядер; в браузере и Windows поля нет.
    #[cfg(unix)]
    pub fd: std::os::fd::RawFd,
    pub y_offset: u32,
    pub y_pitch: u32,
    pub uv_offset: u32,
    pub uv_pitch: u32,
    /// Копия плоскостей в память — упакованный NV12 `width × height`
    /// (GPU без импорта dma-buf).
    pub copy: Box<dyn Fn() -> Arc<[u8]> + Send + Sync>,
    /// Держит буфер; освобождение возвращает его декодеру.
    pub hold: Box<dyn std::any::Any + Send + Sync>,
}

impl std::fmt::Debug for YuvDmaBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("YuvDmaBuf");
        d.field("id", &self.id);
        #[cfg(unix)]
        d.field("fd", &self.fd);
        d.finish_non_exhaustive()
    }
}

impl YuvFrame {
    pub fn chroma_size(&self) -> (u32, u32) {
        (self.width.div_ceil(2), self.height.div_ceil(2))
    }

    /// Сколько байт нужно кадру этого размера и раскладки.
    pub fn byte_len(layout: YuvLayout, width: u32, height: u32) -> usize {
        let (cw, ch) = (width.div_ceil(2) as usize, height.div_ceil(2) as usize);
        // NV12: cw*2 байт на строку цветности, I420: две плоскости по cw; P010 — всё вдвое
        (width as usize * height as usize + cw * ch * 2) * layout.sample_bytes()
    }

    pub fn y_plane(&self) -> &[u8] {
        &self.data[..(self.width * self.height) as usize * self.layout.sample_bytes()]
    }

    /// Плоскости цветности: NV12/P010 — одна (UV), I420 — U и V.
    pub fn chroma_planes(&self) -> (&[u8], Option<&[u8]>) {
        let b = self.layout.sample_bytes();
        let y = (self.width * self.height) as usize * b;
        let (cw, ch) = self.chroma_size();
        let c = (cw * ch) as usize * b;
        match self.layout {
            YuvLayout::Nv12 | YuvLayout::P010 => (&self.data[y..y + 2 * c], None),
            YuvLayout::I420 => (&self.data[y..y + c], Some(&self.data[y + c..y + 2 * c])),
        }
    }

    /// Униформа шейдера: строки матрицы (с учётом диапазона) и сдвиги —
    /// `rgb = M · (yuv − off)`; `off.w` — раскладка (1 — UV в одной плоскости). Последний vec4 —
    /// HDR: (множитель выборки, режим 0 SDR / 1 PQ / 2 HLG / 3 PQ в HDR-окно / 4 HLG в HDR-окно,
    /// PQ-сигнал пика ролика, пик SDR в долях пика ролика по PQ).
    pub fn shader_uniform(&self) -> [f32; YUV_UNIFORM_FLOATS] {
        let (kr, kb) = match self.matrix {
            YuvMatrix::Bt601 => (0.299, 0.114),
            YuvMatrix::Bt709 => (0.2126, 0.0722),
            YuvMatrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1.0 - kr - kb;
        let (ys, cs, yo) = if self.full_range {
            (1.0, 1.0, 0.0)
        } else {
            (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0)
        };
        let co = 128.0 / 255.0;
        let crr = 2.0 * (1.0 - kr) * cs;
        let cbb = 2.0 * (1.0 - kb) * cs;
        let cbg = -2.0 * kb * (1.0 - kb) / kg * cs;
        let crg = -2.0 * kr * (1.0 - kr) / kg * cs;
        let nv12 = if self.layout == YuvLayout::I420 {
            0.0
        } else {
            1.0
        };
        // P010: отсчёт R16Unorm = код<<6 / 65535; ×65535/65472 — код/1023, и матрица та же, что
        // у 8 бит (ТВ-диапазон 16/255 ≈ 64/1023 с точностью до 0,1 %).
        let scale = if self.layout == YuvLayout::P010 {
            65535.0 / 65472.0
        } else {
            1.0
        };
        let (mode, src_peak, dst_peak) = match self.hdr {
            None => (0.0, 0.0, 0.0),
            Some(h) => {
                let src = pq_inv(h.peak_nits.clamp(250.0, 10_000.0) as f64);
                // 1/2 — тонмаппинг в SDR; 3/4 — HDR-окно: свет без тонмаппинга
                let ext = if crate::gpu::hdr_passthrough() {
                    2.0
                } else {
                    0.0
                };
                (
                    if h.pq { 1.0 } else { 2.0 } + ext,
                    src as f32,
                    (pq_inv(HDR_SDR_WHITE_NITS as f64) / src) as f32,
                )
            }
        };
        [
            ys, 0.0, crr, 0.0, //
            ys, cbg, crg, 0.0, //
            ys, cbb, 0.0, 0.0, //
            yo, co, co, nv12, //
            scale, mode, src_peak, dst_peak,
        ]
    }
}

/// Сколько f32 в униформе YUV (`yuv.wgsl`, `YuvParams`).
pub const YUV_UNIFORM_FLOATS: usize = 20;

/// Белый SDR при тонмаппинге HDR (BT.2408), нит.
pub const HDR_SDR_WHITE_NITS: f32 = 203.0;

/// PQ (ST 2084): нит → сигнал.
pub fn pq_inv(nits: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    let y = (nits / 10_000.0).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

impl YuvLayout {
    /// Байт на отсчёт.
    pub fn sample_bytes(self) -> usize {
        if self == YuvLayout::P010 {
            2
        } else {
            1
        }
    }
}

/// Один mip-уровень (RGBA8, premultiplied как и `ImageData::rgba`).
#[derive(Clone, Debug)]
pub struct MipLevel {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl ImageData {
    /// Статичная картинка: цепочка мипов строится сразу (вызывать из
    /// фонового потока — для большого фото это десятки миллисекунд).
    pub fn with_mips(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Self {
        let rgba: Arc<[u8]> = rgba.into();
        let mips = crate::gpu::image_cache::build_mips(width, height, &rgba);
        Self {
            width,
            height,
            rgba,
            mips,
            single_level: false,
            natural: None,
            yuv: None,
            regions: None,
            anim: None,
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            external: None,
        }
    }

    /// Потоковый кадр: без мипов, текстура с одним уровнем.
    pub fn single_level(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Self {
        Self {
            width,
            height,
            rgba: rgba.into(),
            mips: Vec::new(),
            single_level: true,
            natural: None,
            yuv: None,
            regions: None,
            anim: None,
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            external: None,
        }
    }

    /// Видеокадр в YUV: перевод цвета — в шейдере.
    pub fn yuv(frame: Arc<YuvFrame>) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
            rgba: Arc::from(Vec::new()),
            mips: Vec::new(),
            single_level: true,
            natural: None,
            yuv: Some(frame),
            regions: None,
            anim: None,
            #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
            external: None,
        }
    }
}

/// Предел большей стороны декодированных растров (0 — без предела):
/// превышающие уменьшаются вдвое, пока не впишутся, ещё в потоке
/// декодирования. Для UI, показывающего постеры 200×300, декодировать
/// 1000×1500 и грузить 7 МБ мипов на кадр незачем. Задавать до первого
/// запроса картинки, например перед `start`.
static MAX_BITMAP_SIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_max_bitmap_side(px: u32) {
    MAX_BITMAP_SIDE.store(px, std::sync::atomic::Ordering::Relaxed);
}

pub fn max_bitmap_side() -> u32 {
    MAX_BITMAP_SIDE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Бюджет памяти (байт RGBA с мипами) на картинки, которые никто не
/// показывает (0 — без предела, ничего не выгружается). Картинка
/// становится «простаивающей», когда её отпустил последний `Image`
/// (размонтирован или сменил источник); сверх бюджета самые давние такие
/// удаляются из стора и из GPU, а при новом запросе грузятся заново. Нужен
/// экранам, листающим большие фото (фон-кадр под каждым тайтлом): без него
/// каждая показанная картинка остаётся в видеопамяти до выхода.
static IDLE_IMAGE_BUDGET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_idle_image_budget(bytes: usize) {
    IDLE_IMAGE_BUDGET.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

pub fn idle_image_budget() -> usize {
    IDLE_IMAGE_BUDGET.load(std::sync::atomic::Ordering::Relaxed)
}

/// Бюджет общего для процесса кэша декодированных файлов (байт RGBA с
/// мипами; 0 — кэш выключен). Стор живёт в рендерере, а рендерер — в
/// поверхности: всплывающее окно (меню приложений, «Пуск») при каждом
/// открытии получает пустой стор, и без этого кэша все значки заново
/// читаются, растеризуются и строят мипы — каждый в своём потоке, и
/// появляются вразнобой по мере готовности. Кэш помнит декодированное по
/// пути и времени изменения файла; повторный запрос готов сразу.
static DECODED_BUDGET: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(32 << 20);

pub fn set_decoded_cache_budget(bytes: usize) {
    DECODED_BUDGET.store(bytes, std::sync::atomic::Ordering::Relaxed);
    if let Some(c) = DECODED.get() {
        c.lock().unwrap_or_else(|e| e.into_inner()).evict(bytes);
    }
}

pub fn decoded_cache_budget() -> usize {
    DECODED_BUDGET.load(std::sync::atomic::Ordering::Relaxed)
}

/// Отметка файла: картинка из кэша годна, пока файл не менялся.
type FileStamp = (Option<std::time::SystemTime>, u64);

fn file_stamp(path: &str) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

#[derive(Default)]
struct DecodedCache {
    map: HashMap<String, (FileStamp, ImageData)>,
    /// Ключи от давно использованных к недавним.
    order: std::collections::VecDeque<String>,
    bytes: usize,
}

static DECODED: std::sync::OnceLock<Mutex<DecodedCache>> = std::sync::OnceLock::new();

fn decoded() -> &'static Mutex<DecodedCache> {
    DECODED.get_or_init(|| Mutex::new(DecodedCache::default()))
}

impl ImageData {
    /// Память под данные в кэше и объём загрузки в GPU.
    fn byte_len(&self) -> usize {
        let yuv = self.yuv.as_ref().map_or(0, |f| f.data.len());
        // Первый кадр анимации — это `rgba`, остальные считаются отдельно.
        let anim = self.anim.as_ref().map_or(0, |a| {
            a.frames.iter().skip(1).map(|f| f.rgba.len()).sum::<usize>()
        });
        self.rgba.len() + self.mips.iter().map(|m| m.rgba.len()).sum::<usize>() + yuv + anim
    }
}

impl DecodedCache {
    fn touch(&mut self, key: &str) {
        if let Some(i) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(i) {
                self.order.push_back(k);
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some((_, data)) = self.map.remove(key) {
            self.bytes = self.bytes.saturating_sub(data.byte_len());
            self.order.retain(|k| k != key);
        }
    }

    fn evict(&mut self, budget: usize) {
        while self.bytes > budget {
            let Some(key) = self.order.pop_front() else {
                self.bytes = 0;
                break;
            };
            if let Some((_, data)) = self.map.remove(&key) {
                self.bytes = self.bytes.saturating_sub(data.byte_len());
            }
        }
    }
}

/// Декодированный файл из кэша, если файл с тех пор не менялся.
fn decoded_get(path: &str) -> Option<ImageData> {
    if decoded_cache_budget() == 0 {
        return None;
    }
    let stamp = file_stamp(path)?;
    let mut c = decoded().lock().unwrap_or_else(|e| e.into_inner());
    match c.map.get(path) {
        Some((s, data)) if *s == stamp => {
            let data = data.clone();
            c.touch(path);
            Some(data)
        }
        Some(_) => {
            c.remove(path);
            None
        }
        None => None,
    }
}

/// Запомнить декодированный файл. Крупные (фото, постеры — больше
/// четверти бюджета) не кэшируются: вытеснили бы десятки значков.
#[cfg_attr(not(feature = "image"), allow(dead_code))]
fn decoded_put(path: &str, stamp: FileStamp, data: &ImageData) {
    let budget = decoded_cache_budget();
    let len = data.byte_len();
    if budget == 0 || data.yuv.is_some() || len > budget / 4 {
        return;
    }
    let mut c = decoded().lock().unwrap_or_else(|e| e.into_inner());
    c.remove(path);
    c.map.insert(path.to_string(), (stamp, data.clone()));
    c.order.push_back(path.to_string());
    c.bytes += len;
    c.evict(budget);
}

/// Заранее декодировать файлы в общий кэш (по одному, в фоновом потоке):
/// первое открытие окна со значками тогда тоже не ждёт растеризации.
///
/// На wasm файлов нет — ничего не делает.
pub fn preload_paths(paths: Vec<String>) {
    #[cfg(all(feature = "image", not(target_arch = "wasm32")))]
    std::thread::spawn(move || {
        for path in paths {
            if decoded_get(&path).is_some() {
                continue;
            }
            let Some(stamp) = file_stamp(&path) else {
                continue;
            };
            if let Ok(data) = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| decode_image_bytes(&b))
            {
                decoded_put(&path, stamp, &data);
            }
        }
    });
    #[cfg(any(not(feature = "image"), target_arch = "wasm32"))]
    let _ = paths;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageLoadState {
    Loading,
    Ready,
    Failed,
}

struct ImageEntry {
    handle: ImageHandle,
    state: ImageLoadState,
    width: u32,
    height: u32,
    /// Сколько держателей запросили картинку и ещё не отпустили
    /// ([`ImageStore::release`]). Держатели, которые не отпускают (видео,
    /// markdown), оставляют её в сторе навсегда, как и раньше.
    refs: u32,
}

impl ImageEntry {
    /// Занимаемая память: RGBA и цепочка мипов (≈ +1/3).
    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4 * 4 / 3
    }
}

#[allow(dead_code)]
enum LoadResult {
    Success {
        key: String,
        handle: ImageHandle,
        data: ImageData,
    },
    Failed {
        key: String,
    },
}

pub struct GpuProducedFrame {
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
}

pub trait GpuTextureProducer: Send + Sync {
    fn render_gpu(
        &self,
        gpu: &crate::gpu::GpuShared,
        encoder: &mut wgpu::CommandEncoder,
        scale: f32,
    ) -> Option<GpuProducedFrame>;
}

pub struct ImageStore {
    images: HashMap<String, ImageEntry>,
    handle_to_key: HashMap<u32, String>,
    next_handle: u32,
    pending_uploads: Vec<(ImageHandle, ImageData)>,
    bg_results: Arc<Mutex<Vec<LoadResult>>>,
    idle: std::collections::VecDeque<String>,
    idle_bytes: usize,
    pending_frees: Vec<ImageHandle>,
    animations: HashMap<u32, AnimState>,
    idle_budget: Option<usize>,
    gpu_producers: HashMap<u32, Arc<dyn GpuTextureProducer>>,
}

impl ImageStore {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
            handle_to_key: HashMap::new(),
            next_handle: 1,
            pending_uploads: Vec::new(),
            bg_results: Arc::new(Mutex::new(Vec::new())),
            idle: std::collections::VecDeque::new(),
            idle_bytes: 0,
            pending_frees: Vec::new(),
            animations: HashMap::new(),
            idle_budget: None,
            gpu_producers: HashMap::new(),
        }
    }

    pub fn register_gpu_producer(&mut self, producer: Arc<dyn GpuTextureProducer>) -> ImageHandle {
        let id = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        let handle = ImageHandle(id);
        self.gpu_producers.insert(id, producer);
        handle
    }

    pub fn unregister_gpu_producer(&mut self, handle: ImageHandle) {
        if self.gpu_producers.remove(&handle.0).is_some() {
            self.pending_frees.push(handle);
        }
    }

    pub fn gpu_producers_snapshot(&self) -> Vec<(u32, Arc<dyn GpuTextureProducer>)> {
        self.gpu_producers
            .iter()
            .map(|(k, v)| (*k, Arc::clone(v)))
            .collect()
    }

    /// Задать этому стору свой бюджет простаивающих картинок (байт; 0 — не
    /// выгружать). Покадровый рендер (экспорт видео) получает новую картинку
    /// на каждый кадр: без бюджета все кадры копятся в видеопамяти.
    pub fn set_idle_budget(&mut self, bytes: usize) {
        self.idle_budget = Some(bytes);
        self.evict_idle();
    }

    fn start_animation(&mut self, handle: ImageHandle, data: &ImageData) {
        let Some(anim) = &data.anim else { return };
        if anim.frames.len() < 2 {
            return;
        }
        self.animations.insert(
            handle.0,
            AnimState {
                anim: anim.clone(),
                width: data.width,
                height: data.height,
                idx: 0,
                due: web_time::Instant::now() + anim.frames[0].delay,
            },
        );
    }

    /// Сменить кадры анимаций, чей срок подошёл (новый кадр — в очередь
    /// загрузки). Анимация без держателей стоит на паузе.
    pub fn advance_animations(&mut self) {
        if self.animations.is_empty() {
            return;
        }
        let now = web_time::Instant::now();
        let (images, keys) = (&self.images, &self.handle_to_key);
        let mut frames = Vec::new();
        for (h, a) in self.animations.iter_mut() {
            let held = keys
                .get(h)
                .and_then(|k| images.get(k))
                .is_some_and(|e| e.refs > 0);
            if !held || a.due > now {
                continue;
            }
            // Долго не показывалась (пауза, занятый поток) — не догонять.
            if now.duration_since(a.due) > std::time::Duration::from_secs(1) {
                a.due = now;
            }
            let n = a.anim.frames.len();
            while a.due <= now {
                a.idx = (a.idx + 1) % n;
                a.due += a.anim.frames[a.idx].delay;
            }
            let rgba = a.anim.frames[a.idx].rgba.clone();
            frames.push((
                ImageHandle(*h),
                ImageData::single_level(a.width, a.height, rgba),
            ));
        }
        for (handle, data) in frames {
            match self.pending_uploads.iter_mut().find(|(h, _)| *h == handle) {
                Some(slot) => slot.1 = data,
                None => self.pending_uploads.push((handle, data)),
            }
        }
    }

    /// Через сколько сменится ближайший кадр показываемой анимации.
    pub fn next_animation_frame(&self) -> Option<std::time::Duration> {
        let now = web_time::Instant::now();
        self.animations
            .iter()
            .filter(|(h, _)| {
                self.handle_to_key
                    .get(*h)
                    .and_then(|k| self.images.get(k))
                    .is_some_and(|e| e.refs > 0)
            })
            .map(|(_, a)| a.due.saturating_duration_since(now))
            .min()
    }

    /// Запросить картинку; каждый запрос — ссылка, которую держатель
    /// отпускает через [`Self::release`] (иначе картинка не выгружается).
    pub fn request(&mut self, source: &ImageSource) -> (ImageHandle, ImageLoadState) {
        let key = source.key().to_string();

        if let Some(entry) = self.images.get_mut(&key) {
            entry.refs = entry.refs.saturating_add(1);
            let (handle, state, bytes) = (entry.handle, entry.state, entry.bytes());
            if entry.refs == 1 && state == ImageLoadState::Ready {
                if let Some(i) = self.idle.iter().position(|k| *k == key) {
                    self.idle.remove(i);
                    self.idle_bytes = self.idle_bytes.saturating_sub(bytes);
                }
            }
            return (handle, state);
        }

        let handle = ImageHandle(self.next_handle);
        self.next_handle += 1;
        self.handle_to_key.insert(handle.0, key.clone());

        match source {
            ImageSource::RawRgba {
                width,
                height,
                rgba,
                ..
            } => {
                self.images.insert(
                    key,
                    ImageEntry {
                        handle,
                        state: ImageLoadState::Ready,
                        width: *width,
                        height: *height,
                        refs: 1,
                    },
                );
                self.pending_uploads.push((
                    handle,
                    ImageData::with_mips(*width, *height, Arc::<[u8]>::from(rgba.as_slice())),
                ));
                (handle, ImageLoadState::Ready)
            }
            ImageSource::Bytes { data, .. } => {
                self.images.insert(
                    key.clone(),
                    ImageEntry {
                        handle,
                        state: ImageLoadState::Loading,
                        width: 0,
                        height: 0,
                        refs: 1,
                    },
                );
                self.spawn_decode(key, handle, data.clone());
                (handle, ImageLoadState::Loading)
            }
            ImageSource::Path(path) => {
                if let Some(data) = decoded_get(path) {
                    let (width, height) = data.natural.unwrap_or((data.width, data.height));
                    self.images.insert(
                        key,
                        ImageEntry {
                            handle,
                            state: ImageLoadState::Ready,
                            width,
                            height,
                            refs: 1,
                        },
                    );
                    self.start_animation(handle, &data);
                    self.pending_uploads.push((handle, data));
                    return (handle, ImageLoadState::Ready);
                }
                self.images.insert(
                    key.clone(),
                    ImageEntry {
                        handle,
                        state: ImageLoadState::Loading,
                        width: 0,
                        height: 0,
                        refs: 1,
                    },
                );
                self.spawn_load(key, handle, path.clone());
                (handle, ImageLoadState::Loading)
            }
            ImageSource::Url(url) => {
                self.images.insert(
                    key.clone(),
                    ImageEntry {
                        handle,
                        state: ImageLoadState::Loading,
                        width: 0,
                        height: 0,
                        refs: 1,
                    },
                );
                self.spawn_url_load(key, handle, url.clone());
                (handle, ImageLoadState::Loading)
            }
        }
    }

    pub fn request_rgba(
        &mut self,
        key: &str,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> (ImageHandle, ImageLoadState) {
        let source = ImageSource::RawRgba {
            key: key.to_string(),
            width,
            height,
            rgba: Arc::new(rgba),
        };
        self.request(&source)
    }

    /// Отпустить ссылку, взятую [`Self::request`]. Готовая картинка без
    /// держателей становится простаивающей и может быть выгружена по
    /// бюджету [`set_idle_image_budget`].
    pub fn release(&mut self, handle: ImageHandle) {
        let Some(key) = self.handle_to_key.get(&handle.0) else {
            return;
        };
        let Some(entry) = self.images.get_mut(key) else {
            return;
        };
        if entry.refs == 0 {
            return;
        }
        entry.refs -= 1;
        if entry.refs == 0 && entry.state == ImageLoadState::Ready {
            self.idle_bytes += entry.bytes();
            self.idle.push_back(key.clone());
            self.evict_idle();
        }
    }

    /// Выгрузить самые давние простаивающие картинки сверх бюджета.
    fn evict_idle(&mut self) {
        let budget = self.idle_budget.unwrap_or_else(idle_image_budget);
        if budget == 0 {
            return;
        }
        while self.idle_bytes > budget {
            let Some(key) = self.idle.pop_front() else {
                self.idle_bytes = 0;
                break;
            };
            let Some(entry) = self.images.remove(&key) else {
                continue;
            };
            self.idle_bytes = self.idle_bytes.saturating_sub(entry.bytes());
            self.handle_to_key.remove(&entry.handle.0);
            self.pending_uploads.retain(|(h, _)| *h != entry.handle);
            self.animations.remove(&entry.handle.0);
            self.pending_frees.push(entry.handle);
        }
    }

    /// Handle выгруженных картинок, чьи текстуры пора освободить.
    pub fn take_pending_frees(&mut self) -> Vec<ImageHandle> {
        std::mem::take(&mut self.pending_frees)
    }

    pub fn update_rgba(
        &mut self,
        handle: ImageHandle,
        width: u32,
        height: u32,
        rgba: impl Into<Arc<[u8]>>,
    ) {
        let rgba = rgba.into();
        let Some(key) = self.handle_to_key.get(&handle.0) else {
            return;
        };
        if let Some(entry) = self.images.get_mut(key) {
            entry.state = ImageLoadState::Ready;
            entry.width = width;
            entry.height = height;
        }
        let data = ImageData::single_level(width, height, rgba);
        // Потоковые кадры (видео) идут в один и тот же handle: если
        // предыдущий ещё не залит, показывать его уже незачем — заменяем,
        // иначе картинка отстаёт от звука на длину очереди загрузок.
        match self.pending_uploads.iter_mut().find(|(h, _)| *h == handle) {
            Some(slot) => slot.1 = data,
            None => self.pending_uploads.push((handle, data)),
        }
    }

    /// Как [`Self::update_rgba`], но изменились только `regions`
    /// (`[x, y, w, h]`): в текстуру уйдут они. Незалитый прежний кадр
    /// заменяется, его места добавляются к новым.
    pub fn update_rgba_regions(
        &mut self,
        handle: ImageHandle,
        width: u32,
        height: u32,
        rgba: impl Into<Arc<[u8]>>,
        regions: Vec<[u32; 4]>,
    ) {
        let rgba = rgba.into();
        let Some(key) = self.handle_to_key.get(&handle.0) else {
            return;
        };
        let resized = self
            .images
            .get(key)
            .is_some_and(|e| (e.width, e.height) != (width, height));
        if let Some(entry) = self.images.get_mut(key) {
            entry.state = ImageLoadState::Ready;
            entry.width = width;
            entry.height = height;
        }
        let mut data = ImageData::single_level(width, height, rgba);
        data.regions = (!resized).then_some(regions);
        match self.pending_uploads.iter_mut().find(|(h, _)| *h == handle) {
            Some(slot) => {
                data.regions = match (slot.1.regions.take(), data.regions.take()) {
                    (Some(mut a), Some(b)) if (slot.1.width, slot.1.height) == (width, height) => {
                        a.extend(b);
                        Some(a)
                    }
                    _ => None,
                };
                slot.1 = data;
            }
            None => self.pending_uploads.push((handle, data)),
        }
    }

    /// Как [`Self::update_rgba`], но кадр в YUV — без перевода в RGBA на CPU.
    pub fn update_yuv(&mut self, handle: ImageHandle, frame: Arc<YuvFrame>) {
        let Some(key) = self.handle_to_key.get(&handle.0) else {
            return;
        };
        if let Some(entry) = self.images.get_mut(key) {
            entry.state = ImageLoadState::Ready;
            entry.width = frame.width;
            entry.height = frame.height;
        }
        let data = ImageData::yuv(frame);
        match self.pending_uploads.iter_mut().find(|(h, _)| *h == handle) {
            Some(slot) => slot.1 = data,
            None => self.pending_uploads.push((handle, data)),
        }
    }

    /// Кадр в изображении Vulkan другого процесса ([`crate::gpu::external`]) — без копии через
    /// процессор. Незалитый прежний кадр заменяется (и возвращается источнику).
    #[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
    pub fn update_external(
        &mut self,
        handle: ImageHandle,
        frame: Arc<crate::gpu::external::ExternalFrame>,
    ) {
        let Some(key) = self.handle_to_key.get(&handle.0) else {
            return;
        };
        let (width, height) = (frame.image.width, frame.image.height);
        if let Some(entry) = self.images.get_mut(key) {
            entry.state = ImageLoadState::Ready;
            entry.width = width;
            entry.height = height;
        }
        let mut data = ImageData::single_level(width, height, Arc::<[u8]>::from(Vec::new()));
        data.external = Some(frame);
        match self.pending_uploads.iter_mut().find(|(h, _)| *h == handle) {
            Some(slot) => slot.1 = data,
            None => self.pending_uploads.push((handle, data)),
        }
    }

    pub fn take_pending_uploads(&mut self) -> Vec<(ImageHandle, ImageData)> {
        std::mem::take(&mut self.pending_uploads)
    }

    /// До `limit` ожидающих загрузок (в порядке поступления); остальные
    /// остаются в очереди — см. [`Self::has_pending_uploads`].
    pub fn take_pending_uploads_limited(&mut self, limit: usize) -> Vec<(ImageHandle, ImageData)> {
        if self.pending_uploads.len() <= limit {
            return std::mem::take(&mut self.pending_uploads);
        }
        let n = limit.min(self.pending_uploads.len());
        self.pending_uploads.drain(..n).collect()
    }

    /// Ожидающие загрузки в порядке поступления, пока их сумма не превысит
    /// `bytes` (но не меньше двух — как прежний предел в штуках, чтобы два
    /// видеопотока не обновлялись через кадр): десятки значков уходят за
    /// кадр-другой, а большие постеры — по паре.
    pub fn take_pending_uploads_budget(&mut self, bytes: usize) -> Vec<(ImageHandle, ImageData)> {
        let mut sum = 0;
        let mut n = 0;
        for (_, data) in &self.pending_uploads {
            sum += data.byte_len();
            if n >= 2 && sum > bytes {
                break;
            }
            n += 1;
        }
        self.pending_uploads.drain(..n).collect()
    }

    pub fn has_pending_uploads(&self) -> bool {
        !self.pending_uploads.is_empty()
    }

    /// Есть ли освобождения, которые рендер ещё не выполнил.
    pub fn has_pending_frees(&self) -> bool {
        !self.pending_frees.is_empty()
    }

    pub fn state_of(&self, handle: ImageHandle) -> Option<ImageLoadState> {
        let key = self.handle_to_key.get(&handle.0)?;
        self.images.get(key).map(|e| e.state)
    }

    pub fn dimensions(&self, handle: ImageHandle) -> Option<(u32, u32)> {
        let key = self.handle_to_key.get(&handle.0)?;
        self.images
            .get(key)
            .filter(|e| e.state == ImageLoadState::Ready)
            .map(|e| (e.width, e.height))
    }

    pub fn poll_bg(&mut self) {
        let results: Vec<LoadResult> = {
            let mut guard = self.bg_results.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        let mut became_idle = false;
        for result in results {
            match result {
                LoadResult::Success { key, handle, data } => {
                    let Some(entry) = self.images.get_mut(&key) else {
                        continue;
                    };
                    entry.state = ImageLoadState::Ready;
                    (entry.width, entry.height) = data.natural.unwrap_or((data.width, data.height));
                    // Все держатели ушли, пока картинка грузилась.
                    if entry.refs == 0 {
                        self.idle_bytes += entry.bytes();
                        self.idle.push_back(key);
                        became_idle = true;
                    }
                    self.start_animation(handle, &data);
                    self.pending_uploads.push((handle, data));
                }
                LoadResult::Failed { key } => {
                    if let Some(entry) = self.images.get_mut(&key) {
                        entry.state = ImageLoadState::Failed;
                    }
                }
            }
        }
        if became_idle {
            self.evict_idle();
        }
        self.advance_animations();
    }

    pub fn has_loading(&self) -> bool {
        self.images
            .values()
            .any(|e| e.state == ImageLoadState::Loading)
    }

    #[cfg(feature = "image")]
    fn spawn_decode(&self, key: String, handle: ImageHandle, data: Arc<Vec<u8>>) {
        let results = self.bg_results.clone();
        run_background(move || match decode_image_bytes(&data) {
            Ok(image_data) => {
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(LoadResult::Success {
                        key,
                        handle,
                        data: image_data,
                    });
            }
            Err(_e) => {
                log::error!("Failed to decode image '{}': {}", key, _e);
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(LoadResult::Failed { key });
            }
        });
    }

    #[cfg(not(feature = "image"))]
    fn spawn_decode(&mut self, key: String, _handle: ImageHandle, _data: Arc<Vec<u8>>) {
        log::warn!(
            "Image decoding requires 'image' feature. Image '{}' will not load.",
            key
        );
        if let Some(entry) = self.images.get_mut(&key) {
            entry.state = ImageLoadState::Failed;
        }
    }

    /// В браузере путь — адрес файла относительно страницы.
    #[cfg(all(feature = "image", target_arch = "wasm32"))]
    fn spawn_load(&self, key: String, handle: ImageHandle, path: String) {
        self.spawn_fetch(key, handle, path);
    }

    #[cfg(all(feature = "image", target_arch = "wasm32"))]
    fn spawn_fetch(&self, key: String, handle: ImageHandle, url: String) {
        let results = self.bg_results.clone();
        crate::web::spawn_local(async move {
            let decoded = match crate::web::fetch_bytes(&url).await {
                Ok(bytes) => decode_image_bytes(&bytes),
                Err(e) => Err(e),
            };
            let result = match decoded {
                Ok(data) => LoadResult::Success { key, handle, data },
                Err(e) => {
                    log::error!("Failed to load image '{url}': {e}");
                    LoadResult::Failed { key }
                }
            };
            results.lock().unwrap_or_else(|e| e.into_inner()).push(result);
        });
    }

    #[cfg(all(feature = "image", not(target_arch = "wasm32")))]
    fn spawn_load(&self, key: String, handle: ImageHandle, path: String) {
        let results = self.bg_results.clone();
        std::thread::spawn(move || match std::fs::read(&path) {
            Ok(bytes) => match decode_image_bytes(&bytes) {
                Ok(image_data) => {
                    // Отметка — после чтения: файл, переписанный во время
                    // декодирования, при следующем запросе прочтётся заново.
                    if let Some(stamp) = file_stamp(&path) {
                        decoded_put(&path, stamp, &image_data);
                    }
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(LoadResult::Success {
                            key,
                            handle,
                            data: image_data,
                        });
                }
                Err(_e) => {
                    log::error!("Failed to decode image '{}': {}", key, _e);
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(LoadResult::Failed { key });
                }
            },
            Err(_e) => {
                log::error!("Failed to read image file '{}': {}", path, _e);
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(LoadResult::Failed { key });
            }
        });
    }

    #[cfg(not(feature = "image"))]
    fn spawn_load(&mut self, key: String, _handle: ImageHandle, _path: String) {
        log::warn!(
            "Image loading requires 'image' feature. Image '{}' will not load.",
            key
        );
        if let Some(entry) = self.images.get_mut(&key) {
            entry.state = ImageLoadState::Failed;
        }
    }

    /// wasm: `fetch` браузера, `image-network` (ureq) не нужен.
    #[cfg(all(feature = "image", target_arch = "wasm32"))]
    fn spawn_url_load(&self, key: String, handle: ImageHandle, url: String) {
        self.spawn_fetch(key, handle, url);
    }

    #[cfg(all(feature = "image-network", not(target_arch = "wasm32")))]
    fn spawn_url_load(&self, key: String, handle: ImageHandle, url: String) {
        let results = self.bg_results.clone();
        std::thread::spawn(move || {
            let bytes_result = fetch_url_bytes(&url);
            match bytes_result {
                Ok(bytes) => match decode_image_bytes(&bytes) {
                    Ok(image_data) => {
                        results.lock().unwrap_or_else(|e| e.into_inner()).push(
                            LoadResult::Success {
                                key,
                                handle,
                                data: image_data,
                            },
                        );
                    }
                    Err(e) => {
                        log::error!("Failed to decode image '{}': {}", key, e);
                        results
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(LoadResult::Failed { key });
                    }
                },
                Err(e) => {
                    log::error!("Failed to fetch image '{}': {}", key, e);
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(LoadResult::Failed { key });
                }
            }
        });
    }

    #[cfg(any(
        all(not(feature = "image-network"), not(target_arch = "wasm32")),
        all(not(feature = "image"), target_arch = "wasm32")
    ))]
    fn spawn_url_load(&mut self, key: String, _handle: ImageHandle, _url: String) {
        log::warn!(
            "Image URL loading requires 'image-network' feature. Image '{}' will not load.",
            key
        );
        if let Some(entry) = self.images.get_mut(&key) {
            entry.state = ImageLoadState::Failed;
        }
    }
}

/// Работа вне текущего кадра: поток, а в браузере (потоков нет) — задача цикла событий.
#[cfg(feature = "image")]
fn run_background(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(work);
    #[cfg(target_arch = "wasm32")]
    crate::web::spawn_local(async move { work() });
}

/// Декодировать с поворотом по EXIF (снимки с камеры телефона хранятся
/// «боком» с тегом ориентации).
#[cfg(feature = "image")]
fn load_oriented(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

/// Размер картинки в файле (по заголовку, без декодирования) с учётом
/// поворота по EXIF — такой, какой её покажет [`crate::widgets::Image`].
#[cfg(feature = "image")]
pub fn image_file_size(path: &str) -> Option<(u32, u32)> {
    use image::ImageDecoder;
    {
        use std::io::Read;
        let mut head = vec![0u8; 64];
        let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
        if crate::gpu::heif::sniff(&head[..n]).is_some() {
            return crate::gpu::heif::header_size(&std::fs::read(path).ok()?);
        }
    }
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let turned = matches!(
        decoder.orientation().ok(),
        Some(
            image::metadata::Orientation::Rotate90
                | image::metadata::Orientation::Rotate270
                | image::metadata::Orientation::Rotate90FlipH
                | image::metadata::Orientation::Rotate270FlipH
        )
    );
    Some(if turned { (h, w) } else { (w, h) })
}

#[cfg(feature = "image")]
fn decode_image_bytes(bytes: &[u8]) -> Result<ImageData, String> {
    if let Some(data) = decode_animation(bytes) {
        return Ok(data);
    }
    if let Some(kind) = crate::gpu::heif::sniff(bytes) {
        let img = crate::gpu::heif::decode(bytes, kind, max_bitmap_side())?;
        return Ok(fit_bitmap(img.width, img.height, img.data));
    }
    match load_oriented(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            Ok(fit_bitmap(w, h, rgba.into_raw()))
        }
        #[cfg(feature = "svg")]
        Err(_) if looks_like_svg(bytes) => decode_svg(bytes),
        Err(e) => Err(e.to_string()),
    }
}

/// RGBA → [`ImageData`] с мипами; больше [`max_bitmap_side`] — уменьшается
/// вдвое, пока не впишется.
#[cfg(feature = "image")]
fn fit_bitmap(mut w: u32, mut h: u32, rgba: Vec<u8>) -> ImageData {
    let mut data: Arc<[u8]> = Arc::from(rgba.into_boxed_slice());
    let limit = max_bitmap_side();
    while limit > 0 && w.max(h) > limit && w.max(h) > 1 {
        let (nw, nh, next) = crate::gpu::image_cache::downscale_half(w, h, &data);
        w = nw;
        h = nh;
        data = Arc::from(next.into_boxed_slice());
    }
    ImageData::with_mips(w, h, data)
}

/// Больше этого (байт RGBA на все кадры) анимация не декодируется:
/// показываются уже готовые кадры.
#[cfg(feature = "image")]
const MAX_ANIMATION_BYTES: usize = 512 << 20;

/// Анимированный GIF, WebP или APNG — все кадры. `None` — не анимация
/// (один кадр или другой формат): её декодирует обычный путь, с мипами.
#[cfg(feature = "image")]
fn decode_animation(bytes: &[u8]) -> Option<ImageData> {
    use image::AnimationDecoder;
    let cursor = || std::io::Cursor::new(bytes);
    let frames = match image::guess_format(bytes).ok()? {
        image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(cursor())
            .ok()?
            .into_frames(),
        image::ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(cursor()).ok()?;
            if !d.has_animation() {
                return None;
            }
            d.into_frames()
        }
        image::ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(cursor()).ok()?;
            if !d.is_apng().ok()? {
                return None;
            }
            d.apng().ok()?.into_frames()
        }
        _ => return None,
    };
    let limit = max_bitmap_side();
    let mut out: Vec<AnimFrame> = Vec::new();
    let mut size = (0, 0);
    let mut total = 0usize;
    for frame in frames {
        let Ok(frame) = frame else { break };
        let (n, d) = frame.delay().numer_denom_ms();
        let ms = if d == 0 { 0 } else { n / d };
        // Как в браузерах: задержка до 10 мс — «не задана», 100 мс.
        let ms = if ms <= 10 { 100 } else { ms };
        let buf = frame.into_buffer();
        let (mut w, mut h) = buf.dimensions();
        let mut data: Arc<[u8]> = Arc::from(buf.into_raw().into_boxed_slice());
        while limit > 0 && w.max(h) > limit && w.max(h) > 1 {
            let (nw, nh, next) = crate::gpu::image_cache::downscale_half(w, h, &data);
            (w, h) = (nw, nh);
            data = Arc::from(next.into_boxed_slice());
        }
        if out.is_empty() {
            size = (w, h);
        } else if (w, h) != size {
            break;
        }
        total += data.len();
        out.push(AnimFrame {
            rgba: data,
            delay: std::time::Duration::from_millis(ms as u64),
        });
        if total > MAX_ANIMATION_BYTES {
            break;
        }
    }
    match out.len() {
        0 => None,
        1 => Some(ImageData::with_mips(size.0, size.1, out.pop()?.rgba)),
        _ => {
            let mut data = ImageData::single_level(size.0, size.1, out[0].rgba.clone());
            data.anim = Some(Arc::new(Animation { frames: out }));
            Some(data)
        }
    }
}

/// Распознаёт SVG по корневому тегу, пропуская XML-пролог, DOCTYPE и
/// комментарии перед ним.
///
/// Раньше здесь был поиск подстроки `<svg` в первых 1024 байтах, и файл с
/// длинной шапкой-комментарием (у иконки synthos она заняла 2 КБ) переставал
/// опознаваться — картинка молча превращалась в плейсхолдер ошибки. Разбор
/// пролога надёжнее любого окна: тег ищется там, где он обязан быть по
/// XML-грамматике, а не в произвольном префиксе.
#[cfg(feature = "svg")]
fn looks_like_svg(bytes: &[u8]) -> bool {
    // BOM + всё, что разрешено перед корневым элементом.
    let mut rest = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    loop {
        rest = trim_ascii_start(rest);
        let close: &[u8] = if rest.starts_with(b"<?") {
            b"?>"
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else if rest.starts_with(b"<!") {
            // DOCTYPE: внутреннее подмножество `[ … ]` (сущности Adobe
            // Illustrator) может содержать '>' — пропускаем до `]>`.
            let bracket = rest.iter().position(|&b| b == b'[');
            let gt = rest.iter().position(|&b| b == b'>');
            match (bracket, gt) {
                (Some(b), Some(g)) if b < g => b"]>",
                _ => b">",
            }
        } else {
            return rest.len() >= 4 && rest[..4].eq_ignore_ascii_case(b"<svg");
        };
        match find(rest, close) {
            Some(i) => rest = &rest[i + close.len()..],
            None => return false,
        }
    }
}

#[cfg(feature = "svg")]
fn trim_ascii_start(bytes: &[u8]) -> &[u8] {
    let skip = bytes.iter().take_while(|b| b.is_ascii_whitespace()).count();
    &bytes[skip..]
}

#[cfg(feature = "svg")]
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Растеризовать SVG в RGBA (не премультиплицированный): наибольшая сторона —
/// `max_side` (0 — естественный размер, но не больше 2048 и не меньше 192 px).
/// Возвращает размер растра, пиксели и естественный размер документа.
/// Для программ, которым SVG нужен не виджетом, а кадром (рендер видео,
/// миниатюры, живой просмотр правки SVG).
#[cfg(feature = "svg")]
pub fn rasterize_svg(bytes: &[u8], max_side: u32) -> Result<(u32, u32, Vec<u8>, (u32, u32)), String> {
    use resvg::tiny_skia;
    use resvg::usvg;

    // системные шрифты — один раз на процесс: без них `<text>` в SVG не рисуется
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let mut opt = usvg::Options::default();
    opt.fontdb = FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            // общие семейства (sans-serif и т. д.) — на установленные шрифты:
            // по умолчанию fontdb ждёт Arial/Times New Roman, которых может не быть
            let has = |db: &usvg::fontdb::Database, name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
            let pick = |db: &usvg::fontdb::Database, list: &[&str]| list.iter().find(|n| has(db, n)).map(|n| n.to_string());
            if let Some(n) = pick(&db, &["Noto Sans", "DejaVu Sans", "Liberation Sans", "Cantarell", "Inter", "Roboto"]) {
                db.set_sans_serif_family(n);
            }
            if let Some(n) = pick(&db, &["Noto Serif", "DejaVu Serif", "Liberation Serif"]) {
                db.set_serif_family(n);
            }
            if let Some(n) = pick(&db, &["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono", "JetBrains Mono"]) {
                db.set_monospace_family(n);
            }
            Arc::new(db)
        })
        .clone();
    // семейство без указания в SVG — как sans-serif (а не Times New Roman)
    opt.font_family = "sans-serif".into();
    let tree = usvg::Tree::from_data(bytes, &opt).map_err(|e| format!("svg parse: {e}"))?;
    let size = tree.size();
    let side = size.width().max(size.height());
    let scale = if max_side > 0 {
        if side > 0.0 { max_side as f32 / side } else { 1.0 }
    } else {
        const MAX_PX: f32 = 2048.0;
        // Мелкие SVG (значки 16–48 px) растеризуются минимум в 192 px: увеличение
        // (док, масштаб интерфейса) не мылит, уменьшение сглаживают мипы.
        const MIN_PX: f32 = 192.0;
        if side > MAX_PX {
            MAX_PX / side
        } else if side > 0.0 && side < MIN_PX {
            MIN_PX / side
        } else {
            1.0
        }
    };
    let w_px = ((size.width() * scale).round() as u32).max(1);
    let h_px = ((size.height() * scale).round() as u32).max(1);
    let mut pixmap =
        tiny_skia::Pixmap::new(w_px, h_px).ok_or_else(|| format!("pixmap alloc {w_px}x{h_px}"))?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut rgba = pixmap.data().to_vec();
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            let inv = 255.0 / a as f32;
            px[0] = ((px[0] as f32 * inv).round() as u32).min(255) as u8;
            px[1] = ((px[1] as f32 * inv).round() as u32).min(255) as u8;
            px[2] = ((px[2] as f32 * inv).round() as u32).min(255) as u8;
        }
    }
    let natural = ((size.width().round() as u32).max(1), (size.height().round() as u32).max(1));
    Ok((w_px, h_px, rgba, natural))
}

#[cfg(feature = "svg")]
fn decode_svg(bytes: &[u8]) -> Result<ImageData, String> {
    let (w_px, h_px, rgba, natural) = rasterize_svg(bytes, 0)?;
    let mut data = ImageData::with_mips(w_px, h_px, Arc::<[u8]>::from(rgba.into_boxed_slice()));
    // растр крупнее документа (мелкий значок) — раскладке нужен естественный размер
    if w_px > natural.0 {
        data.natural = Some(natural);
    }
    Ok(data)
}

#[cfg(feature = "image-network")]
fn fetch_url_bytes(url: &str) -> Result<Vec<u8>, String> {
    if let Some(rest) = url.strip_prefix("data:") {
        return decode_data_url(rest);
    }
    if let Some(path) = url.strip_prefix("file://") {
        let decoded = percent_decode_path(path);
        return std::fs::read(&decoded).map_err(|e| format!("file://{}: {e}", decoded));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let mut response = ureq::get(url)
            .call()
            .map_err(|e| format!("HTTP {url}: {e}"))?;
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut response.body_mut().as_reader(), &mut buf)
            .map_err(|e| format!("HTTP body {url}: {e}"))?;
        return Ok(buf);
    }
    Err(format!("unsupported url scheme: {url}"))
}

#[cfg(feature = "image-network")]
fn decode_data_url(rest: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let comma = rest
        .find(',')
        .ok_or_else(|| "data: URL без запятой".to_string())?;
    let header = &rest[..comma];
    let payload = &rest[comma + 1..];
    let is_base64 = header.split(';').any(|p| p.eq_ignore_ascii_case("base64"));
    if is_base64 {
        base64::engine::general_purpose::STANDARD
            .decode(payload.as_bytes())
            .map_err(|e| format!("base64 decode: {e}"))
    } else {
        Ok(percent_decode_bytes(payload))
    }
}

#[cfg(feature = "image-network")]
fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(feature = "image-network")]
fn percent_decode_path(s: &str) -> String {
    String::from_utf8_lossy(&percent_decode_bytes(s)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, byte: u8) -> Vec<u8> {
        vec![byte; (width * height * 4) as usize]
    }

    /// Бюджет — глобальный, поэтому все проверки выгрузки в одном тесте.
    #[test]
    fn idle_images_evicted_over_budget_oldest_first() {
        let mut store = ImageStore::new();
        // 8×8 RGBA с мипами = 341 байт; бюджет вмещает одну картинку.
        set_idle_image_budget(400);
        let (a, _) = store.request_rgba("a", 8, 8, solid(8, 8, 1));
        let (b, _) = store.request_rgba("b", 8, 8, solid(8, 8, 2));
        let (c, _) = store.request_rgba("c", 8, 8, solid(8, 8, 3));
        let _ = store.take_pending_uploads();

        // Держатель есть — не выгружается.
        assert!(store.take_pending_frees().is_empty());
        store.release(a);
        assert!(
            store.take_pending_frees().is_empty(),
            "одна простаивающая влезает"
        );
        store.release(b);
        assert_eq!(
            store.take_pending_frees(),
            vec![a],
            "выгружается самая давняя"
        );
        assert_eq!(store.state_of(a), None);

        // Повторный запрос простаивающей снимает её с очереди выгрузки.
        let (b2, state) = store.request_rgba("b", 8, 8, solid(8, 8, 2));
        assert_eq!((b2, state), (b, ImageLoadState::Ready));
        store.release(c);
        assert!(store.take_pending_frees().is_empty());

        // Выгруженная грузится заново под новым handle.
        let (a2, _) = store.request_rgba("a", 8, 8, solid(8, 8, 1));
        assert_ne!(a2, a);

        // Двойной release не уводит счётчик в минус и не дублирует очередь.
        store.release(b2);
        store.release(b2);
        assert_eq!(store.take_pending_frees(), vec![c]);
        set_idle_image_budget(0);
    }

    #[test]
    fn request_rgba_returns_ready_handle() {
        let mut store = ImageStore::new();
        let (handle, state) = store.request_rgba("k1", 4, 4, solid(4, 4, 0));
        assert_eq!(state, ImageLoadState::Ready);
        assert_eq!(store.state_of(handle), Some(ImageLoadState::Ready));
        assert_eq!(store.dimensions(handle), Some((4, 4)));
        let uploads = store.take_pending_uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].0, handle);
        assert_eq!(uploads[0].1.rgba.len(), 64);
    }

    /// Новый стор (новая поверхность — меню открыто заново) получает уже
    /// декодированный файл сразу, а изменённый файл декодируется заново.
    #[cfg(feature = "svg")]
    #[test]
    fn decoded_file_is_shared_between_stores() {
        let dir = std::env::temp_dir().join(format!("syngui-decoded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("icon.svg");
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0f0"/></svg>"##;
        std::fs::write(&path, svg).unwrap();
        let src = ImageSource::Path(path.to_string_lossy().into_owned());

        let mut first = ImageStore::new();
        let (h, state) = first.request(&src);
        assert_eq!(state, ImageLoadState::Loading);
        let t = web_time::Instant::now();
        while first.state_of(h) != Some(ImageLoadState::Ready) && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            first.poll_bg();
        }

        let mut second = ImageStore::new();
        let (h2, state) = second.request(&src);
        assert_eq!(state, ImageLoadState::Ready, "из кэша — сразу готово");
        assert_eq!(second.dimensions(h2), Some((16, 16)));
        assert_eq!(second.take_pending_uploads().len(), 1);

        // Другой размер файла — отметка не совпала, грузится заново.
        std::fs::write(&path, [svg.as_slice(), b"\n"].concat()).unwrap();
        let mut third = ImageStore::new();
        assert_eq!(third.request(&src).1, ImageLoadState::Loading);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Анимированный GIF декодируется всеми кадрами, и стор меняет их по
    /// таймеру, пока картинку кто-то держит.
    #[cfg(feature = "image")]
    #[test]
    fn animated_gif_plays_frames() {
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut bytes = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut bytes);
            enc.set_repeat(Repeat::Infinite).unwrap();
            for c in [255u8, 0] {
                let buf = image::RgbaImage::from_pixel(4, 4, image::Rgba([c, 0, 0, 255]));
                let delay = image::Delay::from_numer_denom_ms(20, 1);
                enc.encode_frame(image::Frame::from_parts(buf, 0, 0, delay))
                    .unwrap();
            }
        }
        let data = decode_image_bytes(&bytes).unwrap();
        let anim = data.anim.clone().expect("анимация");
        assert_eq!(anim.frames.len(), 2);
        assert_eq!(anim.frames[0].delay, std::time::Duration::from_millis(20));
        assert_eq!(data.rgba[0], 255);

        let mut store = ImageStore::new();
        let (h, _) = store.request(&ImageSource::Bytes {
            key: "gif".into(),
            data: Arc::new(bytes),
        });
        let t = web_time::Instant::now();
        while store.state_of(h) != Some(ImageLoadState::Ready) && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            store.poll_bg();
        }
        let _ = store.take_pending_uploads();
        assert!(store.next_animation_frame().is_some());
        std::thread::sleep(std::time::Duration::from_millis(30));
        store.advance_animations();
        let up = store.take_pending_uploads();
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].1.rgba[0], 0, "второй кадр");
        // Без держателей — пауза.
        store.release(h);
        assert!(store.next_animation_frame().is_none());
    }

    #[test]
    fn upload_budget_takes_at_least_two_then_by_bytes() {
        let mut store = ImageStore::new();
        for i in 0..5 {
            store.request_rgba(&format!("k{i}"), 8, 8, solid(8, 8, 1));
        }
        // 8×8 с мипами ≈ 340 байт: в 10 байт — всё равно две.
        assert_eq!(store.take_pending_uploads_budget(10).len(), 2);
        assert_eq!(store.take_pending_uploads_budget(1 << 20).len(), 3);
    }

    #[test]
    fn update_rgba_overwrites_pending_upload_for_same_handle() {
        let mut store = ImageStore::new();
        let (handle, _) = store.request_rgba("video", 2, 2, solid(2, 2, 0x10));
        let _ = store.take_pending_uploads();

        store.update_rgba(handle, 2, 2, solid(2, 2, 0xAA));
        let uploads = store.take_pending_uploads();
        assert_eq!(uploads.len(), 1, "должен быть ровно один pending upload");
        assert_eq!(uploads[0].0, handle);
        assert!(uploads[0].1.rgba.iter().all(|&b| b == 0xAA));
        assert_eq!(store.state_of(handle), Some(ImageLoadState::Ready));
    }

    #[test]
    fn update_rgba_keeps_only_latest_frame_per_handle() {
        let mut store = ImageStore::new();
        let (handle, _) = store.request_rgba("video", 2, 2, solid(2, 2, 0x10));
        let _ = store.take_pending_uploads();

        store.update_rgba(handle, 2, 2, solid(2, 2, 0x20));
        store.update_rgba(handle, 2, 2, solid(2, 2, 0x30));
        let uploads = store.take_pending_uploads();
        assert_eq!(
            uploads.len(),
            1,
            "устаревший кадр не должен ждать в очереди"
        );
        assert!(
            uploads[0].1.rgba.iter().all(|&b| b == 0x30),
            "залиться должен последний кадр"
        );
    }

    #[test]
    fn update_rgba_can_change_dimensions() {
        let mut store = ImageStore::new();
        let (handle, _) = store.request_rgba("img", 4, 4, solid(4, 4, 0));
        let _ = store.take_pending_uploads();

        store.update_rgba(handle, 8, 6, solid(8, 6, 0));
        assert_eq!(store.dimensions(handle), Some((8, 6)));
        let uploads = store.take_pending_uploads();
        assert_eq!(uploads[0].1.width, 8);
        assert_eq!(uploads[0].1.height, 6);
        assert_eq!(uploads[0].1.rgba.len(), 8 * 6 * 4);
    }

    /// Незалитый кадр с местами и новый с местами — места складываются;
    /// смена размера или кадр целиком — заливка целиком.
    #[test]
    fn update_rgba_regions_merges_pending_places() {
        let mut store = ImageStore::new();
        let (handle, _) = store.request_rgba("live", 4, 4, solid(4, 4, 0));
        let _ = store.take_pending_uploads();
        store.update_rgba_regions(handle, 4, 4, solid(4, 4, 1), vec![[0, 0, 1, 1]]);
        store.update_rgba_regions(handle, 4, 4, solid(4, 4, 2), vec![[2, 2, 1, 1]]);
        let up = store.take_pending_uploads();
        assert_eq!(up[0].1.regions, Some(vec![[0, 0, 1, 1], [2, 2, 1, 1]]));
        store.update_rgba(handle, 4, 4, solid(4, 4, 3));
        store.update_rgba_regions(handle, 4, 4, solid(4, 4, 4), vec![[1, 1, 1, 1]]);
        assert_eq!(store.take_pending_uploads()[0].1.regions, None);
        store.update_rgba_regions(handle, 8, 4, solid(8, 4, 5), vec![[1, 1, 1, 1]]);
        assert_eq!(store.take_pending_uploads()[0].1.regions, None);
    }

    #[test]
    fn update_rgba_unknown_handle_is_noop() {
        let mut store = ImageStore::new();
        store.update_rgba(ImageHandle(999), 1, 1, solid(1, 1, 0));
        assert!(store.take_pending_uploads().is_empty());
        assert_eq!(store.state_of(ImageHandle(999)), None);
    }

    #[test]
    fn handle_to_key_index_used_for_state_of() {
        let mut store = ImageStore::new();
        let (h1, _) = store.request_rgba("a", 2, 2, solid(2, 2, 0));
        let (h2, _) = store.request_rgba("b", 3, 3, solid(3, 3, 0));
        assert_ne!(h1, h2);
        assert_eq!(store.state_of(h1), Some(ImageLoadState::Ready));
        assert_eq!(store.state_of(h2), Some(ImageLoadState::Ready));
        assert_eq!(store.dimensions(h1), Some((2, 2)));
        assert_eq!(store.dimensions(h2), Some((3, 3)));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn looks_like_svg_recognizes_xml_and_raw_tag() {
        assert!(looks_like_svg(b"<?xml version=\"1.0\"?><svg/>"));
        assert!(looks_like_svg(b"<svg width=\"10\"/>"));
        assert!(looks_like_svg(b"  \n<SVG xmlns=\"...\"/>"));
        assert!(looks_like_svg(b"\xEF\xBB\xBF<svg/>"));
        assert!(!looks_like_svg(b"<html><body/></html>"));
        assert!(!looks_like_svg(&[0x89, 0x50, 0x4E, 0x47]));
    }

    /// Шапка-комментарий длиннее любого фиксированного окна сниффинга: именно
    /// на ней ломалась иконка synthos.
    #[cfg(feature = "svg")]
    #[test]
    fn looks_like_svg_skips_long_leading_comment() {
        let mut bytes = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!--\n".to_vec();
        bytes.extend(std::iter::repeat(b'x').take(4096));
        bytes.extend_from_slice(b"\n-->\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
        assert!(looks_like_svg(&bytes));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn looks_like_svg_skips_doctype() {
        assert!(looks_like_svg(
            b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"svg11.dtd\">\n<svg/>"
        ));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn looks_like_svg_skips_doctype_internal_subset() {
        assert!(looks_like_svg(
            b"<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.0//EN\" \"svg10.dtd\" [\n\t<!ENTITY ns_flows \"http://ns.adobe.com/Flows/1.0/\">\n]>\n<svg/>"
        ));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn looks_like_svg_rejects_unterminated_comment() {
        assert!(!looks_like_svg(b"<!-- comment never closed <svg/>"));
    }

    #[cfg(feature = "svg")]
    #[test]
    fn decode_image_bytes_renders_svg_to_rgba() {
        let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#ff0000"/></svg>"##;
        let data = decode_image_bytes(svg).expect("должен распарсить и отрендерить SVG");
        // Растр — с запасом под увеличение, размер для раскладки — исходный.
        assert_eq!(data.width, 192);
        assert_eq!(data.height, 192);
        assert_eq!(data.natural, Some((32, 32)));
        assert_eq!(data.rgba.len(), 192 * 192 * 4);
        let has_red = data
            .rgba
            .chunks_exact(4)
            .any(|p| p[0] > 200 && p[1] < 50 && p[2] < 50 && p[3] == 255);
        assert!(has_red, "ожидаем красный пиксель в результате рендера");
    }

    #[cfg(feature = "svg")]
    #[test]
    fn decode_image_bytes_caps_oversized_svg() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4096" height="4096"><rect width="100%" height="100%" fill="#000"/></svg>"##;
        let data = decode_image_bytes(svg).expect("oversized svg должен растеризоваться");
        assert_eq!(data.width, 2048);
        assert_eq!(data.height, 2048);
    }
}

#[cfg(test)]
mod yuv_tests {
    use super::*;

    /// Перевод, как в `yuv.wgsl`: rgb = M · (yuv − off).
    fn rgb(f: &YuvFrame, y: u8, cb: u8, cr: u8) -> [f32; 3] {
        let u = f.shader_uniform();
        let v = [
            y as f32 / 255.0 - u[12],
            cb as f32 / 255.0 - u[13],
            cr as f32 / 255.0 - u[14],
        ];
        let row = |i: usize| {
            (u[i * 4] * v[0] + u[i * 4 + 1] * v[1] + u[i * 4 + 2] * v[2]).clamp(0.0, 1.0)
        };
        [row(0), row(1), row(2)]
    }

    fn frame(matrix: YuvMatrix, full_range: bool) -> YuvFrame {
        YuvFrame {
            layout: YuvLayout::Nv12,
            matrix,
            full_range,
            hdr: None,
            width: 2,
            height: 2,
            data: Arc::from(vec![0u8; 6]),
            dmabuf: None,
        }
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
    }

    #[test]
    fn tv_range_white_black_and_bt709_red() {
        let f = frame(YuvMatrix::Bt709, false);
        assert!(near(rgb(&f, 235, 128, 128), [1.0, 1.0, 1.0]));
        assert!(near(rgb(&f, 16, 128, 128), [0.0, 0.0, 0.0]));
        // Красный BT.709 в ТВ-диапазоне: Y 63, Cb 102, Cr 240.
        assert!(
            near(rgb(&f, 63, 102, 240), [1.0, 0.0, 0.0]),
            "{:?}",
            rgb(&f, 63, 102, 240)
        );
        assert_eq!(f.shader_uniform()[15], 1.0, "NV12 помечен для шейдера");
    }

    #[test]
    fn full_range_bt601_green() {
        let f = frame(YuvMatrix::Bt601, true);
        // Зелёный BT.601 полного диапазона: Y 150, Cb 44, Cr 21.
        assert!(
            near(rgb(&f, 150, 44, 21), [0.0, 1.0, 0.0]),
            "{:?}",
            rgb(&f, 150, 44, 21)
        );
    }

    #[test]
    fn planes_split() {
        let f = YuvFrame {
            layout: YuvLayout::I420,
            matrix: YuvMatrix::Bt601,
            full_range: false,
            hdr: None,
            width: 3,
            height: 3,
            data: Arc::from((0..17u8).collect::<Vec<_>>()),
            dmabuf: None,
        };
        assert_eq!(YuvFrame::byte_len(YuvLayout::I420, 3, 3), 17);
        assert_eq!(f.y_plane(), &(0..9).collect::<Vec<u8>>()[..]);
        let (u, v) = f.chroma_planes();
        assert_eq!(u, &[9, 10, 11, 12]);
        assert_eq!(v.unwrap(), &[13, 14, 15, 16]);
    }
}

/// JPEG с EXIF Orientation = 6 (так хранят снимки камеры телефона)
/// показывается повёрнутым на 90° по часовой.
#[cfg(all(test, feature = "image"))]
#[test]
fn jpeg_exif_orientation() {
    let path = format!(
        "{}/tests/fixtures/heif/exif6.jpg",
        env!("CARGO_MANIFEST_DIR")
    );
    let data = decode_image_bytes(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!((data.width, data.height), (48, 64));
    assert_eq!(image_file_size(&path), Some((48, 64)));
    // Слева вверху — синий (был внизу слева), справа вверху — красный.
    assert!(
        data.rgba[2] > 180 && data.rgba[0] < 80,
        "{:?}",
        &data.rgba[..4]
    );
    let i = (47 * 4) as usize;
    assert!(
        data.rgba[i] > 180 && data.rgba[i + 2] < 80,
        "{:?}",
        &data.rgba[i..i + 4]
    );
}

/// HEIF/AVIF: размеры, поворот (irot), 10 бит и альфа сверяются с эталоном
/// `heif-dec` → PNG (tests/fixtures/heif/ref_*.png).
#[cfg(all(test, feature = "heif"))]
mod heif_tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!("{}/tests/fixtures/heif/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn check(file: &str) {
        let bytes = fixture(file);
        let data = decode_image_bytes(&bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
        let reference =
            image::load_from_memory(&fixture(&format!("ref_{}.png", file.replace('.', "_"))))
                .unwrap()
                .to_rgba8();
        assert_eq!(
            (data.width, data.height),
            reference.dimensions(),
            "{file}: размер"
        );
        let path = format!("{}/tests/fixtures/heif/{file}", env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            image_file_size(&path),
            Some(reference.dimensions()),
            "{file}: размер по заголовку"
        );
        let worst = data
            .rgba
            .iter()
            .zip(reference.as_raw())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 2, "{file}: расхождение с heif-dec до {worst}");
    }

    #[test]
    fn heic_rotated() {
        check("rot.heic");
        // Поворот на 90° по часовой: слева вверху синий, справа вверху красный.
        let data = decode_image_bytes(&fixture("rot.heic")).unwrap();
        let px = |x: u32, y: u32| {
            let i = ((y * data.width + x) * 4) as usize;
            [data.rgba[i], data.rgba[i + 1], data.rgba[i + 2]]
        };
        assert!(px(2, 2)[2] > 200 && px(2, 2)[0] < 60, "{:?}", px(2, 2));
        assert!(
            px(data.width - 3, 2)[0] > 200,
            "{:?}",
            px(data.width - 3, 2)
        );
    }

    #[test]
    fn heic_10bit() {
        check("deep.heic");
    }

    #[test]
    fn heic_alpha() {
        check("alpha.heic");
        let data = decode_image_bytes(&fixture("alpha.heic")).unwrap();
        assert!(data.rgba[3].abs_diff(128) <= 1, "альфа {}", data.rgba[3]);
    }

    /// Настоящие фото: `SYNGUI_HEIF_SAMPLES=<папка> cargo test … -- --ignored`,
    /// рядом с каждым `x.heic` — эталон `x.png` от `heif-dec`.
    #[test]
    #[ignore]
    fn samples_from_env() {
        let dir = std::env::var("SYNGUI_HEIF_SAMPLES").expect("SYNGUI_HEIF_SAMPLES");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "heic" | "heif" | "avif") {
                continue;
            }
            let data = decode_image_bytes(&std::fs::read(&path).unwrap()).unwrap();
            let reference = image::open(path.with_extension("png")).unwrap().to_rgba8();
            assert_eq!(
                (data.width, data.height),
                reference.dimensions(),
                "{path:?}"
            );
            assert_eq!(
                image_file_size(path.to_str().unwrap()),
                Some(reference.dimensions()),
                "{path:?}"
            );
            let worst = data
                .rgba
                .iter()
                .zip(reference.as_raw())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(worst <= 2, "{path:?}: расхождение {worst}");
            eprintln!("{path:?}: {}x{} ok", data.width, data.height);
            seen += 1;
        }
        assert!(seen > 0);
    }

    #[test]
    fn avif() {
        check("quad.avif");
        check("deep.avif");
        check("alpharot.avif");
    }
}
