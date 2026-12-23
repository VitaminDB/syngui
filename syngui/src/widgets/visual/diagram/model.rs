use crate::core::{Point, Rect, Size};

/// Точка решётки схемы. Координаты целые: вид не зависит от масштаба и
/// экрана, а узлы и трубы всегда попадают в сетку.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DiagramCell {
    pub x: i32,
    pub y: i32,
}

impl DiagramCell {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub const fn plus(self, by: Self) -> Self {
        Self::new(self.x + by.x, self.y + by.y)
    }

    pub fn to_px(self, cell: f32) -> Point {
        Point::new(self.x as f32 * cell, self.y as f32 * cell)
    }

    pub fn nearest(p: Point, cell: f32) -> Self {
        Self::new((p.x / cell).round() as i32, (p.y / cell).round() as i32)
    }
}

/// Сторона узла, на которую выходит порт.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagramSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl DiagramSide {
    pub(super) const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub const fn step(self) -> DiagramCell {
        match self {
            Self::Left => DiagramCell::new(-1, 0),
            Self::Right => DiagramCell::new(1, 0),
            Self::Top => DiagramCell::new(0, -1),
            Self::Bottom => DiagramCell::new(0, 1),
        }
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub const fn horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Место присоединения связи. `at` — от левого верхнего угла узла.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagramPort {
    pub name: String,
    pub at: DiagramCell,
    pub side: DiagramSide,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagramNode {
    pub id: u64,
    pub at: DiagramCell,
    pub size: DiagramCell,
    pub ports: Vec<DiagramPort>,
    /// Связи обходят узел. Подписи и рамки зон обходить не нужно.
    pub solid: bool,
    /// Лежит под связями и берётся только за край: рамка зоны не мешает
    /// двигать поле и выбирать то, что внутри неё.
    pub back: bool,
    pub resizable: bool,
}

impl DiagramNode {
    pub fn new(id: u64, at: DiagramCell, size: DiagramCell) -> Self {
        Self {
            id,
            at,
            size,
            ports: Vec::new(),
            solid: true,
            back: false,
            resizable: false,
        }
    }

    pub fn port(mut self, name: impl Into<String>, at: DiagramCell, side: DiagramSide) -> Self {
        self.ports.push(DiagramPort {
            name: name.into(),
            at,
            side,
        });
        self
    }

    pub fn solid(mut self, on: bool) -> Self {
        self.solid = on;
        self
    }

    pub fn back(mut self, on: bool) -> Self {
        self.back = on;
        self
    }

    pub fn resizable(mut self, on: bool) -> Self {
        self.resizable = on;
        self
    }

    pub fn find_port(&self, name: &str) -> Option<(DiagramCell, DiagramSide)> {
        let port = self.ports.iter().find(|p| p.name == name)?;
        Some((self.at.plus(port.at), port.side))
    }

    pub(super) fn rect(&self, cell: f32) -> Rect {
        let size = self.size.to_px(cell);
        Rect::new(self.at.to_px(cell), Size::new(size.x, size.y))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DiagramEnd {
    pub node: u64,
    pub port: String,
}

impl DiagramEnd {
    pub fn new(node: u64, port: impl Into<String>) -> Self {
        Self {
            node,
            port: port.into(),
        }
    }
}

/// Связь двух портов. Без точек изгиба трасса прокладывается сама.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagramLink {
    pub id: u64,
    pub from: DiagramEnd,
    pub to: DiagramEnd,
    pub bends: Vec<DiagramCell>,
}

impl DiagramLink {
    pub fn new(id: u64, from: DiagramEnd, to: DiagramEnd) -> Self {
        Self {
            id,
            from,
            to,
            bends: Vec::new(),
        }
    }

    pub fn bends(mut self, bends: Vec<DiagramCell>) -> Self {
        self.bends = bends;
        self
    }
}

/// Правка, которую просит сделать пользователь. Документ меняет приложение:
/// у него история, проверка и сохранение.
#[derive(Clone, Debug, PartialEq)]
pub enum DiagramEdit {
    Select(Vec<u64>),
    /// Двойной щелчок по узлу или связи.
    Open(u64),
    /// Сдвиг узлов. Связям, оба конца которых сдвинулись, приложение сдвигает
    /// и точки изгиба ([`shift_diagram_links`]).
    Move {
        ids: Vec<u64>,
        by: DiagramCell,
    },
    Resize {
        id: u64,
        size: DiagramCell,
    },
    Connect {
        from: DiagramEnd,
        to: DiagramEnd,
    },
    Bend {
        id: u64,
        bends: Vec<DiagramCell>,
    },
    Delete(Vec<u64>),
    /// Щелчок в режиме установки ([`super::Diagram::placing`]).
    Place(DiagramCell),
    /// На поле отпустили перетаскиваемые данные.
    Drop {
        at: DiagramCell,
        data: crate::input::DragData,
    },
}

/// Сдвинуть точки изгиба связей, оба конца которых среди сдвинутых узлов.
pub fn shift_diagram_links(links: &mut [DiagramLink], ids: &[u64], by: DiagramCell) {
    for link in links {
        if ids.contains(&link.from.node) && ids.contains(&link.to.node) {
            for bend in &mut link.bends {
                *bend = bend.plus(by);
            }
        }
    }
}
