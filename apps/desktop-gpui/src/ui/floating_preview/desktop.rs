use super::*;

// Between the dictation and issue call ranges.
const TOKEN_BASE: u64 = 3 << 27;
static NEXT: AtomicU64 = AtomicU64::new(TOKEN_BASE);

pub(in crate::ui) fn owns(token: u64) -> bool {
    (TOKEN_BASE..crate::ui::issues_page::TOKEN_BASE).contains(&token)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Route {
    #[cfg(target_os = "macos")]
    Local,
    Remote {
        server: bool,
        tunnel: bool,
    },
}

#[derive(Clone, Eq, PartialEq)]
struct Page {
    url: url::Url,
    route: Route,
}

pub(super) struct DesktopView {
    page: Page,
    state: State,
}

enum State {
    Pending(u64),
    Failed,
    Tunneled,
    #[cfg(target_os = "macos")]
    Local(LocalPage),
}

#[cfg(all(target_os = "macos", not(test)))]
use super::webkit::LocalPage;
#[cfg(all(target_os = "macos", test))]
struct LocalPage;

impl DesktopView {
    pub(super) fn tunneled(&self) -> bool {
        matches!(self.state, State::Tunneled)
    }

    #[cfg(unix)]
    pub(super) fn tunnel_action(&self, target: &BrowserTarget, feed: Feed) -> Action {
        Action::ViewTunneledPreview {
            environment_id: target.thread.environment.clone(),
            thread_id: target.thread.id.clone(),
            tab_id: target.tab.clone(),
            page: crate::preview::PageUrl::from_url(&self.page.url),
            feed,
        }
    }
}

impl MainView {
    fn desktop_page(&self, target: &BrowserTarget) -> Result<Page, &'static str> {
        let owner = &target.thread.environment;
        if self.preview_thread().as_ref() != Some(&target.thread)
            || !self.browser_can_operate(owner)
        {
            return Err("Preview access is required to open this page.");
        }
        let url = self
            .previews
            .thread(&target.thread)
            .and_then(|tabs| tabs.desktop_page(&Source::Browser(target.tab.clone())))
            .ok_or("Waiting for an HTTP or HTTPS page.")?;
        // The primary could be a forwarded remote endpoint. Only a server spawned by
        // this app is guaranteed to share the machine's loopback and network routes.
        #[cfg(target_os = "macos")]
        if self.linked_thread.is_none() {
            #[cfg(not(test))]
            let managed = crate::server::manages_primary();
            #[cfg(test)]
            let managed = self.browser_views.managed_primary;
            if managed {
                return Ok(Page {
                    url,
                    route: Route::Local,
                });
            }
        }
        let catalog = if self.linked_thread.is_some() {
            self.linked_providers.get(owner)
        } else {
            self.providers.as_ref()
        };
        let server = catalog.is_some_and(Catalog::server_browser);
        #[cfg(unix)]
        let tunnel = crate::preview_chrome::supported()
            && catalog.is_some_and(Catalog::preview_tunnel)
            && self
                .session_permissions
                .get(owner)
                .is_some_and(|state| state.grants_named("terminal:operate"));
        #[cfg(not(unix))]
        let tunnel = false;
        if server || tunnel {
            Ok(Page {
                url,
                route: Route::Remote { server, tunnel },
            })
        } else {
            Err("No server browser or permitted preview tunnel is available.")
        }
    }

    pub(super) fn sync_desktop_pages(&mut self, wanted: Option<&HashSet<BrowserTarget>>) {
        let mut views = std::mem::take(&mut self.browser_views.desktop);
        views.retain(|target, view| {
            let valid = wanted.is_none_or(|set| set.contains(target))
                && self.desktop_page(target).as_ref() == Ok(&view.page);
            if !valid && view.tunneled() {
                self.browser_views.visible.remove(target);
            }
            valid
        });
        self.browser_views.desktop = views;
    }

    fn open_desktop_page(
        &mut self,
        target: &BrowserTarget,
        page: &Page,
        use_tunnel: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.desktop_page(target).as_ref() != Ok(page)
            || self.browser_views.desktop.get(target).is_some_and(|view| {
                !matches!(view.state, State::Failed)
                    && !(view.tunneled()
                        && self
                            .browser_views
                            .visible
                            .get(target)
                            .is_some_and(|v| matches!(v.sampled, View::Ended(_))))
            })
        {
            return;
        }
        self.browser_views.visible.remove(target);
        let state = match page.route {
            #[cfg(all(target_os = "macos", not(test)))]
            Route::Local => LocalPage::open(&page.url, _window, cx)
                .map(State::Local)
                .unwrap_or(State::Failed),
            #[cfg(all(target_os = "macos", test))]
            Route::Local => State::Local(LocalPage),
            Route::Remote { tunnel: true, .. } if use_tunnel => State::Tunneled,
            Route::Remote { server: true, .. } if !use_tunnel => {
                let sender = if self.linked_thread.is_some() {
                    crate::environments::sender(&target.thread.environment)
                } else {
                    Some(self.actions.clone())
                };
                let token = NEXT.fetch_add(1, Ordering::Relaxed);
                // Only the scoped reply reveals this tab. A separate reveal event
                // could reopen the preview after the user dismissed the request.
                let action = Action::Call {
                    token,
                    call: Call::OpenPreview,
                    payload: serde_json::json!({
                        "threadId": target.thread.id,
                        "url": page.url.as_str(),
                        "runtime": "server",
                    }),
                };
                if sender.is_some_and(|sender| sender.try_send(action).is_ok()) {
                    State::Pending(token)
                } else {
                    State::Failed
                }
            }
            Route::Remote { .. } => return,
        };
        self.browser_views.desktop.insert(
            target.clone(),
            DesktopView {
                page: page.clone(),
                state,
            },
        );
        cx.notify();
    }

    pub(in crate::ui) fn desktop_preview_reply(
        &mut self,
        token: u64,
        event: CallEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, CallEvent::Progress(_)) {
            return;
        }
        let Some(target) = self
            .browser_views
            .desktop
            .iter()
            .find_map(|(target, view)| {
                matches!(view.state, State::Pending(id) if id == token).then(|| target.clone())
            })
        else {
            return;
        };
        let Some(mut view) = self.browser_views.desktop.remove(&target) else {
            return;
        };
        if self.desktop_page(&target).as_ref() != Ok(&view.page) {
            return;
        }
        if let CallEvent::Done(value) = event
            && let Ok(snapshot) = serde_json::from_value(value)
            && let Some(source) = self.previews.open_server_reply(&target.thread, snapshot)
        {
            if let Some(tabs) = self.previews.thread_mut(&target.thread) {
                tabs.dock(&Source::Browser(target.tab));
            }
            self.open_preview_surface(source, cx);
        } else {
            view.state = State::Failed;
            self.browser_views.desktop.insert(target, view);
            cx.notify();
        }
    }

    pub(super) fn desktop_info(
        &self,
        target: BrowserTarget,
        floating: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let container = v_flex()
            .gap_1()
            .when(!floating, |row| row.flex_1())
            .min_h_0()
            .text_xs();
        let page = match self.desktop_page(&target) {
            Ok(page) => page,
            Err(message) => return container.child(message),
        };
        let state = self
            .browser_views
            .desktop
            .get(&target)
            .map(|view| &view.state);
        match state {
            #[cfg(target_os = "macos")]
            Some(State::Local(_view)) => {
                let selector = if floating {
                    "floating-desktop-webview"
                } else {
                    "docked-desktop-webview"
                };
                let surface = div()
                    .debug_selector(move || selector.to_owned())
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .when(floating, |view| view.h(px(160.)))
                    .when(!floating, |view| view.flex_1());
                #[cfg(not(test))]
                let surface = surface.child(_view.native.clone());
                return container.child(surface);
            }
            Some(State::Pending(_)) => return container.child("Opening on this environment…"),
            _ => {}
        }
        let (label, tunnel) = match page.route {
            #[cfg(target_os = "macos")]
            Route::Local => (Some("Open private preview"), false),
            Route::Remote { server, tunnel } => (server.then_some("Open on environment"), tunnel),
        };
        let selector = if floating {
            "floating-desktop-open"
        } else {
            "docked-desktop-open"
        };
        container
            .child(
                div()
                    .truncate()
                    .child(page.url.origin().ascii_serialization()),
            )
            .when(matches!(state, Some(State::Failed)), |row| {
                row.child("Could not open the page. Try again.")
            })
            .when(tunnel, |row| {
                let selector = if floating {
                    "floating-desktop-tunnel"
                } else {
                    "docked-desktop-tunnel"
                };
                let page = page.clone();
                let target = target.clone();
                row.child("First use downloads Chromium. This private session ends when closed.")
                    .child(
                        div().debug_selector(move || selector.to_owned()).child(
                            Button::new(selector)
                                .small()
                                .outline()
                                .label("Open locally via tunnel")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_desktop_page(&target, &page, true, window, cx)
                                })),
                        ),
                    )
            })
            .when_some(label, |row, label| {
                row.child(
                    div().debug_selector(move || selector.to_owned()).child(
                        Button::new(selector)
                            .small()
                            .outline()
                            .label(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_desktop_page(&target, &page, false, window, cx);
                            })),
                    ),
                )
            })
    }
}
