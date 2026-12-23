//! Системные уведомления: одно API на Linux, Windows и Android.
//!
//! ```ignore
//! let notifier = Notifier::new("Volna Plus").desktop_entry("volna_plus");
//! notifier.show(Notice::new("alarm-7", "Перегрев подачи", "Абая, 19").urgency(Urgency::Critical),
//!     || open_alarms());
//! notifier.withdraw("alarm-7");
//! ```
//!
//! Уведомление с той же меткой заменяет прежнее. Обработчик щелчка вызывается
//! в UI-потоке. На остальных платформах вызовы ничего не делают
//! ([`supported`] — `false`). Подробно — `docs/18-platform.md`.

use std::sync::Arc;

#[cfg(target_os = "android")]
mod android;
#[cfg(all(feature = "notify", target_os = "linux"))]
mod linux;
#[cfg(all(feature = "notify", target_os = "windows"))]
mod windows;

#[cfg(target_os = "android")]
use android as imp;
#[cfg(all(feature = "notify", target_os = "linux"))]
use linux as imp;
#[cfg(all(feature = "notify", target_os = "windows"))]
use windows as imp;

#[cfg(not(any(
    target_os = "android",
    all(feature = "notify", any(target_os = "linux", target_os = "windows"))
)))]
mod imp {
    use super::{App, Command};

    pub fn start(_: App) -> Option<std::sync::mpsc::Sender<Command>> {
        None
    }
}

/// Срочность: критическое не гаснет само, пока его не закроют (Linux), и
/// выводится со значком ошибки (Windows).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub tag: String,
    pub title: String,
    pub text: String,
    pub urgency: Urgency,
    pub silent: bool,
}

impl Notice {
    pub fn new(tag: impl Into<String>, title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            title: title.into(),
            text: text.into(),
            urgency: Urgency::default(),
            silent: false,
        }
    }

    pub fn urgency(mut self, urgency: Urgency) -> Self {
        self.urgency = urgency;
        self
    }

    /// Без системного звука — когда программа подаёт свой.
    pub fn silent(mut self, silent: bool) -> Self {
        self.silent = silent;
        self
    }
}

type OnOpen = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Default)]
#[cfg_attr(
    not(any(
        target_os = "android",
        all(feature = "notify", any(target_os = "linux", target_os = "windows"))
    )),
    allow(dead_code)
)]
struct App {
    name: String,
    desktop_entry: String,
    open_label: String,
}

#[cfg_attr(
    not(any(
        target_os = "android",
        all(feature = "notify", any(target_os = "linux", target_os = "windows"))
    )),
    allow(dead_code)
)]
enum Command {
    Show(
        Notice,
        #[cfg_attr(target_os = "android", allow(dead_code))] OnOpen,
    ),
    Withdraw(String),
}

/// Умеет ли эта сборка показывать системные уведомления.
pub const fn supported() -> bool {
    cfg!(any(
        target_os = "android",
        all(
            feature = "notify",
            any(target_os = "linux", target_os = "windows")
        )
    ))
}

/// Источник уведомлений программы. Рабочий поток запускается первым
/// уведомлением; вызовы не блокируют.
#[derive(Clone)]
pub struct Notifier {
    app: App,
    worker: Arc<std::sync::OnceLock<Option<std::sync::mpsc::Sender<Command>>>>,
}

impl Notifier {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            app: App {
                open_label: name.clone(),
                desktop_entry: String::new(),
                name,
            },
            worker: Arc::default(),
        }
    }

    /// Имя `.desktop`-файла без расширения: по нему Linux берёт значок.
    pub fn desktop_entry(mut self, id: impl Into<String>) -> Self {
        self.app.desktop_entry = id.into();
        self
    }

    /// Подпись действия по щелчку (её показывают не все оболочки Linux).
    pub fn open_label(mut self, label: impl Into<String>) -> Self {
        self.app.open_label = label.into();
        self
    }

    pub fn show(&self, notice: Notice, on_open: impl Fn() + Send + Sync + 'static) {
        self.send(Command::Show(notice, Arc::new(on_open)));
    }

    /// Убрать уведомление, если оно ещё видно.
    pub fn withdraw(&self, tag: impl Into<String>) {
        if self.worker.get().is_some() {
            self.send(Command::Withdraw(tag.into()));
        }
    }

    fn send(&self, command: Command) {
        let worker = self.worker.get_or_init(|| imp::start(self.app.clone()));
        if let Some(worker) = worker {
            if worker.send(command).is_err() {
                log::warn!("уведомления: рабочий поток остановлен");
            }
        }
    }
}

#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "windows")))]
fn opened(on_open: &OnOpen) {
    let on_open = on_open.clone();
    crate::async_runtime::run_on_main_thread(move || on_open());
}
