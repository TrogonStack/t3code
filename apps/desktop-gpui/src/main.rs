mod add_environment;
mod app_update;
mod apple_speech;
mod asset_fetch;
mod assets;
mod attachments;
mod auth;
mod auth_dpop;
mod branch_picker;
mod browser_import;
mod browser_import_platform;
#[cfg(unix)]
mod cli_command;
mod client_storage;
mod clone_flow;
mod cloud;
mod codex_accounts;
mod config;
mod confirm;
mod connection;
mod connection_diagnosis;
mod credentials;
mod desktop_settings;
mod details;
mod details_card;
mod dictation;
mod diff;
mod dpop;
mod environment_map;
mod environment_prefs;
mod environment_presentation;
mod environment_state;
mod environments;
mod favicon;
mod git_actions;
#[cfg(all(test, feature = "headless-screenshots"))]
mod headless_screenshots;
mod history;
mod html_artifact;
mod html_source;
mod issue;
mod keybinding_rules;
mod keybindings;
mod localization;
mod mac_keys;
mod mac_permissions;
mod minimap;
mod model_picker;
mod notification_sound;
mod open_vsx_themes;
mod pairing;
mod permissions;
mod preview;
#[cfg(unix)]
mod preview_chrome;
mod preview_stream;
#[cfg(unix)]
mod preview_tunnel;
mod projects;
mod providers;
mod pull_request;
mod ref_picker;
mod refs;
mod relay;
mod routes;
mod rpc;
mod secret_source;
mod secret_store;
mod send;
mod server;
mod server_maintenance;
mod settings;
mod settings_access;
mod settings_access_devices;
mod settings_appearance;
mod settings_archive;
mod settings_broker_sandboxes;
mod settings_browser;
mod settings_devices;
mod settings_diagnostics;
mod settings_diffs;
mod settings_labs;
mod settings_links;
mod settings_load_balancing;
mod settings_maintenance;
mod settings_mcp;
mod settings_models;
mod settings_projects;
mod settings_provider_extras;
mod settings_provider_overrides;
mod settings_provider_sessions;
mod settings_providers;
mod settings_resource_monitor;
mod settings_sandboxes;
mod settings_scheduled_task_editor;
mod settings_scheduled_tasks;
mod settings_secrets;
mod settings_snapshot;
mod settings_source_control;
mod settings_telemetry_export;
mod settings_themes;
mod settings_threads;
mod settings_tools;
mod settings_typography;
mod settings_voice;
mod settings_welcome;
mod settings_worktrees;
mod shell;
mod side_thread;
mod sidebar_row_layout;
mod slow_request_tracker;
mod slow_requests;
mod snapshot_sound;
mod status;
mod strip;
mod terminal;
mod terminal_metadata;
mod terminal_screen;
mod terminal_state;
mod terminal_view;
mod theme_runtime;
mod thread;
mod thread_card;
mod thread_groups;
mod thread_notifications;
mod toast;
mod ui;
mod upload;
mod usage;
mod usage_data;
mod usage_limits;
mod usage_prices;
mod voice_audio;
mod voice_input;
mod vscode_theme;
mod welcome_setup;
mod wire;
mod workspace;

use assets::AppAssets;
use config::{Attach, Config};
use gpui::{
    App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, point,
    px, size,
};
use gpui_component::{Root, Theme, ThemeMode, TitleBar};
use gpui_platform::application;
use server::Supervisor;
use status::Status;
use std::sync::Arc;
use ui::MainView;

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("failed to start the async runtime");
    let (status_tx, status_rx) = async_channel::unbounded();
    let (action_tx, action_rx) = async_channel::unbounded();
    let attach = Attach::from_env();
    let local_environment = crate::client_storage::local_environment_enabled();
    let supervisor = if attach.is_some() || !local_environment {
        None
    } else {
        Config::from_env().map(|config| {
            Arc::new(Supervisor::start(
                runtime.handle(),
                config,
                action_rx.clone(),
                status_tx.clone(),
            ))
        })
    };
    if let Some(supervisor) = supervisor.as_ref() {
        server::install(supervisor.clone());
    }
    if attach.is_none() && !local_environment {
        let store: Arc<dyn credentials::CredentialStore> = Arc::new(credentials::Keychain);
        runtime.spawn(environments::run(String::new(), store, status_tx.clone()));
    }
    let initial = if let Some(attach) = attach {
        runtime.spawn(async move {
            let client = auth::http_client();
            match server::wait_until_ready(&client, &attach.http_base).await {
                Ok(environment) => {
                    let store: Arc<dyn credentials::CredentialStore> =
                        Arc::new(credentials::Keychain);
                    // The badges follow the other environments this app has paired with.
                    tokio::spawn(environments::run(
                        environment.id.clone(),
                        store.clone(),
                        status_tx.clone(),
                    ));
                    let unpair = std::env::args().any(|arg| arg == "--unpair");
                    pairing::run(store, attach, &environment, unpair, &action_rx, &status_tx).await;
                }
                Err(message) => status::publish(&status_tx, Status::Failed(message)),
            }
        });
        Status::Connecting
    } else if supervisor.is_some() {
        Status::Starting
    } else {
        Status::NotConnected
    };

    let app = application().with_assets(AppAssets);
    app_update::start(runtime.handle());
    // The system browser returns the Clerk sign-in through the registered URL scheme.
    app.on_open_urls(|urls| {
        for url in urls {
            cloud::service().deliver_url(&url);
        }
    });
    cloud::bind_runtime(runtime.handle().clone());
    open_vsx_themes::bind_runtime(runtime.handle().clone());
    settings_access::bind_tailscale_runtime(runtime.handle().clone());
    runtime.spawn(cloud::service().restore());
    app.run(move |cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        settings_typography::TypographySettings::load().apply_to_theme(cx);
        cx.bind_keys(ui::usage_bindings());
        cx.bind_keys(ui::add_to_machine_bindings());
        cx.bind_keys(ui::welcome_bindings());
        cx.bind_keys(ui::project_source_bindings());
        cx.bind_keys(ui::settings_bindings());
        cx.bind_keys([
            // `CmdOrCtrl+,` of the desktop application menu (DesktopApplicationMenu.ts:174).
            KeyBinding::new("cmd-,", ui::OpenSettings, None),
            KeyBinding::new("escape", ui::DismissSidebar, Some(ui::OVERLAY_CONTEXT)),
        ]);
        // The web's defaults until the server sends its keybindings.
        ui::apply_default_keybindings(cx);
        {
            // The grace period outlasts gpui's quit timeout, so block here instead of awaiting.
            // A settings relaunch starts only after the server has released its state directory.
            cx.on_app_quit(move |_| {
                let stopped = supervisor
                    .as_ref()
                    .map_or(Ok(()), |supervisor| supervisor.stop());
                let relaunch = crate::client_storage::take_relaunch_request();
                match stopped {
                    Err(message) => eprintln!("[app] could not stop the backend: {message}"),
                    Ok(()) if relaunch => {
                        if let Err(message) = crate::client_storage::relaunch() {
                            eprintln!("[app] could not relaunch: {message}");
                        }
                    }
                    Ok(()) => {}
                }
                async {}
            })
            .detach();
        }
        // Electron's `DEFAULT_MAIN_WINDOW_SIZE`; the minimum width is the shipped app's, below
        // the sidebar's overlay breakpoint.
        let bounds = Bounds::centered(None, size(px(1100.), px(780.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(583.), px(620.))),
                // Electron's `trafficLightPosition`: centered in the 52px workspace top bar.
                titlebar: Some(TitlebarOptions {
                    traffic_light_position: Some(point(px(16.), px(19.))),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    cx.spawn(async move |this, cx| {
                        while let Ok(status) = status_rx.recv().await {
                            let updated = this
                                .update(cx, |view: &mut MainView, cx| view.set_status(status, cx));
                            if updated.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    MainView::new(initial, action_tx, window, cx)
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            opening.await.expect("failed to open the main window");
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
    drop(runtime);
}
