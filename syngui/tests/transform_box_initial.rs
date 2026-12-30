//! TransformBox сразу берёт размер из сигнала, а не после первого его изменения.
//! (Положение — сдвиг при рисовании, в `bounds` его нет.)

use syngui::prelude::*;
use syngui::testing::*;
use syngui::widgets::TransformBox;

#[test]
fn initial_size_comes_from_signal() {
    let size = use_signal(Size::new(120.0, 70.0));
    let widget = Stack::new().child(
        TransformBox::new()
            .child(DecoratedBox::new().class("inner"))
            .size_signal(size),
    );
    let mut h = TestHarness::new(Box::new(widget));
    h.layout(400.0, 300.0);
    let b = h.element_bounds(h.find_by_class("inner")[0]);
    assert_eq!((b.size.width, b.size.height), (120.0, 70.0), "{b:?}");
}
