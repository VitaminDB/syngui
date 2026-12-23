use syngui::core::Color;
use syngui::widgets::charts::{AxisConfig, DataPoint, LegendPosition, LineChart, Series};

const START: f64 = 1_766_000_000.0;

fn trend() -> LineChart {
    let blue = Color::from_hex("#3b82f6");
    let amber = Color::from_hex("#d97706");
    let temperature = (0..240).map(|n| {
        let x = START + f64::from(n) * 60.0;
        match n {
            90..=120 | 180 | 182 => DataPoint::gap(x),
            _ => DataPoint::new(x, 80.0 + 8.0 * (f64::from(n) / 25.0).sin()),
        }
    });
    let pressure = (0..120).map(|n| {
        DataPoint::new(
            START + f64::from(n) * 120.0,
            0.6 + 0.02 * (f64::from(n) / 7.0).cos(),
        )
    });
    LineChart::new()
        .width(900.0)
        .height(420.0)
        .animate(false)
        .legend(LegendPosition::Bottom)
        .x_axis(AxisConfig::new().time(5 * 3600).tick_count(9))
        .y_axis(AxisConfig::new().color(blue))
        .extra_y_axis(AxisConfig::new().color(amber).grid(false))
        .series(
            Series::new("Температура подачи, °C")
                .data(temperature)
                .color(blue)
                .show_points(false),
        )
        .series(
            Series::new("Давление, МПа")
                .axis(1)
                .data(pressure)
                .color(amber)
                .show_points(false),
        )
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "chart.png".into());
    let result = syngui::shot::render_png(
        || Box::new(trend()),
        "LineChart { background-color: #ffffff; color: #1e293b; }",
        (900, 420),
        1.0,
        &out,
    );
    println!("{out}: {result:?}");
}
