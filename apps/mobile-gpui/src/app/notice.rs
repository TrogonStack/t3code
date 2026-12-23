use super::*;
use crate::icons;
use crate::net::queue::{RootTurn, Subagent};

pub(super) struct Notice {
    pub(super) id: &'static str,
    pub(super) symbol: &'static str,
    pub(super) danger: bool,
    pub(super) text: String,
    pub(super) dismiss: &'static str,
}

fn model_name(slug: &str) -> String {
    let at = slug.rfind('/').map_or(0, |slash| slash + 1);
    let (prefix, name) = slug.split_at(at);
    let lower = name.to_ascii_lowercase();
    let versioned = |family: &str| {
        lower
            .strip_prefix(family)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    let capital = |word: &str| {
        let mut letters = word.chars();
        letters
            .next()
            .map_or_else(String::new, |c| c.to_uppercase().collect::<String>())
            + letters.as_str()
    };
    if versioned("gpt") {
        let words: Vec<_> = name.split('-').skip(1).map(capital).collect();
        return format!("{prefix}GPT-{}", words.join("-"));
    }
    let claude = [
        "claude-opus",
        "claude-sonnet",
        "claude-haiku",
        "claude-fable",
    ]
    .into_iter()
    .any(versioned);
    if !claude && !["gemini", "grok", "composer"].into_iter().any(versioned) {
        return slug.into();
    }
    let mut words: Vec<_> = name.split('-').map(capital).collect();
    if claude && let [_, _, major, minor, ..] = words.as_slice() {
        let (digits, rest) = minor.split_at(minor.find('[').unwrap_or(minor.len()));
        let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        if number(major) && (1..=2).contains(&digits.len()) && number(digits) {
            words[2] = format!("{major}.{digits}{rest}");
            words.remove(3);
        }
    }
    format!("{prefix}{}", words.join(" "))
}

impl App {
    /// A dismissible message floating above the composer.
    pub(super) fn notice(
        &self,
        notice: Notice,
        cx: &Context<Self>,
        dismiss: impl Fn(&mut Self) + 'static,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let tint = if notice.danger { p.danger } else { p.tertiary };
        let id = notice.id;
        div().px(px(2.)).pb(px(10.5)).child(
            div()
                .debug_selector(move || id.into())
                .occlude()
                .p(px(14.))
                .rounded(px(20.))
                .border_1()
                .border_color(rgb(if p.light { 0xffffff } else { 0x3c3c3d }))
                .bg(rgb(if p.light { 0xfcfcfc } else { 0x292929 }))
                .shadow(vec![gpui::BoxShadow {
                    color: appearance::tint(0, if p.light { 0.15 } else { 0.35 }).into(),
                    offset: gpui::point(px(0.), px(6.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .flex()
                .items_start()
                .gap(px(10.5))
                .child(div().flex_none().pt(px(1.75)).child(match notice.symbol {
                    "arrow.clockwise" => icons::refresh(16., tint),
                    name => icons::feed(name, 16., tint),
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .text_color(rgb(p.text))
                        .child(notice.text),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-dismiss")))
                        .debug_selector(move || format!("{id}-dismiss"))
                        .role(gpui::Role::Button)
                        .aria_label(self.local(notice.dismiss))
                        .flex_none()
                        .size(px(41.))
                        .m(px(-10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .active(|d| d.opacity(0.6))
                        .child(icons::feed("xmark", 14., p.tertiary))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            dismiss(app);
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn composer_notices(&self, cx: &Context<Self>) -> Vec<gpui::Div> {
        let fresh = (self.starts_fresh() && self.may_start_fresh()).then(|| {
            let notice = Notice {
                id: "fresh-session",
                symbol: "arrow.clockwise",
                danger: false,
                text: self.local("Your next message starts a fresh session. The agent won't see earlier messages in this thread."),
                dismiss: "Keep the current session",
            };
            self.notice(notice, cx, Self::keep_session)
        });
        let error = self.send_error.clone().map(|text| {
            let notice = Notice {
                id: "composer-error",
                symbol: "exclamationmark.circle",
                danger: true,
                text,
                dismiss: "Dismiss error",
            };
            self.notice(notice, cx, |app| app.send_error = None)
        });
        fresh
            .into_iter()
            .chain(self.mode_notice(cx))
            .chain(error)
            .collect()
    }

    pub(super) fn subagent(&self) -> Option<&Subagent> {
        self.queue.state.as_ref()?.subagent.as_ref()
    }

    fn subagent_status(&self, turn: Option<&RootTurn>) -> (String, bool) {
        let Some(work) = turn else {
            return (self.local("Starting"), false);
        };
        let live = matches!(work.status.as_str(), "pending" | "running" | "waiting");
        let label = self.local(match work.status.as_str() {
            "idle" => "Idle",
            "waiting" => "Waiting",
            "completed" => "Completed",
            "interrupted" => "Interrupted",
            "failed" => "Failed",
            "cancelled" | "rolled_back" => "Cancelled",
            _ => "Working",
        });
        let end = match work.status.as_str() {
            _ if live => Some(now_ms()),
            "completed" => work.completed_ms,
            _ => None,
        };
        let Some((start, end)) = work.started_ms.zip(end) else {
            return (label, live);
        };
        let elapsed = feed::duration(((end - start) / 1_000 * 1_000).max(1_000));
        let text = if live {
            self.local("{label} {elapsed}")
        } else {
            self.local("{label} in {elapsed}")
        };
        let text = text
            .replace("{label}", &label)
            .replace("{elapsed}", &elapsed);
        (text, live)
    }

    /// Stands in for the composer of a thread that its provider runs on its own.
    pub(super) fn subagent_bar(&self, env: &Environment, cx: &Context<Self>) -> Option<gpui::Div> {
        let agent = self.subagent()?;
        let p = self.settings.prefs.appearance.palette();
        let muted = if p.light { 0x6f6f79 } else { 0x838383 };
        let listed = env
            .models
            .iter()
            .find(|model| model.instance_id == agent.instance && model.slug == agent.model);
        let name = match listed.and_then(|model| model.label.split_once(" · ")) {
            Some((_, name)) => name.to_owned(),
            None => model_name(&agent.model),
        };
        let providers = env.info.as_ref().map(|info| &info.providers);
        let driver = providers
            .and_then(|all| all.iter().find(|one| one.instance == agent.instance))
            .map_or(&*agent.instance, |one| &*one.driver);
        let (status, live) = self.subagent_status(agent.turn.as_ref());
        let painted = live.then(|| self.pulse(true, cx));
        let parent = agent.parent.clone();
        let owner = env.id;
        Some(
            div()
                .debug_selector(|| "read-only-bar".into())
                .mx(px(-1.5))
                .mt(px(-0.75))
                .relative()
                .occlude()
                .flex()
                .items_center()
                .gap(px(10.5))
                .rounded(px(31.))
                .border_1()
                .border_color(rgb(if p.light { 0xececee } else { 0x191919 }))
                .bg(rgb(p.card_alt))
                .py(px(7.))
                .pr(px(7.))
                .pl(px(14.))
                .children(painted.map(|painted| {
                    gpui::canvas(
                        |_, _, _| (),
                        move |_, _, _, _| painted.set(true),
                    )
                    .absolute()
                    .size_full()
                }))
                .child(
                    div()
                        .id("read-only-state")
                        .aria_label(
                            self.local("{modelDescription} subagent, {statusLabel}. It runs on its own and cannot take messages.")
                                .replace("{modelDescription}", &name)
                                .replace("{statusLabel}", &status),
                        )
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.75))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.25))
                                .min_w_0()
                                .child(icons::provider_sized(driver, p.light, 16.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(14.))
                                        .line_height(px(19.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(p.text))
                                        .child(name),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .line_height(px(17.))
                                .font_features(conversation::tabular())
                                .text_color(rgb(muted))
                                .child(
                                    self.local("{statusLabel} · Runs on its own")
                                        .replace("{statusLabel}", &status),
                                ),
                        ),
                )
                .children(parent.map(|parent| {
                    div()
                        .id("open-parent")
                        .debug_selector(|| "open-parent".into())
                        .role(gpui::Role::Button)
                        .aria_label(self.local("Open parent"))
                        .flex_none()
                        .h(px(44.))
                        .px(px(21.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .bg(rgb(if p.light { 0xfafafa } else { 0x111111 }))
                        .text_size(px(16.))
                        .line_height(px(23.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(if p.light { 0x27272a } else { 0xf5f5f5 }))
                        .active(|d| d.opacity(0.7))
                        .child(self.local("Open parent"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let title = app
                                .environments
                                .iter()
                                .find(|env| env.id == owner)
                                .and_then(|env| env.rows.iter().find(|row| row.id == parent))
                                .map(|row| row.title.clone());
                            app.open(owner, parent.clone(), title.unwrap_or_default(), cx);
                        }))
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::model_name;

    #[test]
    fn unlisted_models_read_like_their_catalog_names() {
        for (slug, name) in [
            ("gpt-5.2-codex-max", "GPT-5.2-Codex-Max"),
            ("claude-opus-5-1[1m]", "Claude Opus 5.1[1m]"),
            ("claude-haiku-4-5-20251001", "Claude Haiku 4.5 20251001"),
            ("claude-opus-5-20251001", "Claude Opus 5 20251001"),
            ("openrouter/gemini-3-pro", "openrouter/Gemini 3 Pro"),
            ("kimi-k2", "kimi-k2"),
        ] {
            assert_eq!(model_name(slug), name);
        }
    }
}
