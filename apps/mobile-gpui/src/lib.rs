#[path = "../../desktop-gpui/src/auth.rs"]
#[allow(dead_code)]
mod auth;
#[path = "../../desktop-gpui/src/auth_dpop.rs"]
#[allow(dead_code)]
mod auth_dpop;
#[path = "../../desktop-gpui/src/dpop.rs"]
#[allow(dead_code)]
mod dpop;
#[path = "../../desktop-gpui/src/html_artifact/reference.rs"]
#[allow(dead_code)]
mod html_artifact;
#[path = "../../desktop-gpui/src/rpc.rs"]
#[allow(dead_code)]
mod rpc;
#[path = "../../desktop-gpui/src/slow_request_tracker.rs"]
#[allow(dead_code)]
mod slow_request_tracker;
#[path = "../../desktop-gpui/src/thread.rs"]
#[allow(dead_code)]
mod thread;
#[path = "../../desktop-gpui/src/usage.rs"]
#[allow(dead_code)]
mod usage;
#[path = "../../desktop-gpui/src/usage_data.rs"]
#[allow(dead_code)]
mod usage_data;
#[path = "../../desktop-gpui/src/usage_limits.rs"]
#[allow(dead_code)]
mod usage_limits;
#[path = "../../desktop-gpui/src/wire/mod.rs"]
#[allow(dead_code, unused_imports)]
mod wire;

mod app;
mod compose;
mod dictation;
mod environment_settings;
mod icons;
mod input;
mod net;
mod phone;
mod provider_limits;
mod qr;
mod scheduled;
mod search;
mod shell_model;
mod thread_controls;
use shell_model as shell;

// Shared usage preferences reference the desktop home. Mobile keeps its selection in memory.
mod config {
    pub const ENV_HOME: &str = "T3CODE_GPUI_HOME";
}

use gpui::{WindowOptions, prelude::*};

pub fn run() {
    // gpui's iOS run returns once launch finishes and drops the closure, so the runtime must outlive it.
    let runtime: &'static tokio::runtime::Runtime = Box::leak(Box::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    ));
    let (command_tx, command_rx) = async_channel::unbounded();
    let (update_tx, update_rx) = async_channel::unbounded();
    runtime.spawn(net::run(command_rx, update_tx));

    gpui_platform::application().run(move |cx| {
        #[cfg(target_os = "ios")]
        gpui_ios::ios::set_status_bar_style(gpui_ios::StatusBarContentStyle::Light);
        let window = cx
            .open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| app::App::new(command_tx, window, cx))
            })
            .unwrap();
        let view = window.entity(cx).unwrap().downgrade();
        cx.spawn(async move |cx| {
            while let Ok((owner, update)) = update_rx.recv().await {
                if view
                    .update(cx, |app, cx| app.apply(owner, update, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.activate(true);
    });
}
