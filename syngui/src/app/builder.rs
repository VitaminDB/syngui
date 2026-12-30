use super::{GpuBackend, GpuPowerPreference};
use crate::core::Color;
use crate::mss::{load_stylesheet, parse_stylesheet_str, StyleEngine, StyleSheet};
use crate::signal::RwSignal;
use crate::widget::{BuildContext, Widget};

/// Настройки дополнительного окна: при старте — [`AppBuilder::add_window`],
/// во время работы — [`open_window`](crate::app::open_window).
///
/// Окно получает ту же таблицу стилей, тему и масштаб, что и главное, и своё
/// дерево виджетов, оверлеи, фокус, IME, курсор; запросы окна из его дерева
/// (перетаскивание за `WindowDragRegion`, `WindowResizeRegion`, кнопки
/// `SystemWindowControls`, `EventContext::close_window`) действуют на него.
#[derive(Clone)]
pub struct WindowConfig {
    pub name: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub position: Option<(i32, i32)>,
    pub offset_from_main: Option<(i32, i32)>,
    pub decorations: bool,
    /// Прозрачная поверхность (своя рамка со скруглёнными углами, CSD):
    /// фон рисует корень, углы за скруглением остаются прозрачными.
    pub transparent: bool,
    pub maximized: bool,
    pub resizable: bool,
    /// Сигнал состояния окна (развёрнуто / полноэкранно / в фокусе) — как
    /// [`AppBuilder::with_window_state`] у главного. Без него окно заводит
    /// свой: [`WindowHandle::state`](crate::app::WindowHandle::state).
    pub window_state: Option<RwSignal<crate::window::WindowState>>,
    /// Окно закрылось — см. [`WindowConfig::on_close`].
    pub on_close: Option<std::rc::Rc<dyn Fn()>>,
    /// Проверка перед закрытием пользователем — см.
    /// [`WindowConfig::on_close_request`].
    pub close_guard: Option<std::rc::Rc<dyn Fn() -> bool>>,
}

impl std::fmt::Debug for WindowConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowConfig")
            .field("name", &self.name)
            .field("title", &self.title)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("min_width", &self.min_width)
            .field("min_height", &self.min_height)
            .field("position", &self.position)
            .field("offset_from_main", &self.offset_from_main)
            .field("decorations", &self.decorations)
            .field("transparent", &self.transparent)
            .field("maximized", &self.maximized)
            .field("resizable", &self.resizable)
            .field("on_close", &self.on_close.is_some())
            .field("close_guard", &self.close_guard.is_some())
            .finish()
    }
}

impl WindowConfig {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: String::new(),
            width: 400,
            height: 300,
            min_width: 100,
            min_height: 100,
            position: None,
            offset_from_main: None,
            decorations: true,
            transparent: false,
            maximized: false,
            resizable: true,
            window_state: None,
            on_close: None,
            close_guard: None,
        }
    }

    /// Без системной рамки — свой заголовок (`WindowDragRegion`,
    /// `SystemWindowControls`, `WindowResizeRegion`), как
    /// [`AppBuilder::frameless`] у главного.
    pub fn frameless(mut self) -> Self {
        self.decorations = false;
        self
    }

    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Сигнал состояния окна (развёрнуто / полноэкранно / в фокусе) — для
    /// значка «развернуть/восстановить» своего заголовка.
    pub fn with_window_state(mut self, signal: RwSignal<crate::window::WindowState>) -> Self {
        self.window_state = Some(signal);
        self
    }

    /// Колбэк после закрытия окна (✕, Alt+F4, [`close_window`](crate::app::close_window),
    /// `EventContext::close_window`) — приложение убирает своё состояние.
    /// Зовётся на главном потоке; дерево окна и его эффекты уже освобождены.
    pub fn on_close(mut self, f: impl Fn() + 'static) -> Self {
        self.on_close = Some(std::rc::Rc::new(f));
        self
    }

    /// Проверка перед закрытием окна пользователем (✕, Alt+F4,
    /// `EventContext::close_window`): `false` — окно остаётся. Программное
    /// [`close_window`](crate::app::close_window) её не спрашивает.
    pub fn on_close_request(mut self, guard: impl Fn() -> bool + 'static) -> Self {
        self.close_guard = Some(std::rc::Rc::new(guard));
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.min_width = width;
        self.min_height = height;
        self
    }

    pub fn position(mut self, x: i32, y: i32) -> Self {
        self.position = Some((x, y));
        self
    }

    pub fn offset_from_main(mut self, dx: i32, dy: i32) -> Self {
        self.offset_from_main = Some((dx, dy));
        self
    }

    pub fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }
}

#[cfg(target_os = "android")]
pub use android_activity::AndroidApp;

pub struct AppBuilder {
    pub(super) title: String,
    pub(super) app_id: Option<String>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) min_width: u32,
    pub(super) min_height: u32,
    pub(super) background_color: Color,
    /// `.background(...)` вызван явно — его яркость годится как запасной признак тёмной темы.
    pub(super) background_explicit: bool,
    pub(super) edge_to_edge: bool,
    pub(super) vsync: bool,
    pub(super) frame_limit: u32,
    pub(super) keep_warm: Option<std::time::Duration>,
    pub(super) stylesheet: Option<StyleSheet>,
    pub(super) light_stylesheet: Option<StyleSheet>,
    pub(super) dark_stylesheet: Option<StyleSheet>,
    pub(super) theme_state: Option<RwSignal<bool>>,
    pub(super) font_url: Option<String>,
    pub(super) emoji_font_url: Option<String>,
    pub(super) fallback_font_urls: Vec<String>,
    pub(super) bold_font_url: Option<String>,
    pub(super) additional_stylesheets: Vec<StyleSheet>,
    pub(super) gpu_backend: GpuBackend,
    pub(super) gpu_power: GpuPowerPreference,
    pub(super) font_family: Option<String>,
    pub(super) icon_font_data: Option<&'static [u8]>,
    /// Подключить Font Awesome рядом с иконочным шрифтом (`icon_fonts::fa`).
    pub(super) font_awesome: bool,
    pub(super) maximized: bool,
    pub(super) debug_overlay: bool,
    pub(super) staging_belt: bool,
    pub(super) devtools: bool,
    pub(super) dynamic_theme_mss: Option<RwSignal<String>>,
    /// `dynamic_theme_mss` — вся таблица стилей окна (`with_live_styles`):
    /// при смене она заменяет базовую, а не дописывается поверх неё.
    pub(super) dynamic_replaces_base: bool,
    pub(super) theme_transition: Option<(std::time::Duration, crate::animation::Easing)>,
    pub(super) system_appearance: Option<RwSignal<crate::appearance::SystemAppearance>>,
    pub(super) backdrop: Option<RwSignal<crate::window::BackdropConfig>>,
    pub(super) window_state: Option<RwSignal<crate::window::WindowState>>,
    #[cfg(feature = "splash")]
    pub(super) splash_config: Option<super::splash::SplashConfig>,
    #[cfg(target_os = "android")]
    pub(super) android_app: Option<AndroidApp>,
    pub(super) extra_windows: Vec<(
        WindowConfig,
        Box<dyn FnOnce(&mut BuildContext) -> Box<dyn Widget>>,
    )>,
    pub(super) sticky_threshold: Option<f32>,
    /// Явный override интервала двойного клика. `None` = взять из настройки
    /// ОС/DE в рантайме ([`crate::input::resolve_double_click_interval`]).
    pub(super) double_click_interval: Option<std::time::Duration>,
    pub(super) decorations: bool,
    pub(super) transparent: bool,
    /// Android: рисовать ли под вырезом камеры (см. [`AppBuilder::draw_under_cutout`]).
    pub(super) draw_under_cutout: bool,
    pub(super) fullscreen: bool,
    pub(super) width_ratio: Option<f32>,
    pub(super) height_ratio: Option<f32>,
    pub(super) window_icon_png: Option<Vec<u8>>,
    pub(super) tray_config: Option<crate::app::tray::TrayConfig>,
    pub(super) single_instance_id: Option<String>,
    /// Не создавать окно при старте: приложение работает в фоне, окно
    /// появится по [`show_main_window`](crate::app::show_main_window).
    pub(super) start_hidden: bool,
    /// Закрытие окна прячет его (как с треем), процесс продолжает работать.
    pub(super) hide_on_close: bool,
    /// Спросить приложение перед закрытием окна: `false` — закрытие отменено.
    pub(super) close_guard: Option<CloseGuard>,
    /// Web: клавиши F1–F12, которые получает приложение (остальные — браузеру).
    pub(super) captured_function_keys: crate::input::FunctionKeys,
    /// Стартовый масштаб интерфейса поверх системного DPI — см.
    /// [`crate::scale`].
    pub(super) ui_scale: f32,
    /// «Дизайнерское» разрешение (TV/киоск): интерфейс масштабируется так,
    /// чтобы логический вьюпорт целиком вмещал эти размеры — см.
    /// [`AppBuilder::design_size`].
    pub(super) design_size: Option<(f32, f32)>,
    pub(super) design_size_portrait: Option<(f32, f32)>,
    pub(super) builtin_keyboard: bool,
}

/// Проверка перед закрытием окна. Вызывается на главном потоке, поэтому
/// внутри доступны сигналы приложения.
pub type CloseGuard = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

impl AppBuilder {
    pub fn new() -> Self {
        Self {
            title: "SYNGUI Application".to_string(),
            app_id: None,
            width: 1280,
            height: 720,
            min_width: 400,
            min_height: 300,
            background_color: Color::from_hex("#F9FAFB"),
            background_explicit: false,
            edge_to_edge: false,
            vsync: true,
            frame_limit: 0,
            keep_warm: None,
            stylesheet: None,
            light_stylesheet: None,
            dark_stylesheet: None,
            theme_state: None,
            font_url: None,
            emoji_font_url: None,
            fallback_font_urls: Vec::new(),
            bold_font_url: None,
            font_family: None,
            icon_font_data: None,
            font_awesome: false,
            additional_stylesheets: Vec::new(),
            gpu_backend: GpuBackend::Auto,
            // Встроенная карта по умолчанию: обычное окно на гибридном ноутбуке не будит дискретную,
            // не занимает её видеопамять (нужна нейросетям) и не копирует кадр между картами.
            // Игры и плееры просят дискретную явно: `.gpu_power(GpuPowerPreference::HighPerformance)`.
            #[cfg(feature = "engine3d")]
            gpu_power: GpuPowerPreference::HighPerformance,
            #[cfg(not(feature = "engine3d"))]
            gpu_power: GpuPowerPreference::LowPower,
            maximized: false,
            debug_overlay: false,
            staging_belt: false,
            devtools: false,
            dynamic_theme_mss: None,
            dynamic_replaces_base: false,
            theme_transition: None,
            system_appearance: None,
            backdrop: None,
            window_state: None,
            #[cfg(feature = "splash")]
            splash_config: None,
            #[cfg(target_os = "android")]
            android_app: None,
            extra_windows: Vec::new(),
            sticky_threshold: None,
            double_click_interval: None,
            decorations: true,
            transparent: false,
            draw_under_cutout: false,
            fullscreen: false,
            width_ratio: None,
            height_ratio: None,
            window_icon_png: None,
            tray_config: None,
            single_instance_id: None,
            start_hidden: false,
            hide_on_close: false,
            close_guard: None,
            captured_function_keys: crate::input::FunctionKeys::NONE,
            ui_scale: 1.0,
            design_size: None,
            design_size_portrait: None,
            builtin_keyboard: cfg!(feature = "no-system-ime"),
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Идентификатор приложения для рабочего стола (`app_id` на Wayland,
    /// `WM_CLASS` на X11): имя `.desktop`-файла без расширения. По нему
    /// панель задач берёт иконку и группирует окна.
    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = Some(app_id.into());
        self
    }

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.min_width = width;
        self.min_height = height;
        self
    }

    pub fn background(mut self, color: Color) -> Self {
        self.background_color = color;
        self.background_explicit = true;
        self
    }

    /// Корневой элемент занимает всё окно, включая safe area (вырез камеры,
    /// статусбар, жестовую панель Android). По умолчанию корень отодвинут на
    /// safe area, а полосы под ней заливаются цветом [`background`](Self::background),
    /// который не может меняться вместе с фоном приложения (градиент, тема
    /// уровня в игре). В режиме edge-to-edge приложение само рисует фон на
    /// весь экран, а интерактивное содержимое держит внутри
    /// [`crate::viewport::safe_area`].
    pub fn edge_to_edge(mut self, enabled: bool) -> Self {
        self.edge_to_edge = enabled;
        self
    }

    pub fn builtin_keyboard(mut self, enabled: bool) -> Self {
        self.builtin_keyboard = enabled;
        self
    }

    pub fn vsync(mut self, enabled: bool) -> Self {
        self.vsync = enabled;
        self
    }

    pub fn frame_limit(mut self, fps: u32) -> Self {
        self.frame_limit = fps;
        self
    }

    /// «Подогрев» GPU: если кадров не было дольше `interval`, рисуется
    /// пустой кадр. Нужен на устройствах с агрессивным DVFS (Android TV):
    /// после паузы в несколько сотен миллисекунд GPU уходит на низкую
    /// частоту, и первые кадры после нажатия пульта рисуются в 3–4 раза
    /// дольше (на Mali-G52 — 90 ms вместо 25). Для tv_rezka — 250 ms:
    /// ~6 % GPU в простое против отзывчивости навигации. На батарейных
    /// устройствах не включать.
    pub fn keep_warm_interval(mut self, interval: std::time::Duration) -> Self {
        self.keep_warm = Some(interval);
        self
    }

    /// Масштаб интерфейса поверх системного DPI: 1.25 — «125%», всё
    /// приложение крупнее, логический вьюпорт соответственно меньше.
    /// В рантайме меняется через [`crate::scale::set_ui_scale`].
    pub fn ui_scale(mut self, scale: f32) -> Self {
        self.ui_scale = scale;
        self
    }

    /// Разрешение, под которое свёрстан интерфейс (например 1920×1080 для
    /// Android TV). Пользовательский масштаб подбирается автоматически при
    /// создании окна и каждом resize так, чтобы логический вьюпорт вмещал
    /// `width`×`height` (по меньшей из сторон): на 4K-панели с DPI 2.0 и
    /// логическими 960×540 масштаб станет 0.5, и раскладка в «дизайнерских»
    /// пикселях займёт весь экран. Перекрывает [`AppBuilder::ui_scale`].
    pub fn design_size(mut self, width: f32, height: f32) -> Self {
        self.design_size = Some((width.max(1.0), height.max(1.0)));
        self
    }

    /// Дизайнерское разрешение для портретной ориентации: пока логический
    /// вьюпорт выше, чем шире (телефон повернули), масштаб подбирается под
    /// него, а не под [`AppBuilder::design_size`]. Без него альбомное
    /// разрешение 1920×1080 на узком экране дало бы интерфейс втрое мельче.
    /// Раскладку под ориентацию приложение выбирает само — по
    /// [`crate::viewport_size`] (`width < height`).
    pub fn design_size_portrait(mut self, width: f32, height: f32) -> Self {
        self.design_size_portrait = Some((width.max(1.0), height.max(1.0)));
        self
    }

    pub fn staging_belt(mut self, enabled: bool) -> Self {
        self.staging_belt = enabled;
        self
    }

    pub fn with_styles<P: AsRef<std::path::Path>>(mut self, path: P) -> Self {
        match load_stylesheet(path) {
            Ok(stylesheet) => {
                self.stylesheet = Some(stylesheet);
            }
            Err(e) => {
                log::warn!("Failed to load stylesheet: {}", e);
            }
        }
        self
    }

    pub fn with_styles_str(mut self, content: &str) -> Self {
        match parse_stylesheet_str(content) {
            Ok(stylesheet) => {
                self.stylesheet = Some(stylesheet);
            }
            Err(e) => {
                log::warn!("Failed to parse stylesheet: {:?}", e);
            }
        }
        self
    }

    pub fn with_theme_styles(mut self, light: &str, dark: &str, theme: RwSignal<bool>) -> Self {
        match parse_stylesheet_str(light) {
            Ok(ss) => {
                self.light_stylesheet = Some(ss);
            }
            Err(e) => log::warn!("Failed to parse light stylesheet: {:?}", e),
        }
        match parse_stylesheet_str(dark) {
            Ok(ss) => {
                self.dark_stylesheet = Some(ss);
            }
            Err(e) => log::warn!("Failed to parse dark stylesheet: {:?}", e),
        }
        self.theme_state = Some(theme);
        self
    }

    pub fn with_additional_styles_str(mut self, content: &str) -> Self {
        match parse_stylesheet_str(content) {
            Ok(stylesheet) => {
                self.additional_stylesheets.push(stylesheet);
            }
            Err(e) => {
                log::warn!("Failed to parse additional stylesheet: {:?}", e);
            }
        }
        self
    }

    pub fn with_additional_styles<P: AsRef<std::path::Path>>(mut self, path: P) -> Self {
        match load_stylesheet(path) {
            Ok(stylesheet) => {
                self.additional_stylesheets.push(stylesheet);
            }
            Err(e) => {
                log::warn!("Failed to load additional stylesheet: {}", e);
            }
        }
        self
    }

    pub fn with_dynamic_theme(mut self, signal: RwSignal<String>) -> Self {
        self.dynamic_theme_mss = Some(signal);
        self
    }

    /// Вся таблица стилей окна из сигнала: сразу при запуске и заново при
    /// каждом его изменении (живая смена темы). В отличие от
    /// `with_styles_str` + `with_dynamic_theme` с тем же текстом, таблица не
    /// удваивается: новая заменяет прежнюю. Дополнительные таблицы
    /// (`with_additional_styles`) остаются поверх.
    pub fn with_live_styles(mut self, signal: RwSignal<String>) -> Self {
        let initial = signal.get_untracked();
        self = self.with_styles_str(&initial);
        self.dynamic_theme_mss = Some(signal);
        self.dynamic_replaces_base = true;
        self
    }

    /// Плавная смена темы: при замене таблицы стилей (`with_theme_styles`,
    /// `with_dynamic_theme`) изменившиеся цвета перетекают за `ms`
    /// миллисекунд, а не меняются скачком.
    pub fn with_theme_transition(mut self, ms: u32) -> Self {
        self.theme_transition = Some((
            std::time::Duration::from_millis(ms as u64),
            crate::animation::Easing::EMPHASIZED,
        ));
        self
    }

    /// Держит сигнал в согласии с системным оформлением рабочего стола:
    /// светлая/тёмная схема, акцент DE, повышенный контраст, reduced-motion.
    ///
    /// Значение выставляется до построения дерева виджетов, поэтому приложение
    /// стартует уже в системной теме, а дальше обновляется на каждое изменение
    /// настроек (на Linux — сигнал портала, на Windows/macOS — winit
    /// `ThemeChanged`). Приложение обычно связывает его с
    /// [`with_dynamic_theme`](Self::with_dynamic_theme) через свой `create_effect`.
    pub fn with_system_appearance(
        mut self,
        signal: RwSignal<crate::appearance::SystemAppearance>,
    ) -> Self {
        self.system_appearance = Some(signal);
        self
    }

    /// Просит композитор размывать фон за окном («стекло»), пока сигнал этого
    /// требует. Работает только у прозрачного окна
    /// ([`transparent`](Self::transparent)) и там, где такой эффект вообще есть
    /// — сейчас это KWin (Wayland и X11); в остальных окружениях запрос молча
    /// игнорируется, окно остаётся просто прозрачным.
    pub fn with_backdrop(mut self, signal: RwSignal<crate::window::BackdropConfig>) -> Self {
        self.backdrop = Some(signal);
        self
    }

    /// Держит сигнал в согласии с состоянием окна (развёрнуто / во весь экран /
    /// в фокусе). Приложению это нужно там, где оформление зависит от состояния:
    /// геометрия «шелла» под размытие, иконка «восстановить» у кнопки окна,
    /// приглушённые кнопки неактивного окна.
    pub fn with_window_state(mut self, signal: RwSignal<crate::window::WindowState>) -> Self {
        self.window_state = Some(signal);
        self
    }

    pub fn with_font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Шрифт приложения под именем семейства: MSS `font-family: "<family>"`
    /// рисует им текст на любой платформе (на Android — тоже). Можно звать
    /// несколько раз: разные семейства или начертания одного (обычное,
    /// жирное). Переменный шрифт отдаёт насыщенность осью `wght`. Глифы,
    /// которых в шрифте нет, берутся из основного шрифта и фолбэков.
    /// См. [`crate::text::register_font`].
    pub fn with_font_data(self, family: &str, data: &'static [u8]) -> Self {
        crate::text::register_font(family, data);
        self
    }

    /// [`with_font_data`](Self::with_font_data) из байтов в памяти.
    pub fn with_font_bytes(self, family: &str, data: Vec<u8>) -> Self {
        crate::text::register_font(family, data);
        self
    }

    /// [`with_font_data`](Self::with_font_data) из файла; ошибка чтения — в лог.
    pub fn with_font_file(self, family: &str, path: impl AsRef<std::path::Path>) -> Self {
        let path = path.as_ref();
        if let Err(e) = crate::text::register_font_file(family, path) {
            log::warn!("with_font_file({family:?}, {}): {e}", path.display());
        }
        self
    }

    pub fn with_font_url(mut self, url: impl Into<String>) -> Self {
        self.font_url = Some(url.into());
        self
    }

    /// wasm: жирное начертание основного шрифта (`font-weight: 600` и выше, а также
    /// жирные буквы, которых нет в семействах приложения). Без него жирный текст
    /// рисуется обычным. Загрузка не задерживает первый кадр.
    pub fn with_bold_font_url(mut self, url: impl Into<String>) -> Self {
        self.bold_font_url = Some(url.into());
        self
    }

    pub fn with_emoji_font_url(mut self, url: impl Into<String>) -> Self {
        self.emoji_font_url = Some(url.into());
        self
    }

    /// wasm: a font fetched from `url` and registered as a CJK fallback face
    /// (see `FontAtlas::add_fallback_font`). May be called several times; the
    /// faces are tried in this order. Fetching does not delay the first frame.
    pub fn with_fallback_font_url(mut self, url: impl Into<String>) -> Self {
        self.fallback_font_urls.push(url.into());
        self
    }

    pub fn with_icon_font(mut self, data: &'static [u8]) -> Self {
        self.icon_font_data = Some(data);
        self
    }

    /// Значки Font Awesome 6 (Solid, Regular, Brands) вместе с основным иконочным
    /// шрифтом (Material): символы — `syngui::text::icon_fonts::fa::solid(0xF015)` и т. п.
    #[cfg(feature = "font-awesome")]
    pub fn with_font_awesome(mut self) -> Self {
        self.font_awesome = true;
        self
    }

    pub fn gpu_backend(mut self, backend: GpuBackend) -> Self {
        self.gpu_backend = backend;
        self
    }

    /// Какую видеокарту просить у wgpu. По умолчанию `LowPower` (встроенная, если есть);
    /// `HighPerformance` — дискретная, для игр и тяжёлой графики.
    pub fn gpu_power(mut self, power: GpuPowerPreference) -> Self {
        self.gpu_power = power;
        self
    }

    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    pub fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    pub fn frameless(self) -> Self {
        self.decorations(false)
    }

    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Android: занимать ли полосу с вырезом камеры. По умолчанию вырез
    /// исключается из безопасной области — в альбомной ориентации это
    /// чёрное поле во весь бок экрана. Полноэкранным приложениям (плеер,
    /// галерея, игра) оно не нужно: картинка идёт от края до края, а
    /// «дырка» камеры приходится на фон.
    pub fn draw_under_cutout(mut self, under: bool) -> Self {
        self.draw_under_cutout = under;
        self
    }

    /// Полноэкранный режим при запуске. В браузере не применяется: Fullscreen
    /// API требует действия пользователя — включайте по клику через
    /// [`crate::signal::toggle_fullscreen`] или F11 (если клавиша
    /// перехвачена, см. [`Self::capture_function_keys`]).
    pub fn fullscreen(mut self, fullscreen: bool) -> Self {
        self.fullscreen = fullscreen;
        self
    }

    /// Веб-сборка: какие клавиши F1–F12 получает приложение. Остальные
    /// остаются браузеру (F5 — перезагрузка, F11 — полноэкранный режим,
    /// F12 — инструменты разработчика): событие до canvas не доходит.
    /// По умолчанию — [`FunctionKeys::NONE`](crate::input::FunctionKeys::NONE).
    /// На других платформах приложение получает все клавиши, настройка не
    /// влияет. Менять на лету — [`crate::input::set_captured_function_keys`].
    pub fn capture_function_keys(mut self, keys: crate::input::FunctionKeys) -> Self {
        self.captured_function_keys = keys;
        self
    }

    pub fn size_ratio(mut self, width: f32, height: f32) -> Self {
        self.width_ratio = Some(width.clamp(0.05, 1.0));
        self.height_ratio = Some(height.clamp(0.05, 1.0));
        self
    }

    pub fn with_debug_overlay(mut self, enabled: bool) -> Self {
        self.debug_overlay = enabled;
        self
    }

    pub fn with_dev_tools(mut self, enabled: bool) -> Self {
        self.devtools = enabled;
        self
    }

    #[cfg(feature = "splash")]
    pub fn with_splash(mut self, image_bytes: &'static [u8]) -> Self {
        self.splash_config = Some(super::splash::SplashConfig::new(image_bytes));
        self
    }

    #[cfg(feature = "splash")]
    pub fn splash_size(mut self, width: u32, height: u32) -> Self {
        if let Some(ref mut cfg) = self.splash_config {
            cfg.window_width = width;
            cfg.window_height = height;
        }
        self
    }

    #[cfg(feature = "splash")]
    pub fn splash_background(mut self, r: u8, g: u8, b: u8) -> Self {
        if let Some(ref mut cfg) = self.splash_config {
            cfg.background_color = [r, g, b];
        }
        self
    }

    #[cfg(feature = "splash")]
    pub fn splash_transparent(mut self, transparent: bool) -> Self {
        if let Some(ref mut cfg) = self.splash_config {
            cfg.transparent = transparent;
        }
        self
    }

    #[cfg(feature = "splash")]
    pub fn splash_min_duration(mut self, ms: u64) -> Self {
        if let Some(ref mut cfg) = self.splash_config {
            cfg.min_display_ms = ms;
        }
        self
    }

    #[cfg(target_os = "android")]
    pub fn with_android_app(mut self, app: AndroidApp) -> Self {
        #[cfg(feature = "ffmpeg")]
        {
            crate::video::android::set_java_vm(app.vm_as_ptr());
            crate::video::android::set_activity(app.vm_as_ptr(), app.activity_as_ptr());
        }
        self.android_app = Some(app);
        self
    }

    pub fn add_window<F>(mut self, config: WindowConfig, build: F) -> Self
    where
        F: FnOnce(&mut BuildContext) -> Box<dyn Widget> + 'static,
    {
        self.extra_windows.push((config, Box::new(build)));
        self
    }

    pub fn sticky_windows(mut self, threshold_px: f32) -> Self {
        self.sticky_threshold = Some(threshold_px);
        self
    }

    /// Явно задать интервал двойного клика, переопределяя настройку ОС/DE.
    /// По умолчанию (без вызова) интервал берётся из системы —
    /// [`crate::input::resolve_double_click_interval`].
    pub fn double_click_interval(mut self, interval: std::time::Duration) -> Self {
        self.double_click_interval = Some(interval);
        self
    }

    pub fn with_window_icon_png(mut self, png: &[u8]) -> Self {
        self.window_icon_png = Some(png.to_vec());
        self
    }

    pub fn with_tray(mut self, config: crate::app::tray::TrayConfig) -> Self {
        self.tray_config = Some(config);
        self
    }

    /// Проверка перед закрытием окна: `false` — окно не закрывается.
    ///
    /// Вызывается на системный запрос (кнопка ✕, Alt+F4, меню окна) и на
    /// [`EventContext::close_window`](crate::widget::EventContext::close_window)
    /// из интерфейса. Замыкание идёт на главном потоке — читать и писать
    /// сигналы в нём можно: типичный guard показывает диалог «есть
    /// незавершённые дела» и возвращает `false`, а кнопка «Выйти» в этом
    /// диалоге снимает свою же блокировку и просит закрытие ещё раз.
    pub fn on_close_request<F>(mut self, guard: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.close_guard = Some(std::sync::Arc::new(guard));
        self
    }

    /// Запуск без окна: цикл событий, таймеры и `run_on_main_thread`
    /// работают, а окно создаётся по [`show_main_window`](crate::app::show_main_window)
    /// (или активацией второго экземпляра). Для резидентных программ.
    pub fn start_hidden(mut self, hidden: bool) -> Self {
        self.start_hidden = hidden;
        self
    }

    /// Закрытие окна (✕, Alt+F4) прячет его, процесс остаётся жить. На
    /// Wayland окно вместе с деревом виджетов и ГПУ-ресурсами уничтожается и
    /// строится заново при показе — состояние держите вне дерева.
    pub fn hide_on_close(mut self, hide: bool) -> Self {
        self.hide_on_close = hide;
        self
    }

    pub fn with_single_instance(mut self, id: impl Into<String>) -> Self {
        self.single_instance_id = Some(id.into());
        self
    }

    pub fn run<F>(self, build_root: F)
    where
        F: Fn(&mut BuildContext) -> Box<dyn Widget> + 'static,
    {
        let root_factory: std::sync::Arc<dyn Fn(&mut BuildContext) -> Box<dyn Widget> + 'static> =
            std::sync::Arc::new(build_root);
        crate::a11y::inspect::start();

        let initial_is_dark = self.theme_state.map(|t| t.get_untracked()).unwrap_or(false);
        // Признак тёмной темы для запасных цветов виджетов (crate::theme_fallback): сигнал темы →
        // `--bg` единственной таблицы стилей → явный `.background(...)` → системное оформление.
        let fallback_dark = if self.theme_state.is_some() {
            initial_is_dark
        } else if let Some(bg) = self
            .stylesheet
            .as_ref()
            .and_then(super::handler::render::parse_theme_bg)
        {
            crate::theme_fallback::color_is_dark(bg)
        } else if self.background_explicit {
            crate::theme_fallback::color_is_dark(self.background_color)
        } else {
            crate::appearance::read_system_appearance().is_dark()
        };
        crate::theme_fallback::set_dark_theme(fallback_dark);

        let mut style_engine = if self.theme_state.is_some() {
            let ss = if initial_is_dark {
                self.dark_stylesheet.clone().unwrap_or_default()
            } else {
                self.light_stylesheet.clone().unwrap_or_default()
            };
            StyleEngine::new(ss)
        } else {
            self.stylesheet
                .clone()
                .map(StyleEngine::new)
                .unwrap_or_else(StyleEngine::empty)
        };

        for additional in &self.additional_stylesheets {
            style_engine.load_additional_stylesheet(additional.clone());
        }

        #[cfg(target_arch = "wasm32")]
        console_error_panic_hook::set_once();

        #[cfg(target_os = "android")]
        {
            let mut app_handler = super::handler::AppHandler::new(
                self,
                root_factory.clone(),
                style_engine,
                initial_is_dark,
            );
            use winit::platform::android::EventLoopBuilderExtAndroid;
            let android_app = app_handler
                .config
                .android_app
                .clone()
                .expect("AndroidApp must be provided via .with_android_app() on Android");
            app_handler.android_app = Some(android_app.clone());
            let event_loop = winit::event_loop::EventLoop::<super::user_event::SynGuiUserEvent>::with_user_event()
                .with_android_app(android_app)
                .build()
                .expect("Failed to create event loop");
            app_handler.event_loop_proxy = Some(event_loop.create_proxy());
            let waker_proxy = event_loop.create_proxy();
            crate::async_runtime::set_main_thread_waker(move || {
                let _ = waker_proxy.send_event(super::user_event::SynGuiUserEvent::MainThreadWake);
            });
            if let Err(err) = event_loop.run_app(&mut app_handler) {
                match err {
                    winit::error::EventLoopError::ExitFailure(code) => {
                        log::warn!("[syngui] event loop exited with code {code}");
                    }
                    other => {
                        log::error!("[syngui] event loop error: {other}");
                    }
                }
            }
        }

        #[cfg(all(not(target_arch = "wasm32"), not(target_os = "android")))]
        {
            let event_loop = winit::event_loop::EventLoop::<super::user_event::SynGuiUserEvent>::with_user_event()
                .build()
                .expect("Failed to create event loop");
            let proxy = event_loop.create_proxy();

            #[cfg(all(
                feature = "single-instance",
                not(target_arch = "wasm32"),
                not(target_os = "android")
            ))]
            let single_instance = match self.single_instance_id.as_deref() {
                Some(id) => {
                    match super::single_instance::SingleInstanceLock::try_acquire(id, proxy.clone())
                    {
                        Ok(Some(lock)) => Some(lock),
                        Ok(None) => match super::single_instance::notify_running_instance(id) {
                            Ok(()) => return,
                            // Блокировка занята, но экземпляр не отвечает (завис,
                            // блокировку держит унаследовавший её дочерний
                            // процесс): молча выйти — значит не запуститься
                            // вовсе. Запускаемся без single-instance.
                            Err(e) => {
                                log::warn!(
                                    "[syngui] single-instance: блокировка «{id}» занята, но экземпляр не отвечает ({e}) — запуск без неё"
                                );
                                None
                            }
                        },
                        Err(e) => {
                            eprintln!("[syngui] single-instance setup failed, continuing without lock: {e}");
                            None
                        }
                    }
                }
                None => None,
            };

            let mut app_handler = super::handler::AppHandler::new(
                self,
                root_factory.clone(),
                style_engine,
                initial_is_dark,
            );
            app_handler.event_loop_proxy = Some(proxy);
            super::set_control_proxy(event_loop.create_proxy());
            let waker_proxy = event_loop.create_proxy();
            crate::async_runtime::set_main_thread_waker(move || {
                let _ = waker_proxy.send_event(super::user_event::SynGuiUserEvent::MainThreadWake);
            });

            #[cfg(all(
                feature = "single-instance",
                not(target_arch = "wasm32"),
                not(target_os = "android")
            ))]
            {
                app_handler.single_instance = single_instance;
            }

            if let Err(err) = event_loop.run_app(&mut app_handler) {
                match err {
                    winit::error::EventLoopError::ExitFailure(code) => {
                        log::warn!("[syngui] event loop exited with code {code}");
                    }
                    other => {
                        log::error!("[syngui] event loop error: {other}");
                    }
                }
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            crate::input::set_captured_function_keys(self.captured_function_keys);
            let mut app_handler = super::handler::AppHandler::new(
                self,
                root_factory.clone(),
                style_engine,
                initial_is_dark,
            );
            use winit::platform::web::EventLoopExtWebSys;
            let event_loop = winit::event_loop::EventLoop::<super::user_event::SynGuiUserEvent>::with_user_event()
                .build()
                .expect("Failed to create event loop");
            app_handler.event_loop_proxy = Some(event_loop.create_proxy());
            let waker_proxy = event_loop.create_proxy();
            crate::async_runtime::set_main_thread_waker(move || {
                let _ = waker_proxy.send_event(super::user_event::SynGuiUserEvent::MainThreadWake);
            });
            event_loop.spawn_app(app_handler);
        }
    }
}

impl Default for AppBuilder {
    fn default() -> Self {
        Self::new()
    }
}
