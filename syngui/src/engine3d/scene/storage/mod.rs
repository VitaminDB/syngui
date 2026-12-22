#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId {
    pub index: u32,
    pub generation: u32,
}

impl EntityId {
    pub const INVALID: Self = Self {
        index: u32::MAX,
        generation: 0,
    };

    #[inline]
    pub fn is_valid(self) -> bool {
        self.index != u32::MAX
    }
}

#[derive(Default)]
pub struct EntityAllocator {
    generations: Vec<u32>,
    free_list: Vec<u32>,
    alive_count: usize,
}

impl EntityAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(&mut self) -> EntityId {
        self.alive_count += 1;
        if let Some(index) = self.free_list.pop() {
            EntityId {
                index,
                generation: self.generations[index as usize],
            }
        } else {
            let index = self.generations.len() as u32;
            self.generations.push(1);
            EntityId {
                index,
                generation: 1,
            }
        }
    }

    pub fn despawn(&mut self, id: EntityId) -> bool {
        let Some(gen) = self.generations.get_mut(id.index as usize) else {
            return false;
        };
        if *gen != id.generation || *gen == 0 {
            return false;
        }
        *gen = gen.wrapping_add(1).max(1);
        self.free_list.push(id.index);
        self.alive_count = self.alive_count.saturating_sub(1);
        true
    }

    pub fn is_alive(&self, id: EntityId) -> bool {
        self.generations
            .get(id.index as usize)
            .is_some_and(|&g| g == id.generation && g != 0)
    }

    pub fn alive_count(&self) -> usize {
        self.alive_count
    }
}

pub struct ComponentStorage<T> {
    sparse: Vec<u32>,
    dense_entities: Vec<EntityId>,
    dense_data: Vec<T>,
}

impl<T> Default for ComponentStorage<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ComponentStorage<T> {
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            dense_entities: Vec::new(),
            dense_data: Vec::new(),
        }
    }

    pub fn insert(&mut self, id: EntityId, value: T) -> Option<T> {
        let idx = id.index as usize;
        if idx >= self.sparse.len() {
            self.sparse.resize(idx + 1, u32::MAX);
        }
        let slot = self.sparse[idx];
        if slot != u32::MAX {
            let s = slot as usize;
            if self.dense_entities[s] == id {
                return Some(std::mem::replace(&mut self.dense_data[s], value));
            }
        }
        let dense_idx = self.dense_data.len() as u32;
        self.sparse[idx] = dense_idx;
        self.dense_entities.push(id);
        self.dense_data.push(value);
        None
    }

    pub fn get(&self, id: EntityId) -> Option<&T> {
        let slot = *self.sparse.get(id.index as usize)?;
        if slot == u32::MAX {
            return None;
        }
        let s = slot as usize;
        if self.dense_entities[s] == id {
            Some(&self.dense_data[s])
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut T> {
        let slot = *self.sparse.get(id.index as usize)?;
        if slot == u32::MAX {
            return None;
        }
        let s = slot as usize;
        if self.dense_entities[s] == id {
            Some(&mut self.dense_data[s])
        } else {
            None
        }
    }

    pub fn remove(&mut self, id: EntityId) -> Option<T> {
        let idx = id.index as usize;
        let slot = *self.sparse.get(idx)?;
        if slot == u32::MAX {
            return None;
        }
        let s = slot as usize;
        if self.dense_entities[s] != id {
            return None;
        }
        self.sparse[idx] = u32::MAX;
        let last = self.dense_data.len() - 1;
        self.dense_entities.swap_remove(s);
        let removed = self.dense_data.swap_remove(s);
        if s < last {
            let moved = self.dense_entities[s];
            self.sparse[moved.index as usize] = s as u32;
        }
        Some(removed)
    }

    pub fn iter(&self) -> impl Iterator<Item = (EntityId, &T)> {
        self.dense_entities.iter().copied().zip(self.dense_data.iter())
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut T)> {
        self.dense_entities
            .iter()
            .copied()
            .zip(self.dense_data.iter_mut())
    }

    pub fn len(&self) -> usize {
        self.dense_data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dense_data.is_empty()
    }
}
