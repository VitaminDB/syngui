use std::collections::HashMap;
use std::sync::Arc;

use super::model::{
    shift_diagram_links, DiagramCell, DiagramEdit, DiagramEnd, DiagramLink, DiagramNode,
    DiagramSide,
};
use super::{
    route, Diagram, DiagramLinkView, DiagramNodeView, EditCallback, LinkPainter, NodePainter,
};
use crate::core::canvas::CanvasContext;
use crate::core::{Color, Point, Rect, Size};
use crate::input::{CursorIcon, Event, EventResult, Key, MouseButton};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, MssFields};
use crate::render::{Border, DisplayList};
use crate::widget::context::{EventContext, EventContextExt, UpdateContext};
use crate::widget::{DirtyFlags, Element, ElementId, ElementTree, StyledElement, Widget};

/// Доли клетки: насколько близко к порту, краю и связи надо попасть.
const PORT_REACH: f32 = 0.7;
const SNAP_REACH: f32 = 1.2;
const EDGE_REACH: f32 = 0.6;
const LINK_REACH: f32 = 0.6;

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Port(DiagramEnd),
    Corner(u64),
    Node(u64),
    Link { index: usize, segment: usize },
}

enum Drag {
    Nodes {
        ids: Vec<u64>,
        pressed: u64,
        start: Point,
        by: DiagramCell,
    },
    Resize {
        id: u64,
        start: Point,
        by: DiagramCell,
    },
    Segment {
        index: usize,
        segment: usize,
        path: Vec<DiagramCell>,
        start: Point,
        by: DiagramCell,
    },
    Connect {
        from: DiagramEnd,
        now: Point,
    },
    Frame {
        start: Point,
        now: Point,
        add: bool,
    },
}

pub(super) struct DiagramElement {
    id: ElementId,
    bounds: Rect,
    classes: Vec<String>,
    dirty: DirtyFlags,
    mss: MssFields,
    var_colors: Arc<HashMap<String, Color>>,
    size: DiagramCell,
    nodes: Arc<Vec<DiagramNode>>,
    links: Arc<Vec<DiagramLink>>,
    cell: f32,
    selected: Vec<u64>,
    editable: bool,
    placing: Option<DiagramCell>,
    paint_node: Option<NodePainter>,
    paint_link: Option<LinkPainter>,
    on_edit: Option<EditCallback>,
    /// Узлы и связи с учётом незаконченного переноса и их трассы.
    shown_nodes: Arc<Vec<DiagramNode>>,
    shown_links: Arc<Vec<DiagramLink>>,
    paths: Vec<Vec<DiagramCell>>,
    /// Трассы документа без незаконченного переноса.
    settled: Vec<Vec<DiagramCell>>,
    hover: Option<Hit>,
    pointer: Option<Point>,
    drag: Option<Drag>,
}

fn clamp_shift(low: i32, high: i32, limit: i32, by: i32) -> i32 {
    by.min(limit - high).max(-low)
}

fn to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx * dx + dy * dy;
    let k = if length > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - a.x - dx * k).hypot(p.y - a.y - dy * k)
}

fn between(a: Point, b: Point) -> Rect {
    Rect::new(
        Point::new(a.x.min(b.x), a.y.min(b.y)),
        Size::new((a.x - b.x).abs(), (a.y - b.y).abs()),
    )
}

impl DiagramElement {
    pub(super) fn new(w: &Diagram) -> Self {
        let mut element = Self {
            id: ElementId::new(),
            bounds: Rect::zero(),
            classes: w.classes.clone(),
            dirty: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
            var_colors: Arc::default(),
            size: w.size,
            nodes: w.nodes.clone(),
            links: w.links.clone(),
            cell: w.cell,
            selected: w.selected.clone(),
            editable: w.editable,
            placing: w.placing,
            paint_node: w.paint_node.clone(),
            paint_link: w.paint_link.clone(),
            on_edit: w.on_edit.clone(),
            shown_nodes: w.nodes.clone(),
            shown_links: w.links.clone(),
            paths: Vec::new(),
            settled: Vec::new(),
            hover: None,
            pointer: None,
            drag: None,
        };
        element.arrange();
        element
    }

    fn send(&self, edit: DiagramEdit) {
        if let Some(callback) = &self.on_edit {
            callback(edit);
        }
    }

    fn select(&mut self, ids: Vec<u64>) {
        if self.selected != ids {
            self.selected = ids.clone();
            self.send(DiagramEdit::Select(ids));
        }
    }

    /// Пересчитать показанное: документ плюс то, что сейчас тянут.
    fn arrange(&mut self) {
        let (mut nodes, mut links) = (self.nodes.clone(), self.links.clone());
        match &self.drag {
            Some(Drag::Nodes { ids, by, .. }) if *by != DiagramCell::default() => {
                for node in Arc::make_mut(&mut nodes) {
                    if ids.contains(&node.id) {
                        node.at = node.at.plus(*by);
                    }
                }
                shift_diagram_links(Arc::make_mut(&mut links).as_mut_slice(), ids, *by);
            }
            Some(Drag::Resize { id, by, .. }) => {
                for node in Arc::make_mut(&mut nodes) {
                    if node.id == *id {
                        node.size = node.size.plus(*by);
                    }
                }
            }
            Some(Drag::Segment {
                index,
                segment,
                path,
                by,
                ..
            }) if *by != DiagramCell::default() => {
                if let Some(bends) = route::drag_segment(path, *segment, *by) {
                    if let Some(link) = Arc::make_mut(&mut links).get_mut(*index) {
                        link.bends = bends;
                    }
                }
            }
            _ => {}
        }
        self.paths = match &self.drag {
            Some(Drag::Nodes { ids, .. }) => {
                route::reroutes(self.size, &nodes, &links, &self.settled, ids)
            }
            _ => {
                self.settled = route::routes(self.size, &nodes, &links);
                self.settled.clone()
            }
        };
        self.shown_nodes = nodes;
        self.shown_links = links;
    }

    fn local(&self, p: Point) -> Point {
        Point::new(p.x - self.bounds.origin.x, p.y - self.bounds.origin.y)
    }

    fn port_near(&self, p: Point, reach: f32, skip: Option<&DiagramEnd>) -> Option<DiagramEnd> {
        let mut found: Option<(f32, DiagramEnd)> = None;
        for node in self.shown_nodes.iter() {
            for port in &node.ports {
                let at = node.at.plus(port.at).to_px(self.cell);
                let distance = (at.x - p.x).hypot(at.y - p.y);
                let nearer = found.as_ref().is_none_or(|(best, _)| distance < *best);
                if distance > reach * self.cell || !nearer {
                    continue;
                }
                let end = DiagramEnd::new(node.id, port.name.clone());
                if skip != Some(&end) {
                    found = Some((distance, end));
                }
            }
        }
        found.map(|(_, end)| end)
    }

    fn hit(&self, p: Point) -> Option<Hit> {
        if self.editable {
            for node in self.nodes.iter().filter(|n| n.resizable) {
                let corner = node.at.plus(node.size).to_px(self.cell);
                let near = (corner.x - p.x).hypot(corner.y - p.y) <= PORT_REACH * self.cell;
                if near && self.selected.contains(&node.id) {
                    return Some(Hit::Corner(node.id));
                }
            }
            if let Some(end) = self.port_near(p, PORT_REACH, None) {
                return Some(Hit::Port(end));
            }
        }
        let front = self.nodes.iter().rev().filter(|n| !n.back);
        if let Some(node) = front.into_iter().find(|n| n.rect(self.cell).contains(p)) {
            return Some(Hit::Node(node.id));
        }
        if !self.editable {
            return None;
        }
        let mut nearest: Option<(f32, Hit)> = None;
        for (index, path) in self.paths.iter().enumerate() {
            for (segment, pair) in path.windows(2).enumerate() {
                let (a, b) = (pair[0].to_px(self.cell), pair[1].to_px(self.cell));
                let distance = to_segment(p, a, b);
                if distance <= LINK_REACH * self.cell
                    && nearest.as_ref().is_none_or(|(best, _)| distance < *best)
                {
                    nearest = Some((distance, Hit::Link { index, segment }));
                }
            }
        }
        if let Some((_, hit)) = nearest {
            return Some(hit);
        }
        let reach = EDGE_REACH * self.cell;
        let on_edge = |n: &&DiagramNode| {
            let r = n.rect(self.cell);
            let outer = Rect::new(
                Point::new(r.origin.x - reach, r.origin.y - reach),
                Size::new(r.size.width + 2.0 * reach, r.size.height + 2.0 * reach),
            );
            let inside = p.x > r.origin.x + reach
                && p.x < r.max_x() - reach
                && p.y > r.origin.y + reach
                && p.y < r.max_y() - reach;
            outer.contains(p) && !inside
        };
        let mut back = self.nodes.iter().rev().filter(|n| n.back);
        back.find(on_edge).map(|n| Hit::Node(n.id))
    }

    fn cursor(&self, hit: Option<&Hit>) -> CursorIcon {
        match hit {
            _ if self.placing.is_some() => CursorIcon::Crosshair,
            Some(Hit::Port(_)) => CursorIcon::Crosshair,
            Some(Hit::Corner(_)) => CursorIcon::SeResize,
            Some(Hit::Node(_)) if self.editable => CursorIcon::Move,
            Some(Hit::Node(_)) => CursorIcon::Pointer,
            Some(Hit::Link { index, segment }) => match self.paths[*index][*segment..] {
                [a, b, ..] if a.y == b.y => CursorIcon::RowResize,
                _ => CursorIcon::ColResize,
            },
            None => CursorIcon::Default,
        }
    }

    /// Сдвиг, при котором ни один из узлов не выходит за поле.
    fn allowed(&self, ids: &[u64], by: DiagramCell) -> DiagramCell {
        let mut out = by;
        for node in self.nodes.iter().filter(|n| ids.contains(&n.id)) {
            let end = node.at.plus(node.size);
            out.x = clamp_shift(node.at.x, end.x, self.size.x, out.x);
            out.y = clamp_shift(node.at.y, end.y, self.size.y, out.y);
        }
        out
    }

    fn movable(&self) -> Vec<u64> {
        let nodes = self.nodes.iter().map(|n| n.id);
        nodes.filter(|id| self.selected.contains(id)).collect()
    }

    fn ghost(&self) -> Option<(DiagramCell, DiagramCell)> {
        let (size, p) = (self.placing?, self.pointer?);
        let half = size.to_px(self.cell / 2.0);
        let at = DiagramCell::nearest(Point::new(p.x - half.x, p.y - half.y), self.cell);
        let at = DiagramCell::new(
            at.x.min(self.size.x - size.x).max(0),
            at.y.min(self.size.y - size.y).max(0),
        );
        Some((at, size))
    }

    /// Добавить к выбору или убрать из него (Shift/Ctrl+щелчок).
    fn toggle(&mut self, id: u64) {
        let mut ids = self.selected.clone();
        let before = ids.len();
        ids.retain(|other| *other != id);
        if ids.len() == before {
            ids.push(id);
        }
        self.select(ids);
    }

    fn press(&mut self, p: Point, ctx: &EventContext) -> EventResult {
        if self.placing.is_some() {
            self.pointer = Some(p);
            if let Some((at, _)) = self.ghost() {
                self.send(DiagramEdit::Place(at));
            }
            return EventResult::Handled;
        }
        let shift = ctx.modifiers.shift;
        let add = shift || ctx.modifiers.ctrl;
        let hit = self.hit(p);
        match hit {
            None if self.editable && shift => {
                self.drag = Some(Drag::Frame {
                    start: p,
                    now: p,
                    add: ctx.modifiers.ctrl,
                });
            }
            None => return EventResult::Ignored,
            Some(Hit::Port(from)) => self.drag = Some(Drag::Connect { from, now: p }),
            Some(Hit::Corner(id)) => {
                self.drag = Some(Drag::Resize {
                    id,
                    start: p,
                    by: DiagramCell::default(),
                });
            }
            Some(Hit::Node(id)) => {
                let known = self.selected.contains(&id);
                if add && self.editable {
                    self.toggle(id);
                } else if !known {
                    self.select(vec![id]);
                }
                if self.editable && self.selected.contains(&id) {
                    self.drag = Some(Drag::Nodes {
                        ids: self.movable(),
                        pressed: id,
                        start: p,
                        by: DiagramCell::default(),
                    });
                }
            }
            Some(Hit::Link { index, .. }) if add && self.editable => {
                self.toggle(self.links[index].id);
            }
            Some(Hit::Link { index, segment }) => {
                self.select(vec![self.links[index].id]);
                self.drag = Some(Drag::Segment {
                    index,
                    segment,
                    path: self.paths[index].clone(),
                    start: p,
                    by: DiagramCell::default(),
                });
            }
        }
        EventResult::Handled
    }

    fn drag_to(&mut self, p: Point) {
        let cell = self.cell;
        let shift =
            |start: &Point| DiagramCell::nearest(Point::new(p.x - start.x, p.y - start.y), cell);
        let next = match &self.drag {
            Some(Drag::Nodes { ids, start, .. }) => self.allowed(ids, shift(start)),
            Some(Drag::Resize { id, start, .. }) => {
                let Some(node) = self.nodes.iter().find(|n| n.id == *id) else {
                    return;
                };
                let (by, room) = (shift(start), node.at.plus(node.size));
                DiagramCell::new(
                    by.x.min(self.size.x - room.x).max(1 - node.size.x),
                    by.y.min(self.size.y - room.y).max(1 - node.size.y),
                )
            }
            Some(Drag::Segment {
                start,
                path,
                segment,
                ..
            }) => {
                let (by, at) = (shift(start), path[*segment]);
                DiagramCell::new(
                    clamp_shift(at.x, at.x, self.size.x, by.x),
                    clamp_shift(at.y, at.y, self.size.y, by.y),
                )
            }
            _ => DiagramCell::default(),
        };
        let changed = match &mut self.drag {
            Some(Drag::Connect { now, .. } | Drag::Frame { now, .. }) => {
                *now = p;
                false
            }
            Some(Drag::Nodes { by, .. } | Drag::Resize { by, .. } | Drag::Segment { by, .. }) => {
                std::mem::replace(by, next) != next
            }
            None => false,
        };
        if changed {
            self.arrange();
        }
    }

    fn release(&mut self) {
        let shown_links = self.shown_links.clone();
        let Some(drag) = self.drag.take() else {
            return;
        };
        let still = DiagramCell::default();
        match drag {
            Drag::Nodes {
                ids, pressed, by, ..
            } => {
                if by != still {
                    self.send(DiagramEdit::Move { ids, by });
                } else if ids.len() > 1 && !crate::input::current_modifiers().shift {
                    self.select(vec![pressed]);
                }
            }
            Drag::Resize { id, by, .. } if by != still => {
                if let Some(node) = self.nodes.iter().find(|n| n.id == id) {
                    let size = node.size.plus(by);
                    self.send(DiagramEdit::Resize { id, size });
                }
            }
            Drag::Segment { index, by, .. } if by != still => {
                let link = &shown_links[index];
                if link.bends != self.links[index].bends {
                    self.send(DiagramEdit::Bend {
                        id: link.id,
                        bends: link.bends.clone(),
                    });
                }
            }
            Drag::Connect { from, now } => {
                if let Some(to) = self.port_near(now, SNAP_REACH, Some(&from)) {
                    self.send(DiagramEdit::Connect { from, to });
                }
            }
            Drag::Frame { start, now, add } => {
                let frame = between(start, now);
                let mut ids = if add {
                    self.selected.clone()
                } else {
                    Vec::new()
                };
                for node in self.nodes.iter() {
                    let r = node.rect(self.cell);
                    let whole = frame.contains(r.origin)
                        && frame.contains(Point::new(r.max_x(), r.max_y()));
                    if whole && !ids.contains(&node.id) {
                        ids.push(node.id);
                    }
                }
                for (link, path) in self.links.iter().zip(&self.paths) {
                    let whole =
                        !path.is_empty() && path.iter().all(|c| frame.contains(c.to_px(self.cell)));
                    if whole && !ids.contains(&link.id) {
                        ids.push(link.id);
                    }
                }
                self.select(ids);
            }
            _ => {}
        }
        self.arrange();
    }

    fn key(&mut self, key: Key, ctx: &EventContext) -> EventResult {
        if key == Key::Escape && self.drag.take().is_some() {
            self.arrange();
            return EventResult::Handled;
        }
        if key == Key::Escape && !self.selected.is_empty() {
            self.select(Vec::new());
            return EventResult::Handled;
        }
        if !self.editable || self.selected.is_empty() || ctx.modifiers.ctrl || ctx.modifiers.alt {
            return EventResult::Ignored;
        }
        let side = match key {
            Key::Delete | Key::Backspace => {
                self.send(DiagramEdit::Delete(self.selected.clone()));
                return EventResult::Handled;
            }
            Key::Left => DiagramSide::Left,
            Key::Right => DiagramSide::Right,
            Key::Up => DiagramSide::Top,
            Key::Down => DiagramSide::Bottom,
            _ => return EventResult::Ignored,
        };
        let far = if ctx.modifiers.shift { 5 } else { 1 };
        let step = side.step();
        let ids = self.movable();
        let by = self.allowed(&ids, DiagramCell::new(step.x * far, step.y * far));
        if by != DiagramCell::default() {
            self.send(DiagramEdit::Move { ids, by });
        }
        EventResult::Handled
    }

    fn draw_nodes(&self, list: &mut DisplayList, back: bool, color: Color) {
        for node in self.shown_nodes.iter().filter(|n| n.back == back) {
            let r = node.rect(self.cell);
            let origin = Point::new(
                self.bounds.origin.x + r.origin.x,
                self.bounds.origin.y + r.origin.y,
            );
            let mut ctx = self.canvas(origin, r.size);
            match &self.paint_node {
                Some(paint) => paint(
                    &mut ctx,
                    &DiagramNodeView {
                        id: node.id,
                        size: r.size,
                        cell: self.cell,
                        selected: self.selected.contains(&node.id),
                        hovered: self.hover == Some(Hit::Node(node.id)),
                    },
                ),
                None => {
                    ctx.set_color(color);
                    ctx.set_stroke_width(1.5);
                    ctx.draw_rect(0.0, 0.0, r.size.width, r.size.height);
                }
            }
            ctx.flush(list);
        }
    }

    fn canvas(&self, origin: Point, size: Size) -> CanvasContext {
        let mut ctx = CanvasContext::new(origin, size);
        ctx.set_mss_colors(
            self.mss.color,
            self.mss.background_color,
            self.mss.accent_color,
        );
        ctx.set_var_colors(self.var_colors.clone());
        ctx
    }

    fn draw_links(&self, list: &mut DisplayList, color: Color) {
        let mut ctx = self.canvas(self.bounds.origin, self.bounds.size);
        for (index, (link, path)) in self.shown_links.iter().zip(&self.paths).enumerate() {
            let points: Vec<(f32, f32)> = path
                .iter()
                .map(|at| at.to_px(self.cell))
                .map(|p| (p.x, p.y))
                .collect();
            if points.len() < 2 {
                continue;
            }
            match &self.paint_link {
                Some(paint) => paint(
                    &mut ctx,
                    &DiagramLinkView {
                        id: link.id,
                        points: &points,
                        cell: self.cell,
                        selected: self.selected.contains(&link.id),
                        hovered: matches!(self.hover, Some(Hit::Link { index: i, .. }) if i == index),
                    },
                ),
                None => {
                    ctx.set_color(color);
                    ctx.set_stroke_width(2.0);
                    ctx.stroke_path(&points, false);
                }
            }
        }
        ctx.flush(list);
    }

    fn outline(&self, list: &mut DisplayList, r: Rect, fill: Color, border: Border) {
        let r = Rect::new(
            Point::new(
                self.bounds.origin.x + r.origin.x,
                self.bounds.origin.y + r.origin.y,
            ),
            r.size,
        );
        list.push_rect_bordered(r, fill, [self.cell * 0.4; 4], border);
    }

    /// Совпадения осей у переносимых и стоящих узлов.
    fn guides(&self) -> Vec<(DiagramCell, DiagramCell)> {
        let Some(Drag::Nodes { ids, by, .. }) = &self.drag else {
            return Vec::new();
        };
        if *by == DiagramCell::default() {
            return Vec::new();
        }
        let double =
            |n: &DiagramNode| DiagramCell::new(n.at.x * 2 + n.size.x, n.at.y * 2 + n.size.y);
        let nodes = self.shown_nodes.iter().filter(|n| !n.back);
        let (moved, still): (Vec<_>, Vec<_>) = nodes.partition(|n| ids.contains(&n.id));
        let mut lines = Vec::new();
        for a in moved.into_iter().map(double) {
            for b in still.iter().copied().map(double) {
                if (a.x == b.x) != (a.y == b.y) {
                    lines.push((a, b));
                }
            }
        }
        lines
    }

    fn draw_tools(&self, list: &mut DisplayList, color: Color, accent: Color) {
        for node in self.shown_nodes.iter() {
            if self.selected.contains(&node.id) {
                let r = node.rect(self.cell);
                let pad = self.cell * 0.3;
                let r = Rect::new(
                    Point::new(r.origin.x - pad, r.origin.y - pad),
                    Size::new(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
                );
                self.outline(list, r, Color::TRANSPARENT, Border::new(1.5, accent));
            }
        }
        let mut ctx = self.canvas(self.bounds.origin, self.bounds.size);
        ctx.set_color(accent.with_alpha(accent.a * 0.7));
        ctx.set_stroke_width(1.0);
        for (a, b) in self.guides() {
            let (a, b) = (a.to_px(self.cell / 2.0), b.to_px(self.cell / 2.0));
            ctx.stroke_dashed(&[(a.x, a.y), (b.x, b.y)], 4.0, 4.0);
        }
        if self.editable && self.placing.is_none() {
            self.draw_ports(&mut ctx, color, accent);
        }
        if let Some(Drag::Connect { from, now }) = &self.drag {
            let node = self.shown_nodes.iter().find(|n| n.id == from.node);
            if let Some(start) = node.and_then(|n| n.find_port(&from.port)) {
                let path = route::toward(start, DiagramCell::nearest(*now, self.cell));
                let points: Vec<(f32, f32)> = path
                    .iter()
                    .map(|at| at.to_px(self.cell))
                    .map(|p| (p.x, p.y))
                    .collect();
                ctx.set_color(accent);
                ctx.set_stroke_width(2.0);
                ctx.stroke_path(&points, false);
            }
        }
        ctx.flush(list);
        let soft = accent.with_alpha(accent.a * 0.14);
        if let Some((at, size)) = self.ghost() {
            let size = size.to_px(self.cell);
            let r = Rect::new(at.to_px(self.cell), Size::new(size.x, size.y));
            self.outline(list, r, soft, Border::new(1.5, accent));
        }
        if let Some(Drag::Frame { start, now, .. }) = &self.drag {
            self.outline(list, between(*start, *now), soft, Border::new(1.0, accent));
        }
    }

    fn draw_ports(&self, ctx: &mut CanvasContext, color: Color, accent: Color) {
        let hovered = match &self.hover {
            Some(Hit::Port(end)) => Some(end),
            _ => None,
        };
        let (from, to) = match &self.drag {
            Some(Drag::Connect { from, now }) => {
                (Some(from), self.port_near(*now, SNAP_REACH, Some(from)))
            }
            _ => (None, None),
        };
        for node in self.shown_nodes.iter() {
            let open = from.is_some()
                || self.selected.contains(&node.id)
                || self.hover == Some(Hit::Node(node.id))
                || hovered.is_some_and(|end| end.node == node.id);
            if !open {
                continue;
            }
            for port in &node.ports {
                let is = |end: Option<&DiagramEnd>| {
                    end.is_some_and(|e| e.node == node.id && e.port == port.name)
                };
                let active = is(hovered) || is(from) || is(to.as_ref());
                let at = node.at.plus(port.at).to_px(self.cell);
                let radius = self.cell * if active { 0.55 } else { 0.35 };
                ctx.set_color(if active { accent } else { color });
                ctx.fill_circle(at.x, at.y, radius);
                if let Some(background) = self.mss.background_color {
                    ctx.set_color(background);
                    ctx.fill_circle(at.x, at.y, radius * 0.5);
                }
            }
            if node.resizable && self.selected.contains(&node.id) {
                let at = node.at.plus(node.size).to_px(self.cell);
                let half = self.cell * 0.35;
                ctx.set_color(accent);
                ctx.fill_rect(at.x - half, at.y - half, half * 2.0, half * 2.0);
            }
        }
    }
}

impl Element for DiagramElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        let Some(w) = widget.as_any().downcast_ref::<Diagram>() else {
            return;
        };
        let same = |a: &Arc<Vec<DiagramNode>>, b| Arc::ptr_eq(a, b) || a == b;
        let resized = self.size != w.size || self.cell != w.cell;
        let changed = resized || !same(&self.nodes, &w.nodes) || self.links != w.links;
        self.size = w.size;
        self.cell = w.cell;
        self.selected = w.selected.clone();
        self.editable = w.editable;
        self.placing = w.placing;
        self.paint_node = w.paint_node.clone();
        self.paint_link = w.paint_link.clone();
        self.on_edit = w.on_edit.clone();
        if changed {
            self.nodes = w.nodes.clone();
            self.links = w.links.clone();
            self.drag = None;
            self.hover = None;
            self.arrange();
        }
        if resized {
            self.mark_dirty(DirtyFlags::LAYOUT);
        }
        self.mark_dirty(DirtyFlags::RENDER);
    }

    /// Размер поля — свой: окно на него даёт `PanZoomViewport`.
    fn layout(&mut self, _constraints: Constraints) -> Size {
        let size = self.size.to_px(self.cell);
        self.bounds.size = Size::new(size.x, size.y);
        self.bounds.size
    }

    fn explicit_dimensions(&self, _width: f32, _height: f32) -> (Option<f32>, Option<f32>) {
        let size = self.size.to_px(self.cell);
        (Some(size.x), Some(size.y))
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        if let Some(background) = self.mss.background_color {
            list.push_rect(self.bounds, background, [0.0; 4]);
        }
        let color = self.mss.color.unwrap_or(Color::from_hex("#8A93A3"));
        let accent = self.mss.accent_color.unwrap_or(Color::from_hex("#4F8CFF"));
        self.draw_nodes(list, true, color);
        self.draw_links(list, color);
        self.draw_nodes(list, false, color);
        self.draw_tools(list, color, accent);
    }

    fn handle_event(&mut self, event: &Event, ctx: &mut EventContext) -> EventResult {
        match event {
            Event::MouseDown {
                button: MouseButton::Left,
                position,
            } if self.bounds.contains(*position) => {
                let result = self.press(self.local(*position), ctx);
                if result.is_handled() {
                    ctx.capture();
                    ctx.request_paint();
                }
                result
            }
            Event::DoubleClick {
                button: MouseButton::Left,
                position,
            } => {
                let id = match self.hit(self.local(*position)) {
                    Some(Hit::Node(id) | Hit::Corner(id)) => id,
                    Some(Hit::Link { index, .. }) => self.links[index].id,
                    _ => return EventResult::Ignored,
                };
                self.send(DiagramEdit::Open(id));
                EventResult::Handled
            }
            Event::MouseMove(position) => {
                let p = self.local(*position);
                if self.drag.is_some() {
                    self.drag_to(p);
                    ctx.request_paint();
                    return EventResult::Handled;
                }
                let inside = self.bounds.contains(*position);
                let hover = inside
                    .then(|| self.hit(p))
                    .flatten()
                    .filter(|_| self.placing.is_none());
                let pointer = inside.then_some(p);
                if hover != self.hover || self.placing.is_some() {
                    ctx.request_paint();
                }
                self.pointer = pointer;
                self.hover = hover;
                if self.hover.is_none() && self.placing.is_none() {
                    return EventResult::Ignored;
                }
                ctx.set_cursor(self.cursor(self.hover.as_ref()));
                if inside {
                    EventResult::Handled
                } else {
                    EventResult::Ignored
                }
            }
            Event::MouseUp {
                button: MouseButton::Left,
                position,
            } if self.drag.is_some() => {
                self.drag_to(self.local(*position));
                self.release();
                ctx.request_paint();
                EventResult::Handled
            }
            Event::Drop { position, data } if self.editable && self.bounds.contains(*position) => {
                self.send(DiagramEdit::Drop {
                    at: DiagramCell::nearest(self.local(*position), self.cell),
                    data: data.clone(),
                });
                EventResult::Handled
            }
            Event::KeyDown(key) if ctx.via_focus() => {
                let result = self.key(*key, ctx);
                if result.is_handled() {
                    ctx.request_paint();
                }
                result
            }
            _ => EventResult::Ignored,
        }
    }

    fn drags_with_touch(&self, position: Point) -> bool {
        let p = self.local(position);
        self.editable && (self.placing.is_some() || self.hit(p).is_some())
    }

    fn keyboard_focus_hit(&self, point: Point) -> bool {
        self.bounds.contains(point)
    }

    fn children(&self) -> &[ElementId] {
        &[]
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_position(&mut self, position: Point) {
        self.bounds.origin = position;
    }

    fn clip_content(&self) -> bool {
        false
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.dirty |= flags;
    }

    fn clear_dirty(&mut self, flags: DirtyFlags) {
        self.dirty.remove(flags);
    }

    fn is_dirty(&self, flags: DirtyFlags) -> bool {
        self.dirty.contains(flags)
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn set_id(&mut self, id: ElementId) {
        self.id = id;
    }

    fn mount(&mut self, tree: &mut ElementTree) {
        tree.register_drop_target(self.id);
    }

    fn element_type_name(&self) -> &str {
        "Diagram"
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn mss(&self) -> Option<&MssFields> {
        Some(&self.mss)
    }

    fn mss_mut(&mut self) -> Option<&mut MssFields> {
        Some(&mut self.mss)
    }

    fn reset_mss_styles(&mut self) {
        self.mss.reset();
    }

    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.mss.apply(style);
        self.var_colors = Arc::new(style.var_colors());
        self.mark_dirty(DirtyFlags::RENDER);
    }
}

impl StyledElement for DiagramElement {
    fn apply_style(&mut self, _style: &ComputedStyle) {
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn classes(&self) -> &[String] {
        &self.classes
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
    }
}
