use crate::core::canvas::CanvasContext;
use crate::core::{Color, Point, Rect, Size};
use crate::render::DisplayList;
use crate::widget::context::TextMeasure;

use std::sync::Arc;

use crate::widgets::charts::math::LinearScale;
use crate::widgets::charts::types::{AxisConfig, ChartLayout};

use super::estimate_text_width;

pub(crate) struct AxisColors {
    pub grid_color: Color,
    pub axis_color: Color,
    pub label_color: Color,
    pub title_color: Color,
    pub axis_font_size: f32,
    pub title_font_size: f32,
}

impl Default for AxisColors {
    fn default() -> Self {
        Self {
            grid_color: Color::from_hex("#e2e8f0"),
            axis_color: Color::from_hex("#94a3b8"),
            label_color: Color::from_hex("#64748b"),
            title_color: Color::from_hex("#1e293b"),
            axis_font_size: 11.0,
            title_font_size: 14.0,
        }
    }
}

pub fn render_x_axis(
    list: &mut DisplayList,
    ctx: &mut CanvasContext,
    layout: &ChartLayout,
    config: &AxisConfig,
    scale: &LinearScale,
    colors: &AxisColors,
) {
    let ticks = config.ticks(scale.domain.0, scale.domain.1);
    let plot = &layout.plot_rect;

    if config.show_grid {
        ctx.save();
        ctx.set_color(colors.grid_color);
        ctx.set_stroke_width(1.0);
        for &(tick_val, _) in &ticks {
            let x = scale.map(tick_val);
            if x >= 0.0 && x <= plot.size.width {
                ctx.draw_line(x, 0.0, x, plot.size.height);
            }
        }
        ctx.restore();
    }

    if config.show_axis_line {
        let y = plot.origin.y + plot.size.height;
        let line_rect = Rect::new(
            Point::new(plot.origin.x, y),
            Size::new(plot.size.width, 1.0),
        );
        list.push_rect(line_rect, colors.axis_color, [0.0; 4]);
    }

    let label_y = plot.origin.y + plot.size.height + 4.0;
    for (tick_val, label) in ticks.iter().filter(|_| config.show_labels) {
        let x = scale.map(*tick_val);
        let abs_x = plot.origin.x + x;

        if x < -10.0 || x > plot.size.width + 10.0 {
            continue;
        }

        let label_rect = Rect::new(
            Point::new(abs_x - 30.0, label_y),
            Size::new(60.0, colors.axis_font_size + 4.0),
        );
        list.push_text_centered(label, label_rect, colors.label_color, colors.axis_font_size);
    }

    if let Some(ref title) = config.title {
        let title_y = label_y + colors.axis_font_size + 8.0;
        let title_rect = Rect::new(
            Point::new(plot.origin.x, title_y),
            Size::new(plot.size.width, colors.title_font_size + 4.0),
        );
        list.push_text_centered(
            title,
            title_rect,
            colors.title_color,
            colors.title_font_size,
        );
    }
}

pub fn render_y_axis(
    list: &mut DisplayList,
    ctx: &mut CanvasContext,
    layout: &ChartLayout,
    config: &AxisConfig,
    scale: &LinearScale,
    colors: &AxisColors,
) {
    let ticks = config.ticks(scale.domain.0, scale.domain.1);
    let plot = &layout.plot_rect;

    if config.show_grid {
        ctx.save();
        ctx.set_color(colors.grid_color);
        ctx.set_stroke_width(1.0);
        for &(tick_val, _) in &ticks {
            let y = scale.map(tick_val);
            if y >= 0.0 && y <= plot.size.height {
                ctx.draw_line(0.0, y, plot.size.width, y);
            }
        }
        ctx.restore();
    }

    if config.show_axis_line {
        let line_rect = Rect::new(
            Point::new(plot.origin.x - 1.0, plot.origin.y),
            Size::new(1.0, plot.size.height),
        );
        list.push_rect(
            line_rect,
            config.color.unwrap_or(colors.axis_color),
            [0.0; 4],
        );
    }

    let label_x = plot.origin.x - 4.0;
    for (tick_val, label) in ticks.iter().filter(|_| config.show_labels) {
        let y = scale.map(*tick_val);
        let abs_y = plot.origin.y + y;

        if y < -10.0 || y > plot.size.height + 10.0 {
            continue;
        }

        let label_width = 50.0;
        let label_rect = Rect::new(
            Point::new(label_x - label_width, abs_y - colors.axis_font_size * 0.5),
            Size::new(label_width, colors.axis_font_size + 2.0),
        );
        list.push_text_aligned(
            label,
            label_rect,
            config.color.unwrap_or(colors.label_color),
            colors.axis_font_size,
            crate::mss::TextAlign::RIGHT,
            crate::mss::TextDecoration::None,
            400,
        );
    }

    if let Some(ref title) = config.title {
        // Длинное название не переносится по буквам в узком поле подписей, а
        // продолжается вправо над графиком.
        let width = estimate_text_width(title, colors.title_font_size, None) * 1.2;
        let title_rect = Rect::new(
            Point::new(
                plot.origin.x - 50.0,
                plot.origin.y - colors.title_font_size - 4.0,
            ),
            Size::new(width.max(50.0), colors.title_font_size + 4.0),
        );
        if width <= 50.0 {
            list.push_text_centered(
                title,
                title_rect,
                colors.title_color,
                colors.title_font_size,
            );
        } else {
            list.push_text(
                title,
                title_rect,
                colors.title_color,
                colors.title_font_size,
            );
        }
    }
}

/// Дополнительная ось Y справа от графика; `x` — её линия на экране.
pub fn render_right_axis(
    list: &mut DisplayList,
    layout: &ChartLayout,
    config: &AxisConfig,
    scale: &LinearScale,
    colors: &AxisColors,
    x: f32,
    width: f32,
) {
    let plot = &layout.plot_rect;
    let color = config.color.unwrap_or(colors.label_color);
    if config.show_axis_line {
        let line = Rect::new(
            Point::new(x, plot.origin.y),
            Size::new(1.0, plot.size.height),
        );
        list.push_rect(line, config.color.unwrap_or(colors.axis_color), [0.0; 4]);
    }
    if !config.show_labels {
        return;
    }
    for (tick, label) in config.ticks(scale.domain.0, scale.domain.1) {
        let y = scale.map(tick);
        if y < 0.0 || y > plot.size.height {
            continue;
        }
        let rect = Rect::new(
            Point::new(x + 4.0, plot.origin.y + y - colors.axis_font_size * 0.5),
            Size::new(width - 4.0, colors.axis_font_size + 2.0),
        );
        list.push_text(&label, rect, color, colors.axis_font_size);
    }
    if let Some(title) = &config.title {
        let height = colors.title_font_size + 4.0;
        let rect = Rect::new(
            Point::new(x + 4.0, plot.origin.y - height),
            Size::new(width - 4.0, height),
        );
        let color = config.color.unwrap_or(colors.title_color);
        list.push_text(title, rect, color, colors.title_font_size);
    }
}

/// Ширина правой оси: подписи делений и название, если оно длиннее.
pub fn right_axis_width(
    config: &AxisConfig,
    domain: (f64, f64),
    font_size: f32,
    title_font_size: f32,
    text_measure: Option<&Arc<dyn TextMeasure>>,
) -> f32 {
    let labels = estimate_y_axis_width(config, domain.0, domain.1, font_size, text_measure);
    let title = config.title.as_ref().map_or(0.0, |title| {
        estimate_text_width(title, title_font_size, text_measure) + 8.0
    });
    labels.max(title)
}

pub fn estimate_y_axis_width(
    config: &AxisConfig,
    y_min: f64,
    y_max: f64,
    font_size: f32,
    text_measure: Option<&Arc<dyn TextMeasure>>,
) -> f32 {
    if !config.show_labels {
        return 0.0;
    }
    let max_w = config
        .ticks(y_min, y_max)
        .iter()
        .map(|(_, label)| estimate_text_width(label, font_size, text_measure))
        .fold(0.0, f32::max);
    (max_w + 8.0).max(30.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_not_finer_than_min_step() {
        let values = |axis: AxisConfig, max: f64| -> Vec<f64> {
            axis.ticks(0.0, max).into_iter().map(|t| t.0).collect()
        };
        assert!(values(AxisConfig::new(), 1.0).contains(&0.2));
        assert_eq!(values(AxisConfig::new().min_step(1.0), 1.0), [0.0, 1.0]);
        let wide = values(AxisConfig::new().min_step(1.0), 100.0);
        assert_eq!(wide, values(AxisConfig::new(), 100.0));
    }

    #[test]
    fn long_title_widens_the_right_axis() {
        let width = |axis: AxisConfig| right_axis_width(&axis, (0.0, 1.0), 11.0, 14.0, None);
        let plain = width(AxisConfig::new());
        assert!(width(AxisConfig::new().title("Удельный расход, м³/ч")) > plain);
        assert_eq!(width(AxisConfig::new().title("%")), plain);
    }
}
