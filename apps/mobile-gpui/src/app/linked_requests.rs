//! The pull requests linked to the open thread: their rows, their sheet and how one is linked.
use super::popup::{self, Item};
use super::thread_sheet::{fit, text};
use super::*;
use crate::icons;
use crate::net::thread_actions::{Action, Target};
use crate::net::thread_git::Term;
use crate::pull_request_link::{self, Refusal};
use crate::shell_model::PullRequestState;
use crate::shell_model::open::{Checks, Link, Review};
use gpui::{Div, Stateful};
use std::sync::Arc;

pub(super) fn key(link: &Link) -> String {
    format!("{}/{}#{}", link.host, link.repository, link.number)
}

fn target(link: &Link) -> Target {
    Target {
        host: link.host.clone(),
        repository: link.repository.clone(),
        number: link.number,
    }
}

pub(super) fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut words = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            words.push(',');
        }
        words.push(digit);
    }
    words
}

fn emerald(p: appearance::Palette) -> u32 {
    if p.light { 0x009966 } else { 0x00d492 }
}

fn state_look(
    state: &PullRequestState,
    p: appearance::Palette,
) -> (&'static str, u32, Option<&'static str>) {
    let violet = if p.light { 0x7f22fe } else { 0xa684ff };
    match state {
        PullRequestState::Unknown => ("arrow.triangle.pull", p.tertiary, None),
        PullRequestState::Open => ("arrow.triangle.pull", emerald(p), Some("Open")),
        PullRequestState::Draft => ("git.pull-request.draft", p.tertiary, Some("Draft")),
        PullRequestState::Merged => ("arrow.triangle.merge", violet, Some("Merged")),
        PullRequestState::Closed => ("git.pull-request.closed", p.danger, Some("Closed")),
    }
}

fn conflict_mark(surface: u32, p: appearance::Palette) -> Div {
    let mark = |ink: u32, stroke: f32| {
        svg_mark(ink, stroke)
            .absolute()
            .top_0()
            .left_0()
            .size(px(15.))
    };
    div()
        .absolute()
        .right(px(-3.5))
        .bottom(px(-3.5))
        .size(px(15.))
        .child(mark(surface, 6.))
        .child(mark(p.danger, 2.5))
}

fn svg_mark(ink: u32, stroke: f32) -> gpui::Img {
    let fill = if stroke > 3. {
        format!("#{ink:06x}")
    } else {
        "none".into()
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{ink:06x}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"><path fill="{fill}" d="M10.363 3.591l-8.106 13.534a1.914 1.914 0 0 0 1.636 2.871h16.214a1.914 1.914 0 0 0 1.636 -2.87l-8.106 -13.536a1.914 1.914 0 0 0 -3.274 0"/><path d="M12 9v4M12 16h.01"/></svg>"##
    );
    gpui::img(Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::SVG,
        svg.into_bytes(),
    )))
}

impl App {
    /// The words for a request to merge at the thread's own host.
    pub(super) fn project_term(&self) -> Term {
        let home = self
            .thread_detail()
            .and_then(|detail| detail.facts.home.as_ref());
        Term::of_host(home.and_then(|home| home.provider.as_deref()))
    }

    pub(super) fn linked_counts(&self, links: &[Link]) -> String {
        let open = links.iter().filter(|link| link.open()).count();
        self.local("{open} open · {linked} linked")
            .replace("{open}", &open.to_string())
            .replace("{linked}", &links.len().to_string())
    }

    /// Empty until the environment has said what it can do.
    fn linked_requests(&self) -> &[Link] {
        let known = self.thread_env().is_some_and(|env| env.info.is_some());
        self.thread_detail()
            .filter(|_| known)
            .map_or(&[], |detail| detail.facts.links.as_slice())
    }

    pub(super) fn edits_links(&self) -> bool {
        self.operates_thread() && self.thread_env().is_some_and(|env| env.info.is_some())
    }

    /// Fetches the pictures of the listed authors that are not known yet.
    pub(super) fn load_avatars(&mut self, cx: &Context<Self>) {
        let wanted: Vec<_> = self
            .linked_requests()
            .iter()
            .filter_map(|link| link.author.as_ref()?.avatar.clone())
            .collect();
        self.load_pictures(wanted, cx);
    }

    fn avatar(&self, author: &crate::shell_model::open::Author, p: appearance::Palette) -> Div {
        let side = fit(16.);
        let picture = author
            .avatar
            .as_ref()
            .and_then(|url| self.kept_thumbnail(url));
        let circle = div().flex_none().size(px(side)).rounded_full();
        match picture {
            Some(picture) => circle.child(
                gpui::img(gpui::ImageSource::Render(picture))
                    .size(px(side))
                    .rounded_full(),
            ),
            None => {
                let letter = author.login.chars().next().unwrap_or('?');
                circle
                    .bg(rgb(p.panel))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(side * 0.45))
                    .line_height(px(side))
                    .font_weight(crate::MEDIUM)
                    .text_color(rgb(p.muted))
                    .child(letter.to_uppercase().to_string())
            }
        }
    }

    fn request_words(&self, link: &Link) -> String {
        let term = Term::of_url(&link.url);
        let title = if link.state == PullRequestState::Unknown {
            self.local("waiting for host state")
        } else {
            link.title.clone()
        };
        let named = self
            .local(term.pick([
                "Pull request {number}, {title}",
                "Merge request {number}, {title}",
                "Change request {number}, {title}",
            ]))
            .replace("{number}", &link.number.to_string())
            .replace("{title}", &title);
        let p = self.settings.prefs.appearance.palette();
        let mut parts = vec![named];
        parts.extend(state_look(&link.state, p).2.map(|label| self.local(label)));
        if link.conflict {
            parts.push(match &link.base {
                Some(base) => self
                    .local("conflicts with {branch}")
                    .replace("{branch}", base),
                None => self.local("has conflicts"),
            });
        }
        parts.push(link.repository.clone());
        if let Some(size) = link.stack {
            parts.push(
                self.local_count("stack of {size}", size as i64)
                    .replace("{size}", &size.to_string()),
            );
        }
        if link.open() {
            if link.watched {
                parts.push(self.local("watching"));
            }
            parts.extend(link.checks.map(|checks| {
                self.local(match checks {
                    Checks::Passing => "checks passing",
                    Checks::Failing => "checks failing",
                    Checks::Pending => "checks pending",
                })
            }));
            parts.extend(link.review.map(|review| {
                self.local(match review {
                    Review::Approved => "Reviews approved",
                    Review::ChangesRequested => "Changes requested",
                    Review::Required => "Review required",
                })
            }));
        }
        parts.join(", ")
    }

    fn request_row(
        &self,
        link: &Link,
        separator: bool,
        surface: u32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let (icon, ink, _) = state_look(&link.state, p);
        let open = link.open();
        let checks = link.checks.filter(|_| open).map(|checks| match checks {
            Checks::Passing => ("checkmark.circle", emerald(p)),
            Checks::Failing => ("xmark.circle.fill", p.danger),
            Checks::Pending => ("clock", p.warning),
        });
        let review = link.review.filter(|_| open).map(|review| match review {
            Review::ChangesRequested => ("person.fill.xmark", p.danger),
            Review::Approved => ("person.fill.checkmark", emerald(p)),
            Review::Required => ("person.badge.clock", p.tertiary),
        });
        let now = now_ms();
        let updated = link
            .updated_ms
            .map(|updated| crate::shell_model::relative_time(Some(updated), now));
        let small = |ink: u32| text(12., 16., ink).flex_none();
        let title = if link.state == PullRequestState::Unknown {
            self.local("Waiting for host state")
        } else {
            link.title.clone()
        };
        let id = key(link);
        let url = link.url.clone();
        let depth = link.depth.min(3) as f32;
        let row = div()
            .id(SharedString::from(format!("linked-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("linked-{id}")
            })
            .role(gpui::Role::Button)
            .aria_label(self.request_words(link))
            .pl(px(fit(16. + depth * 16.)))
            .pr(px(fit(14.)))
            .rounded(px(fit(10.5)))
            .flex()
            .gap(px(fit(10.5)))
            .active(move |d| d.bg(rgb(p.subtle)))
            .when(link.depth > 0, |d| {
                d.child(div().flex_none().ml(px(fit(-7.))).w(px(1.)).bg(rgb(p.line)))
            })
            .child(
                div().flex_none().pt(px(fit(8.75))).child(
                    div()
                        .relative()
                        .size(px(fit(20.)))
                        .child(icons::feed(icon, fit(20.), ink))
                        .when(link.conflict, |d| d.child(conflict_mark(surface, p))),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(fit(3.5)))
                    .py(px(fit(8.75)))
                    .when(separator, |d| {
                        d.border_b_1().border_color(appearance::tint(p.line, 0.7))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(fit(5.25)))
                            .children(link.author.as_ref().map(|author| self.avatar(author, p)))
                            .child(
                                text(13., 17., p.muted)
                                    .min_w_0()
                                    .truncate()
                                    .child(link.repository.clone()),
                            )
                            .child(
                                text(13., 17., p.tertiary)
                                    .flex_none()
                                    .child(format!("#{}", link.number)),
                            )
                            .child(div().flex_1())
                            .children(link.stack.map(|size| {
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(fit(3.5)))
                                    .child(icons::feed("square.3.layers.3d", fit(12.), p.muted))
                                    .child(small(p.muted).child(size.to_string()))
                            }))
                            .when(open && link.watched, |d| {
                                d.child(icons::feed("eye", fit(13.), p.muted))
                            })
                            .children(
                                [checks, review]
                                    .into_iter()
                                    .flatten()
                                    .map(|(icon, ink)| icons::feed(icon, fit(13.), ink)),
                            )
                            .when(link.additions + link.deletions > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .gap(px(fit(7.)))
                                        .font_weight(crate::MEDIUM)
                                        .when(link.additions > 0, |d| {
                                            d.child(
                                                small(emerald(p))
                                                    .child(format!("+{}", grouped(link.additions))),
                                            )
                                        })
                                        .when(link.deletions > 0, |d| {
                                            d.child(
                                                small(p.danger)
                                                    .child(format!("−{}", grouped(link.deletions))),
                                            )
                                        }),
                                )
                            })
                            .children(updated.map(|updated| small(p.tertiary).child(updated))),
                    )
                    .child(
                        text(16., 17.5, p.text)
                            .font_weight(crate::MEDIUM)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(title),
                    ),
            )
            .on_click(move |_, _, cx| cx.open_url(&url));
        self.opens_popup(row, popup::Kind::PullRequest(id), true, cx)
    }

    pub(super) fn request_rows(&self, surface: u32, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let links = self.linked_requests();
        links
            .iter()
            .enumerate()
            .map(|(index, link)| self.request_row(link, index + 1 < links.len(), surface, cx))
            .collect()
    }

    pub(super) fn requests_body(&self, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let rows = self.request_rows(p.bg, cx);
        if rows.is_empty() {
            return text(14., 19., p.muted)
                .pt(px(fit(21.)))
                .text_center()
                .child(self.local(self.project_term().pick([
                    "No linked pull requests.",
                    "No linked merge requests.",
                    "No linked change requests.",
                ])));
        }
        div()
            .px(px(fit(8.)))
            .child(
                text(13., 17., p.muted)
                    .px(px(fit(14.)))
                    .pt(px(fit(7.)))
                    .pb(px(fit(3.5)))
                    .child(self.linked_counts(self.linked_requests())),
            )
            .children(rows)
    }

    pub(super) fn link_request_label(&self) -> String {
        self.local(self.project_term().pick([
            "Link pull request",
            "Link merge request",
            "Link change request",
        ]))
    }

    pub(super) fn link_request_button(
        &self,
        p: appearance::Palette,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let ink = if p.light { 0x111111 } else { p.text };
        self.edits_links().then(|| {
            thread_settings::round_button("link-request", self.link_request_label(), p)
                .size(px(42.))
                .top(px(18.7))
                .right(px(18.4))
                .child(icons::feed("plus", 22., ink))
                .on_click(cx.listener(|app, _, window, cx| app.ask_for_link(window, cx)))
        })
    }

    fn link(&self, id: &str) -> Option<&Link> {
        self.linked_requests().iter().find(|link| key(link) == id)
    }

    pub(super) fn request_title(&self, id: &str) -> Option<String> {
        let link = self.link(id)?;
        Some(format!("#{} · {}", link.number, link.repository))
    }

    pub(super) fn request_items(&self, id: &str) -> Vec<Item> {
        let Some((link, detail)) = self.link(id).zip(self.thread_detail()) else {
            return vec![];
        };
        let item = |id: &str, label: &str, icon| Item {
            id: id.into(),
            label: self.local(label),
            icon: Some(icon),
            ..Default::default()
        };
        let mut items = vec![
            item("request-copy", "Copy link", "link"),
            item("request-browser", "Open in browser", "safari"),
        ];
        let can_watch = self.operates_thread()
            && self
                .thread_env()
                .and_then(|env| env.info.as_ref())
                .is_some_and(|info| info.watches_requests);
        if can_watch && link.open() && (link.watched || detail.facts.watches) {
            items.push(if link.watched {
                item("request-watch", "Stop watching", "eye.slash")
            } else {
                item("request-watch", "Watch for changes", "eye")
            });
        }
        if self.edits_links() {
            let label = if link.stacked {
                "Dismiss from thread"
            } else {
                "Unlink from thread"
            };
            items.push(Item {
                danger: true,
                ..item("request-unlink", label, "xmark")
            });
        }
        items
    }

    pub(super) fn choose_request(&mut self, id: &str, item: &str, cx: &mut Context<Self>) {
        let Some(link) = self.link(id) else {
            return;
        };
        match item {
            "request-copy" => cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                gpui::ClipboardItem::new_string(link.url.clone()),
            ),
            "request-browser" => cx.open_url(&link.url),
            "request-watch" => {
                let action = Action::WatchRequest {
                    target: target(link),
                    watching: !link.watched,
                };
                self.ask_thread(action, cx);
            }
            "request-unlink" => {
                let action = Action::UnlinkRequest(target(link));
                self.ask_thread(action, cx);
            }
            _ => {}
        }
    }

    pub(super) fn ask_for_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let (owner, id) = (*owner, id.clone());
        let message = self.project_term().pick([
            "Paste a pull request URL, or enter 123 / #123 for this thread's repository.",
            "Paste a merge request URL, or enter 123 / #123 for this thread's repository.",
            "Paste a change request URL, or enter 123 / #123 for this thread's repository.",
        ]);
        let answer = self.ask_for_text(
            &self.link_request_label(),
            &self.local(message),
            &self.local("Link"),
            window,
        );
        cx.spawn(async move |this, cx| {
            if let Some(entered) = answer.await {
                let _ = this.update(cx, |app, cx| {
                    if matches!(&app.screen, Screen::Thread { owner: known, id: open, .. }
                        if *known == owner && *open == id)
                    {
                        app.link_entered(&entered, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn link_entered(&mut self, entered: &str, cx: &mut Context<Self>) {
        let term = self.project_term();
        let home = self
            .thread_detail()
            .and_then(|detail| detail.facts.home.as_ref());
        let refusal = match pull_request_link::resolve(entered, home) {
            Ok(reference) => return self.ask_thread(Action::LinkRequest(reference), cx),
            Err(refusal) => refusal,
        };
        let title = term.pick([
            "Couldn't link this pull request",
            "Couldn't link this merge request",
            "Couldn't link this change request",
        ]);
        let message = match refusal {
            Refusal::Unreadable => term.pick([
                "Use a pull request URL, 123, or #123.",
                "Use a merge request URL, 123, or #123.",
                "Use a change request URL, 123, or #123.",
            ]),
            Refusal::NoRepository => {
                "Paste the full pull request URL; this thread has no repository to resolve the number against."
            }
            Refusal::NoAddress => {
                "Paste a full URL; this project's host has no known {changeRequest} URL."
            }
        };
        let singular = term.pick(["pull request", "merge request", "change request"]);
        let message = self.local(message).replace("{changeRequest}", singular);
        self.report(self.local(title), message, cx);
    }
}
