//! Буфер обмена: единая точка входа для всех платформ.
//!
//! - desktop (feature `clipboard`): arboard, один глобальный экземпляр;
//! - wasm32: локальный кэш + async Clipboard API браузера. Синхронный
//!   `paste()` отдаёт кэш; кэш наполняется DOM-событием `paste`
//!   (см. `app/web_clipboard.rs`), собственными `copy()` и фоновым
//!   `readText()` из [`request_refresh`];
//! - android: JNI-мост к `ClipboardManager` (указатели VM/Activity
//!   выставляет `AppHandler` через [`set_android_ptrs`]).

#[cfg(all(
    feature = "clipboard",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
mod imp {
    use std::sync::{Arc, Mutex, OnceLock};

    fn handle() -> Option<Arc<Mutex<arboard::Clipboard>>> {
        static H: OnceLock<Option<Arc<Mutex<arboard::Clipboard>>>> = OnceLock::new();
        H.get_or_init(|| match arboard::Clipboard::new() {
            Ok(cb) => Some(Arc::new(Mutex::new(cb))),
            Err(e) => {
                log::warn!("clipboard: arboard::Clipboard::new() failed: {e}");
                None
            }
        })
        .clone()
    }

    fn copy_arboard(text: &str) {
        let Some(h) = handle() else { return };
        let mut g = match h.lock() {
            Ok(g) => g,
            Err(_) => {
                log::warn!("clipboard: mutex poisoned");
                return;
            }
        };
        if let Err(e) = g.set_text(text.to_string()) {
            log::warn!("clipboard: set_text не удался: {e}");
        }
    }

    /// Копировать текст. На Wayland (synwm и др.) — через нативный буфер
    /// data-control, а не arboard: arboard кладёт X11-выделение (XWayland),
    /// которое компоновщик не всегда переносит в Wayland-буфер, и вставить
    /// в нативные окна нельзя. Без Wayland или при ошибке — arboard.
    pub fn copy(text: &str) {
        copy_rich(text, &[]);
    }

    pub fn paste() -> Option<String> {
        #[cfg(all(target_os = "linux", feature = "wl-clipboard-rs"))]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            use std::io::Read;

            use wl_clipboard_rs::paste::{get_contents, ClipboardType, Error, MimeType, Seat};
            match get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Text) {
                Ok((mut pipe, _)) => {
                    let mut buf = Vec::new();
                    if pipe.read_to_end(&mut buf).is_ok() {
                        return Some(String::from_utf8_lossy(&buf).into_owned());
                    }
                }
                // пустой буфер / нет текста — это не ошибка, arboard вернул бы то же
                Err(Error::ClipboardEmpty | Error::NoSeats | Error::NoMimeType) => return None,
                Err(e) => log::warn!("clipboard: wayland paste не удался ({e}), пробую arboard"),
            }
        }
        let h = handle()?;
        let result = h.lock().ok().and_then(|mut g| g.get_text().ok());
        result
    }

    /// Текст и дополнительные форматы одной копией. На Wayland — через
    /// data-control (`wl-clipboard-rs`): текст уходит всеми текстовыми
    /// MIME, остальное — под своими; без Wayland или при ошибке — только
    /// текст (arboard кладёт один формат за раз).
    pub fn copy_rich(text: &str, formats: &[(&str, &[u8])]) {
        #[cfg(all(target_os = "linux", feature = "wl-clipboard-rs"))]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
            let mut sources = vec![MimeSource {
                source: Source::Bytes(text.as_bytes().into()),
                mime_type: MimeType::Text,
            }];
            for (mime, data) in formats {
                sources.push(MimeSource {
                    source: Source::Bytes((*data).into()),
                    mime_type: MimeType::Specific(mime.to_string()),
                });
            }
            match Options::new().copy_multi(sources) {
                Ok(()) => return,
                Err(e) => log::warn!("clipboard: copy_multi не удался ({e}), кладу через arboard"),
            }
        }
        let _ = formats;
        copy_arboard(text);
    }

    /// Содержимое буфера в первом из предложенных форматов, который в нём
    /// есть: `(mime, байты)`. Только Wayland (data-control); иначе `None`.
    pub fn paste_mime(mimes: &[&str]) -> Option<(String, Vec<u8>)> {
        #[cfg(all(target_os = "linux", feature = "wl-clipboard-rs"))]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            use std::io::Read;
            use wl_clipboard_rs::paste::{
                get_contents, get_mime_types, ClipboardType, MimeType, Seat,
            };
            let offered = get_mime_types(ClipboardType::Regular, Seat::Unspecified).ok()?;
            let mime = mimes.iter().find(|m| offered.contains(**m))?;
            let (mut pipe, _) = get_contents(
                ClipboardType::Regular,
                Seat::Unspecified,
                MimeType::Specific(mime),
            )
            .ok()?;
            let mut buf = Vec::new();
            pipe.read_to_end(&mut buf).ok()?;
            return Some((mime.to_string(), buf));
        }
        let _ = mimes;
        None
    }

    /// Какие форматы предлагает буфер (Wayland; иначе пусто).
    pub fn available_mimes() -> Vec<String> {
        #[cfg(all(target_os = "linux", feature = "wl-clipboard-rs"))]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            use wl_clipboard_rs::paste::{get_mime_types, ClipboardType, Seat};
            return get_mime_types(ClipboardType::Regular, Seat::Unspecified)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default();
        }
        Vec::new()
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::cell::{Cell, RefCell};

    use wasm_bindgen::{JsCast, JsValue};

    thread_local! {
        static CACHE: RefCell<Option<String>> = const { RefCell::new(None) };
        static REFRESHED: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn set_cached(text: String) {
        CACHE.with(|c| *c.borrow_mut() = Some(text));
    }

    /// Копирует в кэш и в системный буфер через `navigator.clipboard.writeText`
    /// (fire-and-forget: промис не ждём, ошибка означает лишь то, что текст
    /// останется только во внутреннем кэше).
    pub fn copy(text: &str) {
        set_cached(text.to_string());
        if let Some(win) = web_sys::window() {
            let _ = win.navigator().clipboard().write_text(text);
        }
    }

    /// Синхронное чтение — только кэш. Свежий системный буфер попадает в кэш
    /// через DOM-событие `paste` и [`request_refresh`].
    pub fn paste() -> Option<String> {
        CACHE.with(|c| c.borrow().clone())
    }

    /// Фоновое обновление кэша из `navigator.clipboard.readText()`.
    /// Метод вызывается через Reflect: в Firefox `readText` страницам
    /// недоступен, и прямой биндинг web-sys бросил бы исключение.
    pub fn request_refresh() {
        let Some(win) = web_sys::window() else { return };
        let clipboard = win.navigator().clipboard();
        let Ok(f) = js_sys::Reflect::get(&clipboard, &JsValue::from_str("readText")) else {
            return;
        };
        let Ok(f) = f.dyn_into::<js_sys::Function>() else {
            return;
        };
        let Ok(promise) = f.call0(&clipboard) else {
            return;
        };
        let Ok(promise) = promise.dyn_into::<js_sys::Promise>() else {
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            let Ok(value) = wasm_bindgen_futures::JsFuture::from(promise).await else {
                return;
            };
            let Some(text) = value.as_string() else {
                return;
            };
            if text.is_empty() {
                return;
            }
            let changed = CACHE.with(|c| c.borrow().as_deref() != Some(text.as_str()));
            if changed {
                set_cached(text);
                REFRESHED.set(true);
                #[cfg(feature = "winit")]
                if let Some(win) = crate::signal::primary_window() {
                    win.request_redraw();
                }
            }
        });
    }

    /// Снимает флаг «кэш обновился асинхронно». `AppHandler::update()`
    /// по нему повторяет `FocusGained` фокусному элементу, чтобы подсказка
    /// буфера обмена появилась с уже подгруженным текстом.
    pub(crate) fn take_refreshed() -> bool {
        REFRESHED.replace(false)
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::atomic::{AtomicPtr, Ordering};

    use jni::objects::{JObject, JValue};

    static VM_PTR: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());
    static ACTIVITY_PTR: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

    pub(crate) fn set_android_ptrs(vm: *mut std::ffi::c_void, activity: *mut std::ffi::c_void) {
        VM_PTR.store(vm as *mut (), Ordering::SeqCst);
        ACTIVITY_PTR.store(activity as *mut (), Ordering::SeqCst);
    }

    fn ptrs() -> Option<(*mut std::ffi::c_void, *mut std::ffi::c_void)> {
        let vm = VM_PTR.load(Ordering::SeqCst);
        let activity = ACTIVITY_PTR.load(Ordering::SeqCst);
        if vm.is_null() || activity.is_null() {
            None
        } else {
            Some((
                vm as *mut std::ffi::c_void,
                activity as *mut std::ffi::c_void,
            ))
        }
    }

    /// `Context.getSystemService("clipboard")` → ClipboardManager.
    fn clipboard_manager<'l>(
        env: &mut jni::JNIEnv<'l>,
        activity: &JObject,
    ) -> Result<JObject<'l>, jni::errors::Error> {
        let name: JObject = env.new_string("clipboard")?.into();
        env.call_method(
            activity,
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&name)],
        )?
        .l()
    }

    pub fn copy(text: &str) {
        let Some((vm_ptr, activity_ptr)) = ptrs() else {
            return;
        };
        let result = unsafe { copy_jni(vm_ptr, activity_ptr, text) };
        if let Err(e) = result {
            log::warn!("clipboard: setPrimaryClip не удался: {e}");
        }
    }

    unsafe fn copy_jni(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
        text: &str,
    ) -> Result<(), jni::errors::Error> {
        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)?;
        let mut env = match vm.attach_current_thread_permanently() {
            Ok(env) => env,
            Err(e) => {
                std::mem::forget(vm);
                return Err(e);
            }
        };
        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let result = (|| {
            let cm = clipboard_manager(&mut env, &activity)?;
            let label: JObject = env.new_string("syngui")?.into();
            let value: JObject = env.new_string(text)?.into();
            let clip = env
                .call_static_method(
                    "android/content/ClipData",
                    "newPlainText",
                    "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                    &[JValue::Object(&label), JValue::Object(&value)],
                )?
                .l()?;
            env.call_method(
                &cm,
                "setPrimaryClip",
                "(Landroid/content/ClipData;)V",
                &[JValue::Object(&clip)],
            )?;
            Ok(())
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        std::mem::forget(vm);
        result
    }

    pub fn paste() -> Option<String> {
        let (vm_ptr, activity_ptr) = ptrs()?;
        match unsafe { paste_jni(vm_ptr, activity_ptr) } {
            Ok(text) => text,
            Err(e) => {
                log::warn!("clipboard: getPrimaryClip не удался: {e}");
                None
            }
        }
    }

    unsafe fn paste_jni(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
    ) -> Result<Option<String>, jni::errors::Error> {
        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)?;
        let mut env = match vm.attach_current_thread_permanently() {
            Ok(env) => env,
            Err(e) => {
                std::mem::forget(vm);
                return Err(e);
            }
        };
        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let result = (|| {
            let cm = clipboard_manager(&mut env, &activity)?;
            let has = env.call_method(&cm, "hasPrimaryClip", "()Z", &[])?.z()?;
            if !has {
                return Ok(None);
            }
            let clip = env
                .call_method(&cm, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?
                .l()?;
            if clip.is_null() {
                return Ok(None);
            }
            let count = env.call_method(&clip, "getItemCount", "()I", &[])?.i()?;
            if count == 0 {
                return Ok(None);
            }
            let item = env
                .call_method(
                    &clip,
                    "getItemAt",
                    "(I)Landroid/content/ClipData$Item;",
                    &[JValue::Int(0)],
                )?
                .l()?;
            let cs = env
                .call_method(
                    &item,
                    "coerceToText",
                    "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                    &[JValue::Object(&activity)],
                )?
                .l()?;
            if cs.is_null() {
                return Ok(None);
            }
            let jstr = env
                .call_method(&cs, "toString", "()Ljava/lang/String;", &[])?
                .l()?;
            let text: String = env.get_string(&jstr.into())?.into();
            Ok(if text.is_empty() { None } else { Some(text) })
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        std::mem::forget(vm);
        result
    }
}

#[cfg(all(
    not(feature = "clipboard"),
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
mod imp {
    pub fn copy(_text: &str) {
        log::warn!("clipboard::copy: feature `clipboard` отключена");
    }
    pub fn paste() -> Option<String> {
        None
    }
}

pub use imp::{copy, paste};

#[cfg(all(
    feature = "clipboard",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub use imp::{available_mimes, copy_rich, paste_mime};

/// Без системного буфера с форматами — только текст.
#[cfg(not(all(
    feature = "clipboard",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn copy_rich(text: &str, _formats: &[(&str, &[u8])]) {
    copy(text);
}

/// Без системного буфера с форматами — ничего.
#[cfg(not(all(
    feature = "clipboard",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn paste_mime(_mimes: &[&str]) -> Option<(String, Vec<u8>)> {
    None
}

#[cfg(not(all(
    feature = "clipboard",
    not(target_arch = "wasm32"),
    not(target_os = "android")
)))]
pub fn available_mimes() -> Vec<String> {
    Vec::new()
}

/// `text/uri-list` для файлов (RFC 2483): по `file://`-URI на строку, CRLF.
pub fn uri_list(paths: &[impl AsRef<std::path::Path>]) -> String {
    paths
        .iter()
        .map(|p| file_uri(p.as_ref()))
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// `file://`-URI локального пути: байты вне unreserved и `/` — `%XX`.
pub fn file_uri(path: &std::path::Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    let mut out = String::from("file://");
    if bytes.first() != Some(&b'/') {
        out.push('/');
    }
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_are_percent_encoded() {
        assert_eq!(
            file_uri(std::path::Path::new("/tmp/a b/я.txt")),
            "file:///tmp/a%20b/%D1%8F.txt"
        );
        assert_eq!(uri_list(&["/a", "/b#c"]), "file:///a\r\nfile:///b%23c");
    }
}

#[cfg(target_arch = "wasm32")]
pub use imp::request_refresh;
#[cfg(target_arch = "wasm32")]
pub(crate) use imp::{set_cached, take_refreshed};

#[cfg(target_os = "android")]
pub(crate) use imp::set_android_ptrs;

/// Последний выделенный пользователем текст в `Text::selectable(true)` (для контекстных меню).
static ACTIVE_SELECTION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Обновить активное текстовое выделение (`None` — выделение снято).
pub fn set_active_selection(text: Option<String>) {
    if let Ok(mut g) = ACTIVE_SELECTION.lock() {
        *g = text.filter(|s| !s.is_empty());
    }
}

/// Текущий выделенный текст в `Text::selectable(true)`, если есть.
pub fn active_selection() -> Option<String> {
    ACTIVE_SELECTION.lock().ok().and_then(|g| g.clone())
}
