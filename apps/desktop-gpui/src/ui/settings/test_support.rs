use crate::connection::{Action, Call};
use crate::permissions::PermissionState;
use crate::projects::MachineKind;
use crate::settings_labs::Environment;
use async_channel::Receiver;
use gpui::{Modifiers, VisualTestContext};
use serde_json::Value;

pub(super) fn environment(id: &str, label: &str, permission: PermissionState) -> Environment {
    Environment {
        id: id.to_owned(),
        label: label.to_owned(),
        address: String::new(),
        display_url: String::new(),
        machine: MachineKind::Desktop,
        connected: true,
        writable: true,
        permission,
    }
}

pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.activate_window();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked_with_frame();
}

pub(super) fn click_target(cx: &mut VisualTestContext, selector: &'static str) {
    let point = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is painted"))
        .center();
    cx.simulate_click(point, Modifiers::default());
    cx.run_until_parked_with_frame();
}

pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
    draw(cx);
    click_target(cx, selector);
    draw(cx);
}

pub(super) fn expect_call(calls: &Receiver<Action>, call: Call) -> (u64, Value) {
    match calls.try_recv().unwrap_or_else(|_| panic!("no {call:?}")) {
        Action::Call {
            token,
            call: actual,
            payload,
        } if actual == call => (token, payload),
        other => panic!("expected {call:?}, got {other:?}"),
    }
}
