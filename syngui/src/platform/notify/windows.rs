//! Всплывающее уведомление значка области уведомлений (`Shell_NotifyIconW`):
//! не требует установки программы и ярлыка. Значок появляется вместе с
//! уведомлением и убирается, когда оно закрыто. Система показывает одно
//! уведомление значка, поэтому у каждой метки свой значок.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR,
    NIIF_INFO, NIIF_NOSOUND, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, LoadIconW, RegisterClassW,
    SetTimer, HICON, HWND_MESSAGE, IDI_APPLICATION, MSG, WM_APP, WM_LBUTTONUP, WM_TIMER, WNDCLASSW,
};

use super::{opened, App, Command, Notice, OnOpen, Urgency};

const FROM_ICON: u32 = WM_APP + 1;
const BALLOON_HIDDEN: u32 = 0x0403;
const BALLOON_TIMEOUT: u32 = 0x0404;
const BALLOON_CLICK: u32 = 0x0405;
const POLL_MS: u32 = 100;

struct Shown {
    id: u32,
    on_open: OnOpen,
}

struct Tray {
    window: HWND,
    icon: HICON,
    app: App,
    queue: Receiver<Command>,
    shown: HashMap<String, Shown>,
    next: u32,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Поле структуры: обрезка по границе символа, в конце всегда ноль.
fn put(field: &mut [u16], text: &str) {
    field.fill(0);
    let mut at = 0;
    for symbol in text.chars() {
        if at + symbol.len_utf16() >= field.len() {
            break;
        }
        at += symbol.encode_utf16(&mut field[at..]).len();
    }
}

fn own_icon() -> HICON {
    let mut path = [0u16; 1024];
    let mut large: HICON = std::ptr::null_mut();
    // SAFETY: буфер и указатель на значок живут до конца вызовов.
    unsafe {
        let len = GetModuleFileNameW(std::ptr::null_mut(), path.as_mut_ptr(), path.len() as u32);
        if (len as usize) < path.len() {
            ExtractIconExW(path.as_ptr(), 0, &mut large, std::ptr::null_mut(), 1);
        }
        if large.is_null() {
            large = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
    }
    large
}

impl Tray {
    fn data(&self, id: u32) -> NOTIFYICONDATAW {
        // SAFETY: структура из чисел и указателей, нули — допустимое значение.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = id;
        data
    }

    fn show(&mut self, notice: Notice, on_open: OnOpen) {
        let known = self.shown.get(&notice.tag).map(|shown| shown.id);
        let id = known.unwrap_or_else(|| {
            self.next = self.next.wrapping_add(1);
            self.next
        });
        let mut data = self.data(id);
        data.uFlags = NIF_INFO | NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = FROM_ICON;
        data.hIcon = self.icon;
        put(&mut data.szTip, &self.app.name);
        put(&mut data.szInfoTitle, &notice.title);
        let text = if notice.text.is_empty() {
            &self.app.name
        } else {
            &notice.text
        };
        put(&mut data.szInfo, text);
        data.dwInfoFlags = match notice.urgency {
            Urgency::Low => NIIF_INFO,
            Urgency::Normal => NIIF_WARNING,
            Urgency::Critical => NIIF_ERROR,
        };
        if notice.silent {
            data.dwInfoFlags |= NIIF_NOSOUND;
        }
        let action = if known.is_some() { NIM_MODIFY } else { NIM_ADD };
        // SAFETY: структура заполнена, окно принадлежит этому потоку.
        if unsafe { Shell_NotifyIconW(action, &data) } == 0 {
            log::warn!("уведомления: система не приняла «{}»", notice.title);
            return;
        }
        self.shown.insert(notice.tag, Shown { id, on_open });
    }

    fn remove(&mut self, id: u32) {
        self.shown.retain(|_, shown| shown.id != id);
        // SAFETY: значок этого окна; лишнее удаление система отвергает.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data(id)) };
    }

    fn drain(&mut self) {
        while let Ok(command) = self.queue.try_recv() {
            match command {
                Command::Show(notice, on_open) => self.show(notice, on_open),
                Command::Withdraw(tag) => {
                    if let Some(id) = self.shown.get(&tag).map(|shown| shown.id) {
                        self.remove(id);
                    }
                }
            }
        }
    }

    fn event(&mut self, id: u32, event: u32) {
        if matches!(event, BALLOON_CLICK | WM_LBUTTONUP) {
            if let Some(shown) = self.shown.values().find(|shown| shown.id == id) {
                opened(&shown.on_open);
            }
        }
        if matches!(
            event,
            BALLOON_CLICK | WM_LBUTTONUP | BALLOON_TIMEOUT | BALLOON_HIDDEN
        ) {
            self.remove(id);
        }
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ours = matches!(message, FROM_ICON | WM_TIMER);
    if ours {
        // Оболочка может прислать событие значка изнутри `Shell_NotifyIconW`.
        TRAY.with(|tray| {
            if let Some(tray) = tray.try_borrow_mut().ok().as_mut().and_then(|t| t.as_mut()) {
                match message {
                    WM_TIMER => tray.drain(),
                    _ => tray.event(w as u32, l as u32),
                }
            }
        });
        return 0;
    }
    DefWindowProcW(window, message, w, l)
}

fn run(app: App, queue: Receiver<Command>) {
    let class = wide("syngui-notify");
    // SAFETY: окно, таймер и очередь сообщений принадлежат этому потоку.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let mut info: WNDCLASSW = std::mem::zeroed();
        info.lpfnWndProc = Some(handle);
        info.hInstance = module;
        info.lpszClassName = class.as_ptr();
        RegisterClassW(&info);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            module,
            std::ptr::null(),
        );
        if window.is_null() {
            log::warn!("уведомления: {}", std::io::Error::last_os_error());
            return;
        }
        let icon = own_icon();
        TRAY.with(|tray| {
            *tray.borrow_mut() = Some(Tray {
                window,
                icon,
                app,
                queue,
                shown: HashMap::new(),
                next: 0,
            })
        });
        SetTimer(window, 1, POLL_MS, None);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

pub fn start(app: App) -> Option<Sender<Command>> {
    let (commands, queue) = channel();
    std::thread::Builder::new()
        .name("syngui-notify".into())
        .spawn(move || run(app, queue))
        .ok()
        .map(|_| commands)
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_text_is_cut_between_symbols() {
        let mut field = [7u16; 4];
        super::put(&mut field, "аб😀в");
        assert_eq!(field, ['а' as u16, 'б' as u16, 0, 0]);
    }
}
