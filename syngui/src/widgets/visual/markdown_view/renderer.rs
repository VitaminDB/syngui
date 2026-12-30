use crate::core::{Color, Point, Rect, Size};
use crate::gpu::image_store::ImageLoadState;
use crate::mss::{TextAlign, TextDecoration};
use crate::render::{Border, DisplayList, TextureId};
use crate::widget::context::TextMeasure;

use std::sync::Arc;

use super::highlight::{highlight_cached, CodeHighlighter, HighlightToken};
use super::model::*;
use super::selection_map::SelectableRun;

#[derive(Clone, Copy, Debug)]
pub struct MdImageEntry {
    pub texture_id: u32,
    pub state: ImageLoadState,
    pub natural_w: u32,
    pub natural_h: u32,
}

pub trait MdImageProbe {
    fn entry(&self, url: &str) -> Option<MdImageEntry>;
}

#[derive(Clone, Debug)]
pub struct MdStyle {
    pub heading_sizes: [f32; 6],
    pub heading_color: Color,
    pub heading_bold_factor: f32,

    pub text_size: f32,
    pub text_color: Color,
    pub line_height: f32,

    pub code_bg: Color,
    pub code_color: Color,
    pub code_font_size: f32,
    /// Шрифт блоков кода (обычно моноширинный); `None` — шрифт текста.
    pub code_font_family: Option<String>,
    pub code_padding_h: f32,
    pub code_radius: f32,
    pub code_block_bg: Color,
    pub code_block_color: Color,
    pub code_block_radius: f32,
    pub code_block_padding: f32,

    pub quote_border_color: Color,
    pub quote_border_width: f32,
    pub quote_bg: Color,
    pub quote_text_color: Color,
    pub quote_padding_left: f32,
    pub quote_padding_v: f32,
    pub quote_radius: f32,

    pub link_color: Color,

    pub list_indent: f32,
    pub bullet_radius: f32,
    pub bullet_color: Color,
    pub checkbox_size: f32,
    pub checkbox_color: Color,
    pub checkbox_check_color: Color,
    pub checkbox_radius: f32,

    pub table_border_color: Color,
    pub table_header_bg: Color,
    pub table_header_color: Color,
    pub table_stripe_bg: Color,
    pub table_cell_padding_h: f32,
    pub table_cell_padding_v: f32,

    pub hr_color: Color,
    pub hr_thickness: f32,

    pub block_spacing: f32,
    pub heading_spacing_above: f32,

    pub image_placeholder_bg: Color,
    pub image_placeholder_color: Color,
    pub image_placeholder_height: f32,

    pub strikethrough_color: Option<Color>,

    pub footnote_color: Color,
    pub footnote_divider_color: Color,
    pub footnote_ref_scale: f32,

    pub copy_btn_size: f32,
    pub copy_btn_margin: f32,
    pub copy_btn_radius: f32,
    pub copy_btn_bg: Color,
    pub copy_btn_bg_hover: Color,
    pub copy_btn_color: Color,
    pub copy_btn_flash_bg: Color,
}

impl Default for MdStyle {
    fn default() -> Self {
        Self {
            heading_sizes: [28.0, 24.0, 20.0, 18.0, 16.0, 14.0],
            heading_color: Color::from_hex("#1E293B"),
            heading_bold_factor: 1.1,

            text_size: 14.0,
            text_color: Color::from_hex("#374151"),
            line_height: 1.5,

            code_bg: Color::from_hex("#F1F5F9"),
            code_color: Color::from_hex("#E11D48"),
            code_font_size: 13.0,
            code_font_family: Some("monospace".into()),
            code_padding_h: 5.0,
            code_radius: 4.0,
            code_block_bg: Color::from_hex("#1E293B"),
            code_block_color: Color::from_hex("#E2E8F0"),
            code_block_radius: 8.0,
            code_block_padding: 16.0,

            quote_border_color: Color::from_hex("#3B82F6"),
            quote_border_width: 3.0,
            quote_bg: Color::from_hex("#F8FAFC"),
            quote_text_color: Color::from_hex("#64748B"),
            quote_padding_left: 16.0,
            quote_padding_v: 12.0,
            quote_radius: 4.0,

            link_color: Color::from_hex("#3B82F6"),

            list_indent: 24.0,
            bullet_radius: 3.0,
            bullet_color: Color::from_hex("#6B7280"),
            checkbox_size: 16.0,
            checkbox_color: Color::from_hex("#3B82F6"),
            checkbox_check_color: Color::WHITE,
            checkbox_radius: 3.0,

            table_border_color: Color::from_hex("#E5E7EB"),
            table_header_bg: Color::from_hex("#F8FAFC"),
            table_header_color: Color::from_hex("#1E293B"),
            table_stripe_bg: Color::from_hex("#FAFAFA"),
            table_cell_padding_h: 12.0,
            table_cell_padding_v: 8.0,

            hr_color: Color::from_hex("#E5E7EB"),
            hr_thickness: 1.0,

            block_spacing: 12.0,
            heading_spacing_above: 8.0,

            image_placeholder_bg: Color::from_hex("#F3F4F6"),
            image_placeholder_color: Color::from_hex("#9CA3AF"),
            image_placeholder_height: 120.0,

            strikethrough_color: None,

            footnote_color: Color::from_hex("#3B82F6"),
            footnote_divider_color: Color::from_hex("#E5E7EB"),
            footnote_ref_scale: 0.72,

            copy_btn_size: 28.0,
            copy_btn_margin: 8.0,
            copy_btn_radius: 6.0,
            copy_btn_bg: Color::from_srgb(255, 255, 255, 0.06),
            copy_btn_bg_hover: Color::from_srgb(255, 255, 255, 0.18),
            copy_btn_color: Color::from_hex("#E2E8F0"),
            copy_btn_flash_bg: Color::from_srgb(34, 197, 94, 0.85),
        }
    }
}

const CHAR_W: f32 = 0.6;
const BOLD_CHAR_W: f32 = 0.66;

fn text_width(text: &str, font_size: f32) -> f32 {
    text.chars().count() as f32 * font_size * CHAR_W
}

fn bold_text_width(text: &str, font_size: f32) -> f32 {
    text.chars().count() as f32 * font_size * BOLD_CHAR_W
}

#[derive(Clone)]
struct InlineStyle {
    color: Color,
    font_size: f32,
    bold: bool,
    italic: bool,
    strikethrough: bool,
    link: bool,
    link_url: Option<String>,
}

struct FlatSpan {
    text: String,
    color: Color,
    font_size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    is_code: bool,
    code_bg: Option<Color>,
    link: Option<String>,
}

pub struct MdRenderer<'a> {
    list: &'a mut DisplayList,
    style: &'a MdStyle,
    origin_x: f32,
    max_width: f32,
    y: f32,
    text_measure: Option<Arc<dyn TextMeasure>>,
    images: Option<&'a dyn MdImageProbe>,
    highlighter: Option<Arc<dyn CodeHighlighter>>,
    copy_hotspots: Option<&'a mut Vec<(Rect, String)>>,
    selection_sink: Option<&'a mut Vec<SelectableRun>>,
    current_block_id: u32,
    current_line_id: u32,
    footnotes: Vec<FootnoteCollected>,
    /// Видимая область и высоты верхнеуровневых блоков из раскладки:
    /// блоки за её пределами не рисуются.
    cull: Option<(Rect, Vec<f32>)>,
}

struct FootnoteCollected {
    #[allow(dead_code)]
    label: String,
    blocks: Vec<MdBlock>,
}

impl<'a> MdRenderer<'a> {
    pub fn new(
        list: &'a mut DisplayList,
        style: &'a MdStyle,
        origin: Point,
        max_width: f32,
    ) -> Self {
        Self {
            list,
            style,
            origin_x: origin.x,
            max_width,
            y: origin.y,
            text_measure: None,
            images: None,
            highlighter: None,
            copy_hotspots: None,
            selection_sink: None,
            current_block_id: 0,
            current_line_id: 0,
            footnotes: Vec::new(),
            cull: None,
        }
    }

    pub fn with_text_measure(mut self, tm: Option<Arc<dyn TextMeasure>>) -> Self {
        self.text_measure = tm;
        self
    }

    pub fn with_images(mut self, images: Option<&'a dyn MdImageProbe>) -> Self {
        self.images = images;
        self
    }

    pub fn with_highlighter(mut self, h: Option<Arc<dyn CodeHighlighter>>) -> Self {
        self.highlighter = h;
        self
    }

    pub fn with_copy_hotspots(mut self, sink: &'a mut Vec<(Rect, String)>) -> Self {
        sink.clear();
        self.copy_hotspots = Some(sink);
        self
    }

    pub fn with_selection_sink(mut self, sink: &'a mut Vec<SelectableRun>) -> Self {
        sink.clear();
        self.selection_sink = Some(sink);
        self
    }

    fn bump_line(&mut self) {
        self.current_line_id = self.current_line_id.wrapping_add(1);
    }

    fn bump_block(&mut self) {
        self.current_block_id = self.current_block_id.wrapping_add(1);
        self.current_line_id = self.current_line_id.wrapping_add(1);
    }

    fn emit_selectable(
        &mut self,
        rect: Rect,
        text: &str,
        font_size: f32,
        font_family: Option<String>,
        bold: bool,
        link: Option<String>,
    ) {
        if text.is_empty() {
            return;
        }
        let block_id = self.current_block_id;
        let line_id = self.current_line_id;
        if let Some(sink) = self.selection_sink.as_deref_mut() {
            sink.push(SelectableRun {
                rect,
                visible_text: text.to_string(),
                font_size,
                font_family,
                bold,
                block_id,
                line_id,
                link,
            });
        }
    }

    fn text_width(&self, text: &str, font_size: f32) -> f32 {
        span_text_width(text, font_size, false, self.text_measure.as_deref())
    }

    fn bold_text_width(&self, text: &str, font_size: f32) -> f32 {
        span_text_width(text, font_size, true, self.text_measure.as_deref())
    }

    /// Не рисовать блоки за пределами `clip`: их высоты берутся из
    /// раскладки, поэтому пропуск стоит сложение, а не измерение. Пустые
    /// `heights` (или их несовпадение с числом блоков) выключают отсечение.
    pub fn with_cull(mut self, clip: Rect, heights: Vec<f32>) -> Self {
        self.cull = Some((clip, heights));
        self
    }

    pub fn render_blocks(&mut self, blocks: &[MdBlock]) {
        let cull = match self.cull.take() {
            Some((clip, heights)) if heights.len() == blocks.len() => Some((clip, heights)),
            _ => None,
        };
        if let Some((clip, heights)) = cull {
            let mut first = true;
            for (i, block) in blocks.iter().enumerate() {
                if !first {
                    self.y += self.style.block_spacing;
                    self.bump_block();
                }
                first = false;
                let h = heights[i];
                let top = self.y;
                if top + h < clip.origin.y || top > clip.origin.y + clip.size.height {
                    // Блок целиком за экраном: сдвигаем перо и идём дальше.
                    self.y += h;
                    continue;
                }
                self.render_block(block);
            }
            return;
        }
        let mut first = true;
        for block in blocks.iter() {
            if let MdBlock::FootnoteDefinition { label, blocks } = block {
                self.footnotes.push(FootnoteCollected {
                    label: label.clone(),
                    blocks: blocks.clone(),
                });
                continue;
            }
            if !first {
                self.y += self.style.block_spacing;
                self.bump_block();
            }
            first = false;
            self.render_block(block);
        }

        if !self.footnotes.is_empty() {
            self.bump_block();
            self.render_footnotes_section();
        }
    }

    fn render_footnotes_section(&mut self) {
        self.y += self.style.block_spacing * 2.0;
        let divider_h = self.style.hr_thickness.max(1.0);
        let divider_rect = Rect::new(
            Point::new(self.origin_x, self.y),
            Size::new(self.max_width, divider_h),
        );
        self.list
            .push_rect(divider_rect, self.style.footnote_divider_color, [0.0; 4]);
        self.y += divider_h + self.style.block_spacing;

        let entries = std::mem::take(&mut self.footnotes);
        for (idx, entry) in entries.iter().enumerate() {
            let prefix = format!("{}. ", idx + 1);
            let prefix_w = self.text_width(&prefix, self.style.text_size);
            let prefix_rect = Rect::new(
                Point::new(self.origin_x, self.y),
                Size::new(prefix_w, self.style.text_size + 2.0),
            );
            self.list.push_text(
                &prefix,
                prefix_rect,
                self.style.footnote_color,
                self.style.text_size,
            );

            let saved_x = self.origin_x;
            let saved_w = self.max_width;
            self.origin_x += prefix_w;
            self.max_width -= prefix_w;
            self.render_blocks_with_color(entry.blocks.as_slice(), self.style.text_color);
            self.origin_x = saved_x;
            self.max_width = saved_w;

            self.y += self.style.block_spacing;
        }
    }

    fn render_block(&mut self, block: &MdBlock) {
        match block {
            MdBlock::Heading { level, inlines, .. } => self.render_heading(*level, inlines),
            MdBlock::Paragraph { inlines } => self.render_paragraph(inlines),
            MdBlock::CodeBlock { language, code } => {
                self.render_code_block(language.as_deref(), code)
            }
            MdBlock::BlockQuote { blocks } => self.render_blockquote(blocks),
            MdBlock::UnorderedList { items } => self.render_unordered_list(items),
            MdBlock::OrderedList { start, items } => self.render_ordered_list(*start, items),
            MdBlock::TaskList { items } => self.render_task_list(items),
            MdBlock::Table {
                headers,
                rows,
                alignments,
            } => self.render_table(headers, rows, alignments),
            MdBlock::HorizontalRule => self.render_hr(),
            MdBlock::FootnoteDefinition { .. } => {}
        }
    }

    fn render_heading(&mut self, level: u8, inlines: &[MdInline]) {
        let idx = (level as usize).saturating_sub(1).min(5);
        let font_size = self.style.heading_sizes[idx];

        self.y += self.style.heading_spacing_above;

        let is = InlineStyle {
            color: self.style.heading_color,
            font_size,
            bold: true,
            italic: false,
            strikethrough: false,
            link: false,
            link_url: None,
        };

        let flat = self.flatten_inlines(inlines, is);
        let height = self.render_flat_spans(&flat, self.origin_x, self.max_width);
        self.y += height;

        if level <= 2 {
            self.y += 4.0;
            let line_rect = Rect::new(
                Point::new(self.origin_x, self.y),
                Size::new(self.max_width, 1.0),
            );
            self.list
                .push_rect(line_rect, self.style.hr_color, [0.0; 4]);
            self.y += 1.0 + 4.0;
        }
    }

    fn render_paragraph(&mut self, inlines: &[MdInline]) {
        if self.images.is_none() {
            let is = InlineStyle {
                color: self.style.text_color,
                font_size: self.style.text_size,
                bold: false,
                italic: false,
                strikethrough: false,
                link: false,
                link_url: None,
            };
            let flat = self.flatten_inlines(inlines, is);
            let height = self.render_flat_spans(&flat, self.origin_x, self.max_width);
            self.y += height;
            return;
        }

        for part in split_para_parts(inlines) {
            match part {
                ParaPart::Inlines(items) => {
                    let is = InlineStyle {
                        color: self.style.text_color,
                        font_size: self.style.text_size,
                        bold: false,
                        italic: false,
                        strikethrough: false,
                        link: false,
                        link_url: None,
                    };
                    let flat = self.flatten_inlines(&items, is);
                    let height = self.render_flat_spans(&flat, self.origin_x, self.max_width);
                    self.y += height;
                }
                ParaPart::Image { alt, url } => {
                    self.render_image_part(&alt, &url, self.max_width);
                }
            }
        }
    }

    fn render_image_part(&mut self, alt: &str, url: &str, max_w: f32) {
        let entry = self.images.and_then(|p| p.entry(url));
        match entry {
            Some(MdImageEntry {
                state: ImageLoadState::Ready,
                texture_id,
                natural_w,
                natural_h,
            }) if natural_w > 0 && natural_h > 0 => {
                let nw = natural_w as f32;
                let nh = natural_h as f32;
                let aspect = nh / nw;
                let w = nw.min(max_w);
                let h = w * aspect;
                let rect = Rect::new(Point::new(self.origin_x, self.y), Size::new(w, h));
                let uv = Rect::new(Point::new(0.0, 0.0), Size::new(1.0, 1.0));
                self.list
                    .push_image(rect, TextureId(texture_id), uv, Color::WHITE);
                self.y += h;
            }
            Some(MdImageEntry {
                state: ImageLoadState::Failed,
                ..
            }) => {
                self.draw_image_placeholder(alt, max_w, true);
            }
            _ => {
                self.draw_image_placeholder(alt, max_w, false);
            }
        }
    }

    fn draw_image_placeholder(&mut self, alt: &str, max_w: f32, error: bool) {
        let h = self.style.image_placeholder_height.max(48.0);
        let bg = if error {
            Color::from_hex("#FEE2E2")
        } else {
            self.style.image_placeholder_bg
        };
        let rect = Rect::new(Point::new(self.origin_x, self.y), Size::new(max_w, h));
        self.list.push_rect(rect, bg, [8.0; 4]);
        let label = if error {
            format!(
                "[Не загружено: {}]",
                if alt.is_empty() { "image" } else { alt }
            )
        } else {
            format!("[{}]", if alt.is_empty() { "image" } else { alt })
        };
        let text_rect = Rect::new(
            Point::new(self.origin_x, self.y + h * 0.5 - self.style.text_size * 0.5),
            Size::new(max_w, self.style.text_size + 4.0),
        );
        let color = if error {
            Color::from_hex("#B91C1C")
        } else {
            self.style.image_placeholder_color
        };
        self.list
            .push_text_centered(&label, text_rect, color, self.style.text_size);
        self.y += h;
    }

    fn render_code_block(&mut self, language: Option<&str>, code: &str) {
        let padding = self.style.code_block_padding;
        let font_size = self.style.code_font_size;
        let line_h = font_size * self.style.line_height;

        let lines: Vec<&str> = code.lines().collect();
        let lines = if lines.last().map_or(false, |l| l.is_empty()) {
            &lines[..lines.len() - 1]
        } else {
            &lines[..]
        };

        // Мягкий перенос: строка длиннее блока режется на подстроки по
        // ширине (жёстко, посимвольно — как в терминале). Без него длинный
        // вывод инструмента/код просто клипается правым краем.
        let avail_w = (self.max_width - padding * 2.0).max(1.0);
        let mut display: Vec<(usize, usize)> = Vec::new();
        {
            let mut line_byte_offset = 0usize;
            for line in lines {
                for (a, b) in wrap_code_line(line, avail_w, &mut |t| self.code_width(t)) {
                    display.push((line_byte_offset + a, line_byte_offset + b));
                }
                line_byte_offset += line.len() + 1;
            }
        }

        let content_h = display.len().max(1) as f32 * line_h;
        let total_h = content_h + padding * 2.0;

        let bg_rect = Rect::new(
            Point::new(self.origin_x, self.y),
            Size::new(self.max_width, total_h),
        );
        let r = self.style.code_block_radius;
        self.list
            .push_rect(bg_rect, self.style.code_block_bg, [r, r, r, r]);

        // Через кэш: без него syntect гонялся по каждому видимому блоку
        // в каждом кадре.
        let cached = self
            .highlighter
            .as_deref()
            .map(|h| highlight_cached(h, code, language));
        let tokens: &[HighlightToken] = cached.as_deref().unwrap_or(&[]);

        let default_color = self.style.code_block_color;
        // Куски строки (токены подсветки) — на общей базовой линии: одиночная
        // «,» или «.» иначе центрировалась по своему контуру и подпрыгивала.
        let prev_bbox = self
            .list
            .set_text_bbox_sample(Some(compact_str::CompactString::const_new("Hg")));
        let mut line_y = self.y + padding;
        let mut tok_idx: usize = 0;

        for (line_idx, &(line_start, line_end)) in display.iter().enumerate() {
            let line = &code[line_start..line_end];

            if line_idx > 0 {
                self.bump_line();
            }

            if tokens.is_empty() {
                let text_rect = Rect::new(
                    Point::new(self.origin_x + padding, line_y),
                    Size::new(self.max_width - padding * 2.0, font_size + 2.0),
                );
                self.push_code(line, text_rect, default_color);
            } else {
                let mut x = self.origin_x + padding;
                let mut cursor = line_start;
                while cursor < line_end {
                    while tok_idx < tokens.len() && tokens[tok_idx].range.end <= cursor {
                        tok_idx += 1;
                    }
                    if tok_idx >= tokens.len() {
                        break;
                    }
                    let tok = &tokens[tok_idx];
                    let span_start = tok.range.start.max(cursor);
                    let span_end = tok.range.end.min(line_end);
                    if span_start > cursor {
                        let frag = &code[cursor..span_start];
                        let w = self.code_width(frag);
                        let rect = Rect::new(
                            Point::new(x, line_y),
                            Size::new(w.max(1.0), font_size + 2.0),
                        );
                        self.push_code(frag, rect, default_color);
                        x += w;
                        cursor = span_start;
                    }
                    if span_end > span_start {
                        let frag = &code[span_start..span_end];
                        let w = self.code_width(frag);
                        let rect = Rect::new(
                            Point::new(x, line_y),
                            Size::new(w.max(1.0), font_size + 2.0),
                        );
                        self.push_code(frag, rect, tok.color);
                        x += w;
                        cursor = span_end;
                    } else {
                        tok_idx += 1;
                    }
                }
                if cursor < line_end {
                    let frag = &code[cursor..line_end];
                    let w = self.code_width(frag);
                    let rect = Rect::new(
                        Point::new(x, line_y),
                        Size::new(w.max(1.0), font_size + 2.0),
                    );
                    self.push_code(frag, rect, default_color);
                }
            }

            let line_w = self.code_width(line);
            let sel_rect = Rect::new(
                Point::new(self.origin_x + padding, line_y),
                Size::new(line_w, line_h),
            );
            let family = self.style.code_font_family.clone();
            self.emit_selectable(sel_rect, line, font_size, family, false, None);

            line_y += line_h;
        }

        self.list.set_text_bbox_sample(prev_bbox);

        if let Some(hotspots) = self.copy_hotspots.as_deref_mut() {
            hotspots.push((bg_rect, code.to_string()));
        }

        self.y += total_h;
    }

    fn code_width(&self, text: &str) -> f32 {
        code_text_width(text, &self.style, self.text_measure.as_deref())
    }

    /// Кусок строки кода — шрифтом блока кода.
    fn push_code(&mut self, text: &str, rect: Rect, color: Color) {
        let size = self.style.code_font_size;
        match self.style.code_font_family.clone() {
            Some(f) => self.list.push_text_styled(
                text,
                rect,
                color,
                size,
                TextAlign::DEFAULT,
                TextDecoration::None,
                400,
                Some(f),
            ),
            None => self.list.push_text(text, rect, color, size),
        }
    }

    fn render_blockquote(&mut self, blocks: &[MdBlock]) {
        let pad_left = self.style.quote_padding_left;
        let border_w = self.style.quote_border_width;
        let pad_v = self.style.quote_padding_v;

        let content_h = measure_blocks(
            blocks,
            self.style,
            self.max_width - pad_left - border_w - 8.0,
            self.text_measure.as_deref(),
            self.images,
        );
        let total_h = content_h + pad_v * 2.0;

        let r = self.style.quote_radius;
        let bg_rect = Rect::new(
            Point::new(self.origin_x, self.y),
            Size::new(self.max_width, total_h),
        );
        self.list
            .push_rect(bg_rect, self.style.quote_bg, [r, r, r, r]);

        let border_rect = Rect::new(
            Point::new(self.origin_x, self.y),
            Size::new(border_w, total_h),
        );
        self.list
            .push_rect(border_rect, self.style.quote_border_color, [r, 0.0, 0.0, r]);

        let saved_x = self.origin_x;
        let saved_w = self.max_width;
        let saved_y = self.y;

        self.origin_x += border_w + pad_left;
        self.max_width -= border_w + pad_left + 8.0;
        self.y += pad_v;

        self.render_blocks_with_color(blocks, self.style.quote_text_color);

        self.origin_x = saved_x;
        self.max_width = saved_w;
        self.y = saved_y + total_h;
    }

    fn render_blocks_with_color(&mut self, blocks: &[MdBlock], color: Color) {
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                self.y += self.style.block_spacing;
            }
            match block {
                MdBlock::Paragraph { inlines } => {
                    let is = InlineStyle {
                        color,
                        font_size: self.style.text_size,
                        bold: false,
                        italic: false,
                        strikethrough: false,
                        link: false,
                        link_url: None,
                    };
                    let flat = self.flatten_inlines(inlines, is);
                    let height = self.render_flat_spans(&flat, self.origin_x, self.max_width);
                    self.y += height;
                }
                other => self.render_block(other),
            }
        }
    }

    fn render_unordered_list(&mut self, items: &[MdListItem]) {
        let indent = self.style.list_indent;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.y += 4.0;
                self.bump_line();
            }
            let bullet_y = self.y + self.style.text_size * self.style.line_height / 2.0
                - self.style.bullet_radius;
            let bullet_x = self.origin_x + indent / 2.0 - self.style.bullet_radius;
            let br = self.style.bullet_radius;
            let bullet_rect = Rect::new(
                Point::new(bullet_x, bullet_y),
                Size::new(br * 2.0, br * 2.0),
            );
            self.list
                .push_rect(bullet_rect, self.style.bullet_color, [br, br, br, br]);

            let saved_x = self.origin_x;
            let saved_w = self.max_width;
            self.origin_x += indent;
            self.max_width -= indent;
            self.render_list_item_blocks(&item.blocks);
            self.origin_x = saved_x;
            self.max_width = saved_w;
        }
    }

    fn render_ordered_list(&mut self, start: u64, items: &[MdListItem]) {
        let indent = self.style.list_indent;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.y += 4.0;
                self.bump_line();
            }
            let num = format!("{}.", start + i as u64);
            let num_w = self.text_width(&num, self.style.text_size);
            let num_x = self.origin_x + indent - num_w - 4.0;
            let num_rect = Rect::new(
                Point::new(num_x, self.y),
                Size::new(num_w, self.style.text_size + 2.0),
            );
            self.list.push_text(
                &num,
                num_rect,
                self.style.bullet_color,
                self.style.text_size,
            );

            let saved_x = self.origin_x;
            let saved_w = self.max_width;
            self.origin_x += indent;
            self.max_width -= indent;
            self.render_list_item_blocks(&item.blocks);
            self.origin_x = saved_x;
            self.max_width = saved_w;
        }
    }

    fn render_list_item_blocks(&mut self, blocks: &[MdBlock]) {
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                self.y += self.style.block_spacing * 0.5;
            }
            self.render_block(block);
        }
    }

    fn render_task_list(&mut self, items: &[MdTaskItem]) {
        let cb_size = self.style.checkbox_size;
        let indent = cb_size + 8.0;

        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.y += 6.0;
            }

            let cb_y = self.y + (self.style.text_size * self.style.line_height - cb_size) / 2.0;
            let cb_rect = Rect::new(Point::new(self.origin_x, cb_y), Size::new(cb_size, cb_size));
            let r = self.style.checkbox_radius;

            if item.checked {
                self.list
                    .push_rect(cb_rect, self.style.checkbox_color, [r, r, r, r]);
                let check_rect = Rect::new(
                    Point::new(self.origin_x + 1.0, cb_y - 1.0),
                    Size::new(cb_size, cb_size + 2.0),
                );
                self.list.push_text_centered(
                    "\u{2713}",
                    check_rect,
                    self.style.checkbox_check_color,
                    cb_size * 0.75,
                );
            } else {
                self.list.push_rect_bordered(
                    cb_rect,
                    Color::TRANSPARENT,
                    [r, r, r, r],
                    Border::new(1.5, self.style.table_border_color),
                );
            }

            let is = InlineStyle {
                color: if item.checked {
                    Color::from_hex("#9CA3AF")
                } else {
                    self.style.text_color
                },
                font_size: self.style.text_size,
                bold: false,
                italic: false,
                strikethrough: item.checked,
                link: false,
                link_url: None,
            };
            let flat = self.flatten_inlines(&item.inlines, is);
            let saved_x = self.origin_x;
            let saved_w = self.max_width;
            self.origin_x += indent;
            self.max_width -= indent;
            let height = self.render_flat_spans(&flat, self.origin_x, self.max_width);
            self.y += height;
            self.origin_x = saved_x;
            self.max_width = saved_w;
        }
    }

    /// Таблица с переносом текста в ячейках. Раскладка двухпроходная:
    /// сперва по flat-спанам меряется высота каждой строки при уже
    /// известных ширинах колонок ([`Self::measure_flat_spans_height`]),
    /// затем рисуются подложки и содержимое. Без переноса узкие колонки
    /// (широкая таблица, ужатая в пузырёк) рисовали текст поверх соседей.
    fn render_table(
        &mut self,
        headers: &[MdTableCell],
        rows: &[Vec<MdTableCell>],
        alignments: &[MdAlign],
    ) {
        let num_cols = headers.len().max(1);
        let pad_h = self.style.table_cell_padding_h;
        let pad_v = self.style.table_cell_padding_v;
        let font_size = self.style.text_size;
        let min_row_h = font_size * self.style.line_height + pad_v * 2.0;
        let border_color = self.style.table_border_color;

        let col_widths = table_col_widths(headers, rows, &self.style, self.max_width, self.text_measure.as_deref());

        let table_w: f32 = col_widths.iter().sum();

        let header_style = InlineStyle {
            color: self.style.table_header_color,
            font_size,
            bold: true,
            italic: false,
            strikethrough: false,
            link: false,
            link_url: None,
        };
        let cell_style = InlineStyle {
            color: self.style.text_color,
            font_size,
            bold: false,
            italic: false,
            strikethrough: false,
            link: false,
            link_url: None,
        };

        {
            let header_flat: Vec<Vec<FlatSpan>> = headers
                .iter()
                .map(|h| self.flatten_inlines(&h.inlines, header_style.clone()))
                .collect();
            let mut header_h = min_row_h;
            for (j, flat) in header_flat.iter().enumerate() {
                let cw = col_widths.get(j).copied().unwrap_or(60.0);
                let avail = (cw - pad_h * 2.0).max(1.0);
                header_h = header_h.max(self.measure_flat_spans_height(flat, avail) + pad_v * 2.0);
            }

            let header_rect = Rect::new(
                Point::new(self.origin_x, self.y),
                Size::new(table_w, header_h),
            );
            self.list.push_rect(
                header_rect,
                self.style.table_header_bg,
                [4.0, 4.0, 0.0, 0.0],
            );

            // строка таблицы — своя линия выделения (иначе все ячейки на одной «линии» первой
            // строки: двойной щелчок по ячейке ниже выделял заголовок)
            self.bump_line();
            let mut cx = self.origin_x;
            for (j, flat) in header_flat.iter().enumerate() {
                let cw = col_widths.get(j).copied().unwrap_or(60.0);
                let align = alignments.get(j).copied().unwrap_or_default();
                self.render_table_cell_flat(flat, cx, self.y, cw, pad_h, pad_v, align);
                cx += cw;
            }

            let border_rect = Rect::new(
                Point::new(self.origin_x, self.y + header_h - 1.0),
                Size::new(table_w, 1.0),
            );
            self.list.push_rect(border_rect, border_color, [0.0; 4]);

            self.y += header_h;
        }

        for (ri, row) in rows.iter().enumerate() {
            let row_flat: Vec<Vec<FlatSpan>> = row
                .iter()
                .map(|c| self.flatten_inlines(&c.inlines, cell_style.clone()))
                .collect();
            let mut row_h = min_row_h;
            for (j, flat) in row_flat.iter().enumerate() {
                let cw = col_widths.get(j).copied().unwrap_or(60.0);
                let avail = (cw - pad_h * 2.0).max(1.0);
                row_h = row_h.max(self.measure_flat_spans_height(flat, avail) + pad_v * 2.0);
            }

            if ri % 2 == 1 {
                let stripe_rect =
                    Rect::new(Point::new(self.origin_x, self.y), Size::new(table_w, row_h));
                let radius = if ri == rows.len() - 1 {
                    [0.0, 0.0, 4.0, 4.0]
                } else {
                    [0.0; 4]
                };
                self.list
                    .push_rect(stripe_rect, self.style.table_stripe_bg, radius);
            }

            self.bump_line();
            let mut cx = self.origin_x;
            for (j, flat) in row_flat.iter().enumerate() {
                let cw = col_widths.get(j).copied().unwrap_or(60.0);
                let align = alignments.get(j).copied().unwrap_or_default();
                self.render_table_cell_flat(flat, cx, self.y, cw, pad_h, pad_v, align);
                cx += cw;
            }

            let border_rect = Rect::new(
                Point::new(self.origin_x, self.y + row_h - 0.5),
                Size::new(table_w, 0.5),
            );
            self.list.push_rect(border_rect, border_color, [0.0; 4]);

            self.y += row_h;
        }
    }

    /// Одна ячейка таблицы. Помещается в строку — рисуется одной строкой с
    /// выравниванием (стартовая точка прижимается к `x + pad_h`, чтобы
    /// center/right при округлениях не выезжали из ячейки влево); не
    /// помещается — переносится [`Self::render_flat_spans`] по ширине
    /// колонки, выравнивание при переносе всегда левое.
    fn render_table_cell_flat(
        &mut self,
        flat: &[FlatSpan],
        x: f32,
        y: f32,
        width: f32,
        pad_h: f32,
        pad_v: f32,
        align: MdAlign,
    ) {
        let avail = (width - pad_h * 2.0).max(1.0);
        let mut content_w = 0.0f32;
        for span in flat {
            content_w += if span.bold {
                self.bold_text_width(&span.text, span.font_size)
            } else {
                self.text_width(&span.text, span.font_size)
            };
        }

        let saved_y = self.y;
        self.y = y + pad_v;
        if content_w <= avail {
            let text_x = match align {
                MdAlign::Left => x + pad_h,
                MdAlign::Center => x + ((width - content_w) / 2.0).max(pad_h),
                MdAlign::Right => x + (width - pad_h - content_w).max(pad_h),
            };
            let mut cx = text_x;
            for span in flat {
                if span.text.is_empty() {
                    continue;
                }
                self.draw_flat_span_text(&span.text, span, cx);
                cx += if span.bold {
                    self.bold_text_width(&span.text, span.font_size)
                } else {
                    self.text_width(&span.text, span.font_size)
                };
            }
        } else {
            self.render_flat_spans(flat, x + pad_h, avail);
        }
        self.y = saved_y;
    }

    /// Высота, которую займут спаны при переносе в ширину `max_w`. Обязана
    /// повторять раскладку [`Self::render_flat_spans`] шаг в шаг: та рисует,
    /// эта только считает строки (первый проход layout'а таблицы).
    fn measure_flat_spans_height(&self, spans: &[FlatSpan], max_w: f32) -> f32 {
        let tm = self.text_measure.as_deref();
        measure_flat_spans_height_with(spans, self.style, max_w, &|t, fs, bold| {
            span_text_width(t, fs, bold, tm)
        })
    }

    fn render_hr(&mut self) {
        let rect = Rect::new(
            Point::new(self.origin_x, self.y),
            Size::new(self.max_width, self.style.hr_thickness),
        );
        self.list.push_rect(rect, self.style.hr_color, [0.0; 4]);
        self.y += self.style.hr_thickness;
    }

    fn flatten_inlines(&self, inlines: &[MdInline], style: InlineStyle) -> Vec<FlatSpan> {
        let mut out = Vec::new();
        flatten_recursive(inlines, &style, self.style, &mut out);
        out
    }

    fn render_flat_spans(&mut self, spans: &[FlatSpan], x_start: f32, max_w: f32) -> f32 {
        if spans.is_empty() {
            return self.style.text_size * self.style.line_height;
        }

        let line_h = spans
            .iter()
            .map(|s| s.font_size)
            .fold(self.style.text_size, f32::max)
            * self.style.line_height;
        let mut x_rel = 0.0f32;
        let mut lines_height = 0.0f32;
        let start_y = self.y;

        for span in spans {
            // жёсткий перенос (HardBreak — span "\n"): новая строка, как и в измерении
            // (`simulate_wrap_lines`); раньше рисовался на той же строке — строки склеивались, а
            // высота, посчитанная с переносами, оставляла пустоту внизу
            if span.text == "\n" {
                self.y += line_h;
                lines_height += line_h;
                x_rel = 0.0;
                self.bump_line();
                continue;
            }
            let sw = if span.bold {
                self.bold_text_width(&span.text, span.font_size)
            } else {
                self.text_width(&span.text, span.font_size)
            };

            if x_rel + sw > max_w && !span.text.is_empty() {
                let words: Vec<&str> = span.text.split_inclusive(' ').collect();
                if words.len() > 1 {
                    for word in &words {
                        let ww = if span.bold {
                            self.bold_text_width(word, span.font_size)
                        } else {
                            self.text_width(word, span.font_size)
                        };

                        if x_rel + ww > max_w && x_rel > 0.0 {
                            self.y += line_h;
                            lines_height += line_h;
                            x_rel = 0.0;
                            self.bump_line();
                        }

                        self.draw_flat_span_text(word, span, x_start + x_rel);
                        x_rel += ww;
                    }
                    continue;
                }

                if x_rel > 0.0 {
                    self.y += line_h;
                    lines_height += line_h;
                    x_rel = 0.0;
                    self.bump_line();
                }
            }

            if span.text.is_empty() {
                continue;
            }

            self.draw_flat_span_text(&span.text, span, x_start + x_rel);
            x_rel += sw;
        }

        lines_height += line_h;
        self.y = start_y;
        lines_height
    }

    fn draw_flat_span_text(&mut self, text: &str, span: &FlatSpan, x: f32) {
        let sw = if span.bold {
            self.bold_text_width(text, span.font_size)
        } else {
            self.text_width(text, span.font_size)
        };
        let text_rect = Rect::new(Point::new(x, self.y), Size::new(sw, 0.0));

        if span.is_code {
            if let Some(bg) = span.code_bg {
                let bg_rect = Rect::new(
                    Point::new(x - self.style.code_padding_h, self.y - 1.0),
                    Size::new(sw + self.style.code_padding_h * 2.0, span.font_size + 4.0),
                );
                let r = self.style.code_radius;
                self.list.push_rect(bg_rect, bg, [r, r, r, r]);
            }
        }

        let font_weight: u16 = if span.bold { 700 } else { 400 };
        let prev_italic = self.list.set_text_italic(span.italic);
        self.list.push_text_aligned(
            text,
            text_rect,
            span.color,
            span.font_size,
            TextAlign::DEFAULT,
            TextDecoration::None,
            font_weight,
        );
        self.list.set_text_italic(prev_italic);

        let row_h = span.font_size * self.style.line_height;
        let sel_rect = Rect::new(Point::new(x, self.y), Size::new(sw, row_h));
        self.emit_selectable(
            sel_rect,
            text,
            span.font_size,
            None,
            span.bold,
            span.link.clone(),
        );

        if span.underline {
            let underline_rect = Rect::new(
                Point::new(x, self.y + span.font_size + 1.0),
                Size::new(sw, 1.0),
            );
            self.list.push_rect(underline_rect, span.color, [0.0; 4]);
        }

        if span.strikethrough {
            let strike_y = self.y + span.font_size * 0.55;
            let strike_rect = Rect::new(Point::new(x, strike_y), Size::new(sw, 1.0));
            let strike_color = self.style.strikethrough_color.unwrap_or(span.color);
            self.list.push_rect(strike_rect, strike_color, [0.0; 4]);
        }
    }
}

enum ParaPart {
    Inlines(Vec<MdInline>),
    Image { alt: String, url: String },
}

fn split_para_parts(inlines: &[MdInline]) -> Vec<ParaPart> {
    let mut out: Vec<ParaPart> = Vec::new();
    let mut buf: Vec<MdInline> = Vec::new();
    for inline in inlines {
        match inline {
            MdInline::Image { alt, url } => {
                if !buf.is_empty() {
                    out.push(ParaPart::Inlines(std::mem::take(&mut buf)));
                }
                out.push(ParaPart::Image {
                    alt: alt.clone(),
                    url: url.clone(),
                });
            }
            other => buf.push(other.clone()),
        }
    }
    if !buf.is_empty() {
        out.push(ParaPart::Inlines(buf));
    }
    out
}

fn flatten_recursive(
    inlines: &[MdInline],
    style: &InlineStyle,
    md_style: &MdStyle,
    out: &mut Vec<FlatSpan>,
) {
    for inline in inlines {
        match inline {
            MdInline::Text(t) => {
                out.push(FlatSpan {
                    text: t.clone(),
                    color: style.color,
                    font_size: style.font_size,
                    bold: style.bold,
                    italic: style.italic,
                    underline: style.link,
                    strikethrough: style.strikethrough,
                    is_code: false,
                    code_bg: None,
                    link: style.link_url.clone(),
                });
            }
            MdInline::Bold(children) => {
                let is = InlineStyle {
                    bold: true,
                    ..style.clone()
                };
                flatten_recursive(children, &is, md_style, out);
            }
            MdInline::Italic(children) => {
                let is = InlineStyle {
                    italic: true,
                    ..style.clone()
                };
                flatten_recursive(children, &is, md_style, out);
            }
            MdInline::Strikethrough(children) => {
                let is = InlineStyle {
                    strikethrough: true,
                    ..style.clone()
                };
                flatten_recursive(children, &is, md_style, out);
            }
            MdInline::Code(text) => {
                out.push(FlatSpan {
                    text: text.clone(),
                    color: md_style.code_color,
                    font_size: md_style.code_font_size,
                    bold: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    is_code: true,
                    code_bg: Some(md_style.code_bg),
                    link: style.link_url.clone(),
                });
            }
            MdInline::Link { children, url } => {
                let is = InlineStyle {
                    color: md_style.link_color,
                    link: true,
                    link_url: Some(url.clone()),
                    ..style.clone()
                };
                flatten_recursive(children, &is, md_style, out);
            }
            MdInline::Image { alt, url: _ } => {
                out.push(FlatSpan {
                    text: format!("[Image: {}]", if alt.is_empty() { "image" } else { alt }),
                    color: md_style.image_placeholder_color,
                    font_size: style.font_size,
                    bold: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                    is_code: false,
                    code_bg: None,
                    link: None,
                });
            }
            MdInline::SoftBreak => {
                out.push(FlatSpan {
                    text: " ".to_string(),
                    color: style.color,
                    font_size: style.font_size,
                    bold: style.bold,
                    italic: style.italic,
                    underline: false,
                    strikethrough: false,
                    is_code: false,
                    code_bg: None,
                    link: style.link_url.clone(),
                });
            }
            MdInline::HardBreak => {
                out.push(FlatSpan {
                    text: "\n".to_string(),
                    color: style.color,
                    font_size: style.font_size,
                    bold: style.bold,
                    italic: style.italic,
                    underline: false,
                    strikethrough: false,
                    is_code: false,
                    code_bg: None,
                    link: None,
                });
            }
            MdInline::FootnoteRef(label) => {
                let small = (style.font_size * md_style.footnote_ref_scale).max(8.0);
                out.push(FlatSpan {
                    text: format!("^{label}"),
                    color: md_style.footnote_color,
                    font_size: small,
                    bold: false,
                    italic: false,
                    underline: true,
                    strikethrough: false,
                    is_code: false,
                    code_bg: None,
                    link: None,
                });
            }
        }
    }
}

/// Ширина текста тем же способом, что у отрисовки
/// ([`MdRenderer::text_width`]/[`bold_text_width`] делегируют сюда) —
/// единственная точка, которой обязан пользоваться и measure-проход:
/// разные ширины у layout'а и рендера — это наезды либо дыры в ленте.
/// Ширина строки блока кода — его шрифтом.
fn code_text_width(text: &str, style: &MdStyle, tm: Option<&dyn TextMeasure>) -> f32 {
    let n = text.chars().count();
    match (tm, style.code_font_family.as_deref()) {
        (Some(tm), Some(f)) => {
            tm.measure_text_width_styled(text, style.code_font_size, n, false, Some(f))
        }
        (Some(tm), None) => tm.measure_text_width(text, style.code_font_size, n),
        (None, _) => text_width(text, style.code_font_size),
    }
}

fn span_text_width(text: &str, font_size: f32, bold: bool, tm: Option<&dyn TextMeasure>) -> f32 {
    match tm {
        Some(tm) if bold => {
            tm.measure_text_width_styled(text, font_size, text.chars().count(), true, None)
        }
        Some(tm) => tm.measure_text_width(text, font_size, text.chars().count()),
        None if bold => text.chars().count() as f32 * font_size * BOLD_CHAR_W,
        None => text.chars().count() as f32 * font_size * CHAR_W,
    }
}

/// Сколько строк займут спаны при переносе в ширину `max_w` — общая
/// раскладка для отрисовки ([`MdRenderer::render_flat_spans`]) и
/// measure-прохода. Любое изменение логики переноса там обязано отразиться
/// здесь, иначе высота блока разойдётся с нарисованным.
fn measure_flat_spans_height_with(
    spans: &[FlatSpan],
    style: &MdStyle,
    max_w: f32,
    span_w: &dyn Fn(&str, f32, bool) -> f32,
) -> f32 {
    if spans.is_empty() {
        return style.text_size * style.line_height;
    }
    let line_h = spans
        .iter()
        .map(|s| s.font_size)
        .fold(style.text_size, f32::max)
        * style.line_height;
    let mut x_rel = 0.0f32;
    let mut lines = 1usize;
    for span in spans {
        let sw = span_w(&span.text, span.font_size, span.bold);
        if x_rel + sw > max_w && !span.text.is_empty() {
            let words: Vec<&str> = span.text.split_inclusive(' ').collect();
            if words.len() > 1 {
                for word in &words {
                    let ww = span_w(word, span.font_size, span.bold);
                    if x_rel + ww > max_w && x_rel > 0.0 {
                        lines += 1;
                        x_rel = 0.0;
                    }
                    x_rel += ww;
                }
                continue;
            }
            if x_rel > 0.0 {
                lines += 1;
                x_rel = 0.0;
            }
        }
        x_rel += sw;
    }
    lines as f32 * line_h
}

/// Высота таблицы для measure-прохода. Обязана шаг в шаг повторять
/// [`MdRenderer::render_table`]: те же ширины колонок (интринсики по
/// `measure_inlines_width` + масштаб/растяжка под `max_width`), тот же
/// перенос в ячейках. Раньше здесь стояло `row_h × (1 + rows)` — с
/// появлением переноса таблица рисовалась выше, чем мерилась, и всё, что
/// ниже неё в ленте, наезжало на соседей.
fn measure_table_height(
    headers: &[MdTableCell],
    rows: &[Vec<MdTableCell>],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
) -> f32 {
    let num_cols = headers.len().max(1);
    let pad_h = style.table_cell_padding_h;
    let pad_v = style.table_cell_padding_v;
    let font_size = style.text_size;
    let min_row_h = font_size * style.line_height + pad_v * 2.0;

    let col_widths = table_col_widths(headers, rows, style, max_width, tm);

    let span_w = |t: &str, fs: f32, bold: bool| span_text_width(t, fs, bold, tm);
    let flat_cell = |inlines: &[MdInline], bold: bool| -> Vec<FlatSpan> {
        let is = InlineStyle {
            color: style.text_color,
            font_size,
            bold,
            italic: false,
            strikethrough: false,
            link: false,
            link_url: None,
        };
        let mut out = Vec::new();
        flatten_recursive(inlines, &is, style, &mut out);
        out
    };
    let row_height = |cells: &[MdTableCell], bold: bool| -> f32 {
        let mut h = min_row_h;
        for (j, cell) in cells.iter().enumerate() {
            let cw = col_widths.get(j).copied().unwrap_or(60.0);
            let avail = (cw - pad_h * 2.0).max(1.0);
            let flat = flat_cell(&cell.inlines, bold);
            h = h.max(measure_flat_spans_height_with(&flat, style, avail, &span_w) + pad_v * 2.0);
        }
        h
    };

    let mut total = row_height(headers, true);
    for row in rows {
        total += row_height(row, false);
    }
    total
}

/// Ширины колонок таблицы — как авто-раскладка таблиц в браузере: колонке
/// гарантирована ширина самого длинного слова (короткие колонки вида «№»,
/// «~ сек» не рвутся посреди слова и не вылезают за край), а нехватку до
/// однострочной ширины несут колонки с длинным текстом — пропорционально
/// тому, сколько им не хватает. Заголовки меряются жирным, как рисуются.
fn table_col_widths(
    headers: &[MdTableCell],
    rows: &[Vec<MdTableCell>],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
) -> Vec<f32> {
    let num_cols = headers.len().max(1);
    let pad = style.table_cell_padding_h * 2.0;
    let fs = style.text_size;
    let mut natural = vec![60.0f32; num_cols];
    let mut minimal = vec![0.0f32; num_cols];
    let mut take = |j: usize, inlines: &[MdInline], bold: bool| {
        let bold_inl;
        let measured: &[MdInline] = if bold {
            bold_inl = [MdInline::Bold(inlines.to_vec())];
            &bold_inl
        } else {
            inlines
        };
        natural[j] = natural[j].max(measure_inlines_width_tm(measured, fs, tm) + pad);
        let mut text = String::new();
        collect_inline_text(inlines, &mut text);
        let word = text
            .split_whitespace()
            .map(|w| span_text_width(w, fs, bold, tm))
            .fold(0.0f32, f32::max);
        minimal[j] = minimal[j].max(word + pad);
    };
    for (j, h) in headers.iter().enumerate().take(num_cols) {
        take(j, &h.inlines, true);
    }
    for row in rows {
        for (j, c) in row.iter().enumerate().take(num_cols) {
            take(j, &c.inlines, false);
        }
    }
    for j in 0..num_cols {
        minimal[j] = minimal[j].min(natural[j]);
    }
    let total: f32 = natural.iter().sum();
    if total <= max_width {
        let extra = (max_width - total) / num_cols as f32;
        return natural.iter().map(|w| w + extra).collect();
    }
    let floor: f32 = minimal.iter().sum();
    if floor >= max_width || floor <= 0.0 {
        let scale = if floor > 0.0 { max_width / floor } else { 1.0 };
        return minimal.iter().map(|w| w * scale).collect();
    }
    let slack: Vec<f32> = natural.iter().zip(&minimal).map(|(n, m)| n - m).collect();
    let slack_sum: f32 = slack.iter().sum();
    let room = max_width - floor;
    minimal
        .iter()
        .zip(&slack)
        .map(|(m, sl)| m + if slack_sum > 0.0 { room * sl / slack_sum } else { 0.0 })
        .collect()
}

fn collect_inline_text(inlines: &[MdInline], out: &mut String) {
    for inline in inlines {
        match inline {
            MdInline::Text(t) | MdInline::Code(t) => out.push_str(t),
            MdInline::Bold(c) | MdInline::Italic(c) | MdInline::Strikethrough(c) => collect_inline_text(c, out),
            MdInline::Link { children, .. } => collect_inline_text(children, out),
            MdInline::Image { alt, .. } => out.push_str(alt),
            MdInline::SoftBreak | MdInline::HardBreak => out.push(' '),
            MdInline::FootnoteRef(label) => out.push_str(label),
        }
    }
}

fn measure_inlines_width(inlines: &[MdInline], font_size: f32) -> f32 {
    measure_inlines_width_tm(inlines, font_size, None)
}

fn measure_inlines_width_tm(
    inlines: &[MdInline],
    font_size: f32,
    tm: Option<&dyn TextMeasure>,
) -> f32 {
    let tw = |t: &str| -> f32 {
        match tm {
            Some(tm) => tm.measure_text_width(t, font_size, t.chars().count()),
            None => text_width(t, font_size),
        }
    };
    let tw_bold = |t: &str| -> f32 {
        match tm {
            Some(tm) => tm.measure_text_width_styled(t, font_size, t.chars().count(), true, None),
            None => bold_text_width(t, font_size),
        }
    };
    // с жёсткими переносами естественная ширина — самая длинная строка, а не сумма
    let mut widest = 0.0f32;
    let mut w = 0.0f32;
    for inline in inlines {
        if matches!(inline, MdInline::HardBreak) {
            widest = widest.max(w);
            w = 0.0;
            continue;
        }
        w += match inline {
            MdInline::Text(t) => tw(t),
            MdInline::Bold(c) => {
                if c.len() == 1 {
                    if let MdInline::Text(bt) = &c[0] {
                        tw_bold(bt)
                    } else {
                        measure_inlines_width_tm(c, font_size, tm) * 1.05
                    }
                } else {
                    measure_inlines_width_tm(c, font_size, tm) * 1.05
                }
            }
            MdInline::Italic(c) | MdInline::Strikethrough(c) => {
                measure_inlines_width_tm(c, font_size, tm)
            }
            MdInline::Code(t) => tw(t),
            MdInline::Link { children, .. } => measure_inlines_width_tm(children, font_size, tm),
            MdInline::Image { alt, .. } => tw(alt) + tw("[Image: ]"),
            MdInline::SoftBreak => tw(" "),
            MdInline::HardBreak => 0.0,
            MdInline::FootnoteRef(label) => {
                let small = font_size * 0.72;
                tw(&format!("^{label}")) * (small / font_size)
            }
        };
    }
    widest.max(w)
}

/// Режет строку код-блока на подстроки шириной ≤ `avail_w` (байтовые
/// диапазоны внутри `line`). Перенос жёсткий, посимвольный — как в
/// терминале: у кода и вывода инструментов «слов» в типографском смысле
/// нет, а клип строки прячет данные. Максимальный влезающий префикс ищется
/// бинарным поиском по числу символов (`measure` монотонна по префиксу).
fn wrap_code_line(
    line: &str,
    avail_w: f32,
    measure: &mut dyn FnMut(&str) -> f32,
) -> Vec<(usize, usize)> {
    if line.is_empty() || measure(line) <= avail_w {
        return vec![(0, line.len())];
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < line.len() {
        let rest = &line[start..];
        if measure(rest) <= avail_w {
            out.push((start, line.len()));
            break;
        }
        // Байтовые начала символов; idx[k] — длина префикса из k символов.
        let idx: Vec<usize> = rest.char_indices().map(|(i, _)| i).collect();
        if idx.len() <= 1 {
            // Единственный символ шире блока — рисуем как есть.
            out.push((start, line.len()));
            break;
        }
        let mut lo = 1usize;
        let mut hi = idx.len() - 1;
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            if measure(&rest[..idx[mid]]) <= avail_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let cut = idx[lo.max(1)];
        out.push((start, start + cut));
        start += cut;
    }
    if out.is_empty() {
        out.push((0, line.len()));
    }
    out
}

/// Число отображаемых строк код-блока с учётом мягкого переноса — общая
/// арифметика для measure- и render-проходов, чтобы фон блока совпадал с
/// фактически нарисованным текстом.
pub(super) fn count_code_display_lines(
    code: &str,
    avail_w: f32,
    measure: &mut dyn FnMut(&str) -> f32,
) -> usize {
    let lines: Vec<&str> = code.lines().collect();
    let lines = if lines.last().map_or(false, |l| l.is_empty()) {
        &lines[..lines.len() - 1]
    } else {
        &lines[..]
    };
    lines
        .iter()
        .map(|l| wrap_code_line(l, avail_w, measure).len())
        .sum::<usize>()
        .max(1)
}

pub fn measure_natural_width(
    blocks: &[MdBlock],
    style: &MdStyle,
    tm: Option<&dyn TextMeasure>,
) -> f32 {
    let mut w = 0.0f32;
    for block in blocks {
        w = w.max(natural_width_of_block(block, style, tm));
    }
    w
}

fn natural_width_of_block(block: &MdBlock, style: &MdStyle, tm: Option<&dyn TextMeasure>) -> f32 {
    match block {
        MdBlock::Heading { level, inlines, .. } => {
            let idx = (*level as usize).saturating_sub(1).min(5);
            measure_inlines_width_tm(inlines, style.heading_sizes[idx], tm)
        }
        MdBlock::Paragraph { inlines } => measure_inlines_width_tm(inlines, style.text_size, tm),
        MdBlock::CodeBlock { code, .. } => {
            let pad = style.code_block_padding * 2.0;
            let tw = |t: &str| -> f32 { code_text_width(t, style, tm) };
            code.lines().map(tw).fold(0.0f32, f32::max) + pad
        }
        MdBlock::BlockQuote { blocks } => {
            let extra = style.quote_border_width + style.quote_padding_left + 8.0;
            measure_natural_width(blocks, style, tm) + extra
        }
        MdBlock::UnorderedList { items } | MdBlock::OrderedList { items, .. } => {
            items
                .iter()
                .map(|it| measure_natural_width(&it.blocks, style, tm))
                .fold(0.0f32, f32::max)
                + style.list_indent
        }
        MdBlock::TaskList { items } => items
            .iter()
            .map(|it| {
                measure_inlines_width_tm(&it.inlines, style.text_size, tm) + style.list_indent
            })
            .fold(0.0f32, f32::max),
        MdBlock::Table { headers, rows, .. } => {
            let cell_pad = style.table_cell_padding_h * 2.0;
            let cols = headers
                .len()
                .max(rows.iter().map(|r| r.len()).max().unwrap_or(0));
            if cols == 0 {
                return 0.0;
            }
            let mut col_w = vec![0.0f32; cols];
            for (i, cell) in headers.iter().enumerate() {
                if i < cols {
                    col_w[i] = col_w[i].max(
                        measure_inlines_width_tm(&cell.inlines, style.text_size, tm) + cell_pad,
                    );
                }
            }
            for row in rows {
                for (i, cell) in row.iter().enumerate() {
                    if i < cols {
                        col_w[i] = col_w[i].max(
                            measure_inlines_width_tm(&cell.inlines, style.text_size, tm) + cell_pad,
                        );
                    }
                }
            }
            col_w.iter().sum::<f32>()
        }
        MdBlock::HorizontalRule => 0.0,
        MdBlock::FootnoteDefinition { blocks, .. } => measure_natural_width(blocks, style, tm),
    }
}

pub fn measure_blocks(
    blocks: &[MdBlock],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
    images: Option<&dyn MdImageProbe>,
) -> f32 {
    measure_blocks_each(blocks, style, max_width, tm, images, &mut Vec::new())
}

/// То же измерение, но с высотами верхнеуровневых блоков: по ним отрисовка
/// пропускает блоки за пределами видимой области, не меряя их заново.
/// Сноски (`FootnoteDefinition`) идут отдельным хвостом и высоты не
/// получают — при них отсечение выключается.
pub fn measure_blocks_each(
    blocks: &[MdBlock],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
    images: Option<&dyn MdImageProbe>,
    heights: &mut Vec<f32>,
) -> f32 {
    heights.clear();
    heights.reserve(blocks.len());
    let mut y = 0.0f32;
    let mut first = true;
    let mut footnote_count: usize = 0;
    let mut footnotes_h: f32 = 0.0;
    for block in blocks.iter() {
        if let MdBlock::FootnoteDefinition { blocks: fb, .. } = block {
            footnote_count += 1;
            let prefix_w = style.text_size * 0.6 * 4.0;
            let inner_w = (max_width - prefix_w).max(40.0);
            footnotes_h += measure_blocks(fb, style, inner_w, tm, images) + style.block_spacing;
            continue;
        }
        if !first {
            y += style.block_spacing;
        }
        first = false;
        let h = measure_block(block, style, max_width, tm, images);
        heights.push(h);
        y += h;
    }
    if footnote_count > 0 {
        // Со сносками высоты не совпадают с блоками — отсечение не годится.
        heights.clear();
        y += style.block_spacing * 2.0
            + style.hr_thickness.max(1.0)
            + style.block_spacing
            + footnotes_h;
    }
    y
}

fn measure_block(
    block: &MdBlock,
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
    images: Option<&dyn MdImageProbe>,
) -> f32 {
    match block {
        MdBlock::Heading { level, inlines, .. } => {
            let idx = (*level as usize).saturating_sub(1).min(5);
            let font_size = style.heading_sizes[idx];
            let content_h =
                measure_inlines_wrapped_height_bold(inlines, font_size, true, max_width, style, tm);
            let mut h = style.heading_spacing_above + content_h;
            if *level <= 2 {
                h += 4.0 + 1.0 + 4.0;
            }
            h
        }
        MdBlock::Paragraph { inlines } => {
            if images.is_some() {
                measure_paragraph_with_images(inlines, style, max_width, tm, images)
            } else {
                measure_inlines_wrapped_height(inlines, style.text_size, max_width, style, tm)
            }
        }
        MdBlock::CodeBlock { code, .. } => {
            let avail_w = (max_width - style.code_block_padding * 2.0).max(1.0);
            let mut measure = |t: &str| code_text_width(t, style, tm);
            let lines = count_code_display_lines(code, avail_w, &mut measure);
            let line_h = style.code_font_size * style.line_height;
            lines as f32 * line_h + style.code_block_padding * 2.0
        }
        MdBlock::BlockQuote { blocks } => {
            let inner_w = max_width - style.quote_border_width - style.quote_padding_left - 8.0;
            let content_h = measure_blocks(blocks, style, inner_w, tm, images);
            content_h + style.quote_padding_v * 2.0
        }
        MdBlock::UnorderedList { items } => {
            let inner_w = max_width - style.list_indent;
            let mut h = 0.0f32;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    h += 4.0;
                }
                h += measure_list_item_blocks(&item.blocks, style, inner_w, tm, images);
            }
            h
        }
        MdBlock::OrderedList { items, .. } => {
            let inner_w = max_width - style.list_indent;
            let mut h = 0.0f32;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    h += 4.0;
                }
                h += measure_list_item_blocks(&item.blocks, style, inner_w, tm, images);
            }
            h
        }
        MdBlock::TaskList { items } => {
            let inner_w = (max_width - (style.checkbox_size + 8.0)).max(1.0);
            let mut h = 0.0f32;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    h += 6.0;
                }
                h += measure_inlines_wrapped_height(
                    &item.inlines,
                    style.text_size,
                    inner_w,
                    style,
                    tm,
                );
            }
            h
        }
        MdBlock::Table { headers, rows, .. } => {
            measure_table_height(headers, rows, style, max_width, tm)
        }
        MdBlock::HorizontalRule => style.hr_thickness,
        MdBlock::FootnoteDefinition { blocks, .. } => {
            measure_blocks(blocks, style, max_width, tm, images)
                + style.text_size * style.line_height
        }
    }
}

fn measure_paragraph_with_images(
    inlines: &[MdInline],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
    images: Option<&dyn MdImageProbe>,
) -> f32 {
    let parts = split_para_parts(inlines);
    let mut h = 0.0f32;
    for part in parts {
        match part {
            ParaPart::Inlines(items) => {
                h += measure_inlines_wrapped_height(&items, style.text_size, max_width, style, tm);
            }
            ParaPart::Image { url, .. } => {
                let entry = images.and_then(|p| p.entry(&url));
                match entry {
                    Some(MdImageEntry {
                        state: ImageLoadState::Ready,
                        natural_w,
                        natural_h,
                        ..
                    }) if natural_w > 0 && natural_h > 0 => {
                        let nw = natural_w as f32;
                        let nh = natural_h as f32;
                        let w = nw.min(max_width);
                        h += w * (nh / nw);
                    }
                    _ => h += style.image_placeholder_height.max(48.0),
                }
            }
        }
    }
    h
}

fn measure_list_item_blocks(
    blocks: &[MdBlock],
    style: &MdStyle,
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
    images: Option<&dyn MdImageProbe>,
) -> f32 {
    let mut y = 0.0f32;
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            y += style.block_spacing * 0.5;
        }
        y += measure_block(block, style, max_width, tm, images);
    }
    y
}

fn measure_inlines_wrapped_height(
    inlines: &[MdInline],
    font_size: f32,
    max_width: f32,
    style: &MdStyle,
    tm: Option<&dyn TextMeasure>,
) -> f32 {
    measure_inlines_wrapped_height_bold(inlines, font_size, false, max_width, style, tm)
}

fn measure_inlines_wrapped_height_bold(
    inlines: &[MdInline],
    font_size: f32,
    bold: bool,
    max_width: f32,
    style: &MdStyle,
    tm: Option<&dyn TextMeasure>,
) -> f32 {
    let root = InlineStyle {
        color: style.text_color,
        font_size,
        bold,
        italic: false,
        strikethrough: false,
        link: false,
        link_url: None,
    };
    let mut flat: Vec<FlatSpan> = Vec::new();
    flatten_recursive(inlines, &root, style, &mut flat);
    if flat.is_empty() {
        return style.text_size * style.line_height;
    }
    let line_h = flat
        .iter()
        .map(|s| s.font_size)
        .fold(style.text_size, f32::max)
        * style.line_height;
    if max_width <= 0.0 {
        return line_h;
    }
    let num_lines = simulate_wrap_flat_lines(&flat, max_width, tm);
    (num_lines as f32) * line_h
}

fn simulate_wrap_flat_lines(
    flat: &[FlatSpan],
    max_width: f32,
    tm: Option<&dyn TextMeasure>,
) -> u32 {
    let measure_text = |text: &str, span_fs: f32, bold: bool| -> f32 {
        match tm {
            Some(tm) if bold => {
                tm.measure_text_width_styled(text, span_fs, text.chars().count(), true, None)
            }
            Some(tm) => tm.measure_text_width(text, span_fs, text.chars().count()),
            None => text.chars().count() as f32 * span_fs * if bold { BOLD_CHAR_W } else { CHAR_W },
        }
    };

    let mut x = 0.0f32;
    let mut lines = 1u32;

    for span in flat {
        if span.text == "\n" {
            lines += 1;
            x = 0.0;
            continue;
        }

        let sw = measure_text(&span.text, span.font_size, span.bold);

        if x + sw > max_width && !span.text.is_empty() {
            let words: Vec<&str> = span.text.split_inclusive(' ').collect();
            if words.len() > 1 {
                for word in &words {
                    let ww = measure_text(word, span.font_size, span.bold);
                    if x + ww > max_width && x > 0.0 {
                        lines += 1;
                        x = 0.0;
                    }
                    x += ww;
                }
                continue;
            }

            if x > 0.0 {
                lines += 1;
                x = 0.0;
            }
        }

        if span.text.is_empty() {
            continue;
        }

        x += sw;
    }

    lines
}

#[cfg(test)]
mod code_wrap_tests {
    use super::{count_code_display_lines, wrap_code_line};

    /// Моноширинная метрика: 10px на символ — арифметика прозрачна.
    fn mono(t: &str) -> f32 {
        t.chars().count() as f32 * 10.0
    }

    #[test]
    fn short_line_stays_single() {
        let mut m = mono;
        assert_eq!(wrap_code_line("hello", 100.0, &mut m), vec![(0, 5)]);
    }

    #[test]
    fn long_line_wraps_at_width() {
        let mut m = mono;
        // 25 символов при ширине 100px (10 симв.) → 10 + 10 + 5.
        let line = "abcdefghijabcdefghijabcde";
        let parts = wrap_code_line(line, 100.0, &mut m);
        assert_eq!(parts, vec![(0, 10), (10, 20), (20, 25)]);
    }

    #[test]
    fn multibyte_chars_cut_on_char_boundary() {
        let mut m = mono;
        // Кириллица по 2 байта: 6 символов при ширине 4 символа → 4 + 2.
        let line = "привет";
        let parts = wrap_code_line(line, 40.0, &mut m);
        assert_eq!(parts, vec![(0, 8), (8, 12)]);
        assert_eq!(&line[0..8], "прив");
        assert_eq!(&line[8..12], "ет");
    }

    #[test]
    fn tiny_width_still_advances() {
        let mut m = mono;
        // Ширина меньше одного символа — по символу на строку, без зацикла.
        let parts = wrap_code_line("abc", 5.0, &mut m);
        assert_eq!(parts, vec![(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn display_lines_count_sums_wraps() {
        let mut m = mono;
        // "aaaaaaaaaa\nbbb" при ширине 5 симв. → 2 + 1 = 3 строки.
        assert_eq!(count_code_display_lines("aaaaaaaaaa\nbbb", 50.0, &mut m), 3);
        // Пустой код — минимум одна строка (фон блока не нулевой).
        assert_eq!(count_code_display_lines("", 50.0, &mut m), 1);
    }
}

#[cfg(test)]
mod table_measure_tests {
    use super::super::parser::parse_markdown;
    use super::{measure_block, MdBlock, MdStyle};
    #[allow(unused_imports)]
    use super::super::model::MdTableCell;

    fn table_block() -> MdBlock {
        let md = "| Показатель | Ваш результат | Интерпретация по времени |\n\
                  |---|---|---|\n\
                  | Объём (6 мл) | Глобальная функция сохранена, токсического удара нет | норма |\n\
                  | Вязкость | повышено (повышено) | 2 см |\n";
        parse_markdown(md)
            .into_iter()
            .find(|b| matches!(b, MdBlock::Table { .. }))
            .expect("таблица распарсилась")
    }

    /// Регрессия к «таблица выглядывает из пузырька»: measure обязан расти
    /// вместе с переносом. Раньше высота была `row_h × (1 + rows)` при любой
    /// ширине — отрисовка с переносом выходила выше, чем меряный блок, и
    /// всё, что ниже по ленте, наезжало на соседей.
    #[test]
    fn squeezed_table_measures_taller_than_wide_one() {
        let style = MdStyle::default();
        let block = table_block();
        let wide = measure_block(&block, &style, 2000.0, None, None);
        let narrow = measure_block(&block, &style, 420.0, None, None);
        let single_row = style.text_size * style.line_height + style.table_cell_padding_v * 2.0;
        assert!(
            narrow > wide + single_row * 0.9,
            "узкая таблица обязана мериться выше широкой: wide={wide}, narrow={narrow}"
        );
        // Широкой таблице перенос не нужен — высота как у одной строки на ряд.
        assert!(
            (wide - single_row * 3.0).abs() < 1.0,
            "без переноса — три однострочных ряда: wide={wide}, row={single_row}"
        );
    }
    /// Узкие колонки рядом с длинной не рвутся посреди слова: длинная
    /// колонка («Событие») раньше задавала общий коэффициент сжатия, и «~ сек»
    /// ужималась уже одного слова — «~» и «10» на разных строках, заголовок
    /// за краем таблицы.
    #[test]
    fn short_columns_keep_their_longest_word() {
        let md = "| № | Место и время | Событие | ~ сек |\n|---|---|---|---|\n\
                  | 1 | Остановка, день | Роман стоит в толпе на остановке; экстремально крупные планы лиц стоящих в очереди за автобусом — анонимность в толпе, долгий план, звук улицы | ~ 10 |\n\
                  | 2 | Подъезд/двор дома, вечер (продолжение) | Прощание Романа; ФОРД и ГАЙ обсуждают Романа: 6 лет назад жена и сын погибли в аварии, он не был в машине | ~ 35 |\n";
        let MdBlock::Table { headers, rows, .. } = parse_markdown(md)
            .into_iter()
            .find(|b| matches!(b, MdBlock::Table { .. }))
            .expect("таблица")
        else {
            unreachable!()
        };
        let style = MdStyle::default();
        let pad = style.table_cell_padding_h * 2.0;
        let max = 700.0;
        let w = super::table_col_widths(&headers, &rows, &style, max, None);
        let word = |t: &str, bold: bool| super::span_text_width(t, style.text_size, bold, None) + pad;
        assert!((w.iter().sum::<f32>() - max).abs() < 0.5, "таблица во всю ширину: {w:?}");
        assert!(w[0] + 0.01 >= word("№", true), "№: {w:?}");
        assert!(w[3] + 0.01 >= word("сек", true), "заголовок «~ сек» не уже слова: {w:?}");
        assert!(w[1] + 0.01 >= word("(продолжение)", false), "«Место и время» не рвёт слова: {w:?}");
        assert!(w[2] > w[1] && w[2] > w[3], "переносы несёт длинная колонка: {w:?}");
    }
}

#[cfg(all(test, feature = "markdown-syntax"))]
mod code_highlight_cache_tests {
    use super::super::highlight::{clear_highlight_caches, SyntectHighlighter};
    use super::super::parser::parse_markdown;
    use super::{CodeHighlighter, DisplayList, MdRenderer, MdStyle, Point};
    use crate::perf::counters::snapshot;
    use std::sync::Arc;

    /// Перерисовка ленты не гоняет syntect заново: раньше подсветка
    /// считалась по каждому видимому код-блоку в каждом кадре.
    #[test]
    fn repeated_paint_highlights_once() {
        clear_highlight_caches();
        let blocks = parse_markdown("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        let style = MdStyle::default();
        let h: Arc<dyn CodeHighlighter> = Arc::new(SyntectHighlighter::new());
        let mut calls = Vec::new();
        for _ in 0..3 {
            let start = snapshot();
            let mut list = DisplayList::new();
            let mut r = MdRenderer::new(&mut list, &style, Point::new(0.0, 0.0), 400.0)
                .with_highlighter(Some(h.clone()));
            r.render_blocks(&blocks);
            calls.push(snapshot().since(&start).highlight_calls);
        }
        assert_eq!(calls, vec![1, 0, 0], "syntect гоняется один раз на блок");
    }
}

#[cfg(test)]
mod cull_tests {
    use super::super::parser::parse_markdown;
    use super::{measure_blocks_each, MdRenderer, MdStyle};
    use crate::core::{Point, Rect, Size};
    use crate::render::DisplayList;

    fn long_doc() -> String {
        (0..40)
            .map(|i| format!("## Заголовок {i}\n\nАбзац номер {i} с текстом подлиннее.\n"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Длинное сообщение рисуется только в видимой части: раньше в display
    /// list уходили все блоки, даже когда на экране был хвост.
    #[test]
    fn blocks_outside_the_clip_are_not_drawn() {
        let blocks = parse_markdown(&long_doc());
        let style = MdStyle::default();
        let mut heights = Vec::new();
        let total = measure_blocks_each(&blocks, &style, 600.0, None, None, &mut heights);
        assert_eq!(heights.len(), blocks.len());
        assert!(total > 1000.0, "документ вышел слишком коротким: {total}");

        let mut full = DisplayList::new();
        MdRenderer::new(&mut full, &style, Point::zero(), 600.0).render_blocks(&blocks);

        // Видимое окно — 200 px в середине документа.
        let clip = Rect::new(Point::new(0.0, total / 2.0), Size::new(600.0, 200.0));
        let mut culled = DisplayList::new();
        MdRenderer::new(&mut culled, &style, Point::zero(), 600.0)
            .with_cull(clip, heights.clone())
            .render_blocks(&blocks);

        assert!(
            culled.commands().len() * 4 < full.commands().len(),
            "отсечение почти ничего не сняло: {} из {}",
            culled.commands().len(),
            full.commands().len()
        );
        assert!(!culled.commands().is_empty(), "видимая часть не нарисована");
    }

    /// Высоты не совпали с блоками (например пришли сноски) — рисуем всё.
    #[test]
    fn mismatched_heights_disable_culling() {
        let blocks = parse_markdown(&long_doc());
        let style = MdStyle::default();
        let mut full = DisplayList::new();
        MdRenderer::new(&mut full, &style, Point::zero(), 600.0).render_blocks(&blocks);

        let mut same = DisplayList::new();
        MdRenderer::new(&mut same, &style, Point::zero(), 600.0)
            .with_cull(Rect::new(Point::zero(), Size::new(600.0, 10.0)), Vec::new())
            .render_blocks(&blocks);
        assert_eq!(same.commands().len(), full.commands().len());
    }
}
