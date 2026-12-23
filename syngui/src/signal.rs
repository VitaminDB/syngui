use crate::widget::ElementId;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::thread::ThreadId;

pub trait RedrawNotifier: Send + Sync {
    fn request_redraw(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EffectId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignalId(u64);

/// Плейсхолдер, который лежит в слоте, пока [`RwSignal::update`] держит
/// значение снаружи. Нужен, чтобы замыкание пользователя выполнялось без
/// активного заимствования `RUNTIME`.
struct TakenDuringUpdate;

struct SignalSlot {
    value: Box<dyn Any>,
    subscribers: HashSet<ElementId>,
    effect_subscribers: HashSet<EffectId>,
}

struct EffectSlot {
    closure: Rc<dyn Fn() -> Option<Box<dyn Fn()>>>,
    dependencies: HashSet<SignalId>,
    cleanup: Option<Box<dyn Fn()>>,
    active: bool,
}

struct SignalRuntime {
    slots: Vec<SignalSlot>,
    notifiers: Vec<Arc<dyn RedrawNotifier>>,
    dirty_elements: HashSet<ElementId>,
    tracking_stack: Vec<ElementId>,
    effects: Vec<EffectSlot>,
    pending_effect_ids: HashSet<EffectId>,
    effect_tracking: Option<EffectId>,
    element_scope_stack: Vec<ElementId>,
    element_effects: HashMap<ElementId, Vec<EffectId>>,
    /// Обратный индекс подписок: какие слоты читал элемент. Без него
    /// отписка (`begin_tracking` на каждой пересборке `Reactive`,
    /// `cleanup_element` при его удалении) перебирала ВСЕ слоты приложения,
    /// а их число растёт за сессию — пересборка ленты чата дорожала со
    /// временем.
    element_signals: HashMap<ElementId, std::collections::HashSet<usize>>,
}

impl SignalRuntime {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            notifiers: Vec::new(),
            dirty_elements: HashSet::new(),
            tracking_stack: Vec::new(),
            effects: Vec::new(),
            pending_effect_ids: HashSet::new(),
            effect_tracking: None,
            element_scope_stack: Vec::new(),
            element_effects: HashMap::new(),
            element_signals: HashMap::new(),
        }
    }
}

thread_local! {
    static RUNTIME: RefCell<SignalRuntime> = RefCell::new(SignalRuntime::new());
}

static MAIN_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();

thread_local! {
    /// Поток объявлен владельцем собственного runtime сигналов
    /// (см. [`allow_signal_reads_on_this_thread`]).
    static THREAD_OWNS_SIGNALS: Cell<bool> = const { Cell::new(false) };
}

/// Разрешить чтение сигналов в текущем потоке независимо от того, какой
/// поток стал «главным». Runtime сигналов — thread-local, поэтому поток,
/// создавший сигнал, читает его корректно; но `MAIN_THREAD_ID` достаётся
/// первому вызвавшему [`init_main_thread`], и в параллельных тестах остальные
/// потоки получали ложный панический «чтение вне главного потока».
/// Используется `TestHarness`; в приложении вызывать не нужно.
pub fn allow_signal_reads_on_this_thread() {
    THREAD_OWNS_SIGNALS.with(|c| c.set(true));
}

pub(crate) fn is_main_thread() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if THREAD_OWNS_SIGNALS.with(|c| c.get()) {
            return true;
        }
        MAIN_THREAD_ID
            .get()
            .map_or(true, |id| *id == std::thread::current().id())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn assert_main_thread_for_read<T: 'static>(method: &'static str) {
    if !is_main_thread() {
        panic!(
            "RwSignal::<{ty}>::{method}() called from non-main thread {tid:?}. \
             Signal reads must happen on the main GUI thread. \
             Either capture the value BEFORE `spawn(async move {{ … }})`, \
             or wrap the read in `run_on_main_thread(|| {{ … }})` inside the task.",
            ty = std::any::type_name::<T>(),
            method = method,
            tid = std::thread::current().id(),
        );
    }
}

#[cfg(target_arch = "wasm32")]
#[inline]
fn assert_main_thread_for_read<T: 'static>(_method: &'static str) {}

pub fn init_main_thread() {
    // Тесты крейта идут в своих потоках: снимок в одном из них объявлял бы
    // свой поток главным для всего процесса, и остальные тесты падали бы.
    #[cfg(test)]
    allow_signal_reads_on_this_thread();
    #[cfg(not(any(test, target_arch = "wasm32")))]
    {
        let _ = MAIN_THREAD_ID.set(std::thread::current().id());
    }
}

pub struct RwSignal<T> {
    id: SignalId,
    _marker: PhantomData<T>,
}

impl<T> Clone for RwSignal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for RwSignal<T> {}

impl<T> PartialEq for RwSignal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<T> Eq for RwSignal<T> {}

// SAFETY: RwSignal is just a SignalId (u64) + PhantomData<T>.
unsafe impl<T> Send for RwSignal<T> {}
unsafe impl<T> Sync for RwSignal<T> {}

impl<T: 'static + Clone> RwSignal<T> {
    pub fn get(&self) -> T {
        assert_main_thread_for_read::<T>("get");
        RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            track_read(&mut rt, self.id);
            read_slot::<T>(&rt.slots[self.id.0 as usize], "get").clone()
        })
    }

    pub fn get_untracked(&self) -> T {
        assert_main_thread_for_read::<T>("get_untracked");
        RUNTIME.with(|rt| {
            let rt = rt.borrow();
            read_slot::<T>(&rt.slots[self.id.0 as usize], "get_untracked").clone()
        })
    }

    pub fn subscribe_element(&self, element_id: ElementId) {
        RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            let idx = self.id.0 as usize;
            if idx < rt.slots.len() && rt.slots[idx].subscribers.insert(element_id) {
                rt.element_signals
                    .entry(element_id)
                    .or_default()
                    .insert(idx);
            }
        });
    }

    pub fn set(&self, new_value: T)
    where
        T: PartialEq + Send,
    {
        if is_main_thread() {
            let notifiers = RUNTIME.with(|rt| {
                let mut rt = rt.borrow_mut();
                let idx = self.id.0 as usize;
                {
                    let old = read_slot::<T>(&rt.slots[idx], "set");
                    if *old == new_value {
                        return Vec::new();
                    }
                }
                rt.slots[idx].value = Box::new(new_value);
                mark_dirty(&mut rt, idx)
            });
            request_redraws(notifiers);
        } else {
            let signal = *self;
            crate::async_runtime::run_on_main_thread_wake_only(move || {
                signal.set(new_value);
            });
        }
    }

    pub fn set_always(&self, new_value: T)
    where
        T: Send,
    {
        if is_main_thread() {
            let notifiers = RUNTIME.with(|rt| {
                let mut rt = rt.borrow_mut();
                let idx = self.id.0 as usize;
                rt.slots[idx].value = Box::new(new_value);
                mark_dirty(&mut rt, idx)
            });
            request_redraws(notifiers);
        } else {
            let signal = *self;
            crate::async_runtime::run_on_main_thread_wake_only(move || {
                signal.set_always(new_value);
            });
        }
    }

    /// Изменяет значение на месте. Замыкание выполняется **без** активного
    /// заимствования `RUNTIME`: значение на это время вынимается из слота,
    /// а обратно кладётся после возврата. Поэтому внутри `f` можно читать и
    /// писать другие сигналы, дёргать `tr!`, слать нотификации — раньше это
    /// роняло приложение паникой «RefCell already borrowed».
    ///
    /// Единственное, чего нельзя, — читать **этот же** сигнал внутри `f`:
    /// его значение сейчас у вас в руках. Такое чтение даёт понятную панику,
    /// а не диагностику про RefCell.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        debug_assert!(
            is_main_thread(),
            "RwSignal::update() called from a non-main thread. \
             Use set() or set_always() for cross-thread updates, \
             or wrap in run_on_main_thread()."
        );
        let idx = self.id.0 as usize;
        let taken: Box<T> =
            RUNTIME.with(|rt| take_slot::<T>(&mut rt.borrow_mut().slots[idx], "update"));
        // Guard возвращает значение в слот, даже если `f` запаникует:
        // иначе сигнал навсегда остался бы с плейсхолдером.
        let mut guard = UpdateGuard {
            idx,
            value: Some(taken),
        };
        f(guard.value.as_mut().expect("update value present"));
        let value = guard.value.take().expect("update value present");

        let notifiers = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            rt.slots[idx].value = value;
            mark_dirty(&mut rt, idx)
        });
        request_redraws(notifiers);
    }
}

impl<T: 'static> RwSignal<T> {
    /// Читает значение по ссылке, без клона, и подписывает текущий
    /// элемент/эффект, как [`RwSignal::get`]. Для больших значений (лента
    /// чата) это разница между «посчитать длину» и «скопировать всю историю».
    ///
    /// Как и в [`RwSignal::update`], значение на время `f` вынимается из
    /// слота, а `RUNTIME` не заимствован: внутри `f` можно читать и писать
    /// другие сигналы и дёргать `tr!`. Нельзя читать или менять **этот же**
    /// сигнал — это понятная паника, а не «RefCell already borrowed».
    /// Если `f` перезаписала этот сигнал через `set_always`, остаётся новое
    /// значение.
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        assert_main_thread_for_read::<T>("with");
        let idx = self.id.0 as usize;
        let taken: Box<T> = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            track_read(&mut rt, self.id);
            take_slot::<T>(&mut rt.slots[idx], "with")
        });
        lend(idx, taken, f)
    }

    /// [`RwSignal::with`] без подписки — аналог `get_untracked`.
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        assert_main_thread_for_read::<T>("with_untracked");
        let idx = self.id.0 as usize;
        let taken: Box<T> =
            RUNTIME.with(|rt| take_slot::<T>(&mut rt.borrow_mut().slots[idx], "with_untracked"));
        lend(idx, taken, f)
    }
}

/// Отдаёт вынутое значение в `f` и возвращает его в слот (через guard — и
/// при панике внутри `f`).
fn lend<T: 'static, R>(idx: usize, taken: Box<T>, f: impl FnOnce(&T) -> R) -> R {
    let guard = UpdateGuard {
        idx,
        value: Some(taken),
    };
    f(guard.value.as_deref().expect("with value present"))
}

/// Подписывает на сигнал элемент, который сейчас строится, и эффект,
/// который сейчас выполняется.
fn track_read(rt: &mut SignalRuntime, id: SignalId) {
    let idx = id.0 as usize;
    if let Some(&element_id) = rt.tracking_stack.last() {
        if rt.slots[idx].subscribers.insert(element_id) {
            rt.element_signals
                .entry(element_id)
                .or_default()
                .insert(idx);
        }
    }
    if let Some(effect_id) = rt.effect_tracking {
        rt.slots[idx].effect_subscribers.insert(effect_id);
        rt.effects[effect_id.0 as usize].dependencies.insert(id);
    }
}

/// Вынимает значение из слота, оставляя [`TakenDuringUpdate`]. Если слот уже
/// пуст (сигнал читают или меняют изнутри его же `update`/`with`), паникует
/// понятным сообщением `read_slot`.
fn take_slot<T: 'static>(slot: &mut SignalSlot, method: &'static str) -> Box<T> {
    let _ = read_slot::<T>(slot, method);
    std::mem::replace(&mut slot.value, Box::new(TakenDuringUpdate) as Box<dyn Any>)
        .downcast::<T>()
        .unwrap_or_else(|_| unreachable!("slot type checked by read_slot"))
}

/// Держит значение, вынутое из слота на время замыкания `update`/`with`, и
/// возвращает его на место в `Drop` — даже если замыкание запаникует, иначе
/// сигнал навсегда остался бы с плейсхолдером. Если за это время в слот
/// записали новое значение (`set_always` изнутри `with`), затирать его не
/// нужно.
struct UpdateGuard<T: 'static> {
    idx: usize,
    value: Option<Box<T>>,
}

impl<T: 'static> Drop for UpdateGuard<T> {
    fn drop(&mut self) {
        let Some(value) = self.value.take() else {
            return;
        };
        let idx = self.idx;
        let _ = RUNTIME.try_with(|rt| {
            if let Ok(mut rt) = rt.try_borrow_mut() {
                let slot = &mut rt.slots[idx];
                if slot.value.is::<TakenDuringUpdate>() {
                    slot.value = value;
                }
            }
        });
    }
}

/// Читает значение слота, различая «не тот тип» и «сигнал занят своим update».
fn read_slot<'a, T: 'static>(slot: &'a SignalSlot, method: &'static str) -> &'a T {
    if let Some(value) = slot.value.downcast_ref::<T>() {
        return value;
    }
    if slot.value.is::<TakenDuringUpdate>() {
        panic!(
            "RwSignal::<{ty}>::{method}() called from inside this signal's own update()/with(). \
             The value is currently held by that closure. Read it before update()/with(), \
             or use the reference the closure already has.",
            ty = std::any::type_name::<T>(),
        );
    }
    panic!(
        "RwSignal::<{ty}>::{method}(): signal type mismatch",
        ty = std::any::type_name::<T>()
    );
}

/// Помечает подписчиков грязными и **возвращает** нотификаторы: сам
/// `request_redraw` вызывается уже без заимствования `RUNTIME`, иначе
/// нотификатор, который читает сигналы, роняет приложение.
#[must_use = "notifiers must be run via request_redraws() after the RUNTIME borrow is dropped"]
fn mark_dirty(rt: &mut SignalRuntime, idx: usize) -> Vec<Arc<dyn RedrawNotifier>> {
    let subscribers: Vec<ElementId> = rt.slots[idx].subscribers.iter().copied().collect();
    for elem_id in subscribers {
        rt.dirty_elements.insert(elem_id);
    }
    let effect_subs: Vec<EffectId> = rt.slots[idx].effect_subscribers.iter().copied().collect();
    for eid in effect_subs {
        rt.pending_effect_ids.insert(eid);
    }
    rt.notifiers.clone()
}

fn request_redraws(notifiers: Vec<Arc<dyn RedrawNotifier>>) {
    for notifier in notifiers {
        notifier.request_redraw();
    }
}

pub fn use_signal<T: 'static + Clone>(initial: T) -> RwSignal<T> {
    RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let id = SignalId(rt.slots.len() as u64);
        rt.slots.push(SignalSlot {
            value: Box::new(initial),
            subscribers: HashSet::new(),
            effect_subscribers: HashSet::new(),
        });
        RwSignal {
            id,
            _marker: PhantomData,
        }
    })
}

/// Сколько слотов сигналов заведено в runtime потока. Слоты не
/// освобождаются, поэтому число только растёт — счётчик для замеров
/// (`perf::counters`).
pub fn signal_slot_count() -> usize {
    RUNTIME.with(|rt| rt.borrow().slots.len())
}

pub struct Memo<T> {
    compute: Box<dyn Fn() -> T>,
}

impl<T: 'static + Clone> Memo<T> {
    pub fn get(&self) -> T {
        (self.compute)()
    }
}

pub fn create_memo<T: 'static + Clone>(compute: impl Fn() -> T + 'static) -> Memo<T> {
    Memo {
        compute: Box::new(compute),
    }
}

/// Разбудить окно на перерисовку, не трогая сигналы. Нужна коду, который
/// меняет состояние вне реактивного графа, — например масштабу интерфейса
/// ([`crate::scale::set_ui_scale`]).
pub fn request_redraw() {
    let notifiers = RUNTIME.with(|rt| rt.borrow().notifiers.clone());
    request_redraws(notifiers);
}

pub fn set_notifier(notifier: Arc<dyn RedrawNotifier>) {
    RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        rt.notifiers.clear();
        rt.notifiers.push(notifier);
    });
}

pub fn add_notifier(notifier: Arc<dyn RedrawNotifier>) {
    RUNTIME.with(|rt| {
        rt.borrow_mut().notifiers.push(notifier);
    });
}

/// Главное окно: будится сигналами и служит целью `toggle_fullscreen`,
/// `set_pointer_lock` и т. п. Нотификаторы дополнительных окон
/// ([`add_window`]) остаются.
#[cfg(feature = "winit")]
pub fn set_window(window: Arc<crate::window::Window>) {
    let old = PRIMARY_WINDOW.with(|cell| cell.borrow_mut().replace(window.clone()));
    if let Some(old) = old {
        remove_window(&old);
    }
    add_notifier(window as Arc<dyn RedrawNotifier>);
}

/// Главного окна больше нет (спрятано с уничтожением на Wayland).
#[cfg(feature = "winit")]
pub fn clear_window() {
    let old = PRIMARY_WINDOW.with(|cell| cell.borrow_mut().take());
    if let Some(old) = old {
        remove_window(&old);
    }
}

/// Убрать нотификатор окна (закрытого дополнительного): runtime больше не
/// держит его `Arc` и не будит.
#[cfg(feature = "winit")]
pub fn remove_window(window: &Arc<crate::window::Window>) {
    let target = Arc::as_ptr(window) as *const ();
    RUNTIME.with(|rt| {
        rt.borrow_mut()
            .notifiers
            .retain(|n| Arc::as_ptr(n) as *const () != target);
    });
}

#[cfg(feature = "winit")]
thread_local! {
    static PRIMARY_WINDOW: std::cell::RefCell<Option<Arc<crate::window::Window>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(feature = "winit")]
pub fn primary_window() -> Option<Arc<crate::window::Window>> {
    PRIMARY_WINDOW.with(|cell| cell.borrow().clone())
}

/// Завершить приложение (как закрытие окна, но из любого кода — например,
/// по подтверждению выхода с пульта, где нет `EventContext::close_window`).
/// Цикл событий выходит на ближайшем пробуждении.
pub fn quit_app() {
    QUIT_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
    crate::async_runtime::run_on_main_thread(|| {});
}

pub(crate) static QUIT_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Переключить полноэкранный режим главного окна. В браузере — Fullscreen
/// API для canvas: вызывать из обработчика действия пользователя (клик,
/// клавиша), иначе браузер отклонит запрос.
#[cfg(feature = "winit")]
pub fn toggle_fullscreen() {
    #[cfg(target_os = "android")]
    crate::platform::android::set_fullscreen(!crate::platform::android::is_fullscreen());
    #[cfg(not(target_os = "android"))]
    if let Some(window) = primary_window() {
        let win = window.winit_window();
        let is_fs = win.fullscreen().is_some();
        win.set_fullscreen(if is_fs {
            None
        } else {
            Some(winit::window::Fullscreen::Borderless(None))
        });
        window.request_redraw();
    }
}

/// Полноэкранный режим главного окна — явно (`toggle_fullscreen` — переключить). Окна ещё нет
/// (вызов при сборке интерфейса) — повторить после создания: `run_on_main_thread`.
#[cfg(feature = "winit")]
pub fn set_fullscreen(on: bool) {
    #[cfg(not(target_os = "android"))]
    if let Some(window) = primary_window() {
        let win = window.winit_window();
        if win.fullscreen().is_some() != on {
            win.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
            window.request_redraw();
        }
    }
    // Android: строка состояния и панель навигации прячутся (по свайпу — на время),
    // окно — под вырезом камеры; безопасная область переспрашивается сама.
    #[cfg(target_os = "android")]
    crate::platform::android::set_fullscreen(on);
}

/// Включён ли полноэкранный режим главного окна (на Android — спрятаны
/// строка состояния и панель навигации).
#[cfg(feature = "winit")]
pub fn is_fullscreen() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::platform::android::is_fullscreen()
    }
    #[cfg(not(target_os = "android"))]
    {
        primary_window().is_some_and(|w| w.winit_window().fullscreen().is_some())
    }
}

/// Частота обновления монитора, на котором сейчас главное окно, в мГц (59940, 144000…);
/// `None` — окна нет или система не сообщает. Звать в главном потоке.
#[cfg(feature = "winit")]
pub fn monitor_refresh_millihertz() -> Option<u32> {
    let window = primary_window()?;
    window
        .winit_window()
        .current_monitor()?
        .refresh_rate_millihertz()
        .filter(|&r| r >= 10_000)
}

// ── Захват ввода (игры, виртуальные машины) ──────────────────────────────

#[cfg(feature = "winit")]
static POINTER_LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "winit")]
static POINTER_LOCK_STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "winit")]
thread_local! {
    static RAW_MOTION: std::cell::RefCell<Option<Box<dyn FnMut(f64, f64)>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(feature = "winit")]
pub fn set_pointer_lock(on: bool) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        use std::sync::atomic::Ordering;
        use winit::window::CursorGrabMode;
        let window = primary_window().ok_or("окна ещё нет")?;
        let win = window.winit_window();
        if on {
            let was_locked = POINTER_LOCKED.load(Ordering::SeqCst);
            let stale = POINTER_LOCK_STALE.swap(false, Ordering::SeqCst);
            if was_locked && !stale {
                win.set_cursor_visible(false);
                return Ok(());
            }
            if was_locked || stale {
                let _ = win.set_cursor_grab(CursorGrabMode::None);
            }
            win.set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| win.set_cursor_grab(CursorGrabMode::Confined))
                .map_err(|e| format!("захват указателя: {e}"))?;
            win.set_cursor_visible(false);
            POINTER_LOCKED.store(true, Ordering::SeqCst);
        } else {
            POINTER_LOCK_STALE.store(false, Ordering::SeqCst);
            if !POINTER_LOCKED.swap(false, Ordering::SeqCst) {
                return Ok(());
            }
            let _ = win.set_cursor_grab(CursorGrabMode::None);
            win.set_cursor_visible(true);
        }
        Ok(())
    }
    #[cfg(target_os = "android")]
    {
        let _ = on;
        Err("захват указателя на Android не поддерживается".into())
    }
}

#[cfg(feature = "winit")]
pub(crate) fn mark_pointer_lock_stale() {
    use std::sync::atomic::Ordering;
    if POINTER_LOCKED.load(Ordering::SeqCst) {
        POINTER_LOCK_STALE.store(true, Ordering::SeqCst);
    }
}

#[cfg(feature = "winit")]
pub(crate) fn sync_pointer_lock_on_enter() {
    #[cfg(not(target_os = "android"))]
    {
        use std::sync::atomic::Ordering;
        if !POINTER_LOCKED.load(Ordering::SeqCst) {
            return;
        }
        POINTER_LOCK_STALE.store(false, Ordering::SeqCst);
        if let Some(window) = primary_window() {
            window.winit_window().set_cursor_visible(false);
        }
    }
}

#[cfg(feature = "winit")]
pub(crate) fn reapply_pointer_lock() {
    #[cfg(not(target_os = "android"))]
    {
        use std::sync::atomic::Ordering;
        if !POINTER_LOCKED.load(Ordering::SeqCst) {
            return;
        }
        POINTER_LOCK_STALE.store(true, Ordering::SeqCst);
        let _ = set_pointer_lock(true);
    }
}

#[cfg(feature = "winit")]
pub fn pointer_locked() -> bool {
    POINTER_LOCKED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Обработчик сырых смещений мыши `(dx, dy)` в пикселях устройства, пока указатель
/// заперт: вызывается сразу на каждое событие устройства (без пакетирования по кадрам),
/// на главном потоке. `None` — снять.
#[cfg(feature = "winit")]
pub fn on_raw_motion(handler: Option<Box<dyn FnMut(f64, f64)>>) {
    RAW_MOTION.with(|c| *c.borrow_mut() = handler);
}

#[cfg(feature = "winit")]
pub(crate) fn dispatch_raw_motion(dx: f64, dy: f64) {
    if !pointer_locked() {
        return;
    }
    RAW_MOTION.with(|c| {
        if let Some(f) = c.borrow_mut().as_mut() {
            f(dx, dy);
        }
    });
}

/// Окно потеряло фокус: указатель и клавиатура возвращаются системе.
#[cfg(feature = "winit")]
pub(crate) fn release_input_capture() {
    if pointer_locked() {
        let _ = set_pointer_lock(false);
    }
    if shortcuts_inhibited() {
        let _ = inhibit_shortcuts(false);
    }
}

/// Вся клавиатура — главному окну: Alt+Tab, Super, Alt+F4 и прочие сочетания не уходят
/// композитору (Wayland, zwp_keyboard_shortcuts_inhibit_v1). `false` — вернуть.
/// Снимается сама при потере окном фокуса. Не на Wayland — ошибка.
#[cfg(feature = "winit")]
pub fn inhibit_shortcuts(on: bool) -> Result<(), String> {
    #[cfg(all(feature = "pen", target_os = "linux"))]
    {
        let window = primary_window().ok_or("окна ещё нет")?;
        crate::app::wayland_inhibit::set(window.winit_window(), on)
    }
    #[cfg(not(all(feature = "pen", target_os = "linux")))]
    {
        let _ = on;
        Err("перехват сочетаний — только на Linux/Wayland (фича pen)".into())
    }
}

/// Перехват сочетаний включён ([`inhibit_shortcuts`]).
#[cfg(feature = "winit")]
pub fn shortcuts_inhibited() -> bool {
    #[cfg(all(feature = "pen", target_os = "linux"))]
    return crate::app::wayland_inhibit::active();
    #[cfg(not(all(feature = "pen", target_os = "linux")))]
    false
}

static FORCE_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Следующий кадр отправить, даже если он не отличается от прошлого
/// (снимает флаг): коммит нужен ради состояния окна, а не картинки.
pub fn take_force_frame() -> bool {
    FORCE_FRAME.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Рамка главного окна на лету: `true` — просить у композитора системную
/// (серверную) рамку, `false` — без рамки (своя в интерфейсе). Приложению,
/// у которого раскладка меняется с шириной окна (десктоп ↔ телефон), так
/// можно отдавать управление окном композитору там, где своего заголовка нет.
#[cfg(feature = "winit")]
pub fn set_decorations(on: bool) {
    #[cfg(not(target_os = "android"))]
    if let Some(window) = primary_window() {
        let win = window.winit_window();
        if win.is_decorated() != on {
            win.set_decorations(on);
            window.request_redraw();
            // winit сперва ставит геометрию окна под свою рамку (со сдвигом
            // на заголовок), а после ответа композитора («рамка моя»)
            // исправляет её — но уходит это лишь с коммитом следующего кадра.
            // Кадр без изменений рендер пропускает, и между системной рамкой
            // и содержимым оставалась щель до первой перерисовки: несколько
            // кадров отправляем принудительно.
            std::thread::spawn(|| {
                for ms in [60u64, 200, 500] {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    crate::async_runtime::run_on_main_thread(|| {
                        FORCE_FRAME.store(true, std::sync::atomic::Ordering::Relaxed);
                        request_redraw();
                    });
                }
            });
        }
    }
    // Android: строка состояния и панель навигации прячутся (по свайпу — на время),
    // окно — под вырезом камеры; безопасная область переспрашивается сама.
    #[cfg(target_os = "android")]
    crate::platform::android::set_fullscreen(on);
}

#[cfg(feature = "winit")]
pub fn add_window(window: Arc<crate::window::Window>) {
    add_notifier(window as Arc<dyn RedrawNotifier>);
}

pub fn begin_tracking(element_id: ElementId) {
    RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        unsubscribe_element(&mut rt, element_id);
        rt.tracking_stack.push(element_id);
    });
}

/// Снять подписки элемента по обратному индексу.
fn unsubscribe_element(rt: &mut SignalRuntime, element_id: ElementId) {
    if let Some(slots) = rt.element_signals.remove(&element_id) {
        for idx in slots {
            if let Some(slot) = rt.slots.get_mut(idx) {
                slot.subscribers.remove(&element_id);
            }
        }
    }
}

pub fn end_tracking() {
    RUNTIME.with(|rt| {
        rt.borrow_mut().tracking_stack.pop();
    });
}

/// Сколько подписок числится за элементом в обратном индексе и сколько их
/// на самом деле в слотах. Числа обязаны совпадать — на этом стоит тест
/// согласованности индекса.
#[cfg(any(test, feature = "testing"))]
pub fn subscription_counts(element_id: ElementId) -> (usize, usize) {
    RUNTIME.with(|rt| {
        let rt = rt.borrow();
        let by_index = rt
            .element_signals
            .get(&element_id)
            .map_or(0, |slots| slots.len());
        let by_scan = rt
            .slots
            .iter()
            .filter(|slot| slot.subscribers.contains(&element_id))
            .count();
        (by_index, by_scan)
    })
}

pub fn has_dirty_elements() -> bool {
    RUNTIME.with(|rt| !rt.borrow().dirty_elements.is_empty())
}

pub fn dirty_element_ids() -> Vec<ElementId> {
    RUNTIME.with(|rt| rt.borrow().dirty_elements.iter().copied().collect())
}

pub fn is_element_dirty(element_id: ElementId) -> bool {
    RUNTIME.with(|rt| rt.borrow().dirty_elements.contains(&element_id))
}

pub fn clear_element_dirty(element_id: ElementId) {
    RUNTIME.with(|rt| {
        rt.borrow_mut().dirty_elements.remove(&element_id);
    });
}

pub fn mark_all_reactive_dirty() {
    let notifiers = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let all_subscribers: Vec<ElementId> = rt
            .slots
            .iter()
            .flat_map(|slot| slot.subscribers.iter().copied())
            .collect();
        for elem_id in all_subscribers {
            rt.dirty_elements.insert(elem_id);
        }
        rt.notifiers.clone()
    });
    request_redraws(notifiers);
}

/// Зовётся из `Drop` элементов. На выходе из программы элементы умирают при
/// разрушении thread-local'ов — в том числе внутри самого `RUNTIME` (дерево
/// в значениях сигналов и замыканиях эффектов) или после него. Тогда
/// `RUNTIME.with` паниковал «cannot access a Thread Local Storage value
/// during or after destruction», а паника в деструкторе TLS — это abort с
/// core dump на каждом закрытии окна. Убирать в этот момент уже нечего.
pub fn cleanup_element(element_id: ElementId) {
    let cleanups: Vec<Box<dyn Fn()>> = RUNTIME
        .try_with(|rt| {
            let Ok(mut rt) = rt.try_borrow_mut() else {
                return Vec::new();
            };
            rt.dirty_elements.remove(&element_id);
            unsubscribe_element(&mut rt, element_id);
            let mut taken: Vec<Box<dyn Fn()>> = Vec::new();
            if let Some(effect_ids) = rt.element_effects.remove(&element_id) {
                for eid in effect_ids {
                    let idx = eid.0 as usize;
                    if idx < rt.effects.len() && rt.effects[idx].active {
                        if let Some(cleanup) = rt.effects[idx].cleanup.take() {
                            taken.push(cleanup);
                        }
                        rt.effects[idx].active = false;
                        let deps: Vec<SignalId> = rt.effects[idx].dependencies.drain().collect();
                        for sig_id in deps {
                            let sig_idx = sig_id.0 as usize;
                            if sig_idx < rt.slots.len() {
                                rt.slots[sig_idx].effect_subscribers.remove(&eid);
                            }
                        }
                        rt.pending_effect_ids.remove(&eid);
                    }
                }
            }
            taken
        })
        .unwrap_or_default();
    for cleanup in cleanups {
        cleanup();
    }
}

pub fn begin_element_scope(element_id: ElementId) {
    RUNTIME.with(|rt| {
        rt.borrow_mut().element_scope_stack.push(element_id);
    });
}

pub fn end_element_scope() {
    RUNTIME.with(|rt| {
        rt.borrow_mut().element_scope_stack.pop();
    });
}

pub fn create_effect(f: impl Fn() + 'static) -> EffectId {
    create_effect_with_cleanup(move || {
        f();
        None
    })
}

/// Эффект без владельца: живёт до [`dispose_effect`], а не до удаления элемента, в построении
/// которого создан (для служб, которые лениво поднимает первый виджет, а нужны всё время).
pub fn create_detached_effect(f: impl Fn() + 'static) -> EffectId {
    let saved = RUNTIME.with(|rt| std::mem::take(&mut rt.borrow_mut().element_scope_stack));
    let id = create_effect(f);
    RUNTIME.with(|rt| rt.borrow_mut().element_scope_stack = saved);
    id
}

pub fn create_effect_with_cleanup(f: impl Fn() -> Option<Box<dyn Fn()>> + 'static) -> EffectId {
    let effect_id = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let id = EffectId(rt.effects.len() as u64);
        rt.effects.push(EffectSlot {
            closure: Rc::new(f),
            dependencies: HashSet::new(),
            cleanup: None,
            active: true,
        });
        if let Some(&owner) = rt.element_scope_stack.last() {
            rt.element_effects.entry(owner).or_default().push(id);
        }
        id
    });
    run_effect(effect_id);
    effect_id
}

struct TrackingGuard {
    saved_stack: Option<Vec<ElementId>>,
}

impl Drop for TrackingGuard {
    fn drop(&mut self) {
        let Some(saved_stack) = self.saved_stack.take() else {
            return;
        };
        let _ = RUNTIME.try_with(|rt| {
            if let Ok(mut rt) = rt.try_borrow_mut() {
                rt.effect_tracking = None;
                rt.tracking_stack = saved_stack;
            }
        });
    }
}

fn run_effect(effect_id: EffectId) {
    let prev_cleanup: Option<Box<dyn Fn()>> = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let idx = effect_id.0 as usize;
        if !rt.effects[idx].active {
            return None;
        }
        let cleanup = rt.effects[idx].cleanup.take();
        let old_deps: Vec<SignalId> = rt.effects[idx].dependencies.drain().collect();
        for sig_id in old_deps {
            let sig_idx = sig_id.0 as usize;
            if sig_idx < rt.slots.len() {
                rt.slots[sig_idx].effect_subscribers.remove(&effect_id);
            }
        }
        cleanup
    });
    if let Some(cleanup) = prev_cleanup {
        cleanup();
    }
    let still_active = RUNTIME.with(|rt| {
        let rt = rt.borrow();
        let idx = effect_id.0 as usize;
        idx < rt.effects.len() && rt.effects[idx].active
    });
    if !still_active {
        return;
    }

    // Замыкание достаётся из runtime по `Rc`, а не по сырому указателю:
    // если внутри эффекта создаётся новый эффект, `rt.effects` реаллоцируется
    // и указатель на старый буфер повисает.
    let closure = RUNTIME.with(|rt| {
        let rt = rt.borrow();
        let idx = effect_id.0 as usize;
        if idx >= rt.effects.len() || !rt.effects[idx].active {
            return None;
        }
        Some(Rc::clone(&rt.effects[idx].closure))
    });
    let Some(closure) = closure else { return };

    let saved_stack = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        rt.effect_tracking = Some(effect_id);
        std::mem::take(&mut rt.tracking_stack)
    });
    // Guard восстанавливает tracking-состояние, даже если эффект запаникует.
    let restore = TrackingGuard {
        saved_stack: Some(saved_stack),
    };
    let closure_result = closure();
    drop(restore);

    if let Some(cleanup) = closure_result {
        RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            let idx = effect_id.0 as usize;
            rt.effects[idx].cleanup = Some(cleanup);
        });
    }
}

/// Есть ли эффекты, ждущие ближайшего кадра.
pub(crate) fn effects_pending() -> bool {
    RUNTIME.with(|rt| !rt.borrow().pending_effect_ids.is_empty())
}

pub fn drain_and_run_effects() {
    loop {
        let pending: Vec<EffectId> = RUNTIME.with(|rt| {
            let mut rt = rt.borrow_mut();
            rt.pending_effect_ids.drain().collect()
        });
        if pending.is_empty() {
            break;
        }
        for eid in pending {
            run_effect(eid);
        }
    }
}

pub fn use_effect(f: impl Fn() + 'static) -> EffectId {
    create_effect(f)
}

pub fn use_effect_with_cleanup(f: impl Fn() -> Option<Box<dyn Fn()>> + 'static) -> EffectId {
    create_effect_with_cleanup(f)
}

pub fn dispose_effect(effect_id: EffectId) {
    let cleanup: Option<Box<dyn Fn()>> = RUNTIME.with(|rt| {
        let mut rt = rt.borrow_mut();
        let idx = effect_id.0 as usize;
        if idx >= rt.effects.len() || !rt.effects[idx].active {
            return None;
        }
        let cleanup = rt.effects[idx].cleanup.take();
        rt.effects[idx].active = false;
        let deps: Vec<SignalId> = rt.effects[idx].dependencies.drain().collect();
        for sig_id in deps {
            let sig_idx = sig_id.0 as usize;
            if sig_idx < rt.slots.len() {
                rt.slots[sig_idx].effect_subscribers.remove(&effect_id);
            }
        }
        rt.pending_effect_ids.remove(&effect_id);
        cleanup
    });
    if let Some(cleanup) = cleanup {
        cleanup();
    }
}
