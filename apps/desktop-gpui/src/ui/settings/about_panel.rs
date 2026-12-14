use super::components::{group, outline_button, row, section, tab_stop};
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::tokens::Tokens;
use super::*;
use crate::ui::add_to_machine::Notice;
use gpui::{Anchor, ClipboardItem, ElementId, img};

// Keep the fork name in sync with packages/shared/src/desktopDistribution.ts.
const FORK_NAME: &str = "TrogonAi Code Desktop";
const FORK_DISCLOSURE: &str = "Unofficial fork of T3 Code, independently maintained. T3 Tools, Inc. has no affiliation with this project and does not endorse it.";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_STORE_URL: &str = "https://apps.apple.com/us/app/t3-code-remote-claude-more/id6787819824";
const GOOGLE_PLAY_URL: &str = "https://play.google.com/store/apps/details?id=com.t3tools.t3code";
const PRIVACY_POLICY_URL: &str = "https://t3.codes/privacy-policy";

/// The row actions the About tab emits for the windowed welcome surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AboutEvent {
    OpenWelcome,
}

struct MobileStore {
    id: &'static str,
    title: &'static str,
    label: &'static str,
    icon: Icons,
    open_id: &'static str,
    open_label: &'static str,
    url: &'static str,
    code: &'static str,
}

const MOBILE_STORES: [MobileStore; 2] = [
    MobileStore {
        id: "about-store-apple",
        title: "App Store",
        label: "iPhone and iPad",
        icon: Icons::Apple,
        open_id: "about-open-app-store",
        open_label: "Open App Store",
        url: APP_STORE_URL,
        code: "mobile-store-codes/app-store.png",
    },
    MobileStore {
        id: "about-store-android",
        title: "Google Play",
        label: "Android",
        icon: Icons::Smartphone,
        open_id: "about-open-google-play",
        open_label: "Open Google Play",
        url: GOOGLE_PLAY_URL,
        code: "mobile-store-codes/google-play.png",
    },
];

pub struct AboutPanel {
    managed_policy: Option<crate::providers::ManagedPolicy>,
    store: Option<&'static str>,
    wide: bool,
}

impl gpui::EventEmitter<Notice> for AboutPanel {}

impl gpui::EventEmitter<AboutEvent> for AboutPanel {}

impl AboutPanel {
    pub fn new() -> Self {
        Self {
            managed_policy: None,
            store: None,
            wide: true,
        }
    }

    pub fn set_wide(&mut self, wide: bool, cx: &mut Context<Self>) {
        if self.wide != wide {
            self.wide = wide;
            cx.notify();
        }
    }

    pub fn set_policy(
        &mut self,
        managed_policy: Option<crate::providers::ManagedPolicy>,
        cx: &mut Context<Self>,
    ) {
        if self.managed_policy != managed_policy {
            self.managed_policy = managed_policy;
            cx.notify();
        }
    }

    fn copy_version(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(VERSION.to_owned()));
        cx.emit(Notice {
            title: "Copied version".into(),
            description: Some(VERSION.into()),
            error: false,
        });
    }

    /// The version number in a clickable pill: copies on click, like the web's `AboutVersionTitle`.
    fn version_pill(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = ElementId::Name("about-version".into());
        let handle = tab_stop(&key, window, cx);
        let view = cx.entity();
        let view_key = view.clone();
        div()
            .id(key)
            .track_focus(&handle)
            .font_family("monospace")
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .px_1()
            .py(px(2.))
            .rounded(px(4.))
            .bg(Tokens::of(cx).foreground.opacity(0.07))
            .text_color(Tokens::of(cx).foreground)
            .cursor_pointer()
            .tooltip(tooltip("Copy version"))
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.copy_version(cx)))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    view_key.update(cx, |this, cx| this.copy_version(cx));
                }
            })
            .child(VERSION)
            .into_any_element()
    }

    fn external_button(
        id: &'static str,
        icon: Option<Icons>,
        label: &'static str,
        url: String,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let key = ElementId::Name(id.into());
        let handle = tab_stop(&key, window, cx);
        let mut button = outline_button(id, cx).track_focus(&handle);
        if let Some(icon) = icon {
            button = button.child(
                Icon::new(icon)
                    .size(px(14.))
                    .text_color(Tokens::of(cx).muted_foreground),
            );
        }
        let key_url = url.clone();
        button
            .debug_selector(|| id.to_owned())
            .child(label)
            .on_click(move |_, _, cx| cx.open_url(&url))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    cx.open_url(&key_url);
                }
            })
            .into_any_element()
    }

    fn welcome_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = ElementId::Name("about-open-welcome".into());
        let handle = tab_stop(&key, window, cx);
        outline_button("about-open-welcome", cx)
            .track_focus(&handle)
            .debug_selector(|| "about-open-welcome".to_owned())
            .child("Open")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(AboutEvent::OpenWelcome)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    cx.emit(AboutEvent::OpenWelcome);
                }
            }))
            .into_any_element()
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.store.take().is_some();
        if closed {
            cx.notify();
        }
        closed
    }

    fn mobile_store(
        &self,
        store: &'static MobileStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.store == Some(store.id);
        let focus = tab_stop(&ElementId::from(store.id), window, cx);
        let trigger = outline_button(store.id, cx)
            .debug_selector(|| store.id.to_owned())
            .track_focus(&focus)
            .child(Icon::new(store.icon).size(px(14.)))
            .child(store.label)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.store = (this.store != Some(store.id)).then_some(store.id);
                    cx.notify();
                }
            }));
        let view = cx.entity();
        Popover::new((ElementId::from(store.id), "popover"))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, _, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.store = Some(store.id);
                        cx.notify();
                    } else if this.store == Some(store.id) {
                        this.close_menu(cx);
                    }
                });
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, window, cx| {
                let muted = Tokens::of(cx).muted_foreground;
                popup_shell(cx).child(
                    v_flex()
                        .gap_3()
                        .items_center()
                        .p_4()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(store.title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("Scan with your phone camera."),
                        )
                        .child(
                            div()
                                .debug_selector(|| store.code.to_owned())
                                .bg(gpui::white())
                                .rounded(px(8.))
                                .p_1()
                                .child(img(store.code).size(px(148.))),
                        )
                        .child(Self::external_button(
                            store.open_id,
                            None,
                            store.open_label,
                            store.url.to_owned(),
                            window,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }
}

impl Render for AboutPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.wide;
        let theme = Tokens::of(cx);
        let mut rows: Vec<gpui::Div> = Vec::new();

        rows.push(
            div().px_4().py_3().child(
                div()
                    .text_xs()
                    .line_height(px(18.))
                    .text_color(theme.muted_foreground)
                    .child(FORK_DISCLOSURE),
            ),
        );

        if let Some(policy) = &self.managed_policy {
            let mut control = div().into_any_element();
            if let Some(url) = policy
                .support_url
                .as_deref()
                .and_then(|url| url::Url::parse(url).ok())
                && matches!(url.scheme(), "http" | "https")
            {
                control = Self::external_button(
                    "about-get-help",
                    Some(Icons::ExternalLink),
                    "Get help",
                    url.to_string(),
                    window,
                    cx,
                );
            }
            rows.push(row(
                "Organization",
                format!(
                    "This environment is managed by {}. Some settings and features follow its policy.",
                    policy.organization
                ),
                None,
                control,
                wide,
                cx,
            ));
        }

        rows.push(row(
            "Version",
            "Current version of the application.",
            None,
            self.version_pill(window, cx),
            wide,
            cx,
        ));

        rows.push(row(
            "Mobile app",
            "Connect to your server from your phone or tablet.",
            None,
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .children(
                    MOBILE_STORES
                        .iter()
                        .map(|store| self.mobile_store(store, window, cx)),
                )
                .into_any_element(),
            wide,
            cx,
        ));

        rows.push(row(
            "Welcome",
            "Find agent sessions and import projects and their threads.",
            None,
            self.welcome_button(window, cx),
            wide,
            cx,
        ));

        let rows = rows
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect::<Vec<_>>();
        let privacy = self.managed_policy.as_ref().filter(|policy| policy.telemetry_disabled())
            .map(|policy| format!("How we handle your data. {} turned off product usage data.", policy.organization))
            .unwrap_or_else(|| "How we handle your data, including the pseudonymous product usage data T3 Code collects.".into());
        let policy_button = Self::external_button(
            "about-privacy-policy",
            None,
            "View policy",
            PRIVACY_POLICY_URL.to_owned(),
            window,
            cx,
        );
        let legal = row("Privacy policy", privacy, None, policy_button, wide, cx);
        v_flex()
            .w_full()
            .gap_8()
            .child(section(FORK_NAME, group(rows, cx)))
            .child(section("Legal", group(vec![legal.into_any_element()], cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;
    use async_channel::Receiver;

    #[gpui::test]
    fn each_store_button_opens_its_own_qr_and_store_link(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (panel, cx) = cx.add_window_view(|_, _| AboutPanel::new());
        for store in &MOBILE_STORES {
            click(cx, store.id);
            assert!(cx.debug_bounds(store.code).is_some());
            assert!(cx.debug_bounds(store.open_id).is_some());
            cx.update(|_, cx| {
                assert!(panel.update(cx, |panel, cx| panel.close_menu(cx)));
            });
            draw(cx);
            assert!(cx.debug_bounds(store.code).is_none());
        }
    }

    #[gpui::test]
    fn welcome_row_emits_open_welcome(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (panel, cx) = cx.add_window_view(|_, _| AboutPanel::new());
        let (events, received): (async_channel::Sender<AboutEvent>, Receiver<AboutEvent>) =
            async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &AboutEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        click(cx, "about-open-welcome");
        assert_eq!(received.try_recv(), Ok(AboutEvent::OpenWelcome));
    }

    #[cfg(feature = "headless-screenshots")]
    #[test]
    fn capture_mobile_store_popovers() {
        let Some(output) = crate::headless_screenshots::output_dir() else {
            return;
        };
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output,
            gpui::size(px(800.), px(600.)),
            |_, cx| cx.new(|_| AboutPanel::new()),
        );
        let (mut cx, mut capture) = harness.visual_and_capture();
        for store in &MOBILE_STORES {
            click(&mut cx, store.id);
            assert!(cx.debug_bounds(store.code).is_some());
            capture.capture(store.id);
            click(&mut cx, store.id);
        }
    }
}
