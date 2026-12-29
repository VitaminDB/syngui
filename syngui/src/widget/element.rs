use crate::core::{Point, Rect, Size};
use crate::input::{Event, EventResult};
use crate::layout::{Constraints, CrossAxisAlignment, MainAxisAlignment};
use crate::render::DisplayList;
use crate::widget::context::EventContext;
use crate::widget::{DirtyFlags, ElementId, UpdateContext, Widget};
use std::any::Any;
use std::time::Duration;

/// Выравнивание единственного ребёнка внутри бокса с явным размером
/// (MSS `justify-content` — по горизонтали, `align-items` — по вертикали).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxAlign {
    Start,
    Center,
    End,
}

impl BoxAlign {
    /// Разбор значения MSS: `start|flex-start|left|top`, `center`,
    /// `end|flex-end|right|bottom`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "start" | "flex-start" | "left" | "top" => Self::Start,
            "center" => Self::Center,
            "end" | "flex-end" | "right" | "bottom" => Self::End,
            _ => return None,
        })
    }

    pub fn offset(self, free: f32) -> f32 {
        match self {
            Self::Start => 0.0,
            Self::Center => free / 2.0,
            Self::End => free,
        }
    }
}

#[derive(Debug, Clone)]
pub enum LayoutHint {
    Center,
    /// Бокс с явным размером (как `Container`), ребёнок выравнивается во
    /// внутренней области по `h`/`v`. Даёт `DecoratedBox` с MSS
    /// `justify-content` / `align-items`.
    Aligned {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        h: BoxAlign,
        v: BoxAlign,
    },
    Column {
        gap: f32,
        cross_align: CrossAxisAlignment,
        main_align: MainAxisAlignment,
        padding_left: f32,
        padding_top: f32,
        padding_right: f32,
        padding_bottom: f32,
        expand: bool,
    },
    Row {
        gap: f32,
        offset_x: f32,
        cross_align: CrossAxisAlignment,
        main_align: MainAxisAlignment,
        padding_left: f32,
        padding_top: f32,
        padding_right: f32,
        padding_bottom: f32,
    },
    Stack {
        expand: bool,
    },
    /// Бокс с пропорциями ширина/высота; ребёнок — на весь бокс.
    AspectRatio {
        ratio: f32,
        max_height: f32,
    },
    Padding {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
    Grid {
        columns: usize,
        row_gap: f32,
        col_gap: f32,
        masonry: bool,
        /// > 0 — число колонок по ширине: сколько влезет колонок не уже этой
        /// (не меньше одной); `columns` тогда не действует.
        min_col_width: f32,
    },
    Scroll {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        unbounded_width: bool,
        unbounded_height: bool,
    },
    HorizontalPages,
    Split {
        horizontal: bool,
        ratio: f32,
        divider: f32,
    },
    AnimatedSize,
    /// Переключатель содержимого: дети лежат друг на друге, размер
    /// контейнера — анимированный размер последнего ребёнка (входящего).
    Switcher,
    Container {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
    Loose,
    Portal {
        anchor: u8,
        margin_a: f32,
        margin_b: f32,
    },
    FloatingWindow {
        x: f32,
        y: f32,
    },
    Flex {
        col_gap: f32,
        row_gap: f32,
        justify: MainAxisAlignment,
        align_items: CrossAxisAlignment,
    },
    Tooltip {
        position: u8,
        gap: f32,
        padding_l: f32,
        padding_t: f32,
        padding_r: f32,
        padding_b: f32,
    },
    TabBar {
        equal_width: bool,
        gap: f32,
    },
    Positioned {
        x: f32,
        y: f32,
        /// Координаты — поверхности (как CSS `position: fixed`), а не родителя;
        /// размер в родительский Stack не входит.
        fixed: bool,
    },
    PanZoom,
    /// Раскладка по ширине: `wide`, а при доступной ширине меньше `breakpoint` —
    /// `narrow` (ряд «подпись — поле» на узком экране становится колонкой).
    /// Движок сводит её к одной из двух при измерении, остальной код видит
    /// только конкретную подсказку (см. `ElementNode::set_hint`).
    Adaptive {
        breakpoint: f32,
        wide: Box<LayoutHint>,
        narrow: Box<LayoutHint>,
    },
}

impl Default for LayoutHint {
    fn default() -> Self {
        LayoutHint::Center
    }
}

pub trait Element: Send {
    fn update(&mut self, widget: &dyn Widget, ctx: &mut UpdateContext);

    fn layout(&mut self, constraints: Constraints) -> Size;

    fn build_display_list(&self, list: &mut DisplayList, clip: Rect);

    fn post_build_display_list(&self, _list: &mut DisplayList, _clip: Rect) {}

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult;

    fn animate(&mut self, _dt: Duration) -> bool {
        false
    }

    /// Сигнал, на который элемент подписан (`subscribe_element`),
    /// изменился, а пересборки детей элементу не нужно. `true` — элемент
    /// сменил состояние (например, запустил анимацию): дерево отметит ему
    /// раскладку и перерисовку и возьмёт в реестр анимаций. Без этого
    /// элемент узнавал о сигнале только со следующим своим событием или
    /// раскладкой.
    fn on_signal_change(&mut self) -> bool {
        false
    }

    /// Палец, коснувшийся точки `pos` (координаты элемента), тянет элемент
    /// как мышь с зажатой левой кнопкой: дерево отдаёт ему `MouseDown` сразу
    /// при касании, движение пальца — `MouseMove`, отпускание — `MouseUp`,
    /// а тап и долгое нажатие этим пальцем не синтезируются. Для элементов,
    /// которые перетаскивают мышью (ползунки, разделители, поля палитры) и
    /// не разбирают `Touch*` сами; `true` — только над самой ручкой, иначе
    /// палец над элементом перестанет прокручивать предков.
    fn drags_with_touch(&self, _pos: Point) -> bool {
        false
    }

    /// Элемент разбирает щипок двумя пальцами ([`GestureDetector::on_pinch`]).
    /// Когда второй палец ложится, а первый уже захватил вложенный элемент
    /// (прокрутка, список), дерево отдаёт оба пальца ближайшему такому
    /// предку: щипок работает поверх любой прокрутки.
    ///
    /// [`GestureDetector::on_pinch`]: crate::widgets::GestureDetector::on_pinch
    fn wants_pinch(&self) -> bool {
        false
    }

    /// Отладка: внутреннее состояние ввода/жеста элемента для дампа дерева (`None` — нечего сказать).
    fn debug_state(&self) -> Option<String> {
        None
    }

    fn needs_repaint(&self) -> bool {
        false
    }

    fn children(&self) -> &[ElementId];

    fn bounds(&self) -> Rect;

    fn set_position(&mut self, pos: Point);

    fn mark_dirty(&mut self, flags: DirtyFlags);

    fn clear_dirty(&mut self, flags: DirtyFlags);

    fn is_dirty(&self, flags: DirtyFlags) -> bool;

    fn id(&self) -> ElementId;

    fn set_id(&mut self, id: ElementId);

    fn hit_test(&self, point: Point) -> bool {
        self.bounds().contains(point)
    }

    fn wants_tab(&self) -> bool {
        false
    }

    /// Фокусный элемент сам разбирает клавишу, которую иначе забирает окно
    /// (F12 — инструменты разработчика): переход к определению в редакторе.
    fn wants_key(&self, _key: crate::input::Key) -> bool {
        false
    }

    fn passthrough_hit_test(&self) -> bool {
        false
    }

    /// Принимает ли элемент-ввод фокус по клику в этой точке. По умолчанию —
    /// во всей своей области (`find_text_input_at` уже проверил `hit_test`).
    /// Контейнер с чужими виджетами внутри (редактор документа с
    /// врезками-объектами: доска, диаграмма) отдаёт `false` над ними —
    /// тогда клик по врезке снимает фокус и каретку с контейнера, а не
    /// оставляет их в соседнем блоке.
    fn text_input_hit(&self, _point: Point) -> bool {
        true
    }

    /// Щелчок в этой точке отдаёт элементу фокус клавиатуры, хотя сам он
    /// не текстовое поле: например, таблица со строкой ввода в заголовке.
    fn keyboard_focus_hit(&self, _point: Point) -> bool {
        false
    }

    fn preserves_focus(&self) -> bool {
        false
    }

    fn overlay_request(&self) -> Option<(Rect, bool)> {
        None
    }

    /// Точка (координаты окна) в «прозрачной зоне» оверлея: события мыши
    /// в ней минуют оверлей (даже модальный) и идут к виджетам под ним.
    /// Строка меню: открытое меню пропускает наведение и щелчки по заголовкам.
    fn overlay_pass_through(&self, _point: Point) -> bool {
        false
    }

    /// Прямоугольник каретки в координатах окна — туда IME ставит окно
    /// кандидатов (`Window::set_ime_cursor_area`). `None` — элемент текст
    /// не вводит или каретки сейчас нет.
    fn ime_cursor_area(&self) -> Option<Rect> {
        None
    }

    /// Часть элемента, которую показать над экранной клавиатурой (в тех же
    /// координатах, что `bounds`): редактируемая строка таблицы или сетки
    /// свойств. `None` — весь элемент.
    fn keyboard_reveal_rect(&self) -> Option<Rect> {
        None
    }

    fn mount(&mut self, tree: &mut super::ElementTree);

    fn take_focus_request(&mut self) -> bool {
        false
    }

    fn layout_hint(&self) -> LayoutHint {
        LayoutHint::Center
    }

    /// Занимать всё отведённое место (конечные `max_width`/`max_height`), даже
    /// когда дети своего размера не дают — все в `Positioned`. Область касаний
    /// `MultiTouch` иначе схлопывалась бы до нуля. По умолчанию — нет: размер
    /// по раскладке, `Stack(Expand)` в свободной поперечной оси Row остаётся
    /// высотой в содержимое.
    fn fills_available(&self) -> bool {
        false
    }

    fn explicit_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        let _ = (parent_width, parent_height);
        (None, None)
    }

    fn min_max_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
        let _ = (parent_width, parent_height);
        (None, None, None, None)
    }

    fn margin(&self) -> crate::core::EdgeInsets {
        crate::core::EdgeInsets::default()
    }

    fn set_classes(&mut self, _classes: Vec<String>) {}

    fn get_classes(&self) -> &[String] {
        &[]
    }

    fn set_inline_styles(&mut self, _styles: Vec<(String, crate::mss::StyleValue)>) {}

    fn get_inline_styles(&self) -> &[(String, crate::mss::StyleValue)] {
        &[]
    }

    fn apply_computed_style(&mut self, _style: &crate::mss::ComputedStyle) {}

    fn mss(&self) -> Option<&crate::mss::MssFields> {
        None
    }

    /// Изменяемые стили MSS: через них дерево запускает и тикает ``
    /// у элементов, которые не делают этого сами (см. `ticks_own_keyframes`).
    fn mss_mut(&mut self) -> Option<&mut crate::mss::MssFields> {
        None
    }

    /// Элемент сам тикает `keyframe_animation` в `animate()`; иначе — дерево.
    fn ticks_own_keyframes(&self) -> bool {
        false
    }

    /// Элемент сам рисует прозрачность из ``/переходов; иначе дерево
    /// оборачивает его поддерево слоем `push_opacity`.
    fn paints_own_opacity(&self) -> bool {
        false
    }

    /// Контур текста элемента (MSS `text-stroke`): дерево включает его в
    /// списке отрисовки на время рисования элемента.
    fn text_stroke(&self) -> Option<crate::mss::fields::TextStroke> {
        self.mss().and_then(|m| m.text_stroke)
    }

    fn reset_mss_styles(&mut self) {}

    fn element_type_name(&self) -> &str {
        ""
    }

    fn apply_transition_styles(
        &mut self,
        _base: &crate::mss::ComputedStyle,
        _hover: Option<&crate::mss::ComputedStyle>,
        _active: Option<&crate::mss::ComputedStyle>,
        _focus: Option<&crate::mss::ComputedStyle>,
        _selected: Option<&crate::mss::ComputedStyle>,
        _checked: Option<&crate::mss::ComputedStyle>,
    ) {
    }

    /// Слой `:disabled` (база + правила с `:disabled`). Элементы, у которых
    /// есть выключенное состояние, берут из него цвета, пока выключены.
    fn apply_disabled_style(&mut self, _disabled: Option<&crate::mss::ComputedStyle>) {}

    /// Тикает ли элемент переходы своих `MssFields` в `animate()` и рисует
    /// ли промежуточные цвета. Только таким элементам каскад включает
    /// перетекание цветов при смене темы: у остальных переход застрял бы на
    /// первом кадре.
    fn ticks_mss_transitions(&self) -> bool {
        false
    }

    /// По умолчанию — у любого элемента со стилями MSS (раньше только у
    /// DecoratedBox: `animation:` на Row, Text, Icon, Button… молча не работал).
    fn setup_keyframe_animation(
        &mut self,
        style: &crate::mss::ComputedStyle,
        stylesheet: &crate::mss::StyleSheet,
    ) {
        if let Some(m) = self.mss_mut() {
            m.setup_keyframe_animation(style, stylesheet);
        }
    }

    fn is_visible(&self) -> bool {
        true
    }

    fn active_child_count(&self) -> usize {
        usize::MAX
    }

    fn intercepts_child_events(&self) -> bool {
        false
    }

    /// Приоритет цели переноса (`DropArea`): цели с большим приоритетом
    /// получают DragMove/Drop раньше более глубоких — так узкая полоса у края
    /// док-области перебивает группы вкладок под ней. По умолчанию 0.
    fn drop_priority(&self) -> i32 {
        0
    }

    /// Событие до детей, без права его забрать (фаза погружения): контейнер
    /// узнаёт о нажатии над своим содержимым, а нажатие всё равно получает
    /// ребёнок. ScrollView так останавливает инерцию: иначе лента катится
    /// между нажатием и отпусканием, кнопка видит отпускание мимо себя и
    /// щелчок пропадает. `event` — в координатах этого элемента.
    fn preview_event(&mut self, _event: &Event) {}

    /// Перехват отдельного события: элемент забирает его себе, не пуская
    /// к детям. По умолчанию — то же, что [`Element::intercepts_child_events`];
    /// переопределяют, когда перехватить нужно ровно один вид событий, а
    /// остальные (наведение, колесо) ребёнку по-прежнему нужны.
    fn intercepts_event(&self, _event: &Event) -> bool {
        self.intercepts_child_events()
    }

    /// То же с текущими модификаторами клавиатуры — для перехвата сочетаний
    /// (Ctrl+N), не отнимая у поля ввода саму букву. По умолчанию —
    /// [`Element::intercepts_event`].
    fn intercepts_event_with(&self, event: &Event, _mods: crate::input::Modifiers) -> bool {
        self.intercepts_event(event)
    }

    /// Нажатие `event` (в координатах элемента) попадает на собственную
    /// полосу прокрутки элемента. Нужен для вложенных прокручиваемых
    /// областей: полосу внутреннего списка внешняя область не перехватывает.
    fn scrollbar_hit(&self, _event: &Event) -> bool {
        false
    }

    fn set_content_size(&mut self, _size: Size) {}

    fn set_viewport_size(&mut self, _size: Size) {}

    /// Наибольшая высота содержимого оверлея с высотой «по содержимому»
    /// (окно не выше вьюпорта). `None` — не ограничено.
    fn content_max_height(&self) -> Option<f32> {
        None
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        None
    }

    /// Части рисованного элемента для доступности (строки, пункты): узел и его
    /// прямоугольник в координатах окна. Щелчок по узлу — в центр прямоугольника.
    fn accessibility_children(&self) -> Vec<(crate::a11y::AccessibilityInfo, crate::core::Rect)> {
        Vec::new()
    }

    fn clip_content(&self) -> bool {
        false
    }

    fn clip_corner_radius(&self) -> [f32; 4] {
        [0.0; 4]
    }

    fn scroll_offset(&self) -> Point {
        Point::zero()
    }

    fn event_scale(&self) -> f32 {
        1.0
    }

    fn is_scroll_container(&self) -> bool {
        false
    }

    fn ensure_visible(&mut self, _child_rect: Rect) -> bool {
        false
    }

    /// Прокрутить так, чтобы начало `child_rect` (в координатах
    /// содержимого) встало к началу области — плавно, если контейнер умеет.
    /// По умолчанию — как `ensure_visible`.
    fn scroll_to_start_of(&mut self, child_rect: Rect) -> bool {
        self.ensure_visible(child_rect)
    }

    /// Показать `child_rect` (в координатах содержимого) целиком с запасом
    /// `margin` по обеим осям, сдвинувшись как можно меньше — плавно, если
    /// контейнер умеет ([`crate::widgets::reveal_named`]). По умолчанию —
    /// как `ensure_visible`.
    fn reveal_rect(&mut self, child_rect: Rect, _margin: f32) -> bool {
        self.ensure_visible(child_rect)
    }

    fn manages_own_children(&self) -> bool {
        false
    }

    fn needs_rebuild(&self) -> bool {
        false
    }

    fn build_children(&self) -> Vec<Box<dyn super::Widget>> {
        Vec::new()
    }

    fn clear_rebuild(&mut self) {}

    fn set_row_bounds(&mut self, _bounds: Vec<(f32, f32)>) {}

    /// Нужны ли контейнеру с `LayoutHint::Scroll` прямоугольники элементов
    /// содержимого (детей его ребёнка) после позиционирования — см.
    /// [`Self::set_content_child_rects`]. По умолчанию нет: сбор не бесплатен.
    fn wants_content_child_rects(&self) -> bool {
        false
    }

    /// Абсолютные прямоугольники детей содержимого (например, ячеек `Row`
    /// внутри ленты), в порядке детей; зовётся после позиционирования, если
    /// [`Self::wants_content_child_rects`].
    fn set_content_child_rects(&mut self, _rects: &[Rect]) {}

    fn is_relayout_boundary(&self) -> bool {
        false
    }

    fn visible_child_indices(&self, _cull: Rect, _out: &mut Vec<usize>) -> bool {
        false
    }

    fn child_at_position(&self, _pos: Point) -> ChildHit {
        ChildHit::Unknown
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        None
    }

    fn wants_animate_tick(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ChildHit {
    Unknown,
    None,
    Index(usize),
}

impl Element for Box<dyn Element> {
    fn update(&mut self, widget: &dyn Widget, ctx: &mut UpdateContext) {
        self.as_mut().update(widget, ctx)
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        self.as_mut().layout(constraints)
    }

    fn take_focus_request(&mut self) -> bool {
        self.as_mut().take_focus_request()
    }

    fn build_display_list(&self, list: &mut DisplayList, clip: Rect) {
        self.as_ref().build_display_list(list, clip)
    }

    fn post_build_display_list(&self, list: &mut DisplayList, clip: Rect) {
        self.as_ref().post_build_display_list(list, clip)
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        self.as_mut().handle_event(event, ctx)
    }

    fn animate(&mut self, dt: Duration) -> bool {
        self.as_mut().animate(dt)
    }

    fn on_signal_change(&mut self) -> bool {
        self.as_mut().on_signal_change()
    }

    fn drags_with_touch(&self, pos: Point) -> bool {
        self.as_ref().drags_with_touch(pos)
    }

    fn wants_pinch(&self) -> bool {
        self.as_ref().wants_pinch()
    }

    fn needs_repaint(&self) -> bool {
        self.as_ref().needs_repaint()
    }

    fn children(&self) -> &[ElementId] {
        self.as_ref().children()
    }

    fn bounds(&self) -> Rect {
        self.as_ref().bounds()
    }

    fn hit_test(&self, point: Point) -> bool {
        self.as_ref().hit_test(point)
    }

    fn wants_tab(&self) -> bool {
        self.as_ref().wants_tab()
    }

    fn wants_key(&self, key: crate::input::Key) -> bool {
        self.as_ref().wants_key(key)
    }

    fn passthrough_hit_test(&self) -> bool {
        self.as_ref().passthrough_hit_test()
    }

    fn text_input_hit(&self, point: Point) -> bool {
        self.as_ref().text_input_hit(point)
    }

    fn keyboard_focus_hit(&self, point: Point) -> bool {
        self.as_ref().keyboard_focus_hit(point)
    }

    fn overlay_request(&self) -> Option<(Rect, bool)> {
        self.as_ref().overlay_request()
    }

    fn overlay_pass_through(&self, point: Point) -> bool {
        self.as_ref().overlay_pass_through(point)
    }

    fn ime_cursor_area(&self) -> Option<Rect> {
        self.as_ref().ime_cursor_area()
    }

    fn keyboard_reveal_rect(&self) -> Option<Rect> {
        self.as_ref().keyboard_reveal_rect()
    }

    fn set_position(&mut self, pos: Point) {
        self.as_mut().set_position(pos)
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.as_mut().mark_dirty(flags)
    }

    fn clear_dirty(&mut self, flags: DirtyFlags) {
        self.as_mut().clear_dirty(flags)
    }

    fn is_dirty(&self, flags: DirtyFlags) -> bool {
        self.as_ref().is_dirty(flags)
    }

    fn id(&self) -> ElementId {
        self.as_ref().id()
    }

    fn set_id(&mut self, id: ElementId) {
        self.as_mut().set_id(id)
    }

    fn mount(&mut self, tree: &mut super::ElementTree) {
        self.as_mut().mount(tree)
    }

    fn layout_hint(&self) -> LayoutHint {
        self.as_ref().layout_hint()
    }

    fn fills_available(&self) -> bool {
        self.as_ref().fills_available()
    }

    fn explicit_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        self.as_ref()
            .explicit_dimensions(parent_width, parent_height)
    }

    fn margin(&self) -> crate::core::EdgeInsets {
        self.as_ref().margin()
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.as_mut().set_classes(classes)
    }

    fn get_classes(&self) -> &[String] {
        self.as_ref().get_classes()
    }

    fn set_inline_styles(&mut self, styles: Vec<(String, crate::mss::StyleValue)>) {
        self.as_mut().set_inline_styles(styles)
    }

    fn get_inline_styles(&self) -> &[(String, crate::mss::StyleValue)] {
        self.as_ref().get_inline_styles()
    }

    fn apply_computed_style(&mut self, style: &crate::mss::ComputedStyle) {
        self.as_mut().apply_computed_style(style)
    }

    fn mss(&self) -> Option<&crate::mss::MssFields> {
        self.as_ref().mss()
    }

    fn mss_mut(&mut self) -> Option<&mut crate::mss::MssFields> {
        self.as_mut().mss_mut()
    }

    fn setup_keyframe_animation(
        &mut self,
        style: &crate::mss::ComputedStyle,
        stylesheet: &crate::mss::StyleSheet,
    ) {
        self.as_mut().setup_keyframe_animation(style, stylesheet)
    }

    fn ticks_own_keyframes(&self) -> bool {
        self.as_ref().ticks_own_keyframes()
    }

    fn paints_own_opacity(&self) -> bool {
        self.as_ref().paints_own_opacity()
    }

    fn text_stroke(&self) -> Option<crate::mss::fields::TextStroke> {
        self.as_ref().text_stroke()
    }

    fn reset_mss_styles(&mut self) {
        self.as_mut().reset_mss_styles()
    }

    fn element_type_name(&self) -> &str {
        self.as_ref().element_type_name()
    }

    fn apply_transition_styles(
        &mut self,
        base: &crate::mss::ComputedStyle,
        hover: Option<&crate::mss::ComputedStyle>,
        active: Option<&crate::mss::ComputedStyle>,
        focus: Option<&crate::mss::ComputedStyle>,
        selected: Option<&crate::mss::ComputedStyle>,
        checked: Option<&crate::mss::ComputedStyle>,
    ) {
        self.as_mut()
            .apply_transition_styles(base, hover, active, focus, selected, checked)
    }

    fn apply_disabled_style(&mut self, disabled: Option<&crate::mss::ComputedStyle>) {
        self.as_mut().apply_disabled_style(disabled)
    }

    fn ticks_mss_transitions(&self) -> bool {
        self.as_ref().ticks_mss_transitions()
    }

    fn is_visible(&self) -> bool {
        self.as_ref().is_visible()
    }

    fn active_child_count(&self) -> usize {
        self.as_ref().active_child_count()
    }

    fn intercepts_child_events(&self) -> bool {
        self.as_ref().intercepts_child_events()
    }

    fn intercepts_event(&self, event: &Event) -> bool {
        self.as_ref().intercepts_event(event)
    }

    fn preview_event(&mut self, event: &Event) {
        self.as_mut().preview_event(event)
    }

    fn intercepts_event_with(&self, event: &Event, mods: crate::input::Modifiers) -> bool {
        self.as_ref().intercepts_event_with(event, mods)
    }

    fn scrollbar_hit(&self, event: &Event) -> bool {
        self.as_ref().scrollbar_hit(event)
    }

    fn set_content_size(&mut self, size: Size) {
        self.as_mut().set_content_size(size)
    }

    fn content_max_height(&self) -> Option<f32> {
        self.as_ref().content_max_height()
    }

    fn set_viewport_size(&mut self, size: Size) {
        self.as_mut().set_viewport_size(size)
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        self.as_ref().accessibility_info()
    }

    fn preserves_focus(&self) -> bool {
        self.as_ref().preserves_focus()
    }

    fn accessibility_children(&self) -> Vec<(crate::a11y::AccessibilityInfo, crate::core::Rect)> {
        self.as_ref().accessibility_children()
    }

    fn clip_content(&self) -> bool {
        self.as_ref().clip_content()
    }

    fn clip_corner_radius(&self) -> [f32; 4] {
        self.as_ref().clip_corner_radius()
    }

    fn scroll_offset(&self) -> Point {
        self.as_ref().scroll_offset()
    }

    fn event_scale(&self) -> f32 {
        self.as_ref().event_scale()
    }

    fn is_scroll_container(&self) -> bool {
        self.as_ref().is_scroll_container()
    }

    fn ensure_visible(&mut self, child_rect: Rect) -> bool {
        self.as_mut().ensure_visible(child_rect)
    }

    fn scroll_to_start_of(&mut self, child_rect: Rect) -> bool {
        self.as_mut().scroll_to_start_of(child_rect)
    }

    fn reveal_rect(&mut self, child_rect: Rect, margin: f32) -> bool {
        self.as_mut().reveal_rect(child_rect, margin)
    }

    fn manages_own_children(&self) -> bool {
        self.as_ref().manages_own_children()
    }

    fn needs_rebuild(&self) -> bool {
        self.as_ref().needs_rebuild()
    }

    fn build_children(&self) -> Vec<Box<dyn super::Widget>> {
        self.as_ref().build_children()
    }

    fn clear_rebuild(&mut self) {
        self.as_mut().clear_rebuild()
    }

    fn set_row_bounds(&mut self, bounds: Vec<(f32, f32)>) {
        self.as_mut().set_row_bounds(bounds)
    }

    fn wants_content_child_rects(&self) -> bool {
        self.as_ref().wants_content_child_rects()
    }

    fn set_content_child_rects(&mut self, rects: &[Rect]) {
        self.as_mut().set_content_child_rects(rects)
    }

    fn is_relayout_boundary(&self) -> bool {
        self.as_ref().is_relayout_boundary()
    }

    fn visible_child_indices(&self, cull: Rect, out: &mut Vec<usize>) -> bool {
        self.as_ref().visible_child_indices(cull, out)
    }

    fn child_at_position(&self, pos: Point) -> ChildHit {
        self.as_ref().child_at_position(pos)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        self.as_mut().as_any_mut()
    }

    fn wants_animate_tick(&self) -> bool {
        self.as_ref().wants_animate_tick()
    }
}

pub trait EventContextExt {
    fn request_paint(&mut self);

    fn request_layout(&mut self);

    fn emit<E: Any>(&mut self, event: E);
}

impl EventContextExt for EventContext {
    fn request_paint(&mut self) {
        self.capture();
    }

    fn request_layout(&mut self) {
        self.capture();
    }

    fn emit<E: Any>(&mut self, _event: E) {
        self.capture();
    }
}
