use super::*;
use gpui::{Bounds, ContentMask, Div, TextRun, canvas, point, size};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

const BAND: f32 = 72.;
const STEPS: i64 = 12;
const SWEEP: i64 = 1350;
const CYCLE: i64 = SWEEP + 1450;
const SLICES: usize = 24;
const GLOW: [(f32, f32); 7] = [
    (0., 0.),
    (0.15, 0.12),
    (0.35, 0.55),
    (0.5, 1.),
    (0.65, 0.55),
    (0.85, 0.12),
    (1., 0.),
];

#[derive(Default)]
pub(super) struct Ticker {
    painted: Rc<Cell<bool>>,
    task: RefCell<Option<gpui::Task<()>>>,
}

fn glow(at: f32) -> f32 {
    GLOW.windows(2)
        .find_map(|pair| {
            let [(from, low), (to, high)] = pair else {
                return None;
            };
            (at >= *from && at <= *to).then(|| low + (high - low) * (at - from) / (to - from))
        })
        .unwrap_or(0.)
}

/// How far the light has moved, or None while it rests between two sweeps.
fn progress(now: i64) -> Option<f32> {
    let at = now.rem_euclid(CYCLE);
    (at < SWEEP).then(|| ((at * STEPS / SWEEP) + 1) as f32 / STEPS as f32)
}

fn next_step(now: i64) -> Duration {
    let at = now.rem_euclid(CYCLE);
    let left = if at < SWEEP {
        (at * STEPS / SWEEP + 1) * SWEEP / STEPS + 1 - at
    } else {
        CYCLE - at
    };
    Duration::from_millis(left.max(1) as u64)
}

impl App {
    fn shimmer_ticks(&self, cx: &Context<Self>) -> Rc<Cell<bool>> {
        let ticker = &self.work.shimmer;
        let mut task = ticker.task.borrow_mut();
        if task.is_none() {
            *task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(next_step(now_ms())).await;
                    let visible = this.update(cx, |app, cx| {
                        let ticker = &app.work.shimmer;
                        let visible = ticker.painted.replace(false) && app.active;
                        if visible {
                            cx.notify();
                        } else if let Ok(mut task) = ticker.task.try_borrow_mut()
                            && let Some(task) = task.take()
                        {
                            task.detach();
                        }
                        visible
                    });
                    if !visible.unwrap_or(false) {
                        return;
                    }
                }
            }));
        }
        ticker.painted.clone()
    }

    pub(in crate::app) fn shimmering(&self, symbol: Div, label: &str, cx: &Context<Self>) -> Div {
        let text: SharedString = label.replace('\n', " ").into();
        let row = icon_and_label(symbol, div().child(text.clone()));
        self.glowing(row, text, ICON + ICON_GAP, LABEL, cx)
    }

    /// Moves the light over a row whose text starts `indent` from its left edge.
    pub(super) fn glowing(
        &self,
        row: Div,
        text: SharedString,
        indent: f32,
        (font, leading): (f32, f32),
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let still = cfg!(test) || motion::reduce_motion(cx) || !self.active;
        if still {
            return row;
        }
        let painted = self.shimmer_ticks(cx);
        let light: gpui::Hsla = rgb(p.text).into();
        row.relative().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    if !window.content_mask().bounds.intersects(&bounds) {
                        return;
                    }
                    painted.set(true);
                    let Some(progress) = progress(now_ms()) else {
                        return;
                    };
                    let left = f32::from(bounds.left()) + indent;
                    let room = (f32::from(bounds.right()) - left).max(0.);
                    let font_size = px(font);
                    let font = window.text_style().font();
                    let run = |len: usize, alpha: f32| TextRun {
                        len,
                        font: font.clone(),
                        color: light.opacity(alpha),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let runs = [run(text.len(), 1.)];
                    let (shown, _) = window
                        .text_system()
                        .line_wrapper(font.clone(), font_size)
                        .truncate_line(text.clone(), px(room), "…", &runs, gpui::TruncateFrom::End);
                    let line = window.text_system().shape_line(
                        shown.clone(),
                        font_size,
                        &[run(shown.len(), 1.)],
                        None,
                    );
                    let content = indent + f32::from(line.width);
                    let start = f32::from(bounds.left()) - BAND + (content + BAND) * progress;
                    let part = BAND / SLICES as f32;
                    let top = bounds.top() + (bounds.size.height - px(leading)) / 2.;
                    for slice in 0..SLICES {
                        let alpha = glow((slice as f32 + 0.5) / SLICES as f32);
                        let x = start + slice as f32 * part;
                        if x + part < left || x > left + f32::from(line.width) {
                            continue;
                        }
                        let line = window.text_system().shape_line(
                            shown.clone(),
                            font_size,
                            &[run(shown.len(), alpha)],
                            None,
                        );
                        let mask = Bounds::new(
                            point(px(x), bounds.top()),
                            size(px(part), bounds.size.height),
                        );
                        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                            let _ = line.paint(
                                point(px(left), top),
                                px(leading),
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        });
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

#[cfg(test)]
#[test]
fn the_sweep_moves_in_steps_and_then_rests() {
    assert_eq!(progress(0), Some(1. / 12.));
    assert_eq!(progress(SWEEP - 1), Some(1.));
    assert_eq!(progress(SWEEP), None);
    assert_eq!(next_step(SWEEP).as_millis() as i64, CYCLE - SWEEP);
    assert!(next_step(0).as_millis() <= 113);
    assert_eq!(glow(0.5), 1.);
}
