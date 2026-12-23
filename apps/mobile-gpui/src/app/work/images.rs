use super::*;
use crate::net::media::{Asset, file_name};

const GAP: f32 = 8.;

impl App {
    /// The pictures of a row of viewed images that have loaded or can, with their names.
    pub(in crate::app) fn viewed_images(&self, row: &str) -> Option<Vec<(String, String)>> {
        let shown = self.work.rows.iter().find(|shown| shown.entry.id == row)?;
        let Row::Images(images) = &shown.row else {
            return None;
        };
        Some(
            images
                .iter()
                .filter(|(_, pending)| !pending)
                .map(|(path, _)| (path.clone(), file_name(path).to_owned()))
                .collect(),
        )
    }

    pub(super) fn images_row(
        &mut self,
        row: &str,
        images: Vec<(String, bool)>,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let row = SharedString::from(row.to_owned());
        let width = ((width - GAP) / 2.).floor();
        let mut tiles = Vec::with_capacity(images.len());
        for (index, (path, pending)) in images.into_iter().enumerate() {
            let tile = if pending {
                div()
                    .w(px(width))
                    .h(px(width * 9. / 16.))
                    .rounded(px(10.))
                    .bg(rgb(p.code_bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.spinner(20., p.muted, cx))
            } else {
                let key = Asset::File(path.clone()).key();
                let id = ("viewed-image", index);
                self.remote_picture(&row, id, &key, file_name(&path), width, cx)
            };
            tiles.push(div().w(px(width)).child(tile));
        }
        div().flex().flex_wrap().gap(px(GAP)).children(tiles)
    }
}
