use vte::{Params, Parser, Perform};

use super::mouse::{MouseEncoding, MouseMode};

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModeState {
    app_cursor: bool,
    origin_mode: bool,
    auto_wrap: bool,
    cursor_visible: bool,
    mouse_mode: MouseMode,
    focus_events: bool,
    mouse_encoding: MouseEncoding,
    alt_scroll: bool,
    on_alt: bool,
    bracketed_paste: bool,
    insert_mode: bool,
}

impl Default for ModeState {
    fn default() -> Self {
        Self {
            app_cursor: false,
            origin_mode: false,
            auto_wrap: true,
            cursor_visible: true,
            mouse_mode: MouseMode::Off,
            focus_events: false,
            mouse_encoding: MouseEncoding::Default,
            alt_scroll: true,
            on_alt: false,
            bracketed_paste: false,
            insert_mode: false,
        }
    }
}

impl ModeState {
    fn apply_dec(&mut self, mode: u16, on: bool) {
        match mode {
            1 => self.app_cursor = on,
            6 => self.origin_mode = on,
            7 => self.auto_wrap = on,
            25 => self.cursor_visible = on,
            9 => self.mouse_mode = if on { MouseMode::X10 } else { MouseMode::Off },
            1000 => self.mouse_mode = if on { MouseMode::Normal } else { MouseMode::Off },
            1002 => self.mouse_mode = if on { MouseMode::ButtonEvent } else { MouseMode::Off },
            1003 => self.mouse_mode = if on { MouseMode::AnyEvent } else { MouseMode::Off },
            1004 => self.focus_events = on,
            1005 => {
                self.mouse_encoding = if on {
                    MouseEncoding::Utf8
                } else {
                    MouseEncoding::Default
                };
            }
            1006 => {
                self.mouse_encoding = if on {
                    MouseEncoding::Sgr
                } else {
                    MouseEncoding::Default
                };
            }
            1015 => {
                self.mouse_encoding = if on {
                    MouseEncoding::Urxvt
                } else {
                    MouseEncoding::Default
                };
            }
            1007 => self.alt_scroll = on,
            47 | 1047 | 1049 => self.on_alt = on,
            2004 => self.bracketed_paste = on,
            _ => {}
        }
    }
}

impl Perform for ModeState {
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        if action != 'h' && action != 'l' {
            return;
        }
        let on = action == 'h';
        if intermediates.first().copied() == Some(b'?') {
            for p in params.iter() {
                let mode = p.first().copied().unwrap_or(0);
                self.apply_dec(mode, on);
            }
        } else if intermediates.is_empty() {
            for p in params.iter() {
                if p.first().copied().unwrap_or(0) == 4 {
                    self.insert_mode = on;
                }
            }
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if intermediates.is_empty() && byte == b'c' {
            *self = Self::default();
        }
    }
}

pub(super) struct ModeTracker {
    parser: Parser,
    state: ModeState,
}

impl Default for ModeTracker {
    fn default() -> Self {
        Self {
            parser: Parser::new(),
            state: ModeState::default(),
        }
    }
}

impl ModeTracker {
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.parser.advance(&mut self.state, b);
        }
    }

    pub(super) fn pre_replay_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.state.on_alt {
            out.extend_from_slice(b"\x1b[?1049h");
        }
        if self.state.origin_mode {
            out.extend_from_slice(b"\x1b[?6h");
        }
        out
    }

    pub(super) fn post_replay_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(96);
        let s = &self.state;
        push_dec(&mut out, 2004, s.bracketed_paste);
        push_dec(&mut out, 1004, s.focus_events);
        push_dec(&mut out, 1, s.app_cursor);
        push_dec(&mut out, 7, s.auto_wrap);
        push_dec(&mut out, 25, s.cursor_visible);
        push_dec(&mut out, 1007, s.alt_scroll);
        out.extend_from_slice(if s.insert_mode { b"\x1b[4h" } else { b"\x1b[4l" });
        match s.mouse_mode {
            MouseMode::Off => out.extend_from_slice(b"\x1b[?1000l"),
            MouseMode::X10 => out.extend_from_slice(b"\x1b[?9h"),
            MouseMode::Normal => out.extend_from_slice(b"\x1b[?1000h"),
            MouseMode::ButtonEvent => out.extend_from_slice(b"\x1b[?1002h"),
            MouseMode::AnyEvent => out.extend_from_slice(b"\x1b[?1003h"),
        }
        match s.mouse_encoding {
            MouseEncoding::Default => out.extend_from_slice(b"\x1b[?1006l"),
            MouseEncoding::Utf8 => out.extend_from_slice(b"\x1b[?1005h"),
            MouseEncoding::Sgr => out.extend_from_slice(b"\x1b[?1006h"),
            MouseEncoding::Urxvt => out.extend_from_slice(b"\x1b[?1015h"),
        }
        out.extend_from_slice(b"\x1b[?2026l");
        if !s.on_alt {
            out.extend_from_slice(b"\x1b[?1049l");
        }
        out
    }
}

fn push_dec(out: &mut Vec<u8>, mode: u16, on: bool) {
    let suffix = if on { 'h' } else { 'l' };
    out.extend_from_slice(format!("\x1b[?{mode}{suffix}").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::visual::terminal::grid::Grid;
    use crate::widgets::visual::terminal::parser::Performer;

    fn apply_to_grid(bytes: &[u8]) -> Grid {
        let mut g = Grid::new(80, 24);
        let mut parser = Parser::new();
        let mut title = None;
        let mut perf = Performer::new(&mut g, &mut title);
        for &b in bytes {
            parser.advance(&mut perf, b);
        }
        g
    }

    #[test]
    fn preserves_modes_across_evicted_prefix_and_split_chunks() {
        let mut tracker = ModeTracker::default();
        tracker.feed(b"\x1b[?1049h\x1b[?20");
        tracker.feed(b"04h\x1b[?1004h\x1b[?1002h\x1b[?1006h\x1b[?1h\x1b[?25l");
        tracker.feed(b"frame after 1mb eviction");

        let mut replay = tracker.pre_replay_bytes();
        replay.extend_from_slice(b"frame after 1mb eviction");
        replay.extend_from_slice(&tracker.post_replay_bytes());

        let g = apply_to_grid(&replay);
        assert!(g.on_alt());
        assert!(g.bracketed_paste());
        assert!(g.focus_events());
        assert_eq!(g.mouse_mode(), MouseMode::ButtonEvent);
        assert_eq!(g.mouse_encoding(), MouseEncoding::Sgr);
        assert!(g.app_cursor());
        assert!(!g.cursor_visible());
        assert!(!g.sync_update());
    }

    #[test]
    fn ris_resets_tracked_modes() {
        let mut tracker = ModeTracker::default();
        tracker.feed(b"\x1b[?2004h\x1b[?1049h\x1bc");
        let mut replay = tracker.pre_replay_bytes();
        replay.extend_from_slice(&tracker.post_replay_bytes());

        let g = apply_to_grid(&replay);
        assert!(!g.on_alt());
        assert!(!g.bracketed_paste());
        assert!(g.cursor_visible());
        assert!(g.auto_wrap());
    }

    #[test]
    fn post_replay_preserves_cursor_position() {
        let mut tracker = ModeTracker::default();
        let body = b"line0\r\nline1\r\nline2\r\n> prompt";
        tracker.feed(body);

        let mut replay = tracker.pre_replay_bytes();
        replay.extend_from_slice(body);
        replay.extend_from_slice(&tracker.post_replay_bytes());

        let g = apply_to_grid(&replay);
        assert_eq!(g.cursor().row, 3);
        assert_eq!(g.cursor().col, 8);
    }
}
