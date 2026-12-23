/// История правок документа: отмена, повтор и слияние непрерывных правок
/// (набор текста, перетаскивание ползунка) в один шаг.
///
/// Хранит состояния целиком, поэтому отмена возвращает документ точно к
/// прежнему виду, какой бы сложной ни была правка.
#[derive(Clone, Debug, PartialEq)]
pub struct UndoHistory<T> {
    past: Vec<T>,
    now: T,
    future: Vec<T>,
    limit: usize,
    merging: Option<u64>,
}

impl<T: Clone + PartialEq> UndoHistory<T> {
    pub const DEFAULT_LIMIT: usize = 200;

    pub fn new(start: T) -> Self {
        Self {
            past: Vec::new(),
            now: start,
            future: Vec::new(),
            limit: Self::DEFAULT_LIMIT,
            merging: None,
        }
    }

    pub fn limit(mut self, steps: usize) -> Self {
        self.limit = steps.max(1);
        self
    }

    pub fn current(&self) -> &T {
        &self.now
    }

    /// Новый шаг. Правка, ничего не изменившая, шагом не становится.
    pub fn push(&mut self, next: T) -> bool {
        self.merging = None;
        self.step(next)
    }

    /// Правка из серии `key`: подряд идущие правки одной серии отменяются
    /// вместе.
    pub fn push_merged(&mut self, key: u64, next: T) -> bool {
        if self.merging == Some(key) {
            let changed = self.now != next;
            self.now = next;
            return changed;
        }
        let changed = self.step(next);
        if changed {
            self.merging = Some(key);
        }
        changed
    }

    fn step(&mut self, next: T) -> bool {
        if self.now == next {
            return false;
        }
        self.past.push(std::mem::replace(&mut self.now, next));
        if self.past.len() > self.limit {
            self.past.remove(0);
        }
        self.future.clear();
        true
    }

    pub fn undo(&mut self) -> bool {
        self.merging = None;
        let Some(before) = self.past.pop() else {
            return false;
        };
        self.future.push(std::mem::replace(&mut self.now, before));
        true
    }

    pub fn redo(&mut self) -> bool {
        self.merging = None;
        let Some(after) = self.future.pop() else {
            return false;
        };
        self.past.push(std::mem::replace(&mut self.now, after));
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Открыт другой документ: прежние шаги к нему не относятся.
    pub fn reset(&mut self, start: T) {
        *self = Self::new(start).limit(self.limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_walk_the_same_states() {
        let mut h = UndoHistory::new(0);
        for n in 1..=5 {
            assert!(h.push(n));
        }
        assert!(!h.push(5));
        for n in (0..5).rev() {
            assert!(h.undo());
            assert_eq!(*h.current(), n);
        }
        assert!(!h.undo());
        for n in 1..=5 {
            assert!(h.redo());
            assert_eq!(*h.current(), n);
        }
        assert!(!h.redo());
    }

    #[test]
    fn new_edit_drops_the_undone_ones() {
        let mut h = UndoHistory::new(0);
        h.push(1);
        h.undo();
        h.push(2);
        assert!(!h.can_redo());
        h.undo();
        assert_eq!(*h.current(), 0);
    }

    #[test]
    fn a_series_is_one_step() {
        let mut h = UndoHistory::new(0);
        h.push(1);
        for n in 2..9 {
            h.push_merged(7, n);
        }
        h.push_merged(8, 20);
        h.undo();
        assert_eq!(*h.current(), 8);
        h.undo();
        assert_eq!(*h.current(), 1);
        h.redo();
        h.push_merged(8, 9);
        h.undo();
        assert_eq!(*h.current(), 8);
    }

    #[test]
    fn old_steps_are_forgotten() {
        let mut h = UndoHistory::new(0).limit(3);
        for n in 1..=10 {
            h.push(n);
        }
        while h.undo() {}
        assert_eq!(*h.current(), 7);
    }
}
