use super::*;
use std::{collections::BTreeMap, path::PathBuf};

// The file contains only the addresses to resume. Keychain owns each session.
#[derive(Default)]
pub(super) struct Servers {
    file: Option<PathBuf>,
    active: Vec<String>,
    known: Vec<String>,
    forgotten: Vec<String>,
    names: BTreeMap<String, String>,
    dirty: bool,
}

pub(super) fn address(input: &str) -> Result<String, &'static str> {
    let url = url::Url::parse(input.trim().trim_end_matches('/'))
        .map_err(|_| "Enter an HTTP or HTTPS server URL.")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Use the server URL without credentials or pairing parameters.");
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

impl Servers {
    pub(super) fn load(_cx: &gpui::App) -> Self {
        #[cfg(test)]
        let file = _cx
            .try_global::<super::tests::TestServerFile>()
            .map(|test| test.0.clone());
        #[cfg(all(target_os = "ios", not(test)))]
        let file = std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join("Library/Application Support/connected-servers.json")
        });
        #[cfg(all(not(target_os = "ios"), not(test)))]
        let file: Option<PathBuf> = None;
        let mut servers = Self {
            file,
            ..Self::default()
        };
        if let Some(bytes) = servers
            .file
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            && let Ok(saved) = serde_json::from_slice::<Vec<String>>(&bytes)
        {
            servers.discover(saved);
            servers.active.clone_from(&servers.known);
        }
        servers.names = servers
            .names_file()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        servers
    }

    fn names_file(&self) -> Option<PathBuf> {
        Some(self.file.as_ref()?.with_file_name("server-names.json"))
    }

    pub(super) fn name(&self, base: &str) -> Option<String> {
        self.names.get(base).cloned()
    }

    pub(super) fn rename(&mut self, base: &str, name: &str) {
        self.names.insert(base.to_owned(), name.to_owned());
        self.save_names();
    }

    fn save_names(&self) {
        if let Some(path) = self.names_file()
            && let Ok(bytes) = serde_json::to_vec(&self.names)
        {
            let _ = crate::outbox::write(&path, &bytes);
        }
    }

    fn discover(&mut self, addresses: Vec<String>) {
        for base in addresses {
            if address(&base).as_ref() == Ok(&base)
                && !self.known.contains(&base)
                && !self.forgotten.contains(&base)
            {
                self.known.push(base);
            }
        }
    }

    pub(super) fn remember(&mut self, base: &str, active: bool) -> bool {
        if active && !self.known.iter().any(|url| url == base) {
            self.forgotten.retain(|url| url != base);
            self.known.push(base.to_owned());
        }
        if self.active.iter().any(|url| url == base) != active {
            if active {
                self.active.push(base.to_owned());
            } else {
                self.active.retain(|url| url != base);
            }
            self.dirty = true;
        }
        if !self.dirty {
            return true;
        }
        let Some(file) = &self.file else {
            return !cfg!(target_os = "ios");
        };
        let Some(parent) = file.parent() else {
            return false;
        };
        let temp = file.with_extension("tmp");
        self.dirty = std::fs::create_dir_all(parent)
            .and_then(|_| std::fs::write(&temp, serde_json::to_vec(&self.active)?))
            .and_then(|_| std::fs::rename(temp, file))
            .is_err();
        !self.dirty
    }

    pub(super) fn forget(&mut self, base: &str) {
        crate::outbox::Slot::forget(base);
        crate::saved_usage::forget(base);
        draft::clipboard::forget();
        self.known.retain(|url| url != base);
        if self.names.remove(base).is_some() {
            self.save_names();
        }
        // A Keychain lookup launched before the rejection may still be in flight.
        if !self.forgotten.iter().any(|url| url == base) {
            self.forgotten.push(base.to_owned());
        }
        self.remember(base, false);
    }
}

impl App {
    pub(super) fn restore_servers(&mut self, cx: &mut Context<Self>) {
        for base in self.servers.active.clone() {
            self.start_connection(base, None);
            self.screen = Screen::List;
        }
        #[cfg(all(target_os = "ios", not(test)))]
        {
            let lookup = cx
                .background_executor()
                .spawn(async { crate::net::saved_addresses() });
            cx.spawn(async move |this, cx| {
                let addresses = lookup.await;
                let _ = this.update(cx, |app, cx| {
                    app.servers.discover(addresses);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn saved_servers(&self, cx: &mut Context<Self>) -> Vec<impl IntoElement + use<>> {
        let (panel, link) = if self.screen == Screen::Connect {
            let p = self.settings.prefs.appearance.palette();
            (p.panel, p.link)
        } else {
            (PANEL, 0x87baff)
        };
        let mut rows = Vec::new();
        for (index, base) in self.servers.known.iter().enumerate() {
            if self.environments.iter().any(|env| &env.base == base) {
                continue;
            }
            let base = base.clone();
            rows.push(
                div()
                    .id(format!("reconnect-{index}"))
                    .debug_selector(move || format!("reconnect-{index}"))
                    .min_h(px(48.))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .bg(rgb(panel))
                    .child(div().min_w_0().flex_1().truncate().child(base.clone()))
                    .child(div().text_color(rgb(link)).child("Reconnect"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.dismiss_virtual_keyboard();
                        window.blur(cx);
                        this.url
                            .update(cx, |field, cx| field.set_text(&base, window, cx));
                        this.token.update(cx, |field, cx| field.clear(window, cx));
                        this.connect(String::new(), cx);
                    })),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};

    #[gpui::test]
    fn older_pairings_wait_for_a_tap_and_late_discovery_cannot_restore_a_rejection(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            App::new(commands, window, cx)
        });
        let base = "https://previous.test";
        view.update(cx, |app, cx| {
            app.servers.discover(vec![base.into(), base.into()]);
            cx.notify();
        });
        draw(cx);
        assert!(calls.is_empty());
        assert!(cx.debug_bounds("reconnect-1").is_none());
        tap(cx, "reconnect-0");
        assert!(matches!(calls.try_recv(), Ok((1, Command::Connect(target)))
            if target.base == base && target.token.is_none()));
        view.update(cx, |app, cx| {
            app.apply(1, Update::PairingRequired("Expired".into()), cx);
            app.servers.discover(vec![base.into()]);
        });
        draw(cx);
        assert!(cx.debug_bounds("reconnect-0").is_none());
        assert!(cx.debug_bounds("scan-qr").is_some());
    }
}
