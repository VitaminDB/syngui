//! Проверка `syngui::platform::notify` без окна:
//! `cargo run --example notify_probe --features notify -- [СЕКУНД]`.
//! Два уведомления, замена первого, затем отзыв второго; щелчки — в stdout.
use std::time::{Duration, Instant};

use syngui::platform::notify::{Notice, Notifier, Urgency};

fn pump(time: Duration) {
    let until = Instant::now() + time;
    while Instant::now() < until {
        syngui::async_runtime::drain_main_thread_callbacks();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok());
    let notifier = Notifier::new("syngui notify").open_label("Открыть");
    let opened = |tag: &'static str| move || println!("щелчок: {tag}");
    let first = Notice::new("a", "Первое", "T1 < 5 & <b>текст</b>").urgency(Urgency::Critical);
    notifier.show(first.clone(), opened("a"));
    notifier.show(
        Notice::new("b", "Второе", "Будет отозвано").silent(true),
        opened("b"),
    );
    pump(Duration::from_secs(2));
    notifier.show(
        Notice {
            title: "Первое, замена".into(),
            ..first
        },
        opened("a"),
    );
    notifier.withdraw("b");
    pump(Duration::from_secs(seconds.unwrap_or(10)));
    notifier.withdraw("a");
    pump(Duration::from_millis(300));
}
