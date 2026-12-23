use super::handler::AppHandler;
use super::input_mapping::{map_key_code, map_mouse_button};
use super::user_event::SynGuiUserEvent;
use crate::core::Point;
use crate::input::{DragData, Event, Modifiers};
use web_time::Instant;

impl winit::application::ApplicationHandler<SynGuiUserEvent> for AppHandler {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        #[cfg(target_arch = "wasm32")]
        web_sys::console::log_1(&"[syngui] resumed() called".into());

        if self.win.window.is_none() {
            if self.config.start_hidden && !self.started_hidden {
                // Первый resumed резидентной программы: окна нет, пока его не
                // попросят (show_main_window / второй экземпляр).
                self.started_hidden = true;
                self.main_window_visible = false;
                return;
            }
            if self.config.start_hidden && !self.main_window_visible && !self.pending_show {
                return;
            }
            self.init(event_loop);
        } else {
            #[cfg(target_os = "android")]
            {
                self.recreate_surface();
            }
            // iOS: слой Metal переживает уход в фон (новая поверхность добавила бы
            // второй CAMetalLayer) — в suspended только запрещён рендер (GPU-работа
            // из фона на iOS запрещена), здесь он снова разрешается.
            #[cfg(target_os = "ios")]
            if self.gpu.is_some() {
                self.win.surface_valid = true;
                self.win.last_frame_sig = None;
            }
            #[cfg(target_os = "ios")]
            self.refresh_system_appearance();
        }
        #[cfg(target_os = "android")]
        {
            let was_suspended = self.android_suspended;
            self.android_suspended = false;
            event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait);
            if was_suspended {
                self.dispatch_lifecycle(Event::AppResumed);
            }
        }
        if let Some(window) = &self.win.window {
            crate::perf::redraw_from(file!(), line!());
            window.request_redraw();
        }
    }

    fn suspended(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        self.dispatch_lifecycle(Event::AppSuspended);
        self.drop_surface();
        // Android: в suspended winit игнорирует wake-up'ы EventLoopProxy, и
        // run_on_main_thread-колбэки (фоновые тики плеера, команды медиа-сессии)
        // зависали бы до resume. Медленный пульс по таймауту дренирует их.
        #[cfg(target_os = "android")]
        {
            self.android_suspended = true;
            _event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                std::time::Instant::now() + std::time::Duration::from_millis(1000),
            ));
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        if let winit::event::WindowEvent::Moved(pos) = &event {
            self.handle_window_moved(window_id, pos.x, pos.y);
        }

        // Событие дополнительного окна — тем же кодом, что у главного, с ним
        // в активном слоте.
        if self.win.winit_id() != Some(window_id) {
            if self.secondary_windows.contains_key(&window_id) {
                self.with_window(window_id, |this| {
                    this.handle_window_event(event_loop, window_id, event)
                });
            }
            return;
        }
        self.handle_window_event(event_loop, window_id, event);
    }

    /// Сырые смещения мыши (relative-pointer на Wayland) — сразу обработчику
    /// `signal::on_raw_motion`, пока указатель заперт.
    fn device_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta } = event {
            crate::signal::dispatch_raw_motion(delta.0, delta.1);
        }
    }

    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        // Заявки окон, не дошедшие user-event'ом (цикл ещё не был запущен).
        self.process_window_commands(event_loop);
        self.for_each_window(|this| this.apply_custom_cursor(event_loop));
        // Android: winit 0.30 не передаёт APP_CMD_DESTROY приложению (TODO в
        // platform_impl/android), и после уничтожения GameActivity (смахнули из
        // недавних, система закрыла) цикл крутился вхолостую. Новая активность в том
        // же процессе свой цикл поднять не может (winit запрещает второй EventLoop) —
        // окно без фокуса, ANR. Признак уничтожения — у android_app обнулён указатель
        // glue, и internal_data_path() отдаёт None; тогда процесс завершается, и
        // система запускает приложение заново в новом процессе.
        #[cfg(target_os = "android")]
        if let Some(app) = &self.android_app {
            if app.internal_data_path().is_none() {
                log::warn!("syngui: GameActivity уничтожена — завершаем процесс, чтобы следующий запуск начался с чистого цикла");
                self.dispatch_lifecycle(Event::AppSuspended);
                // `_exit`, а не `process::exit`: деструкторы глобальных объектов
                // освобождают JNI-ссылки не из того потока — с CheckJNI
                // (отлаживаемый APK) это аварийная остановка, процесс висел
                // с чёрным экраном до ANR.
                unsafe { libc::_exit(0) };
            }
        }
        if self.pending_show && self.win.window.is_none() {
            self.pending_show = false;
            self.init(event_loop);
            self.main_window_visible = true;
            super::MAIN_WINDOW_VISIBLE.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(window) = self.win.window.as_ref() {
                window.focus();
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }

        self.for_each_window(|this| {
            this.poll_touch();
            // Запросы окна с клавиатуры (горячая клавиша → `close_window`),
            // таймеров и эффектов — не только с мыши и пальца.
            this.process_window_requests(event_loop);
        });
        self.update();
        self.run_stalled_effects();
        #[cfg(target_arch = "wasm32")]
        if let Some(window) = &self.win.window {
            crate::perf::redraw_from(file!(), line!());
            window.request_redraw();
        }
        // Отложенное пробуждение из update(): продолжение анимации в окне
        // frame-limit'а или пульс Android-моста ввода. Цикл проснётся по
        // таймеру и снова вызовет update() — без лишнего рендера.
        // ControlFlow у winit персистентен, поэтому без запроса возвращаем
        // Wait — иначе истёкший WaitUntil будил бы цикл вхолостую.
        // Android: клавиатуру прячут и мимо программы (кнопка «Назад»,
        // жест) — событий нет, высота опрашивается только в кадре, и
        // раскладка оставалась ужатой над пропавшей клавиатурой. Пока она
        // открыта — сверка высоты пульсом, изменилась — кадр.
        #[cfg(target_os = "android")]
        if self.keyboard_height > 0.0 && !self.android_suspended {
            if (self.query_keyboard_height() - self.keyboard_height).abs() > 1.0 {
                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
            let pulse = std::time::Duration::from_millis(150);
            self.wakeup_after = Some(self.wakeup_after.map_or(pulse, |d| d.min(pulse)));
        }
        #[cfg(not(target_arch = "wasm32"))]
        match self.wakeup_after.take() {
            Some(delay) => {
                event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                    std::time::Instant::now() + delay,
                ));
            }
            None => {
                event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait);
            }
        }
        // Android-фон: продлеваем пульс, пока не возобновимся (см. suspended()).
        #[cfg(target_os = "android")]
        if self.android_suspended {
            event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                std::time::Instant::now() + std::time::Duration::from_millis(1000),
            ));
        }
    }

    fn user_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        event: SynGuiUserEvent,
    ) {
        match event {
            SynGuiUserEvent::TrayShow | SynGuiUserEvent::Activate => {
                self.show_main_window();
            }
            SynGuiUserEvent::TrayHide => {
                self.hide_main_window();
            }
            SynGuiUserEvent::TrayToggle => {
                self.toggle_main_window_visibility();
            }
            SynGuiUserEvent::TrayExit => {
                if !self.close_allowed() {
                    self.show_main_window();
                    return;
                }
                self.exit_app(event_loop);
            }
            SynGuiUserEvent::MenuItem(id) => {
                log::debug!("[syngui] tray menu item: {id}");
            }
            #[cfg(feature = "accessibility")]
            SynGuiUserEvent::A11yActivated => {
                self.win.a11y_tree.set_accesskit_active(true);
                self.win.a11y_dirty = true;
                self.request_redraw();
            }
            #[cfg(feature = "accessibility")]
            SynGuiUserEvent::A11yDeactivated => {
                self.win.a11y_tree.set_accesskit_active(false);
            }
            #[cfg(feature = "accessibility")]
            SynGuiUserEvent::A11yAction(req) => {
                self.handle_a11y_action(req);
            }
            #[cfg(target_arch = "wasm32")]
            SynGuiUserEvent::WebBack => {
                let handled = self
                    .win
                    .root_id
                    .map(|root_id| {
                        self.win
                            .tree
                            .handle_event(root_id, &Event::BackPressed)
                            .is_handled()
                    })
                    .unwrap_or(false);
                if handled {
                    super::web_history::arm();
                    if let Some(ref window) = self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                } else {
                    super::web_history::leave();
                }
            }
            SynGuiUserEvent::WindowCommands => {
                self.process_window_commands(event_loop);
            }
            SynGuiUserEvent::MainThreadWake => {
                // Очередь run_on_main_thread: дренируем прямо здесь — рендера
                // (и его дренажа) в фоне может не быть вовсе.
                crate::async_runtime::poll_main_thread_callbacks();
                if crate::signal::QUIT_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
                    event_loop.exit();
                    return;
                }
                if let Some((w, h)) = crate::window::take_pending_size() {
                    // Wayland применяет размер сразу и не присылает Resized —
                    // перестраиваем поверхность и раскладку сами.
                    let applied = self
                        .win
                        .window
                        .as_ref()
                        .and_then(|win| win.request_inner_size(w, h).map(|s| (win.id(), s)));
                    if let Some((id, size)) = applied {
                        self.window_event(event_loop, id, winit::event::WindowEvent::Resized(size));
                    }
                }
            }
            #[cfg(feature = "wayland-dnd")]
            SynGuiUserEvent::WaylandDnd(ev) => {
                self.handle_wayland_dnd(ev);
            }
            #[cfg(all(feature = "pen", target_os = "linux"))]
            SynGuiUserEvent::Pen(frame) => {
                self.handle_pen_frame(event_loop, frame);
            }
        }
    }
}

impl AppHandler {
    /// Событие активного окна (главного или дополнительного — см.
    /// [`AppHandler::with_window`]).
    fn handle_window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        // Android: «назад» идёт своим путём, номер окна не нужен.
        #[cfg(target_os = "android")]
        let _ = window_id;
        #[cfg(feature = "accessibility")]
        {
            if let (Some(ref mut ak_adapter), Some(ref window)) =
                (&mut self.win.accesskit_adapter, &self.win.window)
            {
                ak_adapter.process_event(window.winit_window(), &event);
            }
        }

        match event {
            winit::event::WindowEvent::CloseRequested => {
                #[cfg(target_os = "android")]
                {
                    let _ = &event_loop;
                    // Единая обработка «назад» (клавиатура → виджеты →
                    // сворачивание), см. dispatch_back.
                    self.dispatch_back();
                }
                #[cfg(not(target_os = "android"))]
                if self.win.is_main() {
                    self.close_main_window(event_loop);
                } else {
                    self.request_close_current(true);
                }
            }
            winit::event::WindowEvent::Resized(physical_size) => {
                // Новая поверхность — последний кадр на ней не показан.
                self.win.last_frame_sig = None;
                if physical_size.width == 0 || physical_size.height == 0 {
                    return;
                }

                self.sync_window_flags();

                self.win.width = physical_size.width;
                self.win.height = physical_size.height;
                self.apply_design_scale();

                // Поворот экрана, скрытие системных панелей и переход в
                // многооконный режим меняют безопасную область — на Android
                // её приходится спрашивать заново (см. update_safe_area).
                #[cfg(any(target_os = "android", target_os = "ios"))]
                self.update_safe_area();

                if let (Some(gpu), Some(surface)) = (self.gpu.as_ref(), self.win.surface.as_mut()) {
                    if surface.surface_config.width != physical_size.width
                        || surface.surface_config.height != physical_size.height
                    {
                        surface.surface_config.width = physical_size.width;
                        surface.surface_config.height = physical_size.height;
                        surface
                            .surface
                            .configure(&gpu.device, &surface.surface_config);
                        crate::gpu::renderer::reset_suboptimal_reconfigure_budget();
                    }
                }

                if let Some(renderer) = self.win.renderer.as_mut() {
                    let logical_w = (physical_size.width as f64 / self.win.scale_factor) as u32;
                    let logical_h = (physical_size.height as f64 / self.win.scale_factor) as u32;
                    if let Some(gpu) = self.gpu.as_ref() {
                        renderer.resize(
                            &gpu.device,
                            self.win.width,
                            self.win.height,
                            logical_w,
                            logical_h,
                        );
                    }
                }

                if let Some(root_id) = self.win.root_id {
                    let logical_w = (physical_size.width as f64 / self.win.scale_factor) as f32;
                    let logical_h = (physical_size.height as f64 / self.win.scale_factor) as f32;
                    let safe = self.layout_insets();
                    let layout_h = (logical_h - safe.top - safe.bottom).max(0.0);
                    let layout_w = logical_w - safe.left - safe.right;
                    self.win.tree.root_offset =
                        crate::core::Point::new(safe.left, safe.top - self.win.tree.keyboard_pan);
                    crate::viewport::publish(crate::core::Size::new(layout_w, layout_h));
                    crate::viewport::publish_origin(self.win.tree.root_offset);
                    let constraints = crate::layout::Constraints::new(0.0, layout_w, 0.0, layout_h);
                    self.win.tree.layout(root_id, constraints);
                    self.win.a11y_dirty = true;
                }

                if self.win.is_main() && crate::signal::pointer_locked() {
                    crate::signal::reapply_pointer_lock();
                }

                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
            winit::event::WindowEvent::Focused(focused) => {
                if self.win.is_main() {
                    if focused {
                        if crate::signal::pointer_locked() {
                            crate::signal::reapply_pointer_lock();
                        }
                    } else {
                        crate::signal::release_input_capture();
                    }
                }
                // отпускания клавиш вне окна не придут — досылаем KeyUp нажатых (Alt после Alt+Tab и т. п.)
                if !focused && !self.held_keys.is_empty() {
                    let held = std::mem::take(&mut self.held_keys);
                    if let Some(root_id) = self.win.root_id {
                        for (key, sc) in held.into_iter().rev() {
                            crate::input::set_current_scancode(sc);
                            self.win.tree.handle_event(root_id, &Event::KeyUp(key));
                        }
                        crate::input::set_current_scancode(None);
                    }
                }
                // отпускание Shift вне окна не придёт
                if !focused && self.held_shift != 0 {
                    self.held_shift = 0;
                    self.modifiers.shift = self.xkb_shift;
                    self.win.tree.modifiers = self.modifiers;
                    crate::input::set_current_modifiers(self.modifiers);
                }
                self.sync_window_flags();
            }
            winit::event::WindowEvent::ThemeChanged(theme) => {
                self.handle_theme_changed(theme);
            }
            winit::event::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // Новая поверхность — последний кадр на ней не показан.
                self.win.last_frame_sig = None;
                self.win.system_scale_factor = scale_factor;
                if self.win.is_main() {
                    crate::scale::set_system_scale(scale_factor as f32);
                    self.apply_design_scale();
                }
                // Пользовательский масштаб множится поверх системного DPI.
                let effective = self.effective_scale_factor();
                self.win.scale_factor = effective;

                if let Some(renderer) = self.win.renderer.as_mut() {
                    let logical_w = (self.win.width as f64 / effective) as u32;
                    let logical_h = (self.win.height as f64 / effective) as u32;
                    if let Some(gpu) = self.gpu.as_ref() {
                        renderer.resize(
                            &gpu.device,
                            self.win.width,
                            self.win.height,
                            logical_w,
                            logical_h,
                        );
                    }
                    if let Ok(mut atlas) = renderer.font_atlas.lock() {
                        atlas.set_scale_factor(effective as f32);
                    }
                    self.win
                        .tree
                        .mark_all_dirty(crate::widget::DirtyFlags::LAYOUT);
                }

                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
            winit::event::WindowEvent::CursorEntered { .. } => {
                if self.win.is_main() && crate::signal::pointer_locked() {
                    crate::signal::sync_pointer_lock_on_enter();
                }
            }
            winit::event::WindowEvent::CursorLeft { .. } => {
                if self.win.is_main() && crate::signal::pointer_locked() {
                    crate::signal::mark_pointer_lock_stale();
                }
                #[cfg(feature = "wayland-dnd")]
                if self.win.os_drag || self.try_os_drag() {
                    return;
                }
                // Во время перетаскивания (кнопка зажата, есть захватчик)
                // уход курсора за окно — не «мышь ушла»: координаты (−1, −1)
                // захватчик принял бы за движение и, например, прокрутил бы
                // список в начало. Отпускание придёт обычным MouseInput.
                if self.win.tree.mouse_captor.is_some() {
                    return;
                }
                if let Some(root_id) = self.win.root_id {
                    let off_screen = Event::MouseMove(Point::new(-1.0, -1.0));
                    let _ = self.win.tree.handle_event(root_id, &off_screen);
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }
            winit::event::WindowEvent::CursorMoved { position, .. } => {
                let sf = self.win.scale_factor as f32;
                self.win.cursor_position =
                    Point::new(position.x as f32 / sf, position.y as f32 / sf);

                if self.devtools_handle_cursor_moved() {
                    return;
                }

                // При зажатой кнопке композитор держит фокус на окне и шлёт координаты
                // за его краем — перенос файлов за край уходит в перетаскивание Wayland.
                #[cfg(feature = "wayland-dnd")]
                if self.win.tree.drag_state.is_some() {
                    let outside = self.win.window.as_ref().is_some_and(|w| {
                        let size = w.winit_window().inner_size();
                        position.x < 0.0
                            || position.y < 0.0
                            || position.x >= size.width as f64
                            || position.y >= size.height as f64
                    });
                    if outside && self.try_os_drag() {
                        return;
                    }
                }

                let event = Event::MouseMove(self.win.cursor_position);
                if let Some(root_id) = self.win.root_id {
                    crate::perf::incr(crate::perf::Counter::MmDispatch);
                    let _mm_t = web_time::Instant::now();
                    let result = self.win.tree.handle_event(root_id, &event);
                    crate::perf::add_time(
                        crate::perf::TimeKind::MouseMoveHandleEvent,
                        _mm_t.elapsed(),
                    );
                    if result.is_handled() {
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }

                    if self.win.tree.drag_state.is_some() {
                        let pos = self.win.cursor_position;
                        if let Some(ref mut drag) = self.win.tree.drag_state {
                            drag.current_pos = pos;
                        }
                        let data = self.win.tree.drag_state.as_ref().unwrap().data.clone();
                        let drag_move = Event::DragMove {
                            position: pos,
                            data,
                        };
                        crate::widgets::overlay::drop_area::HIDE_GHOST.store(false, std::sync::atomic::Ordering::Relaxed);
                        let accepting = self.win.tree.dispatch_drag_event(&drag_move).is_handled();
                        if let Some(ref mut drag) = self.win.tree.drag_state {
                            drag.accepting = accepting;
                        }
                        // Перенос файлов — сразу перетаскиванием Wayland: тогда
                        // его ведёт композитор над любыми окнами и слоями, даже
                        // лежащими поверх этого окна (до сих пор он начинался,
                        // только когда курсор выходил за окно).
                        #[cfg(feature = "wayland-dnd")]
                        if !self.win.os_drag && self.try_os_drag() {
                            return;
                        }
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }

                    self.update_cursor();
                }
            }
            winit::event::WindowEvent::MouseInput { state, button, .. } => {
                let pos = self.win.cursor_position;
                let is_press = state == winit::event::ElementState::Pressed;
                if is_press {
                    self.win.focus_visible = false;
                }

                if self.devtools_handle_mouse_input(is_press, button) {
                    return;
                }

                if is_press {
                    crate::input::set_last_press(pos);
                    self.update_focus_from_click(pos);
                }

                if !is_press && self.win.tree.drag_state.is_some() {
                    if let Some(root_id) = self.win.root_id {
                        self.win.tree.end_drag(root_id, pos, false);
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }
                } else {
                    let mapped_button = map_mouse_button(button);

                    if is_press {
                        // двойной — только два левых подряд: правый щелчок
                        // сразу после левого должен открыть меню, а не стать DoubleClick
                        let left = mapped_button == crate::input::MouseButton::Left;
                        let is_double = if let (true, Some(last_time), Some(last_pos)) =
                            (left, self.win.last_click_time, self.win.last_click_pos)
                        {
                            let elapsed = Instant::now().duration_since(last_time);
                            let dx = pos.x - last_pos.x;
                            let dy = pos.y - last_pos.y;
                            let dist = (dx * dx + dy * dy).sqrt();
                            elapsed < self.double_click_interval && dist < 4.0
                        } else {
                            false
                        };

                        if is_double {
                            let dbl_event = Event::DoubleClick {
                                button: mapped_button,
                                position: pos,
                            };
                            if let Some(root_id) = self.win.root_id {
                                self.win.tree.handle_event(root_id, &dbl_event);
                            }
                            self.win.last_click_time = None;
                            self.win.last_click_pos = None;
                            if let Some(window) = &self.win.window {
                                crate::perf::redraw_from(file!(), line!());
                                window.request_redraw();
                            }
                        } else {
                            self.win.last_click_time = left.then(Instant::now);
                            self.win.last_click_pos = left.then_some(pos);
                            let event = Event::MouseDown {
                                button: mapped_button,
                                position: pos,
                            };
                            if let Some(root_id) = self.win.root_id {
                                let result = self.win.tree.handle_event(root_id, &event);
                                self.devtools_log_event(
                                    &format!("MouseDown({:?})", mapped_button),
                                    &result,
                                );
                                let _ = result;
                                if let Some(window) = &self.win.window {
                                    crate::perf::redraw_from(file!(), line!());
                                    window.request_redraw();
                                }
                            }
                        }
                    } else {
                        let event = Event::MouseUp {
                            button: mapped_button,
                            position: pos,
                        };
                        if let Some(root_id) = self.win.root_id {
                            let result = self.win.tree.handle_event(root_id, &event);
                            self.devtools_log_event(
                                &format!("MouseUp({:?})", mapped_button),
                                &result,
                            );
                            if result.is_handled() {
                                if let Some(window) = &self.win.window {
                                    crate::perf::redraw_from(file!(), line!());
                                    window.request_redraw();
                                }
                            }
                        }
                    }
                }

                self.process_virtual_keyboard_request();
                self.process_window_requests(event_loop);
            }
            winit::event::WindowEvent::MouseWheel { delta, .. } => {
                let (mut scroll_delta, mut scroll_delta_x) = match delta {
                    winit::event::MouseScrollDelta::LineDelta(x, y) => (y * 40.0, x * 40.0),
                    winit::event::MouseScrollDelta::PixelDelta(pos) => (pos.y as f32, pos.x as f32),
                };
                // Shift + колесо — горизонтальная прокрутка, как в браузерах:
                // у обычной мыши второй оси нет.
                if self.modifiers.shift && scroll_delta_x == 0.0 {
                    scroll_delta_x = scroll_delta;
                    scroll_delta = 0.0;
                }

                if self.devtools_handle_mouse_wheel(scroll_delta) {
                    return;
                }

                let event = Event::MouseWheel {
                    delta: scroll_delta,
                    delta_x: scroll_delta_x,
                    position: self.win.cursor_position,
                };
                if let Some(root_id) = self.win.root_id {
                    let result = self.win.tree.handle_event(root_id, &event);
                    if result.is_handled() {
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }
                }
            }
            winit::event::WindowEvent::ModifiersChanged(mods) => {
                self.xkb_shift = mods.state().shift_key();
                self.modifiers = Modifiers {
                    shift: self.xkb_shift || self.held_shift != 0,
                    ctrl: mods.state().control_key(),
                    alt: mods.state().alt_key(),
                    meta: mods.state().super_key(),
                };
                self.win.tree.modifiers = self.modifiers;
                crate::input::set_current_modifiers(self.modifiers);
            }
            winit::event::WindowEvent::KeyboardInput { event, .. } => {
                use winit::keyboard::PhysicalKey;

                let shift_bit = match event.physical_key {
                    PhysicalKey::Code(winit::keyboard::KeyCode::ShiftLeft) => 1,
                    PhysicalKey::Code(winit::keyboard::KeyCode::ShiftRight) => 2,
                    _ => 0,
                };
                if shift_bit != 0 {
                    if event.state == winit::event::ElementState::Pressed {
                        self.held_shift |= shift_bit;
                    } else {
                        self.held_shift &= !shift_bit;
                    }
                    self.modifiers.shift = self.xkb_shift || self.held_shift != 0;
                    self.win.tree.modifiers = self.modifiers;
                    crate::input::set_current_modifiers(self.modifiers);
                }

                #[cfg(target_os = "android")]
                {
                    // «Назад»: без OnBackInvokedDispatcher (Android < 13 или
                    // enableOnBackInvokedCallback=false) жест приходит
                    // legacy-путём KEYCODE_BACK → BrowserBack.
                    if let winit::keyboard::Key::Named(winit::keyboard::NamedKey::BrowserBack) =
                        &event.logical_key
                    {
                        if event.state == winit::event::ElementState::Pressed {
                            self.dispatch_back();
                        }
                        return;
                    }
                    // Пока открыта экранная клавиатура, текст и Enter/Backspace
                    // идут через IME-канал (handler/android.rs) — аппаратные
                    // клавиши тут не дублируем. Без клавиатуры D-pad пульта,
                    // медиа-кнопки и внешняя клавиатура доходят до виджетов
                    // обычным путём KeyDown/KeyUp ниже (текст — CharInput —
                    // на Android не синтезируется).
                    if self.keyboard_shown {
                        return;
                    }
                }

                if event.state == winit::event::ElementState::Pressed {
                    if let winit::keyboard::Key::Named(winit::keyboard::NamedKey::BrowserBack) =
                        &event.logical_key
                    {
                        let back_event = Event::BackPressed;
                        if let Some(root_id) = self.win.root_id {
                            let result = self.win.tree.handle_event(root_id, &back_event);
                            // Необработанный «назад» закрывает приложение только
                            // на Android (как системная кнопка). На Linux это
                            // клавиша XF86Back — её шлёт и жест «назад» телефона
                            // (synshell), — выход на корневом экране был бы
                            // сюрпризом.
                            #[cfg(target_os = "android")]
                            if !result.is_handled() {
                                event_loop.exit();
                            }
                            // Телефон (synshell): необработанный «назад» — подсказка, второй подряд
                            // закрывает окно, как кнопка закрытия (back_exit.rs).
                            #[cfg(not(target_os = "android"))]
                            {
                                let _ = &event_loop;
                                if result.is_handled() {
                                    super::back_exit::reset();
                                } else if super::back_exit::enabled() {
                                    if super::back_exit::press() {
                                        self.handle_window_event(
                                            event_loop,
                                            window_id,
                                            winit::event::WindowEvent::CloseRequested,
                                        );
                                        return;
                                    }
                                    if let Some(window) = &self.win.window {
                                        crate::perf::redraw_from(file!(), line!());
                                        window.request_redraw();
                                    }
                                }
                            }
                        }
                        return;
                    }
                }

                // В браузере сюда F11 попадает, только если приложение её
                // перехватило (`AppBuilder::capture_function_keys`); иначе
                // клавишу обрабатывает сам браузер.
                let grabbed = crate::input::keyboard_grab();
                #[cfg(not(target_os = "android"))]
                if event.state == winit::event::ElementState::Pressed && !grabbed {
                    if let PhysicalKey::Code(winit::keyboard::KeyCode::F11) = event.physical_key {
                        if let Some(window) = &self.win.window {
                            let win = window.winit_window();
                            let is_fs = win.fullscreen().is_some();
                            win.set_fullscreen(if is_fs {
                                None
                            } else {
                                Some(winit::window::Fullscreen::Borderless(None))
                            });
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                        return;
                    }
                }

                // F12 забирает фокусный элемент, если просит (редактор кода —
                // переход к определению); иначе — инструменты разработчика.
                let focused_wants_f12 = self
                    .win
                    .tree
                    .focused_element
                    .and_then(|id| self.win.tree.get(id))
                    .is_some_and(|el| el.wants_key(crate::input::Key::F12));
                if event.state == winit::event::ElementState::Pressed
                    && !grabbed
                    && !focused_wants_f12
                {
                    if let PhysicalKey::Code(winit::keyboard::KeyCode::F12) = event.physical_key {
                        if let Some(ref mut devtools) = self.win.devtools {
                            let was_enabled = devtools.is_enabled();
                            devtools.toggle();
                            if !was_enabled
                                && devtools.is_enabled()
                                && devtools.expanded_nodes_count() == 0
                            {
                                devtools.auto_expand(&self.win.tree, 4);
                            }
                        } else {
                            let mut dt = crate::devtools::DevTools::new();
                            dt.toggle();
                            dt.auto_expand(&self.win.tree, 4);
                            self.win.devtools = Some(dt);
                        }
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                        return;
                    }
                    if self.modifiers.ctrl && self.modifiers.alt {
                        if let PhysicalKey::Code(winit::keyboard::KeyCode::KeyC) =
                            event.physical_key
                        {
                            if let Some(ref mut devtools) = self.win.devtools {
                                if devtools.is_enabled() {
                                    devtools.toggle_picking();
                                    if let Some(window) = &self.win.window {
                                        crate::perf::redraw_from(file!(), line!());
                                        window.request_redraw();
                                    }
                                    return;
                                }
                            }
                        }
                    }
                }

                if event.state == winit::event::ElementState::Pressed && !grabbed {
                    if let PhysicalKey::Code(winit::keyboard::KeyCode::Tab) = event.physical_key {
                        let focused_wants_tab = self
                            .win
                            .tree
                            .focused_element
                            .and_then(|id| self.win.tree.get(id))
                            .map(|el| el.wants_tab())
                            .unwrap_or(false);

                        if !focused_wants_tab {
                            let old_focus = self
                                .win
                                .focus_manager
                                .current_focus()
                                .or(self.win.tree.focused_element);
                            let new_focus = if self.modifiers.shift {
                                self.win.focus_manager.previous_focus()
                            } else {
                                self.win.focus_manager.next_focus()
                            };

                            if let Some(new_id) = new_focus {
                                if let Some(old_id) = old_focus {
                                    if old_id != new_id {
                                        self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
                                    }
                                }
                                self.win.tree.dispatch_event_to(new_id, &Event::FocusGained);
                                self.win.tree.focused_element = Some(new_id);
                                self.win.focus_visible = true;
                                self.win.tree.ensure_element_visible(new_id);
                                self.win.a11y_tree.update_focus(new_id);
                                self.win.a11y_dirty = true;
                                self.process_virtual_keyboard_request();

                                if let Some(window) = &self.win.window {
                                    crate::perf::redraw_from(file!(), line!());
                                    window.request_redraw();
                                }
                            }
                            return;
                        }
                    }
                }

                // Текст при Ctrl (кроме AltGr = Ctrl+Alt в Windows) и Cmd —
                // не набор: в русской раскладке xkb на Ctrl+Z отдаёт «я»
                // (control-преобразование только для ASCII), и буква
                // вставлялась бы перед самой отменой.
                let combo = (self.modifiers.ctrl && !self.modifiers.alt) || self.modifiers.meta;
                #[cfg(not(target_os = "android"))]
                if event.state == winit::event::ElementState::Pressed && !combo {
                    if let Some(text) = event.text {
                        for ch in text.chars() {
                            if !ch.is_control() {
                                let evt = Event::CharInput(ch);
                                if let Some(root_id) = self.win.root_id {
                                    self.win.tree.handle_event(root_id, &evt);
                                }
                            }
                        }
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }
                }

                // Физический код — основной путь; для клавиш без него (медиа-
                // кнопки пульта: перемотка) и для кодов, которых нет в `Key`,
                // берём логическое имя.
                let named = match &event.logical_key {
                    winit::keyboard::Key::Named(n) => super::input_mapping::map_named_key(n),
                    _ => None,
                };
                let key = match event.physical_key {
                    PhysicalKey::Code(code) => match map_key_code(code) {
                        crate::input::Key::Unknown(_) if named.is_some() => named.unwrap(),
                        k => k,
                    },
                    PhysicalKey::Unidentified(_) => match named {
                        Some(k) => k,
                        None => return,
                    },
                };

                let evt = match event.state {
                    winit::event::ElementState::Pressed => Event::KeyDown(key),
                    winit::event::ElementState::Released => Event::KeyUp(key),
                };

                #[cfg(any(
                    target_os = "linux",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd",
                    target_os = "dragonfly",
                    windows,
                    target_os = "macos"
                ))]
                {
                    use winit::platform::scancode::PhysicalKeyExtScancode;
                    crate::input::set_current_scancode(event.physical_key.to_scancode());
                }
                match event.state {
                    winit::event::ElementState::Pressed => {
                        if !self.held_keys.iter().any(|(k, _)| *k == key) {
                            self.held_keys.push((key, crate::input::current_scancode()));
                        }
                    }
                    winit::event::ElementState::Released => self.held_keys.retain(|(k, _)| *k != key),
                }
                if let Some(root_id) = self.win.root_id {
                    let result = self.win.tree.handle_event(root_id, &evt);
                    crate::input::set_current_scancode(None);
                    self.devtools_log_event(&format!("{:?}", evt), &result);
                    if result.is_handled() {
                        if let Some(window) = &self.win.window {
                            crate::perf::redraw_from(file!(), line!());
                            window.request_redraw();
                        }
                    }
                }
            }
            winit::event::WindowEvent::Ime(ime_event) => {
                #[cfg(target_os = "android")]
                {
                    let _ = ime_event;
                }
                #[cfg(not(target_os = "android"))]
                {
                    let event = match ime_event {
                        winit::event::Ime::Commit(text) => Event::ImeCommit(text),
                        winit::event::Ime::Preedit(text, cursor) => {
                            Event::ImePreedit { text, cursor }
                        }
                        winit::event::Ime::Enabled => Event::ImeEnabled,
                        winit::event::Ime::Disabled => Event::ImeDisabled,
                    };
                    if let Some(root_id) = self.win.root_id {
                        self.win.tree.handle_event(root_id, &event);
                    }
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }

            winit::event::WindowEvent::Touch(touch) => {
                self.win.focus_visible = false;
                let sf = self.win.scale_factor as f32;
                let position =
                    Point::new(touch.location.x as f32 / sf, touch.location.y as f32 / sf);
                let id = touch.id;
                self.win.cursor_position = position;
                // Тап, двойной тап и долгое нажатие синтезирует общий автомат
                // (`input::touch`); сырые Touch* получают все пальцы.
                if matches!(touch.phase, winit::event::TouchPhase::Ended)
                    && self.win.touch.would_tap(id)
                {
                    self.update_focus_from_click(position);
                }
                if let Some(root_id) = self.win.root_id {
                    let dispatch_drag_move = |tree: &mut crate::widget::ElementTree, pos: Point| {
                        if let Some(ref mut drag) = tree.drag_state {
                            drag.current_pos = pos;
                        }
                        if let Some(data) = tree.drag_state.as_ref().map(|d| d.data.clone()) {
                            let drag_move = Event::DragMove {
                                position: pos,
                                data,
                            };
                            crate::widgets::overlay::drop_area::HIDE_GHOST
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                            let accepting = tree.dispatch_drag_event(&drag_move).is_handled();
                            if let Some(ref mut drag) = tree.drag_state {
                                drag.accepting = accepting;
                            }
                        }
                    };
                    match touch.phase {
                        winit::event::TouchPhase::Started => {
                            let tree = &mut self.win.tree;
                            let mut dispatch = |e: &Event| tree.handle_event(root_id, e);
                            self.win.touch.down(id, position, &mut dispatch);
                        }
                        winit::event::TouchPhase::Moved => {
                            if self.win.tree.drag_state.is_some() {
                                dispatch_drag_move(&mut self.win.tree, position);
                            } else {
                                let tree = &mut self.win.tree;
                                let mut dispatch = |e: &Event| tree.handle_event(root_id, e);
                                self.win.touch.motion(id, position, &mut dispatch);
                                if self.win.tree.drag_state.is_some() {
                                    self.win.touch.cancel(&mut |_| crate::input::EventResult::Ignored);
                                    dispatch_drag_move(&mut self.win.tree, position);
                                }
                            }
                        }
                        winit::event::TouchPhase::Ended => {
                            if self.win.tree.drag_state.is_some() {
                                self.win.tree.end_drag(root_id, position, false);
                                self.win.touch.cancel(&mut |_| crate::input::EventResult::Ignored);
                            } else {
                                let tree = &mut self.win.tree;
                                let mut dispatch = |e: &Event| tree.handle_event(root_id, e);
                                self.win.touch.up(id, Some(position), &mut dispatch);
                            }
                        }
                        winit::event::TouchPhase::Cancelled => {
                            if self.win.tree.drag_state.is_some() {
                                self.win.tree.end_drag(root_id, position, true);
                            }
                            let tree = &mut self.win.tree;
                            let mut dispatch = |e: &Event| tree.handle_event(root_id, e);
                            self.win.touch.cancel(&mut dispatch);
                        }
                    }
                }

                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }

                self.process_virtual_keyboard_request();
                // Кнопки и заголовок окна (CSD) нажимают и пальцем: без этого
                // свернуть/развернуть/закрыть и перетаскивание касанием молчали.
                self.process_window_requests(event_loop);
            }

            winit::event::WindowEvent::RedrawRequested => {
                #[cfg(target_arch = "wasm32")]
                web_sys::console::log_1(
                    &format!("[syngui] RedrawRequested, gpu={}", self.gpu.is_some()).into(),
                );
                self.render();
            }

            winit::event::WindowEvent::HoveredFile(path) => {
                let data = DragData::external_file(&path);
                let pos = self.win.cursor_position;
                if self.win.root_id.is_some() {
                    self.win.tree.dispatch_drag_event(&Event::DragEnter {
                        position: pos,
                        data,
                    });
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                if self.win.root_id.is_some() {
                    self.win.tree.dispatch_drag_event(&Event::DragLeave);
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                let data = DragData::external_file(&path);
                let pos = self.win.cursor_position;
                if self.win.root_id.is_some() {
                    self.win.tree.dispatch_drag_event(&Event::Drop {
                        position: pos,
                        data,
                    });
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }

            _ => {}
        }
    }
}

impl AppHandler {
    /// Запросы окна, поставленные обработкой ввода (мышь или палец):
    /// перетаскивание и изменение размера, свернуть/развернуть, закрыть.
    fn process_window_requests(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.process_window_drag_request();
        self.process_window_control_requests();
        if self.take_window_close_request() {
            if self.win.is_main() {
                self.close_main_window(event_loop);
            } else {
                self.request_close_current(true);
            }
        }
    }
}

#[cfg(feature = "wayland-dnd")]
impl AppHandler {
    /// Перенос файлов (`text/uri-list` или файл) из окна — в перетаскивание Wayland
    /// (в другие программы, на рабочий стол); внутренний перенос отменяется.
    #[cfg(feature = "wayland-dnd")]
    fn try_os_drag(&mut self) -> bool {
        // Поток перетаскивания Wayland привязан к поверхности главного окна:
        // из дополнительного перенос идёт только внутри него.
        if !self.win.is_main() {
            return false;
        }
        let Some(data) = self.win.tree.drag_state.as_ref().map(|d| d.data.clone()) else {
            return false;
        };
        let list = if data.drag_type == "text/uri-list" {
            data.payload.clone()
        } else if data.drag_type == crate::input::DragData::TYPE_FILE {
            format!(
                "{}\r\n",
                super::wayland_dnd::uri::path_to_uri(&data.payload)
            )
        } else {
            return false;
        };
        if self.win.root_id.is_none() {
            return false;
        }
        let multi = list
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .count()
            > 1;
        if !super::wayland_dnd::start_os_drag(&list, multi, self.win.scale_factor) {
            return false;
        }
        // Перенос дерева продолжается (бросок в это же окно — внутренний),
        // призрак — значок композитора.
        self.win.os_drag = true;
        if let Some(ref mut drag) = self.win.tree.drag_state {
            drag.data.ghost = false;
        }
        if let Some(window) = &self.win.window {
            window.request_redraw();
        }
        true
    }

    /// Своё перетаскивание Wayland над своим окном: точка — переносу дерева,
    /// значок — по тому, примет ли цель.
    fn own_drag_move(&mut self, x: f32, y: f32) {
        let pos = Point::new(x, y);
        self.win.cursor_position = pos;
        let Some(data) = self.win.tree.drag_state.as_mut().map(|d| {
            d.current_pos = pos;
            d.data.clone()
        }) else {
            return;
        };
        crate::widgets::overlay::drop_area::HIDE_GHOST.store(false, std::sync::atomic::Ordering::Relaxed);
        let accepting = self
            .win
            .tree
            .dispatch_drag_event(&Event::DragMove {
                position: pos,
                data,
            })
            .is_handled();
        if let Some(ref mut drag) = self.win.tree.drag_state {
            drag.accepting = accepting;
        }
        super::wayland_dnd::set_os_drag_accepted(accepting);
        self.request_redraw();
    }

    fn handle_wayland_dnd(&mut self, ev: super::user_event::WaylandDndEvent) {
        use super::user_event::WaylandDndEvent;
        if self.win.root_id.is_none() {
            return;
        }
        if self.win.os_drag {
            let root_id = self.win.root_id.unwrap();
            match ev {
                WaylandDndEvent::Enter { x, y } | WaylandDndEvent::Motion { x, y } => {
                    self.own_drag_move(x, y)
                }
                WaylandDndEvent::Leave => {
                    self.win.tree.dispatch_drag_event(&Event::DragLeave);
                    self.request_redraw();
                }
                WaylandDndEvent::OwnDrop { x, y } => {
                    self.win.os_drag = false;
                    self.win.cursor_position = Point::new(x, y);
                    self.win.tree.end_drag(root_id, Point::new(x, y), false);
                    self.request_redraw();
                }
                WaylandDndEvent::SourceEnded => {
                    self.win.os_drag = false;
                    let pos = self.win.cursor_position;
                    self.win.tree.end_drag(root_id, pos, true);
                    self.request_redraw();
                }
                WaylandDndEvent::Drop { .. } => {}
            }
            return;
        }
        match ev {
            WaylandDndEvent::OwnDrop { .. } | WaylandDndEvent::SourceEnded => {}
            WaylandDndEvent::Enter { x, y } => {
                let data = crate::input::DragData::new(crate::input::DragData::TYPE_FILE, "", 0);
                self.win.cursor_position = Point::new(x, y);
                self.win.tree.dispatch_drag_event(&Event::DragEnter {
                    position: Point::new(x, y),
                    data,
                });
                self.request_redraw();
            }
            WaylandDndEvent::Motion { x, y } => {
                let data = crate::input::DragData::new(crate::input::DragData::TYPE_FILE, "", 0);
                self.win.cursor_position = Point::new(x, y);
                self.win.tree.dispatch_drag_event(&Event::DragMove {
                    position: Point::new(x, y),
                    data,
                });
                self.request_redraw();
            }
            WaylandDndEvent::Leave => {
                self.win.tree.dispatch_drag_event(&Event::DragLeave);
                self.request_redraw();
            }
            WaylandDndEvent::Drop { x, y, paths } => {
                self.win.cursor_position = Point::new(x, y);
                for path in paths {
                    let data = crate::input::DragData::external_file(&path);
                    self.win.tree.dispatch_drag_event(&Event::Drop {
                        position: Point::new(x, y),
                        data,
                    });
                }
                self.request_redraw();
            }
        }
    }
}

impl AppHandler {
    pub(super) fn devtools_log_event(
        &mut self,
        event_type: &str,
        result: &crate::input::EventResult,
    ) {
        if let Some(ref mut devtools) = self.win.devtools {
            if devtools.is_enabled() && !devtools.event_log_paused() {
                let result_str = match result {
                    crate::input::EventResult::Handled => "Handled",
                    crate::input::EventResult::Captured => "Captured",
                    crate::input::EventResult::Ignored => "Ignored",
                };
                devtools.log_event(crate::devtools::EventLogEntry {
                    timestamp_ms: self.app_start_time.elapsed().as_secs_f64() * 1000.0,
                    event_type: event_type.to_string(),
                    result: result_str.to_string(),
                });
            }
        }
    }

    pub(super) fn devtools_handle_cursor_moved(&mut self) -> bool {
        let surface = self.logical_surface_size();
        let cursor = self.win.cursor_position;
        let devtools = match self.win.devtools.as_mut() {
            Some(d) if d.is_enabled() => d,
            _ => return false,
        };

        devtools.update_mouse_pos(cursor);

        if devtools.is_picking() && !devtools.contains_point(cursor, surface) {
            devtools.update_picking_hover(&self.win.tree, cursor);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }

        if devtools.contains_point(cursor, surface) || devtools.is_resizing() {
            let move_event = Event::MouseMove(cursor);
            devtools.handle_mouse_event(&move_event, surface, &self.win.tree);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return true;
        }

        false
    }

    pub(super) fn devtools_handle_mouse_input(
        &mut self,
        is_press: bool,
        button: winit::event::MouseButton,
    ) -> bool {
        let surface = self.logical_surface_size();
        let pos = self.win.cursor_position;
        let devtools = match self.win.devtools.as_mut() {
            Some(d) if d.is_enabled() => d,
            _ => return false,
        };

        if is_press && devtools.is_picking() && !devtools.contains_point(pos, surface) {
            devtools.complete_pick(&self.win.tree, pos);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return true;
        }

        if devtools.contains_point(pos, surface) || devtools.is_resizing() {
            let mapped = map_mouse_button(button);
            let evt = if is_press {
                Event::MouseDown {
                    button: mapped,
                    position: pos,
                }
            } else {
                Event::MouseUp {
                    button: mapped,
                    position: pos,
                }
            };
            devtools.handle_mouse_event(&evt, surface, &self.win.tree);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return true;
        }

        false
    }

    pub(super) fn devtools_handle_mouse_wheel(&mut self, scroll_delta: f32) -> bool {
        let surface = self.logical_surface_size();
        let pos = self.win.cursor_position;
        let devtools = match self.win.devtools.as_mut() {
            Some(d) if d.is_enabled() => d,
            _ => return false,
        };

        if devtools.contains_point(pos, surface) {
            let evt = Event::MouseWheel {
                delta: scroll_delta,
                delta_x: 0.0,
                position: pos,
            };
            devtools.handle_mouse_event(&evt, surface, &self.win.tree);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
            return true;
        }

        false
    }
}

impl AppHandler {
    /// Событие жизненного цикла всем элементам дерева (EventHook::on_suspend /
    /// on_resume): рассылка по всему дереву, а не до первого Handled.
    fn dispatch_lifecycle(&mut self, event: Event) {
        self.for_each_window(|this| {
            let ids: Vec<crate::widget::ElementId> =
                this.win.tree.elements.keys().copied().collect();
            for id in ids {
                this.win.tree.dispatch_event_to(id, &event);
            }
        });
    }
}

#[cfg(feature = "accessibility")]
impl AppHandler {
    /// Действие скринридера. Узел доступности — это `ElementId` элемента
    /// (`A11yId::for_element`), так что цель находится напрямую. «Нажать» —
    /// тот же клик мышью по центру элемента, что и у зрячего пользователя:
    /// у виджетов один путь обработки, отдельной «активации» им не нужно.
    fn handle_a11y_action(&mut self, req: accesskit::ActionRequest) {
        use accesskit::{Action, ActionData};
        let id = crate::widget::ElementId(req.target_node.0);
        let Some(bounds) = self.win.tree.elements.get(&id).map(|n| n.element.bounds()) else {
            return;
        };
        let Some(root_id) = self.win.root_id else {
            return;
        };
        let center = Point::new(
            bounds.origin.x + bounds.size.width / 2.0,
            bounds.origin.y + bounds.size.height / 2.0,
        );
        match req.action {
            Action::Click => {
                let button = crate::input::MouseButton::Left;
                self.win.cursor_position = center;
                self.win
                    .tree
                    .handle_event(root_id, &Event::MouseMove(center));
                self.update_focus_from_click(center);
                self.win.tree.handle_event(
                    root_id,
                    &Event::MouseDown {
                        button,
                        position: center,
                    },
                );
                self.win.tree.handle_event(
                    root_id,
                    &Event::MouseUp {
                        button,
                        position: center,
                    },
                );
            }
            Action::Focus => {
                self.update_focus_from_click(center);
            }
            Action::ReplaceSelectedText => {
                if let Some(ActionData::Value(text)) = req.data {
                    self.update_focus_from_click(center);
                    self.win
                        .tree
                        .handle_event(root_id, &Event::ImeCommit(text.to_string()));
                }
            }
            _ => return,
        }
        self.win.a11y_dirty = true;
        self.request_redraw();
    }
}

#[cfg(all(feature = "pen", target_os = "linux"))]
impl AppHandler {
    /// `wl_proxy*` поверхности окна (для сопоставления с отсчётом пера).
    fn wayland_surface_key(window: &crate::window::Window) -> Option<usize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match window.winit_window().window_handle().ok()?.as_raw() {
            RawWindowHandle::Wayland(h) => Some(h.surface.as_ptr() as usize),
            _ => None,
        }
    }

    /// Отсчёт пера из потока tablet-v2: в дерево окна под пером (родные
    /// `Event::Pen`, а штрих, не взятый никем, — как мышь). Окно — любое:
    /// главное или дополнительное, у каждого свой автомат штриха.
    fn handle_pen_frame(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        frame: super::wayland_pen::PenFrame,
    ) {
        let key_of = |w: &Option<std::sync::Arc<crate::window::Window>>| {
            w.as_ref()
                .filter(|w| Self::wayland_surface_key(w) == Some(frame.surface))
                .map(|w| w.id())
        };
        let found = key_of(&self.win.window).or_else(|| {
            self.secondary_windows
                .values()
                .find_map(|sw| key_of(&sw.window))
        });
        let Some(id) = found else {
            log::debug!(
                "[wayland_pen] отсчёт для чужой поверхности {:#x}",
                frame.surface
            );
            return;
        };
        self.with_window(id, |this| this.handle_pen_frame_here(event_loop, id, frame));
    }

    fn handle_pen_frame_here(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        window_id: winit::window::WindowId,
        frame: super::wayland_pen::PenFrame,
    ) {
        use crate::input::{EventResult, PenOut};
        let Some(root_id) = self.win.root_id else {
            return;
        };
        // Логические пиксели поверхности → единицы дерева (с масштабом интерфейса).
        let k = (self.win.system_scale_factor / self.win.scale_factor.max(f64::EPSILON)) as f32;
        let mut sample = frame.sample;
        sample.position = Point::new(sample.position.x * k, sample.position.y * k);
        if matches!(frame.phase, crate::input::PenPhase::Down) {
            crate::input::set_last_press(sample.position);
        }
        let sf = self.win.scale_factor;
        let mut tracker = std::mem::take(&mut self.win.pen);
        let result = tracker.handle(frame.phase, sample, &mut |out| match out {
            PenOut::Pen(e) => self.win.tree.handle_event(root_id, e),
            PenOut::Mouse(e) => {
                // Запасной путь — тем же кодом, что настоящая мышь
                // (фокус, двойной щелчок, перетаскивание, CSD).
                if let Some(we) = mouse_as_winit(e, sf) {
                    self.handle_window_event(event_loop, window_id, we);
                }
                EventResult::Handled
            }
        });
        self.win.pen = tracker;
        if result.is_handled() {
            self.request_redraw();
        }
        self.process_virtual_keyboard_request();
        self.process_window_requests(event_loop);
    }
}

/// Событие мыши дерева → событие окна winit (физические пиксели).
#[cfg(all(feature = "pen", target_os = "linux"))]
fn mouse_as_winit(e: &Event, scale: f64) -> Option<winit::event::WindowEvent> {
    use winit::event::{DeviceId, ElementState, WindowEvent};
    let device_id = DeviceId::dummy();
    let button = |b: crate::input::MouseButton| match b {
        crate::input::MouseButton::Left => winit::event::MouseButton::Left,
        crate::input::MouseButton::Right => winit::event::MouseButton::Right,
        crate::input::MouseButton::Middle => winit::event::MouseButton::Middle,
        _ => winit::event::MouseButton::Left,
    };
    Some(match e {
        Event::MouseMove(p) if p.x < 0.0 && p.y < 0.0 => WindowEvent::CursorLeft { device_id },
        Event::MouseMove(p) => WindowEvent::CursorMoved {
            device_id,
            position: winit::dpi::PhysicalPosition::new(p.x as f64 * scale, p.y as f64 * scale),
        },
        Event::MouseDown { button: b, .. } => WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: button(*b),
        },
        Event::MouseUp { button: b, .. } => WindowEvent::MouseInput {
            device_id,
            state: ElementState::Released,
            button: button(*b),
        },
        _ => return None,
    })
}
