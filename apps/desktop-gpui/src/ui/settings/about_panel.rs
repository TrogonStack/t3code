use super::components::{ghost_button, group, outline_button, row, section, tab_stop};
use super::confirm_dialog::{ConfirmSpec, confirm_dialog};
use super::devices_panel::widgets::{Variant, xs_button};
use super::open_source_licenses::OpenSourceLicenses;
use super::scope_inheritance::{PopTrigger, popup_shell};
use super::tokens::Tokens;
use super::*;
use crate::app_update::{self, UpdateAction, UpdateStatus};
use crate::connection::ActionSender;
use crate::localization::{self, settings_text as tr};
use crate::server_maintenance::{
    self, NpmRelease, PlannedUpdate, ReleaseLookup, UpdateChannel, UpdatePlan,
};
use crate::ui::add_to_machine::Notice;
use gpui::{Anchor, ClipboardItem, ElementId, img};
#[cfg(unix)]
use std::sync::Arc;

// Keep the fork name in sync with packages/shared/src/desktopDistribution.ts.
const FORK_NAME: &str = "TrogonAi Code Desktop";
const FORK_DISCLOSURE: &str = "Unofficial fork of T3 Code, independently maintained. T3 Tools, Inc. has no affiliation with this project and does not endorse it.";
const APP_STORE_URL: &str = "https://apps.apple.com/us/app/t3-code-remote-claude-more/id6787819824";
const GOOGLE_PLAY_URL: &str = "https://play.google.com/store/apps/details?id=com.t3tools.t3code";
const PRIVACY_POLICY_URL: &str = "https://t3.codes/privacy-policy";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AboutRoute {
    Main,
    OpenSourceLicenses,
}

/// The row actions the About tab emits for the windowed welcome surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AboutEvent {
    OpenWelcome,
}

struct MobileStore {
    id: &'static str,
    title: &'static str,
    label: &'static str,
    icon: Icons,
    open_id: &'static str,
    open_label: &'static str,
    url: &'static str,
    code: &'static str,
}

const MOBILE_STORES: [MobileStore; 2] = [
    MobileStore {
        id: "about-store-apple",
        title: "App Store",
        label: "iPhone and iPad",
        icon: Icons::Apple,
        open_id: "about-open-app-store",
        open_label: "Open App Store",
        url: APP_STORE_URL,
        code: "mobile-store-codes/app-store.png",
    },
    MobileStore {
        id: "about-store-android",
        title: "Google Play",
        label: "Android",
        icon: Icons::Smartphone,
        open_id: "about-open-google-play",
        open_label: "Open Google Play",
        url: GOOGLE_PLAY_URL,
        code: "mobile-store-codes/google-play.png",
    },
];

pub struct AboutPanel {
    route: AboutRoute,
    open_source_licenses: Option<Entity<OpenSourceLicenses>>,
    managed_policy: Option<crate::providers::ManagedPolicy>,
    store: Option<&'static str>,
    update_state: app_update::State,
    install_confirm: bool,
    wide: bool,
    actions: ActionSender,
    primary_environment_id: Option<String>,
    channel: UpdateChannel,
    review: Option<Review>,
    #[cfg(unix)]
    cli: Option<(
        Arc<crate::cli_command::CliCommand>,
        crate::cli_command::Status,
    )>,
    #[cfg(unix)]
    cli_busy: bool,
}

#[derive(Clone, Debug)]
struct Review {
    channel: UpdateChannel,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalTrackAction {
    Save,
    Switch,
}

impl gpui::EventEmitter<Notice> for AboutPanel {}

impl gpui::EventEmitter<AboutEvent> for AboutPanel {}

impl AboutPanel {
    pub fn new(actions: ActionSender, cx: &mut Context<Self>) -> Self {
        let mut maintenance = server_maintenance::subscribe();
        let mut app_updates = app_update::subscribe();
        if !cfg!(test) {
            cx.spawn(async move |this, cx| {
                while maintenance.changed().await.is_ok() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                while app_updates.changed().await.is_ok() {
                    let update_state = app_updates.borrow().clone();
                    if this
                        .update(cx, |this, cx| {
                            this.channel = update_state.channel;
                            let restart = update_state.restart_required;
                            this.update_state = update_state;
                            cx.notify();
                            if restart {
                                cx.quit();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let update_state = app_update::snapshot();
        Self {
            route: AboutRoute::Main,
            open_source_licenses: None,
            managed_policy: None,
            store: None,
            channel: update_state.channel,
            update_state,
            install_confirm: false,
            wide: true,
            actions,
            primary_environment_id: None,
            review: None,
            #[cfg(unix)]
            cli: None,
            #[cfg(unix)]
            cli_busy: false,
        }
    }

    fn open_licenses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_source_licenses = Some(cx.new(|cx| OpenSourceLicenses::new(window, cx)));
        self.route = AboutRoute::OpenSourceLicenses;
        cx.notify();
    }

    fn close_licenses(&mut self, cx: &mut Context<Self>) {
        self.route = AboutRoute::Main;
        self.open_source_licenses = None;
        cx.notify();
    }

    fn licenses_route(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Tokens::of(cx);
        let back = ghost_button("about-licenses-back", true, cx)
            .debug_selector(|| "about-licenses-back".to_owned())
            .h(px(28.))
            .px_2()
            .gap_1()
            .text_xs()
            .child(
                Icon::new(IconName::ArrowLeft)
                    .size(px(14.))
                    .text_color(theme.muted_foreground),
            )
            .child(tr("About"))
            .on_click(cx.listener(|this, _, _, cx| this.close_licenses(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.close_licenses(cx);
                }
            }));
        let viewer = self
            .open_source_licenses
            .clone()
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|| div().into_any_element());
        v_flex()
            .w_full()
            .gap_6()
            .child(
                h_flex().px_4().items_center().gap_3().child(back).child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(tr("Open source licenses")),
                ),
            )
            .child(viewer)
            .into_any_element()
    }

    #[cfg(unix)]
    pub fn refresh_cli_command(&mut self, cx: &mut Context<Self>) {
        self.run_cli_command(None, cx);
    }

    #[cfg(unix)]
    fn run_cli_command(
        &mut self,
        action: Option<crate::cli_command::Action>,
        cx: &mut Context<Self>,
    ) {
        use crate::cli_command::{Action, CliCommand};
        if self.cli_busy {
            return;
        }
        let current = self.cli.as_ref().map(|(command, _)| command.clone());
        self.cli_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (state, failure) = cx
                .background_executor()
                .spawn(async move {
                    let command = if action.is_some() {
                        current
                    } else {
                        CliCommand::discover().map(Arc::new)
                    };
                    let Some(command) = command else {
                        return (None, None);
                    };
                    let failure = action.and_then(|action| {
                        let title = match action {
                            Action::Install => "Could not install t3",
                            Action::Remove => "Could not remove t3",
                            Action::AddToPath => "Could not add t3 to PATH",
                        };
                        command.run(action).err().map(|error| (title, error))
                    });
                    let status = command.status();
                    (Some((command, status)), failure)
                })
                .await;
            this.update(cx, |this, cx| {
                this.cli = state;
                this.cli_busy = false;
                if let Some((title, error)) = failure {
                    cx.emit(Notice {
                        title: tr(title).into(),
                        description: Some(error.to_string().into()),
                        error: true,
                    });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(unix)]
    fn cli_row(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use crate::cli_command::Action;
        let (command, state) = self.cli.as_ref()?;
        let path = command.link().display().to_string();
        let description = if let Some(conflict) = &state.conflict {
            tr("Another t3 is present at {path}.")
                .replace("{path}", &conflict.display().to_string())
        } else if !state.installed {
            localization::key("003d296d65c98d09")
        } else if state.on_path {
            localization::format("497204e7b2dfae2d", &[("path", &path)]).unwrap_or(path)
        } else if let Some((file, true)) = &state.path_setup {
            localization::format(
                "08a21c563e58a6e1",
                &[("path", &path), ("file", &file.display().to_string())],
            )
            .unwrap_or(path)
        } else {
            localization::format("06d1d1d6663b2bf2", &[("path", &path)]).unwrap_or(path)
        };
        let mut controls = h_flex().gap_2().flex_wrap();
        if let Some((_, false)) = &state.path_setup {
            controls = controls.child(self.cli_button(
                "about-cli-path",
                "Add to PATH",
                Action::AddToPath,
                !self.cli_busy,
                window,
                cx,
            ));
        }
        let (label, action) = if state.installed {
            ("Remove", Action::Remove)
        } else {
            ("Install", Action::Install)
        };
        controls = controls.child(self.cli_button(
            "about-cli-install",
            label,
            action,
            !self.cli_busy && (state.installed || state.conflict.is_none()),
            window,
            cx,
        ));
        Some(row(
            tr("t3 command"),
            description,
            None,
            controls.into_any_element(),
            self.wide,
            cx,
        ))
    }

    #[cfg(unix)]
    fn cli_button(
        &self,
        id: &'static str,
        label: &'static str,
        action: crate::cli_command::Action,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = outline_button(id, cx).child(tr(label));
        if !enabled {
            return button.opacity(0.5).into_any_element();
        }
        let handle = tab_stop(&ElementId::Name(id.into()), window, cx);
        button
            .track_focus(&handle)
            .on_click(cx.listener(move |this, _, _, cx| this.run_cli_command(Some(action), cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.run_cli_command(Some(action), cx);
                }
            }))
            .into_any_element()
    }

    pub fn set_primary_environment_id(&mut self, id: String, cx: &mut Context<Self>) {
        if self.primary_environment_id.as_deref() != Some(id.as_str()) {
            self.primary_environment_id = Some(id);
            cx.notify();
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
        app_update::set_policy(managed_policy.clone());
        if self.managed_policy != managed_policy {
            self.managed_policy = managed_policy;
            cx.notify();
        }
    }

    fn copy_version(&mut self, cx: &mut Context<Self>) {
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(app_update::current_version().to_owned()),
        );
        cx.emit(Notice {
            title: "Copied version".into(),
            description: Some(app_update::current_version().into()),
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
            .tooltip(tooltip(tr("Copy version")))
            .on_click(move |_, _, cx| view.update(cx, |this, cx| this.copy_version(cx)))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    view_key.update(cx, |this, cx| this.copy_version(cx));
                }
            })
            .child(app_update::current_version())
            .into_any_element()
    }

    fn update_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = "about-update-action";
        let enabled = !self.update_state.button_disabled()
            && app_update::feed_available(self.update_state.channel) != Some(false);
        let button = xs_button(id, Variant::Outline, enabled, cx)
            .debug_selector(|| id.to_owned())
            .child(
                match (self.update_state.status, self.update_state.download_percent) {
                    (UpdateStatus::Downloading, Some(percent))
                        if !self.update_state.restart_required =>
                    {
                        localization::format(
                            "c45575c537bfaa12",
                            &[("percent", &percent.to_string())],
                        )
                        .unwrap_or_else(|| self.update_state.button_label())
                    }
                    _ => tr(&self.update_state.button_label()),
                },
            );
        if !enabled {
            return button.into_any_element();
        }
        let key = ElementId::Name(id.into());
        let handle = tab_stop(&key, window, cx);
        button
            .track_focus(&handle)
            .on_click(cx.listener(|this, _, _, cx| this.request_update_action(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.request_update_action(cx);
                }
            }))
            .into_any_element()
    }

    fn request_update_action(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.update_state.action() else {
            return;
        };
        match action {
            UpdateAction::Check | UpdateAction::Download => self.run_update_action(action, cx),
            UpdateAction::Install => {
                self.install_confirm = true;
                cx.notify();
            }
        }
    }

    fn run_update_action(&mut self, action: UpdateAction, cx: &mut Context<Self>) {
        let channel = self.update_state.channel;
        let result = match action {
            UpdateAction::Check => app_update::check(channel),
            UpdateAction::Download => {
                let Some(version) = self.update_state.available_version.clone() else {
                    return;
                };
                app_update::download(channel, &version)
            }
            UpdateAction::Install => {
                let Some(version) = self.update_state.downloaded_version.clone() else {
                    return;
                };
                app_update::install(channel, &version)
            }
        };
        if let Err(message) = result {
            cx.emit(Notice {
                title: "Could not update T3 Code".into(),
                description: Some(message.into()),
                error: true,
            });
        }
    }

    fn version_description(&self) -> String {
        let state = &self.update_state;
        if let Some(policy) = &self.managed_policy {
            if policy.updates_off() {
                return localization::format(
                    "1c0b60942485e277",
                    &[("organization", &policy.organization)],
                )
                .unwrap_or_else(|| format!("{} manages T3 Code updates.", policy.organization));
            }
            if state.channel == UpdateChannel::Nightly && policy.nightly_updates_denied() {
                return localization::format(
                    "3790963245580be2",
                    &[("organization", &policy.organization)],
                )
                .unwrap_or_else(|| {
                    format!(
                        "{} manages T3 Code updates. Only stable releases can be installed.",
                        policy.organization
                    )
                });
            }
        }
        if let Some(reason) = state.disabled_reason() {
            return reason.to_owned();
        }
        if app_update::feed_available(state.channel) == Some(false) {
            return tr("Automatic updates are not available because no {channel} update feed is configured.").replace("{channel}", state.channel.label());
        }
        if state.status == UpdateStatus::Error {
            return state
                .message
                .clone()
                .unwrap_or_else(|| tr("The update could not be completed."));
        }
        if let Some(version) = state.downloaded_version.as_deref() {
            return tr("Version {version} is downloaded and ready to install.")
                .replace("{version}", version);
        }
        if let Some(version) = state.available_version.as_deref() {
            return tr("Version {version} is available.").replace("{version}", version);
        }
        tr("Current version of the application.")
    }

    fn external_button(
        id: &'static str,
        icon: Option<Icons>,
        label: &'static str,
        url: String,
        window: &mut Window,
        cx: &mut App,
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
            .debug_selector(|| id.to_owned())
            .child(tr(label))
            .on_click(move |_, _, cx| cx.open_url(&url))
            .on_key_down(move |event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    cx.open_url(&key_url);
                }
            })
            .into_any_element()
    }

    fn welcome_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = ElementId::Name("about-open-welcome".into());
        let handle = tab_stop(&key, window, cx);
        outline_button("about-open-welcome", cx)
            .track_focus(&handle)
            .debug_selector(|| "about-open-welcome".to_owned())
            .child(tr("Open"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(AboutEvent::OpenWelcome)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    cx.emit(AboutEvent::OpenWelcome);
                }
            }))
            .into_any_element()
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = self.store.take().is_some()
            | self.review.take().is_some()
            | std::mem::take(&mut self.install_confirm);
        if closed {
            cx.notify();
        }
        if self.route == AboutRoute::OpenSourceLicenses {
            self.close_licenses(cx);
            true
        } else {
            closed
        }
    }

    fn install_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.install_confirm {
            return None;
        }
        let prompt = self
            .update_state
            .offered_version()
            .and_then(|version| localization::format("3ac5c5f3a546423a", &[("version", version)]))
            .unwrap_or_else(|| localization::key("3675d866837f3ca0"));
        let view = cx.entity();
        let (accept, dismiss) = (view.clone(), view.clone());
        Some(confirm_dialog(
            ConfirmSpec::from_message("app-update-install", &prompt)
                .confirm_label(tr("Install and Restart"))
                .confirm_enabled(self.update_state.action() == Some(UpdateAction::Install)),
            move |_, cx| {
                accept.update(cx, |this, cx| {
                    this.install_confirm = false;
                    this.run_update_action(UpdateAction::Install, cx);
                });
            },
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.install_confirm = false;
                    cx.notify();
                });
            },
            window,
            cx,
        ))
    }

    fn sender_for(&self, environment_id: &str) -> Option<ActionSender> {
        if self.primary_environment_id.as_deref() == Some(environment_id) {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment_id)
        }
    }

    fn open_review(&mut self, channel: UpdateChannel, cx: &mut Context<Self>) {
        self.channel = channel;
        self.review = Some(Review {
            channel,
            error: None,
        });
        if !matches!(
            server_maintenance::release(channel.spec()),
            Some(ReleaseLookup::Loading)
        ) {
            let candidate = server_maintenance::snapshot().into_iter().find(|machine| {
                machine.connected
                    && machine.descriptor.npm_release_lookup
                    && self.sender_for(&machine.id).is_some()
            });
            match candidate.and_then(|machine| {
                self.sender_for(&machine.id)
                    .map(|sender| (machine.id, sender))
            }) {
                Some((environment_id, sender)) => {
                    server_maintenance::lookup_release(&environment_id, channel.spec(), sender);
                }
                None => {
                    if let Some(review) = self.review.as_mut() {
                        review.error = Some(
                            "Connect a server that supports registry lookups to check releases."
                                .to_owned(),
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    fn review_machines(&self) -> Vec<server_maintenance::Machine> {
        let primary = self.primary_environment_id.as_deref();
        server_maintenance::snapshot()
            .into_iter()
            .filter(|machine| {
                // A GPUI-owned server has no desktop update control fd. An attached
                // primary server can advertise the same capabilities as linked servers.
                Some(machine.id.as_str()) != primary
                    || machine.descriptor.can_self_update()
                    || machine.descriptor.desktop_app_update
            })
            .map(|mut machine| {
                machine.connected = machine.connected && self.sender_for(&machine.id).is_some();
                machine
            })
            .collect()
    }

    fn review_plan(&self, release: &NpmRelease, channel: UpdateChannel) -> UpdatePlan {
        server_maintenance::plan_track_switch(&self.review_machines(), release, channel)
    }

    fn local_review(&self, channel: UpdateChannel) -> (String, Option<LocalTrackAction>) {
        let build = app_update::channel_of(&self.update_state.current_version);
        if let Some(policy) = &self.managed_policy {
            if policy.updates_off() {
                return (
                    localization::format(
                        "1c0b60942485e277",
                        &[("organization", &policy.organization)],
                    )
                    .unwrap_or_else(|| format!("{} manages T3 Code updates.", policy.organization)),
                    None,
                );
            }
            if channel == UpdateChannel::Nightly
                && policy.nightly_updates_denied()
                && build != channel
            {
                return (
                    localization::format(
                        "3790963245580be2",
                        &[("organization", &policy.organization)],
                    )
                    .unwrap_or_else(|| {
                        format!(
                            "{} manages T3 Code updates. Only stable releases can be installed.",
                            policy.organization
                        )
                    }),
                    None,
                );
            }
        }
        if build == channel {
            if self.update_state.channel != channel {
                return (
                    format!("Use {} updates on this app.", channel.label()),
                    Some(LocalTrackAction::Save),
                );
            }
            return (format!("This app is already on {}.", channel.label()), None);
        }
        if !self.update_state.enabled {
            let reason = self
                .update_state
                .disabled_reason()
                .unwrap_or("Automatic updates are unavailable.");
            return (
                format!("This app stays on {}: {reason}", build.label()),
                None,
            );
        }
        if app_update::feed_available(channel) == Some(false) {
            return (
                format!(
                    "No {} update feed is configured for this app.",
                    channel.label()
                ),
                None,
            );
        }
        if self.update_state.channel == channel {
            match self.update_state.status {
                UpdateStatus::Available | UpdateStatus::Downloaded => {
                    let version = self
                        .update_state
                        .offered_version()
                        .unwrap_or(channel.label());
                    return (
                        format!("Switch this app to {version}."),
                        Some(LocalTrackAction::Switch),
                    );
                }
                UpdateStatus::Error => {
                    return (
                        self.update_state
                            .message
                            .clone()
                            .unwrap_or_else(|| "This app could not check for updates.".to_owned()),
                        Some(LocalTrackAction::Switch),
                    );
                }
                UpdateStatus::UpToDate => {
                    return (
                        format!("No {} release is available for this app.", channel.label()),
                        None,
                    );
                }
                UpdateStatus::Checking => return (tr("Checking releases…"), None),
                _ => {}
            }
        }
        (
            format!("Switch this app to {}.", channel.label()),
            Some(LocalTrackAction::Switch),
        )
    }

    fn execute_review(
        &mut self,
        release: Option<&NpmRelease>,
        channel: UpdateChannel,
        reviewed: &[PlannedUpdate],
        local_action: Option<LocalTrackAction>,
        cx: &mut Context<Self>,
    ) {
        if self.review.as_ref().map(|review| review.channel) != Some(channel) {
            return;
        }
        let plan = release
            .map(|release| self.review_plan(release, channel))
            .unwrap_or_default();
        let mut started = 0;
        let mut failure = None;
        let mut local_started = false;
        if let Some(action) = local_action {
            let (current_note, current_action) = self.local_review(channel);
            if current_action == Some(action) {
                app_update::set_channel(channel);
                if action == LocalTrackAction::Switch {
                    match app_update::switch_track(channel) {
                        Ok(()) => local_started = true,
                        Err(error) => failure = Some(error),
                    }
                } else {
                    local_started = true;
                }
            } else {
                failure = Some(current_note);
            }
        }
        for update in reviewed {
            if !plan.updates.contains(update) {
                failure = Some("A reviewed machine changed. Review the release again.".to_owned());
                continue;
            }
            let Some(sender) = self.sender_for(&update.environment_id) else {
                failure = Some("A reviewed machine disconnected.".to_owned());
                continue;
            };
            match server_maintenance::start_reviewed_update(update, sender) {
                Ok(()) => started += 1,
                Err(error) => failure = Some(error),
            }
        }
        self.review = None;
        let title = match (local_started, started) {
            (true, 0) if local_action == Some(LocalTrackAction::Save) => {
                "Update track saved".to_owned()
            }
            (true, 0) => "Updating this app".to_owned(),
            (true, 1) => "Updating this app and 1 machine".to_owned(),
            (true, count) => format!("Updating this app and {count} machines"),
            (false, 0) => "Could not switch machines".to_owned(),
            (false, 1) => "Updating 1 machine".to_owned(),
            (false, count) => format!("Updating {count} machines"),
        };
        cx.emit(Notice {
            title,
            error: failure.is_some(),
            description: failure
                .or_else(|| local_started.then(|| "This app's progress stays in About.".to_owned()))
                .or_else(|| Some("Progress stays on each machine's row.".to_owned())),
        });
        cx.notify();
    }

    fn review_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let review = self.review.clone()?;
        let channel = review.channel;
        let mut description: String;
        let mut extra = Vec::new();
        let mut confirmation = None;
        let (local_note, local_action) = self.local_review(channel);
        let theme = Tokens::of(cx);
        extra.push(
            h_flex()
                .id("about-review-local-app")
                .debug_selector(|| "about-review-local-app".to_owned())
                .justify_between()
                .gap_4()
                .child(div().text_sm().child(tr("This app")))
                .child(
                    div()
                        .text_xs()
                        .text_color(if local_action.is_some() {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(local_note),
                )
                .into_any_element(),
        );
        if let Some(error) = review.error {
            description = error;
        } else {
            match server_maintenance::release(channel.spec()) {
                None | Some(ReleaseLookup::Loading) => {
                    description = "Checking releases\u{2026}".to_owned();
                }
                Some(ReleaseLookup::Failed(message)) => description = message,
                Some(ReleaseLookup::Found(None)) => {
                    description = format!(
                        "Could not find the latest {} release in this environment's npm registry.",
                        channel.label()
                    );
                }
                Some(ReleaseLookup::Found(Some(release))) => {
                    let plan = self.review_plan(&release, channel);
                    description = format!("Release {}.", release.version);
                    if !plan.updates.is_empty() {
                        confirmation = Some((release, plan.updates));
                    }
                    if plan.rows.is_empty() {
                        description =
                            format!("Every connected machine is already on {}.", channel.label());
                    }
                    let mut rows = v_flex().gap_1();
                    for row in plan.rows {
                        rows = rows.child(
                            h_flex()
                                .justify_between()
                                .gap_4()
                                .child(div().text_sm().child(row.label))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if row.skipped {
                                            theme.muted_foreground
                                        } else {
                                            theme.foreground
                                        })
                                        .child(row.note),
                                ),
                        );
                    }
                    extra.push(
                        div()
                            .id("about-review-rows")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .child(rows)
                            .into_any_element(),
                    );
                }
            }
        }
        let can_confirm = confirmation.is_some() || local_action.is_some();
        let reviewed = confirmation
            .as_ref()
            .map(|(_, reviewed)| reviewed.clone())
            .unwrap_or_default();
        let release = confirmation.as_ref().map(|(release, _)| release.clone());
        let view = cx.entity();
        let (accept, dismiss) = (view.clone(), view.clone());
        Some(confirm_dialog(
            ConfirmSpec::titled(
                "machine-track-review",
                format!("Switch to {}?", channel.label()),
                description,
            )
            .confirm_label(format!("Switch to {}", channel.label()))
            .confirm_enabled(can_confirm)
            .extra(extra),
            move |_, cx| {
                accept.update(cx, |this, cx| {
                    this.execute_review(release.as_ref(), channel, &reviewed, local_action, cx)
                });
            },
            move |_, cx| {
                dismiss.update(cx, |this, cx| {
                    this.review = None;
                    cx.notify();
                })
            },
            window,
            cx,
        ))
    }

    pub(super) fn overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.review.is_some() {
            return self.review_dialog(window, cx);
        }
        self.install_dialog(window, cx)
    }

    fn update_track_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let machines = self.review_machines();
        let view = cx.entity();
        let channel = self.channel;
        let unswitched = machines
            .iter()
            .filter(|machine| server_maintenance::awaits_track_switch(machine, channel))
            .count();
        let other_track = match channel {
            UpdateChannel::Latest => UpdateChannel::Nightly,
            UpdateChannel::Nightly => UpdateChannel::Latest,
        };
        let app_off_track = app_update::channel_of(&self.update_state.current_version) != channel;
        let updates_off = self
            .managed_policy
            .as_ref()
            .is_some_and(|policy| policy.updates_off());
        let nightly_denied = self
            .managed_policy
            .as_ref()
            .is_some_and(|policy| policy.nightly_updates_denied());
        let description = match unswitched {
            _ if updates_off => format!(
                "{} manages T3 Code updates.",
                self.managed_policy
                    .as_ref()
                    .map(|policy| policy.organization.as_str())
                    .unwrap_or("Your organization")
            ),
            _ if nightly_denied => format!(
                "{} manages T3 Code updates. Nightly builds are not available.",
                self.managed_policy
                    .as_ref()
                    .map(|policy| policy.organization.as_str())
                    .unwrap_or("Your organization")
            ),
            0 if app_off_track => format!("This app still runs {}.", other_track.label()),
            0 => "Switches this app and eligible connected machines.".to_owned(),
            1 if app_off_track => {
                format!("This app and 1 machine still run {}.", other_track.label())
            }
            1 => format!("1 machine still runs {}.", other_track.label()),
            count if app_off_track => format!(
                "This app and {count} machines still run {}.",
                other_track.label()
            ),
            count => format!("{count} machines still run {}.", other_track.label()),
        };
        let channel_button = |target: UpdateChannel, cx: &mut Context<Self>| {
            let view = view.clone();
            let enabled = !updates_off
                && (target != UpdateChannel::Nightly
                    || !nightly_denied
                    || channel == UpdateChannel::Nightly);
            xs_button(
                format!("about-track-{}", target.spec()),
                if target == channel {
                    Variant::Primary
                } else {
                    Variant::Outline
                },
                enabled,
                cx,
            )
            .debug_selector({
                let id = format!("about-track-{}", target.spec());
                move || id.clone()
            })
            .child(target.label())
            .when(enabled, |button| {
                button.on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.channel = target;
                        cx.notify();
                    })
                })
            })
            .into_any_element()
        };
        let review = {
            let view = view.clone();
            xs_button("about-review-machines", Variant::Outline, !updates_off, cx)
                .debug_selector(|| "about-review-machines".to_owned())
                .child(tr("Review"))
                .when(!updates_off, |button| {
                    button.on_click(move |_, _, cx| {
                        view.update(cx, |this, cx| this.open_review(channel, cx));
                    })
                })
                .into_any_element()
        };
        let controls = h_flex()
            .gap_2()
            .child(channel_button(UpdateChannel::Latest, cx))
            .child(channel_button(UpdateChannel::Nightly, cx))
            .child(review)
            .into_any_element();
        Some(
            section(
                tr("Updates"),
                group(
                    vec![
                        row(
                            tr("Update track"),
                            description,
                            None,
                            controls,
                            self.wide,
                            cx,
                        )
                        .into_any_element(),
                    ],
                    cx,
                ),
            )
            .into_any_element(),
        )
    }

    fn mobile_store(
        &self,
        store: &'static MobileStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.store == Some(store.id);
        let focus = tab_stop(&ElementId::from(store.id), window, cx);
        let trigger = outline_button(store.id, cx)
            .debug_selector(|| store.id.to_owned())
            .track_focus(&focus)
            .child(Icon::new(store.icon).size(px(14.)))
            .child(store.label)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.store = (this.store != Some(store.id)).then_some(store.id);
                    cx.notify();
                }
            }));
        let view = cx.entity();
        Popover::new((ElementId::from(store.id), "popover"))
            .anchor(Anchor::TopRight)
            .offset(px(4.))
            .open(open)
            .p_0()
            .appearance(false)
            .on_open_change(move |opened, _, cx| {
                view.update(cx, |this, cx| {
                    if *opened {
                        this.store = Some(store.id);
                        cx.notify();
                    } else if this.store == Some(store.id) {
                        this.close_menu(cx);
                    }
                });
            })
            .trigger(PopTrigger::new(trigger))
            .content(move |_, window, cx| {
                let muted = Tokens::of(cx).muted_foreground;
                popup_shell(cx).child(
                    v_flex()
                        .gap_3()
                        .items_center()
                        .p_4()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(store.title))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(tr("Scan with your phone camera.")),
                        )
                        .child(
                            div()
                                .debug_selector(|| store.code.to_owned())
                                .bg(gpui::white())
                                .rounded(px(8.))
                                .p_1()
                                .child(img(store.code).size(px(148.))),
                        )
                        .child(Self::external_button(
                            store.open_id,
                            None,
                            store.open_label,
                            store.url.to_owned(),
                            window,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }
}

impl Render for AboutPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.route == AboutRoute::OpenSourceLicenses {
            return self.licenses_route(window, cx);
        }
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
                control = Self::external_button(
                    "about-get-help",
                    Some(Icons::ExternalLink),
                    "Get help",
                    url.to_string(),
                    window,
                    cx,
                );
            }
            rows.push(row(
                tr("Organization"),
                localization::format("515276a96c03e6f4", &[("organization", &policy.organization)]).unwrap_or_else(|| format!("This environment is managed by {}. Some settings and features follow its policy.", policy.organization)),
                None,
                control,
                wide,
                cx,
            ));
        }

        rows.push(row(
            tr("Version"),
            self.version_description(),
            None,
            h_flex()
                .items_center()
                .gap_2()
                .child(self.version_pill(window, cx))
                .child(self.update_button(window, cx))
                .into_any_element(),
            wide,
            cx,
        ));

        #[cfg(unix)]
        rows.extend(self.cli_row(window, cx));

        rows.push(row(
            tr("Mobile app"),
            tr("Connect to your server from your phone or tablet."),
            None,
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .children(
                    MOBILE_STORES
                        .iter()
                        .map(|store| self.mobile_store(store, window, cx)),
                )
                .into_any_element(),
            wide,
            cx,
        ));

        rows.push(row(
            tr("Welcome"),
            tr("Find agent sessions and import projects and their threads."),
            None,
            self.welcome_button(window, cx),
            wide,
            cx,
        ));

        let rows = rows
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect::<Vec<_>>();
        let privacy = self.managed_policy.as_ref().filter(|policy| policy.telemetry_disabled())
            .map(|policy| format!("How we handle your data. {} turned off product usage data.", policy.organization))
            .unwrap_or_else(|| tr("How we handle your data, including the pseudonymous product usage data T3 Code collects.").into());
        let policy_button = Self::external_button(
            "about-privacy-policy",
            None,
            "View policy",
            PRIVACY_POLICY_URL.to_owned(),
            window,
            cx,
        );
        let legal = row(tr("Privacy policy"), privacy, None, policy_button, wide, cx);
        let licenses_button = outline_button("about-open-licenses", cx)
            .debug_selector(|| "about-open-licenses".to_owned())
            .child(tr("View licenses"))
            .on_click(cx.listener(|this, _, window, cx| this.open_licenses(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.open_licenses(window, cx);
                }
            }));
        let licenses = row(
            tr("Open source licenses"),
            tr("Notices for dependencies, assets, and optional tools used by T3 Code."),
            None,
            licenses_button.into_any_element(),
            wide,
            cx,
        );
        let machines = self.update_track_section(cx);
        v_flex()
            .w_full()
            .gap_8()
            .child(section(FORK_NAME, group(rows, cx)))
            .children(machines)
            .child(section(
                tr("Legal"),
                group(
                    vec![legal.into_any_element(), licenses.into_any_element()],
                    cx,
                ),
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, draw};
    use super::*;
    use async_channel::Receiver;

    struct AboutHost {
        panel: Entity<AboutPanel>,
    }

    impl Render for AboutHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let panel = self.panel.clone().into_any_element();
            let overlay = self.panel.update(cx, |panel, cx| panel.overlay(window, cx));
            div().size_full().child(panel).children(overlay)
        }
    }

    fn next_action(
        calls: &async_channel::Receiver<crate::connection::Action>,
    ) -> (u64, crate::connection::Call, serde_json::Value) {
        match calls.try_recv().expect("an action") {
            crate::connection::Action::Call {
                token,
                call,
                payload,
            } => (token, call, payload),
            other => panic!("expected a call, got {other:?}"),
        }
    }

    fn update_state(status: UpdateStatus) -> app_update::State {
        app_update::State {
            enabled: true,
            status,
            channel: UpdateChannel::Latest,
            current_version: app_update::current_version().to_owned(),
            available_version: None,
            downloaded_version: None,
            download_percent: None,
            message: None,
            error_context: None,
            channel_blocked_by_policy: false,
            restart_required: false,
        }
    }

    #[gpui::test]
    fn local_track_review_targets_this_app(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|_, cx| AboutPanel::new(actions, cx));
        panel.update(cx, |panel, _| {
            panel.update_state.channel = UpdateChannel::Nightly;
            panel.update_state.status = UpdateStatus::Available;
            panel.update_state.available_version = Some("2026.1215.1".to_owned());
        });
        let (note, action) =
            panel.update(cx, |panel, _| panel.local_review(UpdateChannel::Nightly));
        assert_eq!(action, Some(LocalTrackAction::Switch));
        assert!(note.contains("2026.1215.1"));

        panel.update(cx, |panel, _| {
            panel.update_state.channel = UpdateChannel::Nightly;
        });
        let (_, action) = panel.update(cx, |panel, _| panel.local_review(UpdateChannel::Latest));
        assert_eq!(action, Some(LocalTrackAction::Save));

        panel.update(cx, |panel, _| {
            panel.managed_policy = serde_json::from_value(serde_json::json!({
                "organization": "Acme",
                "limits": {"updates": {"mode": "off"}}
            }))
            .ok();
        });
        let (note, action) =
            panel.update(cx, |panel, _| panel.local_review(UpdateChannel::Nightly));
        assert_eq!(action, None);
        assert!(note.contains("Acme"));
    }

    #[gpui::test]
    fn downloaded_update_requires_install_confirmation(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _) = async_channel::unbounded();
        let (host, ref mut cx) = cx.add_window_view(|_, cx| {
            let panel = cx.new(|cx| {
                let mut panel = AboutPanel::new(actions, cx);
                panel.update_state = update_state(UpdateStatus::Downloaded);
                panel.update_state.downloaded_version = Some("2026.1215.1".to_owned());
                panel
            });
            AboutHost { panel }
        });
        draw(cx);
        {
            let _language = crate::localization::test_locale("ja");
            let description = cx.update(|_, cx| host.read(cx).panel.read(cx).version_description());
            assert!(description.contains("2026.1215.1"));
            assert!(description.contains("インストール"));
        }
        click(cx, "about-update-action");
        draw(cx);
        assert!(cx.debug_bounds("app-update-install-confirm").is_some());
        click(cx, "app-update-install-cancel");
        draw(cx);
        assert!(cx.debug_bounds("app-update-install-confirm").is_none());
        assert!(cx.update(|_, cx| !host.read(cx).panel.read(cx).install_confirm));
    }

    #[gpui::test]
    fn each_store_button_opens_its_own_qr_and_store_link(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _calls) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|_, cx| AboutPanel::new(actions, cx));
        for store in &MOBILE_STORES {
            click(cx, store.id);
            assert!(cx.debug_bounds(store.code).is_some());
            assert!(cx.debug_bounds(store.open_id).is_some());
            cx.update(|_, cx| {
                assert!(panel.update(cx, |panel, cx| panel.close_menu(cx)));
            });
            draw(cx);
            assert!(cx.debug_bounds(store.code).is_none());
        }
    }

    #[gpui::test]
    fn welcome_row_emits_open_welcome(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _) = async_channel::unbounded();
        let (panel, ref mut cx) = cx.add_window_view(|_, cx| AboutPanel::new(actions, cx));
        let (events, received): (async_channel::Sender<AboutEvent>, Receiver<AboutEvent>) =
            async_channel::unbounded();
        cx.update(|_, cx| {
            cx.subscribe(&panel, move |_, event: &AboutEvent, _| {
                let _ = events.try_send(event.clone());
            })
            .detach();
        });
        click(cx, "about-open-welcome");
        assert_eq!(received.try_recv(), Ok(AboutEvent::OpenWelcome));
    }

    #[gpui::test]
    fn open_source_licenses_is_a_route_with_a_way_back(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (actions, _) = async_channel::unbounded();
        let (_panel, ref mut cx) = cx.add_window_view(|_, cx| AboutPanel::new(actions, cx));
        click(cx, "about-open-licenses");
        assert!(cx.debug_bounds("about-licenses-back").is_some());
        assert!(cx.debug_bounds("about-licenses-error").is_some());
        assert!(cx.debug_bounds("about-open-licenses").is_none());

        click(cx, "about-licenses-back");
        assert!(cx.debug_bounds("about-open-licenses").is_some());
        assert!(cx.debug_bounds("about-licenses-back").is_none());
    }

    #[cfg(feature = "headless-screenshots")]
    #[test]
    fn capture_mobile_store_popovers() {
        let Some(output) = crate::headless_screenshots::output_dir() else {
            return;
        };
        let (actions, _calls) = async_channel::unbounded();
        let mut harness = crate::headless_screenshots::HeadlessHarness::new(
            output,
            gpui::size(px(800.), px(600.)),
            |_, cx| cx.new(|cx| AboutPanel::new(actions, cx)),
        );
        let (mut cx, mut capture) = harness.visual_and_capture();
        for store in &MOBILE_STORES {
            click(&mut cx, store.id);
            assert!(cx.debug_bounds(store.code).is_some());
            capture.capture(store.id);
            click(&mut cx, store.id);
        }
    }

    #[gpui::test]
    fn review_checks_the_registry_and_updates_each_machine_on_its_own_connection(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_component::init);
        let (actions, b_calls) = async_channel::unbounded();
        let (a_sender, a_calls) = async_channel::unbounded();
        let (locked_sender, locked_calls) = async_channel::unbounded();
        crate::environments::set_sender_for_test("review-a", Some(a_sender));
        crate::environments::set_sender_for_test("review-locked", Some(locked_sender));
        let descriptor = server_maintenance::Descriptor {
            server_version: Some("1.0.0".into()),
            database_migration: Some(4),
            self_update: Some(server_maintenance::SelfUpdateCapability::BootService),
            self_update_progress: true,
            npm_release_lookup: true,
            ..Default::default()
        };
        server_maintenance::upsert_descriptor("review-a", "A", true, descriptor.clone());
        let desktop = server_maintenance::Descriptor {
            self_update: Some(server_maintenance::SelfUpdateCapability::DesktopManaged),
            desktop_app_update: true,
            desktop_app_channel_switch: true,
            platform_os: Some("linux".to_owned()),
            ..descriptor
        };
        server_maintenance::upsert_descriptor("review-b", "B", true, desktop.clone());
        server_maintenance::upsert_descriptor(
            "review-locked",
            "Locked",
            true,
            server_maintenance::Descriptor {
                managed: server_maintenance::ManagedUpdates {
                    nightly_denied: true,
                    ..Default::default()
                },
                ..desktop
            },
        );
        server_maintenance::set_maintain("review-a", true);
        server_maintenance::set_maintain("review-b", true);
        server_maintenance::set_maintain("review-locked", true);

        let (host, ref mut cx) = cx.add_window_view(|_, cx| {
            let panel = cx.new(|cx| AboutPanel::new(actions, cx));
            AboutHost { panel }
        });
        host.update(cx, |host, cx| {
            host.panel.update(cx, |panel, cx| {
                panel.set_primary_environment_id("review-b".to_owned(), cx)
            });
        });
        draw(cx);
        click(cx, "about-track-nightly");
        assert!(a_calls.is_empty());
        let open_review = |cx: &mut gpui::VisualTestContext| {
            click(cx, "about-review-machines");
            let (lookup_token, lookup, payload) = next_action(&a_calls);
            assert_eq!(lookup, crate::connection::Call::GetNpmRelease);
            assert_eq!(payload["spec"], "nightly");
            assert!(
                server_maintenance::on_call(
                    lookup_token,
                    crate::status::CallEvent::Done(serde_json::json!({
                        "version": "2.0.0-nightly.20261202.1",
                        "databaseMigration": 5,
                    })),
                )
                .is_none()
            );
            host.update(cx, |_, cx| cx.notify());
            draw(cx);
        };
        open_review(cx);
        for calls in [&a_calls, &b_calls, &locked_calls] {
            assert!(calls.is_empty());
        }
        assert!(cx.debug_bounds("about-review-local-app").is_some());
        assert!(cx.debug_bounds("machine-track-review-confirm").is_some());
        click(cx, "machine-track-review-cancel");
        for calls in [&a_calls, &b_calls, &locked_calls] {
            assert!(calls.is_empty());
        }
        open_review(cx);
        click(cx, "machine-track-review-confirm");

        for (calls, channel) in [(&a_calls, None), (&b_calls, Some("nightly"))] {
            let (_, call, payload) = next_action(calls);
            assert_eq!(call, crate::connection::Call::UpdateServerWithProgress);
            assert_eq!(payload["targetVersion"], "2.0.0-nightly.20261202.1");
            assert_eq!(payload["targetDatabaseMigration"], 5);
            assert_eq!(
                payload.get("channel").and_then(|value| value.as_str()),
                channel
            );
        }
        assert!(locked_calls.is_empty());
        assert!(cx.update(|_, cx| host.read(cx).panel.read(cx).review.is_none()));
        for id in ["review-a", "review-b", "review-locked"] {
            crate::environments::set_sender_for_test(id, None);
            server_maintenance::remove(id);
        }
    }
}
