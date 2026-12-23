//! `Diagram` — поле с узлами, портами и связями: мнемосхемы, схемы процессов,
//! редакторы графов. Связи прокладываются сами под прямыми углами в обход
//! узлов; вид узлов и связей рисует приложение.
//!
//! Виджет не меняет документ. Перенос, соединение, удаление и прочее приходят
//! приложению правками [`DiagramEdit`], а оно применяет их к своим данным (для
//! отмены — [`crate::core::UndoHistory`]) и отдаёт новые узлы и связи.
//!
//! Сдвиг и масштаб поля — у [`crate::widgets::PanZoomViewport`]: нажатие на
//! пустом месте `Diagram` отдаёт ему.
//!
//! ```ignore
//! PanZoomViewport::new().pan(pan).zoom(zoom).fit(fit).child(
//!     Diagram::new(DiagramCell::new(96, 54), nodes, links)
//!         .cell(10.0)
//!         .editable(true)
//!         .selected(selected.get())
//!         .paint_node(|ctx, node| { … })
//!         .on_edit(move |edit| { … }),
//! )
//! ```
//!
//! Мышь: щелчок выбирает, Shift или Ctrl добавляют к выбранному, Shift с
//! пустого места тянет рамку, от порта тянется связь, отрезок связи
//! сдвигается поперёк себя. Клавиши: стрелки двигают на клетку (с Shift — на
//! пять), Delete удаляет, Esc снимает выбор.
//!
//! Цвета из MSS: `color` — узлы и связи по умолчанию, `background-color` —
//! поле, `accent-color` — выбор, порты и направляющие.

mod element;
mod model;
mod route;
#[cfg(test)]
mod tests;

use std::any::Any;
use std::sync::Arc;

use crate::core::canvas::CanvasContext;
use crate::core::Size;
use crate::widget::{Element, ElementId, ElementTree, Widget};

pub use model::{
    shift_diagram_links, DiagramCell, DiagramEdit, DiagramEnd, DiagramLink, DiagramNode,
    DiagramPort, DiagramSide,
};

/// Узел для рисования: начало координат холста — левый верхний угол узла.
pub struct DiagramNodeView {
    pub id: u64,
    pub size: Size,
    pub cell: f32,
    pub selected: bool,
    pub hovered: bool,
}

/// Связь для рисования: точки — углы трассы в координатах поля.
pub struct DiagramLinkView<'a> {
    pub id: u64,
    pub points: &'a [(f32, f32)],
    pub cell: f32,
    pub selected: bool,
    pub hovered: bool,
}

pub(super) type NodePainter = Arc<dyn Fn(&mut CanvasContext, &DiagramNodeView) + Send + Sync>;
pub(super) type LinkPainter = Arc<dyn Fn(&mut CanvasContext, &DiagramLinkView) + Send + Sync>;
pub(super) type EditCallback = Arc<dyn Fn(DiagramEdit) + Send + Sync>;

pub struct Diagram {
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
    classes: Vec<String>,
}

impl Diagram {
    pub fn new(
        size: DiagramCell,
        nodes: impl Into<Arc<Vec<DiagramNode>>>,
        links: impl Into<Arc<Vec<DiagramLink>>>,
    ) -> Self {
        Self {
            size,
            nodes: nodes.into(),
            links: links.into(),
            cell: 10.0,
            selected: Vec::new(),
            editable: false,
            placing: None,
            paint_node: None,
            paint_link: None,
            on_edit: None,
            classes: Vec::new(),
        }
    }

    /// Сторона клетки в пикселях при масштабе 1.
    pub fn cell(mut self, px: f32) -> Self {
        self.cell = px.max(1.0);
        self
    }

    pub fn selected(mut self, ids: Vec<u64>) -> Self {
        self.selected = ids;
        self
    }

    /// Без правки доступны только выбор и открытие узлов.
    pub fn editable(mut self, on: bool) -> Self {
        self.editable = on;
        self
    }

    /// Режим установки: у курсора контур будущего узла этого размера, щелчок
    /// присылает [`DiagramEdit::Place`].
    pub fn placing(mut self, size: Option<DiagramCell>) -> Self {
        self.placing = size;
        self
    }

    pub fn paint_node(
        mut self,
        paint: impl Fn(&mut CanvasContext, &DiagramNodeView) + Send + Sync + 'static,
    ) -> Self {
        self.paint_node = Some(Arc::new(paint));
        self
    }

    pub fn paint_link(
        mut self,
        paint: impl Fn(&mut CanvasContext, &DiagramLinkView) + Send + Sync + 'static,
    ) -> Self {
        self.paint_link = Some(Arc::new(paint));
        self
    }

    pub fn on_edit(mut self, edit: impl Fn(DiagramEdit) + Send + Sync + 'static) -> Self {
        self.on_edit = Some(Arc::new(edit));
        self
    }

    pub fn class(mut self, class: impl Into<String>) -> Self {
        crate::widget::push_classes(&mut self.classes, class.into());
        self
    }
}

impl Widget for Diagram {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(element::DiagramElement::new(self))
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

    fn mount(&self, _tree: &mut ElementTree, _parent_id: ElementId) {}

    fn widget_classes(&self) -> &[String] {
        &self.classes
    }
}
