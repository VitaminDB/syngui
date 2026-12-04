//! `SignalBox`: высота из сигнала — смена сигнала меняет раскладку без перестройки,
//! ребёнок получает ровно эту высоту.

use syngui::prelude::*;
use syngui::testing::TestHarness;
use syngui::widgets::containers::SignalBox;

#[test]
fn height_follows_signal_and_child_fills_it() {
    syngui::signal::allow_signal_reads_on_this_thread();
    let h = use_signal(120.0f32);
    let root = Column::new()
        .child(SignalBox::new().height(h).class("sb").child(DecoratedBox::new().class("inner").class("grow")))
        .child(DecoratedBox::new().class("below").style("height", 50.0));
    let mut t = TestHarness::new(Box::new(root));
    let engine = t.apply_mss(".grow { flex-grow: 1; }");
    for _ in 0..2 {
        t.frame(Some(&engine), 300.0, 600.0);
    }
    let sb = t.find_by_class("sb")[0];
    let inner = t.find_by_class("inner")[0];
    let below = t.find_by_class("below")[0];
    assert_eq!(t.element_bounds(sb).size.height, 120.0);
    assert_eq!(t.element_bounds(inner).size.height, 120.0);
    assert_eq!(t.element_bounds(below).origin.y, 120.0);
    h.set(260.0);
    for _ in 0..2 {
        t.frame(Some(&engine), 300.0, 600.0);
    }
    // тот же элемент — не перестроен, только раскладка
    assert_eq!(t.find_by_class("inner")[0], inner);
    assert_eq!(t.element_bounds(sb).size.height, 260.0);
    assert_eq!(t.element_bounds(inner).size.height, 260.0);
    assert_eq!(t.element_bounds(below).origin.y, 260.0);
}
