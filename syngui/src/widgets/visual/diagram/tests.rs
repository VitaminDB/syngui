use super::*;
use crate::core::sync::Mutex;
use crate::core::{Color, Point, Rect, UndoHistory};
use crate::input::{set_current_modifiers, Event, Key, Modifiers, MouseButton};
use crate::layout::CrossAxisAlignment;
use crate::signal::{use_signal, RwSignal};
use crate::testing::{click_at, TestHarness};
use crate::widget::styled::WidgetExt;
use crate::widget::Text;
use crate::widgets::containers::{Column, DecoratedBox, Flex, PanZoomViewport, Reactive};

const CELL: f32 = 10.0;
const SIZE: DiagramCell = DiagramCell::new(80, 60);

fn c(x: i32, y: i32) -> DiagramCell {
    DiagramCell::new(x, y)
}

#[derive(Clone, Debug, PartialEq)]
struct Doc {
    nodes: Vec<DiagramNode>,
    links: Vec<DiagramLink>,
}

fn node(id: u64, x: i32, y: i32) -> DiagramNode {
    DiagramNode::new(id, c(x, y), c(4, 4))
        .port("in", c(0, 2), DiagramSide::Left)
        .port("out", c(4, 2), DiagramSide::Right)
}

fn doc() -> Doc {
    let zone = DiagramNode::new(5, c(1, 1), c(50, 30));
    Doc {
        nodes: vec![
            node(1, 4, 6),
            node(2, 24, 6),
            node(3, 24, 20),
            zone.solid(false).back(true).resizable(true),
        ],
        links: vec![DiagramLink::new(
            9,
            DiagramEnd::new(1, "out"),
            DiagramEnd::new(2, "in"),
        )],
    }
}

/// Приложение-редактор в миниатюре: применяет правки и отдаёт новый вид.
struct Editor {
    harness: TestHarness,
    edits: Arc<Mutex<Vec<DiagramEdit>>>,
    history: UndoHistory<Doc>,
    selected: Vec<u64>,
    placing: Option<DiagramCell>,
    shown: RwSignal<(Doc, Vec<u64>, Option<DiagramCell>)>,
    pan: RwSignal<Point>,
    zoom: RwSignal<f32>,
    fit: RwSignal<bool>,
}

impl Editor {
    fn new(editable: bool) -> Self {
        crate::signal::allow_signal_reads_on_this_thread();
        set_current_modifiers(Modifiers::empty());
        let (pan, zoom, fit) = (
            use_signal(Point::new(30.0, 20.0)),
            use_signal(1.5),
            use_signal(false),
        );
        let edits = Arc::new(Mutex::new(Vec::new()));
        let start = doc();
        let shown = use_signal((start.clone(), Vec::new(), None));
        let sink = edits.clone();
        let app = Reactive::new(move || {
            let (doc, selected, placing) = shown.get();
            let sink = sink.clone();
            let diagram = Diagram::new(SIZE, doc.nodes, doc.links)
                .cell(CELL)
                .selected(selected)
                .placing(placing)
                .editable(editable)
                .on_edit(move |edit| sink.lock().unwrap().push(edit));
            let viewport = PanZoomViewport::new().pan(pan).zoom(zoom).fit(fit);
            vec![Box::new(viewport.child(diagram)) as Box<dyn Widget>]
        });
        let mut editor = Self {
            harness: TestHarness::new(Box::new(app)),
            edits,
            history: UndoHistory::new(start),
            selected: Vec::new(),
            placing: None,
            shown,
            pan,
            zoom,
            fit,
        };
        editor.show();
        editor
    }

    fn show(&mut self) {
        let doc = self.history.current().clone();
        self.shown.set((doc, self.selected.clone(), self.placing));
        self.harness.frame(None, 900.0, 700.0);
    }

    /// Точка окна над точкой поля `(x, y)` в клетках.
    fn at(&self, x: f32, y: f32) -> Point {
        let (pan, zoom) = (self.pan.get_untracked(), self.zoom.get_untracked());
        Point::new(pan.x + x * CELL * zoom, pan.y + y * CELL * zoom)
    }

    fn apply(&mut self) -> Vec<DiagramEdit> {
        let edits = std::mem::take(&mut *self.edits.lock().unwrap());
        for edit in &edits {
            let mut doc = self.history.current().clone();
            match edit.clone() {
                DiagramEdit::Select(ids) => self.selected = ids,
                DiagramEdit::Move { ids, by } => {
                    for n in doc.nodes.iter_mut().filter(|n| ids.contains(&n.id)) {
                        n.at = n.at.plus(by);
                    }
                    shift_diagram_links(&mut doc.links, &ids, by);
                }
                DiagramEdit::Resize { id, size } => {
                    let mut nodes = doc.nodes.iter_mut();
                    nodes.find(|n| n.id == id).unwrap().size = size;
                }
                DiagramEdit::Connect { from, to } => {
                    let id = 100 + doc.links.len() as u64;
                    doc.links.push(DiagramLink::new(id, from, to));
                }
                DiagramEdit::Bend { id, bends } => {
                    let mut links = doc.links.iter_mut();
                    links.find(|l| l.id == id).unwrap().bends = bends;
                }
                DiagramEdit::Delete(ids) => {
                    doc.nodes.retain(|n| !ids.contains(&n.id));
                    doc.links.retain(|l| {
                        !ids.contains(&l.id)
                            && !ids.contains(&l.from.node)
                            && !ids.contains(&l.to.node)
                    });
                }
                DiagramEdit::Place(at) => doc.nodes.push(node(50, at.x, at.y)),
                DiagramEdit::Open(_) | DiagramEdit::Drop { .. } => {}
            }
            self.history.push(doc);
        }
        self.show();
        edits
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) -> Vec<DiagramEdit> {
        let (a, b) = (self.at(from.0, from.1), self.at(to.0, to.1));
        let middle = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        self.harness.send_events(&[
            Event::MouseMove(a),
            Event::MouseDown {
                button: MouseButton::Left,
                position: a,
            },
            Event::MouseMove(middle),
            Event::MouseMove(b),
        ]);
        self.harness.paint();
        self.harness.send_event(&Event::MouseUp {
            button: MouseButton::Left,
            position: b,
        });
        self.apply()
    }

    fn click(&mut self, x: f32, y: f32) -> Vec<DiagramEdit> {
        let at = self.at(x, y);
        self.harness.send_events(&click_at(at));
        self.apply()
    }

    fn key(&mut self, key: Key) -> Vec<DiagramEdit> {
        let diagram = self.harness.find_by_type_name("Diagram")[0];
        self.harness.tree.focused_element = Some(diagram);
        self.harness.send_event(&Event::KeyDown(key));
        self.apply()
    }

    fn hold(&mut self, shift: bool, ctrl: bool) {
        let modifiers = Modifiers {
            shift,
            ctrl,
            ..Modifiers::empty()
        };
        set_current_modifiers(modifiers);
        self.harness.tree.modifiers = modifiers;
    }
}

fn end(node: u64, port: &str) -> DiagramEnd {
    DiagramEnd::new(node, port)
}

#[test]
fn node_is_dragged_by_whole_cells_and_not_out_of_the_field() {
    let mut e = Editor::new(true);
    let edits = e.drag((6.0, 8.0), (10.3, 13.6));
    assert_eq!(
        edits,
        [
            DiagramEdit::Select(vec![1]),
            DiagramEdit::Move {
                ids: vec![1],
                by: c(4, 6)
            }
        ]
    );
    let edits = e.drag((10.0, 14.0), (-20.0, 14.0));
    assert_eq!(
        edits,
        [DiagramEdit::Move {
            ids: vec![1],
            by: c(-8, 0)
        }]
    );
    assert_eq!(e.history.current().nodes[0].at, c(0, 12));
}

#[test]
fn port_is_pulled_to_another_port() {
    let mut e = Editor::new(true);
    let edits = e.drag((8.0, 8.0), (24.4, 21.7));
    assert_eq!(
        edits,
        [DiagramEdit::Connect {
            from: end(1, "out"),
            to: end(3, "in")
        }]
    );
    assert!(e.drag((8.0, 8.0), (15.0, 40.0)).is_empty());
    assert!(e.drag((8.0, 8.0), (8.1, 8.1)).is_empty());
}

#[test]
fn pipe_segment_is_moved_and_comes_back_after_undo() {
    let mut e = Editor::new(true);
    let start = e.history.current().clone();
    let edits = e.drag((16.0, 8.0), (16.0, 14.0));
    let bends = vec![c(9, 8), c(9, 14), c(23, 14), c(23, 8)];
    assert_eq!(
        edits,
        [
            DiagramEdit::Select(vec![9]),
            DiagramEdit::Bend { id: 9, bends }
        ]
    );
    let before_move = e.history.current().clone();
    e.drag((6.0, 7.0), (6.0, 17.0));
    e.history.undo();
    assert_eq!(*e.history.current(), before_move);
    while e.history.undo() {}
    assert_eq!(*e.history.current(), start);
}

#[test]
fn frame_takes_whole_nodes_and_moves_them_together() {
    let mut e = Editor::new(true);
    e.hold(true, false);
    let edits = e.drag((22.0, 4.0), (30.0, 26.0));
    assert_eq!(edits, [DiagramEdit::Select(vec![2, 3])]);
    e.hold(false, false);
    let edits = e.drag((26.0, 9.0), (28.0, 9.0));
    assert_eq!(
        edits,
        [DiagramEdit::Move {
            ids: vec![2, 3],
            by: c(2, 0)
        }]
    );
    assert_eq!(e.click(28.0, 9.0), [DiagramEdit::Select(vec![2])]);
    e.hold(true, false);
    assert_eq!(e.click(6.0, 9.0), [DiagramEdit::Select(vec![2, 1])]);
    assert_eq!(e.click(6.0, 9.0), [DiagramEdit::Select(vec![2])]);
    e.hold(false, false);
}

#[test]
fn empty_place_moves_the_field_even_inside_a_zone() {
    let mut e = Editor::new(true);
    let before = e.pan.get_untracked();
    let edits = e.drag((14.0, 24.0), (18.0, 26.0));
    assert!(edits.is_empty());
    let after = e.pan.get_untracked();
    assert_eq!((after.x - before.x, after.y - before.y), (60.0, 30.0));
}

#[test]
fn zone_is_taken_by_its_edge_and_resized_by_its_corner() {
    let mut e = Editor::new(true);
    assert_eq!(e.click(30.0, 1.0), [DiagramEdit::Select(vec![5])]);
    let edits = e.drag((51.0, 31.0), (56.0, 28.0));
    assert_eq!(
        edits,
        [DiagramEdit::Resize {
            id: 5,
            size: c(55, 27)
        }]
    );
    let edits = e.drag((56.0, 28.0), (-90.0, 300.0));
    assert_eq!(
        edits,
        [DiagramEdit::Resize {
            id: 5,
            size: c(1, 59)
        }]
    );
}

#[test]
fn placing_puts_a_node_under_the_cursor() {
    let mut e = Editor::new(true);
    e.placing = Some(c(4, 4));
    e.show();
    assert_eq!(e.click(40.2, 40.1), [DiagramEdit::Place(c(38, 38))]);
    assert_eq!(e.click(0.5, 45.0), [DiagramEdit::Place(c(0, 43))]);
}

#[test]
fn keys_move_delete_and_drop_the_selection() {
    let mut e = Editor::new(true);
    assert!(e.key(Key::Delete).is_empty());
    e.click(6.0, 9.0);
    assert_eq!(
        e.key(Key::Right),
        [DiagramEdit::Move {
            ids: vec![1],
            by: c(1, 0)
        }]
    );
    e.hold(true, false);
    assert_eq!(
        e.key(Key::Up),
        [DiagramEdit::Move {
            ids: vec![1],
            by: c(0, -5)
        }]
    );
    e.hold(false, false);
    assert_eq!(e.key(Key::Delete), [DiagramEdit::Delete(vec![1])]);
    assert!(e.history.current().links.is_empty());
    e.click(26.0, 9.0);
    assert_eq!(e.key(Key::Escape), [DiagramEdit::Select(vec![])]);
}

#[test]
fn escape_cancels_an_unfinished_drag() {
    let mut e = Editor::new(true);
    let (a, b) = (e.at(6.0, 9.0), e.at(12.0, 9.0));
    let press = Event::MouseDown {
        button: MouseButton::Left,
        position: a,
    };
    e.harness.send_events(&[press, Event::MouseMove(b)]);
    e.apply();
    e.key(Key::Escape);
    e.harness.send_event(&Event::MouseUp {
        button: MouseButton::Left,
        position: b,
    });
    assert!(e.apply().is_empty());
    assert_eq!(*e.history.current(), doc());
}

#[test]
fn view_only_diagram_selects_but_does_not_change() {
    let mut e = Editor::new(false);
    let edits = e.drag((6.0, 9.0), (12.0, 9.0));
    assert_eq!(edits, [DiagramEdit::Select(vec![1])]);
    assert!(e.drag((8.0, 8.0), (24.0, 22.0)).len() <= 1);
    assert!(e.key(Key::Delete).is_empty());
    assert!(e.click(16.0, 8.0).is_empty());
    assert_eq!(*e.history.current(), doc());
}

#[test]
fn finger_pans_two_fingers_zoom_and_a_tap_selects() {
    let mut e = Editor::new(false);
    let empty = e.at(40.0, 40.0);
    let moved = Point::new(empty.x + 50.0, empty.y - 30.0);
    e.harness.touch_down(1, empty);
    e.harness.touch_move(1, Point::new(empty.x + 20.0, empty.y));
    e.harness.touch_move(1, moved);
    e.harness.touch_up(1);
    let pan = e.pan.get_untracked();
    assert_eq!((pan.x, pan.y), (80.0, -10.0));

    let held = (Point::new(300.0, 300.0), Point::new(500.0, 300.0));
    let world = |e: &Editor, p: Point| {
        let (pan, zoom) = (e.pan.get_untracked(), e.zoom.get_untracked());
        Point::new((p.x - pan.x) / zoom, (p.y - pan.y) / zoom)
    };
    let before = (world(&e, held.0), world(&e, held.1));
    e.harness.touch_down(1, held.0);
    e.harness.touch_down(2, held.1);
    let spread = (Point::new(250.0, 320.0), Point::new(550.0, 320.0));
    e.harness.touch_move(1, spread.0);
    e.harness.touch_move(2, spread.1);
    e.harness.touch_up(1);
    e.harness.touch_up(2);
    assert!((e.zoom.get_untracked() - 2.25).abs() < 1e-3);
    let after = (world(&e, spread.0), world(&e, spread.1));
    for (a, b) in [(before.0, after.0), (before.1, after.1)] {
        assert!((a.x - b.x).hypot(a.y - b.y) < 0.5, "{a:?} {b:?}");
    }

    e.pan.set(Point::zero());
    e.zoom.set(1.0);
    e.show();
    let tap = e.at(26.0, 9.0);
    e.harness.touch_down(3, tap);
    e.harness.touch_up(3);
    assert_eq!(e.apply(), [DiagramEdit::Select(vec![2])]);
}

#[test]
fn finger_drags_a_node_in_the_editor() {
    let mut e = Editor::new(true);
    let (a, b) = (e.at(6.0, 9.0), e.at(9.0, 9.0));
    e.harness.touch_down(1, a);
    e.harness.touch_move(1, b);
    e.harness.touch_up(1);
    let by = c(3, 0);
    assert_eq!(
        e.apply(),
        [
            DiagramEdit::Select(vec![1]),
            DiagramEdit::Move { ids: vec![1], by }
        ]
    );
}

#[test]
fn fitted_field_stays_whole_until_moved_by_hand() {
    let mut e = Editor::new(false);
    e.fit.set(true);
    e.show();
    let whole = |e: &Editor, w: f32, h: f32| {
        let (a, b) = (e.at(0.0, 0.0), e.at(80.0, 60.0));
        let gaps = [a.x - (w - b.x), a.y - (h - b.y)];
        a.x >= 0.0 && a.y >= 0.0 && gaps.iter().all(|gap| gap.abs() < 0.01)
    };
    assert!(whole(&e, 900.0, 700.0));
    e.harness.frame(None, 420.0, 800.0);
    assert!(whole(&e, 420.0, 800.0));
    e.harness.send_event(&Event::MouseWheel {
        delta: 120.0,
        delta_x: 0.0,
        position: Point::new(200.0, 300.0),
    });
    assert!(!e.fit.get_untracked());
    let zoom = e.zoom.get_untracked();
    e.harness.frame(None, 500.0, 800.0);
    assert_eq!(e.zoom.get_untracked(), zoom);
}

#[test]
fn painters_get_node_origin_and_link_corners() {
    let start = doc();
    let diagram = Diagram::new(SIZE, start.nodes, start.links)
        .cell(CELL)
        .paint_node(|ctx, view| {
            if view.id == 3 {
                ctx.fill_rect(1.0, 2.0, view.size.width, view.size.height);
            }
        })
        .paint_link(|ctx, view| {
            assert_eq!(view.points, [(80.0, 80.0), (240.0, 80.0)]);
            ctx.fill_rect(view.points[0].0, view.points[0].1, 3.0, 3.0);
        });
    let mut harness = TestHarness::new(Box::new(diagram));
    harness.layout(900.0, 700.0);
    let list = harness.paint();
    let rects: Vec<Rect> = list
        .iter_all_commands()
        .filter_map(|command| match command {
            crate::render::DrawCommand::Rect { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    let rect = |x, y, w, h| Rect::new(Point::new(x, y), Size::new(w, h));
    assert_eq!(
        rects,
        [rect(80.0, 80.0, 3.0, 3.0), rect(241.0, 202.0, 40.0, 40.0)]
    );
}

#[test]
fn colors_come_from_the_rule_and_follow_the_theme() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let diagram = Diagram::new(SIZE, vec![node(1, 0, 0)], Vec::new())
        .paint_node(move |ctx, _| {
            let named = ["--supply", "--from-theme", "--unknown"].map(|n| ctx.var_color(n));
            sink.lock().unwrap().push(named);
        })
        .class("scheme");
    let mut harness = TestHarness::new(Box::new(diagram));
    let rule = ".scheme { --supply: #ff0000; --from-theme: var(--ok); }";
    for (ok, hex) in [("#00ff00", "#00ff00"), ("#0000ff", "#0000ff")] {
        harness.apply_mss(&format!(":root {{ --ok: {ok}; }} {rule}"));
        harness.layout(900.0, 700.0);
        harness.paint();
        let expected = [
            Some(Color::from_hex("#ff0000")),
            Some(Color::from_hex(hex)),
            None,
        ];
        assert_eq!(seen.lock().unwrap().last(), Some(&expected));
    }
}

/// Поле в узкой колонке: родитель меряет его и без ограничения ширины, а
/// вписать нужно в то окно, которое в итоге досталось.
#[test]
fn fit_uses_the_final_size_of_the_viewport() {
    for (width, height) in [(400.0, 700.0), (1200.0, 500.0)] {
        let (pan, zoom) = (use_signal(Point::zero()), use_signal(1.0f32));
        let fit = use_signal(true);
        let field = move || {
            PanZoomViewport::new()
                .pan(pan)
                .zoom(zoom)
                .fit(fit)
                .fit_padding(0.0)
                .child(Reactive::new(|| {
                    let diagram = Diagram::new(SIZE, vec![node(1, 0, 0)], Vec::new());
                    vec![Box::new(diagram) as Box<dyn Widget>]
                }))
        };
        let grow = |child: Box<dyn Widget>| {
            let mut holder = DecoratedBox::styled().clip(true);
            holder.child = Some(child);
            holder.class("grow frame")
        };
        let app = Column::new()
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .child(DecoratedBox::new().class("grow").child(move || {
                let inner = Flex::column()
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(grow(Box::new(field())))
                    .child(DecoratedBox::new().child(|| DecoratedBox::new()));
                Column::new()
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .child(DecoratedBox::new().class("grow").child(inner))
                    .child(Text::new("подпись"))
            }));
        let mut harness = TestHarness::new(Box::new(app));
        let styles =
            harness.apply_mss(".grow { flex-grow: 1; } .frame { border: 1 solid #000000; }");
        for _ in 0..3 {
            harness.frame(Some(&styles), width, height);
        }
        let shown = zoom.get_untracked() * SIZE.x as f32 * CELL;
        assert!(shown <= width + 0.5, "ширина {shown} в окне {width}");
        let both = (width / 800.0).min(height / 600.0);
        assert!(
            (zoom.get_untracked() - both).abs() < 0.08,
            "{}",
            zoom.get_untracked()
        );
    }
}

#[test]
fn drop_from_a_palette_lands_on_the_cell_under_the_pointer() {
    let mut editor = Editor::new(true);
    editor.pan.set(Point::new(30.0, 20.0));
    editor.zoom.set(1.5);
    editor.show();
    let data = crate::input::DragData::new("symbol", "pump", 0);
    let position = editor.at(40.0, 25.0);
    let drop = Event::Drop {
        position,
        data: data.clone(),
    };
    let result = editor.harness.tree.dispatch_drag_event(&drop);
    assert!(result.is_handled());
    let at = c(40, 25);
    assert_eq!(editor.apply(), [DiagramEdit::Drop { at, data }]);
}

#[test]
fn links_are_picked_together_by_shift_click_and_by_frame() {
    let mut e = Editor::new(true);
    e.drag((8.0, 8.0), (24.0, 22.0));
    let Doc { nodes, links } = e.history.current().clone();
    let second = links[1].id;
    let path = route::routes(SIZE, &nodes, &links).remove(1);
    let long =
        |pair: &&[DiagramCell]| (pair[0].x - pair[1].x).abs() + (pair[0].y - pair[1].y).abs();
    let longest = path.windows(2).max_by_key(long).unwrap();
    let (x, y) = (
        (longest[0].x + longest[1].x) as f32 / 2.0,
        (longest[0].y + longest[1].y) as f32 / 2.0,
    );
    e.click(12.0, 8.0);
    e.hold(true, false);
    let edits = e.click(x, y);
    assert_eq!(edits, [DiagramEdit::Select(vec![9, second])]);
    assert_eq!(e.click(x, y), [DiagramEdit::Select(vec![9])]);
    let edits = e.drag((3.0, 5.0), (40.0, 40.0));
    assert_eq!(edits, [DiagramEdit::Select(vec![1, 2, 3, 9, second])]);
    e.hold(false, false);
    let edits = e.drag((6.0, 7.0), (6.0, 9.0));
    let ids = vec![1, 2, 3];
    assert_eq!(edits, [DiagramEdit::Move { ids, by: c(0, 2) }]);
    assert_eq!(e.key(Key::Delete).len(), 1);
    assert!(e.history.current().links.is_empty());
}
