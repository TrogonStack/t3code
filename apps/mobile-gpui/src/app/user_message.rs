use super::*;
use crate::icons;
use crate::net::transcript::Sender;
use appearance::{mix, tint};
use conversation::{BUBBLE_INSET, BUBBLE_PART, bubble_measure, user_bubble};
use gpui::{AvailableSpace, Div, relative, size};
use message_files::Place;

const FOLDED: f32 = 176.;
/// Lines of text that never reach the height that folds, whatever the text size.
const SHORT: usize = 7;
const MUTED: f32 = 0.78;
const GUEST_TINT: u32 = 0xe12afb;

pub(super) fn guest_color(light: bool) -> u32 {
    if light { 0xc800de } else { 0xf4a8ff }
}

fn fold_key(sender: Option<&Sender>, id: &str) -> Option<String> {
    match sender? {
        Sender::Agent { .. } => Some(format!("agent:{id}")),
        Sender::Automation(_) => Some(format!("automation:{id}")),
        Sender::Server | Sender::Guest(_) => None,
    }
}

impl App {
    fn sender(&self, entry: &Entry) -> Option<&Sender> {
        self.media.rows.get(&entry.id)?.sender.as_ref()
    }

    pub(super) fn sender_label(&self, sender: &Sender) -> (Option<&'static str>, String) {
        match sender {
            Sender::Automation(_) => (Some("calendar.badge.clock"), self.local("Automation")),
            Sender::Server => (None, self.local("Sent by T3 Code")),
            Sender::Guest(name) => (None, name.clone()),
            Sender::Agent { title, .. } => {
                let known = self.sender_thread(sender).map(|(_, _, title)| title);
                let label = known
                    .into_iter()
                    .chain([title.clone()])
                    .map(|title| title.trim().to_owned())
                    .find(|title| !title.is_empty())
                    .unwrap_or_else(|| self.local("Agent"));
                (Some("bubble.left.and.bubble.right"), label)
            }
        }
    }

    /// The thread that sent a message, when this client can reach its environment.
    fn sender_thread(&self, sender: &Sender) -> Option<(Owner, String, String)> {
        let Sender::Agent {
            environment,
            thread: Some(thread),
            ..
        } = sender
        else {
            return None;
        };
        let (owner, title) = self.known_thread(environment.as_deref(), thread)?;
        Some((owner, thread.clone(), title))
    }

    /// Where a thread is and its title, when this client can reach its environment.
    pub(super) fn known_thread(
        &self,
        environment: Option<&str>,
        thread: &str,
    ) -> Option<(Owner, String)> {
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        let env = self.environments.iter().find(|env| match environment {
            Some(id) => {
                let info = env.info.as_ref();
                info.and_then(|info| info.environment_id.as_deref()) == Some(id)
            }
            None => env.id == *owner,
        })?;
        let row = env.rows.iter().find(|row| row.id == thread);
        let title = row.map(|row| row.title.clone()).unwrap_or_default();
        Some((env.id, title))
    }

    /// Decides whether a long message folds, before the list lays its row out.
    pub(super) fn measure_message(
        &mut self,
        index: usize,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shown) = self.work.rows.get(index) else {
            return;
        };
        let entry = shown.entry.clone();
        if entry.kind != Kind::User || fold_key(self.sender(&entry), &entry.id).is_some() {
            return;
        }
        let size_of_text = self.settings.prefs.appearance.text_size();
        let key = (entry.text.len(), width.to_bits(), size_of_text.to_bits());
        if self
            .work
            .tall
            .get(&entry.id)
            .is_some_and(|(k, _)| *k == key)
        {
            return;
        }
        let lines = entry.text.lines().count() + entry.text.len() / 40;
        let tall = lines > SHORT && {
            let named = self.named_entry(&entry);
            let blocks = self.markdown.blocks(&named, false);
            let id = SharedString::from(entry.id.clone());
            let measure = bubble_measure(width);
            let across = AvailableSpace::Definite(px(measure));
            let height = transcript::message(&blocks, self, &id, true, measure, cx)
                .into_any_element()
                .layout_as_root(size(across, AvailableSpace::MaxContent), window, cx)
                .height;
            height >= px(2. * FOLDED)
        };
        self.work.tall.insert(entry.id, (key, tall));
    }

    pub(super) fn user_message(
        &mut self,
        entry: &Entry,
        joined: bool,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let sender = self.sender(entry).cloned();
        let fold = fold_key(sender.as_ref(), &entry.id);
        let open = fold.as_ref().is_none_or(|key| self.work.is_open(key));
        let named = self.named_entry(entry);
        let blocks = self.markdown.blocks(&named, false);
        let id = SharedString::from(entry.id.clone());
        let noted = transcript::has_notes(&blocks);
        let mut body = transcript::message(&blocks, self, &id, true, bubble_measure(width), cx);
        let guest = matches!(sender, Some(Sender::Guest(_)));
        let bubble = if guest {
            mix(p.bubble, GUEST_TINT, 0.14)
        } else {
            p.bubble
        };
        if fold.is_none() && self.work.tall.get(&entry.id).is_some_and(|(_, tall)| *tall) {
            body = self.long_message(body, &entry.id, bubble, cx);
        }
        let place = if guest || fold.is_some() {
            Place::Inside(bubble_measure(width))
        } else {
            Place::Above(width * BUBBLE_PART)
        };
        let (files, body) = self.message_media(entry, body, place, cx);
        let above = body.is_some();
        let bubble = match &fold {
            None => body.map(|body| {
                let wide = (width * BUBBLE_PART).max(280.).min(width);
                user_bubble(body, p)
                    .bg(rgb(bubble))
                    .when(noted, |d| d.w(px(wide)).max_w(px(wide)))
            }),
            Some(key) => Some(
                div()
                    .max_w(relative(BUBBLE_PART))
                    .when(open, |d| d.w(relative(BUBBLE_PART)))
                    .rounded(px(20.))
                    .bg(rgb(bubble))
                    .text_color(rgb(p.bubble_text))
                    .children(
                        sender
                            .as_ref()
                            .map(|sender| self.sender_header(sender, entry, key, open, cx)),
                    )
                    .when(open, |d| {
                        d.children(body.map(|body| body.px(px(BUBBLE_INSET)).pb(px(8.75))))
                    }),
            ),
        };
        let name = sender
            .as_ref()
            .filter(|_| fold.is_none())
            .map(|sender| self.sender_label(sender).1);
        let link = sender
            .as_ref()
            .and_then(|sender| self.sender_link(sender, cx));
        div()
            .flex()
            .flex_col()
            .items_end()
            .pb(px(if joined { 3.5 } else { 7. }))
            .children(name.map(|name| {
                div()
                    .debug_selector(|| format!("sender-{}", entry.id))
                    .mb(px(3.5))
                    .pr(px(3.5))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(crate::MEDIUM)
                    .map(|d| {
                        if guest {
                            d.text_color(rgb(guest_color(p.light)))
                        } else {
                            d.text_color(rgb(p.muted)).opacity(0.6)
                        }
                    })
                    .child(name)
            }))
            .children(files.map(|d| d.when(above, |d| d.mb(px(7.)))))
            .children(bubble)
            .when(open, |d| d.children(self.user_meta(entry, link, cx)))
    }

    fn long_message(&self, body: Div, id: &str, bubble: u32, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let key = format!("message:{id}");
        let open = self.work.is_open(&key);
        let row = id.to_owned();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .when(!open, |d| d.h(px(FOLDED)).overflow_hidden())
                    .child(body)
                    .when(!open, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .w_full()
                                .h(px(24.5))
                                .bg(gpui::linear_gradient(
                                    180.,
                                    gpui::linear_color_stop(tint(bubble, 0.), 0.),
                                    gpui::linear_color_stop(rgb(bubble), 1.),
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("unfold-{id}")))
                    .debug_selector(|| format!("unfold-{id}"))
                    .role(gpui::Role::Button)
                    .aria_expanded(open)
                    .mt(px(5.25))
                    .min_h(px(38.5))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .font_weight(crate::MEDIUM)
                    .text_color(tint(p.bubble_text, MUTED))
                    .child(self.local(if open {
                        "Show less"
                    } else {
                        "Show full message"
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx))),
            )
    }

    fn sender_header(
        &self,
        sender: &Sender,
        entry: &Entry,
        key: &str,
        open: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let (icon, label) = self.sender_label(sender);
        let mut lines = entry.text.lines().map(str::trim);
        let summary = lines.find(|line| !line.is_empty()).unwrap_or_default();
        let summary = match sender {
            Sender::Automation(task) => self.task_title(task).unwrap_or(summary),
            _ => summary,
        };
        let summary = summary.to_owned();
        let (key, row) = (key.to_owned(), entry.id.clone());
        div()
            .id(SharedString::from(format!("sender-{}", entry.id)))
            .debug_selector(|| format!("sender-{}", entry.id))
            .role(gpui::Role::Button)
            .aria_label(format!("{label}: {summary}"))
            .aria_expanded(open)
            .min_h(px(35.))
            .px(px(BUBBLE_INSET))
            .py(px(7.))
            .flex()
            .items_center()
            .gap(px(5.25))
            .text_size(px(14.))
            .line_height(px(19.))
            .children(icon.map(|icon| {
                div()
                    .flex_none()
                    .opacity(MUTED)
                    .child(icons::feed(icon, 14., p.bubble_text))
            }))
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.5))
                    .truncate()
                    .font_weight(crate::MEDIUM)
                    .text_color(tint(p.bubble_text, MUTED))
                    .child(label),
            )
            .child(div().min_w_0().truncate().child(summary))
            .child(div().flex_none().child(icons::feed(
                if open { "chevron.up" } else { "chevron.down" },
                11.,
                p.tertiary,
            )))
            .on_click(cx.listener(move |app, _, _, cx| app.toggle(&key, &row, cx)))
    }

    fn sender_link(&self, sender: &Sender, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        let link = |label| {
            div()
                .id("open-sender")
                .debug_selector(|| "open-sender".into())
                .role(gpui::Role::Link)
                .h_full()
                .flex()
                .items_center()
                .child(self.local(label))
        };
        match sender {
            Sender::Automation(_) => Some(link("Open automation").mr(px(3.5)).on_click(
                cx.listener(|app, _, window, cx| {
                    app.finish_back(window, cx);
                    app.settings_page(settings::Page::Scheduled, cx);
                }),
            )),
            Sender::Agent { .. } => {
                let (owner, id, _) = self.sender_thread(sender)?;
                let title = self.sender_label(sender).1;
                Some(link("Open thread").on_click(
                    cx.listener(move |app, _, _, cx| {
                        app.open(owner, id.clone(), title.clone(), cx)
                    }),
                ))
            }
            _ => None,
        }
    }
}
