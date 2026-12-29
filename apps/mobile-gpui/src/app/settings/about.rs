use super::*;

#[cfg(all(target_os = "ios", not(test)))]
#[link(name = "SafariServices", kind = "framework")]
unsafe extern "C" {
    fn t3_app_version() -> *const std::ffi::c_char;
    fn t3_present_legal(host: *mut std::ffi::c_void);
}

fn app_version() -> &'static str {
    #[cfg(all(target_os = "ios", not(test)))]
    unsafe {
        let label = t3_app_version();
        if !label.is_null() {
            // The native bridge retains this immutable bundle label for the process lifetime.
            return std::ffi::CStr::from_ptr(label).to_str().unwrap_or("?");
        }
    }
    env!("CARGO_PKG_VERSION")
}

fn connection_state(env: &Environment) -> &'static str {
    match env.status {
        Status::Idle => "Disconnected",
        Status::Connecting => "Connecting…",
        Status::Connected => "Connected",
        Status::Failed(_) => "Connection failed",
    }
}

fn report(environments: &[Environment]) -> String {
    use std::fmt::Write;
    let mut text = format!("T3 Code GPUI {}", app_version());
    for (index, env) in environments.iter().enumerate() {
        // Never copy server addresses, session data or raw errors to the clipboard.
        let _ = write!(
            text,
            "\nEnvironment {} · {}",
            index + 1,
            connection_state(env)
        );
    }
    text
}

impl App {
    pub(super) fn about_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let link = |id: &'static str, title: &'static str, icon: Icon, symbol| {
            disclosure_row(
                id,
                self.local(title),
                Some(icon.settings(symbol, p.text)),
                None,
                p.muted,
            )
        };
        let storage = link(
            "about-storage",
            "Client Storage",
            Icon::Monitor,
            "internaldrive",
        )
        .on_click(cx.listener(|app, _, _, cx| app.settings_page(Page::ClientStorage, cx)));
        let diagnostics = link(
            "about-diagnostics",
            "Diagnostics",
            Icon::Usage,
            "stethoscope",
        )
        .on_click(cx.listener(|app, _, _, cx| app.settings_page(Page::Diagnostics, cx)));
        let legal =
            link("about-legal", "Legal", Icon::Rows, "doc.text").on_click(|_, _window, _cx| {
                #[cfg(all(target_os = "ios", not(test)))]
                if let Some(host) = glass::native::host(_window) {
                    unsafe { t3_present_legal(host) };
                }
                #[cfg(any(not(target_os = "ios"), test))]
                _cx.open_url("https://t3.codes/legal");
            });
        let version = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .p(px(14.))
            .child(Icon::Account.settings("info.circle", p.text))
            .child(div().flex_1().child(self.local("Version")))
            .child(div().text_color(rgb(p.muted)).child(app_version()));
        p.section(
            self.local("App"),
            p.group()
                .child(storage)
                .child(diagnostics)
                .child(legal)
                .child(version),
        )
    }

    pub(super) fn diagnostics_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut connections = p.group();
        for env in &self.environments {
            connections = connections.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.5))
                    .p(px(14.))
                    .child(crate::icons::machine(env.info.as_deref(), 22., p.text))
                    .child(div().min_w_0().flex_1().truncate().child(name(env)))
                    .child(p.muted(self.local(connection_state(env)))),
            );
        }
        if self.environments.is_empty() {
            connections = connections.child(p.muted(self.local("No environments")).p(px(14.)));
        }
        let copy = p
            .row(
                "copy-diagnostics",
                self.local("Copy report"),
                "Includes the app version and connection states only.",
                Some(Icon::Rows.settings("doc.on.doc", p.text)),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    gpui::ClipboardItem::new_string(report(&app.environments)),
                );
            }));
        panel()
            .child(
                p.section(
                    self.local("Startup crashes"),
                    p.group()
                        .child(p.muted(self.local("Crash log unavailable")).p(px(14.))),
                ),
            )
            .child(p.section(self.local("Connection diagnostics"), connections))
            .child(p.section(self.local("Actions"), p.group().child(copy)))
    }

    pub(super) fn client_storage_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut rows = p.group();
        for env in &self.environments {
            let owner = env.id;
            let detail = format!("Project icon cache entries · {}", env.icons.entry_count());
            rows = rows.child(
                p.row(
                    format!("clear-cache-{owner}"),
                    name(env),
                    &detail,
                    Some(crate::icons::machine(env.info.as_deref(), 22., p.text)),
                )
                .child(p.muted(self.local("Clear Cache")).text_color(rgb(p.accent)))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.confirm_cache_clear(Some(owner), window, cx);
                })),
            );
        }
        if self.environments.is_empty() {
            rows = rows.child(p.muted(self.local("No environments")).p(px(14.)));
        } else {
            rows = rows.child(
                p.row("clear-cache-all", self.local("Clear All Caches"), "", None)
                    .text_color(rgb(p.accent))
                    .on_click(
                        cx.listener(|app, _, window, cx| app.confirm_cache_clear(None, window, cx)),
                    ),
            );
        }
        panel().child(p.section(self.local("Environments"), rows))
            .child(p.muted("GPUI caches project icons and search results in memory. Clearing them keeps your connections, preferences and server data.").px(px(7.)))
    }

    fn confirm_cache_clear(
        &self,
        owner: Option<Owner>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<_> = self
            .environments
            .iter()
            .filter(|env| owner.is_none_or(|id| env.id == id))
            .map(|env| (env.id, env.base.clone()))
            .collect();
        let title = self.local(if owner.is_some() {
            "Clear Cache"
        } else {
            "Clear All Caches"
        });
        let description = "Remove cached project icons and search results? Saved connections and preferences stay intact.";
        let cancel = self.local("Cancel");
        #[cfg(all(target_os = "ios", not(test)))]
        let response = {
            let Some(host) = glass::native::host(window) else {
                return;
            };
            let rx = crate::phone::confirm(host, [&title, description, &cancel, &title]);
            async move { rx.recv().await.unwrap_or(false) }
        };
        #[cfg(any(not(target_os = "ios"), test))]
        let response = {
            let rx = window.prompt(
                gpui::PromptLevel::Warning,
                &title,
                Some(description),
                &[cancel.as_str(), title.as_str()],
                cx,
            );
            async move { matches!(rx.await, Ok(1)) }
        };
        cx.spawn(async move |this, cx| {
            if response.await {
                let _ = this.update(cx, |app, cx| {
                    if app.screen == Screen::SettingsPage(Page::ClientStorage) {
                        clear_cached_data(&mut app.environments, &targets);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

fn clear_cached_data(environments: &mut [Environment], targets: &[(Owner, String)]) {
    for env in environments {
        if targets
            .iter()
            .any(|(id, base)| env.id == *id && env.base == *base)
        {
            env.icons = Default::default();
            env.results = Results::default();
            env.search_status = SearchStatus::Ready;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_omit_errors_and_cache_clear_respects_machine_identity() {
        let mut envs = [
            Environment::new(1, "https://first.test".into()),
            Environment::new(2, "https://second.test".into()),
        ];
        for env in &mut envs {
            env.status = Status::Failed("sensitive details".into());
            env.search_status = SearchStatus::Pending;
        }
        let text = report(&envs);
        assert!(text.contains("Connection failed"));
        assert!(!text.contains(".test") && !text.contains("sensitive"));
        clear_cached_data(
            &mut envs,
            &[
                (1, "https://first.test".into()),
                (2, "https://previous.test".into()),
            ],
        );
        assert_eq!(envs[0].search_status, SearchStatus::Ready);
        assert_eq!(envs[1].search_status, SearchStatus::Pending);
        assert!(envs[0].session_saved);
    }
}
