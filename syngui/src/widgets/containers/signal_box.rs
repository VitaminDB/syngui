//! Бокс, размер которого — сигнал: меняется на каждом шаге пальца или анимации
//! без перестройки содержимого (только раскладка). Ребёнок получает ровно этот
//! размер (как у бокса с явной высотой), лишнее обрезается.
//!
//! ```ignore
//! let h = use_signal(210.0f32);
//! SignalBox::new().height(h).child(timeline)
//! ```

use super::IntoWidget;
use crate::core::{Point, Rect, Size};
use crate::input::{Event, EventResult};
use crate::layout::Constraints;
use crate::mss::{ComputedStyle, MssFields};
use crate::render::DisplayList;
use crate::signal::RwSignal;
use crate::widget::{DirtyFlags, Element, ElementId, ElementTree, LayoutHint, UpdateContext, Widget};
use std::any::Any;

pub struct SignalBox {
    width: Option<RwSignal<f32>>,
    height: Option<RwSignal<f32>>,
    clip: bool,
    child: Option<Box<dyn Widget>>,
    classes: Vec<String>,
}

impl Default for SignalBox {
    fn default() -> Self {
        Self::new()
    }
}

impl SignalBox {
    pub fn new() -> Self {
        Self { width: None, height: None, clip: true, child: None, classes: Vec::new() }
    }

    /// Ширина из сигнала (без неё — как у родителя).
    pub fn width(mut self, w: RwSignal<f32>) -> Self {
        self.width = Some(w);
        self
    }

    /// Высота из сигнала (без неё — по содержимому).
    pub fn height(mut self, h: RwSignal<f32>) -> Self {
        self.height = Some(h);
        self
    }

    /// Обрезать содержимое по боксу (по умолчанию да).
    pub fn clip(mut self, on: bool) -> Self {
        self.clip = on;
        self
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        crate::widget::push_classes(&mut self.classes, class.into());
        self
    }

    pub fn child<M>(mut self, child: impl IntoWidget<M>) -> Self {
        self.child = Some(child.into_widget());
        self
    }
}

impl Widget for SignalBox {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(SignalBoxElement {
            id: ElementId::new(),
            bounds: Rect::zero(),
            width: self.width,
            height: self.height,
            seen: (f32::NAN, f32::NAN),
            clip: self.clip,
            classes: self.classes.clone(),
            dirty_flags: DirtyFlags::LAYOUT | DirtyFlags::RENDER,
            mss: MssFields::new(),
        })
    }

    fn can_update(&self, other: &dyn Any) -> bool {
        other.is::<Self>()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn mount(&self, tree: &mut ElementTree, parent_id: ElementId) {
        if let Some(child) = &self.child {
            let el = child.create_element();
            let id = tree.insert_with_type_id(el, Some(parent_id), child.as_any().type_id());
            child.mount(tree, id);
        }
    }

    fn child_widgets(&self) -> Vec<&dyn Widget> {
        self.child.as_ref().map(|c| vec![c.as_ref() as &dyn Widget]).unwrap_or_default()
    }

    fn widget_classes(&self) -> &[String] {
        &self.classes
    }
}

pub struct SignalBoxElement {
    id: ElementId,
    bounds: Rect,
    width: Option<RwSignal<f32>>,
    height: Option<RwSignal<f32>>,
    /// Размер, по которому была последняя раскладка.
    seen: (f32, f32),
    clip: bool,
    classes: Vec<String>,
    dirty_flags: DirtyFlags,
    mss: MssFields,
}

impl SignalBoxElement {
    fn current(&self) -> (Option<f32>, Option<f32>) {
        (
            self.width.map(|s| s.get_untracked().max(0.0)),
            self.height.map(|s| s.get_untracked().max(0.0)),
        )
    }

    fn subscribe(&self) {
        for s in [self.width, self.height].into_iter().flatten() {
            s.subscribe_element(self.id);
        }
    }

    fn changed(&self) -> bool {
        let (w, h) = self.current();
        w.is_some_and(|w| w != self.seen.0) || h.is_some_and(|h| h != self.seen.1)
    }
}

impl Element for SignalBoxElement {
    fn update(&mut self, widget: &dyn Widget, _ctx: &mut UpdateContext) {
        if let Some(w) = widget.as_any().downcast_ref::<SignalBox>() {
            self.width = w.width;
            self.height = w.height;
            self.clip = w.clip;
            self.subscribe();
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
        }
    }

    fn on_signal_change(&mut self) -> bool {
        if self.changed() {
            self.mark_dirty(DirtyFlags::LAYOUT | DirtyFlags::RENDER);
            return true;
        }
        false
    }

    fn layout(&mut self, constraints: Constraints) -> Size {
        let (w, h) = self.current();
        let fit = |v: f32, max: f32| if max.is_finite() { max } else { v };
        let size = Size::new(
            w.unwrap_or_else(|| fit(0.0, constraints.max_width)),
            h.unwrap_or_else(|| fit(0.0, constraints.max_height)),
        );
        self.seen = (w.unwrap_or(f32::NAN), h.unwrap_or(f32::NAN));
        self.bounds = Rect::new(self.bounds.origin, size);
        size
    }

    fn explicit_dimensions(&self, _pw: f32, _ph: f32) -> (Option<f32>, Option<f32>) {
        self.current()
    }

    fn layout_hint(&self) -> LayoutHint {
        LayoutHint::Container { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 }
    }

    fn clip_content(&self) -> bool {
        self.clip
    }

    fn build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        self.mss.paint_background(list, self.bounds);
    }

    fn post_build_display_list(&self, list: &mut DisplayList, _clip: Rect) {
        self.mss.paint_border(list, self.bounds);
    }

    fn handle_event(&mut self, _event: &Event, _ctx: &mut crate::widget::context::EventContext) -> EventResult {
        EventResult::Ignored
    }

    fn passthrough_hit_test(&self) -> bool {
        true
    }

    fn children(&self) -> &[ElementId] {
        &[]
    }

    fn bounds(&self) -> Rect {
        self.bounds
    }

    fn set_position(&mut self, pos: Point) {
        self.bounds.origin = pos;
    }

    fn mark_dirty(&mut self, flags: DirtyFlags) {
        self.dirty_flags |= flags;
    }

    fn clear_dirty(&mut self, flags: DirtyFlags) {
        self.dirty_flags.remove(flags);
    }

    fn is_dirty(&self, flags: DirtyFlags) -> bool {
        self.dirty_flags.contains(flags)
    }

    fn id(&self) -> ElementId {
        self.id
    }

    fn set_id(&mut self, id: ElementId) {
        self.id = id;
    }

    fn mount(&mut self, _tree: &mut ElementTree) {
        self.subscribe();
    }

    fn element_type_name(&self) -> &str {
        "SignalBox"
    }

    fn set_classes(&mut self, classes: Vec<String>) {
        self.classes = classes;
        self.mark_dirty(DirtyFlags::RENDER);
    }

    fn get_classes(&self) -> &[String] {
        &self.classes
    }

    fn reset_mss_styles(&mut self) {
        self.mss.reset();
    }

    fn mss(&self) -> Option<&MssFields> {
        Some(&self.mss)
    }

    fn mss_mut(&mut self) -> Option<&mut MssFields> {
        Some(&mut self.mss)
    }

    fn apply_computed_style(&mut self, style: &ComputedStyle) {
        self.mss.apply(style);
        self.mark_dirty(DirtyFlags::RENDER);
    }
}
