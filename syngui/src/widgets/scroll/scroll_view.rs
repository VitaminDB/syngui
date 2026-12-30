use crate::core::{Color, Point, Rect, Size, Transform};
use crate::input::{Event, EventResult, Key, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, MssFields};
use crate::render::DisplayList;
use crate::widget::context::{EventContext, EventContextExt};
use crate::widget::{
    DirtyFlags, Element, ElementId, ElementTree, LayoutHint, StyledElement, UpdateContext, Widget,
};
use crate::widgets::containers::page::ScrollbarPolicy;
use crate::widgets::containers::IntoWidget;
use std::any::Any;
use std::time::Duration;

const FRICTION: f32 = 0.98;
const MIN_VELOCITY: f32 = 0.3;
const MAX_VELOCITY: f32 = 4500.0;
const VELOCITY_SCALE: f32 = 25.0;
const MAX_FRAME_DT: f32 = 0.1;
const TOUCH_PAUSE_MS: u128 = 120;
/// Сдвиг пальца, после которого у жеста появляется ось. Меньше — случайное
/// дрожание при касании решало бы направление.
const TOUCH_AXIS_SLOP: f32 = 6.0;
const SCROLLBAR_FADE_DELAY: f32 = 1.5;
const SCROLLBAR_FADE_RATE: f32 = 3.0;

/// Ось тач-жеста. Пока палец не сдвинулся заметно — `Undecided`; дальше жест
/// принадлежит одной оси, а `Foreign` значит, что по этой оси область не
/// прокручивается и жест отдан наружу: так вертикальный палец на
/// горизонтальной ленте двигает страницу, а не ленту.
#[derive(Clone, Copy, PartialEq)]
enum TouchAxis {
    Undecided,
    X,
    Y,
    Foreign,
}

#[derive(Clone, Copy, Debug, Default)]
pub enum ScrollDirection {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

/// Обработчик прокрутки: (смещение, предел смещения) в пикселях.
pub type ScrollHandler = std::sync::Arc<dyn Fn(Point, Point) + Send + Sync>;

/// Ручка прокрутки: прочитать смещение и размер окна, попросить сдвиг из кода
/// (масштаб таймлайна с якорем под курсором, «показать элемент»). Сдвиг
/// применяется на ближайшей раскладке.
#[derive(Clone, Default)]
pub struct ScrollHandle(std::sync::Arc<std::sync::Mutex<HandleState>>);

#[derive(Default)]
struct HandleState {
    offset: Point,
    viewport: Size,
    request: Option<Point>,
}

impl ScrollHandle {
    pub fn new() -> Self {
        Self::default()
    }
    /// Текущее смещение содержимого.
    pub fn offset(&self) -> Point {
        self.0.lock().map(|s| s.offset).unwrap_or_default()
    }
    /// Видимая область.
    pub fn viewport(&self) -> Size {
        self.0.lock().map(|s| s.viewport).unwrap_or_default()
    }
    /// Прокрутить к смещению (обрежется по краям).
    pub fn scroll_to(&self, p: Point) {
        if let Ok(mut s) = self.0.lock() {
            s.request = Some(Point::new(p.x.max(0.0), p.y.max(0.0)));
            s.offset = p;
        }
    }
}

pub struct ScrollView {
    handle: Option<ScrollHandle>,
    child: Option<Box<dyn Widget>>,
    direction: ScrollDirection,
    scrollbar_policy: ScrollbarPolicy,
    scrollbar_width: f32,
    center_content: bool,
    follow_end: bool,
    initial_offset: Option<Point>,
    on_scroll: Option<ScrollHandler>,
    /// Направление задано явно (для сложения `horizontal().vertical()`).
    dir_set: bool,
    classes: Vec<String>,
}

impl ScrollView {
    pub fn new() -> Self {
        Self {
            child: None,
            direction: ScrollDirection::default(),
            scrollbar_policy: ScrollbarPolicy::Auto,
            scrollbar_width: 8.0,
            center_content: false,
            follow_end: false,
            initial_offset: None,
            on_scroll: None,
            handle: None,
            dir_set: false,
            classes: Vec::new(),
        }
    }

    /// Пользователь прокрутил (колесо, палец, полоса, клавиши, докат):
    /// `(смещение, предел)` в пикселях — предел это `содержимое − область`.
    /// Для бесконечных списков: `offset.y >= max.y - запас` — пора
    /// докачивать следующую страницу. Зовётся только при изменении смещения.
    pub fn on_scroll(mut self, handler: impl Fn(Point, Point) + Send + Sync + 'static) -> Self {
        self.on_scroll = Some(std::sync::Arc::new(handler));
        self
    }

    /// Лента (чат, лог): при первом показе содержимое прокручено в самый
    /// низ, а пока оно растёт (стрим, новые сообщения) — низ держится.
    /// Стоит пользователю прокрутить вверх, прилипание отключается и
    /// возвращается, когда он снова доходит до низа. Только по вертикали.
    pub fn follow_end(mut self, follow: bool) -> Self {
        self.follow_end = follow;
        self
    }

    /// Ручка: смещение из кода и чтение текущего ([`ScrollHandle`]).
    pub fn handle(mut self, h: ScrollHandle) -> Self {
        self.handle = Some(h);
        self
    }

    /// Смещение при первом показе (вернуться туда, где страницу оставили).
    /// Держится, пока содержимое не дорастёт до нужной высоты (оно часто
    /// строится не сразу), и снимается, как только пользователь прокрутит сам.
    pub fn initial_offset(mut self, offset: Point) -> Self {
        self.initial_offset = Some(offset);
        self
    }

    pub fn child<M>(mut self, child: impl IntoWidget<M>) -> Self {
        self.child = Some(child.into_widget());
        self
    }

    pub fn direction(mut self, direction: ScrollDirection) -> Self {
        self.dir_set = true;
        self.direction = direction;
        self
    }

    /// Содержимое, которое уже (или ниже) области просмотра, стоит по её
    /// центру, а не прижимается к левому верхнему углу. По оси с
    /// переполнением ничего не меняется — там идёт обычная прокрутка.
    pub fn center_content(mut self, center: bool) -> Self {
        self.center_content = center;
        self
    }

    /// Прокрутка по вертикали; после `horizontal()` — в обе стороны (раньше
    /// `horizontal().vertical()` молча оставлял только вертикаль).
    pub fn vertical(self) -> Self {
        let d = if self.dir_set && !matches!(self.direction, ScrollDirection::Vertical) { ScrollDirection::Both } else { ScrollDirection::Vertical };
        self.direction(d)
    }

    /// Прокрутка по горизонтали; после `vertical()` — в обе стороны.
    pub fn horizontal(self) -> Self {
        let d = if self.dir_set && !matches!(self.direction, ScrollDirection::Horizontal) { ScrollDirection::Both } else { ScrollDirection::Horizontal };
        self.direction(d)
    }

    pub fn both(self) -> Self {
        self.direction(ScrollDirection::Both)
    }

    pub fn scrollbar_policy(mut self, policy: ScrollbarPolicy) -> Self {
        self.scrollbar_policy = policy;
        self
    }

    pub fn scrollbar_width(mut self, width: f32) -> Self {
        self.scrollbar_width = width;
        self
    }

    pub fn always_show_scrollbar(mut self, always: bool) -> Self {
        self.scrollbar_policy = if always {
            ScrollbarPolicy::Always
        } else {
            ScrollbarPolicy::Auto
        };
        self
    }

    pub fn class(mut self, name: &str) -> Self {
        crate::widget::push_classes(&mut self.classes, name.to_string());
        self
    }
}

impl Default for ScrollView {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for ScrollView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ScrollViewElement {
            id: ElementId::new(),
            bounds: Rect::zero(),
            content_size: Size::zero(),
            direction: self.direction,
            scrollbar_policy: self.scrollbar_policy,
            scrollbar_width: self.scrollbar_width,
            center_content: self.center_content,
            follow_end: self.follow_end,
            // Ручка переживает пересборку: новый элемент встаёт туда, где
            // стоял прежний (иначе любая перестройка родителя сбрасывала
            // прокрутку в начало).
            pending_offset: self
                .initial_offset
                .or_else(|| self.handle.as_ref().map(|h| h.offset()))
                .filter(|p| p.x > 0.0 || p.y > 0.0),
            stick_to_end: true,
            on_scroll: self.on_scroll.clone(),
            reported_offset: Point::zero(),
            handle: self.handle.clone(),

            scroll_offset: Point::zero(),
            velocity: Point::zero(),
            is_coasting: false,
            glide_to: None,
            coast_friction: FRICTION,

            dragging_vertical: false,
            dragging_horizontal: false,
            drag_grab: 0.0,
            hover_vertical: false,
            hover_horizontal: false,
            hover_scrollbar_area: false,
            scrollbar_opacity: 0.0,
            scrollbar_idle_time: 0.0,

            child_id: None,
            classes: self.classes.clone(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,

            mss: MssFields::new(),

            touch_drag_start: None,
            touch_id: None,
            touch_axis: TouchAxis::Undecided,
            last_touch_move_at: None,
        })
    }

    fn can_update(&self, other: &dyn Any) -> bool {
        other.is::<Self>()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn mount(&self, tree: &mut ElementTree, parent_id: ElementId) {
        if let Some(child) = &self.child {
            let child_element = child.create_element();
            let child_id =
                tree.insert_with_type_id(child_element, Some(parent_id), child.as_any().type_id());
            child.mount(tree, child_id);
        }
    }

    fn child_widgets(&self) -> Vec<&dyn Widget> {
        self.child
            .as_ref()
            .map(|c| vec![c.as_ref() as &dyn Widget])
            .unwrap_or_default()
    }

    fn widget_classes(&self) -> &[String] {
        &self.classes
    }
}

pub struct ScrollViewElement {
    id: ElementId,
    bounds: Rect,
    content_size: Size,
    direction: ScrollDirection,
    scrollbar_policy: ScrollbarPolicy,
    scrollbar_width: f32,
    center_content: bool,
    /// Режим ленты (`ScrollView::follow_end`).
    follow_end: bool,
    /// `ScrollView::initial_offset`, ещё не применённое целиком.
    pending_offset: Option<Point>,
    /// Лента прижата к низу: содержимое растёт — низ держится. Снимается,
    /// когда пользователь уходит вверх, и ставится снова у самого низа.
    stick_to_end: bool,
    /// `ScrollView::on_scroll` и смещение, о котором ему сообщили.
    on_scroll: Option<ScrollHandler>,
    reported_offset: Point,
    handle: Option<ScrollHandle>,

    scroll_offset: Point,
    velocity: Point,
    is_coasting: bool,
    /// Плавная прокрутка к цели (`scroll_to_named`).
    glide_to: Option<Point>,
    /// Трение текущего доката: у свайпа — `FRICTION`, у колеса — по
    /// настройке `WheelMomentum`.
    coast_friction: f32,

    dragging_vertical: bool,
    dragging_horizontal: bool,
    drag_grab: f32,
    hover_vertical: bool,
    hover_horizontal: bool,
    hover_scrollbar_area: bool,
    scrollbar_opacity: f32,
    scrollbar_idle_time: f32,

    child_id: Option<ElementId>,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,

    mss: MssFields,

    touch_drag_start: Option<Point>,
    touch_id: Option<u64>,
    touch_axis: TouchAxis,
    last_touch_move_at: Option<web_time::Instant>,
}

impl ScrollViewElement {
    fn can_scroll_x(&self) -> bool {
        matches!(
            self.direction,
            ScrollDirection::Horizontal | ScrollDirection::Both
        )
    }

    fn can_scroll_y(&self) -> bool {
        matches!(
            self.direction,
            ScrollDirection::Vertical | ScrollDirection::Both
        )
    }

    /// Сдвиг содержимого к центру области по осям, где оно свободно
    /// помещается. По оси с переполнением сдвиг нулевой.
    fn center_offset(&self) -> Point {
        if !self.center_content {
            return Point::zero();
        }
        Point::new(
            ((self.bounds.size.width - self.content_size.width) * 0.5).max(0.0),
            ((self.bounds.size.height - self.content_size.height) * 0.5).max(0.0),
        )
    }

    fn begin_touch(&mut self, id: u64, position: Point) {
        self.touch_drag_start = Some(position);
        self.touch_id = Some(id);
        self.touch_axis = TouchAxis::Undecided;
        self.velocity = Point::zero();
        self.is_coasting = false;
        self.last_touch_move_at = None;
    }

    /// Есть ли куда двигать содержимое пальцем — хоть по одной оси.
    fn touch_scrollable(&self) -> bool {
        (self.can_scroll_y() && self.max_scroll_y() > 0.0)
            || (self.can_scroll_x() && self.max_scroll_x() > 0.0)
    }

    fn max_scroll_x(&self) -> f32 {
        (self.content_size.width - self.bounds.size.width).max(0.0)
    }

    fn max_scroll_y(&self) -> f32 {
        (self.content_size.height - self.bounds.size.height).max(0.0)
    }

    fn clamp_offset(&self, offset: Point) -> Point {
        Point::new(
            if self.can_scroll_x() {
                offset.x.clamp(0.0, self.max_scroll_x())
            } else {
                0.0
            },
            if self.can_scroll_y() {
                offset.y.clamp(0.0, self.max_scroll_y())
            } else {
                0.0
            },
        )
    }

    fn effective_opacity(&self) -> f32 {
        match self.scrollbar_policy {
            ScrollbarPolicy::Always => 1.0,
            ScrollbarPolicy::Never => 0.0,
            ScrollbarPolicy::Auto => self.scrollbar_opacity,
        }
    }

    fn show_vertical_track(&self) -> bool {
        if !self.can_scroll_y() {
            return false;
        }
        let overflow = self.content_size.height > self.bounds.size.height;
        match self.scrollbar_policy {
            ScrollbarPolicy::Always => true,
            ScrollbarPolicy::Never => false,
            ScrollbarPolicy::Auto => overflow,
        }
    }

    fn show_vertical_thumb(&self) -> bool {
        if !self.can_scroll_y() {
            return false;
        }
        let overflow = self.content_size.height > self.bounds.size.height;
        match self.scrollbar_policy {
            ScrollbarPolicy::Always => overflow,
            ScrollbarPolicy::Never => false,
            ScrollbarPolicy::Auto => overflow,
        }
    }

    fn show_horizontal_track(&self) -> bool {
        if !self.can_scroll_x() {
            return false;
        }
        let overflow = self.content_size.width > self.bounds.size.width;
        match self.scrollbar_policy {
            ScrollbarPolicy::Always => true,
            ScrollbarPolicy::Never => false,
            ScrollbarPolicy::Auto => overflow,
        }
    }

    fn show_horizontal_thumb(&self) -> bool {
        if !self.can_scroll_x() {
            return false;
        }
        let overflow = self.content_size.width > self.bounds.size.width;
        match self.scrollbar_policy {
            ScrollbarPolicy::Always => overflow,
            ScrollbarPolicy::Never => false,
            ScrollbarPolicy::Auto => overflow,
        }
    }

    /// Полоса вертикальной прокрутки по всей высоте — зона захвата мышью.
    /// Чуть шире самого ползунка: тонкую полоску трудно поймать курсором.
    fn vertical_track_hit_rect(&self) -> Rect {
        let grab = self.scrollbar_width + 4.0;
        Rect::new(
            Point::new(
                self.bounds.origin.x + self.bounds.size.width - grab,
                self.bounds.origin.y,
            ),
            Size::new(grab, self.bounds.size.height),
        )
    }

    /// Нижняя полоса по всей ширине — зона захвата горизонтального ползунка.
    fn horizontal_track_hit_rect(&self) -> Rect {
        let grab = self.scrollbar_width + 4.0;
        Rect::new(
            Point::new(
                self.bounds.origin.x,
                self.bounds.origin.y + self.bounds.size.height - grab,
            ),
            Size::new(self.bounds.size.width, grab),
        )
    }

    /// Прокрутить так, чтобы точка захвата ползунка встала под курсор.
    fn drag_vertical_to(&mut self, y: f32) {
        let thumb_h = self.vertical_thumb_rect().size.height;
        let track_h = self.bounds.size.height;
        if track_h > thumb_h {
            let rel = (y - self.bounds.origin.y - self.drag_grab) / (track_h - thumb_h);
            self.scroll_offset.y =
                (rel.clamp(0.0, 1.0) * self.max_scroll_y()).clamp(0.0, self.max_scroll_y());
        }
    }

    fn drag_horizontal_to(&mut self, x: f32) {
        let thumb_w = self.horizontal_thumb_rect().size.width;
        let track_w = self.bounds.size.width;
        if track_w > thumb_w {
            let rel = (x - self.bounds.origin.x - self.drag_grab) / (track_w - thumb_w);
            self.scroll_offset.x =
                (rel.clamp(0.0, 1.0) * self.max_scroll_x()).clamp(0.0, self.max_scroll_x());
        }
    }

    fn vertical_thumb_rect(&self) -> Rect {
        let track_h = self.bounds.size.height;
        let content_h = self.content_size.height;
        if content_h <= 0.0 || track_h <= 0.0 {
            return Rect::zero();
        }
        let thumb_h =
            (self.bounds.size.height / content_h * track_h).clamp(20.0_f32.min(track_h), track_h);
        let ratio = if self.max_scroll_y() > 0.0 {
            self.scroll_offset.y.clamp(0.0, self.max_scroll_y()) / self.max_scroll_y()
        } else {
            0.0
        };
        let thumb_y = ratio * (track_h - thumb_h);
        Rect::new(
            Point::new(
                self.bounds.origin.x + self.bounds.size.width - self.scrollbar_width,
                self.bounds.origin.y + thumb_y,
            ),
            Size::new(self.scrollbar_width, thumb_h),
        )
    }

    fn horizontal_thumb_rect(&self) -> Rect {
        let track_w = self.bounds.size.width;
        let content_w = self.content_size.width;
        if content_w <= 0.0 || track_w <= 0.0 {
            return Rect::zero();
        }
        let thumb_w =
            (self.bounds.size.width / content_w * track_w).clamp(20.0_f32.min(track_w), track_w);
        let ratio = if self.max_scroll_x() > 0.0 {
            self.scroll_offset.x.clamp(0.0, self.max_scroll_x()) / self.max_scroll_x()
        } else {
            0.0
        };
        let thumb_x = ratio * (track_w - thumb_w);
        Rect::new(
            Point::new(
                self.bounds.origin.x + thumb_x,
                self.bounds.origin.y + self.bounds.size.height - self.scrollbar_width,
            ),
            Size::new(thumb_w, self.scrollbar_width),
        )
    }

    fn flash_scrollbar(&mut self) {
        self.scrollbar_opacity = 1.0;
        self.scrollbar_idle_time = 0.0;
    }

    /// После прокрутки пользователем: прилипание к низу есть, только если
    /// он сам стоит у низа (допуск в пиксель — под округление); и отчёт
    /// `on_scroll`, если смещение сдвинулось.
    fn refresh_stick(&mut self) {
        // Пользователь прокрутил сам — начальное смещение больше не догоняем.
        self.pending_offset = None;
        if self.follow_end && self.can_scroll_y() {
            self.stick_to_end = self.scroll_offset.y >= self.max_scroll_y() - 1.0;
        }
        if let Some(h) = self.on_scroll.as_ref() {
            let off = self.scroll_offset;
            if (off.x - self.reported_offset.x).abs() > 0.01
                || (off.y - self.reported_offset.y).abs() > 0.01
            {
                self.reported_offset = off;
                h(off, Point::new(self.max_scroll_x(), self.max_scroll_y()));
            }
        }
    }

    fn compose_scrollbar_style(&self) -> crate::widgets::scroll::ScrollbarStyle {
        let fg = self.mss.color.unwrap_or(Color::from_hex("#9CA3AF"));
        let mut style = self.mss.scrollbar_style(fg);
        if self.mss.scrollbar_width.is_none() {
            style.width = self.scrollbar_width;
            style.corner_radius = self.scrollbar_width / 2.0;
        }
        if self.mss.scrollbar_policy.is_none() {
            style.policy = self.scrollbar_policy;
        }
        style
    }

    fn handle_key(&mut self, key: &Key, vp_h: f32, ctx: &mut EventContext) -> EventResult {
        match key {
            Key::Home if self.can_scroll_y() => {
                self.scroll_offset.y = 0.0;
                self.velocity = Point::zero();
                self.is_coasting = false;
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            Key::End if self.can_scroll_y() => {
                self.scroll_offset.y = self.max_scroll_y();
                self.velocity = Point::zero();
                self.is_coasting = false;
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            Key::PageUp if self.can_scroll_y() => {
                self.scroll_offset.y = (self.scroll_offset.y - vp_h).max(0.0);
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            Key::PageDown if self.can_scroll_y() => {
                self.scroll_offset.y = (self.scroll_offset.y + vp_h).min(self.max_scroll_y());
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            Key::Up if self.can_scroll_y() => {
                self.scroll_offset.y = (self.scroll_offset.y - 40.0).max(0.0);
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            Key::Down if self.can_scroll_y() => {
                self.scroll_offset.y = (self.scroll_offset.y + 40.0).min(self.max_scroll_y());
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }
            _ => EventResult::Ignored,
        }
    }

    fn is_animating(&self) -> bool {
        let fading = self.scrollbar_policy == ScrollbarPolicy::Auto
            && self.scrollbar_opacity > 0.0
            && !self.hover_scrollbar_area;
        self.is_coasting || fading || self.glide_to.is_some()
    }
}

impl Element for ScrollViewElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(sv) = widget.as_any().downcast_ref::<ScrollView>() {
            self.direction = sv.direction;
            self.scrollbar_policy = sv.scrollbar_policy;
            self.scrollbar_width = sv.scrollbar_width;
            self.center_content = sv.center_content;
            self.follow_end = sv.follow_end;
            self.on_scroll = sv.on_scroll.clone();
            self.handle = sv.handle.clone();
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
        }
    }

    fn explicit_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        (
            self.mss.width.and_then(|d| d.resolve_opt(parent_width)),
            self.mss.height.and_then(|d| d.resolve_opt(parent_height)),
        )
    }

    fn min_max_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
        (
            self.mss.min_width.and_then(|d| d.resolve_opt(parent_width)),
            self.mss.max_width.and_then(|d| d.resolve_opt(parent_width)),
            self.mss.min_height.and_then(|d| d.resolve_opt(parent_height)),
            self.mss.max_height.and_then(|d| d.resolve_opt(parent_height)),
        )
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let width = constraints.max_width;
        let height = constraints.max_height;
        self.bounds = Rect::new(self.bounds.origin, Size::new(width, height));
        Size::new(width, height)
    }

    fn layout_hint(&self) -> LayoutHint {
        LayoutHint::Scroll {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            unbounded_width: self.can_scroll_x(),
            unbounded_height: self.can_scroll_y(),
        }
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        if let Some(h) = &self.handle {
            if let Ok(mut s) = h.0.lock() {
                if s.request.is_none() {
                    s.offset = self.scroll_offset;
                }
                s.viewport = self.bounds.size;
            }
        }
        if let Some(bg) = self.mss.background_color {
            list.push_rect(self.bounds, bg, [0.0; 4]);
        }

        // `overflow-clip-margin`: содержимое видно и чуть за границами —
        // свечение карточки в фокусе у края ленты не срезается ровной линией.
        let m = 1.0 + self.mss.overflow_clip_margin.unwrap_or(0.0);
        let clip_bounds = Rect::new(
            Point::new(self.bounds.origin.x - m, self.bounds.origin.y - m),
            Size::new(
                self.bounds.size.width + 2.0 * m,
                self.bounds.size.height + 2.0 * m,
            ),
        );
        list.push_clip(clip_bounds);
        let sf = list.scale_factor().max(1.0);
        let snap = |v: f32| (v * sf).trunc() / sf;
        let center = self.center_offset();
        let transform = Transform::translation(
            snap(center.x - self.scroll_offset.x),
            snap(center.y - self.scroll_offset.y),
        );
        list.push_transform(transform);
    }

    fn post_build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        list.pop_transform();
        list.pop_clip();

        let opacity = self.effective_opacity();
        if opacity <= 0.0 {
            return;
        }

        let style = self.compose_scrollbar_style();

        if self.show_vertical_track() && self.show_vertical_thumb() {
            let fader = crate::widgets::scroll::ScrollbarFader {
                opacity,
                idle_time: self.scrollbar_idle_time,
                hovered: self.hover_scrollbar_area || self.hover_vertical,
                dragging: self.dragging_vertical,
            };
            crate::widgets::scroll::render_vertical(
                list,
                self.bounds,
                self.content_size.height,
                self.scroll_offset.y,
                &style,
                &fader,
                opacity,
            );
        }
        if self.show_horizontal_track() && self.show_horizontal_thumb() {
            let fader = crate::widgets::scroll::ScrollbarFader {
                opacity,
                idle_time: self.scrollbar_idle_time,
                hovered: self.hover_scrollbar_area || self.hover_horizontal,
                dragging: self.dragging_horizontal,
            };
            crate::widgets::scroll::render_horizontal(
                list,
                self.bounds,
                self.content_size.width,
                self.scroll_offset.x,
                &style,
                &fader,
                opacity,
            );
        }
    }

    /// Нажатие на полосе прокрутки забирает сама область, а не строка под
    /// ползунком: ползунок рисуется поверх содержимого, и без перехвата клик
    /// по нему выбирал элемент списка.
    fn intercepts_event(&self, event: &Event) -> bool {
        self.scrollbar_hit(event)
    }

    /// Нажатие над содержимым останавливает инерцию колеса и плавную доводку
    /// (как в браузерах): иначе лента едет между нажатием и отпусканием, и
    /// щелчок по кнопке в ней пропадает — отпускание приходится мимо кнопки.
    fn preview_event(&mut self, event: &Event) {
        let pos = match event {
            Event::MouseDown { position, .. } | Event::TouchStart { position, .. } => *position,
            _ => return,
        };
        if self.bounds.contains(pos) && (self.is_coasting || self.glide_to.is_some()) {
            self.is_coasting = false;
            self.velocity = Point::zero();
            self.glide_to = None;
            self.refresh_stick();
        }
    }

    fn scrollbar_hit(&self, event: &Event) -> bool {
        match event {
            Event::MouseDown {
                button: MouseButton::Left,
                position,
            } => {
                (self.show_vertical_thumb() && self.vertical_track_hit_rect().contains(*position))
                    || (self.show_horizontal_thumb()
                        && self.horizontal_track_hit_rect().contains(*position))
            }
            _ => false,
        }
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        match event {
            Event::MouseWheel {
                delta,
                delta_x: ev_dx,
                position,
            } => {
                // Ctrl+колесо — масштаб (у родителя), не прокрутка
                if ctx.modifiers.ctrl {
                    return EventResult::Ignored;
                }
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }

                let can_y = self.can_scroll_y() && self.max_scroll_y() > 0.0;
                let can_x = self.can_scroll_x() && self.max_scroll_x() > 0.0;
                if !can_y && !can_x {
                    return EventResult::Ignored;
                }

                let mut dy = if can_y { -*delta } else { 0.0 };
                // Полоса только с горизонтальной прокруткой (вкладки, лента
                // миниатюр): обычное колесо листает её вбок.
                let wheel_x = if !can_y && *ev_dx == 0.0 { *delta } else { *ev_dx };
                let mut dx = if can_x { -wheel_x } else { 0.0 };

                let old_y = self.scroll_offset.y;
                let old_x = self.scroll_offset.x;

                if dy < 0.0 && old_y <= 0.0 {
                    dy = 0.0;
                }
                if dy > 0.0 && old_y >= self.max_scroll_y() {
                    dy = 0.0;
                }
                if dx < 0.0 && old_x <= 0.0 {
                    dx = 0.0;
                }
                if dx > 0.0 && old_x >= self.max_scroll_x() {
                    dx = 0.0;
                }

                self.scroll_offset.y = (old_y + dy).clamp(0.0, self.max_scroll_y());
                self.scroll_offset.x = (old_x + dx).clamp(0.0, self.max_scroll_x());

                // Сдвинуться некуда (упор в край или ось не наша — вертикальное
                // колесо над горизонтальной лентой): событие не наше, пусть
                // прокрутит родитель — страницу под лентой.
                if (self.scroll_offset.y - old_y).abs() < 0.001
                    && (self.scroll_offset.x - old_x).abs() < 0.001
                {
                    return EventResult::Ignored;
                }

                // Разворот колеса обнуляет прежнюю инерцию, иначе усреднение
                // сохраняет знак старого движения и прокрутка ещё пару
                // оборотов едет в обратную сторону.
                if dy * self.velocity.y < 0.0 {
                    self.velocity.y = 0.0;
                }
                if dx * self.velocity.x < 0.0 {
                    self.velocity.x = 0.0;
                }

                match super::wheel_coast(FRICTION) {
                    Some((scale, friction)) => {
                        let alpha = 0.3;
                        self.velocity.y =
                            self.velocity.y * (1.0 - alpha) + dy * VELOCITY_SCALE * scale * alpha;
                        self.velocity.x =
                            self.velocity.x * (1.0 - alpha) + dx * VELOCITY_SCALE * scale * alpha;
                        self.coast_friction = friction;
                        self.is_coasting = true;
                    }
                    None => {
                        self.velocity = Point::zero();
                        self.is_coasting = false;
                    }
                }

                self.refresh_stick();
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }

            // Без фокуса окно рассылает клавиши всем: стрелки и Home/End
            // берёт только прокрутка под указателем, иначе первая же
            // прокручиваемая панель отнимала их у горячих клавиш приложения.
            Event::KeyDown(_) if !ctx.via_focus() && !self.bounds.contains(ctx.cursor_position) => {
                EventResult::Ignored
            }
            Event::KeyDown(key) => {
                let vp_h = self.bounds.size.height;
                let result = self.handle_key(key, vp_h, ctx);
                if result == EventResult::Handled {
                    self.refresh_stick();
                }
                result
            }

            Event::MouseDown { button, position }
                if *button == MouseButton::Left
                    && !crate::input::touch::is_synthesized_mouse() =>
            {
                if self.show_vertical_thumb() && self.vertical_track_hit_rect().contains(*position)
                {
                    // Нажатие на полосе мимо ползунка переносит его под
                    // курсор — и сразу можно тянуть.
                    let thumb = self.vertical_thumb_rect();
                    if thumb.contains(*position) {
                        self.drag_grab = position.y - thumb.origin.y;
                    } else {
                        self.drag_grab = thumb.size.height / 2.0;
                        self.velocity = Point::zero();
                        self.is_coasting = false;
                        self.drag_vertical_to(position.y);
                        self.refresh_stick();
                    }
                    self.dragging_vertical = true;
                    self.flash_scrollbar();
                    ctx.request_paint();
                    return EventResult::Captured;
                }
                if self.show_horizontal_thumb()
                    && self.horizontal_track_hit_rect().contains(*position)
                {
                    let thumb = self.horizontal_thumb_rect();
                    if thumb.contains(*position) {
                        self.drag_grab = position.x - thumb.origin.x;
                    } else {
                        self.drag_grab = thumb.size.width / 2.0;
                        self.velocity = Point::zero();
                        self.is_coasting = false;
                        self.drag_horizontal_to(position.x);
                    }
                    self.dragging_horizontal = true;
                    self.flash_scrollbar();
                    ctx.request_paint();
                    return EventResult::Captured;
                }
                EventResult::Ignored
            }

            Event::MouseMove(pos) => {
                let mut result = EventResult::Ignored;

                if self.dragging_vertical {
                    self.drag_vertical_to(pos.y);
                    self.refresh_stick();
                    self.flash_scrollbar();
                    ctx.request_paint();
                    return EventResult::Captured;
                }
                if self.dragging_horizontal {
                    self.drag_horizontal_to(pos.x);
                    self.flash_scrollbar();
                    ctx.request_paint();
                    return EventResult::Captured;
                }

                let was_area = self.hover_scrollbar_area;
                let mut in_area = false;
                let hit_margin = 20.0_f32;

                if self.show_vertical_track() && self.bounds.contains(*pos) {
                    let area_x = self.bounds.origin.x + self.bounds.size.width
                        - self.scrollbar_width
                        - hit_margin;
                    if pos.x >= area_x
                        && pos.x <= self.bounds.origin.x + self.bounds.size.width
                        && pos.y >= self.bounds.origin.y
                        && pos.y <= self.bounds.origin.y + self.bounds.size.height
                    {
                        in_area = true;
                    }
                }
                if self.show_horizontal_track() && self.bounds.contains(*pos) {
                    let area_y = self.bounds.origin.y + self.bounds.size.height
                        - self.scrollbar_width
                        - hit_margin;
                    if pos.y >= area_y
                        && pos.y <= self.bounds.origin.y + self.bounds.size.height
                        && pos.x >= self.bounds.origin.x
                        && pos.x <= self.bounds.origin.x + self.bounds.size.width
                    {
                        in_area = true;
                    }
                }
                self.hover_scrollbar_area = in_area;

                if in_area && self.scrollbar_opacity < 1.0 {
                    self.flash_scrollbar();
                    ctx.request_paint();
                    result = EventResult::Handled;
                } else if was_area && !in_area {
                    ctx.request_paint();
                    result = EventResult::Handled;
                }

                if self.show_vertical_thumb() {
                    let was = self.hover_vertical;
                    self.hover_vertical = self.vertical_thumb_rect().contains(*pos);
                    if self.hover_vertical != was {
                        ctx.request_paint();
                        result = EventResult::Handled;
                    }
                }
                if self.show_horizontal_thumb() {
                    let was = self.hover_horizontal;
                    self.hover_horizontal = self.horizontal_thumb_rect().contains(*pos);
                    if self.hover_horizontal != was {
                        ctx.request_paint();
                        result = EventResult::Handled;
                    }
                }

                result
            }

            Event::MouseUp { button, .. } if *button == MouseButton::Left => {
                if self.dragging_vertical || self.dragging_horizontal {
                    self.dragging_vertical = false;
                    self.dragging_horizontal = false;
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }

            Event::TouchStart { id, position } => {
                if !self.bounds.contains(*position) || !self.touch_scrollable() {
                    return EventResult::Ignored;
                }
                if self.touch_id.is_some() && self.touch_id != Some(*id) {
                    return EventResult::Ignored;
                }
                self.begin_touch(*id, *position);
                EventResult::Handled
            }

            Event::TouchMove { id, position } => {
                if self.touch_id.is_some() && self.touch_id != Some(*id) {
                    return EventResult::Ignored;
                }
                if self.touch_id != Some(*id) {
                    if !self.bounds.contains(*position) || !self.touch_scrollable() {
                        return EventResult::Ignored;
                    }
                    self.begin_touch(*id, *position);
                    return EventResult::Handled;
                }
                if self.touch_axis == TouchAxis::Foreign {
                    return EventResult::Ignored;
                }
                let Some(start) = self.touch_drag_start else {
                    return EventResult::Ignored;
                };
                let dy = start.y - position.y;
                let dx = start.x - position.x;

                if self.touch_axis == TouchAxis::Undecided {
                    // Ось жеста — по первому заметному сдвигу. Без этого
                    // горизонтальная лента съедала бы вертикальные жесты
                    // просто потому, что палец опустили на неё.
                    if dx.abs().max(dy.abs()) < TOUCH_AXIS_SLOP {
                        return EventResult::Handled;
                    }
                    let horizontal = dx.abs() > dy.abs();
                    // Упёрлись в край в сторону жеста — двигать нечего, жест
                    // отдаётся наружу (вложенная прокрутка): список в начале
                    // тянут вниз — закрыть лист, обновить, открыть шторку.
                    const EDGE: f32 = 0.5;
                    let ours = if horizontal {
                        self.can_scroll_x()
                            && self.max_scroll_x() > 0.0
                            && !(dx < 0.0 && self.scroll_offset.x <= EDGE)
                            && !(dx > 0.0 && self.scroll_offset.x >= self.max_scroll_x() - EDGE)
                    } else {
                        self.can_scroll_y()
                            && self.max_scroll_y() > 0.0
                            && !(dy < 0.0 && self.scroll_offset.y <= EDGE)
                            && !(dy > 0.0 && self.scroll_offset.y >= self.max_scroll_y() - EDGE)
                    };
                    if !ours {
                        self.touch_axis = TouchAxis::Foreign;
                        self.touch_drag_start = None;
                        return EventResult::Ignored;
                    }
                    self.touch_axis = if horizontal {
                        TouchAxis::X
                    } else {
                        TouchAxis::Y
                    };
                }

                let free = matches!(self.direction, ScrollDirection::Both);
                if self.can_scroll_y() && (free || self.touch_axis == TouchAxis::Y) {
                    self.scroll_offset.y =
                        (self.scroll_offset.y + dy).clamp(0.0, self.max_scroll_y());
                    self.velocity.y = (self.velocity.y * 0.7 + dy * VELOCITY_SCALE * 0.3)
                        .clamp(-MAX_VELOCITY, MAX_VELOCITY);
                }
                if self.can_scroll_x() && (free || self.touch_axis == TouchAxis::X) {
                    self.scroll_offset.x =
                        (self.scroll_offset.x + dx).clamp(0.0, self.max_scroll_x());
                    self.velocity.x = (self.velocity.x * 0.7 + dx * VELOCITY_SCALE * 0.3)
                        .clamp(-MAX_VELOCITY, MAX_VELOCITY);
                }

                self.touch_drag_start = Some(*position);
                self.last_touch_move_at = Some(web_time::Instant::now());
                self.refresh_stick();
                self.flash_scrollbar();
                ctx.request_paint();
                EventResult::Handled
            }

            Event::TouchEnd { id, .. } => {
                if self.touch_id != Some(*id) {
                    return EventResult::Ignored;
                }
                let foreign = self.touch_axis == TouchAxis::Foreign;
                let paused = self
                    .last_touch_move_at
                    .is_some_and(|t| t.elapsed().as_millis() > TOUCH_PAUSE_MS);
                self.touch_drag_start = None;
                self.touch_id = None;
                self.touch_axis = TouchAxis::Undecided;
                self.last_touch_move_at = None;

                if foreign {
                    return EventResult::Ignored;
                }
                if paused {
                    self.velocity = Point::zero();
                    self.is_coasting = false;
                } else if self.velocity.y.abs() > MIN_VELOCITY
                    || self.velocity.x.abs() > MIN_VELOCITY
                {
                    self.coast_friction = FRICTION;
                    self.is_coasting = true;
                }
                EventResult::Handled
            }

            _ => EventResult::Ignored,
        }
    }

    fn animate(&mut self, dt: Duration) -> bool {
        let dt = crate::animation::effective_dt(dt);
        let dt_secs = dt.as_secs_f32().min(MAX_FRAME_DT);
        let mut needs_repaint = false;

        if let Some(target) = self.glide_to {
            // Экспоненциальное сближение: быстро в начале, мягко в конце.
            let k = (dt_secs * 14.0).min(1.0);
            let t = self.clamp_offset(target);
            self.scroll_offset.x += (t.x - self.scroll_offset.x) * k;
            self.scroll_offset.y += (t.y - self.scroll_offset.y) * k;
            if (t.x - self.scroll_offset.x).abs() < 0.5 && (t.y - self.scroll_offset.y).abs() < 0.5
            {
                self.scroll_offset = t;
                self.glide_to = None;
            }
            self.refresh_stick();
            self.flash_scrollbar();
            needs_repaint = true;
        }

        if self.is_coasting {
            let friction = self.coast_friction.powf(dt_secs * 60.0);
            self.velocity.x *= friction;
            self.velocity.y *= friction;

            self.scroll_offset.x += self.velocity.x * dt_secs;
            self.scroll_offset.y += self.velocity.y * dt_secs;

            self.scroll_offset = self.clamp_offset(self.scroll_offset);

            let at_edge_y = (self.scroll_offset.y <= 0.0 && self.velocity.y < 0.0)
                || (self.scroll_offset.y >= self.max_scroll_y() && self.velocity.y > 0.0);
            let at_edge_x = (self.scroll_offset.x <= 0.0 && self.velocity.x < 0.0)
                || (self.scroll_offset.x >= self.max_scroll_x() && self.velocity.x > 0.0);

            if at_edge_y {
                self.velocity.y = 0.0;
            }
            if at_edge_x {
                self.velocity.x = 0.0;
            }

            if self.velocity.y.abs() < MIN_VELOCITY && self.velocity.x.abs() < MIN_VELOCITY {
                self.velocity = Point::zero();
                self.is_coasting = false;
            }
            self.refresh_stick();

            needs_repaint = true;
        }

        if self.scrollbar_policy == ScrollbarPolicy::Auto && self.scrollbar_opacity > 0.0 {
            if self.hover_scrollbar_area || self.dragging_vertical || self.dragging_horizontal {
                self.scrollbar_idle_time = 0.0;
            } else {
                self.scrollbar_idle_time += dt_secs;
                if self.scrollbar_idle_time > SCROLLBAR_FADE_DELAY {
                    self.scrollbar_opacity =
                        (self.scrollbar_opacity - SCROLLBAR_FADE_RATE * dt_secs).max(0.0);
                    needs_repaint = true;
                }
            }
        }

        needs_repaint
    }

    fn needs_repaint(&self) -> bool {
        self.is_animating()
    }

    fn set_content_size(&mut self, size: Size) {
        self.content_size = size;
        let max_y = self.max_scroll_y();
        // Лента: пока прижата к низу, растущее содержимое не уводит низ из
        // виду (первый показ — тоже к низу).
        if self.follow_end && self.stick_to_end && self.can_scroll_y() {
            self.scroll_offset.y = max_y;
        }
        // Смещение здесь не обрезается: измерение бывает промежуточным —
        // колонка со `flex-shrink` сначала меряет прокрутку в полную высоту,
        // потом ужатой, — и обрезка по промежуточному окну сбрасывала
        // прокрутку диалога при любой перестройке его содержимого. Обрезка —
        // в `set_position`, когда размеры окончательные.
    }

    /// Смещение содержимого для попадания курсора. Центрирующий сдвиг —
    /// часть этого смещения: иначе указатель уезжал бы относительно того,
    /// что нарисовано.
    fn scroll_offset(&self) -> Point {
        let center = self.center_offset();
        Point::new(
            self.scroll_offset.x - center.x,
            self.scroll_offset.y - center.y,
        )
    }

    fn is_scroll_container(&self) -> bool {
        true
    }

    fn ensure_visible(&mut self, child_rect: Rect) -> bool {
        if self.can_scroll_y() {
            let margin = 20.0;
            let visible_top = self.scroll_offset.y;
            let visible_bottom = visible_top + self.bounds.size.height;
            let child_top = child_rect.origin.y;
            let child_bottom = child_rect.origin.y + child_rect.size.height;

            if child_bottom + margin > visible_bottom {
                let target_y = (child_bottom + margin - self.bounds.size.height)
                    .clamp(0.0, self.max_scroll_y());
                self.scroll_offset.y = target_y;
                return true;
            } else if child_top - margin < visible_top {
                let target_y = (child_top - margin).max(0.0);
                self.scroll_offset.y = target_y;
                return true;
            }
        }
        false
    }

    fn scroll_to_start_of(&mut self, child_rect: Rect) -> bool {
        let mut target = self.scroll_offset;
        if self.can_scroll_y() {
            target.y = child_rect.origin.y.clamp(0.0, self.max_scroll_y());
        }
        if self.can_scroll_x() && !self.can_scroll_y() {
            target.x = child_rect.origin.x.clamp(0.0, self.max_scroll_x());
        }
        self.is_coasting = false;
        self.velocity = Point::zero();
        self.glide_to = Some(target);
        true
    }

    fn reveal_rect(&mut self, child_rect: Rect, margin: f32) -> bool {
        // Ось: минимальный сдвиг, чтобы [lo, hi] с запасом попал в область;
        // больше области — к началу.
        fn axis(offset: f32, view: f32, lo: f32, hi: f32, margin: f32, max: f32) -> f32 {
            let margin = margin.min(((view - (hi - lo)) / 2.0).max(0.0));
            let t = if hi - lo + 2.0 * margin > view || lo - margin < offset {
                lo - margin
            } else if hi + margin > offset + view {
                hi + margin - view
            } else {
                offset
            };
            t.clamp(0.0, max)
        }
        let base = self.glide_to.unwrap_or(self.scroll_offset);
        let mut target = base;
        if self.can_scroll_y() {
            target.y = axis(
                base.y,
                self.bounds.size.height,
                child_rect.origin.y,
                child_rect.origin.y + child_rect.size.height,
                margin,
                self.max_scroll_y(),
            );
        }
        if self.can_scroll_x() {
            target.x = axis(
                base.x,
                self.bounds.size.width,
                child_rect.origin.x,
                child_rect.origin.x + child_rect.size.width,
                margin,
                self.max_scroll_x(),
            );
        }
        if (target.x - self.scroll_offset.x).abs() < 0.5
            && (target.y - self.scroll_offset.y).abs() < 0.5
        {
            self.glide_to = None;
            return false;
        }
        self.is_coasting = false;
        self.velocity = Point::zero();
        self.glide_to = Some(target);
        true
    }

    fn clip_content(&self) -> bool {
        false
    }

    fn is_relayout_boundary(&self) -> bool {
        true
    }

    fn children(&self) -> &[ElementId] {
        static EMPTY: &[ElementId] = &[];
        match self.child_id {
            Some(ref id) => std::slice::from_ref(id),
            None => EMPTY,
        }
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_position(&mut self, pos: Point) {
        self.bounds.origin = pos;
        if let Some(r) = self.handle.as_ref().and_then(|h| h.0.lock().ok().and_then(|mut s| s.request.take())) {
            self.pending_offset = Some(r);
            self.velocity = Point::zero();
            self.is_coasting = false;
        }
        // Позиционирование идёт после всех проходов измерения: окно и
        // содержимое уже окончательные.
        if let Some(p) = self.pending_offset {
            self.scroll_offset = p;
            if self.max_scroll_y() >= p.y - 0.5 && self.max_scroll_x() >= p.x - 0.5 {
                self.pending_offset = None;
            }
        }
        self.scroll_offset.y = self.scroll_offset.y.min(self.max_scroll_y()).max(0.0);
        self.scroll_offset.x = self.scroll_offset.x.min(self.max_scroll_x()).max(0.0);
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.dirty_flags |= flags;
    }

    fn clear_dirty(&mut self, flags: DirtyFlags) {
        self.dirty_flags.remove(flags);
    }

    fn is_dirty(&self, flags: DirtyFlags) -> bool {
        self.dirty_flags.contains(flags)
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn set_id(&mut self, id: ElementId) {
        self.id = id;
    }

    fn mount(&mut self, _tree: &mut ElementTree) {}

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn element_type_name(&self) -> &str {
        "ScrollView"
    }

    /// Клик по ползунку — наш, детям его не отдавать (см. Page).
    fn child_at_position(&self, pos: Point) -> crate::widget::ChildHit {
        let on_thumb = (self.show_vertical_thumb() && self.vertical_thumb_rect().contains(pos))
            || (self.show_horizontal_thumb() && self.horizontal_thumb_rect().contains(pos));
        if on_thumb {
            crate::widget::ChildHit::None
        } else {
            crate::widget::ChildHit::Unknown
        }
    }

    fn reset_mss_styles(&mut self) {
        self.mss.reset();
    }
    fn mss(&self) -> Option<&crate::mss::MssFields> {
        Some(&self.mss)
    }
    fn mss_mut(&mut self) -> Option<&mut crate::mss::MssFields> {
        Some(&mut self.mss)
    }
    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.mss.apply(style);
        self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
    }

    fn apply_transition_styles(
        &mut self,
        base: &ComputedStyle,
        hover: Option<&ComputedStyle>,
        active: Option<&ComputedStyle>,
        focus: Option<&ComputedStyle>,
        selected: Option<&ComputedStyle>,
        _checked: Option<&ComputedStyle>,
    ) {
        self.mss
            .apply_transitions(base, hover, active, focus, selected);
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::ScrollBar,
            state: crate::a11y::NodeState::default(),
            properties: crate::a11y::NodeProperties::default(),
        })
    }
}

impl StyledElement for ScrollViewElement {
    fn apply_style(&mut self, _style: &ComputedStyle) {
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn classes(&self) -> &[String] {
        &self.classes
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(center: bool, viewport: Size, content: Size) -> Box<dyn Element> {
        let sv = ScrollView::new().both().center_content(center);
        let mut el = sv.create_element();
        el.layout(Constraints::tight(viewport));
        el.set_content_size(content);
        el
    }

    fn center_of(el: &dyn Element) -> Point {
        // `scroll_offset` для событий содержит центрирующий сдвиг со знаком
        // минус — по нему и проверяем, куда уехало содержимое.
        Point::new(-el.scroll_offset().x, -el.scroll_offset().y)
    }

    /// Документ уже области — стоит по центру по горизонтали.
    #[test]
    fn narrow_content_is_centered() {
        let el = element(true, Size::new(1000.0, 600.0), Size::new(600.0, 2000.0));
        let c = center_of(el.as_ref());
        assert_eq!(c.x, 200.0);
        // По вертикали содержимое переполняет область — сдвига нет.
        assert_eq!(c.y, 0.0);
    }

    /// Документ шире области — центрировать нечего, идёт обычная прокрутка.
    #[test]
    fn wide_content_is_not_centered() {
        let el = element(true, Size::new(1000.0, 600.0), Size::new(1400.0, 2000.0));
        assert_eq!(center_of(el.as_ref()), Point::zero());
    }

    /// Лента: первый показ — к низу, рост содержимого держит низ, уход
    /// пользователя вверх отцепляет, возврат к низу цепляет снова.
    #[test]
    fn initial_offset_waits_for_content_and_yields_to_user() {
        let sv = ScrollView::new()
            .vertical()
            .initial_offset(Point::new(0.0, 900.0));
        let mut el = sv.create_element();
        el.layout(Constraints::tight(Size::new(400.0, 600.0)));
        // Содержимое ещё короткое — сколько можно, смещение ждёт.
        el.set_content_size(Size::new(400.0, 1000.0));
        el.set_position(Point::zero());
        assert_eq!(el.scroll_offset().y, 400.0);
        // Дорисовалось — встаёт ровно на место.
        el.set_content_size(Size::new(400.0, 3000.0));
        el.set_position(Point::zero());
        assert_eq!(el.scroll_offset().y, 900.0);
        // Пользователь прокрутил — дальше смещение его.
        let mut ctx = crate::widget::context::EventContext::new(el.id());
        let up = Event::MouseWheel {
            delta: 120.0,
            delta_x: 0.0,
            position: Point::new(100.0, 100.0),
        };
        el.handle_event(&up, &mut ctx);
        let mine = el.scroll_offset().y;
        el.set_content_size(Size::new(400.0, 3200.0));
        el.set_position(Point::zero());
        assert_eq!(el.scroll_offset().y, mine);
    }

    #[test]
    fn follow_end_sticks_to_the_bottom_until_the_user_scrolls_up() {
        let sv = ScrollView::new().vertical().follow_end(true);
        let mut el = sv.create_element();
        el.layout(Constraints::tight(Size::new(400.0, 600.0)));
        el.set_content_size(Size::new(400.0, 2000.0));
        assert_eq!(el.scroll_offset().y, 1400.0, "первый показ — в самом низу");
        el.set_content_size(Size::new(400.0, 2600.0));
        assert_eq!(
            el.scroll_offset().y,
            2000.0,
            "стрим растит содержимое — низ держится"
        );
        // Пользователь листает вверх колесом.
        let mut ctx = crate::widget::context::EventContext::new(el.id());
        let up = Event::MouseWheel {
            delta: 120.0,
            delta_x: 0.0,
            position: Point::new(100.0, 100.0),
        };
        assert_eq!(el.handle_event(&up, &mut ctx), EventResult::Handled);
        let scrolled = el.scroll_offset().y;
        assert!(scrolled < 2000.0);
        el.set_content_size(Size::new(400.0, 3000.0));
        assert_eq!(
            el.scroll_offset().y,
            scrolled,
            "ушёл вверх — новые сообщения не дёргают ленту"
        );
        // Клавиша End возвращает к низу — и прилипание снова работает.
        assert_eq!(
            el.handle_event(&Event::KeyDown(Key::End), &mut ctx),
            EventResult::Handled
        );
        assert_eq!(el.scroll_offset().y, 2400.0);
        el.set_content_size(Size::new(400.0, 3300.0));
        assert_eq!(el.scroll_offset().y, 2700.0);
        // Без follow_end поведение прежнее: содержимое сверху.
        let mut plain = ScrollView::new().vertical().create_element();
        plain.layout(Constraints::tight(Size::new(400.0, 600.0)));
        plain.set_content_size(Size::new(400.0, 2000.0));
        assert_eq!(plain.scroll_offset().y, 0.0);
    }

    /// Горизонтальный ползунок над интерактивным содержимым: нажатие
    /// перехватывает сам ScrollView, ползунок тянется в обе стороны без
    /// скачка под курсор, а клик по дорожке переносит его туда.
    #[test]
    fn horizontal_thumb_is_intercepted_and_drags_back() {
        let mut el = ScrollView::new().horizontal().create_element();
        el.layout(Constraints::tight(Size::new(1000.0, 600.0)));
        el.set_content_size(Size::new(2000.0, 600.0));
        let mut ctx = crate::widget::context::EventContext::new(el.id());
        let left = Point::new(5.0, 597.0);
        assert!(el.intercepts_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(900.0, 597.0),
        }));
        assert_eq!(
            el.handle_event(
                &Event::MouseDown {
                    button: MouseButton::Left,
                    position: Point::new(900.0, 597.0),
                },
                &mut ctx,
            ),
            EventResult::Captured
        );
        assert_eq!(
            el.scroll_offset().x,
            1000.0,
            "клик по дорожке у правого края"
        );
        el.handle_event(
            &Event::MouseUp {
                button: MouseButton::Left,
                position: Point::new(900.0, 597.0),
            },
            &mut ctx,
        );
        el.handle_event(
            &Event::MouseDown {
                button: MouseButton::Left,
                position: Point::new(990.0, 597.0),
            },
            &mut ctx,
        );
        assert_eq!(
            el.scroll_offset().x,
            1000.0,
            "захват ползунка не сдвигает его"
        );
        el.handle_event(&Event::MouseMove(left), &mut ctx);
        assert_eq!(el.scroll_offset().x, 0.0, "ползунок вернулся влево");
        assert!(!el.intercepts_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(500.0, 300.0),
        }));
    }

    /// Клавиши общей рассылки (без фокуса) прокрутка берёт, только когда
    /// указатель над ней; по цепочке фокуса — всегда.
    #[test]
    fn broadcast_keys_need_pointer_over() {
        let mut el = element(false, Size::new(1000.0, 600.0), Size::new(1000.0, 2000.0));
        el.set_position(Point::new(0.0, 100.0));
        let mut ctx = EventContext::new(ElementId(1));
        ctx.cursor_position = Point::new(500.0, 20.0);
        assert_eq!(el.handle_event(&Event::KeyDown(Key::Down), &mut ctx), EventResult::Ignored);
        assert_eq!(el.scroll_offset().y, 0.0);
        ctx.via_focus = true;
        assert!(el.handle_event(&Event::KeyDown(Key::Down), &mut ctx).is_handled());
        ctx.via_focus = false;
        ctx.cursor_position = Point::new(500.0, 300.0);
        assert!(el.handle_event(&Event::KeyDown(Key::Down), &mut ctx).is_handled());
        assert_eq!(el.scroll_offset().y, 80.0);
    }

    /// Без явного включения поведение прежнее — прижатие к левому верхнему углу.
    #[test]
    fn centering_is_opt_in() {
        let el = element(false, Size::new(1000.0, 600.0), Size::new(600.0, 200.0));
        assert_eq!(center_of(el.as_ref()), Point::zero());
    }
}
