use super::*;
use crate::{
    catalog::{self, End, Handoff, Selection},
    environment_settings::{Info, Provider},
};
use feed::Mark;

const TEXT: (f32, f32) = (13., 17.);

impl App {
    pub(super) fn open_info(&self) -> Option<&Info> {
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        self.environments
            .iter()
            .find(|env| env.id == *owner)?
            .info
            .as_deref()
    }

    pub(super) fn providers(&self) -> &[Provider] {
        self.open_info()
            .map_or(&[], |info| info.providers.as_slice())
    }

    pub(super) fn mark(&self, id: &str, mark: Mark, cx: &Context<Self>) -> Div {
        match mark {
            Mark::Fresh => self.divider("arrow.clockwise", self.local("New session"), vec![]),
            Mark::Switch(label) => self.divider("", label, vec![]),
            Mark::Moved(from) => self.moved(from.as_deref()),
            Mark::Compaction {
                label,
                active,
                failed,
            } => {
                let symbol = if failed {
                    "exclamationmark.circle"
                } else {
                    "arrow.down.right.and.arrow.up.left"
                };
                let label = label
                    .replace(" → ", "\u{a0}→\u{a0}")
                    .replace(" tokens", "\u{a0}tokens");
                self.rule_across(symbol, label, failed, active.then_some(cx), vec![])
            }
            Mark::Handoff { ends, failed } => {
                let ends = ends.map(|ends| self.ends(id, &ends, cx));
                let label = self.local("Context handoff");
                self.rule_across(
                    "arrow.left.arrow.right",
                    label,
                    failed,
                    None,
                    ends.into_iter().collect(),
                )
            }
        }
    }

    /// The handoff that sending a message now would cause, below everything else.
    pub(in crate::app) fn pending_handoff(&self, cx: &Context<Self>) -> Option<Div> {
        let Screen::Thread { owner, .. } = &self.screen else {
            return None;
        };
        self.work.rows.first()?;
        let env = self.environments.iter().find(|env| env.id == *owner)?;
        let model = self.chosen_model(env)?;
        let next = Selection {
            instance: model.instance_id,
            model: model.slug,
            options: vec![],
        };
        let side = |run: &crate::net::transcript::Run| {
            self.media.rows.values().any(|x| {
                x.run.as_deref() == Some(&run.id)
                    && matches!(
                        x.sender,
                        Some(crate::net::transcript::Sender::Automation(_))
                    )
            })
        };
        let ends =
            catalog::pending_handoff(self.providers(), self.media.runs.values(), side, &next)?;
        let children = vec![self.ends("pending-handoff", &ends, cx)];
        Some(
            self.divider(
                "arrow.left.arrow.right",
                self.local("Context handoff pending"),
                children,
            )
            .mb(px(10.5)),
        )
    }

    fn divider(&self, symbol: &'static str, label: String, children: Vec<Div>) -> Div {
        self.rule_across(symbol, label, false, None, children)
    }

    fn rule_across(
        &self,
        symbol: &'static str,
        label: String,
        failed: bool,
        moving: Option<&Context<Self>>,
        children: Vec<Div>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let rule = || {
            div()
                .flex_1()
                .h(px(1.))
                .min_w(px(14.))
                .bg(tint(p.line, 0.55))
        };
        let icon = (!symbol.is_empty()).then(|| {
            let color = if failed { rose(light) } else { p.tertiary };
            crate::icons::feed(symbol, 12., color).flex_none()
        });
        let indent = if icon.is_some() { 12. + 5.25 } else { 0. };
        let mut line = div()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.25))
            .children(icon)
            .child(div().min_w_0().child(label.clone()));
        if let Some(cx) = moving {
            line = self.glowing(line, label.into(), indent, TEXT, cx);
        }
        div()
            .px(px(3.5))
            .py(px(3.5))
            .flex()
            .items_center()
            .gap(px(10.5))
            .text_size(px(TEXT.0))
            .line_height(px(TEXT.1))
            .text_color(rgb(p.muted))
            .child(rule())
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(5.25))
                    .child(
                        line.font_weight(crate::MEDIUM)
                            .when(failed, |d| d.text_color(rgb(p.danger))),
                    )
                    .children(children),
            )
            .child(rule())
    }

    fn moved(&self, from: Option<&str>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let machine = |env: &Environment| {
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(5.25))
                .child(crate::icons::machine(env.info.as_deref(), 12., p.muted))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(crate::MEDIUM)
                        .child(draft::machine_name(env)),
                )
        };
        let from = self.environments.iter().find(|env| {
            from.is_some()
                && env
                    .info
                    .as_ref()
                    .is_some_and(|info| info.environment_id.as_deref() == from)
        });
        let to = match &self.screen {
            Screen::Thread { owner, .. } => self.environments.iter().find(|env| env.id == *owner),
            _ => None,
        }
        .filter(|to| from.is_none_or(|from| from.id != to.id));
        let label = self.local(if from.is_some() && to.is_none() {
            "Thread moved from"
        } else {
            "Thread moved"
        });
        let mut line = ends_line().child(match from {
            Some(from) => machine(from),
            None => div().child(self.local("from another machine")),
        });
        if let Some(to) = to {
            line = line
                .child(crate::icons::feed("arrow.right", 12., p.tertiary))
                .child(machine(to));
        }
        self.divider("arrow.up.right", label, vec![line])
            .mt(px(10.5))
    }

    fn ends(&self, id: &str, ends: &Handoff, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let last = ends.from.len().saturating_sub(1);
        ends_line()
            .children(ends.from.iter().enumerate().map(|(index, end)| {
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(self.end(format!("{id}-from-{index}"), end, cx))
                    .when(index < last, |d| d.child(","))
            }))
            .when(!ends.from.is_empty(), |d| {
                d.child(crate::icons::feed("arrow.right", 12., p.tertiary))
            })
            .child(self.end(format!("{id}-to"), &ends.to, cx))
    }

    /// The logo of a provider account, with its initials where several accounts share a logo.
    pub(super) fn provider_logo(&self, instance: &str, driver: Option<&str>, size: f32) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let light = self.settings.prefs.appearance.is_light();
        let provider = self.providers().iter().find(|v| v.instance == instance);
        let driver = provider.map_or(driver.unwrap_or(instance), |v| v.driver.as_str());
        let badge = provider.and_then(|v| v.badge.as_ref());
        div()
            .relative()
            .flex_none()
            .child(crate::icons::provider_sized(driver, light, size))
            .children(badge.map(|badge| {
                let (fill, ink) = badge.colors.unwrap_or((p.card, p.muted));
                div()
                    .absolute()
                    .bottom(px(-3.))
                    .right(px(-3.))
                    .w(px(32.))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .min_w(px(12.))
                            .h(px(12.))
                            .px(px(2.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(p.bg))
                            .bg(rgb(fill))
                            .text_size(px(7.))
                            .line_height(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .whitespace_nowrap()
                            .child(badge.initials.clone()),
                    )
            }))
    }

    fn end(&self, id: String, end: &End, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let provider = self.providers().iter().find(|v| v.instance == end.instance);
        let account = provider.map_or(&end.instance, |v| &v.name).clone();
        let label = end.model.as_ref().map_or_else(
            || account.clone(),
            |model| catalog::model_name(self.providers(), &end.instance, model),
        );
        let size = if provider.is_some_and(|v| v.badge.is_some()) {
            14.
        } else {
            12.
        };
        div()
            .id(SharedString::from(id))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .min_h(px(21.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(5.25))
            .child(self.provider_logo(&end.instance, None, size))
            .child(div().min_w_0().truncate().child(label.clone()))
            .on_click(cx.listener(move |app, _, window, cx| {
                app.tell(window.window_handle(), &label, &account, cx);
            }))
    }
}

fn ends_line() -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(5.25))
}
