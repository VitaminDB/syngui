//! Свёрнутое окно с непрерывной анимацией не должно вешать главный поток:
//! `cargo run --example minimize_probe`, свернуть, подождать, развернуть —
//! индикатор крутится, кнопка отвечает (счётчик в stdout).
use syngui::prelude::*;
use syngui::widgets::*;

fn main() {
    App::new()
        .title("minimize_probe")
        .size(360, 240)
        .run(|_| {
            let n = std::sync::atomic::AtomicU32::new(0);
            Box::new(
                Column::new()
                    .child(CircularProgress::new().indeterminate())
                    .child(Button::new("Нажать").on_click(move || {
                        let v = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                        println!("нажато {v}");
                    })),
            )
        });
}
