use super::components::{group, outline_button, row, section, tab_stop};
use super::tokens::Tokens;
use super::*;
use crate::ui::add_to_machine::Notice;
use gpui::{ClipboardItem, ElementId};

// Keep the fork name in sync with packages/shared/src/desktopDistribution.ts.
const FORK_NAME: &str = "TrogonAi Code Desktop";
const FORK_DISCLOSURE: &str = "Unofficial fork of T3 Code, independently maintained. T3 Tools, Inc. has no affiliation with this project and does not endorse it.";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_STORE_URL: &str = "https://apps.apple.com/us/app/t3-code-remote-claude-more/id6787819824";
const GOOGLE_PLAY_URL: &str = "https://play.google.com/store/apps/details?id=com.t3tools.t3code";
const PRIVACY_POLICY_URL: &str = "https://t3.codes/privacy-policy";

pub struct AboutPanel {
    managed_policy: Option<crate::providers::ManagedPolicy>,
    wide: bool,
}

impl gpui::EventEmitter<Notice> for AboutPanel {}

impl AboutPanel {
    pub fn new() -> Self {
        Self {
            managed_policy: None,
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
        &self,
        id: &'static str,
        icon: Option<Icons>,
        label: &'static str,
        url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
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
                control = self.external_button(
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
                .gap_2()
                .child(self.external_button(
                    "about-store-apple",
                    Some(Icons::Apple),
                    "iPhone and iPad",
                    APP_STORE_URL.to_owned(),
                    window,
                    cx,
                ))
                .child(self.external_button(
                    "about-store-android",
                    Some(Icons::Smartphone),
                    "Android",
                    GOOGLE_PLAY_URL.to_owned(),
                    window,
                    cx,
                ))
                .into_any_element(),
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
        let policy_button = self.external_button(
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
