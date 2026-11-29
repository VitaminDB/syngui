use super::{styled::StyledElement, Element, Widget};
use crate::core::sync::Mutex;
use crate::core::{Color, Point, Rect, Size};
use crate::input::{CursorIcon, Event, EventResult, Key, MouseButton};
use crate::layout::Constraints;
use crate::mss::ComputedStyle;
use crate::render::DisplayList;
use crate::text::line_break::breaks_before;
use crate::widget::selection::TextSelectionState;
use crate::widget::{DirtyFlags, ElementId, EventContext, UpdateContext};
use std::any::Any;
use std::sync::Arc;
use std::time::Instant;

const DEFAULT_FONT_SIZE: f32 = 16.0;
/// Цвет подсветки выделения в [`Text`] по умолчанию — к нему возвращает
/// `reset_mss_styles`, когда правило с `selection-color` перестало совпадать.
const DEFAULT_SELECTION_COLOR: Color = Color::new(0.231, 0.510, 0.965, 0.30);

/// Сколько визуальных строк займёт текст в заданной ширине. Алгоритм
/// переноса тот же, что в `FontAtlas::shape_text`, — иначе расчёт разошёлся
/// бы с тем, что реально рисует рендерер.
pub(crate) fn count_visual_lines_via_measure(
    text: &str,
    available_width: f32,
    font_size: f32,
    bold: impl Into<crate::text::FontWeight>,
    font_family: Option<&str>,
    tm: &dyn crate::widget::context::TextMeasure,
) -> usize {
    let bold: u16 = bold.into().0;
    if text.is_empty() {
        return 1;
    }
    let mut total: usize = 0;
    for segment in text.split('\n') {
        total +=
            visual_lines_in_segment(segment, available_width, font_size, bold, font_family, tm);
    }
    total.max(1)
}

fn visual_lines_in_segment(
    line: &str,
    available_width: f32,
    font_size: f32,
    bold: impl Into<crate::text::FontWeight>,
    font_family: Option<&str>,
    tm: &dyn crate::widget::context::TextMeasure,
) -> usize {
    let bold: u16 = bold.into().0;
    if line.is_empty() {
        return 1;
    }
    let full =
        tm.measure_text_width_weight(line, font_size, line.chars().count(), bold, font_family);
    if full <= available_width {
        return 1;
    }

    let mut visual_lines: usize = 1;
    let mut x: f32 = 0.0;
    let mut word_width: f32 = 0.0;
    let mut word_chars: usize = 0;
    let mut buf = [0u8; 4];
    let mut prev: Option<char> = None;

    for ch in line.chars() {
        let ch_str = ch.encode_utf8(&mut buf);
        let advance = tm.measure_text_width_weight(ch_str, font_size, 1, bold, font_family);
        let prev_ch = prev.replace(ch);

        if (ch == ' ' || breaks_before(prev_ch, ch)) && word_chars > 0 {
            if x + word_width > available_width && x > 0.0 {
                visual_lines += 1;
                x = 0.0;
            }
            x += word_width;
            word_width = 0.0;
            word_chars = 0;
        }
        if ch == ' ' {
            x += advance;
            continue;
        }

        word_width += advance;
        word_chars += 1;

        if x + word_width > available_width && x > 0.0 {
            visual_lines += 1;
            x = 0.0;
        }

        if word_width > available_width && word_chars > 1 {
            visual_lines += 1;
            x = 0.0;
            word_width = advance;
            word_chars = 1;
        }
    }
    if word_chars > 0 && x + word_width > available_width && x > 0.0 {
        visual_lines += 1;
    }
    visual_lines
}

const ELLIPSIS: &str = "\u{2026}";

fn truncate_to_lines<'a>(
    text: &'a str,
    available_width: f32,
    max_lines: usize,
    font_size: f32,
    bold: impl Into<crate::text::FontWeight>,
    font_family: Option<&str>,
    tm: Option<&dyn crate::widget::context::TextMeasure>,
) -> std::borrow::Cow<'a, str> {
    let bold: u16 = bold.into().0;
    // Место под многоточие нужно, только если текст не влезает: сначала
    // пробуем уложить его целиком в полную ширину последней строки. Иначе
    // текст ровно в свою ширину (кнопка по содержимому) обрезался бы зря.
    let whole = truncate_to_lines_budget(
        text,
        available_width,
        max_lines,
        font_size,
        bold,
        font_family,
        tm,
        false,
    );
    if matches!(whole, std::borrow::Cow::Borrowed(_)) {
        return whole;
    }
    truncate_to_lines_budget(
        text,
        available_width,
        max_lines,
        font_size,
        bold,
        font_family,
        tm,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn truncate_to_lines_budget<'a>(
    text: &'a str,
    available_width: f32,
    max_lines: usize,
    font_size: f32,
    bold: u16,
    font_family: Option<&str>,
    tm: Option<&dyn crate::widget::context::TextMeasure>,
    reserve_ellipsis: bool,
) -> std::borrow::Cow<'a, str> {
    let max_lines = max_lines.max(1);
    if text.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    let Some(tm) = tm else {
        return truncate_by_logical_lines(text, max_lines);
    };
    if !available_width.is_finite() || available_width <= 0.0 {
        return truncate_by_logical_lines(text, max_lines);
    }

    let ellipsis_w = tm.measure_text_width_weight(
        ELLIPSIS,
        font_size,
        ELLIPSIS.chars().count(),
        bold,
        font_family,
    );
    if reserve_ellipsis && ellipsis_w >= available_width {
        return std::borrow::Cow::Owned(ELLIPSIS.to_string());
    }
    let last_budget = if reserve_ellipsis {
        available_width - ellipsis_w
    } else {
        available_width
    };

    let mut line_idx: usize = 0;
    let mut x: f32 = 0.0;
    let mut word_chars: usize = 0;
    let mut word_width: f32 = 0.0;
    let mut last_committed_byte: usize = 0;
    // начало текущего слова: при переносе слова на последнюю строку всё до
    // него — уже показанные строки, их не теряем
    let mut word_start: usize = 0;
    let mut buf = [0u8; 4];

    let on_last = |idx: usize| idx == max_lines - 1;
    let budget_for = |idx: usize| {
        if on_last(idx) {
            last_budget
        } else {
            available_width
        }
    };

    let mut prev: Option<char> = None;
    let mut iter = text.char_indices().peekable();
    while let Some((byte_idx, ch)) = iter.next() {
        let next_byte = iter.peek().map(|&(b, _)| b).unwrap_or(text.len());
        let prev_ch = prev.replace(ch);

        if ch == '\n' {
            if word_chars > 0 {
                if x + word_width > budget_for(line_idx) && x > 0.0 {
                    if on_last(line_idx) {
                        return ellipsize(text, last_committed_byte);
                    }
                    line_idx += 1;
                    x = 0.0;
                    if on_last(line_idx) {
                        last_committed_byte = word_start;
                    }
                }
                if on_last(line_idx) && x + word_width > last_budget {
                    return ellipsize(text, last_committed_byte);
                }
                if on_last(line_idx) {
                    last_committed_byte = byte_idx;
                }
                word_width = 0.0;
                word_chars = 0;
            }
            if on_last(line_idx) {
                return ellipsize(text, last_committed_byte);
            }
            line_idx += 1;
            x = 0.0;
            // последняя строка началась после перевода строки: всё до него —
            // показанные строки (иначе пустая строка между абзацами на
            // последней строке оставляла от текста одно «…»)
            if on_last(line_idx) {
                last_committed_byte = byte_idx;
            }
            continue;
        }

        let ch_str = ch.encode_utf8(&mut buf);
        let advance = tm.measure_text_width_weight(ch_str, font_size, 1, bold, font_family);

        if (ch == ' ' || breaks_before(prev_ch, ch)) && word_chars > 0 {
            if x + word_width > budget_for(line_idx) && x > 0.0 {
                if on_last(line_idx) {
                    return ellipsize(text, last_committed_byte);
                }
                line_idx += 1;
                x = 0.0;
                if on_last(line_idx) {
                    last_committed_byte = word_start;
                }
            }
            if on_last(line_idx) && x + word_width > last_budget {
                return ellipsize(text, last_committed_byte);
            }
            x += word_width;
            if on_last(line_idx) {
                last_committed_byte = byte_idx;
            }
            word_width = 0.0;
            word_chars = 0;
        }
        if ch == ' ' {
            if on_last(line_idx) && x + advance > last_budget {
                return ellipsize(text, last_committed_byte);
            }
            x += advance;
            if on_last(line_idx) {
                last_committed_byte = next_byte;
            }
            continue;
        }

        if word_chars == 0 {
            word_start = byte_idx;
        }
        word_width += advance;
        word_chars += 1;

        if x + word_width > budget_for(line_idx) && x > 0.0 {
            if on_last(line_idx) {
                return ellipsize(text, last_committed_byte);
            }
            line_idx += 1;
            x = 0.0;
            if on_last(line_idx) {
                last_committed_byte = word_start;
            }
        }

        if word_width > budget_for(line_idx) && word_chars > 1 {
            if on_last(line_idx) {
                return ellipsize(text, last_committed_byte);
            }
            line_idx += 1;
            if line_idx >= max_lines {
                return ellipsize(text, byte_idx);
            }
            if on_last(line_idx) {
                last_committed_byte = byte_idx;
            }
            x = 0.0;
            word_width = advance;
            word_chars = 1;
        }

        if on_last(line_idx) {
            last_committed_byte = next_byte;
        }
    }

    std::borrow::Cow::Borrowed(text)
}

fn ellipsize(text: &str, cut: usize) -> std::borrow::Cow<'_, str> {
    if cut == 0 {
        return std::borrow::Cow::Owned(ELLIPSIS.to_string());
    }
    debug_assert!(
        text.is_char_boundary(cut),
        "cut must be on a UTF-8 char boundary"
    );
    let trimmed = text[..cut].trim_end_matches(|c: char| c == ' ' || c == '\t');
    let mut s = String::with_capacity(trimmed.len() + ELLIPSIS.len());
    s.push_str(trimmed);
    s.push_str(ELLIPSIS);
    std::borrow::Cow::Owned(s)
}

fn truncate_by_logical_lines(text: &str, max_lines: usize) -> std::borrow::Cow<'_, str> {
    let mut newline_count: usize = 0;
    let mut cut: usize = text.len();
    for (i, ch) in text.char_indices() {
        if ch == '\n' {
            newline_count += 1;
            if newline_count == max_lines {
                cut = i;
                break;
            }
        }
    }
    if cut == text.len() {
        std::borrow::Cow::Borrowed(text)
    } else {
        std::borrow::Cow::Owned(text[..cut].to_string())
    }
}

fn count_visual_lines_approx(text: &str, available_width: f32, font_size: f32) -> usize {
    let avg_char_w = (font_size * 0.65).max(1.0);
    let mut total: usize = 0;
    for segment in text.split('\n') {
        let seg_chars = segment.chars().count() as f32;
        let seg_width = seg_chars * avg_char_w;
        let n = if seg_width <= available_width {
            1
        } else {
            (seg_width / available_width).ceil() as usize
        };
        total += n.max(1);
    }
    total.max(1)
}

/// Где ставить многоточие, когда однострочный текст не влезает в отведённую
/// ширину.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Elide {
    /// Обрезать хвост: `/home/master/Pro…`. Поведение по умолчанию.
    #[default]
    End,
    /// Схлопывать середину, сохраняя начало и конец: `/home/…/synthos`. Для
    /// путей (есть `/` или `\`) выкидываются целые сегменты, для остального —
    /// символы. Включает однострочный режим, даже если `max_lines` не задан.
    Middle,
}

/// Сжимает середину строки, пока она не влезет в `available_width`.
fn elide_middle<'a>(
    text: &'a str,
    available_width: f32,
    font_size: f32,
    bold: impl Into<crate::text::FontWeight>,
    font_family: Option<&str>,
    tm: &dyn crate::widget::context::TextMeasure,
) -> std::borrow::Cow<'a, str> {
    let bold: u16 = bold.into().0;
    let measure =
        |s: &str| tm.measure_text_width_weight(s, font_size, s.chars().count(), bold, font_family);
    // Многострочный текст сжимать по середине бессмысленно — берём первую строку.
    let text = match text.split_once('\n') {
        Some((first, _)) => first,
        None => text,
    };
    if !available_width.is_finite() || available_width <= 0.0 || measure(text) <= available_width {
        return std::borrow::Cow::Borrowed(text);
    }
    if let Some(s) = elide_path_segments(text, available_width, &measure) {
        return std::borrow::Cow::Owned(s);
    }
    std::borrow::Cow::Owned(elide_chars(text, available_width, &measure))
}

/// Путь: выкидываем сегменты из середины, сохраняя корень и хвост.
/// `/home/master/Projects/2027/synthos` → `/home/…/2027/synthos` → `…/synthos`.
/// Возвращает `None`, если строка не похожа на путь.
fn elide_path_segments(
    text: &str,
    available_width: f32,
    measure: &dyn Fn(&str) -> f32,
) -> Option<String> {
    let sep = if text.contains('/') {
        '/'
    } else if text.contains('\\') {
        '\\'
    } else {
        return None;
    };
    // Хвостовой разделитель («…/synthos/») в сжатом виде только мешает.
    let trimmed = text.strip_suffix(sep).unwrap_or(text);
    let segments: Vec<&str> = trimmed.split(sep).filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return None;
    }
    let absolute = trimmed.starts_with(sep);
    let root = if absolute {
        String::from(sep)
    } else {
        String::new()
    };
    let joined = |parts: &[&str]| parts.join(&sep.to_string());

    // Сначала держим первый сегмент («~», «home»), отдавая хвост по одному.
    // Верхняя граница — `len - 1`: при большем `keep` выкидывать из середины
    // нечего, и кандидат выходит длиннее исходной строки, которая уже не
    // влезла.
    let head = segments[0];
    for keep in (1..segments.len() - 1).rev() {
        let tail = joined(&segments[segments.len() - keep..]);
        let candidate = format!("{root}{head}{sep}{ELLIPSIS}{sep}{tail}");
        if measure(&candidate) <= available_width {
            return Some(candidate);
        }
    }
    // Не влезло даже с одним сегментом хвоста — жертвуем началом.
    for keep in (1..segments.len()).rev() {
        let tail = joined(&segments[segments.len() - keep..]);
        let candidate = format!("{ELLIPSIS}{sep}{tail}");
        if measure(&candidate) <= available_width {
            return Some(candidate);
        }
    }
    // Остался один сегмент, и тот длинный — режем его посимвольно.
    Some(elide_chars(
        segments[segments.len() - 1],
        available_width,
        measure,
    ))
}

/// Посимвольное сжатие середины: наращиваем начало и конец от `…`, пока влезает.
fn elide_chars(text: &str, available_width: f32, measure: &dyn Fn(&str) -> f32) -> String {
    if measure(ELLIPSIS) > available_width {
        return ELLIPSIS.to_string();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    // head — сколько символов слева, tail — сколько справа; растим по очереди,
    // начиная с хвоста: он информативнее (имя файла, расширение).
    let mut head = 0usize;
    let mut tail = 0usize;
    loop {
        let grow_tail = tail <= head;
        let (nh, nt) = if grow_tail {
            (head, tail + 1)
        } else {
            (head + 1, tail)
        };
        if nh + nt >= n {
            break;
        }
        let start = chars[nh].0;
        let end = chars[n - nt].0;
        let candidate = format!("{}{ELLIPSIS}{}", &text[..start], &text[end..]);
        if measure(&candidate) > available_width {
            break;
        }
        head = nh;
        tail = nt;
    }
    if head + tail == 0 {
        return ELLIPSIS.to_string();
    }
    let start = chars[head].0;
    let end = chars[n - tail].0;
    format!("{}{ELLIPSIS}{}", &text[..start], &text[end..])
}

pub struct Text {
    text: String,
    color: Option<Color>,
    font_weight: Option<u16>,
    dark_color: Option<Color>,
    theme: Option<Arc<Mutex<bool>>>,
    max_lines: Option<usize>,
    elide: Elide,
    selectable: bool,
    /// Удержание/правый щелчок отдаёт слово обработчику `set_word_lookup`.
    word_lookup: bool,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
            font_weight: None,
            dark_color: None,
            theme: None,
            max_lines: None,
            elide: Elide::End,
            selectable: false,
            word_lookup: true,
        }
    }

    /// Слово под пальцем для `set_word_lookup` (по умолчанию включено).
    pub fn word_lookup(mut self, on: bool) -> Self {
        self.word_lookup = on;
        self
    }

    pub fn selectable(mut self, on: bool) -> Self {
        self.selectable = on;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn font_weight(mut self, weight: u16) -> Self {
        self.font_weight = Some(weight);
        self
    }

    pub fn bold(self) -> Self {
        self.font_weight(700)
    }

    pub fn dark_mode(mut self, dark_color: Color, theme: Arc<Mutex<bool>>) -> Self {
        self.dark_color = Some(dark_color);
        self.theme = Some(theme);
        self
    }

    pub fn max_lines(mut self, n: usize) -> Self {
        self.max_lines = Some(n.max(1));
        self
    }

    /// Как сжимать текст, который не влезает. [`Elide::Middle`] подразумевает
    /// одну строку, поэтому отдельный `max_lines(1)` не нужен.
    pub fn elide(mut self, elide: Elide) -> Self {
        self.elide = elide;
        self
    }
}

impl Text {
    /// Собрать элемент. Отдельно от [`Widget::create_element`], чтобы тесты
    /// могли работать с конкретным типом, а не с `Box<dyn Element>`.
    fn element(&self) -> TextElement {
        TextElement {
            id: ElementId::new(),
            bounds: Rect::zero(),
            text: self.text.clone(),
            color: self
                .color
                .unwrap_or_else(crate::theme_fallback::fallback_fg_strong),
            base_color: self.color,
            base_font_weight: self.font_weight,
            base_max_lines: match self.elide {
                Elide::Middle => Some(self.max_lines.unwrap_or(1)),
                Elide::End => self.max_lines,
            },
            font_size: DEFAULT_FONT_SIZE,
            dark_color: self.dark_color,
            theme: self.theme.clone(),
            classes: Vec::new(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss_font_weight: self.font_weight.unwrap_or(400),
            color_anim: None,
            color_before_reset: None,
            mss_italic: false,
            mss_text_box_font: None,
            mss_text_align: None,
            mss_text_valign: false,
            mss_text_decoration: crate::mss::TextDecoration::None,
            kf_mss: crate::mss::MssFields::new(),
            mss_font_family: None,
            mss_letter_spacing: 0.0,
            mss_text_transform: None,
            mss_text_shadow: None,
            mss_text_shadows: Vec::new(),
            mss_text_glow: None,
            mss_text_gradient: None,
            mss_text_animation: None,
            fx_time: 0.0,
            fx_since_frame: 0.0,
            mss_text_stroke: None,
            mss_line_height: None,
            mss_padding_left: 0.0,
            mss_padding_right: 0.0,
            mss_padding_top: 0.0,
            mss_padding_bottom: 0.0,
            max_render_width: f32::INFINITY,
            text_measure: None,
            mss_max_lines: match self.elide {
                Elide::Middle => Some(self.max_lines.unwrap_or(1)),
                Elide::End => self.max_lines,
            },
            mss_elide: self.elide,
            mss_width: None,
            mss_height: None,
            selectable: self.selectable,
            word_lookup: self.word_lookup,
            selection: TextSelectionState::new(),
            cursor_pos: 0,
            mouse_selecting: false,
            mss_selection_color: DEFAULT_SELECTION_COLOR,
            last_click_at: None,
            click_count: 0,
        }
    }
}

impl Widget for Text {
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

    fn mount(&self, _tree: &mut super::ElementTree, _parent_id: ElementId) {}
}

struct TextElement {
    id: ElementId,
    bounds: Rect,
    text: String,
    color: Color,
    /// Перетекание цвета при смене темы: (откуда, прошло с, длительность с, кривая).
    color_anim: Option<(Color, f32, f32, crate::animation::Easing)>,
    /// Цвет до сброса каскадом — начало перетекания.
    color_before_reset: Option<Color>,
    /// Значения, заданные самим виджетом (`Text::color`, `font_weight`,
    /// `max_lines`). Text хранит стили плоскими полями, а не `MssFields`,
    /// поэтому сбрасывать их в `reset_mss_styles` надо не в ноль, а сюда —
    /// иначе снятое MSS-правило унесло бы с собой и настройки билдера.
    base_color: Option<Color>,
    base_font_weight: Option<u16>,
    base_max_lines: Option<usize>,
    font_size: f32,
    dark_color: Option<Color>,
    theme: Option<Arc<Mutex<bool>>>,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss_font_weight: u16,
    /// MSS `font-style: italic|oblique` — наклонные глифы.
    mss_italic: bool,
    /// `text-box-edge`: `Some(true)` (`text`) — вертикаль по метрикам шрифта (образец «Hg»),
    /// `Some(false)` (`ink`) — по контуру глифов текста; `None` — как решит рендерер: по
    /// метрикам, если в тексте есть буквы или цифры, иначе по контуру.
    mss_text_box_font: Option<bool>,
    mss_text_align: Option<crate::mss::TextAlign>,
    /// Задан `text-vertical-align`: текст занимает всю доступную высоту, чтобы
    /// выровняться в ней. Один `text-align` — только горизонталь.
    mss_text_valign: bool,
    mss_text_decoration: crate::mss::TextDecoration,
    /// Стили только для @keyframes и переходов дерева (своих MssFields у текста нет —
    /// без них `animation:` на Text молча не работал).
    kf_mss: crate::mss::MssFields,
    mss_font_family: Option<String>,
    mss_letter_spacing: f32,
    mss_text_transform: Option<crate::mss::fields::TextTransform>,
    mss_text_shadow: Option<crate::mss::fields::TextShadow>,
    /// Все слои `text-shadow` (через запятую); при одном слое он же в
    /// `mss_text_shadow`, при нескольких — рисуются через `TextFx`.
    mss_text_shadows: Vec<crate::mss::fields::TextShadow>,
    /// MSS `text-glow`.
    mss_text_glow: Option<crate::mss::fields::TextGlow>,
    /// MSS `text-gradient` (линейный).
    mss_text_gradient: Option<crate::core::Gradient>,
    /// MSS `text-animation`.
    mss_text_animation: Option<crate::mss::fields::TextAnimation>,
    /// Время анимации текста, с (фаза — доля периода).
    fx_time: f32,
    /// С прошлого кадра анимации текста, с: кадры — не чаще `TEXT_FX_FPS`.
    fx_since_frame: f32,
    mss_text_stroke: Option<crate::mss::fields::TextStroke>,
    mss_line_height: Option<crate::mss::fields::LineHeight>,
    mss_padding_left: f32,
    mss_padding_right: f32,
    mss_padding_top: f32,
    mss_padding_bottom: f32,
    max_render_width: f32,
    text_measure: Option<std::sync::Arc<dyn crate::widget::context::TextMeasure>>,
    mss_max_lines: Option<usize>,
    mss_elide: Elide,
    mss_width: Option<crate::mss::Dimension>,
    mss_height: Option<crate::mss::Dimension>,

    selectable: bool,
    word_lookup: bool,
    selection: TextSelectionState,
    cursor_pos: usize,
    mouse_selecting: bool,
    mss_selection_color: Color,
    last_click_at: Option<Instant>,
    click_count: u8,
}

/// Частота кадров `text-animation`: плавно для блика и перелива и вдвое
/// дешевле 60 к/с — виджеты рабочего стола анимируются постоянно.
const TEXT_FX_FPS: f32 = 30.0;

impl TextElement {
    /// Эффекты текста для списка отрисовки: несколько слоёв тени, свечение,
    /// градиент, анимация. Один слой тени без прочего идёт старым путём
    /// (`text_shadow` команды).
    fn text_fx(&self) -> Option<Arc<crate::mss::fields::TextFx>> {
        let shadows = if self.mss_text_shadows.len() > 1 {
            self.mss_text_shadows.clone()
        } else {
            Vec::new()
        };
        let fx = crate::mss::fields::TextFx {
            shadows,
            glow: self.mss_text_glow,
            gradient: self.mss_text_gradient.clone(),
            animation: self.mss_text_animation.map(|a| a.kind),
            phase: self
                .mss_text_animation
                .map_or(0.0, |a| (self.fx_time / a.period).fract()),
        };
        (!fx.is_empty()).then(|| Arc::new(fx))
    }

    /// Шаг `text-animation`: время идёт всегда, кадр (перерисовка этого
    /// текста) — не чаще [`TEXT_FX_FPS`]; между кадрами цикл будится тиком
    /// без кадра (`request_tick`), а не vsync'ом всего окна.
    fn tick_text_animation(&mut self, dt: f32) -> bool {
        if self.mss_text_animation.is_none() {
            return false;
        }
        let interval = 1.0 / TEXT_FX_FPS;
        self.fx_time += dt;
        self.fx_since_frame += dt;
        if self.fx_since_frame + 0.002 >= interval {
            self.fx_since_frame = 0.0;
            self.mark_dirty(DirtyFlags::RENDER);
            true
        } else {
            #[cfg(feature = "winit")]
            crate::app::request_tick(std::time::Duration::from_secs_f32(
                interval - self.fx_since_frame,
            ));
            false
        }
    }

    /// Текст в том виде, в каком он попадёт на экран: с применённым
    /// `text-transform`. Мерить надо именно его — заглавные шире строчных,
    /// и по неперевёрнутой строке ширина выходит заниженной.
    fn display_text(&self) -> std::borrow::Cow<'_, str> {
        match self.mss_text_transform {
            Some(crate::mss::fields::TextTransform::Uppercase) => {
                std::borrow::Cow::Owned(self.text.to_uppercase())
            }
            Some(crate::mss::fields::TextTransform::Lowercase) => {
                std::borrow::Cow::Owned(self.text.to_lowercase())
            }
            Some(crate::mss::fields::TextTransform::Capitalize) => {
                let mut result = String::with_capacity(self.text.len());
                let mut cap_next = true;
                for c in self.text.chars() {
                    if cap_next && c.is_alphabetic() {
                        for uc in c.to_uppercase() {
                            result.push(uc);
                        }
                        cap_next = false;
                    } else {
                        result.push(c);
                        if c.is_whitespace() {
                            cap_next = true;
                        }
                    }
                }
                std::borrow::Cow::Owned(result)
            }
            _ => std::borrow::Cow::Borrowed(&self.text),
        }
    }

    /// Ширина строки с учётом разрядки: `FontAtlas::emit_glyph_spaced`
    /// добавляет `letter-spacing` после каждого глифа, последний включительно.
    fn measure_line(&self, line: &str, bold: impl Into<crate::text::FontWeight>) -> f32 {
        let bold: u16 = bold.into().0;
        let chars = line.chars().count();
        let base = self
            .text_measure
            .as_ref()
            .map(|tm| {
                tm.measure_text_width_weight(
                    line,
                    self.font_size,
                    chars,
                    bold,
                    self.mss_font_family.as_deref(),
                )
            })
            .unwrap_or_else(|| chars as f32 * self.font_size * 0.65);
        base + self.mss_letter_spacing * chars as f32
    }

    fn effective_color(&self) -> Color {
        let base = if let (Some(dark), Some(theme)) = (&self.dark_color, &self.theme) {
            if *theme.lock().unwrap_or_else(|e| e.into_inner()) {
                *dark
            } else {
                self.color
            }
        } else {
            self.color
        };
        match self.color_anim {
            Some((from, elapsed, dur, easing)) if dur > 0.0 => {
                from.lerp(&base, easing.apply((elapsed / dur).clamp(0.0, 1.0)))
            }
            _ => base,
        }
    }

    /// Слово под точкой с учётом переноса строк.
    fn word_hit(&self, pos: Point) -> Option<crate::widget::word_lookup::WordHit> {
        let (pl, pr, pt) = (
            self.mss_padding_left,
            self.mss_padding_right,
            self.mss_padding_top,
        );
        let width = if self.mss_text_align.is_some() && self.bounds.size.width > 0.0 {
            (self.bounds.size.width - pl - pr).max(0.0)
        } else if self.max_render_width.is_finite() {
            (self.max_render_width - pl - pr).max(self.bounds.size.width - pl - pr)
        } else {
            (self.bounds.size.width - pl - pr).max(10000.0)
        };
        let line_height = self
            .mss_line_height
            .map(|lh| lh.resolve(self.font_size))
            .unwrap_or(self.font_size * 1.3);
        let line = ((pos.y - self.bounds.origin.y - pt) / line_height.max(1.0)).max(0.0) as usize;
        let x = pos.x - self.bounds.origin.x - pl;
        let byte = match self.text_measure.as_ref() {
            Some(tm) => {
                let positions = crate::widget::word_lookup::char_positions(
                    &self.text,
                    width,
                    self.font_size,
                    self.mss_font_weight,
                    self.mss_font_family.as_deref(),
                    tm.as_ref(),
                );
                crate::widget::word_lookup::byte_at(&positions, line, x)?
            }
            None => self.hit_test_byte(pos),
        };
        crate::widget::word_lookup::word_at(&self.text, byte, pos)
    }

    /// Ширина переноса — та же, что при отрисовке.
    fn wrap_width(&self) -> f32 {
        let (pl, pr) = (self.mss_padding_left, self.mss_padding_right);
        if self.mss_text_align.is_some() && self.bounds.size.width > 0.0 {
            (self.bounds.size.width - pl - pr).max(0.0)
        } else if self.max_render_width.is_finite() {
            (self.max_render_width - pl - pr).max(self.bounds.size.width - pl - pr)
        } else {
            (self.bounds.size.width - pl - pr).max(10000.0)
        }
    }

    fn line_step(&self) -> f32 {
        self.mss_line_height
            .map(|lh| lh.resolve(self.font_size))
            .unwrap_or(self.font_size * 1.3)
            .max(1.0)
    }

    /// Раскладка символов многострочного текста (байт, строка, x начала, x конца);
    /// `None` — текст в одну строку (однострочное выделение) или нечем мерить.
    fn multiline_positions(&self) -> Option<Vec<(usize, usize, f32, f32)>> {
        if self.mss_max_lines == Some(1)
            || self.mss_elide == Elide::Middle
            || self.mss_text_transform.is_some()
        {
            return None;
        }
        let tm = self.text_measure.as_ref()?;
        let width = self.wrap_width();
        let pos = crate::widget::word_lookup::char_positions(
            &self.text,
            width,
            self.font_size,
            self.mss_font_weight,
            self.mss_font_family.as_deref(),
            tm.as_ref(),
        );
        // строк больше одной: перевод строки или перенос
        let multi = self.text.contains('\n') || pos.last().is_some_and(|p| p.1 > 0);
        multi.then_some(pos)
    }

    /// Байт под точкой в многострочном тексте: строка по y, символ по x;
    /// правее конца строки — за последним символом, выше/ниже — край текста.
    fn hit_test_multiline(&self, pos: Point, positions: &[(usize, usize, f32, f32)]) -> usize {
        let y = pos.y - self.bounds.origin.y - self.mss_padding_top;
        if y < 0.0 {
            return 0;
        }
        let line = (y / self.line_step()) as usize;
        let x = pos.x - self.bounds.origin.x - self.mss_padding_left;
        let on_line: Vec<&(usize, usize, f32, f32)> =
            positions.iter().filter(|p| p.1 == line).collect();
        if on_line.is_empty() {
            // пустая строка: начало следующей строки (минус перевод строки), ниже текста — конец
            return match positions.iter().find(|p| p.1 > line) {
                Some(p) => p.0.saturating_sub(1),
                None => self.text.len(),
            };
        }
        for p in &on_line {
            if x < (p.2 + p.3) / 2.0 {
                return p.0;
            }
        }
        let last = on_line[on_line.len() - 1];
        last.0
            + self.text[last.0..]
                .chars()
                .next()
                .map_or(0, |c| c.len_utf8())
    }

    fn hit_test_byte(&self, pos: Point) -> usize {
        if let Some(positions) = self.multiline_positions() {
            return self.hit_test_multiline(pos, &positions);
        }
        let pl = self.mss_padding_left;
        let x_local = (pos.x - self.bounds.origin.x - pl)
            .max(0.0)
            .min((self.bounds.size.width - pl - self.mss_padding_right).max(0.0));
        let char_idx = if let Some(tm) = self.text_measure.as_ref() {
            tm.hit_test_char_styled(
                &self.text,
                self.font_size,
                x_local,
                self.mss_font_family.as_deref(),
            )
        } else {
            let avg = self.font_size * 0.55;
            (x_local / avg.max(1.0)) as usize
        };
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }
}

impl Element for TextElement {
    fn mss(&self) -> Option<&crate::mss::MssFields> {
        Some(&self.kf_mss)
    }
    fn mss_mut(&mut self) -> Option<&mut crate::mss::MssFields> {
        Some(&mut self.kf_mss)
    }
    fn setup_keyframe_animation(
        &mut self,
        style: &ComputedStyle,
        stylesheet: &crate::mss::StyleSheet,
    ) {
        // своих MssFields у текста нет — из стиля берётся только имя анимации
        self.kf_mss.animation_name = crate::mss::MssFields::animation_name_of(style);
        if self.kf_mss.animation_name.is_none() {
            self.kf_mss.keyframe_animation = None;
        }
        self.kf_mss.setup_keyframe_animation(style, stylesheet);
    }
    fn text_stroke(&self) -> Option<crate::mss::fields::TextStroke> {
        self.mss_text_stroke
    }

    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(widget) = widget.as_any().downcast_ref::<Text>() {
            let text_changed = self.text != widget.text;
            if text_changed {
                self.selection.clear();
                self.cursor_pos = 0;
                self.mouse_selecting = false;
            }
            self.selectable = widget.selectable;
            self.word_lookup = widget.word_lookup;
            self.text = widget.text.clone();
            self.base_color = widget.color;
            self.base_font_weight = widget.font_weight;
            if let Some(c) = widget.color {
                self.color = c;
            }
            if let Some(fw) = widget.font_weight {
                self.mss_font_weight = fw;
            }
            self.dark_color = widget.dark_color;
            self.theme = widget.theme.clone();
            let new_max_lines = match widget.elide {
                Elide::Middle => Some(widget.max_lines.unwrap_or(1)),
                Elide::End => widget.max_lines,
            };
            self.base_max_lines = new_max_lines;
            let max_lines_changed = new_max_lines.is_some() && self.mss_max_lines != new_max_lines;
            if let Some(n) = new_max_lines {
                self.mss_max_lines = Some(n);
            }
            let elide_changed = self.mss_elide != widget.elide;
            self.mss_elide = widget.elide;
            let mut flags = DirtyFlags::RENDER;
            if text_changed || max_lines_changed || elide_changed {
                flags |= DirtyFlags::LAYOUT;
            }
            self.mark_dirty(flags);
        }
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let pad_h = self.mss_padding_left + self.mss_padding_right;
        let pad_v = self.mss_padding_top + self.mss_padding_bottom;
        let bold: u16 = self.mss_font_weight;
        let measured = self.display_text();
        let text_width = measured
            .split('\n')
            .map(|line| self.measure_line(line, bold))
            .fold(0.0f32, f32::max);
        let line_height = self
            .mss_line_height
            .map(|lh| lh.resolve(self.font_size))
            .unwrap_or(self.font_size * 1.3);
        // Явные размеры (MSS width/height) резолвим относительно родителя.
        let explicit_w = self
            .mss_width
            .and_then(|d| d.resolve_opt(constraints.containing_block.width));
        let explicit_h = self
            .mss_height
            .and_then(|d| d.resolve_opt(constraints.containing_block.height));
        let available_width = if let Some(w) = explicit_w {
            (w - pad_h).max(1.0)
        } else if constraints.max_width.is_finite() {
            (constraints.max_width - pad_h).max(1.0)
        } else {
            f32::INFINITY
        };
        let line_count = if available_width.is_finite() {
            self.text_measure
                .as_ref()
                .map(|tm| {
                    count_visual_lines_via_measure(
                        &self.text,
                        available_width,
                        self.font_size,
                        bold,
                        self.mss_font_family.as_deref(),
                        tm.as_ref(),
                    )
                })
                .unwrap_or_else(|| {
                    count_visual_lines_approx(&self.text, available_width, self.font_size)
                })
        } else {
            self.text.chars().filter(|&c| c == '\n').count() + 1
        };
        let line_count = line_count.min(self.mss_max_lines.unwrap_or(usize::MAX));
        let natural_height = line_height * line_count as f32 + pad_v;
        let aligned = self.mss_text_align.is_some();
        let width = if let Some(w) = explicit_w {
            w
        } else if aligned && constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            (text_width + pad_h).min(constraints.max_width)
        };
        // По высоте `text-align` ничего не растягивает: в Row с ограниченной
        // высотой текст «по правому краю» иначе занимал всю колонку и отнимал
        // место у соседей (заголовок таблицы syn-systeminfo). Жёсткую высоту
        // (бокс, кнопка) соблюдаем — в ней текст центрируется по вертикали;
        // всю доступную высоту берёт только явный `text-vertical-align`.
        let height = if let Some(h) = explicit_h {
            h
        } else if aligned && self.mss_text_valign && constraints.max_height.is_finite() {
            constraints.max_height
        } else if aligned {
            natural_height
                .max(constraints.min_height)
                .min(constraints.max_height)
        } else {
            natural_height.min(constraints.max_height)
        };
        // Отрисовка/выравнивание внутри явной ширины, а не всего max_width.
        self.max_render_width = explicit_w.unwrap_or(constraints.max_width);
        let size = Size::new(width, height);
        self.bounds = Rect::new(self.bounds.origin, size);
        size
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        let pl = self.mss_padding_left;
        let pr = self.mss_padding_right;
        let pt = self.mss_padding_top;
        let pb = self.mss_padding_bottom;
        let pad_h = pl + pr;
        let pad_v = pt + pb;
        // Выравнивание (`text-align`) — внутри своей ширины: в `Row` текст
        // меряется с бесконечной max_width, и центр «10000-пиксельной» полосы
        // уносил надпись за край (кнопка «значок + подпись» без подписи).
        let render_width = if self.mss_text_align.is_some() && self.bounds.size.width > 0.0 {
            (self.bounds.size.width - pad_h).max(0.0)
        } else if self.max_render_width.is_finite() {
            (self.max_render_width - pad_h).max(self.bounds.size.width - pad_h)
        } else {
            (self.bounds.size.width - pad_h).max(10000.0)
        };
        let render_bounds = Rect::new(
            Point::new(self.bounds.origin.x + pl, self.bounds.origin.y + pt),
            Size::new(render_width, (self.bounds.size.height - pad_v).max(0.0)),
        );

        // Та же строка, по которой считалась ширина в `layout` — иначе бокс
        // и надпись расходятся.
        let display_text = self.display_text();

        let bold: u16 = self.mss_font_weight;
        let tm: Option<&dyn crate::widget::context::TextMeasure> = self.text_measure.as_deref();
        let display_text: std::borrow::Cow<str> =
            if let (Elide::Middle, Some(tm)) = (self.mss_elide, tm) {
                match elide_middle(
                    display_text.as_ref(),
                    render_width,
                    self.font_size,
                    bold,
                    self.mss_font_family.as_deref(),
                    tm,
                ) {
                    std::borrow::Cow::Borrowed(s) if s.len() == display_text.len() => display_text,
                    other => std::borrow::Cow::Owned(other.into_owned()),
                }
            } else if let Some(n) = self.mss_max_lines {
                match truncate_to_lines(
                    display_text.as_ref(),
                    render_width,
                    n,
                    self.font_size,
                    bold,
                    self.mss_font_family.as_deref(),
                    tm,
                ) {
                    std::borrow::Cow::Borrowed(_) => display_text,
                    std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s),
                }
            } else {
                display_text
            };

        let align = self
            .mss_text_align
            .unwrap_or(crate::mss::TextAlign::DEFAULT);
        // Однострочный режим (max_lines=1 / elide) рисуется без переноса:
        // строка уже усечена по ширине, а рисовать её с переносом опасно —
        // 1px расхождения измерений перекидывали бы хвост на вторую строку.
        let single_line = self.mss_max_lines == Some(1) || self.mss_elide == Elide::Middle;
        let text_fx = self.text_fx();
        let has_extra = self.mss_letter_spacing != 0.0
            || self.mss_text_shadow.is_some()
            || text_fx.is_some()
            || self.mss_text_transform.is_some();

        if self.selectable {
            if let Some((sel_start, sel_end)) = self.selection.range(self.cursor_pos) {
                let sel_text = self.text.as_str();
                let s = sel_start.min(sel_text.len());
                let e = sel_end.min(sel_text.len());
                let multi = if e > s {
                    self.multiline_positions()
                } else {
                    None
                };
                if let Some(positions) = multi {
                    // многострочный: прямоугольник на каждую строку выделения
                    let step = self.line_step();
                    let mut rows: std::collections::BTreeMap<usize, (f32, f32)> =
                        Default::default();
                    for p in positions.iter().filter(|p| p.0 >= s && p.0 < e) {
                        let r = rows.entry(p.1).or_insert((p.2, p.3));
                        r.0 = r.0.min(p.2);
                        r.1 = r.1.max(p.3);
                    }
                    for (line, (x0, x1)) in rows {
                        let rect = Rect::new(
                            Point::new(
                                render_bounds.origin.x + x0,
                                render_bounds.origin.y + line as f32 * step,
                            ),
                            Size::new((x1 - x0).max(1.0), step),
                        );
                        list.push_rect(rect, self.mss_selection_color, [2.0; 4]);
                    }
                } else if e > s {
                    list.push_text_selection(
                        sel_text,
                        s,
                        e,
                        render_bounds.origin.x,
                        render_bounds.origin.y,
                        self.font_size + 2.0,
                        self.font_size,
                        self.mss_selection_color,
                    );
                }
            }
        }

        let prev_fx = text_fx.map(|fx| list.set_text_fx(Some(fx)));
        let prev_italic = list.set_text_italic(self.mss_italic);
        let prev_line_height =
            list.set_text_line_height(self.mss_line_height.map(|lh| lh.resolve(self.font_size)));
        // пустой образец — явная центровка по контуру (`ink`)
        let prev_bbox = self.mss_text_box_font.map(|font| {
            list.set_text_bbox_sample(Some(compact_str::CompactString::const_new(if font {
                "Hg"
            } else {
                ""
            })))
        });
        if has_extra
            || self.mss_text_align.is_some()
            || self.mss_font_family.is_some()
            // Любой вес, кроме обычного: `push_text` веса не несёт, а замер
            // шёл с ним — полужирный 600 мерился шире, чем рисовался.
            || self.mss_font_weight != 400
            || self.mss_text_decoration != crate::mss::TextDecoration::None
        {
            list.push_text_full(
                &display_text,
                render_bounds,
                self.effective_color(),
                self.font_size,
                align,
                self.mss_text_decoration,
                self.mss_font_weight,
                self.mss_font_family.clone(),
                self.mss_letter_spacing,
                self.mss_text_shadow.clone(),
                single_line,
            );
        } else if single_line {
            list.push_text_singleline(
                &display_text,
                render_bounds,
                self.effective_color(),
                self.font_size,
                align,
                self.mss_font_weight,
            );
        } else {
            list.push_text(
                &display_text,
                render_bounds,
                self.effective_color(),
                self.font_size,
            );
        }
        list.set_text_italic(prev_italic);
        list.set_text_line_height(prev_line_height);
        if let Some(prev) = prev_fx {
            list.set_text_fx(prev);
        }
        if let Some(prev) = prev_bbox {
            list.set_text_bbox_sample(prev);
        }
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        // Слово под пальцем: удержание (касание) или правый щелчок мыши.
        let lookup_at = match event {
            Event::LongPress { position } => Some(*position),
            Event::MouseDown {
                button: MouseButton::Right,
                position,
            } => Some(*position),
            _ => None,
        };
        if let Some(pos) = lookup_at {
            if self.word_lookup
                && self.bounds.contains(pos)
                && crate::widget::word_lookup::enabled()
            {
                if let Some(hit) = self.word_hit(pos) {
                    if crate::widget::word_lookup::dispatch(&hit) {
                        return EventResult::Handled;
                    }
                }
            }
        }
        if !self.selectable {
            return EventResult::Ignored;
        }

        match event {
            Event::MouseMove(pos) => {
                if self.mouse_selecting {
                    self.cursor_pos = self.hit_test_byte(*pos);
                    crate::clipboard::set_active_selection(
                        self.selection.selected_text(&self.text, self.cursor_pos).map(str::to_string),
                    );
                    self.mark_dirty(DirtyFlags::RENDER);
                    ctx.set_cursor(CursorIcon::Text);
                    return EventResult::Handled;
                }
                if self.bounds.contains(*pos) {
                    ctx.set_cursor(CursorIcon::Text);
                }
                EventResult::Ignored
            }
            Event::MouseDown {
                button: MouseButton::Left,
                position,
            } => {
                if !self.bounds.contains(*position) {
                    if self.selection.anchor.is_some() {
                        self.selection.clear();
                        self.mouse_selecting = false;
                        crate::clipboard::set_active_selection(None);
                        ctx.release_text_selection();
                        self.mark_dirty(DirtyFlags::RENDER);
                    }
                    return EventResult::Ignored;
                }
                let byte = self.hit_test_byte(*position);
                let now = Instant::now();
                let within = self
                    .last_click_at
                    .map(|t| now.duration_since(t).as_millis() < 300)
                    .unwrap_or(false);
                if within {
                    self.click_count = (self.click_count + 1).min(3);
                } else {
                    self.click_count = 1;
                }
                self.last_click_at = Some(now);

                match self.click_count {
                    2 => {
                        self.selection.select_word(&self.text, byte);
                        self.cursor_pos =
                            self.selection.range(byte).map(|(_, e)| e).unwrap_or(byte);
                        self.mouse_selecting = false;
                    }
                    3 => {
                        self.selection.select_all();
                        self.cursor_pos = self.text.len();
                        self.mouse_selecting = false;
                    }
                    _ => {
                        self.selection.start(byte);
                        self.cursor_pos = byte;
                        self.mouse_selecting = true;
                    }
                }
                crate::clipboard::set_active_selection(
                    self.selection.selected_text(&self.text, self.cursor_pos).map(str::to_string),
                );
                ctx.claim_text_selection();
                self.mark_dirty(DirtyFlags::RENDER);
                EventResult::Handled
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } => {
                if self.mouse_selecting {
                    self.mouse_selecting = false;
                    crate::clipboard::set_active_selection(
                        self.selection.selected_text(&self.text, self.cursor_pos).map(str::to_string),
                    );
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::KeyDown(Key::C) if ctx.modifiers.ctrl => {
                if let Some(text) = self.selection.selected_text(&self.text, self.cursor_pos) {
                    ctx.copy_to_clipboard(text);
                    return EventResult::Handled;
                }
                EventResult::Ignored
            }
            Event::KeyDown(Key::A) if ctx.modifiers.ctrl => {
                self.selection.select_all();
                self.cursor_pos = self.text.len();
                crate::clipboard::set_active_selection(
                    self.selection.selected_text(&self.text, self.cursor_pos).map(str::to_string),
                );
                ctx.claim_text_selection();
                self.mark_dirty(DirtyFlags::RENDER);
                EventResult::Handled
            }
            Event::FocusLost => {
                self.mouse_selecting = false;
                self.last_click_at = None;
                self.click_count = 0;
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
        self.bounds = Rect::new(pos, self.bounds.size);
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

    fn mount(&mut self, tree: &mut super::ElementTree) {
        self.text_measure = tree.text_measure.clone();
    }

    fn element_type_name(&self) -> &str {
        "Text"
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.apply_style(style);
        if let (Some(from), Some((secs, easing))) = (
            self.color_before_reset.take(),
            crate::mss::fields::element_theme_transition(),
        ) {
            if from != self.color && secs > 0.0 {
                self.color_anim = Some((from, 0.0, secs, easing));
                self.mark_dirty(DirtyFlags::RENDER | DirtyFlags::ANIMATION);
            }
        }
    }

    fn animate(&mut self, dt: std::time::Duration) -> bool {
        let fx_frame = self.tick_text_animation(dt.as_secs_f32());
        let Some((_, elapsed, dur, _)) = self.color_anim.as_mut() else {
            return fx_frame;
        };
        *elapsed += dt.as_secs_f32();
        let running = *elapsed < *dur;
        if !running {
            self.color_anim = None;
        }
        self.mark_dirty(DirtyFlags::RENDER);
        running || fx_frame
    }

    /// `text-animation` тикает без кадра на каждом обходе (см. `tick_text_animation`).
    fn wants_animate_tick(&self) -> bool {
        self.mss_text_animation.is_some()
    }

    fn needs_repaint(&self) -> bool {
        self.color_anim.is_some()
    }

    fn ticks_mss_transitions(&self) -> bool {
        true
    }

    /// Каскад зовёт это перед тем, как применить новый набор правил. Без
    /// сброса свойство, которого в новом правиле нет (цвет, padding,
    /// letter-spacing), оставалось бы от старого: `Text.class(if err {"err"}
    /// else {"ok"})` так и оставался бы красным после ухода ошибки.
    fn reset_mss_styles(&mut self) {
        self.color_before_reset =
            crate::mss::fields::element_theme_transition().map(|_| self.effective_color());
        self.color = self
            .base_color
            .unwrap_or_else(crate::theme_fallback::fallback_fg_strong);
        self.font_size = DEFAULT_FONT_SIZE;
        self.mss_font_weight = self.base_font_weight.unwrap_or(400);
        self.mss_italic = false;
        self.mss_text_box_font = None;
        self.mss_text_align = None;
        self.mss_text_valign = false;
        self.mss_text_decoration = crate::mss::TextDecoration::None;
        self.mss_font_family = None;
        self.mss_letter_spacing = 0.0;
        self.mss_text_transform = None;
        self.mss_text_shadow = None;
        self.mss_text_shadows.clear();
        self.mss_text_glow = None;
        self.mss_text_gradient = None;
        self.mss_text_animation = None;
        self.mss_text_stroke = None;
        self.mss_line_height = None;
        self.mss_padding_left = 0.0;
        self.mss_padding_right = 0.0;
        self.mss_padding_top = 0.0;
        self.mss_padding_bottom = 0.0;
        self.mss_width = None;
        self.mss_height = None;
        self.mss_max_lines = self.base_max_lines;
        self.mss_selection_color = DEFAULT_SELECTION_COLOR;
        self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
    }

    fn explicit_dimensions(
        &self,
        parent_width: f32,
        parent_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        (
            self.mss_width.and_then(|d| d.resolve_opt(parent_width)),
            self.mss_height.and_then(|d| d.resolve_opt(parent_height)),
        )
    }

    fn accessibility_info(&self) -> Option<crate::a11y::AccessibilityInfo> {
        Some(crate::a11y::AccessibilityInfo {
            role: crate::a11y::Role::StaticText,
            state: crate::a11y::NodeState::default(),
            properties: crate::a11y::NodeProperties {
                label: Some(self.text.clone()),
                ..Default::default()
            },
        })
    }
}

impl StyledElement for TextElement {
    fn apply_style(&mut self, style: &ComputedStyle) {
        // Явный `Text::color()` важнее цвета, унаследованного от родителя:
        // перебить его может только правило под собственный класс текста
        // (класс без `color` — цвет темы предка не применяется).
        let inherited = style.get(crate::mss::cascade::COLOR_INHERITED).is_some();
        if let Some(color) = style
            .color()
            .filter(|_| self.base_color.is_none() || (!self.classes.is_empty() && !inherited))
        {
            self.color = Color::from_srgb(color.r, color.g, color.b, color.a as f32 / 255.0);
        }
        self.font_size = style.font_size();
        if let Some(fw) = style.font_weight() {
            self.mss_font_weight = fw;
        }
        if let Some(fs) = style.get("font-style").and_then(|v| v.as_string()) {
            self.mss_italic = matches!(fs, "italic" | "oblique");
        }
        if let Some(edge) = style.get("text-box-edge").and_then(|v| v.as_string()) {
            self.mss_text_box_font = match edge {
                "text" => Some(true),
                "ink" => Some(false),
                _ => None,
            };
        }
        if let Some(ta) = style.text_align() {
            self.mss_text_align = Some(ta);
            self.mss_text_valign = style.get("text-vertical-align").is_some();
        }
        // Явные размеры (MSS width/height). Раньше Text их игнорировал, из-за чего
        // text-align растягивал текст на весь max_width и центрированный глиф уезжал.
        self.mss_width = style.width();
        self.mss_height = style.height();
        if let Some(td) = style.text_decoration() {
            self.mss_text_decoration = td;
        }
        if let Some(ff) = style.font_family() {
            self.mss_font_family = Some(ff.to_string());
        }
        if let Some(v) = style.get("letter-spacing").and_then(|v| v.as_px()) {
            self.mss_letter_spacing = v;
        }
        if let Some(s) = style.get("text-transform").and_then(|v| v.as_string()) {
            self.mss_text_transform = match s {
                "uppercase" => Some(crate::mss::fields::TextTransform::Uppercase),
                "lowercase" => Some(crate::mss::fields::TextTransform::Lowercase),
                "capitalize" => Some(crate::mss::fields::TextTransform::Capitalize),
                "none" => Some(crate::mss::fields::TextTransform::None),
                _ => None,
            };
        }
        if let Some(s) = style.get("text-shadow").and_then(|v| v.as_string()) {
            self.mss_text_shadows = crate::mss::fields::TextShadow::parse_list(s);
            self.mss_text_shadow = match self.mss_text_shadows.as_slice() {
                [one] => Some(one.clone()),
                _ => None,
            };
        }
        if let Some(s) = style.get("text-stroke").and_then(|v| v.as_string()) {
            self.mss_text_stroke = crate::mss::fields::TextStroke::parse(s);
        }
        if let Some(v) = style.get("text-glow") {
            self.mss_text_glow = match v {
                crate::mss::StyleValue::Length(px, _) | crate::mss::StyleValue::Number(px)
                    if *px > 0.0 =>
                {
                    Some(crate::mss::fields::TextGlow {
                        radius: *px,
                        color: None,
                    })
                }
                crate::mss::StyleValue::String(s) => crate::mss::fields::TextGlow::parse(s),
                _ => None,
            };
        }
        if let Some(v) = style.get("text-gradient") {
            self.mss_text_gradient = crate::mss::fields::parse_text_gradient(v);
        }
        if let Some(v) = style.get("text-animation") {
            let prev = self.mss_text_animation.map(|a| a.kind);
            self.mss_text_animation = v
                .as_string()
                .and_then(crate::mss::fields::TextAnimation::parse);
            if self.mss_text_animation.map(|a| a.kind) != prev {
                self.fx_time = 0.0;
                self.fx_since_frame = 0.0;
                self.mark_dirty(DirtyFlags::RENDER | DirtyFlags::ANIMATION);
            }
        }
        if let Some(v) = style.get("line-height") {
            self.mss_line_height = match v {
                crate::mss::StyleValue::Number(m) => {
                    Some(crate::mss::fields::LineHeight::Multiplier(*m))
                }
                crate::mss::StyleValue::Length(px, crate::mss::Unit::Px) => {
                    Some(crate::mss::fields::LineHeight::Px(*px))
                }
                _ => self.mss_line_height,
            };
        }
        if let Some(v) = style.get("line-clamp").and_then(|v| v.as_px()) {
            let n = (v.max(1.0)) as usize;
            self.mss_max_lines = Some(n);
        }
        let p = style.padding();
        if p > 0.0 {
            self.mss_padding_left = p;
            self.mss_padding_right = p;
            self.mss_padding_top = p;
            self.mss_padding_bottom = p;
        }
        if let Some(v) = style.get("padding-left").and_then(|v| v.as_px()) {
            self.mss_padding_left = v;
        }
        if let Some(v) = style.get("padding-right").and_then(|v| v.as_px()) {
            self.mss_padding_right = v;
        }
        if let Some(v) = style.get("padding-top").and_then(|v| v.as_px()) {
            self.mss_padding_top = v;
        }
        if let Some(v) = style.get("padding-bottom").and_then(|v| v.as_px()) {
            self.mss_padding_bottom = v;
        }
        if let Some(c) = style.get("selection-color").and_then(|v| v.as_color()) {
            self.mss_selection_color = Color::from_srgb(c.r, c.g, c.b, c.a as f32 / 255.0);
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

pub struct Center {
    child: Option<Box<dyn Widget>>,
}

impl Center {
    pub fn new() -> Self {
        Self { child: None }
    }

    pub fn child(mut self, child: impl Widget + 'static) -> Self {
        self.child = Some(Box::new(child));
        self
    }
}

impl Default for Center {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for Center {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(CenterElement {
            id: ElementId::new(),
            bounds: Rect::zero(),
            classes: Vec::new(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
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

    fn mount(&self, tree: &mut super::ElementTree, parent_id: ElementId) {
        if let Some(child) = &self.child {
            let child_element = child.create_element();
            let child_id =
                tree.insert_with_type_id(child_element, Some(parent_id), child.as_any().type_id());
            child.mount(tree, child_id);
        }
    }

    fn child_widgets(&self) -> Vec<&dyn Widget> {
        self.child
            .as_ref()
            .map(|c| vec![c.as_ref() as &dyn Widget])
            .unwrap_or_default()
    }
}

struct CenterElement {
    id: ElementId,
    bounds: Rect,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
}

impl Element for CenterElement {
    fn update(&mut self, _widget: &dyn Widget, _ctx: &mut UpdateContext) {
        self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        // Center заполняет то, что ему дали, но «дали бесконечность» —
        // не размер: в неограниченной по ширине строке (Row меряет
        // не-flex детей с `max_width = INFINITY`) вернуть `inf` значит
        // отправить элемент и всё его содержимое в бесконечность. Тогда
        // размер определяет содержимое — его подставит `measure_center`.
        // Та же развилка, что в `RowElement::layout`.
        let width = if constraints.max_width.is_finite() {
            constraints.max_width
        } else {
            constraints.min_width.max(0.0)
        };
        let height = if constraints.max_height.is_finite() {
            constraints.max_height
        } else {
            constraints.min_height.max(0.0)
        };
        self.bounds = Rect::new(Point::zero(), Size::new(width, height));
        Size::new(width, height)
    }

    fn build_display_list(&self, _list: &mut DisplayList, _clip: Rect) {}

    fn handle_event(&mut self, _event: &Event, _ctx: &mut EventContext) -> EventResult {
        EventResult::Ignored
    }

    fn passthrough_hit_test(&self) -> bool {
        true
    }

    fn children(&self) -> &[ElementId] {
        &[]
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_position(&mut self, pos: Point) {
        self.bounds = Rect::new(pos, self.bounds.size);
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

    fn mount(&mut self, _tree: &mut super::ElementTree) {}

    fn element_type_name(&self) -> &str {
        "Center"
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }
}

impl StyledElement for CenterElement {
    fn apply_style(&mut self, _style: &ComputedStyle) {}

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
    use crate::widget::context::TextMeasure;

    struct MonoMeasure;
    impl TextMeasure for MonoMeasure {
        fn measure_text_width(&self, text: &str, _font_size: f32, char_count: usize) -> f32 {
            (text.chars().take(char_count).count() as f32) * 10.0
        }
        fn hit_test_char(&self, _text: &str, _font_size: f32, x_offset: f32) -> usize {
            (x_offset / 10.0).floor().max(0.0) as usize
        }
    }

    /// `text-animation` перерисовывает текст не чаще ~30 к/с: тик на vsync 60 Гц
    /// кадр не просит, каждый второй — просит; фаза идёт по периоду.
    #[test]
    fn text_animation_frames_are_throttled() {
        let mut el = Text::new("12:34").element();
        let mut st = ComputedStyle::default();
        st.set(
            "text-animation",
            crate::mss::StyleValue::String("shimmer 2s".into()),
        );
        st.set(
            "text-glow",
            crate::mss::StyleValue::String("16px #4fc3f7".into()),
        );
        st.set(
            "text-shadow",
            crate::mss::StyleValue::String("0 0 8 #4fc3f7, 0 2 6 #00000080".into()),
        );
        el.apply_style(&st);
        assert!(el.wants_animate_tick());
        assert!(
            !el.needs_repaint(),
            "между кадрами анимации — без перерисовки окна"
        );
        let vsync = std::time::Duration::from_micros(16_667);
        let frames: Vec<bool> = (0..6).map(|_| el.animate(vsync)).collect();
        assert_eq!(frames, [false, true, false, true, false, true]);
        let fx = el.text_fx().expect("эффекты");
        assert_eq!(fx.shadows.len(), 2);
        assert_eq!(fx.glow.map(|g| g.radius), Some(16.0));
        assert!((fx.phase - 0.05).abs() < 1e-3, "фаза {}", fx.phase);
        // `none` снимает анимацию
        el.reset_mss_styles();
        let mut st = ComputedStyle::default();
        st.set(
            "text-animation",
            crate::mss::StyleValue::String("none".into()),
        );
        el.apply_style(&st);
        assert!(!el.wants_animate_tick());
        assert!(el.text_fx().is_none());
    }

    #[test]
    fn visual_lines_single_short_line_is_one() {
        let n = count_visual_lines_via_measure("hello", 1000.0, 12.0, false, None, &MonoMeasure);
        assert_eq!(n, 1);
    }

    #[test]
    fn visual_lines_multiple_newlines_counted_when_fit() {
        let n = count_visual_lines_via_measure("a\nb\nc", 1000.0, 12.0, false, None, &MonoMeasure);
        assert_eq!(n, 3);
    }

    #[test]
    fn visual_lines_word_wrap_at_space() {
        let line = "aaa bbb ccc ddd eee fff";
        let n = count_visual_lines_via_measure(line, 100.0, 12.0, false, None, &MonoMeasure);
        assert!(n >= 2, "expected ≥2 visual lines, got {n}");
    }

    #[test]
    fn visual_lines_long_word_breaks_char_level() {
        let n = count_visual_lines_via_measure(
            "a".repeat(20).as_str(),
            50.0,
            12.0,
            false,
            None,
            &MonoMeasure,
        );
        assert!(n >= 4, "expected ≥4 for 20-char word in 50px, got {n}");
    }

    #[test]
    fn visual_lines_per_segment_accumulates() {
        let text = format!("fit\n{}", "a".repeat(20));
        let n = count_visual_lines_via_measure(&text, 50.0, 12.0, false, None, &MonoMeasure);
        assert!(n >= 5, "expected ≥5, got {n}");
    }

    #[test]
    fn visual_lines_empty_text_is_one() {
        let n = count_visual_lines_via_measure("", 100.0, 12.0, false, None, &MonoMeasure);
        assert_eq!(n, 1);
    }

    fn trunc(text: &str, w: f32, n: usize) -> std::borrow::Cow<'_, str> {
        let tm: &dyn TextMeasure = &MonoMeasure;
        truncate_to_lines(text, w, n, 12.0, false, None, Some(tm))
    }

    #[test]
    fn truncate_under_limit_returns_borrowed() {
        let out = trunc("abc", 100.0, 3);
        assert!(matches!(out, std::borrow::Cow::Borrowed(_)));
        assert_eq!(out.as_ref(), "abc");
    }

    #[test]
    fn truncate_exact_limit_returns_borrowed() {
        let out = trunc("aaa\nbbb\nccc", 100.0, 3);
        assert!(matches!(out, std::borrow::Cow::Borrowed(_)));
        assert_eq!(out.as_ref(), "aaa\nbbb\nccc");
    }

    /// Текст ровно в доступную ширину не обрезается: место под многоточие
    /// резервируется, только когда текст всё равно не влезает.
    #[test]
    fn truncate_exact_width_single_line_returns_borrowed() {
        let out = trunc("Synthos v0", 100.0, 1);
        assert!(matches!(out, std::borrow::Cow::Borrowed(_)), "{out:?}");
        let out = trunc("aaaa bbbb cccc", 140.0, 2);
        assert_eq!(out.as_ref(), "aaaa bbbb cccc");
        let out = trunc("Synthos v0", 95.0, 1);
        assert!(out.ends_with('\u{2026}'), "{out:?}");
    }

    #[test]
    fn truncate_above_limit_appends_ellipsis() {
        let out = trunc("aaa\nbbb\nccc\nddd", 30.0, 2);
        assert!(out.ends_with('\u{2026}'));
        assert!(out.starts_with("aaa"));
    }

    #[test]
    fn truncate_long_unbreakable_word_clamped_with_ellipsis() {
        let s = "a".repeat(20);
        let out = trunc(&s, 30.0, 1);
        assert!(out.ends_with('\u{2026}'));
        let body = out.trim_end_matches('\u{2026}');
        assert!(body.chars().count() <= 3, "{body:?}");
    }

    #[test]
    fn truncate_explicit_newlines_respect_max_lines() {
        let out = truncate_to_lines("a\nb\nc\nd\ne", 100.0, 3, 12.0, false, None, None);
        assert_eq!(out.as_ref(), "a\nb\nc");
    }

    /// Абзац переносится на все строки, кроме последней, а последней
    /// оказывается пустая строка между абзацами — показанный текст остаётся
    /// (раньше от него оставалось одно «…»: блок размышлений ИИ в чате).
    #[test]
    fn truncate_keeps_lines_before_paragraph_break_on_last_line() {
        let out = trunc("aaaa bbbb\n\ncccc dddd", 50.0, 3);
        assert!(out.starts_with("aaaa"), "{out:?}");
        assert!(out.contains("bbbb"), "{out:?}");
        assert!(out.ends_with('\u{2026}'), "{out:?}");
        // перенос слова на последнюю строку — предыдущие строки тоже целы
        let out = trunc("aaaa bbbb cccc dddd eeee", 50.0, 2);
        assert!(out.starts_with("aaaa"), "{out:?}");
        assert!(out.ends_with('\u{2026}'), "{out:?}");
    }

    #[test]
    fn truncate_empty_text_is_borrowed() {
        let out = trunc("", 100.0, 3);
        assert!(matches!(out, std::borrow::Cow::Borrowed(_)));
        assert_eq!(out.as_ref(), "");
    }

    #[test]
    fn truncate_max_zero_normalized_to_one() {
        let out = trunc("abcdefghij", 30.0, 0);
        assert!(out.ends_with('\u{2026}'));
    }

    #[test]
    fn truncate_narrower_than_ellipsis_returns_just_ellipsis() {
        let out = trunc("hello world", 5.0, 2);
        assert_eq!(out.as_ref(), "\u{2026}");
    }

    #[test]
    fn text_max_lines_normalizes_zero_to_one() {
        let t = Text::new("hi").max_lines(0);
        assert_eq!(t.max_lines, Some(1));
    }

    #[test]
    fn text_max_lines_stores_value() {
        let t = Text::new("hi").max_lines(3);
        assert_eq!(t.max_lines, Some(3));
    }

    #[test]
    fn visual_lines_cjk_without_spaces_wraps() {
        let line = "日本語のテキストは空白なしで折り返されます";
        let n = count_visual_lines_via_measure(line, 100.0, 12.0, false, None, &MonoMeasure);
        assert_eq!(n, 3, "22 ideographs at 10 per line, got {n}");
    }

    #[test]
    fn visual_lines_hangul_without_spaces_wraps() {
        let n = count_visual_lines_via_measure(
            "한국어텍스트는띄어쓰기없이",
            50.0,
            12.0,
            false,
            None,
            &MonoMeasure,
        );
        assert_eq!(n, 3);
    }

    #[test]
    fn visual_lines_latin_word_after_cjk_stays_whole() {
        let n = count_visual_lines_via_measure(
            "日本語ですabcdefghijk",
            100.0,
            12.0,
            false,
            None,
            &MonoMeasure,
        );
        assert_eq!(n, 3, "expected 日本語です / abcdefghij / k, got {n}");
    }

    #[test]
    fn truncate_cjk_without_spaces_appends_ellipsis() {
        let out = trunc("日本語のテキストです", 40.0, 1);
        assert_eq!(out.as_ref(), "日本語\u{2026}");
    }

    #[test]
    fn truncate_cjk_two_lines_cuts_at_ideograph() {
        let out = trunc("日本語のテキストですよ", 40.0, 2);
        assert_eq!(out.as_ref(), "日本語のテキス\u{2026}");
    }

    #[test]
    fn truncate_latin_word_after_cjk_wraps_as_a_word() {
        // «Hello» переносится целиком и ровно занимает вторую строку —
        // обрезать нечего.
        let out = trunc("日本語Hello", 50.0, 2);
        assert_eq!(out.as_ref(), "日本語Hello");
        let latin = trunc("abc Hello", 50.0, 2);
        assert_eq!(latin.as_ref(), "abc Hello");
        // Не влезает — режется с многоточием на последней строке.
        let out = trunc("日本語Helloo", 50.0, 2);
        assert_eq!(out.as_ref(), "日本語Hell\u{2026}");
        let latin = trunc("abc Helloo", 50.0, 2);
        assert_eq!(latin.as_ref(), "abc Hell\u{2026}");
    }

    // --- сжатие середины (Elide::Middle) ---
    // MonoMeasure: 10px на символ, поэтому ширина = 10 * (число символов).

    fn mid(text: &str, width: f32) -> String {
        elide_middle(text, width, 12.0, false, None, &MonoMeasure).into_owned()
    }

    #[test]
    fn elide_middle_keeps_text_that_fits() {
        assert_eq!(
            mid("~/Projects/2027/synthos", 300.0),
            "~/Projects/2027/synthos"
        );
    }

    #[test]
    fn elide_middle_drops_path_segments_one_by_one() {
        let path = "~/Projects/2027/synthos";
        // 23 символа → 230px. Ужимаем шаг за шагом.
        assert_eq!(mid(path, 220.0), "~/\u{2026}/2027/synthos");
        assert_eq!(mid(path, 150.0), "~/\u{2026}/synthos");
        assert_eq!(mid(path, 100.0), "\u{2026}/synthos");
    }

    #[test]
    fn elide_middle_keeps_absolute_root_slash() {
        let path = "/home/master/Projects/2027/synthos";
        assert_eq!(mid(path, 250.0), "/home/\u{2026}/2027/synthos");
        assert_eq!(mid(path, 180.0), "/home/\u{2026}/synthos");
    }

    #[test]
    fn elide_middle_ignores_trailing_separator() {
        assert_eq!(
            mid("/home/master/2027/synthos/", 190.0),
            "/home/\u{2026}/synthos"
        );
    }

    /// Два сегмента: выкидывать из середины нечего, жертвуем головой.
    #[test]
    fn elide_middle_two_segments_drops_the_head() {
        // 14 символов не влезают в 100px, «…/Projects» — ровно 10.
        assert_eq!(mid("/home/Projects", 100.0), "\u{2026}/Projects");
    }

    #[test]
    fn elide_middle_falls_back_to_chars_for_last_segment() {
        // Один сегмент не влезает целиком — режем его посимвольно.
        let out = mid("/verylongsingledirectoryname", 100.0);
        assert!(out.contains('\u{2026}'), "{out}");
        assert!(out.chars().count() <= 10, "{out}");
    }

    #[test]
    fn elide_middle_on_plain_text_cuts_chars() {
        let out = mid("abcdefghijklmnop", 100.0);
        assert_eq!(out.chars().count(), 10);
        assert!(out.starts_with("abcd") && out.ends_with("mnop"), "{out}");
    }

    #[test]
    fn elide_middle_windows_separator() {
        assert_eq!(
            mid("C:\\Users\\master\\Projects\\synthos", 200.0),
            "C:\\\u{2026}\\synthos"
        );
    }

    #[test]
    fn elide_middle_uses_first_line_only() {
        assert_eq!(
            mid("~/Projects/2027/synthos\nвторая", 150.0),
            "~/\u{2026}/synthos"
        );
    }

    #[test]
    fn elide_middle_narrower_than_ellipsis_returns_just_ellipsis() {
        assert_eq!(mid("abcdefgh", 5.0), "\u{2026}");
    }

    // --- Center в неограниченной строке ---

    fn center_layout(max_w: f32, max_h: f32) -> Size {
        let mut el = *Box::new(CenterElement {
            id: ElementId::new(),
            bounds: Rect::zero(),
            classes: Vec::new(),
            dirty_flags: DirtyFlags::empty(),
        });
        el.layout(Constraints {
            min_width: 0.0,
            max_width: max_w,
            min_height: 0.0,
            max_height: max_h,
            containing_block: Size::new(100.0, 100.0),
        })
    }

    #[test]
    fn center_fills_finite_constraints() {
        let size = center_layout(200.0, 40.0);
        assert_eq!(size, Size::new(200.0, 40.0));
    }

    /// Row меряет не-flex детей с `max_width = INFINITY`. Вернуть оттуда
    /// бесконечность значит отправить элемент и всё его содержимое в
    /// бесконечность — так пилюли в заголовке окна получали `w = inf` и
    /// просто не рисовались. Размер в этом случае задаёт содержимое.
    #[test]
    fn center_does_not_return_infinity() {
        let size = center_layout(f32::INFINITY, f32::INFINITY);
        assert!(
            size.width.is_finite() && size.height.is_finite(),
            "{size:?}"
        );
        assert_eq!(size, Size::new(0.0, 0.0));
    }

    #[test]
    fn center_handles_one_unbounded_axis() {
        let size = center_layout(f32::INFINITY, 40.0);
        assert_eq!(size, Size::new(0.0, 40.0));
    }

    // --- выделение в многострочном тексте ---

    fn multiline_el(text: &str, width: f32) -> TextElement {
        let mut el = Text::new(text).selectable(true).element();
        el.text_measure = Some(Arc::new(MonoMeasure));
        el.font_size = 10.0; // шаг строки 13 px
        el.layout(Constraints {
            min_width: 0.0,
            max_width: width,
            min_height: 0.0,
            max_height: f32::INFINITY,
            containing_block: Size::new(width, 500.0),
        });
        el
    }

    #[test]
    fn multiline_hit_test_uses_line_by_y() {
        let el = multiline_el("abc\ndefgh\nxy", 1000.0);
        // вторая строка (y 13..26), между «d» и «e»
        assert_eq!(el.hit_test_byte(Point::new(12.0, 18.0)), 5);
        // правее конца второй строки — за «h»
        assert_eq!(el.hit_test_byte(Point::new(500.0, 18.0)), 9);
        // третья строка, начало
        assert_eq!(el.hit_test_byte(Point::new(0.0, 30.0)), 10);
        // ниже текста — конец, выше — начало
        assert_eq!(el.hit_test_byte(Point::new(0.0, 300.0)), 12);
        assert_eq!(el.hit_test_byte(Point::new(5.0, -3.0)), 0);
    }

    #[test]
    fn multiline_hit_test_follows_wrap() {
        // 60 px: «aaaa bbbb» переносится, «bbbb» — на второй строке
        let el = multiline_el("aaaa bbbb", 60.0);
        assert_eq!(el.hit_test_byte(Point::new(12.0, 18.0)), 6);
    }

    // --- ширина мерится по тому, что рисуется ---

    fn measured_width(
        text: &str,
        transform: Option<crate::mss::fields::TextTransform>,
        spacing: f32,
    ) -> f32 {
        let widget = Text::new(text);
        let mut el = widget.element();
        el.text_measure = Some(Arc::new(MonoMeasure));
        el.mss_text_transform = transform;
        el.mss_letter_spacing = spacing;
        el.font_size = 12.0;
        el.layout(Constraints {
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            max_height: f32::INFINITY,
            containing_block: Size::new(500.0, 500.0),
        })
        .width
    }

    /// `MonoMeasure` даёт 10px на символ, поэтому «beta» — 40px.
    #[test]
    fn width_without_transform_is_plain() {
        assert_eq!(measured_width("beta", None, 0.0), 40.0);
    }

    /// Разрядка добавляется после каждого глифа (`emit_glyph_spaced`), и
    /// ширина бокса обязана её учитывать — иначе надпись вылезает за край.
    #[test]
    fn width_includes_letter_spacing() {
        assert_eq!(measured_width("beta", None, 2.0), 40.0 + 8.0);
    }

    /// Ширину «beta» мерить нельзя, когда на экране «BETA»: у MonoMeasure
    /// это видно только через число символов, но в реальном шрифте
    /// заглавные шире, и текст уезжал за правый край пилюли.
    #[test]
    fn width_is_measured_after_text_transform() {
        let mut el = Text::new("beta").element();
        el.text_measure = Some(Arc::new(UppercaseAware));
        el.mss_text_transform = Some(crate::mss::fields::TextTransform::Uppercase);
        el.font_size = 12.0;
        let w = el
            .layout(Constraints {
                min_width: 0.0,
                max_width: f32::INFINITY,
                min_height: 0.0,
                max_height: f32::INFINITY,
                containing_block: Size::new(500.0, 500.0),
            })
            .width;
        assert_eq!(w, 4.0 * 15.0, "мерить надо «BETA», а не «beta»: {w}");
    }

    /// Заглавные шире строчных — как в настоящем шрифте.
    struct UppercaseAware;
    impl TextMeasure for UppercaseAware {
        fn measure_text_width(&self, text: &str, _font_size: f32, char_count: usize) -> f32 {
            text.chars()
                .take(char_count)
                .map(|c| if c.is_uppercase() { 15.0 } else { 10.0 })
                .sum()
        }
        fn hit_test_char(&self, _text: &str, _font_size: f32, x_offset: f32) -> usize {
            (x_offset / 10.0).floor().max(0.0) as usize
        }
    }
}
