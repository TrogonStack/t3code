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
#[path = "../../desktop-gpui/src/settings_projects/project_file.rs"]
mod project_file;
#[path = "../../desktop-gpui/src/rpc.rs"]
#[allow(dead_code)]
mod rpc;
#[path = "../../desktop-gpui/src/slow_request_tracker.rs"]
#[allow(dead_code)]
mod slow_request_tracker;
#[path = "../../desktop-gpui/src/terminal.rs"]
#[allow(dead_code)]
mod terminal;
#[path = "../../desktop-gpui/src/terminal_screen.rs"]
#[allow(dead_code)]
mod terminal_screen;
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
mod catalog;
mod compose;
mod composer_context;
mod composer_pull_requests;
mod composer_trigger;
mod dictation;
mod environment_settings;
mod host_paths;
mod icons;
mod input;
mod model_catalog;
mod net;
mod outbox;
mod phone;
mod previews;
mod provider_commands;
mod provider_limits;
mod pull_request_link;
mod qr;
mod quote;
mod saved_usage;
mod scheduled;
mod search;
mod shell_model;
mod skills;
mod snooze;
mod terminal_session;
mod thread_controls;
mod thread_features;
use shell_model as shell;

// Shared usage preferences reference the desktop home. Mobile keeps its selection in memory.
mod config {
    pub const ENV_HOME: &str = "T3CODE_GPUI_HOME";
}

use gpui::{WindowOptions, prelude::*};

// Medium faces load as weight 530, and the CSS rule picks regular over them for exactly 500.
pub(crate) const MEDIUM: gpui::FontWeight = gpui::FontWeight(510.);
// Heavy faces load as 780, so 800 picks black over them.
pub(crate) const HEAVY: gpui::FontWeight = gpui::FontWeight(760.);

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

    let application = gpui_platform::application();
    #[cfg(target_os = "ios")]
    let (opened, incoming) = async_channel::bounded(1);
    #[cfg(target_os = "ios")]
    application.on_open_urls(move |_| {
        // Only inspect UIKit's Inbox copies. Never dereference an incoming URL.
        let _ = opened.try_send(());
    });
    application.run(move |cx| {
        let window = cx
            .open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| app::App::new(command_tx, window, cx))
            })
            .unwrap();
        let view = window.entity(cx).unwrap().downgrade();
        #[cfg(target_os = "ios")]
        {
            let view = view.clone();
            cx.spawn(async move |cx| {
                while incoming.recv().await.is_ok() {
                    if view.update(cx, |app, cx| app.refresh_shares(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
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
