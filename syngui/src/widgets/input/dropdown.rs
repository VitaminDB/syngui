use crate::animation::transition::mss_color_to_core;
use crate::core::sync::Mutex;
use crate::core::{Color, Point, Rect, RectExt, Size};
use crate::input::{CursorIcon, Event, EventResult, Key, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, Dimension, MssFields, TextAlign, TextDecoration};
use crate::render::{Border, DisplayList};
use crate::widget::context::{EventContext, EventContextExt};
use crate::widget::{
    DirtyFlags, Element, ElementId, ElementTree, StyledElement, UpdateContext, Widget,
};
use std::any::Any;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct DropdownItem {
    pub value: String,
    pub label: String,
    pub icon: Option<String>,
    pub disabled: bool,
}

impl DropdownItem {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            icon: None,
            disabled: false,
        }
    }

    pub fn simple(text: impl Into<String>) -> Self {
        let text = text.into();
        Self::new(text.clone(), text)
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub type DropdownState = Arc<Mutex<Option<String>>>;

pub struct Dropdown {
    pub items: Vec<DropdownItem>,
    pub selected: DropdownState,
    pub placeholder: String,
    pub disabled: bool,
    pub width: Option<Dimension>,
    pub max_height: f32,
    pub on_change: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    pub leading_icon: Option<String>,
}

impl Dropdown {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            selected: Arc::new(Mutex::new(None)),
            placeholder: String::new(),
            disabled: false,
            width: None,
            max_height: 200.0,
            on_change: None,
            leading_icon: None,
        }
    }

    pub fn with_items(items: Vec<DropdownItem>) -> Self {
        Self::new().items(items)
    }

    pub fn item(mut self, item: DropdownItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: Vec<DropdownItem>) -> Self {
        self.items = items;
        self
    }

    pub fn selected(self, value: impl Into<String>) -> Self {
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some(value.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(Dimension::Px(width));
        self
    }

    pub fn max_height(mut self, max_height: f32) -> Self {
        self.max_height = max_height;
        self
    }

    pub fn on_change(mut self, callback: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(callback)));
        self
    }

    pub fn leading_icon(mut self, icon: impl Into<String>) -> Self {
        self.leading_icon = Some(icon.into());
        self
    }
}

impl Default for Dropdown {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for Dropdown {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(DropdownElement {
            id: ElementId::new(),
            items: self.items.clone(),
            selected: self.selected.clone(),
            placeholder: self.placeholder.clone(),
            disabled: self.disabled,
            width: self.width,
            max_height: self.max_height,
            on_change: self.on_change.clone(),
            leading_icon: self.leading_icon.clone(),
            bounds: Rect::zero(),
            dropdown_bounds: Rect::zero(),
            item_bounds: Vec::new(),
            is_open: false,
            focused: false,
            hover_button: false,
            hover_item: None,
            scroll_offset: 0.0,
            touch_drag: None,
            opens_upward: false,
            query: String::new(),
            classes: Vec::new(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::default(),
            mss_popup_bg: None,
            mss_popup_fg: None,
            mss_popup_accent: None,
            mss_popup_border: None,
            mss_popup_hover_bg: None,
            mss_popup_hover_fg: None,
            mss_popup_selected_bg: None,
            mss_popup_selected_fg: None,
            mss_popup_max_height: None,
            mss_popup_radius: None,
            mss_popup_min_height: None,
            mss_popup_wrap: false,
            mss_fit_selected: false,
            mss_popup_min_width: None,
            mss_popup_max_width: None,
            popup_x: 0.0,
            viewport_w: f32::INFINITY,
            text_measure: None,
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

    fn mount(&self, _tree: &mut ElementTree, _parent_id: ElementId) {}
}

pub struct DropdownElement {
    id: ElementId,
    items: Vec<DropdownItem>,
    selected: DropdownState,
    placeholder: String,
    disabled: bool,
    width: Option<Dimension>,
    max_height: f32,
    on_change: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    leading_icon: Option<String>,
    bounds: Rect,
    dropdown_bounds: Rect,
    item_bounds: Vec<(Rect, usize)>,
    is_open: bool,
    focused: bool,
    hover_button: bool,
    hover_item: Option<usize>,
    scroll_offset: f32,
    /// Палец, тянущий открытый список, и его последняя точка. Тап пальцем
    /// приходит синтезированным `MouseDown` при отпускании, а перетаскивание —
    /// только как `TouchMove`, поэтому прокрутка пальцем — отдельный путь.
    touch_drag: Option<(u64, Point)>,
    opens_upward: bool,
    query: String,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss: MssFields,
    mss_popup_bg: Option<Color>,
    mss_popup_fg: Option<Color>,
    mss_popup_accent: Option<Color>,
    mss_popup_border: Option<Color>,
    mss_popup_hover_bg: Option<Color>,
    mss_popup_hover_fg: Option<Color>,
    mss_popup_selected_bg: Option<Color>,
    mss_popup_selected_fg: Option<Color>,
    mss_popup_max_height: Option<f32>,
    /// `--popup-radius`: скругление меню; без него — как у поля, но не больше 12 px (поле-«пилюля» с огромным
    /// radius иначе превращает меню в круг)
    mss_popup_radius: Option<f32>,
    mss_popup_min_height: Option<f32>,
    /// `--popup-wrap: true` — длинные пункты меню переносятся на строки.
    mss_popup_wrap: bool,
    /// `--fit-selected: true` — ширина поля по выбранному пункту, а не по самому длинному.
    mss_fit_selected: bool,
    /// `--popup-min-width` — меню не уже этого (может быть шире поля).
    mss_popup_min_width: Option<f32>,
    /// `--popup-max-width` — меню растёт по самому длинному пункту до этого предела.
    mss_popup_max_width: Option<f32>,
    /// Сдвиг меню по x от поля (меню шире поля не вылезает за край окна).
    popup_x: f32,
    viewport_w: f32,
    text_measure: Option<std::sync::Arc<dyn crate::widget::context::TextMeasure>>,
}

impl DropdownElement {
    fn fit_text(&self, text: &str, max_w: f32, font_size: f32, weight: u16) -> String {
        let Some(tm) = self.text_measure.as_ref() else {
            return text.to_string();
        };
        let family = self.mss.font_family.as_deref();
        let measure =
            |s: &str| tm.measure_text_width_weight(s, font_size, s.chars().count(), weight, family);
        if max_w <= 0.0 || measure(text) <= max_w {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let candidate: String = chars[..mid]
                .iter()
                .collect::<String>()
                .trim_end()
                .to_string()
                + "…";
            if measure(&candidate) <= max_w {
                lo = mid
            } else {
                hi = mid - 1
            }
        }
        chars[..lo]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string()
            + "…"
    }

    fn get_selected_label(&self) -> Option<String> {
        let selected_value = self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref value) = *selected_value {
            for item in &self.items {
                if &item.value == value {
                    return Some(item.label.clone());
                }
            }
        }
        None
    }

    fn visible_indices(&self) -> Vec<usize> {
        if self.query.is_empty() {
            return (0..self.items.len()).collect();
        }
        let needle = self.query.to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.label.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect()
    }

    fn visible_rows(&self) -> usize {
        self.visible_indices()
            .len()
            .max(usize::from(!self.query.is_empty()))
    }

    const ROW_H: f32 = 36.0;

    fn font_size(&self) -> f32 {
        self.mss.font_size_or(14.0)
    }

    /// Ширина текста пункта при ширине меню `popup_w`.
    fn label_width(&self, item: &DropdownItem, popup_w: f32) -> f32 {
        let bw = self.mss.border_width_or(1.0);
        let icon = if item.icon.is_some() { 24.0 } else { 0.0 };
        (popup_w - bw * 2.0 - 12.0 - icon - 32.0 - 4.0).max(10.0)
    }

    /// Ширина меню: не уже поля и `--popup-min-width`; с `--popup-max-width` —
    /// по самому длинному пункту до предела; не шире окна.
    fn popup_width(&self) -> f32 {
        let base = self
            .bounds
            .size
            .width
            .max(self.mss_popup_min_width.unwrap_or(0.0));
        let mut w = base;
        if let (Some(max_w), Some(tm)) = (self.mss_popup_max_width, self.text_measure.as_ref()) {
            let fs = self.font_size();
            let weight = self.mss.font_weight_or(400);
            let family = self.mss.font_family.as_deref();
            let bw = self.mss.border_width_or(1.0);
            let content = self
                .items
                .iter()
                .map(|it| {
                    let icon = if it.icon.is_some() { 24.0 } else { 0.0 };
                    tm.measure_text_width_weight(
                        &it.label,
                        fs,
                        it.label.chars().count(),
                        weight,
                        family,
                    ) + bw * 2.0
                        + 12.0
                        + icon
                        + 32.0
                        + 6.0
                })
                .fold(0.0f32, f32::max);
            w = content.clamp(base, max_w.max(base));
        }
        if self.viewport_w.is_finite() {
            w = w.min((self.viewport_w - 16.0).max(self.bounds.size.width));
        }
        w
    }

    /// Высота пункта: с переносом — по числу строк текста.
    fn item_height(&self, idx: usize, popup_w: f32) -> f32 {
        if !self.mss_popup_wrap {
            return Self::ROW_H;
        }
        let (Some(item), Some(tm)) = (self.items.get(idx), self.text_measure.as_ref()) else {
            return Self::ROW_H;
        };
        let fs = self.font_size();
        let lines = crate::widget::basic::count_visual_lines_via_measure(
            &item.label,
            self.label_width(item, popup_w),
            fs,
            self.mss.font_weight_or(400),
            self.mss.font_family.as_deref(),
            tm.as_ref(),
        )
        .max(1);
        if lines <= 1 {
            Self::ROW_H
        } else {
            (lines as f32 * fs * 1.3 + 16.0).max(Self::ROW_H)
        }
    }

    /// Высота всех видимых пунктов.
    fn content_height(&self) -> f32 {
        let w = self.popup_width();
        let h: f32 = self
            .visible_indices()
            .into_iter()
            .map(|i| self.item_height(i, w))
            .sum();
        if h == 0.0 && !self.query.is_empty() {
            Self::ROW_H
        } else {
            h
        }
    }

    fn rebuild_item_bounds(&mut self, base_y: f32) {
        let width = self.popup_width();
        self.item_bounds.clear();
        let mut y = base_y;
        for i in self.visible_indices() {
            let h = self.item_height(i, width);
            self.item_bounds.push((
                Rect::new(Point::new(self.popup_x, y), Size::new(width, h)),
                i,
            ));
            y += h;
        }
    }

    /// Сдвиг меню влево, если оно шире поля и вылезает за правый край окна.
    fn place_popup_x(&mut self) {
        let w = self.popup_width();
        self.popup_x = 0.0;
        if self.viewport_w.is_finite() {
            let over = self.bounds.x() + w - (self.viewport_w - 8.0);
            if over > 0.0 {
                self.popup_x = -over.min((self.bounds.x() - 8.0).max(0.0));
            }
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let value = selected.as_ref()?;
        self.items.iter().position(|item| &item.value == value)
    }

    fn open(&mut self, ctx: &mut EventContext, hover: Option<usize>) {
        self.is_open = true;
        self.query.clear();
        self.hover_item = hover;
        self.viewport_w = ctx.viewport_size().width;
        self.place_popup_x();
        self.dropdown_bounds.size.height = self.effective_popup_height();
        self.determine_direction(ctx.viewport_size().height);
        self.recompute_dropdown_position();
        self.scroll_to_hover();
        ctx.register_overlay(self.compute_overlay_bounds(), false);
        ctx.request_paint();
    }

    fn close(&mut self, ctx: &mut EventContext) {
        self.is_open = false;
        self.query.clear();
        ctx.unregister_overlay();
        ctx.request_paint();
    }

    fn apply_query(&mut self, ctx: &mut EventContext) {
        self.scroll_offset = 0.0;
        self.hover_item = self
            .visible_indices()
            .into_iter()
            .find(|&i| !self.items[i].disabled);
        self.dropdown_bounds.size.height = self.effective_popup_height();
        self.determine_direction(ctx.viewport_size().height);
        self.recompute_dropdown_position();
        ctx.register_overlay(self.compute_overlay_bounds(), false);
        ctx.request_paint();
    }

    fn move_hover(&mut self, forward: bool) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            return;
        }
        let pos = self
            .hover_item
            .and_then(|h| visible.iter().position(|&i| i == h));
        let next = match (pos, forward) {
            (None, true) => 0,
            (None, false) => visible.len() - 1,
            (Some(p), true) => (p + 1).min(visible.len() - 1),
            (Some(p), false) => p.saturating_sub(1),
        };
        self.hover_item = Some(visible[next]);
        self.scroll_to_hover();
    }

    fn scroll_to_hover(&mut self) {
        let Some(hover) = self.hover_item else { return };
        let Some(pos) = self.visible_indices().iter().position(|&i| i == hover) else {
            return;
        };
        let w = self.popup_width();
        let vis = self.visible_indices();
        let top: f32 = vis[..pos].iter().map(|&i| self.item_height(i, w)).sum();
        let h = self.item_height(vis[pos], w);
        let view = self.effective_popup_height();
        if top < self.scroll_offset {
            self.scroll_offset = top;
        } else if top + h > self.scroll_offset + view {
            self.scroll_offset = top + h - view;
        }
        self.scroll_offset = self.scroll_offset.clamp(0.0, self.max_scroll());
    }

    fn choose(&mut self, idx: usize, ctx: &mut EventContext) -> bool {
        let Some(item) = self.items.get(idx) else {
            return false;
        };
        if item.disabled {
            return false;
        }
        let value = item.value.clone();
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some(value.clone());
        if self.mss_fit_selected {
            self.mark_dirty(DirtyFlags::LAYOUT);
            ctx.request_layout();
        }
        if let Some(ref callback) = self.on_change {
            if let Ok(mut cb) = callback.lock() {
                cb(&value);
            }
        }
        self.close(ctx);
        true
    }

    fn effective_popup_height(&self) -> f32 {
        let content_height = self.content_height();
        let max_h = self.mss_popup_max_height.unwrap_or(self.max_height);
        let min_h = self.mss_popup_min_height.unwrap_or(0.0);
        content_height.min(max_h).max(min_h)
    }

    fn max_scroll(&self) -> f32 {
        let total_height = self.content_height();
        (total_height - self.effective_popup_height()).max(0.0)
    }

    fn compute_overlay_bounds(&self) -> Rect {
        let dd_h = self.dropdown_bounds.size.height;
        let popup_gap = 4.0;
        // по x — объединение поля и меню (меню бывает шире и сдвинуто)
        let x0 = self.bounds.x().min(self.bounds.x() + self.popup_x);
        let x1 = (self.bounds.x() + self.bounds.size.width)
            .max(self.bounds.x() + self.popup_x + self.dropdown_bounds.size.width);
        if self.opens_upward {
            Rect::new(
                Point::new(x0, self.bounds.y() - dd_h - popup_gap),
                Size::new(x1 - x0, dd_h + popup_gap + self.bounds.size.height),
            )
        } else {
            Rect::new(
                Point::new(x0, self.bounds.y()),
                Size::new(x1 - x0, self.bounds.size.height + popup_gap + dd_h),
            )
        }
    }

    fn determine_direction(&mut self, viewport_height: f32) {
        let dd_h = self.dropdown_bounds.size.height;
        let popup_gap = 4.0;
        self.opens_upward = self.bounds.y() + self.bounds.size.height + dd_h + popup_gap
            > viewport_height
            && self.bounds.y() >= dd_h + popup_gap;
    }

    fn recompute_dropdown_position(&mut self) {
        let height = self.bounds.size.height;
        let dropdown_h = self.dropdown_bounds.size.height;
        let popup_gap = 4.0;

        let x = self.bounds.x() + self.popup_x;
        if self.opens_upward {
            self.dropdown_bounds.origin = Point::new(x, self.bounds.y() - dropdown_h - popup_gap);
        } else {
            self.dropdown_bounds.origin = Point::new(x, self.bounds.y() + height + popup_gap);
        }
        self.dropdown_bounds.size.width = self.popup_width();

        let base_y = if self.opens_upward {
            -dropdown_h - popup_gap
        } else {
            height + popup_gap
        };
        self.rebuild_item_bounds(base_y);
    }
}

impl DropdownElement {
    fn placeholder_text(&self) -> String {
        if self.placeholder.is_empty() {
            crate::i18n::builtin("dropdown.placeholder", "Select...")
        } else {
            self.placeholder.clone()
        }
    }
}

impl Element for DropdownElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(dropdown) = widget.as_any().downcast_ref::<Dropdown>() {
            // ширина поля — по самому длинному пункту: список (модели
            // подгружаются позже), подсказка, значок, ширина — пересчитать размер
            let sel = |st: &DropdownState| st.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let relayout = (self.mss_fit_selected
                && sel(&self.selected) != sel(&dropdown.selected))
                || self.items.len() != dropdown.items.len()
                || self
                    .items
                    .iter()
                    .zip(&dropdown.items)
                    .any(|(a, b)| a.label != b.label || a.icon.is_some() != b.icon.is_some())
                || self.placeholder != dropdown.placeholder
                || self.width != dropdown.width
                || self.leading_icon.is_some() != dropdown.leading_icon.is_some();
            self.items = dropdown.items.clone();
            self.selected = dropdown.selected.clone();
            self.placeholder = dropdown.placeholder.clone();
            self.disabled = dropdown.disabled;
            self.width = dropdown.width;
            self.max_height = dropdown.max_height;
            self.on_change = dropdown.on_change.clone();
            self.leading_icon = dropdown.leading_icon.clone();
            self.mark_dirty(if relayout {
                DirtyFlags::LAYOUT | DirtyFlags::RENDER
            } else {
                DirtyFlags::RENDER
            });
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let max_w = self
            .mss
            .max_width
            .map(|d| d.resolve(constraints.max_width))
            .unwrap_or(constraints.max_width);
        let mss_width = self.mss.width.or(self.width);
        let intrinsic = if mss_width.is_none() {
            let font_size = self.mss.font_size_or(14.0);
            let max_text_w = if let Some(ref tm) = self.text_measure {
                let placeholder = self.placeholder_text();
                let shown = if self.mss_fit_selected {
                    self.get_selected_label()
                } else {
                    None
                };
                let first = shown.unwrap_or(placeholder);
                let mut max_w = tm.measure_text_width(&first, font_size, first.chars().count());
                for item in self.items.iter().filter(|_| !self.mss_fit_selected) {
                    let w =
                        tm.measure_text_width(&item.label, font_size, item.label.chars().count());
                    if w > max_w {
                        max_w = w;
                    }
                }
                max_w
            } else {
                100.0
            };
            let icon_w = if self.leading_icon.is_some() {
                font_size + 8.0
            } else {
                0.0
            };
            max_text_w + 12.0 + icon_w + 44.0
        } else {
            constraints.max_width
        };
        let width = mss_width
            .map(|d| d.resolve(constraints.max_width))
            .unwrap_or(intrinsic)
            .min(max_w)
            .min(constraints.max_width);
        let height = self.mss.control_height(40.0, constraints.max_height);

        self.bounds = Rect::new(Point::zero(), Size::new(width, height));

        let dropdown_height = self.effective_popup_height();
        let popup_gap = 4.0;
        let base_y = if self.opens_upward {
            -dropdown_height - popup_gap
        } else {
            height + popup_gap
        };
        self.dropdown_bounds = Rect::new(
            Point::new(self.popup_x, base_y),
            Size::new(self.popup_width(), dropdown_height),
        );
        self.rebuild_item_bounds(base_y);

        Size::new(width, height)
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        let bg = self
            .mss
            .background_color
            .unwrap_or_else(crate::theme_fallback::fallback_surface);
        let fg = self
            .mss
            .color
            .unwrap_or_else(crate::theme_fallback::fallback_fg_strong);
        let border = self
            .mss
            .border_color
            .unwrap_or_else(crate::theme_fallback::fallback_border);
        let muted = fg.with_alpha(0.5);
        let primary = self.mss.accent_color.unwrap_or(Color::from_hex("#3B82F6"));
        let disabled_bg = bg.darken(0.05);
        let font_size = self.mss.font_size_or(14.0);
        let font_weight = self.mss.font_weight_or(400);
        let resolve_base = self.bounds.size.width.min(self.bounds.size.height);
        let radius = self.mss.border_radius_uniform(resolve_base, 6.0);
        let bw_normal = self.mss.border_width_or(1.0);
        let bw_active = bw_normal.max(2.0);

        let (bg_color, border_color) = if self.disabled {
            (disabled_bg, border)
        } else if self.is_open || self.hover_button {
            (bg, primary)
        } else {
            (bg, border)
        };

        list.push_rect_bordered(
            self.bounds,
            bg_color,
            [radius; 4],
            Border {
                width: if self.is_open || self.hover_button {
                    bw_active
                } else {
                    bw_normal
                },
                color: border_color,
            },
        );

        let mut text_left = self.bounds.x() + 12.0;
        if let Some(ref icon) = self.leading_icon {
            let icon_size = font_size + 2.0;
            let icon_rect = Rect::new(
                Point::new(text_left, self.bounds.y()),
                Size::new(icon_size + 4.0, self.bounds.size.height),
            );
            let icon_color = if self.disabled {
                muted
            } else {
                fg.with_alpha(0.6)
            };
            list.push_text_centered(icon, icon_rect, icon_color, icon_size);
            text_left += icon_size + 6.0;
        }

        let searching = self.is_open && !self.query.is_empty();
        let text = if searching {
            format!("\u{E8B6} {}", self.query)
        } else {
            self.get_selected_label()
                .unwrap_or_else(|| self.placeholder_text())
        };
        let text_color = if searching {
            primary
        } else if self.disabled || self.get_selected_label().is_none() {
            muted
        } else {
            fg
        };

        let text_rect = Rect::new(
            Point::new(text_left, self.bounds.y()),
            Size::new(
                self.bounds.x() + self.bounds.size.width - 32.0 - text_left,
                self.bounds.size.height,
            ),
        );
        let text = self.fit_text(&text, text_rect.size.width - 4.0, font_size, font_weight);
        list.push_clip(text_rect);
        list.push_text_styled_singleline(
            &text,
            text_rect,
            text_color,
            font_size,
            TextAlign::DEFAULT,
            TextDecoration::None,
            font_weight,
            self.mss.font_family.clone(),
        );
        list.pop_clip();

        let arrow = if self.is_open { "\u{E5CE}" } else { "\u{E5CF}" };
        let arrow_rect = Rect::new(
            Point::new(
                self.bounds.x() + self.bounds.size.width - 32.0,
                self.bounds.y(),
            ),
            Size::new(24.0, self.bounds.size.height),
        );
        list.push_text_centered(arrow, arrow_rect, muted, 18.0);

        if self.is_open {
            let popup_bg = self.mss_popup_bg.unwrap_or(bg);
            let popup_fg = self.mss_popup_fg.unwrap_or(fg);
            let popup_accent = self.mss_popup_accent.unwrap_or(primary);
            let popup_border = self.mss_popup_border.unwrap_or(border);
            let popup_muted = popup_fg.with_alpha(0.5);
            let popup_hover_bg = self
                .mss_popup_hover_bg
                .unwrap_or_else(|| popup_bg.darken(0.06));
            let popup_selected_bg = self
                .mss_popup_selected_bg
                .unwrap_or_else(|| popup_accent.with_alpha(0.1));
            let popup_disabled_bg = popup_bg.darken(0.05);

            list.begin_overlay();

            let menu_radius = self.mss_popup_radius.unwrap_or(radius.min(12.0));
            list.push_shadow(
                self.dropdown_bounds,
                Color::new(0.0, 0.0, 0.0, 0.15),
                12.0,
                (0.0, 4.0),
                [menu_radius; 4],
            );

            let menu_bw = bw_normal;
            list.push_rect_bordered(
                self.dropdown_bounds,
                popup_bg,
                [menu_radius; 4],
                Border {
                    width: menu_bw,
                    color: popup_border,
                },
            );

            let inset = Rect::new(
                Point::new(
                    self.dropdown_bounds.x() + menu_bw,
                    self.dropdown_bounds.y() + menu_bw,
                ),
                Size::new(
                    (self.dropdown_bounds.size.width - menu_bw * 2.0).max(0.0),
                    (self.dropdown_bounds.size.height - menu_bw * 2.0).max(0.0),
                ),
            );
            list.push_clip(inset);

            let inner_radius = (menu_radius - menu_bw).max(0.0);
            let dd_top = self.dropdown_bounds.y();
            let dd_bottom = dd_top + self.dropdown_bounds.size.height;

            let mut first_visible: Option<usize> = None;
            let mut last_visible: Option<usize> = None;
            for (item_rect, idx) in &self.item_bounds {
                let iy = self.bounds.y() + item_rect.y() - self.scroll_offset;
                if iy + item_rect.size.height <= dd_top {
                    continue;
                }
                if iy >= dd_bottom {
                    break;
                }
                if first_visible.is_none() {
                    first_visible = Some(*idx);
                }
                last_visible = Some(*idx);
            }

            for (item_rect, idx) in &self.item_bounds {
                let adjusted_rect = Rect::new(
                    Point::new(
                        self.dropdown_bounds.x() + menu_bw,
                        self.bounds.y() + item_rect.y() - self.scroll_offset,
                    ),
                    Size::new(inset.size.width, item_rect.size.height),
                );

                if adjusted_rect.y() + adjusted_rect.size.height <= dd_top {
                    continue;
                }
                if adjusted_rect.y() >= dd_bottom {
                    break;
                }

                let item = &self.items[*idx];
                let is_selected = *self.selected.lock().unwrap_or_else(|e| e.into_inner())
                    == Some(item.value.clone());
                let is_hover = self.hover_item == Some(*idx);

                let item_bg = if item.disabled {
                    popup_disabled_bg
                } else if is_selected {
                    popup_selected_bg
                } else if is_hover {
                    popup_hover_bg
                } else {
                    Color::TRANSPARENT
                };

                let clamped_top = adjusted_rect.y().max(dd_top + menu_bw);
                let clamped_bottom =
                    (adjusted_rect.y() + adjusted_rect.size.height).min(dd_bottom - menu_bw);
                let clamped_rect = Rect::new(
                    Point::new(adjusted_rect.x(), clamped_top),
                    Size::new(
                        adjusted_rect.size.width,
                        (clamped_bottom - clamped_top).max(0.0),
                    ),
                );

                let is_first = first_visible == Some(*idx);
                let is_last = last_visible == Some(*idx);
                let item_radius = match (is_first, is_last) {
                    (true, true) => [inner_radius; 4],
                    (true, false) => [inner_radius, inner_radius, 0.0, 0.0],
                    (false, true) => [0.0, 0.0, inner_radius, inner_radius],
                    _ => [0.0; 4],
                };
                list.push_rect(clamped_rect, item_bg, item_radius);

                let item_h = adjusted_rect.size.height;
                let mut text_x = adjusted_rect.x() + 12.0;
                if let Some(ref icon) = item.icon {
                    let icon_rect = Rect::new(
                        Point::new(text_x, adjusted_rect.y()),
                        Size::new(20.0, item_h),
                    );
                    let icon_color = if item.disabled {
                        popup_muted
                    } else {
                        popup_fg.with_alpha(0.6)
                    };
                    list.push_text_centered(icon, icon_rect, icon_color, font_size);
                    text_x += 24.0;
                }

                let text_color = if item.disabled {
                    popup_muted
                } else if is_selected {
                    self.mss_popup_selected_fg.unwrap_or(popup_accent)
                } else if is_hover {
                    self.mss_popup_hover_fg.unwrap_or(popup_fg)
                } else {
                    popup_fg
                };

                let label_rect = Rect::new(
                    Point::new(text_x, adjusted_rect.y()),
                    Size::new(
                        adjusted_rect.size.width - (text_x - adjusted_rect.x()) - 32.0,
                        item_h,
                    ),
                );
                if self.mss_popup_wrap && item_h > Self::ROW_H {
                    // перенос: строки по центру пункта
                    let text_h = item_h - 16.0;
                    let wrap_rect = Rect::new(
                        Point::new(label_rect.x(), adjusted_rect.y() + 8.0),
                        Size::new(label_rect.size.width - 4.0, text_h),
                    );
                    list.push_text_full(
                        &item.label,
                        wrap_rect,
                        text_color,
                        font_size,
                        TextAlign::DEFAULT,
                        TextDecoration::None,
                        font_weight,
                        self.mss.font_family.clone(),
                        0.0,
                        None,
                        false,
                    );
                } else {
                    let label = self.fit_text(
                        &item.label,
                        label_rect.size.width - 4.0,
                        font_size,
                        font_weight,
                    );
                    list.push_text_styled_singleline(
                        &label,
                        label_rect,
                        text_color,
                        font_size,
                        TextAlign::DEFAULT,
                        TextDecoration::None,
                        font_weight,
                        self.mss.font_family.clone(),
                    );
                }

                if is_selected {
                    let check_rect = Rect::new(
                        Point::new(
                            adjusted_rect.x() + adjusted_rect.size.width - 28.0,
                            adjusted_rect.y(),
                        ),
                        Size::new(20.0, item_h),
                    );
                    list.push_text_centered("\u{E5CA}", check_rect, popup_accent, font_size);
                }
            }

            if self.item_bounds.is_empty() && !self.query.is_empty() {
                let row = Rect::new(
                    Point::new(inset.x() + 12.0, inset.y()),
                    Size::new((inset.size.width - 24.0).max(0.0), 36.0),
                );
                list.push_text_styled_singleline(
                    &crate::i18n::builtin("dropdown.no_matches", "No matches"),
                    row,
                    popup_muted,
                    font_size,
                    TextAlign::DEFAULT,
                    TextDecoration::None,
                    font_weight,
                    self.mss.font_family.clone(),
                );
            }

            let max_sc = self.max_scroll();
            if max_sc > 0.5 && inset.size.height > 16.0 {
                let total_h = inset.size.height + max_sc;
                let track_pad = 4.0;
                let track_h = (inset.size.height - track_pad * 2.0).max(8.0);
                let thumb_h = ((inset.size.height / total_h) * track_h).clamp(20.0, track_h);
                let frac = (self.scroll_offset / max_sc).clamp(0.0, 1.0);
                let thumb_y = inset.y() + track_pad + frac * (track_h - thumb_h);
                let bar_w = 4.0;
                let bar_x = inset.x() + inset.size.width - bar_w - 3.0;
                let track_rect = Rect::new(
                    Point::new(bar_x, inset.y() + track_pad),
                    Size::new(bar_w, track_h),
                );
                let thumb_rect = Rect::new(
                    Point::new(bar_x, thumb_y),
                    Size::new(bar_w, thumb_h),
                );
                list.push_rect(track_rect, popup_fg.with_alpha(0.07), [2.0; 4]);
                list.push_rect(thumb_rect, popup_fg.with_alpha(0.32), [2.0; 4]);
            }

            list.pop_clip();

            list.end_overlay();
        }
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        if self.disabled {
            return EventResult::Ignored;
        }

        match event {
            Event::MouseMove(pos) => {
                let was_hover_button = self.hover_button;
                self.hover_button = self.bounds.contains(*pos);
                if self.hover_button {
                    ctx.set_cursor(CursorIcon::Pointer);
                }

                if self.is_open {
                    let mut new_hover_item = None;
                    for (item_rect, idx) in &self.item_bounds {
                        let adjusted_rect = Rect::new(
                            Point::new(
                                self.bounds.x() + item_rect.x(),
                                self.bounds.y() + item_rect.y() - self.scroll_offset,
                            ),
                            item_rect.size,
                        );
                        if adjusted_rect.contains(*pos) {
                            new_hover_item = Some(*idx);
                            break;
                        }
                    }

                    if new_hover_item != self.hover_item {
                        self.hover_item = new_hover_item;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
                }

                if self.hover_button != was_hover_button {
                    ctx.request_paint();
                    return EventResult::Handled;
                }

                EventResult::Ignored
            }
            Event::MouseDown { button, position } => {
                if *button == MouseButton::Left {
                    if self.bounds.contains(*position) {
                        if self.is_open {
                            self.close(ctx);
                        } else {
                            self.open(ctx, self.selected_index());
                        }
                        return EventResult::Handled;
                    } else if self.is_open {
                        let hit = self.item_bounds.iter().find_map(|(item_rect, idx)| {
                            Rect::new(
                                Point::new(
                                    self.bounds.x() + item_rect.x(),
                                    self.bounds.y() + item_rect.y() - self.scroll_offset,
                                ),
                                item_rect.size,
                            )
                            .contains(*position)
                            .then_some(*idx)
                        });
                        if hit.is_some_and(|idx| self.choose(idx, ctx)) {
                            return EventResult::Handled;
                        }
                        self.close(ctx);
                        return EventResult::Handled;
                    }
                }
                EventResult::Ignored
            }
            Event::BackPressed => {
                if self.is_open {
                    self.close(ctx);
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::CharInput(ch) if (self.is_open || self.focused) && !ch.is_control() => {
                if !self.is_open {
                    self.open(ctx, self.selected_index());
                }
                if ch.is_whitespace() && self.query.is_empty() {
                    return EventResult::Handled;
                }
                self.query.push(*ch);
                self.apply_query(ctx);
                EventResult::Handled
            }
            Event::KeyDown(key) => {
                if self.is_open {
                    match key {
                        Key::Escape if !self.query.is_empty() => {
                            self.query.clear();
                            self.apply_query(ctx);
                            return EventResult::Handled;
                        }
                        Key::Escape => {
                            self.close(ctx);
                            return EventResult::Handled;
                        }
                        Key::Backspace if !self.query.is_empty() => {
                            self.query.pop();
                            self.apply_query(ctx);
                            return EventResult::Handled;
                        }
                        Key::Up | Key::Down => {
                            self.move_hover(*key == Key::Down);
                            ctx.request_paint();
                            return EventResult::Handled;
                        }
                        Key::Enter => {
                            if let Some(hover) = self.hover_item {
                                if self.choose(hover, ctx) {
                                    return EventResult::Handled;
                                }
                            }
                        }
                        _ => {}
                    }
                } else if self.focused {
                    match key {
                        Key::Enter | Key::Space => {
                            self.open(ctx, self.selected_index());
                            return EventResult::Handled;
                        }
                        Key::Down => {
                            self.open(ctx, None);
                            self.move_hover(true);
                            return EventResult::Handled;
                        }
                        Key::Up => {
                            self.open(ctx, None);
                            self.move_hover(false);
                            return EventResult::Handled;
                        }
                        _ => {}
                    }
                }
                EventResult::Ignored
            }
            Event::FocusGained => {
                self.focused = true;
                ctx.request_paint();
                EventResult::Handled
            }
            Event::FocusLost => {
                self.focused = false;
                if self.is_open {
                    self.close(ctx);
                }
                ctx.request_paint();
                EventResult::Handled
            }
            Event::TouchStart { id, position } => {
                if self.is_open && self.compute_overlay_bounds().contains(*position) {
                    self.touch_drag = Some((*id, *position));
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::TouchMove { id, position } => match self.touch_drag {
                Some((tid, last)) if tid == *id => {
                    if self.is_open {
                        let new_offset = (self.scroll_offset + last.y - position.y)
                            .clamp(0.0, self.max_scroll());
                        if new_offset != self.scroll_offset {
                            self.scroll_offset = new_offset;
                            self.hover_item = None;
                            ctx.request_paint();
                        }
                    }
                    self.touch_drag = Some((tid, *position));
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            },
            Event::TouchEnd { id, .. } => match self.touch_drag {
                Some((tid, _)) if tid == *id => {
                    self.touch_drag = None;
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            },
            Event::MouseWheel { delta, .. } => {
                if self.is_open {
                    let new_offset = (self.scroll_offset - delta).clamp(0.0, self.max_scroll());
                    if new_offset != self.scroll_offset {
                        self.scroll_offset = new_offset;
                        ctx.request_paint();
                        return EventResult::Handled;
                    }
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

    fn explicit_dimensions(
        &self,
        _parent_width: f32,
        _parent_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        let w = self.mss.width.or(self.width).map(|d| d.resolve(1000.0));
        let h = self.mss.height.map(|d| d.resolve(1000.0));
        (w, h)
    }

    fn set_position(&mut self, pos: Point) {
        self.bounds.origin = pos;
        let popup_gap = 4.0;
        if self.opens_upward {
            self.dropdown_bounds.origin =
                Point::new(pos.x, pos.y - self.dropdown_bounds.size.height - popup_gap);
        } else {
            self.dropdown_bounds.origin =
                Point::new(pos.x, pos.y + self.bounds.size.height + popup_gap);
        }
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

    fn mount(&mut self, tree: &mut ElementTree) {
        self.text_measure = tree.text_measure.clone();
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn element_type_name(&self) -> &str {
        "Dropdown"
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
        if let Some(c) = style.get("--popup-background").and_then(|v| v.as_color()) {
            self.mss_popup_bg = Some(mss_color_to_core(c));
        }
        if let Some(c) = style.get("--popup-color").and_then(|v| v.as_color()) {
            self.mss_popup_fg = Some(mss_color_to_core(c));
        }
        if let Some(c) = style.get("--popup-accent").and_then(|v| v.as_color()) {
            self.mss_popup_accent = Some(mss_color_to_core(c));
        }
        if let Some(c) = style.get("--popup-border").and_then(|v| v.as_color()) {
            self.mss_popup_border = Some(mss_color_to_core(c));
        }
        if let Some(c) = style
            .get("--popup-hover-background")
            .and_then(|v| v.as_color())
        {
            self.mss_popup_hover_bg = Some(mss_color_to_core(c));
        }
        if let Some(c) = style.get("--popup-hover-color").and_then(|v| v.as_color()) {
            self.mss_popup_hover_fg = Some(mss_color_to_core(c));
        }
        if let Some(c) = style
            .get("--popup-selected-background")
            .and_then(|v| v.as_color())
        {
            self.mss_popup_selected_bg = Some(mss_color_to_core(c));
        }
        if let Some(c) = style
            .get("--popup-selected-color")
            .and_then(|v| v.as_color())
        {
            self.mss_popup_selected_fg = Some(mss_color_to_core(c));
        }
        if let Some(d) = style.get("--popup-radius").and_then(|v| v.as_dimension()) {
            self.mss_popup_radius = Some(d.resolve(1000.0));
        }
        if let Some(d) = style
            .get("--popup-max-height")
            .and_then(|v| v.as_dimension())
        {
            self.mss_popup_max_height = Some(d.resolve(1000.0));
        }
        if let Some(d) = style
            .get("--popup-min-height")
            .and_then(|v| v.as_dimension())
        {
            self.mss_popup_min_height = Some(d.resolve(1000.0));
        }
        self.mss_popup_wrap = style.get("--popup-wrap").is_some_and(|v| match v {
            crate::mss::StyleValue::Number(n) => *n != 0.0,
            other => other
                .as_string()
                .is_some_and(|s| matches!(s.trim(), "true" | "wrap" | "yes" | "1" | "normal")),
        });
        self.mss_fit_selected = style.get("--fit-selected").is_some_and(|v| match v {
            crate::mss::StyleValue::Number(n) => *n != 0.0,
            other => other
                .as_string()
                .is_some_and(|s| matches!(s.trim(), "true" | "yes" | "1")),
        });
        self.mss_popup_min_width = style.get("--popup-min-width").and_then(|v| v.as_px());
        self.mss_popup_max_width = style.get("--popup-max-width").and_then(|v| v.as_px());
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
        let selected_label = self.get_selected_label();
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::ComboBox,
            state: crate::a11y::NodeState {
                disabled: self.disabled,
                focused: self.focused,
                expanded: Some(self.is_open),
                ..Default::default()
            },
            properties: crate::a11y::NodeProperties {
                value: selected_label,
                placeholder: Some(self.placeholder_text()),
                ..Default::default()
            },
        })
    }
}

impl StyledElement for DropdownElement {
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
