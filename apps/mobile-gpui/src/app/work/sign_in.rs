use super::*;
use crate::input::{Edited, Submit, TextInput};
use crate::net::{
    activity::SignIn,
    feed::{Answer, Ask},
};
use gpui::{Entity, Focusable};
use serde_json::Value;

/// Which server of which conversation, as the notices about it name it.
type Key = (Owner, String, String);

#[derive(Default)]
pub(in crate::app) struct State {
    /// When each server was last signed in, by the clock of its environment.
    signed: HashMap<Key, i64>,
    sheet: Option<Sheet>,
}

struct Sheet {
    target: SignIn,
    page: Option<String>,
    address: Entity<TextInput>,
    busy: bool,
    error: Option<String>,
    /// Gone once the sheet closes, after which no answer may do anything.
    shown: Rc<()>,
}

#[derive(Clone, Copy)]
enum Step {
    Start,
    Finish,
    TurnOff,
    Dismiss,
}

impl State {
    pub(in crate::app) fn close(&mut self) {
        if let Some(sheet) = &mut self.sheet {
            sheet.shown = Rc::default();
        }
    }
}

impl App {
    /// Whether the server of this notice was signed in since, or None when the notice offers no
    /// sign-in here.
    pub(super) fn signed_in(&self, activity: &Activity) -> Option<bool> {
        let target = activity.sign_in.as_ref()?;
        let (env, thread) = self.media_scope()?;
        env.access.providers_manage.then(|| {
            let key = (env.id, thread.to_owned(), target.server.clone());
            let signed = self.sign_ins.signed.get(&key);
            signed.is_some_and(|at| target.noticed_ms <= *at)
        })
    }

    pub(super) fn server_off(&self, activity: &Activity) -> bool {
        let info = self.media_scope().and_then(|(env, _)| env.info.as_ref());
        let target = activity.sign_in.as_ref();
        info.zip(target)
            .is_some_and(|(info, target)| info.agent_servers.is_off(&target.server))
    }

    pub(super) fn open_sign_in(
        &mut self,
        target: SignIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .local("Sign in to {server}")
            .replace("{server}", &target.server);
        let address =
            cx.new(|cx| TextInput::new("http://127.0.0.1:…/callback?code=…", "", cx).inline());
        cx.subscribe(&address, |_, _, _: &Edited, cx| cx.notify())
            .detach();
        cx.subscribe_in(&address, window, |app, _, _: &Submit, window, cx| {
            app.take_sign_in(Step::Finish, window, cx)
        })
        .detach();
        self.sign_ins.sheet = Some(Sheet {
            target,
            page: None,
            address,
            busy: false,
            error: None,
            shown: Rc::default(),
        });
        self.show_sign_in(title, window, cx);
    }

    fn servers_off(&self, server: &str) -> Option<Vec<String>> {
        let (env, _) = self.media_scope()?;
        let info = env.info.as_ref().filter(|_| env.access.settings_write)?;
        info.agent_servers.with_off(server)
    }

    /// The settings with this server added to those that never ask again.
    fn dismissed(&self, server: &str) -> Option<Vec<String>> {
        let (env, _) = self.media_scope()?;
        let known = env.info.as_ref()?.dismissed_sign_ins.as_ref()?;
        (env.access.settings_write && !known.iter().any(|name| name == server))
            .then(|| known.iter().cloned().chain([server.to_owned()]).collect())
    }

    fn take_sign_in(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.sign_ins.sheet else {
            return;
        };
        if sheet.busy {
            return;
        }
        if let (Step::Start, Some(page)) = (step, &sheet.page) {
            let page = page.clone();
            self.open_sign_in_page(&page, window, cx);
            return;
        }
        let Some((env, thread)) = self.media_scope() else {
            return;
        };
        let key = (env.id, thread.to_owned(), sheet.target.server.clone());
        let callback = sheet.address.read(cx).text().trim().to_owned();
        let ask = match step {
            Step::Start => Ask::SignIn {
                thread: thread.to_owned(),
                target: sheet.target.clone(),
                callback: None,
            },
            Step::Finish if callback.is_empty() => return,
            Step::Finish => Ask::SignIn {
                thread: thread.to_owned(),
                target: sheet.target.clone(),
                callback: Some(callback),
            },
            Step::TurnOff => match self.servers_off(&sheet.target.server) {
                Some(servers) => Ask::TurnOffServers { servers },
                None => return,
            },
            Step::Dismiss => match self.dismissed(&sheet.target.server) {
                Some(servers) => Ask::DismissSignIns { servers },
                None => return,
            },
        };
        let shown = Rc::downgrade(&sheet.shown);
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.ask_feed(ask, reply);
        if let Some(sheet) = &mut self.sign_ins.sheet {
            sheet.busy = sent;
            sheet.error = None;
        }
        cx.notify();
        if !sent {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.recv().await;
            let _ = this.update_in(cx, |app, window, cx| {
                let done = match answer {
                    Ok(Answer::Done(value) | Answer::Item(value)) => Ok(value),
                    Ok(Answer::Failed(error)) => Err(error),
                    Err(_) => Err(String::new()),
                };
                let at = done
                    .as_ref()
                    .ok()
                    .and_then(|value| value["signedInAt"].as_str())
                    .and_then(crate::shell_model::timestamp_ms);
                if let Some(at) = at {
                    let known = app.sign_ins.signed.entry(key).or_insert(at);
                    *known = (*known).max(at);
                }
                cx.notify();
                if shown.upgrade().is_none() {
                    return;
                }
                app.settle_sign_in(step, done, window, cx);
            });
        })
        .detach();
    }

    fn open_sign_in_page(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.sign_ins.sheet else {
            return;
        };
        sheet.error = None;
        let shown = Rc::downgrade(&sheet.shown);
        let opened = crate::phone::open_link(page);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if opened.recv().await != Ok(false) {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                let error = app.local("Could not open the sign-in page.");
                if let Some(sheet) = &mut app.sign_ins.sheet
                    && shown.upgrade().is_some()
                {
                    sheet.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn settle_sign_in(
        &mut self,
        step: Step,
        done: Result<Value, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fallback = self.local("The sign-in couldn't continue. Try again.");
        let Some(sheet) = &mut self.sign_ins.sheet else {
            return;
        };
        sheet.busy = false;
        let page = match done {
            Err(error) => {
                sheet.error = Some(if error.is_empty() { fallback } else { error });
                return;
            }
            Ok(value) => value["authorizationUrl"].as_str().map(str::to_owned),
        };
        match (step, page) {
            (Step::Start, Some(page)) => {
                sheet.page = Some(page.clone());
                self.open_sign_in_page(&page, window, cx);
                self.raise_context(window, cx);
            }
            (Step::Dismiss | Step::TurnOff, _) => {
                self.close_context(window, cx);
            }
            _ => {
                crate::phone::notify();
                self.close_context(window, cx);
            }
        }
    }

    pub(in crate::app) fn sign_in_form(&self, s: f32, window: &Window, cx: &Context<Self>) -> Div {
        let Some(sheet) = &self.sign_ins.sheet else {
            return div();
        };
        let p = self.settings.prefs.appearance.palette();
        let (busy, waits) = (sheet.busy, sheet.page.is_some());
        let step = |step| {
            cx.listener(move |app: &mut Self, _: &gpui::ClickEvent, window, cx| {
                app.take_sign_in(step, window, cx)
            })
        };
        let empty = sheet.address.read(cx).text().trim().is_empty();
        let small = || div().text_size(px(14. * s)).line_height(px(19. * s));
        let focused = sheet.address.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .flex_col()
            .gap(px(17.5 * s))
            .child(small().text_color(rgb(p.muted)).child(self.local(
                "Approve access in your browser. It then opens a page that may not load: copy that page's address and paste it here.",
            )))
            .child(
                self.text_button("open-sign-in-page", Some("globe"), "Open sign-in page", busy)
                    .on_click(step(Step::Start)),
            )
            .when(waits, |d| {
                let field = sheet.address.focus_handle(cx);
                d.child(
                    div()
                        .id("sign-in-address")
                        .debug_selector(|| "sign-in-address".into())
                        .role(gpui::Role::TextInput)
                        .aria_label(self.local("Address of the page your browser opened"))
                        .min_h(px(47.25 * s))
                        .px(px(12.25 * s))
                        .py(px(10.5 * s))
                        .flex()
                        .items_center()
                        .rounded(px(14. * s))
                        .border_1()
                        .border_color(rgb(if focused { p.accent } else { p.input_border }))
                        .bg(rgb(p.card))
                        .text_size(px(16. * s))
                        .line_height(px(23. * s))
                        .when(busy, |d| d.opacity(0.5))
                        .child(div().flex_1().min_w_0().child(sheet.address.clone()))
                        .on_click(move |_, window, cx| {
                            window.focus(&field, cx);
                            window.request_virtual_keyboard();
                        }),
                )
            })
            .when_some(sheet.error.clone(), |d, error| {
                d.child(
                    small()
                        .id("sign-in-error")
                        .role(gpui::Role::Alert)
                        .text_color(rgb(p.danger))
                        .child(error),
                )
            })
            .when(waits, |d| {
                let off = busy || empty;
                d.child(
                    self.text_button("finish-sign-in", None, "Finish sign-in", off)
                        .when(!off, |d| {
                            d.bg(rgb(p.accent)).text_color(rgb(p.on_primary))
                        })
                        .when(busy, |d| d.child(self.spinner(16., p.muted, cx)))
                        .on_click(step(Step::Finish)),
                )
            })
            .map(|d| {
                let server = &sheet.target.server;
                if self.servers_off(server).is_some() {
                    let spoken = self.local("Turn off {server} for agents in T3 Code");
                    d.child(
                        self.text_button("turn-off-server", None, "Turn off", busy)
                            .aria_label(spoken.replace("{server}", server))
                            .on_click(step(Step::TurnOff)),
                    )
                } else if self.dismissed(server).is_some() {
                    d.child(
                        self.text_button("dismiss-sign-in", None, "Don't ask again", busy)
                            .on_click(step(Step::Dismiss)),
                    )
                } else {
                    d
                }
            })
            .child(
                self.text_button("cancel-sign-in", None, "Cancel", false)
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.close_context(window, cx);
                    })),
            )
            .pb(window.insets().ime.bottom)
    }
}
