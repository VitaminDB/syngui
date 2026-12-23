mod element;

use crate::core::sync::Mutex;
use crate::core::Color;
use crate::mss::{Dimension, TextAlign};
use crate::widget::Widget;
use std::fmt;
use std::sync::Arc;

pub type CellRendererFn = Arc<dyn Fn(usize, &str) -> Box<dyn Widget> + Send + Sync>;

pub type CellRendererWithRowFn = Arc<dyn Fn(usize, &[String]) -> Box<dyn Widget> + Send + Sync>;

pub type SortKeyFn = Arc<dyn Fn(&str) -> SortKey + Send + Sync>;

#[derive(Clone, Debug)]
pub enum SortKey {
    Number(f64),
    Text(String),
    Empty,
}

impl SortKey {
    pub fn from_cell(text: &str) -> Self {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed == "—" || trimmed == "-" {
            return SortKey::Empty;
        }
        let normalized = trimmed.replace(',', ".").replace(' ', "");
        if let Ok(n) = normalized.parse::<f64>() {
            return SortKey::Number(n);
        }
        SortKey::Text(trimmed.to_lowercase())
    }

    pub(super) fn cmp(&self, other: &SortKey) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (SortKey::Empty, SortKey::Empty) => Ordering::Equal,
            (SortKey::Empty, _) => Ordering::Greater,
            (_, SortKey::Empty) => Ordering::Less,
            (SortKey::Number(a), SortKey::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (SortKey::Number(_), SortKey::Text(_)) => Ordering::Less,
            (SortKey::Text(_), SortKey::Number(_)) => Ordering::Greater,
            (SortKey::Text(a), SortKey::Text(b)) => a.cmp(b),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ColumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl ColumnAlign {
    pub(super) fn to_text_align(self) -> TextAlign {
        match self {
            ColumnAlign::Left => TextAlign::LEFT | TextAlign::VCENTER,
            ColumnAlign::Center => TextAlign::CENTER,
            ColumnAlign::Right => TextAlign::RIGHT | TextAlign::VCENTER,
        }
    }
}

pub struct TableColumn {
    pub header: String,
    pub width: ColumnWidth,
    pub min_width: f32,
    pub max_width: f32,
    pub resizable: bool,
    pub sortable: bool,
    pub hideable: bool,
    pub visible: bool,
    pub sort_key: Option<SortKeyFn>,
    pub cell_renderer: Option<CellRendererFn>,
    pub cell_renderer_with_row: Option<CellRendererWithRowFn>,
    pub align: ColumnAlign,
    /// Подсказка при наведении на заголовок (строки через «\n»).
    pub tooltip: Option<String>,
}

impl Clone for TableColumn {
    fn clone(&self) -> Self {
        Self {
            header: self.header.clone(),
            width: self.width,
            min_width: self.min_width,
            max_width: self.max_width,
            resizable: self.resizable,
            sortable: self.sortable,
            hideable: self.hideable,
            visible: self.visible,
            sort_key: self.sort_key.clone(),
            cell_renderer: self.cell_renderer.clone(),
            cell_renderer_with_row: self.cell_renderer_with_row.clone(),
            align: self.align,
            tooltip: self.tooltip.clone(),
        }
    }
}

impl fmt::Debug for TableColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TableColumn")
            .field("header", &self.header)
            .field("width", &self.width)
            .field("min_width", &self.min_width)
            .field("max_width", &self.max_width)
            .field("resizable", &self.resizable)
            .field("sortable", &self.sortable)
            .field("hideable", &self.hideable)
            .field("visible", &self.visible)
            .field("sort_key", &self.sort_key.as_ref().map(|_| ".."))
            .field("cell_renderer", &self.cell_renderer.as_ref().map(|_| ".."))
            .field(
                "cell_renderer_with_row",
                &self.cell_renderer_with_row.as_ref().map(|_| ".."),
            )
            .field("align", &self.align)
            .field("tooltip", &self.tooltip)
            .finish()
    }
}

impl TableColumn {
    pub fn new(header: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            width: ColumnWidth::default(),
            min_width: 50.0,
            max_width: f32::INFINITY,
            resizable: true,
            sortable: true,
            hideable: true,
            visible: true,
            sort_key: None,
            cell_renderer: None,
            cell_renderer_with_row: None,
            align: ColumnAlign::default(),
            tooltip: None,
        }
    }

    pub fn fixed(header: impl Into<String>, width: f32) -> Self {
        Self {
            header: header.into(),
            width: ColumnWidth::Fixed(width),
            min_width: 50.0,
            max_width: f32::INFINITY,
            resizable: true,
            sortable: true,
            hideable: true,
            visible: true,
            sort_key: None,
            cell_renderer: None,
            cell_renderer_with_row: None,
            align: ColumnAlign::default(),
            tooltip: None,
        }
    }

    pub fn flex(header: impl Into<String>, flex: f32) -> Self {
        Self {
            header: header.into(),
            width: ColumnWidth::Flex(flex),
            min_width: 50.0,
            max_width: f32::INFINITY,
            resizable: true,
            sortable: true,
            hideable: true,
            visible: true,
            sort_key: None,
            cell_renderer: None,
            cell_renderer_with_row: None,
            align: ColumnAlign::default(),
            tooltip: None,
        }
    }

    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }

    pub fn max_width(mut self, w: f32) -> Self {
        self.max_width = w;
        self
    }

    pub fn resizable(mut self, r: bool) -> Self {
        self.resizable = r;
        self
    }

    pub fn sortable(mut self, s: bool) -> Self {
        self.sortable = s;
        self
    }

    pub fn hideable(mut self, h: bool) -> Self {
        self.hideable = h;
        self
    }

    pub fn visible(mut self, v: bool) -> Self {
        self.visible = v;
        self
    }

    pub fn sort_key(mut self, f: impl Fn(&str) -> SortKey + Send + Sync + 'static) -> Self {
        self.sort_key = Some(Arc::new(f));
        self
    }

    pub fn align(mut self, align: ColumnAlign) -> Self {
        self.align = align;
        self
    }

    /// Подсказка к заголовку: появляется, если задержать над ним мышь.
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn cell_renderer(
        mut self,
        f: impl Fn(usize, &str) -> Box<dyn Widget> + Send + Sync + 'static,
    ) -> Self {
        self.cell_renderer = Some(Arc::new(f));
        self
    }

    pub fn cell_renderer_with_row(
        mut self,
        f: impl Fn(usize, &[String]) -> Box<dyn Widget> + Send + Sync + 'static,
    ) -> Self {
        self.cell_renderer_with_row = Some(Arc::new(f));
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ColumnWidth {
    Fixed(f32),
    Flex(f32),
}

impl Default for ColumnWidth {
    fn default() -> Self {
        ColumnWidth::Flex(1.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortDirection {
    #[default]
    None,
    Ascending,
    Descending,
}

pub(super) type RowBuilderFn = Arc<dyn Fn(usize) -> Vec<String> + Send + Sync>;

pub(super) enum TableDataSource {
    Eager(Vec<Vec<String>>),
    Virtual {
        row_count: usize,
        row_builder: RowBuilderFn,
    },
}

impl TableDataSource {
    pub(super) fn row_count(&self) -> usize {
        match self {
            TableDataSource::Eager(rows) => rows.len(),
            TableDataSource::Virtual { row_count, .. } => *row_count,
        }
    }
}

/// Пункт контекстного меню строки, который добавляет приложение.
///
/// Встроенные пункты копирования остаются на месте; пользовательские
/// добавляются под разделителем и приходят в
/// [`TableView::on_context_action`] по своему `id` вместе с индексом
/// строки, на которой открыли меню.
#[derive(Clone, Debug)]
pub struct TableContextAction {
    pub id: String,
    pub label: String,
    pub disabled: bool,
}

impl TableContextAction {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub struct TableView {
    pub(super) columns: Vec<TableColumn>,
    pub(super) data: TableDataSource,
    pub(super) sortable: bool,
    pub(super) row_height: f32,
    pub(super) header_height: f32,
    pub(super) striped: bool,
    pub(super) buffer_size: usize,
    pub(super) on_sort: Option<Arc<Mutex<dyn FnMut(usize, SortDirection) + Send>>>,
    pub(super) on_row_click: Option<Arc<Mutex<dyn FnMut(usize) + Send>>>,
    pub(super) selected_rows: Vec<usize>,
    pub(super) emphasized_rows: Vec<usize>,
    pub(super) row_tints: std::collections::HashMap<usize, Color>,
    pub(super) on_selection_change: Option<Arc<Mutex<dyn FnMut(Vec<usize>) + Send>>>,
    pub(super) width: Option<Dimension>,
    pub(super) height: Option<Dimension>,
    pub(super) custom_header_bg: Option<Color>,
    pub(super) custom_header_color: Option<Color>,
    pub(super) custom_header_font_size: Option<f32>,
    pub(super) custom_cell_font_size: Option<f32>,
    pub(super) custom_cell_padding: Option<f32>,
    pub(super) custom_cell_min_width: Option<f32>,
    pub(super) custom_cell_max_width: Option<f32>,
    pub(super) custom_row_hover_bg: Option<Color>,
    pub(super) custom_row_selected_bg: Option<Color>,
    pub(super) custom_row_padding: Option<[f32; 4]>,
    pub(super) scroll_state: Option<Arc<Mutex<f32>>>,
    pub(super) column_widths_state: Option<Arc<Mutex<Vec<Option<f32>>>>>,
    pub(super) on_column_resize: Option<Arc<Mutex<dyn FnMut(usize, f32) + Send>>>,
    pub(super) table_id: Option<String>,
    pub(super) column_visibility_state: Option<Arc<Mutex<Vec<bool>>>>,
    pub(super) on_column_visibility_change: Option<Arc<Mutex<dyn FnMut(usize, bool) + Send>>>,
    pub(super) column_order_state: Option<Arc<Mutex<Vec<usize>>>>,
    pub(super) reorderable_columns: bool,
    /// Быстрый фильтр в заголовке: тексты по физическим столбцам и
    /// обработчик изменения.
    pub(super) header_filter_values: Vec<String>,
    pub(super) on_header_filter: Option<Arc<Mutex<dyn FnMut(usize, String) + Send>>>,
    pub(super) on_column_reorder: Option<Arc<Mutex<dyn FnMut(Vec<usize>) + Send>>>,
    pub(super) keyboard_nav: bool,
    pub(super) editable: bool,
    pub(super) on_cell_select: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    pub(super) on_cell_edit: Option<Arc<Mutex<dyn FnMut(usize, usize, String, String) + Send>>>,
    pub(super) on_row_double_click: Option<Arc<Mutex<dyn FnMut(usize) + Send>>>,
    pub(super) on_cell_double_click: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    pub(super) cell_cursor: bool,
    pub(super) text_selection: bool,
    pub(super) context_actions: Vec<TableContextAction>,
    pub(super) on_context_action: Option<Arc<Mutex<dyn FnMut(&str, usize) + Send>>>,
    pub(super) on_visible_rows: Option<Arc<Mutex<dyn FnMut(&[usize]) + Send>>>,
}

impl TableView {
    pub fn new(columns: Vec<TableColumn>, rows: Vec<Vec<String>>) -> Self {
        Self {
            columns,
            data: TableDataSource::Eager(rows),
            sortable: true,
            row_height: 40.0,
            header_height: 44.0,
            striped: true,
            buffer_size: 5,
            on_sort: None,
            on_row_click: None,
            selected_rows: Vec::new(),
            emphasized_rows: Vec::new(),
            row_tints: std::collections::HashMap::new(),
            on_selection_change: None,
            width: None,
            height: None,
            custom_header_bg: None,
            custom_header_color: None,
            custom_header_font_size: None,
            custom_cell_font_size: None,
            custom_cell_padding: None,
            custom_cell_min_width: None,
            custom_cell_max_width: None,
            custom_row_hover_bg: None,
            custom_row_selected_bg: None,
            custom_row_padding: None,
            scroll_state: None,
            column_widths_state: None,
            on_column_resize: None,
            table_id: None,
            column_visibility_state: None,
            on_column_visibility_change: None,
            column_order_state: None,
            reorderable_columns: false,
            header_filter_values: Vec::new(),
            on_header_filter: None,
            on_column_reorder: None,
            keyboard_nav: false,
            editable: false,
            on_cell_select: None,
            on_cell_edit: None,
            on_row_double_click: None,
            on_cell_double_click: None,
            cell_cursor: true,
            text_selection: false,
            context_actions: Vec::new(),
            on_context_action: None,
            on_visible_rows: None,
        }
    }

    pub fn virtual_new(
        columns: Vec<TableColumn>,
        row_count: usize,
        row_builder: impl Fn(usize) -> Vec<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            columns,
            data: TableDataSource::Virtual {
                row_count,
                row_builder: Arc::new(row_builder),
            },
            sortable: true,
            row_height: 40.0,
            header_height: 44.0,
            striped: true,
            buffer_size: 5,
            on_sort: None,
            on_row_click: None,
            selected_rows: Vec::new(),
            emphasized_rows: Vec::new(),
            row_tints: std::collections::HashMap::new(),
            on_selection_change: None,
            width: None,
            height: None,
            custom_header_bg: None,
            custom_header_color: None,
            custom_header_font_size: None,
            custom_cell_font_size: None,
            custom_cell_padding: None,
            custom_cell_min_width: None,
            custom_cell_max_width: None,
            custom_row_hover_bg: None,
            custom_row_selected_bg: None,
            custom_row_padding: None,
            scroll_state: None,
            column_widths_state: None,
            on_column_resize: None,
            table_id: None,
            column_visibility_state: None,
            on_column_visibility_change: None,
            column_order_state: None,
            reorderable_columns: false,
            header_filter_values: Vec::new(),
            on_header_filter: None,
            on_column_reorder: None,
            keyboard_nav: false,
            editable: false,
            on_cell_select: None,
            on_cell_edit: None,
            on_row_double_click: None,
            on_cell_double_click: None,
            cell_cursor: true,
            text_selection: false,
            context_actions: Vec::new(),
            on_context_action: None,
            on_visible_rows: None,
        }
    }

    pub fn sortable(mut self, s: bool) -> Self {
        self.sortable = s;
        self
    }
    pub fn row_height(mut self, h: f32) -> Self {
        self.row_height = h;
        self
    }
    pub fn header_height(mut self, h: f32) -> Self {
        self.header_height = h;
        self
    }
    pub fn striped(mut self, s: bool) -> Self {
        self.striped = s;
        self
    }
    pub fn buffer_size(mut self, n: usize) -> Self {
        self.buffer_size = n;
        self
    }
    pub fn selected_rows(mut self, rows: Vec<usize>) -> Self {
        self.selected_rows = rows;
        self
    }

    /// Строки итогов (индексы данных): фон акцентным тоном и полужирный
    /// текст — «Итого» видно в длинной таблице.
    pub fn emphasized_rows(mut self, rows: Vec<usize>) -> Self {
        self.emphasized_rows = rows;
        self
    }

    /// Свой цвет фона строк (индексы данных): пометки пользователя — цвет
    /// функции, статус записи. Смешивается с фоном таблицы непрозрачно.
    pub fn row_tints(mut self, tints: impl IntoIterator<Item = (usize, Color)>) -> Self {
        self.row_tints = tints.into_iter().collect();
        self
    }

    /// Вызывается, когда меняется набор выделенных строк.
    ///
    /// Ctrl добавляет строку к выбору, Shift выбирает промежуток —
    /// без этого нельзя править группу записей разом.
    pub fn on_selection_change(
        mut self,
        callback: impl FnMut(Vec<usize>) + Send + 'static,
    ) -> Self {
        self.on_selection_change = Some(Arc::new(Mutex::new(callback)));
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
    pub fn scroll_state(mut self, state: Arc<Mutex<f32>>) -> Self {
        self.scroll_state = Some(state);
        self
    }

    pub fn column_widths_state(mut self, state: Arc<Mutex<Vec<Option<f32>>>>) -> Self {
        self.column_widths_state = Some(state);
        self
    }

    pub fn on_column_resize(mut self, f: impl FnMut(usize, f32) + Send + 'static) -> Self {
        self.on_column_resize = Some(Arc::new(Mutex::new(f)));
        self
    }

    pub fn table_id(mut self, id: impl Into<String>) -> Self {
        self.table_id = Some(id.into());
        self
    }

    pub fn column_visibility_state(mut self, state: Arc<Mutex<Vec<bool>>>) -> Self {
        self.column_visibility_state = Some(state);
        self
    }

    pub fn on_column_visibility_change(
        mut self,
        f: impl FnMut(usize, bool) + Send + 'static,
    ) -> Self {
        self.on_column_visibility_change = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Порядок показа столбцов — физические индексы слева направо.
    ///
    /// Ширины, видимость, сортировка и данные строк по-прежнему адресуются
    /// физическими индексами, порядок меняет только раскладку. Неизвестные
    /// и повторные индексы отбрасываются, недостающие столбцы встают в
    /// конец. Состояние перечитывается на каждом `update()`, а перенос
    /// заголовка мышью записывает сюда новый порядок.
    pub fn column_order_state(mut self, state: Arc<Mutex<Vec<usize>>>) -> Self {
        self.column_order_state = Some(state);
        self
    }

    /// Столбцы переставляются перетаскиванием заголовка. Короткий щелчок
    /// без сдвига по-прежнему сортирует — сортировка срабатывает на
    /// отпускании кнопки, а не на нажатии.
    pub fn reorderable_columns(mut self, enabled: bool) -> Self {
        self.reorderable_columns = enabled;
        self
    }

    /// Быстрый фильтр в заголовке: щелчок по названию столбца превращает
    /// его в поле ввода (сортировка — по стрелкам справа). `values` —
    /// текущие тексты фильтра по физическим столбцам, `on_change` получает
    /// столбец и новый текст на каждое нажатие. Esc очищает фильтр
    /// столбца, Enter и щелчок мимо заголовка заканчивают ввод.
    pub fn header_filter(
        mut self,
        values: Vec<String>,
        on_change: impl FnMut(usize, String) + Send + 'static,
    ) -> Self {
        self.header_filter_values = values;
        self.on_header_filter = Some(Arc::new(Mutex::new(on_change)));
        self
    }

    /// Пользователь перенёс столбец: новый порядок физических индексов.
    pub fn on_column_reorder(mut self, f: impl FnMut(Vec<usize>) + Send + 'static) -> Self {
        self.on_column_reorder = Some(Arc::new(Mutex::new(f)));
        self
    }

    pub fn keyboard_nav(mut self, enabled: bool) -> Self {
        self.keyboard_nav = enabled;
        self
    }

    /// Рамка активной ячейки под курсором. `false` — клик выделяет только
    /// строку, отдельная ячейка не подсвечивается (список-реестр, где
    /// ячейка не является самостоятельной единицей).
    pub fn cell_cursor(mut self, enabled: bool) -> Self {
        self.cell_cursor = enabled;
        self
    }

    /// Текст ячеек можно выделять мышью и копировать: над текстом курсор
    /// I-beam вместо руки, протягивание выделяет фрагмент, Ctrl+C и
    /// контекстное меню копируют его в буфер обмена.
    /// Пункты контекстного меню строки, которые добавляет приложение.
    /// Показываются под встроенными пунктами копирования, отделённые
    /// чертой; нажатие приходит в [`Self::on_context_action`].
    pub fn context_actions(mut self, actions: Vec<TableContextAction>) -> Self {
        self.context_actions = actions;
        self
    }

    /// Обработчик пользовательского пункта меню: `id` пункта и индекс
    /// строки, на которой меню открыли.
    pub fn on_context_action(mut self, callback: impl FnMut(&str, usize) + Send + 'static) -> Self {
        self.on_context_action = Some(Arc::new(Mutex::new(callback)));
        self
    }

    /// Номера строк данных, попавших на экран (с небольшим запасом), при каждой
    /// смене набора: прокрутка, сортировка, размер. Чтобы подгружать или
    /// обновлять только видимое. Вызывается при рисовании, поэтому менять в
    /// нём сигналы нельзя — передайте набор дальше через `run_on_main_thread`.
    pub fn on_visible_rows(mut self, callback: impl FnMut(&[usize]) + Send + 'static) -> Self {
        self.on_visible_rows = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn text_selection(mut self, enabled: bool) -> Self {
        self.text_selection = enabled;
        self
    }

    pub fn editable(mut self, enabled: bool) -> Self {
        self.editable = enabled;
        self
    }

    pub fn on_sort(mut self, callback: impl FnMut(usize, SortDirection) + Send + 'static) -> Self {
        self.on_sort = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn on_row_click(mut self, callback: impl FnMut(usize) + Send + 'static) -> Self {
        self.on_row_click = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn on_cell_select(mut self, callback: impl FnMut(usize, usize) + Send + 'static) -> Self {
        self.on_cell_select = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn on_cell_edit(
        mut self,
        callback: impl FnMut(usize, usize, String, String) + Send + 'static,
    ) -> Self {
        self.on_cell_edit = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn on_row_double_click(mut self, callback: impl FnMut(usize) + Send + 'static) -> Self {
        self.on_row_double_click = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn on_cell_double_click(
        mut self,
        callback: impl FnMut(usize, usize) + Send + 'static,
    ) -> Self {
        self.on_cell_double_click = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn header_bg(mut self, color: Color) -> Self {
        self.custom_header_bg = Some(color);
        self
    }
    pub fn header_color(mut self, color: Color) -> Self {
        self.custom_header_color = Some(color);
        self
    }
    pub fn header_font_size(mut self, size: f32) -> Self {
        self.custom_header_font_size = Some(size);
        self
    }
    pub fn cell_font_size(mut self, size: f32) -> Self {
        self.custom_cell_font_size = Some(size);
        self
    }
    pub fn cell_padding(mut self, p: f32) -> Self {
        self.custom_cell_padding = Some(p);
        self
    }
    pub fn row_hover_bg(mut self, color: Color) -> Self {
        self.custom_row_hover_bg = Some(color);
        self
    }
    pub fn row_selected_bg(mut self, color: Color) -> Self {
        self.custom_row_selected_bg = Some(color);
        self
    }
    pub fn row_padding(mut self, padding: [f32; 4]) -> Self {
        self.custom_row_padding = Some(padding);
        self
    }
}
