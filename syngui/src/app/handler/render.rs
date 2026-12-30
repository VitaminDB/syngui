use super::AppHandler;
use crate::a11y::FocusManager;
use crate::core::{Point, Rect, Size};
use crate::input::{CursorIcon, Event};
use crate::mss::parse_stylesheet_str;
use web_time::Instant;

/// Извлекает цвет переменной `--bg` из таблицы темы. Используется, чтобы
/// clear-color окна (а с ним полоса статус-бара и любые непокрытые области)
/// совпадал с фоном темы.
pub(in crate::app) fn parse_theme_bg(ss: &crate::mss::StyleSheet) -> Option<crate::core::Color> {
    let v = ss.get_variable("--bg")?;
    let c = v
        .as_color()
        .or_else(|| v.as_string().and_then(crate::mss::MssColor::parse))?;
    Some(crate::core::Color::from_srgb(
        c.r,
        c.g,
        c.b,
        c.a as f32 / 255.0,
    ))
}

impl AppHandler {
    pub(in crate::app) fn update_cursor(&mut self) {
        if crate::signal::pointer_locked() {
            return;
        }
        let new_cursor = self.win.tree.cursor_request.unwrap_or(CursorIcon::Default);
        if new_cursor != self.win.current_cursor {
            self.win.current_cursor = new_cursor;
            self.win.custom_cursor_applied = None;
            if !matches!(new_cursor, CursorIcon::Custom(_)) {
                if let Some(window) = &self.win.window {
                    window.set_cursor_icon(Self::map_cursor_icon(new_cursor));
                }
            }
        }
    }

    pub(in crate::app) fn apply_custom_cursor(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
    ) {
        if crate::signal::pointer_locked() {
            return;
        }
        let CursorIcon::Custom(id) = self.win.current_cursor else {
            return;
        };
        let Some(window) = &self.win.window else {
            return;
        };
        let (generation, image) = crate::input::events::custom_cursors()
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or((0, None));
        if self.win.custom_cursor_applied == Some((id, generation)) {
            return;
        }
        self.win.custom_cursor_applied = Some((id, generation));
        let Some(img) = image else {
            window.set_cursor_icon(None);
            return;
        };
        match winit::window::CustomCursor::from_rgba(
            img.rgba.clone(),
            img.width,
            img.height,
            img.hot_x.min(img.width.saturating_sub(1)),
            img.hot_y.min(img.height.saturating_sub(1)),
        ) {
            Ok(src) => {
                let c = event_loop.create_custom_cursor(src);
                let w = window.winit_window();
                w.set_cursor(winit::window::Cursor::Custom(c));
                w.set_cursor_visible(true);
            }
            Err(e) => log::warn!("свой указатель {id}: {e}"),
        }
    }

    pub(in crate::app) fn update_focus_from_click(&mut self, pos: Point) {
        let old_focus = self
            .win
            .focus_manager
            .current_focus()
            .or(self.win.tree.focused_element);

        if let Some(root_id) = self.win.root_id {
            let mut new_focus = None;
            let mut in_nonmodal_overlay = false;
            self.win.tree.refresh_overlay_bounds();
            for entry in self.win.tree.overlay_stack.iter().rev() {
                if entry.modal {
                    new_focus = self.find_text_input_at(entry.element_id, pos);
                    break;
                }
                if entry.bounds.contains(pos) {
                    let candidate = self.find_text_input_at(entry.element_id, pos);
                    if candidate.is_some() {
                        new_focus = candidate;
                    } else {
                        in_nonmodal_overlay = true;
                    }
                    break;
                }
            }
            if in_nonmodal_overlay {
                return;
            }
            if new_focus.is_none() {
                new_focus = self.find_text_input_at(root_id, pos);
            }

            if new_focus == old_focus && new_focus.is_some() {
                if self.config.builtin_keyboard {
                    self.win.tree.virtual_keyboard_request = Some(true);
                    self.process_virtual_keyboard_request();
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.win.tree.virtual_keyboard_request = Some(true);
                    self.process_virtual_keyboard_request();
                }
                return;
            }

            if new_focus.is_none()
                && old_focus.is_some()
                && self.hits_focus_preserver(root_id, pos)
            {
                return;
            }

            if let Some(old_id) = old_focus {
                if Some(old_id) != new_focus {
                    self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
                }
            }

            if let Some(element_id) = new_focus {
                if !self.win.focus_manager.set_focus(element_id) {
                    self.win
                        .focus_manager
                        .rebuild_tab_order(&self.win.tree, root_id);
                    self.win.focus_manager.set_focus(element_id);
                }
                self.win.tree.focused_element = Some(element_id);
                self.win
                    .tree
                    .dispatch_event_to(element_id, &Event::FocusGained);
                self.win.a11y_tree.update_focus(element_id);

                self.process_virtual_keyboard_request();
            } else {
                self.win.focus_manager.clear_focus();
                self.win.tree.focused_element = None;
                self.process_virtual_keyboard_request();
            }
            self.win.a11y_dirty = true;
        }
    }

    /// Autofocus (`focus_request_pending`) выставляет фокус только логически:
    /// элемент помечает себя focused, дерево — `focused_element`. Здесь этому
    /// элементу диспатчится настоящий `FocusGained` (и `FocusLost` прежнему),
    /// чтобы отработали побочные эффекты фокуса: запрос экранной клавиатуры
    /// Android, подсказка буфера обмена, a11y.
    pub(in crate::app) fn process_pending_autofocus(&mut self, root_id: crate::widget::ElementId) {
        let Some(id) = self.win.tree.pending_autofocus.take() else {
            return;
        };
        if !self.win.tree.elements.contains_key(&id) {
            return;
        }
        let old_focus = self.win.focus_manager.current_focus();
        if old_focus != Some(id) {
            if let Some(old_id) = old_focus {
                if self.win.tree.elements.contains_key(&old_id) {
                    self.win.tree.dispatch_event_to(old_id, &Event::FocusLost);
                }
            }
            if !self.win.focus_manager.set_focus(id) {
                self.win
                    .focus_manager
                    .rebuild_tab_order(&self.win.tree, root_id);
                self.win.focus_manager.set_focus(id);
            }
        }
        self.win.tree.focused_element = Some(id);
        self.win.tree.dispatch_event_to(id, &Event::FocusGained);
        self.win.a11y_tree.update_focus(id);
        self.win.a11y_dirty = true;
        self.process_virtual_keyboard_request();
    }

    /// Фокус у поля, которое скрыли (закрылась палитра, диалог, всплывающее окно),
    /// снимается: иначе экранная клавиатура оставалась на пол-экрана до первого
    /// касания, а клавиши уходили в невидимое поле.
    pub(in crate::app) fn drop_hidden_focus(&mut self) {
        let Some(id) = self.win.tree.focused_element else {
            return;
        };
        let mut cur = Some(id);
        let mut hidden = false;
        while let Some(c) = cur {
            let Some(node) = self.win.tree.elements.get(&c) else {
                hidden = true;
                break;
            };
            if !node.element.is_visible() {
                hidden = true;
                break;
            }
            cur = node.parent;
        }
        if !hidden {
            return;
        }
        if self.win.tree.elements.contains_key(&id) {
            self.win.tree.dispatch_event_to(id, &Event::FocusLost);
        }
        self.win.focus_manager.clear_focus();
        self.win.tree.focused_element = None;
        self.win.a11y_dirty = true;
        self.process_virtual_keyboard_request();
    }

    pub(in crate::app) fn find_text_input_at(
        &self,
        element_id: crate::widget::ElementId,
        pos: Point,
    ) -> Option<crate::widget::ElementId> {
        let node = self.win.tree.elements.get(&element_id)?;
        if !node.element.is_visible() {
            return None;
        }
        let is_portal = matches!(
            node.element.layout_hint(),
            crate::widget::LayoutHint::Portal { .. }
        );
        let is_passthrough = is_portal || node.element.passthrough_hit_test();
        if !is_passthrough && !node.element.hit_test(pos) {
            return None;
        }
        let child_pos = if is_portal {
            pos
        } else {
            let scroll = node.element.scroll_offset();
            let scale = node.element.event_scale();
            if scroll.x == 0.0 && scroll.y == 0.0 && (scale - 1.0).abs() < f32::EPSILON {
                pos
            } else {
                let k = scale.max(f32::EPSILON);
                Point::new((pos.x + scroll.x) / k, (pos.y + scroll.y) / k)
            }
        };
        for &child_id in node.children.iter().rev() {
            if let Some(found) = self.find_text_input_at(child_id, child_pos) {
                return Some(found);
            }
        }
        if is_passthrough && !is_portal && !node.element.hit_test(pos) {
            return None;
        }
        if let Some(info) = node.element.accessibility_info() {
            if matches!(
                info.role,
                crate::a11y::Role::TextField
                    | crate::a11y::Role::ComboBox
                    | crate::a11y::Role::Terminal
            ) && !info.state.disabled
                && node.element.text_input_hit(pos)
            {
                return Some(element_id);
            }
        }
        if node.element.keyboard_focus_hit(pos) {
            return Some(element_id);
        }
        None
    }

    pub(in crate::app) fn hits_focus_preserver(
        &self,
        element_id: crate::widget::ElementId,
        pos: Point,
    ) -> bool {
        let Some(node) = self.win.tree.elements.get(&element_id) else {
            return false;
        };
        if !node.element.is_visible() {
            return false;
        }
        let is_portal = matches!(
            node.element.layout_hint(),
            crate::widget::LayoutHint::Portal { .. }
        );
        let is_passthrough = is_portal || node.element.passthrough_hit_test();
        if !is_passthrough && !node.element.hit_test(pos) {
            return false;
        }
        if node.element.preserves_focus() && node.element.hit_test(pos) {
            return true;
        }
        let child_pos = if is_portal {
            pos
        } else {
            let scroll = node.element.scroll_offset();
            let scale = node.element.event_scale();
            if scroll.x == 0.0 && scroll.y == 0.0 && (scale - 1.0).abs() < f32::EPSILON {
                pos
            } else {
                let k = scale.max(f32::EPSILON);
                Point::new((pos.x + scroll.x) / k, (pos.y + scroll.y) / k)
            }
        };
        for &child_id in node.children.iter().rev() {
            if self.hits_focus_preserver(child_id, child_pos) {
                return true;
            }
        }
        false
    }

    pub(in crate::app) fn process_injected_keys(&mut self) {
        let events = crate::app::drain_injected_keys();
        if events.is_empty() {
            return;
        }
        let Some(root_id) = self.win.root_id else {
            return;
        };
        let saved_mods = self.win.tree.modifiers;
        for ev in events {
            match ev {
                crate::app::SyntheticKeyEvent::Key { key, modifiers } => {
                    self.win.tree.modifiers = modifiers;
                    self.win.tree.handle_event(root_id, &Event::KeyDown(key));
                    self.win.tree.handle_event(root_id, &Event::KeyUp(key));
                }
                crate::app::SyntheticKeyEvent::Char { ch, modifiers } => {
                    self.win.tree.modifiers = modifiers;
                    self.win.tree.handle_event(root_id, &Event::CharInput(ch));
                }
                crate::app::SyntheticKeyEvent::Text(text) => {
                    self.win.tree.modifiers = crate::input::Modifiers::empty();
                    let handled = self
                        .win
                        .tree
                        .handle_event(root_id, &Event::ImeCommit(text.clone()))
                        .is_handled();
                    if !handled {
                        for ch in text.chars() {
                            self.win.tree.handle_event(root_id, &Event::CharInput(ch));
                        }
                    }
                }
                crate::app::SyntheticKeyEvent::Paste => {
                    let is_terminal = self
                        .win
                        .tree
                        .focused_element
                        .and_then(|id| self.win.tree.elements.get(&id))
                        .and_then(|n| n.element.accessibility_info())
                        .is_some_and(|info| info.role == crate::a11y::Role::Terminal);
                    let mods = crate::input::Modifiers {
                        ctrl: true,
                        shift: is_terminal,
                        alt: false,
                        meta: false,
                    };
                    self.win.tree.modifiers = mods;
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyDown(crate::input::Key::V));
                    self.win
                        .tree
                        .handle_event(root_id, &Event::KeyUp(crate::input::Key::V));
                }
            }
        }
        self.win.tree.modifiers = saved_mods;
        self.process_virtual_keyboard_request();
        if let Some(ref window) = self.win.window {
            crate::perf::redraw_from(file!(), line!());
            window.request_redraw();
        }
    }

    #[allow(dead_code)]
    fn find_focusable_at(
        &self,
        element_id: crate::widget::ElementId,
        pos: Point,
    ) -> Option<crate::widget::ElementId> {
        let node = self.win.tree.elements.get(&element_id)?;
        if !node.element.is_visible() {
            return None;
        }
        let is_portal = matches!(
            node.element.layout_hint(),
            crate::widget::LayoutHint::Portal { .. }
        );
        let is_passthrough = is_portal || node.element.passthrough_hit_test();
        if !is_passthrough && !node.element.hit_test(pos) {
            return None;
        }

        let child_pos = if is_portal {
            pos
        } else {
            let scroll = node.element.scroll_offset();
            let scale = node.element.event_scale();
            if scroll.x == 0.0 && scroll.y == 0.0 && (scale - 1.0).abs() < f32::EPSILON {
                pos
            } else {
                let k = scale.max(f32::EPSILON);
                Point::new((pos.x + scroll.x) / k, (pos.y + scroll.y) / k)
            }
        };

        for &child_id in node.children.iter().rev() {
            if let Some(found) = self.find_focusable_at(child_id, child_pos) {
                return Some(found);
            }
        }

        if is_passthrough && !is_portal && !node.element.hit_test(pos) {
            return None;
        }

        if let Some(info) = node.element.accessibility_info() {
            if FocusManager::is_focusable(&info.role) && !info.state.disabled {
                return Some(element_id);
            }
        }

        None
    }

    /// Период обновления экрана окна (для темпа кадров без vsync); нет
    /// сведений — 60 Гц.
    fn frame_period(&self) -> std::time::Duration {
        let mhz = self
            .win
            .window
            .as_ref()
            .and_then(|w| w.winit_window().current_monitor())
            .and_then(|m| m.refresh_rate_millihertz())
            .filter(|&r| r >= 10_000)
            .unwrap_or(60_000);
        std::time::Duration::from_micros(1_000_000_000 / mhz as u64)
    }

    pub(in crate::app) fn render(&mut self) {
        // Кадр может применить стили или собрать новые элементы — то и другое
        // способно запустить анимацию; взводим обход в следующем update().
        self.win.tree.animations_armed = true;
        self.win.last_render_at = Instant::now();
        self.win.last_frame_skipped = false;
        self.win.pending_animate_redraw = false;

        #[cfg(target_arch = "wasm32")]
        if self.gpu.is_none() {
            let gpu = self.pending_gpu.borrow_mut().take();
            if let Some(gpu) = gpu {
                web_sys::console::log_1(&"[syngui] render: GPU ready, completing init".into());
                self.complete_gpu_init(gpu);
            } else {
                return;
            }
        }

        if !self.win.surface_valid {
            return;
        }

        // Масштаб интерфейса сменили из UI — применяем до сборки кадра:
        // дальше по функции layout уже считается по новому scale_factor.
        #[cfg(target_os = "android")]
        self.apply_window_frame_rate();
        // Дизайнерское разрешение — по главному окну; масштаб — в каждом
        // окне при его кадре (флаг снимает главное).
        if self.win.is_main() && crate::scale::take_design_dirty() {
            self.apply_design_scale();
        }
        if !self.win.is_main() || crate::scale::take_ui_scale_dirty() {
            self.apply_ui_scale();
        }

        #[cfg(target_arch = "wasm32")]
        {
            let mut font_changed = false;
            if let Some(renderer) = self.win.renderer.as_mut() {
                if let Some(font_data) = self.pending_font.borrow_mut().take() {
                    renderer
                        .font_atlas
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .set_font_data(font_data);
                    font_changed = true;
                }
                if let Some(emoji_data) = self.pending_emoji_font.borrow_mut().take() {
                    renderer
                        .font_atlas
                        .lock()
                        .unwrap()
                        .set_emoji_font_data(emoji_data);
                    font_changed = true;
                }
                if let Some(bold) = self.pending_bold_font.borrow_mut().take() {
                    renderer
                        .font_atlas
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .set_bold_font_data(bold);
                    font_changed = true;
                }
                let fallback_fonts = std::mem::take(&mut *self.pending_fallback_fonts.borrow_mut());
                for data in fallback_fonts {
                    renderer
                        .font_atlas
                        .lock()
                        .unwrap()
                        .add_fallback_font(data, 0);
                    font_changed = true;
                }
            }
            if font_changed {
                web_sys::console::log_1(&"[syngui] Font data received".into());
            }
            let all_fonts_ready = {
                let atlas = self
                    .win
                    .renderer
                    .as_ref()
                    .unwrap()
                    .font_atlas
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                // Незагруженный шрифт (404, нет сети) не должен держать пустой экран:
                // интерфейс строится без него.
                let has_primary = atlas.has_font() || self.font_failed.get();
                let has_emoji = atlas.has_emoji_font() || self.emoji_font_failed.get();
                let emoji_configured = self.config.emoji_font_url.is_some();
                has_primary && (!emoji_configured || has_emoji)
            };
            if !all_fonts_ready {
                return;
            }
            if self.win.root_id.is_none() {
                {
                    let mut ctx = crate::widget::BuildContext::root();
                    let widget = (self.root_factory)(&mut ctx);
                    web_sys::console::log_1(&"[syngui] Building widget tree with font...".into());
                    let element = widget.create_element();
                    let type_id = widget.as_any().type_id();
                    let root_id = self.win.tree.insert_with_type_id(element, None, type_id);
                    widget.mount(&mut self.win.tree, root_id);
                    self.win.root_id = Some(root_id);
                    self.apply_styles(root_id);
                    let logical_w = (self.win.width as f64 / self.win.scale_factor) as f32;
                    let logical_h = (self.win.height as f64 / self.win.scale_factor) as f32;
                    let safe = self.layout_insets();
                    let layout_h = (logical_h - safe.top - safe.bottom).max(0.0);
                    self.win.tree.root_offset =
                        crate::core::Point::new(safe.left, safe.top - self.win.tree.keyboard_pan);
                    let constraints = crate::layout::Constraints::new(
                        0.0,
                        logical_w - safe.left - safe.right,
                        0.0,
                        layout_h,
                    );
                    self.win.tree.layout(root_id, constraints);
                    self.win.a11y_tree.sync(&self.win.tree, root_id);
                    self.win
                        .focus_manager
                        .rebuild_tab_order(&self.win.tree, root_id);
                    web_sys::console::log_1(
                        &format!(
                            "[syngui] Widget tree built: {} elements",
                            self.win.tree.elements.len()
                        )
                        .into(),
                    );
                    crate::web::imp::notify_ready();
                }
            }
        }

        if self.win.width == 0 || self.win.height == 0 {
            return;
        }

        let t_rebuild = Instant::now();
        if let Some(root_id) = self.win.root_id {
            // `:focus-within` — фокус сменился: стили предков старого и нового.
            if self
                .win
                .tree
                .sync_focus_within(crate::mss::cascade::uses_focus_within(&self.style_engine))
            {
                self.apply_styles(root_id);
            }
            let mut any_rebuilt = false;
            for _ in 0..8 {
                if !self.win.tree.rebuild_if_needed(root_id) {
                    break;
                }
                any_rebuilt = true;
                self.apply_styles(root_id);
            }
            if any_rebuilt {
                // Полный перемер после rebuild не нужен: изменившиеся элементы
                // теряют кэш измерений, а scroll-culling проверяет хэш
                // ограничений (см. scroll_estimate).
                self.win.a11y_dirty = true;
            }
            self.process_pending_autofocus(root_id);
        }
        self.drop_hidden_focus();
        // Запросы клавиатуры с прочих путей смены фокуса (Tab, Escape,
        // программный фокус) — не ждать следующего клика.
        self.process_virtual_keyboard_request();
        let rebuild_elapsed = t_rebuild.elapsed();

        crate::signal::drain_and_run_effects();

        #[cfg(target_os = "android")]
        let keyboard_height_changed;
        #[cfg(target_os = "android")]
        {
            let kb = self.query_keyboard_height();
            keyboard_height_changed =
                (kb - self.keyboard_height).abs() > 1.0 && kb > self.keyboard_height;
            if (kb - self.keyboard_height).abs() > 1.0 {
                self.keyboard_height = kb;
            }
        }

        let layout_elapsed;
        if let Some(root_id) = self.win.root_id {
            let logical_w = (self.win.width as f64 / self.win.scale_factor) as f32;
            let logical_h = (self.win.height as f64 / self.win.scale_factor) as f32;
            let safe = self.layout_insets();
            #[cfg(target_os = "android")]
            let keyboard_h = self.keyboard_height;
            #[cfg(not(target_os = "android"))]
            let keyboard_h = 0.0f32;
            let layout_h = (logical_h - safe.top - safe.bottom - keyboard_h).max(0.0);
            let layout_w = logical_w - safe.left - safe.right;
            self.win.tree.root_offset =
                crate::core::Point::new(safe.left, safe.top - self.win.tree.keyboard_pan);
            // Публикация размера вьюпорта здесь покрывает пути без отдельного
            // Resized-обработчика (wasm, Android): любой ресайз ведёт к redraw,
            // а set() дедуплицирует — подписчики будятся только при изменении.
            crate::viewport::publish(crate::core::Size::new(layout_w, layout_h));
            crate::viewport::publish_origin(self.win.tree.root_offset);
            let constraints = crate::layout::Constraints::new(0.0, layout_w, 0.0, layout_h);

            self.win.tree.set_pixel_snap_scale(0.0);

            let t_layout = Instant::now();
            self.win.tree.layout(root_id, constraints);

            if self.win.tree.rebuild_if_needed(root_id) {
                self.apply_styles(root_id);
                self.win.tree.layout(root_id, constraints);
                self.win.a11y_dirty = true;
            }
            self.win.tree.force_full_measure = false;
            layout_elapsed = t_layout.elapsed();

            #[cfg(target_arch = "wasm32")]
            self.sync_web_text_agent_rect();

            // Экранная клавиатура: фокусное поле — над ней (прокрутка или
            // сдвиг содержимого), сдвиг снимается, когда клавиатуры нет.
            #[cfg(any(target_os = "android", target_arch = "wasm32"))]
            {
                #[cfg(target_os = "android")]
                let kb_open = keyboard_height_changed || self.keyboard_height > 100.0;
                #[cfg(target_os = "android")]
                if keyboard_height_changed && self.keyboard_reveal.is_none() {
                    self.arm_keyboard_reveal();
                }
                #[cfg(target_arch = "wasm32")]
                let kb_open = crate::app::web_text_agent::is_shown()
                    && crate::app::web_text_agent::keyboard_open();
                #[cfg(target_arch = "wasm32")]
                if kb_open {
                    // Высота над клавиатурой изменилась (открытие, шаги
                    // анимации, поворот) — показать поле заново.
                    if (layout_h - self.web_reveal_height).abs() > 0.5 {
                        self.web_reveal_height = layout_h;
                        self.arm_keyboard_reveal();
                    }
                } else {
                    self.web_reveal_height = 0.0;
                }
                let changed = if kb_open {
                    self.reveal_focused_under_keyboard(layout_h)
                } else {
                    #[cfg(target_arch = "wasm32")]
                    let closed = true;
                    #[cfg(target_os = "android")]
                    let closed = self.keyboard_height < 1.0;
                    closed && self.reset_keyboard_pan()
                };
                if changed {
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }

            // Осмотр снаружи (a11y::inspect): свежее дерево по запросу.
            let inspect = crate::a11y::inspect::current();
            if inspect > self.win.inspect_seq {
                self.win.a11y_dirty = true;
            }
            if self.win.a11y_dirty {
                self.win.a11y_tree.sync(&self.win.tree, root_id);
                self.win
                    .focus_manager
                    .rebuild_tab_order(&self.win.tree, root_id);
                self.win.a11y_dirty = false;
                if inspect > self.win.inspect_seq {
                    self.win.inspect_seq = inspect;
                    if let Some(w) = &self.win.window {
                        let ww = w.winit_window();
                        let sf = ww.scale_factor();
                        let sz = ww.inner_size();
                        let key = u64::from(ww.id());
                        crate::a11y::inspect::publish(key, inspect, ((sz.width as f64 / sf) as f32, (sz.height as f64 / sf) as f32), &self.win.a11y_tree);
                        let actions = crate::a11y::inspect::take_actions(key);
                        if !actions.is_empty() {
                            for (id, a) in actions {
                                self.win.a11y_tree.on_action(id, a, &mut self.win.tree);
                            }
                            w.request_redraw();
                        }
                    }
                }

                #[cfg(feature = "accessibility")]
                {
                    if let Some(ref mut ak_adapter) = self.win.accesskit_adapter {
                        if let Some(update) = self.win.a11y_tree.take_accesskit_update() {
                            ak_adapter.update_if_active(|| update);
                        }
                    }
                }
            }
        } else {
            layout_elapsed = std::time::Duration::ZERO;
        }

        if let (Some(root_id), Some(gpu), Some(renderer), Some(surface)) = (
            self.win.root_id,
            self.gpu.as_ref(),
            self.win.renderer.as_mut(),
            self.win.surface.as_ref(),
        ) {
            let logical_w = (self.win.width as f64 / self.win.scale_factor) as f32;
            let logical_h = (self.win.height as f64 / self.win.scale_factor) as f32;

            let t_dl = Instant::now();
            self.win.display_list.clear();
            let surface_size = Size::new(logical_w, logical_h);
            self.win.display_list.set_surface_size(surface_size);
            self.win
                .display_list
                .set_scale_factor(self.win.scale_factor as f32);
            let clip = Rect::new(Point::zero(), surface_size);
            self.win
                .tree
                .build_display_list(root_id, &mut self.win.display_list, clip);
            self.win.tree.build_drag_overlay(&mut self.win.display_list);
            if self.win.focus_visible {
                if let Some(r) = self
                    .win
                    .tree
                    .focused_element
                    .and_then(|id| self.win.tree.on_screen_bounds(id))
                    .filter(|r| r.size.width > 0.0 && r.size.height > 0.0)
                {
                    crate::render::draw_focus_ring(&mut self.win.display_list, r, 4.0);
                }
            }
            let dl_elapsed = t_dl.elapsed();

            // Окно кандидатов IME (fcitx/ibus) — у каретки поля в фокусе.
            // Каретку элементы запоминают при отрисовке, поэтому после неё.
            let ime_area = self
                .win
                .tree
                .focused_element
                .and_then(|id| self.win.tree.elements.get(&id))
                .and_then(|n| n.element.ime_cursor_area());
            // Поле ввода получило или потеряло фокус — включить/выключить IME
            // (на телефоне это показывает/прячет экранную клавиатуру).
            #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
            if ime_area.is_some() != self.win.ime_allowed {
                self.win.ime_allowed = ime_area.is_some();
                if let Some(window) = &self.win.window {
                    window.winit_window().set_ime_allowed(self.win.ime_allowed);
                }
            }
            if ime_area.is_some() && ime_area != self.win.last_ime_area {
                if let (Some(window), Some(rect)) = (&self.win.window, ime_area) {
                    window.set_ime_cursor_area(rect);
                }
            }
            self.win.last_ime_area = ime_area;

            if let Some(ref debug) = self.win.debug_overlay {
                debug.build_display_list(&mut self.win.display_list);
            }
            #[cfg(not(target_os = "android"))]
            super::super::back_exit::draw(&mut self.win.display_list);

            if let Some(ref mut devtools) = self.win.devtools {
                if devtools.is_enabled() {
                    if devtools.expanded_nodes_count() == 0 {
                        devtools.auto_expand(&self.win.tree, 4);
                    }
                    devtools.build_display_list(
                        &mut self.win.display_list,
                        &self.win.tree,
                        &self.style_engine,
                    );
                }
            }

            // Тот же кадр, что уже на экране: не рисуем. Отладочные оверлеи
            // живут своим временем — с ними подпись не берём.
            let overlays_on = self.win.debug_overlay.is_some()
                || self.win.devtools.as_ref().is_some_and(|d| d.is_enabled());
            let sig = if overlays_on {
                None
            } else {
                self.win.display_list.frame_signature()
            };
            let images_busy = {
                let mut st = renderer
                    .image_store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                // Готовые в фоне картинки забираются до решения о пропуске
                // кадра: иначе их забирал только рендер (`process_uploads`),
                // а он пропускался, пока кадр не менялся, — и картинка, ради
                // которой кадры и шли (заглушка «Loading…»), не появлялась
                // никогда, цикл крутился вхолостую на 100 % CPU.
                st.poll_bg();
                st.has_pending_uploads() || st.has_pending_frees()
            };
            if sig.is_some()
                && sig == self.win.last_frame_sig
                && !images_busy
                && !crate::signal::take_force_frame()
            {
                self.win.last_frame_skipped = true;
                crate::perf::record_frame(
                    rebuild_elapsed,
                    layout_elapsed,
                    dl_elapsed,
                    std::time::Duration::ZERO,
                    0,
                    0,
                    0,
                );
                return;
            }

            let t_render = Instant::now();
            if let Some(window) = &self.win.window {
                let w = window.clone();
                renderer.set_pre_present(Some(Box::new(move || {
                    w.winit_window().pre_present_notify()
                })));
            }
            let render_stats = renderer.render(
                gpu,
                surface,
                &self.win.display_list,
                self.win.background_color,
            );
            renderer.set_pre_present(None);
            let render_elapsed = t_render.elapsed();
            // Запоминаем только действительно показанный кадр: при ошибке
            // поверхности рендер ничего не рисует, и следующий такой же кадр
            // пропускать нельзя.
            self.win.last_frame_sig = if render_stats.draw_calls > 0 {
                sig
            } else {
                None
            };

            let font_stats = renderer.font_atlas_stats();
            let dl_stats = self.win.display_list.stats();

            if let Some(ref mut debug) = self.win.debug_overlay {
                debug.update_stats(crate::debug::FrameStats {
                    draw_calls: render_stats.draw_calls,
                    vertex_count: render_stats.vertex_count,
                    element_count: self.win.tree.elements.len(),
                    font_atlas_glyphs: font_stats.glyph_count,
                    font_atlas_mem_kb: font_stats.total_bytes / 1024,
                    display_list_commands: dl_stats.command_count + dl_stats.overlay_command_count,
                });
            }

            crate::perf::record_frame(
                rebuild_elapsed,
                layout_elapsed,
                dl_elapsed,
                render_elapsed,
                render_stats.draw_calls,
                render_stats.vertex_count,
                dl_stats.command_count + dl_stats.overlay_command_count,
            );

            if let Some(ref mut devtools) = self.win.devtools {
                if devtools.is_enabled() {
                    devtools.record_frame_timing(crate::devtools::FrameTiming {
                        layout_us: layout_elapsed.as_micros() as u64,
                        display_list_us: dl_elapsed.as_micros() as u64,
                        batch_render_us: render_elapsed.as_micros() as u64,
                        total_us: (layout_elapsed + dl_elapsed + render_elapsed).as_micros() as u64,
                        element_count: self.win.tree.elements.len(),
                        draw_calls: render_stats.draw_calls,
                        vertex_count: render_stats.vertex_count,
                        font_atlas_glyphs: font_stats.glyph_count,
                        font_atlas_mem_kb: font_stats.total_bytes / 1024,
                        display_list_commands: dl_stats.command_count
                            + dl_stats.overlay_command_count,
                    });
                }
            }
        }
    }

    /// Тик цикла событий: общее для приложения (очередь главного потока,
    /// смена темы), затем [`update_window`](Self::update_window) для каждого
    /// окна.
    pub(in crate::app) fn update(&mut self) {
        crate::async_runtime::poll_main_thread_callbacks();
        self.process_injected_keys();

        // Веб: readText() обновил кэш буфера обмена — повторяем FocusGained
        // фокусному элементу, чтобы подсказка буфера показала свежий текст.
        // Веб: пользователь закрыл экранную клавиатуру — снимаем фокус с поля.
        #[cfg(target_arch = "wasm32")]
        if crate::app::web_text_agent::take_dismissed() {
            self.dismiss_web_keyboard();
        }

        #[cfg(target_arch = "wasm32")]
        if crate::clipboard::take_refreshed() {
            if let Some(focused) = self.win.tree.focused_element {
                if self.win.tree.elements.contains_key(&focused) {
                    self.win
                        .tree
                        .dispatch_event_to(focused, &crate::input::Event::FocusGained);
                    if let Some(window) = &self.win.window {
                        crate::perf::redraw_from(file!(), line!());
                        window.request_redraw();
                    }
                }
            }
        }

        let now = Instant::now();
        let dt = now - self.last_frame_time;
        self.last_frame_time = now;

        // Цвет системных панелей от приложения (`platform::set_system_bars`):
        // полосы под статус-баром и навигационной панелью — clear-color окна.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let Some(bars) = crate::platform::take_system_bars_dirty() {
            self.win.background_color = bars.color;
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }

        let theme = self.update_theme();

        #[cfg(target_os = "android")]
        {
            self.poll_input_handler();
            self.poll_android_back();
            // Пульс опроса IME-моста и кнопки «назад» вместо безусловного
            // request_redraw: раньше приложение рендерило полный кадр на
            // каждом vsync даже в простое. Теперь кадры рисуются только по
            // грязным элементам/анимациям, а Java-мост опрашивается таймером
            // без рендера. Тачи приходят событиями winit и в опросе не
            // нуждаются.
            let poll_pulse = std::time::Duration::from_millis(12);
            self.wakeup_after = Some(match self.wakeup_after {
                Some(d) => d.min(poll_pulse),
                None => poll_pulse,
            });
            // Пока открыта экранная клавиатура, кадры продолжаются: layout
            // подстраивается под её высоту (query в render), а высота меняется
            // без событий — анимация IME.
            if self.keyboard_shown {
                crate::perf::incr(crate::perf::Counter::RedrawKeyboard);
                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
        }

        // Тик без кадра (см. crate::app::request_tick): обход анимаций
        // продолжается во всех окнах, кадр — только если они пометят что-то
        // грязным. Забираем заявку до обхода (внешнее пробуждение — например,
        // фоновый поток PTY поставил `Duration::ZERO` и разбудил цикл) и после
        // обхода (заявки, выставленные изнутри `Element::animate`, например
        // мигание курсора через 500 мс или VideoView через 40 мс).
        let external_tick = crate::app::take_tick_request();
        if let Some(delay) = external_tick {
            if !delay.is_zero() {
                self.wakeup_after = Some(match self.wakeup_after {
                    Some(d) => d.min(delay),
                    None => delay,
                });
            }
        }

        self.for_each_window(|this| this.update_window(now, dt, theme, external_tick.is_some()));

        if let Some(delay) = crate::app::take_tick_request() {
            self.wakeup_after = Some(match self.wakeup_after {
                Some(d) => d.min(delay),
                None => delay,
            });
            self.for_each_window(|this| {
                this.win.tree.animations_armed = true;
            });
        }
    }

    /// Смена темы (`theme_state`) и живой таблицы стилей (`with_dynamic_theme`,
    /// `with_live_styles`) — в общей таблице стилей приложения. `Some` —
    /// стили сменились, окнам пересчитать каскад (внутри — фон новой темы
    /// для clear-color непрозрачных окон).
    fn update_theme(&mut self) -> Option<ThemeChange> {
        let mut change: Option<ThemeChange> = None;
        if let Some(theme_state) = self.config.theme_state {
            let is_dark = theme_state.get_untracked();
            if is_dark != self.current_theme_is_dark {
                self.current_theme_is_dark = is_dark;
                crate::theme_fallback::set_dark_theme(is_dark);
                let new_ss = if is_dark {
                    self.config.dark_stylesheet.clone().unwrap_or_default()
                } else {
                    self.config.light_stylesheet.clone().unwrap_or_default()
                };
                // Clear-color окна = фон темы: полоса статус-бара и непокрытые
                // области больше не остаются дефолтным светлым фоном.
                // Прозрачное окно (CSD) фон рисует само: углы за скруглением рамки остаются прозрачными.
                #[allow(unused_mut)]
                let mut bg = parse_theme_bg(&new_ss);
                // Цвет панелей, заданный приложением, главнее фона темы.
                #[cfg(any(target_os = "android", target_os = "ios"))]
                if let Some(bars) = crate::platform::system_bars() {
                    bg = Some(bars.color);
                }
                self.style_engine.load_stylesheet(new_ss);
                for additional in &self.config.additional_stylesheets {
                    self.style_engine
                        .load_additional_stylesheet(additional.clone());
                }
                // Накладка `with_dynamic_theme` (например, акцент) — поверх
                // новой темы, иначе при смене светлая/тёмная она пропадала.
                if !self.config.dynamic_replaces_base && !self.current_dynamic_theme.is_empty() {
                    if let Ok(ss) = parse_stylesheet_str(&self.current_dynamic_theme) {
                        self.style_engine.load_additional_stylesheet(ss);
                    }
                }
                crate::signal::mark_all_reactive_dirty();
                #[cfg(target_os = "android")]
                self.set_status_bar_light_icons(is_dark);
                change = Some(ThemeChange { bg });
            }
        }

        if let Some(sig) = self.config.dynamic_theme_mss {
            let new_mss = sig.get_untracked();
            if new_mss != self.current_dynamic_theme {
                self.current_dynamic_theme = new_mss.clone();
                if self.config.dynamic_replaces_base {
                    match parse_stylesheet_str(&new_mss) {
                        Ok(ss) => self.style_engine.load_stylesheet(ss),
                        Err(e) => log::warn!("Failed to parse live styles: {:?}", e),
                    }
                    for additional in &self.config.additional_stylesheets {
                        self.style_engine
                            .load_additional_stylesheet(additional.clone());
                    }
                } else {
                    // Основа — текущая тема (светлая/тёмная), если они заданы.
                    let themed = self.config.theme_state.and_then(|_| {
                        if self.current_theme_is_dark {
                            self.config.dark_stylesheet.clone()
                        } else {
                            self.config.light_stylesheet.clone()
                        }
                    });
                    if let Some(base) = themed.or_else(|| self.config.stylesheet.clone()) {
                        self.style_engine.load_stylesheet(base);
                    }
                    for additional in &self.config.additional_stylesheets {
                        self.style_engine
                            .load_additional_stylesheet(additional.clone());
                    }
                }
                if !new_mss.is_empty() && !self.config.dynamic_replaces_base {
                    match parse_stylesheet_str(&new_mss) {
                        Ok(theme_ss) => {
                            self.style_engine.load_additional_stylesheet(theme_ss);
                        }
                        Err(e) => log::warn!("Failed to parse dynamic theme: {:?}", e),
                    }
                }
                // С заданными светлой/тёмной темой тёмность решает их сигнал,
                // а не `--bg` накладки (в накладке акцента его нет).
                let is_dark = if self.config.theme_state.is_some() {
                    Some(self.current_theme_is_dark)
                } else {
                    None
                };
                let is_dark = is_dark
                    .or_else(|| {
                        new_mss.find("--bg:").and_then(|pos| {
                            let after = &new_mss[pos + 5..];
                            let val = after.trim_start().split(';').next()?.trim();
                            if val.starts_with('#') && val.len() >= 7 {
                                let r = u8::from_str_radix(&val[1..3], 16).ok()?;
                                let g = u8::from_str_radix(&val[3..5], 16).ok()?;
                                let b = u8::from_str_radix(&val[5..7], 16).ok()?;
                                let lum =
                                    0.299 * (r as f32) + 0.587 * (g as f32) + 0.114 * (b as f32);
                                Some(lum < 128.0)
                            } else {
                                None
                            }
                        })
                    })
                    .unwrap_or(false);
                if is_dark != self.current_theme_is_dark {
                    self.current_theme_is_dark = is_dark;
                    crate::theme_fallback::set_dark_theme(is_dark);
                    #[cfg(target_os = "android")]
                    self.set_status_bar_light_icons(is_dark);
                }
                let bg = change.and_then(|c| c.bg);
                change = Some(ThemeChange { bg });
            }
        }
        change
    }

    /// Тик активного окна: перекаскад после смены темы, картинки, анимации
    /// (с темпом frame_limit), перерисовка по сигналам, отладочные оверлеи.
    fn update_window(
        &mut self,
        now: Instant,
        dt: std::time::Duration,
        theme: Option<ThemeChange>,
        tick: bool,
    ) {
        if let Some(ref mut debug) = self.win.debug_overlay {
            debug.record_frame(dt.as_secs_f32());
        }

        #[cfg(feature = "i18n")]
        if let Some(renderer) = self.win.renderer.as_ref() {
            let lang = crate::i18n::language();
            let base = lang.base();
            renderer
                .font_atlas
                .lock()
                .unwrap()
                .set_preferred_cjk(base == "ja", base == "ko");
        }

        if let Some(theme) = theme {
            if let Some(bg) = theme.bg.filter(|_| !self.win.transparent) {
                self.win.background_color = bg;
            }
            for node in self.win.tree.elements.values_mut() {
                node.styles_dirty = true;
            }
            if let Some(root_id) = self.win.root_id {
                let transition = self.config.theme_transition;
                crate::mss::cascade::with_theme_transition(transition, || {
                    self.apply_styles(root_id)
                });
                self.win.tree.animations_armed = true;
            }
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }

        if let Some(ref image_store) = self.win.tree.image_store {
            let mut store = image_store.lock().unwrap_or_else(|e| e.into_inner());
            // Анимированные картинки: сменить кадр, если пора, и проснуться
            // к следующему.
            store.advance_animations();
            if let Some(delay) = store.next_animation_frame() {
                self.wakeup_after = Some(self.wakeup_after.map_or(delay, |d| d.min(delay)));
            }
            if store.has_loading() || store.has_pending_uploads() {
                crate::perf::incr(crate::perf::Counter::RedrawImages);
                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
        }

        let frame_limit = self.config.frame_limit;
        let paced_allowed = if frame_limit == 0 {
            true
        } else {
            let min_interval = std::time::Duration::from_secs_f32(1.0 / frame_limit as f32);
            self.win
                .last_paced_redraw
                .map_or(true, |t| now.duration_since(t) >= min_interval)
        };

        if tick {
            self.win.tree.animations_armed = true;
        }
        if let Some(root_id) = self.win.root_id {
            // Обход всех элементов — только пока «взведено» (см. animations_armed):
            // события, рендер и новые элементы взводят, пустой обход даёт отбой.
            // В простое update() не трогает дерево вовсе.
            if self.win.tree.animations_armed {
                // Простой без кадров (окно в фоне, ожидание события) не должен
                // проматывать анимацию целиком: переход в 160 мс при dt в
                // несколько секунд завершался бы на первом же тике, а увидеть
                // его было бы нечем.
                let anim_dt = dt.min(std::time::Duration::from_millis(64));
                if self.win.tree.animate(root_id, anim_dt) {
                    self.win.pending_animate_redraw = true;
                } else {
                    self.win.tree.animations_armed = false;
                }
            }
        }

        if self.win.pending_animate_redraw {
            crate::perf::incr(crate::perf::Counter::RedrawAnimate);
            // Если прошлый кадр не показан (не изменился) — vsync не задаёт
            // темп; ждём остаток периода обновления от `last_render_at`, не
            // сбрасывая `pending_animate_redraw`, чтобы однократный сигнал
            // (новая ревизия терминала, смена фазы курсора) не потерялся.
            let mut wait_delay: Option<std::time::Duration> = None;
            if self.win.last_frame_skipped {
                let period = self.frame_period();
                let elapsed = now.saturating_duration_since(self.win.last_render_at);
                if elapsed < period {
                    wait_delay = Some(period - elapsed);
                } else {
                    self.win.last_frame_skipped = false;
                }
            }
            if wait_delay.is_none() && !paced_allowed && frame_limit > 0 {
                // Иначе анимация замирала до следующего события (движения
                // мыши): кадр не запрошен, а сам по себе цикл не проснётся.
                // Просим пробуждение к моменту, когда пейсер разрешит кадр.
                let min_interval = std::time::Duration::from_secs_f32(1.0 / frame_limit as f32);
                let elapsed = self
                    .win
                    .last_paced_redraw
                    .map(|t| now.duration_since(t))
                    .unwrap_or(min_interval);
                wait_delay = Some(
                    min_interval
                        .saturating_sub(elapsed)
                        .max(std::time::Duration::from_millis(1)),
                );
            }
            if let Some(delay) = wait_delay {
                self.wakeup_after = Some(match self.wakeup_after {
                    Some(d) => d.min(delay),
                    None => delay,
                });
            } else {
                self.win.pending_animate_redraw = false;
                self.win.last_paced_redraw = Some(now);
                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            }
        }

        // Грязные элементы сигналов — перерисовать окно, в дереве которого они
        // есть: сигналы общие на все окна, а чужое окно их не снимет (и при
        // свёрнутом окне-хозяине крутило бы кадры вхолостую).
        if crate::signal::has_dirty_elements()
            && crate::signal::dirty_element_ids()
                .iter()
                .any(|id| self.win.tree.elements.contains_key(id))
        {
            crate::perf::incr(crate::perf::Counter::RedrawSignals);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }

        // Подогрев GPU (см. AppBuilder::keep_warm_interval): пустой кадр,
        // если давно не рисовали; иначе — пробуждение к нужному моменту.
        // GPU общий — греет главное окно.
        if let Some(interval) = self.config.keep_warm.filter(|_| self.win.is_main()) {
            let since = self.win.last_render_at.elapsed();
            if since >= interval {
                crate::perf::incr(crate::perf::Counter::RedrawKeepWarm);
                if let Some(window) = &self.win.window {
                    crate::perf::redraw_from(file!(), line!());
                    window.request_redraw();
                }
            } else {
                let delay = interval - since;
                self.wakeup_after = Some(match self.wakeup_after {
                    Some(d) => d.min(delay),
                    None => delay,
                });
            }
        }

        let needs_continuous = self.win.debug_overlay.is_some()
            || self.win.devtools.as_ref().map_or(false, |d| d.is_enabled())
            || (self.win.is_main() && super::super::back_exit::active());
        if needs_continuous && paced_allowed {
            self.win.last_paced_redraw = Some(now);
            if let Some(window) = &self.win.window {
                crate::perf::redraw_from(file!(), line!());
                window.request_redraw();
            }
        }
    }
}

/// Смена таблицы стилей приложения за тик: окна пересчитывают каскад.
#[derive(Clone, Copy)]
struct ThemeChange {
    /// Фон новой темы (`--bg`) — clear-color непрозрачных окон.
    bg: Option<crate::core::Color>,
}
