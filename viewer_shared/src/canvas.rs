//! Shared drawing descriptions and egui text layout, submitted in exact order.
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};
use std::cell::RefCell;

pub struct CanvasFrame {
    pub rect: Rect,
    pub shapes: Vec<egui::epaint::ClippedShape>,
}

pub(crate) struct CanvasPainter {
    painter: Painter,
    native: bool,
    shapes: RefCell<Vec<egui::epaint::ClippedShape>>,
}

impl CanvasPainter {
    pub fn new(painter: Painter, native: bool) -> Self {
        Self {
            painter,
            native,
            shapes: RefCell::new(Vec::new()),
        }
    }

    pub fn add(&self, shape: Shape) {
        if self.native {
            self.shapes.borrow_mut().push(egui::epaint::ClippedShape {
                clip_rect: self.painter.clip_rect(),
                shape,
            });
        } else {
            self.painter.add(shape);
        }
    }

    pub fn rect_filled(&self, rect: Rect, radius: impl Into<CornerRadius>, color: Color32) {
        self.add(Shape::rect_filled(rect, radius, color));
    }

    pub fn rect_stroke(
        &self,
        rect: Rect,
        radius: impl Into<CornerRadius>,
        stroke: Stroke,
        kind: StrokeKind,
    ) {
        self.add(Shape::rect_stroke(rect, radius, stroke, kind));
    }

    pub fn circle_filled(&self, center: Pos2, radius: f32, color: Color32) {
        self.add(Shape::circle_filled(center, radius, color));
    }

    pub fn circle_stroke(&self, center: Pos2, radius: f32, stroke: Stroke) {
        self.add(Shape::circle_stroke(center, radius, stroke));
    }

    pub fn line_segment(&self, points: [Pos2; 2], stroke: Stroke) {
        self.add(Shape::line_segment(points, stroke));
    }

    pub fn text(
        &self,
        pos: Pos2,
        anchor: egui::Align2,
        text: impl ToString,
        font: egui::FontId,
        color: Color32,
    ) {
        if self.native {
            let galley = self.painter.layout_no_wrap(text.to_string(), font, color);
            let rect = anchor.anchor_size(pos, galley.size());
            self.add(Shape::galley(rect.min, galley, color));
        } else {
            self.painter.text(pos, anchor, text, font, color);
        }
    }

    pub fn finish(self, rect: Rect) -> CanvasFrame {
        CanvasFrame {
            rect,
            shapes: self.shapes.into_inner(),
        }
    }
}
