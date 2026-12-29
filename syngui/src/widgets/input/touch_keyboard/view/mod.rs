use super::layout::{self, TouchAction, TouchKey, TouchModifier, HIDE_ICON, LANGS};
use super::{AltPopup, ShiftState, TouchKeyboardState};
use crate::core::Point;
use crate::input::{haptic, Haptic, Key};
use crate::layout::{CrossAxisAlignment, MainAxisAlignment};
use crate::mss::StyleValue;
use crate::widget::{Text, Widget, WidgetExt};
use crate::widgets::containers::{
    Column, DecoratedBox, GestureDetector, Padding, Positioned, Reactive, Row, Stack,
};
use crate::widgets::visual::Icon;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const GAP: f32 = 4.0;
const KEY_H: f32 = 46.0;
const MIN_KEY_H: f32 = 34.0;
const FN_H: f32 = 34.0;
const FN_PAD: f32 = 4.0;
const FN_SEP: f32 = 5.0;
const MAX_SHARE: f32 = 0.44;
const POP_H: f32 = 56.0;
const POP_MIN_W: f32 = 46.0;
const POP_GAP: f32 = 6.0;
const POP_LINGER_MS: u64 = 110;
const GRIP_H: f32 = 32.0;
const GRIP_BTN: f32 = 28.0;
const GRIP_BTN_W: f32 = 36.0;
const FLOAT_MARGIN: f32 = 10.0;
const FLOAT_SHARE: f32 = 0.88;
const FLOAT_MIN_W: f32 = 320.0;
const FLOAT_MAX_W: f32 = 760.0;

static REPEAT_GEN: AtomicU64 = AtomicU64::new(0);
static POPUP_GEN: AtomicU64 = AtomicU64::new(0);

fn show_popup(kb: TouchKeyboardState, label: String, rect: [f32; 4]) {
    POPUP_GEN.fetch_add(1, Ordering::SeqCst);
    kb.popup.set(Some((label, rect)));
}

fn hide_popup_now(kb: TouchKeyboardState) {
    POPUP_GEN.fetch_add(1, Ordering::SeqCst);
    kb.popup.set(None);
}

fn hide_popup_linger(kb: TouchKeyboardState) {
    let gen = POPUP_GEN.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(POP_LINGER_MS));
        if POPUP_GEN.load(Ordering::SeqCst) == gen {
            crate::async_runtime::run_on_main_thread(move || {
                if POPUP_GEN.load(Ordering::SeqCst) == gen {
                    kb.popup.set(None);
                }
            });
        }
    });
}

thread_local! {
    static LONG_FIRED: Cell<bool> = const { Cell::new(false) };
    static DRAG_ORIGIN: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
}

fn stop_repeat() {
    REPEAT_GEN.fetch_add(1, Ordering::SeqCst);
}

fn start_repeat(kb: TouchKeyboardState, key: Key) {
    let gen = REPEAT_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(380));
        while REPEAT_GEN.load(Ordering::SeqCst) == gen {
            let mods = kb.current_modifiers(false);
            super::emit_key(key, mods);
            std::thread::sleep(Duration::from_millis(55));
        }
    });
}

fn calc_key_height(rows_count: usize, fn_rows_open: bool) -> f32 {
    let vp_h = crate::viewport::viewport_size().get().height;
    if vp_h <= 0.0 {
        return KEY_H;
    }
    let fn_extra = if fn_rows_open {
        let fn_n = layout::fn_rows().len() as f32;
        FN_H * fn_n + GAP * (fn_n - 1.0) + FN_PAD * 2.0 + FN_SEP
    } else {
        0.0
    };
    let n = rows_count.max(1) as f32;
    let fixed = 14.0 + FN_H + FN_SEP + GAP * (n - 1.0) + fn_extra;
    ((vp_h * MAX_SHARE - fixed) / n).clamp(MIN_KEY_H, KEY_H)
}

fn float_rect(kb: TouchKeyboardState) -> [f32; 4] {
    let vp = crate::viewport::viewport_size().get_untracked();
    let vw = vp.width.max(360.0);
    let w = (vw * FLOAT_SHARE)
        .clamp(FLOAT_MIN_W, FLOAT_MAX_W)
        .min((vw - 2.0 * FLOAT_MARGIN).max(200.0));
    let fn_open = kb.fn_rows.get_untracked();
    let num_row = kb.number_row.get_untracked();
    let rows_n = if num_row { 5 } else { 4 };
    let kh = calc_key_height(rows_n, fn_open);
    let mut h = 14.0 + FN_H + FN_SEP + kh * rows_n as f32 + GAP * (rows_n as f32 - 1.0);
    if fn_open {
        let fn_n = layout::fn_rows().len() as f32;
        h += FN_H * fn_n + GAP * (fn_n - 1.0) + FN_PAD * 2.0 + FN_SEP;
    }
    let total_h = GRIP_H + h;
    let p = kb.pos.get_untracked();
    let max_x = (vw - w - FLOAT_MARGIN).max(FLOAT_MARGIN);
    let max_y = (vp.height.max(600.0) - total_h - FLOAT_MARGIN).max(FLOAT_MARGIN);
    let (x, y) = if p.x < 0.0 && p.y < 0.0 {
        (((vw - w) / 2.0).max(FLOAT_MARGIN), max_y)
    } else {
        (p.x.clamp(FLOAT_MARGIN, max_x), p.y.clamp(FLOAT_MARGIN, max_y))
    };
    [x, y, w, total_h]
}

fn keys_panel(kb: TouchKeyboardState) -> Box<dyn Widget> {
    let page = kb.page.get();
    let lang_idx = kb.lang.get() % LANGS.len();
    let lang = &LANGS[lang_idx];
    let shift = kb.shift.get();
    let ctrl = kb.ctrl.get();
    let alt = kb.alt.get();
    let sup = kb.sup.get();
    let fn_rows_open = kb.fn_rows.get();
    let floating = kb.floating.get();
    let number_row = kb.number_row.get();

    let rows = layout::rows(page, lang, number_row);
    let key_h = calc_key_height(rows.len(), fn_rows_open);

    let mut main = Column::new().gap(GAP);
    for row in rows {
        main = main.child(row_widget(kb, row, shift, ctrl, alt, sup, floating, key_h));
    }

    let mut extra = Column::new().gap(GAP);
    if fn_rows_open {
        for row in layout::fn_rows() {
            extra = extra.child(row_widget(kb, row, shift, ctrl, alt, sup, floating, FN_H));
        }
    }
    extra = extra.child(row_widget(
        kb,
        layout::toolbar(),
        shift,
        ctrl,
        alt,
        sup,
        floating,
        FN_H,
    ));

    let pad = if fn_rows_open { FN_PAD } else { 0.0 };
    let bar_class = if fn_rows_open { "tkb-fn-panel" } else { "tkb-bar" };

    let col = Column::new()
        .gap(0.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .child(
            DecoratedBox::new()
                .preserves_focus(true)
                .child(extra)
                .class(bar_class)
                .style("padding", StyleValue::px(pad)),
        )
        .child(DecoratedBox::new().style("height", StyleValue::px(FN_SEP)))
        .child(main);

    Box::new(
        DecoratedBox::new()
            .preserves_focus(true)
            .child(col)
            .class("tkb-root"),
    )
}

pub fn build_keyboard(kb: TouchKeyboardState) -> Box<dyn Widget> {
    Box::new(
        DecoratedBox::new()
            .preserves_focus(true)
            .child(Reactive::new(move || -> Vec<Box<dyn Widget>> {
                if !kb.visible.get() || kb.floating.get() {
                    if !kb.visible.get_untracked() {
                        stop_repeat();
                    }
                    return Vec::new();
                }
                vec![keys_panel(kb)]
            })),
    )
}

fn grip_view(kb: TouchKeyboardState) -> Box<dyn Widget> {
    let side = (GRIP_BTN_W - GRIP_BTN) / 2.0;
    let top = (GRIP_H - GRIP_BTN) / 2.0;
    let hide = GestureDetector::new()
        .child(
            Padding::only(side, top, side, top).child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Icon::new(HIDE_ICON).class("tkb-grip-icon"))
                    .class("tkb-grip-btn")
                    .style("width", StyleValue::px(GRIP_BTN))
                    .style("height", StyleValue::px(GRIP_BTN)),
            ),
        )
        .on_click(move || super::set_visible(false))
        .style("width", StyleValue::px(GRIP_BTN_W));

    let drag_handle = GestureDetector::new()
        .on_pan_start(move |_| {
            haptic(Haptic::Tick);
            let [x, y, _, _] = float_rect(kb);
            DRAG_ORIGIN.with(|d| d.set(Some((x, y))));
        })
        .on_pan_update(move |u| {
            let Some((ox, oy)) = DRAG_ORIGIN.with(|d| d.get()) else {
                return;
            };
            let vp = crate::viewport::viewport_size().get_untracked();
            let [_, _, w, h] = float_rect(kb);
            let nx = (ox + u.total.x).clamp(FLOAT_MARGIN, (vp.width - w - FLOAT_MARGIN).max(FLOAT_MARGIN));
            let ny = (oy + u.total.y).clamp(FLOAT_MARGIN, (vp.height - h - FLOAT_MARGIN).max(FLOAT_MARGIN));
            kb.pos.set(Point::new(nx, ny));
        })
        .on_pan_end(move |_| {
            DRAG_ORIGIN.with(|d| d.set(None));
        })
        .child(
            Row::new()
                .main_axis_alignment(MainAxisAlignment::Center)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .child(DecoratedBox::new().class("tkb-grip-pill"))
                .class("tkb-fill"),
        )
        .style("flex-grow", 1.0_f32);

    Box::new(
        DecoratedBox::new().preserves_focus(true).child(
            Row::new()
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .height(GRIP_H)
                .child(DecoratedBox::new().style("width", StyleValue::px(GRIP_BTN_W)))
                .child(drag_handle)
                .child(hide)
                .class("tkb-grip"),
        ),
    )
}

pub fn build_overlay(kb: TouchKeyboardState) -> Box<dyn Widget> {
    let floating_panel = Reactive::new(move || -> Vec<Box<dyn Widget>> {
        if !kb.visible.get() || !kb.floating.get() {
            return Vec::new();
        }
        let _ = kb.fn_rows.get();
        let _ = kb.number_row.get();
        let _ = crate::viewport::viewport_size().get();
        let _ = kb.pos.get();
        let [x, y, w, h] = float_rect(kb);
        let body = DecoratedBox::new()
            .preserves_focus(true)
            .child(
                Column::new()
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(grip_view(kb))
                    .child(keys_panel(kb)),
            )
            .class("tkb-float")
            .style("width", StyleValue::px(w))
            .style("height", StyleValue::px(h));
        vec![Box::new(Positioned::new(body).at(x, y).fixed())]
    });

    let popup = Reactive::new(move || -> Vec<Box<dyn Widget>> {
        if !kb.visible.get() {
            return Vec::new();
        }
        let Some((label, [x, y, w, _h])) = kb.popup.get() else {
            return Vec::new();
        };
        let pw = (w * 1.35).max(POP_MIN_W);
        let vw = crate::viewport::viewport_size().get_untracked().width.max(pw + 4.0);
        let left = (x + w / 2.0 - pw / 2.0).clamp(2.0, (vw - pw - 2.0).max(2.0));
        let top = (y - POP_H - POP_GAP).max(4.0);
        let bubble = DecoratedBox::new()
            .preserves_focus(true)
            .child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(label).class("tkb-pop-label"))
                    .class("tkb-fill"),
            )
            .class("tkb-pop")
            .style("width", StyleValue::px(pw))
            .style("height", StyleValue::px(POP_H));
        vec![Box::new(Positioned::new(bubble).at(left, top).fixed())]
    });

    let alts = Reactive::new(move || -> Vec<Box<dyn Widget>> {
        if !kb.visible.get() {
            return Vec::new();
        }
        let Some(a) = kb.alts.get() else {
            return Vec::new();
        };
        let mut row = Row::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .height(POP_H);
        for (i, s) in a.alts.iter().enumerate() {
            row = row.child(
                Row::new()
                    .main_axis_alignment(MainAxisAlignment::Center)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .child(Text::new(s.clone()).class("tkb-alt-label"))
                    .class(if i == a.sel {
                        "tkb-alt tkb-alt-sel"
                    } else {
                        "tkb-alt"
                    })
                    .style("width", StyleValue::px(a.cell)),
            );
        }
        let bar = DecoratedBox::new()
            .preserves_focus(true)
            .child(row)
            .class("tkb-pop");
        vec![Box::new(Positioned::new(bar).at(a.left, a.top).fixed())]
    });

    Box::new(
        Stack::new()
            .child(floating_panel)
            .child(popup)
            .child(alts),
    )
}

fn row_widget(
    kb: TouchKeyboardState,
    keys: Vec<TouchKey>,
    shift: ShiftState,
    ctrl: bool,
    alt: bool,
    sup: bool,
    floating: bool,
    height: f32,
) -> impl Widget {
    let mut row = Row::new()
        .gap(GAP)
        .height(height)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
    for key in keys {
        row = row.child(key_widget(kb, key, shift, ctrl, alt, sup, floating));
    }
    row
}

fn key_widget(
    kb: TouchKeyboardState,
    key: TouchKey,
    shift: ShiftState,
    ctrl: bool,
    alt: bool,
    sup: bool,
    floating: bool,
) -> Box<dyn Widget> {
    let upper = shift != ShiftState::Off && key.is_letter();
    let label = match (&key.shifted, upper) {
        (Some(s), true) => s.clone(),
        _ => key.label.clone(),
    };

    let active = match key.action {
        TouchAction::Modifier(TouchModifier::Shift) => shift != ShiftState::Off,
        TouchAction::Modifier(TouchModifier::Ctrl) => ctrl,
        TouchAction::Modifier(TouchModifier::Alt) => alt,
        TouchAction::Modifier(TouchModifier::Super) => sup,
        TouchAction::Fn => kb.fn_rows.get_untracked(),
        TouchAction::Float => floating,
        _ => false,
    };

    let mut class = key.class.to_string();
    if active {
        class.push_str(" tkb-active");
    }
    if shift == ShiftState::Lock && matches!(key.action, TouchAction::Modifier(TouchModifier::Shift))
    {
        class.push_str(" tkb-lock");
    }

    let width = key.width;
    let action = key.action;
    if action == TouchAction::Spacer {
        return Box::new(
            DecoratedBox::new()
                .preserves_focus(true)
                .class("tkb-spacer")
                .style("flex-grow", width),
        );
    }

    let hint = key.hint.clone();
    let long = key.long;
    let char_key = key.is_char();
    let label_shown = label.clone();

    let is_icon = !label.is_empty()
        && label
            .chars()
            .all(|c| ('\u{E000}'..='\u{F8FF}').contains(&c));
    let glyph: Box<dyn Widget> = if is_icon {
        Box::new(Icon::new(label).class("tkb-icon"))
    } else {
        Box::new(Text::new(label).class("tkb-label"))
    };

    let centered = Row::new()
        .main_axis_alignment(MainAxisAlignment::Center)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .child(glyph)
        .class("tkb-fill");

    let inner: Box<dyn Widget> = match hint {
        Some(h) => Box::new(
            Stack::new().child(centered).child(
                Column::new()
                    .main_axis_alignment(MainAxisAlignment::Start)
                    .cross_axis_alignment(CrossAxisAlignment::End)
                    .child(Padding::only(0.0, 2.0, 4.0, 0.0).child(Text::new(h).class("tkb-hint")))
                    .class("tkb-fill"),
            ),
        ),
        None => Box::new(centered),
    };

    let body = DecoratedBox::new()
        .preserves_focus(true)
        .child(inner)
        .class(class);

    let mut gd = GestureDetector::new().child(body);
    match action {
        TouchAction::Special {
            key: special_key,
            repeat: true,
        } => {
            gd = gd
                .on_press(move |_| {
                    haptic(Haptic::Tick);
                    stop_repeat();
                    let mods = kb.current_modifiers(false);
                    super::emit_key(special_key, mods);
                    start_repeat(kb, special_key);
                })
                .on_release(move |_| {
                    stop_repeat();
                    kb.release_oneshot();
                });
        }
        TouchAction::Modifier(TouchModifier::Shift) => {
            gd = gd
                .on_click(move || kb.act(action))
                .on_double_click(move || kb.shift.set(ShiftState::Lock))
                .on_long_press(move |_| {
                    haptic(Haptic::LongPress);
                    kb.shift.set(ShiftState::Lock);
                });
        }
        TouchAction::Letter { .. } | TouchAction::Char { .. } => {
            let owner_id = label_shown.clone();
            if let Some(long_action) = long {
                gd = gd.on_long_press(move |_| {
                    LONG_FIRED.with(|f| f.set(true));
                    hide_popup_now(kb);
                    haptic(Haptic::LongPress);
                    kb.act(long_action);
                });
            } else if !key.alts.is_empty() {
                let alts = key.alts.clone();
                let owner_open = owner_id.clone();
                gd = gd
                    .on_long_press(move |p| open_alts(kb, owner_open.clone(), &alts, p))
                    .on_pan_update(move |u| track_alts(kb, u.position));
            }
            let owner_rel = owner_id;
            gd = gd.on_release(move |inside| {
                if LONG_FIRED.with(|f| f.replace(false)) {
                    hide_popup_now(kb);
                    return;
                }
                if let Some(a) = kb.alts.get_untracked().filter(|a| a.owner == owner_rel) {
                    kb.alts.set(None);
                    hide_popup_now(kb);
                    if let Some(sel_text) = a.alts.get(a.sel) {
                        kb.press_alt(sel_text);
                    }
                    kb.release_oneshot();
                    return;
                }
                if inside {
                    kb.act(action);
                    hide_popup_linger(kb);
                } else {
                    hide_popup_now(kb);
                }
            });
        }
        _ => {
            gd = gd.on_release(move |inside| {
                hide_popup_now(kb);
                if inside {
                    kb.act(action);
                }
            });
        }
    }

    if !matches!(action, TouchAction::Special { repeat: true, .. }) {
        let popup = char_key.then_some(label_shown);
        gd = gd.on_press_with_bounds(move |_, r| {
            LONG_FIRED.with(|f| f.set(false));
            haptic(Haptic::Tick);
            if let Some(l) = &popup {
                show_popup(
                    kb,
                    l.clone(),
                    [r.origin.x, r.origin.y, r.size.width, r.size.height],
                );
            }
        });
    }

    Box::new(gd.style("flex-grow", width))
}

fn open_alts(kb: TouchKeyboardState, owner: String, alts: &[String], finger: Point) {
    let Some((_, [x, y, w, _h])) = kb.popup.get_untracked() else {
        return;
    };
    let upper = kb.shift.get_untracked() != ShiftState::Off;
    let alts: Vec<String> = alts
        .iter()
        .map(|s| if upper { s.to_uppercase() } else { s.clone() })
        .collect();
    let n = alts.len().max(1);
    let vw = crate::viewport::viewport_size().get_untracked().width.max(120.0);
    let cell = (w * 1.15)
        .max(POP_MIN_W)
        .min(((vw - 4.0) / n as f32).max(24.0));
    let bw = cell * n as f32;
    let left = (x + w / 2.0 - cell / 2.0).clamp(2.0, (vw - bw - 2.0).max(2.0));
    let top = (y - POP_H - POP_GAP).max(4.0);
    let sel = (((finger.x - left) / cell) as isize).clamp(0, n as isize - 1) as usize;
    haptic(Haptic::LongPress);
    hide_popup_now(kb);
    kb.alts.set(Some(AltPopup {
        owner,
        alts,
        left,
        top,
        cell,
        sel,
    }));
}

fn track_alts(kb: TouchKeyboardState, p: Point) {
    let Some(mut a) = kb.alts.get_untracked() else {
        return;
    };
    let n = a.alts.len() as isize;
    if n <= 0 {
        return;
    }
    let sel = (((p.x - a.left) / a.cell).floor() as isize).clamp(0, n - 1) as usize;
    if sel != a.sel {
        haptic(Haptic::Tick);
        a.sel = sel;
        kb.alts.set(Some(a));
    }
}
