use syngui::mgui;
use syngui::prelude::*;

use super::{every, label, section_card, section_title};

pub fn build_effects_section() -> impl Widget {
    // --- Demo 1: Auto-incrementing timer ---
    let seconds = use_signal(0u32);

    use_effect_with_cleanup(move || {
        Some(every(1000, move || {
            seconds.set(seconds.get_untracked() + 1)
        }))
    });

    // --- Demo 2: Stopwatch with start/stop ---
    let stopwatch = use_signal(0u32);
    let sw_running = use_signal(false);

    use_effect_with_cleanup(move || {
        sw_running
            .get()
            .then(|| every(100, move || stopwatch.set(stopwatch.get_untracked() + 1)))
    });

    // --- Demo 3: Derived effect (change counter) ---
    let click_count = use_signal(0u32);
    let effect_log = use_signal(String::from("No clicks yet"));

    use_effect(move || {
        let count = click_count.get();
        if count == 0 {
            effect_log.set_always("No clicks yet".to_string());
        } else {
            effect_log.set_always(format!("Effect triggered! Click count: {count}"));
        }
    });

    mgui! {
        Column::new().gap(24.0) => [
            Text::new("Effects (use_effect)").class("page-title"),
            Text::new("Reactive side effects that auto-track signal dependencies")
                .class("page-subtitle"),

            section_card(mgui! {
                Column::new().gap(12.0) => [
                    section_title("Timer (use_effect_with_cleanup)"),
                    label("A background thread ticks every second. Cleanup stops the thread."),
                    move || {
                        let s = seconds.get();
                        let mins = s / 60;
                        let secs = s % 60;
                        Text::new(&format!("{mins:02}:{secs:02}"))
                            .bold()
                            .style("font-size", 32.0_f32)
                    },
                ]
            }),

            section_card(mgui! {
                Column::new().gap(12.0) => [
                    section_title("Stopwatch (reactive effect)"),
                    label("Effect re-runs when running signal changes — starts/stops the thread."),
                    move || {
                        let ticks = stopwatch.get();
                        let secs = ticks / 10;
                        let tenths = ticks % 10;
                        Text::new(&format!("{secs}.{tenths}s"))
                            .bold()
                            .style("font-size", 32.0_f32)
                    },
                    Row::new().gap(8.0) => [
                        Button::new("Start")
                            .on_click(move || sw_running.set(true)),
                        Button::new("Stop")
                            .on_click(move || sw_running.set(false)),
                        Button::new("Reset").on_click(move || {
                            sw_running.set(false);
                            stopwatch.set(0);
                        }),
                    ],
                ]
            }),

            section_card(mgui! {
                Column::new().gap(12.0) => [
                    section_title("Derived Effect (use_effect)"),
                    label("use_effect auto-tracks signal reads and re-runs the closure."),
                    Button::new("Click me")
                        .on_click(move || {
                            let c = click_count.get_untracked();
                            click_count.set(c + 1);
                        }),
                    move || Text::new(&effect_log.get()),
                ]
            }),
        ]
    }
}
