use super::element::CodeEditorElement;
use super::languages::detect_by_path;
use super::lsp::{CompletionList, CompletionTrigger, Diagnostic, HoverInfo};
use super::syntax::{Language, LineHighlighter};
use crate::core::sync::Mutex;
use crate::signal::RwSignal;
use crate::widget::{Element, ElementId, ElementTree, Widget};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
    /// Удалить выделенный текст (без копирования в буфер обмена).
    Delete,
    Reload(String),
    /// Поставить каретку на `line:col` (с нуля, `col` в символах; за
    /// пределами — к ближайшей позиции), снять выделение и прокрутить так,
    /// чтобы строка была видна (вне экрана — по центру).
    SetCursor {
        line: usize,
        col: usize,
    },
    /// Правки текста (переименование, форматирование языкового сервера):
    /// позиции в исходном тексте, одним шагом отмены; курсор сдвигается вместе
    /// с текстом. Пересекающиеся правки — ошибка источника, лишние пропускаются.
    ApplyEdits(Vec<TextEdit>),
    /// Открыть строку поиска редактора с запросом и выделить ближайшее совпадение после каретки
    /// (нет — первое); тот же запрос ещё раз — следующее (поиск из панели инструментов приложения).
    Find(String),
}

/// Замена диапазона `[start, end)` (строка и символ с нуля) на `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub text: String,
}

/// Перехват клавиш приложением: `true` — клавиша его, редактору не достаётся.
pub type EditorKeyHook =
    Arc<dyn Fn(crate::input::Key, crate::input::Modifiers) -> bool + Send + Sync>;

/// Плашка на строки `first..=last` (номера с нуля): фон `color` с прозрачностью, полоса слева — `color`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineBlock {
    pub first: usize,
    pub last: usize,
    /// Отступ левого края от начала текста, в символах.
    pub indent: usize,
    pub color: crate::core::Color,
}

pub struct CodeEditorChange<'a> {
    pub full_text: &'a str,
}

/// Положение главной каретки: `line` — строка с нуля, `col` — символ
/// (Unicode scalar) в строке с нуля. Так же считаются позиции диагностик,
/// дополнения и подсказок.
#[derive(Debug, Clone, Copy)]
pub struct CursorInfo {
    pub line: usize,
    pub col: usize,
    pub total_lines: usize,
    pub selection_len: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EditorPersistedState {
    pub cursor_offset: usize,
    pub scroll_lines: usize,
    pub scroll_x: f32,
}

pub struct CodeEditor {
    pub(crate) initial_text: String,
    pub(crate) language: Option<Language>,
    pub(crate) highlighter: Option<Arc<dyn LineHighlighter>>,
    pub(crate) read_only: bool,
    pub(crate) show_line_numbers: bool,
    pub(crate) soft_wrap: bool,
    pub(crate) size_limit_mb: usize,
    pub(crate) tab_width: u8,
    pub(crate) insert_spaces: bool,
    pub(crate) on_change: Option<Arc<Mutex<dyn FnMut(CodeEditorChange) + Send>>>,
    pub(crate) on_save: Option<Arc<Mutex<dyn FnMut(&str) + Send>>>,
    pub(crate) on_cursor: Option<Arc<Mutex<dyn FnMut(CursorInfo) + Send>>>,
    pub(crate) command_signal: Option<RwSignal<Option<EditorCommand>>>,
    pub(crate) state_signal: Option<RwSignal<EditorPersistedState>>,
    pub(crate) classes: Vec<String>,
    pub(crate) line_marks: Vec<(usize, crate::core::Color)>,
    pub(crate) line_blocks: Vec<LineBlock>,
    pub(crate) reveal_line: Option<usize>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) diagnostics_signal: Option<RwSignal<Vec<Diagnostic>>>,
    pub(crate) completion: Option<RwSignal<Option<CompletionList>>>,
    pub(crate) completion_triggers: Vec<char>,
    pub(crate) on_completion_request: Option<Arc<Mutex<dyn FnMut(CompletionTrigger) + Send>>>,
    pub(crate) hover: Option<RwSignal<Option<HoverInfo>>>,
    pub(crate) on_hover: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    pub(crate) on_goto: Option<Arc<Mutex<dyn FnMut(usize, usize) + Send>>>,
    pub(crate) key_hook: Option<EditorKeyHook>,
    pub(crate) breakpoints: Vec<usize>,
    pub(crate) on_gutter_click: Option<Arc<Mutex<dyn FnMut(usize) + Send>>>,
}

impl CodeEditor {
    pub fn new() -> Self {
        Self {
            initial_text: String::new(),
            language: None,
            highlighter: None,
            read_only: false,
            show_line_numbers: true,
            soft_wrap: false,
            size_limit_mb: 50,
            tab_width: 4,
            insert_spaces: true,
            on_change: None,
            on_save: None,
            on_cursor: None,
            command_signal: None,
            state_signal: None,
            classes: vec!["code-editor".to_string()],
            line_marks: Vec::new(),
            line_blocks: Vec::new(),
            reveal_line: None,
            diagnostics: Vec::new(),
            diagnostics_signal: None,
            completion: None,
            completion_triggers: Vec::new(),
            on_completion_request: None,
            hover: None,
            on_hover: None,
            on_goto: None,
            key_hook: None,
            breakpoints: Vec::new(),
            on_gutter_click: None,
        }
    }

    pub fn text(mut self, t: impl Into<String>) -> Self {
        self.initial_text = t.into();
        self
    }

    pub fn language(mut self, lang: Language) -> Self {
        self.language = Some(lang);
        self
    }

    /// Своя подсветка (важнее [`language`](Self::language)).
    pub fn highlighter(mut self, h: Arc<dyn LineHighlighter>) -> Self {
        self.highlighter = Some(h);
        self
    }

    pub fn auto_detect_language(mut self, path: &Path) -> Self {
        if let Some(lang) = detect_by_path(path) {
            self.language = Some(lang);
        }
        self
    }

    pub fn read_only(mut self, b: bool) -> Self {
        self.read_only = b;
        self
    }

    pub fn show_line_numbers(mut self, b: bool) -> Self {
        self.show_line_numbers = b;
        self
    }

    pub fn soft_wrap(mut self, b: bool) -> Self {
        self.soft_wrap = b;
        self
    }

    pub fn size_limit_mb(mut self, n: usize) -> Self {
        self.size_limit_mb = n.max(1);
        self
    }

    pub fn tab_width(mut self, n: u8) -> Self {
        self.tab_width = n.clamp(1, 8);
        self
    }

    pub fn insert_spaces(mut self, b: bool) -> Self {
        self.insert_spaces = b;
        self
    }

    pub fn on_change(mut self, cb: impl FnMut(CodeEditorChange) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(cb)));
        self
    }

    pub fn on_save(mut self, cb: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_save = Some(Arc::new(Mutex::new(cb)));
        self
    }

    pub fn on_cursor(mut self, cb: impl FnMut(CursorInfo) + Send + 'static) -> Self {
        self.on_cursor = Some(Arc::new(Mutex::new(cb)));
        self
    }

    pub fn command_signal(mut self, signal: RwSignal<Option<EditorCommand>>) -> Self {
        self.command_signal = Some(signal);
        self
    }

    pub fn state_signal(mut self, signal: RwSignal<EditorPersistedState>) -> Self {
        self.state_signal = Some(signal);
        self
    }

    /// Метки строк (номер с нуля, цвет): фон строки и полоса у левого края —
    /// текущая инструкция отладчика, точки останова, ошибки.
    pub fn line_marks(mut self, marks: Vec<(usize, crate::core::Color)>) -> Self {
        self.line_marks = marks;
        self
    }

    /// Плашки (callout) на диапазоны строк: скруглённый фон и акцентная полоса слева, под текстом —
    /// вывод команды в журнале, блок предупреждения, вставка. Начинаются с колонки `indent` (в символах).
    pub fn line_blocks(mut self, blocks: Vec<LineBlock>) -> Self {
        self.line_blocks = blocks;
        self
    }

    /// Точки останова (номера строк с нуля): красный кружок на полях номеров.
    pub fn breakpoints(mut self, lines: Vec<usize>) -> Self {
        self.breakpoints = lines;
        self
    }

    /// Щелчок левой кнопкой по полю номеров строк (номер строки с нуля) —
    /// обычно «поставить/снять точку останова». Без обработчика щелчок по
    /// полю ставит каретку, как раньше.
    pub fn on_gutter_click(mut self, f: impl FnMut(usize) + Send + 'static) -> Self {
        self.on_gutter_click = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Прокрутить к строке (номер с нуля), когда значение меняется.
    pub fn reveal_line(mut self, line: Option<usize>) -> Self {
        self.reveal_line = line;
        self
    }

    /// Диагностики (ошибки, предупреждения): волнистое подчёркивание
    /// диапазона, метка в gutter'е по самой серьёзной на строке, текст —
    /// во всплывающей подсказке при наведении. Замена списка при пересборке
    /// не трогает текст и каретку.
    pub fn diagnostics(mut self, d: Vec<Diagnostic>) -> Self {
        self.diagnostics = d;
        self
    }

    /// Диагностики из сигнала: редактор перерисовывает их при каждом
    /// изменении сигнала (проверка на лету по мере набора) без пересборки
    /// виджета. Перекрывает [`diagnostics`](Self::diagnostics).
    pub fn diagnostics_signal(mut self, s: RwSignal<Vec<Diagnostic>>) -> Self {
        self.diagnostics_signal = Some(s);
        self
    }

    /// Список дополнения от приложения. Пока в сигнале `Some(list)`, каретка
    /// на `list.line` и не левее `start_col`, под кареткой открыт список,
    /// отфильтрованный набранным от `start_col`: ↑/↓/PageUp/PageDown —
    /// выбор, Enter/Tab или щелчок — заменить `[start_col, каретка)` на
    /// `insert_text`, Esc — закрыть. Закрывая, редактор ставит `None`.
    pub fn completion(mut self, s: RwSignal<Option<CompletionList>>) -> Self {
        self.completion = Some(s);
        self
    }

    /// Символы, после ввода которых запрашивается дополнение (`.`, `:`, `>`).
    pub fn completion_triggers(mut self, chars: Vec<char>) -> Self {
        self.completion_triggers = chars;
        self
    }

    /// Запрос дополнения: Ctrl+Space (`manual`), символ-триггер или начало
    /// слова от двух букв, пока список закрыт. Ответ — в сигнал
    /// [`completion`](Self::completion).
    pub fn on_completion_request(
        mut self,
        f: impl FnMut(CompletionTrigger) + Send + 'static,
    ) -> Self {
        self.on_completion_request = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Справка над символом: показывается, пока в сигнале `Some(info)`;
    /// мышь ушла на другое слово, ввод или прокрутка — редактор ставит `None`.
    pub fn hover(mut self, s: RwSignal<Option<HoverInfo>>) -> Self {
        self.hover = Some(s);
        self
    }

    /// Мышь ~500 мс над символом текста: `(строка, символ)`, один раз на место.
    pub fn on_hover(mut self, f: impl FnMut(usize, usize) + Send + 'static) -> Self {
        self.on_hover = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Переход к определению: Ctrl+щелчок по символу или F12 у каретки —
    /// `(строка, символ)`. С зажатым Ctrl слово под мышью подчёркнуто.
    pub fn on_goto(mut self, f: impl FnMut(usize, usize) + Send + 'static) -> Self {
        self.on_goto = Some(Arc::new(Mutex::new(f)));
        self
    }

    /// Клавиши приложения (F2 — переименовать, Shift+F12 — ссылки): видит
    /// `KeyDown` в фокусе до редактора; `true` — клавиша съедена.
    pub fn on_key(
        mut self,
        f: impl Fn(crate::input::Key, crate::input::Modifiers) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.key_hook = Some(Arc::new(f));
        self
    }

    pub fn class(mut self, c: impl Into<String>) -> Self {
        crate::widget::push_classes(&mut self.classes, c.into());
        self
    }
}

impl Default for CodeEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for CodeEditor {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(CodeEditorElement::new(self))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_sensible() {
        let e = CodeEditor::new();
        assert_eq!(e.size_limit_mb, 50);
        assert_eq!(e.tab_width, 4);
        assert!(e.insert_spaces);
        assert!(e.show_line_numbers);
        assert!(!e.soft_wrap);
        assert!(!e.read_only);
        assert_eq!(e.classes, vec!["code-editor".to_string()]);
    }

    #[test]
    fn builder_chains() {
        let e = CodeEditor::new()
            .text("fn main() {}")
            .language(Language::Rust)
            .read_only(true)
            .tab_width(2)
            .class("editor")
            .class("theme-one-dark");
        assert_eq!(e.initial_text, "fn main() {}");
        assert_eq!(e.language, Some(Language::Rust));
        assert!(e.read_only);
        assert_eq!(e.tab_width, 2);
        assert_eq!(e.classes, vec!["code-editor", "editor", "theme-one-dark"]);
    }

    #[test]
    fn widget_classes_override_returns_classes() {
        let e = CodeEditor::new().class("foo").class("bar");
        let classes = <CodeEditor as Widget>::widget_classes(&e);
        assert_eq!(
            classes,
            &[
                "code-editor".to_string(),
                "foo".to_string(),
                "bar".to_string(),
            ]
        );
    }

    #[test]
    fn auto_detect_picks_language_from_path() {
        use std::path::PathBuf;
        let e = CodeEditor::new().auto_detect_language(&PathBuf::from("foo.rs"));
        assert_eq!(e.language, Some(Language::Rust));
        let e = CodeEditor::new().auto_detect_language(&PathBuf::from("foo.unknown"));
        assert_eq!(e.language, None);
    }

    #[test]
    fn size_limit_clamps_to_min_1() {
        let e = CodeEditor::new().size_limit_mb(0);
        assert_eq!(e.size_limit_mb, 1);
    }

    #[test]
    fn tab_width_clamps_to_1_8() {
        assert_eq!(CodeEditor::new().tab_width(0).tab_width, 1);
        assert_eq!(CodeEditor::new().tab_width(20).tab_width, 8);
        assert_eq!(CodeEditor::new().tab_width(4).tab_width, 4);
    }
}
