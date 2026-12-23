//! Прокладка связей под прямыми углами в обход узлов: поиск A* по решётке, где
//! повороты, пересечения и совместный ход с другими связями стоят дороже.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use super::model::{DiagramCell, DiagramLink, DiagramNode, DiagramSide};

const STEP: u32 = 10;
const TURN: u32 = 40;
const TEE: u32 = 30;
const CROSSING: u32 = 15;
const SHARED: u32 = 60;
const NEAR_NODE: u32 = 6;
const MARGINS: [i32; 2] = [10, 40];

type Anchor = (DiagramCell, DiagramSide);

/// Поле `size` клеток: занятые узлами и уже проложенными связями точки.
struct Field {
    width: i32,
    height: i32,
    marks: Vec<u8>,
    /// Точки связей, у которых с прокладываемой общий порт: с ними можно идти
    /// вместе, разветвление получается тройником.
    friends: HashMap<usize, u8>,
}

const NODE: u8 = 1;
const NEAR: u8 = 2;
const ALONG_X: u8 = 4;
const ALONG_Y: u8 = 8;

impl Field {
    fn new(size: DiagramCell, nodes: &[DiagramNode]) -> Self {
        let (width, height) = (size.x.max(0) + 1, size.y.max(0) + 1);
        let mut field = Self {
            width,
            height,
            marks: vec![0; width as usize * height as usize],
            friends: HashMap::new(),
        };
        for node in nodes.iter().filter(|n| n.solid) {
            field.fill(node, 1, NEAR);
            field.fill(node, 0, NODE);
        }
        field
    }

    fn fill(&mut self, node: &DiagramNode, around: i32, mark: u8) {
        for y in node.at.y - around..=node.at.y + node.size.y + around {
            for x in node.at.x - around..=node.at.x + node.size.x + around {
                if let Some(i) = self.index(DiagramCell::new(x, y)) {
                    self.marks[i] |= mark;
                }
            }
        }
    }

    fn index(&self, at: DiagramCell) -> Option<usize> {
        let inside = (0..self.width).contains(&at.x) && (0..self.height).contains(&at.y);
        inside.then(|| at.y as usize * self.width as usize + at.x as usize)
    }

    fn along(&self, path: &[DiagramCell]) -> Vec<(usize, u8)> {
        let mut points = Vec::new();
        for pair in path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let mark = if a.y == b.y { ALONG_X } else { ALONG_Y };
            for y in a.y.min(b.y)..=a.y.max(b.y) {
                for x in a.x.min(b.x)..=a.x.max(b.x) {
                    points.extend(self.index(DiagramCell::new(x, y)).map(|i| (i, mark)));
                }
            }
        }
        points
    }

    fn occupy(&mut self, path: &[DiagramCell]) {
        for (i, mark) in self.along(path) {
            self.marks[i] |= mark;
        }
    }

    fn befriend<'a>(&mut self, paths: impl Iterator<Item = &'a Vec<DiagramCell>>) {
        self.friends.clear();
        for path in paths {
            for (i, mark) in self.along(path) {
                *self.friends.entry(i).or_default() |= mark;
            }
        }
    }

    fn cost(&self, at: usize, side: DiagramSide) -> u32 {
        let marks = self.marks[at];
        let (same, across) = if side.horizontal() {
            (ALONG_X, ALONG_Y)
        } else {
            (ALONG_Y, ALONG_X)
        };
        let shared = self.friends.get(&at).is_some_and(|f| f & same != 0);
        let mut cost = STEP;
        if marks & NEAR != 0 {
            cost += NEAR_NODE;
        }
        if shared {
            return cost;
        }
        if marks & same != 0 {
            cost += SHARED;
        } else if marks & across != 0 {
            cost += CROSSING;
        }
        cost
    }

    /// Повернуть там же, где связь с общим портом, дешевле: ветки расходятся в
    /// одной точке.
    fn turn(&self, at: DiagramCell) -> u32 {
        let friend = self.index(at).and_then(|i| self.friends.get(&i));
        match friend {
            Some(marks) if *marks == ALONG_X | ALONG_Y => TEE,
            _ => TURN,
        }
    }

    fn search(&self, from: Anchor, to: Anchor, margin: i32) -> Option<Vec<DiagramCell>> {
        let low = DiagramCell::new(
            (from.0.x.min(to.0.x) - margin).max(0),
            (from.0.y.min(to.0.y) - margin).max(0),
        );
        let high = DiagramCell::new(
            (from.0.x.max(to.0.x) + margin).min(self.width - 1),
            (from.0.y.max(to.0.y) + margin).min(self.height - 1),
        );
        let (w, h) = ((high.x - low.x + 1) as usize, (high.y - low.y + 1) as usize);
        let state = |at: DiagramCell, side: DiagramSide| {
            ((at.y - low.y) as usize * w + (at.x - low.x) as usize) * 4 + side as usize
        };
        let cell = |state: usize| {
            let at = state / 4;
            DiagramCell::new((at % w) as i32 + low.x, (at / w) as i32 + low.y)
        };
        let left = |at: DiagramCell| {
            let (dx, dy) = (
                (at.x - to.0.x).unsigned_abs(),
                (at.y - to.0.y).unsigned_abs(),
            );
            let turn = if dx > 0 && dy > 0 { TEE } else { 0 };
            (dx + dy) * STEP + turn
        };
        self.index(from.0)?;
        self.index(to.0)?;
        let arrive = to.1.opposite();
        let start = state(from.0, from.1);
        let goal = state(to.0, arrive);
        let mut best = vec![u32::MAX; w * h * 4];
        let mut before = vec![u32::MAX; w * h * 4];
        let mut queue = BinaryHeap::new();
        best[start] = 0;
        queue.push(Reverse((left(from.0), left(from.0), start)));
        while let Some(Reverse((total, _, here))) = queue.pop() {
            if here == goal {
                let mut path = vec![to.0];
                let mut at = here;
                while before[at] != u32::MAX {
                    at = before[at] as usize;
                    path.push(cell(at));
                }
                path.reverse();
                return Some(simplify(path));
            }
            let (at, heading) = (cell(here), DiagramSide::ALL[here % 4]);
            let spent = best[here];
            let turn = self.turn(at);
            if total > spent + left(at) {
                continue;
            }
            for side in DiagramSide::ALL {
                let turning = side != heading;
                if side == heading.opposite() || (here == start && turning) {
                    continue;
                }
                let next = at.plus(side.step());
                if next.x < low.x || next.x > high.x || next.y < low.y || next.y > high.y {
                    continue;
                }
                let Some(index) = self.index(next) else {
                    continue;
                };
                if next == to.0 {
                    if side != arrive {
                        continue;
                    }
                } else if self.marks[index] & NODE != 0 {
                    continue;
                }
                let cost = spent + self.cost(index, side) + if turning { turn } else { 0 };
                let there = state(next, side);
                if cost < best[there] {
                    best[there] = cost;
                    before[there] = here as u32;
                    queue.push(Reverse((cost + left(next), left(next), there)));
                }
            }
        }
        None
    }

    fn route(&self, from: Anchor, to: Anchor) -> Vec<DiagramCell> {
        MARGINS
            .iter()
            .chain([&self.width.max(self.height)])
            .find_map(|margin| self.search(from, to, *margin))
            .unwrap_or_else(|| through(from, &[], to))
    }
}

/// Оставить только углы: повторы и точки на прямой не нужны.
pub(super) fn simplify(path: Vec<DiagramCell>) -> Vec<DiagramCell> {
    let mut out: Vec<DiagramCell> = Vec::with_capacity(path.len());
    for at in path {
        if out.last() == Some(&at) {
            continue;
        }
        if let [.., a, b] = out[..] {
            if (a.x == b.x && b.x == at.x) || (a.y == b.y && b.y == at.y) {
                out.pop();
            }
        }
        if out.last() != Some(&at) {
            out.push(at);
        }
    }
    out
}

/// Трасса через заданные точки; несовпадения по осям закрываются углом.
fn through(from: Anchor, bends: &[DiagramCell], to: Anchor) -> Vec<DiagramCell> {
    let mut path = vec![from.0];
    let last = bends.len();
    for (n, &next) in bends.iter().chain([&to.0]).enumerate() {
        let at = path[path.len() - 1];
        if at.x != next.x && at.y != next.y {
            let along_x = if n == 0 {
                from.1.horizontal()
            } else if n == last {
                !to.1.horizontal()
            } else {
                true
            };
            path.push(if along_x {
                DiagramCell::new(next.x, at.y)
            } else {
                DiagramCell::new(at.x, next.y)
            });
        }
        path.push(next);
    }
    simplify(path)
}

/// Черновая трасса от порта к курсору.
pub(super) fn toward(from: Anchor, to: DiagramCell) -> Vec<DiagramCell> {
    through(from, &[], (to, from.1.opposite()))
}

/// Проходит ли трасса через узел или вплотную к нему.
fn touches(path: &[DiagramCell], node: &DiagramNode) -> bool {
    path.windows(2).any(|pair| {
        let (a, b) = (pair[0], pair[1]);
        a.x.min(b.x) <= node.at.x + node.size.x
            && a.x.max(b.x) >= node.at.x
            && a.y.min(b.y) <= node.at.y + node.size.y
            && a.y.max(b.y) >= node.at.y
    })
}

/// Трассы на время переноса узлов `moved`: остальные связи остаются на месте,
/// если узел на них не наехал. Итоговый вид даёт [`routes`].
pub(super) fn reroutes(
    size: DiagramCell,
    nodes: &[DiagramNode],
    links: &[DiagramLink],
    settled: &[Vec<DiagramCell>],
    moved: &[u64],
) -> Vec<Vec<DiagramCell>> {
    let moving: Vec<&DiagramNode> = nodes
        .iter()
        .filter(|n| n.solid && moved.contains(&n.id))
        .collect();
    let kept = |link: &DiagramLink, path: &Vec<DiagramCell>| {
        let attached = moved.contains(&link.from.node) || moved.contains(&link.to.node);
        (!attached && !moving.iter().any(|n| touches(path, n))).then(|| path.clone())
    };
    let paths = links.iter().zip(settled);
    lay(size, nodes, links, paths.map(|(l, p)| kept(l, p)).collect())
}

/// Трассы всех связей; у связи с потерянным концом трасса пустая.
pub(super) fn routes(
    size: DiagramCell,
    nodes: &[DiagramNode],
    links: &[DiagramLink],
) -> Vec<Vec<DiagramCell>> {
    lay(size, nodes, links, vec![None; links.len()])
}

fn lay(
    size: DiagramCell,
    nodes: &[DiagramNode],
    links: &[DiagramLink],
    kept: Vec<Option<Vec<DiagramCell>>>,
) -> Vec<Vec<DiagramCell>> {
    let mut field = Field::new(size, nodes);
    let end = |id: u64, port: &str| nodes.iter().find(|n| n.id == id)?.find_port(port);
    let anchors: Vec<Option<(Anchor, Anchor)>> = links
        .iter()
        .map(|l| Some((end(l.from.node, &l.from.port)?, end(l.to.node, &l.to.port)?)))
        .collect();
    let ready: Vec<bool> = kept.iter().map(Option::is_some).collect();
    let mut out: Vec<_> = kept.into_iter().map(Option::unwrap_or_default).collect();
    for (i, link) in links.iter().enumerate() {
        if ready[i] {
            field.occupy(&out[i]);
        } else if let (Some((from, to)), false) = (anchors[i], link.bends.is_empty()) {
            out[i] = through(from, &link.bends, to);
            field.occupy(&out[i]);
        }
    }
    let mut order: Vec<usize> = (0..links.len())
        .filter(|&i| !ready[i] && links[i].bends.is_empty() && anchors[i].is_some())
        .collect();
    order.sort_by_key(|&i| anchors[i].map(|(a, b)| (a.0.x - b.0.x).abs() + (a.0.y - b.0.y).abs()));
    for i in order {
        if let Some((from, to)) = anchors[i] {
            let ends = [&links[i].from, &links[i].to];
            let joined = |l: &DiagramLink| ends.contains(&&l.from) || ends.contains(&&l.to);
            let paths = links.iter().zip(&out);
            field.befriend(paths.filter(|(l, _)| joined(l)).map(|(_, path)| path));
            out[i] = field.route(from, to);
            field.occupy(&out[i]);
        }
    }
    out
}

/// Перенос отрезка `segment` трассы поперёк себя: новые точки изгиба. Крайний
/// отрезок держится за порт, поэтому у порта остаётся короткий прямой выход.
pub(super) fn drag_segment(
    path: &[DiagramCell],
    segment: usize,
    by: DiagramCell,
) -> Option<Vec<DiagramCell>> {
    let (&a, &b) = (path.get(segment)?, path.get(segment + 1)?);
    let along_x = a.y == b.y;
    let shift = if along_x {
        DiagramCell::new(0, by.y)
    } else {
        DiagramCell::new(by.x, 0)
    };
    let toward = DiagramCell::new((b.x - a.x).signum(), (b.y - a.y).signum());
    let length = (b.x - a.x).abs() + (b.y - a.y).abs();
    let (first, last) = (segment == 0, segment + 2 == path.len());
    if length < first as i32 + last as i32 + 1 {
        return None;
    }
    let mut out = path[..=segment].to_vec();
    let mut start = a;
    if first {
        start = a.plus(toward);
        out.push(start);
    } else {
        out.pop();
    }
    out.push(start.plus(shift));
    let mut end = b;
    if last {
        end = DiagramCell::new(b.x - toward.x, b.y - toward.y);
    }
    out.push(end.plus(shift));
    if last {
        out.push(end);
        out.push(b);
    } else {
        out.extend_from_slice(&path[segment + 2..]);
    }
    let mut bends = simplify(out);
    bends.pop();
    bends.remove(0);
    Some(bends)
}

#[cfg(test)]
mod tests {
    use super::super::model::DiagramEnd;
    use super::*;

    const SIZE: DiagramCell = DiagramCell::new(96, 54);

    fn c(x: i32, y: i32) -> DiagramCell {
        DiagramCell::new(x, y)
    }

    fn node(id: u64, x: i32, y: i32) -> DiagramNode {
        DiagramNode::new(id, c(x, y), c(4, 4))
            .port("in", c(0, 2), DiagramSide::Left)
            .port("out", c(4, 2), DiagramSide::Right)
    }

    fn link(id: u64, from: u64, to: u64) -> DiagramLink {
        DiagramLink::new(id, DiagramEnd::new(from, "out"), DiagramEnd::new(to, "in"))
    }

    fn check(path: &[DiagramCell], nodes: &[DiagramNode]) {
        for pair in path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(a != b && (a.x == b.x || a.y == b.y), "{path:?}");
        }
        for three in path.windows(3) {
            let turned = (three[0].x == three[1].x) != (three[1].x == three[2].x);
            assert!(turned, "лишняя точка: {path:?}");
        }
        for n in nodes.iter().filter(|n| n.solid) {
            for pair in path.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let crosses = a.x.min(b.x) < n.at.x + n.size.x
                    && a.x.max(b.x) > n.at.x
                    && a.y.min(b.y) < n.at.y + n.size.y
                    && a.y.max(b.y) > n.at.y;
                assert!(!crosses, "трасса {path:?} идёт сквозь узел {}", n.id);
            }
        }
    }

    #[test]
    fn aligned_ports_get_a_straight_line() {
        let nodes = [node(1, 2, 10), node(2, 20, 10)];
        assert_eq!(
            routes(SIZE, &nodes, &[link(9, 1, 2)]),
            [vec![c(6, 12), c(20, 12)]]
        );
    }

    #[test]
    fn line_goes_around_a_node() {
        let nodes = [node(1, 2, 10), node(2, 30, 10), node(3, 14, 10)];
        let path = &routes(SIZE, &nodes, &[link(9, 1, 2)])[0];
        assert_eq!((path[0], path[path.len() - 1]), (c(6, 12), c(30, 12)));
        assert_eq!(path.len(), 6, "{path:?}");
        check(path, &nodes);
    }

    #[test]
    fn backward_link_goes_around_both_nodes() {
        let nodes = [node(1, 30, 10), node(2, 10, 10)];
        let path = &routes(SIZE, &nodes, &[link(9, 1, 2)])[0];
        assert_eq!(path[1].y, 12);
        assert!(path[1].x > 34 && path[path.len() - 2].x < 10, "{path:?}");
        check(path, &nodes);
    }

    #[test]
    fn labels_are_not_obstacles() {
        let nodes = [
            node(1, 2, 10),
            node(2, 30, 10),
            node(3, 14, 10).solid(false),
        ];
        assert_eq!(routes(SIZE, &nodes, &[link(9, 1, 2)])[0].len(), 2);
    }

    #[test]
    fn parallel_links_do_not_lie_on_each_other() {
        let nodes = [
            node(1, 2, 4),
            node(2, 2, 14),
            node(3, 40, 24),
            node(4, 40, 34),
        ];
        let paths = routes(SIZE, &nodes, &[link(8, 1, 3), link(9, 2, 4)]);
        for a in paths[0].windows(2) {
            for b in paths[1].windows(2) {
                let same_x = a[0].x == a[1].x && b[0].x == b[1].x && a[0].x == b[0].x;
                let same_y = a[0].y == a[1].y && b[0].y == b[1].y && a[0].y == b[0].y;
                let meet = |p: (i32, i32), q: (i32, i32)| {
                    p.0.min(p.1).max(q.0.min(q.1)) < p.0.max(p.1).min(q.0.max(q.1))
                };
                assert!(!(same_x && meet((a[0].y, a[1].y), (b[0].y, b[1].y))));
                assert!(!(same_y && meet((a[0].x, a[1].x), (b[0].x, b[1].x))));
            }
        }
    }

    #[test]
    fn branches_of_one_port_leave_together() {
        let nodes = [node(1, 2, 20), node(2, 30, 6), node(3, 30, 34)];
        let paths = routes(SIZE, &nodes, &[link(8, 1, 2), link(9, 1, 3)]);
        assert_eq!(paths[0].len(), 4);
        assert_eq!(paths[0][..2], paths[1][..2]);
    }

    #[test]
    fn closed_or_lost_port_does_not_break_the_diagram() {
        let mut nodes = vec![node(1, 2, 10), node(2, 6, 10)];
        let links = [link(8, 1, 2), link(9, 1, 7)];
        let paths = routes(SIZE, &nodes, &links);
        assert_eq!(paths[0], [c(6, 12)]);
        assert!(paths[1].is_empty());
        nodes[1].at.x = 7;
        assert_eq!(routes(SIZE, &nodes, &links)[0], [c(6, 12), c(7, 12)]);
        nodes[1].at = c(4, 11);
        assert!(!routes(SIZE, &nodes, &links)[0].is_empty());
    }

    #[test]
    fn manual_bends_follow_a_moved_node() {
        let bends = vec![c(12, 12), c(12, 30), c(20, 30)];
        let mut nodes = [node(1, 2, 10), node(2, 30, 28)];
        let links = [link(9, 1, 2).bends(bends)];
        assert_eq!(
            routes(SIZE, &nodes, &links)[0],
            [c(6, 12), c(12, 12), c(12, 30), c(30, 30)]
        );
        nodes[0].at = c(2, 6);
        assert_eq!(
            routes(SIZE, &nodes, &links)[0],
            [c(6, 8), c(12, 8), c(12, 30), c(30, 30)]
        );
        nodes[1].at = c(30, 34);
        let path = &routes(SIZE, &nodes, &links)[0];
        assert_eq!(path[path.len() - 2..], [c(20, 36), c(30, 36)]);
    }

    #[test]
    fn segment_moves_only_across() {
        let path = [c(6, 12), c(12, 12), c(12, 30), c(30, 30)];
        assert_eq!(
            drag_segment(&path, 1, c(3, 5)).unwrap(),
            [c(15, 12), c(15, 30)]
        );
        let first = drag_segment(&path, 0, c(3, 5)).unwrap();
        assert_eq!(first, [c(7, 12), c(7, 17), c(12, 17), c(12, 30)]);
        let whole = drag_segment(&[c(0, 5), c(10, 5)], 0, c(0, -3)).unwrap();
        assert_eq!(whole, [c(1, 5), c(1, 2), c(9, 2), c(9, 5)]);
        assert_eq!(drag_segment(&[c(0, 5), c(2, 5)], 0, c(0, -3)), None);
        assert_eq!(
            drag_segment(&path, 1, c(0, 5)).unwrap(),
            [c(12, 12), c(12, 30)]
        );
    }

    #[test]
    fn moving_a_node_leaves_distant_links_in_place() {
        let size = c(200, 160);
        let nodes: Vec<_> = (0..200)
            .map(|n| node(n as u64, 4 + n % 20 * 9, 4 + n / 20 * 14))
            .collect();
        let links: Vec<_> = (0..199u64)
            .map(|n| link(1000 + n, n, (n * 7 + 3) % 200))
            .filter(|l| l.from.node != l.to.node)
            .collect();
        let paths = routes(size, &nodes, &links);
        for path in &paths {
            check(path, &nodes);
        }

        let mut moved = nodes.clone();
        moved[87].at.x += 2;
        let shown = reroutes(size, &moved, &links, &paths, &[87]);
        let mut same = 0;
        for ((path, before), link) in shown.iter().zip(&paths).zip(&links) {
            check(path, &moved);
            same += (path == before) as usize;
            if link.from.node == 87 {
                assert_eq!(path[0], c(moved[87].at.x + 4, moved[87].at.y + 2));
            }
        }
        assert!(same > 150, "на месте осталось {same}");
    }
}
