use super::{
    ColumnAlign, ColumnWidth, SortDirection, SortKey, SortKeyFn, TableColumn, TableContextAction,
    TableDataSource, TableView,
};
use crate::animation::transition::mss_color_to_core;
use crate::core::sync::Mutex;
use crate::core::{Color, Point, Rect, RectExt, Size, Transform};
use crate::input::{CursorIcon, Event, EventResult, Key, MouseButton};
use crate::layout::{Constraints, CrossAxisAlignment};
use crate::mss::{ComputedStyle, Dimension, IconState, MssFields, TextAlign, TextDecoration};
use crate::render::{Border, DisplayList};
use crate::widget::context::{EventContext, EventContextExt};
use crate::widget::styled::WidgetExt;
use crate::widget::{
    DirtyFlags, Element, ElementId, ElementTree, LayoutHint, StyledElement, UpdateContext, Widget,
};
use std::any::Any;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

const MI_ARROW_DROP_UP: &str = "\u{E5C7}";
const MI_ARROW_DROP_DOWN: &str = "\u{E5C5}";
const MI_UNFOLD_MORE: &str = "\u{E5D7}";
const MI_TUNE: &str = "\u{E429}";
const MI_CHECK: &str = "\u{E5CA}";

const SORT_ICON_SIZE: f32 = 18.0;
const SORT_ICON_PADDING: f32 = 4.0;
const SETTINGS_BUTTON_SIZE: f32 = 32.0;
const SETTINGS_BUTTON_INSET: f32 = 4.0;
const POPOVER_ITEM_HEIGHT: f32 = 32.0;
const POPOVER_PADDING: f32 = 8.0;
const POPOVER_MIN_WIDTH: f32 = 200.0;
const POPOVER_CHECK_SIZE: f32 = 18.0;
const POPOVER_GAP_AFTER_CHECK: f32 = 8.0;
const CONTEXT_MENU_WIDTH: f32 = 190.0;
/// Высота промежутка с чертой между встроенными пунктами меню и пунктами,
/// которые добавило приложение.
const CONTEXT_MENU_SEPARATOR: f32 = 9.0;
/// Сколько пунктов меню таблица рисует сама (копирование ячейки и строки).
/// Сколько держать мышь над заголовком до подсказки.
const HEADER_TIP_DELAY_SECS: f32 = 0.45;
const BUILTIN_CONTEXT_ITEMS: usize = 2;

impl Widget for TableView {
    fn create_element(&self) -> Box<dyn Element> {
        let data = match &self.data {
            TableDataSource::Eager(rows) => TableDataSource::Eager(rows.clone()),
            TableDataSource::Virtual {
                row_count,
                row_builder,
            } => TableDataSource::Virtual {
                row_count: *row_count,
                row_builder: row_builder.clone(),
            },
        };
        let compositional = self
            .columns
            .iter()
            .any(|c| c.cell_renderer.is_some() || c.cell_renderer_with_row.is_some());
        let initial_visibility = self
            .column_visibility_state
            .as_ref()
            .and_then(|s| s.lock().ok().map(|g| g.clone()))
            .filter(|v| v.len() == self.columns.len())
            .unwrap_or_else(|| self.columns.iter().map(|c| c.visible).collect());
        let el = TableViewElement {
            id: ElementId::new(),
            columns: self.columns.clone(),
            data,
            sortable: self.sortable,
            row_height: self.row_height,
            header_height: self.header_height,
            striped: self.striped,
            buffer_size: self.buffer_size,
            sort_column: None,
            sort_direction: SortDirection::None,
            sorted_indices: None,
            sorted_inverse: None,
            on_sort: self.on_sort.clone(),
            on_row_click: self.on_row_click.clone(),
            on_selection_change: self.on_selection_change.clone(),
            selected_rows: self.selected_rows.clone(),
            emphasized_rows: self.emphasized_rows.clone(),
            row_tints: self.row_tints.clone(),
            width: self.width,
            height: self.height,
            scroll_offset: self
                .scroll_state
                .as_ref()
                .map(|s| *s.lock().unwrap_or_else(|e| e.into_inner()))
                .unwrap_or(0.0),
            scroll_state: self.scroll_state.clone(),
            scroll_offset_x: 0.0,
            h_scrollbar_dragging: false,
            h_scrollbar_drag_offset: 0.0,
            h_scrollbar_hovered: false,
            velocity: 0.0,
            hovered_row: None,
            kb_anchor: None,
            hovered_header_col: None,
            header_tip: None,
            settings_button_hovered: false,
            popover_open: false,
            popover_hovered_index: None,
            column_widths: Vec::new(),
            bounds: Rect::zero(),
            scrollbar_dragging: false,
            scrollbar_drag_offset: 0.0,
            scrollbar_hovered: false,
            scrollbar_fader: crate::widgets::scroll::ScrollbarFader::default(),
            row_cache: HashMap::new(),
            cache_range: 0..0,
            classes: Vec::new(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
            compositional,
            needs_child_rebuild: compositional,
            actual_content_height: 0.0,
            header_bg_custom: self.custom_header_bg,
            header_color_custom: self.custom_header_color,
            header_font_size: self.custom_header_font_size.unwrap_or(12.0),
            header_padding: 12.0,
            row_hover_bg: self.custom_row_hover_bg,
            popup_bg: None,
            popup_fg: None,
            popup_border: None,
            popup_hover_bg: None,
            row_selected_bg: self.custom_row_selected_bg,
            row_striped_bg: None,
            row_padding: self.custom_row_padding.unwrap_or([0.0; 4]),
            cell_font_size: self.custom_cell_font_size.unwrap_or(13.0),
            cell_padding: self.custom_cell_padding.unwrap_or(12.0),
            cell_min_width: self.custom_cell_min_width.unwrap_or(50.0),
            cell_max_width: self.custom_cell_max_width.unwrap_or(f32::INFINITY),
            col_widths: Vec::new(),
            col_min_widths: Vec::new(),
            col_max_widths: Vec::new(),
            mss_applied: false,
            row_bounds: Vec::new(),
            comp_visible_first: 0,
            comp_visible_last: 0,
            user_col_widths: self
                .column_widths_state
                .as_ref()
                .and_then(|s| s.lock().ok().map(|g| g.clone()))
                .unwrap_or_else(|| vec![None; self.columns.len()]),
            column_widths_state: self.column_widths_state.clone(),
            column_visibility: initial_visibility,
            column_visibility_state: self.column_visibility_state.clone(),
            on_column_visibility_change: self.on_column_visibility_change.clone(),
            column_order: normalize_column_order(
                &self
                    .column_order_state
                    .as_ref()
                    .and_then(|s| s.lock().ok().map(|g| g.clone()))
                    .unwrap_or_default(),
                self.columns.len(),
            ),
            column_order_state: self.column_order_state.clone(),
            reorderable_columns: self.reorderable_columns,
            on_column_reorder: self.on_column_reorder.clone(),
            header_filters: self.header_filter_values.clone(),
            on_header_filter: self.on_header_filter.clone(),
            header_filter_edit: None,
            hf_cursor: 0,
            hf_sel: crate::widget::selection::TextSelectionState::new(),
            hf_blink: 0.0,
            header_press: None,
            resize_state: None,
            on_column_resize: self.on_column_resize.clone(),
            keyboard_nav: self.keyboard_nav,
            editable: self.editable,
            cursor_cell: None,
            focused: false,
            edit_state: None,
            on_cell_select: self.on_cell_select.clone(),
            on_cell_edit: self.on_cell_edit.clone(),
            on_row_double_click: self.on_row_double_click.clone(),
            on_cell_double_click: self.on_cell_double_click.clone(),
            grid_alpha: 0.4,
            sort_warned_virtual: false,
            cell_cursor: self.cell_cursor,
            text_selection: self.text_selection,
            text_measure: None,
            text_sel: None,
            text_selecting: false,
            context_menu: None,
            context_actions: self.context_actions.clone(),
            on_context_action: self.on_context_action.clone(),
            on_visible_rows: self.on_visible_rows.clone(),
            reported_rows: Mutex::new(None),
        };
        Box::new(el)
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
}

pub struct TableViewElement {
    id: ElementId,
    columns: Vec<TableColumn>,
    data: TableDataSource,
    sortable: bool,
    row_height: f32,
    header_height: f32,
    striped: bool,
    buffer_size: usize,
    sort_column: Option<usize>,
    sort_direction: SortDirection,
    sorted_indices: Option<Vec<usize>>,
    /// Обратная перестановка: физическая строка → видимая. Без неё
    /// `visible_row` искал позицию линейно.
    sorted_inverse: Option<Vec<usize>>,
    on_sort: Option<Arc<Mutex<dyn FnMut(usize, SortDirection) + Send>>>,
    on_row_click: Option<Arc<Mutex<dyn FnMut(usize) + Send>>>,
    /// Выбор изменился: список выделенных строк целиком.
    on_selection_change: Option<Arc<Mutex<dyn FnMut(Vec<usize>) + Send>>>,
    selected_rows: Vec<usize>,
    emphasized_rows: Vec<usize>,
    row_tints: std::collections::HashMap<usize, Color>,
    width: Option<Dimension>,
    height: Option<Dimension>,
    scroll_offset: f32,
    scroll_state: Option<Arc<Mutex<f32>>>,
    // Горизонтальная прокрутка — когда сумма ширин колонок шире области.
    scroll_offset_x: f32,
    h_scrollbar_dragging: bool,
    h_scrollbar_drag_offset: f32,
    h_scrollbar_hovered: bool,
    velocity: f32,
    hovered_row: Option<usize>,
    /// Опорная строка для Shift+стрелок (физический индекс): от неё
    /// выделяется промежуток.
    kb_anchor: Option<usize>,
    hovered_header_col: Option<usize>,
    /// Подсказка заголовка: столбец, x мыши и сколько секунд её держат.
    header_tip: Option<(usize, f32, f32)>,
    settings_button_hovered: bool,
    popover_open: bool,
    popover_hovered_index: Option<usize>,
    column_widths: Vec<f32>,
    bounds: Rect,
    scrollbar_dragging: bool,
    scrollbar_drag_offset: f32,
    scrollbar_hovered: bool,
    scrollbar_fader: crate::widgets::scroll::ScrollbarFader,
    row_cache: HashMap<usize, Vec<String>>,
    cache_range: Range<usize>,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss: MssFields,
    compositional: bool,
    needs_child_rebuild: bool,
    actual_content_height: f32,
    header_bg_custom: Option<Color>,
    header_color_custom: Option<Color>,
    header_font_size: f32,
    header_padding: f32,
    row_hover_bg: Option<Color>,
    /// `--popup-*` из MSS — цвета всплывающих панелей таблицы.
    popup_bg: Option<Color>,
    popup_fg: Option<Color>,
    popup_border: Option<Color>,
    popup_hover_bg: Option<Color>,
    row_selected_bg: Option<Color>,
    row_striped_bg: Option<Color>,
    row_padding: [f32; 4],
    cell_font_size: f32,
    cell_padding: f32,
    cell_min_width: f32,
    cell_max_width: f32,
    col_widths: Vec<Option<Dimension>>,
    col_min_widths: Vec<Option<Dimension>>,
    col_max_widths: Vec<Option<Dimension>>,
    mss_applied: bool,
    row_bounds: Vec<(f32, f32)>,
    comp_visible_first: usize,
    comp_visible_last: usize,
    user_col_widths: Vec<Option<f32>>,
    column_widths_state: Option<Arc<Mutex<Vec<Option<f32>>>>>,
    column_visibility: Vec<bool>,
    column_visibility_state: Option<Arc<Mutex<Vec<bool>>>>,
    on_column_visibility_change: Option<Arc<Mutex<dyn FnMut(usize, bool) + Send>>>,
    /// Порядок показа: перестановка физических индексов `0..columns.len()`.
    column_order: Vec<usize>,
    column_order_state: Option<Arc<Mutex<Vec<usize>>>>,
    reorderable_columns: bool,
    header_filters: Vec<String>,
    on_header_filter: Option<Arc<Mutex<dyn FnMut(usize, String) + Send>>>,
    /// Столбец, в заголовке которого сейчас вводится фильтр.
    header_filter_edit: Option<usize>,
    /// Каретка (байтовое смещение) и выделение в поле фильтра, фаза мигания.
    hf_cursor: usize,
    hf_sel: crate::widget::selection::TextSelectionState,
    hf_blink: f32,
    on_column_reorder: Option<Arc<Mutex<dyn FnMut(Vec<usize>) + Send>>>,
    /// Нажатие на заголовок, которое ещё может стать переносом столбца.
    header_press: Option<HeaderPress>,
    resize_state: Option<ColumnResizeState>,
    on_column_resize: Option<Arc<Mutex<dyn FnMut(usize, f32) + Send>>>,
    keyboard_nav: bool,
    editable: bool,
    cursor_cell: Option<(usize, usize)>,
    focused: bool,
    edit_state: Option<CellEditState>,
    on_cell_select: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    on_cell_edit: Option<Arc<Mutex<dyn FnMut(usize, usize, String, String) + Send>>>,
    on_row_double_click: Option<Arc<Mutex<dyn FnMut(usize) + Send>>>,
    on_cell_double_click: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    grid_alpha: f32,
    sort_warned_virtual: bool,
    cell_cursor: bool,
    text_selection: bool,
    /// Обмер текста из дерева — по нему считается ширина текста ячейки и
    /// позиция символа под курсором.
    text_measure: Option<Arc<dyn crate::widget::context::TextMeasure>>,
    /// Выделенный фрагмент текста ячейки: физические строка и колонка,
    /// якорь и подвижный конец в байтах исходной строки.
    text_sel: Option<CellTextSelection>,
    /// Мышь тянет выделение текста прямо сейчас.
    text_selecting: bool,
    /// Контекстное меню ячейки: точка вызова и подсвеченный пункт.
    context_menu: Option<CellContextMenu>,
    /// Пункты меню, добавленные приложением, и обработчик нажатия.
    context_actions: Vec<TableContextAction>,
    on_context_action: Option<Arc<Mutex<dyn FnMut(&str, usize) + Send>>>,
    on_visible_rows: Option<Arc<Mutex<dyn FnMut(&[usize]) + Send>>>,
    reported_rows: Mutex<Option<Vec<usize>>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CellTextSelection {
    row: usize,
    col: usize,
    anchor: usize,
    head: usize,
}

impl CellTextSelection {
    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Debug, Clone)]
struct CellContextMenu {
    origin: Point,
    row: usize,
    col: usize,
    hovered: Option<usize>,
}

#[derive(Debug, Clone)]
struct CellEditState {
    row: usize,
    col: usize,
    original: String,
    buffer: String,
}

#[derive(Debug, Clone, Copy)]
struct ColumnResizeState {
    col: usize,
    start_x: f32,
    start_width: f32,
}

const RESIZE_HANDLE_WIDTH: f32 = 4.0;

/// На сколько пикселей нужно сдвинуть нажатый заголовок, чтобы щелчок
/// превратился в перенос столбца.
const COLUMN_DRAG_THRESHOLD: f32 = 5.0;
/// Полоса у края таблицы, в которой перенос столбца прокручивает её вбок.
const COLUMN_DRAG_EDGE: f32 = 24.0;

#[derive(Debug, Clone, Copy)]
struct HeaderPress {
    /// Физический индекс нажатого столбца.
    col: usize,
    start_x: f32,
    /// Последнее положение курсора.
    x: f32,
    /// Расстояние от левого края столбца до точки нажатия — «призрак»
    /// заголовка едет, держась за то же место.
    grab_dx: f32,
    dragging: bool,
    /// Нажали на название, а не на стрелки: без переноса это ввод фильтра.
    filter: bool,
}

/// Приводит порядок к перестановке `0..n`: индексы вне диапазона и повторы
/// отбрасываются, недостающие столбцы дописываются в конец по возрастанию.
fn normalize_column_order(order: &[usize], n: usize) -> Vec<usize> {
    let mut seen = vec![false; n];
    let mut out = Vec::with_capacity(n);
    for &i in order {
        if i < n && !seen[i] {
            seen[i] = true;
            out.push(i);
        }
    }
    out.extend((0..n).filter(|i| !seen[*i]));
    out
}

impl TableViewElement {
    fn has_hideable_columns(&self) -> bool {
        self.columns.iter().any(|c| c.hideable)
    }

    fn is_col_visible(&self, col_idx: usize) -> bool {
        self.column_visibility.get(col_idx).copied().unwrap_or(true)
    }

    /// Видимые столбцы в порядке показа (физические индексы).
    fn visible_columns(&self) -> impl Iterator<Item = usize> + '_ {
        self.column_order
            .iter()
            .copied()
            .filter(|i| *i < self.columns.len() && self.is_col_visible(*i))
    }

    /// Куда встанет переносимый столбец: позиция среди видимых, перед
    /// которой он окажется (`len` — в самый конец). Граница — середина
    /// столбца под курсором.
    fn column_drop_slot(&self, x: f32) -> usize {
        let mut cx = self.bounds.x() - self.scroll_offset_x;
        let mut slot = 0;
        for phys_i in self.visible_columns() {
            let w = self.column_widths.get(phys_i).copied().unwrap_or(0.0);
            if x < cx + w / 2.0 {
                return slot;
            }
            cx += w;
            slot += 1;
        }
        slot
    }

    /// Порядок после переноса столбца `col` на позицию `slot` среди видимых.
    /// Скрытые столбцы остаются на своих местах относительно соседей.
    fn reordered_columns(&self, col: usize, slot: usize) -> Vec<usize> {
        let visible: Vec<usize> = self.visible_columns().collect();
        let mut order: Vec<usize> = self
            .column_order
            .iter()
            .copied()
            .filter(|i| *i != col)
            .collect();
        let before = visible
            .get(slot..)
            .unwrap_or(&[])
            .iter()
            .copied()
            .find(|i| *i != col);
        let at = match before {
            Some(b) => order.iter().position(|i| *i == b).unwrap_or(order.len()),
            // В конец — сразу за последним видимым столбцом.
            None => visible
                .iter()
                .rev()
                .find(|i| **i != col)
                .and_then(|last| order.iter().position(|i| i == last))
                .map(|p| p + 1)
                .unwrap_or(order.len()),
        };
        order.insert(at, col);
        order
    }

    fn move_column(&mut self, col: usize, slot: usize) {
        let order = self.reordered_columns(col, slot);
        if order == self.column_order {
            return;
        }
        self.column_order = order;
        if let Some(ref state) = self.column_order_state {
            if let Ok(mut g) = state.lock() {
                *g = self.column_order.clone();
            }
        }
        if let Some(ref cb) = self.on_column_reorder {
            if let Ok(mut f) = cb.lock() {
                f(self.column_order.clone());
            }
        }
        self.needs_child_rebuild = self.compositional;
        self.dirty_flags |= DirtyFlags::LAYOUT | DirtyFlags::RENDER;
    }

    /// Щелчок по заголовку: по кругу «по возрастанию → по убыванию → без
    /// сортировки». `false` — столбец не сортируется.
    fn toggle_sort(&mut self, col_idx: usize) -> bool {
        if !self.sortable || !self.columns.get(col_idx).map_or(false, |c| c.sortable) {
            return false;
        }
        let new_dir = if self.sort_column == Some(col_idx) {
            match self.sort_direction {
                SortDirection::None => SortDirection::Ascending,
                SortDirection::Ascending => SortDirection::Descending,
                SortDirection::Descending => SortDirection::None,
            }
        } else {
            SortDirection::Ascending
        };
        self.sort_direction = new_dir;
        self.sort_column = if new_dir == SortDirection::None {
            None
        } else {
            Some(col_idx)
        };
        if let Some(ref cb) = self.on_sort {
            if let Ok(mut f) = cb.lock() {
                f(col_idx, new_dir);
            }
            self.set_sort_perm(None);
            self.row_cache.clear();
            self.cache_range = 0..0;
            self.ensure_cached_for_viewport();
        } else {
            self.refresh_sorted_indices();
        }
        self.needs_child_rebuild = self.compositional;
        true
    }

    fn settings_reserved_width(&self) -> f32 {
        if self.has_hideable_columns() {
            SETTINGS_BUTTON_SIZE + SETTINGS_BUTTON_INSET * 2.0
        } else {
            0.0
        }
    }

    fn settings_button_rect(&self) -> Option<Rect> {
        if !self.has_hideable_columns() {
            return None;
        }
        let x =
            self.bounds.x() + self.bounds.size.width - SETTINGS_BUTTON_INSET - SETTINGS_BUTTON_SIZE;
        let y = self.bounds.y() + (self.header_height - SETTINGS_BUTTON_SIZE) / 2.0;
        Some(Rect::new(
            Point::new(x, y),
            Size::new(SETTINGS_BUTTON_SIZE, SETTINGS_BUTTON_SIZE),
        ))
    }

    fn popover_rect(&self) -> Option<Rect> {
        if !self.popover_open {
            return None;
        }
        let btn = self.settings_button_rect()?;
        let hideable: Vec<_> = (0..self.columns.len())
            .filter(|i| self.columns[*i].hideable)
            .collect();
        if hideable.is_empty() {
            return None;
        }
        let h = POPOVER_PADDING * 2.0 + hideable.len() as f32 * POPOVER_ITEM_HEIGHT;
        let w = POPOVER_MIN_WIDTH;
        let x = (btn.x() + btn.size.width - w).max(self.bounds.x() + 4.0);
        let y = btn.y() + btn.size.height + 4.0;
        Some(Rect::new(Point::new(x, y), Size::new(w, h)))
    }

    fn popover_item_rect(&self, index: usize) -> Option<Rect> {
        let pop = self.popover_rect()?;
        let y = pop.y() + POPOVER_PADDING + index as f32 * POPOVER_ITEM_HEIGHT;
        Some(Rect::new(
            Point::new(pop.x() + POPOVER_PADDING, y),
            Size::new(pop.size.width - POPOVER_PADDING * 2.0, POPOVER_ITEM_HEIGHT),
        ))
    }

    fn hideable_columns(&self) -> Vec<usize> {
        self.column_order
            .iter()
            .copied()
            .filter(|i| self.columns.get(*i).map_or(false, |c| c.hideable))
            .collect()
    }

    fn popover_hit_test(&self, pos: Point) -> Option<usize> {
        if !self.popover_open {
            return None;
        }
        let hideable = self.hideable_columns();
        for (idx, _) in hideable.iter().enumerate() {
            if let Some(r) = self.popover_item_rect(idx) {
                if r.contains(pos) {
                    return Some(idx);
                }
            }
        }
        None
    }

    fn row_count(&self) -> usize {
        self.data.row_count()
    }

    fn physical_row(&self, visible_idx: usize) -> usize {
        match &self.sorted_indices {
            Some(perm) => perm.get(visible_idx).copied().unwrap_or(visible_idx),
            None => visible_idx,
        }
    }

    fn visible_row(&self, physical_idx: usize) -> usize {
        match &self.sorted_inverse {
            Some(inv) => inv.get(physical_idx).copied().unwrap_or(physical_idx),
            None => physical_idx,
        }
    }

    fn set_sort_perm(&mut self, perm: Option<Vec<usize>>) {
        self.sorted_inverse = perm.as_ref().map(|p| {
            let len = p.iter().copied().max().map_or(0, |m| m + 1).max(p.len());
            let mut inv: Vec<usize> = (0..len).collect();
            for (vis, &phys) in p.iter().enumerate() {
                if let Some(slot) = inv.get_mut(phys) {
                    *slot = vis;
                }
            }
            inv
        });
        self.sorted_indices = perm;
    }

    fn compute_sort_perm(&self, col_idx: usize, dir: SortDirection) -> Option<Vec<usize>> {
        let TableDataSource::Eager(rows) = &self.data else {
            return None;
        };
        if rows.is_empty() {
            return Some(Vec::new());
        }
        let col = self.columns.get(col_idx)?;
        let extractor: SortKeyFn = col
            .sort_key
            .clone()
            .unwrap_or_else(|| Arc::new(SortKey::from_cell));
        let keys: Vec<SortKey> = rows
            .iter()
            .map(|r| {
                let text = r.get(col_idx).map(|s| s.as_str()).unwrap_or("");
                (extractor)(text)
            })
            .collect();
        let mut perm: Vec<usize> = (0..rows.len()).collect();
        perm.sort_by(|a, b| {
            let ord = keys[*a].cmp(&keys[*b]);
            match dir {
                SortDirection::Descending => ord.reverse(),
                _ => ord,
            }
        });
        Some(perm)
    }

    fn refresh_sorted_indices(&mut self) {
        if !self.sortable
            || self.sort_direction == SortDirection::None
            || self.sort_column.is_none()
            || self.on_sort.is_some()
        {
            self.set_sort_perm(None);
            return;
        }
        if !matches!(self.data, TableDataSource::Eager(_)) {
            self.set_sort_perm(None);
            if !self.sort_warned_virtual {
                log::warn!(
                    "TableView: sortable=true on a Virtual data source without on_sort \
                     — built-in sort is disabled. Provide on_sort or switch to Eager."
                );
                self.sort_warned_virtual = true;
            }
            return;
        }
        let col = self.sort_column.unwrap();
        let dir = self.sort_direction;
        self.set_sort_perm(self.compute_sort_perm(col, dir));
    }

    fn compute_column_widths(&mut self, available: f32) {
        if self.user_col_widths.len() != self.columns.len() {
            self.user_col_widths.resize(self.columns.len(), None);
        }
        if self.column_visibility.len() != self.columns.len() {
            self.column_visibility.resize(self.columns.len(), true);
        }

        let available_for_columns = (available - self.settings_reserved_width()).max(0.0);

        let mut fixed_total = 0.0;
        let mut flex_total = 0.0;
        for (i, col) in self.columns.iter().enumerate() {
            if !self.is_col_visible(i) {
                continue;
            }
            if let Some(user_w) = self.user_col_widths.get(i).and_then(|w| *w) {
                fixed_total += user_w;
            } else if let Some(dim) = self.col_widths.get(i).and_then(|d| *d) {
                fixed_total += dim.resolve(available_for_columns);
            } else {
                match col.width {
                    ColumnWidth::Fixed(w) => fixed_total += w,
                    ColumnWidth::Flex(f) => flex_total += f,
                }
            }
        }
        let remaining = (available_for_columns - fixed_total).max(0.0);
        self.column_widths = self
            .columns
            .iter()
            .enumerate()
            .map(|(i, col)| {
                if !self.is_col_visible(i) {
                    return 0.0;
                }
                let base_w = if let Some(user_w) = self.user_col_widths.get(i).and_then(|w| *w) {
                    user_w
                } else if let Some(dim) = self.col_widths.get(i).and_then(|d| *d) {
                    dim.resolve(available_for_columns)
                } else {
                    match col.width {
                        ColumnWidth::Fixed(w) => w.max(col.min_width),
                        ColumnWidth::Flex(f) => {
                            let w = if flex_total > 0.0 {
                                remaining * f / flex_total
                            } else {
                                remaining
                            };
                            w.max(col.min_width)
                        }
                    }
                };
                let min_w = self
                    .col_min_widths
                    .get(i)
                    .and_then(|d| *d)
                    .map(|d| d.resolve(available_for_columns))
                    .unwrap_or(self.cell_min_width)
                    .max(col.min_width);
                let max_w_mss = self
                    .col_max_widths
                    .get(i)
                    .and_then(|d| *d)
                    .map(|d| d.resolve(available_for_columns))
                    .unwrap_or(self.cell_max_width);
                let max_w = max_w_mss.min(col.max_width);
                base_w.clamp(min_w.min(max_w), max_w)
            })
            .collect();
    }

    fn hit_resize_handle(&self, pos: Point) -> Option<usize> {
        if pos.y < self.bounds.y() || pos.y > self.bounds.y() + self.header_height {
            return None;
        }
        let visible: Vec<usize> = self.visible_columns().collect();
        let mut cx = self.bounds.x() - self.scroll_offset_x;
        for (vis_pos, phys_i) in visible.iter().copied().enumerate() {
            let w = self.column_widths.get(phys_i).copied().unwrap_or(0.0);
            cx += w;
            if vis_pos + 1 >= visible.len() {
                break;
            }
            if !self.columns[phys_i].resizable {
                continue;
            }
            if (pos.x - cx).abs() <= RESIZE_HANDLE_WIDTH {
                return Some(phys_i);
            }
        }
        None
    }

    fn persist_column_widths(&self) {
        if let Some(ref state) = self.column_widths_state {
            if let Ok(mut g) = state.lock() {
                *g = self.user_col_widths.clone();
            }
        }
    }

    fn persist_column_visibility(&self) {
        if let Some(ref state) = self.column_visibility_state {
            if let Ok(mut g) = state.lock() {
                *g = self.column_visibility.clone();
            }
        }
    }

    fn last_col(&self) -> usize {
        self.columns.len().saturating_sub(1)
    }

    fn last_row(&self) -> usize {
        self.row_count().saturating_sub(1)
    }

    fn visible_row_count(&self) -> usize {
        let body_h = self.body_rect().size.height.max(1.0);
        ((body_h / self.row_height).floor() as usize).max(1)
    }

    fn scroll_to_visible_row(&mut self, visible_idx: usize) {
        let rh = self.row_height.max(1.0);
        let top = visible_idx as f32 * rh;
        let bottom = top + rh;
        let body_h = self.body_rect().size.height;
        let max_s = self.max_scroll();
        if top < self.scroll_offset {
            self.set_scroll_offset(top.clamp(0.0, max_s));
        } else if bottom > self.scroll_offset + body_h {
            self.set_scroll_offset((bottom - body_h).clamp(0.0, max_s));
        }
        if self.compositional {
            self.check_comp_rebuild();
        } else {
            self.ensure_cached_for_viewport();
        }
    }

    fn move_cursor(&mut self, physical_row: usize, col: usize) {
        let r = physical_row.min(self.last_row());
        let c = col.min(self.last_col());
        let new_cursor = Some((r, c));
        if new_cursor != self.cursor_cell {
            self.cursor_cell = new_cursor;
            if let Some(ref cb) = self.on_cell_select {
                if let Ok(mut f) = cb.lock() {
                    f(r, c);
                }
            }
            self.scroll_to_visible_row(self.visible_row(r));
        }
    }

    fn cell_text(&mut self, physical_row: usize, col: usize) -> String {
        self.get_physical_row(physical_row)
            .and_then(|r| r.get(col).cloned())
            .unwrap_or_default()
    }

    fn begin_edit(&mut self, row: usize, col: usize) {
        let text = self.cell_text(row, col);
        self.edit_state = Some(CellEditState {
            row,
            col,
            original: text.clone(),
            buffer: text,
        });
    }

    fn commit_edit(&mut self) {
        if let Some(edit) = self.edit_state.take() {
            if edit.buffer != edit.original {
                if let Some(ref cb) = self.on_cell_edit {
                    if let Ok(mut f) = cb.lock() {
                        f(edit.row, edit.col, edit.original, edit.buffer);
                    }
                }
            }
        }
    }

    fn cancel_edit(&mut self) {
        self.edit_state = None;
    }

    fn handle_key_nav(&mut self, key: Key, ctx: &mut EventContext) -> EventResult {
        if self.edit_state.is_some() {
            match key {
                Key::Escape => {
                    self.cancel_edit();
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                Key::Enter => {
                    self.commit_edit();
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                Key::Tab => {
                    self.commit_edit();
                    if let Some((r, c)) = self.cursor_cell {
                        let nc = self.next_visible_col(c, 1).unwrap_or(c);
                        self.move_cursor(r, nc);
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                Key::Backspace => {
                    if let Some(ref mut e) = self.edit_state {
                        e.buffer.pop();
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                _ => return EventResult::Handled,
            }
        }

        if self.popover_open && key == Key::Escape {
            self.popover_open = false;
            ctx.request_paint();
            return EventResult::Handled;
        }

        if self.editable {
            match key {
                Key::F2 | Key::Enter => {
                    if let Some((r, c)) = self.cursor_cell {
                        self.begin_edit(r, c);
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }
                _ => {}
            }
        }
        if key == Key::Enter && !self.editable {
            let row = self
                .cursor_cell
                .map(|(r, _)| r)
                .or_else(|| self.selected_rows.last().copied());
            if let Some(r) = row {
                if self.activate_row(r) {
                    return EventResult::Handled;
                }
            }
        }
        let Some((r, c)) = self.cursor_cell else {
            if self.row_count() > 0 && !self.columns.is_empty() {
                let first_col = self.visible_columns().next().unwrap_or(0);
                self.move_cursor(0, first_col);
                ctx.request_paint();
                return EventResult::Handled;
            }
            return EventResult::Ignored;
        };
        let page = self.visible_row_count();
        let vis_r = self.visible_row(r);
        let last_vis = self.row_count().saturating_sub(1);
        match key {
            Key::Left => {
                if let Some(prev) = self.next_visible_col(c, -1) {
                    self.move_cursor(r, prev);
                }
            }
            Key::Right => {
                if let Some(next) = self.next_visible_col(c, 1) {
                    self.move_cursor(r, next);
                }
            }
            Key::Up => {
                let new_vis = vis_r.saturating_sub(1);
                self.move_cursor(self.physical_row(new_vis), c);
            }
            Key::Down => {
                let new_vis = (vis_r + 1).min(last_vis);
                self.move_cursor(self.physical_row(new_vis), c);
            }
            Key::Home => {
                let first_col = self.visible_columns().next().unwrap_or(c);
                self.move_cursor(r, first_col);
            }
            Key::End => {
                let last_col = self.visible_columns().last().unwrap_or(c);
                self.move_cursor(r, last_col);
            }
            Key::PageUp => {
                let new_vis = vis_r.saturating_sub(page);
                self.move_cursor(self.physical_row(new_vis), c);
            }
            Key::PageDown => {
                let new_vis = (vis_r + page).min(last_vis);
                self.move_cursor(self.physical_row(new_vis), c);
            }
            Key::Tab => {
                if let Some(next) = self.next_visible_col(c, 1) {
                    self.move_cursor(r, next);
                }
            }
            _ => return EventResult::Ignored,
        }
        ctx.request_paint();
        EventResult::Handled
    }

    /// Нажатие пришлось на стрелки сортировки в заголовке столбца.
    fn header_sort_icon_hit(&self, col_idx: usize, x: f32) -> bool {
        let Some(col) = self.columns.get(col_idx) else {
            return false;
        };
        if !(self.sortable && col.sortable) {
            return false;
        }
        let Some((cx, w)) = self.col_x_screen(col_idx) else {
            return false;
        };
        x >= cx + w - self.header_padding - SORT_ICON_SIZE - SORT_ICON_PADDING
    }

    fn header_filter_text(&self, col: usize) -> &str {
        self.header_filters
            .get(col)
            .map(String::as_str)
            .unwrap_or("")
    }

    fn start_header_filter(&mut self, col: usize) {
        self.header_filter_edit = Some(col);
        self.focused = true;
        self.hf_cursor = self.header_filter_text(col).len();
        self.hf_sel.clear();
        self.hf_blink = 0.0;
    }

    /// Начать ввод фильтра и включить текстовый ввод окна: на вебе — скрытое
    /// поле браузера (иначе символы собирались из клавиш, без раскладки), на
    /// телефоне — экранная клавиатура.
    fn begin_header_filter(&mut self, col: usize, ctx: &mut EventContext) {
        self.start_header_filter(col);
        ctx.set_virtual_keyboard_visible(true);
        ctx.set_focused_text(self.header_filter_text(col).to_string());
    }

    fn end_header_filter(&mut self, ctx: &mut EventContext) {
        if self.header_filter_edit.take().is_some() {
            self.hf_sel.clear();
            ctx.set_virtual_keyboard_visible(false);
        }
    }

    /// Каретка поля фильтра под экранной координатой `x`.
    fn hf_cursor_at(&self, col: usize, x: f32) -> usize {
        let Some((cx, _)) = self.col_x_screen(col) else {
            return self.hf_cursor;
        };
        let text = self.header_filter_text(col);
        let rel = x - (cx + self.header_padding);
        let mut best = 0usize;
        for (i, _) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
            let w = self.header_text_width(&text[..i]);
            if w <= rel + 2.0 {
                best = i;
            } else {
                break;
            }
        }
        best
    }

    /// Ширина текста заголовка (шрифт заголовка).
    fn header_text_width(&self, text: &str) -> f32 {
        let chars = text.chars().count();
        match self.text_measure.as_ref() {
            Some(tm) => tm.measure_text_width(text, self.header_font_size, chars),
            None => chars as f32 * self.header_font_size * 0.55,
        }
    }

    fn set_header_filter(&mut self, col: usize, text: String) {
        if self.header_filters.len() <= col {
            self.header_filters
                .resize(self.columns.len().max(col + 1), String::new());
        }
        self.header_filters[col] = text.clone();
        if let Some(ref cb) = self.on_header_filter {
            if let Ok(mut f) = cb.lock() {
                f(col, text);
            }
        }
    }

    /// Клавиши поля фильтра — как у обычного поля ввода: стрелки, Home/End
    /// (с Shift — выделение), Backspace/Delete, Ctrl+A/C/X/V, Esc — очистить
    /// и выйти, Enter/Tab — выйти с текстом.
    fn handle_header_filter_key(&mut self, key: Key, ctx: &mut EventContext) -> EventResult {
        let Some(col) = self.header_filter_edit else {
            return EventResult::Ignored;
        };
        let ctrl = ctx.modifiers.ctrl || ctx.modifiers.meta;
        let shift = ctx.modifiers.shift;
        let mut text = self.header_filter_text(col).to_string();
        let mut cur = self.hf_cursor.min(text.len());
        let prev_char = |t: &str, i: usize| t[..i].char_indices().last().map_or(0, |(p, _)| p);
        let next_char = |t: &str, i: usize| t[i..].chars().next().map_or(i, |c| i + c.len_utf8());
        let mut changed = false;
        match key {
            Key::Escape => {
                self.set_header_filter(col, String::new());
                self.end_header_filter(ctx);
                ctx.request_paint();
                return EventResult::Handled;
            }
            Key::Enter | Key::Tab => {
                self.end_header_filter(ctx);
                ctx.request_paint();
                return EventResult::Handled;
            }
            Key::A if ctrl => {
                self.hf_sel.start(0);
                cur = text.len();
            }
            Key::C if ctrl => {
                if let Some(sel) = self.hf_sel.selected_text(&text, cur) {
                    ctx.copy_to_clipboard(sel);
                }
            }
            Key::X if ctrl => {
                if let Some(sel) = self.hf_sel.selected_text(&text, cur).map(str::to_string) {
                    ctx.copy_to_clipboard(&sel);
                    changed = self.hf_sel.delete_selection(&mut text, &mut cur);
                }
            }
            Key::V if ctrl => {
                if let Some(p) = ctx.paste_from_clipboard() {
                    let p: String = p.chars().filter(|c| !c.is_control()).collect();
                    self.hf_sel.delete_selection(&mut text, &mut cur);
                    text.insert_str(cur, &p);
                    cur += p.len();
                    changed = true;
                }
            }
            Key::Backspace => {
                if !self.hf_sel.delete_selection(&mut text, &mut cur) && cur > 0 {
                    let p = prev_char(&text, cur);
                    text.replace_range(p..cur, "");
                    cur = p;
                }
                changed = true;
            }
            Key::Delete => {
                if !self.hf_sel.delete_selection(&mut text, &mut cur) && cur < text.len() {
                    let n = next_char(&text, cur);
                    text.replace_range(cur..n, "");
                }
                changed = true;
            }
            Key::Left | Key::Right | Key::Home | Key::End => {
                if shift {
                    self.hf_sel.extend_or_start(cur);
                } else if let Some((a, b)) = self.hf_sel.range(cur) {
                    // Без Shift стрелка схлопывает выделение к его краю.
                    cur = if matches!(key, Key::Left | Key::Home) { a } else { b };
                    self.hf_sel.clear();
                    if matches!(key, Key::Left | Key::Right) {
                        self.hf_cursor = cur;
                        self.hf_blink = 0.0;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }
                cur = match key {
                    Key::Left => prev_char(&text, cur),
                    Key::Right => next_char(&text, cur),
                    Key::Home => 0,
                    _ => text.len(),
                };
            }
            // Прочие клавиши не листают таблицу, пока идёт ввод.
            _ => {}
        }
        if changed {
            self.hf_sel.clear();
            self.set_header_filter(col, text);
        }
        self.hf_cursor = cur;
        self.hf_blink = 0.0;
        ctx.request_paint();
        EventResult::Handled
    }

    /// Ввод символа в поле фильтра: на место выделения или у каретки.
    fn header_filter_char(&mut self, ch: char) {
        let Some(col) = self.header_filter_edit else {
            return;
        };
        let mut text = self.header_filter_text(col).to_string();
        let mut cur = self.hf_cursor.min(text.len());
        self.hf_sel.delete_selection(&mut text, &mut cur);
        text.insert(cur, ch);
        cur += ch.len_utf8();
        self.hf_sel.clear();
        self.hf_cursor = cur;
        self.hf_blink = 0.0;
        self.set_header_filter(col, text);
    }

    /// Клавиши таблицы со строковым выделением (без навигации по ячейкам):
    /// стрелки и PageUp/PageDown/Home/End двигают выделение, с Shift —
    /// расширяют его от опорной строки. Без выделения строк — прокрутка.
    /// Enter на строке — то же, что двойной щелчок: открыть запись.
    fn activate_row(&mut self, row: usize) -> bool {
        let Some(ref cb) = self.on_row_double_click else {
            return false;
        };
        if let Ok(mut f) = cb.lock() {
            f(row);
        }
        true
    }

    fn handle_row_keys(&mut self, key: Key, ctx: &mut EventContext) -> EventResult {
        let n = self.row_count();
        if n == 0 {
            return EventResult::Ignored;
        }
        if key == Key::Enter {
            let row = self.selected_rows.last().copied();
            return match row {
                Some(r) if self.activate_row(r) => EventResult::Handled,
                _ => EventResult::Ignored,
            };
        }
        let page = self.visible_row_count().max(1);
        let last = n - 1;
        if self.on_selection_change.is_none() {
            let body_h = self.body_rect().size.height;
            let rh = self.row_height.max(1.0);
            let max_s = self.max_scroll();
            let to = match key {
                Key::Up => self.scroll_offset - rh,
                Key::Down => self.scroll_offset + rh,
                Key::PageUp => self.scroll_offset - body_h,
                Key::PageDown => self.scroll_offset + body_h,
                Key::Home => 0.0,
                Key::End => max_s,
                _ => return EventResult::Ignored,
            };
            self.set_scroll_offset(to.clamp(0.0, max_s));
            self.ensure_cached_for_viewport();
            ctx.request_paint();
            return EventResult::Handled;
        }
        let cur = self.selected_rows.last().map(|&r| self.visible_row(r));
        let target = match key {
            Key::Up => cur.map_or(0, |v| v.saturating_sub(1)),
            Key::Down => cur.map_or(0, |v| (v + 1).min(last)),
            Key::PageUp => cur.map_or(0, |v| v.saturating_sub(page)),
            Key::PageDown => cur.map_or(page.min(last), |v| (v + page).min(last)),
            Key::Home => 0,
            Key::End => last,
            _ => return EventResult::Ignored,
        };
        let phys = self.physical_row(target);
        if ctx.modifiers.shift {
            let anchor = self
                .kb_anchor
                .or_else(|| self.selected_rows.first().copied())
                .unwrap_or(phys);
            let a = self.visible_row(anchor);
            // Опорная — первой, текущая — последней: следующее нажатие
            // продолжает от неё.
            self.selected_rows = if a <= target {
                (a..=target).map(|v| self.physical_row(v)).collect()
            } else {
                (target..=a).rev().map(|v| self.physical_row(v)).collect()
            };
            self.kb_anchor = Some(anchor);
        } else {
            self.selected_rows = vec![phys];
            self.kb_anchor = Some(phys);
        }
        self.scroll_to_visible_row(target);
        if let Some(ref cb) = self.on_selection_change {
            if let Ok(mut f) = cb.lock() {
                f(self.selected_rows.clone());
            }
        }
        ctx.request_paint();
        EventResult::Handled
    }

    fn next_visible_col(&self, from_col: usize, dir: i32) -> Option<usize> {
        let visible: Vec<usize> = self.visible_columns().collect();
        let pos = visible.iter().position(|&i| i == from_col)?;
        if dir > 0 {
            visible.get(pos + 1).copied()
        } else {
            pos.checked_sub(1).and_then(|p| visible.get(p).copied())
        }
    }

    fn body_rect(&self) -> Rect {
        Rect::new(
            Point::new(self.bounds.x(), self.bounds.y() + self.header_height),
            Size::new(
                self.bounds.size.width,
                self.bounds.size.height - self.header_height,
            ),
        )
    }

    fn content_height(&self) -> f32 {
        if self.compositional && self.actual_content_height > 0.0 {
            self.actual_content_height
        } else {
            self.row_count() as f32 * self.row_height
        }
    }

    fn max_scroll(&self) -> f32 {
        let h_bar = self
            .h_scrollbar_rects()
            .map(|(track, _)| track.size.height)
            .unwrap_or(0.0);
        (self.content_height() + h_bar - self.body_rect().size.height).max(0.0)
    }

    /// Прокрутка, заданная владельцем через `scroll_state` (например, сброс
    /// к началу после смены фильтра): таблица пишет туда свою прокрутку, так
    /// что расхождение значит, что значение поменяли снаружи.
    fn adopt_scroll_state(&mut self, state: Option<Arc<Mutex<f32>>>) {
        self.scroll_state = state;
        let Some(wanted) = self
            .scroll_state
            .as_ref()
            .map(|s| *s.lock().unwrap_or_else(|e| e.into_inner()))
        else {
            return;
        };
        if (wanted - self.scroll_offset).abs() < 0.5 {
            return;
        }
        self.velocity = 0.0;
        let offset = wanted.clamp(0.0, self.max_scroll());
        self.set_scroll_offset(offset);
        if self.compositional {
            self.needs_child_rebuild = true;
        }
    }

    fn row_weight(&self, phys_row: usize) -> u16 {
        if self.emphasized_rows.contains(&phys_row) {
            600
        } else {
            400
        }
    }

    fn set_scroll_offset(&mut self, offset: f32) {
        self.scroll_offset = offset;
        if let Some(ref state) = self.scroll_state {
            if let Ok(mut s) = state.lock() {
                *s = offset;
            }
        }
    }

    /// Полная ширина всех видимых колонок (может быть больше области — тогда
    /// включается горизонтальная прокрутка).
    fn total_columns_width(&self) -> f32 {
        self.visible_columns()
            .map(|i| self.column_widths.get(i).copied().unwrap_or(0.0))
            .sum()
    }

    /// Предел горизонтальной прокрутки.
    fn max_scroll_x(&self) -> f32 {
        (self.total_columns_width() - self.body_rect().size.width).max(0.0)
    }

    fn set_scroll_offset_x(&mut self, offset: f32) {
        self.scroll_offset_x = offset.clamp(0.0, self.max_scroll_x());
    }

    /// Прямоугольники дорожки и ползунка горизонтальной полосы (если нужна).
    fn h_scrollbar_rects(&self) -> Option<(Rect, Rect)> {
        let body = self.body_rect();
        let content_w = self.total_columns_width();
        if content_w <= body.size.width {
            return None;
        }
        let style = self.compose_scrollbar_style();
        let track = crate::widgets::scroll::horizontal_track_rect(body, &style);
        let thumb = crate::widgets::scroll::horizontal_thumb_rect(
            body,
            content_w,
            self.scroll_offset_x,
            &style,
        );
        Some((track, thumb))
    }

    fn draw_h_scrollbar(&self, list: &mut DisplayList) {
        let body = self.body_rect();
        let content_w = self.total_columns_width();
        if content_w <= body.size.width + 0.5 {
            return;
        }
        // Полосу рисуем всегда, пока контент шире области: иначе не видно,
        // что таблицу вообще можно прокрутить вбок. Через общий fader она бы
        // не появилась — он гасит прозрачность до нуля, пока нет наведения.
        let style = self.compose_scrollbar_style();
        let Some((track, thumb)) = self.h_scrollbar_rects() else {
            return;
        };
        let radius = [style.corner_radius; 4];
        let base = self
            .mss
            .color
            .or(self.mss.border_color)
            .unwrap_or(Color::from_hex("#9CA3AF"));
        list.push_rect(track, base.with_alpha(0.14), radius);
        let thumb_alpha = if self.h_scrollbar_dragging || self.h_scrollbar_hovered {
            0.85
        } else {
            0.5
        };
        list.push_rect(thumb, base.with_alpha(thumb_alpha), radius);
    }

    fn check_comp_rebuild(&mut self) {
        if !self.compositional {
            return;
        }
        self.ensure_cached_for_viewport();
        let (f, l) = self.comp_visible_range();
        if f != self.comp_visible_first || l != self.comp_visible_last {
            self.needs_child_rebuild = true;
        }
    }

    fn comp_visible_range(&self) -> (usize, usize) {
        let count = self.row_count();
        if count == 0 {
            return (0, 0);
        }
        let body_h = self.body_rect().size.height;
        if body_h <= 0.0 {
            if self.comp_visible_first > 0 || self.comp_visible_last > 0 {
                return (self.comp_visible_first, self.comp_visible_last.min(count));
            }
            return (0, count.min(self.buffer_size * 2 + 10));
        }
        let rh = if self.actual_content_height > 0.0 && !self.row_bounds.is_empty() {
            self.actual_content_height / count as f32
        } else {
            self.row_height
        };
        let vis_first = (self.scroll_offset / rh) as usize;
        let vis_count = (body_h / rh) as usize + 2;
        let vis_last = (vis_first + vis_count).min(count);
        let buf = self.buffer_size;
        let first = vis_first.saturating_sub(buf);
        let last = (vis_last + buf).min(count);
        (first, last)
    }

    fn report_visible_rows(&self) {
        let Some(callback) = &self.on_visible_rows else {
            return;
        };
        let (first, last) = self.comp_visible_range();
        let rows: Vec<usize> = (first..last).map(|row| self.physical_row(row)).collect();
        let Ok(mut reported) = self.reported_rows.lock() else {
            return;
        };
        if reported.as_ref() == Some(&rows) {
            return;
        }
        if let Ok(mut f) = callback.lock() {
            f(&rows);
        }
        *reported = Some(rows);
    }

    fn row_at_y(&self, y: f32) -> Option<usize> {
        let body = self.body_rect();
        if y < body.y() || y > body.y() + body.size.height {
            return None;
        }
        let local_y = y - body.y() + self.scroll_offset;

        if self.compositional && !self.row_bounds.is_empty() {
            let body_top = body.y();
            let spacer_offset = if self.comp_visible_first > 0 { 1 } else { 0 };
            for (i, &(row_y, row_h)) in self.row_bounds.iter().enumerate().skip(spacer_offset) {
                let rel_y = row_y - body_top;
                if local_y >= rel_y && local_y < rel_y + row_h {
                    let vis_row = (i - spacer_offset) + self.comp_visible_first;
                    if vis_row < self.row_count() {
                        return Some(self.physical_row(vis_row));
                    }
                }
            }
            return None;
        }

        let effective_rh = self.effective_row_height();
        if effective_rh <= 0.0 {
            return None;
        }
        let vis_row = (local_y / effective_rh) as usize;
        if vis_row < self.row_count() {
            Some(self.physical_row(vis_row))
        } else {
            None
        }
    }

    fn effective_row_height(&self) -> f32 {
        if self.compositional && self.actual_content_height > 0.0 {
            let count = self.row_count();
            if count > 0 {
                self.actual_content_height / count as f32
            } else {
                self.row_height
            }
        } else {
            self.row_height
        }
    }

    fn col_at_x(&self, x: f32) -> Option<usize> {
        let mut cx = self.bounds.x() - self.scroll_offset_x;
        for phys_i in self.visible_columns() {
            let w = self.column_widths.get(phys_i).copied().unwrap_or(0.0);
            if x >= cx && x < cx + w {
                return Some(phys_i);
            }
            cx += w;
        }
        None
    }

    /// Левый край и ширина колонки на экране.
    fn col_x_screen(&self, phys_col: usize) -> Option<(f32, f32)> {
        let mut cx = self.bounds.x() - self.scroll_offset_x;
        for phys_i in self.visible_columns() {
            let w = self.column_widths.get(phys_i).copied().unwrap_or(0.0);
            if phys_i == phys_col {
                return Some((cx, w));
            }
            cx += w;
        }
        None
    }

    fn measured_text_width(&self, text: &str) -> f32 {
        let chars = text.chars().count();
        match self.text_measure.as_ref() {
            Some(tm) => tm.measure_text_width(text, self.cell_font_size, chars),
            None => chars as f32 * self.cell_font_size * 0.55,
        }
    }

    /// Левый край и ширина нарисованного текста ячейки с учётом
    /// выравнивания колонки: по этой рамке ставится I-beam и рисуется
    /// подсветка выделения.
    fn cell_text_box(&self, phys_col: usize, text: &str) -> Option<(f32, f32)> {
        let (col_x, col_w) = self.col_x_screen(phys_col)?;
        let cp = self.cell_padding;
        let avail = (col_w - cp * 2.0).max(0.0);
        if avail <= 0.0 {
            return None;
        }
        let w = self.measured_text_width(text).min(avail);
        let left = col_x + self.row_padding[0] + cp;
        let x = match self
            .columns
            .get(phys_col)
            .map(|c| c.align)
            .unwrap_or_default()
        {
            ColumnAlign::Right => left + (avail - w),
            ColumnAlign::Center => left + (avail - w) / 2.0,
            ColumnAlign::Left => left,
        };
        Some((x, w))
    }

    /// Текст ячейки — только у обычных колонок: у колонки со своим
    /// рисователем содержимое живёт в дочернем виджете.
    fn plain_cell_text(&self, phys_row: usize, phys_col: usize) -> Option<String> {
        let col = self.columns.get(phys_col)?;
        if col.cell_renderer.is_some() || col.cell_renderer_with_row.is_some() {
            return None;
        }
        let row = self.get_physical_row(phys_row)?;
        let text = row.get(phys_col)?.clone();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    fn byte_at_x(&self, text: &str, x_local: f32) -> usize {
        let idx = match self.text_measure.as_ref() {
            Some(tm) => tm.hit_test_char_styled(text, self.cell_font_size, x_local.max(0.0), None),
            None => (x_local.max(0.0) / (self.cell_font_size * 0.55).max(1.0)) as usize,
        };
        text.char_indices()
            .nth(idx)
            .map(|(b, _)| b)
            .unwrap_or(text.len())
    }

    /// Ячейка и позиция в её тексте под курсором — `None`, если курсор мимо
    /// самого текста (пустое место ячейки текстом не считается).
    fn cell_text_hit(&self, pos: Point) -> Option<(usize, usize, usize)> {
        if !self.text_selection {
            return None;
        }
        let phys_row = self.row_at_y(pos.y)?;
        let phys_col = self.col_at_x(pos.x)?;
        let text = self.plain_cell_text(phys_row, phys_col)?;
        let (text_x, text_w) = self.cell_text_box(phys_col, &text)?;
        if pos.x < text_x || pos.x > text_x + text_w {
            return None;
        }
        Some((phys_row, phys_col, self.byte_at_x(&text, pos.x - text_x)))
    }

    /// Позиция в тексте уже выбранной ячейки — для протягивания выделения,
    /// когда курсор ушёл за край текста.
    fn byte_in_cell(&self, phys_row: usize, phys_col: usize, x: f32) -> Option<usize> {
        let text = self.plain_cell_text(phys_row, phys_col)?;
        let (text_x, text_w) = self.cell_text_box(phys_col, &text)?;
        if x <= text_x {
            return Some(0);
        }
        if x >= text_x + text_w {
            return Some(text.len());
        }
        Some(self.byte_at_x(&text, x - text_x))
    }

    fn selected_cell_text(&self) -> Option<String> {
        let sel = self.text_sel?;
        if sel.is_empty() {
            return None;
        }
        let text = self.plain_cell_text(sel.row, sel.col)?;
        let (start, end) = sel.range();
        text.get(start..end).map(|s| s.to_string())
    }

    /// Выделенные строки целиком: видимые колонки через табуляцию — в таком
    /// виде вставка попадает по столбцам в таблицах и редакторах.
    fn selected_rows_text(&self) -> Option<String> {
        if self.selected_rows.is_empty() {
            return None;
        }
        let mut rows: Vec<usize> = self.selected_rows.clone();
        rows.sort_by_key(|r| self.visible_row(*r));
        let cols: Vec<usize> = self.visible_columns().collect();
        let mut out = String::new();
        for (i, phys_row) in rows.iter().enumerate() {
            let Some(data) = self.get_physical_row(*phys_row) else {
                continue;
            };
            if i > 0 {
                out.push('\n');
            }
            for (j, phys_col) in cols.iter().enumerate() {
                if j > 0 {
                    out.push('\t');
                }
                if let Some(v) = data.get(*phys_col) {
                    out.push_str(v);
                }
            }
        }
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    /// Что скопирует «Копировать»: выделенный фрагмент, иначе текст ячейки
    /// под меню, иначе выделенные строки.
    fn copy_payload(&self) -> Option<String> {
        if let Some(t) = self.selected_cell_text() {
            return Some(t);
        }
        if let Some(menu) = self.context_menu.as_ref() {
            if let Some(t) = self.plain_cell_text(menu.row, menu.col) {
                return Some(t);
            }
        }
        self.selected_rows_text()
    }

    /// Пункты меню: два встроенных (копирование) плюс те, что добавило
    /// приложение через `context_actions`.
    fn context_menu_items(&self) -> Vec<(String, bool)> {
        let mut items = vec![
            (crate::i18n::builtin("table.copy", "Copy"), false),
            (crate::i18n::builtin("table.copy_row", "Copy row"), false),
        ];
        for a in &self.context_actions {
            items.push((a.label.clone(), a.disabled));
        }
        items
    }

    fn context_menu_rect(&self) -> Option<Rect> {
        let menu = self.context_menu.as_ref()?;
        let items = self.context_menu_items();
        let widest = items
            .iter()
            .map(|(label, _)| self.measured_text_width(label))
            .fold(0.0_f32, f32::max);
        let w = CONTEXT_MENU_WIDTH.max(widest + POPOVER_PADDING * 2.0 + 24.0);
        let h = POPOVER_PADDING * 2.0
            + items.len() as f32 * POPOVER_ITEM_HEIGHT
            + self.context_menu_separator_height();
        // У правого и нижнего края таблицы меню разворачивается внутрь,
        // иначе пункты уехали бы за её границу.
        let max_x = self.bounds.x() + self.bounds.size.width;
        let max_y = self.bounds.y() + self.bounds.size.height;
        let x = if menu.origin.x + w > max_x {
            (menu.origin.x - w).max(self.bounds.x())
        } else {
            menu.origin.x
        };
        let y = if menu.origin.y + h > max_y {
            (menu.origin.y - h).max(self.bounds.y())
        } else {
            menu.origin.y
        };
        Some(Rect::new(Point::new(x, y), Size::new(w, h)))
    }

    /// Высота полосы-разделителя между встроенными пунктами и пунктами
    /// приложения; без пользовательских пунктов её нет.
    fn context_menu_separator_height(&self) -> f32 {
        if self.context_actions.is_empty() {
            0.0
        } else {
            CONTEXT_MENU_SEPARATOR
        }
    }

    fn context_menu_item_rect(&self, index: usize) -> Option<Rect> {
        let menu = self.context_menu_rect()?;
        let sep = if index >= BUILTIN_CONTEXT_ITEMS {
            self.context_menu_separator_height()
        } else {
            0.0
        };
        let y = menu.y() + POPOVER_PADDING + index as f32 * POPOVER_ITEM_HEIGHT + sep;
        Some(Rect::new(
            Point::new(menu.x() + POPOVER_PADDING, y),
            Size::new(menu.size.width - POPOVER_PADDING * 2.0, POPOVER_ITEM_HEIGHT),
        ))
    }

    fn context_menu_hit_test(&self, pos: Point) -> Option<usize> {
        if self.context_menu.is_none() {
            return None;
        }
        let items = self.context_menu_items();
        (0..items.len()).find(|i| {
            self.context_menu_item_rect(*i)
                .map_or(false, |r| r.contains(pos))
        })
    }

    /// Подсветка выделенного фрагмента под текстом ячейки.
    fn draw_text_selection(
        &self,
        list: &mut DisplayList,
        phys_row: usize,
        phys_col: usize,
        text: &str,
        text_y: f32,
    ) {
        let Some(sel) = self.text_sel else { return };
        if sel.row != phys_row || sel.col != phys_col || sel.is_empty() {
            return;
        }
        let Some((text_x, _)) = self.cell_text_box(phys_col, text) else {
            return;
        };
        let (start, end) = sel.range();
        let color = self.mss.selection_color.unwrap_or_else(|| {
            self.mss
                .accent_color
                .unwrap_or(Color::from_hex("#3B82F6"))
                .with_alpha(0.35)
        });
        list.push_text_selection(
            text,
            start.min(text.len()),
            end.min(text.len()),
            text_x,
            text_y,
            self.cell_font_size + 2.0,
            self.cell_font_size,
            color,
        );
    }

    fn header_tip_shown(&self) -> bool {
        self.header_tip
            .is_some_and(|(_, _, wait)| wait >= HEADER_TIP_DELAY_SECS)
    }

    /// Подсказка заголовка — под шапкой у мыши, в пределах таблицы.
    fn draw_header_tip(&self, list: &mut DisplayList) {
        let Some((col, x, wait)) = self.header_tip else {
            return;
        };
        if wait < HEADER_TIP_DELAY_SECS || self.context_menu.is_some() {
            return;
        }
        let Some(text) = self.columns.get(col).and_then(|c| c.tooltip.as_deref()) else {
            return;
        };
        let fs = self.cell_font_size;
        let line_h = fs * 1.45;
        let pad = 8.0;
        let lines: Vec<&str> = text.lines().collect();
        let width = lines
            .iter()
            .map(|l| match self.text_measure.as_ref() {
                Some(tm) => tm.measure_text_width(l, fs, l.chars().count()),
                None => l.chars().count() as f32 * fs * 0.55,
            })
            .fold(0.0_f32, f32::max)
            + pad * 2.0;
        let height = lines.len() as f32 * line_h + pad * 2.0;
        let left = (x - width / 2.0)
            .min(self.bounds.x() + self.bounds.size.width - width)
            .max(self.bounds.x());
        let rect = Rect::new(
            Point::new(left, self.bounds.y() + self.header_height + 4.0),
            Size::new(width, height),
        );
        let bg = crate::theme_fallback::fallback_fg_strong();
        let fg = crate::theme_fallback::fallback_surface();
        list.begin_overlay();
        list.push_rect(rect, bg.with_alpha(0.94), [6.0; 4]);
        for (i, line) in lines.iter().enumerate() {
            let r = Rect::new(
                Point::new(rect.x() + pad, rect.y() + pad + i as f32 * line_h),
                Size::new(width - pad * 2.0, line_h),
            );
            list.push_text_singleline(line, r, fg, fs, TextAlign::DEFAULT, 400);
        }
        list.end_overlay();
    }

    fn draw_context_menu(&self, list: &mut DisplayList) {
        let Some(rect) = self.context_menu_rect() else {
            return;
        };
        let (bg, fg, border_color, hover_bg) = self.popup_colors();

        let shadow = Rect::new(Point::new(rect.x() + 2.0, rect.y() + 4.0), rect.size);
        list.push_rect(
            shadow,
            Color::from_hex("#000000").with_alpha(0.18),
            [8.0; 4],
        );
        list.push_rect_bordered(rect, bg, [8.0; 4], Border::new(1.0, border_color));

        let hovered = self.context_menu.as_ref().and_then(|m| m.hovered);
        let items = self.context_menu_items();
        for (idx, (label, disabled)) in items.iter().enumerate() {
            let Some(item) = self.context_menu_item_rect(idx) else {
                continue;
            };
            // Черта между встроенными пунктами и пунктами приложения.
            if idx == BUILTIN_CONTEXT_ITEMS && !self.context_actions.is_empty() {
                let line = Rect::new(
                    Point::new(item.x(), item.y() - CONTEXT_MENU_SEPARATOR / 2.0),
                    Size::new(item.size.width, 1.0),
                );
                list.push_rect(line, border_color, [0.0; 4]);
            }
            if hovered == Some(idx) && !*disabled {
                list.push_rect(item, hover_bg, [4.0; 4]);
            }
            let text_rect = Rect::new(
                Point::new(
                    item.x() + 8.0,
                    item.y() + (item.size.height - self.cell_font_size) / 2.0,
                ),
                Size::new(item.size.width - 16.0, self.cell_font_size + 2.0),
            );
            let color = if *disabled { fg.with_alpha(0.4) } else { fg };
            list.push_text(label, text_rect, color, self.cell_font_size);
        }
    }

    /// Копирует то, что просит пункт меню, либо отдаёт пункт приложению,
    /// и закрывает меню.
    fn run_context_menu_item(&mut self, index: usize, ctx: &mut EventContext) {
        if index >= BUILTIN_CONTEXT_ITEMS {
            let action = self
                .context_actions
                .get(index - BUILTIN_CONTEXT_ITEMS)
                .cloned();
            let row = self.context_menu.as_ref().map(|m| m.row);
            self.context_menu = None;
            ctx.request_paint();
            if let (Some(action), Some(row)) = (action, row) {
                if action.disabled {
                    return;
                }
                if let Some(ref cb) = self.on_context_action {
                    if let Ok(mut f) = cb.lock() {
                        f(&action.id, row);
                    }
                }
            }
            return;
        }
        let text = if index == 0 {
            self.copy_payload()
        } else {
            let row = self.context_menu.as_ref().map(|m| m.row);
            row.and_then(|r| {
                let cols: Vec<usize> = self.visible_columns().collect();
                let data = self.get_physical_row(r)?;
                let mut out = String::new();
                for (j, c) in cols.iter().enumerate() {
                    if j > 0 {
                        out.push('\t');
                    }
                    if let Some(v) = data.get(*c) {
                        out.push_str(v);
                    }
                }
                if out.is_empty() {
                    None
                } else {
                    Some(out)
                }
            })
        };
        if let Some(text) = text {
            ctx.copy_to_clipboard(&text);
        }
        self.context_menu = None;
        ctx.request_paint();
    }

    fn scrollbar_rects(&self) -> Option<(Rect, Rect)> {
        let body = self.body_rect();
        if self.content_height() <= body.size.height {
            return None;
        }
        let style = self.compose_scrollbar_style();
        let track = crate::widgets::scroll::vertical_track_rect(body, &style);
        let thumb = crate::widgets::scroll::vertical_thumb_rect(
            body,
            self.content_height(),
            self.scroll_offset,
            &style,
        );
        Some((track, thumb))
    }

    fn compose_scrollbar_style(&self) -> crate::widgets::scroll::ScrollbarStyle {
        let fg = self
            .mss
            .color
            .or(self.mss.border_color)
            .unwrap_or(Color::from_hex("#9CA3AF"));
        self.mss.scrollbar_style(fg)
    }

    fn get_physical_row(&self, physical_idx: usize) -> Option<&Vec<String>> {
        match &self.data {
            TableDataSource::Eager(rows) => rows.get(physical_idx),
            TableDataSource::Virtual { .. } => self.row_cache.get(&physical_idx),
        }
    }

    fn get_visible_row(&self, visible_idx: usize) -> Option<&Vec<String>> {
        self.get_physical_row(self.physical_row(visible_idx))
    }

    fn ensure_cached_for_viewport(&mut self) {
        let (row_count, row_builder) = match &self.data {
            TableDataSource::Virtual {
                row_count,
                row_builder,
            } => (*row_count, row_builder.clone()),
            TableDataSource::Eager(_) => return,
        };

        let (fetch_start, fetch_end) = if self.compositional {
            self.comp_visible_range()
        } else {
            let body_h = (self.bounds.size.height - self.header_height).max(0.0);
            let viewport_top = self.scroll_offset;
            let viewport_bottom = viewport_top + body_h;
            let vis_first = (viewport_top / self.row_height) as usize;
            let vis_last = ((viewport_bottom / self.row_height) as usize + 1).min(row_count);
            (
                vis_first.saturating_sub(self.buffer_size),
                (vis_last + self.buffer_size).min(row_count),
            )
        };
        let fetch_range = fetch_start..fetch_end;

        if fetch_range.start >= self.cache_range.start && fetch_range.end <= self.cache_range.end {
            return;
        }

        let retain_start = fetch_start.saturating_sub(self.buffer_size);
        let retain_end = (fetch_end + self.buffer_size).min(row_count);
        self.row_cache
            .retain(|k, _| *k >= retain_start && *k < retain_end);

        for i in fetch_range {
            if !self.row_cache.contains_key(&i) {
                self.row_cache.insert(i, row_builder(i));
            }
        }
        self.cache_range = fetch_start..fetch_end;
    }

    fn draw_scrollbar(&self, list: &mut DisplayList) {
        let body = self.body_rect();
        if self.content_height() <= body.size.height {
            return;
        }
        let style = self.compose_scrollbar_style();
        let opacity = crate::widgets::scroll::effective_opacity(&self.scrollbar_fader, &style);
        if opacity <= 0.0 {
            return;
        }
        let mut fader = self.scrollbar_fader;
        fader.dragging = self.scrollbar_dragging;
        fader.hovered = self.scrollbar_hovered || fader.hovered;
        crate::widgets::scroll::render_vertical(
            list,
            body,
            self.content_height(),
            self.scroll_offset,
            &style,
            &fader,
            opacity,
        );
    }

    fn draw_header(&self, list: &mut DisplayList) {
        let bg = self
            .mss
            .background_color
            .unwrap_or_else(crate::theme_fallback::fallback_surface);
        let border_color = self
            .mss
            .border_color
            .unwrap_or_else(crate::theme_fallback::fallback_divider);
        let fg = self
            .mss
            .color
            .unwrap_or_else(crate::theme_fallback::fallback_fg);
        let header_bg = self.header_bg_custom.unwrap_or_else(|| bg.darken(0.04));
        let header_fg = self.header_color_custom.unwrap_or(fg);
        let h_font_size = self.header_font_size;
        let h_padding = self.header_padding;

        let header_rect = Rect::new(
            self.bounds.origin,
            Size::new(self.bounds.size.width, self.header_height),
        );
        list.push_rect(header_rect, header_bg, [8.0, 8.0, 0.0, 0.0]);

        let hb_rect = Rect::new(
            Point::new(self.bounds.x(), self.bounds.y() + self.header_height - 1.0),
            Size::new(self.bounds.size.width, 1.0),
        );
        list.push_rect(hb_rect, border_color, [0.0; 4]);

        let mut cx = self.bounds.x() - self.scroll_offset_x;
        let visible: Vec<usize> = self.visible_columns().collect();
        let last_vis_pos = visible.len().saturating_sub(1);
        for (vis_pos, phys_i) in visible.iter().copied().enumerate() {
            let col = &self.columns[phys_i];
            let w = self.column_widths.get(phys_i).copied().unwrap_or(0.0);
            if w <= 0.0 {
                continue;
            }

            let is_sorted = self.sortable && col.sortable && self.sort_column == Some(phys_i);
            let is_sortable = self.sortable && col.sortable;
            let icon_w = if is_sorted || is_sortable {
                SORT_ICON_SIZE + SORT_ICON_PADDING
            } else {
                0.0
            };

            let text_rect = Rect::new(
                Point::new(
                    cx + h_padding,
                    self.bounds.y() + (self.header_height - h_font_size) / 2.0,
                ),
                Size::new((w - h_padding * 2.0 - icon_w).max(0.0), h_font_size + 2.0),
            );

            let cell_fg = if is_sorted {
                self.mss.icon_color(IconState::Selected, header_fg)
            } else {
                header_fg
            };
            list.push_clip(Rect::new(
                Point::new(cx, self.bounds.y()),
                Size::new(w, self.header_height),
            ));
            let filter_text = self
                .header_filters
                .get(phys_i)
                .map(String::as_str)
                .unwrap_or("");
            let filter_editing = self.header_filter_edit == Some(phys_i);
            if filter_editing || !filter_text.is_empty() {
                // Поле фильтра — подсвеченная плашка на месте названия.
                let accent = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));
                // Правый край плашки — перед значком сортировки (значок стоит
                // с отступом заголовка, а не `icon_w` от края).
                let right = if icon_w > 0.0 {
                    cx + w - h_padding - SORT_ICON_SIZE - 3.0
                } else {
                    cx + w - 4.0
                };
                let pill = Rect::new(
                    Point::new(cx + 4.0, self.bounds.y() + 6.0),
                    Size::new(
                        (right - (cx + 4.0)).max(0.0),
                        (self.header_height - 12.0).max(0.0),
                    ),
                );
                if filter_editing {
                    list.push_rect_bordered(
                        pill,
                        accent.with_alpha(0.22),
                        [6.0; 4],
                        Border::new(1.0, accent.with_alpha(0.7)),
                    );
                } else {
                    list.push_rect(pill, accent.with_alpha(0.12), [6.0; 4]);
                }
                if filter_editing {
                    // Поле ввода: выделение, текст и мигающая каретка; длинный
                    // текст сдвигается, чтобы каретка оставалась видна.
                    let cur = self.hf_cursor.min(filter_text.len());
                    let caret_w = self.header_text_width(&filter_text[..cur]);
                    let shift = (caret_w - (text_rect.size.width - 4.0)).max(0.0);
                    let tx = text_rect.x() - shift;
                    if let Some((a, b)) = self.hf_sel.range(cur) {
                        let xa = tx + self.header_text_width(&filter_text[..a.min(filter_text.len())]);
                        let xb = tx + self.header_text_width(&filter_text[..b.min(filter_text.len())]);
                        list.push_rect(
                            Rect::new(
                                Point::new(xa, text_rect.y() - 1.0),
                                Size::new((xb - xa).max(0.0), h_font_size + 4.0),
                            ),
                            accent.with_alpha(0.35),
                            [2.0; 4],
                        );
                    }
                    let shifted = Rect::new(
                        Point::new(tx, text_rect.y()),
                        Size::new(text_rect.size.width + shift, text_rect.size.height),
                    );
                    if filter_text.is_empty() {
                        list.push_text_singleline(
                            &format!("{}…", col.header),
                            shifted,
                            header_fg.with_alpha(0.5),
                            h_font_size,
                            TextAlign::LEFT,
                            600,
                        );
                    } else {
                        list.push_text_singleline(
                            filter_text,
                            shifted,
                            accent,
                            h_font_size,
                            TextAlign::LEFT,
                            600,
                        );
                    }
                    // Каретка мигает (полсекунды видна, полсекунды нет).
                    if (self.hf_blink * 2.0) as u32 % 2 == 0 {
                        list.push_rect(
                            Rect::new(
                                Point::new(tx + caret_w, text_rect.y() - 1.0),
                                Size::new(1.5, h_font_size + 4.0),
                            ),
                            accent,
                            [0.0; 4],
                        );
                    }
                } else {
                    list.push_text_singleline(
                        filter_text,
                        text_rect,
                        accent,
                        h_font_size,
                        TextAlign::LEFT,
                        600,
                    );
                }
            } else {
                list.push_text_singleline(
                    &col.header,
                    text_rect,
                    cell_fg,
                    h_font_size,
                    col.align.to_text_align(),
                    600,
                );
            }
            list.pop_clip();

            if icon_w > 0.0 {
                let icon_x = cx + w - h_padding - SORT_ICON_SIZE;
                let icon_y = self.bounds.y() + (self.header_height - SORT_ICON_SIZE) / 2.0;
                let icon_rect = Rect::new(
                    Point::new(icon_x, icon_y),
                    Size::new(SORT_ICON_SIZE, SORT_ICON_SIZE),
                );
                let (glyph, color) = match (is_sorted, self.sort_direction) {
                    (true, SortDirection::Ascending) => (MI_ARROW_DROP_UP, cell_fg),
                    (true, SortDirection::Descending) => (MI_ARROW_DROP_DOWN, cell_fg),
                    _ => {
                        let hover = self.hovered_header_col == Some(phys_i);
                        let alpha = if hover { 0.55 } else { 0.25 };
                        (MI_UNFOLD_MORE, header_fg.with_alpha(alpha))
                    }
                };
                list.push_text_aligned(
                    glyph,
                    icon_rect,
                    color,
                    SORT_ICON_SIZE,
                    TextAlign::CENTER,
                    TextDecoration::None,
                    400,
                );
            }

            if vis_pos < last_vis_pos {
                let div_rect = Rect::new(
                    Point::new(cx + w - 0.5, self.bounds.y() + 6.0),
                    Size::new(1.0, self.header_height - 12.0),
                );
                list.push_rect(div_rect, border_color.with_alpha(0.5), [0.0; 4]);
            }
            cx += w;
        }

        if let Some(btn_rect) = self.settings_button_rect() {
            let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));
            let bg_color = if self.popover_open {
                primary.with_alpha(0.18)
            } else if self.settings_button_hovered {
                header_fg.with_alpha(0.10)
            } else {
                Color::TRANSPARENT
            };
            if bg_color != Color::TRANSPARENT {
                list.push_rect(btn_rect, bg_color, [6.0; 4]);
            }
            let icon_color = if self.popover_open {
                primary
            } else {
                header_fg
            };
            list.push_text_aligned(
                MI_TUNE,
                btn_rect,
                icon_color,
                SORT_ICON_SIZE,
                TextAlign::CENTER,
                TextDecoration::None,
                400,
            );
        }
    }

    /// Цвета всплывающих панелей (контекстное меню, выбор колонок): как у
    /// `PopupMenu` — переменные `--popup-*`; без них — фон таблицы, если он
    /// непрозрачный, иначе поверхность темы (у таблицы с прозрачным фоном
    /// меню иначе просвечивало бы).
    fn popup_colors(&self) -> (Color, Color, Color, Color) {
        let bg = self
            .popup_bg
            .unwrap_or_else(|| match self.mss.background_color {
                Some(c) if c.a > 0.95 => c,
                _ => crate::theme_fallback::fallback_surface().with_alpha(1.0),
            });
        let fg = self
            .popup_fg
            .or(self.mss.color)
            .unwrap_or_else(crate::theme_fallback::fallback_fg_strong);
        let border = self
            .popup_border
            .or(self.mss.border_color)
            .unwrap_or_else(crate::theme_fallback::fallback_border);
        let hover = self
            .popup_hover_bg
            .or(self.row_hover_bg)
            .unwrap_or_else(|| bg.darken(0.06));
        (bg, fg, border, hover)
    }

    fn draw_popover(&self, list: &mut DisplayList) {
        let Some(pop_rect) = self.popover_rect() else {
            return;
        };
        let (bg, fg, border_color, hover_bg) = self.popup_colors();
        let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));

        let shadow_rect = Rect::new(
            Point::new(pop_rect.x() + 2.0, pop_rect.y() + 4.0),
            pop_rect.size,
        );
        list.push_rect(
            shadow_rect,
            Color::from_hex("#000000").with_alpha(0.18),
            [8.0; 4],
        );

        list.push_rect_bordered(pop_rect, bg, [8.0; 4], Border::new(1.0, border_color));

        let hideable = self.hideable_columns();
        for (idx, &phys_i) in hideable.iter().enumerate() {
            let Some(item_rect) = self.popover_item_rect(idx) else {
                continue;
            };
            let is_hover = self.popover_hovered_index == Some(idx);
            if is_hover {
                list.push_rect(item_rect, hover_bg, [4.0; 4]);
            }

            let check_rect = Rect::new(
                Point::new(
                    item_rect.x() + 4.0,
                    item_rect.y() + (item_rect.size.height - POPOVER_CHECK_SIZE) / 2.0,
                ),
                Size::new(POPOVER_CHECK_SIZE, POPOVER_CHECK_SIZE),
            );
            let checked = self.is_col_visible(phys_i);
            let check_border = if checked { primary } else { border_color };
            let check_fill = if checked { primary } else { Color::TRANSPARENT };
            list.push_rect_bordered(
                check_rect,
                check_fill,
                [3.0; 4],
                Border::new(1.5, check_border),
            );
            if checked {
                list.push_text_aligned(
                    MI_CHECK,
                    check_rect,
                    Color::WHITE,
                    POPOVER_CHECK_SIZE - 2.0,
                    TextAlign::CENTER,
                    TextDecoration::None,
                    700,
                );
            }

            let label_rect = Rect::new(
                Point::new(
                    check_rect.x() + check_rect.size.width + POPOVER_GAP_AFTER_CHECK,
                    item_rect.y(),
                ),
                Size::new(
                    (item_rect.size.width
                        - (check_rect.size.width + POPOVER_GAP_AFTER_CHECK + 4.0))
                        .max(0.0),
                    item_rect.size.height,
                ),
            );
            list.push_text_aligned(
                &self.columns[phys_i].header,
                label_rect,
                fg,
                13.0,
                TextAlign::LEFT | TextAlign::VCENTER,
                TextDecoration::None,
                500,
            );
        }
    }

    /// Перенос столбца: подсветка переносимого столбца, черта на месте
    /// вставки во всю высоту таблицы и «призрак» заголовка под курсором.
    fn draw_column_drag(&self, list: &mut DisplayList) {
        let Some(press) = self.header_press.filter(|p| p.dragging) else {
            return;
        };
        let Some(col) = self.columns.get(press.col) else {
            return;
        };
        let bg = self
            .mss
            .background_color
            .unwrap_or_else(crate::theme_fallback::fallback_surface);
        let fg = self
            .mss
            .color
            .unwrap_or_else(crate::theme_fallback::fallback_fg);
        let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));
        let header_bg = self.header_bg_custom.unwrap_or_else(|| bg.darken(0.04));
        let header_fg = self.header_color_custom.unwrap_or(fg);
        let w = self.column_widths.get(press.col).copied().unwrap_or(0.0);

        if let Some((src_x, src_w)) = self.col_x_screen(press.col) {
            list.push_rect(
                Rect::new(
                    Point::new(src_x, self.bounds.y()),
                    Size::new(src_w, self.bounds.size.height),
                ),
                primary.with_alpha(0.08),
                [0.0; 4],
            );
        }

        let slot = self.column_drop_slot(press.x);
        let line_x = self.bounds.x() - self.scroll_offset_x
            + self
                .visible_columns()
                .take(slot)
                .map(|i| self.column_widths.get(i).copied().unwrap_or(0.0))
                .sum::<f32>();
        let line_x = line_x.clamp(
            self.bounds.x(),
            self.bounds.x() + self.bounds.size.width - 2.0,
        );
        list.push_rect(
            Rect::new(
                Point::new(line_x - 1.0, self.bounds.y()),
                Size::new(2.0, self.bounds.size.height),
            ),
            primary,
            [1.0; 4],
        );

        let ghost = Rect::new(
            Point::new(press.x - press.grab_dx, self.bounds.y() + 2.0),
            Size::new(w, self.header_height - 4.0),
        );
        list.push_rect(
            Rect::new(Point::new(ghost.x() + 2.0, ghost.y() + 3.0), ghost.size),
            Color::from_hex("#000000").with_alpha(0.16),
            [6.0; 4],
        );
        list.push_rect_bordered(
            ghost,
            header_bg.with_alpha(0.96),
            [6.0; 4],
            Border::new(1.0, primary),
        );
        let h_font_size = self.header_font_size;
        let text_rect = Rect::new(
            Point::new(
                ghost.x() + self.header_padding,
                self.bounds.y() + (self.header_height - h_font_size) / 2.0,
            ),
            Size::new((w - self.header_padding * 2.0).max(0.0), h_font_size + 2.0),
        );
        list.push_clip(ghost);
        list.push_text_singleline(
            &col.header,
            text_rect,
            header_fg,
            h_font_size,
            col.align.to_text_align(),
            600,
        );
        list.pop_clip();
    }
}

impl Element for TableViewElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(tv) = widget.as_any().downcast_ref::<TableView>() {
            let mut data_changed = false;
            let columns_changed = self.columns.len() != tv.columns.len()
                || self
                    .columns
                    .iter()
                    .zip(tv.columns.iter())
                    .any(|(a, b)| a.header != b.header);
            self.columns = tv.columns.clone();

            if columns_changed {
                // Кэш строк собран под прежний набор колонок: значения в нём
                // лежат по старым индексам, и после смены набора показывали бы
                // данные не из тех столбцов.
                self.row_cache.clear();
                self.cache_range = 0..0;
                self.column_visibility.resize(self.columns.len(), true);
                if let Some(ref state) = self.column_visibility_state {
                    if let Ok(g) = state.lock() {
                        if g.len() == self.columns.len() {
                            self.column_visibility = g.clone();
                        }
                    }
                }
                self.user_col_widths.resize(self.columns.len(), None);
            }

            match &tv.data {
                TableDataSource::Eager(rows) => {
                    if let TableDataSource::Eager(old_rows) = &self.data {
                        data_changed = old_rows != rows;
                    } else {
                        data_changed = true;
                    }
                    if data_changed {
                        self.data = TableDataSource::Eager(rows.clone());
                        self.row_cache.clear();
                        self.cache_range = 0..0;
                    }
                }
                TableDataSource::Virtual {
                    row_count,
                    row_builder,
                } => {
                    let old_count = self.row_count();
                    // новый источник строк при том же их числе (данные пересчитаны: адреса после ребейза,
                    // переименование) — кэш устарел; тот же Arc — данные прежние
                    let same_source = matches!(&self.data, TableDataSource::Virtual { row_builder: old, .. } if Arc::ptr_eq(old, row_builder));
                    self.data = TableDataSource::Virtual {
                        row_count: *row_count,
                        row_builder: row_builder.clone(),
                    };
                    if *row_count != old_count || !same_source {
                        data_changed = true;
                        self.row_cache.clear();
                        self.cache_range = 0..0;
                    }
                }
            }
            self.sortable = tv.sortable;
            self.row_height = tv.row_height;
            self.header_height = tv.header_height;
            self.striped = tv.striped;
            self.buffer_size = tv.buffer_size;
            self.on_sort = tv.on_sort.clone();
            self.on_row_click = tv.on_row_click.clone();
            self.on_selection_change = tv.on_selection_change.clone();
            self.on_cell_select = tv.on_cell_select.clone();
            self.on_cell_edit = tv.on_cell_edit.clone();
            self.on_row_double_click = tv.on_row_double_click.clone();
            self.on_cell_double_click = tv.on_cell_double_click.clone();
            self.on_column_resize = tv.on_column_resize.clone();
            self.column_visibility_state = tv.column_visibility_state.clone();
            self.on_column_visibility_change = tv.on_column_visibility_change.clone();
            let old_visibility = self.column_visibility.clone();
            if let Some(ref state) = self.column_visibility_state {
                if let Ok(g) = state.lock() {
                    if g.len() == self.columns.len() {
                        self.column_visibility = g.clone();
                    }
                }
            }
            if old_visibility != self.column_visibility {
                // Скрытая колонка могла не считаться в row_builder — после
                // её включения кэш содержал бы пустые ячейки до ближайшей
                // прокрутки.
                self.row_cache.clear();
                self.cache_range = 0..0;
                self.needs_child_rebuild = self.compositional;
            }
            self.reorderable_columns = tv.reorderable_columns;
            self.on_header_filter = tv.on_header_filter.clone();
            // Пока идёт ввод, свой буфер главнее: значение приложения
            // догоняет его через on_change.
            if self.header_filter_edit.is_none() || self.on_header_filter.is_none() {
                self.header_filters = tv.header_filter_values.clone();
                if self.on_header_filter.is_none() {
                    self.header_filter_edit = None;
                }
            }
            self.on_column_reorder = tv.on_column_reorder.clone();
            self.column_order_state = tv.column_order_state.clone();
            // Без общего состояния порядок живёт в самом элементе: столбцы,
            // переставленные мышью, не возвращаются на место при пересборке.
            let wanted = self
                .column_order_state
                .as_ref()
                .and_then(|s| s.lock().ok().map(|g| g.clone()))
                .unwrap_or_else(|| self.column_order.clone());
            let order = normalize_column_order(&wanted, self.columns.len());
            if order != self.column_order {
                self.column_order = order;
                self.needs_child_rebuild = self.compositional;
            }
            if self.header_press.map_or(false, |p| {
                p.col >= self.columns.len() || !self.reorderable_columns
            }) {
                self.header_press = None;
            }
            self.selected_rows = tv.selected_rows.clone();
            self.emphasized_rows = tv.emphasized_rows.clone();
            self.row_tints = tv.row_tints.clone();
            self.cell_cursor = tv.cell_cursor;
            self.text_selection = tv.text_selection;
            self.context_actions = tv.context_actions.clone();
            self.on_context_action = tv.on_context_action.clone();
            self.on_visible_rows = tv.on_visible_rows.clone();
            if !self.cell_cursor {
                self.cursor_cell = None;
            }
            if !self.text_selection {
                self.text_sel = None;
                self.text_selecting = false;
                self.context_menu = None;
            }
            self.width = tv.width;
            self.height = tv.height;
            self.compositional = tv
                .columns
                .iter()
                .any(|c| c.cell_renderer.is_some() || c.cell_renderer_with_row.is_some());
            if (self.compositional && data_changed) || columns_changed {
                self.needs_child_rebuild = true;
            }
            if let Some(v) = tv.custom_header_bg {
                self.header_bg_custom = Some(v);
            }
            if let Some(v) = tv.custom_header_color {
                self.header_color_custom = Some(v);
            }
            if let Some(v) = tv.custom_header_font_size {
                self.header_font_size = v;
            }
            if let Some(v) = tv.custom_cell_font_size {
                self.cell_font_size = v;
            }
            if let Some(v) = tv.custom_cell_padding {
                self.cell_padding = v;
            }
            if let Some(v) = tv.custom_cell_min_width {
                self.cell_min_width = v;
            }
            if let Some(v) = tv.custom_cell_max_width {
                self.cell_max_width = v;
            }
            if let Some(v) = tv.custom_row_hover_bg {
                self.row_hover_bg = Some(v);
            }
            if let Some(v) = tv.custom_row_selected_bg {
                self.row_selected_bg = Some(v);
            }
            if let Some(v) = tv.custom_row_padding {
                self.row_padding = v;
            }
            self.compute_column_widths(self.bounds.size.width);
            if data_changed || columns_changed {
                self.refresh_sorted_indices();
            }
            self.adopt_scroll_state(tv.scroll_state.clone());
            self.ensure_cached_for_viewport();
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let w = self
            .width
            .map(|d| d.resolve(constraints.max_width))
            .unwrap_or(constraints.max_width)
            .min(constraints.max_width);
        let h = self
            .height
            .map(|d| d.resolve(constraints.max_height))
            .unwrap_or(constraints.max_height)
            .min(constraints.max_height);
        let h = if h.is_infinite() { 300.0 } else { h };
        self.bounds = Rect::new(Point::zero(), Size::new(w, h));
        let old_widths = self.column_widths.clone();
        self.compute_column_widths(w);
        if self.compositional && self.column_widths != old_widths {
            self.needs_child_rebuild = true;
        }
        // Не даём горизонтальной прокрутке выйти за предел при изменении
        // размеров окна или скрытии колонок.
        let max_x = self.max_scroll_x();
        if self.scroll_offset_x > max_x {
            self.scroll_offset_x = max_x;
        }
        self.ensure_cached_for_viewport();
        Size::new(w, h)
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        self.report_visible_rows();
        let bg = self
            .mss
            .background_color
            .unwrap_or_else(crate::theme_fallback::fallback_surface);
        let border_color = self
            .mss
            .border_color
            .unwrap_or_else(crate::theme_fallback::fallback_divider);
        let fg = self
            .mss
            .color
            .unwrap_or_else(crate::theme_fallback::fallback_fg);
        let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));
        let radius_ref = self.bounds.size.width.min(self.bounds.size.height);
        let radii = self.mss.border_radius_resolved(radius_ref, 8.0);

        list.push_rect_bordered(self.bounds, bg, radii, Border::new(1.0, border_color));
        list.push_clip(self.bounds);
        self.draw_header(list);

        if self.compositional {
            let body = self.body_rect();
            list.push_clip(body);
            let ty = -self.scroll_offset;
            list.push_transform(Transform::translation(0.0, ty));

            let spacer_offset = if self.comp_visible_first > 0 { 1 } else { 0 };
            for (i, &(row_y, row_h)) in self.row_bounds.iter().enumerate().skip(spacer_offset) {
                let vis_row = (i - spacer_offset) + self.comp_visible_first;
                if vis_row >= self.row_count() {
                    break;
                }
                let bottom_spacer_count = if self.comp_visible_last < self.row_count() {
                    1
                } else {
                    0
                };
                if i >= self.row_bounds.len() - bottom_spacer_count {
                    break;
                }

                let phys_row = self.physical_row(vis_row);
                let is_hovered = self.hovered_row == Some(phys_row);
                let is_selected = self.selected_rows.contains(&phys_row);

                let row_bg = if is_selected {
                    self.row_selected_bg
                        .unwrap_or_else(|| primary.with_alpha(0.15))
                } else if is_hovered {
                    self.row_hover_bg.unwrap_or_else(|| bg.darken(0.08))
                } else if self.emphasized_rows.contains(&phys_row) {
                    primary.with_alpha(0.08)
                } else if let Some(t) = self.row_tints.get(&phys_row) {
                    bg.lerp(t, 0.16)
                } else if self.striped && vis_row % 2 == 1 {
                    self.row_striped_bg.unwrap_or_else(|| bg.darken(0.015))
                } else {
                    continue;
                };

                let row_rect = Rect::new(
                    Point::new(self.bounds.x(), row_y),
                    Size::new(self.bounds.size.width, row_h),
                );
                list.push_rect(row_rect, row_bg, [0.0; 4]);
            }

            for (i, &(row_y, row_h)) in self.row_bounds.iter().enumerate().skip(spacer_offset) {
                let vis_row = (i - spacer_offset) + self.comp_visible_first;
                if vis_row >= self.row_count() {
                    break;
                }
                let bottom_spacer_count = if self.comp_visible_last < self.row_count() {
                    1
                } else {
                    0
                };
                if i >= self.row_bounds.len() - bottom_spacer_count {
                    break;
                }

                let hb = Rect::new(
                    Point::new(self.bounds.x(), row_y + row_h - 1.0),
                    Size::new(self.bounds.size.width, 1.0),
                );
                list.push_rect(hb, border_color.with_alpha(self.grid_alpha), [0.0; 4]);

                let visible: Vec<usize> = self.visible_columns().collect();
                let mut cx = self.bounds.x() - self.scroll_offset_x;
                let last_vis_pos = visible.len().saturating_sub(1);
                for (vis_pos, phys_j) in visible.iter().copied().enumerate() {
                    let w = self.column_widths.get(phys_j).copied().unwrap_or(0.0);
                    cx += w;
                    if vis_pos >= last_vis_pos {
                        break;
                    }
                    let vb = Rect::new(Point::new(cx - 0.5, row_y), Size::new(1.0, row_h));
                    list.push_rect(vb, border_color.with_alpha(self.grid_alpha), [0.0; 4]);
                }
            }

            // Текст обычных ячеек. В дереве виджетов их нет (см.
            // `build_children`), поэтому рисуем сами — по тем же границам
            // строк и колонок, что и сетка выше.
            let cp = self.cell_padding;
            let cfs = self.cell_font_size;
            let rp = self.row_padding;
            let bottom_spacer_count = if self.comp_visible_last < self.row_count() {
                1
            } else {
                0
            };
            for (i, &(row_y, row_h)) in self.row_bounds.iter().enumerate().skip(spacer_offset) {
                let vis_row = (i - spacer_offset) + self.comp_visible_first;
                if vis_row >= self.row_count() {
                    break;
                }
                if i >= self.row_bounds.len() - bottom_spacer_count {
                    break;
                }
                let phys_row = self.physical_row(vis_row);
                let Some(row_data) = self.get_physical_row(phys_row) else {
                    continue;
                };

                let mut cell_x = self.bounds.x() - self.scroll_offset_x + rp[0];
                for phys_col in self.visible_columns() {
                    let col_w = self.column_widths.get(phys_col).copied().unwrap_or(0.0);
                    let Some(col) = self.columns.get(phys_col) else {
                        continue;
                    };
                    if col.cell_renderer.is_some() || col.cell_renderer_with_row.is_some() {
                        cell_x += col_w;
                        continue;
                    }
                    let editing = self
                        .edit_state
                        .as_ref()
                        .map(|e| e.row == phys_row && e.col == phys_col)
                        .unwrap_or(false);
                    let buf_text;
                    let text = if editing {
                        buf_text = self
                            .edit_state
                            .as_ref()
                            .map(|e| format!("{}|", e.buffer))
                            .unwrap_or_default();
                        buf_text.as_str()
                    } else {
                        row_data.get(phys_col).map(|s| s.as_str()).unwrap_or("")
                    };
                    if !text.is_empty() && col_w > 0.0 {
                        let avail_w = (col_w - cp * 2.0).max(0.0);
                        let cell_rect = Rect::new(
                            Point::new(
                                cell_x + cp,
                                row_y + rp[1] + (row_h - rp[1] - rp[3] - cfs) / 2.0,
                            ),
                            Size::new(avail_w, cfs + 2.0),
                        );
                        // Длинный текст переносится по словам и вылезает за
                        // строку — подрезаем его по клетке. Оценка ширины
                        // грубая (точный обмер стоит дороже самой отрисовки),
                        // лишний clip у пограничных ячеек безвреден, а на
                        // коротких значениях его нет вовсе — иначе батчинг
                        // ломался бы на каждой ячейке.
                        let may_wrap = text.chars().count() as f32 * cfs * 0.55 > avail_w;
                        if may_wrap {
                            list.push_clip(Rect::new(
                                Point::new(cell_x, row_y),
                                Size::new(col_w, row_h),
                            ));
                        }
                        self.draw_text_selection(list, phys_row, phys_col, text, cell_rect.y());
                        list.push_text_singleline(
                            text,
                            cell_rect,
                            fg,
                            cfs,
                            col.align.to_text_align(),
                            self.row_weight(phys_row),
                        );
                        if may_wrap {
                            list.pop_clip();
                        }
                    }
                    cell_x += col_w;
                }
            }

            if let Some((phys_r, c)) = self.cursor_cell.filter(|_| self.cell_cursor) {
                let vis_r = self.visible_row(phys_r);
                if vis_r >= self.comp_visible_first && vis_r < self.comp_visible_last {
                    let local = vis_r - self.comp_visible_first + spacer_offset;
                    if let Some((row_y, row_h)) = self.row_bounds.get(local).copied() {
                        let mut cx = self.bounds.x() - self.scroll_offset_x;
                        for phys_j in self.visible_columns() {
                            let w = self.column_widths.get(phys_j).copied().unwrap_or(0.0);
                            if phys_j == c {
                                let rect = Rect::new(Point::new(cx, row_y), Size::new(w, row_h));
                                list.push_rect_bordered(
                                    rect,
                                    primary.with_alpha(0.10),
                                    [2.0; 4],
                                    Border::new(2.0, primary),
                                );
                                break;
                            }
                            cx += w;
                        }
                    }
                }
            }
            list.pop_transform();
            list.push_transform(Transform::translation(-self.scroll_offset_x, ty));
            return;
        }

        let body = self.body_rect();
        list.push_clip(body);

        let viewport_top = self.scroll_offset;
        let viewport_bottom = viewport_top + body.size.height;
        let count = self.row_count();
        let vis_first = (viewport_top / self.row_height) as usize;
        let vis_last = ((viewport_bottom / self.row_height) as usize + 1).min(count);
        let render_first = vis_first.saturating_sub(self.buffer_size);
        let render_last = (vis_last + self.buffer_size).min(count);

        let visible_cols: Vec<usize> = self.visible_columns().collect();
        let last_vis_pos = visible_cols.len().saturating_sub(1);
        for vis_row in render_first..render_last {
            let phys_row = self.physical_row(vis_row);
            let y = body.y() + (vis_row as f32 * self.row_height) - self.scroll_offset;
            let row_rect = Rect::new(
                Point::new(self.bounds.x(), y),
                Size::new(self.bounds.size.width, self.row_height),
            );

            let is_selected = self.selected_rows.contains(&phys_row);
            let is_hovered = self.hovered_row == Some(phys_row);
            let row_bg = if is_selected {
                self.row_selected_bg
                    .unwrap_or_else(|| primary.with_alpha(0.15))
            } else if is_hovered {
                self.row_hover_bg.unwrap_or_else(|| bg.darken(0.08))
            } else if self.emphasized_rows.contains(&phys_row) {
                primary.with_alpha(0.08)
            } else if let Some(t) = self.row_tints.get(&phys_row) {
                bg.lerp(t, 0.16)
            } else if self.striped && vis_row % 2 == 1 {
                self.row_striped_bg.unwrap_or_else(|| bg.darken(0.015))
            } else {
                Color::TRANSPARENT
            };
            if row_bg != Color::TRANSPARENT {
                list.push_rect(row_rect, row_bg, [0.0; 4]);
            }

            let rb = Rect::new(
                Point::new(self.bounds.x(), y + self.row_height - 1.0),
                Size::new(self.bounds.size.width, 1.0),
            );
            list.push_rect(rb, border_color.with_alpha(self.grid_alpha), [0.0; 4]);

            let mut vx = self.bounds.x() - self.scroll_offset_x;
            for (vis_pos, phys_j) in visible_cols.iter().copied().enumerate() {
                let w = self.column_widths.get(phys_j).copied().unwrap_or(0.0);
                vx += w;
                if vis_pos >= last_vis_pos {
                    break;
                }
                let vb = Rect::new(Point::new(vx - 0.5, y), Size::new(1.0, self.row_height));
                list.push_rect(vb, border_color.with_alpha(self.grid_alpha), [0.0; 4]);
            }

            let cp = self.cell_padding;
            let cfs = self.cell_font_size;
            let rp = self.row_padding;
            if let Some(row_data) = self.get_visible_row(vis_row) {
                let mut cell_x = self.bounds.x() - self.scroll_offset_x + rp[0];
                for phys_col in visible_cols.iter().copied() {
                    let col_w = self.column_widths.get(phys_col).copied().unwrap_or(0.0);
                    let editing = self
                        .edit_state
                        .as_ref()
                        .map(|e| e.row == phys_row && e.col == phys_col)
                        .unwrap_or(false);
                    let cell_cursor_here =
                        self.cell_cursor && self.cursor_cell == Some((phys_row, phys_col));
                    if cell_cursor_here || editing {
                        let cell_bg_rect =
                            Rect::new(Point::new(cell_x, y), Size::new(col_w, self.row_height));
                        let (fill, border_w) = if editing {
                            (bg, 2.0)
                        } else {
                            (primary.with_alpha(0.10), 2.0)
                        };
                        list.push_rect_bordered(
                            cell_bg_rect,
                            fill,
                            [2.0; 4],
                            Border::new(border_w, primary),
                        );
                    }
                    let fallback = row_data.get(phys_col).map(|s| s.as_str()).unwrap_or("");
                    let buf_text;
                    let text = if editing {
                        buf_text = self
                            .edit_state
                            .as_ref()
                            .map(|e| format!("{}|", e.buffer))
                            .unwrap_or_default();
                        buf_text.as_str()
                    } else {
                        fallback
                    };
                    let cell_rect = Rect::new(
                        Point::new(
                            cell_x + cp,
                            y + rp[1] + (self.row_height - rp[1] - rp[3] - cfs) / 2.0,
                        ),
                        Size::new((col_w - cp * 2.0).max(0.0), cfs + 2.0),
                    );
                    let align = self
                        .columns
                        .get(phys_col)
                        .map(|c| c.align)
                        .unwrap_or_default();
                    if !text.is_empty() && col_w > 0.0 {
                        list.push_clip(Rect::new(
                            Point::new(cell_x, y),
                            Size::new(col_w, self.row_height),
                        ));
                        self.draw_text_selection(list, phys_row, phys_col, text, cell_rect.y());
                        list.push_text_singleline(
                            text,
                            cell_rect,
                            fg,
                            cfs,
                            align.to_text_align(),
                            self.row_weight(phys_row),
                        );
                        list.pop_clip();
                    }
                    cell_x += col_w;
                }
            }
        }

        self.draw_scrollbar(list);
        self.draw_h_scrollbar(list);
        list.pop_clip();
        self.draw_column_drag(list);
        list.pop_clip();
        list.push_rect_bordered(
            self.bounds,
            Color::TRANSPARENT,
            radii,
            Border::new(1.0, border_color),
        );
        if self.popover_open {
            self.draw_popover(list);
        }
        if self.context_menu.is_some() {
            self.draw_context_menu(list);
        }
        self.draw_header_tip(list);
    }

    fn post_build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        if !self.compositional {
            return;
        }
        let border_color = self
            .mss
            .border_color
            .unwrap_or_else(crate::theme_fallback::fallback_divider);
        let radius_ref = self.bounds.size.width.min(self.bounds.size.height);
        let radii = self.mss.border_radius_resolved(radius_ref, 8.0);
        list.pop_transform();
        list.pop_clip();
        list.push_clip(self.bounds);
        self.draw_scrollbar(list);
        self.draw_h_scrollbar(list);
        list.pop_clip();
        self.draw_column_drag(list);
        list.pop_clip();
        list.push_rect_bordered(
            self.bounds,
            Color::TRANSPARENT,
            radii,
            Border::new(1.0, border_color),
        );
        if self.popover_open {
            self.draw_popover(list);
        }
        if self.context_menu.is_some() {
            self.draw_context_menu(list);
        }
        self.draw_header_tip(list);
    }

    /// Инерция прокрутки и затухание скроллбара.
    fn wants_animate_tick(&self) -> bool {
        self.velocity.abs() > 0.5
            || self.scrollbar_fader.opacity > 0.0
            || self
                .header_tip
                .is_some_and(|(_, _, wait)| wait < HEADER_TIP_DELAY_SECS)
    }

    /// Пока идёт ввод фильтра в заголовке — кадры для мигания каретки.
    fn needs_repaint(&self) -> bool {
        self.header_filter_edit.is_some()
    }

    fn animate(&mut self, dt: Duration) -> bool {
        let mut needs_repaint = false;
        if self.header_filter_edit.is_some() {
            let before = (self.hf_blink * 2.0) as u32;
            self.hf_blink += dt.as_secs_f32();
            if (self.hf_blink * 2.0) as u32 != before {
                self.mark_dirty(DirtyFlags::RENDER);
            }
            // Мигание каретки держит анимацию, пока идёт ввод.
            needs_repaint = true;
        }
        if let Some((col, x, wait)) = self.header_tip {
            if wait < HEADER_TIP_DELAY_SECS {
                let next = wait + dt.as_secs_f32();
                self.header_tip = Some((col, x, next));
                if next >= HEADER_TIP_DELAY_SECS {
                    needs_repaint = true;
                }
            }
        }
        if self.velocity.abs() > 0.5 {
            self.velocity *= 0.92f32.powf(dt.as_secs_f32() * 60.0);
            let new_offset = (self.scroll_offset + self.velocity * dt.as_secs_f32())
                .clamp(0.0, self.max_scroll());
            self.set_scroll_offset(new_offset);
            if self.velocity.abs() < 0.5 {
                self.velocity = 0.0;
            }
            if !self.compositional {
                self.ensure_cached_for_viewport();
            }
            self.scrollbar_fader.flash();
            needs_repaint = true;
        }
        let style = self.compose_scrollbar_style();
        self.scrollbar_fader.dragging = self.scrollbar_dragging;
        self.scrollbar_fader.hovered = self.scrollbar_hovered || self.scrollbar_fader.hovered;
        if self.scrollbar_fader.tick(dt.as_secs_f32(), &style) {
            needs_repaint = true;
        }
        needs_repaint
    }

    /// Щелчок по названию столбца с быстрым фильтром — ввод текста, ему
    /// нужен фокус клавиатуры.
    fn keyboard_focus_hit(&self, point: Point) -> bool {
        if self.on_header_filter.is_none()
            || point.y < self.bounds.y()
            || point.y >= self.bounds.y() + self.header_height
        {
            return false;
        }
        if self
            .settings_button_rect()
            .is_some_and(|r| r.contains(point))
            || self.hit_resize_handle(point).is_some()
        {
            return false;
        }
        self.col_at_x(point.x)
            .is_some_and(|col| !self.header_sort_icon_hit(col, point.x))
    }

    fn scrollbar_hit(&self, event: &Event) -> bool {
        match event {
            Event::MouseDown {
                button: MouseButton::Left,
                position,
            } => {
                self.scrollbar_rects()
                    .is_some_and(|(track, _)| track.contains(*position))
                    || self
                        .h_scrollbar_rects()
                        .is_some_and(|(track, _)| track.contains(*position))
            }
            _ => false,
        }
    }

    /// Граница колонки в заголовке: палец меняет ширину, а не листает таблицу.
    fn drags_with_touch(&self, pos: Point) -> bool {
        self.hit_resize_handle(pos).is_some()
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        match event {
            Event::MouseMove(pos) => {
                if self.context_menu.is_some() {
                    let hit = self.context_menu_hit_test(*pos);
                    if let Some(menu) = self.context_menu.as_mut() {
                        if menu.hovered != hit {
                            menu.hovered = hit;
                            ctx.request_paint();
                        }
                    }
                    if hit.is_some() {
                        ctx.set_cursor(CursorIcon::Pointer);
                        return EventResult::Handled;
                    }
                }

                // Протягивание выделения текста ведём даже за краем ячейки:
                // курсор ушёл вбок — выделение доходит до конца строки.
                if self.text_selecting {
                    if let Some(sel) = self.text_sel {
                        if let Some(byte) = self.byte_in_cell(sel.row, sel.col, pos.x) {
                            if byte != sel.head {
                                self.text_sel = Some(CellTextSelection { head: byte, ..sel });
                                ctx.request_paint();
                            }
                        }
                    }
                    ctx.set_cursor(CursorIcon::Text);
                    return EventResult::Handled;
                }

                if let Some(mut press) = self.header_press {
                    press.x = pos.x;
                    if !press.dragging && (pos.x - press.start_x).abs() >= COLUMN_DRAG_THRESHOLD {
                        press.dragging = true;
                    }
                    self.header_press = Some(press);
                    if press.dragging {
                        // У края таблица, которая сама прокручивается вбок,
                        // подвигается навстречу — иначе столбец не донести
                        // до скрытой за краем позиции.
                        if self.max_scroll_x() > 0.0 {
                            let body = self.body_rect();
                            if pos.x < body.x() + COLUMN_DRAG_EDGE {
                                self.set_scroll_offset_x(self.scroll_offset_x - 16.0);
                            } else if pos.x > body.x() + body.size.width - COLUMN_DRAG_EDGE {
                                self.set_scroll_offset_x(self.scroll_offset_x + 16.0);
                            }
                        }
                        ctx.set_cursor(CursorIcon::Grabbing);
                        ctx.request_paint();
                    }
                    return EventResult::Handled;
                }

                if self.popover_open {
                    let new_idx = self.popover_hit_test(*pos);
                    if new_idx != self.popover_hovered_index {
                        self.popover_hovered_index = new_idx;
                        ctx.request_paint();
                    }
                    if new_idx.is_some() {
                        ctx.set_cursor(CursorIcon::Pointer);
                        return EventResult::Handled;
                    }
                }

                if let Some(rs) = self.resize_state {
                    let delta = pos.x - rs.start_x;
                    let col = &self.columns[rs.col];
                    let min_w = col.min_width.max(self.cell_min_width);
                    let max_w = col.max_width.min(self.cell_max_width);
                    let new_w = (rs.start_width + delta).clamp(min_w, max_w);
                    if self.user_col_widths.len() != self.columns.len() {
                        self.user_col_widths.resize(self.columns.len(), None);
                    }
                    self.user_col_widths[rs.col] = Some(new_w);
                    self.persist_column_widths();
                    self.dirty_flags |= DirtyFlags::LAYOUT | DirtyFlags::RENDER;
                    self.needs_child_rebuild = self.compositional;
                    ctx.set_cursor(CursorIcon::ColResize);
                    ctx.request_paint();
                    return EventResult::Handled;
                }

                if let Some(_col) = self.hit_resize_handle(*pos) {
                    ctx.set_cursor(CursorIcon::ColResize);
                    return EventResult::Handled;
                }

                if self.h_scrollbar_dragging {
                    let body = self.body_rect();
                    let content_w = self.total_columns_width();
                    let thumb_w = (body.size.width / content_w * body.size.width).max(20.0);
                    let max_x = self.max_scroll_x();
                    let rel = pos.x - body.x() - self.h_scrollbar_drag_offset;
                    let ratio = rel / (body.size.width - thumb_w).max(1.0);
                    self.set_scroll_offset_x((ratio * max_x).clamp(0.0, max_x));
                    ctx.request_paint();
                    return EventResult::Handled;
                }

                if self.scrollbar_dragging {
                    let body = self.body_rect();
                    let thumb_h =
                        (body.size.height / self.content_height() * body.size.height).max(20.0);
                    let max_s = self.max_scroll();
                    let relative_y = pos.y - body.y() - self.scrollbar_drag_offset;
                    let ratio = relative_y / (body.size.height - thumb_h);
                    self.set_scroll_offset((ratio * max_s).clamp(0.0, max_s));
                    self.velocity = 0.0;
                    if self.compositional {
                        self.check_comp_rebuild();
                    } else {
                        self.ensure_cached_for_viewport();
                    }
                    ctx.set_cursor(CursorIcon::Default);
                    ctx.request_paint();
                    return EventResult::Handled;
                }

                if !self.bounds.contains(*pos) {
                    let changed = self.hovered_row.is_some()
                        || self.scrollbar_hovered
                        || self.hovered_header_col.is_some()
                        || self.settings_button_hovered;
                    self.hovered_row = None;
                    self.scrollbar_hovered = false;
                    self.hovered_header_col = None;
                    self.settings_button_hovered = false;
                    self.header_tip = None;
                    if changed {
                        ctx.request_paint();
                    }
                    return EventResult::Ignored;
                }

                if pos.y < self.bounds.y() + self.header_height {
                    let mut painted = false;
                    let tip_col = self
                        .col_at_x(pos.x)
                        .filter(|i| self.columns.get(*i).is_some_and(|c| c.tooltip.is_some()));
                    match (tip_col, self.header_tip) {
                        (Some(col), Some((was, _, wait))) if was == col => {
                            self.header_tip = Some((col, pos.x, wait));
                        }
                        (Some(col), _) => {
                            painted |= self.header_tip_shown();
                            self.header_tip = Some((col, pos.x, 0.0));
                        }
                        (None, _) => {
                            painted |= self.header_tip_shown();
                            self.header_tip = None;
                        }
                    }
                    let new_btn_hover = self
                        .settings_button_rect()
                        .map_or(false, |r| r.contains(*pos));
                    if new_btn_hover != self.settings_button_hovered {
                        self.settings_button_hovered = new_btn_hover;
                        painted = true;
                    }
                    let new_header_hover = if !new_btn_hover {
                        self.col_at_x(pos.x).filter(|i| {
                            self.sortable && self.columns.get(*i).map_or(false, |c| c.sortable)
                        })
                    } else {
                        None
                    };
                    if new_header_hover != self.hovered_header_col {
                        self.hovered_header_col = new_header_hover;
                        painted = true;
                    }
                    let sortable_hover = new_header_hover.is_some();
                    if new_btn_hover || sortable_hover {
                        ctx.set_cursor(CursorIcon::Pointer);
                    }
                    let body_was = self.hovered_row.is_some() || self.scrollbar_hovered;
                    self.hovered_row = None;
                    self.scrollbar_hovered = false;
                    if body_was {
                        painted = true;
                    }
                    if painted {
                        ctx.request_paint();
                    }
                    return EventResult::Handled;
                }

                if self.header_tip.take().is_some() {
                    ctx.request_paint();
                }
                if self.hovered_header_col.is_some() || self.settings_button_hovered {
                    self.hovered_header_col = None;
                    self.settings_button_hovered = false;
                    ctx.request_paint();
                }

                let sb_hovered = self
                    .scrollbar_rects()
                    .map_or(false, |(track, _)| track.contains(*pos));
                if sb_hovered != self.scrollbar_hovered {
                    self.scrollbar_hovered = sb_hovered;
                    ctx.request_paint();
                }
                if sb_hovered {
                    ctx.set_cursor(CursorIcon::Default);
                    self.hovered_row = None;
                    return EventResult::Handled;
                }

                let new_hover = self.row_at_y(pos.y);
                if new_hover != self.hovered_row {
                    self.hovered_row = new_hover;
                    ctx.request_paint();
                }
                if new_hover.is_some() {
                    if self.text_selection {
                        // Текст выделяется мышью: I-beam там, где он есть,
                        // обычная стрелка на пустом месте строки.
                        if self.cell_text_hit(*pos).is_some() {
                            ctx.set_cursor(CursorIcon::Text);
                        } else {
                            ctx.set_cursor(CursorIcon::Default);
                        }
                    } else {
                        ctx.set_cursor(CursorIcon::Pointer);
                    }
                }
                EventResult::Handled
            }
            Event::MouseDown { button, position } if *button == MouseButton::Right => {
                let has_actions = !self.context_actions.is_empty();
                if (!self.text_selection && !has_actions) || !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                if position.y < self.bounds.y() + self.header_height {
                    return EventResult::Ignored;
                }
                let Some(phys_row) = self.row_at_y(position.y) else {
                    return EventResult::Ignored;
                };
                let col = self.col_at_x(position.x).unwrap_or(0);
                // Меню относится к ячейке под курсором: щелчок вне текущего
                // выделения переносит его туда, внутри — сохраняет.
                let keep = self
                    .text_sel
                    .map(|sel| sel.row == phys_row && sel.col == col && !sel.is_empty())
                    .unwrap_or(false);
                if !keep {
                    self.text_sel = None;
                }
                self.text_selecting = false;
                self.focused = true;
                // Пункты приложения работают с выделенными строками, поэтому
                // щелчок по строке вне выделения переносит выделение на неё —
                // как в проводнике.
                if has_actions && !self.selected_rows.contains(&phys_row) {
                    self.selected_rows = vec![phys_row];
                    if let Some(ref cb) = self.on_selection_change {
                        if let Ok(mut f) = cb.lock() {
                            f(self.selected_rows.clone());
                        }
                    }
                }
                self.context_menu = Some(CellContextMenu {
                    origin: *position,
                    row: phys_row,
                    col,
                    hovered: None,
                });
                ctx.request_paint();
                EventResult::Handled
            }
            Event::MouseDown { button, position } if *button == MouseButton::Left => {
                if self.context_menu.is_some() {
                    if let Some(idx) = self.context_menu_hit_test(*position) {
                        self.run_context_menu_item(idx, ctx);
                        return EventResult::Handled;
                    }
                    self.context_menu = None;
                    ctx.request_paint();
                }

                if self.popover_open {
                    if let Some(idx) = self.popover_hit_test(*position) {
                        let hideable = self.hideable_columns();
                        if let Some(&phys_i) = hideable.get(idx) {
                            let current = self.is_col_visible(phys_i);
                            let new_visible = !current;
                            if self.column_visibility.len() != self.columns.len() {
                                self.column_visibility.resize(self.columns.len(), true);
                            }
                            self.column_visibility[phys_i] = new_visible;
                            self.persist_column_visibility();
                            if let Some(ref cb) = self.on_column_visibility_change {
                                if let Ok(mut f) = cb.lock() {
                                    f(phys_i, new_visible);
                                }
                            }
                            self.compute_column_widths(self.bounds.size.width);
                            self.needs_child_rebuild = self.compositional;
                            self.dirty_flags |= DirtyFlags::LAYOUT | DirtyFlags::RENDER;
                            ctx.request_paint();
                            return EventResult::Handled;
                        }
                    }
                    let inside = self.popover_rect().map_or(false, |r| r.contains(*position));
                    let on_button = self
                        .settings_button_rect()
                        .map_or(false, |r| r.contains(*position));
                    if !inside && !on_button {
                        self.popover_open = false;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }

                if let Some(btn) = self.settings_button_rect() {
                    if btn.contains(*position) {
                        self.popover_open = !self.popover_open;
                        self.popover_hovered_index = None;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                if let Some(col) = self.hit_resize_handle(*position) {
                    let cur_w = self.column_widths.get(col).copied().unwrap_or(0.0);
                    self.resize_state = Some(ColumnResizeState {
                        col,
                        start_x: position.x,
                        start_width: cur_w,
                    });
                    ctx.set_cursor(CursorIcon::ColResize);
                    return EventResult::Handled;
                }

                // Щелчок по полю, где идёт ввод, ставит каретку под мышь.
                if let Some(ed) = self.header_filter_edit {
                    if position.y < self.bounds.y() + self.header_height
                        && self.col_at_x(position.x) == Some(ed)
                        && !self.header_sort_icon_hit(ed, position.x)
                    {
                        self.hf_cursor = self.hf_cursor_at(ed, position.x);
                        self.hf_sel.clear();
                        self.hf_blink = 0.0;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }
                // Щелчок мимо заголовка (или по другому столбцу) заканчивает
                // ввод фильтра; текст остаётся.
                if self.header_filter_edit.is_some() {
                    self.end_header_filter(ctx);
                    ctx.request_paint();
                }
                if position.y < self.bounds.y() + self.header_height {
                    if let Some(col_idx) = self.col_at_x(position.x) {
                        let filter_click = self.on_header_filter.is_some()
                            && !self.header_sort_icon_hit(col_idx, position.x);
                        if self.reorderable_columns {
                            // Щелчок это или перенос, станет ясно по движению
                            // мыши, поэтому сортировка ждёт отпускания кнопки.
                            let left = self
                                .col_x_screen(col_idx)
                                .map(|(x, _)| x)
                                .unwrap_or(position.x);
                            self.header_press = Some(HeaderPress {
                                col: col_idx,
                                start_x: position.x,
                                x: position.x,
                                grab_dx: position.x - left,
                                dragging: false,
                                filter: filter_click,
                            });
                            return EventResult::Handled;
                        }
                        if filter_click {
                            self.begin_header_filter(col_idx, ctx);
                            ctx.request_paint();
                            return EventResult::Handled;
                        }
                        if self.toggle_sort(col_idx) {
                            ctx.request_paint();
                            return EventResult::Handled;
                        }
                    }
                }

                if let Some((track, thumb)) = self.h_scrollbar_rects() {
                    if thumb.contains(*position) {
                        self.h_scrollbar_dragging = true;
                        self.h_scrollbar_drag_offset = position.x - thumb.x();
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                    if track.contains(*position) {
                        let body = self.body_rect();
                        let thumb_w = thumb.size.width;
                        let max_x = self.max_scroll_x();
                        let rel = position.x - body.x() - thumb_w / 2.0;
                        let ratio = rel / (body.size.width - thumb_w).max(1.0);
                        self.set_scroll_offset_x((ratio * max_x).clamp(0.0, max_x));
                        self.h_scrollbar_dragging = true;
                        self.h_scrollbar_drag_offset = thumb_w / 2.0;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                if let Some((track, thumb)) = self.scrollbar_rects() {
                    if thumb.contains(*position) {
                        self.scrollbar_dragging = true;
                        self.scrollbar_drag_offset = position.y - thumb.y();
                        self.velocity = 0.0;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                    if track.contains(*position) {
                        let body = self.body_rect();
                        let thumb_h = thumb.size.height;
                        let max_s = self.max_scroll();
                        let relative_y = position.y - body.y() - thumb_h / 2.0;
                        let ratio = relative_y / (body.size.height - thumb_h);
                        self.set_scroll_offset((ratio * max_s).clamp(0.0, max_s));
                        self.velocity = 0.0;
                        self.scrollbar_dragging = true;
                        self.scrollbar_drag_offset = thumb_h / 2.0;
                        if self.compositional {
                            self.check_comp_rebuild();
                        } else {
                            self.ensure_cached_for_viewport();
                        }
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                if let Some(phys_row) = self.row_at_y(position.y) {
                    let col_idx = self.col_at_x(position.x);
                    if let Some(ci) = col_idx {
                        let new_cursor = Some((phys_row, ci));
                        if new_cursor != self.cursor_cell {
                            if self.cell_cursor {
                                self.cursor_cell = new_cursor;
                            }
                            if let Some(ref cb) = self.on_cell_select {
                                if let Ok(mut f) = cb.lock() {
                                    f(phys_row, ci);
                                }
                            }
                        }
                    }
                    if self.text_selection {
                        // Клик по тексту ставит каретку и начинает выделение;
                        // клик мимо текста снимает прежнее.
                        match self.cell_text_hit(*position) {
                            Some((row, col, byte)) => {
                                self.text_sel = Some(CellTextSelection {
                                    row,
                                    col,
                                    anchor: byte,
                                    head: byte,
                                });
                                self.text_selecting = true;
                            }
                            None => {
                                self.text_sel = None;
                                self.text_selecting = false;
                            }
                        }
                    }
                    self.focused = true;
                    // Ctrl добавляет строку к выбору, Shift выбирает
                    // промежуток от предыдущей — так ведут себя списки
                    // везде, и без этого нельзя править группу записей.
                    if ctx.modifiers.ctrl {
                        if let Some(pos) = self.selected_rows.iter().position(|&r| r == phys_row) {
                            self.selected_rows.remove(pos);
                        } else {
                            self.selected_rows.push(phys_row);
                        }
                    } else if ctx.modifiers.shift && !self.selected_rows.is_empty() {
                        let anchor = *self.selected_rows.last().unwrap();
                        let (from, to) = if anchor <= phys_row {
                            (anchor, phys_row)
                        } else {
                            (phys_row, anchor)
                        };
                        for row in from..=to {
                            if !self.selected_rows.contains(&row) {
                                self.selected_rows.push(row);
                            }
                        }
                    } else if let Some(pos) = self.selected_rows.iter().position(|&r| r == phys_row)
                    {
                        self.kb_anchor = Some(phys_row);
                        if self.selected_rows.len() == 1 {
                            self.selected_rows.remove(pos);
                        } else {
                            self.selected_rows = vec![phys_row];
                        }
                    } else {
                        self.selected_rows = vec![phys_row];
                        self.kb_anchor = Some(phys_row);
                    }
                    if let Some(ref cb) = self.on_selection_change {
                        if let Ok(mut f) = cb.lock() {
                            f(self.selected_rows.clone());
                        }
                    }
                    if let Some(ref cb) = self.on_row_click {
                        if let Ok(mut f) = cb.lock() {
                            f(phys_row);
                        }
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::KeyDown(Key::C) if self.text_selection && self.focused && ctx.modifiers.ctrl => {
                match self.copy_payload() {
                    Some(text) => {
                        ctx.copy_to_clipboard(&text);
                        EventResult::Handled
                    }
                    None => EventResult::Ignored,
                }
            }
            Event::KeyDown(Key::Escape) if self.context_menu.is_some() => {
                self.context_menu = None;
                ctx.request_paint();
                EventResult::Handled
            }
            // Поле фильтра в заголовке — раньше навигации таблицы: иначе
            // Ctrl+C/X/V и стрелки уходили таблице, а не тексту фильтра.
            Event::KeyDown(key) if self.header_filter_edit.is_some() => {
                self.handle_header_filter_key(*key, ctx)
            }
            Event::CharInput(ch) if self.header_filter_edit.is_some() => {
                if !ch.is_control() && !(ctx.modifiers.ctrl || ctx.modifiers.meta) {
                    self.header_filter_char(*ch);
                    ctx.request_paint();
                }
                EventResult::Handled
            }
            Event::KeyDown(key)
                if (self.keyboard_nav || self.editable || self.popover_open)
                    && (self.focused || self.popover_open) =>
            {
                self.handle_key_nav(*key, ctx)
            }
            Event::KeyDown(key) if self.focused && self.edit_state.is_none() => {
                self.handle_row_keys(*key, ctx)
            }
            Event::CharInput(ch) if self.edit_state.is_some() => {
                if !ch.is_control() {
                    if let Some(ref mut e) = self.edit_state {
                        e.buffer.push(*ch);
                    }
                    ctx.request_paint();
                }
                EventResult::Handled
            }
            Event::DoubleClick { button, position } if *button == MouseButton::Left => {
                if self.bounds.contains(*position) {
                    if let (Some(row), Some(col)) =
                        (self.row_at_y(position.y), self.col_at_x(position.x))
                    {
                        self.focused = true;
                        self.cursor_cell = Some((row, col));
                        if let Some(ref cb) = self.on_cell_double_click {
                            if let Ok(mut f) = cb.lock() {
                                f(row, col);
                            }
                        }
                        if let Some(ref cb) = self.on_row_double_click {
                            if let Ok(mut f) = cb.lock() {
                                f(row);
                            }
                        }
                        if self.editable {
                            self.begin_edit(row, col);
                        }
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }
                EventResult::Ignored
            }
            Event::FocusLost => {
                self.focused = false;
                self.end_header_filter(ctx);
                if self.edit_state.is_some() {
                    self.commit_edit();
                }
                if self.popover_open {
                    self.popover_open = false;
                }
                ctx.request_paint();
                EventResult::Ignored
            }
            Event::MouseUp { button, .. } if *button == MouseButton::Left => {
                if self.text_selecting {
                    self.text_selecting = false;
                }
                if let Some(press) = self.header_press.take() {
                    if press.dragging {
                        let slot = self.column_drop_slot(press.x);
                        self.move_column(press.col, slot);
                    } else if press.filter {
                        self.begin_header_filter(press.col, ctx);
                    } else {
                        self.toggle_sort(press.col);
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                if let Some(rs) = self.resize_state.take() {
                    let new_w = self
                        .user_col_widths
                        .get(rs.col)
                        .and_then(|w| *w)
                        .unwrap_or(rs.start_width);
                    if let Some(ref cb) = self.on_column_resize {
                        if let Ok(mut f) = cb.lock() {
                            f(rs.col, new_w);
                        }
                    }
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                if self.scrollbar_dragging {
                    self.scrollbar_dragging = false;
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                if self.h_scrollbar_dragging {
                    self.h_scrollbar_dragging = false;
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::MouseWheel {
                delta,
                delta_x,
                position,
            } => {
                if !self.bounds.contains(*position) {
                    return EventResult::Ignored;
                }
                let body = self.body_rect();
                if position.y < body.y() {
                    return EventResult::Ignored;
                }

                // Горизонтальная прокрутка: собственная дельта тачпада/колеса,
                // либо вертикальная дельта с зажатым Shift (обычная мышь).
                let max_x = self.max_scroll_x();
                let h_delta = if delta_x.abs() > 0.01 {
                    *delta_x
                } else if ctx.modifiers.shift {
                    *delta
                } else {
                    0.0
                };
                if max_x > 0.0 && h_delta.abs() > 0.01 {
                    let new_x = (self.scroll_offset_x - h_delta).clamp(0.0, max_x);
                    if (new_x - self.scroll_offset_x).abs() > 0.01 {
                        self.scroll_offset_x = new_x;
                        self.scrollbar_fader.flash();
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                let new_offset = (self.scroll_offset - delta).clamp(0.0, self.max_scroll());
                if (new_offset - self.scroll_offset).abs() > 0.01 {
                    self.set_scroll_offset(new_offset);
                    self.velocity = 0.0;
                    if self.compositional {
                        self.check_comp_rebuild();
                    } else {
                        self.ensure_cached_for_viewport();
                    }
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
    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
    fn mount(&mut self, tree: &mut ElementTree) {
        self.text_measure = tree.text_measure.clone();
    }

    fn layout_hint(&self) -> LayoutHint {
        if self.compositional {
            LayoutHint::Scroll {
                left: 0.0,
                top: self.header_height,
                right: 0.0,
                bottom: 0.0,
                unbounded_width: false,
                unbounded_height: true,
            }
        } else {
            LayoutHint::Center
        }
    }

    fn clip_content(&self) -> bool {
        false
    }

    fn scroll_offset(&self) -> Point {
        if self.compositional {
            Point::new(self.scroll_offset_x, self.scroll_offset)
        } else {
            Point::zero()
        }
    }

    fn set_content_size(&mut self, size: Size) {
        if self.compositional {
            self.actual_content_height = size.height;
        }
    }

    fn manages_own_children(&self) -> bool {
        self.compositional
    }
    fn needs_rebuild(&self) -> bool {
        self.compositional && self.needs_child_rebuild
    }

    fn build_children(&self) -> Vec<Box<dyn Widget>> {
        if !self.compositional {
            return Vec::new();
        }

        /// Схлопывает подряд идущие «обычные» колонки в одну распорку —
        /// место под текст, который рисуется мимо дерева виджетов.
        fn push_gap(row: &mut crate::widgets::containers::Row, px: &mut f32, flex: &mut f32) {
            if *px > 0.0 {
                let spacer = crate::widgets::containers::DecoratedBox::new()
                    .style("width", crate::mss::StyleValue::px(*px));
                row.children.push(Box::new(spacer));
                *px = 0.0;
            }
            if *flex > 0.0 {
                let spacer = crate::widgets::containers::DecoratedBox::new()
                    .style("flex-grow", crate::mss::StyleValue::Number(*flex));
                row.children.push(Box::new(spacer));
                *flex = 0.0;
            }
        }

        let count = self.row_count();
        let (virt_first, virt_last) = self.comp_visible_range();
        let mut column = crate::widgets::containers::Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch);

        let cp = self.cell_padding;
        let rp = self.row_padding;

        if virt_first > 0 {
            let top_h = virt_first as f32 * self.row_height;
            let spacer = crate::widgets::containers::DecoratedBox::new()
                .style("height", crate::mss::StyleValue::px(top_h));
            column.children.push(Box::new(spacer));
        }

        for vis_row in virt_first..virt_last.min(count) {
            let phys_row = self.physical_row(vis_row);
            let fallback_row;
            let row_data: Option<&Vec<String>> = match self.get_physical_row(phys_row) {
                Some(data) => Some(data),
                None => match &self.data {
                    TableDataSource::Virtual { row_builder, .. } => {
                        fallback_row = row_builder(phys_row);
                        Some(&fallback_row)
                    }
                    TableDataSource::Eager(_) => None,
                },
            };
            let mut row = crate::widgets::containers::Row::new()
                .gap(0.0)
                .cross_axis_alignment(CrossAxisAlignment::Center);

            // Виджеты строятся только для колонок с кастомным рендерером.
            // Обычные текстовые ячейки рисуются напрямую в display list
            // (см. `build_display_list`) — при десятках колонок разница
            // принципиальная: два виджета на строку вместо сотен, которые
            // пришлось бы пересобирать и переразмечать на каждый
            // прокрученный ряд.
            let mut pending_px = 0.0f32;
            let mut pending_flex = 0.0f32;

            for col_idx in self.visible_columns() {
                let col = &self.columns[col_idx];
                let computed_w = self.column_widths.get(col_idx).copied();

                let has_renderer =
                    col.cell_renderer.is_some() || col.cell_renderer_with_row.is_some();
                if !has_renderer {
                    match computed_w {
                        Some(w) => pending_px += w,
                        None => match col.width {
                            ColumnWidth::Flex(flex) => pending_flex += flex,
                            ColumnWidth::Fixed(w) => pending_px += w.max(col.min_width),
                        },
                    }
                    continue;
                }

                push_gap(&mut row, &mut pending_px, &mut pending_flex);

                let cell_text = row_data
                    .and_then(|r| r.get(col_idx))
                    .map(|s| s.as_str())
                    .unwrap_or("");

                let cross_align = match col.align {
                    ColumnAlign::Left => CrossAxisAlignment::Start,
                    ColumnAlign::Center => CrossAxisAlignment::Center,
                    ColumnAlign::Right => CrossAxisAlignment::End,
                };

                let cell_content: Box<dyn Widget> = {
                    let mut wrapper =
                        crate::widgets::containers::Column::new().cross_axis_alignment(cross_align);
                    if let Some(ref renderer) = col.cell_renderer_with_row {
                        let row_slice: &[String] = row_data.map(|v| v.as_slice()).unwrap_or(&[]);
                        wrapper.children.push(renderer(phys_row, row_slice));
                    } else if let Some(ref renderer) = col.cell_renderer {
                        wrapper.children.push(renderer(phys_row, cell_text));
                    }
                    Box::new(crate::widgets::containers::Padding::symmetric(cp, 4.0).child(wrapper))
                };

                let mut cell = crate::widgets::containers::DecoratedBox::new();
                cell.clip = true;
                cell.child = Some(cell_content);
                let cell = match computed_w {
                    Some(w) => cell.style("width", crate::mss::StyleValue::px(w)),
                    None => match col.width {
                        ColumnWidth::Flex(flex) => {
                            cell.style("flex-grow", crate::mss::StyleValue::Number(flex))
                        }
                        ColumnWidth::Fixed(w) => {
                            cell.style("width", crate::mss::StyleValue::px(w.max(col.min_width)))
                        }
                    },
                };
                row.children.push(Box::new(cell));
            }
            push_gap(&mut row, &mut pending_px, &mut pending_flex);

            let row_widget: Box<dyn Widget> =
                if rp[0] > 0.0 || rp[1] > 0.0 || rp[2] > 0.0 || rp[3] > 0.0 {
                    Box::new(
                        crate::widgets::containers::Padding::only(rp[0], rp[1], rp[2], rp[3])
                            .child(row),
                    )
                } else {
                    Box::new(row)
                };
            let mut row_container = crate::widgets::containers::DecoratedBox::new();
            row_container.child = Some(row_widget);
            // Разделитель строки рисует сама таблица — цветом сетки с
            // `grid-alpha`. Рамка у контейнера строки давала вторую линию
            // поверх, причём чёрную: цвет из inline-стиля до неё не доходил.
            let row_container =
                row_container.style("height", crate::mss::StyleValue::px(self.row_height));
            column.children.push(Box::new(row_container));
        }

        let virt_last_actual = virt_last.min(count);
        if virt_last_actual < count {
            let bottom_h = (count - virt_last_actual) as f32 * self.row_height;
            let spacer = crate::widgets::containers::DecoratedBox::new()
                .style("height", crate::mss::StyleValue::px(bottom_h));
            column.children.push(Box::new(spacer));
        }

        vec![Box::new(column)]
    }

    fn clear_rebuild(&mut self) {
        self.needs_child_rebuild = false;
        let (f, l) = self.comp_visible_range();
        self.comp_visible_first = f;
        self.comp_visible_last = l;
    }

    fn set_row_bounds(&mut self, bounds: Vec<(f32, f32)>) {
        self.row_bounds = bounds;
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }
    fn element_type_name(&self) -> &str {
        "TableView"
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
        let old_color = self.mss.color;
        let old_border = self.mss.border_color;
        let old_bg = self.mss.background_color;
        self.mss.apply(style);
        if let Some(w) = style.width() {
            self.width = Some(w);
        }
        if let Some(h) = style.height() {
            self.height = Some(h);
        }

        if let Some(v) = style.get("header-bg").and_then(|v| v.as_color()) {
            self.header_bg_custom = Some(mss_color_to_core(v));
        }
        for (key, slot) in [
            ("--popup-background", &mut self.popup_bg),
            ("--popup-color", &mut self.popup_fg),
            ("--popup-border", &mut self.popup_border),
            ("--popup-hover-background", &mut self.popup_hover_bg),
        ] {
            if let Some(v) = style.get(key).and_then(|v| v.as_color()) {
                *slot = Some(mss_color_to_core(v));
            }
        }
        if let Some(v) = style.get("header-color").and_then(|v| v.as_color()) {
            self.header_color_custom = Some(mss_color_to_core(v));
        }
        if let Some(v) = style.get("header-font-size").and_then(|v| v.as_px()) {
            self.header_font_size = v;
        }
        if let Some(v) = style.get("header-padding").and_then(|v| v.as_px()) {
            self.header_padding = v;
        }
        if let Some(v) = style.get("row-hover-bg").and_then(|v| v.as_color()) {
            self.row_hover_bg = Some(mss_color_to_core(v));
        }
        if let Some(v) = style.get("row-selected-bg").and_then(|v| v.as_color()) {
            self.row_selected_bg = Some(mss_color_to_core(v));
        }
        if let Some(v) = style.get("row-striped-bg").and_then(|v| v.as_color()) {
            self.row_striped_bg = Some(mss_color_to_core(v));
        }
        if let Some(v) = style.get("row-padding").and_then(|v| v.as_px()) {
            self.row_padding = [v; 4];
        }
        if let Some(v) = style.get("row-padding-left").and_then(|v| v.as_px()) {
            self.row_padding[0] = v;
        }
        if let Some(v) = style.get("row-padding-top").and_then(|v| v.as_px()) {
            self.row_padding[1] = v;
        }
        if let Some(v) = style.get("row-padding-right").and_then(|v| v.as_px()) {
            self.row_padding[2] = v;
        }
        if let Some(v) = style.get("row-padding-bottom").and_then(|v| v.as_px()) {
            self.row_padding[3] = v;
        }
        if let Some(v) = style.get("cell-font-size").and_then(|v| v.as_px()) {
            self.cell_font_size = v;
        }
        if let Some(v) = style.get("cell-padding").and_then(|v| v.as_px()) {
            self.cell_padding = v;
        }
        if let Some(v) = style.get("cell-min-width").and_then(|v| v.as_px()) {
            self.cell_min_width = v;
        }
        if let Some(v) = style.get("cell-max-width").and_then(|v| v.as_px()) {
            self.cell_max_width = v;
        }
        if let Some(v) = style.get("grid-alpha").and_then(|v| v.as_px()) {
            self.grid_alpha = v.clamp(0.0, 1.0);
        }

        let col_count = self.columns.len();
        self.col_widths = vec![None; col_count];
        self.col_min_widths = vec![None; col_count];
        self.col_max_widths = vec![None; col_count];
        for i in 0..col_count {
            if let Some(v) = style
                .get(&format!("col-{}-width", i))
                .and_then(|v| v.as_dimension())
            {
                self.col_widths[i] = Some(v);
            }
            if let Some(v) = style
                .get(&format!("col-{}-min-width", i))
                .and_then(|v| v.as_dimension())
            {
                self.col_min_widths[i] = Some(v);
            }
            if let Some(v) = style
                .get(&format!("col-{}-max-width", i))
                .and_then(|v| v.as_dimension())
            {
                self.col_max_widths[i] = Some(v);
            }
            if let Some(v) = style
                .get(&format!("col-{}-align", i))
                .and_then(|v| v.as_string())
            {
                self.columns[i].align = match v {
                    "center" => ColumnAlign::Center,
                    "right" => ColumnAlign::Right,
                    _ => ColumnAlign::Left,
                };
            }
        }

        if self.compositional
            && (!self.mss_applied
                || self.mss.color != old_color
                || self.mss.border_color != old_border
                || self.mss.background_color != old_bg)
        {
            self.needs_child_rebuild = true;
            self.mss_applied = true;
        }
        self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::ListBox,
            state: crate::a11y::NodeState::default(),
            properties: crate::a11y::NodeProperties {
                label: Some(format!("Table with {} rows", self.row_count())),
                ..Default::default()
            },
        })
    }
}

impl StyledElement for TableViewElement {
    fn apply_style(&mut self, style: &ComputedStyle) {
        if let Some(w) = style.width() {
            self.width = Some(w);
        }
        if let Some(h) = style.height() {
            self.height = Some(h);
        }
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
    use super::super::{TableColumn, TableContextAction, TableView};
    use super::TableViewElement;
    use crate::core::types::RectExt;
    use crate::core::Point;
    use crate::input::{Event, MouseButton};
    use crate::render::DrawCommand;
    use crate::testing::TestHarness;
    use crate::widget::Widget;
    use std::sync::{Arc, Mutex};

    fn sample_table() -> TableView {
        TableView::new(
            vec![TableColumn::new("A"), TableColumn::new("B")],
            vec![
                vec!["a1".to_string(), "b1".to_string()],
                vec!["a2".to_string(), "b2".to_string()],
            ],
        )
        .row_height(20.0)
        .header_height(20.0)
    }

    /// Строки таблицы: клик по строке 0 приходится на y=30, по строке 1 — на y=50.
    fn click(h: &mut TestHarness, row: usize, ctrl: bool, shift: bool) {
        h.tree.modifiers = crate::input::Modifiers {
            ctrl,
            shift,
            alt: false,
            meta: false,
        };
        let y = 30.0 + row as f32 * 20.0;
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(50.0, y),
        });
    }

    fn three_rows() -> TableView {
        TableView::new(
            vec![TableColumn::new("A")],
            (0..3).map(|n| vec![format!("строка {n}")]).collect(),
        )
        .row_height(20.0)
        .header_height(20.0)
    }

    /// Нажать заголовок в `from_x`, протащить до `to_x` и отпустить.
    fn drag_header(h: &mut TestHarness, from_x: f32, to_x: f32) {
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(from_x, 10.0),
        });
        h.send_event(&Event::MouseMove(Point::new(to_x, 10.0)));
        h.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: Point::new(to_x, 10.0),
        });
    }

    #[test]
    fn normalize_column_order_fills_gaps_and_drops_junk() {
        assert_eq!(super::normalize_column_order(&[], 3), vec![0, 1, 2]);
        assert_eq!(
            super::normalize_column_order(&[2, 2, 7, 0], 3),
            vec![2, 0, 1]
        );
    }

    #[test]
    fn dragging_header_reorders_columns() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let cells = Arc::new(Mutex::new(Vec::<(usize, usize)>::new()));
        let cell_sink = cells.clone();
        let table = sample_table()
            .reorderable_columns(true)
            .on_column_reorder(move |order| sink.lock().unwrap().push(order))
            .on_cell_select(move |r, c| cell_sink.lock().unwrap().push((r, c)));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        // Две колонки по 180px (40px справа — под кнопку настройки):
        // A переносится за середину B.
        drag_header(&mut h, 50.0, 300.0);
        assert_eq!(*seen.lock().unwrap(), vec![vec![1, 0]]);

        // Слева теперь B: щелчок по первой ячейке приходится на столбец 1.
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(50.0, 30.0),
        });
        assert_eq!(*cells.lock().unwrap(), vec![(0, 1)]);
    }

    #[test]
    fn header_click_without_drag_still_sorts() {
        let sorts = Arc::new(Mutex::new(Vec::<usize>::new()));
        let sink = sorts.clone();
        let reorders = Arc::new(Mutex::new(0usize));
        let reorder_sink = reorders.clone();
        let table = sample_table()
            .reorderable_columns(true)
            .on_sort(move |col, _| sink.lock().unwrap().push(col))
            .on_column_reorder(move |_| *reorder_sink.lock().unwrap() += 1);
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        // Сдвиг меньше порога — это щелчок, а не перенос.
        drag_header(&mut h, 200.0, 202.0);
        assert_eq!(*sorts.lock().unwrap(), vec![1]);
        assert_eq!(*reorders.lock().unwrap(), 0);
    }

    #[test]
    fn column_order_state_keeps_hidden_columns_in_place() {
        let order = Arc::new(crate::core::sync::Mutex::new(vec![2, 1, 0]));
        let visibility = Arc::new(crate::core::sync::Mutex::new(vec![true, false, true]));
        let cells = Arc::new(Mutex::new(Vec::<(usize, usize)>::new()));
        let cell_sink = cells.clone();
        let table = TableView::new(
            vec![
                TableColumn::fixed("A", 120.0).hideable(false),
                TableColumn::fixed("B", 120.0).hideable(false),
                TableColumn::fixed("C", 120.0).hideable(false),
            ],
            vec![vec!["a".into(), "b".into(), "c".into()]],
        )
        .row_height(20.0)
        .header_height(20.0)
        .column_order_state(order.clone())
        .column_visibility_state(visibility)
        .reorderable_columns(true)
        .on_cell_select(move |r, c| cell_sink.lock().unwrap().push((r, c)));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        // Видны C (0..120) и A (120..240), скрытая B между ними не занимает места.
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(50.0, 30.0),
        });
        assert_eq!(*cells.lock().unwrap(), vec![(0, 2)]);

        // A в самое начало: скрытая B остаётся сразу за C.
        drag_header(&mut h, 180.0, 10.0);
        assert_eq!(*order.lock().unwrap(), vec![0, 2, 1]);
    }

    #[test]
    fn plain_click_selects_one_row() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = three_rows().on_selection_change(move |rows| {
            sink.lock().unwrap().push(rows);
        });
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        click(&mut h, 2, false, false);
        // Обычный клик заменяет выбор, а не копит его.
        assert_eq!(*seen.lock().unwrap(), vec![vec![0], vec![2]]);
    }

    #[test]
    fn ctrl_click_adds_and_removes_rows() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = three_rows().on_selection_change(move |rows| {
            sink.lock().unwrap().push(rows);
        });
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        click(&mut h, 2, true, false);
        click(&mut h, 0, true, false);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], vec![0]);
        assert_eq!(seen[1], vec![0, 2], "Ctrl должен добавлять строку");
        assert_eq!(seen[2], vec![2], "повторный Ctrl снимает выбор со строки");
    }

    #[test]
    fn shift_click_selects_a_range() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = three_rows().on_selection_change(move |rows| {
            sink.lock().unwrap().push(rows);
        });
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        click(&mut h, 2, false, true);
        let seen = seen.lock().unwrap();
        assert_eq!(seen[1], vec![0, 1, 2], "Shift должен выбрать промежуток");
    }

    #[test]
    fn double_click_fires_row_callback() {
        let hits = Arc::new(Mutex::new(Vec::<usize>::new()));
        let sink = hits.clone();
        let table = sample_table().on_row_double_click(move |row| {
            sink.lock().unwrap().push(row);
        });

        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);
        let pos = Point::new(50.0, 50.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: pos,
        });
        h.send_event(&Event::DoubleClick {
            button: MouseButton::Left,
            position: pos,
        });

        assert_eq!(*hits.lock().unwrap(), vec![1]);
    }

    #[test]
    fn double_click_fires_cell_callback_with_column() {
        let hits = Arc::new(Mutex::new(Vec::<(usize, usize)>::new()));
        let sink = hits.clone();
        let table = sample_table().on_cell_double_click(move |row, col| {
            sink.lock().unwrap().push((row, col));
        });

        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);
        let pos = Point::new(300.0, 30.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: pos,
        });
        h.send_event(&Event::DoubleClick {
            button: MouseButton::Left,
            position: pos,
        });

        assert_eq!(*hits.lock().unwrap(), vec![(0, 1)]);
    }

    #[test]
    fn double_click_reaches_table_with_custom_cell_widgets() {
        let hits = Arc::new(Mutex::new(Vec::<usize>::new()));
        let sink = hits.clone();
        let columns = vec![
            TableColumn::new("A").cell_renderer(|_, text| {
                Box::new(crate::widgets::Text::new(text)) as Box<dyn crate::widget::Widget>
            }),
            TableColumn::new("B"),
        ];
        let table = TableView::new(
            columns,
            vec![
                vec!["a1".to_string(), "b1".to_string()],
                vec!["a2".to_string(), "b2".to_string()],
            ],
        )
        .row_height(20.0)
        .header_height(20.0)
        .on_row_double_click(move |row| {
            sink.lock().unwrap().push(row);
        });

        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);
        h.rebuild();
        h.layout(400.0, 200.0);
        let pos = Point::new(50.0, 30.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: pos,
        });
        h.send_event(&Event::DoubleClick {
            button: MouseButton::Left,
            position: pos,
        });

        assert_eq!(*hits.lock().unwrap(), vec![0]);
    }

    #[test]
    fn double_click_on_header_does_not_fire_row_callback() {
        let hits = Arc::new(Mutex::new(Vec::<usize>::new()));
        let sink = hits.clone();
        let table = sample_table().on_row_double_click(move |row| {
            sink.lock().unwrap().push(row);
        });

        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);
        let pos = Point::new(50.0, 10.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: pos,
        });
        h.send_event(&Event::DoubleClick {
            button: MouseButton::Left,
            position: pos,
        });

        assert!(hits.lock().unwrap().is_empty());
    }
    #[test]
    fn horizontal_wheel_scrolls_wide_table() {
        // Таблица шире области: три фиксированные колонки по 300px в окне 400px.
        let table = TableView::new(
            vec![
                TableColumn::fixed("A", 300.0),
                TableColumn::fixed("B", 300.0),
                TableColumn::fixed("C", 300.0),
            ],
            vec![vec!["a".into(), "b".into(), "c".into()]],
        )
        .row_height(20.0)
        .header_height(20.0);

        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        // Прокрутка вправо (delta_x < 0 сдвигает содержимое влево, offset растёт).
        h.send_event(&Event::MouseWheel {
            delta: 0.0,
            delta_x: -120.0,
            position: Point::new(200.0, 100.0),
        });

        // 900px контента в 400px окне → max_scroll_x = 500; сместились на 120.
        let root = h.root_id;
        let el = h
            .tree
            .get_mut(root)
            .unwrap()
            .as_any_mut()
            .unwrap()
            .downcast_ref::<TableViewElement>()
            .unwrap();
        assert!(
            el.scroll_offset_x > 0.0,
            "горизонтальная прокрутка не сработала: {}",
            el.scroll_offset_x
        );
        assert!(el.scroll_offset_x <= el.max_scroll_x() + 0.01);
    }

    #[test]
    fn header_tooltip_shows_after_hover_delay() {
        let table = TableView::new(
            vec![TableColumn::fixed("A", 100.0).tooltip("зелёный — есть архив")],
            vec![vec!["a".into()]],
        )
        .row_height(20.0)
        .header_height(20.0);
        let mut h = TestHarness::new(Box::new(table));
        h.layout(300.0, 200.0);
        let tip_drawn = |h: &mut TestHarness| {
            h.paint().commands().into_iter().any(|c| {
                matches!(c, DrawCommand::Text { ref text, .. } if text.as_str() == "зелёный — есть архив")
            })
        };
        h.send_event(&Event::MouseMove(Point::new(30.0, 10.0)));
        assert!(!tip_drawn(&mut h), "сразу подсказки нет");
        h.animate(std::time::Duration::from_millis(500));
        assert!(tip_drawn(&mut h));
        h.send_event(&Event::MouseMove(Point::new(30.0, 100.0)));
        assert!(!tip_drawn(&mut h), "ушли с заголовка — подсказка скрыта");
    }

    #[test]
    fn enter_opens_the_selected_row_like_double_click() {
        let opened = Arc::new(Mutex::new(Vec::<usize>::new()));
        let sink = opened.clone();
        let table = TableView::new(
            vec![TableColumn::fixed("A", 100.0)],
            vec![vec!["a".into()], vec!["b".into()]],
        )
        .row_height(20.0)
        .header_height(20.0)
        .on_selection_change(|_| {})
        .on_row_double_click(move |row| sink.lock().unwrap().push(row));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(300.0, 200.0);
        let at = Point::new(30.0, 50.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: at,
        });
        h.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: at,
        });
        h.send_event(&Event::KeyDown(crate::input::Key::Enter));
        assert_eq!(*opened.lock().unwrap(), vec![1]);
    }

    /// Таблица с фильтром в заголовке и навигацией с клавиатуры; последнее
    /// значение фильтра — в `seen`.
    fn filter_table(seen: Arc<Mutex<String>>) -> TestHarness {
        let table = TableView::new(
            vec![TableColumn::fixed("A", 150.0), TableColumn::fixed("B", 150.0)],
            vec![vec!["a".into(), "b".into()]],
        )
        .row_height(20.0)
        .header_height(20.0)
        .keyboard_nav(true)
        .header_filter(vec![], move |_, t| *seen.lock().unwrap() = t);
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);
        h
    }

    fn key(h: &mut TestHarness, k: crate::input::Key, ctrl: bool, shift: bool) {
        h.tree.modifiers = crate::input::Modifiers {
            ctrl,
            shift,
            alt: false,
            meta: false,
        };
        h.send_event(&Event::KeyDown(k));
        h.tree.modifiers = crate::input::Modifiers::default();
    }

    #[test]
    fn header_filter_edits_like_a_text_field() {
        use crate::input::Key;
        let seen = Arc::new(Mutex::new(String::new()));
        let mut h = filter_table(seen.clone());
        // Щелчок по названию столбца A — ввод фильтра.
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(30.0, 10.0),
        });
        for ch in "абв".chars() {
            h.send_event(&Event::CharInput(ch));
        }
        assert_eq!(*seen.lock().unwrap(), "абв");
        // Стрелки двигают каретку (а не выделение строк таблицы): вставка в середину.
        key(&mut h, Key::Left, false, false);
        key(&mut h, Key::Left, false, false);
        h.send_event(&Event::CharInput('X'));
        assert_eq!(*seen.lock().unwrap(), "аXбв");
        // Delete — символ справа от каретки, Home/End.
        key(&mut h, Key::Delete, false, false);
        assert_eq!(*seen.lock().unwrap(), "аXв");
        key(&mut h, Key::Home, false, false);
        h.send_event(&Event::CharInput('>'));
        assert_eq!(*seen.lock().unwrap(), ">аXв");
        // Shift+стрелка выделяет, ввод заменяет выделенное.
        key(&mut h, Key::End, false, false);
        key(&mut h, Key::Left, false, true);
        key(&mut h, Key::Left, false, true);
        h.send_event(&Event::CharInput('Z'));
        assert_eq!(*seen.lock().unwrap(), ">аZ");
        // Ctrl+A, Ctrl+X — всё вырезано; Ctrl с буквой символом не вводится.
        key(&mut h, Key::A, true, false);
        key(&mut h, Key::X, true, false);
        assert_eq!(*seen.lock().unwrap(), "");
        // Esc очищает и выходит, Enter оставляет текст.
        h.send_event(&Event::CharInput('q'));
        key(&mut h, Key::Enter, false, false);
        assert_eq!(*seen.lock().unwrap(), "q");
    }

    #[test]
    fn emphasized_rows_are_bold() {
        let table = TableView::new(
            vec![TableColumn::fixed("A", 100.0)],
            vec![vec!["строка".into()], vec!["Итого".into()]],
        )
        .row_height(20.0)
        .header_height(20.0)
        .emphasized_rows(vec![1]);
        let mut h = TestHarness::new(Box::new(table));
        h.layout(300.0, 200.0);
        let mut weight = |want: &str| {
            h.paint()
                .commands()
                .into_iter()
                .find_map(|c| match c {
                    DrawCommand::Text {
                        text, font_weight, ..
                    } if text.as_str() == want => Some(font_weight),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(weight("строка"), 400);
        assert_eq!(weight("Итого"), 600);
    }

    #[test]
    fn owner_can_reset_scroll_through_scroll_state() {
        let state = Arc::new(Mutex::new(0.0_f32));
        let rows: Vec<Vec<String>> = (0..200).map(|i| vec![i.to_string()]).collect();
        let table = |state: &Arc<Mutex<f32>>| {
            TableView::new(vec![TableColumn::fixed("A", 100.0)], rows.clone())
                .row_height(20.0)
                .header_height(20.0)
                .scroll_state(state.clone())
        };
        let mut h = TestHarness::new(Box::new(table(&state)));
        h.layout(400.0, 200.0);
        h.send_event(&Event::MouseWheel {
            delta: -600.0,
            delta_x: 0.0,
            position: Point::new(50.0, 100.0),
        });
        let scrolled = *state.lock().unwrap();
        assert!(scrolled > 0.0, "колесо не прокрутило таблицу");

        *state.lock().unwrap() = 0.0;
        h.update_widget(Box::new(table(&state)));
        h.layout(400.0, 200.0);
        let root = h.root_id;
        let el = h
            .tree
            .get_mut(root)
            .unwrap()
            .as_any_mut()
            .unwrap()
            .downcast_ref::<TableViewElement>()
            .unwrap();
        assert_eq!(el.scroll_offset, 0.0);
    }

    #[test]
    fn widget_cells_follow_horizontal_scroll() {
        let table = TableView::new(
            vec![
                TableColumn::fixed("A", 300.0),
                TableColumn::fixed("B", 300.0).cell_renderer(|_, _| {
                    Box::new(crate::widgets::Text::new("PROBE")) as Box<dyn Widget>
                }),
                TableColumn::fixed("C", 300.0),
            ],
            vec![vec!["a".into(), "b".into(), "c".into()]],
        )
        .row_height(30.0)
        .header_height(20.0);

        let probe_x = |h: &mut TestHarness| -> f32 {
            let mut tx = Vec::<f32>::new();
            for cmd in h.paint().commands() {
                match cmd {
                    DrawCommand::PushTransform(t) => tx.push(t.m31),
                    DrawCommand::PopTransform => {
                        tx.pop();
                    }
                    DrawCommand::Text { text, rect, .. } if text.as_str() == "PROBE" => {
                        return rect.origin.x + tx.iter().sum::<f32>();
                    }
                    _ => {}
                }
            }
            panic!("виджет-ячейка не нарисована");
        };

        let mut h = TestHarness::new(Box::new(table));
        h.layout(700.0, 200.0);
        h.rebuild();
        h.layout(700.0, 200.0);
        let before = probe_x(&mut h);

        h.send_event(&Event::MouseWheel {
            delta: 0.0,
            delta_x: -120.0,
            position: Point::new(200.0, 100.0),
        });
        h.layout(700.0, 200.0);
        let root = h.root_id;
        let offset = h
            .tree
            .get_mut(root)
            .unwrap()
            .as_any_mut()
            .unwrap()
            .downcast_ref::<TableViewElement>()
            .unwrap()
            .scroll_offset_x;
        assert!(offset > 0.0);
        let after = probe_x(&mut h);
        assert!(
            (before - after - offset).abs() < 0.5,
            "ячейка-виджет сдвинулась на {}, а таблица — на {offset}",
            before - after
        );
    }

    /// Таблица с широкой колонкой: текст ячейки заведомо начинается в
    /// известной точке, поэтому по x можно целиться в конкретные символы.
    fn text_table() -> TableView {
        TableView::new(
            vec![TableColumn::fixed("A", 300.0)],
            vec![vec!["Костанай".to_string()]],
        )
        .row_height(20.0)
        .header_height(20.0)
        .text_selection(true)
    }

    fn element(h: &mut TestHarness) -> &mut TableViewElement {
        let root = h.root_id;
        h.tree
            .get_mut(root)
            .unwrap()
            .as_any_mut()
            .unwrap()
            .downcast_mut::<TableViewElement>()
            .unwrap()
    }

    /// Правый клик по строке вне выделения переносит выделение на неё —
    /// пункты приложения работают именно с выделенными строками.
    #[test]
    fn right_click_moves_selection_to_row_under_cursor() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = three_rows()
            .context_actions(vec![TableContextAction::new("group.add", "В группу")])
            .on_selection_change(move |rows| sink.lock().unwrap().push(rows));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(50.0, 70.0),
        });

        assert_eq!(
            *seen.lock().unwrap(),
            vec![vec![0], vec![2]],
            "правый клик по невыделенной строке должен выделить её"
        );
        assert!(element(&mut h).context_menu.is_some(), "меню не открылось");
    }

    /// Правый клик по строке внутри выделения выделение сохраняет.
    #[test]
    fn right_click_keeps_multi_selection() {
        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = three_rows()
            .context_actions(vec![TableContextAction::new("group.add", "В группу")])
            .on_selection_change(move |rows| sink.lock().unwrap().push(rows));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        click(&mut h, 2, true, false);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(50.0, 30.0),
        });

        assert_eq!(
            seen.lock().unwrap().len(),
            2,
            "выделение из нескольких строк должно остаться как есть"
        );
    }

    /// Нажатие пункта приложения отдаёт его id и строку, на которой открыли
    /// меню, и закрывает меню.
    #[test]
    fn context_action_reports_id_and_row() {
        let hits = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
        let sink = hits.clone();
        let table = three_rows()
            .context_actions(vec![
                TableContextAction::new("group.add", "Добавить в группу"),
                TableContextAction::new("group.remove", "Убрать из группы").disabled(true),
            ])
            .on_context_action(move |id, row| sink.lock().unwrap().push((id.to_string(), row)));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(50.0, 50.0),
        });
        // Первые два пункта — встроенное копирование, третий — свой.
        let item = element(&mut h).context_menu_item_rect(2).unwrap();
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(item.x() + 5.0, item.y() + 5.0),
        });

        assert_eq!(*hits.lock().unwrap(), vec![("group.add".to_string(), 1)]);
        assert!(element(&mut h).context_menu.is_none(), "меню не закрылось");
    }

    /// Приложение узнаёт о видимых строках: сначала верхние, после прокрутки —
    /// другие, а повторная отрисовка без перемен молчит.
    #[test]
    fn visible_rows_are_reported_once_per_change() {
        use crate::core::{Rect, Size};
        use crate::render::DisplayList;
        use crate::widget::Element;

        let seen = Arc::new(Mutex::new(Vec::<Vec<usize>>::new()));
        let sink = seen.clone();
        let table = TableView::virtual_new(vec![TableColumn::new("A")], 10_000, |i| {
            vec![i.to_string()]
        })
        .row_height(20.0)
        .on_visible_rows(move |rows| sink.lock().unwrap().push(rows.to_vec()));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 244.0);
        let clip = Rect::new(Point::zero(), Size::new(400.0, 244.0));
        let mut list = DisplayList::new();
        element(&mut h).build_display_list(&mut list, clip);
        element(&mut h).build_display_list(&mut list, clip);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(seen.lock().unwrap()[0][0], 0);
        assert!(seen.lock().unwrap()[0].len() < 30);

        element(&mut h).scroll_offset = 100_000.0;
        element(&mut h).build_display_list(&mut list, clip);
        let last = seen.lock().unwrap().last().unwrap().clone();
        assert!(last.contains(&5000) && last.len() < 30, "{last:?}");
    }

    /// Выключенный пункт не срабатывает.
    #[test]
    fn disabled_context_action_does_nothing() {
        let hits = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = hits.clone();
        let table = three_rows()
            .context_actions(vec![
                TableContextAction::new("group.add", "Добавить в группу"),
                TableContextAction::new("group.remove", "Убрать из группы").disabled(true),
            ])
            .on_context_action(move |id, _row| sink.lock().unwrap().push(id.to_string()));
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(50.0, 50.0),
        });
        let item = element(&mut h).context_menu_item_rect(3).unwrap();
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(item.x() + 5.0, item.y() + 5.0),
        });

        assert!(hits.lock().unwrap().is_empty());
    }

    /// Без пунктов приложения меню остаётся прежним: два пункта копирования
    /// и никакого разделителя.
    #[test]
    fn builtin_menu_has_two_items() {
        let mut h = TestHarness::new(Box::new(text_table()));
        h.layout(400.0, 200.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(50.0, 30.0),
        });
        let el = element(&mut h);
        assert_eq!(el.context_menu_items().len(), 2);
        assert_eq!(el.context_menu_separator_height(), 0.0);
    }

    #[test]
    fn cell_cursor_disabled_keeps_frame_off() {
        let table = three_rows().cell_cursor(false);
        let mut h = TestHarness::new(Box::new(table));
        h.layout(400.0, 200.0);

        click(&mut h, 1, false, false);

        let el = element(&mut h);
        assert_eq!(el.cursor_cell, None, "рамка ячейки должна быть выключена");
        assert_eq!(el.selected_rows, vec![1], "строка всё равно выделяется");
    }

    #[test]
    fn cell_cursor_enabled_by_default() {
        let mut h = TestHarness::new(Box::new(three_rows()));
        h.layout(400.0, 200.0);

        click(&mut h, 1, false, false);

        assert_eq!(element(&mut h).cursor_cell, Some((1, 0)));
    }

    #[test]
    fn drag_selects_cell_text() {
        let mut h = TestHarness::new(Box::new(text_table()));
        h.layout(400.0, 200.0);

        // Текст начинается с левого края ячейки плюс cell-padding; тянем от
        // самого начала строки вправо — выделение не должно быть пустым.
        let y = 30.0;
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(14.0, y),
        });
        h.send_event(&Event::MouseMove(Point::new(200.0, y)));
        h.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: Point::new(200.0, y),
        });

        let el = element(&mut h);
        let sel = el.text_sel.expect("выделение текста не началось");
        assert_eq!((sel.row, sel.col), (0, 0));
        assert!(!sel.is_empty(), "протягивание должно выделить фрагмент");
        assert!(
            !el.text_selecting,
            "после отпускания кнопки протягивание закончено"
        );
        let text = el.selected_cell_text().expect("нет выделенного текста");
        assert!(
            "Костанай".starts_with(&text),
            "выделен фрагмент с начала строки, получено {text:?}"
        );
    }

    #[test]
    fn text_selection_off_keeps_cells_intact() {
        let mut h = TestHarness::new(Box::new(three_rows()));
        h.layout(400.0, 200.0);

        let y = 30.0;
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(14.0, y),
        });
        h.send_event(&Event::MouseMove(Point::new(200.0, y)));

        assert!(element(&mut h).text_sel.is_none());
    }

    #[test]
    fn right_click_opens_and_closes_context_menu() {
        let mut h = TestHarness::new(Box::new(text_table()));
        h.layout(400.0, 200.0);

        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(60.0, 30.0),
        });
        {
            let el = element(&mut h);
            let menu = el.context_menu.as_ref().expect("меню не открылось");
            assert_eq!(menu.row, 0);
        }

        // Щелчок по первому пункту («Копировать») закрывает меню.
        let item = element(&mut h)
            .context_menu_item_rect(0)
            .expect("нет пункта меню");
        let center = Point::new(
            item.x() + item.size.width / 2.0,
            item.y() + item.size.height / 2.0,
        );
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: center,
        });
        assert!(
            element(&mut h).context_menu.is_none(),
            "меню должно закрыться"
        );
    }

    #[test]
    fn right_click_ignored_without_text_selection() {
        let mut h = TestHarness::new(Box::new(three_rows()));
        h.layout(400.0, 200.0);

        h.send_event(&Event::MouseDown {
            button: MouseButton::Right,
            position: Point::new(60.0, 30.0),
        });

        assert!(element(&mut h).context_menu.is_none());
    }

    #[test]
    fn selected_rows_text_joins_columns_with_tabs() {
        let mut h = TestHarness::new(Box::new(sample_table().text_selection(true)));
        h.layout(400.0, 200.0);

        click(&mut h, 0, false, false);
        click(&mut h, 1, true, false);

        let text = element(&mut h)
            .selected_rows_text()
            .expect("нет текста выделенных строк");
        assert_eq!(text, "a1\tb1\na2\tb2");
    }
}

#[cfg(test)]
mod virtual_source_tests {
    use super::*;
    use crate::testing::TestHarness;

    fn virt(prefix: &'static str) -> TableView {
        TableView::virtual_new(vec![TableColumn::new("A")], 3, move |i| {
            vec![format!("{prefix} {i}")]
        })
        .row_height(20.0)
        .header_height(20.0)
    }

    fn cell0(h: &mut TestHarness) -> Option<String> {
        let root = h.root_id;
        let el = h
            .tree
            .get_mut(root)
            .unwrap()
            .as_any_mut()
            .unwrap()
            .downcast_mut::<TableViewElement>()
            .unwrap();
        el.ensure_cached_for_viewport();
        el.row_cache.get(&0).and_then(|r| r.first().cloned())
    }

    /// Новый источник строк при том же их числе (данные пересчитаны) — ячейки новые, не из кэша.
    #[test]
    fn new_row_builder_with_same_count_refreshes_cells() {
        let mut h = TestHarness::new(Box::new(virt("старое")));
        h.layout(300.0, 200.0);
        assert_eq!(cell0(&mut h).as_deref(), Some("старое 0"));
        h.update_widget(Box::new(virt("новое")));
        h.layout(300.0, 200.0);
        assert_eq!(cell0(&mut h).as_deref(), Some("новое 0"));
    }
}
