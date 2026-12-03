use super::{ElementId, ElementTree};
use crate::core::Point;
use crate::input::{Event, EventResult};
use crate::widget::EventContext;

#[inline]
fn is_identity_transform(s: Point, k: f32) -> bool {
    s.x == 0.0 && s.y == 0.0 && (k - 1.0).abs() < f32::EPSILON
}

/// `SYNGUI_TRACE_HIT=1` — печатать путь попадания каждого нажатия
/// (какие элементы под точкой и в каком порядке получат событие).
fn trace_hits() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SYNGUI_TRACE_HIT").is_some())
}

/// `TouchStart` над ручкой элемента, который тянут как мышью, — нажатие
/// левой кнопки (см. [`crate::widget::Element::drags_with_touch`]).
/// Точка указателя окна в координатах элемента (как у событий мыши после
/// обратного преобразования прокрутки и масштаба).
fn pointer_in(p: Point, scroll: Point, scale: f32) -> Point {
    let k = scale.max(f32::EPSILON);
    Point::new((p.x + scroll.x) / k, (p.y + scroll.y) / k)
}

fn touch_start_as_mouse(
    element: &dyn crate::widget::Element,
    event: &Event,
) -> Option<(u64, Event)> {
    match event {
        Event::TouchStart { id, position } if element.drags_with_touch(*position) => Some((
            *id,
            Event::MouseDown {
                button: crate::input::MouseButton::Left,
                position: *position,
            },
        )),
        _ => None,
    }
}

fn is_pen_down(event: &Event) -> bool {
    matches!(
        event,
        Event::Pen {
            phase: crate::input::PenPhase::Down,
            ..
        }
    )
}

/// Продолжение штриха пера — сначала захватчику.
fn is_pen_stroke(event: &Event) -> bool {
    use crate::input::PenPhase;
    matches!(
        event,
        Event::Pen {
            phase: PenPhase::Move | PenPhase::Up | PenPhase::Leave,
            ..
        }
    )
}

impl ElementTree {
    pub fn dispatch_event_to(&mut self, id: ElementId, event: &Event) -> EventResult {
        // Событие может запустить transition (hover и т.п.) — взводим обход анимаций.
        self.animations_armed = true;
        let (xs, xk) = self.accumulated_event_transform(id);
        if let Some(node) = self.elements.get_mut(&id) {
            let mut ctx = EventContext::new(id);
            ctx.modifiers = self.modifiers;
            ctx.set_viewport_size(self.viewport_size);
            ctx.set_window_flags(self.window_flags);
            ctx.set_window_transform(xs, xk);
            if matches!(event, Event::KeyDown(_)) {
                ctx.via_focus = self.key_via_focus;
                ctx.cursor_position = pointer_in(self.last_pointer, xs, xk);
            }
            if let Some(ref tm) = self.text_measure {
                ctx.set_text_measure(tm.clone());
            }
            let as_mouse = touch_start_as_mouse(&*node.element, event);
            let result = node
                .element
                .handle_event(as_mouse.as_ref().map_or(event, |(_, e)| e), &mut ctx);
            let claimed = as_mouse.filter(|_| result.is_handled()).map(|(f, _)| f);
            if result.is_handled()
                && matches!(event, Event::KeyDown(_) | Event::MouseWheel { .. })
                && trace_keys()
            {
                eprintln!(
                    "{event:?} поглощён элементом {} ({id:?})",
                    node.element.element_type_name()
                );
            }
            if ctx.watch_pointer && !self.pointer_watchers.contains(&id) {
                self.pointer_watchers.push(id);
            }
            let ctx_dirty = ctx.take_dirty_flags();
            let did_something =
                result.is_handled() || !ctx_dirty.is_empty() || ctx.has_side_effects();
            if !ctx_dirty.is_empty() {
                node.element.mark_dirty(ctx_dirty);
                if ctx_dirty.contains(crate::widget::DirtyFlags::LAYOUT) {
                    node.refresh_hint_cache();
                }
            }
            if let Some(text) = ctx.focused_text.take() {
                self.focused_text_content = Some(text);
            }
            if let Some(rect) = ctx.scroll_into_view_request.take() {
                self.scroll_element_into_view(id, rect);
            }
            self.process_overlay_commands(id, &mut ctx);
            if let Some(finger) = claimed {
                self.claim_touch_as_mouse(finger, id);
            }
            if did_something {
                self.sync_registries_for(id);
            }
            result
        } else {
            EventResult::Ignored
        }
    }

    pub fn handle_event(&mut self, root_id: ElementId, event: &Event) -> EventResult {
        self.animations_armed = true;
        // TouchEnd снимает захват так же, как MouseUp: при скролле синтезиро-
        // ванного MouseUp не будет, и захватчик повис бы до следующего клика.
        let is_release = matches!(
            event,
            Event::MouseUp { .. }
                | Event::TouchEnd { .. }
                | Event::Pen {
                    phase: crate::input::PenPhase::Up,
                    ..
                }
        );
        if matches!(event, Event::MouseDown { .. }) {
            self.press_owner = None;
        }
        if let Some(p) = event.position() {
            self.last_pointer = p;
        }
        if let Some(r) = self.route_touch_as_mouse(event) {
            // наблюдатели (карусель, ведущая палец) получают движение и отпускание и здесь
            self.notify_pointer_watchers(event);
            return r;
        }
        let result = self.do_handle_event(root_id, event);
        let result = self.touch_wheel_fallback(root_id, event, result);
        self.notify_pointer_watchers(event);
        if let Event::TouchEnd { id, .. } = event {
            self.touch_captors.remove(id);
        }
        // Пока другие пальцы держат свои элементы, отпускание одного общий захват не снимает.
        if is_release && (self.touch_captors.is_empty() || !matches!(event, Event::TouchEnd { .. }))
        {
            self.mouse_captor = None;
            if matches!(event, Event::MouseUp { .. }) {
                self.release_press_owner(event);
            }
        }
        result
    }

    /// Отсчёт пера через автомат `tracker` (родные события или мышь, если
    /// `Down` никто не взял; см. [`crate::input::pen`]).
    pub fn handle_pen(
        &mut self,
        root_id: ElementId,
        tracker: &mut crate::input::PenTracker,
        phase: crate::input::PenPhase,
        sample: crate::input::PenSample,
    ) -> EventResult {
        use crate::input::PenOut;
        tracker.handle(phase, sample, &mut |out| match out {
            PenOut::Pen(e) | PenOut::Mouse(e) => self.handle_event(root_id, e),
        })
    }

    /// Палец взял элемент как мышь ([`crate::widget::Element::drags_with_touch`]).
    fn claim_touch_as_mouse(&mut self, finger: u64, id: ElementId) {
        self.touch_mouse.insert(finger, id);
        self.touch_wheel.remove(&finger);
        self.mouse_captor = Some(id);
        self.last_mousedown_element = Some(id);
        crate::input::touch::mark_finger_as_mouse(finger);
    }

    /// Движение и отпускание пальца, который ведёт элемент как мышь, —
    /// `MouseMove`/`MouseUp` прямо этому элементу, мимо hit-test.
    fn route_touch_as_mouse(&mut self, event: &Event) -> Option<EventResult> {
        let (finger, position, end) = match event {
            Event::TouchMove { id, position } => (*id, *position, false),
            Event::TouchEnd { id, position } => (*id, *position, true),
            _ => return None,
        };
        let target = *self.touch_mouse.get(&finger)?;
        let mouse = if end {
            Event::MouseUp {
                button: crate::input::MouseButton::Left,
                position,
            }
        } else {
            Event::MouseMove(position)
        };
        if self.elements.contains_key(&target) {
            let (s, k) = self.accumulated_event_transform(target);
            let adj = if is_identity_transform(s, k) {
                mouse
            } else {
                mouse.with_inverse_transform(s, k)
            };
            self.dispatch_event_to(target, &adj);
        }
        if end {
            self.touch_mouse.remove(&finger);
            self.touch_captors.remove(&finger);
            if self.mouse_captor == Some(target) {
                self.mouse_captor = None;
            }
        }
        Some(EventResult::Handled)
    }

    /// Движение пальца, которое никто не взял, прокручивает колесом то, что
    /// под началом жеста: списки, деревья, таблицы, редакторы и терминал
    /// листаются колесом, а `TouchMove` сами не разбирают. До порога тапа
    /// ничего не крутится — дрожь пальца при тапе не сдвигает список.
    fn touch_wheel_fallback(
        &mut self,
        root_id: ElementId,
        event: &Event,
        result: EventResult,
    ) -> EventResult {
        match event {
            Event::TouchStart { id, position } => {
                // Второй палец — щипок или панорама, не прокрутка. Взявший
                // `TouchStart` (кнопка с `on_press`) может не брать движение —
                // тогда оно всё равно листает то, что под пальцем.
                if self.touch_mouse.contains_key(id) || !self.touch_wheel.is_empty() {
                    self.touch_wheel.clear();
                } else {
                    self.touch_wheel.insert(
                        *id,
                        crate::widget::tree::TouchWheel {
                            start: *position,
                            last: *position,
                            active: false,
                        },
                    );
                }
                result
            }
            Event::TouchMove { id, position } => {
                if result.is_handled() {
                    return result;
                }
                let Some(mut w) = self.touch_wheel.get(id).copied() else {
                    return result;
                };
                if !w.active {
                    let slop = crate::input::touch_config().tap_slop;
                    if (position.x - w.start.x).abs() <= slop
                        && (position.y - w.start.y).abs() <= slop
                    {
                        return result;
                    }
                    w.active = true;
                }
                let dx = position.x - w.last.x;
                let dy = position.y - w.last.y;
                w.last = *position;
                self.touch_wheel.insert(*id, w);
                if dx == 0.0 && dy == 0.0 {
                    return result;
                }
                // Палец вниз — содержимое за ним вниз: как колесо «вверх».
                self.do_handle_event(
                    root_id,
                    &Event::MouseWheel {
                        delta: dy,
                        delta_x: dx,
                        position: w.start,
                    },
                )
            }
            Event::TouchEnd { id, .. } => {
                self.touch_wheel.remove(id);
                result
            }
            _ => result,
        }
    }

    /// Дослать движение и отпускание тем, кто следит за указателем
    /// (`EventContext::watch_pointer`): обычный путь отдаёт их только
    /// захватчику. Повтор для элемента, уже получившего событие, безвреден —
    /// наблюдатели только обновляют своё состояние.
    /// Отладка: захваты указателя и касаний (для дампа зависшего ввода).
    pub fn debug_input_state(&self) -> String {
        format!(
            "mouse_captor={:?} touch_captors={:?} touch_mouse={:?} pointer_watchers={:?}",
            self.mouse_captor, self.touch_captors, self.touch_mouse, self.pointer_watchers
        )
    }

    fn notify_pointer_watchers(&mut self, event: &Event) {
        if self.pointer_watchers.is_empty()
            || !matches!(
                event,
                Event::TouchMove { .. }
                    | Event::TouchEnd { .. }
                    | Event::MouseMove(_)
                    | Event::MouseUp { .. }
            )
        {
            return;
        }
        for id in std::mem::take(&mut self.pointer_watchers) {
            if !self.elements.contains_key(&id) {
                continue;
            }
            let (s, k) = self.accumulated_event_transform(id);
            let adj = if is_identity_transform(s, k) {
                event.clone()
            } else {
                event.with_inverse_transform(s, k)
            };
            self.dispatch_event_to(id, &adj);
        }
    }

    fn do_handle_event(&mut self, root_id: ElementId, event: &Event) -> EventResult {
        self.cursor_request = None;
        self.refresh_overlay_bounds();

        if matches!(event, Event::DoubleClick { .. }) {
            if let Some(target) = self.last_mousedown_element {
                if self.elements.contains_key(&target) {
                    let (s, k) = self.accumulated_event_transform(target);
                    let adjusted = if is_identity_transform(s, k) {
                        event.clone()
                    } else {
                        event.with_inverse_transform(s, k)
                    };
                    // РЕКУРСИВНЫЙ `dispatch_event`, а не одиночный
                    // `dispatch_event_to`: `last_mousedown_element` может быть
                    // корнем overlay/Portal — модалка ставит его именно в
                    // overlay-ветке ниже (`entry.element_id`), а не глубоким
                    // элементом. `dispatch_event_to` дёрнул бы `handle_event`
                    // только у Portal (который DoubleClick игнорирует), и
                    // двойной клик по контенту модалки терялся. `dispatch_event`
                    // спускается по поддереву target'а до реального элемента под
                    // курсором. Если поддерево не обработало (курсор ушёл, или
                    // первый клик закрыл попап — Dropdown/Combobox после выбора
                    // снимают overlay, и второе нажатие им уже не нужно) —
                    // фолбэк на обычный позиционный путь НИЖЕ, через стек
                    // оверлеев. Раньше здесь был прямой `dispatch_event(root)`:
                    // он обходит всё дерево, минуя FloatingWindow/Portal, и
                    // двойной клик по пункту выпадающего списка внутри окна
                    // долетал до таблицы под окном.
                    let r = self.dispatch_event(target, &adjusted);
                    if r.is_handled() {
                        return r;
                    }
                }
            }
        }

        if matches!(event, Event::MouseDown { .. }) {
            self.last_mousedown_element = None;
            self.notify_text_selection_owner(event);
            self.notify_click_away(event);
        }

        let event_pos = event.position();

        if event_pos.is_none() {
            for entry in self.overlay_stack.iter().rev() {
                if entry.modal {
                    return self.dispatch_event_to_element(entry.element_id, event);
                }
            }
            // Владелец текстового выделения (MarkdownView, Text::selectable) получает
            // Ctrl+C / Ctrl+A раньше фокуса и глобальных шорткатов, иначе фокус на
            // TextField или глобальный Ctrl+C приложения перехватывают копирование.
            if self.modifiers.ctrl
                && matches!(
                    event,
                    Event::KeyDown(crate::input::Key::C | crate::input::Key::A)
                )
            {
                if let Some(owner) = self.text_selection_owner {
                    if self.elements.contains_key(&owner)
                        && self.dispatch_event_to(owner, event).is_handled()
                    {
                        self.trace_key_consumer(owner, event, "text_selection");
                        return EventResult::Handled;
                    }
                }
            }
            if let Some(focused) = self.focused_element {
                if self.elements.contains_key(&focused) {
                    return self.dispatch_focus_bubble(focused, event);
                }
            }
        }

        if let Some(pos) = event_pos {
            let overlay_len = self.overlay_stack.len();
            for i in (0..overlay_len).rev() {
                if i >= self.overlay_stack.len() {
                    continue;
                }
                let entry = self.overlay_stack[i].clone();
                // прозрачная зона оверлея (строка меню под открытым меню)
                if self
                    .elements
                    .get(&entry.element_id)
                    .is_some_and(|n| n.element.overlay_pass_through(pos))
                {
                    continue;
                }
                let hits = entry.bounds.contains(pos);
                if hits || entry.modal {
                    if matches!(event, Event::MouseMove(_)) {
                        let old_path = std::mem::take(&mut self.last_hovered_path);
                        let off_screen = crate::core::Point::new(-1.0, -1.0);
                        for id in old_path {
                            self.dispatch_event_to(id, &Event::MouseMove(off_screen));
                        }
                    }
                    let result = self.dispatch_event_to_element(entry.element_id, event);
                    if matches!(event, Event::MouseDown { .. }) && result.is_handled() {
                        self.last_mousedown_element = Some(entry.element_id);
                        self.mouse_captor = Some(entry.element_id);
                        self.press_owner.get_or_insert(entry.element_id);
                    }
                    if is_pen_down(event) && result.is_handled() {
                        self.mouse_captor = Some(entry.element_id);
                    }
                    // Жест пальцем, начатый в оверлее (прокрутка списка
                    // Dropdown), остаётся за ним и когда палец выходит за
                    // его край — как захват в `dispatch_positional`.
                    if matches!(event, Event::TouchStart { .. }) && result.is_handled() {
                        self.mouse_captor = Some(entry.element_id);
                    }
                    return result;
                } else if matches!(event, Event::MouseDown { .. }) {
                    self.dispatch_event_to_element(entry.element_id, event);
                }
            }
        }

        if let Event::MouseMove(pos) = event {
            return self.dispatch_mouse_move(root_id, *pos);
        }
        if let Some(pos) = event_pos {
            return self.dispatch_positional(root_id, event, pos);
        }
        self.dispatch_event(root_id, event)
    }

    /// [`ClickAway`](crate::widgets::ClickAway): нажатие мимо его содержимого (границ детей) —
    /// вызвать его обработчик. Само нажатие идёт дальше как обычно: щелчок по вкладке и закрывает
    /// меню, и переключает вкладку.
    fn notify_click_away(&mut self, event: &Event) {
        if self.click_away.is_empty() {
            return;
        }
        let mut fire: Vec<std::sync::Arc<dyn Fn() + Send + Sync>> = Vec::new();
        for (id, f) in self.click_away.clone() {
            let Some(node) = self.elements.get(&id) else {
                continue;
            };
            let children = node.children.clone();
            if children.is_empty() {
                continue;
            }
            let inside = children.iter().any(|c| {
                let (s, k) = self.accumulated_event_transform(*c);
                let adj = if is_identity_transform(s, k) {
                    event.clone()
                } else {
                    event.with_inverse_transform(s, k)
                };
                match (adj.position(), self.elements.get(c)) {
                    (Some(pos), Some(n)) => n.element.bounds().contains(pos),
                    _ => true,
                }
            });
            if !inside {
                fire.push(f);
            }
        }
        for f in fire {
            f();
        }
    }

    /// Владелец текстового выделения получает `MouseDown` вне своих границ.
    /// Обычная доставка позиционная (hit-test) или обходит только поддерево
    /// overlay, так что клик по свободному месту страницы или окна до него не
    /// доходит — и выделение оставалось бы. Внутри границ ничего не шлём:
    /// туда событие придёт штатным путём, а второй экземпляр засчитался бы
    /// как двойной клик.
    fn notify_text_selection_owner(&mut self, event: &Event) {
        let owner = match self.text_selection_owner {
            Some(id) => id,
            None => return,
        };
        if !self.elements.contains_key(&owner) {
            self.text_selection_owner = None;
            return;
        }
        let (s, k) = self.accumulated_event_transform(owner);
        let adj = if is_identity_transform(s, k) {
            event.clone()
        } else {
            event.with_inverse_transform(s, k)
        };
        let inside = match (adj.position(), self.elements.get(&owner)) {
            (Some(pos), Some(node)) => node.element.bounds().contains(pos),
            _ => true,
        };
        if !inside {
            self.dispatch_event_to(owner, &adj);
        }
    }

    fn dispatch_focus_bubble(&mut self, focused: ElementId, event: &Event) -> EventResult {
        let mut chain: Vec<ElementId> = Vec::with_capacity(8);
        let mut cur = Some(focused);
        while let Some(id) = cur {
            chain.push(id);
            cur = self.elements.get(&id).and_then(|n| n.parent);
        }
        self.key_via_focus = true;
        let mut out = EventResult::Ignored;
        for id in chain {
            if !self.elements.contains_key(&id) {
                continue;
            }
            let r = self.dispatch_event_to(id, event);
            if r.is_handled() {
                self.trace_key_consumer(id, event, "focus");
                out = r;
                break;
            }
        }
        self.key_via_focus = false;
        out
    }

    /// `SYNGUI_TRACE_KEYS=1` — в журнал пишется, какой элемент поглотил
    /// клавишу: без этого «клавиша не доходит до обработчика» ищется вслепую.
    fn trace_key_consumer(&self, id: ElementId, event: &Event, path: &str) {
        if !matches!(event, Event::KeyDown(_)) || std::env::var_os("SYNGUI_TRACE_KEYS").is_none() {
            return;
        }
        let name = self
            .elements
            .get(&id)
            .map(|n| n.element.element_type_name().to_string())
            .unwrap_or_default();
        eprintln!("{event:?} поглощён элементом {name} ({id:?}), путь {path}");
    }

    fn dispatch_positional(
        &mut self,
        root_id: ElementId,
        event: &Event,
        pos: crate::core::Point,
    ) -> EventResult {
        // Touch-события тоже идут захватчику: на тачскринах MouseDown
        // синтезируется на TouchStart (ставит mouse_captor), а движение пальца
        // приходит только как TouchMove — без приоритета захватчика drag,
        // начатый на слайдере/скроллбаре, «отваливался» бы, стоило пальцу
        // покинуть его границы. Если захватчик событие игнорирует, оно, как и
        // прежде, уходит вниз по hit-test.
        // Второй палец над предком захватчика первого, который ждёт щипка:
        // оба пальца — ему.
        if let Event::TouchStart { id, position } = event {
            if let Some(r) = self.handoff_pinch(*id, *position) {
                self.touch_last.insert(*id, *position);
                return r;
            }
        }
        match event {
            Event::TouchStart { id, position } | Event::TouchMove { id, position } => {
                self.touch_last.insert(*id, *position);
            }
            Event::TouchEnd { id, .. } => {
                self.touch_last.remove(id);
            }
            _ => {}
        }
        let finger_captor = match event {
            Event::TouchMove { id, .. } | Event::TouchEnd { id, .. } => {
                self.touch_captors.get(id).copied()
            }
            _ => None,
        };
        if matches!(
            event,
            Event::MouseUp { .. }
                | Event::MouseMove(_)
                | Event::TouchMove { .. }
                | Event::TouchEnd { .. }
        ) || is_pen_stroke(event)
        {
            if let Some(cap) = finger_captor.or(self.mouse_captor) {
                if self.elements.contains_key(&cap) {
                    let (s, k) = self.accumulated_event_transform(cap);
                    let adj = if is_identity_transform(s, k) {
                        event.clone()
                    } else {
                        event.with_inverse_transform(s, k)
                    };
                    let r = self.dispatch_event_to(cap, &adj);
                    if r.is_handled() {
                        return r;
                    }
                }
            }
        }

        let mut path: Vec<ElementId> = Vec::new();
        self.hit_test_path(root_id, pos, &mut path);
        if trace_hits() {
            let names: Vec<String> = path
                .iter()
                .filter_map(|id| {
                    self.elements.get(id).map(|n| {
                        format!("{}{:?}", n.element.element_type_name(), n.element.bounds())
                    })
                })
                .collect();
            eprintln!("hit {event:?}: {}", names.join(" > "));
        }

        // фаза погружения по пути попадания: контейнеры видят нажатие раньше цели
        if matches!(event, Event::MouseDown { .. } | Event::TouchStart { .. }) {
            for &id in path.iter() {
                let (s, k) = self.accumulated_event_transform(id);
                let adj = if is_identity_transform(s, k) {
                    event.clone()
                } else {
                    event.with_inverse_transform(s, k)
                };
                if let Some(n) = self.elements.get_mut(&id) {
                    n.element.preview_event(&adj);
                }
            }
        }

        let mods = self.modifiers;
        let mut cut = path.iter().position(|id| {
            self.elements
                .get(id)
                .map(|n| n.element.intercepts_event_with(event, mods))
                .unwrap_or(false)
        });
        // Внешняя прокручиваемая область перехватывает нажатие на своей
        // полосе, но если под курсором и полоса вложенного списка (список
        // с прокруткой внутри прокручиваемого окна), тянуть надо её.
        if let Some(c) = cut {
            if self.scrollbar_hit_at(path[c], event) {
                if let Some(inner) = path
                    .iter()
                    .rposition(|id| self.scrollbar_hit_at(*id, event))
                {
                    cut = Some(inner);
                }
            }
        }
        if let Some(cut) = cut {
            path.truncate(cut + 1);
        }

        for &id in path.iter().rev() {
            if !self.elements.contains_key(&id) {
                continue;
            }
            let (s, k) = self.accumulated_event_transform(id);
            let adj = if is_identity_transform(s, k) {
                event.clone()
            } else {
                event.with_inverse_transform(s, k)
            };
            let r = self.dispatch_event_to(id, &adj);
            if r.is_handled() {
                if matches!(event, Event::MouseDown { .. }) {
                    self.last_mousedown_element = Some(id);
                    self.mouse_captor = Some(id);
                    self.press_owner.get_or_insert(id);
                }
                // Перо: взявший `Down` ведёт штрих до `Up`.
                if is_pen_down(event) {
                    self.mouse_captor = Some(id);
                }
                // Захват тач-жеста: кто заклеймил TouchStart (слайдер,
                // ScrollView), тот получает и последующие TouchMove/TouchEnd,
                // даже когда палец уходит за границы виджета.
                if let Event::TouchStart { id: finger, .. } = event {
                    self.mouse_captor = Some(id);
                    self.touch_captors.insert(*finger, id);
                }
                // Жест, отданный захватчиком (лента не по своей оси), подхватил
                // предок (панорама, внешняя прокрутка) — дальше палец ведёт он:
                // иначе движение и отпускание за его границами уходили бы по
                // hit-test мимо, и панорама повисала без `on_pan_end`.
                if let Event::TouchMove { id: finger, .. } = event {
                    if finger_captor.is_some_and(|c| c != id) {
                        self.touch_captors.insert(*finger, id);
                        if self.mouse_captor == finger_captor {
                            self.mouse_captor = Some(id);
                        }
                    }
                }
                return r;
            }
        }
        EventResult::Ignored
    }

    /// Второй палец `finger` лёг, пока первый ведёт вложенный элемент
    /// (прокрутку): если у захватчика первого есть предок (или он сам),
    /// разбирающий щипок, — первый палец у захватчика отпускается, а оба
    /// пальца начинаются заново у этого предка.
    fn handoff_pinch(&mut self, finger: u64, pos: crate::core::Point) -> Option<EventResult> {
        let (&other, &captor) = self.touch_captors.iter().find(|(f, _)| **f != finger)?;
        let other_pos = *self.touch_last.get(&other)?;
        let mut cur = Some(captor);
        let mut target = None;
        while let Some(id) = cur {
            let node = self.elements.get(&id)?;
            if node.element.wants_pinch() {
                target = Some(id);
                break;
            }
            cur = node.parent;
        }
        let target = target?;
        let send = |tree: &mut Self, to: ElementId, ev: Event| {
            let (s, k) = tree.accumulated_event_transform(to);
            let adj = if is_identity_transform(s, k) {
                ev
            } else {
                ev.with_inverse_transform(s, k)
            };
            tree.dispatch_event_to(to, &adj)
        };
        if captor != target {
            send(
                self,
                captor,
                Event::TouchEnd {
                    id: other,
                    position: other_pos,
                },
            );
            send(
                self,
                target,
                Event::TouchStart {
                    id: other,
                    position: other_pos,
                },
            );
        }
        self.touch_mouse.remove(&other);
        self.touch_wheel.clear();
        let r = send(
            self,
            target,
            Event::TouchStart {
                id: finger,
                position: pos,
            },
        );
        self.touch_captors.insert(other, target);
        self.touch_captors.insert(finger, target);
        self.mouse_captor = Some(target);
        Some(if r.is_handled() {
            r
        } else {
            EventResult::Handled
        })
    }

    /// Отпускание кнопки вне границ элемента, принявшего нажатие, отдаётся
    /// ему напрямую: обычная доставка (захватчик — корень оверлея, или
    /// hit-test под курсором) могла до него не дойти, и он остался бы в
    /// состоянии перетаскивания. Внутри границ он уже получил отпускание
    /// обычным путём — повтор вызвал бы второй щелчок.
    fn release_press_owner(&mut self, event: &Event) {
        let Some(owner) = self.press_owner.take() else {
            return;
        };
        let Some(node) = self.elements.get(&owner) else {
            return;
        };
        let (s, k) = self.accumulated_event_transform(owner);
        let adj = if is_identity_transform(s, k) {
            event.clone()
        } else {
            event.with_inverse_transform(s, k)
        };
        let inside = adj
            .position()
            .is_some_and(|p| node.element.bounds().contains(p));
        if !inside {
            self.dispatch_event_to(owner, &adj);
        }
    }

    /// Нажатие попадает на полосу прокрутки элемента `id` (событие
    /// переводится в его координаты).
    fn scrollbar_hit_at(&self, id: ElementId, event: &Event) -> bool {
        let Some(node) = self.elements.get(&id) else {
            return false;
        };
        let (s, k) = self.accumulated_event_transform(id);
        if is_identity_transform(s, k) {
            node.element.scrollbar_hit(event)
        } else {
            node.element
                .scrollbar_hit(&event.with_inverse_transform(s, k))
        }
    }

    fn dispatch_mouse_move(&mut self, root_id: ElementId, pos: crate::core::Point) -> EventResult {
        let mut new_path: Vec<ElementId> = Vec::new();
        self.hit_test_path(root_id, pos, &mut new_path);

        let old_path = std::mem::take(&mut self.last_hovered_path);
        let new_set: std::collections::HashSet<ElementId> = new_path.iter().copied().collect();

        let mut any_handled = false;
        let dispatch_one = |tree: &mut Self, id: ElementId, any: &mut bool| {
            if !tree.elements.contains_key(&id) {
                return;
            }
            let (s, k) = tree.accumulated_event_transform(id);
            let adjusted = if is_identity_transform(s, k) {
                Event::MouseMove(pos)
            } else {
                let safe_k = k.max(f32::EPSILON);
                Event::MouseMove(crate::core::Point::new(
                    (pos.x + s.x) / safe_k,
                    (pos.y + s.y) / safe_k,
                ))
            };
            if tree.dispatch_event_to(id, &adjusted).is_handled() {
                *any = true;
            }
        };

        // «Уход» тем, кто выпал из hit-path, — синтетической точкой за
        // экраном, а не реальной позицией: элемент мог выпасть из пути, а
        // курсор всё ещё внутри его bounds (перекрыл сосед в Stack, ползунок
        // ScrollView, overlay). С реальной позицией он считал бы себя «под
        // курсором» и больше событий не получал — hover замерзал, подсказка
        // ToolButton висела поверх контента. Захватившему мышь элементу
        // (Slider тащат за пределами bounds) реальная позиция нужна — он
        // получает её ниже.
        let off_screen = crate::core::Point::new(-1.0, -1.0);
        for id in old_path.iter().copied() {
            if new_set.contains(&id) || Some(id) == self.mouse_captor {
                continue;
            }
            if self.elements.contains_key(&id)
                && self
                    .dispatch_event_to(id, &Event::MouseMove(off_screen))
                    .is_handled()
            {
                any_handled = true;
            }
        }
        for id in new_path.iter().copied() {
            dispatch_one(self, id, &mut any_handled);
        }
        if let Some(captor_id) = self.mouse_captor {
            if !new_set.contains(&captor_id) {
                dispatch_one(self, captor_id, &mut any_handled);
            }
        }

        self.last_hovered_path = new_path;
        if any_handled {
            EventResult::Handled
        } else {
            EventResult::Ignored
        }
    }

    fn hit_test_path(&self, id: ElementId, pos: crate::core::Point, out: &mut Vec<ElementId>) {
        let node = match self.elements.get(&id) {
            Some(n) => n,
            None => return,
        };
        if !node.element.is_visible() {
            return;
        }
        // `pointer-events: none`: поддерево прозрачно для указателя и касаний.
        if node.element.mss().is_some_and(|m| m.pointer_events_none) {
            return;
        }
        let is_portal = matches!(
            node.element.layout_hint(),
            crate::widget::LayoutHint::Portal { .. }
        );
        let is_passthrough = is_portal || node.element.passthrough_hit_test();
        if !is_passthrough && !node.element.hit_test(pos) {
            return;
        }
        let self_idx = out.len();
        out.push(id);

        let scroll = node.element.scroll_offset();
        let scale = node.element.event_scale();
        let child_pos = if scroll.x == 0.0 && scroll.y == 0.0 && (scale - 1.0).abs() < f32::EPSILON
        {
            pos
        } else {
            let k = scale.max(f32::EPSILON);
            crate::core::Point::new((pos.x + scroll.x) / k, (pos.y + scroll.y) / k)
        };

        let active = node.element.active_child_count();
        let children_len = node.children.len().min(active);

        match node.element.child_at_position(child_pos) {
            crate::widget::ChildHit::None => {
                if is_passthrough {
                    out.truncate(self_idx);
                }
                return;
            }
            crate::widget::ChildHit::Index(i) if i < children_len => {
                let before = out.len();
                self.hit_test_path(node.children[i], child_pos, out);
                if out.len() > before {
                    return;
                }
            }
            _ => {}
        }

        for &child_id in node.children.iter().take(active).rev() {
            let before = out.len();
            self.hit_test_path(child_id, child_pos, out);
            if out.len() > before {
                return;
            }
        }

        if is_passthrough && out.len() == self_idx + 1 {
            out.truncate(self_idx);
        }
    }

    fn dispatch_event_to_element(&mut self, id: ElementId, event: &Event) -> EventResult {
        let (s, k) = self.accumulated_event_transform(id);
        let adj = if is_identity_transform(s, k) {
            event.clone()
        } else {
            event.with_inverse_transform(s, k)
        };
        let saved = std::mem::replace(&mut self.event_xform, (s, k));
        let result = self.dispatch_event(id, &adj);
        self.event_xform = saved;
        result
    }

    pub(crate) fn accumulated_event_transform(&self, id: ElementId) -> (crate::core::Point, f32) {
        let mut chain: Vec<(crate::core::Point, f32)> = Vec::new();
        let mut current = self.elements.get(&id).and_then(|n| n.parent);
        while let Some(parent_id) = current {
            if let Some(parent_node) = self.elements.get(&parent_id) {
                chain.push((
                    parent_node.element.scroll_offset(),
                    parent_node.element.event_scale(),
                ));
                current = parent_node.parent;
            } else {
                break;
            }
        }
        let mut s = crate::core::Point::zero();
        let mut k: f32 = 1.0;
        for (s_i, k_i) in chain.iter().rev() {
            s = crate::core::Point::new(s.x + s_i.x * k, s.y + s_i.y * k);
            k *= k_i.max(f32::EPSILON);
        }
        (s, k)
    }

    fn process_overlay_commands(&mut self, element_id: ElementId, ctx: &mut EventContext) {
        if let Some((bounds, modal)) = ctx.overlay_register.take() {
            self.register_overlay(element_id, bounds, modal);
        }
        if ctx.overlay_unregister {
            self.unregister_overlay(element_id);
            ctx.overlay_unregister = false;
        }
        if let Some(claim) = ctx.text_selection_claim.take() {
            if claim {
                self.text_selection_owner = Some(element_id);
            } else if self.text_selection_owner == Some(element_id) {
                self.text_selection_owner = None;
            }
        }
        if let Some(data) = ctx.start_drag.take() {
            // Виджеты обычно не заполняют `cursor_position` — тогда точка
            // события: иначе смещение считалось от (0,0) и призрак уезжал от
            // курсора на всю его позицию в окне.
            let pos = if ctx.cursor_position == Point::zero() {
                self.last_pointer
            } else {
                ctx.cursor_position
            };
            let source_id = ElementId(data.source_id);
            let source_bounds = self
                .elements
                .get(&source_id)
                .map(|n| n.element.bounds())
                .unwrap_or(crate::core::Rect::zero());
            let drag_offset = Point::new(
                pos.x - source_bounds.origin.x,
                pos.y - source_bounds.origin.y,
            );
            self.drag_state = Some(super::DragState {
                data,
                start_pos: pos,
                current_pos: pos,
                hover_element: None,
                drag_offset,
                source_bounds,
                accepting: false,
            });
        }
        if let Some(cursor) = ctx.cursor_icon.take() {
            self.cursor_request = Some(cursor);
        }
        if let Some(show) = ctx.show_virtual_keyboard.take() {
            self.virtual_keyboard_request = Some(show);
            // Скрытый ввод объявляет только поле пароля; остальные виджеты
            // молчат — сбрасываем, чтобы флаг не пережил смену фокуса.
            if show {
                self.keyboard_secret = false;
            }
        }
        if let Some(numeric) = ctx.numeric_keyboard.take() {
            self.keyboard_numeric = numeric;
        }
        if let Some(secret) = ctx.secret_keyboard.take() {
            self.keyboard_secret = secret;
        }
        if ctx.start_window_drag {
            self.window_drag_request = true;
            ctx.start_window_drag = false;
        }
        if let Some(direction) = ctx.start_window_resize.take() {
            self.window_resize_request = Some(direction);
        }
        if ctx.close_window {
            self.window_close_request = true;
            ctx.close_window = false;
        }
        if ctx.minimize_window {
            self.window_minimize_request = true;
            ctx.minimize_window = false;
        }
        if ctx.toggle_maximize_window {
            self.window_toggle_maximize_request = true;
            ctx.toggle_maximize_window = false;
        }
        if ctx.toggle_fullscreen_window {
            self.window_toggle_fullscreen_request = true;
            ctx.toggle_fullscreen_window = false;
        }
        if ctx.hide_window {
            self.window_hide_request = true;
            ctx.hide_window = false;
        }
        if ctx.show_window {
            self.window_show_request = true;
            ctx.show_window = false;
        }
        if ctx.toggle_window_visibility {
            self.window_toggle_visibility_request = true;
            ctx.toggle_window_visibility = false;
        }
    }

    fn dispatch_event(&mut self, id: ElementId, event: &Event) -> EventResult {
        crate::perf::incr(crate::perf::Counter::DispatchVisit);
        if matches!(event, Event::MouseMove(_)) {
            crate::perf::incr(crate::perf::Counter::MmDispatchVisit);
        }
        if let Some(node) = self.elements.get(&id) {
            if !node.element.is_visible() {
                return EventResult::Ignored;
            }
        }

        let (scroll, scale) = self
            .elements
            .get(&id)
            .map(|n| (n.element.scroll_offset(), n.element.event_scale()))
            .unwrap_or((Point::zero(), 1.0));

        let mods = self.modifiers;
        // фаза погружения: контейнер видит нажатие раньше детей (ScrollView гасит инерцию)
        if matches!(event, Event::MouseDown { .. } | Event::TouchStart { .. }) {
            if let Some(n) = self.elements.get_mut(&id) {
                n.element.preview_event(event);
            }
        }
        let intercepts = self
            .elements
            .get(&id)
            .map(|n| n.element.intercepts_event_with(event, mods))
            .unwrap_or(false);

        let children = self
            .elements
            .get(&id)
            .map(|n| {
                let active = n.element.active_child_count();
                n.children.iter().take(active).copied().collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let child_event = if is_identity_transform(scroll, scale) {
            event.clone()
        } else {
            event.with_inverse_transform(scroll, scale)
        };

        let is_broadcast = matches!(event, Event::MouseMove(_));
        let mut child_handled = false;

        // Дети живут в сдвинутых прокруткой/масштабом координатах: их
        // перевод в окно — наш, дополненный своей прокруткой и масштабом.
        let own_xform = self.event_xform;
        if !is_identity_transform(scroll, scale) {
            let (s0, k0) = own_xform;
            self.event_xform = (
                Point::new(s0.x + scroll.x * k0, s0.y + scroll.y * k0),
                k0 * scale.max(f32::EPSILON),
            );
        }
        for &child_id in children.iter().rev() {
            if intercepts {
                break;
            }
            let result = self.dispatch_event(child_id, &child_event);
            if result.is_handled() {
                if is_broadcast {
                    child_handled = true;
                } else {
                    self.event_xform = own_xform;
                    return result;
                }
            }
        }
        self.event_xform = own_xform;

        let child_cursor = if child_handled {
            self.cursor_request
        } else {
            None
        };

        if let Some(node) = self.elements.get_mut(&id) {
            let mut ctx = EventContext::new(id);
            ctx.modifiers = self.modifiers;
            ctx.set_viewport_size(self.viewport_size);
            ctx.set_window_flags(self.window_flags);
            ctx.set_window_transform(own_xform.0, own_xform.1);
            if matches!(event, Event::KeyDown(_)) {
                ctx.via_focus = self.key_via_focus;
                ctx.cursor_position = pointer_in(self.last_pointer, own_xform.0, own_xform.1);
            }
            if let Some(ref tm) = self.text_measure {
                ctx.set_text_measure(tm.clone());
            }
            let as_mouse = touch_start_as_mouse(&*node.element, event);
            let result = node
                .element
                .handle_event(as_mouse.as_ref().map_or(event, |(_, e)| e), &mut ctx);
            let claimed = as_mouse.filter(|_| result.is_handled()).map(|(f, _)| f);
            if result.is_handled()
                && matches!(event, Event::KeyDown(_) | Event::MouseWheel { .. })
                && std::env::var_os("SYNGUI_TRACE_KEYS").is_some()
            {
                eprintln!(
                    "{event:?} поглощён элементом {} ({id:?})",
                    node.element.element_type_name()
                );
            }
            if ctx.watch_pointer && !self.pointer_watchers.contains(&id) {
                self.pointer_watchers.push(id);
            }
            let ctx_dirty = ctx.take_dirty_flags();
            let did_something =
                result.is_handled() || !ctx_dirty.is_empty() || ctx.has_side_effects();
            if !ctx_dirty.is_empty() {
                node.element.mark_dirty(ctx_dirty);
                if ctx_dirty.contains(crate::widget::DirtyFlags::LAYOUT) {
                    node.refresh_hint_cache();
                }
            }
            self.process_overlay_commands(id, &mut ctx);
            if let Some(finger) = claimed {
                self.claim_touch_as_mouse(finger, id);
            }
            if let Some(rect) = ctx.scroll_into_view_request.take() {
                self.scroll_element_into_view(id, rect);
            }
            if let Some(cc) = child_cursor {
                self.cursor_request = Some(cc);
            }
            let final_result = if child_handled {
                EventResult::Handled
            } else {
                result
            };
            if matches!(event, Event::MouseDown { .. }) && final_result.is_handled() {
                self.last_mousedown_element = Some(id);
                self.mouse_captor = Some(id);
                self.press_owner.get_or_insert(id);
            }
            if did_something {
                self.sync_registries_for(id);
            }
            final_result
        } else {
            if child_handled {
                EventResult::Handled
            } else {
                EventResult::Ignored
            }
        }
    }

    /// Drag-события (DragMove/DragEnter/Drop) идут цели с наибольшим
    /// [`Element::drop_priority`], из равных — **самой глубокой**
    /// под курсором, и только если она их не взяла — следующей по глубине:
    /// вложенная DropArea (карточка доски внутри редактора страницы) получает
    /// дроп одна, а не вместе с внешней. Остальные цели, которые точку
    /// содержат, но перекрыты, и цели вне точки получают `DragLeave` на
    /// движении — так они снимают подсветку. `DragLeave`/`DragEnd` — всем.
    pub fn dispatch_drag_event(&mut self, event: &Event) -> EventResult {
        let targets = self.drop_targets.clone();
        let positional = matches!(
            event,
            Event::DragMove { .. } | Event::DragEnter { .. } | Event::Drop { .. }
        );
        if !positional {
            let mut result = EventResult::Ignored;
            for target_id in &targets {
                if self.deliver_drag_event(*target_id, event).is_handled() {
                    result = EventResult::Handled;
                }
            }
            return result;
        }

        // Кандидаты: цели, содержащие точку в своих координатах; по
        // приоритету, затем глубокие первыми, из равных — зарегистрированная позже.
        let mut hits: Vec<(i32, usize, usize, ElementId, Event)> = Vec::new();
        let mut misses: Vec<ElementId> = Vec::new();
        for (order, target_id) in targets.iter().enumerate() {
            let Some(node) = self.elements.get(target_id) else {
                continue;
            };
            let (s, k) = self.accumulated_event_transform(*target_id);
            let adjusted = if is_identity_transform(s, k) {
                event.clone()
            } else {
                event.with_inverse_transform(s, k)
            };
            let inside = adjusted
                .position()
                .map(|p| node.element.bounds().contains(p))
                .unwrap_or(false);
            if inside {
                let prio = node.element.drop_priority();
                hits.push((prio, self.depth_of(*target_id), order, *target_id, adjusted));
            } else {
                misses.push(*target_id);
            }
        }
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));

        let is_drop = matches!(event, Event::Drop { .. });
        let mut result = EventResult::Ignored;
        for (_, _, _, target_id, adjusted) in &hits {
            if result.is_handled() {
                if !is_drop {
                    self.deliver_drag_event(*target_id, &Event::DragLeave);
                }
                continue;
            }
            if self.deliver_drag_event(*target_id, adjusted).is_handled() {
                result = EventResult::Handled;
            }
        }
        if !is_drop {
            for target_id in misses {
                self.deliver_drag_event(target_id, &Event::DragLeave);
            }
        }
        result
    }

    /// Закончить drag дерева в точке `position` — то, что приложение делает
    /// на отпускании кнопки: `Drop` целям (если не отмена), `DragEnd` —
    /// источнику напрямую (обход от фокуса до Draggable внутри редактора-в-
    /// фокусе не доходит, а ему надо снять захват и закончить жест) и
    /// дереву; состояние переноса и захват мыши снимаются (MouseUp дереву при
    /// drag'е не шлётся). `false` — переноса не было.
    pub fn end_drag(
        &mut self,
        root_id: ElementId,
        position: crate::core::Point,
        cancelled: bool,
    ) -> bool {
        let Some(data) = self.drag_state.as_ref().map(|d| d.data.clone()) else {
            return false;
        };
        if !cancelled {
            self.dispatch_drag_event(&Event::Drop {
                position,
                data: data.clone(),
            });
        }
        // Цели, у которых осталась подсветка (последнее движение было над
        // ними, а бросок взяла другая или перенос отменён), её снимают —
        // DragLeave всем; принявшая бросок уже сбросила своё состояние.
        self.dispatch_drag_event(&Event::DragLeave);
        let drag_end = Event::DragEnd { cancelled };
        let source = ElementId(data.source_id);
        if data.source_id != 0 && self.elements.contains_key(&source) {
            self.dispatch_event_to(source, &drag_end);
        }
        self.handle_event(root_id, &drag_end);
        self.drag_state = None;
        self.mouse_captor = None;
        self.touch_mouse.clear();
        self.touch_captors.clear();
        true
    }

    /// Глубина элемента (число предков).
    fn depth_of(&self, id: ElementId) -> usize {
        let mut depth = 0;
        let mut current = self.elements.get(&id).and_then(|n| n.parent);
        while let Some(parent_id) = current {
            depth += 1;
            current = self.elements.get(&parent_id).and_then(|n| n.parent);
        }
        depth
    }

    fn deliver_drag_event(&mut self, target_id: ElementId, event: &Event) -> EventResult {
        if self.elements.get(&target_id).is_none() {
            return EventResult::Ignored;
        }
        let mut ctx = EventContext::new(target_id);
        let (s, k) = self.accumulated_event_transform(target_id);
        ctx.set_window_transform(s, k);
        ctx.modifiers = self.modifiers;
        ctx.set_viewport_size(self.viewport_size);
        ctx.set_window_flags(self.window_flags);
        if let Some(ref tm) = self.text_measure {
            ctx.set_text_measure(tm.clone());
        }
        let mut result = EventResult::Ignored;
        if let Some(node) = self.elements.get_mut(&target_id) {
            let r = node.element.handle_event(event, &mut ctx);
            if ctx.watch_pointer && !self.pointer_watchers.contains(&target_id) {
                self.pointer_watchers.push(target_id);
            }
            let ctx_dirty = ctx.take_dirty_flags();
            let did_something = r.is_handled() || !ctx_dirty.is_empty();
            if !ctx_dirty.is_empty() {
                node.element.mark_dirty(ctx_dirty);
            }
            if r.is_handled() {
                result = EventResult::Handled;
            }
            if did_something {
                self.sync_registries_for(target_id);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Rect, Size};
    use crate::input::{Event, EventResult, MouseButton};
    use crate::layout::Constraints;
    use crate::signal::use_signal;
    use crate::widget::context::EventContext;
    use crate::widget::{DirtyFlags, Element, ElementId, ElementTree, UpdateContext, Widget};
    use crate::widgets::containers::PanZoomViewport;
    use crate::widgets::ScrollView;
    use std::any::Any;
    use std::sync::{Arc, Mutex};

    type SpyLog = Arc<Mutex<Option<crate::core::Point>>>;

    type DblLog = Arc<Mutex<u32>>;
    type PenLog = Arc<Mutex<Vec<(crate::input::PenPhase, crate::core::Point)>>>;

    struct SpyTarget {
        size: Size,
        log: SpyLog,
        dbl: DblLog,
        pen: Option<PenLog>,
    }

    impl SpyTarget {
        fn new(size: Size) -> (Self, SpyLog) {
            let (spy, log, _dbl) = Self::with_double_click(size);
            (spy, log)
        }

        /// Как [`new`](Self::new), но ещё и счётчик полученных DoubleClick.
        fn with_double_click(size: Size) -> (Self, SpyLog, DblLog) {
            let log: SpyLog = Arc::new(Mutex::new(None));
            let dbl: DblLog = Arc::new(Mutex::new(0));
            (
                SpyTarget {
                    size,
                    log: log.clone(),
                    dbl: dbl.clone(),
                    pen: None,
                },
                log,
                dbl,
            )
        }

        /// Цель, рисующая пером: берёт `Event::Pen`, пишет фазы и точки.
        fn with_pen(size: Size) -> (Self, SpyLog, PenLog) {
            let (mut spy, log, _) = Self::with_double_click(size);
            let pen: PenLog = Arc::new(Mutex::new(Vec::new()));
            spy.pen = Some(pen.clone());
            (spy, log, pen)
        }
    }

    impl Widget for SpyTarget {
        fn create_element(&self) -> Box<dyn Element> {
            Box::new(SpyTargetElement {
                id: ElementId::new(),
                bounds: Rect::zero(),
                size: self.size,
                log: self.log.clone(),
                dbl: self.dbl.clone(),
                pen: self.pen.clone(),
                dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            })
        }
        fn can_update(&self, other: &dyn Any) -> bool {
            other.is::<Self>()
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn mount(&self, _tree: &mut ElementTree, _parent_id: ElementId) {}
    }

    struct SpyTargetElement {
        id: ElementId,
        bounds: Rect,
        size: Size,
        log: SpyLog,
        dbl: DblLog,
        pen: Option<PenLog>,
        dirty_flags: DirtyFlags,
    }

    impl Element for SpyTargetElement {
        fn update(&mut self, _w: &dyn Widget, _ctx: &mut UpdateContext) {}
        fn layout(&mut self, _c: Constraints) -> Size {
            self.bounds = Rect::new(self.bounds.origin, self.size);
            self.size
        }
        fn build_display_list(&self, _list: &mut crate::render::DisplayList, _clip: Rect) {}
        fn handle_event(&mut self, event: &Event, _ctx: &mut EventContext) -> EventResult {
            if let (Some(pen), Event::Pen { phase, sample }) = (&self.pen, event) {
                pen.lock().unwrap().push((*phase, sample.position));
                return EventResult::Handled;
            }
            if let Event::MouseDown { position, .. } = event {
                *self.log.lock().unwrap() = Some(*position);
                return EventResult::Handled;
            }
            if let Event::DoubleClick { position, .. } = event {
                if self.bounds.contains(*position) {
                    *self.dbl.lock().unwrap() += 1;
                    return EventResult::Handled;
                }
            }
            EventResult::Ignored
        }
        fn children(&self) -> &[ElementId] {
            &[]
        }
        fn bounds(&self) -> Rect {
            self.bounds
        }
        fn set_position(&mut self, pos: crate::core::Point) {
            self.bounds.origin = pos;
        }
        fn mark_dirty(&mut self, flags: DirtyFlags) {
            self.dirty_flags |= flags;
        }
        fn clear_dirty(&mut self, flags: DirtyFlags) {
            self.dirty_flags.remove(flags);
        }
        fn is_dirty(&self, flags: DirtyFlags) -> bool {
            self.dirty_flags.contains(flags)
        }
        fn id(&self) -> ElementId {
            self.id
        }
        fn set_id(&mut self, id: ElementId) {
            self.id = id;
        }
        fn mount(&mut self, _tree: &mut ElementTree) {}
    }
    impl crate::widget::StyledElement for SpyTargetElement {
        fn apply_style(&mut self, _: &crate::mss::ComputedStyle) {}
        fn classes(&self) -> &[String] {
            &[]
        }
        fn set_classes(&mut self, _: Vec<String>) {}
    }

    fn build_and_layout(widget: Box<dyn Widget>) -> (ElementTree, ElementId, Box<dyn Widget>) {
        let mut tree = ElementTree::new();
        let root_elem = widget.create_element();
        let root_id = tree.insert(root_elem, None);
        widget.mount(&mut tree, root_id);
        let constraints = Constraints::loose(Size::new(800.0, 600.0));
        tree.layout(root_id, constraints);
        (tree, root_id, widget)
    }

    fn click_at(tree: &mut ElementTree, root_id: ElementId, x: f32, y: f32) {
        tree.handle_event(
            root_id,
            &Event::MouseDown {
                button: MouseButton::Left,
                position: Point::new(x, y),
            },
        );
    }

    fn make_panzoom_with_spy(zoom: f32, pan: crate::core::Point) -> (Box<dyn Widget>, SpyLog) {
        let (spy, log) = SpyTarget::new(Size::new(800.0, 600.0));
        let zoom_sig = use_signal(zoom);
        let pan_sig = use_signal(pan);
        let viewport = PanZoomViewport::new()
            .pan(pan_sig)
            .zoom(zoom_sig)
            .zoom_range(0.1, 10.0)
            .child(spy);
        (Box::new(viewport), log)
    }

    #[test]
    fn hit_test_with_zoom_only() {
        let (widget, log) = make_panzoom_with_spy(2.0, Point::zero());
        let (mut tree, root_id, _w) = build_and_layout(widget);
        click_at(&mut tree, root_id, 220.0, 220.0);
        let pos = log.lock().unwrap().expect("spy must receive MouseDown");
        assert!(
            (pos.x - 110.0).abs() < 1e-3 && (pos.y - 110.0).abs() < 1e-3,
            "expected (110, 110), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    #[test]
    fn hit_test_with_pan_and_zoom() {
        let (widget, log) = make_panzoom_with_spy(2.0, Point::new(50.0, 50.0));
        let (mut tree, root_id, _w) = build_and_layout(widget);
        click_at(&mut tree, root_id, 250.0, 250.0);
        let pos = log.lock().unwrap().expect("spy must receive MouseDown");
        assert!(
            (pos.x - 100.0).abs() < 1e-3 && (pos.y - 100.0).abs() < 1e-3,
            "expected (100, 100), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    #[test]
    fn hit_test_with_zoom_out() {
        let (widget, log) = make_panzoom_with_spy(0.5, Point::zero());
        let (mut tree, root_id, _w) = build_and_layout(widget);
        click_at(&mut tree, root_id, 200.0, 200.0);
        let pos = log.lock().unwrap().expect("spy must receive MouseDown");
        assert!(
            (pos.x - 400.0).abs() < 1e-3 && (pos.y - 400.0).abs() < 1e-3,
            "expected (400, 400), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    /// Overlay, открытый внутри прокручиваемого предка, ловит клики там,
    /// где он виден после прокрутки, а не там, где был при открытии (#54
    /// volna: пункты списка в прокрученном окне кликали виджеты под ним).
    /// Открытый список Dropdown прокручивается пальцем: тап пальцем приходит
    /// синтезированным `MouseDown` при отпускании, а перетаскивание — только
    /// `TouchMove` (раньше список прокручивался лишь колесом, и на телефоне
    /// длинный выбор был недоступен).
    #[test]
    fn dropdown_list_scrolls_by_touch() {
        use crate::core::RectExt;
        use crate::widgets::input::dropdown::{Dropdown, DropdownItem};
        let pick = |drag: f32| -> String {
            let chosen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let c = chosen.clone();
            let mut dd = Dropdown::new().width(200.0).max_height(100.0);
            for i in 0..10 {
                dd = dd.item(DropdownItem::new(i.to_string(), format!("пункт {i}")));
            }
            let dd = dd.on_change(move |v: &str| *c.lock().unwrap() = v.to_string());
            let (mut tree, root_id, _w) = build_and_layout(Box::new(dd));
            let b = tree.elements.get(&root_id).unwrap().element.bounds();
            click_at(&mut tree, root_id, b.x() + 10.0, b.y() + 10.0);
            let p = Point::new(b.x() + 20.0, b.y() + b.size.height + 20.0);
            if drag != 0.0 {
                tree.handle_event(root_id, &Event::TouchStart { id: 1, position: p });
                let q = Point::new(p.x, p.y - drag);
                tree.handle_event(root_id, &Event::TouchMove { id: 1, position: q });
                tree.handle_event(root_id, &Event::TouchEnd { id: 1, position: q });
            }
            click_at(&mut tree, root_id, p.x, p.y);
            let v = chosen.lock().unwrap().clone();
            v
        };
        let still: i32 = pick(0.0).parse().expect("тап без прокрутки выбирает пункт");
        let scrolled: i32 = pick(72.0)
            .parse()
            .expect("тап после прокрутки выбирает пункт");
        assert_eq!(scrolled, still + 2, "сдвиг пальцем на две строки (72 px)");
    }

    /// Ручка в прокручиваемой шторке (колесо цвета, кривая): палец, начавший
    /// протяжку у ручки, двигает значение; начавший в стороне — листает шторку,
    /// значение не трогается.
    #[test]
    fn touch_pan_from_handle_only_else_scrolls_parent() {
        let run = |start: Point| -> (usize, f32) {
            let pans = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let p2 = pans.clone();
            let knob = crate::widgets::GestureDetector::new()
                .touch_pan_from(|p, _| p.x < 30.0 && p.y < 30.0)
                .on_pan_update(move |_| {
                    p2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                })
                .child(SpyTarget::new(Size::new(200.0, 200.0)).0);
            let content = crate::widgets::Column::new()
                .child(knob)
                .child(SpyTarget::new(Size::new(200.0, 800.0)).0);
            let sv = crate::widgets::ScrollView::new().vertical().child(content);
            let widget: Box<dyn Widget> = Box::new(sv);
            let mut tree = ElementTree::new();
            let root_id = tree.insert(widget.create_element(), None);
            widget.mount(&mut tree, root_id);
            tree.layout(root_id, Constraints::loose(Size::new(200.0, 300.0)));
            tree.handle_event(root_id, &Event::TouchStart { id: 1, position: start });
            for k in 1..=10 {
                let q = Point::new(start.x, start.y - 10.0 * k as f32);
                tree.handle_event(root_id, &Event::TouchMove { id: 1, position: q });
            }
            tree.handle_event(root_id, &Event::TouchEnd { id: 1, position: Point::new(start.x, start.y - 100.0) });
            let off = tree.get(root_id).unwrap().scroll_offset().y.abs();
            (pans.load(std::sync::atomic::Ordering::Relaxed), off)
        };
        let (pans, off) = run(Point::new(100.0, 150.0));
        assert_eq!(pans, 0, "в стороне от ручки значение не меняется");
        assert!(off > 20.0, "шторка листается: смещение {off}");
        let (pans, _) = run(Point::new(10.0, 140.0 - 120.0));
        assert!(pans > 0, "у ручки палец двигает значение");
    }

    /// Вертикальный свайп по горизонтальной ленте внутри детектора панорамы:
    /// лента отдаёт жест, детектор подхватывает его и ведёт палец и за своими
    /// границами — до `on_pan_end` (раньше движение и отпускание вне полосы
    /// уходили по hit-test мимо, панорама повисала).
    #[test]
    fn pan_picked_up_from_scroll_view_keeps_finger_outside() {
        let ups = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ends = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (u2, e2) = (ups.clone(), ends.clone());
        let strip = crate::widgets::ScrollView::new().horizontal().child(SpyTarget::new(Size::new(2000.0, 50.0)).0);
        let gd = crate::widgets::GestureDetector::new()
            .on_pan_update(move |_| {
                u2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            })
            .on_pan_end(move |_| {
                e2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            })
            .child(strip);
        let col = crate::widgets::Column::new().child(SpyTarget::new(Size::new(200.0, 300.0)).0).child(gd);
        let widget: Box<dyn Widget> = Box::new(col);
        let mut tree = ElementTree::new();
        let root_id = tree.insert(widget.create_element(), None);
        widget.mount(&mut tree, root_id);
        tree.layout(root_id, Constraints::loose(Size::new(200.0, 400.0)));
        let start = Point::new(100.0, 325.0);
        tree.handle_event(root_id, &Event::TouchStart { id: 1, position: start });
        for k in 1..=10 {
            tree.handle_event(root_id, &Event::TouchMove { id: 1, position: Point::new(100.0, 325.0 - 20.0 * k as f32) });
        }
        tree.handle_event(root_id, &Event::TouchEnd { id: 1, position: Point::new(100.0, 125.0) });
        let ups = ups.load(std::sync::atomic::Ordering::Relaxed);
        assert!(ups >= 8, "панорама шла и вне полосы: {ups} шагов");
        assert_eq!(ends.load(std::sync::atomic::Ordering::Relaxed), 1, "отпускание дошло до детектора");
    }

    /// Щипок над прокручиваемой областью (таймлайн: ScrollView внутри детектора
    /// щипка): второй палец превращает прокрутку в щипок, а не перезапускает её.
    #[test]
    fn pinch_over_scroll_view_reaches_outer_detector() {
        let scales = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
        let s2 = scales.clone();
        let sv = crate::widgets::ScrollView::new().both().child(SpyTarget::new(Size::new(2000.0, 2000.0)).0);
        let gd = crate::widgets::GestureDetector::new()
            .on_pinch(move |u| s2.lock().unwrap().push(u.scale))
            .child(sv);
        let widget: Box<dyn Widget> = Box::new(gd);
        let mut tree = ElementTree::new();
        let root_id = tree.insert(widget.create_element(), None);
        widget.mount(&mut tree, root_id);
        tree.layout(root_id, Constraints::loose(Size::new(400.0, 400.0)));
        let ev = |tree: &mut ElementTree, e: Event| {
            tree.handle_event(root_id, &e);
        };
        ev(&mut tree, Event::TouchStart { id: 1, position: Point::new(180.0, 200.0) });
        ev(&mut tree, Event::TouchMove { id: 1, position: Point::new(178.0, 200.0) });
        ev(&mut tree, Event::TouchStart { id: 2, position: Point::new(220.0, 200.0) });
        for k in 1..=10 {
            let d = 4.0 * k as f32;
            ev(&mut tree, Event::TouchMove { id: 1, position: Point::new(178.0 - d, 200.0) });
            ev(&mut tree, Event::TouchMove { id: 2, position: Point::new(220.0 + d, 200.0) });
        }
        ev(&mut tree, Event::TouchEnd { id: 1, position: Point::new(138.0, 200.0) });
        ev(&mut tree, Event::TouchEnd { id: 2, position: Point::new(260.0, 200.0) });
        let v = scales.lock().unwrap().clone();
        assert!(v.last().is_some_and(|s| *s > 1.5), "щипок дошёл до детектора: {v:?}");
    }

    #[test]
    fn overlay_follows_ancestor_scroll_after_registration() {
        // Нулевой размер: обычный hit-test элемент не находит, клик
        // доходит до него только через стек оверлеев.
        let (spy, log) = SpyTarget::new(Size::zero());
        let pan_sig = use_signal(Point::zero());
        let viewport = PanZoomViewport::new()
            .pan(pan_sig)
            .zoom(use_signal(1.0_f32))
            .zoom_range(0.1, 10.0)
            .child(spy);
        let (mut tree, root_id, _w) = build_and_layout(Box::new(viewport));
        let spy_id = tree.elements.get(&root_id).unwrap().children[0];
        tree.register_overlay(
            spy_id,
            Rect::new(Point::new(100.0, 100.0), Size::new(50.0, 50.0)),
            false,
        );

        // Предок сдвинул содержимое на 80 вниз (как прокрутка окна).
        pan_sig.set(Point::new(0.0, 80.0));
        if let Some(node) = tree.elements.get_mut(&root_id) {
            node.element.animate(std::time::Duration::ZERO);
        }
        click_at(&mut tree, root_id, 125.0, 205.0);
        // Попадание, а не рассылка «клик снаружи»: overlay захватил мышь.
        assert_eq!(tree.mouse_captor, Some(spy_id));
        let pos = log.lock().unwrap().expect("overlay must receive MouseDown");
        assert!(
            (pos.x - 125.0).abs() < 1e-3 && (pos.y - 125.0).abs() < 1e-3,
            "expected (125, 125), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    #[test]
    fn composition_scroll_inside_panzoom() {
        let (spy, log) = SpyTarget::new(Size::new(800.0, 600.0));
        let scroll = ScrollView::new().child(spy);
        let zoom_sig = use_signal(2.0_f32);
        let pan_sig = use_signal(Point::zero());
        let viewport = PanZoomViewport::new()
            .pan(pan_sig)
            .zoom(zoom_sig)
            .zoom_range(0.1, 10.0)
            .child(scroll);
        let (mut tree, root_id, _w) = build_and_layout(Box::new(viewport));
        click_at(&mut tree, root_id, 200.0, 200.0);
        let pos = log.lock().unwrap();
        assert!(
            pos.is_some(),
            "spy must receive MouseDown through ScrollView+PanZoom"
        );
        let p = pos.unwrap();
        assert!(
            (p.x - 100.0).abs() < 1.0 && (p.y - 100.0).abs() < 1.0,
            "expected ~(100, 100), got ({}, {})",
            p.x,
            p.y
        );
    }

    /// Вьюпорт не в начале окна: отрисовка, события и `screen_to_world`
    /// в одной модели — экран = начало вьюпорта + мир × масштаб + сдвиг.
    #[test]
    fn flex_collapse_below_stacks_children_when_narrow() {
        let place = |w: f32| {
            let (a, _) = SpyTarget::new(Size::new(120.0, 30.0));
            let (b, _) = SpyTarget::new(Size::new(120.0, 30.0));
            let flex = crate::widgets::Flex::row().gap(8.0).collapse_below(400.0).child(a).child(b);
            let widget: Box<dyn Widget> = Box::new(flex);
            let mut tree = ElementTree::new();
            let root_id = tree.insert(widget.create_element(), None);
            widget.mount(&mut tree, root_id);
            tree.layout(root_id, Constraints::loose(Size::new(w, 600.0)));
            let kids = tree.children_of(root_id).to_vec();
            let ra = tree.get(kids[0]).unwrap().bounds();
            let rb = tree.get(kids[1]).unwrap().bounds();
            (ra, rb)
        };
        let (a, b) = place(800.0);
        assert_eq!(a.origin.y, b.origin.y, "широко — в ряд");
        assert!(b.origin.x >= a.origin.x + 120.0);
        let (a, b) = place(300.0);
        assert_eq!(a.origin.x, b.origin.x, "узко — колонкой");
        assert!(b.origin.y >= a.origin.y + 30.0, "{a:?} {b:?}");
    }

    #[test]
    fn horizontal_scroll_strip_takes_content_height() {
        let (strip_item, _) = SpyTarget::new(Size::new(500.0, 30.0));
        let (below, _) = SpyTarget::new(Size::new(100.0, 100.0));
        let col = crate::widgets::Column::new()
            .child(crate::widgets::ScrollView::new().horizontal().child(strip_item))
            .child(below);
        let widget: Box<dyn Widget> = Box::new(col);
        let mut tree = ElementTree::new();
        let root_id = tree.insert(widget.create_element(), None);
        widget.mount(&mut tree, root_id);
        tree.layout(root_id, Constraints::loose(Size::new(300.0, 600.0)));
        let kids = tree.children_of(root_id).to_vec();
        let strip = tree.get(kids[0]).unwrap().bounds();
        let next = tree.get(kids[1]).unwrap().bounds();
        assert_eq!(strip.size.height, 30.0, "полоса вбок — по высоте содержимого");
        assert_eq!(next.origin.y, 30.0, "сосед сразу под полосой: {next:?}");
    }

    #[test]
    fn hit_test_viewport_offset_in_window() {
        let (spy, log) = SpyTarget::new(Size::new(600.0, 500.0));
        let viewport = PanZoomViewport::new()
            .pan(use_signal(Point::new(10.0, 20.0)))
            .zoom(use_signal(2.0_f32))
            .zoom_range(0.1, 10.0)
            .child(spy);
        let padded = crate::widgets::Padding::symmetric(100.0, 50.0).child(viewport);
        let (mut tree, root_id, _w) = build_and_layout(Box::new(padded));
        // мир (60, 40) → экран (100 + 10 + 120, 50 + 20 + 80)
        click_at(&mut tree, root_id, 230.0, 150.0);
        let pos = log.lock().unwrap().expect("spy must receive MouseDown");
        assert!(
            (pos.x - 160.0).abs() < 1e-3 && (pos.y - 90.0).abs() < 1e-3,
            "expected layout (100+60, 50+40), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    #[test]
    fn regression_zoom_one_with_pan() {
        let (widget, log) = make_panzoom_with_spy(1.0, Point::new(50.0, 30.0));
        let (mut tree, root_id, _w) = build_and_layout(widget);
        click_at(&mut tree, root_id, 150.0, 130.0);
        let pos = log.lock().unwrap().expect("spy must receive MouseDown");
        assert!(
            (pos.x - 100.0).abs() < 1e-3 && (pos.y - 100.0).abs() < 1e-3,
            "regression: expected (100, 100), got ({}, {})",
            pos.x,
            pos.y
        );
    }

    #[test]
    fn regression_no_transforms() {
        let (spy, log) = SpyTarget::new(Size::new(800.0, 600.0));
        let (mut tree, root_id, _w) = build_and_layout(Box::new(spy));
        click_at(&mut tree, root_id, 110.0, 110.0);
        let pos = log
            .lock()
            .unwrap()
            .expect("regression: spy without transforms");
        assert!(
            (pos.x - 110.0).abs() < 1e-3 && (pos.y - 110.0).abs() < 1e-3,
            "regression: identity transform must pass screen coords through"
        );
    }

    #[test]
    fn mouse_up_captor_through_scale() {
        let (widget, log) = make_panzoom_with_spy(2.0, Point::zero());
        let (mut tree, root_id, _w) = build_and_layout(widget);
        click_at(&mut tree, root_id, 220.0, 220.0);
        let _ = tree.handle_event(
            root_id,
            &Event::MouseUp {
                button: MouseButton::Left,
                position: Point::new(400.0, 400.0),
            },
        );
        assert!(log.lock().unwrap().is_some());
    }

    #[test]
    fn accumulated_event_transform_identity_for_plain_tree() {
        let (spy, _log) = SpyTarget::new(Size::new(800.0, 600.0));
        let (tree, root_id, _w) = build_and_layout(Box::new(spy));

        let mut id = root_id;
        loop {
            let next = tree
                .elements
                .get(&id)
                .and_then(|n| n.children.first().copied());
            match next {
                Some(c) => id = c,
                None => break,
            }
        }
        let (s, k) = tree.accumulated_event_transform(id);
        assert_eq!(s.x, 0.0);
        assert_eq!(s.y, 0.0);
        assert!((k - 1.0).abs() < 1e-6);
    }

    #[test]
    fn accumulated_event_transform_zoom_only() {
        let (widget, _log) = make_panzoom_with_spy(2.0, Point::zero());
        let (tree, root_id, _w) = build_and_layout(widget);

        let child = tree
            .elements
            .get(&root_id)
            .and_then(|n| n.children.first().copied())
            .expect("PanZoom must have a child");
        let (s, k) = tree.accumulated_event_transform(child);
        assert!((k - 2.0).abs() < 1e-3, "expected K=2, got {}", k);
        assert!(
            s.x.abs() < 1e-3 && s.y.abs() < 1e-3,
            "expected S=(0,0), got ({}, {})",
            s.x,
            s.y
        );
    }

    fn double_click_at(tree: &mut ElementTree, root_id: ElementId, x: f32, y: f32) -> EventResult {
        tree.handle_event(
            root_id,
            &Event::DoubleClick {
                button: MouseButton::Left,
                position: Point::new(x, y),
            },
        )
    }

    /// Двойной клик по пункту выпадающего списка внутри плавающего окна:
    /// первое нажатие выбрало пункт и закрыло попап, второе синтезируется как
    /// DoubleClick, цель первого нажатия его игнорирует. Событие не должно
    /// проваливаться сквозь окно-оверлей к таблице под ним.
    #[test]
    fn double_click_fallback_respects_overlay_stack() {
        let (table, _log, table_dbl) = SpyTarget::with_double_click(Size::new(800.0, 600.0));
        let (mut tree, root_id, _w) = build_and_layout(Box::new(table));

        // «Окно» — оверлей поверх всей таблицы; MouseDown принимает,
        // DoubleClick вне своих (нулевых) границ игнорирует, как Dropdown
        // после закрытия попапа.
        let (window, _wlog) = SpyTarget::new(Size::zero());
        let window_id = tree.insert(window.create_element(), Some(root_id));
        tree.register_overlay(
            window_id,
            Rect::new(Point::zero(), Size::new(800.0, 600.0)),
            false,
        );
        tree.last_mousedown_element = Some(window_id);

        let r = double_click_at(&mut tree, root_id, 300.0, 200.0);
        assert!(
            !r.is_handled(),
            "никто под оверлеем не должен получить DoubleClick"
        );
        assert_eq!(
            *table_dbl.lock().unwrap(),
            0,
            "DoubleClick не должен проваливаться сквозь оверлей к таблице"
        );
    }

    /// Без оверлеев фолбэк по-прежнему доносит DoubleClick по позиции —
    /// например, когда первый клик пересобрал поддерево и цель исчезла.
    #[test]
    fn double_click_fallback_reaches_element_by_position() {
        let (table, _log, table_dbl) = SpyTarget::with_double_click(Size::new(800.0, 600.0));
        let (mut tree, root_id, _w) = build_and_layout(Box::new(table));
        tree.last_mousedown_element = Some(ElementId::new());

        let r = double_click_at(&mut tree, root_id, 300.0, 200.0);
        assert!(r.is_handled());
        assert_eq!(*table_dbl.lock().unwrap(), 1);
    }

    fn pen_at(x: f32, y: f32) -> crate::input::PenSample {
        crate::input::PenSample::new(Point::new(x, y)).with_pressure(0.5)
    }

    /// Штрих пером: локальные координаты (через PanZoom), захват — движение
    /// за краем цели идёт ей же, `Up` снимает захват.
    #[test]
    fn pen_stroke_is_captured_and_local() {
        use crate::input::{PenPhase, PenTracker};
        let (spy, _log, pen) = SpyTarget::with_pen(Size::new(300.0, 300.0));
        let viewport = PanZoomViewport::new()
            .pan(use_signal(Point::new(0.0, 0.0)))
            .zoom(use_signal(2.0_f32))
            .zoom_range(0.1, 10.0)
            .child(spy);
        let (mut tree, root, _w) = build_and_layout(Box::new(viewport));
        let mut tr = PenTracker::new();
        tree.handle_pen(root, &mut tr, PenPhase::Down, pen_at(100.0, 100.0));
        assert!(tree.mouse_captor.is_some());
        // 700 / 2 = 350 — за краем цели (300), но штрих её.
        tree.handle_pen(root, &mut tr, PenPhase::Move, pen_at(700.0, 100.0));
        tree.handle_pen(root, &mut tr, PenPhase::Up, pen_at(700.0, 100.0));
        assert!(tree.mouse_captor.is_none());
        let got = pen.lock().unwrap().clone();
        let phases: Vec<_> = got.iter().map(|(p, _)| *p).collect();
        assert_eq!(phases, [PenPhase::Down, PenPhase::Move, PenPhase::Up]);
        let (_, first) = got[0];
        assert!(
            (first.x - 50.0).abs() < 1e-3 && (first.y - 50.0).abs() < 1e-3,
            "{first:?}"
        );
        assert!((got[1].1.x - 350.0).abs() < 1e-3, "{:?}", got[1].1);
    }

    /// Цель без пера получает штрих как мышь.
    #[test]
    fn pen_falls_back_to_mouse() {
        use crate::input::{PenPhase, PenTracker};
        let (spy, log) = SpyTarget::new(Size::new(300.0, 300.0));
        let (mut tree, root, _w) = build_and_layout(Box::new(spy));
        let mut tr = PenTracker::new();
        tree.handle_pen(root, &mut tr, PenPhase::Down, pen_at(40.0, 60.0));
        assert!(tr.is_mouse_fallback());
        assert_eq!(*log.lock().unwrap(), Some(Point::new(40.0, 60.0)));
        assert!(tree.mouse_captor.is_some(), "MouseDown взят — захват мыши");
        tree.handle_pen(root, &mut tr, PenPhase::Up, pen_at(40.0, 60.0));
        assert!(tree.mouse_captor.is_none());
        assert!(!tr.is_down());
    }
}

/// `SYNGUI_TRACE_KEYS` читается один раз, а не на каждое поглощённое нажатие.
fn trace_keys() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SYNGUI_TRACE_KEYS").is_some())
}

#[cfg(test)]
mod nested_scrollbar_tests {
    use crate::core::Point;
    use crate::input::{Event, MouseButton};
    use crate::testing::TestHarness;
    use crate::widgets::data::{ListItem, ListView};
    use crate::widgets::{Column, ScrollView};

    /// Список со своей полосой прокрутки внутри прокручиваемого окна: нажатие
    /// на полосе списка достаётся списку, а не внешней области (раньше
    /// внешняя перехватывала его — полосу списка нельзя было тянуть).
    #[test]
    fn inner_list_scrollbar_wins() {
        let items: Vec<ListItem> = (0..100)
            .map(|i| ListItem::new(format!("строка {i}")))
            .collect();
        // Сверху — отступ: ползунок внешней области остаётся выше списка,
        // нажатие попадает только в её полосу.
        let page = Column::new()
            .child(ListView::new(vec![ListItem::new("шапка")]).height(300.0))
            .child(ListView::new(items).height(200.0))
            .child(ListView::new(vec![ListItem::new("хвост")]).height(2000.0));
        let mut h = TestHarness::new(Box::new(ScrollView::new().vertical().child(page)));
        h.layout(300.0, 400.0);
        let list = h.find_by_type_name("ListView")[1];
        let b = h.element_bounds(list);
        let pos = Point::new(b.origin.x + b.size.width - 3.0, b.origin.y + 20.0);
        h.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: pos,
        });
        assert_eq!(h.tree.press_owner, Some(list), "нажатие досталось списку");
        h.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: pos,
        });
    }
}

#[cfg(test)]
mod multi_touch_tests {
    use crate::core::Point;
    use crate::input::Event;
    use crate::testing::TestHarness;
    use crate::widgets::input::Slider;
    use crate::widgets::Column;
    use std::sync::{Arc, Mutex};

    /// Два пальца ведут два слайдера: отпускание второго не отнимает у первого его слайдер, а
    /// движения первого за границами своего слайдера (над вторым) достаются ему же.
    #[test]
    fn each_finger_keeps_its_captor() {
        let a = Arc::new(Mutex::new(Vec::<f32>::new()));
        let b = Arc::new(Mutex::new(Vec::<f32>::new()));
        let (la, lb) = (a.clone(), b.clone());
        let page = Column::new()
            .child(
                Slider::new()
                    .range(0.0, 100.0)
                    .width(200.0)
                    .on_change(move |v| la.lock().unwrap().push(v)),
            )
            .child(
                Slider::new()
                    .range(0.0, 100.0)
                    .width(200.0)
                    .on_change(move |v| lb.lock().unwrap().push(v)),
            );
        let mut h = TestHarness::new(Box::new(page));
        h.layout(300.0, 400.0);
        let sliders = h.find_by_type_name("Slider");
        let (ra, rb) = (h.element_bounds(sliders[0]), h.element_bounds(sliders[1]));
        let pa = Point::new(ra.origin.x + 20.0, ra.origin.y + ra.size.height / 2.0);
        let pb = Point::new(rb.origin.x + 20.0, rb.origin.y + rb.size.height / 2.0);
        h.send_event(&Event::TouchStart {
            id: 1,
            position: pa,
        });
        h.send_event(&Event::TouchStart {
            id: 2,
            position: pb,
        });
        h.send_event(&Event::TouchEnd {
            id: 2,
            position: pb,
        });
        b.lock().unwrap().clear();
        a.lock().unwrap().clear();
        // Палец 1 ушёл вниз, на второй слайдер, и вправо.
        h.send_event(&Event::TouchMove {
            id: 1,
            position: Point::new(rb.origin.x + 150.0, pb.y),
        });
        assert!(
            !a.lock().unwrap().is_empty(),
            "первый слайдер ведёт свой палец"
        );
        assert!(
            b.lock().unwrap().is_empty(),
            "второй слайдер чужой палец не трогает"
        );
    }
}
