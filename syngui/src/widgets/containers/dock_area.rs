//! Док-панели в духе IDE: дерево из разделителей ([`SplitView`]) и групп
//! вкладок. Вкладку можно перетащить в другую группу (в центр — добавить к
//! её вкладкам, к краю — разрезать группу и встать рядом) и закрыть.
//!
//! Раскладка живёт в [`DockState`] (сигнал, `Copy`); приложение сохраняет
//! её через [`DockState::spec`] и восстанавливает [`DockState::new`].
//! Содержимое панелей строит замыкание [`DockArea::content`] по id панели.
//!
//! У внешних краёв всей области (всех четырёх) — узкие полосы
//! [`EDGE_ZONE`]: брошенная туда вкладка встаёт во всю высоту (ширину)
//! области, а не делит одну группу ([`DockState::move_to_edge`]).
//!
//! Перестраивание идёт по частям: смена активной вкладки перестраивает только
//! тело своей группы, перенос/закрытие — всё дерево.
//!
//! Классы для MSS (встроенные стили — `styles/dock_area.mss`):
//! `dock-group`, `dock-header`, `dock-tab` (+ `active`), `dock-tab-title`,
//! `dock-tab-close`, `dock-body`, `dock-drop-hint`, `dock-split`, `dock-empty`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::core::Size;
use crate::signal::{use_signal, RwSignal};
use crate::widget::{Text, Widget, WidgetExt};
use crate::widgets::containers::{
    Column, DecoratedBox, Positioned, Reactive, Row, SplitDirection, SplitView, Stack, StackFit,
};
use crate::widgets::overlay::{ContextMenu, Draggable, DropArea, DropInfo, MenuItem};

/// Тип переноса вкладки — чужие [`DropArea`] его не принимают.
pub const DOCK_DRAG_TYPE: &str = "syngui-dock-panel";

/// Куда бросили вкладку относительно группы.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// Ширина полосы у внешнего края док-области, где бросок кладёт панель во
/// всю высоту (ширину) области.
pub const EDGE_ZONE: f32 = 32.0;

/// Сверху полосы у боковых краёв не заходят на заголовки вкладок — там
/// бросок вставляет вкладку в группу.
const EDGE_HEADER: f32 = 40.0;

/// Верхняя полоса тоньше: она лежит на заголовках вкладок, ниже неё на
/// заголовке бросок по-прежнему вставляет вкладку.
pub const EDGE_ZONE_TOP: f32 = 10.0;

/// Доля области, которую получает панель, брошенная к внешнему краю.
const EDGE_RATIO: f32 = 0.25;

impl DropZone {
    /// Зона внешнего края всей док-области по точке (`None` — не у края).
    /// Верхняя полоса — [`EDGE_ZONE_TOP`] (под ней заголовки вкладок).
    pub fn edge_from_point(x: f32, y: f32, size: Size) -> Option<Self> {
        Self::edge_in(x, y, size, [0.0; 4])
    }

    /// То же для области с внутренним отступом `inset` (слева, сверху,
    /// справа, снизу; [`DockArea::inset`]): поле отступа входит в полосу.
    pub fn edge_in(x: f32, y: f32, size: Size, inset: [f32; 4]) -> Option<Self> {
        let (w, h) = (size.width, size.height);
        let [l, t, r, b] = inset;
        if y < t + EDGE_ZONE_TOP {
            Some(DropZone::Top)
        } else if y >= h - b - EDGE_ZONE {
            Some(DropZone::Bottom)
        } else if y < t + EDGE_HEADER {
            None
        } else if x < l + EDGE_ZONE {
            Some(DropZone::Left)
        } else if x >= w - r - EDGE_ZONE {
            Some(DropZone::Right)
        } else {
            None
        }
    }

    /// Зона по точке внутри области: край — четверть размера, иначе центр.
    pub fn from_point(x: f32, y: f32, size: Size) -> Self {
        let (w, h) = (size.width.max(1.0), size.height.max(1.0));
        let (fx, fy) = (x / w, y / h);
        let edges = [
            (fx, DropZone::Left),
            (1.0 - fx, DropZone::Right),
            (fy, DropZone::Top),
            (1.0 - fy, DropZone::Bottom),
        ];
        let (d, zone) =
            edges.into_iter().fold(
                (f32::MAX, DropZone::Center),
                |a, b| if b.0 < a.0 { b } else { a },
            );
        if d < 0.25 {
            zone
        } else {
            DropZone::Center
        }
    }
}

/// Сериализуемое описание раскладки (без сигналов) — для сохранения.
#[derive(Clone, Debug, PartialEq)]
pub enum DockSpec {
    Split {
        vertical: bool,
        ratio: f32,
        first: Box<DockSpec>,
        second: Box<DockSpec>,
    },
    /// Группа вкладок. `name` непустое — именованная группа: она остаётся
    /// на месте, даже когда в ней не осталось вкладок (область документов),
    /// и в неё можно открыть панель по имени ([`DockState::open_in`]).
    Tabs {
        panels: Vec<String>,
        active: usize,
        name: String,
    },
}

impl DockSpec {
    pub fn tabs<S: Into<String>>(panels: impl IntoIterator<Item = S>) -> Self {
        DockSpec::Tabs {
            panels: panels.into_iter().map(Into::into).collect(),
            active: 0,
            name: String::new(),
        }
    }

    /// Сделать группу именованной (см. [`DockSpec::Tabs`]).
    pub fn named(self, group: impl Into<String>) -> Self {
        match self {
            DockSpec::Tabs { panels, active, .. } => DockSpec::Tabs {
                panels,
                active,
                name: group.into(),
            },
            other => other,
        }
    }

    /// Разрез слева направо.
    pub fn row(first: DockSpec, second: DockSpec, ratio: f32) -> Self {
        DockSpec::Split {
            vertical: false,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Разрез сверху вниз.
    pub fn column(first: DockSpec, second: DockSpec, ratio: f32) -> Self {
        DockSpec::Split {
            vertical: true,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        }
    }
}

static NEXT_GROUP: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
enum DockNode {
    Split {
        dir: SplitDirection,
        ratio: RwSignal<f32>,
        first: Box<DockNode>,
        second: Box<DockNode>,
    },
    Tabs(Group),
}

#[derive(Clone)]
struct Group {
    id: u64,
    name: String,
    panels: Vec<String>,
    active: RwSignal<String>,
    /// Подсказка места вставки во время переноса: зона и размер тела группы.
    hint: RwSignal<Option<(DropZone, Size)>>,
    /// Перенос над заголовком: (куда вставить, чья подсказка — индекс
    /// вкладки или `usize::MAX` для пустого места заголовка).
    insert: RwSignal<Option<(usize, usize)>>,
}

impl Group {
    fn new(panels: Vec<String>, active: usize, name: String) -> Self {
        let active = panels
            .get(active)
            .or(panels.first())
            .cloned()
            .unwrap_or_default();
        Group {
            id: NEXT_GROUP.fetch_add(1, Ordering::Relaxed),
            name,
            panels,
            active: use_signal(active),
            hint: use_signal(None),
            insert: use_signal(None),
        }
    }
}

impl DockNode {
    fn from_spec(spec: &DockSpec) -> Self {
        match spec {
            DockSpec::Split {
                vertical,
                ratio,
                first,
                second,
            } => DockNode::Split {
                dir: if *vertical {
                    SplitDirection::Vertical
                } else {
                    SplitDirection::Horizontal
                },
                ratio: use_signal(ratio.clamp(0.05, 0.95)),
                first: Box::new(Self::from_spec(first)),
                second: Box::new(Self::from_spec(second)),
            },
            DockSpec::Tabs {
                panels,
                active,
                name,
            } => DockNode::Tabs(Group::new(panels.clone(), *active, name.clone())),
        }
    }

    fn spec(&self) -> DockSpec {
        match self {
            DockNode::Split {
                dir,
                ratio,
                first,
                second,
            } => DockSpec::Split {
                vertical: *dir == SplitDirection::Vertical,
                ratio: ratio.get_untracked(),
                first: Box::new(first.spec()),
                second: Box::new(second.spec()),
            },
            DockNode::Tabs(g) => {
                let active = g.active.get_untracked();
                DockSpec::Tabs {
                    panels: g.panels.clone(),
                    active: g.panels.iter().position(|p| *p == active).unwrap_or(0),
                    name: g.name.clone(),
                }
            }
        }
    }

    fn groups<'a>(&'a self, out: &mut Vec<&'a Group>) {
        match self {
            DockNode::Split { first, second, .. } => {
                first.groups(out);
                second.groups(out);
            }
            DockNode::Tabs(g) => out.push(g),
        }
    }

    fn group_mut(&mut self, id: u64) -> Option<&mut Group> {
        match self {
            DockNode::Split { first, second, .. } => {
                first.group_mut(id).or_else(|| second.group_mut(id))
            }
            DockNode::Tabs(g) => (g.id == id).then_some(g),
        }
    }

    /// Убрать панель. Опустевшая группа исчезает, её разделитель
    /// схлопывается в соседа. `true` — пустым стал сам узел.
    fn remove(&mut self, panel: &str) -> bool {
        match self {
            DockNode::Tabs(g) => {
                if let Some(i) = g.panels.iter().position(|p| p == panel) {
                    g.panels.remove(i);
                    if g.active.get_untracked() == panel {
                        let next = g
                            .panels
                            .get(i.min(g.panels.len().saturating_sub(1)))
                            .cloned()
                            .unwrap_or_default();
                        g.active.set(next);
                    }
                }
                g.panels.is_empty() && g.name.is_empty()
            }
            DockNode::Split { first, second, .. } => {
                let first_empty = first.remove(panel);
                let second_empty = second.remove(panel);
                match (first_empty, second_empty) {
                    (true, true) => true,
                    (true, false) => {
                        *self = (**second).clone();
                        false
                    }
                    (false, true) => {
                        *self = (**first).clone();
                        false
                    }
                    (false, false) => false,
                }
            }
        }
    }

    /// Разрезать группу `id`, поставив рядом новую с панелью `panel`.
    fn split_group(&mut self, id: u64, panel: &str, zone: DropZone) -> bool {
        self.split_with(
            id,
            Group::new(vec![panel.to_string()], 0, String::new()),
            zone,
        )
    }

    /// Разрезать группу `id`, поставив рядом группу `new`.
    fn split_with(&mut self, id: u64, new: Group, zone: DropZone) -> bool {
        match self {
            DockNode::Split { first, second, .. } => {
                if first.split_with(id, new.clone(), zone) {
                    return true;
                }
                second.split_with(id, new, zone)
            }
            DockNode::Tabs(g) if g.id == id => {
                let old = DockNode::Tabs(g.clone());
                let new = DockNode::Tabs(new);
                let dir = match zone {
                    DropZone::Top | DropZone::Bottom => SplitDirection::Vertical,
                    _ => SplitDirection::Horizontal,
                };
                let (first, second) = match zone {
                    DropZone::Left | DropZone::Top => (new, old),
                    _ => (old, new),
                };
                *self = DockNode::Split {
                    dir,
                    ratio: use_signal(0.5),
                    first: Box::new(first),
                    second: Box::new(second),
                };
                true
            }
            DockNode::Tabs(_) => false,
        }
    }

    /// Убрать именованную группу целиком (с панелями); разделитель
    /// схлопывается в соседа. `true` — пустым стал сам узел.
    fn remove_group(&mut self, name: &str) -> bool {
        match self {
            DockNode::Tabs(g) => g.name == name,
            DockNode::Split { first, second, .. } => {
                match (first.remove_group(name), second.remove_group(name)) {
                    (true, true) => true,
                    (true, false) => {
                        *self = (**second).clone();
                        false
                    }
                    (false, true) => {
                        *self = (**first).clone();
                        false
                    }
                    (false, false) => false,
                }
            }
        }
    }

    /// Группа с наибольшей долей площади (по долям разделителей).
    fn largest(&self, area: f32) -> Option<(u64, f32)> {
        match self {
            DockNode::Tabs(g) => Some((g.id, area)),
            DockNode::Split {
                ratio,
                first,
                second,
                ..
            } => {
                let r = ratio.get_untracked();
                let a = first.largest(area * r);
                let b = second.largest(area * (1.0 - r));
                match (a, b) {
                    (Some(a), Some(b)) => Some(if b.1 > a.1 { b } else { a }),
                    (a, b) => a.or(b),
                }
            }
        }
    }
}

/// Раскладка док-области. `Copy`: передаётся в обработчики как есть.
#[derive(Clone, Copy)]
pub struct DockState {
    root: RwSignal<Option<DockNode>>,
    focused: RwSignal<String>,
    /// Счётчик неструктурных правок (смена активной вкладки, отпускание разделителя):
    /// будит [`spec_tracked`](Self::spec_tracked), не перестраивая дерево.
    version: RwSignal<u64>,
}

impl DockState {
    pub fn new(spec: DockSpec) -> Self {
        DockState {
            root: use_signal(Some(DockNode::from_spec(&spec))),
            focused: use_signal(String::new()),
            version: use_signal(0),
        }
    }

    /// Пометить раскладку изменённой (для подписчиков [`spec_tracked`](Self::spec_tracked)).
    fn touch(&self) {
        self.version.set(self.version.get_untracked().wrapping_add(1));
    }

    /// Последняя активированная панель (клик по вкладке, открытие, перенос).
    /// Пустая строка — ещё ни одной. Закрытая панель здесь не остаётся.
    pub fn focused(&self) -> RwSignal<String> {
        self.focused
    }

    /// Как [`spec`](Self::spec), но с подпиской на изменения раскладки (структура,
    /// смена активной вкладки и итоговые доли разделителей после отпускания) —
    /// для эффекта автосохранения.
    pub fn spec_tracked(&self) -> Option<DockSpec> {
        let _ = self.version.get();
        self.root.with(|r| r.as_ref().map(DockNode::spec))
    }

    /// Панели именованной группы (пусто — группы нет или она пуста).
    pub fn group_panels(&self, group: &str) -> Vec<String> {
        self.root.with_untracked(|r| {
            let mut groups = Vec::new();
            if let Some(r) = r {
                r.groups(&mut groups);
            }
            groups
                .iter()
                .find(|g| g.name == group)
                .map(|g| g.panels.clone())
                .unwrap_or_default()
        })
    }

    /// Открыть панель в именованной группе (уже открыта — активировать).
    /// Группы нет (закрыли, [`close_group`](Self::close_group)) — она
    /// создаётся заново слева от самой большой группы.
    pub fn open_in(&self, panel: &str, group: &str) {
        if self.activate(panel) {
            return;
        }
        let mut root = self.root.get_untracked();
        let target = root.as_ref().and_then(|r| {
            let mut groups = Vec::new();
            r.groups(&mut groups);
            groups.iter().find(|g| g.name == group).map(|g| g.id)
        });
        match (target, root.as_mut()) {
            (Some(id), Some(r)) => {
                if let Some(g) = r.group_mut(id) {
                    g.panels.push(panel.to_string());
                    g.active.set(panel.to_string());
                }
                self.focused.set(panel.to_string());
                self.root.set_always(root);
            }
            (None, Some(r)) => {
                let new = Group::new(vec![panel.to_string()], 0, group.to_string());
                if let Some((id, _)) = r.largest(1.0) {
                    r.split_with(id, new, DropZone::Left);
                }
                self.focused.set(panel.to_string());
                self.root.set_always(root);
            }
            _ => self.open(panel, None),
        }
    }

    /// Закрыть именованную группу целиком (например, пустую область
    /// документов, чтобы панели заняли её место). Следующий
    /// [`open_in`](Self::open_in) в неё создаст её снова.
    pub fn close_group(&self, group: &str) {
        let mut root = self.root.get_untracked();
        let panels = self.group_panels(group);
        if root.as_mut().is_some_and(|r| r.remove_group(group)) {
            root = None;
        }
        if panels.iter().any(|p| *p == self.focused.get_untracked()) {
            self.focused.set(String::new());
        }
        self.root.set_always(root);
    }

    /// Текущая раскладка (для сохранения). `None` — все панели закрыты.
    pub fn spec(&self) -> Option<DockSpec> {
        self.root.with_untracked(|r| r.as_ref().map(DockNode::spec))
    }

    /// Заменить раскладку целиком.
    pub fn set_spec(&self, spec: DockSpec) {
        self.root.set_always(Some(DockNode::from_spec(&spec)));
    }

    /// Все открытые панели в порядке обхода.
    pub fn panels(&self) -> Vec<String> {
        self.root.with_untracked(|r| {
            let mut groups = Vec::new();
            if let Some(r) = r {
                r.groups(&mut groups);
            }
            groups
                .iter()
                .flat_map(|g| g.panels.iter().cloned())
                .collect()
        })
    }

    pub fn contains(&self, panel: &str) -> bool {
        self.panels().iter().any(|p| p == panel)
    }

    /// Сделать панель активной в её группе. `false` — панель не открыта.
    pub fn activate(&self, panel: &str) -> bool {
        self.root.with_untracked(|r| {
            let mut groups = Vec::new();
            if let Some(r) = r {
                r.groups(&mut groups);
            }
            match groups.iter().find(|g| g.panels.iter().any(|p| p == panel)) {
                Some(g) => {
                    let changed = g.active.get_untracked() != panel;
                    g.active.set(panel.to_string());
                    self.focused.set(panel.to_string());
                    if changed {
                        self.touch();
                    }
                    true
                }
                None => false,
            }
        })
    }

    /// Открыть панель: уже открыта — активировать; иначе добавить в группу,
    /// где есть `near` (или в первую) и активировать.
    pub fn open(&self, panel: &str, near: Option<&str>) {
        if self.activate(panel) {
            return;
        }
        let mut root = self.root.get_untracked();
        match &mut root {
            None => root = Some(DockNode::from_spec(&DockSpec::tabs([panel]))),
            Some(r) => {
                let target = {
                    let mut groups = Vec::new();
                    r.groups(&mut groups);
                    near.and_then(|n| groups.iter().find(|g| g.panels.iter().any(|p| p == n)))
                        .or(groups.first())
                        .map(|g| g.id)
                };
                if let Some(g) = target.and_then(|id| r.group_mut(id)) {
                    g.panels.push(panel.to_string());
                    g.active.set(panel.to_string());
                }
            }
        }
        self.focused.set(panel.to_string());
        self.root.set_always(root);
    }

    /// Закрыть панель.
    pub fn close(&self, panel: &str) {
        let mut root = self.root.get_untracked();
        let home = root.as_ref().and_then(|r| {
            let mut groups = Vec::new();
            r.groups(&mut groups);
            groups
                .iter()
                .find(|g| g.panels.iter().any(|p| p == panel))
                .map(|g| g.id)
        });
        if root.as_mut().is_some_and(|r| r.remove(panel)) {
            root = None;
        }
        if self.focused.get_untracked() == panel {
            // фокус — на ту, что стала активной в той же группе, иначе на любую
            let next = root.as_ref().and_then(|r| {
                let mut groups = Vec::new();
                r.groups(&mut groups);
                groups.sort_by_key(|g| Some(g.id) != home);
                groups
                    .iter()
                    .map(|g| g.active.get_untracked())
                    .find(|a| !a.is_empty())
            });
            self.focused.set(next.unwrap_or_default());
        }
        self.root.set_always(root);
    }

    /// Перенести панель `panel` к группе, где стоит `near`: в центр — в ту же
    /// группу, к краю — рядом (например, два документа бок о бок).
    pub fn move_beside(&self, panel: &str, near: &str, zone: DropZone) {
        let group = self.root.with_untracked(|r| {
            let mut groups = Vec::new();
            if let Some(r) = r {
                r.groups(&mut groups);
            }
            groups
                .iter()
                .find(|g| g.panels.iter().any(|p| p == near))
                .map(|g| g.id)
        });
        if let Some(g) = group {
            self.move_panel(panel, g, zone);
        }
    }

    /// Поставить панель в группу `group` на место `index` (до вкладки с этим
    /// номером; `len` — в конец). Своя группа — перестановка, как вкладки
    /// браузера; чужая — перенос с вставкой.
    pub fn insert_panel(&self, panel: &str, group: u64, index: usize) {
        let Some(mut root) = self.root.get_untracked() else {
            return;
        };
        let own = {
            let mut groups = Vec::new();
            root.groups(&mut groups);
            let Some(target) = groups.iter().find(|g| g.id == group) else {
                return;
            };
            target.panels.iter().position(|p| p == panel)
        };
        // на своё же место — ничего
        if own.is_some_and(|o| index == o || index == o + 1) {
            return;
        }
        root.remove(panel);
        let index = if own.is_some_and(|o| o < index) {
            index - 1
        } else {
            index
        };
        if let Some(g) = root.group_mut(group) {
            let i = index.min(g.panels.len());
            g.panels.insert(i, panel.to_string());
            g.active.set(panel.to_string());
        }
        self.focused.set(panel.to_string());
        self.root.set_always(Some(root));
    }

    /// Перенести панель к внешнему краю всей области: слева/справа — во всю
    /// высоту, сверху/снизу — во всю ширину (корень дерева делится, панель
    /// получает четверть). `Center` — ничего.
    pub fn move_to_edge(&self, panel: &str, zone: DropZone) {
        if zone == DropZone::Center {
            return;
        }
        let mut root = self.root.get_untracked();
        if root.as_mut().is_some_and(|r| r.remove(panel)) {
            root = None;
        }
        let new = DockNode::Tabs(Group::new(vec![panel.to_string()], 0, String::new()));
        root = Some(match root {
            None => new,
            Some(old) => {
                let dir = match zone {
                    DropZone::Top | DropZone::Bottom => SplitDirection::Vertical,
                    _ => SplitDirection::Horizontal,
                };
                let (first, second, ratio) = match zone {
                    DropZone::Left | DropZone::Top => (new, old, EDGE_RATIO),
                    _ => (old, new, 1.0 - EDGE_RATIO),
                };
                DockNode::Split {
                    dir,
                    ratio: use_signal(ratio),
                    first: Box::new(first),
                    second: Box::new(second),
                }
            }
        });
        self.focused.set(panel.to_string());
        self.root.set_always(root);
    }

    /// Перенести панель в группу `group` (в зону `zone`).
    fn move_panel(&self, panel: &str, group: u64, zone: DropZone) {
        let Some(mut root) = self.root.get_untracked() else {
            return;
        };
        {
            let mut groups = Vec::new();
            root.groups(&mut groups);
            let Some(target) = groups.iter().find(|g| g.id == group) else {
                return;
            };
            let own = target.panels.iter().any(|p| p == panel);
            // в свою же группу: в центр — ничего, к краю единственной вкладкой — тоже
            if own && (zone == DropZone::Center || target.panels.len() == 1) {
                return;
            }
        }
        root.remove(panel);
        if zone == DropZone::Center {
            if let Some(g) = root.group_mut(group) {
                g.panels.push(panel.to_string());
                g.active.set(panel.to_string());
            }
        } else {
            root.split_group(group, panel, zone);
        }
        self.focused.set(panel.to_string());
        self.root.set_always(Some(root));
    }
}

type ContentFn = Arc<dyn Fn(&str) -> Box<dyn Widget> + Send + Sync>;
type TitleFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
type FlagFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;
type CloseFn = Arc<dyn Fn(&str) + Send + Sync>;
type HeaderTrailingFn = Arc<dyn Fn(&str, &str, &[String]) -> Option<Box<dyn Widget>> + Send + Sync>;

pub struct DockArea {
    state: DockState,
    content: ContentFn,
    title: TitleFn,
    closable: FlagFn,
    can_close: Option<FlagFn>,
    on_close: Option<CloseFn>,
    on_activate: Option<CloseFn>,
    group_closable: Option<FlagFn>,
    empty: Option<Arc<dyn Fn() -> Box<dyn Widget> + Send + Sync>>,
    group_empty: Option<Arc<dyn Fn(&str) -> Box<dyn Widget> + Send + Sync>>,
    header_trailing: Option<HeaderTrailingFn>,
    inset: [f32; 4],
}

impl DockArea {
    pub fn new(state: DockState) -> Self {
        DockArea {
            state,
            content: Arc::new(|_| Box::new(DecoratedBox::new())),
            title: Arc::new(|p| p.to_string()),
            closable: Arc::new(|_| true),
            can_close: None,
            on_close: None,
            on_activate: None,
            group_closable: None,
            empty: None,
            group_empty: None,
            header_trailing: None,
            inset: [0.0; 4],
        }
    }

    /// Внутренний отступ вокруг панелей (слева, сверху, справа, снизу).
    /// Отступ ставить здесь, а не снаружи: поле отступа входит в полосы у
    /// краёв, и курсор, доведённый до края окна, попадает в зону броска.
    pub fn inset(mut self, left: f32, top: f32, right: f32, bottom: f32) -> Self {
        self.inset = [left, top, right, bottom];
        self
    }

    /// Содержимое панели по её id.
    pub fn content(mut self, f: impl Fn(&str) -> Box<dyn Widget> + Send + Sync + 'static) -> Self {
        self.content = Arc::new(f);
        self
    }

    /// Заголовок вкладки по id панели (по умолчанию — сам id).
    pub fn title(mut self, f: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        self.title = Arc::new(f);
        self
    }

    /// Можно ли закрыть панель (по умолчанию — любую).
    pub fn closable(mut self, f: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        self.closable = Arc::new(f);
        self
    }

    /// Можно ли закрыть пустую именованную группу крестиком в её заголовке
    /// (по имени группы; по умолчанию — нельзя): пустая область документов
    /// не занимает место, когда панели нужны во всю высоту.
    pub fn group_closable(mut self, f: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        self.group_closable = Some(Arc::new(f));
        self
    }

    pub fn can_close(mut self, f: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        self.can_close = Some(Arc::new(f));
        self
    }

    pub fn on_close(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_close = Some(Arc::new(f));
        self
    }

    pub fn on_activate(mut self, f: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_activate = Some(Arc::new(f));
        self
    }

    pub fn header_trailing(
        mut self,
        f: impl Fn(&str, &str, &[String]) -> Option<Box<dyn Widget>> + Send + Sync + 'static,
    ) -> Self {
        self.header_trailing = Some(Arc::new(f));
        self
    }

    /// Что показать, когда закрыты все панели.
    pub fn empty(mut self, f: impl Fn() -> Box<dyn Widget> + Send + Sync + 'static) -> Self {
        self.empty = Some(Arc::new(f));
        self
    }

    /// Что показать в пустой именованной группе (по имени группы) —
    /// например, стартовый экран в области документов.
    pub fn group_empty(
        mut self,
        f: impl Fn(&str) -> Box<dyn Widget> + Send + Sync + 'static,
    ) -> Self {
        self.group_empty = Some(Arc::new(f));
        self
    }

    pub fn build(self) -> Stack {
        let state = self.state;
        let inset = self.inset;
        let this = Arc::new(self);
        let tree = Reactive::new(move || -> Vec<Box<dyn Widget>> {
            let root = this.state.root.get();
            vec![match root {
                Some(node) => this.node(&node),
                None => match &this.empty {
                    Some(f) => f(),
                    None => Box::new(DecoratedBox::new().class("dock-empty")),
                },
            }]
        });
        // Прозрачный слой поверх дерева: берёт перенос только у внешних краёв
        // (приоритет выше групп), остальное уходит группам под ним.
        let tree = super::Padding::only(inset[0], inset[1], inset[2], inset[3]).child(tree);
        let hint: RwSignal<Option<(DropZone, Size)>> = use_signal(None);
        let overlay = Reactive::new(move || -> Vec<Box<dyn Widget>> {
            let Some((zone, size)) = hint.get() else {
                return vec![];
            };
            // подсветка — по области панелей, без поля отступа
            let [l, t, r, b] = inset;
            let (w, h) = (
                (size.width - l - r).max(0.0),
                (size.height - t - b).max(0.0),
            );
            let (x, y, w, h) = match zone {
                DropZone::Left => (0.0, 0.0, w * EDGE_RATIO, h),
                DropZone::Right => (w * (1.0 - EDGE_RATIO), 0.0, w * EDGE_RATIO, h),
                DropZone::Top => (0.0, 0.0, w, h * EDGE_RATIO),
                DropZone::Bottom => (0.0, h * (1.0 - EDGE_RATIO), w, h * EDGE_RATIO),
                DropZone::Center => return vec![],
            };
            vec![Box::new(
                Positioned::new(DecoratedBox::new().class("dock-drop-hint"))
                    .at(l + x, t + y)
                    .dimensions(w, h),
            )]
        });
        let edges = DropArea::new()
            .accept_types(vec![DOCK_DRAG_TYPE.to_string()])
            .placeholder("")
            .priority(1)
            .pointer_transparent()
            .accept_at(move |p, size| DropZone::edge_in(p.x, p.y, size, inset).is_some())
            .on_drag_over(move |info: DropInfo| {
                let zone = DropZone::edge_in(
                    info.local_position.x,
                    info.local_position.y,
                    info.size,
                    inset,
                );
                let v = zone.map(|z| (z, info.size));
                if hint.get_untracked() != v {
                    hint.set(v);
                }
            })
            .on_drag_leave(move || hint.set(None))
            .on_drop_positioned(move |info: DropInfo| {
                hint.set(None);
                if let Some(zone) = DropZone::edge_in(
                    info.local_position.x,
                    info.local_position.y,
                    info.size,
                    inset,
                ) {
                    state.move_to_edge(&info.data.payload, zone);
                }
            })
            .child(Stack::new().fit(StackFit::Expand).child(overlay));
        Stack::new().fit(StackFit::Expand).child(tree).child(edges)
    }

    fn node(self: &Arc<Self>, node: &DockNode) -> Box<dyn Widget> {
        match node {
            DockNode::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let state = self.state;
                Box::new(
                    SplitView::new(BoxedChild(self.node(first)), BoxedChild(self.node(second)))
                        .direction(*dir)
                        .ratio_signal(*ratio)
                        .initial_ratio(ratio.get_untracked())
                        .min_size(80.0)
                        .on_resize_end(move |_| state.touch())
                        .class("dock-split"),
                )
            }
            DockNode::Tabs(g) => self.group(g.clone()),
        }
    }

    fn group(self: &Arc<Self>, g: Group) -> Box<dyn Widget> {
        let header = {
            let this = self.clone();
            let g = g.clone();
            Reactive::new(move || -> Vec<Box<dyn Widget>> {
                let active = g.active.get();
                let mut row = Row::new()
                    .gap(0.0)
                    .cross_axis_alignment(crate::layout::CrossAxisAlignment::Center);
                for (i, p) in g.panels.iter().enumerate() {
                    row = row.child(this.tab(p, *p == active, &g, i));
                }
                if g.panels.is_empty()
                    && !g.name.is_empty()
                    && this.group_closable.as_ref().is_some_and(|f| f(&g.name))
                {
                    let (state, name) = (this.state, g.name.clone());
                    row = row.child(
                        Draggable::new("syngui-dock-close", "")
                            .cursor(Some(crate::input::CursorIcon::Pointer))
                            .threshold(f32::MAX)
                            .on_click(move || state.close_group(&name))
                            .child(
                                DecoratedBox::new()
                                    .class("dock-tab dock-group-close")
                                    .child(
                                        DecoratedBox::new()
                                            .class("dock-tab-close-btn")
                                            .child(Text::new("×").class("dock-tab-close")),
                                    ),
                            ),
                    );
                }
                if let Some(trailing_fn) = &this.header_trailing {
                    if let Some(trailing) = trailing_fn(&g.name, &active, &g.panels) {
                        row = row
                            .child(DecoratedBox::new().class("grow"))
                            .child(BoxedChild(trailing));
                    }
                }
                vec![Box::new(row)]
            })
        };
        let body = {
            let this = self.clone();
            let active = g.active;
            let name = g.name.clone();
            Reactive::new(move || -> Vec<Box<dyn Widget>> {
                let panel = active.get();
                if panel.is_empty() {
                    return match &this.group_empty {
                        Some(f) => vec![f(&name)],
                        None => vec![],
                    };
                }
                vec![(this.content)(&panel)]
            })
        };
        let hint = g.hint;
        let overlay = Reactive::new(move || -> Vec<Box<dyn Widget>> {
            let Some((zone, size)) = hint.get() else {
                return vec![];
            };
            let (w, h) = (size.width, size.height);
            let (x, y, w, h) = match zone {
                DropZone::Center => (0.0, 0.0, w, h),
                DropZone::Left => (0.0, 0.0, w / 2.0, h),
                DropZone::Right => (w / 2.0, 0.0, w / 2.0, h),
                DropZone::Top => (0.0, 0.0, w, h / 2.0),
                DropZone::Bottom => (0.0, h / 2.0, w, h / 2.0),
            };
            vec![Box::new(
                Positioned::new(DecoratedBox::new().class("dock-drop-hint"))
                    .at(x, y)
                    .dimensions(w, h),
            )]
        });

        let state = self.state;
        let gid = g.id;
        let drop = DropArea::new()
            .accept_types(vec![DOCK_DRAG_TYPE.to_string()])
            .placeholder("")
            .on_drag_over(move |info: DropInfo| {
                let zone =
                    DropZone::from_point(info.local_position.x, info.local_position.y, info.size);
                hint.set(Some((zone, info.size)));
            })
            .on_drag_leave(move || hint.set(None))
            .on_drop_positioned(move |info: DropInfo| {
                hint.set(None);
                let zone =
                    DropZone::from_point(info.local_position.x, info.local_position.y, info.size);
                state.move_panel(&info.data.payload, gid, zone);
            })
            .child(
                Stack::new()
                    .fit(StackFit::Expand)
                    .child(body)
                    .child(overlay),
            );

        // Бросок на пустое место заголовка — в конец этой группы.
        let insert = g.insert;
        let count = g.panels.len();
        let header_drop = DropArea::new()
            .accept_types(vec![DOCK_DRAG_TYPE.to_string()])
            .placeholder("")
            .on_drag_over(move |_| {
                if insert.get_untracked() != Some((count, usize::MAX)) {
                    insert.set(Some((count, usize::MAX)));
                }
            })
            .on_drag_leave(move || {
                if insert.get_untracked().is_some_and(|(_, o)| o == usize::MAX) {
                    insert.set(None);
                }
            })
            .on_drop(move |d| {
                insert.set(None);
                state.insert_panel(&d.payload, gid, usize::MAX);
            })
            .child(DecoratedBox::new().class("dock-header").child(header));

        Box::new(
            DecoratedBox::new().class("dock-group").child(
                Column::new()
                    .gap(0.0)
                    .cross_axis_alignment(crate::layout::CrossAxisAlignment::Stretch)
                    .child(header_drop)
                    .child(
                        DecoratedBox::new()
                            .class("dock-body")
                            .clip(true)
                            .child(drop),
                    ),
            ),
        )
    }

    fn tab(
        self: &Arc<Self>,
        panel: &str,
        active: bool,
        g: &Group,
        index: usize,
    ) -> Box<dyn Widget> {
        let active_sig = g.active;
        let title_label = (self.title)(panel);
        let closable = (self.closable)(panel);
        let tab_row = {
            let (state, can_close, on_close, title_fn, id) = (
                self.state,
                self.can_close.clone(),
                self.on_close.clone(),
                self.title.clone(),
                panel.to_string(),
            );
            move || {
                let title_fn_inner = title_fn.clone();
                let id_for_title = id.clone();
                let mut row = Row::new()
                    .gap(6.0)
                    .cross_axis_alignment(crate::layout::CrossAxisAlignment::Center)
                    .child(DecoratedBox::new().child(move || {
                        Text::new((title_fn_inner)(&id_for_title)).class("dock-tab-title")
                    }));
                if closable {
                    let (can_close, on_close, id) =
                        (can_close.clone(), on_close.clone(), id.clone());
                    row = row.child(
                        Draggable::new("syngui-dock-close", "")
                            .cursor(Some(crate::input::CursorIcon::Pointer))
                            .threshold(f32::MAX)
                            .on_click(move || {
                                if can_close.as_ref().is_some_and(|f| !f(&id)) {
                                    return;
                                }
                                state.close(&id);
                                if let Some(f) = &on_close {
                                    f(&id);
                                }
                            })
                            .child(
                                DecoratedBox::new()
                                    .class("dock-tab-close-btn")
                                    .child(Text::new("×").class("dock-tab-close")),
                            ),
                    );
                }
                row
            }
        };
        let id = panel.to_string();
        let focused = self.state.focused;
        let insert = g.insert;
        let last = index + 1 == g.panels.len();
        let body = move || {
            let mark = match insert.get() {
                Some((at, _)) if at == index => " drop-before",
                Some((at, _)) if last && at > index => " drop-after",
                _ => "",
            };
            DecoratedBox::new()
                .class(format!(
                    "{}{mark}",
                    if active {
                        "dock-tab active"
                    } else {
                        "dock-tab"
                    }
                ))
                .child(tab_row())
        };
        let state_click = self.state;
        let on_activate = self.on_activate.clone();
        let drag = Draggable::new(DOCK_DRAG_TYPE, panel)
            .cursor(None)
            .label(title_label)
            .on_click(move || {
                let changed = active_sig.get_untracked() != id;
                active_sig.set(id.clone());
                focused.set(id.clone());
                if changed {
                    state_click.touch();
                }
                if let Some(f) = &on_activate {
                    f(&id);
                }
            })
            .child(body);
        // бросок на вкладку: левая половина — до неё, правая — после
        let state = self.state;
        let gid = g.id;
        let at = move |info: &DropInfo| {
            if info.local_position.x < info.size.width / 2.0 {
                index
            } else {
                index + 1
            }
        };
        let drop_tab = DropArea::new()
            .accept_types(vec![DOCK_DRAG_TYPE.to_string()])
            .placeholder("")
            .on_drag_over(move |info: DropInfo| {
                let v = Some((at(&info), index));
                if insert.get_untracked() != v {
                    insert.set(v);
                }
            })
            .on_drag_leave(move || {
                if insert.get_untracked().is_some_and(|(_, o)| o == index) {
                    insert.set(None);
                }
            })
            .on_drop_positioned(move |info: DropInfo| {
                insert.set(None);
                state.insert_panel(&info.data.payload, gid, at(&info));
            })
            .child(drag);

        let left_targets: Vec<String> = g.panels[..index]
            .iter()
            .filter(|p| (self.closable)(p))
            .cloned()
            .collect();
        let right_targets: Vec<String> = g.panels[index + 1..]
            .iter()
            .filter(|p| (self.closable)(p))
            .cloned()
            .collect();
        let other_targets: Vec<String> = g
            .panels
            .iter()
            .enumerate()
            .filter(|(i, p)| *i != index && (self.closable)(p))
            .map(|(_, p)| p.clone())
            .collect();
        let all_targets: Vec<String> = g
            .panels
            .iter()
            .filter(|p| (self.closable)(p))
            .cloned()
            .collect();
        let self_target = panel.to_string();

        let menu_items = vec![
            MenuItem::new("close", dock_tr("Close tab", "Закрыть вкладку")).disabled(!closable),
            MenuItem::new("close_others", dock_tr("Close other tabs", "Закрыть другие"))
                .disabled(other_targets.is_empty()),
            MenuItem::new("close_left", dock_tr("Close tabs to the left", "Закрыть вкладки слева"))
                .disabled(left_targets.is_empty()),
            MenuItem::new("close_right", dock_tr("Close tabs to the right", "Закрыть вкладки справа"))
                .disabled(right_targets.is_empty()),
            MenuItem::separator(),
            MenuItem::new("close_all", dock_tr("Close all tabs", "Закрыть все вкладки"))
                .disabled(all_targets.is_empty()),
        ];

        let can_close = self.can_close.clone();
        let on_close = self.on_close.clone();
        Box::new(
            ContextMenu::new()
                .items(menu_items)
                .on_select(move |action| {
                    let targets: Vec<String> = match action {
                        "close" if closable => vec![self_target.clone()],
                        "close_others" => other_targets.clone(),
                        "close_left" => left_targets.clone(),
                        "close_right" => right_targets.clone(),
                        "close_all" => all_targets.clone(),
                        _ => Vec::new(),
                    };
                    close_panel_batch(state, &targets, &can_close, &on_close);
                })
                .child(drop_tab),
        )
    }
}

fn close_panel_batch(
    state: DockState,
    targets: &[String],
    can_close: &Option<FlagFn>,
    on_close: &Option<CloseFn>,
) {
    for pid in targets {
        if can_close.as_ref().is_some_and(|f| !f(pid)) {
            continue;
        }
        state.close(pid);
        if let Some(f) = on_close {
            f(pid);
        }
    }
}

fn dock_tr(en: &'static str, ru: &'static str) -> &'static str {
    #[cfg(feature = "i18n")]
    {
        if crate::i18n::language().base() == "ru" {
            ru
        } else {
            en
        }
    }
    #[cfg(not(feature = "i18n"))]
    {
        let _ = en;
        ru
    }
}

/// `SplitView::new` принимает `impl Widget`; обёртка передаёт уже
/// упакованный виджет без лишнего уровня в дереве элементов.
struct BoxedChild(Box<dyn Widget>);

impl Widget for BoxedChild {
    fn create_element(&self) -> Box<dyn crate::widget::Element> {
        self.0.create_element()
    }
    fn can_update(&self, other: &dyn std::any::Any) -> bool {
        self.0.can_update(other)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self.0.as_any()
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self.0.as_any_mut()
    }
    fn mount(&self, tree: &mut crate::widget::ElementTree, parent_id: crate::widget::ElementId) {
        self.0.mount(tree, parent_id)
    }
    fn child_widgets(&self) -> Vec<&dyn Widget> {
        self.0.child_widgets()
    }
    // Классы, inline-стили и ключ — тоже от обёрнутого: иначе при обновлении
    // на месте (перенос вкладки, закрытие группы) у элементов стирались
    // `dock-group`/`dock-split` — пропадал фон-карточка, разделитель синий.
    fn widget_classes(&self) -> &[String] {
        self.0.widget_classes()
    }
    fn widget_inline_styles(&self) -> &[(String, crate::mss::StyleValue)] {
        self.0.widget_inline_styles()
    }
    fn widget_key(&self) -> Option<u64> {
        self.0.widget_key()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> DockState {
        DockState::new(DockSpec::row(
            DockSpec::tabs(["a", "b"]),
            DockSpec::tabs(["c"]),
            0.3,
        ))
    }

    fn gid(s: &DockState, panel: &str) -> u64 {
        s.root.with_untracked(|r| {
            let mut gs = Vec::new();
            r.as_ref().unwrap().groups(&mut gs);
            gs.iter()
                .find(|g| g.panels.iter().any(|p| p == panel))
                .unwrap()
                .id
        })
    }

    #[test]
    fn zones() {
        let s = Size::new(400.0, 200.0);
        assert_eq!(DropZone::from_point(200.0, 100.0, s), DropZone::Center);
        assert_eq!(DropZone::from_point(10.0, 100.0, s), DropZone::Left);
        assert_eq!(DropZone::from_point(395.0, 100.0, s), DropZone::Right);
        assert_eq!(DropZone::from_point(200.0, 5.0, s), DropZone::Top);
        assert_eq!(DropZone::from_point(200.0, 195.0, s), DropZone::Bottom);
    }

    #[test]
    fn edge_zones() {
        let s = Size::new(400.0, 200.0);
        assert_eq!(
            DropZone::edge_from_point(5.0, 100.0, s),
            Some(DropZone::Left)
        );
        assert_eq!(
            DropZone::edge_from_point(395.0, 100.0, s),
            Some(DropZone::Right)
        );
        assert_eq!(
            DropZone::edge_from_point(200.0, 195.0, s),
            Some(DropZone::Bottom)
        );
        assert_eq!(
            DropZone::edge_from_point(200.0, 4.0, s),
            Some(DropZone::Top)
        );
        assert_eq!(DropZone::edge_from_point(5.0, 4.0, s), Some(DropZone::Top));
        // заголовки вкладок ниже верхней полосы и середина — не край
        assert_eq!(DropZone::edge_from_point(5.0, 20.0, s), None);
        assert_eq!(DropZone::edge_from_point(200.0, 20.0, s), None);
        assert_eq!(DropZone::edge_from_point(200.0, 100.0, s), None);
        // с отступом поле входит в полосу
        let pad = [8.0, 0.0, 8.0, 0.0];
        assert_eq!(
            DropZone::edge_in(399.0, 100.0, s, pad),
            Some(DropZone::Right)
        );
        assert_eq!(
            DropZone::edge_in(400.0 - 8.0 - EDGE_ZONE + 1.0, 100.0, s, pad),
            Some(DropZone::Right)
        );
        assert_eq!(
            DropZone::edge_in(400.0 - 8.0 - EDGE_ZONE - 1.0, 100.0, s, pad),
            None
        );
    }

    #[test]
    fn move_to_edge_full_height() {
        // слева «a,b», справа сверху «c», снизу «d»; «c» — к правому краю
        let s = DockState::new(DockSpec::row(
            DockSpec::tabs(["a", "b"]),
            DockSpec::column(DockSpec::tabs(["c"]), DockSpec::tabs(["d"]), 0.6),
            0.3,
        ));
        s.move_to_edge("b", DropZone::Right);
        let Some(DockSpec::Split {
            vertical,
            ratio,
            first,
            second,
        }) = s.spec()
        else {
            panic!()
        };
        assert!(!vertical);
        assert!((ratio - 0.75).abs() < 1e-6);
        assert_eq!(*second, DockSpec::tabs(["b"]));
        assert_eq!(
            *first,
            DockSpec::row(
                DockSpec::tabs(["a"]),
                DockSpec::column(DockSpec::tabs(["c"]), DockSpec::tabs(["d"]), 0.6),
                0.3
            )
        );
        assert_eq!(s.focused().get_untracked(), "b");
        // единственную панель к краю — она же и корень
        let s = DockState::new(DockSpec::tabs(["x"]));
        s.move_to_edge("x", DropZone::Bottom);
        assert_eq!(s.spec(), Some(DockSpec::tabs(["x"])));
    }

    #[test]
    fn close_and_reopen_named_group() {
        // документы | (ИИ над терминалом); область документов пуста
        let s = DockState::new(DockSpec::row(
            DockSpec::tabs(Vec::<String>::new()).named("docs"),
            DockSpec::column(DockSpec::tabs(["ai"]), DockSpec::tabs(["term"]), 0.7),
            0.6,
        ));
        s.close_group("docs");
        assert_eq!(
            s.spec(),
            Some(DockSpec::column(
                DockSpec::tabs(["ai"]),
                DockSpec::tabs(["term"]),
                0.7
            ))
        );
        // открыли документ — область вернулась слева от самой большой группы («ai»)
        s.open_in("doc:1", "docs");
        assert_eq!(s.group_panels("docs"), ["doc:1"]);
        let Some(DockSpec::Split { first, .. }) = s.spec() else {
            panic!()
        };
        let DockSpec::Split {
            vertical,
            first,
            second,
            ..
        } = *first
        else {
            panic!()
        };
        assert!(!vertical);
        assert_eq!(
            *first,
            DockSpec::Tabs {
                panels: vec!["doc:1".into()],
                active: 0,
                name: "docs".into()
            }
        );
        assert_eq!(*second, DockSpec::tabs(["ai"]));
    }

    #[test]
    fn move_center_and_collapse() {
        let s = layout();
        s.move_panel("c", gid(&s, "a"), DropZone::Center);
        // группа «c» опустела — разделитель схлопнулся
        assert_eq!(
            s.spec(),
            Some(DockSpec::Tabs {
                panels: vec!["a".into(), "b".into(), "c".into()],
                active: 2,
                name: String::new()
            })
        );
        assert_eq!(s.focused().get_untracked(), "c");
    }

    #[test]
    fn move_to_edge_splits() {
        let s = layout();
        s.move_panel("b", gid(&s, "c"), DropZone::Bottom);
        let Some(DockSpec::Split { second, .. }) = s.spec() else {
            panic!()
        };
        let DockSpec::Split {
            vertical,
            first,
            second,
            ..
        } = *second
        else {
            panic!()
        };
        assert!(vertical);
        assert_eq!(*first, DockSpec::tabs(["c"]));
        assert_eq!(*second, DockSpec::tabs(["b"]));
        // своя единственная вкладка к своему краю — без изменений
        let before = s.spec();
        s.move_panel("b", gid(&s, "b"), DropZone::Left);
        assert_eq!(s.spec(), before);
    }

    #[test]
    fn reorder_like_browser() {
        let s = DockState::new(DockSpec::tabs(["a", "b", "c", "d"]));
        let g = gid(&s, "a");
        // «a» после «c»
        s.insert_panel("a", g, 3);
        assert_eq!(s.panels(), ["b", "c", "a", "d"]);
        // «d» в начало
        s.insert_panel("d", g, 0);
        assert_eq!(s.panels(), ["d", "b", "c", "a"]);
        // на своё место — без изменений
        s.insert_panel("b", g, 1);
        s.insert_panel("b", g, 2);
        assert_eq!(s.panels(), ["d", "b", "c", "a"]);
        // в конец
        s.insert_panel("d", g, usize::MAX);
        assert_eq!(s.panels(), ["b", "c", "a", "d"]);
        assert_eq!(s.focused().get_untracked(), "d");
    }

    #[test]
    fn insert_from_other_group() {
        let s = layout();
        s.insert_panel("c", gid(&s, "a"), 1);
        assert_eq!(
            s.spec(),
            Some(DockSpec::Tabs {
                panels: vec!["a".into(), "c".into(), "b".into()],
                active: 1,
                name: String::new()
            })
        );
    }

    #[test]
    fn open_close() {
        let s = layout();
        s.open("d", Some("c"));
        assert_eq!(s.panels(), ["a", "b", "c", "d"]);
        s.close("a");
        s.close("b");
        assert_eq!(
            s.spec(),
            Some(DockSpec::Tabs {
                panels: vec!["c".into(), "d".into()],
                active: 1,
                name: String::new()
            })
        );
        s.close("c");
        s.close("d");
        assert_eq!(s.spec(), None);
        s.open("x", None);
        assert_eq!(s.panels(), ["x"]);
    }

    #[test]
    fn move_beside_splits() {
        let s = DockState::new(DockSpec::tabs(["a", "b"]));
        s.move_beside("b", "a", DropZone::Right);
        assert_eq!(
            s.spec(),
            Some(DockSpec::row(
                DockSpec::tabs(["a"]),
                DockSpec::tabs(["b"]),
                0.5
            ))
        );
    }

    #[test]
    fn named_group_survives_empty() {
        let s = DockState::new(DockSpec::row(
            DockSpec::tabs(["tree"]),
            DockSpec::tabs(Vec::<String>::new()).named("docs"),
            0.2,
        ));
        s.open_in("doc:1", "docs");
        s.open_in("doc:2", "docs");
        assert_eq!(s.group_panels("docs"), ["doc:1", "doc:2"]);
        assert_eq!(s.focused().get_untracked(), "doc:2");
        s.close("doc:2");
        assert_eq!(s.focused().get_untracked(), "doc:1");
        s.close("doc:1");
        assert_eq!(s.focused().get_untracked(), "tree");
        // группа документов на месте, пустая
        assert_eq!(s.group_panels("docs"), Vec::<String>::new());
        assert!(matches!(s.spec(), Some(DockSpec::Split { .. })));
        s.open_in("doc:3", "docs");
        assert_eq!(s.group_panels("docs"), ["doc:3"]);
    }

    #[test]
    fn spec_tracked_notifies_on_activate_and_resize_end() {
        use crate::core::Point;
        use crate::input::{Event, MouseButton};
        use crate::signal::use_effect;
        use crate::testing::TestHarness;
        use std::sync::atomic::AtomicUsize;

        let s = layout();
        let hits = Arc::new(AtomicUsize::new(0));
        let h_eff = hits.clone();
        use_effect(move || {
            let _ = s.spec_tracked();
            h_eff.fetch_add(1, Ordering::SeqCst);
        });
        let base = hits.load(Ordering::SeqCst);
        // смена активной вкладки будит эффект
        s.activate("b");
        crate::signal::drain_and_run_effects();
        assert!(hits.load(Ordering::SeqCst) > base);
        let after_tab = hits.load(Ordering::SeqCst);

        // перетаскивание разделителя будит эффект только при отпускании
        let mut harness = TestHarness::new(Box::new(DockArea::new(s).build()));
        harness.rebuild();
        harness.layout(400.0, 200.0);
        // разделитель при ratio=0.3 на x ≈ (400-6)*0.3 + 3 ≈ 121
        harness.send_event(&Event::MouseDown {
            button: MouseButton::Left,
            position: Point::new(121.0, 100.0),
        });
        harness.send_event(&Event::MouseMove(Point::new(220.0, 100.0)));
        crate::signal::drain_and_run_effects();
        assert_eq!(hits.load(Ordering::SeqCst), after_tab);
        harness.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: Point::new(220.0, 100.0),
        });
        crate::signal::drain_and_run_effects();
        assert!(hits.load(Ordering::SeqCst) > after_tab);
        let Some(DockSpec::Split { ratio, .. }) = s.spec() else {
            panic!()
        };
        assert!(ratio > 0.5, "ratio updated: {ratio}");
    }

    #[test]
    fn close_batch_respects_can_close_and_calls_on_close() {
        let s = DockState::new(DockSpec::tabs(["a", "b", "c", "d"]));
        let closed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let c2 = closed.clone();
        let can: Option<FlagFn> = Some(Arc::new(|p| p != "b"));
        let on: Option<CloseFn> = Some(Arc::new(move |p| {
            c2.lock().unwrap().push(p.to_string());
        }));
        close_panel_batch(s, &["a".into(), "b".into(), "d".into()], &can, &on);
        assert_eq!(s.panels(), vec!["b", "c"]);
        assert_eq!(*closed.lock().unwrap(), vec!["a", "d"]);
    }
}
