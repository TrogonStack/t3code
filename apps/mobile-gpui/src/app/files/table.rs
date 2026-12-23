//! Comma and tab separated files as a table.
use super::super::draft::document::{detect, records};
use super::*;
use gpui::{ListAlignment, ListOffset, ListState, Pixels, list};

const ROWS: usize = 100;
const COLUMNS: usize = 30;
const COLUMN: f32 = 168.;
/// UTF-16 units of a cell that are shown.
const CELL: usize = 2_000;

pub(super) struct Rows {
    rows: Vec<Vec<SharedString>>,
    partial: bool,
}

impl Rows {
    pub(super) fn read(path: &str, contents: &str, truncated: bool) -> Self {
        let text = contents.strip_prefix('\u{feff}').unwrap_or(contents);
        let tabs = path.to_lowercase().ends_with(".tsv");
        let delimiter = if tabs { b'\t' } else { detect(text, truncated) };
        let (mut rows, mut partial) = (vec![], false);
        for record in records(text, delimiter).take(ROWS + 1) {
            if rows.len() == ROWS {
                partial = true;
                break;
            }
            partial |= record.len() > COLUMNS;
            let cells = record.iter().take(COLUMNS).map(|cell| {
                let mut units = 0;
                let end = cell.char_indices().find_map(|(at, ch)| {
                    units += ch.len_utf16();
                    (units > CELL).then_some(at)
                });
                partial |= end.is_some();
                SharedString::from(cell[..end.unwrap_or(cell.len())].to_owned())
            });
            rows.push(cells.collect());
        }
        Self { rows, partial }
    }
}

pub(super) struct Table {
    rows: Rc<Rows>,
    list: ListState,
}

impl Table {
    pub(super) fn new(rows: Rows) -> Self {
        Self {
            list: ListState::new(rows.rows.len() + 1, ListAlignment::Top, px(400.)),
            rows: Rc::new(rows),
        }
    }

    pub(super) fn replace(&mut self, rows: Rows) {
        let top = self.list.logical_scroll_top();
        *self = Self::new(rows);
        self.list.scroll_to(ListOffset {
            item_ix: top.item_ix.min(self.rows.rows.len()),
            offset_in_item: px(0.),
        });
    }

    pub(super) fn scrolled(&self) -> bool {
        let top = self.list.logical_scroll_top();
        top.item_ix > 0 || top.offset_in_item > px(1.)
    }

    pub(super) fn partial(&self) -> bool {
        self.rows.partial
    }

    pub(super) fn element(&self, top: Pixels, bottom: f32, p: &appearance::Palette) -> AnyElement {
        let columns = self.rows.rows.iter().map(Vec::len).max().unwrap_or(0);
        let (rows, ink, line, head) = (self.rows.clone(), p.text, p.line, p.subtle);
        let body = list(self.list.clone(), move |index, _, _| {
            let Some(row) = index.checked_sub(1) else {
                return div().h(top).into_any_element();
            };
            let cells = rows.rows.get(row).into_iter().flatten().map(|cell| {
                text(14., 20., ink)
                    .flex_none()
                    .w(px(COLUMN))
                    .border_r_1()
                    .border_b_1()
                    .border_color(rgb(line))
                    .px(px(10.5))
                    .py(px(7.))
                    .when(row == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(cell.clone())
            });
            div()
                .flex()
                .when(row == 0, |d| {
                    d.child(div().absolute().size_full().bg(rgb(head)))
                })
                .relative()
                .children(cells)
                .into_any_element()
        })
        .h_full()
        .w(px(columns as f32 * COLUMN))
        .pb(px(bottom));
        let mut page = div()
            .id("file-table")
            .size_full()
            .flex()
            .overflow_x_scroll()
            .child(div().flex_none().h_full().child(body));
        page.style().restrict_scroll_to_axis = Some(true);
        page.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_shows_its_start_and_says_when_there_is_more() {
        let read = |text: &str| Rows::read("a.csv", text, false);
        let small = read("\u{feff}name;note\r\n\"a;b\";\"two\nlines\"\r\n");
        assert_eq!(small.rows[1], ["a;b", "two\nlines"]);
        assert!(!small.partial);
        assert!(!read(&"a,b\n".repeat(ROWS)).partial);
        let long = read(&"a,b\n".repeat(ROWS + 1));
        assert!(long.partial && long.rows.len() == ROWS);
        let wide = read(&vec!["x"; COLUMNS + 1].join(","));
        assert!(wide.partial && wide.rows[0].len() == COLUMNS);
        let huge = read(&format!("{}🐦,b", "x".repeat(CELL - 1)));
        assert!(huge.partial && huge.rows[0][0].len() == CELL - 1);
    }
}
