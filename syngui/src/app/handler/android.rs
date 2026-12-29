use super::AppHandler;

impl AppHandler {
    /// Пожелание частоты экрана (`video::android::set_window_frame_rate`) —
    /// окну, когда оно сменилось или окно пересоздано.
    /// Без `ffmpeg` модуля видео нет и пожеланий частоты некому задать —
    /// ничего не делаем (раньше сборка под Android без `ffmpeg` падала).
    #[cfg(all(target_os = "android", not(feature = "ffmpeg")))]
    pub(in crate::app) fn apply_window_frame_rate(&mut self) {}

    #[cfg(all(target_os = "android", feature = "ffmpeg"))]
    pub(in crate::app) fn apply_window_frame_rate(&mut self) {
        let fps = crate::video::android::window_frame_rate();
        let Some(app) = self.android_app.as_ref() else {
            return;
        };
        let Some(win) = app.native_window() else {
            return;
        };
        let ptr = win.ptr().as_ptr() as *mut std::ffi::c_void;
        if self.applied_window_fps == Some((ptr as usize, fps.to_bits())) {
            return;
        }
        self.applied_window_fps = Some((ptr as usize, fps.to_bits()));
        let ok = crate::video::android::native_window_set_frame_rate(ptr, fps);
        log::info!(
            "окно: частота экрана {fps:.0} к/с{}",
            if ok {
                ""
            } else {
                " — не поддерживается"
            }
        );
    }

    #[cfg(target_os = "android")]
    pub(in crate::app) fn update_safe_area(&mut self) {
        use crate::core::EdgeInsets;

        let Some(ref android_app) = self.android_app else {
            return;
        };

        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();

        let result = unsafe { self.query_safe_area_jni(vm_ptr, activity_ptr) };
        match result {
            Ok(insets) if insets == self.win.tree.safe_area => {}
            Ok(insets) => {
                log::info!(
                    "безопасная область: слева {:.0}, сверху {:.0}, справа {:.0}, снизу {:.0} \
                     (масштаб {:.3})",
                    insets.left,
                    insets.top,
                    insets.right,
                    insets.bottom,
                    self.effective_scale_factor()
                );
                self.win.tree.safe_area = insets;
            }
            Err(e) => {
                log::warn!("Failed to query safe area via JNI: {}, using defaults", e);
                self.win.tree.safe_area = EdgeInsets::new(0.0, 24.0, 0.0, 48.0);
            }
        }
    }

    #[cfg(target_os = "android")]
    unsafe fn query_safe_area_jni(
        &self,
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
    ) -> Result<crate::core::EdgeInsets, String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM::from_raw: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach_thread: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        // Сначала — настоящие отступы окна: они знают, что строка состояния
        // скрыта (в полноэкранном режиме её инсет нулевой), и учитывают вырез
        // камеры, который в альбомной ориентации приходит сбоку. Статические
        // dimen'ы ниже — запасной путь: они всегда резервируют полосу под
        // строку состояния, даже когда её на экране нет.
        // Пиксели окна делим на текущий эффективный масштаб: `scale_factor`
        // обновляется позже по кадру (apply_ui_scale), и на старте он ещё
        // старый — отступы уезжали во столько же раз, во сколько сменился
        // масштаб интерфейса.
        let sf = self.effective_scale_factor() as f32;
        let cutout = !self.config.draw_under_cutout;
        match Self::window_insets_jni(&mut env, &activity, sf, cutout) {
            Ok(insets) => return Ok(insets),
            Err(e) => log::debug!("отступы окна недоступны ({e}), беру dimen'ы системы"),
        }

        let resources = env
            .call_method(
                &activity,
                "getResources",
                "()Landroid/content/res/Resources;",
                &[],
            )
            .map_err(|e| format!("getResources: {}", e))?
            .l()
            .map_err(|e| format!("getResources cast: {}", e))?;

        let dimen_str: JObject = env
            .new_string("dimen")
            .map_err(|e| format!("new_string: {}", e))?
            .into();
        let android_str: JObject = env
            .new_string("android")
            .map_err(|e| format!("new_string: {}", e))?
            .into();

        let status_name: JObject = env
            .new_string("status_bar_height")
            .map_err(|e| format!("new_string: {}", e))?
            .into();
        let status_id = env
            .call_method(
                &resources,
                "getIdentifier",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
                &[
                    JValue::Object(&status_name),
                    JValue::Object(&dimen_str),
                    JValue::Object(&android_str),
                ],
            )
            .map_err(|e| format!("getIdentifier(status): {}", e))?
            .i()
            .map_err(|e| format!("getIdentifier cast: {}", e))?;

        let status_px = if status_id > 0 {
            env.call_method(
                &resources,
                "getDimensionPixelSize",
                "(I)I",
                &[JValue::Int(status_id)],
            )
            .map_err(|e| format!("getDimensionPixelSize(status): {}", e))?
            .i()
            .map_err(|e| format!("getDimensionPixelSize cast: {}", e))?
        } else {
            0
        };

        let nav_name: JObject = env
            .new_string("navigation_bar_height")
            .map_err(|e| format!("new_string: {}", e))?
            .into();
        let nav_id = env
            .call_method(
                &resources,
                "getIdentifier",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
                &[
                    JValue::Object(&nav_name),
                    JValue::Object(&dimen_str),
                    JValue::Object(&android_str),
                ],
            )
            .map_err(|e| format!("getIdentifier(nav): {}", e))?
            .i()
            .map_err(|e| format!("getIdentifier cast: {}", e))?;

        let nav_px = if nav_id > 0 {
            env.call_method(
                &resources,
                "getDimensionPixelSize",
                "(I)I",
                &[JValue::Int(nav_id)],
            )
            .map_err(|e| format!("getDimensionPixelSize(nav): {}", e))?
            .i()
            .map_err(|e| format!("getDimensionPixelSize cast: {}", e))?
        } else {
            0
        };

        Ok(crate::core::EdgeInsets::new(
            0.0,
            status_px as f32 / sf,
            0.0,
            nav_px as f32 / sf,
        ))
    }

    /// Отступы системных панелей и выреза камеры, как их видит само окно
    /// (`View.getRootWindowInsets`, API 30+). Скрытая панель даёт ноль —
    /// в отличие от `status_bar_height`/`navigation_bar_height`, которые
    /// описывают панель безотносительно того, показана ли она.
    #[cfg(target_os = "android")]
    unsafe fn window_insets_jni(
        env: &mut jni::JNIEnv,
        activity: &jni::objects::JObject,
        scale: f32,
        cutout: bool,
    ) -> Result<crate::core::EdgeInsets, String> {
        use jni::objects::JValue;

        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])
            .map_err(|e| format!("getWindow: {e}"))?
            .l()
            .map_err(|e| format!("getWindow cast: {e}"))?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
            .map_err(|e| format!("getDecorView: {e}"))?
            .l()
            .map_err(|e| format!("getDecorView cast: {e}"))?;
        let insets = env
            .call_method(
                &decor,
                "getRootWindowInsets",
                "()Landroid/view/WindowInsets;",
                &[],
            )
            .map_err(|e| format!("getRootWindowInsets: {e}"))?
            .l()
            .map_err(|e| format!("getRootWindowInsets cast: {e}"))?;
        if insets.is_null() {
            return Err("окно ещё не прикреплено к экрану".to_string());
        }

        // systemBars — строка состояния и панель навигации; вырез камеры
        // добавляется к ним, если приложение не рисует под ним.
        let mut mask = 0i32;
        let kinds: &[&str] = if cutout {
            &["systemBars", "displayCutout"]
        } else {
            &["systemBars"]
        };
        for kind in kinds {
            mask |= env
                .call_static_method("android/view/WindowInsets$Type", kind, "()I", &[])
                .map_err(|e| format!("Type.{kind}: {e}"))?
                .i()
                .map_err(|e| format!("Type.{kind} cast: {e}"))?;
        }
        let rect = env
            .call_method(
                &insets,
                "getInsets",
                "(I)Landroid/graphics/Insets;",
                &[JValue::Int(mask)],
            )
            .map_err(|e| format!("getInsets: {e}"))?
            .l()
            .map_err(|e| format!("getInsets cast: {e}"))?;

        let mut side = |name: &str| -> Result<f32, String> {
            env.get_field(&rect, name, "I")
                .map_err(|e| format!("{name}: {e}"))?
                .i()
                .map(|v| v as f32 / scale)
                .map_err(|e| format!("{name} cast: {e}"))
        };
        Ok(crate::core::EdgeInsets::new(
            side("left")?,
            side("top")?,
            side("right")?,
            side("bottom")?,
        ))
    }

    #[cfg(target_os = "android")]
    pub(super) fn poll_android_back(&mut self) {
        use crate::input::Event;

        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();

        let pressed = unsafe { Self::poll_back_jni(vm_ptr, activity_ptr) };
        if pressed {
            self.dispatch_back();
        }
        // После смены полноэкранного режима панели прячутся асинхронно, а размер окна
        // не меняется — безопасную область переспрашиваем, пока режим устанавливается.
        if crate::platform::android::safe_area_recheck() {
            let before = self.win.tree.safe_area;
            self.update_safe_area();
            if self.win.tree.safe_area != before {
                self.win
                    .tree
                    .mark_all_dirty(crate::widget::DirtyFlags::LAYOUT);
            }
            crate::signal::request_redraw();
        }
    }

    /// Обработка жеста/клавиши «назад», общая для обоих каналов доставки:
    /// OnBackInvokedDispatcher (Android 13+, `poll_android_back`) и legacy
    /// KEYCODE_BACK → BrowserBack (KeyboardInput в event_handling). Сначала
    /// закрывается экранная клавиатура, затем событие идёт виджетам; если
    /// никто не обработал — приложение сворачивается.
    #[cfg(target_os = "android")]
    pub(crate) fn dispatch_back(&mut self) {
        use crate::input::Event;

        if self.config.builtin_keyboard && crate::widgets::input::touch_keyboard::is_visible() {
            crate::widgets::input::touch_keyboard::set_visible(false);
            if let Some(old_id) = self.win.focus_manager.current_focus() {
                self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
                self.win.focus_manager.clear_focus();
                self.win.tree.focused_element = None;
            }
            self.process_virtual_keyboard_request();
            if let Some(ref window) = self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return;
        }

        if self.keyboard_shown {
            self.keyboard_shown = false;
            self.composing_len = 0;
            self.hide_keyboard_jni();
            if let Some(old_id) = self.win.focus_manager.current_focus() {
                self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
                self.win.focus_manager.clear_focus();
                self.win.tree.focused_element = None;
            }
            self.process_virtual_keyboard_request();
            if let Some(ref window) = self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return;
        }

        let back_event = Event::BackPressed;
        let handled = self
            .win
            .root_id
            .map(|root_id| {
                self.win
                    .tree
                    .handle_event(root_id, &back_event)
                    .is_handled()
            })
            .unwrap_or(false);
        if handled {
            if let Some(ref window) = self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        } else {
            // Некому обрабатывать «назад» — стандартное поведение Android:
            // приложение сворачивается (не завершается).
            self.move_task_to_back();
        }
    }

    /// `Activity.moveTaskToBack(true)`: свернуть приложение — реакция на жест
    /// «назад», который не обработал ни один виджет.
    #[cfg(target_os = "android")]
    pub(crate) fn move_task_to_back(&self) {
        use jni::objects::JObject;

        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();
        if vm_ptr.is_null() || activity_ptr.is_null() {
            return;
        }

        unsafe {
            let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
                return;
            };
            let Ok(mut env) = vm.attach_current_thread_permanently() else {
                std::mem::forget(vm);
                return;
            };
            let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);
            if env
                .call_method(
                    &activity,
                    "moveTaskToBack",
                    "(Z)Z",
                    &[jni::objects::JValue::Bool(1)],
                )
                .is_err()
            {
                let _ = env.exception_clear();
            }
            std::mem::forget(vm);
        }
    }

    #[cfg(target_os = "android")]
    const FRAMEWORK_DEX: &'static [u8] = include_bytes!("../android/syngui_framework.dex");

    #[cfg(target_os = "android")]
    fn back_class_cache() -> &'static std::sync::atomic::AtomicPtr<()> {
        static CACHE: std::sync::atomic::AtomicPtr<()> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        &CACHE
    }

    #[cfg(target_os = "android")]
    fn input_class_cache() -> &'static std::sync::atomic::AtomicPtr<()> {
        static CACHE: std::sync::atomic::AtomicPtr<()> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        &CACHE
    }

    #[cfg(target_os = "android")]
    fn notif_class_cache() -> &'static std::sync::atomic::AtomicPtr<()> {
        static CACHE: std::sync::atomic::AtomicPtr<()> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        &CACHE
    }

    #[cfg(target_os = "android")]
    fn haptic_view_cache() -> &'static std::sync::atomic::AtomicPtr<()> {
        static CACHE: std::sync::atomic::AtomicPtr<()> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        &CACHE
    }

    #[cfg(target_os = "android")]
    fn haptic_vm_cache() -> &'static std::sync::atomic::AtomicPtr<()> {
        static CACHE: std::sync::atomic::AtomicPtr<()> =
            std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
        &CACHE
    }

    #[cfg(target_os = "android")]
    unsafe fn register_android_haptics(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
    ) -> Result<(), String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);
        let window = env
            .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
            .map_err(|e| format!("getWindow: {}", e))?
            .l()
            .map_err(|e| format!("window cast: {}", e))?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
            .map_err(|e| format!("getDecorView: {}", e))?
            .l()
            .map_err(|e| format!("decor cast: {}", e))?;
        let global = env
            .new_global_ref(&decor)
            .map_err(|e| format!("decor global_ref: {}", e))?;
        let raw = global.as_raw() as *mut ();
        std::mem::forget(global);
        Self::haptic_vm_cache().store(vm_ptr as *mut (), std::sync::atomic::Ordering::SeqCst);
        Self::haptic_view_cache().store(raw, std::sync::atomic::Ordering::SeqCst);
        std::mem::forget(vm);

        if !crate::input::haptics::has_haptic_handler() {
            crate::input::set_haptic_handler(|kind| {
                let vm_p = Self::haptic_vm_cache().load(std::sync::atomic::Ordering::Acquire);
                let view_p = Self::haptic_view_cache().load(std::sync::atomic::Ordering::Acquire);
                if vm_p.is_null() || view_p.is_null() {
                    return;
                }
                let code = match kind {
                    crate::input::Haptic::Tick => 3i32,
                    crate::input::Haptic::LongPress => 0i32,
                };
                unsafe {
                    let Ok(vm) = jni::JavaVM::from_raw(vm_p as *mut jni::sys::JavaVM) else {
                        return;
                    };
                    if let Ok(mut env) = vm.attach_current_thread_permanently() {
                        let view = JObject::from_raw(view_p as jni::sys::jobject);
                        let _ = env.call_method(
                            &view,
                            "performHapticFeedback",
                            "(II)Z",
                            &[JValue::Int(code), JValue::Int(1)],
                        );
                        let _ = env.exception_clear();
                    }
                    std::mem::forget(vm);
                }
            });
        }
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(super) fn register_back_handler(&self) {
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();

        if let Err(e) = unsafe { Self::load_and_register_back(vm_ptr, activity_ptr) } {
            log::warn!("Back handler registration failed: {}", e);
        }
        if let Err(e) = unsafe { Self::register_android_haptics(vm_ptr, activity_ptr) } {
            log::warn!("Haptic registration failed: {}", e);
        }
        // App::fullscreen(true): при первом запуске активити (дальше режим
        // повторяется сам после resume, а приложение меняет его set_fullscreen)
        if self.config.fullscreen && !crate::platform::android::fullscreen_set() {
            crate::platform::android::set_fullscreen(true);
        }
    }

    #[cfg(target_os = "android")]
    unsafe fn load_and_register_back(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
    ) -> Result<(), String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let dex = Self::FRAMEWORK_DEX;
        let buf = env
            .new_direct_byte_buffer(dex.as_ptr() as *mut u8, dex.len())
            .map_err(|e| format!("ByteBuffer: {}", e))?;

        let parent = env
            .call_method(
                &activity,
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )
            .map_err(|e| format!("getClassLoader: {}", e))?
            .l()
            .map_err(|e| format!("cast: {}", e))?;

        let loader_cls = env
            .find_class("dalvik/system/InMemoryDexClassLoader")
            .map_err(|e| format!("find InMemoryDexClassLoader: {}", e))?;
        let loader = env
            .new_object(
                loader_cls,
                "(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V",
                &[JValue::Object(&buf), JValue::Object(&parent)],
            )
            .map_err(|e| format!("new InMemoryDexClassLoader: {}", e))?;

        let name: JObject = env
            .new_string("syngui.android.SynGuiBackHandler")
            .map_err(|e| format!("string: {}", e))?
            .into();
        let cls = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )
            .map_err(|e| format!("loadClass: {}", e))?
            .l()
            .map_err(|e| format!("cast: {}", e))?;

        let cls_ref: jni::objects::JClass = cls.into();
        env.call_static_method(
            &cls_ref,
            "register",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(&activity)],
        )
        .map_err(|e| format!("register: {}", e))?;

        let global = env
            .new_global_ref(cls_ref)
            .map_err(|e| format!("global_ref: {}", e))?;
        let raw = global.as_raw() as *mut ();
        std::mem::forget(global);
        Self::back_class_cache().store(raw, std::sync::atomic::Ordering::SeqCst);

        let input_name: JObject = env
            .new_string("syngui.android.SynGuiInputHandler")
            .map_err(|e| format!("string: {}", e))?
            .into();
        let input_cls = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&input_name)],
            )
            .map_err(|e| format!("loadClass(Input): {}", e))?
            .l()
            .map_err(|e| format!("cast: {}", e))?;

        let input_cls_ref: jni::objects::JClass = input_cls.into();
        env.call_static_method(
            &input_cls_ref,
            "register",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(&activity)],
        )
        .map_err(|e| format!("InputHandler.register: {}", e))?;

        let input_global = env
            .new_global_ref(input_cls_ref)
            .map_err(|e| format!("input global_ref: {}", e))?;
        let input_raw = input_global.as_raw() as *mut ();
        std::mem::forget(input_global);
        Self::input_class_cache().store(input_raw, std::sync::atomic::Ordering::SeqCst);

        let notif_name: JObject = env
            .new_string("syngui.android.SynGuiNotificationHandler")
            .map_err(|e| format!("string: {}", e))?
            .into();
        let notif_cls = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&notif_name)],
            )
            .map_err(|e| format!("loadClass(Notif): {}", e))?
            .l()
            .map_err(|e| format!("cast: {}", e))?;

        let notif_cls_ref: jni::objects::JClass = notif_cls.into();
        env.call_static_method(
            &notif_cls_ref,
            "register",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(&activity)],
        )
        .map_err(|e| format!("NotifHandler.register: {}", e))?;

        let notif_global = env
            .new_global_ref(notif_cls_ref)
            .map_err(|e| format!("notif global_ref: {}", e))?;
        let notif_raw = notif_global.as_raw() as *mut ();
        std::mem::forget(notif_global);
        Self::notif_class_cache().store(notif_raw, std::sync::atomic::Ordering::SeqCst);

        super::super::notification::set_jni_ptrs(vm_ptr, notif_raw);

        // Пикер медиа, «Поделиться», открыть файл (syngui::platform).
        if let Err(e) = crate::platform::android::init(&mut env, vm_ptr, &loader, &activity) {
            log::warn!("Platform handler registration failed: {}", e);
        } else {
            // Новая активити (resume): панели, заданные приложением, — заново.
            crate::platform::android::reapply_system_bars();
        }

        std::mem::forget(vm);
        Ok(())
    }

    #[cfg(target_os = "android")]
    unsafe fn poll_back_jni(
        vm_ptr: *mut std::ffi::c_void,
        _activity_ptr: *mut std::ffi::c_void,
    ) -> bool {
        use jni::objects::JObject;

        let ptr = Self::back_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return false;
        }

        let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
            return false;
        };
        let Ok(mut env) = vm.attach_current_thread_permanently() else {
            std::mem::forget(vm);
            return false;
        };

        let cls: jni::objects::JClass = JObject::from_raw(ptr as jni::sys::jobject).into();
        let result = env
            .call_static_method(cls, "consumeBack", "()Z", &[])
            .ok()
            .and_then(|v| v.z().ok())
            .unwrap_or(false);

        std::mem::forget(vm);
        result
    }

    #[cfg(target_os = "android")]
    pub(super) fn poll_input_handler(&mut self) {
        use crate::input::Event;

        let Some(ref android_app) = self.android_app else {
            return;
        };
        let ptr = Self::input_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return;
        }

        let vm_ptr = android_app.vm_as_ptr();
        let Ok(vm) = (unsafe { jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }) else {
            return;
        };
        let Ok(mut env) = vm.attach_current_thread_permanently() else {
            std::mem::forget(vm);
            return;
        };

        let cls: jni::objects::JClass =
            unsafe { jni::objects::JObject::from_raw(ptr as jni::sys::jobject).into() };

        let root_id = self.win.root_id;
        let mut had_events = false;

        loop {
            let result = env.call_static_method(&cls, "pollEvent", "()Ljava/lang/String;", &[]);
            let event_str = match result {
                Ok(val) => match val.l() {
                    Ok(obj) => {
                        if obj.is_null() {
                            break;
                        }
                        match env.get_string((&obj).into()) {
                            Ok(s) => s.to_string_lossy().to_string(),
                            Err(_) => break,
                        }
                    }
                    Err(_) => break,
                },
                Err(_) => break,
            };

            let Some(root_id) = root_id else { continue };
            had_events = true;

            if let Some(text) = event_str.strip_prefix("C:") {
                for _ in 0..self.composing_len {
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::Backspace));
                }
                self.composing_len = 0;
                for ch in text.chars() {
                    self.win.tree.handle_event(root_id, &Event::CharInput(ch));
                }
            } else if let Some(text) = event_str.strip_prefix("S:") {
                for _ in 0..self.composing_len {
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::Backspace));
                }
                self.composing_len = text.chars().count();
                for ch in text.chars() {
                    self.win.tree.handle_event(root_id, &Event::CharInput(ch));
                }
            } else if event_str.starts_with("F:") {
                self.composing_len = 0;
            } else if event_str.starts_with("R:") {
                for _ in 0..self.composing_len {
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::Backspace));
                }
                self.composing_len = 0;
            } else if let Some(params) = event_str.strip_prefix("D:") {
                let parts: Vec<&str> = params.split(',').collect();
                let before = parts
                    .first()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let after = parts
                    .get(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                for _ in 0..before {
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::Backspace));
                }
                for _ in 0..after {
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::Delete));
                }
            } else if event_str == "K:enter" {
                self.win
                    .tree
                    .handle_event(root_id, &Event::KeyDown(crate::input::Key::Enter));
            } else if let Some(params) = event_str.strip_prefix("W:") {
                // Колесо мыши (WheelCallback в SynGuiInputHandler.java):
                // "x,y,vscroll,hscroll" — курсор в физических пикселях и
                // шаги колеса. Шаг — те же 40 логических px, что у
                // `MouseScrollDelta::LineDelta` на десктопе.
                let v: Vec<f32> = params
                    .split(',')
                    .filter_map(|p| p.trim().parse().ok())
                    .collect();
                log::debug!("android: колесо мыши {params}");
                if v.len() == 4 {
                    let sf = self.win.scale_factor as f32;
                    let position = crate::core::Point::new(v[0] / sf, v[1] / sf);
                    self.win.cursor_position = position;
                    self.win.tree.handle_event(
                        root_id,
                        &Event::MouseWheel {
                            delta: v[2] * 40.0,
                            delta_x: v[3] * 40.0,
                            position,
                        },
                    );
                }
            }
        }

        std::mem::forget(vm);

        if had_events {
            if let Some(ref window) = self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }
    }

    #[cfg(target_os = "android")]
    fn show_keyboard_jni(&self) {
        let ptr = Self::input_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return;
        }
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();

        unsafe {
            let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
                return;
            };
            let Ok(mut env) = vm.attach_current_thread_permanently() else {
                std::mem::forget(vm);
                return;
            };
            let cls: jni::objects::JClass =
                jni::objects::JObject::from_raw(ptr as jni::sys::jobject).into();
            let _ = env.call_static_method(&cls, "showKeyboard", "()V", &[]);
            std::mem::forget(vm);
        }
    }

    #[cfg(target_os = "android")]
    fn hide_keyboard_jni(&self) {
        let ptr = Self::input_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return;
        }
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();

        unsafe {
            let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
                return;
            };
            let Ok(mut env) = vm.attach_current_thread_permanently() else {
                std::mem::forget(vm);
                return;
            };
            let cls: jni::objects::JClass =
                jni::objects::JObject::from_raw(ptr as jni::sys::jobject).into();
            let _ = env.call_static_method(&cls, "hideKeyboard", "()V", &[]);
            std::mem::forget(vm);
        }
    }

    /// Тип экранной клавиатуры: цифровая (true) или обычная (false).
    #[cfg(target_os = "android")]
    fn set_input_numeric_jni(&self, numeric: bool) {
        let ptr = Self::input_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return;
        }
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();

        unsafe {
            let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
                return;
            };
            let Ok(mut env) = vm.attach_current_thread_permanently() else {
                std::mem::forget(vm);
                return;
            };
            let cls: jni::objects::JClass =
                jni::objects::JObject::from_raw(ptr as jni::sys::jobject).into();
            let _ = env.call_static_method(
                &cls,
                "setNumericInput",
                "(Z)V",
                &[jni::objects::JValue::Bool(numeric as u8)],
            );
            std::mem::forget(vm);
        }
    }

    #[cfg(target_os = "android")]
    fn set_input_text_jni(&self, text: &str) {
        let ptr = Self::input_class_cache().load(std::sync::atomic::Ordering::Relaxed);
        if ptr.is_null() {
            return;
        }
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();

        unsafe {
            let Ok(vm) = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) else {
                return;
            };
            let Ok(mut env) = vm.attach_current_thread_permanently() else {
                std::mem::forget(vm);
                return;
            };
            let cls: jni::objects::JClass =
                jni::objects::JObject::from_raw(ptr as jni::sys::jobject).into();
            if let Ok(jtext) = env.new_string(text) {
                let jobj: jni::objects::JObject = jtext.into();
                let _ = env.call_static_method(
                    &cls,
                    "setText",
                    "(Ljava/lang/String;)V",
                    &[jni::objects::JValue::Object(&jobj)],
                );
            }
            std::mem::forget(vm);
        }
    }

    /// Положение фокусного элемента в логических пикселях (CSS px на wasm).
    #[cfg(target_arch = "wasm32")]
    fn focused_element_rect(&self) -> Option<crate::core::Rect> {
        let id = self
            .win
            .focus_manager
            .current_focus()
            .or(self.win.tree.focused_element)?;
        self.win.tree.get(id).map(|el| el.bounds())
    }

    /// Веб: положение агента ввода следует за фокусным полем (скролл,
    /// relayout под клавиатуру) — браузер прокручивает страницу именно к нему.
    #[cfg(target_arch = "wasm32")]
    pub(in crate::app) fn sync_web_text_agent_rect(&self) {
        if !crate::app::web_text_agent::is_shown() {
            return;
        }
        if let Some(rect) = self.focused_element_rect() {
            crate::app::web_text_agent::sync_rect(rect);
        }
    }

    /// Веб: пользователь закрыл экранную клавиатуру сам (кнопка «назад»).
    /// Как `dispatch_back` на Android — поле теряет фокус, чтобы следующий
    /// тап снова поднял клавиатуру.
    #[cfg(target_arch = "wasm32")]
    pub(in crate::app) fn dismiss_web_keyboard(&mut self) {
        use crate::input::Event;

        if let Some(old_id) = self.win.focus_manager.current_focus() {
            if self.win.tree.elements.contains_key(&old_id) {
                self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
            }
            self.win.focus_manager.clear_focus();
            self.win.tree.focused_element = None;
            self.win.a11y_dirty = true;
        }
        self.win.tree.virtual_keyboard_request = Some(false);
        self.process_virtual_keyboard_request();
        if let Some(ref window) = self.win.window {
            crate::perf::redraw_from(file!(), line!());
            window.request_redraw();
        }
    }

    /// Заявка показать фокусное поле над экранной клавиатурой.
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    pub(in crate::app) fn arm_keyboard_reveal(&mut self) {
        self.keyboard_reveal = self
            .win
            .focus_manager
            .current_focus()
            .or(self.win.tree.focused_element)
            .map(|element| super::KeyboardReveal {
                element,
                scrolled: false,
            });
    }

    /// Показ фокусного поля над экранной клавиатурой; зовётся в кадре после
    /// layout, `visible_h` — высота области над клавиатурой. Шаг 1: прокрутка
    /// ближайшего скролл-контейнера (позиции обновит следующий layout).
    /// Шаг 2, кадром позже: если поле всё ещё под клавиатурой (контейнера
    /// нет или он сам под ней) — сдвиг содержимого `keyboard_pan`, как
    /// `adjustPan` в Android. Возвращает true, если нужен новый кадр.
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    pub(in crate::app) fn reveal_focused_under_keyboard(&mut self, visible_h: f32) -> bool {
        let Some(mut reveal) = self.keyboard_reveal else {
            return false;
        };
        if !self.win.tree.elements.contains_key(&reveal.element) {
            self.keyboard_reveal = None;
            return false;
        }
        // часть элемента (строка сетки свойств) или он весь
        let (bounds, part) = match self.win.tree.elements.get(&reveal.element) {
            Some(n) => (n.element.bounds(), n.element.keyboard_reveal_rect()),
            None => return false,
        };
        let part = part.unwrap_or(bounds);
        if !reveal.scrolled {
            reveal.scrolled = true;
            self.keyboard_reveal = Some(reveal);
            self.win.tree.ensure_rect_visible(reveal.element, part);
            return true;
        }
        self.keyboard_reveal = None;
        // Экранные координаты: у поля внутри ScrollView `bounds()` — в координатах
        // содержимого, без прокрутки; с ними сдвиг выходил на сотни точек и
        // уводил весь экран вверх, за край (поле «Приготовление» в редакторе).
        let Some(screen) = self.win.tree.on_screen_bounds(reveal.element) else {
            return false;
        };
        let k = if bounds.size.height > 0.0 { screen.size.height / bounds.size.height } else { 1.0 };
        let rect = crate::core::Rect::new(
            crate::core::Point::new(
                screen.origin.x + (part.origin.x - bounds.origin.x) * k,
                screen.origin.y + (part.origin.y - bounds.origin.y) * k,
            ),
            crate::core::Size::new(part.size.width * k, part.size.height * k),
        );
        const MARGIN: f32 = 20.0;
        // Видимая область в абсолютных координатах: позиции элементов уже
        // учитывают текущий сдвиг, край экрана — нет.
        let top = self.win.tree.safe_area.top;
        let bottom = top + visible_h;
        let current = self.win.tree.keyboard_pan;
        let mut pan = current;
        let overflow = rect.origin.y + rect.size.height + MARGIN - bottom;
        if overflow > 0.0 {
            pan += overflow;
            // Верх поля выше экрана не уводим: высокому полю важнее верх.
            let max_pan = current + (rect.origin.y - MARGIN - top).max(0.0);
            pan = pan.min(max_pan);
        } else {
            let above = top - (rect.origin.y - MARGIN);
            if above > 0.0 {
                pan -= above;
            }
        }
        pan = pan.max(0.0);
        if (pan - current).abs() > 0.5 {
            self.win.tree.keyboard_pan = pan;
            return true;
        }
        false
    }

    /// Снимает сдвиг содержимого; true, если он был.
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    pub(in crate::app) fn reset_keyboard_pan(&mut self) -> bool {
        if self.win.tree.keyboard_pan != 0.0 {
            self.win.tree.keyboard_pan = 0.0;
            true
        } else {
            false
        }
    }

    pub(in crate::app) fn process_virtual_keyboard_request(&mut self) {
        if let Some(_show) = self.win.tree.virtual_keyboard_request.take() {
            if self.config.builtin_keyboard {
                crate::widgets::input::touch_keyboard::set_visible(_show);
                #[cfg(target_os = "android")]
                if self.keyboard_shown {
                    self.keyboard_shown = false;
                    self.composing_len = 0;
                    self.hide_keyboard_jni();
                    self.keyboard_reveal = None;
                    self.reset_keyboard_pan();
                }
                if let Some(ref window) = self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
                return;
            }
            #[cfg(target_arch = "wasm32")]
            {
                if _show {
                    let text = self.win.tree.focused_text_content.take();
                    let rect = self.focused_element_rect();
                    crate::app::web_text_agent::show(
                        text.as_deref(),
                        self.win.tree.keyboard_numeric,
                        self.win.tree.keyboard_secret,
                        rect,
                    );
                    // Когда клавиатура сожмёт viewport, поле покажется над
                    // ней: прокрутка или сдвиг содержимого (render).
                    self.arm_keyboard_reveal();
                } else {
                    crate::app::web_text_agent::hide();
                    self.keyboard_reveal = None;
                    self.reset_keyboard_pan();
                }
            }
            #[cfg(target_os = "android")]
            {
                if _show {
                    self.set_input_numeric_jni(self.win.tree.keyboard_numeric);
                    self.composing_len = 0;
                    if let Some(text) = self.win.tree.focused_text_content.take() {
                        self.set_input_text_jni(&text);
                    }
                    self.arm_keyboard_reveal();
                }
                // Показ — всегда: клавиатуру могли закрыть её же кнопкой (без
                // «назад»), флаг тогда остаётся `true`, и следующее касание
                // поля её больше не открывало.
                if _show {
                    self.keyboard_shown = true;
                    self.show_keyboard_jni();
                } else if self.keyboard_shown {
                    self.keyboard_shown = false;
                    {
                        self.hide_keyboard_jni();
                        self.keyboard_reveal = None;
                        self.reset_keyboard_pan();
                    }
                }
            }
        }
    }

    #[cfg(target_os = "android")]
    unsafe fn toggle_soft_input_jni(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
        show: bool,
    ) -> Result<(), String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM::from_raw: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach_thread: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let service_name: JObject = env
            .new_string("input_method")
            .map_err(|e| format!("new_string: {}", e))?
            .into();
        let imm = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[JValue::Object(&service_name)],
            )
            .map_err(|e| format!("getSystemService: {}", e))?
            .l()
            .map_err(|e| format!("getSystemService cast: {}", e))?;

        if show {
            env.call_method(
                &imm,
                "toggleSoftInput",
                "(II)V",
                &[JValue::Int(2), JValue::Int(0)],
            )
            .map_err(|e| format!("toggleSoftInput(show): {}", e))?;
        } else {
            let window = env
                .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
                .map_err(|e| format!("getWindow: {}", e))?
                .l()
                .map_err(|e| format!("getWindow cast: {}", e))?;
            let decor_view = env
                .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
                .map_err(|e| format!("getDecorView: {}", e))?
                .l()
                .map_err(|e| format!("getDecorView cast: {}", e))?;
            let token = env
                .call_method(&decor_view, "getWindowToken", "()Landroid/os/IBinder;", &[])
                .map_err(|e| format!("getWindowToken: {}", e))?
                .l()
                .map_err(|e| format!("getWindowToken cast: {}", e))?;
            env.call_method(
                &imm,
                "hideSoftInputFromWindow",
                "(Landroid/os/IBinder;I)Z",
                &[JValue::Object(&token), JValue::Int(0)],
            )
            .map_err(|e| format!("hideSoftInputFromWindow: {}", e))?;
        }

        std::mem::forget(vm);
        Ok(())
    }

    #[cfg(target_os = "android")]
    pub(in crate::app) fn query_keyboard_height(&self) -> f32 {
        let Some(ref android_app) = self.android_app else {
            return 0.0;
        };
        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();
        let sf = self.win.scale_factor as f32;

        match unsafe { Self::get_keyboard_height_jni(vm_ptr, activity_ptr, sf) } {
            Ok(h) => h,
            Err(e) => {
                log::warn!("query_keyboard_height failed: {}", e);
                0.0
            }
        }
    }

    #[cfg(target_os = "android")]
    unsafe fn get_keyboard_height_jni(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
        scale_factor: f32,
    ) -> Result<f32, String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM::from_raw: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach_thread: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let window = env
            .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
            .map_err(|e| format!("getWindow: {}", e))?
            .l()
            .map_err(|e| format!("getWindow cast: {}", e))?;

        let decor_view = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
            .map_err(|e| format!("getDecorView: {}", e))?
            .l()
            .map_err(|e| format!("getDecorView cast: {}", e))?;

        let root_height = env
            .call_method(&decor_view, "getHeight", "()I", &[])
            .map_err(|e| format!("getHeight: {}", e))?
            .i()
            .map_err(|e| format!("getHeight cast: {}", e))?;

        let rect_class = env
            .find_class("android/graphics/Rect")
            .map_err(|e| format!("find Rect class: {}", e))?;
        let rect = env
            .new_object(&rect_class, "()V", &[])
            .map_err(|e| format!("new Rect: {}", e))?;

        env.call_method(
            &decor_view,
            "getWindowVisibleDisplayFrame",
            "(Landroid/graphics/Rect;)V",
            &[JValue::Object(&rect)],
        )
        .map_err(|e| format!("getWindowVisibleDisplayFrame: {}", e))?;

        let visible_bottom = env
            .get_field(&rect, "bottom", "I")
            .map_err(|e| format!("get rect.bottom: {}", e))?
            .i()
            .map_err(|e| format!("rect.bottom cast: {}", e))?;

        let keyboard_px = (root_height - visible_bottom).max(0);
        let keyboard_dp = keyboard_px as f32 / scale_factor;

        std::mem::forget(vm);
        Ok(keyboard_dp)
    }

    #[cfg(target_os = "android")]
    pub(super) fn set_status_bar_light_icons(&self, light_icons: bool) {
        // Приложение задало панели само (`platform::set_system_bars`) —
        // тема значки не переключает.
        if crate::platform::system_bars().is_some() {
            return;
        }
        let Some(ref android_app) = self.android_app else {
            return;
        };
        let vm_ptr = android_app.vm_as_ptr();
        let activity_ptr = android_app.activity_as_ptr();
        if let Err(e) =
            unsafe { Self::set_status_bar_appearance_jni(vm_ptr, activity_ptr, light_icons) }
        {
            log::warn!("Failed to set status bar appearance: {}", e);
        }
    }

    #[cfg(target_os = "android")]
    unsafe fn set_status_bar_appearance_jni(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
        light_icons: bool,
    ) -> Result<(), String> {
        use jni::objects::{JObject, JValue};

        let vm = jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM)
            .map_err(|e| format!("JavaVM::from_raw: {}", e))?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|e| format!("attach_thread: {}", e))?;

        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);

        let window = env
            .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
            .map_err(|e| format!("getWindow: {}", e))?
            .l()
            .map_err(|e| format!("getWindow cast: {}", e))?;

        let controller = env
            .call_method(
                &window,
                "getInsetsController",
                "()Landroid/view/WindowInsetsController;",
                &[],
            )
            .map_err(|e| format!("getInsetsController: {}", e))?
            .l()
            .map_err(|e| format!("getInsetsController cast: {}", e))?;

        if controller.is_null() {
            return Err("InsetsController is null".to_string());
        }

        let appearance_flag: i32 = 0x00000008;
        let appearance = if light_icons { 0 } else { appearance_flag };
        env.call_method(
            &controller,
            "setSystemBarsAppearance",
            "(II)V",
            &[JValue::Int(appearance), JValue::Int(appearance_flag)],
        )
        .map_err(|e| format!("setSystemBarsAppearance: {}", e))?;

        std::mem::forget(vm);
        Ok(())
    }
}
