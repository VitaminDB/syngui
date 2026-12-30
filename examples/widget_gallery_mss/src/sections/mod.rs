pub mod advanced;
pub mod animation;
pub mod border_test;
pub mod buttons;
pub mod canvas;
pub mod charts;
pub mod containers;
pub mod data;
pub mod dialogs;
pub mod dragdrop;
pub mod editors;
pub mod effects;
pub mod effects_showcase;
pub mod feedback;
#[cfg(feature = "ffmpeg")]
pub mod ffmpeg_video;
pub mod gradients;
pub mod input;
pub mod layout_animation;
pub mod lottie;
#[cfg(feature = "map")]
pub mod map;
pub mod markdown;
pub mod menus;
pub mod motion;
pub mod mss_properties;
pub mod navigation;
pub mod scroll;
pub mod selection;
#[cfg(feature = "terminal")]
pub mod terminal;
pub mod three_d;
pub mod visual;

use syngui::prelude::*;

/// Картинки примеров вшиты: показ не зависит от рабочего каталога, есть и в браузере.
pub(crate) mod pics {
    pub const CITY: (&str, &[u8]) = ("pic-city", include_bytes!("../../pics/city.jpg"));
    pub const NATURE: (&str, &[u8]) = ("pic-nature", include_bytes!("../../pics/nature.jpg"));
    pub const ABSTRACT: (&str, &[u8]) = ("pic-abstract", include_bytes!("../../pics/abstract.jpg"));
}

pub(crate) fn picture((key, data): (&'static str, &'static [u8])) -> syngui::widgets::Image {
    syngui::widgets::Image::from_bytes(key, data.to_vec())
}

/// Вызывать `tick` каждые `ms`, пока не вызвана возвращённая остановка: на
/// компьютере — фоновый поток, в браузере — задача цикла событий.
pub(crate) fn every(ms: u32, tick: impl Fn() + Send + 'static) -> Box<dyn Fn()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let running = std::sync::Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    let task = async move {
        loop {
            syngui::web::sleep_ms(ms).await;
            if !flag.load(Ordering::Relaxed) {
                break;
            }
            tick();
        }
    };
    #[cfg(target_arch = "wasm32")]
    syngui::web::spawn_local(task);
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(move || syngui::web::spawn_local(task));
    Box::new(move || running.store(false, Ordering::Relaxed))
}

pub(crate) fn section_card(child: impl Widget + 'static) -> impl Widget {
    DecoratedBox::new().child(child).class("section-card")
}

pub(crate) fn section_title(title: &str) -> impl Widget {
    Column::new()
        .gap(4.0)
        .child(Text::new(title).class("section-title"))
        .child(Divider::horizontal())
}

pub(crate) fn label(text: &str) -> impl Widget {
    Text::new(text).class("label")
}

/// Текст, пересобираемый при смене сигналов, прочитанных в замыкании.
pub(crate) fn rtext(
    class: &'static str,
    f: impl Fn() -> String + Send + Sync + 'static,
) -> Reactive {
    Reactive::new(move || vec![Box::new(Text::new(f()).class(class)) as Box<dyn Widget>])
}

/// Реактивный ребёнок из замыкания, возвращающего `Box<dyn Widget>`
/// (разные типы виджетов в ветках).
pub(crate) fn rx(f: impl Fn() -> Box<dyn Widget> + Send + Sync + 'static) -> Reactive {
    Reactive::new(move || vec![f()])
}
