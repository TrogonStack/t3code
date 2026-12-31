use super::draft::attachments::Source;
use super::*;
use crate::icons;
use crate::net::queue::Action;
use gpui::{Bounds, Div, Pixels, Stateful};
use std::cell::Cell;
use std::rc::Rc;

/// A short menu that opens from a button, native where iOS can present one.
pub(super) struct Popup {
    kind: Kind,
    anchor: Bounds<Pixels>,
    native: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Attach,
    Answer(String),
    Send,
    Queued(String),
    ModelFilters,
    ModelProviders,
    Git,
    SideChat(String),
    Link(super::link_menu::Target),
    /// A linked pull request, by its key.
    PullRequest(String),
    Review,
    ReviewTurns,
    ReviewRepositories,
    FileActions,
    FileMedia,
    /// A thread in the list.
    Row(Owner, String),
    /// How fast a reply is read aloud.
    Speed,
    Terminal,
    TerminalOptions,
}

#[derive(Default)]
pub(super) struct Item {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) detail: Option<String>,
    pub(super) icon: Option<&'static str>,
    pub(super) danger: bool,
    pub(super) selected: bool,
    pub(super) disabled: bool,
    /// Opens as a menu of its own.
    pub(super) children: Vec<Item>,
    /// Shows its children among the other rows, set apart from them.
    pub(super) inline: bool,
}

impl Item {
    pub(super) fn choice(id: impl Into<String>, label: String, selected: bool) -> Self {
        Self {
            id: id.into(),
            label,
            selected,
            ..Default::default()
        }
    }

    pub(super) fn menu(id: &str, label: String, children: Vec<Self>) -> Self {
        Self {
            children,
            ..Self::choice(id, label, false)
        }
    }

    pub(super) fn group(children: Vec<Self>) -> Self {
        Self {
            children,
            inline: true,
            ..Default::default()
        }
    }

    fn offers(&self, id: &str) -> bool {
        self.id == id && !self.disabled || self.children.iter().any(|item| item.offers(id))
    }

    #[cfg(all(target_os = "ios", not(test)))]
    fn native(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "label": self.label,
            "subtitle": self.detail,
            "icon": self.icon,
            "danger": self.danger,
            "selected": self.selected,
            "disabled": self.disabled,
            "inline": self.inline,
            "children": self.children.iter().map(Self::native).collect::<Vec<_>>(),
        })
    }
}

const WIDTH: f32 = 250.;
const GAP: f32 = 6.;

impl App {
    pub(super) fn covers_thread(&self) -> bool {
        self.queue.sheet.is_some()
            || self.has_panel_sheet()
            || self.media.context.is_some()
            || self.thread_settings.sheet.is_some()
            || self.open_thread.sheet.is_some()
            || self.shows_full_app()
            || self.popup.as_ref().is_some_and(|popup| !popup.native)
    }

    fn popup_items(&self, kind: &Kind, cx: &Context<Self>) -> Vec<Item> {
        match kind {
            Kind::ModelFilters => return self.filter_items(),
            Kind::ModelProviders => return self.provider_items(),
            Kind::FileActions => return self.file_items(),
            Kind::FileMedia => return self.media_items(),
            Kind::Row(owner, id) => return self.row_items(*owner, id),
            Kind::Speed => return self.speed_items(),
            Kind::Terminal => return self.terminal_menu(),
            Kind::TerminalOptions => return self.terminal_options(),
            _ => {}
        }
        if !matches!(self.screen, Screen::Thread { .. }) || self.pending.is_some() {
            return vec![];
        }
        match kind {
            Kind::Attach | Kind::Answer(_) => {
                let Some((env, _)) = self.composer_env() else {
                    return vec![];
                };
                let documents = env.info.as_ref().is_some_and(|info| info.file_limit > 0);
                [
                    ("draft-attach-camera", "Take Photo", "camera"),
                    ("draft-attach-library", "Photo Library", "photo"),
                    ("draft-attach-files", "Choose Files", "folder"),
                ]
                .into_iter()
                .filter(|(id, ..)| documents || *id != "draft-attach-files")
                .map(|(id, label, icon)| Item {
                    id: id.into(),
                    label: self.local(label),
                    icon: Some(icon),
                    ..Default::default()
                })
                .collect()
            }
            Kind::Send => {
                if !self.running_turn() || self.must_queue() || !self.composer_ready(cx) {
                    return vec![];
                }
                let queue = self.settings.prefs.queue;
                [queue, !queue]
                    .map(|queued| {
                        let (id, label, detail) = if queued {
                            ("send-queue", "Queue", "Run after the current turn")
                        } else {
                            (
                                "send-steer",
                                "Steer now",
                                "Interrupt what the agent is doing",
                            )
                        };
                        Item {
                            id: id.into(),
                            label: self.local(label),
                            detail: Some(self.local(detail)),
                            selected: queued == queue,
                            ..Default::default()
                        }
                    })
                    .into()
            }
            Kind::Queued(run) => {
                let Some(state) = &self.queue.state else {
                    return vec![];
                };
                let Some(row) = state.rows.iter().find(|row| row.id == *run) else {
                    return vec![];
                };
                let allowed = self.queue_allowed(row);
                let mut items = vec![];
                if self.can_send_queued(row) {
                    items.push(Item {
                        id: "queued-send".into(),
                        label: self.local("Send now"),
                        icon: Some("arrow.up"),
                        disabled: !allowed.send,
                        ..Default::default()
                    });
                }
                items.push(Item {
                    id: "queued-edit".into(),
                    label: self.local("Edit"),
                    icon: Some("pencil"),
                    disabled: !allowed.edit,
                    ..Default::default()
                });
                items.push(Item {
                    id: "queued-remove".into(),
                    label: self.local("Remove"),
                    danger: true,
                    disabled: !allowed.remove,
                    ..Default::default()
                });
                items
            }
            Kind::ModelFilters
            | Kind::ModelProviders
            | Kind::FileActions
            | Kind::FileMedia
            | Kind::Row(..)
            | Kind::Speed
            | Kind::Terminal
            | Kind::TerminalOptions => {
                vec![]
            }
            Kind::Link(target) => self.link_items(target),
            Kind::Git => self.git_items(),
            Kind::SideChat(_) => vec![Item {
                id: "delete-side-chat".into(),
                label: self.local("Delete side chat"),
                icon: Some("trash"),
                danger: true,
                ..Default::default()
            }],
            Kind::PullRequest(link) => self.request_items(link),
            Kind::Review | Kind::ReviewTurns | Kind::ReviewRepositories => self.review_items(kind),
        }
    }

    fn popup_title(&self, kind: &Kind) -> Option<String> {
        match kind {
            Kind::Git => Some(self.local("Git controls")),
            Kind::PullRequest(link) => self.request_title(link),
            Kind::FileActions => Some(self.local("File actions")),
            Kind::Speed => Some(self.local("Playback speed")),
            Kind::Terminal => Some(self.local("Terminal")),
            Kind::TerminalOptions => Some(self.local("Terminal options")),
            Kind::ModelFilters => Some(self.local("Model filters")),
            Kind::Link(target) => Some(self.link_title(target)).filter(|title| !title.is_empty()),
            Kind::Review => Some(self.local("Select diff")),
            Kind::ReviewTurns => Some(self.local("Turn")),
            Kind::ReviewRepositories => Some(self.local("Repository")),
            _ => None,
        }
    }

    pub(super) fn open_popup(
        &mut self,
        kind: Kind,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.popup_items(&kind, cx);
        if items.is_empty() {
            return;
        }
        let title = self.popup_title(&kind).unwrap_or_default();
        let native = self.present_native(&title, &items, anchor, window);
        if !native {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        }
        self.popup = Some(Popup {
            kind,
            anchor,
            native,
        });
        cx.notify();
    }

    #[cfg(all(target_os = "ios", not(test)))]
    fn present_native(
        &self,
        title: &str,
        items: &[Item],
        anchor: Bounds<Pixels>,
        window: &Window,
    ) -> bool {
        let rows: Vec<_> = items.iter().map(Item::native).collect();
        native_controls::present_menu(
            window,
            anchor,
            self.settings.prefs.appearance.is_light(),
            serde_json::json!({ "title": title, "rows": rows }).to_string(),
        )
    }

    #[cfg(any(not(target_os = "ios"), test))]
    fn present_native(&self, _: &str, _: &[Item], _: Bounds<Pixels>, _: &Window) -> bool {
        false
    }

    /// An empty id dismisses the menu. "!" reports that iOS never showed it.
    pub(super) fn choose_popup(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if id == "!" {
            if let Some(popup) = &mut self.popup {
                popup.native = false;
            }
            return;
        }
        let Some(popup) = self.popup.take() else {
            return;
        };
        if !self
            .popup_items(&popup.kind, cx)
            .iter()
            .any(|item| item.offers(id))
        {
            return;
        }
        match popup.kind {
            kind @ (Kind::Attach | Kind::Answer(_)) => {
                let source = match id {
                    "draft-attach-camera" => Source::Camera,
                    "draft-attach-library" => Source::Library,
                    _ => Source::Documents,
                };
                if let Kind::Answer(question) = kind {
                    self.pick_answer_files(&question, source, window, cx);
                } else if self.queue.edit.is_some() {
                    self.pick_queue_files(source, window, cx);
                } else {
                    self.pick_attachment(source, window, cx);
                }
            }
            Kind::Send => self.send(id == "send-queue", window, cx),
            Kind::Link(target) => self.choose_link(target, id, window, cx),
            Kind::Queued(run) => match id {
                "queued-send" => self.send_queued(&run, window, cx),
                "queued-edit" => self.edit_queued(&run, window, cx),
                _ => {
                    crate::phone::selection_tick();
                    self.control_queue(Action::Remove(run), window, cx);
                }
            },
            Kind::Git => self.choose_git(id, window, cx),
            Kind::PullRequest(link) => self.choose_request(&link, id, cx),
            Kind::Review | Kind::ReviewTurns | Kind::ReviewRepositories => {
                if let Some(kind) = self.choose_review(id, cx) {
                    self.open_popup(kind, popup.anchor, window, cx);
                }
            }
            Kind::Speed => self.choose_speed(id, cx),
            Kind::FileActions | Kind::FileMedia => self.choose_file(id, window, cx),
            Kind::Row(owner, thread) => self.choose_row(owner, thread, id, window, cx),
            Kind::Terminal | Kind::TerminalOptions => self.choose_terminal(id, window, cx),
            Kind::ModelFilters if id == "provider" => {
                self.open_popup(Kind::ModelProviders, popup.anchor, window, cx)
            }
            Kind::ModelFilters | Kind::ModelProviders => self.choose_filter(id, cx),
            Kind::SideChat(chat) => self.delete_side_chat(&chat, window, cx),
        }
    }

    pub(super) fn opens_popup(
        &self,
        button: Stateful<Div>,
        kind: Kind,
        hold: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let place = Rc::new(Cell::new(Bounds::default()));
        let shown = place.clone();
        let tapped = kind.clone();
        let from = place.clone();
        let held = cx.listener(move |app, _: &(), window, cx| {
            app.open_popup(kind.clone(), from.get(), window, cx);
        });
        button
            .relative()
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        shown.set(bounds);
                        window.insert_hitbox(bounds, Default::default())
                    },
                    move |_, hit, window, _| {
                        if !hold {
                            return;
                        }
                        window.on_mouse_event(
                            move |event: &gpui::LongPressEvent, phase, window, cx| {
                                if phase == gpui::DispatchPhase::Bubble
                                    && event.phase == gpui::TouchPhase::Started
                                    && hit.is_hovered_at(event.start_position, window)
                                {
                                    window.prevent_default();
                                    held(&(), window, cx);
                                }
                            },
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .when(!hold, |d| {
                d.on_click(cx.listener(move |app, _, window, cx| {
                    app.open_popup(tapped.clone(), place.get(), window, cx)
                }))
            })
    }

    /// Fills the window, so the anchor's window position is also its place in here.
    pub(super) fn popup_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let kind = self.popup.as_ref()?.kind.clone();
        let items = self.popup_items(&kind, cx);
        if items.is_empty() {
            self.popup = None;
            return None;
        }
        let popup = self.popup.as_ref().filter(|popup| !popup.native)?;
        let p = self.settings.prefs.appearance.palette();
        let view = window.viewport_size();
        let safe = motion::safe_area(window, cx);
        let anchor = popup.anchor;
        let up = anchor.center().y > view.height / 2.;
        let room = if up {
            anchor.top() - safe.top
        } else {
            view.height - anchor.bottom() - safe.bottom
        } - px(GAP + 8.);
        let left = anchor.left().min(view.width - px(WIDTH + 8.)).max(px(8.));
        let row = |item: Item| {
            let ink = if item.danger { p.danger } else { p.text };
            let id = item.id.clone();
            controls::row_button(item.id, item.label.clone().into())
                .min_h(px(44.))
                .aria_selected(item.selected)
                .children(item.icon.map(|icon| icons::feed(icon, 18., ink)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(ink))
                        .child(div().truncate().child(item.label))
                        .children(item.detail.map(|detail| {
                            div()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(p.muted))
                                .child(detail)
                        })),
                )
                .when(item.selected, |d| d.child(icons::checkmark(p.accent)))
                .when(item.disabled, |d| d.opacity(0.4))
                .when(!item.disabled, |d| {
                    d.on_click(
                        cx.listener(move |app, _, window, cx| app.choose_popup(&id, window, cx)),
                    )
                })
        };
        let title = self.popup_title(&kind).map(|title| {
            div()
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(p.muted))
                .child(title)
        });
        let flat = |item: Item| {
            if item.inline {
                item.children
            } else {
                vec![item]
            }
        };
        let mut rows: Vec<_> = items.into_iter().flat_map(flat).map(row).collect();
        if up {
            rows.reverse();
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(
                    div()
                        .id("popup-dismiss")
                        .debug_selector(|| "popup-dismiss".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Close"))
                        .absolute()
                        .inset_0()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.popup = None;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("popup")
                        .absolute()
                        .left(left)
                        .map(|d| {
                            if up {
                                d.bottom(view.height - anchor.top() + px(GAP))
                            } else {
                                d.top(anchor.bottom() + px(GAP))
                            }
                        })
                        .w(px(WIDTH))
                        .max_h(room.max(px(88.)))
                        .overflow_y_scroll()
                        .occlude()
                        .rounded(px(24.))
                        .py(px(6.))
                        .bg(rgb(if p.light { 0xffffff } else { 0x292929 }))
                        .border_1()
                        .border_color(rgb(if p.light { 0xe4e4e7 } else { 0x3c3c3d }))
                        .shadow(vec![gpui::BoxShadow {
                            color: appearance::tint(0, if p.light { 0.15 } else { 0.35 }).into(),
                            offset: gpui::point(px(0.), px(6.)),
                            blur_radius: px(28.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .text_size(px(16.))
                        .line_height(px(21.))
                        .children(title)
                        .children(rows),
                ),
        )
    }
}
