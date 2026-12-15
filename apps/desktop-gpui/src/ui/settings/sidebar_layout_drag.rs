//! Pointer geometry for the sidebar layout editor. Tokens keep their order while a drag is in
//! flight; the drop target is computed from the lane and token rectangles measured at paint time.

use crate::sidebar_row_layout::{ItemId, Line};
use gpui::{Bounds, Context, IntoElement, Pixels, Point, Render, Window, div, prelude::*, px};

#[derive(Clone, Debug)]
pub struct RowDrag {
    pub key: String,
    pub item: ItemId,
    pub label: String,
}

impl Render for RowDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.label.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub line: Line,
    pub index: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Geometry {
    lanes: Vec<(Line, Bounds<Pixels>)>,
    tokens: Vec<(String, Line, Bounds<Pixels>)>,
}

impl Geometry {
    pub fn clear(&mut self) {
        self.lanes.clear();
        self.tokens.clear();
    }

    pub fn lane(&mut self, line: Line, bounds: Bounds<Pixels>) {
        self.lanes.retain(|(known, _)| *known != line);
        self.lanes.push((line, bounds));
    }

    pub fn token(&mut self, key: String, line: Line, bounds: Bounds<Pixels>) {
        self.tokens.retain(|(known, _, _)| known != &key);
        self.tokens.push((key, line, bounds));
    }

    pub fn target_at(
        &self,
        key: &str,
        item: Option<ItemId>,
        point: Point<Pixels>,
    ) -> Option<DropTarget> {
        let lane = self.lanes.iter().find(|(_, bounds)| {
            point.y >= bounds.top() - px(4.) && point.y <= bounds.bottom() + px(4.)
        })?;
        if lane.0 == Line::Hidden && item == Some(ItemId::Title) {
            return None;
        }
        let index = self
            .tokens
            .iter()
            .filter(|(token, line, bounds)| {
                line == &lane.0
                    && token != key
                    && (bounds.bottom() < point.y
                        || (bounds.top() <= point.y
                            && bounds.left() + bounds.size.width / 2. < point.x))
            })
            .count();
        Some(DropTarget {
            line: lane.0,
            index,
        })
    }
}
