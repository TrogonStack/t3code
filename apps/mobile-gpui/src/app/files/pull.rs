//! Pull to refresh for a page of the files screens.
use super::super::usage_screen::{Ease, pull_spokes, refresh_color, refresh_fade};
use super::super::*;
use gpui::{Div, Pixels, ScrollEvent, TouchPhase};
use std::time::Duration;

const FAR_ENOUGH: Pixels = px(72.);
const RESIST: f32 = 0.55;
const HOLD: f32 = 60.;

#[derive(Default)]
pub(super) struct Pull {
    distance: Option<Pixels>,
    hold: Ease,
}

impl Pull {
    /// Follows a touch. True when it lets go far enough down to refresh.
    pub(super) fn follow(
        &mut self,
        event: &ScrollEvent,
        viewport: gpui::Size<Pixels>,
        at_top: bool,
        ready: bool,
    ) -> bool {
        if event.source != gpui::ScrollSource::Touch {
            return false;
        }
        let delta = event.delta.pixel_delta(px(20.), viewport).y;
        // Momentum sends more Moved events after Ended, so only Started begins a pull.
        let distance = match event.touch_phase {
            TouchPhase::Started if ready => delta,
            _ => match self.distance.take() {
                Some(distance) => distance + delta,
                None => return false,
            },
        };
        if distance <= px(0.) || !at_top {
            return false;
        }
        match event.touch_phase {
            TouchPhase::Started | TouchPhase::Moved => {
                self.distance = Some(distance);
                false
            }
            TouchPhase::Ended => distance >= FAR_ENOUGH,
            TouchPhase::Cancelled => false,
        }
    }

    pub(super) fn offset(
        &mut self,
        refreshing: bool,
        window: &mut Window,
        cx: &mut Context<App>,
    ) -> f32 {
        let now = cx.background_executor().now();
        if let Some(distance) = self.distance {
            self.hold = Ease::still((f32::from(distance) * RESIST).min(HOLD));
        } else {
            let to = if refreshing { HOLD } else { 0. };
            if motion::reduce_motion(cx) {
                self.hold = Ease::still(to);
            } else {
                self.hold
                    .aim(to, Duration::ZERO, Duration::from_millis(200), now);
            }
        }
        if self.hold.moving(now) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.hold.value(now)
    }
}

impl App {
    /// The spinner in the gap that `offset` opens below `top`.
    pub(super) fn pull_mark(
        &self,
        offset: f32,
        refreshing: bool,
        top: Pixels,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let light = self.settings.prefs.appearance.palette().light;
        (offset > 0.).then(|| {
            div()
                .debug_selector(|| "files-refresh".into())
                .absolute()
                .top(top)
                .left_0()
                .w_full()
                .h(px(offset))
                .overflow_hidden()
                .flex()
                .items_end()
                .justify_center()
                .pb(px(14.))
                .child(if refreshing {
                    self.spinner_fading(30., refresh_color(light), cx, refresh_fade)
                } else {
                    pull_spokes(
                        offset / f32::from(FAR_ENOUGH * RESIST),
                        refresh_color(light),
                    )
                })
        })
    }
}
