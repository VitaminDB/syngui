//! Положение с остановками (detents): плеер, нижняя панель, шторка.
//!
//! Значение — `RwSignal<f32>` в единицах приложения (доля хода, пиксели…).
//! Палец ведёт значение 1:1 ([`Detents::gesture`]); отпущенное — доезжает до
//! остановки плавно: рывок — к следующей по ходу, иначе к ближайшей, но сдвиг
//! больше [`Detents::threshold`] пути до соседней — уже к ней. Остановок сколько
//! угодно; приложение само раскладывает интерфейс по значению.
//!
//! ```ignore
//! let pos = use_signal(0.0f32);
//! let sheet = Detents::new(pos);
//! // вверх — разворачивать: значение растёт, когда палец идёт вверх
//! let drag = sheet.gesture(PanAxis::Vertical, || vec![-1.0, 0.0, 1.0], move |_, _| -1.0 / span());
//! drag.child(handle)
//! ```

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use web_time::Instant;

use super::gesture_detector::{GestureDetector, PanAxis, PanUpdate};
use crate::signal::RwSignal;

/// Порог пути до соседней остановки по умолчанию (доля).
pub const DEFAULT_THRESHOLD: f32 = 0.22;
/// Скорость пальца, начиная с которой отпускание — рывок, пикс./с.
pub const FLICK_PX_PER_S: f32 = 450.0;
/// Сдвиг, после которого жест считается своим (а не касанием или жестом по другой оси), пикс.
const SLOP_PX: f32 = 12.0;

type StopsFn = Arc<dyn Fn() -> Vec<f32> + Send + Sync>;
type ScaleFn = Arc<dyn Fn(f32, f32) -> f32 + Send + Sync>;
type EnabledFn = Arc<dyn Fn() -> bool + Send + Sync>;
type SettleFn = Arc<dyn Fn(f32) + Send + Sync>;

/// Значение с остановками: ведётся пальцем, доезжает анимацией.
#[derive(Clone)]
pub struct Detents {
    value: RwSignal<f32>,
    anim_gen: Arc<AtomicU64>,
    threshold: f32,
}

impl Detents {
    /// Все `Detents` одного сигнала делят доводку: новая (с кнопки или пальцем)
    /// останавливает прежнюю, две анимации не тянут значение в разные стороны.
    pub fn new(value: RwSignal<f32>) -> Self {
        Self { value, anim_gen: shared_gen(value), threshold: DEFAULT_THRESHOLD }
    }

    /// Доля пути до соседней остановки, после которой отпущенное значение едет к ней.
    pub fn threshold(mut self, t: f32) -> Self {
        self.threshold = t.clamp(0.01, 0.99);
        self
    }

    pub fn value(&self) -> RwSignal<f32> {
        self.value
    }

    /// Остановить доводку (значение остаётся, где есть).
    pub fn cancel(&self) {
        self.anim_gen.fetch_add(1, Ordering::AcqRel);
    }

    /// Плавно довести значение до `target`. `px_per_unit` — сколько пикселей экрана
    /// в единице значения (для длительности: дальний путь — чуть дольше).
    pub fn animate_to(&self, target: f32, px_per_unit: f32) {
        let my_gen = self.anim_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let value = self.value;
        let from = value.get_untracked();
        let dist_px = ((target - from) * px_per_unit).abs();
        if dist_px < 0.5 || !crate::animation::enabled() {
            value.set(target);
            return;
        }
        let dur = settle_duration(dist_px);
        let anim_gen = self.anim_gen.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(8));
                if anim_gen.load(Ordering::Acquire) != my_gen {
                    return;
                }
                let t = (start.elapsed().as_secs_f32() / dur.as_secs_f32()).min(1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                let v = from + (target - from) * eased;
                let g = anim_gen.clone();
                crate::async_runtime::run_on_main_thread(move || {
                    if g.load(Ordering::Acquire) == my_gen && value.get_untracked() != v {
                        value.set(v);
                    }
                });
                if t >= 1.0 {
                    return;
                }
            }
        });
    }

    /// Жест по оси `axis`: каждый шаг пальца сдвигает значение на путь × `per_px(значение, шаг)`
    /// (знак задаёт направление: отрицательный — растёт, когда палец идёт вверх/влево;
    /// значение и знак шага — когда участки между остановками разной длины на экране).
    /// Значение не выходит за крайние остановки.
    pub fn gesture(
        &self,
        axis: PanAxis,
        stops: impl Fn() -> Vec<f32> + Send + Sync + 'static,
        per_px: impl Fn(f32, f32) -> f32 + Send + Sync + 'static,
    ) -> DetentsGesture {
        DetentsGesture {
            detents: self.clone(),
            axis,
            stops: Arc::new(stops),
            per_px: Arc::new(per_px),
            enabled: Arc::new(|| true),
            on_settle: None,
        }
    }
}

fn shared_gen(value: RwSignal<f32>) -> Arc<AtomicU64> {
    static GENS: Mutex<Vec<(RwSignal<f32>, Arc<AtomicU64>)>> = Mutex::new(Vec::new());
    let mut g = GENS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, a)) = g.iter().find(|(v, _)| *v == value) {
        return a.clone();
    }
    if g.len() >= 256 {
        g.remove(0);
    }
    let a = Arc::new(AtomicU64::new(0));
    g.push((value, a.clone()));
    a
}

/// Длительность доводки по пути в пикселях.
fn settle_duration(dist_px: f32) -> Duration {
    Duration::from_millis((140.0 + dist_px * 0.3).clamp(160.0, 320.0) as u64)
}

/// Куда доехать отпущенному значению. `start` — значение в начале жеста, `cur` —
/// при отпускании, `velocity` — скорость в единицах значения в секунду,
/// `flick` — скорость рывка в тех же единицах.
pub fn pick_stop(stops: &[f32], start: f32, cur: f32, velocity: f32, flick: f32, threshold: f32) -> f32 {
    let mut s: Vec<f32> = stops.iter().copied().filter(|v| v.is_finite()).collect();
    s.sort_by(|a, b| a.total_cmp(b));
    s.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let Some(&first) = s.first() else { return cur };
    let last = *s.last().unwrap();
    let eps = (last - first).abs().max(1e-6) * 1e-3;
    if velocity > flick {
        return s.iter().copied().find(|v| *v > cur + eps).unwrap_or(last);
    }
    if velocity < -flick {
        return s.iter().rev().copied().find(|v| *v < cur - eps).unwrap_or(first);
    }
    let nearest = |x: f32| s.iter().copied().min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())).unwrap_or(first);
    let here = nearest(start);
    let t = nearest(cur);
    if t != here {
        return t;
    }
    if cur > here + eps {
        let next = s.iter().copied().find(|v| *v > here + eps).unwrap_or(here);
        if cur - here > (next - here) * threshold { next } else { here }
    } else if cur < here - eps {
        let prev = s.iter().rev().copied().find(|v| *v < here - eps).unwrap_or(here);
        if here - cur > (here - prev) * threshold { prev } else { here }
    } else {
        here
    }
}

/// Жест [`Detents`]: настраивается и превращается в [`GestureDetector`] с ребёнком.
pub struct DetentsGesture {
    detents: Detents,
    axis: PanAxis,
    stops: StopsFn,
    per_px: ScaleFn,
    enabled: EnabledFn,
    on_settle: Option<SettleFn>,
}

#[derive(Default)]
struct DragState {
    active: bool,
    skip: bool,
    start: f32,
    /// (время, путь пальца по оси) — для скорости в конце жеста.
    samples: Vec<(Instant, f32)>,
}

impl DetentsGesture {
    /// Жест работает, только пока `f` — `true` (например, не во время щипка).
    pub fn enabled(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.enabled = Arc::new(f);
        self
    }

    /// Вызывается с остановкой, к которой поехало отпущенное значение.
    pub fn on_settle(mut self, f: impl Fn(f32) + Send + Sync + 'static) -> Self {
        self.on_settle = Some(Arc::new(f));
        self
    }

    pub fn detector(self) -> GestureDetector {
        let st = Arc::new(Mutex::new(DragState::default()));
        let (s1, s2, s3) = (st.clone(), st.clone(), st);
        let Self { detents, axis, stops, per_px, enabled, on_settle } = self;
        let (d1, d2, d3) = (detents.clone(), detents.clone(), detents);
        let (stops2, stops3) = (stops.clone(), stops);
        let (px2, px3) = (per_px.clone(), per_px);
        let along = move |p: crate::core::Point| match axis {
            PanAxis::Horizontal => (p.x, p.y),
            _ => (p.y, p.x),
        };
        GestureDetector::new()
            .on_pan_start(move |_| {
                let Ok(mut d) = s1.lock() else { return };
                *d = DragState { skip: !enabled(), start: d1.value.get_untracked(), ..Default::default() };
            })
            .on_pan_update(move |u: PanUpdate| {
                let Ok(mut d) = s2.lock() else { return };
                if d.skip {
                    return;
                }
                let (main, cross) = along(u.total);
                let step = if d.active {
                    along(u.delta).0
                } else {
                    if main.abs() < SLOP_PX || main.abs() < cross.abs() * 1.2 {
                        return;
                    }
                    d.active = true;
                    // палец подхватил значение посреди доводки — с того места, где оно сейчас
                    d2.cancel();
                    d.start = d2.value.get_untracked();
                    main
                };
                let now = Instant::now();
                d.samples.push((now, main));
                d.samples.retain(|(t, _)| now.duration_since(*t) < Duration::from_millis(100));
                let s = stops2();
                let (lo, hi) = s.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
                let cur = d2.value.get_untracked();
                let v = cur + step * px2(cur, step);
                d2.value.set(if lo <= hi { v.clamp(lo, hi) } else { v });
            })
            .on_pan_end(move |_| {
                let Ok(mut d) = s3.lock() else { return };
                if !d.active {
                    return;
                }
                d.active = false;
                let cur = d3.value.get_untracked();
                let last_step = match d.samples.as_slice() {
                    [.., a, b] => b.1 - a.1,
                    _ => 0.0,
                };
                let scale = px3(cur, last_step);
                let vel_px = match (d.samples.first(), d.samples.last()) {
                    (Some(a), Some(b)) if b.0 > a.0 => (b.1 - a.1) / b.0.duration_since(a.0).as_secs_f32(),
                    _ => 0.0,
                };
                // палец остановился перед отпусканием — не рывок
                let stale = d.samples.last().is_none_or(|(t, _)| t.elapsed() > Duration::from_millis(80));
                let vel = if stale { 0.0 } else { vel_px * scale };
                let flick = FLICK_PX_PER_S * scale.abs();
                let target = pick_stop(&stops3(), d.start, cur, vel, flick, d3.threshold);
                d3.animate_to(target, if scale.abs() > 1e-9 { 1.0 / scale.abs() } else { 1.0 });
                if let Some(f) = &on_settle {
                    f(target);
                }
            })
    }

    pub fn child(self, child: impl crate::widget::Widget + 'static) -> GestureDetector {
        self.detector().child(child)
    }
}

#[cfg(test)]
mod tests {
    use super::pick_stop;

    const S: [f32; 3] = [-1.0, 0.0, 1.0];

    #[test]
    fn flick_goes_to_next_stop_in_direction() {
        assert_eq!(pick_stop(&S, 0.0, 0.05, 5.0, 1.0, 0.22), 1.0);
        assert_eq!(pick_stop(&S, 0.0, -0.05, -5.0, 1.0, 0.22), -1.0);
        // рывок с середины между остановками — к следующей по ходу, не через одну
        assert_eq!(pick_stop(&S, -1.0, -0.6, 5.0, 1.0, 0.22), 0.0);
    }

    #[test]
    fn slow_release_uses_threshold_toward_neighbour() {
        assert_eq!(pick_stop(&S, 0.0, 0.1, 0.0, 1.0, 0.22), 0.0);
        assert_eq!(pick_stop(&S, 0.0, 0.3, 0.0, 1.0, 0.22), 1.0);
        assert_eq!(pick_stop(&S, 0.0, -0.3, 0.0, 1.0, 0.22), -1.0);
        // дотянул почти до дальней — ближайшая
        assert_eq!(pick_stop(&S, -1.0, 0.9, 0.0, 1.0, 0.22), 1.0);
    }

    #[test]
    fn any_number_of_stops_unsorted() {
        let s = [300.0, 0.0, 120.0, 600.0];
        assert_eq!(pick_stop(&s, 120.0, 200.0, 0.0, 100.0, 0.22), 300.0);
        assert_eq!(pick_stop(&s, 120.0, 140.0, 0.0, 100.0, 0.22), 120.0);
        assert_eq!(pick_stop(&s, 300.0, 310.0, 900.0, 100.0, 0.22), 600.0);
    }
}
