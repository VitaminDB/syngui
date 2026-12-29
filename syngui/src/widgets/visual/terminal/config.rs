use std::path::PathBuf;

use crate::core::Color;

#[derive(Clone)]
pub struct TerminalConfig {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub font_size: f32,
    pub font_size_explicit: bool,
    pub font_family: String,
    pub font_family_explicit: bool,
    pub line_height: f32,
    /// Свои 16 цветов ANSI (0–7 обычные, 8–15 яркие); `None` — Tango.
    pub palette: Option<[Color; 16]>,
    /// Сколько строк истории держать над экраном.
    pub scrollback: usize,
    /// Держать PTY в процессе-хранителе (переживает перезапуск и падение
    /// приложения), см. [`super::holder`]. `None` — PTY внутри приложения.
    #[cfg(all(unix, feature = "terminal"))]
    pub holder: Option<super::holder::HolderSpec>,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        #[cfg(feature = "terminal")]
        let command = super::pty::default_shell();
        #[cfg(not(feature = "terminal"))]
        let command = String::new();
        Self {
            command,
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            font_size: 13.0,
            font_size_explicit: false,
            font_family: "monospace".to_string(),
            font_family_explicit: false,
            line_height: 1.25,
            palette: None,
            scrollback: super::grid::DEFAULT_SCROLLBACK,
            #[cfg(all(unix, feature = "terminal"))]
            holder: None,
        }
    }
}
