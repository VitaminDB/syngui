pub mod layout;
pub mod style;
pub mod view;

use crate::input::{Key, Modifiers};
use crate::signal::{use_signal, RwSignal};
use crate::widget::Widget;
use layout::{TouchAction, TouchModifier, TouchPage, LANGS};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftState {
    Off,
    Once,
    Lock,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AltPopup {
    pub owner: String,
    pub alts: Vec<String>,
    pub left: f32,
    pub top: f32,
    pub cell: f32,
    pub sel: usize,
}

#[derive(Clone, Copy)]
pub struct TouchKeyboardState {
    pub visible: RwSignal<bool>,
    pub lang: RwSignal<usize>,
    pub page: RwSignal<TouchPage>,
    pub shift: RwSignal<ShiftState>,
    pub ctrl: RwSignal<bool>,
    pub alt: RwSignal<bool>,
    pub sup: RwSignal<bool>,
    pub fn_rows: RwSignal<bool>,
    pub floating: RwSignal<bool>,
    pub pos: RwSignal<crate::core::Point>,
    pub number_row: RwSignal<bool>,
    pub popup: RwSignal<Option<(String, [f32; 4])>>,
    pub alts: RwSignal<Option<AltPopup>>,
}

static GLOBAL_STATE: OnceLock<TouchKeyboardState> = OnceLock::new();

pub fn touch_keyboard_state() -> TouchKeyboardState {
    *GLOBAL_STATE.get_or_init(|| TouchKeyboardState {
        visible: use_signal(false),
        lang: use_signal(0),
        page: use_signal(TouchPage::Letters),
        shift: use_signal(ShiftState::Off),
        ctrl: use_signal(false),
        alt: use_signal(false),
        sup: use_signal(false),
        fn_rows: use_signal(false),
        floating: use_signal(false),
        pos: use_signal(crate::core::Point::new(-1.0, -1.0)),
        number_row: use_signal(false),
        popup: use_signal(None),
        alts: use_signal(None),
    })
}

pub fn touch_keyboard_visible() -> RwSignal<bool> {
    touch_keyboard_state().visible
}

pub fn is_visible() -> bool {
    touch_keyboard_state().visible.get_untracked()
}

pub fn set_visible(show: bool) {
    let st = touch_keyboard_state();
    if st.visible.get_untracked() != show {
        st.visible.set(show);
    }
    if !show {
        st.popup.set(None);
        st.alts.set(None);
        st.ctrl.set(false);
        st.alt.set(false);
        st.sup.set(false);
        if st.shift.get_untracked() == ShiftState::Once {
            st.shift.set(ShiftState::Off);
        }
    }
}

pub fn toggle_touch_keyboard() {
    set_visible(!is_visible());
}

pub fn touch_keyboard_stylesheet() -> &'static str {
    style::DEFAULT_MSS
}

impl TouchKeyboardState {
    pub fn current_modifiers(&self, caps_for_letter: bool) -> Modifiers {
        let shift = match self.shift.get_untracked() {
            ShiftState::Off => false,
            ShiftState::Once => true,
            ShiftState::Lock => caps_for_letter,
        };
        Modifiers {
            shift,
            ctrl: self.ctrl.get_untracked(),
            alt: self.alt.get_untracked(),
            meta: self.sup.get_untracked(),
        }
    }

    pub fn release_oneshot(&self) {
        if self.shift.get_untracked() == ShiftState::Once {
            self.shift.set(ShiftState::Off);
        }
        if self.ctrl.get_untracked() {
            self.ctrl.set(false);
        }
        if self.alt.get_untracked() {
            self.alt.set(false);
        }
        if self.sup.get_untracked() {
            self.sup.set(false);
        }
    }

    pub fn press_alt(&self, text: &str) {
        let mods = self.current_modifiers(false);
        for ch in text.chars() {
            if mods.ctrl || mods.alt || mods.meta {
                if let Some(k) = layout::key_for_char(ch) {
                    emit_key(k, mods);
                    continue;
                }
            }
            emit_char(ch, mods);
        }
    }

    pub fn act(&self, action: TouchAction) {
        match action {
            TouchAction::Letter { lower, upper, key } => {
                let mods = self.current_modifiers(true);
                if mods.ctrl || mods.alt || mods.meta {
                    emit_key(key, mods);
                } else {
                    let ch = if mods.shift { upper } else { lower };
                    emit_char(ch, Modifiers::empty());
                }
                self.release_oneshot();
            }
            TouchAction::Char { ch, key } => {
                let mods = self.current_modifiers(false);
                if mods.ctrl || mods.alt || mods.meta {
                    if let Some(k) = key {
                        emit_key(k, mods);
                    } else {
                        emit_char(ch, mods);
                    }
                } else {
                    emit_char(ch, Modifiers::empty());
                }
                self.release_oneshot();
            }
            TouchAction::Special { key, .. } => {
                let mods = self.current_modifiers(false);
                if key == Key::Space && !mods.ctrl && !mods.alt && !mods.meta {
                    emit_char(' ', Modifiers::empty());
                } else {
                    emit_key(key, mods);
                }
                self.release_oneshot();
            }
            TouchAction::Modifier(TouchModifier::Shift) => {
                let next = match self.shift.get_untracked() {
                    ShiftState::Off => ShiftState::Once,
                    ShiftState::Once | ShiftState::Lock => ShiftState::Off,
                };
                self.shift.set(next);
            }
            TouchAction::Modifier(TouchModifier::Ctrl) => {
                self.ctrl.set(!self.ctrl.get_untracked());
            }
            TouchAction::Modifier(TouchModifier::Alt) => {
                self.alt.set(!self.alt.get_untracked());
            }
            TouchAction::Modifier(TouchModifier::Super) => {
                self.sup.set(!self.sup.get_untracked());
            }
            TouchAction::Page(p) => {
                self.page.set(p);
                self.shift.set(ShiftState::Off);
            }
            TouchAction::Layout => {
                let next = (self.lang.get_untracked() + 1) % LANGS.len();
                self.lang.set(next);
            }
            TouchAction::Fn => {
                self.fn_rows.set(!self.fn_rows.get_untracked());
            }
            TouchAction::Float => {
                self.floating.set(!self.floating.get_untracked());
            }
            TouchAction::Paste => {
                emit_paste();
                self.release_oneshot();
            }
            TouchAction::Hide => {
                set_visible(false);
            }
            TouchAction::Spacer => {}
        }
    }
}

pub(super) fn emit_key(key: Key, modifiers: Modifiers) {
    #[cfg(feature = "winit")]
    crate::app::inject_key(crate::app::SyntheticKeyEvent::Key { key, modifiers });
    #[cfg(not(feature = "winit"))]
    let _ = (key, modifiers);
}

pub(super) fn emit_char(ch: char, modifiers: Modifiers) {
    #[cfg(feature = "winit")]
    crate::app::inject_key(crate::app::SyntheticKeyEvent::Char { ch, modifiers });
    #[cfg(not(feature = "winit"))]
    let _ = (ch, modifiers);
}

pub(super) fn emit_paste() {
    #[cfg(feature = "winit")]
    crate::app::inject_key(crate::app::SyntheticKeyEvent::Paste);
}

pub struct TouchKeyboard;

impl TouchKeyboard {
    pub fn dock() -> Box<dyn Widget> {
        view::build_keyboard(touch_keyboard_state())
    }

    pub fn overlay() -> Box<dyn Widget> {
        view::build_overlay(touch_keyboard_state())
    }

    pub fn dock_with(state: TouchKeyboardState) -> Box<dyn Widget> {
        view::build_keyboard(state)
    }

    pub fn overlay_with(state: TouchKeyboardState) -> Box<dyn Widget> {
        view::build_overlay(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_have_expected_rows_and_coding_toolbar() {
        for lang in LANGS {
            let letter_rows = layout::rows(TouchPage::Letters, lang, false);
            assert_eq!(letter_rows.len(), 4);
            let sym_rows = layout::rows(TouchPage::Symbols, lang, false);
            assert_eq!(sym_rows.len(), 4);
            let sym2_rows = layout::rows(TouchPage::Symbols2, lang, false);
            assert_eq!(sym2_rows.len(), 4);
        }
        let bar = layout::toolbar();
        assert!(bar.iter().any(|k| k.label == "Esc"));
        assert!(bar.iter().any(|k| k.label == "Tab"));
        assert!(bar.iter().any(|k| k.label == "Ctrl"));
        assert!(bar.iter().any(|k| k.label == "Alt"));
        assert!(bar.iter().any(|k| k.action == TouchAction::Fn));
        assert_eq!(layout::fn_rows().len(), 3);
    }

    #[test]
    fn oneshot_modifiers_reset_after_key_press() {
        let st = TouchKeyboardState {
            visible: use_signal(true),
            lang: use_signal(0),
            page: use_signal(TouchPage::Letters),
            shift: use_signal(ShiftState::Once),
            ctrl: use_signal(true),
            alt: use_signal(false),
            sup: use_signal(false),
            fn_rows: use_signal(false),
            floating: use_signal(false),
            pos: use_signal(crate::core::Point::new(-1.0, -1.0)),
            number_row: use_signal(false),
            popup: use_signal(None),
            alts: use_signal(None),
        };
        st.act(TouchAction::Letter {
            lower: 'c',
            upper: 'C',
            key: Key::C,
        });
        assert_eq!(st.shift.get_untracked(), ShiftState::Off);
        assert!(!st.ctrl.get_untracked());
    }

    #[test]
    fn key_popup_renders_above_pressed_key() {
        let st = TouchKeyboardState {
            visible: use_signal(true),
            lang: use_signal(0),
            page: use_signal(TouchPage::Letters),
            shift: use_signal(ShiftState::Off),
            ctrl: use_signal(false),
            alt: use_signal(false),
            sup: use_signal(false),
            fn_rows: use_signal(false),
            floating: use_signal(false),
            pos: use_signal(crate::core::Point::new(-1.0, -1.0)),
            number_row: use_signal(false),
            popup: use_signal(Some(("g".to_string(), [180.0, 740.0, 38.0, 46.0]))),
            alts: use_signal(None),
        };
        let root = crate::widgets::Stack::new()
            .child(TouchKeyboard::dock_with(st))
            .child(TouchKeyboard::overlay_with(st));
        let mut h = crate::testing::TestHarness::new(Box::new(root));
        let engine = h.apply_mss(touch_keyboard_stylesheet());
        h.frame(Some(&engine), 412.0, 915.0);
        h.frame(Some(&engine), 412.0, 915.0);
        let pops = h.find_by_class("tkb-pop");
        assert_eq!(pops.len(), 1);
        let b = h.tree.elements.get(&pops[0]).expect("popup element").element.bounds();
        assert!(b.size.width >= 45.0, "popup width {}", b.size.width);
        assert!(b.size.height >= 50.0, "popup height {}", b.size.height);
        assert!(b.origin.y < 740.0, "popup y {} should be above key y 740", b.origin.y);
    }
}
