//! A web page, drawing or PDF in the system's web view.
use super::bridge::{self, Event, Listener, View};
use super::preview::Kind;
use super::*;
use gpui::Pixels;
use std::ffi::CString;

const STRIP: f32 = 3.5;

pub(super) struct Web {
    pub(super) view: Listener,
    address: Rc<CString>,
    kind: Kind,
    progress: f32,
    loaded: bool,
    linked: bool,
    problem: Option<Problem>,
}

enum Problem {
    Failed(String),
    Status(u16),
}

/// The page of the server that reads a book, with the address of the book.
pub(super) fn book(asset: &reqwest::Url, name: &str) -> reqwest::Url {
    let mut page = asset.clone();
    page.set_path("/epub-preview.html");
    let file = match asset.query() {
        Some(query) => format!("{}?{query}", asset.path()),
        None => asset.path().to_owned(),
    };
    page.query_pairs_mut()
        .clear()
        .append_pair("file", &file)
        .append_pair("name", name);
    let fields = page.query().map(str::to_owned);
    page.set_query(None);
    page.set_fragment(fields.as_deref());
    page
}

impl Web {
    pub(super) fn new(url: &reqwest::Url, kind: Kind, cx: &Context<App>) -> Option<Self> {
        Some(Self {
            view: Listener::new(cx),
            address: preview::address(url)?,
            kind,
            progress: 0.,
            loaded: false,
            linked: false,
            problem: None,
        })
    }

    pub(super) fn receive(&mut self, event: Event) {
        match event {
            Event::Progress(progress, _) => self.progress = progress as f32,
            Event::Loaded(_) => {
                self.loaded = true;
                self.problem = None;
            }
            Event::Failed(problem) => self.problem = Some(Problem::Failed(problem)),
            Event::Status(status) => self.problem = Some(Problem::Status(status)),
            Event::Linked(linked) => {
                self.linked = linked;
                self.problem = None;
            }
            _ => {}
        }
    }
}

impl App {
    pub(super) fn page_view(
        &self,
        page: &Web,
        top: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.settings.prefs.appearance.palette();
        let detail = page.problem.as_ref().map(|problem| match problem {
            Problem::Status(status) => self
                .local("The server returned HTTP {statusCode}.")
                .replace("{statusCode}", &status.to_string()),
            Problem::Failed(_) if page.kind == Kind::Pdf => {
                self.local("The PDF could not be loaded.")
            }
            Problem::Failed(problem) if problem.trim().is_empty() => {
                self.local("The file could not be rendered.")
            }
            Problem::Failed(problem) => problem.clone(),
        });
        if page.kind == Kind::Epub && detail.is_some() {
            let note = self.file_note(
                Some("No preview for this file"),
                "The file could not be rendered.",
            );
            return div().size_full().pt(top).child(note).into_any_element();
        }
        if page.kind == Kind::Pdf
            && let Some(detail) = detail
        {
            return self
                .notice_view(Notice::Unavailable("Could not load PDF", detail), cx)
                .into_any_element();
        }
        let waiting = !page.loaded && detail.is_none();
        let strip =
            page.kind != Kind::Epub && page.loaded && page.progress > 0. && page.progress < 1.;
        let above = if strip { STRIP } else { 0. };
        let id = page.view.id;
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(top)
            .bg(rgb(p.card))
            .children(detail.map(|detail| {
                div()
                    .flex_none()
                    .px(px(14.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(
                        text(11., 15., p.text)
                            .font_weight(FontWeight::BOLD)
                            .child(self.local("Preview failed")),
                    )
                    .child(text(11., 15., p.muted).mt(px(1.75)).child(detail))
            }))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .top(px(above))
                            .overflow_hidden()
                            .child(
                                bridge::place(View::Page, id, &page.address)
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom_0()
                                    .top(px(-above)),
                            ),
                    )
                    .when(waiting, |d| {
                        let label = match page.kind {
                            Kind::Pdf => "Loading PDF...",
                            Kind::Epub => "Loading file...",
                            _ => "Preparing preview...",
                        };
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(self.file_loading(label, cx)),
                        )
                    })
                    .when(strip, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(STRIP))
                                .bg(rgb(p.track))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(page.progress))
                                        .bg(rgb(p.accent)),
                                ),
                        )
                    }),
            )
            .when(page.linked, |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .px(px(14.))
                        .pt(px(7.))
                        .pb(motion::bottom_inset(window, cx).max(px(7.)))
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .child(
                            self.file_button(
                                "file-back",
                                "Back to document",
                                preview::Look::Secondary,
                            )
                            .on_click(move |_, _, _| bridge::page_back(id)),
                        ),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_opens_in_the_reader_of_its_server() {
        let asset = "https://e.test:8/api/assets/a%20b/c.epub?revision=2";
        let page = book(&asset.parse().unwrap(), "Säge & Co.epub");
        assert_eq!(
            page.as_str(),
            "https://e.test:8/epub-preview.html#file=%2Fapi%2Fassets%2Fa%2520b%2Fc.epub%3Frevision%3D2&name=S%C3%A4ge+%26+Co.epub"
        );
    }
}
