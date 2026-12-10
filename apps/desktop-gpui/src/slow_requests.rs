//! Requests the server has not answered for too long, and the toast that says so
//! (`rpc/requestLatencyState.ts`, `SlowRpcRequestToastCoordinator.tsx`).

use crate::toast::{Collapse, Kind, Timeout, Toast};
use gpui::{FontWeight, ParentElement, Styled, div, prelude::*, px};
use gpui_component::{ActiveTheme, v_flex};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::slow_request_tracker::{SlowRequest, Tracker};

/// `${count} request${s} waiting longer than ${Math.round(min threshold / 1000)}s.`
fn describe(requests: &[SlowRequest]) -> String {
    let seconds = requests
        .iter()
        .map(|request| request.threshold.as_millis())
        .min()
        .map_or(0, |millis| (millis + 500) / 1000);
    format!(
        "{} request{} waiting longer than {seconds}s.",
        requests.len(),
        if requests.len() == 1 { "" } else { "s" }
    )
}

/// `Date#toLocaleTimeString` in en-US, as `3:07:09 PM`.
fn format_clock(hour: u32, minute: u32, second: u32) -> String {
    let twelve = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    let meridiem = if hour < 12 { "AM" } else { "PM" };
    format!("{twelve}:{minute:02}:{second:02} {meridiem}")
}

fn local_clock(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs()) as libc::time_t;
    // SAFETY: `localtime_r` writes only into the zeroed `tm` it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return String::new();
        }
        tm
    };
    format_clock(tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32)
}

/// The one warning toast, with the waiting requests in its collapsible body.
pub fn toast(label: &str, requests: &[SlowRequest]) -> Toast {
    let items: Vec<(String, String)> = requests
        .iter()
        .map(|request| {
            (
                format!("{} \u{b7} {label}", request.method),
                format!("Started {}", local_clock(request.started_at)),
            )
        })
        .collect();
    Toast::new("Some requests are slow")
        .kind(Kind::Warning)
        .description(describe(requests))
        .timeout(Timeout::Never)
        .collapse(Collapse::new("Show requests", "Hide requests").on_description())
        .body(move |_, cx| {
            let border = cx.theme().border.opacity(0.5);
            let muted = cx.theme().muted_foreground;
            let foreground = cx.theme().foreground;
            let last = items.len().saturating_sub(1);
            v_flex()
                .gap(px(10.))
                .text_xs()
                .text_color(muted)
                .children(items.iter().enumerate().map(|(index, (tag, started))| {
                    v_flex()
                        .min_w_0()
                        .when(index != last, |item| {
                            item.border_b_1().border_color(border).pb(px(8.))
                        })
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(foreground)
                                .child(tag.clone()),
                        )
                        .child(
                            div()
                                .mt(px(2.))
                                .text_size(px(10.))
                                .line_height(px(14.))
                                .opacity(0.75)
                                .child(started.clone()),
                        )
                }))
                .into_any_element()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn the_description_counts_and_names_the_shortest_threshold() {
        let request = |threshold| SlowRequest {
            id: String::new(),
            method: "m",
            started_at: SystemTime::UNIX_EPOCH,
            threshold,
        };
        assert_eq!(
            describe(&[request(secs(15))]),
            "1 request waiting longer than 15s."
        );
        assert_eq!(
            describe(&[request(secs(120)), request(secs(15))]),
            "2 requests waiting longer than 15s."
        );
    }

    #[test]
    fn the_clock_reads_like_en_us() {
        assert_eq!(format_clock(0, 5, 9), "12:05:09 AM");
        assert_eq!(format_clock(12, 0, 0), "12:00:00 PM");
        assert_eq!(format_clock(15, 7, 9), "3:07:09 PM");
    }
}
