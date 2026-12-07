use crate::core::sync::Mutex;
use crate::core::{Color, Point, Rect, RectExt, Size};
use crate::gpu::image_store::{ImageLoadState, ImageSource, ImageStore};
use crate::input::{CursorIcon, Event, EventResult, Key, Modifiers, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, Dimension, TextAlign, TextDecoration};
use crate::mss::{IconState, MssFields};
use crate::render::{Border, DisplayList, TextureId};
use crate::widget::context::{EventContext, EventContextExt};
use crate::widget::{
    DirtyFlags, Element, ElementId, ElementTree, StyledElement, UpdateContext, Widget,
};
use std::any::Any;
use std::sync::Arc;

use super::list_view::SelectionMode;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeNodeDecoration {
    pub label_color: Option<Color>,
    pub icon_color: Option<Color>,
    pub badge_color: Option<Color>,
    pub strikethrough: bool,
    /// Подпись у правого края строки (статус `M`/`A`/`D`, счётчик…).
    pub trailing: Option<String>,
    pub trailing_color: Option<Color>,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub icon_image: Option<(String, Arc<Vec<u8>>)>,
    pub opacity: Option<f32>,
    pub children: Vec<TreeNode>,
    pub expanded: bool,
    pub decoration: Option<TreeNodeDecoration>,
    pub tooltip: Option<String>,
}

impl TreeNode {
    pub fn leaf(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            icon_image: None,
            opacity: None,
            children: Vec::new(),
            expanded: false,
            decoration: None,
            tooltip: None,
        }
    }

    pub fn branch(
        id: impl Into<String>,
        label: impl Into<String>,
        children: Vec<TreeNode>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            icon_image: None,
            opacity: None,
            children,
            expanded: false,
            decoration: None,
            tooltip: None,
        }
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        let t = text.into();
        self.tooltip = (!t.trim().is_empty()).then_some(t);
        self
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn icon_image(mut self, key: impl Into<String>, bytes: Vec<u8>) -> Self {
        self.icon_image = Some((key.into(), Arc::new(bytes)));
        self
    }

    pub fn opacity(mut self, alpha: f32) -> Self {
        self.opacity = Some(alpha.clamp(0.0, 1.0));
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn decoration(mut self, deco: TreeNodeDecoration) -> Self {
        self.decoration = Some(deco);
        self
    }

    pub fn label_color(mut self, c: Color) -> Self {
        let mut deco = self.decoration.take().unwrap_or_default();
        deco.label_color = Some(c);
        self.decoration = Some(deco);
        self
    }

    pub fn badge(mut self, c: Color) -> Self {
        let mut deco = self.decoration.take().unwrap_or_default();
        deco.badge_color = Some(c);
        self.decoration = Some(deco);
        self
    }

    /// Подпись у правого края строки: буква статуса, счётчик.
    pub fn trailing(mut self, text: impl Into<String>, color: Option<Color>) -> Self {
        let mut deco = self.decoration.take().unwrap_or_default();
        deco.trailing = Some(text.into());
        deco.trailing_color = color;
        self.decoration = Some(deco);
        self
    }

    pub fn strikethrough(mut self, on: bool) -> Self {
        let mut deco = self.decoration.take().unwrap_or_default();
        deco.strikethrough = on;
        self.decoration = Some(deco);
        self
    }
}

#[derive(Clone, Debug)]
struct FlatNode {
    id: String,
    label: String,
    icon: Option<String>,
    icon_image: Option<(String, Arc<Vec<u8>>)>,
    opacity: Option<f32>,
    depth: usize,
    has_children: bool,
    expanded: bool,
    decoration: Option<TreeNodeDecoration>,
    tooltip: Option<String>,
}

/// Задержка подсказки узла, с.
const TIP_DELAY_SECS: f32 = 0.5;
/// Наибольшая ширина подсказки.
const TIP_MAX_W: f32 = 460.0;

fn flatten_nodes(nodes: &[TreeNode], depth: usize, result: &mut Vec<FlatNode>) {
    for node in nodes {
        result.push(FlatNode {
            id: node.id.clone(),
            label: node.label.clone(),
            icon: node.icon.clone(),
            icon_image: node.icon_image.clone(),
            opacity: node.opacity,
            depth,
            has_children: !node.children.is_empty(),
            expanded: node.expanded,
            decoration: node.decoration.clone(),
            tooltip: node.tooltip.clone(),
        });
        if node.expanded && !node.children.is_empty() {
            flatten_nodes(&node.children, depth + 1, result);
        }
    }
}

fn toggle_node(nodes: &mut [TreeNode], target_id: &str) -> bool {
    for node in nodes.iter_mut() {
        if node.id == target_id {
            node.expanded = !node.expanded;
            return true;
        }
        if toggle_node(&mut node.children, target_id) {
            return true;
        }
    }
    false
}

type KeyCb = Arc<Mutex<dyn FnMut(&str, Key, Modifiers) -> bool + Send>>;
/// Итог переименования строки: `(id, Some(новое имя))` — Enter или щелчок мимо, `(id, None)` — Esc.
type RenameCb = Arc<Mutex<dyn FnMut(&str, Option<&str>) + Send>>;

/// Переименование строки на месте: текст, курсор и начало выделения (в символах).
#[derive(Clone, Debug)]
struct InlineEdit {
    id: String,
    text: Vec<char>,
    cursor: usize,
    anchor: usize,
}

impl InlineEdit {
    fn sel(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
    fn delete_sel(&mut self) -> bool {
        let (a, b) = self.sel();
        if a == b {
            return false;
        }
        self.text.drain(a..b);
        self.cursor = a;
        self.anchor = a;
        true
    }
    fn insert(&mut self, s: &str) {
        self.delete_sel();
        for ch in s.chars().filter(|c| !c.is_control()) {
            self.text.insert(self.cursor, ch);
            self.cursor += 1;
        }
        self.anchor = self.cursor;
    }
    fn string(&self) -> String {
        self.text.iter().collect()
    }
}

pub struct TreeView {
    nodes: Vec<TreeNode>,
    indent: f32,
    item_height: f32,
    show_lines: bool,
    selection_mode: SelectionMode,
    selected: Vec<String>,
    on_select: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_toggle: Option<Arc<Mutex<dyn FnMut(&str, bool) + Send>>>,
    /// Правый щелчок по строке: выделить её и сообщить id (вместо `on_select`) —
    /// контекстное меню знает, над чем открыто.
    on_context: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    /// Двойной щелчок по строке (открыть элемент): `f(id)` — после `on_select` первого щелчка.
    on_activate: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_key: Option<KeyCb>,
    on_navigate: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_selection: Option<Arc<Mutex<dyn FnMut(&[String]) + Send>>>,
    renaming: Option<String>,
    on_rename: Option<RenameCb>,
    on_drop: Option<DropCb>,
    width: Option<Dimension>,
    height: Option<Dimension>,
    classes: Vec<String>,
}

/// Перетаскивание строки на другую: `f(откуда, куда)` (id строк).
type DropCb = Arc<Mutex<dyn FnMut(&str, &str) + Send>>;

impl TreeView {
    pub fn new(nodes: Vec<TreeNode>) -> Self {
        Self {
            nodes,
            indent: 24.0,
            item_height: 32.0,
            show_lines: false,
            selection_mode: SelectionMode::None,
            selected: Vec::new(),
            on_select: None,
            on_toggle: None,
            on_context: None,
            on_activate: None,
            on_drop: None,
            on_key: None,
            on_navigate: None,
            on_selection: None,
            renaming: None,
            on_rename: None,
            width: None,
            height: None,
            classes: Vec::new(),
        }
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        crate::widget::push_classes(&mut self.classes, class.into());
        self
    }

    pub fn indent(mut self, indent: f32) -> Self {
        self.indent = indent;
        self
    }
    pub fn item_height(mut self, h: f32) -> Self {
        self.item_height = h;
        self
    }
    pub fn show_lines(mut self, show: bool) -> Self {
        self.show_lines = show;
        self
    }
    pub fn selection_mode(mut self, mode: SelectionMode) -> Self {
        self.selection_mode = mode;
        self
    }
    pub fn selected(mut self, ids: Vec<String>) -> Self {
        self.selected = ids;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(Dimension::Px(w));
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(Dimension::Px(h));
        self
    }

    pub fn on_select(mut self, f: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_select = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Клавиша, когда дерево в фокусе (после щелчка по нему): `f(id выделенной строки
    /// или "", клавиша, модификаторы)` → `true`, если обработана. Стрелки, Home/End,
    /// PageUp/PageDown дерево обрабатывает само (см. [`TreeView::on_navigate`]).
    pub fn on_key(mut self, f: impl FnMut(&str, Key, Modifiers) -> bool + Send + 'static) -> Self {
        self.on_key = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Выделение передвинуто клавиатурой (стрелки…): `f(id)` — вместо `on_select`
    /// (переход не открывает элемент; Enter — через `on_key`).
    pub fn on_navigate(mut self, f: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_navigate = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Двойной щелчок по строке — «открыть»: `f(id)`; первый щелчок пары уже вызвал `on_select`.
    pub fn on_activate(mut self, f: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_activate = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Перетаскивание строк: зажать строку, сдвинуть больше чем на 6 px — начинается перенос, строка
    /// под курсором подсвечивается; отпускание над другой строкой вызывает `f(откуда, куда)`.
    /// Без обработчика перетаскивания нет.
    pub fn on_drop(mut self, f: impl FnMut(&str, &str) + Send + 'static) -> Self {
        self.on_drop = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Правый щелчок по строке: строка выделяется, вызывается `f(id)` (не `on_select`).
    pub fn on_context(mut self, f: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_context = Some(Arc::new(Mutex::new(f)));
        self
    }

    pub fn on_toggle(mut self, f: impl FnMut(&str, bool) + Send + 'static) -> Self {
        self.on_toggle = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Выделение изменилось (щелчок, Ctrl/Shift+щелчок): весь список id.
    /// В `SelectionMode::Multiple` — как в файловом менеджере: щелчок —
    /// одна строка, Ctrl+щелчок — добавить/убрать, Shift+щелчок — диапазон.
    pub fn on_selection_change(mut self, f: impl FnMut(&[String]) + Send + 'static) -> Self {
        self.on_selection = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Переименование на месте: строка `id` становится полем ввода (выделено имя без расширения, как в
    /// файловом менеджере). Enter или щелчок мимо — `on_rename(id, Some(текст))`, Esc — `on_rename(id, None)`;
    /// после итога приложение сбрасывает `renaming(None)`. Повторный тот же id поле не пересоздаёт.
    pub fn renaming(mut self, id: Option<String>) -> Self {
        self.renaming = id;
        self
    }

    /// Итог переименования на месте (см. [`TreeView::renaming`]).
    pub fn on_rename(mut self, f: impl FnMut(&str, Option<&str>) + Send + 'static) -> Self {
        self.on_rename = Some(Arc::new(Mutex::new(f)));
        self
    }
}

impl TreeView {
    /// Собрать элемент. Отдельно от [`Widget::create_element`], чтобы тесты
    /// могли работать с конкретным типом, а не с `Box<dyn Element>`.
    fn element(&self) -> TreeViewElement {
        let mut flat = Vec::new();
        flatten_nodes(&self.nodes, 0, &mut flat);
        let mut el = TreeViewElement {
            id: ElementId::new(),
            nodes: self.nodes.clone(),
            flat_nodes: flat,
            indent: self.indent,
            item_height: self.item_height,
            show_lines: self.show_lines,
            selection_mode: self.selection_mode,
            selected: self.selected.clone(),
            on_select: self.on_select.clone(),
            on_toggle: self.on_toggle.clone(),
            on_context: self.on_context.clone(),
            on_activate: self.on_activate.clone(),
            on_key: self.on_key.clone(),
            on_navigate: self.on_navigate.clone(),
            on_selection: self.on_selection.clone(),
            on_rename: self.on_rename.clone(),
            on_drop: self.on_drop.clone(),
            drag: None,
            rename_req: None,
            edit: None,
            anchor: None,
            cursor: None,
            focused: false,
            fixed_width: self.width,
            fixed_height: self.height,
            scroll_offset: 0.0,
            scrollbar_fader: crate::widgets::scroll::ScrollbarFader::default(),
            scrollbar_interaction: crate::widgets::scroll::ScrollbarInteraction::default(),
            rows: Vec::new(),
            rows_width: -1.0,
            text_measure: None,
            image_store: None,
            tip: None,
            hovered_index: None,
            bounds: Rect::zero(),
            classes: self.classes.clone(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
        };
        if let Some(id) = &self.renaming {
            el.rename_req = Some(id.clone());
            el.start_edit(id);
        }
        el
    }
}

impl Widget for TreeView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(self.element())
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
    fn mount(&self, _tree: &mut ElementTree, _parent_id: ElementId) {}
    fn widget_classes(&self) -> &[String] {
        &self.classes
    }
}

const ARROW_ZONE_WIDTH: f32 = 20.0;

/// Размер подписи узла и шаг переноса. `* 1.3` — тот же множитель, что
/// `FontAtlas::shape_text` использует для межстрочного интервала.
const LABEL_FONT_SIZE: f32 = 14.0;
const TRAILING_FONT_SIZE: f32 = 11.0;
const LABEL_LINE_HEIGHT: f32 = LABEL_FONT_SIZE * 1.3;

/// Плашка выделения/hover. `PAD` — воздух между рамкой и содержимым: он
/// одинаков слева и справа, поэтому левый край плашки считается от первого
/// нарисованного элемента строки, а не от края виджета — иначе отступ
/// вложенности и пустая зона стрелки уезжали бы внутрь рамки.
/// `EDGE` — зазор от правого края виджета, чтобы рамка не липла к скроллбару.
const ROW_PILL_RADIUS: f32 = 9.0;
const ROW_PILL_PAD: f32 = 6.0;
const ROW_PILL_EDGE: f32 = 4.0;
const ROW_PILL_INSET_Y: f32 = 1.0;

const ICON_GLYPH_SIZE: f32 = 16.0;
const BADGE_DIAMETER_RATIO: f32 = 0.55;
const BADGE_CORNER_INSET_RATIO: f32 = 0.0;
const BADGE_HALO_RATIO: f32 = 0.08;
const BADGE_GLYPH: &str = "\u{EF4A}";

/// Вертикальная геометрия одной видимой строки. Строки больше не лежат на
/// равномерной сетке: подпись, не влезшая в ширину панели, переносится, и
/// строка становится выше на столько, сколько заняли переносы.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowGeometry {
    /// Верх строки относительно начала контента (без учёта скролла).
    top: f32,
    height: f32,
}

pub struct TreeViewElement {
    id: ElementId,
    nodes: Vec<TreeNode>,
    flat_nodes: Vec<FlatNode>,
    indent: f32,
    item_height: f32,
    show_lines: bool,
    selection_mode: SelectionMode,
    selected: Vec<String>,
    on_select: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_toggle: Option<Arc<Mutex<dyn FnMut(&str, bool) + Send>>>,
    on_context: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_activate: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_key: Option<KeyCb>,
    on_navigate: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    on_selection: Option<Arc<Mutex<dyn FnMut(&[String]) + Send>>>,
    on_rename: Option<RenameCb>,
    on_drop: Option<DropCb>,
    /// Перетаскивание: (id зажатой строки, точка нажатия, идёт ли перенос, строка-цель под курсором).
    drag: Option<(String, Point, bool, Option<usize>)>,
    /// Последний запрошенный приложением id переименования (чтобы не пересоздавать поле).
    rename_req: Option<String>,
    /// Идёт переименование строки на месте.
    edit: Option<InlineEdit>,
    /// Начало диапазона Shift+щелчка (id строки).
    anchor: Option<String>,
    /// Текущая строка (последний щелчок или переход клавишами).
    cursor: Option<String>,
    /// Последний щелчок был по дереву — клавиши его.
    focused: bool,
    fixed_width: Option<Dimension>,
    fixed_height: Option<Dimension>,
    scroll_offset: f32,
    hovered_index: Option<usize>,
    bounds: Rect,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss: MssFields,
    scrollbar_fader: crate::widgets::scroll::ScrollbarFader,
    scrollbar_interaction: crate::widgets::scroll::ScrollbarInteraction,
    /// Кэш высот строк, пересчитывается в `layout` при смене ширины или
    /// состава дерева.
    rows: Vec<RowGeometry>,
    rows_width: f32,
    text_measure: Option<Arc<dyn crate::widget::context::TextMeasure>>,
    image_store: Option<Arc<Mutex<ImageStore>>>,
    tip: Option<(usize, Point, f32)>,
}

impl TreeViewElement {
    fn tip_shown(&self) -> bool {
        self.tip.is_some_and(|(_, _, w)| w >= TIP_DELAY_SECS)
    }

    /// Строки подсказки с переносом по словам в `max_w`.
    fn wrap_tip(&self, text: &str, fs: f32, max_w: f32) -> Vec<String> {
        let width = |s: &str| match self.text_measure.as_ref() {
            Some(tm) => tm.measure_text_width(s, fs, s.chars().count()),
            None => s.chars().count() as f32 * fs * 0.55,
        };
        let mut out = Vec::new();
        for para in text.lines() {
            let mut line = String::new();
            for word in para.split(' ') {
                let cand = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && width(&cand) > max_w {
                    out.push(std::mem::take(&mut line));
                    line = word.to_string();
                } else {
                    line = cand;
                }
            }
            out.push(line);
            if out.len() > 40 {
                out.truncate(40);
                out.push("…".into());
                break;
            }
        }
        out
    }

    fn draw_tip(&self, list: &mut DisplayList) {
        let Some((i, pos, wait)) = self.tip else {
            return;
        };
        if wait < TIP_DELAY_SECS {
            return;
        }
        let Some(text) = self.flat_nodes.get(i).and_then(|n| n.tooltip.as_deref()) else {
            return;
        };
        let fs = 12.0;
        let line_h = fs * 1.45;
        let pad = 8.0;
        let max_w = TIP_MAX_W.min(self.bounds.size.width.max(200.0) * 1.6);
        let lines = self.wrap_tip(text, fs, max_w - pad * 2.0);
        let measure = |s: &str| match self.text_measure.as_ref() {
            Some(tm) => tm.measure_text_width(s, fs, s.chars().count()),
            None => s.chars().count() as f32 * fs * 0.55,
        };
        let w = lines.iter().map(|l| measure(l)).fold(0.0_f32, f32::max) + pad * 2.0;
        let h = lines.len() as f32 * line_h + pad * 2.0;
        // под курсором, не дальше правого края окна виджета (+ вылет вправо допустим)
        let x = pos
            .x
            .min(self.bounds.x() + self.bounds.size.width + 200.0 - w)
            .max(self.bounds.x());
        let mut y = pos.y + 18.0;
        if y + h > self.bounds.y() + self.bounds.size.height + 120.0 {
            y = (pos.y - h - 8.0).max(self.bounds.y());
        }
        let rect = Rect::new(Point::new(x, y), Size::new(w, h));
        let bg = crate::theme_fallback::fallback_fg_strong();
        let fg = crate::theme_fallback::fallback_surface();
        list.begin_overlay();
        list.push_rect(rect, bg.with_alpha(0.95), [6.0; 4]);
        for (k, l) in lines.iter().enumerate() {
            let r = Rect::new(
                Point::new(rect.x() + pad, rect.y() + pad + k as f32 * line_h),
                Size::new(w - pad * 2.0, line_h),
            );
            list.push_text_singleline(l, r, fg, fs, TextAlign::DEFAULT, 400);
        }
        list.end_overlay();
    }

    /// Левый край подписи узла относительно левого края виджета: отступ,
    /// вложенность, зона стрелки и, если есть, иконка типа.
    fn label_offset(&self, node: &FlatNode) -> f32 {
        let mut x = 8.0 + node.depth as f32 * self.indent + ARROW_ZONE_WIDTH;
        if node.icon.is_some() {
            x += 24.0;
        }
        x
    }

    /// Левый край содержимого строки — то, вокруг чего рисуется плашка
    /// выделения: стрелка раскрытия, а у листьев — иконка типа.
    fn content_offset(&self, node: &FlatNode) -> f32 {
        let x = 8.0 + node.depth as f32 * self.indent;
        if node.has_children {
            x
        } else {
            x + ARROW_ZONE_WIDTH
        }
    }

    /// Правый край текста: внутренняя граница плашки.
    fn label_right(&self, total_width: f32) -> f32 {
        total_width - ROW_PILL_EDGE - ROW_PILL_PAD
    }

    /// Плашка выделения/hover для строки. Обнимает содержимое с одинаковым
    /// воздухом со всех сторон: слева начинается от первого нарисованного
    /// элемента, справа заканчивается за концом подписи. У переносящейся
    /// подписи упирается в край панели.
    fn pill_rect(&self, node: &FlatNode, row_rect: Rect) -> Rect {
        let total_width = row_rect.size.width;
        let left = row_rect.x() + self.content_offset(node) - ROW_PILL_PAD;
        let text_end =
            row_rect.x() + self.label_offset(node) + self.label_painted_width(node, total_width);
        let right = (text_end + ROW_PILL_PAD).min(row_rect.x() + total_width - ROW_PILL_EDGE);
        Rect::new(
            Point::new(left, row_rect.y() + ROW_PILL_INSET_Y),
            Size::new(
                (right - left).max(0.0),
                (row_rect.size.height - ROW_PILL_INSET_Y * 2.0).max(0.0),
            ),
        )
    }

    /// Ширина, остающаяся подписи в строке заданной общей ширины.
    fn label_width(&self, node: &FlatNode, total_width: f32) -> f32 {
        (self.label_right(total_width) - self.label_offset(node)).max(0.0)
    }

    /// Сколько подпись занимает на самом деле: своя ширина, но не больше
    /// доступной. Длинная подпись переносится и забирает всё место, короткая
    /// оставляет хвост пустым — по ней и обрезается плашка выделения.
    fn label_painted_width(&self, node: &FlatNode, total_width: f32) -> f32 {
        let available = self.label_width(node, total_width);
        let Some(tm) = self.text_measure.as_deref() else {
            return available;
        };
        let natural = tm.measure_text_width_styled(
            &node.label,
            LABEL_FONT_SIZE,
            node.label.chars().count(),
            false,
            None,
        );
        natural.min(available)
    }

    /// Высота строки: базовая плюс место под перенос подписи.
    fn measure_row(&self, node: &FlatNode, total_width: f32) -> f32 {
        let Some(tm) = self.text_measure.as_deref() else {
            return self.item_height;
        };
        // Запас в пиксель: рендерер переносит текст в физических пикселях с
        // округлённым кеглем, и без запаса расчёт изредка выходит
        // оптимистичнее реальной разбивки — строка бы всё равно наехала.
        let width = self.label_width(node, total_width) - 1.0;
        if width <= 0.0 {
            return self.item_height;
        }
        let lines = crate::widget::count_visual_lines_via_measure(
            &node.label,
            width,
            LABEL_FONT_SIZE,
            false,
            None,
            tm,
        );
        self.item_height + lines.saturating_sub(1) as f32 * LABEL_LINE_HEIGHT
    }

    /// Пересчитать кэш высот под текущую ширину виджета.
    fn recompute_rows(&mut self) {
        let width = self.bounds.size.width;
        let heights: Vec<f32> = self
            .flat_nodes
            .iter()
            .map(|n| self.measure_row(n, width))
            .collect();
        self.rows.clear();
        self.rows.reserve(heights.len());
        let mut top = 0.0;
        for height in heights {
            self.rows.push(RowGeometry { top, height });
            top += height;
        }
        self.rows_width = width;
    }

    /// Геометрия строки. Пока кэш не построен (layout ещё не звали) —
    /// равномерная сетка, как было до переноса подписей.
    fn row_geometry(&self, i: usize) -> RowGeometry {
        self.rows.get(i).copied().unwrap_or(RowGeometry {
            top: i as f32 * self.item_height,
            height: self.item_height,
        })
    }

    /// Индекс первой строки, чей низ ниже `offset`.
    fn row_index_at(&self, offset: f32) -> usize {
        if self.rows.len() == self.flat_nodes.len() {
            self.rows.partition_point(|r| r.top + r.height <= offset)
        } else {
            (offset / self.item_height).max(0.0) as usize
        }
    }

    fn content_height(&self) -> f32 {
        match self.rows.last() {
            Some(r) if self.rows.len() == self.flat_nodes.len() => r.top + r.height,
            _ => self.flat_nodes.len() as f32 * self.item_height,
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height() - self.bounds.size.height).max(0.0)
    }

    fn reflatten(&mut self) {
        self.flat_nodes.clear();
        flatten_nodes(&self.nodes, 0, &mut self.flat_nodes);
        self.recompute_rows();
    }

    /// Навигация клавишами: стрелки, Home/End, PageUp/PageDown; ←/→ — свернуть/развернуть
    /// (или к родителю/первому потомку). `true` — обработано.
    fn key_nav(&mut self, key: Key, m: Modifiers) -> bool {
        if m.ctrl || m.alt || m.meta || self.flat_nodes.is_empty() {
            return false;
        }
        let n = self.flat_nodes.len();
        let cur = self
            .cursor
            .as_ref()
            .filter(|c| self.selected.contains(c))
            .or(self.selected.first())
            .and_then(|id| self.flat_nodes.iter().position(|f| &f.id == id));
        let page = ((self.bounds.size.height / self.item_height.max(1.0)) as usize).max(1);
        let target = match key {
            Key::Down => Some(cur.map_or(0, |c| (c + 1).min(n - 1))),
            Key::Up => Some(cur.map_or(0, |c| c.saturating_sub(1))),
            Key::Home => Some(0),
            Key::End => Some(n - 1),
            Key::PageDown => Some(cur.map_or(0, |c| (c + page).min(n - 1))),
            Key::PageUp => Some(cur.map_or(0, |c| c.saturating_sub(page))),
            Key::Left | Key::Right => {
                let Some(c) = cur else { return false };
                let node = &self.flat_nodes[c];
                let (id, has, exp, depth) = (
                    node.id.clone(),
                    node.has_children,
                    node.expanded,
                    node.depth,
                );
                if key == Key::Right && has && !exp || key == Key::Left && has && exp {
                    toggle_node(&mut self.nodes, &id);
                    self.reflatten();
                    if let Some(cb) = &self.on_toggle {
                        if let Ok(mut f) = cb.lock() {
                            f(&id, key == Key::Right);
                        }
                    }
                    return true;
                }
                if key == Key::Right {
                    (has && exp && c + 1 < n).then_some(c + 1)
                } else {
                    // к родителю: ближайшая строка выше с меньшей глубиной
                    (0..c).rev().find(|&i| self.flat_nodes[i].depth < depth)
                }
            }
            _ => return false,
        };
        let Some(t) = target else { return true };
        let id = self.flat_nodes[t].id.clone();
        // Shift+стрелки — диапазон от начала выделения
        let anchor_idx = self
            .anchor
            .as_ref()
            .and_then(|a| self.flat_nodes.iter().position(|f| &f.id == a));
        if self.selection_mode == SelectionMode::Multiple && m.shift && anchor_idx.is_some() {
            let a = anchor_idx.unwrap();
            self.selected = self.flat_nodes[a.min(t)..=a.max(t)]
                .iter()
                .map(|f| f.id.clone())
                .collect();
        } else if self.selection_mode != SelectionMode::None {
            self.selected = vec![id.clone()];
            self.anchor = Some(id.clone());
        }
        self.cursor = Some(id.clone());
        self.notify_selection();
        // строку — в видимую область
        let g = self.row_geometry(t);
        let h = self.bounds.size.height;
        if g.top < self.scroll_offset {
            self.scroll_offset = g.top;
        } else if g.top + g.height > self.scroll_offset + h {
            self.scroll_offset = (g.top + g.height - h).clamp(0.0, self.max_scroll());
        }
        if let Some(cb) = &self.on_navigate {
            if let Ok(mut f) = cb.lock() {
                f(&id);
            }
        }
        true
    }

    fn row_at_y(&self, y: f32) -> Option<usize> {
        if y < self.bounds.y() || y > self.bounds.y() + self.bounds.size.height {
            return None;
        }
        let local_y = y - self.bounds.y() + self.scroll_offset;
        if local_y < 0.0 {
            return None;
        }
        let idx = self.row_index_at(local_y);
        if idx < self.flat_nodes.len() {
            Some(idx)
        } else {
            None
        }
    }

    fn is_in_arrow_zone(&self, x: f32, flat_idx: usize) -> bool {
        let node = &self.flat_nodes[flat_idx];
        if !node.has_children {
            return false;
        }
        let arrow_x = self.bounds.x() + 8.0 + node.depth as f32 * self.indent;
        x >= arrow_x && x < arrow_x + ARROW_ZONE_WIDTH
    }
}

impl TreeViewElement {
    /// Начать переименование строки: поле с её подписью, выделено имя до последней точки (у «.bashrc»
    /// и имени без точки — всё); строка прокручивается в видимую область.
    fn start_edit(&mut self, id: &str) {
        let Some(i) = self.flat_nodes.iter().position(|n| n.id == id) else {
            self.edit = None;
            return;
        };
        let text: Vec<char> = self.flat_nodes[i].label.chars().collect();
        let stem = text
            .iter()
            .rposition(|c| *c == '.')
            .filter(|p| *p > 0)
            .unwrap_or(text.len());
        self.edit = Some(InlineEdit {
            id: id.to_string(),
            text,
            cursor: stem,
            anchor: 0,
        });
        self.focused = true;
        if self.rows.len() == self.flat_nodes.len() {
            let g = self.row_geometry(i);
            if g.top < self.scroll_offset {
                self.scroll_offset = g.top;
            } else if g.top + g.height > self.scroll_offset + self.bounds.size.height {
                self.scroll_offset =
                    (g.top + g.height - self.bounds.size.height).clamp(0.0, self.max_scroll());
            }
        }
    }

    /// Закончить переименование: `commit` — сообщить новый текст, иначе — отмену.
    fn finish_edit(&mut self, commit: bool) {
        let Some(e) = self.edit.take() else { return };
        let text = e.string();
        if let Some(cb) = self.on_rename.clone() {
            if let Ok(mut f) = cb.lock() {
                f(&e.id, if commit { Some(text.as_str()) } else { None });
            }
        }
    }

    /// Поле переименования: место подписи строки (без правой подписи-статуса).
    fn edit_rect(&self) -> Option<Rect> {
        let e = self.edit.as_ref()?;
        let i = self.flat_nodes.iter().position(|n| n.id == e.id)?;
        let node = &self.flat_nodes[i];
        let g = self.row_geometry(i);
        let y = self.bounds.y() + g.top - self.scroll_offset;
        let x = self.bounds.x() + self.label_offset(node) - 4.0;
        let right = self.bounds.x() + self.label_right(self.bounds.size.width);
        Some(Rect::new(
            Point::new(x, y + 2.0),
            Size::new((right - x).max(40.0), (g.height - 4.0).max(10.0)),
        ))
    }

    /// Ширина первых `n` символов текста поля.
    fn edit_text_width(&self, text: &[char], n: usize) -> f32 {
        let s: String = text[..n.min(text.len())].iter().collect();
        match self.text_measure.as_deref() {
            Some(tm) => tm.measure_text_width_styled(&s, LABEL_FONT_SIZE, n, false, None),
            None => n as f32 * LABEL_FONT_SIZE * 0.55,
        }
    }

    /// Сдвиг текста в поле влево, чтобы курсор был виден (длинное имя).
    fn edit_shift(&self, e: &InlineEdit, field_w: f32) -> f32 {
        let cx = self.edit_text_width(&e.text, e.cursor);
        (cx - (field_w - 12.0)).max(0.0)
    }

    /// Символ поля под точкой x (щелчок в поле ставит курсор).
    fn edit_index_at(&self, x: f32) -> usize {
        let (Some(e), Some(r)) = (self.edit.as_ref(), self.edit_rect()) else {
            return 0;
        };
        let local = x - r.x() - 4.0 + self.edit_shift(e, r.size.width);
        let mut prev = 0.0;
        for k in 1..=e.text.len() {
            let w = self.edit_text_width(&e.text, k);
            if local < (prev + w) / 2.0 {
                return k - 1;
            }
            prev = w;
        }
        e.text.len()
    }

    /// Клавиши и ввод поля переименования; `None` — событие не для поля.
    fn edit_event(&mut self, event: &Event, ctx: &mut EventContext) -> Option<EventResult> {
        self.edit.as_ref()?;
        let m = ctx.modifiers;
        match event {
            Event::KeyDown(key) => {
                let e = self.edit.as_mut()?;
                let n = e.text.len();
                let ctrl = m.ctrl || m.meta;
                match key {
                    Key::Enter => {
                        self.finish_edit(true);
                    }
                    Key::Escape => {
                        self.finish_edit(false);
                    }
                    Key::Left | Key::Right | Key::Home | Key::End => {
                        let (a, b) = e.sel();
                        let to = match key {
                            Key::Left if !m.shift && a != b => a,
                            Key::Right if !m.shift && a != b => b,
                            Key::Left => e.cursor.saturating_sub(1),
                            Key::Right => (e.cursor + 1).min(n),
                            Key::Home => 0,
                            _ => n,
                        };
                        e.cursor = to;
                        if !m.shift {
                            e.anchor = to;
                        }
                    }
                    Key::Backspace => {
                        if !e.delete_sel() && e.cursor > 0 {
                            e.cursor -= 1;
                            e.text.remove(e.cursor);
                            e.anchor = e.cursor;
                        }
                    }
                    Key::Delete => {
                        if !e.delete_sel() && e.cursor < n {
                            e.text.remove(e.cursor);
                        }
                    }
                    Key::A if ctrl => {
                        e.anchor = 0;
                        e.cursor = n;
                    }
                    Key::C | Key::X if ctrl => {
                        let (a, b) = e.sel();
                        if a != b {
                            crate::clipboard::copy(&e.text[a..b].iter().collect::<String>());
                            if *key == Key::X {
                                e.delete_sel();
                            }
                        }
                    }
                    Key::V if ctrl => {
                        if let Some(s) = crate::clipboard::paste() {
                            e.insert(s.lines().next().unwrap_or(""));
                        }
                    }
                    _ => {}
                }
                ctx.request_paint();
                Some(EventResult::Handled)
            }
            Event::CharInput(ch) => {
                if ch.is_control() || m.ctrl || m.meta {
                    return Some(EventResult::Handled);
                }
                let mut b = [0u8; 4];
                self.edit.as_mut()?.insert(ch.encode_utf8(&mut b));
                ctx.request_paint();
                Some(EventResult::Handled)
            }
            Event::MouseDown { button, position } | Event::DoubleClick { button, position } => {
                let r = self.edit_rect()?;
                if r.contains(*position) && *button == MouseButton::Left {
                    let k = self.edit_index_at(position.x);
                    let e = self.edit.as_mut()?;
                    if matches!(event, Event::DoubleClick { .. }) {
                        e.anchor = 0;
                        e.cursor = e.text.len();
                    } else {
                        e.cursor = k;
                        if !m.shift {
                            e.anchor = k;
                        }
                    }
                    ctx.request_paint();
                    return Some(EventResult::Captured);
                }
                // щелчок мимо поля — принять имя (как в файловом менеджере); событие идёт дальше
                self.finish_edit(true);
                ctx.request_paint();
                None
            }
            Event::MouseMove(position)
                if self.edit_rect().is_some_and(|r| r.contains(*position)) =>
            {
                ctx.set_cursor(CursorIcon::Text);
                Some(EventResult::Handled)
            }
            _ => None,
        }
    }

    fn notify_selection(&self) {
        if let Some(cb) = &self.on_selection {
            if let Ok(mut f) = cb.lock() {
                f(&self.selected);
            }
        }
    }
}

impl Element for TreeViewElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(tv) = widget.as_any().downcast_ref::<TreeView>() {
            self.nodes = tv.nodes.clone();
            self.indent = tv.indent;
            self.item_height = tv.item_height;
            self.show_lines = tv.show_lines;
            self.selection_mode = tv.selection_mode;
            self.selected = tv.selected.clone();
            self.on_select = tv.on_select.clone();
            self.on_toggle = tv.on_toggle.clone();
            self.on_context = tv.on_context.clone();
            self.on_activate = tv.on_activate.clone();
            self.on_key = tv.on_key.clone();
            self.on_navigate = tv.on_navigate.clone();
            self.on_selection = tv.on_selection.clone();
            self.on_rename = tv.on_rename.clone();
            self.on_drop = tv.on_drop.clone();
            self.fixed_width = tv.width;
            self.fixed_height = tv.height;
            self.reflatten();
            if tv.renaming != self.rename_req {
                self.rename_req = tv.renaming.clone();
                match &tv.renaming {
                    Some(id) => self.start_edit(id),
                    None => self.edit = None,
                }
            }
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let w = self
            .mss
            .width
            .or(self.fixed_width)
            .map(|d| d.resolve(constraints.max_width))
            .unwrap_or(constraints.max_width)
            .min(constraints.max_width);
        let h = self
            .mss
            .height
            .or(self.fixed_height)
            .map(|d| d.resolve(constraints.max_height))
            .unwrap_or(constraints.max_height)
            .min(constraints.max_height);
        let h = if h.is_infinite() { 300.0 } else { h };
        self.bounds = Rect::new(Point::zero(), Size::new(w, h));
        // Ширина определяет, где переносится подпись, а значит и высоты строк.
        if self.rows_width != w || self.rows.len() != self.flat_nodes.len() {
            self.recompute_rows();
        }
        Size::new(w, h)
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        let bg = self.mss.background_color.unwrap_or(Color::TRANSPARENT);
        let border_color = self.mss.border_color.unwrap_or(Color::TRANSPARENT);
        let fg = self
            .mss
            .color
            .unwrap_or_else(crate::theme_fallback::fallback_fg);
        let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));

        if bg != Color::TRANSPARENT || border_color != Color::TRANSPARENT {
            list.push_rect_bordered(self.bounds, bg, [8.0; 4], Border::new(1.0, border_color));
        }
        list.push_clip(self.bounds);

        let viewport_top = self.scroll_offset;
        let viewport_bottom = viewport_top + self.bounds.size.height;
        let first = self.row_index_at(viewport_top);
        let last = (self.row_index_at(viewport_bottom) + 1).min(self.flat_nodes.len());

        for i in first..last {
            let node = &self.flat_nodes[i];
            let geom = self.row_geometry(i);
            let y = self.bounds.y() + geom.top - self.scroll_offset;
            let row_rect = Rect::new(
                Point::new(self.bounds.x(), y),
                Size::new(self.bounds.size.width, geom.height),
            );

            let is_selected = self.selected.contains(&node.id);
            let is_hovered = self.hovered_index == Some(i);
            let pill = self.pill_rect(node, row_rect);
            // цель перетаскивания — рамкой цвета акцента
            let is_drop_target = matches!(self.drag, Some((_, _, true, Some(t))) if t == i);
            if is_drop_target {
                list.push_rect_bordered(pill, primary.with_alpha(0.25), [ROW_PILL_RADIUS; 4], Border::new(2.0, primary));
            } else if is_selected {
                list.push_rect_bordered(
                    pill,
                    primary.with_alpha(0.15),
                    [ROW_PILL_RADIUS; 4],
                    Border::new(1.0, primary.with_alpha(0.5)),
                );
            } else if is_hovered {
                // Фон дерева часто прозрачный, поэтому hover строится от
                // цвета текста: `bg.darken` на прозрачном не давал ничего.
                list.push_rect(pill, fg.with_alpha(0.07), [ROW_PILL_RADIUS; 4]);
            }

            let x_base = self.bounds.x() + 8.0 + node.depth as f32 * self.indent;

            if self.show_lines && node.depth > 0 {
                let line_x = self.bounds.x()
                    + 8.0
                    + (node.depth as f32 - 1.0) * self.indent
                    + ARROW_ZONE_WIDTH / 2.0;
                let vl = Rect::new(Point::new(line_x, y), Size::new(1.0, geom.height));
                list.push_rect(vl, border_color, [0.0; 4]);
                let hl = Rect::new(
                    Point::new(line_x, y + geom.height / 2.0),
                    Size::new(self.indent / 2.0, 1.0),
                );
                list.push_rect(hl, border_color, [0.0; 4]);
            }

            let row_state = if is_selected {
                IconState::Selected
            } else if is_hovered {
                IconState::Hover
            } else {
                IconState::Normal
            };

            if node.has_children {
                let arrow = if node.expanded {
                    "\u{E5CF}"
                } else {
                    "\u{E5CC}"
                };
                let arrow_rect = Rect::new(
                    Point::new(x_base, y + (geom.height - ICON_GLYPH_SIZE) / 2.0),
                    Size::new(18.0, ICON_GLYPH_SIZE),
                );
                list.push_text(
                    arrow,
                    arrow_rect,
                    self.mss.icon_color(IconState::Normal, fg),
                    ICON_GLYPH_SIZE,
                );
            }

            let row_alpha = node.opacity.filter(|&a| a < 1.0);
            if let Some(a) = row_alpha {
                list.push_opacity(a);
            }

            let mut text_x = x_base + ARROW_ZONE_WIDTH;

            let mut drew_img = false;
            if let (Some((key, bytes)), Some(store)) = (&node.icon_image, &self.image_store) {
                let src = ImageSource::Bytes {
                    key: key.clone(),
                    data: bytes.clone(),
                };
                let (handle, state) = store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .request(&src);
                if state == ImageLoadState::Ready {
                    let sz = 18.0f32;
                    let icon_top = y + (geom.height - sz) / 2.0;
                    let icon_rect = Rect::new(Point::new(text_x, icon_top), Size::new(sz, sz));
                    list.push_image(
                        icon_rect,
                        TextureId(handle.0),
                        Rect::new(Point::zero(), Size::new(1.0, 1.0)),
                        Color::WHITE,
                    );
                    text_x += 24.0;
                    drew_img = true;
                }
            }

            if !drew_img {
            if let Some(ref icon) = node.icon {
                let icon_top = y + (geom.height - ICON_GLYPH_SIZE) / 2.0;
                let icon_rect = Rect::new(
                    Point::new(text_x, icon_top),
                    Size::new(20.0, ICON_GLYPH_SIZE),
                );
                let icon_col = node
                    .decoration
                    .as_ref()
                    .and_then(|d| d.icon_color.or(d.label_color))
                    .unwrap_or_else(|| self.mss.icon_color(row_state, fg));
                list.push_text(icon, icon_rect, icon_col, ICON_GLYPH_SIZE);

                if let Some(badge_color) = node.decoration.as_ref().and_then(|d| d.badge_color) {
                    let glyph = ICON_GLYPH_SIZE;
                    let badge_d = glyph * BADGE_DIAMETER_RATIO;
                    let inset = glyph * BADGE_CORNER_INSET_RATIO;
                    let badge_x = text_x + glyph - badge_d - inset;
                    let badge_y = icon_top + glyph - badge_d - inset;
                    let badge_rect =
                        Rect::new(Point::new(badge_x, badge_y), Size::new(badge_d, badge_d));
                    if bg != Color::TRANSPARENT {
                        let halo_extra = glyph * BADGE_HALO_RATIO;
                        let halo_d = badge_d + halo_extra * 2.0;
                        let halo_rect = Rect::new(
                            Point::new(badge_x - halo_extra, badge_y - halo_extra),
                            Size::new(halo_d, halo_d),
                        );
                        list.push_text(BADGE_GLYPH, halo_rect, bg, halo_d);
                    }
                    list.push_text(BADGE_GLYPH, badge_rect, badge_color, badge_d);
                }

                text_x += 24.0;
            }
            }

            // Rect подписи занимает строку целиком: рендерер центрирует
            // текст по переданному прямоугольнику, и только при полной
            // высоте центр текста совпадает с центром плашки — иначе воздух
            // сверху и снизу получается разным. Заодно сюда помещаются все
            // строки переноса.
            // подпись справа (статус, счётчик) — место под неё отнимается у имени
            let right_edge = self.bounds.x() + self.label_right(self.bounds.size.width);
            let mut label_right = right_edge;
            if let Some(t) = node
                .decoration
                .as_ref()
                .and_then(|d| d.trailing.as_deref())
                .filter(|t| !t.is_empty())
            {
                // не больше 45% строки: длинная подпись обрезается многоточием, имя не переносится по слогам
                let char_w = TRAILING_FONT_SIZE * 0.62;
                let max_w = ((right_edge - text_x) * 0.45).max(char_w * 3.0 + 6.0);
                let full = t.chars().count() as f32 * char_w + 6.0;
                let shown: std::borrow::Cow<str> = if full <= max_w {
                    t.into()
                } else {
                    let keep = (((max_w - 6.0) / char_w) as usize).saturating_sub(1).max(1);
                    format!("{}…", t.chars().take(keep).collect::<String>()).into()
                };
                let t: &str = &shown;
                let w = full.min(max_w);
                let rect = Rect::new(Point::new(right_edge - w, y), Size::new(w, geom.height));
                let col = node
                    .decoration
                    .as_ref()
                    .and_then(|d| d.trailing_color)
                    .unwrap_or_else(|| fg.with_alpha(0.55));
                list.push_text_aligned(
                    t,
                    rect,
                    col,
                    TRAILING_FONT_SIZE,
                    TextAlign::RIGHT | TextAlign::VCENTER,
                    TextDecoration::None,
                    600,
                );
                label_right = right_edge - w - 6.0;
            }
            let label_rect = Rect::new(
                Point::new(text_x, y),
                Size::new((label_right - text_x).max(0.0), geom.height),
            );
            let text_color = if is_selected {
                primary
            } else {
                node.decoration
                    .as_ref()
                    .and_then(|d| d.label_color)
                    .unwrap_or(fg)
            };
            if self.edit.as_ref().is_some_and(|e| e.id == node.id) {
                if row_alpha.is_some() {
                    list.pop_opacity();
                }
                continue;
            }
            let strikethrough = node
                .decoration
                .as_ref()
                .map(|d| d.strikethrough)
                .unwrap_or(false);
            if strikethrough {
                list.push_text_aligned(
                    &node.label,
                    label_rect,
                    text_color,
                    LABEL_FONT_SIZE,
                    TextAlign::DEFAULT,
                    TextDecoration::LineThrough,
                    400,
                );
            } else {
                list.push_text(&node.label, label_rect, text_color, LABEL_FONT_SIZE);
            }
            if row_alpha.is_some() {
                list.pop_opacity();
            }
        }

        // поле переименования: фон, рамка акцентом, выделение, текст, курсор
        if let (Some(e), Some(r)) = (self.edit.as_ref(), self.edit_rect()) {
            let field_bg = if bg != Color::TRANSPARENT {
                bg
            } else {
                crate::theme_fallback::fallback_bg()
            };
            list.push_rect_bordered(r, field_bg, [4.0; 4], Border::new(1.0, primary));
            list.push_clip(r);
            let shift = self.edit_shift(e, r.size.width);
            let tx = r.x() + 4.0 - shift;
            let (a, b) = e.sel();
            if a != b {
                let xa = tx + self.edit_text_width(&e.text, a);
                let xb = tx + self.edit_text_width(&e.text, b);
                list.push_rect(
                    Rect::new(
                        Point::new(xa, r.y() + 3.0),
                        Size::new(xb - xa, r.size.height - 6.0),
                    ),
                    primary.with_alpha(0.35),
                    [2.0; 4],
                );
            }
            let text: String = e.string();
            let tw = self.edit_text_width(&e.text, e.text.len()) + 8.0;
            list.push_text(
                &text,
                Rect::new(
                    Point::new(tx, r.y()),
                    Size::new(tw.max(r.size.width), r.size.height),
                ),
                fg,
                LABEL_FONT_SIZE,
            );
            let cx = tx + self.edit_text_width(&e.text, e.cursor);
            list.push_rect(
                Rect::new(
                    Point::new(cx, r.y() + 4.0),
                    Size::new(1.5, r.size.height - 8.0),
                ),
                fg,
                [0.0; 4],
            );
            list.pop_clip();
        }

        let style = self.mss.scrollbar_style(fg);
        let opacity = crate::widgets::scroll::effective_opacity(&self.scrollbar_fader, &style);
        if opacity > 0.0 {
            crate::widgets::scroll::render_vertical(
                list,
                self.bounds,
                self.content_height(),
                self.scroll_offset,
                &style,
                &self.scrollbar_fader,
                opacity,
            );
        }

        list.pop_clip();

        if border_color != Color::TRANSPARENT {
            list.push_rect_bordered(
                self.bounds,
                Color::TRANSPARENT,
                [8.0; 4],
                Border::new(1.0, border_color),
            );
        }
        self.draw_tip(list);
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        let sb_style = self
            .mss
            .scrollbar_style(self.mss.color.unwrap_or(Color::from_hex("#9CA3AF")));
        let sb_geom = crate::widgets::scroll::ScrollbarGeom {
            viewport: self.bounds,
            content_w: 0.0,
            content_h: self.content_height(),
            scroll_x: 0.0,
            scroll_y: self.scroll_offset,
        };
        // щелчок и прокрутка прячут подсказку
        if matches!(event, Event::MouseDown { .. } | Event::MouseWheel { .. })
            && self.tip.take().is_some_and(|(_, _, w)| w >= TIP_DELAY_SECS)
        {
            ctx.request_paint();
        }
        // идёт переименование на месте — клавиши, ввод и щелчки сначала полю
        if let Some(r) = self.edit_event(event, ctx) {
            return r;
        }
        // фокус клавиатуры: последний щелчок — по дереву
        if let Event::MouseDown { position, .. } = event {
            self.focused = self.bounds.contains(*position);
        }
        if let Event::KeyDown(key) = event {
            if !self.focused {
                return EventResult::Ignored;
            }
            let m = ctx.modifiers;
            // Ctrl+A — выделить все видимые строки
            if self.selection_mode == SelectionMode::Multiple
                && (m.ctrl || m.meta)
                && !m.alt
                && !m.shift
                && *key == Key::A
            {
                self.selected = self.flat_nodes.iter().map(|f| f.id.clone()).collect();
                self.notify_selection();
                ctx.request_paint();
                return EventResult::Handled;
            }
            if self.key_nav(*key, m) {
                ctx.request_paint();
                ctx.request_layout();
                return EventResult::Handled;
            }
            let id = self.selected.first().cloned().unwrap_or_default();
            if let Some(cb) = self.on_key.clone() {
                if cb.lock().map(|mut f| f(&id, *key, m)).unwrap_or(false) {
                    ctx.request_paint();
                    return EventResult::Handled;
                }
            }
            return EventResult::Ignored;
        }

        match event {
            Event::MouseMove(pos) => {
                if let Some((new_y, _)) = self.scrollbar_interaction.update_drag(
                    &mut self.scrollbar_fader,
                    &sb_geom,
                    &sb_style,
                    *pos,
                ) {
                    let max = self.max_scroll();
                    self.scroll_offset = new_y.clamp(0.0, max);
                    ctx.request_paint();
                    return EventResult::Captured;
                }

                // перетаскивание строки: сдвиг больше порога — перенос, цель — строка под курсором
                if let Some((src, start, active, target)) = self.drag.clone() {
                    let moved = (pos.x - start.x).abs() + (pos.y - start.y).abs() > 6.0;
                    if active || moved {
                        let new_target = if self.bounds.contains(*pos) { self.row_at_y(pos.y).filter(|i| self.flat_nodes.get(*i).is_some_and(|n| n.id != src)) } else { None };
                        if !active || new_target != target {
                            self.drag = Some((src, start, true, new_target));
                            self.tip = None;
                            ctx.request_paint();
                        }
                        return EventResult::Captured;
                    }
                }

                if !self.bounds.contains(*pos) {
                    let mut changed = self.tip_shown();
                    self.tip = None;
                    if self.hovered_index.is_some() {
                        self.hovered_index = None;
                        changed = true;
                    }
                    if self
                        .scrollbar_interaction
                        .clear_hover(&mut self.scrollbar_fader)
                    {
                        changed = true;
                    }
                    if changed {
                        ctx.request_paint();
                    }
                    return EventResult::Ignored;
                }

                let new_hover = self.row_at_y(pos.y);
                if new_hover != self.hovered_index {
                    self.hovered_index = new_hover;
                    ctx.request_paint();
                }
                // подсказка: та же строка — ждём дальше, другая — заново
                let tip_row = new_hover
                    .filter(|i| self.flat_nodes.get(*i).is_some_and(|n| n.tooltip.is_some()));
                match (tip_row, self.tip) {
                    (Some(r), Some((was, _, w))) if was == r => self.tip = Some((r, *pos, w)),
                    (Some(r), _) => {
                        if self.tip_shown() {
                            ctx.request_paint();
                        }
                        self.tip = Some((r, *pos, 0.0));
                    }
                    (None, _) => {
                        if self.tip_shown() {
                            ctx.request_paint();
                        }
                        self.tip = None;
                    }
                }

                if self.scrollbar_interaction.update_hover(
                    &mut self.scrollbar_fader,
                    &sb_geom,
                    &sb_style,
                    *pos,
                    crate::widgets::scroll::SCROLLBAR_HIT_MARGIN,
                ) {
                    ctx.request_paint();
                }

                ctx.set_cursor(CursorIcon::Pointer);
                EventResult::Handled
            }
            Event::DoubleClick { button, position } if *button == MouseButton::Left && self.on_activate.is_some() => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                // двойной щелчок по стрелке — не открытие (стрелка уже переключила узел)
                match self.row_at_y(position.y).filter(|&i| !self.is_in_arrow_zone(position.x, i)) {
                    Some(idx) => {
                        let node_id = self.flat_nodes[idx].id.clone();
                        if let Some(ref cb) = self.on_activate {
                            if let Ok(mut f) = cb.lock() {
                                f(&node_id);
                            }
                        }
                        ctx.request_paint();
                        EventResult::Handled
                    }
                    None => EventResult::Ignored,
                }
            }
            Event::MouseDown { button, position } if *button == MouseButton::Right => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                if let Some(idx) = self.row_at_y(position.y) {
                    let node_id = self.flat_nodes[idx].id.clone();
                    if let Some(ref cb) = self.on_context {
                        // по строке из выделения — выделение то же (меню над всеми)
                        let keep = self.selection_mode == SelectionMode::Multiple
                            && self.selected.contains(&node_id);
                        if self.selection_mode != SelectionMode::None && !keep {
                            self.selected = vec![node_id.clone()];
                            self.anchor = Some(node_id.clone());
                            self.notify_selection();
                        }
                        if let Ok(mut f) = cb.lock() {
                            f(&node_id);
                        }
                        ctx.request_paint();
                        return EventResult::Ignored;
                    }
                    let changed = match self.selection_mode {
                        SelectionMode::None => false,
                        SelectionMode::Single => {
                            if self.selected.first().map(String::as_str) != Some(node_id.as_str()) {
                                self.selected = vec![node_id.clone()];
                                true
                            } else {
                                false
                            }
                        }
                        SelectionMode::Multiple => {
                            if !self.selected.iter().any(|s| s == &node_id) {
                                self.selected.push(node_id.clone());
                                true
                            } else {
                                false
                            }
                        }
                    };
                    if changed {
                        if let Some(ref cb) = self.on_select {
                            if let Ok(mut f) = cb.lock() {
                                f(&node_id);
                            }
                        }
                        ctx.request_paint();
                    }
                }
                EventResult::Ignored
            }
            Event::MouseDown { button, position } if *button == MouseButton::Left => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }

                if self.scrollbar_interaction.try_begin_drag(
                    &mut self.scrollbar_fader,
                    &sb_geom,
                    &sb_style,
                    *position,
                ) {
                    ctx.request_paint();
                    return EventResult::Captured;
                }

                if let Some(idx) = self.row_at_y(position.y) {
                    if self.is_in_arrow_zone(position.x, idx) {
                        let node_id = self.flat_nodes[idx].id.clone();
                        let was_expanded = self.flat_nodes[idx].expanded;
                        toggle_node(&mut self.nodes, &node_id);
                        self.reflatten();
                        if let Some(ref cb) = self.on_toggle {
                            if let Ok(mut f) = cb.lock() {
                                f(&node_id, !was_expanded);
                            }
                        }
                        ctx.request_paint();
                        ctx.request_layout();
                        return EventResult::Handled;
                    }

                    let node_id = self.flat_nodes[idx].id.clone();
                    match self.selection_mode {
                        SelectionMode::None => {}
                        SelectionMode::Single => {
                            self.selected = vec![node_id.clone()];
                        }
                        SelectionMode::Multiple => {
                            let m = ctx.modifiers;
                            let anchor_idx = self
                                .anchor
                                .as_ref()
                                .and_then(|a| self.flat_nodes.iter().position(|f| &f.id == a));
                            if m.shift && anchor_idx.is_some() {
                                let a = anchor_idx.unwrap();
                                let (lo, hi) = (a.min(idx), a.max(idx));
                                let range: Vec<String> = self.flat_nodes[lo..=hi]
                                    .iter()
                                    .map(|f| f.id.clone())
                                    .collect();
                                if m.ctrl || m.meta {
                                    for id in range {
                                        if !self.selected.contains(&id) {
                                            self.selected.push(id);
                                        }
                                    }
                                } else {
                                    self.selected = range;
                                }
                            } else if m.ctrl || m.meta {
                                if let Some(pos) = self.selected.iter().position(|s| s == &node_id)
                                {
                                    self.selected.remove(pos);
                                } else {
                                    self.selected.push(node_id.clone());
                                }
                                self.anchor = Some(node_id.clone());
                            } else {
                                self.selected = vec![node_id.clone()];
                                self.anchor = Some(node_id.clone());
                            }
                        }
                    }
                    if self.selection_mode == SelectionMode::Single {
                        self.anchor = Some(node_id.clone());
                    }
                    self.cursor = Some(node_id.clone());
                    // возможное начало перетаскивания (если у дерева есть обработчик переноса)
                    if self.on_drop.is_some() {
                        self.drag = Some((node_id.clone(), *position, false, None));
                    }
                    self.notify_selection();
                    // Ctrl/Shift+щелчок только меняет выделение — элемент не открывается
                    let m = ctx.modifiers;
                    if self.selection_mode == SelectionMode::Multiple
                        && (m.ctrl || m.meta || m.shift)
                    {
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                    if let Some(ref cb) = self.on_select {
                        if let Ok(mut f) = cb.lock() {
                            f(&node_id);
                        }
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Handled
            }
            Event::MouseUp { button, .. } if *button == MouseButton::Left => {
                if self
                    .scrollbar_interaction
                    .end_drag(&mut self.scrollbar_fader)
                {
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                // конец перетаскивания строки: отпущена над другой строкой — перенос
                if let Some((src, _, active, target)) = self.drag.take() {
                    if active {
                        if let Some(dst) = target.and_then(|i| self.flat_nodes.get(i)).map(|n| n.id.clone()).filter(|d| *d != src) {
                            if let Some(ref cb) = self.on_drop {
                                if let Ok(mut f) = cb.lock() {
                                    f(&src, &dst);
                                }
                            }
                        }
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }
                EventResult::Ignored
            }
            Event::MouseWheel {
                delta, position, ..
            } => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                let scroll_amount = *delta;
                let new_offset = (self.scroll_offset - scroll_amount).clamp(0.0, self.max_scroll());
                if (new_offset - self.scroll_offset).abs() > 0.01 {
                    self.scroll_offset = new_offset;
                    self.scrollbar_fader.flash();
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            _ => EventResult::Ignored,
        }
    }

    fn children(&self) -> &[ElementId] {
        &[]
    }
    fn bounds(&self) -> Rect {
        self.bounds
    }
    fn set_position(&mut self, pos: Point) {
        self.bounds.origin = pos;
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

    /// Измеритель текста нужен, чтобы знать, на сколько строк развернётся
    /// подпись, и заложить под неё высоту строки.
    fn mount(&mut self, tree: &mut ElementTree) {
        self.text_measure = tree.text_measure.clone();
        self.image_store = tree.image_store.clone();
        self.recompute_rows();
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn element_type_name(&self) -> &str {
        "TreeView"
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
        if let Some(w) = style.width() {
            self.fixed_width = Some(w);
        }
        if let Some(h) = style.height() {
            self.fixed_height = Some(h);
        }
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

    fn animate(&mut self, dt: std::time::Duration) -> bool {
        let style = self
            .mss
            .scrollbar_style(self.mss.color.unwrap_or(Color::from_hex("#9CA3AF")));
        let mut repaint = self.scrollbar_fader.tick(dt.as_secs_f32(), &style);
        if let Some((r, p, w)) = self.tip {
            if w < TIP_DELAY_SECS {
                let next = w + dt.as_secs_f32();
                self.tip = Some((r, p, next));
                repaint |= next >= TIP_DELAY_SECS;
            }
        }
        repaint
    }

    fn wants_animate_tick(&self) -> bool {
        self.tip.is_some_and(|(_, _, w)| w < TIP_DELAY_SECS)
    }

    fn needs_repaint(&self) -> bool {
        self.scrollbar_fader.opacity > 0.0
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::Tree,
            state: crate::a11y::NodeState::default(),
            properties: crate::a11y::NodeProperties {
                label: Some(format!("Tree with {} nodes", self.flat_nodes.len())),
                ..Default::default()
            },
        })
    }
}

impl StyledElement for TreeViewElement {
    fn apply_style(&mut self, _style: &ComputedStyle) {
        self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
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
    use crate::widget::Widget;

    #[test]
    fn test_widget_classes_returns_self_classes() {
        let tv = TreeView::new(vec![]).class("foo").class("bar");
        assert_eq!(
            tv.widget_classes(),
            &["foo".to_string(), "bar".to_string()] as &[String]
        );
    }

    #[test]
    fn test_widget_classes_empty_when_unset() {
        let tv = TreeView::new(vec![]);
        assert!(tv.widget_classes().is_empty());
    }

    #[test]
    fn decoration_default_is_none() {
        let leaf = TreeNode::leaf("a", "A");
        assert!(leaf.decoration.is_none());
        let branch = TreeNode::branch("b", "B", vec![]);
        assert!(branch.decoration.is_none());
    }

    #[test]
    fn tree_node_builders_chain_decoration() {
        let yellow = Color::from_hex("#FFB454");
        let red = Color::from_hex("#EE5E48");
        let node = TreeNode::leaf("a", "A")
            .label_color(yellow)
            .badge(red)
            .strikethrough(true);
        let deco = node.decoration.expect("decoration set by builders");
        assert_eq!(deco.label_color, Some(yellow));
        assert_eq!(deco.badge_color, Some(red));
        assert!(deco.strikethrough);
        assert_eq!(deco.icon_color, None);
    }

    #[test]
    fn tree_node_decoration_replaces_via_full_setter() {
        let blue = Color::from_hex("#3B82F6");
        let node = TreeNode::leaf("a", "A")
            .label_color(Color::from_hex("#FF0000"))
            .decoration(TreeNodeDecoration {
                label_color: Some(blue),
                ..Default::default()
            });
        let deco = node.decoration.unwrap();
        assert_eq!(deco.label_color, Some(blue));
    }

    #[test]
    fn flatten_keeps_tooltip() {
        let nodes = vec![
            TreeNode::leaf("a", "A").tooltip("подробно"),
            TreeNode::leaf("b", "B").tooltip("  "),
        ];
        let mut flat = Vec::new();
        flatten_nodes(&nodes, 0, &mut flat);
        assert_eq!(flat[0].tooltip.as_deref(), Some("подробно"));
        // пустая подсказка не ставится
        assert_eq!(flat[1].tooltip, None);
    }

    #[test]
    fn flatten_preserves_decoration() {
        let yellow = Color::from_hex("#FFB454");
        let leaf = TreeNode::leaf("file", "file.rs").label_color(yellow);
        let branch = TreeNode::branch("dir", "src", vec![leaf])
            .badge(yellow)
            .expanded(true);

        let mut flat = Vec::new();
        flatten_nodes(&[branch], 0, &mut flat);
        assert_eq!(flat.len(), 2, "branch + leaf после раскрытия");

        let branch_flat = &flat[0];
        assert_eq!(branch_flat.id, "dir");
        let bd = branch_flat.decoration.as_ref().expect("branch decoration");
        assert_eq!(bd.badge_color, Some(yellow));

        let leaf_flat = &flat[1];
        assert_eq!(leaf_flat.id, "file");
        let ld = leaf_flat.decoration.as_ref().expect("leaf decoration");
        assert_eq!(ld.label_color, Some(yellow));
    }

    // --- переменная высота строк ---
    //
    // Подпись, не влезающая в ширину панели, переносится рендерером. Пока
    // строки лежали на равномерной сетке `i * item_height`, вторая строка
    // подписи наезжала на следующий узел.

    /// 10px на символ при любом кегле — считать ожидания легко в уме.
    struct MonoMeasure;
    impl crate::widget::context::TextMeasure for MonoMeasure {
        fn measure_text_width(&self, text: &str, _font_size: f32, char_count: usize) -> f32 {
            text.chars().take(char_count).count() as f32 * 10.0
        }
        fn hit_test_char(&self, _text: &str, _font_size: f32, x_offset: f32) -> usize {
            (x_offset / 10.0).floor().max(0.0) as usize
        }
    }

    /// Элемент с готовым измерителем и посчитанной раскладкой.
    fn element(labels: &[&str], width: f32) -> TreeViewElement {
        let nodes: Vec<TreeNode> = labels
            .iter()
            .enumerate()
            .map(|(i, l)| TreeNode::leaf(format!("n{i}"), *l))
            .collect();
        let tv = TreeView::new(nodes).item_height(26.0).indent(18.0);
        let mut el = tv.element();
        el.text_measure = Some(Arc::new(MonoMeasure));
        el.layout(Constraints {
            min_width: width,
            max_width: width,
            min_height: 400.0,
            max_height: 400.0,
            containing_block: Size::new(width, 400.0),
        });
        el
    }

    /// Ширина под подпись у корневого узла без иконки:
    /// `width - (8 + 0*indent + ARROW_ZONE_WIDTH) - 8`.
    #[test]
    fn short_label_keeps_the_base_row_height() {
        let el = element(&["src"], 200.0);
        assert_eq!(el.row_geometry(0).height, 26.0);
    }

    #[test]
    fn wrapped_label_makes_its_row_taller() {
        // Под подпись остаётся 200 - 28 - 8 = 164px, минус пиксель запаса —
        // 163px, то есть 16 символов в строке. Подпись из 32 — две строки.
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar"], 200.0);
        let h = el.row_geometry(0).height;
        assert!(h > 26.0, "строка должна была вырасти, а осталась {h}");
        assert_eq!(h, 26.0 + LABEL_LINE_HEIGHT);
    }

    #[test]
    fn row_grows_further_as_the_label_grows() {
        let two = element(&["synthos-0.1.0-100-x86_64.pkg.tar"], 200.0);
        let three = element(&["synthos-0.1.0-100-x86_64.pkg.tar.zst.backup"], 200.0);
        let expected = two.row_geometry(0).height + LABEL_LINE_HEIGHT;
        let actual = three.row_geometry(0).height;
        assert!(
            (actual - expected).abs() < 0.01,
            "каждая лишняя строка подписи добавляет ровно один межстрочный шаг: \
             ждали {expected}, получили {actual}"
        );
    }

    #[test]
    fn following_rows_shift_down_by_the_extra_height() {
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar", "src"], 200.0);
        let first = el.row_geometry(0);
        assert_eq!(
            el.row_geometry(1).top,
            first.height,
            "второй узел стоит под первым"
        );
        assert_eq!(el.row_geometry(1).height, 26.0);
    }

    #[test]
    fn content_height_sums_variable_rows() {
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar", "src"], 200.0);
        assert_eq!(el.content_height(), el.row_geometry(0).height + 26.0);
    }

    /// Клик по второму узлу обязан попасть во второй узел, а не в хвост
    /// разросшегося первого.
    #[test]
    fn hit_test_follows_the_variable_grid() {
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar", "src"], 200.0);
        let tall = el.row_geometry(0).height;
        assert_eq!(el.row_at_y(tall - 2.0), Some(0));
        assert_eq!(el.row_at_y(tall + 2.0), Some(1));
    }

    #[test]
    fn wider_panel_collapses_the_row_back() {
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar"], 600.0);
        assert_eq!(
            el.row_geometry(0).height,
            26.0,
            "в широкой панели переноса нет"
        );
    }

    // --- геометрия плашки выделения ---

    /// Воздух слева от рамки до иконки обязан совпадать с воздухом справа
    /// до края текста, иначе рамка выглядит смещённой. Раньше плашка
    /// начиналась от края виджета и вбирала отступ вложенности со зоной
    /// стрелки — слева получалось заметно больше.
    #[test]
    fn pill_padding_is_symmetric_for_a_leaf() {
        // 7 символов по 10px — подпись короче доступной ширины, значит
        // плашка обрезается по её концу, а не по краю панели.
        let el = element(&["file.rs"], 300.0);
        let node = &el.flat_nodes[0];
        let row = Rect::new(Point::new(0.0, 0.0), Size::new(300.0, 26.0));
        let pill = el.pill_rect(node, row);

        // Слева: от рамки до иконки. Справа: от конца подписи до рамки.
        let text_end = el.label_offset(node) + el.label_painted_width(node, 300.0);
        let left_gap = el.content_offset(node) - pill.x();
        let right_gap = (pill.x() + pill.size.width) - text_end;
        assert_eq!(
            left_gap, right_gap,
            "воздух слева {left_gap} и справа {right_gap}"
        );
        assert_eq!(left_gap, ROW_PILL_PAD);
        assert!(
            pill.x() + pill.size.width < 300.0 - ROW_PILL_EDGE,
            "короткая подпись не должна растягивать плашку до края панели"
        );
    }

    /// Переносящаяся подпись занимает всю доступную ширину — плашка
    /// упирается в край панели и дальше не растёт.
    #[test]
    fn pill_stops_at_the_panel_edge_for_a_wrapped_label() {
        let el = element(&["synthos-0.1.0-100-x86_64.pkg.tar"], 200.0);
        let row = Rect::new(Point::new(0.0, 0.0), Size::new(200.0, 26.0));
        let pill = el.pill_rect(&el.flat_nodes[0], row);
        assert_eq!(pill.x() + pill.size.width, 200.0 - ROW_PILL_EDGE);
    }

    /// Отступ вложенности остаётся снаружи рамки — именно он раньше делал
    /// левое поле шире правого.
    #[test]
    fn pill_excludes_the_indentation_gutter() {
        let tree = TreeNode::branch("d", "src", vec![TreeNode::leaf("f", "a.rs")]).expanded(true);
        let tv = TreeView::new(vec![tree]).item_height(26.0).indent(18.0);
        let el = tv.element();
        let row = Rect::new(Point::new(0.0, 0.0), Size::new(200.0, 26.0));
        let parent = el.pill_rect(&el.flat_nodes[0], row);
        let child = el.pill_rect(&el.flat_nodes[1], row);
        assert!(
            child.x() > parent.x(),
            "рамка вложенного узла сдвинута вправо: {} против {}",
            child.x(),
            parent.x()
        );
        // Отступ вложенности — 18px, и он остаётся снаружи рамки.
        assert_eq!(child.x() - parent.x(), 18.0 + ARROW_ZONE_WIDTH);
    }

    /// У узла со стрелкой рамка начинается от стрелки, у листа — от иконки:
    /// в обоих случаях от первого нарисованного элемента строки.
    #[test]
    fn pill_starts_at_the_first_painted_part_of_the_row() {
        let branch = TreeNode::branch("d", "src", vec![TreeNode::leaf("f", "a.rs")]);
        let tv = TreeView::new(vec![branch]).item_height(26.0).indent(18.0);
        let el = tv.element();
        let dir = &el.flat_nodes[0];
        assert_eq!(el.content_offset(dir), 8.0, "у папки рамка от стрелки");

        let leaf = element(&["a.rs"], 200.0);
        assert_eq!(
            leaf.content_offset(&leaf.flat_nodes[0]),
            8.0 + ARROW_ZONE_WIDTH,
            "у листа стрелки нет — рамка от иконки"
        );
    }

    /// Вложенность сдвигает рамку вместе с содержимым.
    #[test]
    fn pill_follows_indentation() {
        let tree = TreeNode::branch("d", "src", vec![TreeNode::leaf("f", "a.rs")]).expanded(true);
        let tv = TreeView::new(vec![tree]).item_height(26.0).indent(18.0);
        let el = tv.element();
        let child = &el.flat_nodes[1];
        assert_eq!(child.depth, 1);
        assert_eq!(el.content_offset(child), 8.0 + 18.0 + ARROW_ZONE_WIDTH);
    }

    /// Без измерителя (например, в headless-тесте) поведение прежнее —
    /// равномерная сетка.
    #[test]
    fn falls_back_to_the_uniform_grid_without_a_measurer() {
        let tv = TreeView::new(vec![TreeNode::leaf("a", "очень длинная подпись узла")])
            .item_height(26.0);
        let mut el = tv.element();
        el.layout(Constraints {
            min_width: 100.0,
            max_width: 100.0,
            min_height: 400.0,
            max_height: 400.0,
            containing_block: Size::new(100.0, 400.0),
        });
        assert_eq!(el.row_geometry(0).height, 26.0);
    }

    #[test]
    fn double_click_activates_row() {
        use crate::input::{Event, MouseButton};
        use crate::testing::TestHarness;
        use std::sync::{Arc, Mutex};
        let got = Arc::new(Mutex::new(Vec::<String>::new()));
        let g2 = got.clone();
        let tree = TreeView::new(vec![TreeNode::leaf("a", "a"), TreeNode::leaf("b", "b")])
            .item_height(20.0)
            .selection_mode(SelectionMode::Single)
            .on_activate(move |id| g2.lock().unwrap().push(id.to_string()));
        let mut h = TestHarness::new(Box::new(tree));
        h.layout(200.0, 200.0);
        // одиночный щелчок — не открытие
        h.send_event(&Event::MouseDown { button: MouseButton::Left, position: crate::core::Point::new(60.0, 25.0) });
        assert!(got.lock().unwrap().is_empty());
        h.send_event(&Event::DoubleClick { button: MouseButton::Left, position: crate::core::Point::new(60.0, 25.0) });
        assert_eq!(*got.lock().unwrap(), vec!["b".to_string()]);
    }

    #[test]
    fn drag_row_onto_another_calls_on_drop() {
        use crate::core::Point;
        use crate::input::{Event, MouseButton};
        use crate::testing::TestHarness;
        use std::sync::{Arc, Mutex};
        let got = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let g2 = got.clone();
        let tree = TreeView::new(vec![TreeNode::leaf("a", "a"), TreeNode::leaf("b", "b"), TreeNode::leaf("c", "c")])
            .item_height(20.0)
            .selection_mode(SelectionMode::Single)
            .on_drop(move |s, d| g2.lock().unwrap().push((s.to_string(), d.to_string())));
        let mut h = TestHarness::new(Box::new(tree));
        h.layout(200.0, 200.0);
        // щелчок без сдвига — не перенос
        h.send_event(&Event::MouseDown { button: MouseButton::Left, position: Point::new(60.0, 5.0) });
        h.send_event(&Event::MouseUp { button: MouseButton::Left, position: Point::new(60.0, 5.0) });
        assert!(got.lock().unwrap().is_empty());
        // «a» на «c»
        h.send_event(&Event::MouseDown { button: MouseButton::Left, position: Point::new(60.0, 5.0) });
        h.send_event(&Event::MouseMove(Point::new(60.0, 25.0)));
        h.send_event(&Event::MouseMove(Point::new(60.0, 45.0)));
        h.send_event(&Event::MouseUp { button: MouseButton::Left, position: Point::new(60.0, 45.0) });
        assert_eq!(*got.lock().unwrap(), vec![("a".to_string(), "c".to_string())]);
        // отпущена над собой — ничего
        h.send_event(&Event::MouseDown { button: MouseButton::Left, position: Point::new(60.0, 25.0) });
        h.send_event(&Event::MouseMove(Point::new(90.0, 27.0)));
        h.send_event(&Event::MouseUp { button: MouseButton::Left, position: Point::new(90.0, 27.0) });
        assert_eq!(got.lock().unwrap().len(), 1);
    }

    #[test]
    fn keyboard_after_click_navigates_and_reports_keys() {
        use crate::input::{Event, Key, MouseButton};
        use crate::testing::TestHarness;
        use std::sync::{Arc, Mutex};
        let nav = Arc::new(Mutex::new(Vec::<String>::new()));
        let keys = Arc::new(Mutex::new(Vec::<(String, Key)>::new()));
        let (n2, k2) = (nav.clone(), keys.clone());
        let tree = TreeView::new(vec![
            TreeNode::branch("d", "dir", vec![TreeNode::leaf("d/a", "a")]).expanded(true),
            TreeNode::leaf("b", "b"),
        ])
        .item_height(20.0)
        .selection_mode(SelectionMode::Single)
        .on_navigate(move |id| n2.lock().unwrap().push(id.to_string()))
        .on_key(move |id, k, _| {
            k2.lock().unwrap().push((id.to_string(), k));
            k == Key::F2
        });
        let mut h = TestHarness::new(Box::new(tree));
        h.layout(200.0, 200.0);
        // без фокуса клавиши не его
        h.send_event(&Event::KeyDown(Key::Down));
        assert!(nav.lock().unwrap().is_empty());
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: crate::core::Point::new(60.0, 5.0),
        });
        h.send_event(&Event::KeyDown(Key::Down));
        h.send_event(&Event::KeyDown(Key::Down));
        assert_eq!(
            *nav.lock().unwrap(),
            vec!["d/a".to_string(), "b".to_string()]
        );
        h.send_event(&Event::KeyDown(Key::Up));
        h.send_event(&Event::KeyDown(Key::Left)); // лист: к родителю
        assert_eq!(nav.lock().unwrap().last().unwrap(), "d");
        h.send_event(&Event::KeyDown(Key::F2));
        assert_eq!(
            keys.lock().unwrap().last().unwrap(),
            &("d".to_string(), Key::F2)
        );
    }

    #[test]
    fn inline_rename_selects_stem_edits_and_reports() {
        use crate::input::{Event, Key, MouseButton};
        use crate::testing::TestHarness;
        use std::sync::{Arc, Mutex};
        let got = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let g2 = got.clone();
        let keys = Arc::new(Mutex::new(0usize));
        let k2 = keys.clone();
        let tree = TreeView::new(vec![
            TreeNode::leaf("f", "report.txt"),
            TreeNode::leaf("g", "b"),
        ])
        .item_height(20.0)
        .selection_mode(SelectionMode::Single)
        .on_key(move |_, _, _| {
            *k2.lock().unwrap() += 1;
            true
        })
        .renaming(Some("f".into()))
        .on_rename(move |id, t| {
            g2.lock()
                .unwrap()
                .push((id.to_string(), t.map(str::to_string)))
        });
        let mut h = TestHarness::new(Box::new(tree));
        h.layout(300.0, 200.0);
        // выделено «report» — ввод заменяет имя, расширение остаётся
        for ch in "итог".chars() {
            h.send_event(&Event::CharInput(ch));
        }
        h.send_event(&Event::KeyDown(Key::End));
        h.send_event(&Event::KeyDown(Key::Backspace));
        h.send_event(&Event::KeyDown(Key::Enter));
        assert_eq!(
            *got.lock().unwrap(),
            vec![("f".to_string(), Some("итог.tx".to_string()))]
        );
        // клавиши во время правки не уходили в on_key
        assert_eq!(*keys.lock().unwrap(), 0);
        // после итога поле закрыто: клавиши — снова дереву (фокус остался)
        h.send_event(&Event::KeyDown(Key::F2));
        assert_eq!(*keys.lock().unwrap(), 1);
        let _ = MouseButton::Left;
    }
}
