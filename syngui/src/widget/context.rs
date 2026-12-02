use crate::core::{Rect, Size};
use crate::input::{CursorIcon, DragData};
use crate::widget::{DirtyFlags, ElementId};
use std::sync::Arc;

pub trait TextMeasure: Send + Sync {
    fn measure_text_width(&self, text: &str, font_size: f32, char_count: usize) -> f32;

    fn measure_text_width_styled(
        &self,
        text: &str,
        font_size: f32,
        char_count: usize,
        bold: bool,
        font_family: Option<&str>,
    ) -> f32 {
        let _ = (bold, font_family);
        self.measure_text_width(text, font_size, char_count)
    }

    fn measure_text_width_styled_ls(
        &self,
        text: &str,
        font_size: f32,
        char_count: usize,
        bold: bool,
        font_family: Option<&str>,
        letter_spacing: f32,
    ) -> f32 {
        let _ = letter_spacing;
        self.measure_text_width_styled(text, font_size, char_count, bold, font_family)
    }

    /// Ширина с учётом веса начертания (500/600 — свои Medium/SemiBold, если
    /// шрифт их несёт). По умолчанию — через флаг «жирный» (≥ 700).
    fn measure_text_width_weight(
        &self,
        text: &str,
        font_size: f32,
        char_count: usize,
        weight: u16,
        font_family: Option<&str>,
    ) -> f32 {
        self.measure_text_width_styled(text, font_size, char_count, weight >= 700, font_family)
    }

    fn measure_text_width_weight_ls(
        &self,
        text: &str,
        font_size: f32,
        char_count: usize,
        weight: u16,
        font_family: Option<&str>,
        letter_spacing: f32,
    ) -> f32 {
        self.measure_text_width_styled_ls(
            text,
            font_size,
            char_count,
            weight >= 700,
            font_family,
            letter_spacing,
        )
    }

    /// Попадание символа с учётом веса начертания.
    fn hit_test_char_weight(
        &self,
        text: &str,
        font_size: f32,
        x_offset: f32,
        weight: u16,
        font_family: Option<&str>,
    ) -> usize {
        self.hit_test_char_weighted(text, font_size, x_offset, weight >= 700, font_family)
    }

    fn hit_test_char(&self, text: &str, font_size: f32, x_offset: f32) -> usize;

    fn hit_test_char_styled(
        &self,
        text: &str,
        font_size: f32,
        x_offset: f32,
        font_family: Option<&str>,
    ) -> usize {
        let _ = font_family;
        self.hit_test_char(text, font_size, x_offset)
    }

    /// Попадание символа с учётом начертания: у жирных глифов advance
    /// шире, и без этого каретка в заголовке вставала не туда, куда
    /// показывает подсветка выделения.
    fn hit_test_char_weighted(
        &self,
        text: &str,
        font_size: f32,
        x_offset: f32,
        bold: bool,
        font_family: Option<&str>,
    ) -> usize {
        let _ = bold;
        self.hit_test_char_styled(text, font_size, x_offset, font_family)
    }
}

#[derive(Debug)]
pub struct UpdateContext {
    pub element_id: ElementId,
    pub needs_layout: bool,
    pub needs_render: bool,
}

impl UpdateContext {
    pub fn new(element_id: ElementId) -> Self {
        Self {
            element_id,
            needs_layout: false,
            needs_render: false,
        }
    }

    pub fn mark_layout_dirty(&mut self) {
        self.needs_layout = true;
    }

    pub fn mark_render_dirty(&mut self) {
        self.needs_render = true;
    }
}

pub struct EventContext {
    pub element_id: ElementId,
    pub cursor_position: crate::core::Point,
    pub modifiers: crate::input::Modifiers,
    pub captured: bool,
    /// Клавиша пришла по цепочке фокуса (фокусный элемент → предки), а не
    /// общей рассылкой окну без фокуса.
    pub(crate) via_focus: bool,
    needs_paint: bool,
    needs_layout: bool,
    dirty_flags: DirtyFlags,
    pub(crate) overlay_register: Option<(Rect, bool)>,
    pub(crate) overlay_unregister: bool,
    pub(crate) start_drag: Option<DragData>,
    pub(crate) cursor_icon: Option<CursorIcon>,
    pub(crate) text_measure: Option<Arc<dyn TextMeasure>>,
    viewport_size: Size,
    pub(crate) show_virtual_keyboard: Option<bool>,
    pub(crate) numeric_keyboard: Option<bool>,
    pub(crate) secret_keyboard: Option<bool>,
    pub(crate) focused_text: Option<String>,
    pub(crate) scroll_into_view_request: Option<crate::core::Rect>,
    pub(crate) start_window_drag: bool,
    pub(crate) start_window_resize: Option<crate::input::ResizeDirection>,
    pub(crate) close_window: bool,
    pub(crate) minimize_window: bool,
    pub(crate) toggle_maximize_window: bool,
    pub(crate) toggle_fullscreen_window: bool,
    pub(crate) hide_window: bool,
    pub(crate) show_window: bool,
    pub(crate) toggle_window_visibility: bool,
    /// Заявка на владение текстовым выделением: `Some(true)` — элемент
    /// выделил текст, `Some(false)` — снял выделение. Дерево запоминает
    /// владельца и доставляет ему MouseDown вне его границ, чтобы клик по
    /// свободному месту снимал выделение (см. `ElementTree::text_selection_owner`).
    pub(crate) text_selection_claim: Option<bool>,
    /// Элемент следит за пальцем/кнопкой (подсветка `:active`): дерево
    /// дошлёт ему следующие движения и отпускание, даже если их забрал
    /// захватчик ([`Self::watch_pointer`]).
    pub(crate) watch_pointer: bool,
    window_flags: u8,
    /// Координаты элемента → окно: `окно = p·k − s` (см. `to_window_rect`).
    window_xform: (crate::core::Point, f32),
}

impl EventContext {
    /// Прислать этому элементу следующее `TouchMove`/`TouchEnd`/`MouseMove`/
    /// `MouseUp`, даже если событие заберёт захватчик (нажатие разбирает
    /// родитель-GestureDetector, а вложенный элемент подсвечивает `:active`).
    /// Действует на одно событие — дальше вызывать снова, пока нужно.
    pub fn watch_pointer(&mut self) {
        self.watch_pointer = true;
    }

    pub fn new(element_id: ElementId) -> Self {
        Self {
            element_id,
            cursor_position: crate::core::Point::zero(),
            modifiers: crate::input::Modifiers::empty(),
            captured: false,
            via_focus: false,
            watch_pointer: false,
            needs_paint: false,
            needs_layout: false,
            dirty_flags: DirtyFlags::empty(),
            overlay_register: None,
            overlay_unregister: false,
            start_drag: None,
            cursor_icon: None,
            text_measure: None,
            viewport_size: Size::new(1280.0, 720.0),
            show_virtual_keyboard: None,
            numeric_keyboard: None,
            secret_keyboard: None,
            focused_text: None,
            scroll_into_view_request: None,
            start_window_drag: false,
            start_window_resize: None,
            close_window: false,
            minimize_window: false,
            toggle_maximize_window: false,
            toggle_fullscreen_window: false,
            hide_window: false,
            show_window: false,
            toggle_window_visibility: false,
            text_selection_claim: None,
            window_flags: 0,
            window_xform: (crate::core::Point::zero(), 1.0),
        }
    }

    pub(crate) fn set_window_transform(&mut self, offset: crate::core::Point, scale: f32) {
        self.window_xform = (offset, scale);
    }

    /// Прямоугольник в координатах элемента (`bounds()`, позиция события) —
    /// в координатах окна. Внутри `ScrollView` и масштабирующих предков
    /// координаты элемента сдвинуты прокруткой: поповер, привязанный к
    /// элементу, без пересчёта уезжал бы на величину прокрутки.
    pub fn to_window_rect(&self, r: Rect) -> Rect {
        let (s, k) = self.window_xform;
        Rect::new(
            crate::core::Point::new(r.origin.x * k - s.x, r.origin.y * k - s.y),
            Size::new(r.size.width * k, r.size.height * k),
        )
    }

    /// Элемент выделил текст мышью/клавиатурой и хочет узнать о клике в
    /// любом другом месте: дерево доставит ему `MouseDown` даже вне его
    /// границ (по hit-test он бы туда не дошёл), а элемент по нему снимет
    /// выделение. Одновременно владелец один — новая заявка вытесняет старую.
    pub fn claim_text_selection(&mut self) {
        self.text_selection_claim = Some(true);
    }

    /// Выделение снято — клики в других местах больше не нужны.
    pub fn release_text_selection(&mut self) {
        self.text_selection_claim = Some(false);
    }

    pub fn capture(&mut self) {
        self.captured = true;
    }

    pub(crate) fn take_dirty_flags(&mut self) -> DirtyFlags {
        let flags = self.dirty_flags;
        self.dirty_flags = DirtyFlags::empty();
        flags
    }

    pub(crate) fn has_side_effects(&self) -> bool {
        self.overlay_register.is_some()
            || self.text_selection_claim.is_some()
            || self.overlay_unregister
            || self.start_drag.is_some()
            || self.cursor_icon.is_some()
            || self.show_virtual_keyboard.is_some()
            || self.numeric_keyboard.is_some()
            || self.secret_keyboard.is_some()
            || self.focused_text.is_some()
            || self.scroll_into_view_request.is_some()
            || self.start_window_drag
            || self.start_window_resize.is_some()
            || self.close_window
            || self.minimize_window
            || self.toggle_maximize_window
            || self.toggle_fullscreen_window
            || self.hide_window
            || self.show_window
            || self.toggle_window_visibility
    }

    pub fn register_overlay(&mut self, bounds: Rect, modal: bool) {
        self.overlay_register = Some((bounds, modal));
    }

    pub fn unregister_overlay(&mut self) {
        self.overlay_unregister = true;
    }

    pub fn start_drag(&mut self, data: DragData) {
        self.start_drag = Some(data);
    }

    pub fn start_window_drag(&mut self) {
        self.start_window_drag = true;
    }

    /// Просит оконную систему начать интерактивное изменение размера окна за
    /// указанную сторону/угол — для frameless-окон, у которых нет системной
    /// рамки с зонами захвата. Обрабатывается после события, как и
    /// [`start_window_drag`](Self::start_window_drag).
    pub fn start_window_resize(&mut self, direction: crate::input::ResizeDirection) {
        self.start_window_resize = Some(direction);
    }

    pub fn close_window(&mut self) {
        self.close_window = true;
    }

    pub fn minimize_window(&mut self) {
        self.minimize_window = true;
    }

    pub fn toggle_maximize_window(&mut self) {
        self.toggle_maximize_window = true;
    }

    pub fn toggle_fullscreen_window(&mut self) {
        self.toggle_fullscreen_window = true;
    }

    pub fn hide_window(&mut self) {
        self.hide_window = true;
    }

    pub fn show_window(&mut self) {
        self.show_window = true;
    }

    pub fn toggle_window_visibility(&mut self) {
        self.toggle_window_visibility = true;
    }

    pub fn set_cursor(&mut self, icon: CursorIcon) {
        self.cursor_icon = Some(icon);
    }

    pub fn set_virtual_keyboard_visible(&mut self, visible: bool) {
        self.show_virtual_keyboard = Some(visible);
    }

    /// Тип экранной клавиатуры: `true` — цифровая, `false` — обычная (текст).
    pub fn set_numeric_keyboard(&mut self, numeric: bool) {
        self.numeric_keyboard = Some(numeric);
    }

    /// Скрытый ввод (пароль): экранная клавиатура без подсказок и запоминания
    /// набранного. В браузере агент ввода становится `type="password"`.
    pub fn set_secret_keyboard(&mut self, secret: bool) {
        self.secret_keyboard = Some(secret);
    }

    pub fn set_focused_text(&mut self, text: String) {
        self.focused_text = Some(text);
    }

    pub fn scroll_into_view(&mut self, rect: crate::core::Rect) {
        self.scroll_into_view_request = Some(rect);
    }

    pub fn set_text_measure(&mut self, tm: Arc<dyn TextMeasure>) {
        self.text_measure = Some(tm);
    }

    pub fn copy_to_clipboard(&self, text: &str) {
        crate::clipboard::copy(text);
    }

    pub fn paste_from_clipboard(&self) -> Option<String> {
        crate::clipboard::paste()
    }

    pub fn set_viewport_size(&mut self, size: Size) {
        self.viewport_size = size;
    }

    pub fn viewport_size(&self) -> Size {
        self.viewport_size
    }

    /// Клавиша дошла по цепочке фокуса. Без фокуса клавиши рассылаются
    /// всему окну: тогда навигационные клавиши стоит брать, только если
    /// указатель над элементом (`cursor_position` для клавиш — последняя
    /// точка указателя).
    pub fn via_focus(&self) -> bool {
        self.via_focus
    }

    pub fn set_window_flags(&mut self, flags: u8) {
        self.window_flags = flags;
    }

    pub fn window_flags(&self) -> u8 {
        self.window_flags
    }

    pub fn is_window_maximized(&self) -> bool {
        self.window_flags & crate::mss::window_flags::MAXIMIZED != 0
    }

    pub fn is_window_fullscreen(&self) -> bool {
        self.window_flags & crate::mss::window_flags::FULLSCREEN != 0
    }

    pub fn is_window_focused(&self) -> bool {
        self.window_flags & crate::mss::window_flags::FOCUSED != 0
    }

    pub fn measure_text_width(&self, text: &str, font_size: f32, char_count: usize) -> Option<f32> {
        self.text_measure
            .as_ref()
            .map(|tm| tm.measure_text_width(text, font_size, char_count))
    }

    pub fn measure_text_width_ls(
        &self,
        text: &str,
        font_size: f32,
        char_count: usize,
        bold: bool,
        font_family: Option<&str>,
        letter_spacing: f32,
    ) -> Option<f32> {
        self.text_measure.as_ref().map(|tm| {
            tm.measure_text_width_styled_ls(
                text,
                font_size,
                char_count,
                bold,
                font_family,
                letter_spacing,
            )
        })
    }

    pub fn hit_test_char(&self, text: &str, font_size: f32, x_offset: f32) -> Option<usize> {
        self.text_measure
            .as_ref()
            .map(|tm| tm.hit_test_char(text, font_size, x_offset))
    }
}

pub trait EventContextExt {
    fn request_paint(&mut self);

    fn request_layout(&mut self);

    fn mark_dirty(&mut self, flags: DirtyFlags);

    fn needs_paint(&self) -> bool;

    fn needs_layout(&self) -> bool;
}

impl EventContextExt for EventContext {
    fn request_paint(&mut self) {
        self.needs_paint = true;
        self.dirty_flags |= DirtyFlags::RENDER;
    }

    fn request_layout(&mut self) {
        self.needs_layout = true;
        self.dirty_flags |= DirtyFlags::LAYOUT;
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.dirty_flags |= flags;
        if flags.contains(DirtyFlags::RENDER) {
            self.needs_paint = true;
        }
        if flags.contains(DirtyFlags::LAYOUT) {
            self.needs_layout = true;
        }
    }

    fn needs_paint(&self) -> bool {
        self.needs_paint
    }

    fn needs_layout(&self) -> bool {
        self.needs_layout
    }
}

#[derive(Debug)]
pub struct BuildContext {
    pub parent_id: Option<ElementId>,
    pub depth: u32,
}

impl BuildContext {
    pub fn root() -> Self {
        Self {
            parent_id: None,
            depth: 0,
        }
    }

    pub fn child(&self) -> Self {
        Self {
            parent_id: Some(self.parent_id.unwrap_or(ElementId(0))),
            depth: self.depth + 1,
        }
    }
}

#[derive(Debug)]
pub struct RenderContext {
    pub element_id: ElementId,
    pub clip_rect: crate::core::Rect,
}

impl RenderContext {
    pub fn new(element_id: ElementId, clip_rect: crate::core::Rect) -> Self {
        Self {
            element_id,
            clip_rect,
        }
    }

    pub fn clip_rect(&self) -> crate::core::Rect {
        self.clip_rect
    }
}

#[derive(Debug)]
pub struct AnimationContext {
    pub element_id: ElementId,
    pub needs_repaint: bool,
}

impl AnimationContext {
    pub fn new(element_id: ElementId) -> Self {
        Self {
            element_id,
            needs_repaint: false,
        }
    }

    pub fn request_repaint(&mut self) {
        self.needs_repaint = true;
    }
}
