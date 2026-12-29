use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

use web_time::Instant;

use crate::core::{Color, Point, Rect, Size};
use crate::input::{CursorIcon, Event, EventResult, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, MssFields};
use crate::render::{Border, DisplayList};
use crate::widget::context::{EventContext, EventContextExt, TextMeasure, UpdateContext};
use crate::widget::{DirtyFlags, Element, ElementId, ElementTree, StyledElement, Widget};

use super::clipboard_filter;
use super::config::TerminalConfig;
use super::grid::{Cell, CellFlags};
use super::input as kb;
use super::mouse::{self, MouseAction, MouseMode};
use super::palette;
use super::selection::{GridPos, SelectionMode};
use super::session::{SessionState, TerminalSession};
use super::Terminal;

const CURSOR_BLINK_PERIOD: f32 = 1.0;
/// Пикселей дельты колеса на один шаг. Щелчок колеса мыши приходит как
/// 40 px (`LineDelta * 40`) — ровно шаг; тачпад копит мелкие `PixelDelta`,
/// поэтому системная скорость прокрутки на нём действует.
const WHEEL_STEP_PX: f32 = 40.0;
const FALLBACK_BG: Color = Color::new(0.067, 0.067, 0.078, 1.0);
const FALLBACK_FG: Color = Color::new(0.9, 0.91, 0.93, 1.0);
const MIN_CELL_WIDTH: f32 = 2.0;
const TOUCH_SLOP_PX: f32 = 8.0;
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(400);
const FALLBACK_LINK_HOVER: Color = Color::new(0.231, 0.510, 0.965, 1.0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TouchAxis {
    None,
    Horizontal,
    Vertical,
    Free,
}

pub struct TerminalElement {
    id: ElementId,
    config: TerminalConfig,
    bounds: Rect,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss: MssFields,

    session: Option<TerminalSession>,

    cols: u16,
    rows: u16,
    cell_w: f32,
    cell_h: f32,

    text_measure: Option<Arc<dyn TextMeasure>>,
    cursor_blink_origin: Instant,
    cursor_blink_visible: bool,

    rendered_revision: u64,

    left_button_held: bool,
    mouse_down_link: Option<u32>,
    hovered_link: Option<u32>,
    last_click: Option<(Instant, GridPos, u8)>,
    auto_scroll: i32,
    wheel_acc: f32,
    scroll_x_px: f32,
    touch_id: Option<u64>,
    touch_start: Point,
    touch_last: Point,
    touch2_id: Option<u64>,
    touch2_pos: Point,
    pinch_start_dist: f32,
    pinch_start_size: f32,
    touch_dragging: bool,
    touch_axis: TouchAxis,
    touch_selecting: bool,
    touch_x_acc: f32,
    touch_y_acc: f32,
    last_cursor_col: usize,
    last_cursor_row: usize,

    pub(super) scrollbar_fader: crate::widgets::scroll::ScrollbarFader,
    pub(super) scrollbar_interaction: crate::widgets::scroll::ScrollbarInteraction,
    pub(super) command_signal: Option<crate::signal::RwSignal<Option<super::TerminalCommand>>>,

    pub(super) autofocus: bool,
    pub(super) cursor_touch_mode: bool,
    pub(super) focus_request_pending: bool,
    pub(super) key_hook: Option<super::TerminalKeyHook>,
    pub(super) on_font_size: Option<Arc<dyn Fn(f32) + Send + Sync>>,
    pub(super) on_selection_change: Option<Arc<dyn Fn(bool) + Send + Sync>>,
}

impl TerminalElement {
    pub(super) fn new(config: TerminalConfig, session: Option<TerminalSession>) -> Self {
        Self {
            id: ElementId::new(),
            config,
            bounds: Rect::zero(),
            classes: Vec::new(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
            session,
            cols: 80,
            rows: 24,
            cell_w: 8.0,
            cell_h: 16.0,
            text_measure: None,
            cursor_blink_origin: Instant::now(),
            cursor_blink_visible: true,
            rendered_revision: 0,
            left_button_held: false,
            mouse_down_link: None,
            hovered_link: None,
            last_click: None,
            auto_scroll: 0,
            wheel_acc: 0.0,
            scroll_x_px: 0.0,
            touch_id: None,
            touch_start: Point::zero(),
            touch_last: Point::zero(),
            touch2_id: None,
            touch2_pos: Point::zero(),
            pinch_start_dist: 0.0,
            pinch_start_size: 10.0,
            touch_dragging: false,
            touch_axis: TouchAxis::None,
            touch_selecting: false,
            touch_x_acc: 0.0,
            touch_y_acc: 0.0,
            last_cursor_col: 0,
            last_cursor_row: 0,
            scrollbar_fader: crate::widgets::scroll::ScrollbarFader::default(),
            scrollbar_interaction: crate::widgets::scroll::ScrollbarInteraction::default(),
            command_signal: None,
            autofocus: false,
            cursor_touch_mode: false,
            focus_request_pending: false,
            key_hook: None,
            on_font_size: None,
            on_selection_change: None,
        }
    }

    fn refresh_cell_metrics(&mut self) {
        let font_size = self.config.font_size;
        let height = (font_size * self.config.line_height).max(1.0).round();
        let width = if let Some(tm) = self.text_measure.as_ref() {
            tm.measure_text_width_styled(
                "M",
                font_size,
                1,
                false,
                Some(self.config.font_family.as_str()),
            )
        } else {
            (font_size * 0.6).max(MIN_CELL_WIDTH)
        };
        self.cell_w = width.max(MIN_CELL_WIDTH).round();
        self.cell_h = height;
    }

    fn ensure_session(&mut self) {
        if self.session.is_some() {
            return;
        }
        #[cfg(feature = "terminal")]
        match TerminalSession::new(self.config.clone()) {
            Ok(s) => {
                if self.cols >= 1 && self.rows >= 1 {
                    s.resize(self.cols, self.rows);
                }
                self.session = Some(s);
            }
            Err(e) => {
                log::error!("[syngui terminal] open session failed: {e}");
            }
        }
    }

    fn padding_lrtb(&self) -> (f32, f32, f32, f32) {
        (
            self.mss.padding_left.unwrap_or(0.0),
            self.mss.padding_right.unwrap_or(0.0),
            self.mss.padding_top.unwrap_or(0.0),
            self.mss.padding_bottom.unwrap_or(0.0),
        )
    }

    fn inner_origin(&self) -> Point {
        let (l, _, t, _) = self.padding_lrtb();
        Point::new(self.bounds.origin.x + l, self.bounds.origin.y + t)
    }

    fn max_scroll_x_for_cols(&self, grid_cols: usize) -> f32 {
        let (pl, pr, _, _) = self.padding_lrtb();
        let inner_w = (self.bounds.size.width - pl - pr).max(0.0);
        (grid_cols as f32 * self.cell_w - inner_w).max(0.0)
    }

    fn max_scroll_x(&self) -> f32 {
        let Some(s) = self.session.as_ref() else {
            return 0.0;
        };
        let grid_cols = s.with_state_ref(|st| st.grid.cols());
        self.max_scroll_x_for_cols(grid_cols)
    }

    fn clamped_scroll_x(&self) -> f32 {
        self.scroll_x_px.clamp(0.0, self.max_scroll_x())
    }

    fn recompute_size(&mut self) {
        let (pl, pr, pt, pb) = self.padding_lrtb();
        let inner_w = (self.bounds.size.width - pl - pr).max(0.0);
        let inner_h = (self.bounds.size.height - pt - pb).max(0.0);
        let cols = ((inner_w / self.cell_w).floor() as u16).max(1);
        let rows = ((inner_h / self.cell_h).floor() as u16).max(1);
        self.scroll_x_px = self.clamped_scroll_x();
        if let Some(s) = self.session.as_ref() {
            s.with_state(|st| {
                let sb = if st.grid.on_alt() {
                    0
                } else {
                    st.grid.scrollback_len()
                };
                let max_v = (sb + st.grid.rows()).saturating_sub(rows as usize);
                if st.scroll_offset > max_v {
                    st.scroll_offset = max_v;
                }
            });
        }
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        if let Some(s) = self.session.as_ref() {
            s.resize(cols, rows);
        }
    }

    fn default_colors(&self) -> (Color, Color) {
        let fg = self.mss.color.unwrap_or(FALLBACK_FG);
        let bg = self.mss.background_color.unwrap_or(FALLBACK_BG);
        (fg, bg)
    }

    fn link_hover_color(&self) -> Color {
        self.mss.accent_color.unwrap_or(FALLBACK_LINK_HOVER)
    }

    fn point_to_local(&self, p: Point) -> Option<(u16, u16)> {
        if !self.bounds.contains(p) {
            return None;
        }
        if self.cell_w <= 0.0 || self.cell_h <= 0.0 {
            return None;
        }
        let inner = self.inner_origin();
        let dx = p.x - inner.x + self.clamped_scroll_x();
        let dy = p.y - inner.y;
        let max_c = self
            .session
            .as_ref()
            .map(|s| s.with_state_ref(|st| st.grid.cols() as i32))
            .unwrap_or(self.cols as i32)
            .max(1);
        let col = ((dx / self.cell_w).floor() as i32).clamp(0, max_c - 1) as u16;
        let row = ((dy / self.cell_h).floor() as i32).clamp(0, self.rows as i32 - 1) as u16;
        Some((col + 1, row + 1))
    }

    fn point_to_grid(&self, s: &SessionState, p: Point) -> Option<GridPos> {
        if self.cell_w <= 0.0 || self.cell_h <= 0.0 {
            return None;
        }
        let inner = self.inner_origin();
        let scroll_x = self
            .scroll_x_px
            .clamp(0.0, self.max_scroll_x_for_cols(s.grid.cols()));
        let dx = p.x - inner.x + scroll_x;
        let dy = p.y - inner.y;
        let row_in_view = (dy / self.cell_h).floor() as i32;
        let cols = s.grid.cols().max(1) as i32;
        let rows = self.rows as i32;
        let col = (dx / self.cell_w).floor() as i32;
        let col = col.clamp(0, cols.saturating_sub(1)) as u16;
        let row_in_view = row_in_view.clamp(0, rows.saturating_sub(1)) as i32;

        let total = if s.grid.on_alt() {
            s.grid.rows() as i32
        } else {
            s.grid.total_lines() as i32
        };
        let view = rows;
        let off = s.scroll_offset as i32;
        let top_line = (total - view - off).max(0);
        let line = top_line + row_in_view;
        Some(GridPos::new(line, col))
    }

    fn link_at(s: &SessionState, pos: GridPos) -> Option<u32> {
        s.grid
            .cell_at_global(pos.line, pos.col)
            .and_then(|c| c.link_id)
    }

    fn update_click_count(&mut self, pos: GridPos) -> u8 {
        let now = Instant::now();
        let count = match self.last_click {
            Some((prev_t, prev_pos, prev_n))
                if now.duration_since(prev_t) <= MULTI_CLICK_WINDOW
                    && (prev_pos.line - pos.line).abs() <= 1
                    && (prev_pos.col as i32 - pos.col as i32).abs() <= 1
                    && prev_n < 3 =>
            {
                prev_n + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, pos, count));
        count
    }

    pub(super) fn scrollbar_geom_now(&self) -> Option<crate::widgets::scroll::ScrollbarGeom> {
        let s = self.session.as_ref()?;
        s.with_state_ref(|st| {
            if st.grid.on_alt() {
                return None;
            }
            let scrollback = st.grid.scrollback_len();
            if scrollback == 0 {
                return None;
            }
            let total = scrollback + st.grid.rows();
            let content_h = total as f32 * self.cell_h;
            let scroll_y = (scrollback - st.scroll_offset.min(scrollback)) as f32 * self.cell_h;
            Some(crate::widgets::scroll::ScrollbarGeom {
                viewport: self.bounds,
                content_w: 0.0,
                content_h,
                scroll_x: 0.0,
                scroll_y,
            })
        })
    }

    pub(super) fn scrollbar_style_now(&self) -> crate::widgets::scroll::ScrollbarStyle {
        let (default_fg, _) = self.default_colors();
        let fg = self.mss.color.unwrap_or(default_fg);
        self.mss.scrollbar_style(fg)
    }

    pub(super) fn apply_scrollbar_drag_y(&self, new_y_px: f32) -> bool {
        let cell_h = self.cell_h.max(1.0);
        if let Some(s) = self.session.as_ref() {
            let mut changed = false;
            s.with_state(|st| {
                let scrollback = st.grid.scrollback_len();
                let lines_from_top = (new_y_px / cell_h).round() as i64;
                let lines_from_top = lines_from_top.clamp(0, scrollback as i64) as usize;
                let new_off = scrollback.saturating_sub(lines_from_top).min(scrollback);
                if new_off != st.scroll_offset {
                    st.scroll_offset = new_off;
                    changed = true;
                }
            });
            changed
        } else {
            false
        }
    }
}

impl Element for TerminalElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(t) = widget.as_any().downcast_ref::<Terminal>() {
            self.config.font_size = t.config.font_size;
            self.config.font_size_explicit = t.config.font_size_explicit;
            self.config.font_family = t.config.font_family.clone();
            self.config.font_family_explicit = t.config.font_family_explicit;
            self.config.line_height = t.config.line_height;
            self.config.palette = t.config.palette;
            if self.config.scrollback != t.config.scrollback {
                self.config.scrollback = t.config.scrollback;
                if let Some(s) = self.session.as_ref() {
                    s.set_scrollback(t.config.scrollback);
                }
            }
            self.key_hook = t.key_hook.clone();
            self.on_font_size = t.on_font_size.clone();
            self.on_selection_change = t.on_selection_change.clone();

            self.command_signal = t.command_signal;

            if let Some(new_session) = t.session.clone() {
                let was_focused = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.with_state_ref(|st| st.focused));
                let same = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.ptr_eq(&new_session));
                if !same {
                    self.scroll_x_px = 0.0;
                    self.last_cursor_col = 0;
                    self.last_cursor_row = 0;
                    self.touch_selecting = false;
                    self.touch_axis = TouchAxis::None;
                    if was_focused {
                        new_session.with_state(|st| st.focused = true);
                    }
                }
                self.session = Some(new_session);
                self.rendered_revision = 0;
                if self.cols >= 1 && self.rows >= 1 {
                    if let Some(s) = self.session.as_ref() {
                        s.resize(self.cols, self.rows);
                    }
                }
                if t.autofocus {
                    if let Some(s) = self.session.as_ref() {
                        if s.try_consume_autofocus() {
                            self.focus_request_pending = true;
                            s.with_state(|st| st.focused = true);
                        }
                    }
                }
            }
            self.autofocus = t.autofocus;
            self.cursor_touch_mode = t.cursor_touch_mode;

            self.refresh_cell_metrics();
            self.recompute_size();
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let w = self
            .mss
            .width
            .map(|d| d.resolve(constraints.max_width))
            .unwrap_or(constraints.max_width)
            .min(constraints.max_width);
        let h = self
            .mss
            .height
            .map(|d| d.resolve(constraints.max_height))
            .unwrap_or(constraints.max_height)
            .min(constraints.max_height);
        let w = if w.is_finite() { w.max(0.0) } else { 600.0 };
        let h = if h.is_finite() { h.max(0.0) } else { 320.0 };
        self.bounds = Rect::new(self.bounds.origin, Size::new(w, h));
        self.refresh_cell_metrics();
        self.recompute_size();
        Size::new(w, h)
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        let (default_fg, default_bg) = self.default_colors();

        let radius = self
            .mss
            .border_radius
            .map(|d| {
                [
                    d[0].resolve(self.bounds.size.width),
                    d[1].resolve(self.bounds.size.width),
                    d[2].resolve(self.bounds.size.width),
                    d[3].resolve(self.bounds.size.width),
                ]
            })
            .unwrap_or([0.0; 4]);
        let border = self
            .mss
            .border_color
            .map(|bc| Border::new(self.mss.border_width.unwrap_or(0.0), bc))
            .unwrap_or_else(|| Border::new(0.0, Color::TRANSPARENT));
        list.push_rect_bordered(
            self.bounds,
            self.mss.background_color.unwrap_or(default_bg),
            radius,
            border,
        );

        list.push_clip(self.bounds);

        let Some(session) = self.session.as_ref() else {
            list.pop_clip();
            return;
        };

        session.with_state_ref(|s| {
            let view_rows = self.rows as usize;
            let scrollback_len = if s.grid.on_alt() {
                0
            } else {
                s.grid.scrollback_len()
            };
            let total_lines = scrollback_len + s.grid.rows();
            let max_v_scroll = total_lines.saturating_sub(view_rows);
            let scroll_off = s.scroll_offset.min(max_v_scroll);
            let top_line = total_lines.saturating_sub(view_rows + scroll_off);

            let (pl, pr, _, _) = self.padding_lrtb();
            let inner_w = (self.bounds.size.width - pl - pr).max(0.0);
            let content_w = s.grid.cols() as f32 * self.cell_w;
            let max_x = (content_w - inner_w).max(0.0);
            let scroll_x = self.scroll_x_px.clamp(0.0, max_x);

            let raw_origin = self.inner_origin();
            let origin = Point::new(raw_origin.x - scroll_x, raw_origin.y);
            let cell_w = self.cell_w;
            let cell_h = self.cell_h;

            for row_in_view in 0..view_rows {
                let line_idx = top_line + row_in_view;
                if line_idx >= total_lines {
                    break;
                }
                let cells = if line_idx < scrollback_len {
                    s.grid.scrollback_line(line_idx)
                } else {
                    s.grid.line(line_idx - scrollback_len)
                };
                self.draw_line(
                    list,
                    cells,
                    origin,
                    row_in_view,
                    cell_w,
                    cell_h,
                    default_fg,
                    default_bg,
                );
            }

            let has_real_selection = s.selection.range().map(|(a, b)| a != b).unwrap_or(false);
            if has_real_selection {
                let accent = self.mss.accent_color.unwrap_or(default_fg);
                let overlay_color = accent.with_alpha(0.3);
                for row_in_view in 0..view_rows {
                    let global = (top_line + row_in_view) as i32;
                    let row_cells = if (global as usize) < scrollback_len {
                        s.grid.scrollback_line(global as usize)
                    } else if (global as usize) < total_lines {
                        s.grid.line(global as usize - scrollback_len)
                    } else {
                        continue;
                    };
                    if let Some((c0, c1)) = s.selection.cells_in_row(global, row_cells.len()) {
                        let x = origin.x + c0 as f32 * cell_w;
                        let y = origin.y + row_in_view as f32 * cell_h;
                        let w = (c1 - c0 + 1) as f32 * cell_w;
                        let rect = Rect::new(Point::new(x, y), Size::new(w, cell_h));
                        list.push_rect(rect, overlay_color, [0.0; 4]);
                    }
                }
            }

            if scroll_off == 0
                && s.focused
                && self.cursor_blink_visible
                && s.grid.cursor_visible()
            {
                let cursor = s.grid.cursor();
                let cursor_global = scrollback_len + cursor.row;
                if cursor_global >= top_line && cursor_global < top_line + view_rows {
                    let vis_row = cursor_global - top_line;
                    let is_wide = s
                        .grid
                        .line(cursor.row)
                        .get(cursor.col)
                        .is_some_and(|c| c.flags.contains(CellFlags::WIDE));
                    let x = origin.x + cursor.col as f32 * cell_w;
                    let y = origin.y + vis_row as f32 * cell_h;
                    let cursor_w = if is_wide { cell_w * 2.0 } else { cell_w };
                    let cursor_rect = Rect::new(Point::new(x, y), Size::new(cursor_w, cell_h));
                    let cursor_color = self.mss.accent_color.unwrap_or(default_fg);
                    list.push_rect(cursor_rect, cursor_color.with_alpha(0.45), [0.0; 4]);
                }
            }

            if max_x > 0.5 && content_w > 0.0 {
                let track_h = 3.0;
                let track_y = self.bounds.origin.y + self.bounds.size.height - track_h - 1.0;
                let track_w = self.bounds.size.width;
                let thumb_w = ((inner_w / content_w) * track_w).clamp(24.0, track_w);
                let thumb_x =
                    self.bounds.origin.x + (scroll_x / max_x) * (track_w - thumb_w);
                let accent = self.mss.accent_color.unwrap_or(default_fg);
                list.push_rect(
                    Rect::new(
                        Point::new(self.bounds.origin.x, track_y),
                        Size::new(track_w, track_h),
                    ),
                    default_fg.with_alpha(0.12),
                    [1.5; 4],
                );
                list.push_rect(
                    Rect::new(Point::new(thumb_x, track_y), Size::new(thumb_w, track_h)),
                    accent.with_alpha(0.65),
                    [1.5; 4],
                );
            }

            if max_v_scroll > 0 {
                let total = total_lines;
                let content_h = total as f32 * cell_h;
                let scroll_y = max_v_scroll.saturating_sub(scroll_off) as f32 * cell_h;
                let fg = self.mss.color.unwrap_or(default_fg);
                let style = self.mss.scrollbar_style(fg);
                let opacity =
                    crate::widgets::scroll::effective_opacity(&self.scrollbar_fader, &style);
                if opacity > 0.0 {
                    crate::widgets::scroll::render_vertical(
                        list,
                        self.bounds,
                        content_h,
                        scroll_y,
                        &style,
                        &self.scrollbar_fader,
                        opacity,
                    );
                }
            }
        });

        list.pop_clip();
    }

    /// Терминал живёт кадрами: в `animate` он подхватывает новую ревизию
    /// сессии (вывод PTY), мигает курсором, гасит скроллбар и выполняет
    /// команды из `command_signal` (Copy/Paste/Clear контекстного меню).
    /// Без этой заявки точечный реестр анимаций элемент не обходит.
    fn wants_animate_tick(&self) -> bool {
        true
    }

    fn animate(&mut self, dt: Duration) -> bool {
        if self.session.is_none() && self.cols > 0 && self.rows > 0 {
            self.ensure_session();
        }

        let mut dirty = false;

        if let Some(s) = self.session.as_ref() {
            let rev = s.revision();
            if rev != self.rendered_revision {
                self.rendered_revision = rev;
                self.follow_cursor_x();
                self.mark_dirty(DirtyFlags::RENDER);
                dirty = true;
            }
        }

        if let Some(s) = self.session.as_ref() {
            s.with_state(|st| {
                let on_alt_now = st.grid.on_alt();
                if on_alt_now != st.last_on_alt {
                    st.last_on_alt = on_alt_now;
                    st.scroll_offset = 0;
                    if st.selection.is_active() {
                        st.selection.clear();
                    }
                }
            });
        }

        let need_blink = self
            .session
            .as_ref()
            .map(|s| {
                s.with_state_ref(|st| {
                    st.focused && st.scroll_offset == 0 && st.grid.cursor_visible()
                })
            })
            .unwrap_or(false);
        if need_blink {
            let half = CURSOR_BLINK_PERIOD * 0.5;
            let phase = self.cursor_blink_origin.elapsed().as_secs_f32() % CURSOR_BLINK_PERIOD;
            let visible = phase < half;
            if visible != self.cursor_blink_visible {
                self.cursor_blink_visible = visible;
                self.mark_dirty(DirtyFlags::RENDER);
                dirty = true;
            }
            // Будим цикл событий только к следующей смене фазы курсора (~500 мс),
            // вместо 240 Гц вхолостую.
            #[cfg(feature = "winit")]
            {
                let rem = if phase < half {
                    half - phase
                } else {
                    CURSOR_BLINK_PERIOD - phase
                };
                crate::app::request_tick(Duration::from_secs_f32(rem.max(0.016)));
            }
        } else if !self.cursor_blink_visible {
            self.cursor_blink_visible = true;
            self.cursor_blink_origin = Instant::now();
        }

        if self.auto_scroll != 0 {
            if let Some(s) = self.session.as_ref() {
                s.with_state(|st| {
                    if st.selection.mouse_selecting {
                        let max = st.grid.scrollback_len() as i32;
                        let new =
                            (st.scroll_offset as i32 + self.auto_scroll).clamp(0, max) as usize;
                        if new != st.scroll_offset {
                            st.scroll_offset = new;
                        }
                    }
                });
                self.mark_dirty(DirtyFlags::RENDER);
                dirty = true;
            }
        }

        let style = self
            .mss
            .scrollbar_style(self.mss.color.unwrap_or(Color::from_hex("#9CA3AF")));
        if self.scrollbar_fader.tick(dt.as_secs_f32(), &style) {
            self.mark_dirty(DirtyFlags::RENDER);
            dirty = true;
        } else if matches!(style.policy, crate::widgets::scroll::ScrollbarPolicy::Auto)
            && self.scrollbar_fader.opacity > 0.0
            && !self.scrollbar_fader.hovered
            && !self.scrollbar_fader.dragging
        {
            // Пока скроллбар ждёт fade_delay, тикаем без перерисовки (50 мс < 64 мс,
            // так что anim_dt не обрезается и затухание начнётся вовремя).
            #[cfg(feature = "winit")]
            crate::app::request_tick(Duration::from_millis(50));
        }

        if let Some(sig) = self.command_signal {
            if let Some(cmd) = sig.get_untracked() {
                self.process_command(cmd);
                sig.set(None);
                self.mark_dirty(DirtyFlags::RENDER);
                dirty = true;
            }
        }

        // Новые байты из PTY будят цикл через `session::bump_revision`
        // (`request_tick(ZERO)` + `wake_main_thread`), так что в простое
        // возвращаем только `dirty` — без холостых кадров на 240 Гц.
        dirty || self.auto_scroll != 0
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        match event {
            Event::KeyDown(key) => {
                let focused = self
                    .session
                    .as_ref()
                    .map(|s| s.with_state_ref(|st| st.focused))
                    .unwrap_or(false);
                if !focused {
                    return EventResult::Ignored;
                }
                let mods = ctx.modifiers;
                if let Some(hook) = self.key_hook.as_ref() {
                    if hook(*key, mods) {
                        return EventResult::Handled;
                    }
                }
                use crate::input::Key;
                // копирование и вставка как в терминалах: Ctrl+Shift+C/V,
                // Ctrl+Insert / Shift+Insert (и прежние Ctrl+Alt+C/V)
                let copy = (mods.ctrl && (mods.shift || mods.alt) && matches!(key, Key::C))
                    || (mods.ctrl && !mods.shift && matches!(key, Key::Insert));
                let paste = (mods.ctrl && (mods.shift || mods.alt) && matches!(key, Key::V))
                    || (mods.shift && !mods.ctrl && matches!(key, Key::Insert));
                if copy {
                    if let Some(text) = self.collect_selection() {
                        if !text.is_empty() {
                            ctx.copy_to_clipboard(&text);
                        }
                    }
                    return EventResult::Handled;
                }
                if paste {
                    self.do_paste(ctx);
                    self.reset_scroll_offset_if_any(ctx);
                    return EventResult::Handled;
                }
                let app_cursor = self
                    .session
                    .as_ref()
                    .map(|s| s.with_state_ref(|st| st.grid.app_cursor()))
                    .unwrap_or(false);
                if let Some(bytes) = kb::map_key_with_mode(*key, mods, app_cursor) {
                    self.clear_selection_if_any(ctx);
                    self.write_pty(&bytes);
                    self.reset_cursor_blink(ctx);
                    self.reset_scroll_offset_if_any(ctx);
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::CharInput(c) => {
                let focused = self
                    .session
                    .as_ref()
                    .map(|s| s.with_state_ref(|st| st.focused))
                    .unwrap_or(false);
                if !focused {
                    return EventResult::Ignored;
                }
                if c.is_control() {
                    return EventResult::Handled;
                }
                let mods = ctx.modifiers;
                if mods.ctrl && !mods.alt {
                    return EventResult::Handled;
                }
                self.clear_selection_if_any(ctx);
                let bytes = kb::map_char(*c, mods);
                self.write_pty(&bytes);
                self.reset_cursor_blink(ctx);
                self.reset_scroll_offset_if_any(ctx);
                EventResult::Handled
            }

            // Текст от IME (fcitx/ibus, экранная клавиатура телефона).
            Event::ImeCommit(text) => {
                let focused = self
                    .session
                    .as_ref()
                    .map(|s| s.with_state_ref(|st| st.focused))
                    .unwrap_or(false);
                if !focused || text.is_empty() {
                    return EventResult::Ignored;
                }
                self.clear_selection_if_any(ctx);
                self.write_pty(text.as_bytes());
                self.reset_cursor_blink(ctx);
                self.reset_scroll_offset_if_any(ctx);
                EventResult::Handled
            }

            Event::MouseDown { button, position }
                if *button == MouseButton::Left && self.bounds.contains(*position) =>
            {
                if let Some(geom) = self.scrollbar_geom_now() {
                    let style = self.scrollbar_style_now();
                    if self.scrollbar_interaction.try_begin_drag(
                        &mut self.scrollbar_fader,
                        &geom,
                        &style,
                        *position,
                    ) {
                        ctx.request_paint();
                        return EventResult::Captured;
                    }
                }

                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| st.focused = true);
                }
                self.left_button_held = true;
                ctx.request_paint();

                if self.try_forward_mouse(event, ctx) {
                    return EventResult::Handled;
                }

                let pos_grid = self
                    .session
                    .as_ref()
                    .and_then(|s| s.with_state_ref(|st| self.point_to_grid(st, *position)))
                    .unwrap_or_default();
                let link_under = self
                    .session
                    .as_ref()
                    .and_then(|s| s.with_state_ref(|st| Self::link_at(st, pos_grid)));
                self.mouse_down_link = link_under;

                let count = self.update_click_count(pos_grid);
                let mode = if ctx.modifiers.alt {
                    SelectionMode::Block
                } else {
                    match count {
                        2 => SelectionMode::Word,
                        3 => SelectionMode::Line,
                        _ => SelectionMode::Simple,
                    }
                };
                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        st.selection.start(pos_grid, mode);
                        st.selection.mouse_selecting = true;
                        match mode {
                            SelectionMode::Word => st.selection.extend_word(&st.grid),
                            SelectionMode::Line => st.selection.extend_line(&st.grid),
                            _ => {}
                        }
                    });
                }
                ctx.set_cursor(if self.mouse_down_link.is_some() {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Text
                });
                EventResult::Handled
            }

            Event::MouseUp { button, position } if *button == MouseButton::Left => {
                if self
                    .scrollbar_interaction
                    .end_drag(&mut self.scrollbar_fader)
                {
                    self.left_button_held = false;
                    self.auto_scroll = 0;
                    ctx.request_paint();
                    return EventResult::Handled;
                }

                self.left_button_held = false;
                self.auto_scroll = 0;

                if self.try_forward_mouse(event, ctx) {
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| st.selection.mouse_selecting = false);
                    }
                    return EventResult::Handled;
                }

                let (pos, was_dragged, up_link, link_uri) = if let Some(s) = self.session.as_ref() {
                    s.with_state_ref(|st| {
                        let pos = self.point_to_grid(st, *position).unwrap_or_default();
                        let up_link = Self::link_at(st, pos);
                        let was_dragged =
                            st.selection.range().map(|(a, b)| a != b).unwrap_or(false);
                        let uri = up_link.and_then(|id| st.grid.link(id).map(str::to_owned));
                        (pos, was_dragged, up_link, uri)
                    })
                } else {
                    (GridPos::default(), false, None, None)
                };
                let _ = pos;

                if let (Some(down), Some(up)) = (self.mouse_down_link, up_link) {
                    if down == up && !was_dragged {
                        if let Some(uri) = link_uri {
                            if let Err(e) = crate::open_url(&uri) {
                                log::warn!("[syngui terminal] open link `{uri}` failed: {e}");
                            }
                        }
                        if let Some(s) = self.session.as_ref() {
                            s.with_state(|st| st.selection.clear());
                        }
                        ctx.request_paint();
                    }
                }
                self.mouse_down_link = None;
                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| st.selection.mouse_selecting = false);
                }
                EventResult::Handled
            }

            Event::MouseMove(pos) => {
                if self.scrollbar_interaction.dragging() {
                    if let Some(geom) = self.scrollbar_geom_now() {
                        let style = self.scrollbar_style_now();
                        if let Some((new_y, _)) = self.scrollbar_interaction.update_drag(
                            &mut self.scrollbar_fader,
                            &geom,
                            &style,
                            *pos,
                        ) {
                            self.apply_scrollbar_drag_y(new_y);
                            ctx.request_paint();
                            return EventResult::Captured;
                        }
                    }
                }

                if self.try_forward_mouse(event, ctx) {
                    return EventResult::Handled;
                }

                if let Some(geom) = self.scrollbar_geom_now() {
                    let style = self.scrollbar_style_now();
                    if self.bounds.contains(*pos) {
                        if self.scrollbar_interaction.update_hover(
                            &mut self.scrollbar_fader,
                            &geom,
                            &style,
                            *pos,
                            crate::widgets::scroll::SCROLLBAR_HIT_MARGIN,
                        ) {
                            ctx.request_paint();
                        }
                    } else if self
                        .scrollbar_interaction
                        .clear_hover(&mut self.scrollbar_fader)
                    {
                        ctx.request_paint();
                    }
                }

                let mouse_selecting = self
                    .session
                    .as_ref()
                    .map(|s| s.with_state_ref(|st| st.selection.mouse_selecting))
                    .unwrap_or(false);
                if mouse_selecting {
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| {
                            if let Some(grid_pos) = self.point_to_grid(st, *pos) {
                                st.selection.update_cursor(grid_pos);
                            }
                        });
                        ctx.request_paint();
                    }
                    self.auto_scroll = if pos.y < self.bounds.origin.y {
                        1
                    } else if pos.y > self.bounds.origin.y + self.bounds.size.height {
                        -1
                    } else {
                        0
                    };
                    ctx.set_cursor(CursorIcon::Text);
                    return EventResult::Handled;
                }

                if !self.bounds.contains(*pos) {
                    if self.hovered_link.is_some() {
                        self.hovered_link = None;
                        ctx.request_paint();
                    }
                    return EventResult::Ignored;
                }

                let new_link = self
                    .session
                    .as_ref()
                    .and_then(|s| {
                        s.with_state_ref(|st| {
                            let grid_pos = self.point_to_grid(st, *pos)?;
                            Some(Self::link_at(st, grid_pos))
                        })
                    })
                    .flatten();
                if new_link != self.hovered_link {
                    self.hovered_link = new_link;
                    ctx.request_paint();
                }
                ctx.set_cursor(if new_link.is_some() {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Text
                });
                EventResult::Ignored
            }

            Event::MouseWheel {
                delta, position, ..
            } if self.bounds.contains(*position) => {
                if *delta == 0.0 {
                    return EventResult::Ignored;
                }
                if self.wheel_acc != 0.0 && self.wheel_acc.signum() != delta.signum() {
                    self.wheel_acc = 0.0;
                }
                self.wheel_acc += *delta;
                if self.try_forward_mouse(event, ctx) {
                    return EventResult::Handled;
                }
                let lines = self.take_wheel_steps();
                if lines == 0 {
                    return EventResult::Handled;
                }
                let dir_up = lines > 0;
                let lines = lines.abs();

                let (on_alt, alt_scroll, max_v_scroll, cur_off) =
                    if let Some(s) = self.session.as_ref() {
                        s.with_state_ref(|st| {
                            let sb = if st.grid.on_alt() {
                                0
                            } else {
                                st.grid.scrollback_len()
                            };
                            let total = sb + st.grid.rows();
                            (
                                st.grid.on_alt(),
                                st.grid.alt_scroll(),
                                total.saturating_sub(self.rows as usize),
                                st.scroll_offset,
                            )
                        })
                    } else {
                        return EventResult::Ignored;
                    };

                if on_alt && alt_scroll && max_v_scroll == 0 && !ctx.modifiers.shift {
                    let arrow: &[u8] = if dir_up { b"\x1b[A" } else { b"\x1b[B" };
                    let mut payload = Vec::with_capacity(arrow.len() * lines as usize);
                    for _ in 0..lines {
                        payload.extend_from_slice(arrow);
                    }
                    self.write_pty(&payload);
                    return EventResult::Handled;
                }

                let signed = lines * if dir_up { 1 } else { -1 };
                let max = max_v_scroll as i32;
                let new = (cur_off as i32 + signed).clamp(0, max) as usize;
                if new != cur_off {
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| st.scroll_offset = new);
                    }
                    self.scrollbar_fader.flash();
                    ctx.request_paint();
                }
                EventResult::Handled
            }

            Event::LongPress { position }
                if self.bounds.contains(*position) && self.touch2_id.is_none() =>
            {
                let mut selected = false;
                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        st.focused = true;
                        if let Some(gp) = self.point_to_grid(st, *position) {
                            st.selection.start(gp, SelectionMode::Word);
                            st.selection.extend_word(&st.grid);
                            st.selection.mouse_selecting = true;
                            selected = st.selection.is_active();
                        }
                    });
                }
                if selected {
                    self.touch_selecting = true;
                    self.touch_dragging = true;
                    self.notify_selection_change(true);
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }

            Event::TouchStart { id, position } if self.bounds.contains(*position) => {
                if self.touch_id.is_none() {
                    self.touch_id = Some(*id);
                    self.touch_start = *position;
                    self.touch_last = *position;
                    self.touch_dragging = false;
                    self.touch_axis = TouchAxis::None;
                    self.touch_selecting = false;
                    self.touch_x_acc = 0.0;
                    self.touch_y_acc = 0.0;
                    EventResult::Handled
                } else if self.touch2_id.is_none() && self.touch_id != Some(*id) {
                    self.touch2_id = Some(*id);
                    self.touch2_pos = *position;
                    let dist = (self.touch_last.x - position.x)
                        .hypot(self.touch_last.y - position.y)
                        .max(20.0);
                    self.pinch_start_dist = dist;
                    self.pinch_start_size = self.config.font_size;
                    self.touch_dragging = true;
                    self.touch_axis = TouchAxis::None;
                    if self.touch_selecting {
                        self.touch_selecting = false;
                        if let Some(s) = self.session.as_ref() {
                            s.with_state(|st| st.selection.mouse_selecting = false);
                        }
                    }
                    EventResult::Captured
                } else {
                    EventResult::Ignored
                }
            }
            Event::TouchMove { id, position }
                if self.touch_id == Some(*id) || self.touch2_id == Some(*id) =>
            {
                if self.touch2_id.is_some() {
                    if self.touch_id == Some(*id) {
                        self.touch_last = *position;
                    } else {
                        self.touch2_pos = *position;
                    }
                    let dist = (self.touch_last.x - self.touch2_pos.x)
                        .hypot(self.touch_last.y - self.touch2_pos.y)
                        .max(10.0);
                    if self.pinch_start_dist > 1.0 {
                        let raw = (self.pinch_start_size * (dist / self.pinch_start_dist))
                            .clamp(5.0, 22.0);
                        let quantized = (raw * 4.0).round() * 0.25;
                        if (quantized - self.config.font_size).abs() >= 0.24 {
                            self.config.font_size = quantized;
                            self.config.font_size_explicit = true;
                            self.refresh_cell_metrics();
                            self.recompute_size();
                            ctx.request_paint();
                        }
                    }
                    return EventResult::Captured;
                }

                let prev = self.touch_last;
                self.touch_last = *position;

                if self.touch_selecting {
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| {
                            if let Some(gp) = self.point_to_grid(st, *position) {
                                st.selection.update_cursor(gp);
                            }
                        });
                        ctx.request_paint();
                    }
                    return EventResult::Captured;
                }

                if !self.touch_dragging {
                    let dx = position.x - self.touch_start.x;
                    let dy = position.y - self.touch_start.y;
                    if dx.hypot(dy) < TOUCH_SLOP_PX {
                        return EventResult::Handled;
                    }
                    self.touch_dragging = true;
                    let ax = dx.abs();
                    let ay = dy.abs();
                    self.touch_axis = if ax > ay * 1.4 {
                        TouchAxis::Horizontal
                    } else if ay > ax * 1.4 {
                        TouchAxis::Vertical
                    } else {
                        TouchAxis::Free
                    };
                }
                if self.cursor_touch_mode {
                    self.touch_x_acc += position.x - prev.x;
                    self.touch_y_acc += position.y - prev.y;
                    let step_x = 16.0f32;
                    let step_y = 24.0f32;
                    let dx_steps = (self.touch_x_acc / step_x).trunc() as i32;
                    let dy_steps = (self.touch_y_acc / step_y).trunc() as i32;
                    if dx_steps != 0 || dy_steps != 0 {
                        self.touch_x_acc -= dx_steps as f32 * step_x;
                        self.touch_y_acc -= dy_steps as f32 * step_y;
                        let app_cursor = self
                            .session
                            .as_ref()
                            .map(|s| s.with_state_ref(|st| st.grid.app_cursor()))
                            .unwrap_or(false);
                        let mut payload = Vec::new();
                        if dx_steps != 0 {
                            let seq: &[u8] = match (dx_steps > 0, app_cursor) {
                                (true, true) => b"\x1bOC",
                                (true, false) => b"\x1b[C",
                                (false, true) => b"\x1bOD",
                                (false, false) => b"\x1b[D",
                            };
                            for _ in 0..dx_steps.unsigned_abs() {
                                payload.extend_from_slice(seq);
                            }
                        }
                        if dy_steps != 0 {
                            let seq: &[u8] = match (dy_steps > 0, app_cursor) {
                                (true, true) => b"\x1bOB",
                                (true, false) => b"\x1b[B",
                                (false, true) => b"\x1bOA",
                                (false, false) => b"\x1b[A",
                            };
                            for _ in 0..dy_steps.unsigned_abs() {
                                payload.extend_from_slice(seq);
                            }
                        }
                        if !payload.is_empty() {
                            self.write_pty(&payload);
                            self.reset_cursor_blink(ctx);
                            ctx.request_paint();
                        }
                    }
                    return EventResult::Captured;
                }
                let mut changed = false;
                if matches!(self.touch_axis, TouchAxis::Horizontal | TouchAxis::Free) {
                    let max_x = self.max_scroll_x();
                    if max_x > 0.0 {
                        let next_x = (self.scroll_x_px + (prev.x - position.x)).clamp(0.0, max_x);
                        if (next_x - self.scroll_x_px).abs() > 0.1 {
                            self.scroll_x_px = next_x;
                            changed = true;
                        }
                    }
                }
                if matches!(self.touch_axis, TouchAxis::Vertical | TouchAxis::Free) {
                    self.touch_y_acc += position.y - prev.y;
                    let step_px = self.cell_h.max(12.0);
                    let steps = (self.touch_y_acc / step_px).trunc() as i32;
                    if steps != 0 {
                        self.touch_y_acc -= steps as f32 * step_px;
                        if let Some(s) = self.session.as_ref() {
                            let (mouse_mode, mouse_enc, max_v, cur_off) = s.with_state_ref(|st| {
                                let sb = if st.grid.on_alt() {
                                    0
                                } else {
                                    st.grid.scrollback_len()
                                };
                                let total = sb + st.grid.rows();
                                (
                                    st.grid.mouse_mode(),
                                    st.grid.mouse_encoding(),
                                    total.saturating_sub(self.rows as usize),
                                    st.scroll_offset,
                                )
                            });
                            let can_local = max_v > 0
                                && ((steps > 0 && cur_off < max_v) || (steps < 0 && cur_off > 0));
                            if can_local {
                                let new =
                                    (cur_off as i32 + steps).clamp(0, max_v as i32) as usize;
                                if new != cur_off {
                                    s.with_state(|st| st.scroll_offset = new);
                                    self.scrollbar_fader.flash();
                                    changed = true;
                                }
                            } else if mouse_mode != MouseMode::Off {
                                let (col, row) = self.point_to_local(*position).unwrap_or((1, 1));
                                let action = MouseAction::Wheel(if steps > 0 { 1 } else { -1 });
                                if mouse::should_report(mouse_mode, action, false) {
                                    if let Some(seq) = mouse::encode_event(
                                        mouse_enc,
                                        action,
                                        col,
                                        row,
                                        crate::input::Modifiers::empty(),
                                    ) {
                                        let count = steps.unsigned_abs().min(8) as usize;
                                        let mut payload = Vec::with_capacity(seq.len() * count);
                                        for _ in 0..count {
                                            payload.extend_from_slice(&seq);
                                        }
                                        self.write_pty(&payload);
                                    }
                                }
                            }
                        }
                    }
                }
                if changed {
                    ctx.request_paint();
                }
                EventResult::Captured
            }
            Event::TouchEnd { id, position }
                if self.touch_id == Some(*id) || self.touch2_id == Some(*id) =>
            {
                if self.touch2_id == Some(*id) {
                    let pinched = self.pinch_start_dist > 1.0;
                    self.touch2_id = None;
                    self.pinch_start_dist = 0.0;
                    self.touch_axis = TouchAxis::None;
                    self.touch_x_acc = 0.0;
                    self.touch_y_acc = 0.0;
                    if pinched {
                        if let Some(cb) = self.on_font_size.as_ref() {
                            cb(self.config.font_size);
                        }
                    }
                    return EventResult::Handled;
                }
                if self.touch2_id.is_some() {
                    let pinched = self.pinch_start_dist > 1.0;
                    self.touch_id = self.touch2_id.take();
                    self.touch_last = self.touch2_pos;
                    self.touch_start = self.touch2_pos;
                    self.pinch_start_dist = 0.0;
                    self.touch_dragging = true;
                    self.touch_axis = TouchAxis::None;
                    self.touch_x_acc = 0.0;
                    self.touch_y_acc = 0.0;
                    if pinched {
                        if let Some(cb) = self.on_font_size.as_ref() {
                            cb(self.config.font_size);
                        }
                    }
                    return EventResult::Handled;
                }
                let dragged = self.touch_dragging;
                let was_selecting = self.touch_selecting;
                self.touch_id = None;
                self.touch_dragging = false;
                self.touch_axis = TouchAxis::None;
                self.touch_selecting = false;
                self.touch_x_acc = 0.0;
                self.touch_y_acc = 0.0;
                if was_selecting {
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| st.selection.mouse_selecting = false);
                    }
                    if let Some(text) = self.collect_selection() {
                        if !text.is_empty() {
                            ctx.copy_to_clipboard(&text);
                        }
                    }
                    let has_sel = self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.with_state_ref(|st| st.selection.is_active()));
                    self.notify_selection_change(has_sel);
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                if !dragged {
                    let mut move_bytes: Option<Vec<u8>> = None;
                    let mut cleared_sel = false;
                    if let Some(s) = self.session.as_ref() {
                        s.with_state(|st| {
                            let already_focused = st.focused;
                            st.focused = true;
                            if st.selection.is_active() {
                                st.selection.clear();
                                cleared_sel = true;
                                return;
                            }
                            if already_focused
                                && st.scroll_offset == 0
                                && st.grid.mouse_mode() == MouseMode::Off
                            {
                                if let Some(gp) = self.point_to_grid(st, *position) {
                                    let c = st.grid.cursor();
                                    let cur_line = if st.grid.on_alt() {
                                        c.row as i32
                                    } else {
                                        st.grid.scrollback_len() as i32 + c.row as i32
                                    };
                                    if gp.line == cur_line {
                                        let delta = gp.col as isize - c.col as isize;
                                        let count = delta.unsigned_abs();
                                        if count > 0 && count <= 120 {
                                            let seq: &[u8] = match (delta > 0, st.grid.app_cursor())
                                            {
                                                (true, true) => b"\x1bOC",
                                                (true, false) => b"\x1b[C",
                                                (false, true) => b"\x1bOD",
                                                (false, false) => b"\x1b[D",
                                            };
                                            let mut buf = Vec::with_capacity(seq.len() * count);
                                            for _ in 0..count {
                                                buf.extend_from_slice(seq);
                                            }
                                            move_bytes = Some(buf);
                                        }
                                    }
                                }
                            }
                        });
                    }
                    if cleared_sel {
                        self.notify_selection_change(false);
                    }
                    if let Some(bytes) = move_bytes {
                        self.write_pty(&bytes);
                    }
                    ctx.set_virtual_keyboard_visible(true);
                    ctx.set_numeric_keyboard(false);
                    self.reset_cursor_blink(ctx);
                    ctx.request_paint();
                }
                EventResult::Handled
            }

            Event::FocusGained => {
                let send_focus_in = if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        st.focused = true;
                        st.grid.focus_events()
                    })
                } else {
                    false
                };
                if send_focus_in {
                    self.write_pty(b"\x1b[I");
                }
                ctx.set_virtual_keyboard_visible(true);
                ctx.set_numeric_keyboard(false);
                ctx.request_paint();
                EventResult::Handled
            }
            Event::FocusLost => {
                self.left_button_held = false;
                self.auto_scroll = 0;
                self.touch_id = None;
                self.touch2_id = None;
                self.pinch_start_dist = 0.0;
                self.touch_dragging = false;
                self.touch_selecting = false;
                self.touch_x_acc = 0.0;
                self.touch_y_acc = 0.0;
                let send_focus_out = if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        st.focused = false;
                        st.grid.focus_events()
                    })
                } else {
                    false
                };
                if send_focus_out {
                    self.write_pty(b"\x1b[O");
                }
                ctx.set_virtual_keyboard_visible(false);
                ctx.request_paint();
                EventResult::Handled
            }

            _ => EventResult::Ignored,
        }
    }

    /// Каретка — клетка курсора: туда IME ставит окно кандидатов, а на
    /// телефоне фокус терминала показывает экранную клавиатуру.
    fn ime_cursor_area(&self) -> Option<Rect> {
        let s = self.session.as_ref()?;
        let origin = self.inner_origin();
        s.with_state_ref(|st| {
            if !st.focused {
                return None;
            }
            let c = st.grid.cursor();
            Some(Rect::new(
                Point::new(
                    origin.x + c.col as f32 * self.cell_w,
                    origin.y + c.row as f32 * self.cell_h,
                ),
                Size::new(self.cell_w, self.cell_h),
            ))
        })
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
    fn clip_content(&self) -> bool {
        true
    }
    fn wants_tab(&self) -> bool {
        self.session
            .as_ref()
            .map(|s| s.with_state_ref(|st| st.focused))
            .unwrap_or(false)
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        let focused = self
            .session
            .as_ref()
            .map(|s| s.with_state_ref(|st| st.focused))
            .unwrap_or(false);
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::Terminal,
            state: crate::a11y::NodeState {
                focused,
                ..Default::default()
            },
            properties: crate::a11y::NodeProperties::default(),
        })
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
        self.refresh_cell_metrics();
        if self.focus_request_pending {
            if let Some(s) = self.session.as_ref() {
                s.with_state(|st| st.focused = true);
            }
        }
    }

    fn take_focus_request(&mut self) -> bool {
        if self.focus_request_pending {
            self.focus_request_pending = false;
            true
        } else {
            false
        }
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn element_type_name(&self) -> &str {
        "Terminal"
    }

    fn mss(&self) -> Option<&crate::mss::MssFields> {
        Some(&self.mss)
    }
    fn mss_mut(&mut self) -> Option<&mut crate::mss::MssFields> {
        Some(&mut self.mss)
    }

    fn reset_mss_styles(&mut self) {
        self.mss.reset();
    }

    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.mss.apply(style);

        let mut metrics_changed = false;
        if !self.config.font_family_explicit {
            if let Some(ref family) = self.mss.font_family {
                if family != &self.config.font_family {
                    self.config.font_family = family.clone();
                    metrics_changed = true;
                }
            }
        }
        if !self.config.font_size_explicit {
            if let Some(size) = self.mss.font_size {
                let clamped = size.max(6.0);
                if (clamped - self.config.font_size).abs() > f32::EPSILON {
                    self.config.font_size = clamped;
                    metrics_changed = true;
                }
            }
        }
        if metrics_changed {
            self.refresh_cell_metrics();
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
}

impl TerminalElement {
    fn write_pty(&self, bytes: &[u8]) {
        if let Some(s) = self.session.as_ref() {
            s.write(bytes);
        }
    }

    /// При наборе текста курсор остаётся видимым и не мигает, пока пользователь
    /// печатает.
    fn reset_cursor_blink(&mut self, ctx: &mut EventContext) {
        self.cursor_blink_origin = Instant::now();
        if !self.cursor_blink_visible {
            self.cursor_blink_visible = true;
            ctx.request_paint();
        }
    }

    fn reset_scroll_offset_if_any(&self, ctx: &mut EventContext) {
        if let Some(s) = self.session.as_ref() {
            let view_rows = (self.rows as usize).max(1);
            let changed = s.with_state(|st| {
                let sb = if st.grid.on_alt() {
                    0
                } else {
                    st.grid.scrollback_len()
                };
                let total = sb + st.grid.rows();
                let max_v = total.saturating_sub(view_rows);
                let cur_global = sb + st.grid.cursor().row;
                let top = total.saturating_sub(view_rows + st.scroll_offset.min(max_v));
                let target = if cur_global < top {
                    total.saturating_sub(view_rows + cur_global).min(max_v)
                } else if cur_global >= top + view_rows {
                    total.saturating_sub(cur_global + 1).min(max_v)
                } else {
                    st.scroll_offset.min(max_v)
                };
                if st.scroll_offset != target {
                    st.scroll_offset = target;
                    true
                } else {
                    false
                }
            });
            if changed {
                ctx.request_paint();
            }
        }
    }

    fn notify_selection_change(&self, active: bool) {
        if let Some(cb) = self.on_selection_change.as_ref() {
            cb(active);
        }
    }

    fn follow_cursor_x(&mut self) {
        let Some(s) = self.session.as_ref() else {
            return;
        };
        let view_rows = (self.rows as usize).max(1);
        let (focused, cur_col, cur_row, grid_cols) = s.with_state(|st| {
            let c = st.grid.cursor();
            let sb = if st.grid.on_alt() {
                0
            } else {
                st.grid.scrollback_len()
            };
            let total = sb + st.grid.rows();
            let max_v = total.saturating_sub(view_rows);
            if st.focused && (c.col != self.last_cursor_col || c.row != self.last_cursor_row) {
                let cur_global = sb + c.row;
                let cur_off = st.scroll_offset.min(max_v);
                let top = total.saturating_sub(view_rows + cur_off);
                if cur_global < top {
                    st.scroll_offset = total.saturating_sub(view_rows + cur_global).min(max_v);
                } else if cur_global >= top + view_rows {
                    st.scroll_offset = total.saturating_sub(cur_global + 1).min(max_v);
                }
            }
            (st.focused, c.col, c.row, st.grid.cols())
        });
        let prev_col = self.last_cursor_col;
        let prev_row = self.last_cursor_row;
        self.last_cursor_col = cur_col;
        self.last_cursor_row = cur_row;
        if !focused || (cur_col == prev_col && cur_row == prev_row) || self.cell_w <= 0.0 {
            return;
        }
        let max_x = self.max_scroll_x_for_cols(grid_cols);
        if max_x <= 0.5 {
            self.scroll_x_px = 0.0;
            return;
        }
        let (pl, pr, _, _) = self.padding_lrtb();
        let inner_w = (self.bounds.size.width - pl - pr).max(1.0);
        let cx = cur_col as f32 * self.cell_w;
        let margin = (self.cell_w * 3.0).min(inner_w * 0.25);
        if cx + self.cell_w + margin > self.scroll_x_px + inner_w {
            self.scroll_x_px = (cx + self.cell_w + margin - inner_w).clamp(0.0, max_x);
        } else if cx < self.scroll_x_px + margin {
            self.scroll_x_px = (cx - margin).clamp(0.0, max_x);
        }
    }

    fn clear_selection_if_any(&self, ctx: &mut EventContext) {
        if let Some(s) = self.session.as_ref() {
            let changed = s.with_state(|st| {
                if st.selection.is_active() {
                    st.selection.clear();
                    true
                } else {
                    false
                }
            });
            if changed {
                self.notify_selection_change(false);
                ctx.request_paint();
            }
        }
    }

    fn collect_selection(&self) -> Option<String> {
        self.session
            .as_ref()
            .and_then(|s| s.with_state_ref(|st| st.selection.collect_text(&st.grid)))
    }

    fn process_command(&mut self, cmd: super::TerminalCommand) {
        use super::TerminalCommand as C;
        match cmd {
            C::Copy => {
                if let Some(text) = self.collect_selection() {
                    if !text.is_empty() {
                        crate::clipboard::copy(&text);
                    }
                }
            }
            C::Paste => {
                if let Some(text) = crate::clipboard::paste() {
                    self.paste_text(&text);
                }
            }
            C::Clear => {
                self.write_pty(b"\x1b[H\x1b[2J");
            }
            C::SelectAll => {
                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        let grid = &st.grid;
                        let mut sel = std::mem::take(&mut st.selection);
                        sel.select_all(grid);
                        st.selection = sel;
                    });
                    self.notify_selection_change(true);
                }
            }
            C::ClearSelection => {
                if let Some(s) = self.session.as_ref() {
                    s.with_state(|st| {
                        st.selection.clear();
                        st.selection.mouse_selecting = false;
                    });
                    self.notify_selection_change(false);
                }
            }
        }
    }

    fn do_paste(&mut self, ctx: &mut EventContext) {
        if let Some(text) = ctx.paste_from_clipboard() {
            self.paste_text(&text);
        }
    }

    fn paste_text(&self, text: &str) {
        let cleaned = clipboard_filter::sanitize_paste(text);
        let bracketed = self
            .session
            .as_ref()
            .map(|s| s.with_state_ref(|st| st.grid.bracketed_paste()))
            .unwrap_or(false);
        let bytes = if bracketed {
            clipboard_filter::wrap_bracketed(&cleaned)
        } else {
            cleaned.into_bytes()
        };
        self.write_pty(&bytes);
    }

    /// Забирает из накопителя колеса целые шаги (знак — направление,
    /// плюс — вверх); остаток копится до следующего события.
    fn take_wheel_steps(&mut self) -> i32 {
        let steps = (self.wheel_acc / WHEEL_STEP_PX).trunc();
        self.wheel_acc -= steps * WHEEL_STEP_PX;
        steps as i32
    }

    fn try_forward_mouse(&mut self, event: &Event, ctx: &EventContext) -> bool {
        let (mode, encoding) = if let Some(s) = self.session.as_ref() {
            s.with_state_ref(|st| (st.grid.mouse_mode(), st.grid.mouse_encoding()))
        } else {
            return false;
        };
        if mode == MouseMode::Off {
            return false;
        }
        if ctx.modifiers.shift {
            return false;
        }
        let (point, action) = match event {
            Event::MouseDown { button, position } => {
                let (col, row) = match self.point_to_local(*position) {
                    Some(v) => v,
                    None => return false,
                };
                if !mouse::should_report(mode, MouseAction::Press(*button), self.left_button_held) {
                    return false;
                }
                ((col, row), MouseAction::Press(*button))
            }
            Event::MouseUp { button, position } => {
                let (col, row) = match self.point_to_local(*position) {
                    Some(v) => v,
                    None => return false,
                };
                if !mouse::should_report(mode, MouseAction::Release(*button), self.left_button_held)
                {
                    return false;
                }
                ((col, row), MouseAction::Release(*button))
            }
            Event::MouseMove(p) => {
                let (col, row) = match self.point_to_local(*p) {
                    Some(v) => v,
                    None => return false,
                };
                let action = MouseAction::Motion {
                    button: if self.left_button_held {
                        Some(MouseButton::Left)
                    } else {
                        None
                    },
                };
                if !mouse::should_report(mode, action, self.left_button_held) {
                    return false;
                }
                ((col, row), action)
            }
            Event::MouseWheel { position, .. } => {
                let (col, row) = match self.point_to_local(*position) {
                    Some(v) => v,
                    None => return false,
                };
                let dir = if self.wheel_acc > 0.0 { 1 } else { -1 };
                let action = MouseAction::Wheel(dir);
                if !mouse::should_report(mode, action, self.left_button_held) {
                    return false;
                }
                let steps = self.take_wheel_steps().unsigned_abs();
                for _ in 0..steps {
                    if let Some(bytes) =
                        mouse::encode_event(encoding, action, col, row, ctx.modifiers)
                    {
                        self.write_pty(&bytes);
                    }
                }
                return true;
            }
            _ => return false,
        };

        let bytes = mouse::encode_event(encoding, action, point.0, point.1, ctx.modifiers);
        if let Some(bytes) = bytes {
            self.write_pty(&bytes);
            true
        } else {
            true
        }
    }

    fn draw_line(
        &self,
        list: &mut DisplayList,
        cells: &[Cell],
        origin: Point,
        row_in_view: usize,
        cell_w: f32,
        cell_h: f32,
        default_fg: Color,
        default_bg: Color,
    ) {
        let y = origin.y + row_in_view as f32 * cell_h;

        let row_text: String = cells
            .iter()
            .filter(|c| !c.flags.contains(CellFlags::WIDE_SPACER))
            .map(|c| c.ch)
            .collect();
        let bbox_sample: &str = if row_text.trim().is_empty() {
            "Mgyqlj"
        } else {
            row_text.as_str()
        };

        let effective_bg = |c: &Cell| -> Color {
            if c.flags.contains(CellFlags::REVERSE) {
                palette::resolve(
                    c.fg,
                    default_fg,
                    default_bg,
                    true,
                    self.config.palette.as_ref(),
                )
            } else {
                palette::resolve(
                    c.bg,
                    default_fg,
                    default_bg,
                    false,
                    self.config.palette.as_ref(),
                )
            }
        };
        let mut col = 0;
        while col < cells.len() {
            let bg = effective_bg(&cells[col]);
            let mut span_end = col + 1;
            while span_end < cells.len() && effective_bg(&cells[span_end]) == bg {
                span_end += 1;
            }
            if bg != default_bg {
                let rect = Rect::new(
                    Point::new(origin.x + col as f32 * cell_w, y),
                    Size::new((span_end - col) as f32 * cell_w, cell_h),
                );
                list.push_rect(rect, bg, [0.0; 4]);
            }
            col = span_end;
        }

        let mut buf = String::with_capacity(4);
        for (col, cell) in cells.iter().enumerate() {
            if cell.ch == ' ' || cell.flags.contains(CellFlags::WIDE_SPACER) {
                continue;
            }
            let mut fg = palette::resolve(
                cell.fg,
                default_fg,
                default_bg,
                true,
                self.config.palette.as_ref(),
            );
            let mut bg_for_reverse = palette::resolve(
                cell.bg,
                default_fg,
                default_bg,
                false,
                self.config.palette.as_ref(),
            );
            if cell.flags.contains(CellFlags::REVERSE) {
                std::mem::swap(&mut fg, &mut bg_for_reverse);
                // Фон терминала бывает полупрозрачным (непрозрачность окна) —
                // буквы цветом фона на инверсии вышли бы невидимыми.
                fg = fg.with_alpha(1.0);
            }
            if cell.flags.contains(CellFlags::FAINT) {
                fg = fg.with_alpha(fg.a * 0.6);
            }
            let weight = if cell.flags.contains(CellFlags::BOLD) {
                700
            } else {
                400
            };

            let w = if cell.flags.contains(CellFlags::WIDE) {
                cell_w * 2.0
            } else {
                cell_w
            };
            let rect = Rect::new(
                Point::new(origin.x + col as f32 * cell_w, y),
                Size::new(w, cell_h),
            );
            buf.clear();
            buf.push(cell.ch);
            list.push_text_with_bbox(
                buf.as_str(),
                rect,
                fg,
                self.config.font_size,
                crate::mss::TextAlign::DEFAULT,
                Default::default(),
                weight,
                Some(self.config.font_family.clone()),
                bbox_sample,
            );
        }

        let mut col = 0;
        while col < cells.len() {
            let start_cell = &cells[col];
            if let Some(link_id) = start_cell.link_id {
                if !start_cell.flags.contains(CellFlags::UNDERLINE) {
                    let start = col;
                    let mut end = col + 1;
                    while end < cells.len() && cells[end].link_id == Some(link_id) {
                        end += 1;
                    }
                    let fg = palette::resolve(
                        start_cell.fg,
                        default_fg,
                        default_bg,
                        true,
                        self.config.palette.as_ref(),
                    );
                    let is_hovered = Some(link_id) == self.hovered_link;
                    let underline_color = if is_hovered {
                        self.link_hover_color()
                    } else {
                        fg.with_alpha(fg.a * 0.7)
                    };
                    let thickness = if is_hovered { 2.0 } else { 1.0 };
                    let underline_y = y + cell_h - thickness - 1.0;
                    let underline_rect = Rect::new(
                        Point::new(origin.x + start as f32 * cell_w, underline_y),
                        Size::new((end - start) as f32 * cell_w, thickness),
                    );
                    list.push_rect(underline_rect, underline_color, [0.0; 4]);
                    col = end;
                    continue;
                }
            }
            col += 1;
        }
    }
}

impl StyledElement for TerminalElement {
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

#[allow(dead_code)]
fn _any_anchor(_a: &dyn Any) {}
